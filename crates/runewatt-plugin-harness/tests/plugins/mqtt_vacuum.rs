use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;

fn config() -> Value {
    json!({"uniq_id":"bot","cmd_t":"bot/set","stat_t":"bot/state","set_fan_spd_t":"bot/fan/set","send_cmd_t":"bot/custom","fanspd_lst":["quiet","turbo"],"sup_feat":["start","stop","pause","return_home","clean_spot","locate","fan_speed","send_command"]})
}
fn discover(b: &Broker, c: &Value) {
    b.publish("homeassistant/vacuum/bot/config", &c.to_string(), true);
}

#[test]
fn vacuum_partial_reports_reset_activity_and_protect_metadata() {
    let b = Broker::new();
    let mut c = config();
    c["json_attr_t"] = json!("bot/attrs");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("vacuum", "bot");
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.state(&id).supported_features, 8192 + 4096 + 1024 + 512 + 256 + 32 + 16 + 8 + 4);
    b.publish(
        "bot/state",
        r#"{"state":"cleaning","fan_speed":"quiet","battery_level":80,"error":"none","cleaning_time":15}"#,
        true,
    );
    tick(&mut h);
    assert_eq!(h.state(&id).state, "cleaning");
    assert_eq!(h.attr(&id, "fan_speed"), "quiet");
    assert_eq!(h.attr(&id, "battery_level"), 80);
    b.publish("bot/state", r#"{"battery_level":79,"cleaning_time":16}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "cleaning");
    assert_eq!(h.attr(&id, "error"), "none");
    for state in ["idle", "docked", "error", "paused", "returning", "cleaning"] {
        b.publish("bot/state", &json!({"state":state}).to_string(), false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, state);
    }
    for bad in ["ON", "None", "[]", "{}", r#"{"state":"invalid","fan_speed":42,"battery_level":101}"#, r#"{"state":1}"#]
    {
        b.publish("bot/state", bad, false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "cleaning");
        assert_eq!(h.attr(&id, "fan_speed"), "quiet");
        assert_eq!(h.attr(&id, "battery_level"), 79);
    }
    b.publish("bot/state", r#"{"state":null,"fan_speed":null,"battery_level":null}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "fan_speed"), Value::Null);
    assert_eq!(h.attr(&id, "battery_level"), Value::Null);
    b.publish("bot/attrs",r#"{"fan_speed":"fake","fan_speed_list":["fake"],"assumed_state":true,"mqtt_unsupported_features":["fake"],"wifi":80}"#,false);
    b.publish(
        "bot/state",
        r#"{"supported_features":99999,"friendly_name":"fake","fan_speed_list":["fake"],"assumed_state":true}"#,
        false,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "fan_speed_list"), json!(["quiet", "turbo"]));
    assert_eq!(h.attr(&id, "fan_speed"), Value::Null);
    assert_eq!(h.attr(&id, "wifi"), 80);
    assert_eq!(h.attr(&id, "assumed_state"), false);
    assert_eq!(h.attr(&id, "mqtt_unsupported_features"), json!([]));
}

#[test]
fn vacuum_commands_use_capabilities_payloads_qos_retention_and_reported_state() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["ret"] = json!(true);
        c["pl_strt"] = json!("GO");
        c["pl_ret"] = json!("HOME");
        discover(&b, &c);
        b.publish("bot/state", r#"{"state":"docked","fan_speed":"quiet"}"#, true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("vacuum", "bot");
        for (service, payload) in [
            ("start", "GO"),
            ("stop", "stop"),
            ("pause", "pause"),
            ("return_to_base", "HOME"),
            ("clean_spot", "clean_spot"),
            ("locate", "locate"),
        ] {
            h.call(&format!("vacuum.{service}"), &[&id], json!({})).unwrap();
            assert_eq!(b.last_to("bot/set").as_deref(), Some(payload));
            assert_eq!(h.state(&id).state, "docked");
        }
        h.call("vacuum.set_fan_speed", &[&id], json!({"fan_speed":"turbo"})).unwrap();
        assert_eq!(b.last_to("bot/fan/set").as_deref(), Some("turbo"));
        assert_eq!(h.attr(&id, "fan_speed"), "quiet");
        h.call("vacuum.send_command", &[&id], json!({"command":"reset_filter"})).unwrap();
        assert_eq!(b.last_to("bot/custom").as_deref(), Some("reset_filter"));
        h.call("vacuum.send_command", &[&id], json!({"command":"custom_clean","params":{"zone":[1,2],"repeat":2}}))
            .unwrap();
        let payload: Value = serde_json::from_str(&b.last_to("bot/custom").unwrap()).unwrap();
        assert_eq!(payload, json!({"command":"custom_clean","zone":[1,2],"repeat":2}));
        assert_eq!(b.0.lock().unwrap().retained["bot/fan/set"], b"turbo");
    }
}

#[test]
fn vacuum_rejects_invalid_batches_and_custom_command_replacement() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("vacuum", "bot");
    let before = b.published().len();
    for (service, data) in [
        ("start", json!({"fan_speed":"quiet"})),
        ("turn_on", json!({})),
        ("set_fan_speed", json!({"fan_speed":"bad"})),
        ("set_fan_speed", json!({"fan_speed":1})),
        ("send_command", json!({})),
        ("send_command", json!({"command":""})),
        ("send_command", json!({"command":"clean","params":[1,2]})),
        ("send_command", json!({"command":"clean","params":{"command":"reset"}})),
        ("send_command", json!({"command":"clean","params":{"oversized":"x".repeat(8192)}})),
    ] {
        assert!(h.call(&format!("vacuum.{service}"), &[&id], data).is_err());
    }
    assert_eq!(b.published().len(), before);
    b.publish("homeassistant/vacuum/readonly/config", r#"{"uniq_id":"readonly","stat_t":"readonly/state"}"#, true);
    tick(&mut h);
    let ro = h.find("vacuum", "readonly");
    assert_eq!(h.state(&ro).supported_features, 4096);
    assert!(h.call("vacuum.start", &[&id, &ro], json!({})).is_err());
    assert_eq!(b.published().len(), before);
    b.publish(
        "homeassistant/vacuum/limited/config",
        r#"{"uniq_id":"limited","cmd_t":"limited/set","sup_feat":"start"}"#,
        true,
    );
    tick(&mut h);
    let limited = h.find("vacuum", "limited");
    assert_eq!(h.state(&limited).supported_features, 8192 + 4096);
    assert!(h.call("vacuum.stop", &[&id, &limited], json!({})).is_err());
    assert_eq!(b.published().len(), before);
}

#[test]
fn vacuum_envelopes_validate_edit_remove_and_report_room_cleaning_limit() {
    let b = Broker::new();
    let mut c = config();
    c["p"] = json!("vacuum");
    c["fanspd_lst"] = json!("quiet");
    c["cln_segmnts_cmd_t"] = json!("bot/rooms");
    let mut env = json!({"dev":{"ids":"bot"},"o":{"name":"fixture"},"avty_t":"bot/online","cmps":{"bot":c}});
    b.publish("homeassistant/device/bot/config", &env.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("vacuum", "bot");
    assert_eq!(h.state(&id).state, "unavailable");
    b.publish("bot/online", "online", true);
    b.publish("bot/state", r#"{"state":"docked","segments":{"1":"Kitchen"}}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "docked");
    assert_eq!(h.attr(&id, "fan_speed_list"), json!(["quiet"]));
    assert!(h.attr(&id, "mqtt_unsupported_features")[0].is_string());
    assert_eq!(h.state(&id).supported_features & 16384, 0);
    for (key, bad) in [
        ("cmd_t", json!("bad/#")),
        ("stat_t", json!("bad/+")),
        ("ret", json!(1)),
        ("schema", json!("legacy")),
        ("sup_feat", json!(["turn_on"])),
        ("sup_feat", json!(["start", "start"])),
        ("fanspd_lst", json!([1])),
        ("fanspd_lst", json!(["quiet", "quiet"])),
        ("pl_strt", json!(null)),
        ("fanspd_lst", json!((0..64).map(|i| format!("{i}{}", "x".repeat(100))).collect::<Vec<_>>())),
    ] {
        let mut invalid = env.clone();
        invalid["cmps"]["bot"][key] = bad;
        b.publish("homeassistant/device/bot/config", &invalid.to_string(), true);
        tick(&mut h);
        assert_eq!(h.state(&id).state, "docked", "accepted {key}");
    }
    env["cmps"]["bot"]["stat_t"] = json!("bot/new");
    b.publish("homeassistant/device/bot/config", &env.to_string(), true);
    tick(&mut h);
    b.publish("bot/online", "online", false);
    b.publish("bot/new", r#"{"state":"paused"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "paused");
    assert_eq!(h.attr(&id, "segments"), Value::Null);
    env["cmps"]["bot"] = json!({"p":"vacuum"});
    b.publish("homeassistant/device/bot/config", &env.to_string(), true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}

#[test]
fn vacuum_bounded_partial_attributes_and_failed_delivery_preserve_honest_state() {
    let b = Broker::new();
    let mut c = config();
    c["qos"] = json!(2);
    discover(&b, &c);
    b.publish("bot/state", r#"{"state":"idle","error":"none"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("vacuum", "bot");
    for payload in [json!({"large":"x".repeat(4200)}), json!({"too_many":vec![0;300]})] {
        b.publish("bot/state", &payload.to_string(), false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "large"), Value::Null);
        assert_eq!(h.attr(&id, "too_many"), Value::Null);
        assert_eq!(h.attr(&id, "error"), "none");
    }
    b.respond(
        |topic, _| if topic == "bot/set" { vec![("bot/state".into(), r#"{"state":"paused"}"#.into())] } else { vec![] },
    );
    h.call("vacuum.start", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "paused");
    b.respond(|_, _| vec![]);
    b.0.lock().unwrap().omit_pubcomp = true;
    assert!(h.call("vacuum.start", &[&id], json!({})).is_err());
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "idle", "only retained reports may restore state");
    assert_eq!(b.published().iter().filter(|(t, _)| t == "bot/set").count(), 2);
}
