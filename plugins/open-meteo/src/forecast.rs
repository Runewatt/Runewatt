//! Validate a complete forecast before replacing the last usable snapshot.
use chrono::{DateTime, Utc};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Snapshot {
    pub condition: String,
    pub attributes: Value,
    pub current_at: u64,
    pub received_at: u64,
}

pub fn iso(seconds: i64) -> Option<String> {
    Some(DateTime::<Utc>::from_timestamp(seconds, 0)?.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn invalid() -> Error {
    Error::msg("Open-Meteo returned an incomplete or invalid forecast. The previous forecast was kept")
}

pub fn condition(code: i64, day: bool) -> &'static str {
    match code {
        0 | 1 if !day => "clear-night",
        0 | 1 => "sunny",
        2 => "partlycloudy",
        3 => "cloudy",
        45 | 48 => "fog",
        51 | 53 | 55 | 61 | 63 | 80 | 81 => "rainy",
        65 | 82 => "pouring",
        56 | 57 | 66 | 67 => "snowy-rainy",
        71 | 73 | 75 | 77 | 85 | 86 => "snowy",
        95 | 97 => "lightning-rainy",
        96 | 99 => "hail",
        _ => "unknown",
    }
}

fn number(v: &Value, lo: f64, hi: f64) -> Result<Option<f64>> {
    if v.is_null() {
        return Ok(None);
    }
    v.as_f64().filter(|n| n.is_finite() && (lo..=hi).contains(n)).map(Some).ok_or_else(invalid)
}

fn reading(out: &mut Value, name: &str, value: &Value, lo: f64, hi: f64) -> Result<()> {
    if let Some(n) = number(value, lo, hi)? {
        out[name] = json!(n);
    }
    Ok(())
}

fn code(v: &Value) -> Result<Option<i64>> {
    if v.is_null() {
        return Ok(None);
    }
    v.as_i64().filter(|n| (0..=999).contains(n)).map(Some).ok_or_else(invalid)
}

fn units(units: &Value, pairs: &[(&str, &str)]) -> Result<()> {
    if pairs.iter().all(|(key, unit)| units[*key] == *unit) { Ok(()) } else { Err(invalid()) }
}

pub fn decode(body: &[u8], now: u64, wind: &str, rain: &str) -> Result<Snapshot> {
    if body.len() > 512 * 1024 {
        return Err(invalid());
    }
    let v: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    let now_seconds = (now / 1000) as i64;
    let current = &v["current"];
    let current_at = current["time"]
        .as_i64()
        .filter(|t| (now_seconds - 7200..=now_seconds + 900).contains(t))
        .ok_or_else(invalid)?;
    let day = current["is_day"].as_u64().filter(|n| *n <= 1).ok_or_else(invalid)? == 1;
    let current_condition = condition(code(&current["weather_code"])?.ok_or_else(invalid)?, day);
    let temperature = number(&current["temperature_2m"], -150.0, 80.0)?.ok_or_else(invalid)?;
    let offset = v["utc_offset_seconds"].as_i64().filter(|n| (-86400..=86400).contains(n)).ok_or_else(invalid)?;
    let timezone = v["timezone"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 80 && !s.chars().any(char::is_control))
        .ok_or_else(invalid)?;
    // Open-Meteo labels the mph it was asked for "mp/h".
    let wind_label = if wind == "mph" { "mp/h" } else { wind };
    units(
        &v["current_units"],
        &[
            ("temperature_2m", "°C"),
            ("relative_humidity_2m", "%"),
            ("pressure_msl", "hPa"),
            ("wind_speed_10m", wind_label),
        ],
    )?;
    units(
        &v["hourly_units"],
        &[
            ("temperature_2m", "°C"),
            ("precipitation", rain),
            ("precipitation_probability", "%"),
            ("wind_speed_10m", wind_label),
        ],
    )?;
    units(
        &v["daily_units"],
        &[
            ("temperature_2m_max", "°C"),
            ("temperature_2m_min", "°C"),
            ("precipitation_sum", rain),
            ("precipitation_probability_max", "%"),
            ("wind_speed_10m_max", wind_label),
        ],
    )?;
    let mut attrs = json!({
        "temperature":temperature, "temperature_unit":"°C", "pressure_unit":"hPa",
        "wind_speed_unit":wind, "precipitation_unit":rain, "timezone":timezone, "provider_utc_offset":offset,
        "attribution":"Weather data by Open-Meteo.com", "attribution_url":"https://open-meteo.com/",
        "data_license":"CC BY 4.0", "data_license_url":"https://creativecommons.org/licenses/by/4.0/",
        "forecast_source":"Model forecast; not a local station measurement",
        "forecast_updated_at":iso(current_at), "last_successful_refresh":iso(now_seconds), "stale":false
    });
    for (source, dest, lo, hi) in [
        ("relative_humidity_2m", "humidity", 0.0, 100.0),
        ("pressure_msl", "pressure", 800.0, 1200.0),
        ("wind_speed_10m", "wind_speed", 0.0, 500.0),
        ("wind_direction_10m", "wind_bearing", 0.0, 360.0),
    ] {
        reading(&mut attrs, dest, &current[source], lo, hi)?;
    }

    for (kind, max, fields, target) in [
        (
            "hourly",
            336,
            ["temperature_2m", "weather_code", "precipitation", "precipitation_probability", "wind_speed_10m"],
            "forecast_hourly",
        ),
        (
            "daily",
            16,
            [
                "temperature_2m_max",
                "weather_code",
                "precipitation_sum",
                "precipitation_probability_max",
                "wind_speed_10m_max",
            ],
            "forecast",
        ),
    ] {
        let series = &v[kind];
        let times = series["time"].as_array().filter(|a| !a.is_empty() && a.len() <= max).ok_or_else(invalid)?;
        let mut columns = fields.to_vec();
        if kind == "daily" {
            columns.push("temperature_2m_min");
        } else {
            columns.push("is_day");
        }
        if columns.iter().any(|field| series[*field].as_array().is_none_or(|a| a.len() != times.len())) {
            return Err(invalid());
        }
        let mut forecast = Vec::new();
        let mut previous = i64::MIN;
        for (index, timestamp) in times.iter().enumerate() {
            let time = timestamp
                .as_i64()
                .filter(|t| *t > previous && (now_seconds - 172800..=now_seconds + 17 * 86400).contains(t))
                .ok_or_else(invalid)?;
            previous = time;
            // Daily boundaries follow the provider's fixed offset for this response. Keep
            // its calendar date; hourly timestamps remain UTC instants across DST changes.
            let datetime = if kind == "daily" {
                iso(time + offset).ok_or_else(invalid)?[..10].to_owned()
            } else {
                iso(time).ok_or_else(invalid)?
            };
            let mut row = json!({"datetime":datetime});
            let is_day = if kind == "daily" {
                true
            } else {
                series["is_day"][index].as_u64().filter(|n| *n <= 1).ok_or_else(invalid)? == 1
            };
            if let Some(code) = code(&series["weather_code"][index])? {
                row["condition"] = json!(condition(code, is_day));
            }
            reading(&mut row, "temperature", &series[fields[0]][index], -150.0, 80.0)?;
            reading(&mut row, "precipitation", &series[fields[2]][index], 0.0, 10000.0)?;
            reading(&mut row, "precipitation_probability", &series[fields[3]][index], 0.0, 100.0)?;
            reading(&mut row, "wind_speed", &series[fields[4]][index], 0.0, 500.0)?;
            if kind == "daily" {
                reading(&mut row, "templow", &series["temperature_2m_min"][index], -150.0, 80.0)?;
                if row["temperature"].as_f64().zip(row["templow"].as_f64()).is_some_and(|(high, low)| low > high) {
                    return Err(invalid());
                }
            }
            forecast.push(row);
        }
        attrs[target] = json!(forecast);
    }
    Ok(Snapshot {
        condition: current_condition.into(),
        attributes: attrs,
        current_at: current_at as u64 * 1000,
        received_at: now,
    })
}
