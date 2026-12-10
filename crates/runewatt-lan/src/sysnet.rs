//! This machine's own addresses and default gateway(s), which the LAN policy
//! treats specially: own addresses are never reachable, gateways only via an
//! address the user typed into config.

use std::net::IpAddr;

/// The address the OS would use toward the LAN (no packet is sent).
pub fn primary_ip() -> Option<IpAddr> {
    if crate::live::loopback_only() {
        return None;
    }
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.168.255.255:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

/// Every non-loopback address on this machine's interfaces (primary first).
pub fn self_ips() -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = primary_ip().into_iter().collect();
    if let Ok(ifs) = if_addrs::get_if_addrs() {
        for i in ifs {
            let ip = i.ip();
            if !ip.is_loopback() && !out.contains(&ip) {
                out.push(ip);
            }
        }
    }
    out
}

/// Default gateway(s). Linux reads /proc/net/route; elsewhere none are known
/// (the gateway rule then doesn't apply; configure `lan_gateways` explicitly).
pub fn gateways() -> Vec<IpAddr> {
    #[cfg(target_os = "linux")]
    {
        let mut out = Vec::new();
        if let Ok(t) = std::fs::read_to_string("/proc/net/route") {
            for line in t.lines().skip(1) {
                let f: Vec<&str> = line.split_whitespace().collect();
                if f.len() > 2
                    && f[1] == "00000000"
                    && let Ok(g) = u32::from_str_radix(f[2], 16)
                {
                    let ip = IpAddr::V4(std::net::Ipv4Addr::from(g.to_le_bytes()));
                    if !ip.is_unspecified() && !out.contains(&ip) {
                        out.push(ip);
                    }
                }
            }
        }
        out
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// Hosts this machine has talked to lately: the IPv4 neighbor (ARP) table. Linux reads
/// /proc/net/arp; elsewhere none are known.
pub fn neighbors() -> Vec<std::net::Ipv4Addr> {
    neighbor_table().into_iter().map(|(ip, _)| ip).collect()
}

/// The neighbor table with each host's MAC address. Linux reads /proc/net/arp; Windows and
/// macOS ask `arp -a`.
pub fn neighbor_table() -> Vec<(std::net::Ipv4Addr, [u8; 6])> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/net/arp").map(|t| parse_arp(&t)).unwrap_or_default()
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        std::process::Command::new("arp")
            .arg("-a")
            .output()
            .map(|o| parse_arp_a(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        Vec::new()
    }
}

/// The complete entries of a /proc/net/arp table (flags 0x2 set), private addresses only.
pub fn parse_arp(table: &str) -> Vec<(std::net::Ipv4Addr, [u8; 6])> {
    let mut out: Vec<(std::net::Ipv4Addr, [u8; 6])> = Vec::new();
    for line in table.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (Some(ip), Some(flags), Some(mac)) = (f.first(), f.get(2), f.get(3)) else { continue };
        let complete = u32::from_str_radix(flags.trim_start_matches("0x"), 16).is_ok_and(|v| v & 0x2 != 0);
        if let (Ok(ip), Some(mac)) = (ip.parse::<std::net::Ipv4Addr>(), mac_of(mac))
            && complete
            && ip.is_private()
            && !out.iter().any(|(o, _)| *o == ip)
        {
            out.push((ip, mac));
        }
    }
    out
}

/// `arp -a` on Windows (`192.168.1.1   aa-bb-cc-dd-ee-ff   dynamic`) or macOS
/// (`? (192.168.1.1) at aa:bb:cc:dd:ee:ff on en0`): each line's address and MAC, private
/// unicast addresses only.
pub fn parse_arp_a(text: &str) -> Vec<(std::net::Ipv4Addr, [u8; 6])> {
    let mut out: Vec<(std::net::Ipv4Addr, [u8; 6])> = Vec::new();
    for line in text.lines() {
        let words = line.split_whitespace().map(|w| w.trim_matches(['(', ')']));
        let (mut ip, mut mac) = (None, None);
        for w in words {
            ip = ip.or_else(|| w.parse::<std::net::Ipv4Addr>().ok());
            mac = mac.or_else(|| mac_of(w));
        }
        if let (Some(ip), Some(mac)) = (ip, mac)
            && ip.is_private()
            && mac[0] & 1 == 0
            && mac != [0; 6]
            && !out.iter().any(|(o, _)| *o == ip)
        {
            out.push((ip, mac));
        }
    }
    out
}

/// `aa:bb:cc:dd:ee:ff` or `aa-bb-cc-dd-ee-ff` (macOS drops leading zeros: `a:b:c:d:e:f`),
/// not all zeros.
fn mac_of(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = s.split([':', '-']).collect();
    if parts.len() != 6 {
        return None;
    }
    let mut mac = [0u8; 6];
    for (b, p) in mac.iter_mut().zip(parts) {
        if p.is_empty() || p.len() > 2 {
            return None;
        }
        *b = u8::from_str_radix(p, 16).ok()?;
    }
    (mac != [0; 6]).then_some(mac)
}

/// Nudge every host in `hosts` to answer ARP, so the neighbor table lists the ones that are
/// on: one empty datagram each to the discard port (nothing listens there; the kernel
/// resolves the address before sending). Then wait `settle` for the answers.
pub fn wake_neighbors(hosts: &[std::net::Ipv4Addr], settle: std::time::Duration) {
    if crate::live::loopback_only() {
        return;
    }
    if let Ok(s) = std::net::UdpSocket::bind("0.0.0.0:0") {
        let _ = s.set_nonblocking(true);
        for h in hosts {
            let _ = s.send_to(&[], (*h, 9));
        }
    }
    std::thread::sleep(settle);
}

/// Interfaces that are containers' or VPNs' own networks, not the home network.
const NOT_HOME: [&str; 8] = ["docker", "br-", "veth", "virbr", "cni", "flannel", "tailscale", "zt"];

/// Every other address on the private IPv4 networks this machine is on, at most the 254
/// around each of its addresses (the /24 when the network is bigger), for an asked-for sweep.
pub fn subnet_hosts() -> Vec<std::net::Ipv4Addr> {
    let mut nets = Vec::new();
    if let Ok(ifs) = if_addrs::get_if_addrs() {
        for i in ifs {
            if let if_addrs::IfAddr::V4(a) = &i.addr
                && !NOT_HOME.iter().any(|p| i.name.starts_with(p))
            {
                nets.push((a.ip, a.netmask));
            }
        }
    }
    hosts_around(&nets)
}

/// The hosts of each `(own address, netmask)`'s network, narrowed to a /24, without the
/// network and broadcast addresses or this machine's own.
pub fn hosts_around(nets: &[(std::net::Ipv4Addr, std::net::Ipv4Addr)]) -> Vec<std::net::Ipv4Addr> {
    let own: Vec<std::net::Ipv4Addr> = nets.iter().map(|n| n.0).collect();
    let mut out = Vec::new();
    for &(ip, mask) in nets {
        if !ip.is_private() || ip.is_loopback() {
            continue;
        }
        let mask = u32::from(mask) | 0xffff_ff00;
        let net = u32::from(ip) & mask;
        let broadcast = net | !mask;
        for h in net + 1..broadcast {
            let h = std::net::Ipv4Addr::from(h);
            if !own.contains(&h) && !out.contains(&h) {
                out.push(h);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn reads_complete_private_neighbors() {
        let t = "IP address       HW type     Flags       HW address            Mask     Device\n\
                 192.168.1.1      0x1         0x2         aa:bb:cc:dd:ee:ff     *        eth0\n\
                 192.168.1.7      0x1         0x0         00:00:00:00:00:00     *        eth0\n\
                 8.8.8.8          0x1         0x2         aa:bb:cc:dd:ee:00     *        eth0\n\
                 10.0.0.5         0x1         0x6         aa:bb:cc:dd:ee:01     *        wlan0\n";
        assert_eq!(
            parse_arp(t),
            [
                (Ipv4Addr::new(192, 168, 1, 1), [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]),
                (Ipv4Addr::new(10, 0, 0, 5), [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01])
            ]
        );
    }

    #[test]
    fn reads_arp_a_on_windows_and_macos() {
        let windows = "Interface: 192.168.1.20 --- 0x7\n  Internet Address      Physical Address      Type\n  \
                       192.168.1.1           aa-bb-cc-dd-ee-ff     dynamic\n  \
                       192.168.1.255         ff-ff-ff-ff-ff-ff     static\n  \
                       224.0.0.22            01-00-5e-00-00-16     static\n";
        assert_eq!(parse_arp_a(windows), [(Ipv4Addr::new(192, 168, 1, 1), [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff])]);
        let macos = "? (192.168.1.7) at 0:17:88:a:bc:ff on en0 ifscope [ethernet]\n\
                     ? (192.168.1.9) at (incomplete) on en0 ifscope [ethernet]\n";
        assert_eq!(parse_arp_a(macos), [(Ipv4Addr::new(192, 168, 1, 7), [0, 0x17, 0x88, 0x0a, 0xbc, 0xff])]);
    }

    #[test]
    fn sweeps_at_most_the_slash_24_around_each_address() {
        let h = hosts_around(&[(Ipv4Addr::new(192, 168, 1, 10), Ipv4Addr::new(255, 255, 255, 0))]);
        assert_eq!(h.len(), 253);
        assert!(!h.contains(&Ipv4Addr::new(192, 168, 1, 10)));
        assert_eq!(h[0], Ipv4Addr::new(192, 168, 1, 1));
        let h = hosts_around(&[(Ipv4Addr::new(10, 1, 2, 3), Ipv4Addr::new(255, 0, 0, 0))]);
        assert_eq!((h.len(), h[0], h[252]), (253, Ipv4Addr::new(10, 1, 2, 1), Ipv4Addr::new(10, 1, 2, 254)));
        let h = hosts_around(&[(Ipv4Addr::new(192, 168, 1, 10), Ipv4Addr::new(255, 255, 255, 252))]);
        assert_eq!(h, [Ipv4Addr::new(192, 168, 1, 9)]);
        assert!(hosts_around(&[(Ipv4Addr::new(100, 64, 0, 1), Ipv4Addr::new(255, 192, 0, 0))]).is_empty());
    }
}
