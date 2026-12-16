//! Tesla Powerwall 2 and Powerwall+ systems, read from the Tesla Backup Gateway on the local
//! network: what the panels make, what the home uses, what goes to and comes from the grid,
//! the Powerwalls' charge and power, whether the grid is up, the backup reserve and the
//! operating mode, and running energy totals for the Energy page.
//!
//! The gateway answers over HTTPS with a self-signed certificate, trusted the first time and
//! pinned after that. Every reading needs a session: `POST /api/login/Basic` as `customer` with
//! the gateway's password gives a token and cookies, which are sent with each request and
//! renewed when the gateway stops taking them. Readings come from `/api/meters/aggregates`
//! (power and lifetime counters for the grid, solar, battery and home),
//! `/api/system_status/soe`, `/api/system_status/grid_status`, `/api/operation` and
//! `/api/system_status`.
//!
//! The reserve and mode are only shown: the local API takes changes to them only from an
//! installer sign-in, so they're changed in the Tesla app.
//!
//! Powerwall 3 has no such API on the home network, so it can't be read this way.
//!
//! Signs: grid power is positive while the home draws from the grid; battery power is positive
//! while the Powerwalls discharge. That is how the gateway reports them.

mod parse;

use parse::Aggregates;
use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(10);
/// Polls in a row the gateway can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// How long to wait before trying settings that need changing again.
const SETUP_RETRY: Duration = Duration::from_secs(30 * 60);
/// How long the gateway refuses sign-ins after too many.
const LOCKED_OUT: Duration = Duration::from_secs(5 * 60);
const DEVICE: &str = "powerwall:gateway";

const NO_LOCAL_API: &str = "The gateway at {address} has no local API to read. Powerwall 3 doesn't offer one on the home network, so it can't be read this way; Powerwall 2 and Powerwall+ do.";

#[derive(Deserialize)]
#[serde(default)]
struct Cfg {
    host: String,
    password: String,
    email: String,
    poll_seconds: u64,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg { host: String::new(), password: String::new(), email: String::new(), poll_seconds: 10 }
    }
}

/// The address typed in, without a scheme or path: `192.168.1.40`, `https://powerwall/`.
pub fn address(host: &str) -> Option<String> {
    let h = host.trim();
    let h = h.strip_prefix("https://").or_else(|| h.strip_prefix("http://")).unwrap_or(h);
    let h = h.split('/').next().unwrap_or("").trim();
    (!h.is_empty() && !h.contains(char::is_whitespace)).then(|| h.to_string())
}

pub fn slug(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    s.trim_matches('_').to_string()
}

enum Fail {
    /// The gateway didn't answer; try again at the next poll.
    Down(String),
    /// The settings need changing.
    Setup(String),
    /// The gateway turned the session away.
    Auth,
    /// The gateway is refusing sign-ins for a while.
    Busy(String),
}

struct Session {
    base: String,
    address: String,
    token: Option<String>,
    cookie: Option<String>,
}

#[derive(Default, Clone)]
struct Info {
    din: String,
    version: String,
    site_name: String,
}

#[derive(Default)]
struct Reading {
    a: Aggregates,
    soe: Option<f64>,
    grid: Option<(&'static str, bool)>,
    mode: Option<&'static str>,
    reserve: Option<f64>,
    full: Option<f64>,
    remaining: Option<f64>,
}

/// A reading's key, unit, device class, state class, decimals and icon.
type Row = (&'static str, &'static str, &'static str, &'static str, usize, &'static str);
const ROWS: &[Row] = &[
    ("solar_power", "W", "power", "measurement", 0, "mdi:solar-power"),
    ("grid_power", "W", "power", "measurement", 0, "mdi:transmission-tower"),
    ("home_power", "W", "power", "measurement", 0, "mdi:home-lightning-bolt"),
    ("battery_power", "W", "power", "measurement", 0, "mdi:home-battery"),
    ("battery", "%", "battery", "measurement", 0, "mdi:battery"),
    ("battery_stored", "kWh", "energy_storage", "measurement", 2, "mdi:home-battery"),
    ("battery_capacity", "kWh", "energy_storage", "measurement", 2, "mdi:home-battery-outline"),
    ("backup_reserve", "%", "", "measurement", 0, "mdi:shield-home"),
    ("solar_energy", "kWh", "energy", "total_increasing", 3, "mdi:solar-power-variant"),
    ("grid_import", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-import"),
    ("grid_export", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-export"),
    ("home_energy", "kWh", "energy", "total_increasing", 3, "mdi:home-lightning-bolt"),
    ("battery_charged", "kWh", "energy", "total_increasing", 3, "mdi:battery-arrow-up"),
    ("battery_discharged", "kWh", "energy", "total_increasing", 3, "mdi:battery-arrow-down"),
];

fn value(r: &Reading, key: &str) -> Option<f64> {
    let kwh = |wh: Option<f64>| wh.map(|w| w / 1000.0);
    let a = &r.a;
    match key {
        // Panels show a few watts of draw at night.
        "solar_power" => a.solar.power.map(|w| w.max(0.0)),
        "grid_power" => a.site.power,
        "home_power" => a.load.power,
        "battery_power" => a.battery.power,
        "battery" => r.soe.map(parse::app_percent),
        "battery_stored" => kwh(r.remaining),
        "battery_capacity" => kwh(r.full),
        "backup_reserve" => r.reserve.map(parse::app_percent),
        "solar_energy" => kwh(a.solar.exported),
        "grid_import" => kwh(a.site.imported),
        "grid_export" => kwh(a.site.exported),
        "home_energy" => kwh(a.load.imported),
        "battery_charged" => kwh(a.battery.imported),
        "battery_discharged" => kwh(a.battery.exported),
        _ => None,
    }
}

fn attrs(unit: &str, class: &str, state_class: &str) -> Value {
    let mut a = json!({ "unit_of_measurement": unit, "state_class": state_class });
    if !class.is_empty() {
        a["device_class"] = json!(class);
    }
    a
}

struct Powerwall {
    cfg: Cfg,
    status: Entity,
    session: Option<Session>,
    info: Option<Info>,
    sensors: Vec<(&'static str, Entity)>,
    grid_status: Option<Entity>,
    grid_up: Option<Entity>,
    mode: Option<Entity>,
    misses: u32,
    /// The gateway refused the password: not tried again until the settings change.
    refused: Option<String>,
}

impl Powerwall {
    fn device(&self) -> DeviceInfo {
        let name = self.info.as_ref().map(|i| i.site_name.as_str()).filter(|n| !n.is_empty()).unwrap_or("Powerwall");
        let d = DeviceInfo::new(DEVICE, name).manufacturer("Tesla").model("Powerwall");
        match (&self.info, &self.session) {
            (Some(i), Some(s)) => {
                let d = d.sw_version(&i.version).address(&s.address);
                if i.din.is_empty() { d } else { d.serial_number(&i.din) }
            }
            _ => d,
        }
    }

    fn key(&self) -> String {
        let din = self.info.as_ref().map(|i| slug(&i.din)).unwrap_or_default();
        if din.is_empty() { slug(&self.cfg.host) } else { din }
    }

    // ---- requests ----

    fn login(&mut self) -> Result<Session, Fail> {
        if let Some(why) = &self.refused {
            return Err(Fail::Setup(why.clone()));
        }
        let Some(address) = address(&self.cfg.host) else {
            return Err(Fail::Setup(
                "Enter the gateway's address. Your router's list of devices shows it; the gateway's name there often starts with TEG or 1232100.".into(),
            ));
        };
        if self.cfg.password.is_empty() {
            return Err(Fail::Setup("Enter the gateway's password.".into()));
        }
        let base = format!("https://{address}");
        let body = json!({
            "username": "customer",
            "email": self.cfg.email.trim(),
            "password": self.cfg.password,
            "force_sm_off": false,
        });
        let r = Request::post(format!("{base}/api/login/Basic"))
            .json(&body)
            .map_err(|e| Fail::Down(e.to_string()))?
            .timeout(TIMEOUT)
            .send_lan(Trust::TrustOnFirstUse)
            .map_err(|e| gone(&address, &e))?;
        match r.status {
            200..=299 => {}
            401 | 403 => {
                let why = "The gateway refused the password. On a Powerwall 2 or Powerwall+ it's the last five characters of the gateway's serial number (on the sticker inside the gateway's door), unless it was changed; the Tesla app can reset it.".to_string();
                self.refused = Some(why.clone());
                return Err(Fail::Setup(why));
            }
            429 => return Err(busy()),
            404 => return Err(Fail::Setup(NO_LOCAL_API.replace("{address}", &address))),
            s => return Err(Fail::Down(format!("The gateway answered the sign-in with HTTP {s}"))),
        }
        let token = r.json().ok().and_then(|v: Value| v.get("token").and_then(Value::as_str).map(str::to_string));
        let cookie = parse::cookies(&r.headers);
        if token.is_none() && cookie.is_none() {
            return Err(Fail::Down("The gateway's sign-in answer has no session in it".into()));
        }
        Ok(Session { base, address, token, cookie })
    }

    fn get(s: &Session, path: &str) -> Result<Response, Fail> {
        let mut req = Request::get(format!("{}{path}", s.base)).timeout(TIMEOUT);
        if let Some(t) = &s.token {
            req = req.bearer(t);
        }
        if let Some(c) = &s.cookie {
            req = req.header("Cookie", c.clone());
        }
        let r = req.send_lan(Trust::TrustOnFirstUse).map_err(|e| gone(&s.address, &e))?;
        match r.status {
            401 | 403 => Err(Fail::Auth),
            429 => Err(busy()),
            _ => Ok(r),
        }
    }

    /// A path every Powerwall 2 gateway has.
    fn need(s: &Session, path: &str) -> Result<Value, Fail> {
        let r = Self::get(s, path)?;
        if r.status == 404 {
            return Err(Fail::Setup(NO_LOCAL_API.replace("{address}", &s.address)));
        }
        if !r.ok() {
            return Err(Fail::Down(format!("The gateway answered {path} with HTTP {}", r.status)));
        }
        r.json().map_err(|_| Fail::Down(format!("The gateway's answer to {path} isn't readable")))
    }

    /// A path some firmware doesn't have: `None` when it isn't there.
    fn want(s: &Session, path: &str) -> Result<Option<Value>, Fail> {
        match Self::get(s, path) {
            Ok(r) if r.ok() => Ok(r.json().ok()),
            Ok(_) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn read(&mut self) -> Result<Reading, Fail> {
        let Some(s) = &self.session else { return Err(Fail::Auth) };
        if self.info.is_none() {
            let st = Self::need(s, "/api/status")?;
            let name = Self::want(s, "/api/site_info/site_name")?;
            let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
            self.info = Some(Info {
                din: text(&st, "din"),
                version: text(&st, "version"),
                site_name: name.map(|n| text(&n, "site_name")).unwrap_or_default(),
            });
        }
        let agg = Self::need(s, "/api/meters/aggregates")?;
        let soe = Self::need(s, "/api/system_status/soe")?;
        let grid = Self::want(s, "/api/system_status/grid_status")?;
        let op = Self::want(s, "/api/operation")?;
        let sys = Self::want(s, "/api/system_status")?;
        let num = |v: &Option<Value>, k: &str| v.as_ref().and_then(|v| v.get(k)).and_then(Value::as_f64);
        Ok(Reading {
            a: parse::aggregates(&agg),
            soe: soe.get("percentage").and_then(Value::as_f64),
            grid: grid.as_ref().and_then(|g| g.get("grid_status")).and_then(Value::as_str).and_then(parse::grid),
            mode: op.as_ref().and_then(parse::mode),
            reserve: num(&op, "backup_reserve_percent"),
            full: num(&sys, "nominal_full_pack_energy"),
            remaining: num(&sys, "nominal_energy_remaining"),
        })
    }

    // ---- entities ----

    fn show(&mut self, r: &Reading) -> Result<()> {
        let key = self.key();
        let device = self.device();
        for row in ROWS {
            let (k, unit, class, state_class, _, icon) = *row;
            if value(r, k).is_none() || self.sensors.iter().any(|(x, _)| *x == k) {
                continue;
            }
            let d = EntityDescription::new("sensor", format!("{key}_{k}"))
                .translation_key(k)
                .device(&device)
                .unit(unit)
                .icon(icon);
            let d = if class.is_empty() { d } else { d.device_class(class) };
            self.sensors.push((k, Entity::register(d.state_class(state_class), "unknown", json!({}))?));
        }
        for (k, e) in &mut self.sensors {
            let Some((_, unit, class, state_class, dp, _)) = ROWS.iter().find(|row| row.0 == *k) else { continue };
            let mut a = attrs(unit, class, state_class);
            // The gateway's own figure, before it's scaled the way the Tesla app shows it.
            match *k {
                "battery" => a["gateway_percent"] = json!(r.soe),
                "backup_reserve" => a["gateway_percent"] = json!(r.reserve),
                _ => {}
            }
            match value(r, k) {
                Some(v) => e.set(&format!("{v:.dp$}"), a)?,
                None => e.set("unknown", json!({}))?,
            };
        }
        if let Some((state, up)) = r.grid {
            if self.grid_status.is_none() {
                let d = EntityDescription::new("sensor", format!("{key}_grid_status"))
                    .translation_key("grid_status")
                    .device(&device)
                    .device_class("enum")
                    .icon("mdi:transmission-tower");
                self.grid_status = Some(Entity::register(d, "unknown", json!({}))?);
                let d = EntityDescription::new("binary_sensor", format!("{key}_grid"))
                    .translation_key("grid")
                    .device(&device)
                    .device_class("power");
                self.grid_up = Some(Entity::register(d, "unknown", json!({}))?);
            }
            if let Some(e) = self.grid_status.as_mut() {
                e.set(state, json!({ "device_class": "enum", "options": parse::GRID_STATES }))?;
            }
            if let Some(e) = self.grid_up.as_mut() {
                e.set(if up { "on" } else { "off" }, json!({ "device_class": "power" }))?;
            }
        }
        if let Some(m) = r.mode {
            if self.mode.is_none() {
                let d = EntityDescription::new("sensor", format!("{key}_operation_mode"))
                    .translation_key("operation_mode")
                    .device(&device)
                    .device_class("enum")
                    .icon("mdi:home-battery");
                self.mode = Some(Entity::register(d, "unknown", json!({}))?);
            }
            if let Some(e) = self.mode.as_mut() {
                e.set(m, json!({ "device_class": "enum", "options": parse::MODES }))?;
            }
        }
        Ok(())
    }

    fn all_unavailable(&mut self) -> Result<()> {
        for (_, e) in &mut self.sensors {
            e.unavailable()?;
        }
        for e in [&mut self.grid_status, &mut self.grid_up, &mut self.mode].into_iter().flatten() {
            e.unavailable()?;
        }
        Ok(())
    }

    fn connected(&mut self) -> Result<()> {
        let (Some(s), Some(i)) = (&self.session, &self.info) else { return Ok(()) };
        self.status.set(
            "connected",
            json!({ "address": s.address, "serial_number": i.din, "firmware": i.version, "site_name": i.site_name }),
        )?;
        Ok(())
    }

    // ---- polling ----

    /// Signs in when needed and reads; a session the gateway turns away is renewed once.
    fn cycle(&mut self) -> Result<Reading, Fail> {
        if self.session.is_none() {
            self.session = Some(self.login()?);
        }
        match self.read() {
            Err(Fail::Auth) => {
                self.session = Some(self.login()?);
                match self.read() {
                    Err(Fail::Auth) => Err(Fail::Setup(
                        "The gateway takes the password but then refuses to answer. If this is a Powerwall 3, it has no local API to read.".into(),
                    )),
                    r => r,
                }
            }
            r => r,
        }
    }

    fn poll(&mut self) -> Result<()> {
        let every = Duration::from_secs(self.cfg.poll_seconds.max(5));
        let next = match self.cycle() {
            Ok(r) => {
                if self.misses >= MISSES {
                    info!("The Powerwall gateway answers again");
                }
                self.misses = 0;
                self.show(&r)?;
                self.connected()?;
                every
            }
            Err(Fail::Setup(why)) => {
                self.session = None;
                self.all_unavailable()?;
                self.status.set("needs_setup", json!({ "error": why }))?;
                SETUP_RETRY
            }
            Err(Fail::Busy(why)) => {
                self.session = None;
                self.status.set("unavailable", json!({ "error": why }))?;
                LOCKED_OUT
            }
            Err(f) => {
                self.misses += 1;
                let why = match f {
                    Fail::Down(s) => s,
                    _ => "The gateway turned the session away".into(),
                };
                if self.misses >= MISSES || self.status.state() != Some("connected") {
                    if self.misses == MISSES {
                        warn!("The Powerwall gateway isn't answering: {why}");
                    }
                    self.session = None;
                    self.all_unavailable()?;
                    self.status.set("unavailable", json!({ "error": why }))?;
                }
                every
            }
        };
        timers::schedule("poll", next, Some(SETUP_RETRY))
    }

    fn apply(&mut self, cfg: Cfg) {
        self.cfg = cfg;
        self.session = None;
        self.refused = None;
        self.misses = 0;
    }
}

fn busy() -> Fail {
    Fail::Busy("The gateway is refusing sign-ins for a few minutes after too many tries. Runewatt tries again in five minutes.".into())
}

/// The gateway didn't answer: say so, and say what to do when its certificate changed.
fn gone(address: &str, e: &Error) -> Fail {
    let s = e.to_string();
    if s.contains("certificate changed") {
        Fail::Setup(format!(
            "The gateway at {address} shows a different certificate than the first time. A replaced gateway can do that, and so can another device taking its address. If you replaced the gateway, remove the Powerwall plugin and add it again to trust the new one."
        ))
    } else {
        Fail::Down(format!("The gateway at {address} didn't answer: {s}"))
    }
}

impl Plugin for Powerwall {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("powerwall", "test_connection")
            .description("Sign in to the gateway and read it.")
            .response(ResponseSupport::Optional)
            .register()?;
        let device = DeviceInfo::new(DEVICE, "Powerwall").manufacturer("Tesla").model("Powerwall");
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic().device(&device),
            "unavailable",
            json!({ "error": "Signing in to the gateway." }),
        )?;
        let mut me = Powerwall {
            cfg: Cfg::default(),
            status,
            session: None,
            info: None,
            sensors: vec![],
            grid_status: None,
            grid_up: None,
            mode: None,
            misses: 0,
            refused: None,
        };
        me.apply(cfg);
        me.poll()?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "poll" => self.poll(),
            _ => Ok(()),
        }
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        self.apply(config.de()?);
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match (call.domain.as_str(), call.service.as_str()) {
            ("powerwall", "test_connection") => {
                self.session = None;
                self.refused = None;
                self.misses = MISSES.saturating_sub(1);
                self.poll()?;
                let Some(i) = self.info.as_ref().filter(|_| self.status.state() == Some("connected")) else {
                    bail!("The gateway can't be read yet. The connection status says why.");
                };
                Ok(Some(json!({
                    "result": format!("Connected to the Powerwall gateway {} (firmware {})", i.din, i.version)
                })))
            }
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(Powerwall);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(address("192.168.1.40").as_deref(), Some("192.168.1.40"));
        assert_eq!(address(" https://powerwall/ ").as_deref(), Some("powerwall"));
        assert_eq!(address("http://10.0.0.9:443/api").as_deref(), Some("10.0.0.9:443"));
        assert_eq!(address(""), None);
        assert_eq!(address("two words"), None);
        assert_eq!(slug("1232100-00-E--TG123"), "1232100_00_e__tg123");
    }

    #[test]
    fn values() {
        let r = Reading {
            a: parse::aggregates(&json!({
                "site": { "instant_power": 500.0, "energy_imported": 1_500.0, "energy_exported": 2_000.0 },
                "solar": { "instant_power": -8.0, "energy_exported": 10_000.0 },
                "battery": { "instant_power": -1200.0, "energy_imported": 4_000.0, "energy_exported": 3_000.0 },
                "load": { "instant_power": 1800.0, "energy_imported": 7_000.0 }
            })),
            soe: Some(52.5),
            reserve: Some(24.0),
            full: Some(13_500.0),
            remaining: Some(6_750.0),
            ..Default::default()
        };
        assert_eq!(value(&r, "solar_power"), Some(0.0));
        assert_eq!(value(&r, "battery_power"), Some(-1200.0));
        assert_eq!(value(&r, "battery"), Some(50.0));
        assert_eq!(value(&r, "backup_reserve"), Some(20.0));
        assert_eq!(value(&r, "battery_stored"), Some(6.75));
        assert_eq!(value(&r, "home_energy"), Some(7.0));
        assert_eq!(value(&r, "battery_charged"), Some(4.0));
        assert_eq!(value(&r, "battery_discharged"), Some(3.0));
    }
}
