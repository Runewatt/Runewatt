//! In-process device simulators for tests: HTTP, TCP and UDP fakes, mDNS/SSDP
//! answers, DNS overrides, certificate fingerprints, and inbound clients for
//! plugins that listen.

use crate::net::{
    Accepted, Acceptor, Datagrams, Identity, Network, PeerFingerprint, PinCheck, Received, Stream, parse_mac,
    sha256_hex, url_host,
};
use crate::types::{
    HttpRequest, HttpResponse, LanError, MdnsService, ScopedMdnsService, SsdpResponse, TlsOptions, Trust,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
mod udp_ipv6;
pub use udp_ipv6::FakeUdp6;

/// A simplified request as seen by fake devices.
#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    pub url: String,
    pub scheme: String,
    pub host: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn q(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    /// Parse an x-www-form-urlencoded body.
    pub fn form(&self, name: &str) -> Option<String> {
        parse_query(&self.text()).into_iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }
    pub fn is(&self, method: &str, path: &str) -> bool {
        self.method == method && self.path == path
    }
}

#[derive(Debug, Clone)]
pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn json(status: u16, v: &Value) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: v.to_string().into_bytes(),
        }
    }
    pub fn text(status: u16, s: &str) -> Self {
        Self { status, headers: vec![("content-type".into(), "text/plain".into())], body: s.as_bytes().to_vec() }
    }
    pub fn xml(s: &str) -> Self {
        Self {
            status: 200,
            headers: vec![("content-type".into(), "text/xml; charset=\"utf-8\"".into())],
            body: s.as_bytes().to_vec(),
        }
    }
    pub fn not_found() -> Self {
        Self::text(404, "not found")
    }
    /// No answer in time: the request fails the way a real one does when the device stays
    /// silent past the timeout.
    pub fn timeout() -> Self {
        Self { status: 0, headers: vec![], body: vec![] }
    }
}

pub trait FakeHttp: Send {
    fn handle(&mut self, req: &Req) -> Resp;
}

impl<F: FnMut(&Req) -> Resp + Send> FakeHttp for F {
    fn handle(&mut self, req: &Req) -> Resp {
        self(req)
    }
}

/// What a fake device sees about an incoming TCP connection.
#[derive(Debug, Clone)]
pub struct ConnInfo {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    /// The client certificate presented (from the host keystore), if any.
    pub client_cert: Option<String>,
}

/// One TCP connection's view of a fake device.
pub trait FakeTcpSession: Send {
    /// Bytes the device sends immediately on accept (e.g. JVC "PJ_OK").
    fn greeting(&mut self) -> Vec<u8> {
        vec![]
    }
    /// Bytes the device sends back in response to `data`. Return None to close.
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>>;
    /// Unsolicited bytes (push events), polled whenever the plugin reads.
    fn poll(&mut self) -> Vec<u8> {
        vec![]
    }
    /// True once the device has hung up (checked after `poll`).
    fn is_closed(&self) -> bool {
        false
    }
}

type WolHook = ([u8; 6], Box<dyn FnMut() + Send>);
type TcpFactory = Box<dyn FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send>;

#[derive(Default)]
pub struct FakeNet {
    http: HashMap<String, Box<dyn FakeHttp>>,
    tcp: HashMap<(String, u16), TcpFactory>,
    mdns: Vec<MdnsService>,
    /// Scoped IPv6 answers; `None` makes the backend report scoped discovery unsupported.
    mdns6: Option<Vec<ScopedMdnsService>>,
    ssdp: Vec<SsdpResponse>,
    dns: HashMap<String, Vec<IpAddr>>,
    auto_ip: u8,
    /// Certificate fingerprint a host (or host:port) presents. Defaults to a
    /// stable per-target value; override to simulate a swapped device / MITM.
    certs: HashMap<String, String>,
    wol: Vec<WolHook>,
    /// Scheme+host pairs that must use a particular trust (asserts plugins pin correctly).
    pub required_trust: HashMap<String, fn(&Trust) -> bool>,
    inbound: Inbound,
    udp: FakeUdp,
    udp6: FakeUdp6,
}

// ----------------------------------------------------------------- udp ----

/// A UDP device: given a datagram, the datagrams it answers with (from its own address and port).
type UdpDevice = Box<dyn FnMut(&[u8]) -> Vec<Vec<u8>> + Send>;

struct FakeDevice {
    answer: UdpDevice,
    /// The local port it answers to, whoever sent; `None` answers the sender.
    reply_to: Option<u16>,
    reply_group: Option<std::net::Ipv4Addr>,
}

#[derive(Default)]
struct FakeUdpState {
    devices: BTreeMap<(IpAddr, u16), FakeDevice>,
    sent: Vec<Received>,
    strays: VecDeque<Received>,
    /// Datagrams waiting, by the local port they were sent to.
    mailboxes: HashMap<u16, VecDeque<Received>>,
    /// Local ports bound now.
    bound: HashSet<u16>,
    groups: HashMap<u16, std::net::Ipv4Addr>,
    next_port: u16,
}

impl FakeUdpState {
    /// Run device `key` on `data` and post its answers.
    fn deliver(&mut self, key: (IpAddr, u16), from_port: u16, data: &[u8]) {
        let Some(d) = self.devices.get_mut(&key) else { return };
        let to = d.reply_to.unwrap_or(from_port);
        let answers = (d.answer)(data);
        // Answers to a port no one has bound are lost, as on a real network.
        if self.bound.contains(&to) && d.reply_group.is_none_or(|g| self.groups.get(&to) == Some(&g)) {
            self.mailboxes.entry(to).or_default().extend(answers.into_iter().map(|r| (key.0, key.1, r)));
        }
    }
}

/// A FakeNet's UDP side, for tests to see what was sent and to inject datagrams.
#[derive(Clone, Default)]
pub struct FakeUdp(Arc<Mutex<FakeUdpState>>);

impl FakeUdp {
    /// Every datagram plugins sent, in order: (address, port, data). Broadcasts show as
    /// 255.255.255.255, multicasts as their group.
    pub fn sent(&self) -> Vec<Received> {
        self.0.lock().unwrap().sent.clone()
    }
    /// A datagram from `ip`:`port` that no one asked for; the next socket to receive gets it,
    /// ahead of any answers waiting for that socket.
    pub fn stray(&self, ip: &str, port: u16, data: &[u8]) {
        self.0.lock().unwrap().strays.push_back((ip.parse().expect("ip"), port, data.to_vec()));
    }
}

struct FakeDatagrams {
    udp: FakeUdp,
    port: u16,
}

impl Drop for FakeDatagrams {
    fn drop(&mut self) {
        let mut st = self.udp.0.lock().unwrap();
        st.bound.remove(&self.port);
        st.groups.remove(&self.port);
        st.mailboxes.remove(&self.port);
    }
}

impl Datagrams for FakeDatagrams {
    fn local_port(&self) -> u16 {
        self.port
    }

    fn send_to(&mut self, ip: IpAddr, port: u16, data: &[u8]) -> Result<(), LanError> {
        let mut st = self.udp.0.lock().unwrap();
        st.sent.push((ip, port, data.to_vec()));
        st.deliver((ip, port), self.port, data);
        Ok(())
    }

    fn broadcast(&mut self, port: u16, data: &[u8]) -> Result<(), LanError> {
        self.send_to_all(IpAddr::V4(std::net::Ipv4Addr::BROADCAST), port, data)
    }

    /// Every device on `port` hears it, as for a broadcast.
    fn multicast(&mut self, group: std::net::Ipv4Addr, port: u16, data: &[u8]) -> Result<(), LanError> {
        self.send_to_all(IpAddr::V4(group), port, data)
    }

    /// Strays first: they were already waiting when the answers to this socket's sends came.
    fn recv(&mut self, _timeout: Duration) -> Result<Option<Received>, LanError> {
        let mut st = self.udp.0.lock().unwrap();
        let port = self.port;
        Ok(st.strays.pop_front().or_else(|| st.mailboxes.get_mut(&port)?.pop_front()))
    }
}

impl FakeDatagrams {
    fn send_to_all(&self, shown_as: IpAddr, port: u16, data: &[u8]) -> Result<(), LanError> {
        let mut st = self.udp.0.lock().unwrap();
        st.sent.push((shown_as, port, data.to_vec()));
        let keys: Vec<(IpAddr, u16)> = st.devices.keys().filter(|(_, p)| *p == port).copied().collect();
        for k in keys {
            st.deliver(k, self.port, data);
        }
        Ok(())
    }
}

// ------------------------------------------------------------- inbound ----

#[derive(Default)]
struct PipeState {
    c2s: VecDeque<u8>,
    s2c: VecDeque<u8>,
    client_closed: bool,
    server_closed: bool,
}

#[derive(Clone, Default)]
struct Pipe(Arc<Mutex<PipeState>>);

/// The test's side of an inbound connection (it plays the remote client).
pub struct ClientEnd(Pipe);

impl ClientEnd {
    pub fn write(&self, data: &[u8]) {
        self.0.0.lock().unwrap().c2s.extend(data);
    }
    /// Everything the plugin has written so far.
    pub fn read(&self) -> Vec<u8> {
        self.0.0.lock().unwrap().s2c.drain(..).collect()
    }
    pub fn close(&self) {
        self.0.0.lock().unwrap().client_closed = true;
    }
    /// The plugin dropped (closed) the connection.
    pub fn is_closed(&self) -> bool {
        self.0.0.lock().unwrap().server_closed
    }
}

impl Drop for ClientEnd {
    fn drop(&mut self) {
        self.close();
    }
}

/// The plugin's side. With `socket_like`, reads wait for data (up to their timeout) the way
/// a real socket does; otherwise they return at once, as every in-process simulator does.
struct ServerEnd(Pipe, bool);

/// Wait (polling) until `ready` or `timeout`; true if ready.
fn wait_until(timeout: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if ready() {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

impl Stream for ServerEnd {
    fn write(&mut self, data: &[u8]) -> Result<(), LanError> {
        let mut p = self.0.0.lock().unwrap();
        if p.client_closed {
            return Err(LanError::Unavailable("connection closed by peer".into()));
        }
        p.s2c.extend(data);
        Ok(())
    }
    fn read(&mut self, max: usize, t: Duration) -> Result<Vec<u8>, LanError> {
        if self.1 {
            wait_until(t, || {
                let p = self.0.0.lock().unwrap();
                !p.c2s.is_empty() || p.client_closed
            });
        }
        let mut p = self.0.0.lock().unwrap();
        if p.c2s.is_empty() && p.client_closed {
            return Err(LanError::Unavailable("connection closed by peer".into()));
        }
        let n = max.min(p.c2s.len());
        Ok(p.c2s.drain(..n).collect())
    }
    fn readable(&mut self) -> bool {
        let p = self.0.0.lock().unwrap();
        !p.c2s.is_empty() || p.client_closed
    }
}

impl Drop for ServerEnd {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().server_closed = true;
    }
}

#[derive(Default)]
struct InboundState {
    listening: std::collections::BTreeSet<u16>,
    pending: HashMap<u16, VecDeque<(Pipe, IpAddr)>>,
    adverts: Vec<MdnsService>,
    socket_like: bool,
}

/// Shared handle onto a FakeNet's listeners and advertisements, kept by tests
/// after the FakeNet moves into the harness.
#[derive(Clone, Default)]
pub struct Inbound(Arc<Mutex<InboundState>>);

impl Inbound {
    /// Connect to a plugin's listener as a client at `from` (e.g. an iPhone at 192.168.1.50).
    pub fn connect(&self, port: u16, from: &str) -> Result<ClientEnd, String> {
        let mut st = self.0.lock().unwrap();
        if !st.listening.contains(&port) {
            return Err(format!("nothing is listening on port {port}"));
        }
        let pipe = Pipe::default();
        st.pending.entry(port).or_default().push_back((pipe.clone(), from.parse().map_err(|e| format!("{e}"))?));
        Ok(ClientEnd(pipe))
    }
    pub fn listening(&self) -> Vec<u16> {
        self.0.lock().unwrap().listening.iter().copied().collect()
    }
    pub fn adverts(&self) -> Vec<MdnsService> {
        self.0.lock().unwrap().adverts.clone()
    }
    pub fn advert(&self, service_type: &str) -> Option<MdnsService> {
        self.adverts().into_iter().find(|a| a.service_type == service_type)
    }
}

struct FakeAcceptor {
    inbound: Inbound,
    port: u16,
}

impl Acceptor for FakeAcceptor {
    fn accept(&mut self, t: Duration) -> Result<Option<Accepted>, LanError> {
        if self.inbound.0.lock().unwrap().socket_like {
            wait_until(t, || self.pending());
        }
        let mut st = self.inbound.0.lock().unwrap();
        let socket_like = st.socket_like;
        Ok(st
            .pending
            .get_mut(&self.port)
            .and_then(VecDeque::pop_front)
            .map(|(p, ip)| (Box::new(ServerEnd(p, socket_like)) as Box<dyn Stream>, ip)))
    }
    fn pending(&mut self) -> bool {
        self.inbound.0.lock().unwrap().pending.get(&self.port).is_some_and(|q| !q.is_empty())
    }
}

impl Drop for FakeAcceptor {
    fn drop(&mut self) {
        self.inbound.0.lock().unwrap().listening.remove(&self.port);
    }
}

/// A FakeTcpSession that connects one plugin's outbound TCP to another plugin's
/// listener (two harnesses in one test). `pump` runs the listening plugin
/// (e.g. advances its harness) so it can answer synchronously.
pub struct Bridged {
    client: ClientEnd,
    pump: Box<dyn FnMut() + Send>,
}

impl FakeTcpSession for Bridged {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.client.write(data);
        (self.pump)();
        if self.client.is_closed() {
            let rest = self.client.read();
            return if rest.is_empty() { None } else { Some(rest) };
        }
        Some(self.client.read())
    }
    fn poll(&mut self) -> Vec<u8> {
        (self.pump)();
        self.client.read()
    }
    fn is_closed(&self) -> bool {
        self.client.is_closed()
    }
}

impl Inbound {
    /// Factory for FakeNet::tcp: each outbound connection becomes an inbound one here.
    pub fn bridge(
        &self,
        port: u16,
        from: &str,
        pump: impl FnMut() + Send + Clone + 'static,
    ) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let me = self.clone();
        let from = from.to_string();
        move || {
            let client = me.connect(port, &from).expect("listener");
            Box::new(Bridged { client, pump: Box::new(pump.clone()) }) as Box<dyn FakeTcpSession>
        }
    }
}

impl FakeNet {
    pub fn new() -> Self {
        Self::default()
    }
    /// Inbound connections behave like real sockets: `accept` and reads wait (up to their
    /// timeout) for a client instead of returning at once. For hosts that wait on other
    /// threads (async plugins); the deterministic harness wants the default.
    pub fn socket_like_inbound(self) -> Self {
        self.inbound.0.lock().unwrap().socket_like = true;
        self
    }
    /// Handle for connecting to this network's listeners and reading its advertisements.
    pub fn inbound(&self) -> Inbound {
        self.inbound.clone()
    }
    /// Share another FakeNet's listeners and advertisements (one network made many times).
    pub fn with_inbound(mut self, inbound: Inbound) -> Self {
        self.inbound = inbound;
        self
    }
    pub fn http(mut self, host: &str, dev: impl FakeHttp + 'static) -> Self {
        self.http.insert(host.to_ascii_lowercase(), Box::new(dev));
        self
    }
    /// Register a TCP device. The factory may return None to refuse a connection.
    pub fn tcp(
        mut self,
        host: &str,
        port: u16,
        mut factory: impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static,
    ) -> Self {
        self.tcp.insert((host.to_ascii_lowercase(), port), Box::new(move |_| Some(factory())));
        self
    }
    /// Register a TCP device that inspects the connection (TLS, client cert).
    pub fn tcp_with(
        mut self,
        host: &str,
        port: u16,
        factory: impl FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send + 'static,
    ) -> Self {
        self.tcp.insert((host.to_ascii_lowercase(), port), Box::new(factory));
        self
    }
    pub fn mdns(mut self, s: MdnsService) -> Self {
        self.mdns.push(s);
        self
    }
    pub fn mdns6(mut self, s: ScopedMdnsService) -> Self {
        self.mdns6.get_or_insert_with(Vec::new).push(s);
        self
    }
    pub fn ssdp(mut self, s: SsdpResponse) -> Self {
        self.ssdp.push(s);
        self
    }
    /// Fake DNS: make `name` resolve to these addresses (e.g. to test rebinding).
    pub fn dns(mut self, name: &str, ips: &[&str]) -> Self {
        self.dns.insert(name.to_ascii_lowercase(), ips.iter().map(|s| s.parse().unwrap()).collect());
        self
    }
    /// Override the certificate fingerprint presented by `target` ("host" or "host:port").
    pub fn cert(mut self, target: &str, sha256_hex: &str) -> Self {
        self.certs.insert(target.to_ascii_lowercase(), sha256_hex.into());
        self
    }
    pub fn set_cert(&mut self, target: &str, sha256_hex: &str) {
        self.certs.insert(target.to_ascii_lowercase(), sha256_hex.into());
    }
    /// Run `f` when a magic packet for `mac` is sent.
    pub fn on_wol(mut self, mac: &str, f: impl FnMut() + Send + 'static) -> Self {
        self.wol.push((parse_mac(mac).expect("mac"), Box::new(f)));
        self
    }
    /// Register a UDP device at `ip`:`port`: `f` gets each datagram sent to it (or broadcast to
    /// its port) and returns its answers.
    pub fn udp(self, ip: &str, port: u16, f: impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static) -> Self {
        let d = FakeDevice { answer: Box::new(f), reply_to: None, reply_group: None };
        self.udp.0.lock().unwrap().devices.insert((ip.parse().expect("ip"), port), d);
        self
    }

    /// Like [`FakeNet::udp`], for a device that sends its answers to local port `reply_to`
    /// whoever asked (Govee answers to 4002). They're lost if no socket is bound there.
    pub fn udp_replying_to(
        self,
        ip: &str,
        port: u16,
        reply_to: u16,
        f: impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static,
    ) -> Self {
        let d = FakeDevice { answer: Box::new(f), reply_to: Some(reply_to), reply_group: None };
        self.udp.0.lock().unwrap().devices.insert((ip.parse().expect("ip"), port), d);
        self
    }
    /// Replies addressed to a multicast group are delivered only to a joined receiver.
    pub fn udp_multicast_replying_to(
        self,
        ip: &str,
        port: u16,
        group: &str,
        reply_to: u16,
        f: impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static,
    ) -> Self {
        let d = FakeDevice {
            answer: Box::new(f),
            reply_to: Some(reply_to),
            reply_group: Some(group.parse().expect("group")),
        };
        self.udp.0.lock().unwrap().devices.insert((ip.parse().expect("ip"), port), d);
        self
    }
    /// Handle for reading what was sent over UDP and injecting datagrams.
    pub fn udp_handle(&self) -> FakeUdp {
        self.udp.clone()
    }

    fn fingerprint(&self, target: &str) -> String {
        self.certs.get(target).cloned().unwrap_or_else(|| sha256_hex(format!("fake-cert:{target}").as_bytes()))
    }
}

impl Network for FakeNet {
    fn resolve(&mut self, host: &str) -> Result<Vec<IpAddr>, LanError> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![ip]);
        }
        let h = host.trim_end_matches('.').to_ascii_lowercase();
        if let Some(ips) = self.dns.get(&h) {
            return Ok(ips.clone());
        }
        // Named fake devices get a stable private address.
        let known = self.http.contains_key(&h) || self.tcp.keys().any(|(n, _)| *n == h);
        if known {
            self.auto_ip += 1;
            let ip: IpAddr = format!("192.168.250.{}", self.auto_ip).parse().unwrap();
            self.dns.insert(h, vec![ip]);
            return Ok(vec![ip]);
        }
        Err(LanError::Unavailable(format!("cannot resolve {host}")))
    }

    fn fetch(
        &mut self,
        req: &HttpRequest,
        lan: Option<&TlsOptions>,
        _ip: Option<IpAddr>,
        pin: &PinCheck,
    ) -> Result<(HttpResponse, PeerFingerprint), LanError> {
        let r = to_req(req)?;
        if let (Some(check), Some(tls)) = (self.required_trust.get(&r.host), lan)
            && r.scheme == "https"
            && !check(&tls.trust)
        {
            return Err(LanError::Unavailable(format!(
                "TLS handshake failed: {} does not accept trust {:?}",
                r.host, tls.trust
            )));
        }
        let port = crate::net::url_port(&req.url);
        let fp = (r.scheme == "https").then(|| {
            let with_port = format!("{}:{port}", r.host);
            if self.certs.contains_key(&with_port) { self.fingerprint(&with_port) } else { self.fingerprint(&r.host) }
        });
        // Pins are checked before the device sees the request.
        if let Some(fp) = &fp {
            pin.verify(fp)?;
        }
        let dev = self
            .http
            .get_mut(&r.host)
            .ok_or_else(|| LanError::Unavailable(format!("connection refused: no fake device at {}", r.host)))?;
        let resp = dev.handle(&r);
        if resp.status == 0 {
            return Err(LanError::Unavailable("request timed out".into()));
        }
        Ok((HttpResponse { status: resp.status, headers: resp.headers, body: resp.body }, fp))
    }

    fn tcp_connect(
        &mut self,
        host: &str,
        ip: IpAddr,
        port: u16,
        tls: Option<&TlsOptions>,
        identity: Option<&Identity>,
        pin: &PinCheck,
        _t: Duration,
    ) -> Result<(Box<dyn Stream>, PeerFingerprint), LanError> {
        let key = if self.tcp.contains_key(&(host.to_ascii_lowercase(), port)) {
            (host.to_ascii_lowercase(), port)
        } else {
            (ip.to_string(), port)
        };
        let info =
            ConnInfo { host: host.into(), port, tls: tls.is_some(), client_cert: identity.map(|i| i.cert_pem.clone()) };
        let fp = tls.map(|_| self.fingerprint(&format!("{}:{port}", key.0)));
        if let Some(fp) = &fp {
            pin.verify(fp)?;
        }
        let f = self
            .tcp
            .get_mut(&key)
            .ok_or_else(|| LanError::Unavailable(format!("connection refused: {host}:{port}")))?;
        let mut session =
            f(&info).ok_or_else(|| LanError::Unavailable(format!("TLS handshake rejected by {host}:{port}")))?;
        let mut inbox = VecDeque::new();
        inbox.extend(session.greeting());
        Ok((Box::new(FakeStream { session, inbox, closed: false }), fp))
    }

    fn browse_mdns(&mut self, service_type: &str, _t: Duration) -> Vec<MdnsService> {
        self.mdns.iter().filter(|s| s.service_type == service_type).cloned().collect()
    }

    fn search_ssdp(&mut self, st: &str, _t: Duration) -> Vec<SsdpResponse> {
        self.ssdp.iter().filter(|s| st == "ssdp:all" || s.search_target == st).cloned().collect()
    }

    fn send_wol(&mut self, mac: [u8; 6]) -> Result<(), LanError> {
        for (m, f) in &mut self.wol {
            if *m == mac {
                f();
            }
        }
        Ok(())
    }

    fn listen(&mut self, port: u16) -> Result<Box<dyn Acceptor>, LanError> {
        let mut st = self.inbound.0.lock().unwrap();
        if !st.listening.insert(port) {
            return Err(LanError::Unavailable(format!("port {port} is already in use")));
        }
        Ok(Box::new(FakeAcceptor { inbound: self.inbound.clone(), port }))
    }

    fn advertise(&mut self, record: &MdnsService) -> Result<(), LanError> {
        let mut st = self.inbound.0.lock().unwrap();
        st.adverts.retain(|a| !(a.service_type == record.service_type && a.instance_name == record.instance_name));
        st.adverts.push(record.clone());
        Ok(())
    }

    fn withdraw(&mut self, service_type: &str, instance: &str) {
        self.inbound
            .0
            .lock()
            .unwrap()
            .adverts
            .retain(|a| !(a.service_type == service_type && a.instance_name == instance));
    }

    fn local_ip(&self) -> Option<IpAddr> {
        Some("192.168.1.2".parse().unwrap())
    }

    fn synchronous(&self) -> bool {
        true
    }

    fn udp_bind(&mut self, port: u16) -> Result<Box<dyn Datagrams>, LanError> {
        let mut st = self.udp.0.lock().unwrap();
        let port = if port == 0 {
            st.next_port = st.next_port.max(49_151) + 1;
            st.next_port
        } else {
            port
        };
        if !st.bound.insert(port) {
            return Err(LanError::Conflict(format!("UDP port {port} is in use")));
        }
        drop(st);
        Ok(Box::new(FakeDatagrams { udp: self.udp.clone(), port }))
    }
    fn udp_bind_ipv6(&mut self, port: u16) -> Result<Box<dyn crate::net::ScopedDatagrams>, LanError> {
        self.udp6.bind(port)
    }
    fn browse_mdns_ipv6(&mut self, service_type: &str, _t: Duration) -> Result<Vec<ScopedMdnsService>, LanError> {
        let Some(found) = &self.mdns6 else {
            return Err(LanError::Unsupported("scoped IPv6 discovery is not configured in this fake".into()));
        };
        Ok(found.iter().filter(|s| s.service_type == service_type).cloned().collect())
    }
    fn udp_bind_multicast(&mut self, group: std::net::Ipv4Addr, port: u16) -> Result<Box<dyn Datagrams>, LanError> {
        let sock = self.udp_bind(port)?;
        self.udp.0.lock().unwrap().groups.insert(port, group);
        Ok(sock)
    }
}

struct FakeStream {
    session: Box<dyn FakeTcpSession>,
    inbox: VecDeque<u8>,
    closed: bool,
}

impl Stream for FakeStream {
    fn write(&mut self, data: &[u8]) -> Result<(), LanError> {
        if self.closed {
            return Err(LanError::Unavailable("connection closed by peer".into()));
        }
        match self.session.on_data(data) {
            Some(out) => self.inbox.extend(out),
            None => self.closed = true,
        }
        Ok(())
    }
    fn read(&mut self, max: usize, _timeout: Duration) -> Result<Vec<u8>, LanError> {
        if self.inbox.is_empty() && !self.closed {
            self.inbox.extend(self.session.poll());
            if self.session.is_closed() {
                self.closed = true;
            }
        }
        if self.inbox.is_empty() {
            return if self.closed {
                Err(LanError::Unavailable("connection closed by peer".into()))
            } else {
                Ok(vec![])
            };
        }
        let n = max.min(self.inbox.len());
        Ok(self.inbox.drain(..n).collect())
    }
}

fn to_req(req: &HttpRequest) -> Result<Req, LanError> {
    let (scheme, host) = url_host(&req.url).ok_or_else(|| LanError::Invalid(format!("bad url {}", req.url)))?;
    let after = req.url.split_once("://").map(|x| x.1).unwrap_or("");
    let path_q = after.find('/').map(|i| &after[i..]).unwrap_or("/");
    let (path, q) = path_q.split_once('?').unwrap_or((path_q, ""));
    Ok(Req {
        method: req.method.to_ascii_uppercase(),
        url: req.url.clone(),
        scheme,
        host,
        path: path.to_string(),
        query: parse_query(q),
        headers: req.headers.clone(),
        body: req.body.clone().unwrap_or_default(),
    })
}

pub fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|s| !s.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
