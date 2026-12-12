use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn discover(b: &Broker, config: Value) {
    b.publish("homeassistant/device_tracker/phone/config", &config.to_string(), true);
}

#[test]
fn tracker_reports_reset_and_preserve_locations_across_partial_attributes() {
    let b = Broker::new();
    discover(
        &b,
        json!({"uniq_id":"phone","stat_t":"phone/state","json_attr_t":"phone/attrs","pl_home":"HERE","pl_not_home":"AWAY","pl_rst":"RESET","src_type":"router"}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("device_tracker", "phone");
    b.publish("phone/state", "HERE", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "home");
    assert_eq!(h.attr(&id, "in_zones"), json!(["zone.home"]));
    b.publish(
        "phone/attrs",
        r#"{"latitude":52,"longitude":4,"gps_accuracy":12,"source_type":"fake","location_name":"fake","battery":80}"#,
        false,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "source_type"), "router");
    assert_eq!(h.attr(&id, "location_name"), "home");
    assert_eq!(h.attr(&id, "in_zones"), Value::Null);
    b.publish("phone/attrs", r#"{"battery":79}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "latitude"), 52.0);
    assert_eq!(h.attr(&id, "gps_accuracy"), 12.0);
    b.publish("phone/state", "RESET", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown"); // The production host resolves GPS.
    assert_eq!(h.attr(&id, "location_name"), Value::Null);
    b.publish("phone/attrs", r#"{"latitude":91,"longitude":4}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "latitude"), Value::Null);
    b.publish("phone/attrs", r#"{"in_zones":["zone.work","zone.work","zone.home"]}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "in_zones"), json!(["zone.home", "zone.work"]));
    b.publish("phone/attrs", "{bad", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "in_zones"), json!(["zone.home", "zone.work"]));
    b.publish("phone/attrs", r#"{"in_zones":["sensor.secret"]}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "in_zones"), Value::Null);
    b.publish("phone/state", "AWAY", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "not_home");
    for bad in [" ".to_string(), "x".repeat(256)] {
        b.publish("phone/state", &bad, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "not_home");
    }
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "latitude"), Value::Null);
}

#[test]
fn attribute_only_tracker_discovery_and_location_replacement() {
    let b = Broker::new();
    discover(&b, json!({"uniq_id":"phone","json_attr_t":"phone/attrs"}));
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("device_tracker", "phone");
    for (payload, latitude, zones) in [
        (json!({"latitude":1,"longitude":2,"gps_accuracy":"bad"}), json!(1.0), Value::Null),
        (json!({"longitude":2}), Value::Null, Value::Null),
        (json!({"in_zones":[]}), Value::Null, json!([])),
        (json!({"battery":50}), Value::Null, json!([])),
    ] {
        b.publish("phone/attrs", &payload.to_string(), false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "latitude").as_f64(), latitude.as_f64());
        assert_eq!(h.attr(&id, "in_zones"), zones);
    }
    b.publish("homeassistant/device_tracker/phone/config", "", true);
    tick(&mut h);
    assert!(!b.subscriptions().contains(&"phone/attrs".into()));
}

#[test]
fn tracker_templates_availability_and_repeated_reports_preserve_freshness() {
    let b = Broker::new();
    let mut cfg = json!({"uniq_id":"phone","stat_t":"phone/state","avty_t":"phone/online",
        "val_tpl":"{% if 'location' in value_json %}{{ value_json.location }}{% endif %}"});
    discover(&b, cfg.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("device_tracker", "phone");
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("phone/online", "online", false);
    tick(&mut h);
    for state in ["home", "home", "Office"] {
        let before = h.host().entities[&id].last_updated_ms;
        b.publish("phone/state", &json!({"location":state}).to_string(), false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert!(h.host().entities[&id].last_updated_ms > before);
    }
    let before = h.host().entities[&id].last_updated_ms;
    for bad in [r#"{"battery":1}"#, r#"{"location":""}"#, "invalid"] {
        b.publish("phone/state", bad, false);
        tick(&mut h);
        assert_eq!(h.host().entities[&id].last_updated_ms, before);
    }
    discover(&b, cfg.clone());
    b.publish("phone/online", "online", false);
    tick(&mut h);
    assert_eq!(h.host().entities[&id].last_updated_ms, before);
    for (key, bad) in [
        ("src_type", json!(3)),
        ("src_type", json!("bad")),
        ("stat_t", json!("bad/#/topic")),
        ("pl_home", json!(false)),
    ] {
        let mut invalid = cfg.clone();
        invalid[key] = bad;
        discover(&b, invalid);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "Office");
    }
    cfg["stat_t"] = json!("new/state");
    discover(&b, cfg);
    tick(&mut h);
    // The report route changed, but unchanged availability remains online.
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("phone/state", r#"{"location":"home"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("new/state", r#"{"location":"not_home"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "not_home");
}
