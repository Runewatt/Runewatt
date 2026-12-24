//! Everything on the network, for the Network tab (`runewatt/plugins/network`): each host
//! this machine can see, with its MAC address and who made it, its names, what it
//! advertises over mDNS and SSDP, which plugins found it and its web page.
//!
//! Only when someone asks. A scan nudges every address on the networks around this machine to
//! answer ARP (one empty datagram each), asks mDNS which service types answer and browses
//! them all, searches SSDP for everything and reads the descriptions that answer points at
//! (only from the device that answered), then reads the neighbor table and looks up each
//! address's name in DNS. Nothing leaves the network.

use super::discovery::{self, Description, Found, Via};
use runewatt_lan::consoles::{self, Console};
use runewatt_lan::{LiveNet, MdnsService, Network, SsdpResponse, oui, sysnet};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;
use std::time::Duration;

const TYPES_WAIT: Duration = Duration::from_secs(2);
const MDNS_WAIT: Duration = Duration::from_secs(3);
const SSDP_WAIT: Duration = Duration::from_secs(3);
const ARP_SETTLE: Duration = Duration::from_millis(2500);
const CONSOLES_WAIT: Duration = Duration::from_secs(3);
const MAX_TYPES: usize = 64;
const MAX_HOSTS: usize = 512;
const MAX_DESCRIPTIONS: usize = 64;
const MAX_SERVICES: usize = 24;
const DNS_PARALLEL: usize = 32;

/// Service types browsed even when the meta-query goes unanswered (some responders don't
/// answer it): the ones homes have most.
pub const COMMON_TYPES: [&str; 41] = [
    "_airplay._tcp",
    "_raop._tcp",
    "_googlecast._tcp",
    "_spotify-connect._tcp",
    "_sonos._tcp",
    "_hap._tcp",
    "_hap._udp",
    "_matter._tcp",
    "_matterc._udp",
    "_meshcop._udp",
    "_homekit._tcp",
    "_companion-link._tcp",
    "_apple-mobdev2._tcp",
    "_device-info._tcp",
    "_ipp._tcp",
    "_ipps._tcp",
    "_printer._tcp",
    "_pdl-datastream._tcp",
    "_uscan._tcp",
    "_scanner._tcp",
    "_smb._tcp",
    "_afpovertcp._tcp",
    "_adisk._tcp",
    "_nfs._tcp",
    "_ssh._tcp",
    "_sftp-ssh._tcp",
    "_rfb._tcp",
    "_workstation._tcp",
    "_http._tcp",
    "_https._tcp",
    "_esphomelib._tcp",
    "_hue._tcp",
    "_shelly._tcp",
    "_wled._tcp",
    "_home-assistant._tcp",
    "_mqtt._tcp",
    "_amzn-wplay._tcp",
    "_androidtvremote2._tcp",
    "_nvstream._tcp",
    "_axis-video._tcp",
    "_nut._tcp",
];

/// What a host is, as far as what it announced tells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum HostKind {
    /// The machine Runewatt runs on.
    This,
    Router,
    Printer,
    Camera,
    Game,
    Tv,
    Speaker,
    Media,
    Storage,
    Hub,
    Light,
    Smart,
    Computer,
    /// A phone, a tablet or a watch.
    Personal,
    #[default]
    Unknown,
}

/// One host on the network.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "NetworkHost"))]
pub struct Host {
    pub address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub mac: Option<String>,
    /// Who made its network card, from the MAC address.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub maker: Option<String>,
    /// Its MAC address is one it made up (phones and computers do, for privacy).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub private_mac: bool,
    /// What it calls itself (untrusted text, made printable).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub name: Option<String>,
    /// Its mDNS host name or its name in DNS.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub hostname: Option<String>,
    /// Maker and model, as it said them.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub model: Option<String>,
    /// A guess at what it is.
    pub kind: HostKind,
    pub services: Vec<Service>,
    /// The catalog plugins the last discovery scan found here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<String>>"))]
    pub plugins: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub page: Option<String>,
    /// A game console or Steam: what it said about itself (on or resting, what it's playing).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub console: Option<Console>,
    /// Virtual-network evidence, kept separate from the device's type.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub network: Option<HostNetwork>,
}

/// The virtual network a host is on.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct HostNetwork {
    #[cfg_attr(test, ts(type = "'container' | 'vpn' | 'virtual'"))]
    pub kind: &'static str,
    /// How it was told: by this machine's own interface, or by the MAC address.
    #[cfg_attr(test, ts(type = "'interface' | 'mac'"))]
    pub evidence: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub interface: Option<String>,
}

/// One thing a host advertises.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "HostService"))]
pub struct Service {
    /// Heard by mDNS or SSDP.
    pub via: Via,
    /// The mDNS service type without `.local.` (`_airplay._tcp`), or the SSDP device or
    /// service type (`urn:schemas-upnp-org:device:MediaRenderer:1`).
    #[serde(rename = "type")]
    pub kind: String,
    /// Its instance name (mDNS) or friendly name (SSDP).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub port: Option<u16>,
    /// Its mDNS TXT record (model ids, firmware versions, …), at most 16 entries.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, ts(optional, type = "Record<string, string>"))]
    pub txt: BTreeMap<String, String>,
}

/// What one network scan heard.
#[derive(Default)]
pub struct Heard {
    pub neighbors: Vec<(Ipv4Addr, [u8; 6])>,
    pub mdns: Vec<MdnsService>,
    pub ssdp: Vec<(SsdpResponse, Option<Description>)>,
    pub names: BTreeMap<Ipv4Addr, String>,
    pub own: Vec<Ipv4Addr>,
    pub gateways: Vec<Ipv4Addr>,
    pub consoles: Vec<Console>,
    pub interfaces: Vec<sysnet::InterfaceNetwork>,
}

fn v4(s: &str) -> Option<Ipv4Addr> {
    s.parse::<Ipv4Addr>().ok().filter(Ipv4Addr::is_private)
}

fn short_type(ty: &str) -> String {
    ty.trim_end_matches('.').trim_end_matches(".local").to_ascii_lowercase()
}

/// Listen to everything, nudge the neighbors, then read the table and the names.
pub async fn listen() -> Heard {
    let mut heard = tokio::task::spawn_blocking(|| {
        std::thread::scope(|s| {
            let around = sysnet::subnet_hosts();
            let asked = around.clone();
            let wake = s.spawn(move || sysnet::wake_neighbors(&around, ARP_SETTLE));
            let consoles = s.spawn(move || consoles::discover(&asked, CONSOLES_WAIT));
            let ssdp = s.spawn(|| LiveNet::new().search_ssdp("ssdp:all", SSDP_WAIT));
            let mut types: BTreeSet<String> =
                runewatt_lan::live::mdns_service_types(TYPES_WAIT).iter().map(|t| short_type(t)).collect();
            types.extend(COMMON_TYPES.iter().map(ToString::to_string));
            let types: Vec<String> = types.into_iter().take(MAX_TYPES).map(|t| format!("{t}.local.")).collect();
            let mdns: Vec<MdnsService> = std::thread::scope(|s| {
                let handles: Vec<_> =
                    types.iter().map(|t| s.spawn(move || LiveNet::new().browse_mdns(t, MDNS_WAIT))).collect();
                handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
            });
            let ssdp = ssdp.join().unwrap_or_default();
            let _ = wake.join();
            let consoles = consoles.join().unwrap_or_default();
            let own = sysnet::self_ips()
                .into_iter()
                .filter_map(|ip| match ip {
                    std::net::IpAddr::V4(a) => Some(a),
                    _ => None,
                })
                .collect();
            let gateways = sysnet::gateways()
                .into_iter()
                .filter_map(|ip| match ip {
                    std::net::IpAddr::V4(a) => Some(a),
                    _ => None,
                })
                .collect();
            Heard {
                interfaces: sysnet::interface_networks(),
                neighbors: sysnet::neighbor_table(),
                mdns,
                ssdp: ssdp.into_iter().map(|r| (r, None)).collect(),
                names: BTreeMap::new(),
                own,
                gateways,
                consoles,
            }
        })
    })
    .await
    .unwrap_or_default();
    if let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
    {
        let mut fetched: BTreeMap<String, Option<Description>> = BTreeMap::new();
        for (r, desc) in &mut heard.ssdp {
            if !fetched.contains_key(&r.location) && fetched.len() < MAX_DESCRIPTIONS {
                let d = discovery::describe(&client, r).await;
                fetched.insert(r.location.clone(), d);
            }
            *desc = fetched.get(&r.location).cloned().flatten();
        }
    }
    let addresses: Vec<Ipv4Addr> = addresses(&heard).into_iter().take(MAX_HOSTS).collect();
    heard.names = tokio::task::spawn_blocking(move || names(&addresses)).await.unwrap_or_default();
    heard
}

/// Every private IPv4 address heard, in order.
fn addresses(heard: &Heard) -> BTreeSet<Ipv4Addr> {
    let mut out: BTreeSet<Ipv4Addr> = heard.neighbors.iter().map(|(ip, _)| *ip).collect();
    out.extend(heard.mdns.iter().flat_map(|s| s.addresses.iter().filter_map(|a| v4(a))));
    out.extend(heard.ssdp.iter().filter_map(|(r, _)| v4(&r.address)));
    out.extend(heard.own.iter().filter(|ip| ip.is_private()));
    out.extend(heard.consoles.iter().map(|c| c.address).filter(Ipv4Addr::is_private));
    out
}

/// Each address's name in DNS (the router often knows the names devices asked DHCP for).
fn names(addresses: &[Ipv4Addr]) -> BTreeMap<Ipv4Addr, String> {
    let mut out = BTreeMap::new();
    for chunk in addresses.chunks(DNS_PARALLEL) {
        std::thread::scope(|s| {
            let handles: Vec<_> = chunk.iter().map(|ip| (*ip, s.spawn(move || reverse_name(*ip)))).collect();
            for (ip, h) in handles {
                if let Ok(Some(n)) = h.join() {
                    out.insert(ip, n);
                }
            }
        });
    }
    out
}

#[cfg(unix)]
#[allow(unsafe_code, reason = "getnameinfo(3): the only reverse lookup that uses the system's resolver")]
fn reverse_name(ip: Ipv4Addr) -> Option<String> {
    // SAFETY: `sin` is a zeroed sockaddr_in with its family, address and length set, `host` is
    // a buffer of the length passed, and getnameinfo writes at most that many bytes, ending
    // with a NUL on success.
    unsafe {
        let mut sin: libc::sockaddr_in = std::mem::zeroed();
        sin.sin_family = libc::AF_INET as libc::sa_family_t;
        sin.sin_addr = libc::in_addr { s_addr: u32::from_ne_bytes(ip.octets()) };
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        {
            sin.sin_len = size_of::<libc::sockaddr_in>() as u8;
        }
        let mut host = [0 as libc::c_char; 256];
        let rc = libc::getnameinfo(
            (&raw const sin).cast::<libc::sockaddr>(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
            host.as_mut_ptr(),
            host.len() as libc::socklen_t,
            std::ptr::null_mut(),
            0,
            libc::NI_NAMEREQD,
        );
        if rc != 0 {
            return None;
        }
        let name = std::ffi::CStr::from_ptr(host.as_ptr()).to_string_lossy().into_owned();
        dns_name(&name)
    }
}

#[cfg(not(unix))]
fn reverse_name(_ip: Ipv4Addr) -> Option<String> {
    None
}

/// A DNS name worth showing: printable, not the address spelled backwards.
#[cfg(any(unix, test))]
fn dns_name(name: &str) -> Option<String> {
    let name = name.trim_end_matches('.');
    let lower = name.to_ascii_lowercase();
    if name.is_empty() || lower.ends_with(".in-addr.arpa") || name.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    Some(discovery::label(name))
}

fn txt<'a>(s: &'a MdnsService, key: &str) -> Option<&'a str> {
    s.txt.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str()).filter(|v| !v.trim().is_empty())
}

/// Build the host list from what was heard and what discovery found.
pub fn hosts(heard: &Heard, found: &[Found]) -> Vec<Host> {
    let mut by: BTreeMap<Ipv4Addr, Host> = BTreeMap::new();
    for ip in addresses(heard).into_iter().take(MAX_HOSTS) {
        by.insert(ip, Host { address: ip.to_string(), ..Host::default() });
    }
    for (ip, mac) in &heard.neighbors {
        if let Some(h) = by.get_mut(ip) {
            h.mac = Some(oui::format(*mac));
            h.private_mac = oui::is_private(*mac);
            h.maker = oui::maker(*mac).map(str::to_owned);
        }
    }
    // SSDP: friendly names and models from the descriptions.
    for (r, desc) in &heard.ssdp {
        let Some(h) = v4(&r.address).and_then(|ip| by.get_mut(&ip)) else { continue };
        let desc = desc.clone().unwrap_or_default();
        if h.name.is_none() {
            h.name = desc.friendly_name.as_deref().map(discovery::label);
        }
        if h.model.is_none() {
            let m = [desc.manufacturer.as_deref(), desc.model.as_deref()].into_iter().flatten().collect::<Vec<_>>();
            if !m.is_empty() {
                h.model = Some(discovery::label(&m.join(" ")));
            }
        }
        let kind = r.search_target.clone();
        if kind != "upnp:rootdevice" && !kind.starts_with("uuid:") && !h.services.iter().any(|s| s.kind == kind) {
            h.services.push(Service {
                via: Via::Ssdp,
                kind,
                name: desc.friendly_name.as_deref().map(discovery::label),
                port: None,
                txt: BTreeMap::new(),
            });
        }
    }
    // mDNS: what each host advertises, its host name, the best instance name and its model.
    for s in &heard.mdns {
        let ty = short_type(&s.service_type);
        let instance = discovery::label(discovery::instance(s));
        for ip in s.addresses.iter().filter_map(|a| v4(a)) {
            let Some(h) = by.get_mut(&ip) else { continue };
            if h.hostname.is_none() {
                let hn = s.hostname.trim_end_matches('.').trim_end_matches(".local");
                if !hn.is_empty() {
                    h.hostname = Some(discovery::label(hn));
                }
            }
            let cast = if ty == "_googlecast._tcp" { txt(s, "fn").map(discovery::label) } else { None };
            let named = cast.or_else(|| {
                // A raop instance is `MAC@Name`.
                let i = instance.split_once('@').map_or(instance.as_str(), |(_, n)| n);
                (!i.is_empty()).then(|| i.to_owned())
            });
            let better =
                matches!(ty.as_str(), "_googlecast._tcp" | "_airplay._tcp" | "_device-info._tcp" | "_sonos._tcp");
            if h.name.is_none() || (better && named.is_some() && !h.services.iter().any(|x| x.via == Via::Ssdp)) {
                h.name = named.clone().or(h.name.take());
            }
            if h.model.is_none() {
                h.model = ["md", "model", "ty", "usb_MDL"].iter().find_map(|k| txt(s, k)).map(discovery::label);
            }
            if h.page.is_none() {
                h.page = discovery::web_page(s, &ip.to_string());
            }
            if !h.services.iter().any(|x| x.kind == ty) && h.services.len() < MAX_SERVICES {
                let txt = s.txt.iter().take(16).map(|(k, v)| (discovery::label(k), discovery::label(v))).collect();
                h.services.push(Service {
                    via: Via::Mdns,
                    kind: ty.clone(),
                    name: Some(instance.clone()),
                    port: Some(s.port),
                    txt,
                });
            }
        }
    }
    // Consoles name themselves as their owner set them; a PlayStation or Xbox wins over Steam.
    for c in &heard.consoles {
        let Some(h) = by.get_mut(&c.address) else { continue };
        if h.console.as_ref().is_some_and(|o| o.platform != "steam") {
            continue;
        }
        if c.name.is_some() && (h.name.is_none() || c.platform != "steam") {
            h.name.clone_from(&c.name);
        }
        if h.model.is_none() || c.platform != "steam" {
            h.model = Some(c.model.clone());
        }
        h.console = Some(c.clone());
    }
    for (ip, n) in &heard.names {
        if let Some(h) = by.get_mut(ip)
            && h.hostname.is_none()
        {
            h.hostname = Some(n.clone());
        }
    }
    for f in found {
        for d in &f.devices {
            let Some(ip) = d.address.as_deref().and_then(v4) else { continue };
            let Some(h) = by.get_mut(&ip) else { continue };
            if !h.plugins.contains(&f.plugin_id) {
                h.plugins.push(f.plugin_id.clone());
            }
            if h.page.is_none() {
                h.page.clone_from(&d.page);
            }
            if h.name.is_none() && !d.label.is_empty() {
                h.name = Some(d.label.clone());
            }
        }
    }
    let mut out: Vec<Host> = by.into_values().collect();
    for h in &mut out {
        let ip: Ipv4Addr = h.address.parse().unwrap_or(Ipv4Addr::UNSPECIFIED);
        h.network = sysnet::virtual_network(ip, &heard.interfaces).map(|(kind, name)| HostNetwork {
            kind,
            evidence: "interface",
            interface: Some(discovery::label(name)),
        });
        // Older Docker bridges encoded the container IP in a locally administered MAC.
        // This is only a hint, not proof; newer Docker versions may use unrelated MACs.
        if h.network.is_none()
            && heard.neighbors.iter().any(|(a, mac)| *a == ip && mac[..2] == [0x02, 0x42] && mac[2..] == ip.octets())
        {
            h.network = Some(HostNetwork { kind: "container", evidence: "mac", interface: None });
        }
        h.kind = kind(h, heard.own.contains(&ip), heard.gateways.contains(&ip));
    }
    out
}

/// A guess at what a host is, from what it advertises, its maker and its plugins.
pub fn kind(h: &Host, own: bool, gateway: bool) -> HostKind {
    let has = |t: &str| h.services.iter().any(|s| s.kind.eq_ignore_ascii_case(t));
    let ssdp = |part: &str| h.services.iter().any(|s| s.via == Via::Ssdp && s.kind.contains(part));
    // Catalog ids are reverse-DNS (`runewatt.hue`); the last part names the plugin.
    let plugin = |ids: &[&str]| h.plugins.iter().any(|p| ids.contains(&p.rsplit('.').next().unwrap_or(p)));
    let maker = |names: &[&str]| h.maker.as_deref().is_some_and(|m| names.iter().any(|n| m.contains(n)));
    let console = h.console.as_ref();
    if own {
        HostKind::This
    } else if console.is_some_and(|c| c.platform != "steam" || c.model == "Steam Deck") {
        HostKind::Game
    } else if console.is_some() {
        HostKind::Computer
    } else if gateway || ssdp(":InternetGatewayDevice:") || ssdp(":WANDevice:") {
        HostKind::Router
    } else if has("_ipp._tcp")
        || has("_ipps._tcp")
        || has("_printer._tcp")
        || has("_pdl-datastream._tcp")
        || ssdp(":Printer:")
        || plugin(&["ipp"])
    {
        HostKind::Printer
    } else if has("_axis-video._tcp") || plugin(&["onvif", "rtsp-camera", "unifi"]) && !has("_http._tcp") {
        HostKind::Camera
    } else if maker(&["Nintendo", "Sony Interactive", "Valve"]) {
        HostKind::Game
    } else if has("_androidtvremote2._tcp")
        || has("_amzn-wplay._tcp")
        || plugin(&["samsung-tv", "webos", "bravia", "roku", "jvc-projector"])
        || ssdp("dial-multiscreen-org")
    {
        HostKind::Tv
    } else if has("_sonos._tcp")
        || has("_spotify-connect._tcp")
        || ssdp(":ZonePlayer:")
        || plugin(&["sonos", "heos", "musiccast"])
    {
        HostKind::Speaker
    } else if has("_googlecast._tcp") || has("_airplay._tcp") || has("_raop._tcp") || ssdp(":MediaRenderer:") {
        HostKind::Media
    } else if has("_adisk._tcp") || has("_afpovertcp._tcp") || has("_nfs._tcp") || maker(&["Synology", "QNAP"]) {
        HostKind::Storage
    } else if has("_hue._tcp")
        || has("_home-assistant._tcp")
        || has("_mqtt._tcp")
        || has("_meshcop._udp")
        || plugin(&["hue", "lutron", "powerview", "sofabaton", "homekit", "ir"])
        || maker(&["BroadLink", "Broadlink", "Global Cache"])
    {
        HostKind::Hub
    } else if has("_wled._tcp") || plugin(&["lifx", "wiz", "nanoleaf", "yeelight", "wled", "govee"]) {
        HostKind::Light
    } else if has("_hap._tcp")
        || has("_hap._udp")
        || has("_matter._tcp")
        || has("_esphomelib._tcp")
        || has("_shelly._tcp")
        || maker(&["Espressif", "Tuya", "Shelly", "Allterco"])
        || plugin(&["tasmota", "shelly", "esphome", "tuya", "switchbot", "wiz", "kasa"])
    {
        HostKind::Smart
    } else if has("_apple-mobdev2._tcp") || h.private_mac && h.services.is_empty() && h.network.is_none() {
        HostKind::Personal
    } else if has("_ssh._tcp")
        || has("_sftp-ssh._tcp")
        || has("_rfb._tcp")
        || has("_workstation._tcp")
        || has("_smb._tcp")
        || has("_companion-link._tcp")
        || maker(&["Raspberry Pi", "Intel", "Dell", "Lenovo", "ASUSTek", "Micro-Star"])
    {
        HostKind::Computer
    } else {
        HostKind::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mdns(ty: &str, name: &str, host: &str, ip: &str, port: u16, txt: &[(&str, &str)]) -> MdnsService {
        MdnsService {
            instance_name: format!("{name}.{ty}.local."),
            service_type: format!("{ty}.local."),
            hostname: format!("{host}.local."),
            addresses: vec![ip.into()],
            port,
            txt: txt.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        }
    }

    #[test]
    fn hosts_are_named_and_guessed_from_what_they_advertise() {
        let heard = Heard {
            interfaces: vec![],
            neighbors: vec![
                (Ipv4Addr::new(192, 168, 1, 1), [0x00, 0x1a, 0x11, 1, 2, 3]),
                (Ipv4Addr::new(192, 168, 1, 20), [0x5c, 0xcf, 0x7f, 1, 2, 3]),
                (Ipv4Addr::new(192, 168, 1, 30), [0xda, 0xa1, 0x19, 1, 2, 3]),
                (Ipv4Addr::new(192, 168, 1, 40), [0x00, 0x17, 0x88, 1, 2, 3]),
            ],
            mdns: vec![
                mdns(
                    "_googlecast._tcp",
                    "Chromecast-abc123",
                    "abc123",
                    "192.168.1.50",
                    8009,
                    &[("fn", "Living Room TV"), ("md", "Chromecast")],
                ),
                mdns("_http._tcp", "Office Printer", "printer", "192.168.1.60", 8080, &[]),
                mdns("_ipp._tcp", "Office Printer", "printer", "192.168.1.60", 631, &[("ty", "HP LaserJet")]),
                mdns("_hue._tcp", "Hue Bridge - 1A2B", "hue", "192.168.1.40", 443, &[]),
                mdns("_raop._tcp", "A1B2C3D4E5F6@Kitchen", "kitchen", "192.168.1.70", 7000, &[]),
                mdns("_hap._tcp", "Plug", "plug", "8.8.8.8", 80, &[]),
            ],
            ssdp: vec![(
                SsdpResponse {
                    address: "192.168.1.1".into(),
                    location: "http://192.168.1.1:5000/desc.xml".into(),
                    search_target: "urn:schemas-upnp-org:device:InternetGatewayDevice:1".into(),
                    usn: "uuid:x".into(),
                    server: None,
                    headers: vec![],
                },
                Some(Description {
                    manufacturer: Some("Acme".into()),
                    model: Some("R1".into()),
                    friendly_name: Some("Home router".into()),
                }),
            )],
            names: [(Ipv4Addr::new(192, 168, 1, 20), "esp-plug.lan".to_string())].into(),
            own: vec![Ipv4Addr::new(192, 168, 1, 10)],
            gateways: vec![],
            consoles: vec![
                Console {
                    address: Ipv4Addr::new(192, 168, 1, 80),
                    platform: "playstation",
                    model: "PS5".into(),
                    name: Some("Living Room PS5".into()),
                    state: "standby",
                    ..Default::default()
                },
                Console {
                    address: Ipv4Addr::new(192, 168, 1, 81),
                    platform: "steam",
                    model: "Steam Deck".into(),
                    name: Some("steamdeck".into()),
                    state: "on",
                    in_game: true,
                    ..Default::default()
                },
                Console {
                    address: Ipv4Addr::new(192, 168, 1, 70),
                    platform: "steam",
                    model: "Steam on Windows".into(),
                    name: Some("GAMING-PC".into()),
                    state: "on",
                    ..Default::default()
                },
            ],
        };
        let found = vec![Found {
            plugin_id: "tasmota".into(),
            name: "Tasmota".into(),
            devices: vec![discovery::Device {
                via: Via::Probe,
                label: "Desk lamp".into(),
                address: Some("192.168.1.20".into()),
                page: Some("http://192.168.1.20/".into()),
                ..Default::default()
            }],
            generic: false,
            alongside: vec![],
        }];
        let hosts = hosts(&heard, &found);
        let by = |ip: &str| hosts.iter().find(|h| h.address == ip).unwrap();
        assert_eq!(hosts.len(), 10, "the public address is left out");
        let ps = by("192.168.1.80");
        assert_eq!(
            (ps.kind, ps.name.as_deref(), ps.model.as_deref()),
            (HostKind::Game, Some("Living Room PS5"), Some("PS5"))
        );
        assert_eq!(ps.console.as_ref().map(|c| c.state), Some("standby"));
        assert_eq!(by("192.168.1.81").kind, HostKind::Game);
        let pc = by("192.168.1.70");
        assert_eq!((pc.kind, pc.model.as_deref()), (HostKind::Computer, Some("Steam on Windows")));
        let r = by("192.168.1.1");
        assert_eq!(
            (r.kind, r.name.as_deref(), r.model.as_deref(), r.maker.as_deref()),
            (HostKind::Router, Some("Home router"), Some("Acme R1"), Some("Google"))
        );
        assert_eq!(by("192.168.1.10").kind, HostKind::This);
        let plug = by("192.168.1.20");
        assert_eq!(
            (plug.kind, plug.name.as_deref(), plug.hostname.as_deref()),
            (HostKind::Smart, Some("Desk lamp"), Some("esp-plug.lan"))
        );
        assert_eq!(
            (plug.plugins.clone(), plug.page.as_deref()),
            (vec!["tasmota".to_string()], Some("http://192.168.1.20/"))
        );
        let phone = by("192.168.1.30");
        assert!(phone.private_mac && phone.maker.is_none());
        assert_eq!(phone.kind, HostKind::Personal);
        assert_eq!(by("192.168.1.40").kind, HostKind::Hub);
        let cast = by("192.168.1.50");
        assert_eq!(
            (cast.kind, cast.name.as_deref(), cast.model.as_deref(), cast.hostname.as_deref()),
            (HostKind::Media, Some("Living Room TV"), Some("Chromecast"), Some("abc123"))
        );
        let printer = by("192.168.1.60");
        assert_eq!(
            (printer.kind, printer.page.as_deref(), printer.model.as_deref()),
            (HostKind::Printer, Some("http://192.168.1.60:8080/"), Some("HP LaserJet"))
        );
        assert_eq!(printer.services.iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(), ["_http._tcp", "_ipp._tcp"]);
        assert_eq!(by("192.168.1.70").name.as_deref(), Some("Kitchen"), "Steam doesn't rename a named host");
    }

    #[test]
    fn catalog_ids_and_ir_blasters_guess_the_kind() {
        let with = |plugins: &[&str], maker: Option<&str>| Host {
            plugins: plugins.iter().map(ToString::to_string).collect(),
            maker: maker.map(str::to_string),
            ..Host::default()
        };
        let kind = |h: &Host| kind(h, false, false);
        assert_eq!(kind(&with(&["runewatt.sofabaton"], None)), HostKind::Hub);
        assert_eq!(kind(&with(&["runewatt.wled"], None)), HostKind::Light);
        assert_eq!(kind(&with(&["runewatt.ir"], None)), HostKind::Hub);
        assert_eq!(kind(&with(&["runewatt.kasa"], Some("TP-LINK TECHNOLOGIES"))), HostKind::Smart);
        assert_eq!(kind(&with(&[], Some("Hangzhou BroadLink Technology"))), HostKind::Hub);
        assert_eq!(kind(&with(&[], Some("Global Cache"))), HostKind::Hub);
        assert_eq!(kind(&with(&["dev.example.irrigation"], None)), HostKind::Unknown);
    }

    #[test]
    fn container_evidence_does_not_hide_hosts_or_turn_every_private_mac_into_a_phone() {
        let heard = Heard {
            neighbors: vec![
                ("172.20.0.4".parse().unwrap(), [0x02, 0x42, 172, 20, 0, 4]),
                ("172.21.0.4".parse().unwrap(), [0x02, 0x42, 1, 2, 3, 4]),
                ("10.0.0.9".parse().unwrap(), [0x02, 0x42, 10, 0, 0, 9]),
            ],
            interfaces: vec![sysnet::InterfaceNetwork {
                name: "br-test".into(),
                address: "172.20.0.1".parse().unwrap(),
                netmask: "255.255.0.0".parse().unwrap(),
            }],
            own: vec!["192.168.1.2".parse().unwrap(), "172.20.0.1".parse().unwrap()],
            ..Default::default()
        };
        let hosts = hosts(&heard, &[]);
        let by = |address| hosts.iter().find(|h| h.address == address).unwrap();
        assert_eq!(by("172.20.0.4").network.as_ref().unwrap().evidence, "interface");
        assert_eq!(by("172.20.0.4").kind, HostKind::Unknown);
        assert!(by("172.21.0.4").network.is_none());
        assert_eq!(by("10.0.0.9").network.as_ref().unwrap().evidence, "mac");
        assert_eq!(
            hosts.iter().filter(|h| h.kind == HostKind::This).count(),
            2,
            "keep every own address for probe safety"
        );
    }

    #[test]
    fn dns_names_skip_the_reversed_address() {
        assert_eq!(dns_name("tv.lan."), Some("tv.lan".into()));
        assert_eq!(dns_name("20.1.168.192.in-addr.arpa"), None);
        assert_eq!(dns_name("192.168.1.20"), None);
        assert_eq!(dns_name(""), None);
    }
}
