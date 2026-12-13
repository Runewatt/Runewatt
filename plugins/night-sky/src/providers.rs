//! Forecast providers, decoded strictly into one hourly record type.
//!
//! - Open-Meteo: <https://open-meteo.com/en/docs> (hourly cloud layers, visibility,
//!   humidity, dew point, wind, gusts, precipitation probability, 250 hPa wind).
//! - meteoblue: <https://docs.meteoblue.com/en/weather-apis/packages-api/introduction>,
//!   OpenAPI at <https://my.meteoblue.com/packages/openapi.json> (`basic-1h`, `clouds-1h`,
//!   `seeing-1h`).
//! - 7Timer! ASTRO: <https://www.7timer.info/doc.php?lang=en> (3-hourly seeing and
//!   transparency classes).

use runewatt_plugin_sdk::serde_json;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// At most this many hourly records are kept (16 days).
pub const MAX_HOURS: usize = 400;

/// One forecast step. `t` is the step's center (Unix seconds, UTC) and `span` its length
/// in seconds. Every value is optional; providers fill what they offer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    pub t: i64,
    pub span: i64,
    /// Total, low, mid and high cloud cover, percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mid: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
    /// Visibility, meters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vis: Option<f64>,
    /// Relative humidity, percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rh: Option<f64>,
    /// Temperature and dew point, °C.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dew: Option<f64>,
    /// Wind and gusts at 10 m, and upper-level (jet stream) wind, m/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gust: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jet: Option<f64>,
    /// Precipitation probability, percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precip: Option<f64>,
    /// Astronomical seeing, arcseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seeing: Option<f64>,
    /// 7Timer! transparency class, 1 (best) to 8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transparency: Option<f64>,
}

impl Hour {
    pub fn covers(&self, at: i64) -> bool {
        at >= self.t - self.span / 2 && at < self.t + self.span - self.span / 2
    }
}

/// Where requests come from, for providers that ask to be identified.
pub const USER_AGENT: &str = "Runewatt (+https://github.com/Runewatt/Runewatt)";

pub const OPEN_METEO_HOURLY: &str = "cloud_cover,cloud_cover_low,cloud_cover_mid,cloud_cover_high,visibility,\
relative_humidity_2m,dew_point_2m,temperature_2m,wind_speed_10m,wind_gusts_10m,precipitation_probability,\
wind_speed_250hPa";

pub const METEOBLUE_PACKAGES: &str = "basic-1h,clouds-1h,seeing-1h";
pub const METEOBLUE_PACKAGES_NO_SEEING: &str = "basic-1h,clouds-1h";

type Series = Option<Vec<Option<f64>>>;

fn check(v: Option<f64>, lo: f64, hi: f64, what: &str) -> Result<Option<f64>, String> {
    match v {
        Some(x) if !x.is_finite() || x < lo || x > hi => Err(format!("The forecast has an invalid {what} value")),
        other => Ok(other),
    }
}

fn at(series: &Series, i: usize) -> Option<f64> {
    series.as_ref().and_then(|s| s.get(i).copied().flatten())
}

fn lengths_match(n: usize, series: &[&Series]) -> bool {
    series.iter().all(|s| s.as_ref().is_none_or(|v| v.len() == n))
}

/// Ranges shared by all providers.
fn validated(h: Hour) -> Result<Hour, String> {
    Ok(Hour {
        cloud: check(h.cloud, 0.0, 100.0, "cloud cover")?,
        low: check(h.low, 0.0, 100.0, "low cloud")?,
        mid: check(h.mid, 0.0, 100.0, "mid cloud")?,
        high: check(h.high, 0.0, 100.0, "high cloud")?,
        vis: check(h.vis, 0.0, 1000000.0, "visibility")?,
        rh: check(h.rh, 0.0, 100.0, "humidity")?,
        temp: check(h.temp, -100.0, 70.0, "temperature")?,
        dew: check(h.dew, -100.0, 70.0, "dew point")?,
        wind: check(h.wind, 0.0, 150.0, "wind")?,
        gust: check(h.gust, 0.0, 200.0, "gust")?,
        jet: check(h.jet, 0.0, 250.0, "upper wind")?,
        precip: check(h.precip, 0.0, 100.0, "precipitation probability")?,
        seeing: check(h.seeing, 0.0, 20.0, "seeing")?,
        transparency: check(h.transparency, 1.0, 8.0, "transparency")?,
        ..h
    })
}

/// Dew point from temperature and relative humidity (Magnus formula, Alduchov and
/// Eskridge coefficients).
pub fn dew_point(temp: f64, rh: f64) -> f64 {
    let (a, b) = (17.625, 243.04);
    let g = (rh.max(1.0) / 100.0).ln() + a * temp / (b + temp);
    b * g / (a - g)
}

#[derive(Deserialize)]
struct OpenMeteo {
    hourly_units: HashMap<String, String>,
    hourly: OpenMeteoHourly,
}

#[derive(Deserialize)]
struct OpenMeteoHourly {
    time: Vec<i64>,
    #[serde(default)]
    cloud_cover: Series,
    #[serde(default)]
    cloud_cover_low: Series,
    #[serde(default)]
    cloud_cover_mid: Series,
    #[serde(default)]
    cloud_cover_high: Series,
    #[serde(default)]
    visibility: Series,
    #[serde(default)]
    relative_humidity_2m: Series,
    #[serde(default)]
    dew_point_2m: Series,
    #[serde(default)]
    temperature_2m: Series,
    #[serde(default)]
    wind_speed_10m: Series,
    #[serde(default)]
    wind_gusts_10m: Series,
    #[serde(default)]
    precipitation_probability: Series,
    #[serde(default, rename = "wind_speed_250hPa")]
    wind_speed_250hpa: Series,
}

/// Decodes an Open-Meteo `/v1/forecast` response requested with `timeformat=unixtime`
/// and `wind_speed_unit=ms`.
pub fn open_meteo(body: &[u8]) -> Result<Vec<Hour>, String> {
    let r: OpenMeteo =
        serde_json::from_slice(body).map_err(|_| "Open-Meteo sent an unexpected response".to_string())?;
    let units = &r.hourly_units;
    for (key, want) in [
        ("cloud_cover", "%"),
        ("cloud_cover_low", "%"),
        ("cloud_cover_mid", "%"),
        ("cloud_cover_high", "%"),
        ("visibility", "m"),
        ("relative_humidity_2m", "%"),
        ("dew_point_2m", "°C"),
        ("temperature_2m", "°C"),
        ("wind_speed_10m", "m/s"),
        ("wind_gusts_10m", "m/s"),
        ("precipitation_probability", "%"),
        ("wind_speed_250hPa", "m/s"),
    ] {
        if units.get(key).is_some_and(|u| u != want) {
            return Err("Open-Meteo sent different units than requested".into());
        }
    }
    let h = &r.hourly;
    let n = h.time.len();
    if n == 0 || n > MAX_HOURS {
        return Err("Open-Meteo sent no usable forecast hours".into());
    }
    let all = [
        &h.cloud_cover,
        &h.cloud_cover_low,
        &h.cloud_cover_mid,
        &h.cloud_cover_high,
        &h.visibility,
        &h.relative_humidity_2m,
        &h.dew_point_2m,
        &h.temperature_2m,
        &h.wind_speed_10m,
        &h.wind_gusts_10m,
        &h.precipitation_probability,
        &h.wind_speed_250hpa,
    ];
    if !lengths_match(n, &all) || h.time.windows(2).any(|w| w[1] <= w[0]) {
        return Err("Open-Meteo sent an inconsistent forecast".into());
    }
    (0..n)
        .map(|i| {
            validated(Hour {
                t: h.time[i],
                span: 3600,
                cloud: at(&h.cloud_cover, i),
                low: at(&h.cloud_cover_low, i),
                mid: at(&h.cloud_cover_mid, i),
                high: at(&h.cloud_cover_high, i),
                vis: at(&h.visibility, i),
                rh: at(&h.relative_humidity_2m, i),
                temp: at(&h.temperature_2m, i),
                dew: at(&h.dew_point_2m, i),
                wind: at(&h.wind_speed_10m, i),
                gust: at(&h.wind_gusts_10m, i),
                jet: at(&h.wind_speed_250hpa, i),
                precip: at(&h.precipitation_probability, i),
                seeing: None,
                transparency: None,
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct Meteoblue {
    #[serde(default)]
    units: HashMap<String, serde_json::Value>,
    data_1h: MeteoblueHourly,
}

#[derive(Deserialize)]
struct MeteoblueHourly {
    time: Vec<serde_json::Value>,
    #[serde(default)]
    totalcloudcover: Series,
    #[serde(default)]
    lowclouds: Series,
    #[serde(default)]
    midclouds: Series,
    #[serde(default)]
    highclouds: Series,
    #[serde(default)]
    visibility: Series,
    #[serde(default)]
    relativehumidity: Series,
    #[serde(default)]
    temperature: Series,
    #[serde(default)]
    windspeed: Series,
    #[serde(default)]
    precipitation_probability: Series,
    #[serde(default)]
    seeing_arcsec: Series,
    #[serde(default)]
    jetstream: Series,
}

fn meteoblue_time(v: &serde_json::Value) -> Option<i64> {
    // `timeformat=timestamp_utc` gives Unix seconds; ISO 8601 is accepted as a fallback.
    v.as_i64().or_else(|| {
        let s = v.as_str()?;
        chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp()).or_else(|| {
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M")
                .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M"))
                .ok()
                .map(|d| d.and_utc().timestamp())
        })
    })
}

/// The `error_message` of a meteoblue error body, if any.
pub fn meteoblue_error(body: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    let msg = v.get("error_message")?.as_str()?;
    Some(msg.chars().filter(|c| !c.is_control()).take(160).collect())
}

/// Decodes a meteoblue packages response for `basic-1h,clouds-1h[,seeing-1h]` requested
/// with `timeformat=timestamp_utc` and the default metric units.
pub fn meteoblue(body: &[u8]) -> Result<Vec<Hour>, String> {
    let r: Meteoblue = serde_json::from_slice(body).map_err(|_| "meteoblue sent an unexpected response".to_string())?;
    let unit = |k: &str| r.units.get(k).and_then(|v| v.as_str()).map(str::to_ascii_lowercase);
    if unit("temperature").is_some_and(|u| !matches!(u.as_str(), "c" | "°c"))
        || unit("windspeed").is_some_and(|u| !matches!(u.as_str(), "ms-1" | "m/s"))
    {
        return Err("meteoblue sent different units than requested".into());
    }
    let vis_scale = if unit("visibility").as_deref() == Some("km") { 1000.0 } else { 1.0 };
    let h = &r.data_1h;
    let n = h.time.len();
    if n == 0 || n > MAX_HOURS {
        return Err("meteoblue sent no usable forecast hours".into());
    }
    let all = [
        &h.totalcloudcover,
        &h.lowclouds,
        &h.midclouds,
        &h.highclouds,
        &h.visibility,
        &h.relativehumidity,
        &h.temperature,
        &h.windspeed,
        &h.precipitation_probability,
        &h.seeing_arcsec,
        &h.jetstream,
    ];
    let times: Option<Vec<i64>> = h.time.iter().map(meteoblue_time).collect();
    let Some(times) = times.filter(|t| t.windows(2).all(|w| w[1] > w[0])) else {
        return Err("meteoblue sent unreadable forecast times".into());
    };
    if !lengths_match(n, &all) {
        return Err("meteoblue sent an inconsistent forecast".into());
    }
    if h.totalcloudcover.is_none() && h.lowclouds.is_none() {
        return Err("meteoblue sent no cloud forecast. Check that the key includes the clouds package".into());
    }
    (0..n)
        .map(|i| {
            let (temp, rh) = (at(&h.temperature, i), at(&h.relativehumidity, i));
            validated(Hour {
                t: times[i],
                span: 3600,
                cloud: at(&h.totalcloudcover, i),
                low: at(&h.lowclouds, i),
                mid: at(&h.midclouds, i),
                high: at(&h.highclouds, i),
                vis: at(&h.visibility, i).map(|v| v * vis_scale),
                rh,
                temp,
                dew: temp.zip(rh).filter(|(_, rh)| *rh > 0.0).map(|(t, rh)| dew_point(t, rh)),
                wind: at(&h.windspeed, i),
                gust: None,
                jet: at(&h.jetstream, i),
                precip: at(&h.precipitation_probability, i),
                seeing: at(&h.seeing_arcsec, i),
                transparency: None,
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct SevenTimer {
    init: String,
    dataseries: Vec<SevenTimerPoint>,
}

#[derive(Deserialize)]
struct SevenTimerPoint {
    timepoint: i64,
    #[serde(default)]
    cloudcover: Option<i64>,
    #[serde(default)]
    seeing: Option<i64>,
    #[serde(default)]
    transparency: Option<i64>,
}

/// Midpoints of 7Timer!'s cloud cover classes 1–9, percent.
const SEVEN_TIMER_CLOUD: [f64; 9] = [3.0, 12.5, 25.0, 37.5, 50.0, 62.5, 75.0, 87.5, 97.0];
/// Midpoints of 7Timer!'s seeing classes 1–8, arcseconds.
const SEVEN_TIMER_SEEING: [f64; 8] = [0.4, 0.625, 0.875, 1.125, 1.375, 1.75, 2.25, 2.75];

fn class(v: Option<i64>, max: i64) -> Option<usize> {
    v.filter(|c| (1..=max).contains(c)).map(|c| c as usize)
}

/// Decodes a 7Timer! ASTRO JSON response (`output=json`, `tzshift=0`). `init` is the
/// model run as `YYYYMMDDHH` in UTC and each `timepoint` is hours after it; missing values
/// are -9999.
pub fn seven_timer(body: &[u8]) -> Result<Vec<Hour>, String> {
    let r: SevenTimer = serde_json::from_slice(body).map_err(|_| "7Timer! sent an unexpected response".to_string())?;
    let digits = |a: usize, b: usize| r.init.get(a..b).and_then(|s| s.parse::<u32>().ok());
    let init = match (r.init.len(), digits(0, 4), digits(4, 6), digits(6, 8), digits(8, 10)) {
        (10, Some(y), Some(m), Some(d), Some(h)) if (1..=12).contains(&m) && (1..=31).contains(&d) && h < 24 => {
            crate::astro::unix(y as i32, m, d, h, 0)
        }
        _ => return Err("7Timer! sent an unreadable model time".into()),
    };
    if r.dataseries.is_empty() || r.dataseries.len() > MAX_HOURS {
        return Err("7Timer! sent no usable forecast".into());
    }
    let mut out = Vec::with_capacity(r.dataseries.len());
    for p in &r.dataseries {
        if !(0..=400).contains(&p.timepoint) || out.last().is_some_and(|h: &Hour| h.t >= init + p.timepoint * 3600) {
            return Err("7Timer! sent an inconsistent forecast".into());
        }
        out.push(Hour {
            t: init + p.timepoint * 3600,
            span: 3 * 3600,
            cloud: class(p.cloudcover, 9).map(|c| SEVEN_TIMER_CLOUD[c - 1]),
            seeing: class(p.seeing, 8).map(|c| SEVEN_TIMER_SEEING[c - 1]),
            transparency: class(p.transparency, 8).map(|c| c as f64),
            ..Hour::default()
        });
    }
    Ok(out)
}

/// Fills seeing and transparency (and clouds, where the main forecast has none) from a
/// coarser supplementary forecast.
pub fn merge_supplement(hours: &mut [Hour], extra: &[Hour]) {
    for h in hours.iter_mut() {
        let Some(x) = extra.iter().find(|x| x.covers(h.t)) else {
            continue;
        };
        if h.seeing.is_none() {
            h.seeing = x.seeing;
        }
        if h.transparency.is_none() {
            h.transparency = x.transparency;
        }
        if h.cloud.is_none() && h.low.is_none() {
            h.cloud = x.cloud;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_meteo_decodes_and_checks_units() {
        let body = br#"{"utc_offset_seconds":0,"hourly_units":{"time":"unixtime","cloud_cover":"%","visibility":"m",
            "dew_point_2m":"\u00b0C","temperature_2m":"\u00b0C","wind_speed_10m":"m/s","wind_speed_250hPa":"m/s"},
            "hourly":{"time":[1767225600,1767229200],"cloud_cover":[10,null],"cloud_cover_low":[5,100],
            "cloud_cover_mid":[0,0],"cloud_cover_high":[20,0],"visibility":[24140,null],"relative_humidity_2m":[80,99],
            "dew_point_2m":[1.5,2.0],"temperature_2m":[4.0,2.1],"wind_speed_10m":[2.5,3.0],"wind_gusts_10m":[5.0,6.0],
            "precipitation_probability":[0,null],"wind_speed_250hPa":[30.0,null]}}"#;
        let h = open_meteo(body).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].t, 1_767_225_600);
        assert_eq!(h[0].cloud, Some(10.0));
        assert_eq!(h[0].jet, Some(30.0));
        assert_eq!(h[1].cloud, None);
        assert_eq!(h[1].low, Some(100.0));
        let kmh = String::from_utf8_lossy(body).replace(r#""wind_speed_10m":"m/s""#, r#""wind_speed_10m":"km/h""#);
        assert!(open_meteo(kmh.as_bytes()).is_err());
        let short = String::from_utf8_lossy(body).replace("[10,null]", "[10]");
        assert!(open_meteo(short.as_bytes()).is_err());
        let bad = String::from_utf8_lossy(body).replace("[5,100]", "[5,140]");
        assert!(open_meteo(bad.as_bytes()).is_err());
    }

    #[test]
    fn meteoblue_decodes_packages() {
        let body = br#"{"metadata":{"name":"","latitude":47.56,"longitude":7.57,"height":279,"utc_timeoffset":1.0},
            "units":{"time":"YYYY-MM-DD hh:mm","temperature":"C","windspeed":"ms-1","relativehumidity":"percent",
            "visibility":"m","cloudcover":"percent"},
            "data_1h":{"time":[1767225600,1767229200],"temperature":[2.0,1.0],"relativehumidity":[70,95],
            "windspeed":[1.2,2.0],"precipitation_probability":[0,10],"totalcloudcover":[0,40],"lowclouds":[0,30],
            "midclouds":[0,5],"highclouds":[0,10],"visibility":[30000,8000],"seeing_arcsec":[0.9,1.6],
            "seeing1":[4,2],"jetstream":[22.0,41.0]}}"#;
        let h = meteoblue(body).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].seeing, Some(1.6));
        assert_eq!(h[1].jet, Some(41.0));
        assert_eq!(h[1].low, Some(30.0));
        // Magnus: 2 °C at 70% has a dew point near −2.8 °C.
        assert!((h[0].dew.unwrap() + 2.8).abs() < 0.2, "{:?}", h[0].dew);
        let f = String::from_utf8_lossy(body).replace(r#""temperature":"C""#, r#""temperature":"F""#);
        assert!(meteoblue(f.as_bytes()).is_err());
        let iso = String::from_utf8_lossy(body)
            .replace("[1767225600,1767229200]", r#"["2026-01-01T00:00:00Z","2026-01-01 01:00"]"#);
        assert_eq!(meteoblue(iso.as_bytes()).unwrap()[1].t, 1_767_229_200);
        assert_eq!(
            meteoblue_error(br#"{"error":true,"error_message":"API key invalid"}"#).as_deref(),
            Some("API key invalid")
        );
    }

    #[test]
    fn seven_timer_decodes_classes() {
        let body = br#"{"product":"astro","init":"2026010112","dataseries":[
            {"timepoint":3,"cloudcover":1,"seeing":3,"transparency":2,"lifted_index":10,"rh2m":2,
             "wind10m":{"direction":"N","speed":2},"temp2m":3,"prec_type":"none"},
            {"timepoint":6,"cloudcover":9,"seeing":-9999,"transparency":8,"lifted_index":10,"rh2m":2,
             "wind10m":{"direction":"N","speed":2},"temp2m":3,"prec_type":"rain"}]}"#;
        let h = seven_timer(body).unwrap();
        assert_eq!(h[0].t, crate::astro::unix(2026, 1, 1, 15, 0));
        assert_eq!(h[0].span, 10800);
        assert_eq!(h[0].seeing, Some(0.875));
        assert_eq!(h[0].transparency, Some(2.0));
        assert_eq!(h[1].seeing, None);
        assert_eq!(h[1].cloud, Some(97.0));
        assert!(seven_timer(br#"{"init":"20261","dataseries":[]}"#).is_err());

        let mut hours = vec![
            Hour { t: crate::astro::unix(2026, 1, 1, 14, 0), span: 3600, low: Some(0.0), ..Hour::default() },
            Hour { t: crate::astro::unix(2026, 1, 1, 17, 0), span: 3600, ..Hour::default() },
            Hour { t: crate::astro::unix(2026, 1, 2, 17, 0), span: 3600, ..Hour::default() },
        ];
        merge_supplement(&mut hours, &h);
        assert_eq!(hours[0].seeing, Some(0.875));
        assert_eq!(hours[0].cloud, None, "the main forecast's layers win");
        assert_eq!(hours[1].cloud, Some(97.0));
        assert_eq!(hours[2], Hour { t: hours[2].t, span: 3600, ..Hour::default() });
    }

    #[test]
    fn dew_point_matches_tables() {
        // 20 °C at 50% → 9.3 °C; 0 °C at 100% → 0 °C.
        assert!((dew_point(20.0, 50.0) - 9.26).abs() < 0.1);
        assert!(dew_point(0.0, 100.0).abs() < 0.01);
    }
}
