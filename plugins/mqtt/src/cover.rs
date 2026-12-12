//! Validated cover movement and tilt. Stored positions are normalized percentages.
use super::{CommandPlan, control_command, p, s, tpl, triggers};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use std::collections::BTreeMap;

pub(super) mod cache;

fn number(c: &Value, key: &str, default: f64) -> f64 {
    c[key].as_f64().unwrap_or(default)
}
fn range(c: &Value, tilt: bool) -> (f64, f64) {
    if tilt {
        (number(c, "tilt_min", 0.0), number(c, "tilt_max", 100.0))
    } else {
        (number(c, "position_closed", 0.0), number(c, "position_open", 100.0))
    }
}
fn percent(c: &Value, tilt: bool, raw: f64) -> Option<f64> {
    let (lo, hi) = range(c, tilt);
    (raw.is_finite() && raw >= lo.min(hi) && raw <= lo.max(hi))
        .then(|| ((raw - lo) * 100.0 / (hi - lo)).floor().clamp(0.0, 100.0))
}
fn wire(c: &Value, tilt: bool, pct: f64) -> f64 {
    let (lo, hi) = range(c, tilt);
    (lo + (hi - lo) * pct / 100.0).round()
}
fn modern_tilt(c: &Value) -> bool {
    ["open_tilt_position", "closed_tilt_positions", "tilt_start_angle", "tilt_end_angle"]
        .iter()
        .any(|k| c.get(*k).is_some())
}
fn tilt_targets(c: &Value) -> (f64, Vec<f64>) {
    if !modern_tilt(c) {
        return (
            percent(c, true, number(c, "tilt_opened_value", 100.0)).unwrap_or(100.0),
            vec![percent(c, true, number(c, "tilt_closed_value", 0.0)).unwrap_or(0.0)],
        );
    }
    let angles = c["tilt_start_angle"].as_f64().zip(c["tilt_end_angle"].as_f64());
    let open = c["open_tilt_position"]
        .as_f64()
        .unwrap_or_else(|| angles.map_or(100.0, |(a, b)| (-a * 100.0 / (b - a)).round().clamp(0.0, 100.0)));
    let closed = c["closed_tilt_positions"]
        .as_array()
        .map(|v| v.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_else(|| {
            if let Some((a, b)) = angles {
                [(0.0, a), (100.0, b)]
                    .into_iter()
                    .filter(|(_, v)| v.abs() == a.abs().max(b.abs()))
                    .map(|(p, _)| p)
                    .collect()
            } else {
                vec![if open == 0.0 { 100.0 } else { 0.0 }]
            }
        });
    (open, closed)
}
fn optimistic(c: &Value) -> bool {
    c["optimistic"] == true || (s(c, "state_topic").is_none() && s(c, "position_topic").is_none())
}
fn tilt_optimistic(c: &Value, v: &BTreeMap<String, String>) -> bool {
    c["tilt_optimistic"] == true || (s(c, "tilt_status_topic").is_none() && !v.contains_key("tilt_reported"))
}
pub fn features(c: &Value) -> u32 {
    let mut f = 0;
    if s(c, "command_topic").is_some() {
        for (key, bit) in [("payload_open", 1), ("payload_close", 2), ("payload_stop", 8)] {
            if c.get(key).is_none_or(|v| !v.is_null()) {
                f |= bit;
            }
        }
    }
    if s(c, "set_position_topic").is_some() {
        f |= 4;
    }
    if s(c, "tilt_command_topic").is_some() {
        f |= 16 | 32 | 128;
        if c.get("payload_stop_tilt").is_none_or(|v| !v.is_null()) {
            f |= 64;
        }
    }
    f
}
pub fn valid(c: &Value) -> bool {
    for key in ["command_topic", "set_position_topic", "tilt_command_topic"] {
        if c.get(key)
            .is_some_and(|v| v.as_str().is_none_or(|t| t.is_empty() || t.len() > 65535 || t.contains(['+', '#', '\0'])))
        {
            return false;
        }
    }
    for key in ["state_topic", "position_topic", "tilt_status_topic"] {
        if c.get(key).is_some_and(|v| v.as_str().is_none_or(|t| !triggers::valid_filter(t))) {
            return false;
        }
    }
    if ["optimistic", "tilt_optimistic", "retain"].iter().any(|k| c.get(*k).is_some_and(|v| !v.is_boolean())) {
        return false;
    }
    for key in ["position_closed", "position_open", "tilt_min", "tilt_max", "tilt_opened_value", "tilt_closed_value"] {
        if c.get(key).is_some_and(|v| v.as_i64().is_none_or(|n| !(-1_000_000..=1_000_000).contains(&n))) {
            return false;
        }
    }
    for tilt in [false, true] {
        let (lo, hi) = range(c, tilt);
        if lo == hi || (tilt && lo > hi) {
            return false;
        }
    }
    for key in [
        "payload_open",
        "payload_close",
        "payload_stop",
        "payload_stop_tilt",
        "state_open",
        "state_closed",
        "state_opening",
        "state_closing",
        "state_stopped",
    ] {
        if c.get(key).is_some_and(|v| {
            !(key.starts_with("payload_") && v.is_null())
                && v.as_str().is_none_or(|s| s.is_empty() || s.len() > 1024 || s.contains('\0'))
        }) {
            return false;
        }
    }
    let states = [
        ("state_open", "open"),
        ("state_closed", "closed"),
        ("state_opening", "opening"),
        ("state_closing", "closing"),
        ("state_stopped", "stopped"),
    ]
    .map(|(k, d)| p(c, k, d));
    if states.iter().enumerate().any(|(i, s)| s == "None" || states[..i].contains(s)) {
        return false;
    }
    if modern_tilt(c) && ["tilt_opened_value", "tilt_closed_value"].iter().any(|k| c.get(*k).is_some()) {
        return false;
    }
    if c.get("tilt_start_angle").is_some() != c.get("tilt_end_angle").is_some() {
        return false;
    }
    for key in ["tilt_start_angle", "tilt_end_angle"] {
        if c.get(key).is_some_and(|v| v.as_i64().is_none_or(|n| !(-90..=90).contains(&n))) {
            return false;
        }
    }
    if c.get("tilt_start_angle").is_some() && c["tilt_start_angle"] == c["tilt_end_angle"] {
        return false;
    }
    if c.get("open_tilt_position").is_some_and(|v| v.as_u64().is_none_or(|n| n > 100)) {
        return false;
    }
    if c.get("closed_tilt_positions").is_some_and(|v| {
        v.as_array().is_none_or(|a| {
            a.is_empty()
                || a.len() > 2
                || a.iter().enumerate().any(|(i, v)| !matches!(v.as_u64(), Some(0 | 100)) || a[..i].contains(v))
        })
    }) {
        return false;
    }
    if !modern_tilt(c) {
        for key in ["tilt_opened_value", "tilt_closed_value"] {
            let raw = number(c, key, if key == "tilt_opened_value" { 100.0 } else { 0.0 });
            if (s(c, "tilt_command_topic").is_some() || c.get(key).is_some()) && percent(c, true, raw).is_none() {
                return false;
            }
        }
    } else {
        let (open, closed) = tilt_targets(c);
        if closed.contains(&open) {
            return false;
        }
    }
    true
}
pub fn receive(c: &Value, values: &mut super::Readings, role: &str, text: &str) -> bool {
    if text.is_empty() || text.len() > 65536 {
        return false;
    }
    if role == "state" {
        let stopped = text == p(c, "state_stopped", "stopped");
        let state = if text == "None" {
            "unknown"
        } else if text == p(c, "state_stopped", "stopped") {
            if s(c, "position_topic").is_some() {
                match values.get("pos").and_then(|v| v.parse::<f64>().ok()) {
                    Some(0.0) => "closed",
                    Some(_) => "open",
                    None => "unknown",
                }
            } else if values.get("state").is_some_and(|s| matches!(s.as_str(), "closing" | "closed")) {
                "closed"
            } else {
                "open"
            }
        } else if let Some((_, state)) = [
            ("state_open", "open"),
            ("state_closed", "closed"),
            ("state_opening", "opening"),
            ("state_closing", "closing"),
        ]
        .into_iter()
        .find(|(k, d)| text == p(c, k, d))
        {
            state
        } else {
            return false;
        };
        values.insert("state".into(), state.into());
        if stopped {
            values.insert("stopped".into(), "true".into());
        } else {
            values.remove("stopped");
        }
        return true;
    }
    if !matches!(role, "pos" | "tilt") {
        return false;
    }
    let parsed: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let (position, tilt) = if role == "pos" && parsed.is_object() {
        (parsed["position"].as_f64(), parsed.get("tilt_position"))
    } else {
        (text.parse::<f64>().ok(), None)
    };
    let Some(pct) = position.and_then(|n| percent(c, role == "tilt", n)) else {
        return false;
    };
    let tilt = match tilt {
        Some(v) => match v.as_f64().and_then(|n| percent(c, true, n)) {
            Some(n) => Some(n),
            None => return false,
        },
        None => None,
    };
    values.insert(role.into(), pct.to_string());
    if role == "tilt" {
        values.insert("tilt_reported".into(), "true".into());
    }
    if let Some(tilt) = tilt {
        values.insert("tilt".into(), tilt.to_string());
        values.insert("tilt_reported".into(), "true".into());
    }
    if role == "pos" && (s(c, "state_topic").is_none() || values.contains_key("stopped")) {
        values.insert("state".into(), if pct == 0.0 { "closed" } else { "open" }.into());
    }
    true
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let mut attrs = json!({"current_position":null,"current_tilt_position":null,"open_tilt_position":null,"closed_tilt_positions":null,"tilt_start_angle":null,"tilt_end_angle":null,"assumed_state":optimistic(c)});
    for (role, key) in [("pos", "current_position"), ("tilt", "current_tilt_position")] {
        if let Some(n) = values.get(role).and_then(|v| v.parse::<f64>().ok()) {
            attrs[key] = json!(n.round() as u32);
        }
    }
    if s(c, "tilt_command_topic").is_some() || s(c, "tilt_status_topic").is_some() || values.contains_key("tilt") {
        let (open, closed) = tilt_targets(c);
        attrs["open_tilt_position"] = json!(open);
        attrs["closed_tilt_positions"] = json!(closed);
        for key in ["tilt_start_angle", "tilt_end_angle"] {
            attrs[key] = c[key].clone();
        }
    }
    (values.get("state").cloned().unwrap_or_else(|| "unknown".into()), attrs)
}
pub fn variables(c: &Value) -> Value {
    let (closed, open) = range(c, false);
    let (min, max) = range(c, true);
    json!({"position_closed":closed,"position_open":open,"tilt_min":min,"tilt_max":max})
}
pub fn command(
    c: &Value,
    values: &BTreeMap<String, String>,
    service: &str,
    data: &Value,
    entity_id: &str,
) -> Result<CommandPlan> {
    let key = match service {
        "set_cover_position" => Some("position"),
        "set_cover_tilt_position" => Some("tilt_position"),
        _ => None,
    };
    if data.as_object().is_none_or(|m| {
        m.keys().any(|k| Some(k.as_str()) != key && !matches!(k.as_str(), "entity_id" | "device_id" | "area_id"))
    }) {
        bail!("unsupported cover command field; nothing was sent");
    }
    let pct = key
        .map(|k| {
            data[k]
                .as_f64()
                .filter(|n| n.is_finite() && (0.0..=100.0).contains(n))
                .ok_or_else(|| Error::invalid("cover position must be between 0 and 100"))
        })
        .transpose()?;
    let service = if service == "toggle" {
        match values.get("state").map(String::as_str) {
            Some("closed" | "closing") => "open_cover",
            Some("open" | "opening") => "close_cover",
            _ => return Err(Error::invalid("cover state is unknown; choose open or close")),
        }
    } else {
        service
    };
    let (bit, topic, template, raw, position, tilt) = match service {
        "open_cover" => (1, "command_topic", "command_template", p(c, "payload_open", "OPEN"), Some(100.0), None),
        "close_cover" => (2, "command_topic", "command_template", p(c, "payload_close", "CLOSE"), Some(0.0), None),
        "stop_cover" => (8, "command_topic", "command_template", p(c, "payload_stop", "STOP"), None, None),
        "set_cover_position" => {
            (4, "set_position_topic", "set_position_template", wire(c, false, pct.unwrap()).to_string(), pct, None)
        }
        "stop_cover_tilt" => (64, "tilt_command_topic", "", p(c, "payload_stop_tilt", "STOP"), None, None),
        "open_cover_tilt" | "close_cover_tilt" | "set_cover_tilt_position" => {
            let (open, closed) = tilt_targets(c);
            let current = values.get("tilt").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            let close = if closed.len() == 1 {
                closed[0]
            } else {
                let a = number(c, "tilt_start_angle", 0.0).abs();
                let b = number(c, "tilt_end_angle", 0.0).abs();
                if a > b || (a == b && current <= 50.0) { 0.0 } else { 100.0 }
            };
            let (bit, n) = match service {
                "open_cover_tilt" => (16, open),
                "close_cover_tilt" => (32, close),
                _ => (128, pct.unwrap()),
            };
            // Legacy open/close values are raw device values, including in templates.
            let raw = if !modern_tilt(c) && service != "set_cover_tilt_position" {
                number(
                    c,
                    if bit == 16 { "tilt_opened_value" } else { "tilt_closed_value" },
                    if bit == 16 { 100.0 } else { 0.0 },
                )
            } else {
                wire(c, true, n)
            };
            (bit, "tilt_command_topic", "tilt_command_template", raw.to_string(), None, Some(n))
        }
        _ => bail!("unsupported MQTT cover service"),
    };
    if features(c) & bit == 0 {
        bail!("cover does not support this command; nothing was sent");
    }
    let payload = if matches!(template, "set_position_template" | "tilt_command_template") {
        let mut vars = variables(c);
        vars["entity_id"] = json!(entity_id);
        if let Some(n) = position {
            vars["position"] = json!(n);
        }
        if let Some(n) = tilt {
            vars["tilt_position"] = if !modern_tilt(c) && service != "set_cover_tilt_position" {
                json!(raw.parse::<f64>().unwrap())
            } else {
                json!(n)
            };
        }
        match s(c, template) {
            Some(t) => tpl::render_variables(t, &raw, &vars)
                .ok_or_else(|| Error::invalid("unsupported or invalid MQTT command template; nothing was sent"))?,
            None => raw,
        }
    } else {
        control_command(s(c, template), &raw)?
    };
    let mut updates = BTreeMap::new();
    if let Some(n) = position
        && optimistic(c)
    {
        updates.insert("state".into(), if n == 0.0 { "closed" } else { "open" }.into());
        if bit == 4 || s(c, "position_topic").is_some() || s(c, "set_position_topic").is_some() {
            updates.insert("pos".into(), n.to_string());
        }
    }
    if let Some(n) = tilt
        && tilt_optimistic(c, values)
    {
        updates.insert("tilt".into(), n.to_string());
    }
    Ok(CommandPlan { messages: vec![(s(c, topic).unwrap().into(), payload)], updates })
}
