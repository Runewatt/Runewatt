use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"uniq_id":"door", "cmd_t":"door/set", "stat_t":"door/state", "pl_open":"RELEASE"})
}
fn discover(b: &Broker, cfg: &Value) {
    b.publish("homeassistant/lock/door/config", &cfg.to_string(), true);
}

#[test]
fn lock_reports_include_opening_resets_and_preserve_state_after_invalid_messages() {
    let b = Broker::new();
    let mut cfg = config();
    cfg["json_attr_t"] = json!("door/attributes");
    discover(&b, &cfg);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.host().entities[&id].supported_features, 1);
    assert_eq!(h.attr(&id, "assumed_state"), false);
    for (payload, state) in [
        ("LOCKED", "locked"),
        ("UNLOCKED", "unlocked"),
        ("LOCKING", "locking"),
        ("UNLOCKING", "unlocking"),
        ("JAMMED", "jammed"),
        ("OPENING", "opening"),
        ("OPEN", "open"),
    ] {
        b.publish("door/state", payload, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        for bad in ["", "   ", "invalid", "locked", " LOCKED "] {
            b.publish("door/state", bad, false);
            tick(&mut h);
            assert_eq!(h.state(&id).state, state);
        }
    }
    b.publish(
        "door/attributes",
        r#"{"code_format":"spoof","changed_by":"spoof","supported_features":0,"battery":90}"#,
        false,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "code_format"), Value::Null);
    assert_eq!(h.attr(&id, "changed_by"), Value::Null);
    assert_eq!(h.attr(&id, "battery"), 90);
    b.publish("door/state", "None", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
}

#[test]
fn lock_custom_payloads_abbreviations_and_code_templates_round_trip() {
    let b = Broker::new();
    let cfg = json!({"uniq_id":"door","cmd_t":"door/set","stat_t":"door/state",
        "pl_lock":"bolt", "pl_unlk":"unbolt", "pl_open":"release", "pl_rst":"reset",
        "stat_locked":"latched", "stat_unlocked":"free", "stat_locking":"engaging", "stat_unlocking":"retracting",
        "stat_jam":"stuck", "stat_open":"ajar", "stat_opening":"releasing", "val_tpl":"{{ value_json.position }}",
        "cod_form":"^\\d{4}$", "cmd_tpl":"{\"action\":{{ value | tojson }},\"code\":{{ code | tojson }}}"});
    discover(&b, &cfg);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    assert_eq!(h.attr(&id, "code_format"), r"^\d{4}$");
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
    for (payload, state) in [
        ("latched", "locked"),
        ("free", "unlocked"),
        ("engaging", "locking"),
        ("retracting", "unlocking"),
        ("stuck", "jammed"),
        ("ajar", "open"),
        ("releasing", "opening"),
        ("reset", "unknown"),
    ] {
        b.publish("door/state", &json!({"position":payload}).to_string(), false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
    }
    for (service, action) in [("lock", "bolt"), ("unlock", "unbolt"), ("open", "release")] {
        h.call(&format!("lock.{service}"), &[&id], json!({"code":"0123"})).unwrap();
        let payload: Value = serde_json::from_str(&b.last_to("door/set").unwrap()).unwrap();
        assert_eq!(payload, json!({"action":action,"code":"0123"}));
        assert_eq!(h.state(&id).state, "unknown", "must wait for a report");
    }
    assert!(!format!("{:?}", h.host().logs).contains("0123"));
}

#[test]
fn lock_optional_codes_are_null_in_templates_and_command_only_state_starts_unknown() {
    let b = Broker::new();
    let cfg = json!({"uniq_id":"door","cmd_t":"door/set", "pl_open":"OPEN",
        "cmd_tpl":"{\"action\":{{ value | tojson }},\"code\":{{ code | tojson }}}"});
    discover(&b, &cfg);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "assumed_state"), true);
    for (service, state) in [("lock", "locked"), ("unlock", "unlocked"), ("open", "open")] {
        h.call(&format!("lock.{service}"), &[&id], json!({})).unwrap();
        assert_eq!(h.state(&id).state, state);
        let payload: Value = serde_json::from_str(&b.last_to("door/set").unwrap()).unwrap();
        assert_eq!(payload["code"], Value::Null);
    }
    h.call("lock.lock", &[&id], json!({"code":"a\"b\\c"})).unwrap();
    let payload: Value = serde_json::from_str(&b.last_to("door/set").unwrap()).unwrap();
    assert_eq!(payload["code"], "a\"b\\c");
}

#[test]
fn lock_preflight_rejects_invalid_codes_templates_and_all_targets_before_publishing() {
    let b = Broker::new();
    let mut cfg = config();
    cfg["cod_form"] = json!(r"^\d{4}$");
    discover(&b, &cfg);
    b.publish("homeassistant/lock/plain/config", r#"{"uniq_id":"plain","cmd_t":"plain/set"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    let plain = h.find("lock", "plain");
    let count = b.published().len();
    for data in [
        json!({}),
        json!({"code":"123"}),
        json!({"code":"12345"}),
        json!({"code":1234}),
        json!({"code":null}),
        json!({"code":true}),
        json!({"code":"x1234"}),
        json!({"code":"1234","ignore":true}),
    ] {
        let error = h.call("lock.unlock", &[&plain, &id], data).unwrap_err();
        assert!(!error.contains("1234"));
    }
    assert!(h.call("lock.open", &[&id, &plain], json!({"code":"1234"})).is_err());
    assert!(h.call("lock.toggle", &[&id], json!({"code":"1234"})).is_err());
    assert!(h.call("fan.turn_on", &[&id], json!({})).is_err());
    assert_eq!(b.published().len(), count);
    cfg["cmd_tpl"] = json!("{{ unsupported() }}");
    discover(&b, &cfg);
    tick(&mut h);
    assert!(h.attr(&id, "mqtt_template_errors")["command_template"].is_string());
    assert!(h.call("lock.unlock", &[&id], json!({"code":"1234"})).is_err());
    assert_eq!(b.published().len(), count);
}

#[test]
fn lock_invalid_discovery_preserves_configuration_and_updates_replace_routes_and_capabilities() {
    let b = Broker::new();
    let mut cfg = config();
    discover(&b, &cfg);
    b.publish("door/state", "LOCKED", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    for bad in [
        json!({"cmd_t":"bad/#"}),
        json!({"stat_t":"bad/#/tail"}),
        json!({"cod_form":"(?=a)"}),
        json!({"cod_form":123}),
        json!({"cod_form":"["}),
        json!({"pl_open":null}),
        json!({"pl_lock":"UNLOCK"}),
        json!({"stat_jam":"LOCKED"}),
        json!({"pl_rst":"OPEN"}),
        json!({"retain":"true"}),
        json!({"optimistic":1}),
    ] {
        let mut edit = cfg.clone();
        edit.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        discover(&b, &edit);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "locked");
        assert_eq!(h.host().entities[&id].supported_features, 1);
    }
    cfg["stat_t"] = json!("door/new");
    cfg.as_object_mut().unwrap().remove("pl_open");
    discover(&b, &cfg);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.host().entities[&id].supported_features, 0);
    b.publish("door/state", "OPEN", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("door/new", "UNLOCKED", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unlocked");
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("homeassistant/lock/door/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}

#[test]
fn lock_qos_retention_and_reports_during_acknowledgment_do_not_invent_success() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut cfg = config();
        cfg["optimistic"] = json!(true);
        cfg["retain"] = json!(true);
        cfg["qos"] = json!(qos);
        discover(&b, &cfg);
        b.publish("door/state", "UNLOCKED", true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("lock", "door");
        if qos > 0 {
            b.respond(|t, _| if t == "door/set" { vec![("door/state".into(), "JAMMED".into())] } else { vec![] });
        }
        h.call("lock.lock", &[&id], json!({})).unwrap();
        assert_eq!(b.0.lock().unwrap().retained["door/set"], b"LOCK");
        assert_eq!(h.state(&id).state, if qos == 0 { "locked" } else { "jammed" });
    }
    let b = Broker::new();
    let mut cfg = config();
    cfg["qos"] = json!(1);
    cfg["optimistic"] = json!(true);
    discover(&b, &cfg);
    b.publish("door/state", "LOCKED", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    b.0.lock().unwrap().omit_puback = true;
    assert!(h.call("lock.unlock", &[&id], json!({})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "door/set").count(), 1);
}

#[test]
fn lock_repeated_state_report_during_acknowledgment_overrides_optimism() {
    let b = Broker::new();
    let mut cfg = config();
    cfg["optimistic"] = json!(true);
    cfg["qos"] = json!(1);
    discover(&b, &cfg);
    b.publish("door/state", "LOCKED", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    b.respond(|t, _| if t == "door/set" { vec![("door/state".into(), "LOCKED".into())] } else { vec![] });
    h.call("lock.unlock", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "locked", "a fresh unchanged report still overrides an optimistic unlock");
}
