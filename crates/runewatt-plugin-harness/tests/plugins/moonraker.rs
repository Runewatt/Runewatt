use runewatt_harness::fakes::moonraker::{Job, Moonraker};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.51";
const KEY: &str = "192_168_1_51";

fn started(m: &Moonraker) -> Harness {
    let mut h = Harness::new("moonraker")
        .config(json!({ "host": IP }))
        .net(FakeNet::new().http(IP, m.clone()))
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
fn ready_printer() {
    let m = Moonraker::ready();
    let h = started(&m);
    assert_eq!(state(&h, "sensor", "status"), "ready");
    assert_eq!(state(&h, "binary_sensor", "printing"), "off");
    assert_eq!(state(&h, "binary_sensor", "error"), "off");
    assert_eq!(state(&h, "sensor", "extruder_temperature"), "22.4");
    assert_eq!(state(&h, "sensor", "heater_bed_temperature"), "22.1");
    assert_eq!(state(&h, "sensor", "progress"), "unknown");
    assert_eq!(state(&h, "sensor", "job"), "unknown");
    let status = id(&h, "sensor", "status");
    assert!(h.attr(&status, "options").as_array().unwrap().contains(&json!("paused")));
}

#[test]
fn printing_then_pause_resume_cancel() {
    let m = Moonraker::ready();
    let mut h = started(&m);
    m.printing(0.4, 1800.0);
    h.advance(Duration::from_secs(10)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(state(&h, "sensor", "status"), "printing");
    assert_eq!(state(&h, "binary_sensor", "printing"), "on");
    assert_eq!(state(&h, "sensor", "progress"), "40");
    // 30 minutes for 40%: 45 to go.
    assert_eq!(state(&h, "sensor", "time_left"), "45");
    assert_eq!(state(&h, "sensor", "job"), "cube_abs.gcode");
    let nozzle = id(&h, "sensor", "extruder_temperature");
    assert_eq!(h.state(&nozzle).state, "239.6");
    assert_eq!(h.attr(&nozzle, "target"), json!(240.0));

    h.call("button.press", &[&id(&h, "button", "pause")], json!({})).unwrap();
    assert_eq!(m.state().job, Job::Paused);
    assert_eq!(state(&h, "sensor", "status"), "paused");
    h.call("button.press", &[&id(&h, "button", "resume")], json!({})).unwrap();
    assert_eq!(m.state().job, Job::Printing);
    h.call("button.press", &[&id(&h, "button", "cancel")], json!({})).unwrap();
    assert_eq!(m.state().job, Job::Cancelled);
    assert_eq!(state(&h, "sensor", "status"), "cancelled");
    assert_eq!(state(&h, "sensor", "time_left"), "unknown");
    let err = h.call("button.press", &[&id(&h, "button", "resume")], json!({})).unwrap_err();
    assert!(err.contains("not in progress"), "{err}");
}

#[test]
fn sends_gcode() {
    let m = Moonraker::ready();
    let mut h = started(&m);
    let out = h.call("moonraker.send_gcode", &[], json!({ "commands": ["G28", "BED_MESH_CALIBRATE"] })).unwrap();
    assert_eq!(out, Some(json!({ "sent": 2 })));
    assert_eq!(m.state().gcode, ["G28", "BED_MESH_CALIBRATE"]);
    assert!(h.call("moonraker.send_gcode", &[], json!({ "commands": " " })).is_err());
}

#[test]
fn klipper_off_shutdown_then_moonraker_down() {
    let m = Moonraker::ready();
    let mut h = started(&m);
    m.state().klippy = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(state(&h, "sensor", "status"), "offline");
    assert_eq!(state(&h, "sensor", "extruder_temperature"), "unknown");
    {
        let mut s = m.state();
        s.klippy = true;
        s.shutdown = true;
    }
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(state(&h, "sensor", "status"), "error");
    assert_eq!(state(&h, "binary_sensor", "error"), "on");
    m.state().offline = true;
    for _ in 0..3 {
        h.advance(Duration::from_secs(10)).unwrap();
    }
    assert_eq!(state(&h, "sensor", "status"), "unavailable");
    assert_eq!(state(&h, "sensor", "heater_bed_temperature"), "unavailable");
}

#[test]
fn api_key() {
    let m = Moonraker::ready();
    m.state().api_key = Some("0123abcd".into());
    let mut h = Harness::new("moonraker")
        .config(json!({ "host": IP }))
        .net(FakeNet::new().http(IP, m.clone()))
        .build()
        .unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("API key"), "{err}");
    let mut h = Harness::new("moonraker")
        .config(json!({ "host": IP, "api_key": "0123abcd" }))
        .net(FakeNet::new().http(IP, m.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(state(&h, "sensor", "status"), "ready");
}
