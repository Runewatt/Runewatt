//! The discovery probes a manifest's `discovery.probe` names (`runewatt_pkg::discovery::PROBES`):
//! for devices that answer only a protocol of their own. Each sends one well-known discovery
//! packet (or, for Tuya, only listens) and reads who answered. The packets are the ones the
//! bundled plugins send; nothing here comes from a catalog. Answers are untrusted: only a
//! name and an address are taken from them.

use runewatt_lan::{Datagrams, LanError, Network, Received};
use serde_json::Value;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

/// How long to collect answers.
const WAIT: Duration = Duration::from_secs(2);
/// Tuya devices announce themselves every five seconds or so.
const TUYA_WAIT: Duration = Duration::from_secs(6);
/// The most datagrams read per probe.
const MAX_ANSWERS: usize = 256;
const SSDP_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);

/// One device that answered a probe.
#[derive(Debug, Clone, PartialEq)]
pub struct Probed {
    pub probe: &'static str,
    /// What it calls itself, or what it is.
    pub label: String,
    pub address: String,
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
    Probed { probe, label: label.into(), address: address.to_string() }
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
    fn every_known_probe_has_an_implementation() {
        let mut net = FakeNet::new();
        for p in runewatt_pkg::discovery::PROBES {
            // Nothing answers; none of them fails or hangs.
            assert!(run(p, &mut net).is_empty(), "{p}");
        }
    }
}
