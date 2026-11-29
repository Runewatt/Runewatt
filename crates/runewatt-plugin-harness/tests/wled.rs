use runewatt_harness::fakes::wled::Controller;
use runewatt_harness::*;
use std::time::Duration;

const A: &str = "192.168.1.90";
const B: &str = "192.168.1.91";

fn controllers() -> (Controller, Controller, FakeNet) {
    let (a, b) = (Controller::new("Desk strip", "a8032a1b2c3d", false), Controller::new("Shelf", "a8032a4e5f60", true));
    let net = FakeNet::new().http(A, a.clone()).http(B, b.clone()).mdns(a.mdns(A)).mdns(b.mdns(B));
    (a, b, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("wled").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_controllers_by_mdns() {
    let (_a, _b, net) = controllers();
    let h = started(net, json!({}));
    let l = h.find("light", "wled-a8032a1b2c3d");
    assert_eq!(l, "light.desk_strip");
    assert_eq!(h.state(&l).state, "on");
    assert_eq!(h.state(&l).supported_features, 36);
    assert_eq!(h.attr(&l, "supported_color_modes"), json!(["rgb"]));
    assert_eq!(h.attr(&l, "rgb_color"), json!([255, 160, 0]));
    assert_eq!(h.attr(&l, "brightness"), json!(128));
    assert_eq!(h.attr(&l, "effect"), json!("Solid"));
    assert_eq!(h.attr(&l, "effect_list"), json!(["Solid", "Blink", "Breathe", "Rainbow"]));
    let shelf = h.find("light", "wled-a8032a4e5f60");
    assert_eq!(h.attr(&shelf, "supported_color_modes"), json!(["rgbw"]));
    assert_eq!(h.attr(&shelf, "rgbw_color"), json!([255, 160, 0, 0]));
    let p = h.find("select", "wled-a8032a1b2c3d-preset");
    assert_eq!(h.state(&p).state, "unknown");
    assert_eq!(h.attr(&p, "options"), json!(["Evening", "Party"]));
}

#[test]
fn light_commands() {
    let (a, b, net) = controllers();
    let mut h = started(net, json!({}));
    let l = h.find("light", "wled-a8032a1b2c3d");
    h.call("light.turn_on", &[&l], json!({ "brightness_pct": 100, "rgb_color": [0, 0, 255], "transition": 2 }))
        .unwrap();
    assert_eq!(
        a.state().posts.last().unwrap(),
        &json!({ "on": true, "v": true, "bri": 255, "tt": 20, "seg": [{ "id": 0, "col": [[0, 0, 255]] }] })
    );
    assert_eq!(h.attr(&l, "rgb_color"), json!([0, 0, 255]));
    assert_eq!(h.attr(&l, "brightness"), json!(255));

    h.call("light.turn_on", &[&l], json!({ "effect": "rainbow" })).unwrap();
    assert_eq!(a.state().fx, 3);
    assert_eq!(h.attr(&l, "effect"), json!("Rainbow"));
    assert!(h.call("light.turn_on", &[&l], json!({ "effect": "Fireworks" })).is_err());

    h.call("light.turn_off", &[&l], json!({})).unwrap();
    assert!(!a.state().on);
    assert_eq!(h.state(&l).state, "off");
    h.call("light.toggle", &[&l], json!({})).unwrap();
    assert_eq!(h.state(&l).state, "on");

    // An RGB color on an RGBW strip gets a white channel of 0.
    let shelf = h.find("light", "wled-a8032a4e5f60");
    h.call("light.turn_on", &[&shelf], json!({ "rgb_color": [10, 20, 30] })).unwrap();
    assert_eq!(b.state().color, vec![10, 20, 30, 0]);
}

#[test]
fn presets_and_changes_made_elsewhere() {
    let (a, _b, net) = controllers();
    let mut h = started(net, json!({ "poll_seconds": 5 }));
    let l = h.find("light", "wled-a8032a1b2c3d");
    let p = h.find("select", "wled-a8032a1b2c3d-preset");
    h.call("select.select_option", &[&p], json!({ "option": "Party" })).unwrap();
    assert_eq!(a.state().posts.last().unwrap(), &json!({ "ps": 2, "v": true }));
    assert_eq!(h.state(&p).state, "Party");
    assert_eq!(h.attr(&l, "effect"), json!("Rainbow"));
    assert!(h.call("select.select_option", &[&p], json!({ "option": "Nope" })).is_err());

    // Someone used the WLED app.
    {
        let mut s = a.state();
        s.on = false;
        s.ps = -1;
    }
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&l).state, "off");
    assert_eq!(h.state(&p).state, "unknown");

    // It goes away, and comes back.
    a.state().offline = true;
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&l).state, "unavailable");
    a.state().offline = false;
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&l).state, "off");
}

#[test]
fn typed_addresses_without_discovery() {
    let a = Controller::new("Porch", "a8032a000001", false);
    let net = FakeNet::new().http(A, a.clone());
    let h = started(net, json!({ "hosts": [A], "discover": false }));
    assert_eq!(h.find("light", "wled-a8032a000001"), "light.porch");

    let mut bad = Harness::new("wled").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("discovery is off"));
}
