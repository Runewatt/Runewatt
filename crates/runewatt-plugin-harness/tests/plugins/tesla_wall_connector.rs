use runewatt_harness::fakes::wall_connector::WallConnector;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.60";
const KEY: &str = "pgt21234567890";

fn started(w: &WallConnector) -> Harness {
    let mut h = Harness::new("tesla-wall-connector")
        .config(json!({ "host": IP }))
        .net(FakeNet::new().http(IP, w.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn state(h: &Harness, domain: &str, what: &str) -> String {
    h.state(&h.find(domain, &format!("{KEY}_{what}"))).state.clone()
}

#[test]
fn idle_charger() {
    let w = WallConnector::idle();
    let h = started(&w);
    assert_eq!(state(&h, "sensor", "status"), "not_connected");
    assert_eq!(state(&h, "binary_sensor", "vehicle_connected"), "off");
    assert_eq!(state(&h, "binary_sensor", "charging"), "off");
    assert_eq!(state(&h, "sensor", "power"), "0");
    assert_eq!(state(&h, "sensor", "grid_voltage"), "240");
    assert_eq!(state(&h, "sensor", "grid_frequency"), "60.01");
    // The lifetime total, read even though the charger writes `nan` in the same answer.
    assert_eq!(state(&h, "sensor", "energy"), "1234.567");
    let energy = h.find("sensor", &format!("{KEY}_energy"));
    assert_eq!(h.attr(&energy, "state_class"), json!("total_increasing"));
    assert_eq!(h.attr(&energy, "device_class"), json!("energy"));
    let status = h.find("sensor", &format!("{KEY}_status"));
    assert!(h.attr(&status, "options").as_array().unwrap().contains(&json!("charging")));
}

#[test]
fn charging_session() {
    let w = WallConnector::idle();
    let mut h = started(&w);
    w.plug_in();
    w.state().session_wh = 5250.0;
    h.advance(Duration::from_secs(10)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(state(&h, "sensor", "status"), "charging");
    assert_eq!(state(&h, "binary_sensor", "vehicle_connected"), "on");
    assert_eq!(state(&h, "binary_sensor", "charging"), "on");
    assert_eq!(state(&h, "sensor", "power"), "7680");
    assert_eq!(state(&h, "sensor", "current"), "32.0");
    assert_eq!(state(&h, "sensor", "session_energy"), "5.25");
    // Lifetime totals are read every sixth poll, not every time.
    let lifetimes = w.state().requests.iter().filter(|p| p.ends_with("lifetime")).count();
    assert_eq!(lifetimes, 1);
}

#[test]
fn goes_unavailable_and_comes_back() {
    let w = WallConnector::idle();
    let mut h = started(&w);
    w.state().offline = true;
    for _ in 0..3 {
        h.advance(Duration::from_secs(10)).unwrap();
    }
    assert_eq!(state(&h, "sensor", "power"), "unavailable");
    assert_eq!(state(&h, "binary_sensor", "charging"), "unavailable");
    w.state().offline = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(state(&h, "sensor", "power"), "0");
}

#[test]
fn not_a_wall_connector() {
    let mut h = Harness::new("tesla-wall-connector")
        .config(json!({ "host": "192.168.1.61" }))
        .net(FakeNet::new())
        .build()
        .unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("Wall Connector"), "{err}");
}
