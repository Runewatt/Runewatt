//! Sensor report validation, resets and meter reset timestamps.
use super::{Readings, s, triggers};
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use runewatt_plugin_sdk::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

// Home Assistant sensor classes reviewed on 2026-12-12. Custom classes alone
// do not imply numeric state; units, state class or precision still can.
const NUMERIC_CLASSES: &[&str] = &[
    "absolute_humidity",
    "apparent_power",
    "aqi",
    "area",
    "atmospheric_pressure",
    "battery",
    "blood_glucose_concentration",
    "carbon_monoxide",
    "conductivity",
    "current",
    "data_rate",
    "data_size",
    "distance",
    "duration",
    "energy",
    "energy_distance",
    "energy_storage",
    "frequency",
    "gas",
    "humidity",
    "illuminance",
    "irradiance",
    "moisture",
    "monetary",
    "nitrogen_dioxide",
    "nitrogen_monoxide",
    "nitrous_oxide",
    "ozone",
    "ph",
    "power_factor",
    "power",
    "precipitation",
    "precipitation_intensity",
    "pressure",
    "radon",
    "reactive_energy",
    "reactive_power",
    "signal_strength",
    "sound_pressure",
    "speed",
    "sulphur_dioxide",
    "temperature",
    "temperature_delta",
    "volatile_organic_compounds",
    "volatile_organic_compounds_parts",
    "voltage",
    "volume",
    "volume_storage",
    "volume_flow_rate",
    "water",
    "weight",
    "wind_direction",
    "wind_speed",
];

fn numeric(c: &Value) -> bool {
    if matches!(s(c, "device_class"), Some("enum" | "date" | "timestamp" | "uptime")) {
        return false;
    }
    s(c, "state_class").is_some()
        || s(c, "unit_of_measurement").is_some_and(|s| !s.trim().is_empty())
        || c["suggested_display_precision"].is_u64()
        || s(c, "device_class").is_some_and(|s| NUMERIC_CLASSES.contains(&s))
}

pub fn force_update(c: &Value) -> bool {
    c["force_update"] == true || s(c, "json_attributes_topic").is_some()
}

pub fn valid(c: &Value) -> bool {
    if s(c, "state_topic").is_none_or(|s| !triggers::valid_filter(s))
        || ["device_class", "state_class", "unit_of_measurement"]
            .iter()
            .any(|k| c.get(*k).is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| s.len() > 128)))
        || c.get("suggested_display_precision").is_some_and(|v| !v.is_u64())
        || c.get("force_update").is_some_and(|v| !v.is_boolean())
        || s(c, "state_class")
            .is_some_and(|s| !matches!(s, "measurement" | "measurement_angle" | "total" | "total_increasing"))
        || (c.get("last_reset_value_template").is_some() && s(c, "state_class") != Some("total"))
    {
        return false;
    }
    if let Some(options) = c.get("options") {
        if options.to_string().len() > 4096 {
            return false;
        }
        if s(c, "device_class") != Some("enum")
            || s(c, "state_class").is_some()
            || s(c, "unit_of_measurement").is_some_and(|s| !s.trim().is_empty())
        {
            return false;
        }
        let Some(options) = options.as_array() else { return false };
        if options.is_empty()
            || options.len() > 256
            || options.iter().any(|v| v.as_str().is_none_or(|s| s.chars().count() > 255))
            || options.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>().len() != options.len()
        {
            return false;
        }
    }
    true
}

fn timestamp(text: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(text.trim())
        .ok()
        .map(|t| t.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::AutoSi, true))
}

/// None means malformed/irrelevant; the literal reset becomes unknown.
pub fn state(c: &Value, text: &str) -> Option<String> {
    if text.chars().count() > 255 {
        return None;
    }
    if text == "None" {
        return Some("unknown".into());
    }
    if numeric(c) {
        let value = text.trim();
        return value.parse::<f64>().ok().filter(|n| n.is_finite()).map(|_| value.into());
    }
    match s(c, "device_class") {
        Some("date") => NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d")
            .ok()
            .or_else(|| DateTime::parse_from_rfc3339(text.trim()).ok().map(|t| t.date_naive()))
            .map(|d| d.format("%Y-%m-%d").to_string()),
        Some("timestamp" | "uptime") => timestamp(text),
        Some("enum") if c["options"].is_array() => {
            c["options"].as_array().unwrap().iter().any(|v| v.as_str() == Some(text)).then(|| text.into())
        }
        _ => Some(text.into()),
    }
}

pub fn reset(values: &mut Readings, text: &str) -> bool {
    let Some(value) = timestamp(text) else { return false };
    values.insert("last_reset".into(), value);
    true
}

pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let mut attrs = json!({"last_reset":values.get("last_reset"),"options":c["options"],
        "suggested_display_precision":c["suggested_display_precision"]});
    for key in ["unit_of_measurement", "state_class"] {
        if let Some(value) = s(c, key).filter(|s| !s.trim().is_empty()) {
            attrs[key] = json!(value);
        }
    }
    (values.get("state").cloned().unwrap_or_else(|| "unknown".into()), attrs)
}
