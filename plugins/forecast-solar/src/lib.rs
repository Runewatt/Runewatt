//! Solar production forecast from Forecast.Solar's free public API: one request per array
//! (Forecast.Solar calls them planes), at the home's location, kept within the free limit of
//! twelve requests an hour per internet address.
mod forecast;

use forecast::{Plane, Total};
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::{
    entity, host_info,
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use serde::{Deserialize, Serialize};

const DOMAIN: &str = "forecast_solar";
const STORE: &str = "forecast-v1";
const MAX_ARRAYS: usize = 4;
/// A forecast older than this is not shown.
const STALE_S: i64 = 24 * 3600;
/// The free plan's window when an answer does not say.
const LIMIT_PERIOD_S: u64 = 3600;
const ATTRIBUTION: &str = "Solar forecast by Forecast.Solar";
const NO_PERMISSION: &str = "Allow internet access in this plugin's permissions, then check again";
const NO_LOCATION: &str = "Set the home location in Settings and allow this plugin to read it";
const NO_ARRAYS: &str = "Add your solar arrays in this plugin's settings: a name, tilt, direction and size for each";

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Array {
    name: String,
    declination: f64,
    azimuth: f64,
    kwp: f64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    arrays: Vec<Array>,
    #[serde(default = "default_refresh")]
    refresh_minutes: u32,
}
fn default_refresh() -> u32 {
    60
}

impl Settings {
    fn read(config: Config) -> Result<Self> {
        let mut c: Self = config.de().map_err(|_| Error::invalid("Check the solar forecast settings"))?;
        if c.arrays.len() > MAX_ARRAYS {
            return Err(Error::invalid("Forecast.Solar's free plan allows up to four arrays"));
        }
        for a in &mut c.arrays {
            a.name = a.name.trim().to_owned();
            if a.name.is_empty() || a.name.chars().count() > 40 {
                return Err(Error::invalid("Give each array a name of up to 40 characters"));
            }
            if !(0.0..=90.0).contains(&a.declination) {
                return Err(Error::invalid(format!("{}: the tilt must be 0 (flat) to 90 (upright) degrees", a.name)));
            }
            if !(-180.0..=180.0).contains(&a.azimuth) {
                return Err(Error::invalid(format!(
                    "{}: the direction must be -180 to 180 degrees (-90 east, 0 south, 90 west)",
                    a.name
                )));
            }
            if !(a.kwp > 0.0 && a.kwp <= 10_000.0) {
                return Err(Error::invalid(format!("{}: enter the array's peak power in kWp, above 0", a.name)));
            }
        }
        let mut names: Vec<String> = c.arrays.iter().map(|a| a.name.to_lowercase()).collect();
        names.sort();
        if names.windows(2).any(|w| w[0] == w[1]) {
            return Err(Error::invalid("Give each array its own name"));
        }
        if !(30..=1440).contains(&c.refresh_minutes) {
            return Err(Error::invalid("Refresh every 30 to 1440 minutes"));
        }
        Ok(c)
    }

    /// Seconds between refreshes: at least ten minutes per array, so a refresh of every array
    /// stays at six requests an hour, half the free limit.
    fn interval_s(&self) -> i64 {
        let floor = 10 * self.arrays.len().max(1) as u32;
        i64::from(self.refresh_minutes.max(floor)) * 60
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Location {
    lat: f64,
    lon: f64,
}

/// The home location from `zone.home`, if this plugin may read it.
fn home_location() -> Option<Location> {
    let state = entity::get_state("zone.home").ok().flatten()?;
    let attrs: Value = serde_json::from_str(&state.attributes).ok()?;
    let lat = attrs.get("latitude")?.as_f64()?;
    let lon = attrs.get("longitude")?.as_f64()?;
    let valid = (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) && (lat, lon) != (0.0, 0.0);
    valid.then_some(Location { lat, lon })
}

/// The request path of an array at a location. Coordinates are rounded to two decimals
/// (about a kilometer), plenty for a sunshine forecast.
fn path_of(a: &Array, loc: Location) -> String {
    let kwp = (a.kwp * 1000.0).round() / 1000.0;
    format!("{:.2}/{:.2}/{}/{}/{kwp}", loc.lat, loc.lon, a.declination.round(), a.azimuth.round())
}

#[derive(Clone, Serialize, Deserialize)]
struct Cached {
    /// The request path, which is everything the forecast depends on.
    key: String,
    /// When it was fetched, Unix seconds.
    fetched: i64,
    plane: Plane,
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    planes: Vec<Cached>,
    failures: u8,
    error: Option<String>,
    /// No request before this, after a failure (Unix ms).
    backoff_until: u64,
    /// No request before this: the free limit is used up (Unix ms).
    limited_until: u64,
    /// Requests left in the current window, as last reported.
    remaining: Option<u32>,
}

impl Cache {
    fn valid(&self) -> bool {
        self.planes.len() <= 2 * MAX_ARRAYS
            && self.planes.iter().all(|p| p.key.len() <= 128 && p.plane.valid())
            && self.error.as_ref().is_none_or(|s| s.len() <= 1024)
    }

    fn plane(&self, key: &str) -> Option<&Cached> {
        self.planes.iter().find(|p| p.key == key)
    }
}

/// A short, stable offset for this home, so homes don't all ask at the same moment.
fn jitter_s(seed: &str) -> i64 {
    let hash = seed.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    (hash % 300) as i64
}

/// A delay or a moment given in a header: seconds, Unix seconds, or a date. Unix ms.
fn header_deadline(value: Option<&str>, now_ms: u64) -> Option<u64> {
    let v = value?.trim();
    if let Ok(n) = v.parse::<u64>() {
        let at = if n > 1_000_000_000 { n.saturating_mul(1000) } else { now_ms.saturating_add(n.saturating_mul(1000)) };
        return Some(at);
    }
    let t = chrono::DateTime::parse_from_rfc3339(v).or_else(|_| chrono::DateTime::parse_from_rfc2822(v)).ok()?;
    u64::try_from(t.timestamp_millis()).ok()
}

fn round(x: f64, places: i32) -> f64 {
    let f = 10f64.powi(places);
    (x * f).round() / f
}

enum Failure {
    /// The free limit is used up; wait until then (Unix ms).
    Limited(u64, String),
    Other(String),
}

struct Entities {
    today: Entity,
    tomorrow: Entity,
    power: Entity,
    peak: Entity,
    status: Entity,
}

impl Entities {
    fn register() -> Result<Self> {
        let sensor = |key: &str| EntityDescription::new("sensor", key).translation_key(key);
        let energy = |key: &str| sensor(key).device_class("energy").unit("kWh").icon("mdi:solar-power-variant");
        let reg = |d: EntityDescription| Entity::register(d, "unknown", json!({}));
        Ok(Self {
            today: reg(energy("energy_today"))?,
            tomorrow: reg(energy("energy_tomorrow"))?,
            power: reg(sensor("power_now").device_class("power").unit("W").icon("mdi:solar-power"))?,
            peak: reg(sensor("peak_time_today").device_class("timestamp").icon("mdi:sun-clock"))?,
            status: Entity::register(
                EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
                "installed",
                json!({}),
            )?,
        })
    }

    fn forecasts(&mut self) -> [&mut Entity; 4] {
        [&mut self.today, &mut self.tomorrow, &mut self.power, &mut self.peak]
    }
}

struct ForecastSolar {
    settings: Option<Settings>,
    config_error: Option<String>,
    location: Option<Location>,
    cache: Cache,
    ents: Entities,
}

impl ForecastSolar {
    fn load_cache() -> Cache {
        storage::get(STORE)
            .ok()
            .flatten()
            .filter(|b| b.len() <= 256 * 1024)
            .and_then(|b| serde_json::from_slice::<Cache>(&b).ok())
            .filter(Cache::valid)
            .unwrap_or_default()
    }

    fn save(&self) {
        if storage::set_json(STORE, &self.cache).is_err() {
            warn!("Could not save the solar forecast; the request limit may not survive a restart");
        }
    }

    fn arrays(&self) -> &[Array] {
        self.settings.as_ref().map_or(&[], |s| &s.arrays)
    }

    /// Each array with its request path, when the location is known.
    fn keyed(&self) -> Vec<(&Array, String)> {
        let Some(loc) = self.location else { return vec![] };
        self.arrays().iter().map(|a| (a, path_of(a, loc))).collect()
    }

    /// Request paths whose forecast is missing or due for a refresh, each once.
    fn due(&self, now_s: i64) -> Vec<String> {
        let Some(cfg) = &self.settings else { return vec![] };
        let mut out: Vec<String> = vec![];
        for (_, key) in self.keyed() {
            let fresh = self
                .cache
                .plane(&key)
                .is_some_and(|p| p.fetched <= now_s + 60 && now_s < p.fetched + cfg.interval_s() + jitter_s(&key));
            if !fresh && !out.contains(&key) {
                out.push(key);
            }
        }
        out
    }

    /// The forecast of every array, when each has one that is not stale.
    fn total(&self, now_s: i64) -> Option<Total<'_>> {
        let keyed = self.keyed();
        if keyed.is_empty() {
            return None;
        }
        let planes = keyed
            .iter()
            .map(|(_, key)| self.cache.plane(key).filter(|p| now_s - p.fetched <= STALE_S).map(|p| &p.plane))
            .collect::<Option<Vec<_>>>()?;
        Some(Total(planes))
    }

    fn blocked_until(&self) -> u64 {
        self.cache.backoff_until.max(self.cache.limited_until)
    }

    fn status_detail(&self, now_s: i64) -> (&'static str, String) {
        if let Some(error) = &self.config_error {
            return ("needs_setup", error.clone());
        }
        if self.arrays().is_empty() {
            return ("needs_setup", NO_ARRAYS.into());
        }
        if self.location.is_none() {
            return ("needs_setup", NO_LOCATION.into());
        }
        if let Some(error) = &self.cache.error {
            return ("unavailable", error.clone());
        }
        if self.total(now_s).is_some() {
            return ("connected", "Forecast available".into());
        }
        if self.keyed().iter().any(|(_, k)| self.cache.plane(k).is_some()) {
            return ("unavailable", "The forecast is over a day old. Waiting for the next refresh".into());
        }
        ("installed", "Check the connection to load the forecast".into())
    }

    fn publish(&mut self) -> Result<()> {
        let now_ms = timers::now_ms();
        let now = (now_ms / 1000) as i64;
        let (status, detail) = self.status_detail(now);
        let next = self
            .due(now)
            .is_empty()
            .then(|| {
                self.keyed()
                    .iter()
                    .filter_map(|(_, k)| {
                        let p = self.cache.plane(k)?;
                        Some(p.fetched + self.settings.as_ref()?.interval_s() + jitter_s(k))
                    })
                    .min()
            })
            .flatten()
            .unwrap_or(now)
            .max((self.blocked_until() / 1000) as i64);
        let status_attrs = json!({
            "error": detail,
            "arrays": self.arrays().len(),
            "next_refresh": forecast::iso(next, 0),
            "requests_remaining": self.cache.remaining,
        });
        self.ents.status.set(status, status_attrs)?;
        if status == "needs_setup" {
            for e in self.ents.forecasts() {
                e.unavailable()?;
            }
            return Ok(());
        }
        let readings = self.readings(now).unwrap_or_else(|| {
            let unknown = || ("unknown".to_string(), json!({"attribution": ATTRIBUTION}));
            [unknown(), unknown(), unknown(), unknown()]
        });
        for (e, (state, attrs)) in self.ents.forecasts().into_iter().zip(readings) {
            e.set(&state, attrs)?;
        }
        Ok(())
    }

    /// States and attributes of today's energy, tomorrow's, power now and the peak time.
    fn readings(&self, now: i64) -> Option<[(String, Value); 4]> {
        let total = self.total(now)?;
        let off = total.offset_at(now).unwrap_or(0);
        let today = total.date_at(now);
        let tomorrow = today.map(forecast::next_day);
        let kwh = |wh: Option<f64>| wh.map_or_else(|| "unknown".to_string(), |wh| format!("{}", round(wh / 1000.0, 3)));
        let hours: Vec<Value> = total
            .hours()
            .into_iter()
            .map(|(t, off, wh)| json!({"datetime": forecast::iso(t, off), "energy": round(wh / 1000.0, 3)}))
            .collect();
        let keyed = self.keyed();
        let updated = keyed
            .iter()
            .filter_map(|(_, k)| self.cache.plane(k).map(|p| p.fetched))
            .min()
            .and_then(|t| forecast::iso(t, off));
        let arrays: Vec<Value> = keyed
            .iter()
            .map(|(a, k)| {
                let one = self.cache.plane(k).map(|p| Total(vec![&p.plane]));
                let day = |d: Option<chrono::NaiveDate>| {
                    one.as_ref().zip(d).and_then(|(t, d)| t.day(d)).map(|wh| round(wh / 1000.0, 3))
                };
                json!({"name": a.name, "kwp": a.kwp, "declination": a.declination, "azimuth": a.azimuth,
                    "energy_today": day(today), "energy_tomorrow": day(tomorrow)})
            })
            .collect();
        let remaining = today.map(|d| round(total.remaining(now, d) / 1000.0, 3));
        let peak = today.and_then(|d| total.peak(d));
        Some([
            (
                kwh(today.and_then(|d| total.day(d))),
                json!({
                    "forecast": hours, "energy_remaining_today": remaining, "arrays": arrays,
                    "forecast_updated": updated, "attribution": ATTRIBUTION,
                }),
            ),
            (
                kwh(tomorrow.and_then(|d| total.day(d))),
                json!({"date": tomorrow.map(|d| d.to_string()), "attribution": ATTRIBUTION}),
            ),
            (
                total.power_at(now).map_or_else(|| "unknown".to_string(), |w| format!("{}", w.round())),
                json!({"attribution": ATTRIBUTION}),
            ),
            (
                peak.and_then(|p| forecast::iso(p.0, p.1)).unwrap_or_else(|| "unknown".into()),
                json!({"peak_power": peak.map(|p| p.2.round()), "attribution": ATTRIBUTION}),
            ),
        ])
    }

    /// One array's forecast, and the rate limit its answer reports.
    fn fetch(&mut self, key: &str, now_ms: u64) -> std::result::Result<Plane, Failure> {
        let response = Request::get(format!("https://api.forecast.solar/estimate/{key}"))
            .header("Accept", "application/json")
            .query("time", "iso8601")
            .timeout(Duration::from_secs(15))
            .send()
            .map_err(|_| {
                Failure::Other(
                    "Could not reach Forecast.Solar. Check the internet connection and plugin permission".into(),
                )
            })?;
        let (body_remaining, body_period) = forecast::body_limit(&response.body);
        let remaining =
            response.header("X-Ratelimit-Remaining").and_then(|v| v.trim().parse::<u32>().ok()).or(body_remaining);
        let period = response
            .header("X-Ratelimit-Period")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .or(body_period)
            .unwrap_or(LIMIT_PERIOD_S)
            .clamp(60, 86_400);
        // When the window resets: as the answer says, or a whole window from now.
        let reset = header_deadline(response.header("Retry-After"), now_ms)
            .or_else(|| header_deadline(response.header("X-Ratelimit-Reset"), now_ms))
            .filter(|t| *t > now_ms)
            .unwrap_or(now_ms + period * 1000)
            .min(now_ms + 86_400_000);
        if remaining.is_some() {
            self.cache.remaining = remaining;
        }
        if response.status == 429 {
            self.cache.remaining = Some(0);
            let msg = "Forecast.Solar's free limit of requests from this internet address is used up. \
                       The forecast refreshes once it resets";
            return Err(Failure::Limited(reset, msg.into()));
        }
        if remaining == Some(0) {
            self.cache.limited_until = self.cache.limited_until.max(reset);
        }
        if response.status != 200 {
            let said =
                forecast::message(&response.body).map(|m| format!(" Forecast.Solar says: {m}")).unwrap_or_default();
            let hint = match response.status {
                400 | 404 | 422 => "Check the array settings and the home location",
                _ => "The service is unavailable; refresh will try again later",
            };
            return Err(Failure::Other(format!(
                "Forecast.Solar request failed (HTTP {}). {hint}.{said}",
                response.status
            )));
        }
        forecast::parse(&response.body).map_err(Failure::Other)
    }

    /// Fetches what is due, within the free limit. `Ok(true)` when nothing was due.
    fn refresh(&mut self) -> Result<bool> {
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        self.location = home_location();
        let now_ms = timers::now_ms();
        let now = (now_ms / 1000) as i64;
        let (status, detail) = self.status_detail(now);
        if status == "needs_setup" {
            self.publish()?;
            return Err(Error::invalid(detail));
        }
        let due = self.due(now);
        if due.is_empty() {
            self.publish()?;
            return Ok(true);
        }
        if now_ms < self.blocked_until() {
            self.publish()?;
            let wait = forecast::iso((self.blocked_until() / 1000) as i64, 0).unwrap_or_default();
            let why = self
                .cache
                .error
                .clone()
                .unwrap_or_else(|| "Waiting for Forecast.Solar's request limit to reset".into());
            return Err(Error::msg(format!("{why}. Next try {wait}")));
        }
        if !host_info::capabilities().iter().any(|c| c == "network:http") {
            if self.cache.error.as_deref() != Some(NO_PERMISSION) {
                self.cache.error = Some(NO_PERMISSION.into());
                self.save();
            }
            self.publish()?;
            return Err(Error::msg(NO_PERMISSION));
        }
        let mut left = due.len();
        for key in due {
            if now_ms < self.cache.limited_until {
                break;
            }
            match self.fetch(&key, now_ms) {
                Ok(plane) => {
                    self.cache.planes.retain(|p| p.key != key);
                    self.cache.planes.push(Cached { key, fetched: now, plane });
                    left -= 1;
                }
                Err(Failure::Limited(until, msg)) => {
                    self.cache.limited_until = self.cache.limited_until.max(until);
                    self.cache.error = Some(msg.clone());
                    self.save();
                    self.publish()?;
                    return Err(Error::msg(msg));
                }
                Err(Failure::Other(msg)) => {
                    self.cache.failures = self.cache.failures.saturating_add(1).min(5);
                    let delay = (900_000_u64 << (self.cache.failures - 1)).min(3 * 3_600_000);
                    let jitter = jitter_s(&key) as u64 * 1000;
                    self.cache.backoff_until = now_ms + delay + jitter;
                    self.cache.error = Some(msg.clone());
                    self.save();
                    self.publish()?;
                    return Err(Error::msg(msg));
                }
            }
        }
        let keys: Vec<String> = self.keyed().into_iter().map(|(_, k)| k).collect();
        self.cache.planes.retain(|p| keys.contains(&p.key));
        self.cache.failures = 0;
        self.cache.backoff_until = 0;
        self.cache.error = (left > 0).then(|| {
            format!("Waiting for Forecast.Solar's hourly request limit to reset before loading {left} more array(s)")
        });
        self.save();
        self.publish()?;
        match &self.cache.error {
            Some(e) => Err(Error::msg(e)),
            None => Ok(false),
        }
    }
}

impl Plugin for ForecastSolar {
    fn init(config: Config) -> Result<Self> {
        let (settings, config_error) = match Settings::read(config) {
            Ok(cfg) => (Some(cfg), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let ents = Entities::register()?;
        ServiceDef::new(DOMAIN, "test_connection")
            .name("Check solar forecast connection")
            .schema(json!({"type":"object","additionalProperties":false}))
            .response(ResponseSupport::Optional)
            .register()?;
        let mut plugin = Self { settings, config_error, location: home_location(), cache: Self::load_cache(), ents };
        plugin.publish()?;
        if plugin.settings.is_some() {
            timers::every("tick", Duration::from_secs(60))?;
        }
        Ok(plugin)
    }

    fn on_timer(&mut self, key: &str) -> Result<()> {
        if key != "tick" {
            return Ok(());
        }
        self.location = home_location();
        let now_ms = timers::now_ms();
        if !self.due((now_ms / 1000) as i64).is_empty() && now_ms >= self.blocked_until() && self.config_error.is_none()
        {
            let _ = self.refresh();
            return Ok(());
        }
        self.publish()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain != DOMAIN || call.service != "test_connection" {
            return Err(call.unsupported());
        }
        if !call.entity_ids.is_empty() || call.data.as_object().is_some_and(|m| !m.is_empty()) {
            return Err(Error::invalid("This service takes no targets or fields"));
        }
        let cached = self.refresh()?;
        let now = (timers::now_ms() / 1000) as i64;
        let total = self.total(now);
        let today = total.as_ref().and_then(|t| t.date_at(now));
        Ok(Some(json!({
            "state": "connected",
            "cached": cached,
            "arrays": self.arrays().len(),
            "energy_today": total.as_ref().zip(today).and_then(|(t, d)| t.day(d)).map(|wh| round(wh / 1000.0, 3)),
            "requests_remaining": self.cache.remaining,
        })))
    }
}

export_plugin!(ForecastSolar);
