use runewatt_harness::fakes::yeelight::{Bulb, SEARCH_PORT};
use runewatt_harness::*;
use std::time::Duration;

const COLOR: &str = "192.168.1.80";
const WHITE: &str = "192.168.1.81";
const COLOR_ID: &str = "000000000015243f";
const WHITE_ID: &str = "0000000000abcdef";
const POLL: Duration = Duration::from_secs(30);

fn bulbs() -> (Bulb, Bulb, FakeNet) {
    let c = Bulb::color(COLOR, "0x000000000015243f").named("Desk");
    let w = Bulb::white(WHITE, "0x0000000000abcdef");
    let net = w.register(c.register(FakeNet::new()));
    (c, w, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("yeelight").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_bulbs_by_multicast() {
    let (c, _w, net) = bulbs();
    let udp = net.udp_handle();
    // Something else on the network answering the search: not a Yeelight.
    udp.stray("192.168.1.99", SEARCH_PORT, b"HTTP/1.1 200 OK\r\nLocation: http://192.168.1.99/\r\nid: 7\r\n");
    let h = started(net, json!({}));
    assert_eq!(h.entity_ids().len(), 2);
    let (to, port, _) = &udp.sent()[0];
    assert_eq!((to.to_string().as_str(), *port), ("239.255.255.250", SEARCH_PORT));
    // The search answer is enough to start with: no connection yet.
    assert_eq!(c.state().connections, 0);

    let ce = h.find("light", COLOR_ID);
    assert_eq!(ce, "light.desk");
    assert_eq!(h.state(&ce).state, "on");
    assert_eq!(h.attr(&ce, "supported_color_modes"), json!(["color_temp", "rgb"]));
    assert_eq!(h.attr(&ce, "color_mode"), json!("rgb"));
    assert_eq!(h.attr(&ce, "rgb_color"), json!([255, 0, 0]));
    assert_eq!(h.attr(&ce, "brightness"), json!(204));
    assert_eq!(h.attr(&ce, "min_color_temp_kelvin"), json!(1700));

    let we = h.find("light", WHITE_ID);
    assert_eq!(we, "light.yeelight_ct_bulb_cdef");
    assert_eq!(h.state(&we).state, "off");
    assert_eq!(h.attr(&we, "supported_color_modes"), json!(["color_temp"]));
    assert_eq!(h.attr(&we, "min_color_temp_kelvin"), json!(2700));
}

#[test]
fn turn_on_with_brightness_color_and_transition() {
    let (c, w, net) = bulbs();
    let mut h = started(net, json!({}));
    let (ce, we) = (h.find("light", COLOR_ID), h.find("light", WHITE_ID));

    h.call("light.turn_on", &[&ce], json!({ "brightness_pct": 50, "color_temp_kelvin": 1000, "transition": 0.01 }))
        .unwrap();
    let calls = c.calls();
    assert_eq!(calls[0], ("set_bright".to_string(), json!([50, "smooth", 30])));
    assert_eq!(calls[1], ("set_ct_abx".to_string(), json!([1700, "smooth", 30])));
    assert_eq!(calls[2].0, "get_prop");
    assert_eq!(h.attr(&ce, "color_mode"), json!("color_temp"));
    assert_eq!(h.attr(&ce, "color_temp_kelvin"), json!(1700));
    assert_eq!(h.attr(&ce, "brightness"), json!(128));

    h.call("light.turn_on", &[&ce], json!({ "rgb_color": [0, 0, 255] })).unwrap();
    assert_eq!(c.state().rgb, 0x0000ff);
    assert_eq!(h.attr(&ce, "rgb_color"), json!([0, 0, 255]));

    // A white bulb has no color, and is turned on before it's changed.
    let err = h.call("light.turn_on", &[&we], json!({ "rgb_color": [0, 0, 255] })).unwrap_err();
    assert!(err.contains("no color"), "{err}");
    h.call("light.turn_on", &[&we], json!({ "color_temp_kelvin": 3000 })).unwrap();
    let calls = w.calls();
    assert_eq!(calls[0], ("set_power".to_string(), json!(["on", "sudden", 0])));
    assert_eq!(calls[1], ("set_ct_abx".to_string(), json!([3000, "sudden", 0])));
    assert_eq!(h.state(&we).state, "on");
    assert_eq!(h.attr(&we, "color_temp_kelvin"), json!(3000));

    h.call("light.toggle", &[&ce], json!({})).unwrap();
    assert_eq!(h.state(&ce).state, "off");
    h.call("light.turn_off", &[&we], json!({ "transition": 1 })).unwrap();
    assert_eq!(w.calls().iter().rev().find(|(m, _)| m == "set_power").unwrap().1, json!(["off", "smooth", 1000]));
    assert_eq!(h.state(&we).state, "off");
    // One connection per bulb, kept open.
    assert_eq!((c.state().connections, w.state().connections), (1, 1));
}

#[test]
fn typed_addresses_without_discovery() {
    let (_c, _w, net) = bulbs();
    let udp = net.udp_handle();
    let h = started(net, json!({ "hosts": [WHITE], "discover": false }));
    assert_eq!(h.entity_ids(), vec!["light.yeelight_ct_bulb_cdef".to_string()]);
    assert!(udp.sent().iter().all(|(ip, ..)| ip.to_string() == WHITE), "no multicast, no other bulb");
}

#[test]
fn polling_follows_changes_and_offline_bulbs() {
    let (c, _w, net) = bulbs();
    let mut h = started(net, json!({}));
    let ce = h.find("light", COLOR_ID);
    c.set(|s| s.on = false);
    h.advance(POLL).unwrap();
    assert_eq!(h.state(&ce).state, "off");

    c.set(|s| s.offline = true);
    for _ in 0..3 {
        let _ = h.advance(POLL);
    }
    assert_eq!(h.state(&ce).state, "unavailable");
    c.set(|s| s.offline = false);
    h.advance(POLL).unwrap();
    assert_eq!(h.state(&ce).state, "off");
    assert!(c.state().connections > 1, "connects again after the bulb comes back");
}

#[test]
fn discover_service_adds_bulbs_that_appear_later() {
    let (_c, w, net) = bulbs();
    w.set(|s| s.offline = true);
    let mut h = started(net, json!({}));
    assert_eq!(h.entity_ids().len(), 1);
    w.set(|s| s.offline = false);
    let r = h.call("yeelight_lights.discover", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "found": 1, "bulbs": 2 })));
}
