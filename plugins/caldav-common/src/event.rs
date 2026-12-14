//! The event model shared by calendar providers: what `calendar.get_events` answers with and
//! what a calendar entity previews (docs/calendars.md, "Provider contract").
use crate::bad;
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use runewatt_plugin_sdk::prelude::*;
use serde::{Deserialize, Serialize};

/// Most events one calendar read may return; more asks for a shorter range.
pub const MAX_EVENTS: usize = 2000;
/// Largest `calendar.get_events` answer one provider sends.
pub const MAX_RESPONSE: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub summary: String,
    pub start: String,
    pub end: String,
    pub uid: String,
    pub recurrence_id: String,
    pub description: String,
    pub location: String,
    pub time_zone: String,
    /// `"transparent"` for events that don't block time (TRANSP:TRANSPARENT); left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transparency: Option<String>,
}

impl Event {
    pub fn start_at(&self, zone: Tz) -> Option<DateTime<Utc>> {
        timestamp(&self.start, zone)
    }
    pub fn end_at(&self, zone: Tz) -> Option<DateTime<Utc>> {
        timestamp(&self.end, zone)
    }
    pub fn all_day(&self) -> bool {
        self.start.len() == 10
    }

    /// A calendar entity's attributes for this, its next or current event. Previews are
    /// compact; `calendar.get_events` returns the full text.
    pub fn preview(&self, attrs: &mut Value) {
        attrs["message"] = json!(self.summary.chars().take(500).collect::<String>());
        attrs["start_time"] = json!(self.start);
        attrs["end_time"] = json!(self.end);
        attrs["all_day"] = json!(self.all_day());
        attrs["uid"] = json!(self.uid);
        attrs["recurrence_id"] = json!(self.recurrence_id);
        attrs["description"] = json!(self.description.chars().take(1000).collect::<String>());
        attrs["location"] = json!(self.location.chars().take(500).collect::<String>());
    }
}

/// An RFC 3339 instant, or a `YYYY-MM-DD` date's midnight in `zone`.
pub fn timestamp(value: &str, zone: Tz) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value).ok().map(|t| t.with_timezone(&Utc)).or_else(|| {
        let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?.and_hms_opt(0, 0, 0)?;
        zone.from_local_datetime(&date).earliest().map(|t| t.with_timezone(&Utc))
    })
}

/// Does an event from `start` to `end` belong to a read of `range_start..range_end`? The read
/// API's rule: overlapping events, and zero-length ones that start inside the range.
pub fn in_range(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    range_start: DateTime<Utc>,
    range_end: DateTime<Utc>,
) -> bool {
    start < range_end && (end > range_start || (end == start && start >= range_start))
}

/// An RFC 5545 duration (`P1D`, `PT1H30M`, `P2W`) of at most 366 days. Months and years
/// aren't durations in iCalendar.
pub fn duration(value: &str) -> Result<Duration> {
    let mut seconds = 0i64;
    let mut n = String::new();
    let mut time = false;
    let mut last = 0;
    let mut seen = false;
    for c in value.strip_prefix('P').ok_or_else(bad)?.chars() {
        if c == 'T' && !time && n.is_empty() {
            time = true;
            continue;
        }
        if c.is_ascii_digit() {
            n.push(c);
            if n.len() > 8 {
                return Err(bad());
            }
            continue;
        }
        let (order, scale) = match (c, time) {
            ('W', false) => (1, 604800),
            ('D', false) => (2, 86400),
            ('H', true) => (3, 3600),
            ('M', true) => (4, 60),
            ('S', true) => (5, 1),
            _ => return Err(bad()),
        };
        if order <= last || last == 1 {
            return Err(bad());
        }
        last = order;
        seconds += n.parse::<i64>().map_err(|_| bad())? * scale;
        n.clear();
        seen = true;
    }
    if !seen || !n.is_empty() || value.ends_with('T') || seconds > 366 * 86400 {
        return Err(bad());
    }
    Ok(Duration::seconds(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_ranges() {
        assert_eq!(duration("PT1H30M").unwrap(), Duration::minutes(90));
        assert_eq!(duration("P1W").unwrap(), Duration::days(7));
        assert_eq!(duration("P1DT2H").unwrap(), Duration::hours(26));
        for bad in ["P", "PT", "P1M", "1D", "P1H", "PT1D", "P1W2D", "P400D", "P1DT"] {
            assert!(duration(bad).is_err(), "{bad}");
        }
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let (a, b) = (at("2026-01-01T00:00:00Z"), at("2026-01-02T00:00:00Z"));
        assert!(in_range(a, b, a, b));
        assert!(!in_range(b, b + Duration::hours(1), a, b), "starts at the range end");
        assert!(!in_range(a - Duration::hours(1), a, a, b), "ends at the range start");
        assert!(in_range(a, a, a, b), "zero length at the range start");
        assert_eq!(timestamp("2026-01-02", chrono_tz::America::New_York), Some(at("2026-01-02T05:00:00Z")));
    }
}
