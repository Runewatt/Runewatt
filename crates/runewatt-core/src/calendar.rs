//! Shared calendar range and provider-response contract. Ranges are half-open and bounded;
//! malformed provider data fails the read rather than presenting an incomplete agenda.

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::{Map, Value};

use crate::ServiceError;

pub const MAX_RANGE_DAYS: i64 = 366;
pub const MAX_EVENTS: usize = 10_000;
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct CalendarRange {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

fn invalid(message: &str) -> ServiceError {
    ServiceError::Validation(message.into())
}

/// Resolve local dates/times in the home's timezone. An explicit offset is required for
/// nonexistent or repeated wall times, rather than silently choosing the wrong occurrence.
pub fn instant<T: TimeZone>(value: &str, zone: &T) -> Option<DateTime<Utc>> {
    if value.len() > 64 {
        return None;
    }
    if let Ok(t) = DateTime::parse_from_rfc3339(value) {
        return Some(t.with_timezone(&Utc));
    }
    let local = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(value, f).ok())
        .or_else(|| NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?.and_hms_opt(0, 0, 0))?;
    zone.from_local_datetime(&local).single().map(|t| t.with_timezone(&Utc))
}

impl CalendarRange {
    pub fn new(start: DateTime<Utc>, end: DateTime<Utc>) -> Result<Self, ServiceError> {
        if end <= start || end - start > Duration::days(MAX_RANGE_DAYS) {
            return Err(invalid("Calendar range must be positive and no longer than 366 days"));
        }
        Ok(Self { start, end })
    }

    /// Normalize action data once before splitting a multi-calendar call between providers.
    pub fn from_data<T: TimeZone>(
        data: &Map<String, Value>,
        now: DateTime<Utc>,
        zone: &T,
    ) -> Result<Self, ServiceError> {
        let parse = |v: &Value| {
            v.as_str().and_then(|s| instant(s, zone)).ok_or_else(|| {
                invalid("Invalid calendar timestamp; use an explicit UTC offset for ambiguous local times")
            })
        };
        let start = data.get("start_date_time").map(parse).transpose()?.unwrap_or(now);
        let end = match (data.get("end_date_time"), data.get("duration")) {
            (Some(end), None) => parse(end)?,
            (None, Some(Value::Object(parts))) if !parts.is_empty() => {
                let mut seconds = 0.0;
                for (unit, value) in parts {
                    let scale = match unit.as_str() {
                        "days" => 86_400.0,
                        "hours" => 3_600.0,
                        "minutes" => 60.0,
                        "seconds" => 1.0,
                        "milliseconds" => 0.001,
                        _ => return Err(invalid("Unknown calendar duration unit")),
                    };
                    let n = value
                        .as_f64()
                        .filter(|n| n.is_finite() && *n >= 0.0)
                        .ok_or_else(|| invalid("Calendar duration values must be nonnegative numbers"))?;
                    seconds += n * scale;
                }
                if !seconds.is_finite() || seconds <= 0.0 || seconds > (MAX_RANGE_DAYS * 86_400) as f64 {
                    return Err(invalid("Calendar duration must be positive and no longer than 366 days"));
                }
                start
                    .checked_add_signed(Duration::milliseconds((seconds * 1000.0).round() as i64))
                    .ok_or_else(|| invalid("Calendar end time is out of range"))?
            }
            _ => return Err(invalid("Specify either end_date_time or a duration map")),
        };
        Self::new(start, end)
    }

    pub fn write_data(self, data: &mut Map<String, Value>) {
        data.remove("duration");
        data.insert("start_date_time".into(), Value::String(self.start.to_rfc3339()));
        data.insert("end_date_time".into(), Value::String(self.end.to_rfc3339()));
    }
}

/// Validate, filter overlapping events, and sort chronologically without collapsing distinct
/// events that happen to share a title/time. Date-only end values remain exclusive.
pub fn normalize_events<T: TimeZone>(
    events: &Value,
    range: CalendarRange,
    zone: &T,
) -> Result<Vec<Value>, ServiceError> {
    let bad = || ServiceError::Failed("Calendar provider returned invalid or excessive event data".into());
    let events = events.as_array().filter(|v| v.len() <= MAX_EVENTS).ok_or_else(bad)?;
    let mut result = Vec::new();
    for event in events {
        let mut event = event.as_object().cloned().ok_or_else(bad)?;
        let start_text = event.get("start").and_then(Value::as_str).ok_or_else(bad)?;
        let end_text = event.get("end").and_then(Value::as_str).ok_or_else(bad)?;
        let date_only = start_text.len() == 10;
        if date_only != (end_text.len() == 10) {
            return Err(bad());
        }
        let start = instant(start_text, zone).ok_or_else(bad)?;
        let end = instant(end_text, zone).ok_or_else(bad)?;
        if end < start || (date_only && end == start) {
            return Err(bad());
        }
        if !event.get("summary").is_some_and(Value::is_string)
            || event.values().any(|v| !v.is_null() && !v.is_string())
            || event.values().filter_map(Value::as_str).any(|s| s.len() > 65_536)
        {
            return Err(bad());
        }
        if !date_only {
            event.insert("start".into(), Value::String(start.to_rfc3339()));
            event.insert("end".into(), Value::String(end.to_rfc3339()));
        }
        if start < range.end && (end > range.start || (start == end && start >= range.start)) {
            result.push((start, Value::Object(event)));
        }
    }
    result.sort_by_key(|(start, _)| *start);
    Ok(result.into_iter().map(|(_, event)| event).collect())
}

/// HA REST uses date/dateTime objects; action responses use plain ISO strings.
pub fn rest_event(mut event: Value) -> Value {
    for key in ["start", "end"] {
        if let Some(value) = event.get(key).and_then(Value::as_str) {
            event[key] = if value.len() == 10 {
                serde_json::json!({"date": value})
            } else {
                serde_json::json!({"dateTime": value})
            };
        }
    }
    event
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn calendar_ranges_and_duration_are_bounded() {
        let now = instant("2026-03-01T00:00:00Z", &Utc).unwrap();
        let data = json!({"duration":{"hours":24,"minutes":30}});
        let range = CalendarRange::from_data(data.as_object().unwrap(), now, &Utc).unwrap();
        assert_eq!(range.end - range.start, Duration::minutes(1470));
        for data in [
            json!({}),
            json!({"duration":{}}),
            json!({"duration":{"days":367}}),
            json!({"duration":{"hours":-1}}),
            json!({"duration":{"hours":"24"}}),
            json!({"duration":{"hours":24},"end_date_time":"2026-03-02"}),
            json!({"end_date_time":"2026-02-01"}),
            json!({"duration":{"weeks":1}}),
        ] {
            assert!(CalendarRange::from_data(data.as_object().unwrap(), now, &Utc).is_err(), "{data}");
        }
    }

    #[test]
    fn calendar_overlap_offsets_all_day_and_duplicates() {
        let range =
            CalendarRange::new(instant("2026-03-02", &Utc).unwrap(), instant("2026-03-03", &Utc).unwrap()).unwrap();
        let events = json!([
            {"summary":"Meeting","start":"2026-03-02T09:00:00-05:00","end":"2026-03-02T10:00:00-05:00","uid":"one"},
            {"summary":"Excluded","start":"2026-03-01","end":"2026-03-02"},
            {"summary":"All day","start":"2026-03-02","end":"2026-03-03"},
            {"summary":"Meeting","start":"2026-03-02T14:00:00Z","end":"2026-03-02T15:00:00Z","uid":"two"},
            {"summary":"Excluded","start":"2026-03-03","end":"2026-03-04"}
        ]);
        let events = normalize_events(&events, range, &Utc).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(rest_event(events[0].clone())["end"]["date"], "2026-03-03");
        assert_eq!(events[1]["start"], "2026-03-02T14:00:00+00:00");
        assert_eq!(events[2]["uid"], "two");
        assert!(
            normalize_events(
                &json!([{"summary":"bad","start":"2026-03-02","end":"2026-03-02T12:00:00Z"}]),
                range,
                &Utc
            )
            .is_err()
        );
    }
}
