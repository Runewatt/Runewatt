use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
const CASES: &[(&str, &str, &str)] = &[
    ("date", "2028-02-29", "2028-02-29"),
    ("time", "07:30:12.123456", "07:30:12.123456"),
    ("datetime", "2026-11-01T01:30:12.123456-05:00", "2026-11-01T06:30:12.123456Z"),
];
fn cfg(domain: &str) -> Value {
    json!({"uniq_id":domain,"cmd_t":format!("{domain}/set"),"qos":2})
}
fn discover(b: &Broker, domain: &str, c: &Value) {
    b.publish(&format!("homeassistant/{domain}/test/config"), &c.to_string(), true);
}
fn set(h: &mut Harness, domain: &str, id: &str, value: &str) {
    h.call(&format!("{domain}.set_value"), &[id], json!({domain:value})).unwrap();
}
fn cache(h: &Harness) -> (String, Value) {
    let (k, v) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (k.clone(), serde_json::from_slice(v).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t.ends_with("/set")).count()
}
#[test]
fn temporal_recovery_preserves_normalized_precision_and_requires_fresh_availability() {
    for &(domain, input, expected) in CASES {
        let b = Broker::new();
        let mut c = cfg(domain);
        c["avty_t"] = json!("online");
        c["json_attr_t"] = json!("details");
        if domain == "datetime" {
            c["tz"] = json!("America/New_York");
        }
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, domain);
        b.publish("online", "online", false);
        tick(&mut h);
        set(&mut h, domain, &id, input);
        if domain == "datetime" {
            for out_of_range in ["0001-01-01T00:00:00+14:00", "9999-12-31T23:59:59-12:00"] {
                assert!(h.call("datetime.set_value", &[&id], json!({"datetime":out_of_range})).is_err());
            }
        }
        b.publish("details", r#"{"battery":80}"#, false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "battery"), 80);
        let sent = sends(&b);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable");
        assert_eq!(h.attr(&id, "battery"), Value::Null);
        b.publish("online", "online", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, expected);
        assert_eq!(h.attr(&id, "assumed_state"), true);
        b.kick();
        tick(&mut h);
        h.advance(Duration::from_secs(17)).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable");
        b.publish("online", "online", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, expected);
        assert_eq!(sends(&b), sent);
    }
}
#[test]
fn temporal_reports_during_ack_partial_messages_and_null_resets_remain_authoritative() {
    for &(domain, input, _) in CASES {
        let b = Broker::new();
        let mut c = cfg(domain);
        c["stat_t"] = json!("reported");
        c["val_tpl"] = json!("{% if 'setting' in value_json %}{{ value_json.setting }}{% endif %}");
        c["opt"] = json!(true);
        if domain == "datetime" {
            c["tz"] = json!("America/New_York");
        }
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, domain);
        let (report, expected) = match domain {
            "date" => ("2030-01-01", "2030-01-01"),
            "time" => ("00:00", "00:00:00"),
            _ => ("2026-07-01T12:00", "2026-07-01T16:00:00Z"),
        };
        let text = json!({"setting":report}).to_string();
        b.respond(move |t, _| if t.ends_with("/set") { vec![("reported".into(), text.clone())] } else { vec![] });
        set(&mut h, domain, &id, input);
        assert_eq!(h.state(&id).state, expected);
        let saved = cache(&h).1;
        for raw in [r#"{"battery":79}"#, r#"{"setting":"invalid"}"#, "{}"] {
            b.publish("reported", raw, false);
            tick(&mut h);
            assert_eq!(cache(&h).1, saved);
        }
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, expected);
        b.respond(|topic, _| {
            if topic.ends_with("/set") { vec![("reported".into(), r#"{"setting":null}"#.into())] } else { vec![] }
        });
        set(&mut h, domain, &id, input);
        assert_eq!(h.state(&id).state, "unknown");
        let sent = sends(&b);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(sends(&b), sent);
    }
}
#[test]
fn temporal_reported_only_controls_never_restore_device_readings() {
    for &(domain, input, _) in CASES {
        let b = Broker::new();
        let mut c = cfg(domain);
        c["stat_t"] = json!("reported");
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, domain);
        set(&mut h, domain, &id, input);
        assert_eq!(h.state(&id).state, "unknown");
        b.publish("reported", input, false);
        tick(&mut h);
        assert_ne!(h.state(&id).state, "unknown");
        assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(sends(&b), 1);
    }
}
#[test]
fn temporal_corrupt_and_full_storage_fail_closed_until_a_valid_setting() {
    for &(domain, input, expected) in CASES {
        let b = Broker::new();
        let mut c = cfg(domain);
        c["json_attr_t"] = json!("details");
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, domain);
        set(&mut h, domain, &id, input);
        let (key, saved) = cache(&h);
        let bad_state = match domain {
            "date" => "2027-02-29",
            "time" => "07:30",
            _ => "2026-11-01T01:30:12.123456-05:00",
        };
        let mut bad = saved.clone();
        bad["state"] = json!(bad_state);
        let mut wrong = saved.clone();
        wrong["state"] = json!(false);
        let mut missing = saved.clone();
        missing.as_object_mut().unwrap().remove("state");
        for bytes in [
            b"broken".to_vec(),
            vec![b'x'; 4097],
            br#"{"version":999}"#.to_vec(),
            bad.to_string().into_bytes(),
            wrong.to_string().into_bytes(),
            missing.to_string().into_bytes(),
        ] {
            h.host_mut().storage.insert(key.clone(), bytes);
            h.restart().unwrap();
            tick(&mut h);
            assert_eq!(h.state(&id).state, "unknown");
            assert!(h.attr(&id, "mqtt_restore_error").is_string());
            b.publish("details", r#"{"battery":80}"#, false);
            tick(&mut h);
            assert!(h.attr(&id, "mqtt_restore_error").is_string());
            set(&mut h, domain, &id, input);
            assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
        }
        let quota = h.host().grants.storage_bytes;
        h.host_mut().grants.storage_bytes = 1;
        set(&mut h, domain, &id, input);
        assert_eq!(h.state(&id).state, expected);
        assert!(!h.host().storage.contains_key(&key));
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        h.host_mut().grants.storage_bytes = quota;
        let sent = sends(&b);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(sends(&b), sent);
    }
}
#[test]
fn temporal_failed_delivery_keeps_previous_state_and_new_reports_clear_storage_errors() {
    let b = Broker::new();
    let mut c = cfg("date");
    c["stat_t"] = json!("reported");
    c["opt"] = json!(true);
    discover(&b, "date", &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("date", "date");
    set(&mut h, "date", &id, "2028-02-29");
    let (key, saved) = cache(&h);
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("date.set_value", &[&id], json!({"date":"2030-01-01"})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "2028-02-29");
    assert_eq!(sends(&b), 2);
    h.host_mut().storage.insert(key, b"corrupt".to_vec());
    h.restart().unwrap();
    tick(&mut h);
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    b.publish("reported", "2030-01-01", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "2030-01-01");
}
#[test]
fn temporal_account_and_discovery_prefix_do_not_share_cached_settings() {
    let b = Broker::new();
    let c = cfg("time");
    discover(&b, "time", &c);
    let mut h = start(&b, json!({"broker":BROKER,"username":"alice","password":"old"}));
    let id = h.find("time", "time");
    set(&mut h, "time", &id, "07:30");
    h.reconfigure(json!({"broker":BROKER,"username":"alice","password":"new"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "07:30:00");
    h.reconfigure(json!({"broker":BROKER,"username":"bob"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("other/time/test/config", &c.to_string(), true);
    h.reconfigure(json!({"broker":BROKER,"username":"alice","discovery_prefix":"other"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(sends(&b), 1);
}
#[test]
fn temporal_migration_preserves_settings_and_contract_changes_identity_removal_clear_them() {
    let b = Broker::new();
    let mut c = cfg("datetime");
    discover(&b, "datetime", &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("datetime", "datetime");
    let input = "2026-11-01T01:30:12.123456-05:00";
    set(&mut h, "datetime", &id, input);
    let (key, saved) = cache(&h);
    c["name"] = json!("Renamed");
    discover(&b, "datetime", &c);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    b.publish("homeassistant/datetime/test/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    c["p"] = json!("datetime");
    let mut env = json!({"dev":{"ids":"clock"},"o":{"name":"test"},"cmps":{"clock":c}});
    let topic = "homeassistant/device/clock/config";
    b.publish(topic, &env.to_string(), true);
    tick(&mut h);
    b.publish("homeassistant/datetime/test/config", "", true);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "2026-11-01T06:30:12.123456Z");
    for (field, value) in [
        ("cmd_t", json!("new/set")),
        ("cmd_tpl", json!("{{ value }}")),
        ("tz", json!("America/New_York")),
        ("opt", json!(true)),
        ("stat_t", json!("reported")),
        ("val_tpl", json!("{{ value }}")),
        ("opt", json!(false)),
    ] {
        env["cmps"]["clock"][field] = value;
        b.publish(topic, &env.to_string(), true);
        tick(&mut h);
        if field == "opt" && env["cmps"]["clock"]["stat_t"].is_null() {
            continue;
        }
        assert!(!h.host().storage.contains_key(&key), "{field}");
        assert_eq!(h.state(&id).state, "unknown", "{field}");
        if env["cmps"]["clock"]["opt"] != false {
            set(&mut h, "datetime", &id, input);
        }
    }
    env["cmps"]["clock"]["opt"] = json!(true);
    b.publish(topic, &env.to_string(), true);
    tick(&mut h);
    set(&mut h, "datetime", &id, input);
    env["cmps"]["clock"]["uniq_id"] = json!("replacement");
    b.publish(topic, &env.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let id = h.find("datetime", "replacement");
    set(&mut h, "datetime", &id, input);
    let key = cache(&h).0;
    b.publish(topic, "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}
