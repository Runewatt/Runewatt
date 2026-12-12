use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
const TOPIC: &str = "homeassistant/light/lamp/config";
fn config(schema: &str) -> Value {
    let mut c = json!({"schema":schema,"uniq_id":"lamp","cmd_t":"lamp/set","qos":2,
        "fx_list":["steady","pulse"],"json_attr_t":"details"});
    match schema {
        "json" => {
            c["supported_color_modes"] = json!(["rgb", "color_temp"]);
            c["brightness"] = json!(true);
            c["effect"] = json!(true);
        }
        "template" => {
            c["cmd_on_tpl"] = json!("ON");
            c["cmd_off_tpl"] = json!("OFF");
            for (key, field) in [
                ("stat_tpl", "power"),
                ("bri_tpl", "level"),
                ("r_tpl", "r"),
                ("g_tpl", "g"),
                ("b_tpl", "b"),
                ("clr_temp_tpl", "temp"),
                ("fx_tpl", "effect"),
            ] {
                c[key] = json!(format!("{{{{ value_json.{field} }}}}"));
            }
        }
        _ => {
            for (key, topic) in [
                ("bri_cmd_t", "lamp/brightness/set"),
                ("rgb_cmd_t", "lamp/rgb/set"),
                ("clr_temp_cmd_t", "lamp/ct/set"),
                ("fx_cmd_t", "lamp/effect/set"),
            ] {
                c[key] = json!(topic);
            }
        }
    }
    c
}
fn discover(b: &Broker, c: &Value) {
    b.publish(TOPIC, &c.to_string(), true);
}
fn cache(h: &Harness) -> (String, Value) {
    let (key, value) = h.host().storage.iter().find(|(k, _)| k.starts_with("mqtt-control-v1:")).unwrap();
    (key.clone(), serde_json::from_slice(value).unwrap())
}
fn sends(b: &Broker) -> usize {
    b.published().iter().filter(|(t, _)| t.starts_with("lamp/") && t.ends_with("/set")).count()
}
#[test]
fn all_light_schemas_restore_off_state_and_hidden_brightness_color_temperature_and_effect_without_replay() {
    for schema in ["basic", "json", "template"] {
        let b = Broker::new();
        let mut c = config(schema);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("light", "lamp");
        h.call("light.turn_on", &[&id], json!({"brightness":73,"rgb_color":[255,40,10],"effect":"pulse"})).unwrap();
        h.call("light.turn_on", &[&id], json!({"color_temp_kelvin":3000})).unwrap();
        let attrs = h.state(&id).attributes.clone();
        h.call("light.turn_off", &[&id], json!({})).unwrap();
        let saved = cache(&h).1;
        let count = sends(&b);
        c["name"] = json!("Renamed");
        discover(&b, &c);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "off");
        assert_eq!(cache(&h).1, saved);
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "off");
        assert_eq!(h.attr(&id, "brightness"), Value::Null);
        assert_eq!(cache(&h).1, saved);
        assert_eq!(sends(&b), count);
        h.call("light.turn_on", &[&id], json!({})).unwrap();
        assert_eq!(h.state(&id).attributes, attrs, "{schema}");
        let count = sends(&b);
        b.kick();
        tick(&mut h);
        h.advance(Duration::from_secs(17)).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "on");
        assert_eq!(h.state(&id).attributes, attrs);
        assert_eq!(sends(&b), count);
    }
}
#[test]
fn every_json_light_color_mode_recovers_normalized_values() {
    for (mode, data) in [
        ("rgb", json!({"rgb_color":[255,32,1]})),
        ("rgbw", json!({"rgbw_color":[255,32,1,8]})),
        ("rgbww", json!({"rgbww_color":[255,32,1,8,4]})),
        ("hs", json!({"hs_color":[120.5,70.5]})),
        ("xy", json!({"xy_color":[0.25,0.35]})),
        ("white", json!({"white":42})),
        ("color_temp", json!({"color_temp_kelvin":3000})),
        ("brightness", json!({"brightness":125})),
        ("onoff", json!({})),
    ] {
        let b = Broker::new();
        let c = json!({"schema":"json","uniq_id":"lamp","cmd_t":"lamp/set","supported_color_modes":[mode]});
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("light", "lamp");
        h.call("light.turn_on", &[&id], data).unwrap();
        let attrs = h.state(&id).attributes.clone();
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "on", "{mode}");
        assert_eq!(h.state(&id).attributes, attrs, "{mode}");
        assert_eq!(sends(&b), 1);
    }
}
#[test]
fn mixed_basic_lights_restore_estimated_brightness_but_wait_for_reported_power_and_color() {
    let b = Broker::new();
    let c = json!({"uniq_id":"lamp","cmd_t":"lamp/set","stat_t":"lamp/state",
        "bri_cmd_t":"lamp/brightness/set","rgb_cmd_t":"lamp/rgb/set","rgb_stat_t":"lamp/rgb","clr_mode_stat_t":"lamp/mode","qos":2});
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    b.publish("lamp/state", "ON", false);
    b.publish("lamp/rgb", "255,0,0", false);
    b.publish("lamp/mode", "rgb", false);
    tick(&mut h);
    h.call("light.turn_on", &[&id], json!({"brightness":80,"rgb_color":[0,255,0]})).unwrap();
    assert_eq!(h.attr(&id, "rgb_color"), json!([255, 0, 0]));
    assert_eq!(cache(&h).1["values"], json!({"bri":"80"}));
    let sent = sends(&b);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("lamp/state", "ON", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "brightness"), 80);
    assert_eq!(h.attr(&id, "rgb_color"), Value::Null);
    b.publish("lamp/rgb", "0,0,255", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "rgb_color"), json!([0, 0, 255]));
    assert_eq!(sends(&b), sent);
}
#[test]
fn rgb_report_intensity_is_not_restored_as_estimated_brightness() {
    let b = Broker::new();
    let c = json!({"uniq_id":"lamp","cmd_t":"lamp/set","rgb_cmd_t":"lamp/rgb/set","rgb_stat_t":"lamp/rgb"});
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    h.call("light.turn_on", &[&id], json!({})).unwrap();
    b.publish("lamp/rgb", "80,0,0", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "brightness"), 80);
    assert!(cache(&h).1["values"].get("bri").is_none());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "brightness"), Value::Null);
    assert_eq!(h.attr(&id, "rgb_color"), Value::Null);
}
#[test]
fn light_reports_during_acknowledgment_and_template_resets_survive_restart() {
    let b = Broker::new();
    let mut c = config("json");
    c["stat_t"] = json!("lamp/state");
    c["opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    b.publish("lamp/state", r#"{"state":"ON","brightness":50}"#, false);
    tick(&mut h);
    b.respond(
        |topic, _| {
            if topic == "lamp/set" { vec![("lamp/state".into(), r#"{"brightness":50}"#.into())] } else { vec![] }
        },
    );
    h.call("light.turn_on", &[&id], json!({"brightness":200,"rgb_color":[0,255,0]})).unwrap();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "brightness"), 50);
    assert_eq!(h.attr(&id, "rgb_color"), json!([0, 255, 0]));
    b.respond(|_, _| vec![]);
    b.publish("lamp/state", r#"{"state":null}"#, false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    let b = Broker::new();
    let mut c = config("template");
    c["stat_t"] = json!("lamp/state");
    c["opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    h.call("light.turn_on", &[&id], json!({"color_temp_kelvin":3000,"brightness":90})).unwrap();
    b.publish("lamp/state", r#"{"temp":"None","level":30}"#, false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "color_temp_kelvin"), Value::Null);
    assert_eq!(h.attr(&id, "brightness"), 30);
}
#[test]
fn light_cache_rejects_invalid_fields_and_failed_writes_without_blocking_live_control() {
    let b = Broker::new();
    let c = config("json");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    let data = json!({"brightness":75,"rgb_color":[255,0,0]});
    h.call("light.turn_on", &[&id], data.clone()).unwrap();
    let (key, saved) = cache(&h);
    for (role, value) in [
        ("bri", "256"),
        ("rgb", "[256,0,0]"),
        ("ct", "1"),
        ("effect", "missing"),
        ("color_mode", "xy"),
        ("state", "on"),
        ("unexpected", "value"),
    ] {
        let mut invalid = saved.clone();
        invalid["values"][role] = json!(value);
        h.host_mut().storage.insert(key.clone(), invalid.to_string().into_bytes());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown", "{role}");
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        b.publish("details", r#"{"battery":50}"#, false);
        tick(&mut h);
        assert!(h.attr(&id, "mqtt_restore_error").is_string());
        h.call("light.turn_on", &[&id], data.clone()).unwrap();
        assert_eq!(h.attr(&id, "mqtt_restore_error"), Value::Null);
    }
    let quota = h.host().grants.storage_bytes;
    h.host_mut().grants.storage_bytes = 1;
    h.call("light.turn_off", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "off");
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    assert!(!h.host().storage.contains_key(&key));
    h.host_mut().grants.storage_bytes = quota;
    h.restart().unwrap();
    tick(&mut h);
    h.call("light.turn_on", &[&id], json!({})).unwrap();
    assert_eq!(h.attr(&id, "brightness"), Value::Null);
}
#[test]
fn failed_light_command_keeps_previous_snapshot_and_never_replays_on_reconnect() {
    let b = Broker::new();
    let c = config("basic");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    h.call("light.turn_on", &[&id], json!({"brightness":70,"rgb_color":[0,0,255]})).unwrap();
    let saved = cache(&h).1;
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("light.turn_on", &[&id], json!({"brightness":90,"rgb_color":[0,255,0]})).is_err());
    assert_eq!(cache(&h).1, saved);
    let sent = sends(&b);
    b.0.lock().unwrap().omit_pubcomp = false;
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "brightness"), 70);
    assert_eq!(h.attr(&id, "rgb_color"), json!([0, 0, 255]));
    assert_eq!(sends(&b), sent);
}
#[test]
fn light_discovery_migration_preserves_cache_but_source_capability_and_identity_changes_forget_it() {
    let b = Broker::new();
    let mut c = config("json");
    c["avty_t"] = json!("online");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    b.publish("online", "online", false);
    tick(&mut h);
    h.call("light.turn_on", &[&id], json!({"brightness":73,"rgb_color":[255,0,0]})).unwrap();
    let (key, saved) = cache(&h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    b.publish(TOPIC, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    c["p"] = json!("light");
    let mut envelope = json!({"dev":{"ids":"lamp"},"o":{"name":"test"},"cmps":{"light":c}});
    b.publish("homeassistant/device/lamp/config", &envelope.to_string(), true);
    tick(&mut h);
    b.publish("online", "online", false);
    tick(&mut h);
    assert_eq!(cache(&h).1, saved);
    b.publish(TOPIC, "", true);
    tick(&mut h);
    for (field, value) in [
        ("cmd_t", json!("lamp/new/set")),
        ("bri_scl", json!(100)),
        ("fx_list", json!(["steady"])),
        ("rgb", json!(true)),
    ] {
        envelope["cmps"]["light"][field] = value;
        b.publish("homeassistant/device/lamp/config", &envelope.to_string(), true);
        tick(&mut h);
        assert!(!h.host().storage.contains_key(&key), "{field}");
        h.call("light.turn_on", &[&id], json!({"brightness":70})).unwrap();
    }
    envelope["cmps"]["light"]["uniq_id"] = json!("replacement");
    b.publish("homeassistant/device/lamp/config", &envelope.to_string(), true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
    let replacement = h.find("light", "replacement");
    h.call("light.turn_on", &[&replacement], json!({})).unwrap();
    let key = cache(&h).0;
    b.publish("homeassistant/device/lamp/config", "", true);
    tick(&mut h);
    assert!(!h.host().storage.contains_key(&key));
}

#[test]
fn restored_light_fields_keep_normalized_units_zero_brightness_and_mired_endpoints() {
    let b = Broker::new();
    let mut c = config("basic");
    c["stat_t"] = json!("lamp/state");
    c["bri_stat_t"] = json!("lamp/brightness");
    c["bri_scl"] = json!(100);
    c["rgb_stat_t"] = json!("lamp/rgb");
    c["clr_temp_stat_t"] = json!("lamp/ct");
    c["min_mireds"] = json!(245);
    c["opt"] = json!(true);
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    b.publish("lamp/state", "ON", false);
    b.publish("lamp/brightness", "25", false);
    b.publish("lamp/rgb", "255,40,10", false);
    b.publish("lamp/ct", "245", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "brightness"), 64);
    assert_eq!(h.attr(&id, "color_temp_kelvin"), 4081);
    let attrs = h.state(&id).attributes.clone();
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).attributes, attrs);
    b.publish("lamp/brightness", "0", false);
    tick(&mut h);
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "brightness"), 0);
    assert_eq!(sends(&b), 0);
}
