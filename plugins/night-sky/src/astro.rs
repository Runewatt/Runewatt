//! Local astronomy without network access: Sun and Moon positions (Meeus, "Astronomical
//! Algorithms", 2nd ed., chapters 12, 22, 25, 47 and 48), rise/set and twilight times found
//! by sampling the altitude every five minutes, and the Moon's phase and illumination.
//!
//! Accuracy is about a minute for Sun events and two minutes for Moon events at moderate
//! latitudes, which is far finer than the hourly weather forecast it is combined with.
//! All times are Unix seconds (UTC).

use std::f64::consts::PI;

const DEG: f64 = PI / 180.0;
/// Terrestrial time minus UT for the 2020s, in seconds.
const DELTA_T: f64 = 69.0;
/// Altitude sampling step for event searches, in seconds.
pub const STEP: i64 = 300;

/// The Sun's center altitude at sunrise and sunset (refraction and semidiameter).
pub const SUNSET: f64 = -0.833;
#[cfg(test)]
pub const CIVIL: f64 = -6.0;
pub const NAUTICAL: f64 = -12.0;
pub const ASTRONOMICAL: f64 = -18.0;

fn norm(deg: f64) -> f64 {
    deg.rem_euclid(360.0)
}

fn sin(d: f64) -> f64 {
    (d * DEG).sin()
}

fn cos(d: f64) -> f64 {
    (d * DEG).cos()
}

/// Julian Day (UT) of a Unix time.
pub fn julian_day(unix: f64) -> f64 {
    unix / 86400.0 + 2440587.5
}

/// Julian centuries of Terrestrial Time since J2000.0.
fn centuries_tt(unix: f64) -> f64 {
    (julian_day(unix + DELTA_T) - 2451545.0) / 36525.0
}

/// Greenwich mean sidereal time in degrees (Meeus 12.4).
fn gmst(unix: f64) -> f64 {
    let jd = julian_day(unix);
    let t = (jd - 2451545.0) / 36525.0;
    norm(280.46061837 + 360.98564736629 * (jd - 2451545.0) + 0.000387933 * t * t - t * t * t / 38710000.0)
}

/// Nutation in longitude and obliquity, degrees (Meeus chapter 22, low accuracy), and the
/// true obliquity of the ecliptic.
fn nutation(t: f64) -> (f64, f64) {
    let omega = 125.04452 - 1934.136261 * t;
    let l_sun = 280.4665 + 36000.7698 * t;
    let l_moon = 218.3165 + 481267.8813 * t;
    let dpsi =
        (-17.20 * sin(omega) - 1.32 * sin(2.0 * l_sun) - 0.23 * sin(2.0 * l_moon) + 0.21 * sin(2.0 * omega)) / 3600.0;
    let deps =
        (9.20 * cos(omega) + 0.57 * cos(2.0 * l_sun) + 0.10 * cos(2.0 * l_moon) - 0.09 * cos(2.0 * omega)) / 3600.0;
    let eps0 = 23.0 + 26.0 / 60.0 + (21.448 - 46.8150 * t - 0.00059 * t * t + 0.001813 * t * t * t) / 3600.0;
    (dpsi, eps0 + deps)
}

/// Equatorial coordinates in degrees: right ascension and declination.
#[derive(Clone, Copy, Debug)]
pub struct Equatorial {
    pub ra: f64,
    pub dec: f64,
}

fn to_equatorial(lambda: f64, beta: f64, eps: f64) -> Equatorial {
    let ra = norm((sin(lambda) * cos(eps) - (beta * DEG).tan() * sin(eps)).atan2(cos(lambda)) / DEG);
    let dec = (sin(beta) * cos(eps) + cos(beta) * sin(eps) * sin(lambda)).asin() / DEG;
    Equatorial { ra, dec }
}

/// The Sun's apparent ecliptic longitude in degrees (Meeus chapter 25, low accuracy).
pub fn sun_longitude(t: f64) -> f64 {
    let l0 = 280.46646 + 36000.76983 * t + 0.0003032 * t * t;
    let m = 357.52911 + 35999.05029 * t - 0.0001537 * t * t;
    let c = (1.914602 - 0.004817 * t - 0.000014 * t * t) * sin(m)
        + (0.019993 - 0.000101 * t) * sin(2.0 * m)
        + 0.000289 * sin(3.0 * m);
    let omega = 125.04 - 1934.136 * t;
    norm(l0 + c - 0.00569 - 0.00478 * sin(omega))
}

/// The Sun's apparent right ascension and declination (Meeus 25.6–25.7 with the
/// corrected obliquity 25.8).
pub fn sun_equatorial(t: f64) -> Equatorial {
    // Meeus adds 0.00256° cos Ω to the mean obliquity here; the true obliquity from the
    // nutation series carries that same term.
    let (_, eps) = nutation(t);
    to_equatorial(sun_longitude(t), 0.0, eps)
}

/// Periodic terms of Meeus Table 47.A: multiples of D, M, M', F, then Σl and Σr
/// coefficients (10⁻⁶ degree and 10⁻³ km).
const LR: [(i8, i8, i8, i8, i32, i32); 60] = [
    (0, 0, 1, 0, 6_288_774, -20_905_355),
    (2, 0, -1, 0, 1_274_027, -3_699_111),
    (2, 0, 0, 0, 658_314, -2_955_968),
    (0, 0, 2, 0, 213_618, -569_925),
    (0, 1, 0, 0, -185_116, 48_888),
    (0, 0, 0, 2, -114_332, -3_149),
    (2, 0, -2, 0, 58_793, 246_158),
    (2, -1, -1, 0, 57_066, -152_138),
    (2, 0, 1, 0, 53_322, -170_733),
    (2, -1, 0, 0, 45_758, -204_586),
    (0, 1, -1, 0, -40_923, -129_620),
    (1, 0, 0, 0, -34_720, 108_743),
    (0, 1, 1, 0, -30_383, 104_755),
    (2, 0, 0, -2, 15_327, 10_321),
    (0, 0, 1, 2, -12_528, 0),
    (0, 0, 1, -2, 10_980, 79_661),
    (4, 0, -1, 0, 10_675, -34_782),
    (0, 0, 3, 0, 10_034, -23_210),
    (4, 0, -2, 0, 8_548, -21_636),
    (2, 1, -1, 0, -7_888, 24_208),
    (2, 1, 0, 0, -6_766, 30_824),
    (1, 0, -1, 0, -5_163, -8_379),
    (1, 1, 0, 0, 4_987, -16_675),
    (2, -1, 1, 0, 4_036, -12_831),
    (2, 0, 2, 0, 3_994, -10_445),
    (4, 0, 0, 0, 3_861, -11_650),
    (2, 0, -3, 0, 3_665, 14_403),
    (0, 1, -2, 0, -2_689, -7_003),
    (2, 0, -1, 2, -2_602, 0),
    (2, -1, -2, 0, 2_390, 10_056),
    (1, 0, 1, 0, -2_348, 6_322),
    (2, -2, 0, 0, 2_236, -9_884),
    (0, 1, 2, 0, -2_120, 5_751),
    (0, 2, 0, 0, -2_069, 0),
    (2, -2, -1, 0, 2_048, -4_950),
    (2, 0, 1, -2, -1_773, 4_130),
    (2, 0, 0, 2, -1_595, 0),
    (4, -1, -1, 0, 1_215, -3_958),
    (0, 0, 2, 2, -1_110, 0),
    (3, 0, -1, 0, -892, 3_258),
    (2, 1, 1, 0, -810, 2_616),
    (4, -1, -2, 0, 759, -1_897),
    (0, 2, -1, 0, -713, -2_117),
    (2, 2, -1, 0, -700, 2_354),
    (2, 1, -2, 0, 691, 0),
    (2, -1, 0, -2, 596, 0),
    (4, 0, 1, 0, 549, -1_423),
    (0, 0, 4, 0, 537, -1_117),
    (4, -1, 0, 0, 520, -1_571),
    (1, 0, -2, 0, -487, -1_739),
    (2, 1, 0, -2, -399, 0),
    (0, 0, 2, -2, -381, -4_421),
    (1, 1, 1, 0, 351, 0),
    (3, 0, -2, 0, -340, 0),
    (4, 0, -3, 0, 330, 0),
    (2, -1, 2, 0, 327, 0),
    (0, 2, 1, 0, -323, 1_165),
    (1, 1, -1, 0, 299, 0),
    (2, 0, 3, 0, 294, 0),
    (2, 0, -1, -2, 0, 8_752),
];

/// Periodic terms of Meeus Table 47.B: multiples of D, M, M', F, then the Σb coefficient.
const B: [(i8, i8, i8, i8, i32); 60] = [
    (0, 0, 0, 1, 5_128_122),
    (0, 0, 1, 1, 280_602),
    (0, 0, 1, -1, 277_693),
    (2, 0, 0, -1, 173_237),
    (2, 0, -1, 1, 55_413),
    (2, 0, -1, -1, 46_271),
    (2, 0, 0, 1, 32_573),
    (0, 0, 2, 1, 17_198),
    (2, 0, 1, -1, 9_266),
    (0, 0, 2, -1, 8_822),
    (2, -1, 0, -1, 8_216),
    (2, 0, -2, -1, 4_324),
    (2, 0, 1, 1, 4_200),
    (2, 1, 0, -1, -3_359),
    (2, -1, -1, 1, 2_463),
    (2, -1, 0, 1, 2_211),
    (2, -1, -1, -1, 2_065),
    (0, 1, -1, -1, -1_870),
    (4, 0, -1, -1, 1_828),
    (0, 1, 0, 1, -1_794),
    (0, 0, 0, 3, -1_749),
    (0, 1, -1, 1, -1_565),
    (1, 0, 0, 1, -1_491),
    (0, 1, 1, 1, -1_475),
    (0, 1, 1, -1, -1_410),
    (0, 1, 0, -1, -1_344),
    (1, 0, 0, -1, -1_335),
    (0, 0, 3, 1, 1_107),
    (4, 0, 0, -1, 1_021),
    (4, 0, -1, 1, 833),
    (0, 0, 1, -3, 777),
    (4, 0, -2, 1, 671),
    (2, 0, 0, -3, 607),
    (2, 0, 2, -1, 596),
    (2, -1, 1, -1, 491),
    (2, 0, -2, 1, -451),
    (0, 0, 3, -1, 439),
    (2, 0, 2, 1, 422),
    (2, 0, -3, -1, 421),
    (2, 1, -1, 1, -366),
    (2, 1, 0, 1, -351),
    (4, 0, 0, 1, 331),
    (2, -1, 1, 1, 315),
    (2, -2, 0, -1, 302),
    (0, 0, 1, 3, -283),
    (2, 1, 1, -1, -229),
    (1, 1, 0, -1, 223),
    (1, 1, 0, 1, 223),
    (0, 1, -2, -1, -220),
    (2, 1, -1, -1, -220),
    (1, 0, 1, 1, -185),
    (2, -1, -2, -1, 181),
    (0, 1, 2, 1, -177),
    (4, 0, -2, -1, 176),
    (4, -1, -1, -1, 166),
    (1, 0, 1, -1, -164),
    (4, 0, 1, -1, 132),
    (1, 0, -1, -1, -119),
    (4, -1, 0, -1, 115),
    (2, -2, 0, 1, 107),
];

/// The Moon's fundamental arguments in degrees: L', D, M, M', F (Meeus 47.1–47.5).
fn moon_arguments(t: f64) -> (f64, f64, f64, f64, f64) {
    let (t2, t3, t4) = (t * t, t * t * t, t * t * t * t);
    let lp = 218.3164477 + 481267.88123421 * t - 0.0015786 * t2 + t3 / 538841.0 - t4 / 65194000.0;
    let d = 297.8501921 + 445267.1114034 * t - 0.0018819 * t2 + t3 / 545868.0 - t4 / 113065000.0;
    let m = 357.5291092 + 35999.0502909 * t - 0.0001536 * t2 + t3 / 24490000.0;
    let mp = 134.9633964 + 477198.8675055 * t + 0.0087414 * t2 + t3 / 69699.0 - t4 / 14712000.0;
    let f = 93.2720950 + 483202.0175233 * t - 0.0036539 * t2 - t3 / 3526000.0 + t4 / 863310000.0;
    (norm(lp), norm(d), norm(m), norm(mp), norm(f))
}

/// The Moon's geocentric position: ecliptic longitude and latitude (degrees, mean
/// equinox of date, without nutation) and distance in km (Meeus chapter 47).
#[derive(Clone, Copy, Debug)]
pub struct MoonEcliptic {
    pub longitude: f64,
    pub latitude: f64,
    pub distance_km: f64,
}

pub fn moon_ecliptic(t: f64) -> MoonEcliptic {
    let (lp, d, m, mp, f) = moon_arguments(t);
    let e = 1.0 - 0.002516 * t - 0.0000074 * t * t;
    let ecc = |mult: i8| match mult.abs() {
        1 => e,
        2 => e * e,
        _ => 1.0,
    };
    let arg = |a: i8, b: i8, c: i8, g: i8| f64::from(a) * d + f64::from(b) * m + f64::from(c) * mp + f64::from(g) * f;
    let (mut sl, mut sr, mut sb) = (0.0, 0.0, 0.0);
    for &(a, b, c, g, l, r) in &LR {
        let x = arg(a, b, c, g);
        sl += f64::from(l) * ecc(b) * sin(x);
        sr += f64::from(r) * ecc(b) * cos(x);
    }
    for &(a, b, c, g, coef) in &B {
        sb += f64::from(coef) * ecc(b) * sin(arg(a, b, c, g));
    }
    let a1 = 119.75 + 131.849 * t;
    let a2 = 53.09 + 479264.290 * t;
    let a3 = 313.45 + 481266.484 * t;
    sl += 3958.0 * sin(a1) + 1962.0 * sin(lp - f) + 318.0 * sin(a2);
    sb += -2235.0 * sin(lp) + 382.0 * sin(a3) + 175.0 * sin(a1 - f) + 175.0 * sin(a1 + f) + 127.0 * sin(lp - mp)
        - 115.0 * sin(lp + mp);
    MoonEcliptic {
        longitude: norm(lp + sl / 1000000.0),
        latitude: sb / 1000000.0,
        distance_km: 385000.56 + sr / 1000.0,
    }
}

/// The Moon's apparent geocentric right ascension, declination and equatorial horizontal
/// parallax (degrees).
pub fn moon_equatorial(t: f64) -> (Equatorial, f64) {
    let ecl = moon_ecliptic(t);
    let (dpsi, eps) = nutation(t);
    let parallax = (6378.14 / ecl.distance_km).asin() / DEG;
    (to_equatorial(ecl.longitude + dpsi, ecl.latitude, eps), parallax)
}

/// Altitude in degrees of an object for an observer, from its equatorial coordinates.
fn altitude(unix: f64, lat: f64, lon: f64, eq: Equatorial) -> f64 {
    let h = gmst(unix) + lon - eq.ra;
    (sin(lat) * sin(eq.dec) + cos(lat) * cos(eq.dec) * cos(h)).asin() / DEG
}

/// The Sun's geometric altitude (no refraction) at a time and place.
pub fn sun_altitude(unix: f64, lat: f64, lon: f64) -> f64 {
    altitude(unix, lat, lon, sun_equatorial(centuries_tt(unix)))
}

/// The Moon's geocentric altitude and its horizontal parallax.
fn moon_geocentric_altitude(unix: f64, lat: f64, lon: f64) -> (f64, f64) {
    let (eq, parallax) = moon_equatorial(centuries_tt(unix));
    (altitude(unix, lat, lon, eq), parallax)
}

/// The Moon's topocentric altitude (seen from the surface, without refraction).
pub fn moon_altitude(unix: f64, lat: f64, lon: f64) -> f64 {
    let (alt, parallax) = moon_geocentric_altitude(unix, lat, lon);
    alt - parallax * cos(alt)
}

/// The Moon's illuminated fraction (0–1) and its elongation east of the Sun in degrees
/// (0 new, 90 first quarter, 180 full, 270 last quarter). Meeus 48.2, 48.3 and 48.1.
pub fn moon_phase(unix: f64) -> (f64, f64) {
    let t = centuries_tt(unix);
    let moon = moon_ecliptic(t);
    let sun = sun_longitude(t);
    // Earth–Sun distance in km from the mean anomaly (Meeus 25 series, truncated).
    let m = 357.52911 + 35999.05029 * t;
    let r = 149597870.7 * (1.00014 - 0.01671 * cos(m) - 0.00014 * cos(2.0 * m));
    let psi = (cos(moon.latitude) * cos(moon.longitude - sun)).acos();
    let i = (r * psi.sin()).atan2(moon.distance_km - r * psi.cos());
    let illuminated = (1.0 + i.cos()) / 2.0;
    (illuminated, norm(moon.longitude - sun))
}

pub const PHASES: [&str; 8] = [
    "new_moon",
    "waxing_crescent",
    "first_quarter",
    "waxing_gibbous",
    "full_moon",
    "waning_gibbous",
    "last_quarter",
    "waning_crescent",
];

/// Phase name from the elongation. The four principal phases span about half a day on
/// either side of the exact moment (the Moon gains about 12.2° a day on the Sun).
pub fn phase_name(elongation: f64) -> &'static str {
    let e = norm(elongation);
    const HALF: f64 = 6.1;
    for (k, name) in [(0.0, 0), (90.0, 2), (180.0, 4), (270.0, 6), (360.0, 0)] {
        if (e - k).abs() <= HALF {
            return PHASES[name];
        }
    }
    PHASES[match e {
        e if e < 90.0 => 1,
        e if e < 180.0 => 3,
        e if e < 270.0 => 5,
        _ => 7,
    }]
}

/// The altitude at which the Moon's upper limb touches the horizon, for its parallax
/// (Meeus 15.1 with h0 = 0.7275π − 0°34').
fn moon_h0(parallax: f64) -> f64 {
    0.7275 * parallax - 0.5667
}

/// A crossing of an altitude threshold found by sampling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    pub at: i64,
    pub rising: bool,
}

/// Altitude-minus-threshold samples every [`STEP`] seconds over `[start, end]`.
fn sample(start: i64, end: i64, f: impl Fn(f64) -> f64) -> Vec<(i64, f64)> {
    let mut out = Vec::with_capacity(((end - start) / STEP + 2) as usize);
    let mut t = start;
    while t < end {
        out.push((t, f(t as f64)));
        t += STEP;
    }
    out.push((end, f(end as f64)));
    out
}

fn crossings(samples: &[(i64, f64)]) -> Vec<Crossing> {
    samples
        .windows(2)
        .filter(|w| (w[0].1 < 0.0) != (w[1].1 < 0.0))
        .map(|w| {
            let (t0, a) = w[0];
            let (t1, b) = w[1];
            let frac = a / (a - b);
            Crossing { at: t0 + ((t1 - t0) as f64 * frac).round() as i64, rising: b > a }
        })
        .collect()
}

/// The longest interval in `[start, end]` where the Sun is below `threshold`, clipped to
/// the search range. `None` if it never gets that low.
pub fn sun_below(start: i64, end: i64, lat: f64, lon: f64, threshold: f64) -> Option<(i64, i64)> {
    let s = sample(start, end, |t| sun_altitude(t, lat, lon) - threshold);
    let mut best: Option<(i64, i64)> = None;
    let mut open: Option<i64> = if s[0].1 < 0.0 { Some(start) } else { None };
    let mut edges = crossings(&s).into_iter();
    loop {
        let next = edges.next();
        match (open, next) {
            (None, Some(c)) if !c.rising => open = Some(c.at),
            (Some(from), Some(c)) if c.rising => {
                if best.is_none_or(|(a, b)| c.at - from > b - a) {
                    best = Some((from, c.at));
                }
                open = None;
            }
            (Some(from), None) => {
                if best.is_none_or(|(a, b)| end - from > b - a) {
                    best = Some((from, end));
                }
                break;
            }
            (_, None) => break,
            _ => {}
        }
    }
    best.filter(|(a, b)| b > a)
}

/// Sun crossings of a threshold (sunset, dusk, dawn, sunrise) in `[start, end]`.
pub fn sun_events(start: i64, end: i64, lat: f64, lon: f64, threshold: f64) -> Vec<Crossing> {
    crossings(&sample(start, end, |t| sun_altitude(t, lat, lon) - threshold))
}

/// Moonrise and moonset times in `[start, end]`.
pub fn moon_events(start: i64, end: i64, lat: f64, lon: f64) -> Vec<Crossing> {
    crossings(&sample(start, end, |t| {
        let (alt, parallax) = moon_geocentric_altitude(t, lat, lon);
        alt - moon_h0(parallax)
    }))
}

/// Unix seconds from a UTC calendar date and time (proleptic Gregorian).
pub fn unix(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
    // Days from civil (Howard Hinnant's algorithm).
    let y = i64::from(y) - i64::from(mo <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mo = i64::from(mo);
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) * 86400 + i64::from(h) * 3600 + i64::from(mi) * 60
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unix time of a Julian Ephemeris Day (TT), as UT.
    fn from_jde(jde: f64) -> f64 {
        (jde - 2440587.5) * 86400.0 - DELTA_T
    }

    fn close(actual: f64, expected: f64, tol: f64, what: &str) {
        assert!((actual - expected).abs() <= tol, "{what}: {actual} vs {expected} (±{tol})");
    }

    /// Asserts an event within `tol` minutes of a published time.
    fn near(events: &[Crossing], rising: bool, expected: i64, tol_min: i64, what: &str) {
        let hit = events
            .iter()
            .filter(|c| c.rising == rising)
            .min_by_key(|c| (c.at - expected).abs())
            .unwrap_or_else(|| panic!("{what}: no event"));
        assert!((hit.at - expected).abs() <= tol_min * 60, "{what}: off by {} s", hit.at - expected);
    }

    #[test]
    fn calendar_conversion() {
        assert_eq!(unix(1970, 1, 1, 0, 0), 0);
        assert_eq!(unix(2026, 1, 1, 0, 0), 1_767_225_600);
        assert_eq!(unix(2000, 3, 1, 12, 30), 951_913_800);
        close(julian_day(unix(2000, 1, 1, 12, 0) as f64), 2451545.0, 1e-9, "J2000");
    }

    /// Meeus example 12.a: 1987 April 10, 0h UT, GMST 13h10m46.3668s.
    #[test]
    fn sidereal_time() {
        let t = unix(1987, 4, 10, 0, 0) as f64;
        close(gmst(t), (13.0 + 10.0 / 60.0 + 46.3668 / 3600.0) * 15.0, 1e-5, "gmst");
    }

    /// Meeus example 25.a: 1992 October 13, 0h TD.
    #[test]
    fn sun_position() {
        let t = centuries_tt(from_jde(2448908.5));
        close(sun_longitude(t), 199.90895, 0.002, "apparent longitude");
        let eq = sun_equatorial(t);
        close(eq.ra, 198.38083, 0.003, "right ascension");
        close(eq.dec, -7.78507, 0.002, "declination");
    }

    /// Meeus example 47.a: 1992 April 12, 0h TD.
    #[test]
    fn moon_position() {
        let t = centuries_tt(from_jde(2448724.5));
        let ecl = moon_ecliptic(t);
        close(ecl.longitude, 133.162655, 1e-5, "longitude");
        close(ecl.latitude, -3.229126, 1e-5, "latitude");
        close(ecl.distance_km, 368409.7, 0.2, "distance");
        let (eq, parallax) = moon_equatorial(t);
        close(eq.ra, 134.688470, 0.002, "right ascension");
        close(eq.dec, 13.768368, 0.002, "declination");
        close(parallax, 0.991990, 1e-5, "parallax");
    }

    /// Meeus example 48.a: illuminated fraction 0.6786 on 1992 April 12, 0h TD.
    #[test]
    fn moon_illumination_example() {
        let (k, elong) = moon_phase(from_jde(2448724.5));
        close(k, 0.6786, 0.0005, "illuminated fraction");
        assert_eq!(phase_name(elong), "waxing_gibbous");
    }

    /// Published lunar phases (USNO): full 2024-01-25 17:54 UTC, new 2024-01-11 11:57 UTC,
    /// first quarter 2026-06-21 21:55 UTC.
    #[test]
    fn lunar_phases() {
        let (k, e) = moon_phase(unix(2024, 1, 25, 17, 54) as f64);
        close(e, 180.0, 0.3, "full elongation");
        close(k, 1.0, 0.005, "full fraction (the Moon is off the ecliptic)");
        assert_eq!(phase_name(e), "full_moon");
        let (k, e) = moon_phase(unix(2024, 1, 11, 11, 57) as f64);
        close((e + 180.0).rem_euclid(360.0) - 180.0, 0.0, 0.3, "new elongation");
        close(k, 0.0, 0.005, "new fraction");
        assert_eq!(phase_name(e), "new_moon");
        let (k, e) = moon_phase(unix(2026, 6, 21, 21, 55) as f64);
        close(e, 90.0, 0.3, "first quarter elongation");
        close(k, 0.5, 0.01, "first quarter fraction");
        assert_eq!(phase_name(e), "first_quarter");
        assert_eq!(phase_name(45.0), "waxing_crescent");
        assert_eq!(phase_name(135.0), "waxing_gibbous");
        assert_eq!(phase_name(225.0), "waning_gibbous");
        assert_eq!(phase_name(268.0), "last_quarter");
        assert_eq!(phase_name(300.0), "waning_crescent");
        assert_eq!(phase_name(359.0), "new_moon");
    }

    /// New York (40.7128 N, 74.0060 W), 2026-06-21, EDT = UTC−4. USNO: sunrise 05:25,
    /// sunset 20:31 (20:30:xx), end of civil twilight 21:04, moonrise 12:50, moonset 00:29.
    /// Astronomical twilight 03:18 and 22:37.
    #[test]
    fn new_york_solstice() {
        let (lat, lon) = (40.7128, -74.0060);
        let day = unix(2026, 6, 21, 4, 0);
        let (start, end) = (day, day + 86400);
        let rise_set = sun_events(start, end, lat, lon, SUNSET);
        near(&rise_set, true, unix(2026, 6, 21, 9, 25), 2, "sunrise");
        near(&rise_set, false, unix(2026, 6, 22, 0, 31), 2, "sunset");
        near(&sun_events(start, end, lat, lon, CIVIL), false, unix(2026, 6, 22, 1, 4), 2, "civil dusk");
        let astro = sun_events(start, end, lat, lon, ASTRONOMICAL);
        near(&astro, true, unix(2026, 6, 21, 7, 18), 2, "astronomical dawn");
        near(&astro, false, unix(2026, 6, 22, 2, 37), 2, "astronomical dusk");
        let moon = moon_events(start, end, lat, lon);
        near(&moon, true, unix(2026, 6, 21, 16, 50), 3, "moonrise");
        near(&moon, false, unix(2026, 6, 21, 4, 29), 3, "moonset");
    }

    /// New York, 2026-06-01: sunset 20:21 EDT, astronomical darkness 22:23 to 03:25 EDT.
    #[test]
    fn new_york_darkness_window() {
        let (lat, lon) = (40.7128, -74.0060);
        let noon = unix(2026, 6, 1, 17, 0);
        let (a, b) = sun_below(noon, noon + 86400, lat, lon, ASTRONOMICAL).unwrap();
        close(a as f64, unix(2026, 6, 2, 2, 23) as f64, 120.0, "darkness start");
        close(b as f64, unix(2026, 6, 2, 7, 25) as f64, 120.0, "darkness end");
        let set = sun_events(noon, noon + 86400, lat, lon, SUNSET);
        near(&set, false, unix(2026, 6, 2, 0, 21), 2, "sunset");
    }

    /// Greenwich (51.4779 N, 0.0015 W), 2024-01-15 UTC. USNO: sunrise 07:59, sunset 16:20,
    /// moonrise 10:21, moonset 21:50, 21% illuminated waxing crescent. Astronomical
    /// twilight 05:59 and 18:20; nautical 06:39 and 17:40.
    #[test]
    fn greenwich_winter() {
        let (lat, lon) = (51.4779, -0.0015);
        let (start, end) = (unix(2024, 1, 15, 0, 0), unix(2024, 1, 16, 0, 0));
        let sun = sun_events(start, end, lat, lon, SUNSET);
        near(&sun, true, unix(2024, 1, 15, 7, 59), 2, "sunrise");
        near(&sun, false, unix(2024, 1, 15, 16, 20), 2, "sunset");
        let astro = sun_events(start, end, lat, lon, ASTRONOMICAL);
        near(&astro, true, unix(2024, 1, 15, 5, 59), 2, "astronomical dawn");
        near(&astro, false, unix(2024, 1, 15, 18, 20), 2, "astronomical dusk");
        let nautical = sun_events(start, end, lat, lon, NAUTICAL);
        near(&nautical, true, unix(2024, 1, 15, 6, 39), 2, "nautical dawn");
        near(&nautical, false, unix(2024, 1, 15, 17, 40), 2, "nautical dusk");
        let moon = moon_events(start, end, lat, lon);
        near(&moon, true, unix(2024, 1, 15, 10, 21), 3, "moonrise");
        near(&moon, false, unix(2024, 1, 15, 21, 50), 3, "moonset");
        let (k, e) = moon_phase(unix(2024, 1, 15, 12, 0) as f64);
        close(k, 0.21, 0.04, "illumination");
        assert_eq!(phase_name(e), "waxing_crescent");
        // Moon is up at 15:00 (between rise and set) and down at 23:00.
        assert!(moon_altitude(unix(2024, 1, 15, 15, 0) as f64, lat, lon) > 5.0);
        assert!(moon_altitude(unix(2024, 1, 15, 23, 0) as f64, lat, lon) < 0.0);
    }

    /// Oslo (59.9139 N, 10.7522 E) at midsummer has neither astronomical nor nautical
    /// darkness; the Sun still sets (20:43 UTC) and rises (01:53 UTC).
    #[test]
    fn oslo_midsummer() {
        let (lat, lon) = (59.9139, 10.7522);
        let noon = unix(2026, 6, 21, 11, 0);
        assert_eq!(sun_below(noon, noon + 86400, lat, lon, ASTRONOMICAL), None);
        assert_eq!(sun_below(noon, noon + 86400, lat, lon, NAUTICAL), None);
        let sun = sun_events(noon, noon + 86400, lat, lon, SUNSET);
        near(&sun, false, unix(2026, 6, 21, 20, 43), 3, "sunset");
        near(&sun, true, unix(2026, 6, 22, 1, 53), 3, "sunrise");
    }

    /// Polar night: Tromsø-like latitude in midwinter stays below the threshold all day,
    /// and the whole search range is returned.
    #[test]
    fn polar_night() {
        let noon = unix(2025, 12, 21, 11, 0);
        assert_eq!(sun_below(noon, noon + 86400, 80.0, 15.0, CIVIL), Some((noon, noon + 86400)));
    }
}
