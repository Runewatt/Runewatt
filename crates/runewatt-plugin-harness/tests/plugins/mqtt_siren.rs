use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"uniq_id":"chime","cmd_t":"chime/set","av_tones":[0,1,"doorbell"]})
}
fn discover(b: &Broker, c: &Value) {
    b.publish("homeassistant/siren/chime/config", &c.to_string(), true);
}
fn sent(b: &Broker) -> Value {
    serde_json::from_str(&b.last_to("chime/set").unwrap()).unwrap()
}

#[test]
fn siren_tones_normalize_whole_json_numbers_without_coercing_named_strings() {
    let b = Broker::new();
    let mut c = config();
    c["av_tones"] = json!([1.0, "1"]);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    assert_eq!(h.attr(&id, "available_tones"), json!([1, "1"]));
    for (requested, expected) in [(json!(1.0), json!(1)), (json!(1), json!(1)), (json!("1"), json!("1"))] {
        h.call("siren.turn_on", &[&id], json!({"tone":requested})).unwrap();
        assert_eq!(sent(&b)["tone"], expected);
    }
    c["av_tones"] = json!([1, 1.0]);
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.attr(&id, "available_tones"), json!([1, "1"]), "numeric duplicates invalidate discovery");
}

#[test]
fn siren_reports_preserve_partial_values_reset_state_and_protect_metadata() {
    let b = Broker::new();
    let mut c = config();
    c["stat_t"] = json!("chime/state");
    c["json_attr_t"] = json!("chime/attrs");
    c["stat_on"] = json!("active");
    c["stat_off"] = json!("quiet");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.state(&id).supported_features, 31);
    for (payload, state) in [
        (r#"{"state":"active","tone":0,"volume_level":0,"duration":0}"#, "on"),
        (r#"{"duration":10}"#, "on"),
        ("quiet", "off"),
    ] {
        b.publish("chime/state", payload, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
    }
    assert_eq!(h.attr(&id, "tone"), 0);
    assert_eq!(h.attr(&id, "volume_level"), 0.0);
    assert_eq!(h.attr(&id, "duration"), 10);
    for bad in [
        "",
        "{}",
        "quiet ",
        "[1]",
        "broken",
        r#"{"tone":"bad","duration":20}"#,
        r#"{"volume_level":1.1}"#,
        r#"{"duration":-1}"#,
        r#"{"duration":0.5}"#,
        r#"{"duration":null}"#,
    ] {
        b.publish("chime/state", bad, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "off");
        assert_eq!(h.attr(&id, "duration"), 10);
        assert_eq!(h.attr(&id, "volume_level"), 0.0);
    }
    // State and the parameter block are independent: valid state still updates.
    b.publish("chime/state", r#"{"state":"active","duration":"bad"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "duration"), 10);
    b.publish("chime/state", r#"{"state":"invalid","tone":"doorbell"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "tone"), "doorbell");
    b.publish("chime/attrs",r#"{"tone":"fake","duration":999,"volume_level":1,"available_tones":["fake"],"assumed_state":true,"battery":90}"#,false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "tone"), "doorbell");
    assert_eq!(h.attr(&id, "available_tones"), json!([0, 1, "doorbell"]));
    assert_eq!(h.attr(&id, "battery"), 90);
    b.publish("chime/state", "None", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "duration"), 10);
    assert!(h.call("siren.toggle", &[&id], json!({})).is_err());
}

#[test]
fn siren_json_commands_preserve_tone_types_and_estimate_only_after_delivery() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["ret"] = json!(true);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("siren", "chime");
        assert_eq!(h.state(&id).state, "off");
        h.call("siren.turn_on", &[&id], json!({"tone":"1","volume_level":0,"duration":0})).unwrap();
        assert_eq!(sent(&b), json!({"state":"ON","tone":1,"volume_level":0.0,"duration":0}));
        assert_eq!(h.attr(&id, "tone"), 1);
        assert_eq!(h.attr(&id, "volume_level"), 0.0);
        assert_eq!(h.state(&id).state, "on");
        h.call("siren.toggle", &[&id], json!({})).unwrap();
        assert_eq!(sent(&b), json!({"state":"OFF"}));
        assert_eq!(h.state(&id).state, "off");
        h.call("siren.turn_on", &[&id], json!({"tone":"doorbell","duration":2})).unwrap();
        assert_eq!(sent(&b), json!({"state":"ON","tone":"doorbell","duration":2}));
        h.advance(Duration::from_secs(3)).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "on", "duration is sent to the device, not a local auto-off timer");
        h.call("siren.turn_off", &[&id], json!({})).unwrap();
        assert_eq!(b.0.lock().unwrap().retained["chime/set"], br#"{"state":"OFF"}"#);
        assert_eq!(h.attr(&id, "duration"), 2);
    }
}

#[test]
fn siren_templates_use_parameters_and_off_override_without_sending_suppressed_output() {
    let b = Broker::new();
    let mut c = config();
    c["pl_on"] = json!("START");
    c["pl_off"] = json!("END");
    c["cmd_tpl"] = json!(
        "{\"power\":{{ state | tojson }},\"tone\":{{ tone | tojson }},\"seconds\":{{ duration }},\"gain\":{{ volume_level }},\"id\":{{ entity_id | tojson }}}"
    );
    c["cmd_off_tpl"] = json!("stop={{ value }}");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    h.call("siren.turn_on", &[&id], json!({"tone":0,"duration":5,"volume_level":0.25})).unwrap();
    assert_eq!(sent(&b), json!({"power":"START","tone":0,"seconds":5,"gain":0.25,"id":id}));
    h.call("siren.turn_off", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("chime/set").as_deref(), Some("stop=END"));
    for template in ["None", "{{ unsupported() }}", "{% if tone is defined %}{{ tone }}{% endif %}"] {
        c["cmd_tpl"] = json!(template);
        discover(&b, &c);
        tick(&mut h);
        let before = b.published().len();
        assert!(h.call("siren.turn_on", &[&id], json!({})).is_err());
        assert_eq!(b.published().len(), before);
        assert_eq!(h.state(&id).state, "off");
    }
    c["cmd_tpl"] = json!("{{ state }}");
    c.as_object_mut().unwrap().remove("cmd_off_tpl");
    discover(&b, &c);
    tick(&mut h);
    h.call("siren.turn_on", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("chime/set").as_deref(), Some("START"));
    h.call("siren.turn_off", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("chime/set").as_deref(), Some("END"));
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
}

#[test]
fn siren_requests_validate_options_and_all_targets_before_publishing() {
    let b = Broker::new();
    let c = config();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    let before = b.published().len();
    for (service, data) in [
        ("turn_on", json!({"tone":2})),
        ("turn_on", json!({"tone":true})),
        ("turn_on", json!({"duration":-1})),
        ("turn_on", json!({"duration":0.1})),
        ("turn_on", json!({"duration":"10"})),
        ("turn_on", json!({"duration":9007199254740992_u64})),
        ("turn_on", json!({"volume_level":1.1})),
        ("turn_on", json!({"volume_level":"0.5"})),
        ("turn_on", json!({"unknown":1})),
        ("turn_off", json!({"duration":1})),
        ("toggle", json!({"tone":0})),
    ] {
        assert!(h.call(&format!("siren.{service}"), &[&id], data).is_err());
    }
    assert_eq!(b.published().len(), before);
    b.publish(
        "homeassistant/siren/basic/config",
        r#"{"uniq_id":"basic","cmd_t":"basic/set","sup_dur":false,"sup_vol":false}"#,
        true,
    );
    tick(&mut h);
    let other = h.find("siren", "basic");
    assert_eq!(h.state(&other).supported_features, 3);
    for data in [json!({"tone":0}), json!({"duration":1}), json!({"volume_level":0.5})] {
        assert!(h.call("siren.turn_on", &[&id, &other], data).is_err());
    }
    assert_eq!(b.published().len(), before);
    h.call("siren.turn_on", &[&id, &other], json!({})).unwrap();
    assert_eq!(b.last_to("basic/set").as_deref(), Some(r#"{"state":"ON"}"#));
}

#[test]
fn siren_reports_during_ack_win_per_field_and_failed_sends_never_retry() {
    for qos in 1..=2 {
        let b = Broker::new();
        let mut c = config();
        c["stat_t"] = json!("chime/state");
        c["opt"] = json!(true);
        c["qos"] = json!(qos);
        discover(&b, &c);
        b.publish("chime/state", r#"{"state":"OFF","tone":0,"volume_level":0.5,"duration":5}"#, true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("siren", "chime");
        b.respond(|topic, _| {
            if topic == "chime/set" {
                vec![("chime/state".into(), r#"{"state":"None","tone":0,"volume_level":0}"#.into())]
            } else {
                vec![]
            }
        });
        h.call("siren.turn_on", &[&id], json!({"tone":1,"duration":10,"volume_level":1})).unwrap();
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(h.attr(&id, "tone"), 0);
        assert_eq!(h.attr(&id, "volume_level"), 0.0);
        assert_eq!(h.attr(&id, "duration"), 10);
    }
    let b = Broker::new();
    let mut c = config();
    c["qos"] = json!(1);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    b.0.lock().unwrap().omit_puback = true;
    assert!(h.call("siren.turn_on", &[&id], json!({"tone":1})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "tone"), Value::Null);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "chime/set").count(), 1);
}

#[test]
fn siren_envelopes_validate_normalize_template_reports_edit_and_remove() {
    let b = Broker::new();
    let mut c = config();
    c["p"] = json!("siren");
    c["av_tones"] = json!("doorbell");
    c["stat_t"] = json!("chime/state");
    c["stat_val_tpl"] = json!("{% if 'siren' in value_json %}{{ value_json.siren | tojson }}{% endif %}");
    let mut env = json!({"dev":{"ids":"chime"},"o":{"name":"fixture"},"avty_t":"chime/online","cmps":{"chime":c}});
    b.publish("homeassistant/device/chime/config", &env.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("siren", "chime");
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("chime/online", "online", true);
    b.publish("chime/state", r#"{"siren":{"state":"ON","tone":"doorbell"}}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "available_tones"), json!(["doorbell"]));
    b.publish("chime/state", r#"{"battery":90}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    for (key, bad) in [
        ("cmd_t", json!("bad/#")),
        ("stat_t", json!("bad#")),
        ("sup_dur", json!(1)),
        ("sup_vol", json!("yes")),
        ("cmd_off_tpl", json!(false)),
        ("pl_off", json!("ON")),
        ("stat_on", json!("None")),
        ("av_tones", json!([0, 0])),
        ("av_tones", json!([0.5])),
        ("av_tones", json!([null])),
        ("av_tones", json!((0..64).map(|i| format!("{i}{}", "x".repeat(100))).collect::<Vec<_>>())),
    ] {
        let mut invalid = env.clone();
        invalid["cmps"]["chime"][key] = bad;
        b.publish("homeassistant/device/chime/config", &invalid.to_string(), true);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "on", "accepted {key}");
    }
    env["cmps"]["chime"]["stat_t"] = json!("chime/new");
    env["cmps"]["chime"]["stat_val_tpl"] = json!("{{ value }}");
    b.publish("homeassistant/device/chime/config", &env.to_string(), true);
    tick(&mut h);
    b.publish("chime/online", "online", false);
    b.publish("chime/new", "OFF", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    env["cmps"]["chime"] = json!({"p":"siren"});
    b.publish("homeassistant/device/chime/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
