//! Fan estimates recover in native units; reported fields still need fresh evidence.
use super::*;
use crate::Readings;
use runewatt_plugin_sdk::serde_json;

fn keep(c: &Value, role: &str) -> bool {
    ROLES.iter().find(|(name, _)| *name == role).is_some_and(|(_, prefix)| has(c, prefix)) && optimistic(c, role)
}
pub fn enabled(c: &Value) -> bool {
    ROLES.iter().any(|(role, _)| keep(c, role))
}
pub fn fields(c: &Value, values: &Readings) -> BTreeMap<String, String> {
    values.iter().filter(|(role, _)| keep(c, role)).map(|(k, v)| (k.clone(), v.clone())).collect()
}
pub fn retain(c: &Value, values: &mut Readings) {
    let discarded: Vec<_> = values.keys().filter(|role| !keep(c, role)).cloned().collect();
    for role in discarded {
        values.remove(&role);
    }
}
pub fn signature(c: &Value) -> Value {
    let mut contract = serde_json::Map::new();
    for (_, prefix) in ROLES {
        for suffix in ["command_topic", "state_topic", "command_template", "value_template"] {
            let key = if prefix.is_empty() && suffix == "value_template" {
                "state_value_template".into()
            } else {
                format!("{prefix}{suffix}")
            };
            contract.insert(key.clone(), c[&key].clone());
        }
    }
    for key in [
        "optimistic",
        "payload_on",
        "payload_off",
        "payload_oscillation_on",
        "payload_oscillation_off",
        "payload_reset_percentage",
        "payload_reset_preset_mode",
        "speed_range_min",
        "speed_range_max",
        "preset_modes",
    ] {
        contract.insert(key.into(), c[key].clone());
    }
    Value::Object(contract)
}
fn valid(c: &Value, role: &str, value: &str) -> bool {
    keep(c, role)
        && match role {
            "state" => matches!(value, "ON" | "OFF" | "None"),
            "pct" => value == "None" || value.parse::<u8>().is_ok_and(|n| n <= 100),
            "preset" => {
                value.is_empty() || c["preset_modes"].as_array().is_some_and(|list| list.iter().any(|v| v == value))
            }
            "direction" => matches!(value, "forward" | "reverse"),
            "oscillation" => matches!(value, "true" | "false"),
            _ => false,
        }
}
pub fn restore(c: &Value, saved: &Value, values: &mut Readings) -> Result<()> {
    let fields: BTreeMap<String, String> = serde_json::from_value(saved.clone())?;
    if fields.len() > ROLES.len() || fields.iter().any(|(role, value)| !valid(c, role, value)) {
        bail!("Stored fan fields are invalid");
    }
    values.extend(fields);
    Ok(())
}
