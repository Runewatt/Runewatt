use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn discover(b: &Broker, domain: &str, name: &str, mut cfg: Value) {
    cfg["uniq_id"] = json!(name);
    b.publish(&format!("homeassistant/{domain}/{name}/config"), &cfg.to_string(), true);
}

fn cases() -> Vec<(&'static str, &'static str, Value, Value, &'static str)> {
    vec![
        ("number", "set_value", json!({"min":0,"max":10,"step":0.5}), json!({"value":2.5}), "2.5"),
        ("select", "select_option", json!({"ops":["Quiet","Fast"]}), json!({"option":"Quiet"}), "Quiet"),
        ("text", "set_value", json!({"max":5}), json!({"value":" A🙂 "}), " A🙂 "),
    ]
}

#[test]
fn value_commands_honor_retention_qos_templates_and_preserve_the_requested_state() {
    for (domain, service, mut cfg, data, value) in cases() {
        cfg["cmd_t"] = json!("value/set");
        cfg["cmd_tpl"] = json!("{\"value\":{{ value | tojson }}}");
        for qos in 0..=2 {
            for retain in [false, true] {
                let b = Broker::new();
                cfg["qos"] = json!(qos);
                cfg["ret"] = json!(retain);
                discover(&b, domain, "control", cfg.clone());
                let mut h = start(&b, json!({"broker":BROKER}));
                let id = h.find(domain, "control");
                assert_eq!(h.state(&id).state, "unknown");
                h.call(&format!("{domain}.{service}"), &[&id], data.clone()).unwrap();
                assert_eq!(h.state(&id).state, value);
                let sent = b.last_to("value/set").unwrap();
                assert_eq!(serde_json::from_str::<Value>(&sent).unwrap(), json!({"value":value}));
                let retained = b.0.lock().unwrap().retained.get("value/set").cloned();
                assert_eq!(retained, retain.then(|| sent.into_bytes()), "{domain}, QoS {qos}");
                let packets = b.0.lock().unwrap().packets.clone();
                assert!(packets.iter().any(|(header, body)| *header == 0x30 | (qos << 1) | u8::from(retain)
                    && body.starts_with(b"\0\x09value/set")));
            }
        }
    }
}

#[test]
fn empty_text_commands_clear_retained_messages_and_remain_valid_empty_state() {
    for templated in [false, true] {
        let b = Broker::new();
        b.publish("value/set", "previous", true);
        let mut cfg = json!({"cmd_t":"value/set","ret":true,"qos":2});
        if templated {
            cfg["cmd_tpl"] = json!("{{ value }}");
        }
        discover(&b, "text", "control", cfg);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("text", "control");
        h.call("text.set_value", &[&id], json!({"value":""})).unwrap();
        assert_eq!(b.last_to("value/set").as_deref(), Some(""));
        assert_eq!(h.state(&id).state, "");
        let retained = b.0.lock().unwrap().retained.get("value/set").cloned();
        assert!(retained.is_none());
    }
}

#[test]
fn every_value_target_and_template_is_validated_before_any_command_is_sent() {
    for (domain, service, mut cfg, data, _) in cases() {
        cfg["cmd_t"] = json!("a/set");
        for bad in [
            json!({"cmd_tpl":"{{ value | unsupported }}"}),
            match domain {
                "number" => json!({"max":1}),
                "select" => json!({"ops":["Different"]}),
                _ => json!({"max":1}),
            },
            match domain {
                "number" => json!({"step":3}),
                "select" => json!({"ops":["Different"]}),
                _ => json!({"ptrn":"^[a-z]+$"}),
            },
        ] {
            let b = Broker::new();
            discover(&b, domain, "a", cfg.clone());
            let mut invalid = cfg.clone();
            invalid["cmd_t"] = json!("z/set");
            invalid.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
            discover(&b, domain, "z", invalid);
            let mut h = start(&b, json!({"broker":BROKER}));
            let a = h.find(domain, "a");
            let z = h.find(domain, "z");
            assert!(h.call(&format!("{domain}.{service}"), &[&a, &z], data.clone()).is_err());
            assert!(b.last_to("a/set").is_none(), "{domain}: a later invalid target must stop the entire plan");
            assert!(b.last_to("z/set").is_none());
            assert_eq!(h.state(&a).state, "unknown");
        }
    }
}

#[test]
fn value_commands_reject_extra_fields_wrong_types_and_mixed_domains_without_publishing() {
    for (domain, service, mut cfg, data, _) in cases() {
        let b = Broker::new();
        cfg["cmd_t"] = json!("value/set");
        discover(&b, domain, "control", cfg);
        discover(&b, "switch", "mixed", json!({"cmd_t":"mixed/set"}));
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, "control");
        let mixed = h.find("switch", "mixed");
        let mut extra = data.clone();
        extra["surprise"] = json!(true);
        for bad in [extra, json!({}), json!({"value":false,"option":false})] {
            assert!(h.call(&format!("{domain}.{service}"), &[&id], bad).is_err());
        }
        assert!(h.call(&format!("{domain}.{service}"), &[&id, &mixed], data).is_err());
        if domain == "number" {
            assert!(h.call("text.set_value", &[&id], json!({"value":2})).is_err());
        }
        assert!(b.last_to("value/set").is_none());
        assert!(b.last_to("mixed/set").is_none());
    }
}

#[test]
fn invalid_value_transport_settings_preserve_the_working_discovery_and_routes() {
    for (domain, service, mut cfg, data, _) in cases() {
        let b = Broker::new();
        cfg["cmd_t"] = json!("working/set");
        cfg["stat_t"] = json!("working/state");
        discover(&b, domain, "control", cfg.clone());
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, "control");
        for bad in [json!({"ret":"true"}), json!({"opt":1}), json!({"stat_t":"bad/#/state"}), json!({"stat_t":null})] {
            let mut invalid = cfg.clone();
            invalid["cmd_t"] = json!("bad/set");
            invalid.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
            discover(&b, domain, "control", invalid);
            tick(&mut h);
            h.call(&format!("{domain}.{service}"), &[&id], data.clone()).unwrap();
            assert!(b.last_to("working/set").is_some());
            assert!(b.last_to("bad/set").is_none());
            assert!(b.subscriptions().contains(&"working/state".into()));
        }
    }
}

#[test]
fn recreated_later_value_targets_do_not_receive_an_old_command_plan() {
    for (domain, service, mut cfg, data, _) in cases() {
        let b = Broker::new();
        cfg["cmd_t"] = json!("a/set");
        cfg["qos"] = json!(1);
        discover(&b, domain, "a", cfg.clone());
        cfg["cmd_t"] = json!("z/set");
        cfg["uniq_id"] = json!("z");
        discover(&b, domain, "z", cfg.clone());
        let mut h = start(&b, json!({"broker":BROKER}));
        let a = h.find(domain, "a");
        let z = h.find(domain, "z");
        let topic = format!("homeassistant/{domain}/z/config");
        b.respond(move |t, _| {
            if t == "a/set" { vec![(topic.clone(), String::new()), (topic.clone(), cfg.to_string())] } else { vec![] }
        });
        assert!(h.call(&format!("{domain}.{service}"), &[&a, &z], data).is_err());
        assert!(b.last_to("a/set").is_some());
        assert!(b.last_to("z/set").is_none());
        assert_eq!(h.state(&h.find(domain, "z")).state, "unknown");
    }
}

#[test]
fn value_ack_failures_stop_remaining_targets_and_recover_without_automatic_replay() {
    for (domain, service, mut cfg, data, value) in cases() {
        for qos in 1..=2 {
            let b = Broker::new();
            cfg["qos"] = json!(qos);
            cfg["cmd_t"] = json!("a/set");
            discover(&b, domain, "a", cfg.clone());
            cfg["cmd_t"] = json!("z/set");
            discover(&b, domain, "z", cfg.clone());
            let mut h = start(&b, json!({"broker":BROKER}));
            let a = h.find(domain, "a");
            let z = h.find(domain, "z");
            b.0.lock().unwrap().omit_puback = qos == 1;
            b.0.lock().unwrap().omit_pubcomp = qos == 2;
            assert!(h.call(&format!("{domain}.{service}"), &[&a, &z], data.clone()).is_err());
            assert_eq!(h.state(&a).state, "unavailable");
            assert!(b.last_to("z/set").is_none());
            b.0.lock().unwrap().omit_puback = false;
            b.0.lock().unwrap().omit_pubcomp = false;
            h.advance(Duration::from_secs(17)).unwrap();
            tick(&mut h);
            assert_eq!(h.state(&a).state, "unknown");
            assert_eq!(b.published().iter().filter(|(t, _)| t == "a/set").count(), 1);
            h.call(&format!("{domain}.{service}"), &[&a, &z], data.clone()).unwrap();
            assert_eq!(h.state(&a).state, value);
            assert_eq!(h.state(&z).state, value);
        }
    }
}
