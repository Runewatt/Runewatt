use runewatt_harness::fakes::govee::{COMMAND_PORT, Light, SCAN_PORT};
use runewatt_harness::*;
use std::time::Duration;

const A: &str = "192.168.1.70";
const B: &str = "192.168.1.71";
const A_KEY: &str = "1f80c5323236724e";
const B_KEY: &str = "aabbccddeeff0011";

fn lights() -> (Light, Light, FakeNet) {
    let (a, b) = (Light::strip(A, "1F:80:C5:32:32:36:72:4E"), Light::strip(B, "AA:BB:CC:DD:EE:FF:00:11"));
    let net = b.register(a.register(FakeNet::new()));
    (a, b, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("govee").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_lights_by_multicast() {
    let (_a, _b, net) = lights();
    let udp = net.udp_handle();
    let h = started(net, json!({}));
    assert_eq!(h.entity_ids().len(), 2);
    let (to, port, _) = &udp.sent()[0];
    assert_eq!((to.to_string().as_str(), *port), ("239.255.255.250", SCAN_PORT));

    let ae = h.find("light", A_KEY);
    assert_eq!(ae, "light.govee_h6159_724e");
    assert_eq!(h.state(&ae).state, "on");
    assert_eq!(h.attr(&ae, "supported_color_modes"), json!(["color_temp", "rgb"]));
    assert_eq!(h.attr(&ae, "color_mode"), json!("rgb"));
    assert_eq!(h.attr(&ae, "rgb_color"), json!([255, 0, 0]));
    assert_eq!(h.attr(&ae, "brightness"), json!(255));
    assert_eq!(h.attr(&ae, "min_color_temp_kelvin"), json!(2000));
    assert_eq!(h.find("light", B_KEY), "light.govee_h6159_0011");
}

#[test]
fn turn_on_with_brightness_and_color() {
    let (a, _b, net) = lights();
    let mut h = started(net, json!({}));
    let ae = h.find("light", A_KEY);

    h.call("light.turn_on", &[&ae], json!({ "brightness_pct": 50, "color_temp_kelvin": 10000 })).unwrap();
    assert_eq!(
        a.commands(),
        vec![
            json!({ "msg": { "cmd": "turn", "data": { "value": 1 } } }),
            json!({ "msg": { "cmd": "brightness", "data": { "value": 50 } } }),
            json!({ "msg": { "cmd": "colorwc", "data": { "color": { "r": 0, "g": 0, "b": 0 }, "colorTemInKelvin": 9000 } } }),
        ]
    );
    assert_eq!(h.attr(&ae, "color_mode"), json!("color_temp"));
    assert_eq!(h.attr(&ae, "color_temp_kelvin"), json!(9000));
    assert_eq!(h.attr(&ae, "brightness"), json!(128));

    h.call("light.turn_on", &[&ae], json!({ "rgb_color": [0, 0, 255] })).unwrap();
    let s = a.state();
    assert_eq!((s.rgb, s.kelvin), ([0, 0, 255], 0));
    assert_eq!(h.attr(&ae, "rgb_color"), json!([0, 0, 255]));

    h.call("light.turn_off", &[&ae], json!({})).unwrap();
    assert!(!a.state().on);
    assert_eq!(h.state(&ae).state, "off");
    h.call("light.toggle", &[&ae], json!({})).unwrap();
    assert!(a.state().on);
    // The next poll agrees with what was sent.
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&ae).state, "on");
    assert_eq!(h.attr(&ae, "rgb_color"), json!([0, 0, 255]));
}

#[test]
fn typed_addresses_without_discovery() {
    let (_a, _b, net) = lights();
    let udp = net.udp_handle();
    let h = started(net, json!({ "hosts": [B], "discover": false }));
    assert_eq!(h.entity_ids(), vec!["light.govee_h6159_0011".to_string()]);
    let sent = udp.sent();
    assert!(sent.iter().all(|(ip, ..)| ip.to_string() == B), "no multicast, no other light");
    assert_eq!((sent[0].1, sent[1].1), (SCAN_PORT, COMMAND_PORT));
}

#[test]
fn polling_follows_changes_and_offline_lights() {
    let (a, _b, net) = lights();
    let mut h = started(net, json!({}));
    let ae = h.find("light", A_KEY);
    a.0.lock().unwrap().on = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&ae).state, "off");

    a.set_offline(true);
    for _ in 0..3 {
        let _ = h.advance(Duration::from_secs(10));
    }
    assert_eq!(h.state(&ae).state, "unavailable");
    a.set_offline(false);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&ae).state, "off");
}

#[test]
fn discover_service_adds_lights_that_appear_later() {
    let (_a, b, net) = lights();
    b.set_offline(true);
    let mut h = started(net, json!({}));
    assert_eq!(h.entity_ids().len(), 1);
    b.set_offline(false);
    let r = h.call("govee_lights.discover", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "found": 1, "lights": 2 })));
}

#[test]
fn answers_go_to_the_light_that_sent_them() {
    let (_a, _b, net) = lights();
    let udp = net.udp_handle();
    let mut h = started(net, json!({}));
    let (ae, be) = (h.find("light", A_KEY), h.find("light", B_KEY));
    let off = br#"{"msg":{"cmd":"devStatus","data":{"onOff":0,"brightness":1,"color":{"r":0,"g":0,"b":0},"colorTemInKelvin":0}}}"#;
    // From a device it never talked to: the host drops it.
    udp.stray("192.168.1.99", COMMAND_PORT, off);
    // From light B while it waits for light A: not A's answer.
    udp.stray(B, COMMAND_PORT, off);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&ae).state, "on");
    assert_eq!(h.state(&be).state, "on");
    assert!(h.host().lan.tcp_log.iter().any(|l| l == "udp dropped 192.168.1.99:4003"));
}
