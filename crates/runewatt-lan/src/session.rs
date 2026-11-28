//! One plugin instance's runewatt:lan state, and the single place every LAN
//! call is checked: grants, the LAN safety rules, rate limits, audit, TLS
//! pins, keystore and the plugin's open sockets.
//!
//! Hosts forward each WIT call to the method of the same name and convert
//! the result; resources are plain `u32` handles here.

use crate::keystore::Keystore;
use crate::net::{Acceptor, Network, PeerFingerprint, PinCheck, Stream, parse_mac, url_host, url_port};
use crate::policy::{self, Audit, Limits};
use crate::types::*;
use runewatt_pkg::lan::{LanCapability, LanTarget};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Upper bound on any single blocking LAN call.
pub const MAX_IO_TIMEOUT_MS: u32 = 15_000;
/// Discovery answers remembered per plugin (for `{discovered}` grants).
const MAX_DISCOVERED: usize = 1024;
const MAX_IO_LOG: usize = 10_000;

/// Fixed facts about the plugin and the machine, set when the session starts.
#[derive(Debug, Clone)]
pub struct LanConfig {
    pub plugin_id: String,
    /// The plugin's granted (not revoked) LAN capabilities.
    pub caps: Vec<LanCapability>,
    /// The plugin's config object (for `{config.<key>}` targets).
    pub config: Value,
    /// This machine's addresses: never reachable.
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
}

impl LanConfig {
    pub fn new(plugin_id: impl Into<String>, caps: Vec<LanCapability>, config: Value) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            caps,
            config,
            self_ips: vec![],
            gateways: vec![],
            extra_lan: vec![],
            listen_port_base: policy::LISTEN_PORT_BASE,
            max_io_timeout_ms: MAX_IO_TIMEOUT_MS,
            record_io: false,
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
    next_handle: u32,
    dirty: bool,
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
            if self.cfg.self_ips.contains(a) {
                return Err(LanError::Denied(format!("{host} -> {a}: this machine is never reachable")));
            }
            if !policy::is_private(*a) && !self.extra(&a.to_string()) {
                return Err(LanError::Denied(format!("{host} -> {a} is not a LAN address; runewatt:lan is LAN-only")));
            }
        }
        let ip_s = ip.to_string();
        let config = &self.cfg.config;
        let matching: Vec<&LanTarget> = self
            .cfg
            .caps
            .iter()
            .filter_map(|c| match (kind, c) {
                ("http", LanCapability::Http(t)) => Some(t),
                ("tcp", LanCapability::Tcp(t, p))
                    if p.matches(port, host, config, &self.discovered_ports)
                        || p.matches(port, &ip_s, config, &self.discovered_ports) =>
                {
                    Some(t)
                }
                _ => None,
            })
            .filter(|t| t.matches(host, config, &self.discovered) || t.matches(&ip_s, config, &self.discovered))
            .collect();
        if matching.is_empty() {
            return Err(LanError::Denied(if kind == "tcp" {
                format!("lan:tcp:{host}:{port}")
            } else {
                format!("lan:http:{host}")
            }));
        }
        if self.cfg.gateways.contains(&ip) && !matching.iter().any(|t| matches!(t, LanTarget::Config(_))) {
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

    /// What the backend must check the server certificate against.
    fn pin_check(&self, trust: &Trust, target: &str) -> PinCheck {
        match trust {
            Trust::CertSha256(want) => PinCheck::Exact { target: target.to_string(), want: want.clone() },
            Trust::TrustOnFirstUse => match self.pins.get(target) {
                Some(p) => PinCheck::Pinned { target: target.to_string(), pinned: p.clone() },
                None => PinCheck::None,
            },
            _ => PinCheck::None,
        }
    }

    /// After a successful handshake: record a first-use pin.
    fn after_handshake(&mut self, trust: &Trust, target: &str, seen: PeerFingerprint) {
        match trust {
            Trust::CertSha256(_) if seen.is_none() => {
                self.log(LogLevel::Warn, format!("cannot verify pin for {target} in this mode"));
            }
            Trust::TrustOnFirstUse => {
                let Some(fp) = seen else {
                    self.log(LogLevel::Warn, format!("cannot pin {target} in this mode"));
                    return;
                };
                if !self.pins.contains_key(target) {
                    self.log(LogLevel::Info, format!("pinned {target} certificate {}...", &fp[..12.min(fp.len())]));
                    self.pins.insert(target.to_string(), fp);
                    self.dirty = true;
                }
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
        let pin = if https { self.pin_check(&tls.trust, &target) } else { PinCheck::None };
        let mut req = req.clone();
        req.timeout_ms = Some(req.timeout_ms.unwrap_or(self.cfg.max_io_timeout_ms).min(self.cfg.max_io_timeout_ms));
        let (resp, seen) = self.net.fetch(&req, Some(tls), Some(ip), &pin)?;
        if https {
            self.after_handshake(&tls.trust, &target, seen);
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
        let ip = self.check_lan_target("tcp", host, port)?;
        if self.open_conns >= policy::MAX_CONCURRENT_CONNS {
            return Err(LanError::LimitExceeded(format!(
                "at most {} open connections per plugin",
                policy::MAX_CONCURRENT_CONNS
            )));
        }
        if !self.limits.connects.allow(self.now(), 60_000, policy::MAX_CONNECTS_PER_MIN) {
            return Err(LanError::LimitExceeded("too many connections per minute".into()));
        }
        let identity = self.keystore.identity(tls.and_then(|t| t.client_identity.as_deref()))?;
        let timeout = Duration::from_millis(connect_timeout_ms.clamp(100, self.cfg.max_io_timeout_ms) as u64);
        let target = format!("{host}:{port}");
        let pin = tls.map(|t| self.pin_check(&t.trust, &target)).unwrap_or(PinCheck::None);
        let (stream, seen) = self.net.tcp_connect(host, ip, port, tls, identity.as_ref(), &pin, timeout)?;
        if let Some(t) = tls {
            self.after_handshake(&t.trust, &target, seen);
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
        let deadline = std::time::Instant::now() + self.clamp(timeout_ms);
        // Simulators answer synchronously: an empty read means nothing more is coming.
        let synchronous = self.net.synchronous();
        loop {
            let conn = self.conn(h)?;
            if let Some(pos) = conn.buf.windows(delim.len()).position(|w| w == delim) {
                let out: Vec<u8> = conn.buf.drain(..pos + delim.len()).collect();
                let line = format!("{} < {}", conn.peer, printable(&out));
                self.io_log(line);
                return Ok(out);
            }
            if conn.buf.len() >= max as usize {
                return Err(LanError::LimitExceeded("delimiter not found within max bytes".into()));
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err(LanError::Unavailable("read timed out".into()));
            }
            let chunk = conn.stream.read(max as usize - conn.buf.len(), left)?;
            if chunk.is_empty() && synchronous {
                return Err(LanError::Unavailable("read timed out".into()));
            }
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
        let slice = self.clamp(slice_ms);
        let conn = self.conn(h)?;
        if conn.buf.windows(delim.len()).position(|w| w == delim).is_none() {
            if conn.buf.len() >= max as usize {
                return Err(LanError::LimitExceeded("delimiter not found within max bytes".into()));
            }
            let chunk = conn.stream.read(max as usize - conn.buf.len(), slice)?;
            conn.buf.extend(chunk);
        }
        let Some(pos) = conn.buf.windows(delim.len()).position(|w| w == delim) else {
            if conn.buf.len() >= max as usize {
                return Err(LanError::LimitExceeded("delimiter not found within max bytes".into()));
            }
            return Ok(None);
        };
        let out: Vec<u8> = conn.buf.drain(..pos + delim.len()).collect();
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

    // ---------------------------------------------------------------- wake --

    pub fn send_magic_packet(&mut self, mac: &str) -> LanResult<()> {
        let m = parse_mac(mac).ok_or_else(|| LanError::Invalid(format!("bad MAC {mac}")))?;
        let config = &self.cfg.config;
        let ok = self.cfg.caps.iter().any(|c| {
            matches!(c, LanCapability::Wol(LanTarget::Config(k))
                if config.get(k).and_then(Value::as_str).and_then(parse_mac) == Some(m))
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

    #[test]
    fn gate_and_tofu_pin() {
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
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
}
