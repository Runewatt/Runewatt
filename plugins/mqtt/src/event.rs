//! MQTT event entities: bounded JSON events and distinct receipt timestamps.
use super::{attributes, readings::Readings, s, triggers};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;

fn types(c: &Value) -> Option<Vec<&str>> {
    match c.get("event_types")? {
        Value::String(s) => Some(vec![s]),
        Value::Array(a) if a.len() <= 64 => a.iter().map(Value::as_str).collect(),
        _ => None,
    }
}

pub fn normalize(c: &mut Value) {
    if let Some(class) = s(c, "device_class") {
        c["device_class"] = json!(class.to_ascii_lowercase());
    }
    if let Some(kind) = c["event_types"].as_str() {
        c["event_types"] = json!([kind]);
    }
}

pub fn valid(c: &Value) -> bool {
    if s(c, "state_topic").is_none_or(|t| !triggers::valid_filter(t))
        || c.get("device_class").is_some_and(|v| {
            v.as_str().is_none_or(|s| !["button", "doorbell", "motion"].contains(&s.to_ascii_lowercase().as_str()))
        })
        || c["event_types"].to_string().len() > 1024
        || c.get("unique_id").is_some_and(|v| v.as_str().is_none_or(|s| s.is_empty() || s.len() > 255 || reserved(s)))
    {
        return false;
    }
    let Some(types) = types(c) else { return false };
    types.iter().all(|t| !t.is_empty() && t.len() <= 128 && !t.chars().any(char::is_control))
        && types.iter().collect::<std::collections::BTreeSet<_>>().len() == types.len()
}

pub fn reserved(id: &str) -> bool {
    id.starts_with("mqtt-trigger:") || id.starts_with("mqtt-connection:") || id.starts_with("mqtt-tag-scanner:")
}

pub fn receive(c: &Value, values: &mut Readings, payload: &str, now: u64) -> bool {
    // Together with the separate 8 KiB attributes snapshot and 1 KiB type list,
    // this leaves space for metadata within the host's attribute budget.
    if payload.len() > 2048 {
        return false;
    }
    let Some(mut data) = attributes::parse(payload) else { return false };
    let kind = match data.get("event_type") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => if *b { "True" } else { "False" }.into(),
        Some(Value::Null) => "None".into(),
        _ => return false,
    };
    if !types(c).is_some_and(|types| types.contains(&kind.as_str())) {
        return false;
    }
    data["event_type"] = json!(kind);
    data.as_object_mut().unwrap().remove("event_types");
    data.as_object_mut().unwrap().remove("device_triggers");
    let encoded = data.to_string();
    // Numeric exponent notation can expand substantially when normalized. Bound
    // the stored form too, so accepted reports always fit the restoration budget.
    if encoded.len() > 2048 {
        return false;
    }
    let previous =
        values.get("state").and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|t| t.timestamp_millis());
    let now = (now.min(i64::MAX as u64) as i64).max(previous.map_or(0, |t| t.saturating_add(1)));
    let Some(at) = chrono::DateTime::from_timestamp_millis(now) else { return false };
    values.insert("state".into(), at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    values.insert("event".into(), encoded);
    true
}

pub fn render(c: &Value, values: &Readings) -> (String, Value) {
    let mut data =
        values.get("event").and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or(json!({"event_type":null}));
    data["event_types"] = json!(types(c).unwrap_or_default());
    (values.get("state").cloned().unwrap_or_else(|| "unknown".into()), data)
}
