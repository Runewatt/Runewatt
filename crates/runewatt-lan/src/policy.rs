//! LAN safety rules that sit on top of capability grants (docs/plugins.md,
//! "LAN safety"). Every Runewatt host enforces these for runewatt:lan.

use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::net::IpAddr;

pub const MAX_CONCURRENT_CONNS: usize = 8;
pub const MAX_CONNECTS_PER_MIN: usize = 30;
pub const MAX_NEW_TARGETS_PER_HOUR: usize = 32;
/// Trust-on-first-use certificate pins a plugin may hold. Past it a new, unpinned target is
/// refused; pins are never evicted, so a device already pinned keeps its pin.
pub const MAX_TLS_PINS: usize = 1024;
pub const MAX_DISCOVERY_PER_MIN: usize = 6;
pub const MAX_LAN_HTTP_PER_MIN: usize = 300;
pub const MAX_WOL_PER_MIN: usize = 4;
pub const MAX_LISTENERS: usize = 4;
pub const MAX_INBOUND_CONNS: usize = 16;
pub const MAX_ACCEPTS_PER_MIN: usize = 120;
pub const MAX_ADVERTS_PER_MIN: usize = 20;
pub const MAX_ADVERTS: usize = 4;
/// runewatt:udp: open sockets, datagrams sent a minute, broadcasts and multicasts a minute.
pub const MAX_UDP_SOCKETS: usize = 4;
/// Bluetooth (`runewatt:ble@0.1.0`): connections at once, advertisements a call returns,
/// connects and GATT operations a minute, bytes a write.
pub const MAX_BLE_CONNECTIONS: usize = 2;
pub const MAX_BLE_ADS: usize = 256;
pub const MAX_GATT_OPS_PER_MIN: usize = 600;
pub const MAX_GATT_WRITE: usize = 512;
/// Serial ports (`runewatt:serial@0.1.0`): ports open at once, bytes a write or a read.
pub const MAX_SERIAL_PORTS: usize = 4;
pub const MAX_SERIAL_IO: usize = 4096;
/// Most bytes one TCP `read-until` gathers looking for its delimiter, whatever the plugin asks.
pub const MAX_READ_UNTIL: u32 = 1 << 20;
pub const MAX_UDP_SENDS_PER_MIN: usize = 600;
pub const MAX_BROADCASTS_PER_MIN: usize = 6;
/// Largest datagram a plugin may send: one Ethernet frame's worth.
pub const MAX_DATAGRAM: usize = 1472;
pub const MAX_UDP6_SEND: usize = 1232;
pub const MAX_UDP6_RECEIVE: usize = 2048;
pub const MAX_UDP6_TIMEOUT_MS: u32 = 100;
/// How long after a broadcast or multicast any LAN sender's answer is let through.
pub const BROADCAST_ANSWER_MS: u64 = 10_000;
/// First port the host hands out for plugin listeners (stable per plugin + name).
pub const LISTEN_PORT_BASE: u16 = 21070;

/// Who may connect to a plugin's listener: LAN clients only. Loopback is refused
/// too (other programs on this machine), as are public addresses.
pub fn inbound_peer_ok(ip: IpAddr, extra: &[String]) -> bool {
    (is_private(ip) && hard_block(ip).is_none()) || extra_lan(extra, &ip.to_string())
}

/// mDNS service types: `_name._tcp.local.` / `_name._udp.local.`
pub fn valid_service_type(t: &str) -> bool {
    let Some(rest) = t.strip_prefix('_') else { return false };
    let Some(name) = rest.strip_suffix("._tcp.local.").or_else(|| rest.strip_suffix("._udp.local.")) else {
        return false;
    };
    (1..=15).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Addresses no plugin may ever reach, whatever it was granted.
pub fn hard_block(ip: IpAddr) -> Option<&'static str> {
    if ip.is_loopback() {
        return Some("loopback (services on this machine)");
    }
    if ip.is_unspecified() {
        return Some("unspecified address");
    }
    if ip.is_multicast() {
        return Some("multicast");
    }
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_broadcast() {
                return Some("broadcast");
            }
            // Cloud instance-metadata services (AWS/GCP/Azure/OCI and friends).
            if v4.octets() == [169, 254, 169, 254] || v4.octets() == [169, 254, 170, 2] {
                return Some("cloud metadata service");
            }
        }
        IpAddr::V6(v6) => {
            if v6.segments() == [0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254] {
                return Some("cloud metadata service");
            }
            if let Some(v4) = v6.to_ipv4_mapped() {
                return hard_block(IpAddr::V4(v4));
            }
        }
    }
    None
}

/// Private, link-local or unique-local: the only ranges runewatt:lan serves.
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private(IpAddr::V4(v4));
            }
            let s = v6.segments()[0];
            (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

/// Names that can only mean something on the local network.
pub fn is_lan_name(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    !h.is_empty() && (h.ends_with(".local") || h.ends_with(".lan") || h.ends_with(".home.arpa") || !h.contains('.'))
}

/// Operator escape hatch for containers and tunnels: hosts or addresses the
/// operator explicitly declared to be "on the LAN" (host policy
/// `lan_extra_hosts`, the "Extra LAN hosts" setting; harness `extra_lan`). Hard blocks still apply.
pub fn extra_lan(extra: &[String], host_or_ip: &str) -> bool {
    extra.iter().any(|h| !h.trim().is_empty() && h.trim().eq_ignore_ascii_case(host_or_ip))
}

/// Sliding-window rate limiter keyed by time in ms.
#[derive(Debug, Default, Clone)]
pub struct Window(VecDeque<u64>);

impl Window {
    pub fn allow(&mut self, now: u64, window_ms: u64, max: usize) -> bool {
        while self.0.front().is_some_and(|t| now.saturating_sub(*t) >= window_ms) {
            self.0.pop_front();
        }
        if self.0.len() >= max {
            return false;
        }
        self.0.push_back(now);
        true
    }
}

#[derive(Debug, Default, Clone)]
pub struct Limits {
    pub connects: Window,
    pub new_targets: Window,
    pub discovery: Window,
    pub http: Window,
    pub wol: Window,
    pub accepts: Window,
    pub adverts: Window,
    pub udp_sends: Window,
    pub broadcasts: Window,
    pub gatt_ops: Window,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditEntry {
    pub kind: String,
    pub host: String,
    pub ip: IpAddr,
    pub port: u16,
    pub first_ms: u64,
    pub last_ms: u64,
    pub count: u64,
}

/// Every (kind, address, port) a plugin touched, for the UI and anomaly alerts.
#[derive(Debug, Default, Clone)]
pub struct Audit(pub BTreeMap<(String, IpAddr, u16), AuditEntry>);

impl Audit {
    pub fn seen(&self, kind: &str, ip: IpAddr, port: u16) -> bool {
        self.0.contains_key(&(kind.to_string(), ip, port))
    }
    /// Returns true if this target is new.
    pub fn record(&mut self, kind: &str, host: &str, ip: IpAddr, port: u16, now: u64) -> bool {
        let key = (kind.to_string(), ip, port);
        if let Some(e) = self.0.get_mut(&key) {
            e.last_ms = now;
            e.count += 1;
            return false;
        }
        self.0.insert(
            key,
            AuditEntry { kind: kind.into(), host: host.into(), ip, port, first_ms: now, last_ms: now, count: 1 },
        );
        true
    }
}

/// Normalize a SHA-256 fingerprint ("AB:CD..." or "abcd...") for comparison.
pub fn norm_fp(s: &str) -> String {
    s.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocks() {
        assert!(hard_block("169.254.169.254".parse().unwrap()).is_some());
        assert!(hard_block("127.0.0.1".parse().unwrap()).is_some());
        assert!(hard_block("::ffff:127.0.0.1".parse().unwrap()).is_some());
        assert!(hard_block("192.168.1.4".parse().unwrap()).is_none());
        assert!(is_private("169.254.10.10".parse().unwrap()));
        assert!(!is_private("8.8.8.8".parse().unwrap()));
    }
    #[test]
    fn window() {
        let mut w = Window::default();
        assert!(w.allow(0, 1000, 2));
        assert!(w.allow(1, 1000, 2));
        assert!(!w.allow(2, 1000, 2));
        assert!(w.allow(1001, 1000, 2));
    }
}
