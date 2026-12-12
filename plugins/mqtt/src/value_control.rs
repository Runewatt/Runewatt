//! Validated number/select/text plans, executed with the other MQTT controls.
use super::{CommandPlan, control_command, s};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

pub fn command(component: &str, c: &Value, service: &str, data: &Value) -> Result<CommandPlan> {
    let field = match (component, service) {
        ("number" | "text", "set_value") => "value",
        ("select", "select_option") => "option",
        _ => bail!("unsupported MQTT value-control service"),
    };
    if data
        .as_object()
        .is_none_or(|m| m.keys().any(|k| k != field && !matches!(k.as_str(), "entity_id" | "device_id" | "area_id")))
    {
        bail!("unsupported value-control command field; nothing was sent");
    }
    let value = match component {
        "number" => {
            let value = data[field].as_f64().filter(|v| v.is_finite()).ok_or("set_value needs a finite value")?;
            let min = c["min"].as_f64().unwrap_or(1.0);
            let max = c["max"].as_f64().unwrap_or(100.0);
            let step = c["step"].as_f64().unwrap_or(1.0);
            let steps = (value - min) / step;
            if value < min || value > max || step <= 0.0 || !steps.is_finite() || (steps - steps.round()).abs() > 1e-6 {
                bail!("value must fit the advertised range and step");
            }
            value.to_string()
        }
        "select" => {
            let option = data[field].as_str().ok_or("select_option needs option")?;
            if !c["options"].as_array().is_some_and(|options| options.iter().any(|o| o.as_str() == Some(option))) {
                bail!("option must be one of the advertised choices");
            }
            option.into()
        }
        _ => {
            let value = data[field].as_str().ok_or("set_value needs text")?;
            let len = value.chars().count() as u64;
            if len < c["min"].as_u64().unwrap_or(0) || len > c["max"].as_u64().unwrap_or(255) {
                bail!("text must fit the advertised length limits");
            }
            if let Some(pattern) = s(c, "pattern") {
                let re = regex_lite::Regex::new(pattern).map_err(|_| Error::invalid("unsupported text pattern"))?;
                if !re.is_match(value) {
                    bail!("text does not match the advertised pattern");
                }
            }
            value.into()
        }
    };
    let topic = s(c, "command_topic").ok_or("This control has no command topic")?;
    let payload = control_command(s(c, "command_template"), &value)?;
    let mut plan = CommandPlan { messages: vec![(topic.into(), payload)], updates: BTreeMap::new() };
    if s(c, "state_topic").is_none() || c["optimistic"] == true {
        plan.updates.insert("state".into(), value);
    }
    Ok(plan)
}
