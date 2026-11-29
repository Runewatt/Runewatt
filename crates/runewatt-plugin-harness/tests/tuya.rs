use runewatt_harness::fakes::tuya::Device;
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
