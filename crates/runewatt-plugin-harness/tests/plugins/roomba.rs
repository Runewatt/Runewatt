use runewatt_harness::fakes::roomba::{Cloud, Robot};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.70";
const BLID: &str = "3115850251687850";
const PASSWORD: &str = ":1:1486937829:gOizXpQ4lcdSoD1i";
const PMAP: &str = "Kd7aVnUQmYbZ3CFzDZ5Ksw";
const EMAIL: &str = "me@example.com";

fn by_hand(password: &str) -> Value {
    json!({
        "robots": [{ "name": "Rosie", "address": IP, "blid": BLID, "password": password }],
        "discover": false,
    })
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("roomba").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

fn sensor(h: &Harness, key: &str) -> String {
    h.find("sensor", &format!("{BLID}:{key}"))
}

fn conn_error(h: &Harness) -> String {
    h.attr(&h.find("sensor", "connection"), "error").as_str().unwrap_or("").to_string()
}

fn clean(h: &mut Harness, vac: &str, ids: &[&str], expected: Value) -> Result<Option<Value>, String> {
    h.call(
        "vacuum.clean_segments",
        &[vac],
        json!({ "segments_by_entity": { vac: ids }, "expected_segments_by_entity": { vac: expected } }),
    )
}

/// Found on the network, the password read while Home is held, then connected.
#[test]
fn gets_the_password_from_the_robot() {
    let r = Robot::new(IP, BLID, PASSWORD);
    let mut h = started(r.register(FakeNet::new()), json!({}));
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "needs_setup");
    let text = h.attr(&conn, "error").as_str().unwrap().to_string();
    assert!(text.contains(&format!("Waiting for a password: Rosie at {IP}")), "{text}");

    // Not in pairing mode: no password, and it says what to do.
    let err = h.call("roomba.get_password", &[], json!({})).unwrap_err();
    assert!(err.contains("hold its Home button"), "{err}");
    assert_eq!(r.state().password_requests, 1);
    assert!(r.state().sign_ins.is_empty());

    r.set(|s| s.pairing = true);
    let got = h.call("roomba.get_password", &[], json!({})).unwrap().unwrap();
    assert_eq!(got["got"], json!(["Rosie"]));
    r.set(|s| s.pairing = false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(r.state().sign_ins, [(BLID.to_string(), BLID.to_string(), true)]);
    assert_eq!(r.state().subscriptions, ["#"]);
    assert_eq!(r.state().plain_connections, 0);
    assert_eq!(h.state(&conn).state, "connected");

    let vac = h.find("vacuum", BLID);
    assert_eq!(h.state(&vac).state, "docked");
    assert_eq!(h.attr(&vac, "battery_level"), json!(90));
    assert_eq!(h.attr(&vac, "fan_speed"), json!("eco"));
    assert_eq!(h.attr(&vac, "fan_speed_list"), json!(["automatic", "eco", "performance"]));
    assert_eq!(h.attr(&vac, "supported_features").as_u64().unwrap() & 16384, 0);
    assert_eq!(h.state(&sensor(&h, "battery")).state, "90");
    assert_eq!(h.state(&sensor(&h, "status")).state, "charging");
    assert_eq!(h.state(&sensor(&h, "error")).state, "none");
    assert_eq!(h.state(&sensor(&h, "mission_time")).state, "0");
    assert_eq!(h.state(&sensor(&h, "mission_area")).state, "0.0");
    assert_eq!(h.state(&sensor(&h, "cleaning_hours")).state, "120.5");
    assert_eq!(h.state(&sensor(&h, "missions")).state, "41");
    let bin = h.find("binary_sensor", &format!("{BLID}:bin_full"));
    assert_eq!(h.state(&bin).state, "off");

    // The password is kept: a restart connects without asking again.
    h.restart().unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&vac).state, "docked");
    assert_eq!(r.state().password_requests, 2);
    assert_eq!(r.state().sign_ins.len(), 2);
}

#[test]
fn controls_and_reports() {
    let r = Robot::new(IP, BLID, PASSWORD);
    let mut h = started(r.register(FakeNet::new()), by_hand(PASSWORD));
    let vac = h.find("vacuum", BLID);
    assert_eq!(h.state(&vac).state, "docked");
    let step = |h: &mut Harness| h.advance(Duration::from_secs(1)).unwrap();

    h.call("vacuum.start", &[&vac], json!({})).unwrap();
    step(&mut h);
    assert_eq!(h.state(&vac).state, "cleaning");
    h.call("vacuum.pause", &[&vac], json!({})).unwrap();
    step(&mut h);
    assert_eq!(h.state(&vac).state, "paused");
    h.call("vacuum.start", &[&vac], json!({})).unwrap();
    step(&mut h);
    assert_eq!(h.state(&vac).state, "cleaning");
    // Sent home while cleaning: paused first, then docked.
    h.call("vacuum.return_to_base", &[&vac], json!({})).unwrap();
    step(&mut h);
    assert_eq!(h.state(&vac).state, "paused");
    assert_eq!(r.command_names().last().map(String::as_str), Some("pause"));
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(h.state(&vac).state, "returning");
    h.call("vacuum.locate", &[&vac], json!({})).unwrap();
    h.call("vacuum.stop", &[&vac], json!({})).unwrap();
    assert_eq!(r.command_names(), ["start", "pause", "resume", "pause", "dock", "find", "stop"]);
    let first = &r.state().commands[0];
    assert_eq!(first["initiator"], json!("localApp"));
    assert!(first["time"].is_u64());

    // Suction: both settings together.
    h.call("vacuum.set_fan_speed", &[&vac], json!({ "fan_speed": "performance" })).unwrap();
    step(&mut h);
    assert_eq!(r.state().deltas, [json!({ "state": { "carpetBoost": false, "vacHigh": true } })]);
    assert_eq!(h.attr(&vac, "fan_speed"), json!("performance"));
    let err = h.call("vacuum.set_fan_speed", &[&vac], json!({ "fan_speed": "max" })).unwrap_err();
    assert!(err.contains("fan speed"), "{err}");
    let err = h.call("vacuum.clean_spot", &[&vac], json!({})).unwrap_err();
    assert!(err.contains("don't support"), "{err}");
    let err = h.call("vacuum.pause", &[&vac], json!({ "speed": 1 })).unwrap_err();
    assert!(err.contains("nothing was sent"), "{err}");
    let err = clean(&mut h, &vac, &["1"], json!({ "1": "Room 1" })).unwrap_err();
    assert!(err.contains("map changed"), "{err}");
    assert_eq!(r.state().commands.len(), 7);

    // What the robot reports, acknowledged when it asks.
    r.set(|s| s.qos1 = true);
    r.report(json!({ "bin": { "full": true }, "batPct": 55 }));
    r.report(json!({ "cleanMissionStatus": { "phase": "stuck", "error": 17, "notReady": 0 } }));
    step(&mut h);
    assert_eq!(h.state(&h.find("binary_sensor", &format!("{BLID}:bin_full"))).state, "on");
    assert_eq!(h.state(&sensor(&h, "battery")).state, "55");
    assert_eq!(h.state(&vac).state, "error");
    assert_eq!(h.state(&sensor(&h, "error")).state, "stuck");
    assert_eq!(h.attr(&sensor(&h, "error"), "code"), json!(17));
    assert_eq!(r.state().pubacks.len(), 2);

    // A quiet connection is kept up.
    h.advance(Duration::from_secs(31)).unwrap();
    assert!(r.state().pings >= 1);
    assert_eq!(r.state().connections, 1);

    // Off the network: unavailable, then back by itself.
    r.set(|s| s.offline = true);
    h.advance(Duration::from_secs(50)).unwrap();
    assert_eq!(h.state(&vac).state, "unavailable");
    let err = h.call("vacuum.start", &[&vac], json!({})).unwrap_err();
    assert!(err.contains("isn't connected"), "{err}");
    r.set(|s| s.offline = false);
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&vac).state, "error");
}

#[test]
fn rooms_learned_from_the_app() {
    let r = Robot::new(IP, BLID, PASSWORD);
    let mut h = started(r.register(FakeNet::new()), by_hand(PASSWORD));
    let vac = h.find("vacuum", BLID);
    let room_clean = |regions: Value| {
        json!({ "lastCommand": {
            "command": "start", "initiator": "rmtApp", "ordered": 1, "pmap_id": PMAP,
            "regions": regions, "user_pmapv_id": "201101T120000",
        }})
    };
    r.report(room_clean(json!([{ "region_id": "5", "type": "rid" }, { "region_id": "2", "type": "zid" }])));
    h.advance(Duration::from_secs(1)).unwrap();
    let map = h.attr(&vac, "segments");
    assert_eq!(map, json!({ "1": "Room 5", "2": "Zone 2" }));
    assert_eq!(h.attr(&vac, "supported_features").as_u64().unwrap() & 16384, 16384);

    clean(&mut h, &vac, &["2", "1"], map.clone()).unwrap();
    let cmd = r.state().commands.last().unwrap().clone();
    assert_eq!(cmd["command"], json!("start"));
    assert_eq!(cmd["ordered"], json!(1));
    assert_eq!(cmd["pmap_id"], json!(PMAP));
    assert_eq!(cmd["user_pmapv_id"], json!("201101T120000"));
    assert_eq!(cmd["regions"], json!([{ "region_id": "2", "type": "zid" }, { "region_id": "5", "type": "rid" }]));
    let err = clean(&mut h, &vac, &["1", "1"], map.clone()).unwrap_err();
    assert!(err.contains("Unknown or duplicate"), "{err}");
    let err = clean(&mut h, &vac, &["9"], map.clone()).unwrap_err();
    assert!(err.contains("Unknown or duplicate"), "{err}");
    assert_eq!(r.state().commands.len(), 1);

    // A new room changes the list: assignments for the old one are refused.
    r.report(room_clean(json!([{ "region_id": "7", "type": "rid" }])));
    h.advance(Duration::from_secs(1)).unwrap();
    let bigger = h.attr(&vac, "segments");
    assert_eq!(bigger["3"], json!("Room 7"));
    let err = clean(&mut h, &vac, &["1"], map).unwrap_err();
    assert!(err.contains("map changed"), "{err}");

    // Kept across a restart.
    h.restart().unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&vac, "segments"), bigger);

    // The map is gone from the robot: so are its rooms.
    r.report(json!({ "pmaps": [{ "aNewMapId": "201201T000000" }] }));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&vac, "segments"), Value::Null);
    assert_eq!(h.attr(&vac, "supported_features").as_u64().unwrap() & 16384, 0);
}

#[test]
fn wrong_password_and_a_busy_robot() {
    let r = Robot::new(IP, BLID, PASSWORD);
    let mut h = started(r.register(FakeNet::new()), by_hand("not-the-password"));
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "unavailable");
    assert!(conn_error(&h).contains("refused the password"), "{}", conn_error(&h));
    assert_eq!(r.state().sign_ins, [(BLID.to_string(), BLID.to_string(), false)]);
    // Not hammered: tried again only after a long wait.
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(r.state().sign_ins.len(), 1);
    let err = h.call("roomba.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("refused the password"), "{err}");
    assert_eq!(r.state().sign_ins.len(), 2);

    // Another app connected locally: it says so.
    let r = Robot::new(IP, BLID, PASSWORD);
    r.set(|s| s.busy = true);
    let mut h = started(r.register(FakeNet::new()), by_hand(PASSWORD));
    assert!(conn_error(&h).contains("another app may be connected"), "{}", conn_error(&h));
    r.set(|s| s.busy = false);
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    assert!(logged(&h, "Rosie connected"), "{:?}", h.host().logs);
}

fn account() -> Value {
    json!({ "cloud_email": EMAIL, "cloud_password": "hunter22", "cloud_country": "de" })
}

/// A robot that keeps its password in the cloud: read from the account.
#[test]
fn cloud_only_robots_use_the_account() {
    let r = Robot::new(IP, BLID, PASSWORD);
    r.set(|s| s.cloud_only = true);
    let c = Cloud::new(EMAIL, "hunter22").with_robot(&r);
    let mut h = started(c.register(r.register(FakeNet::new())), json!({}));
    let err = h.call("roomba.get_password", &[], json!({})).unwrap_err();
    assert!(err.contains("only gives its password through the iRobot account"), "{err}");

    // Saving the account reads it.
    assert!(!h.reconfigure(account()).unwrap());
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(c.state().sign_ins, 1);
    assert_eq!(c.state().logins, 1);
    assert_eq!(c.state().countries, ["DE"]);
    let vac = h.find("vacuum", BLID);
    assert_eq!(h.state(&vac).state, "docked");
    assert_eq!(r.state().sign_ins, [(BLID.to_string(), BLID.to_string(), true)]);

    // Kept: a restart doesn't sign in again.
    h.restart().unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(c.state().sign_ins, 1);
    assert_eq!(h.state(&vac).state, "docked");
    let again = h.call("roomba.read_account", &[], json!({})).unwrap().unwrap();
    assert_eq!(again["robots"], json!(["Rosie"]));
    assert_eq!(c.state().sign_ins, 2);
}

#[test]
fn account_mistakes() {
    let r = Robot::new(IP, BLID, PASSWORD);
    let c = Cloud::new(EMAIL, "hunter22").with_robot(&r);
    let mut h =
        started(c.register(r.register(FakeNet::new())), json!({ "cloud_email": EMAIL, "cloud_password": "wrong" }));
    assert!(conn_error(&h).contains("refused the email or password"), "{}", conn_error(&h));
    assert_eq!(c.state().logins, 0);
    c.set(|s| s.locked = true);
    let err = h.call("roomba.read_account", &[], json!({})).unwrap_err();
    assert!(err.contains("locked"), "{err}");
    let err = h.call("roomba.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("no robots with a password yet"), "{err}");
}

/// Robots entered by address are asked directly, without broadcasts.
#[test]
fn robots_by_address_without_broadcasts() {
    let r = Robot::new(IP, BLID, PASSWORD);
    let net = r.register(FakeNet::new());
    let udp = net.udp_handle();
    r.set(|s| s.pairing = true);
    let mut h = started(net, json!({ "robots": [{ "name": "Kitchen robot", "address": IP }], "discover": false }));
    let got = h.call("roomba.get_password", &[], json!({})).unwrap().unwrap();
    assert_eq!(got["got"], json!(["Kitchen robot"]));
    h.advance(Duration::from_secs(1)).unwrap();
    let vac = h.find("vacuum", BLID);
    assert_eq!(h.state(&vac).state, "docked");
    assert_eq!(r.state().sign_ins.len(), 1);
    assert!(udp.sent().iter().all(|(ip, _, _)| ip.to_string() == IP), "{:?}", udp.sent());
}
