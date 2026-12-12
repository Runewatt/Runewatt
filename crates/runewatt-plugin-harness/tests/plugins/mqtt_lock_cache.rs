use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

const TOPIC: &str = "homeassistant/lock/door/config";
fn config() -> Value {
    json!({"uniq_id":"door","cmd_t":"door/set","qos":2,"pl_open":"RELEASE",
        "cod_form":"^[0-9]{4}$","cmd_tpl":"{\"action\":{{ value | tojson }},\"code\":{{ code | tojson }}}"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish(TOPIC, &c.to_string(), true);
}
fn cache(h: &Harness) -> (String, Value) {
    let (k, v) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (k.clone(), serde_json::from_slice(v).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t == "door/set").count()
}
fn command(h: &mut Harness, id: &str, action: &str) {
    h.call(&format!("lock.{action}"), &[id], json!({"code":"9073"})).unwrap();
}

#[test]
fn lock_estimates_recover_without_replaying_commands_or_persisting_entered_codes() {
    let b = Broker::new();
    let mut c = config();
    c["avty_t"] = json!("online");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    for (action, state) in [("lock", "locked"), ("unlock", "unlocked"), ("open", "open")] {
        command(&mut h, &id, action);
        let saved = cache(&h).1;
        assert_eq!(saved["state"], state);
        assert_eq!(saved.as_object().unwrap().len(), 3);
        for bytes in h.host().storage.values() {
            assert!(!String::from_utf8_lossy(bytes).contains("9073"));
        }
        assert!(!format!("{:?}", h.host().logs).contains("9073"));
        let sent = sends(&b);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable");
        b.publish("online", "online", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(h.attr(&id, "assumed_state"), true);
        assert_eq!(sends(&b), sent);
        c["name"] = json!(format!("Renamed {state}"));
        discover(&b, &c);
        tick(&mut h);
        b.publish("online", "online", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(cache(&h).1, saved);
    }
    let sent = sends(&b);
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "open");
    assert_eq!(sends(&b), sent);
}

#[test]
fn forced_lock_reports_resets_and_acknowledgment_updates_remain_authoritative_after_restart() {
    let b = Broker::new();
    let mut c = config();
    c["stat_t"] = json!("door/state");
    c["opt"] = json!(true);
    c["pl_rst"] = json!("reset");
    c["stat_locked"] = json!("latched");
    c["val_tpl"] = json!("{{ value_json.state }}");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    for (payload, state) in [
        ("latched", "locked"),
        ("UNLOCKED", "unlocked"),
        ("LOCKING", "locking"),
        ("UNLOCKING", "unlocking"),
        ("JAMMED", "jammed"),
        ("OPENING", "opening"),
        ("OPEN", "open"),
        ("reset", "unknown"),
    ] {
        b.publish("door/state", &json!({"state":payload}).to_string(), false);
        tick(&mut h);
        let saved = cache(&h).1;
        for bad in ["", "bad", "locked", "LOCKED", "latched!"] {
            b.publish("door/state", &json!({"state":bad}).to_string(), false);
            tick(&mut h);
        }
        assert_eq!(cache(&h).1, saved);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(sends(&b), 0);
    }
    // Template output is trimmed before the normalized state is accepted.
    b.publish("door/state", r#"{"state":" latched "}"#, false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "locked");
    for (report, state) in [("latched", "locked"), ("reset", "unknown")] {
        b.respond(move |topic, _| {
            if topic == "door/set" { vec![("door/state".into(), json!({"state":report}).to_string())] } else { vec![] }
        });
        command(&mut h, &id, "unlock");
        let sent = sends(&b);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
        assert_eq!(sends(&b), sent);
    }
}

#[test]
fn reported_locks_wait_for_evidence_and_enabling_reports_discards_old_estimates() {
    let b = Broker::new();
    let mut c = config();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    command(&mut h, &id, "lock");
    let key = cache(&h).0;
    c["stat_t"] = json!("door/state");
    discover(&b, &c);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    assert_eq!(h.state(&id).state, "unknown");
    command(&mut h, &id, "lock");
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("door/state", "LOCKED", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "locked");
    assert!(!h.host().storage.contains_key(&key));
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "assumed_state"), false);
    assert_eq!(sends(&b), sent);
    b.publish("door/state", "UNLOCKED", true);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unlocked");
}

#[test]
fn lock_configuration_and_identity_changes_invalidate_cache_but_migration_preserves_it() {
    let b = Broker::new();
    let c = config();
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    command(&mut h, &id, "lock");
    let (key, saved) = cache(&h);
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    let mut env = json!({"dev":{"ids":"door"},"o":{"name":"test"},"cmps":{"door":c}});
    env["cmps"]["door"]["p"] = json!("lock");
    b.publish("homeassistant/device/door/config", &env.to_string(), true);
    tick(&mut h);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "locked");
    assert_eq!(cache(&h).1, saved);
    for (field, value) in [
        ("cmd_t", json!("door/new/set")),
        ("pl_lock", json!("bolt")),
        ("pl_open", json!("release")),
        ("pl_rst", json!("reset")),
        ("stat_locked", json!("latched")),
        ("cod_form", json!("^[0-9]+$")),
        ("cmd_tpl", json!("{{ value }}")),
        ("val_tpl", json!("{{ value }}")),
    ] {
        env["cmps"]["door"][field] = value;
        b.publish("homeassistant/device/door/config", &env.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key), "{field}");
        assert_eq!(h.state(&id).state, "unknown", "{field}");
        command(&mut h, &id, "lock");
    }
    env["cmps"]["door"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/door/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let id = h.find("lock", "replacement");
    command(&mut h, &id, "lock");
    let key = cache(&h).0;
    b.publish("homeassistant/device/door/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}

#[test]
fn malformed_lock_cache_and_storage_failure_stay_unknown_until_a_valid_update() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    command(&mut h, &id, "lock");
    let (key, saved) = cache(&h);
    for value in [Value::Null, json!(true), json!("LOCKED"), json!("on"), json!("locked "), json!({"state":"locked"})] {
        let mut bad = saved.clone();
        bad["state"] = value;
        h.host_mut().storage.insert(key.clone(), bad.to_string().into_bytes());
        let sent = sends(&b);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        assert_eq!(sends(&b), sent);
        assert!(h.call("lock.lock", &[&id], json!({"code":"bad"})).is_err());
        assert_eq!(cache(&h).1, bad);
        command(&mut h, &id, "lock");
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    command(&mut h, &id, "unlock");
    assert_eq!(h.state(&id).state, "unlocked");
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    command(&mut h, &id, "lock");
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "locked");
}

#[test]
fn lock_delivery_failure_cannot_overwrite_or_replay_the_last_successful_state() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lock", "door");
    command(&mut h, &id, "lock");
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("lock.unlock", &[&id], json!({"code":"9073"})).is_err());
    assert_eq!(cache(&h).1, saved);
    b.0.lock().unwrap().omit_pubcomp = false;
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "locked");
    assert_eq!(sends(&b), sent);
}
