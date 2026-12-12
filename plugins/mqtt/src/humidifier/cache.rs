//! Preserve humidifier settings independently from measured humidity and action.
use super::*;
use runewatt_plugin_sdk::serde_json;
const ROLES: &[(&str, &str)] = &[("state", ""), ("humidity", "target_humidity_"), ("mode", "mode_")];
fn keep(c: &Value, role: &str) -> bool {
    ROLES.iter().find(|(name, _)| *name == role).is_some_and(|(_, prefix)| {
        s(c, &format!("{prefix}command_topic")).is_some()
            && optimistic(c, &format!("{prefix}state_topic"))
            && (role != "mode" || features(c) & 1 != 0)
    })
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
    for (_, topic, template) in FIELDS {
        for key in [*topic, *template] {
            contract.insert(key.into(), c[key].clone());
        }
    }
    for (_, prefix) in ROLES {
        for suffix in ["command_topic", "command_template"] {
            let key = format!("{prefix}{suffix}");
            contract.insert(key.clone(), c[&key].clone());
        }
    }
    for key in [
        "optimistic",
        "device_class",
        "modes",
        "min_humidity",
        "max_humidity",
        "payload_on",
        "payload_off",
        "payload_reset_humidity",
        "payload_reset_mode",
    ] {
        contract.insert(key.into(), c[key].clone());
    }
    Value::Object(contract)
}
fn valid(c: &Value, role: &str, value: &str) -> bool {
    keep(c, role)
        && match role {
            "state" => matches!(value, "on" | "off" | "unknown"),
            "mode" => {
                value.is_empty() || c["modes"].as_array().is_some_and(|modes| modes.iter().any(|mode| mode == value))
            }
            "humidity" => {
                value.is_empty()
                    || value.parse::<f64>().is_ok_and(|n| {
                        let (min, max) = range(c);
                        n.is_finite() && (min..=max).contains(&n)
                    })
            }
            _ => false,
        }
}
pub fn restore(c: &Value, saved: &Value, values: &mut Readings) -> Result<()> {
    let fields: BTreeMap<String, String> = serde_json::from_value(saved.clone())?;
    if fields.len() > ROLES.len() || fields.iter().any(|(role, value)| !valid(c, role, value)) {
        bail!("Stored humidifier fields are invalid");
    }
    values.extend(fields);
    Ok(())
}
