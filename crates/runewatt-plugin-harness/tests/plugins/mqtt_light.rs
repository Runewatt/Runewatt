use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn discover(b: &Broker, id: &str, cfg: Value) {
    let mut cfg = cfg;
    cfg["unique_id"] = json!(id);
    b.publish(&format!("homeassistant/light/{id}/config"), &cfg.to_string(), true);
}
fn json_light(mode: &str) -> Value {
    json!({"schema":"json","command_topic":format!("{mode}/set"),"state_topic":format!("{mode}/state"),"supported_color_modes":[mode],"brightness":true})
}
fn command(b: &Broker, topic: &str) -> Value {
    serde_json::from_str(&b.last_to(topic).unwrap()).unwrap()
}

#[test]
fn json_color_modes_round_trip_partial_reports_and_commands() {
    let b = Broker::new();
    let modes = [
        ("rgb", json!({"r":255,"g":64,"b":0}), json!([255, 64, 0])),
        ("rgbw", json!({"r":255,"g":64,"b":0,"w":32}), json!([255, 64, 0, 32])),
        ("rgbww", json!({"r":255,"g":64,"b":0,"c":32,"w":16}), json!([255, 64, 0, 32, 16])),
        ("hs", json!({"h":120.5,"s":75.5}), json!([120.5, 75.5])),
        ("xy", json!({"x":0.25,"y":0.35}), json!([0.25, 0.35])),
    ];
    for (mode, color, _) in &modes {
        discover(&b, mode, json_light(mode));
        b.publish(
            &format!("{mode}/state"),
            &json!({"state":"ON","color_mode":mode,"color":color,"brightness":150}).to_string(),
            true,
        );
    }
    let mut h = start(&b, json!({"broker":BROKER}));
    for (mode, color, channels) in modes {
        let id = h.find("light", mode);
        assert_eq!(h.attr(&id, "supported_color_modes"), json!([mode]));
        assert_eq!(h.attr(&id, "color_mode"), mode);
        assert_eq!(h.attr(&id, &format!("{mode}_color")), channels);
        assert_eq!(h.attr(&id, "brightness"), 150);
        b.publish(&format!("{mode}/state"), r#"{"brightness":80}"#, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "on");
        assert_eq!(h.attr(&id, &format!("{mode}_color")), channels);
        let data = json!({format!("{mode}_color"):channels,"brightness_pct":50,"transition":1.5});
        h.call("light.turn_on", &[&id], data).unwrap();
        assert_eq!(
            command(&b, &format!("{mode}/set")),
            json!({"state":"ON","color":color,"brightness":128,"transition":1.5})
        );
        // Acknowledgment alone never claims device state when state_topic exists.
        assert_eq!(h.attr(&id, "brightness"), 80);
        let before = h.state(&id).attributes.clone();
        for bad in [
            r#"{"state":"OFF","color_mode":"bogus"}"#,
            r#"{"color":{"r":-1,"g":0,"b":0}}"#,
            r#"{"brightness":null}"#,
            r#"{"state":"definitely"}"#,
        ] {
            b.publish(&format!("{mode}/state"), bad, false);
            tick(&mut h);
            assert_eq!(h.state(&id).state, "on");
            assert_eq!(h.state(&id).attributes, before);
        }
    }
}

#[test]
fn basic_color_topics_templates_ordering_and_mode_reports() {
    let b = Broker::new();
    let mut cfg = json!({"cmd_t":"lamp/power","stat_t":"lamp/state","bri_cmd_t":"lamp/brightness","bri_stat_t":"lamp/bri",
        "rgb_cmd_t":"lamp/rgb","rgb_stat_t":"lamp/rgb_state","rgb_cmd_tpl":"{{ red }},{{ green }},{{ blue }}",
        "rgbw_cmd_t":"lamp/rgbw","rgbw_stat_t":"lamp/rgbw_state","rgbw_cmd_tpl":"{{ red }},{{ green }},{{ blue }},{{ white }}",
        "rgbww_cmd_t":"lamp/rgbww","rgbww_stat_t":"lamp/rgbww_state","rgbww_cmd_tpl":"{{ red }},{{ green }},{{ blue }},{{ cold_white }},{{ warm_white }}",
        "hs_cmd_t":"lamp/hs","hs_stat_t":"lamp/hs_state","hs_cmd_tpl":"{{ hue }},{{ sat }}",
        "xy_cmd_t":"lamp/xy","xy_stat_t":"lamp/xy_state","xy_cmd_tpl":"{{ x }},{{ y }}"});
    discover(&b, "basic", cfg.clone());
    b.publish("lamp/state", "ON", true);
    b.publish("lamp/bri", "100", true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "basic");
    for (mode, raw, channels) in [
        ("rgb", "255,40,0", json!([255, 40, 0])),
        ("rgbw", "255,40,0,60", json!([255, 40, 0, 60])),
        ("rgbww", "255,40,0,60,20", json!([255, 40, 0, 60, 20])),
        ("hs", "120.5,75.5", json!([120.5, 75.5])),
        ("xy", "0.25,0.35", json!([0.25, 0.35])),
    ] {
        b.publish(&format!("lamp/{mode}_state"), raw, false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "color_mode"), mode);
        assert_eq!(h.attr(&id, &format!("{mode}_color")), channels);
        let before = b.published().len();
        h.call("light.turn_on", &[&id], json!({format!("{mode}_color"):channels})).unwrap();
        assert_eq!(
            &b.published()[before..],
            &[(format!("lamp/{mode}"), raw.into()), ("lamp/power".into(), "ON".into())]
        );
    }
    cfg["on_cmd_type"] = json!("first");
    cfg["clr_mode_stat_t"] = json!("lamp/mode");
    discover(&b, "basic", cfg);
    tick(&mut h);
    b.publish("lamp/state", "ON", false);
    b.publish("lamp/mode", "hs", false);
    b.publish("lamp/rgb_state", "255,20,30", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "color_mode"), "hs");
    let before = b.published().len();
    h.call("light.turn_on", &[&id], json!({"rgb_color":[10,20,30]})).unwrap();
    assert_eq!(&b.published()[before..], &[("lamp/power".into(), "ON".into()), ("lamp/rgb".into(), "10,20,30".into())]);
}

#[test]
fn intensity_only_lights_scale_channels_and_optimism_follows_the_available_reports() {
    let b = Broker::new();
    discover(
        &b,
        "dim",
        json!({"command_topic":"dim/power","state_topic":"dim/state","rgb_command_topic":"dim/color","rgb_state_topic":"dim/color_state"}),
    );
    b.publish("dim/state", "ON", true);
    b.publish("dim/color_state", "128,64,0", true);
    discover(
        &b,
        "optimistic",
        json!({"schema":"json","command_topic":"optimistic/set","supported_color_modes":["rgb"],"brightness":false}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "dim");
    assert_eq!(h.attr(&id, "brightness"), 128);
    assert_eq!(h.attr(&id, "rgb_color"), json!([255, 128, 0]));
    h.call("light.turn_on", &[&id], json!({"brightness":64})).unwrap();
    assert_eq!(b.last_to("dim/color").as_deref(), Some("64,32,0"));
    assert_eq!(h.attr(&id, "brightness"), 128, "RGB reports also acknowledge brightness");
    b.publish("dim/color_state", "0,0,0", false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "rgb_color"), json!([255, 128, 0]));
    let other = h.find("light", "optimistic");
    assert_eq!(h.state(&other).state, "off");
    h.call("light.turn_on", &[&other], json!({"rgb_color":[255,128,0],"brightness":128})).unwrap();
    assert_eq!(command(&b, "optimistic/set"), json!({"state":"ON","color":{"r":128,"g":64,"b":0}}));
    assert_eq!(h.attr(&other, "rgb_color"), json!([255, 128, 0]));
    assert_eq!(h.attr(&other, "brightness"), 128);
    h.call("light.turn_on", &[&other], json!({"brightness_pct":0})).unwrap();
    assert_eq!(h.state(&other).state, "off");
    assert_eq!(command(&b, "optimistic/set"), json!({"state":"OFF"}));
}

#[test]
fn color_temperature_white_effect_flash_and_transitions_use_advertised_settings() {
    let b = Broker::new();
    let mut cfg = json_light("color_temp");
    cfg["supported_color_modes"] = json!(["color_temp", "white", "rgb"]);
    cfg["color_temp_kelvin"] = json!(true);
    cfg["min_kelvin"] = json!(2200);
    cfg["max_kelvin"] = json!(6000);
    cfg["white_scale"] = json!(100);
    cfg["effect"] = json!(true);
    cfg["effect_list"] = json!(["rainbow", "pulse"]);
    cfg["flash_time_short"] = json!(0.5);
    cfg["optimistic"] = json!(true);
    discover(&b, "features", cfg);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "features");
    h.call("light.turn_on", &[&id], json!({"color_temp_kelvin":2700,"effect":"pulse","flash":"short","transition":2}))
        .unwrap();
    assert_eq!(
        command(&b, "color_temp/set"),
        json!({"state":"ON","color_temp":2700,"effect":"pulse","flash":0.5,"transition":2.0})
    );
    assert_eq!(h.attr(&id, "color_mode"), "color_temp");
    assert_eq!(h.attr(&id, "color_temp_kelvin"), 2700);
    h.call("light.turn_on", &[&id], json!({"white":128})).unwrap();
    assert_eq!(command(&b, "color_temp/set"), json!({"state":"ON","white":50}));
    assert_eq!(h.attr(&id, "color_mode"), "white");
    h.call("light.turn_off", &[&id], json!({"transition":0.5})).unwrap();
    assert_eq!(command(&b, "color_temp/set"), json!({"state":"OFF","transition":0.5}));
}

#[test]
fn invalid_colors_templates_and_any_invalid_target_fail_before_publishing() {
    let b = Broker::new();
    discover(&b, "rgb", json_light("rgb"));
    discover(&b, "plain", json!({"command_topic":"plain/set"}));
    discover(
        &b,
        "bad_template",
        json!({"command_topic":"bad/power","rgb_command_topic":"bad/color","rgb_command_template":"{{ red | unsupported_filter }}"}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "rgb");
    let before = b.published().len();
    for data in [
        json!({"rgb_color":[256,0,0]}),
        json!({"rgb_color":[0,0]}),
        json!({"rgb_color":[1.5,0,0]}),
        json!({"rgb_color":[0,0,0],"hs_color":[30,70]}),
        json!({"brightness_pct":101}),
        json!({"brightness":200,"brightness_pct":20}),
        json!({"effect":"unknown"}),
        json!({"transition":-1}),
        json!({"flash":"maybe"}),
        json!({"ignored":true}),
    ] {
        assert!(h.call("light.turn_on", &[&id], data).is_err());
    }
    let plain = h.find("light", "plain");
    assert!(h.call("light.turn_on", &[&id, &plain], json!({"rgb_color":[1,2,3]})).is_err());
    let bad = h.find("light", "bad_template");
    assert!(h.call("light.turn_on", &[&bad], json!({"rgb_color":[1,2,3]})).is_err());
    assert_eq!(b.published().len(), before);
    assert!(h.attr(&bad, "mqtt_template_errors").get("rgb_command_template").is_some());
}

#[test]
fn discovery_updates_remove_old_routes_and_reconnect_clears_old_colors() {
    let b = Broker::new();
    let mut cfg = json_light("rgb");
    discover(&b, "lamp", cfg.clone());
    b.publish("rgb/state", r#"{"state":"ON","color":{"r":255,"g":0,"b":0}}"#, false);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    b.publish("rgb/state", r#"{"state":"ON","color":{"r":255,"g":0,"b":0}}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "color_mode"), "rgb");
    let mut invalid = cfg.clone();
    invalid["brightness_scale"] = json!(0);
    discover(&b, "lamp", invalid);
    tick(&mut h);
    assert_eq!(h.find("light", "lamp"), id);
    assert_eq!(h.attr(&id, "color_mode"), "rgb");
    cfg["state_topic"] = json!("new/state");
    cfg["supported_color_modes"] = json!(["hs"]);
    discover(&b, "lamp", cfg);
    tick(&mut h);
    assert_eq!(h.attr(&id, "rgb_color"), Value::Null);
    b.publish("rgb/state", r#"{"state":"ON","color":{"r":255,"g":0,"b":0}}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("new/state", r#"{"state":"ON","color":{"h":100.5,"s":20.5}}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "color_mode"), "hs");
    b.kick();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "hs_color"), Value::Null);
    b.publish("homeassistant/light/lamp/config", "", true);
    tick(&mut h);
    assert!(!h.host().entities.contains_key(&id));
}

#[test]
fn light_commands_honor_retention_at_each_qos_level() {
    for qos in 0..=2 {
        let b = Broker::new();
        discover(
            &b,
            "retained",
            json!({"schema":"json","command_topic":"retained/set","supported_color_modes":["rgbw"],"brightness":true,"retain":true,"qos":qos}),
        );
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("light", "retained");
        h.call("light.turn_on", &[&id], json!({"rgbw_color":[255,20,0,60]})).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&b.0.lock().unwrap().retained["retained/set"]).unwrap()["color"],
            json!({"r":255,"g":20,"b":0,"w":60})
        );
        assert!(b.0.lock().unwrap().packets.iter().any(|(header, _)| *header == (0x31 | (qos << 1))));
    }
}

#[test]
fn white_only_lights_accept_the_shared_brightness_control() {
    for json_schema in [false, true] {
        let b = Broker::new();
        let cfg = if json_schema {
            json!({"schema":"json","cmd_t":"power","supported_color_modes":["white"],"white_scale":100})
        } else {
            json!({"cmd_t":"power","white_command_topic":"white","white_scale":100})
        };
        discover(&b, "white", cfg);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("light", "white");
        h.call("light.turn_on", &[&id], json!({"brightness_pct":50})).unwrap();
        if json_schema {
            assert_eq!(command(&b, "power"), json!({"state":"ON","white":50}));
        } else {
            assert_eq!(b.last_to("white").as_deref(), Some("50"));
        }
        assert_eq!(h.attr(&id, "brightness"), 128);
        assert_eq!(h.attr(&id, "color_mode"), "white");
        let before = b.published().len();
        assert!(h.call("light.turn_on", &[&id], json!({"white":100,"brightness_pct":20})).is_err());
        assert_eq!(b.published().len(), before);
    }
}

#[test]
fn basic_templates_effects_and_brightness_only_power_commands() {
    let b = Broker::new();
    discover(
        &b,
        "basic",
        json!({"cmd_t":"power","stat_t":"reported","bri_cmd_t":"bri","bri_scl":100,"on_cmd_type":"brightness",
        "clr_temp_cmd_t":"temp","clr_temp_stat_t":"temp/state","clr_temp_val_tpl":"{{ value_json.temperature }}",
        "fx_cmd_t":"effect","fx_stat_t":"effect/state","fx_val_tpl":"{{ value_json.effect }}","fx_cmd_tpl":"E:{{ value }}","fx_list":["steady","pulse"],
        "rgb_cmd_t":"color","rgb_stat_t":"color/state","rgb_val_tpl":"{{ value_json.color }}"}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "basic");
    b.publish("reported", "ON", false);
    b.publish("temp/state", r#"{"temperature":370}"#, false);
    b.publish("effect/state", r#"{"effect":"steady"}"#, false);
    b.publish("color/state", r#"{"color":"128,64,0"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "color_temp_kelvin"), 2703);
    assert_eq!(h.attr(&id, "effect"), "steady");
    h.call("light.turn_on", &[&id], json!({"effect":"pulse","color_temp_kelvin":4000})).unwrap();
    assert_eq!(b.last_to("bri").as_deref(), Some("50"));
    assert_eq!(b.last_to("temp").as_deref(), Some("250"));
    assert_eq!(b.last_to("effect").as_deref(), Some("E:pulse"));
    assert!(b.last_to("power").is_none());
    assert_eq!(h.attr(&id, "effect"), "steady");
    h.call("light.turn_off", &[&id], json!({})).unwrap();
    assert_eq!(b.last_to("power").as_deref(), Some("OFF"));
}

#[test]
fn reports_during_acknowledgment_win_and_changed_discovery_stops_remaining_commands() {
    let b = Broker::new();
    let mut cfg = json_light("rgb");
    cfg["qos"] = json!(1);
    cfg["optimistic"] = json!(true);
    discover(&b, "lamp", cfg);
    b.respond(|t, _| {
        if t == "rgb/set" {
            vec![("rgb/state".into(), r#"{"state":"ON","color":{"r":0,"g":255,"b":0},"brightness":10}"#.into())]
        } else {
            vec![]
        }
    });
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    h.call("light.turn_on", &[&id], json!({"rgb_color":[255,0,0],"brightness":200})).unwrap();
    assert_eq!(h.attr(&id, "rgb_color"), json!([0, 255, 0]));
    assert_eq!(h.attr(&id, "brightness"), 10);
    discover(&b, "separate", json!({"cmd_t":"power","rgb_cmd_t":"color","bri_cmd_t":"brightness","qos":1}));
    tick(&mut h);
    let id = h.find("light", "separate");
    b.respond(
        |t, _| if t == "color" { vec![("homeassistant/light/separate/config".into(), String::new())] } else { vec![] },
    );
    assert!(h.call("light.turn_on", &[&id], json!({"rgb_color":[255,0,0],"brightness":100})).is_err());
    assert!(b.last_to("brightness").is_none());
    assert!(b.last_to("power").is_none());
    assert!(!h.entity_ids().contains(&id));
}

#[test]
fn missing_light_acknowledgments_never_claim_success_or_repeat_commands() {
    let b = Broker::new();
    b.0.lock().unwrap().omit_puback = true;
    discover(
        &b,
        "lamp",
        json!({"schema":"json","cmd_t":"lamp/set","supported_color_modes":["hs"],"brightness":true,"qos":1}),
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    assert!(h.call("light.turn_on", &[&id], json!({"hs_color":[120,50]})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    assert_eq!(h.attr(&id, "hs_color"), Value::Null);
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(b.published().iter().filter(|(topic, _)| topic == "lamp/set").count(), 1);
}

#[test]
fn device_envelopes_share_light_settings_and_invalid_edits_preserve_the_snapshot() {
    let b = Broker::new();
    let mut cfg = json!({"dev":{"ids":["fixture"]},"o":{"name":"fixture"},"qos":1,"cmps":{
        "lamp":{"p":"light","uniq_id":"lamp","schema":"json","cmd_t":"lamp/set","stat_t":"lamp/state","supported_color_modes":["rgb","color_temp"],"brightness":true,"clr_temp_k":true}
    }});
    b.publish("homeassistant/device/lights/config", &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("light", "lamp");
    b.publish("lamp/state", r#"{"state":"ON","color_temp":3000,"color_mode":"color_temp"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "color_temp_kelvin"), 3000);
    assert_eq!(h.attr(&id, "color_mode"), "color_temp");
    for bad in [
        json!({"schema":"template"}),
        json!({"supported_color_modes":["onoff","rgb"]}),
        json!({"min_kelvin":6000,"max_kelvin":2000}),
        json!({"rgb_cmd_t":"bad/#"}),
    ] {
        let mut edit = cfg.clone();
        edit["cmps"]["lamp"].as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        b.publish("homeassistant/device/lights/config", &edit.to_string(), true);
        tick(&mut h);
        assert_eq!(h.find("light", "lamp"), id);
        assert_eq!(h.attr(&id, "color_temp_kelvin"), 3000);
    }
    h.call("light.turn_on", &[&id], json!({"rgb_color":[10,20,30]})).unwrap();
    assert_eq!(command(&b, "lamp/set")["color"], json!({"r":10,"g":20,"b":30}));
    cfg["cmps"] = json!({});
    b.publish("homeassistant/device/lights/config", &cfg.to_string(), true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
