//! Runewatt plugin harness: load one plugin's wasm component in isolation,
//! drive it through its WIT interface, and observe everything it does.
//!
//! This is a second, synchronous host for `runewatt:plugin@0.2.0` +
//! `runewatt:lan@0.1.0`. Capability checks come from `runewatt_plugin_host::Grants`,
//! config validation from the production manager, and every LAN call goes
//! through the production [`runewatt_lan::LanSession`], so the rules a test
//! exercises are the shipped ones. Time is virtual unless `live()` is used.
//!
//! ```ignore
//! let mut h = Harness::new("jvc-projector")
//!     .config(json!({"host": "192.168.1.50"}))
//!     .net(FakeNet::new().tcp("192.168.1.50", 20554, fakes::jvc::Projector::new().factory()))
//!     .build()?;
//! h.init()?;
//! h.call("remote.turn_on", &["remote.jvc_projector"], json!({}))?;
//! ```

pub mod bindings {
    wasmtime::component::bindgen!({
        path: [
            "../../wit/v0.2.0",
            "../../wit/lan/v0.1.0",
            "../../wit/locale/v0.1.0",
            "../../wit/udp/v0.1.0",
            "../../wit/udp/v0.2.0",
            "../../wit/udp/v0.3.0",
            "../../wit/ble/v0.1.0",
            "../../wit/serial/v0.1.0",
            "../../wit/backup/v0.1.0",
            "../../wit/inventory/v0.1.0",
            "../../wit/media-relay/v0.1.0",
            "../../wit/http-stream/v0.1.0",
            "../../wit/websocket/v0.1.0",
            "../../wit/smtp/v0.1.0",
            "../../wit/scan/v0.1.0",
            "wit",
        ],
        world: "runewatt:harness/plugin",
        with: {
            "runewatt:lan/tcp.connection": crate::host::Conn,
            "runewatt:lan/listener.server": crate::host::Listener,
            "runewatt:udp/udp.socket": crate::host::UdpSock,
            "runewatt:udp/discovery.receiver": crate::host::UdpReceiver,
            "runewatt:udp/ipv6.socket": crate::udp_ipv6::UdpSocket,
            "runewatt:ble/ble.peripheral": crate::host::BlePeripheral,
            "runewatt:serial/serial.port": crate::host::SerialPort,
            "runewatt:http-stream/http-stream.response": crate::http_stream::Response,
            "runewatt:websocket/websocket.socket": crate::websocket::Socket,
        },
    });
}

pub mod fakes;
pub mod host;
pub mod hosted;
pub mod http_stream;
pub mod smtp;
pub mod udp_ipv6;
pub mod websocket;
pub use hosted::{Hosted, HostedBuilder};
pub use runewatt_plugin_host::PluginStatus;
pub use runewatt_plugin_host::bridge::LocaleInfo;

pub use host::{BackupTransfer, EntityRecord, HostState, glob};
pub use runewatt_lan;
pub use runewatt_lan::runewatt_ble::fake::{FakeBle, FakePeripheral};
pub use runewatt_lan::runewatt_ble::{Advertisement, full_uuid};
pub use runewatt_lan::runewatt_serial::Settings as SerialSettings;
pub use runewatt_lan::runewatt_serial::fake::{FakeSerial, FakeSerialPort};
pub use runewatt_lan::{
    Bridged, ClientEnd, ConnInfo, FakeHttp, FakeNet, FakeTcpSession, FakeUdp, Inbound, LanError, LiveNet, MdnsService,
    Network, Req, Resp, ScanMatch, SsdpResponse, Trust,
};
pub use runewatt_pkg::Manifest;
pub use serde_json::{Value, json};

use anyhow::{Context as _, Result, anyhow, bail};
use bindings::Plugin;
use bindings::runewatt::plugin::types as t;
use runewatt_lan::{LanConfig, LanSession};
use runewatt_plugin_host::{Grants, HostPolicy};
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Config, Engine, Store};

/// The plugin contract the harness hosts.
pub const HARNESS_API: &str = "0.2.0";

/// True if the manifest targets the contract the harness hosts.
pub fn harness_api(m: &Manifest) -> bool {
    m.api.to_string() == HARNESS_API
}

/// Per-call instruction budget (the production default).
pub const FUEL_PER_CALL: u64 = 4_000_000_000;
/// Event delivered when a listener or inbound connection has something waiting.
pub const LAN_READY_EVENT: &str = runewatt_plugin_host::LAN_READY_EVENT;

/// The repository root (two levels above this crate).
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf()
}

/// `plugins/<name>/pkg`: the manifest and the packaged wasm.
pub fn plugin_dir(name: &str) -> PathBuf {
    repo_root().join("plugins").join(name).join("pkg")
}

/// The freshest wasm for a plugin: the cargo output if it exists, else the packaged copy.
/// The translation files the manifest names, checked as strictly as `rwp pack` checks them,
/// so a broken translation fails the plugin's tests (docs/localization.md).
pub fn load_translations(name: &str, m: &Manifest) -> Result<runewatt_pkg::i18n::Catalog> {
    let mut files = BTreeMap::new();
    for path in m.translations.values() {
        let p = plugin_dir(name).join(path);
        files.insert(path.clone(), std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?);
    }
    runewatt_pkg::i18n::check_package(m, &files, true).map_err(|e| anyhow!("translations: {e}"))?;
    let parsed = m
        .translations
        .iter()
        .filter_map(|(lang, path)| Some((lang.clone(), serde_json::from_slice(files.get(path)?).ok()?)))
        .collect();
    Ok(runewatt_pkg::i18n::Catalog::from_files(parsed))
}

/// Parse `plugins/<name>/pkg/runewatt-plugin.json` with the production manifest parser.
pub fn load_manifest(name: &str) -> Result<Manifest> {
    let path = plugin_dir(name).join("runewatt-plugin.json");
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    Manifest::from_slice(&bytes).map_err(|e| anyhow!("{}: {e}", path.display()))
}

pub fn wasm_path(name: &str) -> PathBuf {
    let built = built_wasm(name);
    if built.exists() { built } else { plugin_dir(name).join("plugin.wasm") }
}

/// Where `cargo build` in `plugins/` puts a plugin's wasm.
fn built_wasm(name: &str) -> PathBuf {
    repo_root().join("plugins/target/wasm32-wasip2/release").join(format!("{}.wasm", name.replace('-', "_")))
}

/// Newest modification time under `path` (a file or a directory tree).
fn newest(path: &Path) -> Option<std::time::SystemTime> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_dir() {
        return meta.modified().ok();
    }
    std::fs::read_dir(path).ok()?.filter_map(std::result::Result::ok).filter_map(|e| newest(&e.path())).max()
}

/// True if the built wasm is newer than everything it's built from (the plugin's crate, the
/// SDK, the WIT files and the lockfile), so building again would change nothing.
fn is_fresh(name: &str) -> bool {
    let Ok(built) = std::fs::metadata(built_wasm(name)).and_then(|m| m.modified()) else { return false };
    let root = repo_root();
    let crate_dir = root.join("plugins").join(name);
    let mut sources = vec![
        crate_dir.join("src"),
        crate_dir.join("Cargo.toml"),
        root.join("sdk/src"),
        root.join("sdk/Cargo.toml"),
        root.join("wit"),
        root.join("plugins/Cargo.lock"),
    ];
    if matches!(name, "telegram" | "discord" | "slack" | "matrix") {
        sources.extend([
            root.join("plugins/notification-common/src"),
            root.join("plugins/notification-common/Cargo.toml"),
        ]);
    }
    if matches!(name, "calendars" | "caldav-todo") {
        sources.extend([root.join("plugins/caldav-common/src"), root.join("plugins/caldav-common/Cargo.toml")]);
    }
    if name == "xtool" {
        sources.extend([root.join("plugins/xtool-protocol/src"), root.join("plugins/xtool-protocol/Cargo.toml")]);
    }
    if matches!(name, "modbus" | "solaredge") {
        sources.extend([root.join("plugins/modbus-protocol/src"), root.join("plugins/modbus-protocol/Cargo.toml")]);
    }
    sources.iter().filter_map(|p| newest(p)).all(|t| t <= built)
}

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut c = Config::new();
        c.wasm_component_model(true);
        c.consume_fuel(true);
        c.max_wasm_stack(512 * 1024);
        Engine::new(&c).expect("engine")
    })
}

/// Build the plugin crate (once per process, and only if its sources changed since the last
/// build), so `cargo test` always runs against fresh wasm.
fn ensure_built(name: &str) -> Result<()> {
    static BUILT: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    let mut built = BUILT.get_or_init(Default::default).lock().unwrap();
    if built.iter().any(|b| b == name) {
        return Ok(());
    }
    if is_fresh(name) {
        built.push(name.to_string());
        return Ok(());
    }
    let out = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "--release", "-q", "--target", "wasm32-wasip2", "-p", name])
        .current_dir(repo_root().join("plugins"))
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .context("running cargo build for the plugin")?;
    if !out.status.success() {
        bail!("plugin build of {name} failed:\n{}", String::from_utf8_lossy(&out.stderr));
    }
    built.push(name.to_string());
    Ok(())
}

fn component(path: &Path) -> Result<Component> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (std::time::SystemTime, Component)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let mtime = std::fs::metadata(path)
        .with_context(|| format!("{} not found; run plugins/build.sh", path.display()))?
        .modified()?;
    if let Some((m, c)) = cache.lock().unwrap().get(path)
        && *m == mtime
    {
        return Ok(c.clone());
    }
    let c = Component::from_file(engine(), path).map_err(|e| anyhow!("{e:?}"))?;
    cache.lock().unwrap().insert(path.to_path_buf(), (mtime, c.clone()));
    Ok(c)
}

/// Network settings for running plugins against real devices (`runewatt-harness run`). Saved in
/// `.runewatt-harness/settings.json` (`runewatt-harness settings`); flags to `run` add to them.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct HarnessSettings {
    /// Your router's addresses, in addition to the detected ones.
    pub gateways: Vec<IpAddr>,
    /// This machine's addresses, in addition to the detected ones (never reachable).
    pub self_ips: Vec<IpAddr>,
    /// Host names or addresses to treat as LAN although they aren't private.
    pub extra_lan: Vec<String>,
    /// First port plugin listeners get (default 21070).
    pub listen_base: Option<u16>,
    /// Address plugins announce over mDNS instead of this machine's own.
    pub advertise_ip: Option<IpAddr>,
    /// Let plugins reach this machine, to test against stand-in devices running on it.
    /// The real host never allows this.
    pub allow_self: bool,
}

impl HarnessSettings {
    pub fn path() -> PathBuf {
        repo_root().join(".runewatt-harness/settings.json")
    }
    /// The saved settings (defaults if there are none).
    pub fn load() -> Result<Self> {
        match std::fs::read_to_string(Self::path()) {
            Ok(text) => serde_json::from_str(&text).with_context(|| format!("reading {}", Self::path().display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save(&self) -> Result<()> {
        let p = Self::path();
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(&p, serde_json::to_string_pretty(self)? + "\n")
            .with_context(|| format!("writing {}", p.display()))
    }
}

pub struct Builder {
    name: String,
    config: Value,
    net: Option<Box<dyn Network>>,
    ble: Option<FakeBle>,
    serial: Option<FakeSerial>,
    revoked: Vec<String>,
    live: bool,
    echo: bool,
    gateways: Vec<IpAddr>,
    self_ips: Vec<IpAddr>,
    extra_lan: Vec<String>,
    listen_base: Option<u16>,
    advertise_ip: Option<IpAddr>,
    allow_self: bool,
    locale: LocaleInfo,
}

impl Builder {
    /// Run as if the server's language were `lang` (default "en"): entity names and
    /// `runewatt:locale` answers follow it.
    pub fn language(mut self, lang: &str) -> Self {
        self.locale.language = lang.to_string();
        self
    }
    /// Every `runewatt:locale` setting at once.
    pub fn locale(mut self, l: LocaleInfo) -> Self {
        self.locale = l;
        self
    }
    pub fn config(mut self, c: Value) -> Self {
        self.config = c;
        self
    }
    pub fn net(mut self, n: impl Network + 'static) -> Self {
        self.net = Some(Box::new(n));
        self
    }
    /// Simulated Bluetooth devices for a `runewatt:ble` plugin (none by default).
    pub fn ble(mut self, air: &FakeBle) -> Self {
        self.ble = Some(air.clone());
        self
    }
    /// Simulated serial ports for a `runewatt:serial` plugin (none by default).
    pub fn serial(mut self, ports: &FakeSerial) -> Self {
        self.serial = Some(ports.clone());
        self
    }
    /// Withhold a capability the manifest requests (test degradation paths).
    pub fn revoke(mut self, cap: &str) -> Self {
        self.revoked.push(cap.to_string());
        self
    }
    /// Real network + real clock (CLI against actual devices).
    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }
    pub fn echo_logs(mut self) -> Self {
        self.echo = true;
        self
    }
    /// Declare the LAN's default gateway (router) for the gateway rule.
    pub fn gateway(mut self, ip: &str) -> Self {
        self.gateways.push(ip.parse().expect("ip"));
        self
    }
    /// Declare an address of the machine running Runewatt (never reachable).
    pub fn self_ip(mut self, ip: &str) -> Self {
        self.self_ips.push(ip.parse().expect("ip"));
        self
    }
    /// Treat a host name or address as LAN although it isn't private (the server's
    /// "Extra LAN hosts" setting).
    pub fn extra_lan(mut self, host: &str) -> Self {
        self.extra_lan.push(host.to_string());
        self
    }
    /// First port plugin listeners get.
    pub fn listen_base(mut self, port: u16) -> Self {
        self.listen_base = Some(port);
        self
    }
    /// Address announced over mDNS in live mode (the server's "Announce address" setting).
    pub fn advertise_ip(mut self, ip: &str) -> Self {
        self.advertise_ip = Some(ip.parse().expect("ip"));
        self
    }
    /// Live mode only: let the plugin reach this machine, to test against stand-in devices
    /// running on it. The real host never allows this.
    pub fn allow_self(mut self) -> Self {
        self.allow_self = true;
        self
    }
    /// Apply [`HarnessSettings`] (lists add up; single values replace what's set).
    pub fn settings(mut self, s: &HarnessSettings) -> Self {
        self.gateways.extend(&s.gateways);
        self.self_ips.extend(&s.self_ips);
        self.extra_lan.extend(s.extra_lan.iter().cloned());
        self.listen_base = s.listen_base.or(self.listen_base);
        self.advertise_ip = s.advertise_ip.or(self.advertise_ip);
        self.allow_self |= s.allow_self;
        self
    }

    pub fn build(mut self) -> Result<Harness> {
        let manifest = load_manifest(&self.name)?;
        if !harness_api(&manifest) {
            bail!(
                "{} targets runewatt:plugin@{}; the harness hosts only {HARNESS_API} (use runewatt_harness::Hosted for the others)",
                self.name,
                manifest.api
            );
        }
        runewatt_plugin_host::manager::validate_config(manifest.config_schema.as_ref(), &self.config)
            .map_err(|e| anyhow!("config rejected: {e}"))?;
        ensure_built(&self.name)?;
        let comp = component(&wasm_path(&self.name))?;

        let lan_ext = manifest.has_extension(runewatt_lan::EXTENSION);
        let imports: Vec<String> = comp.component_type().imports(engine()).map(|(n, _)| n.to_string()).collect();
        for i in &imports {
            if i.starts_with("wasi:sockets/") || i.starts_with("wasi:http/") {
                bail!("component imports {i}; Runewatt never links raw sockets or wasi:http");
            }
            if i.starts_with(runewatt_pkg::lan::WIT_PACKAGE) && !lan_ext {
                bail!("component imports {i} but the manifest does not declare extension {}", runewatt_lan::EXTENSION);
            }
            if i.starts_with(runewatt_pkg::lan::UDP_WIT_PACKAGE) && !manifest.has_extension(runewatt_lan::UDP_EXTENSION)
            {
                bail!(
                    "component imports {i} but the manifest does not declare extension {}",
                    runewatt_lan::UDP_EXTENSION
                );
            }
            if i.starts_with(runewatt_pkg::lan::UDP_DISCOVERY_WIT_INTERFACE)
                && !manifest.has_extension(runewatt_pkg::lan::UDP_DISCOVERY_EXTENSION)
            {
                bail!(
                    "component imports {i} but the manifest does not declare extension {}",
                    runewatt_pkg::lan::UDP_DISCOVERY_EXTENSION
                );
            }
            if i == runewatt_pkg::lan::UDP_IPV6_WIT_INTERFACE
                && !manifest.has_extension(runewatt_pkg::lan::UDP_IPV6_EXTENSION)
            {
                bail!(
                    "component imports {i} but the manifest does not declare extension {}",
                    runewatt_pkg::lan::UDP_IPV6_EXTENSION
                );
            }
            if i.starts_with(runewatt_pkg::ble::WIT_PACKAGE) && !manifest.has_extension(runewatt_lan::BLE_EXTENSION) {
                bail!(
                    "component imports {i} but the manifest does not declare extension {}",
                    runewatt_lan::BLE_EXTENSION
                );
            }
            if i.starts_with(runewatt_pkg::serial::WIT_PACKAGE)
                && !manifest.has_extension(runewatt_lan::SERIAL_EXTENSION)
            {
                bail!(
                    "component imports {i} but the manifest does not declare extension {}",
                    runewatt_lan::SERIAL_EXTENSION
                );
            }
            if i.starts_with("runewatt:inventory") && !manifest.has_extension("runewatt:inventory@0.1.0") {
                bail!("component imports {i} but the manifest does not declare extension runewatt:inventory@0.1.0");
            }
            if i.starts_with("runewatt:media-relay") && !manifest.has_extension("runewatt:media-relay@0.1.0") {
                bail!("component imports {i} but does not declare runewatt:media-relay@0.1.0");
            }
            if i.starts_with("runewatt:http-stream") && !manifest.has_extension("runewatt:http-stream@0.1.0") {
                bail!("component imports {i} but does not declare runewatt:http-stream@0.1.0");
            }
            if i.starts_with("runewatt:websocket") && !manifest.has_extension("runewatt:websocket@0.1.0") {
                bail!("component imports {i} but does not declare runewatt:websocket@0.1.0");
            }
            if i.starts_with("runewatt:smtp") && !manifest.has_extension("runewatt:smtp@0.1.0") {
                bail!("component imports {i} but does not declare runewatt:smtp@0.1.0");
            }
            if i.starts_with(runewatt_pkg::lan::SCAN_WIT_PACKAGE)
                && !manifest.has_extension(runewatt_pkg::lan::SCAN_EXTENSION)
            {
                bail!(
                    "component imports {i} but the manifest does not declare extension {}",
                    runewatt_pkg::lan::SCAN_EXTENSION
                );
            }
            if i.starts_with(runewatt_pkg::i18n::WIT_PACKAGE) && !manifest.has_extension(runewatt_pkg::i18n::EXTENSION)
            {
                bail!(
                    "component imports {i} but the manifest does not declare extension {}",
                    runewatt_pkg::i18n::EXTENSION
                );
            }
        }

        let mut linker: Linker<HostState> = Linker::new(engine());
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker).map_err(|e| anyhow!("{e:?}"))?;
        Plugin::add_to_linker::<HostState, HasSelf<HostState>>(&mut linker, |s| s).map_err(|e| anyhow!("{e:?}"))?;

        let approved: Vec<String> =
            manifest.capabilities.iter().map(|c| c.capability.clone()).filter(|c| !self.revoked.contains(c)).collect();
        let policy = HostPolicy::default();
        let grants = Grants::from_manifest(&manifest, &approved, &policy);

        if self.live {
            self.self_ips.extend(runewatt_lan::sysnet::self_ips());
            self.gateways.extend(runewatt_lan::sysnet::gateways());
            // Harness-only: test against stand-in devices running on this same machine.
            if self.allow_self {
                eprintln!(
                    "[harness] WARNING: allow_self is on; this machine's own addresses are reachable (the real host never allows this)"
                );
                self.self_ips.clear();
            }
        }
        // As the host does: `{config.<key>}` grants see the schema defaults.
        let lan_config = runewatt_pkg::config_schema::with_defaults(manifest.config_schema.as_ref(), &self.config);
        let mut cfg = LanConfig::new(manifest.id.clone(), grants.lan(), lan_config);
        cfg.ble = grants.ble();
        cfg.serial = grants.serial();
        cfg.self_ips = self.self_ips;
        cfg.gateways = self.gateways;
        cfg.record_io = true;
        cfg.extra_lan = self.extra_lan;
        if let Some(base) = self.listen_base {
            cfg.listen_port_base = base;
        }
        let net: Box<dyn Network> = match (self.net, self.live) {
            (Some(n), _) => n,
            (None, true) => Box::new(LiveNet { advertise_ip: self.advertise_ip }),
            (None, false) => Box::new(FakeNet::new()),
        };
        let mut lan = LanSession::new(cfg, net);
        lan.radio = match (self.ble, self.live) {
            (Some(air), _) => air.radio(),
            (None, true) if cfg!(target_os = "linux") => runewatt_lan::runewatt_ble::bluez::radio(),
            (None, true) => runewatt_lan::runewatt_ble::NoRadio::boxed("Bluetooth needs a Linux host with BlueZ"),
            (None, false) => FakeBle::new().radio(),
        };
        lan.serial = match (self.serial, self.live) {
            (Some(ports), _) => ports.serial(),
            (None, true) => runewatt_lan::runewatt_serial::system::serial(),
            (None, false) => FakeSerial::new().serial(),
        };

        let catalog = load_translations(&self.name, &manifest)?;
        let mut state = HostState::new(manifest, grants, self.config, lan, self.revoked);
        state.catalog = catalog;
        state.locale = self.locale;
        state.policy = policy;
        state.real_clock = self.live;
        state.echo_logs = self.echo;
        let mut h = Harness {
            name: self.name,
            store: Store::new(engine(), state),
            linker,
            component: comp,
            plugin: None,
            imports,
            crashed: None,
            init_failed: false,
            timer_errors: vec![],
            backup_seq: 0,
        };
        h.instantiate()?;
        Ok(h)
    }
}

pub struct Harness {
    pub name: String,
    store: Store<HostState>,
    linker: Linker<HostState>,
    component: Component,
    plugin: Option<Plugin>,
    imports: Vec<String>,
    /// Set when a call trapped (panic, fuel, OOM). Use `restart()`.
    pub crashed: Option<String>,
    /// The last `init` answered an error: the server holds no running instance then, so a
    /// config change starts a fresh one instead of offering it to `on-config-changed`.
    init_failed: bool,
    /// Errors returned by on-timer handlers during `advance`.
    pub timer_errors: Vec<String>,
    backup_seq: u64,
}

/// A step's `part_size`, which the server keeps to 64 KiB..=1 MiB.
fn backup_part_size(r: &Value) -> Result<u64, String> {
    let max = runewatt_plugin_host::bridge::BACKUP_PART_MAX as u64;
    match r.get("part_size").and_then(Value::as_u64) {
        Some(n) if (64 << 10..=max).contains(&n) => Ok(n),
        _ => Err(format!("part_size must be 64 KiB to 1 MiB, got {:?}", r.get("part_size"))),
    }
}

/// The plugin's state between steps: at most 4 KiB of JSON.
fn backup_state(r: &Value, key: &str) -> Result<Value, String> {
    let v = r.get(key).cloned().unwrap_or(Value::Null);
    if v.to_string().len() > 4096 {
        return Err(format!("{key} state is over 4 KiB"));
    }
    Ok(v)
}

fn ctx(id: String) -> t::Context {
    t::Context { id, parent_id: None, user_id: None }
}

/// A plugin's typed error as text, in the production bridge's wording.
pub fn describe(e: &t::Error) -> String {
    use t::Error as E;
    match e {
        E::Denied(m) => format!("permission denied: {m}"),
        E::NotFound(m) => format!("not found: {m}"),
        E::Invalid(m) => format!("invalid: {m}"),
        E::Conflict(m) => format!("conflict: {m}"),
        E::LimitExceeded(m) => format!("limit exceeded: {m}"),
        E::Unavailable(m) => format!("unavailable: {m}"),
        E::Timeout(m) => format!("timed out: {m}"),
        E::Unsupported(m) => format!("unsupported: {m}"),
        E::Internal(m) => m.clone(),
    }
}

impl Harness {
    #[allow(clippy::new_ret_no_self, reason = "starts a builder")]
    pub fn new(name: &str) -> Builder {
        Builder {
            name: name.to_string(),
            config: json!({}),
            net: None,
            ble: None,
            serial: None,
            revoked: vec![],
            live: false,
            echo: false,
            gateways: vec![],
            self_ips: vec![],
            extra_lan: vec![],
            listen_base: None,
            advertise_ip: None,
            allow_self: false,
            locale: LocaleInfo::default(),
        }
    }

    fn instantiate(&mut self) -> Result<()> {
        self.store.limiter(|s| &mut s.limits);
        self.store.set_fuel(FUEL_PER_CALL).map_err(|e| anyhow!("{e:?}"))?;
        self.plugin = Some(
            Plugin::instantiate(&mut self.store, &self.component, &self.linker)
                .map_err(|e| anyhow!("instantiate: {e:?}"))?,
        );
        Ok(())
    }

    fn guard<R>(
        &mut self,
        f: impl FnOnce(&Plugin, &mut Store<HostState>) -> wasmtime::Result<Result<R, t::Error>>,
    ) -> Result<R, String> {
        self.guard_typed(f).map_err(|e| match e {
            Ok(e) => describe(&e),
            Err(trap) => trap,
        })
    }

    /// Like `guard`, but keeps the plugin's typed error (Ok) apart from a trap or an
    /// earlier crash (Err).
    fn guard_typed<R>(
        &mut self,
        f: impl FnOnce(&Plugin, &mut Store<HostState>) -> wasmtime::Result<Result<R, t::Error>>,
    ) -> Result<R, Result<t::Error, String>> {
        if let Some(c) = &self.crashed {
            return Err(Err(format!("plugin crashed earlier: {c}")));
        }
        self.store.set_fuel(FUEL_PER_CALL).map_err(|e| Err(e.to_string()))?;
        let plugin = self.plugin.as_ref().expect("instantiated");
        let r = f(plugin, &mut self.store);
        self.store.data_mut().drain_lan_logs();
        match r {
            Ok(r) => r.map_err(Ok),
            Err(trap) => {
                let msg = format!("trap: {trap:?}");
                self.crashed = Some(msg.clone());
                let st = self.store.data_mut();
                st.lan.close_all();
                for e in st.entities.values_mut() {
                    e.state = "unavailable".into();
                }
                Err(Err(msg))
            }
        }
    }

    /// lifecycle.init with the builder's config.
    pub fn init(&mut self) -> Result<(), String> {
        let cfg = self.store.data().config.to_string();
        let r = self.guard(|p, s| p.runewatt_plugin_lifecycle().call_init(s, &cfg));
        self.init_failed = r.is_err();
        r
    }

    pub fn shutdown(&mut self) {
        let _ = self.guard(|p, s| p.runewatt_plugin_lifecycle().call_shutdown(s).map(Ok));
        self.store.data_mut().lan.close_all();
        self.store.data_mut().websockets.close_all();
    }

    /// Discard the instance and start a fresh one. Storage, registered entities and
    /// host-held LAN state (pins, keys, listener ports, audit) survive, as on the real
    /// host; open sockets do not. Owned entities keep their IDs but become unavailable
    /// until the new instance refreshes them, matching `CoreBridge::plugin_stopped`.
    pub fn restart(&mut self) -> Result<(), String> {
        let st = self.store.data_mut();
        let placeholder = LanSession::new(st.lan.cfg.clone(), Box::new(FakeNet::new()));
        let mut lan = std::mem::replace(&mut st.lan, placeholder);
        lan.close_all();
        let mut fresh =
            HostState::new(st.manifest.clone(), st.grants.clone(), st.config.clone(), lan, st.revoked.clone());
        fresh.policy = st.policy.clone();
        fresh.http_streams = std::mem::take(&mut st.http_streams);
        fresh.http_streams.generation = fresh.http_streams.generation.wrapping_add(1);
        fresh.websockets = std::mem::take(&mut st.websockets);
        fresh.websockets.close_all();
        fresh.smtp = std::mem::take(&mut st.smtp);
        fresh.scan_matches = std::mem::take(&mut st.scan_matches);
        fresh.catalog = st.catalog.clone();
        fresh.locale = st.locale.clone();
        fresh.storage = std::mem::take(&mut st.storage);
        fresh.entities = std::mem::take(&mut st.entities);
        let now = st.now();
        for entity in fresh.entities.values_mut() {
            if entity.state != "unavailable" {
                entity.last_changed_ms = now;
            }
            entity.state = "unavailable".into();
            entity.attributes = json!({});
            entity.last_updated_ms = now;
        }
        fresh.foreign = std::mem::take(&mut st.foreign);
        fresh.real_clock = st.real_clock;
        fresh.echo_logs = st.echo_logs;
        fresh.clock_ms = st.clock_ms;
        self.store = Store::new(engine(), fresh);
        self.crashed = None;
        self.instantiate().map_err(|e| e.to_string())?;
        self.init()
    }

    /// Change the config the way the server does: validate it, offer it to
    /// `handlers.on-config-changed`, and restart with it if the plugin answers
    /// `unsupported`. Returns true if the plugin applied it live.
    pub fn reconfigure(&mut self, config: Value) -> Result<bool, String> {
        let st = self.store.data();
        runewatt_plugin_host::manager::validate_config(st.manifest.config_schema.as_ref(), &config)
            .map_err(|e| format!("config rejected: {e}"))?;
        // As the server does: hosts and MACs named in config fields follow it, schema defaults included.
        let lan_config = runewatt_pkg::config_schema::with_defaults(st.manifest.config_schema.as_ref(), &config);
        self.store.data_mut().config = config.clone();
        self.store.data_mut().http_streams.generation += 1;
        // As the server does: a config change closes every WebSocket, applied live or not.
        self.store.data_mut().websockets.close_all();
        self.store.data_mut().lan.cfg.config = lan_config;
        if self.init_failed {
            return self.restart().map(|()| false);
        }
        let text = config.to_string();
        match self.guard_typed(|p, s| p.runewatt_plugin_handlers().call_on_config_changed(s, &text)) {
            Ok(()) => Ok(true),
            Err(Ok(t::Error::Unsupported(_))) => self.restart().map(|()| false),
            Err(Ok(e)) => Err(describe(&e)),
            Err(Err(trap)) => Err(trap),
        }
    }

    /// Route a service call the way the host would. `service` is "domain.service".
    pub fn call(&mut self, service: &str, targets: &[&str], data: Value) -> Result<Option<Value>, String> {
        let (domain, svc) = service.split_once('.').ok_or("service must be domain.service")?;
        let st = self.store.data();
        let owned: Vec<String> =
            targets.iter().filter(|t| st.entities.contains_key(**t)).map(ToString::to_string).collect();
        if st.grants.owns_domain(domain) {
            if !st.services.iter().any(|s| s.domain == domain && s.service == svc) {
                return Err(format!("service {service} is not registered"));
            }
        } else if owned.is_empty() {
            return Err(format!(
                "no targets owned by this plugin among {targets:?} (known: {:?})",
                st.entities.keys().collect::<Vec<_>>()
            ));
        }
        let call = t::ServiceCall {
            domain: domain.into(),
            service: svc.into(),
            data: data.to_string(),
            target_entity_ids: owned,
            return_response: true,
            context: ctx(format!("ctx-{}", st.now())),
        };
        let r = self.guard(|p, s| p.runewatt_plugin_handlers().call_on_service_call(s, &call))?;
        Ok(r.map(|j| serde_json::from_str(&j).unwrap_or(Value::Null)))
    }

    /// One `runewatt_backup` step, as the server sends it (`wit/backup/v0.1.0`). `transfer`
    /// is good for this step only.
    fn backup_step(
        &mut self,
        service: &str,
        data: Value,
        transfer: Option<BackupTransfer>,
    ) -> Result<(Value, Option<BackupTransfer>), String> {
        if !self.store.data().grants.capabilities.contains(&runewatt_pkg::Capability::BackupsStore) {
            return Err("the plugin has no backups:store grant".into());
        }
        let call = t::ServiceCall {
            domain: runewatt_pkg::capability::BACKUP_DOMAIN.into(),
            service: service.into(),
            data: data.to_string(),
            target_entity_ids: vec![],
            return_response: true,
            context: ctx(format!("ctx-{}", self.store.data().now())),
        };
        self.store.data_mut().backup = transfer;
        let r = self.guard(|p, s| p.runewatt_plugin_handlers().call_on_service_call(s, &call));
        let left = self.store.data_mut().backup.take();
        let r = r?.map(|j| serde_json::from_str(&j).unwrap_or(Value::Null)).unwrap_or_else(|| json!({}));
        if !r.is_object() {
            return Err(format!("backup step {service} answered {r}, not an object"));
        }
        Ok((r, left))
    }

    /// Put `bytes` as the backup `name` the way the server does: `put_start`, a `put_part`
    /// per part, `put_finish`.
    pub fn backup_put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let size = bytes.len() as u64;
        let (start, _) = self.backup_step("put_start", json!({"name": name, "size": size}), None)?;
        let part = backup_part_size(&start)?;
        let mut upload = backup_state(&start, "upload")?;
        let mut offset = 0;
        let mut data = bytes.to_vec();
        while offset < size {
            let len = part.min(size - offset);
            let transfer = self.backup_transfer_for(true, std::mem::take(&mut data), size);
            let id = transfer.id.clone();
            let (r, back) = self.backup_step(
                "put_part",
                json!({"name": name, "size": size, "transfer": id, "offset": offset, "len": len, "upload": upload}),
                Some(transfer),
            )?;
            data = back.map(|t| t.data).unwrap_or_default();
            upload = backup_state(&r, "upload")?;
            offset += len;
        }
        self.backup_step("put_finish", json!({"name": name, "size": size, "upload": upload}), None)?;
        Ok(())
    }

    /// Bring back the backup `name` the way the server does: `get_start`, then a `get_part`
    /// per part, each of which must hand over exactly the part asked for.
    pub fn backup_get(&mut self, name: &str) -> Result<Vec<u8>, String> {
        let (start, _) = self.backup_step("get_start", json!({"name": name}), None)?;
        let size = start.get("size").and_then(Value::as_u64).ok_or("get_start answered no size")?;
        let part = backup_part_size(&start)?;
        let mut download = backup_state(&start, "download")?;
        let mut got = Vec::new();
        while (got.len() as u64) < size {
            let offset = got.len() as u64;
            let len = part.min(size - offset);
            let transfer = self.backup_transfer_for(false, std::mem::take(&mut got), size);
            let id = transfer.id.clone();
            let (r, back) = self.backup_step(
                "get_part",
                json!({"name": name, "size": size, "transfer": id, "offset": offset, "len": len, "download": download}),
                Some(transfer),
            )?;
            got = back.map(|t| t.data).unwrap_or_default();
            if got.len() as u64 != offset + len {
                return Err(format!("get_part handed over {} bytes of the {len} asked for", got.len() as u64 - offset));
            }
            download = backup_state(&r, "download")?;
        }
        Ok(got)
    }

    /// The backup files the plugin lists.
    pub fn backup_list(&mut self) -> Result<Vec<String>, String> {
        let (r, _) = self.backup_step("list", json!({}), None)?;
        serde_json::from_value(r.get("names").cloned().unwrap_or(Value::Null))
            .map_err(|_| format!("list answered {r}, not {{\"names\": [...]}}"))
    }

    /// Delete the backup `name`.
    pub fn backup_delete(&mut self, name: &str) -> Result<(), String> {
        self.backup_step("delete", json!({"name": name}), None).map(drop)
    }

    fn backup_transfer_for(&mut self, put: bool, data: Vec<u8>, size: u64) -> BackupTransfer {
        self.backup_seq += 1;
        BackupTransfer { id: format!("transfer-{}", self.backup_seq), put, data, size }
    }

    fn deliver(&mut self, event_type: &str, data: Value, ctx_id: &str) -> Result<(), String> {
        let ev = t::Event {
            event_type: event_type.into(),
            data: data.to_string(),
            origin: t::EventOrigin::Local,
            time_fired: host::rfc3339(self.store.data().now()),
            context: ctx(ctx_id.into()),
        };
        self.guard(|p, s| p.runewatt_plugin_handlers().call_on_event(s, &ev))
    }

    /// Deliver an event to the plugin if one of its subscriptions matches (type and
    /// entity filter).
    pub fn event(&mut self, event_type: &str, data: Value) -> Result<bool, String> {
        if !self.store.data().subscribed(event_type, &data) {
            return Ok(false);
        }
        self.deliver(event_type, data, "ctx-event")?;
        Ok(true)
    }

    /// Advance the virtual clock, firing due timers in order.
    pub fn advance(&mut self, d: Duration) -> Result<(), String> {
        let target = self.store.data().clock_ms + d.as_millis() as u64;
        for _ in 0..10_000 {
            let next = self
                .store
                .data()
                .timers
                .iter()
                .filter(|(_, t)| t.due_ms <= target)
                .min_by_key(|(_, t)| (t.due_ms, t.seq))
                .map(|(key, t)| (key.clone(), t.clone()));
            self.poll_network()?;
            let Some((key, timer)) = next else { break };
            {
                let st = self.store.data_mut();
                st.clock_ms = st.clock_ms.max(timer.due_ms);
                match timer.period_ms {
                    Some(p) => st.timers.get_mut(&key).unwrap().due_ms += p,
                    None => {
                        st.timers.remove(&key);
                    }
                }
            }
            if let Err(e) = self.fire_timer(&key) {
                if self.crashed.is_some() {
                    return Err(e);
                }
                self.timer_errors.push(e);
            }
        }
        self.store.data_mut().clock_ms = target;
        Ok(())
    }

    /// Deliver `runewatt.lan_ready` if a listener or inbound connection has
    /// something waiting (what the real host does from its event loop).
    pub fn poll_network(&mut self) -> Result<bool, String> {
        let mut delivered = false;
        for _ in 0..8 {
            if self.crashed.is_some() || !self.store.data_mut().lan_ready() {
                break;
            }
            self.deliver(LAN_READY_EVENT, json!({}), "ctx-lan")?;
            delivered = true;
        }
        Ok(delivered)
    }

    /// Fire one timer by name now (live mode uses this from its own scheduler).
    pub fn fire_timer(&mut self, key: &str) -> Result<(), String> {
        self.guard(|p, s| p.runewatt_plugin_handlers().call_on_timer(s, key))
    }

    /// Real-clock scheduler step: fire every timer whose due time has passed.
    /// Returns the delay until the next timer (for the CLI's event loop).
    pub fn run_due_timers(&mut self) -> Duration {
        let now = self.host().now();
        let mut due: Vec<(String, Option<u64>, u64)> = self
            .host()
            .timers
            .iter()
            .filter(|(_, t)| t.due_ms <= now)
            .map(|(key, t)| (key.clone(), t.period_ms, t.seq))
            .collect();
        due.sort_by_key(|d| d.2);
        for (key, period, _) in due {
            match period {
                Some(p) => self.host_mut().timers.get_mut(&key).unwrap().due_ms = now + p,
                None => {
                    self.host_mut().timers.remove(&key);
                }
            }
            if let Err(e) = self.fire_timer(&key) {
                eprintln!("[timer {key}] {e}");
            }
        }
        let next = self.host().timers.values().map(|t| t.due_ms).min().unwrap_or(now + 1000);
        Duration::from_millis(next.saturating_sub(self.host().now()).clamp(10, 1000))
    }

    /// Fire every live timer once, regardless of due time.
    pub fn tick(&mut self) -> Result<(), String> {
        let keys: Vec<String> = self.store.data().timers.keys().cloned().collect();
        for key in keys {
            self.fire_timer(&key)?;
        }
        Ok(())
    }

    pub fn host(&self) -> &HostState {
        self.store.data()
    }
    pub fn host_mut(&mut self) -> &mut HostState {
        self.store.data_mut()
    }

    /// Entity by id; panics listing known ids if missing (readable test failures).
    pub fn state(&self, entity_id: &str) -> &EntityRecord {
        self.host().entities.get(entity_id).unwrap_or_else(|| {
            panic!("no entity {entity_id}; have {:?}", self.host().entities.keys().collect::<Vec<_>>())
        })
    }
    pub fn attr(&self, entity_id: &str, key: &str) -> Value {
        self.state(entity_id).attributes.get(key).cloned().unwrap_or(Value::Null)
    }
    /// Entity id for (domain, unique_id).
    pub fn find(&self, domain: &str, unique_id: &str) -> String {
        self.host()
            .entities
            .values()
            .find(|e| e.domain == domain && e.unique_id == unique_id)
            .map(|e| e.entity_id.clone())
            .unwrap_or_else(|| {
                panic!(
                    "no {domain} entity with unique_id {unique_id}; have {:?}",
                    self.host().entities.values().map(|e| (&e.domain, &e.unique_id)).collect::<Vec<_>>()
                )
            })
    }
    /// Set an entity owned by some other integration (e.g. a light from Hue) and
    /// deliver `state_changed` to the plugin if it subscribed.
    pub fn set_foreign(&mut self, entity_id: &str, state: &str, attributes: Value) -> Result<(), String> {
        let now = self.store.data().now();
        let st = self.store.data_mut();
        let old = st
            .foreign
            .get(entity_id)
            .map(|e| json!({ "entity_id": e.entity_id, "state": e.state, "attributes": e.attributes }));
        let changed = old.as_ref().is_none_or(|o| o["state"] != state);
        let rec = st.foreign.entry(entity_id.to_string()).or_insert_with(|| EntityRecord {
            entity_id: entity_id.into(),
            domain: entity_id.split('.').next().unwrap_or("").into(),
            unique_id: entity_id.into(),
            name: None,
            device_class: attributes.get("device_class").and_then(Value::as_str).map(String::from),
            unit: attributes.get("unit_of_measurement").and_then(Value::as_str).map(String::from),
            supported_features: 0,
            device: None,
            device_identifiers: vec![],
            device_connections: vec![],
            device_model_id: None,
            state: String::new(),
            attributes: json!({}),
            last_changed_ms: now,
            last_updated_ms: now,
        });
        rec.state = state.into();
        rec.attributes = attributes.clone();
        rec.last_updated_ms = now;
        if changed {
            rec.last_changed_ms = now;
        }
        let new = json!({ "entity_id": entity_id, "state": state, "attributes": attributes });
        self.event("state_changed", json!({ "entity_id": entity_id, "old_state": old, "new_state": new })).map(|_| ())
    }

    /// Service calls the plugin made to other integrations.
    pub fn outbound_calls(&self) -> Vec<(String, Vec<String>, Value)> {
        self.host()
            .outbound_calls
            .iter()
            .map(|c| (format!("{}.{}", c.domain, c.service), c.targets.clone(), c.data.clone()))
            .collect()
    }

    pub fn entity_ids(&self) -> Vec<String> {
        self.host().entities.keys().cloned().collect()
    }

    /// Component-level imports (e.g. "runewatt:plugin/entities@0.2.0").
    pub fn imports(&self) -> &[String] {
        &self.imports
    }

    /// True if this component imports only the core contract (and WASI), so it
    /// loads on a host without the LAN extension.
    pub fn core_only(&self) -> bool {
        self.imports.iter().all(|i| i.starts_with("runewatt:plugin/") || i.starts_with("wasi:"))
    }

    /// Pretty dump for the CLI and failing tests.
    pub fn dump(&self) -> String {
        let mut s = String::new();
        for e in self.host().entities.values() {
            s.push_str(&format!("{:<44} {:<12} {}\n", e.entity_id, e.state, e.attributes));
        }
        s
    }
}
