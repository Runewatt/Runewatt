use runewatt_harness::fakes::shelly::Device;
use runewatt_harness::*;
use std::time::Duration;

const RELAY: &str = "192.168.1.120";
const SHUTTER: &str = "192.168.1.121";
const DIMMER: &str = "192.168.1.122";
const PRO: &str = "192.168.1.123";

struct Home {
    relay: Device,
    shutter: Device,
    dimmer: Device,
    pro: Device,
}

fn home() -> (Home, FakeNet) {
    let h = Home {
        relay: Device::plus_1pm(1),
        shutter: Device::plus_2pm_cover(2),
        dimmer: Device::dimmer(3),
        pro: Device::pro_4pm(4),
    };
    let mut net = FakeNet::new();
    for (ip, d) in [(RELAY, &h.relay), (SHUTTER, &h.shutter), (DIMMER, &h.dimmer), (PRO, &h.pro)] {
        net = net.http(ip, d.clone()).mdns(d.mdns(ip));
    }
    (h, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("shelly").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

fn id(d: &Device) -> String {
    d.state().id.clone()
}

#[test]
fn finds_devices_and_reads_them() {
    let (home, net) = home();
    let h = started(net, json!({}));
    let r = id(&home.relay);
    let relay = h.find("switch", &format!("{r}-switch-0"));
    assert_eq!(relay, "switch.shelly_plus1pm");
    assert_eq!(h.state(&relay).state, "off");
    let energy = h.find("sensor", &format!("{r}-switch-0-energy"));
    assert_eq!(h.state(&energy).state, "1.235");
    assert_eq!(h.attr(&energy, "unit_of_measurement"), json!("kWh"));
    assert_eq!(h.attr(&energy, "state_class"), json!("total_increasing"));
    assert_eq!(h.state(&h.find("sensor", &format!("{r}-switch-0-voltage"))).state, "230.4");
    assert_eq!(h.state(&h.find("sensor", &format!("{r}-switch-0-power"))).state, "0");
    assert_eq!(h.state(&h.find("binary_sensor", &format!("{r}-input-0-input"))).state, "off");

    // The shutter's device has no name of its own, so it takes its one channel's; its button
    // inputs have no state to show.
    let s = id(&home.shutter);
    let cover = h.find("cover", &format!("{s}-cover-0"));
    assert_eq!(cover, "cover.patio_shutter");
    assert_eq!(h.state(&cover).state, "open");
    assert_eq!(h.attr(&cover, "current_position"), json!(100));
    assert!(!h.entity_ids().iter().any(|e| e.starts_with("binary_sensor.") && e.contains("patio")));

    let light = h.find("light", &format!("{}-light-0", id(&home.dimmer)));
    assert_eq!(light, "light.hall");
    assert_eq!(h.state(&light).state, "on");
    assert_eq!(h.attr(&light, "brightness"), json!(128));

    // Four relays: one named, the rest numbered after the device.
    let p = id(&home.pro);
    assert_eq!(h.find("switch", &format!("{p}-switch-0")), "switch.shelly_pro4pm_pool_pump");
    assert_eq!(h.find("switch", &format!("{p}-switch-1")), "switch.shelly_pro4pm_2");
    assert_eq!(h.state(&h.find("sensor", &format!("{p}-switch-0-power"))).state, "812.3");
}

#[test]
fn controls_relays_shutters_and_dimmers() {
    let (home, net) = home();
    let mut h = started(net, json!({}));
    let relay = h.find("switch", &format!("{}-switch-0", id(&home.relay)));
    h.call("switch.turn_on", &[&relay], json!({})).unwrap();
    assert_eq!(h.state(&relay).state, "on");
    assert!(home.relay.state().calls.iter().any(|(m, p)| m == "Switch.Set" && *p == json!({ "id": 0, "on": true })));
    h.call("switch.toggle", &[&relay], json!({})).unwrap();
    assert_eq!(h.state(&relay).state, "off");

    let cover = h.find("cover", &format!("{}-cover-0", id(&home.shutter)));
    h.call("cover.set_cover_position", &[&cover], json!({ "position": 30 })).unwrap();
    assert_eq!(h.state(&cover).state, "closing");
    home.shutter.state().finish_moves();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&cover).state, "open");
    assert_eq!(h.attr(&cover, "current_position"), json!(30));
    h.call("cover.close_cover", &[&cover], json!({})).unwrap();
    home.shutter.state().finish_moves();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&cover).state, "closed");

    let light = h.find("light", &format!("{}-light-0", id(&home.dimmer)));
    h.call("light.turn_on", &[&light], json!({ "brightness": 255 })).unwrap();
    assert_eq!(h.attr(&light, "brightness"), json!(255));
    assert!(home.dimmer.state().calls.iter().any(|(m, p)| m == "Light.Set" && p["brightness"] == json!(100)));
    h.call("light.turn_off", &[&light], json!({})).unwrap();
    assert_eq!(h.state(&light).state, "off");
}

#[test]
fn signs_in_to_devices_with_a_password() {
    let d = Device::plus_1pm(9).named("Porch").with_password("pa55word");
    let net = || FakeNet::new().http(RELAY, d.clone()).mdns(d.mdns(RELAY));

    let h = started(net(), json!({}));
    assert!(logged(&h, "has a password"), "{:?}", h.host().logs);
    assert!(h.entity_ids().is_empty());

    let h = started(net(), json!({ "password": "wrong" }));
    assert!(logged(&h, "didn't take the password"), "{:?}", h.host().logs);
    assert!(h.entity_ids().is_empty());

    d.state().refused = 0;
    let mut h = started(net(), json!({ "password": "pa55word" }));
    let porch = h.find("switch", &format!("{}-switch-0", id(&d)));
    assert_eq!(porch, "switch.porch");
    // Asked once, then every request is signed with the same nonce.
    h.advance(Duration::from_secs(30)).unwrap();
    h.call("switch.turn_on", &[&porch], json!({})).unwrap();
    assert_eq!(h.state(&porch).state, "on");
    assert_eq!(d.state().refused, 1);

    // A new nonce: the next request is refused once and signed again.
    d.state().nonce = "7a1b2c3d".into();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(d.state().refused, 2);
    assert_eq!(h.state(&porch).state, "on");
}

#[test]
fn leaves_first_generation_devices_and_notices_outages() {
    let old = Device::gen1(5);
    let relay = Device::plus_1pm(6);
    let net = FakeNet::new().http("192.168.1.130", old.clone()).http(RELAY, relay.clone());
    let mut h = started(net, json!({ "discover": false, "hosts": ["192.168.1.130", RELAY] }));
    assert!(logged(&h, "first-generation"));
    let sw = h.find("switch", &format!("{}-switch-0", id(&relay)));
    assert_eq!(h.state(&sw).state, "off");

    relay.state().offline = true;
    h.advance(Duration::from_secs(40)).unwrap();
    assert_eq!(h.state(&sw).state, "unavailable");
    relay.state().offline = false;
    relay.state().status["switch:0"]["output"] = json!(true);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&sw).state, "on");

    let mut bad = Harness::new("shelly").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("discovery is off"));
}
