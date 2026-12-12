use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
fn cfg(domain: &str) -> Value {
    json!({"uniq_id":domain,"cmd_t":format!("{domain}/set")})
}
fn discover(b: &Broker, domain: &str, c: &Value) {
    b.publish(&format!("homeassistant/{domain}/test/config"), &c.to_string(), true);
}
fn service(domain: &str) -> &str {
    if domain == "scene" { "scene.turn_on" } else { "notify.send_message" }
}
fn data(domain: &str) -> Value {
    if domain == "scene" { json!({}) } else { json!({"message":"  hello 🌍\nnext line  "}) }
}

#[test]
fn mqtt_actions_publish_exact_payloads_qos_retention_and_distinct_timestamps() {
    for domain in ["scene", "notify"] {
        for qos in 0..=2 {
            let b = Broker::new();
            let mut c = cfg(domain);
            c["qos"] = json!(qos);
            c["ret"] = json!(true);
            if domain == "scene" {
                c["pl_on"] = json!("MOVIE");
            }
            discover(&b, domain, &c);
            let mut h = start(&b, json!({"broker":BROKER}));
            let id = h.find(domain, domain);
            assert_eq!(h.state(&id).state, "unknown");
            h.call(service(domain), &[&id], data(domain)).unwrap();
            let first = h.state(&id).state.clone();
            assert!(first.ends_with('Z'));
            let expected = if domain == "scene" { "MOVIE" } else { "  hello 🌍\nnext line  " };
            assert_eq!(b.last_to(&format!("{domain}/set")).as_deref(), Some(expected));
            assert_eq!(b.0.lock().unwrap().retained[&format!("{domain}/set")], expected.as_bytes());
            h.call(service(domain), &[&id], data(domain)).unwrap();
            assert!(h.state(&id).state > first);
            for bytes in h.host().storage.values() {
                assert!(!String::from_utf8_lossy(bytes).contains("hello"));
            }
        }
    }
}
#[test]
fn notification_templates_and_invalid_batches_never_drop_fields_or_send_partial_commands() {
    let b = Broker::new();
    let mut c = cfg("notify");
    c["cmd_tpl"] = json!(r#"{"text":{{ value | tojson }},"target":{{ entity_id | tojson }}}"#);
    discover(&b, "notify", &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("notify", "notify");
    h.call("notify.send_message", &[&id], json!({"message":"hi","title":null})).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&b.last_to("notify/set").unwrap()).unwrap(),
        json!({"text":"hi","target":id})
    );
    let before = b.published().len();
    for bad in [
        json!({}),
        json!({"message":""}),
        json!({"message":1}),
        json!({"message":"hi","title":"Important"}),
        json!({"message":"hi","data":{}}),
        json!({"message":"x".repeat(16385)}),
    ] {
        assert!(h.call("notify.send_message", &[&id], bad).is_err());
    }
    assert_eq!(b.published().len(), before);
    c["uniq_id"] = json!("bad");
    c["cmd_t"] = json!("bad/set");
    for template in ["{{ unsupported() }}", "{{ '' }}", "{{ none }}"] {
        c["cmd_tpl"] = json!(template);
        b.publish("homeassistant/notify/bad/config", &c.to_string(), true);
        tick(&mut h);
        let bad = h.find("notify", "bad");
        let before = b.published().len();
        assert!(h.call("notify.send_message", &[&id, &bad], json!({"message":"hi"})).is_err());
        assert_eq!(b.published().len(), before);
    }
    assert!(b.last_to("bad/set").is_none());
}
#[test]
fn action_timestamps_survive_restart_metadata_edits_and_account_changes_without_replaying() {
    for domain in ["scene", "notify"] {
        let b = Broker::new();
        let mut c = cfg(domain);
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER,"username":"one"}));
        let id = h.find(domain, domain);
        h.call(service(domain), &[&id], data(domain)).unwrap();
        let at = h.state(&id).state.clone();
        let sent = b.published().len();
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, at);
        assert_eq!(b.published().iter().filter(|(t, _)| t == &format!("{domain}/set")).count(), 1);
        c["name"] = json!("Renamed");
        discover(&b, domain, &c);
        tick(&mut h);
        assert_eq!(h.state(&id).state, at);
        h.reconfigure(json!({"broker":BROKER,"username":"two"})).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        h.reconfigure(json!({"broker":BROKER,"username":"one","password":"rotated"})).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, at);
        assert!(b.published().len() >= sent);
        c["cmd_t"] = json!("new/set");
        discover(&b, domain, &c);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        h.call(service(domain), &[&id], data(domain)).unwrap();
        b.publish(&format!("homeassistant/{domain}/test/config"), "", true);
        tick(&mut h);
        assert!(!h.entity_ids().contains(&id));
        assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-action-v1:")));
    }
}
#[test]
fn failed_action_delivery_keeps_the_last_confirmed_timestamp_and_never_retries() {
    for domain in ["scene", "notify"] {
        let b = Broker::new();
        let mut c = cfg(domain);
        c["qos"] = json!(2);
        discover(&b, domain, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, domain);
        h.call(service(domain), &[&id], data(domain)).unwrap();
        let at = h.state(&id).state.clone();
        h.advance(Duration::from_secs(1)).unwrap();
        b.0.lock().unwrap().omit_pubcomp = true;
        assert!(h.call(service(domain), &[&id], data(domain)).is_err());
        assert_eq!(h.state(&id).state, "unavailable");
        h.advance(Duration::from_secs(17)).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, at);
        assert_eq!(b.published().iter().filter(|(t, _)| t == &format!("{domain}/set")).count(), 2);
    }
}
#[test]
fn corrupt_or_full_action_storage_is_visible_without_resending_successful_actions() {
    let b = Broker::new();
    discover(&b, "notify", &cfg("notify"));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("notify", "notify");
    h.call("notify.send_message", &[&id], data("notify")).unwrap();
    let key = h.host().storage.keys().find(|k| k.starts_with("mqtt-action-v1:")).unwrap().clone();
    for bad in [b"invalid".to_vec(), vec![b'x'; 513], br#"{"version":999}"#.to_vec()] {
        h.host_mut().storage.insert(key.clone(), bad);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        h.call("notify.send_message", &[&id], data("notify")).unwrap();
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    h.host_mut().grants.storage_bytes = 1;
    let before = b.published().iter().filter(|(t, _)| t == "notify/set").count();
    h.call("notify.send_message", &[&id], data("notify")).unwrap();
    assert!(h.attr(&id, "mqtt_restore_error").as_str().unwrap().contains("persistence failed"));
    assert_eq!(b.published().iter().filter(|(t, _)| t == "notify/set").count(), before + 1);
}
#[test]
fn action_envelopes_validate_before_replacement_and_ignore_state_topics() {
    let b = Broker::new();
    let mut c = cfg("scene");
    c["p"] = json!("scene");
    c["stat_t"] = json!("not/a/state");
    c["json_attr_t"] = json!("attrs");
    let mut env = json!({"dev":{"ids":"remote"},"o":{"name":"fixture"},"cmps":{"scene":c}});
    b.publish("homeassistant/device/remote/config", &env.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("scene", "scene");
    h.call("scene.turn_on", &[&id], json!({})).unwrap();
    let at = h.state(&id).state.clone();
    b.publish("not/a/state", "on", true);
    b.publish("attrs", r#"{"state":"on","assumed_state":true,"room":"Kitchen"}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, at);
    assert_eq!(h.attr(&id, "assumed_state"), false);
    assert_eq!(h.attr(&id, "room"), "Kitchen");
    for (key, value) in
        [("cmd_t", json!("bad/#")), ("ret", json!(1)), ("pl_on", json!([])), ("cmd_tpl", json!("{{ value }}"))]
    {
        let mut bad = env.clone();
        bad["cmps"]["scene"][key] = value;
        b.publish("homeassistant/device/remote/config", &bad.to_string(), true);
        tick(&mut h);
        assert_eq!(h.state(&id).state, at);
    }
    let before = b.published().len();
    assert!(h.call("scene.turn_on", &[&id], json!({"transition":2})).is_err());
    assert!(h.call("scene.turn_off", &[&id], json!({})).is_err());
    assert_eq!(b.published().len(), before);
    env["cmps"]["scene"] = json!({"p":"scene"});
    b.publish("homeassistant/device/remote/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
