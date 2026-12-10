use runewatt_harness::fakes::elgato::Light;
use runewatt_harness::*;
use std::time::Duration;

const A: &str = "192.168.1.30";
const B: &str = "192.168.1.31";
const C: &str = "192.168.1.32";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("elgato").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_lights_by_mdns_and_controls_a_key_light() {
    let key = Light::key_light("Desk", "BW33J1A01234");
    let strip = Light::strip("Shelf strip", "CW21K1A05678");
    let net = FakeNet::new().http(A, key.clone()).http(B, strip.clone()).mdns(key.mdns(A)).mdns(strip.mdns(B));
    let mut h = started(net, json!({}));

    let l = h.find("light", "elgato-bw33j1a01234");
    assert_eq!(h.state(&l).state, "on");
    assert_eq!(h.attr(&l, "supported_color_modes"), json!(["color_temp"]));
    assert_eq!(h.attr(&l, "color_temp_kelvin"), json!(5000));
    assert_eq!(h.attr(&l, "brightness"), json!(102));

    h.call("light.turn_on", &[&l], json!({ "brightness_pct": 75, "color_temp_kelvin": 3200 })).unwrap();
    assert_eq!(key.state().brightness, 75);
    assert_eq!(key.state().temperature, 313);
    assert_eq!(h.attr(&l, "color_temp_kelvin"), json!(3195));
    assert_eq!(h.attr(&l, "brightness"), json!(191));
    h.call("light.turn_off", &[&l], json!({})).unwrap();
    assert!(!key.state().on);
    assert_eq!(h.state(&l).state, "off");
    h.call("light.toggle", &[&l], json!({})).unwrap();
    assert!(key.state().on);
    // The Key Light has no color.
    assert!(h.call("light.turn_on", &[&l], json!({ "rgb_color": [255, 0, 0] })).is_err());

    let b = h.find("button", "elgato-bw33j1a01234-identify");
    h.call("button.press", &[&b], json!({})).unwrap();
    assert_eq!(key.state().identified, 1);

    // Changed from the Control Center app: seen on the next poll.
    key.state().brightness = 10;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.attr(&l, "brightness"), json!(26));
}

#[test]
fn colors_a_light_strip() {
    let strip = Light::strip("Shelf strip", "CW21K1A05678");
    let mut h = started(FakeNet::new().http(B, strip.clone()).mdns(strip.mdns(B)), json!({}));
    let l = h.find("light", "elgato-cw21k1a05678");
    assert_eq!(h.attr(&l, "supported_color_modes"), json!(["hs"]));
    assert_eq!(h.attr(&l, "color_mode"), json!("hs"));
    assert_eq!(h.attr(&l, "hs_color"), json!([40.0, 77.0]));
    h.call("light.turn_on", &[&l], json!({ "rgb_color": [0, 0, 255] })).unwrap();
    assert_eq!(strip.state().hs, Some((240.0, 100.0)));
    assert_eq!(h.attr(&l, "hs_color"), json!([240.0, 100.0]));
    h.call("light.turn_on", &[&l], json!({ "hs_color": [120, 50] })).unwrap();
    assert_eq!(strip.state().hs, Some((120.0, 50.0)));
}

#[test]
fn reads_a_mini_battery_and_uses_typed_addresses() {
    let mini = Light::mini("Travel light", "MK11L1A09999");
    // Not advertised: found from the typed address only.
    let mut h = started(FakeNet::new().http(C, mini.clone()), json!({ "hosts": [C], "discover": false }));
    let bat = h.find("sensor", "elgato-mk11l1a09999-battery");
    assert_eq!(h.state(&bat).state, "87");
    assert_eq!(h.attr(&bat, "device_class"), json!("battery"));
    mini.state().battery = Some(55.0);
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(h.state(&bat).state, "55");
}

#[test]
fn goes_unavailable_and_comes_back() {
    let key = Light::key_light("Desk", "BW33J1A01234");
    let mut h = started(FakeNet::new().http(A, key.clone()).mdns(key.mdns(A)), json!({}));
    let l = h.find("light", "elgato-bw33j1a01234");
    key.state().offline = true;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&l).state, "unavailable");
    key.state().offline = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&l).state, "on");
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("answers again")));
}
