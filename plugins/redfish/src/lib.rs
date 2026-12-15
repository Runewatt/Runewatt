//! Server management controllers (BMCs) over DMTF Redfish: power state and the power
//! buttons the BMC offers, health, temperatures, fans, power draw, the BMC's firmware and the
//! newest system event log entry. Vendor-neutral; written against a Supermicro BMC.
//!
//! BMCs are slow and have few session slots, so: one session per BMC, reused across
//! restarts and deleted at shutdown; a few requests per server per refresh; work split into
//! small steps across timer calls; a refresh skipped while the last one is still running; and
//! no login again after the BMC refuses the password (accounts lock after a few tries).
mod client;
mod model;
mod system;

use client::{Auth, Client, Fail, Res};
use model::{Reading, link, members, text};
use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::VecDeque;
use system::{Manager, Sys, real};

const DOMAIN: &str = "redfish";
const MAX_HOSTS: usize = 8;
const MAX_SYSTEMS: usize = 8;
const MAX_CHASSIS: usize = 4;
const MAX_FAN_GETS: usize = 16;
const MAX_MACS: usize = 4;
/// Servers, chassis and buttons are read again this often; readings every refresh.
const INVENTORY_MS: u64 = 6 * 3600 * 1000;
/// The event log is read at most this often.
const LOG_MS: u64 = 15 * 60 * 1000;
const MAX_BACKOFF_MS: u64 = 15 * 60 * 1000;
/// A timer call starts no new step after this long, so service calls aren't kept waiting.
const WORK_MS: u64 = 3_000;
/// Time for the requests of a timer call's first step, and of the ones after it.
const FIRST_STEP_MS: u64 = 20_000;
const LATER_STEP_MS: u64 = 12_000;
/// Time for a service call (the host waits 10 s).
const CALL_MS: u64 = 9_000;
/// Collection members inline, one level deep, where the service supports it.
const EXPAND: &str = "?$expand=.($levels=1)";

/// One BMC as entered: its own address, login and certificate.
#[derive(Deserialize, Default)]
struct BmcCfg {
    #[serde(default)]
    address: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    cert_sha256: String,
}

#[derive(Deserialize, Default)]
struct Cfg {
    #[serde(default)]
    bmcs: Vec<BmcCfg>,
    /// Settings from 0.1: addresses sharing one login and a fingerprint list. Used only while
    /// `bmcs` is empty; see [`logins`].
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    cert_sha256: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
    #[serde(default)]
    allow_forced_power: bool,
    #[serde(default = "yes")]
    event_log: bool,
}
fn default_poll() -> u64 {
    60
}
fn yes() -> bool {
    true
}

/// `host` or `host:port`, from what the user typed (a URL is fine too).
fn host_of(s: &str) -> Result<String> {
    let s = s.trim();
    let s = s.split_once("://").map_or(s, |(_, rest)| rest);
    let s = s.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    let bad = s.is_empty() || s.contains('@') || s.chars().any(|c| c.is_whitespace() || c.is_control());
    if bad || url::Url::parse(&format!("https://{s}/")).ok().and_then(|u| u.host_str().map(String::from)).is_none() {
        return Err(Error::invalid(format!("{s:?} is not a BMC address: enter its IP address or host name")));
    }
    Ok(s)
}

/// The IPv4 address in `host[:port]`, for joining the device with others at that address.
fn ip_of(host: &str) -> Option<String> {
    let h = host.rsplit_once(':').map_or(host, |(h, _)| h);
    h.parse::<std::net::Ipv4Addr>().ok().map(|ip| ip.to_string())
}

fn fingerprint(s: &str) -> Result<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | ' ' | '-')).collect::<String>().to_ascii_lowercase();
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::invalid(
            "A certificate fingerprint is the 64 hex digits of the certificate's SHA-256 (colons are fine)",
        ));
    }
    Ok(hex)
}

/// Certificate pins: one fingerprint for a single BMC, or `address=fingerprint` pairs.
fn pins(text: &str, hosts: &[String]) -> Result<Vec<Option<String>>> {
    let mut out = vec![None; hosts.len()];
    for part in text.split([',', ';', '\n']).map(str::trim).filter(|p| !p.is_empty()) {
        match part.split_once('=') {
            Some((h, fp)) => {
                let h = host_of(h)?;
                let i = hosts
                    .iter()
                    .position(|x| *x == h || x.rsplit_once(':').is_some_and(|(a, _)| a == h))
                    .ok_or_else(|| Error::invalid(format!("The fingerprint for {h} is for a BMC not in the list")))?;
                out[i] = Some(fingerprint(fp)?);
            }
            None if hosts.len() == 1 => out[0] = Some(fingerprint(part)?),
            None => invalid!("With several BMCs, enter each fingerprint as address=fingerprint"),
        }
    }
    Ok(out)
}

/// One BMC to connect to.
#[derive(Debug, PartialEq)]
struct Login {
    host: String,
    user: String,
    pass: String,
    pin: Option<String>,
}

/// The BMCs to connect to, each with its own login. Settings saved by 0.1 (a list of
/// addresses sharing one user and password, and `address=fingerprint` pins) become one
/// entry per address, as long as no BMC has been entered the new way.
fn logins(cfg: &Cfg) -> Result<Vec<Login>> {
    let entered: Vec<&BmcCfg> = cfg.bmcs.iter().filter(|b| !b.address.trim().is_empty()).collect();
    let mut out: Vec<Login> = vec![];
    if entered.is_empty() {
        let mut hosts: Vec<String> = vec![];
        for h in cfg.hosts.iter().filter(|h| !h.trim().is_empty()) {
            let h = host_of(h)?;
            if !hosts.contains(&h) {
                hosts.push(h);
            }
        }
        if hosts.is_empty() || cfg.username.trim().is_empty() || cfg.password.is_empty() {
            invalid!("not set up yet: add each BMC with its address, user name and password");
        }
        let pins = pins(&cfg.cert_sha256, &hosts)?;
        out = hosts
            .into_iter()
            .zip(pins)
            .map(|(host, pin)| Login { host, user: cfg.username.trim().into(), pass: cfg.password.clone(), pin })
            .collect();
    } else {
        for b in entered {
            let host = host_of(&b.address)?;
            if out.iter().any(|l| l.host == host) {
                invalid!("{host} is in the list twice");
            }
            if b.username.trim().is_empty() || b.password.is_empty() {
                invalid!("Enter the user name and password for {host}");
            }
            let pin = match b.cert_sha256.trim() {
                "" => None,
                fp => Some(fingerprint(fp)?),
            };
            out.push(Login { host, user: b.username.trim().into(), pass: b.password.clone(), pin });
        }
    }
    if out.len() > MAX_HOSTS {
        invalid!("At most {MAX_HOSTS} BMCs per plugin");
    }
    Ok(out)
}

struct Root {
    /// The service's UUID, else its address: the start of every unique ID.
    key: String,
    expand: bool,
    systems: String,
    chassis: String,
    managers: String,
    vendor: Option<String>,
    product: Option<String>,
    version: Option<String>,
}

fn parse_root(v: &Value, host: &str) -> Root {
    let uuid =
        text(v, "UUID").map(str::to_ascii_lowercase).filter(|u| u.chars().any(|c| c.is_ascii_hexdigit() && c != '0'));
    let expand = v.pointer("/ProtocolFeaturesSupported/ExpandQuery").is_some_and(|e| {
        e.get("NoLinks").and_then(Value::as_bool) == Some(true)
            && e.get("Levels").and_then(Value::as_bool) == Some(true)
    });
    let or = |key: &str, default: &str| link(v, key).unwrap_or_else(|| default.into());
    Root {
        key: uuid.map_or_else(|| model::slug(host), |u| model::slug(&u)),
        expand,
        systems: or("Systems", "/redfish/v1/Systems"),
        chassis: or("Chassis", "/redfish/v1/Chassis"),
        managers: or("Managers", "/redfish/v1/Managers"),
        vendor: real(text(v, "Vendor")),
        product: real(text(v, "Product")),
        version: text(v, "RedfishVersion").map(String::from),
    }
}

struct Chassis {
    path: String,
    /// The server whose readings these are.
    owner: usize,
    thermal: Option<String>,
    metrics: Option<String>,
    fans: Option<String>,
    power: Option<String>,
    env: Option<String>,
    temps: Vec<Reading>,
    fan_readings: Vec<Reading>,
    watts: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Connect,
    Systems,
    Chassis(usize),
    Manager,
    Extras(usize),
    Inventoried,
    State(usize),
    Thermal(usize),
    Power(usize),
    Log(usize),
    Synced,
}

impl Step {
    /// A failure here means the BMC is not usable; elsewhere only that reading is missing.
    fn critical(self) -> bool {
        matches!(self, Step::Connect | Step::Systems | Step::State(_))
    }
}

/// A BMC-held resource that may be missing or forbidden to this user: None then.
fn optional<T>(r: Res<T>) -> Res<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Fail::Other(m)) => {
            debug!("{m}");
            Ok(None)
        }
        Err(f) => Err(f),
    }
}

struct Bmc {
    client: Client,
    ip: Option<String>,
    root: Option<Root>,
    systems: Vec<Sys>,
    chassis: Vec<Chassis>,
    manager: Manager,
    queue: VecDeque<Step>,
    inventoried: Option<u64>,
    log_at: u64,
    fails: u32,
    retry_at: u64,
    /// The BMC refused the password: no login until the user tests the connection or
    /// changes the settings.
    auth_failed: bool,
    error: Option<String>,
    /// A refresh with every step done has finished since start.
    synced: bool,
    clean: bool,
}

impl Bmc {
    fn new(client: Client, ip: Option<String>) -> Self {
        Bmc {
            client,
            ip,
            root: None,
            systems: vec![],
            chassis: vec![],
            manager: Manager::default(),
            queue: VecDeque::new(),
            inventoried: None,
            log_at: 0,
            fails: 0,
            retry_at: 0,
            auth_failed: false,
            error: None,
            synced: false,
            clean: true,
        }
    }

    fn plan(&mut self, now: u64, event_log: bool) {
        self.clean = true;
        if self.root.is_none() || self.inventoried.is_none_or(|t| now.saturating_sub(t) >= INVENTORY_MS) {
            self.queue.extend([Step::Connect, Step::Systems]);
        } else {
            self.readings(now, event_log);
        }
    }

    fn readings(&mut self, now: u64, event_log: bool) {
        self.queue.extend((0..self.systems.len()).map(Step::State));
        for (i, c) in self.chassis.iter().enumerate() {
            if c.thermal.is_some() || c.metrics.is_some() || c.fans.is_some() {
                self.queue.push_back(Step::Thermal(i));
            }
            if c.power.is_some() || c.env.is_some() {
                self.queue.push_back(Step::Power(i));
            }
        }
        if event_log && now >= self.log_at {
            self.log_at = now + LOG_MS;
            let logs = self.systems.iter().enumerate().filter(|(_, s)| s.log_entries.is_some());
            self.queue.extend(logs.map(|(i, _)| Step::Log(i)).collect::<Vec<_>>());
        }
        self.queue.push_back(Step::Synced);
    }

    fn backoff(&mut self, now: u64, poll_ms: u64) {
        self.fails += 1;
        let factor = (1u64 << (self.fails - 1).min(5)) - 1;
        self.retry_at = now + (poll_ms * factor).min(MAX_BACKOFF_MS);
    }

    fn root(&self) -> Res<&Root> {
        self.root.as_ref().ok_or_else(|| Fail::Other(format!("{} is not connected yet", self.client.host)))
    }

    /// A collection's members, inline where the service expands them. A BMC that says it
    /// expands but then refuses `$expand`, or answers it without expanding (after a redirect
    /// that drops the query, say), is read without it from then on (until the next
    /// inventory), one member at a time.
    fn collection(&mut self, path: &str, cap: usize) -> Res<Vec<Value>> {
        let mut listed = None;
        if self.root.as_ref().is_some_and(|r| r.expand) {
            let why = match self.client.get(&format!("{path}{EXPAND}")) {
                Ok(v) => match model::expanded(&v) {
                    Some(m) => return Ok(m.into_iter().take(cap).collect()),
                    None => {
                        listed = Some(v);
                        format!("{} did not expand {path}", self.client.host)
                    }
                },
                Err(Fail::Other(m)) => m,
                Err(f) => return Err(f),
            };
            debug!("{why}; reading collections without $expand");
            if let Some(r) = &mut self.root {
                r.expand = false;
            }
        }
        let v = match listed {
            Some(v) => v,
            None => self.client.get(path)?,
        };
        members(&v).into_iter().take(cap).map(|p| self.client.get(&p)).collect()
    }

    /// The service root, then a login if there is none.
    fn connect(&mut self) -> Res<()> {
        let v = self.client.get_open("/redfish/v1/")?;
        if v.get("RedfishVersion").is_none() && v.get("Systems").is_none() {
            return Err(Fail::Other(format!("{} does not answer like a Redfish service", self.client.host)));
        }
        let root = parse_root(&v, &self.client.host);
        self.client.sessions = v
            .pointer("/Links/Sessions/@odata.id")
            .and_then(Value::as_str)
            .and_then(client::local_path)
            .unwrap_or_else(|| "/redfish/v1/SessionService/Sessions".into());
        self.client.check = root.systems.clone();
        self.root = Some(root);
        if self.client.auth == Auth::None {
            self.client.login()?;
        }
        Ok(())
    }

    fn read_systems(&mut self) -> Res<()> {
        let (systems_path, key) = {
            let r = self.root()?;
            (r.systems.clone(), r.key.clone())
        };
        let list = self.collection(&systems_path, MAX_SYSTEMS)?;
        let host = self.client.host.clone();
        let many = list.len() > 1;
        for v in &list {
            let Some(path) = v.get("@odata.id").and_then(Value::as_str).and_then(client::local_path) else { continue };
            let id = text(v, "Id").map(String::from).unwrap_or_else(|| path.rsplit('/').next().unwrap_or("1").into());
            let manufacturer = real(text(v, "Manufacturer"));
            let model = real(text(v, "Model"));
            let mut name = real(text(v, "HostName"))
                .or_else(|| {
                    let n = [manufacturer.as_deref(), model.as_deref()].into_iter().flatten().collect::<Vec<_>>();
                    (!n.is_empty()).then(|| n.join(" "))
                })
                .unwrap_or_else(|| format!("Server at {host}"));
            if many {
                name = format!("{name} ({id})");
            }
            let chassis: Vec<String> = v
                .pointer("/Links/Chassis")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|c| c.get("@odata.id")?.as_str()).filter_map(client::local_path).collect())
                .unwrap_or_default();
            let i = match self.systems.iter().position(|s| s.path == path) {
                Some(i) => i,
                None => {
                    self.systems.push(Sys {
                        path: path.clone(),
                        key: format!("{key}_{}", model::slug(&id)),
                        name: String::new(),
                        manufacturer: None,
                        model: None,
                        serial: None,
                        bios: None,
                        macs: vec![],
                        chassis: vec![],
                        power_state: None,
                        reset: None,
                        log_entries: None,
                        nics: None,
                        logs: None,
                        ents: Default::default(),
                    });
                    self.systems.len() - 1
                }
            };
            let s = &mut self.systems[i];
            s.name = name;
            s.manufacturer = manufacturer;
            s.model = model;
            s.serial = real(text(v, "SerialNumber"));
            s.bios = real(text(v, "BiosVersion"));
            s.chassis = chassis.into_iter().take(MAX_CHASSIS).collect();
            s.power_state = text(v, "PowerState").map(String::from);
            s.reset = model::reset_action(v);
            s.nics = link(v, "EthernetInterfaces");
            s.logs = link(v, "LogServices");
        }
        let n = self.systems.len();
        self.queue.extend((0..n).map(Step::Chassis));
        self.queue.push_back(Step::Manager);
        self.queue.extend((0..n).map(Step::Extras));
        self.queue.push_back(Step::Inventoried);
        Ok(())
    }

    fn read_chassis(&mut self, i: usize) -> Res<()> {
        let mut paths = self.systems[i].chassis.clone();
        if paths.is_empty() && self.systems.len() == 1 {
            let all = self.root()?.chassis.clone();
            paths = members(&self.client.get(&all)?).into_iter().take(MAX_CHASSIS).collect();
        }
        for path in paths {
            if self.chassis.iter().any(|c| c.path == path) {
                continue;
            }
            let v = self.client.get(&path)?;
            let mut c = Chassis {
                path,
                owner: i,
                thermal: link(&v, "Thermal"),
                metrics: None,
                fans: None,
                power: link(&v, "Power"),
                env: link(&v, "EnvironmentMetrics"),
                temps: vec![],
                fan_readings: vec![],
                watts: None,
            };
            if c.thermal.is_none()
                && let Some(ts) = link(&v, "ThermalSubsystem")
                && let Some(t) = optional(self.client.get(&ts))?
            {
                c.metrics = link(&t, "ThermalMetrics");
                c.fans = link(&t, "Fans");
            }
            let s = &mut self.systems[i];
            s.serial = s.serial.take().or_else(|| real(text(&v, "SerialNumber")));
            s.manufacturer = s.manufacturer.take().or_else(|| real(text(&v, "Manufacturer")));
            s.model = s.model.take().or_else(|| real(text(&v, "Model")));
            self.chassis.push(c);
        }
        Ok(())
    }

    fn read_manager(&mut self) -> Res<()> {
        let (path, vendor, version) = {
            let r = self.root()?;
            (r.managers.clone(), r.vendor.clone().or_else(|| r.product.clone()), r.version.clone())
        };
        let list = self.collection(&path, 2)?;
        let m = list.iter().find(|m| text(m, "ManagerType") == Some("BMC")).or(list.first());
        self.manager = Manager {
            firmware: m.and_then(|m| text(m, "FirmwareVersion")).map(String::from),
            model: m.and_then(|m| real(text(m, "Model"))),
            name: m.and_then(|m| text(m, "Name")).map(String::from),
            vendor,
            redfish_version: version,
        };
        Ok(())
    }

    /// Reset types from the action's ActionInfo, the host's network MACs and the event log.
    fn read_extras(&mut self, i: usize, event_log: bool) -> Res<()> {
        if let Some(r) = &self.systems[i].reset
            && r.allowed.is_none()
            && let Some(info) = r.info.clone()
            && let Some(v) = optional(self.client.get(&info))?
            && let Some(r) = &mut self.systems[i].reset
        {
            r.allowed = model::action_info_reset_types(&v);
        }
        if let Some(nics) = self.systems[i].nics.clone()
            && let Some(list) = optional(self.collection(&nics, MAX_MACS * 2))?
        {
            let mut macs: Vec<String> = list
                .iter()
                .filter_map(|n| text(n, "MACAddress").or_else(|| text(n, "PermanentMACAddress")).and_then(model::mac))
                .collect();
            macs.dedup();
            self.systems[i].macs = macs.into_iter().take(MAX_MACS).collect();
        }
        if event_log
            && let Some(logs) = self.systems[i].logs.clone()
            && let Some(list) = optional(self.collection(&logs, 8))?
        {
            self.systems[i].log_entries = model::event_log_entries(&list);
        }
        Ok(())
    }

    fn device(&self, i: usize) -> DeviceInfo {
        self.systems[i].device(self.ip.as_deref())
    }

    fn read_state(&mut self, i: usize) -> Res<()> {
        let v = self.client.get(&self.systems[i].path.clone())?;
        let dev = self.device(i);
        self.systems[i].set_state(&v, &dev).map_err(|e| Fail::Other(e.to_string()))?;
        if i == 0 {
            let m = self.manager.clone();
            self.systems[0].set_firmware(&m, &dev).map_err(|e| Fail::Other(e.to_string()))?;
        }
        Ok(())
    }

    fn read_thermal(&mut self, ci: usize) -> Res<()> {
        let (thermal, metrics, fans) = {
            let c = &self.chassis[ci];
            (c.thermal.clone(), c.metrics.clone(), c.fans.clone())
        };
        let (temps, fan_readings) = match thermal {
            Some(t) => {
                let v = self.client.get(&t)?;
                (model::thermal_temperatures(&v), model::thermal_fans(&v))
            }
            None => {
                let temps = match metrics {
                    Some(m) => model::metrics_temperatures(&self.client.get(&m)?),
                    None => vec![],
                };
                let fans = match fans {
                    Some(f) => self.collection(&f, MAX_FAN_GETS)?.iter().filter_map(model::subsystem_fan).collect(),
                    None => vec![],
                };
                (temps, fans)
            }
        };
        self.chassis[ci].temps = temps;
        self.chassis[ci].fan_readings = fan_readings;
        let owner = self.chassis[ci].owner;
        let mine = self.chassis.iter().filter(|c| c.owner == owner);
        let temps: Vec<Reading> = mine.clone().flat_map(|c| c.temps.iter().cloned()).collect();
        let fans: Vec<Reading> = mine.flat_map(|c| c.fan_readings.iter().cloned()).collect();
        let dev = self.device(owner);
        self.systems[owner].set_thermal(&temps, &fans, &dev).map_err(|e| Fail::Other(e.to_string()))
    }

    fn read_power(&mut self, ci: usize) -> Res<()> {
        let (power, env) = (self.chassis[ci].power.clone(), self.chassis[ci].env.clone());
        self.chassis[ci].watts = match (power, env) {
            (Some(p), _) => model::power_watts(&self.client.get(&p)?),
            (None, Some(e)) => model::environment_watts(&self.client.get(&e)?),
            (None, None) => None,
        };
        let owner = self.chassis[ci].owner;
        let watts = self.chassis.iter().filter(|c| c.owner == owner).find_map(|c| c.watts);
        let dev = self.device(owner);
        self.systems[owner].set_watts(watts, &dev).map_err(|e| Fail::Other(e.to_string()))
    }

    fn read_log(&mut self, i: usize) -> Res<()> {
        let Some(entries) = self.systems[i].log_entries.clone() else { return Ok(()) };
        let list = self.client.get(&entries)?;
        let mut newest: Option<Value> = None;
        for path in model::newest_candidates(&list) {
            let e = self.client.get(&path)?;
            newest = Some(match newest {
                Some(n) => model::newer(&n, &e).clone(),
                None => e,
            });
        }
        let dev = self.device(i);
        self.systems[i].set_event(newest.as_ref(), &dev).map_err(|e| Fail::Other(e.to_string()))
    }

    fn inventoried(&mut self, now: u64, cfg: &Cfg) -> Res<()> {
        self.inventoried = Some(now);
        for i in 0..self.systems.len() {
            let dev = self.device(i);
            self.systems[i].set_buttons(cfg.allow_forced_power, &dev).map_err(|e| Fail::Other(e.to_string()))?;
        }
        self.readings(now, cfg.event_log);
        Ok(())
    }

    fn unavailable(&mut self) {
        for s in &mut self.systems {
            let _ = s.unavailable();
        }
    }

    fn state(&self) -> &'static str {
        if self.auth_failed {
            "needs_setup"
        } else if self.error.is_some() {
            "unavailable"
        } else if self.inventoried.is_some() {
            "connected"
        } else {
            "connecting"
        }
    }
}

struct Redfish {
    cfg: Cfg,
    bmcs: Vec<Bmc>,
    status: Entity,
    reconciled: bool,
    /// BMCs to read again shortly after a button press.
    soon: Vec<usize>,
}

impl Redfish {
    fn run(&mut self, i: usize, step: Step, deadline_ms: u64) -> Result<()> {
        let now = timers::now_ms();
        let b = &mut self.bmcs[i];
        b.client.deadline_ms = deadline_ms;
        let r = match step {
            Step::Connect => b.connect(),
            Step::Systems => b.read_systems(),
            Step::Chassis(s) => b.read_chassis(s),
            Step::Manager => b.read_manager(),
            Step::Extras(s) => b.read_extras(s, self.cfg.event_log),
            Step::Inventoried => b.inventoried(now, &self.cfg),
            Step::State(s) => b.read_state(s),
            Step::Thermal(c) => b.read_thermal(c),
            Step::Power(c) => b.read_power(c),
            Step::Log(s) => b.read_log(s),
            Step::Synced => {
                b.synced |= b.clean;
                Ok(())
            }
        };
        match r {
            Ok(()) => {
                if matches!(step, Step::State(_) | Step::Connect) {
                    b.fails = 0;
                    b.error = None;
                }
            }
            Err(Fail::Later(m)) => {
                debug!("{m}");
                b.queue.push_front(step);
            }
            Err(Fail::Auth(m)) => {
                warn!("{m}");
                b.auth_failed = true;
                b.client.forget();
                b.queue.clear();
                b.error = Some(m);
                b.unavailable();
            }
            // A slow or failed extra (network ports, the event log) leaves that part out: the
            // next state read, which is critical, says whether the BMC itself is down.
            Err(Fail::Other(m) | Fail::Down(m)) if !step.critical() => {
                warn!("{m}");
                b.clean = false;
            }
            Err(Fail::Busy(m)) => {
                warn!("{m}");
                b.queue.clear();
                b.backoff(now, self.cfg.poll_seconds * 1000);
                b.error = Some(m);
            }
            Err(Fail::Down(m) | Fail::Other(m)) => {
                warn!("{m}");
                b.queue.clear();
                b.backoff(now, self.cfg.poll_seconds * 1000);
                b.error = Some(m);
                b.log_at = 0;
                b.unavailable();
            }
        }
        if !self.reconciled && self.bmcs.iter().all(|b| b.synced) {
            self.reconciled = true;
            let mut keep = vec![self.status.id.clone()];
            keep.extend(self.bmcs.iter().flat_map(|b| b.systems.iter().flat_map(Sys::ids)));
            runewatt_plugin_sdk::inventory::reconcile(&keep)?;
        }
        Ok(())
    }

    /// Steps from every BMC's queue, in turn, for a few seconds.
    fn work(&mut self) -> Result<()> {
        let start = timers::now_ms();
        let mut first = true;
        'outer: loop {
            let mut ran = false;
            for i in 0..self.bmcs.len() {
                if !first && timers::now_ms().saturating_sub(start) >= WORK_MS {
                    break 'outer;
                }
                let Some(step) = self.bmcs[i].queue.pop_front() else { continue };
                let deadline = start + if first { FIRST_STEP_MS } else { LATER_STEP_MS };
                first = false;
                ran = true;
                self.run(i, step, deadline)?;
            }
            if !ran {
                break;
            }
        }
        if self.bmcs.iter().any(|b| !b.queue.is_empty()) {
            timers::after("work", Duration::from_millis(500))?;
        }
        self.publish()
    }

    fn poll(&mut self) -> Result<()> {
        let now = timers::now_ms();
        for b in &mut self.bmcs {
            // Still busy with the last refresh: this one is skipped, not stacked.
            if b.auth_failed || now < b.retry_at || !b.queue.is_empty() {
                continue;
            }
            b.plan(now, self.cfg.event_log);
        }
        self.work()
    }

    fn publish(&mut self) -> Result<()> {
        let rank = |s: &str| match s {
            "needs_setup" => 3,
            "unavailable" => 2,
            "connecting" => 1,
            _ => 0,
        };
        let mut state = "connected";
        let mut error: Option<String> = None;
        let mut hosts = serde_json::Map::new();
        for b in &self.bmcs {
            let s = b.state();
            if rank(s) > rank(state) {
                state = s;
            }
            if error.is_none() {
                error = b.error.clone();
            }
            let root = b.root.as_ref();
            hosts.insert(
                b.client.host.clone(),
                json!({
                    "state": s,
                    "error": b.error,
                    "login": b.client.auth_kind(),
                    "vendor": root.and_then(|r| r.vendor.clone()),
                    "redfish_version": root.and_then(|r| r.version.clone()),
                    "servers": b.systems.len(),
                }),
            );
        }
        let mut attrs = json!({ "hosts": hosts });
        if let Some(e) = error {
            attrs["error"] = json!(e);
        }
        self.status.set(state, attrs)?;
        Ok(())
    }

    /// Service root, login and the list of servers on every BMC: a real check, quick
    /// enough for a service call. Logs in again even after a refused password.
    fn test(&mut self) -> Result<Value> {
        let start = timers::now_ms();
        let n = self.bmcs.len() as u64;
        let mut out = vec![];
        for (k, b) in self.bmcs.iter_mut().enumerate() {
            let left = (start + CALL_MS).saturating_sub(timers::now_ms());
            b.client.deadline_ms = timers::now_ms() + left / (n - k as u64);
            b.auth_failed = false;
            let r = b.connect().and_then(|()| {
                let path = b.root()?.systems.clone();
                Ok(members(&b.client.get(&path)?).len())
            });
            let host = b.client.host.clone();
            match r {
                Ok(servers) => {
                    b.error = None;
                    b.fails = 0;
                    b.retry_at = 0;
                    b.queue.clear();
                    b.clean = true;
                    b.queue.push_back(Step::Systems);
                    let root = b.root.as_ref();
                    out.push(json!({
                        "host": host, "ok": true, "servers": servers, "login": b.client.auth_kind(),
                        "vendor": root.and_then(|r| r.vendor.clone()),
                        "redfish_version": root.and_then(|r| r.version.clone()),
                    }));
                }
                Err(f) => {
                    if matches!(f, Fail::Auth(_)) {
                        b.auth_failed = true;
                        b.client.forget();
                    }
                    b.error = Some(f.text().to_string());
                    out.push(json!({ "host": host, "ok": false, "error": f.text() }));
                }
            }
        }
        self.publish()?;
        timers::after("work", Duration::from_secs(1))?;
        Ok(json!({ "hosts": out }))
    }

    fn press(&mut self, entity_id: &str) -> Result<()> {
        let found = self.bmcs.iter().enumerate().find_map(|(bi, b)| {
            b.systems
                .iter()
                .enumerate()
                .find_map(|(si, s)| s.ents.buttons.iter().position(|x| x.entity.id == entity_id).map(|k| (bi, si, k)))
        });
        let (bi, si, k) = found.ok_or_else(|| Error::invalid("Select one of this plugin's server power buttons"))?;
        let b = &mut self.bmcs[bi];
        if b.auth_failed {
            return Err(Error::unavailable(format!(
                "{} refused the user name or password; fix them and test the connection first",
                b.client.host
            )));
        }
        let s = &b.systems[si];
        let button = &s.ents.buttons[k];
        let (kind, reset_type) = (button.kind, button.reset_type);
        if kind.forced() && !self.cfg.allow_forced_power {
            return Err(Error::invalid("Forced power controls are turned off in this plugin's settings"));
        }
        let reset = s.reset.as_ref().ok_or_else(|| Error::unsupported("This server has no reset action"))?;
        if reset.allowed.as_ref().is_some_and(|a| !a.iter().any(|t| t == reset_type)) {
            return Err(Error::unsupported(format!("The BMC does not offer {reset_type} for this server")));
        }
        if !kind.applies(s.power_state.as_deref()) {
            return Err(Error::invalid(kind.refusal(s.power_state.as_deref())));
        }
        let target = reset.target.clone();
        b.client.deadline_ms = timers::now_ms() + CALL_MS;
        // Sent once. A request that timed out may still have reached the BMC, so it is
        // never repeated; only a 401, which the BMC refused before acting, is sent again
        // after logging in.
        match b.client.post(&target, &json!({ "ResetType": reset_type })) {
            Ok(_) => info!("{}: {reset_type} sent to {}", b.client.host, b.systems[si].name),
            Err(f) => {
                if matches!(f, Fail::Auth(_)) {
                    b.auth_failed = true;
                    b.client.forget();
                    b.error = Some(f.text().to_string());
                    self.publish()?;
                }
                let hint = if matches!(f, Fail::Down(_)) {
                    "; it may or may not have acted, so check the server before pressing again"
                } else {
                    ""
                };
                return Err(Error::unavailable(format!("{}{hint}", f.text())));
            }
        }
        if !self.soon.contains(&bi) {
            self.soon.push(bi);
        }
        timers::after("soon", Duration::from_secs(10))?;
        Ok(())
    }
}

impl Plugin for Redfish {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let logins = logins(&cfg)?;
        if !(30..=3600).contains(&cfg.poll_seconds) {
            invalid!("The refresh interval is 30 to 3600 seconds");
        }
        ServiceDef::new(DOMAIN, "test_connection")
            .name("Test connection")
            .description("Read each BMC's service root, log in and list its servers. Changes nothing on the servers.")
            .response(ResponseSupport::Optional)
            .register()?;
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
            "connecting",
            json!({}),
        )?;
        let now = timers::now_ms();
        let bmcs = logins
            .into_iter()
            .map(|l| {
                let trust = l.pin.map_or(Trust::TrustOnFirstUse, Trust::CertSha256);
                let mut b = Bmc::new(Client::new(&l.host, trust, &l.user, &l.pass), ip_of(&l.host));
                b.plan(now, cfg.event_log);
                b
            })
            .collect();
        timers::after("work", Duration::from_secs(1))?;
        timers::every("poll", Duration::from_secs(cfg.poll_seconds))?;
        Ok(Redfish { cfg, bmcs, status, reconciled: false, soon: vec![] })
    }

    fn shutdown(&mut self) {
        for b in &mut self.bmcs {
            b.client.logout();
        }
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "poll" => self.poll(),
            "soon" => {
                for bi in std::mem::take(&mut self.soon) {
                    let b = &mut self.bmcs[bi];
                    for i in (0..b.systems.len()).rev() {
                        b.queue.push_front(Step::State(i));
                    }
                }
                self.work()
            }
            _ => self.work(),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is(DOMAIN, "test_connection") {
            return self.test().map(Some);
        }
        if !call.is("button", "press") {
            return Err(call.unsupported());
        }
        if call.entity_ids.len() != 1 {
            return Err(Error::invalid("Press one server power button at a time"));
        }
        self.press(&call.entity_ids[0].clone()).map(|()| None)
    }
}

export_plugin!(Redfish);

#[cfg(test)]
mod tests {
    use super::*;

    const FP: &str = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";

    fn cfg(v: Value) -> Cfg {
        serde_json::from_value(v).unwrap()
    }

    fn login(host: &str, user: &str, pass: &str, pin: Option<&str>) -> Login {
        Login { host: host.into(), user: user.into(), pass: pass.into(), pin: pin.map(String::from) }
    }

    #[test]
    fn each_bmc_has_its_own_login_and_pin() {
        let c = cfg(json!({"bmcs": [
            {"address": "https://192.168.0.127/", "username": " ADMIN ", "password": "one"},
            {"address": "bmc2.lan:8443", "username": "operator", "password": "two", "cert_sha256": FP},
            {"address": "  ", "username": "", "password": ""}
        ]}));
        let fp = "abcdef0123456789".repeat(4);
        assert_eq!(
            logins(&c).unwrap(),
            vec![login("192.168.0.127", "ADMIN", "one", None), login("bmc2.lan:8443", "operator", "two", Some(&fp))]
        );
    }

    #[test]
    fn entries_need_a_login_and_a_unique_address() {
        let missing = cfg(json!({"bmcs": [{"address": "10.0.0.2", "username": "ADMIN"}]}));
        assert!(logins(&missing).unwrap_err().to_string().contains("10.0.0.2"));
        let twice = cfg(json!({"bmcs": [
            {"address": "10.0.0.2", "username": "a", "password": "x"},
            {"address": "https://10.0.0.2", "username": "b", "password": "y"}
        ]}));
        assert!(logins(&twice).unwrap_err().to_string().contains("twice"));
        let bad_pin =
            cfg(json!({"bmcs": [{"address": "10.0.0.2", "username": "a", "password": "x", "cert_sha256": "abc"}]}));
        assert!(logins(&bad_pin).is_err());
        assert!(logins(&cfg(json!({}))).unwrap_err().to_string().contains("not set up yet"));
    }

    #[test]
    fn older_settings_become_one_entry_per_address() {
        let fp = "abcdef0123456789".repeat(4);
        let old = cfg(json!({
            "hosts": ["10.0.0.2", "10.0.0.3:8443", "10.0.0.2"],
            "username": "ADMIN", "password": "shared",
            "cert_sha256": format!("10.0.0.3={FP}")
        }));
        assert_eq!(
            logins(&old).unwrap(),
            vec![login("10.0.0.2", "ADMIN", "shared", None), login("10.0.0.3:8443", "ADMIN", "shared", Some(&fp))]
        );
        // Entered BMCs win over the older settings.
        let both = cfg(json!({
            "hosts": ["10.0.0.2"], "username": "ADMIN", "password": "shared",
            "bmcs": [{"address": "10.0.0.9", "username": "ops", "password": "own"}]
        }));
        assert_eq!(logins(&both).unwrap(), vec![login("10.0.0.9", "ops", "own", None)]);
        let no_password = cfg(json!({"hosts": ["10.0.0.2"], "username": "ADMIN"}));
        assert!(logins(&no_password).is_err());
    }

    #[test]
    fn addresses_are_hosts_with_an_optional_port() {
        assert_eq!(host_of(" HTTPS://BMC.lan:8443/redfish/v1 ").unwrap(), "bmc.lan:8443");
        assert!(host_of("admin@10.0.0.2").is_err());
        assert!(host_of("").is_err());
        assert_eq!(ip_of("10.0.0.2:8443").as_deref(), Some("10.0.0.2"));
        assert_eq!(ip_of("bmc.lan"), None);
    }
}
