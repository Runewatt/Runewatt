//! Switch state reconciliation and switch/button command plans.
use super::{CommandPlan, Readings, control_command, p, s, triggers};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

fn optimistic(c: &Value) -> bool {
    c["optimistic"] == true || s(c, "state_topic").is_none()
}

fn state_payload(c: &Value, on: bool) -> String {
    if on { p(c, "state_on", &p(c, "payload_on", "ON")) } else { p(c, "state_off", &p(c, "payload_off", "OFF")) }
}

pub fn valid(c: &Value, button: bool) -> bool {
    if s(c, "command_topic").is_none_or(|t| t.is_empty() || t.len() > 65535 || t.contains(['+', '#', '\0']))
        || c.get("retain").is_some_and(|v| !v.is_boolean())
    {
        return false;
    }
    let keys: &[&str] =
        if button { &["payload_press"] } else { &["payload_on", "payload_off", "state_on", "state_off"] };
    if keys.iter().any(|k| {
        c.get(*k).is_some_and(|v| match v {
            Value::String(s) => s.len() > 65536,
            Value::Bool(_) | Value::Number(_) => false,
            _ => true,
        })
    }) {
        return false;
    }
    if button {
        return true;
    }
    if c.get("optimistic").is_some_and(|v| !v.is_boolean())
        || c.get("state_topic").is_some_and(|v| v.as_str().is_none_or(|s| !triggers::valid_filter(s)))
    {
        return false;
    }
    let on = state_payload(c, true);
    let off = state_payload(c, false);
    on != off && !on.is_empty() && !off.is_empty() && on != "None" && off != "None"
}

pub fn receive(c: &Value, values: &mut Readings, role: &str, text: &str) -> bool {
    if role != "state" || text.is_empty() || text.len() > 65536 {
        return false;
    }
    let state = if text == "None" {
        "unknown"
    } else if text == state_payload(c, true) {
        "on"
    } else if text == state_payload(c, false) {
        "off"
    } else {
        return false;
    };
    values.insert("state".into(), state.into());
    true
}

pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let assumed = optimistic(c);
    (
        values.get("state").cloned().unwrap_or_else(|| if assumed { "off" } else { "unknown" }.into()),
        json!({"assumed_state":assumed}),
    )
}

pub fn command(
    c: &Value,
    values: &BTreeMap<String, String>,
    service: &str,
    data: &Value,
    button: bool,
) -> Result<CommandPlan> {
    if data.as_object().is_none_or(|m| m.keys().any(|k| !matches!(k.as_str(), "entity_id" | "device_id" | "area_id"))) {
        bail!("unsupported switch/button command field; nothing was sent");
    }
    let (payload, state) = if button {
        if service != "press" {
            bail!("unsupported MQTT button service");
        }
        let now = i64::try_from(timers::now_ms()).map_err(|_| Error::invalid("button timestamp is out of range"))?;
        let time = chrono::DateTime::from_timestamp_millis(now).ok_or("button timestamp is out of range")?;
        (p(c, "payload_press", "PRESS"), time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    } else {
        let on = match service {
            "turn_on" => true,
            "turn_off" => false,
            "toggle" => match render(c, values).0.as_str() {
                "on" => false,
                "off" => true,
                _ => bail!("switch state is unknown; choose on or off"),
            },
            _ => bail!("unsupported MQTT switch service"),
        };
        (if on { p(c, "payload_on", "ON") } else { p(c, "payload_off", "OFF") }, if on { "on" } else { "off" }.into())
    };
    let topic = s(c, "command_topic").ok_or("This control has no command topic")?;
    let payload = control_command(s(c, "command_template"), &payload)?;
    let mut plan = CommandPlan { messages: vec![(topic.into(), payload)], updates: BTreeMap::new() };
    if button || optimistic(c) {
        plan.updates.insert("state".into(), state);
    }
    Ok(plan)
}
