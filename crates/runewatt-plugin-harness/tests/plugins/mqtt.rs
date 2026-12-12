use runewatt_harness::fakes::mqtt::Broker;
use runewatt_harness::*;
use std::time::Duration;

const BROKER: &str = "192.168.1.5";

#[path = "mqtt_actions.rs"]
mod actions;
#[path = "mqtt_alarm.rs"]
mod alarm;
#[path = "mqtt_binary_cache.rs"]
mod binary_cache;
#[path = "mqtt_bridge_templates.rs"]
mod bridge_templates;
#[path = "mqtt_camera.rs"]
mod camera;
#[path = "mqtt_climate.rs"]
mod climate;
#[path = "mqtt_climate_cache.rs"]
mod climate_cache;
#[path = "mqtt_cover.rs"]
mod cover;
#[path = "mqtt_cover_cache.rs"]
mod cover_cache;
#[path = "mqtt_devices.rs"]
mod devices;
#[path = "mqtt_event.rs"]
mod event;
#[path = "mqtt_fan.rs"]
mod fan;
#[path = "mqtt_fan_cache.rs"]
mod fan_cache;
#[path = "mqtt_groups.rs"]
mod groups;
#[path = "mqtt_humidifier.rs"]
mod humidifier;
#[path = "mqtt_humidifier_cache.rs"]
mod humidifier_cache;
#[path = "mqtt_images.rs"]
mod images;
#[path = "mqtt_infrared.rs"]
mod infrared;
#[path = "mqtt_light.rs"]
mod light;
#[path = "mqtt_light_cache.rs"]
mod light_cache;
#[path = "mqtt_light_template.rs"]
mod light_template;
#[path = "mqtt_lock.rs"]
mod lock;
#[path = "mqtt_lock_cache.rs"]
mod lock_cache;
#[path = "mqtt_mower.rs"]
mod mower;
#[path = "mqtt_optimistic_cache.rs"]
mod optimistic_cache;
#[path = "mqtt_reports.rs"]
mod reports;
#[path = "mqtt_sensor.rs"]
mod sensor;
#[path = "mqtt_sensor_cache.rs"]
mod sensor_cache;
#[path = "mqtt_siren.rs"]
mod siren;
#[path = "mqtt_siren_cache.rs"]
mod siren_cache;
#[path = "mqtt_switch.rs"]
mod switch;
#[path = "mqtt_tag.rs"]
mod tag;
#[path = "mqtt_temporal.rs"]
mod temporal;
#[path = "mqtt_temporal_cache.rs"]
mod temporal_cache;
#[path = "mqtt_tracker.rs"]
mod tracker;
#[path = "mqtt_update.rs"]
mod update;
#[path = "mqtt_vacuum.rs"]
mod vacuum;
#[path = "mqtt_values.rs"]
mod values;
#[path = "mqtt_valve.rs"]
mod valve;
#[path = "mqtt_valve_cache.rs"]
mod valve_cache;
#[path = "mqtt_water_heater.rs"]
mod water_heater;
#[path = "mqtt_water_heater_cache.rs"]
mod water_heater_cache;

#[test]
fn action_template_diagnostics_update_without_changing_trigger_identity() {
    let b = Broker::new();
    let topic = "homeassistant/device_automation/guard/config";
    let mut cfg = json!({"automation_type":"trigger","type":"action","subtype":"left","topic":"remote/action",
        "payload":"left","device":{"identifiers":["guard-remote"]},"value_template":"{{ unsupported() }}"});
    b.publish(topic, &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "mqtt-trigger:guard-remote");
    assert_eq!(h.attr(&id, "mqtt_template_errors")["count"], 1);
    b.publish("remote/action", r#"{"action":"left"}"#, false);
    tick(&mut h);
    assert!(h.host().fired.is_empty());
    b.kick();
    tick(&mut h);
    assert_eq!(h.attr(&id, "mqtt_template_errors")["count"], 1);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    cfg["value_template"] = json!("{% if 'action' in value_json %}{{ value_json.action }}{% endif %}");
    b.publish(topic, &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.find("event", "mqtt-trigger:guard-remote"), id);
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
    let warnings = h.host().logs.len();
    b.publish("remote/action", r#"{"battery":90}"#, false);
    tick(&mut h);
    assert!(h.host().fired.is_empty());
    assert_eq!(h.host().logs.len(), warnings);
    b.publish("remote/action", r#"{"action":"left"}"#, false);
    b.publish("remote/action", r#"{"action":"left"}"#, false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 2);
}

#[test]
fn light_fan_and_climate_command_template_abbreviations_are_honored() {
    let b = Broker::new();
    for (domain, cfg) in [
        (
            "light",
            json!({"uniq_id":"light","cmd_t":"light/set","bri_cmd_t":"brightness","bri_cmd_tpl":"B={{ value }}",
            "clr_temp_cmd_t":"color","clr_temp_cmd_tpl":"K={{ value }}", "on_cmd_type":"brightness"}),
        ),
        ("fan", json!({"uniq_id":"fan","cmd_t":"fan/set","pct_cmd_t":"speed","pct_cmd_tpl":"S={{ value }}"})),
        ("climate", json!({"uniq_id":"climate","mode_cmd_t":"mode","mode_cmd_tpl":"M={{ value }}"})),
    ] {
        b.publish(&format!("homeassistant/{domain}/templates/config"), &cfg.to_string(), true);
    }
    let mut h = start(&b, json!({"broker":BROKER}));
    h.call("light.turn_on", &[&h.find("light", "light")], json!({"brightness":100,"color_temp_kelvin":2500})).unwrap();
    assert_eq!(b.last_to("brightness").as_deref(), Some("B=100"));
    assert_eq!(b.last_to("color").as_deref(), Some("K=400"));
    assert!(b.last_to("light/set").is_none());
    h.call("fan.set_percentage", &[&h.find("fan", "fan")], json!({"percentage":50})).unwrap();
    assert_eq!(b.last_to("speed").as_deref(), Some("S=50"));
    h.call("climate.set_hvac_mode", &[&h.find("climate", "climate")], json!({"hvac_mode":"heat"})).unwrap();
    assert_eq!(b.last_to("mode").as_deref(), Some("M=heat"));
}

#[test]
fn upstream_discovery_shapes_round_trip_and_survive_reconnect_and_removal() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/mqtt/compatibility.json")).unwrap();
    let b = Broker::new();
    for d in fixture["discovery"].as_array().unwrap() {
        b.publish(d["topic"].as_str().unwrap(), &d["config"].to_string(), true);
    }
    for m in fixture["messages"].as_array().unwrap() {
        b.publish(m["topic"].as_str().unwrap(), m["payload"].as_str().unwrap(), true);
    }
    let mut h = start(&b, json!({"broker":BROKER}));
    let verify = |h: &Harness| {
        for expected in fixture["expected"].as_array().unwrap() {
            let id = h.find(expected["domain"].as_str().unwrap(), expected["id"].as_str().unwrap());
            assert_eq!(h.state(&id).state, expected["state"].as_str().unwrap(), "{id}");
            assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null, "{id}");
            for (key, value) in expected["attributes"].as_object().into_iter().flatten() {
                assert_eq!(h.attr(&id, key), *value, "{id} {key}");
            }
        }
    };
    verify(&h);
    for command in fixture["commands"].as_array().unwrap() {
        let id = h.find(command["domain"].as_str().unwrap(), command["id"].as_str().unwrap());
        h.call(command["service"].as_str().unwrap(), &[&id], command["data"].clone()).unwrap();
        assert_eq!(b.last_to(command["topic"].as_str().unwrap()).as_deref(), command["payload"].as_str());
    }
    b.publish("zigbee2mqtt/Entry", r#"{"battery":90}"#, false);
    b.publish("zigbee2mqtt/Blind", r#"{"linkquality":80}"#, false);
    tick(&mut h);
    verify(&h);
    b.publish("zigbee2mqtt/Entry", r#"{"contact":true}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&h.find("binary_sensor", "fixture-z2m-contact")).state, "off");
    assert_eq!(h.state(&h.find("sensor", "fixture-z2m-temp")).state, "0");
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    verify(&h);
    for d in fixture["discovery"].as_array().unwrap() {
        b.publish(d["topic"].as_str().unwrap(), "", true);
    }
    tick(&mut h);
    assert!(discovered_ids(&h).is_empty());
}

#[test]
fn template_guards_do_not_clear_text_or_refresh_expiry_for_unrelated_messages() {
    let b = Broker::new();
    for (domain, extra) in [("sensor", json!({"expire_after":4})), ("text", json!({"command_topic":"set"}))] {
        let mut cfg = json!({"unique_id":domain,"state_topic":"shared", "value_template":
            format!("{{% if \"{domain}\" in value_json %}}{{{{ value_json[\"{domain}\"] }}}}{{% endif %}}")});
        cfg.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        b.publish(&format!("homeassistant/{domain}/guard/config"), &cfg.to_string(), true);
    }
    let mut h = start(&b, json!({"broker":BROKER}));
    let sensor = h.find("sensor", "sensor");
    let text = h.find("text", "text");
    b.publish("shared", r#"{"sensor":0,"text":"hello"}"#, false);
    tick(&mut h);
    for _ in 0..4 {
        b.publish("shared", r#"{"battery":99}"#, false);
        tick(&mut h);
    }
    assert_eq!(h.state(&sensor).state, "unavailable");
    assert_eq!(h.state(&text).state, "hello");
    b.publish("shared", r#"{"sensor":1,"text":""}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&sensor).state, "1");
    assert_eq!(h.state(&text).state, "", "an explicitly present empty text is still a valid update");
    assert!(!h.host().logs.iter().any(|(_, m)| m.contains("template")));
}

#[test]
fn template_conditions_filters_and_quoted_delimiters_follow_the_declared_subset() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER}));
    for (template, payload, expected) in [
        (r#"{% if value_json.a %}yes{% else %}no{% endif %}"#, r#"{"a":false}"#, "no"),
        (r#"{% if value_json.a is defined %}present{% else %}absent{% endif %}"#, r#"{"a":null}"#, "present"),
        (r#"{% if value_json.a is not defined %}absent{% else %}present{% endif %}"#, "{}", "absent"),
        (r#"{{ value_json['a|b}}'][0] | int }}"#, r#"{"a|b}}":[42.9]}"#, "42"),
        (r#"{{ value_json.missing | default('a|b)') }}"#, "{}", "a|b)"),
        (r#"{{ 'a\'b' }}"#, "{}", "a'b"),
        (r#"{{ value_json['温度'] | round(2) }}"#, r#"{"温度":21.456}"#, "21.46"),
        (r#"{{ value | float(3) }}"#, "bad", "3"),
        (r#"{{ value | int(2) }}"#, "NaN", "2"),
        (r#"{{ value | int }}"#, "9007199254740993", "9007199254740993"),
        (
            r#"{% if 'a' in value_json %}{{ value_json.a | tojson }}{% endif %}"#,
            r#"{"a":{"x":false}}"#,
            r#"{"x":false}"#,
        ),
    ] {
        b.publish(
            "homeassistant/sensor/expression/config",
            &json!({"unique_id":"expression","state_topic":"expression",
            "value_template":template})
            .to_string(),
            true,
        );
        tick(&mut h);
        let id = h.find("sensor", "expression");
        assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null, "{template}");
        b.publish("expression", payload, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, expected, "{template}");
    }
}

#[test]
fn invalid_template_syntax_is_visible_before_messages_and_clears_on_edit() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER}));
    let bad = [
        "{{ value | round(2 }}".to_string(),
        "{{ value | round(1000000) }}".into(),
        "{{ value | lower(2) }}".into(),
        "{{ value_json[a] }}".into(),
        "{{ value_json.a.split(',') }}".into(),
        "{{ 'a' + 'b' }}".into(),
        "{{ states('sensor.x') }}".into(),
        "{% if true %}ok{% else %}{{ unknown() }}{% endif %}".into(),
        "{% else %}orphan".into(),
        "{% if value | unsupported %}ON{% else %}OFF{% endif %}".into(),
        "{% if true %}missing end".into(),
        "{% if true %}x{% else %}y{% else %}z{% endif %}".into(),
        "x".repeat(8193),
        "{{ value }}".repeat(257),
        format!("{}yes{}", "{% if true %}".repeat(9), "{% endif %}".repeat(9)),
        format!("{{{{ value {} }}}}", "| lower ".repeat(17)),
    ];
    for template in bad {
        b.publish(
            "homeassistant/sensor/bad/config",
            &json!({"unique_id":"bad","state_topic":"bad/state", "value_template":template,
            "availability":[{"topic":"online","value_template":"{{ unsupported() }}"}]})
            .to_string(),
            true,
        );
        tick(&mut h);
        let id = h.find("sensor", "bad");
        assert_eq!(h.state(&id).state, "unavailable");
        let issues = h.attr(&id, "mqtt_template_errors");
        assert!(issues["value_template"].is_string(), "{template}");
        assert!(issues["availability[0].value_template"].is_string());
        b.publish("bad/state", "test", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unavailable");
    }
    b.publish(
        "homeassistant/sensor/bad/config",
        r#"{"unique_id":"bad","state_topic":"bad/state","value_template":"{{ value }}"}"#,
        true,
    );
    tick(&mut h);
    b.publish("bad/state", "recovered", false);
    tick(&mut h);
    let id = h.find("sensor", "bad");
    assert_eq!(h.state(&id).state, "recovered");
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
}

#[test]
fn failed_numeric_conversion_and_output_limits_preserve_the_last_reading() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER}));
    for (template, good, invalid) in [
        ("{{ value | float }}", "21", "bad".into()),
        ("{{ value | int }}", "21", "Infinity".into()),
        ("{{ value | int }}", "21", "9223372036854775808".into()),
        ("{{ value }}{{ value }}", "2", "x".repeat(8193)),
        ("{{ value }}", "2", "x".repeat(65537)),
    ] {
        b.publish(
            "homeassistant/sensor/bounds/config",
            &json!({"unique_id":"bounds","state_topic":"bounds", "value_template":template}).to_string(),
            true,
        );
        tick(&mut h);
        b.publish("bounds", good, false);
        tick(&mut h);
        let id = h.find("sensor", "bounds");
        let before = h.state(&id).state.clone();
        b.publish("bounds", &invalid, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, before);
        assert_eq!(h.state(&h.find("sensor", "__runewatt_mqtt_connection")).state, "connected");
    }
}

#[test]
fn unsupported_command_templates_never_fall_back_to_raw_device_commands() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER}));
    for (domain, service, field, data, extras) in [
        ("switch", "turn_on", "command_template", json!({}), json!({})),
        (
            "light",
            "turn_on",
            "command_template",
            json!({"brightness":100}),
            json!({"brightness_command_topic":"brightness"}),
        ),
        (
            "fan",
            "set_percentage",
            "percentage_command_template",
            json!({"percentage":50}),
            json!({"percentage_command_topic":"speed"}),
        ),
        (
            "cover",
            "set_cover_position",
            "set_position_template",
            json!({"position":50}),
            json!({"set_position_topic":"position"}),
        ),
        ("lock", "unlock", "command_template", json!({}), json!({})),
        ("button", "press", "command_template", json!({}), json!({})),
        (
            "climate",
            "set_temperature",
            "temperature_command_template",
            json!({"temperature":20,"hvac_mode":"heat"}),
            json!({"mode_command_topic":"mode","temperature_command_topic":"temperature"}),
        ),
    ] {
        let mut cfg = json!({"unique_id":domain,"command_topic":"command"});
        cfg.as_object_mut().unwrap().extend(extras.as_object().unwrap().clone());
        cfg[field] = json!("{{ value | unsupported_filter }}");
        b.publish(&format!("homeassistant/{domain}/bad_command/config"), &cfg.to_string(), true);
        tick(&mut h);
        let id = h.find(domain, domain);
        assert!(h.attr(&id, "mqtt_template_errors")[field].is_string());
        let before = b.published().len();
        assert!(h.call(&format!("{domain}.{service}"), &[&id], data).unwrap_err().contains("nothing was sent"));
        assert_eq!(b.published().len(), before, "{domain} must not send even an earlier command from this request");
    }
}

#[test]
fn json_attributes_share_state_topics_extract_objects_and_protect_metadata() {
    let b = Broker::new();
    b.publish("homeassistant/sensor/details/config", &json!({"uniq_id":"details","~":"device", "stat_t":"~/state",
        "val_tpl":"{{ value_json.temperature }}", "json_attr_t":"~/state", "json_attr_tpl":"{{ value_json.details | tojson }}",
        "unit_of_meas":"°C", "stat_cla":"measurement", "name":"Temperature"}).to_string(), true);
    b.publish(
        "device/state",
        &json!({"temperature":21,"details":{"battery":93,"nested":{"list":[true,null,"a\"b"]},
        "state":"unlocked", "friendly_name":"Fake", "supported_features":999,"unit_of_measurement":"wrong",
        "state_class":"total", "device_class":"lock"}})
        .to_string(),
        true,
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "details");
    assert_eq!(h.state(&id).state, "21");
    assert_eq!(h.attr(&id, "battery"), 93);
    assert_eq!(h.attr(&id, "nested"), json!({"list":[true,null,"a\"b"]}));
    assert_eq!(h.attr(&id, "unit_of_measurement"), "°C");
    assert_eq!(h.attr(&id, "state_class"), "measurement");
    for key in ["state", "friendly_name", "supported_features", "device_class"] {
        assert_eq!(h.attr(&id, key), Value::Null);
    }
    b.publish("device/state", r#"{"temperature":22,"details":{"rssi":-63}}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "22");
    assert_eq!(h.attr(&id, "battery"), Value::Null, "snapshots replace previous attributes");
    assert_eq!(h.attr(&id, "rssi"), -63);
    b.publish("device/state", r#"{"temperature":23,"details":{}}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "rssi"), Value::Null);
    assert_eq!(h.attr(&id, "unit_of_measurement"), "°C");
}

#[test]
fn json_attributes_reject_invalid_or_large_snapshots_without_losing_state_or_broker() {
    let b = Broker::new();
    b.publish(
        "homeassistant/number/details/config",
        &json!({"uniq_id":"details","cmd_t":"device/set", "stat_t":"device/state",
        "min":0,"max":100,"json_attributes_topic":"device/attrs"})
        .to_string(),
        true,
    );
    b.publish("device/state", "30", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("number", "details");
    b.publish("device/attrs", r#"{"battery":90,"min":-999,"max":999,"step":0}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "min"), 0.0);
    assert_eq!(h.attr(&id, "max"), 100.0);
    assert_eq!(h.attr(&id, "step"), 1.0);
    let mut deep = json!(0);
    for _ in 0..18 {
        deep = json!({"nested":deep});
    }
    let bad = [
        "invalid".into(),
        "[]".into(),
        "null".into(),
        "\"text\"".into(),
        json!({"large":"x".repeat(8192)}).to_string(),
        json!({"list":vec![0;256]}).to_string(),
        deep.to_string(),
    ];
    for payload in bad {
        b.publish("device/attrs", &payload, false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "battery"), 90);
        assert_eq!(h.state(&id).state, "30");
        assert_eq!(h.state(&h.find("sensor", "__runewatt_mqtt_connection")).state, "connected");
    }
    assert_eq!(h.host().logs.iter().filter(|(_, m)| m.contains("MQTT attributes need")).count(), 1);
    b.publish("device/attrs", r#"{"battery":89}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "battery"), 89);
}

#[test]
fn attribute_routes_handle_wildcards_updates_removal_and_reconnect() {
    let b = Broker::new();
    b.0.lock().unwrap().grant_requested_qos = true;
    let topic = "homeassistant/sensor/details/config";
    let mut cfg = json!({"uniq_id":"details", "stat_t":"device/state", "json_attr_t":"device/+/attrs", "qos":2});
    b.publish(topic, &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "details");
    assert!(b.0.lock().unwrap().subscription_requests.contains(&("device/+/attrs".into(), 2)));
    b.publish("device/one/attrs", r#"{"rssi":-70}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "rssi"), -70);
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "rssi"), Value::Null, "non-retained old details must not survive reconnect");
    b.publish("device/two/attrs", r#"{"rssi":-60}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "rssi"), -60);
    cfg["json_attr_t"] = json!("new/attrs");
    b.publish(topic, &cfg.to_string(), true);
    tick(&mut h);
    assert!(!b.subscriptions().contains(&"device/+/attrs".into()));
    b.publish("device/two/attrs", r#"{"rssi":-99}"#, false);
    b.publish("new/attrs", r#"{"rssi":-50}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "rssi"), -50);
    b.publish(topic, "", true);
    tick(&mut h);
    assert!(discovered_ids(&h).is_empty());
    assert!(!b.subscriptions().contains(&"new/attrs".into()));
}

#[test]
fn sensor_expiry_requires_a_reading_and_only_state_messages_refresh_it() {
    let b = Broker::new();
    b.publish(
        "homeassistant/sensor/temp/config",
        &json!({"uniq_id":"temp","stat_t":"temp/state","exp_aft":5,
        "val_tpl":"{{ value_json.temperature }}", "json_attr_t":"temp/details", "avty_t":"temp/online"})
        .to_string(),
        true,
    );
    b.publish("temp/online", "online", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "temp");
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("temp/state", r#"{"temperature":21}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "21");
    h.advance(Duration::from_secs(3)).unwrap();
    b.publish("temp/state", r#"{"temperature":21}"#, false);
    tick(&mut h);
    h.advance(Duration::from_secs(4)).unwrap();
    assert_eq!(h.state(&id).state, "21", "identical valid readings refresh expiry");
    b.publish("temp/state", "{}", false);
    b.publish("temp/details", r#"{"battery":80}"#, false);
    b.publish("temp/online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("temp/online", "offline", false);
    b.publish("temp/state", r#"{"temperature":22}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable", "a fresh reading cannot bypass offline availability");
    b.publish("temp/online", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "22");
    assert_eq!(h.attr(&id, "battery"), 80);
}

#[test]
fn binary_off_delay_restarts_on_repeated_on_and_ignores_invalid_payloads() {
    let b = Broker::new();
    b.publish(
        "homeassistant/binary_sensor/motion/config",
        &json!({"uniq_id":"motion", "stat_t":"motion/state",
        "pl_on":"yes", "pl_off":"no", "off_dly":4, "exp_aft":8})
        .to_string(),
        true,
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("binary_sensor", "motion");
    b.publish("motion/state", "yes", false);
    tick(&mut h);
    h.advance(Duration::from_secs(2)).unwrap();
    b.publish("motion/state", "yes", false);
    tick(&mut h);
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(h.state(&id).state, "on");
    b.publish("motion/state", "unrecognized", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off", "off delay uses the last valid ON");
    h.advance(Duration::from_secs(4)).unwrap();
    assert_eq!(h.state(&id).state, "unavailable", "automatic OFF does not refresh expiry");
    b.publish("motion/state", "None", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("motion/state", "yes", false);
    tick(&mut h);
    b.publish("motion/state", "no", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    b.publish("motion/state", "None", false);
    tick(&mut h);
    h.advance(Duration::from_secs(4)).unwrap();
    assert_eq!(h.state(&id).state, "unknown", "OFF/unknown cancel a pending automatic OFF");
}

#[test]
fn expiry_and_off_delay_follow_config_changes_removal_and_reconnect() {
    let b = Broker::new();
    let topic = "homeassistant/binary_sensor/motion/config";
    let mut cfg = json!({"uniq_id":"motion", "stat_t":"motion/state", "expire_after":5, "off_delay":3});
    b.publish(topic, &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("binary_sensor", "motion");
    b.publish("motion/state", "ON", false);
    tick(&mut h);
    b.publish(topic, &cfg.to_string(), true);
    tick(&mut h);
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(h.state(&id).state, "off", "identical discovery keeps its original deadlines");
    cfg["expire_after"] = json!(0);
    cfg.as_object_mut().unwrap().remove("off_delay");
    b.publish(topic, &cfg.to_string(), true);
    b.publish("motion/state", "ON", false);
    tick(&mut h);
    h.advance(Duration::from_secs(8)).unwrap();
    assert_eq!(h.state(&id).state, "on", "removed/disabled timers no longer fire");
    cfg["expire_after"] = json!(5);
    cfg["off_delay"] = json!(0);
    b.publish(topic, &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable", "changed config needs a new reading");
    b.publish("motion/state", "ON", true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off", "zero off_delay resets on the same timer turn");
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off", "retained state starts a new expiry period on receipt");
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish(topic, "", true);
    tick(&mut h);
    h.advance(Duration::from_secs(5)).unwrap();
    assert!(discovered_ids(&h).is_empty());
}

#[test]
fn advanced_discovery_validation_preserves_previous_single_and_device_configs() {
    let b = Broker::new();
    let topic = "homeassistant/sensor/temp/config";
    let cfg = json!({"uniq_id":"temp", "stat_t":"temp/state", "expire_after":10});
    b.publish(topic, &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "temp");
    for (key, value) in [
        ("expire_after", json!(-1)),
        ("expire_after", json!(1.5)),
        ("expire_after", json!("5")),
        ("expire_after", json!(u64::MAX)),
        ("off_delay", Value::Null),
        ("off_delay", json!(-1)),
        ("json_attributes_topic", json!("bad/#/filter")),
        ("json_attributes_topic", json!(3)),
        ("json_attributes_template", json!({})),
    ] {
        let mut invalid = cfg.clone();
        invalid[key] = value;
        invalid["stat_t"] = json!("wrong/state");
        b.publish(topic, &invalid.to_string(), true);
        tick(&mut h);
        assert!(!b.subscriptions().contains(&"wrong/state".into()));
    }
    b.publish("temp/state", "20", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "20");
    let mut envelope = json!({"device":{"identifiers":["multi"]},"origin":{"name":"fixture"},"components":{
        "a":{"p":"sensor","unique_id":"a","state_topic":"multi/state","expire_after":5,"json_attr_t":"multi/details"},
        "b":{"p":"binary_sensor","unique_id":"b","state_topic":"multi/motion","off_delay":2}
    }});
    b.publish(DEVICE_CONFIG, &envelope.to_string(), true);
    tick(&mut h);
    let a = h.find("sensor", "a");
    let motion = h.find("binary_sensor", "b");
    b.publish("multi/state", "31", false);
    b.publish("multi/details", r#"{"battery":100}"#, false);
    b.publish("multi/motion", "ON", false);
    tick(&mut h);
    assert_eq!(h.state(&a).state, "31");
    assert_eq!(h.attr(&a, "battery"), 100);
    envelope["components"]["a"]["state_topic"] = json!("wrong/state");
    envelope["components"]["b"]["off_delay"] = json!(-1);
    b.publish(DEVICE_CONFIG, &envelope.to_string(), true);
    tick(&mut h);
    assert!(!b.subscriptions().contains(&"wrong/state".into()));
    tick(&mut h);
    assert_eq!(h.state(&motion).state, "off");
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(h.state(&a).state, "unavailable");
}

#[test]
fn device_action_envelope_updates_swap_definitions_atomically() {
    let b = Broker::new();
    let mut cfg = json!({"device":{"identifiers":["remote"],"name":"Remote"},"origin":{"name":"fixture"},"components":{
        "one":{"platform":"device_automation","automation_type":"trigger","type":"action","subtype":"left","topic":"remote/one"},
        "two":{"platform":"device_automation","automation_type":"trigger","type":"action","subtype":"right","topic":"remote/two"}
    }});
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("event", "mqtt-trigger:remote");
    let mut invalid = cfg.clone();
    invalid["components"]["two"]["subtype"] = json!("left");
    b.publish(DEVICE_CONFIG, &invalid.to_string(), true);
    tick(&mut h);
    assert_eq!(h.attr(&id, "device_triggers").as_array().unwrap().len(), 2);
    b.publish("remote/two", "click", false);
    tick(&mut h);
    assert_eq!(h.host().fired.last().unwrap().1["subtype"], "right");
    cfg["components"]["one"]["subtype"] = json!("right");
    cfg["components"]["two"]["subtype"] = json!("left");
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.find("event", "mqtt-trigger:remote"), id);
    assert_eq!(h.attr(&id, "device_triggers").as_array().unwrap().len(), 2);
    b.publish("remote/one", "click", false);
    b.publish("remote/two", "click", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 3);
    assert_eq!(h.host().fired[1].1["subtype"], "right");
    assert_eq!(h.host().fired[2].1["subtype"], "left");
}

#[test]
fn discovered_actions_share_one_event_entity_and_follow_updates_removal_and_migration() {
    let b = Broker::new();
    let first = "homeassistant/device_automation/remote/left/config";
    let second = "homeassistant/device_automation/remote/right/config";
    let cfg = json!({"automation_type":"trigger","type":"action","subtype":"left","payload":"left", "topic":"remote/action",
        "device":{"identifiers":["remote"],"name":"Kitchen remote","manufacturer":"IKEA"}});
    let mut right = cfg.clone();
    right["subtype"] = json!("right");
    right["payload"] = json!("right");
    b.publish(first, &cfg.to_string(), true);
    b.publish(second, &right.to_string(), true);
    b.publish("remote/action", "left", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let event = h.find("event", "mqtt-trigger:remote");
    assert_eq!(discovered_ids(&h), vec![event.clone()]);
    assert_eq!(h.attr(&event, "device_triggers").as_array().unwrap().len(), 2);
    assert_eq!(h.state(&event).state, "unknown");
    assert!(h.host().fired.is_empty());
    b.publish("remote/action", "left", false);
    b.publish("remote/action", "left", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 2);
    assert_eq!(h.host().fired[0].1["entity_id"], event);
    assert_eq!(h.host().fired[0].1["device_trigger"], true);
    assert_eq!(h.host().fired[0].1["domain"], "mqtt");
    assert_eq!(h.attr(&event, "event_type"), "action");
    assert!(h.state(&event).state.ends_with('Z'));
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&event).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.find("event", "mqtt-trigger:remote"), event);
    assert_eq!(h.state(&event).state, "unknown");
    assert_eq!(h.host().fired.len(), 2, "reconnect must not replay retained presses");
    b.publish("homeassistant/device_automation/remote/duplicate/config", &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.attr(&event, "device_triggers").as_array().unwrap().len(), 2);
    b.publish(first, "", true);
    tick(&mut h);
    assert_eq!(h.attr(&event, "device_triggers").as_array().unwrap().len(), 1);
    let fired = h.host().fired.len();
    b.publish("remote/action", "left", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), fired);
    b.publish(second, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&event).state, "unavailable");
    let envelope = json!({"device":cfg["device"],"origin":{"name":"fixture"},"components":{
        "right":{"platform":"device_automation","automation_type":"trigger","type":"action","subtype":"right","topic":"remote/new","payload":"right"}
    }});
    b.publish(DEVICE_CONFIG, &envelope.to_string(), true);
    tick(&mut h);
    assert_eq!(h.find("event", "mqtt-trigger:remote"), event);
    b.publish("remote/new", "right", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), fired + 1);
    b.publish(DEVICE_CONFIG, "", true);
    tick(&mut h);
    assert!(discovered_ids(&h).is_empty());
}

#[test]
fn automation_subscriptions_merge_with_scripts_and_manual_topics_and_survive_reconnect() {
    let b = Broker::new();
    b.publish("home/kitchen/button", "old", true);
    let mut h = start(&b, json!({"broker":BROKER,"trigger_topics":["manual"]}));
    assert!(
        h.event("runewatt_mqtt_topics", json!({"source":"automation","topics":["home/+/button","shared"]})).unwrap()
    );
    h.event("runewatt_mqtt_topics", json!({"source":"script","topics":["shared"]})).unwrap();
    tick(&mut h);
    assert!(h.host().fired.is_empty(), "adding subscriptions must not replay retained presses");
    b.publish("home/kitchen/button", "press", false);
    b.publish("shared", "one", false);
    b.publish("manual", "two", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 3, "shared filters fire one event per message");
    assert_eq!(h.host().fired[0].1["qos"], 0);
    h.event("runewatt_mqtt_topics", json!({"source":"automation","topics":[]})).unwrap();
    tick(&mut h);
    assert!(!b.subscriptions().contains(&"home/+/button".into()));
    assert!(b.subscriptions().contains(&"shared".into()));
    assert!(b.subscriptions().contains(&"manual".into()));
    assert!(b.subscriptions().contains(&"homeassistant/+/+/config".into()));
    h.event("runewatt_mqtt_topics", json!({"source":"script","topics":["bad/#/filter"]})).unwrap_err();
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert!(b.subscriptions().contains(&"shared".into()));
    b.publish("shared", "after reconnect", false);
    tick(&mut h);
    assert_eq!(h.host().fired.last().unwrap().1["payload"], "after reconnect");
    h.event("runewatt_mqtt_topics", json!({"source":"script","topics":[]})).unwrap();
    tick(&mut h);
    assert!(!b.subscriptions().contains(&"shared".into()));
}

#[test]
fn automation_subscriptions_request_resync_on_init_and_recover_after_missing_unsuback() {
    let b = Broker::new();
    let mut h = Harness::new("mqtt")
        .config(json!({"broker":BROKER}))
        .net(FakeNet::new().tcp(BROKER, 1883, b.session()))
        .build()
        .unwrap();
    h.init().unwrap();
    assert!(h.host().fired.iter().any(|(name, _)| name == "mqtt_client_subscription_request"));
    h.event("runewatt_mqtt_topics", json!({"source":"automation","topics":["old"]})).unwrap();
    tick(&mut h);
    b.0.lock().unwrap().omit_unsuback = true;
    h.event("runewatt_mqtt_topics", json!({"source":"automation","topics":["new"]})).unwrap();
    tick(&mut h);
    h.advance(Duration::from_secs(11)).unwrap();
    assert_eq!(b.0.lock().unwrap().wills_sent.len(), 1, "missing ack closes the connection");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert!(b.subscriptions().contains(&"new".into()));
    assert!(!b.subscriptions().contains(&"old".into()));
}

#[test]
fn birth_requests_discovery_after_subscribing_and_repeats_after_reconnect() {
    let b = Broker::with_credentials("user", "password");
    b.respond(|topic, payload| {
        if topic == "homeassistant/status" && payload == "online" {
            vec![(
                "homeassistant/sensor/birth_only/config".into(),
                json!({"uniq_id":"birth_only","stat_t":"birth/state"}).to_string(),
            )]
        } else {
            vec![]
        }
    });
    let mut h = start(&b, json!({"broker":BROKER,"username":"user","password":"password"}));
    tick(&mut h);
    assert_eq!(b.last_to("homeassistant/status").as_deref(), Some("online"));
    let id = h.find("sensor", "birth_only");
    b.publish("birth/state", "42", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "42");
    assert_eq!(b.0.lock().unwrap().retained["homeassistant/status"], b"online");
    b.kick();
    assert_eq!(b.0.lock().unwrap().retained["homeassistant/status"], b"offline");
    assert_eq!(b.0.lock().unwrap().wills_sent.len(), 1);
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    tick(&mut h);
    assert_eq!(b.published().iter().filter(|(t, p)| t == "homeassistant/status" && p == "online").count(), 2);
    h.shutdown();
    assert_eq!(b.last_to("homeassistant/status").as_deref(), Some("offline"));
    assert_eq!(b.0.lock().unwrap().wills_sent.len(), 1, "clean shutdown must not publish a second will");
    assert_eq!(b.0.lock().unwrap().retained["homeassistant/status"], b"offline");
}

#[test]
fn status_can_be_customized_disabled_and_changed_without_leaving_the_old_topic_online() {
    let b = Broker::new();
    let mut h = start(
        &b,
        json!({"broker":BROKER,"status_topic":"runewatt/status","birth_payload":"ready","will_payload":"gone","status_retain":false}),
    );
    assert_eq!(b.last_to("runewatt/status").as_deref(), Some("ready"));
    assert!(!b.0.lock().unwrap().retained.contains_key("runewatt/status"));
    h.reconfigure(json!({"broker":BROKER,"status_topic":"new/status"})).unwrap();
    tick(&mut h);
    assert_eq!(b.0.lock().unwrap().wills_sent[0], ("runewatt/status".into(), "gone".into()));
    assert_eq!(b.last_to("new/status").as_deref(), Some("online"));
    h.reconfigure(json!({"broker":BROKER,"status_topic":""})).unwrap();
    tick(&mut h);
    assert_eq!(b.0.lock().unwrap().retained["new/status"], b"offline");
    let before = (b.published().len(), b.0.lock().unwrap().wills_sent.len());
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    h.shutdown();
    assert_eq!((b.published().len(), b.0.lock().unwrap().wills_sent.len()), before);
}

#[test]
fn denied_malformed_or_missing_suback_never_announces_online() {
    for code in [0x80, 1, 3, 255] {
        let b = Broker::new();
        b.0.lock().unwrap().suback_code = code;
        let mut h = Harness::new("mqtt")
            .config(json!({"broker":BROKER}))
            .net(FakeNet::new().tcp(BROKER, 1883, b.session()))
            .build()
            .unwrap();
        h.init().unwrap();
        assert_eq!(h.state(&h.find("sensor", "__runewatt_mqtt_connection")).state, "unavailable");
        assert!(b.last_to("homeassistant/status").is_none());
    }
    for bytes in [&[0x90, 3, 0, 2, 0][..], &[0x90, 3, 0, 1, 0], &[0x90, 3, 0, 0, 0]] {
        let b = Broker::new();
        b.0.lock().unwrap().omit_suback = true;
        let mut h = start(&b, json!({"broker":BROKER}));
        b.send_raw(bytes);
        tick(&mut h);
        assert!(b.last_to("homeassistant/status").is_none());
        assert!(!h.host().logs.is_empty());
    }
    let b = Broker::new();
    b.0.lock().unwrap().omit_suback = true;
    let mut h = start(&b, json!({"broker":BROKER}));
    h.advance(Duration::from_secs(11)).unwrap();
    assert!(b.last_to("homeassistant/status").is_none());
    assert!(h.host().logs.iter().any(|(_, s)| s.contains("10 seconds")));
    b.0.lock().unwrap().omit_suback = false;
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(b.last_to("homeassistant/status").as_deref(), Some("online"));
}

#[test]
fn invalid_status_and_credentials_fail_before_connecting() {
    for cfg in [
        json!({"status_topic":"bad/#"}),
        json!({"status_topic":"bad\u{0000}topic"}),
        json!({"birth_payload":"x".repeat(16385)}),
        json!({"will_payload":"x".repeat(16385)}),
        json!({"client_id":""}),
        json!({"username":"x".repeat(65536)}),
        json!({"password":"secret"}),
    ] {
        let b = Broker::new();
        let mut cfg = cfg;
        cfg["broker"] = json!(BROKER);
        let result = Harness::new("mqtt").config(cfg).net(FakeNet::new().tcp(BROKER, 1883, b.session())).build();
        if let Ok(mut h) = result {
            assert!(h.init().is_err());
        }
        assert!(b.0.lock().unwrap().client_ids.is_empty());
    }
}

#[test]
fn queued_message_overload_is_processed_in_bounded_turns_without_losing_order() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER,"trigger_topics":["load/#"]}));
    for i in 0..1500 {
        b.publish("load/messages", &i.to_string(), false);
    }
    tick(&mut h);
    assert!(!h.host().fired.is_empty());
    assert!(h.host().fired.len() < 1500, "one timer turn must yield before draining the queue");
    for _ in 0..10 {
        tick(&mut h);
    }
    assert_eq!(h.host().fired.len(), 1500);
    for (i, (_, data)) in h.host().fired.iter().enumerate() {
        assert_eq!(data["payload"], i.to_string());
    }
}

fn tick(h: &mut Harness) {
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(h.crashed.is_none(), "{:?}", h.crashed);
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}

const DEVICE_CONFIG: &str = "homeassistant/device/multi/config";

#[test]
fn discovery_migration_disables_commands_and_button_events_until_replacement() {
    let b = Broker::new();
    let switch_topic = "homeassistant/switch/remote/config";
    let trigger_topic = "homeassistant/device_automation/remote/config";
    let switch = json!({"uniq_id":"relay","dev":{"ids":"remote"},"cmd_t":"relay/set"});
    let trigger = json!({"dev":{"ids":"remote"},"atype":"trigger","t":"remote/action","pl":"press","type":"button_short_press","stype":"button_1"});
    b.publish(switch_topic, &switch.to_string(), true);
    b.publish(trigger_topic, &trigger.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let relay = h.find("switch", "relay");
    h.call("switch.turn_on", &[&relay], json!({})).unwrap();
    for topic in [switch_topic, trigger_topic] {
        b.publish(topic, r#"{"migrate_discovery":true}"#, true);
    }
    tick(&mut h);
    let sent = b.published().len();
    assert!(h.call("switch.turn_off", &[&relay], json!({})).unwrap_err().contains("migration"));
    assert_eq!(b.published().len(), sent);
    b.publish("remote/action", "press", false);
    tick(&mut h);
    assert!(h.host().fired.is_empty());
    let mut switch = switch;
    let mut trigger = trigger;
    switch.as_object_mut().unwrap().remove("dev");
    trigger.as_object_mut().unwrap().remove("dev");
    switch["p"] = json!("switch");
    trigger["p"] = json!("device_automation");
    b.publish(
        DEVICE_CONFIG,
        &json!({"dev":{"ids":"remote"},"o":{"name":"fixture"},"cmps":{"relay":switch,"press":trigger}}).to_string(),
        true,
    );
    tick(&mut h);
    for topic in [switch_topic, trigger_topic] {
        b.publish(topic, "", true);
    }
    tick(&mut h);
    h.call("switch.turn_off", &[&relay], json!({})).unwrap();
    assert_eq!(b.last_to("relay/set").as_deref(), Some("OFF"));
    b.publish("remote/action", "press", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 1);
    assert_eq!(h.host().fired[0].1["component_id"], "press");
}

fn device_config() -> Value {
    json!({"dev":{"ids":"multi","name":"Weather station","mf":"Fixture","sn":"123","hw":"2"},
    "o":{"name":"fixture2mqtt"},"~":"station","stat_t":"~/state","avty_t":"~/online",
    "cmps":{
        "temperature":{"p":"sensor","uniq_id":"temp","name":"Temperature","val_tpl":"{{ value_json.temperature }}","unit_of_meas":"°C"},
        "humidity":{"p":"sensor","uniq_id":"humidity","name":"Humidity","val_tpl":"{{ value_json.humidity }}"},
        "interval":{"p":"number","uniq_id":"interval","name":"Interval","stat_t":"~/interval","cmd_t":"~/interval/set","min":1,"max":60}
    }})
}

#[test]
fn device_envelope_shares_settings_and_refreshes_routes_metadata_and_availability() {
    let b = Broker::new();
    let mut cfg = device_config();
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    b.publish("station/state", r#"{"temperature":22,"humidity":55}"#, true);
    b.publish("station/interval", "10", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    assert_eq!(discovered_ids(&h).len(), 3);
    let temp = h.find("sensor", "temp");
    let humidity = h.find("sensor", "humidity");
    let interval = h.find("number", "interval");
    assert_eq!(h.state(&temp).state, "unavailable");
    b.publish("station/online", "online", true);
    tick(&mut h);
    assert_eq!(h.state(&temp).state, "22");
    assert_eq!(h.state(&humidity).state, "55");
    let changed = h.host().entities[&temp].last_changed_ms;
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(h.host().entities[&temp].last_changed_ms, changed, "unchanged discovery must not reset state");
    h.call("number.set_value", &[&interval], json!({"value":15})).unwrap();
    assert_eq!(b.last_to("station/interval/set").as_deref(), Some("15"));
    cfg["cmps"]["temperature"]["stat_t"] = json!("station/new");
    cfg["cmps"]["temperature"]["unit_of_meas"] = json!("K");
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    tick(&mut h);
    b.publish("station/online", "online", true);
    b.publish("station/state", r#"{"temperature":99,"humidity":60}"#, true);
    b.publish("station/new", r#"{"temperature":295}"#, true);
    tick(&mut h);
    assert_eq!(h.find("sensor", "temp"), temp);
    assert_eq!(h.state(&temp).state, "295");
    assert_eq!(h.host().entities[&temp].unit.as_deref(), Some("K"));
    b.publish("station/state", r#"{"temperature":0,"humidity":61}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&temp).state, "295", "old routes must be detached");
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(discovered_ids(&h).len(), 3);
    assert_eq!(h.state(&temp).state, "295");
}

#[test]
fn device_envelope_removes_platform_only_omitted_and_all_components() {
    let b = Broker::new();
    let mut cfg = device_config();
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let humidity = h.find("sensor", "humidity");
    cfg["cmps"]["humidity"] = json!({"p":"sensor"});
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    tick(&mut h);
    assert!(!discovered_ids(&h).contains(&humidity));
    cfg["cmps"].as_object_mut().unwrap().remove("interval");
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(discovered_ids(&h).len(), 1);
    b.publish(DEVICE_CONFIG, "", true);
    tick(&mut h);
    assert!(discovered_ids(&h).is_empty());
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert!(discovered_ids(&h).is_empty());
}

#[test]
fn child_devices_and_device_triggers_keep_their_context_and_lifecycle() {
    let b = Broker::new();
    let mut cfg = json!({"device":{"identifiers":["strip"],"name":"Power strip"},"origin":{"name":"fixture"},
    "child_devices":[{"identifiers":"outlet","name":"Outlet one","components":{
        "outlet":{"platform":"switch","unique_id":"outlet","command_topic":"outlet/set","state_topic":"outlet/state"},
        "press":{"platform":"device_automation","automation_type":"trigger","topic":"outlet/action","payload":"press","type":"button_short_press","subtype":"button_1"}
    }}]});
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    b.publish("outlet/action", "press", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    assert!(h.host().fired.is_empty());
    let outlet = h.find("switch", "outlet");
    assert_eq!(h.host().entities[&outlet].device.as_deref(), Some("Outlet one"));
    h.call("switch.turn_on", &[&outlet], json!({})).unwrap();
    assert_eq!(b.last_to("outlet/set").as_deref(), Some("ON"));
    b.publish("outlet/action", "press", false);
    b.publish("outlet/action", "press", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 2);
    assert_eq!(h.host().fired[0].1["device_identifier"], "outlet");
    assert_eq!(h.host().fired[0].1["discovery_id"], DEVICE_CONFIG);
    assert_eq!(h.host().fired[0].1["component_id"], "press");
    // Change the same component key from an event trigger to an entity.
    cfg["child_devices"][0]["components"]["press"] =
        json!({"platform":"sensor","unique_id":"presses","state_topic":"outlet/action"});
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    tick(&mut h);
    b.publish("outlet/action", "press", false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 2);
    assert_eq!(discovered_ids(&h).len(), 2);
    cfg["child_devices"] = json!([]);
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    tick(&mut h);
    assert!(discovered_ids(&h).is_empty());
}

#[test]
fn invalid_device_updates_are_atomic_and_do_not_steal_other_discovery_ids() {
    let b = Broker::new();
    let good = device_config();
    b.publish(DEVICE_CONFIG, &good.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let ids = discovered_ids(&h);
    let mut cases = vec![];
    for (key, value) in
        [("dev", json!({})), ("o", json!({})), ("cmps", json!([])), ("qos", json!(3)), ("encoding", json!("latin1"))]
    {
        let mut bad = good.clone();
        bad[key] = value;
        cases.push(bad);
    }
    for value in [
        json!({"uniq_id":"bad"}),
        json!({"p":"sensor","name":"missing id"}),
        json!({"p":"unsupported_device","uniq_id":"bad"}),
        json!({"p":"sensor","uniq_id":"temp"}),
        json!({"p":"sensor","uniq_id":"bad","dev":{"ids":"other"}}),
    ] {
        let mut bad = good.clone();
        bad["cmps"]["invalid"] = value;
        cases.push(bad);
    }
    let mut child_duplicate = good.clone();
    child_duplicate["cdevs"] = json!([{"ids":"child","cmps":{"temperature":{"p":"sensor","uniq_id":"other"}}}]);
    cases.push(child_duplicate);
    for bad in cases {
        let logs = h.host().logs.len();
        b.publish(DEVICE_CONFIG, &bad.to_string(), true);
        tick(&mut h);
        assert_eq!(discovered_ids(&h), ids);
        assert!(h.host().logs.len() > logs, "invalid envelope must explain the rejection");
    }
    let logs = h.host().logs.len();
    b.publish("homeassistant/device/imposter/config", &good.to_string(), true);
    tick(&mut h);
    assert_eq!(discovered_ids(&h), ids);
    assert!(h.host().logs.len() > logs);
    b.publish("homeassistant/device/imposter/config", "", true);
    tick(&mut h);
    assert_eq!(discovered_ids(&h), ids);
}

#[test]
fn migration_between_single_and_device_discovery_preserves_entity_ids_and_old_cleanup_is_safe() {
    let b = Broker::new();
    let old = "homeassistant/sensor/legacy/config";
    let single = json!({"uniq_id":"temp","dev":{"ids":"multi","name":"Old name"},"stat_t":"legacy/state"});
    b.publish(old, &single.to_string(), true);
    b.publish("legacy/state", "20", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("sensor", "temp");
    b.publish(old, r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("legacy/state", "99", false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    let mut cfg = device_config();
    cfg["cmps"].as_object_mut().unwrap().retain(|key, _| key == "temperature");
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    b.publish("station/state", r#"{"temperature":21}"#, true);
    b.publish("station/online", "online", true);
    b.publish(old, "", true);
    tick(&mut h);
    tick(&mut h);
    assert_eq!(h.find("sensor", "temp"), id);
    assert_eq!(h.state(&id).state, "21");
    assert_eq!(discovered_ids(&h).len(), 1);
    b.publish(DEVICE_CONFIG, r#"{"migr_discvry":true}"#, true);
    b.publish(old, &single.to_string(), true);
    b.publish(DEVICE_CONFIG, "", true);
    tick(&mut h);
    b.publish("legacy/state", "22", false);
    tick(&mut h);
    assert_eq!(h.find("sensor", "temp"), id);
    assert_eq!(h.state(&id).state, "22");
    b.publish(old, "", true);
    tick(&mut h);
    assert!(discovered_ids(&h).is_empty());
}

#[test]
fn number_select_and_text_discovery_round_trip_and_validate_commands() {
    let b = Broker::new();
    for (kind, cfg) in [
        (
            "number",
            json!({"uniq_id":"level", "cmd_t":"level/set", "stat_t":"level/state", "min":0, "max":10, "step":0.5}),
        ),
        ("select", json!({"uniq_id":"preset", "cmd_t":"preset/set", "stat_t":"preset/state", "ops":["Quiet","Fast"]})),
        (
            "text",
            json!({"uniq_id":"label", "cmd_t":"label/set", "stat_t":"label/state", "min":2, "max":12, "ptrn":"^[A-Za-z ]+$"}),
        ),
    ] {
        b.publish(&format!("homeassistant/{kind}/control/config"), &cfg.to_string(), true);
    }
    b.publish("level/state", "2.5", true);
    b.publish("preset/state", "Quiet", true);
    b.publish("label/state", " Hello ", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let number = h.find("number", "level");
    let select = h.find("select", "preset");
    let text = h.find("text", "label");
    assert_eq!(h.state(&number).state, "2.5");
    assert_eq!(h.attr(&number, "step"), 0.5);
    assert_eq!(h.attr(&select, "options"), json!(["Quiet", "Fast"]));
    assert_eq!(h.state(&text).state, " Hello ");
    h.call("number.set_value", &[&number], json!({"value":3.5})).unwrap();
    h.call("select.select_option", &[&select], json!({"option":"Fast"})).unwrap();
    h.call("text.set_value", &[&text], json!({"value":" Welcome "})).unwrap();
    assert_eq!(b.last_to("level/set").as_deref(), Some("3.5"));
    assert_eq!(b.last_to("preset/set").as_deref(), Some("Fast"));
    assert_eq!(b.last_to("label/set").as_deref(), Some(" Welcome "));
    assert_eq!(h.state(&number).state, "2.5", "wait for device acknowledgment when state_topic exists");
    let sent = b.published().len();
    for value in [-1.0, 3.2, 11.0] {
        assert!(h.call("number.set_value", &[&number], json!({"value":value})).is_err());
    }
    assert!(h.call("select.select_option", &[&select], json!({"option":"Missing"})).is_err());
    for value in ["a", "123", "this is too long"] {
        assert!(h.call("text.set_value", &[&text], json!({"value":value})).is_err());
    }
    assert_eq!(b.published().len(), sent);
    b.publish("level/state", "3.5", false);
    b.publish("preset/state", "Fast", false);
    tick(&mut h);
    assert_eq!(h.state(&number).state, "3.5");
    assert_eq!(h.state(&select).state, "Fast");
}

#[test]
fn command_only_controls_update_optimistically_and_reject_invalid_discovery() {
    let b = Broker::new();
    b.publish(
        "homeassistant/select/preset/config",
        r#"{"uniq_id":"preset","cmd_t":"set","options":["Quiet","Fast"]}"#,
        true,
    );
    b.publish("homeassistant/number/bad/config", r#"{"uniq_id":"bad","cmd_t":"set","step":0}"#, true);
    b.publish(
        "homeassistant/select/duplicate/config",
        r#"{"uniq_id":"duplicate","cmd_t":"set","options":["a","a"]}"#,
        true,
    );
    b.publish("homeassistant/text/bad/config", r#"{"uniq_id":"bad-text","cmd_t":"set","min":8,"max":2}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    assert_eq!(discovered_ids(&h).len(), 1);
    let id = h.find("select", "preset");
    h.call("select.select_option", &[&id], json!({"option":"Fast"})).unwrap();
    assert_eq!(h.state(&id).state, "Fast");
}

#[test]
fn availability_modes_wait_for_the_right_announcements_and_reset_on_reconnect() {
    let b = Broker::new();
    for mode in ["all", "any", "latest"] {
        b.publish(
            &format!("homeassistant/sensor/{mode}/config"),
            &json!({"uniq_id":mode,"stat_t":"value", "avty_mode":mode,
            "avty":[{"t":"online/a"},{"t":"online/b"}]})
            .to_string(),
            true,
        );
    }
    b.publish("value", "42", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let (all, any, latest) = (h.find("sensor", "all"), h.find("sensor", "any"), h.find("sensor", "latest"));
    assert!([&all, &any, &latest].iter().all(|id| h.state(id).state == "unavailable"));
    b.publish("online/a", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&all).state, "unavailable");
    assert_eq!(h.state(&any).state, "42");
    assert_eq!(h.state(&latest).state, "42");
    b.publish("online/b", "offline", false);
    tick(&mut h);
    assert_eq!(h.state(&any).state, "42");
    assert_eq!(h.state(&latest).state, "unavailable");
    b.publish("online/b", "online", false);
    tick(&mut h);
    assert_eq!(h.state(&all).state, "42");
    b.publish("online/a", "offline", false);
    b.publish("online/b", "offline", false);
    tick(&mut h);
    assert_eq!(h.state(&any).state, "unavailable");
    b.publish("online/a", "online", false);
    tick(&mut h);
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&any).state, "unavailable", "old availability cannot survive reconnect");
}

#[test]
fn discovered_buttons_fire_repeatedly_but_not_from_retained_history() {
    let b = Broker::new();
    let topic = "homeassistant/device_automation/remote/press/config";
    let mut cfg = json!({"atype":"trigger","t":"remote/action","pl":"single","type":"button_short_press",
        "stype":"button_1","dev":{"ids":["remote"]},"val_tpl":"{{ value_json.action }}"});
    b.publish(topic, &cfg.to_string(), true);
    b.publish("remote/action", r#"{"action":"single"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    assert!(h.host().fired.is_empty());
    for action in ["single", "double", "single"] {
        b.publish("remote/action", &json!({"action":action}).to_string(), false);
    }
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 2);
    assert_eq!(h.host().fired[0].0, "mqtt_client_trigger");
    assert_eq!(h.host().fired[0].1["device_identifier"], "remote");
    assert_eq!(h.host().fired[0].1["subtype"], "button_1");
    cfg["t"] = json!("remote/new");
    b.publish(topic, &cfg.to_string(), true);
    tick(&mut h);
    b.publish("remote/action", r#"{"action":"single"}"#, false);
    b.publish("remote/new", r#"{"action":"single"}"#, false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 3, "updated trigger stops listening to its old topic");
    b.publish(topic, "", true);
    tick(&mut h);
    b.publish("remote/new", r#"{"action":"single"}"#, false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 3, "removed trigger must not fire");
}

#[test]
fn message_events_match_wildcards_once_preserve_payload_and_skip_retained_replay() {
    let b = Broker::new();
    b.publish("home/kitchen/button", "old", true);
    let mut h = start(&b, json!({"broker":BROKER,"status_topic":"","trigger_topics":["home/+/button","home/#","#"]}));
    assert!(h.host().fired.is_empty());
    b.publish("home/kitchen/button", "  press  ", false);
    b.publish("$SYS/private", "skip", false);
    b.publish("home", r#"{"action":"single"}"#, false);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 2, "overlapping filters must not duplicate events");
    assert_eq!(h.host().fired[0].0, "mqtt_client_message");
    assert_eq!(h.host().fired[0].1["payload"], "  press  ");
    assert_eq!(h.host().fired[1].1["payload_json"]["action"], "single");
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 2);
}

#[test]
fn discovery_changes_detach_old_routes_and_preserve_unique_ownership() {
    let b = Broker::new();
    let topic = "homeassistant/sensor/device/config";
    b.publish(topic, r#"{"uniq_id":"one","stat_t":"old"}"#, true);
    b.publish("old", "1", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let one = h.find("sensor", "one");
    b.publish("homeassistant/sensor/duplicate/config", r#"{"uniq_id":"one","stat_t":"bad"}"#, true);
    tick(&mut h);
    b.publish("bad", "666", false);
    tick(&mut h);
    assert_eq!(h.state(&one).state, "1");
    b.publish(topic, r#"{"uniq_id":"one","stat_t":"new"}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&one).state, "unknown", "new topic must not inherit a stale state");
    b.publish("old", "2", false);
    b.publish("new", "3", false);
    tick(&mut h);
    assert_eq!(h.state(&one).state, "3");
    b.publish(topic, r#"{"uniq_id":"two","stat_t":"newer"}"#, true);
    tick(&mut h);
    assert!(!discovered_ids(&h).contains(&one));
    assert_eq!(discovered_ids(&h).len(), 1);
    b.publish(topic, "", true);
    tick(&mut h);
    b.publish("newer", "4", false);
    tick(&mut h);
    assert!(discovered_ids(&h).is_empty());
}

#[test]
fn malformed_packets_disconnect_cleanly_and_reconnect_without_panicking() {
    for bytes in
        [vec![0x32, 3, 0, 1, b'x'], vec![0x30, 2, 0, 8], vec![0x36, 3, 0, 1, b'x'], vec![0x30, 0x81, 0x80, 0x40]]
    {
        let b = Broker::new();
        let mut h = start(&b, json!({"broker":BROKER}));
        b.send_raw(&bytes);
        tick(&mut h);
        assert!(h.host().logs.iter().any(|(_, m)| m.contains("lost the MQTT broker")));
        h.advance(Duration::from_secs(17)).unwrap();
        tick(&mut h);
        b.publish("homeassistant/sensor/recovered/config", r#"{"uniq_id":"recovered","stat_t":"good"}"#, true);
        tick(&mut h);
        b.publish("good", "ok", false);
        tick(&mut h);
        assert_eq!(h.state(&h.find("sensor", "recovered")).state, "ok");
    }
}

#[test]
fn fragmented_qos_one_messages_wait_for_the_whole_packet() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER,"trigger_topics":["x"]}));
    b.send_raw(&[0x32, 7, 0, 1]);
    tick(&mut h);
    assert!(h.host().fired.is_empty());
    b.send_raw(&[b'x', 0, 7, b'{', b'}']);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 1);
    assert_eq!(h.host().fired[0].1["payload_json"], json!({}));
}

#[test]
fn unique_ids_are_scoped_to_domains_and_unsupported_commands_fail_closed() {
    let b = Broker::new();
    b.publish("homeassistant/sensor/shared/config", r#"{"uniq_id":"shared","stat_t":"shared"}"#, true);
    b.publish(
        "homeassistant/number/shared/config",
        r#"{"uniq_id":"shared","cmd_t":"set","cmd_tpl":"{% for x in value %}wrong{% endfor %}"}"#,
        true,
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    assert_eq!(discovered_ids(&h).len(), 2);
    let number = h.find("number", "shared");
    let before = b.published().len();
    assert!(h.call("number.set_value", &[&number], json!({"value":5})).unwrap_err().contains("nothing was sent"));
    assert_eq!(b.published().len(), before);
}

#[test]
fn invalid_trigger_filters_fail_setup() {
    for filter in ["", "home/#/button", "home/part+", "a\0b"] {
        let mut h = Harness::new("mqtt")
            .config(json!({"broker":BROKER,"trigger_topics":[filter]}))
            .net(FakeNet::new())
            .build()
            .unwrap();
        assert!(h.init().unwrap_err().contains("valid MQTT topic filters"));
    }
}

/// Discovery payloads modeled on what the real bridges publish.
fn announce(b: &Broker) {
    let avty = json!([{ "topic": "zigbee2mqtt/bridge/state", "value_template": "{{ value_json.state }}" }]);
    // Zigbee2MQTT: a color-temperature bulb (json schema, brightness 0-254, name null).
    b.publish(
        "homeassistant/light/0x0017880104e45517/light/config",
        &json!({
            "availability": avty, "brightness": true, "brightness_scale": 254, "color_mode": true,
            "command_topic": "zigbee2mqtt/Kitchen Light/set", "name": null, "schema": "json",
            "state_topic": "zigbee2mqtt/Kitchen Light", "supported_color_modes": ["xy", "color_temp"],
            "unique_id": "0x0017880104e45517_light_zigbee2mqtt",
            "device": { "identifiers": ["zigbee2mqtt_0x0017880104e45517"], "manufacturer": "Signify", "model": "LWA004", "name": "Kitchen Light", "via_device": "zigbee2mqtt_bridge_0x00124b0018ed3cb6" }
        })
        .to_string(),
        true,
    );
    // Zigbee2MQTT: door contact (payload_on is the JSON boolean false) and temperature.
    let door_dev = json!({ "identifiers": ["zigbee2mqtt_0x00158d0001a2b3c4"], "manufacturer": "Aqara", "model": "MCCGQ11LM", "name": "Front Door Sensor" });
    b.publish(
        "homeassistant/binary_sensor/0x00158d0001a2b3c4/contact/config",
        &json!({
            "availability": avty, "device": door_dev, "device_class": "door", "name": "Door",
            "payload_off": true, "payload_on": false, "state_topic": "zigbee2mqtt/Front Door Sensor",
            "unique_id": "0x00158d0001a2b3c4_contact_zigbee2mqtt", "value_template": "{{ value_json.contact }}"
        })
        .to_string(),
        true,
    );
    b.publish(
        "homeassistant/sensor/0x00158d0001a2b3c4/temperature/config",
        &json!({
            "availability": avty, "device": door_dev, "device_class": "temperature", "name": "Temperature",
            "state_class": "measurement", "state_topic": "zigbee2mqtt/Front Door Sensor", "unit_of_measurement": "°C",
            "unique_id": "0x00158d0001a2b3c4_temperature_zigbee2mqtt", "value_template": "{{ value_json.temperature | round(1) }}"
        })
        .to_string(),
        true,
    );
    // Z-Wave JS UI: binary switch, abbreviated keys and the ~ base topic, boolean payloads.
    b.publish(
        "homeassistant/switch/zwavejs2mqtt_0xc7e1_5/switch_binary/config",
        &json!({
            "~": "zwave/Living_Room/Lamp/switch_binary/endpoint_0", "stat_t": "~/currentValue", "cmd_t": "~/targetValue/set",
            "val_tpl": "{{ value_json.value }}", "pl_on": true, "pl_off": false, "name": "Living Room Lamp",
            "uniq_id": "zwavejs2mqtt_0xc7e1_5-37-0-currentValue",
            "dev": { "ids": ["zwavejs2mqtt_0xc7e1_node5"], "name": "Living Room Lamp", "mf": "Zooz", "mdl": "ZEN15", "sa": "Living Room" }
        })
        .to_string(),
        true,
    );
    // Shelly 2.5 roller, with a node id level in the topic.
    b.publish(
        "homeassistant/cover/shelly25-A1B2C3/roller0/config",
        &json!({
            "name": "Garage Blind", "uniq_id": "shelly25-A1B2C3-roller0", "dev_cla": "blind",
            "cmd_t": "shellies/s25/roller/0/command", "stat_t": "shellies/s25/roller/0",
            "pos_t": "shellies/s25/roller/0/pos", "set_pos_t": "shellies/s25/roller/0/command/pos",
            "pl_open": "open", "pl_cls": "close", "pl_stop": "stop",
            "stat_open": "open", "stat_clsd": "closed", "stat_opening": "opening", "stat_closing": "closing",
            "avty_t": "shellies/s25/online", "pl_avail": "true", "pl_not_avail": "false"
        })
        .to_string(),
        true,
    );
    // ESPHome: thermostat-ish climate, a lock, a fan with 3 speeds, a restart button.
    b.publish(
        "homeassistant/climate/esp-office/heater/config",
        &json!({
            "name": "Office Heater", "uniq_id": "esp-office-heater", "modes": ["off", "heat"],
            "mode_stat_t": "esp-office/climate/heater/mode/state", "mode_cmd_t": "esp-office/climate/heater/mode/command",
            "temp_stat_t": "esp-office/climate/heater/target_temperature/state", "temp_cmd_t": "esp-office/climate/heater/target_temperature/command",
            "curr_temp_t": "esp-office/climate/heater/current_temperature/state", "min_temp": 5, "max_temp": 30, "temp_step": 0.5,
            "avty_t": "esp-office/status"
        })
        .to_string(),
        true,
    );
    b.publish(
        "homeassistant/lock/esp-door/lock/config",
        &json!({ "name": "Shed Lock", "uniq_id": "esp-door-lock", "stat_t": "esp-door/lock/state", "cmd_t": "esp-door/lock/command" })
            .to_string(),
        true,
    );
    b.publish(
        "homeassistant/fan/esp-fan/fan/config",
        &json!({
            "name": "Attic Fan", "uniq_id": "esp-attic-fan", "stat_t": "esp-fan/fan/state", "cmd_t": "esp-fan/fan/command",
            "pct_stat_t": "esp-fan/fan/speed_level/state", "pct_cmd_t": "esp-fan/fan/speed_level/command", "spd_rng_min": 1, "spd_rng_max": 3
        })
        .to_string(),
        true,
    );
    b.publish(
        "homeassistant/button/esp-office/restart/config",
        &json!({ "name": "Office ESP Restart", "uniq_id": "esp-office-restart", "cmd_t": "esp-office/button/restart/command", "ent_cat": "config" }).to_string(),
        true,
    );
    // A deliberately unknown domain is ignored without errors.
    b.publish("homeassistant/unsupported_device/robo/config", &json!({ "name": "Robo" }).to_string(), true);
}

fn retained_states(b: &Broker) {
    b.publish("zigbee2mqtt/bridge/state", r#"{"state":"online"}"#, true);
    b.publish(
        "zigbee2mqtt/Kitchen Light",
        r#"{"state":"ON","brightness":127,"color_temp":370,"color_mode":"color_temp","linkquality":120}"#,
        true,
    );
    b.publish("zigbee2mqtt/Front Door Sensor", r#"{"contact":true,"temperature":19.84,"battery":97}"#, true);
    b.publish(
        "zwave/Living_Room/Lamp/switch_binary/endpoint_0/currentValue",
        r#"{"time":1700000000,"value":false}"#,
        true,
    );
    b.publish("shellies/s25/online", "true", true);
    b.publish("shellies/s25/roller/0", "stopped", true);
    b.publish("shellies/s25/roller/0/pos", "40", true);
    b.publish("esp-office/status", "online", true);
    b.publish("esp-office/climate/heater/mode/state", "heat", true);
    b.publish("esp-office/climate/heater/target_temperature/state", "21.0", true);
    b.publish("esp-office/climate/heater/current_temperature/state", "19.5", true);
    b.publish("esp-door/lock/state", "LOCKED", true);
    b.publish("esp-fan/fan/state", "ON", true);
    b.publish("esp-fan/fan/speed_level/state", "2", true);
}

fn start(b: &Broker, config: Value) -> Harness {
    let mut h = Harness::new("mqtt").config(config).net(FakeNet::new().tcp(BROKER, 1883, b.session())).build().unwrap();
    h.init().unwrap();
    // Retained state arrives after the per-entity subscriptions.
    h.advance(Duration::from_secs(1)).unwrap();
    // The automation engine consumes this setup handshake; assertions below inspect device events.
    h.host_mut().fired.retain(|(name, _)| name != "mqtt_client_subscription_request");
    h
}

fn running() -> (Broker, Harness) {
    let b = Broker::new();
    announce(&b);
    retained_states(&b);
    let h = start(&b, json!({ "broker": BROKER }));
    (b, h)
}

#[test]
fn discovery_builds_entities_from_retained_configs() {
    let (b, h) = running();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert!(b.subscriptions().contains(&"homeassistant/+/+/config".to_string()));

    let light = h.find("light", "0x0017880104e45517_light_zigbee2mqtt");
    assert_eq!(light, "light.kitchen_light");
    assert_eq!(h.state(&light).state, "on");
    assert_eq!(h.attr(&light, "brightness"), json!(128)); // 127 of 254 -> 128 of 255
    assert_eq!(h.attr(&light, "color_temp_kelvin"), json!(2703));
    assert_eq!(h.attr(&light, "supported_color_modes"), json!(["color_temp", "xy"]));

    let door = h.find("binary_sensor", "0x00158d0001a2b3c4_contact_zigbee2mqtt");
    assert_eq!(door, "binary_sensor.front_door_sensor_door");
    assert_eq!(h.state(&door).state, "off", "contact=true means closed");
    let temp = h.find("sensor", "0x00158d0001a2b3c4_temperature_zigbee2mqtt");
    assert_eq!(h.state(&temp).state, "19.8");
    assert_eq!(h.attr(&temp, "unit_of_measurement"), "°C");

    let lamp = h.find("switch", "zwavejs2mqtt_0xc7e1_5-37-0-currentValue");
    assert_eq!(h.state(&lamp).state, "off");
    let blind = h.find("cover", "shelly25-A1B2C3-roller0");
    assert_eq!(h.state(&blind).state, "open");
    assert_eq!(h.attr(&blind, "current_position"), json!(40));
    let heater = h.find("climate", "esp-office-heater");
    assert_eq!(h.state(&heater).state, "heat");
    assert_eq!(h.attr(&heater, "temperature"), json!(21.0));
    assert_eq!(h.attr(&heater, "current_temperature"), json!(19.5));
    assert_eq!(h.state(&h.find("lock", "esp-door-lock")).state, "locked");
    let fan = h.find("fan", "esp-attic-fan");
    assert_eq!((h.state(&fan).state.as_str(), h.attr(&fan, "percentage")), ("on", json!(66)));
    assert!(discovered_ids(&h).iter().all(|e| !e.starts_with("unsupported_device.")));
}

#[test]
fn live_updates_and_availability() {
    let (b, mut h) = running();
    b.publish("zigbee2mqtt/Front Door Sensor", r#"{"contact":false,"temperature":20.06}"#, false);
    b.publish("zwave/Living_Room/Lamp/switch_binary/endpoint_0/currentValue", r#"{"value":true}"#, false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("binary_sensor", "0x00158d0001a2b3c4_contact_zigbee2mqtt")).state, "on");
    assert_eq!(h.state(&h.find("sensor", "0x00158d0001a2b3c4_temperature_zigbee2mqtt")).state, "20.1");
    assert_eq!(h.state(&h.find("switch", "zwavejs2mqtt_0xc7e1_5-37-0-currentValue")).state, "on");

    // Zigbee2MQTT goes offline: every Zigbee entity becomes unavailable, others don't.
    b.publish("zigbee2mqtt/bridge/state", r#"{"state":"offline"}"#, true);
    b.publish("shellies/s25/online", "false", true);
    h.advance(Duration::from_secs(1)).unwrap();
    let light = h.find("light", "0x0017880104e45517_light_zigbee2mqtt");
    assert_eq!(h.state(&light).state, "unavailable");
    assert_eq!(h.state(&h.find("cover", "shelly25-A1B2C3-roller0")).state, "unavailable");
    assert_eq!(h.state(&h.find("lock", "esp-door-lock")).state, "locked");
    b.publish("zigbee2mqtt/bridge/state", r#"{"state":"online"}"#, true);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&light).state, "on");
}

#[test]
fn commands_publish_what_each_device_expects() {
    let (b, mut h) = running();
    let light = h.find("light", "0x0017880104e45517_light_zigbee2mqtt");
    h.call("light.turn_on", &[&light], json!({ "brightness": 255, "color_temp_kelvin": 4000, "transition": 2 }))
        .unwrap();
    let sent: Value = serde_json::from_str(&b.last_to("zigbee2mqtt/Kitchen Light/set").unwrap()).unwrap();
    assert_eq!(sent, json!({ "state": "ON", "brightness": 254, "color_temp": 250, "transition": 2.0 }));

    let lamp = h.find("switch", "zwavejs2mqtt_0xc7e1_5-37-0-currentValue");
    h.call("switch.turn_on", &[&lamp], json!({})).unwrap();
    assert_eq!(b.last_to("zwave/Living_Room/Lamp/switch_binary/endpoint_0/targetValue/set").as_deref(), Some("true"));

    let blind = h.find("cover", "shelly25-A1B2C3-roller0");
    h.call("cover.set_cover_position", &[&blind], json!({ "position": 75 })).unwrap();
    assert_eq!(b.last_to("shellies/s25/roller/0/command/pos").as_deref(), Some("75"));
    h.call("cover.stop_cover", &[&blind], json!({})).unwrap();
    assert_eq!(b.last_to("shellies/s25/roller/0/command").as_deref(), Some("stop"));

    h.call("lock.unlock", &[&h.find("lock", "esp-door-lock")], json!({})).unwrap();
    assert_eq!(b.last_to("esp-door/lock/command").as_deref(), Some("UNLOCK"));

    let fan = h.find("fan", "esp-attic-fan");
    h.call("fan.set_percentage", &[&fan], json!({ "percentage": 100 })).unwrap();
    assert_eq!(b.last_to("esp-fan/fan/speed_level/command").as_deref(), Some("3"));

    let heater = h.find("climate", "esp-office-heater");
    h.call("climate.set_temperature", &[&heater], json!({ "temperature": 22.5 })).unwrap();
    assert_eq!(b.last_to("esp-office/climate/heater/target_temperature/command").as_deref(), Some("22.5"));
    h.call("climate.set_hvac_mode", &[&heater], json!({ "hvac_mode": "off" })).unwrap();
    assert_eq!(b.last_to("esp-office/climate/heater/mode/command").as_deref(), Some("off"));

    h.call("button.press", &[&h.find("button", "esp-office-restart")], json!({})).unwrap();
    assert_eq!(b.last_to("esp-office/button/restart/command").as_deref(), Some("PRESS"));
}

#[test]
fn empty_config_removes_and_new_config_adds() {
    let (b, mut h) = running();
    let lock = h.find("lock", "esp-door-lock");
    b.publish("homeassistant/lock/esp-door/lock/config", "", true);
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(!discovered_ids(&h).contains(&lock));
    // A device paired while running shows up immediately.
    b.publish(
        "homeassistant/sensor/0xabc/humidity/config",
        &json!({ "name": "Humidity", "uniq_id": "0xabc_humidity", "stat_t": "zigbee2mqtt/Bath", "val_tpl": "{{ value_json.humidity }}", "unit_of_meas": "%", "dev_cla": "humidity",
                 "dev": { "ids": "zigbee2mqtt_0xabc", "name": "Bathroom" } })
        .to_string(),
        true,
    );
    h.advance(Duration::from_secs(1)).unwrap();
    b.publish("zigbee2mqtt/Bath", r#"{"humidity":63.5}"#, false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("sensor", "0xabc_humidity")).state, "63.5");
}

#[test]
fn credentials_and_reconnect() {
    let b = Broker::with_credentials("runewatt", "s3cret");
    announce(&b);
    retained_states(&b);
    let mut bad = start(&b, json!({ "broker": BROKER, "username": "runewatt", "password": "nope" }));
    assert!(bad.host().logs.iter().any(|(_, m)| m.contains("bad username or password")));
    assert!(discovered_ids(&bad).is_empty());
    bad.shutdown();

    let mut h = start(
        &b,
        json!({ "broker": BROKER, "username": "runewatt", "password": "s3cret", "client_id": "runewatt-test" }),
    );
    assert!(b.0.lock().unwrap().client_ids.contains(&"runewatt-test".to_string()));
    let lamp = h.find("switch", "zwavejs2mqtt_0xc7e1_5-37-0-currentValue");
    b.kick();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&lamp).state, "unavailable");
    b.publish("zwave/Living_Room/Lamp/switch_binary/endpoint_0/currentValue", r#"{"value":true}"#, true);
    h.advance(Duration::from_secs(16)).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&lamp).state, "on", "resubscribed and got the retained state");
}

#[test]
fn unsupported_template_warns_once() {
    let b = Broker::new();
    b.publish(
        "homeassistant/sensor/x/fancy/config",
        &json!({ "name": "Fancy", "uniq_id": "fancy", "stat_t": "x/fancy", "val_tpl": "{% for x in value_json.a %}{{ x }}{% endfor %}" })
            .to_string(),
        true,
    );
    let mut h = start(&b, json!({ "broker": BROKER }));
    assert!(h.attr(&h.find("sensor", "fancy"), "mqtt_template_errors")["value_template"].is_string());
    b.publish("x/fancy", r#"{"a":1}"#, false);
    b.publish("x/fancy", r#"{"a":0}"#, false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("sensor", "fancy")).state, "unknown");
    assert_eq!(h.host().logs.iter().filter(|(_, m)| m.contains("isn't supported")).count(), 1);
}

// Device-discovery assertions exclude the plugin's own diagnostic sensor.
fn discovered_ids(h: &Harness) -> Vec<String> {
    let connection = h.find("sensor", "__runewatt_mqtt_connection");
    h.entity_ids().into_iter().filter(|id| id != &connection).collect()
}

#[test]
fn setup_checks_live_ping_without_reconnecting_or_publishing_commands() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER}));
    let status = h.find("sensor", "__runewatt_mqtt_connection");
    assert_eq!(h.state(&status).state, "connected");
    let published = b.published();
    let clients = b.0.lock().unwrap().client_ids.clone();
    assert_eq!(h.call("mqtt_client.test_connection", &[], json!({})).unwrap(), Some(json!({"connected":true})));
    assert_eq!(h.state(&status).state, "connected");
    assert_eq!(b.published(), published);
    assert_eq!(b.0.lock().unwrap().client_ids, clients);
    b.0.lock().unwrap().omit_pingresp = true;
    assert!(h.call("mqtt_client.test_connection", &[], json!({})).is_err());
    assert_eq!(h.state(&status).state, "unavailable");
    b.0.lock().unwrap().omit_pingresp = false;
    h.call("mqtt_client.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&status).state, "connected");
}

#[test]
fn setup_authentication_failure_recovers_with_saved_credentials() {
    let b = Broker::with_credentials("user", "correct");
    let mut h = start(&b, json!({"broker":BROKER,"username":"user","password":"wrong"}));
    let status = h.find("sensor", "__runewatt_mqtt_connection");
    assert_eq!(h.state(&status).state, "needs_setup");
    assert!(h.call("mqtt_client.test_connection", &[], json!({})).is_err());
    assert_eq!(h.state(&status).state, "needs_setup");
    h.reconfigure(json!({"broker":BROKER,"username":"user","password":"correct"})).unwrap();
    h.call("mqtt_client.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&status).state, "connected");
}

#[test]
fn setup_waits_for_subscriptions_and_recovers_from_denial() {
    for missing in [false, true] {
        let b = Broker::new();
        b.0.lock().unwrap().omit_suback = missing;
        b.0.lock().unwrap().suback_code = if missing { 0 } else { 0x80 };
        let mut h = start(&b, json!({"broker":BROKER}));
        let status = h.find("sensor", "__runewatt_mqtt_connection");
        assert_ne!(h.state(&status).state, "connected");
        assert!(h.call("mqtt_client.test_connection", &[], json!({})).is_err());
        assert_eq!(h.state(&status).state, "unavailable");
        assert!(b.last_to("homeassistant/status").is_none());
        b.0.lock().unwrap().omit_suback = false;
        b.0.lock().unwrap().suback_code = 0;
        h.call("mqtt_client.test_connection", &[], json!({})).unwrap();
        assert_eq!(h.state(&status).state, "connected");
    }
}

#[test]
fn keepalive_requires_a_valid_reply_and_diagnostic_cannot_be_replaced() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER}));
    let status = h.find("sensor", "__runewatt_mqtt_connection");
    b.publish(
        "homeassistant/sensor/fake/config",
        r#"{"unique_id":"__runewatt_mqtt_connection","state_topic":"spoof"}"#,
        true,
    );
    tick(&mut h);
    b.publish("spoof", "connected", false);
    assert!(discovered_ids(&h).is_empty());
    b.0.lock().unwrap().omit_pingresp = true;
    h.advance(Duration::from_secs(40)).unwrap();
    assert_eq!(h.state(&status).state, "unavailable");
    b.0.lock().unwrap().omit_pingresp = false;
    h.call("mqtt_client.test_connection", &[], json!({})).unwrap();
    for bytes in [&[0xd1, 0][..], &[0xd0, 1, 0]] {
        b.send_raw(bytes);
        tick(&mut h);
        assert_eq!(h.state(&status).state, "unavailable");
        h.call("mqtt_client.test_connection", &[], json!({})).unwrap();
    }
}

#[test]
fn setup_rejects_malformed_or_out_of_order_connection_acknowledgments() {
    for bytes in [vec![0x21, 2, 0, 0], vec![0x20, 2, 1, 0], vec![0x20, 3, 0, 0, 0], vec![0x20, 2, 0, 6], vec![0xd0, 0]]
    {
        let b = Broker::new();
        b.0.lock().unwrap().connack = Some(bytes);
        let mut h = start(&b, json!({"broker":BROKER}));
        let status = h.find("sensor", "__runewatt_mqtt_connection");
        assert_eq!(h.state(&status).state, "unavailable");
        assert!(b.last_to("homeassistant/status").is_none());
        b.0.lock().unwrap().connack = None;
        h.call("mqtt_client.test_connection", &[], json!({})).unwrap();
        assert_eq!(h.state(&status).state, "connected");
    }
}

#[test]
fn setup_settles_subscriptions_created_by_discovery_during_the_ping() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER}));
    b.0.lock().unwrap().ping_messages.push((
        "homeassistant/sensor/new/config".into(),
        json!({"unique_id":"during-test","state_topic":"new/state","name":"New sensor"}).to_string(),
    ));
    h.call("mqtt_client.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&h.find("sensor", "__runewatt_mqtt_connection")).state, "connected");
    assert!(b.subscriptions().contains(&"new/state".to_string()));
    b.publish("new/state", "42", false);
    tick(&mut h);
    assert_eq!(h.state(&h.find("sensor", "during-test")).state, "42");
    assert_eq!(b.0.lock().unwrap().client_ids.len(), 1);
}

fn qos_publish(topic: &str, payload: &str, qos: u8, id: u16, duplicate: bool, retained: bool) -> Vec<u8> {
    let mut body = (topic.len() as u16).to_be_bytes().to_vec();
    body.extend(topic.as_bytes());
    if qos > 0 {
        body.extend(id.to_be_bytes());
    }
    body.extend(payload.as_bytes());
    let mut packet = vec![0x30 | qos << 1 | u8::from(duplicate) << 3 | u8::from(retained)];
    let mut len = body.len();
    loop {
        let mut byte = (len % 128) as u8;
        len /= 128;
        if len > 0 {
            byte |= 128;
        }
        packet.push(byte);
        if len == 0 {
            break;
        }
    }
    packet.extend(body);
    packet
}

fn ack_packets(b: &Broker, header: u8) -> Vec<Vec<u8>> {
    b.0.lock().unwrap().packets.iter().filter(|(h, _)| *h == header).map(|(_, body)| body.clone()).collect()
}

#[test]
fn qos_one_and_two_commands_wait_for_broker_acknowledgment() {
    for qos in [1, 2] {
        let b = Broker::new();
        b.0.lock().unwrap().grant_requested_qos = true;
        b.publish(
            "homeassistant/number/level/config",
            &json!({"uniq_id":"level","cmd_t":"level/set","stat_t":"level/state","optimistic":true,"qos":qos})
                .to_string(),
            true,
        );
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("number", "level");
        assert!(b.0.lock().unwrap().subscription_requests.contains(&("level/state".into(), qos)));
        h.call("number.set_value", &[&id], json!({"value":7})).unwrap();
        assert_eq!(h.state(&id).state, "7");
        assert_eq!(b.last_to("level/set").as_deref(), Some("7"));
        let publishes = ack_packets(&b, 0x30 | qos << 1);
        assert_eq!(publishes.len(), 1);
        let body = &publishes[0];
        let offset = 2 + u16::from_be_bytes([body[0], body[1]]) as usize;
        let packet_id = &body[offset..offset + 2];
        assert_ne!(packet_id, [0, 0]);
        if qos == 2 {
            assert_eq!(ack_packets(&b, 0x62), vec![packet_id.to_vec()]);
        }
    }
}

#[test]
fn qos_two_duplicate_publish_and_release_never_repeat_actions_but_ids_can_be_reused() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER,"trigger_topics":["button"]}));
    let first = qos_publish("button", "press", 2, 7, false, false);
    b.send_raw(&first[..4]);
    tick(&mut h);
    assert!(h.host().fired.is_empty());
    b.send_raw(&first[4..]);
    b.send_raw(&qos_publish("button", "press", 2, 7, true, false));
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 1);
    assert_eq!(h.host().fired[0].1["qos"], 2);
    assert_eq!(ack_packets(&b, 0x50), vec![vec![0, 7], vec![0, 7]]);
    b.send_raw(&[0x62, 2, 0, 7, 0x62, 2, 0, 7, 0x62, 2, 0, 99]);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 1);
    assert_eq!(ack_packets(&b, 0x70), vec![vec![0, 7], vec![0, 7], vec![0, 99]]);
    b.send_raw(&first);
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 2);
}

#[test]
fn qos_two_retained_history_stays_quiet_and_clean_reconnect_resets_packet_ids() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER,"trigger_topics":["button"]}));
    b.send_raw(&qos_publish("button", "old", 2, 9, false, true));
    tick(&mut h);
    assert!(h.host().fired.is_empty());
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    b.send_raw(&qos_publish("button", "new", 2, 9, false, false));
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 1);
    assert_eq!(h.host().fired[0].1["payload"], "new");
}

#[test]
fn qos_two_incomplete_deliveries_are_bounded() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER,"trigger_topics":["button"]}));
    for id in 1..=129 {
        b.send_raw(&qos_publish("button", "press", 2, id, false, false));
    }
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 128);
    assert_eq!(h.state(&h.find("sensor", "__runewatt_mqtt_connection")).state, "unavailable");
}

#[test]
fn qos_commands_are_not_retried_after_missing_or_wrong_acknowledgments() {
    for failure in ["puback", "pubrec", "pubcomp", "wrong"] {
        let b = Broker::new();
        {
            let mut state = b.0.lock().unwrap();
            state.omit_puback = failure == "puback";
            state.omit_pubrec = failure == "pubrec";
            state.omit_pubcomp = failure == "pubcomp";
            state.publish_ack_header = (failure == "wrong").then_some(0x40);
        }
        let qos = if failure == "puback" { 1 } else { 2 };
        b.publish(
            "homeassistant/number/level/config",
            &json!({"uniq_id":"level","cmd_t":"level/set","qos":qos}).to_string(),
            true,
        );
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("number", "level");
        assert!(h.call("number.set_value", &[&id], json!({"value":8})).is_err());
        assert_eq!(h.state(&id).state, "unavailable");
        h.advance(Duration::from_secs(17)).unwrap();
        tick(&mut h);
        assert_eq!(b.published().iter().filter(|(t, _)| t == "level/set").count(), 1, "{failure}");
    }
}

#[test]
fn duplicate_pubrec_repeats_only_pubrel_and_never_the_command() {
    let b = Broker::new();
    b.0.lock().unwrap().duplicate_pubrec = true;
    b.publish("homeassistant/button/test/config", r#"{"uniq_id":"test","cmd_t":"test/set","qos":2}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("button", "test");
    h.call("button.press", &[&id], json!({})).unwrap();
    assert_eq!(ack_packets(&b, 0x62).len(), 2);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "test/set").count(), 1);
}

#[test]
fn shared_subscription_qos_tracks_the_highest_consumer_and_downgrades_after_removal() {
    let b = Broker::new();
    b.0.lock().unwrap().grant_requested_qos = true;
    let one = "homeassistant/sensor/one/config";
    let two = "homeassistant/sensor/two/config";
    b.publish(one, r#"{"uniq_id":"one","stat_t":"shared","qos":1}"#, true);
    b.publish(two, r#"{"uniq_id":"two","stat_t":"shared","qos":2}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let last = || b.0.lock().unwrap().subscription_requests.iter().rev().find(|(t, _)| t == "shared").cloned();
    assert_eq!(last(), Some(("shared".into(), 2)));
    b.publish(two, "", true);
    tick(&mut h);
    assert_eq!(last(), Some(("shared".into(), 1)));
    b.publish(one, "", true);
    tick(&mut h);
    assert!(!b.subscriptions().contains(&"shared".into()));
}

#[test]
fn invalid_qos_preserves_discovery_and_command_ack_can_process_entity_removal() {
    let b = Broker::new();
    let topic = "homeassistant/number/level/config";
    let mut cfg = json!({"uniq_id":"level","cmd_t":"level/set","qos":2});
    b.publish(topic, &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("number", "level");
    for invalid in [json!(3), json!(-1), json!(1.5), json!("2"), Value::Null] {
        cfg["qos"] = invalid;
        b.publish(topic, &cfg.to_string(), true);
        tick(&mut h);
        assert_eq!(h.find("number", "level"), id);
    }
    b.respond(move |t, _| if t == "level/set" { vec![(topic.into(), String::new())] } else { vec![] });
    h.call("number.set_value", &[&id], json!({"value":8})).unwrap();
    assert!(!h.entity_ids().contains(&id));
    assert_eq!(ack_packets(&b, 0x34).len(), 1, "invalid configs did not replace QoS 2");
}

#[test]
fn malformed_qos_acknowledgments_disconnect_without_crashing() {
    for bytes in [
        vec![0x61, 2, 0, 1],
        vec![0x62, 2, 0, 0],
        vec![0x50, 3, 0, 1, 0],
        vec![0x71, 2, 0, 1],
        qos_publish("button", "bad", 0, 0, true, false),
    ] {
        let b = Broker::new();
        let mut h = start(&b, json!({"broker":BROKER}));
        b.send_raw(&bytes);
        tick(&mut h);
        assert_eq!(h.state(&h.find("sensor", "__runewatt_mqtt_connection")).state, "unavailable");
    }
}

#[test]
fn device_envelope_qos_is_inherited_overridden_and_validated_before_updates() {
    let b = Broker::new();
    b.0.lock().unwrap().grant_requested_qos = true;
    let mut cfg = json!({"device":{"identifiers":["remote"]},"origin":{"name":"fixture"},"qos":2,"components":{
        "temperature":{"platform":"sensor","unique_id":"temp","state_topic":"remote/temp"},
        "action":{"platform":"device_automation","automation_type":"trigger","topic":"remote/action","type":"action","subtype":"press","qos":1}
    }});
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    {
        let state = b.0.lock().unwrap();
        assert!(state.subscription_requests.contains(&("remote/temp".into(), 2)));
        assert!(state.subscription_requests.contains(&("remote/action".into(), 1)));
    }
    cfg["components"]["action"]["qos"] = json!(3);
    cfg["components"]["temperature"]["state_topic"] = json!("bad/state");
    b.publish(DEVICE_CONFIG, &cfg.to_string(), true);
    tick(&mut h);
    assert!(!b.subscriptions().contains(&"bad/state".into()));
    b.send_raw(&qos_publish("remote/temp", "21", 2, 1, false, false));
    b.send_raw(&qos_publish("remote/action", "click", 1, 2, false, false));
    b.send_raw(&qos_publish("remote/action", "click", 1, 2, true, false));
    tick(&mut h);
    assert_eq!(h.state(&h.find("sensor", "temp")).state, "21");
    assert_eq!(h.host().fired.len(), 2, "QoS 1 remains at-least-once delivery");
    assert_eq!(ack_packets(&b, 0x40), vec![vec![0, 2], vec![0, 2]]);
}

#[test]
fn invalid_command_topic_is_rejected_without_sending_or_losing_the_connection() {
    let b = Broker::new();
    b.publish("homeassistant/button/test/config", r#"{"uniq_id":"test","cmd_t":"bad/#","qos":2}"#, true);
    let h = start(&b, json!({"broker":BROKER}));
    assert!(!h.host().entities.values().any(|e| e.domain == "button"));
    assert!(b.last_to("bad/#").is_none());
    assert_eq!(h.state(&h.find("sensor", "__runewatt_mqtt_connection")).state, "connected");
}

#[test]
fn native_subscription_levels_merge_with_scripts_discovery_and_manual_topics() {
    let b = Broker::new();
    b.0.lock().unwrap().grant_requested_qos = true;
    let mut h = start(&b, json!({"broker":BROKER,"trigger_topics":["shared"]}));
    let send = |h: &mut Harness, source: &str, qos: u8| {
        h.event("runewatt_mqtt_topics", json!({"source":source,"topics":["shared"],"subscriptions":{"shared":qos}}))
            .unwrap()
    };
    let level = || b.0.lock().unwrap().subscription_requests.iter().rev().find(|(t, _)| t == "shared").unwrap().1;
    send(&mut h, "automation", 1);
    tick(&mut h);
    assert_eq!(level(), 1);
    send(&mut h, "script", 2);
    tick(&mut h);
    assert_eq!(level(), 2);
    send(&mut h, "automation", 0);
    tick(&mut h);
    assert_eq!(level(), 2);
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(level(), 2, "reconnect preserves requested levels");
    h.event("runewatt_mqtt_topics", json!({"source":"script","topics":[],"subscriptions":{}})).unwrap();
    tick(&mut h);
    assert_eq!(level(), 0);
    b.publish("homeassistant/sensor/shared/config", r#"{"uniq_id":"shared","stat_t":"shared","qos":2}"#, true);
    tick(&mut h);
    assert_eq!(level(), 2);
    h.event("runewatt_mqtt_topics", json!({"source":"automation","topics":[],"subscriptions":{}})).unwrap();
    tick(&mut h);
    assert_eq!(level(), 2, "discovery still requires the topic");
    b.publish("homeassistant/sensor/shared/config", "", true);
    tick(&mut h);
    assert_eq!(level(), 0, "the manual topic remains at its default level");
}

#[test]
fn invalid_native_qos_snapshots_preserve_the_last_working_subscription() {
    let b = Broker::new();
    b.0.lock().unwrap().grant_requested_qos = true;
    let mut h = start(&b, json!({"broker":BROKER}));
    h.event("runewatt_mqtt_topics", json!({"source":"automation","topics":["button"],"subscriptions":{"button":2}}))
        .unwrap();
    tick(&mut h);
    let before = b.0.lock().unwrap().subscription_requests.clone();
    for bad in [
        json!({"button":3}),
        json!({"button":-1}),
        json!({"button":1.5}),
        json!({"button":"2"}),
        json!({"button":null}),
        json!({"different":2}),
        json!({}),
        json!([]),
        Value::Null,
    ] {
        assert!(
            h.event("runewatt_mqtt_topics", json!({"source":"automation","topics":["button"],"subscriptions":bad}))
                .is_err()
        );
    }
    assert_eq!(b.0.lock().unwrap().subscription_requests, before);
    b.send_raw(&qos_publish("button", "click", 2, 8, false, false));
    b.send_raw(&qos_publish("button", "click", 2, 8, true, false));
    tick(&mut h);
    assert_eq!(h.host().fired.len(), 1);
    assert_eq!(h.host().fired[0].1["qos"], 2);
    // An older host's topic-only snapshot still means QoS 0.
    h.event("runewatt_mqtt_topics", json!({"source":"automation","topics":["button"]})).unwrap();
    tick(&mut h);
    assert_eq!(b.0.lock().unwrap().subscription_requests.last(), Some(&("button".into(), 0)));
}
