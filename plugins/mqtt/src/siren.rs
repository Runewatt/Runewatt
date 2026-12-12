//! MQTT siren/chime controls, partial reports and acknowledgment-safe estimates.
use super::{CommandPlan, Readings, p, s, tpl, triggers};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use std::collections::BTreeMap;

pub(super) mod cache;

const MAX_INTEGER: f64 = 9_007_199_254_740_991.0;
fn optimistic(c: &Value) -> bool {
    c["optimistic"] == true || s(c, "state_topic").is_none()
}
fn state_payload(c: &Value, on: bool) -> String {
    if on { p(c, "state_on", &p(c, "payload_on", "ON")) } else { p(c, "state_off", &p(c, "payload_off", "OFF")) }
}
pub fn normalize(c: &mut Value) {
    if let Some(tones) = c.get("available_tones")
        && !tones.is_array()
    {
        c["available_tones"] = json!([tones.clone()]);
    }
    if let Some(tones) = c.get_mut("available_tones").and_then(Value::as_array_mut) {
        for tone in tones {
            if let Some(n) = integer(tone) {
                *tone = json!(n as i64);
            }
        }
    }
}
pub fn features(c: &Value) -> u32 {
    3 | if c["available_tones"].as_array().is_some_and(|a| !a.is_empty()) { 4 } else { 0 }
        | if c["support_volume_set"] != false { 8 } else { 0 }
        | if c["support_duration"] != false { 16 } else { 0 }
}
fn integer(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= MAX_INTEGER)
}
fn valid_tone(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
        || integer(v).is_some()
}
pub fn valid(c: &Value) -> bool {
    if s(c, "command_topic").is_none_or(|t| t.is_empty() || t.len() > 65535 || t.contains(['+', '#', '\0']))
        || c.get("state_topic").is_some_and(|v| v.as_str().is_none_or(|t| !triggers::valid_filter(t)))
        || ["optimistic", "retain", "support_duration", "support_volume_set"]
            .iter()
            .any(|k| c.get(*k).is_some_and(|v| !v.is_boolean()))
        || ["command_template", "command_off_template", "state_value_template"]
            .iter()
            .any(|k| c.get(*k).is_some_and(|v| !v.is_string()))
        || ["payload_on", "payload_off", "state_on", "state_off"].iter().any(|k| {
            c.get(*k).is_some_and(|v| {
                v.as_str().is_none_or(|s| s.is_empty() || s.len() > 1024 || s.contains('\0') || s == "None")
            })
        })
        || p(c, "payload_on", "ON") == p(c, "payload_off", "OFF")
        || state_payload(c, true) == state_payload(c, false)
    {
        return false;
    }
    c.get("available_tones").is_none_or(|v| {
        v.as_array().is_some_and(|a| {
            a.len() <= 64
                && v.to_string().len() <= 4096
                && a.iter().enumerate().all(|(i, v)| valid_tone(v) && !a[..i].contains(v))
        })
    })
}
fn tone(c: &Value, v: &Value) -> Option<Value> {
    let tones = c["available_tones"].as_array()?;
    if tones.contains(v) {
        return Some(v.clone());
    }
    // Automation editors may submit a numeric tone as text.
    let n = integer(v).map(|n| n as i64).or_else(|| v.as_str()?.parse::<i64>().ok())?;
    tones.iter().find(|v| v.as_i64() == Some(n)).cloned()
}
fn parameters(c: &Value, params: &serde_json::Map<String, Value>, strict: bool) -> Result<BTreeMap<String, Value>> {
    let mut result = BTreeMap::new();
    for (k, v) in params {
        let bit = match k.as_str() {
            "tone" => 4,
            "volume_level" => 8,
            "duration" => 16,
            _ => bail!("Unsupported siren parameter"),
        };
        if features(c) & bit == 0 {
            if strict {
                bail!("This siren does not support {k}; nothing was sent");
            }
            continue;
        }
        let value = match k.as_str() {
            "tone" => tone(c, v).ok_or("Choose an advertised siren tone")?,
            "volume_level" => json!(
                v.as_f64()
                    .filter(|n| n.is_finite() && (0.0..=1.0).contains(n))
                    .ok_or("Siren volume must be a number from 0 to 1")?
            ),
            _ => json!(
                integer(v)
                    .filter(|n| *n >= 0.0)
                    .ok_or("Siren duration must be a nonnegative whole number of seconds")? as u64
            ),
        };
        result.insert(k.clone(), value);
    }
    Ok(result)
}
pub fn receive(c: &Value, values: &mut Readings, role: &str, text: &str) -> bool {
    if role != "state" || text.is_empty() || text.len() > 8192 {
        return false;
    }
    let mut payload = if text == state_payload(c, true) || text == state_payload(c, false) || text == "None" {
        json!({"state":text})
    } else {
        let Ok(Value::Object(obj)) = serde_json::from_str(text) else {
            return false;
        };
        Value::Object(obj)
    };
    let obj = payload.as_object_mut().unwrap();
    let state = obj.remove("state");
    let mut touched = false;
    if let Some(v) = state.and_then(|v| v.as_str().map(String::from)) {
        let next = if v == state_payload(c, true) {
            Some("on")
        } else if v == state_payload(c, false) {
            Some("off")
        } else if v == "None" {
            Some("unknown")
        } else {
            None
        };
        if let Some(next) = next {
            values.insert("state".into(), next.into());
            touched = true;
        }
    }
    // Invalid parameter blocks cannot erase valid state or previous parameters.
    if let Ok(params) = parameters(c, obj, false) {
        for (k, v) in params {
            values.insert(k, v.to_string());
            touched = true;
        }
    }
    touched
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let mut attrs = json!({"available_tones":c.get("available_tones").cloned().unwrap_or(json!([])),
        "tone":null,"duration":null,"volume_level":null,"assumed_state":optimistic(c)});
    for k in ["tone", "duration", "volume_level"] {
        attrs[k] = values.get(k).and_then(|v| serde_json::from_str(v).ok()).unwrap_or(Value::Null);
    }
    (values.get("state").cloned().unwrap_or_else(|| if optimistic(c) { "off" } else { "unknown" }.into()), attrs)
}
pub fn command(
    c: &Value,
    values: &BTreeMap<String, String>,
    service: &str,
    data: &Value,
    entity_id: &str,
) -> Result<CommandPlan> {
    let data = data.as_object().ok_or("Siren data must be an object")?;
    let mut params = serde_json::Map::new();
    for (k, v) in data {
        if matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id") {
            continue;
        }
        if service != "turn_on" || !matches!(k.as_str(), "tone" | "duration" | "volume_level") {
            bail!("Unsupported field for this siren action; nothing was sent");
        }
        params.insert(k.clone(), v.clone());
    }
    let on = match service {
        "turn_on" => true,
        "turn_off" => false,
        "toggle" => match render(c, values).0.as_str() {
            "on" => false,
            "off" => true,
            _ => bail!("Siren state is unknown; choose on or off"),
        },
        _ => bail!("Unsupported siren action"),
    };
    let params = parameters(c, &params, true)?;
    let raw = if on { p(c, "payload_on", "ON") } else { p(c, "payload_off", "OFF") };
    let mut vars = json!({"state":raw});
    vars.as_object_mut().unwrap().extend(params.clone());
    let template = if on {
        s(c, "command_template")
    } else {
        s(c, "command_off_template").filter(|t| !t.is_empty()).or_else(|| s(c, "command_template"))
    };
    let payload = match template {
        Some(t) if !t.is_empty() => {
            vars["entity_id"] = json!(entity_id);
            tpl::render_variables(t, &raw, &vars)
                .ok_or("Unsupported or invalid siren command template; nothing was sent")?
        }
        _ => vars.to_string(),
    };
    // An intentionally suppressed command must not create an optimistic reading.
    if payload.is_empty() || payload == "None" {
        bail!("Siren command template produced no command; nothing was sent");
    }
    let mut plan = CommandPlan {
        messages: vec![(s(c, "command_topic").ok_or("Siren has no command topic")?.into(), payload)],
        updates: BTreeMap::new(),
    };
    if optimistic(c) {
        plan.updates.insert("state".into(), if on { "on" } else { "off" }.into());
        plan.updates.extend(params.into_iter().map(|(k, v)| (k, v.to_string())));
    }
    Ok(plan)
}
