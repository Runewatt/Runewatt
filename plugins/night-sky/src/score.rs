//! Night astronomy (darkness, Moon) and the observing score.
//!
//! Each hour of darkness gets a score from 0 to 100, the product of independent factors:
//!
//! - clear sky: (1 − low)(1 − 0.8·mid)(1 − 0.45·high) from the cloud layers, or
//!   1 − total cover when the layers are missing;
//! - precipitation: 1 − 0.8·probability;
//! - Moon: 1 − illumination·(0.4 + 0.3·sin altitude) while it is above the horizon;
//! - transparency: the worst of humidity above 85% (down to 0.75), visibility under 15 km
//!   (down to 0.5) and 7Timer! transparency class (1 − 0.4·(class − 1)/7);
//! - dew: 1 − 0.15 as the temperature falls to the dew point (spread under 3 °C);
//! - wind: 1 − 0.4 as wind (or 0.6 × gusts) rises from 5 to 12 m/s;
//! - seeing: 1 − 0.3 as seeing worsens from 1″ to 3″, or, without a seeing forecast,
//!   1 − 0.2 as the upper-level wind rises from 25 to 50 m/s;
//! - twilight: 0.85 when the night only reaches nautical darkness.
//!
//! The night's score is half the average over darkness and half the best window's average,
//! scaled down when that window is shorter than three hours (or than the whole night, if
//! shorter). The best window is the longest run of consecutive dark hours scoring at least
//! the configured threshold.

use crate::astro;
use crate::providers::Hour;

/// Solar-local noon to noon, so each night sits whole inside one window.
const DAY: i64 = 86400;

/// The noon-to-noon window (by mean solar time at this longitude) containing `now`.
pub fn window_start(now: i64, lon: f64) -> i64 {
    let shift = (lon * 240.0).round() as i64;
    (now + shift - DAY / 2).div_euclid(DAY) * DAY + DAY / 2 - shift
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Darkness {
    Astronomical,
    Nautical,
    None,
}

impl Darkness {
    pub fn key(self) -> &'static str {
        match self {
            Self::Astronomical => "astronomical",
            Self::Nautical => "nautical",
            Self::None => "none",
        }
    }
}

/// Astronomy for one night.
#[derive(Clone, Debug)]
pub struct Sky {
    pub start: i64,
    pub lat: f64,
    pub lon: f64,
    /// The evening's date at this longitude, `YYYY-MM-DD`.
    pub date: String,
    pub sunset: Option<i64>,
    pub sunrise: Option<i64>,
    pub kind: Darkness,
    /// Astronomical darkness, or nautical when the Sun never gets 18° below the horizon.
    pub dark: Option<(i64, i64)>,
    pub moonrise: Option<i64>,
    pub moonset: Option<i64>,
    /// Illuminated fraction (0–1) and phase at the middle of the night.
    pub moon_illumination: f64,
    pub moon_phase: &'static str,
    /// Hours of darkness with the Moon above the horizon.
    pub moon_up_hours: f64,
}

fn date_of(unix: i64) -> String {
    let days = unix.div_euclid(DAY);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

impl Sky {
    pub fn compute(start: i64, lat: f64, lon: f64) -> Self {
        let end = start + DAY;
        let sun = astro::sun_events(start, end, lat, lon, astro::SUNSET);
        let (kind, dark) = match astro::sun_below(start, end, lat, lon, astro::ASTRONOMICAL) {
            Some(d) => (Darkness::Astronomical, Some(d)),
            None => match astro::sun_below(start, end, lat, lon, astro::NAUTICAL) {
                Some(d) => (Darkness::Nautical, Some(d)),
                None => (Darkness::None, None),
            },
        };
        let moon = astro::moon_events(start, end, lat, lon);
        let middle = dark.map(|(a, b)| (a + b) / 2).unwrap_or(start + DAY / 2);
        let (illumination, elongation) = astro::moon_phase(middle as f64);
        let moon_up_hours = dark.map_or(0.0, |(a, b)| {
            let step = 600;
            let mut up = 0;
            let mut t = a + step / 2;
            while t < b {
                if astro::moon_altitude(t as f64, lat, lon) > 0.0 {
                    up += step.min(b - (t - step / 2));
                }
                t += step;
            }
            up as f64 / 3600.0
        });
        Sky {
            start,
            lat,
            lon,
            date: date_of(start + (lon * 240.0).round() as i64),
            sunset: sun.iter().find(|c| !c.rising).map(|c| c.at),
            sunrise: sun.iter().rev().find(|c| c.rising).map(|c| c.at),
            kind,
            dark,
            moonrise: moon.iter().find(|c| c.rising).map(|c| c.at),
            moonset: moon.iter().find(|c| !c.rising).map(|c| c.at),
            moon_illumination: illumination,
            moon_phase: astro::phase_name(elongation),
            moon_up_hours,
        }
    }

    /// Whether this night is still ahead or under way at `now`.
    pub fn pending(&self, now: i64) -> bool {
        match self.dark {
            Some((_, b)) => b > now,
            None => self.start + DAY / 2 > now,
        }
    }
}

fn ramp(x: f64, from: f64, to: f64) -> f64 {
    ((x - from) / (to - from)).clamp(0.0, 1.0)
}

/// The scoring factors for one hour, each from 0 (useless) to 1 (no effect).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Factors {
    pub clear: f64,
    pub precip: f64,
    pub moon: f64,
    pub transparency: f64,
    pub dew: f64,
    pub wind: f64,
    pub seeing: f64,
}

impl Factors {
    pub fn product(&self) -> f64 {
        self.clear * self.precip * self.moon * self.transparency * self.dew * self.wind * self.seeing
    }
}

/// Factors for a forecast hour with the Moon at `moon_alt` degrees and `illumination`
/// (0–1). `None` when the hour has no cloud forecast.
pub fn factors(h: &Hour, moon_alt: f64, illumination: f64) -> Option<Factors> {
    let pct = |v: Option<f64>| v.map(|x| x.clamp(0.0, 100.0) / 100.0);
    let clear = match (pct(h.low), pct(h.mid), pct(h.high)) {
        (Some(l), Some(m), Some(hi)) => (1.0 - l) * (1.0 - 0.8 * m) * (1.0 - 0.45 * hi),
        _ => 1.0 - pct(h.cloud)?,
    };
    let precip = 1.0 - 0.8 * pct(h.precip).unwrap_or(0.0);
    let moon = if moon_alt > 0.0 {
        1.0 - illumination.clamp(0.0, 1.0) * (0.4 + 0.3 * (moon_alt.min(90.0).to_radians()).sin())
    } else {
        1.0
    };
    let transparency = [
        h.rh.map(|rh| 1.0 - 0.25 * ramp(rh, 85.0, 100.0)),
        h.vis.map(|v| 1.0 - 0.5 * ramp(15000.0 - v, 0.0, 15000.0)),
        h.transparency.map(|c| 1.0 - 0.4 * ramp(c, 1.0, 8.0)),
    ]
    .into_iter()
    .flatten()
    .fold(1.0, f64::min);
    let dew = match (h.temp, h.dew) {
        (Some(t), Some(d)) => 1.0 - 0.15 * ramp(3.0 - (t - d), 0.0, 3.0),
        _ => 1.0,
    };
    let wind_speed = h.wind.unwrap_or(0.0).max(0.6 * h.gust.unwrap_or(0.0));
    let wind = 1.0 - 0.4 * ramp(wind_speed, 5.0, 12.0);
    let seeing = match (h.seeing, h.jet) {
        (Some(s), _) => 1.0 - 0.3 * ramp(s, 1.0, 3.0),
        (None, Some(j)) => 1.0 - 0.2 * ramp(j, 25.0, 50.0),
        _ => 1.0,
    };
    Some(Factors { clear, precip, moon, transparency, dew, wind, seeing })
}

/// One scored slice of darkness.
#[derive(Clone, Debug)]
pub struct Slot {
    pub from: i64,
    pub to: i64,
    pub score: f64,
    pub hour: Hour,
    pub moon_alt: f64,
}

/// The forecast for one night.
#[derive(Clone, Debug)]
pub struct Night {
    pub sky: Sky,
    pub score: Option<u8>,
    pub rating: &'static str,
    pub window: Option<(i64, i64)>,
    pub slots: Vec<Slot>,
}

pub const RATINGS: [&str; 6] = ["great", "good", "fair", "poor", "no_darkness", "unknown"];

pub fn rating(score: u8) -> &'static str {
    match score {
        75.. => "great",
        55.. => "good",
        35.. => "fair",
        _ => "poor",
    }
}

fn weighted(slots: &[Slot]) -> (f64, f64) {
    let secs: i64 = slots.iter().map(|s| s.to - s.from).sum();
    let sum: f64 = slots.iter().map(|s| s.score * (s.to - s.from) as f64).sum();
    (if secs > 0 { sum / secs as f64 } else { 0.0 }, secs as f64 / 3600.0)
}

impl Night {
    pub fn window_hours(&self) -> f64 {
        self.window.map_or(0.0, |(a, b)| (b - a) as f64 / 3600.0)
    }

    pub fn mean(&self, f: impl Fn(&Hour) -> Option<f64>) -> Option<f64> {
        let (mut sum, mut secs) = (0.0, 0i64);
        for s in &self.slots {
            if let Some(v) = f(&s.hour) {
                sum += v * (s.to - s.from) as f64;
                secs += s.to - s.from;
            }
        }
        (secs > 0).then(|| sum / secs as f64)
    }

    /// Scores a night from the forecast. `now` clips a night that is already under way.
    pub fn evaluate(sky: Sky, hours: &[Hour], now: i64, good: u8) -> Self {
        let Some((dark_from, dark_to)) = sky.dark else {
            return Night { sky, score: None, rating: "no_darkness", window: None, slots: vec![] };
        };
        let from = dark_from.max(now);
        let twilight = if sky.kind == Darkness::Nautical { 0.85 } else { 1.0 };
        let mut slots = Vec::new();
        for h in hours {
            let (a, b) = ((h.t - h.span / 2).max(from), (h.t + h.span - h.span / 2).min(dark_to));
            if b <= a {
                continue;
            }
            let mid = (a + b) / 2;
            let moon_alt = astro::moon_altitude(mid as f64, sky.lat, sky.lon);
            let (illumination, _) = astro::moon_phase(mid as f64);
            if let Some(f) = factors(h, moon_alt, illumination) {
                slots.push(Slot { from: a, to: b, score: 100.0 * f.product() * twilight, hour: h.clone(), moon_alt });
            }
        }
        let dark_hours = (dark_to - from) as f64 / 3600.0;
        let (mean, covered) = weighted(&slots);
        if slots.is_empty() || covered < 0.5 * dark_hours {
            return Night { sky, score: None, rating: "unknown", window: None, slots };
        }
        // Runs of adjacent slots at or above the threshold.
        let mut best: Option<(usize, usize, f64, f64)> = None;
        let mut i = 0;
        while i < slots.len() {
            if slots[i].score < f64::from(good) {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j < slots.len() && slots[j].score >= f64::from(good) && slots[j].from - slots[j - 1].to <= 60 {
                j += 1;
            }
            let (m, h) = weighted(&slots[i..j]);
            if best.is_none_or(|(_, _, bm, bh)| h > bh + 1e-9 || ((h - bh).abs() <= 1e-9 && m > bm)) {
                best = Some((i, j, m, h));
            }
            i = j;
        }
        let window = best.map(|(i, j, _, _)| (slots[i].from, slots[j - 1].to));
        let (peak_mean, peak_hours) = match best {
            Some((_, _, m, h)) => (m, h),
            None => slots
                .iter()
                .map(|s| (s.score, (s.to - s.from) as f64 / 3600.0))
                .fold((0.0, 0.0), |acc, x| if x.0 > acc.0 { x } else { acc }),
        };
        let wanted = dark_hours.min(3.0);
        let score = 0.5 * mean + 0.5 * peak_mean * (peak_hours / wanted).min(1.0);
        let score = score.round().clamp(0.0, 100.0) as u8;
        Night { sky, score: Some(score), rating: rating(score), window, slots }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::astro::unix;

    fn clear_hour(t: i64) -> Hour {
        Hour {
            t,
            span: 3600,
            cloud: Some(0.0),
            low: Some(0.0),
            mid: Some(0.0),
            high: Some(0.0),
            vis: Some(30000.0),
            rh: Some(60.0),
            temp: Some(10.0),
            dew: Some(2.0),
            wind: Some(2.0),
            gust: Some(4.0),
            precip: Some(0.0),
            ..Hour::default()
        }
    }

    #[test]
    fn dates_and_windows() {
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(date_of(unix(2024, 2, 29, 23, 59)), "2024-02-29");
        // New York (74° W): solar noon is about 16:56 UTC.
        let w = window_start(unix(2026, 6, 22, 3, 0), -74.0);
        assert_eq!(w, unix(2026, 6, 21, 16, 56));
        assert_eq!(window_start(w, -74.0), w);
        assert_eq!(window_start(w - 1, -74.0), w - DAY);
        let sky = Sky::compute(w, 40.7128, -74.0060);
        assert_eq!(sky.date, "2026-06-21");
        assert_eq!(sky.kind, Darkness::Astronomical);
        let (a, b) = sky.dark.unwrap();
        assert!((a - unix(2026, 6, 22, 2, 37)).abs() <= 120);
        assert!((b - unix(2026, 6, 22, 7, 18)).abs() <= 180, "dawn on the 22nd is a minute later than the 21st");
        // First quarter Moon (about 50%) sets after midnight local time.
        assert!((sky.moon_illumination - 0.5).abs() < 0.05);
        assert!(sky.moonset.is_some_and(|t| t > a && t < b));
        assert!(sky.moon_up_hours > 0.5 && sky.moon_up_hours < 4.0, "{}", sky.moon_up_hours);
    }

    #[test]
    fn high_latitude_summer_uses_nautical_or_nothing() {
        let w = window_start(unix(2026, 6, 21, 23, 0), 10.75);
        assert_eq!(Sky::compute(w, 59.91, 10.75).kind, Darkness::None);
        // London at midsummer only reaches nautical darkness (the Sun gets 15° down).
        let w = window_start(unix(2026, 6, 21, 23, 0), -0.13);
        let sky = Sky::compute(w, 51.51, -0.13);
        assert_eq!(sky.kind, Darkness::Nautical);
        let night = Night::evaluate(sky.clone(), &[], 0, 60);
        assert_eq!(night.rating, "unknown");
        let none =
            Night::evaluate(Sky::compute(window_start(unix(2026, 6, 21, 23, 0), 10.75), 59.91, 10.75), &[], 0, 60);
        assert_eq!(none.rating, "no_darkness");
    }

    #[test]
    fn factor_shapes() {
        let mut h = clear_hour(0);
        let f = factors(&h, -10.0, 1.0).unwrap();
        assert_eq!(f.product(), 1.0);
        // Low cloud hurts more than the same amount of high cloud.
        h.low = Some(50.0);
        let low = factors(&h, -10.0, 0.0).unwrap().clear;
        h.low = Some(0.0);
        h.high = Some(50.0);
        let high = factors(&h, -10.0, 0.0).unwrap().clear;
        assert!(low < high && (low - 0.5).abs() < 1e-9 && (high - 0.775).abs() < 1e-9);
        // Without layers, total cover is used; without any cloud data there is no score.
        let total = Hour { t: 0, span: 3600, cloud: Some(25.0), ..Hour::default() };
        assert!((factors(&total, -1.0, 0.0).unwrap().clear - 0.75).abs() < 1e-9);
        assert!(factors(&Hour::default(), -1.0, 0.0).is_none());
        // A full Moon overhead leaves 30%; a low one 60%; below the horizon nothing.
        let c = clear_hour(0);
        assert!((factors(&c, 90.0, 1.0).unwrap().moon - 0.3).abs() < 1e-9);
        assert!((factors(&c, 0.001, 1.0).unwrap().moon - 0.6).abs() < 1e-3);
        assert_eq!(factors(&c, -0.1, 1.0).unwrap().moon, 1.0);
        // Dew, wind and seeing.
        let damp = Hour { temp: Some(5.0), dew: Some(5.0), ..clear_hour(0) };
        assert!((factors(&damp, -1.0, 0.0).unwrap().dew - 0.85).abs() < 1e-9);
        let windy = Hour { wind: Some(12.0), ..clear_hour(0) };
        assert!((factors(&windy, -1.0, 0.0).unwrap().wind - 0.6).abs() < 1e-9);
        let gusty = Hour { gust: Some(20.0), ..clear_hour(0) };
        assert!((factors(&gusty, -1.0, 0.0).unwrap().wind - 0.6).abs() < 1e-9);
        let poor = Hour { seeing: Some(3.0), jet: Some(60.0), ..clear_hour(0) };
        assert!((factors(&poor, -1.0, 0.0).unwrap().seeing - 0.7).abs() < 1e-9);
        let jet = Hour { jet: Some(50.0), ..clear_hour(0) };
        assert!((factors(&jet, -1.0, 0.0).unwrap().seeing - 0.8).abs() < 1e-9);
        let hazy = Hour { rh: Some(100.0), vis: Some(3000.0), ..clear_hour(0) };
        assert!((factors(&hazy, -1.0, 0.0).unwrap().transparency - 0.6).abs() < 1e-9);
    }

    /// A clear, moonless night scores near 100; clouds after midnight shorten the window.
    #[test]
    fn nights_score_and_find_windows() {
        // Greenwich, 2024-01-10/11: new Moon on the 11th.
        let w = window_start(unix(2024, 1, 10, 22, 0), 0.0);
        let sky = Sky::compute(w, 51.48, 0.0);
        let (a, b) = sky.dark.unwrap();
        assert!(sky.moon_illumination < 0.02);
        let hours: Vec<Hour> = (0..30).map(|i| clear_hour(w + i * 3600)).collect();
        let n = Night::evaluate(sky.clone(), &hours, 0, 60);
        assert_eq!(n.score, Some(100));
        assert_eq!(n.rating, "great");
        assert_eq!(n.window, Some((a, b)));
        // Overcast from midnight: the window ends at midnight.
        let midnight = unix(2024, 1, 11, 0, 0);
        let cloudy: Vec<Hour> = hours
            .iter()
            .map(|h| if h.t >= midnight { Hour { low: Some(100.0), ..h.clone() } } else { h.clone() })
            .collect();
        let n = Night::evaluate(sky.clone(), &cloudy, 0, 60);
        let (wa, wb) = n.window.unwrap();
        assert_eq!(wa, a);
        assert_eq!(wb, midnight - 1800);
        assert!(n.score.unwrap() < 75 && n.score.unwrap() > 50, "{:?}", n.score);
        // Fully overcast: poor, no window.
        let overcast: Vec<Hour> = hours.iter().map(|h| Hour { low: Some(100.0), ..h.clone() }).collect();
        let n = Night::evaluate(sky.clone(), &overcast, 0, 60);
        assert_eq!((n.score, n.rating, n.window), (Some(0), "poor", None));
        // Clipped to now: only the rest of the night counts.
        let late = b - 2 * 3600;
        let n = Night::evaluate(sky.clone(), &hours, late, 60);
        assert_eq!(n.window, Some((late, b)));
        // A forecast that covers less than half the night gives no score.
        let n = Night::evaluate(sky, &hours[..8], 0, 60);
        assert_eq!(n.rating, "unknown");
    }

    #[test]
    fn bright_moon_lowers_the_score() {
        // Greenwich around the full Moon of 2024-01-25.
        let w = window_start(unix(2024, 1, 25, 22, 0), 0.0);
        let sky = Sky::compute(w, 51.48, 0.0);
        assert!(sky.moon_illumination > 0.98);
        assert!(sky.moon_up_hours > 8.0);
        let hours: Vec<Hour> = (0..30).map(|i| clear_hour(w + i * 3600)).collect();
        let n = Night::evaluate(sky, &hours, 0, 60);
        assert!(n.score.unwrap() < 55, "{:?}", n.score);
        assert_eq!(n.window, None);
        assert!(matches!(n.rating, "fair" | "poor"));
    }

    #[test]
    fn ratings() {
        assert_eq!(rating(100), "great");
        assert_eq!(rating(75), "great");
        assert_eq!(rating(74), "good");
        assert_eq!(rating(55), "good");
        assert_eq!(rating(35), "fair");
        assert_eq!(rating(34), "poor");
    }
}
