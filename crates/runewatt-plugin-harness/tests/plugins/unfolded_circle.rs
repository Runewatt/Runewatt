use runewatt_harness::fakes::unfolded_circle::{API_KEY, PIN, Remote};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.70";
const KEY: &str = "aa_bb_cc_dd_ee_ff";

fn started(r: &Remote, key: &str) -> Harness {
    let mut h = Harness::new("unfolded-circle")
        .config(json!({ "host": IP, "key": key }))
        .net(FakeNet::new().http(IP, r.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn id(h: &Harness, domain: &str, what: &str) -> String {
    h.find(domain, &format!("{KEY}_{what}"))
}

fn state(h: &Harness, domain: &str, what: &str) -> String {
    h.state(&id(h, domain, what)).state.clone()
}

#[test]
fn battery_and_activities() {
    let r = Remote::new();
    let mut h = started(&r, PIN);
    assert_eq!(state(&h, "sensor", "battery"), "76");
    assert_eq!(state(&h, "binary_sensor", "charging"), "off");
    assert_eq!(state(&h, "binary_sensor", "on_charger"), "off");
    assert_eq!(state(&h, "switch", "uc_main_watch_tv"), "off");
    assert_eq!(state(&h, "switch", "uc_main_play_games"), "on");

    {
        let mut s = r.state();
        s.docked = true;
        s.charging = true;
        s.battery = 81;
    }
    h.advance(Duration::from_secs(30)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(state(&h, "sensor", "battery"), "81");
    assert_eq!(state(&h, "binary_sensor", "charging"), "on");
    assert_eq!(state(&h, "binary_sensor", "on_charger"), "on");
}

#[test]
fn starts_and_stops_activities() {
    let r = Remote::new();
    let mut h = started(&r, API_KEY);
    let tv = id(&h, "switch", "uc_main_watch_tv");
    h.call("switch.turn_on", &[&tv], json!({})).unwrap();
    assert_eq!(r.state().commands.pop(), Some(("uc.main.watch_tv".into(), "activity.on".into())));
    assert_eq!(h.state(&tv).state, "on");
    h.call("switch.toggle", &[&tv], json!({})).unwrap();
    assert_eq!(r.state().commands.pop(), Some(("uc.main.watch_tv".into(), "activity.off".into())));
    assert_eq!(h.state(&tv).state, "off");
}

#[test]
fn asleep_then_back() {
    let r = Remote::new();
    let mut h = started(&r, PIN);
    r.state().offline = true;
    for _ in 0..4 {
        h.advance(Duration::from_secs(30)).unwrap();
    }
    assert_eq!(state(&h, "sensor", "battery"), "unavailable");
    assert_eq!(state(&h, "switch", "uc_main_watch_tv"), "unavailable");
    r.state().offline = false;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "sensor", "battery"), "76");
}

#[test]
fn wrong_pin() {
    let r = Remote::new();
    let mut h = Harness::new("unfolded-circle")
        .config(json!({ "host": IP, "key": "1111" }))
        .net(FakeNet::new().http(IP, r.clone()))
        .build()
        .unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("PIN"), "{err}");
}
