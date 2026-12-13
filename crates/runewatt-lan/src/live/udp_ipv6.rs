use super::*;
use crate::net::{ScopedDatagrams, ScopedReceived};
use crate::policy::MAX_UDP6_RECEIVE;
use std::net::{Ipv6Addr, SocketAddrV6, UdpSocket};

pub(crate) fn validate_scope(address: SocketAddrV6) -> Result<(), LanError> {
    if address.ip().to_ipv4_mapped().is_some() || address.ip().is_unicast_link_local() != (address.scope_id() != 0) {
        return Err(LanError::Invalid("invalid IPv6 interface scope".into()));
    }
    if address.scope_id() != 0
        && !if_addrs::get_if_addrs()
            .map_err(unavailable)?
            .iter()
            .any(|i| i.index == Some(address.scope_id()) && i.ip().is_ipv6() && !i.is_loopback())
    {
        return Err(LanError::Invalid("IPv6 scope does not identify a local LAN interface".into()));
    }
    Ok(())
}

pub(crate) fn bind(port: u16) -> Result<UdpSocket, LanError> {
    let socket = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))
        .map_err(unavailable)?;
    socket.set_only_v6(true).map_err(unavailable)?;
    let address = if loopback_only() { Ipv6Addr::LOCALHOST } else { Ipv6Addr::UNSPECIFIED };
    socket.bind(&SocketAddr::V6(SocketAddrV6::new(address, port, 0, 0)).into()).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            LanError::Conflict(format!("IPv6 UDP port {port} is in use"))
        } else {
            unavailable(e)
        }
    })?;
    socket.set_nonblocking(true).map_err(unavailable)?;
    Ok(socket.into())
}

pub(crate) struct LiveScopedDatagrams {
    socket: UdpSocket,
    port: u16,
}
impl LiveScopedDatagrams {
    pub(crate) fn bind(port: u16) -> Result<Self, LanError> {
        let socket = bind(port)?;
        let port = socket.local_addr().map_err(unavailable)?.port();
        Ok(Self { socket, port })
    }
}
impl ScopedDatagrams for LiveScopedDatagrams {
    fn local_port(&self) -> u16 {
        self.port
    }
    fn send_to(&mut self, address: SocketAddrV6, data: &[u8]) -> Result<(), LanError> {
        validate_scope(address)?;
        self.socket.send_to(data, address).map_err(unavailable)?;
        Ok(())
    }
    fn recv(&mut self, timeout: Duration) -> Result<Option<ScopedReceived>, LanError> {
        let deadline = Instant::now() + timeout;
        // Read whole packets so no platform can turn an oversized packet into valid ciphertext.
        let mut buffer = vec![0; 65536];
        loop {
            match self.socket.recv_from(&mut buffer) {
                Ok((n, SocketAddr::V6(address))) => {
                    if n > MAX_UDP6_RECEIVE {
                        return Err(LanError::LimitExceeded("oversized IPv6 UDP datagram".into()));
                    }
                    buffer.truncate(n);
                    return Ok(Some((address, buffer)));
                }
                Ok(_) => return Err(LanError::Invalid("non-IPv6 packet on IPv6-only socket".into())),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || udp_transient(&e) => {}
                Err(e) => return Err(unavailable(e)),
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            std::thread::sleep(left.min(Duration::from_millis(1)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ipv6_loopback_preserves_packets_and_releases_port() {
        let mut a = LiveScopedDatagrams::bind(0).unwrap();
        let mut b = LiveScopedDatagrams::bind(0).unwrap();
        let port = b.local_port();
        assert!(matches!(LiveScopedDatagrams::bind(port), Err(LanError::Conflict(_))));
        a.send_to(SocketAddrV6::new(Ipv6Addr::LOCALHOST, port, 0, 0), b"whole packet").unwrap();
        let (peer, data) = b.recv(Duration::from_millis(100)).unwrap().unwrap();
        assert_eq!(peer.port(), a.local_port());
        assert_eq!(peer.scope_id(), 0);
        assert_eq!(data, b"whole packet");
        assert!(b.recv(Duration::ZERO).unwrap().is_none());
        a.send_to(SocketAddrV6::new(Ipv6Addr::LOCALHOST, port, 0, 0), &[0; 2049]).unwrap();
        assert!(matches!(b.recv(Duration::from_millis(100)), Err(LanError::LimitExceeded(_))));
        drop(b);
        assert!(LiveScopedDatagrams::bind(port).is_ok());
        // Production session policy still rejects loopback; this test addresses backend I/O only.
        assert!(validate_scope(SocketAddrV6::new("fe80::1".parse().unwrap(), 5540, 0, u32::MAX)).is_err());
    }
}
