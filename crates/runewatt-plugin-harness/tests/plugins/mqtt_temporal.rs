use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
fn config(domain: &str) -> Value {
    json!({"uniq_id":domain,"cmd_t":format!("{domain}/set"),"stat_t":format!("{domain}/state")})
}
fn discover(b: &Broker, domain: &str, c: &Value) {
    b.publish(&format!("homeassistant/{domain}/test/config"), &c.to_string(), true);
}

#[test]
fn temporal_reports_validate_iso_calendar_values_and_resets() {
    for (domain, valid, expected, bad) in [
        (
            "date",
            "2028-02-29",
            "2028-02-29",
            vec!["2027-02-29", "2026-13-01", "2026-01-32", "0000-01-01", "12/31/2026", "tomorrow"],
        ),
        ("time", "07:30", "07:30:00", vec!["25:00", "23:60", "23:59:60", "12:30:00Z", "12:30:00.1234567", "7:3"]),
        (
            "datetime",
            "2026-12-12T08:30:45.123456+05:30",
            "2026-12-12T03:00:45.123456Z",
            vec!["2026-12-12T08:00", "2026-02-30T08:00Z", "2026-12-12", "2026-12-12T23:59:60Z", "today"],
        ),
    ] {
        let b = Broker::new();
        discover(&b, domain, &config(domain));
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find(domain, domain);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(h.attr(&id, "assumed_state"), false);
        b.publish(&format!("{domain}/state"), valid, true);
        tick(&mut h);
        assert_eq!(h.state(&id).state, expected);
        for text in bad.into_iter().chain(["", "{}", "null"]) {
            b.publish(&format!("{domain}/state"), text, false);
            tick(&mut h);
            assert_eq!(h.state(&id).state, expected, "{domain}: {text}");
        }
        b.publish(&format!("{domain}/state"), "None", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
    }
}

#[test]
fn temporal_timezone_reports_reject_missing_conflicting_and_ambiguous_offsets() {
    let b = Broker::new();
    let mut c = config("datetime");
    c["tz"] = json!("America/New_York");
    discover(&b, "datetime", &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("datetime", "datetime");
    for (text, expected) in
        [("2026-07-01T12:00", "2026-07-01T16:00:00Z"), ("2026-01-01 12:00:00", "2026-01-01T17:00:00Z")]
    {
        b.publish("datetime/state", text, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, expected);
    }
    for text in ["2026-11-01T01:30", "2026-03-08T02:30", "2026-07-01T12:00:00Z"] {
        b.publish("datetime/state", text, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "2026-01-01T17:00:00Z");
    }
    c["tz"] = json!("invalid/zone");
    discover(&b, "datetime", &c);
    tick(&mut h);
    b.publish("datetime/state", "2026-07-01T12:00", false);
    tick(&mut h);
    assert_eq!(
        h.state(&id).state,
        "2026-07-01T16:00:00Z",
        "invalid discovery must preserve the previous configuration"
    );
}

#[test]
fn temporal_commands_use_correct_fields_qos_retention_and_optimism() {
    for qos in 0..=2 {
        for (domain, input, wire, state) in [
            ("date", "2028-02-29", "2028-02-29", "2028-02-29"),
            ("time", "07:30", "07:30:00", "07:30:00"),
            ("datetime", "2026-11-01T01:30:00-05:00", "2026-11-01T01:30:00-05:00", "2026-11-01T06:30:00Z"),
        ] {
            let b = Broker::new();
            let mut c = config(domain);
            c.as_object_mut().unwrap().remove("stat_t");
            c["qos"] = json!(qos);
            c["ret"] = json!(true);
            discover(&b, domain, &c);
            let mut h = start(&b, json!({"broker":BROKER}));
            let id = h.find(domain, domain);
            assert_eq!(h.attr(&id, "assumed_state"), true);
            h.call(&format!("{domain}.set_value"), &[&id], json!({domain:input})).unwrap();
            assert_eq!(h.state(&id).state, state);
            assert_eq!(b.last_to(&format!("{domain}/set")).as_deref(), Some(wire));
            assert_eq!(b.0.lock().unwrap().retained[&format!("{domain}/set")], wire.as_bytes());
            let before = b.published().len();
            for data in [
                json!({}),
                json!({"value":input}),
                json!({domain:"None"}),
                json!({domain:input,"unexpected":true}),
                json!({domain:42}),
            ] {
                assert!(h.call(&format!("{domain}.set_value"), &[&id], data).is_err());
            }
            assert_eq!(b.published().len(), before);
            assert_eq!(h.state(&id).state, state);
        }
    }
}

#[test]
fn temporal_templates_preserve_partial_fields_reset_null_and_validate_batches() {
    let b = Broker::new();
    let mut c = config("date");
    c["val_tpl"] = json!("{% if 'date' in value_json %}{{ value_json.date }}{% endif %}");
    c["cmd_tpl"] = json!(r#"{"date":{{ value | tojson }},"entity":{{ entity_id | tojson }}}"#);
    c["json_attr_t"] = json!("extra");
    discover(&b, "date", &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("date", "date");
    b.publish("date/state", r#"{"date":"2028-02-29"}"#, true);
    tick(&mut h);
    b.publish("date/state", r#"{"temperature":20}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "2028-02-29");
    b.publish("extra", r#"{"assumed_state":true,"state":"fake","room":"Kitchen"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "assumed_state"), false);
    assert_eq!(h.attr(&id, "room"), "Kitchen");
    h.call("date.set_value", &[&id], json!({"date":"2029-01-01"})).unwrap();
    assert_eq!(h.state(&id).state, "2028-02-29");
    assert_eq!(
        serde_json::from_str::<Value>(&b.last_to("date/set").unwrap()).unwrap(),
        json!({"date":"2029-01-01","entity":id})
    );
    b.publish("date/state", r#"{"date":null}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    c["uniq_id"] = json!("bad");
    c["cmd_t"] = json!("bad/set");
    c["cmd_tpl"] = json!("{{ unsupported() }}");
    b.publish("homeassistant/date/bad/config", &c.to_string(), true);
    tick(&mut h);
    let bad = h.find("date", "bad");
    let before = b.published().len();
    assert!(h.call("date.set_value", &[&id, &bad], json!({"date":"2029-01-01"})).is_err());
    assert_eq!(b.published().len(), before);
    for template in ["{{ '' }}", "{{ none }}"] {
        c["cmd_tpl"] = json!(template);
        b.publish("homeassistant/date/bad/config", &c.to_string(), true);
        tick(&mut h);
        assert!(h.call("date.set_value", &[&bad], json!({"date":"2029-01-01"})).is_err());
    }
    assert!(b.last_to("bad/set").is_none());
}

#[test]
fn temporal_envelopes_edits_removal_and_ack_reports_preserve_latest_state() {
    let b = Broker::new();
    let mut c = config("time");
    c["p"] = json!("time");
    c["opt"] = json!(true);
    c["qos"] = json!(2);
    let mut env = json!({"dev":{"ids":"clock"},"o":{"name":"fixture"},"cmps":{"clock":c}});
    b.publish("homeassistant/device/clock/config", &env.to_string(), true);
    b.publish("time/state", "07:00", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("time", "time");
    b.respond(|topic, _| if topic == "time/set" { vec![("time/state".into(), "09:00".into())] } else { vec![] });
    h.call("time.set_value", &[&id], json!({"time":"08:00"})).unwrap();
    assert_eq!(h.state(&id).state, "09:00:00");
    for (key, bad) in [
        ("cmd_t", json!("bad/#")),
        ("stat_t", json!("bad/#/tail")),
        ("ret", json!(1)),
        ("opt", json!(1)),
        ("tz", json!("UTC")),
    ] {
        let mut bad_env = env.clone();
        bad_env["cmps"]["clock"][key] = bad;
        b.publish("homeassistant/device/clock/config", &bad_env.to_string(), true);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "09:00:00");
    }
    b.respond(|_, _| vec![]);
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("time.set_value", &[&id], json!({"time":"10:00"})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "07:00:00");
    assert_eq!(b.published().iter().filter(|(t, _)| t == "time/set").count(), 2);
    env["cmps"]["clock"]["stat_t"] = json!("new/state");
    b.publish("homeassistant/device/clock/config", &env.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("time/state", "12:00", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("new/state", "13:00", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "13:00:00");
    env["cmps"]["clock"] = json!({"p":"time"});
    b.publish("homeassistant/device/clock/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
