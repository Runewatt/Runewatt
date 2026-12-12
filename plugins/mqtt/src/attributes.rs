//! Bounded JSON attribute snapshots. Discovery owns identity and capabilities.
use runewatt_plugin_sdk::{Value, serde_json};

pub fn parse(payload: &str) -> Option<Value> {
    let mut value = parse_report(payload)?;
    value.as_object_mut()?.retain(|key, _| !protected(key));
    Some(value)
}

pub fn parse_report(payload: &str) -> Option<Value> {
    // Leave room for platform attributes within the host's 16 KiB / 128 KiB heap
    // limits. A compact array can cost far more memory than its wire size.
    if payload.len() > 8 * 1024 {
        return None;
    }
    let value: Value = serde_json::from_str(payload).ok()?;
    let mut stack = vec![(&value, 0)];
    let mut nodes = 0;
    while let Some((v, depth)) = stack.pop() {
        nodes += 1;
        if nodes > 256 || depth > 16 {
            return None;
        }
        match v {
            Value::Array(a) => stack.extend(a.iter().map(|v| (v, depth + 1))),
            Value::Object(m) => stack.extend(m.values().map(|v| (v, depth + 1))),
            _ => {}
        }
    }
    value.as_object()?;
    Some(value)
}

pub(super) fn protected(key: &str) -> bool {
    matches!(
        key,
        "available"
            | "mqtt_group"
            | "mqtt_group_unresolved"
            | "mqtt_group_error"
            | "mqtt_template_errors"
            | "mqtt_restore_error"
            | "device_info"
            | "device_triggers"
            | "event_types"
            | "entity_category"
            | "entity_id"
            | "entity_registry_enabled_default"
            | "extra_state_attributes"
            | "force_update"
            | "should_poll"
            | "state"
            | "unique_id"
            | "assumed_state"
            | "device_class"
            | "entity_picture"
            | "friendly_name"
            | "icon"
            | "supported_features"
            | "unit_of_measurement"
            | "state_class"
    )
}

pub fn merge(extra: &Value, platform: Value) -> Value {
    let mut attrs = extra.as_object().cloned().unwrap_or_default();
    // Platform readings and control ranges always win over extra attributes.
    attrs.extend(platform.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.clone())));
    Value::Object(attrs)
}
