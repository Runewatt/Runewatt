use runewatt_harness::fakes::xsense::{API_HOST, COGNITO_HOST, EMAIL, IOT_HOST, PASSWORD, SENSORS, STATION_SN, XSense};
use runewatt_harness::*;
use std::time::Duration;

fn harness(x: &XSense, cfg: Value) -> Harness {
    Harness::new("xsense")
        .config(cfg)
        .net(FakeNet::new().http(API_HOST, x.clone()).http(COGNITO_HOST, x.clone()).http(IOT_HOST, x.clone()))
        .build()
        .unwrap()
}

fn creds() -> Value {
    json!({ "email": EMAIL, "password": PASSWORD })
}

fn started(x: &XSense) -> Harness {
    let mut h = harness(x, creds());
    h.init().unwrap();
    h
}

fn state(h: &Harness, domain: &str, uid: &str) -> String {
    h.state(&h.find(domain, uid)).state.clone()
}

#[test]
fn signs_in_with_srp_and_reads_the_kit() {
    let x = XSense::new();
    let h = started(&x);
    {
        let s = x.state();
        assert_eq!(s.sign_ins, 1, "one SRP sign-in, checked by the fake's verifier");
        assert!(s.refused.is_empty(), "every request was signed correctly: {:?}", s.refused);
        assert_eq!(s.shadow_reads, 1);
    }
    for sn in SENSORS {
        assert_eq!(state(&h, "binary_sensor", &format!("{sn}-leak")), "off");
        assert_eq!(state(&h, "binary_sensor", &format!("{sn}-connectivity")), "on");
        assert_eq!(state(&h, "sensor", &format!("{sn}-battery")), "100");
        assert_eq!(state(&h, "sensor", &format!("{sn}-signal")), "good");
    }
    let leak = h.find("binary_sensor", &format!("{}-leak", SENSORS[0]));
    assert_eq!(h.state(&leak).device_class.as_deref(), Some("moisture"));
    assert_eq!(h.state(&leak).name.as_deref(), Some("Water heater Water leak"));
    assert_eq!(state(&h, "binary_sensor", &format!("{STATION_SN}-connectivity")), "on");
    assert_eq!(state(&h, "sensor", &format!("{STATION_SN}-wifi_signal")), "-52");
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "connected");
    assert_eq!(h.attr(&conn, "leak_sensors"), json!(3));
    // This test has no live-update endpoint, so the plugin polls and says why.
    assert_eq!(h.attr(&conn, "updates"), json!("polling"));
    assert_eq!(h.attr(&conn, "poll_seconds"), json!(30));
    assert!(h.attr(&conn, "push_error").as_str().unwrap().contains("WebSocket"), "{:?}", h.attr(&conn, "push_error"));
    // Only the X-Sense hosts the manifest allows were used.
    assert!(h.host().http_log.iter().all(|e| e.url.starts_with("https://api.x-sense-iot.com/")
        || e.url.starts_with("https://cognito-idp.us-east-1.amazonaws.com/")
        || e.url.starts_with("https://us-east-1.x-sense-iot.com/")));
}

#[test]
fn a_wet_sensor_turns_on_and_can_be_silenced() {
    let x = XSense::new();
    let mut h = started(&x);
    let sn = SENSORS[1];
    x.sensor(sn, |d| d.alarm = 1);
    h.advance(Duration::from_secs(30)).unwrap();
    let leak = h.find("binary_sensor", &format!("{sn}-leak"));
    assert_eq!(h.state(&leak).state, "on");
    assert_eq!(h.attr(&leak, "silenced"), json!(false));
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "off");

    h.call("button.press", &[&h.find("button", &format!("{sn}-silence"))], json!({})).unwrap();
    let (name, desired) = x.state().desired.last().cloned().unwrap();
    assert_eq!(name, "2nd_appwater");
    assert_eq!(desired["shadow"], "appWater");
    assert_eq!(desired["deviceSN"], sn);
    assert_eq!(desired["stationSN"], STATION_SN);
    assert_eq!(desired["userId"], "88123456", "the account's user_id_code from the ID token");
    assert_eq!(desired["time"].as_str().unwrap().len(), 14);
    // Read back within seconds, not a whole interval.
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&leak).state, "on");
    assert_eq!(h.attr(&leak, "silenced"), json!(true));

    h.call("button.press", &[&h.find("button", &format!("{sn}-test"))], json!({})).unwrap();
    let (name, desired) = x.state().desired.last().cloned().unwrap();
    assert_eq!(name, format!("2nd_selftest_{sn}"));
    assert_eq!(desired["shadow"], "waterSelfTest");

    x.sensor(sn, |d| d.alarm = 0);
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&leak).state, "off");
}

#[test]
fn offline_sensor_and_base_station() {
    let x = XSense::new();
    let mut h = started(&x);
    let sn = SENSORS[2];
    x.sensor(sn, |d| d.online = false);
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{sn}-connectivity")), "off");
    assert_eq!(state(&h, "binary_sensor", &format!("{sn}-leak")), "unavailable");
    assert_eq!(state(&h, "sensor", &format!("{sn}-battery")), "unavailable");
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "off");

    // The station's own shadow goes stale; the account's device list notices.
    x.state().station_online = false;
    h.advance(Duration::from_secs(5 * 60)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{STATION_SN}-connectivity")), "off");
    for sn in SENSORS {
        assert_eq!(state(&h, "binary_sensor", &format!("{sn}-leak")), "unavailable");
    }
    assert_eq!(state(&h, "sensor", "connection"), "connected");

    x.state().station_online = true;
    x.sensor(sn, |d| d.online = true);
    h.advance(Duration::from_secs(5 * 60)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{STATION_SN}-connectivity")), "on");
    assert_eq!(state(&h, "binary_sensor", &format!("{sn}-leak")), "off");
}

#[test]
fn wrong_password_needs_setup() {
    let x = XSense::new();
    let mut h = harness(&x, json!({ "email": EMAIL, "password": "not-it" }));
    let e = h.init().unwrap_err();
    assert!(e.contains("not set up yet: ") && e.contains("did not accept the email or password"), "{e}");
    assert_eq!(x.state().sign_ins, 0);

    let mut h = harness(&x, json!({ "email": "someone-else@example.com", "password": PASSWORD }));
    let e = h.init().unwrap_err();
    assert!(e.contains("not set up yet: "), "{e}");

    let mut h = harness(&x, json!({ "email": EMAIL }));
    let e = h.init().unwrap_err();
    assert!(e.contains("not set up yet: ") && e.contains("email and password"), "{e}");
    assert!(h.host().http_log.is_empty(), "nothing sent without a password");
}

#[test]
fn password_changed_later_waits_for_setup() {
    let x = XSense::new();
    let mut h = started(&x);
    // The password changed in the X-Sense app and the old sign-in was ended.
    x.state().password = "changed-in-the-app".into();
    x.revoke_sign_ins();
    x.rotate_aws_keys();
    h.advance(Duration::from_secs(30)).unwrap();
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "needs_setup");
    assert!(h.attr(&conn, "error").as_str().unwrap().contains("did not accept"), "{:?}", h.attr(&conn, "error"));
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "unavailable");
    // Waiting for new settings: no more sign-in attempts that could lock the account.
    let requests = h.host().http_log.len();
    h.advance(Duration::from_secs(10 * 60)).unwrap();
    assert_eq!(h.host().http_log.len(), requests);

    h.reconfigure(json!({ "email": EMAIL, "password": "changed-in-the-app" })).unwrap();
    assert_eq!(state(&h, "sensor", "connection"), "connected");
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "off");
}

#[test]
fn tokens_refresh_without_signing_in_again() {
    let x = XSense::new();
    let mut h = started(&x);
    // Cognito access tokens last an hour; the plugin renews before that.
    h.advance(Duration::from_secs(65 * 60)).unwrap();
    {
        let s = x.state();
        assert_eq!(s.sign_ins, 1);
        assert!(s.refreshes >= 1, "refreshed {} times", s.refreshes);
    }
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "off");

    // Tokens ended early and the AWS keys rotated: new keys, a refresh, no new sign-in.
    let before = x.state().refreshes;
    x.expire_access_tokens();
    x.rotate_aws_keys();
    x.sensor(SENSORS[0], |d| d.alarm = 1);
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "on");
    let s = x.state();
    assert_eq!(s.sign_ins, 1);
    assert_eq!(s.refreshes, before + 1);
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}

#[test]
fn restart_reuses_the_saved_sign_in() {
    let x = XSense::new();
    let mut h = started(&x);
    h.restart().unwrap();
    assert_eq!(x.state().sign_ins, 1);
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "off");
    // A different account in the settings forgets it.
    x.state().password = "second".into();
    h.reconfigure(json!({ "email": EMAIL, "password": "second" })).unwrap();
    assert_eq!(x.state().sign_ins, 2);
}

#[test]
fn a_sensor_added_later_appears() {
    let x = XSense::new();
    let mut h = started(&x);
    let before = h.entity_ids().len();
    x.add_sensor("00A10004", "Bathroom");
    h.advance(Duration::from_secs(5 * 60)).unwrap();
    assert_eq!(state(&h, "binary_sensor", "00A10004-leak"), "off");
    assert_eq!(state(&h, "sensor", "00A10004-battery"), "67");
    assert_eq!(state(&h, "sensor", "00A10004-signal"), "moderate");
    assert_eq!(h.entity_ids().len(), before + 6);
    assert_eq!(h.attr(&h.find("sensor", "connection"), "leak_sensors"), json!(4));
}

#[test]
fn shadow_devices_as_a_list() {
    let x = XSense::new();
    x.state().devs_as_list = true;
    x.sensor(SENSORS[0], |d| d.battery = 1);
    let h = started(&x);
    assert_eq!(state(&h, "sensor", &format!("{}-battery", SENSORS[0])), "33");
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[1])), "off");
}

#[test]
fn cloud_outage_backs_off_then_recovers() {
    let x = XSense::new();
    let mut h = started(&x);
    x.state().down = true;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "sensor", "connection"), "unavailable");
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "unavailable");
    // The next try waits twice the interval, then four times.
    let requests = h.host().http_log.len();
    h.advance(Duration::from_secs(55)).unwrap();
    assert_eq!(h.host().http_log.len(), requests, "no request before the backoff ends");
    h.advance(Duration::from_secs(10)).unwrap();
    assert!(h.host().http_log.len() > requests);
    let requests = h.host().http_log.len();
    h.advance(Duration::from_secs(110)).unwrap();
    assert_eq!(h.host().http_log.len(), requests);

    x.state().down = false;
    h.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(state(&h, "sensor", "connection"), "connected");
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "off");
    assert_eq!(x.state().sign_ins, 1, "an outage doesn't cost a new sign-in");
}

/// Started with the live-update endpoint, connected and subscribed.
fn pushed(x: &XSense) -> Harness {
    let mut h = harness(x, creds());
    h.host_mut().websockets = x.websockets();
    h.init().unwrap();
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), json!("push"));
    h
}

fn updates(h: &Harness) -> (Value, Value, String) {
    let conn = h.find("sensor", "connection");
    let error = h.attr(&conn, "push_error").as_str().unwrap_or("").to_string();
    (h.attr(&conn, "updates"), h.attr(&conn, "poll_seconds"), error)
}

#[test]
fn a_pushed_leak_shows_within_a_second() {
    let x = XSense::new();
    let mut h = pushed(&x);
    assert_eq!(updates(&h), (json!("push"), json!(300), String::new()));
    {
        let s = x.state();
        assert!(s.push.refused.is_empty(), "the presigned URL checks out: {:?}", s.push.refused);
        assert_eq!(s.push.connects.len(), 1);
        assert_eq!(s.push.clients[0].1, "?SDK=iOS&Version=2.26.5");
        let topics: Vec<String> = s.push.subscriptions.iter().map(|(t, _)| t.clone()).collect();
        assert_eq!(
            topics,
            [
                format!("$aws/things/SBS50{STATION_SN}/shadow/name/+/update"),
                format!("$aws/events/presence/+/SBS50{STATION_SN}"),
            ]
        );
        assert!(s.push.subscriptions.iter().all(|(_, qos)| *qos == 1));
        assert_eq!(s.shadow_reads, 2, "read at start, and again once connected");
    }
    assert!(
        h.host().websockets.links.iter().all(|l| l.request().url.starts_with("wss://us-east-1.x-sense-iot.com/mqtt?"))
    );

    let reads = x.state().shadow_reads;
    let sn = SENSORS[1];
    assert_eq!(x.push_alarm(sn, 1), 1);
    h.advance(Duration::from_secs(1)).unwrap();
    let leak = h.find("binary_sensor", &format!("{sn}-leak"));
    assert_eq!(h.state(&leak).state, "on");
    // The push carried only the alarm; everything else stays as last read.
    assert_eq!(state(&h, "sensor", &format!("{sn}-battery")), "100");
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "off");
    assert_eq!(x.state().shadow_reads, reads, "no read was needed");
    assert_eq!(x.state().push.pubacks.len(), 1, "QoS 1 messages are acknowledged");
    x.push_alarm(sn, 0);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&leak).state, "off");

    // Kept alive with pings; everything is read again every five minutes, not every 30 s.
    h.advance(Duration::from_secs(4 * 60)).unwrap();
    assert!(x.state().push.pings >= 4, "{} pings", x.state().push.pings);
    assert_eq!(x.state().shadow_reads, reads);
    h.advance(Duration::from_secs(65)).unwrap();
    assert_eq!(x.state().shadow_reads, reads + 1);
    assert_eq!(x.push_sessions(), 1);
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}

#[test]
fn a_dropped_push_connection_falls_back_to_polling_and_reconnects() {
    let x = XSense::new();
    let mut h = pushed(&x);
    x.drop_push();
    x.state().push.down = true;
    h.advance(Duration::from_secs(1)).unwrap();
    let (mode, every, error) = updates(&h);
    assert_eq!((mode, every), (json!("polling"), json!(30)));
    assert!(error.contains("1006"), "{error}");
    assert_eq!(state(&h, "sensor", "connection"), "connected");

    // Polling at the configured interval still shows a leak.
    x.sensor(SENSORS[0], |d| d.alarm = 1);
    h.advance(Duration::from_secs(35)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "on");
    assert!(updates(&h).2.contains("503"), "the failed reconnect says why: {}", updates(&h).2);

    // Back after a backed-off retry, with a read to catch up on what was missed.
    x.state().push.down = false;
    x.sensor(SENSORS[0], |d| d.alarm = 0);
    h.advance(Duration::from_secs(2 * 60)).unwrap();
    assert_eq!(updates(&h), (json!("push"), json!(300), String::new()));
    assert_eq!(x.state().push.connects.len(), 2);
    assert_eq!(x.push_sessions(), 1);
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[0])), "off");
    assert_eq!(x.push_alarm(SENSORS[2], 1), 1);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[2])), "on");
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}

#[test]
fn ending_device_keys_lead_to_a_new_presigned_connection() {
    let x = XSense::new();
    let mut h = harness(&x, creds());
    h.host_mut().websockets = x.websockets();
    x.aws_keys_end_at(h.host().now() + 20 * 60_000);
    h.init().unwrap();
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(updates(&h).0, json!("push"));
    let fetches = x.state().aws_fetches;

    // X-Sense hands out new keys; the plugin reconnects with them before the old ones end.
    h.advance(Duration::from_secs(13 * 60)).unwrap();
    x.rotate_aws_keys();
    x.aws_keys_end_at(h.host().now() + 60 * 60_000);
    h.advance(Duration::from_secs(3 * 60)).unwrap();
    {
        let s = x.state();
        assert!(s.push.refused.is_empty(), "{:?}", s.push.refused);
        assert_eq!(s.push.connects.len(), 2);
        let credential = |url: &str| url.split('&').find(|p| p.starts_with("X-Amz-Credential=")).unwrap().to_string();
        assert_ne!(credential(&s.push.connects[0]), credential(&s.push.connects[1]));
        assert!(s.aws_fetches > fetches);
        assert_eq!(s.push.disconnects, 1, "the old connection was closed politely");
    }
    assert_eq!(x.push_sessions(), 1);
    assert_eq!(updates(&h).0, json!("push"));
    assert_eq!(x.push_alarm(SENSORS[2], 1), 1);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{}-leak", SENSORS[2])), "on");
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}
