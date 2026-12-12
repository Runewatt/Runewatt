use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
const TOPIC: &str = "homeassistant/humidifier/dry/config";
fn config() -> Value {
    json!({"uniq_id":"dry","qos":2,"cmd_t":"dry/power/set","hum_cmd_t":"dry/humidity/set",
        "mode_cmd_t":"dry/mode/set","modes":["auto","quiet"],"min_hum":30,"max_hum":70,
        "pl_on":"run","pl_off":"stop","cmd_tpl":"P:{{ value }}","hum_cmd_tpl":"H:{{ value }}",
        "pl_rst_hum":"forget-humidity","pl_rst_mode":"forget-mode","dev_cla":"dehumidifier",
        "curr_hum_t":"dry/current","act_t":"dry/action"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish(TOPIC, &c.to_string(), true);
}
fn reported(c: &mut Value) {
    c["stat_t"] = json!("dry/state");
    c["hum_stat_t"] = json!("dry/humidity");
    c["mode_stat_t"] = json!("dry/mode");
}
fn cache(h: &Harness) -> (String, Value) {
    let (k, v) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (k.clone(), serde_json::from_slice(v).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t.starts_with("dry/") && t.ends_with("/set")).count()
}
fn set_all(h: &mut Harness, id: &str) {
    h.call("humidifier.turn_on", &[id], json!({})).unwrap();
    h.call("humidifier.set_humidity", &[id], json!({"humidity":45.5})).unwrap();
    h.call("humidifier.set_mode", &[id], json!({"mode":"quiet"})).unwrap();
}
#[test]
fn humidifier_recovery_preserves_off_state_settings_without_replaying_commands_or_measured_humidity() {
    let b = Broker::new();
    let mut c = config();
    c["avty_t"] = json!("online");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    b.publish("online", "online", false);
    tick(&mut h);
    set_all(&mut h, &id);
    let attrs = h.state(&id).attributes.clone();
    assert_eq!(b.last_to("dry/power/set").as_deref(), Some("P:run"));
    assert_eq!(b.last_to("dry/humidity/set").as_deref(), Some("H:45.5"));
    b.publish("dry/current", "50", false);
    b.publish("dry/action", "drying", false);
    tick(&mut h);
    h.call("humidifier.turn_off", &[&id], json!({})).unwrap();
    let saved = cache(&h).1;
    assert_eq!(saved["values"], json!({"state":"off","humidity":"45.5","mode":"quiet"}));
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.state(&id).attributes, attrs);
    assert_eq!(sends(&b), sent);
    c["name"] = json!("Renamed");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    h.call("humidifier.toggle", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("dry/power/set").as_deref(), Some("P:run"));
    let sent = sends(&b);
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.state(&id).attributes, attrs);
    assert_eq!(sends(&b), sent);
}
#[test]
fn humidifier_mixed_reports_restore_only_mode_and_leave_power_and_target_unknown() {
    let b = Broker::new();
    let mut c = config();
    c["stat_t"] = json!("dry/state");
    c["hum_stat_t"] = json!("dry/humidity");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    set_all(&mut h, &id);
    b.publish("dry/state", "run", false);
    b.publish("dry/humidity", "60", false);
    tick(&mut h);
    assert_eq!(cache(&h).1["values"], json!({"mode":"quiet"}));
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "humidity"), Value::Null);
    assert_eq!(h.attr(&id, "mode"), "quiet");
    assert!(h.call("humidifier.toggle", &[&id], json!({})).is_err());
    assert_eq!(sends(&b), sent);
    b.publish("dry/state", "run", false);
    b.publish("dry/humidity", "60", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "humidity"), json!(60.0));
}
#[test]
fn forced_humidifier_reports_preserve_rounding_zero_resets_and_acknowledgment_order() {
    let b = Broker::new();
    let mut c = config();
    reported(&mut c);
    c["opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    set_all(&mut h, &id);
    b.publish("dry/humidity", "40.5", false);
    tick(&mut h);
    let saved = cache(&h).1;
    for (topic, bad) in [
        ("dry/state", "ON"),
        ("dry/humidity", "29"),
        ("dry/humidity", "71"),
        ("dry/humidity", "NaN"),
        ("dry/mode", "bad"),
    ] {
        b.publish(topic, bad, false);
        tick(&mut h);
    }
    assert_eq!(cache(&h).1, saved);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "humidity"), json!(40.0));
    c["min_hum"] = json!(0);
    discover(&b, &c);
    tick(&mut h);
    b.publish("dry/humidity", "0", false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "humidity"), json!(0.0));
    b.publish("dry/state", "None", false);
    b.publish("dry/humidity", "forget-humidity", false);
    b.publish("dry/mode", "forget-mode", false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "humidity"), Value::Null);
    assert_eq!(h.attr(&id, "mode"), Value::Null);
    b.respond(|topic, _| match topic {
        "dry/power/set" => vec![("dry/state".into(), "None".into())],
        "dry/humidity/set" => vec![("dry/humidity".into(), "44.5".into())],
        "dry/mode/set" => vec![("dry/mode".into(), "forget-mode".into())],
        _ => vec![],
    });
    set_all(&mut h, &id);
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "humidity"), json!(44.0));
    assert_eq!(h.attr(&id, "mode"), Value::Null);
    assert_eq!(sends(&b), sent);
}
#[test]
fn corrupt_humidifier_snapshots_and_failed_storage_leave_unknown_state_until_a_valid_update() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    set_all(&mut h, &id);
    let (key, saved) = cache(&h);
    for (role, value) in
        [("state", "ON"), ("humidity", "NaN"), ("humidity", "71"), ("mode", "bad"), ("current_humidity", "50")]
    {
        let mut bad = saved.clone();
        bad["values"][role] = json!(value);
        h.host_mut().storage.insert(key.clone(), bad.to_string().into_bytes());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(h.attr(&id, "humidity"), Value::Null);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        let sent = sends(&b);
        assert!(h.call("humidifier.toggle", &[&id], json!({})).is_err());
        assert_eq!(cache(&h).1, bad);
        assert_eq!(sends(&b), sent);
        set_all(&mut h, &id);
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    h.call("humidifier.turn_off", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "off");
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    assert!(h.call("humidifier.set_humidity", &[&id], json!({"humidity":25})).is_err());
    assert!(!h.host().storage.contains_key(&key));
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "humidity"), Value::Null);
}
#[test]
fn humidifier_migration_preserves_estimates_but_class_payload_source_and_bound_changes_clear_them() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    set_all(&mut h, &id);
    let (key, saved) = cache(&h);
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    let mut env = json!({"dev":{"ids":"dry"},"o":{"name":"test"},"cmps":{"dry":config()}});
    env["cmps"]["dry"]["p"] = json!("humidifier");
    b.publish("homeassistant/device/dry/config", &env.to_string(), true);
    tick(&mut h);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    for (field, value) in [
        ("dev_cla", json!("humidifier")),
        ("min_hum", json!(20)),
        ("pl_on", json!("start")),
        ("stat_val_tpl", json!("{{ value }}")),
        ("hum_cmd_t", json!("dry/new/set")),
        ("modes", json!(["auto", "quiet", "boost"])),
    ] {
        env["cmps"]["dry"][field] = value;
        b.publish("homeassistant/device/dry/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key), "{field}");
        assert_eq!(h.state(&id).state, "unknown");
        set_all(&mut h, &id);
    }
    env["cmps"]["dry"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/dry/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let id = h.find("humidifier", "replacement");
    set_all(&mut h, &id);
    let key = cache(&h).0;
    b.publish("homeassistant/device/dry/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}
#[test]
fn reported_humidifiers_wait_for_evidence_and_disabled_modes_are_not_cached() {
    let b = Broker::new();
    let mut c = config();
    reported(&mut c);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    set_all(&mut h, &id);
    b.publish("dry/state", "run", false);
    b.publish("dry/humidity", "60", false);
    b.publish("dry/mode", "quiet", false);
    tick(&mut h);
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "humidity"), Value::Null);
    assert_eq!(h.attr(&id, "mode"), Value::Null);
    c["opt"] = json!(true);
    c["modes"] = json!([]);
    discover(&b, &c);
    tick(&mut h);
    b.publish("dry/state", "run", false);
    b.publish("dry/humidity", "60", false);
    b.publish("dry/mode", "forget-mode", false);
    tick(&mut h);
    assert!(cache(&h).1["values"].get("mode").is_none());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "humidity"), json!(60.0));
    assert_eq!(h.attr(&id, "mode"), Value::Null);
}
#[test]
fn failed_humidifier_delivery_cannot_replace_or_replay_last_successful_settings() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    set_all(&mut h, &id);
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("humidifier.turn_off", &[&id], json!({})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "humidity"), json!(45.5));
    assert_eq!(sends(&b), sent);
}
