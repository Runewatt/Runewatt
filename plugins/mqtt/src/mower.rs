//! MQTT lawn mower activities, capability-bound commands and restored estimates.
use super::{Cfg, CommandPlan, Readings, s, tpl, triggers};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
const ACTIONS: &[(&str, u32, &str)] =
    &[("start_mowing", 1, "mowing"), ("pause", 2, "paused"), ("dock", 4, "docked"), ("stop", 8, "idle")];
pub fn optimistic(c: &Value) -> bool {
    c["optimistic"] == true || s(c, "activity_state_topic").is_none()
}
fn activity(s: &str) -> bool {
    matches!(s, "mowing" | "paused" | "docked" | "returning" | "idle" | "error")
}
pub fn features(c: &Value) -> u32 {
    ACTIONS.iter().filter(|(a, _, _)| s(c, &format!("{a}_command_topic")).is_some()).map(|(_, bit, _)| bit).sum()
}
pub fn valid(c: &Value) -> bool {
    if c.get("activity_state_topic").is_some_and(|v| v.as_str().is_none_or(|s| !triggers::valid_filter(s)))
        || c.get("activity_value_template").is_some_and(|v| !v.is_string())
        || ["optimistic", "retain"].iter().any(|k| c.get(*k).is_some_and(|v| !v.is_boolean()))
    {
        return false;
    }
    ACTIONS.iter().all(|(a, _, _)| {
        c.get(format!("{a}_command_topic")).is_none_or(|v| {
            v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 65535 && !s.contains(['+', '#', '\0']))
        }) && c.get(format!("{a}_command_template")).is_none_or(Value::is_string)
    })
}
pub fn receive(_: &Value, values: &mut Readings, role: &str, text: &str) -> bool {
    if role != "state" {
        return false;
    }
    let state = if text.eq_ignore_ascii_case("none") {
        "unknown"
    } else if activity(text) {
        text
    } else {
        return false;
    };
    values.insert("state".into(), state.into());
    true
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    (
        values.get("state").cloned().unwrap_or_else(|| "unknown".into()),
        json!({"assumed_state":optimistic(c),"mqtt_restore_error":null}),
    )
}
pub fn command(c: &Value, service: &str, data: &Value, entity_id: &str) -> Result<CommandPlan> {
    let data = data.as_object().ok_or("Mower data must be an object")?;
    if data.keys().any(|k| !matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id")) {
        bail!("Unsupported mower action field; nothing was sent");
    }
    let (_, bit, state) = ACTIONS.iter().find(|(a, _, _)| *a == service).ok_or("Unsupported mower action")?;
    if features(c) & bit == 0 {
        bail!("This mower does not support that action");
    }
    let payload = match s(c, &format!("{service}_command_template")).filter(|s| !s.is_empty()) {
        Some(t) => tpl::render_variables(t, service, &json!({"value":service,"entity_id":entity_id}))
            .ok_or("Unsupported mower command template; nothing was sent")?,
        None => service.into(),
    };
    if payload.is_empty() || payload == "None" {
        bail!("Mower template produced no command; nothing was sent");
    }
    let mut updates = BTreeMap::new();
    if optimistic(c) {
        updates.insert("state".into(), (*state).into());
    }
    Ok(CommandPlan { messages: vec![(s(c, &format!("{service}_command_topic")).unwrap().into(), payload)], updates })
}
fn digest(v: Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string().as_bytes()))
}
fn key(b: &Cfg, uid: &str) -> String {
    format!("mqtt-mower-v1:{}", digest(json!([b.broker, b.tls, b.username, b.discovery_prefix, uid])))
}
pub fn signature(c: &Value) -> String {
    let mut values =
        vec![c["activity_state_topic"].clone(), c["activity_value_template"].clone(), json!(optimistic(c))];
    for (action, _, _) in ACTIONS {
        values.push(c[format!("{action}_command_topic")].clone());
        values.push(c[format!("{action}_command_template")].clone());
    }
    digest(json!(values))
}
pub fn save(b: &Cfg, uid: &str, c: &Value, values: &Readings) -> Result<()> {
    if !optimistic(c) {
        return Ok(());
    }
    storage::set_json(
        &key(b, uid),
        &json!({"version":1,"config":signature(c),"state":values.get("state").map(String::as_str).unwrap_or("unknown")}),
    )
}
pub fn restore(b: &Cfg, uid: &str, c: &Value, values: &mut Readings) -> Result<()> {
    if !optimistic(c) {
        return Ok(());
    }
    let Some(bytes) = storage::get(&key(b, uid))? else {
        return Ok(());
    };
    if bytes.len() > 512 {
        bail!("Stored mower activity exceeds size limit");
    }
    let saved: Value = serde_json::from_slice(&bytes)?;
    if saved["version"] != 1 {
        bail!("Unsupported stored mower activity version");
    }
    if saved["config"] != signature(c) {
        return Ok(());
    }
    let state = saved["state"].as_str().ok_or("Stored mower activity is missing")?;
    if !activity(state) && state != "unknown" {
        bail!("Invalid stored mower activity");
    }
    values.insert("state".into(), state.into());
    Ok(())
}
pub fn forget(b: &Cfg, uid: &str) -> Result<()> {
    storage::delete(&key(b, uid))
}
