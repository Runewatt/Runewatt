//! TP-Link Kasa and Tapo plugs, switches, power strips and bulbs over their local protocols.
//!
//! Finding them: two broadcasts, the IOT `get_sysinfo` on UDP 9999 (older Kasa devices answer
//! with everything about themselves) and the 16-byte discovery query on UDP 20002 (Tapo, and
//! newer Kasa firmware, answer with their model and which handshake they speak). Addresses
//! typed into `hosts` are asked directly too. Broadcasts are rationed, so the whole network is
//! asked at start, on `kasa.discover` and every ten minutes.
//!
//! Talking to them (`link`): IOT devices take framed JSON on TCP 9999; KLAP devices take
//! encrypted JSON over HTTP after a handshake keyed by the TP-Link account they were set up
//! with (`email`/`password`), or a factory default when they were set up without one.
//!
//! Entities (`model`): a `switch` for a plug or switch, one per outlet of a power strip; a
//! `light` for a dimmer, bulb or light strip; power and energy `sensor`s for those that meter
//! it. Devices don't push changes, so they're polled.

mod link;
mod model;

use link::{Account, Link, NEEDS_ACCOUNT};
use model::{Change, Snapshot};
use runewatt_kasa::{self as kasa, Found, Transport};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

const ANSWER: Duration = Duration::from_millis(1500);
/// How often the whole network is asked (ms): two broadcasts of the six a minute allowed.
const BROADCAST_EVERY: u64 = 10 * 60_000;
/// The least time between two rounds, even when asked to look (ms).
const BROADCAST_GAP: u64 = 60_000;
/// Polls in a row a device can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// The most devices kept.
const MAX_DEVICES: usize = 128;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    15
}

/// A sensor a metering device has.
#[derive(Clone, Copy, PartialEq)]
enum Meter {
    Power,
    Total,
    Today,
    Volts,
    Amps,
}

impl Meter {
    const ALL: [Meter; 5] = [Meter::Power, Meter::Total, Meter::Today, Meter::Volts, Meter::Amps];
    /// Unique-id suffix, name, device class, unit, state class, decimals.
    fn spec(self) -> (&'static str, &'static str, &'static str, &'static str, &'static str, usize) {
        match self {
            Meter::Power => ("power", "power", "power", "W", "measurement", 1),
            Meter::Total => ("energy", "energy", "energy", "kWh", "total_increasing", 3),
            Meter::Today => ("energy_today", "energy today", "energy", "kWh", "total_increasing", 3),
            Meter::Volts => ("voltage", "voltage", "voltage", "V", "measurement", 1),
            Meter::Amps => ("current", "current", "current", "A", "measurement", 2),
        }
    }
    fn read(self, e: &model::Energy) -> Option<f64> {
        match self {
            Meter::Power => e.watts,
            Meter::Total => e.total_kwh,
            Meter::Today => e.today_kwh,
            Meter::Volts => e.volts,
            Meter::Amps => e.amps,
        }
    }
}

struct Device {
    link: Link,
    smart: bool,
    snap: Snapshot,
    /// One per outlet of the snapshot, in order.
    outlets: Vec<Entity>,
    sensors: Vec<(Meter, Entity)>,
    misses: u32,
}

struct Kasa {
    sock: UdpSocket,
    cfg: Cfg,
    account: Account,
    /// By MAC address (without colons), else device id.
    devices: BTreeMap<String, Device>,
    /// Devices that answered but can't be used yet, and why: host -> (model, reason).
    stuck: BTreeMap<String, (String, String)>,
    last_broadcast: Option<u64>,
}

fn key_of(f: &Found, host: &str) -> String {
    let raw = f.mac.clone().or_else(|| f.device_id.clone()).unwrap_or_else(|| host.to_string());
    raw.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).take(48).collect()
}

/// Read a device's state: one request for IOT, one or two for SMART.
fn read(link: &mut Link, smart: bool, meters: bool, account: &Account) -> Result<Snapshot> {
    if smart {
        let info = link.smart(&model::smart_request("get_device_info", None), account)?;
        let energy =
            if meters { link.smart(&model::smart_request("get_energy_usage", None), account).ok() } else { None };
        let mut s = model::smart(&info, energy.as_ref()).ok_or_else(|| Error::msg("its answer had no model"))?;
        s.meters = meters;
        Ok(s)
    } else {
        let v = link.ask(&model::iot_poll(meters), account)?;
        let info = v
            .get("system")
            .and_then(|s| s.get("get_sysinfo"))
            .ok_or_else(|| Error::msg("its answer had no sysinfo"))?;
        model::iot(info, Some(&v)).ok_or_else(|| Error::msg("its answer had no model"))
    }
}

/// A nested `err_code` other than 0 in an IOT answer.
fn iot_error(v: &Value) -> Option<i64> {
    match v {
        Value::Object(m) => m.iter().find_map(|(k, v)| match (k.as_str(), v.as_i64()) {
            ("err_code", Some(c)) if c != 0 => Some(c),
            _ => iot_error(v),
        }),
        _ => None,
    }
}

fn fmt(v: f64, decimals: usize) -> String {
    format!("{v:.decimals$}")
}

fn outlet_state(o: &model::Outlet) -> (&'static str, Value) {
    let state = if o.on { "on" } else { "off" };
    match o.light {
        Some((caps, l)) => (state, model::light_attrs(caps, &l, o.on)),
        None => (state, json!({})),
    }
}

impl Kasa {
    /// Ask the network (when it's time to) and the typed addresses who's there.
    fn look(&mut self, soon: bool) -> Vec<(String, Found)> {
        let now = timers::now_ms();
        let wait = if soon { BROADCAST_GAP } else { BROADCAST_EVERY };
        let broadcast = self.cfg.discover && self.last_broadcast.is_none_or(|t| now.saturating_sub(t) >= wait);
        if broadcast {
            self.last_broadcast = Some(now);
        }
        let iot = kasa::xor_encrypt(kasa::SYSINFO.as_bytes());
        let packets: [(&[u8], u16); 2] = [(&iot, kasa::IOT_PORT), (&kasa::DISCOVERY_QUERY, kasa::DISCOVERY_PORT)];
        for (data, port) in packets {
            if broadcast && let Err(e) = self.sock.broadcast(port, data) {
                warn!("couldn't ask on port {port}: {e}");
            }
            for h in self.cfg.hosts.iter().map(|h| h.trim()).filter(|h| !h.is_empty()) {
                let _ = self.sock.send_to(h, port, data);
            }
        }
        let mut out: Vec<(String, Found)> = vec![];
        for d in self.sock.collect(ANSWER, 16 * 1024) {
            if d.address.parse::<Ipv4Addr>().is_err() {
                continue;
            }
            let found = match d.port {
                kasa::IOT_PORT => kasa::parse_iot_answer(&d.data),
                kasa::DISCOVERY_PORT => kasa::parse_discovery_answer(&d.data),
                _ => None,
            };
            let Some(f) = found else { continue };
            // A newer device answers both; its KLAP answer says how to talk to it.
            match out.iter_mut().find(|(h, _)| *h == d.address) {
                Some(slot) if !matches!(f.transport, Transport::Xor) => slot.1 = f,
                Some(_) => {}
                None => out.push((d.address, f)),
            }
        }
        out
    }

    fn scan(&mut self, soon: bool) {
        for (host, f) in self.look(soon) {
            let key = key_of(&f, &host);
            if let Some(d) = self.devices.get_mut(&key) {
                if d.link.host != host || d.link.transport != f.transport {
                    info!("{} moved to {host}", d.snap.name);
                    d.link = Link::new(&host, f.transport);
                }
                continue;
            }
            if self.devices.len() >= MAX_DEVICES {
                continue;
            }
            match self.add(&key, &host, &f) {
                Ok(()) => {
                    self.stuck.remove(&host);
                }
                Err(e) => {
                    let why = e.to_string();
                    if self.stuck.get(&host).is_none_or(|(_, w)| *w != why) {
                        warn!("{} at {host}: {why}", f.model);
                    }
                    self.stuck.insert(host, (f.model.clone(), why));
                }
            }
        }
    }

    fn add(&mut self, key: &str, host: &str, f: &Found) -> Result<()> {
        let mut link = Link::new(host, f.transport.clone());
        let snap = if f.smart {
            // Whether it meters: ask once.
            let meters = link.smart(&model::smart_request("get_energy_usage", None), &self.account).is_ok();
            read(&mut link, true, meters, &self.account)?
        } else {
            let first = read(&mut link, false, false, &self.account)?;
            if first.meters { read(&mut link, false, true, &self.account)? } else { first }
        };
        let mut info = DeviceInfo::new(format!("kasa:{key}"), &snap.name)
            .manufacturer("TP-Link")
            .model(model::bare_model(&snap.model));
        if let Some(m) = &f.mac {
            info = info.mac(m);
        }
        if let Some(fw) = &snap.firmware {
            info = info.sw_version(fw);
        }
        let mut outlets = vec![];
        for o in &snap.outlets {
            let uid = if o.child.is_empty() {
                key.to_string()
            } else {
                format!("{key}_{}", &o.child[o.child.len().saturating_sub(2)..])
            };
            let domain = if o.light.is_some() { "light" } else { "switch" };
            let (state, attrs) = outlet_state(o);
            let mut desc = EntityDescription::new(domain, uid).name(&o.name).device(&info);
            if domain == "switch" {
                desc = desc.device_class("outlet");
            }
            outlets.push(Entity::register(desc, state, attrs)?);
        }
        let mut sensors = vec![];
        if let Some(e) = snap.energy.filter(|_| snap.meters) {
            for m in Meter::ALL {
                let Some(v) = m.read(&e) else { continue };
                let (suffix, label, class, unit, sc, dp) = m.spec();
                let mut desc = EntityDescription::new("sensor", format!("{key}_{suffix}"))
                    .name(format!("{} {label}", snap.name))
                    .device(&info)
                    .device_class(class)
                    .unit(unit)
                    .state_class(sc);
                if matches!(m, Meter::Volts | Meter::Amps) {
                    desc = desc.entity_category("diagnostic");
                }
                sensors.push((m, Entity::register(desc, &fmt(v, dp), json!({}))?));
            }
        }
        info!("found {} \"{}\" at {host}", snap.model, snap.name);
        self.devices.insert(key.to_string(), Device { link, smart: f.smart, snap, outlets, sensors, misses: 0 });
        Ok(())
    }

    /// Show a fresh snapshot.
    fn show(d: &mut Device, snap: Snapshot) -> Result<()> {
        for (o, e) in snap.outlets.iter().zip(d.outlets.iter_mut()) {
            let (state, attrs) = outlet_state(o);
            e.set(state, attrs)?;
        }
        if let Some(en) = &snap.energy {
            for (m, e) in &mut d.sensors {
                if let Some(v) = m.read(en) {
                    e.set(&fmt(v, m.spec().5), json!({}))?;
                }
            }
        }
        d.snap = snap;
        Ok(())
    }

    fn refresh(&mut self, key: &str) -> Result<()> {
        let account = self.account.clone();
        let d = self.devices.get_mut(key).expect("device");
        match read(&mut d.link, d.smart, d.snap.meters, &account) {
            Ok(snap) => {
                d.misses = 0;
                Self::show(d, snap)
            }
            Err(e) => {
                d.misses = d.misses.saturating_add(1);
                if d.misses == MISSES {
                    warn!("{} stopped answering: {e}", d.snap.name);
                    for o in &mut d.outlets {
                        o.unavailable()?;
                    }
                    for (_, s) in &mut d.sensors {
                        s.unavailable()?;
                    }
                }
                Ok(())
            }
        }
    }

    fn change_for(call: &ServiceCall, o: &model::Outlet) -> Result<Change> {
        let on = match call.service.as_str() {
            "turn_on" => true,
            "turn_off" => false,
            "toggle" => !o.on,
            _ => return Err(call.unsupported()),
        };
        let mut c = Change { on, ..Change::default() };
        if !on || call.service != "turn_on" {
            return Ok(c);
        }
        let pct = match (call.f64("brightness"), call.f64("brightness_pct")) {
            (Some(v), _) => Some(v / 255.0 * 100.0),
            (None, Some(v)) => Some(v),
            _ => None,
        };
        let caps = o.light.map(|(caps, _)| caps);
        if let Some(p) = pct {
            if !caps.is_some_and(|c| c.dimmable) {
                return Err(Error::unsupported(format!("{} doesn't dim", o.name)));
            }
            c.brightness = Some(p.round().clamp(1.0, 100.0) as u8);
        }
        if let Some(k) = call.f64("color_temp_kelvin") {
            let Some((lo, hi)) = caps.and_then(|c| c.temp) else {
                return Err(Error::unsupported(format!("{} has no color temperature", o.name)));
            };
            c.kelvin = Some((k.round() as u32).clamp(lo, hi));
        }
        if let Some(Value::Array(hs)) = call.data.get("hs_color") {
            if !caps.is_some_and(|c| c.color) {
                return Err(Error::unsupported(format!("{} has no color", o.name)));
            }
            let (Some(h), Some(sat)) = (hs.first().and_then(Value::as_f64), hs.get(1).and_then(Value::as_f64)) else {
                return Err(Error::invalid("hs_color needs a hue and a saturation"));
            };
            c.hs = Some((h.rem_euclid(360.0).round() as u16 % 360, sat.round().clamp(0.0, 100.0) as u8));
        }
        Ok(c)
    }

    fn control(&mut self, call: &ServiceCall, entity_id: &str) -> Result<()> {
        let account = self.account.clone();
        let Some((key, i)) = self
            .devices
            .iter()
            .find_map(|(k, d)| d.outlets.iter().position(|e| e.id == entity_id).map(|i| (k.clone(), i)))
        else {
            return Err(Error::not_found(format!("{entity_id} isn't a TP-Link device")));
        };
        let d = self.devices.get_mut(&key).expect("device");
        let outlet = d.snap.outlets[i].clone();
        let c = Self::change_for(call, &outlet)?;
        if d.smart {
            d.link.smart(&model::smart_command(&c), &account)?;
        } else {
            let v = d.link.ask(&model::iot_command(&outlet, d.snap.iot_light, &c), &account)?;
            if let Some(code) = iot_error(&v) {
                bail!("{} refused the change (error {code})", outlet.name);
            }
        }
        self.refresh(&key)
    }
}

impl Plugin for Kasa {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("kasa", "discover").description("Look for TP-Link Kasa and Tapo devices now.").register()?;
        let poll = Duration::from_secs(cfg.poll_seconds.max(5));
        let account = Account { email: cfg.email.clone(), password: cfg.password.clone() };
        let mut me = Kasa {
            sock: UdpSocket::open()?,
            cfg,
            account,
            devices: BTreeMap::new(),
            stuck: BTreeMap::new(),
            last_broadcast: None,
        };
        me.scan(true);
        info!("{} TP-Link devices", me.devices.len());
        timers::every("poll", poll)?;
        timers::every("discover", Duration::from_millis(BROADCAST_EVERY))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            self.scan(false);
            return Ok(());
        }
        let keys: Vec<String> = self.devices.keys().cloned().collect();
        for k in keys {
            self.refresh(&k)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("kasa", "discover") {
            let before = self.devices.len();
            self.scan(true);
            let stuck: Vec<Value> = self
                .stuck
                .iter()
                .map(|(host, (model, why))| json!({ "address": host, "model": model, "problem": why }))
                .collect();
            let needs_account = self.stuck.values().any(|(_, why)| why.contains(NEEDS_ACCOUNT));
            return Ok(Some(json!({
                "found": self.devices.len() - before,
                "devices": self.devices.len(),
                "not_added": stuck,
                "needs_account": needs_account,
            })));
        }
        for eid in call.entity_ids.clone() {
            self.control(&call, &eid)?;
        }
        Ok(None)
    }
}

export_plugin!(Kasa);
