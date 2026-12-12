//! Write-only scenes and notification targets. Store timestamps, never message bodies.
use super::{Cfg, CommandPlan, Readings, p, s, tpl};
use chrono::{DateTime, SecondsFormat};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
pub fn owns(component: &str) -> bool {
    matches!(component, "scene" | "notify" | "infrared")
}
pub fn valid(component: &str, c: &Value) -> bool {
    if s(c, "command_topic").is_none_or(|t| t.is_empty() || t.len() > 65535 || t.contains(['+', '#', '\0']))
        || c.get("retain").is_some_and(|v| !v.is_boolean())
    {
        return false;
    }
    if component == "scene" {
        if c.get("command_template").is_some() {
            return false;
        }
        return c.get("payload_on").is_none_or(|v| match v {
            Value::String(s) => s.len() <= 65536,
            Value::Bool(_) | Value::Number(_) => true,
            _ => false,
        });
    }
    true
}
pub fn render(values: &BTreeMap<String, String>) -> (String, Value) {
    (
        values.get("state").cloned().unwrap_or_else(|| "unknown".into()),
        json!({"assumed_state":false,"mqtt_restore_error":null}),
    )
}
pub fn command(component: &str, c: &Value, service: &str, data: &Value, entity_id: &str) -> Result<CommandPlan> {
    if !matches!((component, service), ("scene", "turn_on") | ("notify", "send_message")) {
        bail!("Unsupported MQTT action");
    }
    let data = data.as_object().ok_or("Action data must be an object")?;
    if data.keys().any(|k| {
        !matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id")
            && !(component == "notify" && matches!(k.as_str(), "message" | "title"))
    }) {
        bail!("Unsupported MQTT action field; nothing was sent");
    }
    let payload = if component == "scene" {
        p(c, "payload_on", "ON")
    } else {
        if data.get("title").is_some_and(|t| !t.is_null() && t.as_str() != Some("")) {
            bail!("MQTT notifications do not support titles; include the title in the message");
        }
        let message = data
            .get("message")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty() && m.len() <= 16384)
            .ok_or("A message of 1–16384 UTF-8 bytes is required")?;
        match s(c, "command_template").filter(|s| !s.is_empty()) {
            Some(t) => {
                let payload = tpl::render_variables(t, message, &json!({"value":message,"entity_id":entity_id}))
                    .ok_or("Unsupported notification template; nothing was sent")?;
                if payload.is_empty() || payload == "None" {
                    bail!("Notification template produced no command; nothing was sent");
                }
                payload
            }
            None => message.into(),
        }
    };
    Ok(CommandPlan {
        messages: vec![(s(c, "command_topic").ok_or("Missing command topic")?.into(), payload)],
        updates: BTreeMap::new(),
    })
}
pub fn recorded(values: &Readings) -> Result<String> {
    let now = i64::try_from(timers::now_ms()).map_err(|_| Error::invalid("action timestamp out of range"))?;
    let previous = values.get("state").and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.timestamp_millis());
    let now = previous.map_or(now, |p| now.max(p.saturating_add(1)));
    Ok(DateTime::from_timestamp_millis(now)
        .ok_or("action timestamp out of range")?
        .to_rfc3339_opts(SecondsFormat::Millis, true))
}
fn digest(v: Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string().as_bytes()))
}
fn key(b: &Cfg, uid: &str) -> String {
    format!("mqtt-action-v1:{}", digest(json!([b.broker, b.tls, b.username, b.discovery_prefix, uid])))
}
pub fn signature(c: &Value) -> String {
    if matches!(s(c, "schema"), Some("emitter" | "receiver")) {
        return digest(json!([
            c["schema"],
            c["command_topic"],
            c["command_template"],
            c["state_topic"],
            c["value_template"]
        ]));
    }
    digest(json!([c["command_topic"], c["command_template"], c["payload_on"]]))
}
pub fn save(b: &Cfg, uid: &str, c: &Value, values: &Readings) -> Result<()> {
    storage::set_json(&key(b, uid), &json!({"version":1,"config":signature(c),"state":values.get("state")}))
}
pub fn restore(b: &Cfg, uid: &str, c: &Value, values: &mut Readings) -> Result<bool> {
    let Some(bytes) = storage::get(&key(b, uid))? else { return Ok(false) };
    if bytes.len() > 512 {
        bail!("Stored MQTT action exceeds size limit");
    }
    let saved: Value = serde_json::from_slice(&bytes)?;
    if saved["version"] != 1 {
        bail!("Unsupported stored MQTT action version");
    }
    if saved["config"] != signature(c) {
        return Ok(false);
    }
    let state = saved["state"].as_str().ok_or("Stored MQTT action has no timestamp")?;
    if DateTime::parse_from_rfc3339(state).ok().is_none_or(|t| t.timestamp_millis() < 0) {
        bail!("Invalid stored MQTT action timestamp");
    }
    values.insert("state".into(), state.into());
    Ok(true)
}
pub fn forget(b: &Cfg, uid: &str) -> Result<()> {
    storage::delete(&key(b, uid))
}
