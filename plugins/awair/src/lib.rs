//! Awair air quality monitors over their Local API: HTTP JSON on port 80.
//!
//! `GET /air-data/latest` has the current readings (score, temperature, humidity, CO₂,
//! VOCs, PM2.5 ...); `GET /settings/config/data` says which device it is (`device_uuid` like
//! `awair-element_5366`, MAC, firmware). The Local API is off until it's turned on in the
//! Awair Home app (Awair+ › Awair APIs › Local API). Devices announce themselves over mDNS as
//! `_http._tcp` services named `AWAIR-...`, or are typed in.

use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::BTreeMap;

const MDNS: &str = "_http._tcp.local.";
const TIMEOUT: Duration = Duration::from_secs(5);
/// Polls in a row a device can miss before it shows as unavailable.
const MISSES: u32 = 3;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    30
}

/// What a reading becomes: (key in `/air-data/latest`, name, device class, unit, decimals).
/// The Omni adds light and sound; the rest are on every device with the Local API.
pub const READINGS: &[(&str, &str, &str, &str, u32)] = &[
    ("score", "Score", "", "", 0),
    ("temp", "Temperature", "temperature", "°C", 1),
    ("humid", "Humidity", "humidity", "%", 1),
    ("co2", "CO₂", "carbon_dioxide", "ppm", 0),
    ("voc", "VOC", "volatile_organic_compounds_parts", "ppb", 0),
    ("pm25", "PM2.5", "pm25", "µg/m³", 0),
    ("pm10_est", "PM10", "pm10", "µg/m³", 0),
    ("dew_point", "Dew point", "temperature", "°C", 1),
    ("abs_humid", "Absolute humidity", "absolute_humidity", "g/m³", 1),
    ("lux", "Illuminance", "illuminance", "lx", 0),
    ("spl_a", "Sound level", "sound_pressure", "dBA", 0),
];

/// The model from a `device_uuid` like `awair-element_5366`.
pub fn model(uuid: &str) -> &'static str {
    match uuid.split('_').next().unwrap_or("") {
        "awair-element" => "Awair Element",
        "awair-omni" => "Awair Omni",
        "awair-mint" => "Awair Mint",
        "awair-r2" => "Awair (2nd Edition)",
        "awair-glow-c" => "Awair Glow C",
        _ => "Awair",
    }
}

/// A number with `decimals` places, without trailing zeros past the point.
pub fn number(v: f64, decimals: u32) -> String {
    let s = format!("{v:.*}", decimals as usize);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// Readings from `/air-data/latest` that this device has, in `READINGS` order: (index, value).
pub fn readings(data: &Value) -> Vec<(usize, f64)> {
    READINGS.iter().enumerate().filter_map(|(i, (key, ..))| data[*key].as_f64().map(|v| (i, v))).collect()
}

fn base(host: &str) -> String {
    format!("http://{host}")
}

fn get(host: &str, path: &str) -> Result<Value> {
    let r = Request::get(format!("{}{path}", base(host))).timeout(TIMEOUT).send_lan(Trust::PublicRoots)?;
    if r.status == 404 {
        bail!("{host} has no Local API: turn it on in the Awair Home app (Awair+ › Awair APIs › Local API)");
    }
    r.error_for_status()?.json()
}

struct Device {
    host: String,
    name: String,
    info: DeviceInfo,
    uuid: String,
    /// By `READINGS` key.
    sensors: BTreeMap<&'static str, Entity>,
    misses: u32,
}

impl Device {
    fn update(&mut self, data: &Value) -> Result<()> {
        for (i, v) in readings(data) {
            let (key, label, class, unit, decimals) = READINGS[i];
            if !self.sensors.contains_key(key) {
                let mut d = EntityDescription::new("sensor", format!("{}-{key}", self.uuid))
                    .name(format!("{} {label}", self.name))
                    .device(&self.info)
                    .state_class("measurement");
                if !class.is_empty() {
                    d = d.device_class(class);
                }
                if !unit.is_empty() {
                    d = d.unit(unit);
                }
                if key == "score" {
                    d = d.icon("mdi:blur");
                }
                self.sensors.insert(key, Entity::register(d, "unknown", json!({}))?);
            }
            let mut a = json!({ "state_class": "measurement" });
            if !unit.is_empty() {
                a["unit_of_measurement"] = json!(unit);
            }
            if !class.is_empty() {
                a["device_class"] = json!(class);
            }
            self.sensors.get_mut(key).expect("registered").set(&number(v, decimals), a)?;
        }
        Ok(())
    }

    fn unavailable(&mut self) -> Result<()> {
        for e in self.sensors.values_mut() {
            e.unavailable()?;
        }
        Ok(())
    }
}

struct Awair {
    cfg: Cfg,
    /// By device uuid.
    devices: BTreeMap<String, Device>,
}

impl Awair {
    fn add(&mut self, host: &str) -> Result<()> {
        let config = get(host, "/settings/config/data")?;
        let uuid = config["device_uuid"].as_str().unwrap_or("").to_string();
        if !uuid.starts_with("awair") {
            bail!("{host} doesn't look like an Awair");
        }
        if let Some(d) = self.devices.get_mut(&uuid) {
            if d.host != host {
                info!("{} moved to {host}", d.name);
                d.host = host.to_string();
            }
            return Ok(());
        }
        let data = get(host, "/air-data/latest")?;
        let model = model(&uuid);
        let mac = config["wifi_mac"].as_str().unwrap_or("").to_string();
        // There's no name on the device; the model plus the uuid's number tells two apart.
        let n = uuid.rsplit('_').next().filter(|n| *n != uuid).unwrap_or("");
        let name = if n.is_empty() { model.to_string() } else { format!("{model} {n}") };
        let mut info = DeviceInfo::new(format!("awair:{uuid}"), &name)
            .manufacturer("Awair")
            .model(model)
            .serial_number(uuid.clone())
            .sw_version(config["fw_version"].as_str().unwrap_or(""));
        if !mac.is_empty() {
            info = info.connection("mac", mac.to_ascii_lowercase());
        }
        let mut d =
            Device { host: host.to_string(), name, info, uuid: uuid.clone(), sensors: BTreeMap::new(), misses: 0 };
        d.update(&data)?;
        info!("{} at {host} ({} readings)", d.name, d.sensors.len());
        self.devices.insert(uuid, d);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut hosts: Vec<(String, bool)> =
            self.cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).map(|h| (h, true)).collect();
        if self.cfg.discover {
            match browse_mdns(MDNS, Duration::from_secs(3)) {
                Ok(found) => {
                    for s in found {
                        // Plenty of things serve HTTP; Awair names its service AWAIR-ELEM-123ABC and so on.
                        if !s.instance_name.to_ascii_lowercase().starts_with("awair") {
                            continue;
                        }
                        if let Some(ip) = s.addresses.first() {
                            let h = if s.port == 80 || s.port == 0 { ip.clone() } else { format!("{ip}:{}", s.port) };
                            hosts.push((h, false));
                        }
                    }
                }
                Err(e) => warn!("looking for Awair devices: {e}"),
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for (h, _typed) in hosts {
            if !seen.insert(h.clone()) || self.devices.values().any(|d| d.host == h) {
                continue;
            }
            if let Err(e) = self.add(&h) {
                warn!("{h}: {e}");
            }
        }
        Ok(())
    }

    fn refresh(&mut self, uuid: &str) -> Result<()> {
        let d = self.devices.get_mut(uuid).expect("device");
        match get(&d.host, "/air-data/latest") {
            Ok(data) => {
                d.misses = 0;
                d.update(&data)
            }
            Err(e) => {
                d.misses += 1;
                if d.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", d.name, d.host);
                }
                if d.misses >= MISSES { d.unavailable() } else { Ok(()) }
            }
        }
    }
}

impl Plugin for Awair {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no device addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("awair", "discover").description("Look for new Awair devices on the network.").register()?;
        let mut me = Awair { cfg, devices: BTreeMap::new() };
        me.scan()?;
        info!("{} Awair devices", me.devices.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(10)))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            return self.scan();
        }
        let ids: Vec<String> = self.devices.keys().cloned().collect();
        for id in ids {
            self.refresh(&id)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("awair", "discover") {
            let before = self.devices.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.devices.len() - before, "devices": self.devices.len() })));
        }
        Err(call.unsupported())
    }
}

export_plugin!(Awair);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_air_data() {
        let element = json!({ "timestamp": "2026-11-28T20:15:00.000Z", "score": 88, "dew_point": 9.81, "temp": 21.62,
            "humid": 51.43, "abs_humid": 9.81, "co2": 612, "co2_est": 512, "voc": 145, "voc_baseline": 2537,
            "voc_h2_raw": 26, "voc_ethanol_raw": 37, "pm25": 4, "pm10_est": 5 });
        let r = readings(&element);
        assert_eq!(r.len(), 9);
        assert_eq!(READINGS[r[1].0].0, "temp");
        assert_eq!(number(r[1].1, 1), "21.6");
        assert_eq!(number(612.0, 0), "612");
        assert_eq!(number(51.0, 1), "51");
        assert_eq!(readings(&json!({ "score": 70, "lux": 220.5, "spl_a": 41.2 })).len(), 3);
        assert_eq!(model("awair-element_5366"), "Awair Element");
        assert_eq!(model("awair-omni_77"), "Awair Omni");
        assert_eq!(model("awair-new_1"), "Awair");
    }
}
