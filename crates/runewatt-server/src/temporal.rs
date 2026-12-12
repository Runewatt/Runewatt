//! Resolve service wall times in the home's timezone before contacting integrations.
use chrono::{DateTime, Datelike, NaiveDateTime, SecondsFormat, TimeZone, Timelike};
pub(crate) fn datetime(text: &str, timezone: &str) -> Result<String, String> {
    if text.len() > 64 {
        return Err("Date/time value is too long".into());
    }
    let value = if let Ok(value) = DateTime::parse_from_rfc3339(text) {
        value
    } else {
        let zone = timezone.parse::<chrono_tz::Tz>().map_err(|_| "Invalid home timezone")?;
        let wall = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
            .iter()
            .find_map(|f| NaiveDateTime::parse_from_str(text, f).ok())
            .ok_or("Use an ISO date/time")?;
        zone.from_local_datetime(&wall)
            .single()
            .ok_or("This local time is skipped or repeated by daylight saving; specify an explicit UTC offset")?
            .fixed_offset()
    };
    if !(1..=9999).contains(&value.year()) || value.nanosecond() >= 1_000_000_000 || value.nanosecond() % 1000 != 0 {
        return Err("Use a date/time in years 1–9999, without leap seconds, with at most six fractional digits".into());
    }
    Ok(value.to_rfc3339_opts(SecondsFormat::AutoSi, false))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn datetime_uses_home_zone_without_guessing_dst() {
        assert_eq!(
            datetime("2026-07-01T12:34:56.123456", "America/New_York").unwrap(),
            "2026-07-01T12:34:56.123456-04:00"
        );
        assert_eq!(datetime("2026-01-01 12:34", "America/New_York").unwrap(), "2026-01-01T12:34:00-05:00");
        for value in [
            "2026-03-08T02:30",
            "2026-11-01T01:30",
            "2026-02-30T12:00",
            "2026-12-31T23:59:60Z",
            "2026-01-01T12:00:00.1234567Z",
        ] {
            assert!(datetime(value, "America/New_York").is_err(), "{value}");
        }
        assert_eq!(datetime("2026-11-01T01:30:00-05:00", "America/New_York").unwrap(), "2026-11-01T01:30:00-05:00");
    }
}
