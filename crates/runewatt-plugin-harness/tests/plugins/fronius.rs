use runewatt_harness::fakes::fronius::Fronius;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.40";
const KEY: &str = "192_168_1_40";

fn started(f: &Fronius) -> Harness {
    let mut h =
        Harness::new("fronius").config(json!({ "host": IP })).net(FakeNet::new().http(IP, f.clone())).build().unwrap();
    h.init().unwrap();
    h
}

fn state(h: &Harness, what: &str) -> String {
    h.state(&h.find("sensor", &format!("{KEY}_{what}"))).state.clone()
}

#[test]
fn reads_a_datamanager_with_a_smart_meter() {
    let f = Fronius::datamanager();
    let mut h = started(&f);
    assert_eq!(state(&h, "solar_power"), "2733");
    assert_eq!(state(&h, "grid_power"), "-1520");
    assert_eq!(state(&h, "home_power"), "1213");
    assert_eq!(state(&h, "solar_today"), "18.23");
    assert_eq!(state(&h, "solar_energy"), "31500.000");
    assert_eq!(state(&h, "grid_import"), "4200.000");
    assert_eq!(state(&h, "grid_export"), "9100.000");
    let import = h.find("sensor", &format!("{KEY}_grid_import"));
    assert_eq!(h.attr(&import, "state_class"), json!("total_increasing"));
    assert_eq!(h.attr(&import, "device_class"), json!("energy"));
    assert_eq!(h.attr(&import, "unit_of_measurement"), json!("kWh"));
    // No battery, so no battery sensors.
    assert!(!h.host().entities.values().any(|e| e.unique_id == format!("{KEY}_battery")));

    // The sun goes in: the panels read null, which is 0 W.
    f.state().pv = 0.0;
    f.state().grid = 400.0;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(state(&h, "solar_power"), "0");
    assert_eq!(state(&h, "home_power"), "400");

    // The meter totals are read every few polls, not every one.
    f.state().imported = 4_201_000.0;
    let before = f.state().requests.iter().filter(|p| p.contains("Meter")).count();
    h.advance(Duration::from_secs(30)).unwrap();
    let after = f.state().requests.iter().filter(|p| p.contains("Meter")).count();
    assert_eq!(after - before, 1);
    assert_eq!(state(&h, "grid_import"), "4201.000");
}

#[test]
fn reads_a_gen24_with_a_battery() {
    let f = Fronius::gen24();
    let h = started(&f);
    assert_eq!(state(&h, "battery"), "64");
    assert_eq!(state(&h, "battery_power"), "-400");
    assert_eq!(state(&h, "home_power"), "813");
    // Gen24 leaves the totals out of the power flow, so they come from the inverter.
    assert_eq!(state(&h, "solar_energy"), "31500.000");
    assert!(f.state().requests.iter().any(|p| p.contains("GetInverterRealtimeData")));
    assert_eq!(state(&h, "grid_export"), "9100.000");
    assert!(!h.host().entities.values().any(|e| e.unique_id == format!("{KEY}_solar_today")));
}

#[test]
fn goes_unavailable_when_the_inverter_stops_answering() {
    let f = Fronius::datamanager();
    let mut h = started(&f);
    f.state().offline = true;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "solar_power"), "2733", "a few misses are forgiven");
    h.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(state(&h, "solar_power"), "unavailable");
    f.state().offline = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(state(&h, "solar_power"), "2733");
}

#[test]
fn says_when_the_solar_api_is_off() {
    let f = Fronius::datamanager();
    f.state().solar_api_off = true;
    let mut h =
        Harness::new("fronius").config(json!({ "host": IP })).net(FakeNet::new().http(IP, f.clone())).build().unwrap();
    let e = h.init().unwrap_err();
    assert!(e.contains("Solar API"), "{e}");
}
