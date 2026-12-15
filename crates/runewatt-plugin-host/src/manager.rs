//! Plugin lifecycle: compile, instantiate, supervise, restart.
//!
//! Each plugin runs as an actor task that owns its `Store`. All calls into the
//! plugin (events, service calls, timers) are serialized through the actor's
//! mailbox, so a plugin never sees re-entrant calls and a slow plugin only slows
//! itself down. If the instance traps, runs out of fuel, exceeds its memory
//! limit or times out, the instance is discarded, the bridge is told
//! (`plugin_stopped(Failed)`), and the actor restarts it with exponential
//! backoff. After `max_consecutive_failures` it is `Disabled` until reloaded.
//!
//! An error *returned* from `init` (the network is down, a device doesn't answer) is the
//! plugin's answer, not a crash: the plugin is `Waiting`, and `init` is tried again with the
//! same backoff until it succeeds or the plugin is stopped. It's never disabled for that.

use crate::bridge::*;
use crate::host_call::Link;
use crate::policy::{Grants, HostPolicy};
use crate::runtime::{HostSide, Msg, PluginState, PluginStats, Shared};
use crate::{
    backup_v0_1, ble_v0_1, draft_v0_3, inventory_v0_1, lan_draft, lan_v0_1, locale_v0_1, serial_v0_1, udp_v0_1,
    udp_v0_2, udp_v0_3, v0_1, v0_2,
};
use async_trait::async_trait;
use runewatt_pkg::Package;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use wasmtime::component::{Component, Linker};
use wasmtime::{Config, Engine, Store};

/// Plugin API versions this host runs: the current contract (0.2) and the previous one (0.1).
/// See docs/plugin-api.md for the support policy.
pub const SUPPORTED_API: &str = ">=0.1.0, <0.3.0";

/// The experimental async contract (`wit/experimental/v0.3.0-draft`). Runs only with
/// [`HostPolicy::experimental_async`] on. A semver pre-release, so no stable requirement
/// (`^0.3`, `>=0.1`) ever matches it by accident.
pub const EXPERIMENTAL_API: &str = "0.3.0-draft";

/// The versions a host accepts at install and catalog time.
pub fn supported_api(experimental_async: bool) -> semver::VersionReq {
    let req = if experimental_async { ">=0.1.0, <=0.3.0-draft" } else { SUPPORTED_API };
    req.parse().expect("valid version req")
}

/// The contract a plugin's component is bound to, from its manifest's `api`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiVersion {
    /// `runewatt:plugin@0.1.x`, kept for plugins built before 0.2 (N-1).
    V0_1,
    /// `runewatt:plugin@0.2.x`, the current contract.
    V0_2,
    /// `runewatt:plugin@0.3.0-draft`, experimental async.
    Draft0_3,
}

impl ApiVersion {
    pub fn select(api: &semver::Version, experimental_async: bool) -> Result<Self, HostError> {
        if api.to_string() == EXPERIMENTAL_API {
            return if experimental_async {
                Ok(ApiVersion::Draft0_3)
            } else {
                Err(HostError::ExperimentalOff(api.to_string()))
            };
        }
        if !api.pre.is_empty() {
            return Err(HostError::UnsupportedApi(api.to_string()));
        }
        match (api.major, api.minor) {
            (0, 1) => Ok(ApiVersion::V0_1),
            (0, 2) => Ok(ApiVersion::V0_2),
            _ => Err(HostError::UnsupportedApi(api.to_string())),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("plugin {0} is already loaded")]
    AlreadyLoaded(String),
    #[error("plugin {0} is not loaded")]
    NotLoaded(String),
    #[error("unsupported plugin API {0} (host supports {SUPPORTED_API})")]
    UnsupportedApi(String),
    #[error("plugin API {0} is disabled by this host's embedding policy")]
    ExperimentalOff(String),
    #[error("invalid config: {0}")]
    Config(String),
    /// The config only lacks settings the plugin requires: installed, not set up yet.
    #[error("{NOT_SET_UP}: {0}")]
    Unset(String),
    #[error("failed to compile component: {0}")]
    Compile(String),
    #[error("component does not match the runewatt:plugin world: {0}")]
    Link(String),
    #[error("plugin failed to start: {0}")]
    Start(String),
}

impl From<crate::ipc::LoadError> for HostError {
    fn from(e: crate::ipc::LoadError) -> Self {
        match e {
            crate::ipc::LoadError::Compile(e) => HostError::Compile(e),
            crate::ipc::LoadError::Link(e) => HostError::Link(e),
            crate::ipc::LoadError::Worker(e) => HostError::Start(e),
        }
    }
}

/// How an error says a plugin isn't set up yet, whether the host found its required settings
/// empty or the plugin said so from `init` (the server counts these as waiting for setup).
pub const NOT_SET_UP: &str = "not set up yet";

/// How long a plugin whose `init` said it isn't set up waits before trying again on its own.
/// Saving its settings (or reloading it) tries again at once; this only catches a cause that
/// went away by itself.
pub const SETUP_RECHECK: Duration = Duration::from_secs(3600);

/// Whether an error `init` returned says the plugin waits for its owner to set it up: an
/// error whose message starts "not set up yet: " (the SDK's `Error::needs_setup`, an
/// `invalid` error), after the host's "init failed: " and the error's kind. Such a plugin
/// waits for its settings to change instead of retrying, and isn't logged as failing.
pub fn waits_for_setup(err: &str) -> bool {
    let e = err.strip_prefix("init failed: ").unwrap_or(err);
    let e = ["invalid: ", "unavailable: ", "permission denied: "].iter().find_map(|k| e.strip_prefix(k)).unwrap_or(e);
    e.strip_prefix(NOT_SET_UP).is_some_and(|rest| rest.starts_with(": "))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PluginStatus {
    Starting,
    Running,
    Restarting {
        attempt: u32,
        last_error: String,
        retry_in_ms: u64,
    },
    /// `init` returned an error (not a crash): it's tried again in `retry_in_ms`.
    Waiting {
        attempt: u32,
        last_error: String,
        retry_in_ms: u64,
    },
    Disabled {
        error: String,
    },
    Stopped,
}

/// Point-in-time resource usage of one plugin.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StatsSnapshot {
    pub mem_bytes: u64,
    pub mem_limit_bytes: u64,
    /// Cumulative wall time spent inside plugin calls; diff two snapshots for a CPU %.
    pub busy_ns: u64,
    pub calls: u64,
    pub crashes: u64,
    pub entities: usize,
    /// Host bytes pinned by this plugin's entity states, and the budget.
    pub state_bytes: u64,
    pub state_bytes_limit: u64,
    /// State writes refused by the rate limiter / state budget.
    pub writes_refused: u64,
    /// Service calls that missed their deadline.
    pub call_timeouts: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: String,
    pub digest: String,
    pub domains: Vec<String>,
    pub entity_domains: Vec<String>,
    pub granted: Vec<String>,
}

struct Record {
    info: PluginInfo,
    shared: Arc<Shared>,
    status: Arc<Mutex<PluginStatus>>,
    task: JoinHandle<()>,
}

/// The experimental contract's engine and linker.
type AsyncRuntime = (Engine, Arc<Linker<PluginState>>);

pub struct PluginManager {
    engine: Engine,
    linker: Arc<Linker<PluginState>>,
    /// Engine and linker for the experimental async contract, built on first use (only
    /// with [`HostPolicy::experimental_async`]). Separate so stable plugins never run on an
    /// engine with component-model async turned on.
    async_rt: std::sync::OnceLock<Result<AsyncRuntime, String>>,
    /// Swapped by [`PluginManager::set_policy`]; each plugin keeps the policy it was loaded with.
    policy: std::sync::RwLock<Arc<HostPolicy>>,
    bridge: Arc<dyn HostBridge>,
    plugins: Mutex<HashMap<String, Record>>,
    /// Compiled components by cache key, with the plugin each is for: one per plugin, so an
    /// upgrade drops the old version's compiled code instead of keeping it for good.
    components: Mutex<HashMap<String, (String, Component)>>,
    /// Compiled components kept on disk across restarts (see [`PluginManager::with_compiled_cache`]).
    compiled_cache: Option<Arc<crate::compiled_cache::CompiledCache>>,
    /// Estimated host heap pinned by entity state across all plugins (gate H1-a).
    global_state_bytes: Arc<std::sync::atomic::AtomicUsize>,
    /// Makes the network backend for each `runewatt:lan` plugin (real sockets by default).
    lan_network: LanNetworkFactory,
    /// Makes the Bluetooth radio for each `runewatt:ble` plugin (BlueZ on Linux by default).
    ble_radio: BleRadioFactory,
    /// Makes the serial backend for each `runewatt:serial` plugin (the host's ports by default).
    serial: SerialFactory,
    /// What every plugin's serial ports share: who has which open, and the ports Runewatt
    /// keeps for its own radios.
    serial_host: runewatt_lan::SerialHost,
    /// This machine's addresses and gateways, detected once when a LAN plugin first loads
    /// (reset when the policy changes).
    lan_host: Mutex<Option<(Vec<std::net::IpAddr>, Vec<std::net::IpAddr>)>>,
    /// The address announced in plugin mDNS records, read by the default network backend.
    advertise_ip: Arc<std::sync::RwLock<Option<std::net::IpAddr>>>,
    /// Where the LAN agent is, when plugins reach the LAN through it.
    lan_agent: Arc<std::sync::RwLock<Option<runewatt_lan::AgentAddr>>>,
    /// Runewatt's own services that LAN plugins reach by name (the built-in MQTT broker).
    local_services: runewatt_lan::LocalServices,
    /// Push every host call through the wire codec (see [`PluginManager::with_wire_loopback`]).
    wire_loopback: bool,
    /// Run plugins in plugin worker processes, one per trust tier (docs/process-isolation.md):
    /// only on Linux, through [`PluginManager::with_worker`] (the server's `plugin_isolation`
    /// setting) or with `RUNEWATT_PLUGIN_WORKER_EXPERIMENTAL=1`.
    worker: Option<Arc<crate::ipc::WorkerPools>>,
}

/// Builds the network backend for one plugin's `runewatt:lan` session.
pub type LanNetworkFactory = Arc<dyn Fn(&str) -> Box<dyn runewatt_lan::Network> + Send + Sync>;

/// Builds the Bluetooth radio for one plugin's `runewatt:ble` calls.
pub type BleRadioFactory = Arc<dyn Fn(&str) -> Box<dyn runewatt_lan::runewatt_ble::Radio> + Send + Sync>;

/// The host's adapter through BlueZ on Linux; nothing elsewhere.
fn default_ble_radio(_plugin: &str) -> Box<dyn runewatt_lan::runewatt_ble::Radio> {
    if cfg!(target_os = "linux") {
        runewatt_lan::runewatt_ble::bluez::radio()
    } else {
        runewatt_lan::runewatt_ble::NoRadio::boxed("Bluetooth needs a Linux host with BlueZ")
    }
}

/// Builds the serial backend for one plugin's `runewatt:serial` calls.
pub type SerialFactory = Arc<dyn Fn(&str) -> Box<dyn runewatt_lan::runewatt_serial::Serial> + Send + Sync>;

/// The host's own serial ports.
fn default_serial(_plugin: &str) -> Box<dyn runewatt_lan::runewatt_serial::Serial> {
    runewatt_lan::runewatt_serial::system::serial()
}

/// Build the (Cranelift) engine every plugin shares.
pub fn engine() -> anyhow::Result<Engine> {
    engine_for(crate::policy::EngineKind::Cranelift)
}

/// Build the engine every plugin shares, compiling to native code or to Pulley bytecode.
///
/// Component-model async (and the concurrency machinery behind it) is turned off
/// explicitly: wasmtime 51 enables it by default, and no stable contract uses it, so a
/// stable plugin can't reach that code at all.
pub fn engine_for(kind: crate::policy::EngineKind) -> anyhow::Result<Engine> {
    let mut cfg = base_config(kind)?;
    cfg.concurrency_support(false);
    cfg.wasm_component_model_async(false);
    Ok(Engine::new(&cfg)?)
}

/// The engine for the experimental async contract: the same limits plus component-model
/// async (WASI 0.3 `async func`, `stream`, `future`). Nothing beyond that: stackful async,
/// threading, error-context and the other "very incomplete" proposals stay off.
pub fn async_engine_for(kind: crate::policy::EngineKind) -> anyhow::Result<Engine> {
    let mut cfg = base_config(kind)?;
    cfg.concurrency_support(true);
    cfg.wasm_component_model_async(true);
    Ok(Engine::new(&cfg)?)
}

fn base_config(kind: crate::policy::EngineKind) -> anyhow::Result<Config> {
    let mut cfg = Config::new();
    cfg.wasm_component_model(true);
    cfg.consume_fuel(true);
    cfg.max_wasm_stack(1 << 20);
    if kind == crate::policy::EngineKind::Pulley {
        cfg.target(if cfg!(target_pointer_width = "64") { "pulley64" } else { "pulley32" })?;
    }
    Ok(cfg)
}

/// The linker for the experimental async contract, in-process and in the plugin worker.
pub(crate) fn async_linker(engine: &Engine) -> anyhow::Result<Linker<PluginState>> {
    let mut linker: Linker<PluginState> = Linker::new(engine);
    wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
    draft_v0_3::add_to_linker(&mut linker)?;
    lan_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    locale_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    udp_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    udp_v0_2::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    udp_v0_3::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    ble_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    serial_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    inventory_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::media_relay_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::http_stream_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::websocket_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::smtp_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::scan_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    backup_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    lan_draft::add_to_linker(&mut linker)?;
    Ok(linker)
}

/// The linker for the sync contracts, in-process and in the plugin worker.
pub(crate) fn sync_linker(engine: &Engine) -> anyhow::Result<Linker<PluginState>> {
    let mut linker: Linker<PluginState> = Linker::new(engine);
    // WASI p2 is linked so std-based guests work, but the context has no
    // preopens, env, args or sockets: it's an empty room.
    wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
    // Every supported contract version side by side (they use distinct versioned
    // interface names), plus the extensions, which are version-independent.
    v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    v0_2::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    lan_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    locale_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    udp_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    udp_v0_2::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    udp_v0_3::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    ble_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    serial_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    inventory_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::media_relay_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::http_stream_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::websocket_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::smtp_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    crate::scan_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    backup_v0_1::World::add_to_linker::<_, wasmtime::component::HasSelf<_>>(&mut linker, |s| s)?;
    Ok(linker)
}

/// The LAN agent's address from the policy. One that doesn't parse (the settings check it) still
/// keeps plugins off this machine's network: they get an agent nobody answers at.
fn agent_addr(policy: &HostPolicy) -> Option<runewatt_lan::AgentAddr> {
    let text = policy.lan_agent.as_deref()?.trim();
    (!text.is_empty())
        .then(|| runewatt_lan::AgentAddr::parse(text).unwrap_or(runewatt_lan::AgentAddr::Unix(text.into())))
}

impl PluginManager {
    pub fn new(bridge: Arc<dyn HostBridge>, policy: HostPolicy) -> anyhow::Result<Self> {
        let kind = policy.engine;
        let engine = engine_for(kind)?;
        let linker = sync_linker(&engine)?;
        let advertise_ip = Arc::new(std::sync::RwLock::new(policy.lan_advertise_ip));
        let live_ip = advertise_ip.clone();
        let lan_agent = Arc::new(std::sync::RwLock::new(agent_addr(&policy)));
        let agent = lan_agent.clone();
        Ok(PluginManager {
            engine,
            linker: Arc::new(linker),
            async_rt: std::sync::OnceLock::new(),
            policy: std::sync::RwLock::new(Arc::new(policy)),
            bridge,
            plugins: Mutex::new(HashMap::new()),
            components: Mutex::new(HashMap::new()),
            compiled_cache: None,
            global_state_bytes: Default::default(),
            lan_network: Arc::new(move |plugin| match agent.read().unwrap().clone() {
                Some(addr) => Box::new(runewatt_lan::AgentNet::new(addr, plugin)),
                None => Box::new(runewatt_lan::LiveNet { advertise_ip: *live_ip.read().unwrap() }),
            }),
            ble_radio: Arc::new(default_ble_radio),
            serial: Arc::new(default_serial),
            serial_host: Default::default(),
            lan_host: Default::default(),
            advertise_ip,
            lan_agent,
            local_services: Default::default(),
            wire_loopback: false,
            worker: crate::ipc::from_env().map(|cmd| Arc::new(crate::ipc::WorkerPools::new(cmd, kind))),
        })
    }

    /// Use a different network backend for `runewatt:lan` plugins (e.g. device simulators
    /// in tests). The factory gets the plugin id.
    pub fn with_lan_network(mut self, factory: LanNetworkFactory) -> Self {
        self.lan_network = factory;
        self
    }

    /// Offer `service` to every `runewatt:lan` plugin (with a grant naming it).
    pub fn with_local_service(mut self, service: Arc<dyn runewatt_lan::LocalService>) -> Self {
        self.local_services.0.push(service);
        self
    }

    /// Use a different Bluetooth radio for `runewatt:ble` plugins (simulated devices in
    /// tests). The factory gets the plugin id.
    pub fn with_ble_radio(mut self, factory: BleRadioFactory) -> Self {
        self.ble_radio = factory;
        self
    }

    /// Use a different serial backend for `runewatt:serial` plugins (simulated ports in tests).
    /// The factory gets the plugin id.
    pub fn with_serial(mut self, factory: SerialFactory) -> Self {
        self.serial = factory;
        self
    }

    /// Keep compiled components in `dir` (a folder of the server's own data that holds nothing
    /// else, left out of backups), so a restart loads them instead of compiling every plugin
    /// again. See [`crate::compiled_cache`]. Without it, or if the folder can't be opened,
    /// plugins are compiled at every start.
    pub fn with_compiled_cache(mut self, dir: &std::path::Path) -> Self {
        match crate::compiled_cache::CompiledCache::open(dir) {
            Ok(cache) => self.compiled_cache = Some(Arc::new(cache)),
            Err(e) => tracing::warn!("plugins are compiled at every start: can't use {}: {e}", dir.display()),
        }
        self
    }

    /// Drop the compiled copies of `id`, in memory and on disk (it was uninstalled).
    pub async fn forget_compiled(&self, id: &str) {
        self.components.lock().unwrap().retain(|_, (of, _)| of != id);
        if let Some(cache) = self.compiled_cache.clone() {
            let id = id.to_string();
            let _ = tokio::task::spawn_blocking(move || cache.forget(&id)).await;
        }
    }

    /// Encode every host call and reply with the plugin-worker wire codec (postcard) and decode
    /// it again on the way, so tests prove each one survives a process boundary
    /// (docs/process-isolation.md). Costs an encode and a decode per call; panics on a value
    /// that doesn't survive. For tests only.
    #[doc(hidden)]
    pub fn with_wire_loopback(mut self) -> Self {
        self.wire_loopback = true;
        self
    }

    /// Run plugins in worker processes started with `command`, one per trust tier (Linux only;
    /// elsewhere they fail to start). For tests: production chooses worker mode from the
    /// environment when the manager is created.
    #[doc(hidden)]
    pub fn with_worker(mut self, command: crate::ipc::WorkerCommand) -> Self {
        self.worker = Some(Arc::new(crate::ipc::WorkerPools::new(command, self.policy().engine)));
        self
    }

    /// Tests: run plugins through the whole worker protocol, with the worker serving in this
    /// process (on any platform, and without its lockdown).
    #[doc(hidden)]
    pub fn with_in_memory_worker(mut self) -> Self {
        self.worker = Some(Arc::new(crate::ipc::WorkerPools::in_memory(self.policy().engine)));
        self
    }

    /// Keep the ports `reserved` names from every `runewatt:serial` plugin (the sticks Runewatt
    /// runs its own radios on).
    pub fn with_reserved_serial_ports(mut self, reserved: Arc<dyn runewatt_lan::ReservedPorts>) -> Self {
        self.serial_host.reserved.0.push(reserved);
        self
    }

    /// The device session for a plugin whose manifest declares `runewatt:lan`, `runewatt:udp`,
    /// `runewatt:ble`, `runewatt:serial` or `runewatt:scan` (one session serves them all),
    /// with its persisted pins, keystore and listener ports restored.
    async fn lan_session(
        &self,
        m: &runewatt_pkg::Manifest,
        grants: &Grants,
        config: &Value,
    ) -> Option<Arc<Mutex<runewatt_lan::LanSession>>> {
        if !grants.lan_extension
            && !grants.udp_extension
            && !grants.ble_extension
            && !grants.serial_extension
            && !m.has_extension(runewatt_pkg::lan::SCAN_EXTENSION)
        {
            return None;
        }
        let p = self.policy();
        let (self_ips, gateways) = self
            .lan_host
            .lock()
            .unwrap()
            .get_or_insert_with(|| {
                let ips = p.lan_self_ips.clone().unwrap_or_else(runewatt_lan::sysnet::self_ips);
                let gws = p.lan_gateways.clone().unwrap_or_else(runewatt_lan::sysnet::gateways);
                (ips, gws)
            })
            .clone();
        // `{config.<key>}` grants see the schema defaults the plugin itself applies.
        let config = runewatt_pkg::config_schema::with_defaults(m.config_schema.as_ref(), config);
        let mut cfg = runewatt_lan::LanConfig::new(m.id.clone(), grants.lan(), config);
        cfg.ble = grants.ble();
        cfg.serial = grants.serial();
        cfg.serial_host = self.serial_host.clone();
        cfg.self_ips = self_ips;
        cfg.gateways = gateways;
        cfg.extra_lan = p.lan_extra_hosts.clone();
        cfg.listen_port_base = p.lan_listen_port_base;
        cfg.local = self.local_services.clone();
        // A blocking LAN call must finish well inside the export call's wall-clock cap.
        cfg.max_io_timeout_ms =
            (p.call_timeout.as_millis() as u32 / 2).clamp(100, runewatt_lan::session::MAX_IO_TIMEOUT_MS);
        let mut session = runewatt_lan::LanSession::new(cfg, (self.lan_network)(&m.id));
        if grants.ble_extension {
            session.radio = (self.ble_radio)(&m.id);
        }
        if grants.serial_extension {
            session.serial = (self.serial)(&m.id);
        }
        match self.bridge.lan_state_get(&m.id).await {
            Ok(Some(bytes)) => match serde_json::from_slice(&bytes) {
                Ok(state) => session.import_state(state),
                Err(e) => tracing::warn!(plugin = %m.id, "ignoring unreadable LAN state: {e}"),
            },
            Ok(None) => {}
            Err(e) => tracing::warn!(plugin = %m.id, "could not read LAN state: {e}"),
        }
        Some(Arc::new(Mutex::new(session)))
    }

    /// The policy plugins loaded from now on get.
    pub fn policy(&self) -> Arc<HostPolicy> {
        self.policy.read().unwrap().clone()
    }

    /// Replace the policy. Running plugins keep the one they were loaded with until they are
    /// unloaded and loaded again; the engine (Cranelift or Pulley) can't change while running.
    pub fn set_policy(&self, policy: HostPolicy) {
        *self.advertise_ip.write().unwrap() = policy.lan_advertise_ip;
        *self.lan_agent.write().unwrap() = agent_addr(&policy);
        *self.lan_host.lock().unwrap() = None;
        *self.policy.write().unwrap() = Arc::new(policy);
    }

    /// The async engine and linker, built on first use.
    fn async_runtime(&self) -> Result<(Engine, Arc<Linker<PluginState>>), HostError> {
        let kind = self.policy().engine;
        self.async_rt
            .get_or_init(|| {
                let build = || -> anyhow::Result<(Engine, Arc<Linker<PluginState>>)> {
                    let engine = async_engine_for(kind)?;
                    let linker = async_linker(&engine)?;
                    Ok((engine, Arc::new(linker)))
                };
                build().map_err(|e| format!("{e:#}"))
            })
            .clone()
            .map_err(HostError::Compile)
    }

    /// Module-shape caps before Cranelift sees the bytes (v0.4). Packages were checked against
    /// the defaults at install; this re-checks at every load, with the host's (possibly
    /// tighter) limits.
    fn check_shape(&self, wasm: &[u8]) -> Result<(), HostError> {
        let limits = self.policy().module_limits.clamp_to(&runewatt_pkg::ShapeLimits::default());
        runewatt_pkg::check_component(wasm, &limits)
            .map(drop)
            .map_err(|e| HostError::Compile(format!("refused before compiling: {e}")))
    }

    async fn component(&self, pkg: &Package, engine: &Engine, cache_key: &str) -> Result<Component, HostError> {
        if let Some((_, c)) = self.components.lock().unwrap().get(cache_key) {
            return Ok(c.clone());
        }
        let engine = engine.clone();
        // Checked even when a compiled copy is kept: the host's limits may have tightened.
        self.check_shape(pkg.wasm())?;
        let wasm = pkg.wasm().to_vec();
        let cache = self.compiled_cache.clone();
        let (plugin, key) = (pkg.manifest().id.clone(), cache_key.to_string());
        let (c, _) = tokio::task::spawn_blocking(move || {
            crate::compiled_cache::load_or_compile(cache.as_deref(), &engine, &plugin, &key, &wasm)
        })
        .await
        .map_err(|e| HostError::Compile(e.to_string()))?
        .map_err(|e| HostError::Compile(format!("{e:#}")))?;
        let id = &pkg.manifest().id;
        let mut components = self.components.lock().unwrap();
        components.retain(|key, (of, _)| of != id || key == cache_key);
        components.insert(cache_key.to_string(), (id.clone(), c.clone()));
        Ok(c)
    }

    /// Load and start a plugin. Returns once the first `init` has completed.
    /// If `init` fails or traps, the error is returned and the plugin stays
    /// registered in `Waiting` (an error `init` returned), `Restarting` or `Disabled`
    /// state (visible in the UI).
    pub async fn load(&self, pkg: &Package, approved: &[String], config: Value) -> Result<(), HostError> {
        self.load_in(pkg, approved, config, crate::ipc::WorkerTier::Sideloaded).await
    }

    /// [`PluginManager::load`], naming the worker the plugin runs in, in worker mode: the one
    /// for its trust tier (docs/process-isolation.md). `load` alone uses the least trusted.
    pub async fn load_in(
        &self,
        pkg: &Package,
        approved: &[String],
        config: Value,
        tier: crate::ipc::WorkerTier,
    ) -> Result<(), HostError> {
        let m = pkg.manifest();
        let version = ApiVersion::select(&m.api, self.policy().experimental_async)?;
        for d in &m.domains {
            if crate::compat::is_reserved_domain(d) {
                return Err(HostError::Config(format!("domain {d:?} is reserved for Home Assistant core namespaces")));
            }
        }
        validate_config_async(m.config_schema.as_ref(), &config).await?;
        if self.plugins.lock().unwrap().contains_key(&m.id) {
            return Err(HostError::AlreadyLoaded(m.id.clone()));
        }
        let (engine, linker, cache_key) = match version {
            ApiVersion::Draft0_3 => {
                let (e, l) = self.async_runtime()?;
                (e, l, format!("async:{}", pkg.digest()))
            }
            _ => (self.engine.clone(), self.linker.clone(), pkg.digest().to_string()),
        };
        let undeclared = undeclared_extensions(m);
        let worker = self.worker.as_ref().map(|pools| crate::ipc::WorkerPlan {
            pool: pools.get(tier).clone(),
            digest: pkg.digest().to_string(),
            wasm: Arc::from(pkg.wasm()),
            engine: pools.engine(),
            api: match version {
                ApiVersion::V0_1 => crate::ipc::Api::V0_1,
                ApiVersion::V0_2 => crate::ipc::Api::V0_2,
                ApiVersion::Draft0_3 => crate::ipc::Api::Draft0_3,
            },
            undeclared: undeclared.clone(),
        });
        // Type-check imports/exports now so mismatches fail at load, not at start.
        let pre = if let Some(plan) = &worker {
            // In the worker, which compiles it: the server compiles no plugin wasm itself.
            self.check_shape(pkg.wasm())?;
            plan.load().await.map_err(HostError::from)?;
            BoundPre::InWorker
        } else {
            let component = self.component(pkg, &engine, &cache_key).await?;
            let pre = linker.instantiate_pre(&component).map_err(|e| HostError::Link(format!("{e:#}")))?;
            let link = |e: wasmtime::Error| HostError::Link(format!("{e:#} (manifest api {})", m.api));
            let pre = match version {
                ApiVersion::V0_1 => BoundPre::V0_1(v0_1::Pre::new(pre).map_err(link)?),
                ApiVersion::V0_2 => BoundPre::V0_2(v0_2::Pre::new(pre).map_err(link)?),
                ApiVersion::Draft0_3 => BoundPre::Draft(draft_v0_3::Pre::new(pre).map_err(link)?),
            };
            check_extension_imports(&component, &engine, &undeclared).map_err(HostError::Link)?;
            pre
        };

        let policy = self.policy();
        let grants = Grants::from_manifest(m, approved, &policy);
        let lan = self.lan_session(m, &grants, &config).await;
        let (tx, rx) = mpsc::channel(policy.mailbox);
        let shared = Arc::new(Shared {
            udp6_owner: Default::default(),
            catalog: runewatt_pkg::i18n::Catalog::from_package(pkg),
            id: m.id.clone(),
            grants: grants.clone(),
            policy: policy.clone(),
            bridge: self.bridge.clone(),
            config_json: Mutex::new(config.to_string()),
            owned: Mutex::new(Default::default()),
            mailbox: tx,
            next_timer: AtomicU64::new(1),
            stats: Default::default(),
            state_bytes: Mutex::new(Default::default()),
            global_state_bytes: self.global_state_bytes.clone(),
            write_bucket: Mutex::new(crate::runtime::TokenBucket::new(
                policy.state_writes_per_sec,
                policy.state_write_burst,
            )),
            event_bucket: Mutex::new(crate::runtime::TokenBucket::new(
                policy.event_fires_per_sec,
                policy.event_fire_burst,
            )),
            log_bucket: Mutex::new(crate::runtime::TokenBucket::new(policy.log_lines_per_sec, policy.log_burst)),
            logs_dropped: Default::default(),
            inflight: Default::default(),
            consecutive_timeouts: Default::default(),
            latency_ewma_ms: Default::default(),
            abort: tokio::sync::Notify::new(),
            lan,
            smtp: Default::default(),
        });
        let status = Arc::new(Mutex::new(PluginStatus::Starting));
        let (ready_tx, ready_rx) = oneshot::channel();
        let actor = Actor {
            engine,
            pre,
            shared: shared.clone(),
            status: status.clone(),
            wire_loopback: self.wire_loopback,
            worker,
        };
        let task = tokio::spawn(actor.run(rx, ready_tx));
        let info = PluginInfo {
            id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.to_string(),
            api: m.api.to_string(),
            digest: pkg.digest().to_string(),
            domains: m.domains.clone(),
            entity_domains: grants.entity_domains.clone(),
            granted: grants.capabilities.iter().map(ToString::to_string).collect(),
        };
        self.plugins.lock().unwrap().insert(m.id.clone(), Record { info, shared, status, task });
        match ready_rx.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(HostError::Start(e)),
            Err(_) => Err(HostError::Start("plugin actor exited".into())),
        }
    }

    fn mailbox(&self, id: &str) -> Result<mpsc::Sender<Msg>, HostError> {
        self.plugins
            .lock()
            .unwrap()
            .get(id)
            .map(|r| r.shared.mailbox.clone())
            .ok_or_else(|| HostError::NotLoaded(id.into()))
    }

    /// Restart the plugin instance (re-runs `init`; config is unchanged).
    pub async fn reload(&self, id: &str) -> Result<(), HostError> {
        if let Some(record) = self.plugins.lock().unwrap().get(id) {
            record.shared.invalidate_udp6_owner(true);
        }
        let (ack, rx) = oneshot::channel();
        self.mailbox(id)?.send(Msg::Reload(ack)).await.map_err(|_| HostError::NotLoaded(id.into()))?;
        let _ = rx.await;
        Ok(())
    }

    /// Validate and apply a new user config. A 0.2+ plugin is offered it through
    /// `on-config-changed`; if it declines (or is 0.1), the instance restarts so `init` sees it.
    pub async fn set_config(&self, id: &str, schema: Option<&Value>, config: Value) -> Result<(), HostError> {
        validate_config_async(schema, &config).await?;
        let shared = self
            .plugins
            .lock()
            .unwrap()
            .get(id)
            .map(|r| r.shared.clone())
            .ok_or_else(|| HostError::NotLoaded(id.into()))?;
        let text = config.to_string();
        shared.invalidate_udp6_owner(false);
        *shared.config_json.lock().unwrap() = text.clone();
        let (ack, rx) = oneshot::channel();
        self.mailbox(id)?.send(Msg::Reconfigure(text, ack)).await.map_err(|_| HostError::NotLoaded(id.into()))?;
        let _ = rx.await;
        Ok(())
    }

    /// The config a plugin is running with.
    pub fn config(&self, id: &str) -> Option<Value> {
        let g = self.plugins.lock().unwrap();
        let s = g.get(id)?.shared.config_json.lock().unwrap().clone();
        serde_json::from_str(&s).ok()
    }

    /// Stop and forget a plugin.
    pub async fn unload(&self, id: &str) -> Result<(), HostError> {
        if let Some(record) = self.plugins.lock().unwrap().get(id) {
            record.shared.invalidate_udp6_owner(true);
        }
        let (ack, rx) = oneshot::channel();
        let _ = self.mailbox(id)?.send(Msg::Stop(ack)).await;
        let _ = tokio::time::timeout(Duration::from_secs(10), rx).await;
        if let Some(r) = self.plugins.lock().unwrap().remove(id) {
            r.task.abort();
            // Its entities are no longer charged: the bridge drops their attributes when the
            // plugin stops (they show as `unavailable`).
            let mine: usize = r.shared.state_bytes.lock().unwrap().drain().map(|(_, b)| b).sum();
            self.global_state_bytes.fetch_sub(
                mine.min(self.global_state_bytes.load(std::sync::atomic::Ordering::Relaxed)),
                std::sync::atomic::Ordering::Relaxed,
            );
        }
        Ok(())
    }

    /// Estimated host heap pinned by entity state across all plugins.
    pub fn global_state_bytes(&self) -> usize {
        self.global_state_bytes.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub async fn unload_all(&self) {
        let ids: Vec<String> = self.plugins.lock().unwrap().keys().cloned().collect();
        for id in ids {
            let _ = self.unload(&id).await;
        }
    }

    /// The plugin worker, in worker mode (docs/process-isolation.md); `None` in-process.
    pub fn worker_status(&self) -> Option<Vec<crate::ipc::WorkerStatus>> {
        self.worker.as_ref().map(|pools| pools.status())
    }

    pub fn status(&self, id: &str) -> Option<PluginStatus> {
        self.plugins.lock().unwrap().get(id).map(|r| r.status.lock().unwrap().clone())
    }

    pub fn list(&self) -> Vec<(PluginInfo, PluginStatus)> {
        let mut v: Vec<_> =
            self.plugins.lock().unwrap().values().map(|r| (r.info.clone(), r.status.lock().unwrap().clone())).collect();
        v.sort_by(|a, b| a.0.id.cmp(&b.0.id));
        v
    }

    /// Resource usage snapshot for a loaded plugin.
    pub fn stats(&self, id: &str) -> Option<StatsSnapshot> {
        use std::sync::atomic::Ordering::Relaxed;
        let g = self.plugins.lock().unwrap();
        let r = g.get(id)?;
        let s: &PluginStats = &r.shared.stats;
        Some(StatsSnapshot {
            mem_bytes: s.mem_bytes.load(Relaxed),
            mem_limit_bytes: r.shared.grants.memory_bytes as u64,
            busy_ns: s.busy_ns.load(Relaxed),
            calls: s.calls.load(Relaxed),
            crashes: s.crashes.load(Relaxed),
            entities: r.shared.owned.lock().unwrap().len(),
            state_bytes: s.state_bytes.load(Relaxed),
            state_bytes_limit: r.shared.policy.max_state_bytes_total as u64,
            writes_refused: s.writes_refused.load(Relaxed),
            call_timeouts: s.call_timeouts.load(Relaxed),
        })
    }

    /// Entity ids owned by a plugin.
    pub fn owned_entities(&self, id: &str) -> Vec<String> {
        self.plugins
            .lock()
            .unwrap()
            .get(id)
            .map(|r| {
                let mut v: Vec<String> = r.shared.owned.lock().unwrap().iter().cloned().collect();
                v.sort();
                v
            })
            .unwrap_or_default()
    }

    /// Check an address against a plugin's `lan:*` grants exactly as the plugin's own
    /// connections are checked (name rules, host-side resolution, hard blocks, the grant, the
    /// gateway rule, audit and the new-target budget), for the core to connect on the plugin's
    /// behalf, e.g. to a camera stream the plugin describes. `kind` is `"tcp"` or `"http"`.
    /// Returns the address to connect to; a plugin without LAN access is refused.
    pub async fn check_lan_target(
        &self,
        id: &str,
        kind: &str,
        host: &str,
        port: u16,
    ) -> Result<std::net::IpAddr, String> {
        let lan = self.plugins.lock().unwrap().get(id).and_then(|r| r.shared.lan.clone());
        let lan = lan.ok_or_else(|| format!("plugin {id} has no LAN access"))?;
        let (kind, host) = (kind.to_owned(), host.to_owned());
        // Resolution can block, so it runs off the async runtime.
        tokio::task::spawn_blocking(move || {
            crate::runtime::lock_lan(&lan).check_lan_target(&kind, &host, port).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// The certificate (sha256 hex of the leaf) plugin `id` pinned on first use for
    /// `target` (`host:port`, the host as the plugin wrote it), so the server can reach the same
    /// device over HTTPS on the plugin's behalf (camera snapshots) with the same trust.
    pub fn lan_pin(&self, id: &str, target: &str) -> Option<String> {
        let lan = self.plugins.lock().unwrap().get(id).and_then(|r| r.shared.lan.clone())?;
        crate::runtime::lock_lan(&lan).pins.get(target).cloned()
    }

    /// One step of keeping a backup with a `runewatt:backup` plugin (`wit/backup/v0.1.0`):
    /// `service` is the step (`put_part`), `data` its arguments. Delivered to the plugin's
    /// `on-service-call` in the reserved `runewatt_backup` domain, with the whole call budget
    /// (`call_timeout`) rather than a service call's deadline, since a step sends a part over
    /// the internet; a slow step doesn't count against the plugin's health.
    pub async fn backup_call(&self, id: &str, service: &str, data: Value) -> BridgeResult<Option<Value>> {
        let shared = self.plugins.lock().unwrap().get(id).map(|r| r.shared.clone());
        let shared = shared.ok_or_else(|| BridgeError::NotFound(format!("plugin {id} is not loaded")))?;
        let Some(_guard) = shared.inflight.try_enter(shared.policy.max_inflight_calls) else {
            return Err(BridgeError::Unavailable(format!("plugin {id} is busy")));
        };
        let call = ServiceCall {
            domain: runewatt_pkg::capability::BACKUP_DOMAIN.into(),
            service: service.into(),
            data,
            target_entity_ids: vec![],
            return_response: true,
            context: None,
        };
        let (tx, rx) = oneshot::channel();
        let work = async {
            shared
                .mailbox
                .send(Msg::ServiceCall(call, tx))
                .await
                .map_err(|_| BridgeError::Unavailable("plugin is not running".into()))?;
            rx.await.map_err(|_| BridgeError::Unavailable("plugin stopped".into()))?
        };
        let budget = shared.policy.call_timeout;
        tokio::time::timeout(budget, work)
            .await
            .map_err(|_| BridgeError::Timeout(format!("plugin {id} did not finish the step within {budget:?}")))?
    }

    /// Deliver a service call directly (the server normally goes through the
    /// `PluginHandler` it got from `plugin_started`).
    pub async fn call_service(&self, id: &str, call: ServiceCall) -> BridgeResult<Option<Value>> {
        let shared = self.plugins.lock().unwrap().get(id).map(|r| r.shared.clone());
        let shared = shared.ok_or_else(|| BridgeError::NotFound(format!("plugin {id} is not loaded")))?;
        ActorHandle { shared }.handle_service_call(call).await
    }
}

/// Max serialized size of a plugin's user config.
pub const MAX_CONFIG_BYTES: usize = 64 * 1024;
/// Wall-clock budget for compiling the schema and validating a config.
pub const CONFIG_VALIDATION_TIMEOUT: Duration = Duration::from_secs(2);

/// Validate a config object against the manifest's JSON Schema (if any).
///
/// The schema must be in the flat safe subset (`runewatt_pkg::config_schema`);
/// manifests are checked when parsed, and checked again here so no path can hand
/// the validator a recursive schema (v0.2 gate finding N1). Prefer
/// [`validate_config_async`] from async code: it runs off the runtime with a
/// time budget.
pub fn validate_config(schema: Option<&Value>, config: &Value) -> Result<(), HostError> {
    if !config.is_object() {
        return Err(HostError::Config("config must be a JSON object".into()));
    }
    let size = serde_json::to_vec(config).map(|v| v.len()).unwrap_or(usize::MAX);
    if size > MAX_CONFIG_BYTES {
        return Err(HostError::Config(format!("config is {size} bytes (max {MAX_CONFIG_BYTES})")));
    }
    let Some(schema) = schema else { return Ok(()) };
    runewatt_pkg::config_schema::check(schema)
        .map_err(|e| HostError::Config(format!("plugin's config_schema is not allowed: {e}")))?;
    // Linear-time pattern engine with a compiled-size cap, matching `config_schema::check`:
    // matching cost is bounded by input size, so the timeout below is a backstop, not the
    // defense (v0.2-rerun L-A).
    let limit = runewatt_pkg::config_schema::PATTERN_SIZE_LIMIT;
    let v = jsonschema::options()
        .with_pattern_options(jsonschema::PatternOptions::regex().size_limit(limit).dfa_size_limit(limit))
        .build(schema)
        .map_err(|e| HostError::Config(format!("plugin's config_schema is invalid: {e}")))?;
    let mut unset = true;
    let errors: Vec<String> = v
        .iter_errors(config)
        .take(5)
        .map(|e| {
            let path = e.instance_path.to_string();
            unset &= path.is_empty() && matches!(e.kind, jsonschema::error::ValidationErrorKind::Required { .. });
            if path.is_empty() { e.to_string() } else { format!("{path}: {e}") }
        })
        .collect();
    match (errors.is_empty(), unset) {
        (true, _) => Ok(()),
        (false, true) => Err(HostError::Unset(errors.join("; "))),
        (false, false) => Err(HostError::Config(errors.join("; "))),
    }
}

/// [`validate_config`] on a blocking thread with [`CONFIG_VALIDATION_TIMEOUT`].
pub async fn validate_config_async(schema: Option<&Value>, config: &Value) -> Result<(), HostError> {
    let (schema, config) = (schema.cloned(), config.clone());
    let task = tokio::task::spawn_blocking(move || validate_config(schema.as_ref(), &config));
    match tokio::time::timeout(CONFIG_VALIDATION_TIMEOUT, task).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => Err(HostError::Config(format!("config validation failed: {e}"))),
        Err(_) => Err(HostError::Config("config validation took too long".into())),
    }
}

/// The `PluginHandler` given to the bridge.
///
/// Every routed call has a deadline (`service_call_deadline`, capped by `call_timeout`)
/// and a plugin may only have `max_inflight_calls` outstanding, with as many more waiting at
/// most half a deadline for a place, so a slow or hostile plugin can hold a caller for at most
/// one and a half deadlines and can't make calls stack up. Missed
/// deadlines count towards health: after `max_call_timeouts` in a row the instance is
/// abandoned and restarted like a crash.
struct ActorHandle {
    shared: Arc<Shared>,
}

#[async_trait]
impl PluginHandler for ActorHandle {
    async fn handle_service_call(&self, call: ServiceCall) -> BridgeResult<Option<Value>> {
        use std::sync::atomic::Ordering::Relaxed;
        let s = &self.shared;
        let full = s.policy.service_call_deadline.min(s.policy.call_timeout);
        // A burst waits up to half a deadline for a place; the deadline runs from getting one.
        let Some(_guard) = s.inflight.enter(s.policy.max_inflight_calls, full / 2).await else {
            return Err(BridgeError::Unavailable(format!(
                "plugin {} is busy ({} calls in flight)",
                s.id, s.policy.max_inflight_calls
            )));
        };
        // Gate L-2: a plugin that answers every routed call just inside the deadline used to
        // hold house-wide calls (`entity_id: all`, areas) for ~deadline each, forever, with no
        // health penalty. Track a moving average of answer latency: an owner that is slow on
        // average gets a quarter of the deadline, and slow answers no longer reset the
        // missed-deadline count, so it is restarted (and eventually disabled) like a hung one.
        let slow_ms = (full.as_millis() / 2) as u64;
        let degraded = s.latency_ewma_ms.load(Relaxed) > slow_ms;
        let deadline = if degraded { full / 4 } else { full };
        let started = Instant::now();
        let (tx, rx) = oneshot::channel();
        let work = async {
            s.mailbox
                .send(Msg::ServiceCall(call, tx))
                .await
                .map_err(|_| BridgeError::Unavailable("plugin is not running".into()))?;
            rx.await.map_err(|_| BridgeError::Unavailable("plugin stopped".into()))?
        };
        let ewma = |sample: u64| {
            let old = s.latency_ewma_ms.load(Relaxed);
            s.latency_ewma_ms.store((old * 3 + sample) / 4, Relaxed);
        };
        match tokio::time::timeout(deadline, work).await {
            Ok(r) => {
                let ms = started.elapsed().as_millis() as u64;
                ewma(ms);
                if ms <= slow_ms {
                    s.consecutive_timeouts.store(0, Relaxed);
                }
                r
            }
            Err(_) => {
                ewma(full.as_millis() as u64);
                s.stats.call_timeouts.fetch_add(1, Relaxed);
                let n = s.consecutive_timeouts.fetch_add(1, Relaxed) + 1;
                if n >= s.policy.max_call_timeouts {
                    tracing::warn!(plugin = %s.id, "{n} service calls in a row missed their deadline{}; restarting", if degraded { " (slow owner)" } else { "" });
                    s.consecutive_timeouts.store(0, Relaxed);
                    s.abort.notify_one();
                }
                Err(BridgeError::Unavailable(format!("plugin {} did not answer within {deadline:?}", s.id)))
            }
        }
    }
}

// ------------------------------------------------------------------ instance

pub(crate) enum CallError {
    /// The plugin returned an error; the instance is healthy.
    Plugin(BridgeError),
    /// Trap / out of fuel / out of memory / timeout. The instance is dead.
    Crash(String),
}

impl CallError {
    fn message(&self) -> String {
        match self {
            CallError::Plugin(e) => e.to_string(),
            CallError::Crash(m) => m.clone(),
        }
    }
}

/// A component type-checked against one contract version.
pub(crate) enum BoundPre {
    V0_1(v0_1::Pre<PluginState>),
    V0_2(v0_2::Pre<PluginState>),
    Draft(draft_v0_3::Pre<PluginState>),
    /// Type-checked in the plugin worker, which keeps the compiled component.
    InWorker,
}

/// The extensions a manifest doesn't declare, with the WIT package each one's imports are in.
/// Extension imports must be declared: LAN access is an opt-in the user saw on the consent
/// sheet, and declaring the locale extension makes an older host refuse the package at install
/// instead of failing to link it.
pub(crate) fn undeclared_extensions(m: &runewatt_pkg::Manifest) -> Vec<crate::ipc::UndeclaredExtension> {
    [
        (runewatt_lan::EXTENSION, runewatt_pkg::lan::WIT_PACKAGE),
        (runewatt_pkg::i18n::EXTENSION, runewatt_pkg::i18n::WIT_PACKAGE),
        (runewatt_pkg::lan::UDP_EXTENSION, runewatt_pkg::lan::UDP_WIT_PACKAGE),
        (runewatt_pkg::lan::UDP_DISCOVERY_EXTENSION, runewatt_pkg::lan::UDP_DISCOVERY_WIT_INTERFACE),
        (runewatt_pkg::lan::UDP_IPV6_EXTENSION, runewatt_pkg::lan::UDP_IPV6_WIT_INTERFACE),
        (runewatt_pkg::ble::EXTENSION, runewatt_pkg::ble::WIT_PACKAGE),
        (runewatt_pkg::serial::EXTENSION, runewatt_pkg::serial::WIT_PACKAGE),
        (runewatt_pkg::capability::BACKUP_EXTENSION, "runewatt:backup"),
        ("runewatt:inventory@0.1.0", "runewatt:inventory"),
        ("runewatt:media-relay@0.1.0", "runewatt:media-relay"),
        ("runewatt:http-stream@0.1.0", "runewatt:http-stream"),
        ("runewatt:websocket@0.1.0", "runewatt:websocket"),
        ("runewatt:smtp@0.1.0", "runewatt:smtp"),
        (runewatt_pkg::lan::SCAN_EXTENSION, runewatt_pkg::lan::SCAN_WIT_PACKAGE),
    ]
    .into_iter()
    .filter(|(extension, _)| !m.has_extension(extension))
    .map(|(extension, package)| crate::ipc::UndeclaredExtension {
        extension: extension.to_owned(),
        package: package.to_owned(),
    })
    .collect()
}

/// Refuse a component that imports from an extension its manifest doesn't declare.
pub(crate) fn check_extension_imports(
    component: &Component,
    engine: &Engine,
    undeclared: &[crate::ipc::UndeclaredExtension],
) -> Result<(), String> {
    for (name, _) in component.component_type().imports(engine) {
        if let Some(u) = undeclared.iter().find(|u| {
            if u.package == runewatt_pkg::lan::UDP_IPV6_WIT_INTERFACE {
                name == u.package
            } else {
                name.starts_with(u.package.as_str())
            }
        }) {
            return Err(format!(
                "component imports {name} but the manifest does not declare \"extensions\": [\"{}\"]",
                u.extension
            ));
        }
    }
    Ok(())
}

/// A live instance of a sync contract version.
enum Bound {
    V0_1(v0_1::World),
    V0_2(v0_2::World),
}

struct Instance {
    store: Store<PluginState>,
    world: Bound,
    /// The server side of the store's host calls, for timer delivery.
    host: Arc<HostSide>,
}

/// A live instance of a sync plugin: in this process, or in the plugin worker.
enum Live {
    Local(Instance),
    Worker(crate::ipc::RemoteInstance),
}

impl Live {
    fn host(&self) -> &Arc<HostSide> {
        match self {
            Live::Local(i) => &i.host,
            Live::Worker(w) => &w.host,
        }
    }

    /// Resolves when the instance is gone while idle, because the plugin worker went away;
    /// never for an in-process instance. Cancel safe.
    async fn lost(&mut self) -> String {
        match self {
            Live::Local(_) => std::future::pending().await,
            Live::Worker(w) => w.lost().await,
        }
    }

    async fn init(&mut self, config: &String, timeout: Duration) -> Result<(), CallError> {
        match self {
            Live::Local(i) => i.init(config, timeout).await,
            Live::Worker(w) => w.init(config, timeout).await,
        }
    }

    async fn shutdown(&mut self, timeout: Duration) {
        match self {
            Live::Local(i) => i.shutdown(timeout).await,
            Live::Worker(w) => w.shutdown(timeout).await,
        }
    }

    async fn on_event(&mut self, ev: Event, timeout: Duration) -> Result<(), CallError> {
        match self {
            Live::Local(i) => i.on_event(ev, timeout).await,
            Live::Worker(w) => w.on_event(ev, timeout).await,
        }
    }

    async fn on_service_call(&mut self, call: ServiceCall, timeout: Duration) -> Result<Option<String>, CallError> {
        match self {
            Live::Local(i) => i.on_service_call(call, timeout).await,
            Live::Worker(w) => w.on_service_call(call, timeout).await,
        }
    }

    async fn on_timer(&mut self, id: u64, timeout: Duration) -> Result<(), CallError> {
        match self {
            Live::Local(i) => i.on_timer(id, timeout).await,
            Live::Worker(w) => w.on_timer(id, timeout).await,
        }
    }

    async fn on_config_changed(&mut self, config: &String, timeout: Duration) -> Result<bool, CallError> {
        match self {
            Live::Local(i) => i.on_config_changed(config, timeout).await,
            Live::Worker(w) => w.on_config_changed(config, timeout).await,
        }
    }
}

/// A store with the plugin's memory limiter and fuel settings, and the server side its link
/// leads to (direct, or through the wire codec with `wire_loopback`).
pub(crate) fn new_store(
    engine: &Engine,
    shared: &Arc<Shared>,
    wire_loopback: bool,
) -> Result<(Store<PluginState>, Arc<HostSide>), String> {
    // A fresh instance starts with no memory of its own.
    shared.stats.mem_bytes.store(0, std::sync::atomic::Ordering::Relaxed);
    let host = Arc::new(HostSide::new(shared.clone()));
    let link = if wire_loopback { Link::loopback(host.clone()) } else { Link::direct(host.clone()) };
    let mut store = Store::new(engine, PluginState::new(link, shared.grants.memory_bytes, shared.stats.clone()));
    store.limiter(|s| &mut s.limits);
    store.set_fuel(shared.policy.fuel_per_call).map_err(|e| e.to_string())?;
    store.fuel_async_yield_interval(Some(shared.policy.fuel_yield_interval)).map_err(|e| e.to_string())?;
    Ok((store, host))
}

/// 0.1 handlers return plain strings: the caller sees an internal error.
pub(crate) fn v1<R>(r: wasmtime::Result<Result<R, String>>) -> wasmtime::Result<Result<R, BridgeError>> {
    r.map(|r| r.map_err(BridgeError::Internal))
}

/// 0.2 handlers return a typed error.
pub(crate) fn v2<R>(
    r: wasmtime::Result<Result<R, v0_2::runewatt::plugin::types::Error>>,
) -> wasmtime::Result<Result<R, BridgeError>> {
    r.map(|r| r.map_err(v0_2::error_from))
}

impl Instance {
    async fn new(engine: &Engine, pre: &BoundPre, shared: Arc<Shared>, wire_loopback: bool) -> Result<Self, String> {
        let (mut store, host) = new_store(engine, &shared, wire_loopback)?;
        let world = match pre {
            BoundPre::V0_1(p) => p.instantiate_async(&mut store).await.map(Bound::V0_1),
            BoundPre::V0_2(p) => p.instantiate_async(&mut store).await.map(Bound::V0_2),
            BoundPre::Draft(_) => unreachable!("async plugins run in draft_v0_3"),
            BoundPre::InWorker => return Err("the plugin runs in the plugin worker".into()),
        }
        .map_err(|e| describe_trap(&e, &store))?;
        Ok(Instance { store, world, host })
    }

    fn refuel(&mut self) {
        let fuel = self.host.shared.policy.fuel_per_call;
        let _ = self.store.set_fuel(fuel);
    }

    async fn init(&mut self, config: &String, timeout: Duration) -> Result<(), CallError> {
        self.refuel();
        let t0 = Instant::now();
        let Instance { store, world, host } = self;
        let abort = host.shared.clone();
        let r = match world {
            Bound::V0_1(w) => {
                guarded(
                    async { v1(w.runewatt_plugin_lifecycle().call_init(&mut *store, config).await) },
                    timeout,
                    &abort,
                )
                .await
            }
            Bound::V0_2(w) => {
                guarded(
                    async { v2(w.runewatt_plugin_lifecycle().call_init(&mut *store, config).await) },
                    timeout,
                    &abort,
                )
                .await
            }
        };
        finish(r, store, &abort, t0)
    }

    async fn shutdown(&mut self, timeout: Duration) {
        self.refuel();
        let Instance { store, world, .. } = self;
        let _ = match world {
            Bound::V0_1(w) => {
                tokio::time::timeout(timeout, w.runewatt_plugin_lifecycle().call_shutdown(&mut *store)).await
            }
            Bound::V0_2(w) => {
                tokio::time::timeout(timeout, w.runewatt_plugin_lifecycle().call_shutdown(&mut *store)).await
            }
        };
    }

    async fn on_event(&mut self, ev: Event, timeout: Duration) -> Result<(), CallError> {
        self.refuel();
        let t0 = Instant::now();
        let Instance { store, world, host } = self;
        let abort = host.shared.clone();
        let r = match world {
            Bound::V0_1(w) => {
                let ev = v0_1::event_to(ev);
                guarded(
                    async { v1(w.runewatt_plugin_handlers().call_on_event(&mut *store, &ev).await) },
                    timeout,
                    &abort,
                )
                .await
            }
            Bound::V0_2(w) => {
                let ev = v0_2::event_to(ev);
                guarded(
                    async { v2(w.runewatt_plugin_handlers().call_on_event(&mut *store, &ev).await) },
                    timeout,
                    &abort,
                )
                .await
            }
        };
        finish(r, store, &abort, t0)
    }

    async fn on_service_call(&mut self, call: ServiceCall, timeout: Duration) -> Result<Option<String>, CallError> {
        self.refuel();
        let t0 = Instant::now();
        let Instance { store, world, host } = self;
        let abort = host.shared.clone();
        let r = match world {
            Bound::V0_1(w) => {
                let call = v0_1::call_to(call);
                guarded(
                    async { v1(w.runewatt_plugin_handlers().call_on_service_call(&mut *store, &call).await) },
                    timeout,
                    &abort,
                )
                .await
            }
            Bound::V0_2(w) => {
                let call = v0_2::call_to(call);
                guarded(
                    async { v2(w.runewatt_plugin_handlers().call_on_service_call(&mut *store, &call).await) },
                    timeout,
                    &abort,
                )
                .await
            }
        };
        finish(r, store, &abort, t0)
    }

    async fn on_timer(&mut self, id: u64, timeout: Duration) -> Result<(), CallError> {
        self.refuel();
        let t0 = Instant::now();
        let Instance { store, world, host } = self;
        let abort = host.shared.clone();
        let r = match world {
            Bound::V0_1(w) => {
                guarded(
                    async { v1(w.runewatt_plugin_handlers().call_on_timer(&mut *store, id).await) },
                    timeout,
                    &abort,
                )
                .await
            }
            Bound::V0_2(w) => {
                // Timers are named in 0.2; one that lost its name was replaced or canceled.
                let Some(key) = host.timer_key(id) else { return Ok(()) };
                guarded(
                    async { v2(w.runewatt_plugin_handlers().call_on_timer(&mut *store, &key).await) },
                    timeout,
                    &abort,
                )
                .await
            }
        };
        host.timer_done(id);
        finish(r, store, &abort, t0)
    }

    /// Offer a new config. `Ok(true)`: the plugin is running with it. `Ok(false)`: restart.
    async fn on_config_changed(&mut self, config: &String, timeout: Duration) -> Result<bool, CallError> {
        self.refuel();
        let t0 = Instant::now();
        let Instance { store, world, host } = self;
        let abort = host.shared.clone();
        let r = match world {
            Bound::V0_1(_) => return Ok(false),
            Bound::V0_2(w) => {
                guarded(
                    async { v2(w.runewatt_plugin_handlers().call_on_config_changed(&mut *store, config).await) },
                    timeout,
                    &abort,
                )
                .await
            }
        };
        match finish(r, store, &abort, t0) {
            Ok(()) => Ok(true),
            Err(CallError::Plugin(_)) => Ok(false),
            Err(crash) => Err(crash),
        }
    }
}

pub(crate) fn describe_trap(e: &wasmtime::Error, store: &Store<PluginState>) -> String {
    describe_error(e, &store.data().output.text())
}

/// A trap or host error as the user sees it, with the tail of the guest's output.
pub(crate) fn describe_error(e: &wasmtime::Error, tail: &str) -> String {
    let mut msg = format!("{e:#}");
    if let Some(t) = e.downcast_ref::<wasmtime::Trap>() {
        msg = match t {
            wasmtime::Trap::OutOfFuel => "CPU budget exhausted (out of fuel)".to_string(),
            wasmtime::Trap::StackOverflow => "stack overflow (wasm call stack exhausted)".to_string(),
            // Rust/C guests keep their shadow stack at the bottom of linear
            // memory, so overflowing it shows up as an out-of-bounds access.
            wasmtime::Trap::MemoryOutOfBounds => {
                "out-of-bounds memory access (often a guest shadow-stack overflow)".to_string()
            }
            other => format!("trap: {other}"),
        };
    } else if msg.contains("forcing trap when growing memory") || msg.contains("memory") && msg.contains("limit") {
        msg = format!("memory limit exceeded ({msg})");
    }
    with_output_tail(msg, tail)
}

/// A failure message with the last lines of the guest's output under it.
pub(crate) fn with_output_tail(mut msg: String, tail: &str) -> String {
    if !tail.is_empty() {
        let tail: String =
            tail.lines().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        msg.push_str("\nguest output:\n");
        msg.push_str(&tail);
    }
    msg
}

pub(crate) enum Interrupted {
    Timeout,
    Aborted,
}

/// Run an export call with the wall-clock cap, abandoning it early if the plugin was
/// flagged for too many missed service-call deadlines.
pub(crate) async fn guarded<F: Future>(fut: F, timeout: Duration, shared: &Shared) -> Result<F::Output, Interrupted> {
    tokio::select! {
        r = tokio::time::timeout(timeout, fut) => r.map_err(|_| Interrupted::Timeout),
        () = shared.abort.notified() => Err(Interrupted::Aborted),
    }
}

pub(crate) fn finish<R>(
    r: Result<wasmtime::Result<Result<R, BridgeError>>, Interrupted>,
    store: &Store<PluginState>,
    shared: &Shared,
    started: Instant,
) -> Result<R, CallError> {
    settle(r.map(|r| r.map_err(|e| describe_trap(&e, store))), shared, started)
}

/// Count an export call and turn its result into a [`CallError`]. The inner `Err` is a crash,
/// already described (a trap, or the plugin worker going away).
pub(crate) fn settle<R>(
    r: Result<Result<Result<R, BridgeError>, String>, Interrupted>,
    shared: &Shared,
    started: Instant,
) -> Result<R, CallError> {
    {
        use std::sync::atomic::Ordering::Relaxed;
        let stats = &shared.stats;
        stats.busy_ns.fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
        stats.calls.fetch_add(1, Relaxed);
    }
    match r {
        Err(Interrupted::Timeout) => Err(CallError::Crash("call timed out (wall clock)".into())),
        Err(Interrupted::Aborted) => {
            Err(CallError::Crash("abandoned after repeatedly missing service-call deadlines".into()))
        }
        Ok(Err(m)) => Err(CallError::Crash(m)),
        Ok(Ok(Err(m))) => Err(CallError::Plugin(m)),
        Ok(Ok(Ok(v))) => Ok(v),
    }
}

// ------------------------------------------------------------------ actor

/// Event delivered to `on-event` when a LAN listener or connection has something to read.
pub const LAN_READY_EVENT: &str = "runewatt.lan_ready";
const LAN_READY_POLL_MS: u64 = 50;
const LAN_READY_MAX_PER_TICK: usize = 8;

pub(crate) struct Actor {
    pub engine: Engine,
    pub pre: BoundPre,
    pub shared: Arc<Shared>,
    status: Arc<Mutex<PluginStatus>>,
    /// See [`PluginManager::with_wire_loopback`].
    pub wire_loopback: bool,
    /// Where to run the plugin in the worker process; `None` runs it in-process.
    worker: Option<crate::ipc::WorkerPlan>,
}

pub(crate) type Reply = oneshot::Sender<BridgeResult<Option<Value>>>;

pub(crate) enum Outcome {
    /// The instance died. If it died serving a call, the caller is answered
    /// only after the bridge and status reflect the crash (no stale "Running").
    Crashed(String, Option<Reply>),
    /// `init` returned an error: the plugin's answer, not a crash. Tried again with backoff,
    /// never disabled for it, and not counted in the crash stats.
    InitFailed(String),
    /// The plugin worker went away while this plugin was idle: not its failure. It starts
    /// again (in a new worker, after the worker's backoff) without counting a crash.
    WorkerLost(String),
    Reload,
    Stop(Option<oneshot::Sender<()>>),
}

enum Wait {
    Restart,
    Stop,
}

/// Why an instance never got going: `init` returned an error (`Refused`), or the instance
/// crashed on the way (trapped, ran out of fuel, missed the init deadline, its worker died).
pub(crate) enum StartError {
    Refused(String),
    Crashed(String),
}

impl From<String> for StartError {
    fn from(m: String) -> Self {
        Self::Crashed(m)
    }
}

impl StartError {
    pub(crate) fn from_init(e: CallError) -> Self {
        match e {
            CallError::Plugin(m) => Self::Refused(format!("init failed: {m}")),
            CallError::Crash(m) => Self::Crashed(format!("init crashed: {m}")),
        }
    }

    /// Answer `load()` with the error, and say what the actor does next.
    pub(crate) fn fail(self, ready: &mut Option<oneshot::Sender<Result<(), String>>>) -> Outcome {
        let (Self::Refused(m) | Self::Crashed(m)) = &self;
        if let Some(r) = ready.take() {
            let _ = r.send(Err(m.clone()));
        }
        match self {
            Self::Refused(m) => Outcome::InitFailed(m),
            Self::Crashed(m) => Outcome::Crashed(m, None),
        }
    }
}

impl Actor {
    pub(crate) fn set(&self, s: PluginStatus) {
        tracing::debug!(plugin = %self.shared.id, status = ?s, "plugin status");
        *self.status.lock().unwrap() = s;
    }

    async fn start(&self) -> Result<Live, StartError> {
        // Drop a stale abort request aimed at the previous instance.
        let _ = tokio::time::timeout(Duration::ZERO, self.shared.abort.notified()).await;
        self.shared.consecutive_timeouts.store(0, std::sync::atomic::Ordering::Relaxed);
        let mut inst = match &self.worker {
            Some(plan) => Live::Worker(crate::ipc::RemoteInstance::new(plan, self.shared.clone()).await?),
            None => Live::Local(Instance::new(&self.engine, &self.pre, self.shared.clone(), self.wire_loopback).await?),
        };
        let config = self.shared.config_json.lock().unwrap().clone();
        // The LAN allowlist includes hosts named in config fields, so track reconfigures.
        self.sync_lan_config(&config).await;
        inst.init(&config, self.shared.policy.init_timeout).await.map_err(StartError::from_init)?;
        Ok(inst)
    }

    /// Point the LAN session's config-derived allowlist at the current config.
    pub(crate) async fn sync_lan_config(&self, config: &str) {
        if let Some(lan) = self.shared.lan.clone() {
            let cfg: Value = serde_json::from_str(config).unwrap_or(Value::Null);
            let _ = tokio::task::spawn_blocking(move || {
                let mut session = crate::runtime::lock_lan(&lan);
                session.invalidate_udp6();
                session.cfg.config = cfg;
            })
            .await;
        }
    }

    /// Tell the bridge the plugin is live and answer `load()`.
    pub(crate) async fn announce_running(&self, ready: &mut Option<oneshot::Sender<Result<(), String>>>) {
        let id = &self.shared.id;
        let handler = Arc::new(ActorHandle { shared: self.shared.clone() });
        if let Err(e) = self.shared.bridge.plugin_started(id, handler).await {
            tracing::error!(plugin = %id, "bridge rejected plugin start: {e}");
        }
        self.set(PluginStatus::Running);
        tracing::info!(plugin = %id, "plugin running");
        // Only now is the plugin routable: `load()` must not return earlier.
        if let Some(r) = ready.take() {
            let _ = r.send(Ok(()));
        }
    }

    async fn run(self, mut rx: mpsc::Receiver<Msg>, ready: oneshot::Sender<Result<(), String>>) {
        let id = self.shared.id.clone();
        let bridge = self.shared.bridge.clone();
        let policy = self.shared.policy.clone();
        let mut ready = Some(ready);
        let mut failures: u32 = 0;
        // `init` errors in a row (the plugin's answer, not crashes): they set the backoff.
        let mut refusals: u32 = 0;
        // The last of them. A plugin waiting for setup (a token, a button press) gives the same
        // answer at every try: it's logged when it first comes or changes, not at every retry.
        let mut refused: Option<String> = None;
        loop {
            self.set(PluginStatus::Starting);
            let started = Instant::now();
            let outcome = if let BoundPre::Draft(pre) = &self.pre {
                draft_v0_3::run_instance(&self, pre, &mut rx, &mut ready).await
            } else if let Some(plan) = self.worker.as_ref().filter(|p| p.api.concurrent()) {
                crate::ipc::run_async(&self, plan, &mut rx, &mut ready).await
            } else {
                match self.start().await {
                    Err(e) => e.fail(&mut ready),
                    Ok(mut inst) => {
                        self.announce_running(&mut ready).await;
                        self.serve(&mut inst, &mut rx).await
                    }
                }
            };
            self.shared.invalidate_udp6_owner(true);
            // Sockets, listeners and adverts belong to the instance that opened them; close
            // them before the next instance starts so it can rebind the same ports.
            if let Some(lan) = self.shared.lan.clone() {
                let _ = tokio::task::spawn_blocking(move || crate::runtime::lock_lan(&lan).close_all()).await;
            }
            if !matches!(outcome, Outcome::InitFailed(_)) {
                refusals = 0;
                refused = None;
            }
            match outcome {
                Outcome::InitFailed(err) => {
                    // Waiting for its owner (a token, an account): not a failure, and asking
                    // again soon can't help. Saving its settings starts it again.
                    let setup = waits_for_setup(&err);
                    if refused.as_ref() == Some(&err) {
                        tracing::debug!(plugin = %id, "plugin didn't start again: {err}");
                    } else if setup {
                        tracing::info!(plugin = %id, "plugin waits for setup: {err}");
                        refused = Some(err.clone());
                    } else {
                        tracing::warn!(plugin = %id, "plugin didn't start: {err}; trying again (not a crash), quietly while the answer stays the same");
                        refused = Some(err.clone());
                    }
                    self.shared.stats.mem_bytes.store(0, std::sync::atomic::Ordering::Relaxed);
                    bridge.plugin_stopped(&id, StopReason::Failed(err.clone())).await;
                    refusals += 1;
                    let backoff = if setup {
                        SETUP_RECHECK
                    } else {
                        policy.restart_base.saturating_mul(1u32 << (refusals - 1).min(16)).min(policy.restart_max)
                    };
                    self.set(PluginStatus::Waiting {
                        attempt: refusals,
                        last_error: err,
                        retry_in_ms: backoff.as_millis() as u64,
                    });
                    if let Wait::Stop = self.wait(&mut rx, Some(backoff)).await {
                        return self.set(PluginStatus::Stopped);
                    }
                }
                Outcome::Stop(ack) => {
                    bridge.plugin_stopped(&id, StopReason::Requested).await;
                    self.set(PluginStatus::Stopped);
                    if let Some(ack) = ack {
                        let _ = ack.send(());
                    }
                    return;
                }
                Outcome::Reload => {
                    bridge.plugin_stopped(&id, StopReason::Requested).await;
                    failures = 0;
                }
                Outcome::WorkerLost(why) => {
                    tracing::warn!(plugin = %id, "{why}; starting the plugin again (not counted as its crash)");
                    self.shared.stats.mem_bytes.store(0, std::sync::atomic::Ordering::Relaxed);
                    bridge.plugin_stopped(&id, StopReason::Failed(why)).await;
                }
                Outcome::Crashed(err, reply) => {
                    tracing::warn!(plugin = %id, "plugin failed: {err}");
                    self.shared.stats.crashes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    self.shared.stats.mem_bytes.store(0, std::sync::atomic::Ordering::Relaxed);
                    bridge.plugin_stopped(&id, StopReason::Failed(err.clone())).await;
                    if started.elapsed() > Duration::from_secs(60) {
                        failures = 0;
                    }
                    failures += 1;
                    let answer = |reply: Option<Reply>| {
                        if let Some(r) = reply {
                            let _ = r.send(Err(BridgeError::Unavailable(format!("plugin crashed: {err}"))));
                        }
                    };
                    if failures >= policy.max_consecutive_failures {
                        self.set(PluginStatus::Disabled { error: err.clone() });
                        answer(reply);
                        match self.wait(&mut rx, None).await {
                            Wait::Stop => return self.set(PluginStatus::Stopped),
                            Wait::Restart => failures = 0,
                        }
                    } else {
                        let backoff =
                            policy.restart_base.saturating_mul(1u32 << (failures - 1).min(16)).min(policy.restart_max);
                        self.set(PluginStatus::Restarting {
                            attempt: failures,
                            last_error: err.clone(),
                            retry_in_ms: backoff.as_millis() as u64,
                        });
                        answer(reply);
                        if let Wait::Stop = self.wait(&mut rx, Some(backoff)).await {
                            return self.set(PluginStatus::Stopped);
                        }
                    }
                }
            }
        }
    }

    /// Run one routed service call. Gate L-4: the call's context is published when the actor
    /// *starts* it, not when it is queued, so up to `max_inflight_calls` queued calls can't
    /// overwrite each other's context (wrong user on state writes, missed cycle detection).
    async fn run_service_call(
        &self,
        inst: &mut Live,
        call: ServiceCall,
        t: Duration,
    ) -> Result<Option<String>, CallError> {
        let bridge = self.shared.bridge.clone();
        bridge.call_started(&self.shared.id, call.context.clone());
        let r = inst.on_service_call(call, t).await;
        bridge.call_finished(&self.shared.id);
        r
    }

    /// Handle messages for a live instance until it stops or crashes.
    async fn serve(&self, inst: &mut Live, rx: &mut mpsc::Receiver<Msg>) -> Outcome {
        let t = self.shared.policy.call_timeout;
        let id = &self.shared.id;
        let mut lan_tick = tokio::time::interval(Duration::from_millis(LAN_READY_POLL_MS));
        lan_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // The last on-timer error: a poll that keeps failing the same way is logged once, and
        // again when its error changes or after it succeeds.
        let mut timer_error: Option<String> = None;
        loop {
            let msg = tokio::select! {
                m = rx.recv() => match m {
                    Some(m) => m,
                    None => break,
                },
                why = inst.lost() => return Outcome::WorkerLost(why),
                // Flagged while idle (its late answers already timed out): restart now.
                () = self.shared.abort.notified() => {
                    return Outcome::Crashed("abandoned after repeatedly missing service-call deadlines".into(), None);
                }
                _ = lan_tick.tick(), if self.lan_listening() => {
                    if let Err(m) = self.deliver_lan_ready(inst, t).await {
                        return Outcome::Crashed(m, None);
                    }
                    continue;
                }
            };
            match msg {
                Msg::Event(ev) => match inst.on_event(ev, t).await {
                    Ok(()) => {}
                    Err(CallError::Plugin(m)) => tracing::warn!(plugin = %id, "on-event error: {m}"),
                    Err(CallError::Crash(m)) => return Outcome::Crashed(m, None),
                },
                Msg::Timer(timer) => {
                    if !inst.host().timer_fired(timer) {
                        continue;
                    }
                    match inst.on_timer(timer, t).await {
                        Ok(()) => {
                            if timer_error.take().is_some() {
                                tracing::info!(plugin = %id, "on-timer calls work again");
                            }
                        }
                        Err(CallError::Plugin(m)) if timer_error.as_deref() == Some(m.to_string().as_str()) => {
                            tracing::debug!(plugin = %id, "on-timer error again: {m}");
                        }
                        Err(CallError::Plugin(m)) => {
                            tracing::warn!(plugin = %id, "on-timer error: {m} (logged again only when it changes)");
                            timer_error = Some(m.to_string());
                        }
                        Err(CallError::Crash(m)) => return Outcome::Crashed(m, None),
                    }
                }
                // The caller already gave up (deadline passed): don't run it at all.
                Msg::ServiceCall(_, reply) if reply.is_closed() => continue,
                Msg::ServiceCall(call, reply) => match self.run_service_call(inst, call, t).await {
                    Ok(resp) => {
                        let resp = match resp {
                            None => Ok(None),
                            Some(s) => serde_json::from_str(&s)
                                .map(Some)
                                .map_err(|e| BridgeError::Internal(format!("plugin returned invalid JSON: {e}"))),
                        };
                        let _ = reply.send(resp);
                    }
                    Err(CallError::Plugin(e)) => {
                        let _ = reply.send(Err(e));
                    }
                    Err(CallError::Crash(m)) => return Outcome::Crashed(m, Some(reply)),
                },
                Msg::Stop(ack) => {
                    inst.shutdown(Duration::from_secs(5)).await;
                    // run() tells the bridge, then acks.
                    return Outcome::Stop(Some(ack));
                }
                Msg::Reload(ack) => {
                    inst.shutdown(Duration::from_secs(5)).await;
                    let _ = ack.send(());
                    return Outcome::Reload;
                }
                Msg::Reconfigure(config, ack) => {
                    inst.host().close_http_streams();
                    self.shared.bridge.media_relay_revoke(id, None).await;
                    inst.host().close_websockets();
                    self.sync_lan_config(&config).await;
                    match inst.on_config_changed(&config, t).await {
                        Ok(true) => {
                            tracing::info!(plugin = %id, "applied new config without a restart");
                            let _ = ack.send(());
                        }
                        Ok(false) => {
                            // The acknowledgment means the new config is accepted, not that
                            // init has finished. Publish this before waking readiness waiters.
                            self.set(PluginStatus::Starting);
                            inst.shutdown(Duration::from_secs(5)).await;
                            let _ = ack.send(());
                            return Outcome::Reload;
                        }
                        Err(e) => {
                            self.set(PluginStatus::Starting);
                            let _ = ack.send(());
                            return Outcome::Crashed(e.message(), None);
                        }
                    }
                }
            }
        }
        Outcome::Stop(None)
    }

    /// Whether this plugin has open LAN listeners worth polling. Never blocks the actor:
    /// a session busy with a blocking LAN call is simply skipped this tick.
    fn lan_listening(&self) -> bool {
        self.shared.lan.as_ref().is_some_and(|l| l.try_lock().is_ok_and(|s| s.has_listeners()))
    }

    /// Deliver `runewatt.lan_ready` (up to [`LAN_READY_MAX_PER_TICK`] times) while a listener has
    /// a pending inbound connection or a connection has unread data. Errors are crashes.
    async fn deliver_lan_ready(&self, inst: &mut Live, t: Duration) -> Result<(), String> {
        let Some(lan) = self.shared.lan.as_ref() else { return Ok(()) };
        for _ in 0..LAN_READY_MAX_PER_TICK {
            let ready = match lan.try_lock() {
                Ok(mut s) => s.ready(),
                Err(_) => false,
            };
            if !ready {
                break;
            }
            let ev = Event {
                event_type: LAN_READY_EVENT.into(),
                data: serde_json::json!({}),
                origin: "LOCAL".into(),
                time_fired: crate::testing::now_rfc3339(),
                context: Context { id: format!("lan-{}", self.shared.id), parent_id: None, user_id: None },
            };
            match inst.on_event(ev, t).await {
                Ok(()) => {}
                Err(CallError::Plugin(m)) => {
                    tracing::warn!(plugin = %self.shared.id, "on-event (lan ready) error: {m}");
                }
                Err(CallError::Crash(m)) => return Err(m),
            }
        }
        Ok(())
    }

    /// Wait out a backoff (or forever when disabled) while keeping the mailbox
    /// responsive: service calls get `Unavailable`, events/timers are dropped.
    async fn wait(&self, rx: &mut mpsc::Receiver<Msg>, dur: Option<Duration>) -> Wait {
        let deadline = dur.map(|d| tokio::time::Instant::now() + d);
        loop {
            let sleep = async {
                match deadline {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = sleep => return Wait::Restart,
                msg = rx.recv() => match msg {
                    None => return Wait::Stop,
                    Some(Msg::ServiceCall(_, reply)) => {
                        let _ = reply.send(Err(BridgeError::Unavailable("plugin is restarting".into())));
                    }
                    Some(Msg::Event(_) | Msg::Timer(_)) => {}
                    Some(Msg::Stop(ack)) => {
                        let _ = ack.send(());
                        return Wait::Stop;
                    }
                    // The config is already saved: the restart picks it up.
                    Some(Msg::Reload(ack) | Msg::Reconfigure(_, ack)) => {
                        let _ = ack.send(());
                        return Wait::Restart;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_errors_that_say_not_set_up_wait_for_setup() {
        for yes in [
            "init failed: invalid: not set up yet: sign in to Plex in the plugin's setup",
            "init failed: unavailable: not set up yet: enter the hub's address",
            "init failed: permission denied: not set up yet: allow the account",
            "not set up yet: \"host\" is a required property",
        ] {
            assert!(waits_for_setup(yes), "{yes}");
        }
        for no in [
            "init failed: invalid: Plex at http://192.168.0.150:32400 wants a token",
            "init failed: unavailable: request failed: the hub is not set up yet: try later",
            "init failed: internal: not set up yet: a bug",
            "init failed: invalid: not set up yet",
            "init crashed: not set up yet: wasm trap",
        ] {
            assert!(!waits_for_setup(no), "{no}");
        }
    }

    fn v(s: &str) -> semver::Version {
        s.parse().unwrap()
    }

    #[test]
    fn the_lan_agent_address_comes_from_the_policy() {
        let with = |a: Option<&str>| agent_addr(&HostPolicy { lan_agent: a.map(str::to_string), ..Default::default() });
        assert_eq!(with(None), None);
        assert_eq!(with(Some(" ")), None);
        assert_eq!(
            with(Some("tcp://10.0.0.2:9300")),
            Some(runewatt_lan::AgentAddr::Tcp("10.0.0.2:9300".parse().unwrap()))
        );
        // An address that doesn't parse still keeps plugins off this machine's network.
        assert_eq!(with(Some("tcp://x")), Some(runewatt_lan::AgentAddr::Unix("tcp://x".into())));
    }

    #[test]
    fn version_policy() {
        let stable = supported_api(false);
        let all = supported_api(true);
        for ok in ["0.1.0", "0.1.3", "0.2.0", "0.2.9"] {
            assert!(stable.matches(&v(ok)) && all.matches(&v(ok)), "{ok}");
        }
        for no in ["0.0.9", "0.3.0", "1.0.0", "0.2.0-rc.1"] {
            assert!(!stable.matches(&v(no)) && !all.matches(&v(no)), "{no}");
        }
        // The draft when supported (the default policy), and never through a stable requirement.
        assert!(!stable.matches(&v(EXPERIMENTAL_API)));
        assert!(all.matches(&v(EXPERIMENTAL_API)));
        assert!(!"^0.3".parse::<semver::VersionReq>().unwrap().matches(&v(EXPERIMENTAL_API)));
    }

    #[test]
    fn select_binds_each_contract() {
        assert_eq!(ApiVersion::select(&v("0.1.2"), false).unwrap(), ApiVersion::V0_1);
        assert_eq!(ApiVersion::select(&v("0.2.0"), false).unwrap(), ApiVersion::V0_2);
        assert_eq!(ApiVersion::select(&v(EXPERIMENTAL_API), true).unwrap(), ApiVersion::Draft0_3);
        assert!(matches!(ApiVersion::select(&v(EXPERIMENTAL_API), false), Err(HostError::ExperimentalOff(_))));
        // Another pre-release of 0.3 is not the draft this host implements.
        assert!(matches!(ApiVersion::select(&v("0.3.0-alpha"), true), Err(HostError::UnsupportedApi(_))));
        assert!(matches!(ApiVersion::select(&v("0.3.0"), true), Err(HostError::UnsupportedApi(_))));
    }

    /// The stable engine must refuse component-model async outright (wasmtime enables it by
    /// default), so a plugin can't reach async machinery without declaring and implementing the async contract.
    #[test]
    fn stable_engine_has_no_component_async() {
        // An async-lifted export: `(canon lift ... async)` needs CM async.
        let wat = r#"(component
            (core module $m
                (func (export "f") (result i32) i32.const 0)
                (func (export "cb") (param i32 i32 i32) (result i32) i32.const 0))
            (core instance $i (instantiate $m))
            (type $t (func async))
            (func (export "f") (type $t) (canon lift (core func $i "f") async (callback (core func $i "cb")))))"#;
        let stable = engine_for(crate::policy::EngineKind::Cranelift).unwrap();
        let err = Component::new(&stable, wat).expect_err("stable engine accepted an async component");
        assert!(format!("{err:#}").contains("async"), "{err:#}");
        let experimental = async_engine_for(crate::policy::EngineKind::Cranelift).unwrap();
        Component::new(&experimental, wat).expect("async engine compiles it");
    }
}
