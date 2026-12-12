//! Tag readers expose a scan observer; the host binds scans to their registry device.
use super::{Readings, actions, devices, s, triggers};
use runewatt_plugin_sdk::{host_info, prelude::*};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
pub fn observer_id(id: &str) -> String {
    format!("mqtt-tag-scanner:{:x}", Sha256::digest(id.as_bytes()))
}
pub fn valid(c: &Value) -> bool {
    s(c, "topic").is_some_and(triggers::valid_filter)
        && c.get("value_template").is_none_or(Value::is_string)
        && c.get("device").filter(|v| !v.is_null()).is_none_or(|v| devices::parse(v).is_some())
        && c.get("unique_id").is_none_or(|v| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 255))
}
pub fn receive(values: &mut Readings, text: &str) -> Result<Option<String>> {
    let tag = text.trim();
    if tag.is_empty() || tag.len() > 255 || tag.chars().any(char::is_control) {
        return Ok(None);
    }
    values.insert("state".into(), actions::recorded(values)?);
    values.insert("tag_id".into(), tag.into());
    Ok(Some(tag.into()))
}
pub fn render(values: &BTreeMap<String, String>) -> (String, Value) {
    (
        values.get("state").cloned().unwrap_or_else(|| "unknown".into()),
        json!({"tag_scanner":true,"event_types":["tag_scanned"],
        "event_type":values.get("tag_id").map(|_|"tag_scanned"),"tag_id":values.get("tag_id"),
        "mqtt_tag_error":if host_info::has_feature("tag-scans") { Value::Null } else { json!("Update Runewatt to use tag automations with this reader.") }}),
    )
}
