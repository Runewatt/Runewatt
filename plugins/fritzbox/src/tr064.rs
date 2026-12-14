//! TR-064 as the FRITZ!Box speaks it: the service list in `tr64desc.xml`, SOAP envelopes and
//! answers, HTTP digest auth (MD5), and the host list the box serves as XML. Pure functions
//! over text, so they're tested against recorded answers.

use md5::{Digest, Md5};
use router_presence::normalize_mac;
use runewatt_plugin_sdk::util::{hex, xml_escape, xml_tag, xml_unescape};
use std::collections::BTreeMap;

pub const HOSTS: &str = "urn:dslforum-org:service:Hosts:1";
pub const LAYER3: &str = "urn:dslforum-org:service:Layer3Forwarding:1";
pub const WAN_COMMON: &str = "urn:dslforum-org:service:WANCommonInterfaceConfig:1";
pub const WAN_PPP: &str = "urn:dslforum-org:service:WANPPPConnection:1";
pub const WAN_IP: &str = "urn:dslforum-org:service:WANIPConnection:1";
pub const WLAN_PREFIX: &str = "urn:dslforum-org:service:WLANConfiguration:";

/// Hosts one host list may hold, and services one description.
pub const MAX_HOSTS: usize = 2000;
const MAX_SERVICES: usize = 200;

/// What `tr64desc.xml` says about the box.
#[derive(Debug, Default, PartialEq)]
pub struct Desc {
    /// The root device's `UDN`, without `uuid:`: a stable id for the box.
    pub udn: Option<String>,
    pub name: Option<String>,
    pub model: Option<String>,
    pub version: Option<String>,
    /// Control URL by service type.
    pub services: BTreeMap<String, String>,
}

fn text(xml: &str, tag: &str) -> Option<String> {
    xml_tag(xml, tag).map(|t| xml_unescape(t.trim())).filter(|t| !t.is_empty())
}

/// A control URL is a plain absolute path on the same box.
fn path_ok(p: &str) -> bool {
    p.starts_with('/') && !p.starts_with("//") && p.len() <= 512 && p.bytes().all(|b| b.is_ascii_graphic())
}

pub fn desc(xml: &str) -> Result<Desc, String> {
    if xml_tag(xml, "root").is_none() {
        return Err("tr64desc.xml isn't a device description".into());
    }
    let mut d = Desc {
        udn: text(xml, "UDN").map(|u| u.trim_start_matches("uuid:").to_owned()),
        name: text(xml, "friendlyName"),
        model: text(xml, "modelName"),
        version: xml_tag(xml, "systemVersion").and_then(|v| text(v, "Display")),
        services: BTreeMap::new(),
    };
    for chunk in xml.split("<service>").skip(1).take(MAX_SERVICES) {
        let chunk = chunk.split("</service>").next().unwrap_or("");
        if let (Some(kind), Some(url)) = (text(chunk, "serviceType"), text(chunk, "controlURL"))
            && path_ok(&url)
        {
            d.services.entry(kind).or_insert(url);
        }
    }
    if d.services.is_empty() {
        return Err("tr64desc.xml lists no services".into());
    }
    Ok(d)
}

impl Desc {
    /// The box's Wi-Fi configurations in order (`WLANConfiguration:1`, `:2`, …).
    pub fn wlans(&self) -> Vec<&str> {
        let mut v: Vec<(u32, &str)> = self
            .services
            .keys()
            .filter_map(|k| Some((k.strip_prefix(WLAN_PREFIX)?.parse().ok()?, k.as_str())))
            .collect();
        v.sort();
        v.into_iter().map(|(_, k)| k).collect()
    }
}

pub fn envelope(service: &str, action: &str, args: &[(&str, &str)]) -> String {
    let mut inner = String::new();
    for (k, v) in args {
        inner.push_str(&format!("<{k}>{}</{k}>", xml_escape(v)));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{action} xmlns:u=\"{service}\">{inner}</u:{action}></s:Body></s:Envelope>"
    )
}

/// A SOAP answer: the out arguments, or the UPnP error.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Ok(BTreeMap<String, String>),
    Fault(u32, String),
}

impl Answer {
    pub fn get(&self, key: &str) -> Option<&str> {
        match self {
            Answer::Ok(m) => m.get(key).map(String::as_str),
            Answer::Fault(..) => None,
        }
    }
}

/// The child elements of `xml` as (local name, unescaped text).
fn children(xml: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else { break };
        let tag = &after[..end];
        if let Some(name) = tag.strip_suffix('/') {
            out.insert(name.trim().to_owned(), String::new());
            rest = &after[end + 1..];
            continue;
        }
        let name = tag.split_whitespace().next().unwrap_or("");
        let body = &after[end + 1..];
        let Some(close) = body.find(&format!("</{name}>")) else { break };
        let local = name.rsplit(':').next().unwrap_or(name);
        out.insert(local.to_owned(), xml_unescape(body[..close].trim()));
        rest = &body[close + name.len() + 3..];
    }
    out
}

pub fn answer(action: &str, body: &str) -> Result<Answer, String> {
    if let Some(err) = xml_tag(body, "UPnPError") {
        let code = text(err, "errorCode").and_then(|c| c.parse().ok()).unwrap_or(0);
        return Ok(Answer::Fault(code, text(err, "errorDescription").unwrap_or_default()));
    }
    match xml_tag(body, &format!("{action}Response")) {
        Some(inner) => Ok(Answer::Ok(children(inner))),
        None => Err(format!("no {action}Response in the answer")),
    }
}

/// UPnP error codes worth a sentence of their own.
pub fn fault_text(code: u32, desc: &str) -> String {
    match code {
        401 => "the box doesn't offer this action".into(),
        402 => "the box didn't take the arguments".into(),
        606 => "the user isn't allowed to do this".into(),
        714 => "no such entry".into(),
        820 => "the box had an internal error".into(),
        _ if desc.is_empty() => format!("UPnP error {code}"),
        _ => format!("UPnP error {code} ({desc})"),
    }
}

/// A `WWW-Authenticate: Digest …` challenge (MD5 only, as the box sends).
#[derive(Debug, Clone, PartialEq)]
pub struct Challenge {
    pub realm: String,
    pub nonce: String,
    pub qop: bool,
    pub opaque: Option<String>,
}

pub fn challenge(header: &str) -> Option<Challenge> {
    let rest = header.trim().strip_prefix("Digest")?;
    let mut kv = BTreeMap::new();
    let mut s = rest.trim();
    while !s.is_empty() {
        let Some((k, v)) = s.split_once('=') else { break };
        let k = k.trim().trim_start_matches(',').trim().to_ascii_lowercase();
        let v = v.trim_start();
        let (val, tail) = match v.strip_prefix('"') {
            Some(q) => match q.find('"') {
                Some(end) => (&q[..end], &q[end + 1..]),
                None => (q, ""),
            },
            None => match v.find(',') {
                Some(end) => (&v[..end], &v[end..]),
                None => (v, ""),
            },
        };
        kv.insert(k, val.trim().to_owned());
        s = tail.trim_start().trim_start_matches(',').trim_start();
    }
    if kv.get("algorithm").is_some_and(|a| !a.eq_ignore_ascii_case("MD5")) {
        return None;
    }
    Some(Challenge {
        realm: kv.remove("realm")?,
        nonce: kv.remove("nonce")?,
        qop: kv.get("qop").is_some_and(|q| q.split(',').any(|q| q.trim() == "auth")),
        opaque: kv.remove("opaque"),
    })
}

fn md5(s: &str) -> String {
    let mut h = Md5::new();
    h.update(s.as_bytes());
    hex(&h.finalize())
}

/// The `Authorization` header for one request (RFC 2617, MD5, `qop=auth` when offered).
pub fn authorization(user: &str, pass: &str, method: &str, uri: &str, c: &Challenge, nc: u32, cnonce: &str) -> String {
    let ha1 = md5(&format!("{user}:{}:{pass}", c.realm));
    let ha2 = md5(&format!("{method}:{uri}"));
    let user = user.replace('\\', "\\\\").replace('"', "\\\"");
    let mut h = format!("Digest username=\"{user}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\", ", c.realm, c.nonce);
    if c.qop {
        let response = md5(&format!("{ha1}:{}:{nc:08x}:{cnonce}:auth:{ha2}", c.nonce));
        h.push_str(&format!("response=\"{response}\", algorithm=MD5, qop=auth, nc={nc:08x}, cnonce=\"{cnonce}\""));
    } else {
        let response = md5(&format!("{ha1}:{}:{ha2}", c.nonce));
        h.push_str(&format!("response=\"{response}\", algorithm=MD5"));
    }
    if let Some(o) = &c.opaque {
        h.push_str(&format!(", opaque=\"{o}\""));
    }
    h
}

/// One entry of the box's host table.
#[derive(Debug, Clone, PartialEq)]
pub struct Host {
    pub mac: String,
    pub ip: Option<String>,
    pub name: Option<String>,
    pub interface: Option<String>,
    pub active: bool,
    pub guest: bool,
}

impl Host {
    /// How the host is connected, in words.
    pub fn connection(&self) -> Option<String> {
        let kind = match self.interface.as_deref()? {
            "802.11" => "Wi-Fi",
            "Ethernet" => "Ethernet",
            "HomePlug" => "Powerline",
            "" => return None,
            other => other,
        };
        Some(if self.guest { format!("{kind}, guest network") } else { kind.to_owned() })
    }

    /// From one `<Item>` of the host list, or the out arguments of `GetSpecificHostEntry` /
    /// `GetGenericHostEntry` (the same names with `New` in front).
    pub fn from_fields(f: &BTreeMap<String, String>, prefix: &str, mac: Option<&str>) -> Option<Host> {
        let get = |k: &str| f.get(&format!("{prefix}{k}")).map(|v| v.trim()).filter(|v| !v.is_empty());
        let mac = normalize_mac(mac.or_else(|| get("MACAddress"))?)?;
        Some(Host {
            mac,
            ip: get("IPAddress").map(String::from),
            name: get("HostName").and_then(clean_name),
            interface: get("InterfaceType").map(String::from),
            active: get("Active") == Some("1"),
            guest: get("X_AVM-DE_Guest") == Some("1"),
        })
    }
}

/// A host name fit to show: no control characters, at most 64 characters.
fn clean_name(n: &str) -> Option<String> {
    let n: String = n.chars().filter(|c| !c.is_control()).take(64).collect();
    let n = n.trim();
    (!n.is_empty()).then(|| n.to_owned())
}

/// The host list the box serves at `X_AVM-DE_GetHostListPath`.
pub fn host_list(xml: &str) -> Result<Vec<Host>, String> {
    if xml_tag(xml, "List").is_none() {
        return Err("the host list isn't the expected XML".into());
    }
    let mut out = Vec::new();
    for item in xml.split("<Item>").skip(1) {
        let item = item.split("</Item>").next().unwrap_or("");
        if let Some(h) = Host::from_fields(&children(item), "", None) {
            out.push(h);
        }
        if out.len() > MAX_HOSTS {
            return Err(format!("the host list has more than {MAX_HOSTS} entries"));
        }
    }
    Ok(out)
}

/// The host list path from `X_AVM-DE_GetHostListPath`: a path on the box (it carries a
/// session id, so it's never logged).
pub fn host_list_path(a: &Answer) -> Option<&str> {
    a.get("NewX_AVM-DE_HostListPath").filter(|p| path_ok(p))
}

/// The WAN connection service `GetDefaultConnectionService` names (`1.WANPPPConnection.1`).
pub fn default_connection(a: &Answer) -> Option<&'static str> {
    let s = a.get("NewDefaultConnectionService")?;
    if s.contains("WANPPPConnection") {
        Some(WAN_PPP)
    } else if s.contains("WANIPConnection") {
        Some(WAN_IP)
    } else {
        None
    }
}

/// Bits per second as Mbit/s with one decimal.
pub fn mbit(a: &Answer, key: &str) -> Option<f64> {
    let bits: u64 = a.get(key)?.parse().ok()?;
    Some((bits as f64 / 100_000.0).round() / 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = include_str!("fixtures/tr64desc.xml");

    fn ok(action: &str, file: &str) -> Answer {
        answer(action, file).unwrap()
    }

    #[test]
    fn description() {
        let d = desc(DESC).unwrap();
        assert_eq!(d.udn.as_deref(), Some("739f2409-bccb-40e7-8e6c-3431C4AABBCC"));
        assert_eq!(d.name.as_deref(), Some("FRITZ!Box 7590"));
        assert_eq!(d.model.as_deref(), Some("FRITZ!Box 7590"));
        assert_eq!(d.version.as_deref(), Some("154.07.57"));
        assert_eq!(d.services.get(HOSTS).map(String::as_str), Some("/upnp/control/hosts"));
        assert_eq!(d.services.get(WAN_PPP).map(String::as_str), Some("/upnp/control/wanpppconn1"));
        assert_eq!(
            d.wlans(),
            vec![
                "urn:dslforum-org:service:WLANConfiguration:1",
                "urn:dslforum-org:service:WLANConfiguration:2",
                "urn:dslforum-org:service:WLANConfiguration:3",
            ]
        );
        assert!(desc("<html>Not found</html>").is_err());
    }

    #[test]
    fn envelopes_escape_arguments() {
        let e = envelope(HOSTS, "GetSpecificHostEntry", &[("NewMACAddress", "AA:BB:CC:DD:EE:FF<&>")]);
        assert!(e.contains("<u:GetSpecificHostEntry xmlns:u=\"urn:dslforum-org:service:Hosts:1\">"));
        assert!(e.contains("<NewMACAddress>AA:BB:CC:DD:EE:FF&lt;&amp;&gt;</NewMACAddress>"));
    }

    #[test]
    fn answers_and_faults() {
        let a = ok("X_AVM-DE_GetHostListPath", include_str!("fixtures/host_list_path.xml"));
        assert_eq!(host_list_path(&a), Some("/devicehostlist.lua?sid=0123456789abcdef"));
        let f = ok("GetInfo", include_str!("fixtures/fault_606.xml"));
        assert_eq!(f, Answer::Fault(606, "Action Not Authorized".into()));
        assert_eq!(fault_text(606, "Action Not Authorized"), "the user isn't allowed to do this");
        assert!(answer("GetInfo", "<s:Envelope><s:Body></s:Body></s:Envelope>").is_err());
        // Empty out arguments come through as empty strings.
        let s = ok("GetStatusInfo", include_str!("fixtures/wan_status.xml"));
        assert_eq!(s.get("NewConnectionStatus"), Some("Connected"));
        assert_eq!(s.get("NewLastConnectionError"), Some("ERROR_NONE"));
        assert_eq!(s.get("NewUptime"), Some("372110"));
        // A host list path that leaves the box isn't followed.
        let bad = Answer::Ok([("NewX_AVM-DE_HostListPath".into(), "//evil/x".into())].into());
        assert_eq!(host_list_path(&bad), None);
    }

    #[test]
    fn wan_answers() {
        let l3 = ok("GetDefaultConnectionService", include_str!("fixtures/default_connection.xml"));
        assert_eq!(default_connection(&l3), Some(WAN_PPP));
        let ip = ok("GetExternalIPAddress", include_str!("fixtures/external_ip.xml"));
        assert_eq!(ip.get("NewExternalIPAddress"), Some("203.0.113.47"));
        let link = ok("GetCommonLinkProperties", include_str!("fixtures/link_properties.xml"));
        assert_eq!(mbit(&link, "NewLayer1DownstreamMaxBitRate"), Some(116.8));
        assert_eq!(mbit(&link, "NewLayer1UpstreamMaxBitRate"), Some(42.5));
        assert_eq!(link.get("NewPhysicalLinkStatus"), Some("Up"));
        assert_eq!(link.get("NewWANAccessType"), Some("DSL"));
        let wlan = ok("GetInfo", include_str!("fixtures/wlan_info.xml"));
        assert_eq!(wlan.get("NewEnable"), Some("0"));
        assert_eq!(wlan.get("NewSSID"), Some("Guests & Friends"));
    }

    #[test]
    fn host_lists() {
        let hosts = host_list(include_str!("fixtures/devicehostlist.xml")).unwrap();
        assert_eq!(hosts.len(), 4);
        assert_eq!(
            hosts[0],
            Host {
                mac: "3c:22:fb:12:34:56".into(),
                ip: Some("192.168.178.20".into()),
                name: Some("Annas-iPhone".into()),
                interface: Some("802.11".into()),
                active: true,
                guest: false,
            }
        );
        assert_eq!(hosts[0].connection().as_deref(), Some("Wi-Fi"));
        assert!(!hosts[1].active);
        assert_eq!(hosts[2].connection().as_deref(), Some("Ethernet"));
        assert_eq!(hosts[3].connection().as_deref(), Some("Wi-Fi, guest network"));
        // An entry without a MAC (a VPN peer) is left out.
        assert!(hosts.iter().all(|h| h.mac.len() == 17));
        assert!(host_list("<html/>").is_err());

        let one = ok("GetSpecificHostEntry", include_str!("fixtures/specific_host.xml"));
        let Answer::Ok(f) = one else { panic!() };
        let h = Host::from_fields(&f, "New", Some("F2:6E:0B:AA:BB:CC")).unwrap();
        assert_eq!(h.mac, "f2:6e:0b:aa:bb:cc");
        assert!(h.active);
        assert_eq!(h.name.as_deref(), Some("Pixel-8"));
    }

    #[test]
    fn digest() {
        let c = challenge(r#"Digest realm="F!Box SOAP-Auth", nonce="9D2BF1F8D6C3B4A1", algorithm=MD5, qop="auth""#)
            .unwrap();
        assert_eq!(c.realm, "F!Box SOAP-Auth");
        assert!(c.qop);
        let h = authorization("fritz1234", "secret", "POST", "/upnp/control/hosts", &c, 1, "0a4f113b");
        // HA1 = md5("fritz1234:F!Box SOAP-Auth:secret"), HA2 = md5("POST:/upnp/control/hosts").
        let ha1 = md5("fritz1234:F!Box SOAP-Auth:secret");
        let ha2 = md5("POST:/upnp/control/hosts");
        let want = md5(&format!("{ha1}:9D2BF1F8D6C3B4A1:00000001:0a4f113b:auth:{ha2}"));
        assert!(h.contains(&format!("response=\"{want}\"")), "{h}");
        assert!(h.contains("nc=00000001") && h.contains("uri=\"/upnp/control/hosts\""));
        assert!(!h.contains("secret"));
        // RFC 2617's own example (qop=auth, GET /dir/index.html).
        let rfc = Challenge {
            realm: "testrealm@host.com".into(),
            nonce: "dcd98b7102dd2f0e8b11d0f600bfb0c093".into(),
            qop: true,
            opaque: Some("5ccc069c403ebaf9f0171e9517f40e41".into()),
        };
        let h = authorization("Mufasa", "Circle Of Life", "GET", "/dir/index.html", &rfc, 1, "0a4f113b");
        assert!(h.contains("response=\"6629fae49393a05397450978507c4ef1\""), "{h}");
        assert!(challenge("Basic realm=\"x\"").is_none());
        assert!(challenge("Digest realm=\"x\", nonce=\"y\", algorithm=SHA-256").is_none());
    }
}
