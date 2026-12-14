use runewatt_harness::fakes::jvc::Projector;
use runewatt_harness::*;
use std::time::Duration;

const HOST: &str = "192.168.1.50";

fn harness(p: &Projector, cfg: Value) -> Harness {
    Harness::new("jvc-projector").config(cfg).net(FakeNet::new().tcp(HOST, 20554, p.factory())).build().unwrap()
}

#[test]
fn power_cycle_through_warming() {
    let p = Projector::new();
    let mut h = harness(&p, json!({ "host": HOST }));
    h.init().unwrap();
    let remote = h.find("remote", "E0DADC0A1B2C-remote");
    let power = h.find("sensor", "E0DADC0A1B2C-power");
    assert_eq!(h.state(&remote).state, "off");
    assert_eq!(h.state(&power).state, "standby");
    assert_eq!(h.attr(&remote, "model"), json!("ILAFPJ -- B8A2"));

    h.call("remote.turn_on", &[&remote], json!({})).unwrap();
    assert_eq!(p.state().ops, vec!["PW1"]);
    assert_eq!(h.state(&power).state, "warming");
    assert_eq!(h.state(&remote).state, "on", "warming counts as on for the remote");

    h.advance(Duration::from_secs(15)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(h.state(&power).state, "on");
    let input = h.find("select", "E0DADC0A1B2C-input");
    assert_eq!(h.state(&input).state, "hdmi1");
    assert_eq!(h.attr(&input, "options"), json!(["hdmi1", "hdmi2"]));
    let light = h.find("sensor", "E0DADC0A1B2C-light-time");
    assert_eq!(h.state(&light).state, "1234");

    h.call("remote.turn_off", &[&remote], json!({})).unwrap();
    assert_eq!(h.state(&power).state, "cooling");
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&power).state, "standby");
    assert_eq!(h.state(&remote).state, "off");
}

#[test]
fn input_picture_and_remote_keys() {
    let p = Projector::new();
    p.set(|s| s.power = "1".into());
    let mut h = harness(&p, json!({ "host": HOST, "name": "Theater" }));
    h.init().unwrap();
    let input = h.find("select", "E0DADC0A1B2C-input");
    let mode = h.find("select", "E0DADC0A1B2C-picture-mode");
    assert_eq!(input, "select.theater_input");

    h.call("select.select_option", &[&input], json!({ "option": "hdmi2" })).unwrap();
    h.call("select.select_option", &[&mode], json!({ "option": "filmmaker-mode" })).unwrap();
    assert_eq!(p.state().input, "7");
    assert_eq!(p.state().picture, "17");
    assert_eq!(h.state(&input).state, "hdmi2");
    assert_eq!(h.state(&mode).state, "filmmaker-mode");

    let remote = h.find("remote", "E0DADC0A1B2C-remote");
    h.call("remote.send_command", &[&remote], json!({ "command": ["menu", "down", "ok"] })).unwrap();
    assert!(p.state().ops.ends_with(&["RC732E".into(), "RC7302".into(), "RC732F".into()]));

    let bad = h.call("select.select_option", &[&input], json!({ "option": "vga" }));
    assert!(bad.unwrap_err().contains("unknown option"));
}

#[test]
fn commands_needing_power_are_refused_in_standby() {
    let p = Projector::new();
    let mut h = harness(&p, json!({ "host": HOST }));
    h.init().unwrap();
    let input = h.find("select", "E0DADC0A1B2C-input");
    let err = h.call("select.select_option", &[&input], json!({ "option": "hdmi2" })).unwrap_err();
    assert!(err.contains("standby"), "{err}");
    assert!(p.state().ops.is_empty());
}

#[test]
fn raw_service_with_response() {
    let p = Projector::new();
    let mut h = harness(&p, json!({ "host": HOST }));
    h.init().unwrap();
    let r = h.call("jvc_projector.send_raw", &[], json!({ "ref": "IFLT" })).unwrap();
    assert_eq!(r, Some(json!({ "value": "04D2" })));
}

#[test]
fn password_plain_then_hashed_fallback() {
    // Older firmware: padded plain password works first time.
    let p = Projector::new().with_password("secret1234", false);
    let mut h = harness(&p, json!({ "host": HOST, "password": "secret1234" }));
    h.init().unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("plain auth")));

    // 2024+ firmware: plain gets PJNAK, salted SHA-256 is accepted and remembered.
    let p = Projector::new().with_password("secret1234", true);
    let mut h = harness(&p, json!({ "host": HOST, "password": "secret1234" }));
    h.init().unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("hashed auth")));
    let naks = h.host().lan.tcp_log.iter().filter(|l| l.contains("PJNAK")).count();
    h.advance(Duration::from_secs(15)).unwrap();
    let naks_after = h.host().lan.tcp_log.iter().filter(|l| l.contains("PJNAK")).count();
    assert_eq!(naks, naks_after, "hashed auth should be used directly after the first success");

    // Wrong password fails setup with a clear error.
    let p = Projector::new().with_password("secret1234", true);
    let mut h = harness(&p, json!({ "host": HOST, "password": "nope" }));
    let e = h.init().unwrap_err();
    assert!(e.contains("not set up yet: ") && e.contains("turned the network password down"), "{e}");
}

#[test]
fn unreachable_goes_unavailable_after_three_misses() {
    let p = Projector::new();
    let mut h = harness(&p, json!({ "host": HOST }));
    h.init().unwrap();
    let remote = h.find("remote", "E0DADC0A1B2C-remote");
    // Swap in a network where the projector is gone.
    h.host_mut().lan.net = Box::new(FakeNet::new());
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&remote).state, "off");
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&remote).state, "unavailable");
    assert_eq!(h.timer_errors.len(), 3);
}

#[test]
fn sandbox_denies_other_hosts_and_ports() {
    let p = Projector::new();
    // The capability is bound to {config.host}; a projector at another address is unreachable.
    let mut h = Harness::new("jvc-projector")
        .config(json!({ "host": HOST }))
        .net(FakeNet::new().tcp("192.168.1.51", 20554, p.factory()))
        .build()
        .unwrap();
    assert!(h.init().unwrap_err().contains("connection refused"));

    // Revoking the capability turns every connect into `denied`.
    let mut h = Harness::new("jvc-projector")
        .config(json!({ "host": HOST }))
        .net(FakeNet::new().tcp(HOST, 20554, p.factory()))
        .revoke("lan:tcp:{config.host}:20554")
        .build()
        .unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("denied: lan:tcp:192.168.1.50:20554"), "{err}");
}

#[test]
fn uses_lan_extension() {
    let p = Projector::new();
    let h = harness(&p, json!({ "host": HOST }));
    assert!(h.imports().iter().any(|i| i.starts_with("runewatt:lan/tcp")));
    assert!(!h.core_only());
}
