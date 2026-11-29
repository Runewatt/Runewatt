use runewatt_harness::fakes::tuya::{Cloud, CloudDevice, Device};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.40";
const ID: &str = "bf1234567890abcdef";
const KEY: &str = "0123456789abcdef";

fn lamp(ver: &str) -> Device {
    Device::new(IP, ID, KEY, ver, json!({ "1": true, "9": 0, "21": "white" }))
}

fn config(line: &str) -> Value {
    json!({ "hosts": [IP], "devices": [line] })
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("tuya").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

/// Switches and sensors from the DPs, pushes from the device, changes from Runewatt.
fn follows_and_controls(ver: &str, line: &str) {
    let d = lamp(ver);
    let mut h = started(d.register(FakeNet::new()), config(line));
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    assert_eq!(sw, "switch.desk_lamp", "{ver}");
    assert_eq!(h.state(&sw).state, "on");
    let timer = h.find("sensor", &format!("tuya-{ID}-9"));
    assert_eq!(h.state(&timer).state, "0");
    let mode = h.find("sensor", &format!("tuya-{ID}-21"));
    assert_eq!(h.state(&mode).state, "white");

    // Changes on the device arrive by themselves.
    d.set_dp("1", json!(false));
    d.set_dp("21", json!("scene"));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&sw).state, "off", "{ver}");
    assert_eq!(h.state(&mode).state, "scene");

    h.call("switch.turn_on", &[&sw], json!({})).unwrap();
    assert_eq!(d.state().dps["1"], json!(true));
    assert_eq!(h.state(&sw).state, "on");
    h.call("switch.toggle", &[&sw], json!({})).unwrap();
    assert_eq!(d.state().dps["1"], json!(false));
    h.call("tuya_local.set_dp", &[&timer], json!({ "dp": 9, "value": 600 })).unwrap();
    assert_eq!(d.state().dps["9"], json!(600));
    assert_eq!(h.state(&timer).state, "600");
    // A DP no entity has yet appears once the device reports it.
    h.call("tuya_local.set_dp", &[&sw], json!({ "dp": "101", "value": true })).unwrap();
    assert_eq!(h.state(&h.find("switch", &format!("tuya-{ID}-101"))).state, "on");
    assert_eq!(d.state().controls.len(), 4);

    // Heartbeats and polls keep the one connection going.
    h.advance(Duration::from_secs(65)).unwrap();
    assert_eq!(h.state(&sw).state, "off");
    // Working the version out takes one connection per version tried.
    let tried =
        if line.contains("| 3.") { 1 } else { 1 + ["3.3", "3.4", "3.5"].iter().position(|v| *v == ver).unwrap() };
    assert_eq!(d.state().connections, tried as u32);
    assert!(d.state().commands.contains(&9), "{:?}", d.state().commands);
}

#[test]
fn speaks_3_3() {
    follows_and_controls("3.3", &format!("{IP} | {ID} | {KEY} | Desk lamp"));
}

#[test]
fn works_out_3_4_and_remembers_it() {
    let d = lamp("3.4");
    follows_and_controls("3.4", &format!("{IP} | {ID} | {KEY} | Desk lamp"));

    // Learned once, then used straight away after a restart.
    let mut h = started(d.register(FakeNet::new()), config(&format!("{IP} | {ID} | {KEY} | Desk lamp")));
    assert_eq!(d.state().connections, 2);
    h.restart().unwrap();
    assert_eq!(h.state("switch.desk_lamp").state, "on");
    assert_eq!(d.state().connections, 3);
}

#[test]
fn speaks_3_5_with_the_version_and_names_given() {
    follows_and_controls("3.5", &format!("{IP} | {ID} | {KEY} | Desk lamp | 3.5"));
    let d = lamp("3.5");
    let h = started(d.register(FakeNet::new()), config(&format!("{IP} | {ID} | {KEY} | Desk lamp | 3.5, 9=Timer")));
    assert_eq!(d.state().connections, 1);
    let timer = h.find("sensor", &format!("tuya-{ID}-9"));
    assert_eq!(timer, "sensor.desk_lamp_timer");
}

#[test]
fn wrong_key_and_outages() {
    // Another key: no version reads, and it says what to check.
    let d = lamp("3.4");
    let h = started(d.register(FakeNet::new()), config(&format!("{IP} | {ID} | fedcba9876543210 | Desk lamp")));
    assert!(h.entity_ids().is_empty());
    assert!(logged(&h, "check its local key"), "{:?}", h.host().logs);

    // Off the network: unavailable, then back by itself.
    let d = lamp("3.3");
    let mut h = started(d.register(FakeNet::new()), config(&format!("{IP} | {ID} | {KEY} | Desk lamp")));
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    d.set(|s| s.offline = true);
    h.advance(Duration::from_secs(11)).unwrap();
    assert_eq!(h.state(&sw).state, "unavailable");
    assert!(h.call("switch.turn_off", &[&sw], json!({})).unwrap_err().contains("isn't connected"));

    // Its entities stay across a restart while it's away.
    h.restart().unwrap();
    assert_eq!(h.state(&sw).state, "unavailable");
    d.set(|s| s.offline = false);
    h.advance(Duration::from_secs(16)).unwrap();
    assert_eq!(h.state(&sw).state, "on");
    assert!(logged(&h, "Desk lamp connected"), "{:?}", h.host().logs);
}

#[test]
fn settings_mistakes() {
    let bad = |config: Value| {
        let mut h = Harness::new("tuya").config(config).net(FakeNet::new()).build().unwrap();
        h.init().unwrap_err()
    };
    assert!(bad(json!({})).contains("no devices"));
    assert!(
        bad(json!({ "hosts": [], "devices": [format!("{IP} | {ID} | {KEY}")] }))
            .contains("isn't in the device addresses")
    );
    assert!(bad(config(&format!("{IP} | {ID} | short"))).contains("16 characters"));
}

fn model() -> Value {
    json!({ "modelId": "m1", "services": [{ "properties": [
        { "abilityId": 1, "code": "switch_led", "accessMode": "rw", "typeSpec": { "type": "bool" } },
        { "abilityId": 2, "code": "work_mode", "accessMode": "rw", "typeSpec": { "type": "enum", "range": ["white", "scene", "music"] } },
        { "abilityId": 3, "code": "bright_value", "accessMode": "rw", "typeSpec": { "type": "value", "min": 10, "max": 1000, "step": 1, "scale": 0, "unit": "" } },
        { "abilityId": 6, "code": "cur_voltage", "accessMode": "ro", "typeSpec": { "type": "value", "min": 0, "max": 5000, "step": 1, "scale": 1, "unit": "V" } },
        { "abilityId": 8, "code": "fault_alarm", "accessMode": "ro", "typeSpec": { "type": "bool" } },
        { "abilityId": 30, "code": "cycle_time", "accessMode": "rw", "typeSpec": { "type": "raw" } }
    ]}]})
}

fn cloud(secret: &str) -> Cloud {
    Cloud::new("acc1", secret).with(CloudDevice {
        id: ID.into(),
        name: "Desk lamp".into(),
        key: KEY.into(),
        category: "dj".into(),
        product: "Smart bulb".into(),
        model: model(),
    })
}

fn bulb(ver: &str) -> Device {
    Device::new(IP, ID, KEY, ver, json!({ "1": true, "2": "white", "3": 500, "6": 2301, "8": false, "30": "AAEC" }))
}

fn cloud_config() -> Value {
    json!({ "hosts": [IP], "devices": [format!("{IP} | {ID}")], "access_id": "acc1", "access_secret": "sec1" })
}

#[test]
fn keys_and_meanings_from_the_cloud() {
    let (d, c) = (bulb("3.4"), cloud("sec1"));
    let mut h = started(c.register(d.register(FakeNet::new())), cloud_config());
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    assert_eq!(sw, "switch.desk_lamp");
    assert_eq!(h.state(&sw).state, "on");
    let bright = h.find("number", &format!("tuya-{ID}-3"));
    assert_eq!(bright, "number.desk_lamp_bright_value");
    assert_eq!(h.state(&bright).state, "500");
    assert_eq!(h.attr(&bright, "min"), json!(10.0));
    assert_eq!(h.attr(&bright, "max"), json!(1000.0));
    let volts = h.find("sensor", &format!("tuya-{ID}-6"));
    assert_eq!(h.state(&volts).state, "230.1");
    assert_eq!(h.attr(&volts, "unit_of_measurement"), json!("V"));
    assert_eq!(h.attr(&volts, "device_class"), json!("voltage"));
    let mode = h.find("select", &format!("tuya-{ID}-2"));
    assert_eq!(h.state(&mode).state, "white");
    assert_eq!(h.attr(&mode, "options"), json!(["white", "scene", "music"]));
    let fault = h.find("binary_sensor", &format!("tuya-{ID}-8"));
    assert_eq!(h.state(&fault).state, "off");
    assert!(!h.entity_ids().iter().any(|e| e.contains("cycle")), "{:?}", h.entity_ids());

    h.call("number.set_value", &[&bright], json!({ "value": 250 })).unwrap();
    assert_eq!(d.state().dps["3"], json!(250));
    assert_eq!(h.state(&bright).state, "250");
    h.call("select.select_option", &[&mode], json!({ "option": "Scene" })).unwrap();
    assert_eq!(d.state().dps["2"], json!("scene"));
    let err = h.call("select.select_option", &[&mode], json!({ "option": "disco" })).unwrap_err();
    assert!(err.contains("isn't one of"), "{err}");
    d.set_dp("6", json!(2299));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&volts).state, "229.9");

    // The account's devices, for writing the lines; no keys in the answer.
    let r = h.call("tuya_local.cloud_devices", &[], json!({})).unwrap().unwrap();
    assert_eq!(r["devices"][0]["id"], ID);
    assert_eq!(r["devices"][0]["name"], "Desk lamp");
    assert!(r["devices"][0].get("local_key").is_none());

    // What the cloud said is kept: a restart doesn't ask again.
    let asked = c.state().requests.len();
    h.restart().unwrap();
    assert_eq!(h.state(&bright).state, "250");
    assert_eq!(c.state().requests.len(), asked);
}

#[test]
fn a_device_paired_again_gets_its_new_key() {
    let (d, c) = (bulb("3.3"), cloud("sec1"));
    let mut h = started(c.register(d.register(FakeNet::new())), cloud_config());
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    assert_eq!(h.state(&sw).state, "on");

    // Paired again in the app: a new key on the device and in the cloud.
    d.set(|s| s.offline = true);
    h.advance(Duration::from_secs(11)).unwrap();
    assert_eq!(h.state(&sw).state, "unavailable");
    d.set(|s| {
        s.key = *b"fedcba9876543210";
        s.offline = false;
    });
    c.set(|s| s.devices[0].key = "fedcba9876543210".into());
    h.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(h.state(&sw).state, "on");
    assert!(logged(&h, "has a new local key"), "{:?}", h.host().logs);

    // The wrong secret: the cloud refuses, and it says so.
    let d = bulb("3.3");
    let c = cloud("another-secret");
    let h = started(c.register(d.register(FakeNet::new())), cloud_config());
    assert!(logged(&h, "sign invalid"), "{:?}", h.host().logs);
    assert!(logged(&h, "no local key"), "{:?}", h.host().logs);
    assert!(h.entity_ids().is_empty());
}
