//! OpenWrt routers and access points: who is home, from the devices on the Wi-Fi.
//!
//! Talks to uhttpd's ubus JSON-RPC endpoint (`/ubus`, as LuCI does) with an rpcd login. The
//! associated stations come from rpcd's `iwinfo` object (`devices`, `info`, `assoclist`) or,
//! where that isn't installed, from `network.wireless status` and each access point's
//! `hostapd.<ifname> get_clients`. Names come from the main router's DHCP leases (LuCI's
//! `luci-rpc getDHCPLeases`, or dnsmasq's lease file through `file read`). Each chosen device
//! gets a device tracker ([`router_presence`]).
//!
//! Sessions: one per router, made again when it runs out or a call says access is denied
//! (once; a second denial is the user's ACL). After a refused password the plugin stops
//! logging in until the settings change or Test connection runs. The password and session ids
//! are never logged or shown.
mod ubus;
mod wifi;

use router_presence::{Client, Settings, Trackers};
use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::BTreeMap;
use ubus::Reply;
use wifi::{Leases, Stations};

const DOMAIN: &str = "openwrt";
const MAX_ACCESS_POINTS: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    host: String,
    #[serde(default = "yes")]
    https: bool,
    #[serde(default = "root")]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    access_points: Vec<String>,
    #[serde(default)]
    tracked_macs: Vec<String>,
    #[serde(default)]
    track_new: bool,
    #[serde(default = "default_consider_home")]
    consider_home: u64,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
    #[serde(default = "auto")]
    source: String,
}
fn yes() -> bool {
    true
}
fn root() -> String {
    "root".into()
}
fn auto() -> String {
    "auto".into()
}
fn default_consider_home() -> u64 {
    180
}
fn default_poll() -> u64 {
    30
}

/// `scheme://host[:port]` from what was typed: a host name or address, no scheme or path.
fn origin(host: &str, https: bool) -> Result<String> {
    let host = host.trim().trim_end_matches('/').to_ascii_lowercase();
    let host = host.strip_prefix("https://").or_else(|| host.strip_prefix("http://")).unwrap_or(&host);
    if host.is_empty() || host.len() > 253 || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:[]_".contains(&b))
    {
        invalid!("Enter the router's address, like 192.168.1.1, without a path");
    }
    Ok(format!("{}://{host}", if https { "https" } else { "http" }))
}

struct Session {
    id: String,
    timeout_ms: u64,
    last_used: u64,
}

/// Where a router's names come from, found once per session.
#[derive(Clone, Copy, PartialEq)]
enum Names {
    Unknown,
    Luci,
    LeaseFile,
    None,
}

struct Router {
    host: String,
    origin: String,
    session: Option<Session>,
    next_id: u64,
    /// `iwinfo info` per interface (an access point's label, or None for other modes).
    info: BTreeMap<String, Option<Option<String>>>,
    names: Names,
    /// The router refused the password: no more logins until the settings change or a test.
    refused: bool,
}

impl Router {
    fn new(host: &str, https: bool) -> Result<Self> {
        Ok(Router {
            host: host.trim().to_owned(),
            origin: origin(host, https)?,
            session: None,
            next_id: 1,
            info: BTreeMap::new(),
            names: Names::Unknown,
            refused: false,
        })
    }

    fn post(&mut self, body: &Value) -> Result<Reply> {
        let r = Request::post(format!("{}/ubus", self.origin))
            .json(body)?
            .header("Accept", "application/json")
            .timeout(TIMEOUT)
            .send_lan(Trust::TrustOnFirstUse)
            .map_err(|e| Error::msg(format!("Can't reach the router at {}: {e}", self.host)))?;
        match r.status {
            300..=399 => bail!("{} redirected the request. Turn on Use HTTPS, or enter its direct address", self.host),
            404 => bail!("{} has no /ubus endpoint. Install uhttpd-mod-ubus (LuCI includes it)", self.host),
            _ => {}
        }
        match ubus::parse_reply(&r.body) {
            Reply::Failed(why) if r.status != 200 => bail!("{} answered HTTP {}: {why}", self.host, r.status),
            reply => Ok(reply),
        }
    }

    fn id(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1);
        self.next_id
    }

    fn login(&mut self, cfg: &Cfg) -> Result<()> {
        if self.refused {
            return Err(refused(&self.host));
        }
        self.session = None;
        self.info.clear();
        self.names = Names::Unknown;
        let id = self.id();
        match self.post(&ubus::login_body(id, &cfg.username, &cfg.password))? {
            Reply::Data(data) => {
                let (sid, timeout) = ubus::session(&data)
                    .ok_or_else(|| Error::msg(format!("{} answered an invalid login", self.host)))?;
                self.session = Some(Session { id: sid, timeout_ms: timeout * 1000, last_used: timers::now_ms() });
                Ok(())
            }
            Reply::Denied => {
                self.refused = true;
                Err(refused(&self.host))
            }
            Reply::NotFound => bail!("{} has no rpcd session object. Install rpcd (LuCI includes it)", self.host),
            Reply::Failed(why) => bail!("{} couldn't log in: {why}", self.host),
        }
    }

    /// One call, logging in first when there's no live session, and once more if the
    /// session turns out to have run out. `Denied` after a fresh login is the user's ACL.
    fn call(&mut self, cfg: &Cfg, object: &str, method: &str, args: &Value) -> Result<Reply> {
        let now = timers::now_ms();
        let fresh = match &self.session {
            Some(s) if now.saturating_sub(s.last_used) + 5_000 < s.timeout_ms => false,
            _ => {
                self.login(cfg)?;
                true
            }
        };
        let mut reply = self.call_once(object, method, args)?;
        if reply == Reply::Denied && !fresh {
            self.login(cfg)?;
            reply = self.call_once(object, method, args)?;
        }
        Ok(reply)
    }

    fn call_once(&mut self, object: &str, method: &str, args: &Value) -> Result<Reply> {
        let id = self.id();
        let sid = self.session.as_ref().map(|s| s.id.clone()).unwrap_or_default();
        let reply = self.post(&ubus::call_body(id, &sid, object, method, args))?;
        if let Some(s) = &mut self.session {
            s.last_used = timers::now_ms();
        }
        Ok(reply)
    }

    /// The data of a call that has to work.
    fn data(&mut self, cfg: &Cfg, object: &str, method: &str, args: &Value) -> Result<Value> {
        match self.call(cfg, object, method, args)? {
            Reply::Data(v) => Ok(v),
            other => Err(self.failure(other, object, method)),
        }
    }

    fn failure(&self, reply: Reply, object: &str, method: &str) -> Error {
        match reply {
            Reply::Denied => Error::needs_setup(format!(
                "The user may not call {object} {method} on {}. Use root, or allow it in the user's rpcd ACL",
                self.host
            )),
            Reply::NotFound => Error::msg(format!("{} has no {object} {method}", self.host)),
            Reply::Failed(why) => Error::msg(format!("{object} {method} failed on {}: {why}", self.host)),
            Reply::Data(_) => Error::msg("unexpected data"),
        }
    }

    /// Every station associated with this router's access points, with the access point's
    /// label, and which source answered.
    fn stations(&mut self, cfg: &Cfg) -> Result<(Stations, &'static str)> {
        if cfg.source != "hostapd" {
            match self.call(cfg, "iwinfo", "devices", &json!({}))? {
                Reply::Data(d) => return Ok((self.iwinfo(cfg, &d)?, "iwinfo")),
                Reply::NotFound if cfg.source == "auto" => {}
                Reply::NotFound => bail!(
                    "{} has no iwinfo object. Install rpcd-mod-iwinfo, or choose hostapd as the source",
                    self.host
                ),
                other => return Err(self.failure(other, "iwinfo", "devices")),
            }
        }
        let status = self.data(cfg, "network.wireless", "status", &json!({}))?;
        let mut out = Vec::new();
        for (ifname, label) in wifi::wireless_access_points(&status) {
            let data = match self.call(cfg, &format!("hostapd.{ifname}"), "get_clients", &json!({}))? {
                Reply::Data(d) => d,
                // The interface went down between the two calls: nobody is on it.
                Reply::NotFound => continue,
                other => return Err(self.failure(other, &format!("hostapd.{ifname}"), "get_clients")),
            };
            let (macs, band) = wifi::hostapd_stations(&data).map_err(|e| Error::msg(format!("{}: {e}", self.host)))?;
            let label = label.or_else(|| band.map(String::from));
            out.extend(macs.into_iter().map(|m| (m, label.clone())));
            if out.len() > wifi::MAX_STATIONS {
                bail!("{} listed more than {} stations", self.host, wifi::MAX_STATIONS);
            }
        }
        Ok((out, "hostapd"))
    }

    fn iwinfo(&mut self, cfg: &Cfg, devices: &Value) -> Result<Stations> {
        let devices = wifi::iwinfo_devices(devices).map_err(|e| Error::msg(format!("{}: {e}", self.host)))?;
        let mut out = Vec::new();
        for dev in devices {
            let args = json!({"device": dev});
            if !self.info.contains_key(&dev) {
                let ap = match self.call(cfg, "iwinfo", "info", &args)? {
                    Reply::Data(d) => wifi::iwinfo_access_point(&d),
                    Reply::NotFound => continue,
                    other => return Err(self.failure(other, "iwinfo", "info")),
                };
                self.info.insert(dev.clone(), ap);
            }
            let Some(Some(label)) = self.info.get(&dev).cloned() else { continue };
            let data = match self.call(cfg, "iwinfo", "assoclist", &args)? {
                Reply::Data(d) => d,
                Reply::NotFound => continue,
                other => return Err(self.failure(other, "iwinfo", "assoclist")),
            };
            let macs = wifi::iwinfo_stations(&data).map_err(|e| Error::msg(format!("{}: {e}", self.host)))?;
            out.extend(macs.into_iter().map(|m| (m, label.clone())));
            if out.len() > wifi::MAX_STATIONS {
                bail!("{} listed more than {} stations", self.host, wifi::MAX_STATIONS);
            }
        }
        Ok(out)
    }

    /// Host names and addresses by MAC from the DHCP leases. Names are a nicety: a router
    /// that won't give them still counts as read.
    fn names(&mut self, cfg: &Cfg) -> Leases {
        if matches!(self.names, Names::Unknown | Names::Luci) {
            match self.call(cfg, "luci-rpc", "getDHCPLeases", &json!({})) {
                Ok(Reply::Data(d)) => {
                    self.names = Names::Luci;
                    return wifi::dhcp_leases(&d);
                }
                Ok(_) if self.names == Names::Unknown => self.names = Names::LeaseFile,
                _ => return BTreeMap::new(),
            }
        }
        if self.names == Names::LeaseFile {
            match self.call(cfg, "file", "read", &json!({"path": "/tmp/dhcp.leases"})) {
                Ok(Reply::Data(d)) => return wifi::lease_file(d.get("data").and_then(Value::as_str).unwrap_or("")),
                Ok(_) => {
                    debug!("{} gives no DHCP leases; devices are shown by MAC address", self.host);
                    self.names = Names::None;
                }
                Err(_) => {}
            }
        }
        BTreeMap::new()
    }
}

fn refused(host: &str) -> Error {
    Error::needs_setup(format!(
        "{host} refused the user name or password. Check them in settings, then Test connection"
    ))
}

struct OpenWrt {
    cfg: Cfg,
    settings: Settings,
    routers: Vec<Router>,
    trackers: Trackers,
    status: Entity,
    choices: Vec<Value>,
}

impl OpenWrt {
    fn sync(&mut self) -> Result<Value> {
        let multi = self.routers.len() > 1;
        let mut connected: BTreeMap<String, Client> = BTreeMap::new();
        let mut sources = Vec::new();
        for r in &mut self.routers {
            let (stations, source) = r.stations(&self.cfg)?;
            sources.push(source);
            for (mac, label) in stations {
                let c = connected.entry(mac.clone()).or_insert_with(|| Client::new(mac));
                if c.connection.is_none() {
                    c.connection = label;
                    c.via = multi.then(|| r.host.clone());
                }
            }
        }
        let names = self.routers[0].names(&self.cfg);
        for (mac, c) in &mut connected {
            if let Some((name, ip)) = names.get(mac) {
                c.name.clone_from(name);
                c.ip.clone_from(ip);
            }
        }
        self.trackers.update(&connected, &self.settings, timers::now_ms())?;
        self.choices = router_presence::choices(&connected);
        let mut keep = vec![self.status.id.clone()];
        keep.extend(self.trackers.entity_ids().cloned());
        runewatt_plugin_sdk::inventory::reconcile(&keep)?;
        sources.dedup();
        Ok(json!({"connected": connected.len(), "tracked": self.trackers.len(), "source": sources.join(", "),
            "routers": self.routers.len()}))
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

impl Plugin for OpenWrt {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let mut status = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
            "connecting",
            json!({}),
        )?;
        ServiceDef::new(DOMAIN, "test_connection")
            .name("Test connection")
            .description("Log in to the router, read who is on the Wi-Fi and update the trackers.")
            .response(ResponseSupport::Optional)
            .register()?;
        if cfg.host.trim().is_empty() || cfg.password.is_empty() {
            status.set("needs_setup", json!({"error": "Enter the router's address, user name and password"}))?;
            return Err(Error::needs_setup("Enter the router's address, user name and password"));
        }
        if cfg.username.trim().is_empty() || cfg.username.len() > 64 || cfg.password.len() > 256 {
            invalid!("Enter the router's user name (at most 64 characters) and password");
        }
        if !matches!(cfg.source.as_str(), "auto" | "iwinfo" | "hostapd") {
            invalid!("Choose Automatic, iwinfo or hostapd as the source");
        }
        if !(10..=3600).contains(&cfg.poll_seconds) {
            invalid!("The refresh interval must be between 10 and 3600 seconds");
        }
        if cfg.access_points.len() > MAX_ACCESS_POINTS {
            invalid!("Enter at most {MAX_ACCESS_POINTS} other access points");
        }
        let settings = Settings::new(cfg.consider_home, cfg.track_new, &cfg.tracked_macs)?;
        let mut routers = vec![Router::new(&cfg.host, cfg.https)?];
        for ap in cfg.access_points.iter().filter(|a| !a.trim().is_empty()) {
            routers.push(Router::new(ap, cfg.https)?);
        }
        let trackers = Trackers::restore("trackers", &routers[0].origin, &settings)?;
        let mut me = OpenWrt { cfg, settings, routers, trackers, status, choices: vec![] };
        if let Err(e) = me.refresh() {
            warn!("{e}");
        }
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        // After a refused password the trackers wait (as unavailable) for new settings or a test.
        if self.routers.iter().any(|r| r.refused) {
            return Ok(());
        }
        self.refresh().map(|_| ())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if !call.is(DOMAIN, "test_connection") {
            return Err(call.unsupported());
        }
        for r in &mut self.routers {
            r.session = None;
            r.refused = false;
        }
        self.refresh().map(Some)
    }
}

export_plugin!(OpenWrt);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_from_what_was_typed() {
        assert_eq!(origin("192.168.1.1", true).unwrap(), "https://192.168.1.1");
        assert_eq!(origin(" Router.lan:8443/ ", true).unwrap(), "https://router.lan:8443");
        assert_eq!(origin("http://192.168.1.1", false).unwrap(), "http://192.168.1.1");
        assert_eq!(origin("[fd00::1]", false).unwrap(), "http://[fd00::1]");
        assert!(origin("192.168.1.1/cgi-bin/luci", true).is_err());
        assert!(origin("user@192.168.1.1", true).is_err());
        assert!(origin("", true).is_err());
    }
}
