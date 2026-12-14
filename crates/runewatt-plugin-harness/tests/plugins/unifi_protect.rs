//! Protocol fixtures based on the official UniFi Protect 7.2.105 Integration API schema.
//! These are not a live-console certification.
use runewatt_harness::fakes::unifi_protect::{
    BULLET, CHIME, DOORBELL, KEY, LIGHT, NVR, PASSWORD, Protect, SENSOR, UPDATES, USERNAME,
};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.8";

fn config() -> Value {
    json!({ "host": IP, "api_key": KEY })
}

/// A local account from UniFi Protect > People instead of a key.
fn account() -> Value {
    json!({ "host": IP, "username": USERNAME, "password": PASSWORD })
}

fn net(p: &Protect) -> FakeNet {
    let mut n = p.register(FakeNet::new(), IP).cert(&format!("{IP}:443"), &"22".repeat(32));
    n.required_trust.insert(IP.into(), |t| matches!(t, Trust::TrustOnFirstUse));
    n
}

fn start(p: &Protect, cfg: Value) -> Harness {
    let mut h = Harness::new("unifi-protect").config(cfg).net(net(p)).build().unwrap();
    h.init().unwrap();
    h
}

/// Started, with both live streams open (the console refuses upgrades without the key).
fn live(p: &Protect) -> Harness {
    let mut h = start(p, config());
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(p.state().opened, [1, 1]);
    assert_eq!(p.state().refused, 0);
    h
}

fn state(h: &Harness, domain: &str, uid: &str) -> String {
    h.state(&h.find(domain, uid)).state.clone()
}

fn status(h: &Harness) -> String {
    state(h, "sensor", "connection")
}

fn now(h: &Harness) -> u64 {
    h.host().clock_ms
}

fn triggers(h: &Harness) -> Vec<(String, String, String)> {
    h.host()
        .fired
        .iter()
        .filter(|(t, d)| t == "unifi_protect_event" && d["device_trigger"] == true)
        .map(|(_, d)| {
            let s = |k: &str| d[k].as_str().unwrap_or_default().to_owned();
            (s("entity_id"), s("type"), s("subtype"))
        })
        .collect()
}

#[test]
fn cameras_lights_sensors_and_chimes_become_devices_and_entities() {
    let p = Protect::new();
    let h = start(&p, config());
    assert_eq!(status(&h), "connected");
    let s = h.find("sensor", "connection");
    assert_eq!(h.attr(&s, "version"), json!("6.1.79"));
    assert_eq!(h.attr(&s, "cameras"), json!(2));

    let door = h.find("camera", DOORBELL);
    assert_eq!(h.state(&door).state, "idle");
    assert_eq!(h.attr(&door, "supported_features"), json!(2));
    let rec = &h.host().entities[&door];
    assert_eq!(rec.device_identifiers, [format!("unifi_protect:{DOORBELL}")]);
    assert!(rec.device_connections.contains(&("mac".into(), "f4:e2:c6:71:9d:54".into())));
    assert_eq!(state(&h, "camera", &format!("{DOORBELL}:package_camera")), "idle");
    assert_eq!(state(&h, "binary_sensor", &format!("{DOORBELL}:motion")), "off");
    assert_eq!(state(&h, "binary_sensor", &format!("{DOORBELL}:person")), "off");
    assert_eq!(state(&h, "binary_sensor", &format!("{DOORBELL}:ring")), "off");
    assert_eq!(state(&h, "binary_sensor", &format!("{DOORBELL}:connected")), "on");
    let bell = h.find("event", &format!("{DOORBELL}:doorbell"));
    assert_eq!(h.state(&bell).state, "unknown");
    assert_eq!(
        h.attr(&bell, "device_triggers"),
        json!([{"domain": "unifi_protect", "type": "pressed", "subtype": "doorbell"}])
    );
    assert_eq!(h.attr(&bell, "event_types"), json!(["ring"]));
    let seen = h.find("event", &format!("{DOORBELL}:detection"));
    assert_eq!(h.attr(&seen, "event_types"), json!(["motion", "person", "package"]));

    // The bullet camera has no doorbell or package camera, and its own detections.
    let ids = h.entity_ids();
    assert!(!h.host().entities.values().any(|e| e.unique_id == format!("{BULLET}:doorbell")), "{ids:?}");
    assert!(!h.host().entities.values().any(|e| e.unique_id == format!("{BULLET}:package_camera")));
    assert_eq!(state(&h, "binary_sensor", &format!("{BULLET}:vehicle")), "off");
    assert_eq!(state(&h, "binary_sensor", &format!("{BULLET}:animal")), "off");

    assert_eq!(state(&h, "binary_sensor", &format!("{LIGHT}:light")), "off");
    assert_eq!(state(&h, "binary_sensor", &format!("{LIGHT}:motion")), "off");
    let opening = h.find("binary_sensor", &format!("{SENSOR}:opening"));
    assert_eq!(h.state(&opening).state, "off");
    assert_eq!(h.host().entities[&opening].device_class.as_deref(), Some("door"));
    assert_eq!(state(&h, "sensor", &format!("{SENSOR}:temperature")), "21.3");
    assert_eq!(state(&h, "sensor", &format!("{SENSOR}:humidity")), "41.5");
    assert_eq!(state(&h, "sensor", &format!("{SENSOR}:light")), "12");
    assert_eq!(state(&h, "sensor", &format!("{SENSOR}:battery")), "78");
    assert_eq!(state(&h, "binary_sensor", &format!("{CHIME}:connected")), "on");
    assert_eq!(state(&h, "sensor", &format!("{NVR}:arm_mode")), "disabled");
    // The console's own device joins UniFi Network's by its address; cameras hang off it.
    let nvr = &h.host().entities[&h.find("sensor", &format!("{NVR}:arm_mode"))];
    assert!(nvr.device_connections.contains(&("ip".into(), IP.into())));

    let reqs = p.state().requests.clone();
    assert!(reqs.iter().all(|r| r.method == "GET" && r.header("X-API-Key") == Some(KEY)));
    assert!(reqs.iter().all(|r| r.path.starts_with("/proxy/protect/integration/v1/")));
}

#[test]
fn live_video_uses_the_cameras_rtsp_alias_and_snapshots_send_the_key() {
    let p = Protect::new();
    let mut h = start(&p, config());
    let door = h.find("camera", DOORBELL);
    let a = h.call("camera.stream_source", &[&door], json!({})).unwrap().unwrap();
    // The stream wasn't on: the plugin turned on the one quality it needs.
    assert_eq!(a["stream_url"], format!("rtsp://{IP}:7447/0401high"));
    assert_eq!(a["snapshot_url"], format!("https://{IP}/proxy/protect/integration/v1/cameras/{DOORBELL}/snapshot"));
    assert_eq!(a["snapshot_headers"], json!({"X-API-Key": KEY}));
    assert_eq!(p.state().streams[DOORBELL].keys().collect::<Vec<_>>(), ["high"]);

    // Once on, it's only read.
    let posts = || p.state().requests.iter().filter(|r| r.method == "POST").count();
    assert_eq!(posts(), 1);
    h.call("camera.stream_source", &[&door], json!({})).unwrap();
    assert_eq!(posts(), 1);

    let package = h.find("camera", &format!("{DOORBELL}:package_camera"));
    let a = h.call("camera.stream_source", &[&package], json!({})).unwrap().unwrap();
    assert_eq!(a["stream_url"], format!("rtsp://{IP}:7447/0401package"));
    assert!(a["snapshot_url"].as_str().unwrap().ends_with("/snapshot?channel=package"));

    // Not allowed to turn streams on: pictures only, and nothing changed on the console.
    let mut cfg = config();
    cfg["turn_on_streams"] = json!(false);
    cfg["stream_quality"] = json!("low");
    h.reconfigure(cfg).unwrap();
    let bullet = h.find("camera", BULLET);
    let a = h.call("camera.stream_source", &[&bullet], json!({})).unwrap().unwrap();
    assert!(a.get("stream_url").is_none(), "{a}");
    assert!(a["snapshot_url"].is_string());
    assert_eq!(posts(), 2);

    // An offline camera has nothing to give.
    p.state().cameras[1]["state"] = json!("DISCONNECTED");
    h.call("unifi_protect.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&bullet).state, "unavailable");
    assert!(h.call("camera.stream_source", &[&bullet], json!({})).is_err());
}

#[test]
fn doorbell_rings_fire_a_device_trigger_and_show_briefly() {
    let p = Protect::new();
    let mut h = live(&p);
    let t = now(&h);
    p.event(
        "add",
        json!({"id": "ev1", "modelKey": "event", "type": "ring", "start": t, "end": null, "device": DOORBELL}),
    );
    h.advance(Duration::from_secs(1)).unwrap();
    let bell = h.find("event", &format!("{DOORBELL}:doorbell"));
    assert!(h.state(&bell).state.starts_with("2026-01-01T"), "{}", h.state(&bell).state);
    assert_eq!(h.attr(&bell, "event_type"), json!("ring"));
    assert_eq!(triggers(&h), [(bell.clone(), "pressed".into(), "doorbell".into())]);
    assert_eq!(state(&h, "binary_sensor", &format!("{DOORBELL}:ring")), "on");

    // Protect closing the ring neither fires again nor holds the ring on.
    p.event(
        "update",
        json!({"id": "ev1", "modelKey": "event", "type": "ring", "start": t, "end": t + 1000, "device": DOORBELL}),
    );
    h.advance(Duration::from_secs(11)).unwrap();
    assert_eq!(triggers(&h).len(), 1);
    assert_eq!(state(&h, "binary_sensor", &format!("{DOORBELL}:ring")), "off");

    // A ring from long ago (a reconnect's catch-up) doesn't fire.
    p.event("add", json!({"id": "old", "modelKey": "event", "type": "ring", "start": t - 3_600_000, "end": null, "device": DOORBELL}));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(triggers(&h).len(), 1);
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}

#[test]
fn a_camera_that_rings_gains_a_doorbell() {
    let p = Protect::new();
    let mut h = live(&p);
    assert!(!h.host().entities.values().any(|e| e.unique_id == format!("{BULLET}:doorbell")));
    p.event("add", json!({"id": "r", "modelKey": "event", "type": "ring", "start": now(&h), "device": BULLET}));
    h.advance(Duration::from_secs(1)).unwrap();
    let bell = h.find("event", &format!("{BULLET}:doorbell"));
    assert_eq!(triggers(&h), [(bell, "pressed".into(), "doorbell".into())]);
    // Remembered across restarts, before the console answers.
    p.state().failure = Some(503);
    h.restart().unwrap();
    assert_eq!(state(&h, "event", &format!("{BULLET}:doorbell")), "unavailable");
}

#[test]
fn motion_and_smart_detections_follow_protects_events() {
    let p = Protect::new();
    let mut h = live(&p);
    let t = now(&h);
    let motion = h.find("binary_sensor", &format!("{BULLET}:motion"));
    let person = h.find("binary_sensor", &format!("{BULLET}:person"));
    let vehicle = h.find("binary_sensor", &format!("{BULLET}:vehicle"));
    let seen = h.find("event", &format!("{BULLET}:detection"));

    p.event(
        "add",
        json!({"id": "m1", "modelKey": "event", "type": "motion", "start": t, "end": null, "device": BULLET}),
    );
    p.event(
        "add",
        json!({"id": "s1", "modelKey": "event", "type": "smartDetectZone", "start": t, "end": null,
        "device": BULLET, "smartDetectTypes": ["person"]}),
    );
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&motion).state, "on");
    assert_eq!(h.state(&person).state, "on");
    assert_eq!(h.state(&vehicle).state, "off");
    assert_eq!(h.attr(&seen, "event_type"), json!("person"));
    let detected = |s: &str| (seen.clone(), "detected".to_owned(), s.to_owned());
    assert_eq!(triggers(&h), [detected("motion"), detected("person")]);

    // The detection grows a vehicle (fired once), then everything ends.
    p.event(
        "update",
        json!({"id": "s1", "modelKey": "event", "type": "smartDetectZone", "start": t, "end": null,
        "device": BULLET, "smartDetectTypes": ["person", "vehicle", "licensePlate"]}),
    );
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&vehicle).state, "on");
    assert_eq!(triggers(&h), [detected("motion"), detected("person"), detected("vehicle")]);
    p.event(
        "update",
        json!({"id": "m1", "modelKey": "event", "type": "motion", "start": t, "end": t + 4000, "device": BULLET}),
    );
    p.event(
        "update",
        json!({"id": "s1", "modelKey": "event", "type": "smartDetectZone", "start": t, "end": t + 4000,
        "device": BULLET, "smartDetectTypes": ["person", "vehicle"]}),
    );
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&motion).state, "off");
    assert_eq!(h.state(&person).state, "off");
    assert_eq!(h.state(&vehicle).state, "off");
    assert_eq!(triggers(&h).len(), 3);

    // An event Protect never ends lapses; detections a camera doesn't do are ignored.
    p.event(
        "add",
        json!({"id": "m2", "modelKey": "event", "type": "motion", "start": now(&h), "end": null, "device": BULLET}),
    );
    p.event(
        "add",
        json!({"id": "s2", "modelKey": "event", "type": "smartDetectZone", "start": now(&h), "end": null,
        "device": BULLET, "smartDetectTypes": ["package"]}),
    );
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&motion).state, "on");
    assert_eq!(triggers(&h).len(), 4);
    h.advance(Duration::from_secs(11 * 60)).unwrap();
    assert_eq!(h.state(&motion).state, "off");
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}

#[test]
fn device_changes_arrive_live() {
    let p = Protect::new();
    let mut h = live(&p);
    p.device("update", json!({"id": SENSOR, "modelKey": "sensor", "isOpened": true}));
    p.device("update", json!({"id": LIGHT, "modelKey": "light", "isLightOn": true, "isPirMotionDetected": true}));
    p.device("update", json!({"id": BULLET, "modelKey": "camera", "state": "DISCONNECTED"}));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{SENSOR}:opening")), "on");
    assert_eq!(state(&h, "binary_sensor", &format!("{LIGHT}:light")), "on");
    assert_eq!(state(&h, "binary_sensor", &format!("{LIGHT}:motion")), "on");
    assert_eq!(state(&h, "camera", BULLET), "unavailable");
    assert_eq!(state(&h, "binary_sensor", &format!("{BULLET}:connected")), "off");

    // A new camera and a removed light.
    let added = Protect::camera("66b2f1a8004c5e03e4000409", "Backyard", "UVC G4 Instant", "7483C28F0E09", false, &[]);
    p.device("add", added);
    p.device("remove", json!({"id": LIGHT, "modelKey": "light"}));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(state(&h, "camera", "66b2f1a8004c5e03e4000409"), "idle");
    assert!(!h.host().entities.values().any(|e| e.unique_id.starts_with(LIGHT)));
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}

#[test]
fn live_streams_reopen_after_a_hangup() {
    let p = Protect::new();
    let mut h = live(&p);
    let sensor = h.find("sensor", "connection");
    assert_eq!(h.attr(&sensor, "live_updates"), json!(true));
    p.state().hangup = true;
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&sensor, "live_updates"), json!(false));
    p.state().hangup = false;
    h.advance(Duration::from_secs(6)).unwrap();
    assert_eq!(p.state().opened, [2, 2]);
    assert_eq!(h.attr(&sensor, "live_updates"), json!(true));
    p.device("update", json!({"id": SENSOR, "modelKey": "sensor", "isOpened": true}));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{SENSOR}:opening")), "on");
}

#[test]
fn wrong_keys_and_consoles_without_protect_say_so() {
    let p = Protect::new();
    p.state().key = "other".into();
    let mut h = start(&p, config());
    // A refused key is for the owner to fix: setup asks for it.
    assert_eq!(status(&h), "needs_setup");
    let error = h.attr(&h.find("sensor", "connection"), "error").as_str().unwrap().to_owned();
    assert!(error.starts_with("UniFi Protect rejected the API key"), "{error}");
    assert!(!error.contains(KEY));
    // No live streams while the key is refused.
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(p.state().opened, [0, 0]);

    let q = Protect::new();
    q.state().not_protect = true;
    let h = start(&q, config());
    let error = h.attr(&h.find("sensor", "connection"), "error").as_str().unwrap().to_owned();
    assert!(error.contains("doesn't run UniFi Protect"), "{error}");
}

#[test]
fn outages_keep_entities_until_a_full_read_shows_them_gone() {
    let p = Protect::new();
    let mut h = live(&p);
    let bullet = h.find("camera", BULLET);
    p.state().failure = Some(503);
    let err = h.call("unifi_protect.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("isn't ready"), "{err}");
    assert_eq!(h.state(&bullet).state, "unavailable");
    h.restart().unwrap();
    assert_eq!(h.state(&bullet).state, "unavailable");

    p.state().failure = None;
    p.state().cameras.remove(1);
    h.call("unifi_protect.test_connection", &[], json!({})).unwrap();
    assert!(!h.entity_ids().contains(&bullet));
    assert!(!h.host().entities.values().any(|e| e.unique_id.starts_with(BULLET)));
    assert_eq!(state(&h, "camera", DOORBELL), "idle");
}

#[test]
fn setup_needs_a_key_and_a_plain_address() {
    let p = Protect::new();
    for bad in [json!({"host": "https://192.168.1.8/", "api_key": KEY}), json!({"host": IP, "api_key": "has space"})] {
        let mut h = Harness::new("unifi-protect").config(bad).net(net(&p)).build().unwrap();
        assert!(h.init().is_err());
    }
}

#[test]
fn setup_needs_a_whole_account_or_a_key() {
    let p = Protect::with_account();
    for bad in [
        json!({"host": IP}),
        json!({"host": IP, "username": USERNAME}),
        json!({"host": IP, "password": PASSWORD, "api_key": KEY}),
        json!({"host": IP, "username": "bad\nname", "password": PASSWORD}),
    ] {
        let mut h = Harness::new("unifi-protect").config(bad.clone()).net(net(&p)).build().unwrap();
        assert!(h.init().is_err(), "{bad}");
    }
    assert_eq!(p.state().logins, 0);
}

#[test]
fn an_account_signs_in_and_reads_protects_own_api() {
    let p = Protect::with_account();
    let h = start(&p, account());
    assert_eq!(status(&h), "connected");
    let s = h.find("sensor", "connection");
    assert_eq!(h.attr(&s, "version"), json!("6.1.79"));
    assert_eq!(h.attr(&s, "cameras"), json!(2));
    assert_eq!(h.attr(&s, "sensors"), json!(1));
    // The same devices and entities a key gets; the package camera from `featureFlags`.
    assert_eq!(state(&h, "camera", DOORBELL), "idle");
    assert_eq!(state(&h, "camera", &format!("{DOORBELL}:package_camera")), "idle");
    assert_eq!(state(&h, "binary_sensor", &format!("{DOORBELL}:ring")), "off");
    assert_eq!(state(&h, "sensor", &format!("{SENSOR}:temperature")), "21.3");
    assert_eq!(state(&h, "binary_sensor", &format!("{LIGHT}:light")), "off");
    assert_eq!(state(&h, "sensor", &format!("{NVR}:arm_mode")), "disabled");
    assert!(!h.host().entities.values().any(|e| e.unique_id == format!("{BULLET}:package_camera")));

    let st = p.state();
    assert_eq!(st.logins, 1);
    let (login, rest) = st.requests.split_first().unwrap();
    assert_eq!((login.method.as_str(), login.path.as_str()), ("POST", "/api/auth/login"));
    assert_eq!(login.json()["username"], USERNAME);
    assert_eq!(login.json()["password"], PASSWORD);
    // Everything after it rides the session cookie, never a key.
    assert!(!rest.is_empty());
    for r in rest {
        assert!(r.path.starts_with("/proxy/protect/api/"), "{}", r.path);
        assert_eq!(r.header("Cookie"), Some("TOKEN=session-1"));
        assert_eq!(r.header("X-API-Key"), None);
    }
}

#[test]
fn an_account_turns_streams_on_with_its_csrf_token_and_snapshots_send_the_cookie() {
    let p = Protect::with_account();
    let mut h = start(&p, account());
    let door = h.find("camera", DOORBELL);
    let a = h.call("camera.stream_source", &[&door], json!({})).unwrap().unwrap();
    assert_eq!(a["stream_url"], format!("rtsp://{IP}:7447/0401high"));
    assert_eq!(a["snapshot_url"], format!("https://{IP}/proxy/protect/api/cameras/{DOORBELL}/snapshot?force=true"));
    assert_eq!(a["snapshot_headers"], json!({"Cookie": "TOKEN=session-1"}));
    let patches = || -> Vec<Option<String>> {
        let st = p.state();
        st.requests
            .iter()
            .filter(|r| r.method == "PATCH")
            .map(|r| r.header("X-CSRF-Token").map(str::to_owned))
            .collect()
    };
    // Changing a camera sends the CSRF token the sign-in gave.
    assert_eq!(patches(), [Some("csrf-1".to_owned())]);
    assert_eq!(p.state().streams[DOORBELL].keys().collect::<Vec<_>>(), ["high"]);

    // Once on, it's only read.
    h.call("camera.stream_source", &[&door], json!({})).unwrap();
    assert_eq!(patches().len(), 1);

    // The console rotated the token; the next change sends the new one.
    let package = h.find("camera", &format!("{DOORBELL}:package_camera"));
    let a = h.call("camera.stream_source", &[&package], json!({})).unwrap().unwrap();
    assert_eq!(a["stream_url"], format!("rtsp://{IP}:7447/0401package"));
    assert_eq!(
        a["snapshot_url"],
        format!("https://{IP}/proxy/protect/api/cameras/{DOORBELL}/package-snapshot?force=true")
    );
    assert_eq!(patches(), [Some("csrf-1".to_owned()), Some("csrf-1-r".to_owned())]);

    // Not allowed to turn streams on: pictures only.
    let mut cfg = account();
    cfg["turn_on_streams"] = json!(false);
    h.reconfigure(cfg).unwrap();
    let bullet = h.find("camera", BULLET);
    let a = h.call("camera.stream_source", &[&bullet], json!({})).unwrap().unwrap();
    assert!(a.get("stream_url").is_none(), "{a}");
    assert!(a["snapshot_url"].is_string());
    assert_eq!(patches().len(), 2);
}

#[test]
fn an_expired_session_signs_in_again() {
    let p = Protect::with_account();
    let mut h = start(&p, account());
    assert_eq!(p.state().logins, 1);
    // The console forgets the session: the next request is refused, then signed in again.
    p.state().session = None;
    let before = p.state().requests.len();
    h.call("unifi_protect.test_connection", &[], json!({})).unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(p.state().logins, 2);
    let st = p.state();
    let paths: Vec<_> =
        st.requests[before..].iter().map(|r| (r.path.clone(), r.header("Cookie").map(str::to_owned))).collect();
    assert_eq!(
        paths,
        [
            ("/proxy/protect/api/bootstrap".into(), Some("TOKEN=session-1".into())),
            ("/api/auth/login".into(), None),
            ("/proxy/protect/api/bootstrap".into(), Some("TOKEN=session-2".into())),
        ]
    );
}

#[test]
fn a_refused_account_asks_for_setup_and_is_not_tried_again() {
    let p = Protect::with_account();
    let mut cfg = account();
    cfg["password"] = json!("wrong password");
    let mut h = start(&p, cfg);
    assert_eq!(status(&h), "needs_setup");
    let error = h.attr(&h.find("sensor", "connection"), "error").as_str().unwrap().to_owned();
    assert!(error.starts_with("UniFi Protect refused the username or password"), "{error}");
    assert!(error.contains("UniFi Protect > People"), "{error}");
    assert!(!error.contains("wrong password"));
    assert!(!h.host().logs.iter().any(|(_, m)| m.contains("refused")), "waiting for setup isn't logged as a failure");
    // Polling doesn't send the password again, and no live stream opens.
    h.advance(Duration::from_secs(125)).unwrap();
    assert_eq!(p.state().logins, 1);
    assert!(p.state().updates.is_empty());
    assert_eq!(status(&h), "needs_setup");
    // Test connection does try again.
    assert!(h.call("unifi_protect.test_connection", &[], json!({})).is_err());
    assert_eq!(p.state().logins, 2);

    // An account that needs two-step sign-in says so.
    let q = Protect::with_account();
    q.state().refusal = "MFA_AUTH_REQUIRED".into();
    let mut cfg = account();
    cfg["password"] = json!("wrong password");
    let h = start(&q, cfg);
    assert_eq!(status(&h), "needs_setup");
    let error = h.attr(&h.find("sensor", "connection"), "error").as_str().unwrap().to_owned();
    assert!(error.contains("two-step sign-in"), "{error}");
}

#[test]
fn an_accounts_live_updates_arrive_as_binary_packets() {
    let p = Protect::with_account();
    let mut h = start(&p, account());
    h.advance(Duration::from_secs(1)).unwrap();
    // One stream, with the session cookie, picking up where the bootstrap left off.
    assert_eq!(p.state().updates, [format!("{UPDATES}?lastUpdateId=upd-0")]);
    // Protect's own updates stream carries events and devices both; no Integration API streams.
    assert_eq!(p.state().opened, [0, 0]);
    let s = h.find("sensor", "connection");
    assert_eq!(h.attr(&s, "live_updates"), json!(true));

    let t = now(&h);
    let motion = h.find("binary_sensor", &format!("{BULLET}:motion"));
    let person = h.find("binary_sensor", &format!("{BULLET}:person"));
    let seen = h.find("event", &format!("{BULLET}:detection"));
    let detected = |s: &str| (seen.clone(), "detected".to_owned(), s.to_owned());
    // Protect's own events name their camera `camera`; later packets carry only what changed.
    p.packet("add", "event", "m1", json!({"type": "motion", "start": t, "end": null, "camera": BULLET}), false);
    p.packet(
        "add",
        "event",
        "s1",
        json!({"type": "smartDetectZone", "start": t, "end": null, "camera": BULLET, "smartDetectTypes": ["person"]}),
        true,
    );
    p.packet("update", "sensor", SENSOR, json!({"isOpened": true}), true);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&motion).state, "on");
    assert_eq!(h.state(&person).state, "on");
    assert_eq!(triggers(&h), [detected("motion"), detected("person")]);
    assert_eq!(state(&h, "binary_sensor", &format!("{SENSOR}:opening")), "on");

    p.packet("update", "event", "m1", json!({"end": t + 4000}), false);
    p.packet("update", "event", "s1", json!({"end": t + 4000}), true);
    p.packet("update", "camera", BULLET, json!({"state": "DISCONNECTED"}), false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(state(&h, "camera", BULLET), "unavailable");
    assert_eq!(state(&h, "binary_sensor", &format!("{BULLET}:connected")), "off");
    p.packet("update", "camera", BULLET, json!({"state": "CONNECTED"}), false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&motion).state, "off");
    assert_eq!(h.state(&person).state, "off");

    // A ring fires the doorbell trigger.
    p.packet("add", "event", "r1", json!({"type": "ring", "start": now(&h), "end": null, "camera": DOORBELL}), false);
    h.advance(Duration::from_secs(1)).unwrap();
    let bell = h.find("event", &format!("{DOORBELL}:doorbell"));
    assert_eq!(triggers(&h).last(), Some(&(bell, "pressed".into(), "doorbell".into())));
    assert_eq!(state(&h, "binary_sensor", &format!("{DOORBELL}:ring")), "on");

    // A new camera arrives whole; junk is ignored.
    let added = Protect::camera("66b2f1a8004c5e03e4000409", "Backyard", "UVC G4 Instant", "7483C28F0E09", false, &[]);
    p.packet("add", "camera", "66b2f1a8004c5e03e4000409", added, false);
    p.state().packets.push(vec![1, 2, 3]);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(state(&h, "camera", "66b2f1a8004c5e03e4000409"), "idle");

    // After a hangup it reopens from the last update it read.
    let last = format!("upd-{}", p.state().update_id);
    p.state().hangup = true;
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&s, "live_updates"), json!(false));
    p.state().hangup = false;
    h.advance(Duration::from_secs(6)).unwrap();
    assert_eq!(p.state().updates.last(), Some(&format!("{UPDATES}?lastUpdateId={last}")));
    assert_eq!(h.attr(&s, "live_updates"), json!(true));
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}
