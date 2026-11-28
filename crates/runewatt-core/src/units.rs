//! Temperatures in the home's units (Settings › Home › Units), as Home Assistant does.
//!
//! Devices report in whatever unit they use. Before a state is stored, temperature sensors,
//! thermostats, water heaters and weather are converted to the unit the owner chose, so the web
//! app, the API, automations and history all see one unit. Service calls that set a temperature
//! are converted back to the device's unit before they reach it ([`native_call`]).
//!
//! What's converted:
//! - `sensor` with `device_class: temperature` and a unit of °C, °F or K: the state and
//!   `unit_of_measurement`.
//! - `climate` and `water_heater` with a `temperature_unit` attribute: current and target
//!   temperatures, the min and max, and the step.
//! - `weather` with a `temperature_unit`: temperature, apparent temperature, dew point, and the
//!   same in `forecast` and `forecast_hourly`.
//!
//! An entity without a unit is taken to be in the home's units already.

use serde_json::{Map, Value};

pub const CELSIUS: &str = "°C";
pub const FAHRENHEIT: &str = "°F";
pub const KELVIN: &str = "K";

/// The temperature unit for a unit system (`"metric"` or `"us_customary"`).
pub fn temperature_unit(unit_system: &str) -> &'static str {
    if unit_system == "us_customary" { FAHRENHEIT } else { CELSIUS }
}

/// A temperature unit as written by devices: "°C", "C", "℃", "celsius", ... Returns the canonical
/// form, or None for something that isn't a temperature unit.
pub fn parse_unit(u: &str) -> Option<&'static str> {
    match u.trim().trim_start_matches('°').to_ascii_lowercase().as_str() {
        "c" | "celsius" | "℃" => Some(CELSIUS),
        "f" | "fahrenheit" | "℉" => Some(FAHRENHEIT),
        "k" | "kelvin" => Some(KELVIN),
        _ => None,
    }
}

/// `v` in `from` as `to` (both canonical).
pub fn convert(v: f64, from: &str, to: &str) -> f64 {
    let c = match from {
        FAHRENHEIT => (v - 32.0) * 5.0 / 9.0,
        KELVIN => v - 273.15,
        _ => v,
    };
    match to {
        FAHRENHEIT => c * 9.0 / 5.0 + 32.0,
        KELVIN => c + 273.15,
        _ => c,
    }
}

/// Decimal places written in a number's text ("21.5" → 1).
fn decimals_of(text: &str) -> u32 {
    text.split_once('.').map_or(0, |(_, f)| f.trim_end().len() as u32)
}

/// Round for display after converting: as precise as the device was, plus one place going from
/// °F to the larger °C degree, so 70 °F reads 21.1 °C and 21.5 °C reads 70.7 °F.
fn round_converted(v: f64, native_decimals: u32, from: &str, to: &str) -> f64 {
    let extra = u32::from(from == FAHRENHEIT && to != FAHRENHEIT);
    let d = (native_decimals + extra).min(3);
    let k = 10f64.powi(d as i32);
    let r = (v * k).round() / k;
    if r == 0.0 { 0.0 } else { r }
}

/// A JSON number converted, keeping integers integers where the result is whole.
fn convert_value(v: &Value, from: &str, to: &str) -> Option<Value> {
    let n = v.as_f64()?;
    let r = round_converted(convert(n, from, to), decimals_of(&v.to_string()), from, to);
    Some(number(r))
}

fn number(r: f64) -> Value {
    if r.fract() == 0.0 && r.abs() < 1e15 {
        Value::from(r as i64)
    } else {
        serde_json::Number::from_f64(r).map_or(Value::Null, Value::Number)
    }
}

fn convert_keys(attrs: &mut Map<String, Value>, keys: &[&str], from: &str, to: &str) {
    for k in keys {
        if let Some(v) = attrs.get(*k)
            && let Some(c) = convert_value(v, from, to)
        {
            attrs.insert((*k).to_owned(), c);
        }
    }
}

const CLIMATE_KEYS: &[&str] =
    &["current_temperature", "temperature", "target_temp_high", "target_temp_low", "min_temp", "max_temp"];
const WEATHER_KEYS: &[&str] = &["temperature", "apparent_temperature", "dew_point", "templow"];

/// The temperature unit an entity's state is written in, if it has one this module converts.
pub fn native_unit(domain: &str, attrs: &Map<String, Value>) -> Option<&'static str> {
    let unit = |k: &str| attrs.get(k).and_then(Value::as_str).and_then(parse_unit);
    match domain {
        "sensor" if attrs.get("device_class").and_then(Value::as_str) == Some("temperature") => {
            unit("unit_of_measurement")
        }
        "climate" | "water_heater" | "weather" => unit("temperature_unit").filter(|u| *u != KELVIN),
        _ => None,
    }
}

/// A state as written by a device, in the home's temperature unit `to`. Unchanged when it has no
/// temperature unit or is already in `to`.
pub fn to_home_units(
    domain: &str,
    state: String,
    mut attrs: Map<String, Value>,
    to: &str,
) -> (String, Map<String, Value>) {
    let Some(from) = native_unit(domain, &attrs) else { return (state, attrs) };
    if from == to {
        return (state, attrs);
    }
    match domain {
        "sensor" => {
            let state = match state.trim().parse::<f64>() {
                Ok(v) if v.is_finite() => {
                    let native = decimals_of(state.trim());
                    let r = round_converted(convert(v, from, to), native, from, to);
                    let d = (native + u32::from(from == FAHRENHEIT && to != FAHRENHEIT)).min(3) as usize;
                    format!("{r:.d$}")
                }
                // unavailable, unknown, ...
                _ => state,
            };
            attrs.insert("unit_of_measurement".into(), Value::from(to));
            (state, attrs)
        }
        "climate" | "water_heater" => {
            convert_keys(&mut attrs, CLIMATE_KEYS, from, to);
            if attrs.contains_key("target_temp_step") {
                let step = if to == FAHRENHEIT { 1.0 } else { 0.5 };
                attrs.insert("target_temp_step".into(), number(step));
            }
            attrs.insert("temperature_unit".into(), Value::from(to));
            (state, attrs)
        }
        "weather" => {
            convert_keys(&mut attrs, WEATHER_KEYS, from, to);
            for list in ["forecast", "forecast_hourly", "forecast_twice_daily"] {
                if let Some(Value::Array(items)) = attrs.get_mut(list) {
                    for item in items.iter_mut() {
                        if let Value::Object(m) = item {
                            convert_keys(m, WEATHER_KEYS, from, to);
                        }
                    }
                }
            }
            attrs.insert("temperature_unit".into(), Value::from(to));
            (state, attrs)
        }
        _ => (state, attrs),
    }
}

/// The temperature fields of a service call that sets one, in the home's units.
pub fn call_keys(domain: &str, service: &str) -> &'static [&'static str] {
    match (domain, service) {
        ("climate", "set_temperature") => &["temperature", "target_temp_high", "target_temp_low"],
        ("water_heater", "set_temperature") => &["temperature"],
        _ => &[],
    }
}

/// A service call's data with its temperatures converted from the home's unit `from` to a
/// device's unit `to`, snapped to the device's own `step` when it has one (else to 0.1).
pub fn native_call(
    domain: &str,
    service: &str,
    data: &mut Map<String, Value>,
    from: &str,
    to: &str,
    step: Option<f64>,
) {
    if from == to {
        return;
    }
    for k in call_keys(domain, service) {
        if let Some(n) = data.get(*k).and_then(Value::as_f64) {
            let v = convert(n, from, to);
            let step = step.filter(|s| *s > 0.0 && s.is_finite()).unwrap_or(0.1);
            let snapped = (v / step).round() * step;
            data.insert((*k).to_owned(), number((snapped * 1000.0).round() / 1000.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn sensors_read_in_the_home_unit() {
        let a = obj(json!({"device_class": "temperature", "unit_of_measurement": "°C"}));
        let (s, a2) = to_home_units("sensor", "21.5".into(), a.clone(), FAHRENHEIT);
        assert_eq!((s.as_str(), a2["unit_of_measurement"].as_str()), ("70.7", Some("°F")));
        let (s, _) = to_home_units("sensor", "22".into(), a.clone(), FAHRENHEIT);
        assert_eq!(s, "72", "71.6 at the device's own precision");
        let f = obj(json!({"device_class": "temperature", "unit_of_measurement": "°F"}));
        let (s, a3) = to_home_units("sensor", "70".into(), f.clone(), CELSIUS);
        assert_eq!((s.as_str(), a3["unit_of_measurement"].as_str()), ("21.1", Some("°C")));
        // Already right, not a number, not a temperature: left alone.
        assert_eq!(to_home_units("sensor", "21.5".into(), a.clone(), CELSIUS).0, "21.5");
        assert_eq!(to_home_units("sensor", "unavailable".into(), f, CELSIUS).0, "unavailable");
        let humidity = obj(json!({"device_class": "humidity", "unit_of_measurement": "%"}));
        assert_eq!(to_home_units("sensor", "40".into(), humidity, FAHRENHEIT).0, "40");
        let kelvin = obj(json!({"device_class": "temperature", "unit_of_measurement": "K"}));
        assert_eq!(to_home_units("sensor", "300".into(), kelvin, CELSIUS).0, "27");
    }

    #[test]
    fn thermostats_and_weather_too() {
        let a = obj(json!({"temperature_unit": "°F", "current_temperature": 68, "temperature": 70,
            "min_temp": 45, "max_temp": 90, "target_temp_step": 1, "hvac_modes": ["heat"]}));
        let (_, c) = to_home_units("climate", "heat".into(), a, CELSIUS);
        assert_eq!(c["current_temperature"], json!(20));
        assert_eq!(c["temperature"], json!(21.1));
        assert_eq!(c["min_temp"], json!(7.2));
        assert_eq!(c["target_temp_step"], json!(0.5));
        assert_eq!(c["temperature_unit"], "°C");
        let w = obj(json!({"temperature_unit": "°C", "temperature": 7.8, "humidity": 71,
            "forecast": [{"temperature": 10, "templow": 2, "precipitation": 1}]}));
        let (_, w) = to_home_units("weather", "rainy".into(), w, FAHRENHEIT);
        assert_eq!(w["temperature"], json!(46));
        assert_eq!(w["humidity"], json!(71));
        assert_eq!(w["forecast"][0], json!({"temperature": 50, "templow": 36, "precipitation": 1}));
    }

    #[test]
    fn setting_a_temperature_goes_back_in_the_device_unit() {
        let mut d = obj(json!({"temperature": 72}));
        native_call("climate", "set_temperature", &mut d, FAHRENHEIT, CELSIUS, Some(0.5));
        assert_eq!(d["temperature"], json!(22), "22.2 snapped to the device's half degrees");
        let mut d = obj(json!({"target_temp_low": 20, "target_temp_high": 24, "hvac_mode": "heat_cool"}));
        native_call("climate", "set_temperature", &mut d, CELSIUS, FAHRENHEIT, Some(1.0));
        assert_eq!(d, obj(json!({"target_temp_low": 68, "target_temp_high": 75, "hvac_mode": "heat_cool"})));
        let mut d = obj(json!({"brightness": 20}));
        native_call("light", "turn_on", &mut d, CELSIUS, FAHRENHEIT, None);
        assert_eq!(d["brightness"], json!(20));
    }

    #[test]
    fn units_are_read_loosely() {
        for u in ["°C", "C", "℃", "celsius"] {
            assert_eq!(parse_unit(u), Some(CELSIUS), "{u}");
        }
        assert_eq!(parse_unit("°F"), Some(FAHRENHEIT));
        assert_eq!(parse_unit("%"), None);
    }
}
