use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
const TOPIC: &str = "homeassistant/climate/hvac/config";
const REPORTS: &[(&str, &str)] = &[
    ("mode_stat_t", "mode"),
    ("temp_stat_t", "temp"),
    ("temp_lo_stat_t", "low"),
    ("temp_hi_stat_t", "high"),
    ("fan_mode_stat_t", "fan"),
    ("pr_mode_stat_t", "preset"),
    ("swing_mode_stat_t", "swing"),
    ("swing_h_mode_stat_t", "horizontal"),
    ("hum_stat_t", "humidity"),
];
fn config() -> Value {
    json!({"uniq_id":"hvac","qos":2,"mode_cmd_t":"hvac/mode/set","modes":["off","heat","cool","heat_cool"],
    "temp_unit":"F","min_temp":50,"max_temp":90,"initial":68,"temp_step":0.5,
    "temp_cmd_t":"hvac/temp/set","temp_lo_cmd_t":"hvac/low/set","temp_hi_cmd_t":"hvac/high/set",
    "fan_mode_cmd_t":"hvac/fan/set","fan_modes":["auto","quiet","high"],
    "pr_mode_cmd_t":"hvac/preset/set","pr_modes":["eco","comfort"],
    "swing_mode_cmd_t":"hvac/swing/set","swing_modes":["off","vertical"],
    "swing_h_mode_cmd_t":"hvac/horizontal/set","swing_h_modes":["off","wide"],
    "hum_cmd_t":"hvac/humidity/set","curr_temp_t":"hvac/current","curr_hum_t":"hvac/current_humidity","act_t":"hvac/action"})
}
fn reported(c: &mut Value) {
    for (key, role) in REPORTS {
        c[*key] = json!(format!("hvac/{role}"));
    }
}
fn discover(b: &Broker, c: &Value) {
    b.publish(TOPIC, &c.to_string(), true);
}
fn cache(h: &Harness) -> (String, Value) {
    let (k, v) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (k.clone(), serde_json::from_slice(v).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t.starts_with("hvac/") && t.ends_with("/set")).count()
}
fn set_all(h: &mut Harness, id: &str) {
    for (service, data) in [
        ("set_temperature", json!({"temperature":72,"hvac_mode":"heat"})),
        ("set_temperature", json!({"target_temp_low":65,"target_temp_high":78,"hvac_mode":"heat_cool"})),
        ("set_fan_mode", json!({"fan_mode":"quiet"})),
        ("set_preset_mode", json!({"preset_mode":"eco"})),
        ("set_swing_mode", json!({"swing_mode":"vertical"})),
        ("set_swing_horizontal_mode", json!({"swing_horizontal_mode":"wide"})),
        ("set_humidity", json!({"humidity":45})),
    ] {
        h.call(&format!("climate.{service}"), &[id], data).unwrap();
    }
}
#[test]
fn climate_recovery_preserves_hidden_targets_and_last_mode_without_replaying_hvac_commands() {
    let b = Broker::new();
    let mut c = config();
    c["avty_t"] = json!("online");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    b.publish("online", "online", false);
    tick(&mut h);
    set_all(&mut h, &id);
    let attrs = h.state(&id).attributes.clone();
    h.call("climate.turn_off", &[&id], json!({})).unwrap();
    let saved = cache(&h).1;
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
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(sends(&b), sent);
    h.call("climate.turn_on", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("hvac/mode/set").as_deref(), Some("heat_cool"));
    h.call("climate.set_hvac_mode", &[&id], json!({"hvac_mode":"heat"})).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "temperature"), json!(72.0));
    assert_eq!(h.attr(&id, "target_temp_low"), Value::Null);
    h.call("climate.set_hvac_mode", &[&id], json!({"hvac_mode":"heat_cool"})).unwrap();
    assert_eq!(h.attr(&id, "temperature"), Value::Null);
    assert_eq!(h.attr(&id, "target_temp_low"), json!(65.0));
    assert_eq!(h.attr(&id, "target_temp_high"), json!(78.0));
}
#[test]
fn climate_mixed_fields_restore_estimates_without_restoring_measurements_or_reported_modes() {
    let b = Broker::new();
    let mut c = config();
    c["mode_stat_t"] = json!("hvac/mode");
    c["temp_stat_t"] = json!("hvac/temp");
    c["fan_mode_stat_t"] = json!("hvac/fan");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    set_all(&mut h, &id);
    for (role, value) in [
        ("mode", "heat_cool"),
        ("temp", "80"),
        ("fan", "high"),
        ("current", "74.2"),
        ("current_humidity", "48.5"),
        ("action", "heating"),
    ] {
        b.publish(&format!("hvac/{role}"), value, false);
    }
    tick(&mut h);
    let saved = cache(&h).1;
    for role in ["mode", "last_mode", "temp", "fan", "curr", "current_humidity", "action"] {
        assert!(saved["values"].get(role).is_none(), "{role}");
    }
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    for attr in ["current_temperature", "current_humidity", "hvac_action", "fan_mode", "temperature"] {
        assert_eq!(h.attr(&id, attr), Value::Null);
    }
    // The last single-target report selected the single setpoint. The stored range
    // remains inactive until an explicit range command or new range report.
    assert_eq!(h.attr(&id, "target_temp_low"), Value::Null);
    assert_eq!(saved["values"]["low"], "65");
    assert_eq!(saved["values"]["high"], "78");
    assert_eq!(h.attr(&id, "preset_mode"), "eco");
    assert_eq!(sends(&b), sent);
    h.call("climate.set_temperature", &[&id], json!({"target_temp_low":66})).unwrap();
    assert_eq!(h.attr(&id, "target_temp_low"), json!(66.0));
    assert_eq!(h.attr(&id, "target_temp_high"), json!(78.0));
    b.publish("hvac/mode", "heat", false);
    b.publish("hvac/temp", "80", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "temperature"), json!(80.0));
}
#[test]
fn forced_climate_reports_preserve_native_values_and_resets_without_default_temperatures() {
    let b = Broker::new();
    let mut c = config();
    reported(&mut c);
    c["opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    set_all(&mut h, &id);
    // Valid reports may be outside the command range; do not clamp them on recovery.
    b.publish("hvac/temp", "120", false);
    b.publish("hvac/humidity", "0", false);
    b.publish("hvac/current", "75", false);
    tick(&mut h);
    let saved = cache(&h).1;
    for (role, value) in [("temp", "NaN"), ("temp", "-500"), ("humidity", "101"), ("mode", "bad"), ("fan", "bad")] {
        b.publish(&format!("hvac/{role}"), value, false);
        tick(&mut h);
    }
    assert_eq!(cache(&h).1, saved);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "temperature"), json!(120.0));
    assert_eq!(h.attr(&id, "temperature_unit"), "°F");
    assert_eq!(h.attr(&id, "humidity"), json!(0.0));
    assert_eq!(h.attr(&id, "current_temperature"), Value::Null);
    for (_, role) in REPORTS {
        b.publish(&format!("hvac/{role}"), "None", false);
    }
    tick(&mut h);
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    for attr in [
        "temperature",
        "target_temp_low",
        "target_temp_high",
        "fan_mode",
        "swing_mode",
        "swing_horizontal_mode",
        "humidity",
    ] {
        assert_eq!(h.attr(&id, attr), Value::Null, "{attr}");
    }
    assert_eq!(h.attr(&id, "preset_mode"), "none");
    assert_eq!(sends(&b), sent);
}
#[test]
fn climate_fresh_reports_and_resets_during_acknowledgment_win_after_restart() {
    let b = Broker::new();
    let mut c = config();
    reported(&mut c);
    c["opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    set_all(&mut h, &id);
    b.respond(|topic, _| match topic {
        "hvac/mode/set" => vec![("hvac/mode".into(), "None".into())],
        "hvac/temp/set" => vec![("hvac/temp".into(), "74".into())],
        "hvac/preset/set" => vec![("hvac/preset".into(), "None".into())],
        _ => vec![],
    });
    h.call("climate.set_temperature", &[&id], json!({"temperature":71,"hvac_mode":"heat"})).unwrap();
    h.call("climate.set_preset_mode", &[&id], json!({"preset_mode":"comfort"})).unwrap();
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "temperature"), json!(74.0));
    assert_eq!(h.attr(&id, "preset_mode"), "none");
    assert_eq!(sends(&b), sent);
}
#[test]
fn climate_invalid_cache_and_failed_storage_do_not_turn_resets_into_default_setpoints() {
    let b = Broker::new();
    let mut c = config();
    c["power_command_topic"] = json!("hvac/power/set");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    set_all(&mut h, &id);
    let (key, saved) = cache(&h);
    for (role, value) in
        [("temp", "NaN"), ("low", "-500"), ("mode", "bad"), ("last_mode", "off"), ("setpoints", "bad"), ("curr", "75")]
    {
        let mut bad = saved.clone();
        bad["values"][role] = json!(value);
        h.host_mut().storage.insert(key.clone(), bad.to_string().into_bytes());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(h.attr(&id, "temperature"), Value::Null);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        h.call("climate.turn_off", &[&id], json!({})).unwrap();
        assert_eq!(cache(&h).1, bad);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        set_all(&mut h, &id);
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    h.call("climate.set_humidity", &[&id], json!({"humidity":50})).unwrap();
    assert_eq!(h.attr(&id, "humidity"), json!(50.0));
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    h.call("climate.turn_on", &[&id], json!({})).unwrap();
    assert!(!h.host().storage.contains_key(&key));
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "temperature"), json!(68.0));
}
#[test]
fn climate_migration_preserves_estimates_but_unit_source_and_capability_changes_clear_them() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    set_all(&mut h, &id);
    let (key, saved) = cache(&h);
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    let mut env = json!({"dev":{"ids":"hvac"},"o":{"name":"test"},"cmps":{"hvac":config()}});
    env["cmps"]["hvac"]["p"] = json!("climate");
    b.publish("homeassistant/device/hvac/config", &env.to_string(), true);
    tick(&mut h);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    for (field, value) in [
        ("temp_unit", json!("C")),
        ("temp_cmd_t", json!("hvac/new/set")),
        ("temp_cmd_tpl", json!("{{ value }}")),
        ("max_temp", json!(95)),
        ("fan_modes", json!(["auto", "quiet", "high", "boost"])),
    ] {
        env["cmps"]["hvac"][field] = value;
        b.publish("homeassistant/device/hvac/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key), "{field}");
        assert_eq!(h.state(&id).state, "off");
        set_all(&mut h, &id);
    }
    env["cmps"]["hvac"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/hvac/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let id = h.find("climate", "replacement");
    set_all(&mut h, &id);
    let key = cache(&h).0;
    b.publish("homeassistant/device/hvac/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}
#[test]
fn reported_and_readonly_climate_fields_never_restore_as_estimates() {
    let b = Broker::new();
    let mut c = config();
    reported(&mut c);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    set_all(&mut h, &id);
    b.publish("hvac/mode", "heat", false);
    b.publish("hvac/temp", "72", false);
    tick(&mut h);
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "temperature"), Value::Null);
    c["opt"] = json!(true);
    c.as_object_mut().unwrap().retain(|key, _| !key.ends_with("cmd_t"));
    discover(&b, &c);
    tick(&mut h);
    b.publish("hvac/mode", "heat", false);
    b.publish("hvac/temp", "72", false);
    tick(&mut h);
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "temperature"), Value::Null);
}
#[test]
fn climate_failed_delivery_keeps_prior_estimates_and_never_replays_them() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    set_all(&mut h, &id);
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("climate.set_hvac_mode", &[&id], json!({"hvac_mode":"off"})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "heat_cool");
    assert_eq!(sends(&b), sent);
}
