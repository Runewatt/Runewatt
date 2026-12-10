//! Tesla Wall Connector (Gen 3) over its local HTTP API, which needs no sign-in.
//!
//! `GET /api/1/version` names the charger (serial number, part number, firmware).
//! `GET /api/1/vitals` is the live state: `vehicle_connected`, `contactor_closed` (power is
//! flowing), `evse_state`, `vehicle_current_a`, per-phase `currentA_a`…`currentC_a` and
//! `voltageA_v`…`voltageC_v`, `grid_v`, `grid_hz`, `session_energy_wh`, `session_s` and
//! temperatures. `GET /api/1/lifetime` has the totals, `energy_wh` among them. Some firmware
//! writes `nan` for a number it doesn't have, which isn't JSON, so that is read as null.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(5);
/// Polls in a row the charger can miss before everything shows as unavailable.
const MISSES: u32 = 3;
/// How often (in polls) to read the lifetime totals.
const LIFETIME_EVERY: u32 = 6;

/// `evse_state` codes and what they mean.
pub const STATES: &[(u64, &str)] = &[
    (0, "booting"),
    (1, "not_connected"),
    (2, "connected"),
    (4, "ready"),
    (6, "negotiating"),
    (7, "error"),
    (8, "charging_finished"),
    (9, "waiting_car"),
    (10, "charging_reduced"),
    (11, "charging"),
];

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    10
}

/// `http://host` from what was typed: `192.168.1.60`, `http://wallconnector.local/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let rest = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") => r,
        Some(_) => return None,
        None => h,
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("http://{authority}"))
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

/// JSON from the charger, with its `nan`s read as null.
pub fn parse(text: &str) -> Result<Value> {
    let mut out = String::with_capacity(text.len());
    let mut in_str = false;
    let mut esc = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if !in_str {
            let head = rest.char_indices().nth(4).map_or(rest, |(i, _)| &rest[..i]);
            let lower = head.to_ascii_lowercase();
            if lower.starts_with("-nan") || lower.starts_with("nan") {
                out.push_str("null");
                rest = &rest[if lower.starts_with('-') { 4 } else { 3 }..];
                continue;
            }
        }
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    Ok(serde_json::from_str(&out)?)
}

/// What the charger's readings show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub connected: Option<bool>,
    pub charging: Option<bool>,
    pub status: Option<&'static str>,
    /// W, from each phase's current and voltage.
    pub power: Option<f64>,
    pub current: Option<f64>,
    pub grid_voltage: Option<f64>,
    pub grid_frequency: Option<f64>,
    /// Wh.
    pub session_energy: Option<f64>,
    pub handle_temperature: Option<f64>,
    /// Wh.
    pub energy: Option<f64>,
}

pub fn read_vitals(v: &Value) -> Reading {
    let n = |k: &str| v[k].as_f64().filter(|x| x.is_finite());
    let phases: Vec<f64> = ["A", "B", "C"]
        .iter()
        .filter_map(|p| Some(n(&format!("current{p}_a"))? * n(&format!("voltage{p}_v"))?))
        .collect();
    Reading {
        connected: v["vehicle_connected"].as_bool(),
        charging: v["contactor_closed"].as_bool(),
        status: v["evse_state"].as_u64().map(|s| STATES.iter().find(|(c, _)| *c == s).map_or("unknown", |(_, n)| n)),
        power: (!phases.is_empty()).then(|| phases.iter().sum::<f64>().max(0.0)),
        current: n("vehicle_current_a"),
        grid_voltage: n("grid_v"),
        grid_frequency: n("grid_hz"),
        session_energy: n("session_energy_wh"),
        handle_temperature: n("handle_temp_c"),
        energy: None,
    }
}

/// A reading's key, name, unit, device class, state class, decimals and icon.
type Row = (&'static str, &'static str, &'static str, &'static str, &'static str, usize, &'static str);
const ROWS: &[Row] = &[
    ("power", "Power", "W", "power", "measurement", 0, "mdi:ev-station"),
    ("current", "Current", "A", "current", "measurement", 1, "mdi:current-ac"),
    ("session_energy", "Session energy", "kWh", "energy", "total_increasing", 2, "mdi:ev-plug-tesla"),
    ("energy", "Energy", "kWh", "energy", "total_increasing", 3, "mdi:lightning-bolt"),
    ("grid_voltage", "Grid voltage", "V", "voltage", "measurement", 0, "mdi:sine-wave"),
    ("grid_frequency", "Grid frequency", "Hz", "frequency", "measurement", 2, "mdi:sine-wave"),
    ("handle_temperature", "Handle temperature", "°C", "temperature", "measurement", 1, "mdi:thermometer"),
];

fn value(r: &Reading, key: &str) -> Option<f64> {
    match key {
        "power" => r.power,
        "current" => r.current,
        "session_energy" => r.session_energy.map(|w| w / 1000.0),
        "energy" => r.energy.map(|w| w / 1000.0),
        "grid_voltage" => r.grid_voltage,
        "grid_frequency" => r.grid_frequency,
        "handle_temperature" => r.handle_temperature,
        _ => None,
    }
}

struct WallConnector {
    base: String,
    key: String,
    info: DeviceInfo,
    sensors: Vec<(&'static str, Entity)>,
    status: Entity,
    connected: Entity,
    charging: Entity,
    energy: Option<f64>,
    misses: u32,
    polls: u32,
}

fn get(base: &str, path: &str) -> Result<Value> {
    let r = Request::get(format!("{base}/api/1/{path}"))
        .timeout(TIMEOUT)
        .send_lan(Trust::PublicRoots)?
        .error_for_status()?;
    parse(&r.text()?)
}

impl WallConnector {
    fn read(&mut self) -> Result<Reading> {
        let mut r = read_vitals(&get(&self.base, "vitals")?);
        if self.polls.is_multiple_of(LIFETIME_EVERY)
            && let Ok(l) = get(&self.base, "lifetime")
            && let Some(e) = l["energy_wh"].as_f64().filter(|x| x.is_finite())
        {
            self.energy = Some(e);
        }
        r.energy = self.energy;
        Ok(r)
    }

    fn show(&mut self, r: &Reading) -> Result<()> {
        for (key, name, unit, class, state_class, _, icon) in ROWS {
            if value(r, key).is_none() || self.sensors.iter().any(|(k, _)| k == key) {
                continue;
            }
            let d = EntityDescription::new("sensor", format!("{}_{key}", self.key))
                .name(*name)
                .device(&self.info)
                .unit(unit)
                .icon(icon)
                .device_class(class)
                .state_class(state_class);
            self.sensors.push((key, Entity::register(d, "unknown", json!({}))?));
        }
        for (key, e) in &mut self.sensors {
            let Some((_, _, unit, class, state_class, dp, _)) = ROWS.iter().find(|row| row.0 == *key) else { continue };
            match value(r, key) {
                Some(v) => e.set(
                    &format!("{v:.dp$}"),
                    json!({ "unit_of_measurement": unit, "state_class": state_class, "device_class": class }),
                )?,
                None => e.set("unknown", json!({}))?,
            };
        }
        let options: Vec<&str> = STATES.iter().map(|(_, n)| *n).chain(["unknown"]).collect();
        self.status.set(r.status.unwrap_or("unknown"), json!({ "device_class": "enum", "options": options }))?;
        let on_off = |b: Option<bool>| match b {
            Some(true) => "on",
            Some(false) => "off",
            None => "unknown",
        };
        self.connected.set(on_off(r.connected), json!({ "device_class": "plug" }))?;
        self.charging.set(on_off(r.charging), json!({ "device_class": "battery_charging" }))?;
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        match self.read() {
            Ok(r) => {
                if self.misses >= MISSES {
                    info!("The Wall Connector at {} answers again", self.base);
                }
                self.misses = 0;
                self.show(&r)?;
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("The Wall Connector at {} isn't answering: {e}", self.base);
                    for (_, s) in &mut self.sensors {
                        s.unavailable()?;
                    }
                    self.status.unavailable()?;
                    self.connected.unavailable()?;
                    self.charging.unavailable()?;
                }
            }
        }
        self.polls = self.polls.wrapping_add(1);
        Ok(())
    }
}

impl Plugin for WallConnector {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let base = base_url(&cfg.host).ok_or_else(|| {
            Error::invalid(format!("{:?} isn't a Wall Connector address (like 192.168.1.60)", cfg.host))
        })?;
        let version = get(&base, "version").map_err(|e| {
            Error::msg(format!("{base} didn't answer like a Tesla Wall Connector (Gen 3 or later): {e}"))
        })?;
        let serial = version["serial_number"].as_str().map(str::trim).filter(|s| !s.is_empty());
        let key = slug(serial.unwrap_or_else(|| base.trim_start_matches("http://")));
        let mut info = DeviceInfo::new(format!("tesla_wall_connector:{key}"), "Wall Connector")
            .manufacturer("Tesla")
            .model(version["part_number"].as_str().unwrap_or("Wall Connector"));
        if let Some(fw) = version["firmware_version"].as_str() {
            info = info.sw_version(fw);
        }
        let status = Entity::register(
            EntityDescription::new("sensor", format!("{key}_status"))
                .name("Status")
                .device(&info)
                .device_class("enum")
                .icon("mdi:ev-station"),
            "unknown",
            json!({}),
        )?;
        let connected = Entity::register(
            EntityDescription::new("binary_sensor", format!("{key}_vehicle_connected"))
                .name("Vehicle connected")
                .device(&info)
                .device_class("plug"),
            "unknown",
            json!({}),
        )?;
        let charging = Entity::register(
            EntityDescription::new("binary_sensor", format!("{key}_charging"))
                .name("Charging")
                .device(&info)
                .device_class("battery_charging"),
            "unknown",
            json!({}),
        )?;
        let mut me = WallConnector {
            base,
            key,
            info,
            sensors: vec![],
            status,
            connected,
            charging,
            energy: None,
            misses: 0,
            polls: 0,
        };
        let r = me.read()?;
        me.show(&r)?;
        me.polls = 1;
        info!("Wall Connector {} at {}", serial.unwrap_or("(no serial number)"), me.base);
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(5)))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }
}

export_plugin!(WallConnector);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.60").as_deref(), Some("http://192.168.1.60"));
        assert_eq!(base_url(" http://wallconnector.local/ ").as_deref(), Some("http://wallconnector.local"));
        assert_eq!(base_url("https://x"), None);
        assert_eq!(base_url(""), None);
    }

    #[test]
    fn nan_reads_as_null() {
        let v = parse(r#"{"avg_startup_temp":nan,"x":-nan,"name":"banana nan","energy_wh":123}"#).unwrap();
        assert!(v["avg_startup_temp"].is_null());
        assert!(v["x"].is_null());
        assert_eq!(v["name"], "banana nan");
        assert_eq!(v["energy_wh"], 123);
    }

    #[test]
    fn reads_vitals_while_charging() {
        let v = json!({ "contactor_closed": true, "vehicle_connected": true, "evse_state": 11, "vehicle_current_a": 31.9,
            "currentA_a": 31.9, "currentB_a": 0.1, "currentC_a": 0.0, "voltageA_v": 239.0, "voltageB_v": 0.0, "voltageC_v": 0.0,
            "grid_v": 239.4, "grid_hz": 59.98, "session_energy_wh": 4521.5, "handle_temp_c": 28.3 });
        let r = read_vitals(&v);
        assert_eq!(r.connected, Some(true));
        assert_eq!(r.charging, Some(true));
        assert_eq!(r.status, Some("charging"));
        assert!((r.power.unwrap() - 7624.1).abs() < 0.01);
        assert_eq!(value(&r, "session_energy"), Some(4.5215));
        assert_eq!(read_vitals(&json!({ "evse_state": 3 })).status, Some("unknown"));
        assert_eq!(read_vitals(&json!({})).power, None);
    }
}
