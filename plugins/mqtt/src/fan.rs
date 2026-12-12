//! MQTT fan capabilities, reports and validated command plans.
use super::{CommandPlan, control_command, p, s, triggers};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

pub(super) mod cache;

const ROLES: &[(&str, &str)] = &[
    ("state", ""),
    ("pct", "percentage_"),
    ("preset", "preset_mode_"),
    ("direction", "direction_"),
    ("oscillation", "oscillation_"),
];
fn range(c: &Value) -> (i64, i64) {
    (c["speed_range_min"].as_i64().unwrap_or(1), c["speed_range_max"].as_i64().unwrap_or(100))
}
fn has(c: &Value, prefix: &str) -> bool {
    s(c, &format!("{prefix}command_topic")).is_some()
}
pub fn features(c: &Value) -> u32 {
    16 | 32
        | if has(c, "percentage_") { 1 } else { 0 }
        | if has(c, "oscillation_") { 2 } else { 0 }
        | if has(c, "direction_") { 4 } else { 0 }
        | if has(c, "preset_mode_") { 8 } else { 0 }
}
pub fn valid(c: &Value) -> bool {
    let publish =
        |v: &Value| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 65535 && !s.contains(['+', '#', '\0']));
    if !c.get("command_topic").is_some_and(publish)
        || c.as_object().is_none_or(|m| {
            m.iter().any(|(k, v)| {
                (k.ends_with("command_topic") && !publish(v))
                    || (k.ends_with("state_topic") && v.as_str().is_none_or(|s| !triggers::valid_filter(s)))
            })
        })
    {
        return false;
    }
    if ["optimistic", "retain"].iter().any(|k| c.get(*k).is_some_and(|v| !v.is_boolean())) {
        return false;
    }
    if ["speed_range_min", "speed_range_max"]
        .iter()
        .any(|k| c.get(*k).is_some_and(|v| v.as_i64().is_none_or(|n| !(1..=1_000_000).contains(&n))))
    {
        return false;
    }
    let (lo, hi) = range(c);
    if lo >= hi {
        return false;
    }
    for key in [
        "payload_on",
        "payload_off",
        "payload_oscillation_on",
        "payload_oscillation_off",
        "payload_reset_percentage",
        "payload_reset_preset_mode",
    ] {
        if c.get(key).is_some_and(|v| v.as_str().is_none_or(|v| v.is_empty() || v.len() > 1024 || v.contains('\0'))) {
            return false;
        }
    }
    if p(c, "payload_on", "ON") == p(c, "payload_off", "OFF")
        || p(c, "payload_oscillation_on", "oscillate_on") == p(c, "payload_oscillation_off", "oscillate_off")
    {
        return false;
    }
    if let Some(list) = c.get("preset_modes") {
        let Some(list) = list.as_array() else {
            return false;
        };
        if list.len() > 64
            || list.iter().enumerate().any(|(i, v)| {
                v.as_str().is_none_or(|v| {
                    v.is_empty()
                        || v.len() > 128
                        || v.chars().any(char::is_control)
                        || v == p(c, "payload_reset_preset_mode", "None")
                }) || list[..i].contains(v)
            })
        {
            return false;
        }
        if has(c, "preset_mode_") && list.is_empty() {
            return false;
        }
    } else if has(c, "preset_mode_") {
        return false;
    }
    true
}
pub fn receive(c: &Value, values: &mut super::Readings, role: &str, text: &str) -> bool {
    if text.is_empty() || text.len() > 65536 {
        return false;
    }
    let value = match role {
        "state" => {
            if text == p(c, "payload_on", "ON") {
                "ON".into()
            } else if text == p(c, "payload_off", "OFF") {
                "OFF".into()
            } else if text == "None" {
                "None".into()
            } else {
                return false;
            }
        }
        "pct" => {
            if text == p(c, "payload_reset_percentage", "None") {
                "None".into()
            } else {
                let Ok(value) = text.parse::<i64>() else {
                    return false;
                };
                let (lo, hi) = range(c);
                if value < lo - 1 || value > hi {
                    return false;
                }
                ((value - lo + 1) * 100 / (hi - lo + 1)).to_string()
            }
        }
        "preset" => {
            if text == p(c, "payload_reset_preset_mode", "None") {
                String::new()
            } else if c["preset_modes"].as_array().is_some_and(|list| list.iter().any(|v| v == text)) {
                text.into()
            } else {
                return false;
            }
        }
        "direction" if matches!(text, "forward" | "reverse") => text.into(),
        "oscillation" => {
            if text == p(c, "payload_oscillation_on", "oscillate_on") {
                "true".into()
            } else if text == p(c, "payload_oscillation_off", "oscillate_off") {
                "false".into()
            } else {
                return false;
            }
        }
        _ => return false,
    };
    values.insert(role.into(), value);
    true
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let state = match values.get("state").map(String::as_str) {
        Some("ON") => "on",
        Some("OFF") => "off",
        None if s(c, "state_topic").is_none() => "off",
        _ => "unknown",
    };
    let mut attrs = json!({"preset_modes":c.get("preset_modes").cloned().unwrap_or(json!([])),"direction":null,"oscillating":null,"preset_mode":null,"percentage":null});
    if has(c, "percentage_") || s(c, "percentage_state_topic").is_some() {
        let (lo, hi) = range(c);
        let count = (hi - lo + 1).min(100);
        attrs["percentage_step"] = json!(100.0 / count as f64);
        attrs["speed_count"] = json!(count);
        attrs["percentage"] = if state == "off" {
            json!(0)
        } else {
            values.get("pct").and_then(|s| s.parse::<u32>().ok()).map_or(Value::Null, |v| json!(v))
        };
    }
    if let Some(v) = values.get("direction") {
        attrs["direction"] = json!(v);
    }
    if let Some(v) = values.get("oscillation").and_then(|s| s.parse::<bool>().ok()) {
        attrs["oscillating"] = json!(v);
    }
    if let Some(v) = values.get("preset").filter(|v| !v.is_empty()) {
        attrs["preset_mode"] = json!(v);
    }
    if c["optimistic"] == true || s(c, "state_topic").is_none() {
        attrs["assumed_state"] = json!(true);
    }
    (state.into(), attrs)
}
pub fn command(c: &Value, values: &BTreeMap<String, String>, service: &str, data: &Value) -> Result<CommandPlan> {
    let data = data.as_object().ok_or_else(|| Error::invalid("Fan data must be an object"))?;
    if data.keys().any(|key| {
        !matches!(key.as_str(), "entity_id" | "area_id" | "device_id" | "floor_id" | "label_id")
            && !match service {
                "turn_on" => matches!(key.as_str(), "percentage" | "preset_mode"),
                "set_percentage" => key == "percentage",
                "increase_speed" | "decrease_speed" => key == "percentage_step",
                "set_preset_mode" => key == "preset_mode",
                "set_direction" => key == "direction",
                "oscillate" => key == "oscillating",
                _ => false,
            }
    }) {
        return Err(Error::invalid("Unsupported field for this fan action"));
    }
    let mut plan = CommandPlan { messages: vec![], updates: BTreeMap::new() };
    let relative = matches!(service, "increase_speed" | "decrease_speed");
    let pct = if relative {
        if !has(c, "percentage_") {
            return Err(Error::invalid("This fan has no speed control"));
        }
        let step = data
            .get("percentage_step")
            .map(|v| {
                v.as_f64()
                    .filter(|n| n.is_finite() && (0.0..=100.0).contains(n) && n.fract() == 0.0)
                    .ok_or_else(|| Error::invalid("Percentage step must be a whole number between 0 and 100"))
            })
            .transpose()?;
        if step == Some(0.0) {
            return Ok(plan);
        }
        let (_, attrs) = render(c, values);
        let current = attrs["percentage"]
            .as_f64()
            .ok_or_else(|| Error::invalid("Fan speed is unknown; wait for a report or set an explicit percentage"))?;
        let direction = if service == "increase_speed" { 1.0 } else { -1.0 };
        let next = if let Some(step) = step {
            current + direction * step
        } else {
            // Move between the advertised speed bands. Adding a rounded percentage
            // step can skip speeds (or get stuck) on three- and six-speed fans.
            let (lo, hi) = range(c);
            let count = (hi - lo + 1).min(100) as f64;
            let index = (current * count / 100.0).ceil();
            ((index + direction) * 100.0 / count).floor()
        }
        .clamp(0.0, 100.0);
        Some(next)
    } else {
        data.get("percentage")
            .map(|v| {
                v.as_f64()
                    .filter(|n| n.is_finite() && (0.0..=100.0).contains(n))
                    .ok_or_else(|| Error::invalid("Percentage must be between 0 and 100"))
            })
            .transpose()?
    };
    let preset = data
        .get("preset_mode")
        .map(|v| {
            v.as_str()
                .filter(|name| c["preset_modes"].as_array().is_some_and(|list| list.iter().any(|v| v == *name)))
                .ok_or_else(|| Error::invalid("Choose an advertised fan preset"))
        })
        .transpose()?;
    if pct.is_some() && preset.is_some() {
        return Err(Error::invalid("Choose a speed or a preset"));
    }
    let mut add = |role: &str, raw: String, reported: String| -> Result<()> {
        let prefix = ROLES.iter().find(|(r, _)| *r == role).ok_or("Unsupported fan setting")?.1;
        let topic = s(c, &format!("{prefix}command_topic"))
            .ok_or_else(|| Error::invalid("This fan does not support that control"))?;
        let payload = control_command(s(c, &format!("{prefix}command_template")), &raw)?;
        plan.messages.push((topic.into(), payload));
        if optimistic(c, role) {
            plan.updates.insert(role.into(), reported);
        }
        Ok(())
    };
    match service {
        "turn_on" | "turn_off" | "set_percentage" | "increase_speed" | "decrease_speed" => {
            if service == "set_percentage" && pct.is_none() {
                return Err(Error::invalid("Set percentage needs a percentage"));
            }
            if pct.is_some() && !has(c, "percentage_") {
                return Err(Error::invalid("This fan has no speed control"));
            }
            let on = service != "turn_off" && pct != Some(0.0);
            if !on {
                add("state", p(c, "payload_off", "OFF"), "OFF".into())?;
            } else {
                if service == "turn_on" || values.get("state").is_none_or(|v| v != "ON") {
                    add("state", p(c, "payload_on", "ON"), "ON".into())?;
                }
                if let Some(pct) = pct {
                    let (lo, hi) = range(c);
                    let speed = ((lo - 1) as f64 + (hi - lo + 1) as f64 * pct / 100.0).ceil() as i64;
                    add("pct", speed.to_string(), pct.round().to_string())?;
                }
                if let Some(preset) = preset {
                    add("preset", preset.into(), preset.into())?;
                }
            }
        }
        "set_preset_mode" => {
            let preset = preset.ok_or("Set preset needs a preset mode")?;
            add("preset", preset.into(), preset.into())?;
        }
        "set_direction" => {
            let dir = data
                .get("direction")
                .and_then(Value::as_str)
                .filter(|d| matches!(*d, "forward" | "reverse"))
                .ok_or("Direction must be forward or reverse")?;
            add("direction", dir.into(), dir.into())?;
        }
        "oscillate" => {
            let on = data.get("oscillating").and_then(Value::as_bool).ok_or("Oscillating must be true or false")?;
            add(
                "oscillation",
                if on {
                    p(c, "payload_oscillation_on", "oscillate_on")
                } else {
                    p(c, "payload_oscillation_off", "oscillate_off")
                },
                on.to_string(),
            )?;
        }
        _ => return Err(Error::invalid("Unsupported fan action")),
    }
    Ok(plan)
}

pub fn optimistic(c: &Value, role: &str) -> bool {
    ROLES
        .iter()
        .find(|(name, _)| *name == role)
        .is_some_and(|(_, prefix)| c["optimistic"] == true || s(c, &format!("{prefix}state_topic")).is_none())
}
