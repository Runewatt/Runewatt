//! The worker's side: the engines, components and stores, nothing else. Every `runewatt:*`
//! import an instance makes goes to the server as a [`HostCall`] through its [`WorkerLink`].
//!
//! Each instance runs in its own task, so a long export doesn't hold up the others or the
//! frame reader (which routes host replies and drops instances mid-call).

use super::LoadError;
use super::frame::{self, FrameError, MAX_FRAME, max_to_worker_frame};
use super::messages::{
    ExportKind, ExportResult, Frame, FromWorker, Lockdown, PROTOCOL_VERSION, SyncApi, ToWorker, UndeclaredExtension,
};
use crate::bridge::BridgeError;
use crate::host_call::{HostCall, HostLink, HostReply, Link, ReplyFuture, StreamFuture};
use crate::manager::{check_extension_imports, describe_error, engine_for, sync_linker, v1, v2};
use crate::policy::EngineKind;
use crate::runtime::{PluginState, PluginStats};
use crate::{v0_1, v0_2};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use wasmtime::component::{Component, Linker};
use wasmtime::{Engine, Store};

/// The way out, shared by the frame reader and every instance's link.
struct Wire {
    out: mpsc::UnboundedSender<Vec<u8>>,
    /// Host calls waiting for their reply, by instance and `req_id`.
    pending: Mutex<HashMap<(u64, u64), oneshot::Sender<HostReply>>>,
    next_call: AtomicU64,
}

impl Wire {
    fn send(&self, req_id: u64, instance: u64, msg: FromWorker) {
        let frame = Frame { req_id, instance, msg };
        match frame::encode(&frame, MAX_FRAME) {
            Ok(bytes) => {
                let _ = self.out.send(bytes);
            }
            // Only a service call's response can be this large: the caller gets an error.
            Err(FrameError::TooLarge(n, max)) if matches!(frame.msg, FromWorker::Done { .. }) => {
                let FromWorker::Done { mem_bytes, .. } = frame.msg else { unreachable!() };
                let result = ExportResult::Plugin(BridgeError::LimitExceeded(format!(
                    "the plugin's response is {n} bytes, over the plugin worker's {max}-byte frame limit"
                )));
                self.send(req_id, instance, FromWorker::Done { result, mem_bytes, output: String::new() });
            }
            Err(e) => tracing::error!("plugin worker: could not send a reply: {e}"),
        }
    }
}

/// An instance's link to its server side, over the worker's socket.
pub(crate) struct WorkerLink {
    instance: u64,
    wire: Arc<Wire>,
}

impl HostLink for WorkerLink {
    fn call(&self, call: HostCall) -> ReplyFuture {
        if matches!(call, HostCall::CallStarted { .. } | HostCall::CallFinished) {
            // Async world only; the server would kill the worker for sending them.
            let e = BridgeError::Unsupported("async plugins don't run in the plugin worker".into());
            return Box::pin(std::future::ready(HostReply::Error(e)));
        }
        let req_id = self.wire.next_call.fetch_add(1, Ordering::Relaxed);
        let frame = Frame { req_id, instance: self.instance, msg: FromWorker::HostCall(call) };
        let bytes = match frame::encode(&frame, MAX_FRAME) {
            Ok(b) => b,
            Err(e) => {
                let e = BridgeError::LimitExceeded(format!("host call too large for the plugin worker: {e}"));
                return Box::pin(std::future::ready(HostReply::Error(e)));
            }
        };
        let (tx, rx) = oneshot::channel();
        self.wire.pending.lock().unwrap().insert((self.instance, req_id), tx);
        let sent = self.wire.out.send(bytes).is_ok();
        Box::pin(async move {
            let lost = || HostReply::Error(BridgeError::Unavailable("the plugin worker lost its server".into()));
            if !sent {
                return lost();
            }
            rx.await.unwrap_or_else(|_| lost())
        })
    }

    fn event_stream(&self, _event_type: String, _entity_ids: Vec<String>) -> StreamFuture {
        Box::pin(std::future::ready(Err(BridgeError::Unsupported(
            "async plugins don't run in the plugin worker".into(),
        ))))
    }
}

/// A component type-checked against one sync contract.
enum SyncPre {
    V0_1(v0_1::Pre<PluginState>),
    V0_2(v0_2::Pre<PluginState>),
}

enum World {
    V0_1(v0_1::World),
    V0_2(v0_2::World),
}

/// An engine and the sync contracts' linker for it.
type SyncEngine = (Engine, Arc<Linker<PluginState>>);

struct Worker {
    wire: Arc<Wire>,
    engines: Mutex<HashMap<EngineKind, SyncEngine>>,
    components: Mutex<HashMap<(EngineKind, String), Component>>,
}

impl Worker {
    fn engine(&self, kind: EngineKind) -> Result<SyncEngine, String> {
        let mut engines = self.engines.lock().unwrap();
        if let Some(e) = engines.get(&kind) {
            return Ok(e.clone());
        }
        let engine = engine_for(kind).map_err(|e| format!("{e:#}"))?;
        let linker = Arc::new(sync_linker(&engine).map_err(|e| format!("{e:#}"))?);
        engines.insert(kind, (engine.clone(), linker.clone()));
        Ok((engine, linker))
    }

    /// Compile and type-check a component: the server compiles no plugin wasm itself, so
    /// mismatches still fail at load, not at start.
    async fn load(self: Arc<Self>, req_id: u64, load: Load) {
        let w = self.clone();
        let Load { digest, wasm, engine: kind, api, undeclared } = load;
        let checked = tokio::task::spawn_blocking(move || {
            let (engine, linker) = w.engine(kind).map_err(LoadError::Compile)?;
            let c = Component::new(&engine, &wasm).map_err(|e| LoadError::Compile(format!("{e:#}")))?;
            sync_pre(&linker, &c, api).map_err(LoadError::Link)?;
            check_extension_imports(&c, &engine, &undeclared).map_err(LoadError::Link)?;
            Ok(c)
        })
        .await
        .unwrap_or_else(|e| Err(LoadError::Compile(e.to_string())));
        let reply = match checked {
            Ok(c) => {
                self.components.lock().unwrap().insert((kind, digest), c);
                FromWorker::Ok
            }
            Err(LoadError::Link(e)) => FromWorker::LinkFailed(e),
            Err(LoadError::Compile(e) | LoadError::Worker(e)) => FromWorker::Failed(e),
        };
        self.wire.send(req_id, 0, reply);
    }

    fn pre(&self, digest: String, kind: EngineKind, api: SyncApi) -> Result<(Engine, SyncPre), String> {
        let component = self.components.lock().unwrap().get(&(kind, digest.clone())).cloned();
        let component = component.ok_or_else(|| format!("component {digest} is not loaded"))?;
        let (engine, linker) = self.engine(kind)?;
        Ok((engine, sync_pre(&linker, &component, api)?))
    }
}

/// A `LoadComponent` request.
struct Load {
    digest: String,
    wasm: Vec<u8>,
    engine: EngineKind,
    api: SyncApi,
    undeclared: Vec<UndeclaredExtension>,
}

/// Type-check a component's imports and exports against one sync contract.
fn sync_pre(linker: &Linker<PluginState>, component: &Component, api: SyncApi) -> Result<SyncPre, String> {
    let pre = linker.instantiate_pre(component).map_err(|e| format!("{e:#}"))?;
    Ok(match api {
        SyncApi::V0_1 => SyncPre::V0_1(v0_1::Pre::new(pre).map_err(|e| format!("{e:#}"))?),
        SyncApi::V0_2 => SyncPre::V0_2(v0_2::Pre::new(pre).map_err(|e| format!("{e:#}"))?),
    })
}

/// The limits an instance's store gets, from `Instantiate`.
struct StoreSpec {
    memory_bytes: usize,
    fuel_per_call: u64,
    fuel_yield_interval: u64,
}

/// One instance: its store lives here until the server drops it.
async fn run_instance(
    wire: Arc<Wire>,
    instance: u64,
    req_id: u64,
    engine: Engine,
    pre: SyncPre,
    spec: StoreSpec,
    mut calls: mpsc::UnboundedReceiver<(u64, ExportKind)>,
) {
    let link = Link::custom(Arc::new(WorkerLink { instance, wire: wire.clone() }));
    let stats = Arc::new(PluginStats::default());
    let mut store = Store::new(&engine, PluginState::new(link, spec.memory_bytes, stats.clone()));
    store.limiter(|s| &mut s.limits);
    let setup = store
        .set_fuel(spec.fuel_per_call)
        .and_then(|()| store.fuel_async_yield_interval(Some(spec.fuel_yield_interval)));
    if let Err(e) = setup {
        return wire.send(req_id, instance, FromWorker::Failed(e.to_string()));
    }
    let world = match &pre {
        SyncPre::V0_1(p) => p.instantiate_async(&mut store).await.map(World::V0_1),
        SyncPre::V0_2(p) => p.instantiate_async(&mut store).await.map(World::V0_2),
    };
    let world = match world {
        Ok(w) => w,
        Err(e) => {
            let msg = describe_error(&e, &store.data().output.text());
            return wire.send(req_id, instance, FromWorker::Failed(msg));
        }
    };
    wire.send(req_id, instance, FromWorker::Ok);
    while let Some((req_id, kind)) = calls.recv().await {
        let _ = store.set_fuel(spec.fuel_per_call);
        let r = call_export(&mut store, &world, kind).await;
        let mem_bytes = stats.mem_bytes.load(Ordering::Relaxed);
        let (result, output) = match r {
            Ok(Ok(v)) => (ExportResult::Ok(v), String::new()),
            Ok(Err(e)) => (ExportResult::Plugin(e), String::new()),
            Err(e) => (ExportResult::Crash(describe_error(&e, "")), store.data().output.text()),
        };
        wire.send(req_id, instance, FromWorker::Done { result, mem_bytes, output });
    }
}

type ExportOutput = wasmtime::Result<Result<Option<String>, BridgeError>>;

/// Run one export, as `manager::Instance` does in-process (fuel is set by the caller; the
/// wall-clock cap is the server's).
async fn call_export(store: &mut Store<PluginState>, world: &World, kind: ExportKind) -> ExportOutput {
    fn none(r: wasmtime::Result<Result<(), BridgeError>>) -> ExportOutput {
        r.map(|r| r.map(|()| None))
    }
    let store = &mut *store;
    match (world, kind) {
        (World::V0_1(w), ExportKind::Init { config }) => {
            none(v1(w.runewatt_plugin_lifecycle().call_init(store, &config).await))
        }
        (World::V0_2(w), ExportKind::Init { config }) => {
            none(v2(w.runewatt_plugin_lifecycle().call_init(store, &config).await))
        }
        (World::V0_1(w), ExportKind::Shutdown) => {
            w.runewatt_plugin_lifecycle().call_shutdown(store).await.map(|()| Ok(None))
        }
        (World::V0_2(w), ExportKind::Shutdown) => {
            w.runewatt_plugin_lifecycle().call_shutdown(store).await.map(|()| Ok(None))
        }
        (World::V0_1(w), ExportKind::OnEvent(ev)) => {
            let ev = v0_1::event_to(ev.into_event());
            none(v1(w.runewatt_plugin_handlers().call_on_event(store, &ev).await))
        }
        (World::V0_2(w), ExportKind::OnEvent(ev)) => {
            let ev = v0_2::event_to(ev.into_event());
            none(v2(w.runewatt_plugin_handlers().call_on_event(store, &ev).await))
        }
        (World::V0_1(w), ExportKind::OnServiceCall(call)) => {
            let call = v0_1::call_to(call.into_call());
            v1(w.runewatt_plugin_handlers().call_on_service_call(store, &call).await)
        }
        (World::V0_2(w), ExportKind::OnServiceCall(call)) => {
            let call = v0_2::call_to(call.into_call());
            v2(w.runewatt_plugin_handlers().call_on_service_call(store, &call).await)
        }
        (World::V0_1(w), ExportKind::OnTimer { id }) => {
            none(v1(w.runewatt_plugin_handlers().call_on_timer(store, id).await))
        }
        (World::V0_2(w), ExportKind::OnTimerKey { key }) => {
            none(v2(w.runewatt_plugin_handlers().call_on_timer(store, &key).await))
        }
        (World::V0_2(w), ExportKind::OnConfigChanged { config }) => {
            none(v2(w.runewatt_plugin_handlers().call_on_config_changed(store, &config).await))
        }
        // The server picks the kind from the contract version: a mismatch is a host bug.
        (_, kind) => Ok(Err(BridgeError::Internal(format!("{kind:?} does not apply to this contract version")))),
    }
}

/// An instance the reader knows about.
struct Running {
    calls: mpsc::UnboundedSender<(u64, ExportKind)>,
    task: JoinHandle<()>,
}

/// Serve one server connection until `Shutdown` (Ok) or anything the worker can't accept:
/// the connection closing, an oversize or undecodable frame, a frame it has no use for (Err).
/// `lockdown` is reported in `Hello`.
pub(crate) async fn serve<S>(io: S, lockdown: Lockdown) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (mut reader, writer) = tokio::io::split(io);
    let (out, frames) = mpsc::unbounded_channel();
    let writer = tokio::spawn(frame::write_all(writer, frames));
    let wire = Arc::new(Wire { out, pending: Mutex::new(HashMap::new()), next_call: AtomicU64::new(1) });
    let worker = Arc::new(Worker { wire: wire.clone(), engines: Default::default(), components: Default::default() });
    let mut instances: HashMap<u64, Running> = HashMap::new();

    let result = async {
        let (hello, _): (Frame<ToWorker>, _) =
            frame::read_frame(&mut reader, MAX_FRAME).await.map_err(|e| e.to_string())?;
        match hello.msg {
            ToWorker::Hello { version } => {
                wire.send(hello.req_id, 0, FromWorker::Hello { version: PROTOCOL_VERSION, lockdown });
                if version != PROTOCOL_VERSION {
                    return Err(format!("server speaks protocol {version}, this worker {PROTOCOL_VERSION}"));
                }
            }
            other => return Err(format!("expected Hello, got {other:?}")),
        }
        loop {
            let payload = match frame::read_payload(&mut reader, max_to_worker_frame()).await {
                Ok(p) => p,
                Err(FrameError::Closed) => return Err("the server closed the connection".into()),
                Err(e) => return Err(e.to_string()),
            };
            let Frame { req_id, instance, msg } =
                frame::decode::<Frame<ToWorker>>(&payload).map_err(|e| e.to_string())?;
            if payload.len() > msg.max_frame() {
                return Err(FrameError::TooLarge(payload.len(), msg.max_frame()).to_string());
            }
            match msg {
                ToWorker::Hello { .. } => return Err("a second Hello".into()),
                ToWorker::Shutdown => return Ok(()),
                ToWorker::LoadComponent { digest, wasm, engine, api, undeclared } => {
                    tokio::spawn(worker.clone().load(req_id, Load { digest, wasm, engine, api, undeclared }));
                }
                ToWorker::Instantiate { digest, engine, api, memory_bytes, fuel_per_call, fuel_yield_interval } => {
                    if instances.contains_key(&instance) {
                        return Err(format!("instance {instance} already exists"));
                    }
                    let (engine, pre) = match worker.pre(digest, engine, api) {
                        Ok(p) => p,
                        Err(e) => {
                            wire.send(req_id, instance, FromWorker::Failed(e));
                            continue;
                        }
                    };
                    let spec = StoreSpec { memory_bytes: memory_bytes as usize, fuel_per_call, fuel_yield_interval };
                    let (calls, rx) = mpsc::unbounded_channel();
                    let task = tokio::spawn(run_instance(wire.clone(), instance, req_id, engine, pre, spec, rx));
                    instances.insert(instance, Running { calls, task });
                }
                ToWorker::CallExport { kind } => {
                    let running = instances.get(&instance).ok_or_else(|| format!("no instance {instance}"))?;
                    // A closed channel: the instance failed to start; the server learned that
                    // from `Failed` and won't wait for this.
                    let _ = running.calls.send((req_id, kind));
                }
                ToWorker::DropInstance => {
                    let running = instances.remove(&instance);
                    let wire = wire.clone();
                    // Confirm only once the store is gone, so nothing more comes from it.
                    tokio::spawn(async move {
                        if let Some(r) = running {
                            r.task.abort();
                            let _ = r.task.await;
                        }
                        wire.pending.lock().unwrap().retain(|(i, _), _| *i != instance);
                        wire.send(req_id, instance, FromWorker::Ok);
                    });
                }
                ToWorker::HostReply(reply) => {
                    let waiting = wire.pending.lock().unwrap().remove(&(instance, req_id));
                    let waiting =
                        waiting.ok_or_else(|| format!("reply to host call {req_id}, which is not waiting"))?;
                    let _ = waiting.send(reply);
                }
            }
        }
    }
    .await;

    for (_, r) in instances.drain() {
        r.task.abort();
    }
    drop(worker);
    drop(wire);
    // Let the last replies out (the writer ends once every sender is gone).
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), writer).await;
    result
}

/// `runewatt plugin-worker --self-test`: lock down as the worker does, then try what the
/// lockdown forbids, one line per check. Returns the exit code (0: everything held).
#[doc(hidden)]
pub fn worker_self_test() -> i32 {
    #[cfg(target_os = "linux")]
    {
        super::lockdown::self_test()
    }
    #[cfg(not(target_os = "linux"))]
    {
        println!("plugin workers run only on Linux");
        2
    }
}

/// `runewatt plugin-worker`: lock down, then serve the connection on fd 3. Returns the exit
/// code.
#[doc(hidden)]
pub fn worker_main() -> i32 {
    #[cfg(target_os = "linux")]
    {
        linux_main()
    }
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("runewatt plugin-worker: plugin workers run only on Linux");
        2
    }
}

#[cfg(target_os = "linux")]
fn linux_main() -> i32 {
    use std::os::fd::{FromRawFd, OwnedFd};
    // SAFETY: a plain syscall on an fd number; it only reports whether fd 3 is open.
    #[allow(unsafe_code, reason = "checks that fd 3 is open before taking ownership of it")]
    let open = unsafe { libc::fcntl(3, libc::F_GETFD) } != -1;
    if !open {
        eprintln!("runewatt plugin-worker: no connection on fd 3 (the server starts this command itself)");
        return 2;
    }
    // SAFETY: fd 3 is open (checked above), nothing else in this process owns it, and it is
    // the socket the server passed.
    #[allow(unsafe_code, reason = "fd 3 is the protocol socket the server passed")]
    let fd = unsafe { OwnedFd::from_raw_fd(3) };
    let socket = std::os::unix::net::UnixStream::from(fd);
    // Counted before the lockdown hides the cgroup files it reads.
    let threads = std::thread::available_parallelism().map_or(2, std::num::NonZero::get).clamp(2, 8);
    // Before any thread starts, so every thread inherits it.
    let lockdown = match super::lockdown::lock_down() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("runewatt plugin-worker: could not lock down ({e}); refusing to run plugins");
            return 1;
        }
    };
    // ioctl(FIONBIO), which the filter doesn't allow.
    if let Err(e) = socket.set_nonblocking(true) {
        eprintln!("runewatt plugin-worker: {e}");
        return 1;
    }
    let mut lockdown = lockdown;
    if let Err(e) = super::seccomp::install(super::seccomp::log_only(), &mut lockdown) {
        eprintln!("runewatt plugin-worker: could not lock down ({e}); refusing to run plugins");
        return 1;
    }
    let run = || -> Result<(), String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(threads)
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        rt.block_on(async {
            let socket = tokio::net::UnixStream::from_std(socket).map_err(|e| e.to_string())?;
            serve(socket, lockdown).await
        })
    };
    match run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("runewatt plugin-worker: {e}");
            1
        }
    }
}
