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
