use runewatt_harness::fakes::matter::Server;
use runewatt_harness::*;
use std::time::Duration;

const HOST: &str = "192.168.1.6";
const PORT: u16 = 5580;
const F: &str = "2906c908d115d362";

fn start(s: &Server) -> Harness {
    let mut h = Harness::new("matter")
        .config(json!({ "host": HOST, "port": PORT }))
        .net(FakeNet::new().tcp(HOST, PORT, s.session()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn uid(node: u64, ep: u64, kind: &str) -> String {
    format!("{F}-{node}-{ep}-{kind}")
}

#[test]
fn nodes_become_entities() {
    let s = Server::new();
    let h = start(&s);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("7 nodes")), "{:?}", h.host().logs);

    let lamp = h.find("light", &uid(1, 1, "light"));
    assert_eq!(lamp, "light.reading_lamp");
    assert_eq!(h.state(&lamp).state, "on");
    assert_eq!(h.attr(&lamp, "brightness"), json!(128));
    assert_eq!(h.attr(&lamp, "color_temp_kelvin"), json!(2703));
    let plug = h.find("switch", &uid(2, 1, "switch"));
    assert_eq!(h.state(&plug).state, "off");
    assert_eq!(h.state(&h.find("lock", &uid(3, 1, "lock"))).state, "locked");
    assert_eq!(h.state(&h.find("sensor", &uid(3, 1, "battery"))).state, "85");
    let blind = h.find("cover", &uid(4, 1, "cover"));
    assert_eq!((h.state(&blind).state.as_str(), h.attr(&blind, "current_position")), ("open", json!(75)));

    let t = h.find("climate", &uid(5, 1, "climate"));
    assert_eq!(h.state(&t).state, "heat");
    assert_eq!(h.attr(&t, "current_temperature"), json!(20.5));
    assert_eq!(h.attr(&t, "temperature"), json!(20.0));
    assert_eq!(h.attr(&t, "hvac_action"), "heating");
    assert_eq!(h.state(&h.find("sensor", &uid(5, 1, "humidity"))).state, "44");

    let door = h.find("binary_sensor", &uid(6, 1, "contact"));
    assert_eq!(h.state(&door).state, "off", "BooleanState true = contact = closed");

    // Bridged endpoints get their own devices and names.
    let motion = h.find("binary_sensor", &uid(7, 3, "occupancy"));
    assert_eq!(motion, "binary_sensor.hall_motion_occupancy");
    assert_eq!(h.state(&motion).state, "off");
    assert_eq!(h.state(&h.find("sensor", &uid(7, 3, "illuminance"))).state, "100");
    assert_eq!(h.state(&h.find("sensor", &uid(7, 4, "temperature"))).state, "12.34");
    assert_eq!(h.find("sensor", &uid(7, 4, "humidity")), "sensor.patio_climate_humidity");
}

#[test]
fn commands_and_attribute_reports() {
    let s = Server::new();
    let mut h = start(&s);
    let lamp = h.find("light", &uid(1, 1, "light"));
    h.call("light.turn_on", &[&lamp], json!({ "brightness": 255, "color_temp_kelvin": 4000, "transition": 1.5 }))
        .unwrap();
    assert_eq!((s.attr(1, "1/8/0"), s.attr(1, "1/768/7")), (json!(254), json!(250)));
    let cmd =
        s.0.lock()
            .unwrap()
            .commands
            .iter()
            .rev()
            .find(|c| c["args"]["command_name"] == "MoveToLevelWithOnOff")
            .cloned()
            .unwrap();
    assert_eq!(cmd["args"]["payload"]["transitionTime"], json!(15));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&lamp, "brightness"), json!(255));
    assert_eq!(h.attr(&lamp, "color_temp_kelvin"), json!(4000));
    h.call("light.turn_off", &[&lamp], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&lamp).state, "off");

    let lock = h.find("lock", &uid(3, 1, "lock"));
    h.call("lock.unlock", &[&lock], json!({})).unwrap(); // the fake rejects untimed DoorLock invokes
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&lock).state, "unlocked");

    let blind = h.find("cover", &uid(4, 1, "cover"));
    h.call("cover.set_cover_position", &[&blind], json!({ "position": 30 })).unwrap();
    assert_eq!(s.attr(4, "1/258/14"), json!(7000));
    h.call("cover.close_cover", &[&blind], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&blind).state, "closed");

    let t = h.find("climate", &uid(5, 1, "climate"));
    h.call("climate.set_temperature", &[&t], json!({ "temperature": 21.5 })).unwrap();
    assert_eq!(s.attr(5, "1/513/18"), json!(2150));
    assert_eq!(h.attr(&t, "temperature"), json!(21.5));
    h.call("climate.set_hvac_mode", &[&t], json!({ "hvac_mode": "heat_cool" })).unwrap();
    assert_eq!(s.attr(5, "1/513/28"), json!(1));
    assert_eq!((h.attr(&t, "target_temp_low"), h.attr(&t, "target_temp_high")), (json!(21.5), json!(25.0)));

    // Device-side reports.
    s.report(6, "1/69/0", json!(false));
    s.report(7, "3/1030/0", json!(1));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("binary_sensor", &uid(6, 1, "contact"))).state, "on");
    assert_eq!(h.state(&h.find("binary_sensor", &uid(7, 3, "occupancy"))).state, "on");
}

#[test]
fn commissioning_is_async_and_adds_the_node() {
    let s = Server::new();
    let mut h = start(&s);
    h.call("matter_server.set_wifi", &[], json!({ "ssid": "home", "password": "pw" })).unwrap();
    assert_eq!(s.0.lock().unwrap().wifi, Some(("home".into(), "pw".into())));
    assert!(
        h.call("matter_server.commission", &[], json!({ "code": "12345" })).unwrap_err().contains("doesn't look like")
    );
    // A wrong (but well-formed) code fails asynchronously.
    let r = h.call("matter_server.commission", &[], json!({ "code": "1111-111-1111" })).unwrap().unwrap();
    assert_eq!(r["status"], "commissioning started");
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("invalid setup code")));
    // The code as printed on the device, dashes and all.
    h.call("matter_server.commission", &[], json!({ "code": "3497-011-2332" })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    let strip = h.find("switch", &uid(8, 1, "switch"));
    assert_eq!(h.state(&strip).state, "on");
    assert!(
        h.host()
            .fired
            .iter()
            .any(|(t, d)| t == "matter_server_commissioning" && d["success"] == true && d["node_id"] == 8)
    );

    h.call("matter_server.remove", &[], json!({ "node_id": 8 })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(!h.entity_ids().contains(&strip));
}

#[test]
fn availability_and_reconnect() {
    let s = Server::new();
    let mut h = start(&s);
    let plug = h.find("switch", &uid(2, 1, "switch"));
    s.set_available(2, false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "unavailable");
    s.set_available(2, true);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "off");

    s.kick();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "unavailable");
    s.report(2, "1/6/0", json!(true)); // changed while we were away
    h.advance(Duration::from_secs(16)).unwrap();
    assert_eq!(h.state(&plug).state, "on");
    assert_eq!(h.entity_ids().len(), 13, "same entities, no duplicates: {:?}", h.entity_ids());
}

#[test]
fn old_server_is_refused_clearly() {
    let s = Server::new();
    s.0.lock().unwrap().schema_version = 5;
    let h = start(&s);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("too old")));
    assert!(h.entity_ids().is_empty());
}
