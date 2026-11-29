use runewatt_harness::fakes::wiz::{Bulb, PORT};
use runewatt_harness::*;
use std::time::Duration;

const COLOR: &str = "192.168.1.40";
const WHITE: &str = "192.168.1.41";
const COLOR_MAC: &str = "a8bb5006033d";
const WHITE_MAC: &str = "a8bb50e1f2a4";

fn bulbs() -> (Bulb, Bulb, FakeNet) {
    let (c, w) = (Bulb::rgb(COLOR_MAC), Bulb::tunable(WHITE_MAC));
    let net = FakeNet::new().udp(COLOR, PORT, c.device()).udp(WHITE, PORT, w.device());
    (c, w, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("wiz").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_bulbs_by_broadcast() {
    let (_c, _w, net) = bulbs();
    let udp = net.udp_handle();
    let h = started(net, json!({}));
    assert_eq!(h.entity_ids().len(), 2);
    assert_eq!(udp.sent()[0].0.to_string(), "255.255.255.255");

    let c = h.find("light", COLOR_MAC);
    assert_eq!(c, "light.wiz_06033d");
    assert_eq!(h.state(&c).state, "on");
    assert_eq!(h.attr(&c, "supported_color_modes"), json!(["color_temp", "rgb"]));
    assert_eq!(h.attr(&c, "color_mode"), json!("color_temp"));
    assert_eq!(h.attr(&c, "color_temp_kelvin"), json!(2700));
    assert_eq!(h.attr(&c, "brightness"), json!(128));
    assert_eq!(h.attr(&c, "min_color_temp_kelvin"), json!(2200));

    let w = h.find("light", WHITE_MAC);
    assert_eq!(h.state(&w).state, "off");
    assert_eq!(h.attr(&w, "supported_color_modes"), json!(["color_temp"]));
}

#[test]
fn turn_on_with_color_brightness_and_temperature() {
    let (c, w, net) = bulbs();
    let mut h = started(net, json!({}));
    let (ce, we) = (h.find("light", COLOR_MAC), h.find("light", WHITE_MAC));

    h.call("light.turn_on", &[&ce], json!({ "rgb_color": [255, 0, 0], "brightness": 255 })).unwrap();
    assert_eq!(c.last_set(), Some(json!({ "state": true, "dimming": 100, "r": 255, "g": 0, "b": 0 })));
    assert_eq!(h.attr(&ce, "color_mode"), json!("rgb"));
    assert_eq!(h.attr(&ce, "rgb_color"), json!([255, 0, 0]));
    assert_eq!(h.attr(&ce, "brightness"), json!(255));

    // WiZ dims down to 10% only.
    h.call("light.turn_on", &[&we], json!({ "brightness_pct": 1, "color_temp_kelvin": 9000 })).unwrap();
    assert_eq!(w.last_set(), Some(json!({ "state": true, "dimming": 10, "temp": 6500 })));
    assert_eq!(h.state(&we).state, "on");
    assert_eq!(h.attr(&we, "color_temp_kelvin"), json!(6500));

    let err = h.call("light.turn_on", &[&we], json!({ "rgb_color": [0, 0, 255] })).unwrap_err();
    assert!(err.contains("no color"), "{err}");

    h.call("light.toggle", &[&ce], json!({})).unwrap();
    assert_eq!(h.state(&ce).state, "off");
    h.call("light.turn_off", &[&we], json!({})).unwrap();
    assert_eq!(w.last_set(), Some(json!({ "state": false })));
}

#[test]
fn typed_addresses_without_discovery() {
    let (_c, _w, net) = bulbs();
    let udp = net.udp_handle();
    let h = started(net, json!({ "hosts": [WHITE], "discover": false }));
    assert_eq!(h.entity_ids(), vec!["light.wiz_e1f2a4".to_string()]);
    assert!(udp.sent().iter().all(|(ip, ..)| ip.to_string() == WHITE), "no broadcast, no other bulb");
}

#[test]
fn polling_follows_changes_and_offline_bulbs() {
    let (c, _w, net) = bulbs();
    let mut h = started(net, json!({}));
    let ce = h.find("light", COLOR_MAC);
    c.0.lock().unwrap().pilot.insert("state".into(), json!(false));
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&ce).state, "off");

    c.set_offline(true);
    for _ in 0..3 {
        let _ = h.advance(Duration::from_secs(10));
    }
    assert_eq!(h.state(&ce).state, "unavailable");
    c.set_offline(false);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&ce).state, "off");
}

#[test]
fn discover_service_adds_bulbs_that_appear_later() {
    let (_c, w, net) = bulbs();
    w.set_offline(true);
    let mut h = started(net, json!({}));
    assert_eq!(h.entity_ids().len(), 1);
    w.set_offline(false);
    let r = h.call("wiz_lights.discover", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "found": 1, "bulbs": 2 })));
}

#[test]
fn answers_only_from_bulbs_it_asked() {
    // A device that answers a broadcast after the window, or one never asked, is never seen.
    let (_c, _w, net) = bulbs();
    let udp = net.udp_handle();
    let mut h = started(net, json!({ "hosts": [COLOR], "discover": false }));
    let ce = h.find("light", COLOR_MAC);
    udp.stray("192.168.1.99", PORT, br#"{"method":"getPilot","result":{"state":false}}"#);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&ce).state, "on");
    assert!(h.host().lan.tcp_log.iter().any(|l| l == "udp dropped 192.168.1.99:38899"));
}
