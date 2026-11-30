//! An async plugin (contract 0.3 draft) in the plugin worker: the server's half of what
//! `draft_v0_3::run_instance` does in-process. The worker runs the instance (`init`, then `run`
//! and the calls the server sends, all at once); the server keeps the rest:
//!
//! - every host call goes through the instance's `HostSide`, each in a task of its own, so a
//!   slow one doesn't hold up the others. Each runs in the scope the guest was in when it made
//!   it (`in_call_context`), as in-process, where that scope is read at once: a task of its own
//!   starts later, by when another guest task may have entered another scope. Scopes
//!   (`CallStarted`, `CallFinished`) are answered in order, since the guest waits for them; the
//!   flow rules already checked that a scope it enters is one of the calls in flight, unchanged.
//! - a call that settles takes its scope with it, as `forget_call` does in-process.
//! - streams: the subscription is the server's, its events are sent to the worker as frames,
//!   and dropped when the worker falls behind (`WorkerConn::stream_event`).
//! - the deadlines: each call and config change has the wall-clock cap; missing it crashes the
//!   instance, as in-process.

use super::messages::{ExportKind, ExportResult};
use super::server::{Inbound, RemoteInstance, WorkerPlan};
use crate::bridge::{BridgeError, Context, in_call_context};
use crate::host_call::{HostCall, HostReply};
use crate::manager::{Actor, CallError, Interrupted, Outcome, Reply, settle, with_output_tail};
use crate::runtime::{Msg, Shared};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::{AcqRel, Relaxed};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio::task::{AbortHandle, JoinSet};

/// What an export in flight is for.
enum Purpose {
    /// A routed service call, with its context's id: the scope it may leave behind.
    Call {
        reply: Reply,
        context: String,
    },
    Config(oneshot::Sender<()>),
}

struct InFlight {
    purpose: Purpose,
    started: Instant,
    deadline: Instant,
}

/// An open stream: its forwarding task, and whether the worker's `EventStream` was answered.
struct Stream {
    task: AbortHandle,
    req_id: u64,
    answered: Arc<AtomicBool>,
}

struct Run {
    inst: RemoteInstance,
    sh: Arc<Shared>,
    flights: HashMap<u64, InFlight>,
    /// The scope the guest last entered and hasn't left, as the bus knows it.
    current: Option<Context>,
    streams: HashMap<u64, Stream>,
    host_calls: JoinSet<()>,
}

impl Drop for Run {
    fn drop(&mut self) {
        for s in self.streams.values() {
            s.task.abort();
        }
    }
}

type Ready = Option<oneshot::Sender<Result<(), String>>>;

/// Run one instance of an async plugin in the plugin worker until it stops, reloads or crashes.
pub(crate) async fn run_instance(
    actor: &Actor,
    plan: &WorkerPlan,
    rx: &mut mpsc::Receiver<Msg>,
    ready: &mut Ready,
) -> Outcome {
    let sh = actor.shared.clone();
    // Drop a stale abort request aimed at the previous instance.
    let _ = tokio::time::timeout(Duration::ZERO, sh.abort.notified()).await;
    sh.consecutive_timeouts.store(0, Relaxed);
    let fail = |ready: &mut Ready, e: String| {
        if let Some(r) = ready.take() {
            let _ = r.send(Err(e.clone()));
        }
        Outcome::Crashed(e, None)
    };
    let inst = match RemoteInstance::new(plan, sh.clone()).await {
        Ok(i) => i,
        Err(e) => return fail(ready, e),
    };
    let config = sh.config_json.lock().unwrap().clone();
    actor.sync_lan_config(&config).await;
    let mut run = Run {
        inst,
        sh: sh.clone(),
        flights: HashMap::new(),
        current: None,
        streams: HashMap::new(),
        host_calls: JoinSet::new(),
    };
    if let Err(e) = run.init(config).await {
        return fail(ready, e);
    }
    actor.announce_running(ready).await;
    let outcome = run.serve(actor, rx).await;
    // The instance may have gone down inside a call's scope.
    sh.bridge.call_finished(&sh.id);
    outcome
}

impl Run {
    /// `init`, serving its host calls, with the init deadline. `Err`: why it failed.
    async fn init(&mut self, config: String) -> Result<(), String> {
        let started = Instant::now();
        let req = match self.inst.conn.call_export(self.inst.id, ExportKind::Init { config }) {
            Ok(Ok(req)) => req,
            Ok(Err(e)) => return Err(format!("init failed: {e}")),
            Err(e) => return Err(e),
        };
        let deadline = tokio::time::Instant::from_std(started + self.sh.policy.init_timeout);
        let r = loop {
            tokio::select! {
                m = self.inst.rx.recv() => match m {
                    None => break Ok(Err(self.inst.conn.exit_reason())),
                    Some(Inbound::Done { req_id, result, mem_bytes, output }) if req_id == req => {
                        self.sh.stats.mem_bytes.store(mem_bytes, Relaxed);
                        break Ok(match result {
                            ExportResult::Ok(_) => Ok(Ok(())),
                            ExportResult::Plugin(e) => Ok(Err(e)),
                            ExportResult::Crash(m) => Err(with_output_tail(m, &output)),
                        });
                    }
                    // Nothing else is in flight.
                    Some(Inbound::Done { .. }) => {}
                    Some(Inbound::HostCall(req_id, call)) => self.host_call(req_id, call),
                    Some(Inbound::Crashed { message, output, .. }) => break Ok(Err(with_output_tail(message, &output))),
                    Some(Inbound::StreamClosed(stream)) => self.close_stream(stream),
                },
                () = tokio::time::sleep_until(deadline) => break Err(Interrupted::Timeout),
                () = self.sh.abort.notified() => break Err(Interrupted::Aborted),
                Some(_) = self.host_calls.join_next(), if !self.host_calls.is_empty() => {}
            }
        };
        match settle(r, &self.sh, started) {
            Ok(()) => Ok(()),
            Err(CallError::Plugin(m)) => Err(format!("init failed: {m}")),
            Err(CallError::Crash(m)) => Err(format!("init crashed: {m}")),
        }
    }

    async fn serve(&mut self, actor: &Actor, rx: &mut mpsc::Receiver<Msg>) -> Outcome {
        let t = self.sh.policy.call_timeout;
        loop {
            let next = self.flights.iter().min_by_key(|(_, f)| f.deadline).map(|(req, f)| (*req, f.deadline));
            let next_deadline = tokio::time::Instant::from_std(next.map_or_else(Instant::now, |(_, d)| d));
            tokio::select! {
                m = self.inst.rx.recv() => match m {
                    None => {
                        let why = self.inst.conn.exit_reason();
                        // Blamed on the plugin only if it was answering a call, as for sync plugins.
                        let reply = self.flights.drain().find_map(|(_, f)| match f.purpose {
                            Purpose::Call { reply, .. } => Some(reply),
                            Purpose::Config(_) => None,
                        });
                        return match reply {
                            Some(reply) => Outcome::Crashed(why, Some(reply)),
                            None => Outcome::WorkerLost(why),
                        };
                    }
                    Some(Inbound::HostCall(req_id, call)) => self.host_call(req_id, call),
                    Some(Inbound::Done { req_id, result, mem_bytes, output }) => {
                        self.sh.stats.mem_bytes.store(mem_bytes, Relaxed);
                        if let Some(outcome) = self.done(req_id, result, &output) {
                            return outcome;
                        }
                    }
                    Some(Inbound::Crashed { message, mem_bytes, output }) => {
                        self.sh.stats.mem_bytes.store(mem_bytes, Relaxed);
                        return Outcome::Crashed(with_output_tail(message, &output), None);
                    }
                    Some(Inbound::StreamClosed(stream)) => self.close_stream(stream),
                },
                () = tokio::time::sleep_until(next_deadline), if next.is_some() => {
                    let Some(f) = next.and_then(|(req, _)| self.flights.remove(&req)) else { continue };
                    let m = match settle::<()>(Err(Interrupted::Timeout), &self.sh, f.started) {
                        Err(CallError::Crash(m)) => m,
                        _ => "call timed out (wall clock)".into(),
                    };
                    return match f.purpose {
                        Purpose::Call { reply, .. } => Outcome::Crashed(m, Some(reply)),
                        Purpose::Config(ack) => {
                            let _ = ack.send(());
                            Outcome::Crashed(m, None)
                        }
                    };
                }
                () = self.sh.abort.notified() => {
                    return Outcome::Crashed("abandoned after repeatedly missing service-call deadlines".into(), None);
                }
                Some(_) = self.host_calls.join_next(), if !self.host_calls.is_empty() => {}
                m = rx.recv() => match m {
                    None => return Outcome::Stop(None),
                    // The caller already gave up (deadline passed): don't run it at all.
                    Some(Msg::ServiceCall(_, reply)) if reply.is_closed() => {}
                    Some(Msg::ServiceCall(call, reply)) => {
                        let calls = self.flights.values().filter(|f| matches!(f.purpose, Purpose::Call { .. })).count();
                        if calls >= self.sh.policy.max_inflight_calls.max(1) {
                            let _ = reply.send(Err(BridgeError::Unavailable(format!("plugin {} is busy", self.sh.id))));
                            continue;
                        }
                        // The scope the guest may enter for it (`call-scope`): its context, as sent.
                        let mut call = call;
                        let context = call.context.get_or_insert_with(crate::draft_v0_3::mint_context).id.clone();
                        match self.inst.conn.call_export(self.inst.id, ExportKind::OnServiceCall(call.into())) {
                            Ok(Ok(req)) => {
                                let started = Instant::now();
                                let purpose = Purpose::Call { reply, context };
                                self.flights.insert(req, InFlight { purpose, started, deadline: started + t });
                            }
                            Ok(Err(e)) => drop(reply.send(Err(e))),
                            // The worker is gone; the route closing says so next.
                            Err(why) => drop(reply.send(Err(BridgeError::Unavailable(why)))),
                        }
                    }
                    // The draft has no `on-event`/`on-timer`: the plugin awaits streams and `sleep`.
                    Some(Msg::Event(_) | Msg::Timer(_)) => {}
                    Some(Msg::Stop(ack)) => return Outcome::Stop(Some(ack)),
                    Some(Msg::Reload(ack)) => {
                        let _ = ack.send(());
                        return Outcome::Reload;
                    }
                    Some(Msg::Reconfigure(config, ack)) => {
                        actor.sync_lan_config(&config).await;
                        match self.inst.conn.call_export(self.inst.id, ExportKind::OnConfigChanged { config }) {
                            Ok(Ok(req)) => {
                                let started = Instant::now();
                                let purpose = Purpose::Config(ack);
                                self.flights.insert(req, InFlight { purpose, started, deadline: started + t });
                            }
                            Ok(Err(_)) | Err(_) => {
                                let _ = ack.send(());
                                return Outcome::Reload;
                            }
                        }
                    }
                },
            }
        }
    }

    /// An export finished. `Some`: the instance is done for.
    fn done(&mut self, req_id: u64, result: ExportResult, output: &str) -> Option<Outcome> {
        let f = self.flights.remove(&req_id)?;
        let r = match result {
            ExportResult::Ok(v) => Ok(Ok(v)),
            ExportResult::Plugin(e) => Ok(Err(e)),
            ExportResult::Crash(m) => Err(with_output_tail(m, output)),
        };
        let r = settle(Ok(r), &self.sh, f.started);
        match f.purpose {
            Purpose::Call { reply, context } => {
                // No longer the ambient scope if the guest never left it.
                if self.current.as_ref().is_some_and(|c| c.id == context) {
                    self.current = None;
                    self.sh.bridge.call_finished(&self.sh.id);
                }
                match r {
                    Ok(resp) => drop(reply.send(crate::draft_v0_3::parse_response(resp))),
                    Err(CallError::Plugin(e)) => drop(reply.send(Err(e))),
                    Err(CallError::Crash(m)) => return Some(Outcome::Crashed(m, Some(reply))),
                }
                None
            }
            Purpose::Config(ack) => {
                let _ = ack.send(());
                match r {
                    Ok(_) => {
                        tracing::info!(plugin = %self.sh.id, "applied new config without a restart");
                        None
                    }
                    Err(CallError::Plugin(_)) => Some(Outcome::Reload),
                    Err(CallError::Crash(m)) => Some(Outcome::Crashed(m, None)),
                }
            }
        }
    }

    fn host_call(&mut self, req_id: u64, call: HostCall) {
        let (conn, id) = (self.inst.conn.clone(), self.inst.id);
        match call {
            // Answered in order: the guest waits for these before its next host call.
            HostCall::CallStarted { context } => {
                self.current = Some(context.clone());
                self.sh.bridge.call_started(&self.sh.id, Some(context));
                conn.host_reply(id, req_id, HostReply::Done);
            }
            HostCall::CallFinished => {
                self.current = None;
                self.sh.bridge.call_finished(&self.sh.id);
                conn.host_reply(id, req_id, HostReply::Done);
            }
            HostCall::EventStream { stream, event_type, entity_ids } => {
                self.open_stream(req_id, stream, event_type, entity_ids);
            }
            call => {
                let (host, plugin, scope) = (self.inst.host.clone(), self.sh.id.clone(), self.current.clone());
                self.host_calls.spawn(async move {
                    let reply = in_call_context(&plugin, scope, host.handle(call)).await;
                    conn.host_reply(id, req_id, reply);
                });
            }
        }
    }

    /// Subscribe as the instance's `HostSide` does in-process (same limit, grants and
    /// filtering), then send its events to the worker until either end closes it.
    fn open_stream(&mut self, req_id: u64, stream: u64, event_type: String, entity_ids: Vec<String>) {
        let (conn, id) = (self.inst.conn.clone(), self.inst.id);
        self.streams.retain(|_, s| !s.task.is_finished());
        if self.streams.contains_key(&stream) {
            let e = BridgeError::Invalid(format!("stream {stream} is already open"));
            return conn.host_reply(id, req_id, HostReply::Error(e));
        }
        let answered = Arc::new(AtomicBool::new(false));
        let (host, once, plugin) = (self.inst.host.clone(), answered.clone(), self.sh.id.clone());
        let task = tokio::spawn(async move {
            let opened = host.event_stream(event_type, entity_ids).await;
            drop(host);
            // Answered once: here, or by `close_stream` if the guest gave up first.
            if once.swap(true, AcqRel) {
                return;
            }
            let mut events = match opened {
                Ok(rx) => rx,
                Err(e) => return conn.host_reply(id, req_id, HostReply::Error(e)),
            };
            conn.host_reply(id, req_id, HostReply::Done);
            while let Some(ev) = events.recv().await {
                if !conn.stream_event(id, stream, ev) {
                    tracing::warn!(plugin = %plugin, "the plugin worker is behind, dropping an event");
                }
            }
            conn.stream_ended(id, stream);
        });
        self.streams.insert(stream, Stream { task: task.abort_handle(), req_id, answered });
    }

    fn close_stream(&mut self, stream: u64) {
        let Some(s) = self.streams.remove(&stream) else { return };
        s.task.abort();
        if !s.answered.swap(true, AcqRel) {
            let e = BridgeError::Unavailable("the stream was closed".into());
            self.inst.conn.host_reply(self.inst.id, s.req_id, HostReply::Error(e));
        }
    }
}
