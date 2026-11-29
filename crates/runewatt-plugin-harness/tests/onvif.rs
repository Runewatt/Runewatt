//! ONVIF cameras: streams found by asking the camera, its clock taken for the password
//! digest, outages and restarts, and pan, tilt and presets.

use runewatt_harness::fakes::onvif::Camera;
use runewatt_harness::*;
use std::time::Duration;

const CAM: &str = "192.168.1.60";
const CAM2: &str = "192.168.1.61";
const SERIAL: &str = "DS-2DE2A404IW20221122AAWRJ12345678";
const SERIAL2: &str = "AMC0123456789";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("onvif").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

fn config(password: &str) -> Value {
    json!({ "hosts": [CAM, format!("{CAM2}:8000")], "username": "admin", "password": password })
}

fn two() -> (Camera, Camera, FakeNet) {
    let (a, b) = (Camera::ptz(SERIAL), Camera::fixed(SERIAL2));
    let net = FakeNet::new().http(CAM, a.clone()).http(CAM2, b.clone());
    (a, b, net)
}

fn asked(c: &Camera, action: &str) -> usize {
    c.state().calls.iter().filter(|x| *x == action).count()
}

#[test]
fn finds_the_streams_by_itself() {
    let (a, b, net) = two();
    let mut h = started(net, config("pa55word"));
    let main = h.find("camera", &format!("onvif-{SERIAL}-Profile_1"));
    assert_eq!(main, "camera.hikvision_ds_2de2a404iw_de3");
    let sub = h.find("camera", &format!("onvif-{SERIAL}-Profile_2"));
    assert_eq!(h.state(&main).state, "idle");
    assert_eq!(h.attr(&main, "resolution"), json!("2560x1440"));
    assert_eq!(h.attr(&main, "brand"), json!("HIKVISION"));
    assert_eq!(h.attr(&main, "presets"), json!(["Home", "Driveway"]));
    assert_eq!(h.attr(&main, "supported_features"), json!(2));
    assert_eq!(h.attr(&sub, "codec"), json!("H265"));
    assert_eq!(h.attr(&sub, "profile"), json!("subStream"));
    // The MJPEG profile isn't a camera; the fixed camera has one stream and no PTZ.
    let fixed = h.find("camera", &format!("onvif-{SERIAL2}-MediaProfile000"));
    assert_eq!(h.entity_ids().len(), 3, "{:?}", h.entity_ids());
    assert_eq!(h.attr(&fixed, "ptz"), Value::Null);
    // Every request after the clock was signed with the camera's time, which is years from
    // the harness's, and none was refused.
    assert_eq!((a.state().refused, b.state().refused), (0, 0));
    assert_eq!(a.state().calls[0], "GetSystemDateAndTime");

    // What the core is told: the camera's addresses pointed at the one in the settings.
    let answer = h.call("camera.stream_source", &[&main], json!({})).unwrap().unwrap();
    assert_eq!(
        answer,
        json!({
            "stream_url": "rtsp://192.168.1.60:554/Streaming/Channels/101?transportmode=unicast&profile=Profile_1",
            "snapshot_url": "http://192.168.1.60/onvif-http/snapshot?Profile_1",
            "username": "admin",
            "password": "pa55word",
        })
    );
    let answer = h.call("camera.stream_source", &[&fixed], json!({})).unwrap().unwrap();
    assert!(answer["stream_url"].as_str().unwrap().starts_with("rtsp://192.168.1.61:554/"), "{answer}");
    assert!(h.call("camera.turn_on", &[&main], json!({})).is_err());

    // Off the network: one missed check is forgiven, two aren't.
    a.state().offline = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&main).state, "idle");
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&main).state, "unavailable");
    assert_eq!(h.state(&sub).state, "unavailable");
    assert_eq!(h.state(&fixed).state, "idle");
    assert!(logged(&h, "can't reach the ONVIF camera at 192.168.1.60"), "{:?}", h.host().logs);
    // Back: everything is asked again.
    a.state().offline = false;
    let before = asked(&a, "GetProfiles");
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&main).state, "idle");
    assert_eq!(asked(&a, "GetProfiles"), before + 1);

    // A restart while it's away: its cameras are there, unavailable, from what it said.
    a.state().offline = true;
    h.restart().unwrap();
    assert_eq!(h.state(&main).state, "unavailable");
    assert_eq!(h.state(&sub).state, "unavailable");
    assert_eq!(h.state(&fixed).state, "idle");
    let answer = h.call("camera.stream_source", &[&main], json!({})).unwrap().unwrap();
    assert!(answer["stream_url"].as_str().unwrap().contains("Channels/101"), "{answer}");
}

#[test]
fn the_wrong_password_says_so() {
    let (a, _b, net) = two();
    let h = started(net, config("nope"));
    assert!(logged(&h, "refused the user name or password"), "{:?}", h.host().logs);
    assert!(h.entity_ids().is_empty(), "{:?}", h.entity_ids());
    assert!(a.state().refused > 0);
}

#[test]
fn pans_tilts_and_goes_to_presets() {
    let (a, _b, net) = two();
    let mut h = started(net, config("pa55word"));
    let main = h.find("camera", &format!("onvif-{SERIAL}-Profile_1"));
    h.call("onvif.ptz", &[&main], json!({ "pan": "LEFT", "speed": 0.5, "continuous_duration": 1 })).unwrap();
    assert_eq!(a.state().moves, vec!["ContinuousMove -0.5 0 0"]);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(a.state().moves.last().unwrap(), "Stop");
    h.call(
        "onvif.ptz",
        &[&main],
        json!({ "move_mode": "RelativeMove", "tilt": "UP", "zoom": "ZOOM_IN", "distance": 0.2 }),
    )
    .unwrap();
    assert_eq!(a.state().moves.last().unwrap(), "RelativeMove 0 0.2 0.2");
    h.call("onvif.ptz", &[&main], json!({ "move_mode": "GotoPreset", "preset": "Driveway" })).unwrap();
    assert_eq!(a.state().moves.last().unwrap(), "GotoPreset 2");
    let err = h.call("onvif.ptz", &[&main], json!({ "move_mode": "GotoPreset", "preset": "Porch" })).unwrap_err();
    assert!(err.contains("Driveway"), "{err}");
    let fixed = h.find("camera", &format!("onvif-{SERIAL2}-MediaProfile000"));
    let err = h.call("onvif.ptz", &[&fixed], json!({ "pan": "LEFT" })).unwrap_err();
    assert!(err.contains("doesn't pan"), "{err}");
}
