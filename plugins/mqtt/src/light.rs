//! MQTT basic/JSON lights. Validate commands before any publication and keep partial
//! reports independent, so a brightness-only update cannot erase a known color.
use super::{CommandPlan as Plan, control_command, p, s, tpl, triggers};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

pub(super) mod cache;
mod template;

pub const COLORS: &[(&str, &[&str], &[&str])] = &[
    ("rgb", &["r", "g", "b"], &["red", "green", "blue"]),
    ("rgbw", &["r", "g", "b", "w"], &["red", "green", "blue", "white"]),
    ("rgbww", &["r", "g", "b", "c", "w"], &["red", "green", "blue", "cold_white", "warm_white"]),
    ("hs", &["h", "s"], &["hue", "sat"]),
    ("xy", &["x", "y"], &["x", "y"]),
];
pub fn json_schema(c: &Value) -> bool {
    s(c, "schema") == Some("json")
}
fn scale(c: &Value, key: &str) -> f64 {
    c[key].as_f64().unwrap_or(255.0)
}
fn number(v: &Value, lo: f64, hi: f64) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && *n >= lo && *n <= hi)
}
fn bounds(c: &Value) -> (f64, f64) {
    let min = c["min_kelvin"].as_f64().unwrap_or_else(|| 1_000_000.0 / c["max_mireds"].as_f64().unwrap_or(500.0));
    let max =
        c["max_kelvin"].as_f64().unwrap_or_else(|| (1_000_000.0 / c["min_mireds"].as_f64().unwrap_or(153.0)).floor());
    (min, max)
}
pub fn modes(c: &Value) -> Vec<&'static str> {
    if template::schema(c) {
        return modes(&template::config(c));
    }
    let mut modes = Vec::new();
    for name in ["color_temp", "rgb", "rgbw", "rgbww", "hs", "xy", "white"] {
        let supported = if json_schema(c) {
            c["supported_color_modes"].as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some(name)))
                || c[name] == true
        } else {
            s(c, &format!("{name}_command_topic")).is_some()
        };
        if supported {
            modes.push(name);
        }
    }
    if modes.is_empty() {
        modes.push(
            if c["brightness"] == true
                || s(c, "brightness_command_topic").is_some()
                || c["supported_color_modes"].as_array().is_some_and(|a| a.iter().any(|v| v == "brightness"))
            {
                "brightness"
            } else {
                "onoff"
            },
        );
    }
    modes
}
pub fn features(c: &Value) -> u32 {
    if template::schema(c) {
        return features(&template::config(c));
    }
    let effects = if json_schema(c) { c["effect"] == true } else { s(c, "effect_command_topic").is_some() };
    (if effects { 4 } else { 0 }) | if json_schema(c) { 8 | if c["transition"] != false { 32 } else { 0 } } else { 0 }
}
pub fn valid(c: &Value) -> bool {
    if template::schema(c) {
        return template::valid(c);
    }
    if !matches!(s(c, "schema"), None | Some("basic" | "default" | "json")) {
        return false;
    }
    let command =
        |v: &Value| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 65535 && !s.contains(['+', '#', '\0']));
    if !c.get("command_topic").is_some_and(command) {
        return false;
    }
    if c.as_object().is_none_or(|m| {
        m.iter().any(|(k, v)| {
            (k.ends_with("command_topic") && !command(v))
                || (k.ends_with("state_topic") && v.as_str().is_none_or(|s| !triggers::valid_filter(s)))
        })
    }) {
        return false;
    }
    if ["brightness_scale", "white_scale"]
        .iter()
        .any(|key| c.get(*key).is_some_and(|v| v.as_u64().is_none_or(|n| n == 0 || n > 65535)))
    {
        return false;
    }
    if [
        "optimistic",
        "brightness",
        "color_temp",
        "color_temp_kelvin",
        "effect",
        "transition",
        "retain",
        "rgb",
        "rgbw",
        "rgbww",
        "hs",
        "xy",
        "white",
        "color_mode",
    ]
    .iter()
    .any(|key| c.get(*key).is_some_and(|v| !v.is_boolean()))
    {
        return false;
    }
    if let Some(list) = c.get("supported_color_modes") {
        let Some(list) = list.as_array() else { return false };
        if list.is_empty()
            || list.len() > 9
            || list.iter().any(|m| {
                m.as_str().is_none_or(|m| {
                    !matches!(
                        m,
                        "onoff" | "brightness" | "color_temp" | "rgb" | "rgbw" | "rgbww" | "hs" | "xy" | "white"
                    )
                })
            })
        {
            return false;
        }
        // Basic lights derive modes from their command topics. Z-Wave JS UI also
        // advertises brightness/onoff here; only JSON lights use this as their mode contract.
        if json_schema(c) && list.len() > 1 && list.iter().any(|m| m == "onoff" || m == "brightness") {
            return false;
        }
    }
    if let Some(effects) = c.get("effect_list") {
        let Some(list) = effects.as_array() else { return false };
        if list.len() > 256
            || list
                .iter()
                .any(|v| v.as_str().is_none_or(|s| s.is_empty() || s.len() > 128 || s.chars().any(char::is_control)))
        {
            return false;
        }
    }
    if ["min_kelvin", "max_kelvin", "min_mireds", "max_mireds"]
        .iter()
        .any(|key| c.get(*key).is_some_and(|v| number(v, 1.0, 1_000_000.0).is_none()))
    {
        return false;
    }
    let (min, max) = bounds(c);
    if min > max {
        return false;
    }
    if ["flash_time_short", "flash_time_long"]
        .iter()
        .any(|key| c.get(*key).is_some_and(|v| number(v, 0.0, 3600.0).is_none()))
    {
        return false;
    }
    matches!(s(c, "on_command_type"), None | Some("first" | "last" | "brightness"))
}
fn channels(mode: &str, v: &Value) -> Option<Vec<f64>> {
    let expected = COLORS.iter().find(|(name, _, _)| *name == mode)?.1.len();
    let values = v.as_array().filter(|v| v.len() == expected)?;
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let max = match mode {
                "hs" => {
                    if i == 0 {
                        360.0
                    } else {
                        100.0
                    }
                }
                "xy" => 1.0,
                _ => 255.0,
            };
            number(v, 0.0, max).filter(|n| !mode.starts_with("rgb") || n.fract() == 0.0)
        })
        .collect()
}
fn color_string(mode: &str, values: &[f64]) -> String {
    if mode.starts_with("rgb") {
        json!(values.iter().map(|n| *n as u16).collect::<Vec<_>>()).to_string()
    } else {
        json!(values).to_string()
    }
}
fn mode_for_role(role: &str) -> Option<&str> {
    match role {
        "ct" => Some("color_temp"),
        "rgb" | "rgbw" | "rgbww" | "hs" | "xy" => Some(role),
        _ => None,
    }
}
fn parse_number(text: &str) -> Option<Value> {
    text.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .map(|n| if n.fract() == 0.0 && n.abs() < 1e15 { json!(n as i64) } else { json!(n) })
}

pub fn receive(c: &Value, values: &mut super::Readings, role: &str, payload: &str) -> bool {
    if template::schema(c) {
        return role == "state" && template::receive(c, values, payload);
    }
    if payload.len() > 65536 || payload.is_empty() {
        return false;
    }
    let mut changes: BTreeMap<String, String> = BTreeMap::new();
    if json_schema(c) && role == "state" {
        let Ok(v) = runewatt_plugin_sdk::serde_json::from_str::<Value>(payload) else { return false };
        if !v.is_object() {
            return false;
        }
        if let Some(state) = v.get("state") {
            let state = match state.as_str() {
                Some("ON") => "ON",
                Some("OFF") => "OFF",
                _ if state.is_null() => "None",
                _ => return false,
            };
            changes.insert("state".into(), state.into());
        }
        for (key, role) in [("brightness", "bri"), ("color_temp", "ct"), ("effect", "effect")] {
            if let Some(v) = v.get(key) {
                let text = tpl::text(v);
                if !basic_value(c, &mut changes, role, &text) {
                    return false;
                }
            }
        }
        let inferred = if v.get("color").is_some() {
            ["rgbww", "rgbw", "rgb", "hs", "xy"].into_iter().find(|mode| {
                COLORS.iter().find(|(n, _, _)| n == mode).unwrap().1.iter().all(|key| v["color"].get(*key).is_some())
            })
        } else {
            None
        };
        let mode = if v.get("color_mode").is_some() { v["color_mode"].as_str() } else { inferred };
        if v.get("color_mode").is_some() && mode.is_none() {
            return false;
        }
        if let Some(mode) = mode {
            if !modes(c).contains(&mode) {
                return false;
            }
            if let Some((_, keys, _)) = COLORS.iter().find(|(name, _, _)| *name == mode)
                && v.get("color").is_some()
            {
                let data = json!(keys.iter().map(|key| v["color"][*key].clone()).collect::<Vec<_>>());
                let Some(data) = channels(mode, &data) else { return false };
                changes.insert(mode.into(), color_string(mode, &data));
            }
            changes.insert("color_mode".into(), mode.into());
        } else if v.get("color").is_some() {
            return false;
        }
    } else if !basic_value(c, &mut changes, role, payload) {
        return false;
    }
    if changes.is_empty() {
        return false;
    }
    values.extend(changes);
    true
}
fn basic_value(c: &Value, changes: &mut BTreeMap<String, String>, role: &str, text: &str) -> bool {
    let modes = modes(c);
    let value = match role {
        "state" => {
            if json_schema(c) {
                return false;
            }
            let on = p(c, "state_on", &p(c, "payload_on", "ON"));
            let off = p(c, "state_off", &p(c, "payload_off", "OFF"));
            if text == on {
                "ON".into()
            } else if text == off {
                "OFF".into()
            } else if text == "None" {
                "None".into()
            } else {
                return false;
            }
        }
        "bri" => {
            let Some(v) = parse_number(text).and_then(|v| number(&v, 0.0, scale(c, "brightness_scale"))) else {
                return false;
            };
            (v / scale(c, "brightness_scale") * 255.0).round().to_string()
        }
        "ct" => {
            if !modes.contains(&"color_temp") {
                return false;
            }
            let Some(v) = parse_number(text).and_then(|v| number(&v, 1.0, 1_000_000.0)) else { return false };
            let (min, max) = bounds(c);
            let kelvin = if c["color_temp_kelvin"] == true {
                v
            } else {
                let min_mired = if c.get("max_kelvin").is_some() {
                    1_000_000.0 / max
                } else {
                    c["min_mireds"].as_f64().unwrap_or(153.0)
                };
                let max_mired = if c.get("min_kelvin").is_some() {
                    1_000_000.0 / min
                } else {
                    c["max_mireds"].as_f64().unwrap_or(500.0)
                };
                if v < min_mired || v > max_mired {
                    return false;
                }
                // The mired endpoint can round one kelvin beyond the advertised
                // integer range (245 mireds, for example). Validate native units first.
                (1_000_000.0 / v).clamp(min, max)
            };
            if kelvin < min.floor() || kelvin > max.ceil() {
                return false;
            }
            kelvin.round().to_string()
        }
        "color_mode" => {
            if !modes.contains(&text) {
                return false;
            }
            text.into()
        }
        "effect" => {
            if !c["effect_list"].as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some(text))) {
                return false;
            }
            text.into()
        }
        mode if COLORS.iter().any(|(name, _, _)| *name == mode) => {
            if !modes.contains(&mode) {
                return false;
            }
            let Some(data) = text.split(',').map(|n| parse_number(n.trim())).collect::<Option<Vec<_>>>() else {
                return false;
            };
            let Some(mut data) = channels(mode, &json!(data)) else { return false };
            if mode.starts_with("rgb") && s(c, "brightness_state_topic").is_none() {
                // RGB channels carry intensity when there is no separate brightness report.
                let brightness = data.iter().copied().fold(0.0, f64::max);
                if brightness == 0.0 {
                    return false;
                }
                changes.insert("bri".into(), brightness.to_string());
                data.iter_mut().for_each(|n| *n = (*n / brightness * 255.0).round());
            }
            color_string(mode, &data)
        }
        _ => return false,
    };
    changes.insert(role.into(), value);
    if s(c, "color_mode_state_topic").is_none()
        && let Some(mode) = mode_for_role(role)
    {
        changes.insert("color_mode".into(), mode.into());
    }
    true
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    if template::schema(c) {
        return render(&template::config(c), values);
    }
    let modes = modes(c);
    let state = match values.get("state").map(String::as_str) {
        Some("ON") => "on",
        Some("OFF") => "off",
        None if s(c, "state_topic").is_none() => "off",
        _ => "unknown",
    };
    let mut attrs = json!({"supported_color_modes":modes});
    if modes.contains(&"color_temp") {
        let (min, max) = bounds(c);
        attrs["min_color_temp_kelvin"] = json!(min.round());
        attrs["max_color_temp_kelvin"] = json!(max.round());
    }
    if features(c) & 4 != 0 {
        attrs["effect_list"] = c.get("effect_list").cloned().unwrap_or(json!([]));
    }
    if c["optimistic"] == true || s(c, "state_topic").is_none() {
        attrs["assumed_state"] = json!(true);
    }
    if state == "on" {
        let mode = values.get("color_mode").map(String::as_str).or_else(|| (modes.len() == 1).then_some(modes[0]));
        if let Some(mode) = mode {
            attrs["color_mode"] = json!(mode);
        }
        for (role, key) in [("bri", "brightness"), ("ct", "color_temp_kelvin")] {
            if let Some(v) = values.get(role).and_then(|s| parse_number(s)) {
                attrs[key] = v;
            }
        }
        for (mode, _, _) in COLORS {
            if let Some(v) = values.get(*mode).and_then(|v| runewatt_plugin_sdk::serde_json::from_str::<Value>(v).ok())
            {
                attrs[format!("{mode}_color")] = v;
            }
        }
        if let Some(effect) = values.get("effect") {
            attrs["effect"] = json!(effect);
        }
    }
    (state.into(), attrs)
}

pub fn command(c: &Value, values: &BTreeMap<String, String>, service: &str, data: &Value) -> Result<Plan> {
    if template::schema(c) {
        return template::command(c, values, service, data);
    }
    if !matches!(service, "turn_on" | "turn_off") {
        return Err(Error::invalid("Unsupported light action"));
    }
    let data = data.as_object().ok_or_else(|| Error::invalid("Light data must be an object"))?;
    if data.keys().any(|k| {
        !matches!(
            k.as_str(),
            "entity_id"
                | "area_id"
                | "device_id"
                | "floor_id"
                | "label_id"
                | "brightness"
                | "brightness_pct"
                | "color_temp_kelvin"
                | "rgb_color"
                | "rgbw_color"
                | "rgbww_color"
                | "hs_color"
                | "xy_color"
                | "white"
                | "effect"
                | "transition"
                | "flash"
        )
    }) {
        return Err(Error::invalid("Unsupported MQTT light field"));
    }
    let modes = modes(c);
    let mut changes: BTreeMap<String, String> = BTreeMap::new();
    let mut body = json!({});
    let mut messages = Vec::new();
    let get_num = |name: &str, lo, hi| {
        data.get(name).map(|v| number(v, lo, hi).ok_or_else(|| Error::invalid(format!("Invalid {name}")))).transpose()
    };
    if data.contains_key("brightness") && data.contains_key("brightness_pct") {
        return Err(Error::invalid("Choose brightness or brightness_pct"));
    }
    if data.contains_key("white") && (data.contains_key("brightness") || data.contains_key("brightness_pct")) {
        return Err(Error::invalid("White already specifies brightness"));
    }
    let mut brightness = get_num("brightness", 0.0, 255.0)?
        .or(get_num("brightness_pct", 0.0, 100.0)?.map(|n| (n * 255.0 / 100.0).round()));
    let on = service == "turn_on" && brightness != Some(0.0);
    if !on
        && data.keys().any(|k| k.ends_with("_color") || matches!(k.as_str(), "color_temp_kelvin" | "white" | "effect"))
    {
        return Err(Error::invalid("Color and effect changes require turn_on"));
    }
    if on && s(c, "on_command_type") == Some("brightness") && brightness.is_none() && !data.contains_key("white") {
        brightness = Some(values.get("bri").and_then(|v| v.parse().ok()).filter(|n| *n > 0.0).unwrap_or(255.0));
    }
    let selected: Vec<_> = COLORS.iter().filter(|(mode, _, _)| data.contains_key(&format!("{mode}_color"))).collect();
    if selected.len() + usize::from(data.contains_key("color_temp_kelvin")) + usize::from(data.contains_key("white"))
        > 1
    {
        return Err(Error::invalid("Choose one light color mode"));
    }
    let mut chosen = selected.first().map(|entry| entry.0);
    let mut color = if let Some(mode) = chosen {
        if !modes.contains(&mode) {
            return Err(Error::invalid("This light does not support that color mode"));
        }
        Some(channels(mode, &data[&format!("{mode}_color")]).ok_or_else(|| Error::invalid("Invalid color channels"))?)
    } else {
        None
    };
    // Brightness-only commands for RGB lights without a separate brightness command
    // must scale and resend the previous color, not merely send ON.
    if on
        && brightness.is_some()
        && chosen.is_none()
        && !data.contains_key("color_temp_kelvin")
        && !data.contains_key("white")
        && (if json_schema(c) { c["brightness"] != true } else { s(c, "brightness_command_topic").is_none() })
    {
        chosen = values
            .get("color_mode")
            .map(String::as_str)
            .filter(|m| m.starts_with("rgb") && modes.contains(m))
            .or_else(|| modes.iter().copied().find(|m| m.starts_with("rgb")));
        if let Some(mode) = chosen {
            color = Some(
                values
                    .get(mode)
                    .and_then(|v| runewatt_plugin_sdk::serde_json::from_str::<Value>(v).ok())
                    .and_then(|v| channels(mode, &v))
                    .unwrap_or(vec![255.0; COLORS.iter().find(|(n, _, _)| *n == mode).unwrap().1.len()]),
            );
        }
    }
    let mut encoded_brightness = false;
    if let (Some(mode), Some(color)) = (chosen, color) {
        let (_, keys, variables) = COLORS.iter().find(|(name, _, _)| *name == mode).unwrap();
        changes.insert(mode.into(), color_string(mode, &color));
        changes.insert("color_mode".into(), mode.into());
        let separate =
            if json_schema(c) { c["brightness"] == true } else { s(c, "brightness_command_topic").is_some() };
        let level = if mode.starts_with("rgb") && !separate {
            encoded_brightness = true;
            brightness
                .unwrap_or_else(|| values.get("bri").and_then(|v| v.parse().ok()).filter(|n| *n > 0.0).unwrap_or(255.0))
        } else {
            255.0
        };
        let wire: Vec<_> =
            color.iter().map(|n| if mode.starts_with("rgb") { (n * level / 255.0).round() } else { *n }).collect();
        if json_schema(c) {
            body["color"] = json!(
                keys.iter()
                    .zip(&wire)
                    .map(|(k, v)| (k.to_string(), if mode.starts_with("rgb") { json!(*v as u16) } else { json!(v) }))
                    .collect::<BTreeMap<_, _>>()
            );
        } else {
            let vars =
                json!(variables.iter().zip(&wire).map(|(k, v)| (k.to_string(), json!(v))).collect::<BTreeMap<_, _>>());
            let raw = wire.iter().map(|n| tpl::text(&json!(n))).collect::<Vec<_>>().join(",");
            let payload = match s(c, &format!("{mode}_command_template")) {
                Some(t) => tpl::render_variables(t, &raw, &vars)
                    .ok_or_else(|| Error::invalid("Unsupported color command template; nothing was sent"))?,
                None => raw,
            };
            messages
                .push((s(c, &format!("{mode}_command_topic")).ok_or("Missing color command topic")?.into(), payload));
        }
    }
    let white_from_brightness = on
        && modes == ["white"]
        && (if json_schema(c) { c["brightness"] != true } else { s(c, "brightness_command_topic").is_none() });
    if on
        && !white_from_brightness
        && let Some(b) = brightness
    {
        if modes == ["onoff"] {
            return Err(Error::invalid("This light does not support brightness"));
        }
        changes.insert("bri".into(), b.round().to_string());
        if !encoded_brightness {
            let wire = (b / 255.0 * scale(c, "brightness_scale")).round().max(1.0);
            if json_schema(c) {
                body["brightness"] = json!(wire as u32);
            } else {
                messages.push((
                    s(c, "brightness_command_topic").ok_or("This light has no brightness command")?.into(),
                    control_command(s(c, "brightness_command_template"), &tpl::text(&json!(wire)))?,
                ));
            }
        }
    }
    if let Some(k) = get_num("color_temp_kelvin", 1.0, 1_000_000.0)? {
        let (min, max) = bounds(c);
        if !modes.contains(&"color_temp") || k < min || k > max {
            return Err(Error::invalid("Color temperature is outside the supported range"));
        }
        changes.insert("ct".into(), k.round().to_string());
        changes.insert("color_mode".into(), "color_temp".into());
        let wire = if c["color_temp_kelvin"] == true { k } else { (1_000_000.0 / k).round() };
        if json_schema(c) {
            body["color_temp"] = json!(wire.round() as u32);
        } else {
            messages.push((
                s(c, "color_temp_command_topic").ok_or("Missing color temperature command")?.into(),
                control_command(s(c, "color_temp_command_template"), &tpl::text(&json!(wire)))?,
            ));
        }
    }
    if let Some(w) = get_num("white", 1.0, 255.0)?.or(if white_from_brightness { brightness } else { None }) {
        if !modes.contains(&"white") {
            return Err(Error::invalid("This light does not support white mode"));
        }
        changes.insert("bri".into(), w.round().to_string());
        changes.insert("color_mode".into(), "white".into());
        let wire = (w / 255.0 * scale(c, "white_scale")).round().max(1.0);
        if json_schema(c) {
            body["white"] = json!(wire as u32);
        } else {
            messages
                .push((s(c, "white_command_topic").ok_or("Missing white command")?.into(), tpl::text(&json!(wire))));
        }
    }
    if let Some(effect) = data.get("effect") {
        if features(c) & 4 == 0 || !c["effect_list"].as_array().is_some_and(|a| a.contains(effect)) {
            return Err(Error::invalid("Choose an advertised light effect"));
        }
        changes.insert("effect".into(), effect.as_str().ok_or("Effect must be text")?.into());
        if json_schema(c) {
            body["effect"] = effect.clone();
        } else {
            messages.push((
                s(c, "effect_command_topic").ok_or("Missing effect command")?.into(),
                control_command(s(c, "effect_command_template"), effect.as_str().unwrap())?,
            ));
        }
    }
    if let Some(t) = get_num("transition", 0.0, 3600.0)? {
        if features(c) & 32 == 0 {
            return Err(Error::invalid("This light does not support transitions"));
        }
        body["transition"] = json!(t);
    }
    if let Some(flash) = data.get("flash") {
        if features(c) & 8 == 0 {
            return Err(Error::invalid("This light does not support flashing"));
        }
        body["flash"] = match flash.as_str() {
            Some("short") => c.get("flash_time_short").cloned().unwrap_or(json!(2)),
            Some("long") => c.get("flash_time_long").cloned().unwrap_or(json!(10)),
            _ => return Err(Error::invalid("Flash must be short or long")),
        };
    }
    changes.insert("state".into(), if on { "ON" } else { "OFF" }.into());
    let topic = s(c, "command_topic").ok_or("Missing command topic")?.to_string();
    if json_schema(c) {
        body["state"] = json!(if on { "ON" } else { "OFF" });
        messages.push((topic, body.to_string()));
    } else {
        let raw = if on { p(c, "payload_on", "ON") } else { p(c, "payload_off", "OFF") };
        let command = (topic, control_command(s(c, "command_template"), &raw)?);
        if !on || s(c, "on_command_type") != Some("brightness") {
            if on && s(c, "on_command_type") == Some("first") {
                messages.insert(0, command);
            } else {
                messages.push(command);
            }
        }
    }
    if messages.is_empty() {
        return Err(Error::invalid("No command can turn this light on"));
    }
    changes.retain(|role, _| optimistic(c, role));
    Ok(Plan { messages, updates: changes })
}

/// The same per-field optimism governs command estimates and restart recovery.
pub fn optimistic(c: &Value, role: &str) -> bool {
    if template::schema(c) {
        return optimistic(&template::config(c), role);
    }
    if c["optimistic"] == true {
        return true;
    }
    if json_schema(c) {
        return s(c, "state_topic").is_none();
    }
    if role == "bri"
        && s(c, "brightness_command_topic").is_none()
        && ["rgb", "rgbw", "rgbww"].iter().any(|m| s(c, &format!("{m}_state_topic")).is_some())
    {
        return false;
    }
    let topic = match role {
        "bri" => "brightness_state_topic".into(),
        "ct" => "color_temp_state_topic".into(),
        "state" => "state_topic".into(),
        role => format!("{role}_state_topic"),
    };
    s(c, &topic).is_none()
}
