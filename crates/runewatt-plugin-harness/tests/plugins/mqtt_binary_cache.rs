use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

const TOPIC: &str = "homeassistant/binary_sensor/motion/config";
fn cfg() -> Value {
    json!({"uniq_id":"motion","stat_t":"motion","exp_aft":60,"off_dly":20,
        "pl_on":"active","pl_off":"clear","val_tpl":"{{ value_json.motion }}","json_attr_t":"details"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish(TOPIC, &c.to_string(), true);
}
fn report(b: &Broker, state: &str) {
    b.publish("motion", &json!({"motion":state}).to_string(), false);
}
fn cache(h: &Harness) -> (String, Value) {
    let (key, value) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-binary-v1:")).unwrap();
    (key.clone(), serde_json::from_slice(value).unwrap())
}
fn until(h: &mut Harness, time: u64) {
    h.advance(Duration::from_millis(time.saturating_sub(h.host().now()))).unwrap();
}
#[test]
fn binary_recovery_preserves_original_off_and_expiry_deadlines() {
    let b = Broker::new();
    discover(&b, &cfg());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("binary_sensor", "motion");
    report(&b, "active");
    b.publish("details", r#"{"battery":90}"#, false);
    tick(&mut h);
    let saved = cache(&h).1;
    h.advance(Duration::from_secs(5)).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "battery"), Value::Null);
    assert_eq!(cache(&h).1, saved, "recovery is not a fresh report");
    let off = saved["off_at"].as_u64().unwrap();
    let end = saved["expires_at"].as_u64().unwrap();
    until(&mut h, off - 1000);
    assert_eq!(h.state(&id).state, "on");
    until(&mut h, off + 1000);
    assert_eq!(h.state(&id).state, "off");
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(cache(&h).1, saved, "automatic OFF must not refresh expiry");
    until(&mut h, end + 1000);
    assert_eq!(h.state(&id).state, "unavailable");
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
}
#[test]
fn only_accepted_binary_reports_refresh_timers_and_off_or_reset_cancel_delay() {
    let b = Broker::new();
    let mut c = cfg();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("binary_sensor", "motion");
    report(&b, "active");
    tick(&mut h);
    let first = cache(&h).1;
    report(&b, "active");
    tick(&mut h);
    let saved = cache(&h).1;
    assert!(saved["off_at"].as_u64() > first["off_at"].as_u64());
    assert!(saved["expires_at"].as_u64() > first["expires_at"].as_u64());
    for bad in [r#"{"motion":"invalid"}"#, r#"{"motion":""}"#, r#"{"battery":40}"#, "broken"] {
        b.publish("motion", bad, false);
        tick(&mut h);
    }
    b.publish("details", r#"{"battery":50}"#, false);
    tick(&mut h);
    c["name"] = json!("Renamed");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(cache(&h).1, saved);
    for (raw, state) in [("clear", "off"), ("None", "unknown")] {
        report(&b, raw);
        tick(&mut h);
        let saved = cache(&h).1;
        assert_eq!(saved["off_at"], Value::Null);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        h.advance(Duration::from_secs(21)).unwrap();
        assert_eq!(h.state(&id).state, state);
    }
}
#[test]
fn off_only_and_expiry_only_binaries_recover_but_untimed_binaries_do_not() {
    for (expiry, delay, expected) in [(0, Some(0), "off"), (0, Some(20), "off"), (60, None, "on"), (0, None, "unknown")]
    {
        let b = Broker::new();
        let mut c = cfg();
        c["exp_aft"] = json!(expiry);
        if let Some(delay) = delay {
            c["off_dly"] = json!(delay);
        } else {
            c.as_object_mut().unwrap().remove("off_dly");
        }
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("binary_sensor", "motion");
        report(&b, "active");
        tick(&mut h);
        // Simulate downtime without running the plugin's timer callbacks.
        h.host_mut().clock_ms += 25_000;
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, expected, "expiry={expiry}, delay={delay:?}");
        assert_eq!(h.host().storage.keys().any(|k| k.starts_with("mqtt-binary-v1:")), expiry > 0 || delay.is_some());
    }
}
#[test]
fn binary_reconnect_waits_for_availability_and_does_not_restart_off_delay() {
    let b = Broker::new();
    let mut c = cfg();
    c["avty_t"] = json!("online");
    c["off_dly"] = json!(5);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER,"username":"alice","password":"old"}));
    let id = h.find("binary_sensor", "motion");
    report(&b, "active");
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    let saved = cache(&h).1;
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(cache(&h).1, saved);
    h.reconfigure(json!({"broker":BROKER,"username":"alice","password":"new"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    h.reconfigure(json!({"broker":BROKER,"username":"bob","password":"new"})).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
}
#[test]
fn binary_cache_rejects_corruption_future_reports_and_stale_failed_replacements() {
    let b = Broker::new();
    discover(&b, &cfg());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("binary_sensor", "motion");
    report(&b, "active");
    tick(&mut h);
    let (key, saved) = cache(&h);
    let mut future = saved.clone();
    for field in ["received_at", "expires_at", "off_at"] {
        future[field] = json!(saved[field].as_u64().unwrap() + 120_000);
    }
    h.host_mut().storage.insert(key.clone(), future.to_string().into_bytes());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    let mut invalid = saved.clone();
    invalid["off_at"] = json!(0);
    let mut bad_state = saved.clone();
    bad_state["state"] = json!("bogus");
    for corrupt in [
        b"invalid".to_vec(),
        vec![b'x'; 4097],
        br#"{"version":999}"#.to_vec(),
        invalid.to_string().into_bytes(),
        bad_state.to_string().into_bytes(),
    ] {
        h.host_mut().storage.insert(key.clone(), corrupt);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable");
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        b.publish("details", r#"{"battery":80}"#, false);
        report(&b, "invalid");
        tick(&mut h);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        report(&b, "active");
        tick(&mut h);
        assert_eq!(h.state(&id).state, "on");
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    report(&b, "clear");
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    report(&b, "clear");
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
}
#[test]
fn binary_source_payload_and_timer_changes_invalidate_saved_readings() {
    for (field, value) in [
        ("stat_t", json!("other")),
        ("val_tpl", json!("{{ value_json.other }}")),
        ("exp_aft", json!(90)),
        ("off_dly", json!(30)),
        ("pl_on", json!("yes")),
        ("pl_off", json!("no")),
        ("dev_cla", json!("door")),
    ] {
        let b = Broker::new();
        let mut c = cfg();
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("binary_sensor", "motion");
        report(&b, "active");
        tick(&mut h);
        let key = cache(&h).0;
        c[field] = value;
        discover(&b, &c);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable", "{field}");
        assert!(!h.host().storage.contains_key(&key), "{field}");
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable", "{field}");
    }
}
#[test]
fn binary_migration_keeps_cache_but_removal_and_identity_replacement_clear_it() {
    let b = Broker::new();
    let mut c = cfg();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("binary_sensor", "motion");
    report(&b, "active");
    tick(&mut h);
    let (key, saved) = cache(&h);
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    c["p"] = json!("binary_sensor");
    let mut envelope = json!({"dev":{"ids":"pir"},"o":{"name":"test"},"cmps":{"motion":c}});
    b.publish("homeassistant/device/pir/config", &envelope.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(cache(&h).1, saved);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    envelope["cmps"]["motion"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/pir/config", &envelope.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let replacement = h.find("binary_sensor", "replacement");
    assert_eq!(h.state(&replacement).state, "unavailable");
    report(&b, "active");
    tick(&mut h);
    let key = cache(&h).0;
    b.publish("homeassistant/device/pir/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}
