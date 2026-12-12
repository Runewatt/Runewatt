use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"uniq_id":"fan","cmd_t":"fan/power","stat_t":"fan/state","pl_on":"run","pl_off":"stop",
    "pct_cmd_t":"fan/speed/set","pct_stat_t":"fan/speed","spd_rng_min":3,"spd_rng_max":5,
    "dir_cmd_t":"fan/direction/set","dir_stat_t":"fan/direction","dir_cmd_tpl":"D:{{ value }}","dir_val_tpl":"{{ value_json.direction }}",
    "osc_cmd_t":"fan/oscillation/set","osc_stat_t":"fan/oscillation","osc_cmd_tpl":"O:{{ value }}","osc_val_tpl":"{{ value_json.sweep }}","pl_osc_on":"yes","pl_osc_off":"no",
    "pr_mode_cmd_t":"fan/preset/set","pr_mode_stat_t":"fan/preset","pr_mode_cmd_tpl":"P:{{ value }}","pr_mode_val_tpl":"{{ value_json.preset }}","pr_modes":["quiet","breeze"]})
}
fn discover(b: &Broker, cfg: &Value) {
    b.publish("homeassistant/fan/fan/config", &cfg.to_string(), true);
}
fn reports(b: &Broker) {
    b.publish("fan/state", "run", true);
    b.publish("fan/speed", "4", true);
    b.publish("fan/direction", r#"{"direction":"reverse"}"#, true);
    b.publish("fan/oscillation", r#"{"sweep":"yes"}"#, true);
    b.publish("fan/preset", r#"{"preset":"quiet"}"#, true);
}
#[test]
fn fan_features_reports_templates_and_commands_follow_discovery() {
    let b = Broker::new();
    discover(&b, &config());
    reports(&b);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    assert_eq!(h.host().entities[&id].supported_features, 63);
    assert_eq!(h.attr(&id, "percentage"), 66);
    assert_eq!(h.attr(&id, "speed_count"), 3);
    assert_eq!(h.attr(&id, "direction"), "reverse");
    assert_eq!(h.attr(&id, "oscillating"), true);
    assert_eq!(h.attr(&id, "preset_mode"), "quiet");
    assert_eq!(h.attr(&id, "preset_modes"), json!(["quiet", "breeze"]));
    for (svc, data, topic, payload) in [
        ("set_direction", json!({"direction":"forward"}), "fan/direction/set", "D:forward"),
        ("oscillate", json!({"oscillating":false}), "fan/oscillation/set", "O:no"),
        ("set_preset_mode", json!({"preset_mode":"breeze"}), "fan/preset/set", "P:breeze"),
        ("set_percentage", json!({"percentage":34}), "fan/speed/set", "4"),
    ] {
        h.call(&format!("fan.{svc}"), &[&id], data).unwrap();
        assert_eq!(b.last_to(topic).as_deref(), Some(payload));
    }
    assert_eq!(h.attr(&id, "direction"), "reverse");
    assert_eq!(h.attr(&id, "oscillating"), true);
    assert_eq!(h.attr(&id, "preset_mode"), "quiet");
    assert_eq!(h.attr(&id, "percentage"), 66);
    b.publish("fan/direction", r#"{"direction":"forward"}"#, false);
    b.publish("fan/preset", r#"{"preset":"breeze"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "direction"), "forward");
    assert_eq!(h.attr(&id, "preset_mode"), "breeze");
}
#[test]
fn speed_ranges_round_up_and_power_commands_have_the_right_order() {
    let b = Broker::new();
    let mut cfg = config();
    cfg["pct_cmd_tpl"] = json!("S:{{ value }}");
    discover(&b, &cfg);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    let start = b.published().len();
    h.call("fan.set_percentage", &[&id], json!({"percentage":34})).unwrap();
    assert_eq!(&b.published()[start..], &[("fan/power".into(), "run".into()), ("fan/speed/set".into(), "S:4".into())]);
    b.publish("fan/state", "run", false);
    tick(&mut h);
    for (pct, raw) in [(0.1, "S:3"), (33.0, "S:3"), (34.0, "S:4"), (66.0, "S:4"), (67.0, "S:5"), (100.0, "S:5")] {
        let count = b.published().len();
        h.call("fan.set_percentage", &[&id], json!({"percentage":pct})).unwrap();
        assert_eq!(&b.published()[count..], &[("fan/speed/set".into(), raw.into())]);
    }
    let count = b.published().len();
    h.call("fan.set_percentage", &[&id], json!({"percentage":0})).unwrap();
    assert_eq!(&b.published()[count..], &[("fan/power".into(), "stop".into())]);
    let count = b.published().len();
    h.call("fan.turn_on", &[&id], json!({"preset_mode":"quiet"})).unwrap();
    assert_eq!(
        &b.published()[count..],
        &[("fan/power".into(), "run".into()), ("fan/preset/set".into(), "P:quiet".into())]
    );
}
#[test]
fn missing_and_invalid_reports_do_not_invent_readings_and_reset_payloads_clear_them() {
    let b = Broker::new();
    let mut cfg = config();
    cfg["pl_rst_pct"] = json!("clear-speed");
    cfg["pl_rst_pr_mode"] = json!("clear-preset");
    cfg["pr_modes"] = json!(["None", "quiet"]);
    discover(&b, &cfg);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "direction"), Value::Null);
    assert_eq!(h.attr(&id, "percentage"), Value::Null);
    reports(&b);
    tick(&mut h);
    let before = h.state(&id).attributes.clone();
    for (topic, payload) in [
        ("fan/state", "bad"),
        ("fan/state", ""),
        ("fan/speed", "1"),
        ("fan/speed", "6"),
        ("fan/speed", "4.5"),
        ("fan/speed", "nan"),
        ("fan/direction", r#"{"direction":"sideways"}"#),
        ("fan/oscillation", r#"{"sweep":"maybe"}"#),
        ("fan/preset", r#"{"preset":"invalid"}"#),
    ] {
        b.publish(topic, payload, false);
        tick(&mut h);
        assert_eq!(h.state(&id).attributes, before);
    }
    b.publish("fan/preset", r#"{"preset":"None"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "preset_mode"), "None");
    b.publish("fan/preset", r#"{"preset":"clear-preset"}"#, false);
    b.publish("fan/speed", "clear-speed", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "preset_mode"), Value::Null);
    assert_eq!(h.attr(&id, "percentage"), Value::Null);
    b.publish("fan/state", "None", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
}
#[test]
fn optimistic_fields_follow_their_own_topics_without_turning_on_for_a_preset() {
    let b = Broker::new();
    let mut cfg = config();
    for key in ["stat_t", "pct_stat_t", "dir_stat_t", "osc_stat_t", "pr_mode_stat_t"] {
        cfg.as_object_mut().unwrap().remove(key);
    }
    discover(&b, &cfg);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "assumed_state"), true);
    h.call("fan.set_preset_mode", &[&id], json!({"preset_mode":"quiet"})).unwrap();
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "preset_mode"), "quiet");
    h.call("fan.set_direction", &[&id], json!({"direction":"reverse"})).unwrap();
    assert_eq!(h.attr(&id, "direction"), "reverse");
    h.call("fan.oscillate", &[&id], json!({"oscillating":true})).unwrap();
    assert_eq!(h.attr(&id, "oscillating"), true);
    h.call("fan.set_percentage", &[&id], json!({"percentage":50})).unwrap();
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "percentage"), 50);
    cfg["stat_t"] = json!("fan/state");
    discover(&b, &cfg);
    tick(&mut h);
    b.publish("fan/state", "run", false);
    tick(&mut h);
    h.call("fan.set_direction", &[&id], json!({"direction":"forward"})).unwrap();
    assert_eq!(h.attr(&id, "direction"), "forward");
    h.call("fan.turn_off", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "on");
}
#[test]
fn invalid_requests_targets_and_templates_fail_before_any_command_is_published() {
    let b = Broker::new();
    discover(&b, &config());
    b.publish("homeassistant/fan/plain/config", r#"{"uniq_id":"plain","cmd_t":"plain"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    let count = b.published().len();
    for (svc, data) in [
        ("set_direction", json!({"direction":"sideways"})),
        ("oscillate", json!({"oscillating":"true"})),
        ("set_preset_mode", json!({"preset_mode":"missing"})),
        ("set_percentage", json!({"percentage":101})),
        ("set_percentage", json!({"percentage":-1})),
        ("set_percentage", json!({})),
        ("turn_on", json!({"preset_mode":"missing"})),
        ("turn_on", json!({"percentage":30,"preset_mode":"quiet"})),
        ("turn_off", json!({"percentage":30})),
        ("turn_on", json!({"ignored":true})),
    ] {
        assert!(h.call(&format!("fan.{svc}"), &[&id], data).is_err());
    }
    let plain = h.find("fan", "plain");
    assert!(h.call("fan.turn_on", &[&id, &plain], json!({"preset_mode":"quiet"})).is_err());
    assert_eq!(b.published().len(), count);
    let mut cfg = config();
    cfg["pr_mode_cmd_tpl"] = json!("{{ value | unsupported_filter }}");
    discover(&b, &cfg);
    tick(&mut h);
    assert!(h.attr(&id, "mqtt_template_errors")["preset_mode_command_template"].is_string());
    assert!(h.call("fan.turn_on", &[&id], json!({"preset_mode":"quiet"})).is_err());
    assert_eq!(b.published().len(), count);
}
#[test]
fn invalid_discovery_preserves_working_fans_and_edits_clear_routes_and_capabilities() {
    let b = Broker::new();
    let mut cfg = config();
    discover(&b, &cfg);
    reports(&b);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    for bad in [
        json!({"spd_rng_min":0}),
        json!({"spd_rng_min":5}),
        json!({"spd_rng_max":"100"}),
        json!({"dir_cmd_t":"bad/#"}),
        json!({"pr_modes":["quiet","quiet"]}),
        json!({"pr_modes":["None"]}),
        json!({"pr_modes":[]}),
        json!({"pl_osc_on":"no"}),
        json!({"retain":"true"}),
    ] {
        let mut edit = cfg.clone();
        edit.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        discover(&b, &edit);
        tick(&mut h);
        assert_eq!(h.find("fan", "fan"), id);
        assert_eq!(h.attr(&id, "direction"), "reverse");
    }
    cfg["dir_stat_t"] = json!("new/direction");
    cfg.as_object_mut().unwrap().remove("osc_cmd_t");
    discover(&b, &cfg);
    tick(&mut h);
    assert_eq!(h.host().entities[&id].supported_features, 61);
    assert_eq!(h.attr(&id, "direction"), Value::Null);
    b.publish("fan/direction", r#"{"direction":"reverse"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "direction"), Value::Null);
    b.publish("new/direction", r#"{"direction":"forward"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "direction"), "forward");
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "direction"), Value::Null);
    b.publish("homeassistant/fan/fan/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
#[test]
fn fan_qos_retention_new_reports_and_failed_acknowledgments_are_honest() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut cfg = config();
        cfg["qos"] = json!(qos);
        cfg["retain"] = json!(true);
        cfg["optimistic"] = json!(true);
        discover(&b, &cfg);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("fan", "fan");
        if qos > 0 {
            b.respond(|t, _| {
                if t == "fan/direction/set" {
                    vec![("fan/direction".into(), r#"{"direction":"reverse"}"#.into())]
                } else {
                    vec![]
                }
            });
        }
        h.call("fan.set_direction", &[&id], json!({"direction":"forward"})).unwrap();
        assert_eq!(b.0.lock().unwrap().retained["fan/direction/set"], b"D:forward");
        assert_eq!(h.attr(&id, "direction"), if qos == 0 { "forward" } else { "reverse" });
    }
    let b = Broker::new();
    let mut cfg = config();
    cfg["qos"] = json!(1);
    cfg["optimistic"] = json!(true);
    discover(&b, &cfg);
    b.0.lock().unwrap().omit_puback = true;
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    assert!(h.call("fan.turn_on", &[&id], json!({"percentage":50})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    assert!(b.last_to("fan/speed/set").is_none());
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "fan/power").count(), 1);
}

#[test]
fn relative_speeds_visit_every_band_without_rounding_skips() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER}));
    for speeds in [2, 3, 6, 7, 99, 100, 1000] {
        let cfg = json!({"uniq_id":"fan","cmd_t":"fan/power","pct_cmd_t":"fan/speed/set",
            "pct_cmd_tpl":"S:{{ value }}","spd_rng_min":3,"spd_rng_max":speeds+2});
        discover(&b, &cfg);
        tick(&mut h);
        let id = h.find("fan", "fan");
        let bands = speeds.min(100);
        assert_eq!(h.state(&id).state, "off");
        for band in 1..=bands {
            h.call("fan.increase_speed", &[&id], json!({})).unwrap();
            let pct = band * 100 / bands;
            let raw = 2 + (speeds * pct + 99) / 100;
            assert_eq!(b.last_to("fan/speed/set"), Some(format!("S:{raw}")), "{speeds} speeds, band {band}");
            assert_eq!(h.attr(&id, "percentage"), pct);
            assert_eq!(h.state(&id).state, "on");
        }
        h.call("fan.increase_speed", &[&id], json!({})).unwrap();
        assert_eq!(h.attr(&id, "percentage"), 100);
        for band in (0..bands).rev() {
            h.call("fan.decrease_speed", &[&id], json!({})).unwrap();
            assert_eq!(h.attr(&id, "percentage"), band * 100 / bands);
        }
        assert_eq!(h.state(&id).state, "off");
        h.call("fan.decrease_speed", &[&id], json!({})).unwrap();
        assert_eq!(h.state(&id).state, "off");
    }
}

#[test]
fn relative_speeds_use_reports_custom_steps_and_explicit_off_state() {
    let b = Broker::new();
    discover(&b, &config());
    reports(&b);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    for (service, data, topic, payload) in [
        ("increase_speed", json!({}), "fan/speed/set", "5"),
        ("decrease_speed", json!({}), "fan/speed/set", "3"),
        ("decrease_speed", json!({"percentage_step":10}), "fan/speed/set", "4"),
        ("increase_speed", json!({"percentage_step":100}), "fan/speed/set", "5"),
        ("decrease_speed", json!({"percentage_step":100}), "fan/power", "stop"),
    ] {
        let count = b.published().len();
        h.call(&format!("fan.{service}"), &[&id], data).unwrap();
        assert_eq!(&b.published()[count..], &[(topic.into(), payload.into())]);
        assert_eq!(h.attr(&id, "percentage"), 66, "must wait for a report");
    }
    b.publish("fan/state", "stop", false);
    tick(&mut h);
    let count = b.published().len();
    h.call("fan.increase_speed", &[&id], json!({})).unwrap();
    assert_eq!(&b.published()[count..], &[("fan/power".into(), "run".into()), ("fan/speed/set".into(), "3".into())]);
    assert_eq!(h.attr(&id, "percentage"), 0, "off report overrides stale speed");
    let count = b.published().len();
    h.call("fan.increase_speed", &[&id], json!({"percentage_step":0})).unwrap();
    assert_eq!(b.published().len(), count, "zero step must not turn on the fan");
}

#[test]
fn relative_speed_invalid_unknown_and_unsupported_targets_publish_nothing() {
    let b = Broker::new();
    discover(&b, &config());
    b.publish("homeassistant/fan/plain/config", r#"{"uniq_id":"plain","cmd_t":"plain"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    let count = b.published().len();
    for service in ["fan.increase_speed", "fan.decrease_speed"] {
        assert!(h.call(service, &[&id], json!({})).is_err(), "unknown speed must not be treated as zero");
        for step in [json!(-1), json!(101), json!(0.5), json!("10"), json!(null), json!(true)] {
            assert!(h.call(service, &[&id], json!({"percentage_step":step})).is_err());
        }
        assert!(h.call(service, &[&id], json!({"percentage":20})).is_err());
    }
    assert_eq!(b.published().len(), count);
    reports(&b);
    tick(&mut h);
    let plain = h.find("fan", "plain");
    assert!(h.call("fan.increase_speed", &[&id, &plain], json!({})).is_err());
    assert_eq!(b.published().len(), count);
    b.publish("fan/speed", "None", false);
    tick(&mut h);
    assert!(h.call("fan.increase_speed", &[&id], json!({})).is_err());
    let mut cfg = config();
    cfg["pct_cmd_tpl"] = json!("{{ unsupported() }}");
    discover(&b, &cfg);
    reports(&b);
    tick(&mut h);
    assert!(h.call("fan.increase_speed", &[&id], json!({})).is_err());
    assert_eq!(b.published().len(), count);
}

#[test]
fn relative_speed_qos_preserves_new_reports_and_never_replays_failed_commands() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut cfg = config();
        cfg["qos"] = json!(qos);
        cfg["retain"] = json!(true);
        cfg["optimistic"] = json!(true);
        discover(&b, &cfg);
        reports(&b);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("fan", "fan");
        if qos > 0 {
            b.respond(
                |topic, _| if topic == "fan/speed/set" { vec![("fan/speed".into(), "3".into())] } else { vec![] },
            );
        }
        h.call("fan.increase_speed", &[&id], json!({})).unwrap();
        assert_eq!(b.0.lock().unwrap().retained["fan/speed/set"], b"5");
        assert_eq!(h.attr(&id, "percentage"), if qos == 0 { 100 } else { 33 });
    }
    let b = Broker::new();
    let mut cfg = config();
    cfg["qos"] = json!(1);
    cfg["optimistic"] = json!(true);
    discover(&b, &cfg);
    reports(&b);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "fan");
    b.0.lock().unwrap().omit_puback = true;
    assert!(h.call("fan.increase_speed", &[&id], json!({})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "fan/speed/set").count(), 1);
}
