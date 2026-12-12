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
    assert_eq!(h.state(&id).state, "unknown", "a retained event is not a fresh event after reconnect");
    b.publish("doorbell", r#"{"event_type":"ring"}"#, false);
    tick(&mut h);
    assert!(h.state(&id).state.ends_with('Z'));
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
