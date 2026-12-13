//! The same physical device, provided by several plugins, as one device.
//!
//! Plugins mostly know a device by its LAN address, not its MAC. When one registers a device,
//! the bridge works out the device's address and reads the MAC behind it from this machine's
//! neighbor (ARP) table; the device registry then adds it to the device or joins the device
//! with another plugin's that has the same MAC (runewatt-core's `registry::sources` has the
//! rules: never a child device, never two devices of one plugin, never ones the owner
//! separated, never a device with a lock, alarm or camera).
//!
//! The address is an `("ip", "192.168.1.20")` connection the plugin gave (the SDK's
//! `DeviceInfo::address`; never stored, since addresses change), if the plugin's LAN grants
//! reach it, and only on a device without a parent. Only the plugin knows which of its devices
//! really is at an address and which sits behind a hub there, so the host never guesses one
//! from the plugin's settings. Never the router, this machine, or an address outside the
//! private ranges.

use runewatt_pkg::Capability;
use runewatt_pkg::lan::{LanCapability, LanTarget, in_cidr};
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long one read of the neighbor table answers for.
const NEIGHBORS_FRESH: Duration = Duration::from_secs(30);

/// The connection kind a plugin uses to say where a device is (not stored).
pub const ADDRESS_KIND: &str = "ip";

/// Which LAN addresses a plugin's grants reach.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LanReach {
    /// Addresses the owner typed into the plugin's settings for `{config.<key>}` grants.
    pub typed: Vec<Ipv4Addr>,
    /// A `{discovered}` grant: whatever its discovery finds.
    pub discovered: bool,
    pub cidrs: Vec<(IpAddr, u8)>,
}

impl LanReach {
    /// From the granted capabilities and the plugin's settings (defaults filled in).
    pub fn of(caps: &[Capability], settings: &Value) -> Self {
        let mut out = LanReach::default();
        for c in caps {
            let Capability::Lan(
                LanCapability::Http(target) | LanCapability::Tcp(target, _) | LanCapability::Udp(target, _),
            ) = c
            else {
                continue;
            };
            match target {
                LanTarget::Config(key) => {
                    let values: Vec<&str> = match settings.get(key) {
                        Some(Value::String(s)) => vec![s],
                        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
                        _ => vec![],
                    };
                    for ip in values.into_iter().filter_map(typed_address) {
                        if !out.typed.contains(&ip) {
                            out.typed.push(ip);
                        }
                    }
                }
                LanTarget::Discovered => out.discovered = true,
                LanTarget::Cidr(net, bits) => out.cidrs.push((*net, *bits)),
            }
        }
        out
    }

    pub fn reaches(&self, ip: Ipv4Addr) -> bool {
        self.typed.contains(&ip)
            || (self.discovered && ip.is_private())
            || self.cidrs.iter().any(|(net, bits)| in_cidr(IpAddr::V4(ip), *net, *bits))
    }
}

/// A private IPv4 address from a settings value: `192.168.1.20`, `192.168.1.20:8080` or
/// `http://192.168.1.20:8080/path`. Host names aren't looked up.
pub fn typed_address(s: &str) -> Option<Ipv4Addr> {
    let s = s.trim();
    let s = s.split_once("://").map_or(s, |(_, rest)| rest);
    let s = s.split(['/', '?', '#']).next()?;
    let s = s.rsplit('@').next()?;
    let host = s.split_once(':').map_or(s, |(h, _)| h);
    host.parse::<Ipv4Addr>().ok().filter(Ipv4Addr::is_private)
}

/// This machine's view of the LAN: the neighbor table and the addresses that are never a
/// plugin's device.
#[derive(Debug, Clone, Default)]
pub struct Neighborhood {
    pub neighbors: Vec<(Ipv4Addr, [u8; 6])>,
    pub own: Vec<Ipv4Addr>,
    pub gateways: Vec<Ipv4Addr>,
}

fn v4s(ips: Vec<IpAddr>) -> Vec<Ipv4Addr> {
    ips.into_iter()
        .filter_map(|ip| match ip {
            IpAddr::V4(a) => Some(a),
            IpAddr::V6(_) => None,
        })
        .collect()
}

impl Neighborhood {
    /// Read it now (blocking: `arp -a` on Windows and macOS).
    pub fn read() -> Self {
        use runewatt_lan::sysnet;
        Neighborhood {
            neighbors: sysnet::neighbor_table(),
            own: v4s(sysnet::self_ips()),
            gateways: v4s(sysnet::gateways()),
        }
    }

    /// The MAC behind a device's address, as `aa:bb:cc:dd:ee:ff`; none for the router, this
    /// machine, a public address, or one the table doesn't have.
    pub fn mac_of(&self, ip: Ipv4Addr) -> Option<String> {
        if !ip.is_private() || self.own.contains(&ip) || self.gateways.contains(&ip) {
            return None;
        }
        let (_, mac) = self.neighbors.iter().find(|(a, _)| *a == ip)?;
        runewatt_core::registry::normalize_mac(&runewatt_lan::oui::format(*mac))
    }
}

/// Where the neighbor table comes from (the real one, or a test's).
pub type NeighborSource = Arc<dyn Fn() -> Neighborhood + Send + Sync>;

/// The neighbor table, read at most once per [`NEIGHBORS_FRESH`].
pub struct Neighbors {
    source: parking_lot::RwLock<NeighborSource>,
    cached: parking_lot::Mutex<Option<(Instant, Arc<Neighborhood>)>>,
}

impl Default for Neighbors {
    fn default() -> Self {
        Neighbors { source: parking_lot::RwLock::new(Arc::new(Neighborhood::read)), cached: Default::default() }
    }
}

impl Neighbors {
    pub fn set_source(&self, source: NeighborSource) {
        *self.source.write() = source;
        *self.cached.lock() = None;
    }

    pub async fn get(&self) -> Arc<Neighborhood> {
        if let Some((at, n)) = &*self.cached.lock()
            && at.elapsed() < NEIGHBORS_FRESH
        {
            return n.clone();
        }
        let source = self.source.read().clone();
        let n = Arc::new(tokio::task::spawn_blocking(move || source()).await.unwrap_or_default());
        *self.cached.lock() = Some((Instant::now(), n.clone()));
        n
    }
}

/// The address a plugin gave for a device (`("ip", ..)` connections, taken out of the list),
/// if its grants reach it. `Err` names a LAN address it gave that they don't.
pub fn take_address(connections: &mut Vec<(String, String)>, reach: &LanReach) -> Result<Option<Ipv4Addr>, String> {
    let mut given = None;
    connections.retain(|(kind, value)| {
        if kind.eq_ignore_ascii_case(ADDRESS_KIND) {
            given.get_or_insert(value.clone());
            false
        } else {
            true
        }
    });
    let Some(value) = given else { return Ok(None) };
    // A host name or public address isn't wrong, just not one this machine has a MAC for.
    match typed_address(&value) {
        Some(ip) if reach.reaches(ip) => Ok(Some(ip)),
        Some(_) => Err(value),
        None => Ok(None),
    }
}

#[cfg(test)]
mod bridge_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn caps(list: &[&str]) -> Vec<Capability> {
        list.iter().map(|c| c.parse().unwrap()).collect()
    }

    #[test]
    fn typed_addresses_are_private_ipv4_in_any_common_spelling() {
        for s in ["192.168.1.20", " 192.168.1.20:8001", "http://192.168.1.20:8080/x", "https://u:p@192.168.1.20/"] {
            assert_eq!(typed_address(s), Some(Ipv4Addr::new(192, 168, 1, 20)), "{s}");
        }
        for s in ["tv.local", "8.8.8.8", "", "http://[fe80::1]/"] {
            assert_eq!(typed_address(s), None, "{s}");
        }
    }

    #[test]
    fn reach_follows_the_grants_and_the_typed_settings() {
        let settings = json!({"host": "192.168.1.20", "other": "10.0.0.5", "hosts": ["192.168.1.30", "nas.local"]});
        let r = LanReach::of(&caps(&["lan:http:{config.host}", "lan:tcp:{config.hosts}:80"]), &settings);
        assert_eq!(r.typed, [Ipv4Addr::new(192, 168, 1, 20), Ipv4Addr::new(192, 168, 1, 30)]);
        assert!(r.reaches(Ipv4Addr::new(192, 168, 1, 20)));
        assert!(!r.reaches(Ipv4Addr::new(10, 0, 0, 5)));
        let one = LanReach::of(&caps(&["lan:http:{config.host}", "lan:tcp:{config.host}:8002"]), &settings);
        assert_eq!(one.typed, [Ipv4Addr::new(192, 168, 1, 20)]);
        let disc = LanReach::of(&caps(&["lan:http:{discovered}"]), &settings);
        assert!(disc.reaches(Ipv4Addr::new(10, 0, 0, 5)) && !disc.reaches(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(disc.typed.is_empty());
    }

    #[test]
    fn addresses_are_taken_out_of_the_connections_and_checked_against_the_grants() {
        let reach = LanReach { typed: vec![Ipv4Addr::new(192, 168, 1, 20)], ..Default::default() };
        let mut c =
            vec![("ip".to_owned(), "192.168.1.20".to_owned()), ("mac".to_owned(), "aa:bb:cc:dd:ee:01".to_owned())];
        assert_eq!(take_address(&mut c, &reach), Ok(Some(Ipv4Addr::new(192, 168, 1, 20))));
        assert_eq!(c, [("mac".to_owned(), "aa:bb:cc:dd:ee:01".to_owned())]);
        let mut c = vec![("IP".to_owned(), "192.168.1.99".to_owned())];
        assert_eq!(take_address(&mut c, &reach), Err("192.168.1.99".to_owned()));
        assert!(c.is_empty());
        assert_eq!(take_address(&mut vec![], &reach), Ok(None));
        let mut c = vec![("ip".to_owned(), "tv.local:8001".to_owned())];
        assert_eq!(take_address(&mut c, &reach), Ok(None));
        assert!(c.is_empty());
    }

    #[test]
    fn the_router_this_machine_and_unknown_addresses_have_no_mac() {
        let n = Neighborhood {
            neighbors: vec![
                (Ipv4Addr::new(192, 168, 1, 1), [0, 1, 2, 3, 4, 5]),
                (Ipv4Addr::new(192, 168, 1, 20), [0xAA, 0xBB, 0xCC, 0, 0x11, 0x22]),
                (Ipv4Addr::new(192, 168, 1, 9), [0, 1, 2, 3, 4, 9]),
            ],
            own: vec![Ipv4Addr::new(192, 168, 1, 9)],
            gateways: vec![Ipv4Addr::new(192, 168, 1, 1)],
        };
        assert_eq!(n.mac_of(Ipv4Addr::new(192, 168, 1, 20)).as_deref(), Some("aa:bb:cc:00:11:22"));
        for ip in [[192, 168, 1, 1], [192, 168, 1, 9], [192, 168, 1, 77]] {
            assert_eq!(n.mac_of(Ipv4Addr::from(ip)), None, "{ip:?}");
        }
    }
}
