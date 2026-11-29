use runewatt_harness::fakes::bthome::{SPEC_ENCRYPTED, SPEC_KEY, SPEC_MAC, ad, demo, packet, trigger_packet};
use runewatt_harness::*;
use std::time::Duration;

const THERMO: &str = "bthome-a4c1381a2b3c";
const DOOR: &str = "bthome-3c2ef5001122";
const SHELLY: &str = "bthome-5448e68f80a5";

fn started(air: &FakeBle, config: Value) -> Harness {
    let mut h = Harness::new("bthome").config(config).ble(air).build().unwrap();
    h.init().unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

#[test]
fn hears_bthome_sensors() {
    let air = demo();
    let h = started(&air, json!({}));
    let t = h.find("sensor", &format!("{THERMO}-temperature"));
    assert_eq!(t, "sensor.atc_2b3c_temperature");
    assert_eq!(h.state(&t).state, "21.5");
    assert_eq!(h.state(&t).unit.as_deref(), Some("°C"));
    assert_eq!(h.state(&t).device_class.as_deref(), Some("temperature"));
    assert_eq!(h.attr(&t, "rssi"), json!(-60));
    assert_eq!(h.state(&h.find("sensor", &format!("{THERMO}-humidity"))).state, "48");
    assert_eq!(h.state(&h.find("sensor", &format!("{THERMO}-battery"))).state, "87");
    let door = h.find("binary_sensor", &format!("{DOOR}-door"));
    assert_eq!(h.state(&door).state, "on");
    assert_eq!(h.state(&door).device_class.as_deref(), Some("door"));
    // Encrypted, and no key: nothing, and a word about the key.
    assert!(h.entity_ids().iter().all(|e| !h.state(e).unique_id.starts_with(SHELLY)));
    assert!(logged(&h, "add its bindkey"));
}

#[test]
fn opens_encrypted_readings_with_the_bindkey() {
    let air = demo();
    let mut h = started(&air, json!({ "keys": [format!("{SPEC_MAC} {SPEC_KEY}")] }));
    let t = h.find("sensor", &format!("{SHELLY}-temperature"));
    assert_eq!(h.state(&t).state, "25.06");
    assert_eq!(h.state(&h.find("sensor", &format!("{SHELLY}-humidity"))).state, "50.55");
    // A packet that was tampered with is dropped.
    let mut bad = SPEC_ENCRYPTED;
    bad[3] ^= 0x10;
    air.advertise(ad(SPEC_MAC, "Shelly BLU H&T", &bad));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&t).state, "25.06");
    assert!(logged(&h, "bindkey doesn't open"));
}

#[test]
fn follows_new_readings_buttons_and_silence() {
    let air = demo();
    let mut h = started(&air, json!({ "unavailable_minutes": 30 }));
    let t = h.find("sensor", &format!("{THERMO}-temperature"));
    // 22.0 °C with packet id 5; the same packet again (another copy heard) changes nothing.
    air.advertise(ad("A4:C1:38:1A:2B:3C", "ATC_2B3C", &packet(&[0x00, 5, 0x02, 0x98, 0x08])));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&t).state, "22");
    air.advertise(ad("A4:C1:38:1A:2B:3C", "ATC_2B3C", &packet(&[0x00, 5, 0x02, 0x00, 0x00])));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&t).state, "22");

    // A button press becomes an event.
    air.advertise(ad("38:39:8F:00:00:01", "SBBT-002C", &trigger_packet(&[0x00, 1, 0x3A, 0x02])));
    h.advance(Duration::from_secs(1)).unwrap();
    let (kind, data) = h.host().fired.last().unwrap().clone();
    assert_eq!(kind, "bthome_ble_event");
    assert_eq!(data["address"], "38:39:8F:00:00:01");
    assert_eq!(data["event_type"], "double_press");
    assert_eq!(data["event_class"], "button");

    // Half an hour of silence: the thermometer goes unavailable, the door sensor (it only
    // sends when opened or closed) doesn't.
    h.advance(Duration::from_secs(31 * 60)).unwrap();
    assert_eq!(h.state(&t).state, "unavailable");
    assert_eq!(h.state(&h.find("binary_sensor", &format!("{DOOR}-door"))).state, "on");
    // It's back with its next reading.
    air.advertise(ad("A4:C1:38:1A:2B:3C", "ATC_2B3C", &packet(&[0x00, 6, 0x02, 0x98, 0x08])));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&t).state, "22");
}

#[test]
fn bad_bindkeys_are_refused() {
    let air = FakeBle::new();
    let mut h =
        Harness::new("bthome").config(json!({ "keys": [format!("{SPEC_MAC} 1234")] })).ble(&air).build().unwrap();
    let e = h.init().unwrap_err();
    assert!(e.contains("32 hex digits"), "{e}");
}
