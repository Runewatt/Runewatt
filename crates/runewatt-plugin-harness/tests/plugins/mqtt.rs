use runewatt_harness::fakes::mqtt::Broker;
use runewatt_harness::*;
use std::time::Duration;

const BROKER: &str = "192.168.1.5";

fn tick(h: &mut Harness) {
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(h.crashed.is_none(), "{:?}", h.crashed);
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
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
    assert_eq!(h.entity_ids().len(), 1);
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
    let mut h = start(&b, json!({"broker":BROKER,"trigger_topics":["home/+/button","home/#","#"]}));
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
    assert!(!h.entity_ids().contains(&one));
    assert_eq!(h.entity_ids().len(), 1);
    b.publish(topic, "", true);
    tick(&mut h);
    b.publish("newer", "4", false);
    tick(&mut h);
    assert!(h.entity_ids().is_empty());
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
        r#"{"uniq_id":"shared","cmd_t":"set","cmd_tpl":"{% if value %}wrong{% endif %}"}"#,
        true,
    );
    let mut h = start(&b, json!({"broker":BROKER}));
    assert_eq!(h.entity_ids().len(), 2);
    let number = h.find("number", "shared");
    assert!(h.call("number.set_value", &[&number], json!({"value":5})).unwrap_err().contains("nothing was sent"));
    assert!(b.published().is_empty());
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
    // Something we don't model yet: ignored without errors.
    b.publish("homeassistant/vacuum/robo/config", &json!({ "name": "Robo" }).to_string(), true);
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
    assert_eq!(h.attr(&light, "supported_color_modes"), json!(["color_temp"]));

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
    assert_eq!((h.state(&fan).state.as_str(), h.attr(&fan, "percentage")), ("on", json!(67.0)));
    assert!(h.entity_ids().iter().all(|e| !e.starts_with("vacuum.")));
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
    assert!(!h.entity_ids().contains(&lock));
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
    assert!(bad.entity_ids().is_empty());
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
        &json!({ "name": "Fancy", "uniq_id": "fancy", "stat_t": "x/fancy", "val_tpl": "{% if value_json.a %}yes{% else %}no{% endif %}" })
            .to_string(),
        true,
    );
    let mut h = start(&b, json!({ "broker": BROKER }));
    b.publish("x/fancy", r#"{"a":1}"#, false);
    b.publish("x/fancy", r#"{"a":0}"#, false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("sensor", "fancy")).state, "unknown");
    assert_eq!(h.host().logs.iter().filter(|(_, m)| m.contains("isn't supported")).count(), 1);
}
