//! A simulated Forecast.Solar public API, shaped after a real `/estimate` answer with
//! `time=iso8601` (checked against the live service on 2026-12-16): `result.watts`,
//! `watt_hours_period`, `watt_hours` and `watt_hours_day` keyed by local time with its UTC
//! offset, `message.info` and `message.ratelimit`, and `X-Ratelimit-*` headers. Errors are
//! `{"result":null,"message":{"type":"error","code":…,"text":…}}`; a used-up limit is HTTP 429.
//!
//! Every day has sunrise at 08:15 and sunset at 16:00 local time, with power on the hour
//! following a fixed bell from 09:00 to 15:00, scaled by the array's kWp.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};

/// Share of the array's kWp at 09:00 to 15:00.
const BELL: [f64; 7] = [0.1, 0.3, 0.45, 0.5, 0.45, 0.3, 0.1];

fn bell(kwp: f64, factor: f64) -> Vec<f64> {
    BELL.iter().map(|b| kwp * 1000.0 * b * factor).collect()
}

/// Each hour's energy from 08:00 to 15:00: the mean of the power at its ends, over the part
/// of the hour the sun is up.
fn hours_of(w: &[f64]) -> Vec<f64> {
    let mut out = vec![w[0] / 2.0 * 0.75];
    out.extend(w.windows(2).map(|p| (p[0] + p[1]) / 2.0));
    out.push(w[6] / 2.0);
    out
}

pub struct State {
    /// Local midnight starting "today", Unix seconds.
    pub today: i64,
    /// The location's UTC offset, seconds.
    pub offset: i64,
    /// Tomorrow's sun compared with today's.
    pub tomorrow_factor: f64,
    pub limit: u32,
    /// Requests left in the current window; at zero the answer is HTTP 429.
    pub remaining: u32,
    /// Answer every request with this status instead.
    pub status: Option<u16>,
    pub requests: Vec<Req>,
}

#[derive(Clone)]
pub struct ForecastSolar(pub Arc<Mutex<State>>);

impl ForecastSolar {
    /// A location at UTC+1, with "today" the local day around `now`.
    pub fn new(now: i64) -> Self {
        let offset = 3600;
        ForecastSolar(Arc::new(Mutex::new(State {
            today: (now + offset).div_euclid(86_400) * 86_400 - offset,
            offset,
            tomorrow_factor: 1.5,
            limit: 12,
            remaining: 12,
            status: None,
            requests: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// The limit's window starts again.
    pub fn reset_window(&self) {
        let mut s = self.state();
        s.remaining = s.limit;
    }

    fn factor(&self, day: usize) -> f64 {
        if day == 0 { 1.0 } else { self.state().tomorrow_factor }
    }

    /// Power at 09:00..=15:00 local on day `day` (0 today, 1 tomorrow), W.
    pub fn watts(&self, kwp: f64, day: usize) -> Vec<f64> {
        bell(kwp, self.factor(day))
    }

    /// Each hour's energy from 08:00 to 15:00 local on a day, Wh.
    pub fn hours(&self, kwp: f64, day: usize) -> Vec<f64> {
        hours_of(&self.watts(kwp, day))
    }

    /// A day's energy, Wh.
    pub fn day_wh(&self, kwp: f64, day: usize) -> f64 {
        self.hours(kwp, day).iter().sum()
    }

    fn stamp(t: i64, offset: i64) -> String {
        let local = t + offset;
        let days = local.div_euclid(86_400);
        let secs = local.rem_euclid(86_400);
        // Civil date (Howard Hinnant's algorithm).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        let (sign, off) = if offset < 0 { ('-', -offset) } else { ('+', offset) };
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
            secs / 3600,
            secs % 3600 / 60,
            secs % 60,
            off / 3600,
            off % 3600 / 60
        )
    }

    fn estimate(s: &State, kwp: f64) -> Value {
        let (mut watts, mut period, mut total, mut per_day) = (Map::new(), Map::new(), Map::new(), Map::new());
        for day in 0..2 {
            let midnight = s.today + day as i64 * 86_400;
            let w = bell(kwp, if day == 0 { 1.0 } else { s.tomorrow_factor });
            let hours = hours_of(&w);
            let mut points = vec![(midnight + 8 * 3600 + 15 * 60, 0.0, 0.0)];
            for (i, watt) in w.iter().enumerate() {
                points.push((midnight + (9 + i as i64) * 3600, *watt, hours[i]));
            }
            points.push((midnight + 16 * 3600, 0.0, hours[7]));
            let mut sum = 0.0;
            for (t, watt, wh) in points {
                let key = Self::stamp(t, s.offset);
                sum += wh;
                watts.insert(key.clone(), json!(watt));
                period.insert(key.clone(), json!(wh));
                total.insert(key, json!(sum));
            }
            per_day.insert(Self::stamp(midnight, s.offset)[..10].to_string(), json!(sum));
        }
        json!({
            "result": {"watts": watts, "watt_hours_period": period, "watt_hours": total, "watt_hours_day": per_day},
            "message": {
                "code": 0, "type": "success", "text": "",
                "info": {"latitude": 52.52, "longitude": 13.4, "distance": 0, "place": "Somewhere",
                    "timezone": "Europe/Berlin", "time": Self::stamp(s.today, s.offset), "time_utc": Self::stamp(s.today, 0)},
                "ratelimit": {"zone": "IP 192.0.2.1", "period": 3600, "limit": s.limit, "remaining": s.remaining}
            }
        })
    }

    fn error(status: u16, text: &str) -> Resp {
        Resp::json(status, &json!({"result": null, "message": {"code": status, "type": "error", "text": text}}))
    }
}

impl FakeHttp for ForecastSolar {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.clone());
        if let Some(status) = s.status {
            return Self::error(status, "Simulated failure");
        }
        let parts: Vec<&str> = r.path.trim_start_matches('/').split('/').collect();
        if r.method != "GET" || parts.len() != 6 || parts[0] != "estimate" {
            return Self::error(404, "Unknown endpoint");
        }
        let num = |i: usize| parts[i].parse::<f64>().ok();
        let (Some(lat), Some(lon), Some(dec), Some(az), Some(kwp)) = (num(1), num(2), num(3), num(4), num(5)) else {
            return Self::error(400, "Invalid parameters");
        };
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return Self::error(422, "Invalid location");
        }
        if !(0.0..=90.0).contains(&dec) {
            return Self::error(422, "Invalid declination, must be between 0 and 90");
        }
        if !(-180.0..=180.0).contains(&az) || kwp <= 0.0 {
            return Self::error(422, "Invalid azimuth or kWp");
        }
        if r.q("time") != Some("iso8601") {
            return Self::error(400, "This fake only answers time=iso8601");
        }
        let limit_headers = |remaining: u32, limit: u32| {
            vec![
                ("X-Ratelimit-Zone".to_string(), "IP 192.0.2.1".to_string()),
                ("X-Ratelimit-Period".to_string(), "3600".to_string()),
                ("X-Ratelimit-Limit".to_string(), limit.to_string()),
                ("X-Ratelimit-Remaining".to_string(), remaining.to_string()),
            ]
        };
        if s.remaining == 0 {
            let mut resp = Self::error(429, "Rate limit for API calls reached.");
            resp.headers.extend(limit_headers(0, s.limit));
            return resp;
        }
        s.remaining -= 1;
        let mut resp = Resp::json(200, &Self::estimate(&s, kwp));
        resp.headers.extend(limit_headers(s.remaining, s.limit));
        resp
    }
}
