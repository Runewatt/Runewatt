use runewatt_harness::fakes::reolink::Reolink;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.40";
const CAM: &str = "reolink_00000080a1b2c3d";
const NVR: &str = "reolink_00000034b9c1a2f";

fn started(r: &Reolink) -> Harness {
    let mut h = Harness::new("reolink")
        .config(json!({ "hosts": [IP], "password": "s3cret!" }))
        .net(FakeNet::new().http(IP, r.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn state(h: &Harness, domain: &str, uid: &str) -> String {
    h.state(&h.find(domain, uid)).state.clone()
}

#[test]
fn a_camera_streams_without_its_login_in_any_state() {
    let r = Reolink::camera();
    let mut h = started(&r);
    assert!(r.state().rtsp_enabled, "RTSP was off and is turned on");
    let cam = h.find("camera", &format!("{CAM}_camera"));
    assert_eq!(h.state(&cam).state, "idle");
    let e = h.host().entities.values().find(|e| e.entity_id == cam).unwrap().clone();
    assert_eq!(e.device.as_deref(), Some("Driveway"));

    let a = h.call("camera.stream_source", &[&cam], json!({})).unwrap().unwrap();
    assert_eq!(a["stream_url"], "rtsp://admin:s3cret%21@192.168.1.40:554/h265Preview_01_main");
    let token = r.state().token.clone().unwrap();
    assert_eq!(a["snapshot_url"], format!("https://192.168.1.40/cgi-bin/api.cgi?cmd=Snap&channel=0&token={token}"));
    assert_eq!((a["username"].as_str(), a["password"].as_str()), (Some("admin"), Some("s3cret!")));

    // Neither the password nor the session token is in any entity or log.
    h.advance(Duration::from_secs(61)).unwrap();
    for e in h.host().entities.values() {
        let text = e.attributes.to_string();
        assert!(!text.contains("s3cret") && !text.contains("tok0"), "{}: {text}", e.entity_id);
    }
    for (_, line) in &h.host().logs {
        assert!(!line.contains("s3cret") && !line.contains("tok0"), "{line}");
    }
}

#[test]
fn motion_and_people_show_within_seconds() {
    let r = Reolink::camera();
    let mut h = started(&r);
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{CAM}_motion")), "off");
    assert_eq!(state(&h, "binary_sensor", &format!("{CAM}_person")), "off");
    assert!(
        !h.host().entities.values().any(|e| e.unique_id == format!("{CAM}_animal")),
        "a detection the camera doesn't support isn't shown"
    );
    {
        let mut s = r.state();
        s.cams[0].motion = true;
        s.cams[0].person = true;
    }
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{CAM}_motion")), "on");
    assert_eq!(state(&h, "binary_sensor", &format!("{CAM}_person")), "on");
    let m = h.find("binary_sensor", &format!("{CAM}_motion"));
    assert_eq!(h.attr(&m, "device_class"), json!("motion"));
}

#[test]
fn spotlight_infrared_and_siren() {
    let r = Reolink::camera();
    let mut h = started(&r);
    let light = h.find("light", &format!("{CAM}_spotlight"));
    assert_eq!(h.state(&light).state, "off");
    h.call("light.turn_on", &[&light], json!({ "brightness_pct": 50 })).unwrap();
    assert_eq!(h.state(&light).state, "on");
    assert_eq!(h.attr(&light, "brightness"), json!(128));
    assert_eq!(r.state().cams[0].spotlight, Some((1, 50)));
    h.call("light.turn_off", &[&light], json!({})).unwrap();
    assert_eq!(h.state(&light).state, "off");

    let ir = h.find("switch", &format!("{CAM}_ir_lights"));
    assert_eq!(h.state(&ir).state, "on", "Auto counts as on");
    h.call("switch.turn_off", &[&ir], json!({})).unwrap();
    assert_eq!(r.state().cams[0].ir, "Off");
    assert_eq!(h.state(&ir).state, "off");

    let siren = h.find("siren", &format!("{CAM}_siren"));
    h.call("siren.turn_on", &[&siren], json!({})).unwrap();
    assert_eq!(h.state(&siren).state, "on");
    let (cmd, p) = r.state().sets.last().cloned().unwrap();
    assert_eq!((cmd.as_str(), p["manual_switch"].as_u64()), ("AudioAlarmPlay", Some(1)));
    h.call("siren.turn_off", &[&siren], json!({})).unwrap();
    assert_eq!(r.state().sets.last().unwrap().1["manual_switch"], 0);

    let cam = h.find("camera", &format!("{CAM}_camera"));
    h.call("reolink.ptz", &[&cam], json!({ "move": "left" })).unwrap();
    assert_eq!(r.state().sets.last().unwrap().1["op"], "Left");
}

#[test]
fn an_nvr_shows_each_camera_as_its_own_device() {
    let r = Reolink::nvr();
    let mut h = started(&r);
    let door = h.find("camera", &format!("{NVR}_ch1_camera"));
    let garden = h.find("camera", &format!("{NVR}_ch2_camera"));
    let dev = |id: &str| h.host().entities.values().find(|e| e.entity_id == id).unwrap().device.clone();
    assert_eq!(dev(&door).as_deref(), Some("Front door"));
    assert_eq!(dev(&garden).as_deref(), Some("Garden"));
    assert!(!h.host().entities.values().any(|e| e.unique_id.contains("_ch3_")), "an empty channel is left out");
    let a = h.call("camera.stream_source", &[&garden], json!({})).unwrap().unwrap();
    assert!(a["stream_url"].as_str().unwrap().ends_with("/h265Preview_02_main"));
    assert!(a["snapshot_url"].as_str().unwrap().contains("channel=1&"));

    h.advance(Duration::from_secs(2)).unwrap();
    let bell = format!("{NVR}_ch1_visitor");
    assert_eq!(state(&h, "binary_sensor", &bell), "off");
    r.state().cams[0].visitor = Some(true);
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &bell), "on");
    assert!(!h.host().entities.values().any(|e| e.unique_id == format!("{NVR}_ch2_visitor")));

    // The garden camera drops off the NVR.
    r.state().cams[1].online = false;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&garden).state, "unavailable");
    assert_eq!(h.state(&door).state, "idle");
}

#[test]
fn a_lost_session_is_renewed() {
    let r = Reolink::camera();
    let mut h = started(&r);
    h.advance(Duration::from_secs(2)).unwrap();
    let before = r.state().logins;
    // The camera restarted and forgot the session.
    r.state().token = None;
    r.state().cams[0].motion = true;
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(r.state().logins, before + 1);
    assert_eq!(state(&h, "binary_sensor", &format!("{CAM}_motion")), "on");
}

#[test]
fn older_firmware_without_get_events() {
    let r = Reolink::camera();
    r.state().events = false;
    let mut h = started(&r);
    r.state().cams[0].person = true;
    h.advance(Duration::from_secs(6)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &format!("{CAM}_person")), "on");
    assert!(r.state().commands.iter().any(|c| c == "GetAiState:0"));
}

#[test]
fn a_wrong_password_is_said_plainly() {
    let r = Reolink::camera();
    r.state().password = "other".into();
    let mut h = Harness::new("reolink")
        .config(json!({ "hosts": [IP], "password": "s3cret!" }))
        .net(FakeNet::new().http(IP, r.clone()))
        .build()
        .unwrap();
    let e = h.init().unwrap_err();
    assert!(e.contains("user name or password"), "{e}");
    assert!(!e.contains("s3cret"), "{e}");
}

#[test]
fn goes_unavailable_and_logs_out_when_stopped() {
    let r = Reolink::camera();
    let mut h = started(&r);
    let m = format!("{CAM}_motion");
    h.advance(Duration::from_secs(2)).unwrap();
    r.state().offline = true;
    h.advance(Duration::from_secs(4)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &m), "off", "a couple of misses are forgiven");
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &m), "unavailable");
    assert_eq!(state(&h, "camera", &format!("{CAM}_camera")), "unavailable");
    r.state().offline = false;
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(state(&h, "binary_sensor", &m), "off");
    h.shutdown();
    assert!(r.state().logouts >= 1, "the session is closed");
}
