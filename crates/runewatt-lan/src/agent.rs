//! The LAN agent: the network edge in its own process, so the core that runs plugin code needs no
//! LAN interface at all (docs/lan-deployment.md, option C).
//!
//! The agent ([`Agent`], the `runewatt-lan-agent` binary) listens on a Unix socket (or
//! `tcp://host:port`) and knows only a fixed set of requests: [`Request`]. The core reaches it
//! through [`AgentNet`], a [`Network`] backend, so a plugin's session checks its grants first,
//! exactly as with [`LiveNet`](crate::LiveNet). The agent then checks its own ceiling
//! ([`Ceiling`], `lan-agent.toml`): the subnets and ports the core may reach at all, the internet
//! hosts it may reach, and the hard rules (no loopback, cloud metadata or multicast targets). A
//! compromised core still can't reach anything outside that.
//!
//! Each request is its own connection: one JSON line from the core, one JSON line back
//! (`{"ok": …}` or `{"err": …}`). After a `connect` is accepted, the connection carries the
//! device's raw bytes both ways. TLS runs in the core, over that connection, so client keys and
//! plaintext never reach the agent.
//!
//! A `listen` keeps its connection as a control line: the agent binds the port on the LAN and
//! sends one `{"id": …, "peer": …}` line per client, which the core takes with a `take` request
//! (that connection then carries the client's bytes). Closing the control line closes the
//! listener. An `advertise` holds its connection the same way: the record is announced, with the
//! agent's own address, until the connection closes.
//!
//! A `udp` binds a socket on the agent; the reply gives its port, and the connection then
//! carries binary frames both ways: `[kind: u8][length: u32, big-endian][payload]`. From the
//! core: 1 send (`[ip: 16][port: u16][data]`, IPv4 as `::ffff:a.b.c.d`), 2 broadcast
//! (`[port: u16][data]`), 3 multicast (`[group: 4][port: u16][data]`). From the agent:
//! 4 received (`[ip: 16][port: u16][data]`). Datagrams to or from addresses outside the ceiling
//! are dropped (and logged). Closing the connection closes the socket.

use crate::live::{Wire, fetch_over, http_timeout, live_tls, read_with_timeout, unavailable};
use crate::net::{
    Accepted, Acceptor, Datagrams, Identity, Network, PeerFingerprint, PinCheck, Received, Stream, url_host, url_port,
};
use crate::policy::{self, Window};
use crate::types::{HttpRequest, HttpResponse, LanError, MdnsService, SsdpResponse, TlsOptions};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
mod udp_ipv6;

/// Longest request or reply line.
pub const MAX_LINE: usize = 256 * 1024;
/// Longest a discovery request may listen for.
pub const MAX_DISCOVERY: Duration = Duration::from_secs(10);
const CALL_SLACK: Duration = Duration::from_secs(5);
const AGENT_CONNECT: Duration = Duration::from_secs(5);
/// How long a client a listener accepted waits for the core to take it.
const TAKE_WITHIN: Duration = Duration::from_secs(10);
/// Lowest port a plugin may listen on through the agent.
const LISTEN_MIN: u16 = 1024;
/// Longest UDP frame: a datagram and its address.
const MAX_FRAME: usize = 65_536 + 32;
const SEND: u8 = 1;
const BROADCAST: u8 = 2;
const MULTICAST: u8 = 3;
const RECEIVED: u8 = 4;

// ------------------------------------------------------------ transport ----

/// Where the agent listens and the core connects: a Unix socket path, or `tcp://host:port`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentAddr {
    Unix(PathBuf),
    Tcp(SocketAddr),
}

impl AgentAddr {
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if let Some(a) = s.strip_prefix("tcp://") {
            return a.parse().map(Self::Tcp).map_err(|_| format!("{s}: give tcp://<ip>:<port>"));
        }
        if s.is_empty() {
            return Err("no address for the LAN agent".into());
        }
        Ok(Self::Unix(s.into()))
    }
}

impl std::fmt::Display for AgentAddr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unix(p) => write!(f, "{}", p.display()),
            Self::Tcp(a) => write!(f, "tcp://{a}"),
        }
    }
}

/// One connection between the core and the agent.
pub enum Conn {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
}

impl Conn {
    fn connect(addr: &AgentAddr) -> Result<Conn, LanError> {
        let down = |e: std::io::Error| LanError::Unavailable(format!("can't reach the LAN agent at {addr}: {e}"));
        match addr {
            AgentAddr::Tcp(a) => {
                let s = TcpStream::connect_timeout(a, AGENT_CONNECT).map_err(down)?;
                s.set_nodelay(true).ok();
                Ok(Conn::Tcp(s))
            }
            #[cfg(unix)]
            AgentAddr::Unix(p) => std::os::unix::net::UnixStream::connect(p).map(Conn::Unix).map_err(down),
            #[cfg(not(unix))]
            AgentAddr::Unix(_) => Err(LanError::Unsupported(format!(
                "{addr}: Unix sockets aren't available here; give tcp://<ip>:<port>"
            ))),
        }
    }
    fn try_clone(&self) -> std::io::Result<Conn> {
        match self {
            Conn::Tcp(s) => s.try_clone().map(Conn::Tcp),
            #[cfg(unix)]
            Conn::Unix(s) => s.try_clone().map(Conn::Unix),
        }
    }
    fn set_nonblocking(&self, on: bool) {
        match self {
            Conn::Tcp(s) => s.set_nonblocking(on).ok(),
            #[cfg(unix)]
            Conn::Unix(s) => s.set_nonblocking(on).ok(),
        };
    }
    fn shutdown_write(&self) {
        match self {
            Conn::Tcp(s) => s.shutdown(Shutdown::Write).ok(),
            #[cfg(unix)]
            Conn::Unix(s) => s.shutdown(Shutdown::Write).ok(),
        };
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Tcp(s) => s.read(buf),
            #[cfg(unix)]
            Conn::Unix(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Tcp(s) => s.write(buf),
            #[cfg(unix)]
            Conn::Unix(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Tcp(s) => s.flush(),
            #[cfg(unix)]
            Conn::Unix(s) => s.flush(),
        }
    }
}

impl Wire for Conn {
    fn read_timeout(&self, t: Option<Duration>) {
        match self {
            Conn::Tcp(s) => s.set_read_timeout(t).ok(),
            #[cfg(unix)]
            Conn::Unix(s) => s.set_read_timeout(t).ok(),
        };
    }
    fn write_timeout(&self, t: Option<Duration>) {
        match self {
            Conn::Tcp(s) => s.set_write_timeout(t).ok(),
            #[cfg(unix)]
            Conn::Unix(s) => s.set_write_timeout(t).ok(),
        };
    }
}

/// Where the agent waits for the core.
pub enum Listener {
    Tcp(TcpListener),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixListener),
}

impl Listener {
    /// Binds `addr`. A Unix socket file left by an earlier run is replaced.
    pub fn bind(addr: &AgentAddr) -> std::io::Result<Listener> {
        match addr {
            AgentAddr::Tcp(a) => TcpListener::bind(a).map(Listener::Tcp),
            #[cfg(unix)]
            AgentAddr::Unix(p) => {
                if std::os::unix::net::UnixStream::connect(p).is_err() {
                    std::fs::remove_file(p).ok();
                }
                std::os::unix::net::UnixListener::bind(p).map(Listener::Unix)
            }
            #[cfg(not(unix))]
            AgentAddr::Unix(_) => Err(std::io::Error::other("Unix sockets aren't available here; use tcp://")),
        }
    }
    /// The TCP address it's bound to (for `tcp://…:0`).
    pub fn local_addr(&self) -> Option<SocketAddr> {
        match self {
            Listener::Tcp(l) => l.local_addr().ok(),
            #[cfg(unix)]
            Listener::Unix(_) => None,
        }
    }
    fn accept(&self) -> std::io::Result<Conn> {
        match self {
            Listener::Tcp(l) => l.accept().map(|(s, _)| {
                s.set_nodelay(true).ok();
                Conn::Tcp(s)
            }),
            #[cfg(unix)]
            Listener::Unix(l) => l.accept().map(|(s, _)| Conn::Unix(s)),
        }
    }
}

// ------------------------------------------------------------- protocol ----

/// Everything the agent will do. Requests that touch the network name the plugin they're for,
/// for the agent's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Resolve {
        host: String,
    },
    /// Connect to `ip`:`port` (which the core resolved `host` to) and carry raw bytes after the reply.
    Connect {
        plugin: String,
        host: String,
        ip: IpAddr,
        port: u16,
        timeout_ms: u64,
    },
    Mdns {
        plugin: String,
        service_type: String,
        timeout_ms: u64,
    },
    Ssdp {
        plugin: String,
        search_target: String,
        timeout_ms: u64,
    },
    Wol {
        plugin: String,
        mac: [u8; 6],
    },
    LocalIp,
    /// Listen on `port` for a plugin. After the reply, the agent sends a line for each client.
    Listen {
        plugin: String,
        port: u16,
    },
    /// Take a client a listener announced. After the reply, the connection carries its bytes.
    Take {
        id: u64,
    },
    /// Announce `record` over mDNS, with the agent's address, until the connection closes.
    Advertise {
        plugin: String,
        record: MdnsService,
    },
    /// Bind a UDP socket (`port` 0: any). After the reply (`{"port": …}`), the connection carries frames.
    Udp {
        plugin: String,
        port: u16,
    },
    /// Separate operation: older agents must reject rather than ignore multicast membership.
    UdpMulticast {
        plugin: String,
        group: Ipv4Addr,
        port: u16,
    },
    /// Separate protocol operation: old agents must reject scoped IPv6 explicitly.
    UdpIpv6 {
        plugin: String,
        port: u16,
    },
    /// mDNS answers with IPv6 interface scopes from the agent's own interface table.
    MdnsIpv6 {
        plugin: String,
        service_type: String,
        timeout_ms: u64,
    },
}

/// A client a listener accepted, as the control line announces it.
#[derive(Debug, Serialize, Deserialize)]
struct Client {
    id: u64,
    peer: IpAddr,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ok: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    err: Option<LanError>,
}

fn write_line(w: &mut impl Write, v: &impl Serialize) -> Result<(), LanError> {
    let mut line = serde_json::to_vec(v).map_err(|e| LanError::Internal(e.to_string()))?;
    line.push(b'\n');
    w.write_all(&line).and_then(|()| w.flush()).map_err(unavailable)
}

/// One line, read a byte at a time so nothing after it (a device's first bytes) is taken.
fn read_line(r: &mut impl Read) -> Result<Vec<u8>, LanError> {
    let mut line = Vec::new();
    let mut b = [0u8; 1];
    loop {
        match r.read(&mut b) {
            Ok(0) => return Err(LanError::Unavailable("the LAN agent closed the connection".into())),
            Ok(_) if b[0] == b'\n' => return Ok(line),
            Ok(_) if line.len() >= MAX_LINE => return Err(LanError::Invalid("line too long".into())),
            Ok(_) => line.push(b[0]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                return Err(LanError::Unavailable("the LAN agent didn't answer in time".into()));
            }
            Err(e) => return Err(unavailable(e)),
        }
    }
}

// -------------------------------------------------------------- ceiling ----

fn default_connects() -> usize {
    120
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rate {
    /// Connections a minute, for all plugins together.
    #[serde(default = "default_connects")]
    pub connects_per_minute: usize,
}

impl Default for Rate {
    fn default() -> Self {
        Rate { connects_per_minute: default_connects() }
    }
}

/// What the agent lets the core reach at all, whatever a plugin was granted: `lan-agent.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ceiling {
    /// LAN subnets the core may reach (`192.168.20.0/24`). Empty: any private address.
    #[serde(default)]
    pub allowed_subnets: Vec<String>,
    /// LAN ports the core may connect to. Empty: any.
    #[serde(default)]
    pub allowed_ports: Vec<u16>,
    /// Internet hosts the core may reach on port 443 (`api.example.com`, `*.example.com`).
    #[serde(default)]
    pub internet_hosts: Vec<String>,
    /// Addresses never to reach (the router's admin page, say).
    #[serde(default)]
    pub deny: Vec<IpAddr>,
    /// Ports plugins may listen on (the HomeKit bridge's). Empty: any from 1024 up.
    #[serde(default)]
    pub listen_ports: Vec<u16>,
    /// UDP ports plugins may bind (any port the system picks is always fine). Empty: any from 1024 up.
    #[serde(default)]
    pub udp_ports: Vec<u16>,
    /// The address announcements carry, when the agent's machine has several. Empty: its main one.
    #[serde(default)]
    pub advertise_ip: Option<IpAddr>,
    #[serde(default)]
    pub rate: Rate,
    #[serde(skip)]
    subnets: Vec<(IpAddr, u8)>,
    /// Tests only: let loopback count as the LAN.
    #[serde(skip)]
    pub allow_loopback: bool,
}

fn parse_subnet(s: &str) -> Result<(IpAddr, u8), String> {
    let bad = || format!("{s}: give a subnet such as 192.168.20.0/24");
    let (ip, bits) = s.trim().split_once('/').ok_or_else(bad)?;
    let ip: IpAddr = ip.parse().map_err(|_| bad())?;
    let bits: u8 = bits.parse().map_err(|_| bad())?;
    if bits > if ip.is_ipv4() { 32 } else { 128 } {
        return Err(bad());
    }
    Ok((ip, bits))
}

fn in_subnet((net, bits): (IpAddr, u8), ip: IpAddr) -> bool {
    match (net, ip) {
        (IpAddr::V4(n), IpAddr::V4(i)) => {
            let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
            u32::from(n) & mask == u32::from(i) & mask
        }
        (IpAddr::V6(n), IpAddr::V6(i)) => {
            let mask = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
            u128::from(n) & mask == u128::from(i) & mask
        }
        (IpAddr::V4(_), IpAddr::V6(i)) => i.to_ipv4_mapped().is_some_and(|v4| in_subnet((net, bits), IpAddr::V4(v4))),
        _ => false,
    }
}

/// `*.example.com` matches any name under example.com; anything else, that name only.
fn host_matches(pattern: &str, host: &str) -> bool {
    let (p, h) = (pattern.trim().to_ascii_lowercase(), host.trim_end_matches('.').to_ascii_lowercase());
    match p.strip_prefix("*.") {
        Some(base) => h.ends_with(&format!(".{base}")),
        None => !p.is_empty() && p == h,
    }
}

impl Ceiling {
    pub fn parse(toml_text: &str) -> Result<Ceiling, String> {
        let mut c: Ceiling = toml::from_str(toml_text).map_err(|e| e.to_string())?;
        c.subnets = c.allowed_subnets.iter().map(|s| parse_subnet(s)).collect::<Result<_, _>>()?;
        Ok(c)
    }

    fn loopback_ok(&self, ip: IpAddr) -> bool {
        self.allow_loopback && ip.is_loopback()
    }

    /// A LAN address the core may reach (ports aside).
    fn lan_ok(&self, ip: IpAddr) -> Result<(), LanError> {
        if !self.loopback_ok(ip)
            && let Some(why) = policy::hard_block(ip)
        {
            return Err(LanError::Denied(format!("{ip}: {why}")));
        }
        if self.deny.contains(&ip) {
            return Err(LanError::Denied(format!("{ip} is on the LAN agent's deny list")));
        }
        if !(policy::is_private(ip) || self.loopback_ok(ip)) {
            return Err(LanError::Denied(format!("{ip} isn't a LAN address")));
        }
        if !self.subnets.is_empty() && !self.subnets.iter().any(|s| in_subnet(*s, ip)) {
            return Err(LanError::Denied(format!("{ip} is outside the LAN agent's allowed subnets")));
        }
        Ok(())
    }

    /// May the core connect to `ip`:`port`, which it says is `host`? `resolve` looks a name up
    /// (the agent's own answer, for internet hosts).
    pub fn check_connect(
        &self,
        host: &str,
        ip: IpAddr,
        port: u16,
        resolve: impl FnOnce(&str) -> Vec<IpAddr>,
    ) -> Result<(), LanError> {
        if policy::is_private(ip) || self.loopback_ok(ip) {
            self.lan_ok(ip)?;
            if !self.allowed_ports.is_empty() && !self.allowed_ports.contains(&port) {
                return Err(LanError::Denied(format!("port {port} isn't one of the LAN agent's allowed ports")));
            }
            return Ok(());
        }
        if let Some(why) = policy::hard_block(ip) {
            return Err(LanError::Denied(format!("{ip}: {why}")));
        }
        if port != 443 {
            return Err(LanError::Denied("the LAN agent reaches the internet on port 443 only".into()));
        }
        if !self.internet_hosts.iter().any(|p| host_matches(p, host)) {
            return Err(LanError::Denied(format!("{host} isn't one of the LAN agent's internet hosts")));
        }
        if !resolve(host).contains(&ip) {
            return Err(LanError::Denied(format!("{ip} isn't an address of {host}")));
        }
        Ok(())
    }

    /// May a plugin listen on `port`?
    pub fn check_listen(&self, port: u16) -> Result<(), LanError> {
        if port < LISTEN_MIN {
            return Err(LanError::Denied(format!("port {port}: plugins listen on ports from {LISTEN_MIN} up")));
        }
        if !self.listen_ports.is_empty() && !self.listen_ports.contains(&port) {
            return Err(LanError::Denied(format!("port {port} isn't one of the LAN agent's listen ports")));
        }
        Ok(())
    }

    /// May a plugin bind UDP `port`?
    pub fn check_udp(&self, port: u16) -> Result<(), LanError> {
        if port == 0 {
            return Ok(());
        }
        if port < LISTEN_MIN {
            return Err(LanError::Denied(format!("UDP port {port}: plugins bind ports from {LISTEN_MIN} up")));
        }
        if !self.udp_ports.is_empty() && !self.udp_ports.contains(&port) {
            return Err(LanError::Denied(format!("UDP port {port} isn't one of the LAN agent's UDP ports")));
        }
        Ok(())
    }

    fn keep_mdns(&self, mut s: MdnsService) -> Option<MdnsService> {
        s.addresses.retain(|a| a.parse().is_ok_and(|ip| self.lan_ok(ip).is_ok()));
        (!s.addresses.is_empty()).then_some(s)
    }

    fn keep_mdns6(&self, mut s: crate::types::ScopedMdnsService) -> Option<crate::types::ScopedMdnsService> {
        s.endpoints.retain(|e| e.socket_addr().is_ok_and(|a| self.lan_ok(IpAddr::V6(*a.ip())).is_ok()));
        (!s.endpoints.is_empty()).then_some(s)
    }

    fn keep_ssdp(&self, r: &SsdpResponse) -> bool {
        r.address.parse().is_ok_and(|ip| self.lan_ok(ip).is_ok())
    }
}

// ---------------------------------------------------------------- agent ----

/// Makes the backend the agent itself uses for lookups and discovery: a [`LiveNet`](crate::LiveNet).
pub type NetFactory = Arc<dyn Fn() -> Box<dyn Network> + Send + Sync>;

pub struct Agent {
    ceiling: Ceiling,
    net: NetFactory,
    connects: Mutex<Window>,
    started: Instant,
    /// Where it says what it refused and why (stderr in the binary).
    log: Box<dyn Fn(&str) + Send + Sync>,
    /// Clients the listeners accepted, waiting for the core to take them.
    accepted: Mutex<HashMap<u64, (TcpStream, Instant)>>,
    /// Client ids and announcement generations.
    next_id: AtomicU64,
    /// Announcements by full name, and the generation that holds each.
    ads: Mutex<HashMap<String, u64>>,
}

impl Agent {
    pub fn new(ceiling: Ceiling, net: NetFactory) -> Agent {
        Agent {
            ceiling,
            net,
            connects: Mutex::default(),
            started: Instant::now(),
            log: Box::new(|_| {}),
            accepted: Mutex::default(),
            next_id: AtomicU64::new(1),
            ads: Mutex::default(),
        }
    }

    /// The ceiling it keeps to.
    pub fn ceiling(&self) -> &Ceiling {
        &self.ceiling
    }

    pub fn with_log(mut self, log: impl Fn(&str) + Send + Sync + 'static) -> Agent {
        self.log = Box::new(log);
        self
    }

    /// Answers the core until the listener fails, a thread per connection.
    pub fn serve(self: Arc<Self>, listener: Listener) -> std::io::Result<()> {
        loop {
            let conn = listener.accept()?;
            let me = self.clone();
            std::thread::spawn(move || me.handle(conn));
        }
    }

    fn handle(&self, mut conn: Conn) {
        conn.read_timeout(Some(CALL_SLACK));
        let req = read_line(&mut conn).and_then(|l| {
            serde_json::from_slice::<Request>(&l).map_err(|e| LanError::Invalid(format!("not a request: {e}")))
        });
        let req = match req {
            Ok(r) => r,
            Err(e) => {
                write_line(&mut conn, &Reply { err: Some(e), ..Reply::default() }).ok();
                return;
            }
        };
        conn.read_timeout(None);
        match self.answer(&req) {
            Ok(Answer::Value(v)) => {
                write_line(&mut conn, &Reply { ok: Some(v), ..Reply::default() }).ok();
            }
            Ok(Answer::Pipe(device)) => {
                if write_line(&mut conn, &Reply { ok: Some(Value::Null), ..Reply::default() }).is_ok() {
                    splice(conn, device);
                }
            }
            Ok(Answer::Listen(listener)) => {
                if write_line(&mut conn, &Reply { ok: Some(Value::Null), ..Reply::default() }).is_ok() {
                    self.relay(conn, listener);
                }
            }
            Ok(Answer::Udp(sock)) => {
                let port = sock.local_addr().map(|a| a.port()).unwrap_or(0);
                if write_line(&mut conn, &Reply { ok: Some(serde_json::json!({ "port": port })), ..Reply::default() })
                    .is_ok()
                {
                    self.relay_udp(conn, sock);
                }
            }
            Ok(Answer::Udp6(sock)) => {
                let port = sock.local_addr().map(|a| a.port()).unwrap_or(0);
                if write_line(
                    &mut conn,
                    &Reply { ok: Some(serde_json::json!({"port":port,"udp6":true})), ..Reply::default() },
                )
                .is_ok()
                {
                    self.relay_udp6(conn, sock);
                }
            }
            Ok(Answer::Hold { service_type, instance, full, generation }) => {
                if write_line(&mut conn, &Reply { ok: Some(Value::Null), ..Reply::default() }).is_ok() {
                    wait_for_close(&mut conn);
                }
                let mut ads = self.ads.lock().unwrap();
                // A newer announcement under the same name stays.
                if ads.get(&full) == Some(&generation) {
                    ads.remove(&full);
                    (self.net)().withdraw(&service_type, &instance);
                }
            }
            Err(e) => {
                if matches!(e, LanError::Denied(_) | LanError::LimitExceeded(_)) {
                    (self.log)(&format!("refused {req:?}: {e}"));
                }
                write_line(&mut conn, &Reply { err: Some(e), ..Reply::default() }).ok();
            }
        }
    }

    fn answer(&self, req: &Request) -> Result<Answer, LanError> {
        let json = |v: &dyn erased::Ser| v.to_value();
        let mut net = (self.net)();
        Ok(match req {
            Request::Resolve { host } => Answer::Value(json(&net.resolve(host)?)),
            Request::Connect { host, ip, port, timeout_ms, .. } => {
                let now = self.started.elapsed().as_millis() as u64;
                if !self.connects.lock().unwrap().allow(now, 60_000, self.ceiling.rate.connects_per_minute) {
                    return Err(LanError::LimitExceeded("the LAN agent's connections a minute".into()));
                }
                self.ceiling.check_connect(host, *ip, *port, |h| net.resolve(h).unwrap_or_default())?;
                let timeout = Duration::from_millis((*timeout_ms).clamp(100, 60_000));
                let s = TcpStream::connect_timeout(&SocketAddr::new(*ip, *port), timeout).map_err(unavailable)?;
                s.set_nodelay(true).ok();
                Answer::Pipe(s)
            }
            Request::Mdns { service_type, timeout_ms, .. } => {
                let found = net.browse_mdns(service_type, Duration::from_millis(*timeout_ms).min(MAX_DISCOVERY));
                let kept: Vec<_> = found.into_iter().filter_map(|s| self.ceiling.keep_mdns(s)).collect();
                Answer::Value(json(&kept))
            }
            Request::MdnsIpv6 { service_type, timeout_ms, .. } => {
                let found =
                    net.browse_mdns_ipv6(service_type, Duration::from_millis(*timeout_ms).min(MAX_DISCOVERY))?;
                let kept: Vec<_> = found.into_iter().filter_map(|s| self.ceiling.keep_mdns6(s)).collect();
                Answer::Value(json(&kept))
            }
            Request::Ssdp { search_target, timeout_ms, .. } => {
                let found = net.search_ssdp(search_target, Duration::from_millis(*timeout_ms).min(MAX_DISCOVERY));
                let kept: Vec<_> = found.into_iter().filter(|r| self.ceiling.keep_ssdp(r)).collect();
                Answer::Value(json(&kept))
            }
            Request::Wol { mac, .. } => {
                net.send_wol(*mac)?;
                Answer::Value(Value::Null)
            }
            Request::LocalIp => Answer::Value(json(&net.local_ip())),
            Request::Listen { port, .. } => {
                self.ceiling.check_listen(*port)?;
                let host = if crate::live::loopback_only() { "127.0.0.1" } else { "0.0.0.0" };
                let l = TcpListener::bind((host, *port))
                    .map_err(|e| LanError::Unavailable(format!("can't listen on port {port}: {e}")))?;
                l.set_nonblocking(true).map_err(unavailable)?;
                Answer::Listen(l)
            }
            Request::Take { id } => {
                let taken = self.accepted.lock().unwrap().remove(id);
                let (s, _) = taken.ok_or_else(|| LanError::Unavailable("that client is gone".into()))?;
                Answer::Pipe(s)
            }
            Request::Advertise { record, .. } => {
                let mut r = record.clone();
                // Only ever the agent's own address: the listener is here.
                let ip = net
                    .local_ip()
                    .ok_or_else(|| LanError::Unavailable("the LAN agent can't tell its address".into()))?;
                r.addresses = vec![ip.to_string()];
                // Publish and replace ownership under the same lock as withdrawal.
                // Otherwise the old connection can withdraw the newly published
                // record before this request installs its generation.
                let mut ads = self.ads.lock().unwrap();
                net.advertise(&r)?;
                let full = full_name(&r.service_type, &r.instance_name);
                let generation = self.next_id.fetch_add(1, Ordering::Relaxed);
                ads.insert(full.clone(), generation);
                Answer::Hold { service_type: r.service_type, instance: r.instance_name, full, generation }
            }
            Request::UdpIpv6 { port, .. } => {
                self.ceiling.check_udp(*port)?;
                if matches!(*port, 1900 | 5353) {
                    return Err(LanError::Denied("reserved IPv6 UDP bind port".into()));
                }
                Answer::Udp6(crate::live::udp_ipv6::bind(*port)?)
            }
            Request::Udp { port, .. } | Request::UdpMulticast { port, .. } => {
                self.ceiling.check_udp(*port)?;
                if let Request::UdpMulticast { group, .. } = req {
                    if !group.is_multicast() || *port < 1024 || matches!(*port, 1900 | 5353) {
                        return Err(LanError::Denied("invalid multicast receive group or reserved port".into()));
                    }
                    if crate::live::loopback_only() {
                        return Err(LanError::Unsupported(
                            "multicast reception is disabled in loopback-only mode".into(),
                        ));
                    }
                }
                let host = if crate::live::loopback_only() { "127.0.0.1" } else { "0.0.0.0" };
                let s = UdpSocket::bind((host, *port)).map_err(|e| match e.kind() {
                    std::io::ErrorKind::AddrInUse => LanError::Conflict(format!("UDP port {port} is in use")),
                    _ => unavailable(e),
                })?;
                if let Request::UdpMulticast { group, .. } = req {
                    s.join_multicast_v4(group, &Ipv4Addr::UNSPECIFIED).map_err(unavailable)?;
                }
                Answer::Udp(s)
            }
        })
    }

    /// Carries a UDP socket's datagrams until the core closes the connection.
    fn relay_udp(&self, mut control: Conn, sock: UdpSocket) {
        let (Ok(back), Ok(inbound)) = (control.try_clone(), sock.try_clone()) else { return };
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut back = back;
                inbound.set_read_timeout(Some(Duration::from_millis(200))).ok();
                let mut buf = vec![0u8; 65_536];
                while !stop.load(Ordering::Relaxed) {
                    let (n, from) = match inbound.recv_from(&mut buf) {
                        Ok(r) => r,
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                            continue;
                        }
                        // Windows reports an earlier send's "port unreachable" on the next receive.
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionRefused
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    };
                    if self.ceiling.lan_ok(from.ip()).is_err() {
                        continue;
                    }
                    let frame = [&ip16(from.ip())[..], &from.port().to_be_bytes(), &buf[..n]].concat();
                    if write_frame(&mut back, RECEIVED, &frame).is_err() {
                        break;
                    }
                }
            });
            let mut broadcast_on = false;
            while let Some((kind, body)) = read_frame(&mut control) {
                if let Err(e) = self.send_frame(&sock, kind, &body, &mut broadcast_on) {
                    (self.log)(&format!("refused a datagram: {e}"));
                }
            }
            stop.store(true, Ordering::Relaxed);
        });
    }

    fn send_frame(&self, sock: &UdpSocket, kind: u8, body: &[u8], broadcast_on: &mut bool) -> Result<(), LanError> {
        let short = || LanError::Invalid("a short UDP frame".into());
        match kind {
            SEND => {
                let (ip, rest) = body.split_first_chunk::<16>().ok_or_else(short)?;
                let (port, data) = rest.split_first_chunk::<2>().ok_or_else(short)?;
                let ip = from_ip16(*ip);
                self.ceiling.lan_ok(ip)?;
                sock.send_to(data, (ip, u16::from_be_bytes(*port))).map_err(unavailable)?;
            }
            BROADCAST => {
                let (port, data) = body.split_first_chunk::<2>().ok_or_else(short)?;
                if !crate::live::loopback_only() {
                    if !*broadcast_on {
                        sock.set_broadcast(true).map_err(unavailable)?;
                        *broadcast_on = true;
                    }
                    sock.send_to(data, (Ipv4Addr::BROADCAST, u16::from_be_bytes(*port))).map_err(unavailable)?;
                }
            }
            MULTICAST => {
                let (group, rest) = body.split_first_chunk::<4>().ok_or_else(short)?;
                let (port, data) = rest.split_first_chunk::<2>().ok_or_else(short)?;
                let group = Ipv4Addr::from(*group);
                if !group.is_multicast() {
                    return Err(LanError::Denied(format!("{group} isn't a multicast group")));
                }
                if !crate::live::loopback_only() {
                    sock.set_multicast_ttl_v4(1).map_err(unavailable)?;
                    sock.send_to(data, (group, u16::from_be_bytes(*port))).map_err(unavailable)?;
                }
            }
            other => return Err(LanError::Invalid(format!("UDP frame kind {other}"))),
        }
        Ok(())
    }

    /// Hands a listener's clients to the core until the core closes the control line.
    fn relay(&self, mut control: Conn, listener: TcpListener) {
        let mut probe = [0u8; 64];
        loop {
            control.set_nonblocking(true);
            let r = control.read(&mut probe);
            control.set_nonblocking(false);
            match r {
                Ok(0) => return,
                Err(e) if e.kind() != std::io::ErrorKind::WouldBlock => return,
                _ => {}
            }
            let (s, peer) = match listener.accept() {
                Ok(c) => c,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(_) => return,
            };
            let peer = peer.ip();
            if let Err(e) = self.ceiling.lan_ok(peer) {
                (self.log)(&format!(
                    "refused a client of port {}: {e}",
                    listener.local_addr().map(|a| a.port()).unwrap_or(0)
                ));
                continue;
            }
            s.set_nonblocking(false).ok();
            s.set_nodelay(true).ok();
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            {
                let mut waiting = self.accepted.lock().unwrap();
                waiting.retain(|_, (_, at)| at.elapsed() < TAKE_WITHIN);
                waiting.insert(id, (s, Instant::now()));
            }
            if write_line(&mut control, &Client { id, peer }).is_err() {
                self.accepted.lock().unwrap().remove(&id);
                return;
            }
        }
    }
}

fn ip16(ip: IpAddr) -> [u8; 16] {
    match ip {
        IpAddr::V4(v4) => v4.to_ipv6_mapped().octets(),
        IpAddr::V6(v6) => v6.octets(),
    }
}

fn from_ip16(b: [u8; 16]) -> IpAddr {
    let v6 = Ipv6Addr::from(b);
    v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6))
}

fn write_frame(w: &mut impl Write, kind: u8, body: &[u8]) -> Result<(), LanError> {
    if body.len() > MAX_FRAME {
        return Err(LanError::Invalid("datagram too large".into()));
    }
    let head = [&[kind][..], &(body.len() as u32).to_be_bytes()].concat();
    w.write_all(&[head.as_slice(), body].concat()).and_then(|()| w.flush()).map_err(unavailable)
}

/// The next frame, or None once the connection closed (or sent nonsense).
fn read_frame(r: &mut impl Read) -> Option<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head).ok()?;
    let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if len > MAX_FRAME {
        return None;
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).ok()?;
    Some((head[0], body))
}

/// A whole frame from the front of `buf`, if one's there.
fn split_frame(buf: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    let head = buf.first_chunk::<5>()?;
    let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if buf.len() < 5 + len {
        return None;
    }
    let kind = head[0];
    let body = buf[5..5 + len].to_vec();
    buf.drain(..5 + len);
    Some((kind, body))
}

/// Reads what's waiting on `conn` into `buf` (waiting up to `wait`; none: not at all). Err once
/// the agent closed it.
fn fill(conn: &mut Conn, buf: &mut Vec<u8>, wait: Option<Duration>, closed: &str) -> Result<(), LanError> {
    let mut b = [0u8; 8192];
    let r = match wait {
        Some(t) => {
            conn.read_timeout(Some(t.max(Duration::from_millis(1))));
            conn.read(&mut b)
        }
        None => {
            conn.set_nonblocking(true);
            let r = conn.read(&mut b);
            conn.set_nonblocking(false);
            r
        }
    };
    match r {
        Ok(0) => Err(LanError::Unavailable(closed.into())),
        Ok(n) => {
            buf.extend_from_slice(&b[..n]);
            Ok(())
        }
        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Ok(()),
        Err(e) => Err(unavailable(e)),
    }
}

/// `instance.type`, as mDNS names a record.
fn full_name(service_type: &str, instance: &str) -> String {
    if instance.ends_with(service_type) { instance.to_string() } else { format!("{instance}.{service_type}") }
}

/// Blocks until the other side closes (whatever it sends meanwhile is ignored).
fn wait_for_close(conn: &mut Conn) {
    conn.read_timeout(None);
    let mut buf = [0u8; 256];
    loop {
        match conn.read(&mut buf) {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

mod erased {
    pub trait Ser {
        fn to_value(&self) -> serde_json::Value;
    }
    impl<T: serde::Serialize> Ser for T {
        fn to_value(&self) -> serde_json::Value {
            serde_json::to_value(self).unwrap_or_default()
        }
    }
}

enum Answer {
    Value(Value),
    Pipe(TcpStream),
    Listen(TcpListener),
    Udp(UdpSocket),
    Udp6(UdpSocket),
    Hold { service_type: String, instance: String, full: String, generation: u64 },
}

/// Copies bytes both ways until either side closes.
fn splice(core: Conn, device: TcpStream) {
    let (Ok(mut core_r), Ok(mut device_w)) = (core.try_clone(), device.try_clone()) else { return };
    let mut core_w = core;
    let mut device_r = device;
    let up = std::thread::spawn(move || {
        std::io::copy(&mut core_r, &mut device_w).ok();
        device_w.shutdown(Shutdown::Write).ok();
    });
    std::io::copy(&mut device_r, &mut core_w).ok();
    core_w.shutdown_write();
    up.join().ok();
}

// --------------------------------------------------------------- client ----

/// A [`Network`] that reaches the LAN through the agent, for one plugin.
pub struct AgentNet {
    pub addr: AgentAddr,
    pub plugin: String,
    /// The connection holding each announcement, by full name: dropping it withdraws it.
    ads: HashMap<String, Conn>,
}

fn call_at(addr: &AgentAddr, req: &Request, timeout: Duration) -> Result<(Value, Conn), LanError> {
    let mut c = Conn::connect(addr)?;
    c.read_timeout(Some(timeout + CALL_SLACK));
    c.write_timeout(Some(CALL_SLACK));
    write_line(&mut c, req)?;
    let reply: Reply = serde_json::from_slice(&read_line(&mut c)?)
        .map_err(|e| LanError::Internal(format!("the LAN agent's answer: {e}")))?;
    match reply.err {
        Some(e) => Err(e),
        None => Ok((reply.ok.unwrap_or_default(), c)),
    }
}

impl AgentNet {
    pub fn new(addr: AgentAddr, plugin: &str) -> AgentNet {
        AgentNet { addr, plugin: plugin.to_string(), ads: HashMap::new() }
    }

    fn call(&self, req: &Request, timeout: Duration) -> Result<(Value, Conn), LanError> {
        call_at(&self.addr, req, timeout)
    }

    /// Asks the agent for its LAN address: whether it answers, and where it is.
    pub fn ping(&self) -> Result<Option<IpAddr>, LanError> {
        self.value(&Request::LocalIp, CALL_SLACK)
    }

    fn value<T: serde::de::DeserializeOwned>(&self, req: &Request, timeout: Duration) -> Result<T, LanError> {
        let (v, _) = self.call(req, timeout)?;
        serde_json::from_value(v).map_err(|e| LanError::Internal(format!("the LAN agent's answer: {e}")))
    }

    fn open(&self, host: &str, ip: IpAddr, port: u16, timeout: Duration) -> Result<Conn, LanError> {
        let req = Request::Connect {
            plugin: self.plugin.clone(),
            host: host.to_string(),
            ip,
            port,
            timeout_ms: timeout.as_millis() as u64,
        };
        let (_, c) = self.call(&req, timeout)?;
        c.read_timeout(None);
        Ok(c)
    }
}

impl Network for AgentNet {
    fn resolve(&mut self, host: &str) -> Result<Vec<IpAddr>, LanError> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![ip]);
        }
        self.value(&Request::Resolve { host: host.to_string() }, CALL_SLACK)
    }

    fn fetch(
        &mut self,
        req: &HttpRequest,
        lan: Option<&TlsOptions>,
        ip: Option<IpAddr>,
        pin: &PinCheck,
    ) -> Result<(HttpResponse, PeerFingerprint), LanError> {
        let (scheme, host) = url_host(&req.url).ok_or_else(|| LanError::Invalid(format!("bad url {}", req.url)))?;
        if scheme != "http" && scheme != "https" {
            return Err(LanError::Invalid(format!("unsupported scheme {scheme}")));
        }
        let port = url_port(&req.url);
        let timeout = http_timeout(req);
        let ip = match ip {
            Some(ip) => ip,
            None => {
                *self.resolve(&host)?.first().ok_or_else(|| LanError::Unavailable(format!("{host} did not resolve")))?
            }
        };
        let conn = self.open(&host, ip, port, timeout)?;
        fetch_over(conn, req, &host, port, scheme == "https", lan, pin, timeout)
    }

    fn tcp_connect(
        &mut self,
        host: &str,
        ip: IpAddr,
        port: u16,
        tls: Option<&TlsOptions>,
        identity: Option<&Identity>,
        pin: &PinCheck,
        timeout: Duration,
    ) -> Result<(Box<dyn Stream>, PeerFingerprint), LanError> {
        let conn = self.open(host, ip, port, timeout)?;
        let Some(tls) = tls else {
            return Ok((Box::new(AgentStream { conn, ahead: None }), None));
        };
        let (stream, fp) = live_tls::connect(conn, host, tls, identity, pin, timeout)?;
        Ok((Box::new(stream), fp))
    }

    fn browse_mdns(&mut self, service_type: &str, timeout: Duration) -> Vec<MdnsService> {
        let req = Request::Mdns {
            plugin: self.plugin.clone(),
            service_type: service_type.to_string(),
            timeout_ms: timeout.as_millis() as u64,
        };
        self.value(&req, timeout).unwrap_or_default()
    }

    fn search_ssdp(&mut self, search_target: &str, timeout: Duration) -> Vec<SsdpResponse> {
        let req = Request::Ssdp {
            plugin: self.plugin.clone(),
            search_target: search_target.to_string(),
            timeout_ms: timeout.as_millis() as u64,
        };
        self.value(&req, timeout).unwrap_or_default()
    }

    fn send_wol(&mut self, mac: [u8; 6]) -> Result<(), LanError> {
        self.call(&Request::Wol { plugin: self.plugin.clone(), mac }, CALL_SLACK).map(|_| ())
    }

    fn local_ip(&self) -> Option<IpAddr> {
        self.value(&Request::LocalIp, CALL_SLACK).ok().flatten()
    }

    fn listen(&mut self, port: u16) -> Result<Box<dyn Acceptor>, LanError> {
        let (_, control) = self.call(&Request::Listen { plugin: self.plugin.clone(), port }, CALL_SLACK)?;
        Ok(Box::new(AgentAcceptor { addr: self.addr.clone(), control, buf: Vec::new() }))
    }

    fn advertise(&mut self, record: &MdnsService) -> Result<(), LanError> {
        let full = full_name(&record.service_type, &record.instance_name);
        self.ads.remove(&full);
        let req = Request::Advertise { plugin: self.plugin.clone(), record: record.clone() };
        let (_, held) = self.call(&req, CALL_SLACK)?;
        held.read_timeout(None);
        self.ads.insert(full, held);
        Ok(())
    }

    fn withdraw(&mut self, service_type: &str, instance: &str) {
        self.ads.remove(&full_name(service_type, instance));
    }

    fn udp_bind(&mut self, port: u16) -> Result<Box<dyn Datagrams>, LanError> {
        #[derive(Deserialize)]
        struct Bound {
            port: u16,
        }
        let (v, conn) = self.call(&Request::Udp { plugin: self.plugin.clone(), port }, CALL_SLACK)?;
        let bound: Bound =
            serde_json::from_value(v).map_err(|e| LanError::Internal(format!("the LAN agent's answer: {e}")))?;
        conn.write_timeout(Some(CALL_SLACK));
        Ok(Box::new(AgentDatagrams { conn, port: bound.port, buf: Vec::new() }))
    }
    fn udp_bind_ipv6(&mut self, port: u16) -> Result<Box<dyn crate::net::ScopedDatagrams>, LanError> {
        self.open_udp6(port)
    }
    fn browse_mdns_ipv6(
        &mut self,
        service_type: &str,
        timeout: Duration,
    ) -> Result<Vec<crate::types::ScopedMdnsService>, LanError> {
        self.browse_mdns6(service_type, timeout)
    }
    fn udp_bind_multicast(&mut self, group: Ipv4Addr, port: u16) -> Result<Box<dyn Datagrams>, LanError> {
        #[derive(Deserialize)]
        struct Bound {
            port: u16,
        }
        let (v, conn) = self.call(&Request::UdpMulticast { plugin: self.plugin.clone(), group, port }, CALL_SLACK)?;
        let bound: Bound =
            serde_json::from_value(v).map_err(|e| LanError::Internal(format!("the LAN agent's answer: {e}")))?;
        conn.write_timeout(Some(CALL_SLACK));
        Ok(Box::new(AgentDatagrams { conn, port: bound.port, buf: Vec::new() }))
    }
}

/// A plugin's UDP socket on the agent.
struct AgentDatagrams {
    conn: Conn,
    port: u16,
    buf: Vec<u8>,
}

impl Datagrams for AgentDatagrams {
    fn local_port(&self) -> u16 {
        self.port
    }
    fn send_to(&mut self, ip: IpAddr, port: u16, data: &[u8]) -> Result<(), LanError> {
        write_frame(&mut self.conn, SEND, &[&ip16(ip)[..], &port.to_be_bytes(), data].concat())
    }
    fn broadcast(&mut self, port: u16, data: &[u8]) -> Result<(), LanError> {
        write_frame(&mut self.conn, BROADCAST, &[&port.to_be_bytes()[..], data].concat())
    }
    fn multicast(&mut self, group: Ipv4Addr, port: u16, data: &[u8]) -> Result<(), LanError> {
        write_frame(&mut self.conn, MULTICAST, &[&group.octets()[..], &port.to_be_bytes(), data].concat())
    }
    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>, LanError> {
        let deadline = Instant::now() + timeout;
        let mut waited = false;
        loop {
            while let Some((kind, body)) = split_frame(&mut self.buf) {
                if kind != RECEIVED {
                    continue;
                }
                let Some((ip, rest)) = body.split_first_chunk::<16>() else { continue };
                let Some((port, data)) = rest.split_first_chunk::<2>() else { continue };
                return Ok(Some((from_ip16(*ip), u16::from_be_bytes(*port), data.to_vec())));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if waited && left.is_zero() {
                return Ok(None);
            }
            waited = true;
            let wait = if left.is_zero() { None } else { Some(left) };
            fill(&mut self.conn, &mut self.buf, wait, "the LAN agent closed the UDP socket")?;
        }
    }
}

/// A plugin's listener on the agent: the control line, and what's been read of it.
struct AgentAcceptor {
    addr: AgentAddr,
    control: Conn,
    buf: Vec<u8>,
}

impl AgentAcceptor {
    fn fill(&mut self, wait: Option<Duration>) -> Result<(), LanError> {
        fill(&mut self.control, &mut self.buf, wait, "the LAN agent stopped listening")
    }

    fn next_client(&mut self) -> Option<Client> {
        let end = self.buf.iter().position(|b| *b == b'\n')?;
        let line: Vec<u8> = self.buf.drain(..=end).collect();
        serde_json::from_slice(&line[..end]).ok()
    }
}

impl Acceptor for AgentAcceptor {
    fn accept(&mut self, timeout: Duration) -> Result<Option<Accepted>, LanError> {
        let deadline = Instant::now() + timeout;
        let mut waited = false;
        loop {
            while let Some(c) = self.next_client() {
                // A client that left (or was given up on) before it was taken is skipped.
                if let Ok((_, conn)) = call_at(&self.addr, &Request::Take { id: c.id }, CALL_SLACK) {
                    conn.read_timeout(None);
                    return Ok(Some((Box::new(AgentStream { conn, ahead: None }), c.peer)));
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if waited && left.is_zero() {
                return Ok(None);
            }
            waited = true;
            self.fill(Some(left))?;
        }
    }

    fn pending(&mut self) -> bool {
        self.fill(None).is_err() || self.buf.contains(&b'\n')
    }
}

/// A plain connection to a device through the agent.
struct AgentStream {
    conn: Conn,
    /// A byte `readable` read ahead.
    ahead: Option<u8>,
}

impl Stream for AgentStream {
    fn write(&mut self, data: &[u8]) -> Result<(), LanError> {
        self.conn.write_all(data).map_err(unavailable)
    }
    fn read(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>, LanError> {
        if let Some(b) = self.ahead.take() {
            return Ok(vec![b]);
        }
        self.conn.read_timeout(Some(timeout.max(Duration::from_millis(1))));
        read_with_timeout(&mut self.conn, max)
    }
    fn readable(&mut self) -> bool {
        if self.ahead.is_some() {
            return true;
        }
        self.conn.set_nonblocking(true);
        let mut b = [0u8; 1];
        let r = self.conn.read(&mut b);
        self.conn.set_nonblocking(false);
        match r {
            Ok(1) => {
                self.ahead = Some(b[0]);
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => false,
            // A close (or an error) is something to read, too.
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakeNet;

    fn ceiling(text: &str) -> Ceiling {
        let mut c = Ceiling::parse(text).unwrap();
        c.allow_loopback = true;
        c
    }

    /// An agent on loopback, and what it logged.
    fn agent(c: Ceiling) -> (AgentAddr, Arc<Mutex<Vec<String>>>) {
        agent_on(c, crate::fake::Inbound::default())
    }

    /// An agent whose own network (a FakeNet) keeps its announcements in `inbound`.
    fn agent_on(c: Ceiling, inbound: crate::fake::Inbound) -> (AgentAddr, Arc<Mutex<Vec<String>>>) {
        let listener = Listener::bind(&AgentAddr::Tcp("127.0.0.1:0".parse().unwrap())).unwrap();
        let addr = AgentAddr::Tcp(listener.local_addr().unwrap());
        let logged = Arc::new(Mutex::new(Vec::new()));
        let l = logged.clone();
        let net: NetFactory = Arc::new(move || Box::new(FakeNet::new().with_inbound(inbound.clone())));
        let agent = Agent::new(c, net).with_log(move |m| l.lock().unwrap().push(m.to_string()));
        std::thread::spawn(move || Arc::new(agent).serve(listener));
        (addr, logged)
    }

    /// A device on loopback that answers each line with "echo: <line>", and an HTTP one.
    fn echo_device() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut r = std::io::BufReader::new(s.try_clone().unwrap());
                    let mut w = s;
                    w.write_all(b"hello\n").ok();
                    let mut line = String::new();
                    while std::io::BufRead::read_line(&mut r, &mut line).unwrap_or(0) > 0 {
                        w.write_all(format!("echo: {line}").as_bytes()).ok();
                        line.clear();
                    }
                });
            }
        });
        port
    }

    fn http_device() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                let body = format!("you asked for {path}");
                write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).ok();
            }
        });
        port
    }

    fn read_until(s: &mut Box<dyn Stream>, want: &str) -> String {
        let mut got = Vec::new();
        let end = Instant::now() + Duration::from_secs(5);
        while !String::from_utf8_lossy(&got).contains(want) && Instant::now() < end {
            got.extend(s.read(4096, Duration::from_millis(200)).unwrap());
        }
        String::from_utf8_lossy(&got).to_string()
    }

    const LOOP: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    #[test]
    fn carries_a_connection_and_a_request() {
        let (dev, web) = (echo_device(), http_device());
        let (addr, _) = agent(ceiling(""));
        let mut net = AgentNet::new(addr, "dev.example.plugin");
        let (mut s, fp) =
            net.tcp_connect("dev", LOOP, dev, None, None, &PinCheck::None, Duration::from_secs(2)).unwrap();
        assert!(fp.is_none());
        assert!(read_until(&mut s, "hello\n").starts_with("hello"));
        s.write(b"ping\n").unwrap();
        assert!(read_until(&mut s, "echo: ping\n").contains("echo: ping"));

        let req =
            HttpRequest { method: "GET".into(), url: format!("http://dev:{web}/status?x=1"), ..Default::default() };
        let (resp, _) = net.fetch(&req, None, Some(LOOP), &PinCheck::None).unwrap();
        assert_eq!((resp.status, String::from_utf8(resp.body).unwrap()), (200, "you asked for /status?x=1".into()));
    }

    #[test]
    fn ping_says_whether_the_agent_answers() {
        let (addr, _) = agent(ceiling(""));
        assert!(AgentNet::new(addr, "ping").ping().is_ok());
        let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let err = AgentNet::new(AgentAddr::Tcp(nobody), "ping").ping().unwrap_err();
        assert!(matches!(&err, LanError::Unavailable(m) if m.contains("can't reach the LAN agent")), "{err:?}");
    }

    #[test]
    fn readable_says_when_bytes_wait() {
        let dev = echo_device();
        let (addr, _) = agent(ceiling(""));
        let mut net = AgentNet::new(addr, "p");
        let (mut s, _) =
            net.tcp_connect("dev", LOOP, dev, None, None, &PinCheck::None, Duration::from_secs(2)).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while !s.readable() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(read_until(&mut s, "hello\n"), "hello\n", "the byte read ahead comes first");
        assert!(!s.readable());
    }

    fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn listens_for_a_plugin_and_hands_over_its_clients() {
        let (addr, _) = agent(ceiling(""));
        let mut net = AgentNet::new(addr, "bridge");
        let port = free_port();
        let mut acceptor = net.listen(port).unwrap();
        assert!(acceptor.accept(Duration::from_millis(50)).unwrap().is_none(), "nobody yet");

        let mut phone = TcpStream::connect(("127.0.0.1", port)).unwrap();
        phone.write_all(b"GET /accessories\n").unwrap();
        eventually("the client is pending", || acceptor.pending());
        let (mut s, peer) = acceptor.accept(Duration::from_secs(2)).unwrap().unwrap();
        assert_eq!(peer, LOOP);
        assert_eq!(read_until(&mut s, "\n"), "GET /accessories\n");
        s.write(b"200 OK\n").unwrap();
        let mut got = [0u8; 7];
        phone.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"200 OK\n");

        // Two at once, each its own connection.
        let mut a = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut b = TcpStream::connect(("127.0.0.1", port)).unwrap();
        a.write_all(b"a\n").unwrap();
        b.write_all(b"b\n").unwrap();
        let mut seen: Vec<String> = (0..2)
            .map(|_| {
                let (mut s, _) = acceptor.accept(Duration::from_secs(2)).unwrap().unwrap();
                read_until(&mut s, "\n")
            })
            .collect();
        seen.sort();
        assert_eq!(seen, ["a\n", "b\n"]);

        // Closing the listener frees the port.
        drop(acceptor);
        eventually("the port is free again", || TcpListener::bind(("127.0.0.1", port)).is_ok());
    }

    #[test]
    fn listening_keeps_to_its_ceiling() {
        let (addr, logged) = agent(ceiling("listen_ports = [21070]"));
        let mut net = AgentNet::new(addr, "bridge");
        let err = net.listen(free_port()).err().unwrap();
        assert!(matches!(&err, LanError::Denied(m) if m.contains("listen ports")), "{err:?}");
        let err = net.listen(80).err().unwrap();
        assert!(matches!(&err, LanError::Denied(m) if m.contains("from 1024")), "{err:?}");
        assert_eq!(logged.lock().unwrap().len(), 2);

        // Clients from outside the LAN are turned away (here: loopback, without the test switch).
        let mut strict = Ceiling::parse("").unwrap();
        strict.allow_loopback = false;
        let (addr, logged) = agent(strict);
        let port = free_port();
        let mut acceptor = AgentNet::new(addr, "bridge").listen(port).unwrap();
        let _phone = TcpStream::connect(("127.0.0.1", port)).unwrap();
        eventually("the refusal is logged", || !logged.lock().unwrap().is_empty());
        assert!(logged.lock().unwrap()[0].contains("refused a client"), "{logged:?}");
        assert!(acceptor.accept(Duration::from_millis(50)).unwrap().is_none());
    }

    #[test]
    fn announces_with_its_own_address_until_withdrawn() {
        let inbound = crate::fake::Inbound::default();
        let (addr, _) = agent_on(ceiling(""), inbound.clone());
        let record = |port| MdnsService {
            instance_name: "Runewatt Bridge".into(),
            service_type: "_hap._tcp.local.".into(),
            hostname: "runewatt.local.".into(),
            addresses: vec!["10.9.9.9".into()],
            port,
            ..Default::default()
        };
        let mut net = AgentNet::new(addr.clone(), "bridge");
        net.advertise(&record(21070)).unwrap();
        eventually("announced", || inbound.advert("_hap._tcp.local.").is_some());
        let a = inbound.advert("_hap._tcp.local.").unwrap();
        assert_eq!(
            (a.addresses, a.port),
            (vec!["192.168.1.2".to_string()], 21070),
            "the agent's address, not the core's"
        );

        // Replacing it keeps the new one, whenever the old one's connection is noticed closing.
        net.advertise(&record(21071)).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(inbound.advert("_hap._tcp.local.").map(|a| a.port), Some(21071));

        net.withdraw("_hap._tcp.local.", "Runewatt Bridge");
        eventually("withdrawn", || inbound.adverts().is_empty());

        // A plugin that goes away takes its announcements with it.
        let mut other = AgentNet::new(addr, "bridge");
        other.advertise(&record(21072)).unwrap();
        eventually("announced again", || !inbound.adverts().is_empty());
        drop(other);
        eventually("withdrawn with the plugin", || inbound.adverts().is_empty());
    }

    #[test]
    fn carries_datagrams_both_ways() {
        let (addr, _) = agent(ceiling(""));
        let mut d = AgentNet::new(addr, "lights").udp_bind(0).unwrap();
        assert_ne!(d.local_port(), 0);
        assert!(d.recv(Duration::ZERO).unwrap().is_none(), "nothing waiting");

        let bulb = UdpSocket::bind("127.0.0.1:0").unwrap();
        bulb.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let bulb_port = bulb.local_addr().unwrap().port();
        d.send_to(LOOP, bulb_port, b"{\"method\":\"get_prop\"}").unwrap();
        let mut buf = [0u8; 64];
        let (n, from) = bulb.recv_from(&mut buf).unwrap();
        assert_eq!((&buf[..n], from.port()), (&b"{\"method\":\"get_prop\"}"[..], d.local_port()));

        for reply in [&b"on"[..], b"", &[7u8; 1400][..]] {
            bulb.send_to(reply, from).unwrap();
            assert_eq!(d.recv(Duration::from_secs(5)).unwrap(), Some((LOOP, bulb_port, reply.to_vec())));
        }
        // Broadcasts and multicasts stay on this machine in tests; they're accepted all the same.
        d.broadcast(38899, b"discover").unwrap();
        d.multicast("239.255.255.250".parse().unwrap(), 1982, b"M-SEARCH").unwrap();

        let port = d.local_port();
        drop(d);
        eventually("the port is free again", || UdpSocket::bind(("127.0.0.1", port)).is_ok());
    }

    #[test]
    fn scoped_ipv6_agent_roundtrip_oversize_and_cleanup() {
        let (addr, _) = agent(ceiling(""));
        let mut d = AgentNet::new(addr, "matter").udp_bind_ipv6(0).unwrap();
        let bulb = UdpSocket::bind("[::1]:0").unwrap();
        bulb.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let SocketAddr::V6(destination) = bulb.local_addr().unwrap() else { panic!("IPv6 socket") };
        d.send_to(destination, b"request").unwrap();
        let mut buf = [0; 32];
        let (n, from) = bulb.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"request");
        assert_eq!(from.port(), d.local_port());
        bulb.send_to(&[0; 2049], from).unwrap();
        assert!(d.recv(Duration::from_millis(100)).unwrap().is_none(), "oversized packets are dropped whole");
        bulb.send_to(&[7; 1583], from).unwrap();
        assert_eq!(d.recv(Duration::from_millis(100)).unwrap(), Some((destination, vec![7; 1583])));
        let port = d.local_port();
        drop(d);
        eventually("IPv6 UDP port closes with agent control line", || {
            UdpSocket::bind((Ipv6Addr::LOCALHOST, port)).is_ok()
        });
    }

    #[test]
    fn scoped_ipv6_agent_rejects_destinations_outside_ceiling() {
        let (addr, _) = agent(ceiling("allowed_subnets = [\"fd00::/64\"]\nudp_ports = [5540]"));
        let mut net = AgentNet::new(addr, "matter");
        assert!(net.udp_bind_ipv6(5541).is_err());
        assert!(net.udp_bind_ipv6(5353).is_err());
        let mut d = net.udp_bind_ipv6(0).unwrap();
        for (ip, port, scope) in
            [("::1", 5540, 0), ("fd00::1", 5541, 0), ("fe80::1", 5540, 12), ("2001:4860::1", 5540, 0)]
        {
            let destination = std::net::SocketAddrV6::new(ip.parse().unwrap(), port, 0, scope);
            assert!(matches!(d.send_to(destination, b"denied"), Err(LanError::Denied(_))), "{ip}");
        }
        let destination = std::net::SocketAddrV6::new("fd00::1".parse().unwrap(), 5540, 0, 0);
        assert!(d.send_to(destination, &[0; 1233]).is_err());
    }

    #[test]
    fn datagrams_keep_to_its_ceiling() {
        let (addr, logged) = agent(ceiling("allowed_subnets = [\"192.168.20.0/24\"]\nudp_ports = [6666]"));
        let mut net = AgentNet::new(addr, "plugs");
        let err = net.udp_bind(free_port()).err().unwrap();
        assert!(matches!(&err, LanError::Denied(m) if m.contains("UDP ports")), "{err:?}");
        let err = net.udp_bind(500).err().unwrap();
        assert!(matches!(&err, LanError::Denied(m) if m.contains("from 1024")), "{err:?}");
        let err = net.udp_bind_multicast("239.0.1.251".parse().unwrap(), 25353).err().unwrap();
        assert!(matches!(err, LanError::Denied(_)), "multicast receiver must respect agent port ceiling");
        let err = net.udp_bind_multicast("192.168.20.5".parse().unwrap(), 6666).err().unwrap();
        assert!(matches!(err, LanError::Denied(_)), "new request must validate the group before binding");

        // Loopback is outside the allowed subnet here: nothing goes out, nothing comes in.
        let mut d = net.udp_bind(0).unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").unwrap();
        other.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        d.send_to(LOOP, other.local_addr().unwrap().port(), b"x").unwrap();
        eventually("the refusal is logged", || logged.lock().unwrap().iter().any(|m| m.contains("refused a datagram")));
        assert!(other.recv_from(&mut [0u8; 8]).is_err(), "nothing arrived");
        other.send_to(b"y", ("127.0.0.1", d.local_port())).unwrap();
        assert_eq!(d.recv(Duration::from_millis(300)).unwrap(), None);
        d.multicast("192.168.20.5".parse().unwrap(), 1, b"z").unwrap();
        eventually("a non-group multicast is refused", || {
            logged.lock().unwrap().iter().any(|m| m.contains("isn't a multicast group"))
        });
    }

    #[test]
    fn keeps_to_its_ceiling() {
        let dev = echo_device();
        let connect = |c: Ceiling, ip: IpAddr, port: u16| {
            let (addr, logged) = agent(c);
            let r = AgentNet::new(addr, "p").tcp_connect(
                "x",
                ip,
                port,
                None,
                None,
                &PinCheck::None,
                Duration::from_secs(1),
            );
            (r.err(), logged.lock().unwrap().clone())
        };
        let (err, logged) = connect(ceiling("allowed_subnets = [\"192.168.20.0/24\"]"), LOOP, dev);
        assert!(matches!(&err, Some(LanError::Denied(m)) if m.contains("allowed subnets")), "{err:?}");
        assert!(logged[0].contains("allowed subnets"), "{logged:?}");
        let (err, _) = connect(ceiling("allowed_ports = [80, 443]"), LOOP, dev);
        assert!(matches!(&err, Some(LanError::Denied(m)) if m.contains("allowed ports")), "{err:?}");
        let (err, _) = connect(ceiling("deny = [\"127.0.0.1\"]"), LOOP, dev);
        assert!(matches!(&err, Some(LanError::Denied(m)) if m.contains("deny list")), "{err:?}");
        // Without the test switch, loopback is out of bounds like everywhere else.
        let (err, _) = connect(Ceiling::parse("").unwrap(), LOOP, dev);
        assert!(matches!(&err, Some(LanError::Denied(m)) if m.contains("loopback")), "{err:?}");
        let (err, _) = connect(ceiling("rate.connects_per_minute = 0"), LOOP, dev);
        assert!(matches!(err, Some(LanError::LimitExceeded(_))), "{err:?}");
    }

    #[test]
    fn internet_hosts_on_443_only_and_as_the_agent_resolves_them() {
        let c = Ceiling::parse("internet_hosts = [\"*.example.com\", \"api.other.net\"]").unwrap();
        let ip: IpAddr = "93.184.216.34".parse().unwrap();
        let resolves = |h: &str| if h == "api.example.com" { vec!["93.184.216.34".parse().unwrap()] } else { vec![] };
        assert!(c.check_connect("api.example.com", ip, 443, resolves).is_ok());
        assert!(c.check_connect("API.Example.com.", ip, 443, |_| vec![ip]).is_ok());
        let denied = |r: Result<(), LanError>, has: &str| matches!(r, Err(LanError::Denied(m)) if m.contains(has));
        assert!(denied(c.check_connect("api.example.com", ip, 80, resolves), "port 443"));
        assert!(denied(c.check_connect("example.com", ip, 443, |_| vec![ip]), "internet hosts"));
        assert!(denied(c.check_connect("evil.net", ip, 443, |_| vec![ip]), "internet hosts"));
        assert!(denied(c.check_connect("api.other.net", ip, 443, |_| vec![]), "isn't an address of"));
        assert!(denied(c.check_connect("x", "169.254.169.254".parse().unwrap(), 80, |_| vec![]), "metadata"));
    }

    #[test]
    fn ceiling_file() {
        let c = Ceiling::parse(
            "allowed_subnets = [\"192.168.20.0/24\", \"fd00::/8\"]\nallowed_ports = [80]\ndeny = [\"192.168.20.1\"]\nlisten_ports = [21070]\nudp_ports = [6666]\nadvertise_ip = \"192.168.20.2\"\nrate.connects_per_minute = 30\n",
        )
        .unwrap();
        assert_eq!(c.rate.connects_per_minute, 30);
        assert_eq!((c.listen_ports.as_slice(), c.advertise_ip), (&[21070][..], Some("192.168.20.2".parse().unwrap())));
        assert!(c.check_listen(21070).is_ok() && c.check_listen(21071).is_err());
        assert!(c.check_udp(6666).is_ok() && c.check_udp(0).is_ok() && c.check_udp(6667).is_err());
        assert!(c.check_connect("a", "192.168.20.7".parse().unwrap(), 80, |_| vec![]).is_ok());
        assert!(c.check_connect("a", "192.168.21.7".parse().unwrap(), 80, |_| vec![]).is_err());
        assert!(c.check_connect("a", "192.168.20.1".parse().unwrap(), 80, |_| vec![]).is_err());
        assert!(c.check_connect("a", "fd12::5".parse().unwrap(), 80, |_| vec![]).is_ok());
        assert!(Ceiling::parse("allowed_subnets = [\"192.168.20.0\"]").unwrap_err().contains("subnet such as"));
        assert!(Ceiling::parse("allowed_subnet = []").is_err(), "a misspelled key is an error, not ignored");
        assert_eq!(Ceiling::parse("").unwrap().rate.connects_per_minute, 120);
    }

    #[test]
    fn addresses() {
        assert_eq!(
            AgentAddr::parse("/run/runewatt-agent/agent.sock"),
            Ok(AgentAddr::Unix("/run/runewatt-agent/agent.sock".into()))
        );
        assert_eq!(AgentAddr::parse("tcp://10.0.0.2:9300"), Ok(AgentAddr::Tcp("10.0.0.2:9300".parse().unwrap())));
        assert!(AgentAddr::parse("tcp://nowhere").is_err());
        assert!(AgentAddr::parse(" ").is_err());
    }

    #[test]
    fn discovery_answers_are_kept_to_the_lan() {
        let c = ceiling("allowed_subnets = [\"192.168.20.0/24\"]");
        let svc = |addrs: &[&str]| MdnsService {
            addresses: addrs.iter().map(ToString::to_string).collect(),
            ..Default::default()
        };
        assert_eq!(c.keep_mdns(svc(&["192.168.20.5", "10.0.0.5"])).unwrap().addresses, ["192.168.20.5"]);
        assert!(c.keep_mdns(svc(&["8.8.8.8"])).is_none());
        assert!(c.keep_ssdp(&SsdpResponse { address: "192.168.20.9".into(), ..Default::default() }));
        assert!(!c.keep_ssdp(&SsdpResponse { address: "192.168.1.9".into(), ..Default::default() }));
    }
}
