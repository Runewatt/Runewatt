use runewatt_harness::fakes::ble_sensors::*;
use runewatt_harness::*;
use std::time::Duration;

const THERMO: &str = "A4:C1:38:1A:2B:3C";
const THERMO_ID: &str = "ble-a4c1381a2b3c";
const PLANT_ID: &str = "ble-c47c8d6a1122";
const DOOR_ID: &str = "ble-e4aaec003344";
const GOVEE_ID: &str = "ble-a4c138778899";
const SEALED_ID: &str = "ble-a4c1385d6e7f";

fn started(air: &FakeBle, config: Value) -> Harness {
    let mut h = Harness::new("ble-sensors").config(config).ble(air).build().unwrap();
    h.init().unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

/// The `encrypted_devices` setting with one device.
fn encrypted(address: &str, bindkey: &str) -> Value {
    json!({ "encrypted_devices": [{ "address": address, "bindkey": bindkey }] })
}

#[test]
fn hears_xiaomi_and_govee_sensors() {
    let air = demo();
    let h = started(&air, json!({}));
    let t = h.find("sensor", &format!("{THERMO_ID}-temperature"));
    assert_eq!(t, "sensor.xiaomi_thermometer_2b3c_temperature");
    assert_eq!(h.state(&t).state, "23.4");
    assert_eq!(h.state(&t).unit.as_deref(), Some("°C"));
    assert_eq!(h.state(&t).device_class.as_deref(), Some("temperature"));
    assert_eq!(h.attr(&t, "rssi"), json!(-70));
    assert_eq!(h.state(&h.find("sensor", &format!("{THERMO_ID}-humidity"))).state, "56.7");
    assert_eq!(h.state(&h.find("sensor", &format!("{THERMO_ID}-battery"))).state, "87");

    let plant = |k: &str| h.state(&h.find("sensor", &format!("{PLANT_ID}-{k}"))).state.clone();
    assert_eq!(plant("moisture"), "41");
    assert_eq!(plant("conductivity"), "350");
    assert_eq!(plant("illuminance"), "10000");
    assert_eq!(h.find("sensor", &format!("{PLANT_ID}-moisture")), "sensor.flower_care_1122_moisture");

    let door = h.find("binary_sensor", &format!("{DOOR_ID}-opening"));
    assert_eq!(h.state(&door).state, "on");
    assert_eq!(h.state(&door).device_class.as_deref(), Some("opening"));

    let g = h.find("sensor", &format!("{GOVEE_ID}-temperature"));
    assert_eq!(g, "sensor.govee_h5075_8899_temperature");
    assert_eq!(h.state(&g).state, "21.4");
    assert_eq!(h.state(&h.find("sensor", &format!("{GOVEE_ID}-humidity"))).state, "45.5");
    assert_eq!(h.state(&h.find("sensor", &format!("{GOVEE_ID}-battery"))).state, "76");
}

#[test]
fn hears_other_govee_models() {
    let air = FakeBle::new();
    air.advertise(h5179("A4:C1:38:00:00:01", -512, 6123, 100));
    air.advertise(h5101("A4:C1:38:00:00:02", "GVH5101_0002", -53, 456, 0x80 | 64));
    // Company 0x0001 without a Govee name isn't one of them (and isn't let through).
    air.advertise(h5101("A4:C1:38:00:00:03", "Speaker", 200, 500, 50));
    let h = started(&air, json!({}));
    assert_eq!(h.state(&h.find("sensor", "ble-a4c138000001-temperature")).state, "-5.12");
    assert_eq!(h.state(&h.find("sensor", "ble-a4c138000001-humidity")).state, "61.23");
    assert_eq!(h.state(&h.find("sensor", "ble-a4c138000002-temperature")).state, "-5.3");
    assert_eq!(h.state(&h.find("sensor", "ble-a4c138000002-battery")).state, "64");
    assert!(!h.entity_ids().iter().any(|e| h.state(e).unique_id.starts_with("ble-a4c138000003")));
}

#[test]
fn opens_encrypted_xiaomi_readings_with_the_bindkey() {
    let air = FakeBle::new();
    air.advertise(mi_ad(ENCRYPTED_MAC, "LYWSD03MMC", &ENCRYPTED));
    let h = started(&air, json!({}));
    assert!(h.entity_ids().is_empty());
    assert!(logged(&h, "add its bindkey"), "{:?}", h.host().logs);

    let h = started(&air, encrypted(ENCRYPTED_MAC, "00112233445566778899aabbccddeeff"));
    assert!(h.entity_ids().is_empty());
    assert!(logged(&h, "bindkey doesn't open"), "{:?}", h.host().logs);

    let h = started(
        &air,
        json!({ "encrypted_devices": [
            { "address": ENCRYPTED_MAC.to_lowercase().replace(':', "-"), "bindkey": KEY, "name": "Bedroom" },
        ] }),
    );
    let t = h.find("sensor", &format!("{SEALED_ID}-temperature"));
    assert_eq!(t, "sensor.xiaomi_thermometer_6e7f_temperature");
    assert_eq!(h.state(&t).state, "21.5");
    assert_eq!(h.state(&h.find("sensor", &format!("{SEALED_ID}-humidity"))).state, "48");
    assert_eq!(h.state(&h.find("sensor", &format!("{SEALED_ID}-battery"))).state, "91");

    // A short key or a bad address doesn't get past the settings.
    for config in [encrypted(ENCRYPTED_MAC, "1234"), encrypted("A4:C1:38", KEY)] {
        let bad = Harness::new("ble-sensors").config(config.clone()).ble(&air).build();
        assert!(bad.err().expect("refused").to_string().contains("config rejected"), "{config}");
    }
}

/// Settings saved by versions before the list: bindkeys as text, a line per device. They
/// still work, alongside the list, which wins for an address in both.
#[test]
fn older_bindkey_lines_still_work() {
    let air = FakeBle::new();
    air.advertise(mi_ad(ENCRYPTED_MAC, "LYWSD03MMC", &ENCRYPTED));
    air.advertise(mi_ad(DIMMER_MAC, "yee-rc", DIMMER_PRESSED));
    let h = started(&air, json!({ "keys": [format!("{ENCRYPTED_MAC} {KEY}\n{DIMMER_MAC}={LEGACY_KEY}")] }));
    assert_eq!(h.state(&h.find("sensor", &format!("{SEALED_ID}-temperature"))).state, "21.5");
    assert!(h.host().fired.iter().any(|(t, _)| t == "ble_sensors_button"), "{:?}", h.host().fired);

    // The list's key is the one used for an address in both.
    const WRONG: &str = "00112233445566778899aabbccddeeff";
    let mut both = encrypted(ENCRYPTED_MAC, KEY);
    both["keys"] = json!([format!("{ENCRYPTED_MAC} {WRONG}")]);
    let h = started(&air, both);
    assert_eq!(h.state(&h.find("sensor", &format!("{SEALED_ID}-temperature"))).state, "21.5");
    let mut both = encrypted(ENCRYPTED_MAC, WRONG);
    both["keys"] = json!([format!("{ENCRYPTED_MAC} {KEY}")]);
    let h = started(&air, both);
    assert!(h.entity_ids().is_empty());
    assert!(logged(&h, "bindkey doesn't open"), "{:?}", h.host().logs);

    let mut bad =
        Harness::new("ble-sensors").config(json!({ "keys": ["A4:C1:38:5D:6E:7F 1234"] })).ble(&air).build().unwrap();
    assert!(bad.init().unwrap_err().contains("32 hex digits (24 for older devices)"));
}

/// Yeelight remotes and dimmers, with the older encryption: presses and turns as events.
#[test]
fn remote_buttons_as_events() {
    let air = FakeBle::new();
    air.advertise(mi_ad(DIMMER_MAC, "yee-rc", DIMMER_PRESSED));
    let h = started(&air, json!({}));
    assert!(logged(&h, "add its bindkey"), "{:?}", h.host().logs);

    let mut h = started(&air, encrypted(DIMMER_MAC, LEGACY_KEY));
    let fired = |h: &Harness| -> Vec<Value> {
        h.host().fired.iter().filter(|(t, _)| t == "ble_sensors_button").map(|(_, v)| v.clone()).collect()
    };
    assert_eq!(
        fired(&h),
        vec![
            json!({ "address": DIMMER_MAC, "name": "Yeelight dimmer 988B", "button": "dimmer", "event": "press", "presses": 1 })
        ]
    );
    assert!(h.entity_ids().is_empty(), "{:?}", h.entity_ids());
    air.advertise(mi_ad(DIMMER_MAC, "yee-rc", DIMMER_TURNED));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(fired(&h)[1]["event"], "rotate_left");
    assert_eq!(fired(&h)[1]["steps"], 1);
    // The same packet heard again is the same turn.
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(fired(&h).len(), 2);
}

#[test]
fn follows_new_readings_and_silence() {
    let air = demo();
    let mut h = started(&air, json!({ "unavailable_minutes": 30 }));
    let t = h.find("sensor", &format!("{THERMO_ID}-temperature"));

    // A new packet id is a new reading; the same id again is another copy and changes nothing.
    air.advertise(mi_ad(THERMO, "MJ_HT_V1", &mibeacon(THERMO, 0x01AA, 2, &object(0x1004, &[0xDC, 0x00]))));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&t).state, "22");
    air.advertise(mi_ad(THERMO, "MJ_HT_V1", &mibeacon(THERMO, 0x01AA, 2, &object(0x1004, &[0x00, 0x00]))));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&t).state, "22");

    // The door closes.
    let door_addr = "E4:AA:EC:00:33:44";
    air.advertise(mi_ad(door_addr, "", &mibeacon(door_addr, 0x098B, 2, &object(0x1019, &[1]))));
    h.advance(Duration::from_secs(1)).unwrap();
    let door = h.find("binary_sensor", &format!("{DOOR_ID}-opening"));
    assert_eq!(h.state(&door).state, "off");

    // Half an hour of silence: the thermometers go unavailable; the door sensor (it only
    // sends when opened or closed) doesn't.
    h.advance(Duration::from_secs(31 * 60)).unwrap();
    assert_eq!(h.state(&t).state, "unavailable");
    assert_eq!(h.state(&h.find("sensor", &format!("{GOVEE_ID}-temperature"))).state, "unavailable");
    assert_eq!(h.state(&door).state, "off");
    air.advertise(h5075("A4:C1:38:77:88:99", 215, 455, 76));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("sensor", &format!("{GOVEE_ID}-temperature"))).state, "21.5");
}

#[test]
fn hears_qingping_and_inkbird_sensors() {
    let air = demo();
    air.advertise(ith("49:42:08:00:33:44", "ITH-13-B", -35, 612, 90));
    // A door sensor in Qingping's format; a Qingping device it doesn't know is skipped.
    air.advertise(qingping("58:2D:34:00:00:01", 0x04, &[0x04, 0x01, 0x00, 0x02, 0x01, 100]));
    air.advertise(qingping("58:2D:34:00:00:02", 0x77, &[0x02, 0x01, 50]));
    let h = started(&air, json!({}));

    let co2 = h.find("sensor", "ble-582d34102030-co2");
    assert_eq!(co2, "sensor.qingping_co2_monitor_2030_co2");
    assert_eq!(h.state(&co2).state, "800");
    assert_eq!(h.state(&co2).unit.as_deref(), Some("ppm"));
    assert_eq!(h.state(&co2).device_class.as_deref(), Some("carbon_dioxide"));
    assert_eq!(h.state(&h.find("sensor", "ble-582d34102030-temperature")).state, "21.5");
    assert_eq!(h.state(&h.find("sensor", "ble-582d34102030-pm25")).state, "12");
    assert_eq!(h.state(&h.find("sensor", "ble-582d34102030-battery")).state, "95");
    let door = h.find("binary_sensor", "ble-582d34000001-opening");
    assert_eq!(h.state(&door).state, "on");
    assert!(!h.entity_ids().iter().any(|e| h.state(e).unique_id.starts_with("ble-582d34000002")));

    let t = h.find("sensor", "ble-494206001122-temperature");
    assert_eq!(t, "sensor.inkbird_ibs_th_1122_temperature");
    assert_eq!(h.state(&t).state, "22.54");
    assert_eq!(h.state(&h.find("sensor", "ble-494206001122-humidity")).state, "47.1");
    assert_eq!(h.state(&h.find("sensor", "ble-494206001122-battery")).state, "77");
    assert_eq!(h.state(&h.find("sensor", "ble-494208003344-temperature")).state, "-3.5");
    assert_eq!(h.state(&h.find("sensor", "ble-494208003344-humidity")).state, "61.2");
}

#[test]
fn hears_thermobeacon_sensorpush_and_bbq_probes() {
    let air = FakeBle::new();
    air.advertise(thermobeacon("10:00:00:00:1A:2B", 384, 694, 2550));
    air.advertise(sensorpush_htw("C0:00:00:00:0C:A1", 21.5, 40.0));
    air.advertise(ibbq("DD:00:00:00:12:34", &[Some(260), None, Some(-52), Some(1000)]));
    let mut h = started(&air, json!({}));

    let t = h.find("sensor", "ble-100000001a2b-temperature");
    assert_eq!(t, "sensor.thermobeacon_1a2b_temperature");
    assert_eq!(h.state(&t).state, "24");
    assert_eq!(h.state(&h.find("sensor", "ble-100000001a2b-humidity")).state, "43.38");
    assert_eq!(h.state(&h.find("sensor", "ble-100000001a2b-battery")).state, "50");

    let sp = h.find("sensor", "ble-c00000000ca1-temperature");
    assert_eq!(h.state(&sp).state, "21.5");
    assert_eq!(h.state(&sp).unit.as_deref(), Some("°C"));
    assert_eq!(h.state(&h.find("sensor", "ble-c00000000ca1-humidity")).state, "40");

    // A probe each, named after it; the one not plugged in has none.
    let p1 = h.find("sensor", "ble-dd0000001234-probe_1");
    assert_eq!(p1, "sensor.inkbird_ibbq_4_1234_probe_1");
    assert_eq!(h.state(&p1).state, "26");
    assert_eq!(h.state(&p1).device_class.as_deref(), Some("temperature"));
    assert_eq!(h.state(&h.find("sensor", "ble-dd0000001234-probe_3")).state, "-5.2");
    assert_eq!(h.state(&h.find("sensor", "ble-dd0000001234-probe_4")).state, "100");
    assert!(!h.entity_ids().iter().any(|e| h.state(e).unique_id.ends_with("probe_2")));

    // Probe 1 unplugged: unavailable, not stuck at its last temperature. Back in: read again.
    air.advertise(ibbq("DD:00:00:00:12:34", &[None, None, Some(-50), Some(1000)]));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&p1).state, "unavailable");
    assert_eq!(h.state(&h.find("sensor", "ble-dd0000001234-probe_3")).state, "-5");
    air.advertise(ibbq("DD:00:00:00:12:34", &[Some(300), None, Some(-50), Some(1000)]));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&p1).state, "30");
}
