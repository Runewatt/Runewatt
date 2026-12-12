//! A frame's dashboard: the entities an admin picked, as readings a person can take in from
//! across the room (`Front door: Closed`, `Kitchen: 21.5 °C`), with the first weather entity as
//! the big reading at the top.

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use runewatt_core::state::State;
use runewatt_eink::board::{Board, Hero, Tile};
use serde_json::{Map, Value};

/// How the home writes times and dates.
#[derive(Clone, Copy)]
pub struct Clock {
    pub tz: Tz,
    /// 2:05 PM and December 10 (US customary units), or 14:05 and 10 December.
    pub us: bool,
}

impl Clock {
    fn time(&self, at: DateTime<Utc>) -> String {
        let local = at.with_timezone(&self.tz);
        if self.us { local.format("%-I:%M %p").to_string() } else { local.format("%H:%M").to_string() }
    }
}

/// The dashboard for `states` (in the order picked; entities that don't exist are left out).
pub fn build(states: &[std::sync::Arc<State>], clock: Clock, now: DateTime<Utc>, frame_name: &str) -> Board {
    let local = now.with_timezone(&clock.tz);
    let mut hero = None;
    let mut tiles = Vec::new();
    for s in states {
        if hero.is_none() && s.entity_id.domain() == "weather" {
            hero = Some(weather(s));
            continue;
        }
        tiles.push(Tile { label: name(s), value: value(s, clock) });
    }
    Board {
        heading: local.format("%A").to_string(),
        subheading: if clock.us { local.format("%B %-d") } else { local.format("%-d %B") }.to_string(),
        hero,
        tiles,
        footer: format!("Updated {}", clock.time(now)),
        footer_right: frame_name.to_owned(),
    }
}

fn name(s: &State) -> String {
    s.attributes
        .get("friendly_name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .map_or_else(|| sentence(s.entity_id.object_id()), str::to_owned)
}

/// `partly_cloudy` → `Partly cloudy`.
fn sentence(s: &str) -> String {
    let s = s.replace(['_', '-'], " ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn str_attr<'a>(a: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str)
}

/// A reading with its unit: `21.5 °C`, `60%`, `12°`.
fn with_unit(n: &str, unit: Option<&str>) -> String {
    let n = number(n);
    match unit {
        Some("°" | "%") => format!("{n}{}", unit.unwrap_or_default()),
        Some(u) if !u.is_empty() => format!("{n} {u}"),
        _ => n,
    }
}

/// A number as a panel shows it: no `21.4567`, at most one decimal.
fn number(s: &str) -> String {
    match s.trim().parse::<f64>() {
        Ok(n) if n.is_finite() => {
            let r = (n * 10.0).round() / 10.0;
            if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r:.1}") }
        }
        _ => s.to_owned(),
    }
}

fn weather_condition(c: &str) -> String {
    match c {
        "clear-night" => "Clear".into(),
        "partlycloudy" => "Partly cloudy".into(),
        "lightning" => "Thunder".into(),
        "lightning-rainy" => "Thunder and rain".into(),
        "snowy-rainy" => "Sleet".into(),
        "windy-variant" => "Windy and cloudy".into(),
        "unavailable" | "unknown" => "No forecast".into(),
        c => sentence(c),
    }
}

fn weather(s: &State) -> Hero {
    let a = &s.attributes;
    let num = |k: &str| a.get(k).and_then(|v| v.as_f64().map(|n| n.to_string()).or(v.as_str().map(str::to_owned)));
    let value = num("temperature").map_or_else(|| "—".into(), |t| format!("{}°", number(&t)));
    let mut detail = Vec::new();
    if let Some(h) = num("humidity") {
        detail.push(format!("Humidity {}%", number(&h)));
    }
    if let Some(w) = num("wind_speed") {
        detail.push(format!("Wind {}", with_unit(&w, str_attr(a, "wind_speed_unit"))));
    }
    if let Some(credit) = str_attr(a, "attribution") {
        detail.push(credit.chars().take(100).collect());
    }
    if a.get("stale").and_then(Value::as_bool) == Some(true) {
        detail.push("Forecast is out of date".into());
    } else if a.contains_key("refresh_error") {
        detail.push("Refresh failed".into());
    }
    Hero { value, label: weather_condition(&s.state), detail: detail.join(" · ") }
}

fn value(s: &State, clock: Clock) -> String {
    let a = &s.attributes;
    let class = str_attr(a, "device_class").unwrap_or_default();
    let state = s.state.as_str();
    if matches!(state, "unavailable" | "unknown" | "") {
        return "—".into();
    }
    let on = state == "on";
    match s.entity_id.domain() {
        "binary_sensor" => match class {
            "door" | "window" | "garage_door" | "opening" => if on { "Open" } else { "Closed" }.into(),
            "motion" | "occupancy" | "presence" | "sound" | "vibration" => if on { "Detected" } else { "Clear" }.into(),
            "moisture" => if on { "Wet" } else { "Dry" }.into(),
            "lock" => if on { "Unlocked" } else { "Locked" }.into(),
            "battery" => if on { "Low" } else { "Normal" }.into(),
            "connectivity" => if on { "Connected" } else { "Disconnected" }.into(),
            "plug" => if on { "Plugged in" } else { "Unplugged" }.into(),
            "problem" => if on { "Problem" } else { "OK" }.into(),
            "smoke" | "gas" | "carbon_monoxide" | "safety" | "tamper" => if on { "Alert" } else { "Clear" }.into(),
            _ => if on { "On" } else { "Off" }.into(),
        },
        "climate" => {
            let current = a.get("current_temperature").and_then(Value::as_f64);
            match current {
                Some(t) => format!("{}° {}", number(&t.to_string()), sentence(state).to_lowercase()),
                None => sentence(state),
            }
        }
        "media_player" if state == "playing" => {
            str_attr(a, "media_title").filter(|t| !t.is_empty()).unwrap_or("Playing").to_owned()
        }
        "person" | "device_tracker" => match state {
            "home" => "Home".into(),
            "not_home" => "Away".into(),
            zone => zone.to_owned(),
        },
        "sun" => if state == "above_horizon" { "Up" } else { "Down" }.into(),
        "weather" => weather_condition(state),
        "sensor" | "number" | "input_number" if class == "timestamp" => {
            DateTime::parse_from_rfc3339(state).map_or_else(|_| state.to_owned(), |t| clock.time(t.to_utc()))
        }
        _ if state.parse::<f64>().is_ok() => with_unit(state, str_attr(a, "unit_of_measurement")),
        _ => sentence(state),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_core::EntityId;
    use serde_json::json;
    use std::sync::Arc;

    fn st(id: &str, state: &str, attrs: Value) -> Arc<State> {
        let rw = runewatt_core::Runewatt::new_in_memory();
        let id = EntityId::new(id).unwrap();
        let attrs = attrs.as_object().cloned().unwrap_or_default();
        rw.states.set(id.clone(), state, attrs, runewatt_core::SetStateOptions::default()).unwrap();
        rw.states.get(&id).unwrap()
    }

    const CLOCK: Clock = Clock { tz: chrono_tz::Europe::Amsterdam, us: false };

    #[test]
    fn readings_read_like_people_say_them() {
        let v = |s: Arc<State>| value(&s, CLOCK);
        assert_eq!(v(st("binary_sensor.front", "on", json!({"device_class": "door"}))), "Open");
        assert_eq!(v(st("binary_sensor.hall", "off", json!({"device_class": "motion"}))), "Clear");
        assert_eq!(v(st("sensor.t", "21.4567", json!({"unit_of_measurement": "°C"}))), "21.5 °C");
        assert_eq!(v(st("sensor.p", "1013", json!({"unit_of_measurement": "hPa"}))), "1013 hPa");
        assert_eq!(v(st("sensor.h", "55.0", json!({"unit_of_measurement": "%"}))), "55%");
        assert_eq!(v(st("lock.front", "unlocked", json!({}))), "Unlocked");
        assert_eq!(v(st("person.sam", "not_home", json!({}))), "Away");
        assert_eq!(v(st("climate.den", "heat", json!({"current_temperature": 20.5}))), "20.5° heat");
        assert_eq!(v(st("media_player.tv", "playing", json!({"media_title": "Halo"}))), "Halo");
        assert_eq!(v(st("cover.garage", "closed", json!({}))), "Closed");
        assert_eq!(v(st("light.k", "unavailable", json!({}))), "—");
        assert_eq!(
            v(st("sensor.next_alarm", "2026-12-10T06:30:00+00:00", json!({"device_class": "timestamp"}))),
            "07:30"
        );
    }

    #[test]
    fn the_first_weather_entity_is_the_hero() {
        let now = DateTime::parse_from_rfc3339("2026-12-10T13:05:00Z").unwrap().to_utc();
        let states = [
            st("sensor.kitchen", "21.5", json!({"friendly_name": "Kitchen", "unit_of_measurement": "°C"})),
            st(
                "weather.home",
                "partlycloudy",
                json!({"temperature": 12.0, "humidity": 60, "wind_speed": 14.4, "wind_speed_unit": "km/h", "attribution":"Weather data by Open-Meteo.com"}),
            ),
            st("weather.other", "rainy", json!({"temperature": 3})),
            st("binary_sensor.back_door", "off", json!({"device_class": "door"})),
        ];
        let b = build(&states, CLOCK, now, "Kitchen frame");
        assert_eq!((b.heading.as_str(), b.subheading.as_str()), ("Thursday", "10 December"));
        assert_eq!(b.footer, "Updated 14:05");
        let hero = b.hero.unwrap();
        assert_eq!((hero.value.as_str(), hero.label.as_str()), ("12°", "Partly cloudy"));
        assert_eq!(hero.detail, "Humidity 60% · Wind 14.4 km/h · Weather data by Open-Meteo.com");
        let tiles: Vec<_> = b.tiles.iter().map(|t| (t.label.as_str(), t.value.as_str())).collect();
        assert_eq!(tiles, [("Kitchen", "21.5 °C"), ("Other", "Rainy"), ("Back door", "Closed")]);

        let us = build(&states, Clock { tz: chrono_tz::America::New_York, us: true }, now, "");
        assert_eq!((us.subheading.as_str(), us.footer.as_str()), ("December 10", "Updated 8:05 AM"));
    }
}
