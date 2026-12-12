use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"uniq_id":"tank","temp_cmd_t":"tank/temperature/set","mode_cmd_t":"tank/mode/set","pow_cmd_t":"tank/power/set", "temp_unit":"C"})
}
fn discover(b: &Broker, cfg: &Value) {
    b.publish("homeassistant/water_heater/tank/config", &cfg.to_string(), true);
}

#[test]
fn water_heater_reports_units_resets_and_owned_metadata() {
    for (unit, current, target, expected_unit) in [("C", "20.25", "50.5", "°C"), ("F", "68.5", "120.5", "°F")] {
        let b = Broker::new();
        let mut c = config();
        c["temp_unit"] = json!(unit);
        c["temp_stat_t"] = json!("tank/target");
        c["curr_temp_t"] = json!("tank/current");
        c["mode_stat_t"] = json!("tank/mode");
        c["json_attr_t"] = json!("tank/attrs");
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("water_heater", "tank");
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(h.state(&id).supported_features, 11);
        assert_eq!(h.attr(&id, "temperature"), Value::Null);
        b.publish("tank/current", current, false);
        b.publish("tank/target", target, false);
        b.publish("tank/mode", "heat_pump", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "heat_pump");
        assert_eq!(h.attr(&id, "current_temperature").as_f64(), current.parse::<f64>().ok());
        assert_eq!(h.attr(&id, "temperature_unit"), expected_unit);
        for bad in ["", " ", "NaN", "inf", "-500", "10001", "warm"] {
            b.publish("tank/target", bad, false);
            tick(&mut h);
            assert_eq!(h.attr(&id, "temperature").as_f64(), target.parse::<f64>().ok());
        }
        b.publish("tank/mode", "eco ", false);
        b.publish("tank/attrs",r#"{"temperature":999,"current_temperature":999,"operation_mode":"fake","operation_list":["bad"],"min_temp":0,"temperature_unit":"K","assumed_state":true,"battery":90}"#,false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "heat_pump");
        assert_eq!(h.attr(&id, "operation_mode"), "heat_pump");
        assert_eq!(h.attr(&id, "temperature_unit"), expected_unit);
        assert_eq!(h.attr(&id, "assumed_state"), false);
        assert_eq!(h.attr(&id, "battery"), 90);
        assert!(h.attr(&id, "min_temp").as_f64().unwrap() > 40.0);
        for (topic, key) in
            [("tank/current", "current_temperature"), ("tank/target", "temperature"), ("tank/mode", "operation_mode")]
        {
            b.publish(topic, "None", false);
            tick(&mut h);
            assert_eq!(h.attr(&id, key), Value::Null);
        }
        assert_eq!(h.state(&id).state, "unknown");
    }
}

#[test]
fn water_heater_commands_validate_complete_batches_and_keep_power_unestimated() {
    let b = Broker::new();
    let mut c = config();
    c["qos"] = json!(2);
    c["ret"] = json!(true);
    c["initial"] = json!(48);
    c["temp_cmd_tpl"] = json!("{\"value\":{{ value }},\"id\":{{ entity_id | tojson }}}");
    c["mode_cmd_tpl"] = json!("mode={{ value }}");
    c["pow_cmd_tpl"] = json!("power={{ value }}");
    c["pl_on"] = json!("START");
    c["pl_off"] = json!("END");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "temperature"), 48.0);
    h.call("water_heater.set_temperature", &[&id], json!({"temperature":52.5,"operation_mode":"eco"})).unwrap();
    assert_eq!(h.state(&id).state, "eco");
    assert_eq!(h.attr(&id, "temperature"), 52.5);
    assert_eq!(b.last_to("tank/mode/set").as_deref(), Some("mode=eco"));
    let payload: Value = serde_json::from_str(&b.last_to("tank/temperature/set").unwrap()).unwrap();
    assert_eq!(payload, json!({"value":52.5,"id":id}));
    h.call("water_heater.turn_on", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("tank/power/set").as_deref(), Some("power=START"));
    h.call("water_heater.turn_off", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "eco");
    assert_eq!(b.0.lock().unwrap().retained["tank/power/set"], b"power=END");
    h.call("water_heater.set_operation_mode", &[&id], json!({"operation_mode":"gas"})).unwrap();
    assert_eq!(h.state(&id).state, "gas");
    let before = b.published().len();
    for (service, data) in [
        ("set_temperature", json!({"temperature":100,"operation_mode":"off"})),
        ("set_temperature", json!({"temperature":50,"operation_mode":"bad"})),
        ("set_temperature", json!({"temperature":"50"})),
        ("set_temperature", json!({"temperature":50,"hvac_mode":"heat"})),
        ("set_temperature", json!({"operation_mode":"eco"})),
        ("turn_off", json!({"operation_mode":"eco"})),
        ("set_operation_mode", json!({})),
        ("toggle", json!({})),
    ] {
        assert!(h.call(&format!("water_heater.{service}"), &[&id], data).is_err());
    }
    assert_eq!(b.published().len(), before);
    b.publish(
        "homeassistant/water_heater/read/config",
        r#"{"uniq_id":"read","temp_stat_t":"read/temp","mode_stat_t":"read/mode"}"#,
        true,
    );
    tick(&mut h);
    let ro = h.find("water_heater", "read");
    assert_eq!(h.state(&ro).supported_features, 0);
    assert_eq!(h.attr(&ro, "temperature"), Value::Null);
    assert!(h.call("water_heater.set_temperature", &[&id, &ro], json!({"temperature":50})).is_err());
    assert_eq!(b.published().len(), before);
}

#[test]
fn water_heater_fresh_reports_win_and_failed_delivery_never_retries() {
    for qos in 1..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["optimistic"] = json!(true);
        c["temp_stat_t"] = json!("tank/target");
        c["mode_stat_t"] = json!("tank/mode");
        discover(&b, &c);
        b.publish("tank/target", "45", true);
        b.publish("tank/mode", "off", true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("water_heater", "tank");
        b.respond(|topic, _| match topic {
            "tank/mode/set" => vec![("tank/mode".into(), "off".into())],
            "tank/temperature/set" => vec![("tank/target".into(), "None".into())],
            _ => vec![],
        });
        h.call("water_heater.set_temperature", &[&id], json!({"temperature":55,"operation_mode":"eco"})).unwrap();
        assert_eq!(h.state(&id).state, "off");
        assert_eq!(h.attr(&id, "temperature"), Value::Null);
    }
    let b = Broker::new();
    let mut c = config();
    c["qos"] = json!(1);
    c["temp_stat_t"] = json!("tank/target");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    b.0.lock().unwrap().omit_puback = true;
    assert!(h.call("water_heater.set_temperature", &[&id], json!({"temperature":55})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "temperature"), Value::Null);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "tank/temperature/set").count(), 1);
}

#[test]
fn water_heater_envelope_templates_validation_availability_and_removal() {
    let b = Broker::new();
    let mut c = config();
    c["p"] = json!("water_heater");
    c["modes"] = json!("eco");
    c["temp_stat_t"] = json!("tank/all");
    c["curr_temp_t"] = json!("tank/all");
    c["mode_stat_t"] = json!("tank/all");
    c["val_tpl"] = json!("{% if 'target' in value_json %}{{ value_json.target }}{% endif %}");
    c["curr_temp_tpl"] = json!("{% if 'current' in value_json %}{{ value_json.current }}{% endif %}");
    c["mode_stat_tpl"] = json!("{% if 'mode' in value_json %}{{ value_json.mode }}{% endif %}");
    let mut env = json!({"dev":{"ids":"tank"},"o":{"name":"fixture"},"avty_t":"tank/online","cmps":{"tank":c}});
    b.publish("homeassistant/device/tank/config", &env.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("tank/online", "online", true);
    b.publish("tank/all", r#"{"target":50,"current":35,"mode":"eco"}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "eco");
    assert_eq!(h.attr(&id, "temperature"), 50.0);
    assert_eq!(h.attr(&id, "operation_list"), json!(["eco"]));
    b.publish("tank/all", r#"{"current":36}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "temperature"), 50.0);
    assert_eq!(h.attr(&id, "current_temperature"), 36.0);
    for (key, bad) in [
        ("temp_cmd_t", json!("bad/#")),
        ("temp_stat_t", json!("bad#")),
        ("min_temp", json!(60)),
        ("max_temp", json!(-300)),
        ("initial", json!(100)),
        ("precision", json!(0.2)),
        ("temp_unit", json!("K")),
        ("modes", json!(["None"])),
        ("modes", json!(["eco", "eco"])),
        ("modes", json!([])),
        ("modes", json!((0..64).map(|i| format!("{i}{}", "x".repeat(100))).collect::<Vec<_>>())),
        ("temp_cmd_tpl", json!(false)),
        ("optimistic", json!("yes")),
        ("ret", json!(1)),
        ("pl_on", json!("OFF")),
    ] {
        let mut invalid = env.clone();
        invalid["cmps"]["tank"][key] = bad;
        b.publish("homeassistant/device/tank/config", &invalid.to_string(), true);
        tick(&mut h);
        assert_eq!(h.attr(&id, "temperature"), 50.0, "accepted invalid {key}");
    }
    env["cmps"]["tank"]["temp_stat_t"] = json!("tank/new");
    env["cmps"]["tank"]["temp_stat_tpl"] = json!("{{ value }}");
    b.publish("homeassistant/device/tank/config", &env.to_string(), true);
    tick(&mut h);
    b.publish("tank/online", "online", false);
    b.publish("tank/new", "55", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "temperature"), 55.0);
    env["cmps"]["tank"] = json!({"p":"water_heater"});
    b.publish("homeassistant/device/tank/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}

#[test]
fn water_heater_failed_templates_and_replacement_discard_old_estimates() {
    let b = Broker::new();
    let mut c = config();
    c["temp_cmd_tpl"] = json!("{{ unsupported() }}");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("water_heater", "tank");
    let before = b.published().len();
    assert!(h.call("water_heater.set_temperature", &[&id], json!({"temperature":55,"operation_mode":"eco"})).is_err());
    assert_eq!(b.published().len(), before);
    assert!(h.attr(&id, "mqtt_template_errors")["temperature_command_template"].is_string());
    c["temp_cmd_tpl"] = json!("{{ value }}");
    c["qos"] = json!(1);
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
    let mut changed = c.clone();
    changed["temp_stat_t"] = json!("new/target");
    b.respond(move |topic, _| {
        if topic == "tank/temperature/set" {
            vec![("homeassistant/water_heater/tank/config".into(), changed.to_string())]
        } else {
            vec![]
        }
    });
    h.call("water_heater.set_temperature", &[&id], json!({"temperature":55})).unwrap();
    assert_eq!(h.attr(&id, "temperature"), Value::Null);
    b.publish("new/target", "48", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "temperature"), 48.0);
}
