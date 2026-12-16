use runewatt_harness::fakes::enphase::{EMAIL, Enphase, NEXT_YEAR, PASSWORD, SERIAL};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.50";
/// The harness clock's start, 2026-01-01.
const START: u64 = 1_767_225_600;

fn net(e: &Enphase) -> FakeNet {
    FakeNet::new()
        .http(IP, e.clone())
        .http("enlighten.enphaseenergy.com", e.clone())
        .http("entrez.enphaseenergy.com", e.clone())
}

fn account() -> Value {
    json!({ "host": IP, "username": EMAIL, "password": PASSWORD })
}

fn started(e: &Enphase, cfg: Value) -> Harness {
    let mut h = Harness::new("enphase").config(cfg).net(net(e)).build().unwrap();
    h.init().unwrap();
    h
}

fn state(h: &Harness, what: &str) -> String {
    h.state(&h.find("sensor", &format!("{SERIAL}_{what}"))).state.clone()
}

fn status(h: &Harness) -> (String, String) {
    let id = h.find("sensor", "connection");
    (h.state(&id).state.clone(), h.attr(&id, "error").as_str().unwrap_or("").to_string())
}

fn has(h: &Harness, unique_id: &str) -> bool {
    h.host().entities.values().any(|e| e.unique_id == unique_id)
}

#[test]
fn signs_in_with_the_account_and_reads_a_metered_gateway() {
    let e = Enphase::metered();
    let h = started(&e, account());
    assert_eq!(status(&h).0, "connected");
    let conn = h.find("sensor", "connection");
    assert_eq!(h.attr(&conn, "token"), json!("enlighten"));
    assert_eq!(h.attr(&conn, "token_expires"), json!("2027-01-01"));
    assert_eq!(h.attr(&conn, "firmware"), json!("D7.6.175"));
    let s = e.state();
    assert_eq!((s.logins, s.tokens_made), (1, 1));
    drop(s);

    assert_eq!(state(&h, "solar_power"), "2310");
    assert_eq!(state(&h, "grid_power"), "-1500");
    assert_eq!(state(&h, "home_power"), "810");
    assert_eq!(state(&h, "solar_today"), "10.24");
    assert_eq!(state(&h, "solar_energy"), "4552.817");
    assert_eq!(state(&h, "grid_import"), "3200.000");
    assert_eq!(state(&h, "grid_export"), "5100.000");
    assert_eq!(state(&h, "home_energy"), "9000.000");
    for key in ["grid_import", "grid_export", "solar_energy"] {
        let id = h.find("sensor", &format!("{SERIAL}_{key}"));
        assert_eq!(h.attr(&id, "state_class"), json!("total_increasing"));
        assert_eq!(h.attr(&id, "device_class"), json!("energy"));
        assert_eq!(h.attr(&id, "unit_of_measurement"), json!("kWh"));
    }
    let grid = h.find("sensor", &format!("{SERIAL}_grid_power"));
    assert_eq!(h.attr(&grid, "device_class"), json!("power"));
    assert_eq!(h.attr(&grid, "state_class"), json!("measurement"));
    // Each microinverter.
    assert_eq!(state(&h, "inverter_482301012340"), "280");
    assert_eq!(state(&h, "inverter_482301012347"), "287");
    // No batteries, no battery sensors.
    assert!(!has(&h, &format!("{SERIAL}_battery")));
    // The token is checked once, and the session cookie it gives is sent after that.
    let reqs = e.state().requests.clone();
    assert_eq!(reqs.iter().filter(|(p, _)| p == "/auth/check_jwt").count(), 1);
    let prod = reqs.iter().find(|(p, _)| p == "/production.json").unwrap();
    assert_eq!(prod.1.as_deref(), Some("sessionId=gw-session"));
    // The password never lands in storage, entity states or attributes.
    let host = h.host();
    assert!(host.storage.contains_key("token"));
    assert!(!host.storage.values().any(|v| String::from_utf8_lossy(v).contains(PASSWORD)));
    assert!(!host.entities.values().any(|e| e.attributes.to_string().contains(PASSWORD)));
}

#[test]
fn renews_the_token_when_the_gateway_stops_taking_it() {
    let e = Enphase::metered();
    let mut h = started(&e, account());
    e.revoke();
    e.state().grid = 400.0;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(e.state().tokens_made, 2, "a new token from the account");
    assert_eq!(state(&h, "grid_power"), "400");

    // A restart uses the kept token instead of signing in again.
    h.restart().unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(e.state().logins, 2);
}

#[test]
fn renews_a_token_before_it_runs_out() {
    let e = Enphase::metered();
    e.state().token_exp = START + 3 * 86_400;
    let mut cfg = account();
    cfg["poll_seconds"] = json!(3600);
    let mut h = started(&e, cfg);
    assert_eq!(e.state().tokens_made, 1, "a fresh token isn't renewed straight away");
    h.advance(Duration::from_secs(13 * 3600)).unwrap();
    assert_eq!(e.state().tokens_made, 2);
    assert_eq!(status(&h).0, "connected");
    // Enlighten down at renewal keeps the old token working.
    e.state().cloud_down = true;
    h.advance(Duration::from_secs(13 * 3600)).unwrap();
    assert_eq!(status(&h).0, "connected");
}

#[test]
fn a_pasted_token_works_without_the_internet() {
    let e = Enphase::metered();
    let t = e.issue(NEXT_YEAR);
    let mut h = Harness::new("enphase")
        .config(json!({ "host": IP, "token": t }))
        .net(net(&e))
        .revoke("network:http")
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "token"), json!("pasted"));
    assert_eq!(e.state().logins, 0);

    // Once the gateway stops taking it, there's no account to get another from.
    e.revoke();
    h.advance(Duration::from_secs(30)).unwrap();
    let (s, why) = status(&h);
    assert_eq!(s, "needs_setup");
    assert!(why.contains("doesn't accept the token entered"), "{why}");
    assert_eq!(state(&h, "solar_power"), "unavailable");

    // A new one pasted in works again.
    let t = e.issue(NEXT_YEAR);
    h.reconfigure(json!({ "host": IP, "token": t })).unwrap();
    assert_eq!(status(&h).0, "connected");
}

#[test]
fn an_expired_or_mismatched_token_says_so() {
    let e = Enphase::metered();
    let old = e.issue(START - 86_400);
    let h = started(&e, json!({ "host": IP, "token": old }));
    let (s, why) = status(&h);
    assert_eq!(s, "needs_setup");
    assert!(why.contains("expired on 2025-12-31"), "{why}");

    let other = fakes::enphase::token("999999999999", NEXT_YEAR, 1);
    let h = started(&e, json!({ "host": IP, "token": other }));
    assert!(status(&h).1.contains("for gateway 999999999999"));

    // With the account too, an expired pasted token is replaced from the account.
    let mut cfg = account();
    cfg["token"] = json!(old);
    let h = started(&e, cfg);
    assert_eq!(status(&h).0, "connected");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "token"), json!("enlighten"));
}

#[test]
fn a_wrong_password_needs_setup_and_is_not_retried() {
    let e = Enphase::metered();
    let mut h = started(&e, json!({ "host": IP, "username": EMAIL, "password": "nope" }));
    let (s, why) = status(&h);
    assert_eq!(s, "needs_setup");
    assert!(why.contains("didn't accept the email and password"), "{why}");
    h.advance(Duration::from_secs(600)).unwrap();
    assert_eq!(e.state().logins, 1, "a refused password isn't tried again on its own");
    assert!(h.call("enphase.test_connection", &[], json!({})).is_err());
    assert_eq!(e.state().logins, 2, "testing tries again");
    h.reconfigure(account()).unwrap();
    assert_eq!(status(&h).0, "connected");
    let r = h.call("enphase.test_connection", &[], json!({})).unwrap().unwrap();
    assert!(r["result"].as_str().unwrap().contains(SERIAL));
}

#[test]
fn a_two_step_account_is_told_to_paste_a_token() {
    let e = Enphase::metered();
    e.state().mfa = true;
    let h = started(&e, account());
    let (s, why) = status(&h);
    assert_eq!(s, "needs_setup");
    assert!(why.contains("two-step"), "{why}");
}

#[test]
fn enlighten_down_is_unavailable_and_tried_again() {
    let e = Enphase::metered();
    e.state().cloud_down = true;
    let mut h = started(&e, account());
    assert_eq!(status(&h).0, "unavailable");
    e.state().cloud_down = false;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(e.state().tokens_made, 0, "Enlighten isn't asked again at every poll");
    h.advance(Duration::from_secs(16 * 60)).unwrap();
    assert_eq!(status(&h).0, "connected");
}

#[test]
fn needs_no_token_on_older_firmware() {
    let e = Enphase::legacy();
    let h = started(&e, json!({ "host": IP }));
    assert_eq!(status(&h).0, "connected");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "token"), json!("none"));
    assert_eq!(state(&h, "grid_import"), "3200.000");
}

#[test]
fn firmware_7_without_a_token_or_account_needs_setup() {
    let e = Enphase::metered();
    let h = started(&e, json!({ "host": IP }));
    let (s, why) = status(&h);
    assert_eq!(s, "needs_setup");
    assert!(why.contains("firmware 7"), "{why}");
}

#[test]
fn reads_iq_batteries_and_adds_up_their_energy() {
    let e = Enphase::with_batteries();
    let mut h = started(&e, account());
    assert_eq!(state(&h, "battery"), "50");
    assert_eq!(state(&h, "battery_power"), "-1000");
    assert_eq!(state(&h, "battery_stored"), "3.36");
    assert_eq!(state(&h, "battery_122249012345"), "40");
    assert_eq!(state(&h, "battery_122249012345_power"), "-600");
    // No CTs: solar from the microinverters, the day's total from /api/v1/production, no grid.
    assert_eq!(state(&h, "solar_power"), "561");
    assert_eq!(state(&h, "solar_today"), "10.24");
    assert!(!has(&h, &format!("{SERIAL}_grid_power")));
    assert_eq!(state(&h, "battery_charged"), "0.000");
    h.advance(Duration::from_secs(36)).unwrap();
    // 1000 W for 30 s is 8.3 Wh.
    assert_eq!(state(&h, "battery_charged"), "0.008");
    assert_eq!(state(&h, "battery_discharged"), "0.000");
    let id = h.find("sensor", &format!("{SERIAL}_battery_charged"));
    assert_eq!(h.attr(&id, "state_class"), json!("total_increasing"));
}

#[test]
fn finds_the_gateway_on_the_network() {
    let e = Enphase::metered();
    let network = net(&e).mdns(MdnsService {
        instance_name: "envoy".into(),
        service_type: "_enphase-envoy._tcp.local.".into(),
        hostname: "envoy.local.".into(),
        addresses: vec![IP.into()],
        port: 80,
        txt: vec![("serialnum".into(), SERIAL.into())],
    });
    let mut h = Harness::new("enphase")
        .config(json!({ "username": EMAIL, "password": PASSWORD }))
        .net(network)
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "address"), json!(IP));

    // Nothing on the network and no address: say where to find it.
    let h = started(&Enphase::metered(), json!({ "username": EMAIL, "password": PASSWORD }));
    let (s, why) = status(&h);
    assert_eq!(s, "needs_setup");
    assert!(why.contains("Enter its address"), "{why}");
}

#[test]
fn goes_unavailable_when_the_gateway_stops_answering() {
    let e = Enphase::metered();
    let mut h = started(&e, account());
    e.state().offline = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(state(&h, "solar_power"), "2310", "a few misses are forgiven");
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "solar_power"), "unavailable");
    assert_eq!(status(&h).0, "unavailable");
    e.state().offline = false;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "solar_power"), "2310");
    assert_eq!(status(&h).0, "connected");
}
