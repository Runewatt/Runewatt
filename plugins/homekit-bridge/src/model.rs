//! How Runewatt entities appear in Apple Home: one accessory per entity, a
//! fixed characteristic layout per kind, values computed from the entity
//! state, and writes turned into Runewatt service calls.
//!
//! iid layout for every accessory: 1 AccessoryInformation service
//! (2 Identify, 3 Manufacturer, 4 Model, 5 Name, 6 SerialNumber, 7 FirmwareRevision),
//! 8 the main service, 9.. its characteristics.

use runewatt_plugin_sdk::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Light { dimmable: bool },
    Switch,
    Outlet,
    Lock,
    Cover,
    Garage,
    Temperature,
    Humidity,
    Motion,
    Occupancy,
    Contact,
    Thermostat,
    Fan { speed: bool },
}

impl Kind {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "light" => Kind::Light { dimmable: true },
            "light_onoff" => Kind::Light { dimmable: false },
            "fan_onoff" => Kind::Fan { speed: false },
            "switch" => Kind::Switch,
            "outlet" => Kind::Outlet,
            "lock" => Kind::Lock,
            "cover" | "blind" | "shade" => Kind::Cover,
            "garage" | "garage_door" => Kind::Garage,
            "temperature" => Kind::Temperature,
            "humidity" => Kind::Humidity,
            "motion" => Kind::Motion,
            "occupancy" => Kind::Occupancy,
            "contact" | "door" | "window" => Kind::Contact,
            "thermostat" | "climate" => Kind::Thermostat,
            "fan" => Kind::Fan { speed: true },
            _ => return None,
        })
    }

    /// Inverse of `parse` (kinds are remembered so a briefly-missing entity keeps its accessory).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Light { dimmable: true } => "light",
            Kind::Light { dimmable: false } => "light_onoff",
            Kind::Switch => "switch",
            Kind::Outlet => "outlet",
            Kind::Lock => "lock",
            Kind::Cover => "cover",
            Kind::Garage => "garage",
            Kind::Temperature => "temperature",
            Kind::Humidity => "humidity",
            Kind::Motion => "motion",
            Kind::Occupancy => "occupancy",
            Kind::Contact => "contact",
            Kind::Thermostat => "thermostat",
            Kind::Fan { speed: true } => "fan",
            Kind::Fan { speed: false } => "fan_onoff",
        }
    }

    /// Best guess from the entity id and its current state.
    pub fn guess(entity_id: &str, attrs: &Value) -> Option<Self> {
        let domain = entity_id.split('.').next().unwrap_or("");
        let class = attrs["device_class"].as_str().unwrap_or("");
        let unit = attrs["unit_of_measurement"].as_str().unwrap_or("");
        let has = |w: &str| entity_id.contains(w) || class == w;
        Some(match domain {
            "light" => Kind::Light {
                dimmable: attrs["supported_color_modes"].as_array().is_none_or(|m| m.iter().any(|x| x != "onoff")),
            },
            "switch" | "input_boolean" if class == "outlet" => Kind::Outlet,
            "switch" | "input_boolean" => Kind::Switch,
            "lock" => Kind::Lock,
            "cover" if class == "garage" || entity_id.contains("garage") => Kind::Garage,
            "cover" => Kind::Cover,
            "climate" => Kind::Thermostat,
            "fan" => Kind::Fan { speed: attrs.get("percentage").is_some() },
            "sensor" if class == "temperature" || unit == "°C" || unit == "°F" => Kind::Temperature,
            "sensor" if class == "humidity" || (unit == "%" && entity_id.contains("humidity")) => Kind::Humidity,
            "binary_sensor" if has("motion") => Kind::Motion,
            "binary_sensor" if has("occupancy") || has("presence") => Kind::Occupancy,
            "binary_sensor"
                if has("door") || has("window") || has("opening") || has("contact") || has("garage_door") =>
            {
                Kind::Contact
            }
            _ => return None,
        })
    }

    pub fn service(self) -> &'static str {
        match self {
            Kind::Light { .. } => "43",
            Kind::Switch => "49",
            Kind::Outlet => "47",
            Kind::Lock => "45",
            Kind::Cover => "8C",
            Kind::Garage => "41",
            Kind::Temperature => "8A",
            Kind::Humidity => "82",
            Kind::Motion => "85",
            Kind::Occupancy => "86",
            Kind::Contact => "80",
            Kind::Thermostat => "4A",
            Kind::Fan { .. } => "B7",
        }
    }

    /// (iid, type, perms, format, extra metadata)
    pub fn chars(self) -> Vec<(u64, &'static str, &'static [&'static str], &'static str, Value)> {
        const R: &[&str] = &["pr", "ev"];
        const RW: &[&str] = &["pr", "pw", "ev"];
        let pct = json!({ "minValue": 0, "maxValue": 100, "minStep": 1, "unit": "percentage" });
        match self {
            Kind::Light { dimmable } => {
                let mut v = vec![(9, "25", RW, "bool", json!({}))];
                if dimmable {
                    v.push((10, "8", RW, "int", pct));
                }
                v
            }
            Kind::Switch => vec![(9, "25", RW, "bool", json!({}))],
            Kind::Outlet => vec![(9, "25", RW, "bool", json!({})), (10, "26", R, "bool", json!({}))],
            Kind::Lock => vec![
                (9, "1D", R, "uint8", json!({ "minValue": 0, "maxValue": 3 })),
                (10, "1E", RW, "uint8", json!({ "minValue": 0, "maxValue": 1 })),
            ],
            Kind::Cover => vec![
                (9, "6D", R, "uint8", pct.clone()),
                (10, "7C", RW, "uint8", pct),
                (11, "72", R, "uint8", json!({ "minValue": 0, "maxValue": 2 })),
            ],
            Kind::Garage => vec![
                (9, "E", R, "uint8", json!({ "minValue": 0, "maxValue": 4 })),
                (10, "32", RW, "uint8", json!({ "minValue": 0, "maxValue": 1 })),
                (11, "24", R, "bool", json!({})),
            ],
            Kind::Temperature => vec![(
                9,
                "11",
                R,
                "float",
                json!({ "minValue": -100, "maxValue": 100, "minStep": 0.1, "unit": "celsius" }),
            )],
            Kind::Humidity => vec![(
                9,
                "10",
                R,
                "float",
                json!({ "minValue": 0, "maxValue": 100, "minStep": 1, "unit": "percentage" }),
            )],
            Kind::Motion => vec![(9, "22", R, "bool", json!({}))],
            Kind::Occupancy => vec![(9, "71", R, "uint8", json!({ "minValue": 0, "maxValue": 1 }))],
            Kind::Contact => vec![(9, "6A", R, "uint8", json!({ "minValue": 0, "maxValue": 1 }))],
            Kind::Thermostat => vec![
                (9, "F", R, "uint8", json!({ "minValue": 0, "maxValue": 2 })),
                (10, "33", RW, "uint8", json!({ "minValue": 0, "maxValue": 3 })),
                (11, "11", R, "float", json!({ "minValue": -100, "maxValue": 100, "minStep": 0.1, "unit": "celsius" })),
                (12, "35", RW, "float", json!({ "minValue": 10, "maxValue": 38, "minStep": 0.5, "unit": "celsius" })),
                (13, "36", RW, "uint8", json!({ "minValue": 0, "maxValue": 1 })),
            ],
            Kind::Fan { speed } => {
                let mut v = vec![(9, "B0", RW, "uint8", json!({ "minValue": 0, "maxValue": 1 }))];
                if speed {
                    v.push((10, "29", RW, "float", pct));
                }
                v
            }
        }
    }
}

fn to_c(v: f64, unit: &str) -> f64 {
    let c = if unit.contains('F') { (v - 32.0) * 5.0 / 9.0 } else { v };
    (c * 10.0).round() / 10.0
}
fn from_c(v: f64, unit: &str) -> f64 {
    if unit.contains('F') { (v * 9.0 / 5.0 + 32.0).round() } else { v }
}

/// The value of characteristic `iid` for an entity in `state` / `attrs`.
pub fn value(kind: Kind, iid: u64, state: &str, attrs: &Value, last_brightness: i64) -> Value {
    let on = state == "on";
    let f = |k: &str| attrs[k].as_f64();
    match (kind, iid) {
        (Kind::Light { .. } | Kind::Switch | Kind::Outlet, 9) => json!(on),
        (Kind::Light { .. }, 10) => {
            json!(f("brightness").map(|b| (b / 255.0 * 100.0).round() as i64).unwrap_or(last_brightness).max(if on {
                1
            } else {
                0
            }))
        }
        (Kind::Outlet, 10) => json!(true),
        (Kind::Lock, 9) => json!(match state {
            "locked" | "unlocking" => 1,
            "unlocked" | "locking" | "open" | "opening" => 0,
            "jammed" => 2,
            _ => 3,
        }),
        (Kind::Lock, 10) => json!(if matches!(state, "locked" | "locking") { 1 } else { 0 }),
        (Kind::Cover, 9) => {
            json!(f("current_position").unwrap_or(if state == "closed" { 0.0 } else { 100.0 }).round() as i64)
        }
        (Kind::Cover, 10) => json!(match state {
            "opening" => 100,
            "closing" => 0,
            _ => f("current_position").unwrap_or(if state == "closed" { 0.0 } else { 100.0 }).round() as i64,
        }),
        (Kind::Cover, 11) => json!(match state {
            "closing" => 0,
            "opening" => 1,
            _ => 2,
        }),
        (Kind::Garage, 9) => json!(match state {
            "open" => 0,
            "closed" => 1,
            "opening" => 2,
            "closing" => 3,
            _ => 4,
        }),
        (Kind::Garage, 10) => json!(if matches!(state, "open" | "opening") { 0 } else { 1 }),
        (Kind::Garage, 11) => json!(attrs["obstruction"].as_bool().unwrap_or(false)),
        (Kind::Temperature, 9) => json!(
            state.parse::<f64>().map(|v| to_c(v, attrs["unit_of_measurement"].as_str().unwrap_or("°C"))).unwrap_or(0.0)
        ),
        (Kind::Humidity, 9) => json!(state.parse::<f64>().unwrap_or(0.0).round()),
        (Kind::Motion, 9) => json!(on),
        (Kind::Occupancy, 9) => json!(on as u8),
        (Kind::Contact, 9) => json!(on as u8), // 0 = contact detected (closed)
        (Kind::Thermostat, 9) => json!(match attrs["hvac_action"].as_str() {
            Some("heating") => 1,
            Some("cooling") => 2,
            _ => 0,
        }),
        (Kind::Thermostat, 10) => json!(match state {
            "heat" => 1,
            "cool" => 2,
            "heat_cool" | "auto" => 3,
            _ => 0,
        }),
        (Kind::Thermostat, 11) => {
            let u = attrs["temperature_unit"].as_str().unwrap_or("°C");
            json!(f("current_temperature").map(|t| to_c(t, u)).unwrap_or(0.0))
        }
        (Kind::Thermostat, 12) => {
            let u = attrs["temperature_unit"].as_str().unwrap_or("°C");
            let t = f("temperature")
                .or_else(|| Some((f("target_temp_low")? + f("target_temp_high")?) / 2.0))
                .map(|t| to_c(t, u))
                .unwrap_or(20.0);
            json!(((t * 2.0).round() / 2.0).clamp(10.0, 38.0))
        }
        (Kind::Thermostat, 13) => {
            json!(if attrs["temperature_unit"].as_str().unwrap_or("°C").contains('F') { 1 } else { 0 })
        }
        (Kind::Fan { .. }, 9) => json!(on as u8),
        (Kind::Fan { .. }, 10) => json!(f("percentage").unwrap_or(if on { 100.0 } else { 0.0 })),
        _ => Value::Null,
    }
}

/// Turn HomeKit writes on one accessory into Runewatt service calls
/// (domain, service, data). Several writes in one PUT combine.
pub fn calls(
    kind: Kind,
    entity_id: &str,
    attrs: &Value,
    writes: &[(u64, Value)],
) -> std::result::Result<Vec<(String, String, Value)>, u64> {
    let domain = entity_id.split('.').next().unwrap_or("");
    let get = |iid: u64| writes.iter().find(|(i, _)| *i == iid).map(|(_, v)| v.clone());
    let num = |v: &Value| v.as_f64().or_else(|| v.as_bool().map(|b| b as u8 as f64));
    let mut out = vec![];
    match kind {
        Kind::Light { .. } => {
            let on = get(9).and_then(|v| num(&v));
            let bri = get(10).and_then(|v| num(&v));
            match (on, bri) {
                (Some(0.0), _) => out.push((domain.into(), "turn_off".into(), json!({}))),
                (_, Some(0.0)) => out.push((domain.into(), "turn_off".into(), json!({}))),
                (_, Some(b)) => out.push((domain.into(), "turn_on".into(), json!({ "brightness_pct": b }))),
                (Some(_), None) => out.push((domain.into(), "turn_on".into(), json!({}))),
                _ => {}
            }
        }
        Kind::Switch | Kind::Outlet => {
            if let Some(v) = get(9).and_then(|v| num(&v)) {
                out.push((domain.into(), if v != 0.0 { "turn_on" } else { "turn_off" }.into(), json!({})));
            }
        }
        Kind::Lock => {
            if let Some(v) = get(10).and_then(|v| num(&v)) {
                out.push(("lock".into(), if v != 0.0 { "lock" } else { "unlock" }.into(), json!({})));
            }
        }
        Kind::Cover => {
            if let Some(v) = get(10).and_then(|v| num(&v)) {
                out.push(("cover".into(), "set_cover_position".into(), json!({ "position": v.clamp(0.0, 100.0) })));
            }
        }
        Kind::Garage => {
            if let Some(v) = get(10).and_then(|v| num(&v)) {
                out.push(("cover".into(), if v == 0.0 { "open_cover" } else { "close_cover" }.into(), json!({})));
            }
        }
        Kind::Thermostat => {
            let unit = attrs["temperature_unit"].as_str().unwrap_or("°C");
            if let Some(v) = get(10).and_then(|v| num(&v)) {
                let mode = match v as i64 {
                    0 => "off",
                    1 => "heat",
                    2 => "cool",
                    _ => "heat_cool",
                };
                out.push(("climate".into(), "set_hvac_mode".into(), json!({ "hvac_mode": mode })));
            }
            if let Some(t) = get(12).and_then(|v| num(&v)) {
                out.push(("climate".into(), "set_temperature".into(), json!({ "temperature": from_c(t, unit) })));
            }
        }
        Kind::Fan { .. } => {
            let active = get(9).and_then(|v| num(&v));
            let speed = get(10).and_then(|v| num(&v));
            match (active, speed) {
                (Some(0.0), _) => out.push(("fan".into(), "turn_off".into(), json!({}))),
                (_, Some(s)) => out.push(("fan".into(), "set_percentage".into(), json!({ "percentage": s }))),
                (Some(_), None) => out.push(("fan".into(), "turn_on".into(), json!({}))),
                _ => {}
            }
        }
        _ => {}
    }
    // Writes to anything that isn't writable for this kind.
    for (iid, _) in writes {
        if !kind.chars().iter().any(|(i, _, perms, _, _)| i == iid && perms.contains(&"pw")) && *iid != 2 {
            return Err(*iid);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(
            value(Kind::Thermostat, 11, "heat", &json!({ "current_temperature": 68, "temperature_unit": "°F" }), 0),
            json!(20.0)
        );
        assert_eq!(
            value(Kind::Thermostat, 12, "heat", &json!({ "temperature": 70, "temperature_unit": "°F" }), 0),
            json!(21.0)
        );
        assert_eq!(
            calls(Kind::Thermostat, "climate.x", &json!({ "temperature_unit": "°F" }), &[(12, json!(21.0))]).unwrap()
                [0]
            .2,
            json!({ "temperature": 70.0 })
        );
        assert_eq!(value(Kind::Light { dimmable: true }, 10, "on", &json!({ "brightness": 128 }), 0), json!(50));
        assert_eq!(value(Kind::Garage, 9, "closing", &json!({}), 0), json!(3));
        assert_eq!(
            calls(Kind::Light { dimmable: true }, "light.k", &json!({}), &[(9, json!(true)), (10, json!(40))]).unwrap(),
            vec![("light".into(), "turn_on".into(), json!({ "brightness_pct": 40.0 }))]
        );
        assert_eq!(calls(Kind::Temperature, "sensor.t", &json!({}), &[(9, json!(5))]), Err(9));
        assert_eq!(Kind::guess("cover.garage_door", &json!({})), Some(Kind::Garage));
        assert_eq!(Kind::guess("binary_sensor.front_door", &json!({ "device_class": "door" })), Some(Kind::Contact));
        assert_eq!(Kind::guess("sensor.porch", &json!({ "unit_of_measurement": "°F" })), Some(Kind::Temperature));
    }
}
