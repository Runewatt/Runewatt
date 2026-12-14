//! Pi-hole, the network-wide ad blocker: today's queries and how many were blocked, the size of
//! the blocklists, and a switch that pauses blocking (for a while, or until turned back on).
//!
//! Pi-hole 6 has a REST API under `/api`: `POST /api/auth` with the web password (or an app
//! password) gives a session id sent back as `X-FTL-SID`; `GET /api/stats/summary`,
//! `GET`/`POST /api/dns/blocking` and `GET /api/info/version` do the rest. Sessions are few
//! (16 by default), so one is kept for as long as it's valid and given back on shutdown.
//! Pi-hole 5 answers only `/admin/api.php` with an API token, which works too.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(6);
/// Polls in a row Pi-hole can miss before everything shows as unavailable.
const MISSES: u32 = 3;
/// How often to look for Pi-hole updates.
const VERSION_EVERY: u32 = 120;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default)]
    password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    30
}

/// `http://host` from what was typed: `pi.hole`, `192.168.1.3:8080`, `https://pi.hole/admin/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let h = h.strip_suffix("/admin").unwrap_or(h);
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

/// One poll's numbers, from either API.
#[derive(Debug, Default, PartialEq)]
pub struct Stats {
    pub queries: Option<f64>,
    pub blocked: Option<f64>,
    pub percent: Option<f64>,
    pub blocklist: Option<f64>,
    pub clients: Option<f64>,
    pub blocking: Option<bool>,
    /// Seconds until blocking turns itself back on.
    pub timer: Option<f64>,
}

/// From Pi-hole 6's `/api/stats/summary` and `/api/dns/blocking`.
pub fn stats_v6(summary: &Value, blocking: &Value) -> Stats {
    Stats {
        queries: summary["queries"]["total"].as_f64(),
        blocked: summary["queries"]["blocked"].as_f64(),
        percent: summary["queries"]["percent_blocked"].as_f64(),
        blocklist: summary["gravity"]["domains_being_blocked"].as_f64(),
        clients: summary["clients"]["active"].as_f64(),
        blocking: match blocking["blocking"].as_str() {
            Some("enabled") => Some(true),
            Some("disabled") => Some(false),
            _ => None,
        },
        timer: blocking["timer"].as_f64().filter(|t| *t > 0.0),
    }
}

/// A number Pi-hole 5 may send as a string, with thousands separators.
fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.replace(',', "").trim().parse().ok()))
}

/// From Pi-hole 5's `api.php?summaryRaw`.
pub fn stats_v5(s: &Value) -> Stats {
    Stats {
        queries: num(&s["dns_queries_today"]),
        blocked: num(&s["ads_blocked_today"]),
        percent: num(&s["ads_percentage_today"]),
        blocklist: num(&s["domains_being_blocked"]),
        clients: num(&s["unique_clients"]),
        blocking: match s["status"].as_str() {
            Some("enabled") => Some(true),
            Some("disabled") => Some(false),
            _ => None,
        },
        timer: None,
    }
}

/// Is a newer Pi-hole out? From 6's `/api/info/version` (local and remote per component).
pub fn update_v6(v: &Value) -> Option<bool> {
    let parts = ["core", "web", "ftl"];
    let mut any = false;
    for p in parts {
        let local = v["version"][p]["local"]["version"].as_str()?;
        let remote = v["version"][p]["remote"]["version"].as_str().unwrap_or(local);
        any |= !remote.is_empty() && remote != local;
    }
    Some(any)
}

/// What a reading becomes: (key, name, unit, icon, decimals, state class).
const READINGS: &[(&str, &str, &str, &str, usize, &str)] = &[
    ("queries", "Queries today", "queries", "mdi:dns", 0, "total_increasing"),
    ("blocked", "Blocked today", "queries", "mdi:shield-off-outline", 0, "total_increasing"),
    ("percent", "Blocked share", "%", "mdi:percent", 1, "measurement"),
    ("blocklist", "Domains on blocklists", "domains", "mdi:format-list-bulleted", 0, "measurement"),
    ("clients", "Clients", "clients", "mdi:devices", 0, "measurement"),
];

fn reading(s: &Stats, key: &str) -> Option<f64> {
    match key {
        "queries" => s.queries,
        "blocked" => s.blocked,
        "percent" => s.percent,
        "blocklist" => s.blocklist,
        "clients" => s.clients,
        _ => None,
    }
}

enum Api {
    /// Pi-hole 6, with its session id once signed in (none when there's no password).
    V6 {
        sid: Option<String>,
    },
    V5,
}

struct PiHole {
    cfg: Cfg,
    base: String,
    api: Api,
    key: String,
    info: DeviceInfo,
    switch: Option<Entity>,
    sensors: Vec<(&'static str, Entity)>,
    update: Option<Entity>,
    misses: u32,
    polls: u32,
}

fn trust() -> Trust {
    // Pi-hole's HTTPS uses a certificate it made itself.
    Trust::TrustOnFirstUse
}

impl PiHole {
    fn send(&self, r: Request) -> Result<Response> {
        r.timeout(TIMEOUT).send_lan(trust())
    }

    /// Signs in to Pi-hole 6, or finds it's Pi-hole 5.
    fn sign_in(&mut self) -> Result<()> {
        let r = self
            .send(Request::post(format!("{}/api/auth", self.base)).json(&json!({ "password": self.cfg.password }))?)?;
        match r.status {
            404 => {
                self.api = Api::V5;
                return Ok(());
            }
            401 => {
                return Err(Error::needs_setup(
                    "Pi-hole turned the password down: use its web password or an app password (Settings › Web interface / API)",
                ));
            }
            429 => bail!("Pi-hole has no free API sessions: sign out of a few, or raise webserver.api.max_sessions"),
            _ => {}
        }
        let v: Value = r.error_for_status()?.json()?;
        let s = &v["session"];
        if s["valid"].as_bool() != Some(true) {
            bail!("Pi-hole didn't sign in: {}", s["message"].as_str().unwrap_or("no reason given"));
        }
        if s["totp"].as_bool() == Some(true) && s["sid"].is_null() {
            return Err(Error::needs_setup(
                "Pi-hole wants a two-factor code: make an app password for Runewatt instead",
            ));
        }
        self.api = Api::V6 { sid: s["sid"].as_str().map(str::to_string) };
        Ok(())
    }

    /// A Pi-hole 6 call, signing in again once if the session ran out.
    fn v6(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        for attempt in 0..2 {
            let mut r = Request::new(method, format!("{}/api/{path}", self.base));
            if let Api::V6 { sid: Some(sid) } = &self.api {
                r = r.header("X-FTL-SID", sid.as_str());
            }
            if let Some(b) = body {
                r = r.json(b)?;
            }
            let resp = self.send(r)?;
            if resp.status == 401 && attempt == 0 {
                self.sign_in()?;
                continue;
            }
            return resp.error_for_status()?.json();
        }
        unreachable!("the loop returns")
    }

    fn v5(&self, query: &[(&str, &str)]) -> Result<Value> {
        let mut r = Request::get(format!("{}/admin/api.php", self.base));
        for (k, v) in query {
            r = r.query(k, v);
        }
        if !self.cfg.password.is_empty() {
            r = r.query("auth", &self.cfg.password);
        }
        let v: Value = self.send(r)?.error_for_status()?.json()?;
        // Pi-hole 5 answers an empty list when the token is wrong.
        if v.as_array().is_some_and(|a| a.is_empty()) {
            return Err(Error::needs_setup(
                "Pi-hole turned the API token down: copy it from Settings › API / Web interface › Show API token",
            ));
        }
        Ok(v)
    }

    fn read(&mut self) -> Result<Stats> {
        match self.api {
            Api::V6 { .. } => {
                let summary = self.v6("GET", "stats/summary", None)?;
                let blocking = self.v6("GET", "dns/blocking", None)?;
                Ok(stats_v6(&summary, &blocking))
            }
            Api::V5 => Ok(stats_v5(&self.v5(&[("summaryRaw", "")])?)),
        }
    }

    fn version(&mut self) -> Option<(String, bool)> {
        match self.api {
            Api::V6 { .. } => {
                let v = self.v6("GET", "info/version", None).ok()?;
                let core = v["version"]["core"]["local"]["version"].as_str().unwrap_or("").to_string();
                Some((core, update_v6(&v)?))
            }
            Api::V5 => {
                let v = self.v5(&[("versions", "")]).ok()?;
                let update = ["core_update", "web_update", "FTL_update"].iter().any(|k| v[*k].as_bool() == Some(true));
                Some((v["core_current"].as_str().unwrap_or("").to_string(), update))
            }
        }
    }

    fn set_blocking(&mut self, on: bool, seconds: Option<u64>) -> Result<()> {
        match self.api {
            Api::V6 { .. } => {
                let body = json!({ "blocking": on, "timer": if on { Value::Null } else { seconds.map_or(Value::Null, |s| json!(s)) } });
                self.v6("POST", "dns/blocking", Some(&body))?;
            }
            Api::V5 => {
                let secs = seconds.map(|s| s.to_string()).unwrap_or_default();
                let q = if on { ("enable", String::new()) } else { ("disable", secs) };
                self.v5(&[(q.0, q.1.as_str())])?;
            }
        }
        Ok(())
    }

    fn register(&mut self, s: &Stats) -> Result<()> {
        if self.switch.is_none() {
            let d = EntityDescription::new("switch", format!("{}_blocking", self.key))
                .name("Blocking")
                .device(&self.info)
                .icon("mdi:shield-check");
            self.switch = Some(Entity::register(d, "unknown", json!({}))?);
        }
        for (key, name, unit, icon, _, class) in READINGS {
            if reading(s, key).is_none() || self.sensors.iter().any(|(k, _)| k == key) {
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

    fn show(&mut self, s: &Stats) -> Result<()> {
        self.register(s)?;
        let sw = self.switch.as_mut().expect("registered");
        let mut a = json!({});
        if let Some(t) = s.timer {
            a["resumes_in_seconds"] = json!(t.round() as u64);
        }
        sw.set(
            match s.blocking {
                Some(true) => "on",
                Some(false) => "off",
                None => "unknown",
            },
            a,
        )?;
        for (key, e) in &mut self.sensors {
            let Some((_, _, unit, _, dp, class)) = READINGS.iter().find(|r| r.0 == *key) else { continue };
            match reading(s, key) {
                Some(v) => e.set(&format!("{v:.dp$}"), json!({ "unit_of_measurement": unit, "state_class": class }))?,
                None => e.set("unknown", json!({}))?,
            };
        }
        Ok(())
    }

    fn show_version(&mut self) -> Result<()> {
        let Some((core, update)) = self.version() else { return Ok(()) };
        if self.update.is_none() {
            let d = EntityDescription::new("binary_sensor", format!("{}_update", self.key))
                .name("Update available")
                .device(&self.info)
                .device_class("update")
                .diagnostic();
            self.update = Some(Entity::register(d, "unknown", json!({}))?);
        }
        let mut a = json!({});
        if !core.is_empty() {
            a["installed"] = json!(core);
        }
        self.update.as_mut().expect("registered").set(if update { "on" } else { "off" }, a)?;
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        self.polls = self.polls.wrapping_add(1);
        match self.read() {
            Ok(s) => {
                if self.misses >= MISSES {
                    info!("Pi-hole at {} answers again", self.base);
                }
                self.misses = 0;
                self.show(&s)?;
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("Pi-hole at {} isn't answering: {e}", self.base);
                    if let Some(sw) = &mut self.switch {
                        sw.unavailable()?;
                    }
                    for (_, e) in &mut self.sensors {
                        e.unavailable()?;
                    }
                    if let Some(u) = &mut self.update {
                        u.unavailable()?;
                    }
                }
                return Ok(());
            }
        }
        if self.polls % VERSION_EVERY == 1 {
            self.show_version()?;
        }
        Ok(())
    }

    /// Pauses or resumes blocking, then shows the result.
    fn block(&mut self, on: bool, seconds: Option<u64>) -> Result<()> {
        self.set_blocking(on, seconds)?;
        let s = self.read()?;
        self.show(&s)
    }
}

impl Plugin for PiHole {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let base = base_url(&cfg.host).ok_or_else(|| {
            Error::invalid(format!("{:?} isn't a Pi-hole address (like pi.hole or 192.168.1.3)", cfg.host))
        })?;
        let key = slug(base.split_once("://").map_or(base.as_str(), |(_, r)| r));
        let info = DeviceInfo::new(format!("pihole:{key}"), "Pi-hole").manufacturer("Pi-hole").model("Pi-hole");
        let mut me = PiHole {
            cfg,
            base,
            api: Api::V6 { sid: None },
            key,
            info,
            switch: None,
            sensors: vec![],
            update: None,
            misses: 0,
            polls: 0,
        };
        me.sign_in()?;
        let s = me.read()?;
        if let Some((core, _)) = me.version()
            && !core.is_empty()
        {
            me.info = me.info.clone().sw_version(core);
        }
        me.show(&s)?;
        me.polls = 1;
        me.show_version()?;
        info!("Pi-hole {} at {}", if matches!(me.api, Api::V5) { "5" } else { "6" }, me.base);
        ServiceDef::new("pihole", "disable")
            .description("Pause ad blocking, for `duration` minutes or until it's turned back on.")
            .schema(json!({ "type": "object", "properties": { "duration": { "type": "number", "minimum": 0, "description": "Minutes; leave out to pause until turned back on." } } }))
            .register()?;
        ServiceDef::new("pihole", "enable").description("Turn ad blocking back on.").register()?;
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(10)))?;
        Ok(me)
    }

    fn shutdown(&mut self) {
        if let Api::V6 { sid: Some(sid) } = &self.api {
            let r = Request::new("DELETE", format!("{}/api/auth", self.base)).header("X-FTL-SID", sid.as_str());
            let _ = self.send(r);
        }
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("pihole", "disable") {
            let secs = call.f64("duration").filter(|m| *m > 0.0).map(|m| (m * 60.0).round() as u64);
            self.block(false, secs)?;
            return Ok(None);
        }
        if call.is("pihole", "enable") {
            self.block(true, None)?;
            return Ok(None);
        }
        if call.domain == "switch" {
            let on = match call.service.as_str() {
                "turn_on" => true,
                "turn_off" => false,
                "toggle" => self.switch.as_ref().and_then(|s| s.state()) != Some("on"),
                _ => return Err(call.unsupported()),
            };
            self.block(on, None)?;
            return Ok(None);
        }
        Err(call.unsupported())
    }
}

export_plugin!(PiHole);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("pi.hole").as_deref(), Some("http://pi.hole"));
        assert_eq!(base_url(" 192.168.1.3:8080 ").as_deref(), Some("http://192.168.1.3:8080"));
        assert_eq!(base_url("https://pi.hole/admin/").as_deref(), Some("https://pi.hole"));
        assert_eq!(base_url("HTTP://pi.hole/admin").as_deref(), Some("http://pi.hole"));
        assert_eq!(base_url("ftp://pi.hole"), None);
        assert_eq!(base_url(""), None);
        assert_eq!(slug("192.168.1.3:8080"), "192_168_1_3_8080");
    }

    #[test]
    fn reads_both_apis() {
        let summary = json!({ "queries": { "total": 48211, "blocked": 7311, "percent_blocked": 15.164, "unique_domains": 3120 },
            "clients": { "active": 23, "total": 31 }, "gravity": { "domains_being_blocked": 182344, "last_update": 1733800000 } });
        let s = stats_v6(&summary, &json!({ "blocking": "disabled", "timer": 271.5 }));
        assert_eq!(s.queries, Some(48211.0));
        assert_eq!(s.percent, Some(15.164));
        assert_eq!(s.clients, Some(23.0));
        assert_eq!(s.blocking, Some(false));
        assert_eq!(s.timer, Some(271.5));
        assert_eq!(stats_v6(&summary, &json!({ "blocking": "enabled", "timer": null })).timer, None);
        let s = stats_v5(
            &json!({ "domains_being_blocked": 120044, "dns_queries_today": "31,207", "ads_blocked_today": 4120,
            "ads_percentage_today": 13.2, "unique_clients": 14, "status": "enabled" }),
        );
        assert_eq!(s.queries, Some(31207.0));
        assert_eq!(s.blocking, Some(true));
        let v = |remote: &str| {
            json!({ "version": {
            "core": { "local": { "version": "v6.0.4" }, "remote": { "version": "v6.0.4" } },
            "web": { "local": { "version": "v6.0.1" }, "remote": { "version": "v6.0.1" } },
            "ftl": { "local": { "version": "v6.0.2" }, "remote": { "version": remote } } } })
        };
        assert_eq!(update_v6(&v("v6.0.2")), Some(false));
        assert_eq!(update_v6(&v("v6.1")), Some(true));
        assert_eq!(update_v6(&json!({})), None);
    }
}
