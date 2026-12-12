//! Recover command estimates without replaying device commands.
use super::{Cfg, Readings, switch, value_control};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use sha2::{Digest, Sha256};

pub fn owns(component: &str) -> bool {
    matches!(component, "switch" | "number" | "select" | "text")
}
pub fn enabled(component: &str, c: &Value) -> bool {
    owns(component) && value_control::optimistic(c)
}
fn digest(value: Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
fn key(b: &Cfg, uid: &str) -> String {
    format!("mqtt-control-v1:{}", digest(json!([b.broker, b.tls, b.username, b.discovery_prefix, uid])))
}
pub fn signature(c: &Value) -> String {
    digest(json!([
        c["command_topic"],
        c["command_template"],
        c["state_topic"],
        c["value_template"],
        value_control::optimistic(c),
        c["payload_on"],
        c["payload_off"],
        c["state_on"],
        c["state_off"],
        c["min"],
        c["max"],
        c["step"],
        c["options"],
        c["pattern"],
        c["mode"],
        c["device_class"],
        c["unit_of_measurement"]
    ]))
}
pub fn render(component: &str, c: &Value, values: &Readings) -> (String, Value) {
    if component == "switch" { switch::render(c, values) } else { value_control::render(component, c, values) }
}
pub fn save(b: &Cfg, uid: &str, c: &Value, values: &Readings) -> Result<()> {
    let result =
        storage::set_json(&key(b, uid), &json!({"version":1,"config":signature(c),"state":values.get("state")}));
    // Never substitute an older estimate if storing its replacement failed.
    if result.is_err() {
        let _ = forget(b, uid);
    }
    result
}
pub fn restore(b: &Cfg, uid: &str, component: &str, c: &Value, values: &mut Readings) -> Result<()> {
    let Some(bytes) = storage::get(&key(b, uid))? else { return Ok(()) };
    if bytes.len() > 4096 {
        bail!("Stored control state exceeds its size limit");
    }
    let saved: Value = serde_json::from_slice(&bytes)?;
    if saved["version"] != 1 {
        bail!("Unsupported stored control state version");
    }
    if saved["config"] != signature(c) {
        return Ok(());
    }
    match saved.get("state") {
        Some(Value::Null) if component != "switch" => {
            values.remove("state");
        }
        Some(Value::String(state))
            if (component == "switch" && matches!(state.as_str(), "on" | "off" | "unknown"))
                || (component != "switch" && value_control::valid_reading(component, c, state)) =>
        {
            values.insert("state".into(), state.clone());
        }
        _ => bail!("Stored control state is invalid"),
    }
    Ok(())
}
pub fn forget(b: &Cfg, uid: &str) -> Result<()> {
    storage::delete(&key(b, uid))
}
