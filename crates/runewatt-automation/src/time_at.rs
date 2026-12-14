//! Time triggers that take their moment from an entity: `at: input_datetime.wake_up`, or
//! `at: {entity_id: sensor.phone_next_alarm, offset: "-00:30:00"}`.
//!
//! * A date and time helper with only a time fires every day at that time; with a date and a
//!   time, once at that moment; with only a date, once at midnight that day.
//! * A sensor whose `device_class` is `timestamp` fires once at the moment it holds.
//!
//! The offset moves the moment either way. An entity that's unavailable or unknown, or
//! doesn't hold a time, fires nothing. A moment that was already past when the entity got it
//! doesn't fire either, so setting a time in the past (or a sensor that reports when something
//! last happened) never sets the trigger off.
//!
//! The engine's clock task sleeps until the next due moment ([`next_after`]), and plans again
//! whenever one of these entities changes.

use crate::model::Offset;
use crate::triggers::Look;
use chrono::{DateTime, Duration as Cd, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use runewatt_core::State;
use serde_json::{Map, Value};

/// The domains whose entities can give a time trigger its moment.
pub const DOMAINS: [&str; 2] = ["input_datetime", "sensor"];

/// An entity named in a time trigger's `at`.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeEntity {
    pub entity_id: String,
    /// Seconds added to the entity's moment (negative: earlier).
    pub offset: Offset,
}

/// Read one `at` entry that names an entity: `"input_datetime.x"` or `{entity_id, offset}`.
/// `None` when it doesn't try to (a plain time, or something else).
pub fn parse(v: &Value) -> Option<Result<TimeEntity, String>> {
    let (id, offset) = match v {
        Value::String(s) if s.contains('.') && !s.contains(':') => (s.trim(), 0),
        Value::Object(m) => {
            if let Some(k) = m.keys().find(|k| *k != "entity_id" && *k != "offset") {
                return Some(Err(format!("unknown key {k:?}; an entity time takes entity_id and offset")));
            }
            let Some(id) = m.get("entity_id").and_then(Value::as_str) else {
                return Some(Err("entity_id is required, e.g. input_datetime.wake_up".into()));
            };
            let offset = match m.get("offset").map(crate::model::offset).transpose() {
                Ok(o) => o.unwrap_or(0),
                Err(e) => return Some(Err(format!("offset: {e}"))),
            };
            (id.trim(), offset)
        }
        _ => return None,
    };
    if runewatt_core::EntityId::new(id).is_err() {
        return Some(Err(format!("{id:?} isn't an entity id")));
    }
    if !DOMAINS.iter().any(|d| id.split_once('.').is_some_and(|(x, _)| x == *d)) {
        return Some(Err(format!("{id} can't give a time: name an input_datetime or a timestamp sensor")));
    }
    Some(Ok(TimeEntity { entity_id: id.to_owned(), offset }))
}

/// When an entity's state says to fire.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Moment {
    Daily(NaiveTime),
    Once(DateTime<Utc>),
}

fn local(tz: &Tz, at: NaiveDateTime) -> Option<DateTime<Utc>> {
    tz.from_local_datetime(&at).earliest().map(|x| x.with_timezone(&Utc))
}

fn moment(s: &State, tz: &Tz) -> Option<Moment> {
    let v = s.state.trim();
    if v.is_empty() || v == "unknown" || v == "unavailable" {
        return None;
    }
    match s.entity_id.domain() {
        "input_datetime" => {
            let flag = |k: &str| s.attributes.get(k).and_then(Value::as_bool);
            let (has_date, has_time) = (flag("has_date"), flag("has_time"));
            if let Ok(at) = NaiveDateTime::parse_from_str(v, "%Y-%m-%d %H:%M:%S") {
                return match (has_date, has_time) {
                    (_, Some(false)) => local(tz, at.date().and_time(NaiveTime::MIN)).map(Moment::Once),
                    (Some(false), _) => Some(Moment::Daily(at.time())),
                    _ => local(tz, at).map(Moment::Once),
                };
            }
            if let Ok(t) = NaiveTime::parse_from_str(v, "%H:%M:%S") {
                return Some(Moment::Daily(t));
            }
            let d = NaiveDate::parse_from_str(v, "%Y-%m-%d").ok()?;
            local(tz, d.and_time(NaiveTime::MIN)).map(Moment::Once)
        }
        "sensor" => {
            if s.attributes.get("device_class").and_then(Value::as_str) != Some("timestamp") {
                return None;
            }
            if let Ok(at) = DateTime::parse_from_rfc3339(v) {
                return Some(Moment::Once(at.with_timezone(&Utc)));
            }
            // A timestamp without its offset is in the home's time zone.
            ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"]
                .iter()
                .find_map(|f| NaiveDateTime::parse_from_str(v, f).ok())
                .and_then(|at| local(tz, at))
                .map(Moment::Once)
        }
        _ => None,
    }
}

/// The first moment after `after` at which `e` fires, given its entity's state `s`.
pub fn next_after(e: &TimeEntity, s: &State, tz: &Tz, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let off = Cd::seconds(e.offset);
    // Only moments from when the entity got its value on.
    let ok = |x: &DateTime<Utc>| *x > after && *x >= s.last_changed;
    match moment(s, tz)? {
        Moment::Once(at) => at.checked_add_signed(off).filter(ok),
        Moment::Daily(t) => {
            let base = after.checked_sub_signed(off)?.with_timezone(tz).date_naive();
            let mut day = base.pred_opt()?;
            let mut best = None;
            for _ in 0..4 {
                if let Some(x) = local(tz, day.and_time(t))
                    && let Some(x) = x.checked_add_signed(off).filter(ok)
                {
                    best = Some(best.map_or(x, |b: DateTime<Utc>| b.min(x)));
                }
                day = day.succ_opt()?;
            }
            best
        }
    }
}

/// Did one of `entities` come due in (`last`, `now`]? Returns the description and the
/// `trigger` variables the run gets.
pub fn hit(
    entities: &[TimeEntity],
    look: Look<'_>,
    last: DateTime<Utc>,
    now: DateTime<Utc>,
    tz: &Tz,
) -> Option<(String, Map<String, Value>)> {
    entities.iter().find_map(|e| {
        let s = look(&e.entity_id)?;
        next_after(e, &s, tz, last).filter(|x| *x <= now)?;
        let mut vars = Map::new();
        vars.insert("entity_id".into(), Value::String(e.entity_id.clone()));
        let offset = if e.offset != 0 { format!(" {:+}s", e.offset) } else { String::new() };
        Some((format!("time set in {}{offset}", e.entity_id), vars))
    })
}

/// The soonest moment after `now` at which one of `entities` fires.
pub fn due(entities: &[TimeEntity], look: Look<'_>, now: DateTime<Utc>, tz: &Tz) -> Option<DateTime<Utc>> {
    entities.iter().filter_map(|e| next_after(e, look(&e.entity_id)?.as_ref(), tz, now)).min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_core::EntityId;
    use serde_json::json;
    use std::sync::Arc;

    fn state(id: &str, v: &str, attrs: Value, changed: DateTime<Utc>) -> State {
        State {
            entity_id: EntityId::new(id).unwrap(),
            state: v.to_owned(),
            attributes: attrs.as_object().cloned().unwrap_or_default(),
            last_changed: changed,
            last_reported: changed,
            last_updated: changed,
            context: runewatt_core::Context::default(),
        }
    }

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn te(id: &str, offset: Offset) -> TimeEntity {
        TimeEntity { entity_id: id.into(), offset }
    }

    const TZ: Tz = chrono_tz::Europe::Amsterdam;

    #[test]
    fn parses_ids_and_dicts() {
        assert_eq!(parse(&json!("input_datetime.wake")).unwrap().unwrap(), te("input_datetime.wake", 0));
        assert_eq!(
            parse(&json!({"entity_id": "sensor.alarm", "offset": "-00:30:00"})).unwrap().unwrap(),
            te("sensor.alarm", -1800)
        );
        assert_eq!(parse(&json!("22:00")), None);
        assert_eq!(parse(&json!(5)), None);
        assert!(parse(&json!("light.kitchen")).unwrap().unwrap_err().contains("input_datetime"));
        assert!(parse(&json!({"offset": 5})).unwrap().is_err());
        assert!(parse(&json!({"entity_id": "sensor.a", "after": 5})).unwrap().is_err());
        assert!(parse(&json!({"entity_id": "sensor.a", "offset": "soon"})).unwrap().is_err());
    }

    #[test]
    fn a_time_only_helper_fires_every_day() {
        let set = utc("2026-12-01T08:00:00Z");
        let s = state("input_datetime.wake", "07:30:00", json!({"has_date": false, "has_time": true}), set);
        // 07:30 in Amsterdam is 06:30 UTC in winter.
        let e = te("input_datetime.wake", 0);
        assert_eq!(next_after(&e, &s, &TZ, utc("2026-12-10T05:00:00Z")), Some(utc("2026-12-10T06:30:00Z")));
        assert_eq!(next_after(&e, &s, &TZ, utc("2026-12-10T06:30:00Z")), Some(utc("2026-12-11T06:30:00Z")));
        // Set after today's moment: tomorrow is the first.
        let late = state("input_datetime.wake", "07:30:00", json!({}), utc("2026-12-10T07:00:00Z"));
        assert_eq!(next_after(&e, &late, &TZ, utc("2026-12-10T05:00:00Z")), Some(utc("2026-12-11T06:30:00Z")));
        // An offset counts from each day's time.
        let early = te("input_datetime.wake", -3600);
        assert_eq!(next_after(&early, &s, &TZ, utc("2026-12-10T05:00:00Z")), Some(utc("2026-12-10T05:30:00Z")));
    }

    #[test]
    fn a_date_and_time_fires_once() {
        let set = utc("2026-12-01T08:00:00Z");
        let e = te("input_datetime.party", 0);
        let s = state("input_datetime.party", "2026-12-24 18:00:00", json!({"has_date": true, "has_time": true}), set);
        assert_eq!(next_after(&e, &s, &TZ, set), Some(utc("2026-12-24T17:00:00Z")));
        assert_eq!(next_after(&e, &s, &TZ, utc("2026-12-24T17:00:00Z")), None);
        // Date only: midnight that day.
        let d = state("input_datetime.party", "2026-12-24", json!({"has_date": true, "has_time": false}), set);
        assert_eq!(next_after(&e, &d, &TZ, set), Some(utc("2026-12-23T23:00:00Z")));
        // A moment already past when it was set doesn't fire.
        let past = state("input_datetime.party", "2026-11-24 18:00:00", json!({}), set);
        assert_eq!(next_after(&e, &past, &TZ, utc("2026-11-01T00:00:00Z")), None);
    }

    #[test]
    fn a_timestamp_sensor_fires_at_its_moment() {
        let set = utc("2026-12-10T22:00:00Z");
        let e = te("sensor.next_alarm", -1800);
        let s = state("sensor.next_alarm", "2026-12-11T06:45:00+00:00", json!({"device_class": "timestamp"}), set);
        assert_eq!(next_after(&e, &s, &TZ, set), Some(utc("2026-12-11T06:15:00Z")));
        // Not a timestamp sensor, or nothing known: nothing fires.
        let plain = state("sensor.next_alarm", "2026-12-11T06:45:00+00:00", json!({}), set);
        assert_eq!(next_after(&e, &plain, &TZ, set), None);
        for v in ["unknown", "unavailable", ""] {
            let s = state("sensor.next_alarm", v, json!({"device_class": "timestamp"}), set);
            assert_eq!(next_after(&e, &s, &TZ, set), None);
        }
        // No offset in the state: the home's time zone.
        let naive = state("sensor.next_alarm", "2026-12-11 07:45:00", json!({"device_class": "timestamp"}), set);
        assert_eq!(next_after(&te("sensor.next_alarm", 0), &naive, &TZ, set), Some(utc("2026-12-11T06:45:00Z")));
    }

    #[test]
    fn hit_and_due_follow_the_entities() {
        let set = utc("2026-12-10T22:00:00Z");
        let a = Arc::new(state("sensor.alarm", "2026-12-11T06:45:00Z", json!({"device_class": "timestamp"}), set));
        let b = Arc::new(state("input_datetime.wake", "05:00:00", json!({}), set));
        let look = |id: &str| match id {
            "sensor.alarm" => Some(a.clone()),
            "input_datetime.wake" => Some(b.clone()),
            _ => None,
        };
        let es = [te("sensor.alarm", 0), te("input_datetime.wake", 0), te("sensor.gone", 0)];
        // 05:00 in Amsterdam is 04:00 UTC: sooner than the alarm.
        assert_eq!(due(&es, &look, set, &TZ), Some(utc("2026-12-11T04:00:00Z")));
        assert_eq!(due(&es, &look, utc("2026-12-11T04:00:00Z"), &TZ), Some(utc("2026-12-11T06:45:00Z")));
        let (what, vars) = hit(&es, &look, utc("2026-12-11T06:44:59Z"), utc("2026-12-11T06:45:00Z"), &TZ).unwrap();
        assert_eq!(what, "time set in sensor.alarm");
        assert_eq!(vars["entity_id"], json!("sensor.alarm"));
        assert_eq!(hit(&es, &look, utc("2026-12-11T06:45:00Z"), utc("2026-12-11T06:46:00Z"), &TZ), None);
    }
}
