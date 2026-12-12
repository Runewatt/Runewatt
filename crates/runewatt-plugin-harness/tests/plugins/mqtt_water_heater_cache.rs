use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
const TOPIC: &str = "homeassistant/water_heater/tank/config";
fn config() -> Value {
    json!({"uniq_id":"tank","qos":2,"temp_cmd_t":"tank/temperature/set","mode_cmd_t":"tank/mode/set",
    "pow_cmd_t":"tank/power/set","temp_unit":"F","min_temp":110,"max_temp":140,"initial":112,
    "modes":["off","eco","boost"],"temp_cmd_tpl":"T:{{ value }}","mode_cmd_tpl":"M:{{ value }}",
    "curr_temp_t":"tank/current"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish(TOPIC, &c.to_string(), true);
}
fn cache(h: &Harness) -> (String, Value) {
    let (k, v) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (k.clone(), serde_json::from_slice(v).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t.starts_with("tank/") && t.ends_with("/set")).count()
}
fn set(h: &mut Harness, id: &str) {
    h.call("water_heater.set_temperature", &[id], json!({"temperature":124.5,"operation_mode":"eco"})).unwrap();
}
#[test]
fn water_heater_recovery_keeps_native_targets_and_mode_without_commands_or_tank_measurements() {
    let b = Broker::new();
    let mut c = config();
    c["avty_t"] = json!("online");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    b.publish("online", "online", false);
    tick(&mut h);
    set(&mut h, &id);
    let attrs = h.state(&id).attributes.clone();
    assert_eq!(b.last_to("tank/temperature/set").as_deref(), Some("T:124.5"));
    assert_eq!(b.last_to("tank/mode/set").as_deref(), Some("M:eco"));
    b.publish("tank/current", "80", false);
    tick(&mut h);
    let saved = cache(&h).1;
    assert_eq!(saved["values"], json!({"mode":"eco","temperature":"124.5"}));
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "eco");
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
    assert_eq!(h.state(&id).attributes, attrs);
    assert_eq!(sends(&b), sent);
    h.call("water_heater.turn_off", &[&id], json!({})).unwrap();
    assert_eq!(cache(&h).1, saved);
    assert_eq!(h.state(&id).state, "eco", "power does not prove the resulting operating mode");
    h.call("water_heater.set_operation_mode", &[&id], json!({"operation_mode":"off"})).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "temperature"), json!(124.5));
}
#[test]
fn mixed_water_heaters_recover_only_the_field_without_a_report_topic() {
    for reported_role in ["mode", "temperature"] {
        let b = Broker::new();
        let mut c = config();
        c[format!("{reported_role}_state_topic")] = json!(format!("tank/{reported_role}"));
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("water_heater", "tank");
        set(&mut h, &id);
        b.publish(&format!("tank/{reported_role}"), if reported_role == "mode" { "boost" } else { "130" }, false);
        tick(&mut h);
        assert!(cache(&h).1["values"].get(reported_role).is_none());
        let sent = sends(&b);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(sends(&b), sent);
        if reported_role == "mode" {
            assert_eq!(h.state(&id).state, "unknown");
            assert_eq!(h.attr(&id, "temperature"), json!(124.5));
        } else {
            assert_eq!(h.state(&id).state, "eco");
            assert_eq!(h.attr(&id, "temperature"), Value::Null);
        }
    }
}
#[test]
fn forced_water_heater_reports_preserve_values_below_command_bounds_and_explicit_resets() {
    let b = Broker::new();
    let mut c = config();
    c["opt"] = json!(true);
    c["mode_stat_t"] = json!("tank/mode");
    c["temp_stat_t"] = json!("tank/temperature");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    b.publish("tank/temperature", " 80.25 ", false);
    b.publish("tank/mode", "boost", false);
    tick(&mut h);
    let saved = cache(&h).1;
    for (topic, bad) in [
        ("tank/temperature", "NaN"),
        ("tank/temperature", "-500"),
        ("tank/temperature", "10001"),
        ("tank/mode", "boost "),
    ] {
        b.publish(topic, bad, false);
        tick(&mut h);
    }
    assert_eq!(cache(&h).1, saved);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "temperature"), json!(80.25));
    assert_eq!(h.attr(&id, "temperature_unit"), "°F");
    assert_eq!(h.state(&id).state, "boost");
    b.publish("tank/mode", "None", false);
    b.publish("tank/temperature", "None", false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "temperature"), Value::Null);
    b.respond(|topic, _| match topic {
        "tank/mode/set" => vec![("tank/mode".into(), "None".into())],
        "tank/temperature/set" => vec![("tank/temperature".into(), "95.5".into())],
        _ => vec![],
    });
    set(&mut h, &id);
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "temperature"), json!(95.5));
    assert_eq!(sends(&b), sent);
}
#[test]
fn water_heater_bad_cache_and_power_commands_do_not_hide_storage_failures_or_recreate_defaults() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    set(&mut h, &id);
    let (key, saved) = cache(&h);
    for (role, value) in
        [("mode", "bad"), ("temperature", "NaN"), ("temperature", "-500"), ("current_temperature", "80")]
    {
        let mut bad = saved.clone();
        bad["values"][role] = json!(value);
        h.host_mut().storage.insert(key.clone(), bad.to_string().into_bytes());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(h.attr(&id, "temperature"), Value::Null);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        h.call("water_heater.turn_off", &[&id], json!({})).unwrap();
        assert_eq!(cache(&h).1, bad);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        set(&mut h, &id);
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    h.call("water_heater.set_temperature", &[&id], json!({"temperature":126})).unwrap();
    assert_eq!(h.attr(&id, "temperature"), json!(126.0));
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    h.call("water_heater.turn_on", &[&id], json!({})).unwrap();
    assert!(!h.host().storage.contains_key(&key));
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "temperature"), json!(112.0));
}
#[test]
fn water_heater_migration_preserves_estimates_but_unit_source_and_choice_changes_clear_them() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    set(&mut h, &id);
    let (key, saved) = cache(&h);
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    let mut env = json!({"dev":{"ids":"tank"},"o":{"name":"test"},"cmps":{"tank":config()}});
    env["cmps"]["tank"]["p"] = json!("water_heater");
    b.publish("homeassistant/device/tank/config", &env.to_string(), true);
    tick(&mut h);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    for (field, value) in [
        ("temp_unit", json!("C")),
        ("temp_cmd_t", json!("tank/new/set")),
        ("temp_cmd_tpl", json!("{{ value }}")),
        ("initial", json!(114)),
        ("modes", json!(["off", "eco", "boost", "gas"])),
    ] {
        env["cmps"]["tank"][field] = value;
        b.publish("homeassistant/device/tank/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key), "{field}");
        assert_eq!(h.state(&id).state, "off");
        set(&mut h, &id);
    }
    env["cmps"]["tank"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/tank/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let id = h.find("water_heater", "replacement");
    set(&mut h, &id);
    let key = cache(&h).0;
    b.publish("homeassistant/device/tank/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}
#[test]
fn reported_readonly_and_power_only_water_heaters_do_not_restore_estimates() {
    let b = Broker::new();
    let mut c = config();
    c["mode_stat_t"] = json!("tank/mode");
    c["temp_stat_t"] = json!("tank/temperature");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    set(&mut h, &id);
    b.publish("tank/mode", "eco", false);
    b.publish("tank/temperature", "125", false);
    tick(&mut h);
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "temperature"), Value::Null);
    c["opt"] = json!(true);
    c.as_object_mut().unwrap().remove("mode_cmd_t");
    c.as_object_mut().unwrap().remove("temp_cmd_t");
    discover(&b, &c);
    tick(&mut h);
    b.publish("tank/mode", "boost", false);
    b.publish("tank/temperature", "130", false);
    tick(&mut h);
    h.call("water_heater.turn_off", &[&id], json!({})).unwrap();
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "temperature"), Value::Null);
}
#[test]
fn failed_water_heater_delivery_does_not_replace_or_replay_prior_settings() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    set(&mut h, &id);
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("water_heater.set_temperature", &[&id], json!({"temperature":130})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "temperature"), json!(124.5));
    assert_eq!(sends(&b), sent);
}
