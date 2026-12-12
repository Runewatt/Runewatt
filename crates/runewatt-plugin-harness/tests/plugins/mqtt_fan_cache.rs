use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
const TOPIC: &str = "homeassistant/fan/fan/config";
fn config() -> Value {
    json!({"uniq_id":"fan","cmd_t":"fan/power/set","pl_on":"run","pl_off":"stop","qos":2,
    "pct_cmd_t":"fan/speed/set","spd_rng_min":3,"spd_rng_max":5,"pct_cmd_tpl":"speed={{ value }}",
    "dir_cmd_t":"fan/direction/set","osc_cmd_t":"fan/oscillation/set","pl_osc_on":"yes","pl_osc_off":"no",
    "pr_mode_cmd_t":"fan/preset/set","pr_modes":["quiet","breeze"],"json_attr_t":"details"})
}
fn reported(c: &mut Value) {
    for (key, topic) in [
        ("stat_t", "fan/state"),
        ("pct_stat_t", "fan/speed"),
        ("dir_stat_t", "fan/direction"),
        ("osc_stat_t", "fan/oscillation"),
        ("pr_mode_stat_t", "fan/preset"),
    ] {
        c[key] = json!(topic);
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
    b.published().iter().filter(|(t, _)| t.starts_with("fan/") && t.ends_with("/set")).count()
}
fn set_all(h: &mut Harness, id: &str) {
    h.call("fan.turn_on", &[id], json!({"percentage":66})).unwrap();
    h.call("fan.set_direction", &[id], json!({"direction":"reverse"})).unwrap();
    h.call("fan.oscillate", &[id], json!({"oscillating":false})).unwrap();
    h.call("fan.set_preset_mode", &[id], json!({"preset_mode":"quiet"})).unwrap();
}
#[test]
fn fan_recovery_preserves_hidden_speed_direction_false_oscillation_and_preset_without_replay() {
    let b = Broker::new();
    let mut c = config();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    set_all(&mut h, &id);
    let attrs = h.state(&id).attributes.clone();
    h.call("fan.turn_off", &[&id], json!({})).unwrap();
    let saved = cache(&h).1;
    let sent = sends(&b);
    c["name"] = json!("Renamed");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "percentage"), 0);
    assert_eq!(h.attr(&id, "direction"), "reverse");
    assert_eq!(h.attr(&id, "oscillating"), false);
    assert_eq!(h.attr(&id, "preset_mode"), "quiet");
    assert_eq!(sends(&b), sent);
    h.call("fan.turn_on", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).attributes, attrs);
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    let sent = sends(&b);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).attributes, attrs);
    assert_eq!(sends(&b), sent);
    h.call("fan.increase_speed", &[&id], json!({})).unwrap();
    assert_eq!(h.attr(&id, "percentage"), 100);
    assert_eq!(b.last_to("fan/speed/set").as_deref(), Some("speed=5"));
}
#[test]
fn mixed_fans_restore_only_estimated_fields_and_wait_for_reported_power_and_speed() {
    let b = Broker::new();
    let mut c = config();
    c["stat_t"] = json!("fan/state");
    c["pct_stat_t"] = json!("fan/speed");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    set_all(&mut h, &id);
    b.publish("fan/state", "run", false);
    b.publish("fan/speed", "4", false);
    tick(&mut h);
    assert_eq!(cache(&h).1["values"], json!({"direction":"reverse","oscillation":"false","preset":"quiet"}));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "percentage"), Value::Null);
    assert_eq!(h.attr(&id, "direction"), "reverse");
    assert_eq!(h.attr(&id, "preset_mode"), "quiet");
    let sent = sends(&b);
    assert!(h.call("fan.increase_speed", &[&id], json!({})).is_err());
    assert_eq!(sends(&b), sent);
    b.publish("fan/state", "run", false);
    b.publish("fan/speed", "4", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "percentage"), 66);
}
#[test]
fn forced_fan_estimates_preserve_normalized_reports_resets_and_zero_speed() {
    let b = Broker::new();
    let mut c = config();
    reported(&mut c);
    c["opt"] = json!(true);
    c["pl_rst_pct"] = json!("reset-speed");
    c["pl_rst_pr_mode"] = json!("reset-preset");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    set_all(&mut h, &id);
    b.publish("fan/speed", "4", false);
    tick(&mut h);
    let saved = cache(&h).1;
    for (topic, bad) in [
        ("fan/state", "invalid"),
        ("fan/speed", "6"),
        ("fan/speed", "NaN"),
        ("fan/direction", "back"),
        ("fan/oscillation", "maybe"),
        ("fan/preset", "unknown"),
    ] {
        b.publish(topic, bad, false);
        tick(&mut h);
    }
    assert_eq!(cache(&h).1, saved);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "percentage"), 66);
    b.publish("fan/speed", "2", false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "percentage"), 0);
    b.publish("fan/speed", "reset-speed", false);
    b.publish("fan/preset", "reset-preset", false);
    b.publish("fan/state", "None", false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "percentage"), Value::Null);
    assert_eq!(h.attr(&id, "preset_mode"), Value::Null);
}
#[test]
fn fresh_fan_reports_during_acknowledgment_win_over_estimates_and_remain_saved() {
    let b = Broker::new();
    let mut c = config();
    reported(&mut c);
    c["opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    b.publish("fan/state", "run", false);
    b.publish("fan/speed", "4", false);
    tick(&mut h);
    b.respond(|topic, _| if topic == "fan/speed/set" { vec![("fan/speed".into(), "4".into())] } else { vec![] });
    h.call("fan.set_percentage", &[&id], json!({"percentage":100})).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "percentage"), 66);
    b.respond(|topic, _| if topic == "fan/preset/set" { vec![("fan/preset".into(), "None".into())] } else { vec![] });
    h.call("fan.set_preset_mode", &[&id], json!({"preset_mode":"quiet"})).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "preset_mode"), Value::Null);
}
#[test]
fn fan_storage_errors_survive_noops_and_bad_cache_cannot_create_valid_state() {
    let b = Broker::new();
    let c = config();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    set_all(&mut h, &id);
    let (key, saved) = cache(&h);
    for (role, value) in [
        ("pct", "101"),
        ("pct", "NaN"),
        ("state", "on"),
        ("direction", "back"),
        ("oscillation", "1"),
        ("preset", "missing"),
        ("unexpected", "x"),
    ] {
        let mut invalid = saved.clone();
        invalid["values"][role] = json!(value);
        h.host_mut().storage.insert(key.clone(), invalid.to_string().into_bytes());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        let sent = sends(&b);
        h.call("fan.increase_speed", &[&id], json!({"percentage_step":0})).unwrap();
        assert_eq!(cache(&h).1, invalid);
        assert_eq!(sends(&b), sent);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        set_all(&mut h, &id);
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    h.call("fan.oscillate", &[&id], json!({"oscillating":true})).unwrap();
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    assert_eq!(h.attr(&id, "oscillating"), true);
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    h.call("fan.decrease_speed", &[&id], json!({"percentage_step":0})).unwrap();
    assert!(!h.host().storage.contains_key(&key));
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "direction"), Value::Null);
    assert_eq!(h.attr(&id, "oscillating"), Value::Null);
}
#[test]
fn failed_fan_commands_do_not_replace_prior_estimates_or_replay_after_restart() {
    let b = Broker::new();
    let c = config();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    set_all(&mut h, &id);
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("fan.set_direction", &[&id], json!({"direction":"forward"})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "direction"), "reverse");
    assert_eq!(sends(&b), sent);
}
#[test]
fn fan_migration_preserves_availability_gated_estimates_but_source_and_capability_edits_clear_them() {
    let b = Broker::new();
    let mut c = config();
    c["avty_t"] = json!("online");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    b.publish("online", "online", false);
    tick(&mut h);
    set_all(&mut h, &id);
    let (key, saved) = cache(&h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "percentage"), 66);
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    c["p"] = json!("fan");
    let mut env = json!({"dev":{"ids":"fan"},"o":{"name":"test"},"cmps":{"fan":c}});
    b.publish("homeassistant/device/fan/config", &env.to_string(), true);
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    for (field, value) in [
        ("stat_val_tpl", json!("{{ value }}")),
        ("pct_cmd_t", json!("fan/new/set")),
        ("spd_rng_max", json!(6)),
        ("pl_on", json!("start")),
        ("pr_modes", json!(["quiet", "breeze", "boost"])),
    ] {
        env["cmps"]["fan"][field] = value;
        b.publish("homeassistant/device/fan/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key), "{field}");
        set_all(&mut h, &id);
    }
    env["cmps"]["fan"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/fan/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let replacement = h.find("fan", "replacement");
    set_all(&mut h, &replacement);
    let key = cache(&h).0;
    b.publish("homeassistant/device/fan/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}
#[test]
fn reported_fans_and_readonly_fields_are_not_restored_as_estimates() {
    let b = Broker::new();
    let mut c = config();
    reported(&mut c);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    b.publish("fan/state", "run", false);
    b.publish("fan/speed", "4", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "percentage"), 66);
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "percentage"), Value::Null);
    c["opt"] = json!(true);
    c.as_object_mut().unwrap().remove("pct_cmd_t");
    discover(&b, &c);
    tick(&mut h);
    b.publish("fan/state", "run", false);
    b.publish("fan/speed", "4", false);
    tick(&mut h);
    assert!(cache(&h).1["values"].get("pct").is_none());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "percentage"), Value::Null);
}
