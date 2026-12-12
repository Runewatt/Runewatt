use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};

fn discover(b: &Broker, domain: &str, cfg: Value) {
    b.publish(&format!("homeassistant/{domain}/reported/config"), &cfg.to_string(), true);
}

#[test]
fn repeated_partial_json_light_reports_win_only_for_the_fields_they_report() {
    for qos in 1..=2 {
        let b = Broker::new();
        discover(
            &b,
            "light",
            json!({"uniq_id":"reported","schema":"json","cmd_t":"light/set","stat_t":"light/state",
            "supported_color_modes":["rgb"],"brightness":true,"optimistic":true,"qos":qos}),
        );
        b.publish("light/state", r#"{"state":"ON","color":{"r":255,"g":0,"b":0},"brightness":100}"#, true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("light", "reported");
        b.respond(|topic, _| {
            if topic == "light/set" { vec![("light/state".into(), r#"{"brightness":100}"#.into())] } else { vec![] }
        });
        h.call("light.turn_on", &[&id], json!({"brightness":200,"rgb_color":[0,255,0]})).unwrap();
        assert_eq!(h.attr(&id, "brightness"), 100, "unchanged brightness report is still authoritative");
        assert_eq!(h.attr(&id, "rgb_color"), json!([0, 255, 0]), "an unrelated field may still update optimistically");
    }
}

#[test]
fn repeated_fan_reports_override_only_their_own_optimistic_fields() {
    let b = Broker::new();
    discover(
        &b,
        "fan",
        json!({"uniq_id":"reported","cmd_t":"fan/power/set","stat_t":"fan/power",
        "pct_cmd_t":"fan/speed/set","pct_stat_t":"fan/speed","spd_rng_max":3,
        "osc_cmd_t":"fan/osc/set","osc_stat_t":"fan/osc","optimistic":true,"qos":1}),
    );
    b.publish("fan/power", "ON", true);
    b.publish("fan/speed", "1", true);
    b.publish("fan/osc", "oscillate_off", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("fan", "reported");
    b.respond(|topic, _| if topic.ends_with("/set") { vec![("fan/speed".into(), "1".into())] } else { vec![] });
    h.call("fan.set_percentage", &[&id], json!({"percentage":66})).unwrap();
    assert_eq!(h.attr(&id, "percentage"), 33);
    h.call("fan.oscillate", &[&id], json!({"oscillating":true})).unwrap();
    assert_eq!(h.attr(&id, "oscillating"), true);
}

#[test]
fn repeated_combined_cover_reports_override_position_tilt_and_derived_state() {
    let b = Broker::new();
    discover(
        &b,
        "cover",
        json!({"uniq_id":"reported","cmd_t":"cover/power/set","pos_t":"cover/state",
        "set_pos_t":"cover/pos/set","tilt_cmd_t":"cover/tilt/set","optimistic":true,"tilt_opt":true,"qos":2}),
    );
    b.publish("cover/state", r#"{"position":0,"tilt_position":50}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("cover", "reported");
    b.respond(|topic, _| {
        if topic.ends_with("/set") {
            vec![("cover/state".into(), r#"{"position":0,"tilt_position":50}"#.into())]
        } else {
            vec![]
        }
    });
    h.call("cover.set_cover_position", &[&id], json!({"position":75})).unwrap();
    assert_eq!(h.attr(&id, "current_position"), 0);
    assert_eq!(h.state(&id).state, "closed");
    h.call("cover.set_cover_tilt_position", &[&id], json!({"tilt_position":75})).unwrap();
    assert_eq!(h.attr(&id, "current_tilt_position"), 50);
}

#[test]
fn repeated_climate_reports_override_setpoints_but_not_unrelated_humidity() {
    let b = Broker::new();
    discover(
        &b,
        "climate",
        json!({"uniq_id":"reported","mode_cmd_t":"hvac/mode/set","mode_stat_t":"hvac/mode",
        "temp_cmd_t":"hvac/temp/set","temp_stat_t":"hvac/temp","hum_cmd_t":"hvac/humidity/set",
        "modes":["off","heat","cool"],"optimistic":true,"qos":1}),
    );
    b.publish("hvac/mode", "heat", true);
    b.publish("hvac/temp", "20", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "reported");
    b.respond(|topic, _| {
        if topic.ends_with("/set") {
            vec![("hvac/temp".into(), "20".into()), ("hvac/mode".into(), "heat".into())]
        } else {
            vec![]
        }
    });
    h.call("climate.set_temperature", &[&id], json!({"temperature":22,"hvac_mode":"cool"})).unwrap();
    assert_eq!(h.attr(&id, "temperature"), 20.0);
    assert_eq!(h.state(&id).state, "heat");
    h.call("climate.set_humidity", &[&id], json!({"humidity":55})).unwrap();
    assert_eq!(h.attr(&id, "humidity"), 55.0);
}

#[test]
fn repeated_number_select_and_text_reports_override_optimistic_commands() {
    for (domain, service, before, after, data, extra) in [
        ("number", "set_value", "1", "2", json!({"value":2}), json!({})),
        (
            "select",
            "select_option",
            "first",
            "second",
            json!({"option":"second"}),
            json!({"options":["first","second"]}),
        ),
        ("text", "set_value", "first", "second", json!({"value":"second"}), json!({})),
    ] {
        let b = Broker::new();
        let mut cfg =
            json!({"uniq_id":"reported","cmd_t":"value/set","stat_t":"value/state","optimistic":true,"qos":1});
        cfg.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        discover(&b, domain, cfg);
        b.publish("value/state", before, true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, "reported");
        b.respond(
            move |topic, _| if topic == "value/set" { vec![("value/state".into(), before.into())] } else { vec![] },
        );
        h.call(&format!("{domain}.{service}"), &[&id], data).unwrap();
        assert_eq!(b.last_to("value/set").as_deref(), Some(after));
        assert_eq!(h.state(&id).state, before, "{domain} report must win");
    }
}

#[test]
fn basic_light_reports_that_change_then_return_still_override_the_command() {
    let b = Broker::new();
    discover(
        &b,
        "light",
        json!({"uniq_id":"reported","cmd_t":"lamp/set","stat_t":"lamp/state",
        "bri_cmd_t":"lamp/brightness/set","bri_stat_t":"lamp/brightness","optimistic":true,"qos":1}),
    );
    b.publish("lamp/state", "ON", true);
    b.publish("lamp/brightness", "100", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "reported");
    b.respond(|topic, _| {
        if topic == "lamp/brightness/set" {
            vec![("lamp/brightness".into(), "120".into()), ("lamp/brightness".into(), "100".into())]
        } else {
            vec![]
        }
    });
    h.call("light.turn_on", &[&id], json!({"brightness":200})).unwrap();
    assert_eq!(h.attr(&id, "brightness"), 100);
}

#[test]
fn invalid_and_attribute_only_reports_do_not_cancel_optimistic_light_fields() {
    let b = Broker::new();
    discover(
        &b,
        "light",
        json!({"uniq_id":"reported","schema":"json","cmd_t":"lamp/set","stat_t":"lamp/state",
        "json_attr_t":"lamp/details","supported_color_modes":["rgb"],"brightness":true,"optimistic":true,"qos":2}),
    );
    b.publish("lamp/state", r#"{"state":"ON","color":{"r":255,"g":0,"b":0},"brightness":100}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "reported");
    b.respond(|topic, _| {
        if topic == "lamp/set" {
            vec![
                ("lamp/state".into(), r#"{"brightness":"bad","state":"OFF"}"#.into()),
                ("lamp/state".into(), r#"{"unrelated":1}"#.into()),
                ("lamp/details".into(), r#"{"battery":80}"#.into()),
            ]
        } else {
            vec![]
        }
    });
    h.call("light.turn_on", &[&id], json!({"brightness":200})).unwrap();
    assert_eq!(h.attr(&id, "brightness"), 200);
    assert_eq!(h.attr(&id, "battery"), 80);
    assert_eq!(h.state(&id).state, "on", "a malformed partial report must apply none of its fields");
}

#[test]
fn climate_off_report_preserves_the_last_actual_mode_for_a_later_turn_on() {
    let b = Broker::new();
    discover(
        &b,
        "climate",
        json!({"uniq_id":"reported","mode_cmd_t":"hvac/set","mode_stat_t":"hvac/state",
        "modes":["off","heat","cool"],"optimistic":true,"qos":1}),
    );
    b.publish("hvac/state", "heat", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "reported");
    b.respond(|topic, _| if topic == "hvac/set" { vec![("hvac/state".into(), "off".into())] } else { vec![] });
    h.call("climate.set_hvac_mode", &[&id], json!({"hvac_mode":"cool"})).unwrap();
    assert_eq!(h.state(&id).state, "off");
    h.call("climate.turn_on", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("hvac/set").as_deref(), Some("heat"));
}

#[test]
fn discovery_changed_then_restored_cannot_resume_an_old_command_plan() {
    for remove in [false, true] {
        let b = Broker::new();
        let cfg = json!({"uniq_id":"reported","cmd_t":"lamp/power/set","stat_t":"lamp/state","on_cmd_type":"first",
            "bri_cmd_t":"lamp/brightness/set","optimistic":true,"qos":1});
        discover(&b, "light", cfg.clone());
        b.publish("lamp/state", "ON", true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("light", "reported");
        let original = cfg.to_string();
        let mut changed = cfg;
        changed["bri_cmd_t"] = json!("changed/set");
        let changed = if remove { String::new() } else { changed.to_string() };
        b.respond(move |topic, _| {
            if topic == "lamp/power/set" {
                vec![
                    ("homeassistant/light/reported/config".into(), changed.clone()),
                    ("homeassistant/light/reported/config".into(), original.clone()),
                    ("lamp/state".into(), "ON".into()),
                ]
            } else {
                vec![]
            }
        });
        assert!(h.call("light.turn_on", &[&id], json!({"brightness":200})).is_err());
        assert!(
            b.last_to("lamp/brightness/set").is_none(),
            "the old plan must stop even when config returns to identical JSON"
        );
        tick(&mut h);
        let id = h.find("light", "reported");
        assert_eq!(h.attr(&id, "brightness"), Value::Null);
    }
}

#[test]
fn value_control_does_not_apply_old_optimism_to_a_recreated_entity() {
    let b = Broker::new();
    let cfg = json!({"uniq_id":"reported","cmd_t":"value/set","optimistic":true,"qos":1});
    discover(&b, "text", cfg.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("text", "reported");
    b.respond(move |topic, _| {
        if topic == "value/set" {
            vec![
                ("homeassistant/text/reported/config".into(), String::new()),
                ("homeassistant/text/reported/config".into(), cfg.to_string()),
            ]
        } else {
            vec![]
        }
    });
    h.call("text.set_value", &[&id], json!({"value":"outdated"})).unwrap();
    let id = h.find("text", "reported");
    assert_eq!(h.state(&id).state, "unknown");
}
