use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
const TOPIC: &str = "homeassistant/siren/chime/config";
fn config() -> Value {
    json!({"uniq_id":"chime","cmd_t":"chime/set","qos":2,"av_tones":[0,1,"1","doorbell"]})
}
fn discover(b: &Broker, c: &Value) {
    b.publish(TOPIC, &c.to_string(), true);
}
fn cache(h: &Harness) -> (String, Value) {
    let (k, v) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (k.clone(), serde_json::from_slice(v).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t == "chime/set").count()
}
fn sound(h: &mut Harness, id: &str) {
    h.call("siren.turn_on", &[id], json!({"tone":"doorbell","volume_level":0.25,"duration":10})).unwrap();
}
#[test]
fn siren_recovers_typed_options_without_sounding_and_explicit_toggle_uses_saved_state() {
    let b = Broker::new();
    let mut c = config();
    c["avty_t"] = json!("online");
    c["pl_off"] = json!("QUIET");
    c["cmd_off_tpl"] = json!("{{ state }}");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    b.publish("online", "online", false);
    tick(&mut h);
    for tone in [json!(0), json!(1), json!("1"), json!("doorbell")] {
        h.call("siren.turn_on", &[&id], json!({"tone":tone,"duration":0,"volume_level":0})).unwrap();
        let sent = sends(&b);
        let attrs = h.state(&id).attributes.clone();
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable");
        b.publish("online", "online", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "on");
        assert_eq!(h.attr(&id, "tone"), tone);
        assert_eq!(h.state(&id).attributes, attrs);
        assert_eq!(sends(&b), sent);
    }
    let saved = cache(&h).1;
    c["name"] = json!("Renamed chime");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    h.call("siren.toggle", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("chime/set").as_deref(), Some("QUIET"));
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(sends(&b), sent);
}
#[test]
fn optimistic_siren_reports_and_ack_order_survive_restart_including_unknown_reset() {
    let b = Broker::new();
    let mut c = config();
    c["stat_t"] = json!("chime/state");
    c["stat_val_tpl"] = json!("{{ value_json.siren }}");
    c["opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    sound(&mut h, &id);
    b.respond(|topic, _| {
        if topic == "chime/set" {
            vec![("chime/state".into(), r#"{"siren":{"state":"OFF","tone":0,"volume_level":0}}"#.into())]
        } else {
            vec![]
        }
    });
    sound(&mut h, &id);
    assert_eq!(h.state(&id).state, "off");
    for report in [None, Some(r#"{"siren":{"duration":20}}"#), Some(r#"{"siren":"None"}"#)] {
        if let Some(report) = report {
            b.publish("chime/state", report, false);
            tick(&mut h);
        }
        let state = h.state(&id).clone();
        let sent = sends(&b);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, state.state);
        assert_eq!(h.state(&id).attributes, state.attributes);
        assert_eq!(h.attr(&id, "tone"), 0);
        assert_eq!(h.attr(&id, "volume_level"), 0.0);
        assert_eq!(sends(&b), sent);
    }
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "duration"), 20);
    assert!(h.call("siren.toggle", &[&id], json!({})).is_err());
}
#[test]
fn reported_siren_and_disabled_options_do_not_restore_unsupported_readings() {
    for optimistic in [false, true] {
        let b = Broker::new();
        let mut c = config();
        c["stat_t"] = json!("chime/state");
        c["opt"] = json!(optimistic);
        c["sup_vol"] = json!(false);
        c["sup_dur"] = json!(false);
        c["av_tones"] = json!([]);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("siren", "chime");
        b.publish("chime/state", r#"{"state":"ON","tone":0,"volume_level":0.5,"duration":10}"#, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "on");
        if optimistic {
            assert_eq!(cache(&h).1["values"], json!({"state":"on"}));
        } else {
            assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
        }
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, if optimistic { "on" } else { "unknown" });
        for field in ["tone", "volume_level", "duration"] {
            assert_eq!(h.attr(&id, field), Value::Null);
        }
        assert_eq!(sends(&b), 0);
    }
}
#[test]
fn corrupt_siren_cache_is_atomic_and_valid_updates_clear_restore_errors() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    sound(&mut h, &id);
    let (key, saved) = cache(&h);
    for (field, value) in [
        ("state", "ON"),
        ("tone", "2"),
        ("tone", "\"bogus\""),
        ("tone", "true"),
        ("volume_level", "1.1"),
        ("volume_level", "\"0.5\""),
        ("duration", "-1"),
        ("duration", "1.5"),
        ("duration", "9007199254740992"),
        ("duration", "null"),
        ("unexpected", "1"),
    ] {
        let mut bad = saved.clone();
        bad["values"][field] = json!(value);
        h.host_mut().storage.insert(key.clone(), serde_json::to_vec(&bad).unwrap());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown", "{field}={value}");
        for field in ["tone", "duration", "volume_level"] {
            assert_eq!(h.attr(&id, field), Value::Null);
        }
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        assert!(h.call("siren.toggle", &[&id], json!({})).is_err());
        sound(&mut h, &id);
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    h.call("siren.turn_off", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "off");
    assert!(!h.host().storage.contains_key(&key));
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    h.host_mut().grants.storage_bytes = quota;
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_ne!(h.state(&id).state, "on");
    assert_eq!(sends(&b), sent);
}
#[test]
fn failed_siren_delivery_preserves_previous_accepted_options_without_retry() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    sound(&mut h, &id);
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("siren.turn_off", &[&id], json!({})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "tone"), "doorbell");
    assert_eq!(sends(&b), sent);
}
#[test]
fn siren_migration_preserves_estimates_and_contract_changes_identity_and_removal_clear_them() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    sound(&mut h, &id);
    let (key, saved) = cache(&h);
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    let mut env = json!({"dev":{"ids":"chime"},"o":{"name":"test"},"cmps":{"chime":config()}});
    env["cmps"]["chime"]["p"] = json!("siren");
    let topic = "homeassistant/device/chime/config";
    b.publish(topic, &env.to_string(), true);
    tick(&mut h);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    for (field, value) in [
        ("pl_off", json!("QUIET")),
        ("cmd_tpl", json!("{{ state }}")),
        ("cmd_off_tpl", json!("{{ value }}")),
        ("stat_on", json!("active")),
        ("av_tones", json!(["doorbell"])),
        ("sup_dur", json!(false)),
        ("sup_vol", json!(false)),
        ("cmd_t", json!("chime/new")),
        ("stat_t", json!("chime/state")),
        ("opt", json!(true)),
        ("stat_val_tpl", json!("{{ value }}")),
    ] {
        env["cmps"]["chime"][field] = value;
        b.publish(topic, &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key), "{field}");
        assert_ne!(h.state(&id).state, "on");
        h.call("siren.turn_on", &[&id], json!({})).unwrap();
    }
    env["cmps"]["chime"]["uniq_id"] = json!("replacement");
    b.publish(topic, &env.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let id = h.find("siren", "replacement");
    h.call("siren.turn_on", &[&id], json!({})).unwrap();
    let key = cache(&h).0;
    b.publish(topic, "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}
