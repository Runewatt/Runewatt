use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
const TOPIC: &str = "homeassistant/cover/blind/config";
fn config() -> Value {
    json!({"uniq_id":"blind","cmd_t":"blind/set","qos":2,
        "set_pos_t":"blind/position/set","pos_clsd":200,"pos_open":0,
        "tilt_cmd_t":"blind/tilt/set","tilt_min":0,"tilt_max":180,
        "tilt_strt_ang":-90,"tilt_end_ang":90})
}
fn discover(b: &Broker, c: &Value) {
    b.publish(TOPIC, &c.to_string(), true);
}
fn cache(h: &Harness) -> (String, Value) {
    let (k, v) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (k.clone(), serde_json::from_slice(v).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t.starts_with("blind/") && t.ends_with("/set")).count()
}
fn set_both(h: &mut Harness, id: &str) {
    h.call("cover.set_cover_position", &[id], json!({"position":30})).unwrap();
    h.call("cover.set_cover_tilt_position", &[id], json!({"tilt_position":75})).unwrap();
}
#[test]
fn cover_recovery_preserves_normalized_positions_and_nearest_tilt_end_without_commands() {
    let b = Broker::new();
    let mut c = config();
    c["avty_t"] = json!("online");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    b.publish("online", "online", false);
    tick(&mut h);
    set_both(&mut h, &id);
    assert_eq!(b.last_to("blind/position/set").as_deref(), Some("140"));
    assert_eq!(b.last_to("blind/tilt/set").as_deref(), Some("135"));
    let saved = cache(&h).1;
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
    assert_eq!(h.state(&id).attributes, attrs);
    assert_eq!(sends(&b), sent);
    h.call("cover.close_cover_tilt", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("blind/tilt/set").as_deref(), Some("180"));
    h.call("cover.toggle", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "closed");
    assert_eq!(h.attr(&id, "current_position"), 0);
    h.restart().unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "closed");
    assert_eq!(h.attr(&id, "current_tilt_position"), 100);
    assert_eq!(h.attr(&id, "current_position"), 0);
    h.call("cover.open_cover", &[&id], json!({})).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "open");
    assert_eq!(h.attr(&id, "current_position"), 100);
}
#[test]
fn combined_cover_reports_disable_tilt_estimates_across_restart_without_restoring_reported_positions() {
    let b = Broker::new();
    let mut c = config();
    c["pos_t"] = json!("blind/position");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    set_both(&mut h, &id);
    assert_eq!(cache(&h).1["values"], json!({"tilt":"75"}));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "current_position"), Value::Null);
    assert_eq!(h.attr(&id, "current_tilt_position"), 75);
    b.publish("blind/position", r#"{"position":100,"tilt_position":90}"#, false);
    tick(&mut h);
    assert_eq!(cache(&h).1["values"], json!({"tilt_reported":"true"}));
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "current_position"), Value::Null);
    assert_eq!(h.attr(&id, "current_tilt_position"), Value::Null);
    assert_eq!(sends(&b), sent);
    h.call("cover.set_cover_tilt_position", &[&id], json!({"tilt_position":20})).unwrap();
    assert_eq!(h.attr(&id, "current_tilt_position"), Value::Null);
    c["tilt_opt"] = json!(true);
    discover(&b, &c);
    tick(&mut h);
    b.publish("blind/position", r#"{"position":100,"tilt_position":90}"#, false);
    tick(&mut h);
    h.call("cover.set_cover_tilt_position", &[&id], json!({"tilt_position":20})).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_tilt_position"), 20);
    assert_eq!(h.attr(&id, "current_position"), Value::Null);
}
#[test]
fn forced_cover_reports_preserve_stopped_reconciliation_resets_and_acknowledgment_order() {
    let b = Broker::new();
    let mut c = config();
    c["stat_t"] = json!("blind/state");
    c["pos_t"] = json!("blind/position");
    c["tilt_status_t"] = json!("blind/tilt");
    c["opt"] = json!(true);
    c["tilt_opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    b.publish("blind/position", "200", false);
    b.publish("blind/state", "stopped", false);
    b.publish("blind/tilt", "0", false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "closed");
    assert_eq!(h.attr(&id, "current_tilt_position"), 0);
    b.publish("blind/position", "150", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "open");
    let saved = cache(&h).1;
    for (topic, payload) in
        [("blind/state", "bad"), ("blind/position", "NaN"), ("blind/position", "201"), ("blind/tilt", "181")]
    {
        b.publish(topic, payload, false);
        tick(&mut h);
    }
    assert_eq!(cache(&h).1, saved);
    b.respond(|topic, _| {
        if topic == "blind/position/set" {
            vec![("blind/position".into(), "100".into()), ("blind/state".into(), "None".into())]
        } else {
            vec![]
        }
    });
    h.call("cover.set_cover_position", &[&id], json!({"position":75})).unwrap();
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "current_position"), 50);
    assert_eq!(sends(&b), sent);
}
#[test]
fn cover_corrupt_cache_full_storage_and_stop_commands_do_not_create_estimates() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    set_both(&mut h, &id);
    let (key, saved) = cache(&h);
    for (field, value) in
        [("pos", "NaN"), ("tilt", "101"), ("state", "stopped"), ("tilt_reported", "true"), ("extra", "x")]
    {
        let mut bad = saved.clone();
        bad["values"][field] = json!(value);
        h.host_mut().storage.insert(key.clone(), bad.to_string().into_bytes());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(h.attr(&id, "current_position"), Value::Null);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        h.call("cover.stop_cover", &[&id], json!({})).unwrap();
        assert_eq!(cache(&h).1, bad);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        set_both(&mut h, &id);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    h.call("cover.close_cover", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "closed");
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    h.call("cover.stop_cover_tilt", &[&id], json!({})).unwrap();
    assert!(!h.host().storage.contains_key(&key));
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
}
#[test]
fn failed_cover_delivery_preserves_prior_snapshot_without_replay() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    set_both(&mut h, &id);
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("cover.set_cover_position", &[&id], json!({"position":80})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_position"), 30);
    assert_eq!(sends(&b), sent);
}
#[test]
fn cover_migration_preserves_estimates_but_source_ranges_and_capability_changes_invalidate_them() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    set_both(&mut h, &id);
    let (key, saved) = cache(&h);
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    let mut env = json!({"dev":{"ids":"blind"},"o":{"name":"test"},"cmps":{"blind":config()}});
    env["cmps"]["blind"]["p"] = json!("cover");
    b.publish("homeassistant/device/blind/config", &env.to_string(), true);
    tick(&mut h);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    for (field, value) in [
        ("pos_clsd", json!(300)),
        ("tilt_end_ang", json!(60)),
        ("set_pos_tpl", json!("{{ value }}")),
        ("pl_open", Value::Null),
        ("set_pos_t", json!("blind/new/set")),
    ] {
        env["cmps"]["blind"][field] = value;
        b.publish("homeassistant/device/blind/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key), "{field}");
        assert_eq!(h.state(&id).state, "unknown");
        set_both(&mut h, &id);
    }
    env["cmps"]["blind"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/blind/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let id = h.find("cover", "replacement");
    set_both(&mut h, &id);
    let key = cache(&h).0;
    b.publish("homeassistant/device/blind/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}
#[test]
fn reported_and_readonly_cover_fields_do_not_restore_as_estimates() {
    let b = Broker::new();
    let mut c = config();
    c["stat_t"] = json!("blind/state");
    c["pos_t"] = json!("blind/position");
    c["tilt_status_t"] = json!("blind/tilt");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    for (topic, value) in [("blind/state", "open"), ("blind/position", "150"), ("blind/tilt", "90")] {
        b.publish(topic, value, false);
    }
    tick(&mut h);
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "current_position"), Value::Null);
    assert_eq!(h.attr(&id, "current_tilt_position"), Value::Null);
    c["opt"] = json!(true);
    c["tilt_opt"] = json!(true);
    for key in ["cmd_t", "set_pos_t", "tilt_cmd_t"] {
        c.as_object_mut().unwrap().remove(key);
    }
    discover(&b, &c);
    tick(&mut h);
    b.publish("blind/position", "100", false);
    b.publish("blind/tilt", "0", false);
    tick(&mut h);
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_position"), Value::Null);
}
