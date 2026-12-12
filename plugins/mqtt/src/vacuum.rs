//! MQTT state vacuums: reported activity, bounded attributes and validated controls.
use super::{CommandPlan, Readings, attributes, p, s, tpl};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use std::collections::BTreeMap;

// Discovery feature, service, bit, configurable payload, default payload.
const ACTIONS: &[(&str, &str, u32, &str, &str)] = &[
    ("start", "start", 8192, "payload_start", "start"),
    ("stop", "stop", 8, "payload_stop", "stop"),
    ("pause", "pause", 4, "payload_pause", "pause"),
    ("return_home", "return_to_base", 16, "payload_return_to_base", "return_to_base"),
    ("clean_spot", "clean_spot", 1024, "payload_clean_spot", "clean_spot"),
    ("locate", "locate", 512, "payload_locate", "locate"),
];
pub fn normalize(c: &mut Value) {
    if c.get("supported_features").is_none() {
        c["supported_features"] = json!(["start", "stop", "return_home", "clean_spot"]);
    }
    for key in ["supported_features", "fan_speed_list"] {
        if c[key].is_string() {
            c[key] = json!([c[key].clone()]);
        }
    }
}
fn supported(c: &Value, name: &str) -> bool {
    c["supported_features"].as_array().is_some_and(|a| a.iter().any(|v| v == name))
}
pub fn features(c: &Value) -> u32 {
    let mut f = 4096;
    if s(c, "command_topic").is_some() {
        for (name, _, bit, _, _) in ACTIONS {
            if supported(c, name) {
                f |= bit;
            }
        }
    }
    for (name, topic, bit) in [("fan_speed", "set_fan_speed_topic", 32), ("send_command", "send_command_topic", 256)] {
        if supported(c, name) && s(c, topic).is_some() {
            f |= bit;
        }
    }
    if s(c, "clean_segments_command_topic").is_some() {
        f |= 16384;
    }
    if supported(c, "status") {
        f |= 128;
    }
    f
}
pub fn valid(c: &Value) -> bool {
    if s(c, "clean_segments_command_topic").is_some() && s(c, "unique_id").is_none_or(|s| s.trim().is_empty()) {
        return false;
    }
    if c.get("clean_segments_command_template").is_some_and(|v| !v.is_string()) {
        return false;
    }
    // HA's state-vacuum schema uses literal topics, including for state reports.
    for key in
        ["state_topic", "command_topic", "set_fan_speed_topic", "send_command_topic", "clean_segments_command_topic"]
    {
        if c.get(key)
            .is_some_and(|v| v.as_str().is_none_or(|t| t.is_empty() || t.len() > 65535 || t.contains(['+', '#', '\0'])))
        {
            return false;
        }
    }
    if c.get("retain").is_some_and(|v| !v.is_boolean()) || c.get("schema").is_some_and(|v| v != "state") {
        return false;
    }
    for (_, _, _, key, _) in ACTIONS {
        if c.get(*key).is_some_and(|v| v.as_str().is_none_or(|s| s.is_empty() || s.len() > 1024 || s.contains('\0'))) {
            return false;
        }
    }
    for key in ["supported_features", "fan_speed_list"] {
        let Some(v) = c.get(key) else {
            continue;
        };
        let Some(list) = v.as_array() else {
            return false;
        };
        if list.len() > 64
            || v.to_string().len() > 2048
            || list.iter().enumerate().any(|(i, v)| {
                v.as_str().is_none_or(|s| s.is_empty() || s.len() > 128 || s.chars().any(char::is_control))
                    || list[..i].contains(v)
            })
        {
            return false;
        }
    }
    c["supported_features"].as_array().is_some_and(|a| {
        a.iter().all(|v| {
            v.as_str().is_some_and(|name| {
                ACTIONS.iter().any(|a| a.0 == name) || matches!(name, "fan_speed" | "send_command" | "status")
            })
        })
    })
}
pub fn receive(_c: &Value, values: &mut Readings, role: &str, text: &str) -> bool {
    if role != "state" {
        return false;
    }
    let Some(mut report) = attributes::parse_report(text) else {
        return false;
    };
    let obj = report.as_object_mut().unwrap();
    let mut touched = false;
    if let Some(state) = obj.remove("state") {
        if state.is_null() {
            values.insert("state".into(), "unknown".into());
            touched = true;
        } else if let Some(s) =
            state.as_str().filter(|s| matches!(*s, "cleaning" | "docked" | "idle" | "paused" | "returning" | "error"))
        {
            values.insert("state".into(), s.into());
            touched = true;
        }
    }
    if let Some(fan) = obj.remove("fan_speed")
        && (fan.is_null() || fan.as_str().is_some_and(|s| s.len() <= 128 && !s.chars().any(char::is_control)))
    {
        values.insert("fan_speed".into(), fan.to_string());
        touched = true;
    }
    if let Some(map) = obj.remove("segments") {
        // A missing field preserves the last map; an explicit invalid/reset map invalidates it.
        let map = if valid_segments(&map) { map } else { json!({}) };
        let text = map.to_string();
        if values.get("segments") != Some(&text) {
            values.insert("segments".into(), text);
        }
        touched = true;
    }
    obj.retain(|key, _| {
        !attributes::protected(key) && !matches!(key.as_str(), "fan_speed_list" | "mqtt_unsupported_features")
    });
    if obj
        .get("battery_level")
        .is_some_and(|v| !v.is_null() && v.as_f64().is_none_or(|n| !n.is_finite() || !(0.0..=100.0).contains(&n)))
    {
        obj.remove("battery_level");
    }
    if !obj.is_empty() {
        let mut cached =
            values.get("attributes").and_then(|v| serde_json::from_str::<Value>(v).ok()).unwrap_or(json!({}));
        cached.as_object_mut().unwrap().extend(obj.clone());
        let text = cached.to_string();
        // Separate state and JSON-attributes sources share the host's 16 KiB limit.
        if text.len() <= 2048 && attributes::parse_report(&text).is_some() {
            values.insert("attributes".into(), text);
            touched = true;
        }
    }
    touched
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let mut attrs = values.get("attributes").and_then(|v| serde_json::from_str::<Value>(v).ok()).unwrap_or(json!({}));
    attrs["fan_speed"] = values.get("fan_speed").and_then(|v| serde_json::from_str(v).ok()).unwrap_or(Value::Null);
    attrs["fan_speed_list"] = c.get("fan_speed_list").cloned().unwrap_or(json!([]));
    attrs["assumed_state"] = json!(false);
    attrs["mqtt_unsupported_features"] = json!([]);
    attrs["segments"] = values.get("segments").and_then(|v| serde_json::from_str(v).ok()).unwrap_or(json!({}));
    (values.get("state").cloned().unwrap_or_else(|| "unknown".into()), attrs)
}
pub fn command(
    c: &Value,
    values: &BTreeMap<String, String>,
    service: &str,
    data: &Value,
    entity_id: &str,
) -> Result<CommandPlan> {
    let data = data.as_object().ok_or("Vacuum data must be an object")?;
    if data.keys().any(|k| {
        !matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id")
            && !matches!(
                (service, k.as_str()),
                ("set_fan_speed", "fan_speed")
                    | ("send_command", "command" | "params")
                    | ("clean_segments", "segments_by_entity" | "expected_segments_by_entity")
            )
    }) {
        bail!("Unsupported field for this vacuum action; nothing was sent");
    }
    if service == "clean_segments" {
        let topic = s(c, "clean_segments_command_topic").ok_or("This vacuum does not support room cleaning")?;
        let map = values.get("segments").and_then(|v| serde_json::from_str::<Value>(v).ok()).unwrap_or(Value::Null);
        if !valid_segments(&map) || data.get("expected_segments_by_entity").and_then(|v| v.get(entity_id)) != Some(&map)
        {
            bail!("The vacuum map changed; review room assignments before cleaning");
        }
        let ids = data
            .get("segments_by_entity")
            .and_then(|v| v.get(entity_id))
            .and_then(Value::as_array)
            .filter(|ids| !ids.is_empty() && ids.len() <= 64)
            .ok_or("Choose vacuum segments")?;
        if ids
            .iter()
            .enumerate()
            .any(|(i, v)| v.as_str().is_none_or(|id| map.get(id).is_none()) || ids[..i].contains(v))
        {
            bail!("Unknown or duplicate vacuum segment; nothing was sent");
        }
        let raw = json!(ids).to_string();
        let payload = match s(c, "clean_segments_command_template").filter(|s| !s.is_empty()) {
            Some(t) => tpl::render_variables(t, &raw, &json!({"value":ids,"entity_id":entity_id}))
                .ok_or("Invalid vacuum segment command template; nothing was sent")?,
            None => raw,
        };
        if payload.is_empty() || payload == "None" {
            bail!("Vacuum template produced no command; nothing was sent");
        }
        return Ok(CommandPlan { messages: vec![(topic.into(), payload)], updates: BTreeMap::new() });
    }
    let (topic, payload) = if let Some((_, _, bit, key, default)) = ACTIONS.iter().find(|a| a.1 == service) {
        if features(c) & bit == 0 {
            bail!("This vacuum does not support {service}");
        }
        (s(c, "command_topic").unwrap(), p(c, key, default))
    } else if service == "set_fan_speed" {
        if features(c) & 32 == 0 {
            bail!("This vacuum does not support fan-speed control");
        }
        let speed = data
            .get("fan_speed")
            .and_then(Value::as_str)
            .filter(|s| c["fan_speed_list"].as_array().is_some_and(|a| a.iter().any(|v| v == *s)))
            .ok_or("Choose an advertised vacuum fan speed")?;
        (s(c, "set_fan_speed_topic").unwrap(), speed.to_string())
    } else if service == "send_command" {
        if features(c) & 256 == 0 {
            bail!("This vacuum does not support custom commands");
        }
        let command = data
            .get("command")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 1024 && !s.contains('\0'))
            .ok_or("Vacuum command must be a nonempty string")?;
        let payload = match data.get("params") {
            None | Some(Value::Null) => command.into(),
            Some(Value::Object(params)) => {
                if params.contains_key("command") {
                    bail!("Vacuum parameters cannot replace the command");
                }
                let mut object = json!({"command":command});
                object.as_object_mut().unwrap().extend(params.clone());
                let text = object.to_string();
                if attributes::parse_report(&text).is_none() {
                    bail!("Vacuum parameters exceed the supported size or depth");
                }
                text
            }
            // HA's MQTT implementation drops array parameters; reject instead of sending a different request.
            _ => bail!("MQTT vacuum parameters must be an object; nothing was sent"),
        };
        (s(c, "send_command_topic").unwrap(), payload)
    } else {
        bail!("Unsupported vacuum action");
    };
    Ok(CommandPlan { messages: vec![(topic.into(), payload)], updates: BTreeMap::new() })
}

fn valid_segments(v: &Value) -> bool {
    let text = |s: &str| !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control);
    v.to_string().len() <= 2048
        && v.as_object().is_some_and(|map| {
            !map.is_empty()
                && map.len() <= 64
                && map.iter().all(|(id, name)| text(id) && name.as_str().is_some_and(text))
        })
}
