use runewatt_harness::fakes::ecowitt::Ecowitt;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.30";
const KEY: &str = "ecowitt_e8_68_e7_12_8b_0f";

fn gateway() -> Ecowitt {
    Ecowitt::new([192, 168, 1, 30])
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("ecowitt").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn sensor(h: &Harness, what: &str) -> String {
    h.state(&h.find("sensor", &format!("{KEY}_{what}"))).state.clone()
}

fn flag(h: &Harness, what: &str) -> String {
    h.state(&h.find("binary_sensor", &format!("{KEY}_{what}"))).state.clone()
}

#[test]
fn finds_a_gateway_by_its_broadcast_and_reads_the_weather() {
    let g = gateway();
    let mut h = started(FakeNet::new().http(IP, g.clone()).udp(IP, 46000, g.discovery()), json!({}));
    assert_eq!(sensor(&h, "outdoor_temperature"), "12.3");
    let t = h.find("sensor", &format!("{KEY}_outdoor_temperature"));
    assert_eq!(h.attr(&t, "unit_of_measurement"), json!("°C"));
    assert_eq!(h.attr(&t, "device_class"), json!("temperature"));
    assert_eq!(sensor(&h, "outdoor_humidity"), "61");
    assert_eq!(sensor(&h, "wind_speed"), "3.2");
    assert_eq!(sensor(&h, "wind_direction"), "245");
    assert_eq!(sensor(&h, "solar_radiation"), "267.25");
    assert_eq!(sensor(&h, "relative_pressure"), "1013.2");
    assert_eq!(sensor(&h, "indoor_temperature"), "21.4");
    let rain = h.find("sensor", &format!("{KEY}_rain_today"));
    assert_eq!(h.attr(&rain, "state_class"), json!("total_increasing"));
    assert_eq!(h.attr(&rain, "unit_of_measurement"), json!("mm"));
    assert_eq!(sensor(&h, "temperature_ch2"), "8");
    assert_eq!(sensor(&h, "moisture_soil_ch1"), "31");
    assert_eq!(flag(&h, "leak_ch1"), "off");
    assert_eq!(flag(&h, "battery_ch2"), "off");

    // The weather changes, a pipe leaks, a battery runs low.
    {
        let mut s = g.state();
        s.outdoor = 9.8;
        s.rain_today = 6.2;
        s.leaking = true;
        s.wh31_battery = 1;
    }
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(sensor(&h, "outdoor_temperature"), "9.8");
    assert_eq!(sensor(&h, "rain_today"), "6.2");
    assert_eq!(flag(&h, "leak_ch1"), "on");
    assert_eq!(flag(&h, "battery_ch2"), "on");
}

#[test]
fn reads_a_typed_address_without_looking() {
    let g = gateway();
    let h = started(FakeNet::new().http(IP, g.clone()), json!({ "hosts": [IP], "discover": false }));
    assert_eq!(sensor(&h, "outdoor_temperature"), "12.3");
    let e = h.host().entities.values().find(|e| e.unique_id == format!("{KEY}_outdoor_temperature")).unwrap().clone();
    assert_eq!(e.device.as_deref(), Some("Ecowitt GW2000A"), "the device is named for the model");
}

#[test]
fn goes_unavailable_and_comes_back() {
    let g = gateway();
    let mut h = started(FakeNet::new().http(IP, g.clone()), json!({ "hosts": [IP], "discover": false }));
    g.state().offline = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(sensor(&h, "outdoor_temperature"), "12.3", "a couple of misses are forgiven");
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(sensor(&h, "outdoor_temperature"), "unavailable");
    assert_eq!(flag(&h, "leak_ch1"), "unavailable");
    g.state().offline = false;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(sensor(&h, "outdoor_temperature"), "12.3");
}

#[test]
fn a_gateway_that_starts_later_is_added() {
    let g = gateway();
    g.state().offline = true;
    let mut h = started(FakeNet::new().http(IP, g.clone()), json!({ "hosts": [IP], "discover": false }));
    assert!(!h.host().entities.values().any(|e| e.unique_id.starts_with(KEY)));
    g.state().offline = false;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(sensor(&h, "outdoor_temperature"), "12.3");
}

#[test]
fn needs_somewhere_to_look() {
    let mut h = Harness::new("ecowitt").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(h.init().unwrap_err().contains("no addresses"));
    let mut h = Harness::new("ecowitt").config(json!({ "hosts": ["https://x"] })).net(FakeNet::new()).build().unwrap();
    assert!(h.init().unwrap_err().contains("isn't a gateway address"));
}
