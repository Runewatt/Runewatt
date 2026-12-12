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
    assert_eq!(h.entity_ids().len(), 14, "same entities, no duplicates: {:?}", h.entity_ids());
}

#[test]
fn old_server_is_refused_clearly() {
    let s = Server::new();
    s.0.lock().unwrap().schema_version = 5;
    let h = start(&s);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("too old")));
    assert_eq!(h.entity_ids(), vec![h.find("sensor", "connection")]);
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
}

#[test]
fn setup_checks_current_session_without_commissioning_or_control() {
    let s = Server::new();
    let mut h = start(&s);
    let status = h.find("sensor", "connection");
    assert_eq!(h.state(&status).state, "connected");
    assert_eq!(h.attr(&status, "node_count"), 7);
    s.0.lock().unwrap().commands.clear();
    h.call("matter_server.test_connection", &[], json!({})).unwrap();
    let commands = s.0.lock().unwrap().commands.clone();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0]["command"], "get_nodes");
    assert_eq!(h.state(&status).state, "connected");
    assert_eq!(h.entity_ids().len(), 14);
}

#[test]
fn setup_refuses_invalid_snapshots_without_deleting_existing_devices() {
    let s = Server::new();
    let mut h = start(&s);
    let ids = h.entity_ids();
    let node = s.0.lock().unwrap().nodes[&1].clone();
    for result in [json!(null), json!({}), json!([{"node_id":1}]), json!([node.clone(), node])] {
        s.0.lock().unwrap().node_list = Some(result);
        assert!(h.call("matter_server.test_connection", &[], json!({})).is_err());
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
        assert_eq!(h.entity_ids(), ids);
        s.0.lock().unwrap().node_list = None;
        h.call("matter_server.test_connection", &[], json!({})).unwrap();
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    }
    // An actual empty fabric is a valid connection, and removes disappeared devices.
    s.0.lock().unwrap().node_list = Some(json!([]));
    h.call("matter_server.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.entity_ids(), vec![h.find("sensor", "connection")]);
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}

#[test]
fn setup_recovers_from_server_errors_missing_replies_and_schema_mismatch() {
    let s = Server::new();
    let mut h = start(&s);
    for missing in [false, true] {
        if missing {
            s.0.lock().unwrap().omit_command = Some("get_nodes".into());
        } else {
            s.0.lock().unwrap().fail_command = Some("get_nodes".into());
        }
        assert!(h.call("matter_server.test_connection", &[], json!({})).is_err());
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
        assert!(h.crashed.is_none());
        s.0.lock().unwrap().omit_command = None;
        s.0.lock().unwrap().fail_command = None;
        h.call("matter_server.test_connection", &[], json!({})).unwrap();
    }
    for info in [json!({"compressed_fabric_id":null}), json!({"min_supported_schema_version":12})] {
        s.0.lock().unwrap().info_overrides = info;
        s.kick();
        h.advance(Duration::from_secs(1)).unwrap();
        assert!(h.call("matter_server.test_connection", &[], json!({})).is_err());
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
        s.0.lock().unwrap().info_overrides = json!({});
        h.call("matter_server.test_connection", &[], json!({})).unwrap();
    }
}

#[test]
fn setup_accepts_current_server_schema_and_keeps_credentials_out_of_diagnostics() {
    let s = Server::new();
    s.0.lock().unwrap().schema_version = 15;
    s.0.lock().unwrap().info_overrides = json!({"min_supported_schema_version":11,"wifi_credentials_set":true,"thread_credentials_set":true,"wifi_ssid":"private-ssid","password":"private-password"});
    let mut h = start(&s);
    h.call("matter_server.test_connection", &[], json!({})).unwrap();
    let status = h.find("sensor", "connection");
    assert_eq!(h.attr(&status, "wifi_credentials_set"), true);
    assert_eq!(h.attr(&status, "thread_credentials_set"), true);
    assert_eq!(h.attr(&status, "schema_version"), 15);
    assert!(h.attr(&status, "wifi_ssid").is_null());
    assert!(h.attr(&status, "password").is_null());
}

#[test]
fn setup_processes_events_but_bounds_a_noisy_server() {
    let s = Server::new();
    let mut h = start(&s);
    s.0.lock().unwrap().before_reply = vec![json!({"event":"node_event","data":{"node_id":1,"event_id":42}})];
    h.call("matter_server.test_connection", &[], json!({})).unwrap();
    assert!(h.host().fired.iter().any(|(name, _)| name == "matter_server_event"));
    s.0.lock().unwrap().before_reply = vec![json!({"event":"ignored"}); 257];
    assert!(h.call("matter_server.test_connection", &[], json!({})).is_err());
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
    assert!(h.crashed.is_none());
    h.call("matter_server.test_connection", &[], json!({})).unwrap();
}

#[test]
fn setup_recovers_after_correcting_an_unreachable_address() {
    let s = Server::new();
    let mut h = start(&s);
    h.reconfigure(json!({"host":"192.168.250.250","port":5580})).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
    assert!(h.call("matter_server.test_connection", &[], json!({})).is_err());
    h.reconfigure(json!({"host":HOST,"port":PORT})).unwrap();
    h.call("matter_server.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    assert_eq!(h.entity_ids().len(), 14);
}
