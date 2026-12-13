//! Simulated forecast services for the night sky plugin, shaped after their documented
//! responses: Open-Meteo's `/v1/forecast` with hourly cloud layers (`timeformat=unixtime`,
//! `wind_speed_unit=ms`), meteoblue's packages API (`basic-1h,clouds-1h[,seeing-1h]` with
//! `timeformat=timestamp_utc`, errors as `{"error":true,"error_message":…}`) and 7Timer!'s
//! ASTRO product (JSON sent as `text/html`, 3-hour steps after a `YYYYMMDDHH` model run).

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct State {
    /// First forecast hour, Unix seconds (a whole hour).
    pub start: i64,
    pub hours: usize,
    /// Low cloud cover for every hour, percent.
    pub low_cloud: f64,
    /// 7Timer! seeing class (1 best, 8 worst) for every step.
    pub seeing_class: i64,
    pub meteoblue_key: String,
    /// The meteoblue key includes the `seeing-1h` package.
    pub meteoblue_seeing: bool,
    /// Answer every request with this status instead.
    pub status: Option<u16>,
    pub requests: Vec<Req>,
}

#[derive(Clone)]
pub struct SkyServices(pub Arc<Mutex<State>>);

impl SkyServices {
    /// Clear skies for eight days from the whole hour before `now`.
    pub fn new(now: i64) -> Self {
        SkyServices(Arc::new(Mutex::new(State {
            start: now.div_euclid(3600) * 3600 - 6 * 3600,
            hours: 8 * 24,
            low_cloud: 0.0,
            seeing_class: 2,
            meteoblue_key: "mb-test-key".into(),
            meteoblue_seeing: true,
            status: None,
            requests: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Requests made to one host.
    pub fn requests_to(&self, host: &str) -> Vec<Req> {
        self.state().requests.iter().filter(|r| r.host == host).cloned().collect()
    }

    fn times(s: &State) -> Vec<i64> {
        (0..s.hours as i64).map(|i| s.start + i * 3600).collect()
    }

    fn open_meteo(s: &State) -> Value {
        let n = s.hours;
        let fill = |v: f64| vec![json!(v); n];
        json!({
            "latitude": 40.71, "longitude": -74.0, "utc_offset_seconds": 0, "timezone": "GMT",
            "hourly_units": {
                "time": "unixtime", "cloud_cover": "%", "cloud_cover_low": "%", "cloud_cover_mid": "%",
                "cloud_cover_high": "%", "visibility": "m", "relative_humidity_2m": "%", "dew_point_2m": "°C",
                "temperature_2m": "°C", "wind_speed_10m": "m/s", "wind_gusts_10m": "m/s",
                "precipitation_probability": "%", "wind_speed_250hPa": "m/s"
            },
            "hourly": {
                "time": Self::times(s), "cloud_cover": fill(s.low_cloud), "cloud_cover_low": fill(s.low_cloud),
                "cloud_cover_mid": fill(0.0), "cloud_cover_high": fill(0.0), "visibility": fill(24140.0),
                "relative_humidity_2m": fill(60.0), "dew_point_2m": fill(-8.0), "temperature_2m": fill(0.0),
                "wind_speed_10m": fill(2.0), "wind_gusts_10m": fill(4.0), "precipitation_probability": fill(0.0),
                "wind_speed_250hPa": fill(20.0)
            }
        })
    }

    fn meteoblue(s: &State, seeing: bool) -> Value {
        let n = s.hours;
        let fill = |v: f64| vec![json!(v); n];
        let mut data = json!({
            "time": Self::times(s), "temperature": fill(0.0), "relativehumidity": fill(60.0), "windspeed": fill(2.0),
            "precipitation_probability": fill(0.0), "totalcloudcover": fill(s.low_cloud), "lowclouds": fill(s.low_cloud),
            "midclouds": fill(0.0), "highclouds": fill(0.0), "visibility": fill(30000.0)
        });
        if seeing {
            data["seeing_arcsec"] = json!(fill(0.9));
            data["seeing1"] = json!(vec![4; n]);
            data["jetstream"] = json!(fill(18.0));
        }
        json!({
            "metadata": {"name": "", "latitude": 40.71, "longitude": -74.01, "height": 10, "timezone_abbrevation": "UTC",
                "utc_timeoffset": 0.0, "modelrun_utc": "2026-01-01 00:00", "modelrun_updatetime_utc": "2026-01-01 03:00"},
            "units": {"time": "YYYY-MM-DD hh:mm", "temperature": "C", "windspeed": "ms-1", "relativehumidity": "percent",
                "precipitation_probability": "percent", "cloudcover": "percent", "visibility": "m"},
            "data_1h": data
        })
    }

    fn seven_timer(s: &State) -> Value {
        let init = s.start.div_euclid(10800) * 10800;
        let days = init.div_euclid(86400);
        // Civil date of the model run (Howard Hinnant's algorithm).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        let h = init.rem_euclid(86400) / 3600;
        let series: Vec<Value> = (1..=24)
            .map(|i| {
                json!({"timepoint": i * 3, "cloudcover": 1, "seeing": s.seeing_class, "transparency": 2,
                    "lifted_index": 10, "rh2m": 2, "wind10m": {"direction": "W", "speed": 2}, "temp2m": 0, "prec_type": "none"})
            })
            .collect();
        json!({"product": "astro", "init": format!("{y:04}{m:02}{d:02}{h:02}"), "dataseries": series})
    }
}

impl FakeHttp for SkyServices {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.clone());
        if let Some(status) = s.status {
            return Resp::json(status, &json!({"error": true, "reason": "Simulated failure"}));
        }
        match r.host.as_str() {
            "api.open-meteo.com" if r.is("GET", "/v1/forecast") => {
                if r.q("timeformat") != Some("unixtime") || r.q("wind_speed_unit") != Some("ms") {
                    return Resp::json(400, &json!({"error": true, "reason": "unexpected request"}));
                }
                Resp::json(200, &Self::open_meteo(&s))
            }
            "my.meteoblue.com" if r.method == "GET" && r.path.starts_with("/packages/") => {
                if r.q("apikey") != Some(s.meteoblue_key.as_str()) {
                    return Resp::json(401, &json!({"error": true, "error_message": "API key invalid"}));
                }
                let packages = r.path["/packages/".len()..].replace("%2C", ",").replace("%2c", ",");
                let wants_seeing = packages.split(',').any(|p| p == "seeing-1h");
                if wants_seeing && !s.meteoblue_seeing {
                    return Resp::json(403, &json!({"error": true, "error_message": "Package seeing-1h not licensed"}));
                }
                Resp::json(200, &Self::meteoblue(&s, wants_seeing))
            }
            "www.7timer.info" if r.is("GET", "/bin/astro.php") => Resp {
                status: 200,
                headers: vec![("content-type".into(), "text/html".into())],
                body: Self::seven_timer(&s).to_string().into_bytes(),
            },
            _ => Resp::not_found(),
        }
    }
}
