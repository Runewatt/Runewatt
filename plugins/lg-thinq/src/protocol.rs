//! ThinQ Connect's reported profiles and laundry state shapes. See README for provenance.
use runewatt_plugin_sdk::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
}
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
pub fn supported(kind: &str) -> bool {
    matches!(
        kind,
        "DEVICE_WASHER"
            | "DEVICE_DRYER"
            | "DEVICE_WASHTOWER"
            | "DEVICE_WASHTOWER_WASHER"
            | "DEVICE_WASHTOWER_DRYER"
            | "DEVICE_WASHCOMBO_MAIN"
            | "DEVICE_WASHCOMBO_MINI"
    )
}
#[derive(Clone, Deserialize, Serialize)]
pub struct Device {
    pub id: String,
    pub alias: String,
    pub model: String,
    pub kind: String,
    pub profile: Option<Value>,
}
pub fn inventory(value: &Value) -> Result<Vec<Device>> {
    let entries = value.as_array().filter(|v| v.len() <= 128).ok_or("ThinQ returned an invalid device list.")?;
    let mut seen = BTreeSet::new();
    let mut devices = Vec::new();
    for entry in entries {
        let id = entry["deviceId"].as_str().filter(|id| valid_id(id)).ok_or("ThinQ returned an invalid device ID.")?;
        if !seen.insert(id) {
            bail!("ThinQ returned duplicate device IDs.");
        }
        let info = &entry["deviceInfo"];
        let kind = text(&info["deviceType"]).ok_or("ThinQ returned an invalid device type.")?;
        if supported(kind) {
            devices.push(Device {
                id: id.into(),
                alias: text(&info["alias"]).unwrap_or("LG laundry").into(),
                model: text(&info["modelName"]).unwrap_or("LG appliance").into(),
                kind: kind.into(),
                profile: None,
            });
        }
    }
    if devices.len() > 24 {
        bail!("ThinQ returned more than 24 laundry devices; this account exceeds the monitor limit.");
    }
    Ok(devices)
}

pub struct Part<'a> {
    pub key: &'a str,
    pub property: &'a Value,
    pub error: &'a Value,
    pub state: &'a Value,
}
pub fn parts<'a>(device: &Device, profile: &'a Value, state: &'a Value) -> Result<Vec<Part<'a>>> {
    let mut out = Vec::new();
    if device.kind == "DEVICE_WASHTOWER" {
        for key in ["washer", "dryer"] {
            let child = &profile[key];
            if child["property"].is_object() {
                out.push(Part { key, property: &child["property"], error: &child["error"], state: &state[key] });
            }
        }
    } else if let Some(properties) = profile["property"].as_array() {
        if properties.len() > 4 {
            bail!("ThinQ returned too many laundry locations.");
        }
        let mut seen = BTreeSet::new();
        for property in properties {
            let key = property
                .pointer("/location/locationName")
                .and_then(Value::as_str)
                .filter(|s| matches!(*s, "MAIN" | "MINI"))
                .ok_or("ThinQ returned an unsupported laundry location.")?;
            if !seen.insert(key) {
                bail!("ThinQ returned duplicate laundry locations.");
            }
            if (device.kind == "DEVICE_WASHCOMBO_MAIN" && key != "MAIN")
                || (device.kind == "DEVICE_WASHCOMBO_MINI" && key != "MINI")
            {
                continue;
            }
            let value = state
                .as_array()
                .and_then(|items| {
                    let mut matches = items
                        .iter()
                        .filter(|v| v.pointer("/location/locationName").and_then(Value::as_str) == Some(key));
                    let first = matches.next()?;
                    matches.next().is_none().then_some(first)
                })
                .unwrap_or(&Value::Null);
            out.push(Part { key, property, error: &profile["error"], state: value });
        }
    } else if profile["property"].is_object() {
        out.push(Part { key: "main", property: &profile["property"], error: &profile["error"], state });
    } else {
        bail!("ThinQ returned an unsupported laundry profile.");
    }
    if out.is_empty() {
        bail!("ThinQ returned no supported laundry profiles.");
    }
    Ok(out)
}
fn readable(profile: &Value) -> bool {
    profile["mode"].as_array().is_some_and(|m| m.iter().any(|v| v == "r"))
}
fn reported(profile: &Value, raw: &Value) -> Option<String> {
    let value = text(raw)?;
    let allowed = profile.pointer("/value/r").and_then(Value::as_array)?;
    (allowed.len() <= 128 && allowed.iter().any(|v| v.as_str() == Some(value))).then(|| value.to_ascii_lowercase())
}
pub struct Reading {
    pub key: &'static str,
    pub name: &'static str,
    pub value: Option<String>,
    pub minutes: bool,
    pub options: Vec<String>,
}
pub fn readings(part: &Part<'_>) -> Vec<Reading> {
    let mut out = Vec::new();
    for (resource, field, name) in [
        ("runState", "currentState", "Cycle state"),
        ("operation", "washerOperationMode", "Washer operation"),
        ("operation", "dryerOperationMode", "Dryer operation"),
        ("mode", "washerMode", "Laundry mode"),
    ] {
        let p = &part.property[resource][field];
        if readable(p) {
            let options = p
                .pointer("/value/r")
                .and_then(Value::as_array)
                .filter(|a| a.len() <= 128)
                .map(|a| a.iter().filter_map(text).map(str::to_ascii_lowercase).collect())
                .unwrap_or_default();
            out.push(Reading {
                key: field,
                name,
                value: reported(p, &part.state[resource][field]),
                minutes: false,
                options,
            });
        }
    }
    for (key, name, hour, minute) in [
        ("remaining_time", "Remaining time", "remainHour", "remainMinute"),
        ("total_time", "Total time", "totalHour", "totalMinute"),
        ("time_to_start", "Time until start", "relativeHourToStart", "relativeMinuteToStart"),
        ("time_to_stop", "Time until stop", "relativeHourToStop", "relativeMinuteToStop"),
    ] {
        if readable(&part.property["timer"][hour]) && readable(&part.property["timer"][minute]) {
            // Both components must be explicit. Zero hours is not absent, and a duration is not a wall-clock time.
            let value = part.state["timer"][hour]
                .as_u64()
                .filter(|v| *v <= 168)
                .zip(part.state["timer"][minute].as_u64().filter(|v| *v < 60))
                .map(|(h, m)| (h * 60 + m).to_string());
            out.push(Reading { key, name, value, minutes: true, options: vec![] });
        }
    }
    if readable(&part.property["cycle"]["cycleCount"]) {
        out.push(Reading {
            key: "cycle_count",
            name: "Cycle count",
            value: part.state["cycle"]["cycleCount"].as_u64().map(|v| v.to_string()),
            minutes: false,
            options: vec![],
        });
    }
    if let Some(errors) = part.error.as_array().filter(|a| !a.is_empty() && a.len() <= 128) {
        let value = text(&part.state["error"])
            .filter(|raw| errors.iter().any(|v| v.as_str() == Some(raw)))
            .map(str::to_ascii_lowercase);
        out.push(Reading {
            key: "error",
            name: "Reported error",
            value,
            minutes: false,
            options: errors.iter().filter_map(text).map(str::to_ascii_lowercase).collect(),
        });
    }
    out
}
