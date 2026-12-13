//! Night sky forecast: is tonight, or one of the next nights, good for stargazing and
//! astrophotography, and when exactly? Local astronomy (darkness, Moon) needs no network;
//! clouds, transparency, dew, wind and seeing come from a selectable forecast provider.
mod astro;
mod providers;
mod score;

use providers::Hour;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::{
    entity, host_info,
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use score::{Night, Sky};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const DOMAIN: &str = "night_sky";
const STORE: &str = "forecast-v1";
/// Nights published: tonight and the six after it.
const NIGHTS: usize = 7;
/// Forecasts older than this are not used for scores.
const STALE_S: i64 = 12 * 3600;
const OPEN_METEO: &str = "open-meteo";
const METEOBLUE: &str = "meteoblue";
const NO_PERMISSION: &str = "Allow internet access in this plugin's permissions, then check again";

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default = "default_provider")]
    provider: String,
    #[serde(default)]
    meteoblue_api_key: String,
    #[serde(default = "yes")]
    seeing_7timer: bool,
    #[serde(default)]
    latitude: Option<f64>,
    #[serde(default)]
    longitude: Option<f64>,
    #[serde(default = "default_good")]
    good_score: u8,
    #[serde(default = "default_window")]
    min_window_hours: f64,
    #[serde(default = "default_refresh")]
    refresh_minutes: u32,
}
fn default_provider() -> String {
    OPEN_METEO.into()
}
fn yes() -> bool {
    true
}
fn default_good() -> u8 {
    60
}
fn default_window() -> f64 {
    2.0
}
fn default_refresh() -> u32 {
    60
}

impl Settings {
    fn read(config: Config) -> Result<Self> {
        let c: Self = config.de().map_err(|_| Error::invalid("Check the night sky forecast settings"))?;
        if !matches!(c.provider.as_str(), OPEN_METEO | METEOBLUE) {
            return Err(Error::invalid("Choose Open-Meteo or meteoblue as the forecast provider"));
        }
        if c.provider == METEOBLUE && c.meteoblue_api_key.trim().is_empty() {
            return Err(Error::invalid("Enter your meteoblue API key, or choose Open-Meteo, which needs no key"));
        }
        if c.meteoblue_api_key.len() > 256 || c.meteoblue_api_key.bytes().any(|b| !b.is_ascii_graphic()) {
            return Err(Error::invalid("The meteoblue API key has characters a key cannot have"));
        }
        match (c.latitude, c.longitude) {
            (None, None) => {}
            (Some(lat), Some(lon)) if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) => {}
            _ => return Err(Error::invalid("Enter both coordinates, or leave both empty to use the home location")),
        }
        if !(1..=100).contains(&c.good_score)
            || !(0.5..=12.0).contains(&c.min_window_hours)
            || !(30..=1440).contains(&c.refresh_minutes)
        {
            return Err(Error::invalid("Check the score threshold, window length and refresh interval"));
        }
        Ok(c)
    }

    /// Requests are spaced at least this far apart. meteoblue charges credits per call.
    fn interval_ms(&self) -> u64 {
        let floor = if self.provider == METEOBLUE { 180 } else { 30 };
        u64::from(self.refresh_minutes.max(floor)) * 60_000
    }

    fn uses_7timer(&self, cache: &Cache) -> bool {
        self.seeing_7timer && (self.provider == OPEN_METEO || cache.no_seeing_package)
    }

    fn has_seeing(&self) -> bool {
        self.seeing_7timer || self.provider == METEOBLUE
    }

    fn seeing_source(&self, cache: &Cache) -> &'static str {
        if self.uses_7timer(cache) {
            "7Timer!"
        } else if self.provider == METEOBLUE && !cache.no_seeing_package {
            "meteoblue"
        } else {
            "none"
        }
    }

    fn attribution(&self, cache: &Cache) -> String {
        let main = if self.provider == METEOBLUE {
            "Weather data by meteoblue"
        } else {
            "Weather data by Open-Meteo.com (CC BY 4.0)"
        };
        if self.uses_7timer(cache) { format!("{main}; seeing and transparency by 7Timer!") } else { main.into() }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Location {
    lat: f64,
    lon: f64,
    from_home: bool,
}

/// The home location from `zone.home`, if this plugin may read it.
fn home_location() -> Option<Location> {
    let state = entity::get_state("zone.home").ok().flatten()?;
    let attrs: Value = serde_json::from_str(&state.attributes).ok()?;
    let lat = attrs.get("latitude")?.as_f64()?;
    let lon = attrs.get("longitude")?.as_f64()?;
    let valid = (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) && (lat, lon) != (0.0, 0.0);
    valid.then_some(Location { lat, lon, from_home: true })
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    key: String,
    next_attempt: u64,
    failures: u8,
    error: Option<String>,
    /// When the forecast was fetched, Unix seconds.
    fetched: i64,
    hours: Vec<Hour>,
    /// A problem with the seeing source that does not stop the forecast.
    #[serde(default)]
    seeing_note: Option<String>,
    /// The meteoblue key turned out not to include the seeing package.
    #[serde(default)]
    no_seeing_package: bool,
}

impl Cache {
    fn valid(&self) -> bool {
        self.failures <= 5
            && self.hours.len() <= providers::MAX_HOURS
            && self.error.as_ref().is_none_or(|s| s.len() <= 1024)
            && self.seeing_note.as_ref().is_none_or(|s| s.len() <= 1024)
    }
}

fn iso(t: i64) -> Value {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|d| json!(d.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)))
        .unwrap_or(Value::Null)
}

fn iso_or_unknown(t: Option<i64>) -> String {
    t.and_then(|t| iso(t).as_str().map(str::to_owned)).unwrap_or_else(|| "unknown".into())
}

fn date_deadline(value: Option<&str>) -> Option<u64> {
    let date = chrono::DateTime::parse_from_rfc2822(value?).ok()?;
    u64::try_from(date.timestamp_millis()).ok()
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// Total cloud cover, or the largest layer when only layers are known.
fn cloud_total(h: &Hour) -> Option<f64> {
    h.cloud.or_else(|| [h.low, h.mid, h.high].into_iter().flatten().reduce(f64::max))
}

fn night_json(n: &Night) -> Value {
    let s = &n.sky;
    json!({
        "date": s.date,
        "score": n.score,
        "rating": n.rating,
        "darkness": s.kind.key(),
        "darkness_start": s.dark.map(|d| iso(d.0)),
        "darkness_end": s.dark.map(|d| iso(d.1)),
        "sunset": s.sunset.map(iso),
        "sunrise": s.sunrise.map(iso),
        "best_window_start": n.window.map(|w| iso(w.0)),
        "best_window_end": n.window.map(|w| iso(w.1)),
        "best_window_hours": round1(n.window_hours()),
        "moon_illumination": (s.moon_illumination * 100.0).round(),
        "moon_phase": s.moon_phase,
        "moonrise": s.moonrise.map(iso),
        "moonset": s.moonset.map(iso),
        "moon_up_hours": round1(s.moon_up_hours),
        "cloud_cover": n.mean(cloud_total).map(f64::round),
        "seeing": n.mean(|h| h.seeing).map(round2),
    })
}

fn hour_json(slot: &score::Slot) -> Value {
    let h = &slot.hour;
    json!({
        "start": iso(slot.from), "end": iso(slot.to), "score": slot.score.round(),
        "cloud_cover": cloud_total(h).map(f64::round), "cloud_low": h.low, "cloud_mid": h.mid, "cloud_high": h.high,
        "seeing": h.seeing, "transparency": h.transparency, "visibility": h.vis, "humidity": h.rh,
        "temperature": h.temp, "dew_point": h.dew.map(round1), "wind_speed": h.wind, "wind_gust": h.gust,
        "jet_stream": h.jet, "precipitation_probability": h.precip, "moon_altitude": round1(slot.moon_alt),
    })
}

struct Entities {
    score: Entity,
    rating: Entity,
    window_start: Entity,
    window_end: Entity,
    dark_start: Entity,
    dark_end: Entity,
    moon_illumination: Entity,
    moon_phase: Entity,
    cloud: Entity,
    seeing: Option<Entity>,
    good: Entity,
    status: Entity,
}

impl Entities {
    fn register(with_seeing: bool) -> Result<Self> {
        let sensor = |key: &str| EntityDescription::new("sensor", key).translation_key(key);
        let timestamp = |key: &str| sensor(key).device_class("timestamp");
        let reg = |d: EntityDescription, attrs: Value| Entity::register(d, "unknown", attrs);
        Ok(Self {
            score: reg(sensor("tonight_score").icon("mdi:telescope").state_class("measurement"), json!({}))?,
            rating: reg(
                sensor("tonight_rating").device_class("enum").icon("mdi:star-shooting"),
                json!({"options": score::RATINGS}),
            )?,
            window_start: reg(timestamp("best_window_start").icon("mdi:clock-start"), json!({}))?,
            window_end: reg(timestamp("best_window_end").icon("mdi:clock-end"), json!({}))?,
            dark_start: reg(timestamp("darkness_start").icon("mdi:weather-night"), json!({}))?,
            dark_end: reg(timestamp("darkness_end").icon("mdi:weather-sunset-up"), json!({}))?,
            moon_illumination: reg(
                sensor("moon_illumination").unit("%").state_class("measurement").icon("mdi:moon-waxing-gibbous"),
                json!({}),
            )?,
            moon_phase: reg(
                sensor("moon_phase").device_class("enum").icon("mdi:moon-full"),
                json!({"options": astro::PHASES}),
            )?,
            cloud: reg(
                sensor("cloud_cover").unit("%").state_class("measurement").icon("mdi:weather-cloudy"),
                json!({}),
            )?,
            seeing: if with_seeing {
                Some(reg(sensor("seeing").unit("arcsec").state_class("measurement").icon("mdi:blur"), json!({}))?)
            } else {
                None
            },
            good: reg(
                EntityDescription::new("binary_sensor", "good_tonight")
                    .translation_key("good_tonight")
                    .icon("mdi:telescope"),
                json!({}),
            )?,
            status: Entity::register(
                EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
                "installed",
                json!({}),
            )?,
        })
    }

    fn all_unavailable(&mut self) -> Result<()> {
        for e in [
            &mut self.score,
            &mut self.rating,
            &mut self.window_start,
            &mut self.window_end,
            &mut self.dark_start,
            &mut self.dark_end,
            &mut self.moon_illumination,
            &mut self.moon_phase,
            &mut self.cloud,
            &mut self.good,
        ] {
            e.unavailable()?;
        }
        if let Some(e) = &mut self.seeing {
            e.unavailable()?;
        }
        Ok(())
    }
}

struct NightSky {
    settings: Option<Settings>,
    config_error: Option<String>,
    location: Option<Location>,
    cache: Cache,
    jitter_ms: u64,
    skies: Vec<Sky>,
    nights: Vec<Night>,
    ents: Entities,
}

impl NightSky {
    fn cache_key(settings: &Option<Settings>, location: Option<Location>) -> (String, u64) {
        let loc = location.map(|l| (format!("{:.4}", l.lat), format!("{:.4}", l.lon)));
        let settings = serde_json::to_value(settings).unwrap_or(Value::Null);
        let digest = Sha256::digest(json!({"settings": settings, "location": loc}).to_string());
        (format!("{digest:x}"), u16::from_be_bytes([digest[0], digest[1]]) as u64 % 300 * 1000)
    }

    fn load_cache(key: String) -> Cache {
        storage::get(STORE)
            .ok()
            .flatten()
            .filter(|b| b.len() <= 256 * 1024)
            .and_then(|b| serde_json::from_slice::<Cache>(&b).ok())
            .filter(|c| c.key == key && c.valid())
            .unwrap_or(Cache { key, ..Cache::default() })
    }

    fn save(&self) {
        if storage::set_json(STORE, &self.cache).is_err() {
            warn!("Could not save the forecast cache; refresh limits may not survive a restart");
        }
    }

    /// Re-reads the location; a move starts a fresh cache.
    fn update_location(&mut self) {
        let Some(cfg) = &self.settings else {
            return;
        };
        let location = match (cfg.latitude, cfg.longitude) {
            (Some(lat), Some(lon)) => Some(Location { lat, lon, from_home: false }),
            _ => home_location(),
        };
        if location != self.location {
            self.location = location;
            self.skies.clear();
            let (key, jitter) = Self::cache_key(&self.settings, location);
            self.jitter_ms = jitter;
            if key != self.cache.key {
                self.cache = Self::load_cache(key);
            }
        }
    }

    /// Astronomy for the coming nights, computed once per night and location.
    fn skies(&mut self, now: i64, loc: Location) -> Vec<Sky> {
        let first = score::window_start(now, loc.lon);
        self.skies.retain(|s| s.start >= first && s.lat == loc.lat && s.lon == loc.lon);
        for i in 0..=NIGHTS as i64 {
            let start = first + i * 86400;
            if !self.skies.iter().any(|s| s.start == start) {
                self.skies.push(Sky::compute(start, loc.lat, loc.lon));
            }
        }
        self.skies.sort_by_key(|s| s.start);
        self.skies.iter().filter(|s| s.pending(now)).take(NIGHTS).cloned().collect()
    }

    fn fresh_hours(&self, now: i64) -> &[Hour] {
        if self.cache.fetched > 0 && now - self.cache.fetched <= STALE_S && self.cache.fetched <= now + 900 {
            &self.cache.hours
        } else {
            &[]
        }
    }

    fn status_detail(&self, now: i64) -> (&'static str, String) {
        if let Some(error) = &self.config_error {
            return ("needs_setup", error.clone());
        }
        if self.location.is_none() {
            let msg = "Set the home location in Settings and allow this plugin to read it, or enter coordinates in its settings";
            return ("needs_setup", msg.into());
        }
        if let Some(error) = &self.cache.error {
            return ("unavailable", error.clone());
        }
        if self.cache.fetched == 0 {
            return (
                "installed",
                "Darkness and Moon times are ready. Check the connection to load the forecast".into(),
            );
        }
        if self.fresh_hours(now).is_empty() {
            return ("unavailable", "The forecast is over twelve hours old. Waiting for the next refresh".into());
        }
        let note = self.cache.seeing_note.as_deref().map(|n| format!(". {n}")).unwrap_or_default();
        ("connected", format!("Forecast available. Requests are cached between refreshes{note}"))
    }

    fn publish(&mut self) -> Result<()> {
        let now = (timers::now_ms() / 1000) as i64;
        let (status, detail) = self.status_detail(now);
        let status_attrs = json!({"error": detail, "next_refresh": iso((self.cache.next_attempt / 1000) as i64)});
        self.ents.status.set(status, status_attrs)?;
        let (Some(cfg), Some(loc)) = (self.settings.clone(), self.location) else {
            self.nights.clear();
            return self.ents.all_unavailable();
        };
        let skies = self.skies(now, loc);
        let hours = self.fresh_hours(now).to_vec();
        let nights: Vec<Night> = skies
            .into_iter()
            .enumerate()
            .map(|(i, s)| Night::evaluate(s, &hours, if i == 0 { now } else { 0 }, cfg.good_score))
            .collect();
        let Some(tonight) = nights.first() else {
            self.nights.clear();
            return self.ents.all_unavailable();
        };
        let sky = &tonight.sky;
        let mut score_attrs = json!({
            "rating": tonight.rating,
            "date": sky.date,
            "darkness": sky.kind.key(),
            "best_window_hours": round1(tonight.window_hours()),
            "good_score": cfg.good_score,
            "nights": nights.iter().map(night_json).collect::<Vec<_>>(),
            "provider": cfg.provider,
            "seeing_source": cfg.seeing_source(&self.cache),
            "location_source": if loc.from_home { "home" } else { "settings" },
            "attribution": cfg.attribution(&self.cache),
            "forecast_updated": (self.cache.fetched > 0).then(|| iso(self.cache.fetched)),
            "stale": self.cache.fetched > 0 && hours.is_empty(),
        });
        // Leave room for host metadata within the 16 KiB attribute limit.
        while score_attrs.to_string().len() > 14 * 1024 {
            let Some(rows) = score_attrs["nights"].as_array_mut().filter(|a| a.len() > 1) else {
                break;
            };
            rows.pop();
        }
        let score_state = tonight.score.map_or_else(|| "unknown".to_string(), |s| s.to_string());
        self.ents.score.set(&score_state, score_attrs)?;
        self.ents.rating.set(tonight.rating, json!({"options": score::RATINGS, "score": tonight.score}))?;
        let window_attrs = json!({"hours": round1(tonight.window_hours()), "good_score": cfg.good_score});
        self.ents.window_start.set(&iso_or_unknown(tonight.window.map(|w| w.0)), window_attrs.clone())?;
        self.ents.window_end.set(&iso_or_unknown(tonight.window.map(|w| w.1)), window_attrs)?;
        let dark_attrs =
            json!({"darkness": sky.kind.key(), "sunset": sky.sunset.map(iso), "sunrise": sky.sunrise.map(iso)});
        self.ents.dark_start.set(&iso_or_unknown(sky.dark.map(|d| d.0)), dark_attrs.clone())?;
        self.ents.dark_end.set(&iso_or_unknown(sky.dark.map(|d| d.1)), dark_attrs)?;

        let (illumination, elongation) = astro::moon_phase(now as f64);
        let phase = astro::phase_name(elongation);
        let moon_attrs = json!({
            "phase": phase,
            "elongation": round1(elongation),
            "altitude": round1(astro::moon_altitude(now as f64, loc.lat, loc.lon)),
            "tonight_illumination": (sky.moon_illumination * 100.0).round(),
            "moonrise": sky.moonrise.map(iso),
            "moonset": sky.moonset.map(iso),
            "moon_up_hours_in_darkness": round1(sky.moon_up_hours),
        });
        self.ents.moon_illumination.set(&format!("{}", (illumination * 100.0).round()), moon_attrs.clone())?;
        let mut phase_attrs = moon_attrs;
        phase_attrs["options"] = json!(astro::PHASES);
        phase_attrs["illumination"] = json!((illumination * 100.0).round());
        self.ents.moon_phase.set(phase, phase_attrs)?;

        let current = hours.iter().find(|h| h.covers(now));
        let cloud_state = current.and_then(cloud_total).map_or_else(|| "unknown".into(), |c| format!("{}", c.round()));
        self.ents.cloud.set(
            &cloud_state,
            json!({
                "cloud_low": current.and_then(|h| h.low), "cloud_mid": current.and_then(|h| h.mid),
                "cloud_high": current.and_then(|h| h.high), "tonight_mean": tonight.mean(cloud_total).map(f64::round),
            }),
        )?;
        let source = cfg.seeing_source(&self.cache);
        if let Some(seeing) = &mut self.ents.seeing {
            let now_seeing = hours.iter().find(|h| h.covers(now) && h.seeing.is_some()).and_then(|h| h.seeing);
            let state = now_seeing.map_or_else(|| "unknown".into(), |s| format!("{}", round2(s)));
            seeing.set(
                &state,
                json!({
                    "source": source, "tonight_mean": tonight.mean(|h| h.seeing).map(round2),
                    "jet_stream": current.and_then(|h| h.jet), "note": self.cache.seeing_note,
                }),
            )?;
        }
        let good_state = match (tonight.rating, tonight.score) {
            ("unknown", _) => "unknown",
            (_, Some(_)) if tonight.window_hours() + 1e-9 >= cfg.min_window_hours => "on",
            _ => "off",
        };
        self.ents.good.set(
            good_state,
            json!({
                "score": tonight.score, "rating": tonight.rating,
                "best_window_start": tonight.window.map(|w| iso(w.0)), "best_window_end": tonight.window.map(|w| iso(w.1)),
                "best_window_hours": round1(tonight.window_hours()),
                "good_score": cfg.good_score, "min_window_hours": cfg.min_window_hours,
            }),
        )?;
        self.nights = nights;
        Ok(())
    }

    fn sanitize(&self, text: &str) -> String {
        let key = self.settings.as_ref().map(|c| c.meteoblue_api_key.as_str()).unwrap_or("");
        let text = if key.len() >= 4 { text.replace(key, "***") } else { text.to_owned() };
        text.chars().filter(|c| !c.is_control()).take(300).collect()
    }

    /// One provider request: status and body, recording any server-requested delay.
    fn get(req: Request, name: &str, deadline: &mut u64) -> std::result::Result<(u16, Vec<u8>), String> {
        let now = timers::now_ms();
        let response = req
            .send()
            .map_err(|_| format!("Could not reach {name}. Check the internet connection and plugin permission"))?;
        *deadline = (*deadline).max(date_deadline(response.header("Expires")).unwrap_or(0));
        if let Some(retry) = response.header("Retry-After") {
            let at = retry
                .parse::<u64>()
                .ok()
                .map(|s| now.saturating_add(s.min(86_400).saturating_mul(1000)))
                .or_else(|| date_deadline(Some(retry)))
                .unwrap_or(0);
            *deadline = (*deadline).max(at);
        }
        Ok((response.status, response.body))
    }

    fn fetch(&mut self, cfg: &Settings, loc: Location, deadline: &mut u64) -> std::result::Result<Vec<Hour>, String> {
        let (lat, lon) = (format!("{:.4}", loc.lat), format!("{:.4}", loc.lon));
        if cfg.provider == OPEN_METEO {
            let req = Request::get("https://api.open-meteo.com/v1/forecast")
                .header("Accept", "application/json")
                .header("User-Agent", providers::USER_AGENT)
                .query("latitude", &lat)
                .query("longitude", &lon)
                .query("hourly", providers::OPEN_METEO_HOURLY)
                .query("wind_speed_unit", "ms")
                .query("temperature_unit", "celsius")
                .query("timeformat", "unixtime")
                .query("forecast_days", "8")
                .timeout(Duration::from_secs(10));
            let (status, body) = Self::get(req, "Open-Meteo", deadline)?;
            if status != 200 {
                let hint = match status {
                    400 => "Check the forecast location",
                    429 => "Rate limited. Refresh will wait before trying again",
                    _ => "The provider is unavailable; refresh will try again later",
                };
                return Err(format!("Open-Meteo request failed (HTTP {status}). {hint}"));
            }
            return providers::open_meteo(&body);
        }
        let mut packages = if self.cache.no_seeing_package {
            providers::METEOBLUE_PACKAGES_NO_SEEING
        } else {
            providers::METEOBLUE_PACKAGES
        };
        loop {
            let req = Request::get(format!("https://my.meteoblue.com/packages/{packages}"))
                .header("Accept", "application/json")
                .header("User-Agent", providers::USER_AGENT)
                .query("lat", &lat)
                .query("lon", &lon)
                .query("apikey", &cfg.meteoblue_api_key)
                .query("format", "json")
                .query("timeformat", "timestamp_utc")
                .timeout(Duration::from_secs(15));
            let (status, body) = Self::get(req, "meteoblue", deadline)?;
            if status == 200 {
                return providers::meteoblue(&body);
            }
            let detail = providers::meteoblue_error(&body).map(|m| format!(" meteoblue says: {m}")).unwrap_or_default();
            if status == 403 && packages == providers::METEOBLUE_PACKAGES {
                // The key may not include the seeing package; try once without it.
                packages = providers::METEOBLUE_PACKAGES_NO_SEEING;
                self.cache.no_seeing_package = true;
                let fallback =
                    if cfg.seeing_7timer { "Seeing comes from 7Timer! instead" } else { "Seeing is not shown" };
                self.cache.seeing_note =
                    Some(self.sanitize(&format!("This meteoblue key does not include seeing.{detail} {fallback}")));
                continue;
            }
            if status == 403 {
                // Not a seeing problem after all: try the full request again next time.
                self.cache.no_seeing_package = false;
                self.cache.seeing_note = None;
            }
            let hint = match status {
                400 => "Check the forecast location",
                401 | 403 => "Check the meteoblue API key and that it includes the basic and clouds packages",
                429 => "The key is out of credits or rate limited. Refresh will wait before trying again",
                _ => "The provider is unavailable; refresh will try again later",
            };
            return Err(self.sanitize(&format!("meteoblue request failed (HTTP {status}). {hint}.{detail}")));
        }
    }

    /// Supplementary seeing and transparency from 7Timer! ASTRO.
    fn fetch_7timer(loc: Location) -> std::result::Result<Vec<Hour>, String> {
        let req = Request::get("https://www.7timer.info/bin/astro.php")
            .header("User-Agent", providers::USER_AGENT)
            .query("lon", format!("{:.2}", loc.lon))
            .query("lat", format!("{:.2}", loc.lat))
            .query("ac", "0")
            .query("unit", "metric")
            .query("output", "json")
            .query("tzshift", "0")
            .timeout(Duration::from_secs(15));
        let (status, body) = Self::get(req, "7Timer!", &mut 0)?;
        if status != 200 {
            return Err(format!("7Timer! seeing request failed (HTTP {status})"));
        }
        providers::seven_timer(&body)
    }

    fn refresh(&mut self) -> Result<bool> {
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        self.update_location();
        let Some(loc) = self.location else {
            self.publish()?;
            return Err(Error::invalid(self.status_detail(0).1));
        };
        let now = timers::now_ms();
        if now < self.cache.next_attempt {
            self.publish()?;
            if let Some(error) = &self.cache.error {
                return Err(Error::msg(error));
            }
            if self.fresh_hours((now / 1000) as i64).is_empty() {
                return Err(Error::msg("No fresh forecast is available. Wait until the next refresh"));
            }
            return Ok(true);
        }
        if !host_info::capabilities().iter().any(|c| c == "network:http") {
            self.cache.error = Some(NO_PERMISSION.into());
            // No request happened: a newly granted permission can be tested right away.
            self.cache.next_attempt = 0;
            self.save();
            self.publish()?;
            return Err(Error::msg(NO_PERMISSION));
        }
        let cfg = self.settings.clone().ok_or_else(|| Error::invalid("Check the night sky forecast settings"))?;
        let mut deadline = 0;
        match self.fetch(&cfg, loc, &mut deadline) {
            Ok(mut hours) => {
                if cfg.uses_7timer(&self.cache) {
                    match Self::fetch_7timer(loc) {
                        Ok(extra) => {
                            providers::merge_supplement(&mut hours, &extra);
                            if cfg.provider == OPEN_METEO {
                                self.cache.seeing_note = None;
                            }
                        }
                        Err(e) => {
                            self.cache.seeing_note = Some(format!("{e}; scores use the upper-level wind instead"))
                        }
                    }
                } else if !self.cache.no_seeing_package {
                    self.cache.seeing_note = None;
                }
                self.cache.hours = hours;
                self.cache.fetched = (now / 1000) as i64;
                self.cache.error = None;
                self.cache.failures = 0;
                self.cache.next_attempt = now.saturating_add(cfg.interval_ms() + self.jitter_ms).max(deadline);
                self.save();
                self.publish()?;
                Ok(false)
            }
            Err(error) => {
                self.cache.failures = self.cache.failures.saturating_add(1).min(5);
                let delay = (900_000_u64 << (self.cache.failures - 1)).min(3 * 3_600_000);
                self.cache.next_attempt = now.saturating_add(delay + self.jitter_ms).max(deadline);
                self.cache.error = Some(error.clone());
                self.save();
                self.publish()?;
                Err(Error::msg(error))
            }
        }
    }
}

impl Plugin for NightSky {
    fn init(config: Config) -> Result<Self> {
        let (settings, config_error) = match Settings::read(config) {
            Ok(cfg) => (Some(cfg), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let ents = Entities::register(settings.as_ref().is_some_and(Settings::has_seeing))?;
        for (service, name, response) in [
            ("test_connection", "Check forecast connection", ResponseSupport::Optional),
            ("get_forecast", "Get night sky forecast", ResponseSupport::Only),
        ] {
            ServiceDef::new(DOMAIN, service)
                .name(name)
                .schema(json!({"type":"object","additionalProperties":false}))
                .response(response)
                .register()?;
        }
        let (key, jitter_ms) = Self::cache_key(&settings, None);
        let mut plugin = Self {
            settings,
            config_error,
            location: None,
            cache: Cache { key, ..Cache::default() },
            jitter_ms,
            skies: vec![],
            nights: vec![],
            ents,
        };
        plugin.update_location();
        plugin.publish()?;
        if plugin.settings.is_some() {
            timers::every("tick", Duration::from_secs(60))?;
        }
        Ok(plugin)
    }

    fn on_timer(&mut self, key: &str) -> Result<()> {
        if key == "tick" {
            self.update_location();
            if self.location.is_some() && timers::now_ms() >= self.cache.next_attempt {
                let _ = self.refresh();
            } else {
                self.publish()?;
            }
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain != DOMAIN || !matches!(call.service.as_str(), "test_connection" | "get_forecast") {
            return Err(call.unsupported());
        }
        if !call.entity_ids.is_empty() || call.data.as_object().is_some_and(|m| !m.is_empty()) {
            return Err(Error::invalid("This service takes no targets or fields"));
        }
        if call.service == "test_connection" {
            let cached = self.refresh()?;
            let cfg = self.settings.as_ref().ok_or_else(|| Error::invalid("Check the night sky forecast settings"))?;
            return Ok(Some(json!({
                "state": "connected",
                "cached": cached,
                "provider": cfg.provider,
                "seeing": cfg.seeing_source(&self.cache),
                "seeing_note": self.cache.seeing_note,
                "location_source": self.location.map(|l| if l.from_home { "home" } else { "settings" }),
                "forecast_hours": self.cache.hours.len(),
                "next_refresh": iso((self.cache.next_attempt / 1000) as i64),
            })));
        }
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        self.update_location();
        self.publish()?;
        if self.location.is_none() {
            return Err(Error::invalid(self.status_detail(0).1));
        }
        let cfg = self.settings.as_ref().ok_or_else(|| Error::invalid("Check the night sky forecast settings"))?;
        let nights: Vec<Value> = self
            .nights
            .iter()
            .map(|n| {
                let mut v = night_json(n);
                v["hours"] = json!(n.slots.iter().map(hour_json).collect::<Vec<_>>());
                v
            })
            .collect();
        Ok(Some(json!({
            "nights": nights,
            "provider": cfg.provider,
            "seeing_source": cfg.seeing_source(&self.cache),
            "attribution": cfg.attribution(&self.cache),
            "forecast_updated": (self.cache.fetched > 0).then(|| iso(self.cache.fetched)),
            "units": {"temperature": "°C", "wind_speed": "m/s", "visibility": "m", "seeing": "arcsec"},
        })))
    }
}

export_plugin!(NightSky);
