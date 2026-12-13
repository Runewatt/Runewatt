//! Scoped unicast only: separate handles/backends preserve the frozen IPv4 contracts.
use super::*;
use crate::net::ScopedDatagrams;
use std::collections::VecDeque;
use std::net::SocketAddrV6;

pub(super) struct Socket {
    io: Box<dyn ScopedDatagrams>,
    peers: HashSet<SocketAddrV6>,
    queued: VecDeque<Udp6Datagram>,
    config: Value,
    caps: Vec<LanCapability>,
}

impl LanSession {
    pub fn udp6_epoch(&self) -> u64 {
        self.udp6_generation
    }

    pub fn udp6_socket_valid(&self, h: u32, epoch: u64) -> bool {
        epoch == self.udp6_generation
            && self.udp6s.get(&h).is_some_and(|s| s.config == self.cfg.config && s.caps == self.cfg.caps)
    }

    pub fn invalidate_udp6(&mut self) {
        self.udp6s.clear();
        self.udp6_generation = self.udp6_generation.saturating_add(1);
    }

    fn udp6_socket(&mut self, h: u32) -> LanResult<&mut Socket> {
        if !self.udp6_socket_valid(h, self.udp6_generation) {
            if self.udp6s.contains_key(&h) {
                self.invalidate_udp6();
            }
            return Err(LanError::Invalid("unknown or invalidated IPv6 UDP socket".into()));
        }
        Ok(self.udp6s.get_mut(&h).unwrap())
    }

    pub fn udp6_open(&mut self, port: u16) -> LanResult<u32> {
        if !self.has(|c| matches!(c, LanCapability::Udp(..))) {
            return Err(LanError::Denied("an IPv6 UDP destination grant is required".into()));
        }
        if port != 0
            && (port < 1024
                || matches!(port, 1900 | 5353)
                || !self.has(|c| matches!(c,LanCapability::UdpBind(p) if *p==port)))
        {
            return Err(LanError::Denied(format!("lan:udp-bind:{port}")));
        }
        if self.udps.len() + self.udp6s.len() >= policy::MAX_UDP_SOCKETS {
            return Err(LanError::LimitExceeded("at most four UDP sockets per plugin".into()));
        }
        let next = self
            .udp6_next
            .checked_add(1)
            .ok_or_else(|| LanError::LimitExceeded("IPv6 UDP handles exhausted".into()))?;
        let io = self.net.udp_bind_ipv6(port)?;
        let h = self.udp6_next;
        self.udp6_next = next;
        self.udp6s.insert(
            h,
            Socket {
                io,
                peers: HashSet::new(),
                queued: VecDeque::new(),
                config: self.cfg.config.clone(),
                caps: self.cfg.caps.clone(),
            },
        );
        Ok(h)
    }

    pub fn udp6_local_port(&mut self, h: u32) -> LanResult<u16> {
        Ok(self.udp6_socket(h)?.io.local_port())
    }

    fn udp6_authorized(&self, address: SocketAddrV6) -> LanResult<()> {
        let ip = IpAddr::V6(*address.ip());
        if address.port() == 5353
            || policy::hard_block(ip).is_some()
            || address.ip().to_ipv4_mapped().is_some()
            || self.cfg.self_ips.contains(&ip)
            || !policy::is_private(ip)
        {
            return Err(LanError::Denied("IPv6 UDP destination is outside the permitted LAN".into()));
        }
        let matching: Vec<_> = self
            .cfg
            .caps
            .iter()
            .filter(|c| c.matches_udp6(address, &self.cfg.config, &self.discovered, &self.discovered_ports))
            .collect();
        if matching.is_empty() {
            return Err(LanError::Denied(format!("no exact UDP grant for {address}")));
        }
        if self.cfg.gateways.contains(&ip)
            && !matching.iter().any(|c| matches!(c, LanCapability::Udp(LanTarget::Config(_), _)))
        {
            return Err(LanError::Denied("the router requires an explicitly configured address".into()));
        }
        Ok(())
    }

    pub fn udp6_send_to(&mut self, h: u32, destination: Udp6Endpoint, data: &[u8]) -> LanResult<()> {
        self.udp6_socket(h)?;
        if data.len() > policy::MAX_UDP6_SEND {
            return Err(LanError::Invalid("IPv6 UDP sends are at most 1232 bytes".into()));
        }
        let address = destination.socket_addr()?;
        self.udp6_authorized(address)?;
        if self.udp6_socket(h)?.peers.len() >= MAX_DISCOVERED && !self.udp6_socket(h)?.peers.contains(&address) {
            return Err(LanError::LimitExceeded("too many IPv6 UDP peers".into()));
        }
        let now = self.now();
        // Include zone in the audit key: fe80::1 on two links is two distinct peers.
        let kind = format!("udp6%{}", address.scope_id());
        let ip = IpAddr::V6(*address.ip());
        if !self.audit.seen(&kind, ip, address.port())
            && !self.limits.new_targets.allow(now, 3_600_000, policy::MAX_NEW_TARGETS_PER_HOUR)
        {
            return Err(LanError::LimitExceeded("too many new LAN targets this hour".into()));
        }
        if !self.limits.udp_sends.allow(now, 60_000, policy::MAX_UDP_SENDS_PER_MIN) {
            return Err(LanError::LimitExceeded("too many UDP datagrams per minute".into()));
        }
        self.udp6_socket(h)?.io.send_to(address, data)?;
        self.udp6_socket(h)?.peers.insert(address);
        if self.audit.record(&kind, &address.to_string(), ip, address.port(), now) {
            self.log(LogLevel::Info, format!("NEW LAN TARGET IPv6 UDP {address}"));
        }
        Ok(())
    }

    pub fn udp6_receive(&mut self, h: u32, max: u32, timeout_ms: u32) -> LanResult<Option<Udp6Datagram>> {
        self.udp6_socket(h)?;
        if timeout_ms > policy::MAX_UDP6_TIMEOUT_MS {
            return Err(LanError::Invalid("IPv6 UDP receive timeout must be at most 100 ms".into()));
        }
        if max == 0 || max as usize > policy::MAX_UDP6_RECEIVE {
            return Err(LanError::Invalid("IPv6 UDP receive size must be 1 through 2048".into()));
        }
        let deadline = Instant::now() + self.clamp(timeout_ms.min(policy::MAX_UDP6_TIMEOUT_MS));
        for attempt in 0..64 {
            let left = deadline.saturating_duration_since(Instant::now());
            if attempt > 0 && timeout_ms != 0 && left.is_zero() {
                break;
            }
            let packet = match self.udp6_socket(h)?.queued.pop_front() {
                Some(packet) => packet,
                None => {
                    let Some((source, data)) = self.udp6_socket(h)?.io.recv(left)? else { return Ok(None) };
                    Udp6Datagram { source: source.into(), data }
                }
            };
            let Ok(source) = packet.source.socket_addr() else { continue };
            if !self.udp6_socket(h)?.peers.contains(&source) || self.udp6_authorized(source).is_err() {
                continue;
            }
            if packet.data.len() > max as usize {
                return Err(LanError::LimitExceeded(
                    "IPv6 UDP packet exceeds the receive buffer; no partial packet delivered".into(),
                ));
            }
            return Ok(Some(packet));
        }
        Ok(None)
    }

    /// Restore a canceled read only to its still-authorized owning socket.
    pub fn udp6_requeue(&mut self, h: u32, epoch: u64, packet: Udp6Datagram) -> LanResult<()> {
        if !self.udp6_socket_valid(h, epoch) {
            return Err(LanError::Invalid("invalidated IPv6 UDP read".into()));
        }
        let source = packet.source.socket_addr()?;
        self.udp6_authorized(source)?;
        let socket = self.udp6_socket(h)?;
        if !socket.peers.contains(&source) {
            return Err(LanError::Denied("unsolicited IPv6 UDP packet".into()));
        }
        if socket.queued.len() >= 32 || packet.data.len() > policy::MAX_UDP6_RECEIVE {
            return Err(LanError::LimitExceeded("IPv6 UDP receive queue is full".into()));
        }
        socket.queued.push_front(packet);
        Ok(())
    }

    pub fn udp6_close(&mut self, h: u32) {
        self.udp6s.remove(&h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakeNet;
    use serde_json::json;
    fn endpoint(address: &str, scope_id: u32) -> Udp6Endpoint {
        Udp6Endpoint { address: address.into(), port: 5540, scope_id }
    }
    fn session(caps: &[&str], config: Value, net: FakeNet) -> LanSession {
        let caps = caps.iter().map(|c| LanCapability::parse(c.strip_prefix("lan:").unwrap()).unwrap()).collect();
        let mut cfg = LanConfig::new("dev.runewatt.examples.udp6", caps, config);
        cfg.record_io = true;
        let mut s = LanSession::new(cfg, Box::new(net));
        s.set_clock(Clock::Manual(1000));
        s
    }
    #[test]
    fn ipv6_udp_scopes_ports_unsolicited_packets_and_sizes() {
        let net = FakeNet::new().udp6("fe80::1", 5540, 7, |p| vec![p.to_vec()]);
        let udp = net.udp6_handle();
        let mut s = session(&["lan:udp:{config.peer}:5540"], json!({"peer":"fe80::1%7"}), net);
        let h = s.udp6_open(0).unwrap();
        let local = s.udp6_local_port(h).unwrap();
        udp.inject(local, endpoint("fe80::1", 7), b"unsolicited");
        assert!(s.udp6_receive(h, 2048, 0).unwrap().is_none());
        assert!(s.udp6_send_to(h, endpoint("fe80::1", 8), b"wrong scope").is_err());
        s.udp6_send_to(h, endpoint("fe80::1", 7), b"reply").unwrap();
        assert_eq!(s.udp6_receive(h, 2048, 0).unwrap().unwrap().data, b"reply");
        udp.inject(local, endpoint("fe80::1", 8), b"wrong interface");
        let mut wrong_port = endpoint("fe80::1", 7);
        wrong_port.port = 5541;
        udp.inject(local, wrong_port, b"wrong port");
        udp.inject(local, endpoint("fe80::1", 7), b"valid");
        assert_eq!(s.udp6_receive(h, 2048, 0).unwrap().unwrap().data, b"valid");
        for (max, timeout) in [(0, 0), (2049, 0), (2048, 101)] {
            assert!(matches!(s.udp6_receive(h, max, timeout), Err(LanError::Invalid(_))));
        }
        assert!(s.udp6_send_to(h, endpoint("fe80::1", 7), &[0; 1233]).is_err());
        udp.inject(local, endpoint("fe80::1", 7), &[0; 2049]);
        assert!(matches!(s.udp6_receive(h, 2048, 0), Err(LanError::LimitExceeded(_))));
        udp.inject(local, endpoint("fe80::1", 7), &[0; 1583]);
        assert_eq!(s.udp6_receive(h, 2048, 0).unwrap().unwrap().data.len(), 1583);
        assert_eq!(udp.sent().len(), 1);
    }
    #[test]
    fn ipv6_udp_current_grants_and_config_never_revive_old_handles() {
        let net = FakeNet::new().udp6("fd00::1", 5540, 0, |_| vec![b"secret packet".to_vec()]);
        let udp = net.udp6_handle();
        let original = json!({"peer":"fd00::1"});
        let mut s = session(&["lan:udp:{config.peer}:5540"], original.clone(), net);
        let h = s.udp6_open(0).unwrap();
        let epoch = s.udp6_epoch();
        s.udp6_send_to(h, endpoint("fd00::1", 0), b"request").unwrap();
        let p = s.udp6_receive(h, 2048, 0).unwrap().unwrap();
        s.udp6_requeue(h, epoch, p.clone()).unwrap();
        assert_eq!(s.udp6_receive(h, 2048, 0).unwrap(), Some(p.clone()));
        s.cfg.config = json!({"peer":"fd00::2"});
        assert!(s.udp6_receive(h, 2048, 0).is_err());
        s.cfg.config = original;
        assert!(!s.udp6_socket_valid(h, epoch));
        assert!(s.udp6_requeue(h, epoch, p).is_err());
        assert!(udp.bound_ports().is_empty());
        let new = s.udp6_open(0).unwrap();
        assert_ne!(new, h);
        let saved = s.cfg.caps.clone();
        s.cfg.caps.clear();
        assert!(s.udp6_local_port(new).is_err());
        s.cfg.caps = saved;
        assert!(s.udp6_local_port(new).is_err());
        let new = s.udp6_open(0).unwrap();
        s.close_all();
        assert!(s.udp6_local_port(new).is_err());
        assert!(s.tcp_log.iter().all(|l| !l.contains("secret packet")));
    }
    #[test]
    fn ipv6_udp_limits_are_shared_with_ipv4() {
        let net = FakeNet::new();
        let mut s = session(&["lan:udp:{config.peers}:5540"], json!({"peers":["fd00::1","192.168.1.2"]}), net);
        let v4 = s.udp_open().unwrap();
        let v6 = s.udp6_open(0).unwrap();
        let _third = s.udp_open().unwrap();
        let fourth = s.udp6_open(0).unwrap();
        assert!(matches!(s.udp_open(), Err(LanError::LimitExceeded(_))));
        assert!(matches!(s.udp6_open(0), Err(LanError::LimitExceeded(_))));
        s.udp6_close(fourth);
        assert!(s.udp_open().is_ok());
        for _ in 0..300 {
            s.udp_send_to(v4, "192.168.1.2", 5540, b"x").unwrap();
            s.udp6_send_to(v6, endpoint("fd00::1", 0), b"x").unwrap();
        }
        assert!(matches!(s.udp_send_to(v4, "192.168.1.2", 5540, b"x"), Err(LanError::LimitExceeded(_))));
        assert!(matches!(s.udp6_send_to(v6, endpoint("fd00::1", 0), b"x"), Err(LanError::LimitExceeded(_))));
        s.set_clock(Clock::Manual(61001));
        s.udp6_send_to(v6, endpoint("fd00::1", 0), b"recovered").unwrap();
    }
    #[test]
    fn ipv6_udp_denies_unsafe_targets_and_requires_explicit_gateway() {
        for (ip, scope) in [
            ("::1", 0),
            ("::", 0),
            ("ff02::1", 0),
            ("2001:4860::1", 0),
            ("fd00:ec2::254", 0),
            ("::ffff:192.168.1.2", 0),
            ("fe80::1", 0),
            ("fd00::1", 7),
        ] {
            let mut s = session(&["lan:udp:{config.peer}:5540"], json!({"peer":ip}), FakeNet::new());
            s.cfg.extra_lan.push(ip.into());
            let h = s.udp6_open(0).unwrap();
            assert!(s.udp6_send_to(h, endpoint(ip, scope), b"denied").is_err(), "{ip}%{scope}");
        }
        let mut s = session(&["lan:udp:fd00::/64:5540"], json!({}), FakeNet::new());
        s.cfg.self_ips.push("fd00::2".parse().unwrap());
        s.cfg.gateways.push("fd00::1".parse().unwrap());
        let h = s.udp6_open(0).unwrap();
        assert!(s.udp6_send_to(h, endpoint("fd00::2", 0), b"self").is_err());
        assert!(s.udp6_send_to(h, endpoint("fd00::1", 0), b"router").is_err());
        s.invalidate_udp6();
        s.cfg.caps = vec![LanCapability::parse("udp:{config.peer}:5540").unwrap()];
        s.cfg.config = json!({"peer":"fd00::1"});
        let h = s.udp6_open(0).unwrap();
        s.udp6_send_to(h, endpoint("fd00::1", 0), b"explicit router").unwrap();
    }
    #[test]
    fn ipv6_udp_fixed_port_and_flood_work_are_bounded() {
        let net = FakeNet::new();
        let udp = net.udp6_handle();
        let mut s = session(&["lan:udp:{config.peer}:5540", "lan:udp-bind:5540"], json!({"peer":"fd00::1"}), net);
        for p in [53, 1900, 5353, 5541] {
            assert!(s.udp6_open(p).is_err());
        }
        let h = s.udp6_open(5540).unwrap();
        assert!(matches!(s.udp6_open(5540), Err(LanError::Conflict(_))));
        for _ in 0..200 {
            udp.inject(5540, endpoint("fd00::bad", 0), b"noise");
        }
        let started = Instant::now();
        assert!(s.udp6_receive(h, 2048, 0).unwrap().is_none());
        assert!(started.elapsed() < Duration::from_secs(1));
        udp.receive_delay(Duration::from_secs(5));
        let started = Instant::now();
        assert!(s.udp6_receive(h, 2048, 20).unwrap().is_none());
        assert!(started.elapsed() < Duration::from_secs(1));
        s.udp6_close(h);
        assert!(s.udp6_open(5540).is_ok());
    }
}
