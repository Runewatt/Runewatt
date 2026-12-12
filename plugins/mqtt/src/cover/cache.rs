//! Cover estimates and learned combined-report capability, without command replay.
use super::*;
use crate::Readings;
const ROLES: &[&str] = &["state", "pos", "tilt", "stopped", "tilt_reported"];
fn combined(c: &Value) -> bool {
    s(c, "position_topic").is_some() && s(c, "tilt_status_topic").is_none() && features(c) & 128 != 0
}
fn keep(c: &Value, values: &BTreeMap<String, String>, role: &str) -> bool {
    let f = features(c);
    match role {
        "state" => optimistic(c) && f & 7 != 0,
        "pos" => optimistic(c) && (f & 4 != 0 || (f & 3 != 0 && s(c, "position_topic").is_some())),
        "tilt" => f & 128 != 0 && tilt_optimistic(c, values),
        "stopped" => optimistic(c) && f & 7 != 0 && s(c, "position_topic").is_some(),
        "tilt_reported" => combined(c),
        _ => false,
    }
}
pub fn enabled(c: &Value) -> bool {
    let empty = BTreeMap::new();
    ROLES.iter().any(|role| keep(c, &empty, role))
}
pub fn fields(c: &Value, values: &Readings) -> BTreeMap<String, String> {
    values.iter().filter(|(role, _)| keep(c, values, role)).map(|(k, v)| (k.clone(), v.clone())).collect()
}
pub fn retain(c: &Value, values: &mut Readings) {
    let discarded: Vec<_> = values.keys().filter(|role| !keep(c, values, role)).cloned().collect();
    for role in discarded {
        values.remove(&role);
    }
}
pub fn signature(c: &Value) -> Value {
    let mut contract = serde_json::Map::new();
    // Missing payloads enable default controls; explicit null disables them.
    contract.insert("features".into(), json!(features(c)));
    for key in [
        "command_topic",
        "command_template",
        "state_topic",
        "value_template",
        "set_position_topic",
        "set_position_template",
        "position_topic",
        "position_template",
        "tilt_command_topic",
        "tilt_command_template",
        "tilt_status_topic",
        "tilt_status_template",
        "optimistic",
        "tilt_optimistic",
        "payload_open",
        "payload_close",
        "payload_stop",
        "payload_stop_tilt",
        "state_open",
        "state_closed",
        "state_opening",
        "state_closing",
        "state_stopped",
        "position_closed",
        "position_open",
        "tilt_min",
        "tilt_max",
        "tilt_opened_value",
        "tilt_closed_value",
        "open_tilt_position",
        "closed_tilt_positions",
        "tilt_start_angle",
        "tilt_end_angle",
    ] {
        contract.insert(key.into(), c[key].clone());
    }
    Value::Object(contract)
}
pub fn restore(c: &Value, saved: &Value, values: &mut Readings) -> Result<()> {
    let fields: BTreeMap<String, String> = serde_json::from_value(saved.clone())?;
    if fields.len() > ROLES.len()
        || fields.iter().any(|(role, value)| {
            !keep(c, &fields, role)
                || !match role.as_str() {
                    "state" => matches!(value.as_str(), "open" | "closed" | "opening" | "closing" | "unknown"),
                    "pos" | "tilt" => value.parse::<f64>().is_ok_and(|n| n.is_finite() && (0.0..=100.0).contains(&n)),
                    "stopped" => value == "true" && fields.contains_key("state"),
                    "tilt_reported" => value == "true",
                    _ => false,
                }
        })
    {
        bail!("Stored cover fields are invalid");
    }
    values.extend(fields);
    Ok(())
}
