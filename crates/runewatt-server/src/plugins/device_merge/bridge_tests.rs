//! What plugins' device registrations do with addresses and MACs, through the bridge.

use super::*;
use crate::entity_services::EntityServiceRouter;
use crate::plugins::bridge::{CoreBridge, PluginPolicy};
use runewatt_core::{EntityId, Runewatt};
use runewatt_plugin_host::bridge::{DeviceInfo, EntityDescription, HostBridge, StateUpdate};

const TV_MAC: [u8; 6] = [0xAA, 0xBB, 0xCC, 0x00, 0x11, 0x22];
const TV_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 20);

struct Rig {
    rw: Runewatt,
    bridge: Arc<CoreBridge>,
    _tmp: tempfile::TempDir,
}

fn rig() -> Rig {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let rw = Runewatt::new_in_memory();
    let tmp = tempfile::tempdir().unwrap();
    let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
    bridge.neighbors.set_source(Arc::new(|| Neighborhood {
        neighbors: vec![(TV_IP, TV_MAC), (Ipv4Addr::new(192, 168, 1, 1), [2, 0, 0, 0, 0, 1])],
        own: vec![Ipv4Addr::new(192, 168, 1, 9)],
        gateways: vec![Ipv4Addr::new(192, 168, 1, 1)],
    }));
    Rig { rw, bridge, _tmp: tmp }
}

impl Rig {
    /// A plugin allowed `domains`, reaching the typed addresses and, with `discovered`, any
    /// private one.
    fn plugin(&self, id: &str, domains: &[&str], typed: &[Ipv4Addr], discovered: bool) {
        let lan = LanReach { typed: typed.to_vec(), discovered, ..Default::default() };
        let entity_domains = domains.iter().map(ToString::to_string).collect();
        self.bridge.set_policy(id, PluginPolicy { entity_domains, lan, ..Default::default() });
    }

    async fn add(&self, plugin: &str, domain: &str, uid: &str, device: DeviceInfo) -> Result<String, String> {
        let mut desc = EntityDescription::new(domain, uid);
        desc.device = Some(device);
        let initial = StateUpdate { state: "on".into(), attributes: serde_json::json!({}) };
        self.bridge.register_entity(plugin, desc, initial).await.map_err(|e| e.to_string())
    }

    fn device_of(&self, entity: &str) -> runewatt_core::registry::DeviceEntry {
        let entry = self.rw.registries.entities.get(&EntityId::new(entity).unwrap()).unwrap();
        self.rw.registries.devices.get(&entry.device_id.unwrap()).unwrap()
    }
}

fn device(id: &str, connections: &[(&str, &str)]) -> DeviceInfo {
    DeviceInfo {
        identifiers: vec![id.into()],
        name: format!("Device {id}"),
        connections: connections.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
        ..Default::default()
    }
}

#[tokio::test]
async fn two_plugins_reaching_one_address_share_a_device() {
    let r = rig();
    // The TV plugin was typed the TV's address, the remote plugin found it; both say where.
    r.plugin("tv", &["media_player"], &[TV_IP], false);
    r.plugin("remote_hub", &["switch"], &[], true);
    let tv = r.add("tv", "media_player", "tv1", device("tv1", &[("ip", "192.168.1.20")])).await.unwrap();
    let dev = r.device_of(&tv);
    assert!(dev.connections.contains(&("mac".into(), "aa:bb:cc:00:11:22".into())), "{dev:?}");
    let sw = r.add("remote_hub", "switch", "power", device("ir-tv", &[("ip", "192.168.1.20")])).await.unwrap();
    let joined = r.device_of(&sw);
    assert_eq!(joined.id, dev.id);
    assert_eq!(joined.platforms(), ["tv", "remote_hub"]);
    // The address itself is never stored.
    assert!(!joined.connections.iter().any(|(k, _)| k == "ip"), "{joined:?}");
    assert!(r.bridge.warnings_of("remote_hub").is_empty());
}

#[tokio::test]
async fn a_reported_mac_another_plugin_holds_joins_only_when_this_machine_sees_it_there() {
    let r = rig();
    r.plugin("tv", &["media_player"], &[TV_IP], false);
    r.plugin("other", &["switch"], &[], true);
    let tv = r.add("tv", "media_player", "tv1", device("tv1", &[("ip", "192.168.1.20")])).await.unwrap();
    // Claimed without an address: refused, as before.
    let a = r.add("other", "switch", "a", device("a", &[("mac", "AA-BB-CC-00-11-22")])).await.unwrap();
    assert_ne!(r.device_of(&a).id, r.device_of(&tv).id);
    assert!(r.bridge.warnings_of("other")[0].contains("another integration's device has it"));
    // Claimed with the address that has it: joined.
    let b =
        r.add("other", "switch", "b", device("b", &[("mac", "aabbcc001122"), ("ip", "192.168.1.20")])).await.unwrap();
    assert_eq!(r.device_of(&b).id, r.device_of(&tv).id);
}

#[tokio::test]
async fn hub_children_and_unreachable_addresses_get_no_mac() {
    let r = rig();
    r.plugin("hub", &["light"], &[TV_IP], false);
    let bridge_light = r.add("hub", "light", "bridge", device("bridge", &[("ip", "192.168.1.20")])).await.unwrap();
    let mut child = device("bulb", &[]);
    child.via_device = Some("bridge".into());
    let bulb = r.add("hub", "light", "bulb", child).await.unwrap();
    assert!(r.device_of(&bridge_light).connections.iter().any(|(k, _)| k == "mac"));
    assert!(r.device_of(&bulb).connections.is_empty());
    // The address it was set up with isn't taken for any device: only the plugin knows which
    // of its devices is at it.
    r.plugin("one_tv", &["switch"], &[TV_IP], false);
    let quiet = r.add("one_tv", "switch", "q", device("q", &[])).await.unwrap();
    assert!(r.device_of(&quiet).connections.is_empty());
    // A child that names the hub's address anyway stays without it too.
    let mut child = device("bulb2", &[("ip", "192.168.1.20")]);
    child.via_device = Some("bridge".into());
    let bulb2 = r.add("hub", "light", "bulb2", child).await.unwrap();
    assert!(r.device_of(&bulb2).connections.is_empty());
    // An address outside the plugin's grants is ignored, with a warning.
    r.plugin("nosy", &["switch"], &[], false);
    let s = r.add("nosy", "switch", "s", device("s", &[("ip", "192.168.1.20")])).await.unwrap();
    assert!(r.device_of(&s).connections.is_empty());
    assert!(r.bridge.warnings_of("nosy")[0].contains("don't reach it"));
    // The router and this machine have no MAC to join on.
    r.plugin("router", &["sensor"], &[], true);
    let g = r.add("router", "sensor", "wan", device("gw", &[("ip", "192.168.1.1")])).await.unwrap();
    assert!(r.device_of(&g).connections.is_empty());
}

#[tokio::test]
async fn one_plugins_devices_behind_one_address_are_never_joined() {
    let r = rig();
    r.plugin("tv", &["media_player"], &[TV_IP], false);
    r.plugin("strip", &["switch"], &[], true);
    let tv = r.add("tv", "media_player", "tv1", device("tv1", &[("ip", "192.168.1.20")])).await.unwrap();
    let a = r.add("strip", "switch", "a", device("outlet-a", &[("ip", "192.168.1.20")])).await.unwrap();
    assert_eq!(r.device_of(&a).id, r.device_of(&tv).id);
    // A second device of the same plugin behind that address: it's a hub; nothing joins.
    let b = r.add("strip", "switch", "b", device("outlet-b", &[("ip", "192.168.1.20")])).await.unwrap();
    let (da, db) = (r.device_of(&a), r.device_of(&b));
    assert_ne!(da.id, db.id);
    assert_ne!(da.id, r.device_of(&tv).id);
    assert!(da.connections.is_empty() && db.connections.is_empty());
    assert_eq!(r.device_of(&tv).platforms(), ["tv"]);
}

#[tokio::test]
async fn locks_keep_their_own_device_and_preferred_sources_hide_newcomers() {
    let r = rig();
    r.plugin("tv", &["media_player"], &[TV_IP], false);
    r.plugin("other", &["switch", "lock"], &[], true);
    let tv = r.add("tv", "media_player", "tv1", device("tv1", &[("ip", "192.168.1.20")])).await.unwrap();
    let sw = r.add("other", "switch", "sw", device("o", &[("ip", "192.168.1.20")])).await.unwrap();
    let shared = r.device_of(&tv).id;
    assert_eq!(r.device_of(&sw).id, shared);
    // The owner shows only the TV plugin's entities; one the other plugin adds later is hidden.
    r.rw.registries.prefer_source(&shared, Some("tv")).unwrap();
    let sw2 = r.add("other", "switch", "sw2", device("o", &[("ip", "192.168.1.20")])).await.unwrap();
    let hidden = |e: &str| r.rw.registries.entities.get(&EntityId::new(e).unwrap()).unwrap().hidden_by;
    assert_eq!(hidden(&sw2).as_deref(), Some(runewatt_core::registry::HIDDEN_BY_SOURCE));
    assert_eq!(hidden(&tv), None);
    // A lock on that device takes the other plugin's part back out, under its old id.
    let lock = r.add("other", "lock", "door", device("o", &[("ip", "192.168.1.20")])).await.unwrap();
    let own = r.device_of(&lock);
    assert_ne!(own.id, shared);
    assert_eq!(r.device_of(&sw).id, own.id);
    assert_eq!(hidden(&sw2), None);
    assert_eq!(r.device_of(&tv).platforms(), ["tv"]);
}
