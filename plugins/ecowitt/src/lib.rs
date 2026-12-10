//! Ecowitt weather stations through their Wi-Fi gateway or console (GW1100, GW1200, GW2000,
//! GW3000, WS3900, WN1980 and the like): the outdoor array's temperature, humidity, wind, rain,
//! sun and UV, the gateway's own indoor readings, and each add-on sensor it hears (extra
//! thermometers, soil moisture, leak, air quality, lightning).
//!
//! The gateway serves its live readings as JSON on its local web page, with no account:
//! `GET /get_livedata_info`. Values come as text in the units set in the gateway's own settings,
//! sometimes with the unit inside the value (`"61%"`, `"3.2 m/s"`, `"0.0 mm"`) and sometimes in a
//! `unit` field (`"val": "21.5", "unit": "C"`); both are read, and the unit is kept as the
//! gateway gives it rather than converted. `GET /get_version` names the model and firmware, and
//! `GET /get_network_info` its MAC, which keys the entities.
//!
//! None of these need the gateway's password, which only guards its settings pages.
//!
//! Gateways are found with Ecowitt's own discovery: `CMD_BROADCAST` sent to UDP 46000 in both
//! framings firmware answers (`FF FF 12 03 15` and `FF FF 12 00 04 16`); each gateway answers the
//! sender with its MAC, address and name.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::BTreeMap;

const TIMEOUT: Duration = Duration::from_secs(6);
/// Polls in a row a gateway can miss before its readings show as unavailable.
const MISSES: u32 = 3;
/// How often to look for gateways that weren't found yet.
const RETRY: Duration = Duration::from_secs(60);
const DISCOVERY_PORT: u16 = 46000;
/// `CMD_BROADCAST`: header `FF FF`, command `0x12`, the size and the checksum, with a one-byte
/// size (the published framing) and a two-byte one (what some firmware wants).
pub const BROADCASTS: [&[u8]; 2] = [&[0xFF, 0xFF, 0x12, 0x03, 0x15], &[0xFF, 0xFF, 0x12, 0x00, 0x04, 0x16]];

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

/// `http://host` from what was typed: `192.168.1.30`, `gw2000.lan`, `http://10.0.0.5/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let (scheme, rest) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") => ("http", r),
        Some(_) => return None,
        None => ("http", h),
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("{scheme}://{authority}"))
}

/// A slug for ids: lowercase letters and digits joined by `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').chars().take(64).collect()
}

/// A gateway's answer to [`BROADCASTS`]: (MAC as `aa:bb:…`, address, name such as
/// `GW2000A-WIFI1234 V3.1.2`). The layout after the header, command and two-byte size: the MAC
/// (6 bytes), the IPv4 address (4), the TCP-API port (2), the name's length (1) and the name.
/// Firmware disagrees about the size field, so the name's length is clamped to what arrived.
pub fn parse_broadcast(d: &[u8]) -> Option<(String, String, String)> {
    if d.len() < 18 || d[0] != 0xFF || d[1] != 0xFF || d[2] != 0x12 {
        return None;
    }
    let mac: Vec<String> = d[5..11].iter().map(|b| format!("{b:02x}")).collect();
    let ip = format!("{}.{}.{}.{}", d[11], d[12], d[13], d[14]);
    let len = d[17] as usize;
    let end = (18 + len).min(d.len());
    let name =
        String::from_utf8_lossy(&d[18..end]).trim_matches(|c: char| c.is_whitespace() || c.is_control()).to_string();
    Some((mac.join(":"), ip, name))
}

/// The model from `/get_version`'s `"version": "Version: GW2000A_V3.1.2"`: (model, firmware).
pub fn model_of(v: &Value) -> (String, String) {
    let s = v["version"].as_str().unwrap_or("").trim();
    let s = s.strip_prefix("Version:").unwrap_or(s).trim();
    match s.split_once("_V") {
        Some((m, fw)) if !m.is_empty() => (m.to_string(), fw.to_string()),
        _ if !s.is_empty() => (s.to_string(), String::new()),
        _ => ("Weather station".to_string(), String::new()),
    }
}

/// A number and its unit from the gateway's text: `"21.5"` with `unit: "C"`, `"61%"`,
/// `"3.2 m/s"`, `"1013.2 hPa"`. `None` for `"--"`, `""` and anything without a number.
pub fn split_val(val: &str, unit: Option<&str>) -> Option<(f64, String)> {
    let v = val.trim();
    let end = v
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || ((c == '-' || c == '+') && i == 0)))
        .map_or(v.len(), |(i, _)| i);
    let n: f64 = v[..end].parse().ok().filter(|n: &f64| n.is_finite())?;
    let inline = v[end..].trim();
    let u = unit.map(str::trim).filter(|u| !u.is_empty()).unwrap_or(inline);
    Some((n, unit_name(u)))
}

/// The gateway's unit spellings as the rest of Runewatt writes them.
pub fn unit_name(u: &str) -> String {
    match u {
        "C" | "℃" | "°C" => "°C",
        "F" | "℉" | "°F" => "°F",
        "W/m2" | "w/m2" | "W/m²" => "W/m²",
        "Klux" | "klux" | "KLux" => "klx",
        "Kfc" | "kfc" | "KFC" => "kfc",
        "lux" | "Lux" => "lx",
        "mm/Hr" | "mm/hr" | "mm/h" => "mm/h",
        "in/Hr" | "in/hr" | "in/h" => "in/h",
        "ug/m3" | "µg/m3" | "μg/m3" | "µg/m³" => "µg/m³",
        "knots" | "knot" => "kn",
        "uW/m2" | "µW/m2" => "µW/m²",
        other => other,
    }
    .to_string()
}

/// One number the gateway reported, ready to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// Unique within the gateway: `outdoor_temperature`, `temperature_ch3`.
    pub key: String,
    pub name: String,
    pub value: f64,
    pub unit: String,
    pub class: &'static str,
    pub state_class: &'static str,
    pub icon: &'static str,
}

/// An on/off fact: a leak, a low battery.
#[derive(Debug, Clone, PartialEq)]
pub struct Flag {
    pub key: String,
    pub name: String,
    pub on: bool,
    pub class: &'static str,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Live {
    pub readings: Vec<Reading>,
    pub flags: Vec<Flag>,
}

/// What a kind of reading is: (device class, state class, icon). The class follows the unit
/// where a kind could be either (pressure, speed).
fn kind_of(kind: &str, unit: &str) -> (&'static str, &'static str, &'static str) {
    match kind {
        "temperature" => ("temperature", "measurement", "mdi:thermometer"),
        "humidity" => ("humidity", "measurement", "mdi:water-percent"),
        "pressure" => ("atmospheric_pressure", "measurement", "mdi:gauge"),
        // Beaufort isn't a speed unit charts can convert.
        "wind" if unit.eq_ignore_ascii_case("bft") => ("", "measurement", "mdi:weather-windy"),
        "wind" => ("wind_speed", "measurement", "mdi:weather-windy"),
        "direction" => ("", "measurement", "mdi:compass-outline"),
        "rain_rate" => ("precipitation_intensity", "measurement", "mdi:weather-pouring"),
        // Running totals that start again each day, week, month or year.
        "rain" => ("precipitation", "total_increasing", "mdi:weather-rainy"),
        "irradiance" if unit == "W/m²" => ("irradiance", "measurement", "mdi:white-balance-sunny"),
        "irradiance" => ("illuminance", "measurement", "mdi:white-balance-sunny"),
        "uv" => ("", "measurement", "mdi:sun-wireless"),
        "moisture" => ("moisture", "measurement", "mdi:water"),
        "pm25" => ("pm25", "measurement", "mdi:blur"),
        "pm10" => ("pm10", "measurement", "mdi:blur"),
        "co2" => ("carbon_dioxide", "measurement", "mdi:molecule-co2"),
        "distance" => ("distance", "measurement", "mdi:map-marker-distance"),
        "count" => ("", "total_increasing", "mdi:weather-lightning"),
        "vpd" => ("pressure", "measurement", "mdi:water-thermometer"),
        _ => ("", "measurement", "mdi:gauge"),
    }
}

/// `common_list` ids: (key, name, kind).
const COMMON: &[(&str, &str, &str, &str)] = &[
    ("0x01", "indoor_temperature", "Indoor temperature", "temperature"),
    ("0x06", "indoor_humidity", "Indoor humidity", "humidity"),
    ("0x02", "outdoor_temperature", "Outdoor temperature", "temperature"),
    ("0x07", "outdoor_humidity", "Outdoor humidity", "humidity"),
    ("3", "feels_like", "Feels like", "temperature"),
    ("4", "apparent_temperature", "Apparent temperature", "temperature"),
    ("0xA1", "black_globe_temperature", "Black globe temperature", "temperature"),
    ("0xA2", "wbgt", "Wet-bulb globe temperature", "temperature"),
    ("0x03", "dew_point", "Dew point", "temperature"),
    ("0x04", "wind_chill", "Wind chill", "temperature"),
    ("0x05", "heat_index", "Heat index", "temperature"),
    ("5", "vpd", "Vapor pressure deficit", "vpd"),
    ("0x0B", "wind_speed", "Wind speed", "wind"),
    ("0x0C", "wind_gust", "Wind gust", "wind"),
    ("0x19", "max_daily_gust", "Strongest gust today", "wind"),
    ("0x0A", "wind_direction", "Wind direction", "direction"),
    ("0x6D", "wind_direction_avg", "Wind direction (10-minute average)", "direction"),
    ("0x15", "solar_radiation", "Solar radiation", "irradiance"),
    ("0x17", "uv_index", "UV index", "uv"),
];

/// `rain` and `piezoRain` ids: (key, name, kind). Piezo gauges get a `piezo_` prefix.
const RAIN: &[(&str, &str, &str, &str)] = &[
    ("0x0D", "rain_event", "Rain this event", "rain"),
    ("0x0E", "rain_rate", "Rain rate", "rain_rate"),
    ("0x7D", "rain_hour", "Rain in the last hour", "rain"),
    ("0x7C", "rain_24h", "Rain in the last 24 hours", "rain"),
    ("0x10", "rain_today", "Rain today", "rain"),
    ("0x11", "rain_week", "Rain this week", "rain"),
    ("0x12", "rain_month", "Rain this month", "rain"),
    ("0x13", "rain_year", "Rain this year", "rain"),
    ("0x14", "rain_total", "Rain in total", "rain"),
];

fn text(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("--") && *s != "None")
}

impl Live {
    fn add(&mut self, key: String, name: String, kind: &str, val: Option<&str>, unit: Option<&str>) {
        let Some((value, unit)) = val.and_then(|v| split_val(v, unit)) else { return };
        let (class, state_class, icon) = kind_of(kind, &unit);
        // Kilolux and kilo-foot-candles read as lux, the unit illuminance is shown in.
        let (value, unit) = match unit.as_str() {
            "klx" => (value * 1000.0, "lx".to_string()),
            "kfc" => (value * 10_763.91, "lx".to_string()),
            _ => (value, unit),
        };
        let unit = if kind == "direction" && unit.is_empty() { "°".to_string() } else { unit };
        if self.readings.iter().any(|r| r.key == key) {
            return;
        }
        self.readings.push(Reading { key, name, value, unit, class, state_class, icon });
    }

    fn flag(&mut self, key: String, name: String, on: bool, class: &'static str) {
        if !self.flags.iter().any(|f| f.key == key) {
            self.flags.push(Flag { key, name, on, class });
        }
    }
}

/// Battery levels: some sensors send 0 (fine) or 1 (low), others bars from 0 to 5, and a few
/// 6 for "on mains power". Low is 1 for the first kind and 1 bar or fewer for the second.
pub fn battery_low(v: &Value, bars: bool) -> Option<bool> {
    let n = v.as_str().and_then(|s| s.trim().parse::<f64>().ok()).or_else(|| v.as_f64())?;
    Some(if bars { n <= 1.0 } else { n >= 1.0 })
}

/// A channel sensor's name: the one given in the gateway, else `{what} {channel}`.
fn channel_name(item: &Value, what: &str) -> (String, String) {
    let ch = item["channel"].as_str().map(str::to_string).or_else(|| item["channel"].as_i64().map(|n| n.to_string()));
    let ch = ch.unwrap_or_else(|| "1".into());
    let name = text(&item["name"]).map(str::to_string).unwrap_or_else(|| format!("{what} {ch}"));
    (ch, name)
}

/// Everything in `/get_livedata_info`.
pub fn parse_live(v: &Value) -> Live {
    let mut live = Live::default();
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    for item in list("common_list") {
        let id = item["id"].as_str().unwrap_or("");
        if let Some((_, key, name, kind)) = COMMON.iter().find(|c| c.0.eq_ignore_ascii_case(id)) {
            live.add(key.to_string(), name.to_string(), kind, text(&item["val"]), item["unit"].as_str());
        }
    }
    for (list_key, prefix, label) in [("rain", "", ""), ("piezoRain", "piezo_", "Piezo ")] {
        for item in list(list_key) {
            let id = item["id"].as_str().unwrap_or("");
            if let Some((_, key, name, kind)) = RAIN.iter().find(|c| c.0.eq_ignore_ascii_case(id)) {
                let name = if label.is_empty() { name.to_string() } else { format!("{label}{}", lower_first(name)) };
                live.add(format!("{prefix}{key}"), name, kind, text(&item["val"]), item["unit"].as_str());
            }
            if id == "srain_piezo"
                && let Some(n) = text(&item["val"])
            {
                live.flag("raining".into(), "Raining".into(), n == "1", "moisture");
            }
            if let Some(low) = item.get("battery").and_then(|b| battery_low(b, true)) {
                live.flag(
                    format!("{prefix}rain_battery"),
                    format!("{label}Rain gauge battery").trim().to_string(),
                    low,
                    "battery",
                );
            }
        }
    }
    // The gateway's own indoor sensor (WH25 or the one built in).
    for item in list("wh25") {
        let unit = item["unit"].as_str();
        live.add("indoor_temperature".into(), "Indoor temperature".into(), "temperature", text(&item["intemp"]), unit);
        live.add("indoor_humidity".into(), "Indoor humidity".into(), "humidity", text(&item["inhumi"]), None);
        live.add("absolute_pressure".into(), "Absolute pressure".into(), "pressure", text(&item["abs"]), None);
        live.add("relative_pressure".into(), "Relative pressure".into(), "pressure", text(&item["rel"]), None);
        if let Some(co2) = text(&item["CO2"]) {
            live.add("indoor_co2".into(), "Indoor CO₂".into(), "co2", Some(co2), Some("ppm"));
        }
    }
    for item in list("lightning") {
        live.add("lightning_distance".into(), "Lightning distance".into(), "distance", text(&item["distance"]), None);
        live.add("lightning_count".into(), "Lightning strikes today".into(), "count", text(&item["count"]), Some(""));
        if let Some(low) = item.get("battery").and_then(|b| battery_low(b, true)) {
            live.flag("lightning_battery".into(), "Lightning sensor battery".into(), low, "battery");
        }
    }
    // Extra thermo-hygrometers (WH31), thermometers (WN34), soil (WH51), leaf wetness (WN35).
    for (list_key, what, prefix) in [
        ("ch_aisle", "Temperature", "ch"),
        ("ch_temp", "Thermometer", "temp_ch"),
        ("ch_soil", "Soil moisture", "soil_ch"),
        ("ch_leaf", "Leaf wetness", "leaf_ch"),
    ] {
        for item in list(list_key) {
            let (ch, name) = channel_name(&item, what);
            let unit = item["unit"].as_str();
            let key = |k: &str| format!("{k}_{prefix}{ch}");
            if list_key == "ch_soil" || list_key == "ch_leaf" {
                live.add(key("moisture"), name.clone(), "moisture", text(&item["humidity"]), None);
            } else {
                let temp_name = if list_key == "ch_aisle" && text(&item["name"]).is_none() {
                    format!("Temperature {ch}")
                } else {
                    name.clone()
                };
                live.add(key("temperature"), temp_name, "temperature", text(&item["temp"]), unit);
                let hum_name =
                    text(&item["name"]).map_or_else(|| format!("Humidity {ch}"), |n| format!("{n} humidity"));
                live.add(key("humidity"), hum_name, "humidity", text(&item["humidity"]), None);
            }
            // WH31 sends 0/1; soil, leaf and WN34 sensors send bars.
            if let Some(low) = item.get("battery").and_then(|b| battery_low(b, list_key != "ch_aisle")) {
                live.flag(key("battery"), format!("{name} battery"), low, "battery");
            }
        }
    }
    // Laser distance sensors (WH54): the depth of snow or water under them, and the air gap.
    for item in list("ch_lds") {
        let (ch, name) = channel_name(&item, "Depth");
        // The values usually carry their unit ("955 mm"); the `unit` field is for bare numbers.
        let unit_for = |v: Option<&str>| item["unit"].as_str().filter(|_| v.is_some_and(|d| d.parse::<f64>().is_ok()));
        let (depth, air_gap) = (text(&item["depth"]), text(&item["air"]));
        live.add(format!("depth_ch{ch}"), name.clone(), "distance", depth, unit_for(depth));
        let air = text(&item["name"]).map_or_else(|| format!("Air gap {ch}"), |n| format!("{n} air gap"));
        live.add(format!("air_ch{ch}"), air, "distance", air_gap, unit_for(air_gap));
        if let Some(low) = item.get("battery").and_then(|b| battery_low(b, true)) {
            live.flag(format!("depth_ch{ch}_battery"), format!("{name} battery"), low, "battery");
        }
    }
    // Leak sensors (WH55).
    for item in list("ch_leak") {
        let (ch, name) = channel_name(&item, "Leak");
        let wet =
            item["status"].as_str().map(|s| !matches!(s.trim().to_ascii_lowercase().as_str(), "normal" | "0" | "dry"));
        if let Some(wet) = wet {
            live.flag(format!("leak_ch{ch}"), name.clone(), wet, "moisture");
        }
        if let Some(low) = item.get("battery").and_then(|b| battery_low(b, true)) {
            live.flag(format!("leak_ch{ch}_battery"), format!("{name} battery"), low, "battery");
        }
    }
    // Outdoor particulate sensors (WH41, WH43).
    for item in list("ch_pm25") {
        let (ch, name) = channel_name(&item, "PM2.5");
        live.add(format!("pm25_ch{ch}"), name.clone(), "pm25", text(&item["PM25"]), Some("µg/m³"));
        if let Some(low) = item.get("battery").and_then(|b| battery_low(b, true)) {
            live.flag(format!("pm25_ch{ch}_battery"), format!("{name} battery"), low, "battery");
        }
    }
    // The indoor air-quality station (WH45/WH46).
    for item in list("co2") {
        let unit = item["unit"].as_str();
        live.add(
            "aq_temperature".into(),
            "Air quality station temperature".into(),
            "temperature",
            text(&item["temp"]),
            unit,
        );
        live.add(
            "aq_humidity".into(),
            "Air quality station humidity".into(),
            "humidity",
            text(&item["humidity"]),
            None,
        );
        live.add("aq_pm25".into(), "PM2.5".into(), "pm25", text(&item["PM25"]), Some("µg/m³"));
        live.add("aq_pm10".into(), "PM10".into(), "pm10", text(&item["PM10"]), Some("µg/m³"));
        live.add("aq_co2".into(), "CO₂".into(), "co2", text(&item["CO2"]), Some("ppm"));
        if let Some(low) = item.get("battery").and_then(|b| battery_low(b, true)) {
            live.flag("aq_battery".into(), "Air quality station battery".into(), low, "battery");
        }
    }
    live
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default()
}

/// Gateways that answer the broadcast: (address, name).
fn broadcast() -> Vec<(String, String)> {
    let sock = match UdpSocket::open() {
        Ok(s) => s,
        Err(e) => {
            warn!("looking for Ecowitt gateways: {e}");
            return vec![];
        }
    };
    for frame in BROADCASTS {
        if let Err(e) = sock.broadcast(DISCOVERY_PORT, frame) {
            warn!("looking for Ecowitt gateways: {e}");
            return vec![];
        }
    }
    let mut out: Vec<(String, String)> = vec![];
    for d in sock.collect(Duration::from_secs(2), 512) {
        let Some((_, _, name)) = parse_broadcast(&d.data) else { continue };
        // The address it answered from is the one that's reachable.
        let base = format!("http://{}", d.address);
        if !out.iter().any(|(b, _)| *b == base) {
            out.push((base, name));
        }
    }
    out
}

struct Gateway {
    base: String,
    key: String,
    info: DeviceInfo,
    sensors: BTreeMap<String, Entity>,
    misses: u32,
}

impl Gateway {
    fn get(base: &str, path: &str) -> Result<Value> {
        Request::get(format!("{base}{path}"))
            .timeout(TIMEOUT)
            .send_lan(Trust::TrustOnFirstUse)?
            .error_for_status()?
            .json()
    }

    fn show(&mut self, live: &Live) -> Result<()> {
        for r in &live.readings {
            let attrs = || {
                let mut a = json!({ "unit_of_measurement": r.unit, "state_class": r.state_class });
                if !r.class.is_empty() {
                    a["device_class"] = json!(r.class);
                }
                a
            };
            let state = format_value(r.value);
            if let Some(e) = self.sensors.get_mut(&r.key) {
                e.set(&state, attrs())?;
                continue;
            }
            let mut d = EntityDescription::new("sensor", format!("ecowitt_{}_{}", self.key, r.key))
                .name(r.name.clone())
                .device(&self.info)
                .unit(&r.unit)
                .icon(r.icon)
                .state_class(r.state_class);
            if !r.class.is_empty() {
                d = d.device_class(r.class);
            }
            self.sensors.insert(r.key.clone(), Entity::register(d, &state, attrs())?);
        }
        for f in &live.flags {
            let state = if f.on { "on" } else { "off" };
            let attrs = json!({ "device_class": f.class });
            if let Some(e) = self.sensors.get_mut(&f.key) {
                e.set(state, attrs)?;
                continue;
            }
            let mut d = EntityDescription::new("binary_sensor", format!("ecowitt_{}_{}", self.key, f.key))
                .name(f.name.clone())
                .device(&self.info)
                .device_class(f.class);
            if f.class == "battery" {
                d = d.diagnostic();
            }
            self.sensors.insert(f.key.clone(), Entity::register(d, state, attrs)?);
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        match Self::get(&self.base, "/get_livedata_info") {
            Ok(v) => {
                if self.misses >= MISSES {
                    info!("The Ecowitt gateway at {} answers again", self.base);
                }
                self.misses = 0;
                self.show(&parse_live(&v))
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("The Ecowitt gateway at {} isn't answering: {e}", self.base);
                    for s in self.sensors.values_mut() {
                        s.unavailable()?;
                    }
                }
                Ok(())
            }
        }
    }
}

/// A reading as text: up to two decimals, without trailing zeros.
pub fn format_value(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

struct Ecowitt {
    cfg: Cfg,
    /// By the slug of the MAC (or the address when the gateway won't say).
    gateways: BTreeMap<String, Gateway>,
    ticks: u32,
}

impl Ecowitt {
    fn add(&mut self, base: &str) -> Result<()> {
        if self.gateways.values().any(|g| g.base == base) {
            return Ok(());
        }
        let version = Gateway::get(base, "/get_version")
            .map_err(|e| Error::msg(format!("{base} didn't answer like an Ecowitt gateway: {e}")))?;
        let (model, firmware) = model_of(&version);
        let mac = Gateway::get(base, "/get_network_info")
            .ok()
            .and_then(|n| n["mac"].as_str().map(str::to_string))
            .filter(|m| !m.trim().is_empty());
        let key = slug(mac.as_deref().unwrap_or_else(|| base.split_once("://").map_or(base, |(_, r)| r)));
        if self.gateways.contains_key(&key) {
            return Ok(());
        }
        let mut info =
            DeviceInfo::new(format!("ecowitt:{key}"), format!("Ecowitt {model}")).manufacturer("Ecowitt").model(&model);
        if !firmware.is_empty() {
            info = info.sw_version(&firmware);
        }
        let mut g = Gateway { base: base.to_string(), key: key.clone(), info, sensors: BTreeMap::new(), misses: 0 };
        g.poll()?;
        info!("Ecowitt {model} at {base}: {} readings", g.sensors.len());
        self.gateways.insert(key, g);
        Ok(())
    }

    /// Adds what answers; the first trouble, for settings to show.
    fn scan(&mut self, discover: bool) -> Option<Error> {
        let mut found: Vec<String> = self.cfg.hosts.iter().filter_map(|h| base_url(h)).collect();
        if discover && self.cfg.discover {
            found.extend(broadcast().into_iter().map(|(b, _)| b));
        }
        let mut first = None;
        for b in found {
            if let Err(e) = self.add(&b) {
                warn!("{b}: {e}");
                first.get_or_insert(e);
            }
        }
        first
    }
}

impl Plugin for Ecowitt {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no addresses are set: turn discovery on or add an address");
        }
        if let Some(bad) = cfg.hosts.iter().find(|h| !h.trim().is_empty() && base_url(h).is_none()) {
            return Err(Error::invalid(format!("{bad:?} isn't a gateway address (like 192.168.1.30)")));
        }
        let poll = Duration::from_secs(cfg.poll_seconds.max(10));
        let mut me = Ecowitt { cfg, gateways: BTreeMap::new(), ticks: 0 };
        // A gateway that isn't up yet is retried every minute rather than failing the start.
        me.scan(true);
        info!("{} Ecowitt gateways", me.gateways.len());
        ServiceDef::new("ecowitt", "discover")
            .description("Look for Ecowitt gateways on the network again.")
            .register()?;
        timers::every("poll", poll)?;
        timers::every("discover", RETRY)?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            self.ticks = self.ticks.wrapping_add(1);
            // Typed addresses are retried every minute; the broadcast every ten.
            self.scan(self.ticks.is_multiple_of(10));
            return Ok(());
        }
        for g in self.gateways.values_mut() {
            g.poll()?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("ecowitt", "discover") {
            let before = self.gateways.len();
            self.scan(true);
            return Ok(Some(json!({ "found": self.gateways.len() - before, "gateways": self.gateways.len() })));
        }
        Err(call.unsupported())
    }
}

export_plugin!(Ecowitt);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_units() {
        assert_eq!(split_val("21.5", Some("C")), Some((21.5, "°C".into())));
        assert_eq!(split_val("61%", None), Some((61.0, "%".into())));
        assert_eq!(split_val("3.2 m/s", None), Some((3.2, "m/s".into())));
        assert_eq!(split_val("-4.1", Some("℃")), Some((-4.1, "°C".into())));
        assert_eq!(split_val("0.0 mm/Hr", None), Some((0.0, "mm/h".into())));
        assert_eq!(split_val("123.45 W/m2", None), Some((123.45, "W/m²".into())));
        assert_eq!(split_val("1013.2 hPa", None), Some((1013.2, "hPa".into())));
        assert_eq!(split_val("--", None), None);
        assert_eq!(split_val("", None), None);
        assert_eq!(format_value(21.50), "21.5");
        assert_eq!(format_value(3.0), "3");
        assert_eq!(format_value(-0.001), "0");
    }

    #[test]
    fn models_and_addresses() {
        assert_eq!(model_of(&json!({ "version": "Version: GW2000A_V3.1.2" })), ("GW2000A".into(), "3.1.2".into()));
        assert_eq!(model_of(&json!({ "version": "GW1100B" })), ("GW1100B".into(), String::new()));
        assert_eq!(model_of(&json!({})).0, "Weather station");
        assert_eq!(base_url("192.168.1.30").as_deref(), Some("http://192.168.1.30"));
        assert_eq!(base_url("http://gw.lan/").as_deref(), Some("http://gw.lan"));
        assert_eq!(base_url("https://gw.lan"), None);
    }

    #[test]
    fn reads_the_broadcast_answer() {
        let mut d = vec![0xFF, 0xFF, 0x12, 0x00, 0x27];
        d.extend([0x48, 0x3F, 0xDA, 0x12, 0x34, 0x56]);
        d.extend([192, 168, 1, 30]);
        d.extend(45000u16.to_be_bytes());
        let name = b"GW2000A-WIFI3456 V3.1.2";
        d.push(name.len() as u8);
        d.extend(name);
        d.push(0);
        assert_eq!(
            parse_broadcast(&d),
            Some(("48:3f:da:12:34:56".into(), "192.168.1.30".into(), "GW2000A-WIFI3456 V3.1.2".into()))
        );
        assert_eq!(parse_broadcast(b"nope"), None);
    }

    #[test]
    fn reads_live_data() {
        let v = json!({
            "common_list": [
                { "id": "0x02", "val": "12.3", "unit": "C" },
                { "id": "0x07", "val": "61%" },
                { "id": "3", "val": "11.8", "unit": "C" },
                { "id": "0x03", "val": "4.9", "unit": "C" },
                { "id": "0x0B", "val": "3.2 m/s" },
                { "id": "0x0C", "val": "5.1 m/s" },
                { "id": "0x0A", "val": "245" },
                { "id": "0x15", "val": "123.45 W/m2" },
                { "id": "0x17", "val": "2" },
                { "id": "4", "val": "11.2", "unit": "C" },
                { "id": "0x99", "val": "7" }
            ],
            "rain": [
                { "id": "0x0E", "val": "1.2 mm/Hr" },
                { "id": "0x10", "val": "4.8 mm" },
                { "id": "0x13", "val": "612.0 mm", "battery": "4" }
            ],
            "wh25": [{ "intemp": "21.4", "unit": "C", "inhumi": "44%", "abs": "1001.3 hPa", "rel": "1013.2 hPa" }],
            "lightning": [{ "distance": "--", "timestamp": "--", "count": "0", "battery": "5" }],
            "ch_aisle": [{ "channel": "2", "name": "Garage", "battery": "1", "temp": "8.0", "unit": "C", "humidity": "70%" }],
            "ch_soil": [{ "channel": "1", "name": "", "battery": "5", "humidity": "31%" }],
            "ch_leak": [{ "channel": "1", "name": "Under the sink", "battery": "3", "status": "Leaking" }],
            "piezoRain": [{ "id": "srain_piezo", "val": "1" }, { "id": "0x0E", "val": "--.-" }, { "id": "0x10", "val": "2.4 mm" }],
            "ch_lds": [{ "channel": "2", "name": "", "unit": "mm", "battery": "5", "air": "3044 mm", "depth": "955 mm" }]
        });
        let live = parse_live(&v);
        let r = |k: &str| live.readings.iter().find(|r| r.key == k).cloned();
        assert_eq!(
            r("outdoor_temperature").map(|r| (r.value, r.unit, r.class)),
            Some((12.3, "°C".into(), "temperature"))
        );
        assert_eq!(r("outdoor_humidity").map(|r| r.value), Some(61.0));
        assert_eq!(r("wind_speed").map(|r| (r.value, r.unit)), Some((3.2, "m/s".into())));
        assert_eq!(r("wind_direction").map(|r| r.unit), Some("°".into()));
        assert_eq!(r("solar_radiation").map(|r| r.class), Some("irradiance"));
        assert_eq!(r("rain_rate").map(|r| (r.unit, r.class)), Some(("mm/h".into(), "precipitation_intensity")));
        assert_eq!(r("rain_today").map(|r| r.state_class), Some("total_increasing"));
        assert_eq!(r("relative_pressure").map(|r| r.value), Some(1013.2));
        assert_eq!(r("indoor_temperature").map(|r| r.unit), Some("°C".into()));
        assert_eq!(r("lightning_distance"), None, "no strike yet");
        assert_eq!(r("lightning_count").map(|r| r.value), Some(0.0));
        assert_eq!(r("temperature_ch2").map(|r| r.name), Some("Garage".into()));
        assert_eq!(r("humidity_ch2").map(|r| r.name), Some("Garage humidity".into()));
        assert_eq!(r("moisture_soil_ch1").map(|r| (r.name, r.value)), Some(("Soil moisture 1".into(), 31.0)));
        assert!(!live.readings.iter().any(|r| r.name.contains('7')), "unknown ids are left out");
        let f = |k: &str| live.flags.iter().find(|f| f.key == k).map(|f| f.on);
        assert_eq!(f("battery_ch2"), Some(true), "WH31 sends 1 for low");
        assert_eq!(f("battery_soil_ch1"), Some(false), "5 bars is full");
        assert_eq!(f("leak_ch1"), Some(true));
        assert_eq!(f("rain_battery"), Some(false));
        assert_eq!(f("raining"), Some(true));
        assert_eq!(r("apparent_temperature").map(|r| r.value), Some(11.2));
        assert_eq!(r("piezo_rain_today").map(|r| (r.name, r.value)), Some(("Piezo rain today".into(), 2.4)));
        assert_eq!(r("piezo_rain_rate"), None, "--.- is no reading");
        assert_eq!(r("depth_ch2").map(|r| (r.name, r.value, r.unit)), Some(("Depth 2".into(), 955.0, "mm".into())));
        assert_eq!(r("air_ch2").map(|r| r.value), Some(3044.0));
        // Kilolux reads as lux.
        let live = parse_live(
            &json!({ "common_list": [{ "id": "0x15", "val": "12.50 Klux" }, { "id": "0x0B", "val": "3 BFT" }] }),
        );
        assert_eq!(live.readings[0].value, 12_500.0);
        assert_eq!((live.readings[0].unit.as_str(), live.readings[0].class), ("lx", "illuminance"));
        assert_eq!(live.readings[1].class, "", "Beaufort has no device class");
    }
}
