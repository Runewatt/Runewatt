//! MQTT humidifier/dehumidifier reports and per-field command plans.
use super::{CommandPlan, Readings, p, s, tpl, triggers};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

pub(super) mod cache;

pub const FIELDS: &[(&str, &str, &str)] = &[
    ("state", "state_topic", "state_value_template"),
    ("humidity", "target_humidity_state_topic", "target_humidity_state_template"),
    ("current_humidity", "current_humidity_topic", "current_humidity_template"),
    ("mode", "mode_state_topic", "mode_state_template"),
    ("action", "action_topic", "action_template"),
];

pub fn normalize(c: &mut Value) {
    if c.get("device_class").is_none() {
        c["device_class"] = json!("humidifier");
    }
    if c["modes"].is_string() {
        c["modes"] = json!([c["modes"].clone()]);
    }
}
pub fn range(c: &Value) -> (f64, f64) {
    (c["min_humidity"].as_f64().unwrap_or(0.0), c["max_humidity"].as_f64().unwrap_or(100.0))
}
pub fn features(c: &Value) -> u32 {
    u32::from(c["modes"].as_array().is_some_and(|a| !a.is_empty()))
}
fn optimistic(c: &Value, topic: &str) -> bool {
    c["optimistic"] == true || s(c, topic).is_none()
}
pub fn valid(c: &Value) -> bool {
    let publish =
        |v: &Value| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 65535 && !s.contains(['+', '#', '\0']));
    if !["command_topic", "target_humidity_command_topic"].iter().all(|k| c.get(*k).is_some_and(publish))
        || c.get("mode_command_topic").is_some_and(|v| !publish(v))
        || FIELDS
            .iter()
            .any(|(_, k, _)| c.get(*k).is_some_and(|v| v.as_str().is_none_or(|s| !triggers::valid_filter(s))))
        || ["optimistic", "retain"].iter().any(|k| c.get(*k).is_some_and(|v| !v.is_boolean()))
        || c.get("device_class")
            .is_some_and(|v| !v.is_null() && !matches!(v.as_str(), Some("humidifier" | "dehumidifier")))
    {
        return false;
    }
    if FIELDS
        .iter()
        .map(|(_, _, template)| *template)
        .chain(["command_template", "target_humidity_command_template", "mode_command_template"])
        .any(|key| c.get(key).is_some_and(|v| !v.is_string()))
    {
        return false;
    }
    let (min, max) = range(c);
    if !["min_humidity", "max_humidity"]
        .iter()
        .all(|k| c.get(*k).is_none_or(|v| v.as_f64().is_some_and(|n| n.is_finite() && (0.0..=100.0).contains(&n))))
        || min >= max
    {
        return false;
    }
    if ["payload_on", "payload_off", "payload_reset_humidity", "payload_reset_mode"].iter().any(|k| {
        c.get(*k).is_some_and(|v| v.as_str().is_none_or(|s| s.is_empty() || s.len() > 1024 || s.contains('\0')))
    }) || p(c, "payload_on", "ON") == p(c, "payload_off", "OFF")
    {
        return false;
    }
    match c.get("modes") {
        None => s(c, "mode_command_topic").is_none(),
        Some(Value::Array(modes)) => {
            s(c, "mode_command_topic").is_some()
                && modes.len() <= 64
                && json!(modes).to_string().len() <= 4096
                && modes.iter().enumerate().all(|(i, v)| {
                    v.as_str().is_some_and(|s| {
                        !s.is_empty()
                            && s.len() <= 128
                            && !s.chars().any(char::is_control)
                            && s != p(c, "payload_reset_mode", "None")
                    }) && !modes[..i].contains(v)
                })
        }
        _ => false,
    }
}
pub fn receive(c: &Value, values: &mut Readings, role: &str, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let value = match role {
        "state" => {
            if text == p(c, "payload_on", "ON") {
                "on".into()
            } else if text == p(c, "payload_off", "OFF") {
                "off".into()
            } else if text == "None" {
                "unknown".into()
            } else {
                return false;
            }
        }
        "humidity" | "current_humidity" => {
            if text == p(c, "payload_reset_humidity", "None") {
                String::new()
            } else {
                let Ok(n) = text.trim().parse::<f64>() else {
                    return false;
                };
                let n = n.round_ties_even();
                let (min, max) = if role == "humidity" { range(c) } else { (0.0, 100.0) };
                if !n.is_finite() || !(min..=max).contains(&n) {
                    return false;
                }
                n.to_string()
            }
        }
        "mode" => {
            if text == p(c, "payload_reset_mode", "None") {
                String::new()
            } else if c["modes"].as_array().is_some_and(|a| a.iter().any(|v| v == text)) {
                text.into()
            } else {
                return false;
            }
        }
        "action" if matches!(text, "humidifying" | "drying" | "idle" | "off") => text.into(),
        _ => return false,
    };
    values.insert(role.into(), value);
    true
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let (min, max) = range(c);
    let mut attrs = json!({"min_humidity":min,"max_humidity":max,"target_humidity_step":1,
        "humidity":null,"current_humidity":null,"mode":null,"action":null,
        "available_modes":c.get("modes").cloned().unwrap_or(json!([])),"assumed_state":optimistic(c,"state_topic")});
    for key in ["humidity", "current_humidity"] {
        if let Some(n) = values.get(key).and_then(|v| v.parse::<f64>().ok()) {
            attrs[key] = json!(n);
        }
    }
    for key in ["mode", "action"] {
        if let Some(v) = values.get(key).filter(|v| !v.is_empty()) {
            attrs[key] = json!(v);
        }
    }
    (values.get("state").cloned().unwrap_or_else(|| "unknown".into()), attrs)
}
pub fn command(
    c: &Value,
    values: &BTreeMap<String, String>,
    service: &str,
    data: &Value,
    entity_id: &str,
) -> Result<CommandPlan> {
    let data = data.as_object().ok_or("Humidifier data must be an object")?;
    if data.keys().any(|k| {
        !matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id")
            && !matches!((service, k.as_str()), ("set_humidity", "humidity") | ("set_mode", "mode"))
    }) {
        bail!("Unsupported field for this humidifier action; nothing was sent");
    }
    let (role, prefix, raw, reported) = match service {
        "turn_on" | "turn_off" | "toggle" => {
            let on = match service {
                "turn_on" => true,
                "turn_off" => false,
                _ => match values.get("state").map(String::as_str) {
                    Some("on") => false,
                    Some("off") => true,
                    _ => bail!("Humidifier state is unknown; choose on or off"),
                },
            };
            (
                "state",
                "",
                if on { p(c, "payload_on", "ON") } else { p(c, "payload_off", "OFF") },
                if on { "on" } else { "off" }.into(),
            )
        }
        "set_humidity" => {
            let (min, max) = range(c);
            let n = data
                .get("humidity")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && (min..=max).contains(n))
                .ok_or("Humidity must be a number inside the advertised range")?;
            ("humidity", "target_humidity_", n.to_string(), n.to_string())
        }
        "set_mode" => {
            let mode = data
                .get("mode")
                .and_then(Value::as_str)
                .filter(|mode| c["modes"].as_array().is_some_and(|a| a.iter().any(|v| v == *mode)))
                .ok_or("Choose an advertised humidifier mode")?;
            ("mode", "mode_", mode.into(), mode.into())
        }
        _ => bail!("Unsupported humidifier action"),
    };
    let topic = s(c, &format!("{prefix}command_topic")).ok_or("Humidifier has no topic for this control")?;
    let payload = match s(c, &format!("{prefix}command_template")) {
        Some(template) => tpl::render_variables(template, &raw, &json!({"entity_id":entity_id}))
            .ok_or("Unsupported or invalid humidifier command template; nothing was sent")?,
        None => raw,
    };
    let mut plan = CommandPlan { messages: vec![(topic.into(), payload)], updates: BTreeMap::new() };
    if optimistic(c, &format!("{prefix}state_topic")) {
        plan.updates.insert(role.into(), reported);
    }
    Ok(plan)
}
