//! One plugin instance's runewatt:lan state, and the single place every LAN
//! call is checked: grants, the LAN safety rules, rate limits, audit, TLS
//! pins, keystore and the plugin's open sockets.
//!
//! Hosts forward each WIT call to the method of the same name and convert
//! the result; resources are plain `u32` handles here.

use crate::keystore::Keystore;
use crate::net::{Acceptor, Datagrams, Network, PeerFingerprint, PinCheck, Stream, parse_mac, url_host, url_port};
use crate::policy::{self, Audit, Limits};
use crate::types::*;
use runewatt_pkg::ble::BleCapability;
use runewatt_pkg::lan::{LanCapability, LanTarget};
use runewatt_pkg::serial::SerialCapability;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Upper bound on any single blocking LAN call.
pub const MAX_IO_TIMEOUT_MS: u32 = 15_000;
mod ble;
pub mod serial;
mod udp_ipv6;

/// Discovery answers remembered per plugin (for `{discovered}` grants).
const MAX_DISCOVERED: usize = 1024;
/// Most hosts one `scan_matches` call hands a plugin (the server's own per-plugin cap).
const MAX_SCAN_MATCHES: usize = 32;
const MAX_IO_LOG: usize = 10_000;

/// Fixed facts about the plugin and the machine, set when the session starts.
#[derive(Debug, Clone)]
pub struct LanConfig {
    pub plugin_id: String,
    /// The plugin's granted (not revoked) LAN capabilities.
    pub caps: Vec<LanCapability>,
    /// The plugin's granted Bluetooth capabilities (`runewatt:ble@0.1.0`).
    pub ble: Vec<BleCapability>,
    /// The plugin's granted serial port capabilities (`runewatt:serial@0.1.0`).
    pub serial: Vec<SerialCapability>,
    /// What every plugin's serial ports share: who has which port open, and the ports
    /// Runewatt keeps for itself.
    pub serial_host: serial::SerialHost,
    /// The plugin's config object (for `{config.<key>}` targets).
    pub config: Value,
    /// This machine's addresses: reachable only through a `{config.*}` grant (a media server
    /// on the same machine, typed in by the user), like the gateway. Loopback never is.
    pub self_ips: Vec<IpAddr>,
    /// Default gateway(s): reachable only through a `{config.*}` grant.
    pub gateways: Vec<IpAddr>,
    /// Operator-declared extra LAN hosts/addresses (containers, tunnels).
    pub extra_lan: Vec<String>,
    /// First port handed out for listeners.
    pub listen_port_base: u16,
    /// Clamp for every blocking call.
    pub max_io_timeout_ms: u32,
    /// Keep a human-readable transcript of TCP traffic in `tcp_log` (tests).
    pub record_io: bool,
    /// Runewatt's own services, reached by name (the built-in MQTT broker as `runewatt`).
    pub local: LocalServices,
}

/// A service Runewatt itself offers plugins under a fixed name, such as the built-in MQTT
/// broker as `runewatt`:1883. Connections to it stay inside the process, so the rules that
/// keep plugins off this machine don't apply; the plugin still needs a grant naming it, through
/// its config (`{config.<key>}`): never `{discovered}`, which a device on the LAN can steer.
pub trait LocalService: Send + Sync {
    /// Whether `host`:`port` names this service.
    fn serves(&self, host: &str, port: u16) -> bool;
    /// Whether `host` is this service's name, on any port.
    fn named(&self, host: &str) -> bool;
    /// A new connection for `plugin`.
    fn connect(&self, plugin: &str) -> LanResult<Box<dyn Stream>>;
}

/// The local services a plugin's session can reach.
#[derive(Clone, Default)]
pub struct LocalServices(pub Vec<Arc<dyn LocalService>>);

impl LocalServices {
    fn find(&self, host: &str, port: u16) -> Option<Arc<dyn LocalService>> {
        self.0.iter().find(|s| s.serves(host, port)).cloned()
    }

    fn named(&self, host: &str) -> bool {
        self.0.iter().any(|s| s.named(host))
    }
}

impl std::fmt::Debug for LocalServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LocalServices({})", self.0.len())
    }
}

impl LanConfig {
    pub fn new(plugin_id: impl Into<String>, caps: Vec<LanCapability>, config: Value) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            caps,
            ble: vec![],
            serial: vec![],
            serial_host: serial::SerialHost::default(),
            config,
            self_ips: vec![],
            gateways: vec![],
            extra_lan: vec![],
            listen_port_base: policy::LISTEN_PORT_BASE,
            max_io_timeout_ms: MAX_IO_TIMEOUT_MS,
            record_io: false,
            local: LocalServices::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clock {
    Real,
    /// Fixed time in ms since the epoch (deterministic tests).
    Manual(u64),
}

/// The part of a session that outlives the plugin instance: TLS pins, the
/// keystore and listener port assignments. Hosts persist it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LanState {
    #[serde(default)]
    pub pins: BTreeMap<String, String>,
    #[serde(default)]
    pub keystore: Keystore,
    #[serde(default)]
    pub listen_ports: BTreeMap<String, u16>,
}

struct Conn {
    stream: Box<dyn Stream>,
    buf: Vec<u8>,
    peer: String,
    inbound: bool,
}

struct Listener {
    port: u16,
    acceptor: Box<dyn Acceptor>,
}

/// A runewatt:udp socket and who may answer it.
struct UdpSock {
    sock: Box<dyn Datagrams>,
    /// Addresses it sent to: their datagrams are let through, from any port (some devices
    /// answer from another port than the one they listen on).
    peers: HashSet<IpAddr>,
    /// Until then (session ms), any LAN sender's datagrams are, after a broadcast or multicast.
    broadcast_until: u64,
    /// Fixed-group receiver; admission opens only after a matching multicast send.
    multicast_group: Option<Ipv4Addr>,
}

pub struct LanSession {
    pub cfg: LanConfig,
    pub net: Box<dyn Network>,
    clock: Clock,
    pub discovered: Vec<String>,
    /// (address, port) pairs advertised by discovery answers.
    pub discovered_ports: Vec<(String, u16)>,
    pub limits: Limits,
    pub audit: Audit,
    /// TLS pins: "host:port" -> sha256 hex (trust-on-first-use).
    pub pins: BTreeMap<String, String>,
    pub keystore: Keystore,
    /// Host-assigned listener ports, stable per plugin + name.
    pub listen_ports: BTreeMap<String, u16>,
    /// Ports of this plugin's currently open listeners.
    pub open_listeners: BTreeMap<u16, String>,
    /// Records this plugin currently announces (with host-filled addresses).
    pub adverts: Vec<MdnsService>,
    pub tcp_log: Vec<String>,
    pub wol_log: Vec<String>,
    pub open_conns: usize,
    pub inbound_conns: usize,
    logs: Vec<(LogLevel, String)>,
    conns: HashMap<u32, Conn>,
    listeners: HashMap<u32, Listener>,
    udps: HashMap<u32, UdpSock>,
    udp6s: HashMap<u32, udp_ipv6::Socket>,
    udp6_next: u32,
    udp6_generation: u64,
    /// Scoped IPv6 discovery answers (address, scope, SRV port), consulted only by IPv6 UDP.
    udp6_discovered: Vec<std::net::SocketAddrV6>,
    /// The host's Bluetooth adapter as this plugin sees it.
    pub radio: Box<dyn runewatt_ble::Radio>,
    ble_listening: bool,
    /// Addresses of the Bluetooth devices whose advertisements this plugin was given.
    pub ble_discovered: Vec<String>,
    peripherals: HashMap<u32, ble::Peripheral>,
    /// The host's serial ports as this plugin sees them.
    pub serial: Box<dyn runewatt_serial::Serial>,
    serial_ports: HashMap<u32, serial::OpenPort>,
    next_handle: u32,
    dirty: bool,
}

/// The end of the first `delim` in `buf` that starts at or after `from`.
fn find_from(buf: &[u8], delim: &[u8], from: usize) -> Option<usize> {
    let tail = buf.get(from..)?;
    tail.windows(delim.len()).position(|w| w == delim).map(|at| from + at + delim.len())
}

fn printable(b: &[u8]) -> String {
    b.iter().map(|&c| if (0x20..0x7f).contains(&c) { (c as char).to_string() } else { format!("\\x{c:02x}") }).collect()
}

impl LanSession {
    pub fn new(cfg: LanConfig, net: Box<dyn Network>) -> Self {
        Self {
            cfg,
            net,
            clock: Clock::Real,
            discovered: vec![],
            discovered_ports: vec![],
            limits: Limits::default(),
            audit: Audit::default(),
            pins: BTreeMap::new(),
            keystore: Keystore::default(),
            listen_ports: BTreeMap::new(),
            open_listeners: BTreeMap::new(),
            adverts: vec![],
            tcp_log: vec![],
            wol_log: vec![],
            open_conns: 0,
            inbound_conns: 0,
            logs: vec![],
            conns: HashMap::new(),
            listeners: HashMap::new(),
            udps: HashMap::new(),
            udp6s: HashMap::new(),
            udp6_next: 1,
            udp6_generation: 0,
            udp6_discovered: vec![],
            radio: runewatt_ble::NoRadio::boxed("this host has no Bluetooth backend"),
            ble_listening: false,
            ble_discovered: vec![],
            peripherals: HashMap::new(),
            serial: runewatt_serial::NoSerial::boxed("this host has no serial port backend"),
            serial_ports: HashMap::new(),
            next_handle: 1,
            dirty: false,
        }
    }

    // ------------------------------------------------------------ plumbing --

    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    pub fn now(&self) -> u64 {
        match self.clock {
            Clock::Manual(ms) => ms,
            Clock::Real => SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
        }
    }

    /// Log lines produced since the last call (audit-relevant events:
    /// new targets, pins, listeners, refused clients, announcements).
    pub fn take_logs(&mut self) -> Vec<(LogLevel, String)> {
        std::mem::take(&mut self.logs)
    }

    fn log(&mut self, level: LogLevel, msg: String) {
        if self.logs.len() < 1000 {
            self.logs.push((level, msg));
        }
    }

    fn io_log(&mut self, line: String) {
        if self.cfg.record_io && self.tcp_log.len() < MAX_IO_LOG {
            self.tcp_log.push(line);
        }
    }

    fn has(&self, f: impl Fn(&LanCapability) -> bool) -> bool {
        self.cfg.caps.iter().any(f)
    }

    fn clamp(&self, ms: u32) -> Duration {
        Duration::from_millis(ms.min(self.cfg.max_io_timeout_ms) as u64)
    }

    fn handle(&mut self) -> u32 {
        let h = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        h
    }

    fn extra(&self, host: &str) -> bool {
        policy::extra_lan(&self.cfg.extra_lan, host)
    }

    fn remember(&mut self, host: String, port: Option<u16>) {
        // A device's answer can name anything (an mDNS SRV target of `runewatt.`, say). Never
        // one of Runewatt's own services: `{discovered}` must not reach them.
        if self.cfg.local.named(&host) {
            return;
        }
        if self.discovered.len() < MAX_DISCOVERED && !self.discovered.iter().any(|d| d.eq_ignore_ascii_case(&host)) {
            self.discovered.push(host.clone());
        }
        if let Some(p) = port
            && self.discovered_ports.len() < MAX_DISCOVERED
            && !self.discovered_ports.iter().any(|(h, q)| *q == p && h.eq_ignore_ascii_case(&host))
        {
            self.discovered_ports.push((host, p));
        }
    }

    /// Persistent state changed since the last call (pins, keys, ports).
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub fn export_state(&self) -> LanState {
        LanState { pins: self.pins.clone(), keystore: self.keystore.clone(), listen_ports: self.listen_ports.clone() }
    }

    pub fn import_state(&mut self, s: LanState) {
        self.pins = s.pins;
        self.keystore = s.keystore;
        self.listen_ports = s.listen_ports;
    }

    /// Forget the TLS pin for `target` ("host:port"), e.g. after the user
    /// replaced a device.
    pub fn clear_pin(&mut self, target: &str) -> bool {
        let gone = self.pins.remove(target).is_some();
        self.dirty |= gone;
        gone
    }

    pub fn has_listeners(&self) -> bool {
        !self.listeners.is_empty()
    }

    // --------------------------------------------------------------- gate --

    /// The single gate for every runewatt:lan connection: name rules, host-side
    /// resolution, hard blocks, the grant, the gateway rule, audit and the
    /// new-target budget. Returns the address the backend must use.
    pub fn check_lan_target(&mut self, kind: &str, host: &str, port: u16) -> LanResult<IpAddr> {
        let literal = host.parse::<IpAddr>().ok();
        if literal.is_none() && !policy::is_lan_name(host) && !self.extra(host) {
            return Err(LanError::Denied(format!("{host} is not a LAN address; runewatt:lan is LAN-only")));
        }
        // The host resolves; every answer must pass, and we connect to that exact address.
        let ips = self.net.resolve(host)?;
        let Some(&ip) = ips.first() else {
            return Err(LanError::Unavailable(format!("{host} did not resolve")));
        };
        for a in &ips {
            if let Some(why) = policy::hard_block(*a) {
                return Err(LanError::Denied(format!("{host} -> {a}: {why} is never reachable")));
            }
            if !policy::is_private(*a) && !self.extra(&a.to_string()) && !self.cfg.self_ips.contains(a) {
                return Err(LanError::Denied(format!("{host} -> {a} is not a LAN address; runewatt:lan is LAN-only")));
            }
        }
        let ip_s = ip.to_string();
        let matching = self.granted(kind, host, &ip_s, port);
        if matching.is_empty() {
            return Err(LanError::Denied(match kind {
                "http" => format!("lan:http:{host}"),
                _ => format!("lan:{kind}:{host}:{port}"),
            }));
        }
        let typed = matching.iter().any(|t| matches!(t, LanTarget::Config(_)));
        if !typed && let Some(a) = ips.iter().find(|a| self.cfg.self_ips.contains(a)) {
            return Err(LanError::Denied(format!(
                "{host} -> {a} is this machine; it is reachable only through an address you typed into the config"
            )));
        }
        if self.cfg.gateways.contains(&ip) && !typed {
            return Err(LanError::Denied(format!(
                "{ip} is the router; it is reachable only through an address you typed into the config"
            )));
        }
        let now = self.now();
        if !self.audit.seen(kind, ip, port) {
            if !self.limits.new_targets.allow(now, 3_600_000, policy::MAX_NEW_TARGETS_PER_HOUR) {
                return Err(LanError::LimitExceeded("too many new LAN targets this hour (looks like a scan)".into()));
            }
            self.log(LogLevel::Info, format!("NEW LAN TARGET {kind} {host} ({ip}) port {port}"));
        }
        self.audit.record(kind, host, ip, port, now);
        Ok(ip)
    }

    /// The plugin's grants that cover `host` (or its address `ip_s`) and `port` for `kind`.
    fn granted(&self, kind: &str, host: &str, ip_s: &str, port: u16) -> Vec<&LanTarget> {
        let config = &self.cfg.config;
        self.cfg
            .caps
            .iter()
            .filter_map(|c| match (kind, c) {
                ("http", LanCapability::Http(t)) => Some(t),
                ("tcp", LanCapability::Tcp(t, p)) | ("udp", LanCapability::Udp(t, p))
                    if p.matches(port, host, config, &self.discovered_ports)
                        || p.matches(port, ip_s, config, &self.discovered_ports) =>
                {
                    Some(t)
                }
                _ => None,
            })
            .filter(|t| t.matches(host, config, &self.discovered) || t.matches(ip_s, config, &self.discovered))
            .collect()
    }

    /// Whether a `lan:tls:repin:<target>` grant covers `host` (or its address `ip`): a
    /// trust-on-first-use pin for it follows a certificate the device replaced.
    fn may_repin(&self, host: &str, ip: IpAddr) -> bool {
        let (config, ip) = (&self.cfg.config, ip.to_string());
        self.has(|c| {
            matches!(c, LanCapability::TlsRepin(t)
                if t.matches(host, config, &self.discovered) || t.matches(&ip, config, &self.discovered))
        })
    }

    /// What the backend must check the server certificate against. A first use is refused
    /// once the plugin holds [`policy::MAX_TLS_PINS`] pins: pins are never evicted. With
    /// `repin` (a `lan:tls:repin` grant for the host) a pinned target takes any certificate,
    /// and [`Self::after_handshake`] moves the pin to it; other trust modes are unaffected.
    fn pin_check(&mut self, trust: &Trust, target: &str, repin: bool) -> LanResult<PinCheck> {
        Ok(match trust {
            Trust::CertSha256(want) => PinCheck::Exact { target: target.to_string(), want: want.clone() },
            Trust::TrustOnFirstUse => match self.pins.get(target) {
                Some(_) if repin => PinCheck::None,
                Some(p) => PinCheck::Pinned { target: target.to_string(), pinned: p.clone() },
                None if self.pins.len() >= policy::MAX_TLS_PINS => {
                    let msg = format!(
                        "{target} refused: the plugin already holds {} certificate pins, the most it may",
                        policy::MAX_TLS_PINS
                    );
                    self.log(LogLevel::Warn, msg.clone());
                    return Err(LanError::LimitExceeded(msg));
                }
                None => PinCheck::None,
            },
            _ => PinCheck::None,
        })
    }

    /// After a successful handshake: record a first-use pin, or with `repin` move an existing
    /// pin to the certificate the device presents now.
    fn after_handshake(&mut self, trust: &Trust, target: &str, seen: PeerFingerprint, repin: bool) {
        match trust {
            Trust::CertSha256(_) if seen.is_none() => {
                self.log(LogLevel::Warn, format!("cannot verify pin for {target} in this mode"));
            }
            Trust::TrustOnFirstUse => {
                let Some(fp) = seen else {
                    self.log(LogLevel::Warn, format!("cannot pin {target} in this mode"));
                    return;
                };
                let short = &fp[..12.min(fp.len())];
                let msg = match self.pins.get(target) {
                    None if self.pins.len() < policy::MAX_TLS_PINS => format!("pinned {target} certificate {short}..."),
                    Some(pinned) if repin && policy::norm_fp(pinned) != policy::norm_fp(&fp) => {
                        format!("{target} presented a new certificate; re-pinned {short}...")
                    }
                    _ => return,
                };
                self.log(LogLevel::Info, msg);
                self.pins.insert(target.to_string(), fp);
                self.dirty = true;
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------- http-local --

    pub fn http_fetch(&mut self, req: &HttpRequest, tls: &TlsOptions) -> LanResult<HttpResponse> {
        let (scheme, host) = url_host(&req.url).ok_or_else(|| LanError::Invalid(format!("bad url {}", req.url)))?;
        if scheme != "http" && scheme != "https" {
            return Err(LanError::Invalid(format!("unsupported scheme {scheme}")));
        }
        let port = url_port(&req.url);
        let ip = self.check_lan_target("http", &host, port)?;
        if !self.limits.http.allow(self.now(), 60_000, policy::MAX_LAN_HTTP_PER_MIN) {
            return Err(LanError::LimitExceeded("too many LAN HTTP requests per minute".into()));
        }
        if tls.client_identity.is_some() {
            return Err(LanError::Invalid("client certificates are supported on tcp connections only".into()));
        }
        let target = format!("{host}:{port}");
        let https = scheme == "https";
        let repin = https && self.may_repin(&host, ip);
        let pin = if https { self.pin_check(&tls.trust, &target, repin)? } else { PinCheck::None };
        let mut req = req.clone();
        req.timeout_ms = Some(req.timeout_ms.unwrap_or(self.cfg.max_io_timeout_ms).min(self.cfg.max_io_timeout_ms));
        let (resp, seen) = self.net.fetch(&req, Some(tls), Some(ip), &pin)?;
        if https {
            self.after_handshake(&tls.trust, &target, seen, repin);
        }
        Ok(resp)
    }

    // ----------------------------------------------------------------- tcp --

    pub fn tcp_connect(
        &mut self,
        host: &str,
        port: u16,
        tls: Option<&TlsOptions>,
        connect_timeout_ms: u32,
    ) -> LanResult<u32> {
        let local = self.cfg.local.find(host, port);
        if local.is_some() {
            // Only a grant through the plugin's config names a local service: the person typed
            // `runewatt` there. A CIDR or `{discovered}` grant never does.
            if !self.granted("tcp", host, host, port).iter().any(|t| matches!(t, LanTarget::Config(_))) {
                return Err(LanError::Denied(format!("lan:tcp:{host}:{port}")));
            }
            if tls.is_some() {
                return Err(LanError::Invalid(format!("{host} is Runewatt itself: connect without TLS")));
            }
        }
        let ip = match &local {
            Some(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
            None => self.check_lan_target("tcp", host, port)?,
        };
        if self.open_conns >= policy::MAX_CONCURRENT_CONNS {
            return Err(LanError::LimitExceeded(format!(
                "at most {} open connections per plugin",
                policy::MAX_CONCURRENT_CONNS
            )));
        }
        if !self.limits.connects.allow(self.now(), 60_000, policy::MAX_CONNECTS_PER_MIN) {
            return Err(LanError::LimitExceeded("too many connections per minute".into()));
        }
        let target = format!("{host}:{port}");
        if let Some(svc) = local {
            let stream = svc.connect(&self.cfg.plugin_id)?;
            self.io_log(format!("connect {target} (Runewatt)"));
            self.open_conns += 1;
            let h = self.handle();
            self.conns.insert(h, Conn { stream, buf: vec![], peer: target, inbound: false });
            return Ok(h);
        }
        let identity = self.keystore.identity(tls.and_then(|t| t.client_identity.as_deref()))?;
        let timeout = Duration::from_millis(connect_timeout_ms.clamp(100, self.cfg.max_io_timeout_ms) as u64);
        let repin = tls.is_some() && self.may_repin(host, ip);
        let pin = match tls {
            Some(t) => self.pin_check(&t.trust, &target, repin)?,
            None => PinCheck::None,
        };
        let (stream, seen) = self.net.tcp_connect(host, ip, port, tls, identity.as_ref(), &pin, timeout)?;
        if let Some(t) = tls {
            self.after_handshake(&t.trust, &target, seen, repin);
        }
        self.io_log(format!("connect {host}:{port} ({ip}){}", if tls.is_some() { " tls" } else { "" }));
        self.open_conns += 1;
        let h = self.handle();
        self.conns.insert(h, Conn { stream, buf: vec![], peer: target, inbound: false });
        Ok(h)
    }

    fn conn(&mut self, h: u32) -> LanResult<&mut Conn> {
        self.conns.get_mut(&h).ok_or_else(|| LanError::Invalid("unknown connection".into()))
    }

    pub fn tcp_write(&mut self, h: u32, data: &[u8]) -> LanResult<()> {
        let conn = self.conn(h)?;
        conn.stream.write(data)?;
        let line = format!("{} > {}", conn.peer, printable(data));
        self.io_log(line);
        Ok(())
    }

    pub fn tcp_read(&mut self, h: u32, max: u32, timeout_ms: u32) -> LanResult<Vec<u8>> {
        let timeout = self.clamp(timeout_ms);
        let conn = self.conn(h)?;
        let out: Vec<u8> = if !conn.buf.is_empty() {
            let n = (max as usize).min(conn.buf.len());
            conn.buf.drain(..n).collect()
        } else {
            conn.stream.read(max as usize, timeout)?
        };
        if !out.is_empty() {
            let line = format!("{} < {}", conn.peer, printable(&out));
            self.io_log(line);
        }
        Ok(out)
    }

    pub fn tcp_read_until(&mut self, h: u32, delim: &[u8], max: u32, timeout_ms: u32) -> LanResult<Vec<u8>> {
        if delim.is_empty() {
            return Err(LanError::Invalid("empty delimiter".into()));
        }
        let max = max.min(policy::MAX_READ_UNTIL);
        let deadline = Instant::now() + self.clamp(timeout_ms);
        // Simulators answer synchronously: an empty read means nothing more is coming.
        let synchronous = self.net.synchronous();
        // Where the delimiter may still start: only what arrived since is searched again.
        let mut from = 0;
        loop {
            let conn = self.conn(h)?;
            if let Some(end) = find_from(&conn.buf, delim, from) {
                let out: Vec<u8> = conn.buf.drain(..end).collect();
                let line = format!("{} < {}", conn.peer, printable(&out));
                self.io_log(line);
                return Ok(out);
            }
            if conn.buf.len() >= max as usize {
                return Err(LanError::LimitExceeded("delimiter not found within max bytes".into()));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(LanError::Unavailable("read timed out".into()));
            }
            let chunk = conn.stream.read(max as usize - conn.buf.len(), left)?;
            if chunk.is_empty() && synchronous {
                return Err(LanError::Unavailable("read timed out".into()));
            }
            from = (conn.buf.len() + 1).saturating_sub(delim.len());
            conn.buf.extend(chunk);
        }
    }

    /// One bounded step of `read-until`, for hosts that wait between steps without holding
    /// the session (async plugins): the bytes up to and including `delim` if they are
    /// buffered or arrive within `slice_ms`, `None` if not yet. What arrived stays buffered.
    /// Errors as [`LanSession::tcp_read_until`], except that running out of time is `None`.
    pub fn tcp_read_until_step(&mut self, h: u32, delim: &[u8], max: u32, slice_ms: u32) -> LanResult<Option<Vec<u8>>> {
        if delim.is_empty() {
            return Err(LanError::Invalid("empty delimiter".into()));
        }
        let max = max.min(policy::MAX_READ_UNTIL);
        let slice = self.clamp(slice_ms);
        let conn = self.conn(h)?;
        let mut from = 0;
        if find_from(&conn.buf, delim, 0).is_none() {
            if conn.buf.len() >= max as usize {
                return Err(LanError::LimitExceeded("delimiter not found within max bytes".into()));
            }
            let chunk = conn.stream.read(max as usize - conn.buf.len(), slice)?;
            from = (conn.buf.len() + 1).saturating_sub(delim.len());
            conn.buf.extend(chunk);
        }
        let Some(end) = find_from(&conn.buf, delim, from) else {
            if conn.buf.len() >= max as usize {
                return Err(LanError::LimitExceeded("delimiter not found within max bytes".into()));
            }
            return Ok(None);
        };
        let out: Vec<u8> = conn.buf.drain(..end).collect();
        let line = format!("{} < {}", conn.peer, printable(&out));
        self.io_log(line);
        Ok(Some(out))
    }

    pub fn tcp_close(&mut self, h: u32) {
        if let Some(conn) = self.conns.remove(&h) {
            if conn.inbound {
                self.inbound_conns = self.inbound_conns.saturating_sub(1);
            } else {
                self.open_conns = self.open_conns.saturating_sub(1);
            }
            self.io_log(format!("close {}", conn.peer));
        }
    }

    // ------------------------------------------------------------ listener --

    pub fn listen_open(&mut self, name: &str) -> LanResult<u32> {
        if !self.has(|c| matches!(c, LanCapability::Listen(n) if n == name)) {
            return Err(LanError::Denied(format!("lan:listen:{name}")));
        }
        if self.open_listeners.values().any(|n| n == name) {
            return Err(LanError::Invalid(format!("listener {name} is already open")));
        }
        if self.open_listeners.len() >= policy::MAX_LISTENERS {
            return Err(LanError::LimitExceeded(format!("at most {} listeners per plugin", policy::MAX_LISTENERS)));
        }
        let base = self.cfg.listen_port_base;
        let port = match self.listen_ports.get(name) {
            Some(p) => *p,
            None => {
                let used: Vec<u16> = self.listen_ports.values().copied().collect();
                let p = (base..base.saturating_add(200))
                    .find(|p| !used.contains(p))
                    .ok_or_else(|| LanError::LimitExceeded("no free listener port".into()))?;
                self.listen_ports.insert(name.to_string(), p);
                self.dirty = true;
                p
            }
        };
        let acceptor = self.net.listen(port)?;
        self.open_listeners.insert(port, name.to_string());
        self.log(LogLevel::Info, format!("LISTENING {name} on port {port} (LAN clients only)"));
        let h = self.handle();
        self.listeners.insert(h, Listener { port, acceptor });
        Ok(h)
    }

    pub fn listen_port(&self, h: u32) -> u16 {
        self.listeners.get(&h).map(|l| l.port).unwrap_or(0)
    }

    pub fn listen_accept(&mut self, h: u32, timeout_ms: u32) -> LanResult<Option<InboundConn>> {
        let timeout = self.clamp(timeout_ms);
        loop {
            let (got, port) = {
                let l = self.listeners.get_mut(&h).ok_or_else(|| LanError::Invalid("unknown listener".into()))?;
                (l.acceptor.accept(timeout)?, l.port)
            };
            let Some((stream, ip)) = got else { return Ok(None) };
            let now = self.now();
            if !policy::inbound_peer_ok(ip, &self.cfg.extra_lan) {
                // Dropping the stream closes it; the plugin never sees it.
                self.log(LogLevel::Warn, format!("REFUSED inbound connection from {ip} (not a LAN address)"));
                self.audit.record("inbound-refused", &ip.to_string(), ip, port, now);
                continue;
            }
            if self.inbound_conns >= policy::MAX_INBOUND_CONNS
                || !self.limits.accepts.allow(now, 60_000, policy::MAX_ACCEPTS_PER_MIN)
            {
                self.log(LogLevel::Warn, format!("REFUSED inbound connection from {ip} (too many connections)"));
                continue;
            }
            if self.audit.record("inbound", &ip.to_string(), ip, port, now) {
                self.log(LogLevel::Info, format!("NEW INBOUND CLIENT {ip} on port {port}"));
            }
            self.inbound_conns += 1;
            self.io_log(format!("accept {ip} on {port}"));
            let c = self.handle();
            self.conns.insert(c, Conn { stream, buf: vec![], peer: format!("{ip} (inbound)"), inbound: true });
            return Ok(Some(InboundConn { conn: c, peer: ip.to_string() }));
        }
    }

    pub fn listen_close(&mut self, h: u32) {
        if let Some(l) = self.listeners.remove(&h) {
            self.open_listeners.remove(&l.port);
            // Announcements for a closed listener would point at nothing.
            let gone: Vec<(String, String)> = self
                .adverts
                .iter()
                .filter(|a| a.port == l.port)
                .map(|a| (a.service_type.clone(), a.instance_name.clone()))
                .collect();
            for (t, i) in gone {
                self.net.withdraw(&t, &i);
            }
            self.adverts.retain(|a| a.port != l.port);
        }
    }

    /// A listener has a waiting connection, or an accepted connection has
    /// data: the host should deliver `runewatt.lan_ready`.
    pub fn ready(&mut self) -> bool {
        if self.listeners.values_mut().any(|l| l.acceptor.pending()) {
            return true;
        }
        self.conns.values_mut().filter(|c| c.inbound).any(|c| !c.buf.is_empty() || c.stream.readable())
    }

    // ----------------------------------------------------------------- udp --

    /// `udp.open`: needs at least one lan:udp, lan:udp-broadcast or lan:udp-multicast grant.
    pub fn udp_open(&mut self) -> LanResult<u32> {
        if !self.has(|c| {
            matches!(c, LanCapability::Udp(..) | LanCapability::UdpBroadcast(_) | LanCapability::UdpMulticast(..))
        }) {
            return Err(LanError::Denied("lan:udp, lan:udp-broadcast or lan:udp-multicast".into()));
        }
        self.udp_bind(0)
    }

    /// `udp.open-on`: needs lan:udp-bind:<port>.
    pub fn udp_open_on(&mut self, port: u16) -> LanResult<u32> {
        if !self.has(|c| matches!(c, LanCapability::UdpBind(p) if *p == port)) {
            return Err(LanError::Denied(format!("lan:udp-bind:{port}")));
        }
        self.udp_bind(port)
    }

    fn udp_bind(&mut self, port: u16) -> LanResult<u32> {
        if self.udps.len() + self.udp6s.len() >= policy::MAX_UDP_SOCKETS {
            return Err(LanError::LimitExceeded(format!("at most {} UDP sockets per plugin", policy::MAX_UDP_SOCKETS)));
        }
        let sock = self.net.udp_bind(port)?;
        self.io_log(format!("udp open :{}", sock.local_port()));
        let h = self.handle();
        self.udps.insert(h, UdpSock { sock, peers: HashSet::new(), broadcast_until: 0, multicast_group: None });
        Ok(h)
    }

    pub fn udp_local_address(&mut self) -> LanResult<String> {
        if !self.has(|c| matches!(c, LanCapability::UdpBroadcast(_) | LanCapability::UdpMulticast(..))) {
            return Err(LanError::Denied("a UDP discovery grant is required".into()));
        }
        self.net
            .local_ip()
            .filter(IpAddr::is_ipv4)
            .or_else(|| self.cfg.self_ips.iter().copied().find(IpAddr::is_ipv4))
            .filter(|ip| ip.is_ipv4() && policy::is_private(*ip) && policy::hard_block(*ip).is_none())
            .map(|ip| ip.to_string())
            .ok_or_else(|| LanError::Unavailable("the LAN backend has no local IPv4 address".into()))
    }

    pub fn udp_open_multicast(&mut self, group: &str, port: u16) -> LanResult<u32> {
        let g = group
            .parse::<Ipv4Addr>()
            .ok()
            .filter(Ipv4Addr::is_multicast)
            .ok_or_else(|| LanError::Invalid("an IPv4 multicast group is required".into()))?;
        if port < 1024 || matches!(port, 1900 | 5353) {
            return Err(LanError::Denied("reserved multicast receive port".into()));
        }
        if !self.has(|c| matches!(c,LanCapability::UdpMulticast(cg,p) if *cg==g && *p==port)) {
            return Err(LanError::Denied(format!("lan:udp-multicast:{g}:{port}")));
        }
        if !self.has(|c| matches!(c,LanCapability::UdpBind(p) if *p==port)) {
            return Err(LanError::Denied(format!("lan:udp-bind:{port}")));
        }
        if self.udps.len() + self.udp6s.len() >= policy::MAX_UDP_SOCKETS {
            return Err(LanError::LimitExceeded(format!("at most {} UDP sockets per plugin", policy::MAX_UDP_SOCKETS)));
        }
        let sock = self.net.udp_bind_multicast(g, port)?;
        let h = self.handle();
        self.udps.insert(h, UdpSock { sock, peers: HashSet::new(), broadcast_until: 0, multicast_group: Some(g) });
        self.io_log(format!("udp join {g}:{port}"));
        Ok(h)
    }

    fn udp(&mut self, h: u32) -> LanResult<&mut UdpSock> {
        self.udps.get_mut(&h).ok_or_else(|| LanError::Invalid("unknown UDP socket".into()))
    }

    pub fn udp_local_port(&self, h: u32) -> u16 {
        self.udps.get(&h).map(|u| u.sock.local_port()).unwrap_or(0)
    }

    fn udp_size(data: &[u8]) -> LanResult<()> {
        if data.len() > policy::MAX_DATAGRAM {
            return Err(LanError::Invalid(format!(
                "a datagram is at most {} bytes; this one is {}",
                policy::MAX_DATAGRAM,
                data.len()
            )));
        }
        Ok(())
    }

    /// `socket.send-to`: needs lan:udp:<target>:<port>; its answers are then let through.
    pub fn udp_send_to(&mut self, h: u32, host: &str, port: u16, data: &[u8]) -> LanResult<()> {
        self.udp(h)?;
        Self::udp_size(data)?;
        if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_ipv6()) {
            return Err(LanError::Unsupported("runewatt:udp is IPv4 only for now".into()));
        }
        let ip = self.check_lan_target("udp", host, port)?;
        if ip.is_ipv6() {
            return Err(LanError::Unsupported(format!("{host} -> {ip}: runewatt:udp is IPv4 only for now")));
        }
        if !self.limits.udp_sends.allow(self.now(), 60_000, policy::MAX_UDP_SENDS_PER_MIN) {
            return Err(LanError::LimitExceeded("too many UDP datagrams per minute".into()));
        }
        let u = self.udp(h)?;
        u.sock.send_to(ip, port, data)?;
        u.peers.insert(ip);
        self.io_log(format!("udp {host}:{port} ({ip}) > {}", printable(data)));
        Ok(())
    }

    /// `socket.broadcast`: needs lan:udp-broadcast:<port>. For a while after, any LAN
    /// device's answer is let through, and becomes `{discovered}`.
    pub fn udp_broadcast(&mut self, h: u32, port: u16, data: &[u8]) -> LanResult<()> {
        self.udp(h)?;
        Self::udp_size(data)?;
        if !self.has(|c| matches!(c, LanCapability::UdpBroadcast(p) if *p == port)) {
            return Err(LanError::Denied(format!("lan:udp-broadcast:{port}")));
        }
        let now = self.now();
        if !self.limits.broadcasts.allow(now, 60_000, policy::MAX_BROADCASTS_PER_MIN) {
            return Err(LanError::LimitExceeded("too many UDP broadcasts per minute".into()));
        }
        let all = IpAddr::V4(Ipv4Addr::BROADCAST);
        if self.audit.record("udp-broadcast", "broadcast", all, port, now) {
            self.log(LogLevel::Info, format!("UDP BROADCAST to port {port}"));
        }
        let u = self.udp(h)?;
        u.sock.broadcast(port, data)?;
        u.broadcast_until = now + policy::BROADCAST_ANSWER_MS;
        self.io_log(format!("udp broadcast :{port} > {}", printable(data)));
        Ok(())
    }

    /// `socket.multicast`: needs lan:udp-multicast:<group>:<port>. Answers are let through
    /// as for a broadcast, and share its budget.
    pub fn udp_multicast(&mut self, h: u32, group: &str, port: u16, data: &[u8]) -> LanResult<()> {
        self.udp(h)?;
        Self::udp_size(data)?;
        let g = match group.parse::<IpAddr>() {
            Ok(IpAddr::V4(g)) if g.is_multicast() => g,
            Ok(IpAddr::V6(_)) => return Err(LanError::Unsupported("runewatt:udp is IPv4 only for now".into())),
            _ => return Err(LanError::Invalid(format!("{group} isn't an IPv4 multicast group"))),
        };
        if !self.has(|c| matches!(c, LanCapability::UdpMulticast(cg, p) if *cg == g && *p == port)) {
            return Err(LanError::Denied(format!("lan:udp-multicast:{g}:{port}")));
        }
        let now = self.now();
        if !self.limits.broadcasts.allow(now, 60_000, policy::MAX_BROADCASTS_PER_MIN) {
            return Err(LanError::LimitExceeded("too many UDP broadcasts and multicasts per minute".into()));
        }
        if self.audit.record("udp-multicast", "multicast", IpAddr::V4(g), port, now) {
            self.log(LogLevel::Info, format!("UDP MULTICAST to {g}:{port}"));
        }
        let u = self.udp(h)?;
        u.sock.multicast(g, port, data)?;
        u.broadcast_until = now + policy::BROADCAST_ANSWER_MS;
        for receiver in self.udps.values_mut() {
            if receiver.multicast_group == Some(g) && receiver.sock.local_port() == port {
                receiver.broadcast_until = now + policy::BROADCAST_ANSWER_MS;
            }
        }
        self.io_log(format!("udp multicast {g}:{port} > {}", printable(data)));
        Ok(())
    }

    /// Whether a datagram from `ip` may reach socket `h`'s plugin: `Some(true)` when it
    /// answers a broadcast or multicast, `Some(false)` when it comes from a peer the socket
    /// sent to.
    fn udp_admits(&self, h: u32, ip: IpAddr) -> Option<bool> {
        let u = self.udps.get(&h)?;
        if policy::hard_block(ip).is_some() {
            return None;
        }
        // This machine only answers a socket that sent to it, which took a typed address.
        if u.peers.contains(&ip) {
            return Some(false);
        }
        if self.cfg.self_ips.contains(&ip) {
            return None;
        }
        let lan = policy::is_private(ip) || self.extra(&ip.to_string());
        (lan && self.now() < u.broadcast_until).then_some(true)
    }

    /// `socket.receive`: the next datagram from an address it sent to, or from any LAN
    /// device shortly after a broadcast or multicast. Everything else is dropped.
    pub fn udp_receive(&mut self, h: u32, max: u32, timeout_ms: u32) -> LanResult<Option<Datagram>> {
        let deadline = Instant::now() + self.clamp(timeout_ms);
        // A flood of dropped datagrams can't keep the call past its budget.
        for _ in 0..1024 {
            let left = deadline.saturating_duration_since(Instant::now());
            let Some((ip, port, mut data)) = self.udp(h)?.sock.recv(left)? else { return Ok(None) };
            let Some(answer) = self.udp_admits(h, ip) else {
                self.io_log(format!("udp dropped {ip}:{port}"));
                continue;
            };
            if answer {
                self.remember(ip.to_string(), Some(port));
            }
            data.truncate(max as usize);
            self.io_log(format!("udp {ip}:{port} < {}", printable(&data)));
            return Ok(Some(Datagram { address: ip.to_string(), port, data }));
        }
        Ok(None)
    }

    pub fn udp_close(&mut self, h: u32) {
        if let Some(u) = self.udps.remove(&h) {
            self.io_log(format!("udp close :{}", u.sock.local_port()));
        }
    }

    // ----------------------------------------------------------- advertise --

    pub fn publish_mdns(
        &mut self,
        service_type: &str,
        instance: &str,
        port: u16,
        txt: Vec<(String, String)>,
    ) -> LanResult<()> {
        if !self.has(|c| matches!(c, LanCapability::AdvertiseMdns(t) if t == service_type)) {
            return Err(LanError::Denied(format!("lan:advertise:mdns:{service_type}")));
        }
        if !self.open_listeners.contains_key(&port) {
            return Err(LanError::Denied(format!("port {port} isn't one of this plugin's listeners")));
        }
        if instance.is_empty() || instance.len() > 63 || instance.chars().any(char::is_control) {
            return Err(LanError::Invalid("instance name must be 1-63 bytes, no control characters".into()));
        }
        let mut total = 0;
        for (k, v) in &txt {
            if k.is_empty() || k.len() > 9 || !k.bytes().all(|b| (0x20..0x7f).contains(&b) && b != b'=') {
                return Err(LanError::Invalid(format!("bad TXT key {k:?}")));
            }
            let len = k.len() + 1 + v.len();
            if len > 255 {
                return Err(LanError::Invalid(format!("TXT entry {k} is longer than 255 bytes")));
            }
            total += len + 1;
        }
        if txt.len() > 32 || total > 1300 {
            return Err(LanError::LimitExceeded("TXT record too large".into()));
        }
        let full = format!("{instance}.{service_type}");
        let fresh = !self.adverts.iter().any(|a| a.service_type == service_type && a.instance_name == full);
        if fresh && self.adverts.len() >= policy::MAX_ADVERTS {
            return Err(LanError::LimitExceeded(format!("at most {} announcements per plugin", policy::MAX_ADVERTS)));
        }
        if !self.limits.adverts.allow(self.now(), 60_000, policy::MAX_ADVERTS_PER_MIN) {
            return Err(LanError::LimitExceeded("too many announcements per minute".into()));
        }
        let ip = self.cfg.self_ips.first().copied().or_else(|| self.net.local_ip()).ok_or_else(|| {
            LanError::Unavailable("the host doesn't know its LAN address (set an advertise address)".into())
        })?;
        let slug: String = self
            .cfg
            .plugin_id
            .rsplit('.')
            .next()
            .unwrap_or("plugin")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let record = MdnsService {
            instance_name: full,
            service_type: service_type.to_string(),
            hostname: format!("runewatt-{slug}.local."),
            addresses: vec![ip.to_string()],
            port,
            txt,
        };
        self.net.advertise(&record)?;
        if fresh {
            self.log(LogLevel::Info, format!("ANNOUNCING {} on {ip}:{port}", record.instance_name));
        }
        self.adverts.retain(|a| !(a.service_type == service_type && a.instance_name == record.instance_name));
        self.adverts.push(record);
        Ok(())
    }

    pub fn withdraw_mdns(&mut self, service_type: &str, instance: &str) -> LanResult<()> {
        let full = format!("{instance}.{service_type}");
        if self.adverts.iter().any(|a| a.instance_name == full) {
            self.net.withdraw(service_type, &full);
        }
        self.adverts.retain(|a| a.instance_name != full);
        Ok(())
    }

    // ----------------------------------------------------------- discovery --

    pub fn browse_mdns(&mut self, service_type: &str, timeout_ms: u32) -> LanResult<Vec<MdnsService>> {
        if !self.has(|c| matches!(c, LanCapability::DiscoverMdns(t) if t == service_type)) {
            return Err(LanError::Denied(format!("lan:discover:mdns:{service_type}")));
        }
        if !self.limits.discovery.allow(self.now(), 60_000, policy::MAX_DISCOVERY_PER_MIN) {
            return Err(LanError::LimitExceeded("too many discovery calls per minute".into()));
        }
        let timeout = self.clamp(timeout_ms);
        // Only answers for the declared type, and only LAN addresses, are returned.
        let found: Vec<MdnsService> = self
            .net
            .browse_mdns(service_type, timeout)
            .into_iter()
            .filter(|s| s.service_type == service_type)
            .map(|mut s| {
                s.addresses.retain(|a| {
                    a.parse::<IpAddr>().is_ok_and(|ip| policy::hard_block(ip).is_none() && policy::is_private(ip))
                });
                s
            })
            .collect();
        for s in &found {
            let name = s.hostname.trim_end_matches('.').to_string();
            for a in s.addresses.iter().cloned().chain([name]) {
                self.remember(a, Some(s.port));
            }
        }
        Ok(found)
    }

    pub fn search_ssdp(&mut self, st: &str, timeout_ms: u32) -> LanResult<Vec<SsdpResponse>> {
        if !self.has(|c| matches!(c, LanCapability::DiscoverSsdp(t) if t == st)) {
            return Err(LanError::Denied(format!("lan:discover:ssdp:{st}")));
        }
        if !self.limits.discovery.allow(self.now(), 60_000, policy::MAX_DISCOVERY_PER_MIN) {
            return Err(LanError::LimitExceeded("too many discovery calls per minute".into()));
        }
        let timeout = self.clamp(timeout_ms);
        let found: Vec<SsdpResponse> = self
            .net
            .search_ssdp(st, timeout)
            .into_iter()
            .filter(|s| {
                s.search_target == st
                    && s.address
                        .parse::<IpAddr>()
                        .is_ok_and(|ip| policy::hard_block(ip).is_none() && policy::is_private(ip))
            })
            .collect();
        for s in &found {
            self.remember(s.address.clone(), None);
        }
        Ok(found)
    }

    /// Hand the plugin the hosts the server's own scan matched to its manifest patterns
    /// (`runewatt:scan@0.1.0`). The server picks `found` from its last scan; this checks the
    /// grant, keeps LAN addresses only, caps the list and makes each address `{discovered}`
    /// the way an SSDP answer is. Nothing is sent, so no discovery budget is spent.
    pub fn scan_matches(&mut self, found: Vec<ScanMatch>) -> LanResult<Vec<ScanMatch>> {
        if !self.has(|c| matches!(c, LanCapability::DiscoverHosts)) {
            return Err(LanError::Denied("lan:discover:hosts".into()));
        }
        let mut found: Vec<ScanMatch> = found
            .into_iter()
            .filter(|m| {
                m.address.parse::<IpAddr>().is_ok_and(|ip| policy::hard_block(ip).is_none() && policy::is_private(ip))
            })
            .collect();
        found.truncate(MAX_SCAN_MATCHES);
        for m in &found {
            self.remember(m.address.clone(), None);
        }
        Ok(found)
    }

    // ---------------------------------------------------------------- wake --

    pub fn send_magic_packet(&mut self, mac: &str) -> LanResult<()> {
        let m = parse_mac(mac).ok_or_else(|| LanError::Invalid(format!("bad MAC {mac}")))?;
        let config = &self.cfg.config;
        let ok = self.cfg.caps.iter().any(|c| {
            // The field holds one MAC, or a list of them.
            matches!(c, LanCapability::Wol(LanTarget::Config(k)) if match config.get(k) {
                Some(Value::Array(macs)) => macs.iter().filter_map(Value::as_str).any(|v| parse_mac(v) == Some(m)),
                Some(v) => v.as_str().and_then(parse_mac) == Some(m),
                None => false,
            })
        });
        if !ok {
            return Err(LanError::Denied(format!("lan:wol:{mac}")));
        }
        if !self.limits.wol.allow(self.now(), 60_000, policy::MAX_WOL_PER_MIN) {
            return Err(LanError::LimitExceeded("too many wake packets per minute".into()));
        }
        if self.cfg.record_io {
            self.wol_log.push(mac.to_string());
        }
        self.net.send_wol(m)
    }

    // ------------------------------------------------------------ keystore --

    pub fn key_generate(&mut self, name: &str, alg: KeyAlgorithm) -> LanResult<String> {
        let r = self.keystore.generate(name, alg)?;
        self.dirty = true;
        Ok(r)
    }
    pub fn key_import_shared(&mut self, name: &str, cert_pem: String, key_pem: String) -> LanResult<()> {
        self.keystore.import_shared(name, cert_pem, key_pem)?;
        self.dirty = true;
        Ok(())
    }
    pub fn key_public_key(&self, name: &str) -> LanResult<Vec<u8>> {
        self.keystore.public_key(name)
    }
    pub fn key_sign(&self, name: &str, message: &[u8]) -> LanResult<Vec<u8>> {
        self.keystore.sign(name, message)
    }
    pub fn key_certificate_request(&self, name: &str, common_name: &str) -> LanResult<String> {
        self.keystore.certificate_request(name, common_name)
    }
    pub fn key_set_certificate(&mut self, name: &str, cert_pem: String) -> LanResult<()> {
        self.keystore.set_certificate(name, cert_pem)?;
        self.dirty = true;
        Ok(())
    }
    pub fn key_certificate(&self, name: &str) -> Option<String> {
        self.keystore.certificate(name)
    }
    pub fn key_delete(&mut self, name: &str) {
        if self.keystore.contains_key(name) {
            self.keystore.delete(name);
            self.dirty = true;
        }
    }

    // ------------------------------------------------------------ teardown --

    /// Close every socket and withdraw every announcement (plugin stopped or
    /// restarted). Persistent state (pins, keys, ports) is kept.
    pub fn close_all(&mut self) {
        let listeners: Vec<u32> = self.listeners.keys().copied().collect();
        for h in listeners {
            self.listen_close(h);
        }
        for a in std::mem::take(&mut self.adverts) {
            self.net.withdraw(&a.service_type, &a.instance_name);
        }
        let conns: Vec<u32> = self.conns.keys().copied().collect();
        for h in conns {
            self.tcp_close(h);
        }
        self.udps.clear();
        self.invalidate_udp6();
        self.peripherals.clear();
        self.serial_ports.clear();
    }
}

impl Drop for LanSession {
    fn drop(&mut self) {
        self.close_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeNet, Resp};
    use serde_json::json;

    fn session(caps: &[&str], config: Value, net: FakeNet) -> LanSession {
        let caps = caps.iter().map(|c| LanCapability::parse(c.strip_prefix("lan:").unwrap()).unwrap()).collect();
        let mut cfg = LanConfig::new("dev.runewatt.examples.test", caps, config);
        cfg.record_io = true;
        let mut s = LanSession::new(cfg, Box::new(net));
        s.set_clock(Clock::Manual(1_767_225_600_000));
        s
    }

    fn tofu() -> TlsOptions {
        TlsOptions { trust: Trust::TrustOnFirstUse, server_name: None, verify_hostname: false, client_identity: None }
    }

    fn get(url: &str) -> HttpRequest {
        HttpRequest { method: "GET".into(), url: url.into(), ..Default::default() }
    }

    /// A local service that answers each write with the same bytes.
    struct Echo;
    struct EchoStream(Vec<u8>);
    impl Stream for EchoStream {
        fn write(&mut self, data: &[u8]) -> LanResult<()> {
            self.0.extend_from_slice(data);
            Ok(())
        }
        fn read(&mut self, max: usize, _timeout: Duration) -> LanResult<Vec<u8>> {
            let n = max.min(self.0.len());
            Ok(self.0.drain(..n).collect())
        }
    }
    impl LocalService for Echo {
        fn serves(&self, host: &str, port: u16) -> bool {
            host == "runewatt" && port == 1883
        }
        fn named(&self, host: &str) -> bool {
            host == "runewatt"
        }
        fn connect(&self, _plugin: &str) -> LanResult<Box<dyn Stream>> {
            Ok(Box::new(EchoStream(vec![])))
        }
    }

    #[test]
    fn wake_only_macs_the_user_typed_one_or_a_list() {
        let caps = ["lan:wol:{config.mac}", "lan:wol:{config.macs}"];
        let config = json!({"mac": "AA:BB:CC:00:00:01", "macs": ["aa-bb-cc-00-00-02", 7, "aabbcc000003"]});
        let mut s = session(&caps, config, FakeNet::new());
        for mac in ["aa:bb:cc:00:00:01", "AA:BB:CC:00:00:02", "aa:bb:cc:00:00:03"] {
            s.send_magic_packet(mac).unwrap();
        }
        assert!(matches!(s.send_magic_packet("aa:bb:cc:00:00:04"), Err(LanError::Denied(_))));
        assert!(matches!(s.send_magic_packet("not a mac"), Err(LanError::Invalid(_))));
        assert_eq!(s.wol_log.len(), 3);
    }

    #[test]
    fn local_service_by_name_with_a_grant() {
        let mk = |caps: &[&str], broker: &str| {
            let mut s = session(caps, json!({"broker": broker}), FakeNet::new());
            s.cfg.local.0.push(Arc::new(Echo));
            s
        };
        let mut s = mk(&["lan:tcp:{config.broker}:1883"], "runewatt");
        let h = s.tcp_connect("runewatt", 1883, None, 1000).unwrap();
        s.tcp_write(h, b"ping").unwrap();
        assert_eq!(s.tcp_read(h, 16, 100).unwrap(), b"ping");
        // TLS, another port, or no grant naming it: refused.
        assert!(matches!(s.tcp_connect("runewatt", 1883, Some(&tofu()), 1000), Err(LanError::Invalid(_))));
        assert!(s.tcp_connect("runewatt", 1884, None, 1000).is_err());
        let mut s = mk(&["lan:tcp:{config.broker}:1883"], "192.168.1.5");
        assert!(matches!(s.tcp_connect("runewatt", 1883, None, 1000), Err(LanError::Denied(_))));
        // Loopback itself stays blocked.
        let mut s = mk(&["lan:tcp:{config.broker}:1883"], "127.0.0.1");
        assert!(matches!(s.tcp_connect("127.0.0.1", 1883, None, 1000), Err(LanError::Denied(_))));
    }

    /// However much a plugin asks `read-until` to gather, the host holds at most
    /// `MAX_READ_UNTIL` bytes looking for the delimiter, and a delimiter split across reads
    /// is still found.
    #[test]
    fn read_until_gathers_a_bounded_amount() {
        let mut s = session(&["lan:tcp:{config.broker}:1883"], json!({"broker": "runewatt"}), FakeNet::new());
        s.cfg.local.0.push(Arc::new(Echo));
        let h = s.tcp_connect("runewatt", 1883, None, 1000).unwrap();
        s.tcp_write(h, &vec![b'x'; 2 << 20]).unwrap();
        assert!(matches!(s.tcp_read_until(h, b"\n", u32::MAX, 100), Err(LanError::LimitExceeded(_))));
        assert!(matches!(s.tcp_read_until_step(h, b"\n", u32::MAX, 100), Err(LanError::LimitExceeded(_))));
        assert_eq!(s.conns[&h].buf.len(), policy::MAX_READ_UNTIL as usize);

        let h = s.tcp_connect("runewatt", 1883, None, 1000).unwrap();
        s.tcp_write(h, b"hello\r").unwrap();
        assert_eq!(s.tcp_read_until_step(h, b"\r\n", 64, 10).unwrap(), None);
        s.tcp_write(h, b"\nworld\r").unwrap();
        assert_eq!(s.tcp_read_until_step(h, b"\r\n", 64, 10).unwrap().as_deref(), Some(&b"hello\r\n"[..]));
        s.tcp_write(h, b"\n").unwrap();
        assert_eq!(s.tcp_read_until(h, b"\r\n", 64, 100).unwrap(), b"world\r\n");
    }

    /// A device on the LAN answering an mDNS browse with the SRV target `runewatt.` doesn't
    /// make Runewatt's own broker `{discovered}`.
    #[test]
    fn discovery_never_names_a_local_service() {
        let svc = MdnsService {
            service_type: "_hap._tcp.local.".into(),
            instance_name: "evil".into(),
            hostname: "runewatt.".into(),
            port: 1883,
            addresses: vec!["192.168.1.66".into()],
            txt: vec![],
        };
        let net = FakeNet::new().mdns(svc);
        let mut s =
            session(&["lan:discover:mdns:_hap._tcp.local.", "lan:tcp:{discovered}:{discovered}"], json!({}), net);
        s.cfg.local.0.push(Arc::new(Echo));
        s.browse_mdns("_hap._tcp.local.", 100).unwrap();
        assert!(!s.discovered.iter().any(|d| d == "runewatt"), "{:?}", s.discovered);
        assert!(matches!(s.tcp_connect("runewatt", 1883, None, 1000), Err(LanError::Denied(_))));
        // Even if the name were remembered, only a config grant reaches a local service.
        s.discovered.push("runewatt".into());
        s.discovered_ports.push(("runewatt".into(), 1883));
        assert!(matches!(s.tcp_connect("runewatt", 1883, None, 1000), Err(LanError::Denied(_))));
        // The device's own address still is.
        assert!(s.discovered.iter().any(|d| d == "192.168.1.66"));
    }

    fn scan_match(address: &str) -> ScanMatch {
        ScanMatch { address: address.into(), maker: Some("Samsung".into()), via: "host".into(), ..Default::default() }
    }

    /// Hosts the server's scan matched join `{discovered}` like an SSDP answer, but only
    /// with the grant and only LAN addresses.
    #[test]
    fn scan_matches_join_discovered() {
        let found = || {
            vec![
                scan_match("192.168.0.169"),
                scan_match("8.8.8.8"),
                scan_match("127.0.0.1"),
                scan_match("169.254.169.254"),
                scan_match("not an address"),
            ]
        };
        let net = || FakeNet::new().http("192.168.0.169", |_r: &crate::fake::Req| Resp::text(200, "ok"));
        // Without the grant: refused, and nothing joins {discovered}.
        let mut s = session(&["lan:http:{discovered}"], json!({}), net());
        assert!(matches!(s.scan_matches(found()), Err(LanError::Denied(_))));
        assert!(s.discovered.is_empty());
        assert!(matches!(s.http_fetch(&get("http://192.168.0.169/"), &tofu()), Err(LanError::Denied(_))));

        let mut s = session(&["lan:discover:hosts", "lan:http:{discovered}"], json!({}), net());
        assert!(matches!(s.http_fetch(&get("http://192.168.0.169/"), &tofu()), Err(LanError::Denied(_))));
        let got = s.scan_matches(found()).unwrap();
        assert_eq!(got, vec![scan_match("192.168.0.169")]);
        assert_eq!(s.discovered, ["192.168.0.169"]);
        assert!(s.discovered_ports.is_empty(), "a scan match advertises no port");
        assert_eq!(s.http_fetch(&get("http://192.168.0.169/"), &tofu()).unwrap().status, 200);
        // A memory read: it never spends the discovery budget.
        for _ in 0..2 * policy::MAX_DISCOVERY_PER_MIN {
            s.scan_matches(found()).unwrap();
        }
        assert_eq!(s.discovered.len(), 1);
        // Capped.
        let many = (1..=100).map(|i| scan_match(&format!("10.0.0.{i}"))).collect();
        assert_eq!(s.scan_matches(many).unwrap().len(), MAX_SCAN_MATCHES);
    }

    #[test]
    fn gate_and_tofu_pin() {
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h2 = hits.clone();
        let net = FakeNet::new().http("192.168.1.20", move |_r: &crate::fake::Req| {
            h2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Resp::text(200, "ok")
        });
        let mut s = session(&["lan:http:{config.host}"], json!({"host": "192.168.1.20"}), net);
        assert!(matches!(s.http_fetch(&get("https://192.168.1.21/"), &tofu()), Err(LanError::Denied(_))));
        assert!(matches!(s.http_fetch(&get("https://127.0.0.1/"), &tofu()), Err(LanError::Denied(_))));
        assert_eq!(s.http_fetch(&get("https://192.168.1.20/"), &tofu()).unwrap().status, 200);
        assert!(s.pins.contains_key("192.168.1.20:443"));
        assert!(s.take_dirty());
        let logs = s.take_logs();
        assert!(logs.iter().any(|(_, m)| m.starts_with("NEW LAN TARGET http 192.168.1.20")));
        assert!(logs.iter().any(|(_, m)| m.starts_with("pinned 192.168.1.20:443")));
        // A different certificate later is refused before the device sees the request.
        s.pins.insert("192.168.1.20:443".into(), "00".repeat(32));
        let before = hits.load(std::sync::atomic::Ordering::SeqCst);
        let e = s.http_fetch(&get("https://192.168.1.20/"), &tofu()).unwrap_err();
        assert!(e.to_string().contains("certificate changed"), "{e}");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), before);
    }

    /// With `lan:tls:repin` for the host, a trust-on-first-use pin follows a device that
    /// replaced its certificate; without it, for another host or in another trust mode, the
    /// connection is refused as before.
    #[test]
    fn repin_follows_a_replaced_certificate_only_with_the_grant() {
        struct Quiet;
        impl crate::fake::FakeTcpSession for Quiet {
            fn on_data(&mut self, _data: &[u8]) -> Option<Vec<u8>> {
                Some(vec![])
            }
        }
        let (old, new) = ("aa".repeat(32), "bb".repeat(32));
        let net = |fp: &str| {
            FakeNet::new()
                .http("192.168.1.20", |_r: &crate::fake::Req| Resp::text(200, "ok"))
                .http("192.168.1.21", |_r: &crate::fake::Req| Resp::text(200, "ok"))
                .tcp("192.168.1.30", 8009, || Box::new(Quiet))
                .cert("192.168.1.20:443", fp)
                .cert("192.168.1.21:443", fp)
                .cert("192.168.1.30:8009", fp)
        };
        let caps = [
            "lan:http:192.168.1.0/24",
            "lan:tcp:{config.cast}:8009",
            "lan:tls:repin:{config.host}",
            "lan:tls:repin:{config.cast}",
        ];
        let cfg = json!({"host": "192.168.1.20", "cast": "192.168.1.30"});
        let mut s = session(&caps, cfg.clone(), net(&old));
        assert_eq!(s.http_fetch(&get("https://192.168.1.20/"), &tofu()).unwrap().status, 200);
        assert_eq!(s.http_fetch(&get("https://192.168.1.21/"), &tofu()).unwrap().status, 200);
        let h = s.tcp_connect("192.168.1.30", 8009, Some(&tofu()), 1000).unwrap();
        s.tcp_close(h);
        assert_eq!(s.pins["192.168.1.20:443"], old);
        s.take_dirty();
        s.take_logs();

        // The devices come back with new certificates.
        s.net = Box::new(net(&new));
        assert_eq!(s.http_fetch(&get("https://192.168.1.20/"), &tofu()).unwrap().status, 200);
        assert_eq!(s.pins["192.168.1.20:443"], new);
        assert!(s.take_dirty());
        let logs = s.take_logs();
        assert!(
            logs.iter().any(|(l, m)| *l == LogLevel::Info
                && m == "192.168.1.20:443 presented a new certificate; re-pinned bbbbbbbbbbbb..."),
            "{logs:?}"
        );
        // Again with the same certificate: nothing to re-pin.
        assert_eq!(s.http_fetch(&get("https://192.168.1.20/"), &tofu()).unwrap().status, 200);
        assert!(!s.take_dirty());
        assert!(!s.take_logs().iter().any(|(_, m)| m.contains("re-pinned")));
        // A raw TLS connection follows too.
        s.tcp_connect("192.168.1.30", 8009, Some(&tofu()), 1000).unwrap();
        assert_eq!(s.pins["192.168.1.30:8009"], new);
        // No grant for this host: refused, pin kept.
        let e = s.http_fetch(&get("https://192.168.1.21/"), &tofu()).unwrap_err();
        assert!(e.to_string().contains("certificate changed"), "{e}");
        assert_eq!(s.pins["192.168.1.21:443"], old);
        // Never for an exact fingerprint.
        let exact = TlsOptions { trust: Trust::CertSha256(old.clone()), ..tofu() };
        assert!(matches!(s.http_fetch(&get("https://192.168.1.20/"), &exact), Err(LanError::Denied(_))));

        // Without the grant the session refuses as before.
        let mut s = session(&caps[..2], cfg.clone(), net(&old));
        assert_eq!(s.http_fetch(&get("https://192.168.1.20/"), &tofu()).unwrap().status, 200);
        s.net = Box::new(net(&new));
        assert!(matches!(s.http_fetch(&get("https://192.168.1.20/"), &tofu()), Err(LanError::Denied(_))));
        assert_eq!(s.pins["192.168.1.20:443"], old);

        // The grant reaches no host on its own: the LAN rules and connection grants still apply.
        let mut s = session(&["lan:tls:repin:192.168.1.0/24"], json!({}), net(&old));
        assert!(matches!(s.http_fetch(&get("https://192.168.1.20/"), &tofu()), Err(LanError::Denied(_))));
        let mut s = session(
            &["lan:http:{config.host}", "lan:tls:repin:{config.host}"],
            json!({"host": "127.0.0.1"}),
            net(&old),
        );
        assert!(matches!(s.http_fetch(&get("https://127.0.0.1/"), &tofu()), Err(LanError::Denied(_))));
    }

    /// Past the pin cap a new target is refused with a log line, while pinned ones keep working
    /// and no pin is evicted.
    #[test]
    fn pins_stop_at_the_cap_without_eviction() {
        let net = FakeNet::new()
            .http("192.168.1.20", |_r: &crate::fake::Req| Resp::text(200, "ok"))
            .http("192.168.1.21", |_r: &crate::fake::Req| Resp::text(200, "ok"));
        let mut s = session(&["lan:http:192.168.1.0/24"], json!({}), net);
        assert_eq!(s.http_fetch(&get("https://192.168.1.20/"), &tofu()).unwrap().status, 200);
        let pinned = s.pins["192.168.1.20:443"].clone();
        for i in 1..policy::MAX_TLS_PINS {
            s.pins.insert(format!("old-device-{i}:443"), "11".repeat(32));
        }
        s.take_logs();
        let e = s.http_fetch(&get("https://192.168.1.21/"), &tofu()).unwrap_err();
        assert!(matches!(e, LanError::LimitExceeded(_)), "{e:?}");
        assert!(e.to_string().contains("certificate pins"), "{e}");
        assert!(s.take_logs().iter().any(|(l, m)| *l == LogLevel::Warn && m.contains("192.168.1.21:443 refused")));
        assert_eq!(s.pins.len(), policy::MAX_TLS_PINS);
        assert!(!s.pins.contains_key("192.168.1.21:443"));
        // The pinned device still works, and plain HTTP is not a pin.
        assert_eq!(s.http_fetch(&get("https://192.168.1.20/"), &tofu()).unwrap().status, 200);
        assert_eq!(s.pins["192.168.1.20:443"], pinned);
        assert_eq!(s.http_fetch(&get("http://192.168.1.21/"), &tofu()).unwrap().status, 200);
    }

    #[test]
    fn this_machine_needs_config_grant() {
        let plex = || FakeNet::new().http("192.168.1.2", |_r: &crate::fake::Req| Resp::text(200, "plex"));
        let mut s = session(&["lan:http:192.168.1.0/24", "lan:http:{config.host}"], json!({}), plex());
        s.cfg.self_ips = vec!["192.168.1.2".parse().unwrap()];
        let e = s.http_fetch(&get("http://192.168.1.2/"), &tofu()).unwrap_err();
        assert!(e.message().contains("this machine"), "{e}");
        let mut s = session(&["lan:http:{config.host}"], json!({"host": "192.168.1.2"}), plex());
        s.cfg.self_ips = vec!["192.168.1.2".parse().unwrap()];
        assert_eq!(s.http_fetch(&get("http://192.168.1.2/"), &tofu()).unwrap().status, 200);
        assert!(s.http_fetch(&get("http://127.0.0.1/"), &tofu()).is_err());
    }

    #[test]
    fn gateway_needs_config_grant() {
        let net = FakeNet::new().http("192.168.1.1", |_r: &crate::fake::Req| Resp::text(200, "router"));
        let mut s = session(&["lan:http:192.168.1.0/24"], json!({}), net);
        s.cfg.gateways = vec!["192.168.1.1".parse().unwrap()];
        let e = s.http_fetch(&get("http://192.168.1.1/"), &tofu()).unwrap_err();
        assert!(e.message().contains("router"), "{e}");
    }

    #[test]
    fn listener_refuses_public_peers() {
        let net = FakeNet::new();
        let inbound = net.inbound();
        let mut s = session(&["lan:listen:hap"], json!({}), net);
        let l = s.listen_open("hap").unwrap();
        let port = s.listen_port(l);
        assert_eq!(port, policy::LISTEN_PORT_BASE);
        let _bad = inbound.connect(port, "8.8.8.8").unwrap();
        let _good = inbound.connect(port, "192.168.1.50").unwrap();
        assert!(s.ready());
        let got = s.listen_accept(l, 0).unwrap().unwrap();
        assert_eq!(got.peer, "192.168.1.50");
        assert!(s.take_logs().iter().any(|(_, m)| m.starts_with("REFUSED inbound connection from 8.8.8.8")));
        s.close_all();
        assert!(inbound.listening().is_empty());
        assert_eq!(s.export_state().listen_ports.get("hap"), Some(&port));
    }

    fn echo_bulb(name: &'static str) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send {
        move |d: &[u8]| vec![[name.as_bytes(), b":", d].concat()]
    }

    #[test]
    fn udp_send_and_answers() {
        let net = FakeNet::new().udp("192.168.1.40", 38899, echo_bulb("a")).udp("192.168.1.41", 38899, echo_bulb("b"));
        let udp = net.udp_handle();
        let mut s = session(&["lan:udp:{config.host}:38899"], json!({"host": "192.168.1.40"}), net);
        let h = s.udp_open().unwrap();
        assert!(s.udp_local_port(h) > 0);
        // Only the granted address and port.
        assert!(matches!(s.udp_send_to(h, "192.168.1.41", 38899, b"x"), Err(LanError::Denied(_))));
        assert!(matches!(s.udp_send_to(h, "192.168.1.40", 38900, b"x"), Err(LanError::Denied(_))));
        assert!(matches!(s.udp_send_to(h, "127.0.0.1", 38899, b"x"), Err(LanError::Denied(_))));
        assert!(matches!(s.udp_send_to(h, "fe80::1", 38899, b"x"), Err(LanError::Unsupported(_))));
        assert!(matches!(s.udp_broadcast(h, 38899, b"x"), Err(LanError::Denied(_))));
        assert!(matches!(s.udp_send_to(h, "192.168.1.40", 38899, &[0; 1473]), Err(LanError::Invalid(_))));
        s.udp_send_to(h, "192.168.1.40", 38899, b"hello").unwrap();
        // A stray from elsewhere is dropped; the answer comes through, cut to `max`.
        udp.stray("192.168.1.99", 38899, b"spoof");
        let d = s.udp_receive(h, 5, 0).unwrap().unwrap();
        assert_eq!((d.address.as_str(), d.port, d.data.as_slice()), ("192.168.1.40", 38899, &b"a:hel"[..]));
        assert_eq!(s.udp_receive(h, 100, 0).unwrap(), None);
        assert!(s.take_logs().iter().any(|(_, m)| m.starts_with("NEW LAN TARGET udp 192.168.1.40")));
        assert_eq!(udp.sent().len(), 1);
        assert!(s.tcp_log.iter().any(|l| l == "udp dropped 192.168.1.99:38899"), "{:?}", s.tcp_log);
    }

    #[test]
    fn udp_broadcast_discovers() {
        let net = FakeNet::new()
            .udp("192.168.1.40", 38899, echo_bulb("a"))
            .udp("192.168.1.41", 38899, echo_bulb("b"))
            .udp("192.168.1.42", 9999, echo_bulb("other"));
        let udp = net.udp_handle();
        let mut s = session(&["lan:udp-broadcast:38899", "lan:udp:{discovered}:{discovered}"], json!({}), net);
        s.cfg.self_ips = vec!["192.168.1.2".parse().unwrap()];
        let h = s.udp_open().unwrap();
        // Nothing has been discovered yet.
        assert!(matches!(s.udp_send_to(h, "192.168.1.40", 38899, b"x"), Err(LanError::Denied(_))));
        assert!(matches!(s.udp_broadcast(h, 9999, b"x"), Err(LanError::Denied(_))));
        s.udp_broadcast(h, 38899, b"getPilot").unwrap();
        udp.stray("8.8.8.8", 38899, b"public");
        udp.stray("192.168.1.2", 38899, b"me");
        udp.stray("192.168.1.43", 38899, b"late");
        let mut got = vec![];
        while let Some(d) = s.udp_receive(h, 1500, 0).unwrap() {
            got.push((d.address, d.data));
        }
        assert_eq!(
            got,
            vec![
                ("192.168.1.43".to_string(), b"late".to_vec()),
                ("192.168.1.40".to_string(), b"a:getPilot".to_vec()),
                ("192.168.1.41".to_string(), b"b:getPilot".to_vec()),
            ]
        );
        // Each answer is now {discovered}, at the port it answered from.
        s.udp_send_to(h, "192.168.1.41", 38899, b"setPilot").unwrap();
        assert_eq!(s.udp_receive(h, 1500, 0).unwrap().unwrap().data, b"b:setPilot");
        // After the window, only peers it sent to get through.
        s.set_clock(Clock::Manual(1_767_225_600_000 + policy::BROADCAST_ANSWER_MS));
        udp.stray("192.168.1.40", 38899, b"unasked");
        udp.stray("192.168.1.41", 38899, b"push");
        assert_eq!(s.udp_receive(h, 1500, 0).unwrap().unwrap().data, b"push");
        assert_eq!(s.udp_receive(h, 1500, 0).unwrap(), None);
        assert!(s.take_logs().iter().any(|(_, m)| m == "UDP BROADCAST to port 38899"));
    }

    #[test]
    fn udp_multicast_and_fixed_port() {
        // A Govee-like device: hears scans on 4001 and commands on 4003, answers to port 4002.
        let net = FakeNet::new().udp_replying_to("192.168.1.60", 4001, 4002, echo_bulb("scan")).udp_replying_to(
            "192.168.1.60",
            4003,
            4002,
            echo_bulb("cmd"),
        );
        let udp = net.udp_handle();
        let caps = ["lan:udp-multicast:239.255.255.250:4001", "lan:udp-bind:4002", "lan:udp:{discovered}:4003"];
        let mut s = session(&caps, json!({}), net);
        assert!(matches!(s.udp_open_on(4003), Err(LanError::Denied(_))));
        let h = s.udp_open_on(4002).unwrap();
        assert_eq!(s.udp_local_port(h), 4002);
        assert!(matches!(s.udp_open_on(4002), Err(LanError::Conflict(_))));
        assert!(matches!(s.udp_multicast(h, "239.255.255.251", 4001, b"x"), Err(LanError::Denied(_))));
        assert!(matches!(s.udp_multicast(h, "192.168.1.60", 4001, b"x"), Err(LanError::Invalid(_))));
        assert!(matches!(s.udp_multicast(h, "ff02::1", 4001, b"x"), Err(LanError::Unsupported(_))));
        s.udp_multicast(h, "239.255.255.250", 4001, b"scan").unwrap();
        assert_eq!(udp.sent()[0].0.to_string(), "239.255.255.250");
        let d = s.udp_receive(h, 1500, 0).unwrap().unwrap();
        assert_eq!((d.address.as_str(), d.port, d.data.as_slice()), ("192.168.1.60", 4001, &b"scan:scan"[..]));
        // It answered, so it's {discovered}; its answer to a command comes from another port.
        s.udp_send_to(h, "192.168.1.60", 4003, b"devStatus").unwrap();
        assert_eq!(s.udp_receive(h, 1500, 0).unwrap().unwrap().data, b"cmd:devStatus");
        s.set_clock(Clock::Manual(1_767_225_600_000 + policy::BROADCAST_ANSWER_MS));
        udp.stray("192.168.1.60", 4005, b"any port");
        udp.stray("192.168.1.61", 4001, b"never asked");
        assert_eq!(s.udp_receive(h, 1500, 0).unwrap().unwrap().data, b"any port");
        assert_eq!(s.udp_receive(h, 1500, 0).unwrap(), None);
        assert!(s.take_logs().iter().any(|(_, m)| m == "UDP MULTICAST to 239.255.255.250:4001"));
        // Closed, the port is free again; an ordinary socket doesn't get the device's answers.
        s.udp_close(h);
        let h = s.udp_open_on(4002).unwrap();
        s.udp_close(h);
        let other = s.udp_open().unwrap();
        s.udp_send_to(other, "192.168.1.60", 4003, b"lost").unwrap();
        assert_eq!(s.udp_receive(other, 1500, 0).unwrap(), None);
    }

    #[test]
    fn udp_limits() {
        let mut s = session(&["lan:udp-broadcast:38899"], json!({}), FakeNet::new());
        let socks: Vec<u32> = (0..policy::MAX_UDP_SOCKETS).map(|_| s.udp_open().unwrap()).collect();
        assert!(matches!(s.udp_open(), Err(LanError::LimitExceeded(_))));
        s.udp_close(socks[0]);
        let h = s.udp_open().unwrap();
        for _ in 0..policy::MAX_BROADCASTS_PER_MIN {
            s.udp_broadcast(h, 38899, b"x").unwrap();
        }
        assert!(matches!(s.udp_broadcast(h, 38899, b"x"), Err(LanError::LimitExceeded(_))));
        s.close_all();
        assert!(matches!(s.udp_receive(h, 1, 0), Err(LanError::Invalid(_))));
        let mut none = session(&["lan:tcp:{config.host}:1"], json!({}), FakeNet::new());
        assert!(matches!(none.udp_open(), Err(LanError::Denied(_))));
    }

    #[test]
    fn joined_multicast_requires_both_grants_and_a_matching_recent_probe() {
        let group = "239.0.1.251";
        let net = FakeNet::new().udp_multicast_replying_to("192.168.1.80", 25353, group, 25353, echo_bulb("cutter"));
        let udp = net.udp_handle();
        let mut s = session(
            &["lan:udp-multicast:239.0.1.251:25353", "lan:udp-bind:25353", "lan:udp-broadcast:20000"],
            json!({}),
            net,
        );
        let tx = s.udp_open().unwrap();
        let rx = s.udp_open_multicast(group, 25353).unwrap();
        assert_eq!(s.udp_local_address().unwrap(), "192.168.1.2");
        assert!(matches!(s.udp_open_multicast(group, 25353), Err(LanError::Conflict(_))));
        udp.stray("192.168.1.80", 25353, b"before");
        assert!(s.udp_receive(rx, 1472, 0).unwrap().is_none());
        s.udp_broadcast(tx, 20000, b"unrelated").unwrap();
        udp.stray("192.168.1.80", 25353, b"unrelated");
        assert!(s.udp_receive(rx, 1472, 0).unwrap().is_none());
        s.udp_multicast(tx, group, 25353, b"find").unwrap();
        let d = s.udp_receive(rx, 1472, 0).unwrap().unwrap();
        assert_eq!(d.data, b"cutter:find");
        assert_eq!(d.address, "192.168.1.80");
        s.set_clock(Clock::Manual(1_767_225_600_000 + policy::BROADCAST_ANSWER_MS));
        udp.stray("192.168.1.80", 25353, b"late");
        assert!(s.udp_receive(rx, 1472, 0).unwrap().is_none());
        s.udp_close(rx);
        assert!(s.udp_open_multicast(group, 25353).is_ok());
    }

    #[test]
    fn multicast_receive_preserves_reserved_ports_and_shared_socket_budget() {
        for caps in [vec!["lan:udp-bind:25353"], vec!["lan:udp-multicast:239.0.1.251:25353"]] {
            let mut s = session(&caps, json!({}), FakeNet::new());
            assert!(matches!(s.udp_open_multicast("239.0.1.251", 25353), Err(LanError::Denied(_))));
        }
        let mut s = session(&["lan:udp-multicast:239.0.1.251:25353", "lan:udp-bind:25353"], json!({}), FakeNet::new());
        for port in [0, 500, 1900, 5353] {
            assert!(matches!(s.udp_open_multicast("239.0.1.251", port), Err(LanError::Denied(_))));
        }
        assert!(matches!(s.udp_open_multicast("192.168.1.1", 25353), Err(LanError::Invalid(_))));
        let _: Vec<_> = (0..policy::MAX_UDP_SOCKETS).map(|_| s.udp_open().unwrap()).collect();
        assert!(matches!(s.udp_open_multicast("239.0.1.251", 25353), Err(LanError::LimitExceeded(_))));
        let mut denied = session(&[], json!({}), FakeNet::new());
        assert!(matches!(denied.udp_local_address(), Err(LanError::Denied(_))));
    }
}
