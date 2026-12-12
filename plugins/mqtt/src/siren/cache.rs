//! Preserve accepted siren state and options without replaying sound commands.
use super::*;
const ROLES: &[(&str, u32)] = &[("state", 3), ("tone", 4), ("volume_level", 8), ("duration", 16)];
pub fn enabled(c: &Value) -> bool {
    optimistic(c)
}
fn keep(c: &Value, role: &str) -> bool {
    enabled(c) && ROLES.iter().any(|(name, bit)| *name == role && features(c) & bit != 0)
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
    for key in [
        "command_topic",
        "command_template",
        "command_off_template",
        "state_topic",
        "state_value_template",
        "optimistic",
        "payload_on",
        "payload_off",
        "state_on",
        "state_off",
        "available_tones",
        "support_volume_set",
        "support_duration",
    ] {
        contract.insert(key.into(), c[key].clone());
    }
    Value::Object(contract)
}
pub fn restore(c: &Value, saved: &Value, values: &mut Readings) -> Result<()> {
    let fields: BTreeMap<String, String> = serde_json::from_value(saved.clone())?;
    if fields.len() > ROLES.len() || fields.keys().any(|role| !keep(c, role)) {
        bail!("Stored siren fields are invalid");
    }
    let mut params = serde_json::Map::new();
    for (role, value) in &fields {
        if role == "state" {
            if !matches!(value.as_str(), "on" | "off" | "unknown") {
                bail!("Stored siren state is invalid");
            }
        } else {
            params.insert(role.clone(), serde_json::from_str(value)?);
        }
    }
    let normalized = parameters(c, &params, true)?;
    // Cached tones retain their numeric/string identity; command coercion is not restoration.
    if normalized.iter().any(|(key, value)| params.get(key) != Some(value)) {
        bail!("Stored siren parameters are not normalized");
    }
    values.extend(fields);
    Ok(())
}
