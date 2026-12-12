//! Last events are snapshots, never messages to replay.
use super::{Cfg, event, readings::Readings};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use sha2::{Digest, Sha256};

fn digest(value: Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}

fn key(broker: &Cfg, uid: &str) -> String {
    // A password rotation must not lose history. Broker/account/prefix changes must
    // not restore another source's event. Never store credentials in cache keys.
    format!(
        "mqtt-event-v1:{}",
        digest(json!([broker.broker, broker.tls, broker.username, broker.discovery_prefix, uid]))
    )
}

pub fn signature(c: &Value) -> String {
    digest(json!([c["state_topic"], c["value_template"], c["event_types"]]))
}

pub fn save(broker: &Cfg, uid: &str, cfg: &Value, values: &Readings) -> Result<()> {
    let data: Value = serde_json::from_str(values.get("event").ok_or("missing event details")?)?;
    storage::set_json(
        &key(broker, uid),
        &json!({
            "version":1,"config":signature(cfg),"state":values.get("state"),"event":data
        }),
    )
}

pub fn restore(broker: &Cfg, uid: &str, cfg: &Value, values: &mut Readings) -> Result<bool> {
    let Some(bytes) = storage::get(&key(broker, uid))? else { return Ok(false) };
    if bytes.len() > 4096 {
        bail!("stored MQTT event exceeds its size limit");
    }
    let saved: Value = serde_json::from_slice(&bytes)?;
    if saved["version"] != 1 {
        bail!("unsupported stored MQTT event version");
    }
    if saved["config"] != signature(cfg) {
        return Ok(false);
    }
    let timestamp = saved["state"].as_str().ok_or("stored MQTT event has no timestamp")?;
    let at = chrono::DateTime::parse_from_rfc3339(timestamp)
        .map_err(|_| Error::invalid("stored MQTT event has an invalid timestamp"))?
        .timestamp_millis();
    if at < 0 || !event::receive(cfg, values, &saved["event"].to_string(), at as u64) {
        bail!("stored MQTT event is invalid");
    }
    Ok(true)
}

pub fn forget(broker: &Cfg, uid: &str) -> Result<()> {
    storage::delete(&key(broker, uid))
}
