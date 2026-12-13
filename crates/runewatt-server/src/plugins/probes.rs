//! The discovery probes a manifest's `discovery.probe` names (`runewatt_pkg::discovery::PROBES`):
//! for devices that answer only a protocol of their own. Each sends one well-known discovery
//! packet (or, for Tuya, only listens) and reads who answered. The packets are the ones the
//! bundled plugins send; nothing here comes from a catalog. Answers are untrusted: only a
//! name and an address are taken from them.

use runewatt_lan::{Datagrams, HttpRequest, LanError, Network, PinCheck, Received};
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

/// How long to collect answers.
const WAIT: Duration = Duration::from_secs(2);
/// Tuya devices announce themselves every five seconds or so.
const TUYA_WAIT: Duration = Duration::from_secs(6);
/// The most datagrams read per probe.
const MAX_ANSWERS: usize = 256;
const SSDP_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);

/// One device that answered a probe.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probed {
    pub probe: &'static str,
    /// What it calls itself, or what it is.
    pub label: String,
    pub address: String,
    /// Its own web page.
    pub page: Option<String>,
    /// Runewatt can point it at the built-in broker.
    pub setup: Option<super::discovery::Setup>,
}

/// Run the probe called `name`; unknown names find nothing.
pub fn run(name: &str, net: &mut dyn Network) -> Vec<Probed> {
    let r = match name {
        "lifx" => lifx(net),
        "wiz" => wiz(net),
        "yeelight" => yeelight(net),
        "govee" => govee(net),
        "tuya" => tuya(net),
        "onvif" => onvif(net),
        "knx" => knx(net),
        "bacnet" => bacnet(net),
        "consoles" => consoles(net, &runewatt_lan::sysnet::neighbors()),
        "broadlink" => broadlink(net),
        "kasa" => kasa(net, &runewatt_lan::sysnet::neighbors()),
        "jellyfin" => jellyfin(net),
        "plex" => plex(net),
        "ecowitt" => ecowitt(net),
        "reolink" => reolink(net),
        "daikin" => daikin(net),
        "twinkly" => twinkly(net),
        // The discovery scan asks its hosts in parallel (`discovery::listen`).
        "tasmota" => Ok(tasmota(net, &runewatt_lan::sysnet::neighbors())),
        _ => Ok(vec![]),
    };
    let mut found = r.unwrap_or_else(|e| {
        tracing::debug!(probe = name, "discovery probe: {e}");
        vec![]
    });
    let mut seen = std::collections::BTreeSet::new();
    found.retain(|p| seen.insert(p.address.clone()));
    found
}

/// The datagrams that arrive within `wait`.
fn collect(sock: &mut dyn Datagrams, wait: Duration) -> Vec<Received> {
    let end = Instant::now() + wait;
    let mut out = Vec::new();
    while out.len() < MAX_ANSWERS {
        let left = end.saturating_duration_since(Instant::now());
        match sock.recv(left) {
            Ok(Some(d)) => out.push(d),
            _ => break,
        }
        if left.is_zero() {
            break;
        }
    }
    out
}

fn found(probe: &'static str, label: impl Into<String>, address: impl ToString) -> Probed {
    Probed { probe, label: label.into(), address: address.to_string(), ..Probed::default() }
}

fn json_of(d: &[u8]) -> Option<Value> {
    serde_json::from_slice(d).ok()
}

fn text(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

// LIFX: a tagged GetService (2) broadcast to 56700; bulbs answer StateService (3).
fn lifx(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    const PORT: u16 = 56700;
    let mut p = vec![0u8; 36];
    p[0] = 36;
    // protocol 1024, addressable, tagged.
    p[2..4].copy_from_slice(&(1024u16 | 1 << 12 | 1 << 13).to_le_bytes());
    p[4..8].copy_from_slice(&0x5257_0d15u32.to_le_bytes());
    p[22] = 0b01;
    p[32] = 2;
    let mut sock = net.udp_bind(0)?;
    sock.broadcast(PORT, &p)?;
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter(|(_, port, d)| *port == PORT && d.len() >= 36 && u16::from_le_bytes([d[32], d[33]]) == 3)
        .map(|(ip, _, d)| {
            let mac: Vec<String> = d[8..14].iter().map(|b| format!("{b:02x}")).collect();
            found("lifx", format!("LIFX {}", mac.join(":")), ip)
        })
        .collect())
}

// WiZ: a `registration` broadcast to 38899.
fn wiz(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    const PORT: u16 = 38899;
    let msg = br#"{"method":"registration","params":{"phoneMac":"AAAAAAAAAAAA","register":false,"phoneIp":"1.2.3.4","id":"1"}}"#;
    let mut sock = net.udp_bind(0)?;
    sock.broadcast(PORT, msg)?;
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, port, d)| {
            let v = json_of(&d).filter(|v| port == PORT && v["method"] == "registration")?;
            let mac = text(&v["result"]["mac"]).unwrap_or("bulb");
            Some(found("wiz", format!("WiZ {mac}"), ip))
        })
        .collect())
}

// Jellyfin and Emby: the text `who is JellyfinServer?` (or `who is EmbyServer?`) broadcast to
// UDP 7359; servers answer with JSON naming themselves and their address
// (`{"Address": "http://192.168.1.10:8096", "Name": ...}`). Each asks from its own socket so the
// answers say which it is; a server answering both counts once, as Jellyfin.
fn jellyfin(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    const PORT: u16 = 7359;
    let mut jf = net.udp_bind(0)?;
    jf.broadcast(PORT, b"who is JellyfinServer?")?;
    let mut emby = net.udp_bind(0)?;
    emby.broadcast(PORT, b"who is EmbyServer?")?;
    let mut out: Vec<Probed> = vec![];
    // Both asked at once: Emby's answers are in by the time Jellyfin's wait is over.
    for (sock, product, wait) in [(&mut jf, "Jellyfin", WAIT), (&mut emby, "Emby", Duration::from_millis(200))] {
        for (ip, port, d) in collect(&mut **sock, wait) {
            let Some(v) = json_of(&d).filter(|v| port == PORT && v["Id"].is_string()) else { continue };
            if out.iter().any(|p| p.address == ip.to_string()) {
                continue;
            }
            let name = text(&v["Name"]).unwrap_or("server");
            let page = text(&v["Address"]).filter(|a| a.starts_with("http://") || a.starts_with("https://"));
            out.push(Probed {
                page: page.map(|a| format!("{}/", a.trim_end_matches('/'))),
                ..found("jellyfin", format!("{product} {name}"), ip)
            });
        }
    }
    Ok(out)
}

// Plex Media Server: GDM, an `M-SEARCH` sent to 239.0.0.250:32414; servers answer with HTTP-like
// headers, `Content-Type: plex/media-server`, their `Name` and web `Port`.
fn plex(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    let mut sock = net.udp_bind(0)?;
    sock.multicast(Ipv4Addr::new(239, 0, 0, 250), 32414, b"M-SEARCH * HTTP/1.1\r\n\r\n")?;
    let mut out = vec![];
    for (ip, _, d) in collect(&mut *sock, WAIT) {
        let text = String::from_utf8_lossy(&d);
        let header = |name: &str| {
            text.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
            })
        };
        if header("Content-Type").as_deref() != Some("plex/media-server") {
            continue;
        }
        let name = header("Name").filter(|n| !n.is_empty()).unwrap_or_else(|| "server".into());
        let port = header("Port").and_then(|p| p.parse::<u16>().ok()).unwrap_or(32400);
        out.push(Probed { page: Some(format!("http://{ip}:{port}/web")), ..found("plex", format!("Plex {name}"), ip) });
    }
    Ok(out)
}

// Ecowitt weather-station gateways: `CMD_BROADCAST` to UDP 46000, in the published one-byte-size
// framing and the two-byte one some firmware wants. The answer carries the MAC (bytes 5..11), the
// address, a port, and a length-prefixed name like `GW2000A-WIFI8B0F V3.1.2` from byte 17; the
// model is the part before `-WIFI`. Firmware disagrees about the size field, so the name's length
// is clamped to what arrived.
fn ecowitt(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    const PORT: u16 = 46000;
    let mut sock = net.udp_bind(0)?;
    sock.broadcast(PORT, &[0xFF, 0xFF, 0x12, 0x03, 0x15])?;
    sock.broadcast(PORT, &[0xFF, 0xFF, 0x12, 0x00, 0x04, 0x16])?;
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, port, d)| {
            if port != PORT || d.len() < 18 || d[..3] != [0xFF, 0xFF, 0x12] {
                return None;
            }
            let end = (18 + d[17] as usize).min(d.len());
            let name = String::from_utf8_lossy(&d[18..end])
                .trim_matches(|c: char| c.is_whitespace() || c.is_control())
                .to_string();
            let model = name.split("-WIFI").next().map(str::trim).filter(|m| !m.is_empty()).unwrap_or("gateway");
            Some(Probed { page: Some(format!("http://{ip}/")), ..found("ecowitt", format!("Ecowitt {model}"), ip) })
        })
        .collect())
}

// Reolink cameras and NVRs: the four bytes `AA AA 00 00` broadcast to UDP 2000; each device
// answers on UDP 3000 with a fixed-layout record whose name sits at bytes 132..164. The layout
// is reverse-engineered, so only the sender and a long-enough answer are relied on.
fn reolink(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    const ASK: u16 = 2000;
    let mut sock = net.udp_bind(3000)?;
    sock.broadcast(ASK, &[0xAA, 0xAA, 0x00, 0x00])?;
    let mut out: Vec<Probed> = vec![];
    for (ip, port, d) in collect(&mut *sock, WAIT) {
        if port != ASK || d.len() < 164 || out.iter().any(|p| p.address == ip.to_string()) {
            continue;
        }
        let raw = &d[132..164];
        let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
        let name = String::from_utf8_lossy(&raw[..end]).trim().to_string();
        let label = if name.is_empty() || name.chars().any(char::is_control) {
            "Reolink camera".to_string()
        } else {
            format!("Reolink {name}")
        };
        out.push(Probed { page: Some(format!("https://{ip}/")), ..found("reolink", label, ip) });
    }
    Ok(out)
}

// Daikin Wi-Fi adapters with the local API: `DAIKIN_UDP/common/basic_info` broadcast to UDP
// 30050; each adapter answers to port 30000 with its `basic_info` (`ret=OK,type=aircon,...`,
// the name percent-encoded).
fn daikin(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    const ASK: u16 = 30050;
    let mut sock = match net.udp_bind(30000) {
        Ok(s) => s,
        Err(_) => net.udp_bind(0)?,
    };
    sock.broadcast(ASK, b"DAIKIN_UDP/common/basic_info")?;
    let mut out: Vec<Probed> = vec![];
    for (ip, _, d) in collect(&mut *sock, WAIT) {
        let text = String::from_utf8_lossy(&d);
        let kv: std::collections::BTreeMap<&str, &str> = text.split(',').filter_map(|p| p.split_once('=')).collect();
        if kv.get("ret") != Some(&"OK") || kv.get("type").is_some_and(|t| *t != "aircon") {
            continue;
        }
        if out.iter().any(|p| p.address == ip.to_string()) {
            continue;
        }
        let name = kv.get("name").map(|n| percent_decode(n).trim().to_string()).unwrap_or_default();
        let label = if name.is_empty() || name.chars().any(char::is_control) {
            "Daikin air conditioner".to_string()
        } else {
            format!("Daikin {name}")
        };
        out.push(Probed { page: Some(format!("http://{ip}/")), ..found("daikin", label, ip) });
    }
    Ok(out)
}

// Twinkly: `\x01discover` broadcast to UDP 5555; each light answers its IPv4 address (bytes
// reversed), `OK` and its name, ending in a NUL.
fn twinkly(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    let mut sock = net.udp_bind(0)?;
    sock.broadcast(5555, b"\x01discover")?;
    let mut out: Vec<Probed> = vec![];
    for (ip, _, d) in collect(&mut *sock, WAIT) {
        if d.len() < 6 || &d[4..6] != b"OK" || out.iter().any(|p| p.address == ip.to_string()) {
            continue;
        }
        let name = &d[6..];
        let name = String::from_utf8_lossy(&name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())]);
        let name = name.trim();
        let label = if name.is_empty() || name.chars().any(char::is_control) { "Twinkly lights" } else { name };
        out.push(found("twinkly", label, ip));
    }
    Ok(out)
}

// TP-Link Kasa and Tapo: the scrambled `get_sysinfo` older devices answer on UDP 9999, and the
// 16-byte query newer ones answer on UDP 20002 (`runewatt_kasa`).
fn kasa(net: &mut dyn Network, hosts: &[Ipv4Addr]) -> Result<Vec<Probed>, LanError> {
    use runewatt_kasa as k;
    let mut sock = net.udp_bind(0)?;
    let iot = k::xor_encrypt(k::SYSINFO.as_bytes());
    sock.broadcast(k::IOT_PORT, &iot)?;
    sock.broadcast(k::DISCOVERY_PORT, &k::DISCOVERY_QUERY)?;
    ask_each(&mut *sock, hosts, &[(&iot, k::IOT_PORT), (&k::DISCOVERY_QUERY, k::DISCOVERY_PORT)]);
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, port, d)| {
            let f = match port {
                k::IOT_PORT => k::parse_iot_answer(&d),
                k::DISCOVERY_PORT => k::parse_discovery_answer(&d),
                _ => None,
            }?;
            let alias = f.sysinfo.as_ref().and_then(|i| text(&i["alias"])).map(str::to_owned);
            let label = match alias {
                Some(a) => format!("{} ({a})", f.model),
                None => f.model.clone(),
            };
            Some(found("kasa", label, ip))
        })
        .collect())
}

// Broadlink RM IR blasters: the hello their app broadcasts to UDP 80 (`runewatt_ir::rm`). Other
// Broadlink devices (plugs, sensors) answer too, and are left out by their device type.
fn broadlink(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    use runewatt_ir::rm;
    let mut sock = net.udp_bind(0)?;
    let hello = rm::hello_packet(sock.local_port());
    sock.broadcast(rm::PORT, &hello)?;
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, port, d)| {
            let h = rm::parse_hello(&d).filter(|h| port == rm::PORT && rm::is_rm(h.devtype))?;
            let label = if h.name.is_empty() { format!("Broadlink {}", h.mac()) } else { h.name.clone() };
            Some(found("broadlink", label, ip))
        })
        .collect())
}

// Game consoles and Steam: PlayStation, Xbox and Steam discovery requests (`runewatt-consoles`).
fn consoles(net: &mut dyn Network, hosts: &[Ipv4Addr]) -> Result<Vec<Probed>, LanError> {
    use runewatt_lan::consoles as rc;
    let mut sock = net.udp_bind(0)?;
    let (ps, xbox, steam) = (rc::ps_search(), rc::xbox_search(), rc::steam_search(rand::random()));
    let asks: [(&[u8], u16); 4] =
        [(&ps, rc::PS_PORTS[0]), (&ps, rc::PS_PORTS[1]), (&xbox, rc::XBOX_PORT), (&steam, rc::STEAM_PORT)];
    for (data, port) in asks {
        sock.broadcast(port, data)?;
    }
    ask_each(&mut *sock, hosts, &asks);
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, port, d)| {
            let IpAddr::V4(v4) = ip else { return None };
            let c = rc::parse(v4, port, &d)?;
            let label = match &c.name {
                Some(n) => format!("{} ({n})", c.model),
                None => c.model.clone(),
            };
            Some(found("consoles", label, ip))
        })
        .collect())
}

/// Also send each request to each known host: a device asleep or on a network the broadcast
/// doesn't leave by still answers its own address. A send that fails is skipped.
fn ask_each(sock: &mut dyn Datagrams, hosts: &[Ipv4Addr], asks: &[(&[u8], u16)]) {
    for ip in hosts {
        for &(data, port) in asks {
            let _ = sock.send_to(IpAddr::V4(*ip), port, data);
        }
    }
}

/// `name: value` lines of an HTTP-like answer, names lowercased.
fn headers(d: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(d)
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect()
}

// Yeelight: an SSDP-style search for `wifi_bulb` to 239.255.255.250:1982.
fn yeelight(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    const SEARCH: &[u8] =
        b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1982\r\nMAN: \"ssdp:discover\"\r\nST: wifi_bulb\r\n";
    let mut sock = net.udp_bind(0)?;
    sock.multicast(SSDP_GROUP, 1982, SEARCH)?;
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, _, d)| {
            let h = headers(&d);
            let get = |k: &str| h.iter().find(|(n, v)| n == k && !v.is_empty()).map(|(_, v)| v.as_str());
            get("location").filter(|l| l.starts_with("yeelight://"))?;
            let label = match (get("name"), get("model")) {
                (Some(name), _) => name.to_string(),
                (None, Some(model)) => format!("Yeelight {model}"),
                (None, None) => "Yeelight".to_string(),
            };
            Some(found("yeelight", label, ip))
        })
        .collect())
}

// Govee: a `scan` to 239.255.255.250:4001; lights always answer to port 4002, so this probe
// finds nothing while something else (the Govee plugin) has that port.
fn govee(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    let mut sock = net.udp_bind(4002)?;
    sock.multicast(SSDP_GROUP, 4001, br#"{"msg":{"cmd":"scan","data":{"account_topic":"reserve"}}}"#)?;
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, _, d)| {
            let v = json_of(&d)?;
            (v["msg"]["cmd"] == "scan").then_some(())?;
            let sku = text(&v["msg"]["data"]["sku"]).unwrap_or("light");
            Some(found("govee", format!("Govee {sku}"), ip))
        })
        .collect())
}

// Tuya: devices broadcast to 6666 (in the clear) and 6667 (encrypted); only the frame's
// start is read, so nothing is decrypted. Ports another program holds are skipped.
fn tuya(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    let mut socks: Vec<Box<dyn Datagrams>> = [6666, 6667].into_iter().filter_map(|p| net.udp_bind(p).ok()).collect();
    if socks.is_empty() {
        return Err(LanError::Conflict("UDP ports 6666 and 6667 are in use".into()));
    }
    let synchronous = net.synchronous();
    let end = Instant::now() + TUYA_WAIT;
    let mut out = Vec::new();
    let mut reads = 0;
    'listen: while Instant::now() < end && reads < MAX_ANSWERS {
        let mut any = false;
        for s in &mut socks {
            reads += 1;
            let Ok(Some((ip, _, d))) = s.recv(Duration::from_millis(200)) else { continue };
            any = true;
            if d.len() >= 20 && matches!(d[..4], [0, 0, 0x55, 0xaa] | [0, 0, 0x66, 0x99]) {
                out.push(found("tuya", "Tuya device", ip));
            }
        }
        // The fake network answers at once and then has nothing more.
        if !any && synchronous {
            break 'listen;
        }
    }
    Ok(out)
}

/// `%41` and `+` decoded, for ONVIF scopes.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(x) => {
                        out.push(x);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            x => out.push(x),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ONVIF: a WS-Discovery Probe for NetworkVideoTransmitters to 239.255.255.250:3702.
fn onvif(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    let id: [u8; 16] = rand::random();
    let h: String = id.iter().map(|x| format!("{x:02x}")).collect();
    let probe = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:a="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl">"#,
            r#"<s:Header><a:Action s:mustUnderstand="1">http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</a:Action>"#,
            "<a:MessageID>uuid:{}-{}-{}-{}-{}</a:MessageID>",
            "<a:ReplyTo><a:Address>http://schemas.xmlsoap.org/ws/2004/08/addressing/role/anonymous</a:Address></a:ReplyTo>",
            r#"<a:To s:mustUnderstand="1">urn:schemas-xmlsoap-org:ws:2005:04:discovery</a:To></s:Header>"#,
            "<s:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></s:Body></s:Envelope>"
        ),
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    );
    let mut sock = net.udp_bind(0)?;
    sock.multicast(SSDP_GROUP, 3702, probe.as_bytes())?;
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, _, d)| {
            let xml = String::from_utf8_lossy(&d);
            (xml.contains("ProbeMatch") && xml.contains("NetworkVideoTransmitter")).then_some(())?;
            // Scopes like onvif://www.onvif.org/name/Front%20door.
            let scope = |kind: &str| {
                let key = format!("onvif://www.onvif.org/{kind}/");
                let at = xml.find(&key)? + key.len();
                let v = xml[at..].split(|c: char| c.is_whitespace() || c == '<').next()?;
                let v = percent_decode(v);
                (!v.trim().is_empty()).then_some(v)
            };
            let label = scope("name").or_else(|| scope("hardware")).unwrap_or_else(|| "ONVIF camera".into());
            Some(found("onvif", label, ip))
        })
        .collect())
}

// KNX: a KNXnet/IP SEARCH_REQUEST to 224.0.23.12:3671, answers to where it came from.
fn knx(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    // Header (search request 0x0201, 14 bytes), then a HPAI of 0.0.0.0:0: "answer the sender".
    let req = [6, 0x10, 0x02, 0x01, 0, 14, 8, 1, 0, 0, 0, 0, 0, 0];
    let mut sock = net.udp_bind(0)?;
    sock.multicast(Ipv4Addr::new(224, 0, 23, 12), 3671, &req)?;
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, _, d)| {
            let service = u16::from_be_bytes([*d.get(2)?, *d.get(3)?]);
            (d[..2] == [6, 0x10] && matches!(service, 0x0202 | 0x020c)).then_some(())?;
            let body = &d[6..];
            (body.len() >= 8 && body[0] == 8).then_some(())?;
            let at = if body[2..6] == [0; 4] {
                ip.to_string()
            } else {
                format!("{}.{}.{}.{}", body[2], body[3], body[4], body[5])
            };
            // Device information (type 1): the name at 24..54, ISO 8859-1, zero-padded.
            let dib = body.get(8..).filter(|b| b.len() >= 54 && b[1] == 1);
            let name: String = dib
                .map(|b| b[24..54].iter().take_while(|c| **c != 0).map(|c| *c as char).collect())
                .unwrap_or_default();
            let name = name.trim();
            Some(found("knx", if name.is_empty() { "KNX device" } else { name }, at))
        })
        .collect())
}

/// The device instance of a BACnet/IP I-Am, or None for anything else.
fn bacnet_i_am(d: &[u8]) -> Option<u32> {
    // BVLC: 0x81, function, length; a forwarded one (0x04) carries the origin's address too.
    if d.first() != Some(&0x81) {
        return None;
    }
    let mut at = if d.get(1) == Some(&0x04) { 10 } else { 4 };
    // NPDU: version, control, then the destination and source networks if present.
    let control = *d.get(at + 1)?;
    at += 2;
    if control & 0x20 != 0 {
        at += 3 + *d.get(at + 2)? as usize;
    }
    if control & 0x08 != 0 {
        at += 3 + *d.get(at + 2)? as usize;
    }
    if control & 0x20 != 0 {
        at += 1;
    }
    // Unconfirmed request, I-Am (0), the device object id as context... application tag 12.
    let a = d.get(at..at + 7)?;
    if a[0] >> 4 != 1 || a[1] != 0 || a[2] != 0xc4 {
        return None;
    }
    let id = u32::from_be_bytes([a[3], a[4], a[5], a[6]]);
    (id >> 22 == 8).then_some(id & 0x3f_ffff)
}

// BACnet: a global Who-Is broadcast to 47808. Devices that broadcast their I-Am are heard
// only when that port is free.
fn bacnet(net: &mut dyn Network) -> Result<Vec<Probed>, LanError> {
    const PORT: u16 = 47808;
    let who_is = [0x81, 0x0b, 0, 12, 1, 0x20, 0xff, 0xff, 0, 0xff, 0x10, 0x08];
    let mut sock = net.udp_bind(PORT).or_else(|_| net.udp_bind(0))?;
    sock.broadcast(PORT, &who_is)?;
    Ok(collect(&mut *sock, WAIT)
        .into_iter()
        .filter_map(|(ip, _, d)| Some(found("bacnet", format!("BACnet device {}", bacnet_i_am(&d)?), ip)))
        .collect())
}

// Tasmota (and firmware with its web API, such as OpenBeken) answers nothing broadcast, so the
// hosts this machine knows (or, asked for, every host around it) are asked for `Status 0` over
// plain http. Only a JSON answer of that shape counts; anything else is some other device.
/// How long one host may take to answer.
const TASMOTA_WAIT: Duration = Duration::from_millis(1500);

/// Ask each of `hosts` whether it runs Tasmota.
pub fn tasmota(net: &mut dyn Network, hosts: &[Ipv4Addr]) -> Vec<Probed> {
    let mut out = Vec::new();
    for ip in hosts {
        let req = HttpRequest {
            method: "GET".into(),
            url: format!("http://{ip}/cm?cmnd=Status%200"),
            timeout_ms: Some(TASMOTA_WAIT.as_millis() as u32),
            ..HttpRequest::default()
        };
        if let Ok((resp, _)) = net.fetch(&req, None, Some((*ip).into()), &PinCheck::None)
            && let Some(p) = tasmota_status(&resp.body, *ip)
        {
            out.push(p);
        }
    }
    out
}

/// The JSON object a host answered to an `http` discovery request (`discovery.http`).
#[derive(Debug, Clone, PartialEq)]
pub struct HttpAnswer {
    pub address: Ipv4Addr,
    pub port: u16,
    pub path: String,
    pub json: Value,
}

/// The most an `http` discovery answer is read from.
const HTTP_BYTES: usize = 16 * 1024;

/// An address on a home network: private or link-local. Discovery asks only these.
pub fn lan_address(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

/// `GET http://<host>:<port><path>` of each host, once for each endpoint: the JSON objects
/// answered with 200, in at most [`HTTP_BYTES`]. Only [`lan_address`]es are asked.
pub fn http_json(net: &mut dyn Network, hosts: &[Ipv4Addr], endpoints: &[(u16, String)]) -> Vec<HttpAnswer> {
    let mut out = Vec::new();
    for ip in hosts.iter().filter(|ip| lan_address(**ip)) {
        for (port, path) in endpoints {
            let req = HttpRequest {
                method: "GET".into(),
                url: format!("http://{ip}:{port}{path}"),
                headers: vec![("Accept".into(), "application/json".into())],
                timeout_ms: Some(TASMOTA_WAIT.as_millis() as u32),
                ..HttpRequest::default()
            };
            if let Ok((resp, _)) = net.fetch(&req, None, Some((*ip).into()), &PinCheck::None)
                && resp.status == 200
                && resp.body.len() <= HTTP_BYTES
                && let Some(json) = json_of(&resp.body).filter(Value::is_object)
            {
                out.push(HttpAnswer { address: *ip, port: *port, path: path.clone(), json });
            }
        }
    }
    out
}

/// What a `Status 0` answer says: its name, and where its MQTT goes. A device with a web
/// password answers only that it needs one.
fn tasmota_status(body: &[u8], ip: Ipv4Addr) -> Option<Probed> {
    use super::discovery::Setup;
    let v = json_of(body)?;
    let page = Some(format!("http://{ip}/"));
    if v.get("WARNING").and_then(text).is_some_and(|w| w.starts_with("Need user=")) {
        let setup = Some(Setup { kind: "tasmota", broker: None, locked: true });
        return Some(Probed { probe: "tasmota", label: "Tasmota".into(), address: ip.to_string(), page, setup });
    }
    let status = v.get("Status")?;
    let firmware = v.pointer("/StatusFWR/Version").and_then(text).unwrap_or_default();
    let name = [
        status.get("DeviceName").and_then(text),
        status.pointer("/FriendlyName/0").and_then(text),
        v.pointer("/StatusNET/Hostname").and_then(text),
    ]
    .into_iter()
    .flatten()
    .next()
    .unwrap_or("Tasmota");
    // Other firmware answers alike but takes other commands: its page only.
    let setup = firmware.to_ascii_lowercase().contains("tasmota").then(|| {
        let host = v.pointer("/StatusMQT/MqttHost").and_then(text);
        let port = v.pointer("/StatusMQT/MqttPort").and_then(Value::as_u64);
        let broker = host.map(|h| port.map_or_else(|| h.to_owned(), |p| format!("{h}:{p}")));
        Setup { kind: "tasmota", broker, locked: false }
    });
    Some(Probed { probe: "tasmota", label: name.into(), address: ip.to_string(), page, setup })
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_lan::FakeNet;
    use serde_json::json;

    #[test]
    fn lifx_wiz_and_yeelight_answers() {
        let mut net = FakeNet::new()
            .udp("192.168.1.30", 56700, |p| {
                assert_eq!(u16::from_le_bytes([p[32], p[33]]), 2);
                let mut a = vec![0u8; 41];
                a[0] = 41;
                a[8..14].copy_from_slice(&[0xd0, 0x73, 0xd5, 1, 2, 3]);
                a[32] = 3;
                a[36] = 1;
                a[37..41].copy_from_slice(&56700u32.to_le_bytes());
                vec![a]
            })
            .udp("192.168.1.31", 38899, |_| {
                vec![br#"{"method":"registration","env":"pro","result":{"mac":"a8bb50aabbcc","success":true}}"#.to_vec()]
            })
            .udp("192.168.1.32", 1982, |_| {
                vec![b"HTTP/1.1 200 OK\r\nLocation: yeelight://192.168.1.32:55443\r\nid: 0x15243f\r\nmodel: color\r\nname: \r\n".to_vec()]
            });
        assert_eq!(run("lifx", &mut net), [found("lifx", "LIFX d0:73:d5:01:02:03", "192.168.1.30")]);
        assert_eq!(run("wiz", &mut net), [found("wiz", "WiZ a8bb50aabbcc", "192.168.1.31")]);
        assert_eq!(run("yeelight", &mut net), [found("yeelight", "Yeelight color", "192.168.1.32")]);
        assert!(run("nope", &mut net).is_empty());
    }

    #[test]
    fn govee_answers_to_its_own_port_and_tuya_only_announces() {
        let net = FakeNet::new().udp_replying_to("192.168.1.40", 4001, 4002, |_| {
            vec![
                json!({"msg": {"cmd": "scan", "data": {"ip": "192.168.1.40", "sku": "H6199"}}})
                    .to_string()
                    .into_bytes(),
            ]
        });
        let udp = net.udp_handle();
        let mut net = net;
        assert_eq!(run("govee", &mut net), [found("govee", "Govee H6199", "192.168.1.40")]);
        let mut frame = vec![0, 0, 0x55, 0xaa];
        frame.extend([0; 20]);
        udp.stray("192.168.1.41", 6667, &frame);
        udp.stray("192.168.1.42", 6666, b"hello there, not tuya at all");
        assert_eq!(run("tuya", &mut net), [found("tuya", "Tuya device", "192.168.1.41")]);
    }

    #[test]
    fn onvif_knx_and_bacnet_answers() {
        let mut net = FakeNet::new()
            .udp("192.168.1.50", 3702, |p| {
                assert!(String::from_utf8_lossy(p).contains("NetworkVideoTransmitter"));
                vec![br#"<s:Envelope><s:Body><d:ProbeMatches><d:ProbeMatch><d:Types>dn:NetworkVideoTransmitter</d:Types><d:Scopes>onvif://www.onvif.org/hardware/C6 onvif://www.onvif.org/name/Front%20door</d:Scopes></d:ProbeMatch></d:ProbeMatches></s:Body></s:Envelope>"#.to_vec()]
            })
            .udp("192.168.1.60", 3671, |p| {
                assert_eq!(&p[2..4], [0x02, 0x01]);
                let mut dib = vec![54u8, 1, 0x20, 0, 0x11, 0x01];
                dib.resize(54, 0);
                dib[24..32].copy_from_slice(b"IP Inter");
                let mut body = vec![8, 1, 192, 168, 1, 61, 0x0e, 0x57];
                body.extend(dib);
                let mut a = vec![6, 0x10, 0x02, 0x02];
                a.extend(((6 + body.len()) as u16).to_be_bytes());
                a.extend(body);
                vec![a]
            })
            .udp("192.168.1.70", 47808, |_| {
                vec![vec![
                    0x81, 0x0b, 0, 25, 1, 0x08, 0, 5, 1, 0x12, 0x10, 0, 0xc4, 0x02, 0, 0x04, 0xd2, 0x22, 0x01, 0xe0, 0x91,
                    3, 0x21, 0x04,
                ]]
            });
        assert_eq!(run("onvif", &mut net), [found("onvif", "Front door", "192.168.1.50")]);
        // The control endpoint it named, not where the answer came from.
        assert_eq!(run("knx", &mut net), [found("knx", "IP Inter", "192.168.1.61")]);
        assert_eq!(run("bacnet", &mut net), [found("bacnet", "BACnet device 1234", "192.168.1.70")]);
    }

    #[test]
    fn jellyfin_servers_answer_with_their_address() {
        let mut net = FakeNet::new()
            // A Jellyfin that answers both questions.
            .udp("192.168.1.10", 7359, |_| {
                vec![
                    br#"{"Address":"http://192.168.1.10:8096","Id":"5f2a","Name":"media","EndpointAddress":null}"#
                        .to_vec(),
                ]
            })
            .udp("192.168.1.11", 7359, |_| vec![b"not jellyfin".to_vec()])
            .udp("192.168.1.12", 7359, |p| {
                if p == b"who is EmbyServer?" {
                    vec![br#"{"Address":"http://192.168.1.12:8096","Id":"e1","Name":"den"}"#.to_vec()]
                } else {
                    vec![]
                }
            });
        assert_eq!(
            run("jellyfin", &mut net),
            [
                Probed {
                    page: Some("http://192.168.1.10:8096/".into()),
                    ..found("jellyfin", "Jellyfin media", "192.168.1.10")
                },
                Probed {
                    page: Some("http://192.168.1.12:8096/".into()),
                    ..found("jellyfin", "Emby den", "192.168.1.12")
                }
            ]
        );
    }

    #[test]
    fn plex_servers_answer_gdm() {
        let mut net = FakeNet::new()
            .udp("192.168.1.20", 32414, |_| {
                vec![
                    b"HTTP/1.0 200 OK\r\nContent-Type: plex/media-server\r\nName: attic\r\nPort: 32400\r\n\r\n"
                        .to_vec(),
                ]
            })
            .udp("192.168.1.21", 32414, |_| {
                vec![b"HTTP/1.0 200 OK\r\nContent-Type: plex/player\r\nName: tv\r\n".to_vec()]
            });
        assert_eq!(
            run("plex", &mut net),
            [Probed {
                page: Some("http://192.168.1.20:32400/web".into()),
                ..found("plex", "Plex attic", "192.168.1.20")
            }]
        );
    }

    #[test]
    fn reolink_devices_answer_on_port_3000() {
        let answer = |name: &[u8]| {
            let mut a = vec![0u8; 388];
            a[104..108].copy_from_slice(&[0xAA, 0xAA, 0x00, 0x00]);
            a[132..132 + name.len()].copy_from_slice(name);
            a
        };
        let mut net = FakeNet::new()
            .udp(
                "192.168.1.40",
                2000,
                move |d| if d == [0xAA, 0xAA, 0, 0] { vec![answer(b"Driveway")] } else { vec![] },
            )
            .udp("192.168.1.41", 2000, |_| vec![b"short".to_vec()]);
        let got = run("reolink", &mut net);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].label.as_str(), got[0].address.as_str()), ("Reolink Driveway", "192.168.1.40"));
        assert_eq!(got[0].page.as_deref(), Some("https://192.168.1.40/"));
    }

    #[test]
    fn twinkly_lights_answer_with_their_name() {
        let mut net = FakeNet::new()
            .udp("192.168.0.236", 5555, |d| {
                // As the light in the house answered.
                if d == b"\x01discover" { vec![b"\xec\x00\xa8\xc0OKTwinkly_EB52B1\x00".to_vec()] } else { vec![] }
            })
            .udp("192.168.0.237", 5555, |_| vec![b"\x01\x02".to_vec()]);
        let got = run("twinkly", &mut net);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].label.as_str(), got[0].address.as_str()), ("Twinkly_EB52B1", "192.168.0.236"));
    }

    #[test]
    fn daikin_adapters_answer_on_port_30000() {
        let mut net = FakeNet::new()
            .udp("192.168.1.50", 30050, |d| {
                if d == b"DAIKIN_UDP/common/basic_info" {
                    vec![b"ret=OK,type=aircon,reg=eu,ver=1_14_68,pow=1,name=%4c%69%76%69%6e%67%20%72%6f%6f%6d,mac=A0B1C2D3E4F5".to_vec()]
                } else {
                    vec![]
                }
            })
            .udp("192.168.1.51", 30050, |_| vec![b"ret=PARAM NG".to_vec()]);
        let got = run("daikin", &mut net);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].label.as_str(), got[0].address.as_str()), ("Daikin Living room", "192.168.1.50"));
        assert_eq!(percent_decode("50%"), "50%");
    }

    #[test]
    fn ecowitt_gateways_answer_the_broadcast() {
        let mut net = FakeNet::new()
            .udp("192.168.1.30", 46000, |d| {
                if d.starts_with(&[0xFF, 0xFF, 0x12]) {
                    let mut a = vec![
                        0xFF, 0xFF, 0x12, 0x00, 0x27, 0xE8, 0x68, 0xE7, 0x12, 0x8B, 0x0F, 192, 168, 1, 30, 0xAF, 0xC8,
                    ];
                    let name = b"GW2000A-WIFI8B0F V3.1.2";
                    a.push(name.len() as u8);
                    a.extend(name);
                    a.push(0);
                    vec![a]
                } else {
                    vec![]
                }
            })
            .udp("192.168.1.31", 46000, |_| vec![b"junk".to_vec()]);
        assert_eq!(
            run("ecowitt", &mut net),
            [Probed {
                page: Some("http://192.168.1.30/".into()),
                ..found("ecowitt", "Ecowitt GW2000A", "192.168.1.30")
            }]
        );
    }

    #[test]
    fn every_known_probe_has_an_implementation() {
        let mut net = FakeNet::new();
        for p in runewatt_pkg::discovery::PROBES {
            // Nothing answers; none of them fails or hangs.
            assert!(run(p, &mut net).is_empty(), "{p}");
        }
    }

    #[test]
    fn consoles_answer_their_own_requests() {
        let ps = |d: &[u8]| {
            if d.starts_with(b"SRCH") {
                vec![
                    b"HTTP/1.1 620 Server Standby
host-id:A1
host-type:PS5
host-name:Den PS5
"
                    .to_vec(),
                ]
            } else {
                vec![]
            }
        };
        let mut net =
            FakeNet::new().udp("192.168.1.80", 9302, ps).udp("192.168.1.81", 5050, |_: &[u8]| vec![b"junk".to_vec()]);
        assert_eq!(run("consoles", &mut net), [found("consoles", "PS5 (Den PS5)", "192.168.1.80")]);
    }

    #[test]
    fn consoles_also_ask_each_known_host() {
        let mut net = FakeNet::new();
        let udp = net.udp_handle();
        let host = Ipv4Addr::new(192, 168, 0, 92);
        consoles(&mut net, &[host]).unwrap();
        let ports: Vec<u16> =
            udp.sent().into_iter().filter(|(ip, ..)| *ip == IpAddr::V4(host)).map(|(_, port, _)| port).collect();
        use runewatt_lan::consoles as rc;
        assert_eq!(ports, [rc::PS_PORTS[0], rc::PS_PORTS[1], rc::XBOX_PORT, rc::STEAM_PORT]);
    }

    #[test]
    fn kasa_devices_answer_either_query() {
        let iot = |d: &[u8]| {
            assert_eq!(runewatt_kasa::xor_decrypt(d), runewatt_kasa::SYSINFO.as_bytes());
            let info =
                br#"{"system":{"get_sysinfo":{"type":"IOT.SMARTPLUGSWITCH","model":"HS103(US)","alias":"Lamp"}}}"#;
            vec![runewatt_kasa::xor_encrypt(info)]
        };
        let klap = |d: &[u8]| {
            assert_eq!(d, runewatt_kasa::DISCOVERY_QUERY);
            let mut a = vec![2u8; 16];
            a.extend(br#"{"result":{"device_type":"SMART.TAPOPLUG","device_model":"P110(EU)"}}"#);
            vec![a]
        };
        let mut net = FakeNet::new().udp("192.168.1.95", 9999, iot).udp("192.168.1.96", 20002, klap);
        assert_eq!(
            run("kasa", &mut net),
            [found("kasa", "HS103(US) (Lamp)", "192.168.1.95"), found("kasa", "P110(EU)", "192.168.1.96")]
        );
    }

    #[test]
    fn broadlink_blasters_answer_the_hello_and_plugs_are_left_out() {
        let answer = |devtype: u16, name: &'static [u8]| {
            move |d: &[u8]| {
                assert_eq!(d.len(), 0x30);
                assert_eq!(d[0x26], 6, "a hello");
                let mut a = vec![0u8; 0x80];
                a[0x26] = 7;
                a[0x34..0x36].copy_from_slice(&devtype.to_le_bytes());
                a[0x3a..0x40].copy_from_slice(&[0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
                a[0x40..0x40 + name.len()].copy_from_slice(name);
                vec![a]
            }
        };
        let mut net = FakeNet::new()
            .udp("192.168.1.90", 80, answer(0x6539, b"Den RM4"))
            .udp("192.168.1.91", 80, answer(0x2737, b""))
            .udp("192.168.1.92", 80, answer(0x7547, b"SP4 plug"));
        assert_eq!(
            run("broadlink", &mut net),
            [
                found("broadlink", "Den RM4", "192.168.1.90"),
                found("broadlink", "Broadlink 11:22:33:44:55:66", "192.168.1.91")
            ]
        );
    }

    #[test]
    fn tasmota_answers_its_status_and_others_are_left_alone() {
        use super::super::discovery::Setup;
        use runewatt_lan::Resp;
        let ip = |d| Ipv4Addr::new(192, 168, 1, d);
        let mut net = FakeNet::new()
            .http("192.168.1.20", |r: &runewatt_lan::Req| {
                assert_eq!(r.q("cmnd"), Some("Status 0"));
                Resp::json(
                    200,
                    &json!({
                        "Status": {"DeviceName": "Kettle", "FriendlyName": ["Kettle plug"], "Topic": "tasmota_A1B2C3"},
                        "StatusFWR": {"Version": "14.3.0(release-tasmota)"},
                        "StatusNET": {"Hostname": "tasmota-A1B2C3-0451"},
                        "StatusMQT": {"MqttHost": "192.168.1.5", "MqttPort": 1883},
                    }),
                )
            })
            .http("192.168.1.21", |_: &runewatt_lan::Req| {
                Resp::json(401, &json!({"WARNING": "Need user=<username>&password=<password>"}))
            })
            .http("192.168.1.22", |_: &runewatt_lan::Req| {
                Resp::json(200, &json!({"Status": {"FriendlyName": ["Desk"]}, "StatusFWR": {"Version": "1.17.5"}}))
            })
            .http("192.168.1.23", |_: &runewatt_lan::Req| Resp::text(200, "<html>a router</html>"))
            .http("192.168.1.24", |_: &runewatt_lan::Req| Resp::not_found());
        let got = tasmota(&mut net, &[ip(20), ip(21), ip(22), ip(23), ip(24), ip(25)]);
        assert!(http_json(&mut net, &[ip(20)], &[]).is_empty());
        let page = |d| Some(format!("http://192.168.1.{d}/"));
        assert_eq!(
            got,
            [
                Probed {
                    probe: "tasmota",
                    label: "Kettle".into(),
                    address: "192.168.1.20".into(),
                    page: page(20),
                    setup: Some(Setup { kind: "tasmota", broker: Some("192.168.1.5:1883".into()), locked: false }),
                },
                Probed {
                    probe: "tasmota",
                    label: "Tasmota".into(),
                    address: "192.168.1.21".into(),
                    page: page(21),
                    setup: Some(Setup { kind: "tasmota", broker: None, locked: true }),
                },
                Probed {
                    probe: "tasmota",
                    label: "Desk".into(),
                    address: "192.168.1.22".into(),
                    page: page(22),
                    setup: None
                },
            ]
        );
    }

    #[test]
    fn http_json_asks_lan_hosts_each_endpoint_once() {
        use runewatt_lan::Resp;
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = asked.clone();
        let ip = |d: u8| Ipv4Addr::new(192, 168, 0, d);
        let mut net = FakeNet::new()
            .http("192.168.0.170", move |r: &runewatt_lan::Req| {
                log.lock().unwrap().push(format!("{} {}", r.method, r.url));
                if r.path == "/elgato/accessory-info" {
                    // As the light in the house answered.
                    Resp::json(200, &json!({"productName": "Elgato Key Light", "hardwareBoardType": 53,
                        "firmwareVersion": "1.0.3", "serialNumber": "BW26K1A01687", "displayName": "", "features": ["lights"]}))
                } else {
                    Resp::not_found()
                }
            })
            .http("192.168.0.171", |_: &runewatt_lan::Req| Resp::json(200, &json!(["not", "an", "object"])))
            .http("192.168.0.172", |_: &runewatt_lan::Req| {
                Resp::text(200, &format!("{{\"pad\": \"{}\"}}", "x".repeat(HTTP_BYTES)))
            })
            .http("192.168.0.173", |_: &runewatt_lan::Req| Resp::json(500, &json!({"productName": "x"})))
            .http("8.8.8.8", |_: &runewatt_lan::Req| Resp::json(200, &json!({"productName": "public"})));
        let endpoints = [(9123, "/elgato/accessory-info".to_string()), (80, "/json/info".to_string())];
        let hosts = [ip(170), ip(171), ip(172), ip(173), ip(174), Ipv4Addr::new(8, 8, 8, 8)];
        let got = http_json(&mut net, &hosts, &endpoints);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].address, got[0].port, got[0].path.as_str()), (ip(170), 9123, "/elgato/accessory-info"));
        assert_eq!(got[0].json["serialNumber"], "BW26K1A01687");
        assert_eq!(
            *asked.lock().unwrap(),
            ["GET http://192.168.0.170:9123/elgato/accessory-info", "GET http://192.168.0.170:80/json/info"]
        );
        assert!(lan_address(Ipv4Addr::new(169, 254, 1, 2)) && !lan_address(Ipv4Addr::new(100, 64, 0, 1)));
    }
}
