use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
fn config() -> Value {
    json!({"uniq_id":"mower","act_stat_t":"mower/activity","strt_mw_cmd_t":"mower/start","pause_cmd_t":"mower/pause","dock_cmd_t":"mower/dock","stop_cmd_t":"mower/stop"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish("homeassistant/lawn_mower/test/config", &c.to_string(), true);
}
#[test]
fn mower_activity_reports_resets_templates_and_protected_attributes() {
    let b = Broker::new();
    let mut c = config();
    c["json_attr_t"] = json!("mower/attrs");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lawn_mower", "mower");
    assert_eq!(h.state(&id).supported_features, 15);
    assert_eq!(h.attr(&id, "assumed_state"), false);
    for value in ["mowing", "paused", "returning", "docked", "idle", "error"] {
        b.publish("mower/activity", value, true);
        tick(&mut h);
        assert_eq!(h.state(&id).state, value);
    }
    for bad in ["", "MOWING", " mowing ", "on", "null", "{}"] {
        b.publish("mower/activity", bad, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "error");
    }
    for reset in ["None", "none", "NONE"] {
        b.publish("mower/activity", reset, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
    }
    c["act_val_tpl"] = json!("{{ value_json.activity }}");
    discover(&b, &c);
    tick(&mut h);
    b.publish("mower/activity", r#"{"activity":"docked"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "docked");
    b.publish("mower/activity", r#"{"battery":80}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "docked");
    b.publish("mower/activity", r#"{"activity":null}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish(
        "mower/attrs",
        r#"{"assumed_state":true,"supported_features":0,"mqtt_restore_error":"fake","battery":80}"#,
        false,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "assumed_state"), false);
    assert_eq!(h.state(&id).supported_features, 15);
    assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    assert_eq!(h.attr(&id, "battery"), 80);
}
#[test]
fn mower_commands_qos_retention_templates_and_readonly_batch_preflight() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["ret"] = json!(true);
        discover(&b, &c);
        b.publish("mower/activity", "idle", true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("lawn_mower", "mower");
        for (action, topic) in [("start_mowing", "start"), ("pause", "pause"), ("dock", "dock"), ("stop", "stop")] {
            h.call(&format!("lawn_mower.{action}"), &[&id], json!({})).unwrap();
            assert_eq!(b.last_to(&format!("mower/{topic}")).as_deref(), Some(action));
            assert_eq!(b.0.lock().unwrap().retained[&format!("mower/{topic}")], action.as_bytes());
            assert_eq!(h.state(&id).state, "idle");
        }
        c["pause_mw_cmd_tpl"] = json!(r#"{"action":{{ value | tojson }},"target":{{ entity_id | tojson }}}"#);
        discover(&b, &c);
        tick(&mut h);
        h.call("lawn_mower.pause", &[&id], json!({})).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&b.last_to("mower/pause").unwrap()).unwrap(),
            json!({"action":"pause","target":id})
        );
        b.publish(
            "homeassistant/lawn_mower/readonly/config",
            r#"{"uniq_id":"readonly","act_stat_t":"readonly/activity"}"#,
            true,
        );
        tick(&mut h);
        let ro = h.find("lawn_mower", "readonly");
        assert_eq!(h.state(&ro).supported_features, 0);
        let before = b.published().len();
        assert!(h.call("lawn_mower.start_mowing", &[&id, &ro], json!({})).is_err());
        assert!(h.call("lawn_mower.start_mowing", &[&id], json!({"speed":2})).is_err());
        assert!(h.call("lawn_mower.turn_on", &[&id], json!({})).is_err());
        assert_eq!(b.published().len(), before);
        for template in ["{{ unsupported() }}", "{{ '' }}", "{{ none }}"] {
            c["strt_mw_cmd_tpl"] = json!(template);
            discover(&b, &c);
            tick(&mut h);
            let before = b.published().len();
            assert!(h.call("lawn_mower.start_mowing", &[&id], json!({})).is_err());
            assert_eq!(b.published().len(), before);
        }
    }
}
#[test]
fn mower_estimates_follow_acknowledgments_and_fresh_reports_win() {
    for qos in 1..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["opt"] = json!(true);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("lawn_mower", "mower");
        for (action, state) in [("start_mowing", "mowing"), ("pause", "paused"), ("dock", "docked"), ("stop", "idle")] {
            h.call(&format!("lawn_mower.{action}"), &[&id], json!({})).unwrap();
            assert_eq!(h.state(&id).state, state);
        }
        let mut once = true;
        b.respond(move |topic, _| {
            if topic == "mower/start" && std::mem::take(&mut once) {
                vec![("mower/activity".into(), "idle".into())]
            } else {
                vec![]
            }
        });
        h.call("lawn_mower.start_mowing", &[&id], json!({})).unwrap();
        assert_eq!(h.state(&id).state, "idle", "even a repeated report wins");
        let mut once = true;
        b.respond(move |topic, _| {
            if topic == "mower/start" && std::mem::take(&mut once) {
                vec![("mower/activity".into(), "None".into())]
            } else {
                vec![]
            }
        });
        h.call("lawn_mower.start_mowing", &[&id], json!({})).unwrap();
        assert_eq!(h.state(&id).state, "unknown");
        h.call("lawn_mower.dock", &[&id], json!({})).unwrap();
        if qos == 1 {
            b.0.lock().unwrap().omit_puback = true;
        } else {
            b.0.lock().unwrap().omit_pubcomp = true;
        }
        let before = b.published().iter().filter(|(t, _)| t == "mower/start").count();
        assert!(h.call("lawn_mower.start_mowing", &[&id], json!({})).is_err());
        assert_eq!(h.state(&id).state, "unavailable");
        h.advance(Duration::from_secs(17)).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "docked");
        assert_eq!(b.published().iter().filter(|(t, _)| t == "mower/start").count(), before + 1);
    }
}
#[test]
fn mower_estimates_restore_without_replay_and_are_scoped_to_configuration_and_account() {
    let b = Broker::new();
    let mut c = config();
    c.as_object_mut().unwrap().remove("act_stat_t");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER,"username":"one"}));
    let id = h.find("lawn_mower", "mower");
    assert_eq!(h.attr(&id, "assumed_state"), true);
    h.call("lawn_mower.start_mowing", &[&id], json!({})).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "mowing");
    assert_eq!(b.published().iter().filter(|(t, _)| t == "mower/start").count(), 1);
    c["name"] = json!("Renamed mower");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "mowing");
    h.reconfigure(json!({"broker":BROKER,"username":"two"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    h.reconfigure(json!({"broker":BROKER,"username":"one","password":"rotated"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "mowing");
    c["strt_mw_cmd_t"] = json!("new/start");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    h.call("lawn_mower.dock", &[&id], json!({})).unwrap();
    let key = h.host().storage.keys().find(|k| k.starts_with("mqtt-mower-v1:")).unwrap().clone();
    h.host_mut().storage.insert(key, b"bad".to_vec());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    h.call("lawn_mower.dock", &[&id], json!({})).unwrap();
    assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    h.host_mut().grants.storage_bytes = 1;
    h.call("lawn_mower.stop", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "idle");
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    b.publish("homeassistant/lawn_mower/test/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
    assert!(!h.host().storage.keys().any(|k| k.starts_with("mqtt-mower-v1:")));
}
#[test]
fn mower_envelopes_availability_updates_removal_and_migration() {
    let b = Broker::new();
    let mut c = config();
    c["p"] = json!("lawn_mower");
    c["opt"] = json!(true);
    let mut env = json!({"dev":{"ids":"robot"},"o":{"name":"fixture"},"avty_t":"robot/online","cmps":{"mower":c}});
    b.publish("homeassistant/device/robot/config", &env.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("lawn_mower", "mower");
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("robot/online", "online", true);
    b.publish("mower/activity", "paused", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "paused");
    for (key, value) in [
        ("strt_mw_cmd_t", json!("bad/#")),
        ("act_stat_t", json!("bad/#/suffix")),
        ("opt", json!(1)),
        ("dock_cmd_tpl", json!(false)),
    ] {
        let mut bad = env.clone();
        bad["cmps"]["mower"][key] = value;
        b.publish("homeassistant/device/robot/config", &bad.to_string(), true);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "paused");
    }
    env["cmps"]["mower"]["name"] = json!("New name");
    b.publish("homeassistant/device/robot/config", &env.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "paused", "metadata edits preserve unchanged availability");
    env["avty_t"] = json!("robot/new_online");
    b.publish("homeassistant/device/robot/config", &env.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable", "new availability needs its own report");
    b.publish("robot/new_online", "online", true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "paused");
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "paused");
    b.publish("homeassistant/device/robot/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    assert!(h.call("lawn_mower.start_mowing", &[&id], json!({})).is_err());
    let mut single = env["cmps"]["mower"].clone();
    single["dev"] = env["dev"].clone();
    single["avty_t"] = json!("robot/new_online");
    discover(&b, &single);
    tick(&mut h);
    b.publish("homeassistant/device/robot/config", "", true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "paused");
    single["act_stat_t"] = json!("new/activity");
    discover(&b, &single);
    b.publish("robot/new_online", "online", true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("mower/activity", "mowing", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("new/activity", "returning", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "returning");
    b.publish("homeassistant/lawn_mower/test/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
