use runewatt_harness::fakes::zwave::Server;
use runewatt_harness::*;
use std::time::Duration;

const HOST: &str = "192.168.1.7";
const PORT: u16 = 3000;

fn start(s: &Server) -> Harness {
    let mut h = Harness::new("zwave-js")
        .config(json!({ "host": HOST, "port": PORT }))
        .net(FakeNet::new().tcp(HOST, PORT, s.session()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn uid(node: u64, vid: &str) -> String {
    format!("deadbeef.{node}.{vid}")
}

#[test]
fn nodes_become_entities() {
    let s = Server::new();
    let h = start(&s);
    assert_eq!(s.0.lock().unwrap().schema_set, Some(44));
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("8 nodes")), "{:?}", h.host().logs);

    let plug = h.find("switch", &uid(5, "0-37-currentValue-"));
    assert_eq!(plug, "switch.power_switch");
    assert_eq!(h.state(&plug).state, "off");
    let energy = h.find("sensor", &uid(5, "0-50-value-65537"));
    assert_eq!(energy, "sensor.power_switch_electric_consumption_kwh");
    assert_eq!((h.state(&energy).state.as_str(), h.attr(&energy, "unit_of_measurement")), ("12.34", json!("kWh")));

    let dimmer = h.find("light", &uid(7, "0-38-currentValue-"));
    assert_eq!(dimmer, "light.kitchen_dimmer");
    assert_eq!((h.state(&dimmer).state.as_str(), h.attr(&dimmer, "brightness")), ("on", json!(129)));

    assert_eq!(h.state(&h.find("sensor", &uid(9, "0-49-Air temperature-"))).state, "70.7");
    let motion = h.find("binary_sensor", &uid(9, "0-113-Home Security-Motion sensor status"));
    assert_eq!((motion.as_str(), h.state(&motion).state.as_str()), ("binary_sensor.hall_sensor_motion", "off"));
    assert_eq!(h.state(&h.find("sensor", &uid(9, "0-128-level-"))).state, "88");
    assert_eq!(h.state(&h.find("lock", &uid(12, "0-98-currentMode-"))).state, "locked");

    let t = h.find("climate", &uid(14, "0-64-mode-"));
    assert_eq!(h.state(&t).state, "heat");
    assert_eq!(
        (h.attr(&t, "temperature"), h.attr(&t, "current_temperature"), h.attr(&t, "hvac_action")),
        (json!(68.0), json!(66.5), json!("heating"))
    );
    assert_eq!(h.attr(&t, "temperature_unit"), "°F");

    assert_eq!(h.state(&h.find("cover", &uid(16, "0-102-currentState-"))).state, "closed");
    assert_eq!(h.state(&h.find("binary_sensor", &uid(18, "0-113-Access Control-Door state"))).state, "off");
}

#[test]
fn commands_round_trip() {
    let s = Server::new();
    let mut h = start(&s);
    let plug = h.find("switch", &uid(5, "0-37-currentValue-"));
    h.call("switch.turn_on", &[&plug], json!({})).unwrap();
    assert_eq!(s.value(5, 37, "targetValue"), json!(true));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "on");

    let dimmer = h.find("light", &uid(7, "0-38-currentValue-"));
    h.call("light.turn_on", &[&dimmer], json!({ "brightness": 255 })).unwrap();
    assert_eq!(s.value(7, 38, "targetValue"), json!(99));
    h.call("light.turn_off", &[&dimmer], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&dimmer).state, "off");
    h.call("light.turn_on", &[&dimmer], json!({})).unwrap();
    assert_eq!(s.value(7, 38, "targetValue"), json!(255), "255 = previous level");

    let lock = h.find("lock", &uid(12, "0-98-currentMode-"));
    h.call("lock.unlock", &[&lock], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&lock).state, "unlocked");

    let t = h.find("climate", &uid(14, "0-64-mode-"));
    h.call("climate.set_temperature", &[&t], json!({ "temperature": 70 })).unwrap();
    assert_eq!(s.setpoint(14, 1), json!(70.0));
    h.call("climate.set_hvac_mode", &[&t], json!({ "hvac_mode": "heat_cool" })).unwrap();
    h.call("climate.set_temperature", &[&t], json!({ "target_temp_low": 67, "target_temp_high": 77 })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(
        (h.state(&t).state.as_str(), h.attr(&t, "target_temp_low"), h.attr(&t, "target_temp_high")),
        ("heat_cool", json!(67.0), json!(77.0))
    );

    let garage = h.find("cover", &uid(16, "0-102-currentState-"));
    h.call("cover.open_cover", &[&garage], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&garage).state, "open");
}

#[test]
fn reports_scenes_and_node_health() {
    let s = Server::new();
    let mut h = start(&s);
    s.report(9, 113, "Home Security", Some(json!("Motion sensor status")), json!(8));
    s.report(18, 113, "Access Control", Some(json!("Door state")), json!(22));
    s.report(5, 50, "value", Some(json!(66049)), json!(1530.2));
    s.event(json!({ "source": "node", "event": "value notification", "nodeId": 7, "args": { "commandClass": 91, "endpoint": 0, "property": "scene", "propertyKey": "001", "value": 3 } }));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("binary_sensor", &uid(9, "0-113-Home Security-Motion sensor status"))).state, "on");
    assert_eq!(h.state(&h.find("binary_sensor", &uid(18, "0-113-Access Control-Door state"))).state, "on");
    assert_eq!(h.state(&h.find("sensor", &uid(5, "0-50-value-66049"))).state, "1530.2");
    assert!(
        h.host()
            .fired
            .iter()
            .any(|(t, d)| t == "zwave_js_server_central_scene" && d["node_id"] == 7 && d["action"] == "KeyPressed2x"),
        "{:?}",
        h.host().fired
    );

    let plug = h.find("switch", &uid(5, "0-37-currentValue-"));
    s.event(json!({ "source": "node", "event": "dead", "nodeId": 5, "oldStatus": 4 }));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "unavailable");
    s.event(json!({ "source": "node", "event": "alive", "nodeId": 5, "oldStatus": 3 }));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "off");
}

#[test]
fn s2_inclusion_with_pin_then_exclusion() {
    let s = Server::new();
    let mut h = start(&s);
    let r = h.call("zwave_js_server.include", &[], json!({ "pin": "54321" })).unwrap().unwrap();
    assert!(r["status"].as_str().unwrap().contains("inclusion started"));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(s.0.lock().unwrap().granted, Some(json!({ "securityClasses": [1, 7], "clientSideAuth": false })));
    assert_eq!(s.0.lock().unwrap().pin_received.as_deref(), Some("54321"));
    let new = h.find("switch", &uid(20, "0-37-currentValue-"));
    assert_eq!(h.state(&new).state, "on");
    assert!(
        h.host()
            .fired
            .iter()
            .any(|(t, d)| t == "zwave_js_server_inclusion" && d["stage"] == "added" && d["node_id"] == 20)
    );

    h.call("zwave_js_server.exclude", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(!h.entity_ids().contains(&new));
}

#[test]
fn inclusion_asks_for_the_pin_when_not_given() {
    let s = Server::new();
    let mut h = start(&s);
    h.call("zwave_js_server.include", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(h.host().fired.iter().any(|(t, d)| t == "zwave_js_server_inclusion"
        && d["stage"] == "pin_needed"
        && d["dsk"].as_str().unwrap().starts_with("-12345")));
    assert!(h.call("zwave_js_server.provide_pin", &[], json!({ "pin": "12" })).unwrap_err().contains("5 digits"));
    h.call("zwave_js_server.provide_pin", &[], json!({ "pin": "54321" })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("switch", &uid(20, "0-37-currentValue-"))).state, "on");
}

#[test]
fn reconnect_and_driver_not_ready() {
    let s = Server::new();
    s.0.lock().unwrap().driver_ready = false;
    let mut h = start(&s);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("lost Z-Wave JS")), "{:?}", h.host().logs);
    assert!(h.entity_ids().is_empty());
    s.0.lock().unwrap().driver_ready = true;
    h.advance(Duration::from_secs(16)).unwrap();
    let plug = h.find("switch", &uid(5, "0-37-currentValue-"));
    let n = h.entity_ids().len();

    s.kick();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "unavailable");
    s.report(5, 37, "currentValue", None, json!(true));
    h.advance(Duration::from_secs(16)).unwrap();
    assert_eq!(h.state(&plug).state, "on");
    assert_eq!(h.entity_ids().len(), n);
}
