use runewatt_harness::LanError as HostError;
use runewatt_harness::fakes::homekit::Accessory;
use runewatt_harness::*;
use std::time::Duration;

const ECOBEE_IP: &str = "192.168.1.70";
const ECOBEE_PORT: u16 = 1200;
const BRIDGE_IP: &str = "192.168.1.71";
const BRIDGE_PORT: u16 = 51826;
const ECOBEE_CODE: &str = "123-45-678";
const BRIDGE_CODE: &str = "031-45-154";

struct Home {
    ecobee: Accessory,
    bridge: Accessory,
}

fn net(home: &Home) -> FakeNet {
    FakeNet::new()
        .mdns(home.ecobee.mdns(ECOBEE_IP, ECOBEE_PORT))
        .mdns(home.bridge.mdns(BRIDGE_IP, BRIDGE_PORT))
        .tcp(ECOBEE_IP, ECOBEE_PORT, home.ecobee.session())
        .tcp(BRIDGE_IP, BRIDGE_PORT, home.bridge.session())
}

fn home() -> Home {
    let h = Home { ecobee: Accessory::ecobee(ECOBEE_CODE), bridge: Accessory::bridge(BRIDGE_CODE) };
    h.bridge.0.lock().unwrap().chunked = true; // exercise chunked /accessories
    h
}

fn started(home: &Home) -> Harness {
    let mut h = Harness::new("homekit").net(net(home)).build().unwrap();
    h.init().unwrap();
    h
}

fn paired(home: &Home) -> Harness {
    let mut h = started(home);
    let r = h
        .call("hap_controller.pair", &[], json!({ "id": home.ecobee.id(), "setup_code": "12345678" }))
        .unwrap()
        .unwrap();
    assert_eq!(r["entities"], json!(6), "{r}");
    let r = h
        .call("hap_controller.pair", &[], json!({ "id": home.bridge.id(), "setup_code": BRIDGE_CODE }))
        .unwrap()
        .unwrap();
    assert_eq!(r["entities"], json!(5), "{r}");
    h
}

#[test]
fn discovery_lists_accessories() {
    let home = home();
    let mut h = started(&home);
    let r = h.call("hap_controller.discover", &[], json!({})).unwrap().unwrap();
    let list = r["accessories"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    let eco = list.iter().find(|a| a["id"] == "AA:BB:CC:00:11:22").unwrap();
    assert_eq!(eco["model"], "ecobee3");
    assert_eq!(eco["category"], 9);
    assert_eq!(eco["available_to_pair"], true);
    assert_eq!(eco["paired_with_runewatt"], false);
    // The controller identity is generated once, in the host keystore.
    let k = h.host().lan.keystore.get("controller").expect("controller key");
    assert!(k.key_pem.starts_with("ED25519-SEED:"));
    assert!(h.imports().iter().any(|i| i.starts_with("runewatt:lan/keystore")));
}

#[test]
fn pair_setup_and_entities() {
    let home = home();
    let h = paired(&home);
    assert_eq!(home.ecobee.0.lock().unwrap().pairings.len(), 1);
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);

    // ecobee: thermostat + humidity, occupancy at the thermostat, remote sensors.
    let t = h.find("climate", "AA:BB:CC:00:11:22-1-16");
    assert_eq!(t, "climate.hallway");
    assert_eq!(h.state(&t).state, "heat");
    assert_eq!(h.attr(&t, "current_temperature"), json!(20.5));
    assert_eq!(h.attr(&t, "temperature"), json!(21.0));
    assert_eq!(h.attr(&t, "hvac_action"), "heating");
    assert_eq!(h.attr(&t, "current_humidity"), json!(41.0));
    let bedroom = h.find("sensor", "AA:BB:CC:00:11:22-2-16");
    assert_eq!(bedroom, "sensor.bedroom");
    assert_eq!(h.state(&bedroom).state, "18.5");
    assert_eq!(h.state(&h.find("binary_sensor", "AA:BB:CC:00:11:22-3-20")).state, "on");
    assert_eq!(h.state(&h.find("binary_sensor", "AA:BB:CC:00:11:22-1-30")).state, "on");

    // bridge: light, lock, blind, fan, contact sensor.
    let lamp = h.find("light", "DE:AD:BE:EF:00:01-2-10");
    assert_eq!(h.state(&lamp).state, "on");
    assert_eq!(h.attr(&lamp, "brightness"), json!(128));
    assert_eq!(h.attr(&lamp, "color_temp_kelvin"), json!(4000));
    assert_eq!(h.state(&h.find("lock", "DE:AD:BE:EF:00:01-3-10")).state, "locked");
    let blind = h.find("cover", "DE:AD:BE:EF:00:01-4-10");
    assert_eq!(h.state(&blind).state, "open");
    assert_eq!(h.attr(&blind, "current_position"), json!(100));
    assert_eq!(h.state(&h.find("fan", "DE:AD:BE:EF:00:01-5-10")).state, "off");
    assert_eq!(h.state(&h.find("binary_sensor", "DE:AD:BE:EF:00:01-6-10")).state, "off");
}

#[test]
fn wrong_setup_code_is_refused() {
    let home = home();
    let mut h = started(&home);
    let err =
        h.call("hap_controller.pair", &[], json!({ "id": home.ecobee.id(), "setup_code": "111-11-111" })).unwrap_err();
    assert!(err.contains("authentication failed"), "{err}");
    assert_eq!(home.ecobee.0.lock().unwrap().failed_setups, 1);
    assert!(home.ecobee.0.lock().unwrap().pairings.is_empty());
    assert!(!h.host().storage.contains_key("pairings"));
    let err = h.call("hap_controller.pair", &[], json!({ "id": home.ecobee.id(), "setup_code": "1234" })).unwrap_err();
    assert!(err.contains("8-digit"), "{err}");
}

#[test]
fn already_paired_accessory_says_so() {
    let home = home();
    home.bridge.0.lock().unwrap().pairings.insert("apple-home".into(), vec![0; 32]);
    let mut h = started(&home);
    let err =
        h.call("hap_controller.pair", &[], json!({ "id": home.bridge.id(), "setup_code": BRIDGE_CODE })).unwrap_err();
    assert!(err.contains("already paired"), "{err}");
}

#[test]
fn commands_write_characteristics() {
    let home = home();
    let mut h = paired(&home);
    let t = h.find("climate", "AA:BB:CC:00:11:22-1-16");
    h.call("climate.set_temperature", &[&t], json!({ "temperature": 22.5 })).unwrap();
    assert_eq!(home.ecobee.get(1, 20), json!(22.5));
    assert_eq!(h.attr(&t, "temperature"), json!(22.5));
    h.call("climate.set_hvac_mode", &[&t], json!({ "hvac_mode": "heat_cool" })).unwrap();
    assert_eq!(home.ecobee.get(1, 18), json!(3));
    assert_eq!(h.attr(&t, "target_temp_low"), json!(19.0));
    assert_eq!(h.attr(&t, "target_temp_high"), json!(25.0));
    h.call("climate.set_temperature", &[&t], json!({ "target_temp_low": 18, "target_temp_high": 26 })).unwrap();
    assert_eq!((home.ecobee.get(1, 23), home.ecobee.get(1, 22)), (json!(18.0), json!(26.0)));
    // The derived "current state" change comes back as an event.
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&t, "hvac_action"), "idle");

    let lamp = h.find("light", "DE:AD:BE:EF:00:01-2-10");
    h.call("light.turn_on", &[&lamp], json!({ "brightness": 255, "color_temp_kelvin": 2700 })).unwrap();
    assert_eq!((home.bridge.get(2, 12), home.bridge.get(2, 13)), (json!(100), json!(370)));
    assert_eq!(h.attr(&lamp, "brightness"), json!(255));
    h.call("light.turn_off", &[&lamp], json!({})).unwrap();
    assert_eq!(home.bridge.get(2, 11), json!(false));
    assert_eq!(h.state(&lamp).state, "off");

    let lock = h.find("lock", "DE:AD:BE:EF:00:01-3-10");
    h.call("lock.unlock", &[&lock], json!({})).unwrap();
    assert_eq!(h.state(&lock).state, "unlocking", "target set, current not yet reported");
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&lock).state, "unlocked");

    let blind = h.find("cover", "DE:AD:BE:EF:00:01-4-10");
    h.call("cover.set_cover_position", &[&blind], json!({ "position": 30 })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&blind, "current_position"), json!(30));
    h.call("cover.stop_cover", &[&blind], json!({})).unwrap();
    assert_eq!(home.bridge.get(4, 14), json!(true), "uses Hold Position when available");

    let fan = h.find("fan", "DE:AD:BE:EF:00:01-5-10");
    h.call("fan.set_percentage", &[&fan], json!({ "percentage": 60 })).unwrap();
    assert_eq!((home.bridge.get(5, 11), home.bridge.get(5, 12)), (json!(1), json!(60.0)));
    assert_eq!(h.attr(&fan, "percentage"), json!(60));
}

#[test]
fn live_events_update_entities() {
    let home = home();
    let mut h = paired(&home);
    home.ecobee.set(2, 17, json!(19.25)); // someone opened a window in the bedroom
    home.ecobee.set(2, 21, json!(1));
    home.bridge.set(6, 11, json!(1)); // patio door opened
    home.bridge.set(2, 12, json!(20));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("sensor", "AA:BB:CC:00:11:22-2-16")).state, "19.3");
    assert_eq!(h.state(&h.find("binary_sensor", "AA:BB:CC:00:11:22-2-20")).state, "on");
    assert_eq!(h.state(&h.find("binary_sensor", "DE:AD:BE:EF:00:01-6-10")).state, "on");
    assert_eq!(h.attr(&h.find("light", "DE:AD:BE:EF:00:01-2-10"), "brightness"), json!(51));
}

#[test]
fn restart_reconnects_with_pair_verify_only() {
    let home = home();
    let mut h = paired(&home);
    let verifies = home.ecobee.0.lock().unwrap().verifies;
    h.restart().unwrap();
    assert_eq!(home.ecobee.0.lock().unwrap().verifies, verifies + 1);
    assert_eq!(home.ecobee.0.lock().unwrap().pairings.len(), 1, "no second pair-setup");
    assert_eq!(h.state(&h.find("climate", "AA:BB:CC:00:11:22-1-16")).state, "heat");
    // Nothing secret lives in plugin storage: just ids and the accessories' public keys.
    let pairings = String::from_utf8(h.host().storage["pairings"].clone()).unwrap();
    let seed = h.host().lan.keystore["controller"].key_pem.trim_start_matches("ED25519-SEED:").to_string();
    assert!(!pairings.contains(&seed));
    assert!(h.host().storage.values().all(|v| !String::from_utf8_lossy(v).contains(&seed)));
}

#[test]
fn dropped_session_goes_unavailable_then_recovers() {
    let home = home();
    let mut h = paired(&home);
    home.bridge.kick();
    h.advance(Duration::from_secs(1)).unwrap();
    let lamp = h.find("light", "DE:AD:BE:EF:00:01-2-10");
    assert_eq!(h.state(&lamp).state, "unavailable");
    assert_eq!(h.state(&h.find("climate", "AA:BB:CC:00:11:22-1-16")).state, "heat", "other accessory unaffected");
    h.advance(Duration::from_secs(31)).unwrap();
    assert_eq!(h.state(&lamp).state, "on", "{:?}", h.host().logs);
    assert_eq!(home.bridge.open_sessions(), 1);
}

#[test]
fn impostor_with_same_id_is_rejected() {
    let home = home();
    let mut h = paired(&home);
    let lamp = h.find("light", "DE:AD:BE:EF:00:01-2-10");
    // Replace the bridge with a different device claiming the same id (new keys).
    let fake = Accessory::bridge(BRIDGE_CODE);
    fake.0.lock().unwrap().pairings = home.bridge.0.lock().unwrap().pairings.clone();
    h.host_mut().lan.net = Box::new(
        FakeNet::new()
            .mdns(home.ecobee.mdns(ECOBEE_IP, ECOBEE_PORT))
            .mdns(fake.mdns(BRIDGE_IP, BRIDGE_PORT))
            .tcp(ECOBEE_IP, ECOBEE_PORT, home.ecobee.session())
            .tcp(BRIDGE_IP, BRIDGE_PORT, fake.session()),
    );
    h.restart().unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("signature did not verify")), "{:?}", h.host().logs);
    assert_eq!(fake.0.lock().unwrap().verifies, 0);
    assert!(!h.entity_ids().contains(&lamp) || h.state(&lamp).state == "unavailable");
    assert_eq!(h.state(&h.find("climate", "AA:BB:CC:00:11:22-1-16")).state, "heat");
}

#[test]
fn unpair_removes_pairing_on_the_accessory() {
    let home = home();
    let mut h = paired(&home);
    h.call("hap_controller.unpair", &[], json!({ "id": home.bridge.id() })).unwrap();
    assert!(home.bridge.0.lock().unwrap().pairings.is_empty());
    assert!(!h.entity_ids().iter().any(|e| e.starts_with("light.")));
    // The accessory is free to pair again.
    h.call("hap_controller.pair", &[], json!({ "id": home.bridge.id(), "setup_code": BRIDGE_CODE })).unwrap();
}

#[test]
fn only_the_advertised_port_is_reachable() {
    let home = home();
    let mut h = started(&home);
    let host = &mut h.host_mut().lan;
    assert!(host.check_lan_target("tcp", ECOBEE_IP, ECOBEE_PORT).is_ok());
    assert!(matches!(host.check_lan_target("tcp", ECOBEE_IP, 22), Err(HostError::Denied(_))));
    assert!(matches!(host.check_lan_target("tcp", ECOBEE_IP, BRIDGE_PORT), Err(HostError::Denied(_))));
    assert!(matches!(host.check_lan_target("tcp", "192.168.1.99", ECOBEE_PORT), Err(HostError::Denied(_))));
    assert!(matches!(host.check_lan_target("http", ECOBEE_IP, ECOBEE_PORT), Err(HostError::Denied(_))));
}
