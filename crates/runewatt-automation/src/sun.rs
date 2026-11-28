//! Sunrise and sunset (the NOAA / Wikipedia "sunrise equation"; good to a minute or two away from
//! the poles, which is what `sun` triggers and conditions need), twilight, solar noon, and where
//! the sun is in the sky. Worked out here, from the home's latitude and longitude: no service is
//! asked.

use crate::model::SunEvent;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};

const J2000: f64 = 2_451_545.0;
const UNIX_EPOCH_JD: f64 = 2_440_587.5;

/// The altitude of the sun's center at sunrise and sunset: the upper edge on the horizon,
/// allowing for refraction.
pub const HORIZON: f64 = -0.833;
/// Civil twilight: dawn and dusk.
pub const CIVIL_TWILIGHT: f64 = -6.0;

/// When `event` happens on the local calendar date `date` at (`lat`, `lon`) (degrees, east
/// positive). `None` in polar day or night.
pub fn event_on(date: NaiveDate, lat: f64, lon: f64, event: SunEvent) -> Option<DateTime<Utc>> {
    crossing_on(date, lat, lon, HORIZON, event == SunEvent::Sunrise)
}

/// Solar noon on `date` at longitude `lon`, and the sun's declination then (radians).
fn transit_on(date: NaiveDate, lon: f64) -> Option<(f64, f64)> {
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
    Some((transit, decl))
}

fn from_jd(jd: f64) -> Option<DateTime<Utc>> {
    let secs = (jd - UNIX_EPOCH_JD) * 86_400.0;
    Utc.timestamp_opt(secs.floor() as i64, 0).single()
}

/// When the sun's center passes `altitude` degrees on `date`, going up (`rising`) or down.
/// `None` when it stays above or below all day.
pub fn crossing_on(date: NaiveDate, lat: f64, lon: f64, altitude: f64, rising: bool) -> Option<DateTime<Utc>> {
    let (transit, decl) = transit_on(date, lon)?;
    let phi = lat.to_radians();
    let cos_w = (altitude.to_radians().sin() - phi.sin() * decl.sin()) / (phi.cos() * decl.cos());
    if !(-1.0..=1.0).contains(&cos_w) {
        return None;
    }
    let w = cos_w.acos().to_degrees();
    from_jd(if rising { transit - w / 360.0 } else { transit + w / 360.0 })
}

/// Solar noon on `date`: the sun at its highest.
pub fn noon_on(date: NaiveDate, lon: f64) -> Option<DateTime<Utc>> {
    from_jd(transit_on(date, lon)?.0)
}

/// Solar midnight after `date`'s noon: the sun at its lowest.
pub fn midnight_after(date: NaiveDate, lon: f64) -> Option<DateTime<Utc>> {
    from_jd(transit_on(date, lon)?.0 + 0.5)
}

/// Where the sun is at `t` from (`lat`, `lon`): its elevation above the horizon and its azimuth
/// clockwise from north, in degrees. Without refraction, so near the horizon it reads a
/// fraction of a degree low.
pub fn position(t: DateTime<Utc>, lat: f64, lon: f64) -> (f64, f64) {
    let d = t.timestamp_millis() as f64 / 86_400_000.0 + UNIX_EPOCH_JD - J2000;
    let g = (357.529 + 0.985_600_28 * d).rem_euclid(360.0).to_radians();
    let q = (280.459 + 0.985_647_36 * d).rem_euclid(360.0);
    let l = (q + 1.915 * g.sin() + 0.020 * (2.0 * g).sin()).to_radians();
    let e = (23.439 - 0.000_000_36 * d).to_radians();
    let ra = (e.cos() * l.sin()).atan2(l.cos());
    let decl = (e.sin() * l.sin()).asin();
    let gmst = (280.460_618_37 + 360.985_647_366_29 * d).rem_euclid(360.0);
    let h = (gmst + lon).to_radians() - ra;
    let phi = lat.to_radians();
    let elevation = (phi.sin() * decl.sin() + phi.cos() * decl.cos() * h.cos()).asin();
    let azimuth = (-h.sin()).atan2(decl.tan() * phi.cos() - phi.sin() * h.cos());
    (elevation.to_degrees(), azimuth.to_degrees().rem_euclid(360.0))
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
    fn where_the_sun_is() {
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let d = NaiveDate::from_ymd_opt(2026, 6, 21).unwrap();
        // Amsterdam at solar noon on midsummer: due south, 90 - 52.37 + 23.44 high.
        let noon = noon_on(d, 4.90).unwrap();
        near(noon, 11, 41);
        let (el, az) = position(noon, 52.37, 4.90);
        assert!((el - 61.07).abs() < 0.3, "{el}");
        assert!((az - 180.0).abs() < 1.0, "{az}");
        // On the horizon at sunrise, in the north-east.
        let (el, az) = position(event_on(d, 52.37, 4.90, SunEvent::Sunrise).unwrap(), 52.37, 4.90);
        assert!((el - HORIZON).abs() < 0.3, "{el}");
        assert!((40.0..60.0).contains(&az), "{az}");
        // Well below at solar midnight.
        let (el, _) = position(midnight_after(d, 4.90).unwrap(), 52.37, 4.90);
        assert!((el - (52.37 - 90.0 + 23.44)).abs() < 0.3, "{el}");
        // Sydney at 02:00 UTC in December (13:00 AEDT): high in the north.
        let (el, az) = position(at("2026-12-21T02:00:00Z"), -33.87, 151.21);
        assert!(el > 70.0, "{el}");
        assert!(!(90.0..270.0).contains(&az), "{az}");
    }

    #[test]
    fn dawn_and_dusk_bracket_sunrise_and_sunset() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 20).unwrap();
        let dawn = crossing_on(d, 52.37, 4.90, CIVIL_TWILIGHT, true).unwrap();
        let rise = event_on(d, 52.37, 4.90, SunEvent::Sunrise).unwrap();
        let set = event_on(d, 52.37, 4.90, SunEvent::Sunset).unwrap();
        let dusk = crossing_on(d, 52.37, 4.90, CIVIL_TWILIGHT, false).unwrap();
        assert!(dawn < rise && rise < set && set < dusk);
        // About half an hour of civil twilight at the equinox at this latitude.
        assert!((25..45).contains(&(rise - dawn).num_minutes()), "{}", (rise - dawn).num_minutes());
        let (el, _) = position(dawn, 52.37, 4.90);
        assert!((el - CIVIL_TWILIGHT).abs() < 0.3, "{el}");
    }

    #[test]
    fn polar_day_has_no_sunset() {
        let d = NaiveDate::from_ymd_opt(2026, 6, 21).unwrap();
        assert!(event_on(d, 78.22, 15.65, SunEvent::Sunset).is_none());
    }
}
