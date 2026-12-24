//! Devices on the network, or plugged in, that a plugin in the catalogs is for: the manifests'
//! `discovery` patterns (docs/plugins.md, "Discovery") against what Runewatt hears itself.
//!
//! Runewatt does the listening: a short mDNS browse per service type and one SSDP search per
//! target that some catalog plugin names, the USB serial devices plugged in, and Bluetooth
//! advertisements (what the plugins' scanner hears, or an 8-second scan of its own). For
//! SSDP patterns about the maker or model it fetches the device description the answer points
//! at, only from the device that answered. Devices with a protocol of their own are found by
//! the probes plugins name (`probes.rs`), which send packets the server owns. Devices that
//! announce themselves over MQTT are read from the messages the built-in broker keeps. Tasmota
//! answers nothing broadcast: the hosts this machine already talks to are asked for its status,
//! and when someone asks for a scan, every host on the networks around it. No plugin runs and
//! nothing leaves the network.
//! A scan runs shortly after start and then every half hour, and can be turned off.

use super::inventory::HostKind;
use super::replies::{self, reply};
use parking_lot::Mutex;
use runewatt_lan::{LiveNet, MdnsService, Network, SsdpResponse};
use runewatt_pkg::Index;
use runewatt_pkg::discovery::{BleSeen, Discovery, SsdpSeen};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The first scan, after start: plugins and catalogs have loaded by then.
pub const FIRST_SCAN: Duration = Duration::from_secs(45);
/// Then this often.
pub const EVERY: Duration = Duration::from_secs(30 * 60);
/// Every this many scans (and at the first), a network scan too ([`Scanner::scan_network`]).
pub const NETWORK_EVERY: u64 = 8;
/// Asking again sooner than this returns the last scan.
const MIN_GAP: Duration = Duration::from_secs(60);
const MDNS_WAIT: Duration = Duration::from_secs(3);
const SSDP_WAIT: Duration = Duration::from_secs(2);
/// A Bluetooth scan of its own, when no plugin has one running.
const BLE_WAIT: Duration = Duration::from_secs(8);
/// Browses and searches run this many at a time.
const PARALLEL: usize = 8;
const MAX_MDNS_TYPES: usize = 48;
const MAX_SSDP_TARGETS: usize = 16;
const MAX_DESCRIPTIONS: usize = 32;
const DESCRIPTION_BYTES: usize = 64 * 1024;
const MAX_DEVICES: usize = 32;
const MAX_LABEL: usize = 80;
/// Retained MQTT announcements read per scan, and the longest one.
const MAX_MQTT: usize = 256;
const MQTT_BYTES: usize = 16 * 1024;
/// Hosts asked whether they run Tasmota, and how many at a time.
const MAX_TASMOTA_HOSTS: usize = 512;
const TASMOTA_PARALLEL: usize = 32;
/// The most `discovery.http` requests (port and path) asked of each host in one scan.
const MAX_HTTP_ENDPOINTS: usize = 8;

/// What devices sign in to the built-in broker with: set once its listener is up. Empty
/// without one, and devices can't be pointed at it then.
#[derive(Clone, Default)]
pub struct BrokerLogin(pub std::sync::Arc<std::sync::OnceLock<Login>>);

#[derive(Clone)]
pub struct Login {
    pub port: u16,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for BrokerLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.get() {
            Some(l) => write!(f, "BrokerLogin(port {}, {})", l.port, l.username),
            None => f.write_str("BrokerLogin(none)"),
        }
    }
}

/// What the built-in MQTT broker keeps under some topic filters: `(filters, max, bytes)` to
/// `(topic, payload)` pairs. None without a broker (and in tests that don't need one).
#[derive(Clone, Default)]
pub struct Retained(pub Option<std::sync::Arc<ReadRetained>>);

pub type ReadRetained = dyn Fn(&[String], usize, usize) -> Vec<(String, Vec<u8>)> + Send + Sync;

impl std::fmt::Debug for Retained {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Retained(broker)" } else { "Retained(none)" })
    }
}

/// One catalog plugin's patterns, from its newest release.
#[derive(Debug, Clone)]
pub struct Pattern {
    pub id: String,
    pub name: String,
    pub discovery: Discovery,
}

/// The patterns of every plugin in `indexes`, from each plugin's newest release that isn't
/// yanked; the first catalog to list a plugin wins.
pub fn patterns<'a>(indexes: impl IntoIterator<Item = &'a Index>) -> Vec<Pattern> {
    let mut out: BTreeMap<String, Option<Pattern>> = BTreeMap::new();
    for idx in indexes {
        for p in &idx.plugins {
            if out.contains_key(&p.id) {
                continue;
            }
            let newest = p.versions.iter().filter(|v| !v.yanked).max_by(|a, b| a.version.cmp(&b.version));
            let pattern = newest.and_then(|v| v.discovery.clone()).filter(|d| !d.is_empty()).map(|discovery| Pattern {
                id: p.id.clone(),
                name: p.name.clone(),
                discovery,
            });
            out.insert(p.id.clone(), pattern);
        }
    }
    out.into_values().flatten().collect()
}

/// The patterns an installed plugin's own manifest has, for a plugin no catalog lists: one
/// installed from a file, or one taken out of the catalogs since. Its devices are still found.
pub fn own_pattern(m: &runewatt_pkg::Manifest) -> Option<Pattern> {
    let discovery = m.discovery.clone().filter(|d| !d.is_empty() && d.validate().is_ok())?;
    Some(Pattern { id: m.id.clone(), name: m.name.clone(), discovery })
}

/// Probes that bind a fixed port: Govee lights answer to 4002, Tuya devices announce to 6666
/// and 6667, BACnet devices broadcast their I-Am to 47808.
const FIXED_PORT_PROBES: [&str; 3] = ["govee", "tuya", "bacnet"];

/// Drop the fixed-port probes an installed plugin names: that plugin needs the port, and it
/// finds those devices itself.
pub fn skip_held_ports(patterns: &mut [Pattern], installed: &BTreeSet<String>) {
    let held: BTreeSet<String> = patterns
        .iter()
        .filter(|p| installed.contains(&p.id))
        .flat_map(|p| p.discovery.probe.iter().filter(|x| FIXED_PORT_PROBES.contains(&x.as_str())).cloned())
        .collect();
    for p in patterns {
        p.discovery.probe.retain(|x| !held.contains(x));
    }
}

/// A device description's fields (UPnP `device` element).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Description {
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub friendly_name: Option<String>,
}

/// Everything one scan heard.
#[derive(Default)]
pub struct Heard {
    pub mdns: Vec<MdnsService>,
    pub ssdp: Vec<(SsdpResponse, Option<Description>)>,
    pub usb: Vec<runewatt_lan::runewatt_serial::PortInfo>,
    pub ble: Vec<runewatt_lan::runewatt_ble::Advertisement>,
    pub probed: Vec<super::probes::Probed>,
    /// Retained messages on the built-in MQTT broker under the patterns' topic filters.
    pub mqtt: Vec<(String, Vec<u8>)>,
    /// JSON answers to the patterns' `http` requests.
    pub http: Vec<super::probes::HttpAnswer>,
}

/// How a device was heard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "FoundVia"))]
#[serde(rename_all = "lowercase")]
pub enum Via {
    #[default]
    Mdns,
    Ssdp,
    Usb,
    Ble,
    /// It answered a probe of its own protocol (`probes.rs`).
    Probe,
    /// It announced itself on the built-in MQTT broker.
    Mqtt,
    /// It answered a request the plugin's manifest names.
    Http,
    /// By its name, maker or model in the network scan.
    Host,
}

impl Via {
    /// As it is sent, for plugins (`runewatt:scan`).
    fn as_str(self) -> &'static str {
        match self {
            Via::Mdns => "mdns",
            Via::Ssdp => "ssdp",
            Via::Usb => "usb",
            Via::Ble => "ble",
            Via::Probe => "probe",
            Via::Mqtt => "mqtt",
            Via::Http => "http",
            Via::Host => "host",
        }
    }
}

/// A device a catalog plugin is for.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "FoundDevice"))]
pub struct Device {
    pub via: Via,
    /// What the device calls itself, as it said it (untrusted text, made printable).
    pub label: String,
    /// Its address, port path or Bluetooth address.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub address: Option<String>,
    /// Its own web page (`http://<address>/`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub page: Option<String>,
    /// Runewatt can point it at the built-in broker (`runewatt/plugins/setup_device`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub setup: Option<Setup>,
    /// Pointed at the built-in broker since the scan: it restarts and joins.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub set_up: bool,
}

/// How a device can be pointed at the built-in broker.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "DeviceSetup"))]
pub struct Setup {
    /// `tasmota`: over its web API.
    #[cfg_attr(test, ts(type = "'tasmota'"))]
    pub kind: &'static str,
    /// The broker it uses now (`host:port`), when it said.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub broker: Option<String>,
    /// It has a web password, which is needed to set it up.
    pub locked: bool,
}

/// A plugin, and the devices heard that it is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub plugin_id: String,
    pub name: String,
    pub devices: Vec<Device>,
    /// The plugin's patterns say `generic` (HomeKit, ONVIF): see [`suggested`].
    pub generic: bool,
    /// Plugins for another part of the same devices: see [`suggested`].
    pub alongside: Vec<String>,
}

/// Printable, trimmed, at most [`MAX_LABEL`] characters.
pub(super) fn label(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.char_indices().nth(MAX_LABEL) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

/// A device's name and address from its MQTT announcement: Tasmota's `dn` (device name),
/// `hn` (host name) and `ip`; Home Assistant discovery's `device.name` or `name`. The topic
/// level after the filter's `+` names it when the payload doesn't.
fn announced(filter: &str, topic: &str, payload: &[u8]) -> (String, Option<String>) {
    let v: Value = serde_json::from_slice(payload).unwrap_or_default();
    let text = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let name = [&v["dn"], &v["device"]["name"], &v["name"], &v["hn"]].into_iter().find_map(text).or_else(|| {
        let wild = filter.split('/').position(|l| l == "+")?;
        topic.split('/').nth(wild).map(str::to_owned)
    });
    let ip = text(&v["ip"]).filter(|ip| ip.parse::<std::net::IpAddr>().is_ok());
    (label(&name.unwrap_or_else(|| topic.to_owned())), ip)
}

/// An IPv6 address in brackets, for a URL.
fn host_part(ip: &str) -> String {
    if ip.contains(':') { format!("[{ip}]") } else { ip.to_owned() }
}

/// The web page an mDNS answer advertises: `_http._tcp` at its port, or the devices whose
/// own service type means a web page on port 80 (Shelly).
pub(super) fn web_page(s: &MdnsService, address: &str) -> Option<String> {
    let ty = s.service_type.trim_end_matches('.').trim_end_matches(".local").to_ascii_lowercase();
    let port = match ty.as_str() {
        "_http._tcp" => s.port,
        "_shelly._tcp" => 80,
        _ => return None,
    };
    let host = host_part(address);
    Some(if port == 80 || port == 0 { format!("http://{host}/") } else { format!("http://{host}:{port}/") })
}

/// The instance part of an mDNS full name (`Philips Hue - 1A2B3C` of
/// `Philips Hue - 1A2B3C._hue._tcp.local.`).
pub(super) fn instance(s: &MdnsService) -> &str {
    let full = s.instance_name.as_str();
    let n = full.len().saturating_sub(s.service_type.len() + 1);
    match (full.get(..n), full.get(n..)) {
        (Some(name), Some(rest)) if rest.starts_with('.') && rest[1..].eq_ignore_ascii_case(&s.service_type) => name,
        _ => full,
    }
}

/// The plugins for hosts of a network scan, by what the scan learned about each: its name,
/// maker and model (`discovery.host`), so devices that announce nothing are still known, and
/// the mDNS services it announced (`discovery.mdns`). The network scan browses every service
/// type that answers, so a device the discovery scan's own browse missed is found here too.
pub fn host_matches(patterns: &[Pattern], hosts: &[super::inventory::Host]) -> Vec<Found> {
    let mut out = Vec::new();
    for p in patterns.iter().filter(|p| !p.discovery.host.is_empty() || !p.discovery.mdns.is_empty()) {
        let mut devices: Vec<Device> = hosts
            .iter()
            .filter_map(|h| {
                let (via, shown) = host_match(&p.discovery, h)?;
                Some(Device {
                    via,
                    label: label(shown),
                    address: Some(h.address.clone()),
                    page: h.page.clone(),
                    ..Device::default()
                })
            })
            .collect();
        devices.truncate(MAX_DEVICES);
        if !devices.is_empty() {
            out.push(Found {
                plugin_id: p.id.clone(),
                name: p.name.clone(),
                devices,
                generic: p.discovery.generic,
                alongside: p.discovery.alongside.clone(),
            });
        }
    }
    out
}

/// How the network scan's host `h` matches one plugin's patterns: `host` (its name, maker or
/// model) or `mdns` (a service it announced), and what to call it.
fn host_match<'a>(d: &Discovery, h: &'a super::inventory::Host) -> Option<(Via, &'a str)> {
    // This machine, and containers' and VPNs' own networks, aren't devices.
    if h.kind == HostKind::This || h.network.is_some() {
        return None;
    }
    let (name, maker, model) = (h.hostname.as_deref(), h.maker.as_deref(), h.model.as_deref());
    let shown = h.name.as_deref().or(h.hostname.as_deref()).or(h.model.as_deref()).unwrap_or(&h.address);
    if d.host.iter().any(|m| m.matches(name, maker, model)) {
        return Some((Via::Host, shown));
    }
    let s = h.services.iter().find(|s| {
        let ty = format!("{}.local.", s.kind);
        s.via == Via::Mdns && d.mdns.iter().any(|m| m.matches(&ty, s.name.as_deref().unwrap_or_default()))
    })?;
    Some((Via::Mdns, s.name.as_deref().unwrap_or(shown)))
}

/// What one plugin's own patterns `d` match among the last network scan's `hosts` and the last
/// discovery scan's `mdns` answers, for the plugin itself (`runewatt:scan`): one entry per
/// address, at most [`MAX_DEVICES`]. Read from memory, so it's cheap to ask often.
pub fn scan_matches(
    d: &Discovery,
    hosts: &[super::inventory::Host],
    mdns: &[MdnsService],
) -> Vec<runewatt_lan::ScanMatch> {
    let text = |s: Option<&str>| s.map(label).filter(|s| !s.is_empty());
    let mut out: Vec<runewatt_lan::ScanMatch> = Vec::new();
    if !d.host.is_empty() || !d.mdns.is_empty() {
        for h in hosts {
            let Some((via, _)) = host_match(d, h) else { continue };
            if !out.iter().any(|m| m.address == h.address) {
                out.push(runewatt_lan::ScanMatch {
                    address: h.address.clone(),
                    name: text(h.name.as_deref()),
                    hostname: text(h.hostname.as_deref()),
                    maker: text(h.maker.as_deref()),
                    model: text(h.model.as_deref()),
                    via: via.as_str().into(),
                });
            }
        }
    }
    // The discovery scan's own browse, for a device the network scan hasn't listed (yet).
    for s in mdns {
        let name = instance(s);
        let Some(address) = s.addresses.first() else { continue };
        if !d.mdns.iter().any(|m| m.matches(&s.service_type, name)) || out.iter().any(|m| &m.address == address) {
            continue;
        }
        let h = hosts.iter().find(|h| &h.address == address);
        out.push(runewatt_lan::ScanMatch {
            address: address.clone(),
            name: text(Some(name)),
            hostname: text(Some(s.hostname.trim_end_matches('.')))
                .or_else(|| text(h.and_then(|h| h.hostname.as_deref()))),
            maker: text(h.and_then(|h| h.maker.as_deref())),
            model: text(h.and_then(|h| h.model.as_deref())),
            via: Via::Mdns.as_str().into(),
        });
    }
    out.truncate(MAX_DEVICES);
    out
}

/// Add `more` to `found`: a plugin's device already listed at an address stays as it was.
pub fn merge(found: &mut Vec<Found>, more: Vec<Found>) {
    for m in more {
        match found.iter_mut().find(|f| f.plugin_id == m.plugin_id) {
            Some(f) => {
                for d in m.devices {
                    if f.devices.len() < MAX_DEVICES && !f.devices.iter().any(|x| x.address == d.address) {
                        f.devices.push(d);
                    }
                }
            }
            None => found.push(m),
        }
    }
    found.sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id));
}

/// One plugin per device: what of `found` to show, with `installed` the plugins installed.
///
/// An installed plugin's entry is kept whole: it says which of its devices are on the network.
/// A plugin that isn't installed isn't suggested for a device at an address where
/// - an installed plugin found one, unless that plugin is generic and this one isn't (a
///   plugin made for the device is still worth knowing about), or
/// - this plugin is generic and one that isn't found one, installed or not.
///
/// Neither rule applies between two plugins where either names the other `alongside`: they
/// are for different apps on one device (UniFi Network and UniFi Protect on one console).
///
/// A plugin left with no devices is left out. Devices without an address are kept: nothing
/// says two of them are one.
pub fn suggested(found: &[Found], installed: &BTreeSet<String>) -> Vec<Found> {
    found
        .iter()
        .filter_map(|f| {
            if installed.contains(&f.plugin_id) {
                return Some(f.clone());
            }
            // Another plugin found a device at `a` that this one gives way to.
            let covered = |a: &str| {
                found.iter().any(|g| {
                    g.plugin_id != f.plugin_id
                        && !f.alongside.contains(&g.plugin_id)
                        && !g.alongside.contains(&f.plugin_id)
                        && (if installed.contains(&g.plugin_id) {
                            !g.generic || f.generic
                        } else {
                            f.generic && !g.generic
                        })
                        && g.devices.iter().any(|d| d.address.as_deref() == Some(a))
                })
            };
            let devices: Vec<Device> =
                f.devices.iter().filter(|d| !d.address.as_deref().is_some_and(covered)).cloned().collect();
            (!devices.is_empty()).then(|| Found { devices, ..f.clone() })
        })
        .collect()
}

/// Which plugins what was heard is for.
pub fn matches(patterns: &[Pattern], heard: &Heard) -> Vec<Found> {
    let mut out = Vec::new();
    for p in patterns {
        let d = &p.discovery;
        let mut devices: Vec<Device> = Vec::new();
        // SSDP first: its device description names a device best ("Living Room"), and a device
        // heard more than one way is listed once, by its address.
        for (r, desc) in &heard.ssdp {
            let desc = desc.clone().unwrap_or_default();
            let seen = SsdpSeen {
                st: &r.search_target,
                server: r.server.as_deref(),
                manufacturer: desc.manufacturer.as_deref(),
                model: desc.model.as_deref(),
            };
            if d.ssdp.iter().any(|m| m.matches(&seen)) {
                let name = [&desc.friendly_name, &desc.model, &r.server].into_iter().flatten().next();
                let name = name.map_or_else(|| r.search_target.clone(), Clone::clone);
                devices.push(Device {
                    via: Via::Ssdp,
                    label: label(&name),
                    address: Some(r.address.clone()),
                    ..Device::default()
                });
            }
        }
        for s in &heard.mdns {
            let name = instance(s);
            if d.mdns.iter().any(|m| m.matches(&s.service_type, name)) {
                let address = s.addresses.first().cloned();
                let page = address.as_deref().and_then(|a| web_page(s, a));
                devices.push(Device { via: Via::Mdns, label: label(name), address, page, ..Device::default() });
            }
        }
        for port in &heard.usb {
            let Some((vid, pid)) = port.usb_ids() else { continue };
            if d.usb.iter().any(|m| m.matches(vid, pid, port.product.as_deref(), None)) {
                let name = port.product.clone().unwrap_or_else(|| format!("{vid:04x}:{pid:04x}"));
                devices.push(Device {
                    via: Via::Usb,
                    label: label(&name),
                    address: Some(port.path.clone()),
                    ..Device::default()
                });
            }
        }
        for ad in &heard.ble {
            let ids: Vec<u16> = ad.manufacturer_data.iter().map(|(id, _)| *id).collect();
            let seen = BleSeen { service_uuids: &ad.service_uuids, manufacturer_ids: &ids, name: ad.name.as_deref() };
            if d.ble.iter().any(|m| m.matches(&seen)) {
                let name = ad.name.clone().unwrap_or_else(|| ad.address.clone());
                devices.push(Device {
                    via: Via::Ble,
                    label: label(&name),
                    address: Some(ad.address.clone()),
                    ..Device::default()
                });
            }
        }
        // Before the probes: a device that announces itself on the broker already uses it.
        for (topic, payload) in &heard.mqtt {
            if let Some(f) = d.mqtt.iter().find(|f| runewatt_pkg::discovery::topic_matches(f, topic)) {
                let (name, address) = announced(f, topic, payload);
                let page = address.as_ref().map(|a| format!("http://{}/", host_part(a)));
                devices.push(Device { via: Via::Mqtt, label: name, address, page, ..Device::default() });
            }
        }
        for a in &heard.http {
            if let Some(m) = d.http.iter().find(|m| m.port == a.port && m.path == a.path && m.matches(&a.json)) {
                devices.push(Device {
                    via: Via::Http,
                    label: label(&m.label(&a.json).unwrap_or_else(|| p.name.clone())),
                    address: Some(a.address.to_string()),
                    ..Device::default()
                });
            }
        }
        for x in &heard.probed {
            if d.probe.iter().any(|p| p == x.probe) {
                devices.push(Device {
                    via: Via::Probe,
                    label: label(&x.label),
                    address: Some(x.address.clone()),
                    page: x.page.clone(),
                    setup: x.setup.clone(),
                    set_up: false,
                });
            }
        }
        let mut seen = BTreeSet::new();
        devices.retain(|x| match &x.address {
            Some(a) => seen.insert((None, a.clone())),
            None => seen.insert((Some(x.via), x.label.clone())),
        });
        devices.truncate(MAX_DEVICES);
        if !devices.is_empty() {
            out.push(Found {
                plugin_id: p.id.clone(),
                name: p.name.clone(),
                devices,
                generic: p.discovery.generic,
                alongside: p.discovery.alongside.clone(),
            });
        }
    }
    out
}

/// Run `f` on each item, [`PARALLEL`] at a time, on this (blocking) thread's scope.
fn each<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Vec<R> + Sync) -> Vec<R> {
    let mut out = Vec::new();
    for chunk in items.chunks(PARALLEL) {
        std::thread::scope(|s| {
            let handles: Vec<_> = chunk.iter().map(|t| s.spawn(|| f(t))).collect();
            for h in handles {
                out.extend(h.join().unwrap_or_default());
            }
        });
    }
    out
}

/// The hosts asked whether they run Tasmota: the ones this machine knows, and asked for
/// (`sweep`), every other host on the networks it's on.
fn tasmota_hosts(sweep: bool) -> Vec<std::net::Ipv4Addr> {
    let mut hosts = runewatt_lan::sysnet::neighbors();
    if sweep {
        hosts.extend(runewatt_lan::sysnet::subnet_hosts());
    }
    let mut seen = BTreeSet::new();
    hosts.retain(|h| seen.insert(*h));
    hosts.truncate(MAX_TASMOTA_HOSTS);
    hosts
}

/// The `discovery.http` requests of `patterns`, each once, at most [`MAX_HTTP_ENDPOINTS`].
fn http_endpoints(patterns: &[Pattern]) -> Vec<(u16, String)> {
    patterns
        .iter()
        .flat_map(|p| p.discovery.http.iter().map(|m| (m.port, m.path.clone())))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(MAX_HTTP_ENDPOINTS)
        .collect()
}

/// Listen for what `patterns` describe; `sweep` also asks every host around for Tasmota.
pub async fn listen(patterns: &[Pattern], retained: &Retained, sweep: bool) -> Heard {
    let lower = |s: &str| s.to_ascii_lowercase();
    let types: Vec<String> = patterns
        .iter()
        .flat_map(|p| p.discovery.mdns.iter().map(|m| lower(m.service_type())))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(MAX_MDNS_TYPES)
        .collect();
    let targets: Vec<String> = patterns
        .iter()
        .flat_map(|p| p.discovery.ssdp.iter().map(|m| m.st.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(MAX_SSDP_TARGETS)
        .collect();
    let usb = patterns.iter().any(|p| !p.discovery.usb.is_empty());
    let ble = patterns.iter().any(|p| !p.discovery.ble.is_empty());
    let mut probes: Vec<String> =
        patterns.iter().flat_map(|p| p.discovery.probe.iter().cloned()).collect::<BTreeSet<_>>().into_iter().collect();
    let tasmota = probes.iter().any(|p| p == "tasmota");
    probes.retain(|p| p != "tasmota");
    let filters: Vec<String> =
        patterns.iter().flat_map(|p| p.discovery.mqtt.iter().cloned()).collect::<BTreeSet<_>>().into_iter().collect();
    let endpoints = http_endpoints(patterns);
    let mqtt = match &retained.0 {
        Some(read) if !filters.is_empty() => read(&filters, MAX_MQTT, MQTT_BYTES),
        _ => vec![],
    };
    let mut heard = tokio::task::spawn_blocking(move || {
        std::thread::scope(|s| {
            // Bluetooth listens longest, so alongside the rest.
            let ble = s.spawn(move || if ble { runewatt_lan::runewatt_ble::bluez::sweep(BLE_WAIT) } else { vec![] });
            let mdns = each(&types, |t| LiveNet::new().browse_mdns(t, MDNS_WAIT));
            let ssdp = each(&targets, |t| LiveNet::new().search_ssdp(t, SSDP_WAIT));
            let usb =
                if usb { runewatt_lan::runewatt_serial::system::serial().ports().unwrap_or_default() } else { vec![] };
            let mut probed = each(&probes, |p| super::probes::run(p, &mut LiveNet::new()));
            if tasmota {
                let hosts = tasmota_hosts(sweep);
                let per = hosts.len().div_ceil(TASMOTA_PARALLEL).max(1);
                std::thread::scope(|s| {
                    let handles: Vec<_> = hosts
                        .chunks(per)
                        .map(|c| s.spawn(move || super::probes::tasmota(&mut LiveNet::new(), c)))
                        .collect();
                    for h in handles {
                        probed.extend(h.join().unwrap_or_default());
                    }
                });
            }
            // Web APIs: only of the hosts this machine knows are there (a sweep above has
            // filled its neighbor table), so an empty address costs no wait per request.
            let mut http = Vec::new();
            if !endpoints.is_empty() {
                let mut hosts = runewatt_lan::sysnet::neighbors();
                let mut seen = BTreeSet::new();
                hosts.retain(|h| super::probes::lan_address(*h) && seen.insert(*h));
                hosts.truncate(MAX_TASMOTA_HOSTS);
                let per = hosts.len().div_ceil(TASMOTA_PARALLEL).max(1);
                let endpoints = &endpoints;
                std::thread::scope(|s| {
                    let handles: Vec<_> = hosts
                        .chunks(per)
                        .map(|c| s.spawn(move || super::probes::http_json(&mut LiveNet::new(), c, endpoints)))
                        .collect();
                    for h in handles {
                        http.extend(h.join().unwrap_or_default());
                    }
                });
            }
            let ble = ble.join().unwrap_or_default();
            Heard { mdns, ssdp: ssdp.into_iter().map(|r| (r, None)).collect(), usb, ble, probed, mqtt, http }
        })
    })
    .await
    .unwrap_or_default();
    // Descriptions only where a pattern about maker or model could match the answer.
    let wanted = |r: &SsdpResponse| {
        patterns.iter().flat_map(|p| &p.discovery.ssdp).any(|m| m.needs_description() && m.answers(&r.search_target))
    };
    let mut fetched: BTreeMap<String, Option<Description>> = BTreeMap::new();
    if heard.ssdp.iter().any(|(r, _)| wanted(r))
        && let Ok(client) = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
    {
        for (r, desc) in &mut heard.ssdp {
            if !wanted(r) {
                continue;
            }
            if !fetched.contains_key(&r.location) && fetched.len() < MAX_DESCRIPTIONS {
                let d = describe(&client, r).await;
                fetched.insert(r.location.clone(), d);
            }
            *desc = fetched.get(&r.location).cloned().flatten();
        }
    }
    heard
}

/// The device description an SSDP answer points at: plain http, from the address that
/// answered, without redirects, at most [`DESCRIPTION_BYTES`].
pub(super) async fn describe(client: &reqwest::Client, r: &SsdpResponse) -> Option<Description> {
    let url = reqwest::Url::parse(&r.location).ok()?;
    let from: std::net::IpAddr = r.address.parse().ok()?;
    let host: std::net::IpAddr = url.host_str()?.trim_matches(['[', ']']).parse().ok()?;
    if url.scheme() != "http" || host != from {
        return None;
    }
    let mut resp = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        body.extend_from_slice(&chunk);
        if body.len() > DESCRIPTION_BYTES {
            return None;
        }
    }
    Some(parse_description(&String::from_utf8_lossy(&body)))
}

/// The first `device` element's fields, without an XML parser: these are flat text elements.
pub fn parse_description(xml: &str) -> Description {
    let from = xml.find("<device").unwrap_or(0);
    let xml = &xml[from..];
    let field = |tag: &str| {
        let open = format!("<{tag}>");
        let start = xml.find(&open)? + open.len();
        let end = xml[start..].find('<')? + start;
        let text = xml[start..end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&");
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    Description { manufacturer: field("manufacturer"), model: field("modelName"), friendly_name: field("friendlyName") }
}

/// The address this machine reaches `ip` from (no packet is sent): what a device on the
/// LAN connects back to.
pub fn address_toward(ip: std::net::Ipv4Addr) -> Option<std::net::Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect((ip, 80)).ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(a) if !a.is_unspecified() && !a.is_loopback() => Some(a),
        _ => None,
    }
}

/// The Tasmota console line that points a device at the broker at `host`: MQTT on, Tasmota's
/// own discovery (what the Tasmota plugin reads), the login, then the host. The device
/// restarts once the backlog is done.
pub fn tasmota_backlog(host: &str, login: &Login) -> Result<String, String> {
    for (what, v) in [("user name", &login.username), ("password", &login.password)] {
        // `;` ends a backlog command; Tasmota takes 0 and 1 as "clear" and "default".
        if v.contains(';') || v.trim() != v || v == "0" || v == "1" {
            return Err(format!(
                "Tasmota can't take the broker's {what} as it is (a ; or a space at either end, or 0 or 1). Change it in Settings › Local network › MQTT broker, or set the device up by hand."
            ));
        }
    }
    Ok(format!(
        "Backlog SetOption3 1; SetOption19 0; MqttUser {}; MqttPassword {}; MqttPort {}; MqttHost {host}",
        login.username, login.password, login.port
    ))
}

/// What a device said to the backlog: Ok, or that it wants its web password (`true`), or
/// something else went wrong (`false`).
pub fn tasmota_reply(status: u16, body: &[u8]) -> Result<(), bool> {
    let v: Value = serde_json::from_slice(body).map_err(|_| false)?;
    if v.get("WARNING").and_then(Value::as_str).is_some_and(|w| w.starts_with("Need user=")) {
        return Err(true);
    }
    if status == 401 {
        return Err(true);
    }
    if (200..300).contains(&status) && v.is_object() { Ok(()) } else { Err(false) }
}

#[derive(Default)]
struct State {
    found: Vec<Found>,
    /// Unix seconds of the last finished scan.
    scanned_at: Option<u64>,
    last: Option<Instant>,
    /// The last scan asked every host around.
    swept: bool,
    /// The last network scan's hosts, and when it finished (Unix seconds).
    network: Option<(u64, Vec<super::inventory::Host>)>,
    /// The last scan's patterns, for matching the hosts of a network scan that comes after it.
    patterns: Vec<Pattern>,
    /// The last scan's mDNS answers, for [`Scanner::scan_matches`].
    mdns: Vec<MdnsService>,
}

pub struct Scanner {
    enabled: AtomicBool,
    retained: Retained,
    scanning: AtomicBool,
    network_scanning: AtomicBool,
    state: Mutex<State>,
    run: tokio::sync::Mutex<()>,
}

impl Scanner {
    pub fn new(enabled: bool, retained: Retained) -> Self {
        Self {
            enabled: AtomicBool::new(enabled),
            retained,
            scanning: AtomicBool::new(false),
            network_scanning: AtomicBool::new(false),
            state: Mutex::new(State::default()),
            run: tokio::sync::Mutex::new(()),
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Turned off, what was found is forgotten.
    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        if !on {
            *self.state.lock() = State::default();
        }
    }

    /// Scan unless one finished less than a minute ago (or is running: then wait for it).
    /// `sweep` (someone asked) also asks every host around whether it runs Tasmota.
    pub async fn scan(&self, patterns: impl FnOnce() -> Vec<Pattern>, now: u64, sweep: bool) {
        if !self.enabled() {
            return;
        }
        let _run = self.run.lock().await;
        let recent = {
            let st = self.state.lock();
            st.last.is_some_and(|t| t.elapsed() < MIN_GAP) && (st.swept || !sweep)
        };
        if recent {
            return;
        }
        self.scanning.store(true, Ordering::Relaxed);
        let patterns = patterns();
        let heard = listen(&patterns, &self.retained, sweep).await;
        let mut found = matches(&patterns, &heard);
        self.scanning.store(false, Ordering::Relaxed);
        if !self.enabled() {
            return;
        }
        let mut st = self.state.lock();
        let network = st.network.take();
        if let Some((_, hosts)) = &network {
            merge(&mut found, host_matches(&patterns, hosts));
        }
        tracing::debug!(plugins = found.len(), "discovery scan");
        *st = State {
            found,
            scanned_at: Some(now),
            last: Some(Instant::now()),
            swept: sweep,
            network,
            patterns,
            mdns: heard.mdns,
        };
    }

    /// List everything on the network ([`super::inventory`]), with what the last scan found.
    /// Takes the scan lock: two browses of one mDNS service type at once would cut each other off.
    pub async fn scan_network(&self, now: u64) {
        let _run = self.run.lock().await;
        self.network_scanning.store(true, Ordering::Relaxed);
        let heard = super::inventory::listen().await;
        let (mut found, patterns) = {
            let st = self.state.lock();
            (st.found.clone(), st.patterns.clone())
        };
        // The hosts' names and makers say what some of them are; then each host lists those
        // plugins too.
        let extra = host_matches(&patterns, &super::inventory::hosts(&heard, &found));
        merge(&mut found, extra);
        let hosts = super::inventory::hosts(&heard, &found);
        tracing::debug!(hosts = hosts.len(), "network scan");
        let mut st = self.state.lock();
        st.network = Some((now, hosts));
        if self.enabled() {
            st.found = found;
        }
        drop(st);
        self.network_scanning.store(false, Ordering::Relaxed);
    }

    /// What the last scans matched to one plugin's own manifest patterns ([`scan_matches`]),
    /// for `runewatt:scan`. Never scans: empty until the first scan, or with scanning off.
    pub fn scan_matches(&self, d: &Discovery) -> Vec<runewatt_lan::ScanMatch> {
        let st = self.state.lock();
        scan_matches(d, st.network.as_ref().map_or(&[][..], |n| &n.1[..]), &st.mdns)
    }

    /// The host at `address` in the last network scan, unless it's this machine, with the
    /// plugins for it as [`Scanner::network_view`] lists them.
    pub fn network_host(&self, address: &str, installed: &BTreeSet<String>) -> Option<super::inventory::Host> {
        let st = self.state.lock();
        let h = st.network.as_ref()?.1.iter().find(|h| h.address == address && h.kind != HostKind::This)?;
        Some(shown_host(h, &suggested(&st.found, installed)))
    }

    /// `{scanning, scanned_at, hosts}`: each host with the plugins for it that
    /// [`Scanner::view`] lists for its address ([`suggested`]), so both tabs say the same.
    pub fn network_view(&self, installed: &BTreeSet<String>) -> Value {
        let st = self.state.lock();
        let shown = suggested(&st.found, installed);
        let hosts: Vec<super::inventory::Host> =
            st.network.as_ref().map_or(&[][..], |n| &n.1[..]).iter().map(|h| shown_host(h, &shown)).collect();
        reply(replies::NetworkView {
            scanning: self.network_scanning.load(Ordering::Relaxed),
            scanned_at: st.network.as_ref().map(|n| n.0),
            hosts,
        })
    }

    /// How the device at `address` can be set up, if the last scan found one there that can be.
    pub fn setup_for(&self, address: &str) -> Option<Setup> {
        let st = self.state.lock();
        st.found.iter().flat_map(|f| &f.devices).find(|d| d.address.as_deref() == Some(address))?.setup.clone()
    }

    /// The device at `address` was pointed at the built-in broker.
    pub fn mark_set_up(&self, address: &str) {
        let mut st = self.state.lock();
        for d in st.found.iter_mut().flat_map(|f| &mut f.devices) {
            if d.address.as_deref() == Some(address) && d.setup.is_some() {
                d.setup = None;
                d.set_up = true;
            }
        }
    }

    /// `{enabled, scanning, scanned_at, found: [{plugin_id, name, installed, devices}]}`, one
    /// plugin suggested per device ([`suggested`]).
    pub fn view(&self, installed: &BTreeSet<String>) -> Value {
        let st = self.state.lock();
        let found = suggested(&st.found, installed)
            .into_iter()
            .map(|f| replies::FoundPlugin {
                installed: installed.contains(&f.plugin_id),
                plugin_id: f.plugin_id,
                name: f.name,
                devices: f.devices,
            })
            .collect();
        reply(replies::Discovered {
            enabled: self.enabled(),
            scanning: self.scanning.load(Ordering::Relaxed),
            scanned_at: st.scanned_at,
            found,
        })
    }
}

/// `h` with only the plugins `shown` lists at its address.
fn shown_host(h: &super::inventory::Host, shown: &[Found]) -> super::inventory::Host {
    let mut h = h.clone();
    h.plugins.retain(|p| {
        shown.iter().any(|f| &f.plugin_id == p && f.devices.iter().any(|d| d.address.as_deref() == Some(&h.address)))
    });
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_lan::runewatt_ble::Advertisement;
    use runewatt_lan::runewatt_serial::PortInfo;
    use serde_json::json;

    fn pattern(id: &str, d: Value) -> Pattern {
        Pattern { id: id.into(), name: id.to_uppercase(), discovery: serde_json::from_value(d).unwrap() }
    }

    #[test]
    fn hosts_that_announce_nothing_are_known_by_name_and_maker() {
        use super::super::inventory::{Host, HostNetwork};
        let host = |address: &str, hostname: Option<&str>, maker: Option<&str>| Host {
            address: address.into(),
            hostname: hostname.map(Into::into),
            maker: maker.map(Into::into),
            ..Host::default()
        };
        let hosts = [
            host("192.168.0.24", Some("Miele-001D63FFFEAF107B.local"), Some("Miele & Cie")),
            host("192.168.0.240", None, Some("JVC KENWOOD")),
            Host { kind: HostKind::This, ..host("192.168.0.150", Some("Miele-server"), None) },
            Host {
                network: Some(HostNetwork { kind: "container", evidence: "interface", interface: None }),
                ..host("172.18.0.9", Some("Miele-in-a-box"), None)
            },
        ];
        let patterns = [
            pattern("miele", json!({"host": [{"hostname": "Miele-*"}]})),
            pattern("jvc", json!({"host": [{"maker": "JVC KENWOOD*"}]})),
            pattern("hue", json!({"mdns": ["_hue._tcp.local."]})),
        ];
        let got = host_matches(&patterns, &hosts);
        let summary: Vec<(&str, Via, Option<&str>, &str)> = got
            .iter()
            .flat_map(|f| {
                f.devices.iter().map(move |d| (f.plugin_id.as_str(), d.via, d.address.as_deref(), d.label.as_str()))
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("miele", Via::Host, Some("192.168.0.24"), "Miele-001D63FFFEAF107B.local"),
                ("jvc", Via::Host, Some("192.168.0.240"), "192.168.0.240"),
            ]
        );

        // Merged into a scan's findings, a device already listed at an address stays as it was.
        let mut found = vec![Found {
            plugin_id: "miele".into(),
            name: "MIELE".into(),
            devices: vec![Device {
                via: Via::Mdns,
                label: "Kitchen".into(),
                address: Some("192.168.0.24".into()),
                ..Device::default()
            }],
            generic: false,
            alongside: vec![],
        }];
        merge(&mut found, got);
        assert_eq!(found.iter().map(|f| f.plugin_id.as_str()).collect::<Vec<_>>(), ["jvc", "miele"]);
        assert_eq!(found[1].devices.len(), 1);
        assert_eq!(found[1].devices[0].label, "Kitchen");
    }

    /// A plugin is handed what its own patterns match, with what the scans know of each host:
    /// the Frame TV that answers no SSDP is still found by its maker.
    #[test]
    fn a_plugin_gets_the_hosts_its_own_patterns_match() {
        use super::super::inventory::{Host, Service};
        let host = |address: &str, hostname: Option<&str>, maker: Option<&str>| Host {
            address: address.into(),
            hostname: hostname.map(Into::into),
            maker: maker.map(Into::into),
            kind: HostKind::Tv,
            ..Host::default()
        };
        let hosts = [
            host("192.168.0.169", Some("Samsung.local"), Some("Samsung Electronics Co.,Ltd")),
            Host { model: Some("QN65LS03B".into()), ..host("192.168.0.170", None, None) },
            host("192.168.0.24", Some("Miele-001D63FFFEAF107B.local"), Some("Miele & Cie")),
            Host { kind: HostKind::This, ..host("192.168.0.150", Some("Samsung"), Some("Samsung")) },
            Host {
                services: vec![Service {
                    via: Via::Mdns,
                    kind: "_samsungtv._tcp".into(),
                    name: Some("[TV] Den".into()),
                    port: Some(8002),
                    txt: Default::default(),
                }],
                ..host("192.168.0.171", None, None)
            },
        ];
        let browse = |name: &str, address: &str| MdnsService {
            instance_name: format!("{name}._samsungtv._tcp.local."),
            service_type: "_samsungtv._tcp.local.".into(),
            hostname: "tv-den.local.".into(),
            addresses: vec![address.into()],
            port: 8002,
            txt: vec![],
        };
        // Heard by the discovery scan's browse: one host the network scan also has, one it doesn't.
        let mdns = [browse("[TV] Den", "192.168.0.171"), browse("[TV] Office", "192.168.0.172")];
        let samsung: Discovery = serde_json::from_value(json!({
            "ssdp": [{"st": "urn:samsung.com:device:RemoteControlReceiver:1"}],
            "mdns": ["_samsungtv._tcp.local."],
            "host": [{"maker": "Samsung*", "hostname": "Samsung*"}, {"maker": "Samsung*", "model": "QN*"}, {"model": "QN*"}],
        }))
        .unwrap();
        let got = scan_matches(&samsung, &hosts, &mdns);
        let summary: Vec<(&str, &str, Option<&str>, Option<&str>)> =
            got.iter().map(|m| (m.address.as_str(), m.via.as_str(), m.name.as_deref(), m.maker.as_deref())).collect();
        assert_eq!(
            summary,
            [
                ("192.168.0.169", "host", None, Some("Samsung Electronics Co.,Ltd")),
                ("192.168.0.170", "host", None, None),
                ("192.168.0.171", "mdns", None, None),
                ("192.168.0.172", "mdns", Some("[TV] Office"), None),
            ]
        );
        assert_eq!(got[0].hostname.as_deref(), Some("Samsung.local"));
        assert_eq!(got[1].model.as_deref(), Some("QN65LS03B"));
        assert_eq!(got[3].hostname.as_deref(), Some("tv-den.local"));

        // Another plugin's patterns see only their own hosts; none at all see nothing.
        let miele: Discovery = serde_json::from_value(json!({"host": [{"hostname": "Miele-*"}]})).unwrap();
        let got = scan_matches(&miele, &hosts, &mdns);
        assert_eq!(got.iter().map(|m| m.address.as_str()).collect::<Vec<_>>(), ["192.168.0.24"]);
        assert!(scan_matches(&Discovery::default(), &hosts, &mdns).is_empty());

        // Capped.
        let many: Vec<Host> =
            (1..=100).map(|i| host(&format!("10.0.0.{i}"), Some("Samsung"), Some("Samsung"))).collect();
        assert_eq!(scan_matches(&samsung, &many, &[]).len(), MAX_DEVICES);

        // The scanner answers from its last scans, without scanning.
        let scanner = Scanner::new(true, Retained::default());
        assert!(scanner.scan_matches(&samsung).is_empty());
        scanner.state.lock().network = Some((1, hosts.to_vec()));
        scanner.state.lock().mdns = mdns.to_vec();
        assert_eq!(scanner.scan_matches(&samsung).len(), 4);
        scanner.set_enabled(false);
        assert!(scanner.scan_matches(&samsung).is_empty());
    }

    fn ssdp(st: &str, address: &str) -> SsdpResponse {
        SsdpResponse {
            address: address.into(),
            location: format!("http://{address}/description.xml"),
            search_target: st.into(),
            usn: String::new(),
            server: Some("Linux UPnP/1.0".into()),
            headers: vec![],
        }
    }

    #[test]
    fn matches_what_was_heard_to_the_plugins_it_is_for() {
        let patterns = [
            pattern(
                "hue",
                json!({"mdns": ["_hue._tcp.local."], "ssdp": [{"st": "upnp:rootdevice", "manufacturer": "Signify*"}]}),
            ),
            pattern("sonos", json!({"ssdp": [{"st": "urn:schemas-upnp-org:device:ZonePlayer:1"}]})),
            pattern("zigbee", json!({"usb": [{"vid": "10c4", "pid": "ea60", "description": "*zigbee*"}]})),
            pattern("switchbot", json!({"ble": [{"manufacturer_id": 2409}]})),
            pattern("nothing", json!({"mdns": ["_nope._tcp.local."]})),
            pattern("lifx", json!({"probe": ["lifx"]})),
        ];
        let heard = Heard {
            mdns: vec![MdnsService {
                instance_name: "Philips Hue - 1A2B3C._hue._tcp.local.".into(),
                service_type: "_hue._tcp.local.".into(),
                hostname: "hue.local.".into(),
                addresses: vec!["192.168.1.20".into()],
                port: 443,
                txt: vec![],
            }],
            ssdp: vec![
                (
                    ssdp("upnp:rootdevice", "192.168.1.20"),
                    Some(Description {
                        manufacturer: Some("Signify".into()),
                        model: Some("BSB002".into()),
                        friendly_name: Some("Hue Bridge\n(192.168.1.20)".into()),
                    }),
                ),
                (ssdp("upnp:rootdevice", "192.168.1.30"), None),
                (ssdp("urn:schemas-upnp-org:device:ZonePlayer:1", "192.168.1.40"), None),
            ],
            usb: vec![
                PortInfo {
                    path: "/dev/ttyUSB0".into(),
                    vid: Some(0x10c4),
                    pid: Some(0xea60),
                    serial_number: None,
                    product: Some("Sonoff Zigbee 3.0 USB Dongle Plus".into()),
                },
                PortInfo { path: "/dev/ttyUSB1".into(), vid: Some(0x10c4), pid: Some(0xea60), ..Default::default() },
            ],
            ble: vec![Advertisement {
                address: "AA:BB".into(),
                manufacturer_data: vec![(2409, vec![1])],
                ..Default::default()
            }],
            probed: vec![
                super::super::probes::Probed {
                    probe: "lifx",
                    label: "LIFX d0:73:d5:01:02:03".into(),
                    address: "192.168.1.9".into(),
                    ..Default::default()
                },
                super::super::probes::Probed {
                    probe: "wiz",
                    label: "WiZ".into(),
                    address: "192.168.1.8".into(),
                    ..Default::default()
                },
            ],
            mqtt: vec![],
            http: vec![],
        };
        let found = matches(&patterns, &heard);
        let ids: Vec<&str> = found.iter().map(|f| f.plugin_id.as_str()).collect();
        assert_eq!(ids, ["hue", "sonos", "zigbee", "switchbot", "lifx"]);
        assert_eq!(
            found[4].devices,
            [Device {
                via: Via::Probe,
                label: "LIFX d0:73:d5:01:02:03".into(),
                address: Some("192.168.1.9".into()),
                ..Device::default()
            }]
        );
        // Heard by mDNS and SSDP at one address: one bridge, by the description's name, made
        // printable; the answer without a description doesn't match.
        assert_eq!(
            found[0].devices,
            [Device {
                via: Via::Ssdp,
                label: "Hue Bridge (192.168.1.20)".into(),
                address: Some("192.168.1.20".into()),
                ..Device::default()
            }]
        );
        assert_eq!(found[1].devices[0].label, "Linux UPnP/1.0");
        // Only the stick that says it's Zigbee.
        assert_eq!(found[2].devices.len(), 1);
        assert_eq!(found[3].devices[0].label, "AA:BB");
    }

    #[test]
    fn web_apis_are_found_by_a_key_in_their_json() {
        use super::super::probes::HttpAnswer;
        let elgato = json!({"http": [{"port": 9123, "path": "/elgato/accessory-info", "key": "productName", "value": "Elgato*"}]});
        let patterns = [
            pattern("elgato", elgato),
            pattern("other", json!({"http": [{"port": 9123, "path": "/elgato/accessory-info", "key": "serial"}]})),
            pattern("named", json!({"http": [{"port": 80, "path": "/info", "key": "model"}]})),
        ];
        assert_eq!(
            http_endpoints(&patterns),
            [(80, "/info".to_string()), (9123, "/elgato/accessory-info".to_string())]
        );
        let answer = |d: u8, port: u16, path: &str, json: Value| HttpAnswer {
            address: std::net::Ipv4Addr::new(192, 168, 0, d),
            port,
            path: path.into(),
            json,
        };
        let heard = Heard {
            http: vec![
                // As the light in the house answered.
                answer(
                    170,
                    9123,
                    "/elgato/accessory-info",
                    json!({"productName": "Elgato Key Light", "hardwareBoardType": 53, "firmwareVersion": "1.0.3",
                        "serialNumber": "BW26K1A01687", "displayName": "", "features": ["lights"]}),
                ),
                answer(171, 9123, "/elgato/accessory-info", json!({"productName": "Not a light"})),
                // The same key at another path is another API.
                answer(172, 9123, "/info", json!({"productName": "Elgato Key Light"})),
                answer(173, 80, "/info", json!({"model": ["a", "list"]})),
            ],
            ..Heard::default()
        };
        let found = matches(&patterns, &heard);
        let got: Vec<_> = found
            .iter()
            .flat_map(|f| {
                f.devices.iter().map(|d| (f.plugin_id.as_str(), d.via, d.label.as_str(), d.address.as_deref()))
            })
            .collect();
        assert_eq!(
            got,
            [
                ("elgato", Via::Http, "Elgato Key Light", Some("192.168.0.170")),
                // A key with no text to show: the plugin's name.
                ("named", Via::Http, "NAMED", Some("192.168.0.173")),
            ]
        );
        let many: Vec<Pattern> = (0..MAX_HTTP_ENDPOINTS + 3)
            .map(|i| pattern(&format!("p{i}"), json!({"http": [{"port": 80, "path": format!("/p{i}"), "key": "k"}]})))
            .collect();
        assert_eq!(http_endpoints(&many).len(), MAX_HTTP_ENDPOINTS);
    }

    #[test]
    fn devices_announced_on_the_broker_are_found_by_topic_filter() {
        let patterns = [
            pattern("tasmota", json!({"mqtt": ["tasmota/discovery/+/config"], "probe": ["tasmota"]})),
            pattern("mqtt", json!({"mqtt": ["homeassistant/+/+/config"]})),
        ];
        let heard = Heard {
            mqtt: vec![
                (
                    "tasmota/discovery/A0B1C2D3E4F5/config".into(),
                    br#"{"ip":"192.168.1.50","dn":"Desk lamp","hn":"tasmota-E4F5","mac":"A0B1C2D3E4F5"}"#.to_vec(),
                ),
                // No name and an address that isn't one: the topic level names it.
                ("tasmota/discovery/0A0B0C0D0E0F/config".into(), br#"{"ip":"not an ip"}"#.to_vec()),
                ("tasmota/discovery/A0B1C2D3E4F5/sensors".into(), br#"{"sn":{}}"#.to_vec()),
                (
                    "homeassistant/switch/plug/config".into(),
                    br#"{"name":"Plug","device":{"name":"Garage plug"}}"#.to_vec(),
                ),
            ],
            // The desk lamp answers the probe too, but already uses the broker.
            probed: ["192.168.1.50", "192.168.1.51"]
                .map(|a| super::super::probes::Probed {
                    probe: "tasmota",
                    label: "Kettle".into(),
                    address: a.into(),
                    page: Some(format!("http://{a}/")),
                    setup: Some(Setup { kind: "tasmota", broker: None, locked: false }),
                })
                .to_vec(),
            ..Default::default()
        };
        let found = matches(&patterns, &heard);
        assert_eq!(found.len(), 2);
        let mqtt = |label: &str, address: Option<&str>| Device {
            via: Via::Mqtt,
            label: label.into(),
            address: address.map(Into::into),
            page: address.map(|a| format!("http://{a}/")),
            ..Device::default()
        };
        assert_eq!(
            found[0].devices,
            [
                mqtt("Desk lamp", Some("192.168.1.50")),
                mqtt("0A0B0C0D0E0F", None),
                Device {
                    via: Via::Probe,
                    label: "Kettle".into(),
                    address: Some("192.168.1.51".into()),
                    page: Some("http://192.168.1.51/".into()),
                    setup: Some(Setup { kind: "tasmota", broker: None, locked: false }),
                    set_up: false,
                },
            ]
        );
        assert_eq!(found[1].devices, [mqtt("Garage plug", None)]);
        // Set up: offered for that address only, and once.
        let s = Scanner::new(true, Retained::default());
        s.state.lock().found = found;
        assert_eq!(s.setup_for("192.168.1.50"), None);
        assert!(s.setup_for("192.168.1.51").is_some());
        s.mark_set_up("192.168.1.51");
        assert_eq!(s.setup_for("192.168.1.51"), None);
        assert_eq!(s.view(&BTreeSet::new())["found"][0]["devices"][2]["set_up"], true);
    }

    fn found(id: &str, generic: bool, devices: &[(&str, Option<&str>)]) -> Found {
        Found {
            plugin_id: id.into(),
            name: id.into(),
            devices: devices
                .iter()
                .map(|(label, address)| Device {
                    via: Via::Mdns,
                    label: (*label).into(),
                    address: address.map(Into::into),
                    ..Device::default()
                })
                .collect(),
            generic,
            alongside: vec![],
        }
    }

    /// Plugin id to its devices' addresses (`-` for none).
    fn shown(found: &[Found]) -> Vec<(String, Vec<String>)> {
        found
            .iter()
            .map(|f| {
                let at = f.devices.iter().map(|d| d.address.clone().unwrap_or_else(|| "-".into())).collect();
                (f.plugin_id.clone(), at)
            })
            .collect()
    }

    #[test]
    fn one_plugin_is_suggested_per_device() {
        let all = [
            found(
                "homekit",
                true,
                &[("Smart Bridge 2", Some(".107")), ("PowerView Hub", Some(".171")), ("Eve Energy", Some(".50"))],
            ),
            found("lutron", false, &[("Smart Bridge 2", Some(".107"))]),
            found("powerview", false, &[("PowerView-Hub", Some(".171"))]),
            found("onvif", true, &[("Front door", Some(".60")), ("Garage", Some(".61"))]),
            found("reolink", false, &[("Front door", Some(".60"))]),
            found("heos", false, &[("Receiver", Some(".30"))]),
            found("denon", false, &[("Receiver", Some(".30"))]),
            found("mqtt", true, &[("Garage plug", None)]),
            found("tasmota", false, &[("Kettle", None)]),
        ];
        let with = |installed: &[&str]| {
            let installed: BTreeSet<String> = installed.iter().map(ToString::to_string).collect();
            shown(&suggested(&all, &installed))
        };
        let row = |id: &str, at: &[&str]| (id.to_string(), at.iter().map(ToString::to_string).collect::<Vec<_>>());

        // Nothing installed: a plugin made for the device wins over a generic one; two made for
        // it are both suggested; devices without an address are left alone.
        assert_eq!(
            with(&[]),
            [
                row("homekit", &[".50"]),
                row("lutron", &[".107"]),
                row("powerview", &[".171"]),
                row("onvif", &[".61"]),
                row("reolink", &[".60"]),
                row("heos", &[".30"]),
                row("denon", &[".30"]),
                row("mqtt", &["-"]),
                row("tasmota", &["-"]),
            ]
        );
        // An installed plugin covers its devices: nothing else is suggested for them, and a
        // generic plugin left with no devices is left out.
        assert_eq!(
            with(&["powerview", "lutron", "denon", "homekit"])
                .into_iter()
                .filter(|(id, _)| ["homekit", "heos", "lutron", "powerview"].contains(&id.as_str()))
                .collect::<Vec<_>>(),
            [
                // Installed: kept whole, as its card lists what it found.
                row("homekit", &[".107", ".171", ".50"]),
                row("lutron", &[".107"]),
                row("powerview", &[".171"]),
            ]
        );
        assert_eq!(with(&["reolink"])[3..5], [row("onvif", &[".61"]), row("reolink", &[".60"])]);
        assert!(with(&["reolink", "onvif"]).contains(&row("onvif", &[".60", ".61"])), "installed: kept whole");
        // An installed generic plugin doesn't hide the plugin made for the device.
        assert_eq!(with(&["homekit"])[1..3], [row("lutron", &[".107"]), row("powerview", &[".171"])]);
        // An installed generic plugin does cover its devices for another generic one.
        let two = [found("homekit", true, &[("Hub", Some(".9"))]), found("other", true, &[("Hub", Some(".9"))])];
        assert_eq!(shown(&suggested(&two, &["homekit".to_string()].into())), [row("homekit", &[".9"])]);
    }

    #[test]
    fn plugins_for_other_apps_on_one_console_are_suggested_beside_each_other() {
        let protect =
            Found { alongside: vec!["network".into()], ..found("protect", false, &[("UDM Pro", Some(".1"))]) };
        let all = [
            found("network", false, &[("UDM Pro", Some(".1"))]),
            protect,
            found("other", false, &[("UDM Pro", Some(".1"))]),
            found("onvif", true, &[("UDM Pro", Some(".1"))]),
        ];
        let with = |installed: &[&str]| {
            let installed: BTreeSet<String> = installed.iter().map(ToString::to_string).collect();
            shown(&suggested(&all, &installed)).into_iter().map(|(id, _)| id).collect::<Vec<_>>()
        };
        assert_eq!(with(&[]), ["network", "protect", "other"], "made for it: all suggested, the generic one not");
        // Either one installed leaves the other suggested, whichever names the other.
        assert_eq!(with(&["network"]), ["network", "protect"]);
        assert_eq!(with(&["protect"]), ["network", "protect"]);
        // A plugin that names neither still gives way to an installed one.
        assert_eq!(with(&["other"]), ["other"]);
        // A generic plugin still gives way to both.
        assert_eq!(with(&["onvif"]), ["network", "protect", "other", "onvif"]);
    }

    #[test]
    fn the_bundled_unifi_plugins_find_one_console_together() {
        let patterns = ["unifi", "unifi-protect"].map(bundled);
        let hosts = [super::super::inventory::Host {
            address: "192.168.0.1".into(),
            hostname: Some("UDM-Pro".into()),
            maker: Some("Ubiquiti".into()),
            ..Default::default()
        }];
        let found = host_matches(&patterns, &hosts);
        let ids: Vec<&str> = found.iter().map(|f| f.plugin_id.as_str()).collect();
        assert_eq!(ids, ["runewatt.unifi", "runewatt.unifi_protect"]);
        let installed: BTreeSet<String> = ["runewatt.unifi".to_string()].into();
        assert_eq!(suggested(&found, &installed).len(), 2, "installing Network doesn't hide Protect");
    }

    /// The bundled plugins' own patterns, from their manifests.
    fn bundled(name: &str) -> Pattern {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins")
            .join(name)
            .join("pkg/runewatt-plugin.json");
        let m = runewatt_pkg::Manifest::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        Pattern { id: m.id, name: m.name, discovery: m.discovery.unwrap() }
    }

    #[test]
    fn a_lutron_bridge_and_an_installed_powerview_hub_are_suggested_once() {
        let mdns = |instance: &str, ty: &str, address: &str| MdnsService {
            instance_name: format!("{instance}.{ty}"),
            service_type: ty.into(),
            hostname: format!("{}.local.", instance.replace(' ', "-")),
            addresses: vec![address.into()],
            port: 80,
            txt: vec![],
        };
        // A Smart Bridge that announces itself only over HomeKit, and a PowerView hub over both.
        let heard = Heard {
            mdns: vec![
                mdns("Smart Bridge 2", "_hap._tcp.local.", "192.168.0.107"),
                mdns("PowerView Hub", "_hap._tcp.local.", "192.168.0.171"),
                mdns("PowerView-Hub", "_powerview._tcp.local.", "192.168.0.171"),
            ],
            ..Heard::default()
        };
        let patterns = ["homekit", "lutron", "powerview"].map(bundled);
        let found = matches(&patterns, &heard);
        assert_eq!(
            shown(&found),
            [
                ("runewatt.homekit".to_string(), vec!["192.168.0.107".to_string(), "192.168.0.171".to_string()]),
                ("runewatt.lutron".to_string(), vec!["192.168.0.107".to_string()]),
                ("runewatt.powerview".to_string(), vec!["192.168.0.171".to_string()]),
            ]
        );

        let s = Scanner::new(true, Retained::default());
        let net = super::super::inventory::Heard { mdns: heard.mdns.clone(), ..Default::default() };
        let hosts = super::super::inventory::hosts(&net, &found);
        let raw = |a: &str| hosts.iter().find(|h| h.address == a).unwrap().plugins.len();
        assert_eq!((raw("192.168.0.107"), raw("192.168.0.171")), (2, 2));
        {
            let mut st = s.state.lock();
            st.found = found;
            st.network = Some((1, hosts));
        }
        let installed: BTreeSet<String> = ["runewatt.powerview".to_string()].into();
        let v = s.view(&installed);
        let listed: Vec<(&str, bool, &str)> = v["found"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|f| {
                f["devices"].as_array().unwrap().iter().map(move |d| {
                    (f["plugin_id"].as_str().unwrap(), f["installed"].as_bool().unwrap(), d["label"].as_str().unwrap())
                })
            })
            .collect();
        assert_eq!(
            listed,
            [("runewatt.lutron", false, "Smart Bridge 2"), ("runewatt.powerview", true, "PowerView-Hub")]
        );
        // The Network tab says the same of each host.
        let n = s.network_view(&installed);
        let plugins =
            |a: &str| n["hosts"].as_array().unwrap().iter().find(|h| h["address"] == a).unwrap()["plugins"].clone();
        assert_eq!(plugins("192.168.0.107"), json!(["runewatt.lutron"]));
        assert_eq!(plugins("192.168.0.171"), json!(["runewatt.powerview"]));
        assert_eq!(s.network_host("192.168.0.107", &installed).unwrap().plugins, ["runewatt.lutron"]);
    }

    /// A Caséta Smart Bridge as a real network scan listed it: four mDNS services, one of them
    /// `_lutron._tcp`.
    fn smart_bridge() -> super::super::inventory::Host {
        use super::super::inventory::{Host, Service};
        let mdns = |kind: &str, name: &str, port: u16| Service {
            via: Via::Mdns,
            kind: kind.into(),
            name: Some(name.into()),
            port: Some(port),
            txt: BTreeMap::new(),
        };
        Host {
            address: "192.168.0.107".into(),
            mac: Some("90:70:65:62:b6:f8".into()),
            maker: Some("Texas Instruments".into()),
            name: Some("Smart Bridge 2".into()),
            hostname: Some("Lutron-02bfd152".into()),
            model: Some("Smart Bridge 2".into()),
            kind: HostKind::Hub,
            services: vec![
                mdns("_hap._tcp", "Smart Bridge 2", 4548),
                mdns("_lap._tcp", "LAP Service", 8083),
                mdns("_leap._tcp", "LEAP Service", 8081),
                mdns("_lutron._tcp", "Lutron Status", 22),
            ],
            ..Host::default()
        }
    }

    #[test]
    fn a_network_scan_finds_the_lutron_bridge_by_its_services() {
        let hosts = [smart_bridge()];
        let only_lutron = |mut p: Pattern| {
            p.discovery.mdns.retain(|m| m.service_type() == "_lutron._tcp.local.");
            p
        };
        // By `_lutron._tcp` alone, from the services the network scan heard: the discovery
        // scan's own browse may miss a device that answers slowly.
        let found = host_matches(&[only_lutron(bundled("lutron"))], &hosts);
        assert_eq!(
            found[0].devices,
            [Device {
                via: Via::Mdns,
                label: "Lutron Status".into(),
                address: Some("192.168.0.107".into()),
                ..Device::default()
            }]
        );
        // With every pattern, the first service that matches names it; HomeKit's generic
        // pattern finds it too, and gives way to Lutron.
        let found = host_matches(&["homekit", "lutron"].map(bundled), &hosts);
        assert_eq!(shown(&found).len(), 2);
        assert_eq!(found[1].devices[0].label, "Smart Bridge 2");
        assert_eq!(shown(&suggested(&found, &BTreeSet::new())), [shown(&found)[1].clone()]);
        // A host pattern still names a host by its own name.
        let named = pattern("named", json!({"host": [{"hostname": "Lutron-*"}], "mdns": ["_nope._tcp.local."]}));
        assert_eq!(host_matches(&[named], &hosts)[0].devices[0].via, Via::Host);
    }

    #[test]
    fn an_installed_plugin_no_catalog_lists_brings_its_own_patterns() {
        // Lutron is withheld from the catalog, so no catalog pattern names the bridge's
        // services; installed from a file, its own manifest's patterns do.
        let m = runewatt_pkg::Manifest::from_slice(
            &std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/lutron/pkg/runewatt-plugin.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let p = own_pattern(&m).unwrap();
        assert_eq!(p.id, "runewatt.lutron");
        assert_eq!(host_matches(&[p], &[smart_bridge()])[0].devices[0].address.as_deref(), Some("192.168.0.107"));
        // A manifest without patterns, or with ones this server won't take, brings none.
        let mut bare = m.clone();
        bare.discovery = None;
        assert!(own_pattern(&bare).is_none());
        bare.discovery =
            Some(serde_json::from_value(json!({"mdns": [{"type": "_hap._tcp.local.", "name": "*"}]})).unwrap());
        assert!(own_pattern(&bare).is_none());
    }

    #[test]
    fn tasmota_is_pointed_at_the_broker_in_one_backlog() {
        let login = |u: &str, p: &str| Login { port: 1883, username: u.into(), password: p.into() };
        assert_eq!(
            tasmota_backlog("192.168.1.10", &login("runewatt", "s3cret pass")).unwrap(),
            "Backlog SetOption3 1; SetOption19 0; MqttUser runewatt; MqttPassword s3cret pass; MqttPort 1883; MqttHost 192.168.1.10"
        );
        for bad in ["a;b", " lead", "1"] {
            assert!(tasmota_backlog("192.168.1.10", &login("runewatt", bad)).is_err(), "{bad}");
        }
        assert_eq!(tasmota_reply(200, br#"{"MqttHost":"192.168.1.10"}"#), Ok(()));
        assert_eq!(tasmota_reply(401, br#"{"WARNING":"Need user=<username>&password=<password>"}"#), Err(true));
        assert_eq!(tasmota_reply(200, br#"{"WARNING":"Need user=<username>&password=<password>"}"#), Err(true));
        assert_eq!(tasmota_reply(404, b"<html>"), Err(false));
    }

    #[test]
    fn web_pages_from_mdns() {
        let s = |ty: &str, port| MdnsService { service_type: ty.into(), port, ..Default::default() };
        assert_eq!(web_page(&s("_http._tcp.local.", 8080), "192.168.1.4").as_deref(), Some("http://192.168.1.4:8080/"));
        assert_eq!(web_page(&s("_shelly._tcp.local.", 0), "192.168.1.5").as_deref(), Some("http://192.168.1.5/"));
        assert_eq!(web_page(&s("_http._tcp", 80), "fe80::1").as_deref(), Some("http://[fe80::1]/"));
        assert_eq!(web_page(&s("_hap._tcp.local.", 80), "192.168.1.6"), None);
    }

    #[test]
    fn takes_patterns_from_the_newest_release_and_the_first_catalog() {
        let index = |id: &str, versions: Value| -> Index {
            serde_json::from_value(json!({"index_version": runewatt_pkg::index::INDEX_VERSION, "name": "test", "plugins": [{"id": id, "name": "Hue", "versions": versions}]})).unwrap()
        };
        let v = |version: &str, d: Value, yanked: bool| json!({"version": version, "api": "0.1.0", "source": {"type": "https", "url": "https://x/p.rwp"}, "package_sha256": "sha256:00", "manifest_digest": "sha256:00", "yanked": yanked, "discovery": d});
        let a = index(
            "hue",
            json!([
                v("1.0.0", json!({"mdns": ["_old._tcp.local."]}), false),
                v("1.1.0", json!({"mdns": ["_hue._tcp.local."]}), false),
                v("2.0.0", json!({"mdns": ["_bad._tcp.local."]}), true)
            ]),
        );
        let b = index("hue", json!([v("9.0.0", json!({"mdns": ["_other._tcp.local."]}), false)]));
        let p = patterns([&a, &b]);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].discovery.mdns[0].service_type(), "_hue._tcp.local.");
    }

    #[test]
    fn installed_plugins_keep_their_fixed_ports() {
        let mut p = [pattern("govee", json!({"probe": ["govee"]})), pattern("lifx", json!({"probe": ["lifx"]}))];
        skip_held_ports(&mut p, &["govee".to_string(), "lifx".to_string()].into());
        assert!(p[0].discovery.probe.is_empty());
        // LIFX answers to whoever asked: nothing held.
        assert_eq!(p[1].discovery.probe, ["lifx"]);
    }

    #[test]
    fn reads_a_device_description() {
        let xml = r#"<?xml version="1.0"?><root><specVersion><major>1</major></specVersion><device>
            <deviceType>urn:schemas-upnp-org:device:Basic:1</deviceType>
            <friendlyName>Living room &amp; kitchen</friendlyName>
            <manufacturer>Signify</manufacturer><modelName> Philips hue bridge 2015 </modelName></device></root>"#;
        assert_eq!(
            parse_description(xml),
            Description {
                manufacturer: Some("Signify".into()),
                model: Some("Philips hue bridge 2015".into()),
                friendly_name: Some("Living room & kitchen".into()),
            }
        );
        assert_eq!(parse_description("not xml"), Description::default());
    }

    #[test]
    fn labels_are_printable_and_short() {
        assert_eq!(label(" a\u{7}b\n c "), "a b c");
        assert_eq!(label(&"x".repeat(200)).chars().count(), MAX_LABEL + 1);
    }

    #[tokio::test]
    async fn turned_off_it_neither_scans_nor_remembers() {
        let s = Scanner::new(false, Retained::default());
        s.scan(|| panic!("no patterns asked for when off"), 1, false).await;
        assert_eq!(s.view(&BTreeSet::new())["scanned_at"], Value::Null);
        s.set_enabled(true);
        s.scan(Vec::new, 7, false).await;
        assert_eq!(s.view(&BTreeSet::new())["scanned_at"], 7);
        s.set_enabled(false);
        assert_eq!(s.view(&BTreeSet::new())["scanned_at"], Value::Null);
    }
}
