use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
fn config() -> Value {
    json!({"uniq_id":"valve","cmd_t":"valve/set","stat_t":"valve/state"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish("homeassistant/valve/valve/config", &c.to_string(), true);
}

#[test]
fn valve_binary_states_disabled_controls_resets_and_custom_payloads() {
    let b = Broker::new();
    let mut c = config();
    c.as_object_mut().unwrap().extend(
        json!({"pl_open":"GO","pl_cls":null,"pl_stop":"HALT","stat_open":"yes","stat_clsd":"no",
        "json_attr_t":"valve/attrs","dev_cla":"WATER"})
        .as_object()
        .unwrap()
        .clone(),
    );
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("valve", "valve");
    assert_eq!(h.state(&id).supported_features, 9);
    assert!(h.call("valve.toggle", &[&id], json!({})).is_err());
    assert!(h.call("valve.close_valve", &[&id], json!({})).is_err());
    h.call("valve.open_valve", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("valve/set").as_deref(), Some("GO"));
    assert_eq!(h.state(&id).state, "unknown");
    for (payload, state, closed) in [
        ("yes", "open", json!(false)),
        ("no", "closed", json!(true)),
        ("opening", "opening", json!(false)),
        ("closing", "closing", json!(false)),
        ("None", "unknown", Value::Null),
    ] {
        b.publish("valve/state", payload, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(h.attr(&id, "is_closed"), closed);
    }
    b.publish("valve/state", r#"{"state":"opening"}"#, false);
    tick(&mut h);
    h.call("valve.toggle", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("valve/set").as_deref(), Some("HALT"));
    assert_eq!(h.state(&id).state, "opening", "stop waits for the device");
    for bad in ["", "bad", " yes ", r#"{"position":50}"#] {
        b.publish("valve/state", bad, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "opening");
    }
    b.publish(
        "valve/attrs",
        r#"{"is_closed":true,"current_position":99,"reports_position":true,"supported_features":15,"battery":80}"#,
        false,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "is_closed"), false);
    assert_eq!(h.attr(&id, "current_position"), Value::Null);
    assert_eq!(h.attr(&id, "reports_position"), false);
    assert_eq!(h.attr(&id, "battery"), 80);
}

#[test]
fn valve_positions_scale_clamp_and_reconcile_motion_in_both_directions() {
    for (closed, open) in [(0, 200), (200, 0), (-100, 100)] {
        let b = Broker::new();
        let mut c = config();
        c["pos"] = json!(true);
        c["pos_clsd"] = json!(closed);
        c["pos_open"] = json!(open);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("valve", "valve");
        for (raw, expected) in [
            (closed, 0),
            ((closed + open) / 2, 50),
            (open, 100),
            (open + (open - closed), 100),
            (closed - (open - closed), 0),
        ] {
            b.publish("valve/state", &raw.to_string(), false);
            tick(&mut h);
            assert_eq!(h.attr(&id, "current_position"), expected);
            assert_eq!(h.state(&id).state, if expected == 0 { "closed" } else { "open" });
        }
        b.publish("valve/state", &json!({"position":(closed+open)/2,"state":"closing"}).to_string(), false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "closing");
        assert_eq!(h.attr(&id, "current_position"), 50);
        for bad in ["NaN", "inf", r#"{"state":"opening"}"#, r#"{"position":null}"#, r#"{"position":[]}"#] {
            b.publish("valve/state", bad, false);
            tick(&mut h);
            assert_eq!(h.state(&id).state, "closing");
            assert_eq!(h.attr(&id, "current_position"), 50);
        }
        b.publish("valve/state", "None", false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "current_position"), Value::Null);
        assert_eq!(h.state(&id).state, "closing");
        b.publish("valve/state", &closed.to_string(), false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "closed");
    }
}

#[test]
fn valve_commands_validate_batches_convert_positions_and_keep_reported_state() {
    let b = Broker::new();
    let mut c = config();
    c["pos"] = json!(true);
    c["pos_clsd"] = json!(200);
    c["pos_open"] = json!(0);
    c["qos"] = json!(2);
    c["ret"] = json!(true);
    c["pl_stop"] = json!("HALT");
    c["cmd_tpl"] = json!("{{ value }}");
    discover(&b, &c);
    b.publish("valve/state", "200", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("valve", "valve");
    assert_eq!(h.state(&id).supported_features, 15);
    for (service, data, payload) in [
        ("open_valve", json!({}), "0"),
        ("close_valve", json!({}), "200"),
        ("set_valve_position", json!({"position":25}), "150"),
        ("stop_valve", json!({}), "HALT"),
        ("toggle", json!({}), "0"),
    ] {
        h.call(&format!("valve.{service}"), &[&id], data).unwrap();
        assert_eq!(b.last_to("valve/set").as_deref(), Some(payload));
        assert_eq!(h.state(&id).state, "closed");
        assert_eq!(b.0.lock().unwrap().retained["valve/set"], payload.as_bytes());
    }
    let before = b.published().len();
    for data in
        [json!({}), json!({"position":-1}), json!({"position":101}), json!({"position":0.5}), json!({"position":"50"})]
    {
        assert!(h.call("valve.set_valve_position", &[&id], data).is_err());
    }
    assert!(h.call("valve.open_valve", &[&id], json!({"position":50})).is_err());
    assert_eq!(b.published().len(), before);
    b.publish(
        "homeassistant/valve/readonly/config",
        r#"{"uniq_id":"readonly","stat_t":"read/state","pos":true}"#,
        true,
    );
    tick(&mut h);
    let ro = h.find("valve", "readonly");
    assert_eq!(h.state(&ro).supported_features, 0);
    assert!(h.call("valve.open_valve", &[&id, &ro], json!({})).is_err());
    assert_eq!(b.published().len(), before);
    c["cmd_tpl"] = json!(
        r#"{"native":{{ value }},"percent":{{ position }},"closed":{{ position_closed }},"open":{{ position_open }},"entity":{{ entity_id | tojson }}}"#
    );
    discover(&b, &c);
    tick(&mut h);
    h.call("valve.set_valve_position", &[&id], json!({"position":25})).unwrap();
    let payload: Value = serde_json::from_str(&b.last_to("valve/set").unwrap()).unwrap();
    assert_eq!(payload["native"], 150);
    assert_eq!(payload["percent"].as_f64(), Some(25.0));
    assert_eq!(payload["entity"], id);
}

#[test]
fn valve_optimistic_reports_win_during_acknowledgment_and_failures_do_not_retry() {
    for qos in 1..=2 {
        let b = Broker::new();
        let mut c = config();
        c["pos"] = json!(true);
        c["optimistic"] = json!(true);
        c["qos"] = json!(qos);
        discover(&b, &c);
        b.publish("valve/state", "25", true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("valve", "valve");
        b.respond(
            |topic, _| if topic == "valve/set" { vec![("valve/state".into(), "opening".into())] } else { vec![] },
        );
        h.call("valve.open_valve", &[&id], json!({})).unwrap();
        assert_eq!(h.state(&id).state, "opening");
        assert_eq!(h.attr(&id, "current_position"), 25);
        b.respond(|topic, _| if topic == "valve/set" { vec![("valve/state".into(), "25".into())] } else { vec![] });
        h.call("valve.set_valve_position", &[&id], json!({"position":75})).unwrap();
        assert_eq!(h.attr(&id, "current_position"), 25);
        assert_eq!(h.state(&id).state, "open");
    }
    let b = Broker::new();
    let mut c = config();
    c["pos"] = json!(true);
    c["qos"] = json!(1);
    c.as_object_mut().unwrap().remove("stat_t");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("valve", "valve");
    h.call("valve.close_valve", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "closed");
    b.0.lock().unwrap().omit_puback = true;
    assert!(h.call("valve.open_valve", &[&id], json!({})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    // Reconnect preserves the last accepted estimate, never the failed open command.
    assert_eq!(h.state(&id).state, "closed");
    assert_eq!(h.attr(&id, "current_position"), 0);
    assert_eq!(b.published().iter().filter(|(t, p)| t == "valve/set" && p == "100").count(), 1);
}

#[test]
fn valve_envelopes_validate_configuration_templates_availability_and_removal() {
    let b = Broker::new();
    let mut c = config();
    c["p"] = json!("valve");
    c["pos"] = json!(true);
    c["val_tpl"] = json!("{% if 'position' in value_json %}{{ value_json | tojson }}{% endif %}");
    let mut envelope = json!({"dev":{"ids":"valve"},"o":{"name":"fixture"},"avty_t":"valve/online","cmps":{"valve":c}});
    b.publish("homeassistant/device/valve/config", &envelope.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("valve", "valve");
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("valve/online", "online", true);
    b.publish("valve/state", r#"{"position":30,"state":"opening"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_position"), 30);
    for (key, bad) in [
        ("pl_open", json!("OPEN")),
        ("pl_cls", Value::Null),
        ("stat_open", json!("OPEN")),
        ("pos_open", json!(0)),
        ("pos_open", json!(1.5)),
        ("pos", json!("true")),
        ("cmd_t", json!("bad/#")),
        ("dev_cla", json!("door")),
    ] {
        let mut invalid = envelope.clone();
        invalid["cmps"]["valve"][key] = bad;
        b.publish("homeassistant/device/valve/config", &invalid.to_string(), true);
        tick(&mut h);
        assert_eq!(h.attr(&id, "current_position"), 30);
    }
    b.publish("valve/state", r#"{"battery":1}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_position"), 30);
    envelope["cmps"]["valve"]["cmd_tpl"] = json!("{{ unsupported() }}");
    b.publish("homeassistant/device/valve/config", &envelope.to_string(), true);
    tick(&mut h);
    let before = b.published().len();
    assert!(h.call("valve.open_valve", &[&id], json!({})).is_err());
    assert_eq!(b.published().len(), before);
    envelope["cmps"]["valve"] = json!({"p":"valve"});
    b.publish("homeassistant/device/valve/config", &envelope.to_string(), true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
