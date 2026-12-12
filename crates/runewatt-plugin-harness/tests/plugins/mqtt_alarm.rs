use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"uniq_id":"alarm","cmd_t":"alarm/set","stat_t":"alarm/state"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish("homeassistant/alarm_control_panel/alarm/config", &c.to_string(), true);
}

#[test]
fn alarm_reports_validate_states_resets_templates_and_protect_code_metadata() {
    let b = Broker::new();
    let mut c = config();
    c["json_attr_t"] = json!("alarm/attrs");
    c["code"] = json!("0123456789");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("alarm_control_panel", "alarm");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.state(&id).supported_features, 63);
    for state in [
        "disarmed",
        "armed_home",
        "armed_away",
        "armed_night",
        "armed_vacation",
        "armed_custom_bypass",
        "pending",
        "arming",
        "disarming",
        "triggered",
    ] {
        b.publish("alarm/state", state, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        for bad in ["", " ", "ARMED_HOME", " armed_home ", "invalid"] {
            b.publish("alarm/state", bad, false);
            tick(&mut h);
            assert_eq!(h.state(&id).state, state);
        }
    }
    b.publish("alarm/attrs",r#"{"code_format":"fake","code_arm_required":false,"code_disarm_required":false,"code_trigger_required":false,"changed_by":"fake","supported_features":0,"battery":82}"#,false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "code_format"), "number");
    for key in ["code_arm_required", "code_disarm_required", "code_trigger_required"] {
        assert_eq!(h.attr(&id, key), true);
    }
    assert_eq!(h.attr(&id, "changed_by"), Value::Null);
    assert_eq!(h.attr(&id, "battery"), 82);
    assert!(!h.state(&id).attributes.to_string().contains("0123456789"));
    b.publish("alarm/state", "None", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    c["val_tpl"] = json!("{% if 'state' in value_json %}{{ value_json.state }}{% endif %}");
    discover(&b, &c);
    tick(&mut h);
    b.publish("alarm/state", r#"{"state":"armed_home"}"#, false);
    tick(&mut h);
    b.publish("alarm/state", r#"{"battery":5}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "armed_home");
}

#[test]
fn alarm_commands_cover_all_modes_and_preserve_reported_state() {
    let b = Broker::new();
    let mut c = config();
    c["code"] = json!("REMOTE_CODE_TEXT");
    c["cmd_tpl"] = json!(r#"{"action":{{action|tojson}},"code":{{code|tojson}},"entity":{{entity_id|tojson}}}"#);
    for (key, value) in [
        ("pl_arm_home", "home"),
        ("pl_arm_away", "away"),
        ("pl_arm_nite", "night"),
        ("pl_arm_vacation", "holiday"),
        ("pl_arm_custom_b", "custom"),
        ("pl_disarm", "off"),
        ("pl_trig", "siren"),
    ] {
        c[key] = json!(value);
    }
    discover(&b, &c);
    b.publish("alarm/state", "disarmed", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("alarm_control_panel", "alarm");
    assert_eq!(h.attr(&id, "code_format"), "text");
    for (service, action) in [
        ("arm_home", "home"),
        ("arm_away", "away"),
        ("arm_night", "night"),
        ("arm_vacation", "holiday"),
        ("arm_custom_bypass", "custom"),
        ("disarm", "off"),
        ("trigger", "siren"),
    ] {
        h.call(&format!("alarm_control_panel.alarm_{service}"), &[&id], json!({"code":"open sesame"})).unwrap();
        let sent: Value = serde_json::from_str(&b.last_to("alarm/set").unwrap()).unwrap();
        assert_eq!(sent, json!({"action":action,"code":"open sesame","entity":id}));
        assert_eq!(h.state(&id).state, "disarmed");
        assert_eq!(h.attr(&id, "assumed_state"), false);
    }
}

#[test]
fn alarm_code_requirements_are_independent_and_invalid_batches_send_nothing() {
    let b = Broker::new();
    let mut c = config();
    c["code"] = json!("0123");
    c["cod_arm_req"] = json!(false);
    c["cod_trig_req"] = json!(false);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("alarm_control_panel", "alarm");
    h.call("alarm_control_panel.alarm_arm_home", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("alarm/set").as_deref(), Some("ARM_HOME"));
    h.call("alarm_control_panel.alarm_trigger", &[&id], json!({})).unwrap();
    let before = b.published().len();
    for data in [
        json!({}),
        json!({"code":"bad"}),
        json!({"code":123}),
        json!({"code":"0123","extra":true}),
        json!({"code":"x".repeat(1025)}),
    ] {
        let error = h.call("alarm_control_panel.alarm_disarm", &[&id], data).unwrap_err();
        assert!(!error.contains("0123"));
        assert_eq!(b.published().len(), before);
    }
    h.call("alarm_control_panel.alarm_disarm", &[&id], json!({"code":"0123"})).unwrap();
    c["uniq_id"] = json!("other");
    c["code"] = json!("9999");
    c["cmd_t"] = json!("other/set");
    b.publish("homeassistant/alarm_control_panel/other/config", &c.to_string(), true);
    tick(&mut h);
    let other = h.find("alarm_control_panel", "other");
    let before = b.published().len();
    assert!(h.call("alarm_control_panel.alarm_disarm", &[&id, &other], json!({"code":"0123"})).is_err());
    assert_eq!(b.published().len(), before);
}

#[test]
fn alarm_discovery_rejects_invalid_edits_and_refreshes_features_routes_and_codes() {
    let b = Broker::new();
    let mut c = config();
    discover(&b, &c);
    b.publish("alarm/state", "armed_away", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("alarm_control_panel", "alarm");
    for bad in [
        json!({"cmd_t":"bad/#"}),
        json!({"stat_t":"bad/#/x"}),
        json!({"sup_feat":["unknown"]}),
        json!({"sup_feat":["arm_home","arm_home"]}),
        json!({"sup_feat":1}),
        json!({"code":123}),
        json!({"code":""}),
        json!({"cod_dis_req":1}),
        json!({"pl_disarm":null}),
        json!({"ret":"true"}),
    ] {
        let mut edit = c.clone();
        edit.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        discover(&b, &edit);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "armed_away");
        assert_eq!(h.state(&id).supported_features, 63);
    }
    c["stat_t"] = json!("alarm/new");
    c["sup_feat"] = json!(["arm_night"]);
    c["code"] = json!("REMOTE_CODE");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.state(&id).supported_features, 4);
    assert_eq!(h.attr(&id, "code_format"), "number");
    b.publish("alarm/state", "disarmed", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    let before = b.published().len();
    assert!(h.call("alarm_control_panel.alarm_arm_home", &[&id], json!({"code":"1234"})).is_err());
    assert_eq!(b.published().len(), before);
    assert!(h.call("alarm_control_panel.alarm_arm_night", &[&id], json!({})).is_err());
    h.call("alarm_control_panel.alarm_arm_night", &[&id], json!({"code":"0000"})).unwrap();
    b.publish("alarm/new", "arming", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "arming");
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("homeassistant/alarm_control_panel/alarm/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}

#[test]
fn alarm_qos_retention_and_failed_delivery_do_not_invent_or_retry_actions() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["ret"] = json!(true);
        discover(&b, &c);
        b.publish("alarm/state", "disarmed", true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("alarm_control_panel", "alarm");
        h.call("alarm_control_panel.alarm_arm_away", &[&id], json!({})).unwrap();
        assert_eq!(b.0.lock().unwrap().retained["alarm/set"], b"ARM_AWAY");
        assert_eq!(h.state(&id).state, "disarmed");
    }
    let b = Broker::new();
    let mut c = config();
    c["qos"] = json!(1);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("alarm_control_panel", "alarm");
    b.0.lock().unwrap().omit_puback = true;
    assert!(h.call("alarm_control_panel.alarm_disarm", &[&id], json!({})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "alarm/set").count(), 1);
}

#[test]
fn alarm_device_envelopes_availability_and_template_failure_are_recoverable() {
    let b = Broker::new();
    let mut c = config();
    c["p"] = json!("alarm_control_panel");
    c["cmd_tpl"] = json!("{{ unsupported() }}");
    let mut envelope =
        json!({"dev":{"ids":"security"},"o":{"name":"fixture"},"avty_t":"alarm/online","cmps":{"panel":c}});
    let topic = "homeassistant/device/security/config";
    b.publish(topic, &envelope.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("alarm_control_panel", "alarm");
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("alarm/online", "online", true);
    b.publish("alarm/state", "disarmed", true);
    tick(&mut h);
    let before = b.published().len();
    assert!(h.call("alarm_control_panel.alarm_disarm", &[&id], json!({})).is_err());
    assert_eq!(b.published().len(), before);
    assert!(h.attr(&id, "mqtt_template_errors")["command_template"].is_string());
    envelope["cmps"]["panel"]["cmd_tpl"] = json!("{{action}}");
    b.publish(topic, &envelope.to_string(), true);
    tick(&mut h);
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
    h.call("alarm_control_panel.alarm_disarm", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("alarm/set").as_deref(), Some("DISARM"));
    envelope["cmps"]["panel"] = json!({"p":"alarm_control_panel"});
    b.publish(topic, &envelope.to_string(), true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
