//! Core configuration (`/api/config`, WS `get_config`).

use crate::storage::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreConfig {
    pub location_name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub elevation: i64,
    pub radius: i64,
    /// `"metric"` or `"us_customary"`.
    pub unit_system: String,
    pub time_zone: String,
    pub currency: String,
    pub country: Option<String>,
    pub language: String,
    pub external_url: Option<String>,
    pub internal_url: Option<String>,
    /// More addresses the home answers at (a LAN name, an IP, a tailnet name, ...). Runewatt's
    /// own; Home Assistant has only the two above.
    pub other_urls: Vec<String>,
    /// Reverse proxies in front of Runewatt (`tailscale serve`, Caddy, nginx): IP addresses or
    /// networks (`172.18.0.0/16`). A request from one of them is taken to come from the address
    /// it names in `X-Forwarded-For`. Runewatt's own; Home Assistant's `http.trusted_proxies`.
    pub trusted_proxies: Vec<String>,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            location_name: "Home".into(),
            latitude: 52.3731339,
            longitude: 4.8903147,
            elevation: 0,
            radius: 100,
            unit_system: "metric".into(),
            time_zone: "UTC".into(),
            currency: "EUR".into(),
            country: None,
            language: "en".into(),
            external_url: None,
            internal_url: None,
            other_urls: Vec::new(),
            trusted_proxies: Vec::new(),
        }
    }
}

impl CoreConfig {
    /// Every address the home is reached at: external, internal, then the others.
    pub fn home_urls(&self) -> impl Iterator<Item = &str> {
        self.external_url.iter().chain(&self.internal_url).chain(&self.other_urls).map(String::as_str)
    }

    /// Load `<config>/.storage/core.config`, writing defaults on first run. The first run takes
    /// its time zone from `TZ` (as containers are usually given it) when that names one.
    pub fn load_or_init(dir: Option<&Path>) -> Result<Self, crate::storage::StorageError> {
        let Some(store) = Store::new(dir, "core.config", 1, 4) else { return Ok(Self::default()) };
        match store.load() {
            Ok(Some(c)) => Ok(c),
            Ok(None) => {
                let mut c = Self::default();
                if let Some(tz) = std::env::var("TZ").ok().filter(|t| is_zone_name(t)) {
                    c.time_zone = tz;
                }
                store.save(&c)?;
                Ok(c)
            }
            Err(e @ crate::storage::StorageError::Io { .. }) => Err(e),
            // Neither the file nor its backup is readable (a copy was kept aside). Run on the
            // defaults rather than not at all, and don't write them over the file yet: the
            // owner may want to repair it. The next settings change saves.
            Err(e) => {
                tracing::error!("running on default home settings: {e}");
                Ok(Self::default())
            }
        }
    }

    /// Write `<config>/.storage/core.config` (no-op without a config dir).
    pub fn save(&self, dir: Option<&Path>) -> Result<(), crate::storage::StorageError> {
        match Store::new(dir, "core.config", 1, 4) {
            Some(store) => store.save(self),
            None => Ok(()),
        }
    }

    fn unit_system_json(&self) -> Value {
        if self.unit_system == "us_customary" {
            json!({"length": "mi", "accumulated_precipitation": "in", "area": "ft²", "mass": "lb",
                   "pressure": "psi", "temperature": "°F", "volume": "gal", "wind_speed": "mph"})
        } else {
            json!({"length": "km", "accumulated_precipitation": "mm", "area": "m²", "mass": "g",
                   "pressure": "Pa", "temperature": "°C", "volume": "L", "wind_speed": "m/s"})
        }
    }

    /// The HA `/api/config` payload.
    pub fn as_api_json(&self, components: &[String], config_dir: &str, state: &str) -> Value {
        json!({
            "allowlist_external_dirs": [],
            "allowlist_external_urls": [],
            "components": components,
            "config_dir": config_dir,
            "config_source": "storage",
            "country": self.country,
            "currency": self.currency,
            "debug": false,
            "elevation": self.elevation,
            "external_url": self.external_url,
            "internal_url": self.internal_url,
            "language": self.language,
            "latitude": self.latitude,
            "location_name": self.location_name,
            "longitude": self.longitude,
            "radius": self.radius,
            "recovery_mode": false,
            "safe_mode": false,
            "state": state,
            "time_zone": self.time_zone,
            "unit_system": self.unit_system_json(),
            "version": crate::HA_COMPAT_VERSION,
            "whitelist_external_dirs": [],
            "runewatt_version": crate::RUNEWATT_VERSION,
        })
    }
}

/// Whether `tz` looks like an IANA time zone name ("UTC", "Europe/Amsterdam"), not a POSIX rule
/// ("EST5EDT,M3.2.0,M11.1.0") or a file path (":/etc/localtime").
pub fn is_zone_name(tz: &str) -> bool {
    tz == "UTC"
        || (tz.contains('/')
            && tz.split('/').all(|p| {
                p.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    && p.chars().all(|ch| ch.is_ascii_alphanumeric() || "_-+".contains(ch))
            }))
}

#[cfg(test)]
mod zone_tests {
    use super::is_zone_name;

    #[test]
    fn zone_names() {
        for ok in ["UTC", "Europe/Amsterdam", "America/Argentina/Buenos_Aires", "Etc/GMT+5"] {
            assert!(is_zone_name(ok), "{ok}");
        }
        for bad in ["", "EST5EDT,M3.2.0,M11.1.0", ":/etc/localtime", "/usr/share/zoneinfo/UTC", "Europe//x", "europe/x"]
        {
            assert!(!is_zone_name(bad), "{bad}");
        }
    }
}
