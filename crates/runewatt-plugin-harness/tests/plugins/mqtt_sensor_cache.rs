use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn discover(b: &Broker, cfg: Value) {
    b.publish("homeassistant/sensor/reading/config", &cfg.to_string(), true);
}
fn cfg() -> Value {
    json!({"uniq_id":"reading", "stat_t":"reading", "unit_of_meas":"W", "exp_aft":60,
        "stat_cla":"total", "val_tpl":"{{ value_json.power }}",
        "lrst_val_tpl":"{{ value_json.reset }}", "json_attr_t":"details"})
}
fn report(b: &Broker, power: Value) {
    b.publish("reading", &json!({"power":power,"reset":"2026-12-12T00:00:00Z"}).to_string(), false);
}
fn cache(h: &Harness) -> (String, Value) {
    let (k, v) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-sensor-v1:")).unwrap();
    (k.clone(), serde_json::from_slice(v).unwrap())
}
#[test]
fn expiring_sensor_restores_original_deadline_and_meter_reset_without_replaying_details() {
    let b = Broker::new();
    discover(&b, cfg());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "reading");
    report(&b, json!(12));
    b.publish("details", r#"{"battery":90}"#, false);
    tick(&mut h);
    let (_, saved) = cache(&h);
    let end = saved["expires_at"].as_u64().unwrap();
    h.advance(Duration::from_secs(20)).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    assert_eq!(h.attr(&id, "last_reset"), "2026-12-12T00:00:00Z");
    assert_eq!(h.attr(&id, "battery"), Value::Null);
    assert_eq!(cache(&h).1, saved, "restoration isn't a report");
    h.advance(Duration::from_millis(end - h.host().now() + 1000)).unwrap();
    assert_eq!(h.state(&id).state, "unavailable");
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable", "expired history cannot revive a sensor");
    report(&b, Value::Null);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown", "a valid reset replaces the old reading");
}
#[test]
fn unchanged_readings_refresh_age_but_invalid_reports_attributes_and_metadata_do_not() {
    let b = Broker::new();
    let mut c = cfg();
    discover(&b, c.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "reading");
    report(&b, json!(12));
    tick(&mut h);
    let first = cache(&h).1;
    report(&b, json!(12));
    tick(&mut h);
    let saved = cache(&h).1;
    assert!(saved["expires_at"].as_u64() > first["expires_at"].as_u64());
    for bad in [r#"{"power":"NaN"}"#, r#"{"battery":50}"#, "broken"] {
        b.publish("reading", bad, false);
        tick(&mut h);
    }
    b.publish("details", r#"{"battery":50}"#, false);
    tick(&mut h);
    c["name"] = json!("Renamed");
    discover(&b, c.clone());
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    assert_eq!(cache(&h).1, saved);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    c["unit_of_meas"] = json!("kW");
    discover(&b, c.clone());
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-sensor-v1:")));
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    report(&b, json!(1));
    tick(&mut h);
    c["exp_aft"] = json!(0);
    discover(&b, c);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-sensor-v1:")));
}
#[test]
fn restored_sensor_respects_availability_reconnect_and_account_identity() {
    let b = Broker::new();
    let mut c = cfg();
    c["avty_t"] = json!("online");
    discover(&b, c);
    let mut h = start(&b, json!({"broker":BROKER,"username":"alice","password":"old"}));
    let id = h.find("sensor", "reading");
    report(&b, json!(12));
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    let saved = cache(&h).1;
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    assert_eq!(cache(&h).1, saved);
    h.reconfigure(json!({"broker":BROKER,"username":"alice","password":"new"})).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    h.reconfigure(json!({"broker":BROKER,"username":"bob","password":"new"})).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
}
#[test]
fn bad_sensor_cache_and_failed_writes_do_not_block_live_reports_or_restore_stale_replacements() {
    let b = Broker::new();
    discover(&b, cfg());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "reading");
    report(&b, json!(12));
    tick(&mut h);
    let (key, saved) = cache(&h);
    let mut future = saved.clone();
    future["received_at"] = json!(h.host().now() + 60_000);
    future["expires_at"] = json!(h.host().now() + 120_000);
    h.host_mut().storage.insert(key.clone(), future.to_string().into_bytes());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    for corrupt in [b"invalid".to_vec(), vec![b'x'; 4097], br#"{"version":999}"#.to_vec()] {
        h.host_mut().storage.insert(key.clone(), corrupt);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable");
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        b.publish("reading", r#"{"reset":"2026-12-12T01:00:00Z"}"#, false);
        tick(&mut h);
        assert!(h.attr(&id, "mqtt_restore_error").is_string(), "reset metadata alone cannot repair a lost measurement");
        report(&b, json!(12));
        tick(&mut h);
        assert_eq!(h.state(&id).state, "12");
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    report(&b, json!(13));
    tick(&mut h);
    assert_eq!(h.state(&id).state, "13");
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    report(&b, json!(14));
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "14");
    b.publish("homeassistant/sensor/reading/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    discover(&b, cfg());
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
}

#[test]
fn sensor_cache_survives_migration_but_not_source_or_identity_replacement() {
    let b = Broker::new();
    let mut c = cfg();
    discover(&b, c.clone());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "reading");
    report(&b, json!(12));
    tick(&mut h);
    let saved = cache(&h).1;
    b.publish("homeassistant/sensor/reading/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    c["p"] = json!("sensor");
    let mut envelope = json!({"dev":{"ids":"meter"},"o":{"name":"test"},"cmps":{"reading":c}});
    b.publish("homeassistant/device/meter/config", &envelope.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    assert_eq!(cache(&h).1, saved);
    b.publish("homeassistant/sensor/reading/config", "", true);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    envelope["cmps"]["reading"]["stat_t"] = json!("other");
    b.publish("homeassistant/device/meter/config", &envelope.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    report(&b, json!(99));
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("other", r#"{"power":15}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "15");
    let (key, _) = cache(&h);
    envelope["cmps"]["reading"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/meter/config", &envelope.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let replacement = h.find("sensor", "replacement");
    assert_eq!(h.state(&replacement).state, "unavailable");
}
#[test]
fn retained_sensor_replay_has_no_original_age_and_non_expiring_sensors_do_not_use_cache() {
    let b = Broker::new();
    discover(&b, cfg());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "reading");
    b.publish("reading", r#"{"power":12}"#, true);
    tick(&mut h);
    let saved = cache(&h).1;
    h.advance(Duration::from_secs(5)).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "12");
    assert!(cache(&h).1["expires_at"].as_u64() > saved["expires_at"].as_u64());
    b.publish("homeassistant/sensor/plain/config", r#"{"uniq_id":"plain","stat_t":"plain"}"#, true);
    tick(&mut h);
    let plain = h.find("sensor", "plain");
    b.publish("plain", "9", false);
    tick(&mut h);
    assert_eq!(h.state(&plain).state, "9");
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&plain).state, "unknown");
    assert_eq!(h.host().storage.keys().filter(|k| k.starts_with("mqtt-sensor-v1:")).count(), 1);
}
