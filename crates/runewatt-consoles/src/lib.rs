//! Game consoles and gaming PCs on the network, from the discovery protocols they answer:
//!
//! - PlayStation 4 and 5: the device discovery protocol (`SRCH * HTTP/1.1`) on UDP 987 and
//!   9302. A console answers `200 Ok` when it's on and `620 Server Standby` in rest mode, with
//!   its name, system version and the game it's running.
//! - Xbox One and Series: the SmartGlass discovery request (`0xDD00`) on UDP 5050. It answers
//!   with its name, its id and a certificate whose subject is its Live ID, which
//!   [`xbox_power_on`] needs to wake it from instant-on standby. An Xbox only answers while
//!   it's on (or in instant-on standby).
//! - Steam: the in-home streaming discovery on UDP 27036. Every running Steam client answers
//!   with its host name, OS, whether a game is running, whether it's a Steam Deck, and more.
//!
//! This crate builds the packets and reads the answers; sending them is up to the caller (the
//! server's network scan, and the Game consoles plugin). Nothing here changes any device but
//! the power-on request.

use serde::Serialize;
use std::net::Ipv4Addr;

/// What a console or gaming PC said about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(rename = "HostConsole"))]
pub struct Console {
    pub address: Ipv4Addr,
    /// `playstation`, `xbox` or `steam`.
    #[cfg_attr(feature = "ts", ts(type = "'playstation' | 'xbox' | 'steam'"))]
    pub platform: &'static str,
    /// `PS4`, `PS5`, `Xbox`, `Steam Deck`, `Steam` (with its OS when it says).
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub name: Option<String>,
    /// `on` or `standby`.
    #[cfg_attr(feature = "ts", ts(type = "'on' | 'standby'"))]
    pub state: &'static str,
    /// The game or app it's running, when it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub playing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub version: Option<String>,
    /// Its own id: PlayStation host id, Xbox Live ID, Steam instance id.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub id: Option<String>,
    /// Steam: signed-in users; game running; screen locked; streaming.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub users: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    pub in_game: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    pub locked: bool,
    /// Steam: the computer's MAC addresses (`aa:bb:cc:dd:ee:ff`), for waking it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub macs: Vec<String>,
}

impl Default for Console {
    fn default() -> Self {
        Self {
            address: Ipv4Addr::UNSPECIFIED,
            platform: "",
            model: String::new(),
            name: None,
            state: "on",
            playing: None,
            version: None,
            id: None,
            users: None,
            in_game: false,
            locked: false,
            macs: Vec::new(),
        }
    }
}

pub const PS_PORTS: [u16; 2] = [987, 9302];
pub const XBOX_PORT: u16 = 5050;
pub const STEAM_PORT: u16 = 27036;

/// Read an answer by the port it came from; `None` for anything that isn't a console's.
pub fn parse(address: Ipv4Addr, port: u16, data: &[u8]) -> Option<Console> {
    match port {
        987 | 9302 => parse_ps(address, data),
        XBOX_PORT => parse_xbox(address, data),
        _ if data.starts_with(&STEAM_MAGIC) => parse_steam(address, data),
        _ => None,
    }
}

// ------------------------------------------------------------------ PlayStation

/// The DDP search request.
pub fn ps_search() -> Vec<u8> {
    b"SRCH * HTTP/1.1\ndevice-discovery-protocol-version:00030010\n".to_vec()
}

/// A DDP answer: `HTTP/1.1 200 Ok` (on) or `HTTP/1.1 620 Server Standby`, then `key:value` lines.
pub fn parse_ps(address: Ipv4Addr, data: &[u8]) -> Option<Console> {
    let text = std::str::from_utf8(data).ok()?;
    let mut lines = text.lines();
    let status = lines.next()?;
    let state = if status.starts_with("HTTP/1.1 200") {
        "on"
    } else if status.starts_with("HTTP/1.1 620") {
        "standby"
    } else {
        return None;
    };
    let mut c = Console { address, platform: "playstation", state, model: "PlayStation".into(), ..Default::default() };
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = clean(v);
        if v.is_empty() {
            continue;
        }
        match k.trim() {
            "host-type" => c.model = v,
            "host-name" => c.name = Some(v),
            "host-id" => c.id = Some(v),
            "system-version" => c.version = Some(ps_version(&v)),
            "running-app-name" => c.playing = Some(v),
            _ => {}
        }
    }
    c.in_game = c.playing.is_some();
    Some(c)
}

/// `07020001` → `7.02` (the PlayStation shows the first two parts).
fn ps_version(v: &str) -> String {
    match (v.get(0..2).and_then(|m| m.parse::<u32>().ok()), v.get(2..4)) {
        (Some(major), Some(minor)) if v.len() == 8 && v.bytes().all(|b| b.is_ascii_digit()) => {
            format!("{major}.{minor}")
        }
        _ => v.to_owned(),
    }
}

// ------------------------------------------------------------------ Xbox

/// The SmartGlass discovery request: type 0xDD00, then flags, client type (Android), and the
/// protocol versions asked for.
pub fn xbox_search() -> Vec<u8> {
    let payload: [u8; 10] = [0, 0, 0, 0, 0, 8, 0, 0, 0, 2];
    let mut p = vec![0xDD, 0x00];
    p.extend((payload.len() as u16).to_be_bytes());
    p.extend(0u16.to_be_bytes());
    p.extend(payload);
    p
}

/// A SmartGlass discovery answer (0xDD01): flags, device type, name, id, last error and a
/// certificate whose subject's common name is the Live ID.
pub fn parse_xbox(address: Ipv4Addr, data: &[u8]) -> Option<Console> {
    let mut r = Reader(data);
    if r.u16()? != 0xDD01 {
        return None;
    }
    let _len = r.u16()?;
    let _version = r.u16()?;
    let _flags = r.take(4)?;
    let _kind = r.u16()?;
    let name = r.string()?;
    let _uuid = r.string()?;
    let _last_error = r.take(4)?;
    let cert_len = r.u16()? as usize;
    let cert = r.take(cert_len).unwrap_or_default();
    let id = live_id(cert);
    Some(Console {
        address,
        platform: "xbox",
        model: "Xbox".into(),
        name: Some(clean(&name)).filter(|n| !n.is_empty()),
        state: "on",
        id,
        ..Default::default()
    })
}

/// The certificate subject's common name, read straight from the DER.
fn live_id(der: &[u8]) -> Option<String> {
    let (tag, cert, _) = tlv(der)?;
    if tag != 0x30 {
        return None;
    }
    let (tag, tbs, _) = tlv(cert)?;
    if tag != 0x30 {
        return None;
    }
    // version [0] (optional), serial, signature algorithm, issuer, validity, subject.
    let mut fields = Vec::new();
    let mut rest = tbs;
    while !rest.is_empty() && fields.len() < 7 {
        let (tag, content, more) = tlv(rest)?;
        fields.push((tag, content));
        rest = more;
    }
    let skip = usize::from(fields.first()?.0 == 0xA0);
    let (tag, subject) = *fields.get(skip + 4)?;
    if tag != 0x30 {
        return None;
    }
    // A sequence of sets of (OID, value); the common name is OID 2.5.4.3.
    let mut sets = subject;
    while !sets.is_empty() {
        let (_, set, more) = tlv(sets)?;
        sets = more;
        let mut pairs = set;
        while !pairs.is_empty() {
            let (_, pair, more) = tlv(pairs)?;
            pairs = more;
            let (oid_tag, oid, value) = tlv(pair)?;
            if oid_tag == 0x06 && oid == [0x55, 0x04, 0x03] {
                let (_, text, _) = tlv(value)?;
                let cn = clean(&String::from_utf8_lossy(text));
                return Some(cn).filter(|s| !s.is_empty());
            }
        }
    }
    None
}

/// One DER element: its tag, its content and what follows it.
fn tlv(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *b.first()?;
    let first = *b.get(1)?;
    let (len, at) = if first < 0x80 {
        (usize::from(first), 2)
    } else {
        let n = usize::from(first & 0x7f);
        if n == 0 || n > 4 {
            return None;
        }
        let mut len = 0usize;
        for i in 0..n {
            len = (len << 8) | usize::from(*b.get(2 + i)?);
        }
        (len, 2 + n)
    };
    let end = at.checked_add(len)?;
    Some((tag, b.get(at..end)?, b.get(end..)?))
}

/// The SmartGlass power-on request (0xDD02) for the console with this Live ID. Send it a few
/// times, to the console's address and the broadcast address: it wakes an Xbox in instant-on
/// standby (one fully off can't hear it).
pub fn xbox_power_on(live_id: &str) -> Vec<u8> {
    let id: String = live_id.chars().filter(char::is_ascii_alphanumeric).take(64).collect();
    let mut payload = Vec::new();
    payload.extend((id.len() as u16).to_be_bytes());
    payload.extend(id.as_bytes());
    payload.push(0);
    let mut p = vec![0xDD, 0x02];
    p.extend((payload.len() as u16).to_be_bytes());
    p.extend(0u16.to_be_bytes());
    p.extend(payload);
    p
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    /// A u16 length, that many bytes of UTF-8, and a NUL.
    fn string(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        let s = String::from_utf8_lossy(self.take(n)?).into_owned();
        self.take(1)?;
        Some(s)
    }
}

// ------------------------------------------------------------------ Steam

pub const STEAM_MAGIC: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0x21, 0x4C, 0x5F, 0xA0];

/// A Steam in-home streaming discovery request: the magic, a header (client id, message type
/// 0 = discovery) and a body (sequence number 1), each length-prefixed.
pub fn steam_search(client_id: u64) -> Vec<u8> {
    let mut header = Vec::new();
    pb_varint_field(&mut header, 1, client_id);
    pb_varint_field(&mut header, 2, 0);
    let mut body = Vec::new();
    pb_varint_field(&mut body, 1, 1);
    let mut p = STEAM_MAGIC.to_vec();
    p.extend((header.len() as u32).to_le_bytes());
    p.extend(header);
    p.extend((body.len() as u32).to_le_bytes());
    p.extend(body);
    p
}

/// A Steam status broadcast (message type 1). Others (discovery, offline) are skipped.
pub fn parse_steam(address: Ipv4Addr, data: &[u8]) -> Option<Console> {
    let rest = data.strip_prefix(&STEAM_MAGIC)?;
    let (header, rest) = length_prefixed(rest)?;
    let (body, _) = length_prefixed(rest)?;
    let mut msg_type = 0;
    let mut instance = None;
    for (field, v) in pb_fields(header)? {
        match (field, v) {
            (2, Pb::Varint(t)) => msg_type = t,
            (3, Pb::Varint(i) | Pb::Fixed64(i)) => instance = Some(i),
            _ => {}
        }
    }
    if msg_type != 1 {
        return None;
    }
    let mut c = Console {
        address,
        platform: "steam",
        model: "Steam".into(),
        state: "on",
        id: instance.map(|i| format!("{i:016x}")),
        ..Default::default()
    };
    let (mut deck, mut users, mut os, mut device_type) = (false, 0u32, None, 0);
    for (field, v) in pb_fields(body)? {
        match (field, v) {
            (4, Pb::Bytes(b)) => c.name = Some(clean(&String::from_utf8_lossy(b))).filter(|s| !s.is_empty()),
            (7, Pb::Varint(o)) => os = Some(o as i32),
            (9, Pb::Bytes(_)) => users += 1,
            (13, Pb::Varint(v)) => c.locked = v != 0,
            (14, Pb::Varint(v)) => c.in_game = v != 0,
            (15, Pb::Bytes(b)) => {
                if let Some(m) = mac(&String::from_utf8_lossy(b))
                    && !c.macs.contains(&m)
                    && c.macs.len() < 8
                {
                    c.macs.push(m);
                }
            }
            (24, Pb::Varint(v)) => deck = v != 0,
            (25, Pb::Bytes(b)) => c.version = Some(clean(&String::from_utf8_lossy(b))).filter(|s| !s.is_empty()),
            (31, Pb::Varint(v)) => device_type = v,
            _ => {}
        }
    }
    c.users = Some(users);
    c.model = if deck || device_type == 2 {
        "Steam Deck".into()
    } else {
        match os.map(steam_os) {
            Some(Some(o)) => format!("Steam on {o}"),
            _ => "Steam".into(),
        }
    };
    Some(c)
}

/// A MAC address in any common spelling as `aa:bb:cc:dd:ee:ff`; `None` for anything else, and
/// for all zeros (what Steam gives for some virtual adapters).
pub fn mac(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-' | '.' | ' ')).collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) || hex.chars().all(|c| c == '0') {
        return None;
    }
    let lower = hex.to_ascii_lowercase();
    Some((0..6).map(|i| &lower[i * 2..i * 2 + 2]).collect::<Vec<_>>().join(":"))
}

/// Steam's EOSType, roughly: Windows versions are negative-free small numbers, Linux are
/// negative in the -200s, macOS -100s.
fn steam_os(t: i32) -> Option<&'static str> {
    match t {
        -299..=-200 => Some("Linux"),
        -199..=-100 => Some("macOS"),
        1..=99 => Some("Windows"),
        _ => None,
    }
}

fn length_prefixed(b: &[u8]) -> Option<(&[u8], &[u8])> {
    let n = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
    let rest = &b[4..];
    (rest.len() >= n).then(|| rest.split_at(n))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pb<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
}

fn pb_varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*at)?;
        *at += 1;
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Every field of a protobuf message, in order; `None` if it's malformed.
fn pb_fields(b: &[u8]) -> Option<Vec<(u64, Pb<'_>)>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < b.len() {
        let key = pb_varint(b, &mut at)?;
        let v = match key & 7 {
            0 => Pb::Varint(pb_varint(b, &mut at)?),
            1 => {
                let v = u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?);
                at += 8;
                Pb::Fixed64(v)
            }
            2 => {
                let n = usize::try_from(pb_varint(b, &mut at)?).ok()?;
                let v = b.get(at..at.checked_add(n)?)?;
                at += n;
                Pb::Bytes(v)
            }
            5 => {
                let v = u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?);
                at += 4;
                Pb::Fixed32(v)
            }
            _ => return None,
        };
        out.push((key >> 3, v));
        if out.len() > 256 {
            return None;
        }
    }
    Some(out)
}

fn pb_varint_field(out: &mut Vec<u8>, field: u64, v: u64) {
    pb_put_varint(out, field << 3);
    pb_put_varint(out, v);
}

fn pb_put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Printable, trimmed, at most 80 characters.
fn clean(s: &str) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(80).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 50);

    #[test]
    fn playstation_on_and_resting() {
        let on = b"HTTP/1.1 200 Ok\nhost-id:A1B2C3D4E5F6\nhost-type:PS5\nhost-name:Living Room PS5\nhost-request-port:997\ndevice-discovery-protocol-version:00030010\nsystem-version:07020001\nrunning-app-name:Astro Bot\nrunning-app-titleid:PPSA01234\n";
        let c = parse_ps(IP, on).unwrap();
        assert_eq!((c.platform, c.model.as_str(), c.state), ("playstation", "PS5", "on"));
        assert_eq!(c.name.as_deref(), Some("Living Room PS5"));
        assert_eq!(c.playing.as_deref(), Some("Astro Bot"));
        assert_eq!(c.version.as_deref(), Some("7.02"));
        assert!(c.in_game);
        let rest = b"HTTP/1.1 620 Server Standby\nhost-id:A1B2\nhost-type:PS4\nhost-name:PS4-123\n";
        let c = parse_ps(IP, rest).unwrap();
        assert_eq!((c.model.as_str(), c.state, c.in_game), ("PS4", "standby", false));
        assert!(parse_ps(IP, b"HTTP/1.1 404 Not Found\n").is_none());
        assert!(parse_ps(IP, &[0xff, 0xfe]).is_none());
        assert_eq!(ps_search()[..4], *b"SRCH");
    }

    #[test]
    fn xbox_answer() {
        let req = xbox_search();
        assert_eq!(&req[..6], &[0xDD, 0x00, 0, 10, 0, 0]);
        let mut a = vec![0xDD, 0x01, 0, 0, 0, 2];
        a.extend([0, 0, 0, 0, 0, 1]);
        for s in ["Den Xbox", "DE7A1L5-UUID"] {
            a.extend((s.len() as u16).to_be_bytes());
            a.extend(s.as_bytes());
            a.push(0);
        }
        a.extend([0, 0, 0, 0]);
        let cert = rcgen::generate_simple_self_signed(vec!["FD00112233445566".into()]).unwrap();
        let der = cert.cert.der().to_vec();
        a.extend((der.len() as u16).to_be_bytes());
        a.extend(&der);
        let c = parse_xbox(IP, &a).unwrap();
        assert_eq!((c.platform, c.state), ("xbox", "on"));
        assert_eq!(c.name.as_deref(), Some("Den Xbox"));
        // rcgen's simple certificate is named "rcgen self signed cert".
        assert_eq!(c.id.as_deref(), Some("rcgen self signed cert"));
        assert!(parse_xbox(IP, &a[..12]).is_none());
        assert!(parse_xbox(IP, &[0xDD, 0x02, 0, 0]).is_none());
    }

    #[test]
    fn live_id_is_the_subject_not_the_issuer() {
        use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
        let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca.distinguished_name.push(DnType::CommonName, "Xbox Device CA");
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let issuer = Issuer::new(ca, KeyPair::generate().unwrap());
        let mut leaf = CertificateParams::new(Vec::<String>::new()).unwrap();
        leaf.distinguished_name.push(DnType::CommonName, "FD00112233445566");
        let der = leaf.signed_by(&KeyPair::generate().unwrap(), &issuer).unwrap().der().to_vec();
        assert_eq!(live_id(&der).as_deref(), Some("FD00112233445566"));
    }

    fn steam_status(body: &[u8], msg_type: u64) -> Vec<u8> {
        let mut header = Vec::new();
        pb_varint_field(&mut header, 1, 7);
        pb_varint_field(&mut header, 2, msg_type);
        pb_varint_field(&mut header, 3, 0xabc);
        let mut p = STEAM_MAGIC.to_vec();
        p.extend((header.len() as u32).to_le_bytes());
        p.extend(header);
        p.extend((body.len() as u32).to_le_bytes());
        p.extend(body);
        p
    }

    fn bytes_field(out: &mut Vec<u8>, field: u64, b: &[u8]) {
        pb_put_varint(out, (field << 3) | 2);
        pb_put_varint(out, b.len() as u64);
        out.extend(b);
    }

    #[test]
    fn steam_deck_and_pc() {
        let mut body = Vec::new();
        bytes_field(&mut body, 4, b"steamdeck");
        pb_varint_field(&mut body, 7, (-203i64) as u64);
        bytes_field(&mut body, 9, &[9, 1, 2, 3, 4, 5, 6, 7, 8]);
        pb_varint_field(&mut body, 14, 1);
        pb_varint_field(&mut body, 24, 1);
        let c = parse_steam(IP, &steam_status(&body, 1)).unwrap();
        assert_eq!((c.platform, c.model.as_str(), c.state), ("steam", "Steam Deck", "on"));
        assert_eq!((c.name.as_deref(), c.users, c.in_game), (Some("steamdeck"), Some(1), true));
        assert_eq!(c.id.as_deref(), Some("0000000000000abc"));

        let mut body = Vec::new();
        bytes_field(&mut body, 4, b"GAMING-PC");
        pb_varint_field(&mut body, 7, 20);
        pb_varint_field(&mut body, 13, 1);
        bytes_field(&mut body, 15, b"D8-BB-C1-0A-0B-0C");
        bytes_field(&mut body, 15, b"00-00-00-00-00-00");
        bytes_field(&mut body, 15, b"d8:bb:c1:0a:0b:0c");
        bytes_field(&mut body, 15, b"02:50:41:00:00:01");
        let c = parse_steam(IP, &steam_status(&body, 1)).unwrap();
        assert_eq!((c.model.as_str(), c.locked, c.in_game), ("Steam on Windows", true, false));
        assert_eq!(c.macs, ["d8:bb:c1:0a:0b:0c", "02:50:41:00:00:01"]);
        assert_eq!(mac("D8BB.C10A.0B0C").as_deref(), Some("d8:bb:c1:0a:0b:0c"));
        assert_eq!(mac("d8:bb:c1:0a:0b"), None);
        assert_eq!(mac("zz:bb:c1:0a:0b:0c"), None);

        assert!(parse_steam(IP, &steam_status(&body, 0)).is_none(), "a discovery isn't a status");
        assert!(parse_steam(IP, &steam_search(1)[..10]).is_none());
        let s = steam_search(5);
        assert_eq!(s[..8], STEAM_MAGIC);
        assert!(parse_steam(IP, &s).is_none());
    }

    #[test]
    fn xbox_power_on_request() {
        let p = xbox_power_on("FD00112233445566");
        assert_eq!(&p[..6], &[0xDD, 0x02, 0, 19, 0, 0]);
        assert_eq!(&p[6..8], &[0, 16]);
        assert_eq!(&p[8..24], b"FD00112233445566");
        assert_eq!(p[24], 0);
        assert_eq!(p.len(), 25);
        // Junk in an id never reaches the packet.
        assert_eq!(xbox_power_on("FD00\n\0x").len(), 6 + 2 + 5 + 1);
        assert!(tlv(&[0x30, 0x85, 1, 1, 1, 1, 1]).is_none());
        assert!(tlv(&[0x30, 0x05, 1]).is_none());
        assert!(live_id(&[0x30, 0x00]).is_none());
        assert_eq!(parse(IP, 4242, b"hello"), None);
    }

    #[test]
    fn protobuf_edges() {
        assert!(pb_fields(&[0x08]).is_none(), "a varint cut short");
        assert!(pb_fields(&[0x12, 0x05, 1]).is_none(), "bytes cut short");
        assert!(pb_fields(&[0x0b]).is_none(), "groups aren't read");
        let mut v = Vec::new();
        pb_put_varint(&mut v, u64::MAX);
        let mut at = 0;
        assert_eq!(pb_varint(&v, &mut at), Some(u64::MAX));
        assert_eq!(ps_version("12345"), "12345");
        assert_eq!(steam_os(-500), None);
    }
}
