//! MQTT topic filters and discovered button/remote trigger definitions.
use runewatt_plugin_sdk::prelude::*;

pub fn valid_filter(filter: &str) -> bool {
    !filter.is_empty() && filter.len() <= 1024 && !filter.contains('\0') && {
        let parts: Vec<_> = filter.split('/').collect();
        parts
            .iter()
            .enumerate()
            .all(|(i, s)| *s == "+" || (*s == "#" && i + 1 == parts.len()) || !s.contains(['+', '#']))
    }
}

pub fn matches(filter: &str, topic: &str) -> bool {
    if topic.starts_with('$') && (filter.starts_with('+') || filter.starts_with('#')) {
        return false;
    }
    let mut levels = topic.split('/');
    for f in filter.split('/') {
        match (f, levels.next()) {
            ("#", _) => return true,
            ("+", Some(_)) => {}
            (f, Some(t)) if f == t => {}
            _ => return false,
        }
    }
    levels.next().is_none()
}

pub fn device_identifier(cfg: &Value) -> Option<String> {
    let ids = &cfg["device"]["identifiers"];
    ids.as_str()
        .or_else(|| ids.as_array()?.first()?.as_str())
        .filter(|s| !s.is_empty() && s.len() <= 240 && !s.chars().any(char::is_control))
        .map(String::from)
}

pub fn valid_device(cfg: &Value) -> bool {
    cfg["automation_type"] == "trigger"
        && cfg["topic"].as_str().is_some_and(valid_filter)
        && ["type", "subtype"].iter().all(|k| {
            cfg[k].as_str().is_some_and(|s| !s.trim().is_empty() && s.len() <= 255 && !s.chars().any(char::is_control))
        })
        && device_identifier(cfg).is_some()
        && cfg.get("payload").is_none_or(Value::is_string)
        && cfg.get("value_template").is_none_or(Value::is_string)
}
