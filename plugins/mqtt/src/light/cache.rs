//! Only estimated light fields survive restart; reported fields need new evidence.
use super::*;
use crate::Readings;
use runewatt_plugin_sdk::serde_json;

const ROLES: &[&str] = &["state", "bri", "ct", "rgb", "rgbw", "rgbww", "hs", "xy", "effect", "color_mode"];
fn supported(c: &Value, role: &str) -> bool {
    let modes = modes(c);
    match role {
        "state" => true,
        "bri" => modes != ["onoff"],
        "ct" => modes.contains(&"color_temp"),
        "effect" => features(c) & 4 != 0,
        "color_mode" => modes.iter().any(|m| !matches!(*m, "onoff" | "brightness")),
        role => COLORS.iter().any(|(mode, _, _)| *mode == role) && modes.contains(&role),
    }
}
fn keep(c: &Value, role: &str) -> bool {
    supported(c, role) && optimistic(c, role)
}
pub fn enabled(c: &Value) -> bool {
    ROLES.iter().any(|role| keep(c, role))
}
pub fn fields(c: &Value, values: &Readings) -> BTreeMap<String, String> {
    values.iter().filter(|(role, _)| keep(c, role)).map(|(k, v)| (k.clone(), v.clone())).collect()
}
pub fn retain(c: &Value, values: &mut Readings) {
    let discarded: Vec<_> = values.keys().filter(|role| !keep(c, role)).cloned().collect();
    for role in discarded {
        values.remove(&role);
    }
}
/// Only fields that change the meaning/source of a reading invalidate recovery.
pub fn signature(c: &Value) -> Value {
    let mut contract = serde_json::Map::new();
    for (key, value) in c.as_object().into_iter().flatten() {
        if ((key.ends_with("_topic") || key.ends_with("_template"))
            && !key.starts_with("availability")
            && !key.starts_with("json_attributes"))
            || matches!(
                key.as_str(),
                "schema"
                    | "optimistic"
                    | "payload_on"
                    | "payload_off"
                    | "state_on"
                    | "state_off"
                    | "brightness_scale"
                    | "white_scale"
                    | "min_kelvin"
                    | "max_kelvin"
                    | "min_mireds"
                    | "max_mireds"
                    | "color_temp_kelvin"
                    | "supported_color_modes"
                    | "effect_list"
                    | "on_command_type"
                    | "brightness"
                    | "color_temp"
                    | "effect"
                    | "rgb"
                    | "rgbw"
                    | "rgbww"
                    | "hs"
                    | "xy"
                    | "white"
                    | "color_mode"
            )
        {
            contract.insert(key.clone(), value.clone());
        }
    }
    Value::Object(contract)
}
fn valid(c: &Value, role: &str, value: &str) -> bool {
    if !keep(c, role) {
        return false;
    }
    let normalized = if template::schema(c) { template::config(c) } else { c.clone() };
    let c = &normalized;
    match role {
        "state" => matches!(value, "ON" | "OFF" | "None"),
        "bri" => value.parse::<u16>().is_ok_and(|v| v <= 255),
        "ct" => {
            let (min, max) = bounds(c);
            value.parse::<u32>().is_ok_and(|v| (v as f64) >= min.floor() && (v as f64) <= max.ceil())
        }
        "color_mode" => modes(c).contains(&value),
        "effect" => c["effect_list"].as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some(value))),
        role => serde_json::from_str::<Value>(value).ok().and_then(|v| channels(role, &v)).is_some(),
    }
}
pub fn restore(c: &Value, saved: &Value, values: &mut Readings) -> Result<()> {
    let fields: BTreeMap<String, String> = serde_json::from_value(saved.clone())?;
    if fields.len() > ROLES.len() || fields.iter().any(|(role, value)| !valid(c, role, value)) {
        bail!("Stored light fields are invalid");
    }
    values.extend(fields);
    Ok(())
}
