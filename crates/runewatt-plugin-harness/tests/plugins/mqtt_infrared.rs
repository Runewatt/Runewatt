use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
fn emitter() -> Value {
    json!({"uniq_id":"emitter","schema":"emitter","cmd_t":"ir/send"})
}
fn receiver() -> Value {
    json!({"uniq_id":"receiver","schema":"receiver","stat_t":"ir/receive"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish(&format!("homeassistant/infrared/{}/config", c["uniq_id"].as_str().unwrap()), &c.to_string(), true);
}
fn scans(h: &Harness) -> Vec<Value> {
    h.host().fired.iter().filter(|(t, _)| t == "mqtt_client_infrared").map(|(_, v)| v.clone()).collect()
}
#[test]
fn infrared_signed_commands_templates_qos_and_preflight() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut c = emitter();
        c["qos"] = json!(qos);
        c["ret"] = json!(true);
        discover(&b, &c);
        discover(&b, &receiver());
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("infrared", "emitter");
        let rx = h.find("infrared", "receiver");
        assert_eq!(h.attr(&id, "device_class"), "emitter");
        let data = json!({"timings":[9000,-4500,562],"modulation":38000,"repeat_count":2});
        h.call("infrared.send_command", &[&id], data.clone()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&b.last_to("ir/send").unwrap()).unwrap(), data);
        let last = b.last_to("ir/send").unwrap();
        assert_eq!(b.0.lock().unwrap().retained["ir/send"], last.as_bytes());
        h.call(
            "infrared.send_command",
            &[&id],
            json!({"code":json!({"timings":[9000,-4500,562],"modulation":null,"received_at":"old"}).to_string()}),
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&b.last_to("ir/send").unwrap()).unwrap(),
            json!({"timings":[9000,-4500,562],"modulation":null,"repeat_count":0})
        );
        let stamp = h.state(&id).state.clone();
        assert_ne!(stamp, "unknown");
        h.call("infrared.send_command", &[&id], json!({"code":"38000: +9000 -4500 +560 -40000"})).unwrap();
        let wire: Value = serde_json::from_str(&b.last_to("ir/send").unwrap()).unwrap();
        assert_eq!(wire, json!({"timings":[9000,-4500,560,-40000],"modulation":38000,"repeat_count":0}));
        assert_ne!(h.state(&id).state, stamp);
        h.call("infrared.send_command", &[&id], json!({"code":"NEC:4:8"})).unwrap();
        let wire: Value = serde_json::from_str(&b.last_to("ir/send").unwrap()).unwrap();
        assert_eq!(wire["timings"][0], 9000);
        assert_eq!(wire["timings"][1], -4500);
        assert!(wire["timings"].as_array().unwrap().len() > 60);
        c["cmd_tpl"] = json!("{{ modulation }};{{ repeat_count }};{{ timings | join(';') }}");
        discover(&b, &c);
        tick(&mut h);
        h.call("infrared.send_command", &[&id], data.clone()).unwrap();
        assert_eq!(b.last_to("ir/send").as_deref(), Some("38000;2;9000;-4500;562"));
        let before = b.published().len();
        assert!(h.call("infrared.send_command", &[&id, &rx], data.clone()).is_err());
        for bad in [
            json!({"timings":[]}),
            json!({"timings":[0]}),
            json!({"timings":[true]}),
            json!({"timings":[1],"modulation":1}),
            json!({"timings":[1],"repeat_count":33}),
            json!({"timings":[1],"repeat_count":-1}),
            json!({"code":"NEC:4:8","timings":[1]}),
            json!({"code":"invalid"}),
            json!({"timings":[1],"extra":true}),
        ] {
            assert!(h.call("infrared.send_command", &[&id], bad).is_err());
        }
        assert_eq!(b.published().len(), before);
        for template in
            ["{{ unsupported() }}", "{{ '' }}", "{{ none }}", "{{ timings | join(1) }}", "{{ modulation | join(';') }}"]
        {
            c["cmd_tpl"] = json!(template);
            discover(&b, &c);
            tick(&mut h);
            let before = b.published().len();
            assert!(h.call("infrared.send_command", &[&id], data.clone()).is_err());
            assert_eq!(b.published().len(), before);
        }
    }
}
#[test]
fn infrared_live_signals_repeat_preserve_signed_timings_and_ignore_retained_data() {
    let b = Broker::new();
    let mut c = receiver();
    c["json_attr_t"] = json!("ir/attrs");
    discover(&b, &c);
    let signal = json!({"timings":[9000,-4500,562],"modulation":38000});
    b.publish("ir/receive", &signal.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("infrared", "receiver");
    assert!(scans(&h).is_empty());
    assert_eq!(h.attr(&id, "has_signal"), false);
    assert!(h.call("infrared.get_signal", &[&id], json!({})).is_err());
    let mut previous = "unknown".to_string();
    for _ in 0..3 {
        b.publish("ir/receive", &signal.to_string(), false);
        tick(&mut h);
        assert_ne!(h.state(&id).state, previous);
        previous = h.state(&id).state.clone();
    }
    assert_eq!(scans(&h).len(), 3);
    assert_eq!(scans(&h)[0]["timings"], signal["timings"]);
    assert_eq!(scans(&h)[0]["entity_id"], id);
    let got = h.call("infrared.get_signal", &[&id], json!({})).unwrap().unwrap();
    assert_eq!(got["timings"], signal["timings"]);
    assert_eq!(got["received_at"], previous);
    for bad in [
        json!({"timings":[]}),
        json!({"timings":null}),
        json!({"timings":["1"]}),
        json!({"timings":[10000001]}),
        json!({"timings":vec![1;4097]}),
        json!({"timings":[10000000,-10000000,10000000,-1]}),
        json!({"timings":[1],"modulation":-1}),
    ] {
        b.publish("ir/receive", &bad.to_string(), false);
        tick(&mut h);
        assert_eq!(scans(&h).len(), 3);
    }
    b.publish("ir/attrs",r#"{"device_class":"emitter","has_signal":false,"timing_count":1,"modulation":1,"mqtt_restore_error":"fake","battery":90}"#,false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "device_class"), "receiver");
    assert_eq!(h.attr(&id, "has_signal"), true);
    assert_eq!(h.attr(&id, "timing_count"), 3);
    assert_eq!(h.attr(&id, "modulation"), 38000);
    assert_eq!(h.attr(&id, "battery"), 90);
    // Large captures stay out of state attributes, but remain available through the response/event.
    let large = json!({"timings":vec![100;4096],"modulation":null});
    b.publish("ir/receive", &large.to_string(), false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "timing_count"), 4096);
    let event = scans(&h).last().unwrap().clone();
    assert_eq!(event["timings"], Value::Null);
    assert_eq!(event["timing_count"], 4096);
    assert_eq!(event["signal_id"].as_str().unwrap().len(), 64);
    assert!(h.call("infrared.get_signal", &[&id], json!({"received_at":previous})).is_err());
    let expected = h.state(&id).state.clone();
    assert!(h.call("infrared.get_signal", &[&id], json!({"received_at":expected})).is_ok());

    assert!(h.state(&id).attributes.to_string().len() < 1024);
    assert_eq!(h.call("infrared.get_signal", &[&id], json!({})).unwrap().unwrap()["timings"], large["timings"]);
    let stamp = h.state(&id).state.clone();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, stamp);
    assert_eq!(h.attr(&id, "has_signal"), false);
    assert!(scans(&h).is_empty());
}
#[test]
fn infrared_templates_availability_edits_and_discovery_migration() {
    let b = Broker::new();
    let mut c = receiver();
    c["avty_t"] = json!("ir/available");
    c["val_tpl"] = json!("{{ value_json.signal | tojson }}");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("infrared", "receiver");
    let msg = json!({"signal":{"timings":[100,-200],"modulation":null,"ignored":"metadata"}}).to_string();
    b.publish("ir/receive", &msg, false);
    tick(&mut h);
    assert!(scans(&h).is_empty());
    b.publish("ir/available", "online", true);
    b.publish("ir/receive", &msg, false);
    tick(&mut h);
    assert_eq!(scans(&h).len(), 1);
    assert_eq!(scans(&h)[0]["modulation"], Value::Null);
    assert!(scans(&h)[0].get("ignored").is_none());
    let stamp = h.state(&id).state.clone();
    c["name"] = json!("Renamed");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.state(&id).state, stamp);
    for (key, bad) in [("schema", json!("Receiver")), ("stat_t", json!("a/#/b")), ("val_tpl", json!(42))] {
        let mut invalid = c.clone();
        invalid[key] = bad;
        discover(&b, &invalid);
        tick(&mut h);
        assert_eq!(h.state(&id).state, stamp);
    }
    b.publish("homeassistant/infrared/receiver/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    c["p"] = json!("infrared");
    b.publish(
        "homeassistant/device/ir/config",
        &json!({"dev":{"ids":"ir"},"o":{"name":"fixture"},"cmps":{"rx":c}}).to_string(),
        true,
    );
    tick(&mut h);
    b.publish("ir/available", "online", true);
    tick(&mut h);
    assert_eq!(h.find("infrared", "receiver"), id);
    assert_eq!(h.state(&id).state, stamp);
    c["stat_t"] = json!("ir/new");
    b.publish(
        "homeassistant/device/ir/config",
        &json!({"dev":{"ids":"ir"},"o":{"name":"fixture"},"cmps":{"rx":c}}).to_string(),
        true,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "has_signal"), false);
    b.publish("ir/receive", &msg, false);
    tick(&mut h);
    assert_eq!(scans(&h).len(), 1);
    b.publish("ir/new", &msg, false);
    tick(&mut h);
    assert_eq!(scans(&h).len(), 2);
    b.publish("homeassistant/device/ir/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
    b.publish("ir/new", &msg, false);
    tick(&mut h);
    assert_eq!(scans(&h).len(), 2);
}
#[test]
fn infrared_action_timestamps_restore_without_sending_and_delivery_failures_do_not_advance_them() {
    for qos in 1..=2 {
        let b = Broker::new();
        let mut c = emitter();
        c["qos"] = json!(qos);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("infrared", "emitter");
        let data = json!({"timings":[9000,-4500,560],"modulation":38000});
        h.call("infrared.send_command", &[&id], data.clone()).unwrap();
        let stamp = h.state(&id).state.clone();
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, stamp);
        assert_eq!(b.published().iter().filter(|(t, _)| t == "ir/send").count(), 1);
        if qos == 1 {
            b.0.lock().unwrap().omit_puback = true;
        } else {
            b.0.lock().unwrap().omit_pubcomp = true;
        }
        assert!(h.call("infrared.send_command", &[&id], data.clone()).is_err());
        assert_eq!(h.state(&id).state, "unavailable");
        h.advance(Duration::from_secs(17)).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, stamp);
        assert_eq!(b.published().iter().filter(|(t, _)| t == "ir/send").count(), 2);
        b.0.lock().unwrap().omit_puback = false;
        b.0.lock().unwrap().omit_pubcomp = false;
        h.host_mut().grants.storage_bytes = 1;
        h.call("infrared.send_command", &[&id], data).unwrap();
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        b.publish("homeassistant/infrared/emitter/config", "", true);
        tick(&mut h);
        assert!(!h.entity_ids().contains(&id));
        assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-action-v1:")));
    }
}
