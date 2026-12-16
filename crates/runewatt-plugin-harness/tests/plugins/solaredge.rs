use runewatt_harness::fakes::solaredge::{BATTERY_SERIAL, SERIAL, SolarEdge};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.60";

fn started(s: &SolarEdge, cfg: Value) -> Harness {
    let net = FakeNet::new().tcp_with(IP, 1502, s.factory());
    let mut h = Harness::new("solaredge").config(cfg).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn uid(what: &str) -> String {
    format!("{}_{what}", SERIAL.to_lowercase())
}

fn state(h: &Harness, what: &str) -> String {
    h.state(&h.find("sensor", &uid(what))).state.clone()
}

fn status(h: &Harness) -> (String, String) {
    let id = h.find("sensor", "connection");
    (h.state(&id).state.clone(), h.attr(&id, "error").as_str().unwrap_or("").to_string())
}

fn has(h: &Harness, unique_id: &str) -> bool {
    h.host().entities.values().any(|e| e.unique_id == unique_id)
}

#[test]
fn reads_an_inverter_and_its_grid_meter() {
    let s = SolarEdge::new();
    let mut h = started(&s, json!({ "host": IP }));
    assert_eq!(status(&h).0, "connected");
    let conn = h.find("sensor", "connection");
    assert_eq!(h.attr(&conn, "model"), json!("SE10K"));
    assert_eq!(h.attr(&conn, "serial_number"), json!(SERIAL));
    assert_eq!(h.attr(&conn, "grid_meter"), json!(true));
    assert_eq!(h.attr(&conn, "batteries"), json!(0));

    assert_eq!(state(&h, "solar_power"), "3000");
    // The meter counts 1.8 kW going out as positive; the grid sensor shows it as negative.
    assert_eq!(state(&h, "grid_power"), "-1800");
    assert_eq!(state(&h, "home_power"), "1200");
    assert_eq!(state(&h, "inverter_power"), "3000");
    assert_eq!(state(&h, "dc_power"), "3100");
    assert_eq!(state(&h, "temperature"), "45.2");
    assert_eq!(state(&h, "inverter_state"), "producing");
    assert_eq!(state(&h, "solar_energy"), "12345.678");
    assert_eq!(state(&h, "grid_import"), "5000.000");
    assert_eq!(state(&h, "grid_export"), "2000.000");
    assert_eq!(state(&h, "home_energy"), "15345.678");
    for key in ["solar_energy", "grid_import", "grid_export", "home_energy"] {
        let id = h.find("sensor", &uid(key));
        assert_eq!(h.attr(&id, "state_class"), json!("total_increasing"));
        assert_eq!(h.attr(&id, "device_class"), json!("energy"));
        assert_eq!(h.attr(&id, "unit_of_measurement"), json!("kWh"));
    }
    let grid = h.find("sensor", &uid("grid_power"));
    assert_eq!(h.attr(&grid, "device_class"), json!("power"));
    // No battery, no battery sensors.
    assert!(!has(&h, &uid("battery")));
    assert!(!has(&h, &uid("battery_power")));

    // Night: the grid brings it all in.
    s.ac(0);
    s.dc(0);
    s.grid(-650);
    s.grid_totals(2_000_000, 5_000_650);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(state(&h, "solar_power"), "0");
    assert_eq!(state(&h, "grid_power"), "650");
    assert_eq!(state(&h, "home_power"), "650");
    assert_eq!(state(&h, "home_energy"), "15346.328");
    // One connection, kept between polls.
    assert_eq!(s.srv.state().connections, 1);

    let r = h.call("solaredge.test_connection", &[], json!({})).unwrap().unwrap();
    assert!(r["result"].as_str().unwrap().contains("SE10K"), "{r}");
}

#[test]
fn reads_a_storedge_battery() {
    let s = SolarEdge::with_battery();
    let mut h = started(&s, json!({ "host": IP }));
    assert_eq!(status(&h).0, "connected");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "batteries"), json!(1));
    // The panels make what reaches the inverter plus what goes into the battery.
    assert_eq!(state(&h, "solar_power"), "3600");
    assert_eq!(state(&h, "battery_power"), "-1000");
    assert_eq!(state(&h, "battery"), "40");
    assert_eq!(state(&h, "battery_stored"), "3.68");
    assert_eq!(state(&h, "grid_power"), "500");
    assert_eq!(state(&h, "home_power"), "3000");
    assert_eq!(state(&h, "battery_charged"), "905.000");
    assert_eq!(state(&h, "battery_discharged"), "812.345");
    // The inverter's own counter includes what the battery gives, so solar is added up instead.
    assert_eq!(state(&h, "solar_energy"), "0.000");
    assert_eq!(state(&h, "inverter_energy"), "12345.678");

    // The battery's own device.
    let b = format!("{}_battery_{}", SERIAL.to_lowercase(), BATTERY_SERIAL.to_lowercase());
    let level = h.find("sensor", &format!("{b}_battery"));
    assert_eq!(h.state(&level).state, "40");
    assert_eq!(h.state(&h.find("sensor", &format!("{b}_battery_power"))).state, "-1000");
    assert_eq!(h.state(&h.find("sensor", &format!("{b}_battery_health"))).state, "98");
    assert_eq!(h.state(&h.find("sensor", &format!("{b}_state"))).state, "charging");
    // The production meter has a device of its own.
    assert!(has(&h, &uid("meter_4502_meter_power")));

    // An hour at 3.6 kW (polls every 10 s).
    for _ in 0..360 {
        h.advance(Duration::from_secs(10)).unwrap();
    }
    assert_eq!(state(&h, "solar_energy"), "3.600");

    // Evening: the battery gives 2 kW.
    s.ac(2000);
    s.dc(2000);
    s.battery(-2000.0, 3000.0, 32.6, 4);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(state(&h, "solar_power"), "0");
    assert_eq!(state(&h, "battery_power"), "2000");
    assert_eq!(h.state(&h.find("sensor", &format!("{b}_state"))).state, "discharging");

    // The added-up total survives a restart.
    h.restart().unwrap();
    assert_eq!(state(&h, "solar_energy"), "3.600");
}

#[test]
fn says_how_to_turn_on_modbus_tcp() {
    let mut h = Harness::new("solaredge").config(json!({ "host": IP })).net(FakeNet::new()).build().unwrap();
    h.init().unwrap();
    let (st, why) = status(&h);
    assert_eq!(st, "unavailable");
    assert!(why.contains("Turn on Modbus TCP in SetApp"), "{why}");
}

#[test]
fn a_wrong_device_id_needs_setup() {
    let s = SolarEdge::new();
    let h = started(&s, json!({ "host": IP, "unit": 2 }));
    let (st, why) = status(&h);
    assert_eq!(st, "needs_setup");
    assert!(why.contains("device ID 2"), "{why}");
}

#[test]
fn no_address_needs_setup() {
    let s = SolarEdge::new();
    let h = started(&s, json!({ "host": " " }));
    let (st, why) = status(&h);
    assert_eq!(st, "needs_setup");
    assert!(why.contains("Enter the inverter's address"), "{why}");
}

#[test]
fn goes_unavailable_when_the_inverter_stops_answering() {
    let s = SolarEdge::new();
    let mut h = started(&s, json!({ "host": IP }));
    assert_eq!(state(&h, "solar_power"), "3000");
    s.srv.state().offline = true;
    // A missed poll or two keep the last readings.
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(status(&h).0, "connected");
    h.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(status(&h).0, "unavailable");
    assert_eq!(state(&h, "solar_power"), "unavailable");
    s.srv.state().offline = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(state(&h, "solar_power"), "3000");
}
