//! MQTT HVAC capabilities, bounded reports and command plans.
use super::{CommandPlan, control_command, p, s, tpl, triggers};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

pub(super) mod cache;

// role, report topic, report template, command prefix, public attribute
pub const FIELDS: &[(&str, &str, &str, &str, &str)] = &[
    ("mode", "mode_state_topic", "mode_state_template", "mode", "hvac_mode"),
    ("temp", "temperature_state_topic", "temperature_state_template", "temperature", "temperature"),
    ("low", "temperature_low_state_topic", "temperature_low_state_template", "temperature_low", "target_temp_low"),
    ("high", "temperature_high_state_topic", "temperature_high_state_template", "temperature_high", "target_temp_high"),
    ("curr", "current_temperature_topic", "current_temperature_template", "", "current_temperature"),
    ("fan", "fan_mode_state_topic", "fan_mode_state_template", "fan_mode", "fan_mode"),
    ("preset", "preset_mode_state_topic", "preset_mode_value_template", "preset_mode", "preset_mode"),
    ("swing", "swing_mode_state_topic", "swing_mode_state_template", "swing_mode", "swing_mode"),
    (
        "horizontal",
        "swing_horizontal_mode_state_topic",
        "swing_horizontal_mode_state_template",
        "swing_horizontal_mode",
        "swing_horizontal_mode",
    ),
    ("humidity", "target_humidity_state_topic", "target_humidity_state_template", "target_humidity", "humidity"),
    ("current_humidity", "current_humidity_topic", "current_humidity_template", "", "current_humidity"),
    ("action", "action_topic", "action_template", "", "hvac_action"),
];
fn has(c: &Value, prefix: &str) -> bool {
    s(c, &format!("{prefix}_command_topic")).is_some()
}
fn optimistic(c: &Value, role: &str) -> bool {
    c["optimistic"] == true || FIELDS.iter().find(|f| f.0 == role).is_some_and(|f| s(c, f.1).is_none())
}
fn fahrenheit(c: &Value) -> bool {
    match s(c, "temperature_unit") {
        Some(unit) => matches!(unit, "F" | "°F"),
        None => {
            runewatt_plugin_sdk::locale::current().unit_system == runewatt_plugin_sdk::locale::UnitSystem::UsCustomary
        }
    }
}
pub fn default_unit(c: &mut Value) {
    if c.is_object() && c.get("temperature_unit").is_none() {
        c["temperature_unit"] = json!(if fahrenheit(c) { "F" } else { "C" });
    }
}
fn number(c: &Value, key: &str, default: f64) -> f64 {
    c[key].as_f64().unwrap_or(default)
}
fn bounds(c: &Value) -> (f64, f64) {
    (
        number(c, "min_temp", if fahrenheit(c) { 44.6 } else { 7.0 }),
        number(c, "max_temp", if fahrenheit(c) { 95.0 } else { 35.0 }),
    )
}
fn choices(c: &Value, role: &str) -> Vec<String> {
    let (key, default): (&str, &[&str]) = match role {
        "mode" => ("modes", &["auto", "off", "cool", "heat", "dry", "fan_only"]),
        "fan" => ("fan_modes", &["auto", "low", "medium", "high"]),
        "swing" => ("swing_modes", &["on", "off"]),
        "horizontal" => ("swing_horizontal_modes", &["on", "off"]),
        "preset" => ("preset_modes", &[]),
        _ => return vec![],
    };
    let mut list = c[key]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>())
        .unwrap_or_else(|| default.iter().map(|s| s.to_string()).collect());
    if role == "preset" && !list.is_empty() {
        list.insert(0, "none".into());
    }
    list
}
pub fn features(c: &Value) -> u32 {
    let mut f = 0;
    for (prefix, bit) in [
        ("temperature", 1),
        ("temperature_low", 2),
        ("temperature_high", 2),
        ("target_humidity", 4),
        ("fan_mode", 8),
        ("preset_mode", 16),
        ("swing_mode", 32),
        ("swing_horizontal_mode", 512),
    ] {
        if has(c, prefix) {
            f |= bit;
        }
    }
    if has(c, "power") {
        f |= 128 | 256;
    } else if has(c, "mode") {
        let modes = choices(c, "mode");
        if modes.iter().any(|s| s == "off") {
            f |= 128;
        }
        if modes.iter().any(|s| s != "off") {
            f |= 256;
        }
    }
    f
}
pub fn valid(c: &Value) -> bool {
    if c.as_object().is_none_or(|m| {
        m.iter().any(|(key, v)| {
            if key.ends_with("_command_topic") {
                v.as_str().is_none_or(|t| t.is_empty() || t.len() > 65535 || t.contains(['+', '#', '\0']))
            } else if FIELDS.iter().any(|f| f.1 == key) {
                v.as_str().is_none_or(|t| !triggers::valid_filter(t))
            } else {
                false
            }
        })
    }) {
        return false;
    }
    if ["optimistic", "retain"].iter().any(|k| c.get(*k).is_some_and(|v| !v.is_boolean())) {
        return false;
    }
    if c.get("temperature_unit").is_some_and(|v| !matches!(v.as_str(), Some("C" | "F" | "°C" | "°F"))) {
        return false;
    }
    for k in ["min_temp", "max_temp", "temp_step", "initial", "min_humidity", "max_humidity", "precision"] {
        if c.get(k).is_some_and(|v| v.as_f64().is_none_or(|n| !n.is_finite())) {
            return false;
        }
    }
    let (lo, hi) = bounds(c);
    let floor = if fahrenheit(c) { -459.67 } else { -273.15 };
    if lo < floor
        || hi > 10000.0
        || lo >= hi
        || number(c, "temp_step", 1.0) <= 0.0
        || number(c, "temp_step", 1.0) > hi - lo
    {
        return false;
    }
    if c["initial"].as_f64().is_some_and(|v| v < lo || v > hi) {
        return false;
    }
    if c["precision"].as_f64().is_some_and(|n| !matches!(n, 0.1 | 0.5 | 1.0)) {
        return false;
    }
    let (lo, hi) = (number(c, "min_humidity", 30.0), number(c, "max_humidity", 99.0));
    if lo < 0.0 || hi > 100.0 || lo >= hi {
        return false;
    }
    // Reserve space for readings and the separate 8 KiB JSON-attributes snapshot
    // within the host's 16 KiB entity-attributes limit.
    let list_bytes: usize = ["modes", "fan_modes", "swing_modes", "swing_horizontal_modes", "preset_modes"]
        .iter()
        .filter_map(|key| c.get(*key))
        .map(|v| v.to_string().len())
        .sum();
    if list_bytes > 4096 {
        return false;
    }
    for (key, role) in [
        ("modes", "mode"),
        ("fan_modes", "fan"),
        ("swing_modes", "swing"),
        ("swing_horizontal_modes", "horizontal"),
        ("preset_modes", "preset"),
    ] {
        if let Some(list) = c.get(key) {
            let Some(list) = list.as_array() else {
                return false;
            };
            if list.len() > 64
                || (role != "preset" && list.is_empty())
                || list.iter().enumerate().any(|(i, v)| {
                    v.as_str().is_none_or(|s| {
                        s.is_empty()
                            || s.len() > 128
                            || s.chars().any(char::is_control)
                            || s == "None"
                            || (role == "preset" && s == "none")
                            || (role == "mode"
                                && !matches!(s, "auto" | "off" | "cool" | "heat" | "dry" | "fan_only" | "heat_cool"))
                    }) || list[..i].contains(v)
                })
            {
                return false;
            }
        }
    }
    if has(c, "preset_mode") && choices(c, "preset").is_empty() {
        return false;
    }
    for key in ["payload_on", "payload_off"] {
        if c.get(key).is_some_and(|v| v.as_str().is_none_or(|s| s.is_empty() || s.len() > 1024 || s.contains('\0'))) {
            return false;
        }
    }
    p(c, "payload_on", "ON") != p(c, "payload_off", "OFF")
}
pub fn receive(c: &Value, values: &mut super::Readings, role: &str, text: &str) -> bool {
    if text.is_empty() || text.len() > 65536 || !FIELDS.iter().any(|f| f.0 == role) {
        return false;
    }
    let value = if text == "None" {
        if role == "preset" { "none".into() } else { "None".into() }
    } else if matches!(role, "mode" | "fan" | "swing" | "horizontal" | "preset") {
        if !choices(c, role).iter().any(|s| s == text) {
            return false;
        }
        text.into()
    } else if role == "action" {
        if !matches!(text, "off" | "heating" | "cooling" | "drying" | "idle" | "fan" | "defrosting" | "preheating") {
            return false;
        }
        text.into()
    } else {
        let Ok(n) = text.parse::<f64>() else {
            return false;
        };
        let (lo, hi) = if matches!(role, "humidity" | "current_humidity") {
            (0.0, 100.0)
        } else {
            (if fahrenheit(c) { -459.67 } else { -273.15 }, 10000.0)
        };
        if !n.is_finite() || n < lo || n > hi {
            return false;
        }
        n.to_string()
    };
    if role == "mode" && !matches!(value.as_str(), "off" | "None") {
        values.insert("last_mode".into(), value.clone());
    }
    if role == "mode" {
        values.touch("last_mode");
    }
    if matches!(role, "mode" | "temp" | "low" | "high") {
        values.touch("setpoints");
    }
    if value != "None" {
        if role == "temp" {
            values.insert("setpoints".into(), "single".into());
        }
        if matches!(role, "low" | "high") {
            values.insert("setpoints".into(), "range".into());
        }
        if role == "mode"
            && let Some(mode) = setpoint_mode(c, &value)
        {
            values.insert("setpoints".into(), mode.into());
        }
    }
    values.insert(role.into(), value);
    true
}
fn setpoint_mode(c: &Value, mode: &str) -> Option<&'static str> {
    if (has(c, "temperature") || s(c, "temperature_state_topic").is_some())
        && (has(c, "temperature_low")
            || has(c, "temperature_high")
            || s(c, "temperature_low_state_topic").is_some()
            || s(c, "temperature_high_state_topic").is_some())
    {
        if mode == "heat_cool" && optimistic(c, "temp") {
            return Some("range");
        }
        if matches!(mode, "heat" | "cool") && optimistic(c, "low") && optimistic(c, "high") {
            return Some("single");
        }
    }
    None
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let (lo, hi) = bounds(c);
    let mut attrs = json!({"temperature_unit":if fahrenheit(c) {"°F"} else {"°C"},"min_temp":lo,"max_temp":hi,
        "target_temp_step":number(c,"temp_step",1.0),"precision":number(c,"precision",if fahrenheit(c) {1.0} else {0.1}),
        "target_temp_low_supported":has(c,"temperature_low"),"target_temp_high_supported":has(c,"temperature_high"),
        "min_humidity":number(c,"min_humidity",30.0),"max_humidity":number(c,"max_humidity",99.0)});
    for (role, _, _, prefix, attr) in FIELDS {
        if *role == "mode" {
            continue;
        }
        attrs[*attr] = if matches!(*role, "fan" | "preset" | "swing" | "horizontal" | "action") {
            values.get(*role).filter(|s| *s != "None").map(|v| json!(v)).unwrap_or(Value::Null)
        } else {
            values
                .get(*role)
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| {
                    (matches!(*role, "temp" | "low" | "high")
                        && has(c, prefix)
                        && optimistic(c, role)
                        && !values.contains_key(*role))
                    .then(|| number(c, "initial", if fahrenheit(c) { 69.8 } else { 21.0 }).clamp(lo, hi))
                })
                .map(|n| json!(n))
                .unwrap_or(Value::Null)
        };
    }
    for (role, prefix, attr) in [
        ("mode", "mode", "hvac_modes"),
        ("fan", "fan_mode", "fan_modes"),
        ("preset", "preset_mode", "preset_modes"),
        ("swing", "swing_mode", "swing_modes"),
        ("horizontal", "swing_horizontal_mode", "swing_horizontal_modes"),
    ] {
        attrs[attr] = json!(if has(c, prefix) { choices(c, role) } else { vec![] });
    }
    let mode = values.get("mode").filter(|s| *s != "None").cloned().unwrap_or_else(|| {
        if !values.contains_key("mode") && has(c, "mode") && optimistic(c, "mode") {
            let modes = choices(c, "mode");
            if modes.iter().any(|m| m == "off") { "off".into() } else { modes[0].clone() }
        } else {
            "unknown".into()
        }
    });
    let active = values.get("setpoints").map(String::as_str).unwrap_or(
        if mode == "heat_cool" || (!has(c, "temperature") && s(c, "temperature_state_topic").is_none()) {
            "range"
        } else {
            "single"
        },
    );
    if active == "range" {
        attrs["temperature"] = Value::Null;
    } else {
        attrs["target_temp_low"] = Value::Null;
        attrs["target_temp_high"] = Value::Null;
    }
    attrs["assumed_state"] = json!(FIELDS.iter().any(|(r, _, _, p, _)| !p.is_empty() && has(c, p) && optimistic(c, r)));
    (mode, attrs)
}
pub fn command(c: &Value, values: &BTreeMap<String, String>, service: &str, data: &Value) -> Result<CommandPlan> {
    let allowed: &[&str] = match service {
        "set_temperature" => &["temperature", "target_temp_low", "target_temp_high", "hvac_mode"],
        "set_hvac_mode" => &["hvac_mode"],
        "set_fan_mode" => &["fan_mode"],
        "set_preset_mode" => &["preset_mode"],
        "set_swing_mode" => &["swing_mode"],
        "set_swing_horizontal_mode" => &["swing_horizontal_mode"],
        "set_humidity" => &["humidity"],
        "turn_on" | "turn_off" | "toggle" => &[],
        _ => bail!("unsupported MQTT climate service"),
    };
    if data.as_object().is_none_or(|m| {
        m.keys().any(|k| !allowed.contains(&k.as_str()) && !matches!(k.as_str(), "entity_id" | "device_id" | "area_id"))
    }) {
        bail!("unsupported climate command field; nothing was sent");
    }
    let mut plan = CommandPlan { messages: vec![], updates: BTreeMap::new() };
    let service = if service == "toggle" {
        match render(c, values).0.as_str() {
            "unknown" | "unavailable" => bail!("climate state is unknown; choose on or off"),
            "off" => "turn_on",
            _ => "turn_off",
        }
    } else {
        service
    };
    let mut requested: Vec<(&str, String)> = vec![];
    if matches!(service, "turn_on" | "turn_off") {
        let on = service == "turn_on";
        if features(c) & (if on { 256 } else { 128 }) == 0 {
            bail!("climate does not support this power command");
        }
        if has(c, "power") {
            plan.messages.push((
                s(c, "power_command_topic").unwrap().into(),
                control_command(
                    s(c, "power_command_template"),
                    &p(c, if on { "payload_on" } else { "payload_off" }, if on { "ON" } else { "OFF" }),
                )?,
            ));
            return Ok(plan); // A power payload does not prove the HVAC mode changed.
        }
        let modes = choices(c, "mode");
        let mode = if !on {
            "off".into()
        } else {
            values
                .get("last_mode")
                .filter(|m| modes.contains(m))
                .cloned()
                .or_else(|| {
                    ["heat_cool", "heat", "cool", "auto", "dry", "fan_only"]
                        .into_iter()
                        .find(|m| modes.iter().any(|v| v == m))
                        .map(String::from)
                })
                .ok_or("climate has no active mode")?
        };
        requested.push(("mode", mode));
    } else if service == "set_temperature" {
        let single = data.get("temperature").is_some();
        let range = data.get("target_temp_low").is_some() || data.get("target_temp_high").is_some();
        if single == range {
            bail!("set a temperature or a temperature range");
        }
        let (lo, hi) = bounds(c);
        for (role, key) in [("temp", "temperature"), ("low", "target_temp_low"), ("high", "target_temp_high")] {
            if let Some(v) = data.get(key) {
                let n = v
                    .as_f64()
                    .filter(|n| n.is_finite() && *n >= lo && *n <= hi)
                    .ok_or("temperature must fit the advertised range")?;
                requested.push((role, tpl::text(&json!(n))));
            }
        }
        if range {
            let get = |key, role| data[key].as_f64().or_else(|| values.get(role).and_then(|v| v.parse::<f64>().ok()));
            if get("target_temp_low", "low").zip(get("target_temp_high", "high")).is_some_and(|(lo, hi)| lo > hi) {
                bail!("target low temperature must not exceed target high temperature");
            }
        }
        if let Some(v) = data.get("hvac_mode") {
            requested.insert(0, ("mode", v.as_str().ok_or("hvac_mode must be text")?.into()));
        }
    } else {
        let (role, key) = match service {
            "set_hvac_mode" => ("mode", "hvac_mode"),
            "set_fan_mode" => ("fan", "fan_mode"),
            "set_preset_mode" => ("preset", "preset_mode"),
            "set_swing_mode" => ("swing", "swing_mode"),
            "set_swing_horizontal_mode" => ("horizontal", "swing_horizontal_mode"),
            _ => ("humidity", "humidity"),
        };
        let value = if role == "humidity" {
            let n = data[key]
                .as_f64()
                .filter(|n| {
                    n.is_finite() && *n >= number(c, "min_humidity", 30.0) && *n <= number(c, "max_humidity", 99.0)
                })
                .ok_or("humidity must fit the advertised range")?;
            tpl::text(&json!(n))
        } else {
            data[key].as_str().ok_or("climate mode must be text")?.into()
        };
        requested.push((role, value));
    }
    for (role, value) in requested {
        let (_, _, _, prefix, _) = FIELDS.iter().find(|f| f.0 == role).unwrap();
        if !has(c, prefix) {
            bail!("climate does not support this command; nothing was sent");
        }
        if matches!(role, "mode" | "fan" | "preset" | "swing" | "horizontal") && !choices(c, role).contains(&value) {
            bail!("mode must be one of the advertised choices");
        }
        let payload = control_command(s(c, &format!("{prefix}_command_template")), &value)?;
        plan.messages.push((s(c, &format!("{prefix}_command_topic")).unwrap().into(), payload));
        if optimistic(c, role) {
            if role == "mode" {
                if let Some(mode) = setpoint_mode(c, &value) {
                    plan.updates.insert("setpoints".into(), mode.into());
                }
                if value != "off" {
                    plan.updates.insert("last_mode".into(), value.clone());
                }
            }
            if role == "temp" {
                plan.updates.insert("setpoints".into(), "single".into());
            }
            if matches!(role, "low" | "high") {
                plan.updates.insert("setpoints".into(), "range".into());
            }
            plan.updates.insert(role.into(), value);
        }
    }
    Ok(plan)
}
