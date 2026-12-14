//! AdGuard Home, the network-wide ad and tracker blocker: queries and blocks over its stats
//! period, switches for protection, filtering, safe browsing, parental control and safe search,
//! and a pause for a few minutes.
//!
//! AdGuard Home's HTTP API sits under `/control` with basic auth (the web interface's user name
//! and password): `GET /control/status` (protection, its pause timer, version),
//! `GET /control/stats`, `GET /control/filtering/status` (filter lists and their rule counts),
//! `GET /control/{safebrowsing,parental,safesearch}/status`. Changes go to
//! `POST /control/protection`, `POST /control/filtering/config`,
//! `POST /control/{safebrowsing,parental}/{enable,disable}` and
//! `PUT /control/safesearch/settings`.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::util::base64_encode;
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(6);
/// Polls in a row AdGuard Home can miss before everything shows as unavailable.
const MISSES: u32 = 3;
/// How often to look for AdGuard Home updates.
const VERSION_EVERY: u32 = 120;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    30
}

/// `http://host[:port]` from what was typed: `192.168.1.2`, `adguard.lan:3000`, `https://dns.home/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let (scheme, rest) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            (s.to_ascii_lowercase(), r)
        }
        Some(_) => return None,
        None => ("http".to_string(), h),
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

/// The numbers one poll shows, by reading key.
pub fn readings(stats: &Value, filtering: &Value) -> Vec<(&'static str, f64)> {
    let mut out = vec![];
    let n = |k: &str| stats[k].as_f64();
    if let Some(q) = n("num_dns_queries") {
        out.push(("queries", q));
        if let Some(b) = n("num_blocked_filtering") {
            out.push(("blocked", b));
            out.push(("percent", if q > 0.0 { b / q * 100.0 } else { 0.0 }));
        }
    }
    for (key, field) in [
        ("safe_browsing", "num_replaced_safebrowsing"),
        ("parental", "num_replaced_parental"),
        ("safe_search", "num_replaced_safesearch"),
    ] {
        if let Some(v) = n(field) {
            out.push((key, v));
        }
    }
    if let Some(t) = n("avg_processing_time") {
        out.push(("speed", t * 1000.0));
    }
    if let Some(filters) = filtering["filters"].as_array() {
        let rules: f64 = filters
            .iter()
            .filter(|f| f["enabled"].as_bool() != Some(false))
            .filter_map(|f| f["rules_count"].as_f64())
            .sum();
        out.push(("rules", rules));
    }
    out
}

/// What a reading becomes: (key, name, unit, icon, decimals, state class).
const READINGS: &[(&str, &str, &str, &str, usize, &str)] = &[
    ("queries", "Queries", "queries", "mdi:dns", 0, "measurement"),
    ("blocked", "Blocked", "queries", "mdi:shield-off-outline", 0, "measurement"),
    ("percent", "Blocked share", "%", "mdi:percent", 1, "measurement"),
    ("safe_browsing", "Blocked by safe browsing", "queries", "mdi:shield-bug-outline", 0, "measurement"),
    ("parental", "Blocked by parental control", "queries", "mdi:human-male-girl", 0, "measurement"),
    ("safe_search", "Safe searches enforced", "queries", "mdi:shield-search", 0, "measurement"),
    ("speed", "Average answer time", "ms", "mdi:timer-outline", 1, "measurement"),
    ("rules", "Blocklist rules", "rules", "mdi:format-list-bulleted", 0, "measurement"),
];

/// A switch: (key, name, icon).
const SWITCHES: &[(&str, &str, &str)] = &[
    ("protection", "Protection", "mdi:shield-check"),
    ("filtering", "Filtering", "mdi:filter-outline"),
    ("safe_browsing", "Safe browsing", "mdi:shield-bug-outline"),
    ("parental", "Parental control", "mdi:human-male-girl"),
    ("safe_search", "Safe search", "mdi:shield-search"),
];

/// One poll's answers.
#[derive(Default)]
struct Snapshot {
    status: Value,
    stats: Value,
    filtering: Value,
    safe_browsing: Value,
    parental: Value,
    safe_search: Value,
}

impl Snapshot {
    fn switch(&self, key: &str) -> Option<bool> {
        match key {
            "protection" => self.status["protection_enabled"].as_bool(),
            "filtering" => self.filtering["enabled"].as_bool(),
            "safe_browsing" => self.safe_browsing["enabled"].as_bool(),
            "parental" => self.parental["enabled"].as_bool(),
            "safe_search" => self.safe_search["enabled"].as_bool(),
            _ => None,
        }
    }
}

struct AdGuard {
    cfg: Cfg,
    base: String,
    key: String,
    info: DeviceInfo,
    switches: Vec<(&'static str, Entity)>,
    sensors: Vec<(&'static str, Entity)>,
    update: Option<Entity>,
    misses: u32,
    polls: u32,
    /// The last poll's filtering status, kept to send its update interval back unchanged.
    filtering: Value,
    safe_search: Value,
}

impl AdGuard {
    fn request(&self, method: &str, path: &str) -> Request {
        let mut r = Request::new(method, format!("{}/control/{path}", self.base)).timeout(TIMEOUT);
        if !self.cfg.username.is_empty() || !self.cfg.password.is_empty() {
            let token = base64_encode(format!("{}:{}", self.cfg.username, self.cfg.password).as_bytes());
            r = r.header("Authorization", format!("Basic {token}"));
        }
        r
    }

    fn send(&self, r: Request) -> Result<Response> {
        // AdGuard Home's HTTPS often uses a certificate made for the home network.
        let resp = r.send_lan(Trust::TrustOnFirstUse)?;
        match resp.status {
            401 | 403 => Err(Error::needs_setup(
                "AdGuard Home turned the user name and password down: use the ones for its web interface",
            )),
            _ => resp.error_for_status(),
        }
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.send(self.request("GET", path))?.json()
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<()> {
        let mut r = self.request(method, path);
        if let Some(b) = body {
            r = r.json(b)?;
        }
        self.send(r)?;
        Ok(())
    }

    fn read(&mut self) -> Result<Snapshot> {
        let s = Snapshot {
            status: self.get("status")?,
            stats: self.get("stats")?,
            filtering: self.get("filtering/status")?,
            safe_browsing: self.get("safebrowsing/status").unwrap_or_default(),
            parental: self.get("parental/status").unwrap_or_default(),
            safe_search: self.get("safesearch/status").unwrap_or_default(),
        };
        self.filtering = s.filtering.clone();
        self.safe_search = s.safe_search.clone();
        Ok(s)
    }

    fn register(&mut self, s: &Snapshot, values: &[(&'static str, f64)]) -> Result<()> {
        for (key, name, icon) in SWITCHES {
            if s.switch(key).is_none() || self.switches.iter().any(|(k, _)| k == key) {
                continue;
            }
            let d = EntityDescription::new("switch", format!("{}_{key}", self.key))
                .name(*name)
                .device(&self.info)
                .icon(icon);
            self.switches.push((key, Entity::register(d, "unknown", json!({}))?));
        }
        for (key, name, unit, icon, _, class) in READINGS {
            if !values.iter().any(|(k, _)| k == key) || self.sensors.iter().any(|(k, _)| k == key) {
                continue;
            }
            let d = EntityDescription::new("sensor", format!("{}_{key}", self.key))
                .name(*name)
                .device(&self.info)
                .unit(unit)
                .icon(icon)
                .state_class(class);
            self.sensors.push((key, Entity::register(d, "unknown", json!({}))?));
        }
        Ok(())
    }

    fn show(&mut self, s: &Snapshot) -> Result<()> {
        let values = readings(&s.stats, &s.filtering);
        self.register(s, &values)?;
        let pause = s.status["protection_disabled_duration"].as_f64().filter(|ms| *ms > 0.0);
        for (key, e) in &mut self.switches {
            let mut a = json!({});
            if *key == "protection"
                && let Some(ms) = pause
            {
                a["resumes_in_seconds"] = json!((ms / 1000.0).round() as u64);
            }
            let state = match s.switch(key) {
                Some(true) => "on",
                Some(false) => "off",
                None => "unknown",
            };
            e.set(state, a)?;
        }
        let period = s.stats["time_units"].as_str().map(|u| if u == "days" { "days" } else { "24 hours" });
        for (key, e) in &mut self.sensors {
            let Some((_, _, unit, _, dp, class)) = READINGS.iter().find(|r| r.0 == *key) else { continue };
            match values.iter().find(|(k, _)| k == key) {
                Some((_, v)) => {
                    let mut a = json!({ "unit_of_measurement": unit, "state_class": class });
                    if let Some(p) = period
                        && !matches!(*key, "speed" | "rules")
                    {
                        a["period"] = json!(p);
                    }
                    e.set(&format!("{v:.dp$}"), a)?
                }
                None => e.set("unknown", json!({}))?,
            };
        }
        Ok(())
    }

    fn show_version(&mut self, installed: &str) -> Result<()> {
        // `POST /control/version.json` asks AdGuard Home's own update check; it's turned off
        // in some installs (Docker, packages), which answer `disabled`.
        let Ok(r) = self.send(self.request("POST", "version.json").json(&json!({ "recheck_now": false }))?) else {
            return Ok(());
        };
        let Ok(v) = r.json::<Value>() else { return Ok(()) };
        if v["disabled"].as_bool() == Some(true) {
            return Ok(());
        }
        let newer = v["new_version"].as_str().filter(|n| !n.is_empty() && *n != installed);
        if self.update.is_none() {
            let d = EntityDescription::new("binary_sensor", format!("{}_update", self.key))
                .name("Update available")
                .device(&self.info)
                .device_class("update")
                .diagnostic();
            self.update = Some(Entity::register(d, "unknown", json!({}))?);
        }
        let mut a = json!({ "installed": installed });
        if let Some(n) = newer {
            a["latest"] = json!(n);
        }
        self.update.as_mut().expect("registered").set(if newer.is_some() { "on" } else { "off" }, a)?;
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        self.polls = self.polls.wrapping_add(1);
        let s = match self.read() {
            Ok(s) => s,
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("AdGuard Home at {} isn't answering: {e}", self.base);
                    for (_, e) in self.switches.iter_mut().chain(self.sensors.iter_mut()) {
                        e.unavailable()?;
                    }
                    if let Some(u) = &mut self.update {
                        u.unavailable()?;
                    }
                }
                return Ok(());
            }
        };
        if self.misses >= MISSES {
            info!("AdGuard Home at {} answers again", self.base);
        }
        self.misses = 0;
        self.show(&s)?;
        if self.polls % VERSION_EVERY == 1 {
            let installed = s.status["version"].as_str().unwrap_or("").to_string();
            self.show_version(&installed)?;
        }
        Ok(())
    }

    /// Turns one switch on or off. `minutes` pauses protection for that long.
    fn set(&mut self, key: &str, on: bool, minutes: Option<f64>) -> Result<()> {
        match key {
            "protection" => {
                let mut body = json!({ "enabled": on });
                if let (false, Some(m)) = (on, minutes) {
                    body["duration"] = json!((m * 60_000.0).round() as u64);
                }
                self.call("POST", "protection", Some(&body))?;
            }
            "filtering" => {
                let interval = self.filtering["interval"].as_u64().unwrap_or(24);
                self.call("POST", "filtering/config", Some(&json!({ "enabled": on, "interval": interval })))?;
            }
            "safe_browsing" | "parental" => {
                let path = if key == "parental" { "parental" } else { "safebrowsing" };
                self.call("POST", &format!("{path}/{}", if on { "enable" } else { "disable" }), None)?;
            }
            "safe_search" => {
                // The settings keep a switch per search engine; only `enabled` changes.
                let mut settings = if self.safe_search.is_object() { self.safe_search.clone() } else { json!({}) };
                settings["enabled"] = json!(on);
                self.call("PUT", "safesearch/settings", Some(&settings))?;
            }
            _ => bail!("AdGuard Home has no {key} switch"),
        }
        let s = self.read()?;
        self.show(&s)
    }

    /// The switch an entity id belongs to.
    fn switch_key(&self, entity_id: &str) -> Option<&'static str> {
        self.switches.iter().find(|(_, e)| e.id == entity_id).map(|(k, _)| *k)
    }
}

impl Plugin for AdGuard {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let base = base_url(&cfg.host).ok_or_else(|| {
            Error::invalid(format!(
                "{:?} isn't an AdGuard Home address (like 192.168.1.2 or adguard.lan:3000)",
                cfg.host
            ))
        })?;
        let key = slug(base.split_once("://").map_or(base.as_str(), |(_, r)| r));
        let info =
            DeviceInfo::new(format!("adguard:{key}"), "AdGuard Home").manufacturer("AdGuard").model("AdGuard Home");
        let mut me = AdGuard {
            cfg,
            base,
            key,
            info,
            switches: vec![],
            sensors: vec![],
            update: None,
            misses: 0,
            polls: 1,
            filtering: Value::Null,
            safe_search: Value::Null,
        };
        let s = me.read()?;
        let installed = s.status["version"].as_str().unwrap_or("").to_string();
        if !installed.is_empty() {
            me.info = me.info.clone().sw_version(installed.clone());
        }
        me.show(&s)?;
        me.show_version(&installed)?;
        info!("AdGuard Home {installed} at {}", me.base);
        ServiceDef::new("adguard", "disable")
            .description("Pause protection, for `duration` minutes or until it's turned back on.")
            .schema(json!({ "type": "object", "properties": { "duration": { "type": "number", "minimum": 0, "description": "Minutes; leave out to pause until turned back on." } } }))
            .register()?;
        ServiceDef::new("adguard", "enable").description("Turn protection back on.").register()?;
        ServiceDef::new("adguard", "refresh_filters").description("Download the filter lists again now.").register()?;
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(10)))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("adguard", "disable") {
            let minutes = call.f64("duration").filter(|m| *m > 0.0);
            self.set("protection", false, minutes)?;
            return Ok(None);
        }
        if call.is("adguard", "enable") {
            self.set("protection", true, None)?;
            return Ok(None);
        }
        if call.is("adguard", "refresh_filters") {
            self.call("POST", "filtering/refresh", Some(&json!({ "whitelist": false })))?;
            let s = self.read()?;
            self.show(&s)?;
            return Ok(None);
        }
        if call.domain == "switch" {
            for id in call.entity_ids.clone() {
                let Some(key) = self.switch_key(&id) else { continue };
                let on = match call.service.as_str() {
                    "turn_on" => true,
                    "turn_off" => false,
                    "toggle" => {
                        self.switches.iter().find(|(k, _)| *k == key).and_then(|(_, e)| e.state()) != Some("on")
                    }
                    _ => return Err(call.unsupported()),
                };
                self.set(key, on, None)?;
            }
            return Ok(None);
        }
        Err(call.unsupported())
    }
}

export_plugin!(AdGuard);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.2").as_deref(), Some("http://192.168.1.2"));
        assert_eq!(base_url(" adguard.lan:3000/ ").as_deref(), Some("http://adguard.lan:3000"));
        assert_eq!(base_url("HTTPS://dns.home/login.html").as_deref(), Some("https://dns.home"));
        assert_eq!(base_url("dns://x"), None);
        assert_eq!(base_url(""), None);
        assert_eq!(slug("adguard.lan:3000"), "adguard_lan_3000");
    }

    #[test]
    fn reads_numbers() {
        let stats = json!({ "time_units": "hours", "num_dns_queries": 20000, "num_blocked_filtering": 2500,
            "num_replaced_safebrowsing": 3, "num_replaced_parental": 0, "num_replaced_safesearch": 12,
            "avg_processing_time": 0.01234 });
        let filtering = json!({ "enabled": true, "interval": 24, "filters": [
            { "enabled": true, "rules_count": 50000 }, { "enabled": false, "rules_count": 9999 }, { "enabled": true, "rules_count": 1200 } ] });
        let r = readings(&stats, &filtering);
        let get = |k: &str| r.iter().find(|(x, _)| *x == k).map(|(_, v)| *v);
        assert_eq!(get("queries"), Some(20000.0));
        assert_eq!(get("percent"), Some(12.5));
        assert_eq!(get("safe_search"), Some(12.0));
        assert!((get("speed").unwrap() - 12.34).abs() < 1e-9);
        assert_eq!(get("rules"), Some(51200.0));
        let r = readings(&json!({ "num_dns_queries": 0, "num_blocked_filtering": 0 }), &json!({}));
        assert_eq!(r, vec![("queries", 0.0), ("blocked", 0.0), ("percent", 0.0)]);
    }
}
