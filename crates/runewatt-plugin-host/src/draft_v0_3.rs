//! EXPERIMENTAL: `runewatt:plugin@0.3.0-draft` (WIT in `wit/experimental/v0.3.0-draft`), the
//! WASI 0.3 / component-model-async prototype. See docs/wasi-0.3-plan.md.
//!
//! Only loaded when `HostPolicy::experimental_async` is on, on a separate engine with
//! component-model async enabled (the stable engine refuses async components outright).
//!
//! The interfaces that never wait are 0.2's, reused through `with:` so the types and the
//! host code are literally the same. The four async imports (`services.call`, `events.subscribe`,
//! `timers.sleep`, `http.fetch`) go through a clone of the store's [`Link`], so no
//! `&mut PluginState` is held across an `await` and other tasks in the same instance keep running.
//!
//! The instance runs differently from the sync worlds: instead of the actor calling one
//! export at a time, the whole life of the instance is one `run_concurrent` scope in which
//! `lifecycle.run` (the plugin's main task) and up to `max_inflight_calls` service calls are
//! in flight at once.

use crate::bridge::{self as b, BridgeError};
use crate::host_call::{CallScope, Link};
use crate::manager::{Actor, CallError, Outcome, StartError, describe_error, new_store};
use crate::runtime::{Msg, PluginState, Shared};
use crate::v0_2::{call_to, error_from, event_to, http_resp_to, now_ms, outgoing_from, service_desc_from};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use serde_json::Value;
use std::pin::Pin;
use std::sync::atomic::Ordering::Relaxed;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use wasmtime::AsContextMut;
use wasmtime::StoreContextMut;
use wasmtime::component::{Accessor, Destination, HasSelf, Linker, StreamProducer, StreamReader, StreamResult};

wasmtime::component::bindgen!({
    path: ["../../wit/v0.2.0", "../../wit/experimental/v0.3.0-draft"],
    world: "runewatt:plugin/plugin@0.3.0-draft",
    imports: { default: async },
    exports: { default: async | store },
    with: {
        "runewatt:plugin/types@0.2.0": crate::v0_2::runewatt::plugin::types,
        "runewatt:plugin/host@0.2.0": crate::v0_2::runewatt::plugin::host,
        "runewatt:plugin/entities@0.2.0": crate::v0_2::runewatt::plugin::entities,
        "runewatt:plugin/storage@0.2.0": crate::v0_2::runewatt::plugin::storage,
        "runewatt:plugin/log@0.2.0": crate::v0_2::runewatt::plugin::log,
        "runewatt:plugin/config@0.2.0": crate::v0_2::runewatt::plugin::config,
    },
});

pub(crate) use self::PluginPre as Pre;
use self::runewatt::plugin0_3_0_draft as draft;
use crate::v0_2::runewatt::plugin::types as t;

/// The contract version `host.info` reports to draft plugins.
pub const API_VERSION: &str = "0.3.0-draft";

/// How often the CPU budget is topped up. Async instances run continuously, so fuel is a
/// rate (`async_fuel_per_sec`), not a per-call allowance.
pub(crate) const REFUEL_TICK: Duration = Duration::from_millis(100);

/// When the CPU budget is next topped up: [`REFUEL_TICK`] after the last top-up.
///
/// It's checked each time the store's event loop turns instead of on a timer, so an idle
/// plugin doesn't wake ten times a second to be handed fuel it won't use. That's safe because
/// `run_concurrent` polls its future (the select loop holding [`Refuel::due`]) at the start of
/// every turn, before it resumes any guest work: after a fuel yield, a finished host call or
/// a new message. A guest can only spend fuel in such a turn, so it is topped up before it
/// runs, as often as the timer did, and the turns between come at least as often as a
/// timer's wake-up would have.
#[derive(Default)]
pub(crate) struct Refuel {
    last: Option<tokio::time::Instant>,
}

impl Refuel {
    /// Ready when a top-up is due: the first time, then once [`REFUEL_TICK`] has passed since
    /// the last. Registers no waker; the event loop's next turn polls it again.
    pub(crate) fn due(&mut self) -> impl Future<Output = ()> + '_ {
        std::future::poll_fn(
            move |_| if self.due_at(tokio::time::Instant::now()) { Poll::Ready(()) } else { Poll::Pending },
        )
    }

    /// Whether a top-up is due at `now`; if it is, it counts as done.
    fn due_at(&mut self, now: tokio::time::Instant) -> bool {
        if self.last.is_some_and(|last| now.duration_since(last) < REFUEL_TICK) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

type D = HasSelf<PluginState>;

pub(crate) fn add_to_linker(linker: &mut Linker<PluginState>) -> wasmtime::Result<()> {
    Plugin::add_to_linker::<PluginState, D>(linker, |s| s)
}

fn link(acc: &Accessor<PluginState, D>) -> Link {
    acc.with(|mut a| a.get().link.clone())
}

// ------------------------------------------------------------------ sync imports

impl draft::services::Host for PluginState {
    async fn register(&mut self, d: t::ServiceDescription) -> Result<(), t::Error> {
        Ok(self.link.service_register(service_desc_from(d)?).await?)
    }
}

impl draft::events::Host for PluginState {
    async fn fire(&mut self, event_type: String, data: String) -> Result<(), t::Error> {
        Ok(self.link.event_fire(event_type, data).await?)
    }
}

impl draft::timers::Host for PluginState {
    async fn now_ms(&mut self) -> u64 {
        now_ms()
    }
}

impl draft::http::Host for PluginState {}

impl draft::call_scope::Host for PluginState {
    async fn enter(&mut self, id: String) -> Result<(), t::Error> {
        let Some(ctx) = self.inflight.get(&id).cloned() else {
            return Err(t::Error::Invalid(format!("no incoming call with context {id} is in flight")));
        };
        self.link.call_started(ctx.clone()).await;
        self.current_call = Some(ctx);
        Ok(())
    }

    async fn leave(&mut self) {
        if self.current_call.take().is_some() {
            self.link.call_finished().await;
        }
    }
}

/// The call a settled incoming call leaves behind: no longer enterable, and no longer the
/// ambient context if the guest never left its scope (a trap, or an SDK without call-scope).
fn forget_call(acc: &Accessor<PluginState>, shared: &Shared, id: &str) {
    let was_current = acc.with(|mut a| {
        let st = a.get();
        st.inflight.remove(id);
        let current = st.current_call.as_ref().is_some_and(|c| c.id == id);
        if current {
            st.current_call = None;
        }
        current
    });
    if was_current {
        shared.bridge.call_finished(&shared.id);
    }
}

/// A context id for a routed call that arrived without one (the server always sends one).
pub(crate) fn mint_context() -> b::Context {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    b::Context { id: format!("plugin-call-{}", NEXT.fetch_add(1, Relaxed)), parent_id: None, user_id: None }
}

// ------------------------------------------------------------------ async imports

impl draft::services::HostWithStore<PluginState> for D {
    async fn call(acc: &Accessor<PluginState, Self>, c: t::OutgoingCall) -> Result<Option<String>, t::Error> {
        let (call, data) = outgoing_from(c);
        // Captured now, while the guest is still inside the scope it made the call from: by
        // the time the call is routed the guest may be running another call.
        let (link, parent) = acc.with(|mut a| {
            let st = a.get();
            (st.link.clone(), st.current_call.clone())
        });
        Ok(link.service_call_in(call, data, CallScope::Pinned(parent)).await?)
    }
}

impl draft::http::HostWithStore<PluginState> for D {
    async fn fetch(acc: &Accessor<PluginState, Self>, r: t::HttpRequest) -> Result<t::HttpResponse, t::Error> {
        let resp = link(acc).http_fetch(r.method, r.url, r.headers, r.body, r.timeout_ms).await?;
        Ok(http_resp_to(resp))
    }
}

impl draft::timers::HostWithStore<PluginState> for D {
    async fn sleep(_acc: &Accessor<PluginState, Self>, ms: u64) {
        // Bounded only by the instance's lifetime: dropping the store cancels the wait.
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
}

impl draft::events::HostWithStore<PluginState> for D {
    async fn subscribe(
        acc: &Accessor<PluginState, Self>,
        s: t::Subscription,
    ) -> Result<StreamReader<t::Event>, t::Error> {
        let rx = link(acc).event_stream(s.event_type, s.entity_ids).await?;
        acc.with(|mut a| StreamReader::new(&mut a, EventStream { rx }))
            .map_err(|e| t::Error::Internal(format!("opening the stream: {e}")))
    }
}

/// Feeds a subscription's channel into a guest `stream<event>`. When the guest drops the
/// stream the producer is dropped with it, closing the channel, which ends the forwarding task.
struct EventStream {
    rx: mpsc::Receiver<b::Event>,
}

impl<T> StreamProducer<T> for EventStream {
    type Item = t::Event;
    type Buffer = Option<t::Event>;

    fn poll_produce<'a>(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        _store: StoreContextMut<'a, T>,
        mut dst: Destination<'a, Self::Item, Self::Buffer>,
        finish: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(ev)) => {
                dst.set_buffer(Some(event_to(ev)));
                Poll::Ready(Ok(StreamResult::Completed))
            }
            Poll::Ready(None) => Poll::Ready(Ok(StreamResult::Dropped)),
            Poll::Pending if finish => Poll::Ready(Ok(StreamResult::Cancelled)),
            Poll::Pending => Poll::Pending,
        }
    }
}

// ------------------------------------------------------------------ instance

fn tail(acc: &Accessor<PluginState>) -> String {
    acc.with(|mut a| a.get().output.text())
}

/// A finished export call, as the actor sees it. Busy time is counted per call like the
/// sync worlds, so the UI's numbers mean the same thing.
fn settle<R>(
    acc: &Accessor<PluginState>,
    shared: &Shared,
    started: Instant,
    r: Result<wasmtime::Result<Result<R, t::Error>>, tokio::time::error::Elapsed>,
) -> Result<R, CallError> {
    shared.stats.busy_ns.fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
    shared.stats.calls.fetch_add(1, Relaxed);
    match r {
        Err(_) => Err(CallError::Crash("call timed out (wall clock)".into())),
        Ok(Err(e)) => Err(CallError::Crash(describe_error(&e, &tail(acc)))),
        Ok(Ok(Err(e))) => Err(CallError::Plugin(error_from(e))),
        Ok(Ok(Ok(v))) => Ok(v),
    }
}

pub(crate) fn parse_response(resp: Option<String>) -> b::BridgeResult<Option<Value>> {
    match resp {
        None => Ok(None),
        Some(s) => serde_json::from_str(&s)
            .map(Some)
            .map_err(|e| BridgeError::Internal(format!("plugin returned invalid JSON: {e}"))),
    }
}

/// Run one instance of an async plugin until it stops, reloads or crashes.
///
/// Differences from the sync actor loop, by design of the draft contract:
/// - Events and timers aren't delivered as calls (the draft has no `on-event`/`on-timer`):
///   the plugin awaits streams and `sleep` in its own tasks. Stray `Msg::Event`/`Msg::Timer`
///   messages are dropped.
/// - Service calls run concurrently with each other and with `run`.
/// - There's no `shutdown` export: stop and reload cancel the plugin's tasks by dropping the
///   store.
pub(crate) async fn run_instance(
    actor: &Actor,
    pre: &Pre<PluginState>,
    rx: &mut mpsc::Receiver<Msg>,
    ready: &mut Option<oneshot::Sender<Result<(), String>>>,
) -> Outcome {
    let sh = actor.shared.clone();
    // Drop a stale abort request aimed at the previous instance.
    let _ = tokio::time::timeout(Duration::ZERO, sh.abort.notified()).await;
    sh.consecutive_timeouts.store(0, Relaxed);
    let fail = |ready: &mut Option<oneshot::Sender<Result<(), String>>>, e: String| StartError::Crashed(e).fail(ready);

    let per_tick = (sh.policy.async_fuel_per_sec / (1000 / REFUEL_TICK.as_millis() as u64)).max(1);
    // No actor-side timers in this world: the store's link keeps the server side alive.
    let mut store = match new_store(&actor.engine, &sh, actor.wire_loopback) {
        Ok((s, _host)) => s,
        Err(e) => return fail(ready, e),
    };
    store.data_mut().api_version = API_VERSION;
    let _ = store.set_fuel(per_tick);
    let plugin = match pre.instantiate_async(&mut store).await {
        Ok(p) => p,
        Err(e) => {
            let msg = describe_error(&e, &store.data().output.text());
            return fail(ready, msg);
        }
    };
    let config = sh.config_json.lock().unwrap().clone();
    actor.sync_lan_config(&config).await;

    let scope = store.run_concurrent(async |acc| -> Outcome {
        let lifecycle = plugin.runewatt_plugin0_3_0_draft_lifecycle();
        let handlers = plugin.runewatt_plugin0_3_0_draft_handlers();
        let mut refuel = Refuel::default();

        // init: `run` and service calls only start once it has returned ok.
        let started = Instant::now();
        let init = async {
            let call = lifecycle.call_init(acc, config.clone());
            let mut call = std::pin::pin!(tokio::time::timeout(sh.policy.init_timeout, call));
            loop {
                tokio::select! {
                    r = &mut call => break r,
                    _ = refuel.due() => acc.with(|mut a| { let _ = a.as_context_mut().set_fuel(per_tick); }),
                }
            }
        }
        .await;
        if let Err(e) = settle(acc, &sh, started, init) {
            return StartError::from_init(e).fail(ready);
        }
        actor.announce_running(ready).await;

        let t = sh.policy.call_timeout;
        let mut run = std::pin::pin!(lifecycle.call_run(acc));
        let mut run_done = false;
        let mut calls = FuturesUnordered::new();
        loop {
            tokio::select! {
                r = &mut run, if !run_done => match r {
                    Ok(Ok(())) => {
                        // A plugin that only answers calls: keep serving.
                        tracing::debug!(plugin = %sh.id, "run returned");
                        run_done = true;
                    }
                    Ok(Err(e)) => return Outcome::Crashed(format!("run failed: {}", error_from(e)), None),
                    Err(e) => return Outcome::Crashed(describe_error(&e, &tail(acc)), None),
                },
                Some((reply, started, id, r)) = calls.next(), if !calls.is_empty() => {
                    let reply: crate::manager::Reply = reply;
                    let id: String = id;
                    forget_call(acc, &sh, &id);
                    match settle(acc, &sh, started, r) {
                        Ok(resp) => { let _ = reply.send(parse_response(resp)); }
                        Err(CallError::Plugin(e)) => { let _ = reply.send(Err(e)); }
                        Err(CallError::Crash(m)) => return Outcome::Crashed(m, Some(reply)),
                    }
                }
                _ = refuel.due() => acc.with(|mut a| { let _ = a.as_context_mut().set_fuel(per_tick); }),
                () = sh.abort.notified() => {
                    return Outcome::Crashed("abandoned after repeatedly missing service-call deadlines".into(), None);
                }
                m = rx.recv() => match m {
                    None => return Outcome::Stop(None),
                    // The caller already gave up (deadline passed): don't run it at all.
                    Some(Msg::ServiceCall(_, reply)) if reply.is_closed() => {}
                    Some(Msg::ServiceCall(call, reply)) => {
                        if calls.len() >= sh.policy.max_inflight_calls.max(1) {
                            let _ = reply.send(Err(BridgeError::Unavailable(format!("plugin {} is busy", sh.id))));
                            continue;
                        }
                        // Calls overlap, so the host can't tell from the outside which call a
                        // host call belongs to: the guest says so with `call-scope.enter`,
                        // which accepts only the calls registered here.
                        let mut call = call;
                        let ctx = call.context.get_or_insert_with(mint_context).clone();
                        let id = ctx.id.clone();
                        acc.with(|mut a| a.get().inflight.insert(id.clone(), ctx));
                        let call = call_to(call);
                        calls.push(async move {
                            let started = Instant::now();
                            let r = tokio::time::timeout(t, handlers.call_on_service_call(acc, call)).await;
                            (reply, started, id, r)
                        });
                    }
                    Some(Msg::Event(_) | Msg::Timer(_)) => {}
                    Some(Msg::Stop(ack)) => return Outcome::Stop(Some(ack)),
                    Some(Msg::Reload(ack)) => {
                        let _ = ack.send(());
                        return Outcome::Reload;
                    }
                    Some(Msg::Reconfigure(config, ack)) => {
                        sh.bridge.media_relay_revoke(&sh.id, None).await;
                        actor.sync_lan_config(&config).await;
                        let started = Instant::now();
                        let r = tokio::time::timeout(t, handlers.call_on_config_changed(acc, config)).await;
                        let _ = ack.send(());
                        match settle(acc, &sh, started, r) {
                            Ok(()) => tracing::info!(plugin = %sh.id, "applied new config without a restart"),
                            Err(CallError::Plugin(_)) => return Outcome::Reload,
                            Err(CallError::Crash(m)) => return Outcome::Crashed(m, None),
                        }
                    }
                },
            }
        }
    });
    let outcome = scope.await;
    // The instance may have gone down inside a call's scope.
    sh.bridge.call_finished(&sh.id);
    match outcome {
        Ok(outcome) => outcome,
        Err(e) => {
            let msg = describe_error(&e, &store.data().output.text());
            fail(ready, msg)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Wake, Waker};

    struct Count(AtomicUsize);
    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn fuel_is_due_at_once_then_every_tick() {
        let t0 = tokio::time::Instant::now();
        let ms = Duration::from_millis;
        let mut refuel = Refuel::default();
        assert!(refuel.due_at(t0), "the first top-up is at once, as an interval's first tick");
        assert!(!refuel.due_at(t0));
        assert!(!refuel.due_at(t0 + REFUEL_TICK - ms(1)));
        assert!(refuel.due_at(t0 + REFUEL_TICK));
        assert!(!refuel.due_at(t0 + REFUEL_TICK + ms(50)));
        // Idle for a minute: one top-up when it's next looked at, not 600.
        let later = t0 + REFUEL_TICK + Duration::from_secs(60);
        assert!(refuel.due_at(later));
        assert!(!refuel.due_at(later));
        assert!(refuel.due_at(later + REFUEL_TICK));
    }

    #[test]
    fn waiting_for_fuel_wakes_nobody() {
        let wakes = Arc::new(Count(AtomicUsize::new(0)));
        let waker = Waker::from(wakes.clone());
        let mut cx = Context::from_waker(&waker);
        let mut refuel = Refuel::default();
        assert!(std::pin::pin!(refuel.due()).poll(&mut cx).is_ready());
        for _ in 0..3 {
            assert!(std::pin::pin!(refuel.due()).poll(&mut cx).is_pending());
        }
        std::thread::sleep(REFUEL_TICK);
        assert!(std::pin::pin!(refuel.due()).poll(&mut cx).is_ready());
        assert_eq!(wakes.0.load(Ordering::SeqCst), 0, "no timer, so nothing to wake");
    }
}
