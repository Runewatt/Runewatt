//! MQTT water-heater reports and independently acknowledged control plans.
use super::{CommandPlan, Readings, climate, p, s, tpl, triggers};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

pub(super) mod cache;

pub const FIELDS: &[(&str, &str, &str)] = &[
    ("mode", "mode_state_topic", "mode_state_template"),
    ("temperature", "temperature_state_topic", "temperature_state_template"),
    ("current_temperature", "current_temperature_topic", "current_temperature_template"),
];
pub fn normalize(c: &mut Value) {
    climate::default_unit(c);
    if c.get("modes").is_none() {
        c["modes"] = json!(["eco", "electric", "gas", "heat_pump", "high_demand", "performance", "off"]);
    } else if c["modes"].is_string() {
        c["modes"] = json!([c["modes"].clone()]);
    }
}
fn fahrenheit(c: &Value) -> bool {
    matches!(s(c, "temperature_unit"), Some("F" | "°F"))
}
pub fn range(c: &Value) -> (f64, f64) {
    (
        c["min_temp"].as_f64().unwrap_or(if fahrenheit(c) { 110.0 } else { 130.0 / 3.0 }),
        c["max_temp"].as_f64().unwrap_or(if fahrenheit(c) { 140.0 } else { 60.0 }),
    )
}
fn has(c: &Value, role: &str) -> bool {
    s(c, &format!("{role}_command_topic")).is_some()
}
fn optimistic(c: &Value, role: &str) -> bool {
    c["optimistic"] == true || s(c, &format!("{role}_state_topic")).is_none()
}
pub fn features(c: &Value) -> u32 {
    u32::from(has(c, "temperature")) | (u32::from(has(c, "mode")) << 1) | (u32::from(has(c, "power")) << 3)
}
pub fn valid(c: &Value) -> bool {
    if ["temperature", "mode", "power"].iter().any(|role| {
        c.get(format!("{role}_command_topic"))
            .is_some_and(|v| v.as_str().is_none_or(|t| t.is_empty() || t.len() > 65535 || t.contains(['+', '#', '\0'])))
    }) || FIELDS
        .iter()
        .any(|(_, topic, _)| c.get(*topic).is_some_and(|v| v.as_str().is_none_or(|t| !triggers::valid_filter(t))))
        || ["optimistic", "retain"].iter().any(|k| c.get(*k).is_some_and(|v| !v.is_boolean()))
        || !matches!(s(c, "temperature_unit"), Some("C" | "F" | "°C" | "°F"))
        || FIELDS
            .iter()
            .map(|f| f.2)
            .chain([
                "value_template",
                "temperature_command_template",
                "mode_command_template",
                "power_command_template",
            ])
            .any(|k| c.get(k).is_some_and(|v| !v.is_string()))
    {
        return false;
    }
    let (min, max) = range(c);
    let floor = if fahrenheit(c) { -459.67 } else { -273.15 };
    if ["min_temp", "max_temp", "initial", "precision"]
        .iter()
        .any(|k| c.get(*k).is_some_and(|v| v.as_f64().is_none_or(|n| !n.is_finite())))
        || min < floor
        || max > 10000.0
        || min >= max
        || c["initial"].as_f64().is_some_and(|n| !(min..=max).contains(&n))
        || c["precision"].as_f64().is_some_and(|n| !matches!(n, 0.1 | 0.5 | 1.0))
    {
        return false;
    }
    if ["payload_on", "payload_off"].iter().any(|k| {
        c.get(*k).is_some_and(|v| v.as_str().is_none_or(|t| t.is_empty() || t.len() > 1024 || t.contains('\0')))
    }) || p(c, "payload_on", "ON") == p(c, "payload_off", "OFF")
    {
        return false;
    }
    c["modes"].as_array().is_some_and(|modes| {
        modes.len() <= 64
            && c["modes"].to_string().len() <= 4096
            && (!has(c, "mode") || !modes.is_empty())
            && modes.iter().enumerate().all(|(i, v)| {
                v.as_str()
                    .is_some_and(|m| !m.is_empty() && m.len() <= 128 && m != "None" && !m.chars().any(char::is_control))
                    && !modes[..i].contains(v)
            })
    })
}
pub fn receive(c: &Value, values: &mut Readings, role: &str, text: &str) -> bool {
    if text.trim().is_empty() || !FIELDS.iter().any(|f| f.0 == role) {
        return false;
    }
    let value = if text == "None" {
        "None".into()
    } else if role == "mode" {
        if !c["modes"].as_array().is_some_and(|a| a.iter().any(|v| v == text)) {
            return false;
        }
        text.into()
    } else {
        let Ok(n) = text.trim().parse::<f64>() else { return false };
        let floor = if fahrenheit(c) { -459.67 } else { -273.15 };
        // Reports may legitimately be outside the command range, e.g. a cold tank.
        if !n.is_finite() || !(floor..=10000.0).contains(&n) {
            return false;
        }
        n.to_string()
    };
    values.insert(role.into(), value);
    true
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let (min, max) = range(c);
    let precision = c["precision"].as_f64().unwrap_or(if fahrenheit(c) { 1.0 } else { 0.1 });
    let mut attrs = json!({"min_temp":min,"max_temp":max,"precision":precision,
        "temperature_unit":if fahrenheit(c) {"°F"} else {"°C"},"operation_list":c["modes"],
        "operation_mode":null,"temperature":null,"current_temperature":null,
        "assumed_state":(["mode","temperature"].iter().any(|r| has(c,r) && optimistic(c,r)))});
    for role in ["temperature", "current_temperature"] {
        let n = values.get(role).and_then(|v| v.parse::<f64>().ok()).or_else(|| {
            (role == "temperature" && !values.contains_key(role) && has(c, role) && optimistic(c, role)).then(|| {
                c["initial"].as_f64().unwrap_or(if fahrenheit(c) { 110.0 } else { 130.0 / 3.0 }).clamp(min, max)
            })
        });
        attrs[role] = n.map_or(Value::Null, |n| json!(n));
    }
    let mode = values.get("mode").filter(|v| *v != "None").cloned().or_else(|| {
        (!values.contains_key("mode")
            && has(c, "mode")
            && optimistic(c, "mode")
            && c["modes"].as_array().is_some_and(|a| a.iter().any(|m| m == "off")))
        .then(|| "off".into())
    });
    attrs["operation_mode"] = mode.as_ref().map_or(Value::Null, |m| json!(m));
    (mode.unwrap_or_else(|| "unknown".into()), attrs)
}
pub fn command(
    c: &Value,
    _values: &BTreeMap<String, String>,
    service: &str,
    data: &Value,
    entity_id: &str,
) -> Result<CommandPlan> {
    let data = data.as_object().ok_or("Water heater data must be an object")?;
    if data.keys().any(|k| {
        !matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id")
            && !matches!(
                (service, k.as_str()),
                ("set_temperature", "temperature" | "operation_mode") | ("set_operation_mode", "operation_mode")
            )
    }) {
        bail!("Unsupported field for this water heater action; nothing was sent");
    }
    let mut plan = CommandPlan { messages: vec![], updates: BTreeMap::new() };
    let mut add = |role: &str, raw: String| -> Result<()> {
        let topic = s(c, &format!("{role}_command_topic")).ok_or("Water heater has no topic for this control")?;
        let payload = match s(c, &format!("{role}_command_template")) {
            Some(t) => tpl::render_variables(t, &raw, &json!({"entity_id":entity_id}))
                .ok_or("Unsupported or invalid water heater command template; nothing was sent")?,
            None => raw.clone(),
        };
        plan.messages.push((topic.into(), payload));
        // Power has no report channel or unambiguous resulting operation mode.
        if role != "power" && optimistic(c, role) {
            plan.updates.insert(role.into(), raw);
        }
        Ok(())
    };
    if service == "set_operation_mode" || (service == "set_temperature" && data.contains_key("operation_mode")) {
        let mode = data
            .get("operation_mode")
            .and_then(Value::as_str)
            .filter(|m| c["modes"].as_array().is_some_and(|a| a.iter().any(|v| v == *m)))
            .ok_or("Choose an advertised water heater operation mode")?;
        add("mode", mode.into())?;
    }
    match service {
        "set_temperature" => {
            let (min, max) = range(c);
            let n = data
                .get("temperature")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && (min..=max).contains(n))
                .ok_or("Temperature must be a number inside the advertised range")?;
            add("temperature", n.to_string())?;
        }
        "set_operation_mode" => {}
        "turn_on" => add("power", p(c, "payload_on", "ON"))?,
        "turn_off" => add("power", p(c, "payload_off", "OFF"))?,
        _ => bail!("Unsupported water heater action"),
    }
    Ok(plan)
}
