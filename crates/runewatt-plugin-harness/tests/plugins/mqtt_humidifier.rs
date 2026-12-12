use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"uniq_id":"dry","cmd_t":"dry/power/set","hum_cmd_t":"dry/humidity/set"})
}
fn discover(b: &Broker, cfg: &Value) {
    b.publish("homeassistant/humidifier/dry/config", &cfg.to_string(), true);
}

#[test]
fn humidifier_reports_validate_round_reset_and_protect_metadata() {
    let b = Broker::new();
    let mut c = config();
    c.as_object_mut().unwrap().extend(json!({"stat_t":"dry/state","hum_stat_t":"dry/humidity","curr_hum_t":"dry/current",
        "mode_stat_t":"dry/mode","mode_cmd_t":"dry/mode/set","modes":["auto","sleep"],"act_t":"dry/action",
        "min_hum":30,"max_hum":70,"pl_rst_hum":"reset","pl_rst_mode":"reset","json_attr_t":"dry/attrs","dev_cla":"dehumidifier"}).as_object().unwrap().clone());
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.state(&id).supported_features, 1);
    for (topic, payload, key, expected) in [
        ("dry/humidity", "40.5", "humidity", json!(40)),
        ("dry/humidity", "41.5", "humidity", json!(42)),
        ("dry/current", "100.4", "current_humidity", json!(100)),
        ("dry/mode", "sleep", "mode", json!("sleep")),
        ("dry/action", "drying", "action", json!("drying")),
    ] {
        b.publish(topic, payload, false);
        tick(&mut h);
        let actual = h.attr(&id, key);
        if expected.is_number() {
            assert_eq!(actual.as_f64(), expected.as_f64());
        } else {
            assert_eq!(actual, expected);
        }
    }
    for (topic, bad, key) in [
        ("dry/humidity", "29", "humidity"),
        ("dry/humidity", "NaN", "humidity"),
        ("dry/current", "101", "current_humidity"),
        ("dry/current", "inf", "current_humidity"),
        ("dry/mode", "bad", "mode"),
        ("dry/action", "None", "action"),
    ] {
        let before = h.attr(&id, key).clone();
        b.publish(topic, bad, false);
        tick(&mut h);
        assert_eq!(h.attr(&id, key), before);
    }
    b.publish("dry/state", "ON", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    b.publish("dry/state", " ON ", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    b.publish("dry/state", "None", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("dry/attrs",r#"{"humidity":99,"current_humidity":99,"mode":"bad","action":"fake","min_humidity":0,"max_humidity":100,"available_modes":["bad"],"battery":81}"#,false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "humidity"), 42.0);
    assert_eq!(h.attr(&id, "mode"), "sleep");
    assert_eq!(h.attr(&id, "action"), "drying");
    assert_eq!(h.attr(&id, "min_humidity"), 30.0);
    assert_eq!(h.attr(&id, "battery"), 81);
    for (topic, key) in [("dry/humidity", "humidity"), ("dry/current", "current_humidity"), ("dry/mode", "mode")] {
        b.publish(topic, "reset", false);
        tick(&mut h);
        assert_eq!(h.attr(&id, key), Value::Null);
    }
}

#[test]
fn humidifier_commands_use_templates_per_field_optimism_and_all_target_validation() {
    let b = Broker::new();
    let mut c = config();
    c.as_object_mut().unwrap().extend(json!({"qos":2,"ret":true,"mode_cmd_t":"dry/mode/set","modes":["auto","sleep"],"hum_stat_t":"dry/humidity",
        "cmd_tpl":"power={{ value }}","hum_cmd_tpl":"{\"target\":{{ value }},\"entity\":{{ entity_id | tojson }}}","mode_cmd_tpl":"mode={{ value }}"}).as_object().unwrap().clone());
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    assert!(h.call("humidifier.toggle", &[&id], json!({})).is_err());
    h.call("humidifier.turn_on", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(b.last_to("dry/power/set").as_deref(), Some("power=ON"));
    h.call("humidifier.toggle", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "off");
    h.call("humidifier.set_humidity", &[&id], json!({"humidity":45.5})).unwrap();
    let payload: Value = serde_json::from_str(&b.last_to("dry/humidity/set").unwrap()).unwrap();
    assert_eq!(payload, json!({"target":45.5,"entity":id}));
    assert_eq!(h.attr(&id, "humidity"), Value::Null);
    h.call("humidifier.set_mode", &[&id], json!({"mode":"sleep"})).unwrap();
    assert_eq!(h.attr(&id, "mode"), "sleep");
    assert_eq!(b.0.lock().unwrap().retained["dry/mode/set"], b"mode=sleep");
    let before = b.published().len();
    for (service, data) in [
        ("set_humidity", json!({"humidity":101})),
        ("set_humidity", json!({"humidity":"40"})),
        ("set_humidity", json!({})),
        ("set_mode", json!({"mode":"bad"})),
        ("turn_on", json!({"humidity":50})),
    ] {
        assert!(h.call(&format!("humidifier.{service}"), &[&id], data).is_err());
    }
    assert_eq!(b.published().len(), before);
    let mut second = c.clone();
    second["uniq_id"] = json!("second");
    second["min_hum"] = json!(60);
    b.publish("homeassistant/humidifier/second/config", &second.to_string(), true);
    tick(&mut h);
    let other = h.find("humidifier", "second");
    assert!(h.call("humidifier.set_humidity", &[&id, &other], json!({"humidity":50})).is_err());
    assert_eq!(b.published().len(), before);
}

#[test]
fn humidifier_fresh_reports_win_during_acknowledgment_and_failures_do_not_retry() {
    for qos in 1..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["optimistic"] = json!(true);
        c["hum_stat_t"] = json!("dry/humidity");
        discover(&b, &c);
        b.publish("dry/humidity", "40", true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("humidifier", "dry");
        b.respond(
            |topic, _| if topic == "dry/humidity/set" { vec![("dry/humidity".into(), "40".into())] } else { vec![] },
        );
        h.call("humidifier.set_humidity", &[&id], json!({"humidity":60})).unwrap();
        assert_eq!(h.attr(&id, "humidity"), 40.0);
    }
    let b = Broker::new();
    let mut c = config();
    c["qos"] = json!(1);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    b.0.lock().unwrap().omit_puback = true;
    assert!(h.call("humidifier.set_humidity", &[&id], json!({"humidity":60})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "humidity"), Value::Null);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "dry/humidity/set").count(), 1);
}

#[test]
fn humidifier_envelopes_templates_availability_edits_and_removal() {
    let b = Broker::new();
    let mut c = config();
    c.as_object_mut().unwrap().extend(
        json!({"p":"humidifier","stat_t":"dry/all","hum_stat_t":"dry/all","curr_hum_t":"dry/all",
        "stat_val_tpl":"{% if 'power' in value_json %}{{ value_json.power }}{% endif %}",
        "hum_state_tpl":"{% if 'target' in value_json %}{{ value_json.target }}{% endif %}",
        "curr_hum_tpl":"{% if 'humidity' in value_json %}{{ value_json.humidity }}{% endif %}",
        "mode_cmd_t":"dry/mode/set","modes":"auto"})
        .as_object()
        .unwrap()
        .clone(),
    );
    let mut envelope = json!({"dev":{"ids":"dry"},"o":{"name":"fixture"},"avty_t":"dry/online","cmps":{"dry":c}});
    b.publish("homeassistant/device/dry/config", &envelope.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("dry/online", "online", true);
    b.publish("dry/all", r#"{"power":"ON","target":50,"humidity":42}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "humidity"), 50.0);
    assert_eq!(h.attr(&id, "available_modes"), json!(["auto"]));
    b.publish("dry/all", r#"{"humidity":43}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "humidity"), 50.0);
    assert_eq!(h.attr(&id, "current_humidity"), 43.0);
    for (key, bad) in [
        ("hum_cmd_t", json!("bad/#")),
        ("min_hum", json!(100)),
        ("max_hum", json!(101)),
        ("modes", json!(["None"])),
        ("modes", json!(["auto", "auto"])),
        ("modes", json!((0..64).map(|i| format!("{i}{}", "x".repeat(100))).collect::<Vec<_>>())),
        ("hum_cmd_tpl", json!(false)),
        ("dev_cla", json!("fan")),
        ("optimistic", json!("yes")),
    ] {
        let mut invalid = envelope.clone();
        invalid["cmps"]["dry"][key] = bad;
        b.publish("homeassistant/device/dry/config", &invalid.to_string(), true);
        tick(&mut h);
        assert_eq!(h.attr(&id, "humidity"), 50.0);
    }
    envelope["cmps"]["dry"]["hum_stat_t"] = json!("dry/new");
    envelope["cmps"]["dry"].as_object_mut().unwrap().remove("hum_state_tpl");
    b.publish("homeassistant/device/dry/config", &envelope.to_string(), true);
    tick(&mut h);
    // The report route changed, but unchanged availability remains online.
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("dry/new", "60", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "humidity"), 60.0);
    envelope["cmps"]["dry"] = json!({"p":"humidifier"});
    b.publish("homeassistant/device/dry/config", &envelope.to_string(), true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
    assert!(!b.subscriptions().contains(&"dry/new".into()));
}

#[test]
fn humidifier_failed_templates_and_discovery_replacement_do_not_apply_old_estimates() {
    let b = Broker::new();
    let mut c = config();
    c["hum_cmd_tpl"] = json!("{{ unsupported() }}");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("humidifier", "dry");
    let before = b.published().len();
    assert!(h.call("humidifier.set_humidity", &[&id], json!({"humidity":60})).is_err());
    assert_eq!(b.published().len(), before);
    assert!(h.attr(&id, "mqtt_template_errors")["target_humidity_command_template"].is_string());
    c["hum_cmd_tpl"] = json!("{{ value }}");
    discover(&b, &c);
    tick(&mut h);
    h.call("humidifier.set_humidity", &[&id], json!({"humidity":50})).unwrap();
    assert_eq!(h.attr(&id, "humidity"), 50.0);
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
    c["qos"] = json!(1);
    discover(&b, &c);
    tick(&mut h);
    let mut changed = c.clone();
    changed["hum_stat_t"] = json!("new/humidity");
    b.respond(move |topic, _| {
        if topic == "dry/humidity/set" {
            vec![("homeassistant/humidifier/dry/config".into(), changed.to_string())]
        } else {
            vec![]
        }
    });
    h.call("humidifier.set_humidity", &[&id], json!({"humidity":60})).unwrap();
    assert_eq!(h.attr(&id, "humidity"), Value::Null, "the old command cannot estimate the replacement entity");
    b.publish("new/humidity", "35", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "humidity"), 35.0);
}
