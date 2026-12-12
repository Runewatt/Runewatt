//! Template lights share the validated light command planner and acknowledgment path.
use super::*;

const REPORTS: &[(&str, &str)] = &[
    ("state_template", "state"),
    ("brightness_template", "bri"),
    ("color_temp_template", "ct"),
    ("effect_template", "effect"),
];
const RGB: &[&str] = &["red_template", "green_template", "blue_template"];

pub fn schema(c: &Value) -> bool {
    s(c, "schema") == Some("template")
}

/// Only template-schema fields determine capabilities; unrelated basic/JSON fields
/// must not accidentally advertise controls or redirect a command to another topic.
pub fn config(c: &Value) -> Value {
    let mut out = json!({"schema":"json", "brightness":s(c,"brightness_template").is_some(),
        "effect":c.get("effect_list").is_some(), "optimistic":c["optimistic"] == true
            || s(c,"state_topic").is_none() || s(c,"state_template").is_none()});
    for key in [
        "command_topic",
        "state_topic",
        "color_temp_kelvin",
        "effect_list",
        "min_kelvin",
        "max_kelvin",
        "min_mireds",
        "max_mireds",
        "retain",
    ] {
        if let Some(value) = c.get(key) {
            out[key] = value.clone();
        }
    }
    let mut modes = Vec::new();
    if s(c, "color_temp_template").is_some() {
        modes.push("color_temp");
    }
    if RGB.iter().all(|key| s(c, key).is_some()) {
        modes.push("rgb");
    }
    if modes.is_empty() {
        modes.push(if out["brightness"] == true { "brightness" } else { "onoff" });
    }
    out["supported_color_modes"] = json!(modes);
    out
}

pub fn valid(c: &Value) -> bool {
    let template = |key| s(c, key).is_some_and(|t| !t.is_empty() && t.len() <= 8192);
    if !["command_on_template", "command_off_template"].iter().all(|key| template(key))
        || REPORTS.iter().map(|(key, _)| key).chain(RGB).any(|key| c.get(*key).is_some() && !template(key))
        || c.get("optimistic").is_some_and(|v| !v.is_boolean())
    {
        return false;
    }
    super::valid(&config(c))
}

pub fn receive(c: &Value, values: &mut super::super::Readings, payload: &str) -> bool {
    if payload.is_empty() || payload.len() > 65536 {
        return false;
    }
    let mut cfg = config(c);
    // Reuse per-field report bounds, without the JSON-schema state parser.
    cfg["schema"] = json!("basic");
    cfg["payload_on"] = json!("on");
    cfg["payload_off"] = json!("off");
    if s(c, "color_temp_template").is_some() {
        cfg["color_temp_command_topic"] = json!("unused");
    }
    let mut changes = BTreeMap::new();
    let mut changed = false;
    for (key, role) in REPORTS {
        let Some(text) = s(c, key).and_then(|t| tpl::render(t, payload)).filter(|t| !t.is_empty()) else { continue };
        if *role == "ct" && text == "None" {
            values.remove("ct");
            values.remove("color_mode");
            changed = true;
        } else if !matches!(*role, "bri" | "ct") || text.parse::<u32>().is_ok_and(|n| n > 0) {
            // One malformed/missing field must not discard other valid report fields.
            basic_value(&cfg, &mut changes, role, &text);
        }
    }
    let colors: Option<Vec<_>> = RGB.iter().map(|key| s(c, key).and_then(|t| tpl::render(t, payload))).collect();
    if let Some(colors) = colors {
        if colors.iter().all(|v| v == "None") {
            values.remove("rgb");
            values.remove("color_mode");
            changed = true;
        } else if let Some(rgb) =
            colors.iter().map(|v| parse_number(v)).collect::<Option<Vec<_>>>().and_then(|v| channels("rgb", &json!(v)))
        {
            // Match hue/saturation semantics without mistaking channel intensity
            // for a brightness report, or scaling an already-dim color twice.
            let max = rgb.iter().copied().fold(0.0, f64::max);
            let rgb: Vec<_> = rgb.iter().map(|v| if max == 0.0 { 255.0 } else { (v / max * 255.0).round() }).collect();
            changes.insert("rgb".into(), color_string("rgb", &rgb));
            changes.insert("color_mode".into(), "rgb".into());
        }
    }
    changed |= !changes.is_empty();
    values.extend(changes);
    if changed && values.get("color_mode").is_none() {
        if values.contains_key("rgb") {
            values.insert("color_mode".into(), "rgb".into());
        } else if values.contains_key("ct") {
            values.insert("color_mode".into(), "color_temp".into());
        }
    }
    changed
}

fn hs(rgb: &[f64]) -> (f64, f64) {
    let max = rgb.iter().copied().fold(0.0, f64::max);
    let min = rgb.iter().copied().fold(255.0, f64::min);
    let delta = max - min;
    if delta == 0.0 {
        return (0.0, 0.0);
    }
    let hue = if max == rgb[0] {
        (rgb[1] - rgb[2]) / delta
    } else if max == rgb[1] {
        2.0 + (rgb[2] - rgb[0]) / delta
    } else {
        4.0 + (rgb[0] - rgb[1]) / delta
    };
    ((hue * 60.0).rem_euclid(360.0), delta / max * 100.0)
}

pub fn command(c: &Value, values: &BTreeMap<String, String>, service: &str, data: &Value) -> Result<Plan> {
    let mut data = data.clone();
    // Accept HA-style hue/saturation calls as well as the native RGB color picker.
    let hue_sat = data.get("hs_color").map(|v| channels("hs", v).ok_or("Invalid hue/saturation")).transpose()?;
    if let Some(color) = &hue_sat {
        if data.get("rgb_color").is_some() {
            return Err(Error::invalid("Choose one light color mode"));
        }
        let h = (color[0] / 60.0).rem_euclid(6.0);
        let chroma = color[1] / 100.0;
        let x = chroma * (1.0 - (h % 2.0 - 1.0).abs());
        let rgb = match h as u8 {
            0 => [chroma, x, 0.0],
            1 => [x, chroma, 0.0],
            2 => [0.0, chroma, x],
            3 => [0.0, x, chroma],
            4 => [x, 0.0, chroma],
            _ => [chroma, 0.0, x],
        };
        data.as_object_mut().ok_or("Light data must be an object")?.remove("hs_color");
        data["rgb_color"] = json!(rgb.map(|v| ((v + 1.0 - chroma) * 255.0).round() as u16));
    }
    let mut plan = super::command(&config(c), values, service, &data)?;
    let body: Value = runewatt_plugin_sdk::serde_json::from_str(&plan.messages[0].1)?;
    let on = body["state"] == "ON";
    if !on && data.get("flash").is_some() {
        return Err(Error::invalid("Flashing requires turn_on"));
    }
    let mut vars = json!({"state":on});
    for key in ["brightness", "color_temp", "effect", "transition"] {
        if let Some(value) = body.get(key) {
            vars[key] = value.clone();
        }
    }
    if on {
        if let Some(b) = data
            .get("brightness")
            .and_then(Value::as_f64)
            .or_else(|| data.get("brightness_pct").and_then(Value::as_f64).map(|n| n * 255.0 / 100.0))
        {
            vars["brightness"] = json!(b.round() as u16);
        }
        if let Some(flash) = data.get("flash") {
            vars["flash"] = flash.clone();
        }
    }
    if let Some(color) = body.get("color") {
        let rgb = [color["r"].as_f64().unwrap(), color["g"].as_f64().unwrap(), color["b"].as_f64().unwrap()];
        for (key, value) in ["red", "green", "blue"].iter().zip(rgb) {
            vars[*key] = json!(value as u16);
        }
        let (hue, sat) = hue_sat.as_ref().map(|v| (v[0], v[1])).unwrap_or_else(|| hs(&rgb));
        vars["hue"] = json!(hue);
        vars["sat"] = json!(sat);
    }
    let key = if on { "command_on_template" } else { "command_off_template" };
    let payload = s(c, key)
        .and_then(|t| tpl::render_variables(t, "", &vars))
        .filter(|v| !v.is_empty())
        .ok_or_else(|| Error::invalid("Light command template failed or produced no payload; nothing was sent"))?;
    plan.messages[0].1 = payload;
    Ok(plan)
}
