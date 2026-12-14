use runewatt_harness::fakes::octoprint::{API_KEY, Job, OctoPrint};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.50";
const KEY: &str = "192_168_1_50";

fn started(o: &OctoPrint) -> Harness {
    let mut h = Harness::new("octoprint")
        .config(json!({ "host": IP, "api_key": API_KEY }))
        .net(FakeNet::new().http(IP, o.clone()))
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
    let o = OctoPrint::ready();
    let h = started(&o);
    assert_eq!(state(&h, "sensor", "status"), "ready");
    assert_eq!(state(&h, "binary_sensor", "printing"), "off");
    assert_eq!(state(&h, "binary_sensor", "error"), "off");
    assert_eq!(state(&h, "sensor", "tool0_temperature"), "24.0");
    assert_eq!(state(&h, "sensor", "bed_temperature"), "23.5");
    assert_eq!(state(&h, "sensor", "progress"), "unknown");
    let status = id(&h, "sensor", "status");
    assert!(h.attr(&status, "options").as_array().unwrap().contains(&json!("paused")));
}

#[test]
fn printing_then_pause_resume_cancel() {
    let o = OctoPrint::ready();
    let mut h = started(&o);
    o.printing(42.4);
    h.advance(Duration::from_secs(10)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(state(&h, "sensor", "status"), "printing");
    assert_eq!(state(&h, "binary_sensor", "printing"), "on");
    assert_eq!(state(&h, "sensor", "progress"), "42");
    assert_eq!(state(&h, "sensor", "time_left"), "50");
    assert_eq!(state(&h, "sensor", "job"), "Benchy 0.2mm PLA.gcode");
    let nozzle = id(&h, "sensor", "tool0_temperature");
    assert_eq!(h.state(&nozzle).state, "214.8");
    assert_eq!(h.attr(&nozzle, "target"), json!(215.0));

    h.call("button.press", &[&id(&h, "button", "pause")], json!({})).unwrap();
    assert_eq!(o.state().job, Job::Paused);
    assert_eq!(state(&h, "sensor", "status"), "paused");
    h.call("button.press", &[&id(&h, "button", "resume")], json!({})).unwrap();
    assert_eq!(o.state().job, Job::Printing);
    h.call("button.press", &[&id(&h, "button", "cancel")], json!({})).unwrap();
    assert_eq!(o.state().job, Job::Idle);
    assert_eq!(state(&h, "sensor", "status"), "ready");
    // Nothing to resume now: OctoPrint's answer comes back as the error.
    let err = h.call("button.press", &[&id(&h, "button", "resume")], json!({})).unwrap_err();
    assert!(err.contains("not printing"), "{err}");
}

#[test]
fn sends_gcode() {
    let o = OctoPrint::ready();
    let mut h = started(&o);
    let out = h.call("octoprint.send_gcode", &[], json!({ "commands": "G28\nM104 S200" })).unwrap();
    assert_eq!(out, Some(json!({ "sent": 2 })));
    assert_eq!(o.state().gcode, ["G28", "M104 S200"]);
    assert!(h.call("octoprint.send_gcode", &[], json!({ "commands": "" })).is_err());
}

#[test]
fn printer_disconnected_then_octoprint_down() {
    let o = OctoPrint::ready();
    let mut h = started(&o);
    o.state().connected = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(state(&h, "sensor", "status"), "offline");
    assert_eq!(state(&h, "binary_sensor", "printing"), "off");
    o.state().offline = true;
    for _ in 0..3 {
        h.advance(Duration::from_secs(10)).unwrap();
    }
    assert_eq!(state(&h, "sensor", "status"), "unavailable");
    assert_eq!(state(&h, "sensor", "bed_temperature"), "unavailable");
    let s = &mut o.state();
    s.offline = false;
    s.connected = true;
}

#[test]
fn wrong_key() {
    let o = OctoPrint::ready();
    let mut h = Harness::new("octoprint")
        .config(json!({ "host": IP, "api_key": "nope" }))
        .net(FakeNet::new().http(IP, o.clone()))
        .build()
        .unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("not set up yet: ") && err.contains("turned the key down"), "{err}");
}
