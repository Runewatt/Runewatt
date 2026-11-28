//! `sun.sun`: where the sun is for the home, as Home Assistant has it.
//!
//! Its state is `above_horizon` or `below_horizon`, and its attributes are the next dawn, dusk,
//! sunrise, sunset, solar noon and solar midnight (UTC, ISO 8601), the sun's `elevation` and
//! `azimuth` in degrees, and whether it's `rising`. All of it is worked out from the home's
//! latitude and longitude (Settings → Home), with no service asked, and it follows changes there.
//! It updates at each sunrise and sunset and every few minutes in between.

use chrono::{DateTime, Duration, Utc};
use runewatt_automation::sun::{self, CIVIL_TWILIGHT, HORIZON};
use runewatt_core::event::event_types::CORE_CONFIG_UPDATED;
use runewatt_core::registry::EntityRegistration;
use runewatt_core::{EntityId, Runewatt, SetStateOptions};
use serde_json::{Map, Value, json};

pub const SUN: &str = "sun.sun";

/// How often the position is brought up to date between sunrise and sunset.
const EVERY: Duration = Duration::minutes(5);
/// How far ahead to look for the next of each event (past polar day or night).
const DAYS_AHEAD: i64 = 370;

/// The first time after `now` that `at` gives for a day.
fn next(now: DateTime<Utc>, at: impl Fn(chrono::NaiveDate) -> Option<DateTime<Utc>>) -> Option<DateTime<Utc>> {
    let today = now.date_naive();
    (-1..DAYS_AHEAD).filter_map(|d| at(today + Duration::days(d))).find(|t| *t > now)
}

fn iso(t: Option<DateTime<Utc>>) -> Value {
    t.map_or(Value::Null, |t| json!(t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)))
}

/// The state and attributes at `now`, and when they next change state.
pub fn compute(now: DateTime<Utc>, lat: f64, lon: f64) -> (String, Map<String, Value>, Option<DateTime<Utc>>) {
    let (elevation, azimuth) = sun::position(now, lat, lon);
    let rising = next(now, |d| sun::crossing_on(d, lat, lon, HORIZON, true));
    let setting = next(now, |d| sun::crossing_on(d, lat, lon, HORIZON, false));
    let noon = next(now, |d| sun::noon_on(d, lon));
    let midnight = next(now, |d| sun::midnight_after(d, lon));
    let mut a = Map::new();
    a.insert("next_dawn".into(), iso(next(now, |d| sun::crossing_on(d, lat, lon, CIVIL_TWILIGHT, true))));
    a.insert("next_dusk".into(), iso(next(now, |d| sun::crossing_on(d, lat, lon, CIVIL_TWILIGHT, false))));
    a.insert("next_midnight".into(), iso(midnight));
    a.insert("next_noon".into(), iso(noon));
    a.insert("next_rising".into(), iso(rising));
    a.insert("next_setting".into(), iso(setting));
    a.insert("elevation".into(), json!((elevation * 100.0).round() / 100.0));
    a.insert("azimuth".into(), json!((azimuth * 100.0).round() / 100.0));
    // Climbing until solar noon, sinking until solar midnight.
    a.insert("rising".into(), json!(matches!((noon, midnight), (Some(n), Some(m)) if n < m)));
    a.insert("friendly_name".into(), json!("Sun"));
    let up = elevation > HORIZON;
    let state = if up { "above_horizon" } else { "below_horizon" };
    let change = if up { setting } else { rising };
    (state.into(), a, change)
}

/// Set the state now; returns when it should next be updated.
fn publish(h: &Runewatt, id: &EntityId) -> DateTime<Utc> {
    let (lat, lon) = {
        let c = h.config.read();
        (c.latitude, c.longitude)
    };
    let now = runewatt_core::time::now();
    let (state, attributes, change) = compute(now, lat, lon);
    if !h.states.get(id).is_some_and(|s| s.state == state && s.attributes == attributes) {
        let _ = h.states.set(id.clone(), &state, attributes, SetStateOptions::default());
    }
    match change {
        Some(c) if c < now + EVERY => c,
        _ => now + EVERY,
    }
}

/// Create `sun.sun` and keep it up to date. Needs a Tokio runtime.
pub fn setup(h: &Runewatt) -> Option<tokio::task::JoinHandle<()>> {
    let reg = EntityRegistration {
        domain: "sun".into(),
        platform: "runewatt".into(),
        unique_id: "sun".into(),
        suggested_object_id: Some("sun".into()),
        original_name: Some("Sun".into()),
        original_icon: Some("mdi:white-balance-sunny".into()),
        exclusive_id: true,
        ..Default::default()
    };
    let id = match h.register_entity(reg) {
        Ok(e) if e.entity_id.as_str() == SUN => e.entity_id,
        Ok(e) => {
            tracing::warn!(entity = %e.entity_id, "the sun didn't get {SUN}; automations that use it won't work");
            return None;
        }
        Err(e) => {
            tracing::warn!("couldn't create {SUN}: {e}");
            return None;
        }
    };
    let mut due = publish(h, &id);
    let mut sub = h.bus.subscribe(Some(CORE_CONFIG_UPDATED));
    let h = h.clone();
    Some(tokio::spawn(async move {
        loop {
            // Just past the moment, so a sunrise is seen as risen.
            let wait =
                (due - runewatt_core::time::now()).to_std().unwrap_or_default() + std::time::Duration::from_secs(1);
            tokio::select! {
                ev = sub.recv() => if ev.is_none() { break },
                _ = tokio::time::sleep(wait) => {}
            }
            due = runewatt_core::guard::guard("updating the sun", || publish(&h, &id))
                .unwrap_or_else(|| runewatt_core::time::now() + EVERY);
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn day_and_night_in_amsterdam() {
        // Midsummer: sunrise 03:18 UTC, sunset 20:06 UTC.
        let (state, a, change) = compute(at("2026-06-21T12:00:00Z"), 52.37, 4.90);
        assert_eq!(state, "above_horizon");
        assert_eq!(a["rising"], false, "past solar noon");
        assert!(a["elevation"].as_f64().unwrap() > 55.0, "{a:?}");
        let set = at(a["next_setting"].as_str().unwrap());
        assert_eq!(change, Some(set));
        assert!(set > at("2026-06-21T19:55:00Z") && set < at("2026-06-21T20:15:00Z"), "{set}");
        let rise = at(a["next_rising"].as_str().unwrap());
        assert!(rise > at("2026-06-22T03:05:00Z") && rise < at("2026-06-22T03:30:00Z"), "tomorrow's: {rise}");
        assert!(at(a["next_dusk"].as_str().unwrap()) > set);

        let (state, a, change) = compute(at("2026-06-21T01:00:00Z"), 52.37, 4.90);
        assert_eq!(state, "below_horizon");
        assert_eq!(a["rising"], true, "past solar midnight");
        let rise = at(a["next_rising"].as_str().unwrap());
        assert_eq!(change, Some(rise));
        assert!(at(a["next_dawn"].as_str().unwrap()) < rise);
    }

    #[test]
    fn polar_night_has_no_sunrise_for_weeks() {
        // Svalbard in December: down all day; the next sunrise is in February.
        let (state, a, _) = compute(at("2026-12-21T12:00:00Z"), 78.22, 15.65);
        assert_eq!(state, "below_horizon");
        let rise = at(a["next_rising"].as_str().unwrap());
        assert!(rise > at("2027-02-01T00:00:00Z"), "{rise}");
    }

    #[tokio::test]
    async fn follows_the_home_location() {
        let h = Runewatt::new_in_memory();
        let task = setup(&h).expect("the sun");
        let id: EntityId = SUN.parse().unwrap();
        let first = h.states.get(&id).expect("sun.sun");
        assert!(["above_horizon", "below_horizon"].contains(&first.state.as_str()));
        // Halfway round the world, it's the other side of the day.
        {
            let mut c = h.config.write();
            c.longitude = c.longitude.rem_euclid(360.0) - 180.0;
            c.latitude = -c.latitude;
        }
        h.bus.fire(CORE_CONFIG_UPDATED, json!({}), Default::default());
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let now = h.states.get(&id).unwrap();
            if now.attributes["azimuth"] != first.attributes["azimuth"] {
                // At the antipode the sun is as far below the horizon as it was above.
                let el = |s: &runewatt_core::State| s.attributes["elevation"].as_f64().unwrap();
                assert!((el(&now) + el(&first)).abs() < 1.0, "{} then {}", el(&first), el(&now));
                break;
            }
            assert!(std::time::Instant::now() < end, "never moved");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        task.abort();
    }
}
