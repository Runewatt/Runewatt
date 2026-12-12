//! MQTT alarm panels report their own state; a command never invents success.
use super::{CommandPlan, Readings, p, s, tpl, triggers};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

const MODES: &[(&str, u32, &str)] = &[
    ("arm_home", 1, "ARM_HOME"),
    ("arm_away", 2, "ARM_AWAY"),
    ("arm_night", 4, "ARM_NIGHT"),
    ("trigger", 8, "TRIGGER"),
    ("arm_custom_bypass", 16, "ARM_CUSTOM_BYPASS"),
    ("arm_vacation", 32, "ARM_VACATION"),
];

pub fn features(c: &Value) -> u32 {
    MODES
        .iter()
        .filter(|(name, _, _)| {
            c.get("supported_features").is_none()
                || c["supported_features"].as_array().is_some_and(|a| a.iter().any(|v| v == name))
        })
        .fold(0, |bits, (_, bit, _)| bits | bit)
}

pub fn valid(c: &Value) -> bool {
    s(c, "command_topic").is_some_and(|t| !t.is_empty() && t.len() <= 65535 && !t.contains(['+', '#', '\0']))
        && s(c, "state_topic").is_some_and(triggers::valid_filter)
        && ["retain", "code_arm_required", "code_disarm_required", "code_trigger_required"]
            .iter()
            .all(|k| c.get(*k).is_none_or(Value::is_boolean))
        && c.get("code")
            .is_none_or(|v| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 1024 && !s.contains('\0')))
        && MODES
            .iter()
            .map(|(name, _, _)| format!("payload_{name}"))
            .chain(["payload_disarm".into()])
            .all(|key| c.get(&key).is_none_or(|v| v.as_str().is_some_and(|s| s.len() <= 1024 && !s.contains('\0'))))
        && c.get("supported_features").is_none_or(|v| {
            v.as_array().is_some_and(|a| {
                a.len() <= MODES.len()
                    && a.iter().all(|v| MODES.iter().any(|(name, _, _)| v == name))
                    && a.iter().filter_map(Value::as_str).collect::<std::collections::BTreeSet<_>>().len() == a.len()
            })
        })
}

pub fn receive(_c: &Value, values: &mut Readings, role: &str, text: &str) -> bool {
    if role != "state" {
        return false;
    }
    let state = match text {
        "None" => "unknown",
        "disarmed"
        | "armed_home"
        | "armed_away"
        | "armed_night"
        | "armed_vacation"
        | "armed_custom_bypass"
        | "pending"
        | "arming"
        | "disarming"
        | "triggered" => text,
        _ => return false,
    };
    values.insert("state".into(), state.into());
    true
}

pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let format = s(c, "code")
        .map(|s| if s == "REMOTE_CODE" || s.bytes().all(|b| b.is_ascii_digit()) { "number" } else { "text" });
    (
        values.get("state").cloned().unwrap_or_else(|| "unknown".into()),
        json!({
            "code_format":format, "changed_by":null, "assumed_state":false,
            "code_arm_required":c["code_arm_required"].as_bool().unwrap_or(true),
            "code_disarm_required":c["code_disarm_required"].as_bool().unwrap_or(true),
            "code_trigger_required":c["code_trigger_required"].as_bool().unwrap_or(true)
        }),
    )
}

pub fn command(c: &Value, service: &str, data: &Value, entity_id: &str) -> Result<CommandPlan> {
    let data = data.as_object().ok_or("Alarm action data must be an object")?;
    if data
        .keys()
        .any(|k| !matches!(k.as_str(), "code" | "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id"))
    {
        bail!("Unsupported alarm action field; nothing was sent");
    }
    let name = service.strip_prefix("alarm_").ok_or("Unsupported alarm action")?;
    let (payload, required) = if name == "disarm" {
        (p(c, "payload_disarm", "DISARM"), "code_disarm_required")
    } else {
        let (_, bit, default) = MODES.iter().find(|(mode, _, _)| *mode == name).ok_or("Unsupported alarm action")?;
        if features(c) & bit == 0 {
            bail!("This alarm does not support that action");
        }
        (
            p(c, &format!("payload_{name}"), default),
            if name == "trigger" { "code_trigger_required" } else { "code_arm_required" },
        )
    };
    let code = data
        .get("code")
        .map(|v| {
            v.as_str()
                .filter(|s| s.len() <= 1024 && !s.contains('\0'))
                .ok_or("Alarm code must be text within 1024 bytes")
        })
        .transpose()?;
    if c[required].as_bool().unwrap_or(true)
        && let Some(expected) = s(c, "code")
    {
        let valid = if matches!(expected, "REMOTE_CODE" | "REMOTE_CODE_TEXT") {
            code.is_some_and(|s| !s.is_empty())
        } else {
            code == Some(expected)
        };
        if !valid {
            bail!("A valid alarm code is required; nothing was sent");
        }
    }
    let payload = tpl::render_variables(
        s(c, "command_template").unwrap_or("{{ action }}"),
        "",
        &json!({"action":payload,"code":code,"entity_id":entity_id}),
    )
    .ok_or("Unsupported or invalid MQTT alarm command template; nothing was sent")?;
    let topic = s(c, "command_topic").ok_or("Alarm has no command topic")?;
    Ok(CommandPlan { messages: vec![(topic.into(), payload)], updates: BTreeMap::new() })
}
