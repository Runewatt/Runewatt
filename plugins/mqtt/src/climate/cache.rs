//! Recover writable thermostat estimates; measured readings always need device evidence.
use super::*;
use crate::Readings;
use runewatt_plugin_sdk::serde_json;
fn field(c: &Value, role: &str) -> bool {
    FIELDS.iter().find(|f| f.0 == role).is_some_and(|f| !f.3.is_empty() && has(c, f.3) && optimistic(c, role))
}
fn keep(c: &Value, role: &str) -> bool {
    match role {
        "last_mode" => field(c, "mode"),
        "setpoints" => ["temp", "low", "high"].iter().any(|role| field(c, role)),
        _ => field(c, role),
    }
}
pub fn enabled(c: &Value) -> bool {
    FIELDS.iter().any(|f| field(c, f.0))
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
pub fn unknown(c: &Value, values: &mut Readings) {
    for (role, _, _, _, _) in FIELDS {
        if field(c, role) {
            values.insert((*role).into(), if *role == "preset" { "none" } else { "None" }.into());
        }
    }
}
pub fn signature(c: &Value) -> Value {
    let mut contract = serde_json::Map::new();
    for (_, topic, template, prefix, _) in FIELDS {
        for key in [*topic, *template] {
            contract.insert(key.into(), c[key].clone());
        }
        if !prefix.is_empty() {
            for suffix in ["command_topic", "command_template"] {
                let key = format!("{prefix}_{suffix}");
                contract.insert(key.clone(), c[&key].clone());
            }
        }
    }
    for key in [
        "value_template",
        "optimistic",
        "temperature_unit",
        "min_temp",
        "max_temp",
        "initial",
        "temp_step",
        "precision",
        "min_humidity",
        "max_humidity",
        "modes",
        "fan_modes",
        "preset_modes",
        "swing_modes",
        "swing_horizontal_modes",
        "power_command_topic",
        "power_command_template",
        "payload_on",
        "payload_off",
    ] {
        contract.insert(key.into(), c[key].clone());
    }
    Value::Object(contract)
}
fn valid(c: &Value, role: &str, value: &str) -> bool {
    if !keep(c, role) {
        return false;
    }
    match role {
        "last_mode" => value != "off" && choices(c, "mode").iter().any(|mode| mode == value),
        "setpoints" => match value {
            "single" => has(c, "temperature") || s(c, "temperature_state_topic").is_some(),
            "range" => ["temperature_low", "temperature_high"]
                .iter()
                .any(|prefix| has(c, prefix) || s(c, &format!("{prefix}_state_topic")).is_some()),
            _ => false,
        },
        "mode" | "fan" | "preset" | "swing" | "horizontal" => {
            (value == "None" && role != "preset") || choices(c, role).iter().any(|choice| choice == value)
        }
        "temp" | "low" | "high" | "humidity" => {
            value == "None"
                || value.parse::<f64>().is_ok_and(|n| {
                    let (lo, hi) = if role == "humidity" {
                        (0.0, 100.0)
                    } else {
                        (if fahrenheit(c) { -459.67 } else { -273.15 }, 10000.0)
                    };
                    n.is_finite() && n >= lo && n <= hi
                })
        }
        _ => false,
    }
}
pub fn restore(c: &Value, saved: &Value, values: &mut Readings) -> Result<()> {
    let fields: BTreeMap<String, String> = serde_json::from_value(saved.clone())?;
    if fields.len() > FIELDS.len() + 2 || fields.iter().any(|(role, value)| !valid(c, role, value)) {
        bail!("Stored climate fields are invalid");
    }
    values.extend(fields);
    Ok(())
}
