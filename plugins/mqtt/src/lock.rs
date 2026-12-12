//! MQTT lock reports, optional latch opening and code-aware command plans.
use super::{CommandPlan, p, s, tpl, triggers};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

const STATES: &[(&str, &str, &str)] = &[
    ("state_locked", "LOCKED", "locked"),
    ("state_unlocked", "UNLOCKED", "unlocked"),
    ("state_locking", "LOCKING", "locking"),
    ("state_unlocking", "UNLOCKING", "unlocking"),
    ("state_jammed", "JAMMED", "jammed"),
    ("state_open", "OPEN", "open"),
    ("state_opening", "OPENING", "opening"),
];

pub fn features(c: &Value) -> u32 {
    u32::from(s(c, "payload_open").is_some())
}

fn valid_payload(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty() && s.len() <= 1024 && !s.contains('\0'))
}

pub fn valid(c: &Value) -> bool {
    if s(c, "command_topic").is_none_or(|t| t.is_empty() || t.len() > 65535 || t.contains(['+', '#', '\0']))
        || c.get("state_topic").is_some_and(|v| v.as_str().is_none_or(|s| !triggers::valid_filter(s)))
        || ["optimistic", "retain"].iter().any(|k| c.get(*k).is_some_and(|v| !v.is_boolean()))
        || ["payload_lock", "payload_unlock", "payload_open", "payload_reset"]
            .iter()
            .any(|k| c.get(*k).is_some_and(|v| !valid_payload(v)))
        || STATES.iter().any(|(key, _, _)| c.get(*key).is_some_and(|v| !valid_payload(v)))
    {
        return false;
    }
    if c.get("code_format")
        .is_some_and(|v| v.as_str().is_none_or(|p| p.len() > 1024 || regex_lite::Regex::new(p).is_err()))
    {
        return false;
    }
    let reset = p(c, "payload_reset", "None");
    let states: Vec<_> = STATES.iter().map(|(k, default, _)| p(c, k, default)).collect();
    if states.iter().enumerate().any(|(i, v)| v == &reset || states[..i].contains(v)) {
        return false;
    }
    let locked = p(c, "payload_lock", "LOCK");
    let unlocked = p(c, "payload_unlock", "UNLOCK");
    locked != unlocked && s(c, "payload_open").is_none_or(|v| v != locked && v != unlocked)
}

pub fn receive(c: &Value, values: &mut super::Readings, role: &str, text: &str) -> bool {
    if role != "state" || text.trim().is_empty() || text.len() > 65536 {
        return false;
    }
    let state = if text == p(c, "payload_reset", "None") {
        "unknown"
    } else if let Some((_, _, state)) = STATES.iter().find(|(key, default, _)| text == p(c, key, default)) {
        state
    } else {
        return false;
    };
    values.insert("state".into(), state.into());
    true
}

pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    // A command-only lock is still unknown until a successful command.
    (
        values.get("state").cloned().unwrap_or_else(|| "unknown".into()),
        json!({
            "code_format":c.get("code_format").cloned().unwrap_or(Value::Null),
            "changed_by":null,
            "assumed_state":c["optimistic"] == true || s(c,"state_topic").is_none(),
        }),
    )
}

pub fn command(c: &Value, _values: &BTreeMap<String, String>, service: &str, data: &Value) -> Result<CommandPlan> {
    let data = data.as_object().ok_or_else(|| Error::invalid("Lock data must be an object"))?;
    if data
        .keys()
        .any(|k| !matches!(k.as_str(), "code" | "entity_id" | "area_id" | "device_id" | "floor_id" | "label_id"))
    {
        return Err(Error::invalid("Unsupported field for this lock action"));
    }
    let (value, state) = match service {
        "lock" => (p(c, "payload_lock", "LOCK"), "locked"),
        "unlock" => (p(c, "payload_unlock", "UNLOCK"), "unlocked"),
        "open" => (
            s(c, "payload_open").ok_or_else(|| Error::invalid("This lock does not support opening its latch"))?.into(),
            "open",
        ),
        _ => return Err(Error::invalid("Unsupported lock action")),
    };
    let code = data
        .get("code")
        .map(|v| {
            v.as_str()
                .filter(|s| s.len() <= 1024 && !s.contains('\0'))
                .ok_or_else(|| Error::invalid("Lock code must be text within 1024 bytes"))
        })
        .transpose()?;
    if let Some(pattern) = s(c, "code_format") {
        let re = regex_lite::Regex::new(pattern).map_err(|_| Error::invalid("Unsupported lock code format"))?;
        // Match from the beginning, as in the MQTT lock contract. A format ending
        // with `$` also requires the entire code. Never include the code in errors.
        if re.find(code.unwrap_or("")).is_none_or(|m| m.start() != 0) {
            return Err(Error::invalid("The code does not match this lock's required format"));
        }
    }
    let payload = match s(c, "command_template") {
        Some(template) => tpl::render_variables(template, &value, &json!({"code":code}))
            .ok_or_else(|| Error::invalid("Unsupported or invalid MQTT lock command template; nothing was sent"))?,
        None => value,
    };
    let topic = s(c, "command_topic").ok_or_else(|| Error::invalid("This lock has no command topic"))?;
    let mut plan = CommandPlan { messages: vec![(topic.into(), payload)], updates: BTreeMap::new() };
    if c["optimistic"] == true || s(c, "state_topic").is_none() {
        plan.updates.insert("state".into(), state.into());
    }
    Ok(plan)
}

/// Only normalized state is persisted; command payloads and entered codes are never stored.
pub fn valid_reading(value: &str) -> bool {
    value == "unknown" || STATES.iter().any(|(_, _, state)| *state == value)
}
pub fn signature(c: &Value) -> Value {
    let mut contract = runewatt_plugin_sdk::serde_json::Map::new();
    for key in [
        "command_topic",
        "command_template",
        "state_topic",
        "value_template",
        "optimistic",
        "payload_lock",
        "payload_unlock",
        "payload_open",
        "payload_reset",
        "code_format",
    ]
    .into_iter()
    .chain(STATES.iter().map(|(key, _, _)| *key))
    {
        contract.insert(key.into(), c[key].clone());
    }
    Value::Object(contract)
}
