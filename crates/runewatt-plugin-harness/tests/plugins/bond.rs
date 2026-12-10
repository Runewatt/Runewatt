use runewatt_harness::fakes::bond::Bond;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.40";
const FAN: &str = "bond-zzbl12345-aa11-fan";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("bond").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn with_token(bond: &Bond) -> Harness {
    let net = FakeNet::new().http(IP, bond.clone()).mdns(bond.mdns(IP));
    started(net, json!({ "token": "f00dfeed" }))
}

fn last(bond: &Bond) -> (String, String, Value) {
    bond.state().sent.last().cloned().unwrap()
}

#[test]
fn finds_a_bridge_and_runs_a_ceiling_fan() {
    let bond = Bond::new();
    let mut h = with_token(&bond);

    let fan = h.find("fan", FAN);
    assert_eq!(h.state(&fan).state, "on");
    assert_eq!(h.state(&fan).supported_features, 1 | 4 | 16 | 32);
    assert_eq!(h.attr(&fan, "percentage"), json!(33));
    assert_eq!(h.attr(&fan, "speed_count"), json!(6));
    assert_eq!(h.attr(&fan, "direction"), json!("forward"));

    h.call("fan.set_percentage", &[&fan], json!({ "percentage": 100 })).unwrap();
    assert_eq!(last(&bond), ("aa11".into(), "SetSpeed".into(), json!(6)));
    assert_eq!(h.attr(&fan, "percentage"), json!(100));
    h.call("fan.set_percentage", &[&fan], json!({ "percentage": 20 })).unwrap();
    assert_eq!(last(&bond).2, json!(2));
    h.call("fan.set_direction", &[&fan], json!({ "direction": "reverse" })).unwrap();
    assert_eq!(last(&bond), ("aa11".into(), "SetDirection".into(), json!(-1)));
    assert_eq!(h.attr(&fan, "direction"), json!("reverse"));
    h.call("fan.turn_off", &[&fan], json!({})).unwrap();
    assert_eq!(h.state(&fan).state, "off");
    h.call("fan.toggle", &[&fan], json!({})).unwrap();
    assert_eq!(last(&bond).1, "TurnOn");
    assert_eq!(h.state(&fan).state, "on");

    let light = h.find("light", "bond-zzbl12345-aa11-light");
    assert_eq!(h.state(&light).state, "off");
    assert_eq!(h.attr(&light, "supported_color_modes"), json!(["brightness"]));
    h.call("light.turn_on", &[&light], json!({ "brightness_pct": 25 })).unwrap();
    assert_eq!(last(&bond), ("aa11".into(), "SetBrightness".into(), json!(25)));
    assert_eq!(h.state(&light).state, "on");
    assert_eq!(h.attr(&light, "brightness"), json!(64));
    h.call("light.turn_off", &[&light], json!({})).unwrap();
    assert_eq!(last(&bond).1, "TurnLightOff");

    // Changed from the fan's own remote, as Bond heard it: seen on the next poll.
    bond.state().devices.get_mut("aa11").unwrap().state["speed"] = json!(3);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.attr(&fan, "percentage"), json!(50));
}

#[test]
fn shades_fireplaces_and_any_other_action() {
    let bond = Bond::new();
    let mut h = with_token(&bond);

    let shade = h.find("cover", "bond-zzbl12345-bb22-shade");
    assert_eq!(h.state(&shade).state, "closed");
    assert_eq!(h.state(&shade).supported_features, 15);
    assert_eq!(h.attr(&shade, "current_position"), json!(0));
    h.call("cover.set_cover_position", &[&shade], json!({ "position": 75 })).unwrap();
    // Bond counts from open.
    assert_eq!(last(&bond), ("bb22".into(), "SetPosition".into(), json!(25)));
    assert_eq!(h.state(&shade).state, "open");
    assert_eq!(h.attr(&shade, "current_position"), json!(75));
    h.call("cover.stop_cover", &[&shade], json!({})).unwrap();
    assert_eq!(last(&bond).1, "Hold");

    let power = h.find("switch", "bond-zzbl12345-cc33-power");
    let flame = h.find("number", "bond-zzbl12345-cc33-flame");
    assert_eq!(h.state(&power).state, "off");
    assert_eq!(h.state(&flame).state, "40");
    h.call("number.set_value", &[&flame], json!({ "value": 80 })).unwrap();
    assert_eq!(last(&bond), ("cc33".into(), "SetFlame".into(), json!(80)));
    assert_eq!(h.state(&power).state, "on");
    assert_eq!(h.state(&flame).state, "80");

    // An action with no entity of its own.
    h.call("bond.send_action", &[&shade], json!({ "action": "Preset" })).unwrap();
    assert_eq!(last(&bond), ("bb22".into(), "Preset".into(), Value::Null));
    let err = h.call("bond.send_action", &[&shade], json!({ "action": "SetFlame" })).unwrap_err();
    assert!(err.contains("doesn't take"), "{err}");
}

#[test]
fn corrects_what_bond_believes() {
    let bond = Bond::new();
    let mut h = with_token(&bond);
    let fan = h.find("fan", FAN);
    let sent = bond.state().sent.len();
    h.call("bond.set_belief", &[&fan], json!({ "state": { "power": 0, "nonsense": 5 } })).unwrap();
    assert_eq!(h.state(&fan).state, "off");
    // Nothing was sent to the fan, and only known fields were kept.
    assert_eq!(bond.state().sent.len(), sent);
    assert!(bond.state().devices["aa11"].state.get("nonsense").is_none());
    assert!(h.call("bond.set_belief", &[&fan], json!({ "state": {} })).is_err());
}

#[test]
fn asks_for_the_token_or_takes_it_while_unlocked() {
    let bond = Bond::new();
    let net = || FakeNet::new().http(IP, bond.clone()).mdns(bond.mdns(IP));
    let mut h = Harness::new("bond").config(json!({})).net(net()).build().unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("Local Token"), "{err}");

    // Just powered on: the bridge hands the token out, and it's kept.
    bond.state().unlocked = true;
    let mut h = started(net(), json!({}));
    h.find("fan", FAN);
    bond.state().unlocked = false;
    h.restart().unwrap();
    h.find("fan", FAN);
}

#[test]
fn unavailable_while_the_bridge_is_down_then_back() {
    let bond = Bond::new();
    let mut h = with_token(&bond);
    let fan = h.find("fan", FAN);
    bond.state().offline = true;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&fan).state, "unavailable");
    bond.state().offline = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&fan).state, "on");
}
