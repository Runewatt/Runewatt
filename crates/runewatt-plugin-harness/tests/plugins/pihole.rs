use runewatt_harness::fakes::pihole::PiHole;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.3";
const KEY: &str = "192_168_1_3";

fn started(p: &PiHole, config: Value) -> Harness {
    let mut h = Harness::new("pihole").config(config).net(FakeNet::new().http(IP, p.clone())).build().unwrap();
    h.init().unwrap();
    h
}

fn id(domain: &str, what: &str) -> (String, String) {
    (domain.into(), format!("{KEY}_{what}"))
}

#[test]
fn reads_pihole_6_and_pauses_blocking() {
    let p = PiHole::v6("hunter2");
    let mut h = started(&p, json!({ "host": IP, "password": "hunter2" }));
    let (d, u) = id("switch", "blocking");
    let sw = h.find(&d, &u);
    assert_eq!(h.state(&sw).state, "on");
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_queries"))).state, "48211");
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_blocked"))).state, "7311");
    let share = h.find("sensor", &format!("{KEY}_percent"));
    assert_eq!(h.state(&share).state, "15.2");
    assert_eq!(h.attr(&share, "unit_of_measurement"), json!("%"));
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_blocklist"))).state, "182344");
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_clients"))).state, "23");
    assert_eq!(h.state(&h.find("binary_sensor", &format!("{KEY}_update"))).state, "off");
    assert_eq!(p.state().sign_ins, 1);

    h.call("switch.turn_off", &[&sw], json!({})).unwrap();
    assert!(!p.state().blocking);
    assert_eq!(p.state().timer, None, "off from the switch is until turned back on");
    assert_eq!(h.state(&sw).state, "off");

    h.call("pihole.disable", &[], json!({ "duration": 5 })).unwrap();
    assert_eq!(p.state().timer, Some(300.0));
    assert_eq!(h.attr(&sw, "resumes_in_seconds"), json!(300));

    h.call("switch.turn_on", &[&sw], json!({})).unwrap();
    assert!(p.state().blocking);
    assert_eq!(h.state(&sw).state, "on");

    // The numbers move on each poll, with the same session.
    p.state().queries = 50000;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_queries"))).state, "50000");
    assert_eq!(p.state().sign_ins, 1);
}

#[test]
fn signs_in_again_when_the_session_runs_out_and_signs_out_at_the_end() {
    let p = PiHole::v6("hunter2");
    let mut h = started(&p, json!({ "host": IP, "password": "hunter2" }));
    p.expire();
    p.state().blocked = 8000;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_blocked"))).state, "8000");
    assert_eq!(p.state().sign_ins, 2);
    h.shutdown();
    assert_eq!(p.state().signed_out, 1);
    assert!(p.state().sessions.is_empty(), "the session is given back");
}

#[test]
fn says_what_is_wrong() {
    let p = PiHole::v6("hunter2");
    let net = FakeNet::new().http(IP, p.clone());
    let mut h = Harness::new("pihole").config(json!({ "host": IP, "password": "nope" })).net(net).build().unwrap();
    let e = h.init().unwrap_err();
    assert!(e.contains("not set up yet: ") && e.contains("turned the password down"), "{e}");

    let p = PiHole::v6("hunter2");
    p.state().max_sessions = 0;
    let net = FakeNet::new().http(IP, p.clone());
    let mut h = Harness::new("pihole").config(json!({ "host": IP, "password": "hunter2" })).net(net).build().unwrap();
    assert!(h.init().unwrap_err().contains("no free API sessions"));

    let mut h = Harness::new("pihole").config(json!({ "host": "ftp://x" })).net(FakeNet::new()).build().unwrap();
    assert!(h.init().unwrap_err().contains("isn't a Pi-hole address"));
}

#[test]
fn no_password_and_updates() {
    let p = PiHole::v6("");
    p.state().ftl_remote = "v6.1".into();
    let h = started(&p, json!({ "host": "http://192.168.1.3/admin/" }));
    assert_eq!(h.state(&h.find("switch", &format!("{KEY}_blocking"))).state, "on");
    let update = h.find("binary_sensor", &format!("{KEY}_update"));
    assert_eq!(h.state(&update).state, "on");
    assert_eq!(h.attr(&update, "installed"), json!("v6.0.4"));
    assert_eq!(p.state().sign_ins, 0);
}

#[test]
fn works_with_pihole_5() {
    let p = PiHole::v5("token123");
    let mut h = started(&p, json!({ "host": IP, "password": "token123" }));
    let sw = h.find("switch", &format!("{KEY}_blocking"));
    assert_eq!(h.state(&sw).state, "on");
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_blocklist"))).state, "120044");
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_clients"))).state, "14");
    assert_eq!(h.state(&h.find("binary_sensor", &format!("{KEY}_update"))).state, "on");
    h.call("switch.turn_off", &[&sw], json!({})).unwrap();
    assert!(!p.state().blocking);
    assert_eq!(h.state(&sw).state, "off");
    h.call("pihole.enable", &[], json!({})).unwrap();
    assert!(p.state().blocking);
}

#[test]
fn goes_unavailable_and_comes_back() {
    let p = PiHole::v6("hunter2");
    let mut h = started(&p, json!({ "host": IP, "password": "hunter2" }));
    let q = h.find("sensor", &format!("{KEY}_queries"));
    p.state().offline = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&q).state, "48211");
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&q).state, "unavailable");
    assert_eq!(h.state(&h.find("switch", &format!("{KEY}_blocking"))).state, "unavailable");
    p.state().offline = false;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&q).state, "48211");
}
