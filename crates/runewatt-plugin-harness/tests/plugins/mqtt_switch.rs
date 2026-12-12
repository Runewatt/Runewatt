use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn retained(b: &Broker, topic: &str) -> Option<Vec<u8>> {
    b.0.lock().unwrap().retained.get(topic).cloned()
}

fn discover(b: &Broker, domain: &str, name: &str, mut cfg: Value) {
    cfg["uniq_id"] = json!(name);
    b.publish(&format!("homeassistant/{domain}/{name}/config"), &cfg.to_string(), true);
}

#[test]
fn switch_reports_preserve_raw_payloads_ignore_invalid_messages_and_reset_to_unknown() {
    let b = Broker::new();
    discover(
        &b,
        "switch",
        "relay",
        json!({"cmd_t":"relay/set","stat_t":"relay/state",
        "stat_on":" energized ","stat_off":" idle ","json_attr_t":"relay/attributes"}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("switch", "relay");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "assumed_state"), false);
    for (payload, state) in [(" energized ", "on"), (" idle ", "off"), ("None", "unknown")] {
        b.publish("relay/state", payload, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        for invalid in ["", "idle", "energized", "bad"] {
            b.publish("relay/state", invalid, false);
            tick(&mut h);
            assert_eq!(h.state(&id).state, state);
        }
    }
    b.publish("relay/attributes", r#"{"assumed_state":true,"battery":90}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "assumed_state"), false);
    assert_eq!(h.attr(&id, "battery"), 90);
    assert!(h.call("switch.toggle", &[&id], json!({})).is_err());
    assert!(b.last_to("relay/set").is_none());
}

#[test]
fn command_only_switches_toggle_with_custom_payloads_templates_qos_and_retention() {
    for qos in 0..=2 {
        let b = Broker::new();
        discover(
            &b,
            "switch",
            "relay",
            json!({"cmd_t":"relay/set","pl_on":"enable","pl_off":"disable",
            "stat_on":"active","stat_off":"inactive","qos":qos,"ret":true,"opt":false,
            "cmd_tpl":"{\"command\":{{ value | tojson }}}"}),
        );
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("switch", "relay");
        assert_eq!(h.state(&id).state, "off");
        assert_eq!(h.attr(&id, "assumed_state"), true);
        for (service, payload, state) in
            [("toggle", "enable", "on"), ("toggle", "disable", "off"), ("turn_on", "enable", "on")]
        {
            h.call(&format!("switch.{service}"), &[&id], json!({})).unwrap();
            let expected = json!({"command":payload}).to_string();
            assert_eq!(b.last_to("relay/set").as_deref(), Some(expected.as_str()));
            assert_eq!(retained(&b, "relay/set").as_deref(), Some(expected.as_bytes()));
            assert_eq!(h.state(&id).state, state);
        }
    }
}

#[test]
fn switch_reports_during_acknowledgment_win_even_when_unchanged_or_reset() {
    for report in ["OFF", "None", "invalid"] {
        let b = Broker::new();
        discover(&b, "switch", "relay", json!({"cmd_t":"relay/set","stat_t":"relay/state","opt":true,"qos":2}));
        b.publish("relay/state", "OFF", true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("switch", "relay");
        b.respond(
            move |topic, _| if topic == "relay/set" { vec![("relay/state".into(), report.into())] } else { vec![] },
        );
        h.call("switch.turn_on", &[&id], json!({})).unwrap();
        assert_eq!(
            h.state(&id).state,
            match report {
                "OFF" => "off",
                "None" => "unknown",
                _ => "on",
            }
        );
    }
}

#[test]
fn buttons_send_each_press_with_retention_templates_and_a_successful_press_timestamp() {
    let b = Broker::new();
    discover(
        &b,
        "button",
        "restart",
        json!({"cmd_t":"restart/set","pl_prs":"reboot","qos":2,"ret":true,
        "cmd_tpl":"{\"action\":{{ value | tojson }}}","json_attr_t":"restart/attributes"}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("button", "restart");
    assert_eq!(h.state(&id).state, "unknown");
    h.call("button.press", &[&id], json!({})).unwrap();
    let first = h.state(&id).state.clone();
    assert!(first.contains('T') && first.ends_with('Z'), "expected UTC timestamp, got {first}");
    h.advance(Duration::from_secs(1)).unwrap();
    h.call("button.press", &[&id], json!({})).unwrap();
    assert_ne!(h.state(&id).state, first);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "restart/set").count(), 2);
    assert_eq!(retained(&b, "restart/set").as_deref(), Some(r#"{"action":"reboot"}"#.as_bytes()));
    let latest = h.state(&id).state.clone();
    b.publish("restart/attributes", r#"{"state":"spoof","battery":80}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, latest);
    assert_eq!(h.attr(&id, "battery"), 80);
}

#[test]
fn switch_and_button_requests_validate_all_targets_and_fields_before_publishing() {
    for (domain, service) in [("switch", "turn_on"), ("button", "press")] {
        let b = Broker::new();
        discover(&b, domain, "a", json!({"cmd_t":"a/set"}));
        discover(&b, domain, "z", json!({"cmd_t":"z/set","cmd_tpl":"{{ value | unsupported }}"}));
        let mut h = start(&b, json!({"broker":BROKER}));
        let a = h.find(domain, "a");
        let z = h.find(domain, "z");
        let other_domain = if domain == "button" { "switch" } else { "button" };
        discover(&b, other_domain, "mixed", json!({"cmd_t":"mixed/set"}));
        tick(&mut h);
        let mixed = h.find(other_domain, "mixed");
        assert!(h.call(&format!("{domain}.{service}"), &[&a, &mixed], json!({})).is_err());
        assert!(h.call(&format!("{domain}.{service}"), &[&a, &z], json!({})).is_err());
        assert!(h.call(&format!("{domain}.{service}"), &[&a], json!({"surprise":true})).is_err());
        assert!(b.last_to("a/set").is_none());
        assert!(b.last_to("z/set").is_none());
        assert!(b.last_to("mixed/set").is_none());
    }
}

#[test]
fn switch_discovery_changes_detach_old_routes_and_wait_for_new_reports() {
    let b = Broker::new();
    discover(&b, "switch", "relay", json!({"cmd_t":"old/set","stat_t":"old/state"}));
    b.publish("old/state", "ON", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("switch", "relay");
    assert_eq!(h.state(&id).state, "on");
    discover(&b, "switch", "relay", json!({"cmd_t":"new/set","stat_t":"new/state","val_tpl":"{{ value_json.power }}"}));
    tick(&mut h);
    b.publish("old/state", "ON", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert!(!b.subscriptions().contains(&"old/state".into()));
    h.call("switch.turn_on", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("new/set").as_deref(), Some("ON"));
    assert_eq!(h.state(&id).state, "unknown", "reported switches must wait for actual state");
    b.publish("new/state", r#"{"power":"ON"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("homeassistant/switch/relay/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
    assert!(!b.subscriptions().contains(&"new/state".into()));
}

#[test]
fn switch_and_button_plans_stop_if_a_later_target_is_recreated_during_acknowledgment() {
    for (domain, service) in [("switch", "turn_on"), ("button", "press")] {
        let b = Broker::new();
        discover(&b, domain, "a", json!({"cmd_t":"a/set","qos":1}));
        let cfg = json!({"uniq_id":"z","cmd_t":"z/set","qos":1});
        discover(&b, domain, "z", cfg.clone());
        let mut h = start(&b, json!({"broker":BROKER}));
        let a = h.find(domain, "a");
        let z = h.find(domain, "z");
        let config_topic = format!("homeassistant/{domain}/z/config");
        b.respond(move |topic, _| {
            if topic == "a/set" {
                vec![(config_topic.clone(), String::new()), (config_topic.clone(), cfg.to_string())]
            } else {
                vec![]
            }
        });
        assert!(h.call(&format!("{domain}.{service}"), &[&a, &z], json!({})).is_err());
        assert!(b.last_to("a/set").is_some());
        assert!(b.last_to("z/set").is_none());
        assert_eq!(h.state(&h.find(domain, "z")).state, if domain == "switch" { "off" } else { "unknown" });
    }
}

#[test]
fn invalid_switch_and_button_discovery_keeps_the_working_configuration() {
    for domain in ["switch", "button"] {
        let b = Broker::new();
        let original = json!({"cmd_t":"working/set"});
        discover(&b, domain, "control", original.clone());
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, "control");
        let mut invalid = vec![
            json!({"cmd_t":"bad/+"}),
            json!({"cmd_t":null}),
            json!({"cmd_t":""}),
            json!({"cmd_t":"bad/set","ret":"true"}),
            json!({"cmd_t":"bad/set","pl_prs":[]}),
        ];
        if domain == "switch" {
            invalid.pop();
            invalid.extend([
                json!({"cmd_t":"bad/set","stat_t":"bad/#/state"}),
                json!({"cmd_t":"bad/set","opt":"true"}),
                json!({"cmd_t":"bad/set","pl_on":{}}),
                json!({"cmd_t":"bad/set","stat_on":"None"}),
                json!({"cmd_t":"bad/set","stat_on":"same","stat_off":"same"}),
            ]);
        }
        for cfg in invalid {
            discover(&b, domain, "control", cfg);
            tick(&mut h);
            let service = if domain == "switch" { "turn_on" } else { "press" };
            h.call(&format!("{domain}.{service}"), &[&id], json!({})).unwrap();
            assert!(b.last_to("working/set").is_some());
            assert!(b.last_to("bad/set").is_none());
        }
    }
}

#[test]
fn switch_and_button_ack_failures_do_not_claim_success_or_retry_commands() {
    for domain in ["switch", "button"] {
        for qos in 1..=2 {
            let b = Broker::new();
            discover(&b, domain, "control", json!({"cmd_t":"control/set","qos":qos}));
            let mut h = start(&b, json!({"broker":BROKER}));
            let id = h.find(domain, "control");
            b.0.lock().unwrap().omit_puback = qos == 1;
            b.0.lock().unwrap().omit_pubcomp = qos == 2;
            let service = if domain == "switch" { "turn_on" } else { "press" };
            assert!(h.call(&format!("{domain}.{service}"), &[&id], json!({})).is_err());
            assert_eq!(h.state(&id).state, "unavailable");
            b.0.lock().unwrap().omit_puback = false;
            b.0.lock().unwrap().omit_pubcomp = false;
            h.advance(Duration::from_secs(17)).unwrap();
            tick(&mut h);
            assert_eq!(b.published().iter().filter(|(t, _)| t == "control/set").count(), 1);
            assert_eq!(h.state(&id).state, if domain == "switch" { "off" } else { "unknown" });
            h.call(&format!("{domain}.{service}"), &[&id], json!({})).unwrap();
            assert_ne!(h.state(&id).state, "unavailable");
        }
    }
}
