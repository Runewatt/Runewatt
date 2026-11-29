use runewatt_harness::fakes::bacnet::*;
use runewatt_harness::*;
use std::time::Duration;

const ROUTER: &str = "192.168.1.80";
const THERMOSTAT: &str = "192.168.1.81";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("bacnet").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

/// An air handler on BACnet/IP, which is also the router to an MS/TP bus with a VAV box on it.
fn plant() -> (Device, Device, FakeNet) {
    let ahu = Device::new(1001, "AHU-1")
        .analog(ANALOG_INPUT, 1, "Supply air temperature", 13.5, 62)
        .analog(ANALOG_INPUT, 2, "Fan power", 1.2, 48)
        .binary(BINARY_INPUT, 1, "Filter alarm", false)
        .binary(BINARY_OUTPUT, 1, "Supply fan", true)
        .analog(ANALOG_OUTPUT, 1, "Chilled water valve", 35.0, 98)
        .multi(MULTI_STATE_INPUT, 1, "Mode", 2, &["Off", "Heating", "Cooling"])
        .multi(MULTI_STATE_OUTPUT, 1, "Fan speed", 1, &["Low", "Medium", "High"])
        .analog(ANALOG_VALUE, 1, "Setpoint", 21.0, 62);
    let vav = Device::new(2001, "VAV-101").behind_router(5, 0x12).analog(ANALOG_INPUT, 1, "Zone temperature", 22.4, 62);
    vav.state().big_list = true;
    let site = Site(vec![ahu.clone(), vav.clone()]);
    let net = FakeNet::new().udp_replying_to(ROUTER, PORT, PORT, site.responder());
    (ahu, vav, net)
}

#[test]
fn finds_devices_and_their_points() {
    let (ahu, vav, net) = plant();
    let mut h = started(net, json!({}));

    let supply = h.find("sensor", "1001-analog-input-1");
    assert_eq!(supply, "sensor.ahu_1_supply_air_temperature");
    assert_eq!(h.state(&supply).state, "13.5");
    assert_eq!(h.attr(&supply, "unit_of_measurement"), json!("°C"));
    assert_eq!(h.attr(&supply, "device_class"), json!("temperature"));
    let power = h.find("sensor", "1001-analog-input-2");
    assert_eq!(h.state(&power).state, "1.2");
    assert_eq!(h.attr(&power, "unit_of_measurement"), json!("kW"));
    assert_eq!(h.state(&h.find("binary_sensor", "1001-binary-input-1")).state, "off");
    let mode = h.find("sensor", "1001-multi-state-input-1");
    assert_eq!(h.state(&mode).state, "Heating");
    assert_eq!(h.attr(&mode, "options"), json!(["Off", "Heating", "Cooling"]));
    // Values are read-only unless the settings say otherwise.
    assert_eq!(h.state(&h.find("sensor", "1001-analog-value-1")).state, "21");

    // The VAV box behind the router, whose object list had to be read an entry at a time.
    let zone = h.find("sensor", "2001-analog-input-1");
    assert_eq!(zone, "sensor.vav_101_zone_temperature");
    assert_eq!(h.state(&zone).state, "22.4");

    // Outputs are controls, written at priority 8.
    let fan = h.find("switch", "1001-binary-output-1");
    assert_eq!(h.state(&fan).state, "on");
    h.call("switch.turn_off", &[&fan], json!({})).unwrap();
    assert_eq!(h.state(&fan).state, "off");
    assert_eq!(ahu.state().writes.last(), Some(&((BINARY_OUTPUT, 1), Val::Binary(false), Some(8))));
    let valve = h.find("number", "1001-analog-output-1");
    assert_eq!(h.state(&valve).state, "35");
    assert_eq!(h.attr(&valve, "max"), json!(100.0));
    h.call("number.set_value", &[&valve], json!({ "value": 50 })).unwrap();
    assert_eq!(h.state(&valve).state, "50");
    let speed = h.find("select", "1001-multi-state-output-1");
    assert_eq!(h.state(&speed).state, "Low");
    h.call("select.select_option", &[&speed], json!({ "option": "high" })).unwrap();
    assert_eq!(h.state(&speed).state, "High");
    assert_eq!(ahu.value(MULTI_STATE_OUTPUT, 1), Val::State(3));
    let e = h.call("select.select_option", &[&speed], json!({ "option": "Turbo" })).unwrap_err();
    assert!(e.contains("isn't one of Low, Medium, High"), "{e}");

    // Changes show at the next poll, which reads each device's points in one request.
    ahu.set(ANALOG_INPUT, 1, Val::Real(12.25));
    vav.set(ANALOG_INPUT, 1, Val::Real(23.0));
    let before = ahu.state().requests;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&supply).state, "12.25");
    assert_eq!(h.state(&zone).state, "23");
    assert_eq!(ahu.state().requests - before, 1);
}

#[test]
fn values_as_controls_and_outages() {
    let tstat = Device::new(3001, "Lobby thermostat").analog(ANALOG_VALUE, 1, "Setpoint", 21.0, 62).binary(
        BINARY_VALUE,
        1,
        "Occupied",
        true,
    );
    tstat.state().objects.get_mut(&(BINARY_VALUE, 1)).unwrap().writable = false;
    let net = FakeNet::new().udp_replying_to(THERMOSTAT, PORT, PORT, Site(vec![tstat.clone()]).responder());
    let config = json!({ "hosts": [THERMOSTAT], "discover": false, "writable_values": true, "priority": 12 });
    let mut h = started(net, config);

    let setpoint = h.find("number", "3001-analog-value-1");
    h.call("number.set_value", &[&setpoint], json!({ "value": 22.5 })).unwrap();
    assert_eq!(h.state(&setpoint).state, "22.5");
    assert_eq!(tstat.state().writes.last(), Some(&((ANALOG_VALUE, 1), Val::Real(22.5), Some(12))));
    let occupied = h.find("switch", "3001-binary-value-1");
    let e = h.call("switch.turn_off", &[&occupied], json!({})).unwrap_err();
    assert!(e.contains("binary-value 1: it can't be written"), "{e}");
    assert_eq!(h.state(&occupied).state, "on");

    // Three silent polls and it's unavailable; back when it answers again.
    tstat.state().offline = true;
    for _ in 0..3 {
        let _ = h.advance(Duration::from_secs(30));
    }
    assert_eq!(h.state(&setpoint).state, "unavailable");
    tstat.state().offline = false;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&setpoint).state, "22.5");
}

#[test]
fn changes_pushed_by_the_devices() {
    let (ahu, vav, net) = plant();
    let udp = net.udp_handle();
    let mut h = started(net, json!({}));
    // Every point is subscribed to, for 10 minutes, the VAV box's through the router too.
    assert_eq!(ahu.state().subscriptions.len(), 8);
    assert_eq!(ahu.state().subscriptions[0], ((ANALOG_INPUT, 1), 600));
    assert_eq!(vav.state().subscriptions, vec![((ANALOG_INPUT, 1), 600)]);

    // A change shows within a second, without waiting for the poll.
    let supply = h.find("sensor", "1001-analog-input-1");
    let zone = h.find("sensor", "2001-analog-input-1");
    let fan = h.find("switch", "1001-binary-output-1");
    let mode = h.find("sensor", "1001-multi-state-input-1");
    let polls = ahu.state().requests;
    ahu.set(ANALOG_INPUT, 1, Val::Real(14.75));
    ahu.set(BINARY_OUTPUT, 1, Val::Binary(false));
    ahu.set(MULTI_STATE_INPUT, 1, Val::State(3));
    vav.set(ANALOG_INPUT, 1, Val::Real(21.5));
    for (dev, kind) in [(&ahu, ANALOG_INPUT), (&ahu, BINARY_OUTPUT), (&ahu, MULTI_STATE_INPUT), (&vav, ANALOG_INPUT)] {
        udp.stray(ROUTER, PORT, &dev.notification(kind, 1));
    }
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(ahu.state().requests, polls);
    assert_eq!(h.state(&supply).state, "14.75");
    assert_eq!(h.state(&fan).state, "off");
    assert_eq!(h.state(&mode).state, "Cooling");
    assert_eq!(h.state(&zone).state, "21.5");

    // A notification arriving while it waits for an answer isn't lost.
    ahu.set(ANALOG_INPUT, 1, Val::Real(15.0));
    udp.stray(ROUTER, PORT, &ahu.notification(ANALOG_INPUT, 1));
    let valve = h.find("number", "1001-analog-output-1");
    h.call("number.set_value", &[&valve], json!({ "value": 40 })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&supply).state, "15");

    // Subscriptions are renewed before they run out.
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(vav.state().subscriptions.len(), 2);
}

#[test]
fn older_devices() {
    let tstat = Device::new(3001, "Lobby thermostat").analog(ANALOG_INPUT, 1, "Temperature", 20.5, 62).analog(
        ANALOG_INPUT,
        2,
        "Humidity",
        41.0,
        98,
    );
    tstat.state().no_cov = true;
    tstat.state().no_multiple = true;
    let net = FakeNet::new().udp_replying_to(THERMOSTAT, PORT, PORT, Site(vec![tstat.clone()]).responder());
    let mut h = started(net, json!({ "hosts": [THERMOSTAT], "discover": false }));
    assert!(tstat.state().subscriptions.is_empty());
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("changes pushed for 0 of 2 points")));
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("reading its points one at a time (unrecognized service)")));
    let temp = h.find("sensor", "3001-analog-input-1");
    tstat.set(ANALOG_INPUT, 1, Val::Real(21.0));
    let before = tstat.state().requests;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&temp).state, "21");
    assert_eq!(h.state(&h.find("sensor", "3001-analog-input-2")).state, "41");
    // One request per point, and ReadPropertyMultiple isn't asked again.
    assert_eq!(tstat.state().requests - before, 2);

    // Turned off: nothing is subscribed to.
    let (ahu, _vav, net) = plant();
    started(net, json!({ "cov": false }));
    assert!(ahu.state().subscriptions.is_empty());
}

#[test]
fn explains_settings_it_cant_use() {
    let mut h = Harness::new("bacnet").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(h.init().unwrap_err().contains("no device addresses are set"));
}
