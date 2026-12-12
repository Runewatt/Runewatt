use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
fn discover(b: &Broker, c: &Value) {
    b.publish("homeassistant/tag/reader/config", &c.to_string(), true);
}
#[track_caller]
fn observer(h: &Harness) -> String {
    h.entity_ids().into_iter().find(|id| h.attr(id, "tag_scanner") == true).expect("tag observer")
}
fn scans(h: &Harness) -> usize {
    h.host().fired.iter().filter(|e| e.0 == "mqtt_client_tag").count()
}
#[test]
fn tag_scans_trim_repeat_and_bound_ids_without_replaying_retained_messages() {
    let b = Broker::new();
    b.publish("reader/scan", "old", true);
    discover(&b, &json!({"t":"reader/scan"}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = observer(&h);
    assert_eq!(h.state(&id).domain, "event");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(scans(&h), 0);
    let mut last = String::new();
    for tag in ["  kitchen ", "kitchen", " kitchen ", "钥匙"] {
        b.publish("reader/scan", tag, false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "tag_id"), tag.trim());
        assert!(h.state(&id).state > last);
        last = h.state(&id).state.clone();
    }
    assert_eq!(scans(&h), 4);
    for bad in [String::new(), "  ".into(), "bad\ninside".into(), "x".repeat(256)] {
        b.publish("reader/scan", &bad, false);
        tick(&mut h);
    }
    assert_eq!(scans(&h), 4);
    assert_eq!(h.state(&id).state, last);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(scans(&h), 0);
    b.publish("reader/scan", "kitchen", false);
    tick(&mut h);
    assert_eq!(scans(&h), 1);
}
#[test]
fn tag_templates_wildcards_qos_invalid_configs_and_topic_edits() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut c = json!({"t":"reader/+/scan","qos":qos,"val_tpl":"{{ value_json.tag }}","dev":{"cns":[["mac","AA:BB:CC:00:00:01"]]}});
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = observer(&h);
        assert!(b.0.lock().unwrap().subscription_requests.contains(&("reader/+/scan".into(), qos)));
        b.publish("reader/front/scan", r#"{"tag":"front"}"#, false);
        tick(&mut h);
        assert_eq!(scans(&h), 1);
        for message in [r#"{"tag":null}"#, r#"{"other":"ignored"}"#, r#"{"tag":""}"#, "invalid"] {
            b.publish("reader/front/scan", message, false);
            tick(&mut h);
        }
        assert_eq!(scans(&h), 1);
        for (key, value) in
            [("t", json!("broken/#/filter")), ("val_tpl", json!(1)), ("qos", json!(3)), ("dev", json!({"ids":[]}))]
        {
            let mut bad = c.clone();
            bad[key] = value;
            discover(&b, &bad);
            tick(&mut h);
            assert_eq!(h.attr(&id, "tag_id"), "front");
        }
        c["val_tpl"] = json!("{{ unsupported() }}");
        discover(&b, &c);
        tick(&mut h);
        assert!(h.attr(&id, "mqtt_template_errors").is_object());
        b.publish("reader/front/scan", "x", false);
        tick(&mut h);
        assert_eq!(scans(&h), 1);
        c["val_tpl"] = json!("{{ value_json.tag }}");
        c["t"] = json!("new/scan");
        discover(&b, &c);
        tick(&mut h);
        b.publish("reader/front/scan", r#"{"tag":"old"}"#, false);
        tick(&mut h);
        assert_eq!(scans(&h), 1);
        b.publish("new/scan", r#"{"tag":"new"}"#, false);
        tick(&mut h);
        assert_eq!(scans(&h), 2);
        assert_eq!(h.attr(&id, "tag_id"), "new");
    }
}
#[test]
fn tag_device_envelopes_availability_migration_and_removal() {
    let b = Broker::new();
    let mut c = json!({"uniq_id":"reader","t":"reader/scan","avty_t":"reader/online","dev":{"ids":"reader"}});
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = observer(&h);
    b.publish("reader/scan", "offline", false);
    tick(&mut h);
    assert_eq!(scans(&h), 0);
    b.publish("reader/online", "online", true);
    b.publish("reader/scan", "live", false);
    tick(&mut h);
    assert_eq!(scans(&h), 1);
    b.publish("homeassistant/tag/reader/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    b.publish("reader/scan", "during", false);
    tick(&mut h);
    assert_eq!(scans(&h), 1);
    c.as_object_mut().unwrap().remove("dev");
    c["p"] = json!("tag");
    let mut envelope = json!({"dev":{"ids":"reader"},"o":{"name":"fixture"},"cmps":{"tag":c}});
    b.publish("homeassistant/device/reader/config", &envelope.to_string(), true);
    tick(&mut h);
    b.publish("homeassistant/tag/reader/config", "", true);
    b.publish("reader/scan", "after", false);
    tick(&mut h);
    assert_eq!(observer(&h), id);
    assert_eq!(scans(&h), 2);
    envelope["cmps"]["second"] = json!({"p":"tag","t":"reader/second"});
    b.publish("homeassistant/device/reader/config", &envelope.to_string(), true);
    tick(&mut h);
    b.publish("reader/second", "second", false);
    tick(&mut h);
    assert_eq!(scans(&h), 3);
    envelope["cmps"]["tag"] = json!({"p":"tag"});
    b.publish("homeassistant/device/reader/config", &envelope.to_string(), true);
    tick(&mut h);
    b.publish("reader/scan", "removed", false);
    tick(&mut h);
    assert_eq!(scans(&h), 3);
    assert!(!h.entity_ids().contains(&id));
    b.publish("homeassistant/device/reader/config", "", true);
    tick(&mut h);
    b.publish("reader/second", "gone", false);
    tick(&mut h);
    assert_eq!(scans(&h), 3);
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(scans(&h), 3);
}
#[test]
fn tag_observer_metadata_cannot_be_forged_by_discovered_attributes_or_event_ids() {
    let b = Broker::new();
    discover(&b, &json!({"t":"reader/scan","json_attr_t":"reader/attrs"}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = observer(&h);
    b.publish(
        "reader/attrs",
        r#"{"tag_scanner":false,"tag_id":"forged","event_types":["fake"],"mqtt_tag_error":"fake","battery":90}"#,
        false,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "tag_scanner"), true);
    assert_eq!(h.attr(&id, "tag_id"), Value::Null);
    assert_eq!(h.attr(&id, "mqtt_tag_error"), Value::Null);
    assert_eq!(h.attr(&id, "battery"), 90);
    let uid = h.state(&id).unique_id.clone();
    b.publish(
        "homeassistant/event/forged/config",
        &json!({"uniq_id":uid,"stat_t":"forged","evt_typ":["fake"]}).to_string(),
        true,
    );
    tick(&mut h);
    assert_eq!(observer(&h), id);
    b.publish("reader/scan", "real", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "tag_id"), "real");
}
