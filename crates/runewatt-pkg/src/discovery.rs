//! A plugin's `discovery` section: what its devices look like when they announce themselves,
//! so the server can say "this plugin is for something on your network" before the plugin is
//! installed (docs/plugins.md, "Discovery").
//!
//! It is data, never code: the server does the listening itself (a few mDNS and SSDP
//! searches, the USB devices it already lists, a short Bluetooth scan) and
//! compares what it heard with these patterns, from the catalog it already has. Nothing is
//! sent to the plugin, nothing of the plugin runs, so nothing needs consent. Patterns are
//! case-insensitive globs where `*` is the only wildcard.
//!
//! Devices that only answer a protocol of their own are named by `probe`: one of [`PROBES`],
//! which the server knows how to send and read. A catalog never supplies bytes to send.
//!
//! Devices that announce themselves to an MQTT broker (Tasmota's `tasmota/discovery/...`) are
//! named by `mqtt`: topic filters matched against the messages Runewatt's own broker keeps.
//!
//! Devices that announce nothing at all are named by `host`: what the network scan learned
//! about each host, its name on the network, the maker of its network card and its model.
//!
//! Devices with a web API of their own and nothing announced are named by `http`: a `GET` on a
//! port and path, and a key the JSON answer has (`productName`, `Elgato*`). The server asks the
//! hosts on its own network once per scan, with the limits of its other probes.
//!
//! A plugin that reaches many makers' devices through one shared protocol (HomeKit, ONVIF) says
//! so with `generic`: where a plugin made for the device matches the same address, that one is
//! suggested instead.
//!
//! Plugins for different apps on one device (UniFi Network and UniFi Protect on one console)
//! name each other in `alongside`: each is suggested for the device even where the other is
//! installed or matched too.
//!
//! A server reads a block from a newer format by skipping the kinds and probes it doesn't
//! know ([`known_only`]), so a plugin that adds one still installs on an older server.

use serde::{Deserialize, Serialize};

use crate::util::glob_match;

/// The most patterns of each kind.
pub const MAX_PER_KIND: usize = 16;
/// The longest glob.
const MAX_GLOB: usize = 128;
/// The most `http` patterns of one plugin: each is a request to every host on the network.
pub const MAX_HTTP: usize = 4;
/// The longest `http` path and key.
const MAX_HTTP_PATH: usize = 128;
const MAX_HTTP_KEY: usize = 64;

/// The probes the server knows: each a discovery packet of a protocol of its own, sent to the
/// LAN, with the answers it reads.
pub const PROBES: [&str; 18] = [
    "lifx",
    "wiz",
    "yeelight",
    "govee",
    "tuya",
    "onvif",
    "knx",
    "bacnet",
    "tasmota",
    "consoles",
    "broadlink",
    "kasa",
    "jellyfin",
    "plex",
    "ecowitt",
    "reolink",
    "daikin",
    "twinkly",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Discovery {
    /// mDNS service types, with an optional instance-name pattern.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mdns: Vec<MdnsMatch>,
    /// SSDP search targets, with optional patterns for the device description's fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ssdp: Vec<SsdpMatch>,
    /// USB devices, by vendor and product id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub usb: Vec<UsbMatch>,
    /// Bluetooth LE advertisements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ble: Vec<BleMatch>,
    /// Probes from [`PROBES`] whose answers are this plugin's devices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probe: Vec<String>,
    /// MQTT topic filters (`tasmota/discovery/+/config`) for retained messages on Runewatt's
    /// built-in broker: devices that announce themselves there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mqtt: Vec<String>,
    /// Hosts by what the network scan learned about them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub host: Vec<HostMatch>,
    /// Hosts whose web API answers a `GET` with a JSON object that has a key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub http: Vec<HttpMatch>,
    /// The patterns match many makers' devices, which this plugin reaches through a protocol
    /// they share (HomeKit, ONVIF): a plugin made for the device, found at the same address, is
    /// the one to suggest for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generic: bool,
    /// Plugin ids for another part of the same devices (another app on one console): found at
    /// the same address, neither hides the other. Either side naming the other is enough.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alongside: Vec<String>,
}

/// The kinds of pattern this server reads, and the other fields of the block.
const KINDS: [&str; 10] = ["mdns", "ssdp", "usb", "ble", "probe", "mqtt", "host", "http", "generic", "alongside"];

/// A host by its name on the network (`Miele-*`), the maker of its network card, from its MAC
/// address (`JVC KENWOOD*`), or its model as it said it; each given pattern has to match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostMatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl HostMatch {
    /// A host called `hostname` (without `.local`), whose card `maker` made, said to be `model`.
    pub fn matches(&self, hostname: Option<&str>, maker: Option<&str>, model: Option<&str>) -> bool {
        let hostname = hostname.map(|h| h.trim_end_matches('.').trim_end_matches(".local"));
        like(self.hostname.as_deref(), hostname)
            && like(self.maker.as_deref(), maker)
            && like(self.model.as_deref(), model)
    }
}

/// A host that answers `GET http://<host>:<port><path>` with a JSON object whose top-level
/// `key` is there, and when `value` is given, is a string (or number) that matches it:
/// `{ "port": 9123, "path": "/elgato/accessory-info", "key": "productName", "value": "Elgato*" }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpMatch {
    pub port: u16,
    pub path: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl HttpMatch {
    /// What the answer says at `key`, as text, when it is a string or a number.
    fn text(&self, answer: &serde_json::Value) -> Option<String> {
        match answer.as_object()?.get(&self.key)? {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }

    /// Whether `answer`, the JSON a host answered, is from this plugin's device.
    pub fn matches(&self, answer: &serde_json::Value) -> bool {
        let has = answer.as_object().and_then(|o| o.get(&self.key)).is_some_and(|v| !v.is_null());
        has && (self.value.is_none() || like(self.value.as_deref(), self.text(answer).as_deref()))
    }

    /// What to call the device: the text at `key`, when there is some.
    pub fn label(&self, answer: &serde_json::Value) -> Option<String> {
        self.text(answer).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    }

    /// A path of plain characters (`/elgato/accessory-info`), and a key of word characters.
    fn validate(&self) -> Result<(), String> {
        let path_ok = self.path.starts_with('/')
            && self.path.len() <= MAX_HTTP_PATH
            && self.path.chars().all(|c| c.is_ascii_alphanumeric() || "/-._~".contains(c))
            && !self.path.split('/').any(|s| s == "..");
        if self.port == 0 || !path_ok {
            return Err(format!(
                "discovery.http: port {} and path {:?} must be a port and a plain path of up to {MAX_HTTP_PATH} characters, like /info",
                self.port, self.path
            ));
        }
        if self.key.is_empty()
            || self.key.len() > MAX_HTTP_KEY
            || !self.key.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
        {
            return Err(format!(
                "discovery.http: key {:?} must be 1..={MAX_HTTP_KEY} letters, digits, _ or -",
                self.key
            ));
        }
        Ok(())
    }
}

/// `"_hue._tcp.local."`, or `{ "type": "_hap._tcp.local.", "name": "Ecobee*" }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MdnsMatch {
    Type(String),
    Pattern {
        #[serde(rename = "type")]
        service_type: String,
        /// The instance name (`Philips Hue - 1A2B3C`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SsdpMatch {
    /// The search target sent, and matched against the answer's `ST`.
    pub st: String,
    /// The device description's `manufacturer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    /// The device description's `modelName`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The answer's `SERVER` header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbMatch {
    /// Four hex digits.
    pub vid: String,
    /// Four hex digits; any product of the vendor when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<String>,
    /// The device's product or manufacturer string, for vendors whose ids are shared (USB
    /// serial chips sold in many sticks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BleMatch {
    /// An advertised service UUID (`fcd2`, or the full form).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_uuid: Option<String>,
    /// A company id in the manufacturer data (`0x0969`, or a number).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer_id: Option<u16>,
    /// The advertised local name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

fn valid_glob(g: &str) -> bool {
    !g.trim().is_empty() && g.len() <= MAX_GLOB && !g.chars().any(char::is_control) && g != "*"
}

/// An MQTT topic filter narrow enough to say something: its first level is plain text (not a
/// wildcard or `$SYS`), `+` and `#` stand alone as levels, and `#` comes last.
fn valid_topic_filter(f: &str) -> bool {
    let levels: Vec<&str> = f.split('/').collect();
    let first = levels[0];
    !f.is_empty()
        && f.len() <= MAX_GLOB
        && !f.chars().any(char::is_control)
        && !first.is_empty()
        && !first.starts_with('$')
        && !first.contains(['+', '#'])
        && levels.iter().enumerate().all(|(i, l)| match *l {
            "+" => true,
            "#" => i == levels.len() - 1,
            l => !l.contains(['+', '#']),
        })
}

/// Whether MQTT topic filter `filter` matches topic name `topic` (case-sensitive, as MQTT is).
pub fn topic_matches(filter: &str, topic: &str) -> bool {
    let mut t = topic.split('/');
    for f in filter.split('/') {
        match (f, t.next()) {
            ("#", _) => return true,
            ("+", Some(_)) => {}
            (f, Some(l)) if f == l => {}
            _ => return false,
        }
    }
    t.next().is_none()
}

fn hex4(s: &str) -> Option<u16> {
    (s.len() == 4 && s.chars().all(|c| c.is_ascii_hexdigit())).then(|| u16::from_str_radix(s, 16).ok()).flatten()
}

/// Case-insensitive glob; an absent pattern matches anything.
fn like(pattern: Option<&str>, text: Option<&str>) -> bool {
    match pattern {
        None => true,
        Some(p) => text.is_some_and(|t| glob_match(&p.to_lowercase(), &t.to_lowercase())),
    }
}

impl MdnsMatch {
    pub fn service_type(&self) -> &str {
        match self {
            MdnsMatch::Type(t) | MdnsMatch::Pattern { service_type: t, .. } => t,
        }
    }

    fn name(&self) -> Option<&str> {
        match self {
            MdnsMatch::Type(_) => None,
            MdnsMatch::Pattern { name, .. } => name.as_deref(),
        }
    }

    /// An instance of `service_type` called `instance` was announced.
    pub fn matches(&self, service_type: &str, instance: &str) -> bool {
        self.service_type().eq_ignore_ascii_case(service_type) && like(self.name(), Some(instance))
    }
}

/// What an SSDP answer, and the device description it points at, said.
#[derive(Debug, Clone, Default)]
pub struct SsdpSeen<'a> {
    pub st: &'a str,
    pub server: Option<&'a str>,
    pub manufacturer: Option<&'a str>,
    pub model: Option<&'a str>,
}

impl SsdpMatch {
    pub fn matches(&self, seen: &SsdpSeen<'_>) -> bool {
        self.answers(seen.st)
            && like(self.manufacturer.as_deref(), seen.manufacturer)
            && like(self.model.as_deref(), seen.model)
            && like(self.server.as_deref(), seen.server)
    }

    /// Whether an answer's `ST` is this search target. Some services answer with a minor version
    /// appended to the one searched for (Redfish answers `urn:dmtf-org:service:redfish-rest:1`
    /// with `...:1:21`), so the target followed by `:` and a number counts too.
    pub fn answers(&self, st: &str) -> bool {
        let n = self.st.len();
        st.get(..n).is_some_and(|head| head.eq_ignore_ascii_case(&self.st))
            && st[n..]
                .strip_prefix(':')
                .map_or(st.len() == n, |v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
    }

    /// Whether the device description has to be fetched to decide.
    pub fn needs_description(&self) -> bool {
        self.manufacturer.is_some() || self.model.is_some()
    }
}

impl UsbMatch {
    /// A USB device with these ids, and its product and manufacturer strings.
    pub fn matches(&self, vid: u16, pid: u16, product: Option<&str>, manufacturer: Option<&str>) -> bool {
        hex4(&self.vid) == Some(vid)
            && self.pid.as_deref().is_none_or(|p| hex4(p) == Some(pid))
            && (self.description.is_none()
                || like(self.description.as_deref(), product)
                || like(self.description.as_deref(), manufacturer))
    }
}

/// What a Bluetooth advertisement said.
#[derive(Debug, Clone, Default)]
pub struct BleSeen<'a> {
    /// Full lowercase UUIDs ([`crate::ble::full_uuid`]).
    pub service_uuids: &'a [String],
    pub manufacturer_ids: &'a [u16],
    pub name: Option<&'a str>,
}

impl BleMatch {
    pub fn matches(&self, seen: &BleSeen<'_>) -> bool {
        self.service_uuid
            .as_deref()
            .and_then(crate::ble::full_uuid)
            .is_none_or(|u| seen.service_uuids.iter().any(|s| s.eq_ignore_ascii_case(&u)))
            && self.manufacturer_id.is_none_or(|m| seen.manufacturer_ids.contains(&m))
            && like(self.name.as_deref(), seen.name)
    }
}

impl Discovery {
    pub fn is_empty(&self) -> bool {
        self.mdns.is_empty()
            && self.ssdp.is_empty()
            && self.usb.is_empty()
            && self.ble.is_empty()
            && self.probe.is_empty()
            && self.mqtt.is_empty()
            && self.host.is_empty()
            && self.http.is_empty()
    }

    /// Bounded, well-formed patterns, each narrow enough to say something.
    pub fn validate(&self) -> Result<(), String> {
        for (kind, n) in [
            ("mdns", self.mdns.len()),
            ("ssdp", self.ssdp.len()),
            ("usb", self.usb.len()),
            ("ble", self.ble.len()),
            ("probe", self.probe.len()),
            ("mqtt", self.mqtt.len()),
            ("host", self.host.len()),
            ("alongside", self.alongside.len()),
        ] {
            if n > MAX_PER_KIND {
                return Err(format!("discovery.{kind}: at most {MAX_PER_KIND} patterns"));
            }
        }
        let glob = |field: &str, g: &Option<String>| match g {
            Some(g) if !valid_glob(g) => {
                Err(format!("discovery: {field} {g:?} must be a pattern of 1..={MAX_GLOB} characters, not just *"))
            }
            _ => Ok(()),
        };
        for m in &self.mdns {
            if !crate::lan::valid_service_type(m.service_type()) {
                return Err(format!(
                    "discovery.mdns: {:?} is not a service type like _hue._tcp.local.",
                    m.service_type()
                ));
            }
            glob("mdns name", &m.name().map(str::to_owned))?;
        }
        for m in &self.ssdp {
            if !crate::lan::valid_ssdp_target(&m.st) || m.st == "ssdp:all" {
                return Err(format!("discovery.ssdp: {:?} is not a search target (and ssdp:all is too broad)", m.st));
            }
            glob("ssdp manufacturer", &m.manufacturer)?;
            glob("ssdp model", &m.model)?;
            glob("ssdp server", &m.server)?;
        }
        for m in &self.usb {
            if hex4(&m.vid).is_none() || m.pid.as_deref().is_some_and(|p| hex4(p).is_none()) {
                return Err(format!("discovery.usb: vid and pid are 4 hex digits ({:?})", m.vid));
            }
            glob("usb description", &m.description)?;
        }
        for m in &self.ble {
            if m.service_uuid.is_none() && m.manufacturer_id.is_none() && m.name.is_none() {
                return Err("discovery.ble: each pattern needs a service_uuid, manufacturer_id or name".into());
            }
            if m.service_uuid.as_deref().is_some_and(|u| crate::ble::full_uuid(u).is_none()) {
                return Err(format!(
                    "discovery.ble: {:?} is not a UUID",
                    m.service_uuid.as_deref().unwrap_or_default()
                ));
            }
            glob("ble name", &m.name)?;
        }
        for m in &self.host {
            if m.hostname.is_none() && m.maker.is_none() && m.model.is_none() {
                return Err("discovery.host: each pattern needs a hostname, maker or model".into());
            }
            glob("host hostname", &m.hostname)?;
            glob("host maker", &m.maker)?;
            glob("host model", &m.model)?;
        }
        if self.http.len() > MAX_HTTP {
            return Err(format!("discovery.http: at most {MAX_HTTP} patterns"));
        }
        for m in &self.http {
            m.validate()?;
            glob("http value", &m.value)?;
        }
        if let Some(id) = self.alongside.iter().find(|id| !crate::manifest::valid_id(id)) {
            return Err(format!("discovery.alongside: {id:?} is not a plugin id like runewatt.unifi"));
        }
        if let Some(p) = self.probe.iter().find(|p| !PROBES.contains(&p.as_str())) {
            return Err(format!("discovery.probe: {p:?} isn't one of {}", PROBES.join(", ")));
        }
        if let Some(f) = self.mqtt.iter().find(|f| !valid_topic_filter(f)) {
            return Err(format!(
                "discovery.mqtt: {f:?} must be a topic filter of 1..={MAX_GLOB} characters that starts with a                  plain level, like tasmota/discovery/+/config"
            ));
        }
        Ok(())
    }
}

/// Drop the kinds of pattern (and other fields) and the probes this server doesn't know: they're from a newer
/// format, and the rest of the block still says something.
pub fn known_only(v: &mut serde_json::Value) {
    if let Some(o) = v.as_object_mut() {
        o.retain(|k, _| KINDS.contains(&k.as_str()));
    }
    if let Some(probes) = v.get_mut("probe").and_then(|p| p.as_array_mut()) {
        probes.retain(|p| p.as_str().is_some_and(|p| PROBES.contains(&p)));
    }
}

/// For manifests: a `discovery` block with the kinds and probes this server knows
/// ([`known_only`]); a known kind that is malformed is still an error.
pub fn tolerant<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Discovery>, D::Error> {
    let Some(mut v) = Option::<serde_json::Value>::deserialize(d)? else { return Ok(None) };
    known_only(&mut v);
    serde_json::from_value(v).map(Some).map_err(serde::de::Error::custom)
}

/// For catalogs: a `discovery` block from a newer format, or one that fails
/// [`Discovery::validate`], reads as none instead of refusing the catalog.
pub fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Discovery>, D::Error> {
    let mut v = Option::<serde_json::Value>::deserialize(d)?;
    if let Some(v) = v.as_mut() {
        known_only(v);
    }
    Ok(v.and_then(|v| serde_json::from_value::<Discovery>(v).ok()).filter(|d| d.validate().is_ok() && !d.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(v: serde_json::Value) -> Discovery {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn hosts_match_by_name_maker_and_model() {
        let d = parse(serde_json::json!({
            "host": [{"hostname": "Miele-*"}, {"maker": "Samsung*", "model": "LS0*"}],
        }));
        d.validate().unwrap();
        assert!(d.host[0].matches(Some("Miele-001D63FFFEAF107B.local"), None, None));
        assert!(!d.host[0].matches(Some("Twinkly-EB52B1"), Some("Miele & Cie"), None));
        assert!(d.host[1].matches(Some("Samsung"), Some("Samsung"), Some("LS03T")));
        assert!(!d.host[1].matches(Some("Galaxy-S23"), Some("Samsung"), None));
        assert!(parse(serde_json::json!({"host": [{}]})).validate().is_err());
        assert!(parse(serde_json::json!({"host": [{"maker": "*"}]})).validate().is_err());
    }

    #[test]
    fn kinds_and_probes_from_a_newer_format_are_skipped() {
        #[derive(Deserialize)]
        struct M {
            #[serde(deserialize_with = "tolerant")]
            discovery: Option<Discovery>,
        }
        let m: M = serde_json::from_value(serde_json::json!({"discovery": {
            "mdns": ["_ecobee._tcp.local."], "probe": ["kasa", "someday"], "zigbee": [{"model": "x"}],
        }}))
        .unwrap();
        let d = m.discovery.unwrap();
        assert_eq!((d.mdns.len(), d.probe.as_slice()), (1, &["kasa".to_string()][..]));
        // A kind this server knows is still checked.
        let bad = serde_json::from_value::<M>(serde_json::json!({"discovery": {"host": [{"name": "x"}]}}));
        assert!(bad.is_err());
    }

    #[test]
    fn reads_both_mdns_forms_and_matches_without_case() {
        let d = parse(serde_json::json!({
            "mdns": ["_hue._tcp.local.", {"type": "_hap._tcp.local.", "name": "ecobee*"}],
        }));
        d.validate().unwrap();
        assert!(d.mdns[0].matches("_HUE._tcp.local.", "Philips Hue - 1A2B3C"));
        assert!(d.mdns[1].matches("_hap._tcp.local.", "Ecobee3 lite"));
        assert!(!d.mdns[1].matches("_hap._tcp.local.", "Eve Energy"));
        assert!(!d.mdns[0].matches("_hap._tcp.local.", "Philips Hue"));
        // Written back as it came.
        assert_eq!(serde_json::to_value(&d).unwrap()["mdns"][0], "_hue._tcp.local.");
    }

    #[test]
    fn ssdp_usb_and_ble_patterns() {
        let d = parse(serde_json::json!({
            "ssdp": [{"st": "urn:schemas-upnp-org:device:ZonePlayer:1"}, {"st": "upnp:rootdevice", "manufacturer": "Signify*", "model": "*bridge*"}],
            "usb": [{"vid": "10C4", "pid": "ea60", "description": "*zigbee*"}, {"vid": "0658"}],
            "ble": [{"service_uuid": "fcd2"}, {"manufacturer_id": 2409, "name": "WoHand*"}],
        }));
        d.validate().unwrap();
        let sonos = SsdpSeen { st: "urn:schemas-upnp-org:device:ZonePlayer:1", ..Default::default() };
        assert!(d.ssdp[0].matches(&sonos) && !d.ssdp[0].needs_description());
        let hue = SsdpSeen {
            st: "upnp:rootdevice",
            manufacturer: Some("Signify"),
            model: Some("Philips hue bridge 2015"),
            server: None,
        };
        assert!(d.ssdp[1].matches(&hue) && d.ssdp[1].needs_description());
        assert!(!d.ssdp[1].matches(&SsdpSeen { st: "upnp:rootdevice", ..Default::default() }));
        // A minor version after the target counts; anything else after it does not.
        let redfish: SsdpMatch =
            serde_json::from_value(serde_json::json!({"st": "urn:dmtf-org:service:redfish-rest:1"})).unwrap();
        assert!(redfish.answers("urn:dmtf-org:service:redfish-rest:1"));
        assert!(redfish.answers("URN:dmtf-org:service:redfish-rest:1:21"));
        assert!(redfish.matches(&SsdpSeen { st: "urn:dmtf-org:service:redfish-rest:1:21", ..Default::default() }));
        for other in [
            "urn:dmtf-org:service:redfish-rest:12",
            "urn:dmtf-org:service:redfish-rest:1:",
            "urn:dmtf-org:service:redfish-rest:1:x",
            "urn:dmtf-org:service:redfish-rest",
        ] {
            assert!(!redfish.answers(other), "{other}");
        }
        assert!(d.usb[0].matches(0x10c4, 0xea60, Some("Sonoff Zigbee 3.0 USB Dongle Plus"), None));
        assert!(!d.usb[0].matches(0x10c4, 0xea60, Some("CP2102 USB to UART"), Some("Silicon Labs")));
        assert!(d.usb[1].matches(0x0658, 0x0200, None, None));
        let uuids = [crate::ble::full_uuid("fcd2").unwrap()];
        assert!(d.ble[0].matches(&BleSeen { service_uuids: &uuids, ..Default::default() }));
        assert!(d.ble[1].matches(&BleSeen { manufacturer_ids: &[2409], name: Some("WoHand"), ..Default::default() }));
        assert!(!d.ble[1].matches(&BleSeen { manufacturer_ids: &[2409], name: Some("Other"), ..Default::default() }));
    }

    #[test]
    fn refuses_broad_or_malformed_patterns() {
        let bad = [
            serde_json::json!({"mdns": ["hue"]}),
            serde_json::json!({"mdns": [{"type": "_hue._tcp.local.", "name": "*"}]}),
            serde_json::json!({"ssdp": [{"st": "ssdp:all"}]}),
            serde_json::json!({"usb": [{"vid": "10c"}]}),
            serde_json::json!({"usb": [{"vid": "10c4", "pid": "zzzz"}]}),
            serde_json::json!({"ble": [{}]}),
            serde_json::json!({"ble": [{"service_uuid": "nope"}]}),
            serde_json::json!({"mdns": vec!["_hue._tcp.local."; MAX_PER_KIND + 1]}),
        ];
        for b in bad {
            assert!(parse(b.clone()).validate().is_err(), "{b}");
        }
        assert!(serde_json::from_value::<Discovery>(serde_json::json!({"dhcp": []})).is_err());
    }

    #[test]
    fn catalogs_drop_blocks_they_cannot_use() {
        #[derive(Deserialize)]
        struct V {
            #[serde(default, deserialize_with = "lenient")]
            discovery: Option<Discovery>,
        }
        let read = |v: serde_json::Value| serde_json::from_value::<V>(v).unwrap().discovery;
        assert!(read(serde_json::json!({})).is_none());
        assert!(read(serde_json::json!({"discovery": {"dhcp": [{"hostname": "hue*"}]}})).is_none());
        assert!(read(serde_json::json!({"discovery": {"ssdp": [{"st": "ssdp:all"}]}})).is_none());
        assert!(read(serde_json::json!({"discovery": {"mdns": ["_hue._tcp.local."]}})).is_some());
        let d = read(serde_json::json!({"discovery": {"probe": ["lifx", "from-the-future"]}})).unwrap();
        assert_eq!(d.probe, ["lifx"]);
        assert!(read(serde_json::json!({"discovery": {"probe": ["from-the-future"]}})).is_none());
    }

    #[test]
    fn mqtt_topic_filters_are_narrow_and_match_as_mqtt_does() {
        let d = parse(serde_json::json!({"mqtt": ["tasmota/discovery/+/config", "homeassistant/#"]}));
        d.validate().unwrap();
        assert!(!d.is_empty());
        for bad in [
            "#",
            "+/discovery/config",
            "$SYS/#",
            "a/#/b",
            "a/b+/c",
            "",
            "a/
",
        ] {
            assert!(parse(serde_json::json!({"mqtt": [bad]})).validate().is_err(), "{bad:?}");
        }
        assert!(topic_matches("tasmota/discovery/+/config", "tasmota/discovery/A0B1C2/config"));
        assert!(!topic_matches("tasmota/discovery/+/config", "tasmota/discovery/A0B1C2/sensors"));
        assert!(!topic_matches("tasmota/discovery/+/config", "tasmota/discovery/config"));
        assert!(!topic_matches("tasmota/discovery/+/config", "Tasmota/discovery/A0B1C2/config"));
        assert!(topic_matches("homeassistant/#", "homeassistant/switch/plug/config"));
        assert!(topic_matches("homeassistant/#", "homeassistant"));
        assert!(!topic_matches("homeassistant/+", "homeassistant/switch/plug"));
    }

    #[test]
    fn generic_is_a_flag_beside_the_patterns() {
        let d = parse(serde_json::json!({"mdns": ["_hap._tcp.local."], "generic": true}));
        d.validate().unwrap();
        assert!(d.generic && !d.is_empty());
        assert_eq!(serde_json::to_value(&d).unwrap()["generic"], true);
        // Left out when false, so older blocks are written back as they came.
        let plain = parse(serde_json::json!({"mdns": ["_hue._tcp.local."]}));
        assert!(!plain.generic && serde_json::to_value(&plain).unwrap().get("generic").is_none());
        // The flag alone describes nothing.
        assert!(parse(serde_json::json!({"generic": true})).is_empty());
        let mut v = serde_json::json!({"mdns": ["_hap._tcp.local."], "generic": true, "someday": 1});
        known_only(&mut v);
        assert_eq!(v, serde_json::json!({"mdns": ["_hap._tcp.local."], "generic": true}));
    }

    #[test]
    fn http_patterns_match_a_key_in_the_json_answer() {
        let d = parse(serde_json::json!({"http": [
            {"port": 9123, "path": "/elgato/accessory-info", "key": "productName", "value": "Elgato*"},
            {"port": 80, "path": "/json/info", "key": "brand"},
        ]}));
        d.validate().unwrap();
        assert!(!d.is_empty());
        // As a Key Light answered.
        let light = serde_json::json!({"productName": "Elgato Key Light", "hardwareBoardType": 53, "firmwareVersion": "1.0.3",
            "displayName": "", "features": ["lights"]});
        assert!(d.http[0].matches(&light));
        assert_eq!(d.http[0].label(&light).as_deref(), Some("Elgato Key Light"));
        assert!(!d.http[0].matches(&serde_json::json!({"productName": "Something Else"})));
        assert!(!d.http[0].matches(&serde_json::json!(["productName"])));
        assert!(d.http[1].matches(&serde_json::json!({"brand": "WLED"})));
        assert!(!d.http[1].matches(&serde_json::json!({"brand": null})));
        assert_eq!(d.http[1].label(&serde_json::json!({"brand": 7})).as_deref(), Some("7"));
        for bad in [
            serde_json::json!({"port": 0, "path": "/x", "key": "k"}),
            serde_json::json!({"port": 80, "path": "x", "key": "k"}),
            serde_json::json!({"port": 80, "path": "/a/../b", "key": "k"}),
            serde_json::json!({"port": 80, "path": "/a?b=c", "key": "k"}),
            serde_json::json!({"port": 80, "path": "/x", "key": ""}),
            serde_json::json!({"port": 80, "path": "/x", "key": "a.b"}),
            serde_json::json!({"port": 80, "path": "/x", "key": "k", "value": "*"}),
        ] {
            assert!(parse(serde_json::json!({"http": [bad]})).validate().is_err(), "{bad}");
        }
        let five = vec![serde_json::json!({"port": 80, "path": "/x", "key": "k"}); MAX_HTTP + 1];
        assert!(parse(serde_json::json!({"http": five})).validate().is_err());
        assert!(
            serde_json::from_value::<Discovery>(
                serde_json::json!({"http": [{"port": 80, "path": "/x", "key": "k", "method": "PUT"}]})
            )
            .is_err()
        );
    }

    #[test]
    fn alongside_names_plugin_ids_beside_the_patterns() {
        let d = parse(serde_json::json!({"host": [{"hostname": "UNVR*"}], "alongside": ["runewatt.unifi"]}));
        d.validate().unwrap();
        assert_eq!(d.alongside, ["runewatt.unifi"]);
        assert!(parse(serde_json::json!({"alongside": ["runewatt.unifi"]})).is_empty(), "describes nothing alone");
        assert!(
            parse(serde_json::json!({"host": [{"hostname": "x*"}], "alongside": ["Not An Id"]})).validate().is_err()
        );
        let many: Vec<String> = (0..=MAX_PER_KIND).map(|i| format!("runewatt.p{i}")).collect();
        assert!(parse(serde_json::json!({"host": [{"hostname": "x*"}], "alongside": many})).validate().is_err());
        let plain = parse(serde_json::json!({"mdns": ["_hue._tcp.local."]}));
        assert!(serde_json::to_value(&plain).unwrap().get("alongside").is_none());
    }

    #[test]
    fn probes_are_named_from_the_known_list() {
        assert!(parse(serde_json::json!({"probe": ["lifx", "tuya"]})).validate().is_ok());
        assert!(parse(serde_json::json!({"probe": ["lifx2"]})).validate().is_err());
    }
}
