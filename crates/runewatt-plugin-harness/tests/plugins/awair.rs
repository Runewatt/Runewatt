use runewatt_harness::fakes::awair::{Monitor, printer};
use runewatt_harness::*;
use std::time::Duration;

const A: &str = "192.168.1.80";
const B: &str = "192.168.1.81";
const PRINTER: &str = "192.168.1.82";

fn monitors() -> (Monitor, Monitor, FakeNet) {
    let (a, b) = (Monitor::element(5366), Monitor::omni(812));
    let net =
        FakeNet::new().http(A, a.clone()).http(B, b.clone()).mdns(a.mdns(A)).mdns(b.mdns(B)).mdns(printer(PRINTER));
    (a, b, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("awair").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn sensors(h: &Harness) -> usize {
    h.entity_ids().iter().filter(|e| e.starts_with("sensor.")).count()
}

#[test]
fn finds_monitors_and_reads_them() {
    let (_a, _b, net) = monitors();
    let h = started(net, json!({}));
    let t = h.find("sensor", "awair-element_5366-temp");
    assert_eq!(t, "sensor.awair_element_5366_temperature");
    assert_eq!(h.state(&t).state, "21.6");
    assert_eq!(h.attr(&t, "unit_of_measurement"), json!("°C"));
    assert_eq!(h.attr(&t, "device_class"), json!("temperature"));
    assert_eq!(h.state(&h.find("sensor", "awair-element_5366-score")).state, "88");
    assert_eq!(h.state(&h.find("sensor", "awair-element_5366-humid")).state, "51.4");
    let co2 = h.find("sensor", "awair-element_5366-co2");
    assert_eq!(h.state(&co2).state, "612");
    assert_eq!(h.attr(&co2, "unit_of_measurement"), json!("ppm"));
    assert_eq!(h.state(&h.find("sensor", "awair-element_5366-pm25")).state, "4");
    // The Omni also has light and sound; the Element doesn't.
    assert_eq!(h.state(&h.find("sensor", "awair-omni_812-lux")).state, "220.5");
    assert_eq!(h.state(&h.find("sensor", "awair-omni_812-spl_a")).state, "41.2");
    assert_eq!(sensors(&h), 9 + 11 + 1);
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}

#[test]
fn polls_and_goes_unavailable() {
    let (a, _b, net) = monitors();
    let mut h = started(net, json!({}));
    let co2 = h.find("sensor", "awair-element_5366-co2");
    a.state().data["co2"] = json!(1210);
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&co2).state, "1210");

    a.state().offline = true;
    h.advance(Duration::from_secs(90)).unwrap();
    assert_eq!(h.state(&co2).state, "unavailable");
    assert_eq!(h.state(&h.find("sensor", "awair-element_5366-temp")).state, "unavailable");
    a.state().offline = false;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&co2).state, "1210");
}

#[test]
fn local_api_turned_on_later() {
    let a = Monitor::element(7001);
    a.state().no_local_api = true;
    let net = FakeNet::new().http(A, a.clone());
    let mut h = started(net, json!({ "hosts": [A], "discover": false }));
    let status = h.find("sensor", "connection");
    assert_eq!(sensors(&h), 1);
    assert_eq!(h.state(&status).state, "needs_setup");
    let why = h.attr(&status, "error");
    assert!(why.as_str().unwrap().contains("192.168.1.80 isn't answering"), "{why}");
    assert!(why.as_str().unwrap().contains("Awair+ › Awair APIs › Local API"), "{why}");

    a.state().no_local_api = false;
    let found = h.call("awair.discover", &[], json!({})).unwrap().unwrap();
    assert_eq!(found, json!({ "found": 1, "devices": 1 }));
    assert_eq!(h.state(&h.find("sensor", "awair-element_7001-temp")).state, "21.6");
    assert_eq!(h.state(&status).state, "connected");
    assert_eq!(h.attr(&status, "error"), json!("Reading 1 monitor."));

    let mut bad = Harness::new("awair").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("discovery is off"));
}
