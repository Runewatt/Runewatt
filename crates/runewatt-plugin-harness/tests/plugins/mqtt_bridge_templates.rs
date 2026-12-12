//! Upstream-derived fixtures, not captures from the user's devices.
//! Z-Wave JS UI Gateway.ts d5b53c5f2e9b1619d63c2613b65f1ff8787c61d3,
//! configurations.ts 543e5358ca3344a4388f5f31a926b0d31086573e;
//! Zigbee2MQTT homeassistant.ts 0852afd77d583e54ec673430ec275b438de8624a.
use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn availability() -> Value {
    json!([
        {"topic":"zwave/node/status", "payload_available":"true", "payload_not_available":"false",
            "value_template":"{{'true' if value_json.value else 'false'}}"},
        {"topic":"zwave/gateway/status", "value_template":"{{'online' if value_json.value else 'offline'}}"}
    ])
}
fn announce(b: &Broker, domain: &str, mut c: Value) {
    c["uniq_id"] = json!(domain);
    b.publish(&format!("homeassistant/{domain}/nodeID_8/example/config"), &c.to_string(), true);
}
#[test]
fn zwave_inline_availability_gates_number_and_switch_state() {
    let b = Broker::new();
    for domain in ["number", "switch"] {
        announce(
            &b,
            domain,
            json!({"stat_t":format!("{domain}/state"),"cmd_t":format!("{domain}/set"),
            "val_tpl":"{{ value_json.value }}", "availability":availability(),"availability_mode":"all"}),
        );
    }
    let mut h = start(&b, json!({"broker":BROKER}));
    let ids = [h.find("number", "number"), h.find("switch", "switch")];
    b.publish("number/state", r#"{"value":25}"#, true);
    b.publish("switch/state", r#"{"value":"ON"}"#, true);
    for id in &ids {
        assert_eq!(h.attr(id, "mqtt_template_errors"), Value::Null);
    }
    b.publish("zwave/node/status", r#"{"value":true}"#, true);
    tick(&mut h);
    for id in &ids {
        assert_eq!(h.state(id).state, "unavailable");
    }
    b.publish("zwave/gateway/status", r#"{"value":true}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&ids[0]).state, "25");
    assert_eq!(h.state(&ids[1]).state, "on");
    h.call("number.set_value", &[&ids[0]], json!({"value":30})).unwrap();
    assert_eq!(b.last_to("number/set").as_deref(), Some("30"));
    b.publish("zwave/node/status", r#"{"value":false}"#, true);
    tick(&mut h);
    for id in &ids {
        assert_eq!(h.state(id).state, "unavailable");
    }
    assert!(b.last_to("switch/set").is_none());
    b.publish("zwave/node/status", r#"{"value":true}"#, true);
    tick(&mut h);
    b.kick();
    tick(&mut h);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&ids[0]).state, "25");
    assert_eq!(h.state(&ids[1]).state, "on");
}
#[test]
fn zwave_rgb_dimmer_accepts_basic_mode_hints_and_serializes_color_commands() {
    let b = Broker::new();
    let mut cfg = json!({"state_topic":"brightness/state", "command_topic":"brightness/set",
        "brightness_state_topic":"brightness/state", "brightness_command_topic":"brightness/set", "brightness_scale":99,
        "state_value_template":"{{ \"OFF\" if value_json.value == 0 else \"ON\" }}",
        "brightness_value_template":"{{ value_json.value }}", "on_command_type":"brightness",
        "supported_color_modes":["rgb","brightness"], "rgb_state_topic":"rgb/state", "rgb_command_topic":"rgb/set",
        "rgb_command_template":"{{ {'red': red, 'green': green, 'blue': blue}|to_json }}",
        "rgb_value_template":"{{ value_json.value.red }},{{ value_json.value.green }},{{ value_json.value.blue }}",
        "availability":availability(), "availability_mode":"all"});
    announce(&b, "light", cfg.clone());
    b.publish("zwave/node/status", r#"{"value":true}"#, true);
    b.publish("zwave/gateway/status", r#"{"value":true}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "light");
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
    assert_eq!(h.attr(&id, "supported_color_modes"), json!(["rgb"]));
    b.publish("brightness/state", r#"{"value":0}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    b.publish("brightness/state", r#"{"value":99}"#, true);
    b.publish("rgb/state", r#"{"value":{"red":255,"green":0,"blue":128}}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "brightness"), 255);
    h.call("light.turn_on", &[&id], json!({"rgb_color":[0,255,128],"brightness":128})).unwrap();
    let color: Value = serde_json::from_str(&b.last_to("rgb/set").unwrap()).unwrap();
    assert_eq!(color["red"].as_f64(), Some(0.0));
    assert_eq!(color["green"].as_f64(), Some(255.0));
    assert_eq!(color["blue"].as_f64(), Some(128.0));
    assert_eq!(b.last_to("brightness/set").as_deref(), Some("50"));
    // A malformed command expression remains visible and must never fall back to raw channels.
    cfg["rgb_command_template"] = json!("{{ {'red': unsupported()} | to_json }}");
    announce(&b, "light", cfg);
    tick(&mut h);
    assert!(h.attr(&id, "mqtt_template_errors")["rgb_command_template"].is_string());
    let before = b.published().len();
    assert!(h.call("light.turn_on", &[&id], json!({"rgb_color":[255,0,0]})).is_err());
    assert_eq!(b.published().len(), before);
}
#[test]
fn conditional_comparisons_filters_and_objects_parse_all_branches_and_only_evaluate_the_selected_one() {
    let b = Broker::new();
    let mut h = start(&b, json!({"broker":BROKER}));
    for (template, payload, expected) in [
        (r#"{{ "ON" if value_json.value | string | lower == "true" else "OFF" }}"#, r#"{"value":true}"#, "ON"),
        (r#"{{ "ON" if value_json.value | string | lower == "true" else "OFF" }}"#, r#"{"value":false}"#, "OFF"),
        (r#"{{ value_json.missing if false else 'fallback' }}"#, "{}", "fallback"),
        (r#"{{ 'same' if value_json.value == 0 else 'different' }}"#, r#"{"value":0.0}"#, "same"),
        (
            r#"{{ 'same' if value_json.value == 9007199254740992 else 'different' }}"#,
            r#"{"value":9007199254740993}"#,
            "different",
        ),
        (
            r#"{{ 'same' if value_json.value == 9007199254740992.0 else 'different' }}"#,
            r#"{"value":9007199254740993}"#,
            "different",
        ),
        (r#"{{ 'yes' if value_json.value != 0 else 'no' }}"#, r#"{"value":42}"#, "yes"),
        (r#"{% if value | float %}ON{% else %}OFF{% endif %}"#, "0", "OFF"),
        (
            r#"{{ {'value': value_json.value, 'label': 'a|b,}: if else'}|to_json }}"#,
            r#"{"value":true}"#,
            r#"{"label":"a|b,}: if else","value":true}"#,
        ),
        (r#"{{ 'a' if false else 'b' if true else 'c' }}"#, "{}", "b"),
    ] {
        announce(&b, "sensor", json!({"stat_t":"sensor/state","val_tpl":template}));
        tick(&mut h);
        let id = h.find("sensor", "sensor");
        assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null, "{template}");
        b.publish("sensor/state", payload, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, expected, "{template}");
    }
    for template in [
        "{{ 'safe' if true else unsupported() }}".to_string(),
        "{{ {'same': 1, 'same': 2} }}".into(),
        "{{ 'yes' if true }}".into(),
        format!("{{{{ {}'end' }}}}", "'yes' if false else ".repeat(10)),
        format!("{{{{ {{{}}} | to_json }}}}", (0..33).map(|i| format!("'k{i}':{i}")).collect::<Vec<_>>().join(",")),
        "{{ now().strftime(value) }}".into(),
        "{{ now().strftime('%Q') }}".into(),
    ] {
        announce(&b, "sensor", json!({"stat_t":"sensor/state","val_tpl":template}));
        tick(&mut h);
        assert!(
            h.attr(&h.find("sensor", "sensor"), "mqtt_template_errors")["value_template"].is_string(),
            "{template}"
        );
    }
}
#[test]
fn zigbee_network_map_clock_uses_home_timezone_and_keeps_attributes() {
    let b = Broker::new();
    announce(
        &b,
        "sensor",
        json!({"stat_t":"zigbee2mqtt/bridge/response/networkmap",
        "value_template":"{{ now().strftime('%Y-%m-%d %H:%M:%S') }}",
        "json_attributes_topic":"zigbee2mqtt/bridge/response/networkmap",
        "json_attributes_template":"{{ value_json.data.value | tojson }}"}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    h.host_mut().locale.time_zone = "America/New_York".into();
    let id = h.find("sensor", "sensor");
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
    b.publish("zigbee2mqtt/bridge/response/networkmap", r#"{"data":{"value":{"nodes":[1,2],"links":[]}}}"#, false);
    tick(&mut h);
    // Harness starts on January 1, when New York is UTC-5.
    let now = chrono::DateTime::from_timestamp_millis(h.host().now() as i64).unwrap();
    assert_eq!(
        h.state(&id).state,
        now.with_timezone(&chrono::FixedOffset::west_opt(5 * 3600).unwrap()).format("%Y-%m-%d %H:%M:%S").to_string()
    );
    assert_eq!(h.attr(&id, "nodes"), json!([1, 2]));
    let before = h.state(&id).state.clone();
    tick(&mut h);
    assert_eq!(h.state(&id).state, before, "clock templates only update on reports");
    h.host_mut().locale.time_zone = "Asia/Tokyo".into();
    b.publish("zigbee2mqtt/bridge/response/networkmap", r#"{"data":{"value":{"nodes":[]}}}"#, false);
    tick(&mut h);
    let now = chrono::DateTime::from_timestamp_millis(h.host().now() as i64).unwrap();
    assert_eq!(
        h.state(&id).state,
        now.with_timezone(&chrono::FixedOffset::east_opt(9 * 3600).unwrap()).format("%Y-%m-%d %H:%M:%S").to_string()
    );
    // Chrono accepts this parsing-only directive; formatting must fail without panicking.
    announce(&b, "sensor", json!({"stat_t":"clock","val_tpl":"{{ now().strftime('%#z') }}"}));
    tick(&mut h);
    b.publish("clock", "x", false);
    tick(&mut h);
    assert!(h.crashed.is_none());
}
