//! Scoped frames are used only after a successful `udp_ipv6` handshake.
use super::*;
use crate::net::{ScopedDatagrams, ScopedReceived};
use crate::policy::{MAX_UDP6_RECEIVE, MAX_UDP6_SEND};
use std::collections::VecDeque;
use std::net::SocketAddrV6;
const SEND6: u8 = 5;
const RECEIVED6: u8 = 6;
const ACK6: u8 = 7;
const BUDGET: Duration = Duration::from_millis(100);
const FRAME_MAX: usize = MAX_UDP6_RECEIVE + 22;

fn expired() -> LanError {
    LanError::Unavailable("scoped UDP agent operation timed out".into())
}
fn write_bounded(conn: &mut Conn, mut data: &[u8], deadline: Instant) -> Result<(), LanError> {
    while !data.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(expired());
        }
        conn.write_timeout(Some(left));
        match conn.write(data) {
            Ok(0) => return Err(LanError::Unavailable("agent connection closed".into())),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(unavailable(e)),
        }
    }
    Ok(())
}
fn write_scoped(conn: &mut Conn, kind: u8, body: &[u8], deadline: Instant) -> Result<(), LanError> {
    if body.len() > FRAME_MAX {
        return Err(LanError::LimitExceeded("oversized scoped UDP frame".into()));
    }
    write_bounded(conn, &[&[kind][..], &(body.len() as u32).to_be_bytes(), body].concat(), deadline)
}
fn shared_frame(writer: &Mutex<Conn>, kind: u8, body: &[u8]) -> Result<(), LanError> {
    let deadline = Instant::now() + BUDGET;
    loop {
        match writer.try_lock() {
            Ok(mut writer) => return write_scoped(&mut writer, kind, body, deadline),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(LanError::Internal("agent writer failed".into())),
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        if Instant::now() >= deadline {
            return Err(expired());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn connect_scoped(addr: &AgentAddr, request: &Request) -> Result<(Value, Conn), LanError> {
    let mut conn = match addr {
        AgentAddr::Tcp(addr) => {
            let stream = TcpStream::connect_timeout(addr, BUDGET).map_err(unavailable)?;
            stream.set_nodelay(true).map_err(unavailable)?;
            Conn::Tcp(stream)
        }
        #[cfg(unix)]
        AgentAddr::Unix(path) => {
            let socket =
                socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None).map_err(unavailable)?;
            socket.set_nonblocking(true).map_err(unavailable)?;
            socket.connect(&socket2::SockAddr::unix(path).map_err(unavailable)?).map_err(unavailable)?;
            socket.set_nonblocking(false).map_err(unavailable)?;
            Conn::Unix(socket.into())
        }
        #[cfg(not(unix))]
        AgentAddr::Unix(_) => {
            return Err(LanError::Unsupported("Unix LAN-agent sockets are unavailable on this platform".into()));
        }
    };
    let deadline = Instant::now() + BUDGET;
    let mut request =
        serde_json::to_vec(request).map_err(|_| LanError::Internal("cannot encode scoped UDP request".into()))?;
    request.push(b'\n');
    write_bounded(&mut conn, &request, deadline)?;
    let mut line = vec![];
    let mut byte = [0; 1];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(expired());
        }
        conn.read_timeout(Some(left));
        match conn.read(&mut byte) {
            Ok(0) => return Err(LanError::Unavailable("agent closed scoped UDP handshake".into())),
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) if line.len() < 4096 => line.push(byte[0]),
            Ok(_) => return Err(LanError::Invalid("oversized scoped UDP handshake".into())),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(unavailable(e)),
        }
    }
    let reply: Reply =
        serde_json::from_slice(&line).map_err(|_| LanError::Invalid("invalid scoped UDP handshake".into()))?;
    if let Some(error) = reply.err {
        return Err(error);
    }
    Ok((reply.ok.unwrap_or_default(), conn))
}

fn encode(address: SocketAddrV6, data: &[u8]) -> Vec<u8> {
    [&address.ip().octets()[..], &address.port().to_be_bytes(), &address.scope_id().to_be_bytes(), data].concat()
}
fn decode(data: &[u8]) -> Result<ScopedReceived, LanError> {
    let invalid = || LanError::Invalid("invalid scoped UDP frame".into());
    let (ip, rest) = data.split_first_chunk::<16>().ok_or_else(invalid)?;
    let (port, rest) = rest.split_first_chunk::<2>().ok_or_else(invalid)?;
    let (scope, data) = rest.split_first_chunk::<4>().ok_or_else(invalid)?;
    let address = SocketAddrV6::new(Ipv6Addr::from(*ip), u16::from_be_bytes(*port), 0, u32::from_be_bytes(*scope));
    crate::Udp6Endpoint::from(address).socket_addr()?;
    Ok((address, data.into()))
}

impl Agent {
    pub(super) fn relay_udp6(&self, mut control: Conn, socket: UdpSocket) {
        let (Ok(back), Ok(inbound)) = (control.try_clone(), socket.try_clone()) else { return };
        back.write_timeout(Some(BUDGET));
        let writer = Mutex::new(back);
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut buf = vec![0; 65536];
                while !stop.load(Ordering::Relaxed) {
                    match inbound.recv_from(&mut buf) {
                        Ok((n, SocketAddr::V6(from)))
                            if n <= MAX_UDP6_RECEIVE && self.ceiling.lan_ok(IpAddr::V6(*from.ip())).is_ok() =>
                        {
                            if shared_frame(&writer, RECEIVED6, &encode(from, &buf[..n])).is_err() {
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock
                                    | std::io::ErrorKind::ConnectionReset
                                    | std::io::ErrorKind::ConnectionRefused
                            ) =>
                        {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        Err(_) => break,
                    }
                }
            });
            while let Some((kind, body)) = read_frame(&mut control) {
                let result = if kind == SEND6 {
                    self.send_udp6(&socket, &body)
                } else {
                    Err(LanError::Invalid("unexpected scoped UDP frame kind".into()))
                };
                let ack = serde_json::to_vec(&result).unwrap();
                if shared_frame(&writer, ACK6, &ack).is_err() {
                    break;
                }
            }
            stop.store(true, Ordering::Relaxed);
        });
    }
    fn send_udp6(&self, socket: &UdpSocket, body: &[u8]) -> Result<(), LanError> {
        let (destination, data) = decode(body)?;
        if data.len() > MAX_UDP6_SEND {
            return Err(LanError::Invalid("IPv6 UDP send exceeds 1232 bytes".into()));
        }
        if destination.port() == 5353 {
            return Err(LanError::Denied("mDNS belongs to the host".into()));
        }
        self.ceiling.lan_ok(IpAddr::V6(*destination.ip()))?;
        if !self.ceiling.udp_ports.is_empty() && !self.ceiling.udp_ports.contains(&destination.port()) {
            return Err(LanError::Denied("destination is outside the agent UDP port ceiling".into()));
        }
        crate::live::udp_ipv6::validate_scope(destination)?;
        socket.send_to(&data, destination).map_err(unavailable)?;
        Ok(())
    }
}

impl AgentNet {
    /// An older agent rejects the request; never fall back to unscoped discovery.
    pub(super) fn browse_mdns6(
        &mut self,
        service_type: &str,
        timeout: Duration,
    ) -> Result<Vec<crate::types::ScopedMdnsService>, LanError> {
        let req = Request::MdnsIpv6 {
            plugin: self.plugin.clone(),
            service_type: service_type.to_string(),
            timeout_ms: timeout.as_millis() as u64,
        };
        self.value(&req, timeout).map_err(|e| match e {
            LanError::Invalid(m) if m.contains("unknown variant") => {
                LanError::Unsupported("the LAN agent does not support scoped IPv6 discovery".into())
            }
            e => e,
        })
    }

    pub(super) fn open_udp6(&mut self, port: u16) -> Result<Box<dyn ScopedDatagrams>, LanError> {
        let (value, conn) = connect_scoped(&self.addr, &Request::UdpIpv6 { plugin: self.plugin.clone(), port })
            .map_err(|e| match e {
                LanError::Invalid(m) if m.contains("unknown variant") => {
                    LanError::Unsupported("the LAN agent does not support scoped IPv6 UDP".into())
                }
                e => e,
            })?;
        let port = value["port"]
            .as_u64()
            .filter(|p| *p > 0 && *p <= u16::MAX as u64)
            .ok_or_else(|| LanError::Invalid("invalid IPv6 UDP agent port".into()))? as u16;
        if value["udp6"] != true {
            return Err(LanError::Unsupported("agent did not confirm scoped IPv6 UDP".into()));
        }
        conn.write_timeout(Some(BUDGET));
        Ok(Box::new(AgentScoped { conn, port, buf: vec![], queued: VecDeque::new(), failed: false }))
    }
}
struct AgentScoped {
    conn: Conn,
    port: u16,
    buf: Vec<u8>,
    queued: VecDeque<ScopedReceived>,
    failed: bool,
}
impl AgentScoped {
    fn frame(&mut self, deadline: Instant) -> Result<Option<(u8, Vec<u8>)>, LanError> {
        let mut waited = false;
        loop {
            if let Some(head) = self.buf.first_chunk::<5>() {
                let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
                if len > FRAME_MAX {
                    self.failed = true;
                    return Err(LanError::LimitExceeded("oversized scoped UDP agent frame".into()));
                }
            }
            if let Some(frame) = split_frame(&mut self.buf) {
                return Ok(Some(frame));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if waited && left.is_zero() {
                return Ok(None);
            }
            waited = true;
            fill(
                &mut self.conn,
                &mut self.buf,
                if left.is_zero() { None } else { Some(left) },
                "LAN agent closed scoped UDP socket",
            )?;
            if self.buf.len() > 8192 + FRAME_MAX {
                self.failed = true;
                return Err(LanError::LimitExceeded("scoped UDP agent buffer is full".into()));
            }
        }
    }
    fn receive_frame(&mut self, body: &[u8]) -> Result<(), LanError> {
        let packet = decode(body)?;
        if packet.1.len() > MAX_UDP6_RECEIVE || self.queued.len() >= 32 {
            return Err(LanError::LimitExceeded("scoped UDP agent receive queue is full".into()));
        }
        self.queued.push_back(packet);
        Ok(())
    }
}
impl ScopedDatagrams for AgentScoped {
    fn local_port(&self) -> u16 {
        self.port
    }
    fn send_to(&mut self, destination: SocketAddrV6, data: &[u8]) -> Result<(), LanError> {
        if self.failed {
            return Err(LanError::Unavailable("scoped UDP agent socket must be reopened".into()));
        }
        if data.len() > MAX_UDP6_SEND {
            return Err(LanError::Invalid("IPv6 UDP send exceeds 1232 bytes".into()));
        }
        crate::Udp6Endpoint::from(destination).socket_addr()?;
        // Once a command starts, an ambiguous/late acknowledgement poisons this control line.
        self.failed = true;
        let deadline = Instant::now() + BUDGET;
        write_scoped(&mut self.conn, SEND6, &encode(destination, data), deadline)?;
        for _ in 0..64 {
            let Some((kind, body)) = self.frame(deadline)? else {
                return Err(LanError::Unavailable("IPv6 UDP send acknowledgment timed out; reopen the socket".into()));
            };
            match kind {
                ACK6 => {
                    let result: Result<(), LanError> = serde_json::from_slice(&body)
                        .map_err(|_| LanError::Invalid("invalid IPv6 UDP send acknowledgment".into()))?;
                    self.failed = false;
                    return result;
                }
                RECEIVED6 => self.receive_frame(&body)?,
                _ => return Err(LanError::Invalid("unexpected scoped UDP agent frame".into())),
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        Err(LanError::Unavailable("IPv6 UDP send acknowledgment timed out; reopen the socket".into()))
    }
    fn recv(&mut self, timeout: Duration) -> Result<Option<ScopedReceived>, LanError> {
        if self.failed {
            return Err(LanError::Unavailable("scoped UDP agent socket must be reopened".into()));
        }
        if let Some(packet) = self.queued.pop_front() {
            return Ok(Some(packet));
        }
        let deadline = Instant::now() + timeout.min(BUDGET);
        let Some((kind, body)) = self.frame(deadline)? else { return Ok(None) };
        if kind != RECEIVED6 {
            self.failed = true;
            return Err(LanError::Invalid("unexpected scoped UDP agent frame".into()));
        }
        self.receive_frame(&body)?;
        Ok(self.queued.pop_front())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_frames_round_trip_without_collapsing_interfaces() {
        for scope in [1, 2, u32::MAX] {
            let address = SocketAddrV6::new("fe80::abcd".parse().unwrap(), 5540, 0, scope);
            assert_eq!(decode(&encode(address, b"payload")).unwrap(), (address, b"payload".to_vec()));
        }
        assert!(decode(&[0; 21]).is_err());
        assert!(decode(&encode(SocketAddrV6::new("fe80::1".parse().unwrap(), 5540, 0, 0), b"x")).is_err());
    }
    #[test]
    fn old_agent_rejection_never_falls_back_to_unscoped_udp() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = AgentAddr::Tcp(listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut conn = Conn::Tcp(stream);
            let req: Value = serde_json::from_slice(&read_line(&mut conn).unwrap()).unwrap();
            assert_eq!(req["op"], "udp_ipv6");
            write_line(
                &mut conn,
                &Reply {
                    err: Some(LanError::Invalid("not a request: unknown variant `udp_ipv6`".into())),
                    ..Reply::default()
                },
            )
            .unwrap();
            assert!(read_line(&mut conn).is_err(), "client closes without another request");
        });
        let mut net = AgentNet::new(addr, "matter");
        assert!(matches!(net.udp_bind_ipv6(0), Err(LanError::Unsupported(_))));
        server.join().unwrap();
    }
    #[test]
    fn scoped_discovery_crosses_the_agent_with_scope_and_ceiling() {
        use crate::types::{ScopedMdnsService, Udp6Endpoint};
        let endpoint = |address: &str, scope_id| Udp6Endpoint { address: address.into(), port: 5540, scope_id };
        let answer = ScopedMdnsService {
            instance_name: "A1._matterc._udp.local.".into(),
            service_type: "_matterc._udp.local.".into(),
            hostname: "device.local.".into(),
            endpoints: vec![
                endpoint("fe80::1", 12),
                endpoint("fe80::1", 13),
                endpoint("fd00::9", 0),
                endpoint("fd01::9", 0),
            ],
            txt: vec![("CM".into(), "1".into())],
        };
        let mut ceiling = Ceiling::parse("allowed_subnets = [\"fd00::/64\", \"fe80::/10\"]").unwrap();
        ceiling.allow_loopback = true;
        let listener = Listener::bind(&AgentAddr::Tcp("127.0.0.1:0".parse().unwrap())).unwrap();
        let addr = AgentAddr::Tcp(listener.local_addr().unwrap());
        let found = answer.clone();
        let net: NetFactory = Arc::new(move || Box::new(crate::FakeNet::new().mdns6(found.clone())));
        std::thread::spawn(move || Arc::new(Agent::new(ceiling, net)).serve(listener));
        let got =
            AgentNet::new(addr, "matter").browse_mdns_ipv6("_matterc._udp.local.", Duration::from_millis(500)).unwrap();
        let mut expected = answer;
        expected.endpoints.pop();
        assert_eq!(got, vec![expected], "scopes survive and the agent's subnet ceiling still applies");
    }
    #[test]
    fn old_agent_rejection_never_falls_back_to_unscoped_discovery() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = AgentAddr::Tcp(listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut conn = Conn::Tcp(stream);
            let req: Value = serde_json::from_slice(&read_line(&mut conn).unwrap()).unwrap();
            assert_eq!(req["op"], "mdns_ipv6");
            let err = LanError::Invalid("not a request: unknown variant `mdns_ipv6`".into());
            write_line(&mut conn, &Reply { err: Some(err), ..Reply::default() }).unwrap();
        });
        let mut net = AgentNet::new(addr, "matter");
        let got = net.browse_mdns_ipv6("_matterc._udp.local.", Duration::from_millis(500));
        assert!(matches!(got, Err(LanError::Unsupported(_))), "{got:?}");
        server.join().unwrap();
    }
    #[test]
    fn idle_agent_handshake_has_a_short_absolute_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = AgentAddr::Tcp(listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            assert!(!read_line(&mut conn).unwrap().is_empty());
            std::thread::sleep(Duration::from_millis(300));
        });
        let started = Instant::now();
        assert!(AgentNet::new(addr, "matter").udp_bind_ipv6(0).is_err());
        assert!(started.elapsed() < Duration::from_secs(1));
        server.join().unwrap();
    }
}
