//! Jandy iAqualink (iAqua systems) through Zodiac's cloud API.
//!
//! 1. POST prod.zodiac-io.com/users/v1/login  {api_key, email, password}
//!    -> session_id, authentication_token, id, userPoolOAuth.{IdToken, RefreshToken}
//! 2. GET  r-api.iaqualink.net/v2/devices.json?user_id&timestamp&signature
//!    signature = hex(HMAC-SHA1("<user_id>,<timestamp>", signing key)); Bearer IdToken
//! 3. GET  p-api.iaqualink.net/v2/mobile/session.json?actionID=command&command=<cmd>&serial&sessionID
//!    get_home -> home_screen, get_devices -> devices_screen; set_* commands are TOGGLES
//!    and answer with the refreshed screen.
//!
//! 401 -> POST /users/v1/refresh {email, refresh_token}, falling back to a full login.

use hmac::{Hmac, Mac};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use sha1::Sha1;
use std::collections::BTreeMap;
mod setup;

const API_KEY: &str = "EOOEMOW4YR6QNB07";
const SIGNING_KEY: &str = "cj7iYKjiKxOqiLcN65PffA";
const LOGIN_URL: &str = "https://prod.zodiac-io.com/users/v1/login";
const REFRESH_URL: &str = "https://prod.zodiac-io.com/users/v1/refresh";
const DEVICES_URL: &str = "https://r-api.iaqualink.net/v2/devices.json";
const SESSION_URL: &str = "https://p-api.iaqualink.net/v2/mobile/session.json";
const UA: &str = "okhttp/3.14.7";

// climate: TARGET_TEMPERATURE | TURN_OFF | TURN_ON
const CLIMATE_FEATURES: u32 = 1 | 128 | 256;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Cfg {
    email: String,
    password: String,
    #[serde(default)]
    serial: Option<String>,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    30
}

#[derive(Deserialize, serde::Serialize, Clone, Default)]
struct Auth {
    #[serde(default)]
    binding: String,
    session_id: String,
    user_id: String,
    id_token: String,
    refresh_token: String,
}

#[derive(Deserialize)]
struct LoginResp {
    session_id: String,
    id: Value,
    #[serde(rename = "userPoolOAuth")]
    oauth: OAuth,
}
#[derive(Deserialize)]
struct OAuth {
    #[serde(rename = "IdToken")]
    id_token: String,
    #[serde(rename = "RefreshToken", default)]
    refresh_token: Option<String>,
}

#[derive(Clone, Debug)]
struct Aux {
    key: String,
    label: String,
    state: String,
    kind: String,
}

/// home_screen / devices_screen are lists of single-key objects.
fn merge_screen(v: &Value, key: &str) -> Result<Vec<(String, Value)>> {
    let list = v.get(key).and_then(Value::as_array).ok_or_else(|| Error::msg(format!("response has no {key}")))?;
    if list.len() > 256 {
        bail!("iAqualink returned an oversized screen");
    }
    Ok(list.iter().filter_map(Value::as_object).flat_map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone()))).collect())
}

struct Pool {
    cfg: Cfg,
    auth: Auth,
    serial: String,
    name: String,
    dev: DeviceInfo,
    home: BTreeMap<String, String>,
    aux: Vec<Aux>,
    unit: &'static str,
    entities: BTreeMap<String, Entity>,
    online: bool,
    status: Entity,
    choices: Vec<Value>,
    retry_at: u64,
    failures: u32,
    blocked: bool,
    ready: bool,
    seen: std::collections::BTreeSet<String>,
}

impl Pool {
    fn parse_home(&mut self, v: &Value) -> Result<()> {
        let mut home = BTreeMap::new();
        for (k, v) in merge_screen(v, "home_screen")? {
            if let Some(s) = v.as_str()
                && s.len() <= 128
            {
                home.insert(k, self.public_text(s, 128));
            }
        }
        self.online = home.get("status").map(String::as_str) == Some("Online");
        self.unit = if home.get("temp_scale").map(String::as_str) == Some("C") { "°C" } else { "°F" };
        self.home = home;
        Ok(())
    }

    fn parse_devices(&mut self, v: &Value) -> Result<()> {
        let mut aux = vec![];
        for (k, v) in merge_screen(v, "devices_screen")? {
            if k == "status" && v.as_str() != Some("Online") {
                self.online = false;
            }
            if !k
                .strip_prefix("aux_")
                .is_some_and(|n| !n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()))
            {
                continue;
            }
            let mut attrs = BTreeMap::new();
            for item in v.as_array().into_iter().flatten().filter_map(Value::as_object) {
                for (ak, av) in item {
                    attrs.insert(ak.clone(), av.as_str().unwrap_or_default().to_string());
                }
            }
            let label = self.public_text(attrs.get("label").unwrap_or(&k), 160);
            let kind = attrs.get("type").cloned().unwrap_or_else(|| "0".into());
            aux.push(Aux { key: k.clone(), label, state: attrs.get("state").cloned().unwrap_or_default(), kind });
        }
        self.aux = aux;
        Ok(())
    }

    fn h(&self, k: &str) -> Option<&str> {
        self.home.get(k).map(String::as_str).filter(|s| !s.is_empty())
    }

    fn ensure(&mut self, key: &str, desc: EntityDescription) -> Result<()> {
        if !self.entities.contains_key(key) {
            let e = Entity::register(desc.device(&self.dev), "unknown", json!({}))?;
            self.entities.insert(key.to_string(), e);
        }
        Ok(())
    }

    fn set(&mut self, key: &str, state: &str, attrs: Value) -> Result<()> {
        self.seen.insert(key.into());
        if let Some(e) = self.entities.get_mut(key) {
            e.set(state, attrs)?;
        }
        Ok(())
    }

    fn publish(&mut self) -> Result<()> {
        self.seen.clear();
        if !self.online {
            for e in self.entities.values_mut() {
                e.unavailable()?;
            }
            return Ok(());
        }
        let s = &self.serial.clone();
        let unit = self.unit;
        for (key, label) in
            [("pool_temp", "Pool Temperature"), ("spa_temp", "Spa Temperature"), ("air_temp", "Air Temperature")]
        {
            self.ensure(
                key,
                EntityDescription::new("sensor", format!("{s}-{key}"))
                    .name(format!("{} {label}", self.name))
                    .device_class("temperature")
                    .unit(unit),
            )?;
            let v = self.h(key).unwrap_or("unknown").to_string();
            self.set(
                key,
                &v,
                json!({ "unit_of_measurement": unit, "device_class": "temperature", "state_class": "measurement" }),
            )?;
        }
        for (key, label) in [("pool_pump", "Pool Pump"), ("spa_pump", "Spa Pump")] {
            if self.h(key).is_none() {
                continue;
            }
            self.ensure(
                key,
                EntityDescription::new("switch", format!("{s}-{key}"))
                    .name(format!("{} {label}", self.name))
                    .icon("mdi:pump"),
            )?;
            let on = if self.h(key) == Some("1") { "on" } else { "off" };
            self.set(key, on, json!({}))?;
        }
        for (key, sp, temp, label) in [
            ("pool_heater", "pool_set_point", "pool_temp", "Pool Heater"),
            ("spa_heater", "spa_set_point", "spa_temp", "Spa Heater"),
        ] {
            if self.h(key).is_none() {
                continue;
            }
            self.ensure(
                key,
                EntityDescription::new("climate", format!("{s}-{key}"))
                    .name(format!("{} {label}", self.name))
                    .features(CLIMATE_FEATURES),
            )?;
            let st = self.h(key).unwrap_or("0");
            let (mode, action) = match st {
                "1" => ("heat", "heating"),
                "3" => ("heat", "idle"),
                _ => ("off", "off"),
            };
            let (min, max) = if unit == "°C" { (1, 40) } else { (34, 104) };
            let num = |k: &str| self.h(k).and_then(|v| v.parse::<f64>().ok());
            let attrs = json!({
                "hvac_modes": ["off", "heat"],
                "hvac_action": action,
                "current_temperature": num(temp),
                "temperature": num(sp),
                "min_temp": min, "max_temp": max, "target_temp_step": 1,
                "temperature_unit": unit,
            });
            self.set(key, mode, attrs)?;
        }
        if self.h("freeze_protection").is_some() {
            self.ensure(
                "freeze_protection",
                EntityDescription::new("binary_sensor", format!("{s}-freeze"))
                    .name(format!("{} Freeze Protection", self.name))
                    .device_class("cold"),
            )?;
            let on = if self.h("freeze_protection") == Some("1") { "on" } else { "off" };
            self.set("freeze_protection", on, json!({}))?;
        }
        for (key, label, unit) in
            [("ph", "pH", None), ("orp", "ORP", Some("mV")), ("pool_salinity", "Pool Salinity", Some("ppm"))]
        {
            let Some(v) = self.h(key).map(String::from) else { continue };
            let mut d = EntityDescription::new("sensor", format!("{s}-{key}")).name(format!("{} {label}", self.name));
            if let Some(u) = unit {
                d = d.unit(u);
            }
            self.ensure(key, d)?;
            self.set(key, &v, json!({}))?;
        }
        for a in self.aux.clone() {
            let is_light = a.kind == "1" || a.kind == "2" || a.label.to_ascii_uppercase().contains("LIGHT");
            let domain = if is_light { "light" } else { "switch" };
            let mut desc = EntityDescription::new(domain, format!("{s}-{}", a.key)).name(&a.label);
            if is_light {
                desc = desc.icon("mdi:pool");
            }
            self.ensure(&a.key, desc)?;
            let on = if a.state == "1" { "on" } else { "off" };
            let attrs = if is_light {
                json!({ "color_mode": "onoff", "supported_color_modes": ["onoff"], "aux": a.key })
            } else {
                json!({ "aux": a.key })
            };
            self.set(&a.key, on, attrs)?;
        }
        for (key, e) in &mut self.entities {
            if !self.seen.contains(key) {
                e.unavailable()?;
            }
        }
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        let home = self.session("get_home", &[("attached_test", "true".into()), ("country", "us".into())])?;
        self.parse_home(&home)?;
        if self.online {
            let devs = self.session("get_devices", &[])?;
            self.parse_devices(&devs)?;
        }
        self.publish()
    }

    fn key_for(&self, entity_id: &str) -> Option<String> {
        self.entities.iter().find(|(_, e)| e.id == entity_id).map(|(k, _)| k.clone())
    }

    fn is_on(&self, key: &str) -> bool {
        if key.starts_with("aux_") {
            return self.aux.iter().any(|a| a.key == key && a.state == "1");
        }
        matches!(self.h(key), Some("1") | Some("3"))
    }

    /// iAqualink commands toggle; only send when the state actually differs.
    fn switch_to(&mut self, key: &str, on: bool) -> Result<()> {
        if self.is_on(key) == on {
            return Ok(());
        }
        if let Some(n) = key.strip_prefix("aux_") {
            let r = self.session(&format!("set_aux_{n}"), &[])?;
            self.parse_devices(&r)?;
        } else {
            let r = self.session(&format!("set_{key}"), &[])?;
            self.parse_home(&r)?;
        }
        Ok(())
    }

    fn set_temperature(&mut self, key: &str, t: f64) -> Result<()> {
        let (min, max) = if self.unit == "°C" { (1.0, 40.0) } else { (34.0, 104.0) };
        if !(min..=max).contains(&t) {
            bail!("temperature {t} outside {min}..{max}");
        }
        let t = format!("{}", t.round() as i64);
        // Both set points are sent together; spa first if the system has one.
        let mut args = vec![];
        let spa = self.h("spa_set_point").map(String::from);
        let pool = self.h("pool_set_point").map(String::from).unwrap_or_default();
        let is_spa = key == "spa_heater";
        if let Some(spa) = spa {
            args.push(("temp1", if is_spa { t.clone() } else { spa }));
            args.push(("temp2", if is_spa { pool } else { t }));
        } else {
            args.push(("temp1", t));
        }
        let r = self.session("set_temps", &args)?;
        self.parse_home(&r)
    }
}

impl Plugin for Pool {
    fn init(config: Config) -> Result<Self> {
        Self::start(config)
    }
    fn on_timer(&mut self, _: &str) -> Result<()> {
        self.poll(false)
    }
    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        self.configure(config)
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        self.service(call)
    }
}
export_plugin!(Pool);
