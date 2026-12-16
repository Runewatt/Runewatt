//! Tuya Wi-Fi devices (Smart Life and the hundreds of brands built on Tuya) over their
//! local connection: TCP port 6668, protocol versions 3.3, 3.4 and 3.5, encrypted with
//! each device's local key. No cloud at run time.
//!
//! A device is a set of numbered data points (DPs): `{"1": true, "20": 350}`. With a Tuya
//! cloud project in the settings, each device's local key and its thing model come from
//! the cloud once (see [`cloud`]), and the model says what each DP is: a switch, a number
//! with its range and unit, a choice from a list, a reading. Without it, each true/false DP
//! becomes a switch and every other one a sensor. `tuya_local.set_dp` writes any DP. DP 1
//! is the main switch on nearly every device. Data points that together are a light, a
//! fan, a cover or a thermostat become one entity of that kind (see [`group`]).
//!
//! The device answers status queries (`DP_QUERY`), takes changes (`CONTROL`) and sends a
//! `STATUS` frame by itself whenever something changes, so one long-lived connection with
//! a heartbeat every 10 seconds follows it. Devices take only one or two connections at a
//! time: close the phone app's local control, or another integration, if it won't connect.
//!
//! Devices announce themselves every few seconds on UDP 6666 and 6667 (see [`discover`]).
//! The plugin listens there, broadcasting every five minutes (and soon after a device can't
//! be reached) so the host lets the announcements through. A device's address may be left
//! out then, and follows the device when it moves; with a cloud project, devices that aren't
//! in the settings are added by themselves.

mod cloud;
mod discover;
mod group;
mod proto;

use cloud::{Cloud, Prop, Spec};
use group::{Group, View};
use proto::*;
use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const PORT: u16 = 6668;
const CONNECT: Duration = Duration::from_secs(3);
const IO: Duration = Duration::from_secs(5);
/// How long to wait for a device to answer in a version it may not speak.
const PROBE: Duration = Duration::from_secs(3);
const HEARTBEAT_MS: u64 = 10_000;
const RETRY_MS: u64 = 15_000;
/// Ask the cloud for a new key at most this often.
const REKEY_MS: u64 = 600_000;
const VERSIONS: [Ver; 3] = [Ver::V33, Ver::V34, Ver::V35];
/// Broadcast (to hear the announcements) this often, and at most this often when a device
/// can't be reached.
const SCAN_MS: u64 = 300_000;
const RESCAN_MS: u64 = 60_000;

#[derive(Deserialize)]
struct Cfg {
    /// One entry per device.
    #[serde(default)]
    local_devices: Vec<DeviceCfg>,
    /// Names for single data points.
    #[serde(default)]
    dp_names: Vec<DpName>,
    /// From 0.1, still read: `address | device id | local key | name | options` lines, and
    /// the addresses they may use. A device in `local_devices` takes the place of its line.
    #[serde(default)]
    devices: Vec<String>,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "thirty")]
    poll_seconds: u64,
    /// A Tuya cloud project, for the local keys and what the data points are.
    #[serde(default)]
    access_id: String,
    #[serde(default)]
    access_secret: String,
    #[serde(default = "us")]
    region: String,
    #[serde(default = "yes")]
    discover: bool,
}
fn us() -> String {
    "us".into()
}
fn yes() -> bool {
    true
}
fn thirty() -> u64 {
    30
}

/// One device in the settings' list.
#[derive(Deserialize)]
struct DeviceCfg {
    device_id: String,
    #[serde(default)]
    address: String,
    #[serde(default)]
    local_key: String,
    #[serde(default)]
    name: String,
    /// `auto` (or left out), `3.3`, `3.4` or `3.5`.
    #[serde(default)]
    version: String,
    #[serde(default)]
    inverted: bool,
}

/// A name for one data point of one device.
#[derive(Deserialize)]
struct DpName {
    device_id: String,
    dp: u32,
    name: String,
}

/// One device from the settings: an entry of the list, or an older line. The key may be left
/// out when the cloud provides it.
#[derive(Debug, Clone)]
struct Line {
    host: String,
    id: String,
    key: Option<[u8; 16]>,
    name: Option<String>,
    ver: Option<Ver>,
    labels: BTreeMap<String, String>,
    /// A cover that counts its position the other way (100 closed).
    inverted: bool,
}

/// A 16-character local key, or none when left empty.
fn local_key(k: &str, id: &str) -> Result<Option<[u8; 16]>> {
    match k {
        "" => Ok(None),
        k => Ok(Some(<[u8; 16]>::try_from(k.as_bytes()).map_err(|_| {
            Error::invalid(format!("the local key for {id} should be 16 characters, not {}", k.len()))
        })?)),
    }
}

/// An entry of the device list.
fn entry_line(e: &DeviceCfg, cloud: bool, discover: bool) -> Result<Line> {
    let id = e.device_id.trim();
    if id.is_empty() {
        bail!("a device in the list has no device id");
    }
    let host = e.address.trim();
    if host.is_empty() && !discover {
        bail!("{id} needs its address while finding devices is off");
    }
    let key = local_key(e.local_key.trim(), id)?;
    if key.is_none() && !cloud {
        bail!("{id} needs its local key, or a Tuya cloud project set up to fetch it");
    }
    let ver = match e.version.trim() {
        "" | "auto" => None,
        v => Some(Ver::parse(v).ok_or_else(|| Error::invalid(format!("{id}: version {v} isn't 3.3, 3.4 or 3.5")))?),
    };
    let name = Some(e.name.trim()).filter(|n| !n.is_empty()).map(str::to_string);
    Ok(Line {
        host: host.to_string(),
        id: id.to_string(),
        key,
        name,
        ver,
        labels: BTreeMap::new(),
        inverted: e.inverted,
    })
}

/// The devices in the settings: the older lines first, in their order, then the list. The
/// list wins for a device in both, and an older line for it isn't read at all. Data point
/// names go on the device they name.
fn configured(cfg: &Cfg, cloud: bool) -> Result<Vec<Line>> {
    let mut new: Vec<Line> = vec![];
    for e in &cfg.local_devices {
        let l = entry_line(e, cloud, cfg.discover)?;
        if new.iter().any(|o| o.id == l.id) {
            bail!("{} is listed twice", l.id);
        }
        new.push(l);
    }
    let mut lines: Vec<Line> = vec![];
    for s in &cfg.devices {
        let id = s.split('|').nth(1).map(str::trim).unwrap_or("");
        if new.iter().any(|n| n.id == id) {
            continue;
        }
        if let Some(l) = parse_line(s, &cfg.hosts, cloud, cfg.discover)? {
            if lines.iter().any(|o| o.id == l.id) {
                bail!("{} is listed twice", l.id);
            }
            lines.push(l);
        }
    }
    lines.extend(new);
    let names = dp_names(&cfg.dp_names);
    for l in &mut lines {
        if let Some(n) = names.get(&l.id) {
            l.labels.extend(n.clone());
        }
    }
    Ok(lines)
}

/// Data point names by device id, then data point.
fn dp_names(list: &[DpName]) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for n in list {
        let (id, name) = (n.device_id.trim(), n.name.trim());
        if !id.is_empty() && !name.is_empty() {
            out.entry(id.to_string()).or_default().insert(n.dp.to_string(), name.to_string());
        }
    }
    out
}

/// An older line: `address | device id | local key | name | options`.
fn parse_line(s: &str, hosts: &[String], cloud: bool, discover: bool) -> Result<Option<Line>> {
    if s.trim().is_empty() {
        return Ok(None);
    }
    let f: Vec<&str> = s.split('|').map(str::trim).collect();
    let need = if cloud { 2 } else { 3 };
    if f.len() < need || f[1..need].iter().any(|x| x.is_empty()) || (f[0].is_empty() && !discover) {
        bail!(
            "\"{}\" should be address | device id | local key | name (the name and options are optional, the key too with a Tuya cloud project set up, and the address while finding devices is on)",
            s.trim()
        );
    }
    let (host, id) = (f[0], f[1]);
    let key = local_key(f.get(2).copied().unwrap_or(""), id)?;
    if !host.is_empty() && !hosts.iter().any(|h| h.trim().eq_ignore_ascii_case(host)) {
        bail!(
            "{host} (for {id}) isn't in the device addresses (older setting): add it there too, or add the device to the device list instead"
        );
    }
    let name = f.get(3).filter(|n| !n.is_empty()).map(|n| n.to_string());
    let mut ver = None;
    let mut labels = BTreeMap::new();
    let mut inverted = false;
    for opt in f.get(4).map(|o| o.split(',').map(str::trim).filter(|o| !o.is_empty()).collect()).unwrap_or(vec![]) {
        if let Some(v) = Ver::parse(opt) {
            ver = Some(v);
        } else if opt.eq_ignore_ascii_case("inverted") {
            inverted = true;
        } else if let Some((dp, label)) = opt.split_once('=')
            && !dp.trim().is_empty()
            && dp.trim().bytes().all(|b| b.is_ascii_digit())
            && !label.trim().is_empty()
        {
            labels.insert(dp.trim().to_string(), label.trim().to_string());
        } else {
            bail!(
                "unknown option \"{opt}\" for {id}: use a version (3.3, 3.4, 3.5), `inverted` for a cover that says 100 when it's closed, or names like 1=Fan, 9=Timer"
            );
        }
    }
    Ok(Some(Line { host: host.to_string(), id: id.to_string(), key, name, ver, labels, inverted }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Switch,
    Number,
    Text,
}

impl Kind {
    fn of(v: &Value) -> Kind {
        match v {
            Value::Bool(_) => Kind::Switch,
            Value::Number(_) => Kind::Number,
            _ => Kind::Text,
        }
    }
}

/// What's remembered between runs: the version the device speaks and its DPs, so its
/// entities are there (unavailable) while it's unreachable.
#[derive(Default, Clone, Serialize, Deserialize, PartialEq)]
struct Known {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ver: Option<Ver>,
    #[serde(default)]
    dps: BTreeMap<String, Kind>,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
    Ok(b)
}

fn secs() -> u64 {
    timers::now_ms() / 1000
}

/// The DPs in an answer or a status frame: `{"dps": ...}` (3.3) or `{"data": {"dps": ...}}`.
fn dps_of(v: &Value) -> Option<&serde_json::Map<String, Value>> {
    v.get("dps").or_else(|| v.get("data").and_then(|d| d.get("dps"))).and_then(Value::as_object)
}

enum Fail {
    /// Nothing answered on the port: trying other versions won't help.
    Unreachable(Error),
    /// It answered but not in this version, or not with this key.
    Rejected(String),
}

struct Link {
    conn: TcpConn,
    codec: Codec,
    buf: Vec<u8>,
    /// Status frames that came while waiting for an answer.
    pushes: VecDeque<Vec<u8>>,
}

impl Link {
    fn open(host: &str, key: [u8; 16], ver: Ver) -> std::result::Result<Link, Fail> {
        let conn = TcpConn::connect(host, PORT, CONNECT).map_err(Fail::Unreachable)?;
        let mut link = Link { conn, codec: Codec::new(ver, key), buf: vec![], pushes: VecDeque::new() };
        if ver == Ver::V33 {
            return Ok(link);
        }
        let rejected = |e: String| Fail::Rejected(e);
        let local: [u8; 16] = random().map_err(|e| rejected(e.to_string()))?;
        link.send(SESS_START, &local).map_err(|e| rejected(e.to_string()))?;
        let answer = link.recv(PROBE).map_err(|e| rejected(e.to_string()))?;
        let Some((SESS_RESP, p)) = answer else {
            return Err(rejected(format!("it didn't start a {} session", ver.name())));
        };
        if p.len() < 48 || p[16..48] != hmac(&key, &local) {
            return Err(rejected("its session answer doesn't match the local key".into()));
        }
        let remote: [u8; 16] = p[..16].try_into().unwrap();
        link.send(SESS_FINISH, &hmac(&key, &remote)).map_err(|e| rejected(e.to_string()))?;
        link.codec.key = session_key(ver, &key, &local, &remote);
        Ok(link)
    }

    fn send(&mut self, cmd: u32, payload: &[u8]) -> Result<()> {
        let iv: [u8; 12] = if self.codec.ver == Ver::V35 { random()? } else { [0; 12] };
        let f = self.codec.encode(cmd, payload, iv);
        self.conn.write(&f)
    }

    /// The next frame, waiting up to `wait`. None when none came.
    fn recv(&mut self, wait: Duration) -> Result<Option<(u32, Vec<u8>)>> {
        loop {
            match frame_len(&self.buf) {
                Some(Err(())) => {
                    // Junk: skip to the next thing that looks like a frame.
                    let next = (1..self.buf.len().saturating_sub(3))
                        .find(|&i| frame_len(&self.buf[i..]).is_none_or(|r| r.is_ok()))
                        .unwrap_or(self.buf.len().saturating_sub(3).max(1));
                    self.buf.drain(..next.min(self.buf.len()));
                    continue;
                }
                Some(Ok(n)) if self.buf.len() >= n => {
                    let f: Vec<u8> = self.buf.drain(..n).collect();
                    return self.codec.decode(&f).map(Some).map_err(Error::msg);
                }
                _ => {}
            }
            let chunk = self.conn.read(4096, wait)?;
            if chunk.is_empty() {
                return Ok(None);
            }
            self.buf.extend_from_slice(&chunk);
        }
    }

    /// Send and wait for a frame with one of the `want` commands; status frames on the way
    /// are kept.
    fn call(&mut self, cmd: u32, payload: &Value, want: &[u32], wait: Duration) -> Result<Vec<u8>> {
        self.send(cmd, payload.to_string().as_bytes())?;
        loop {
            let Some((c, p)) = self.recv(wait)? else { bail!("no answer") };
            if want.contains(&c) {
                return Ok(p);
            }
            if c == STATUS {
                self.pushes.push_back(p);
            }
        }
    }

    fn query(&mut self, id: &str, wait: Duration) -> Result<serde_json::Map<String, Value>> {
        let (cmd, body) = match self.codec.ver {
            Ver::V33 => (DP_QUERY, json!({ "gwId": id, "devId": id, "uid": id, "t": secs().to_string() })),
            _ => (DP_QUERY_NEW, json!({})),
        };
        let p = self.call(cmd, &body, &[cmd, STATUS], wait)?;
        let v: Value = serde_json::from_slice(&p)
            .map_err(|_| Error::msg(format!("it answered \"{}\"", String::from_utf8_lossy(&p).trim())))?;
        dps_of(&v).cloned().ok_or_else(|| Error::msg(format!("an answer without data points: {v}")))
    }

    fn control(&mut self, id: &str, dps: &Value) -> Result<()> {
        match self.codec.ver {
            Ver::V33 => {
                let body = json!({ "devId": id, "uid": id, "t": secs().to_string(), "dps": dps });
                self.call(CONTROL, &body, &[CONTROL], IO)?;
            }
            _ => {
                let body = json!({ "protocol": 5, "t": secs(), "data": { "dps": dps } });
                self.call(CONTROL_NEW, &body, &[CONTROL_NEW], IO)?;
            }
        }
        Ok(())
    }

    fn heartbeat(&mut self, id: &str) -> Result<()> {
        let body = match self.codec.ver {
            Ver::V33 => json!({ "gwId": id, "devId": id }),
            _ => json!({}),
        };
        self.call(HEART_BEAT, &body, &[HEART_BEAT], IO)?;
        Ok(())
    }
}

/// What the cloud said about a device, kept between runs.
#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq)]
struct CloudDev {
    #[serde(default)]
    key: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    product: String,
    #[serde(default)]
    uid: String,
    #[serde(default)]
    props: BTreeMap<String, Prop>,
}

fn humanize(code: &str) -> String {
    let s = code.replace('_', " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => s,
    }
}

fn scaled(v: f64, scale: u32) -> f64 {
    v / 10f64.powi(scale as i32)
}

/// The entity domain for a DP: from its thing model, or from its value without one. None
/// for DPs not worth showing (binary blobs).
fn domain(prop: Option<&Prop>, kind: Kind) -> Option<&'static str> {
    Some(match prop.map(|p| (&p.spec, p.writable)) {
        Some((Spec::Bool, true)) => "switch",
        Some((Spec::Bool, false)) => "binary_sensor",
        Some((Spec::Value { .. }, true)) => "number",
        Some((Spec::Enum { .. }, true)) => "select",
        Some((Spec::Raw, _)) => return None,
        Some(_) => "sensor",
        None if kind == Kind::Switch => "switch",
        None => "sensor",
    })
}

fn unit_of(u: &str) -> &str {
    match u {
        "℃" => "°C",
        "℉" => "°F",
        "kW·h" => "kWh",
        u => u,
    }
}

fn class_of(unit: &str, code: &str) -> Option<&'static str> {
    match unit_of(unit) {
        "°C" | "°F" => Some("temperature"),
        "W" | "kW" => Some("power"),
        "V" => Some("voltage"),
        "A" | "mA" => Some("current"),
        "kWh" => Some("energy"),
        "%" if code.contains("humidity") => Some("humidity"),
        "%" if code.contains("battery") => Some("battery"),
        _ => None,
    }
}

struct Dev {
    line: Line,
    name: String,
    key: Option<[u8; 16]>,
    product: String,
    category: String,
    props: BTreeMap<String, Prop>,
    /// Data points that are one entity together.
    groups: Vec<Group>,
    /// The version it speaks, from the settings or learned.
    ver: Option<Ver>,
    link: Option<Link>,
    dps: BTreeMap<String, Value>,
    entities: BTreeMap<String, Entity>,
    retry_at: u64,
    beat_at: u64,
    poll_at: u64,
    /// Said that it can't be reached, until it can again.
    trouble: bool,
    /// When the cloud may next be asked for a new key, after this one was refused.
    rekeyed_at: u64,
}

impl Dev {
    fn new(line: Line, known: &Known) -> Dev {
        Dev {
            name: line.name.clone().unwrap_or_else(|| line.id.clone()),
            key: line.key,
            product: String::new(),
            category: String::new(),
            props: BTreeMap::new(),
            groups: vec![],
            ver: line.ver.or(known.ver),
            line,
            link: None,
            dps: BTreeMap::new(),
            entities: BTreeMap::new(),
            retry_at: 0,
            beat_at: 0,
            poll_at: 0,
            trouble: false,
            rekeyed_at: 0,
        }
    }

    /// Take in what the cloud knows. True when the data points' meanings changed.
    fn learn(&mut self, c: &CloudDev) -> bool {
        if self.line.key.is_none()
            && let Ok(k) = <[u8; 16]>::try_from(c.key.as_bytes())
        {
            self.key = Some(k);
        }
        if self.line.name.is_none() && !c.name.trim().is_empty() {
            self.name = c.name.trim().to_string();
        }
        self.product = c.product.clone();
        let changed = self.props != c.props || self.category != c.category;
        self.props = c.props.clone();
        self.category = c.category.clone();
        self.groups = group::find(&self.category, &self.props, self.line.inverted);
        changed
    }

    fn device(&self) -> DeviceInfo {
        let d = DeviceInfo::new(format!("tuya:{}", self.line.id), &self.name).manufacturer("Tuya");
        if self.product.is_empty() { d } else { d.model(&self.product) }
    }

    fn label(&self, dp: &str, kind: Kind) -> String {
        if let Some(l) = self.line.labels.get(dp) {
            return format!("{} {l}", self.name);
        }
        let prop = self.props.get(dp);
        let switch = prop.map_or(kind == Kind::Switch, |p| p.spec == Spec::Bool && p.writable);
        match prop {
            _ if dp == "1" && switch => self.name.clone(),
            Some(p) => format!("{} {}", self.name, humanize(&p.code)),
            None => format!("{} {dp}", self.name),
        }
    }

    /// The group a DP is part of.
    fn grouped(&self, dp: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.holds(dp))
    }

    fn view(&self, g: usize) -> View<'_> {
        View { g: &self.groups[g], props: &self.props, dps: &self.dps }
    }

    /// The entity for group `g`, made the first time it's needed.
    fn group_entity(&mut self, g: usize) -> Result<&mut Entity> {
        let key = self.groups[g].key.clone();
        if !self.entities.contains_key(&key) {
            let grp = &self.groups[g];
            let name = match grp.channel() {
                Some(n) => format!("{} {n}", self.name),
                None => self.name.clone(),
            };
            let d = EntityDescription::new(grp.domain(), format!("tuya-{}-{key}", self.line.id))
                .name(name)
                .device(&self.device())
                .features(grp.features(&self.props));
            let (_, attrs) = self.view(g).state();
            let e = Entity::register(d, "unknown", attrs)?;
            self.entities.insert(key.clone(), e);
        }
        Ok(self.entities.get_mut(&key).expect("just made"))
    }

    fn show_group(&mut self, g: usize) -> Result<()> {
        let (state, attrs) = self.view(g).state();
        self.group_entity(g)?.set(&state, attrs)?;
        Ok(())
    }

    /// Entities for what's known from before, unavailable until the device answers.
    fn placeholders(&mut self, known: &Known) -> Result<()> {
        for (dp, kind) in &known.dps {
            if !self.dps.contains_key(dp)
                && let Some(e) = self.entity(dp, *kind)?
            {
                e.unavailable()?;
            }
        }
        for g in 0..self.groups.len() {
            if !self.entities.contains_key(&self.groups[g].key) {
                self.group_entity(g)?.unavailable()?;
            }
        }
        Ok(())
    }

    /// The entity for a DP, made the first time it's seen. None for a DP that's part of a
    /// group, or not worth showing.
    fn entity(&mut self, dp: &str, kind: Kind) -> Result<Option<&mut Entity>> {
        if self.grouped(dp).is_some() {
            return Ok(None);
        }
        if !self.entities.contains_key(dp) {
            let prop = self.props.get(dp).cloned();
            let Some(domain) = domain(prop.as_ref(), kind) else { return Ok(None) };
            let mut d = EntityDescription::new(domain, format!("tuya-{}-{dp}", self.line.id))
                .name(self.label(dp, kind))
                .device(&self.device());
            if let Some(Prop { spec: Spec::Value { unit, .. }, code, .. }) = &prop
                && !unit.is_empty()
            {
                d = d.unit(unit_of(unit));
                if let Some(c) = class_of(unit, code) {
                    d = d.device_class(c);
                }
                if domain == "sensor" {
                    d = d.state_class("measurement");
                }
            }
            let e = Entity::register(d, "unknown", self.attrs(dp))?;
            self.entities.insert(dp.to_string(), e);
        }
        Ok(self.entities.get_mut(dp))
    }

    fn attrs(&self, dp: &str) -> Value {
        let mut a = json!({ "dp": dp });
        if let Some(p) = self.props.get(dp) {
            a["code"] = json!(p.code);
            if let Spec::Value { unit, .. } = &p.spec
                && !unit.is_empty()
            {
                a["unit_of_measurement"] = json!(unit_of(unit));
                if let Some(c) = class_of(unit, &p.code) {
                    a["device_class"] = json!(c);
                }
                if !p.writable {
                    a["state_class"] = json!("measurement");
                }
            }
            match &p.spec {
                Spec::Value { min, max, step, scale, .. } if p.writable => {
                    a["min"] = json!(scaled(*min, *scale));
                    a["max"] = json!(scaled(*max, *scale));
                    a["step"] = json!(scaled(*step, *scale));
                    a["mode"] = json!("auto");
                }
                Spec::Enum { options } if p.writable => a["options"] = json!(options),
                _ => {}
            }
        }
        a
    }

    fn state_of(&self, dp: &str, v: &Value) -> String {
        match (self.props.get(dp).map(|p| &p.spec), v) {
            (_, Value::Bool(b)) => (if *b { "on" } else { "off" }).to_string(),
            (Some(Spec::Value { scale, .. }), Value::Number(n)) => {
                format!("{}", scaled(n.as_f64().unwrap_or(0.0), *scale))
            }
            (_, Value::String(s)) => s.chars().take(255).collect(),
            (_, Value::Null) => "unknown".to_string(),
            (_, v) => v.to_string(),
        }
    }

    fn show(&mut self, dp: &str, v: &Value) -> Result<()> {
        if let Some(g) = self.grouped(dp) {
            return self.show_group(g);
        }
        let (state, attrs) = (self.state_of(dp, v), self.attrs(dp));
        if let Some(e) = self.entity(dp, Kind::of(v))? {
            e.set(&state, attrs)?;
        }
        Ok(())
    }

    /// Take in DPs from an answer or a status frame.
    fn apply(&mut self, dps: &serde_json::Map<String, Value>) -> Result<()> {
        for (dp, v) in dps {
            self.dps.insert(dp.clone(), v.clone());
            self.show(dp, v)?;
        }
        Ok(())
    }

    /// Make the entities again after the data points' meanings changed.
    fn rebuild(&mut self, known: &Known) -> Result<()> {
        for e in std::mem::take(&mut self.entities).into_values() {
            runewatt_plugin_sdk::entity::remove(&e.id)?;
        }
        self.placeholders(known)?;
        for (dp, v) in self.dps.clone() {
            self.show(&dp, &v)?;
        }
        if self.link.is_none() {
            for e in self.entities.values_mut() {
                e.unavailable()?;
            }
        }
        Ok(())
    }

    fn lost(&mut self, why: &str) {
        if self.link.take().is_some() {
            warn!("lost the connection to {}: {why}", self.name);
        }
        for e in self.entities.values_mut() {
            let _ = e.unavailable();
        }
        self.retry_at = timers::now_ms() + RETRY_MS;
    }

    /// Connect, working out the version when it isn't known, and read every DP.
    fn connect(&mut self) -> Result<()> {
        let Some(key) = self.key else {
            bail!(
                "there's no local key for it: add it to the device's settings, or set up a Tuya cloud project to fetch it"
            );
        };
        let tries: Vec<Ver> = self.ver.map(|v| vec![v]).unwrap_or(VERSIONS.to_vec());
        let mut last = String::new();
        for v in &tries {
            let wait = if tries.len() > 1 { PROBE } else { IO };
            let mut link = match Link::open(&self.line.host, key, *v) {
                Ok(l) => l,
                Err(Fail::Unreachable(e)) => return Err(e),
                Err(Fail::Rejected(e)) => {
                    last = e;
                    continue;
                }
            };
            match link.query(&self.line.id, wait) {
                Ok(dps) => {
                    self.ver = Some(*v);
                    self.link = Some(link);
                    self.apply(&dps)?;
                    self.beat_at = timers::now_ms() + HEARTBEAT_MS;
                    return Ok(());
                }
                Err(e) => last = e.to_string(),
            }
        }
        // A learned version may be out of date after a firmware update: work it out again.
        if self.line.ver.is_none() {
            self.ver = None;
        }
        if tries.len() > 1 {
            bail!(
                "it didn't answer in 3.3, 3.4 or 3.5 ({last}): check its local key, which changes when the device is paired in the app again"
            );
        }
        bail!("{last}: check its local key, which changes when the device is paired in the app again");
    }

    /// Status frames waiting, read already or still on the connection.
    fn drain(&mut self) -> Result<()> {
        loop {
            let Some(link) = self.link.as_mut() else { return Ok(()) };
            let p = match link.pushes.pop_front() {
                Some(p) => p,
                None => match link.recv(Duration::ZERO) {
                    Ok(Some((STATUS, p))) => p,
                    Ok(Some(_)) => continue,
                    Ok(None) => return Ok(()),
                    Err(e) => {
                        self.lost(&e.to_string());
                        return Ok(());
                    }
                },
            };
            match serde_json::from_slice::<Value>(&p) {
                Ok(v) => match dps_of(&v) {
                    Some(dps) => self.apply(&dps.clone())?,
                    None => debug!("{}: status without data points: {v}", self.name),
                },
                Err(_) => debug!("{}: unreadable status", self.name),
            }
        }
    }

    fn set(&mut self, dps: &Value) -> Result<()> {
        let id = self.line.id.clone();
        let Some(link) = self.link.as_mut() else {
            bail!("{} isn't connected", self.name);
        };
        if let Err(e) = link.control(&id, dps) {
            self.lost(&e.to_string());
            return Err(e);
        }
        self.drain()
    }

    /// The value to send for a DP from the number a service call gave.
    fn number(&self, dp: &str, x: f64) -> Value {
        match self.props.get(dp).map(|p| &p.spec) {
            Some(Spec::Value { min, max, scale, .. }) => {
                json!((x * 10f64.powi(*scale as i32)).round().clamp(*min, *max) as i64)
            }
            _ if x.fract() == 0.0 => json!(x as i64),
            _ => json!(x),
        }
    }
}

struct Tuya {
    devs: Vec<Dev>,
    known: BTreeMap<String, Known>,
    poll_ms: u64,
    cloud: Option<Cloud>,
    clouds: BTreeMap<String, CloudDev>,
    /// Listening for announcements, on each of [`discover::PORTS`] that could be opened.
    socks: Vec<(UdpSocket, u16)>,
    scan_at: u64,
    last_scan: u64,
    /// Where each device was last heard, by id.
    found: BTreeMap<String, String>,
    /// Devices heard that can't be added (no key, unknown to the cloud), said once.
    strangers: BTreeSet<String>,
    /// Data point names from the settings, by device id, for devices added when they're heard.
    names: BTreeMap<String, BTreeMap<String, String>>,
}

impl Tuya {
    fn remember(&mut self) {
        let mut known = BTreeMap::new();
        for d in &self.devs {
            let mut k = Known {
                ver: if d.line.ver.is_some() { None } else { d.ver },
                dps: d.dps.iter().map(|(dp, v)| (dp.clone(), Kind::of(v))).collect(),
            };
            // Keep DPs known from before that this run hasn't seen yet.
            for (dp, kind) in self.known.get(&d.line.id).cloned().unwrap_or_default().dps {
                k.dps.entry(dp).or_insert(kind);
            }
            known.insert(d.line.id.clone(), k);
        }
        if known != self.known {
            self.known = known;
            if let Err(e) = storage::set_json("known", &self.known) {
                warn!("couldn't save what was learned about the devices: {e}");
            }
        }
    }

    /// Ask the cloud about device `i`. True when its data points' meanings changed.
    fn fetch(&mut self, i: usize) -> Result<bool> {
        let id = self.devs[i].line.id.clone();
        let Some(cloud) = self.cloud.as_mut() else { bail!("no Tuya cloud project is set up") };
        let d = cloud.device(&id)?;
        let text = |k: &str| d[k].as_str().unwrap_or("").to_string();
        let props = match cloud.model(&id) {
            Ok(p) => p.into_iter().collect(),
            Err(e) => {
                warn!("no thing model for {id} from the Tuya cloud: {e}");
                self.clouds.get(&id).map(|c| c.props.clone()).unwrap_or_default()
            }
        };
        let c = CloudDev {
            key: text("local_key"),
            name: text("name"),
            category: text("category"),
            product: text("product_name"),
            uid: text("uid"),
            props,
        };
        let changed = self.devs[i].learn(&c);
        self.clouds.insert(id, c);
        if let Err(e) = storage::set_json("cloud", &self.clouds) {
            warn!("couldn't save what the Tuya cloud said: {e}");
        }
        Ok(changed)
    }

    /// Paired again in the app: the cloud has the new key. At most every REKEY_MS.
    fn rekey(&mut self, i: usize, now: u64) {
        let d = &mut self.devs[i];
        if self.cloud.is_none() || d.line.key.is_some() || now < d.rekeyed_at {
            return;
        }
        d.rekeyed_at = now + REKEY_MS;
        let old = d.key;
        match self.fetch(i) {
            Ok(_) if self.devs[i].key != old => {
                let d = &mut self.devs[i];
                info!("{} has a new local key from the Tuya cloud", d.name);
                d.retry_at = 0;
                d.trouble = false;
            }
            Ok(_) => {}
            Err(e) => warn!("couldn't ask the Tuya cloud for a new key: {e}"),
        }
    }

    fn scan(&mut self, now: u64) {
        self.scan_at = now + SCAN_MS;
        self.last_scan = now;
        for (sock, port) in &self.socks {
            if let Err(e) = sock.broadcast(*port, b"runewatt") {
                debug!("couldn't broadcast to UDP {port}: {e}");
            }
        }
    }

    /// The announcements waiting.
    fn hear(&mut self) -> Result<()> {
        let mut got = vec![];
        for (sock, _) in &self.socks {
            for _ in 0..64 {
                match sock.receive(2048, Duration::ZERO) {
                    Ok(Some(d)) => got.push(d),
                    _ => break,
                }
            }
        }
        for d in got {
            if let Some(h) = discover::parse(&d.data) {
                self.heard(h, &d.address)?;
            }
        }
        Ok(())
    }

    /// A device announced itself from `addr`: follow it there when it is known, or add it with what
    /// the cloud knows about it.
    fn heard(&mut self, h: discover::Heard, addr: &str) -> Result<()> {
        if let Some(d) = self.devs.iter_mut().find(|d| d.line.id == h.id) {
            if d.line.host != addr {
                if d.line.host.is_empty() {
                    info!("{} is at {addr}", d.name);
                } else {
                    info!("{} moved from {} to {addr}", d.name, d.line.host);
                }
                d.line.host = addr.to_string();
                d.link = None;
                d.retry_at = 0;
                d.trouble = false;
            }
            if d.ver.is_none() {
                d.ver = h.ver;
            }
            self.found_at(&h.id, addr);
            return Ok(());
        }
        if self.strangers.contains(&h.id) {
            return Ok(());
        }
        if self.cloud.is_none() {
            self.strangers.insert(h.id.clone());
            info!(
                "heard a Tuya device, {}, at {addr}: add it to the devices with its local key, or set up a Tuya cloud project to add it by itself",
                h.id
            );
            return Ok(());
        }
        let line = Line {
            host: addr.to_string(),
            id: h.id.clone(),
            key: None,
            name: None,
            ver: None,
            labels: self.names.get(&h.id).cloned().unwrap_or_default(),
            inverted: false,
        };
        let k = self.known.get(&h.id).cloned().unwrap_or_default();
        let mut d = Dev::new(line, &k);
        if d.ver.is_none() {
            d.ver = h.ver;
        }
        self.devs.push(d);
        let i = self.devs.len() - 1;
        let fetched = match self.clouds.get(&h.id).cloned() {
            Some(c) => {
                self.devs[i].learn(&c);
                Ok(())
            }
            None => self.fetch(i).map(|_| ()),
        };
        if let Err(e) = fetched {
            self.devs.pop();
            self.strangers.insert(h.id.clone());
            info!("heard a Tuya device, {}, at {addr}, but the Tuya cloud didn't say what it is: {e}", h.id);
            return Ok(());
        }
        let d = &mut self.devs[i];
        info!("found {} at {addr}", d.name);
        d.placeholders(&k)?;
        self.found_at(&h.id, addr);
        Ok(())
    }

    fn found_at(&mut self, id: &str, addr: &str) {
        if self.found.get(id).map(String::as_str) != Some(addr) {
            self.found.insert(id.to_string(), addr.to_string());
            if let Err(e) = storage::set_json("found", &self.found) {
                warn!("couldn't save where the devices are: {e}");
            }
        }
    }

    fn tick(&mut self) -> Result<()> {
        let now = timers::now_ms();
        if !self.socks.is_empty() {
            if now >= self.scan_at {
                self.scan(now);
            }
            self.hear()?;
        }
        let poll_ms = self.poll_ms;
        let mut lost_one = false;
        for i in 0..self.devs.len() {
            let d = &mut self.devs[i];
            if d.link.is_none() {
                if now < d.retry_at || d.line.host.is_empty() {
                    continue;
                }
                match d.connect() {
                    Ok(()) => {
                        info!("{} connected (Tuya {})", d.name, d.ver.map(Ver::name).unwrap_or("?"));
                        d.trouble = false;
                        d.poll_at = now + poll_ms;
                    }
                    Err(e) => {
                        if !d.trouble {
                            warn!("can't reach {} at {}: {e}", d.name, d.line.host);
                            d.trouble = true;
                            lost_one = true;
                        }
                        d.lost(&e.to_string());
                        if e.to_string().contains("local key") {
                            self.rekey(i, now);
                        }
                    }
                }
                continue;
            }
            d.drain()?;
            let id = d.line.id.clone();
            if d.link.is_some() && now >= d.poll_at {
                d.poll_at = now + poll_ms;
                d.beat_at = now + HEARTBEAT_MS;
                match d.link.as_mut().map(|l| l.query(&id, IO)) {
                    Some(Ok(dps)) => d.apply(&dps)?,
                    Some(Err(e)) => d.lost(&e.to_string()),
                    None => {}
                }
            } else if d.link.is_some() && now >= d.beat_at {
                d.beat_at = now + HEARTBEAT_MS;
                if let Some(Err(e)) = d.link.as_mut().map(|l| l.heartbeat(&id)) {
                    d.lost(&e.to_string());
                }
            }
            d.drain()?;
        }
        // It may have moved: listen again soon.
        if lost_one && !self.socks.is_empty() && now >= self.last_scan + RESCAN_MS {
            self.scan_at = now;
        }
        self.remember();
        Ok(())
    }

    /// The device and DP behind an entity.
    fn find(&self, eid: &str) -> Option<(usize, String)> {
        self.devs
            .iter()
            .enumerate()
            .find_map(|(i, d)| d.entities.iter().find(|(_, e)| e.id == eid).map(|(dp, _)| (i, dp.clone())))
    }

    fn uid_of(&mut self, id: &str) -> Result<String> {
        let Some(cloud) = self.cloud.as_mut() else { bail!("no Tuya cloud project is set up") };
        let d = cloud.device(id)?;
        d["uid"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| Error::msg(format!("the Tuya cloud didn't say whose {id} is")))
    }

    /// The devices of the app account, from the cloud, for filling in the device list.
    fn cloud_devices(&mut self, call: &ServiceCall) -> Result<Value> {
        let uid = match call.str("device_id").map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => self.uid_of(id)?,
            None => match self.clouds.values().map(|c| c.uid.clone()).find(|u| !u.is_empty()) {
                Some(u) => u,
                None => {
                    let Some(id) = self.devs.first().map(|d| d.line.id.clone()) else {
                        bail!(
                            "give `device_id`: any one device's id, from the app's device information (its virtual ID)"
                        );
                    };
                    self.uid_of(&id)?
                }
            },
        };
        let Some(cloud) = self.cloud.as_mut() else { bail!("no Tuya cloud project is set up") };
        let mut list: Vec<Value> = cloud
            .user_devices(&uid)?
            .iter()
            .map(|d| {
                json!({
                    "id": d["id"], "name": d["name"], "category": d["category"],
                    "product": d["product_name"], "online": d["online"],
                    "address": d["id"].as_str().and_then(|id| self.found.get(id)),
                })
            })
            .collect();
        list.sort_by_key(|d| d["name"].as_str().unwrap_or("").to_lowercase());
        Ok(json!({ "devices": list }))
    }
}

impl Plugin for Tuya {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let cloud = match (cfg.access_id.trim(), cfg.access_secret.trim()) {
            ("", "") => None,
            ("", _) | (_, "") => bail!("the Tuya cloud needs both the access id and the access secret"),
            (id, secret) => Some(Cloud::new(&cfg.region, id, secret)?),
        };
        let found: BTreeMap<String, String> = storage::get_json("found").ok().flatten().unwrap_or_default();
        let mut lines = configured(&cfg, cloud.is_some())?;
        for l in &mut lines {
            if l.host.is_empty() {
                l.host = found.get(&l.id).cloned().unwrap_or_default();
            }
        }
        if lines.is_empty() && cloud.is_none() && !cfg.discover {
            bail!("no devices: add each one with its address, device id and local key");
        }
        let names = dp_names(&cfg.dp_names);
        ServiceDef::new("tuya_local", "set_dp")
            .description("Set a data point on the device behind the entity: `dp` (its number) and `value` (true/false, a number or text).")
            .register()?;
        if cloud.is_some() {
            ServiceDef::new("tuya_local", "refresh_cloud")
                .description("Ask the Tuya cloud again for the devices' local keys and what their data points are.")
                .register()?;
            ServiceDef::new("tuya_local", "cloud_devices")
                .description("List the devices on the Tuya account with their ids, for the device list. Takes `device_id`, any one device's id, until a device is set up.")
                .response(ResponseSupport::Optional)
                .register()?;
        }
        let known: BTreeMap<String, Known> = storage::get_json("known").ok().flatten().unwrap_or_default();
        let clouds: BTreeMap<String, CloudDev> = storage::get_json("cloud").ok().flatten().unwrap_or_default();
        // Devices added by themselves before, from where they were last heard.
        if cfg.discover && cloud.is_some() {
            for (id, host) in &found {
                if clouds.contains_key(id) && !lines.iter().any(|l| l.id == *id) {
                    lines.push(Line {
                        host: host.clone(),
                        id: id.clone(),
                        key: None,
                        name: None,
                        ver: None,
                        labels: names.get(id).cloned().unwrap_or_default(),
                        inverted: false,
                    });
                }
            }
        }
        let mut socks = vec![];
        if cfg.discover {
            for port in discover::PORTS {
                match UdpSocket::open_on(port) {
                    Ok(s) => socks.push((s, port)),
                    Err(e) => warn!("can't listen for Tuya devices on UDP {port}: {e}"),
                }
            }
        }
        let devs = lines
            .into_iter()
            .map(|line| {
                let k = known.get(&line.id).cloned().unwrap_or_default();
                let mut d = Dev::new(line, &k);
                if let Some(c) = clouds.get(&d.line.id) {
                    d.learn(c);
                }
                d
            })
            .collect();
        let mut me = Tuya {
            devs,
            known,
            poll_ms: cfg.poll_seconds.max(5) * 1000,
            cloud,
            clouds,
            socks,
            scan_at: 0,
            last_scan: 0,
            found,
            strangers: BTreeSet::new(),
            names,
        };
        if me.cloud.is_some() {
            if me.devs.is_empty() {
                info!("no devices yet: tuya_local.cloud_devices lists the ones on the Tuya account");
            }
            for i in 0..me.devs.len() {
                if !me.clouds.contains_key(&me.devs[i].line.id)
                    && let Err(e) = me.fetch(i)
                {
                    warn!("couldn't ask the Tuya cloud about {}: {e}", me.devs[i].line.id);
                }
            }
        }
        for d in me.devs.iter_mut() {
            let k = me.known.get(&d.line.id).cloned().unwrap_or_default();
            d.placeholders(&k)?;
        }
        me.tick()?;
        timers::every("tick", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "tick" => self.tick(),
            _ => Ok(()),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("tuya_local", "cloud_devices") {
            return self.cloud_devices(&call).map(Some);
        }
        if call.is("tuya_local", "refresh_cloud") {
            for i in 0..self.devs.len() {
                if self.fetch(i)? {
                    let k = self.known.get(&self.devs[i].line.id).cloned().unwrap_or_default();
                    self.devs[i].rebuild(&k)?;
                }
                if self.devs[i].link.is_none() {
                    self.devs[i].retry_at = 0;
                }
            }
            return Ok(None);
        }
        let mut changes: BTreeMap<usize, serde_json::Map<String, Value>> = BTreeMap::new();
        for eid in &call.entity_ids {
            let Some((i, dp)) = self.find(eid) else { continue };
            let d = &self.devs[i];
            if let Some(g) = d.groups.iter().position(|g| g.key == dp) {
                if call.domain != d.groups[g].domain() && call.domain != "homeassistant" {
                    return Err(call.unsupported());
                }
                let dps = d.view(g).command(&call.service, &call.data)?;
                changes.entry(i).or_default().extend(dps);
                continue;
            }
            let (key, value) = match (call.domain.as_str(), call.service.as_str()) {
                ("switch" | "homeassistant", "turn_on") => (dp, json!(true)),
                ("switch" | "homeassistant", "turn_off") => (dp, json!(false)),
                ("switch" | "homeassistant", "toggle") => {
                    let on = d.dps.get(&dp).and_then(Value::as_bool).unwrap_or(false);
                    (dp, json!(!on))
                }
                ("number", "set_value") => {
                    let x = call.f64("value").ok_or_else(|| Error::invalid("set_value needs `value`"))?;
                    let v = d.number(&dp, x);
                    (dp, v)
                }
                ("select", "select_option") => {
                    let want = call.str("option").ok_or_else(|| Error::invalid("select_option needs `option`"))?;
                    let options = match d.props.get(&dp).map(|p| &p.spec) {
                        Some(Spec::Enum { options }) => options.clone(),
                        _ => vec![],
                    };
                    let Some(o) = options.iter().find(|o| o.eq_ignore_ascii_case(want)) else {
                        bail!("\"{want}\" isn't one of {}", options.join(", "));
                    };
                    (dp, json!(o))
                }
                ("tuya_local", "set_dp") => {
                    let want = match call.data.get("dp") {
                        Some(Value::Number(n)) => n.to_string(),
                        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
                        _ => bail!("set_dp needs `dp`, the data point's number"),
                    };
                    let value =
                        call.data.get("value").cloned().ok_or_else(|| Error::invalid("set_dp needs `value`"))?;
                    (want, value)
                }
                _ => return Err(call.unsupported()),
            };
            changes.entry(i).or_default().insert(key, value);
        }
        for (i, dps) in changes {
            self.devs[i].set(&Value::Object(dps))?;
        }
        self.remember();
        Ok(None)
    }
}

export_plugin!(Tuya);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_device_lines() {
        let hosts = vec!["192.168.1.40".to_string()];
        let l = parse_line(
            "192.168.1.40 | bf1234567890abcdef | 0123456789abcdef | Desk lamp | 3.4, 1=Power, 22=Brightness",
            &hosts,
            false,
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(l.id, "bf1234567890abcdef");
        assert_eq!(l.key, Some(*b"0123456789abcdef"));
        assert_eq!(l.name.as_deref(), Some("Desk lamp"));
        assert_eq!(l.ver, Some(Ver::V34));
        assert_eq!(l.labels["22"], "Brightness");
        let l = parse_line("192.168.1.40|abc|0123456789abcdef", &hosts, false, false).unwrap().unwrap();
        assert_eq!((l.name, l.ver), (None, None));
        assert!(parse_line("  ", &hosts, false, false).unwrap().is_none());
        // The cloud has the key.
        let l = parse_line("192.168.1.40 | abc", &hosts, true, false).unwrap().unwrap();
        assert_eq!(l.key, None);
        let l = parse_line("192.168.1.40 | abc | | Lamp", &hosts, true, false).unwrap().unwrap();
        assert_eq!((l.key, l.name.as_deref()), (None, Some("Lamp")));
        let err = |s| parse_line(s, &hosts, false, false).unwrap_err().to_string();
        assert!(err("192.168.1.40 | abc | short").contains("16 characters"));
        assert!(err("192.168.1.41 | abc | 0123456789abcdef").contains("isn't in the device addresses"));
        assert!(err("192.168.1.40 | abc | 0123456789abcdef | x | 3.9").contains("unknown option"));
        let l = parse_line("192.168.1.40 | abc | 0123456789abcdef | Blind | Inverted", &hosts, false, false)
            .unwrap()
            .unwrap();
        assert!(l.inverted);
        assert!(err("192.168.1.40 | abc").contains("address | device id"));
        // While finding devices, the address can wait for the device to say it.
        assert!(err(" | abc | 0123456789abcdef").contains("address | device id"));
        let l = parse_line(" | abc | 0123456789abcdef", &hosts, false, true).unwrap().unwrap();
        assert_eq!(l.host, "");
    }

    fn cfg(v: Value) -> Cfg {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn reads_the_device_list_and_older_lines_together() {
        let c = cfg(json!({
            "local_devices": [
                { "device_id": "abc", "address": "192.168.1.41", "local_key": "fedcba9876543210", "name": "Lamp", "version": "3.5" },
                { "device_id": "blind", "local_key": "0123456789abcdef", "version": "auto", "inverted": true }
            ],
            "dp_names": [{ "device_id": "abc", "dp": 9, "name": "Timer" }, { "device_id": "old", "dp": 1, "name": "Fan" }],
            "hosts": ["192.168.1.40"],
            "devices": [
                "192.168.1.40 | old | 0123456789abcdef | Old | 3.3, 1=Power, 2=Speed",
                // The list has this one; the line isn't read, mistakes and all.
                "192.168.1.99 | abc | short"
            ]
        }));
        let lines = configured(&c, false).unwrap();
        assert_eq!(lines.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["old", "abc", "blind"]);
        let (old, abc, blind) = (&lines[0], &lines[1], &lines[2]);
        assert_eq!((old.ver, old.labels["1"].as_str(), old.labels["2"].as_str()), (Some(Ver::V33), "Fan", "Speed"));
        assert_eq!(
            (abc.host.as_str(), abc.key, abc.name.as_deref(), abc.ver),
            ("192.168.1.41", Some(*b"fedcba9876543210"), Some("Lamp"), Some(Ver::V35))
        );
        assert_eq!(abc.labels["9"], "Timer");
        assert_eq!((blind.host.as_str(), blind.name.as_deref(), blind.ver, blind.inverted), ("", None, None, true));

        let err = |v: Value, cloud| configured(&cfg(v), cloud).unwrap_err().to_string();
        let one = |e: Value| json!({ "discover": false, "local_devices": [e] });
        assert!(
            err(one(json!({ "device_id": "abc", "local_key": "0123456789abcdef" })), false)
                .contains("needs its address")
        );
        assert!(err(one(json!({ "device_id": "abc", "address": "h" })), false).contains("needs its local key"));
        assert!(configured(&cfg(one(json!({ "device_id": "abc", "address": "h" }))), true).is_ok());
        assert!(
            err(one(json!({ "device_id": "abc", "address": "h", "local_key": "short" })), true)
                .contains("16 characters")
        );
        assert!(err(one(json!({ "device_id": "abc", "address": "h", "version": "3.1" })), true).contains("isn't 3.3"));
        let twice = json!({ "local_devices": [{ "device_id": "abc" }, { "device_id": "abc" }] });
        assert!(err(twice, true).contains("listed twice"));
    }

    #[test]
    fn data_points_from_either_shape() {
        let a = json!({ "devId": "x", "dps": { "1": true } });
        let b = json!({ "protocol": 4, "t": 1, "data": { "dps": { "1": false, "20": 300 } } });
        assert_eq!(dps_of(&a).unwrap()["1"], json!(true));
        assert_eq!(dps_of(&b).unwrap()["20"], json!(300));
        assert!(dps_of(&json!({})).is_none());
    }

    #[test]
    fn domains_names_and_values() {
        let v = |unit: &str, w| Prop {
            code: "cur_voltage".into(),
            writable: w,
            spec: Spec::Value { min: 0.0, max: 5000.0, step: 1.0, scale: 1, unit: unit.into() },
        };
        assert_eq!(domain(Some(&v("V", false)), Kind::Number), Some("sensor"));
        assert_eq!(domain(Some(&v("", true)), Kind::Number), Some("number"));
        let raw = Prop { code: "x".into(), writable: true, spec: Spec::Raw };
        assert_eq!(domain(Some(&raw), Kind::Text), None);
        assert_eq!(domain(None, Kind::Switch), Some("switch"));
        assert_eq!(class_of("℃", "temp_current"), Some("temperature"));
        assert_eq!(humanize("bright_value"), "Bright value");
        let line = Line {
            host: "h".into(),
            id: "x".into(),
            key: None,
            name: None,
            ver: None,
            labels: BTreeMap::new(),
            inverted: false,
        };
        let mut d = Dev::new(line, &Known::default());
        d.props.insert("6".into(), v("V", false));
        d.props.insert("3".into(), v("", true));
        assert_eq!(d.state_of("6", &json!(2301)), "230.1");
        assert_eq!(d.number("3", 23.44), json!(234));
        assert_eq!(d.number("3", 9999.0), json!(5000));
        assert_eq!(d.number("9", 5.0), json!(5));
        assert_eq!(d.label("6", Kind::Number), "x Cur voltage");
    }
}
