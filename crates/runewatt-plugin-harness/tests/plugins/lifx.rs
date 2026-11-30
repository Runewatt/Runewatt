use runewatt_harness::fakes::lifx::{self, Bulb, PORT};
use runewatt_harness::*;
use std::time::Duration;

const COLOR: &str = "192.168.1.50";
const WHITE: &str = "192.168.1.51";
const COLOR_MAC: &str = "d073d5112233";
const WHITE_MAC: &str = "d073d5445566";

fn bulbs() -> (Bulb, Bulb, FakeNet) {
    let (c, w) = (Bulb::color(COLOR_MAC, "Kitchen"), Bulb::white(WHITE_MAC, ""));
    let net = FakeNet::new().udp(COLOR, PORT, c.device()).udp(WHITE, PORT, w.device());
    (c, w, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("lifx").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_bulbs_by_broadcast() {
    let (c, _w, net) = bulbs();
    let udp = net.udp_handle();
    let h = started(net, json!({}));
    assert_eq!(h.entity_ids().len(), 2);
    assert_eq!(udp.sent()[0].0.to_string(), "255.255.255.255");
    assert_eq!(c.kinds()[..4], [lifx::GET_SERVICE, lifx::GET_VERSION, lifx::GET_LABEL, lifx::LIGHT_GET]);

    // Named by its label.
    let ce = h.find("light", COLOR_MAC);
    assert_eq!(ce, "light.kitchen");
    assert_eq!(h.state(&ce).state, "on");
    assert_eq!(h.attr(&ce, "supported_color_modes"), json!(["color_temp", "hs"]));
    assert_eq!(h.attr(&ce, "color_mode"), json!("color_temp"));
    assert_eq!(h.attr(&ce, "color_temp_kelvin"), json!(2700));
    assert_eq!(h.attr(&ce, "brightness"), json!(128));
    assert_eq!(h.attr(&ce, "min_color_temp_kelvin"), json!(1500));

    // No label: named by its MAC address. A white-only product has no color.
    let we = h.find("light", WHITE_MAC);
    assert_eq!(we, "light.lifx_445566");
    assert_eq!(h.state(&we).state, "off");
    assert_eq!(h.attr(&we, "supported_color_modes"), json!(["color_temp"]));
}

#[test]
fn turn_on_with_color_brightness_and_transition() {
    let (c, w, net) = bulbs();
    let mut h = started(net, json!({}));
    let (ce, we) = (h.find("light", COLOR_MAC), h.find("light", WHITE_MAC));

    h.call("light.turn_on", &[&ce], json!({ "hs_color": [240, 100], "brightness": 255, "transition": 1.5 })).unwrap();
    let s = c.state();
    assert_eq!((s.color.hue, s.color.saturation, s.color.brightness), (43690, 65535, 65535));
    assert_eq!(s.last_duration, 1500);
    assert_eq!(h.attr(&ce, "color_mode"), json!("hs"));
    assert_eq!(h.attr(&ce, "hs_color"), json!([240.0, 100.0]));
    assert_eq!(h.attr(&ce, "brightness"), json!(255));

    // RGB becomes hue and saturation; its value sets the brightness.
    h.call("light.turn_on", &[&ce], json!({ "rgb_color": [0, 128, 0] })).unwrap();
    let s = c.state();
    assert_eq!((s.color.hue, s.color.saturation, s.color.brightness), (21845, 65535, 32896));

    // White-only bulbs take 2700-6500 K.
    h.call("light.turn_on", &[&we], json!({ "brightness_pct": 50, "color_temp_kelvin": 9000 })).unwrap();
    let s = w.state();
    assert!(s.power);
    assert_eq!((s.color.brightness, s.color.kelvin), (32768, 6500));
    assert_eq!(h.attr(&we, "color_temp_kelvin"), json!(6500));

    let err = h.call("light.turn_on", &[&we], json!({ "rgb_color": [0, 0, 255] })).unwrap_err();
    assert!(err.contains("no color"), "{err}");

    h.call("light.toggle", &[&ce], json!({})).unwrap();
    assert_eq!(h.state(&ce).state, "off");
    h.call("light.turn_off", &[&we], json!({ "transition": 2 })).unwrap();
    assert!(!w.state().power);
    assert_eq!(w.state().last_duration, 2000);
}

#[test]
fn typed_addresses_without_discovery() {
    let (_c, _w, net) = bulbs();
    let udp = net.udp_handle();
    let h = started(net, json!({ "hosts": [WHITE], "discover": false }));
    assert_eq!(h.entity_ids(), vec!["light.lifx_445566".to_string()]);
    assert!(udp.sent().iter().all(|(ip, ..)| ip.to_string() == WHITE), "no broadcast, no other bulb");
}

#[test]
fn polling_follows_changes_and_offline_bulbs() {
    let (c, _w, net) = bulbs();
    let mut h = started(net, json!({}));
    let ce = h.find("light", COLOR_MAC);
    c.0.lock().unwrap().power = false;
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
    let r = h.call("lifx_lights.discover", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "found": 1, "bulbs": 2 })));
}

#[test]
fn ignores_answers_it_did_not_ask_for() {
    let (_c, _w, net) = bulbs();
    let udp = net.udp_handle();
    let mut h = started(net, json!({ "hosts": [COLOR], "discover": false }));
    let ce = h.find("light", COLOR_MAC);
    let off = vec![0u8; 52];
    let mac = [0xd0, 0x73, 0xd5, 0x11, 0x22, 0x33];
    // From a device never asked: the host drops it.
    udp.stray("192.168.1.99", PORT, &lifx::packet(mac, 0x5257_0001, 0, lifx::LIGHT_STATE, &off));
    // From the bulb, but an answer to another controller: the plugin skips it.
    udp.stray(COLOR, PORT, &lifx::packet(mac, 0x1234, 0, lifx::LIGHT_STATE, &off));
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&ce).state, "on");
    assert!(h.host().lan.tcp_log.iter().any(|l| l == "udp dropped 192.168.1.99:56700"));
}
