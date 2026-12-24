//! The server's side of a worker connection. The actor, `Shared`, `HostSide`, timers,
//! subscriptions, supervision and every capability check stay here: a [`RemoteInstance`]
//! stands in for the in-process `Instance`, sends each export to the worker and answers the
//! worker's host calls through the instance's [`HostSide`] while it runs. An async instance
//! is driven by `remote_async.rs` instead, on the same connection.
//!
//! The worker is untrusted. Its frames are capped at [`MAX_FRAME`], checked against the
//! backpressure rules ([`Flow`]), and anything wrong ends the connection: the worker is killed,
//! and every instance on it crashes with "plugin worker exited".

use super::WorkerCommand;
use super::flow::{Flow, Verdict, Violation};
use super::frame::{self, FrameError, MAX_FRAME, MAX_REPLY_FRAME};
use super::messages::{
    Api, ExportKind, ExportResult, Frame, FromWorker, Lockdown, PROTOCOL_VERSION, ToWorker, UndeclaredExtension,
};
use crate::bridge::{BridgeError, Context, Event, ServiceCall};
use crate::host_call::{HostCall, HostReply};
use crate::manager::{CallError, guarded, settle, with_output_tail};
use crate::policy::EngineKind;
use crate::runtime::{HostSide, Shared};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// How long the worker gets to answer `Hello` or a `LoadComponent`.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const LOAD_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a retiring worker gets for each step of its exit.
const RETIRE_WAIT: Duration = Duration::from_secs(2);
/// How long the worker gets to confirm `DropInstance` before it is killed. A store it can't
/// let go of is a stuck worker.
const DROP_WAIT: Duration = Duration::from_secs(2);
/// A worker that lived this long before dying starts the backoff over.
const STABLE_AFTER: Duration = Duration::from_secs(60);
/// The wait before starting a worker again after one died quickly: doubling from the base
/// with each quick death in a row, up to the cap.
const RESPAWN_BASE: Duration = Duration::from_millis(250);
const RESPAWN_MAX: Duration = Duration::from_secs(15);
/// Bytes of stream events queued for the worker and not yet written, all instances together.
/// Past this, new events are dropped, as an in-process stream drops them when full: a worker
/// that stops reading can't make the server hold every event for it.
const MAX_QUEUED_EVENT_BYTES: usize = 8 << 20;

/// What reaches a [`RemoteInstance`] from its worker.
pub(super) enum Inbound {
    HostCall(u64, HostCall),
    Done {
        req_id: u64,
        result: ExportResult,
        mem_bytes: u64,
        output: String,
    },
    /// An async instance died outside an export.
    Crashed {
        message: String,
        mem_bytes: u64,
        output: String,
    },
    /// An async instance dropped the stream with this number.
    StreamClosed(u64),
}

/// A frame on its way to the worker. A stream event's carries a [`Ticket`], so the bytes of
/// events not yet written are known.
struct Outgoing {
    bytes: Vec<u8>,
    _ticket: Option<Ticket>,
}

impl AsRef<[u8]> for Outgoing {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

impl From<Vec<u8>> for Outgoing {
    fn from(bytes: Vec<u8>) -> Self {
        Outgoing { bytes, _ticket: None }
    }
}

/// Counts its bytes as queued until it's dropped, which the writer does once they're written.
struct Ticket {
    queued: Arc<AtomicUsize>,
    n: usize,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.queued.fetch_sub(self.n, Ordering::Relaxed);
    }
}

/// Who waits for a reply to one of the server's requests.
enum Waiter {
    Reply(oneshot::Sender<FromWorker>),
    /// `DropInstance`: the reply lets frames for this instance count as violations again.
    Dropped(u64),
}

#[derive(Default)]
struct ConnState {
    flow: Flow,
    pending: HashMap<u64, Waiter>,
    routes: HashMap<u64, mpsc::UnboundedSender<Inbound>>,
    /// Components compiled in this worker, by engine and digest.
    loaded: HashSet<(EngineKind, String)>,
    /// Why the connection ended, once it has.
    dead: Option<String>,
    /// When it ended.
    died_at: Option<Instant>,
}

/// One worker process (or, in tests, anything at the other end of a stream).
pub(crate) struct WorkerConn {
    out: mpsc::UnboundedSender<Outgoing>,
    /// Stream events' bytes queued and not yet written.
    queued_events: Arc<AtomicUsize>,
    state: Mutex<ConnState>,
    next_req: AtomicU64,
    next_instance: AtomicU64,
    /// Dropped to end the connection: the child process (killed on drop) and the I/O tasks.
    guard: Mutex<Option<Guard>>,
    /// The worker's process id, when it is a process.
    pid: Option<u32>,
    started: Instant,
    /// How the worker says it locked itself down, from `Hello`.
    lockdown: Mutex<Lockdown>,
}

struct Guard {
    child: Option<Box<dyn Send>>,
    reader: JoinHandle<()>,
    writer: JoinHandle<()>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.reader.abort();
        self.writer.abort();
    }
}

impl Guard {
    /// After `Shutdown`: let the writer send it and the worker exit (the reader sees the
    /// socket close), a few seconds each at most, then drop the child (killing it if it's
    /// still there).
    fn retire(mut self) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
        rt.spawn(async move {
            let _ = tokio::time::timeout(RETIRE_WAIT, &mut self.writer).await;
            let _ = tokio::time::timeout(RETIRE_WAIT, &mut self.reader).await;
            drop(self.child.take());
        });
    }
}

impl Drop for WorkerConn {
    /// The last user is gone (the manager was dropped): ask the worker to exit.
    fn drop(&mut self) {
        let guard = self.guard.get_mut().unwrap().take();
        if let Some(guard) = guard {
            let _ = self.send(0, 0, ToWorker::Shutdown);
            guard.retire();
        }
    }
}

impl WorkerConn {
    /// Take over a connection, check the protocol version, and start reading. `child` is
    /// whatever keeps the worker process alive (dropping it kills the worker), `pid` its id.
    pub(crate) async fn start<S>(io: S, child: Option<Box<dyn Send>>, pid: Option<u32>) -> Result<Arc<Self>, String>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (reader, writer) = tokio::io::split(io);
        let (out, frames) = mpsc::unbounded_channel();
        let conn = Arc::new(WorkerConn {
            out,
            queued_events: Arc::default(),
            state: Mutex::new(ConnState::default()),
            next_req: AtomicU64::new(1),
            next_instance: AtomicU64::new(1),
            guard: Mutex::new(None),
            pid,
            started: Instant::now(),
            lockdown: Mutex::default(),
        });
        let w = Arc::downgrade(&conn);
        let writer = tokio::spawn(async move {
            if let Err(e) = frame::write_all(writer, frames).await
                && let Some(conn) = w.upgrade()
            {
                conn.die(format!("plugin worker exited (write failed: {e})"));
            }
        });
        let reader = tokio::spawn(read_loop(Arc::downgrade(&conn), reader));
        *conn.guard.lock().unwrap() = Some(Guard { child, reader, writer });
        let hello =
            tokio::time::timeout(HANDSHAKE_TIMEOUT, conn.request(0, ToWorker::Hello { version: PROTOCOL_VERSION }));
        match hello.await {
            Ok(Ok(FromWorker::Hello { version, lockdown })) if version == PROTOCOL_VERSION => {
                if let Some(e) = &lockdown.landlock_error {
                    tracing::warn!("plugin worker runs without Landlock: {e}");
                }
                *conn.lockdown.lock().unwrap() = lockdown;
                Ok(conn)
            }
            Ok(Ok(FromWorker::Hello { version, .. })) => {
                let v = Violation::Version(version).to_string();
                conn.die(format!("plugin worker refused: {v}"));
                Err(v)
            }
            Ok(Ok(other)) => {
                let m = format!("plugin worker answered Hello with {other:?}");
                conn.die(m.clone());
                Err(m)
            }
            Ok(Err(e)) => Err(e),
            Err(_) => {
                conn.die("plugin worker did not answer Hello".into());
                Err("plugin worker did not answer Hello".into())
            }
        }
    }

    pub(super) fn is_dead(&self) -> bool {
        self.state.lock().unwrap().dead.is_some()
    }

    pub(super) fn exit_reason(&self) -> String {
        self.state.lock().unwrap().dead.clone().unwrap_or_else(|| "plugin worker exited".into())
    }

    /// Why and when the connection ended (now, if it hasn't).
    fn death(&self) -> (String, Instant) {
        let s = self.state.lock().unwrap();
        (s.dead.clone().unwrap_or_else(|| "plugin worker exited".into()), s.died_at.unwrap_or_else(Instant::now))
    }

    /// End the connection: kill the worker, and fail everything waiting on it.
    pub(crate) fn die(&self, reason: String) {
        let (pending, routes) = {
            let mut s = self.state.lock().unwrap();
            if s.dead.is_some() {
                return;
            }
            tracing::warn!("{reason}");
            s.dead = Some(reason);
            s.died_at = Some(Instant::now());
            (std::mem::take(&mut s.pending), std::mem::take(&mut s.routes))
        };
        // Dropping the senders wakes every waiter with "plugin worker exited".
        drop((pending, routes));
        let guard = self.guard.lock().unwrap().take();
        drop(guard);
    }

    /// Encode and queue one frame.
    fn send(&self, req_id: u64, instance: u64, msg: ToWorker) -> Result<(), String> {
        let max = msg.max_frame();
        let bytes = frame::encode(&Frame { req_id, instance, msg }, max).map_err(|e| e.to_string())?;
        self.out.send(bytes.into()).map_err(|_| self.exit_reason())
    }

    /// Send an event to an async instance's stream, unless the events already queued for the
    /// worker are over [`MAX_QUEUED_EVENT_BYTES`] or it's too large for a frame: then it's
    /// dropped (`false`).
    pub(super) fn stream_event(&self, instance: u64, stream: u64, event: Event) -> bool {
        let msg = ToWorker::StreamEvent(event.into());
        let Ok(bytes) = frame::encode(&Frame { req_id: stream, instance, msg }, MAX_FRAME) else { return false };
        let n = bytes.len();
        if self.queued_events.fetch_add(n, Ordering::Relaxed) + n > MAX_QUEUED_EVENT_BYTES {
            self.queued_events.fetch_sub(n, Ordering::Relaxed);
            return false;
        }
        let ticket = Ticket { queued: self.queued_events.clone(), n };
        self.out.send(Outgoing { bytes, _ticket: Some(ticket) }).is_ok()
    }

    /// Tell an async instance its stream has ended.
    pub(super) fn stream_ended(&self, instance: u64, stream: u64) {
        let _ = self.send(stream, instance, ToWorker::StreamEnded);
    }

    /// Send a request and wait for its reply.
    async fn request(&self, instance: u64, msg: ToWorker) -> Result<FromWorker, String> {
        let req_id = self.next_req.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut s = self.state.lock().unwrap();
            if let Some(why) = &s.dead {
                return Err(why.clone());
            }
            s.pending.insert(req_id, Waiter::Reply(tx));
        }
        if let Err(e) = self.send(req_id, instance, msg) {
            self.state.lock().unwrap().pending.remove(&req_id);
            return Err(e);
        }
        rx.await.map_err(|_| self.exit_reason())
    }

    /// Compile and type-check a component in the worker unless it already has it.
    pub(crate) async fn ensure_loaded(
        &self,
        digest: &str,
        wasm: &[u8],
        engine: EngineKind,
        api: Api,
        undeclared: &[UndeclaredExtension],
    ) -> Result<(), LoadError> {
        let key = (engine, digest.to_string());
        if self.state.lock().unwrap().loaded.contains(&key) {
            return Ok(());
        }
        let msg = ToWorker::LoadComponent {
            digest: digest.to_string(),
            wasm: wasm.to_vec(),
            engine,
            api,
            undeclared: undeclared.to_vec(),
        };
        match tokio::time::timeout(LOAD_TIMEOUT, self.request(0, msg)).await {
            Ok(Ok(FromWorker::Ok)) => {
                self.state.lock().unwrap().loaded.insert(key);
                Ok(())
            }
            Ok(Ok(FromWorker::Failed(e))) => Err(LoadError::Compile(e)),
            Ok(Ok(FromWorker::LinkFailed(e))) => Err(LoadError::Link(e)),
            Ok(Ok(other)) => Err(LoadError::Worker(format!("plugin worker answered LoadComponent with {other:?}"))),
            Ok(Err(e)) => Err(LoadError::Worker(e)),
            Err(_) => Err(LoadError::Worker("plugin worker took too long to compile the component".into())),
        }
    }

    /// A new instance handle with its route. `concurrent`: an async instance.
    fn add_instance(&self, concurrent: bool) -> Result<(u64, mpsc::UnboundedReceiver<Inbound>), String> {
        let id = self.next_instance.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        let mut s = self.state.lock().unwrap();
        if let Some(why) = &s.dead {
            return Err(why.clone());
        }
        s.flow.add(id, concurrent);
        s.routes.insert(id, tx);
        Ok((id, rx))
    }

    /// Drop an instance in the worker. Frames for it are discarded until the worker confirms,
    /// which it must do within [`DROP_WAIT`], or it is killed.
    fn drop_instance(self: &Arc<Self>, instance: u64) {
        let req_id = self.next_req.fetch_add(1, Ordering::Relaxed);
        {
            let mut s = self.state.lock().unwrap();
            if s.dead.is_some() {
                return;
            }
            s.routes.remove(&instance);
            s.flow.dropping(instance);
            s.pending.insert(req_id, Waiter::Dropped(instance));
        }
        let _ = self.send(req_id, instance, ToWorker::DropInstance);
        let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
        let conn = Arc::downgrade(self);
        rt.spawn(async move {
            tokio::time::sleep(DROP_WAIT).await;
            let Some(conn) = conn.upgrade() else { return };
            let stuck = conn.state.lock().unwrap().pending.contains_key(&req_id);
            if stuck {
                let secs = DROP_WAIT.as_secs();
                conn.die(format!("plugin worker killed: it did not drop instance {instance} within {secs} s"));
            }
        });
    }

    /// One frame from the worker. An error is a protocol violation.
    fn dispatch(&self, frame: Frame<FromWorker>) -> Result<(), Violation> {
        let Frame { req_id, instance, msg } = frame;
        let mut s = self.state.lock().unwrap();
        match msg {
            FromWorker::HostCall(call) => {
                if s.flow.host_call(instance, &call)? == Verdict::Accept
                    && let Some(route) = s.routes.get(&instance)
                {
                    let _ = route.send(Inbound::HostCall(req_id, call));
                }
            }
            FromWorker::Done { result, mem_bytes, output } => {
                if s.flow.done(instance, req_id)? == Verdict::Accept
                    && let Some(route) = s.routes.get(&instance)
                {
                    let _ = route.send(Inbound::Done { req_id, result, mem_bytes, output });
                }
            }
            FromWorker::Crashed { message, mem_bytes, output } => {
                if s.flow.async_only(instance, "Crashed")? == Verdict::Accept
                    && let Some(route) = s.routes.get(&instance)
                {
                    let _ = route.send(Inbound::Crashed { message, mem_bytes, output });
                }
            }
            FromWorker::StreamClosed => {
                if s.flow.async_only(instance, "StreamClosed")? == Verdict::Accept
                    && let Some(route) = s.routes.get(&instance)
                {
                    let _ = route.send(Inbound::StreamClosed(req_id));
                }
            }
            reply @ (FromWorker::Hello { .. } | FromWorker::Ok | FromWorker::Failed(_) | FromWorker::LinkFailed(_)) => {
                match s.pending.remove(&req_id).ok_or(Violation::UnexpectedReply(req_id))? {
                    Waiter::Reply(tx) => {
                        let _ = tx.send(reply);
                    }
                    Waiter::Dropped(instance) => s.flow.dropped(instance),
                }
            }
        }
        Ok(())
    }

    /// Start an export on `instance`, answering its `req_id`: refused while another runs on a
    /// sync instance (`Err`). Arguments too large for a frame are an error for the caller, not
    /// a crash (`Ok(Err)`). A service call's context is the scope an async instance may enter.
    pub(super) fn call_export(&self, instance: u64, kind: ExportKind) -> Result<Result<u64, BridgeError>, String> {
        let req_id = self.next_req.fetch_add(1, Ordering::Relaxed);
        let context: Option<Context> = match &kind {
            ExportKind::OnServiceCall(c) => c.context.clone(),
            _ => None,
        };
        let msg = ToWorker::CallExport { kind };
        let bytes = match frame::encode(&Frame { req_id, instance, msg }, MAX_FRAME) {
            Ok(b) => b,
            Err(e) => return Ok(Err(BridgeError::LimitExceeded(format!("too large for the plugin worker: {e}")))),
        };
        {
            let mut s = self.state.lock().unwrap();
            if let Some(why) = &s.dead {
                return Err(why.clone());
            }
            s.flow.start_export(instance, req_id, context)?;
        }
        self.out.send(bytes.into()).map(|()| Ok(req_id)).map_err(|_| self.exit_reason())
    }

    /// Answer a host call. A reply too large for a frame becomes an error the plugin sees.
    pub(super) fn host_reply(&self, instance: u64, req_id: u64, reply: HostReply) {
        let frame = Frame { req_id, instance, msg: ToWorker::HostReply(reply) };
        let bytes = match frame::encode(&frame, MAX_REPLY_FRAME) {
            Ok(b) => b,
            Err(e) => {
                let e = BridgeError::LimitExceeded(format!("host reply too large for the plugin worker: {e}"));
                let msg = ToWorker::HostReply(HostReply::Error(e));
                match frame::encode(&Frame { req_id, instance, msg }, MAX_FRAME) {
                    Ok(b) => b,
                    Err(_) => return,
                }
            }
        };
        // Cleared before sending, so the worker's next call can't arrive first.
        self.state.lock().unwrap().flow.host_replied(instance);
        let _ = self.out.send(bytes.into());
    }
}

async fn read_loop<R: AsyncRead + Unpin>(weak: std::sync::Weak<WorkerConn>, mut reader: R) {
    loop {
        let r = frame::read_frame::<_, Frame<FromWorker>>(&mut reader, MAX_FRAME).await;
        let Some(conn) = weak.upgrade() else { return };
        let err = match r {
            Ok((frame, _)) => match conn.dispatch(frame) {
                Ok(()) => continue,
                Err(v) => format!("plugin worker killed: protocol violation: {v}"),
            },
            // A worker that dies with our bytes unread resets the socket instead of closing it.
            Err(FrameError::Closed) => "plugin worker exited".into(),
            Err(FrameError::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionReset => "plugin worker exited".into(),
            Err(e) => format!("plugin worker killed: {e}"),
        };
        return conn.die(err);
    }
}

/// The worker process the manager's actors share, started on first use and again after it
/// dies. A worker that keeps dying is started again more and more slowly (from
/// [`RESPAWN_BASE`], doubling, up to [`RESPAWN_MAX`]); one that lived [`STABLE_AFTER`] starts
/// the count over. Actors waiting for a worker wait out the backoff in `Starting`, so a worker
/// crash doesn't count against their plugins.
pub(crate) struct WorkerPool {
    command: WorkerCommand,
    /// Tests: the worker serves in this process, over an in-memory stream, unlocked.
    in_memory: bool,
    /// The engine the worker compiles for: the manager's, fixed when it was created.
    pub engine: EngineKind,
    /// The plugins this worker runs.
    tier: super::WorkerTier,
    /// Held while a worker starts, so only one does.
    starting: tokio::sync::Mutex<()>,
    state: Mutex<PoolState>,
    /// Every tier's memory-capped cgroup, set up before the first worker starts; the reason
    /// there's none otherwise. Shared by the tiers' pools.
    caps: Arc<std::sync::OnceLock<Result<super::cgroup::MemoryCaps, String>>>,
}

/// A worker pool per [`WorkerTier`](super::WorkerTier). A tier's worker starts when its first
/// plugin loads.
pub(crate) struct WorkerPools {
    pools: [Arc<WorkerPool>; super::WorkerTier::ALL.len()],
}

impl WorkerPools {
    pub(crate) fn new(command: WorkerCommand, engine: EngineKind) -> Self {
        Self::build(command, engine, false)
    }

    /// See [`connect_in_memory`].
    pub(crate) fn in_memory(engine: EngineKind) -> Self {
        let command = WorkerCommand { program: "in-memory".into(), args: vec![], env: vec![] };
        Self::build(command, engine, true)
    }

    fn build(command: WorkerCommand, engine: EngineKind, in_memory: bool) -> Self {
        let caps = Arc::default();
        let pool = |tier| {
            Arc::new(WorkerPool {
                command: command.clone(),
                in_memory,
                engine,
                tier,
                starting: tokio::sync::Mutex::new(()),
                state: Mutex::default(),
                caps: Arc::clone(&caps),
            })
        };
        let [a, b, c] = super::WorkerTier::ALL;
        WorkerPools { pools: [pool(a), pool(b), pool(c)] }
    }

    pub(crate) fn get(&self, tier: super::WorkerTier) -> &Arc<WorkerPool> {
        &self.pools[tier.index()]
    }

    pub(crate) fn engine(&self) -> EngineKind {
        self.pools[0].engine
    }

    /// The tiers whose worker has started at least once (or failed to).
    pub(crate) fn status(&self) -> Vec<WorkerStatus> {
        self.pools.iter().filter(|p| p.used()).map(|p| p.status()).collect()
    }
}

#[derive(Default)]
struct PoolState {
    conn: Option<Arc<WorkerConn>>,
    /// Workers in a row that died soon after starting, or failed to start.
    quick_deaths: u32,
    /// When the next worker may start.
    not_before: Option<Instant>,
    /// Workers started after the first.
    restarts: u64,
    started_once: bool,
    last_exit: Option<String>,
    /// The current worker is in the capped cgroup.
    capped: bool,
    /// The cgroup's OOM kill count when the current worker started.
    oom_kills_at_start: u64,
}

/// A tier's plugin worker, for the Plugins page and logs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct WorkerStatus {
    /// The plugins it runs.
    pub tier: super::WorkerTier,
    /// A worker is up.
    pub running: bool,
    /// Plugin instances in it now.
    pub plugins: usize,
    pub pid: Option<u32>,
    /// How long the current worker has been up.
    pub uptime_secs: u64,
    /// Workers started after the first, because one died.
    pub restarts: u64,
    /// Why the last worker ended.
    pub last_exit: Option<String>,
    /// The worker process's resident memory, its plugins together (Linux).
    pub rss_bytes: Option<u64>,
    /// How the running worker locked itself down.
    pub lockdown: Option<Lockdown>,
    /// The kernel memory cap the running worker is under (a cgroup v2 `memory.max`), shared by
    /// every tier's worker.
    pub memory_cap_bytes: Option<u64>,
    /// Why there's no cap, when there isn't.
    pub memory_cap_error: Option<String>,
    /// The memory charged to the running worker's cgroup, page cache included.
    pub memory_used_bytes: Option<u64>,
    /// This tier's workers the kernel killed when the workers went over the cap.
    pub oom_kills: u64,
}

fn respawn_wait(quick_deaths: u32) -> Duration {
    RESPAWN_BASE.saturating_mul(1u32 << quick_deaths.saturating_sub(1).min(16)).min(RESPAWN_MAX)
}

impl WorkerPool {
    /// This tier's memory-capped cgroup; every tier's is set up on first use.
    fn cap(&self) -> Result<&super::cgroup::MemoryCap, &str> {
        self.caps
            .get_or_init(|| {
                let r = set_up_cap();
                match &r {
                    Ok([cap, ..]) => tracing::info!(
                        "plugin worker memory cap: {} MiB, every worker together ({})",
                        cap.bytes >> 20,
                        cap.dir.parent().unwrap_or(&cap.dir).display()
                    ),
                    Err(e) => tracing::warn!("no memory cap for the plugin workers: {e}"),
                }
                r
            })
            .as_ref()
            .map(|caps| &caps[self.tier.index()])
            .map_err(String::as_str)
    }

    /// Started at least once, or tried to.
    fn used(&self) -> bool {
        let s = self.state.lock().unwrap();
        s.started_once || s.last_exit.is_some()
    }

    /// Why a worker ended, and whether the kernel killed it for going over its cap.
    fn explain_exit(&self, why: String, s: &PoolState) -> String {
        match self.cap() {
            Ok(cap) if s.capped && cap.oom_kills().unwrap_or(0) > s.oom_kills_at_start => {
                format!(
                    "{why}; it was stopped for using more than the {} MB of memory plugins are allowed",
                    cap.bytes >> 20
                )
            }
            _ => why,
        }
    }

    fn live(&self) -> Option<Arc<WorkerConn>> {
        self.state.lock().unwrap().conn.as_ref().filter(|c| !c.is_dead()).cloned()
    }

    pub(crate) async fn get(&self) -> Result<Arc<WorkerConn>, String> {
        if let Some(c) = self.live() {
            return Ok(c);
        }
        let _one = self.starting.lock().await;
        if let Some(c) = self.live() {
            return Ok(c);
        }
        let not_before = {
            let mut s = self.state.lock().unwrap();
            if let Some(old) = s.conn.take() {
                let (why, died_at) = old.death();
                let lived = died_at.saturating_duration_since(old.started);
                s.quick_deaths = if lived >= STABLE_AFTER { 1 } else { s.quick_deaths + 1 };
                s.not_before = Some(died_at + respawn_wait(s.quick_deaths));
                s.last_exit = Some(self.explain_exit(why, &s));
            }
            s.not_before
        };
        if let Some(t) = not_before.filter(|t| *t > Instant::now()) {
            tracing::info!(
                tier = self.tier.name(),
                "starting the plugin worker again in {} ms",
                (t - Instant::now()).as_millis()
            );
            tokio::time::sleep_until(t.into()).await;
        }
        let cap = if self.in_memory { None } else { self.cap().ok() };
        let oom_kills_at_start = cap.and_then(super::cgroup::MemoryCap::oom_kills).unwrap_or(0);
        let r = if self.in_memory { connect_in_memory().await } else { connect(&self.command, cap).await };
        let mut s = self.state.lock().unwrap();
        match r {
            Ok(c) => {
                if s.started_once {
                    s.restarts += 1;
                }
                s.started_once = true;
                s.capped = cap.zip(c.pid).is_some_and(|(cap, pid)| cap.holds(pid));
                s.oom_kills_at_start = oom_kills_at_start;
                if cap.is_some() && !s.capped {
                    tracing::warn!(
                        tier = self.tier.name(),
                        "the plugin worker didn't get into its memory-capped cgroup"
                    );
                }
                tracing::info!(tier = self.tier.name(), pid = ?c.pid, "plugin worker started");
                s.conn = Some(c.clone());
                Ok(c)
            }
            Err(e) => {
                s.quick_deaths += 1;
                s.not_before = Some(Instant::now() + respawn_wait(s.quick_deaths));
                s.last_exit = Some(e.clone());
                Err(e)
            }
        }
    }

    pub(crate) fn status(&self) -> WorkerStatus {
        let s = self.state.lock().unwrap();
        let live = s.conn.as_ref().filter(|c| !c.is_dead());
        let last_exit = match s.conn.as_ref().filter(|c| c.is_dead()) {
            Some(dead) => Some(self.explain_exit(dead.exit_reason(), &s)),
            None => s.last_exit.clone(),
        };
        let cap = self.caps.get().map(|r| r.as_ref().map(|caps| &caps[self.tier.index()]));
        let memory_cap_error = match (cap, live.is_some() && s.capped) {
            (Some(Err(e)), _) => Some(e.clone()),
            (Some(Ok(_)), false) if live.is_some() => Some("the worker isn't in its memory-capped cgroup".into()),
            _ => None,
        };
        WorkerStatus {
            tier: self.tier,
            running: live.is_some(),
            plugins: live.map_or(0, |c| c.state.lock().unwrap().routes.len()),
            pid: live.and_then(|c| c.pid),
            uptime_secs: live.map_or(0, |c| c.started.elapsed().as_secs()),
            restarts: s.restarts,
            last_exit,
            rss_bytes: live.and_then(|c| c.pid).and_then(rss_bytes),
            lockdown: live.map(|c| c.lockdown.lock().unwrap().clone()),
            memory_cap_bytes: cap.and_then(Result::ok).filter(|_| live.is_some() && s.capped).map(|c| c.bytes),
            memory_cap_error,
            memory_used_bytes: cap
                .and_then(Result::ok)
                .filter(|_| live.is_some() && s.capped)
                .and_then(super::cgroup::MemoryCap::current),
            oom_kills: cap.and_then(Result::ok).and_then(super::cgroup::MemoryCap::oom_kills).unwrap_or(0),
        }
    }
}

/// The cap asked for, set up.
fn set_up_cap() -> Result<super::cgroup::MemoryCaps, String> {
    match super::cgroup::wanted_bytes()? {
        None => Err(format!("turned off ({}=0)", super::cgroup::MEMORY_ENV)),
        Some(_) if !cfg!(target_os = "linux") => Err("cgroups are Linux only".into()),
        Some(bytes) => super::cgroup::set_up(bytes),
    }
}

/// A process's resident memory, from `/proc/<pid>/status`.
#[cfg(target_os = "linux")]
fn rss_bytes(pid: u32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kib = s.lines().find_map(|l| l.strip_prefix("VmRSS:"))?.split_whitespace().next()?.parse::<u64>().ok()?;
    Some(kib * 1024)
}

#[cfg(not(target_os = "linux"))]
fn rss_bytes(_pid: u32) -> Option<u64> {
    None
}

#[cfg(target_os = "linux")]
async fn connect(command: &WorkerCommand, cap: Option<&super::cgroup::MemoryCap>) -> Result<Arc<WorkerConn>, String> {
    let procs = cap.map(super::cgroup::MemoryCap::procs);
    let (child, socket) = super::spawn::spawn(command, procs.as_deref())
        .map_err(|e| format!("could not start the plugin worker: {e}"))?;
    let pid = child.id();
    WorkerConn::start(socket, Some(Box::new(child)), pid).await
}

#[cfg(not(target_os = "linux"))]
async fn connect(_command: &WorkerCommand, _cap: Option<&super::cgroup::MemoryCap>) -> Result<Arc<WorkerConn>, String> {
    Err("plugin workers run only on Linux".into())
}

/// A worker serving in this process over an in-memory stream, for tests on any platform: the
/// whole protocol, without the lockdown. Dropping the connection's guard ends it.
async fn connect_in_memory() -> Result<Arc<WorkerConn>, String> {
    struct AbortOnDrop(JoinHandle<Result<(), String>>);
    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let (ours, theirs) = tokio::io::duplex(1 << 20);
    let worker = tokio::spawn(super::worker::serve(theirs, Lockdown::default()));
    WorkerConn::start(ours, Some(Box::new(AbortOnDrop(worker))), None).await
}

/// Why the worker didn't load a component.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum LoadError {
    #[error("failed to compile component: {0}")]
    Compile(String),
    #[error("component does not match the runewatt:plugin world: {0}")]
    Link(String),
    /// The worker couldn't be asked: it's gone, or too slow.
    #[error("{0}")]
    Worker(String),
}

/// What an actor needs to run its plugin in the worker.
pub(crate) struct WorkerPlan {
    pub pool: Arc<WorkerPool>,
    pub digest: String,
    pub wasm: Arc<[u8]>,
    pub engine: EngineKind,
    pub api: Api,
    pub undeclared: Vec<UndeclaredExtension>,
}

impl WorkerPlan {
    /// Compile and type-check the component in the worker (starting one if need be).
    pub(crate) async fn load(&self) -> Result<Arc<WorkerConn>, LoadError> {
        let conn = self.pool.get().await.map_err(LoadError::Worker)?;
        conn.ensure_loaded(&self.digest, &self.wasm, self.engine, self.api, &self.undeclared).await?;
        Ok(conn)
    }
}

/// A live instance in the worker; the in-process `Instance`'s stand-in. Dropping it drops the
/// instance in the worker.
pub(crate) struct RemoteInstance {
    pub(super) conn: Arc<WorkerConn>,
    pub(super) id: u64,
    pub(super) rx: mpsc::UnboundedReceiver<Inbound>,
    api: Api,
    /// The server side of the instance's host calls.
    pub host: Arc<HostSide>,
}

impl Drop for RemoteInstance {
    fn drop(&mut self) {
        self.conn.drop_instance(self.id);
    }
}

impl RemoteInstance {
    pub(crate) async fn new(plan: &WorkerPlan, shared: Arc<Shared>) -> Result<Self, String> {
        // A fresh instance starts with no memory of its own.
        shared.stats.mem_bytes.store(0, Ordering::Relaxed);
        let conn = plan.load().await.map_err(|e| e.to_string())?;
        let (id, rx) = conn.add_instance(plan.api.concurrent())?;
        let policy = &shared.policy;
        // An async instance runs all the time: its fuel is a rate, topped up each tick.
        let ticks_per_sec = 1000 / crate::draft_v0_3::REFUEL_TICK.as_millis() as u64;
        let fuel = match plan.api {
            Api::Draft0_3 => (policy.async_fuel_per_sec / ticks_per_sec).max(1),
            Api::V0_1 | Api::V0_2 => policy.fuel_per_call,
        };
        let msg = ToWorker::Instantiate {
            digest: plan.digest.clone(),
            engine: plan.engine,
            api: plan.api,
            memory_bytes: shared.grants.memory_bytes as u64,
            fuel_per_call: fuel,
            fuel_yield_interval: policy.fuel_yield_interval,
            stream_buffer: policy.mailbox.max(1) as u32,
        };
        let host = Arc::new(HostSide::new(shared.clone()));
        let inst = RemoteInstance { conn: conn.clone(), id, rx, api: plan.api, host };
        match conn.request(id, msg).await? {
            FromWorker::Ok => Ok(inst),
            FromWorker::Failed(e) => Err(e),
            other => Err(format!("plugin worker answered Instantiate with {other:?}")),
        }
    }

    /// Resolves, with the reason, when the worker goes away while this instance is idle. Nothing
    /// arrives for an idle instance (the flow rules kill a worker that sends something), so
    /// the route only closes. Cancel safe.
    pub(crate) async fn lost(&mut self) -> String {
        while self.rx.recv().await.is_some() {}
        self.conn.exit_reason()
    }

    /// Run one export: send it, then answer the worker's host calls until it is done.
    async fn call(&mut self, kind: ExportKind) -> Result<ExportResult, String> {
        if let Err(e) = self.conn.call_export(self.id, kind)? {
            return Ok(ExportResult::Plugin(e));
        }
        loop {
            match self.rx.recv().await {
                None => return Err(self.conn.exit_reason()),
                Some(Inbound::HostCall(req_id, call)) => {
                    let reply = self.host.handle(call).await;
                    self.conn.host_reply(self.id, req_id, reply);
                }
                Some(Inbound::Done { result, mem_bytes, output, .. }) => {
                    self.host.shared.stats.mem_bytes.store(mem_bytes, Ordering::Relaxed);
                    return Ok(match result {
                        ExportResult::Crash(m) => ExportResult::Crash(with_output_tail(m, &output)),
                        other => other,
                    });
                }
                // The flow rules let only async instances send these.
                Some(Inbound::Crashed { .. } | Inbound::StreamClosed(_)) => {}
            }
        }
    }

    /// An export with the wall-clock cap and the abort flag, settled like an in-process call.
    async fn export(&mut self, kind: ExportKind, timeout: Duration) -> Result<Option<String>, CallError> {
        let t0 = Instant::now();
        let shared = self.host.shared.clone();
        let r = guarded(self.call(kind), timeout, &shared).await;
        let r = r.map(|r| match r {
            Ok(ExportResult::Ok(v)) => Ok(Ok(v)),
            Ok(ExportResult::Plugin(e)) => Ok(Err(e)),
            Ok(ExportResult::Crash(m)) | Err(m) => Err(m),
        });
        settle(r, &shared, t0)
    }

    pub(crate) async fn init(&mut self, config: &str, timeout: Duration) -> Result<(), CallError> {
        self.export(ExportKind::Init { config: config.to_string() }, timeout).await.map(|_| ())
    }

    pub(crate) async fn shutdown(&mut self, timeout: Duration) {
        let _ = tokio::time::timeout(timeout, self.call(ExportKind::Shutdown)).await;
    }

    pub(crate) async fn on_event(&mut self, ev: Event, timeout: Duration) -> Result<(), CallError> {
        self.export(ExportKind::OnEvent(ev.into()), timeout).await.map(|_| ())
    }

    pub(crate) async fn on_service_call(
        &mut self,
        call: ServiceCall,
        timeout: Duration,
    ) -> Result<Option<String>, CallError> {
        self.export(ExportKind::OnServiceCall(call.into()), timeout).await
    }

    pub(crate) async fn on_timer(&mut self, id: u64, timeout: Duration) -> Result<(), CallError> {
        let kind = match self.api {
            Api::V0_1 => ExportKind::OnTimer { id },
            // Timers are named in 0.2; one that lost its name was replaced or canceled.
            Api::V0_2 => match self.host.timer_key(id) {
                Some(key) => ExportKind::OnTimerKey { key },
                None => return Ok(()),
            },
            // Async instances get no timer calls: they sleep in their own tasks.
            Api::Draft0_3 => return Ok(()),
        };
        let r = self.export(kind, timeout).await;
        self.host.timer_done(id);
        r.map(|_| ())
    }

    /// Offer a new config. `Ok(true)`: the plugin is running with it. `Ok(false)`: restart.
    pub(crate) async fn on_config_changed(&mut self, config: &str, timeout: Duration) -> Result<bool, CallError> {
        if self.api == Api::V0_1 {
            return Ok(false);
        }
        match self.export(ExportKind::OnConfigChanged { config: config.to_string() }, timeout).await {
            Ok(_) => Ok(true),
            Err(CallError::Plugin(_)) => Ok(false),
            Err(crash) => Err(crash),
        }
    }
}

#[cfg(test)]
impl WorkerConn {
    /// Instantiate a loaded component and drop it again.
    pub(super) async fn instantiate_for_test(
        self: &Arc<Self>,
        digest: &str,
        engine: EngineKind,
        api: Api,
    ) -> Result<(), String> {
        let (id, _rx) = self.add_instance(api.concurrent())?;
        let msg = ToWorker::Instantiate {
            digest: digest.into(),
            engine,
            api,
            memory_bytes: 16 << 20,
            fuel_per_call: 1_000_000,
            fuel_yield_interval: 10_000,
            stream_buffer: 8,
        };
        let r = self.request(id, msg).await;
        self.drop_instance(id);
        match r? {
            FromWorker::Ok => Ok(()),
            FromWorker::Failed(e) => Err(e),
            other => Err(format!("{other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncWriteExt, DuplexStream};

    /// A connection to a fake worker that has answered `Hello`.
    async fn connected() -> (Arc<WorkerConn>, DuplexStream) {
        let (ours, mut fake) = tokio::io::duplex(1 << 16);
        let conn = tokio::spawn(WorkerConn::start(ours, None, None));
        let (hello, _): (Frame<ToWorker>, _) = frame::read_frame(&mut fake, MAX_FRAME).await.unwrap();
        assert_eq!(hello.msg, ToWorker::Hello { version: PROTOCOL_VERSION });
        let msg = FromWorker::Hello { version: PROTOCOL_VERSION, lockdown: Lockdown::default() };
        let reply = Frame { req_id: hello.req_id, instance: 0, msg };
        fake.write_all(&frame::encode(&reply, MAX_FRAME).unwrap()).await.unwrap();
        (conn.await.unwrap().unwrap(), fake)
    }

    async fn send(fake: &mut DuplexStream, frame: Frame<FromWorker>) {
        fake.write_all(&frame::encode(&frame, MAX_FRAME).unwrap()).await.unwrap();
    }

    /// Wait for the connection to end, and check the fake worker was cut off.
    async fn wait_dead(conn: &WorkerConn, fake: &mut DuplexStream) -> String {
        let start = Instant::now();
        while !conn.is_dead() {
            assert!(start.elapsed() < Duration::from_secs(5), "the connection stayed up");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // The server's end is closed: the fake reads EOF.
        let mut buf = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), tokio::io::AsyncReadExt::read_to_end(fake, &mut buf))
            .await
            .expect("the server's end stays open");
        conn.exit_reason()
    }

    #[tokio::test]
    async fn a_version_mismatch_is_refused() {
        let (ours, mut fake) = tokio::io::duplex(1 << 16);
        let conn = tokio::spawn(WorkerConn::start(ours, None, None));
        let (hello, _): (Frame<ToWorker>, _) = frame::read_frame(&mut fake, MAX_FRAME).await.unwrap();
        let reply = Frame {
            req_id: hello.req_id,
            instance: 0,
            msg: FromWorker::Hello { version: 999, lockdown: Lockdown::default() },
        };
        send(&mut fake, reply).await;
        let err = conn.await.unwrap().err().expect("refused");
        assert!(err.contains("protocol version 999"), "{err}");
    }

    #[tokio::test]
    async fn an_unsolicited_host_call_kills_the_worker() {
        let (conn, mut fake) = connected().await;
        let (id, _rx) = conn.add_instance(false).unwrap();
        send(&mut fake, Frame { req_id: 1, instance: id, msg: FromWorker::HostCall(HostCall::Config) }).await;
        let why = wait_dead(&conn, &mut fake).await;
        assert!(why.contains("protocol violation") && why.contains("no export running"), "{why}");
        // Everything after fails with the reason.
        assert!(conn.add_instance(false).is_err());
    }

    #[tokio::test]
    async fn call_started_kills_the_worker() {
        let (conn, mut fake) = connected().await;
        let (id, _rx) = conn.add_instance(false).unwrap();
        conn.call_export(id, ExportKind::Shutdown).unwrap().unwrap();
        let call = HostCall::CallStarted { context: Default::default() };
        send(&mut fake, Frame { req_id: 1, instance: id, msg: FromWorker::HostCall(call) }).await;
        let why = wait_dead(&conn, &mut fake).await;
        assert!(why.contains("CallStarted"), "{why}");
    }

    #[tokio::test]
    async fn a_second_concurrent_export_is_refused() {
        let (conn, _fake) = connected().await;
        let (id, _rx) = conn.add_instance(false).unwrap();
        conn.call_export(id, ExportKind::Shutdown).unwrap().unwrap();
        let err = conn.call_export(id, ExportKind::Shutdown).unwrap_err();
        assert!(err.contains("already running"), "{err}");
        assert!(!conn.is_dead());
    }

    #[tokio::test]
    async fn oversize_and_undecodable_frames_kill_the_worker() {
        let (conn, mut fake) = connected().await;
        fake.write_all(&((MAX_FRAME + 1) as u32).to_le_bytes()).await.unwrap();
        let why = wait_dead(&conn, &mut fake).await;
        assert!(why.contains("over the"), "{why}");

        let (conn, mut fake) = connected().await;
        // A FromWorker variant index that doesn't exist.
        fake.write_all(&[3, 0, 0, 0, 1, 0, 99]).await.unwrap();
        let why = wait_dead(&conn, &mut fake).await;
        assert!(why.contains("undecodable"), "{why}");
    }

    /// A worker that doesn't let go of an instance is killed, however busy it keeps the
    /// server with frames for it (they're discarded while the drop is pending).
    #[tokio::test]
    async fn a_worker_that_ignores_drop_instance_is_killed() {
        let (conn, mut fake) = connected().await;
        let (id, _rx) = conn.add_instance(false).unwrap();
        conn.call_export(id, ExportKind::Shutdown).unwrap().unwrap();
        let t0 = Instant::now();
        conn.drop_instance(id);
        for req_id in 100..110 {
            send(&mut fake, Frame { req_id, instance: id, msg: FromWorker::HostCall(HostCall::Config) }).await;
        }
        assert!(!conn.is_dead(), "late frames for a dropping instance are discarded");
        let why = wait_dead(&conn, &mut fake).await;
        assert!(why.contains("did not drop instance"), "{why}");
        assert!(t0.elapsed() >= DROP_WAIT - Duration::from_millis(50));
    }

    #[tokio::test]
    async fn a_confirmed_drop_keeps_the_worker() {
        let (conn, mut fake) = connected().await;
        let (id, _rx) = conn.add_instance(false).unwrap();
        conn.drop_instance(id);
        let (drop, _): (Frame<ToWorker>, _) = frame::read_frame(&mut fake, MAX_FRAME).await.unwrap();
        assert_eq!(drop.msg, ToWorker::DropInstance);
        send(&mut fake, Frame { req_id: drop.req_id, instance: id, msg: FromWorker::Ok }).await;
        tokio::time::sleep(DROP_WAIT + Duration::from_millis(200)).await;
        assert!(!conn.is_dead());
    }

    /// An async instance may enter only a scope the server gave it: a worker that names
    /// another is killed.
    #[tokio::test]
    async fn an_async_instance_naming_a_context_it_wasnt_given_kills_the_worker() {
        let (conn, mut fake) = connected().await;
        let (id, _rx) = conn.add_instance(true).unwrap();
        let ctx = Context { id: "call-a".into(), parent_id: None, user_id: Some("u1".into()) };
        let call = ServiceCall {
            domain: "x".into(),
            service: "y".into(),
            data: serde_json::json!({}),
            target_entity_ids: vec![],
            return_response: false,
            context: Some(ctx.clone()),
        };
        conn.call_export(id, ExportKind::OnServiceCall(call.clone().into())).unwrap().unwrap();
        // Several at once, and host calls with no export of its own: fine.
        conn.call_export(id, ExportKind::OnServiceCall(call.into())).unwrap().unwrap();
        let ok = HostCall::CallStarted { context: ctx };
        send(&mut fake, Frame { req_id: 1, instance: id, msg: FromWorker::HostCall(ok) }).await;
        send(&mut fake, Frame { req_id: 2, instance: id, msg: FromWorker::HostCall(HostCall::Config) }).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!conn.is_dead());
        let forged = HostCall::CallStarted { context: Context { id: "call-b".into(), ..Context::default() } };
        send(&mut fake, Frame { req_id: 3, instance: id, msg: FromWorker::HostCall(forged) }).await;
        let why = wait_dead(&conn, &mut fake).await;
        assert!(why.contains("call context it wasn't given"), "{why}");
    }

    /// Events for a worker that isn't reading are dropped past the cap, not held.
    #[tokio::test]
    async fn stream_events_for_a_worker_that_doesnt_read_are_dropped() {
        let (conn, _fake) = connected().await;
        let (id, _rx) = conn.add_instance(true).unwrap();
        let event = Event {
            event_type: "big".into(),
            data: serde_json::json!({ "pad": "x".repeat(512 << 10) }),
            origin: "LOCAL".into(),
            time_fired: String::new(),
            context: Context::default(),
        };
        let sent = (0..64).filter(|_| conn.stream_event(id, 1, event.clone())).count();
        assert!((8..64).contains(&sent), "{sent} sent");
        assert!(conn.queued_events.load(Ordering::Relaxed) <= MAX_QUEUED_EVENT_BYTES);
        assert!(!conn.is_dead());
    }

    #[test]
    fn respawns_back_off() {
        let waits: Vec<_> = (1..=8).map(|n| respawn_wait(n).as_millis()).collect();
        assert_eq!(waits, [250, 500, 1000, 2000, 4000, 8000, 15_000, 15_000]);
        assert_eq!(respawn_wait(u32::MAX), RESPAWN_MAX);
    }

    #[tokio::test]
    async fn a_reply_nobody_asked_for_kills_the_worker() {
        let (conn, mut fake) = connected().await;
        send(&mut fake, Frame { req_id: 77, instance: 0, msg: FromWorker::Ok }).await;
        let why = wait_dead(&conn, &mut fake).await;
        assert!(why.contains("request 77"), "{why}");
    }
}
