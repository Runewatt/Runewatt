//! Open-Meteo forecasts, with bounded responses and persistent polling/backoff.
mod forecast;
use forecast::Snapshot;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::{
    host_info,
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const STALE_MS: u64 = 6 * 3600 * 1000;
const STORE: &str = "forecast-v1";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    latitude: f64,
    longitude: f64,
    #[serde(default = "home")]
    name: String,
    #[serde(default = "wind_default")]
    wind_unit: String,
    #[serde(default = "rain_default")]
    precipitation_unit: String,
    #[serde(default)]
    api_key: String,
}
fn home() -> String {
    "Home weather".into()
}
fn wind_default() -> String {
    "km/h".into()
}
fn rain_default() -> String {
    "mm".into()
}

impl Settings {
    fn read(config: Config) -> Result<Self> {
        let c: Self =
            config.de().map_err(|_| Error::invalid("Enter the forecast latitude and longitude in settings"))?;
        if !(-90.0..=90.0).contains(&c.latitude)
            || !(-180.0..=180.0).contains(&c.longitude)
            || c.name.trim().is_empty()
            || c.name.chars().count() > 80
            || c.name.chars().any(char::is_control)
            || !matches!(c.wind_unit.as_str(), "km/h" | "mph" | "m/s" | "kn")
            || !matches!(c.precipitation_unit.as_str(), "mm" | "inch")
            || c.api_key.len() > 512
            || c.api_key.bytes().any(|b| !b.is_ascii_graphic())
        {
            return Err(Error::invalid("Check the coordinates, name, units and API key in settings"));
        }
        Ok(c)
    }

    fn request(&self) -> Request {
        let server = if self.api_key.is_empty() { "api.open-meteo.com" } else { "customer-api.open-meteo.com" };
        let wind = match self.wind_unit.as_str() {
            "m/s" => "ms",
            "km/h" => "kmh",
            other => other,
        };
        let mut req = Request::get(format!("https://{server}/v1/forecast"))
            .header("Accept", "application/json")
            .header("User-Agent", "Runewatt (+https://github.com/Runewatt/Runewatt)")
            .query("latitude", format!("{:.4}", self.latitude))
            .query("longitude", format!("{:.4}", self.longitude))
            .query("temperature_unit", "celsius").query("wind_speed_unit", wind)
            .query("precipitation_unit", &self.precipitation_unit)
            .query("timezone", "auto").query("timeformat", "unixtime").query("forecast_days", "7").query("forecast_hours", "48")
            .query("current", "temperature_2m,relative_humidity_2m,is_day,weather_code,pressure_msl,wind_speed_10m,wind_direction_10m")
            .query("hourly", "temperature_2m,is_day,weather_code,precipitation,precipitation_probability,wind_speed_10m")
            .query("daily", "weather_code,temperature_2m_max,temperature_2m_min,precipitation_sum,precipitation_probability_max,wind_speed_10m_max")
            .timeout(Duration::from_secs(5));
        if !self.api_key.is_empty() {
            req = req.query("apikey", &self.api_key);
        }
        req
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    key: String,
    next_attempt: u64,
    failures: u8,
    error: Option<String>,
    data: Option<Snapshot>,
}

impl Cache {
    fn valid(&self) -> bool {
        self.failures <= 5
            && self.error.as_ref().is_none_or(|s| s.len() <= 1024)
            && self.data.as_ref().is_none_or(|d| {
                d.condition.len() <= 32
                    && d.attributes.is_object()
                    && d.attributes["forecast"].as_array().is_some_and(|a| a.len() <= 16)
                    && d.attributes["forecast_hourly"].as_array().is_some_and(|a| a.len() <= 336)
            })
    }
}

struct Weather {
    settings: Option<Settings>,
    config_error: Option<String>,
    cache: Cache,
    jitter_ms: u64,
    entity: Entity,
    status: Entity,
    published: Value,
}

fn date_deadline(value: Option<&str>) -> Option<u64> {
    let date = chrono::DateTime::parse_from_rfc2822(value?).ok()?;
    u64::try_from(date.timestamp_millis()).ok()
}

impl Weather {
    fn save(&self) {
        if storage::set_json(STORE, &self.cache).is_err() {
            warn!("Could not save the weather cache; refresh limits may not survive a restart");
        }
    }

    fn publish(&mut self) -> Result<()> {
        let now = timers::now_ms();
        let mut attrs =
            json!({"attribution":"Weather data by Open-Meteo.com", "attribution_url":"https://open-meteo.com/"});
        let mut state = "unavailable";
        if let Some(data) = &self.cache.data {
            let stale =
                now.saturating_sub(data.current_at) >= STALE_MS || data.current_at > now.saturating_add(900_000);
            attrs = data.attributes.clone();
            attrs["stale"] = json!(stale);
            if !stale {
                state = &data.condition;
            } else {
                for key in ["temperature", "humidity", "pressure", "wind_speed", "wind_bearing"] {
                    attrs.as_object_mut().unwrap().remove(key);
                }
            }
            // Never keep advertising old forecast rows or old current readings as fresh.
            let today = forecast::iso((now / 1000) as i64 + attrs["provider_utc_offset"].as_i64().unwrap_or(0))
                .unwrap_or_default();
            for key in ["forecast", "forecast_hourly"] {
                if let Some(rows) = attrs[key].as_array_mut() {
                    rows.retain(|row| {
                        if stale {
                            return false;
                        }
                        let date = row["datetime"].as_str().unwrap_or("");
                        if key == "forecast" {
                            date >= today.get(..10).unwrap_or("")
                        } else {
                            chrono::DateTime::parse_from_rfc3339(date)
                                .is_ok_and(|t| t.timestamp_millis() >= now.saturating_sub(3_600_000) as i64)
                        }
                    });
                    rows.truncate(if key == "forecast" { 7 } else { 48 });
                }
            }
        }
        attrs["next_refresh"] = json!(forecast::iso((self.cache.next_attempt / 1000) as i64));
        if let Some(error) = &self.cache.error {
            attrs["refresh_error"] = json!(error);
        }
        // Leave space for host-added metadata within the 16 KiB attribute limit.
        while attrs.to_string().len() > 14 * 1024 {
            let Some(rows) = attrs["forecast_hourly"].as_array_mut().filter(|a| !a.is_empty()) else {
                return Err(Error::msg("Forecast details exceed the entity size limit"));
            };
            rows.pop();
        }
        self.published = attrs.clone();
        self.entity.set(state, attrs)?;
        let (status, detail) = if let Some(error) = &self.config_error {
            ("needs_setup", error.as_str())
        } else if let Some(error) = &self.cache.error {
            ("unavailable", error.as_str())
        } else if self.cache.data.is_none() {
            ("installed", "Save a location, then check the forecast connection")
        } else if state == "unavailable" {
            ("unavailable", "The forecast is over six hours old. Waiting for the next refresh")
        } else {
            ("connected", "Forecast available. Requests are cached between refreshes")
        };
        self.status.set(
            status,
            json!({"error":detail, "next_refresh":forecast::iso((self.cache.next_attempt / 1000) as i64)}),
        )?;
        Ok(())
    }

    fn refresh(&mut self) -> Result<bool> {
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        let now = timers::now_ms();
        if now < self.cache.next_attempt {
            self.publish()?;
            if let Some(error) = &self.cache.error {
                return Err(Error::msg(error));
            }
            if self.cache.data.as_ref().is_none_or(|d| now.saturating_sub(d.current_at) >= STALE_MS) {
                return Err(Error::msg("No fresh forecast is available. Wait until the next refresh"));
            }
            return Ok(true);
        }
        if !host_info::capabilities().iter().any(|c| c == "network:http") {
            let message = "Allow internet access in this plugin's permissions, then check again";
            self.cache.error = Some(message.into());
            // No provider request happened. A newly granted permission can be tested
            // immediately; only real requests consume the polling/backoff interval.
            self.cache.next_attempt = 0;
            self.save();
            self.publish()?;
            return Err(Error::msg(message));
        }
        let cfg = self.settings.as_ref().unwrap();
        let mut server_deadline = 0;
        let result = (|| {
            let response = cfg.request().send().map_err(|_| {
                Error::msg("Could not reach Open-Meteo. Check the internet connection and plugin permission")
            })?;
            server_deadline = date_deadline(response.header("Expires")).unwrap_or(0);
            if let Some(retry) = response.header("Retry-After") {
                server_deadline = server_deadline.max(
                    retry
                        .parse::<u64>()
                        .ok()
                        .map(|s| now.saturating_add(s.saturating_mul(1000)))
                        .or_else(|| date_deadline(Some(retry)))
                        .unwrap_or(0),
                );
            }
            if response.status != 200 {
                let hint = match response.status {
                    400 => "Check the forecast location and units",
                    401 | 403 => "Check the paid API key, or leave it empty for personal use of the free API",
                    429 => "Rate limited. Refresh will wait before trying again",
                    300..=399 => "The provider redirected the request; no forecast was accepted",
                    _ => "The provider is unavailable; refresh will try again later",
                };
                return Err(Error::msg(format!("Open-Meteo request failed (HTTP {}). {hint}", response.status)));
            }
            forecast::decode(&response.body, now, &cfg.wind_unit, &cfg.precipitation_unit)
        })();
        match result {
            Ok(snapshot) => {
                self.cache.data = Some(snapshot);
                self.cache.error = None;
                self.cache.failures = 0;
                self.cache.next_attempt = now.saturating_add(3_600_000 + self.jitter_ms).max(server_deadline);
                self.save();
                self.publish()?;
                Ok(false)
            }
            Err(error) => {
                self.cache.failures = self.cache.failures.saturating_add(1).min(5);
                let delay = (900_000_u64 << (self.cache.failures - 1)).min(3 * 3_600_000);
                self.cache.next_attempt = now.saturating_add(delay + self.jitter_ms).max(server_deadline);
                self.cache.error = Some(error.to_string());
                self.save();
                self.publish()?;
                Err(error)
            }
        }
    }
}

impl Plugin for Weather {
    fn init(config: Config) -> Result<Self> {
        let (settings, config_error) = match Settings::read(config) {
            Ok(cfg) => (Some(cfg), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let digest = Sha256::digest(serde_json::to_vec(&serde_json::to_value(&settings)?)?);
        let key = format!("{digest:x}");
        let cache = storage::get(STORE)
            .ok()
            .flatten()
            .filter(|b| b.len() <= 256 * 1024)
            .and_then(|b| serde_json::from_slice::<Cache>(&b).ok())
            .filter(|c| c.key == key && c.valid())
            .unwrap_or(Cache { key, ..Cache::default() });
        let entity = Entity::register(
            EntityDescription::new("weather", "forecast")
                .name(settings.as_ref().map(|c| c.name.as_str()).unwrap_or("Weather"))
                .features(3),
            "unavailable",
            json!({}),
        )?;
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("Weather connection").diagnostic(),
            "installed",
            json!({}),
        )?;
        for (service, name, schema, response) in [
            (
                "test_connection",
                "Check forecast connection",
                json!({"type":"object","additionalProperties":false}),
                ResponseSupport::Optional,
            ),
            (
                "get_forecasts",
                "Get forecasts",
                json!({"type":"object","additionalProperties":false,"properties":{"type":{"type":"string","enum":["daily","hourly"],"default":"daily"}}}),
                ResponseSupport::Only,
            ),
        ] {
            ServiceDef::new("open_meteo", service).name(name).schema(schema).response(response).register()?;
        }
        let mut weather = Self {
            settings,
            config_error,
            cache,
            jitter_ms: u16::from_be_bytes([digest[0], digest[1]]) as u64 % 300 * 1000,
            entity,
            status,
            published: json!({}),
        };
        weather.publish()?;
        if weather.settings.is_some() {
            timers::every("weather", Duration::from_secs(60))?;
        }
        Ok(weather)
    }

    fn on_timer(&mut self, key: &str) -> Result<()> {
        if key == "weather" {
            if timers::now_ms() >= self.cache.next_attempt {
                let _ = self.refresh();
            } else {
                self.publish()?;
            }
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain != "open_meteo" || !matches!(call.service.as_str(), "test_connection" | "get_forecasts") {
            return Err(call.unsupported());
        }
        if !call.entity_ids.is_empty()
            || call.data.as_object().is_none_or(|m| m.keys().any(|k| call.service != "get_forecasts" || k != "type"))
        {
            return Err(Error::invalid("Use the configured forecast location without entity targets or extra fields"));
        }
        let kind = call.data.get("type").map(|v| v.as_str().unwrap_or("")).unwrap_or("daily");
        if !matches!(kind, "daily" | "hourly") {
            return Err(Error::invalid("Choose daily or hourly forecasts"));
        }
        let cached = self.refresh()?;
        if call.service == "test_connection" {
            return Ok(Some(
                json!({"state":"connected","cached":cached, "next_refresh":forecast::iso((self.cache.next_attempt / 1000) as i64)}),
            ));
        }
        Ok(Some(json!({self.entity.id.clone():{
            "forecast":self.published[if kind == "daily" { "forecast" } else { "forecast_hourly" }],
            "temperature_unit":self.published["temperature_unit"], "wind_speed_unit":self.published["wind_speed_unit"],
            "precipitation_unit":self.published["precipitation_unit"]
        }})))
    }
}

export_plugin!(Weather);
