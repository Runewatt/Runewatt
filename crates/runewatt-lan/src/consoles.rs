//! Game consoles and gaming PCs on the network: [`discover`] sends the discovery packets of
//! `runewatt-consoles` (PlayStation, Xbox, Steam) to every address around and reads who
//! answers. Nothing is changed on any device.

pub use runewatt_consoles::*;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

/// Ask every address in `hosts` (and the broadcast addresses) at once, and gather the answers
/// for `wait`. One console answering on several protocols comes back once per protocol.
pub fn discover(hosts: &[Ipv4Addr], wait: Duration) -> Vec<Console> {
    if crate::live::loopback_only() {
        return Vec::new();
    }
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return Vec::new() };
    let _ = sock.set_broadcast(true);
    let ps = ps_search();
    let xbox = xbox_search();
    let steam = steam_search(rand::random());
    let targets = hosts.iter().copied().chain(crate::sysnet::broadcast_targets());
    for ip in targets {
        for p in PS_PORTS {
            let _ = sock.send_to(&ps, (ip, p));
        }
        let _ = sock.send_to(&xbox, (ip, XBOX_PORT));
        let _ = sock.send_to(&steam, (ip, STEAM_PORT));
    }
    // Steam clients also broadcast their status to 27036 now and then: hear those too when
    // nothing on this machine holds the port.
    let socks: Vec<UdpSocket> = std::iter::once(sock).chain(UdpSocket::bind(("0.0.0.0", STEAM_PORT)).ok()).collect();
    for s in &socks {
        let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
    }
    let mut out: Vec<Console> = Vec::new();
    let end = Instant::now() + wait;
    let mut buf = [0u8; 4096];
    while Instant::now() < end {
        for s in &socks {
            let Ok((n, SocketAddr::V4(from))) = s.recv_from(&mut buf) else { continue };
            let ip = *from.ip();
            let data = &buf[..n];
            let got = parse(ip, from.port(), data);
            if let Some(c) = got
                && !out.iter().any(|o| o.address == c.address && o.platform == c.platform)
            {
                out.push(c);
            }
        }
    }
    out.sort_by(|a, b| (a.address, a.platform).cmp(&(b.address, b.platform)));
    out
}
