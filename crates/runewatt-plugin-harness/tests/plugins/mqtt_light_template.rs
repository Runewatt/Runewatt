use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"schema":"template","uniq_id":"template","cmd_t":"lamp/set","stat_t":"lamp/state",
        "stat_tpl":"{{ value_json.power }}","bri_tpl":"{{ value_json.level }}",
        "r_tpl":"{{ value_json.r }}","g_tpl":"{{ value_json.g }}","b_tpl":"{{ value_json.b }}",
        "clr_temp_tpl":"{{ value_json.temp }}","fx_tpl":"{{ value_json.effect }}","fx_list":["steady","pulse"],
        "cmd_on_tpl":"{\"on\":{{ state | tojson }}{% if brightness is defined %},\"level\":{{ brightness }}{% endif %}{% if red is defined %},\"r\":{{ red }},\"g\":{{ green }},\"b\":{{ blue }},\"h\":{{ hue }},\"s\":{{ sat }}{% endif %}{% if color_temp is defined %},\"temp\":{{ color_temp }}{% endif %}{% if effect is defined %},\"effect\":{{ effect | tojson }}{% endif %}{% if flash is defined %},\"flash\":{{ flash | tojson }}{% endif %}{% if transition is defined %},\"fade\":{{ transition }}{% endif %}}",
        "cmd_off_tpl":"{\"on\":{{ state | tojson }}{% if transition is defined %},\"fade\":{{ transition }}{% endif %}}"})
}
fn discover(b: &Broker, cfg: &Value) {
    b.publish("homeassistant/light/template/config", &cfg.to_string(), true);
}
fn sent(b: &Broker) -> Value {
    serde_json::from_str(&b.last_to("lamp/set").unwrap()).unwrap()
}

#[test]
fn template_reports_commands_and_independent_invalid_fields() {
    let b = Broker::new();
    discover(&b, &config());
    b.publish("lamp/state", r#"{"power":"on","level":100,"r":255,"g":0,"b":0,"effect":"steady"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "template");
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "supported_color_modes"), json!(["color_temp", "rgb"]));
    assert_eq!(h.attr(&id, "rgb_color"), json!([255, 0, 0]));
    assert_eq!(h.attr(&id, "brightness"), 100);
    assert_eq!(h.attr(&id, "mqtt_template_errors"), Value::Null);
    b.publish("lamp/state", r#"{"power":"bad","level":70,"r":900,"g":0,"b":0,"effect":"bogus"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "brightness"), 70);
    assert_eq!(h.attr(&id, "rgb_color"), json!([255, 0, 0]));
    assert_eq!(h.attr(&id, "effect"), "steady");
    h.call(
        "light.turn_on",
        &[&id],
        json!({"hs_color":[120,100],"brightness_pct":50,"effect":"pulse","flash":"short","transition":1.5}),
    )
    .unwrap();
    assert_eq!(
        sent(&b),
        json!({"on":true,"level":128,"r":0,"g":255,"b":0,"h":120,"s":100,"effect":"pulse","flash":"short","fade":1.5})
    );
    assert_eq!(h.attr(&id, "brightness"), 70, "commands wait for reports");
    h.call("light.turn_on", &[&id], json!({"color_temp_kelvin":4000})).unwrap();
    assert_eq!(sent(&b), json!({"on":true,"temp":250}));
    h.call("light.turn_off", &[&id], json!({"transition":2})).unwrap();
    assert_eq!(sent(&b), json!({"on":false,"fade":2}));
    h.call("light.turn_on", &[&id], json!({"brightness":0})).unwrap();
    assert_eq!(sent(&b), json!({"on":false}));
    b.publish("lamp/state", r#"{"power":"on","level":0,"temp":300,"r":"None","g":"None","b":"None"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "brightness"), 70, "zero report does not erase brightness");
    assert_eq!(h.attr(&id, "color_temp_kelvin"), 3333);
    assert_eq!(h.attr(&id, "rgb_color"), Value::Null);
    assert_eq!(h.attr(&id, "color_mode"), "color_temp");
    b.publish("lamp/state", r#"{"r":0,"g":255,"b":0}"#, false);
    tick(&mut h);
    b.publish("lamp/state", r#"{"temp":"None","level":1.5}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "color_mode"), "rgb");
    assert_eq!(h.attr(&id, "color_temp_kelvin"), Value::Null);
    assert_eq!(h.attr(&id, "brightness"), 70);
    b.publish("lamp/state", r#"{"power":"None","temp":"None"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
}

#[test]
fn template_optimism_intensity_scaling_and_qos_retention() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut cfg = config();
        cfg.as_object_mut().unwrap().remove("stat_tpl");
        cfg.as_object_mut().unwrap().remove("bri_tpl");
        cfg["qos"] = json!(qos);
        cfg["ret"] = json!(true);
        discover(&b, &cfg);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("light", "template");
        assert_eq!(h.attr(&id, "assumed_state"), true, "missing state template implies optimism");
        h.call("light.turn_on", &[&id], json!({"rgb_color":[255,0,0],"brightness":128})).unwrap();
        assert_eq!(sent(&b), json!({"on":true,"level":128,"r":128,"g":0,"b":0,"h":0,"s":100}));
        assert_eq!(h.state(&id).state, "on");
        assert_eq!(h.attr(&id, "brightness"), 128);
        h.call("light.turn_on", &[&id], json!({"brightness":64})).unwrap();
        assert_eq!(sent(&b)["r"], 64);
        b.publish("lamp/state", r#"{"r":128,"g":64,"b":0}"#, false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "rgb_color"), json!([255, 128, 0]));
        h.call("light.turn_on", &[&id], json!({"brightness":64})).unwrap();
        assert_eq!(sent(&b)["r"], 64);
        assert_eq!(sent(&b)["g"], 32);
        assert!(b.0.lock().unwrap().retained.contains_key("lamp/set"));
        assert!(b.0.lock().unwrap().packets.iter().any(|(header, _)| *header == (0x31 | (qos << 1))));
    }
}

#[test]
fn template_preflight_blocks_invalid_batches_and_missing_variables() {
    let b = Broker::new();
    let mut cfg = config();
    discover(&b, &cfg);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "template");
    let before = b.published().len();
    for data in [
        json!({"rgb_color":[-1,0,0]}),
        json!({"hs_color":[361,0]}),
        json!({"hs_color":[120,100],"rgb_color":[0,255,0]}),
        json!({"brightness":256}),
        json!({"effect":"bogus"}),
        json!({"color_temp_kelvin":1}),
        json!({"transition":-1}),
        json!({"flash":"forever"}),
        json!({"xy_color":[0.1,0.2]}),
        json!({"white":10}),
    ] {
        assert!(h.call("light.turn_on", &[&id], data).is_err());
    }
    assert!(h.call("light.turn_off", &[&id], json!({"flash":"short"})).is_err());
    assert_eq!(b.published().len(), before);
    cfg["cmd_on_tpl"] = json!("{{ brightness }}");
    discover(&b, &cfg);
    tick(&mut h);
    let before = b.published().len();
    assert!(h.call("light.turn_on", &[&id], json!({})).is_err());
    assert_eq!(b.published().len(), before);
    cfg["uniq_id"] = json!("second");
    b.publish("homeassistant/light/second/config", &cfg.to_string(), true);
    tick(&mut h);
    let other = h.find("light", "second");
    cfg["uniq_id"] = json!("template");
    cfg["cmd_on_tpl"] = json!("ON");
    discover(&b, &cfg);
    tick(&mut h);
    let before = b.published().len();
    assert!(h.call("light.turn_on", &[&id, &other], json!({})).is_err());
    assert_eq!(b.published().len(), before, "all targets are planned before publishing");
    cfg["cmd_on_tpl"] = json!("{{ unsupported() }}");
    discover(&b, &cfg);
    tick(&mut h);
    assert!(h.attr(&id, "mqtt_template_errors").get("command_on_template").is_some());
    assert!(h.call("light.turn_on", &[&id], json!({})).is_err());
}

#[test]
fn template_discovery_edits_envelopes_and_reconnect() {
    let b = Broker::new();
    let mut cfg = config();
    cfg["p"] = json!("light");
    let envelope = json!({"dev":{"ids":["fixture"]},"o":{"name":"fixture"},"cmps":{"lamp":cfg.clone()}});
    b.publish("homeassistant/device/fixture/config", &envelope.to_string(), true);
    b.publish("lamp/state", r#"{"power":"on","level":50}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "template");
    assert_eq!(h.attr(&id, "brightness"), 50);
    for key in ["cmd_on_tpl", "cmd_off_tpl", "r_tpl", "g_tpl", "b_tpl"] {
        let mut invalid = envelope.clone();
        invalid["cmps"]["lamp"][key] = Value::Null;
        b.publish("homeassistant/device/fixture/config", &invalid.to_string(), true);
        tick(&mut h);
        assert_eq!(h.attr(&id, "brightness"), 50, "invalid edit keeps working discovery");
    }
    cfg["stat_t"] = json!("new/state");
    cfg["clr_temp_k"] = json!(true);
    let envelope = json!({"dev":{"ids":["fixture"]},"o":{"name":"fixture"},"cmps":{"lamp":cfg}});
    b.publish("homeassistant/device/fixture/config", &envelope.to_string(), true);
    tick(&mut h);
    b.publish("lamp/state", r#"{"power":"on","level":99}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("new/state", r#"{"power":"on","temp":4000}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "color_temp_kelvin"), 4000);
    h.call("light.turn_on", &[&id], json!({"color_temp_kelvin":3000})).unwrap();
    assert_eq!(sent(&b)["temp"], 3000);
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "color_temp_kelvin"), Value::Null);
    b.publish("homeassistant/device/fixture/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}

#[test]
fn template_reports_during_acknowledgment_override_optimism_and_failure_never_retries() {
    let b = Broker::new();
    let mut cfg = config();
    cfg["opt"] = json!(true);
    cfg["qos"] = json!(1);
    discover(&b, &cfg);
    b.respond(|t, _| {
        if t == "lamp/set" {
            vec![("lamp/state".into(), r#"{"power":"on","level":10,"r":0,"g":0,"b":255}"#.into())]
        } else {
            vec![]
        }
    });
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "template");
    h.call("light.turn_on", &[&id], json!({"brightness":200,"rgb_color":[255,0,0]})).unwrap();
    assert_eq!(h.attr(&id, "brightness"), 10);
    assert_eq!(h.attr(&id, "rgb_color"), json!([0, 0, 255]));
    b.0.lock().unwrap().omit_puback = true;
    let before = b.published().iter().filter(|(t, _)| t == "lamp/set").count();
    assert!(h.call("light.turn_on", &[&id], json!({"brightness":100})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(b.published().iter().filter(|(t, _)| t == "lamp/set").count(), before + 1);
}

#[test]
fn template_capabilities_ignore_other_schemas_and_incomplete_rgb_sets() {
    let b = Broker::new();
    let mut cfg = config();
    for key in ["stat_t", "g_tpl", "clr_temp_tpl", "fx_list"] {
        cfg.as_object_mut().unwrap().remove(key);
    }
    cfg["supported_color_modes"] = json!(["rgbww"]);
    cfg["brightness_command_topic"] = json!("unused/set");
    cfg["brightness_scale"] = json!(100);
    discover(&b, &cfg);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "template");
    assert_eq!(h.attr(&id, "supported_color_modes"), json!(["brightness"]));
    assert_eq!(h.attr(&id, "assumed_state"), true);
    assert!(h.call("light.turn_on", &[&id], json!({"rgb_color":[255,0,0]})).is_err());
    assert!(h.call("light.turn_on", &[&id], json!({"effect":"pulse"})).is_err());
    h.call("light.turn_on", &[&id], json!({"brightness":100})).unwrap();
    assert_eq!(sent(&b), json!({"on":true,"level":100}));
    assert_eq!(h.attr(&id, "brightness"), 100);
    assert_eq!(h.state(&id).state, "on");
    assert!(b.last_to("unused/set").is_none());
}
