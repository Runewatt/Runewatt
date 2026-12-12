//! Recover accepted valve estimates without sending movement commands.
use super::*;
const ROLES: &[&str] = &["state", "position", "last_direction"];
pub fn enabled(c: &Value) -> bool {
    features(c) & 7 != 0 && (c["optimistic"] == true || s(c, "state_topic").is_none())
}
fn keep(c: &Value, role: &str) -> bool {
    enabled(c)
        && match role {
            "state" | "last_direction" => true,
            "position" => positioned(c),
            _ => false,
        }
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
    // Explicit null disables a control; missing payloads enable the defaults.
    contract.insert("features".into(), json!(features(c)));
    for key in [
        "command_topic",
        "command_template",
        "state_topic",
        "value_template",
        "optimistic",
        "reports_position",
        "device_class",
        "position_closed",
        "position_open",
        "payload_open",
        "payload_close",
        "payload_stop",
        "state_open",
        "state_closed",
        "state_opening",
        "state_closing",
    ] {
        contract.insert(key.into(), c[key].clone());
    }
    Value::Object(contract)
}
pub fn restore(c: &Value, saved: &Value, values: &mut Readings) -> Result<()> {
    let fields: BTreeMap<String, String> = serde_json::from_value(saved.clone())?;
    if fields.len() > ROLES.len()
        || fields.iter().any(|(role, value)| {
            !keep(c, role)
                || !match role.as_str() {
                    "state" => {
                        matches!(value.as_str(), "open" | "closed" | "opening" | "closing" | "unknown")
                            || (positioned(c) && value.is_empty())
                    }
                    "position" => value.parse::<u32>().is_ok_and(|n| n <= 100),
                    "last_direction" => matches!(value.as_str(), "opening" | "closing"),
                    _ => false,
                }
        })
    {
        bail!("Stored valve fields are invalid");
    }
    values.extend(fields);
    Ok(())
}
