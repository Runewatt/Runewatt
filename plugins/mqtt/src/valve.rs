//! MQTT valve movement, native position ranges and report-authoritative commands.
use super::{CommandPlan, Readings, p, s, tpl, triggers};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use std::collections::BTreeMap;

pub(super) mod cache;

fn positioned(c: &Value) -> bool {
    c["reports_position"] == true
}
fn range(c: &Value) -> (f64, f64) {
    (c["position_closed"].as_f64().unwrap_or(0.0), c["position_open"].as_f64().unwrap_or(100.0))
}
pub fn variables(c: &Value) -> Value {
    let (closed, open) = range(c);
    json!({"position_closed":closed,"position_open":open})
}
pub fn normalize(c: &mut Value) {
    if let Some(class) = s(c, "device_class").map(str::to_lowercase) {
        c["device_class"] = json!(class);
    }
}
pub fn features(c: &Value) -> u32 {
    if s(c, "command_topic").is_none() {
        return 0;
    }
    u32::from(c.get("payload_open").is_none_or(|v| !v.is_null()))
        | if c.get("payload_close").is_none_or(|v| !v.is_null()) { 2 } else { 0 }
        | if positioned(c) { 4 } else { 0 }
        | if s(c, "payload_stop").is_some() { 8 } else { 0 }
}
pub fn valid(c: &Value) -> bool {
    if c.get("command_topic")
        .is_some_and(|v| v.as_str().is_none_or(|s| s.is_empty() || s.len() > 65535 || s.contains(['+', '#', '\0'])))
        || c.get("state_topic").is_some_and(|v| v.as_str().is_none_or(|s| !triggers::valid_filter(s)))
        || ["optimistic", "reports_position", "retain"].iter().any(|k| c.get(*k).is_some_and(|v| !v.is_boolean()))
        || ["command_template", "value_template"].iter().any(|k| c.get(*k).is_some_and(|v| !v.is_string()))
        || c.get("device_class").is_some_and(|v| !v.is_null() && !matches!(v.as_str(), Some("water" | "gas")))
    {
        return false;
    }
    let (closed, open) = range(c);
    if closed == open
        || ["position_closed", "position_open"]
            .iter()
            .any(|k| c.get(*k).is_some_and(|v| v.as_i64().is_none_or(|n| !(-1_000_000..=1_000_000).contains(&n))))
    {
        return false;
    }
    if positioned(c)
        && ["payload_open", "payload_close", "state_open", "state_closed"].iter().any(|k| c.get(*k).is_some())
    {
        return false;
    }
    for key in [
        "payload_open",
        "payload_close",
        "payload_stop",
        "state_open",
        "state_closed",
        "state_opening",
        "state_closing",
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
    ]
    .map(|(key, default)| p(c, key, default));
    !states.iter().enumerate().any(|(i, s)| s == "None" || states[..i].contains(s))
}
pub fn receive(c: &Value, values: &mut Readings, role: &str, text: &str) -> bool {
    if role != "state" || text.is_empty() || text.len() > 65536 {
        return false;
    }
    let parsed: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let object = parsed.as_object();
    let state = if let Some(m) = object {
        if !m.contains_key(if positioned(c) { "position" } else { "state" }) {
            return false;
        }
        m.get("state").and_then(Value::as_str)
    } else {
        Some(text)
    };
    let motion = state.and_then(|s| {
        if s == p(c, "state_opening", "opening") {
            Some("opening")
        } else if s == p(c, "state_closing", "closing") {
            Some("closing")
        } else {
            None
        }
    });
    if !positioned(c) {
        let state = if let Some(motion) = motion {
            motion
        } else if state == Some(p(c, "state_open", "open").as_str()) {
            "open"
        } else if state == Some(p(c, "state_closed", "closed").as_str()) {
            "closed"
        } else if state == Some("None") {
            "unknown"
        } else {
            return false;
        };
        values.insert("state".into(), state.into());
    } else {
        if state == Some("None") {
            values.remove("position");
            values.touch("state");
            return true;
        }
        let raw = if let Some(m) = object {
            m.get("position").and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
        } else {
            text.trim().parse::<f64>().ok()
        };
        let raw = raw.filter(|n| n.is_finite());
        if raw.is_none() && motion.is_none() {
            return false;
        }
        if let Some(raw) = raw {
            let (closed, open) = range(c);
            let pos = ((raw - closed) * 100.0 / (open - closed)).floor().clamp(0.0, 100.0) as u32;
            values.insert("position".into(), pos.to_string());
        } else {
            // A fresh movement report must not be overwritten by an estimated endpoint.
            values.touch("position");
        }
        values.insert("state".into(), motion.unwrap_or("").into());
    }
    if let Some(motion) = motion {
        values.insert("last_direction".into(), motion.into());
    }
    true
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let position = values.get("position").and_then(|s| s.parse::<u32>().ok());
    let reported = values.get("state").map(String::as_str).unwrap_or("unknown");
    let state = if !positioned(c) || matches!(reported, "opening" | "closing") {
        reported
    } else {
        match position {
            Some(0) => "closed",
            Some(_) => "open",
            None => "unknown",
        }
    };
    let closed =
        if positioned(c) { position.map(|p| p == 0) } else { (state != "unknown").then_some(state == "closed") };
    (
        state.into(),
        json!({"current_position":if positioned(c) {position} else {None},"is_closed":closed,
        "reports_position":positioned(c),"assumed_state":c["optimistic"]==true||s(c,"state_topic").is_none()}),
    )
}
pub fn command(
    c: &Value,
    values: &BTreeMap<String, String>,
    service: &str,
    data: &Value,
    entity_id: &str,
) -> Result<CommandPlan> {
    let data = data.as_object().ok_or("Valve data must be an object")?;
    if data.keys().any(|k| {
        !matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id")
            && !(service == "set_valve_position" && k == "position")
    }) {
        bail!("Unsupported valve action field; nothing was sent");
    }
    let f = features(c);
    let state = render(c, values).0;
    let service = if service == "toggle" {
        if matches!(state.as_str(), "opening" | "closing") && f & 8 != 0 {
            "stop_valve"
        } else if state == "unknown" {
            bail!("Valve state is unknown; choose open or close");
        } else if state == "closed" || values.get("last_direction").is_some_and(|v| v == "closing") {
            "open_valve"
        } else {
            "close_valve"
        }
    } else {
        service
    };
    let (required, key, default) = match service {
        "open_valve" => (1, "payload_open", "OPEN"),
        "close_valve" => (2, "payload_close", "CLOSE"),
        "stop_valve" => (8, "payload_stop", "STOP"),
        "set_valve_position" => (4, "", ""),
        _ => bail!("Unsupported valve action"),
    };
    if f & required == 0 {
        bail!("This valve does not support that action");
    }
    let target = if service == "set_valve_position" {
        Some(
            data.get("position")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && n.fract() == 0.0 && (0.0..=100.0).contains(n))
                .ok_or("Position must be a whole number between 0 and 100")?,
        )
    } else if positioned(c) && service != "stop_valve" {
        Some(if service == "open_valve" { 100.0 } else { 0.0 })
    } else {
        None
    };
    let mut vars = variables(c);
    vars["entity_id"] = json!(entity_id);
    let raw = if let Some(target) = target {
        let (closed, open) = range(c);
        vars["position"] = json!(target);
        (closed + (open - closed) * target / 100.0).round_ties_even().to_string()
    } else {
        p(c, key, default)
    };
    let payload = match s(c, "command_template") {
        Some(template) => tpl::render_variables(template, &raw, &vars)
            .ok_or("Unsupported or invalid valve command template; nothing was sent")?,
        None => raw,
    };
    let mut plan = CommandPlan {
        messages: vec![(s(c, "command_topic").ok_or("Valve has no command topic")?.into(), payload)],
        updates: BTreeMap::new(),
    };
    if service != "stop_valve" && (c["optimistic"] == true || s(c, "state_topic").is_none()) {
        if let Some(target) = target {
            plan.updates.insert("position".into(), target.to_string());
            plan.updates.insert("state".into(), String::new());
        } else {
            plan.updates.insert("state".into(), if service == "open_valve" { "open" } else { "closed" }.into());
        }
    }
    Ok(plan)
}
