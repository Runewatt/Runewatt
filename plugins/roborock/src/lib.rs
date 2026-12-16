//! Roborock robot vacuums, controlled on the local network.
//!
//! Each robot is reached on TCP 58867 with its local key (see `proto`). The local keys come
//! from the Roborock account (see `cloud`), signed in with a code Roborock emails, or are
//! entered by hand. Robots announce themselves on UDP 58866, which is how their addresses are
//! found. After setup, everything is local: the cloud is asked again only to refresh the
//! device list, or when a robot stops accepting its key.

mod cloud;
mod codes;
mod proto;

use proto::{Codec, Msg, Ver};
use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::setup::Prompt;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};

const CONNECT: Duration = Duration::from_secs(5);
const IO_MS: u64 = 5_000;
/// A ping when the connection has been quiet this long.
const PING_MS: u64 = 10_000;
/// Consumables and the room list are read this often.
const SLOW_MS: u64 = 600_000;
const RETRY_MIN_MS: u64 = 5_000;
const RETRY_MAX_MS: u64 = 300_000;
/// How long datagrams are heard after a discovery broadcast (the host's window).
const LISTEN_MS: u64 = 10_000;
/// Broadcasts while a robot's address is wanted, and otherwise.
const SCAN_WANTED_MS: u64 = 120_000;
const SCAN_IDLE_MS: u64 = 1_800_000;
/// How long an emailed code is waited for.
const CODE_MS: u64 = 600_000;
/// The least time between device-list refreshes caused by a robot refusing its key.
const REKEY_MS: u64 = 1_800_000;
const MAX_ROBOTS: usize = 16;

/// Vacuum features: pause, stop, return home, fan speed, battery, status, locate,
/// clean spot, state and start.
const FEATURES: u32 = 4 | 8 | 16 | 32 | 64 | 128 | 512 | 1024 | 4096 | 8192;
/// Room cleaning, offered once the robot has a room list.
const CLEAN_AREA: u32 = 16384;

fn now() -> u64 {
    timers::now_ms()
}

fn secs() -> u32 {
    (now() / 1000) as u32
}

fn rand_in(lo: u32, hi: u32) -> u32 {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    lo + u32::from_le_bytes(b) % (hi - lo)
}

fn hash(parts: &[&str]) -> String {
    runewatt_plugin_sdk::util::hex(&Sha256::digest(parts.join("\n").as_bytes()))
}

fn nonempty(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Line {
    name: String,
    device_id: String,
    address: String,
    local_key: String,
}

#[derive(Deserialize)]
#[serde(default)]
struct Cfg {
    email: String,
    code: String,
    devices: Vec<Line>,
    discover: bool,
    poll_seconds: u64,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg { email: String::new(), code: String::new(), devices: vec![], discover: true, poll_seconds: 15 }
    }
}

impl Cfg {
    fn email(&self) -> String {
        self.email.trim().to_string()
    }
    fn binding(&self) -> String {
        hash(&["roborock", &self.email().to_ascii_lowercase()])
    }
}

/// A code was sent and is awaited.
#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    binding: String,
    region: cloud::Region,
    until: u64,
}

/// Why a robot call didn't work.
enum Rpc {
    /// The connection failed.
    Lost(String),
    /// Nothing came back in time.
    NoAnswer,
    /// The robot answered with an error.
    Refused(String),
    /// The robot doesn't know the method.
    Unsupported,
}

impl Rpc {
    fn text(&self) -> String {
        match self {
            Rpc::Lost(e) => e.clone(),
            Rpc::NoAnswer => "it didn't answer".into(),
            Rpc::Refused(e) => e.clone(),
            Rpc::Unsupported => "it doesn't support that".into(),
        }
    }
}

/// One local connection to a robot.
struct Link {
    host: String,
    conn: TcpConn,
    codec: Codec,
    ver: Ver,
    buf: Vec<u8>,
    /// Data points the robot pushed while an answer was awaited.
    pushes: VecDeque<Value>,
    next_id: u32,
    last_io: u64,
}

enum Fail {
    /// Nothing listens at the address: other versions won't help.
    Unreachable(String),
    /// It answered, but not to a hello in this version.
    Rejected(String),
}

impl Link {
    fn open(host: &str, key: &str, ver: Ver) -> std::result::Result<Link, Fail> {
        let conn = TcpConn::connect(host, proto::PORT, CONNECT).map_err(|e| Fail::Unreachable(e.to_string()))?;
        let nonce = rand_in(10_000, 32_767);
        let mut link = Link {
            host: host.to_string(),
            conn,
            codec: Codec::new(key, nonce),
            ver,
            buf: vec![],
            pushes: VecDeque::new(),
            next_id: rand_in(10_000, 30_000),
            last_io: now(),
        };
        let hello = Msg { ver, seq: 1, random: nonce, ts: secs(), protocol: proto::HELLO_REQUEST, payload: None };
        link.send(&hello).map_err(|e| Fail::Rejected(e.to_string()))?;
        loop {
            match link.recv(Duration::from_millis(IO_MS)) {
                Ok(Some(m)) if m.protocol == proto::HELLO_RESPONSE => {
                    link.codec.ack_nonce = Some(m.random);
                    link.ver = m.ver;
                    return Ok(link);
                }
                Ok(Some(_)) => continue,
                Ok(None) => return Err(Fail::Rejected(format!("it didn't answer a {} hello", ver.name()))),
                Err(e) => return Err(Fail::Rejected(e.to_string())),
            }
        }
    }

    fn send(&mut self, m: &Msg) -> Result<()> {
        self.conn.write(&self.codec.encode(m))?;
        self.last_io = now();
        Ok(())
    }

    /// The next message, waiting up to `wait`. None when none came.
    fn recv(&mut self, wait: Duration) -> Result<Option<Msg>> {
        loop {
            if let Some(body) = proto::take(&mut self.buf) {
                return self.codec.decode(&body).map(Some).map_err(Error::msg);
            }
            let chunk = self.conn.read(65_536, wait)?;
            if chunk.is_empty() {
                return Ok(None);
            }
            self.last_io = now();
            self.buf.extend_from_slice(&chunk);
        }
    }

    fn message(&self, protocol: u16, payload: Option<Vec<u8>>, ts: u32) -> Msg {
        Msg { ver: self.ver, seq: rand_in(100_000, 999_999), random: rand_in(10_000, 99_999), ts, protocol, payload }
    }

    /// Keep data points pushed in a message that isn't the awaited answer.
    fn keep(&mut self, payload: &[u8]) {
        if let Ok(v) = serde_json::from_slice::<Value>(payload)
            && let Some(dps) = v.get("dps").filter(|d| d.is_object())
            && self.pushes.len() < 64
        {
            self.pushes.push_back(dps.clone());
        }
    }

    fn call(&mut self, method: &str, params: Value) -> std::result::Result<Value, Rpc> {
        self.next_id = if self.next_id >= 32_766 { 10_000 } else { self.next_id + 1 };
        let id = self.next_id;
        let ts = secs();
        let m = self.message(proto::GENERAL_REQUEST, Some(proto::request(id, method, &params, ts)), ts);
        self.send(&m).map_err(|e| Rpc::Lost(e.to_string()))?;
        let deadline = now() + IO_MS;
        loop {
            let left = deadline.saturating_sub(now()).max(1);
            let m = match self.recv(Duration::from_millis(left)) {
                Ok(Some(m)) => m,
                Ok(None) => return Err(Rpc::NoAnswer),
                Err(e) => return Err(Rpc::Lost(e.to_string())),
            };
            let Some(p) = m.payload else { continue };
            let Ok(v) = serde_json::from_slice::<Value>(&p) else { continue };
            let answer = match v["dps"].get("102") {
                Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
                Some(o @ Value::Object(_)) => Some(o.clone()),
                _ => None,
            };
            match answer {
                Some(a) if a["id"].as_u64() == Some(u64::from(id)) => return answer_of(&a),
                Some(_) => {}
                None => self.keep(&p),
            }
            if now() >= deadline {
                return Err(Rpc::NoAnswer);
            }
        }
    }

    fn ping(&mut self) -> std::result::Result<(), Rpc> {
        let m = self.message(proto::PING_REQUEST, None, secs());
        self.send(&m).map_err(|e| Rpc::Lost(e.to_string()))?;
        loop {
            match self.recv(Duration::from_millis(IO_MS)) {
                Ok(Some(m)) if m.protocol == proto::PING_RESPONSE => return Ok(()),
                Ok(Some(m)) => {
                    if let Some(p) = m.payload {
                        self.keep(&p);
                    }
                }
                Ok(None) => return Err(Rpc::NoAnswer),
                Err(e) => return Err(Rpc::Lost(e.to_string())),
            }
        }
    }
}

fn clean_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}

fn answer_of(a: &Value) -> std::result::Result<Value, Rpc> {
    if let Some(e) = a.get("error").filter(|e| !e.is_null()) {
        let code = e["code"].as_i64().unwrap_or(0);
        let text = clean_text(e["message"].as_str().unwrap_or(""));
        return Err(Rpc::Refused(match (code, text.is_empty()) {
            (-10007, _) => "the robot can't do that in its current state".into(),
            (_, true) => format!("error {code}"),
            (_, false) => format!("{text} (error {code})"),
        }));
    }
    match a.get("result") {
        Some(Value::String(s)) if s == "unknown_method" => Err(Rpc::Unsupported),
        Some(Value::String(s)) if s == "ok" => Ok(json!("ok")),
        Some(Value::String(s)) => Err(Rpc::Refused(format!("it answered \"{}\"", clean_text(s)))),
        Some(Value::Array(a)) if a.first().and_then(Value::as_str) == Some("unknown_method") => Err(Rpc::Unsupported),
        Some(v) => Ok(v.clone()),
        None => Err(Rpc::Refused("an answer without a result".into())),
    }
}

/// A robot to drive, from the account or the settings.
struct Spec {
    duid: String,
    name: String,
    model: String,
    firmware: String,
    key: Option<String>,
    manual: Option<String>,
}

struct Ents {
    vacuum: Entity,
    battery: Entity,
    status: Entity,
    error: Entity,
    area: Entity,
    time: Entity,
    consumables: Vec<(&'static str, Entity)>,
}

impl Ents {
    fn all(&mut self) -> impl Iterator<Item = &mut Entity> {
        [&mut self.vacuum, &mut self.battery, &mut self.status, &mut self.error, &mut self.area, &mut self.time]
            .into_iter()
            .chain(self.consumables.iter_mut().map(|(_, e)| e))
    }
}

struct Robot {
    duid: String,
    name: String,
    key: Option<String>,
    manual: Option<String>,
    ver: Option<Ver>,
    link: Option<Link>,
    retry_at: u64,
    fails: u32,
    poll_at: u64,
    slow_at: u64,
    problem: Option<String>,
    status: serde_json::Map<String, Value>,
    consumables: serde_json::Map<String, Value>,
    /// Segment id to room name.
    segments: BTreeMap<String, String>,
    max_plus: bool,
    ents: Ents,
}

/// Why connecting failed, and whether the local key is the likely cause.
struct Problem {
    text: String,
    key: bool,
}

const KEY_HINT: &str = "check its local key, which changes when the robot is added to the Roborock app again";

impl Robot {
    fn new(s: Spec) -> Result<Robot> {
        let mut info = DeviceInfo::new(format!("roborock:{}", s.duid), &s.name)
            .manufacturer("Roborock")
            .model(if s.model.is_empty() { "Robot vacuum" } else { &s.model });
        if !s.firmware.is_empty() {
            info = info.sw_version(&s.firmware);
        }
        let d = |domain: &str, key: &str| {
            EntityDescription::new(domain, format!("{}:{key}", s.duid)).translation_key(key).device(&info)
        };
        let reg = |desc: EntityDescription| Entity::register(desc, "unavailable", json!({}));
        let mut consumables = vec![];
        for (key, _, _) in codes::CONSUMABLES {
            let icon = match *key {
                "filter" => "mdi:air-filter",
                "sensors" => "mdi:eye-outline",
                _ => "mdi:brush",
            };
            consumables.push((*key, reg(d("sensor", key).unit("%").state_class("measurement").icon(icon))?));
        }
        let ents = Ents {
            vacuum: reg(EntityDescription::new("vacuum", s.duid.clone()).features(FEATURES).device(&info))?,
            battery: reg(d("sensor", "battery").device_class("battery").unit("%").state_class("measurement"))?,
            status: reg(d("sensor", "status").device_class("enum"))?,
            error: reg(d("sensor", "error").device_class("enum"))?,
            area: reg(d("sensor", "cleaning_area").unit("m²").state_class("measurement").icon("mdi:texture-box"))?,
            time: reg(d("sensor", "cleaning_time").device_class("duration").unit("min").state_class("measurement"))?,
            consumables,
        };
        Ok(Robot {
            duid: s.duid,
            name: s.name,
            key: s.key,
            manual: s.manual,
            ver: None,
            link: None,
            retry_at: 0,
            fails: 0,
            poll_at: 0,
            slow_at: 0,
            problem: None,
            status: Default::default(),
            consumables: Default::default(),
            segments: BTreeMap::new(),
            max_plus: false,
            ents,
        })
    }

    /// Take in a newer description of the same robot.
    fn update(&mut self, s: Spec) {
        self.name = s.name;
        if s.key != self.key || s.manual != self.manual {
            self.key = s.key;
            self.manual = s.manual;
            self.ver = None;
            self.link = None;
            self.retry_at = 0;
            self.fails = 0;
        }
    }

    fn lost(&mut self, why: &str) {
        if self.link.take().is_some() {
            warn!("lost the connection to {}: {why}", self.name);
        }
        self.problem = Some(why.to_string());
        for e in self.ents.all() {
            let _ = e.unavailable();
        }
        self.fails = self.fails.saturating_add(1);
        let wait = RETRY_MIN_MS.saturating_mul(1 << self.fails.min(6).saturating_sub(1)).min(RETRY_MAX_MS);
        self.retry_at = now() + wait;
    }

    /// Connect, working out the version when it isn't known, and read the status.
    fn connect(&mut self, host: &str) -> std::result::Result<(), Problem> {
        let Some(key) = self.key.clone() else {
            return Err(Problem {
                text: "there's no local key for it: sign in to the Roborock account, or enter the key in its entry"
                    .into(),
                key: false,
            });
        };
        let tries: Vec<Ver> = self.ver.map(|v| vec![v]).unwrap_or(vec![Ver::V1, Ver::L01]);
        let mut last = String::new();
        for v in tries {
            let mut link = match Link::open(host, &key, v) {
                Ok(l) => l,
                Err(Fail::Unreachable(e)) => {
                    return Err(Problem { text: format!("nothing answered at {host}: {e}"), key: false });
                }
                Err(Fail::Rejected(e)) => {
                    last = e;
                    continue;
                }
            };
            return match link.call("get_status", json!([])) {
                Ok(v) => {
                    self.ver = Some(link.ver);
                    self.link = Some(link);
                    self.take_status(&v);
                    Ok(())
                }
                Err(Rpc::NoAnswer) => {
                    Err(Problem { text: format!("it didn't answer a status request: {KEY_HINT}"), key: true })
                }
                Err(Rpc::Lost(e)) if e.contains("local key") => {
                    Err(Problem { text: format!("its answer didn't open with the local key: {KEY_HINT}"), key: true })
                }
                Err(e) => Err(Problem { text: e.text(), key: false }),
            };
        }
        Err(Problem { text: format!("it didn't take a 1.0 or L01 hello ({last})"), key: false })
    }

    fn take_status(&mut self, v: &Value) {
        let s = match v {
            Value::Array(a) => a.first(),
            o @ Value::Object(_) => Some(o),
            _ => None,
        };
        if let Some(Value::Object(m)) = s {
            self.status = m.clone();
        }
    }

    /// Fold in pushed data points: state, battery, fan power, error.
    fn take_push(&mut self, dps: &Value) {
        for (dp, field) in [("121", "state"), ("122", "battery"), ("123", "fan_power"), ("120", "error_code")] {
            if let Some(n) = dps.get(dp).and_then(Value::as_i64) {
                self.status.insert(field.into(), json!(n));
            }
        }
    }

    fn drain(&mut self) {
        let Some(link) = self.link.as_mut() else { return };
        let mut pushes: Vec<Value> = link.pushes.drain(..).collect();
        loop {
            match link.recv(Duration::ZERO) {
                Ok(Some(m)) => {
                    if let Some(p) = m.payload
                        && let Ok(v) = serde_json::from_slice::<Value>(&p)
                        && v["dps"].is_object()
                    {
                        pushes.push(v["dps"].clone());
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    self.lost(&e.to_string());
                    return;
                }
            }
        }
        for p in pushes {
            self.take_push(&p);
        }
    }

    /// Run a call on the link, dropping the link when the call shows it's gone.
    fn call(&mut self, method: &str, params: Value) -> std::result::Result<Value, Rpc> {
        let Some(link) = self.link.as_mut() else { return Err(Rpc::Lost("not connected".into())) };
        let r = link.call(method, params);
        if let Err(e @ (Rpc::Lost(_) | Rpc::NoAnswer)) = &r {
            self.lost(&e.text());
        }
        r
    }

    fn poll(&mut self) {
        if let Ok(v) = self.call("get_status", json!([])) {
            self.take_status(&v);
        }
    }

    fn ping(&mut self) {
        let Some(link) = self.link.as_mut() else { return };
        if let Err(e) = link.ping() {
            self.lost(&e.text());
        }
    }

    /// Consumables and the room list.
    fn slow(&mut self, rooms: &BTreeMap<String, String>) {
        match self.call("get_consumable", json!([])) {
            Ok(v) => {
                let c = match &v {
                    Value::Array(a) => a.first().cloned(),
                    o => Some(o.clone()),
                };
                if let Some(Value::Object(m)) = c {
                    self.consumables = m;
                }
            }
            Err(Rpc::Refused(e)) => debug!("{} didn't give its consumables: {e}", self.name),
            Err(_) => {}
        }
        if self.link.is_none() {
            return;
        }
        match self.call("get_room_mapping", json!([])) {
            Ok(v) => self.segments = segments(&v, rooms),
            Err(Rpc::Unsupported) => self.segments.clear(),
            Err(Rpc::Refused(e)) => debug!("{} didn't give its rooms: {e}", self.name),
            Err(_) => {}
        }
    }

    fn fan(&self) -> i64 {
        self.status.get("fan_power").and_then(Value::as_i64).unwrap_or(102)
    }

    fn show(&mut self) -> Result<()> {
        if self.link.is_none() || self.status.is_empty() {
            return Ok(());
        }
        let num = |k: &str| self.status.get(k).and_then(Value::as_f64);
        let state = num("state").unwrap_or(0.0) as i64;
        let err = num("error_code").unwrap_or(0.0) as i64;
        let fan = self.fan();
        if fan == 108 {
            self.max_plus = true;
        }
        let speeds: Vec<&str> = codes::fan_speeds(fan, self.max_plus).into_iter().map(|(n, _)| n).collect();
        let mut features = FEATURES;
        let mut attrs = json!({
            "fan_speed": codes::fan_name(fan, self.max_plus),
            "fan_speed_list": speeds,
            "status": codes::status(state),
        });
        if let Some(b) = num("battery") {
            attrs["battery_level"] = json!(b.clamp(0.0, 100.0) as i64);
        }
        let map = json!(self.segments);
        if !self.segments.is_empty() && self.segments.len() <= 64 && map.to_string().len() <= 2048 {
            features |= CLEAN_AREA;
            attrs["segments"] = map;
        }
        attrs["supported_features"] = json!(features);
        self.ents.vacuum.set(codes::vacuum(state), attrs)?;
        match num("battery") {
            Some(b) => self.ents.battery.set(&(b.clamp(0.0, 100.0) as i64).to_string(), json!({}))?,
            None => self.ents.battery.set("unknown", json!({}))?,
        };
        self.ents.status.set(codes::status(state), json!({ "options": codes::STATUSES, "code": state }))?;
        self.ents.error.set(codes::error(err), json!({ "options": codes::ERRORS, "code": err }))?;
        match num("clean_area") {
            Some(a) => self.ents.area.set(&format!("{:.1}", a / 1_000_000.0), json!({}))?,
            None => self.ents.area.set("unknown", json!({}))?,
        };
        match num("clean_time") {
            Some(t) => self.ents.time.set(&format!("{}", (t / 60.0).round() as i64), json!({}))?,
            None => self.ents.time.set("unknown", json!({}))?,
        };
        for (key, e) in &mut self.ents.consumables {
            let (_, field, life) = codes::CONSUMABLES.iter().find(|c| c.0 == *key).unwrap();
            match self.consumables.get(*field).and_then(Value::as_f64) {
                Some(used) => {
                    let left = ((1.0 - used / life) * 100.0).round().clamp(0.0, 100.0) as i64;
                    e.set(&left.to_string(), json!({ "hours_used": (used / 3600.0).round() as i64 }))?
                }
                None => e.set("unknown", json!({}))?,
            };
        }
        Ok(())
    }

    /// Carry out a vacuum action.
    fn command(&mut self, service: &str, data: &Value, eid: &str) -> Result<()> {
        let data = data.as_object().ok_or_else(|| Error::invalid("Vacuum data must be an object"))?;
        if data.keys().any(|k| {
            !matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id")
                && !matches!(
                    (service, k.as_str()),
                    ("set_fan_speed", "fan_speed")
                        | ("clean_segments", "segments_by_entity" | "expected_segments_by_entity")
                )
        }) {
            return Err(Error::invalid("Unsupported field for this vacuum action; nothing was sent"));
        }
        let (method, params) = match service {
            "start" => {
                // A paused room or zone clean carries on where it stopped.
                let paused = self.status.get("state").and_then(Value::as_i64) == Some(10);
                match self.status.get("in_cleaning").and_then(Value::as_i64) {
                    Some(3) if paused => ("resume_segment_clean", json!([])),
                    Some(2) if paused => ("resume_zoned_clean", json!([])),
                    _ => ("app_start", json!([])),
                }
            }
            "pause" => ("app_pause", json!([])),
            "stop" => ("app_stop", json!([])),
            "return_to_base" => ("app_charge", json!([])),
            "locate" => ("find_me", json!([])),
            "clean_spot" => ("app_spot", json!([])),
            "set_fan_speed" => {
                let want = data.get("fan_speed").and_then(Value::as_str).unwrap_or("");
                let code = codes::fan_speeds(self.fan(), self.max_plus)
                    .into_iter()
                    .find(|(n, _)| *n == want)
                    .map(|(_, c)| c)
                    .ok_or_else(|| Error::invalid("Choose an advertised vacuum fan speed"))?;
                ("set_custom_mode", json!([code]))
            }
            "clean_segments" => ("app_segment_clean", json!([{ "segments": self.segment_ids(data, eid)? }])),
            _ => return Err(Error::unsupported(format!("Roborock robots don't support vacuum.{service}"))),
        };
        if self.link.is_none() {
            return Err(Error::unavailable(format!("{} isn't connected", self.name)));
        }
        match self.call(method, params) {
            Ok(_) => {}
            Err(Rpc::Unsupported) => {
                return Err(Error::unsupported(format!("{} doesn't support {method}", self.name)));
            }
            Err(e) => bail!("{} didn't {}: {}", self.name, service.replace('_', " "), e.text()),
        }
        self.poll();
        self.show()
    }

    /// The segments a room-cleaning call asks for, checked against the map it was made for.
    fn segment_ids(&self, data: &serde_json::Map<String, Value>, eid: &str) -> Result<Vec<i64>> {
        let map = json!(self.segments);
        if self.segments.is_empty() || data.get("expected_segments_by_entity").and_then(|v| v.get(eid)) != Some(&map) {
            return Err(Error::invalid("The vacuum map changed; review room assignments before cleaning"));
        }
        let ids = data
            .get("segments_by_entity")
            .and_then(|v| v.get(eid))
            .and_then(Value::as_array)
            .filter(|ids| !ids.is_empty() && ids.len() <= 64)
            .ok_or_else(|| Error::invalid("Choose vacuum segments"))?;
        let mut out = vec![];
        for v in ids {
            let n = v
                .as_str()
                .filter(|id| self.segments.contains_key(*id))
                .and_then(|id| id.parse::<i64>().ok())
                .filter(|n| !out.contains(n))
                .ok_or_else(|| Error::invalid("Unknown or duplicate vacuum segment; nothing was sent"))?;
            out.push(n);
        }
        Ok(out)
    }
}

/// Segment ids and names from `get_room_mapping`: `[[segment, room id, ...], ...]`, or one
/// flat pair. Rooms not named in the account are "Room <segment>".
fn segments(v: &Value, rooms: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let as_text = |v: &Value| match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let pairs: Vec<(String, String)> = match v.as_array() {
        Some(a) if a.len() == 2 && !a[0].is_array() => vec![(as_text(&a[0]), as_text(&a[1]))],
        Some(a) => a
            .iter()
            .filter_map(|p| p.as_array().filter(|p| p.len() >= 2).map(|p| (as_text(&p[0]), as_text(&p[1]))))
            .collect(),
        None => vec![],
    };
    let mut out = BTreeMap::new();
    for (seg, room) in pairs {
        if seg.parse::<i64>().is_err() || out.len() >= 64 {
            continue;
        }
        let name = rooms.get(&room).cloned().unwrap_or_else(|| format!("Room {seg}"));
        out.insert(seg, name);
    }
    out
}

struct Roborock {
    cfg: Cfg,
    binding: String,
    ident: String,
    conn: Entity,
    robots: Vec<Robot>,
    session: Option<cloud::Session>,
    home: Option<cloud::Home>,
    pending: Option<Pending>,
    /// The last account problem, shown in the status.
    account_error: Option<String>,
    /// Device id to address, from robot broadcasts.
    found: BTreeMap<String, String>,
    sock: Option<UdpSocket>,
    scan_at: u64,
    listen_until: u64,
    rekey_at: u64,
}

impl Roborock {
    fn cid(&self) -> String {
        cloud::client_id(&self.cfg.email(), &self.ident)
    }

    fn poll_ms(&self) -> u64 {
        self.cfg.poll_seconds.clamp(5, 300) * 1000
    }

    /// Match the robots to the account's list and the settings.
    fn sync_robots(&mut self) -> Result<()> {
        let mut want: Vec<Spec> = vec![];
        if let Some(h) = &self.home {
            for r in &h.robots {
                want.push(Spec {
                    duid: r.duid.clone(),
                    name: r.name.clone(),
                    model: r.model.clone(),
                    firmware: r.firmware.clone(),
                    key: nonempty(&r.local_key),
                    manual: None,
                });
            }
        }
        for line in &self.cfg.devices {
            let Some(duid) = nonempty(&line.device_id) else { continue };
            let key = nonempty(&line.local_key);
            let manual = nonempty(&line.address);
            match want.iter_mut().find(|s| s.duid == duid) {
                Some(s) => {
                    if let Some(n) = nonempty(&line.name) {
                        s.name = n;
                    }
                    if key.is_some() {
                        s.key = key;
                    }
                    s.manual = manual;
                }
                None => want.push(Spec {
                    duid,
                    name: nonempty(&line.name).unwrap_or_else(|| "Roborock".into()),
                    model: String::new(),
                    firmware: String::new(),
                    key,
                    manual,
                }),
            }
        }
        if want.len() > MAX_ROBOTS {
            warn!("only the first {MAX_ROBOTS} Roborock robots are used");
            want.truncate(MAX_ROBOTS);
        }
        let mut old = std::mem::take(&mut self.robots);
        for s in want {
            match old.iter().position(|r| r.duid == s.duid) {
                Some(i) => {
                    let mut r = old.remove(i);
                    r.update(s);
                    self.robots.push(r);
                }
                None => self.robots.push(Robot::new(s)?),
            }
        }
        for mut r in old {
            info!("{} is no longer listed; removing it", r.name);
            for e in r.ents.all() {
                let _ = runewatt_plugin_sdk::entity::remove(&e.id);
            }
        }
        Ok(())
    }

    fn refresh_home(&mut self) -> Result<()> {
        let s = self.session.clone().ok_or_else(|| {
            Error::needs_setup(
                "Sign in to the Roborock account first: choose Send code, save the emailed code, then Sign in",
            )
        })?;
        match cloud::home(&s, &self.cid()) {
            Ok(h) => {
                info!(
                    "the Roborock account lists {} robot{}",
                    h.robots.len(),
                    if h.robots.len() == 1 { "" } else { "s" }
                );
                storage::set_json("home", &h)?;
                self.home = Some(h);
                self.account_error = None;
                self.sync_robots()
            }
            Err(e) => {
                if e.is_needs_setup() {
                    self.session = None;
                    storage::delete("session")?;
                }
                self.account_error = Some(e.to_string());
                Err(e)
            }
        }
    }

    fn send_code(&mut self) -> Result<()> {
        let email = self.cfg.email();
        if email.is_empty() {
            return Err(Error::needs_setup("Enter the email address of your Roborock account in Settings and save"));
        }
        let region = cloud::send_code(&email, &self.cid())?;
        let p = Pending { binding: self.binding.clone(), region, until: now() + CODE_MS };
        storage::set_json("pending", &p)?;
        self.pending = Some(p);
        self.account_error = None;
        info!("Roborock emailed a sign-in code");
        Ok(())
    }

    fn sign_in(&mut self) -> Result<()> {
        let email = self.cfg.email();
        let code = self.cfg.code.trim().to_string();
        if email.is_empty() {
            return Err(Error::needs_setup("Enter the email address of your Roborock account in Settings and save"));
        }
        if code.is_empty() {
            return Err(Error::needs_setup(
                "Choose Send code, then save the code Roborock emails under Emailed code before signing in",
            ));
        }
        storage::set_string("used_code", &hash(&[&self.binding, &code]))?;
        let region = match self.pending.as_ref().filter(|p| p.binding == self.binding) {
            Some(p) => p.region.clone(),
            None => cloud::region(&email, 0)?.0,
        };
        let s = cloud::sign_in(&email, &code, &self.cid(), &region, &self.binding)?;
        storage::set_json("session", &s)?;
        storage::delete("pending")?;
        self.pending = None;
        self.session = Some(s);
        info!("signed in to the Roborock account");
        self.refresh_home()
    }

    /// Run an account action, keeping its problem for the status.
    fn account(&mut self, f: fn(&mut Self) -> Result<()>) -> Result<()> {
        let r = f(self);
        if let Err(e) = &r {
            warn!("Roborock account: {e}");
            self.account_error = Some(e.to_string());
        }
        r
    }

    /// Listen for robot broadcasts, broadcasting first when it's time.
    fn listen(&mut self, t: u64) {
        let Some(sock) = &self.sock else { return };
        if t >= self.scan_at {
            let wanted = self.robots.is_empty()
                || self.robots.iter().any(|r| r.link.is_none() && r.manual.is_none() && r.key.is_some());
            self.scan_at = t + if wanted { SCAN_WANTED_MS } else { SCAN_IDLE_MS };
            match sock.broadcast(proto::BROADCAST_PORT, b"runewatt") {
                Ok(()) => self.listen_until = t + LISTEN_MS,
                Err(e) => debug!("couldn't look for Roborock robots: {e}"),
            }
        }
        if t > self.listen_until {
            return;
        }
        let mut heard = vec![];
        for _ in 0..32 {
            match sock.receive(2048, Duration::ZERO) {
                Ok(Some(d)) => {
                    if let Some(h) = proto::broadcast(&d.data) {
                        heard.push(h);
                    }
                }
                _ => break,
            }
        }
        let mut changed = false;
        for h in heard {
            if self.found.get(&h.duid) != Some(&h.ip) {
                info!("heard Roborock {} at {}", h.duid, h.ip);
                self.found.insert(h.duid.clone(), h.ip.clone());
                changed = true;
                // A robot that moved is reconnected at its new address.
                if let Some(r) = self.robots.iter_mut().find(|r| r.duid == h.duid && r.manual.is_none()) {
                    if r.link.as_ref().is_some_and(|l| l.host != h.ip) {
                        r.lost("it moved to another address");
                    }
                    r.retry_at = 0;
                }
            }
        }
        if changed {
            while self.found.len() > 64 {
                let k = self.found.keys().next().cloned().unwrap();
                self.found.remove(&k);
            }
            if let Err(e) = storage::set_json("found", &self.found) {
                warn!("couldn't save where the robots are: {e}");
            }
        }
    }

    fn tick(&mut self) -> Result<()> {
        let t = now();
        self.listen(t);
        if self.pending.as_ref().is_some_and(|p| p.until <= t) {
            self.pending = None;
            storage::delete("pending")?;
        }
        let poll_ms = self.poll_ms();
        let rooms = self.home.as_ref().map(|h| h.rooms.clone()).unwrap_or_default();
        let mut rekey = false;
        for i in 0..self.robots.len() {
            let host = {
                let r = &self.robots[i];
                r.manual.clone().or_else(|| self.found.get(&r.duid).cloned())
            };
            let discover = self.sock.is_some();
            let r = &mut self.robots[i];
            if r.link.is_none() {
                if t < r.retry_at {
                    continue;
                }
                let Some(host) = host else {
                    r.problem = Some(if discover {
                        "waiting to hear it on the network; or enter its address".into()
                    } else {
                        "enter its address".into()
                    });
                    continue;
                };
                match r.connect(&host) {
                    Ok(()) => {
                        info!("{} connected (Roborock {})", r.name, r.ver.map(Ver::name).unwrap_or("?"));
                        r.fails = 0;
                        r.problem = None;
                        r.poll_at = t + poll_ms;
                        r.slow_at = t;
                    }
                    Err(p) => {
                        if r.fails == 0 {
                            warn!("can't use {} at {host}: {}", r.name, p.text);
                        }
                        rekey |= p.key;
                        r.lost(&p.text);
                        continue;
                    }
                }
            }
            r.drain();
            if r.link.is_some() && t >= r.slow_at {
                r.slow(&rooms);
                r.slow_at = t + SLOW_MS;
            }
            if r.link.is_some() && t >= r.poll_at {
                r.poll();
                r.poll_at = t + poll_ms;
            } else if r.link.as_ref().is_some_and(|l| t.saturating_sub(l.last_io) >= PING_MS) {
                r.ping();
            }
            r.show()?;
        }
        // A refused key may be a new one: the account knows.
        if rekey && self.session.is_some() && t >= self.rekey_at {
            self.rekey_at = t + REKEY_MS;
            let _ = self.account(Self::refresh_home);
        }
        self.present()
    }

    fn present(&mut self) -> Result<()> {
        let t = now();
        if let Some(p) = self.pending.as_ref().filter(|p| p.until > t) {
            let prompt = Prompt {
                text: "Roborock emailed a code to the account. Enter it under Emailed code and save; Runewatt signs in with it."
                    .into(),
                expires_at: Some(p.until),
            };
            self.conn.set("needs_pairing", prompt.attributes())?;
            return Ok(());
        }
        let mut notes: Vec<String> = vec![];
        if let Some(e) = &self.account_error {
            notes.push(format!("Roborock account: {e}"));
        }
        if let Some(h) = &self.home {
            for s in &h.skipped {
                notes.push(format!("Not used: {s}"));
            }
        }
        if self.robots.is_empty() {
            let unknown: Vec<String> = self.found.iter().map(|(d, ip)| format!("{d} at {ip}")).collect();
            if !unknown.is_empty() {
                notes.push(format!("Heard on the network: {}", unknown.join(", ")));
            }
            let mut text = String::from(
                "Enter the email address of your Roborock account and choose Send code, or add your robots by hand with their local keys.",
            );
            for n in notes {
                text.push(' ');
                text.push_str(&n);
            }
            self.conn.set("needs_setup", json!({ "error": text }))?;
            return Ok(());
        }
        let connected: Vec<&str> = self.robots.iter().filter(|r| r.link.is_some()).map(|r| r.name.as_str()).collect();
        for r in self.robots.iter().filter(|r| r.link.is_none()) {
            if let Some(p) = &r.problem {
                notes.push(format!("{}: {p}", r.name));
            }
        }
        let state = if connected.is_empty() { "unavailable" } else { "connected" };
        let mut attrs = json!({ "robots": connected });
        if !notes.is_empty() {
            attrs["error"] = json!(notes.join(". "));
        }
        self.conn.set(state, attrs)?;
        Ok(())
    }

    fn test(&mut self) -> Result<Option<Value>> {
        if self.robots.is_empty() {
            return Err(Error::needs_setup(
                "There are no robots yet: sign in to the Roborock account, or add your robots by hand",
            ));
        }
        for r in &mut self.robots {
            if r.link.is_none() {
                r.retry_at = 0;
            }
        }
        self.tick()?;
        let connected: Vec<&str> = self.robots.iter().filter(|r| r.link.is_some()).map(|r| r.name.as_str()).collect();
        if connected.is_empty() {
            let why = self
                .robots
                .iter()
                .filter_map(|r| r.problem.as_ref().map(|p| format!("{}: {p}", r.name)))
                .collect::<Vec<_>>()
                .join(". ");
            bail!("No robot answered. {why}");
        }
        Ok(Some(json!({ "connected": connected })))
    }
}

impl Plugin for Roborock {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        for (name, description) in [
            ("send_code", "Email a sign-in code to the Roborock account."),
            ("sign_in", "Sign in with the emailed code saved in Settings and read the robots and their local keys."),
            ("refresh_devices", "Read the robots, their local keys and room names from the Roborock account again."),
            ("test_connection", "Connect to every robot now."),
        ] {
            ServiceDef::new("roborock", name).description(description).register()?;
        }
        let conn = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
            "needs_setup",
            json!({}),
        )?;
        let ident = match storage::get_string("ident")? {
            Some(s) if !s.is_empty() => s,
            _ => {
                let s = cloud::new_ident()?;
                storage::set_string("ident", &s)?;
                s
            }
        };
        let binding = cfg.binding();
        let session: Option<cloud::Session> =
            storage::get_json("session")?.filter(|s: &cloud::Session| s.binding == binding);
        let home: Option<cloud::Home> = storage::get_json("home")?.filter(|h: &cloud::Home| h.binding == binding);
        let pending: Option<Pending> =
            storage::get_json("pending")?.filter(|p: &Pending| p.binding == binding && p.until > now());
        let found = storage::get_json("found")?.unwrap_or_default();
        let sock = if cfg.discover {
            match UdpSocket::open_on(proto::BROADCAST_PORT) {
                Ok(s) => Some(s),
                Err(e) => {
                    warn!("can't listen for Roborock robots on UDP {}: {e}", proto::BROADCAST_PORT);
                    None
                }
            }
        } else {
            None
        };
        let mut me = Roborock {
            cfg,
            binding,
            ident,
            conn,
            robots: vec![],
            session,
            home,
            pending,
            account_error: None,
            found,
            sock,
            scan_at: 0,
            listen_until: 0,
            rekey_at: 0,
        };
        me.sync_robots()?;
        // A newly saved code signs in by itself.
        let code = me.cfg.code.trim().to_string();
        if !code.is_empty()
            && !me.cfg.email().is_empty()
            && storage::get_string("used_code")?.as_deref() != Some(hash(&[&me.binding, &code]).as_str())
        {
            let _ = me.account(Self::sign_in);
        }
        timers::every("tick", Duration::from_secs(1))?;
        me.present()?;
        Ok(me)
    }

    fn on_timer(&mut self, _: &str) -> Result<()> {
        self.tick()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain == "roborock" {
            let r = match call.service.as_str() {
                "send_code" => self.account(Self::send_code).map(|_| None),
                "sign_in" => self.account(Self::sign_in).map(|_| None),
                "refresh_devices" => self.account(Self::refresh_home).map(|_| None),
                "test_connection" => self.test(),
                _ => return Err(call.unsupported()),
            };
            self.present()?;
            return r;
        }
        if call.domain == "vacuum" {
            if call.entity_ids.is_empty() {
                return Err(Error::invalid("Choose a vacuum"));
            }
            for eid in &call.entity_ids {
                let r = self
                    .robots
                    .iter_mut()
                    .find(|r| r.ents.vacuum.id == *eid)
                    .ok_or_else(|| Error::not_found(format!("{eid} isn't a Roborock robot")))?;
                r.command(&call.service, &call.data, eid)?;
            }
            self.present()?;
            return Ok(None);
        }
        Err(call.unsupported())
    }
}

export_plugin!(Roborock);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_room_mappings() {
        let rooms: BTreeMap<String, String> = [("11".to_string(), "Kitchen".to_string())].into();
        let s = segments(&json!([[16, "11", 14], [17, "99"], ["x", "1"]]), &rooms);
        assert_eq!(s.len(), 2);
        assert_eq!(s["16"], "Kitchen");
        assert_eq!(s["17"], "Room 17");
        let s = segments(&json!([16, 11]), &rooms);
        assert_eq!(s["16"], "Kitchen");
        assert!(segments(&json!("unknown_method"), &rooms).is_empty());
    }

    #[test]
    fn reads_answers() {
        assert!(answer_of(&json!({"id": 1, "result": ["ok"]})).is_ok());
        assert!(answer_of(&json!({"id": 1, "result": "ok"})).is_ok());
        assert!(matches!(answer_of(&json!({"id": 1, "result": "unknown_method"})), Err(Rpc::Unsupported)));
        let Err(Rpc::Refused(e)) = answer_of(&json!({"id": 1, "error": {"code": -10007, "message": "invalid status"}}))
        else {
            panic!()
        };
        assert!(e.contains("current state"));
        let Err(Rpc::Refused(e)) = answer_of(&json!({"id": 1, "error": {"code": -1, "message": "bad"}})) else {
            panic!()
        };
        assert_eq!(e, "bad (error -1)");
    }
}
