use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"uniq_id":"hvac","mode_cmd_t":"hvac/mode/set","mode_stat_t":"hvac/mode",
    "modes":["off","heat","cool","heat_cool"],"temp_unit":"F","min_temp":50,"max_temp":90,"temp_step":0.5,
    "temp_cmd_t":"hvac/temp/set","temp_stat_t":"hvac/temp","curr_temp_t":"hvac/current",
    "temp_lo_cmd_t":"hvac/low/set","temp_lo_stat_t":"hvac/low","temp_hi_cmd_t":"hvac/high/set","temp_hi_stat_t":"hvac/high",
    "fan_mode_cmd_t":"hvac/fan/set","fan_mode_stat_t":"hvac/fan","fan_modes":["auto","quiet","high"],
    "pr_mode_cmd_t":"hvac/preset/set","pr_mode_stat_t":"hvac/preset","pr_modes":["eco","comfort"],
    "swing_mode_cmd_t":"hvac/swing/set","swing_mode_stat_t":"hvac/swing","swing_modes":["off","vertical"],
    "swing_h_mode_cmd_t":"hvac/horizontal/set","swing_h_mode_stat_t":"hvac/horizontal","swing_h_modes":["off","wide"],
    "hum_cmd_t":"hvac/humidity/set","hum_stat_t":"hvac/humidity","curr_hum_t":"hvac/current_humidity","min_hum":35,"max_hum":65,"act_t":"hvac/action"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish("homeassistant/climate/hvac/config", &c.to_string(), true);
}
fn reports(b: &Broker) {
    for (role, value) in [
        ("mode", "heat_cool"),
        ("current", "74.2"),
        ("temp", "72"),
        ("low", "65"),
        ("high", "78"),
        ("fan", "quiet"),
        ("preset", "eco"),
        ("swing", "vertical"),
        ("horizontal", "wide"),
        ("humidity", "45"),
        ("current_humidity", "48.5"),
        ("action", "idle"),
    ] {
        b.publish(&format!("hvac/{role}"), value, false);
    }
}
#[test]
fn climate_capabilities_reports_and_all_commands_round_trip() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    reports(&b);
    tick(&mut h);
    assert_eq!(h.host().entities[&id].supported_features, 959);
    assert_eq!(h.state(&id).state, "heat_cool");
    assert_eq!(h.attr(&id, "temperature_unit"), "°F");
    for (key, value) in [
        ("current_temperature", json!(74.2)),
        ("target_temp_low", json!(65.0)),
        ("target_temp_high", json!(78.0)),
        ("temperature", Value::Null),
        ("fan_mode", json!("quiet")),
        ("preset_mode", json!("eco")),
        ("swing_mode", json!("vertical")),
        ("swing_horizontal_mode", json!("wide")),
        ("humidity", json!(45.0)),
        ("current_humidity", json!(48.5)),
        ("hvac_action", json!("idle")),
    ] {
        assert_eq!(h.attr(&id, key), value, "{key}");
    }
    assert_eq!(h.attr(&id, "preset_modes"), json!(["none", "eco", "comfort"]));
    for (svc, data, topic, payload) in [
        ("set_hvac_mode", json!({"hvac_mode":"cool"}), "mode", "cool"),
        ("set_temperature", json!({"temperature":73.5}), "temp", "73.5"),
        ("set_temperature", json!({"target_temp_low":66,"target_temp_high":77}), "high", "77"),
        ("set_fan_mode", json!({"fan_mode":"high"}), "fan", "high"),
        ("set_preset_mode", json!({"preset_mode":"none"}), "preset", "none"),
        ("set_swing_mode", json!({"swing_mode":"off"}), "swing", "off"),
        ("set_swing_horizontal_mode", json!({"swing_horizontal_mode":"off"}), "horizontal", "off"),
        ("set_humidity", json!({"humidity":55}), "humidity", "55"),
        ("turn_off", json!({}), "mode", "off"),
        ("turn_on", json!({}), "mode", "heat_cool"),
    ] {
        h.call(&format!("climate.{svc}"), &[&id], data).unwrap();
        assert_eq!(b.last_to(&format!("hvac/{topic}/set")).as_deref(), Some(payload));
    }
    assert_eq!(h.attr(&id, "fan_mode"), "quiet");
    assert_eq!(h.attr(&id, "humidity"), json!(45.0));
    assert_eq!(h.state(&id).state, "heat_cool");
}
#[test]
fn climate_report_templates_fallback_and_commands_use_discovery_abbreviations() {
    let b = Broker::new();
    let mut c = config();
    c["val_tpl"] = json!("{{ value_json.value }}");
    c["fan_mode_stat_tpl"] = json!("{{ value_json.fan }}");
    c["fan_mode_cmd_tpl"] = json!("F:{{ value }}");
    c["temp_lo_cmd_tpl"] = json!("L:{{ value }}");
    c["temp_hi_cmd_tpl"] = json!("H:{{ value }}");
    c["hum_cmd_tpl"] = json!("U:{{ value }}");
    c["swing_h_mode_cmd_tpl"] = json!("S:{{ value }}");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    b.publish("hvac/fan", r#"{"fan":"quiet"}"#, false);
    b.publish("hvac/current", r#"{"value":71.5}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "fan_mode"), "quiet");
    assert_eq!(h.attr(&id, "current_temperature"), json!(71.5));
    for (svc, data, topic, value) in [
        ("set_fan_mode", json!({"fan_mode":"high"}), "fan", "F:high"),
        ("set_temperature", json!({"target_temp_low":65,"target_temp_high":75}), "high", "H:75"),
        ("set_humidity", json!({"humidity":50}), "humidity", "U:50"),
        ("set_swing_horizontal_mode", json!({"swing_horizontal_mode":"wide"}), "horizontal", "S:wide"),
    ] {
        h.call(&format!("climate.{svc}"), &[&id], data).unwrap();
        assert_eq!(b.last_to(&format!("hvac/{topic}/set")).as_deref(), Some(value));
    }
    assert_eq!(b.last_to("hvac/low/set").as_deref(), Some("L:65"));
}
#[test]
fn climate_invalid_reports_preserve_values_and_none_resets_fields() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "current_temperature"), Value::Null);
    reports(&b);
    tick(&mut h);
    for (role, bad) in [
        ("mode", "bogus"),
        ("fan", "turbo"),
        ("preset", "None-ish"),
        ("swing", "sideways"),
        ("horizontal", "on"),
        ("current", "NaN"),
        ("current", "-500"),
        ("humidity", "101"),
        ("current_humidity", "-1"),
        ("action", "heat"),
        ("low", ""),
    ] {
        b.publish(&format!("hvac/{role}"), bad, false);
    }
    tick(&mut h);
    assert_eq!(h.state(&id).state, "heat_cool");
    assert_eq!(h.attr(&id, "current_temperature"), json!(74.2));
    assert_eq!(h.attr(&id, "fan_mode"), "quiet");
    assert_eq!(h.attr(&id, "humidity"), json!(45.0));
    for role in [
        "mode",
        "current",
        "low",
        "high",
        "temp",
        "fan",
        "preset",
        "swing",
        "horizontal",
        "humidity",
        "current_humidity",
        "action",
    ] {
        b.publish(&format!("hvac/{role}"), "None", false);
    }
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    for key in [
        "current_temperature",
        "target_temp_low",
        "target_temp_high",
        "temperature",
        "fan_mode",
        "swing_mode",
        "swing_horizontal_mode",
        "humidity",
        "current_humidity",
        "hvac_action",
    ] {
        assert_eq!(h.attr(&id, key), Value::Null, "{key}");
    }
    assert_eq!(h.attr(&id, "preset_mode"), "none");
}
#[test]
fn climate_preflight_rejects_ranges_modes_extra_fields_and_bad_templates_before_any_publish() {
    let b = Broker::new();
    discover(&b, &config());
    b.publish("homeassistant/climate/plain/config", r#"{"uniq_id":"plain","mode_cmd_t":"plain/mode"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    let plain = h.find("climate", "plain");
    reports(&b);
    tick(&mut h);
    let count = b.published().len();
    for (svc, data) in [
        ("set_temperature", json!({"temperature":91,"hvac_mode":"heat"})),
        ("set_temperature", json!({"temperature":49})),
        ("set_temperature", json!({"temperature":"72"})),
        ("set_temperature", json!({"target_temp_low":79})),
        ("set_temperature", json!({"target_temp_high":60})),
        ("set_temperature", json!({"target_temp_low":75,"target_temp_high":65})),
        ("set_temperature", json!({"temperature":70,"target_temp_low":65})),
        ("set_temperature", json!({"hvac_mode":"heat"})),
        ("set_hvac_mode", json!({"hvac_mode":"dry"})),
        ("set_fan_mode", json!({"fan_mode":"turbo"})),
        ("set_preset_mode", json!({"preset_mode":"missing"})),
        ("set_humidity", json!({"humidity":66})),
        ("turn_on", json!({"surprise":true})),
    ] {
        assert!(h.call(&format!("climate.{svc}"), &[&id], data).is_err(), "{svc}");
    }
    assert!(h.call("climate.set_temperature", &[&id, &plain], json!({"temperature":70})).is_err());
    assert_eq!(b.published().len(), count);
    let mut c = config();
    c["temp_cmd_tpl"] = json!("{{ unsupported() }}");
    discover(&b, &c);
    tick(&mut h);
    assert!(h.attr(&id, "mqtt_template_errors")["temperature_command_template"].is_string());
    assert!(h.call("climate.set_temperature", &[&id], json!({"temperature":70,"hvac_mode":"heat"})).is_err());
    assert_eq!(b.published().len(), count);
}
#[test]
fn climate_optimism_is_per_field_and_keeps_inactive_setpoints_for_mode_changes() {
    let b = Broker::new();
    let mut c = config();
    for key in ["mode_stat_t", "temp_stat_t", "temp_lo_stat_t", "temp_hi_stat_t", "pr_mode_stat_t", "hum_stat_t"] {
        c.as_object_mut().unwrap().remove(key);
    }
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "temperature"), json!(69.8));
    h.call("climate.set_temperature", &[&id], json!({"temperature":72,"hvac_mode":"heat"})).unwrap();
    assert_eq!(h.state(&id).state, "heat");
    assert_eq!(h.attr(&id, "temperature"), json!(72.0));
    h.call(
        "climate.set_temperature",
        &[&id],
        json!({"target_temp_low":65,"target_temp_high":78,"hvac_mode":"heat_cool"}),
    )
    .unwrap();
    assert_eq!(h.attr(&id, "temperature"), Value::Null);
    assert_eq!(h.attr(&id, "target_temp_low"), json!(65.0));
    h.call("climate.set_hvac_mode", &[&id], json!({"hvac_mode":"heat"})).unwrap();
    assert_eq!(h.attr(&id, "temperature"), json!(72.0));
    assert_eq!(h.attr(&id, "target_temp_low"), Value::Null);
    h.call("climate.set_hvac_mode", &[&id], json!({"hvac_mode":"heat_cool"})).unwrap();
    assert_eq!(h.attr(&id, "target_temp_high"), json!(78.0));
    h.call("climate.set_preset_mode", &[&id], json!({"preset_mode":"eco"})).unwrap();
    assert_eq!(h.attr(&id, "preset_mode"), "eco");
    h.call("climate.set_humidity", &[&id], json!({"humidity":50})).unwrap();
    assert_eq!(h.attr(&id, "humidity"), json!(50.0));
    h.call("climate.set_fan_mode", &[&id], json!({"fan_mode":"high"})).unwrap();
    assert_eq!(h.attr(&id, "fan_mode"), Value::Null);
    h.call("climate.turn_off", &[&id], json!({})).unwrap();
    h.call("climate.turn_on", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "heat_cool");
}
#[test]
fn climate_power_topics_send_custom_payloads_without_inventing_mode_reports() {
    let b = Broker::new();
    let mut c = config();
    c["pow_cmd_t"] = json!("hvac/power");
    c["pow_cmd_tpl"] = json!("P:{{ value }}");
    c["pl_on"] = json!("yes");
    c["pl_off"] = json!("no");
    c["opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    reports(&b);
    tick(&mut h);
    for (svc, payload) in [("turn_off", "P:no"), ("turn_on", "P:yes"), ("toggle", "P:no")] {
        h.call(&format!("climate.{svc}"), &[&id], json!({})).unwrap();
        assert_eq!(b.last_to("hvac/power").as_deref(), Some(payload));
        assert_eq!(h.state(&id).state, "heat_cool");
    }
}
#[test]
fn invalid_climate_discovery_keeps_working_config_and_edits_clear_routes() {
    let b = Broker::new();
    let mut c = config();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    reports(&b);
    tick(&mut h);
    for bad in [
        json!({"temp_unit":"K"}),
        json!({"min_temp":91}),
        json!({"max_temp":"90"}),
        json!({"temp_step":0}),
        json!({"initial":99}),
        json!({"precision":2}),
        json!({"min_hum":66}),
        json!({"fan_modes":["auto","auto"]}),
        json!({"fan_modes":(0..64).map(|i|format!("{i}{}","x".repeat(80))).collect::<Vec<_>>()}),
        json!({"modes":["bogus"]}),
        json!({"pr_modes":["none"]}),
        json!({"pr_modes":[]}),
        json!({"swing_h_mode_cmd_t":"bad/#"}),
        json!({"curr_hum_t":"bad/#/tail"}),
        json!({"retain":"true"}),
    ] {
        let mut edit = c.clone();
        edit.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        discover(&b, &edit);
        tick(&mut h);
        assert_eq!(h.attr(&id, "fan_mode"), "quiet");
    }
    c["fan_mode_stat_t"] = json!("new/fan");
    c.as_object_mut().unwrap().remove("swing_h_mode_cmd_t");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.host().entities[&id].supported_features, 447);
    assert_eq!(h.attr(&id, "fan_mode"), Value::Null);
    b.publish("hvac/fan", "high", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "fan_mode"), Value::Null);
    b.publish("new/fan", "quiet", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "fan_mode"), "quiet");
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "fan_mode"), Value::Null);
    b.publish("homeassistant/climate/hvac/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
#[test]
fn climate_qos_retention_and_ack_failures_do_not_lie_or_repeat_commands() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["retain"] = json!(true);
        c["opt"] = json!(true);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("climate", "hvac");
        if qos > 0 {
            b.respond(|t, _| if t == "hvac/fan/set" { vec![("hvac/fan".into(), "quiet".into())] } else { vec![] });
        }
        h.call("climate.set_fan_mode", &[&id], json!({"fan_mode":"high"})).unwrap();
        assert_eq!(h.attr(&id, "fan_mode"), if qos == 0 { "high" } else { "quiet" });
        assert_eq!(b.0.lock().unwrap().retained["hvac/fan/set"], b"high");
        if qos > 0 {
            b.0.lock().unwrap().omit_puback = true;
            b.0.lock().unwrap().omit_pubcomp = true;
            assert!(h.call("climate.set_temperature", &[&id], json!({"temperature":72,"hvac_mode":"heat"})).is_err());
            assert!(b.last_to("hvac/temp/set").is_none());
            assert_eq!(h.state(&id).state, "unavailable");
            h.advance(Duration::from_secs(17)).unwrap();
            tick(&mut h);
            assert_eq!(b.published().iter().filter(|(t, _)| t == "hvac/mode/set").count(), 1);
        }
    }
}
#[test]
fn climate_read_only_fields_do_not_advertise_writable_controls() {
    let b = Broker::new();
    discover(
        &b,
        &json!({"uniq_id":"hvac","curr_temp_t":"hvac/current","fan_mode_stat_t":"hvac/fan","mode_stat_t":"hvac/mode"}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    assert_eq!(h.host().entities[&id].supported_features, 0);
    assert_eq!(h.attr(&id, "hvac_modes"), json!([]));
    assert_eq!(h.attr(&id, "fan_modes"), json!([]));
    b.publish("hvac/current", "20", false);
    b.publish("hvac/fan", "low", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "current_temperature"), json!(20.0));
    assert_eq!(h.attr(&id, "temperature_unit"), "°C");
    assert_eq!(h.attr(&id, "fan_mode"), "low");
    for svc in ["turn_on", "turn_off", "toggle"] {
        assert!(h.call(&format!("climate.{svc}"), &[&id], json!({})).is_err());
    }
}

#[test]
fn climate_partial_ranges_advertise_only_the_writable_endpoint() {
    let b = Broker::new();
    discover(&b, &json!({"uniq_id":"hvac","temp_lo_cmd_t":"hvac/low/set","initial":18}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("climate", "hvac");
    assert_eq!(h.host().entities[&id].supported_features, 2);
    assert_eq!(h.attr(&id, "target_temp_low_supported"), true);
    assert_eq!(h.attr(&id, "target_temp_high_supported"), false);
    assert_eq!(h.attr(&id, "target_temp_low"), json!(18.0));
    assert_eq!(h.attr(&id, "target_temp_high"), Value::Null);
    h.call("climate.set_temperature", &[&id], json!({"target_temp_low":20})).unwrap();
    assert_eq!(b.last_to("hvac/low/set").as_deref(), Some("20"));
    let count = b.published().len();
    assert!(h.call("climate.set_temperature", &[&id], json!({"target_temp_low":21,"target_temp_high":25})).is_err());
    assert_eq!(b.published().len(), count);
}

#[test]
fn climate_missing_units_use_the_home_default_and_explicit_units_win() {
    for explicit in [false, true] {
        let b = Broker::new();
        let mut c = json!({"uniq_id":"hvac","curr_temp_t":"hvac/current","temp_cmd_t":"hvac/temp/set"});
        if explicit {
            c["temp_unit"] = json!("C");
        }
        discover(&b, &c);
        let mut h = Harness::new("mqtt")
            .locale(LocaleInfo { us_customary: true, ..Default::default() })
            .config(json!({"broker":BROKER}))
            .net(FakeNet::new().tcp(BROKER, 1883, b.session()))
            .build()
            .unwrap();
        h.init().unwrap();
        h.advance(Duration::from_secs(1)).unwrap();
        let id = h.find("climate", "hvac");
        assert_eq!(h.attr(&id, "temperature_unit"), if explicit { "°C" } else { "°F" });
        assert_eq!(h.attr(&id, "min_temp"), json!(if explicit { 7.0 } else { 44.6 }));
        assert_eq!(h.attr(&id, "temperature"), json!(if explicit { 21.0 } else { 69.8 }));
        // Changing display units does not reinterpret existing native readings.
        h.host_mut().locale.us_customary = false;
        b.publish("hvac/current", "68", false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "temperature_unit"), if explicit { "°C" } else { "°F" });
        assert_eq!(h.attr(&id, "current_temperature"), json!(68.0));
    }
}
