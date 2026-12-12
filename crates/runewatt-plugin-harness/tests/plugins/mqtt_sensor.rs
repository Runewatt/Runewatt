use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn discover(b: &Broker, name: &str, mut cfg: Value) {
    cfg["uniq_id"] = json!(name);
    b.publish(&format!("homeassistant/sensor/{name}/config"), &cfg.to_string(), true);
}

#[test]
fn force_update_reports_repeat_only_when_requested_and_valid() {
    let b = Broker::new();
    for (name, option) in
        [("forced", json!({"frc_upd":true})), ("ordinary", json!({})), ("disabled", json!({"force_update":false}))]
    {
        let mut cfg = json!({"stat_t":"shared", "unit_of_meas":"W", "avty_t":"online",
            "val_tpl":"{% if 'power' in value_json %}{{ value_json.power }}{% endif %}"});
        cfg.as_object_mut().unwrap().extend(option.as_object().unwrap().clone());
        discover(&b, name, cfg);
    }
    b.publish("online", "online", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let ids = ["forced", "ordinary", "disabled"].map(|n| h.find("sensor", n));
    b.publish("shared", r#"{"power":12}"#, false);
    tick(&mut h);
    let before = ids.each_ref().map(|id| h.host().entities[id].last_updated_ms);
    b.publish("shared", r#"{"power":12}"#, false);
    tick(&mut h);
    assert!(h.host().entities[&ids[0]].last_updated_ms > before[0]);
    for i in 1..3 {
        assert_eq!(h.host().entities[&ids[i]].last_updated_ms, before[i]);
    }
    let reported = h.host().entities[&ids[0]].last_updated_ms;
    for bad in [r#"{"power":"NaN"}"#, r#"{"power":""}"#, r#"{"battery":90}"#, "bad json"] {
        b.publish("shared", bad, false);
        tick(&mut h);
        assert_eq!(h.host().entities[&ids[0]].last_updated_ms, reported);
    }
    b.publish("online", "online", false);
    tick(&mut h);
    tick(&mut h);
    assert_eq!(h.host().entities[&ids[0]].last_updated_ms, reported, "availability and idle ticks are not readings");
    b.publish("shared", r#"{"power":null}"#, false);
    tick(&mut h);
    let reset = h.host().entities[&ids[0]].last_updated_ms;
    b.publish("shared", r#"{"power":null}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&ids[0]).state, "unknown");
    assert!(h.host().entities[&ids[0]].last_updated_ms > reset);
}

#[test]
fn attribute_reports_repeat_without_extending_sensor_expiry() {
    let b = Broker::new();
    discover(&b, "attributes", json!({"stat_t":"reading", "json_attr_t":"attributes", "frc_upd":false, "exp_aft":5}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "attributes");
    b.publish("reading", "12", false);
    b.publish("attributes", r#"{"battery":90}"#, false);
    tick(&mut h);
    let before = h.host().entities[&id].last_updated_ms;
    b.publish("attributes", r#"{"battery":90}"#, false);
    tick(&mut h);
    assert!(h.host().entities[&id].last_updated_ms > before);
    let before = h.host().entities[&id].last_updated_ms;
    b.publish("attributes", "[]", false);
    tick(&mut h);
    assert_eq!(h.host().entities[&id].last_updated_ms, before);
    for _ in 0..8 {
        b.publish("attributes", r#"{"battery":90}"#, false);
        tick(&mut h);
    }
    assert_eq!(h.state(&id).state, "unavailable");
    let expired = h.host().entities[&id].last_updated_ms;
    b.publish("attributes", r#"{"battery":90}"#, false);
    tick(&mut h);
    assert_eq!(h.host().entities[&id].last_updated_ms, expired, "expired sensors do not manufacture samples");
}

#[test]
fn force_update_discovery_edits_and_reconnect_preserve_the_option() {
    let b = Broker::new();
    let mut cfg = json!({"stat_t":"reading", "frc_upd":true});
    discover(&b, "reading", cfg.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "reading");
    b.publish("reading", "12", false);
    tick(&mut h);
    let before = h.host().entities[&id].last_updated_ms;
    discover(&b, "reading", cfg.clone());
    tick(&mut h);
    assert_eq!(h.host().entities[&id].last_updated_ms, before, "identical discovery is not a reading");
    for bad in [json!("true"), json!(1), Value::Null] {
        let mut invalid = cfg.clone();
        invalid["frc_upd"] = bad;
        discover(&b, "reading", invalid);
        tick(&mut h);
        assert_eq!(h.host().entities[&id].last_updated_ms, before);
    }
    b.kick();
    tick(&mut h);
    // Replace the invalid retained announcement before reconnect.
    discover(&b, "reading", cfg.clone());
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    b.publish("reading", "12", false);
    tick(&mut h);
    let before = h.host().entities[&id].last_updated_ms;
    b.publish("reading", "12", false);
    tick(&mut h);
    assert!(h.host().entities[&id].last_updated_ms > before);
    cfg["frc_upd"] = json!(false);
    discover(&b, "reading", cfg);
    tick(&mut h);
    b.publish("reading", "12", false);
    tick(&mut h);
    let before = h.host().entities[&id].last_updated_ms;
    b.publish("reading", "12", false);
    tick(&mut h);
    assert_eq!(h.host().entities[&id].last_updated_ms, before);
}

#[test]
fn numeric_sensor_readings_validate_before_refreshing_expiry_and_none_resets() {
    for extra in [
        json!({"dev_cla":"temperature"}),
        json!({"unit_of_meas":"custom"}),
        json!({"stat_cla":"measurement"}),
        json!({"sug_dsp_prc":2}),
    ] {
        let b = Broker::new();
        let mut cfg = json!({"stat_t":"reading","exp_aft":3});
        cfg.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        discover(&b, "reading", cfg);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("sensor", "reading");
        b.publish("reading", " 12.50 ", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "12.50");
        for bad in ["", "NaN", "inf", "-Infinity", "1e999", "bad", "12 C"] {
            b.publish("reading", bad, false);
            tick(&mut h);
            assert_ne!(h.state(&id).state, bad);
        }
        assert_eq!(h.state(&id).state, "unavailable", "invalid reports must not extend expiry");
        b.publish("reading", "None", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        b.publish("reading", "-1.5e2", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "-1.5e2", "keep the device's finite numeric precision");
    }
}

#[test]
fn explicit_template_null_resets_sensor_but_missing_fields_do_not() {
    let b = Broker::new();
    discover(
        &b,
        "number",
        json!({"stat_t":"shared","unit_of_meas":"W","exp_aft":3,
        "val_tpl":"{% if 'power' in value_json %}{{ value_json.power }}{% endif %}"}),
    );
    b.publish(
        "homeassistant/text/text/config",
        r#"{"uniq_id":"text","cmd_t":"text/set","stat_t":"shared","val_tpl":"{{ value_json.power }}"}"#,
        true,
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "number");
    let text = h.find("text", "text");
    b.publish("shared", r#"{"power":12}"#, false);
    tick(&mut h);
    b.publish("shared", r#"{"power":null}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.state(&text).state, "", "sensor null rendering must not change text semantics");
    for _ in 0..3 {
        b.publish("shared", r#"{"battery":90}"#, false);
        tick(&mut h);
    }
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("shared", r#"{"power":0}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "0");
}

#[test]
fn plain_and_enum_sensor_states_preserve_text_and_enforce_declared_options() {
    let b = Broker::new();
    discover(&b, "plain", json!({"stat_t":"plain","dev_cla":"custom"}));
    discover(&b, "enum", json!({"stat_t":"enum","dev_cla":"enum","ops":[" idle ","running",""]}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let plain = h.find("sensor", "plain");
    let en = h.find("sensor", "enum");
    for value in [" free text ", "", "🙂"] {
        b.publish("plain", value, false);
        tick(&mut h);
        assert_eq!(h.state(&plain).state, value);
    }
    b.publish("plain", &"🙂".repeat(255), false);
    tick(&mut h);
    assert_eq!(h.state(&plain).state.chars().count(), 255);
    b.publish("plain", &"x".repeat(256), false);
    tick(&mut h);
    assert_eq!(h.state(&plain).state, "🙂".repeat(255));
    b.publish("enum", " idle ", false);
    tick(&mut h);
    b.publish("enum", "idle", false);
    tick(&mut h);
    assert_eq!(h.state(&en).state, " idle ");
    assert_eq!(h.attr(&en, "options"), json!([" idle ", "running", ""]));
    for value in ["running", ""] {
        b.publish("enum", value, false);
        tick(&mut h);
        assert_eq!(h.state(&en).state, value);
    }
    for (topic, id) in [("plain", plain), ("enum", en)] {
        b.publish(topic, "None", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
    }
}

#[test]
fn date_timestamp_and_uptime_sensors_validate_and_normalize_temporal_reports() {
    for (kind, input, expected) in [
        ("date", "2026-12-12", "2026-12-12"),
        ("date", "2026-12-12T23:30:00-05:00", "2026-12-12"),
        ("timestamp", "2026-12-12T23:30:00-05:00", "2026-12-13T04:30:00Z"),
        ("uptime", "2026-12-12T23:30:00.123-05:00", "2026-12-13T04:30:00.123Z"),
    ] {
        let b = Broker::new();
        discover(&b, "time", json!({"stat_t":"time","dev_cla":kind}));
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("sensor", "time");
        b.publish("time", input, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, expected);
        for bad in ["not a date", "2026-02-30", "2026-12-12T23:30:00", ""] {
            b.publish("time", bad, false);
            tick(&mut h);
            assert_eq!(h.state(&id).state, expected);
        }
        b.publish("time", "None", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
    }
}

#[test]
fn meter_last_reset_is_independent_of_readings_and_cannot_be_spoofed_by_attributes() {
    let b = Broker::new();
    discover(
        &b,
        "meter",
        json!({"stat_t":"meter","stat_cla":"total","unit_of_meas":"kWh","exp_aft":4,
        "json_attr_t":"meter/attributes","val_tpl":"{% if 'total' in value_json %}{{ value_json.total }}{% endif %}",
        "lrst_val_tpl":"{% if 'reset' in value_json %}{{ value_json.reset }}{% endif %}"}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "meter");
    b.publish("meter", r#"{"total":10,"reset":"2026-12-12T10:00:00-05:00"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "10");
    assert_eq!(h.attr(&id, "last_reset"), "2026-12-12T15:00:00Z");
    b.publish("meter", r#"{"total":11,"reset":"bad"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "11");
    assert_eq!(h.attr(&id, "last_reset"), "2026-12-12T15:00:00Z");
    b.publish(
        "meter/attributes",
        r#"{"last_reset":"spoof","options":["spoof"],"suggested_display_precision":99,"battery":80}"#,
        false,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "last_reset"), "2026-12-12T15:00:00Z");
    assert_eq!(h.attr(&id, "options"), Value::Null);
    assert_eq!(h.attr(&id, "suggested_display_precision"), Value::Null);
    assert_eq!(h.attr(&id, "battery"), 80);
    for _ in 0..4 {
        b.publish("meter", r#"{"reset":"2026-12-12T16:00:00Z"}"#, false);
        tick(&mut h);
    }
    assert_eq!(h.state(&id).state, "unavailable", "reset metadata cannot refresh the measured value");
    b.publish("meter", r#"{"total":0}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "0");
    assert_eq!(h.attr(&id, "last_reset"), "2026-12-12T16:00:00Z");
}

#[test]
fn sensor_discovery_validation_preserves_previous_config_and_lifecycle_clears_reset_metadata() {
    let b = Broker::new();
    let original = json!({"stat_t":"old/state","stat_cla":"total","val_tpl":"{{ value_json.total }}",
        "lrst_val_tpl":"{{ value_json.reset }}"});
    discover(&b, "meter", original.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "meter");
    for cfg in [
        json!({"stat_t":"bad/#/state"}),
        json!({"stat_t":null}),
        json!({"stat_t":"bad/state","dev_cla":"enum","ops":[]}),
        json!({"stat_t":"bad/state","dev_cla":"enum","ops":["a","a"]}),
        json!({"stat_t":"bad/state","ops":["a"]}),
        json!({"stat_t":"bad/state","dev_cla":"enum","ops":["a"],"unit_of_meas":"W"}),
        json!({"stat_t":"bad/state","stat_cla":"measurement","lrst_val_tpl":"{{ value }}"}),
        json!({"stat_t":"bad/state","sug_dsp_prc":-1}),
        json!({"stat_t":"bad/state","stat_cla":"invalid"}),
        json!({"stat_t":"bad/state","unit_of_meas":"x".repeat(129)}),
        json!({"stat_t":"bad/state","dev_cla":"enum","ops":(0..100).map(|n| format!("{n}{}", "x".repeat(50))).collect::<Vec<_>>()}),
    ] {
        discover(&b, "meter", cfg);
        b.publish("old/state", r#"{"total":12,"reset":"2026-12-12T00:00:00Z"}"#, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "12");
        assert_eq!(h.attr(&id, "last_reset"), "2026-12-12T00:00:00Z");
        assert!(!b.subscriptions().contains(&"bad/state".into()));
    }
    discover(&b, "meter", json!({"stat_t":"new/state","unit_of_meas":"W"}));
    tick(&mut h);
    b.publish("old/state", r#"{"total":90,"reset":"2026-12-13T00:00:00Z"}"#, false);
    b.publish("new/state", "3", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "3");
    assert_eq!(h.attr(&id, "last_reset"), Value::Null);
    assert!(!b.subscriptions().contains(&"old/state".into()));
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
}
