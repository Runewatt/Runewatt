use runewatt_harness::fakes::nanoleaf::Panel;
use runewatt_harness::*;
use std::time::Duration;

const CANVAS: &str = "192.168.1.40";
const SHAPES: &str = "192.168.1.41";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("nanoleaf").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

/// A Canvas found on the network, already paired (its button held before the plugin starts).
fn paired() -> (Panel, Harness) {
    let p = Panel::canvas(1);
    p.hold_button();
    let h = started(FakeNet::new().http(CANVAS, p.clone()).mdns(p.mdns(CANVAS)), json!({}));
    (p, h)
}

#[test]
fn pairs_when_the_power_button_is_held() {
    let p = Panel::canvas(1);
    let mut h = started(FakeNet::new().http(CANVAS, p.clone()).mdns(p.mdns(CANVAS)), json!({}));
    assert!(h.entity_ids().is_empty());
    assert!(logged(&h, "hold its power button"), "{:?}", h.host().logs);
    assert_eq!(p.state().refused, 1);

    // Asked again every few seconds until the button is held.
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(p.state().refused, 2);
    p.hold_button();
    h.advance(Duration::from_secs(5)).unwrap();
    let light = h.find("light", "nanoleaf-s19000001");
    assert_eq!(light, "light.canvas_0001");
    assert_eq!(h.state(&light).state, "on");
    assert_eq!(h.attr(&light, "effect"), json!("Forest"));
    assert_eq!(h.attr(&light, "brightness"), json!(153));
    assert_eq!(h.attr(&light, "effect_list"), json!(["Flames", "Forest", "Northern Lights", "Snowfall"]));
    assert_eq!(h.attr(&light, "min_color_temp_kelvin"), json!(1200));

    // The token is kept: a restart doesn't ask for another.
    let refused = p.state().refused;
    h.restart().unwrap();
    assert_eq!(h.state(&light).state, "on");
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(p.state().tokens.len(), 1);
    assert_eq!(p.state().refused, refused);
}

#[test]
fn controls_brightness_colors_and_effects() {
    let (p, mut h) = paired();
    let light = h.find("light", "nanoleaf-s19000001");

    h.call("light.turn_on", &[&light], json!({ "hs_color": [200, 50], "brightness": 255, "transition": 2 })).unwrap();
    let (path, body) = p.state().puts.last().cloned().unwrap();
    assert_eq!(path, "state");
    assert_eq!(body["brightness"], json!({ "value": 100, "duration": 2 }));
    assert_eq!(body["hue"], json!({ "value": 200 }));
    assert_eq!(h.attr(&light, "color_mode"), json!("hs"));
    assert_eq!(h.attr(&light, "hs_color"), json!([200.0, 50.0]));
    assert_eq!(h.attr(&light, "brightness"), json!(255));
    assert!(h.attr(&light, "effect").is_null(), "a set color isn't an effect");

    h.call("light.turn_on", &[&light], json!({ "rgb_color": [0, 0, 255] })).unwrap();
    assert_eq!(h.attr(&light, "hs_color"), json!([240.0, 100.0]));

    h.call("light.turn_on", &[&light], json!({ "color_temp_kelvin": 9000 })).unwrap();
    assert_eq!(h.attr(&light, "color_mode"), json!("color_temp"));
    assert_eq!(h.attr(&light, "color_temp_kelvin"), json!(6500));

    h.call("light.turn_on", &[&light], json!({ "effect": "northern lights" })).unwrap();
    assert!(p.state().puts.iter().any(|(path, b)| path == "effects" && b["select"] == "Northern Lights"));
    assert_eq!(h.attr(&light, "effect"), json!("Northern Lights"));
    let err = h.call("light.turn_on", &[&light], json!({ "effect": "Disco" })).unwrap_err();
    assert!(err.contains("no effect \"Disco\""), "{err}");

    h.call("light.turn_off", &[&light], json!({})).unwrap();
    assert_eq!(h.state(&light).state, "off");
    h.call("light.toggle", &[&light], json!({})).unwrap();
    assert_eq!(h.state(&light).state, "on");
    h.call("light.turn_on", &[&light], json!({ "brightness_pct": 0 })).unwrap();
    assert_eq!(h.state(&light).state, "off");

    // Changed from the panel or its app: the next poll shows it.
    p.state().on = true;
    p.state().brightness = 20;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.attr(&light, "brightness"), json!(51));
}

#[test]
fn pairs_again_after_a_reset_and_notices_outages() {
    let (p, mut h) = paired();
    let light = h.find("light", "nanoleaf-s19000001");

    p.state().offline = true;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&light).state, "unavailable");
    p.state().offline = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&light).state, "on");

    // A reset panel forgets its tokens: it shows unavailable until the button is held again.
    p.state().tokens.clear();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&light).state, "unavailable");
    assert!(logged(&h, "no longer takes its token"), "{:?}", h.host().logs);
    p.hold_button();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&light).state, "on");
    assert_eq!(p.state().tokens.len(), 1);
}

#[test]
fn uses_typed_addresses() {
    let s = Panel::shapes(2);
    s.hold_button();
    let net = FakeNet::new().http(SHAPES, s.clone());
    let h = started(net, json!({ "discover": false, "hosts": [SHAPES] }));
    let light = h.find("light", "nanoleaf-s20000002");
    assert_eq!(light, "light.shapes_0002");
    assert_eq!(h.state(&light).state, "on");

    let mut bad = Harness::new("nanoleaf").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("discovery is off"));
}
