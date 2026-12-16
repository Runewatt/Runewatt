use runewatt_harness::fakes::roborock::{Cloud, Device};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.60";
const DUID: &str = "4fK2bTq9xYc1Lm7RzW3a";
const KEY: &str = "abcdefghijklmnop";
const EMAIL: &str = "me@example.com";

fn robot(ver: &str) -> Device {
    Device::new(IP, DUID, KEY, ver)
}

fn by_hand(key: &str) -> Value {
    json!({
        "devices": [{ "name": "Downstairs", "device_id": DUID, "address": IP, "local_key": key }],
        "discover": false,
    })
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("roborock").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

fn sensor(h: &Harness, key: &str) -> String {
    h.find("sensor", &format!("{DUID}:{key}"))
}

fn rooms(h: &Harness, vac: &str) -> Value {
    h.attr(vac, "segments")
}

fn clean(h: &mut Harness, vac: &str, ids: &[&str], expected: Value) -> Result<Option<Value>, String> {
    h.call(
        "vacuum.clean_segments",
        &[vac],
        json!({ "segments_by_entity": { vac: ids }, "expected_segments_by_entity": { vac: expected } }),
    )
}

/// A robot entered by hand, on the 1.0 protocol: its sensors, every control and room cleaning.
#[test]
fn drives_a_robot_entered_by_hand() {
    let d = robot("1.0");
    let mut h = started(d.register(FakeNet::new()), by_hand(KEY));
    let vac = h.find("vacuum", DUID);
    assert_eq!(h.state(&vac).state, "docked");
    assert_eq!(h.attr(&vac, "battery_level"), json!(100));
    assert_eq!(h.attr(&vac, "fan_speed"), json!("balanced"));
    assert_eq!(h.attr(&vac, "fan_speed_list"), json!(["quiet", "balanced", "turbo", "max"]));
    assert_eq!(h.attr(&vac, "supported_features").as_u64().unwrap() & 16384, 16384);
    assert_eq!(rooms(&h, &vac), json!({ "16": "Room 16", "17": "Room 17", "18": "Room 18" }));
    assert_eq!(h.state(&sensor(&h, "battery")).state, "100");
    assert_eq!(h.state(&sensor(&h, "status")).state, "charging");
    assert_eq!(h.state(&sensor(&h, "error")).state, "none");
    assert_eq!(h.state(&sensor(&h, "cleaning_area")).state, "32.5");
    assert_eq!(h.state(&sensor(&h, "cleaning_time")).state, "30");
    assert_eq!(h.state(&sensor(&h, "main_brush")).state, "50");
    assert_eq!(h.attr(&sensor(&h, "main_brush"), "hours_used"), json!(150));
    assert_eq!(h.state(&sensor(&h, "side_brush")).state, "90");
    assert_eq!(h.state(&sensor(&h, "filter")).state, "0");
    assert_eq!(h.state(&sensor(&h, "sensors")).state, "97");
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "connected");
    assert_eq!(d.state().hellos, ["1.0"]);

    h.call("vacuum.start", &[&vac], json!({})).unwrap();
    assert_eq!(h.state(&vac).state, "cleaning");
    h.call("vacuum.pause", &[&vac], json!({})).unwrap();
    assert_eq!(h.state(&vac).state, "paused");
    h.call("vacuum.set_fan_speed", &[&vac], json!({ "fan_speed": "turbo" })).unwrap();
    assert_eq!(h.attr(&vac, "fan_speed"), json!("turbo"));
    h.call("vacuum.locate", &[&vac], json!({})).unwrap();
    h.call("vacuum.clean_spot", &[&vac], json!({})).unwrap();
    h.call("vacuum.stop", &[&vac], json!({})).unwrap();
    h.call("vacuum.return_to_base", &[&vac], json!({})).unwrap();
    assert_eq!(h.state(&vac).state, "returning");
    let sent: Vec<(String, Value)> = d.state().calls.into_iter().filter(|(m, _)| m != "get_status").collect();
    let sent: Vec<(&str, &Value)> = sent.iter().map(|(m, p)| (m.as_str(), p)).collect();
    let tail = &sent[sent.len() - 7..];
    assert_eq!(
        tail.iter().map(|(m, _)| *m).collect::<Vec<_>>(),
        ["app_start", "app_pause", "set_custom_mode", "find_me", "app_spot", "app_stop", "app_charge"]
    );
    assert_eq!(*tail[2].1, json!([103]));

    // Rooms: the segments, in the order chosen.
    let map = rooms(&h, &vac);
    clean(&mut h, &vac, &["18", "16"], map.clone()).unwrap();
    assert_eq!(d.state().calls.last().unwrap(), &("get_status".to_string(), json!([])));
    let seg = d.state().calls.into_iter().rfind(|(m, _)| m == "app_segment_clean").unwrap();
    assert_eq!(seg.1, json!([{ "segments": [18, 16] }]));
    assert_eq!(h.state(&sensor(&h, "status")).state, "segment_cleaning");
    // Paused, a start resumes the room clean.
    h.call("vacuum.pause", &[&vac], json!({})).unwrap();
    h.call("vacuum.start", &[&vac], json!({})).unwrap();
    assert!(d.methods().contains(&"resume_segment_clean".to_string()));

    // A call made for another room list, or naming a room twice, sends nothing.
    let before = d.state().calls.len();
    let err = clean(&mut h, &vac, &["16"], json!({ "16": "Room 16" })).unwrap_err();
    assert!(err.contains("map changed"), "{err}");
    let err = clean(&mut h, &vac, &["16", "16"], map.clone()).unwrap_err();
    assert!(err.contains("Unknown or duplicate"), "{err}");
    let err = clean(&mut h, &vac, &["42"], map).unwrap_err();
    assert!(err.contains("Unknown or duplicate"), "{err}");
    let err = h.call("vacuum.set_fan_speed", &[&vac], json!({ "fan_speed": "hurricane" })).unwrap_err();
    assert!(err.contains("fan speed"), "{err}");
    let err = h.call("vacuum.start", &[&vac], json!({ "speed": 3 })).unwrap_err();
    assert!(err.contains("nothing was sent"), "{err}");
    assert_eq!(d.state().calls.len(), before);

    // What the robot reports by itself.
    d.push(json!({ "121": 5, "122": 64, "120": 8 }));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&vac).state, "cleaning");
    assert_eq!(h.state(&sensor(&h, "battery")).state, "64");
    assert_ne!(h.state(&sensor(&h, "error")).state, "none");
    assert_eq!(h.attr(&sensor(&h, "error"), "code"), json!(8));
}

#[test]
fn robot_errors_and_missing_methods() {
    let d = robot("1.0");
    d.set(|s| {
        s.rooms = None;
        s.refuse.insert("app_start".into(), (-10007, "invalid status".into()));
    });
    let mut h = started(d.register(FakeNet::new()), by_hand(KEY));
    let vac = h.find("vacuum", DUID);
    // No room list: no room cleaning.
    assert_eq!(h.attr(&vac, "supported_features").as_u64().unwrap() & 16384, 0);
    assert_eq!(h.attr(&vac, "segments"), Value::Null);
    let err = h.call("vacuum.start", &[&vac], json!({})).unwrap_err();
    assert!(err.contains("can't do that in its current state"), "{err}");
    d.set(|s| {
        s.refuse.insert("find_me".into(), (-1, "busy".into()));
    });
    let err = h.call("vacuum.locate", &[&vac], json!({})).unwrap_err();
    assert!(err.contains("busy (error -1)"), "{err}");
    // An error doesn't drop the connection.
    assert_eq!(d.state().connections, 1);
    assert_eq!(h.state(&vac).state, "docked");

    // Off the network: unavailable, then back by itself.
    d.set(|s| s.offline = true);
    h.advance(Duration::from_secs(16)).unwrap();
    assert_eq!(h.state(&vac).state, "unavailable");
    let err = h.call("vacuum.start", &[&vac], json!({})).unwrap_err();
    assert!(err.contains("isn't connected"), "{err}");
    d.set(|s| s.offline = false);
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&vac).state, "docked");
}

#[test]
fn a_wrong_key_is_named() {
    let d = robot("1.0");
    let h = started(d.register(FakeNet::new()), by_hand("ponmlkjihgfedcba"));
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "unavailable");
    let why = h.attr(&conn, "error").as_str().unwrap().to_string();
    assert!(why.contains("check its local key"), "{why}");
    // It took the hello but couldn't read the request.
    assert!(d.state().unreadable >= 1);
    assert!(d.state().calls.is_empty());
    assert_eq!(h.state(&h.find("vacuum", DUID)).state, "unavailable");
    assert!(logged(&h, "Downstairs"), "{:?}", h.host().logs);
}

/// An L01 robot heard on the network: the 1.0 hello goes unanswered, L01 is used.
#[test]
fn finds_an_l01_robot_by_its_broadcast() {
    let d = robot("L01");
    let config = json!({ "devices": [{ "name": "Upstairs", "device_id": DUID, "local_key": KEY }] });
    let mut h = started(d.register(FakeNet::new()), config);
    let vac = h.find("vacuum", DUID);
    assert_eq!(h.state(&vac).state, "docked");
    assert_eq!(d.state().hellos, ["1.0", "L01"]);
    assert_eq!(d.state().connections, 2);
    h.call("vacuum.start", &[&vac], json!({})).unwrap();
    assert_eq!(h.state(&vac).state, "cleaning");
    // A quiet connection is kept up with pings.
    h.advance(Duration::from_secs(12)).unwrap();
    assert!(d.state().pings >= 1);
    assert_eq!(d.state().connections, 2);

    // Without settings, robots heard are listed in the status.
    let d = robot("1.0");
    let h = started(d.register(FakeNet::new()), json!({}));
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "needs_setup");
    let text = h.attr(&conn, "error").as_str().unwrap().to_string();
    assert!(text.contains(&format!("{DUID} at {IP}")), "{text}");
}

fn account() -> (Device, Cloud) {
    let d = robot("1.0");
    let c = Cloud::new(EMAIL).with_robot(&d, "Downstairs");
    (d, c)
}

#[test]
fn signs_in_with_the_emailed_code() {
    let (d, c) = account();
    let net = c.register(d.register(FakeNet::new()));
    let mut h = started(net, json!({ "email": EMAIL }));
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "needs_setup");

    h.call("roborock.send_code", &[], json!({})).unwrap();
    assert_eq!(c.state().codes_sent, 1);
    assert_eq!(h.state(&conn).state, "needs_pairing");

    // The wrong code: refused, and it says what to do.
    h.reconfigure(json!({ "email": EMAIL, "code": "000000" })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(c.state().sign_ins, 0);
    assert!(logged(&h, "didn't accept the emailed code"), "{:?}", h.host().logs);

    let code = c.state().code.unwrap();
    h.reconfigure(json!({ "email": EMAIL, "code": code })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(c.state().sign_ins, 1);
    assert_eq!(c.state().home_reads, 1);
    assert_eq!(c.state().bad_signatures, 0);
    let vac = h.find("vacuum", DUID);
    assert_eq!(h.state(&vac).state, "docked");
    assert_eq!(h.state(&conn).state, "connected");
    // Room names from the account.
    assert_eq!(rooms(&h, &vac), json!({ "16": "Kitchen", "17": "Hall", "18": "Room 18" }));

    // The session is kept: a restart doesn't sign in again.
    h.restart().unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(c.state().sign_ins, 1);
    assert_eq!(h.state(&vac).state, "docked");

    // A run-out session asks for a new code.
    c.set(|s| s.expired = true);
    let err = h.call("roborock.refresh_devices", &[], json!({})).unwrap_err();
    assert!(err.contains("has run out"), "{err}");
}

#[test]
fn account_mistakes() {
    let (d, c) = account();
    let net = c.register(d.register(FakeNet::new()));
    let mut h = started(net, json!({ "email": "nobody@example.com" }));
    let err = h.call("roborock.send_code", &[], json!({})).unwrap_err();
    assert!(err.contains("No Roborock server knows this email"), "{err}");
    assert_eq!(c.state().codes_sent, 0);
    // No code saved yet.
    h.reconfigure(json!({ "email": EMAIL })).unwrap();
    let err = h.call("roborock.sign_in", &[], json!({})).unwrap_err();
    assert!(err.contains("Choose Send code"), "{err}");
    let err = h.call("roborock.refresh_devices", &[], json!({})).unwrap_err();
    assert!(err.contains("Sign in to the Roborock account first"), "{err}");
    let err = h.call("roborock.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("no robots yet"), "{err}");
}

/// Added to the app again, a robot has a new key: the account gives it.
#[test]
fn a_robot_added_again_gets_its_new_key() {
    let (d, c) = account();
    let net = c.register(d.register(FakeNet::new()));
    let mut h = started(net, json!({ "email": EMAIL }));
    h.call("roborock.send_code", &[], json!({})).unwrap();
    let code = c.state().code.unwrap();
    h.reconfigure(json!({ "email": EMAIL, "code": code })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    let vac = h.find("vacuum", DUID);
    assert_eq!(h.state(&vac).state, "docked");

    d.set(|s| {
        s.key = "qrstuvwxyzabcdef".into();
        s.offline = true;
    });
    c.set(|s| s.devices[0]["localKey"] = json!("qrstuvwxyzabcdef"));
    h.advance(Duration::from_secs(16)).unwrap();
    assert_eq!(h.state(&vac).state, "unavailable");
    d.set(|s| s.offline = false);
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(c.state().home_reads, 2);
    assert_eq!(h.state(&vac).state, "docked");
}
