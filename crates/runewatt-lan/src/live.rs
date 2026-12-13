//! Real network access: TCP (optionally TLS via rustls), a minimal HTTP/1.1
//! client, mDNS browse/announce, SSDP search, Wake-on-LAN and UDP sockets.
//!
//! Every connection goes to the address the session already checked (no
//! second DNS lookup, so no rebinding). TLS trust is always enforced: public
//! roots or a custom CA validate the chain (and the name, unless the plugin
//! turned hostname checks off); `cert-sha256` and trust-on-first-use compare
//! the leaf fingerprint inside the handshake, before any request byte is
//! written. LAN requests never use a proxy.

use crate::net::{
    Accepted, Acceptor, Datagrams, Identity, Network, PeerFingerprint, PinCheck, Received, Stream, sha256_hex,
    url_host, url_port,
};
use crate::types::{HttpRequest, HttpResponse, LanError, MdnsService, SsdpResponse, TlsOptions, Trust};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
pub(crate) mod udp_ipv6;

/// Largest response body http-local / http.fetch will return.
pub const MAX_BODY: usize = 8 << 20;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const DEFAULT_HTTP_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct LiveNet {
    /// Override for the address announced over mDNS.
    pub advertise_ip: Option<IpAddr>,
}

impl LiveNet {
    pub fn new() -> Self {
        Self::default()
    }
}

/// `RUNEWATT_LAN_LOOPBACK=1` keeps every socket on this machine: listeners and UDP sockets bind
/// 127.0.0.1, and mDNS, SSDP, Wake-on-LAN and UDP broadcasts do nothing. The repo's `.cargo/config.toml` sets it for
/// `cargo test` and `cargo run`, so test runs never open a port on the network (on Windows that
/// asks to let each freshly built test binary through the firewall).
pub fn loopback_only() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("RUNEWATT_LAN_LOOPBACK").is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"))
    })
}

/// Every service type that answers on mDNS (the DNS-SD meta-query, RFC 6763 §9), like
/// `_airplay._tcp.local.`, lowercased.
pub fn mdns_service_types(timeout: Duration) -> Vec<String> {
    live_mdns::service_types(timeout)
}

pub(crate) fn unavailable(e: impl std::fmt::Display) -> LanError {
    LanError::Unavailable(e.to_string())
}

/// A byte stream that TLS and HTTP run over: a TCP socket to the device, or a connection to it
/// through the LAN agent ([`crate::agent`]).
pub(crate) trait Wire: Read + Write + Send + 'static {
    fn read_timeout(&self, t: Option<Duration>);
    fn write_timeout(&self, t: Option<Duration>);
}

impl Wire for TcpStream {
    fn read_timeout(&self, t: Option<Duration>) {
        self.set_read_timeout(t).ok();
    }
    fn write_timeout(&self, t: Option<Duration>) {
        self.set_write_timeout(t).ok();
    }
}

/// The HTTP timeout a request asks for, within bounds.
pub(crate) fn http_timeout(req: &HttpRequest) -> Duration {
    req.timeout_ms.map(|t| Duration::from_millis(t.clamp(100, 60_000) as u64)).unwrap_or(DEFAULT_HTTP_TIMEOUT)
}

/// One HTTP request over an open connection to `host`:`port`, with TLS for https: the LAN
/// options when given, else public roots with hostname checks (an internet request).
#[allow(clippy::too_many_arguments, reason = "each request option is its own argument")]
pub(crate) fn fetch_over<W: Wire>(
    mut sock: W,
    req: &HttpRequest,
    host: &str,
    port: u16,
    https: bool,
    lan: Option<&TlsOptions>,
    pin: &PinCheck,
    timeout: Duration,
) -> Result<(HttpResponse, PeerFingerprint), LanError> {
    sock.read_timeout(Some(timeout));
    sock.write_timeout(Some(timeout));
    let bytes = encode_request(req, host, port, https)?;
    if https {
        // Internet requests: WebPKI roots and hostname verification, always.
        let public =
            TlsOptions { trust: Trust::PublicRoots, server_name: None, verify_hostname: true, client_identity: None };
        let opts = lan.unwrap_or(&public);
        let (mut tls, fp) = live_tls::connect(sock, host, opts, None, pin, timeout)?;
        let resp = exchange(&mut tls.0, &bytes, &req.method)?;
        Ok((resp, fp))
    } else {
        Ok((exchange(&mut sock, &bytes, &req.method)?, None))
    }
}

impl Network for LiveNet {
    fn resolve(&mut self, host: &str) -> Result<Vec<IpAddr>, LanError> {
        use std::net::ToSocketAddrs;
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![ip]);
        }
        let addrs =
            (host, 0).to_socket_addrs().map_err(|e| LanError::Unavailable(format!("cannot resolve {host}: {e}")))?;
        Ok(addrs.map(|a| a.ip()).collect())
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
        let sock = TcpStream::connect_timeout(&SocketAddr::new(ip, port), timeout).map_err(unavailable)?;
        sock.set_nodelay(true).ok();
        fetch_over(sock, req, &host, port, scheme == "https", lan, pin, timeout)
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
        let sock = TcpStream::connect_timeout(&SocketAddr::new(ip, port), timeout).map_err(unavailable)?;
        sock.set_nodelay(true).ok();
        let Some(tls) = tls else {
            return Ok((Box::new(LiveStream(sock)), None));
        };
        let (stream, fp) = live_tls::connect(sock, host, tls, identity, pin, timeout)?;
        Ok((Box::new(stream), fp))
    }

    fn browse_mdns(&mut self, service_type: &str, timeout: Duration) -> Vec<MdnsService> {
        live_mdns::browse(service_type, timeout)
    }

    fn browse_mdns_ipv6(
        &mut self,
        service_type: &str,
        timeout: Duration,
    ) -> Result<Vec<crate::types::ScopedMdnsService>, LanError> {
        Ok(live_mdns::browse_ipv6(service_type, timeout))
    }

    fn search_ssdp(&mut self, st: &str, timeout: Duration) -> Vec<SsdpResponse> {
        if loopback_only() {
            return vec![];
        }
        ssdp_search(st, timeout).unwrap_or_default()
    }

    fn listen(&mut self, port: u16) -> Result<Box<dyn Acceptor>, LanError> {
        let host = if loopback_only() { "127.0.0.1" } else { "0.0.0.0" };
        let l = std::net::TcpListener::bind((host, port))
            .map_err(|e| LanError::Unavailable(format!("bind {port}: {e}")))?;
        l.set_nonblocking(true).map_err(unavailable)?;
        Ok(Box::new(LiveAcceptor(l, None)))
    }

    fn advertise(&mut self, record: &MdnsService) -> Result<(), LanError> {
        live_mdns::publish(record)
    }

    fn withdraw(&mut self, service_type: &str, instance: &str) {
        live_mdns::withdraw(service_type, instance);
    }

    fn local_ip(&self) -> Option<IpAddr> {
        if loopback_only() {
            return Some(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        }
        self.advertise_ip.or_else(crate::sysnet::primary_ip)
    }

    fn send_wol(&mut self, mac: [u8; 6]) -> Result<(), LanError> {
        if loopback_only() {
            return Ok(());
        }
        let mut pkt = vec![0xffu8; 6];
        for _ in 0..16 {
            pkt.extend_from_slice(&mac);
        }
        let s = std::net::UdpSocket::bind("0.0.0.0:0").map_err(unavailable)?;
        s.set_broadcast(true).map_err(unavailable)?;
        send_broadcast(&s, 9, &pkt)
    }

    fn udp_bind(&mut self, port: u16) -> Result<Box<dyn Datagrams>, LanError> {
        let host = if loopback_only() { "127.0.0.1" } else { "0.0.0.0" };
        let s = std::net::UdpSocket::bind((host, port)).map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => LanError::Conflict(format!("UDP port {port} is in use")),
            _ => unavailable(e),
        })?;
        let port = s.local_addr().map_err(unavailable)?.port();
        Ok(Box::new(LiveDatagrams { s, port, broadcast: false }))
    }
    fn udp_bind_ipv6(&mut self, port: u16) -> Result<Box<dyn crate::net::ScopedDatagrams>, LanError> {
        Ok(Box::new(udp_ipv6::LiveScopedDatagrams::bind(port)?))
    }
    fn udp_bind_multicast(&mut self, group: std::net::Ipv4Addr, port: u16) -> Result<Box<dyn Datagrams>, LanError> {
        if loopback_only() {
            return Err(LanError::Unsupported("multicast reception is disabled in loopback-only mode".into()));
        }
        // Exclusive binding preserves host port ownership. A conflict is an explicit
        // setup fallback, never a reason to steal another service's datagrams.
        let s = std::net::UdpSocket::bind(("0.0.0.0", port)).map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => LanError::Conflict(format!("UDP port {port} is in use")),
            _ => unavailable(e),
        })?;
        s.join_multicast_v4(&group, &std::net::Ipv4Addr::UNSPECIFIED).map_err(unavailable)?;
        Ok(Box::new(LiveDatagrams { s, port, broadcast: false }))
    }
}

// ----------------------------------------------------------------- udp ----

/// Send `data` to every broadcast target ([`crate::sysnet::broadcast_targets`]); it fails only
/// when none of them could be sent to.
pub(crate) fn send_broadcast(s: &std::net::UdpSocket, port: u16, data: &[u8]) -> Result<(), LanError> {
    let mut last = None;
    let mut sent = false;
    for ip in crate::sysnet::broadcast_targets() {
        match s.send_to(data, (ip, port)) {
            Ok(_) => sent = true,
            Err(e) => last = Some(e),
        }
    }
    match last {
        Some(e) if !sent => Err(unavailable(e)),
        _ => Ok(()),
    }
}

struct LiveDatagrams {
    s: std::net::UdpSocket,
    port: u16,
    broadcast: bool,
}

/// Errors a receive shrugs off: Windows reports an ICMP "port unreachable" for an earlier
/// send as a reset on the next receive.
fn udp_transient(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionRefused)
}

impl Datagrams for LiveDatagrams {
    fn local_port(&self) -> u16 {
        self.port
    }

    fn send_to(&mut self, ip: IpAddr, port: u16, data: &[u8]) -> Result<(), LanError> {
        self.s.send_to(data, SocketAddr::new(ip, port)).map_err(unavailable)?;
        Ok(())
    }

    fn broadcast(&mut self, port: u16, data: &[u8]) -> Result<(), LanError> {
        if loopback_only() {
            return Ok(());
        }
        if !self.broadcast {
            self.s.set_broadcast(true).map_err(unavailable)?;
            self.broadcast = true;
        }
        send_broadcast(&self.s, port, data)
    }

    fn multicast(&mut self, group: std::net::Ipv4Addr, port: u16, data: &[u8]) -> Result<(), LanError> {
        if loopback_only() {
            return Ok(());
        }
        self.s.set_multicast_ttl_v4(1).map_err(unavailable)?;
        self.s.send_to(data, (group, port)).map_err(unavailable)?;
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>, LanError> {
        let deadline = Instant::now() + timeout;
        let mut buf = vec![0u8; 65536];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.s.set_nonblocking(true).map_err(unavailable)?;
            } else {
                self.s.set_nonblocking(false).map_err(unavailable)?;
                self.s.set_read_timeout(Some(left)).map_err(unavailable)?;
            }
            match self.s.recv_from(&mut buf) {
                Ok((n, from)) => {
                    buf.truncate(n);
                    return Ok(Some((from.ip(), from.port(), buf)));
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    return Ok(None);
                }
                Err(e) if udp_transient(&e) => continue,
                Err(e) => return Err(unavailable(e)),
            }
        }
    }
}

// ------------------------------------------------------------ http/1.1 ----

/// Headers the client controls; a plugin's copies are dropped.
const MANAGED: [&str; 5] = ["host", "content-length", "connection", "transfer-encoding", "te"];

fn encode_request(req: &HttpRequest, host: &str, port: u16, https: bool) -> Result<Vec<u8>, LanError> {
    let method = req.method.to_ascii_uppercase();
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(LanError::Invalid(format!("bad method {}", req.method)));
    }
    let after = req.url.split_once("://").map(|x| x.1).unwrap_or("");
    let path = after.find(['/', '?']).map(|i| &after[i..]).unwrap_or("/");
    let path = path.split('#').next().unwrap_or("/");
    let path = if path.starts_with('?') { format!("/{path}") } else { path.to_string() };
    let default_port = if https { 443 } else { 80 };
    let host_h = match (host.contains(':'), port == default_port) {
        (true, true) => format!("[{host}]"),
        (true, false) => format!("[{host}]:{port}"),
        (false, true) => host.to_string(),
        (false, false) => format!("{host}:{port}"),
    };
    let ok = |s: &str| !s.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0);
    if !ok(&path) {
        return Err(LanError::Invalid("bad characters in url".into()));
    }
    let mut out = format!("{method} {path} HTTP/1.1\r\nHost: {host_h}\r\n");
    for (k, v) in &req.headers {
        if !ok(k) || !ok(v) || k.is_empty() || k.contains(':') {
            return Err(LanError::Invalid(format!("bad header {k:?}")));
        }
        if MANAGED.iter().any(|m| k.eq_ignore_ascii_case(m)) {
            continue;
        }
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    let body = req.body.as_deref().unwrap_or_default();
    if !body.is_empty() || matches!(method.as_str(), "POST" | "PUT" | "PATCH") {
        out.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    out.push_str("Connection: close\r\n\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(body);
    Ok(bytes)
}

/// Read until EOF, treating a TLS close without close_notify as EOF.
fn read_some(s: &mut impl Read, buf: &mut [u8]) -> Result<usize, LanError> {
    loop {
        match s.read(buf) {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(0),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                return Err(LanError::Unavailable("request timed out".into()));
            }
            Err(e) => return Err(unavailable(e)),
        }
    }
}

fn exchange(s: &mut (impl Read + Write), request: &[u8], method: &str) -> Result<HttpResponse, LanError> {
    s.write_all(request).and_then(|()| s.flush()).map_err(unavailable)?;
    let mut buf = Vec::with_capacity(8192);
    let mut chunk = [0u8; 16 * 1024];
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(LanError::Unavailable("response headers too large".into()));
        }
        let n = read_some(s, &mut chunk)?;
        if n == 0 {
            return Err(LanError::Unavailable("connection closed before a response".into()));
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| LanError::Unavailable(format!("bad HTTP status line {status_line:?}")))?;
    let headers: Vec<(String, String)> = lines
        .filter(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())))
        .collect();
    let get = |k: &str| headers.iter().find(|(h, _)| h == k).map(|(_, v)| v.as_str());
    let mut body = buf[head_end..].to_vec();
    let no_body = method.eq_ignore_ascii_case("HEAD") || status == 204 || status == 304 || (100..200).contains(&status);
    if no_body {
        body.clear();
    } else if get("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
        let mut chunks = Dechunk::default();
        loop {
            if chunks.feed(&body)? {
                body = chunks.out;
                break;
            }
            if body.len() > MAX_BODY + 64 * 1024 {
                return Err(LanError::LimitExceeded(format!("response body exceeds {MAX_BODY} bytes")));
            }
            let n = read_some(s, &mut chunk)?;
            if n == 0 {
                return Err(LanError::Unavailable("connection closed mid-body".into()));
            }
            body.extend_from_slice(&chunk[..n]);
        }
    } else if let Some(len) = get("content-length").and_then(|l| l.parse::<usize>().ok()) {
        if len > MAX_BODY {
            return Err(LanError::LimitExceeded(format!("response body exceeds {MAX_BODY} bytes")));
        }
        while body.len() < len {
            let n = read_some(s, &mut chunk)?;
            if n == 0 {
                return Err(LanError::Unavailable("connection closed mid-body".into()));
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(len);
    } else {
        loop {
            let n = read_some(s, &mut chunk)?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
            if body.len() > MAX_BODY {
                return Err(LanError::LimitExceeded(format!("response body exceeds {MAX_BODY} bytes")));
            }
        }
    }
    Ok(HttpResponse { status, headers, body })
}

/// Longest chunk-size line (the size and any extensions) a chunked body may have.
const MAX_CHUNK_LINE: usize = 4096;

/// Decodes a chunked body as it arrives, taking each whole chunk once.
#[derive(Default)]
struct Dechunk {
    out: Vec<u8>,
    /// Where in the raw body the next chunk-size line starts.
    at: usize,
}

impl Dechunk {
    /// Take the whole chunks in `body` past those already taken; true once the last one is in.
    fn feed(&mut self, body: &[u8]) -> Result<bool, LanError> {
        loop {
            let rest = &body[self.at..];
            let Some(nl) = rest.windows(2).position(|w| w == b"\r\n") else {
                if rest.len() > MAX_CHUNK_LINE {
                    return Err(LanError::Unavailable("bad chunk size".into()));
                }
                return Ok(false);
            };
            let line = String::from_utf8_lossy(&rest[..nl]);
            let size_hex = line.split(';').next().unwrap_or("").trim();
            let size =
                usize::from_str_radix(size_hex, 16).map_err(|_| LanError::Unavailable("bad chunk size".into()))?;
            if size == 0 {
                return Ok(true);
            }
            // `out` never holds more than MAX_BODY, so this can't wrap, nor can what follows.
            if size > MAX_BODY - self.out.len() {
                return Err(LanError::LimitExceeded(format!("response body exceeds {MAX_BODY} bytes")));
            }
            let start = self.at + nl + 2;
            if body.len() < start + size + 2 {
                return Ok(false);
            }
            self.out.extend_from_slice(&body[start..start + size]);
            self.at = start + size + 2;
        }
    }
}

// ----------------------------------------------------------- tcp/listen ----

struct LiveStream(TcpStream);

struct LiveAcceptor(std::net::TcpListener, Option<(TcpStream, IpAddr)>);

impl Acceptor for LiveAcceptor {
    fn pending(&mut self) -> bool {
        if self.1.is_none()
            && let Ok((sock, addr)) = self.0.accept()
        {
            self.1 = Some((sock, addr.ip()));
        }
        self.1.is_some()
    }
    fn accept(&mut self, timeout: Duration) -> Result<Option<Accepted>, LanError> {
        if let Some((sock, ip)) = self.1.take() {
            sock.set_nonblocking(false).ok();
            sock.set_nodelay(true).ok();
            return Ok(Some((Box::new(LiveStream(sock)), ip)));
        }
        let deadline = Instant::now() + timeout;
        loop {
            match self.0.accept() {
                Ok((sock, addr)) => {
                    sock.set_nonblocking(false).ok();
                    sock.set_nodelay(true).ok();
                    return Ok(Some((Box::new(LiveStream(sock)), addr.ip())));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Ok(None);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(unavailable(e)),
            }
        }
    }
}

pub(crate) fn read_with_timeout(r: &mut impl Read, max: usize) -> Result<Vec<u8>, LanError> {
    let mut buf = vec![0; max.clamp(1, 64 * 1024)];
    match r.read(&mut buf) {
        Ok(0) => Err(LanError::Unavailable("connection closed by peer".into())),
        Ok(n) => {
            buf.truncate(n);
            Ok(buf)
        }
        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(vec![]),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            Err(LanError::Unavailable("connection closed by peer".into()))
        }
        Err(e) => Err(unavailable(e)),
    }
}

impl Stream for LiveStream {
    fn write(&mut self, data: &[u8]) -> Result<(), LanError> {
        self.0.write_all(data).map_err(unavailable)
    }
    fn read(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>, LanError> {
        self.0.set_read_timeout(Some(timeout.max(Duration::from_millis(1)))).ok();
        read_with_timeout(&mut self.0, max)
    }
    fn readable(&mut self) -> bool {
        self.0.set_nonblocking(true).ok();
        let r = self.0.peek(&mut [0u8; 1]);
        self.0.set_nonblocking(false).ok();
        !matches!(r, Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock)
    }
}

// ------------------------------------------------------------------ tls ----

pub(crate) mod live_tls {
    use super::*;
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::WebPkiSupportedAlgorithms;
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
    use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, SignatureScheme, StreamOwned};

    #[derive(Debug, Default)]
    struct Seen {
        fingerprint: Option<String>,
        pin_error: Option<LanError>,
    }

    #[derive(Debug)]
    struct Verifier {
        trust: Trust,
        verify_hostname: bool,
        roots: RootCertStore,
        algs: WebPkiSupportedAlgorithms,
        pin: PinCheck,
        seen: Arc<Mutex<Seen>>,
    }

    impl ServerCertVerifier for Verifier {
        fn verify_server_cert(
            &self,
            ee: &CertificateDer<'_>,
            inter: &[CertificateDer<'_>],
            name: &ServerName<'_>,
            _ocsp: &[u8],
            now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            let fp = sha256_hex(ee.as_ref());
            self.seen.lock().unwrap().fingerprint = Some(fp.clone());
            match self.trust {
                Trust::PublicRoots | Trust::CaPem(_) => {
                    let parsed = rustls::server::ParsedCertificate::try_from(ee)?;
                    rustls::client::verify_server_cert_signed_by_trust_anchor(
                        &parsed,
                        &self.roots,
                        inter,
                        now,
                        self.algs.all,
                    )?;
                    if self.verify_hostname {
                        rustls::client::verify_server_name(&parsed, name)?;
                    }
                }
                // Pinned modes: the leaf fingerprint is the trust decision.
                // Checked here, inside the handshake, so nothing is sent to a
                // device that fails it. TOFU without a pin yet accepts and the
                // session records the fingerprint afterwards.
                Trust::CertSha256(_) | Trust::TrustOnFirstUse => {
                    if let Err(e) = self.pin.verify(&fp) {
                        self.seen.lock().unwrap().pin_error = Some(e);
                        return Err(rustls::Error::General("certificate pin mismatch".into()));
                    }
                }
            }
            Ok(ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            m: &[u8],
            c: &CertificateDer<'_>,
            d: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(m, c, d, &self.algs)
        }
        fn verify_tls13_signature(
            &self,
            m: &[u8],
            c: &CertificateDer<'_>,
            d: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(m, c, d, &self.algs)
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.algs.supported_schemes()
        }
    }

    pub struct TlsStream<W: Wire>(pub StreamOwned<ClientConnection, W>);

    impl<W: Wire> Stream for TlsStream<W> {
        fn write(&mut self, data: &[u8]) -> Result<(), LanError> {
            self.0.write_all(data).and_then(|()| self.0.flush()).map_err(unavailable)
        }
        fn read(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>, LanError> {
            self.0.sock.read_timeout(Some(timeout.max(Duration::from_millis(1))));
            read_with_timeout(&mut self.0, max)
        }
    }

    pub fn connect<W: Wire>(
        mut sock: W,
        host: &str,
        o: &TlsOptions,
        id: Option<&Identity>,
        pin: &PinCheck,
        timeout: Duration,
    ) -> Result<(TlsStream<W>, PeerFingerprint), LanError> {
        let err = |e: &dyn std::fmt::Display| LanError::Unavailable(format!("TLS: {e}"));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut roots = RootCertStore::empty();
        match &o.trust {
            Trust::PublicRoots => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
            Trust::CaPem(pem) => {
                for c in CertificateDer::pem_slice_iter(pem.as_bytes()) {
                    roots.add(c.map_err(|e| err(&e))?).map_err(|e| err(&e))?;
                }
            }
            _ => {}
        }
        let seen = Arc::new(Mutex::new(Seen::default()));
        let v = Verifier {
            trust: o.trust.clone(),
            verify_hostname: o.verify_hostname,
            roots,
            algs: provider.signature_verification_algorithms,
            pin: pin.clone(),
            seen: seen.clone(),
        };
        let b = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| err(&e))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(v));
        let cfg = match id {
            Some(i) => {
                let certs: Vec<_> = CertificateDer::pem_slice_iter(i.cert_pem.as_bytes())
                    .collect::<Result<_, _>>()
                    .map_err(|e| err(&e))?;
                let key = PrivateKeyDer::from_pem_slice(i.key_pem.as_bytes()).map_err(|e| err(&e))?;
                b.with_client_auth_cert(certs, key).map_err(|e| err(&e))?
            }
            None => b.with_no_client_auth(),
        };
        let sni = o.server_name.clone().unwrap_or_else(|| host.to_string());
        let name = ServerName::try_from(sni).map_err(|e| err(&e))?;
        let mut conn = ClientConnection::new(Arc::new(cfg), name).map_err(|e| err(&e))?;
        sock.read_timeout(Some(timeout));
        sock.write_timeout(Some(timeout));
        while conn.is_handshaking() {
            if let Err(e) = conn.complete_io(&mut sock) {
                if let Some(pin_err) = seen.lock().unwrap().pin_error.take() {
                    return Err(pin_err);
                }
                return Err(err(&e));
            }
        }
        let fp = seen.lock().unwrap().fingerprint.clone();
        Ok((TlsStream(StreamOwned::new(conn, sock)), fp))
    }
}

// ----------------------------------------------------------------- mdns ----

mod live_mdns {
    use super::*;
    use std::sync::OnceLock;

    fn daemon() -> Option<&'static mdns_sd::ServiceDaemon> {
        static D: OnceLock<Option<mdns_sd::ServiceDaemon>> = OnceLock::new();
        D.get_or_init(|| if loopback_only() { None } else { mdns_sd::ServiceDaemon::new().ok() }).as_ref()
    }

    /// Resolved answers for one type until `timeout`, the latest per instance.
    fn resolved(service_type: &str, timeout: Duration) -> Vec<mdns_sd::ResolvedService> {
        let Some(d) = daemon() else { return vec![] };
        let Ok(rx) = d.browse(service_type) else { return vec![] };
        let deadline = Instant::now() + timeout;
        let mut out: Vec<mdns_sd::ResolvedService> = Vec::new();
        while let Ok(ev) = rx.recv_deadline(deadline) {
            if let mdns_sd::ServiceEvent::ServiceResolved(r) = ev {
                out.retain(|o| o.fullname != r.fullname);
                out.push(*r);
            }
        }
        let _ = d.stop_browse(service_type);
        out
    }

    fn txt(r: &mdns_sd::ResolvedService) -> Vec<(String, String)> {
        r.txt_properties.iter().map(|p| (p.key().to_string(), p.val_str().to_string())).collect()
    }

    pub fn browse(service_type: &str, timeout: Duration) -> Vec<MdnsService> {
        resolved(service_type, timeout)
            .into_iter()
            .map(|r| {
                let mut addresses: Vec<String> = r.addresses.iter().map(|a| a.to_ip_addr().to_string()).collect();
                addresses.sort();
                MdnsService {
                    instance_name: r.fullname.clone(),
                    service_type: r.ty_domain.clone(),
                    hostname: r.host.clone(),
                    addresses,
                    port: r.port,
                    txt: txt(&r),
                }
            })
            .collect()
    }

    /// IPv6 answers only, each with the receiving interface's index as its scope.
    /// Link-local addresses without a known interface are dropped, never guessed.
    pub fn browse_ipv6(service_type: &str, timeout: Duration) -> Vec<crate::types::ScopedMdnsService> {
        resolved(service_type, timeout)
            .into_iter()
            .filter_map(|r| {
                let mut endpoints: Vec<crate::types::Udp6Endpoint> = r
                    .addresses
                    .iter()
                    .filter_map(|a| match a {
                        mdns_sd::ScopedIp::V6(v6) => {
                            let ip = *v6.addr();
                            let scope_id = if ip.is_unicast_link_local() { v6.scope_id().index } else { 0 };
                            let endpoint =
                                crate::types::Udp6Endpoint { address: ip.to_string(), port: r.port, scope_id };
                            endpoint.socket_addr().is_ok().then_some(endpoint)
                        }
                        _ => None,
                    })
                    .collect();
                endpoints.sort_by(|a, b| (&a.address, a.scope_id).cmp(&(&b.address, b.scope_id)));
                endpoints.dedup();
                (!endpoints.is_empty()).then(|| crate::types::ScopedMdnsService {
                    instance_name: r.fullname.clone(),
                    service_type: r.ty_domain.clone(),
                    hostname: r.host.clone(),
                    endpoints,
                    txt: txt(&r),
                })
            })
            .collect()
    }

    pub fn service_types(timeout: Duration) -> Vec<String> {
        const META: &str = "_services._dns-sd._udp.local.";
        let Some(d) = daemon() else { return vec![] };
        let Ok(rx) = d.browse(META) else { return vec![] };
        let deadline = Instant::now() + timeout;
        let mut out: Vec<String> = Vec::new();
        while let Ok(ev) = rx.recv_deadline(deadline) {
            if let mdns_sd::ServiceEvent::ServiceFound(_, ty) = ev {
                let ty = ty.to_ascii_lowercase();
                if !out.contains(&ty) {
                    out.push(ty);
                }
            }
        }
        let _ = d.stop_browse(META);
        out
    }

    pub fn publish(r: &MdnsService) -> Result<(), LanError> {
        if loopback_only() {
            return Ok(());
        }
        let d = daemon().ok_or_else(|| LanError::Unavailable("mDNS responder unavailable".into()))?;
        let instance = r.instance_name.strip_suffix(&format!(".{}", r.service_type)).unwrap_or(&r.instance_name);
        let props: Vec<(&str, &str)> = r.txt.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let ips: Vec<IpAddr> = r.addresses.iter().filter_map(|a| a.parse().ok()).collect();
        let info = mdns_sd::ServiceInfo::new(&r.service_type, instance, &r.hostname, &ips[..], r.port, &props[..])
            .map_err(|e| LanError::Invalid(e.to_string()))?;
        d.register(info).map_err(unavailable)?;
        Ok(())
    }

    pub fn withdraw(service_type: &str, instance: &str) {
        if let Some(d) = daemon() {
            let full = if instance.ends_with(service_type) {
                instance.to_string()
            } else {
                format!("{instance}.{service_type}")
            };
            let _ = d.unregister(&full);
        }
    }
}

// ----------------------------------------------------------------- ssdp ----

/// A search is sent this many times, spread over the first part of the wait: one datagram is
/// easily lost on Wi-Fi, and a device that misses it doesn't answer at all. Answers are kept
/// once each.
const SSDP_SENDS: u32 = 3;
const SSDP_GAP: Duration = Duration::from_millis(250);

/// One M-SEARCH, sent from every IPv4 interface rather than only the one the default route
/// picks: on a machine with more than one network (a second NIC, a VLAN, a container bridge),
/// devices on the others would never hear it.
fn ssdp_search(st: &str, timeout: Duration) -> std::io::Result<Vec<SsdpResponse>> {
    let msg = format!(
        "M-SEARCH * HTTP/1.1
HOST: 239.255.255.250:1900
MAN: \"ssdp:discover\"
MX: 1
ST: {st}

"
    );
    let mut socks: Vec<std::net::UdpSocket> =
        multicast_interfaces().into_iter().filter_map(|ip| ssdp_socket(Some(ip)).ok()).collect();
    if socks.is_empty() {
        socks.push(ssdp_socket(None)?);
    }
    let start = Instant::now();
    let deadline = start + timeout;
    let mut sent = 0;
    let mut out: Vec<SsdpResponse> = Vec::new();
    let mut buf = [0u8; 2048];
    while Instant::now() < deadline {
        if sent < SSDP_SENDS && start.elapsed() >= SSDP_GAP * sent {
            for s in &socks {
                let _ = s.send_to(msg.as_bytes(), "239.255.255.250:1900");
            }
            sent += 1;
        }
        let mut heard = false;
        for s in &socks {
            while let Ok((n, from)) = s.recv_from(&mut buf) {
                heard = true;
                let r = parse_ssdp(&String::from_utf8_lossy(&buf[..n]), from.ip());
                if !out.iter().any(|o| o.address == r.address && o.usn == r.usn && o.search_target == r.search_target) {
                    out.push(r);
                }
            }
        }
        if !heard {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    if sent == 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "no time to search"));
    }
    Ok(out)
}

/// This machine's IPv4 addresses that multicast can leave from.
fn multicast_interfaces() -> Vec<std::net::Ipv4Addr> {
    let mut out = Vec::new();
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let IpAddr::V4(ip) = i.ip()
            && !ip.is_loopback()
            && !out.contains(&ip)
        {
            out.push(ip);
        }
    }
    out
}

/// A non-blocking UDP socket whose multicasts leave from `interface` (else the OS's choice).
fn ssdp_socket(interface: Option<std::net::Ipv4Addr>) -> std::io::Result<std::net::UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    if let Some(ip) = interface {
        sock.set_multicast_if_v4(&ip)?;
    }
    // UPnP's suggested TTL: past one router at most.
    sock.set_multicast_ttl_v4(2)?;
    sock.bind(&SocketAddr::from(([0, 0, 0, 0], 0)).into())?;
    let sock: std::net::UdpSocket = sock.into();
    sock.set_nonblocking(true)?;
    Ok(sock)
}

/// An answer to an M-SEARCH: its status line, then headers.
fn parse_ssdp(text: &str, from: IpAddr) -> SsdpResponse {
    let headers: Vec<(String, String)> = text
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())))
        .collect();
    let get = |k: &str| headers.iter().find(|(h, _)| h == k).map(|(_, v)| v.clone());
    SsdpResponse {
        address: from.to_string(),
        location: get("location").unwrap_or_default(),
        search_target: get("st").unwrap_or_default(),
        usn: get("usn").unwrap_or_default(),
        server: get("server"),
        headers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssdp_answers_are_read_by_header() {
        let r = parse_ssdp(
            "HTTP/1.1 200 OK
CACHE-CONTROL: max-age = 1800
LOCATION: http://192.168.1.40:1400/xml/device_description.xml
SERVER: Linux UPnP/1.0 Sonos/80.1-55014 (ZPS40)
ST: urn:schemas-upnp-org:device:ZonePlayer:1
USN: uuid:RINCON_000E58A0123401400::urn:schemas-upnp-org:device:ZonePlayer:1

",
            "192.168.1.40".parse().unwrap(),
        );
        assert_eq!(r.address, "192.168.1.40");
        assert_eq!(r.location, "http://192.168.1.40:1400/xml/device_description.xml");
        assert_eq!(r.search_target, "urn:schemas-upnp-org:device:ZonePlayer:1");
        assert!(r.usn.starts_with("uuid:RINCON_"));
        assert_eq!(r.server.as_deref(), Some("Linux UPnP/1.0 Sonos/80.1-55014 (ZPS40)"));
    }

    #[test]
    fn ssdp_searches_from_every_ipv4_interface() {
        // Never loopback (multicast can't reach the LAN from it), and each address once.
        let ips = multicast_interfaces();
        assert!(ips.iter().all(|ip| !ip.is_loopback()));
        assert!(ips.iter().enumerate().all(|(i, ip)| !ips[..i].contains(ip)));
        for ip in ips {
            ssdp_socket(Some(ip)).unwrap();
        }
    }

    #[test]
    fn request_encoding() {
        let r = HttpRequest {
            method: "put".into(),
            url: "http://hue.local:8080/api/x?y=1#frag".into(),
            headers: vec![("Content-Type".into(), "application/json".into()), ("Host".into(), "evil".into())],
            body: Some(b"{}".to_vec()),
            timeout_ms: None,
        };
        let s = String::from_utf8(encode_request(&r, "hue.local", 8080, false).unwrap()).unwrap();
        assert!(s.starts_with("PUT /api/x?y=1 HTTP/1.1\r\nHost: hue.local:8080\r\n"), "{s}");
        assert!(!s.contains("evil"));
        assert!(s.contains("Content-Length: 2\r\n"));
        assert!(s.ends_with("\r\n\r\n{}"));
        let bad = HttpRequest { headers: vec![("X".into(), "a\r\nInjected: 1".into())], ..r };
        assert!(encode_request(&bad, "hue.local", 8080, false).is_err());
    }

    #[test]
    fn chunked() {
        let whole = |b: &[u8]| {
            let mut d = Dechunk::default();
            d.feed(b).map(|done| done.then_some(d.out))
        };
        assert_eq!(whole(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n").unwrap().unwrap(), b"Wikipedia");
        assert!(whole(b"4\r\nWi").unwrap().is_none());

        // Fed as it arrives, a byte at a time.
        let raw = b"4\r\nWiki\r\n5;ext=1\r\npedia\r\n0\r\n\r\n";
        let mut d = Dechunk::default();
        let done: Vec<bool> = (1..=raw.len()).map(|n| d.feed(&raw[..n]).unwrap()).collect();
        assert_eq!(done.iter().position(|&x| x), Some(raw.len() - 3));
        assert_eq!(d.out, b"Wikipedia");

        // A size too large to add to, one past the limit, or a size line that never ends.
        for bad in [format!("{:x}\r\n", usize::MAX), format!("{:x}\r\n", MAX_BODY + 1)] {
            assert!(matches!(whole(bad.as_bytes()), Err(LanError::LimitExceeded(_))), "{bad}");
        }
        let mut d = Dechunk::default();
        d.feed(format!("{MAX_BODY:x}\r\n").as_bytes()).unwrap();
        d.out.resize(MAX_BODY, 0);
        assert!(matches!(d.feed(b"1\r\n"), Err(LanError::LimitExceeded(_))));
        assert!(whole(&[b'1'; MAX_CHUNK_LINE + 1]).is_err());
        assert!(whole(b"zz\r\n").is_err());
    }

    #[test]
    fn exchange_over_loopback() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n").unwrap();
        });
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let r = exchange(&mut s, b"GET / HTTP/1.1\r\nHost: x\r\n\r\n", "GET").unwrap();
        t.join().unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"abc");
    }

    #[test]
    fn udp_over_loopback() {
        let sock = |s: std::net::UdpSocket| {
            let port = s.local_addr().unwrap().port();
            LiveDatagrams { s, port, broadcast: false }
        };
        let mut a = sock(std::net::UdpSocket::bind("127.0.0.1:0").unwrap());
        let mut b = sock(std::net::UdpSocket::bind("127.0.0.1:0").unwrap());
        let lo = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        assert_eq!(a.recv(Duration::ZERO).unwrap(), None);
        let t = Instant::now();
        assert_eq!(a.recv(Duration::from_millis(50)).unwrap(), None);
        assert!(t.elapsed() >= Duration::from_millis(40));
        b.send_to(lo, a.port, b"ping").unwrap();
        assert_eq!(a.recv(Duration::from_secs(2)).unwrap(), Some((lo, b.port, b"ping".to_vec())));
    }
}
