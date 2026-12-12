//! Recover command estimates without replaying device commands.
use super::{
    Cfg, Readings, climate, cover, fan, humidifier, light, lock, siren, switch, temporal, value_control, valve,
    water_heater,
};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use sha2::{Digest, Sha256};

pub fn owns(component: &str) -> bool {
    matches!(
        component,
        "switch"
            | "number"
            | "select"
            | "text"
            | "light"
            | "fan"
            | "lock"
            | "cover"
            | "climate"
            | "water_heater"
            | "humidifier"
            | "valve"
            | "siren"
            | "date"
            | "time"
            | "datetime"
    )
}
pub fn enabled(component: &str, c: &Value) -> bool {
    match component {
        "light" => light::cache::enabled(c),
        "fan" => fan::cache::enabled(c),
        "cover" => cover::cache::enabled(c),
        "climate" => climate::cache::enabled(c),
        "water_heater" => water_heater::cache::enabled(c),
        "humidifier" => humidifier::cache::enabled(c),
        "valve" => valve::cache::enabled(c),
        "siren" => siren::cache::enabled(c),
        "date" | "time" | "datetime" => temporal::optimistic(c),
        _ => owns(component) && value_control::optimistic(c),
    }
}
fn digest(value: Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
fn key(b: &Cfg, uid: &str) -> String {
    format!("mqtt-control-v1:{}", digest(json!([b.broker, b.tls, b.username, b.discovery_prefix, uid])))
}
pub fn signature(component: &str, c: &Value) -> String {
    if matches!(component, "date" | "time" | "datetime") {
        return digest(json!([
            component,
            c["command_topic"],
            c["command_template"],
            c["state_topic"],
            c["value_template"],
            temporal::optimistic(c),
            c["timezone"]
        ]));
    }
    if component == "light" {
        return digest(light::cache::signature(c));
    }
    if component == "fan" {
        return digest(fan::cache::signature(c));
    }
    if component == "lock" {
        return digest(lock::signature(c));
    }
    if component == "cover" {
        return digest(cover::cache::signature(c));
    }
    if component == "climate" {
        return digest(climate::cache::signature(c));
    }
    if component == "water_heater" {
        return digest(water_heater::cache::signature(c));
    }
    if component == "humidifier" {
        return digest(humidifier::cache::signature(c));
    }
    if component == "valve" {
        return digest(valve::cache::signature(c));
    }
    if component == "siren" {
        return digest(siren::cache::signature(c));
    }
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
    match component {
        "light" => light::render(c, values),
        "fan" => fan::render(c, values),
        "cover" => cover::render(c, values),
        "climate" => climate::render(c, values),
        "water_heater" => water_heater::render(c, values),
        "humidifier" => humidifier::render(c, values),
        "valve" => valve::render(c, values),
        "siren" => siren::render(c, values),
        "switch" => switch::render(c, values),
        "lock" => lock::render(c, values),
        "date" | "time" | "datetime" => temporal::render(c, values),
        _ => value_control::render(component, c, values),
    }
}
pub fn save(b: &Cfg, uid: &str, component: &str, c: &Value, values: &Readings) -> Result<()> {
    let mut saved = json!({"version":1,"config":signature(component,c)});
    if component == "light" {
        saved["values"] = json!(light::cache::fields(c, values));
    } else if component == "fan" {
        saved["values"] = json!(fan::cache::fields(c, values));
    } else if component == "cover" {
        saved["values"] = json!(cover::cache::fields(c, values));
    } else if component == "climate" {
        saved["values"] = json!(climate::cache::fields(c, values));
    } else if component == "water_heater" {
        saved["values"] = json!(water_heater::cache::fields(c, values));
    } else if component == "humidifier" {
        saved["values"] = json!(humidifier::cache::fields(c, values));
    } else if component == "valve" {
        saved["values"] = json!(valve::cache::fields(c, values));
    } else if component == "siren" {
        saved["values"] = json!(siren::cache::fields(c, values));
    } else {
        saved["state"] = json!(values.get("state"));
    }
    let result = storage::set_json(&key(b, uid), &saved);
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
    if saved["config"] != signature(component, c) {
        return Ok(());
    }
    if component == "light" {
        return light::cache::restore(c, &saved["values"], values);
    }
    if component == "fan" {
        return fan::cache::restore(c, &saved["values"], values);
    }
    if component == "cover" {
        return cover::cache::restore(c, &saved["values"], values);
    }
    if component == "climate" {
        return climate::cache::restore(c, &saved["values"], values);
    }
    if component == "water_heater" {
        return water_heater::cache::restore(c, &saved["values"], values);
    }
    if component == "humidifier" {
        return humidifier::cache::restore(c, &saved["values"], values);
    }
    if component == "valve" {
        return valve::cache::restore(c, &saved["values"], values);
    }
    if component == "siren" {
        return siren::cache::restore(c, &saved["values"], values);
    }
    if matches!(component, "date" | "time" | "datetime") {
        match saved.get("state") {
            Some(Value::Null) => {
                values.remove("state");
            }
            Some(Value::String(state)) if temporal::valid_cached(component, state) => {
                values.insert("state".into(), state.clone());
            }
            _ => bail!("Stored date/time state is invalid"),
        }
        return Ok(());
    }
    match saved.get("state") {
        Some(Value::Null) if !matches!(component, "switch" | "lock") => {
            values.remove("state");
        }
        Some(Value::String(state))
            if (component == "switch" && matches!(state.as_str(), "on" | "off" | "unknown"))
                || (component == "lock" && lock::valid_reading(state))
                || (!matches!(component, "switch" | "lock") && value_control::valid_reading(component, c, state)) =>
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
