//! Enphase IQ Gateway (formerly Envoy) solar and battery systems, read on the local network:
//! what the panels make, what the home uses, what goes to and comes from the grid, each
//! microinverter, the IQ Batteries' charge and power, and running energy totals for the Energy
//! page.
//!
//! The gateway answers over HTTPS with a self-signed certificate, which is trusted the first time
//! and pinned after that. Firmware 7 and later want a token from the owner's Enlighten account
//! on every request ([`auth`]); older firmware answers without one. The readings come from
//! `/production.json?details=1` (every gateway), `/ivp/meters` and `/ivp/meters/readings` (the
//! current transformers' lifetime counters, on metered gateways), `/api/v1/production/inverters`
//! (each microinverter) and `/ivp/ensemble/*` (IQ Batteries).
//!
//! Signs: grid power is positive while the home draws from the grid and negative while it sends
//! power back; battery power is positive while the batteries discharge.

mod auth;
mod parse;

use auth::CloudFail;
use parse::{Battery, Cts, Info, Micro, Production};
use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MDNS: &str = "_enphase-envoy._tcp.local.";
const TIMEOUT: Duration = Duration::from_secs(15);
/// Polls in a row the gateway can miss before everything shows as unavailable.
const MISSES: u32 = 3;
/// How long to wait before trying again when something has to be set up first.
const SETUP_RETRY: Duration = Duration::from_secs(30 * 60);
/// A token from the account is renewed when it has less than this left (seconds).
const RENEW_BEFORE: u64 = 7 * 86_400;
/// After Enlighten fails to answer, how long until it is asked again (ms).
const CLOUD_RETRY_MS: u64 = 15 * 60 * 1000;
/// How long after renewing a token (or trying to) before trying again (ms), so a short-lived
/// token doesn't mean asking Enlighten at every poll.
const RENEW_RETRY_MS: u64 = 12 * 3600 * 1000;
/// How often (in polls) the battery inventory and day's production are read.
const SLOW_EVERY: u32 = 10;
/// Where the account's token for the gateway is kept.
const SAVED: &str = "token";
/// Where the batteries' charged and discharged totals are kept.
const FLOW: &str = "battery_flow";
const DEVICE: &str = "enphase:gateway";

#[derive(Deserialize)]
#[serde(default)]
struct Cfg {
    host: String,
    username: String,
    password: String,
    token: String,
    microinverters: bool,
    poll_seconds: u64,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            host: String::new(),
            username: String::new(),
            password: String::new(),
            token: String::new(),
            microinverters: true,
            poll_seconds: 30,
        }
    }
}

impl Cfg {
    fn has_account(&self) -> bool {
        !self.username.trim().is_empty() && !self.password.is_empty()
    }
}

/// The address typed in, without a scheme or path, and the scheme when one was given:
/// `192.168.1.50`, `https://envoy.local/`, `10.0.0.9:8443`.
pub fn address(host: &str) -> Option<(String, Option<&'static str>)> {
    let h = host.trim().trim_end_matches('/');
    let (scheme, rest) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("https") => (Some("https"), r),
        Some((s, r)) if s.eq_ignore_ascii_case("http") => (Some("http"), r),
        Some(_) => return None,
        None => (None, h),
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) || authority.contains('@') {
        return None;
    }
    Some((authority.to_string(), scheme))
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

fn now_s() -> u64 {
    timers::now_ms() / 1000
}

/// Why a poll didn't work.
#[derive(Debug, Clone, PartialEq)]
enum Fail {
    /// The gateway (or Enlighten) didn't answer; tried again at the next poll.
    Down(String),
    /// Something in the settings has to change first.
    Setup(String),
    /// The gateway refused the token.
    Auth,
}

/// A token the gateway takes.
#[derive(Debug, Clone)]
struct Token {
    jwt: String,
    exp: Option<u64>,
    pasted: bool,
}

/// A token from the account, kept for the gateway and account it was made for.
#[derive(Serialize, Deserialize)]
struct Saved {
    token: String,
    serial: String,
    username: String,
}

/// The gateway being read.
struct Gateway {
    base: String,
    address: String,
    info: Info,
    token: Option<Token>,
    cookie: Option<String>,
    meters: Vec<(u64, String)>,
    ensemble: bool,
}

/// Everything one poll knows, in W, Wh and %. `None` is "this system doesn't say".
#[derive(Debug, Default, PartialEq, Clone)]
pub struct Reading {
    pub solar: Option<f64>,
    pub grid: Option<f64>,
    pub home: Option<f64>,
    pub battery: Option<f64>,
    pub charge: Option<f64>,
    pub stored: Option<f64>,
    pub solar_today: Option<f64>,
    pub solar_total: Option<f64>,
    pub imported: Option<f64>,
    pub exported: Option<f64>,
    pub home_total: Option<f64>,
    pub charged: Option<f64>,
    pub discharged: Option<f64>,
}

/// One reading from what the gateway's endpoints said. Current transformers (CTs) win over the
/// microinverters' own reports, which lag by up to five minutes.
pub fn combine(
    p: &Production,
    cts: &Cts,
    today: Option<f64>,
    batteries: &[Battery],
    agg: (Option<f64>, Option<f64>),
) -> Reading {
    let solar = cts
        .production
        .as_ref()
        .map(|c| c.power)
        .or(p.metered.map(|m| m.0))
        .or(p.inverters.map(|i| i.0))
        .map(|w| w.max(0.0));
    let grid = cts.net.as_ref().map(|c| c.power).or(p.net);
    let powers: Vec<f64> = batteries.iter().filter_map(|b| b.power).collect();
    let battery = if powers.is_empty() {
        cts.storage.as_ref().map(|c| c.power).or(p.acb.map(|a| a.0))
    } else {
        Some(powers.iter().sum())
    };
    let home = p.home.map(|h| h.0).or(cts.total.as_ref().map(|c| c.power)).or_else(|| match (solar, grid) {
        (Some(s), Some(g)) => Some(s + g + battery.unwrap_or(0.0)),
        _ => None,
    });
    Reading {
        solar,
        grid,
        home: home.map(|w| w.max(0.0)),
        battery,
        charge: agg.0.or_else(|| parse::weighted_percent(batteries)).or(p.acb.and_then(|a| a.2)),
        stored: agg.1.or(p.acb.and_then(|a| a.1)),
        solar_today: p.metered.and_then(|m| m.1).or(today),
        solar_total: cts
            .production
            .as_ref()
            .and_then(|c| c.delivered)
            .or(p.metered.and_then(|m| m.2))
            .or(p.inverters.and_then(|i| i.1)),
        imported: cts.net.as_ref().and_then(|c| c.delivered),
        exported: cts.net.as_ref().and_then(|c| c.received),
        home_total: p.home.and_then(|h| h.1).or(cts.total.as_ref().and_then(|c| c.delivered)),
        // A storage CT counts what the batteries gave (delivered) and took (received).
        charged: cts.storage.as_ref().and_then(|c| c.received),
        discharged: cts.storage.as_ref().and_then(|c| c.delivered),
    }
}

/// The batteries' charged and discharged energy, added up from their power when no CT counts it.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub struct Flow {
    pub charged: f64,
    pub discharged: f64,
    #[serde(skip)]
    pub at: Option<u64>,
}

impl Flow {
    /// Add `watts` (positive while discharging) since the last call, `now` in ms. A gap longer than
    /// `cap` ms (a restart, the gateway away) counts as `cap`, not as the whole gap.
    pub fn add(&mut self, watts: f64, now: u64, cap: u64) {
        if let Some(at) = self.at {
            let hours = now.saturating_sub(at).min(cap) as f64 / 3_600_000.0;
            if watts > 0.0 {
                self.discharged += watts * hours;
            } else {
                self.charged += -watts * hours;
            }
        }
        self.at = Some(now);
    }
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
    ("solar_today", "kWh", "energy", "total_increasing", 2, "mdi:solar-power-variant"),
    ("solar_energy", "kWh", "energy", "total_increasing", 3, "mdi:solar-power-variant"),
    ("grid_import", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-import"),
    ("grid_export", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-export"),
    ("home_energy", "kWh", "energy", "total_increasing", 3, "mdi:home-lightning-bolt"),
    ("battery_charged", "kWh", "energy", "total_increasing", 3, "mdi:battery-arrow-up"),
    ("battery_discharged", "kWh", "energy", "total_increasing", 3, "mdi:battery-arrow-down"),
];

/// A row's value from a reading, in the row's unit.
fn value(r: &Reading, key: &str) -> Option<f64> {
    let kwh = |wh: Option<f64>| wh.map(|w| w / 1000.0);
    match key {
        "solar_power" => r.solar,
        "grid_power" => r.grid,
        "home_power" => r.home,
        "battery_power" => r.battery,
        "battery" => r.charge,
        "battery_stored" => kwh(r.stored),
        "solar_today" => kwh(r.solar_today),
        "solar_energy" => kwh(r.solar_total),
        "grid_import" => kwh(r.imported),
        "grid_export" => kwh(r.exported),
        "home_energy" => kwh(r.home_total),
        "battery_charged" => kwh(r.charged),
        "battery_discharged" => kwh(r.discharged),
        _ => None,
    }
}

fn attrs(unit: &str, class: &str, state_class: &str) -> Value {
    json!({ "unit_of_measurement": unit, "device_class": class, "state_class": state_class })
}

struct Enphase {
    cfg: Cfg,
    status: Entity,
    gw: Option<Gateway>,
    sensors: Vec<(&'static str, Entity)>,
    micros: BTreeMap<String, Entity>,
    batteries: BTreeMap<String, (Entity, Entity)>,
    /// The battery inventory from the last time it was read.
    inventory: Vec<Battery>,
    /// The day's production from `/api/v1/production`, for gateways without a production CT.
    today: Option<f64>,
    flow: Flow,
    misses: u32,
    polls: u32,
    /// Enlighten refused the account: not asked again until the settings change.
    refused: Option<String>,
    /// When Enlighten may be asked again after it didn't answer (ms).
    cloud_after: u64,
    /// When a token may next be renewed before it runs out (ms).
    renew_after: u64,
}

impl Enphase {
    fn device(&self) -> DeviceInfo {
        let d = DeviceInfo::new(DEVICE, "IQ Gateway").manufacturer("Enphase").model("IQ Gateway");
        match &self.gw {
            Some(gw) => d.serial_number(&gw.info.serial).sw_version(&gw.info.software).address(&gw.address),
            None => d,
        }
    }

    // ---- requests ----

    /// `GET` a path on the gateway with its token and session cookie. A refused token is
    /// [`Fail::Auth`]; any other answer is the caller's to read.
    fn get(gw: &Gateway, path: &str) -> Result<Response, Fail> {
        let mut req = Request::get(format!("{}{path}", gw.base)).timeout(TIMEOUT);
        if let Some(t) = &gw.token {
            req = req.bearer(&t.jwt);
        }
        if let Some(c) = &gw.cookie {
            req = req.header("Cookie", c.clone());
        }
        let r = req.send_lan(Trust::TrustOnFirstUse).map_err(|e| gone(&gw.address, &e))?;
        if r.status == 401 || (r.status == 403 && gw.token.is_some()) {
            return Err(Fail::Auth);
        }
        Ok(r)
    }

    /// A path every gateway has: anything but JSON is a failure.
    fn need(gw: &Gateway, path: &str) -> Result<Value, Fail> {
        let r = Self::get(gw, path)?;
        if !r.ok() {
            return Err(Fail::Down(format!("The gateway answered {path} with HTTP {}", r.status)));
        }
        r.json().map_err(|_| Fail::Down(format!("The gateway's answer to {path} isn't readable")))
    }

    /// A path only some gateways have, or only some firmware lets this token read: `None` when
    /// it isn't there or isn't allowed.
    fn want(gw: &Gateway, path: &str) -> Result<Option<Value>, Fail> {
        match Self::get(gw, path) {
            Ok(r) if r.ok() => Ok(r.json().ok()),
            Ok(_) | Err(Fail::Auth) => Ok(None),
            Err(e) => Err(e),
        }
    }

    // ---- finding the gateway ----

    /// The gateway's address: as typed in, or the first one found on the network.
    fn locate(&self) -> Result<(String, Option<&'static str>), Fail> {
        if !self.cfg.host.trim().is_empty() {
            return address(&self.cfg.host).ok_or_else(|| {
                Fail::Setup(format!("{:?} isn't a gateway address. Enter one like 192.168.1.50.", self.cfg.host.trim()))
            });
        }
        let found = browse_mdns(MDNS, Duration::from_secs(3)).map_err(|e| {
            if e.is_denied() {
                Fail::Setup("Enter the gateway's address, or allow Runewatt to look for it on the network.".into())
            } else {
                Fail::Down(format!("Looking for the gateway on the network failed: {e}"))
            }
        })?;
        let mut addresses: Vec<String> = found.iter().flat_map(|s| s.addresses.iter().cloned()).collect();
        // IPv4 first: it is what the gateway's certificate pin and most networks expect.
        addresses.sort_by_key(|a| a.contains(':'));
        match addresses.into_iter().next() {
            Some(a) if a.contains(':') => Ok((format!("[{a}]"), None)),
            Some(a) => Ok((a, None)),
            None => Err(Fail::Setup(
                "No IQ Gateway answered on the network. Enter its address: the Enphase app shows it under the gateway's network settings, and so does your router.".into(),
            )),
        }
    }

    /// Ask `/info` over HTTPS, then plain HTTP (firmware before 7 may only have that).
    fn probe(address: &str, scheme: Option<&'static str>) -> Result<(String, Info), Fail> {
        let schemes: &[&str] = match scheme {
            Some(s) => &[if s == "http" { "http" } else { "https" }],
            None => &["https", "http"],
        };
        let mut last = Fail::Down(format!("Nothing answered at {address}"));
        for scheme in schemes {
            let base = format!("{scheme}://{address}");
            match Request::get(format!("{base}/info")).timeout(TIMEOUT).send_lan(Trust::TrustOnFirstUse) {
                Ok(r) if r.ok() => match parse::info(&String::from_utf8_lossy(&r.body)) {
                    Some(info) => return Ok((base, info)),
                    None => last = Fail::Setup(format!("{address} answered, but not like an Enphase IQ Gateway.")),
                },
                Ok(r) => last = Fail::Down(format!("{address} answered /info with HTTP {}", r.status)),
                Err(e) => last = gone(address, &e),
            }
        }
        Err(last)
    }

    fn connect(&mut self) -> Result<(), Fail> {
        let (address, scheme) = self.locate()?;
        let (base, info) = Self::probe(&address, scheme)?;
        let mut gw = Gateway { base, address, info, token: None, cookie: None, meters: vec![], ensemble: false };
        if gw.info.major >= 7 || (gw.info.major == 0 && self.has_token_source()) {
            self.authorize(&mut gw, false)?;
        }
        gw.meters = Self::want(&gw, "/ivp/meters")?.map(|v| parse::meters(&v)).unwrap_or_default();
        self.inventory = Self::want(&gw, "/ivp/ensemble/inventory")?.map(|v| parse::batteries(&v)).unwrap_or_default();
        gw.ensemble = !self.inventory.is_empty();
        info!(
            "Enphase IQ Gateway {} (firmware {}) at {}: {} CTs, {} IQ Batteries",
            gw.info.serial,
            gw.info.software,
            gw.base,
            gw.meters.len(),
            self.inventory.len()
        );
        self.gw = Some(gw);
        self.polls = 0;
        Ok(())
    }

    fn has_token_source(&self) -> bool {
        !self.cfg.token.trim().is_empty() || self.cfg.has_account()
    }

    // ---- tokens ----

    /// Give the gateway a token it takes, and keep the session cookie it sets. `renew` skips the
    /// pasted and kept tokens and asks the account for a new one.
    fn authorize(&mut self, gw: &mut Gateway, mut renew: bool) -> Result<(), Fail> {
        loop {
            gw.cookie = None;
            let token = self.token_for(&gw.info.serial, renew)?;
            gw.token = Some(token.clone());
            match Self::get(gw, "/auth/check_jwt") {
                Ok(r) => {
                    // Some firmware has no check_jwt (404) and takes the token on each request.
                    if r.ok() {
                        gw.cookie = auth::cookies(&r);
                    }
                    return Ok(());
                }
                Err(Fail::Auth) if !renew && self.cfg.has_account() => {
                    if !token.pasted {
                        let _ = storage::delete(SAVED);
                    }
                    renew = true;
                }
                Err(Fail::Auth) => return Err(Fail::Setup(rejected(&token))),
                Err(e) => return Err(e),
            }
        }
    }

    /// The token to use for gateway `serial`: the pasted one while it lasts, then the one kept
    /// from the account, then a new one from the account.
    fn token_for(&mut self, serial: &str, renew: bool) -> Result<Token, Fail> {
        let now = now_s();
        let mut why = None;
        let pasted = self.cfg.token.trim();
        if !pasted.is_empty() && !renew {
            match check(pasted, serial, now) {
                Ok(t) => return Ok(Token { pasted: true, ..t }),
                Err(w) => why = Some(w),
            }
        }
        if !renew
            && let Ok(Some(saved)) = storage::get_json::<Saved>(SAVED)
            && saved.serial == serial
            && saved.username.eq_ignore_ascii_case(self.cfg.username.trim())
            && let Ok(t) = check(&saved.token, serial, now)
        {
            return Ok(t);
        }
        if !self.cfg.has_account() {
            return Err(Fail::Setup(why.unwrap_or_else(|| {
                "This gateway runs firmware 7 or later, which needs a token: enter your Enlighten account's email and password, or paste a token.".into()
            })));
        }
        self.account_token(serial).map_err(|f| match (f, why) {
            (Fail::Setup(m), Some(w)) => Fail::Setup(format!("{w} {m}.")),
            (Fail::Setup(m), None) => Fail::Setup(format!("{m}.")),
            (f, _) => f,
        })
    }

    /// A new token from the Enlighten account, kept for next time.
    fn account_token(&mut self, serial: &str) -> Result<Token, Fail> {
        if let Some(why) = &self.refused {
            return Err(Fail::Setup(why.clone()));
        }
        if timers::now_ms() < self.cloud_after {
            return Err(Fail::Down("Enlighten didn't answer a moment ago; asking again shortly".into()));
        }
        let email = self.cfg.username.trim().to_string();
        match auth::fetch(&email, &self.cfg.password, serial) {
            Ok(jwt) => {
                info!("Got a new token for gateway {serial} from Enlighten");
                self.renew_after = timers::now_ms() + RENEW_RETRY_MS;
                storage::set_json(SAVED, &Saved { token: jwt.clone(), serial: serial.into(), username: email })
                    .map_err(|e| Fail::Down(e.to_string()))?;
                let exp = auth::claims(&jwt).as_ref().and_then(auth::expiry);
                Ok(Token { jwt, exp, pasted: false })
            }
            Err(CloudFail::Refused(why)) => {
                warn!("Enlighten: {why}");
                self.refused = Some(why.clone());
                Err(Fail::Setup(why))
            }
            Err(CloudFail::Down(why)) => {
                self.cloud_after = timers::now_ms() + CLOUD_RETRY_MS;
                Err(Fail::Down(why))
            }
        }
    }

    /// Renew a token from the account before it runs out, keeping the old one if that fails.
    fn renew_if_due(&mut self) {
        let Some(gw) = self.gw.as_ref() else { return };
        let Some(exp) = gw.token.as_ref().and_then(|t| t.exp) else { return };
        if !self.cfg.has_account() || self.refused.is_some() || exp.saturating_sub(now_s()) > RENEW_BEFORE {
            return;
        }
        if timers::now_ms() < self.cloud_after.max(self.renew_after) {
            return;
        }
        self.renew_after = timers::now_ms() + RENEW_RETRY_MS;
        let serial = gw.info.serial.clone();
        match self.account_token(&serial) {
            Ok(token) => {
                let Some(mut gw) = self.gw.take() else { return };
                gw.token = Some(token);
                gw.cookie = None;
                if let Ok(r) = Self::get(&gw, "/auth/check_jwt")
                    && r.ok()
                {
                    gw.cookie = auth::cookies(&r);
                }
                self.gw = Some(gw);
            }
            Err(f) => warn!("Couldn't renew the gateway's token yet: {}", text(&f)),
        }
    }

    // ---- reading ----

    fn read(&mut self) -> Result<Reading, Fail> {
        let Some(gw) = self.gw.as_ref() else { return Err(Fail::Down("not connected".into())) };
        let slow = self.polls.is_multiple_of(SLOW_EVERY);
        let p = parse::production(&Self::need(gw, "/production.json?details=1")?);
        let cts = if gw.meters.is_empty() {
            Cts::default()
        } else {
            Self::want(gw, "/ivp/meters/readings")?.map(|v| parse::cts(&gw.meters, &v)).unwrap_or_default()
        };
        if p.metered.is_none() && slow {
            self.today = Self::want(gw, "/api/v1/production")?.and_then(|v| parse::today(&v));
        }
        let micros = if self.cfg.microinverters {
            Self::want(gw, "/api/v1/production/inverters")?.map(|v| parse::micros(&v))
        } else {
            None
        };
        let mut agg = (None, None);
        if gw.ensemble {
            if slow && let Some(v) = Self::want(gw, "/ivp/ensemble/inventory")? {
                let fresh = parse::batteries(&v);
                if !fresh.is_empty() {
                    self.inventory = fresh;
                }
            }
            for b in &mut self.inventory {
                b.power = None;
            }
            if let Some(v) = Self::want(gw, "/ivp/ensemble/power")? {
                parse::battery_power(&v, &mut self.inventory);
            }
            if let Some(v) = Self::want(gw, "/ivp/ensemble/secctrl")? {
                agg = parse::aggregate(&v);
            }
        }
        let mut r = combine(&p, &cts, self.today, &self.inventory, agg);
        if let Some(w) = r.battery
            && r.charged.is_none()
        {
            let cap = self.cfg.poll_seconds.max(10) * 3 * 1000;
            self.flow.add(w, timers::now_ms(), cap);
            let _ = storage::set_json(FLOW, &self.flow);
            r.charged = Some(self.flow.charged);
            r.discharged = Some(self.flow.discharged);
        }
        if let Some(m) = micros {
            self.show_micros(&m).map_err(|e| Fail::Down(e.to_string()))?;
        }
        Ok(r)
    }

    // ---- entities ----

    fn show(&mut self, r: &Reading) -> Result<()> {
        let Some(serial) = self.gw.as_ref().map(|g| slug(&g.info.serial)) else { return Ok(()) };
        let device = self.device();
        for (key, unit, class, state_class, _, icon) in ROWS {
            if value(r, key).is_none() || self.sensors.iter().any(|(k, _)| k == key) {
                continue;
            }
            let d = EntityDescription::new("sensor", format!("{serial}_{key}"))
                .translation_key(key)
                .device(&device)
                .unit(unit)
                .icon(icon)
                .device_class(class)
                .state_class(state_class);
            self.sensors.push((key, Entity::register(d, "unknown", json!({}))?));
        }
        for (key, e) in &mut self.sensors {
            let Some((_, unit, class, state_class, dp, _)) = ROWS.iter().find(|row| row.0 == *key) else { continue };
            match value(r, key) {
                Some(v) => e.set(&format!("{v:.dp$}"), attrs(unit, class, state_class))?,
                None => e.set("unknown", json!({}))?,
            };
        }
        self.show_batteries()
    }

    fn show_micros(&mut self, list: &[Micro]) -> Result<()> {
        let Some(gw) = self.gw.as_ref().map(|g| slug(&g.info.serial)) else { return Ok(()) };
        let device = self.device();
        for m in list {
            let key = slug(&m.serial);
            if key.is_empty() {
                continue;
            }
            if !self.micros.contains_key(&key) {
                let d = EntityDescription::new("sensor", format!("{gw}_inverter_{key}"))
                    .name(format!("Microinverter {}", m.serial))
                    .device(&device)
                    .unit("W")
                    .icon("mdi:solar-panel")
                    .device_class("power")
                    .state_class("measurement");
                self.micros.insert(key.clone(), Entity::register(d, "unknown", json!({}))?);
            }
            let mut a = attrs("W", "power", "measurement");
            a["serial_number"] = json!(m.serial);
            if let Some(max) = m.max_watts {
                a["max_watts"] = json!(max);
            }
            if let Some(at) = m.last_report {
                a["last_report"] = json!(at);
            }
            if let Some(e) = self.micros.get_mut(&key) {
                e.set(&format!("{:.0}", m.watts), a)?;
            }
        }
        Ok(())
    }

    fn show_batteries(&mut self) -> Result<()> {
        let Some(gw) = self.gw.as_ref().map(|g| slug(&g.info.serial)) else { return Ok(()) };
        let device = self.device();
        for b in self.inventory.clone() {
            let key = slug(&b.serial);
            if key.is_empty() {
                continue;
            }
            if !self.batteries.contains_key(&key) {
                let charge = EntityDescription::new("sensor", format!("{gw}_battery_{key}"))
                    .name(format!("IQ Battery {}", b.serial))
                    .device(&device)
                    .unit("%")
                    .device_class("battery")
                    .state_class("measurement");
                let power = EntityDescription::new("sensor", format!("{gw}_battery_{key}_power"))
                    .name(format!("IQ Battery {} power", b.serial))
                    .device(&device)
                    .unit("W")
                    .icon("mdi:home-battery")
                    .device_class("power")
                    .state_class("measurement");
                let pair =
                    (Entity::register(charge, "unknown", json!({}))?, Entity::register(power, "unknown", json!({}))?);
                self.batteries.insert(key.clone(), pair);
            }
            let Some((charge, power)) = self.batteries.get_mut(&key) else { continue };
            let mut a = attrs("%", "battery", "measurement");
            a["serial_number"] = json!(b.serial);
            if let Some(c) = b.capacity {
                a["capacity_wh"] = json!(c);
            }
            if let Some(t) = b.temperature {
                a["temperature"] = json!(t);
            }
            match b.percent {
                Some(p) => charge.set(&format!("{p:.0}"), a)?,
                None => charge.set("unknown", json!({}))?,
            };
            match b.power {
                Some(w) => power.set(&format!("{w:.0}"), attrs("W", "power", "measurement"))?,
                None => power.set("unknown", json!({}))?,
            };
        }
        Ok(())
    }

    fn all_unavailable(&mut self) -> Result<()> {
        for (_, e) in &mut self.sensors {
            e.unavailable()?;
        }
        for e in self.micros.values_mut() {
            e.unavailable()?;
        }
        for (a, b) in self.batteries.values_mut() {
            a.unavailable()?;
            b.unavailable()?;
        }
        Ok(())
    }

    fn connected(&mut self) -> Result<()> {
        let Some(gw) = &self.gw else { return Ok(()) };
        let token = match &gw.token {
            None => "none",
            Some(t) if t.pasted => "pasted",
            Some(_) => "enlighten",
        };
        let mut a = json!({
            "serial_number": gw.info.serial,
            "firmware": gw.info.software,
            "address": gw.address,
            "current_transformers": gw.meters.iter().map(|(_, k)| k.clone()).collect::<Vec<_>>(),
            "batteries": self.inventory.len(),
            "token": token,
        });
        if let Some(exp) = gw.token.as_ref().and_then(|t| t.exp) {
            a["token_expires"] = json!(parse::date(exp));
        }
        self.status.set("connected", a)?;
        Ok(())
    }

    // ---- polling ----

    /// Connect when needed and read; a refused token is renewed once.
    fn cycle(&mut self) -> Result<Reading, Fail> {
        if self.gw.is_none() {
            self.connect()?;
        }
        match self.read() {
            Err(Fail::Auth) => {
                let Some(mut gw) = self.gw.take() else { return Err(Fail::Auth) };
                if gw.token.is_none() {
                    // Firmware that didn't ask for a token now does (an update to 7).
                    self.authorize(&mut gw, false)?;
                } else {
                    let renew = gw.token.as_ref().is_some_and(|t| !t.pasted) || self.cfg.has_account();
                    if !renew {
                        let t = gw.token.clone().expect("checked");
                        return Err(Fail::Setup(rejected(&t)));
                    }
                    self.authorize(&mut gw, true)?;
                }
                self.gw = Some(gw);
                match self.read() {
                    Err(Fail::Auth) => Err(Fail::Setup(
                        "The gateway refuses the token Enlighten made for it: check that the gateway is on this Enlighten account.".into(),
                    )),
                    r => r,
                }
            }
            r => r,
        }
    }

    fn poll(&mut self) -> Result<()> {
        let next = match self.cycle() {
            Ok(r) => {
                if self.misses >= MISSES {
                    info!("The IQ Gateway answers again");
                }
                self.misses = 0;
                self.polls = self.polls.wrapping_add(1);
                self.show(&r)?;
                self.renew_if_due();
                self.connected()?;
                Duration::from_secs(self.cfg.poll_seconds.max(10))
            }
            Err(Fail::Setup(why)) => {
                self.gw = None;
                self.all_unavailable()?;
                self.status.set("needs_setup", json!({ "error": why }))?;
                SETUP_RETRY
            }
            Err(f) => {
                self.misses += 1;
                let why = text(&f);
                if self.misses >= MISSES || self.gw.is_none() {
                    if self.misses == MISSES {
                        warn!("The IQ Gateway isn't answering: {why}");
                    }
                    // Look for it again next time: a gateway found on the network may have moved.
                    self.gw = None;
                    self.all_unavailable()?;
                    self.status.set("unavailable", json!({ "error": why }))?;
                }
                Duration::from_secs(self.cfg.poll_seconds.max(10))
            }
        };
        timers::schedule("poll", next, Some(SETUP_RETRY))
    }

    fn apply(&mut self, cfg: Cfg) {
        self.cfg = cfg;
        self.gw = None;
        self.refused = None;
        self.cloud_after = 0;
        self.renew_after = 0;
        self.misses = 0;
    }
}

/// Whether a token can be used for gateway `serial` at `now`, or why not.
fn check(jwt: &str, serial: &str, now: u64) -> Result<Token, String> {
    let Some(claims) = auth::claims(jwt) else {
        return Err("The token entered isn't a gateway token: copy the whole text Enphase gives.".into());
    };
    if let Some(aud) = auth::audience(&claims)
        && aud != serial
    {
        return Err(format!("The token entered is for gateway {aud}, not this one ({serial})."));
    }
    let exp = auth::expiry(&claims);
    if let Some(e) = exp
        && e <= now + 60
    {
        return Err(format!("The token entered expired on {}.", parse::date(e)));
    }
    Ok(Token { jwt: jwt.trim().to_string(), exp, pasted: false })
}

/// What to say when the gateway refuses a token.
fn rejected(t: &Token) -> String {
    if t.pasted {
        "The gateway doesn't accept the token entered: it may have expired, be for another gateway, or have been revoked. Paste a new one, or enter your Enlighten account so Runewatt gets one itself.".into()
    } else {
        "The gateway doesn't accept the token Enlighten made for it: check that the gateway is on this Enlighten account.".into()
    }
}

/// The gateway didn't answer: say so, and say what to do when its certificate changed.
fn gone(address: &str, e: &Error) -> Fail {
    let s = e.to_string();
    if s.contains("certificate changed") {
        Fail::Setup(format!(
            "The gateway at {address} shows a different certificate than the first time. A replaced gateway (or a firmware update) can do that, and so can another device taking its address. If you replaced the gateway, remove the Enphase plugin and add it again to trust the new one."
        ))
    } else {
        Fail::Down(format!("The gateway at {address} didn't answer: {s}"))
    }
}

fn text(f: &Fail) -> String {
    match f {
        Fail::Down(s) | Fail::Setup(s) => s.clone(),
        Fail::Auth => "The gateway refused the token".into(),
    }
}

impl Plugin for Enphase {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("enphase", "test_connection")
            .description("Find the gateway, check its token and read it.")
            .response(ResponseSupport::Optional)
            .register()?;
        let device = DeviceInfo::new(DEVICE, "IQ Gateway").manufacturer("Enphase").model("IQ Gateway");
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic().device(&device),
            "unavailable",
            json!({ "error": "Looking for the gateway." }),
        )?;
        let flow = storage::get_json::<Flow>(FLOW)?.unwrap_or_default();
        let mut me = Enphase {
            cfg: Cfg::default(),
            status,
            gw: None,
            sensors: vec![],
            micros: BTreeMap::new(),
            batteries: BTreeMap::new(),
            inventory: vec![],
            today: None,
            flow,
            misses: 0,
            polls: 0,
            refused: None,
            cloud_after: 0,
            renew_after: 0,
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
            ("enphase", "test_connection") => {
                self.gw = None;
                self.refused = None;
                self.cloud_after = 0;
                self.misses = MISSES.saturating_sub(1);
                self.poll()?;
                let Some(gw) = self.gw.as_ref().filter(|_| self.status.state() == Some("connected")) else {
                    bail!("The gateway can't be read yet. The connection status says why.");
                };
                Ok(Some(json!({
                    "result": format!("Connected to IQ Gateway {} (firmware {})", gw.info.serial, gw.info.software)
                })))
            }
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(Enphase);

#[cfg(test)]
mod tests {
    use super::*;
    use parse::Ct;
    use runewatt_plugin_sdk::util::base64url_encode;

    fn jwt(claims: &Value) -> String {
        format!("{}.{}.sig", base64url_encode(br#"{"alg":"ES256"}"#), base64url_encode(claims.to_string().as_bytes()))
    }

    #[test]
    fn addresses() {
        assert_eq!(address("192.168.1.50"), Some(("192.168.1.50".into(), None)));
        assert_eq!(address("https://envoy.local/home"), Some(("envoy.local".into(), Some("https"))));
        assert_eq!(address("HTTP://10.0.0.9:8080"), Some(("10.0.0.9:8080".into(), Some("http"))));
        assert_eq!(address("ftp://x"), None);
        assert_eq!(address("user@host"), None);
        assert_eq!(address(""), None);
    }

    #[test]
    fn checks_tokens() {
        let now = 1_767_225_600;
        let good = jwt(&json!({ "aud": "122302045678", "exp": now + 365 * 86_400 }));
        let t = check(&good, "122302045678", now).unwrap();
        assert_eq!(t.exp, Some(now + 365 * 86_400));
        let other = jwt(&json!({ "aud": "999", "exp": now + 10_000 }));
        assert!(check(&other, "122302045678", now).unwrap_err().contains("gateway 999"));
        let old = jwt(&json!({ "exp": now - 1 }));
        assert!(check(&old, "122302045678", now).unwrap_err().contains("expired on 2025-12-31"));
        assert!(check("hello", "1", now).is_err());
    }

    #[test]
    fn combines_a_metered_gateway() {
        let p = Production {
            inverters: Some((2250.0, Some(4_000_000.0))),
            metered: Some((2310.0, Some(10_240.0), Some(4_552_817.0))),
            home: Some((812.0, Some(9_000_000.0))),
            net: Some(-1498.0),
            acb: None,
        };
        let cts = Cts {
            production: Some(Ct { power: 2311.0, delivered: Some(4_552_900.0), received: None }),
            net: Some(Ct { power: -1499.0, delivered: Some(3_200_000.0), received: Some(5_100_000.0) }),
            ..Cts::default()
        };
        let r = combine(&p, &cts, None, &[], (None, None));
        assert_eq!(r.solar, Some(2311.0), "the CT wins");
        assert_eq!(r.grid, Some(-1499.0));
        assert_eq!(r.home, Some(812.0));
        assert_eq!(r.imported, Some(3_200_000.0));
        assert_eq!(r.exported, Some(5_100_000.0));
        assert_eq!(r.solar_total, Some(4_552_900.0));
        assert_eq!(r.solar_today, Some(10_240.0));
        assert_eq!(r.battery, None);
        assert_eq!(value(&r, "grid_export"), Some(5_100.0));
    }

    #[test]
    fn combines_an_unmetered_gateway_with_batteries() {
        let p = Production { inverters: Some((900.0, Some(10_000.0))), ..Production::default() };
        let batteries = vec![
            Battery {
                serial: "a".into(),
                percent: Some(40.0),
                capacity: Some(3360.0),
                temperature: None,
                power: Some(-600.0),
            },
            Battery {
                serial: "b".into(),
                percent: Some(60.0),
                capacity: Some(3360.0),
                temperature: None,
                power: Some(-400.0),
            },
        ];
        let r = combine(&p, &Cts::default(), Some(4200.0), &batteries, (None, None));
        assert_eq!(r.solar, Some(900.0));
        assert_eq!(r.grid, None, "no consumption CTs, no grid");
        assert_eq!(r.home, None);
        assert_eq!(r.battery, Some(-1000.0));
        assert_eq!(r.charge, Some(50.0));
        assert_eq!(r.solar_today, Some(4200.0));
        assert_eq!(r.solar_total, Some(10_000.0));
        let r = combine(&p, &Cts::default(), None, &batteries, (Some(52.0), Some(3494.0)));
        assert_eq!(r.charge, Some(52.0), "the gateway's own total wins");
        assert_eq!(value(&r, "battery_stored"), Some(3.494));
    }

    #[test]
    fn adds_up_battery_energy() {
        let mut f = Flow::default();
        f.add(-2000.0, 0, 90_000);
        assert_eq!(f, Flow { charged: 0.0, discharged: 0.0, at: Some(0) });
        f.add(-2000.0, 30_000, 90_000);
        assert!((f.charged - 2000.0 * 30.0 / 3600.0).abs() < 1e-9);
        f.add(1000.0, 60_000, 90_000);
        assert!((f.discharged - 1000.0 * 30.0 / 3600.0).abs() < 1e-9);
        // A long gap counts only up to the cap.
        f.add(1000.0, 3_660_000, 90_000);
        assert!((f.discharged - 1000.0 * 120.0 / 3600.0).abs() < 1e-9);
    }
}
