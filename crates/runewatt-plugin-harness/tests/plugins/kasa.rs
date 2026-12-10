use runewatt_harness::fakes::kasa::{Bulb, DISCOVERY_PORT, IOT_PORT, Plug};
use runewatt_harness::*;
use std::time::Duration;

const PLUG: &str = "192.168.1.60";
const BULB: &str = "192.168.1.61";
const PLUG_KEY: &str = "50c7bf0a1b2c";
const BULB_KEY: &str = "3c52a1d4e5f6";

fn home(account: Option<(&str, &str)>) -> (Plug, Bulb, FakeNet) {
    let plug = Plug::new("Kettle", "50:C7:BF:0A:1B:2C");
    let bulb = Bulb::new("Reading lamp", "3C-52-A1-D4-E5-F6", account);
    let net = FakeNet::new()
        .udp(PLUG, IOT_PORT, plug.udp())
        .tcp(PLUG, IOT_PORT, plug.factory())
        .udp(BULB, DISCOVERY_PORT, bulb.udp())
        .http(BULB, bulb.clone());
    (plug, bulb, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("kasa").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

const ACCOUNT: (&str, &str) = ("me@example.com", "hunter22");

fn signed_in() -> Value {
    json!({ "email": ACCOUNT.0, "password": ACCOUNT.1 })
}

#[test]
fn finds_an_old_plug_and_a_tapo_bulb_and_reads_them() {
    let (_plug, bulb, net) = home(Some(ACCOUNT));
    let udp = net.udp_handle();
    let h = started(net, signed_in());
    assert!(udp.sent().iter().any(|(ip, port, _)| ip.to_string() == "255.255.255.255" && *port == IOT_PORT));
    assert!(udp.sent().iter().any(|(ip, port, _)| ip.to_string() == "255.255.255.255" && *port == DISCOVERY_PORT));

    let kettle = h.find("switch", PLUG_KEY);
    assert_eq!(h.state(&kettle).state, "on");
    let power = h.find("sensor", &format!("{PLUG_KEY}_power"));
    assert_eq!(h.state(&power).state, "61.2");
    assert_eq!(h.state(&h.find("sensor", &format!("{PLUG_KEY}_energy"))).state, "12.345");
    assert_eq!(h.state(&h.find("sensor", &format!("{PLUG_KEY}_voltage"))).state, "120.1");

    let lamp = h.find("light", BULB_KEY);
    assert_eq!(h.state(&lamp).state, "on");
    assert_eq!(h.attr(&lamp, "supported_color_modes"), json!(["color_temp", "hs"]));
    assert_eq!(h.attr(&lamp, "color_temp_kelvin"), json!(2700));
    assert_eq!(h.attr(&lamp, "brightness"), json!(153));
    assert_eq!(bulb.state().handshakes, 1, "one session for every request");
}

#[test]
fn switches_and_colors_over_both_protocols() {
    let (plug, bulb, net) = home(Some(ACCOUNT));
    let mut h = started(net, signed_in());
    let (kettle, lamp) = (h.find("switch", PLUG_KEY), h.find("light", BULB_KEY));
    let power = h.find("sensor", &format!("{PLUG_KEY}_power"));

    h.call("switch.turn_off", &[&kettle], json!({})).unwrap();
    assert!(!plug.state().on);
    assert_eq!(h.state(&kettle).state, "off");
    assert_eq!(h.state(&power).state, "0.0");

    h.call("light.turn_on", &[&lamp], json!({ "hs_color": [240, 80], "brightness_pct": 20 })).unwrap();
    let s = bulb.state();
    assert_eq!((s.hue, s.saturation, s.brightness, s.color_temp), (240, 80, 20, 0));
    assert_eq!(h.attr(&lamp, "color_mode"), json!("hs"));
    assert_eq!(h.attr(&lamp, "hs_color"), json!([240, 80]));

    h.call("light.turn_off", &[&lamp], json!({})).unwrap();
    assert!(!bulb.state().on);
    assert_eq!(h.state(&lamp).state, "off");

    let err = h.call("switch.turn_on", &[&kettle], json!({ "brightness_pct": 50 })).unwrap_err();
    assert!(err.contains("doesn't dim"), "{err}");
}

#[test]
fn a_bulb_set_up_with_an_account_says_it_needs_one() {
    let (_plug, bulb, net) = home(Some(ACCOUNT));
    let mut h = started(net, json!({}));
    h.find("switch", PLUG_KEY);
    assert!(h.entity_ids().iter().all(|e| !e.starts_with("light.")), "the bulb can't be added yet");
    assert_eq!(bulb.state().handshakes, 0);

    let r = h.call("kasa.discover", &[], json!({})).unwrap().unwrap();
    assert_eq!(r["needs_account"], json!(true));
    assert_eq!(r["not_added"][0]["address"], json!(BULB));
    assert!(r["not_added"][0]["problem"].as_str().unwrap().contains("TP-Link account"));
}

#[test]
fn a_bulb_set_up_without_an_account_needs_none() {
    let (_plug, bulb, net) = home(None);
    let h = started(net, json!({}));
    h.find("light", BULB_KEY);
    assert_eq!(bulb.state().handshakes, 1);
}

#[test]
fn signs_in_again_when_the_session_expires_and_marks_silent_devices() {
    let (plug, bulb, net) = home(Some(ACCOUNT));
    let mut h = started(net, signed_in());
    let (kettle, lamp) = (h.find("switch", PLUG_KEY), h.find("light", BULB_KEY));

    bulb.expire();
    bulb.set(|s| s.brightness = 90);
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(bulb.state().handshakes, 2);
    assert_eq!(h.attr(&lamp, "brightness"), json!(230));

    plug.set(|s| s.offline = true);
    for _ in 0..2 {
        h.advance(Duration::from_secs(15)).unwrap();
    }
    assert_eq!(h.state(&kettle).state, "on", "two missed polls aren't enough");
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&kettle).state, "unavailable");
    plug.set(|s| s.offline = false);
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&kettle).state, "on");
}

#[test]
fn typed_addresses_without_discovery() {
    let (_plug, _bulb, net) = home(None);
    let udp = net.udp_handle();
    let h = started(net, json!({ "hosts": [PLUG], "discover": false }));
    assert!(udp.sent().iter().all(|(ip, ..)| ip.to_string() == PLUG), "no broadcast");
    assert!(h.entity_ids().iter().all(|e| !e.starts_with("light.")));
    h.find("switch", PLUG_KEY);
}
