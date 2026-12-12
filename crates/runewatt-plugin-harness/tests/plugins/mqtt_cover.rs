use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"uniq_id":"blind","cmd_t":"blind/set","stat_t":"blind/state",
    "pos_t":"blind/position","set_pos_t":"blind/position/set","pos_clsd":200,"pos_open":0,
    "tilt_cmd_t":"blind/tilt/set","tilt_status_t":"blind/tilt","tilt_min":0,"tilt_max":180,
    "tilt_clsd_val":0,"tilt_opnd_val":90,"pl_stop_tilt":"halt"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish("homeassistant/cover/blind/config", &c.to_string(), true);
}
#[test]
fn cover_position_tilt_and_capabilities_follow_discovery() {
    let b = Broker::new();
    discover(&b, &config());
    b.publish("blind/state", "opening", true);
    b.publish("blind/position", "150", true);
    b.publish("blind/tilt", "90", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    assert_eq!(h.host().entities[&id].supported_features, 255);
    assert_eq!(h.state(&id).state, "opening");
    assert_eq!(h.attr(&id, "current_position"), 25);
    assert_eq!(h.attr(&id, "current_tilt_position"), 50);
    for (svc, data, topic, payload) in [
        ("open_cover", json!({}), "blind/set", "OPEN"),
        ("close_cover", json!({}), "blind/set", "CLOSE"),
        ("stop_cover", json!({}), "blind/set", "STOP"),
        ("set_cover_position", json!({"position":75}), "blind/position/set", "50"),
        ("open_cover_tilt", json!({}), "blind/tilt/set", "90"),
        ("close_cover_tilt", json!({}), "blind/tilt/set", "0"),
        ("stop_cover_tilt", json!({}), "blind/tilt/set", "halt"),
        ("set_cover_tilt_position", json!({"tilt_position":75}), "blind/tilt/set", "135"),
    ] {
        h.call(&format!("cover.{svc}"), &[&id], data).unwrap();
        assert_eq!(b.last_to(topic).as_deref(), Some(payload));
    }
    assert_eq!(h.attr(&id, "current_position"), 25);
    assert_eq!(h.attr(&id, "current_tilt_position"), 50);
    b.publish("blind/state", "stopped", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "open");
    b.publish("blind/state", "None", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("blind/position", "200", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown", "position does not replace a separate state topic");
    b.publish("blind/state", "stopped", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "closed");
}
#[test]
fn cover_templates_receive_percentages_raw_values_and_config_variables() {
    let b = Broker::new();
    let mut c = config();
    c["set_pos_tpl"] =
        json!("{{ position }}:{{ value }}:{{ position_open | int }}:{{ position_closed | int }}:{{ entity_id }}");
    c["tilt_cmd_tpl"] = json!("{{ tilt_position }}:{{ value }}:{{ tilt_min | int }}:{{ tilt_max | int }}");
    c["tilt_status_tpl"] = json!("{{ value_json.tilt }}");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    h.call("cover.set_cover_position", &[&id], json!({"position":25})).unwrap();
    assert_eq!(b.last_to("blind/position/set"), Some(format!("25:150:0:200:{id}")));
    h.call("cover.set_cover_tilt_position", &[&id], json!({"tilt_position":25})).unwrap();
    assert_eq!(b.last_to("blind/tilt/set").as_deref(), Some("25:45:0:180"));
    h.call("cover.open_cover_tilt", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("blind/tilt/set").as_deref(), Some("90:90:0:180"));
    b.publish("blind/tilt", r#"{"tilt":45}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_tilt_position"), 25);
}
#[test]
fn modern_tilt_angles_choose_open_and_nearest_closed_end() {
    let b = Broker::new();
    let mut c = config();
    c.as_object_mut().unwrap().remove("tilt_clsd_val");
    c.as_object_mut().unwrap().remove("tilt_opnd_val");
    c["tilt_strt_ang"] = json!(-90);
    c["tilt_end_ang"] = json!(90);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    assert_eq!(h.attr(&id, "open_tilt_position"), json!(50.0));
    assert_eq!(h.attr(&id, "closed_tilt_positions"), json!([0.0, 100.0]));
    h.call("cover.open_cover_tilt", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("blind/tilt/set").as_deref(), Some("90"));
    h.call("cover.close_cover_tilt", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("blind/tilt/set").as_deref(), Some("0"));
    b.publish("blind/tilt", "135", false);
    tick(&mut h);
    h.call("cover.close_cover_tilt", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("blind/tilt/set").as_deref(), Some("180"));
}
#[test]
fn malformed_reports_preserve_readings_and_combined_positions_acknowledge_tilt() {
    let b = Broker::new();
    let mut c = config();
    c.as_object_mut().unwrap().remove("stat_t");
    c.as_object_mut().unwrap().remove("tilt_status_t");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "current_position"), Value::Null);
    b.publish("blind/position", r#"{"position":150,"tilt_position":90}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "open");
    assert_eq!(h.attr(&id, "current_position"), 25);
    assert_eq!(h.attr(&id, "current_tilt_position"), 50);
    for bad in [
        "",
        "NaN",
        "Infinity",
        "201",
        "-1",
        "null",
        r#"{"tilt_position":0}"#,
        r#"{"position":200,"tilt_position":999}"#,
    ] {
        b.publish("blind/position", bad, false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "current_position"), 25);
        assert_eq!(h.attr(&id, "current_tilt_position"), 50);
    }
    h.call("cover.set_cover_tilt_position", &[&id], json!({"tilt_position":10})).unwrap();
    assert_eq!(h.attr(&id, "current_tilt_position"), 50, "combined reports turn off automatic tilt optimism");
    b.publish("blind/position", "200", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "closed");
}
#[test]
fn invalid_cover_requests_and_disabled_capabilities_publish_nothing() {
    let b = Broker::new();
    discover(&b, &config());
    b.publish(
        "homeassistant/cover/disabled/config",
        r#"{"uniq_id":"disabled","cmd_t":"disabled","pl_open":null,"pl_cls":null,"pl_stop":null}"#,
        true,
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    let disabled = h.find("cover", "disabled");
    assert_eq!(h.host().entities[&disabled].supported_features, 0);
    let count = b.published().len();
    for data in [
        json!({}),
        json!({"position":-1}),
        json!({"position":101}),
        json!({"position":"50"}),
        json!({"position":50,"surprise":true}),
    ] {
        assert!(h.call("cover.set_cover_position", &[&id], data).is_err());
    }
    assert!(h.call("cover.set_cover_tilt_position", &[&id], json!({"tilt_position":101})).is_err());
    assert!(h.call("cover.open_cover", &[&id, &disabled], json!({})).is_err());
    assert!(h.call("cover.toggle", &[&id], json!({})).is_err());
    for svc in ["open_cover", "close_cover", "stop_cover", "set_cover_tilt_position"] {
        assert!(h.call(&format!("cover.{svc}"), &[&disabled], json!({})).is_err());
    }
    let mut c = config();
    c["tilt_cmd_tpl"] = json!("{{ unsupported() }}");
    discover(&b, &c);
    tick(&mut h);
    assert!(h.attr(&id, "mqtt_template_errors")["tilt_command_template"].is_string());
    assert!(h.call("cover.open_cover_tilt", &[&id], json!({})).is_err());
    assert_eq!(b.published().len(), count);
}
#[test]
fn cover_discovery_edits_and_reconnects_do_not_keep_old_readings_or_routes() {
    let b = Broker::new();
    let mut c = config();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    b.publish("blind/tilt", "90", false);
    tick(&mut h);
    for bad in [
        json!({"pos_open":200}),
        json!({"tilt_max":0}),
        json!({"tilt_min":"0"}),
        json!({"tilt_cmd_t":"bad/#"}),
        json!({"tilt_status_t":"bad/#/tail"}),
        json!({"tilt_opt":"true"}),
        json!({"tilt_clsd_val":999}),
        json!({"tilt_strt_ang":-90}),
        json!({"open_tilt_pos":50}),
        json!({"stat_clsd":"opening"}),
    ] {
        let mut edit = c.clone();
        edit.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        discover(&b, &edit);
        tick(&mut h);
        assert_eq!(h.attr(&id, "current_tilt_position"), 50);
    }
    c["tilt_status_t"] = json!("new/tilt");
    c["pl_stop_tilt"] = Value::Null;
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.host().entities[&id].supported_features, 191);
    assert_eq!(h.attr(&id, "current_tilt_position"), Value::Null);
    b.publish("blind/tilt", "180", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_tilt_position"), Value::Null);
    b.publish("new/tilt", "180", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_tilt_position"), 100);
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_tilt_position"), Value::Null);
    b.publish("homeassistant/cover/blind/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
#[test]
fn cover_optimism_requires_successful_commands_and_does_not_replace_new_reports() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["retain"] = json!(true);
        c["tilt_opt"] = json!(true);
        c["opt"] = json!(true);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("cover", "blind");
        if qos > 0 {
            b.respond(|t, _| if t == "blind/tilt/set" { vec![("blind/tilt".into(), "90".into())] } else { vec![] });
        }
        h.call("cover.set_cover_tilt_position", &[&id], json!({"tilt_position":75})).unwrap();
        assert_eq!(h.attr(&id, "current_tilt_position"), if qos == 0 { 75 } else { 50 });
        assert_eq!(b.0.lock().unwrap().retained["blind/tilt/set"], b"135");
        h.call("cover.set_cover_position", &[&id], json!({"position":0})).unwrap();
        assert_eq!(h.state(&id).state, "closed");
        assert_eq!(h.attr(&id, "current_position"), 0);
        if qos > 0 {
            b.0.lock().unwrap().omit_puback = true;
            b.0.lock().unwrap().omit_pubcomp = true;
            assert!(h.call("cover.set_cover_position", &[&id], json!({"position":90})).is_err());
            assert_ne!(h.attr(&id, "current_position"), 90);
        }
    }
}
#[test]
fn stopped_without_position_uses_previous_movement_and_toggle_is_explicit() {
    let b = Broker::new();
    discover(&b, &json!({"uniq_id":"blind","cmd_t":"blind/set","stat_t":"blind/state"}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "blind");
    for (movement, stopped, command) in [("closing", "closed", "OPEN"), ("opening", "open", "CLOSE")] {
        b.publish("blind/state", movement, false);
        tick(&mut h);
        b.publish("blind/state", "bad", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, movement);
        b.publish("blind/state", "stopped", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, stopped);
        h.call("cover.toggle", &[&id], json!({})).unwrap();
        assert_eq!(b.last_to("blind/set").as_deref(), Some(command));
    }
}
