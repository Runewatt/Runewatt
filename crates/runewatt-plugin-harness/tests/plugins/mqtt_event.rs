use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn discovery(b: &Broker, mut cfg: Value) {
    cfg["uniq_id"] = json!("doorbell");
    b.publish("homeassistant/event/doorbell/config", &cfg.to_string(), true);
}

#[test]
fn repeated_events_have_distinct_timestamps_and_replace_event_details() {
    let b = Broker::new();
    discovery(&b, json!({"stat_t":"doorbell","evt_typ":["ring","double"],"dev_cla":"DOORBELL"}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "doorbell");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.state(&id).device_class.as_deref(), Some("doorbell"));
    assert_eq!(h.attr(&id, "event_types"), json!(["ring", "double"]));
    for _ in 0..3 {
        b.publish("doorbell", r#"{"event_type":"ring","press_count":1}"#, false);
    }
    tick(&mut h);
    assert!(h.state(&id).state.ends_with(&format!(".{:03}Z", (h.host().now() + 2) % 1000)), "{}", h.state(&id).state);
    assert_eq!(h.attr(&id, "event_type"), "ring");
    assert_eq!(h.attr(&id, "press_count"), 1);
    let before = h.state(&id).state.clone();
    b.publish("doorbell", r#"{"event_type":"double"}"#, false);
    tick(&mut h);
    assert!(h.state(&id).state > before);
    assert_eq!(h.attr(&id, "event_type"), "double");
    assert_eq!(h.attr(&id, "press_count"), Value::Null);
    assert!(h.host().fired.is_empty(), "discovery events are state changes, not forged device actions");
}

#[test]
fn retained_events_and_malformed_payloads_do_not_replay_or_replace_last_event() {
    let b = Broker::new();
    discovery(&b, json!({"stat_t":"doorbell","evt_typ":"ring","qos":2}));
    b.publish("doorbell", r#"{"event_type":"ring"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "doorbell");
    assert_eq!(h.state(&id).state, "unknown");
    assert!(b.0.lock().unwrap().subscription_requests.contains(&("doorbell".into(), 2)));
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    let before = h.state(&id).state.clone();
    let expanded = format!(r#"{{"event_type":"ring","data":[{}]}}"#, vec!["1e15"; 200].join(","));
    assert!(expanded.len() < 2048);
    assert!(serde_json::from_str::<Value>(&expanded).unwrap().to_string().len() > 2048);
    for payload in [
        String::new(),
        "None".into(),
        "{}".into(),
        "[]".into(),
        "ring".into(),
        r#"{"event_type":"bad"}"#.into(),
        r#"{"value":"ring"}"#.into(),
        r#"{"event_type":[]}"#.into(),
        json!({"event_type":"ring","data":"x".repeat(4096)}).to_string(),
        json!({"event_type":"ring","data":vec![0;256]}).to_string(),
        expanded,
    ] {
        b.publish("doorbell", &payload, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, before);
    }
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, before, "reconnect restores the event without replaying the retained press");
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    assert!(h.state(&id).state.ends_with('Z'));
}

#[test]
fn last_event_survives_restart_metadata_edits_and_discovery_migration() {
    let b = Broker::new();
    let mut cfg = json!({"stat_t":"doorbell","evt_typ":["ring"],"name":"Front"});
    discovery(&b, cfg.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "doorbell");
    b.publish("doorbell", r#"{"event_type":"ring","count":42}"#, false);
    tick(&mut h);
    let before = h.state(&id).state.clone();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, before);
    assert_eq!(h.attr(&id, "count"), 42);
    cfg["name"] = json!("Renamed");
    discovery(&b, cfg);
    tick(&mut h);
    assert_eq!(h.state(&id).state, before);
    b.publish("homeassistant/event/doorbell/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    b.publish(
        "homeassistant/device/bell/config",
        &json!({"dev":{"ids":"bell"},"o":{"name":"test"},
        "cmps":{"press":{"p":"event","uniq_id":"doorbell","stat_t":"doorbell","evt_typ":["ring"]}}})
        .to_string(),
        true,
    );
    tick(&mut h);
    b.publish("homeassistant/event/doorbell/config", "", true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, before);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, before);
    assert_eq!(h.attr(&id, "count"), 42);
    b.publish("doorbell", r#"{"event_type":"ring","count":43}"#, false);
    tick(&mut h);
    assert!(h.state(&id).state > before);
    b.publish("homeassistant/device/bell/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-event-v1:")));
    discovery(&b, json!({"stat_t":"doorbell","evt_typ":["ring"]}));
    tick(&mut h);
    assert_eq!(h.state(&h.find("event", "doorbell")).state, "unknown");
}

#[test]
fn changed_event_routes_and_templates_cannot_restore_old_snapshots() {
    let b = Broker::new();
    discovery(&b, json!({"stat_t":"doorbell","evt_typ":["ring"]}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "doorbell");
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    // Simulate a discovery change while the plugin is stopped; stale disk data
    // must also be rejected when there is no previous in-memory configuration.
    discovery(&b, json!({"stat_t":"new","evt_typ":["ring"]}));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("new", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    discovery(&b, json!({"stat_t":"new","evt_typ":["ring"],"val_tpl":"{{ value_json | tojson }}"}));
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-event-v1:")));
}

#[test]
fn last_event_storage_is_account_scoped_and_password_rotation_preserves_it() {
    let b = Broker::new();
    discovery(&b, json!({"stat_t":"doorbell","evt_typ":["ring"]}));
    let mut h = start(&b, json!({"broker":BROKER,"username":"alice","password":"old-secret"}));
    let id = h.find("event", "doorbell");
    b.publish("doorbell", r#"{"event_type":"ring","account":"alice"}"#, false);
    tick(&mut h);
    let before = h.state(&id).state.clone();
    h.reconfigure(json!({"broker":BROKER,"username":"alice","password":"new-secret"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, before);
    h.reconfigure(json!({"broker":BROKER,"username":"bob","password":"new-secret"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "account"), Value::Null);
    for key in h.host().storage.keys() {
        assert!(!key.contains("alice") && !key.contains("secret"));
    }
}

#[test]
fn event_snapshots_do_not_cross_brokers_or_discovery_prefixes() {
    let a = Broker::new();
    let b = Broker::new();
    let cfg = json!({"stat_t":"doorbell","evt_typ":["ring"]});
    discovery(&a, cfg.clone());
    discovery(&b, cfg);
    let other = "192.168.1.6";
    let mut h = Harness::new("mqtt")
        .config(json!({"broker":BROKER}))
        .net(FakeNet::new().tcp(BROKER, 1883, a.session()).tcp(other, 1883, b.session()))
        .build()
        .unwrap();
    h.init().unwrap();
    tick(&mut h);
    let id = h.find("event", "doorbell");
    a.publish("doorbell", r#"{"event_type":"ring","source":"first"}"#, false);
    tick(&mut h);
    let before = h.state(&id).state.clone();
    h.reconfigure(json!({"broker":other})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("doorbell", r#"{"event_type":"ring","source":"second"}"#, false);
    tick(&mut h);
    b.publish("custom/event/doorbell/config", r#"{"uniq_id":"doorbell","stat_t":"doorbell","evt_typ":["ring"]}"#, true);
    h.reconfigure(json!({"broker":other,"discovery_prefix":"custom"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "source"), Value::Null);
    h.reconfigure(json!({"broker":BROKER})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, before);
    assert_eq!(h.attr(&id, "source"), "first");
}

#[test]
fn corrupt_or_full_event_storage_does_not_stop_live_events_and_recovers() {
    let b = Broker::new();
    discovery(&b, json!({"stat_t":"doorbell","evt_typ":["ring"]}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "doorbell");
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    let key = h.host().storage.keys().find(|k| k.starts_with("mqtt-event-v1:")).unwrap().clone();
    for corrupt in [b"invalid".to_vec(), vec![b'x'; 4097], br#"{"version":999}"#.to_vec()] {
        h.host_mut().storage.insert(key.clone(), corrupt);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
        tick(&mut h);
        assert!(h.state(&id).state.ends_with('Z'));
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let before = h.state(&id).state.clone();
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    b.publish("doorbell", r#"{"event_type":"ring","mqtt_restore_error":"fake"}"#, false);
    tick(&mut h);
    assert!(h.state(&id).state > before);
    assert!(h.attr(&id, "mqtt_restore_error").as_str().unwrap().contains("persistence failed"));
    let warnings = h.host().logs.len();
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    assert_eq!(h.host().logs.len(), warnings);
    h.host_mut().grants.storage_bytes = quota;
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    let saved = h.state(&id).state.clone();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, saved);
}

#[test]
fn event_payloads_and_attribute_topics_cannot_replace_identity_or_capabilities() {
    let b = Broker::new();
    discovery(&b, json!({"name":"Doorbell","stat_t":"doorbell","evt_typ":["ring"],"json_attr_t":"details"}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "doorbell");
    b.publish(
        "details",
        r#"{"battery":90,"event_type":"fake","event_types":["fake"],"device_triggers":[{"type":"fake"}]}"#,
        false,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "event_type"), Value::Null);
    assert_eq!(h.attr(&id, "event_types"), json!(["ring"]));
    b.publish("doorbell",r#"{"event_type":"ring","press_count":2,"event_types":["fake"],"device_triggers":[{}],"friendly_name":"Fake","entity_id":"lock.front","state":"unlocked"}"#,false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "event_types"), json!(["ring"]));
    assert_eq!(h.attr(&id, "device_triggers"), Value::Null);
    assert_eq!(h.attr(&id, "entity_id"), Value::Null);
    assert_eq!(h.attr(&id, "state"), Value::Null);
    assert_eq!(h.attr(&id, "battery"), 90);
    assert_eq!(h.attr(&id, "press_count"), 2);
    let before = h.state(&id).state.clone();
    b.publish("details", r#"{"battery":80,"event_type":"fake"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, before);
    assert_eq!(h.attr(&id, "event_type"), "ring");
}

#[test]
fn event_templates_support_presence_guards_json_and_entity_id() {
    let b = Broker::new();
    let mut cfg = json!({"stat_t":"doorbell","evt_typ":["ring"],"val_tpl":
        "{% if 'action' in value_json %}{\"event_type\":\"{{ value_json.action }}\",\"source\":\"{{ entity_id }}\"}{% endif %}"});
    discovery(&b, cfg.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "doorbell");
    b.publish("doorbell", r#"{"action":"ring"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "source"), id);
    let before = h.state(&id).state.clone();
    b.publish("doorbell", r#"{"battery":90}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, before);
    cfg["val_tpl"] = json!("{{ unsupported() }}");
    discovery(&b, cfg.clone());
    tick(&mut h);
    assert!(h.attr(&id, "mqtt_template_errors")["value_template"].is_string());
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    cfg["val_tpl"] = json!("{{ value_json | tojson }}");
    discovery(&b, cfg);
    tick(&mut h);
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    assert!(h.state(&id).state.ends_with('Z'));
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
}

#[test]
fn event_discovery_edits_validate_before_replacing_routes_or_latest_event() {
    let b = Broker::new();
    let mut cfg = json!({"stat_t":"doorbell","evt_typ":["ring"]});
    discovery(&b, cfg.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "doorbell");
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    let before = h.state(&id).state.clone();
    for (key, value) in [
        ("evt_typ", Value::Null),
        ("evt_typ", json!(["ring", "ring"])),
        ("evt_typ", json!([1])),
        ("evt_typ", json!(["x".repeat(129)])),
        ("evt_typ", json!((0..65).map(|i| i.to_string()).collect::<Vec<_>>())),
        ("dev_cla", json!("lock")),
        ("stat_t", json!("bad/#/filter")),
    ] {
        let mut bad = cfg.clone();
        bad[key] = value;
        discovery(&b, bad);
        tick(&mut h);
        assert_eq!(h.state(&id).state, before);
    }
    cfg["stat_t"] = json!("new");
    cfg["evt_typ"] = json!(["double"]);
    discovery(&b, cfg);
    tick(&mut h);
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    b.publish("new", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("new", r#"{"event_type":"double"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "event_type"), "double");
    b.publish("homeassistant/event/doorbell/config", "", true);
    tick(&mut h);
    assert!(!h.host().entities.contains_key(&id));
}

#[test]
fn event_device_envelopes_and_availability_preserve_types_and_do_not_replay_retained_events() {
    let b = Broker::new();
    let mut cfg = json!({"dev":{"ids":"doorbell"},"o":{"name":"fixture"},"avty_t":"online","cmps":{
        "event":{"p":"event","uniq_id":"doorbell","stat_t":"doorbell","evt_typ":["ring"]}}});
    let topic = "homeassistant/device/doorbell/config";
    b.publish(topic, &cfg.to_string(), true);
    b.publish("doorbell", r#"{"event_type":"ring"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "doorbell");
    assert_eq!(h.state(&id).state, "unavailable");
    assert_eq!(h.attr(&id, "event_types"), json!(["ring"]));
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    let before = h.state(&id).state.clone();
    cfg["cmps"]["event"]["uniq_id"] = json!("mqtt-trigger:doorbell");
    b.publish(topic, &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, before);
    cfg["cmps"]["event"] = json!({"p":"event"});
    b.publish(topic, &cfg.to_string(), true);
    tick(&mut h);
    assert!(!h.host().entities.contains_key(&id));
}
