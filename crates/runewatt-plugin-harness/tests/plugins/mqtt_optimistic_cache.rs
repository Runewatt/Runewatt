use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn cases() -> Vec<(&'static str, &'static str, Value, Value, &'static str)> {
    vec![
        (
            "switch",
            "turn_on",
            json!({"pl_on":"energize","pl_off":"release","stat_on":"active","stat_off":"idle"}),
            json!({}),
            "on",
        ),
        ("number", "set_value", json!({"min":0,"max":10,"step":0.5}), json!({"value":2.5}), "2.5"),
        (
            "select",
            "select_option",
            json!({"ops":[" Quiet ","Fast","unknown"]}),
            json!({"option":" Quiet "}),
            " Quiet ",
        ),
        ("text", "set_value", json!({"max":255}), json!({"value":" A🙂 "}), " A🙂 "),
    ]
}
fn topic(domain: &str) -> String {
    format!("homeassistant/{domain}/control/config")
}
fn discover(b: &Broker, domain: &str, c: &Value) {
    b.publish(&topic(domain), &c.to_string(), true);
}
fn config(mut c: Value) -> Value {
    c["uniq_id"] = json!("control");
    c["cmd_t"] = json!("control/set");
    c["qos"] = json!(2);
    c
}
fn cache(h: &Harness) -> (String, Value) {
    let (key, value) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (key.clone(), serde_json::from_slice(value).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t == "control/set").count()
}
#[test]
fn optimistic_controls_restore_requested_values_without_replaying_commands_or_attributes() {
    for (domain, service, c, data, state) in cases() {
        let b = Broker::new();
        let mut c = config(c);
        c["cmd_tpl"] = json!("value={{ value }}");
        c["json_attr_t"] = json!("details");
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, "control");
        h.call(&format!("{domain}.{service}"), &[&id], data).unwrap();
        b.publish("details", r#"{"battery":90,"assumed_state":false}"#, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(h.attr(&id, "assumed_state"), true);
        let saved = cache(&h).1;
        let sent = sends(&b);
        c["name"] = json!("Renamed");
        discover(&b, domain, &c);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(cache(&h).1, saved);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(h.attr(&id, "battery"), Value::Null);
        assert_eq!(cache(&h).1, saved);
        assert_eq!(sends(&b), sent);
        b.kick();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable");
        h.advance(Duration::from_secs(17)).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(sends(&b), sent);
        if domain == "switch" {
            h.call("switch.toggle", &[&id], json!({})).unwrap();
            assert_eq!(h.state(&id).state, "off");
        }
    }
}
#[test]
fn fresh_reports_during_acknowledgment_remain_authoritative_after_restart() {
    for (domain, service, c, data, _) in cases() {
        for reset in [false, true] {
            let b = Broker::new();
            let mut c = config(c.clone());
            c["stat_t"] = json!("control/state");
            c["opt"] = json!(true);
            discover(&b, domain, &c);
            let mut h = start(&b, json!({"broker":BROKER}));
            let id = h.find(domain, "control");
            let raw = if reset {
                "None"
            } else {
                match domain {
                    "switch" => "idle",
                    "number" => "1.25",
                    "select" => "Fast",
                    _ => "",
                }
            };
            b.publish("control/state", raw, false);
            tick(&mut h);
            b.respond(
                move |topic, _| {
                    if topic == "control/set" { vec![("control/state".into(), raw.into())] } else { vec![] }
                },
            );
            h.call(&format!("{domain}.{service}"), &[&id], data.clone()).unwrap();
            let expected = if reset && domain != "text" {
                "unknown"
            } else if domain == "switch" {
                "off"
            } else {
                raw
            };
            assert_eq!(h.state(&id).state, expected, "{domain}");
            h.restart().unwrap();
            tick(&mut h);
            assert_eq!(h.state(&id).state, expected, "{domain}");
            assert_eq!(sends(&b), 1);
        }
    }
}
#[test]
fn invalid_value_reports_cannot_replace_live_or_saved_state() {
    for (domain, service, c, data, state) in cases() {
        let b = Broker::new();
        let mut c = config(c);
        c["stat_t"] = json!("control/state");
        c["opt"] = json!(true);
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, "control");
        h.call(&format!("{domain}.{service}"), &[&id], data).unwrap();
        let saved = cache(&h).1;
        let bad = match domain {
            "number" => vec!["NaN".into(), "11".into(), "-1".into(), String::new(), "broken".into()],
            "text" => vec!["🙂".repeat(256)],
            _ => vec!["invalid".into(), String::new()],
        };
        for raw in bad {
            b.publish("control/state", &raw, false);
            tick(&mut h);
            assert_eq!(h.state(&id).state, state, "{domain}");
        }
        assert_eq!(cache(&h).1, saved);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
    }
}
#[test]
fn control_recovery_requires_availability_and_is_scoped_to_account_and_discovery_prefix() {
    let b = Broker::new();
    let mut c = config(json!({}));
    c["avty_t"] = json!("online");
    discover(&b, "switch", &c);
    let mut h = start(&b, json!({"broker":BROKER,"username":"alice","password":"old"}));
    let id = h.find("switch", "control");
    b.publish("online", "online", false);
    tick(&mut h);
    h.call("switch.turn_on", &[&id], json!({})).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    h.reconfigure(json!({"broker":BROKER,"username":"alice","password":"new"})).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    h.reconfigure(json!({"broker":BROKER,"username":"bob","password":"new"})).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    b.publish("other/switch/control/config", &c.to_string(), true);
    h.reconfigure(json!({"broker":BROKER,"username":"alice","discovery_prefix":"other"})).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(sends(&b), 1);
}
#[test]
fn reported_controls_wait_for_fresh_state_and_do_not_use_optimistic_cache() {
    for (domain, service, c, data, _) in cases() {
        let b = Broker::new();
        let mut c = config(c);
        c["stat_t"] = json!("control/state");
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, "control");
        h.call(&format!("{domain}.{service}"), &[&id], data).unwrap();
        assert_eq!(h.state(&id).state, "unknown");
        let raw = match domain {
            "switch" => "active",
            "number" => "2.5",
            "select" => "Fast",
            _ => "hello",
        };
        b.publish("control/state", raw, false);
        tick(&mut h);
        assert_ne!(h.state(&id).state, "unknown");
        assert_eq!(h.attr(&id, "assumed_state"), false);
        assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
    }
}
#[test]
fn failed_commands_do_not_replace_saved_estimates_and_reconnect_does_not_retry() {
    let b = Broker::new();
    let c = config(json!({}));
    discover(&b, "switch", &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("switch", "control");
    h.call("switch.turn_on", &[&id], json!({})).unwrap();
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("switch.turn_off", &[&id], json!({})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(sends(&b), 2);
}
#[test]
fn control_cache_corruption_and_write_failure_stay_visible_until_a_new_accepted_value() {
    for (domain, service, c, data, _) in cases() {
        let b = Broker::new();
        let mut c = config(c);
        c["json_attr_t"] = json!("details");
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, "control");
        h.call(&format!("{domain}.{service}"), &[&id], data.clone()).unwrap();
        let (key, saved) = cache(&h);
        let mut invalid = saved.clone();
        invalid["state"] = json!(false);
        for bytes in
            [b"broken".to_vec(), vec![b'x'; 4097], br#"{"version":999}"#.to_vec(), invalid.to_string().into_bytes()]
        {
            h.host_mut().storage.insert(key.clone(), bytes);
            h.restart().unwrap();
            tick(&mut h);
            assert_eq!(h.state(&id).state, "unknown");
            assert!(h.attr(&id, "mqtt_restore_error").is_string());
            b.publish("details", r#"{"battery":80}"#, false);
            tick(&mut h);
            assert!(h.attr(&id, "mqtt_restore_error").is_string());
            h.call(&format!("{domain}.{service}"), &[&id], data.clone()).unwrap();
            assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
        }
        let quota = h.host().grants.storage_bytes;
        h.host_mut().grants.storage_bytes = 1;
        h.call(&format!("{domain}.{service}"), &[&id], data).unwrap();
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        assert!(!h.host().storage.contains_key(&key));
        h.host_mut().grants.storage_bytes = quota;
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, if domain == "switch" { "off" } else { "unknown" });
    }
}
#[test]
fn control_source_and_validation_edits_forget_state_but_discovery_migration_preserves_it() {
    for (domain, service, c, data, state) in cases() {
        let b = Broker::new();
        let mut c = config(c);
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, "control");
        h.call(&format!("{domain}.{service}"), &[&id], data.clone()).unwrap();
        let (key, saved) = cache(&h);
        b.publish(&topic(domain), r#"{"migrate_discovery":true}"#, true);
        tick(&mut h);
        c["p"] = json!(domain);
        let mut env = json!({"dev":{"ids":"controller"},"o":{"name":"test"},"cmps":{"control":c}});
        b.publish("homeassistant/device/controller/config", &env.to_string(), true);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(cache(&h).1, saved);
        b.publish(&topic(domain), "", true);
        tick(&mut h);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        env["cmps"]["control"]["cmd_t"] = json!("new/set");
        b.publish("homeassistant/device/controller/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key));
        assert_eq!(h.state(&id).state, if domain == "switch" { "off" } else { "unknown" });
        h.call(&format!("{domain}.{service}"), &[&id], data.clone()).unwrap();
        let field = match domain {
            "switch" => "pl_on",
            "number" => "step",
            "select" => "ops",
            _ => "ptrn",
        };
        env["cmps"]["control"][field] = match domain {
            "switch" => json!("NEW"),
            "number" => json!(0.25),
            "select" => json!([" Quiet ", "Fast"]),
            _ => json!(".*"),
        };
        b.publish("homeassistant/device/controller/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key));
        h.call(&format!("{domain}.{service}"), &[&id], data.clone()).unwrap();
        env["cmps"]["control"]["uniq_id"] = json!("replacement");
        b.publish("homeassistant/device/controller/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key));
        let replacement = h.find(domain, "replacement");
        h.call(&format!("{domain}.{service}"), &[&replacement], data).unwrap();
        let new_key = cache(&h).0;
        b.publish("homeassistant/device/controller/config", "", true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&new_key));
    }
}

#[test]
fn literal_text_empty_values_and_numeric_size_limits_survive_recovery_without_sentinel_collisions() {
    let b = Broker::new();
    discover(&b, "text", &config(json!({})));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("text", "control");
    for value in [String::new(), "None".into(), "unknown".into(), "🙂".repeat(255)] {
        h.call("text.set_value", &[&id], json!({"value":value})).unwrap();
        assert_eq!(cache(&h).1["state"], value);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, value);
    }
    let b = Broker::new();
    let mut c = config(json!({"min":0,"max":1e308,"step":1e308,"stat_t":"control/state","opt":true}));
    discover(&b, "number", &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("number", "control");
    b.publish("control/state", "2", false);
    tick(&mut h);
    b.publish("control/state", "1e308", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "2");
    assert!(h.call("number.set_value", &[&id], json!({"value":1e308})).is_err());
    assert_eq!(sends(&b), 0);
    c["opt"] = json!(false);
    discover(&b, "number", &c);
    tick(&mut h);
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-control-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
}
