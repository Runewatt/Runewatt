use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn discover(b: &Broker, domain: &str, uid: &str, group: Option<Value>) {
    let mut cfg = json!({"uniq_id":uid,"cmd_t":format!("{domain}/{uid}/set"),"stat_t":format!("{domain}/{uid}/state")});
    if domain == "climate" {
        cfg["mode_cmd_t"] = json!(format!("{domain}/{uid}/set"));
        cfg["mode_stat_t"] = json!(format!("{domain}/{uid}/state"));
    }
    if let Some(group) = group {
        cfg["grp"] = group;
    }
    b.publish(&format!("homeassistant/{domain}/{uid}/config"), &cfg.to_string(), true);
}

#[test]
fn mqtt_groups_resolve_unique_ids_within_each_domain_without_aggregating_or_forwarding() {
    let b = Broker::new();
    let domains = ["switch", "light", "fan", "cover", "climate", "lock", "sensor", "binary_sensor"];
    for domain in domains {
        discover(&b, domain, "group", Some(json!(["member", "member", "group"])));
        discover(&b, domain, "member", None);
    }
    b.publish("switch/group/state", "ON", true);
    b.publish("switch/member/state", "OFF", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    for domain in domains {
        let group = h.find(domain, "group");
        let member = h.find(domain, "member");
        assert_eq!(h.attr(&group, "mqtt_group"), true);
        assert_eq!(h.attr(&group, "entity_id"), json!([member]));
        assert_eq!(h.attr(&group, "mqtt_group_unresolved"), 0);
    }
    let group = h.find("switch", "group");
    assert_eq!(h.state(&group).state, "on", "the group has its own report");
    let before = b.published().len();
    h.call("switch.turn_off", &[&group], json!({})).unwrap();
    assert_eq!(&b.published()[before..], &[("switch/group/set".into(), "OFF".into())]);
    assert_eq!(h.state(&group).state, "on", "group command still waits for its own report");
}

#[test]
fn mqtt_group_membership_follows_discovery_and_migration_without_resetting_readings() {
    let b = Broker::new();
    let mut cfg = json!({"uniq_id":"group","cmd_t":"group/set","stat_t":"group/state","grp":["member"],"json_attr_t":"group/attrs"});
    b.publish("homeassistant/switch/group/config", &cfg.to_string(), true);
    b.publish("group/state", "ON", true);
    discover(&b, "sensor", "member", None);
    let mut h = start(&b, json!({"broker":BROKER}));
    let group = h.find("switch", "group");
    assert_eq!(h.attr(&group, "entity_id"), json!([]));
    assert_eq!(h.attr(&group, "mqtt_group_unresolved"), 1, "other domains cannot satisfy references");
    discover(&b, "switch", "member", None);
    tick(&mut h);
    let member = h.find("switch", "member");
    assert_eq!(h.attr(&group, "entity_id"), json!([member]));
    b.publish("group/attrs",r#"{"entity_id":["lock.foreign"],"mqtt_group":false,"mqtt_group_unresolved":999,"mqtt_group_error":"forged","location":"Kitchen"}"#,false);
    tick(&mut h);
    assert_eq!(h.attr(&group, "entity_id"), json!([member]));
    assert_eq!(h.attr(&group, "mqtt_group"), true);
    assert_eq!(h.attr(&group, "mqtt_group_error"), Value::Null);
    assert_eq!(h.attr(&group, "location"), "Kitchen");
    cfg["grp"] = json!([]);
    b.publish("homeassistant/switch/group/config", &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&group).state, "on");
    assert_eq!(h.attr(&group, "location"), "Kitchen");
    assert_eq!(h.attr(&group, "entity_id"), json!([]));
    cfg["grp"] = json!("member");
    b.publish("homeassistant/switch/group/config", &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&group).state, "on");
    assert_eq!(h.attr(&group, "entity_id"), json!([member]));
    b.publish("homeassistant/switch/group/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&group).state, "unavailable");
    assert_eq!(h.attr(&group, "entity_id"), json!([member]));
    b.publish("homeassistant/switch/member/config", "", true);
    tick(&mut h);
    assert_eq!(h.state(&group).state, "unavailable", "membership edits cannot revive a migrating group");
    assert_eq!(h.attr(&group, "entity_id"), json!([]));
    b.publish(
        "homeassistant/device/bridge/config",
        &json!({"dev":{"ids":["bridge"]},"o":{"name":"fixture"},"cmps":{
            "g":{"p":"switch","uniq_id":"group","cmd_t":"group/set","stat_t":"group/state","group":["member"]},
            "m":{"p":"switch","uniq_id":"member","cmd_t":"member/set"}
        }})
        .to_string(),
        true,
    );
    tick(&mut h);
    assert_eq!(h.attr(&group, "entity_id"), json!([h.find("switch", "member")]));
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&group).state, "unavailable");
    assert_eq!(h.attr(&group, "mqtt_group"), true);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&group, "entity_id"), json!([h.find("switch", "member")]));
}

#[test]
fn mqtt_group_validation_preserves_good_envelopes_and_cycles_do_not_expand() {
    let b = Broker::new();
    let cfg = json!({"dev":{"ids":["bridge"]},"o":{"name":"fixture"},"cmps":{
        "a":{"p":"switch","uniq_id":"a","cmd_t":"a/set","grp":["b"]},
        "b":{"p":"switch","uniq_id":"b","cmd_t":"b/set","grp":["a"]}
    }});
    b.publish("homeassistant/device/groups/config", &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let a = h.find("switch", "a");
    let other = h.find("switch", "b");
    assert_eq!(h.attr(&a, "entity_id"), json!([other]));
    assert_eq!(h.attr(&other, "entity_id"), json!([a]));
    for invalid in [
        json!(null),
        json!(true),
        json!([1]),
        json!([""]),
        json!(["bad\nmember"]),
        json!(["x".repeat(256)]),
        json!(vec!["x"; 257]),
        json!(vec!["x".repeat(128); 40]),
    ] {
        let mut bad = cfg.clone();
        bad["cmps"]["a"]["grp"] = invalid;
        bad["cmps"].as_object_mut().unwrap().remove("b");
        b.publish("homeassistant/device/groups/config", &bad.to_string(), true);
        tick(&mut h);
        assert!(h.entity_ids().contains(&other));
        assert_eq!(h.attr(&a, "entity_id"), json!([other]));
    }
    h.call("switch.turn_on", &[&a], json!({})).unwrap();
    assert_eq!(b.last_to("a/set").as_deref(), Some("ON"));
    assert!(b.last_to("b/set").is_none());
    let mut without = cfg.clone();
    without["cmps"]["a"].as_object_mut().unwrap().remove("grp");
    b.publish("homeassistant/device/groups/config", &without.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&a).state, "on");
    assert_eq!(h.attr(&a, "mqtt_group"), Value::Null);
    assert_eq!(h.attr(&a, "entity_id"), Value::Null);
}

#[test]
fn oversized_resolved_groups_show_a_diagnostic_and_recover_without_truncation() {
    let b = Broker::new();
    let members: Vec<_> = (0..48).map(|i| format!("m{i}")).collect();
    for uid in &members {
        b.publish(
            &format!("homeassistant/switch/{uid}/config"),
            &json!({"uniq_id":uid,"name":format!("{} {uid}","a".repeat(120)),"cmd_t":format!("{uid}/set")}).to_string(),
            true,
        );
    }
    discover(&b, "switch", "group", Some(json!(members)));
    let mut h = start(&b, json!({"broker":BROKER}));
    let group = h.find("switch", "group");
    assert_eq!(h.attr(&group, "entity_id"), json!([]));
    assert!(h.attr(&group, "mqtt_group_error").as_str().unwrap().contains("too large"));
    discover(&b, "switch", "group", Some(json!(["m0"])));
    tick(&mut h);
    assert_eq!(h.attr(&group, "entity_id"), json!([h.find("switch", "m0")]));
    assert_eq!(h.attr(&group, "mqtt_group_error"), Value::Null);
}
