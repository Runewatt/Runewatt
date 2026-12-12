//! Reading the house (with dry-run overrides) and evaluating conditions.

use crate::model::{Condition, SunEvent};
use crate::sun;
use crate::template::Renderer;
use crate::trace::Step;
use chrono::{DateTime, Datelike, Utc};
use chrono_tz::Tz;
use runewatt_core::{State, StateMachine};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// What conditions see: current states (plus dry-run overrides), the time, and where the house is.
pub struct World<'a> {
    /// `None` = only `overrides` exist (a replay of history).
    pub states: Option<&'a StateMachine>,
    pub overrides: &'a HashMap<String, Arc<State>>,
    pub now: DateTime<Utc>,
    pub tz: Tz,
    pub latitude: f64,
    pub longitude: f64,
    /// The id of the trigger that started this run (for `condition: trigger`).
    pub trigger_id: Option<&'a str>,
    /// Renders template conditions (with the run's variables and permissions).
    pub tpl: Option<&'a Renderer>,
}

impl World<'_> {
    pub fn get(&self, entity_id: &str) -> Option<Arc<State>> {
        self.overrides.get(entity_id).cloned().or_else(|| self.states.and_then(|s| s.get_str(entity_id)))
    }
}

/// The state, or an attribute rendered as a string (strings as-is, other JSON as JSON).
pub fn value_of(s: &State, attribute: Option<&str>) -> Option<String> {
    match attribute {
        None => Some(s.state.clone()),
        Some(a) => match s.attributes.get(a)? {
            Value::Null => None,
            Value::String(x) => Some(x.clone()),
            other => Some(other.to_string()),
        },
    }
}

/// The state or attribute as a number, if it is one (`unavailable` / `unknown` aren't).
pub fn number_of(s: &State, attribute: Option<&str>) -> Option<f64> {
    match attribute {
        None => s.state.trim().parse().ok(),
        Some(a) => match s.attributes.get(a)? {
            Value::Number(n) => n.as_f64(),
            Value::String(x) => x.trim().parse().ok(),
            _ => None,
        },
    }
    .filter(|x: &f64| x.is_finite())
}

pub fn in_range(v: f64, above: Option<f64>, below: Option<f64>) -> bool {
    above.is_none_or(|a| v > a) && below.is_none_or(|b| v < b)
}

fn coord(s: &State, k: &str) -> Option<f64> {
    number_of(s, Some(k))
}

/// Meters between two points (haversine).
pub fn distance_m(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = (lat2 - lat1).to_radians();
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * a.sqrt().asin()
}

/// Is a person or tracker in this zone? With coordinates: within the zone's radius (allowing
/// for the reading's `gps_accuracy`). Without: its state names the zone (`home` for zone.home,
/// otherwise the zone's name).
pub fn in_zone(s: &State, zone_id: &str, zone: Option<&State>) -> bool {
    if matches!(s.state.as_str(), "unknown" | "unavailable") {
        return false;
    }
    if let Some(ids) = s.attributes.get("in_zones").and_then(Value::as_array) {
        return ids.iter().any(|id| id.as_str() == Some(zone_id));
    }
    if let (Some(lat), Some(lon)) = (coord(s, "latitude"), coord(s, "longitude")) {
        let Some(z) = zone else { return false };
        let (Some(zlat), Some(zlon)) = (coord(z, "latitude"), coord(z, "longitude")) else { return false };
        let radius = coord(z, "radius").unwrap_or(100.0);
        let accuracy = coord(s, "gps_accuracy").unwrap_or(0.0).max(0.0);
        return distance_m(lat, lon, zlat, zlon) - radius < accuracy;
    }
    let st = s.state.trim();
    if zone_id == "zone.home" {
        return st.eq_ignore_ascii_case("home");
    }
    let object = zone_id.strip_prefix("zone.").unwrap_or(zone_id);
    let name = zone.and_then(|z| z.attributes.get("friendly_name")).and_then(Value::as_str);
    st.eq_ignore_ascii_case(object) || name.is_some_and(|n| st.eq_ignore_ascii_case(n))
}

/// Local time of day of `t`.
fn local(w: &World<'_>, t: DateTime<Utc>) -> DateTime<Tz> {
    t.with_timezone(&w.tz)
}

fn sun_at(w: &World<'_>, e: SunEvent, offset: i64) -> Option<DateTime<Utc>> {
    sun::event_today(w.now, &w.tz, w.latitude, w.longitude, e).map(|t| t + chrono::Duration::seconds(offset))
}

/// Evaluate `c`, recording what it found (when `steps` is given) at `path`.
pub fn check(c: &Condition, w: &World<'_>, path: &str, steps: &mut Option<&mut Vec<Step>>) -> bool {
    let (ok, detail) = check_inner(c, w, path, steps);
    if let Some(s) = steps.as_deref_mut() {
        s.push(Step::condition(path, ok, detail));
    }
    ok
}

/// All of `cs` (true when empty); stops at the first false one, like HA.
pub fn all(cs: &[Condition], w: &World<'_>, path: &str, steps: &mut Option<&mut Vec<Step>>) -> bool {
    cs.iter().enumerate().all(|(i, c)| check(c, w, &format!("{path}/{i}"), steps))
}

fn check_inner(c: &Condition, w: &World<'_>, path: &str, steps: &mut Option<&mut Vec<Step>>) -> (bool, Value) {
    match c {
        Condition::State { entity_ids, attribute, states, r#for } => {
            let mut seen = serde_json::Map::new();
            let ok = entity_ids.iter().all(|e| {
                let Some(s) = w.get(e) else {
                    seen.insert(e.clone(), Value::Null);
                    return false;
                };
                let v = value_of(&s, attribute.as_deref());
                seen.insert(e.clone(), json!(v));
                let matches = v.as_ref().is_some_and(|v| states.iter().any(|x| x == v));
                let long_enough = r#for.is_none_or(|d| {
                    let since = w.now - s.last_changed;
                    since.to_std().is_ok_and(|s| s >= d)
                });
                matches && long_enough
            });
            (ok, json!({"states": seen}))
        }
        Condition::NumericState { entity_ids, attribute, above, below } => {
            let mut seen = serde_json::Map::new();
            let ok = entity_ids.iter().all(|e| {
                let n = w.get(e).and_then(|s| number_of(&s, attribute.as_deref()));
                seen.insert(e.clone(), json!(n));
                n.is_some_and(|n| in_range(n, *above, *below))
            });
            (ok, json!({"values": seen}))
        }
        Condition::Time { after, before, weekdays } => {
            let now = local(w, w.now);
            let t = now.time();
            let day_ok = weekdays.is_empty() || weekdays.contains(&now.weekday());
            let time_ok = match (after, before) {
                (Some(a), Some(b)) if a > b => t >= *a || t < *b,
                (a, b) => a.is_none_or(|a| t >= a) && b.is_none_or(|b| t < b),
            };
            (day_ok && time_ok, json!({"now": now.format("%a %H:%M:%S").to_string()}))
        }
        Condition::Sun { after, before } => {
            let a = after.map(|(e, o)| sun_at(w, e, o));
            let b = before.map(|(e, o)| sun_at(w, e, o));
            // No sunrise or sunset today (polar day / night): that side is false.
            let ok = a.is_none_or(|t| t.is_some_and(|t| w.now > t)) && b.is_none_or(|t| t.is_some_and(|t| w.now < t));
            let show =
                |t: Option<Option<DateTime<Utc>>>| t.flatten().map(|t| local(w, t).format("%H:%M:%S").to_string());
            (ok, json!({"after": show(a), "before": show(b)}))
        }
        Condition::Zone { entity_ids, zones } => {
            let mut seen = serde_json::Map::new();
            let ok = entity_ids.iter().all(|e| {
                let Some(s) = w.get(e) else {
                    seen.insert(e.clone(), Value::Null);
                    return false;
                };
                let found = zones.iter().find(|z| in_zone(&s, z, w.get(z).as_deref()));
                seen.insert(e.clone(), json!({"state": s.state, "in": found}));
                found.is_some()
            });
            (ok, json!({"entities": seen}))
        }
        Condition::Trigger { ids } => {
            let ok = w.trigger_id.is_some_and(|t| ids.iter().any(|i| i == t));
            (ok, json!({"trigger_id": w.trigger_id}))
        }
        Condition::Template(src) => match w.tpl.map(|r| r.truthy(src)) {
            Some(Ok(ok)) => (ok, json!({"template": src})),
            // A template that fails is false, like HA; the trace says why.
            Some(Err(e)) => (false, json!({"template": src, "error": e})),
            None => (false, json!({"template": src, "error": "templates can't be evaluated here"})),
        },
        Condition::And(cs) => (all(cs, w, &format!("{path}/conditions"), steps), Value::Null),
        Condition::Or(cs) => {
            let ok = cs.iter().enumerate().any(|(i, c)| check(c, w, &format!("{path}/conditions/{i}"), steps));
            (ok, Value::Null)
        }
        Condition::Not(cs) => {
            let ok = !cs.iter().enumerate().any(|(i, c)| check(c, w, &format!("{path}/conditions/{i}"), steps));
            (ok, Value::Null)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse;
    use chrono::TimeZone;
    use runewatt_core::{EntityId, EventBus, SetStateOptions};

    fn cond(v: Value) -> Condition {
        let (a, p) = parse(&json!({"id": "t", "alias": "t", "conditions": [v], "actions": [{"event": "x"}]}));
        assert!(p.iter().all(|p| p.severity != crate::Severity::Error), "{p:?}");
        a.unwrap().conditions.remove(0)
    }

    fn world<'a>(sm: &'a StateMachine, ov: &'a HashMap<String, Arc<State>>, now: DateTime<Utc>) -> World<'a> {
        World {
            states: Some(sm),
            overrides: ov,
            now,
            tz: "Europe/Amsterdam".parse().unwrap(),
            latitude: 52.37,
            longitude: 4.90,
            trigger_id: Some("door"),
            tpl: None,
        }
    }

    #[test]
    fn conditions_read_the_house() {
        let sm = StateMachine::new(EventBus::new());
        let set = |e: &str, s: &str, a: Value| {
            sm.set(
                EntityId::new(e).unwrap(),
                s,
                a.as_object().cloned().unwrap_or_default(),
                SetStateOptions::default(),
            )
            .unwrap();
        };
        set("person.ann", "home", json!({}));
        set("sensor.temp", "21.5", json!({"unit": "C"}));
        set("climate.lounge", "heat", json!({"current_temperature": 19}));
        let ov = HashMap::new();
        let now = runewatt_core::time::now();
        let w = world(&sm, &ov, now);
        let mut none = None;
        assert!(check(
            &cond(json!({"condition": "state", "entity_id": "person.ann", "state": "home"})),
            &w,
            "/c",
            &mut none
        ));
        assert!(!check(
            &cond(json!({"condition": "state", "entity_id": "person.ann", "state": "home", "for": "00:10:00"})),
            &w,
            "/c",
            &mut none
        ));
        assert!(check(
            &cond(json!({"condition": "numeric_state", "entity_id": "sensor.temp", "above": 20, "below": 22})),
            &w,
            "/c",
            &mut none
        ));
        assert!(check(
            &cond(
                json!({"condition": "numeric_state", "entity_id": "climate.lounge", "attribute": "current_temperature", "below": 20})
            ),
            &w,
            "/c",
            &mut none
        ));
        assert!(!check(
            &cond(json!({"condition": "state", "entity_id": "light.ghost", "state": "on"})),
            &w,
            "/c",
            &mut none
        ));
        assert!(check(&cond(json!({"condition": "trigger", "id": ["door", "window"]})), &w, "/c", &mut none));
        let mut steps = Vec::new();
        let ok = check(
            &cond(json!({"condition": "or", "conditions": [
                {"condition": "state", "entity_id": "person.ann", "state": "away"},
                {"not": [{"condition": "state", "entity_id": "sensor.temp", "state": "0"}]}
            ]})),
            &w,
            "/conditions/0",
            &mut Some(&mut steps),
        );
        assert!(ok);
        let paths: Vec<_> = steps.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "/conditions/0/conditions/0",
                "/conditions/0/conditions/1/conditions/0",
                "/conditions/0/conditions/1",
                "/conditions/0"
            ]
        );
    }

    #[test]
    fn time_and_sun_use_local_time() {
        let sm = StateMachine::new(EventBus::new());
        let ov = HashMap::new();
        // 23:30 local on Friday 2026-11-27 (CET, UTC+1).
        let now = Utc.with_ymd_and_hms(2026, 11, 27, 22, 30, 0).unwrap();
        let w = world(&sm, &ov, now);
        let mut none = None;
        assert!(check(&cond(json!({"condition": "time", "after": "22:00", "before": "06:00"})), &w, "/c", &mut none));
        assert!(!check(&cond(json!({"condition": "time", "after": "06:00", "before": "22:00"})), &w, "/c", &mut none));
        assert!(check(&cond(json!({"condition": "time", "weekday": "fri"})), &w, "/c", &mut none));
        assert!(!check(&cond(json!({"condition": "time", "weekday": ["sat", "sun"]})), &w, "/c", &mut none));
        assert!(check(&cond(json!({"condition": "sun", "after": "sunset"})), &w, "/c", &mut none));
        assert!(!check(
            &cond(json!({"condition": "sun", "before": "sunset", "before_offset": "01:00:00"})),
            &w,
            "/c",
            &mut none
        ));
        // Midday.
        let w = world(&sm, &ov, Utc.with_ymd_and_hms(2026, 11, 27, 11, 0, 0).unwrap());
        assert!(check(&cond(json!({"condition": "sun", "after": "sunrise", "before": "sunset"})), &w, "/c", &mut none));
    }

    #[test]
    fn zones_by_distance_or_by_name() {
        let sm = StateMachine::new(EventBus::new());
        let set = |e: &str, s: &str, a: Value| {
            sm.set(
                EntityId::new(e).unwrap(),
                s,
                a.as_object().cloned().unwrap_or_default(),
                SetStateOptions::default(),
            )
            .unwrap();
        };
        set("zone.home", "1", json!({"latitude": 52.3700, "longitude": 4.9000, "radius": 100}));
        set(
            "zone.work",
            "0",
            json!({"latitude": 52.4000, "longitude": 4.9500, "radius": 200, "friendly_name": "Office"}),
        );
        // ~80 m from home.
        set(
            "device_tracker.ann_phone",
            "not_home",
            json!({"latitude": 52.3707, "longitude": 4.9002, "gps_accuracy": 10}),
        );
        // ~300 m from home, but the reading is only good to 250 m.
        set(
            "device_tracker.bob_phone",
            "not_home",
            json!({"latitude": 52.3727, "longitude": 4.9000, "gps_accuracy": 250}),
        );
        set("person.cat", "Office", json!({}));
        set("person.dan", "home", json!({}));
        let ov = HashMap::new();
        let w = world(&sm, &ov, runewatt_core::time::now());
        let mut none = None;
        let z = |e: &str, zone: Value| cond(json!({"condition": "zone", "entity_id": e, "zone": zone}));
        assert!(check(&z("device_tracker.ann_phone", json!("zone.home")), &w, "/c", &mut none));
        assert!(check(&z("device_tracker.bob_phone", json!("zone.home")), &w, "/c", &mut none));
        assert!(!check(&z("device_tracker.ann_phone", json!("zone.work")), &w, "/c", &mut none));
        assert!(check(&z("person.cat", json!(["zone.home", "zone.work"])), &w, "/c", &mut none), "by the zone's name");
        assert!(check(&z("person.dan", json!("zone.home")), &w, "/c", &mut none));
        assert!(!check(&z("person.dan", json!("zone.work")), &w, "/c", &mut none));
        assert!((distance_m(52.37, 4.90, 52.38, 4.90) - 1112.0).abs() < 5.0);
        // A device condition is a state condition on the device's entity.
        set("light.porch", "on", json!({}));
        assert!(check(
            &cond(
                json!({"condition": "device", "device_id": "d1", "domain": "light", "entity_id": "light.porch", "type": "is_on"})
            ),
            &w,
            "/c",
            &mut none
        ));
    }
}
