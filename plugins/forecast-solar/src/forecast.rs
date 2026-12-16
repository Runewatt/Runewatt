//! Forecast.Solar `/estimate` answers, and how the forecasts of several arrays add up.
//!
//! With `time=iso8601` every key is a local time with its UTC offset. `watts` is the power
//! at that moment (zero at sunrise and sunset), `watt_hours_period` the energy of the period
//! that ends at the key, and `watt_hours_day` the energy of each local day.

use chrono::{DateTime, Duration, FixedOffset, NaiveDate, SecondsFormat};
use runewatt_plugin_sdk::serde_json::{self, Map, Value};
use serde::{Deserialize, Serialize};

/// More points than two days of a 15-minute forecast is not an answer we expect.
const MAX_POINTS: usize = 256;
const MAX_DAYS: usize = 8;

/// One array's forecast. Times are Unix seconds, each with the UTC offset it came with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plane {
    /// Power at a moment, W.
    pub watts: Vec<(i64, i32, f64)>,
    /// Energy in each local clock hour, by the hour's start, Wh.
    pub hours: Vec<(i64, i32, f64)>,
    /// Energy in each local day (`YYYY-MM-DD`), Wh.
    pub days: Vec<(String, f64)>,
}

impl Plane {
    pub fn valid(&self) -> bool {
        self.watts.len() <= MAX_POINTS && self.hours.len() <= MAX_POINTS && self.days.len() <= MAX_DAYS
    }

    /// Power at `t`, interpolated between the forecast's points. Before the first point (the
    /// night before sunrise) it is zero; past the last the forecast has run out.
    fn power_at(&self, t: i64) -> Option<f64> {
        let first = self.watts.first()?;
        if t < first.0 {
            return (first.0 - t < 86_400).then_some(0.0);
        }
        let i = self.watts.partition_point(|p| p.0 <= t);
        let a = self.watts[i - 1];
        if a.0 == t {
            return Some(a.2);
        }
        let b = self.watts.get(i)?;
        let f = (t - a.0) as f64 / (b.0 - a.0) as f64;
        Some(a.2 + (b.2 - a.2) * f)
    }
}

/// A number from the answer, which must be finite and not negative.
fn amount(v: &Value) -> Result<f64, String> {
    v.as_f64()
        .filter(|x| x.is_finite() && *x >= 0.0)
        .ok_or_else(|| "Forecast.Solar sent a value that is not an amount".into())
}

/// A key's time and UTC offset.
fn stamp(key: &str) -> Result<(i64, i32), String> {
    let d = DateTime::parse_from_rfc3339(key)
        .map_err(|_| "Forecast.Solar sent a time in an unexpected format".to_string())?;
    Ok((d.timestamp(), d.offset().local_minus_utc()))
}

fn points(map: Option<&Map<String, Value>>) -> Result<Vec<(i64, i32, f64)>, String> {
    let Some(map) = map else { return Ok(vec![]) };
    if map.len() > MAX_POINTS {
        return Err("Forecast.Solar sent a longer forecast than expected".into());
    }
    let mut out = map
        .iter()
        .map(|(k, v)| {
            let (t, off) = stamp(k)?;
            Ok((t, off, amount(v)?))
        })
        .collect::<Result<Vec<_>, String>>()?;
    out.sort_by_key(|p| p.0);
    out.dedup_by_key(|p| p.0);
    Ok(out)
}

/// The local clock hour a period ending at `t` belongs to (a period ending on the hour is
/// the hour before it).
fn hour_of(t: i64, off: i32) -> i64 {
    let local = t + i64::from(off);
    (local - 1).div_euclid(3600) * 3600 - i64::from(off)
}

/// The local date of `t` at offset `off`.
pub fn date_of(t: i64, off: i32) -> Option<NaiveDate> {
    DateTime::from_timestamp(t + i64::from(off), 0).map(|d| d.date_naive())
}

/// `t` as a local time, e.g. `2026-12-16T09:00:00+01:00`.
pub fn iso(t: i64, off: i32) -> Option<String> {
    let zone = FixedOffset::east_opt(off)?;
    DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&zone).to_rfc3339_opts(SecondsFormat::Secs, false))
}

/// The error text of a refused request, if the answer carries one.
pub fn message(body: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let text = v.pointer("/message/text")?.as_str()?.trim();
    (!text.is_empty()).then(|| text.chars().filter(|c| !c.is_control()).take(200).collect())
}

/// The rate limit an answer reports in its body: (remaining, period in seconds).
pub fn body_limit(body: &[u8]) -> (Option<u32>, Option<u64>) {
    let Ok(v) = serde_json::from_slice::<Value>(body) else { return (None, None) };
    let r = v.pointer("/message/ratelimit");
    let field = |k: &str| r.and_then(|r| r.get(k)).and_then(Value::as_u64);
    (field("remaining").and_then(|x| u32::try_from(x).ok()), field("period"))
}

/// Reads a successful `/estimate` answer.
pub fn parse(body: &[u8]) -> Result<Plane, String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|_| "Forecast.Solar sent an answer that is not JSON".to_string())?;
    let Some(result) = v.get("result").and_then(Value::as_object) else {
        return Err(message(body).unwrap_or_else(|| "Forecast.Solar sent no forecast".into()));
    };
    let watts = points(result.get("watts").and_then(Value::as_object))?;
    let mut periods = points(result.get("watt_hours_period").and_then(Value::as_object))?;
    if periods.is_empty() {
        // Older answers have only the running total of each day.
        let total = points(result.get("watt_hours").and_then(Value::as_object))?;
        let mut last: Option<(Option<NaiveDate>, f64)> = None;
        for (t, off, wh) in total {
            let day = date_of(t, off);
            let before = last.filter(|l| l.0 == day).map_or(0.0, |l| l.1);
            periods.push((t, off, (wh - before).max(0.0)));
            last = Some((day, wh));
        }
    }
    let mut hours: Vec<(i64, i32, f64)> = vec![];
    for (t, off, wh) in periods {
        let start = hour_of(t, off);
        match hours.iter_mut().find(|h| h.0 == start) {
            Some(h) => h.2 += wh,
            None => hours.push((start, off, wh)),
        }
    }
    hours.sort_by_key(|h| h.0);
    let days_map = result.get("watt_hours_day").and_then(Value::as_object);
    let mut days = vec![];
    for (k, wh) in days_map.into_iter().flatten() {
        if NaiveDate::parse_from_str(k, "%Y-%m-%d").is_err() {
            return Err("Forecast.Solar sent a day in an unexpected format".into());
        }
        days.push((k.clone(), amount(wh)?));
    }
    days.sort_by(|a, b| a.0.cmp(&b.0));
    if watts.is_empty() || days.is_empty() || days.len() > MAX_DAYS {
        return Err("Forecast.Solar sent no forecast".into());
    }
    Ok(Plane { watts, hours, days })
}

/// The forecasts of every array, added up.
pub struct Total<'a>(pub Vec<&'a Plane>);

impl Total<'_> {
    /// The UTC offset of the forecast point nearest to `t`: the location's offset then.
    pub fn offset_at(&self, t: i64) -> Option<i32> {
        self.0.iter().flat_map(|p| p.watts.iter()).min_by_key(|p| (p.0 - t).abs()).map(|p| p.1)
    }

    /// Local date at `t`, as the forecast names days.
    pub fn date_at(&self, t: i64) -> Option<NaiveDate> {
        date_of(t, self.offset_at(t)?)
    }

    pub fn power_at(&self, t: i64) -> Option<f64> {
        self.0.iter().map(|p| p.power_at(t)).sum()
    }

    /// The day's energy, Wh, when every array has a forecast for it.
    pub fn day(&self, date: NaiveDate) -> Option<f64> {
        let key = date.format("%Y-%m-%d").to_string();
        self.0.iter().map(|p| p.days.iter().find(|d| d.0 == key).map(|d| d.1)).sum()
    }

    /// Energy per local hour, Wh, summed over the arrays.
    pub fn hours(&self) -> Vec<(i64, i32, f64)> {
        let mut out: Vec<(i64, i32, f64)> = vec![];
        for (t, off, wh) in self.0.iter().flat_map(|p| p.hours.iter()) {
            match out.iter_mut().find(|h| h.0 == *t) {
                Some(h) => h.2 += wh,
                None => out.push((*t, *off, *wh)),
            }
        }
        out.sort_by_key(|h| h.0);
        out
    }

    /// When power peaks on `date`, with that power: the highest of the forecast's points.
    pub fn peak(&self, date: NaiveDate) -> Option<(i64, i32, f64)> {
        let mut times: Vec<(i64, i32)> = self
            .0
            .iter()
            .flat_map(|p| p.watts.iter())
            .filter(|p| date_of(p.0, p.1) == Some(date))
            .map(|p| (p.0, p.1))
            .collect();
        times.sort_unstable();
        times.dedup_by_key(|t| t.0);
        let mut best: Option<(i64, i32, f64)> = None;
        for (t, off) in times {
            let w = self.power_at(t)?;
            if w > best.map_or(0.0, |b| b.2) {
                best = Some((t, off, w));
            }
        }
        best
    }

    /// Energy still to come on `date` after `t`, Wh, counting part of the hour under way.
    pub fn remaining(&self, t: i64, date: NaiveDate) -> f64 {
        self.hours()
            .into_iter()
            .filter(|h| date_of(h.0, h.1) == Some(date) && h.0 + 3600 > t)
            .map(|(start, _, wh)| if start >= t { wh } else { wh * (start + 3600 - t) as f64 / 3600.0 })
            .sum()
    }
}

/// The day after `date`.
pub fn next_day(date: NaiveDate) -> NaiveDate {
    date + Duration::days(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] = include_bytes!("sample.json");

    fn at(s: &str) -> i64 {
        DateTime::parse_from_rfc3339(s).unwrap().timestamp()
    }

    fn date(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn a_real_answer_reads_into_hours_days_and_power() {
        let p = parse(SAMPLE).unwrap();
        assert_eq!(p.watts.len(), 18);
        assert_eq!(p.days, vec![("2026-12-16".into(), 2361.0), ("2026-12-17".into(), 3351.0)]);
        // The period from sunrise to 09:00 is the 08:00 hour; 15:00 to sunset is the 15:00 hour.
        assert_eq!(p.hours[0], (at("2026-12-16T08:00:00+01:00"), 3600, 61.0));
        assert_eq!(p.hours[7], (at("2026-12-16T15:00:00+01:00"), 3600, 47.0));
        assert_eq!(p.hours[1], (at("2026-12-16T09:00:00+01:00"), 3600, 215.0));
        // Each day's hours add up to the day.
        let total = Total(vec![&p]);
        let today: f64 =
            total.hours().iter().filter(|h| date_of(h.0, h.1) == Some(date("2026-12-16"))).map(|h| h.2).sum();
        assert_eq!(today, 2361.0);
        assert_eq!(total.day(date("2026-12-17")), Some(3351.0));
        assert_eq!(total.day(date("2026-12-18")), None);
    }

    #[test]
    fn power_is_interpolated_and_zero_at_night() {
        let total_plane = parse(SAMPLE).unwrap();
        let total = Total(vec![&total_plane]);
        assert_eq!(total.power_at(at("2026-12-16T12:00:00+01:00")), Some(583.0));
        assert_eq!(total.power_at(at("2026-12-16T12:30:00+01:00")), Some(557.5));
        assert_eq!(total.power_at(at("2026-12-16T03:00:00+01:00")), Some(0.0));
        assert_eq!(total.power_at(at("2026-12-16T22:00:00+01:00")), Some(0.0));
        // Past tomorrow's sunset the forecast has run out.
        assert_eq!(total.power_at(at("2026-12-17T18:00:00+01:00")), None);
        let peak = total.peak(date("2026-12-17")).unwrap();
        assert_eq!((peak.0, peak.2), (at("2026-12-17T11:00:00+01:00"), 733.0));
        assert_eq!(iso(peak.0, peak.1).unwrap(), "2026-12-17T11:00:00+01:00");
        assert_eq!(total.date_at(at("2026-12-16T23:30:00Z")), Some(date("2026-12-17")));
    }

    #[test]
    fn arrays_add_up_and_a_missing_day_is_unknown() {
        let a = parse(SAMPLE).unwrap();
        let mut b = a.clone();
        for w in &mut b.watts {
            w.2 *= 0.5;
        }
        b.days.pop();
        let total = Total(vec![&a, &b]);
        assert_eq!(total.power_at(at("2026-12-16T12:00:00+01:00")), Some(874.5));
        assert_eq!(total.day(date("2026-12-16")), Some(2361.0 * 2.0));
        assert_eq!(total.day(date("2026-12-17")), None);
        assert_eq!(total.hours()[1].2, 430.0);
    }

    #[test]
    fn the_rest_of_today_counts_part_of_the_current_hour() {
        let p = parse(SAMPLE).unwrap();
        let total = Total(vec![&p]);
        let today = date("2026-12-16");
        assert_eq!(total.remaining(at("2026-12-16T07:00:00+01:00"), today), 2361.0);
        // Half of the 14:00 hour (209 Wh) and the 15:00 hour (47 Wh) are left at 14:30.
        assert_eq!(total.remaining(at("2026-12-16T14:30:00+01:00"), today), 104.5 + 47.0);
        assert_eq!(total.remaining(at("2026-12-16T17:00:00+01:00"), today), 0.0);
    }

    #[test]
    fn running_totals_stand_in_for_missing_periods() {
        let mut v: Value = serde_json::from_slice(SAMPLE).unwrap();
        v["result"].as_object_mut().unwrap().remove("watt_hours_period");
        let p = parse(&serde_json::to_vec(&v).unwrap()).unwrap();
        assert_eq!(p, parse(SAMPLE).unwrap());
    }

    #[test]
    fn errors_and_limits_are_read_from_the_body() {
        let refused = br#"{"result":null,"message":{"code":422,"type":"error","text":"Invalid declination, must be between 0 and 90"}}"#;
        assert_eq!(message(refused).as_deref(), Some("Invalid declination, must be between 0 and 90"));
        assert!(parse(refused).unwrap_err().contains("declination"));
        assert_eq!(body_limit(SAMPLE), (Some(11), Some(3600)));
        assert!(parse(b"<html>").is_err());
        let local = String::from_utf8_lossy(SAMPLE).replace("+01:00", "");
        assert!(parse(local.as_bytes()).unwrap_err().contains("time"));
        let negative = String::from_utf8_lossy(SAMPLE).replace(":152,", ":-152,");
        assert!(parse(negative.as_bytes()).is_err());
    }

    #[test]
    fn half_hour_zones_bucket_into_their_own_clock_hours() {
        assert_eq!(hour_of(at("2026-06-01T10:00:00+05:30"), 19_800), at("2026-06-01T09:00:00+05:30"));
        assert_eq!(hour_of(at("2026-06-01T10:20:00+05:30"), 19_800), at("2026-06-01T10:00:00+05:30"));
        assert_eq!(next_day(date("2026-12-31")), date("2027-01-01"));
    }
}
