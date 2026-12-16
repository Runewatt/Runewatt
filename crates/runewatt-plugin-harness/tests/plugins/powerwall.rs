use runewatt_harness::fakes::powerwall::{DIN, PASSWORD, Powerwall};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.40";

fn started(p: &Powerwall, cfg: Value) -> Harness {
    let mut h = Harness::new("powerwall").config(cfg).net(FakeNet::new().http(IP, p.clone())).build().unwrap();
    h.init().unwrap();
    h
}

fn uid(what: &str) -> String {
    format!("1232100_00_e__tg123456789012_{what}")
}

fn state(h: &Harness, what: &str) -> String {
    h.state(&h.find("sensor", &uid(what))).state.clone()
}

fn status(h: &Harness) -> (String, String) {
    let id = h.find("sensor", "connection");
    (h.state(&id).state.clone(), h.attr(&id, "error").as_str().unwrap_or("").to_string())
}

fn config() -> Value {
    json!({ "host": IP, "password": PASSWORD })
}

#[test]
fn signs_in_and_reads_the_gateway() {
    let p = Powerwall::new();
    let h = started(&p, config());
    assert_eq!(status(&h).0, "connected");
    let conn = h.find("sensor", "connection");
    assert_eq!(h.attr(&conn, "serial_number"), json!(DIN));
    assert_eq!(h.attr(&conn, "site_name"), json!("Home Energy"));

    assert_eq!(state(&h, "solar_power"), "3000");
    assert_eq!(state(&h, "grid_power"), "-1000");
    assert_eq!(state(&h, "home_power"), "800");
    assert_eq!(state(&h, "battery_power"), "-1200");
    // The gateway's 52.5% is 50% in the Tesla app; its 24% reserve is 20%.
    assert_eq!(state(&h, "battery"), "50");
    let battery = h.find("sensor", &uid("battery"));
    assert_eq!(h.attr(&battery, "gateway_percent"), json!(52.5));
    assert_eq!(state(&h, "backup_reserve"), "20");
    assert_eq!(state(&h, "battery_stored"), "13.50");
    assert_eq!(state(&h, "battery_capacity"), "27.00");
    assert_eq!(state(&h, "solar_energy"), "9800.000");
    assert_eq!(state(&h, "grid_import"), "3200.000");
    assert_eq!(state(&h, "grid_export"), "5100.000");
    assert_eq!(state(&h, "home_energy"), "7000.000");
    assert_eq!(state(&h, "battery_charged"), "4000.000");
    assert_eq!(state(&h, "battery_discharged"), "3500.000");
    for key in ["solar_energy", "grid_import", "grid_export", "home_energy", "battery_charged", "battery_discharged"] {
        let id = h.find("sensor", &uid(key));
        assert_eq!(h.attr(&id, "state_class"), json!("total_increasing"));
        assert_eq!(h.attr(&id, "device_class"), json!("energy"));
        assert_eq!(h.attr(&id, "unit_of_measurement"), json!("kWh"));
    }
    assert_eq!(state(&h, "grid_status"), "connected");
    assert_eq!(h.state(&h.find("binary_sensor", &uid("grid"))).state, "on");
    assert_eq!(state(&h, "operation_mode"), "self_consumption");
    assert_eq!(p.state().logins, 1);
    // The password never lands in storage, entity states or attributes.
    let host = h.host();
    assert!(!host.storage.values().any(|v| String::from_utf8_lossy(v).contains(PASSWORD)));
    assert!(!host.entities.values().any(|e| e.attributes.to_string().contains(PASSWORD)));
}

#[test]
fn signs_in_again_when_the_session_ends() {
    let p = Powerwall::new();
    let mut h = started(&p, config());
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(p.state().logins, 1);
    p.expire();
    p.state().soe = 100.0;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(state(&h, "battery"), "100");
    assert_eq!(p.state().logins, 2);
}

#[test]
fn a_wrong_password_needs_setup_and_is_not_retried() {
    let p = Powerwall::new();
    let mut h = started(&p, json!({ "host": IP, "password": "wrong" }));
    let (st, why) = status(&h);
    assert_eq!(st, "needs_setup");
    assert!(why.contains("last five characters"), "{why}");
    // Each wrong try counts toward the gateway's lockout, so it isn't tried again by itself.
    h.advance(Duration::from_secs(3 * 3600)).unwrap();
    assert_eq!(p.state().failed_logins, 1);
    h.reconfigure(config()).unwrap();
    assert_eq!(status(&h).0, "connected");
}

#[test]
fn waits_when_the_gateway_refuses_sign_ins() {
    let p = Powerwall::new();
    p.state().locked = true;
    let mut h = started(&p, config());
    let (st, why) = status(&h);
    assert_eq!(st, "unavailable");
    assert!(why.contains("five minutes"), "{why}");
    p.state().locked = false;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(status(&h).0, "unavailable");
    h.advance(Duration::from_secs(4 * 60)).unwrap();
    assert_eq!(status(&h).0, "connected");
}

#[test]
fn a_powerwall_3_says_it_has_no_local_api() {
    let p = Powerwall::new();
    p.state().powerwall_3 = true;
    let h = started(&p, config());
    let (st, why) = status(&h);
    assert_eq!(st, "needs_setup");
    assert!(why.contains("Powerwall 3"), "{why}");
}

#[test]
fn shows_a_grid_outage() {
    let p = Powerwall::new();
    let mut h = started(&p, config());
    {
        let mut s = p.state();
        s.grid_status = "SystemIslandedActive".into();
        s.site = 0.0;
        s.solar = 0.0;
        s.battery = 1500.0;
        s.load = 1500.0;
    }
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(state(&h, "grid_status"), "islanded");
    assert_eq!(h.state(&h.find("binary_sensor", &uid("grid"))).state, "off");
    assert_eq!(state(&h, "battery_power"), "1500");
}

#[test]
fn goes_unavailable_when_the_gateway_stops_answering() {
    let p = Powerwall::new();
    let mut h = started(&p, config());
    p.state().offline = true;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(status(&h).0, "connected");
    h.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(status(&h).0, "unavailable");
    assert_eq!(state(&h, "solar_power"), "unavailable");
    p.state().offline = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(state(&h, "solar_power"), "3000");
}

#[test]
fn no_address_or_password_needs_setup() {
    let p = Powerwall::new();
    let h = started(&p, json!({ "host": IP, "password": "" }));
    assert_eq!(status(&h), ("needs_setup".into(), "Enter the gateway's password.".into()));
    let h = started(&p, json!({ "host": "", "password": PASSWORD }));
    assert!(status(&h).1.contains("Enter the gateway's address"));
}
