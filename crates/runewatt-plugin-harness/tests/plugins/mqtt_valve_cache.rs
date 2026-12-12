use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
const TOPIC: &str = "homeassistant/valve/water/config";
fn config() -> Value {
    json!({"uniq_id":"water","cmd_t":"water/set","qos":2,"pl_stop":"HALT","dev_cla":"water"})
}
fn positioned() -> Value {
    let mut c = config();
    c["pos"] = json!(true);
    c["pos_clsd"] = json!(200);
    c["pos_open"] = json!(0);
    c
}
fn discover(b: &Broker, c: &Value) {
    b.publish(TOPIC, &c.to_string(), true);
}
fn cache(h: &Harness) -> (String, Value) {
    let (k, v) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (k.clone(), serde_json::from_slice(v).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t == "water/set").count()
}
fn set_position(h: &mut Harness, id: &str, position: u32) {
    h.call("valve.set_valve_position", &[id], json!({"position":position})).unwrap();
}
#[test]
fn binary_valve_recovers_custom_payload_estimates_without_replay_and_toggle_uses_restored_state() {
    let b = Broker::new();
    let mut c = config();
    c["pl_open"] = json!("FLOW");
    c["pl_cls"] = json!("SHUT");
    c["cmd_tpl"] = json!("P:{{ value }}");
    c["avty_t"] = json!("online");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("valve", "water");
    b.publish("online", "online", false);
    tick(&mut h);
    h.call("valve.open_valve", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("water/set").as_deref(), Some("P:FLOW"));
    let saved = cache(&h).1;
    assert_eq!(saved["values"], json!({"state":"open"}));
    let attrs = h.state(&id).attributes.clone();
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "open");
    assert_eq!(h.state(&id).attributes, attrs);
    assert_eq!(sends(&b), sent);
    c["name"] = json!("Renamed");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "open");
    assert_eq!(sends(&b), sent);
    h.call("valve.toggle", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("water/set").as_deref(), Some("P:SHUT"));
    h.restart().unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "closed");
    assert_eq!(h.attr(&id, "is_closed"), true);
}
#[test]
fn valve_positions_recover_normalized_values_zero_and_reset_without_rescaling() {
    for (closed, open) in [(200, 0), (-100, 100)] {
        let b = Broker::new();
        let mut c = positioned();
        c["pos_clsd"] = json!(closed);
        c["pos_open"] = json!(open);
        c["stat_t"] = json!("water/state");
        c["opt"] = json!(true);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("valve", "water");
        set_position(&mut h, &id, 30);
        assert_eq!(b.last_to("water/set"), Some((closed + (open - closed) * 30 / 100).to_string()));
        for (report, pos, state) in [
            (None, json!(30), "open"),
            (Some((closed + (open - closed) / 2).to_string()), json!(50), "open"),
            (Some((open + (open - closed)).to_string()), json!(100), "open"),
            (Some(closed.to_string()), json!(0), "closed"),
            (Some("None".into()), Value::Null, "unknown"),
        ] {
            if let Some(report) = report {
                b.publish("water/state", &report, false);
                tick(&mut h);
            }
            let sent = sends(&b);
            h.restart().unwrap();
            tick(&mut h);
            assert_eq!(h.state(&id).state, state);
            assert_eq!(h.attr(&id, "current_position"), pos);
            assert_eq!(sends(&b), sent);
        }
    }
}
#[test]
fn valve_report_order_and_direction_survive_restart_and_stop_does_not_invent_a_position() {
    let b = Broker::new();
    let mut c = positioned();
    c["stat_t"] = json!("water/state");
    c["opt"] = json!(true);
    c["val_tpl"] = json!("{{ value_json.report }}");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("valve", "water");
    set_position(&mut h, &id, 30);
    b.respond(|topic, _| {
        if topic == "water/set" {
            vec![("water/state".into(), r#"{"report":{"position":100,"state":"closing"}}"#.into())]
        } else {
            vec![]
        }
    });
    h.call("valve.open_valve", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "closing");
    assert_eq!(h.attr(&id, "current_position"), 50);
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "closing");
    assert_eq!(h.attr(&id, "current_position"), 50);
    assert_eq!(sends(&b), sent);
    h.call("valve.toggle", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("water/set").as_deref(), Some("HALT"));
    assert_eq!(h.state(&id).state, "closing");
    b.publish("water/state", r#"{"report":80}"#, false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "open");
    assert_eq!(h.attr(&id, "current_position"), 60);
    // The last movement direction still selects the opposite endpoint.
    h.call("valve.toggle", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("water/set").as_deref(), Some("0"));
}
#[test]
fn reported_readonly_and_stop_only_valves_do_not_restore_old_reports() {
    for mode in ["reported", "readonly", "stop_only"] {
        let b = Broker::new();
        let mut c = config();
        c["stat_t"] = json!("water/state");
        if mode != "reported" {
            c["opt"] = json!(true);
        }
        if mode == "readonly" {
            c.as_object_mut().unwrap().remove("cmd_t");
        }
        if mode == "stop_only" {
            c["pl_open"] = Value::Null;
            c["pl_cls"] = Value::Null;
        }
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("valve", "water");
        b.publish("water/state", "open", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "open");
        assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown", "{mode}");
        assert_eq!(sends(&b), 0);
    }
}
#[test]
fn corrupt_valve_snapshots_and_storage_failures_require_a_valid_update_to_recover() {
    let b = Broker::new();
    discover(&b, &positioned());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("valve", "water");
    set_position(&mut h, &id, 30);
    let (key, saved) = cache(&h);
    for (field, value) in [
        ("state", "OPEN"),
        ("position", "101"),
        ("position", "30.5"),
        ("position", "NaN"),
        ("last_direction", "stopped"),
        ("measured", "50"),
    ] {
        let mut bad = saved.clone();
        bad["values"][field] = json!(value);
        h.host_mut().storage.insert(key.clone(), serde_json::to_vec(&bad).unwrap());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(h.attr(&id, "current_position"), Value::Null);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        h.call("valve.stop_valve", &[&id], json!({})).unwrap();
        assert_eq!(cache(&h).1, bad);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        set_position(&mut h, &id, 30);
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    h.call("valve.close_valve", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "closed");
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    h.call("valve.stop_valve", &[&id], json!({})).unwrap();
    assert!(!h.host().storage.contains_key(&key));
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
}
#[test]
fn failed_valve_delivery_preserves_the_previous_accepted_position_without_replay() {
    let b = Broker::new();
    discover(&b, &positioned());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("valve", "water");
    set_position(&mut h, &id, 30);
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("valve.close_valve", &[&id], json!({})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_position"), 30);
    assert_eq!(sends(&b), sent);
}
#[test]
fn valve_migration_preserves_estimates_and_contract_identity_or_capability_changes_clear_them() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("valve", "water");
    h.call("valve.open_valve", &[&id], json!({})).unwrap();
    let (key, saved) = cache(&h);
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    let mut env = json!({"dev":{"ids":"water"},"o":{"name":"test"},"cmps":{"water":config()}});
    env["cmps"]["water"]["p"] = json!("valve");
    b.publish("homeassistant/device/water/config", &env.to_string(), true);
    tick(&mut h);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    for (field, value) in [
        ("dev_cla", json!("gas")),
        ("pl_cls", Value::Null),
        ("stat_open", json!("flowing")),
        ("cmd_tpl", json!("{{ value }}")),
        ("pos_clsd", json!(200)),
        ("cmd_t", json!("water/new")),
    ] {
        env["cmps"]["water"][field] = value;
        b.publish("homeassistant/device/water/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key), "{field}");
        assert_eq!(h.state(&id).state, "unknown");
        h.call("valve.open_valve", &[&id], json!({})).unwrap();
    }
    env["cmps"]["water"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/water/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let id = h.find("valve", "replacement");
    h.call("valve.open_valve", &[&id], json!({})).unwrap();
    let key = cache(&h).0;
    b.publish("homeassistant/device/water/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}
