use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn publish(b: &Broker, name: &str, device: Value) {
    b.publish(
        &format!("homeassistant/sensor/{name}/config"),
        &json!({"uniq_id":name,"stat_t":format!("{name}/state"),"dev":device}).to_string(),
        true,
    );
}

#[test]
fn metadata_preserves_aliases_connections_and_model_id_across_updates() {
    let b = Broker::new();
    let mut device = json!({"ids":["main","alias","main"], "cns":[["mac","AA-BB-CC-DD-EE-FF"],["mac","aabb.ccdd.eeff"]],
        "name":"Meter","mf":"Maker","mdl":"Power meter","mdl_id":"PM-1"});
    publish(&b, "power", device.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "power");
    assert_eq!(h.state(&id).device_identifiers, ["mqtt:main", "mqtt:alias"]);
    assert_eq!(h.state(&id).device_connections, [("mac".into(), "aa:bb:cc:dd:ee:ff".into())]);
    assert_eq!(h.state(&id).device_model_id.as_deref(), Some("PM-1"));
    device["ids"] = json!(["alias", "main"]);
    device["mdl_id"] = json!("PM-2");
    publish(&b, "power", device);
    tick(&mut h);
    assert_eq!(h.find("sensor", "power"), id);
    assert_eq!(h.state(&id).device_identifiers, ["mqtt:alias", "mqtt:main"]);
    assert_eq!(h.state(&id).device_model_id.as_deref(), Some("PM-2"));
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).device_model_id.as_deref(), Some("PM-2"));
}

#[test]
fn malformed_device_metadata_does_not_replace_existing_discovery() {
    let b = Broker::new();
    publish(&b, "power", json!({"ids":"good","name":"Meter"}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "power");
    b.publish("power/state", "12", false);
    tick(&mut h);
    for device in [
        Value::Null,
        json!({}),
        json!({"ids":["good",false]}),
        json!({"ids":""}),
        json!({"ids":["good","bad\n"]}),
        json!({"ids":"x".repeat(241)}),
        json!({"ids":(0..17).map(|i| i.to_string()).collect::<Vec<_>>()}),
        json!({"ids":"good","cns":[["mac","bad"]]}),
        json!({"ids":"good","cns":[["ip","one","two"]]}),
        json!({"ids":"good","cns":[["x".repeat(33),"one"]]}),
        json!({"ids":"good","cns":[["ip","x".repeat(129)]]}),
        json!({"ids":"good","mdl_id":false}),
        json!({"ids":"good","name":"x".repeat(256)}),
        json!({"ids":"good","via_dev":false}),
    ] {
        publish(&b, "power", device);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "12");
        assert_eq!(h.state(&id).device_identifiers, ["mqtt:good"]);
    }
    publish(&b, "power", json!({"ids":(0..16).map(|i| format!("id{i}")).collect::<Vec<_>>()}));
    tick(&mut h);
    assert_eq!(h.state(&id).device_identifiers.len(), 16);
}

fn remote(b: &Broker, name: &str, subtype: &str, device: Value) {
    b.publish(
        &format!("homeassistant/device_automation/{name}/config"),
        &json!({"atype":"trigger","type":"action","stype":subtype,"t":"remote/action","pl":subtype,"dev":device})
            .to_string(),
        true,
    );
}

#[test]
fn remote_aliases_keep_one_event_entity_and_invalid_updates_preserve_actions() {
    let b = Broker::new();
    remote(&b, "left", "left", json!({"ids":["main","alias"],"name":"Remote","mdl_id":"R-1"}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "mqtt-trigger:main");
    remote(&b, "right", "right", json!({"ids":["alias","main"],"name":"Remote"}));
    tick(&mut h);
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "event").count(), 1);
    assert_eq!(h.state(&id).device_identifiers, ["mqtt:main", "mqtt:alias"]);
    assert_eq!(h.state(&id).device_model_id.as_deref(), Some("R-1"));
    for bad in [json!({"ids":false}), json!({"ids":"alias","cns":[["mac","bad"]]})] {
        remote(&b, "left", "changed", bad);
        tick(&mut h);
    }
    remote(&b, "duplicate", "left", json!({"ids":"alias"}));
    tick(&mut h);
    assert_eq!(h.attr(&id, "device_triggers").as_array().unwrap().len(), 2);
    b.publish("remote/action", "left", false);
    b.publish("remote/action", "right", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 2);
    for (_, event) in &h.host().fired {
        assert_eq!(event["entity_id"], id);
    }
    remote(
        &b,
        "overflow",
        "overflow",
        json!({"ids":std::iter::once("alias".to_string()).chain((0..15).map(|i|format!("extra{i}"))).collect::<Vec<_>>()}),
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "device_triggers").as_array().unwrap().len(), 2);
}

#[test]
fn connection_only_sensors_and_remotes_use_stable_owned_identity() {
    let b = Broker::new();
    let device = json!({"cns":[["mac","AABBCCDDEEFF"]],"name":"Remote"});
    publish(&b, "battery", device.clone());
    remote(&b, "left", "left", device);
    let mut h = start(&b, json!({"broker":BROKER}));
    let battery = h.find("sensor", "battery");
    let event = h.host().entities.values().find(|e| e.domain == "event").unwrap().entity_id.clone();
    let identity = h.state(&battery).device_identifiers.clone();
    assert!(identity[0].starts_with("mqtt-connection:"));
    assert_eq!(h.state(&event).device_identifiers, identity);
    remote(&b, "left", "left", json!({"cns":[["MAC","aa:bb:cc:dd:ee:ff"]],"name":"Remote"}));
    tick(&mut h);
    b.publish("remote/action", "left", false);
    tick(&mut h);
    assert_eq!(h.host().fired[0].1["entity_id"], event);
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "event").count(), 1);
}

#[test]
fn transitive_aliases_cannot_introduce_duplicate_actions() {
    let b = Broker::new();
    remote(&b, "a", "press", json!({"ids":["a","b"]}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let event = h.find("event", "mqtt-trigger:a");
    remote(&b, "bridge", "other", json!({"ids":["b","c"]}));
    tick(&mut h);
    remote(&b, "duplicate", "press", json!({"ids":"c"}));
    tick(&mut h);
    assert_eq!(h.attr(&event, "device_triggers").as_array().unwrap().len(), 2);
    b.publish("remote/action", "press", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 1);
    assert_eq!(h.host().fired[0].1["entity_id"], event);
}

#[test]
fn remote_alias_chains_group_actions_independent_of_discovery_order() {
    let b = Broker::new();
    for (name, subtype, ids) in
        [("a", "left", json!(["a"])), ("b", "right", json!(["c"])), ("z", "middle", json!(["a", "c"]))]
    {
        remote(&b, name, subtype, json!({"ids":ids}));
    }
    let mut h = start(&b, json!({"broker":BROKER}));
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "event").count(), 1);
    let id = h.host().entities.values().find(|e| e.domain == "event").unwrap().entity_id.clone();
    assert_eq!(h.attr(&id, "device_triggers").as_array().unwrap().len(), 3);
    for payload in ["left", "right", "middle"] {
        b.publish("remote/action", payload, false);
    }
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 3);
    for (_, event) in &h.host().fired {
        assert_eq!(event["entity_id"], id);
    }
}

#[test]
fn child_secondary_identifiers_and_connections_cannot_overlap_parent() {
    let b = Broker::new();
    let mut cfg = json!({"dev":{"ids":["parent","parent-alias"],"cns":[["mac","aa:bb:cc:dd:ee:ff"]]},"o":{"name":"fixture"},
        "cmps":{"power":{"p":"sensor","uniq_id":"power","stat_t":"power"}},
        "cdevs":[{"ids":["child","child-alias"],"cmps":{"battery":{"p":"sensor","uniq_id":"battery","stat_t":"battery"}}}]});
    let topic = "homeassistant/device/group/config";
    b.publish(topic, &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let power = h.find("sensor", "power");
    let battery = h.find("sensor", "battery");
    b.publish("power", "12", false);
    b.publish("battery", "90", false);
    tick(&mut h);
    cfg["cdevs"][0]["ids"] = json!(["child", "parent-alias"]);
    b.publish(topic, &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&power).state, "12");
    assert_eq!(h.state(&battery).state, "90");
    cfg["cdevs"][0]["ids"] = json!(["child"]);
    cfg["cdevs"][0]["cns"] = json!([["mac", "AA-BB-CC-DD-EE-FF"]]);
    b.publish(topic, &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&power).state, "12");
    assert_eq!(h.state(&battery).state, "90");
}

#[test]
fn full_device_envelope_can_register_256_independent_remotes() {
    let b = Broker::new();
    let children:Vec<_>=(0..256).map(|i| json!({"ids":[format!("remote{i}")],"cmps":{
        format!("action{i}"):{"p":"device_automation","atype":"trigger","type":"action","stype":"press","t":format!("remote/{i}")}
    }})).collect();
    b.publish(
        "homeassistant/device/remotes/config",
        &json!({"dev":{"ids":"hub"},"o":{"name":"fixture"},"cdevs":children}).to_string(),
        true,
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "event").count(), 256);
    b.publish("remote/255", "press", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 1);
    assert_eq!(h.host().fired[0].1["entity_id"], h.find("event", "mqtt-trigger:remote255"));
}
