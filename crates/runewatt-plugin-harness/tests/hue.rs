use runewatt_harness::fakes::hue::Bridge;
use runewatt_harness::*;
use runewatt_harness::{MdnsService, Trust};
use std::time::Duration;

const IP: &str = "192.168.1.30";
const KITCHEN: &str = "a1b2c3d4-0000-4000-8000-000000000001";
const HALL: &str = "a1b2c3d4-0000-4000-8000-000000000002";

fn net(b: &Bridge) -> FakeNet {
    let mut n = FakeNet::new().http(IP, b.clone()).mdns(MdnsService {
        instance_name: "Hue Bridge - 2A3B4C".into(),
        service_type: "_hue._tcp.local.".into(),
        hostname: "ecb5fa2a3b4c.local.".into(),
        addresses: vec![IP.into()],
        port: 443,
        txt: vec![("bridgeid".into(), "001788fffe2a3b4c".into())],
    });
    // The bridge only completes a handshake for pinned/TOFU trust, never public roots.
    n.required_trust.insert(IP.into(), |t| matches!(t, Trust::TrustOnFirstUse | Trust::CertSha256(_)));
    n
}

fn paired(b: &Bridge) -> Harness {
    b.press_link_button();
    let mut h = Harness::new("hue").net(net(b)).build().unwrap();
    h.init().unwrap();
    let r = h.call("hue_bridge.pair", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "paired": true, "lights": 2 })));
    h
}

#[test]
fn discovers_bridge_and_requires_link_button() {
    let b = Bridge::new();
    let mut h = Harness::new("hue").net(net(&b)).build().unwrap();
    h.init().unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("discovered Hue Bridge")));
    assert!(h.entity_ids().is_empty());

    let err = h.call("hue_bridge.pair", &[], json!({})).unwrap_err();
    assert!(err.contains("press the link button"), "{err}");

    b.press_link_button();
    h.call("hue_bridge.pair", &[], json!({})).unwrap();
    assert_eq!(h.host().storage.get("app_key").map(Vec::as_slice), Some(b"runewatt-key-1".as_slice()));
    assert_eq!(h.entity_ids().len(), 2);
}

#[test]
fn light_state_maps_to_home_assistant_attributes() {
    let b = Bridge::new();
    let h = paired(&b);
    let k = h.find("light", KITCHEN);
    assert_eq!(k, "light.kitchen_pendant");
    assert_eq!(h.state(&k).state, "on");
    assert_eq!(h.attr(&k, "brightness"), json!(128));
    assert_eq!(h.attr(&k, "color_mode"), json!("color_temp"));
    assert_eq!(h.attr(&k, "color_temp_kelvin"), json!(2702));
    assert_eq!(h.attr(&k, "supported_color_modes"), json!(["color_temp", "xy"]));
    assert_eq!(h.attr(&k, "min_color_temp_kelvin"), json!(2000));
    assert_eq!(h.attr(&k, "max_color_temp_kelvin"), json!(6535));

    let hall = h.find("light", HALL);
    assert_eq!(h.state(&hall).state, "off");
    assert_eq!(h.attr(&hall, "supported_color_modes"), json!(["brightness"]));
}

#[test]
fn turn_on_with_brightness_color_and_transition() {
    let b = Bridge::new();
    let mut h = paired(&b);
    let k = h.find("light", KITCHEN);
    h.call("light.turn_on", &[&k], json!({ "brightness": 255, "rgb_color": [255, 0, 0], "transition": 1.5 })).unwrap();
    let (id, body) = b.state().puts.last().cloned().unwrap();
    assert_eq!(id, KITCHEN);
    assert_eq!(body["dimming"]["brightness"], json!(100.0));
    assert_eq!(body["dynamics"]["duration"], json!(1500));
    assert_eq!(body["color"]["xy"]["x"], json!(0.6401));
    assert_eq!(h.attr(&k, "color_mode"), json!("xy"));
    assert_eq!(h.attr(&k, "brightness"), json!(255));

    h.call("light.turn_on", &[&k], json!({ "color_temp_kelvin": 6500 })).unwrap();
    assert_eq!(b.light(KITCHEN)["color_temperature"]["mirek"], json!(154));
    assert_eq!(h.attr(&k, "color_mode"), json!("color_temp"));

    let hall = h.find("light", HALL);
    let err = h.call("light.turn_on", &[&hall], json!({ "xy_color": [0.2, 0.3] })).unwrap_err();
    assert!(err.contains("does not support color"));
    h.call("light.turn_off", &[&k, &hall], json!({})).unwrap();
    assert_eq!(h.state(&k).state, "off");
}

#[test]
fn polling_picks_up_changes_made_elsewhere() {
    let b = Bridge::new();
    let mut h = paired(&b);
    let hall = h.find("light", HALL);
    b.set_light(HALL, |l| l["on"]["on"] = json!(true));
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&hall).state, "on");
}

#[test]
fn stored_key_is_reused_after_restart() {
    let b = Bridge::new();
    let mut h = paired(&b);
    h.restart().unwrap();
    assert_eq!(h.entity_ids().len(), 2);
    assert_eq!(b.state().keys.len(), 1, "no second pairing");
}

#[test]
fn bridge_refuses_unpinned_tls_and_lan_rule_holds() {
    // A plugin that tried public-roots against the bridge would fail the
    // handshake (FakeNet.required_trust); and runewatt:lan refuses non-LAN hosts.
    let b = Bridge::new();
    let mut h = Harness::new("hue").config(json!({ "host": "8.8.8.8", "app_key": "x" })).net(net(&b)).build().unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("not a LAN address"), "{err}");
}
