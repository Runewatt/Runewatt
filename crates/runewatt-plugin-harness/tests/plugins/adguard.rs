use runewatt_harness::fakes::adguard::AdGuard;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.2";
const KEY: &str = "192_168_1_2_3000";

fn started(a: &AdGuard, config: Value) -> Harness {
    let mut h = Harness::new("adguard").config(config).net(FakeNet::new().http(IP, a.clone())).build().unwrap();
    h.init().unwrap();
    h
}

fn config() -> Value {
    json!({ "host": "192.168.1.2:3000", "username": "admin", "password": "hunter2" })
}

fn sensor(h: &Harness, what: &str) -> String {
    h.state(&h.find("sensor", &format!("{KEY}_{what}"))).state.clone()
}

#[test]
fn reads_numbers_and_pauses_protection() {
    let a = AdGuard::new("admin", "hunter2");
    let mut h = started(&a, config());
    let sw = h.find("switch", &format!("{KEY}_protection"));
    assert_eq!(h.state(&sw).state, "on");
    assert_eq!(sensor(&h, "queries"), "20000");
    assert_eq!(sensor(&h, "blocked"), "2500");
    assert_eq!(sensor(&h, "percent"), "12.5");
    assert_eq!(sensor(&h, "safe_search"), "12");
    assert_eq!(sensor(&h, "speed"), "12.3");
    assert_eq!(sensor(&h, "rules"), "51200", "only lists that are on count");
    let q = h.find("sensor", &format!("{KEY}_queries"));
    assert_eq!(h.attr(&q, "period"), json!("24 hours"));
    assert_eq!(h.state(&h.find("binary_sensor", &format!("{KEY}_update"))).state, "off");

    h.call("adguard.disable", &[], json!({ "duration": 10 })).unwrap();
    assert!(!a.state().protection);
    assert_eq!(a.state().pause_ms, Some(600_000));
    assert_eq!(h.state(&sw).state, "off");
    assert_eq!(h.attr(&sw, "resumes_in_seconds"), json!(600));

    h.call("switch.turn_on", &[&sw], json!({})).unwrap();
    assert!(a.state().protection);
    h.call("switch.turn_off", &[&sw], json!({})).unwrap();
    assert_eq!(a.state().pause_ms, None, "off from the switch is until turned back on");
    h.call("adguard.enable", &[], json!({})).unwrap();
    assert_eq!(h.state(&sw).state, "on");

    a.state().queries = 21000;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(sensor(&h, "queries"), "21000");
}

#[test]
fn the_other_switches_keep_their_settings() {
    let a = AdGuard::new("admin", "hunter2");
    a.state().youtube = true;
    let mut h = started(&a, config());

    let filtering = h.find("switch", &format!("{KEY}_filtering"));
    h.call("switch.turn_off", &[&filtering], json!({})).unwrap();
    assert!(!a.state().filtering);
    assert_eq!(a.state().interval, 12, "the update interval is sent back unchanged");
    assert_eq!(h.state(&filtering).state, "off");

    let sb = h.find("switch", &format!("{KEY}_safe_browsing"));
    h.call("switch.toggle", &[&sb], json!({})).unwrap();
    assert!(a.state().safe_browsing);
    assert_eq!(h.state(&sb).state, "on");

    let parental = h.find("switch", &format!("{KEY}_parental"));
    h.call("switch.turn_on", &[&parental], json!({})).unwrap();
    assert!(a.state().parental);

    let ss = h.find("switch", &format!("{KEY}_safe_search"));
    h.call("switch.turn_on", &[&ss], json!({})).unwrap();
    assert!(a.state().safe_search);
    assert!(a.state().youtube, "safe search's per-engine choices survive");

    h.call("adguard.refresh_filters", &[], json!({})).unwrap();
    assert_eq!(a.state().refreshed, 1);
}

#[test]
fn says_what_is_wrong() {
    let a = AdGuard::new("admin", "hunter2");
    let net = FakeNet::new().http(IP, a.clone());
    let mut h = Harness::new("adguard")
        .config(json!({ "host": IP, "username": "admin", "password": "nope" }))
        .net(net)
        .build()
        .unwrap();
    let e = h.init().unwrap_err();
    assert!(e.contains("not set up yet: ") && e.contains("turned the user name and password down"), "{e}");

    let mut h = Harness::new("adguard").config(json!({ "host": "dns://x" })).net(FakeNet::new()).build().unwrap();
    assert!(h.init().unwrap_err().contains("isn't an AdGuard Home address"));
}

#[test]
fn no_sign_in_and_updates() {
    let a = AdGuard::new("", "");
    a.state().new_version = "v0.107.60".into();
    let h = started(&a, json!({ "host": "http://192.168.1.2/" }));
    let key = "192_168_1_2";
    assert_eq!(h.state(&h.find("switch", &format!("{key}_protection"))).state, "on");
    let update = h.find("binary_sensor", &format!("{key}_update"));
    assert_eq!(h.state(&update).state, "on");
    assert_eq!(h.attr(&update, "installed"), json!("v0.107.55"));
    assert_eq!(h.attr(&update, "latest"), json!("v0.107.60"));

    // Installs with the update check turned off get no update sensor.
    let a = AdGuard::new("", "");
    a.state().updates_disabled = true;
    let h = started(&a, json!({ "host": IP }));
    let want = format!("{key}_update");
    assert!(!h.host().entities.values().any(|e| e.unique_id == want));
}

#[test]
fn goes_unavailable_and_comes_back() {
    let a = AdGuard::new("admin", "hunter2");
    let mut h = started(&a, config());
    let q = h.find("sensor", &format!("{KEY}_queries"));
    a.state().offline = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&q).state, "20000");
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&q).state, "unavailable");
    assert_eq!(h.state(&h.find("switch", &format!("{KEY}_filtering"))).state, "unavailable");
    a.state().offline = false;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&q).state, "20000");
}
