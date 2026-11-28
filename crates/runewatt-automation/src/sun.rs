//! Sunrise and sunset (the NOAA / Wikipedia "sunrise equation"; good to a minute or two away from
//! the poles, which is what `sun` triggers and conditions need).

use crate::model::SunEvent;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};

const J2000: f64 = 2_451_545.0;
const UNIX_EPOCH_JD: f64 = 2_440_587.5;

/// When `event` happens on the local calendar date `date` at (`lat`, `lon`) (degrees, east
/// positive). `None` in polar day or night.
pub fn event_on(date: NaiveDate, lat: f64, lon: f64, event: SunEvent) -> Option<DateTime<Utc>> {
    let days_since_unix = date.signed_duration_since(NaiveDate::from_ymd_opt(1970, 1, 1)?).num_days() as f64;
    // Julian day number of this date's UTC noon, counted from J2000.
    let n = (days_since_unix + UNIX_EPOCH_JD + 0.5 - J2000).round();
    // Mean solar noon at this longitude.
    let j_star = n + 0.0009 - lon / 360.0;
    let m = (357.5291 + 0.985_600_28 * j_star).rem_euclid(360.0);
    let mr = m.to_radians();
    let c = 1.9148 * mr.sin() + 0.0200 * (2.0 * mr).sin() + 0.0003 * (3.0 * mr).sin();
    let lambda = (m + c + 180.0 + 102.9372).rem_euclid(360.0).to_radians();
    let transit = J2000 + j_star + 0.0053 * mr.sin() - 0.0069 * (2.0 * lambda).sin();
    let decl = (lambda.sin() * 23.4397_f64.to_radians().sin()).asin();
    let phi = lat.to_radians();
    let cos_w = ((-0.833_f64).to_radians().sin() - phi.sin() * decl.sin()) / (phi.cos() * decl.cos());
    if !(-1.0..=1.0).contains(&cos_w) {
        return None;
    }
    let w = cos_w.acos().to_degrees();
    let jd = match event {
        SunEvent::Sunrise => transit - w / 360.0,
        SunEvent::Sunset => transit + w / 360.0,
    };
    let secs = (jd - UNIX_EPOCH_JD) * 86_400.0;
    Utc.timestamp_opt(secs.floor() as i64, 0).single()
}

/// [`event_on`] for the local date `now` falls on in `tz`.
pub fn event_today<Tz: TimeZone>(
    now: DateTime<Utc>,
    tz: &Tz,
    lat: f64,
    lon: f64,
    event: SunEvent,
) -> Option<DateTime<Utc>> {
    event_on(now.with_timezone(tz).date_naive(), lat, lon, event)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: DateTime<Utc>, h: u32, m: u32) {
        let want = a.date_naive().and_hms_opt(h, m, 0).unwrap().and_utc();
        let diff = (a - want).num_seconds().abs();
        assert!(diff <= 300, "{a} is {diff}s from {want}");
    }

    #[test]
    fn amsterdam_midsummer() {
        let d = NaiveDate::from_ymd_opt(2026, 6, 21).unwrap();
        // 05:18 and 22:06 CEST.
        near(event_on(d, 52.37, 4.90, SunEvent::Sunrise).unwrap(), 3, 18);
        near(event_on(d, 52.37, 4.90, SunEvent::Sunset).unwrap(), 20, 6);
    }

    #[test]
    fn west_of_greenwich_and_southern_hemisphere() {
        // San Francisco, 2026-12-21: 07:21 and 16:54 PST.
        let d = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let rise = event_on(d, 37.77, -122.42, SunEvent::Sunrise).unwrap();
        assert_eq!(rise.date_naive(), d);
        near(rise, 15, 21);
        let set = event_on(d, 37.77, -122.42, SunEvent::Sunset).unwrap();
        assert_eq!(
            set.date_naive(),
            NaiveDate::from_ymd_opt(2026, 12, 22).unwrap(),
            "16:54 PST is 00:54 UTC the next day"
        );
        near(set, 0, 54);
        // Sydney, 2026-12-21: 05:41 and 20:05 AEDT (UTC+11).
        let rise = event_on(d, -33.87, 151.21, SunEvent::Sunrise).unwrap();
        assert_eq!(rise.date_naive(), NaiveDate::from_ymd_opt(2026, 12, 20).unwrap());
        near(rise, 18, 41);
    }

    #[test]
    fn polar_day_has_no_sunset() {
        let d = NaiveDate::from_ymd_opt(2026, 6, 21).unwrap();
        assert!(event_on(d, 78.22, 15.65, SunEvent::Sunset).is_none());
    }
}
