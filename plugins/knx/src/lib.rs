//! KNX through a KNXnet/IP gateway (tunneling, UDP port 3671).
//!
//! With no address set, the plugin finds the gateway: a `SEARCH_REQUEST` (and the extended
//! one) to the KNXnet/IP multicast group 224.0.23.12, asking for answers to whatever address
//! asked, and the first gateway that offers tunneling is used; it's looked for again when it
//! stops answering, in case it moved.
//!
//! The plugin opens a tunnel to the gateway (`CONNECT_REQUEST`, NAT mode, so
//! the gateway answers to whatever address and port asked), then sends group telegrams in
//! `TUNNELING_REQUEST`s and reads the bus's from the gateway's. Every tunneling request is
//! acknowledged, both ways. A `CONNECTIONSTATE_REQUEST` each minute keeps the tunnel open;
//! when it goes, the plugin connects again and reads every state address. When the plugin
//! stops, the gateway closes the tunnel itself two minutes after the last heartbeat.
//!
//! KNX devices don't describe themselves, so entities come from config: one entry each in
//! `entity_list` (type, name, group address, and the state, brightness, stop and position
//! addresses, sensor value type, class and inversion that apply to its type). Settings from
//! 0.1 put each in one line of `entities`, which is still read:
//!
//! ```text
//! light | Kitchen | 1/0/1 | state=1/0/2 | brightness=1/0/3 | brightness_state=1/0/4
//! switch | Fan | 1/1/1 | state=1/1/2
//! binary_sensor | Window | 2/0/1 | class=window | invert=true
//! sensor | Living room | 3/0/1 | type=temperature
//! cover | Blind | 4/0/1 | stop=4/0/2 | position=4/0/3 | position_state=4/0/4
//! ```
//!
//! Both become the same [`Kind`], so an entity keeps its id when it moves from a line to an
//! entry.

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Instant;

const PORT: u16 = 3671;
const ANSWER: Duration = Duration::from_millis(1000);
/// How long to listen for state answers after reading every address.
const SETTLE: Duration = Duration::from_millis(1500);

/// Where KNXnet/IP devices listen for searches.
const SEARCH_GROUP: &str = "224.0.23.12";
/// How long to collect answers to a search.
const SEARCH_WINDOW: Duration = Duration::from_secs(3);

mod svc {
    pub const SEARCH_REQUEST: u16 = 0x0201;
    pub const SEARCH_RESPONSE: u16 = 0x0202;
    pub const SEARCH_REQUEST_EXT: u16 = 0x020b;
    pub const SEARCH_RESPONSE_EXT: u16 = 0x020c;
    pub const CONNECT_REQUEST: u16 = 0x0205;
    pub const CONNECT_RESPONSE: u16 = 0x0206;
    pub const CONNECTIONSTATE_REQUEST: u16 = 0x0207;
    pub const CONNECTIONSTATE_RESPONSE: u16 = 0x0208;
    pub const DISCONNECT_REQUEST: u16 = 0x0209;
    pub const DISCONNECT_RESPONSE: u16 = 0x020a;
    pub const TUNNELING_REQUEST: u16 = 0x0420;
    pub const TUNNELING_ACK: u16 = 0x0421;
}
/// cEMI message codes.
const L_DATA_REQ: u8 = 0x11;
const L_DATA_IND: u8 = 0x29;
/// APCI: what a group telegram does.
const GROUP_READ: u8 = 0x00;
const GROUP_RESPONSE: u8 = 0x40;
const GROUP_WRITE: u8 = 0x80;
/// An endpoint of 0.0.0.0:0: "answer where this came from" (NAT mode).
const NAT_HPAI: [u8; 8] = [8, 1, 0, 0, 0, 0, 0, 0];

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    host: String,
    #[serde(default)]
    entity_list: Vec<EntityCfg>,
    /// Settings from 0.1: one line per entity. Read after `entity_list`.
    #[serde(default)]
    entities: Vec<String>,
}

/// One entry of `entity_list`: each option of a 0.1 line as a field of its own.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
struct EntityCfg {
    r#type: String,
    name: String,
    group_address: String,
    state_address: String,
    brightness_address: String,
    brightness_state_address: String,
    stop_address: String,
    position_address: String,
    position_state_address: String,
    value_type: String,
    device_class: String,
    invert: bool,
}

impl EntityCfg {
    /// The entry as (kind, name), checked as a 0.1 line with the same options is.
    fn parse(&self) -> std::result::Result<(Kind, String), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("needs a name".into());
        }
        let mut o: BTreeMap<&str, &str> = BTreeMap::new();
        for (k, v) in [
            ("state", &self.state_address),
            ("brightness", &self.brightness_address),
            ("brightness_state", &self.brightness_state_address),
            ("stop", &self.stop_address),
            ("position", &self.position_address),
            ("position_state", &self.position_state_address),
            ("type", &self.value_type),
            ("class", &self.device_class),
        ] {
            if !v.trim().is_empty() {
                o.insert(k, v.trim());
            }
        }
        if self.invert {
            o.insert("invert", "true");
        }
        Ok((parse_kind(self.r#type.trim(), self.group_address.trim(), &o)?, name.to_string()))
    }
}

/// `1/2/3` (three levels) or `1/234` (two levels) -> the 16-bit group address.
fn parse_ga(s: &str) -> Option<u16> {
    let p: Vec<u32> = s.trim().split('/').map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    match p[..] {
        [m, mid, sub] if m < 32 && mid < 8 && sub < 256 => Some(((m << 11) | (mid << 8) | sub) as u16),
        [m, sub] if m < 32 && sub < 2048 => Some(((m << 11) | sub) as u16),
        _ => None,
    }
}

fn ga_string(a: u16) -> String {
    format!("{}/{}/{}", a >> 11, (a >> 8) & 7, a & 0xff)
}

/// DPT 9 (2-byte float): `0.01 * m * 2^e`.
fn dpt9_decode(d: &[u8]) -> Option<f64> {
    let raw = u16::from_be_bytes([*d.first()?, *d.get(1)?]);
    if raw == 0x7fff {
        return None; // invalid data
    }
    let mut m = (raw & 0x07ff) as i32;
    if raw & 0x8000 != 0 {
        m -= 2048;
    }
    let e = (raw >> 11) & 0x0f;
    Some(0.01 * m as f64 * f64::from(1u32 << e))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ValueType {
    Temperature,
    Humidity,
    Illuminance,
    Percent,
    Float,
}

impl ValueType {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "temperature" => ValueType::Temperature,
            "humidity" => ValueType::Humidity,
            "illuminance" => ValueType::Illuminance,
            "percent" => ValueType::Percent,
            "float" => ValueType::Float,
            _ => return None,
        })
    }
    fn decode(self, d: &[u8]) -> Option<f64> {
        match self {
            ValueType::Percent => Some((*d.first()? as f64 / 255.0 * 100.0).round()),
            _ => dpt9_decode(d).map(|v| (v * 100.0).round() / 100.0),
        }
    }
    fn class_and_unit(self) -> (Option<&'static str>, Option<&'static str>) {
        match self {
            ValueType::Temperature => (Some("temperature"), Some("°C")),
            ValueType::Humidity => (Some("humidity"), Some("%")),
            ValueType::Illuminance => (Some("illuminance"), Some("lx")),
            ValueType::Percent => (None, Some("%")),
            ValueType::Float => (None, None),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Switch { addr: u16, state: Option<u16> },
    Light { addr: u16, state: Option<u16>, bright: Option<u16>, bright_state: Option<u16> },
    BinarySensor { state: u16, invert: bool, class: Option<String> },
    Sensor { state: u16, vt: ValueType },
    Cover { mv: Option<u16>, stop: Option<u16>, pos: Option<u16>, pos_state: Option<u16> },
}

/// What a group address tells an entity.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Role {
    OnOff,
    Brightness,
    Value,
    Position,
}

/// One 0.1 config line -> (kind, name).
fn parse_line(line: &str) -> std::result::Result<(Kind, String), String> {
    let parts: Vec<&str> = line.split('|').map(str::trim).collect();
    let [kind, name, main, opts @ ..] = &parts[..] else {
        return Err("needs at least `type | name | group address`".into());
    };
    if name.is_empty() {
        return Err("needs a name".into());
    }
    let mut o: BTreeMap<&str, &str> = BTreeMap::new();
    for opt in opts.iter().filter(|s| !s.is_empty()) {
        let (k, v) = opt.split_once('=').ok_or_else(|| format!("`{opt}` should be key=value"))?;
        o.insert(k.trim(), v.trim());
    }
    Ok((parse_kind(kind, main, &o)?, name.to_string()))
}

/// An entity's type, main group address and options (the 0.1 line's `key=value`s) -> its kind.
fn parse_kind(kind: &str, main: &str, o: &BTreeMap<&str, &str>) -> std::result::Result<Kind, String> {
    let ga = |s: &str| parse_ga(s).ok_or_else(|| format!("`{s}` isn't a group address (like 1/2/3)"));
    let opt_ga = |k: &str| o.get(k).map(|s| ga(s)).transpose();
    let main = ga(main)?;
    let kind = match kind {
        "switch" => Kind::Switch { addr: main, state: opt_ga("state")? },
        "light" => Kind::Light {
            addr: main,
            state: opt_ga("state")?,
            bright: opt_ga("brightness")?,
            bright_state: opt_ga("brightness_state")?,
        },
        "binary_sensor" => Kind::BinarySensor {
            state: main,
            invert: o.get("invert").is_some_and(|v| *v == "true"),
            class: o.get("class").map(|s| s.to_string()),
        },
        "sensor" => {
            let t = o.get("type").copied().unwrap_or("float");
            let vt = ValueType::parse(t)
                .ok_or_else(|| format!("type `{t}` isn't one of temperature, humidity, illuminance, percent, float"))?;
            Kind::Sensor { state: main, vt }
        }
        "cover" => Kind::Cover {
            mv: Some(main),
            stop: opt_ga("stop")?,
            pos: opt_ga("position")?,
            pos_state: opt_ga("position_state")?,
        },
        other => return Err(format!("type `{other}` isn't one of light, switch, binary_sensor, sensor, cover")),
    };
    Ok(kind)
}

impl Kind {
    /// The unique id its entity is registered under.
    fn uid(&self) -> String {
        format!("{}_{}", self.domain(), ga_string(self.main()).replace('/', "_"))
    }
}

/// Entities as (kind, name), and notes to log.
type Configured = (Vec<(Kind, String)>, Vec<String>);

/// Every configured entity as (kind, name): `entity_list`'s entries, then the 0.1 lines. A
/// line for an entity an entry already has (the same type and group address) is passed over,
/// with a note to log.
fn configured(cfg: &Cfg) -> Result<Configured> {
    let mut out: Vec<(Kind, String)> = vec![];
    let mut notes = vec![];
    for (n, e) in cfg.entity_list.iter().enumerate() {
        let got = e.parse().map_err(|err| {
            let name = e.name.trim();
            let which =
                if name.is_empty() { format!("entity {}", n + 1) } else { format!("entity {} ({name})", n + 1) };
            Error::invalid(format!("{which}: {err}"))
        })?;
        out.push(got);
    }
    let entered = out.len();
    for (n, line) in cfg.entities.iter().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let (kind, name) = parse_line(line).map_err(|e| Error::invalid(format!("entity line {}: {e}", n + 1)))?;
        if out[..entered].iter().any(|(k, _)| k.uid() == kind.uid()) {
            notes.push(format!("entity line {} ({name}) is also in the entity list; the entry there is used", n + 1));
            continue;
        }
        out.push((kind, name));
    }
    Ok((out, notes))
}

impl Kind {
    fn domain(&self) -> &'static str {
        match self {
            Kind::Switch { .. } => "switch",
            Kind::Light { .. } => "light",
            Kind::BinarySensor { .. } => "binary_sensor",
            Kind::Sensor { .. } => "sensor",
            Kind::Cover { .. } => "cover",
        }
    }
    fn main(&self) -> u16 {
        match self {
            Kind::Switch { addr, .. } | Kind::Light { addr, .. } => *addr,
            Kind::BinarySensor { state, .. } | Kind::Sensor { state, .. } => *state,
            Kind::Cover { mv, pos, .. } => mv.or(*pos).unwrap_or(0),
        }
    }
    /// The addresses it listens to, and what each says. A command address counts as well:
    /// a wall switch writing to it changes the state too.
    fn listens(&self) -> Vec<(u16, Role)> {
        let mut v = vec![];
        match self {
            Kind::Switch { addr, state } => {
                v.push((*addr, Role::OnOff));
                v.extend(state.map(|a| (a, Role::OnOff)));
            }
            Kind::Light { addr, state, bright, bright_state } => {
                v.push((*addr, Role::OnOff));
                v.extend(state.map(|a| (a, Role::OnOff)));
                v.extend(bright.map(|a| (a, Role::Brightness)));
                v.extend(bright_state.map(|a| (a, Role::Brightness)));
            }
            Kind::BinarySensor { state, .. } => v.push((*state, Role::OnOff)),
            Kind::Sensor { state, .. } => v.push((*state, Role::Value)),
            Kind::Cover { pos, pos_state, .. } => {
                v.extend(pos.map(|a| (a, Role::Position)));
                v.extend(pos_state.map(|a| (a, Role::Position)));
            }
        }
        v
    }
    /// The addresses to read for the current state.
    fn reads(&self) -> Vec<u16> {
        match self {
            Kind::Switch { addr, state } => vec![state.unwrap_or(*addr)],
            Kind::Light { addr, state, bright, bright_state } => {
                let mut v = vec![state.unwrap_or(*addr)];
                v.extend(bright_state.or(*bright));
                v
            }
            Kind::BinarySensor { state, .. } | Kind::Sensor { state, .. } => vec![*state],
            Kind::Cover { pos, pos_state, .. } => pos_state.or(*pos).into_iter().collect(),
        }
    }
}

/// What an entity shows.
#[derive(Debug, Clone, Default, PartialEq)]
struct Shown {
    on: Option<bool>,
    /// 0-255.
    brightness: Option<u8>,
    value: Option<f64>,
    /// Home Assistant's way: 100 open, 0 closed.
    position: Option<u8>,
}

struct Ent {
    kind: Kind,
    entity: Entity,
    shown: Shown,
}

impl Ent {
    fn render(&self) -> (String, Value) {
        let s = &self.shown;
        let onoff = |o: Option<bool>| match o {
            Some(true) => "on",
            Some(false) => "off",
            None => "unknown",
        };
        match &self.kind {
            Kind::Switch { .. } => (onoff(s.on).into(), json!({})),
            Kind::Light { bright, .. } => {
                let mode = if bright.is_some() { "brightness" } else { "onoff" };
                let mut a = json!({ "supported_color_modes": [mode] });
                if s.on == Some(true) {
                    a["color_mode"] = json!(mode);
                    if let Some(b) = s.brightness.filter(|_| bright.is_some()) {
                        a["brightness"] = json!(b);
                    }
                }
                (onoff(s.on).into(), a)
            }
            Kind::BinarySensor { .. } => (onoff(s.on).into(), json!({})),
            Kind::Sensor { .. } => (s.value.map_or("unknown".into(), |v| v.to_string()), json!({})),
            Kind::Cover { .. } => {
                let state = match s.position {
                    Some(0) => "closed",
                    Some(_) => "open",
                    None => "unknown",
                };
                let mut a = json!({});
                if let Some(p) = s.position {
                    a["current_position"] = json!(p);
                }
                (state.into(), a)
            }
        }
    }

    fn publish(&mut self) -> Result<()> {
        let (state, a) = self.render();
        self.entity.set(&state, a).map(|_| ())
    }

    /// Apply a telegram's data for `role`.
    fn apply(&mut self, role: Role, d: &[u8]) {
        let Some(&first) = d.first() else { return };
        match (role, &self.kind) {
            (Role::OnOff, Kind::BinarySensor { invert, .. }) => self.shown.on = Some((first & 1 == 1) != *invert),
            (Role::OnOff, _) => self.shown.on = Some(first & 1 == 1),
            (Role::Brightness, _) => {
                self.shown.brightness = Some(first);
                self.shown.on = Some(first > 0);
            }
            (Role::Value, Kind::Sensor { vt, .. }) => self.shown.value = vt.decode(d),
            // KNX: 0% open, 100% closed.
            (Role::Position, _) => self.shown.position = Some(100 - (first as f64 / 255.0 * 100.0).round() as u8),
            _ => {}
        }
    }
}

/// A received frame's service type and body.
fn split(d: &[u8]) -> Option<(u16, &[u8])> {
    if d.len() < 6 || d[0] != 6 || d[1] != 0x10 {
        return None;
    }
    let len = u16::from_be_bytes([d[4], d[5]]) as usize;
    if len < 6 || len > d.len() {
        return None;
    }
    Some((u16::from_be_bytes([d[2], d[3]]), &d[6..len]))
}

fn frame(service: u16, body: &[u8]) -> Vec<u8> {
    let mut f = vec![6, 0x10];
    f.extend_from_slice(&service.to_be_bytes());
    f.extend_from_slice(&((6 + body.len()) as u16).to_be_bytes());
    f.extend_from_slice(body);
    f
}

/// An L_Data.req to group address `dst`. `small` data (6 bits or less: booleans) goes in the
/// APCI byte itself; other data follows it.
fn cemi(dst: u16, apci: u8, small: Option<u8>, data: &[u8]) -> Vec<u8> {
    let mut c = vec![L_DATA_REQ, 0, 0xbc, 0xe0, 0, 0];
    c.extend_from_slice(&dst.to_be_bytes());
    c.push((1 + data.len()) as u8);
    c.push(0);
    c.push(apci | small.unwrap_or(0) & 0x3f);
    c.extend_from_slice(data);
    c
}

/// A group telegram from the bus: (destination, APCI, data). Data from the APCI byte comes
/// back as one byte.
fn parse_cemi(c: &[u8]) -> Option<(u16, u8, Vec<u8>)> {
    if *c.first()? != L_DATA_IND {
        return None;
    }
    let base = 2 + *c.get(1)? as usize;
    let ctrl2 = *c.get(base + 1)?;
    if ctrl2 & 0x80 == 0 {
        return None; // to a device, not a group
    }
    let dst = u16::from_be_bytes([*c.get(base + 4)?, *c.get(base + 5)?]);
    let len = *c.get(base + 6)? as usize;
    let apdu = c.get(base + 7..base + 8 + len)?;
    if apdu[0] & 0x03 != 0 {
        return None;
    }
    let apci = apdu[1] & 0xc0;
    let data = if len == 1 { vec![apdu[1] & 0x3f] } else { apdu[2..].to_vec() };
    Some((dst, apci, data))
}

/// A KNXnet/IP device's answer to a search.
#[derive(Debug, PartialEq)]
struct Found {
    /// Its control endpoint, unless it gave 0.0.0.0 (then it's where the answer came from).
    ip: Option<String>,
    name: String,
    /// Its individual address on the bus.
    address: u16,
    tunneling: bool,
}

/// A `SEARCH_RESPONSE` (or the extended one) body: the control endpoint, then description
/// blocks: device information (type 1) and supported service families (type 2, where 4 is
/// tunneling).
fn parse_search(body: &[u8]) -> Option<Found> {
    if body.len() < 8 || body[0] != 8 {
        return None;
    }
    let ip = (body[2..6] != [0; 4]).then(|| format!("{}.{}.{}.{}", body[2], body[3], body[4], body[5]));
    let mut found = Found { ip, name: String::new(), address: 0, tunneling: false };
    let mut i = 8;
    while i + 2 <= body.len() {
        let len = body[i] as usize;
        if len < 2 || i + len > body.len() {
            break;
        }
        let dib = &body[i..i + len];
        match dib[1] {
            1 if len >= 54 => {
                found.address = u16::from_be_bytes([dib[4], dib[5]]);
                // ISO 8859-1, padded with zeros.
                found.name = dib[24..54]
                    .iter()
                    .take_while(|b| **b != 0)
                    .map(|b| *b as char)
                    .collect::<String>()
                    .trim()
                    .to_string();
            }
            2 => found.tunneling = dib[2..].chunks(2).any(|c| c[0] == 4),
            _ => {}
        }
        i += len;
    }
    Some(found)
}

/// An individual address as `area.line.device`.
fn ia_string(a: u16) -> String {
    format!("{}.{}.{}", a >> 12, (a >> 8) & 0x0f, a & 0xff)
}

struct Knx {
    sock: UdpSocket,
    host: String,
    /// No address was set: the gateway is found on the network.
    discover: bool,
    channel: Option<u8>,
    seq: u8,
    last_rx_seq: Option<u8>,
    ents: Vec<Ent>,
    /// Group address -> (entity index, role).
    routes: BTreeMap<u16, Vec<(usize, Role)>>,
    /// Set when a connection state answer comes.
    alive: bool,
}

impl Knx {
    fn send(&self, service: u16, body: &[u8]) -> Result<()> {
        self.sock.send_to(&self.host, PORT, &frame(service, body))
    }

    /// Handle one frame from the gateway. Returns the (channel, sequence) of a tunneling ack.
    fn handle(&mut self, d: &[u8]) -> Result<Option<(u8, u8)>> {
        let Some((service, body)) = split(d) else { return Ok(None) };
        match service {
            svc::TUNNELING_REQUEST if body.len() >= 4 => {
                let (ch, seq) = (body[1], body[2]);
                if Some(ch) != self.channel {
                    return Ok(None);
                }
                self.send(svc::TUNNELING_ACK, &[4, ch, seq, 0])?;
                // A repeat (our ack got lost): acknowledged again, not applied again.
                if self.last_rx_seq == Some(seq) {
                    return Ok(None);
                }
                self.last_rx_seq = Some(seq);
                if let Some((dst, apci, data)) = parse_cemi(&body[4..])
                    && (apci == GROUP_WRITE || apci == GROUP_RESPONSE)
                {
                    self.on_group(dst, &data)?;
                }
            }
            svc::TUNNELING_ACK if body.len() >= 4 => return Ok(Some((body[1], body[2]))),
            svc::CONNECTIONSTATE_RESPONSE if body.len() >= 2 => {
                if Some(body[0]) == self.channel && body[1] == 0 {
                    self.alive = true;
                }
            }
            svc::DISCONNECT_REQUEST if !body.is_empty() => {
                self.send(svc::DISCONNECT_RESPONSE, &[body[0], 0])?;
                if Some(body[0]) == self.channel {
                    warn!("the KNX gateway closed the tunnel");
                    self.channel = None;
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn on_group(&mut self, dst: u16, data: &[u8]) -> Result<()> {
        let Some(routes) = self.routes.get(&dst) else { return Ok(()) };
        for &(i, role) in routes {
            let e = &mut self.ents[i];
            e.apply(role, data);
            e.publish()?;
        }
        Ok(())
    }

    /// Handle what arrives within `window` (zero: only what's already waiting).
    fn pump(&mut self, window: Duration) -> Result<()> {
        let end = Instant::now() + window;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let Some(d) = self.sock.receive(512, left)? else { return Ok(()) };
            self.handle(&d.data)?;
        }
    }

    /// Asks every KNXnet/IP device on the network where it is; the first that tunnels.
    fn search(&mut self) -> Result<Option<String>> {
        let body = NAT_HPAI;
        self.sock.multicast(SEARCH_GROUP, PORT, &frame(svc::SEARCH_REQUEST, &body))?;
        self.sock.multicast(SEARCH_GROUP, PORT, &frame(svc::SEARCH_REQUEST_EXT, &body))?;
        let mut seen: Vec<String> = vec![];
        let mut pick = None;
        for d in self.sock.collect(SEARCH_WINDOW, 512) {
            let Some((service, b)) = split(&d.data) else { continue };
            if service != svc::SEARCH_RESPONSE && service != svc::SEARCH_RESPONSE_EXT {
                // A bus telegram for a tunnel open before: handled as usual.
                self.handle(&d.data)?;
                continue;
            }
            let Some(f) = parse_search(b) else { continue };
            let ip = f.ip.clone().unwrap_or_else(|| d.address.clone());
            if seen.contains(&ip) {
                continue;
            }
            seen.push(ip.clone());
            let name = if f.name.is_empty() { "(no name)".to_string() } else { f.name.clone() };
            if f.tunneling {
                info!("KNX gateway {name} ({}) at {ip}", ia_string(f.address));
                pick.get_or_insert(ip);
            } else {
                info!("KNX device {name} ({}) at {ip} doesn't tunnel; not used", ia_string(f.address));
            }
        }
        Ok(pick)
    }

    /// Finds the gateway, when it's found on the network and `again` or not found yet.
    fn locate(&mut self, again: bool) -> Result<()> {
        if !self.discover || (!again && !self.host.is_empty()) {
            return Ok(());
        }
        match self.search()? {
            Some(ip) => {
                if !self.host.is_empty() && self.host != ip {
                    info!("the KNX gateway moved from {} to {ip}", self.host);
                }
                self.host = ip;
                Ok(())
            }
            None if self.host.is_empty() => Err(Error::unavailable(
                "no KNX gateway answered the search; if it's on another network, set its address",
            )),
            None => Ok(()),
        }
    }

    fn connect(&mut self) -> Result<()> {
        self.locate(false)?;
        let mut body = NAT_HPAI.to_vec();
        body.extend_from_slice(&NAT_HPAI);
        body.extend_from_slice(&[4, 4, 2, 0]); // tunnel, link layer
        self.send(svc::CONNECT_REQUEST, &body)?;
        let end = Instant::now() + ANSWER * 2;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let Some(d) = self.sock.receive(512, left)? else {
                bail!("the KNX gateway at {} didn't answer", self.host);
            };
            let Some((svc::CONNECT_RESPONSE, b)) = split(&d.data) else { continue };
            match b {
                [ch, 0, ..] => {
                    self.channel = Some(*ch);
                    self.seq = 0;
                    self.last_rx_seq = None;
                    info!("tunnel {ch} open to the KNX gateway at {}", self.host);
                    return Ok(());
                }
                [_, 0x24, ..] => bail!("the KNX gateway has no free tunnel (close another connection to it)"),
                [_, status, ..] => bail!("the KNX gateway refused the tunnel (status {status:#04x})"),
                _ => continue,
            }
        }
    }

    /// Send a group telegram and wait for the gateway's ack, trying twice.
    fn telegram(&mut self, dst: u16, apci: u8, small: Option<u8>, data: &[u8]) -> Result<()> {
        if self.channel.is_none() {
            self.reconnect()?;
        }
        let ch = self.channel.ok_or_else(|| Error::unavailable("no tunnel to the KNX gateway"))?;
        let seq = self.seq;
        let mut body = vec![4, ch, seq, 0];
        body.extend_from_slice(&cemi(dst, apci, small, data));
        for _ in 0..2 {
            self.send(svc::TUNNELING_REQUEST, &body)?;
            let end = Instant::now() + ANSWER;
            loop {
                let left = end.saturating_duration_since(Instant::now());
                let Some(d) = self.sock.receive(512, left)? else { break };
                if self.handle(&d.data)? == Some((ch, seq)) {
                    self.seq = seq.wrapping_add(1);
                    return Ok(());
                }
            }
        }
        // The spec's answer to a lost ack: the tunnel is gone.
        self.channel = None;
        Err(Error::unavailable(format!("the KNX gateway didn't acknowledge a telegram to {}", ga_string(dst))))
    }

    fn write_bool(&mut self, dst: u16, v: bool) -> Result<()> {
        self.telegram(dst, GROUP_WRITE, Some(u8::from(v)), &[])
    }

    fn write_byte(&mut self, dst: u16, v: u8) -> Result<()> {
        self.telegram(dst, GROUP_WRITE, None, &[v])
    }

    /// Ask for every state, and take the answers that come.
    fn read_all(&mut self) -> Result<()> {
        let mut seen = vec![];
        for a in self.ents.iter().flat_map(|e| e.kind.reads()).collect::<Vec<_>>() {
            if !seen.contains(&a) {
                seen.push(a);
                self.telegram(a, GROUP_READ, None, &[])?;
            }
        }
        self.pump(SETTLE)
    }

    fn reconnect(&mut self) -> Result<()> {
        let mut got = self.connect();
        if let Err(e) = &got
            && self.discover
            && !self.host.is_empty()
        {
            // It may have a new address: look again.
            let before = self.host.clone();
            debug!("{e}; searching again");
            match self.locate(true) {
                Ok(()) if self.host != before => got = self.connect(),
                Ok(()) => {}
                Err(e) => got = Err(e),
            }
        }
        let got = got.and_then(|_| self.read_all());
        if got.is_err() {
            for e in &mut self.ents {
                e.entity.unavailable()?;
            }
        }
        got
    }

    fn heartbeat(&mut self) -> Result<()> {
        let Some(ch) = self.channel else { return self.reconnect() };
        let mut body = vec![ch, 0];
        body.extend_from_slice(&NAT_HPAI);
        for _ in 0..3 {
            self.alive = false;
            self.send(svc::CONNECTIONSTATE_REQUEST, &body)?;
            let end = Instant::now() + ANSWER * 2;
            while !self.alive && Instant::now() < end {
                let left = end.saturating_duration_since(Instant::now());
                let Some(d) = self.sock.receive(512, left)? else { break };
                self.handle(&d.data)?;
            }
            if self.alive {
                return Ok(());
            }
        }
        warn!("the KNX tunnel stopped answering; connecting again");
        self.channel = None;
        self.reconnect()
    }

    fn index_for(&self, entity_id: &str) -> Option<usize> {
        self.ents.iter().position(|e| e.entity.id == entity_id)
    }

    fn command(&mut self, i: usize, call: &ServiceCall) -> Result<()> {
        let kind = self.ents[i].kind.clone();
        let on = self.ents[i].shown.on;
        let mut optimistic = self.ents[i].shown.clone();
        match (&kind, call.service.as_str()) {
            (Kind::Switch { addr, .. } | Kind::Light { addr, .. }, "turn_off") => {
                self.write_bool(*addr, false)?;
                optimistic.on = Some(false);
            }
            (Kind::Switch { addr, .. } | Kind::Light { addr, .. }, "toggle") => {
                let to = on != Some(true);
                self.write_bool(*addr, to)?;
                optimistic.on = Some(to);
            }
            (Kind::Switch { addr, .. }, "turn_on") => {
                self.write_bool(*addr, true)?;
                optimistic.on = Some(true);
            }
            (Kind::Light { addr, bright, .. }, "turn_on") => {
                let level = match (call.f64("brightness"), call.f64("brightness_pct")) {
                    (Some(v), _) => Some(v),
                    (None, Some(p)) => Some(p / 100.0 * 255.0),
                    _ => None,
                };
                match (level, bright) {
                    (Some(v), Some(b)) => {
                        let v = v.round().clamp(1.0, 255.0) as u8;
                        self.write_byte(*b, v)?;
                        optimistic.brightness = Some(v);
                    }
                    (Some(_), None) => return Err(Error::unsupported("this light has no brightness address")),
                    _ => self.write_bool(*addr, true)?,
                }
                optimistic.on = Some(true);
            }
            (Kind::Cover { mv, .. }, "open_cover" | "close_cover") => {
                let mv = mv.ok_or_else(|| Error::unsupported("this cover has no move address"))?;
                let close = call.service == "close_cover";
                // DPT 1.008: 0 up, 1 down.
                self.write_bool(mv, close)?;
                optimistic.position = Some(if close { 0 } else { 100 });
            }
            (Kind::Cover { stop, .. }, "stop_cover") => {
                let stop = stop.ok_or_else(|| Error::unsupported("this cover has no stop address"))?;
                self.write_bool(stop, true)?;
            }
            (Kind::Cover { pos, .. }, "set_cover_position") => {
                let pos = pos.ok_or_else(|| Error::unsupported("this cover has no position address"))?;
                let p = call.f64("position").ok_or_else(|| Error::invalid("set_cover_position needs `position`"))?;
                let p = p.round().clamp(0.0, 100.0);
                self.write_byte(pos, ((100.0 - p) / 100.0 * 255.0).round() as u8)?;
                optimistic.position = Some(p as u8);
            }
            _ => return Err(call.unsupported()),
        }
        // Actuators report back on their state addresses; take what's come, and show what was
        // sent for whatever has no state address to report on.
        self.pump(Duration::from_millis(300))?;
        let e = &mut self.ents[i];
        let reports = match &e.kind {
            Kind::Switch { state, .. } => state.is_some(),
            Kind::Light { state, bright_state, bright, .. } => {
                state.is_some() && (bright.is_none() || bright_state.is_some())
            }
            Kind::Cover { pos_state, .. } => pos_state.is_some(),
            _ => true,
        };
        if !reports {
            e.shown = optimistic;
            e.publish()?;
        }
        Ok(())
    }
}

impl Plugin for Knx {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let host = cfg.host.trim().to_string();
        let discover = host.is_empty();
        // Found on the network: one device id whatever address the gateway has.
        let id = if discover { "knx:bus".to_string() } else { format!("knx:{host}") };
        let dev = DeviceInfo::new(id, "KNX").manufacturer("KNX").model("KNXnet/IP tunnel");
        let mut ents = vec![];
        let mut routes: BTreeMap<u16, Vec<(usize, Role)>> = BTreeMap::new();
        let (configured, notes) = configured(&cfg)?;
        for note in notes {
            info!("{note}");
        }
        for (kind, name) in configured {
            let uid = kind.uid();
            let mut desc = EntityDescription::new(kind.domain(), uid).name(&name).device(&dev);
            match &kind {
                Kind::Sensor { vt, .. } => {
                    let (class, unit) = vt.class_and_unit();
                    desc = desc.state_class("measurement");
                    if let Some(c) = class {
                        desc = desc.device_class(c);
                    }
                    if let Some(u) = unit {
                        desc = desc.unit(u);
                    }
                }
                Kind::BinarySensor { class: Some(c), .. } => desc = desc.device_class(c),
                Kind::Cover { mv, stop, pos, .. } => {
                    let f = if mv.is_some() { 1 | 2 } else { 0 }
                        | if pos.is_some() { 4 } else { 0 }
                        | if stop.is_some() { 8 } else { 0 };
                    desc = desc.features(f);
                }
                _ => {}
            }
            let i = ents.len();
            for (a, role) in kind.listens() {
                routes.entry(a).or_default().push((i, role));
            }
            let e = Ent { kind, entity: Entity::register(desc, "unknown", json!({}))?, shown: Shown::default() };
            ents.push(e);
        }
        if ents.is_empty() {
            warn!("no KNX entities are set up yet: add them under entities");
        }
        for e in &mut ents {
            e.publish()?;
        }
        let mut me = Knx {
            sock: UdpSocket::open()?,
            host,
            discover,
            channel: None,
            seq: 0,
            last_rx_seq: None,
            ents,
            routes,
            alive: false,
        };
        if let Err(e) = me.reconnect() {
            warn!("{e}; trying again in a minute");
        }
        timers::every("rx", Duration::from_secs(1))?;
        timers::every("heartbeat", Duration::from_secs(60))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "heartbeat" => self.heartbeat(),
            _ if self.channel.is_some() => self.pump(Duration::ZERO),
            _ => Ok(()),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        for eid in call.entity_ids.clone() {
            if let Some(i) = self.index_for(&eid) {
                self.command(i, &call)?;
            }
        }
        Ok(None)
    }
}

export_plugin!(Knx);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_answers() {
        let mut b = vec![8, 1, 192, 168, 1, 30, 0x0e, 0x57, 54, 1, 2, 0, 0x11, 0xfa, 0, 0];
        b.extend_from_slice(&[0; 16]);
        let mut name = *b"IP Interface 1\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
        name[29] = 0;
        b.extend_from_slice(&name);
        b.extend_from_slice(&[8, 2, 2, 1, 3, 1, 4, 1]);
        let f = parse_search(&b).unwrap();
        assert_eq!(
            f,
            Found { ip: Some("192.168.1.30".into()), name: "IP Interface 1".into(), address: 0x11fa, tunneling: true }
        );
        assert_eq!(ia_string(f.address), "1.1.250");
        // A router without tunneling, giving 0.0.0.0 as its endpoint.
        let r = parse_search(&[8, 1, 0, 0, 0, 0, 0, 0, 6, 2, 2, 1, 5, 1]).unwrap();
        assert_eq!((r.ip, r.tunneling), (None, false));
    }

    #[test]
    fn group_addresses() {
        assert_eq!(parse_ga("1/2/3"), Some(0x0a03));
        assert_eq!(parse_ga("1/515"), Some(0x0a03));
        assert_eq!(parse_ga("32/0/0"), None);
        assert_eq!(ga_string(0x0a03), "1/2/3");
    }

    fn cfg(v: Value) -> Cfg {
        runewatt_plugin_sdk::serde_json::from_value(v).unwrap()
    }

    #[test]
    fn entries_read_as_the_lines_they_replace() {
        let c = cfg(json!({
            "entity_list": [
                {"type": "light", "name": "Kitchen", "group_address": "1/0/1", "state_address": "1/0/2",
                 "brightness_address": "1/0/3", "brightness_state_address": "1/0/4"},
                {"type": "binary_sensor", "name": "Window", "group_address": "2/0/1", "device_class": "window",
                 "invert": true, "value_type": "float"},
                {"type": "sensor", "name": "Living room", "group_address": "3/0/1", "value_type": "temperature",
                 "invert": false},
                {"type": "cover", "name": "Blind", "group_address": "4/0/1", "stop_address": "4/0/2",
                 "position_address": " 4/0/3 ", "position_state_address": "4/0/4"}
            ],
            "entities": [
                "switch | Fan | 1/1/1 | state=1/1/2",
                "sensor | Old name | 3/0/1 | type=humidity"
            ]
        }));
        let lines = [
            "light | Kitchen | 1/0/1 | state=1/0/2 | brightness=1/0/3 | brightness_state=1/0/4",
            "binary_sensor | Window | 2/0/1 | class=window | invert=true",
            "sensor | Living room | 3/0/1 | type=temperature",
            "cover | Blind | 4/0/1 | stop=4/0/2 | position=4/0/3 | position_state=4/0/4",
            "switch | Fan | 1/1/1 | state=1/1/2",
        ];
        let want: Vec<(Kind, String)> = lines.iter().map(|l| parse_line(l).unwrap()).collect();
        // The line for 3/0/1 is passed over: the entry for it wins.
        let (got, notes) = configured(&c).unwrap();
        assert_eq!(got, want);
        assert_eq!(notes, ["entity line 2 (Old name) is also in the entity list; the entry there is used"]);
        assert_eq!(want[0].0.uid(), "light_1_0_1");

        let bad = |e: Value| configured(&cfg(json!({ "entity_list": [e] }))).unwrap_err().to_string();
        assert!(bad(json!({"type": "dimmer", "name": "Hall", "group_address": "1/3/1"})).contains("entity 1 (Hall)"));
        assert!(bad(json!({"type": "switch", "group_address": "1/3/1"})).contains("needs a name"));
        assert!(
            bad(json!({"type": "switch", "name": "Hall", "group_address": "1/3/1", "state_address": "1/8/1"}))
                .contains("isn't a group address")
        );
        assert!(
            bad(json!({"type": "sensor", "name": "Hall", "group_address": "1/3/1", "value_type": "x"}))
                .contains("isn't one of temperature")
        );
    }

    #[test]
    fn two_byte_floats() {
        assert_eq!(dpt9_decode(&[0x0c, 0x1a]), Some(21.0)); // 21.00 °C
        assert_eq!(dpt9_decode(&[0x87, 0x9c]), Some(-1.0));
        assert_eq!(dpt9_decode(&[0x7f, 0xff]), None);
    }
}
