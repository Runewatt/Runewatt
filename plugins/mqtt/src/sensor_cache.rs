//! Expiring measurements retain their original deadline across reloads.
use super::{Cfg, readings::Readings, sensor};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use sha2::{Digest, Sha256};

fn digest(value: Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
fn key(broker: &Cfg, uid: &str) -> String {
    format!(
        "mqtt-sensor-v1:{}",
        digest(json!([broker.broker, broker.tls, broker.username, broker.discovery_prefix, uid]))
    )
}
pub fn enabled(component: &str, c: &Value) -> bool {
    component == "sensor" && c["expire_after"].as_u64().is_some_and(|s| s > 0)
}
pub fn signature(c: &Value) -> String {
    digest(json!([
        c["state_topic"],
        c["value_template"],
        c["expire_after"],
        c["device_class"],
        c["state_class"],
        c["unit_of_measurement"],
        c["suggested_display_precision"],
        c["options"],
        c["last_reset_value_template"]
    ]))
}
pub fn save(broker: &Cfg, uid: &str, cfg: &Value, values: &Readings, deadline: Option<u64>) -> Result<()> {
    let Some(deadline) = deadline else { return Ok(()) };
    let Some(state) = values.get("state") else { return Ok(()) };
    let result = storage::set_json(
        &key(broker, uid),
        &json!({
            "version":1, "config":signature(cfg), "state":state,
            "last_reset":values.get("last_reset"), "expires_at":deadline,
            "received_at":deadline.saturating_sub(cfg["expire_after"].as_u64().unwrap().saturating_mul(1000))
        }),
    );
    // A failed replacement must not restore an older measurement as the latest one.
    if result.is_err() {
        let _ = forget(broker, uid);
    }
    result
}
pub fn restore(broker: &Cfg, uid: &str, cfg: &Value, values: &mut Readings) -> Result<Option<u64>> {
    let Some(bytes) = storage::get(&key(broker, uid))? else { return Ok(None) };
    if bytes.len() > 4096 {
        bail!("stored MQTT sensor exceeds its size limit");
    }
    let saved: Value = serde_json::from_slice(&bytes)?;
    if saved["version"] != 1 {
        bail!("unsupported stored MQTT sensor version");
    }
    if saved["config"] != signature(cfg) {
        return Ok(None);
    }
    let at = saved["received_at"].as_u64().ok_or("stored sensor has no report time")?;
    let end = saved["expires_at"].as_u64().ok_or("stored sensor has no expiry time")?;
    if end != at.saturating_add(cfg["expire_after"].as_u64().unwrap().saturating_mul(1000)) {
        bail!("stored sensor has an invalid expiry time");
    }
    let now = timers::now_ms();
    if now < at || now >= end {
        return Ok(None);
    }
    let state = saved["state"].as_str().ok_or("stored sensor has no reading")?;
    // Cached states have already passed normalization, including the unknown sentinel.
    if state != "unknown" && sensor::state(cfg, state).as_deref() != Some(state) {
        bail!("stored sensor has an invalid reading");
    }
    if let Some(reset) = saved["last_reset"].as_str()
        && !sensor::reset(values, reset)
    {
        bail!("stored sensor has an invalid reset timestamp");
    }
    values.insert("state".into(), state.into());
    Ok(Some(end))
}
pub fn forget(broker: &Cfg, uid: &str) -> Result<()> {
    storage::delete(&key(broker, uid))
}
