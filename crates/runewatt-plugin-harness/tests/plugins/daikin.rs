use runewatt_harness::fakes::daikin::Daikin;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.50";
const KEY: &str = "daikin_a0b1c2d3e4f5";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("daikin").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn found(d: &Daikin) -> Harness {
    started(FakeNet::new().http(IP, d.clone()).udp(IP, 30050, d.discovery()), json!({}))
}

fn climate(h: &Harness) -> String {
    h.find("climate", KEY)
}

fn sensor(h: &Harness, what: &str) -> String {
    h.state(&h.find("sensor", &format!("{KEY}_{what}"))).state.clone()
}

#[test]
fn finds_a_unit_by_its_broadcast_and_reads_it() {
    let d = Daikin::new();
    let h = found(&d);
    let c = climate(&h);
    assert_eq!(h.state(&c).state, "heat");
    assert_eq!(h.attr(&c, "temperature"), json!(21.0));
    assert_eq!(h.attr(&c, "current_temperature"), json!(20.5));
    assert_eq!(h.attr(&c, "hvac_action"), json!("heating"));
    assert_eq!(h.attr(&c, "fan_mode"), json!("auto"));
    assert_eq!(h.attr(&c, "swing_mode"), json!("off"));
    assert_eq!(h.attr(&c, "swing_modes"), json!(["off", "vertical", "horizontal", "both"]));
    assert_eq!(h.attr(&c, "current_humidity"), Value::Null, "the unit has no humidity sensor");
    assert_eq!(sensor(&h, "inside_temperature"), "20.5");
    assert_eq!(sensor(&h, "outside_temperature"), "6");
    assert_eq!(sensor(&h, "energy_today"), "1");
    let e = h.find("sensor", &format!("{KEY}_energy_today"));
    assert_eq!(h.attr(&e, "state_class"), json!("total_increasing"));
    assert_eq!(h.attr(&e, "unit_of_measurement"), json!("kWh"));
    let ent = h.host().entities.values().find(|e| e.unique_id == KEY).unwrap().clone();
    assert_eq!(ent.device.as_deref(), Some("Living room"), "named as in the Daikin app");
}

#[test]
fn changes_send_the_whole_state() {
    let d = Daikin::new();
    let mut h = found(&d);
    let c = climate(&h);
    h.call("climate.set_temperature", &[&c], json!({ "temperature": 22.3 })).unwrap();
    assert_eq!(d.state().sets.last().unwrap(), "pow=1&mode=4&stemp=22.5&shum=0&f_rate=A&f_dir=0");
    assert_eq!(h.attr(&c, "temperature"), json!(22.5));

    // Cooling takes the target cooling remembers.
    h.call("climate.set_hvac_mode", &[&c], json!({ "hvac_mode": "cool" })).unwrap();
    assert_eq!(d.state().sets.last().unwrap(), "pow=1&mode=3&stemp=24.0&shum=0&f_rate=A&f_dir=0");
    assert_eq!(h.state(&c).state, "cool");
    assert_eq!(h.attr(&c, "temperature"), json!(24.0));

    h.call("climate.set_fan_mode", &[&c], json!({ "fan_mode": "quiet" })).unwrap();
    h.call("climate.set_swing_mode", &[&c], json!({ "swing_mode": "vertical" })).unwrap();
    assert_eq!(d.state().sets.last().unwrap(), "pow=1&mode=3&stemp=24.0&shum=0&f_rate=B&f_dir=1");
    assert_eq!(h.attr(&c, "fan_mode"), json!("quiet"));

    h.call("climate.turn_off", &[&c], json!({})).unwrap();
    assert_eq!(h.state(&c).state, "off");
    assert_eq!(h.attr(&c, "hvac_action"), json!("off"));
    h.call("climate.turn_on", &[&c], json!({})).unwrap();
    assert_eq!(h.state(&c).state, "cool");

    assert!(h.call("climate.set_hvac_mode", &[&c], json!({ "hvac_mode": "eco" })).is_err());
    assert!(h.call("climate.set_fan_mode", &[&c], json!({ "fan_mode": "turbo" })).is_err());
}

#[test]
fn follows_changes_made_on_the_remote() {
    let d = Daikin::new();
    let mut h = found(&d);
    {
        let mut s = d.state();
        s.mode = "6".into();
        s.inside = 22.0;
    }
    h.advance(Duration::from_secs(30)).unwrap();
    let c = climate(&h);
    assert_eq!(h.state(&c).state, "fan_only");
    assert_eq!(h.attr(&c, "hvac_action"), json!("fan"));
    assert_eq!(h.attr(&c, "temperature"), Value::Null, "fan only has no target");
    assert_eq!(sensor(&h, "inside_temperature"), "22");
}

#[test]
fn reads_a_typed_address_without_looking() {
    let d = Daikin::new();
    let h = started(FakeNet::new().http(IP, d.clone()), json!({ "hosts": [IP], "discover": false }));
    assert_eq!(h.state(&climate(&h)).state, "heat");
    assert!(started_fails(json!({ "discover": false })));
    assert!(started_fails(json!({ "hosts": ["https://192.168.1.50"] })));
}

fn started_fails(config: Value) -> bool {
    let mut h = Harness::new("daikin").config(config).net(FakeNet::new()).build().unwrap();
    h.init().is_err()
}

#[test]
fn goes_unavailable_and_comes_back() {
    let d = Daikin::new();
    let mut h = found(&d);
    d.state().offline = true;
    for _ in 0..3 {
        h.advance(Duration::from_secs(30)).unwrap();
    }
    let c = climate(&h);
    assert_eq!(h.state(&c).state, "unavailable");
    assert!(h.host().logs.iter().any(|l| l.1.contains("isn't answering")));
    d.state().offline = false;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&c).state, "heat");
}
