//! Timed binary readings recover their original expiry and delayed-off deadlines.
use super::{Cfg, p, readings::Readings};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use sha2::{Digest, Sha256};

#[derive(Default)]
pub struct Times {
    pub received: Option<u64>,
    pub expires: Option<u64>,
    pub off: Option<u64>,
}
fn digest(value: Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
fn key(broker: &Cfg, uid: &str) -> String {
    format!(
        "mqtt-binary-v1:{}",
        digest(json!([broker.broker, broker.tls, broker.username, broker.discovery_prefix, uid]))
    )
}
pub fn enabled(component: &str, c: &Value) -> bool {
    component == "binary_sensor"
        && (c["expire_after"].as_u64().is_some_and(|n| n > 0) || c["off_delay"].as_u64().is_some())
}
pub fn signature(c: &Value) -> String {
    digest(json!([
        c["state_topic"],
        c["value_template"],
        c["expire_after"],
        c["off_delay"],
        c["payload_on"],
        c["payload_off"],
        c["device_class"]
    ]))
}
pub fn render(c: &Value, values: &Readings) -> (String, Value) {
    let state = match values.get("state").map(String::as_str) {
        Some(s) if s == p(c, "payload_on", "ON") => "on",
        Some(s) if s == p(c, "payload_off", "OFF") => "off",
        _ => "unknown",
    };
    (state.into(), json!({}))
}
fn expiry(c: &Value, at: u64) -> Option<u64> {
    c["expire_after"].as_u64().filter(|n| *n > 0).map(|n| at.saturating_add(n.saturating_mul(1000)))
}
fn off(c: &Value, at: u64, state: &str) -> Option<u64> {
    (state == "on").then(|| c["off_delay"].as_u64()).flatten().map(|n| at.saturating_add(n.saturating_mul(1000)))
}
pub fn save(broker: &Cfg, uid: &str, c: &Value, values: &Readings, at: u64) -> Result<()> {
    let state = render(c, values).0;
    let result = storage::set_json(
        &key(broker, uid),
        &json!({
            "version":1,"config":signature(c),"state":state,"received_at":at,
            "expires_at":expiry(c,at),"off_at":off(c,at,&state)
        }),
    );
    if result.is_err() {
        let _ = forget(broker, uid);
    }
    result
}
pub fn restore(broker: &Cfg, uid: &str, c: &Value, values: &mut Readings) -> Result<Times> {
    let Some(bytes) = storage::get(&key(broker, uid))? else { return Ok(Times::default()) };
    if bytes.len() > 4096 {
        bail!("stored binary sensor exceeds its size limit");
    }
    let saved: Value = serde_json::from_slice(&bytes)?;
    if saved["version"] != 1 {
        bail!("unsupported stored binary sensor version");
    }
    if saved["config"] != signature(c) {
        return Ok(Times::default());
    }
    let state = saved["state"]
        .as_str()
        .filter(|s| matches!(*s, "on" | "off" | "unknown"))
        .ok_or("stored binary sensor has an invalid reading")?;
    let at = saved["received_at"].as_u64().ok_or("stored binary sensor has no report time")?;
    let expires = expiry(c, at);
    let off = off(c, at, state);
    if saved.get("expires_at") != Some(&json!(expires)) || saved.get("off_at") != Some(&json!(off)) {
        bail!("stored binary sensor has invalid deadlines");
    }
    let now = timers::now_ms();
    if now < at || expires.is_some_and(|end| now >= end) {
        return Ok(Times::default());
    }
    let state = if off.is_some_and(|end| now >= end) { "off" } else { state };
    values.insert(
        "state".into(),
        match state {
            "on" => p(c, "payload_on", "ON"),
            "off" => p(c, "payload_off", "OFF"),
            _ => "None".into(),
        },
    );
    Ok(Times { received: Some(at), expires, off: off.filter(|end| now < *end) })
}
pub fn forget(broker: &Cfg, uid: &str) -> Result<()> {
    storage::delete(&key(broker, uid))
}
