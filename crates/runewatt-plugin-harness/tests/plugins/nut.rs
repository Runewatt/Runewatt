use runewatt_harness::fakes::nut::{PORT, Server};
use runewatt_harness::*;
use std::time::Duration;

const NAS: &str = "192.168.1.20";
const KEY: &str = "3b1925x12345";

fn started(server: &Server, config: Value) -> Harness {
    let net = FakeNet::new().tcp(NAS, PORT, server.factory());
    let mut h = Harness::new("nut").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn plain() -> Value {
    json!({ "host": NAS })
}

#[test]
fn reads_a_ups_and_follows_a_power_cut() {
    let server = Server::new().with_apc("ups");
    let mut h = started(&server, plain());
    let status = h.find("sensor", &format!("{KEY}_status"));
    let power = h.find("binary_sensor", &format!("{KEY}_power"));
    let low = h.find("binary_sensor", &format!("{KEY}_battery_low"));
    let charge = h.find("sensor", &format!("{KEY}_battery"));
    let runtime = h.find("sensor", &format!("{KEY}_runtime"));
    let watts = h.find("sensor", &format!("{KEY}_power"));
    assert_eq!(h.state(&status).state, "online");
    assert_eq!(h.attr(&status, "flags"), json!("OL"));
    assert_eq!(h.state(&power).state, "on");
    assert_eq!(h.state(&low).state, "off");
    assert_eq!(h.state(&charge).state, "100");
    assert_eq!(h.state(&runtime).state, "30.5");
    // No ups.realpower: the load times the rated power.
    assert_eq!(h.state(&watts).state, "199");
    assert_eq!(h.attr(&watts, "estimated"), json!(true));
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_input_voltage"))).state, "121.0");
    assert!(h.entity_ids().iter().all(|e| !e.starts_with("button.")), "no buttons without a user");

    server.set_var("ups", "ups.status", "OB DISCHRG");
    server.set_var("ups", "battery.charge", "64");
    server.set_var("ups", "input.voltage", "0.0");
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&status).state, "on_battery");
    assert_eq!(h.state(&power).state, "off");
    assert_eq!(h.state(&charge).state, "64");

    server.set_var("ups", "ups.status", "OB DISCHRG LB");
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&status).state, "low_battery");
    assert_eq!(h.state(&low).state, "on");

    server.set_var("ups", "ups.status", "OL CHRG");
    server.set_var("ups", "ups.realpower", "142");
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&status).state, "charging");
    assert_eq!(h.state(&power).state, "on");
    assert_eq!(h.state(&watts).state, "142");
    assert_eq!(h.attr(&watts, "estimated"), json!(false));
}

#[test]
fn runs_commands_with_the_servers_user() {
    let server = Server::new().with_apc("ups");
    let mut h = started(&server, json!({ "host": NAS, "username": "monuser", "password": "secret \"pw\"" }));
    let quick = h.find("button", &format!("{KEY}_test_quick"));
    h.find("button", &format!("{KEY}_beeper_mute"));
    assert!(h.entity_ids().iter().all(|e| !e.contains("deep")), "only the commands the UPS has: {:?}", h.entity_ids());

    h.call("button.press", &[&quick], json!({})).unwrap();
    assert_eq!(server.state().ran, vec![("ups".to_string(), "test.battery.start.quick".to_string())]);

    let status = h.find("sensor", &format!("{KEY}_status"));
    let r = h.call("nut.command", &[&status], json!({ "command": "beeper.disable" })).unwrap().unwrap();
    assert_eq!(r["ran"], json!("beeper.disable"));
    assert_eq!(server.state().ran.last().unwrap().1, "beeper.disable");

    let err = h.call("nut.command", &[&status], json!({ "command": "shutdown.return" })).unwrap_err();
    assert!(err.contains("has no command") && err.contains("load.off"), "{err}");
}

#[test]
fn a_wrong_password_is_explained() {
    let server = Server::new().with_apc("ups");
    let mut h = started(&server, json!({ "host": NAS, "username": "monuser", "password": "nope" }));
    let quick = h.find("button", &format!("{KEY}_test_quick"));
    let err = h.call("button.press", &[&quick], json!({})).unwrap_err();
    assert!(err.contains("password"), "{err}");
    assert!(server.state().ran.is_empty());
}

#[test]
fn stale_ups_and_a_silent_server_go_unavailable() {
    let server = Server::new().with_apc("ups");
    let mut h = started(&server, plain());
    let status = h.find("sensor", &format!("{KEY}_status"));
    let charge = h.find("sensor", &format!("{KEY}_battery"));

    server.set(|s| s.units.get_mut("ups").unwrap().stale = true);
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&status).state, "unavailable");
    server.set(|s| s.units.get_mut("ups").unwrap().stale = false);
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&status).state, "online");

    server.set(|s| s.down = true);
    for _ in 0..2 {
        h.advance(Duration::from_secs(15)).unwrap();
    }
    assert_eq!(h.state(&charge).state, "100", "two missed polls aren't enough");
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&charge).state, "unavailable");
    server.set(|s| s.down = false);
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&charge).state, "100");
}

#[test]
fn ups_added_later_and_names_from_the_server() {
    let server = Server::new().with_apc("ups");
    let mut h = started(&server, plain());
    server.set(|s| {
        let mut u = s.units["ups"].clone();
        u.description = "Rack \"B\"".into();
        u.vars.remove("device.serial");
        s.units.insert("rack-b".into(), u);
    });
    h.advance(Duration::from_secs(15)).unwrap();
    let status = h.find("sensor", "192_168_1_20_rack_b_status");
    assert_eq!(h.state(&status).state, "online");
}
