//! What a helper holds after its settings change (`<kind>/update`, or its entity moving).
//!
//! The value stays when it still fits. Otherwise it's brought into line where there's an obvious
//! way to: a number or a count is clamped to its new range (as HA does), and a date and time
//! that now holds only one part keeps that part (gaining today's date, or midnight, if it now
//! holds both). Anything else (an option that was taken away, text that's now too long) starts
//! over from `initial` or the kind's default ([`super::start_value`]).

use super::{Item, dt_mode, dt_state, int, num, number, valid_value};
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use chrono_tz::Tz;

/// The value `v` becomes under the helper's (new) settings, or `None` to start over.
pub(super) fn refit(domain: &str, item: &Item, v: &str, tz: Tz, now: DateTime<Utc>) -> Option<String> {
    match domain {
        "counter" => {
            if let Ok(x) = v.parse::<i64>() {
                let lo = int(item, "minimum").unwrap_or(i64::MIN);
                let hi = int(item, "maximum").unwrap_or(i64::MAX);
                return Some(x.max(lo).min(hi).to_string());
            }
        }
        "input_number" => {
            if let Ok(x) = v.parse::<f64>()
                && x.is_finite()
            {
                let (lo, hi) = (num(item, "min").unwrap_or(0.0), num(item, "max").unwrap_or(100.0));
                return (lo <= hi).then(|| number(x.clamp(lo, hi)));
            }
        }
        "input_datetime" => {
            if let Some((d, t)) = any_dt(v) {
                let (has_d, has_t) = dt_mode(item);
                let today = || now.with_timezone(&tz).date_naive();
                let date = has_d.then(|| d.unwrap_or_else(today));
                let time = has_t.then(|| t.unwrap_or(NaiveTime::MIN));
                return Some(dt_state(date, time));
            }
        }
        _ => {}
    }
    valid_value(domain, item, v).then(|| v.to_owned())
}

/// An `input_datetime`'s state in any of its three shapes, whatever the helper holds now.
fn any_dt(v: &str) -> Option<(Option<NaiveDate>, Option<NaiveTime>)> {
    let v = v.trim();
    if let Ok(x) = NaiveDateTime::parse_from_str(v, "%Y-%m-%d %H:%M:%S") {
        return Some((Some(x.date()), Some(x.time())));
    }
    if let Ok(d) = NaiveDate::parse_from_str(v, "%Y-%m-%d") {
        return Some((Some(d), None));
    }
    NaiveTime::parse_from_str(v, "%H:%M:%S").ok().map(|t| (None, Some(t)))
}

#[cfg(test)]
mod tests {
    use super::super::{normalize, start_value};
    use super::*;
    use chrono::TimeZone;
    use serde_json::{Value, json};

    fn item(domain: &str, v: Value) -> Item {
        normalize(domain, v.as_object().unwrap().clone()).unwrap()
    }

    /// What a helper shows after an edit: the refitted value, else where it starts over.
    fn after(domain: &str, settings: Value, v: &str) -> String {
        let i = item(domain, settings);
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 12, 0, 0).unwrap();
        refit(domain, &i, v, Tz::UTC, now).unwrap_or_else(|| start_value(domain, &i, None))
    }

    #[test]
    fn numbers_and_counts_are_clamped_to_their_new_range() {
        let n = json!({"name": "N", "min": 10, "max": 20});
        assert_eq!(after("input_number", n.clone(), "25.0"), "20.0");
        assert_eq!(after("input_number", n.clone(), "3"), "10.0");
        assert_eq!(after("input_number", n, "15.5"), "15.5", "a value that fits stays");
        let c = json!({"name": "C", "minimum": 0, "maximum": 5});
        assert_eq!(after("counter", c.clone(), "9"), "5");
        assert_eq!(after("counter", c, "-2"), "0");
    }

    #[test]
    fn a_removed_option_falls_back_to_initial_then_the_first() {
        let s = json!({"name": "S", "options": ["home", "away"]});
        assert_eq!(after("input_select", s.clone(), "away"), "away");
        assert_eq!(after("input_select", s, "night"), "home");
        let s = json!({"name": "S", "options": ["home", "away"], "initial": "away"});
        assert_eq!(after("input_select", s, "night"), "away");
    }

    #[test]
    fn a_date_and_time_keeps_the_parts_it_still_holds() {
        let time = json!({"name": "D", "has_date": false, "has_time": true});
        assert_eq!(after("input_datetime", time, "2026-12-24 07:30:00"), "07:30:00");
        let date = json!({"name": "D", "has_date": true, "has_time": false});
        assert_eq!(after("input_datetime", date, "2026-12-24 07:30:00"), "2026-12-24");
        let both = json!({"name": "D", "has_date": true, "has_time": true});
        assert_eq!(after("input_datetime", both.clone(), "07:30:00"), "2026-12-14 07:30:00", "today, at its time");
        assert_eq!(after("input_datetime", both, "2026-12-24"), "2026-12-24 00:00:00");
    }

    #[test]
    fn text_that_no_longer_fits_starts_over() {
        let t = json!({"name": "T", "max": 3});
        assert_eq!(after("input_text", t.clone(), "abc"), "abc");
        assert_eq!(after("input_text", t, "abcdef"), "unknown");
        let t = json!({"name": "T", "max": 3, "initial": "hi"});
        assert_eq!(after("input_text", t, "abcdef"), "hi");
    }
}
