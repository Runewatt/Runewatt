//! FRITZ!Box routers: who is home from the box's host table, the internet connection, and
//! (optionally) a switch for the guest Wi-Fi.
//!
//! Talks TR-064 (SOAP over HTTP digest auth) to the box's own port: 49443 over HTTPS, or 49000
//! in the clear. The service list comes from `tr64desc.xml`. Presence reads the host table in
//! one go through `X_AVM-DE_GetHostListPath` (FRITZ!OS 7.10 and later); older boxes are asked
//! about each tracked device with `GetSpecificHostEntry`, which can't suggest devices or
//! track new ones. Each chosen device gets a device tracker ([`router_presence`]).
//!
//! A refused password stops the polling until the settings change or Test connection runs:
//! the box slows logins down after wrong passwords. The password and the host list's session
//! id are never logged or shown.
mod tr064;

use router_presence::{Client, Settings, Trackers};
use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::util::hex;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use tr064::{Answer, Challenge, Desc, Host};

const DOMAIN: &str = "fritzbox";
const TIMEOUT: Duration = Duration::from_secs(8);
/// Devices older FRITZ!OS is asked about one by one, per refresh.
const MAX_SPECIFIC: usize = 60;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default = "fritz_box")]
    host: String,
    #[serde(default = "yes")]
    https: bool,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    tracked_macs: Vec<String>,
    #[serde(default)]
    track_new: bool,
    #[serde(default = "default_consider_home")]
    consider_home: u64,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
    #[serde(default)]
    guest_wifi: bool,
}
fn fritz_box() -> String {
    "fritz.box".into()
}
fn yes() -> bool {
    true
}
fn default_consider_home() -> u64 {
    180
}
fn default_poll() -> u64 {
    30
}

/// `scheme://host:port` from what was typed, with TR-064's own port when none was given.
fn origin(host: &str, https: bool) -> Result<String> {
    let host = host.trim().trim_end_matches('/').to_ascii_lowercase();
    let host = host.strip_prefix("https://").or_else(|| host.strip_prefix("http://")).unwrap_or(&host);
    if host.is_empty() || host.len() > 253 || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:[]_".contains(&b))
    {
        invalid!("Enter the FRITZ!Box's address, like fritz.box or 192.168.178.1, without a path");
    }
    let has_port = match host.rfind(']') {
        Some(i) => host[i..].contains(':'),
        None => host.contains(':'),
    };
    let (scheme, port) = if https { ("https", 49443) } else { ("http", 49000) };
    Ok(if has_port { format!("{scheme}://{host}") } else { format!("{scheme}://{host}:{port}") })
}

/// One FRITZ!Box and its TR-064 login.
struct Fritz {
    host: String,
    origin: String,
    user: String,
    pass: String,
    challenge: Option<Challenge>,
    nc: u32,
    desc: Option<Desc>,
    /// The WAN connection service, found once.
    wan: Option<Option<&'static str>>,
    /// Whether the box serves its host table as a list (FRITZ!OS 7.10+); unknown at first.
    host_list: Option<bool>,
    /// The box refused the password: no more logins until the settings change or a test.
    refused: bool,
}

/// The hosts one refresh saw: the whole table, or only the tracked devices (older FRITZ!OS).
enum Seen {
    All(Vec<Host>),
    Tracked(Vec<Host>),
}

struct WanState {
    status: String,
    last_error: Option<String>,
    external_ip: Option<String>,
    access_type: Option<String>,
    link: Option<String>,
    down: Option<f64>,
    up: Option<f64>,
}

impl Fritz {
    fn new(cfg: &Cfg) -> Result<Self> {
        Ok(Fritz {
            host: cfg.host.trim().to_owned(),
            origin: origin(&cfg.host, cfg.https)?,
            user: cfg.username.trim().to_owned(),
            pass: cfg.password.clone(),
            challenge: None,
            nc: 0,
            desc: None,
            wan: None,
            host_list: None,
            refused: false,
        })
    }

    fn reset(&mut self) {
        self.challenge = None;
        self.desc = None;
        self.wan = None;
        self.host_list = None;
        self.refused = false;
    }

    fn reach(&self, e: Error) -> Error {
        Error::msg(format!(
            "Can't reach the FRITZ!Box at {}: {e}. Check the address, and that Permit access for applications is on",
            self.host
        ))
    }

    fn get(&self, path: &str) -> Result<runewatt_plugin_sdk::http::Response> {
        Request::get(format!("{}{path}", self.origin))
            .timeout(TIMEOUT)
            .send_lan(Trust::TrustOnFirstUse)
            .map_err(|e| self.reach(e))
    }

    fn describe(&mut self) -> Result<&Desc> {
        if self.desc.is_none() {
            let r = self.get("/tr64desc.xml")?;
            if !r.ok() {
                bail!(
                    "{} has no TR-064 description (HTTP {}). Turn on Permit access for applications under Home Network › Network › Network Settings",
                    self.host,
                    r.status
                );
            }
            let d = tr064::desc(&String::from_utf8_lossy(&r.body))
                .map_err(|e| Error::msg(format!("{}: {e}", self.host)))?;
            self.desc = Some(d);
        }
        Ok(self.desc.as_ref().expect("described"))
    }

    fn has(&self, service: &str) -> bool {
        self.desc.as_ref().is_some_and(|d| d.services.contains_key(service))
    }

    fn cnonce() -> Result<String> {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
        Ok(hex(&b))
    }

    /// One SOAP action. A service the box doesn't list answers like an unknown action (401).
    fn soap(&mut self, service: &str, action: &str, args: &[(&str, &str)]) -> Result<Answer> {
        if self.refused {
            return Err(refused(&self.host));
        }
        let Some(control) = self.describe()?.services.get(service).cloned() else {
            return Ok(Answer::Fault(401, "no such service".into()));
        };
        let body = tr064::envelope(service, action, args);
        for attempt in 0..2 {
            let mut req = Request::post(format!("{}{control}", self.origin))
                .header("Content-Type", "text/xml; charset=\"utf-8\"")
                .header("SOAPAction", format!("\"{service}#{action}\""))
                .body(body.clone().into_bytes())
                .timeout(TIMEOUT);
            if let Some(c) = &self.challenge {
                self.nc = self.nc.wrapping_add(1);
                let auth = tr064::authorization(&self.user, &self.pass, "POST", &control, c, self.nc, &Self::cnonce()?);
                req = req.header("Authorization", auth);
            }
            let r = req.send_lan(Trust::TrustOnFirstUse).map_err(|e| self.reach(e))?;
            if r.status == 401 {
                let fresh = r.header("WWW-Authenticate").and_then(tr064::challenge);
                // Refused with the box's newest nonce: that's the password, not an old nonce.
                if attempt == 1 || fresh.is_none() {
                    self.challenge = None;
                    self.refused = true;
                    return Err(refused(&self.host));
                }
                self.challenge = fresh;
                self.nc = 0;
                continue;
            }
            if r.status != 200 && r.status != 500 {
                bail!("{} answered {action} with HTTP {}", self.host, r.status);
            }
            return tr064::answer(action, &String::from_utf8_lossy(&r.body))
                .map_err(|e| Error::msg(format!("{}: {e}", self.host)));
        }
        Err(refused(&self.host))
    }

    fn fault(&self, code: u32, desc: &str, what: &str) -> Error {
        if code == 606 {
            return Error::needs_setup(format!(
                "The FRITZ!Box user may not {what}. Give it the FRITZ!Box Settings permission under System › FRITZ!Box Users"
            ));
        }
        Error::msg(format!("{} couldn't {what}: {}", self.host, tr064::fault_text(code, desc)))
    }

    /// The host table: whole, or the tracked devices one by one where the box can't list it.
    fn hosts(&mut self, tracked: &BTreeSet<String>) -> Result<Seen> {
        if self.host_list != Some(false) {
            match self.soap(tr064::HOSTS, "X_AVM-DE_GetHostListPath", &[])? {
                a @ Answer::Ok(_) => {
                    let path = tr064::host_list_path(&a)
                        .ok_or_else(|| Error::msg(format!("{} gave no usable host list path", self.host)))?
                        .to_owned();
                    let r = self.get(&path)?;
                    if !r.ok() {
                        bail!("{} didn't serve its host list (HTTP {})", self.host, r.status);
                    }
                    let hosts = tr064::host_list(&String::from_utf8_lossy(&r.body))
                        .map_err(|e| Error::msg(format!("{}: {e}", self.host)))?;
                    self.host_list = Some(true);
                    return Ok(Seen::All(hosts));
                }
                Answer::Fault(401, _) => {
                    debug!("{} can't list its hosts at once; asking about each tracked device", self.host);
                    self.host_list = Some(false);
                }
                Answer::Fault(code, d) => return Err(self.fault(code, &d, "read the host table")),
            }
        }
        if tracked.len() > MAX_SPECIFIC {
            bail!(
                "This FRITZ!OS is asked about each device separately: track at most {MAX_SPECIFIC}, or update FRITZ!OS"
            );
        }
        let mut out = Vec::new();
        for mac in tracked {
            let upper = mac.to_ascii_uppercase();
            match self.soap(tr064::HOSTS, "GetSpecificHostEntry", &[("NewMACAddress", &upper)])? {
                Answer::Ok(f) => out.extend(Host::from_fields(&f, "New", Some(mac))),
                Answer::Fault(714, _) => {}
                Answer::Fault(code, d) => return Err(self.fault(code, &d, "read the host table")),
            }
        }
        Ok(Seen::Tracked(out))
    }

    fn wan_service(&mut self) -> Result<Option<&'static str>> {
        if let Some(s) = self.wan {
            return Ok(s);
        }
        let named = match self.soap(tr064::LAYER3, "GetDefaultConnectionService", &[])? {
            a @ Answer::Ok(_) => tr064::default_connection(&a),
            Answer::Fault(..) => None,
        };
        let s =
            named.filter(|s| self.has(s)).or_else(|| [tr064::WAN_PPP, tr064::WAN_IP].into_iter().find(|s| self.has(s)));
        self.wan = Some(s);
        Ok(s)
    }

    fn ok(&mut self, service: &str, action: &str, args: &[(&str, &str)], what: &str) -> Result<Answer> {
        match self.soap(service, action, args)? {
            a @ Answer::Ok(_) => Ok(a),
            Answer::Fault(code, d) => Err(self.fault(code, &d, what)),
        }
    }

    fn read_wan(&mut self, service: &'static str) -> Result<WanState> {
        let status = self.ok(service, "GetStatusInfo", &[], "read the internet connection")?;
        let ip = self.ok(service, "GetExternalIPAddress", &[], "read the external address")?;
        let link = match self.has(tr064::WAN_COMMON) {
            true => Some(self.ok(tr064::WAN_COMMON, "GetCommonLinkProperties", &[], "read the link")?),
            false => None,
        };
        let text = |a: &Answer, k: &str| a.get(k).filter(|v| !v.is_empty()).map(String::from);
        Ok(WanState {
            status: text(&status, "NewConnectionStatus").unwrap_or_else(|| "Unknown".into()),
            last_error: text(&status, "NewLastConnectionError").filter(|e| e != "ERROR_NONE"),
            external_ip: text(&ip, "NewExternalIPAddress").filter(|a| a != "0.0.0.0"),
            access_type: link.as_ref().and_then(|l| text(l, "NewWANAccessType")),
            link: link.as_ref().and_then(|l| text(l, "NewPhysicalLinkStatus")),
            down: link.as_ref().and_then(|l| tr064::mbit(l, "NewLayer1DownstreamMaxBitRate")),
            up: link.as_ref().and_then(|l| tr064::mbit(l, "NewLayer1UpstreamMaxBitRate")),
        })
    }

    /// The guest Wi-Fi: the box's last Wi-Fi configuration, where it has more than one.
    fn guest_service(&self) -> Option<String> {
        let w = self.desc.as_ref()?.wlans();
        (w.len() >= 2).then(|| w[w.len() - 1].to_owned())
    }
}

fn refused(host: &str) -> Error {
    Error::needs_setup(format!(
        "{host} refused the user name or password. Check them in settings, then Test connection (the FRITZ!Box slows logins down after wrong passwords)"
    ))
}

struct Wan {
    internet: Entity,
    external_ip: Entity,
    down: Entity,
    up: Entity,
}

struct FritzBox {
    settings: Settings,
    guest_wifi: bool,
    fritz: Fritz,
    trackers: Trackers,
    status: Entity,
    choices: Vec<Value>,
    device: Option<DeviceInfo>,
    wan: Option<Wan>,
    guest: Option<(String, Entity)>,
}

impl FritzBox {
    fn device(&mut self) -> Result<DeviceInfo> {
        if let Some(d) = &self.device {
            return Ok(d.clone());
        }
        let fallback = self.fritz.origin.clone();
        let desc = self.fritz.describe()?;
        let name = desc.name.clone().unwrap_or_else(|| "FRITZ!Box".into());
        let id = desc.udn.clone().unwrap_or(fallback);
        let mut d = DeviceInfo::new(id, name).manufacturer("AVM");
        if let Some(m) = &desc.model {
            d = d.model(m.clone());
        }
        if let Some(v) = &desc.version {
            d = d.sw_version(v.clone());
        }
        self.device = Some(d.clone());
        Ok(d)
    }

    fn sync(&mut self) -> Result<Value> {
        let seen = self.fritz.hosts(&self.settings.tracked)?;
        let (hosts, all) = match seen {
            Seen::All(h) => (h, true),
            Seen::Tracked(h) => (h, false),
        };
        let mut connected: BTreeMap<String, Client> = BTreeMap::new();
        for h in hosts.into_iter().filter(|h| h.active) {
            let mut c = Client::new(h.mac.clone());
            c.connection = h.connection();
            c.name = h.name;
            c.ip = h.ip;
            connected.insert(h.mac, c);
        }
        self.trackers.update(&connected, &self.settings, timers::now_ms())?;
        if all {
            self.choices = router_presence::choices(&connected);
        }
        self.sync_wan()?;
        if self.guest_wifi {
            self.sync_guest()?;
        }
        let mut keep = vec![self.status.id.clone()];
        keep.extend(self.trackers.entity_ids().cloned());
        if let Some(w) = &self.wan {
            keep.extend([&w.internet, &w.external_ip, &w.down, &w.up].map(|e| e.id.clone()));
        }
        keep.extend(self.guest.iter().map(|(_, e)| e.id.clone()));
        runewatt_plugin_sdk::inventory::reconcile(&keep)?;
        Ok(json!({"connected": connected.len(), "tracked": self.trackers.len(), "host_list": all,
            "model": self.fritz.desc.as_ref().and_then(|d| d.model.clone())}))
    }

    /// The internet connection. Its own failures (a user without the permission, a box in
    /// client mode) leave the sensors unavailable but don't stop presence.
    fn sync_wan(&mut self) -> Result<()> {
        let Some(service) = self.fritz.wan_service()? else { return Ok(()) };
        if self.wan.is_none() {
            let d = self.device()?;
            let reg = |domain: &str, key: &str| EntityDescription::new(domain, key).translation_key(key).device(&d);
            let rate =
                |key: &str| reg("sensor", key).device_class("data_rate").unit("Mbit/s").state_class("measurement");
            self.wan = Some(Wan {
                internet: Entity::register(
                    reg("binary_sensor", "internet").device_class("connectivity"),
                    "unknown",
                    json!({}),
                )?,
                external_ip: Entity::register(
                    reg("sensor", "external_ip").icon("mdi:ip-network"),
                    "unknown",
                    json!({}),
                )?,
                down: Entity::register(rate("max_download"), "unknown", json!({}))?,
                up: Entity::register(rate("max_upload"), "unknown", json!({}))?,
            });
        }
        let state = self.fritz.read_wan(service);
        let w = self.wan.as_mut().expect("registered");
        match state {
            Ok(s) => {
                let on = if s.status == "Connected" { "on" } else { "off" };
                w.internet.set(
                    on,
                    json!({"connection_status": s.status, "last_error": s.last_error,
                    "access_type": s.access_type, "physical_link": s.link}),
                )?;
                w.external_ip.set(s.external_ip.as_deref().unwrap_or("unknown"), json!({}))?;
                let rate = |v: Option<f64>| v.map(|v| v.to_string()).unwrap_or_else(|| "unknown".into());
                w.down.set(&rate(s.down), json!({}))?;
                w.up.set(&rate(s.up), json!({}))?;
            }
            Err(e) if self.fritz.refused => return Err(e),
            Err(e) => {
                debug!("internet connection: {e}");
                for e in [&mut w.internet, &mut w.external_ip, &mut w.down, &mut w.up] {
                    e.unavailable()?;
                }
            }
        }
        Ok(())
    }

    fn sync_guest(&mut self) -> Result<()> {
        let Some(service) = self.fritz.guest_service() else { return Ok(()) };
        if self.guest.is_none() {
            let d = self.device()?;
            let desc =
                EntityDescription::new("switch", "guest_wifi").translation_key("guest_wifi").icon("mdi:wifi-star");
            self.guest = Some((service.clone(), Entity::register(desc.device(&d), "unknown", json!({}))?));
        }
        let info = self.fritz.soap(&service, "GetInfo", &[]);
        let (_, e) = self.guest.as_mut().expect("registered");
        match info {
            Ok(a @ Answer::Ok(_)) => {
                let on = if a.get("NewEnable") == Some("1") { "on" } else { "off" };
                e.set(on, json!({"ssid": a.get("NewSSID")}))?;
            }
            Ok(Answer::Fault(code, d)) => {
                debug!("guest Wi-Fi: {}", tr064::fault_text(code, &d));
                e.unavailable()?;
            }
            Err(err) => return Err(err),
        }
        Ok(())
    }

    fn set_guest(&mut self, on: bool) -> Result<()> {
        let Some(service) = self.guest.as_ref().map(|(s, _)| s.clone()) else {
            bail!("The guest Wi-Fi switch isn't set up");
        };
        let value = if on { "1" } else { "0" };
        self.fritz.ok(&service, "SetEnable", &[("NewEnable", value)], "switch the guest Wi-Fi")?;
        self.sync_guest()
    }

    fn refresh(&mut self) -> Result<Value> {
        match self.sync() {
            Ok(summary) => {
                let mut attrs = summary.clone();
                attrs["config_choices"] = json!({"tracked_macs": self.choices});
                self.status.set("connected", attrs)?;
                Ok(summary)
            }
            Err(e) => {
                self.trackers.failed(&self.settings, timers::now_ms())?;
                let state = if e.is_needs_setup() { "needs_setup" } else { "unavailable" };
                let why = e.setup_reason().map(str::to_owned).unwrap_or_else(|| e.to_string());
                self.status.set(state, json!({"error": why, "config_choices": {"tracked_macs": self.choices}}))?;
                Err(e)
            }
        }
    }
}

impl Plugin for FritzBox {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let mut status = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
            "connecting",
            json!({}),
        )?;
        ServiceDef::new(DOMAIN, "test_connection")
            .name("Test connection")
            .description(
                "Log in to the FRITZ!Box, read its host table and internet connection, and update the trackers.",
            )
            .response(ResponseSupport::Optional)
            .register()?;
        if cfg.username.trim().is_empty() || cfg.password.is_empty() {
            let why = "Enter a FRITZ!Box user name and password (System › FRITZ!Box Users)";
            status.set("needs_setup", json!({"error": why}))?;
            return Err(Error::needs_setup(why));
        }
        if cfg.username.len() > 64 || cfg.password.len() > 256 {
            invalid!("The user name may have at most 64 characters and the password 256");
        }
        if !(10..=3600).contains(&cfg.poll_seconds) {
            invalid!("The refresh interval must be between 10 and 3600 seconds");
        }
        let settings = Settings::new(cfg.consider_home, cfg.track_new, &cfg.tracked_macs)?;
        let fritz = Fritz::new(&cfg)?;
        let trackers = Trackers::restore("trackers", &fritz.origin, &settings)?;
        let mut me = FritzBox {
            settings,
            guest_wifi: cfg.guest_wifi,
            fritz,
            trackers,
            status,
            choices: vec![],
            device: None,
            wan: None,
            guest: None,
        };
        if let Err(e) = me.refresh() {
            warn!("{e}");
        }
        timers::every("poll", Duration::from_secs(cfg.poll_seconds))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        // After a refused password the trackers wait (as unavailable) for new settings or a test.
        if self.fritz.refused {
            return Ok(());
        }
        self.refresh().map(|_| ())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is(DOMAIN, "test_connection") {
            self.fritz.reset();
            self.device = None;
            return self.refresh().map(Some);
        }
        let guest_id = self.guest.as_ref().map(|(_, e)| e.id.clone());
        if call.domain == "switch" && guest_id.is_some_and(|id| call.entity_ids.contains(&id)) {
            let on = match call.service.as_str() {
                "turn_on" => true,
                "turn_off" => false,
                "toggle" => self.guest.as_ref().and_then(|(_, e)| e.state()) != Some("on"),
                _ => return Err(call.unsupported()),
            };
            self.set_guest(on)?;
            return Ok(None);
        }
        Err(call.unsupported())
    }
}

export_plugin!(FritzBox);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_get_the_tr064_port() {
        assert_eq!(origin("fritz.box", true).unwrap(), "https://fritz.box:49443");
        assert_eq!(origin("192.168.178.1", false).unwrap(), "http://192.168.178.1:49000");
        assert_eq!(origin(" HTTPS://Fritz.Box:50443/ ", true).unwrap(), "https://fritz.box:50443");
        assert_eq!(origin("[fd00::1]", true).unwrap(), "https://[fd00::1]:49443");
        assert_eq!(origin("[fd00::1]:49000", false).unwrap(), "http://[fd00::1]:49000");
        assert!(origin("fritz.box/tr64desc.xml", true).is_err());
        assert!(origin("admin@fritz.box", true).is_err());
        assert!(origin("", true).is_err());
    }
}
