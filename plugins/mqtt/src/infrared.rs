//! MQTT infrared emitters/receivers. Timings are signed microseconds, not absolute durations.
use super::{CommandPlan, Readings, actions, s, tpl, triggers};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
pub fn receiver(c: &Value) -> bool {
    c["schema"] == "receiver"
}
pub fn valid(c: &Value) -> bool {
    match s(c, "schema") {
        Some("receiver") => s(c, "state_topic").is_some_and(triggers::valid_filter),
        Some("emitter") => {
            s(c, "command_topic").is_some_and(|t| !t.is_empty() && t.len() <= 65535 && !t.contains(['+', '#', '\0']))
                && c.get("retain").is_none_or(Value::is_boolean)
        }
        _ => false,
    }
}
fn signal(v: &Value) -> Option<Value> {
    let times = v["timings"].as_array()?;
    if times.is_empty() || times.len() > 4096 {
        return None;
    }
    let mut total = 0u64;
    for t in times {
        let t = t.as_i64()?;
        if t == 0 || !(-10_000_000..=10_000_000).contains(&t) {
            return None;
        }
        total += t.unsigned_abs();
    }
    if total > 30_000_000 {
        return None;
    }
    let modulation = &v["modulation"];
    if !modulation.is_null() && !modulation.as_u64().is_some_and(|v| v == 0 || (10_000..=500_000).contains(&v)) {
        return None;
    }
    Some(json!({"timings":times,"modulation":modulation}))
}
pub fn receive(values: &mut Readings, text: &str) -> Result<Option<Value>> {
    if text.len() > 56 * 1024 {
        return Ok(None);
    }
    let Some(v) = serde_json::from_str::<Value>(text).ok().and_then(|v| signal(&v)) else { return Ok(None) };
    values.insert("state".into(), actions::recorded(values)?);
    values.insert("signal".into(), v.to_string());
    Ok(Some(v))
}
fn fingerprint(signal: &Value) -> String {
    format!("{:x}", Sha256::digest(signal.to_string().as_bytes()))
}
pub fn capture_event(signal: &Value, entity_id: &str, received_at: &str) -> Value {
    let count = signal["timings"].as_array().map_or(0, Vec::len);
    json!({"entity_id":entity_id,"received_at":received_at,"signal_id":fingerprint(signal),"modulation":signal["modulation"],
        "timing_count":count,"timings":if count<=256 {signal["timings"].clone()} else {Value::Null}})
}
pub fn last(values: &Readings, expected: Option<&str>) -> Result<Value> {
    if expected.is_some_and(|at| values.get("state").map(String::as_str) != Some(at)) {
        bail!("A newer signal arrived; this capture is no longer available");
    }
    let mut v: Value =
        serde_json::from_str(values.get("signal").ok_or("No live signal is available; press a remote button first")?)?;
    v["signal_id"] = json!(fingerprint(&v));
    v["received_at"] = json!(values.get("state"));
    Ok(v)
}
pub fn render(c: &Value, values: &Readings) -> (String, Value) {
    let signal = values.get("signal").and_then(|s| serde_json::from_str::<Value>(s).ok());
    (
        values.get("state").cloned().unwrap_or_else(|| "unknown".into()),
        json!({
            "device_class":s(c,"schema"),"has_signal":receiver(c)&&signal.is_some(),
            "signal_id":signal.as_ref().map(fingerprint),
        "timing_count":signal.as_ref().and_then(|v|v["timings"].as_array()).map(Vec::len),
            "modulation":signal.as_ref().map(|v|v["modulation"].clone()),"mqtt_restore_error":null
        }),
    )
}
pub fn command(c: &Value, service: &str, data: &Value, entity_id: &str) -> Result<CommandPlan> {
    if receiver(c) || service != "send_command" {
        bail!("This infrared entity cannot send commands");
    }
    let data = data.as_object().ok_or("Infrared command must be an object")?;
    if data.keys().any(|k| {
        !matches!(
            k.as_str(),
            "code"
                | "timings"
                | "modulation"
                | "repeat_count"
                | "entity_id"
                | "device_id"
                | "area_id"
                | "floor_id"
                | "label_id"
        )
    }) {
        bail!("Unsupported infrared command field; nothing was sent");
    }
    let repeats = match data.get("repeat_count") {
        None => 0,
        Some(v) => v.as_u64().filter(|n| *n <= 32).ok_or("Repeat count must be 0–32")?,
    };
    let mut vars = if let Some(code) = data.get("code") {
        if data.contains_key("timings") || data.contains_key("modulation") {
            bail!("Choose a code or raw timings, not both");
        }
        let code = code.as_str().filter(|s| !s.is_empty() && s.len() <= 56 * 1024).ok_or("Invalid infrared code")?;
        if let Ok(capture) = serde_json::from_str::<Value>(code) {
            signal(&capture).ok_or("Captured signal JSON must contain valid timings and optional modulation")?
        } else {
            let parsed = runewatt_ir::Signal::parse(code).map_err(|e| Error::invalid(e.to_string()))?;
            let timings: Vec<i64> = parsed
                .press((repeats as usize).max(parsed.default_repeats()))
                .iter()
                .enumerate()
                .map(|(i, t)| if i % 2 == 0 { i64::from(*t) } else { -i64::from(*t) })
                .collect();
            signal(&json!({"timings":timings,"modulation":parsed.frequency}))
                .ok_or("Infrared code exceeds signal limits")?
        }
    } else {
        signal(&Value::Object(data.clone())).ok_or("Provide valid signed timings and optional modulation")?
    };
    vars["repeat_count"] = json!(repeats);
    let wire = vars.to_string();
    vars["entity_id"] = json!(entity_id);
    vars["value"] = json!(wire);
    let payload = match s(c, "command_template").filter(|s| !s.is_empty()) {
        Some(t) => {
            tpl::render_variables(t, &wire, &vars).ok_or("Unsupported infrared command template; nothing was sent")?
        }
        None => wire,
    };
    if payload.is_empty() || payload == "None" || payload.len() > 60 * 1024 {
        bail!("Infrared command template produced an empty or oversized payload");
    }
    Ok(CommandPlan { messages: vec![(s(c, "command_topic").unwrap().into(), payload)], updates: BTreeMap::new() })
}
