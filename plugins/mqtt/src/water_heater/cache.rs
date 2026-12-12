//! Recover estimated water-heater settings without reusing tank measurements.
use super::*;
use runewatt_plugin_sdk::serde_json;
const ROLES: &[&str] = &["mode", "temperature"];
fn keep(c: &Value, role: &str) -> bool {
    ROLES.contains(&role) && has(c, role) && optimistic(c, role)
}
pub fn enabled(c: &Value) -> bool {
    ROLES.iter().any(|role| keep(c, role))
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
    for role in ROLES {
        if keep(c, role) {
            values.insert((*role).into(), "None".into());
        }
    }
}
pub fn signature(c: &Value) -> Value {
    let mut contract = serde_json::Map::new();
    for (_, topic, template) in FIELDS {
        for key in [*topic, *template] {
            contract.insert(key.into(), c[key].clone());
        }
    }
    for prefix in ["mode", "temperature", "power"] {
        for suffix in ["command_topic", "command_template"] {
            let key = format!("{prefix}_{suffix}");
            contract.insert(key.clone(), c[&key].clone());
        }
    }
    for key in [
        "value_template",
        "optimistic",
        "temperature_unit",
        "modes",
        "min_temp",
        "max_temp",
        "initial",
        "precision",
        "payload_on",
        "payload_off",
    ] {
        contract.insert(key.into(), c[key].clone());
    }
    Value::Object(contract)
}
fn valid(c: &Value, role: &str, value: &str) -> bool {
    keep(c, role)
        && (value == "None"
            || match role {
                "mode" => c["modes"].as_array().is_some_and(|modes| modes.iter().any(|mode| mode == value)),
                "temperature" => value.parse::<f64>().is_ok_and(|n| {
                    n.is_finite() && ((if fahrenheit(c) { -459.67 } else { -273.15 })..=10000.0).contains(&n)
                }),
                _ => false,
            })
}
pub fn restore(c: &Value, saved: &Value, values: &mut Readings) -> Result<()> {
    let fields: BTreeMap<String, String> = serde_json::from_value(saved.clone())?;
    if fields.len() > ROLES.len() || fields.iter().any(|(role, value)| !valid(c, role, value)) {
        bail!("Stored water heater fields are invalid");
    }
    values.extend(fields);
    Ok(())
}
