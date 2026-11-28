use runewatt_harness::fakes::caseta::{Bridge, LEAP_PORT, PAIR_PORT};
use runewatt_harness::*;
use std::time::Duration;

const HOST: &str = "192.168.1.60";

fn net(b: &Bridge) -> FakeNet {
    FakeNet::new().tcp_with(HOST, PAIR_PORT, b.pairing()).tcp_with(HOST, LEAP_PORT, b.leap())
}

fn paired(b: &Bridge) -> Harness {
    let mut h = Harness::new("lutron").config(json!({ "host": HOST })).net(net(b)).build().unwrap();
    h.init().unwrap();
    let r = h.call("lutron.pair", &[], json!({})).unwrap().unwrap();
    assert!(r["status"].as_str().unwrap().contains("press the small black button"));
    h.advance(Duration::from_secs(3)).unwrap();
    assert!(h.entity_ids().is_empty(), "nothing until the button is pressed");
    b.press_button();
    h.advance(Duration::from_secs(3)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    h
}

#[test]
fn pairing_with_button_press_and_host_held_key() {
    let b = Bridge::new();
    let h = paired(&b);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("paired with the Smart Bridge")));
    // Our key lives in the host keystore with the bridge-issued certificate; the shared LAP credential is gone.
    let leap = h.host().lan.keystore.get("leap").expect("leap key");
    assert!(leap.cert_pem.is_some());
    assert!(!h.host().lan.keystore.contains_key("lap"));
    assert_eq!(b.0.lock().unwrap().issued.len(), 1);
    assert!(h.host().storage.contains_key("bridge_ca"));
    assert!(h.imports().iter().any(|i| i.starts_with("runewatt:lan/keystore")));
}

#[test]
fn devices_become_entities() {
    let b = Bridge::new();
    let h = paired(&b);
    let dim = h.find("light", "2002");
    assert_eq!(dim, "light.kitchen_main_lights");
    assert_eq!(h.state(&dim).state, "on");
    assert_eq!(h.attr(&dim, "brightness"), json!(102));
    assert_eq!(h.state(&h.find("switch", "3003")).state, "off");
    assert_eq!(h.state(&h.find("fan", "4004")).state, "off");
    let shade = h.find("cover", "5005");
    assert_eq!(h.state(&shade).state, "open");
    assert_eq!(h.attr(&shade, "current_position"), json!(100));
    let occ = h.find("binary_sensor", "occupancy-7");
    assert_eq!(occ, "binary_sensor.kitchen_occupancy");
    assert_eq!(h.state(&occ).state, "off");
}

#[test]
fn commands_fade_fan_and_shade() {
    let b = Bridge::new();
    let mut h = paired(&b);
    let dim = h.find("light", "2002");
    h.call("light.turn_on", &[&dim], json!({ "brightness": 255, "transition": 4 })).unwrap();
    let cmd = b.0.lock().unwrap().commands.last().unwrap()["command"].clone();
    assert_eq!(cmd["CommandType"], "GoToDimmedLevel");
    assert_eq!(cmd["DimmedLevelParameters"]["FadeTime"], "00:00:04");
    assert_eq!(b.level("1"), 100);
    // The bridge pushes the change; the next drain picks it up.
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&dim, "brightness"), json!(255));

    let fan = h.find("fan", "4004");
    h.call("fan.set_percentage", &[&fan], json!({ "percentage": 70 })).unwrap();
    assert_eq!(b.fan("3").as_deref(), Some("MediumHigh"));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&fan, "percentage"), json!(75));

    let shade = h.find("cover", "5005");
    h.call("cover.set_cover_position", &[&shade], json!({ "position": 30 })).unwrap();
    h.call("cover.stop_cover", &[&shade], json!({})).unwrap();
    assert_eq!(b.0.lock().unwrap().commands.last().unwrap()["command"]["CommandType"], "Stop");
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&shade, "current_position"), json!(30));
}

#[test]
fn wall_changes_picos_and_occupancy_are_pushed() {
    let b = Bridge::new();
    let mut h = paired(&b);
    b.set_level_locally("2", 100);
    b.press_pico("103");
    b.set_occupancy("7", "Occupied");
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("switch", "3003")).state, "on");
    assert_eq!(h.state("binary_sensor.kitchen_occupancy").state, "on");
    let presses: Vec<&Value> =
        h.host().fired.iter().filter(|(t, _)| t == "lutron_button_event").map(|(_, d)| d).collect();
    assert_eq!(presses.len(), 2);
    assert_eq!(presses[0]["button_number"], json!(4));
    assert_eq!(presses[0]["action"], json!("press"));
    assert_eq!(presses[1]["action"], json!("release"));
    assert_eq!(presses[0]["device_name"], json!("Kitchen Pico"));
}

#[test]
fn reconnects_after_bridge_drops_and_survives_restart() {
    let b = Bridge::new();
    let mut h = paired(&b);
    b.drop_sessions();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state("light.kitchen_main_lights").state, "unavailable");
    h.advance(Duration::from_secs(31)).unwrap();
    assert_eq!(h.state("light.kitchen_main_lights").state, "on");
    assert_eq!(b.0.lock().unwrap().leap_connections, 2);

    // Restart: keystore + CA persist, no re-pairing.
    h.restart().unwrap();
    assert_eq!(b.0.lock().unwrap().issued.len(), 1);
    assert_eq!(h.state("light.kitchen_main_lights").state, "on");
}

#[test]
fn bridge_rejects_strangers_and_pairing_times_out() {
    // A certificate the bridge never issued can't open LEAP.
    let b = Bridge::new();
    let mut h = Harness::new("lutron").config(json!({ "host": HOST })).net(net(&b)).build().unwrap();
    h.init().unwrap();
    h.call("lutron.pair", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(181)).unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("pairing timed out")));
    assert_eq!(b.0.lock().unwrap().issued.len(), 0);

    let other = Bridge::new();
    let paired_elsewhere = paired(&other);
    let mut h2 = Harness::new("lutron").config(json!({ "host": HOST })).net(net(&b)).build().unwrap();
    // Copy the key/cert issued by a different bridge into this host's keystore.
    h2.host_mut().lan.keystore = paired_elsewhere.host().lan.keystore.clone();
    h2.host_mut().storage.insert("bridge_ca".into(), other.0.lock().unwrap().ca_pem.clone().into_bytes());
    assert!(h2.init().unwrap_err().contains("handshake rejected"));
    assert_eq!(b.0.lock().unwrap().rejected_connections, 1);
}
