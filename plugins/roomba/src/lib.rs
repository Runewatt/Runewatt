//! iRobot Roomba and Braava robots, controlled on the local network.
//!
//! Each robot runs an MQTT broker on TLS port 8883 that takes its BLID as the client id and
//! user name and its local password. The robot publishes its state as AWS IoT shadow
//! updates (`state.reported`), takes commands on the `cmd` topic and settings on `delta`.
//! Robots answer `irobotmcs` broadcasts on UDP 5678 with their BLID and address. The
//! password comes from the robot itself while its Home button is held (see
//! [`ask_password`]), from the iRobot account (see `cloud`), or is entered by hand.

mod cloud;
mod codes;
mod mqtt;

use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, Trust, tls};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const PORT: u16 = 8883;
const DISCOVERY_PORT: u16 = 5678;
const DISCOVERY: &[u8] = b"irobotmcs";
const CONNECT: Duration = Duration::from_secs(5);
const IO_MS: u64 = 5_000;
const KEEPALIVE_S: u16 = 60;
/// A ping when nothing was sent for this long, and how long its answer may take.
const PING_MS: u64 = 30_000;
const PONG_MS: u64 = 15_000;
const RETRY_MIN_MS: u64 = 5_000;
const RETRY_MAX_MS: u64 = 300_000;
/// A refused password is tried again this often, in case the robot was busy.
const REFUSED_MS: u64 = 1_800_000;
/// How long datagrams are heard after a discovery broadcast (the host's window).
const LISTEN_MS: u64 = 10_000;
/// Broadcasts while a robot's address is wanted, and otherwise.
const SCAN_WANTED_MS: u64 = 120_000;
const SCAN_IDLE_MS: u64 = 1_800_000;
/// The least time between account reads caused by a refused password.
const RECLOUD_MS: u64 = 1_800_000;
/// The pause between pausing a cleaning robot and sending it home.
const DOCK_AFTER_PAUSE_MS: u64 = 1_500;
const MAX_ROBOTS: usize = 8;

/// Vacuum features: pause, stop, return home, battery, status, locate, state and start.
const FEATURES: u32 = 4 | 8 | 16 | 64 | 128 | 512 | 4096 | 8192;
/// Fan speed, offered when the robot reports its suction setting.
const FAN_SPEED: u32 = 32;
/// Room cleaning, offered once rooms are known.
const CLEAN_AREA: u32 = 16384;

/// What a robot sends when asked for its password outside pairing mode on models that keep
/// it in the cloud.
const CLOUD_ONLY: [u8; 7] = [0xf0, 0x05, 0xef, 0xcc, 0x3b, 0x29, 0x03];
const ASK_PASSWORD: [u8; 7] = [0xf0, 0x05, 0xef, 0xcc, 0x3b, 0x29, 0x00];

fn now() -> u64 {
    timers::now_ms()
}

fn hash(parts: &[&str]) -> String {
    runewatt_plugin_sdk::util::hex(&Sha256::digest(parts.join("\n").as_bytes()))
}

fn nonempty(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn clean_text(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

fn valid_blid(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric())
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Line {
    name: String,
    address: String,
    blid: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(default)]
struct Cfg {
    robots: Vec<Line>,
    cloud_email: String,
    cloud_password: String,
    cloud_country: String,
    discover: bool,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            robots: vec![],
            cloud_email: String::new(),
            cloud_password: String::new(),
            cloud_country: "US".into(),
            discover: true,
        }
    }
}

impl Cfg {
    fn email(&self) -> String {
        self.cloud_email.trim().to_string()
    }
    fn country(&self) -> String {
        let c = self.cloud_country.trim().to_ascii_uppercase();
        if c.len() == 2 && c.chars().all(|c| c.is_ascii_uppercase()) { c } else { "US".into() }
    }
    fn has_cloud(&self) -> bool {
        !self.email().is_empty() && !self.cloud_password.is_empty()
    }
    /// What the account's robots are kept under: a new email or password reads them again.
    fn binding(&self) -> String {
        hash(&["roomba", &self.email().to_ascii_lowercase(), &self.cloud_password, &self.country()])
    }
}

/// A robot's answer to a discovery broadcast.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Heard {
    blid: String,
    ip: String,
    name: String,
    sku: String,
    firmware: String,
}

/// Read a discovery answer: JSON with `hostname` "Roomba-<BLID>" or "iRobot-<BLID>".
fn heard(data: &[u8]) -> Option<Heard> {
    if data == DISCOVERY {
        return None;
    }
    let v: Value = serde_json::from_slice(data).ok()?;
    let (model, blid) = v["hostname"].as_str()?.split_once('-')?;
    if !matches!(model.to_ascii_lowercase().as_str(), "roomba" | "irobot") || !valid_blid(blid) {
        return None;
    }
    let ip = v["ip"].as_str()?.trim().to_string();
    if ip.parse::<std::net::Ipv4Addr>().is_err() {
        return None;
    }
    let text = |k: &str| clean_text(v[k].as_str().unwrap_or(""), 64);
    Some(Heard { blid: blid.to_string(), ip, name: text("robotname"), sku: text("sku"), firmware: text("sw") })
}

/// What a robot said when asked for its password.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Password(String),
    /// This model keeps its password in the iRobot cloud.
    CloudOnly,
    /// Nothing usable: the robot isn't in pairing mode.
    Nothing,
}

/// Read a password answer: 0xf0, a length, then the request's five bytes echoed and the
/// password, padded with zeros.
fn password_answer(data: &[u8]) -> Answer {
    if data.starts_with(&CLOUD_ONLY) && data.len() == CLOUD_ONLY.len() {
        return Answer::CloudOnly;
    }
    if data.len() <= 7 || data[0] != 0xf0 {
        return Answer::Nothing;
    }
    let end = (2 + usize::from(data[1])).min(data.len());
    match std::str::from_utf8(&data[7..end.max(7)]) {
        Ok(s) => {
            let s = s.trim_end_matches('\0');
            if s.is_empty() || s.len() > 128 || s.chars().any(char::is_control) {
                Answer::Nothing
            } else {
                Answer::Password(s.to_string())
            }
        }
        Err(_) => Answer::Nothing,
    }
}

fn secure(host: &str) -> std::result::Result<TcpConn, String> {
    TcpConn::connect_tls(host, PORT, tls(Trust::TrustOnFirstUse).no_hostname(), CONNECT).map_err(|e| {
        let e = e.to_string();
        let l = e.to_ascii_lowercase();
        if l.contains("certificate") && (l.contains("pin") || l.contains("denied") || l.contains("changed")) {
            format!("its certificate isn't the one it showed before ({e}); if the robot was reset or replaced, remove and add the plugin again")
        } else if l.contains("tls") || l.contains("handshake") {
            format!("couldn't open a secure connection ({e}); some older firmware only offers encryption Runewatt doesn't support")
        } else {
            format!("nothing answered at {host}: {e}")
        }
    })
}

/// Ask a robot in pairing mode for its password.
fn ask_password(host: &str) -> std::result::Result<Answer, String> {
    let conn = secure(host)?;
    conn.write(&ASK_PASSWORD).map_err(|e| e.to_string())?;
    let mut data = vec![];
    let deadline = now() + IO_MS;
    loop {
        let left = deadline.saturating_sub(now());
        if left == 0 {
            break;
        }
        match conn.read(1024, Duration::from_millis(left)) {
            Ok(chunk) if chunk.is_empty() => break,
            Ok(chunk) => data.extend_from_slice(&chunk),
            Err(_) => break,
        }
        if data == CLOUD_ONLY || (data.len() >= 2 && data.len() >= 2 + usize::from(data[1])) || data.len() > 512 {
            break;
        }
    }
    Ok(password_answer(&data))
}

/// Merge a shadow update into what's known, object by object.
fn merge(into: &mut serde_json::Map<String, Value>, from: &serde_json::Map<String, Value>) {
    for (k, v) in from {
        match (into.get_mut(k), v) {
            (Some(Value::Object(a)), Value::Object(b)) => merge(a, b),
            _ => {
                into.insert(k.clone(), v.clone());
            }
        }
    }
}

/// A room or zone a cleaning command named, kept so it can be cleaned again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Room {
    pmap: String,
    region: String,
    kind: String,
}

/// Learn the rooms from a `lastCommand` that named some. Returns whether any were new.
fn learn(rooms: &mut BTreeMap<String, Room>, cmd: &Value) -> bool {
    let Some(pmap) = cmd["pmap_id"].as_str().filter(|p| !p.is_empty() && p.len() <= 64) else { return false };
    let Some(regions) = cmd["regions"].as_array() else { return false };
    let mut new = false;
    for r in regions {
        let region = match &r["region_id"] {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => continue,
        };
        let kind = r["type"].as_str().unwrap_or("rid").to_string();
        if region.is_empty() || region.len() > 32 || !matches!(kind.as_str(), "rid" | "zid") {
            continue;
        }
        let room = Room { pmap: pmap.to_string(), region, kind };
        if rooms.values().any(|x| *x == room) || rooms.len() >= 64 {
            continue;
        }
        let id = (1..).map(|n: u32| n.to_string()).find(|id| !rooms.contains_key(id)).unwrap();
        rooms.insert(id, room);
        new = true;
    }
    new
}

/// Room names for the vacuum's `segments`: "Room 3" or "Zone 1", with the map's number when
/// the robot has more than one.
fn room_names(rooms: &BTreeMap<String, Room>) -> BTreeMap<String, String> {
    let maps: Vec<&str> = rooms.values().map(|r| r.pmap.as_str()).collect::<BTreeSet<_>>().into_iter().collect();
    rooms
        .iter()
        .map(|(id, r)| {
            let what = if r.kind == "zid" { "Zone" } else { "Room" };
            let name = if maps.len() > 1 {
                let n = maps.iter().position(|m| *m == r.pmap).unwrap_or(0) + 1;
                format!("{what} {} (map {n})", r.region)
            } else {
                format!("{what} {}", r.region)
            };
            (id.clone(), name)
        })
        .collect()
}

/// The maps a robot reports, `pmaps: [{pmap_id: user_pmapv_id}, ...]`.
fn pmaps(state: &serde_json::Map<String, Value>) -> Option<BTreeMap<String, String>> {
    let list = state.get("pmaps")?.as_array()?;
    let mut out = BTreeMap::new();
    for m in list {
        for (k, v) in m.as_object()? {
            out.insert(k.clone(), v.as_str().unwrap_or("").to_string());
        }
    }
    Some(out)
}

struct Link {
    host: String,
    conn: TcpConn,
    dec: mqtt::Decoder,
    last_tx: u64,
    last_rx: u64,
    ping_at: Option<u64>,
}

impl Link {
    fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.conn.write(bytes)?;
        self.last_tx = now();
        Ok(())
    }
}

struct Ents {
    vacuum: Entity,
    battery: Entity,
    status: Entity,
    error: Entity,
    bin_full: Entity,
    mission_time: Entity,
    mission_area: Entity,
    hours: Entity,
    missions: Entity,
}

impl Ents {
    fn all(&mut self) -> [&mut Entity; 9] {
        [
            &mut self.vacuum,
            &mut self.battery,
            &mut self.status,
            &mut self.error,
            &mut self.bin_full,
            &mut self.mission_time,
            &mut self.mission_area,
            &mut self.hours,
            &mut self.missions,
        ]
    }
}

/// A robot to drive, from the settings, the account or the network.
struct Spec {
    blid: String,
    name: String,
    sku: String,
    firmware: String,
    password: String,
    manual: Option<String>,
}

struct Robot {
    blid: String,
    name: String,
    password: String,
    manual: Option<String>,
    link: Option<Link>,
    retry_at: u64,
    fails: u32,
    /// The robot refused the password: wait for another one.
    refused: bool,
    problem: Option<String>,
    state: serde_json::Map<String, Value>,
    rooms: BTreeMap<String, Room>,
    /// Send `dock` at this time (after pausing a cleaning robot).
    dock_at: Option<u64>,
    ents: Ents,
}

impl Robot {
    fn new(s: Spec) -> Result<Robot> {
        let model = if s.sku.is_empty() { "Roomba".to_string() } else { s.sku.clone() };
        let mut info = DeviceInfo::new(format!("roomba:{}", s.blid), &s.name).manufacturer("iRobot").model(&model);
        if !s.firmware.is_empty() {
            info = info.sw_version(&s.firmware);
        }
        let d = |domain: &str, key: &str| {
            EntityDescription::new(domain, format!("{}:{key}", s.blid)).translation_key(key).device(&info)
        };
        let reg = |desc: EntityDescription| Entity::register(desc, "unavailable", json!({}));
        let ents = Ents {
            vacuum: reg(EntityDescription::new("vacuum", s.blid.clone()).features(FEATURES).device(&info))?,
            battery: reg(d("sensor", "battery").device_class("battery").unit("%").state_class("measurement"))?,
            status: reg(d("sensor", "status").device_class("enum"))?,
            error: reg(d("sensor", "error").device_class("enum"))?,
            bin_full: reg(d("binary_sensor", "bin_full").device_class("problem").icon("mdi:delete-variant"))?,
            mission_time: reg(d("sensor", "mission_time").device_class("duration").unit("min"))?,
            mission_area: reg(d("sensor", "mission_area").unit("m²").icon("mdi:texture-box"))?,
            hours: reg(d("sensor", "cleaning_hours")
                .device_class("duration")
                .unit("h")
                .state_class("total_increasing")
                .diagnostic())?,
            missions: reg(d("sensor", "missions").state_class("total_increasing").icon("mdi:counter").diagnostic())?,
        };
        let rooms = storage::get_json(&format!("rooms:{}", s.blid))?.unwrap_or_default();
        Ok(Robot {
            blid: s.blid,
            name: s.name,
            password: s.password,
            manual: s.manual,
            link: None,
            retry_at: 0,
            fails: 0,
            refused: false,
            problem: None,
            state: Default::default(),
            rooms,
            dock_at: None,
            ents,
        })
    }

    fn update(&mut self, s: Spec) {
        self.name = s.name;
        if s.password != self.password || s.manual != self.manual {
            self.password = s.password;
            self.manual = s.manual;
            self.refused = false;
            self.link = None;
            self.retry_at = 0;
            self.fails = 0;
        }
    }

    fn lost(&mut self, why: &str) {
        if let Some(l) = self.link.take() {
            warn!("lost the connection to {}: {why}", self.name);
            let _ = l.conn.write(&mqtt::disconnect());
        }
        self.problem = Some(why.to_string());
        self.dock_at = None;
        for e in self.ents.all() {
            let _ = e.unavailable();
        }
        self.fails = self.fails.saturating_add(1);
        let wait = RETRY_MIN_MS.saturating_mul(1 << self.fails.min(7).saturating_sub(1)).min(RETRY_MAX_MS);
        self.retry_at = now() + if self.refused { REFUSED_MS } else { wait };
    }

    fn connect(&mut self, host: &str) -> std::result::Result<(), String> {
        let conn = secure(host)?;
        let mut link = Link {
            host: host.to_string(),
            conn,
            dec: mqtt::Decoder::default(),
            last_tx: 0,
            last_rx: now(),
            ping_at: None,
        };
        link.send(&mqtt::connect(&self.blid, &self.blid, &self.password, KEEPALIVE_S)).map_err(|e| e.to_string())?;
        let deadline = now() + IO_MS;
        loop {
            match link.dec.next() {
                Ok(Some(mqtt::Packet::ConnAck { code: 0, .. })) => break,
                Ok(Some(mqtt::Packet::ConnAck { code: 4 | 5, .. })) => {
                    self.refused = true;
                    return Err("it refused the password: get it again (hold Home and choose Get password), or read it from the iRobot account".into());
                }
                Ok(Some(mqtt::Packet::ConnAck { code, .. })) => {
                    return Err(format!(
                        "it refused the connection (MQTT code {code}); another app may be connected to it locally"
                    ));
                }
                Ok(Some(_)) => continue,
                Ok(None) => {}
                Err(e) => return Err(e),
            }
            let left = deadline.saturating_sub(now());
            if left == 0 {
                return Err("it didn't answer the sign-in".into());
            }
            match link.conn.read(4096, Duration::from_millis(left)) {
                Ok(chunk) if chunk.is_empty() => return Err("it didn't answer the sign-in".into()),
                Ok(chunk) => link.dec.push(&chunk),
                Err(e) => {
                    return Err(format!("it closed the connection ({e}); another app may be connected to it locally"));
                }
            }
        }
        link.send(&mqtt::subscribe(1, &[("#", 0)])).map_err(|e| e.to_string())?;
        self.refused = false;
        self.state.clear();
        self.link = Some(link);
        Ok(())
    }

    /// Take in everything the robot sent. Returns whether its state changed.
    fn drain(&mut self) -> bool {
        let mut changed = false;
        let mut pubacks = vec![];
        let mut fail = None;
        let Some(link) = self.link.as_mut() else { return false };
        for _ in 0..64 {
            match link.conn.read(65_536, Duration::ZERO) {
                Ok(chunk) if chunk.is_empty() => break,
                Ok(chunk) => {
                    link.last_rx = now();
                    link.ping_at = None;
                    link.dec.push(&chunk);
                }
                Err(e) => {
                    fail = Some(e.to_string());
                    break;
                }
            }
        }
        let mut updates = vec![];
        loop {
            match link.dec.next() {
                Ok(Some(mqtt::Packet::Publish { packet_id, payload, .. })) => {
                    if let Some(id) = packet_id {
                        pubacks.push(id);
                    }
                    if let Ok(v) = serde_json::from_slice::<Value>(&payload)
                        && let Some(r) = v["state"]["reported"].as_object()
                    {
                        updates.push(r.clone());
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(e) => {
                    fail = Some(e);
                    break;
                }
            }
        }
        for id in pubacks {
            if let Err(e) = link.send(&mqtt::puback(id)) {
                fail = Some(e.to_string());
            }
        }
        for r in updates {
            merge(&mut self.state, &r);
            if let Some(cmd) = r.get("lastCommand")
                && learn(&mut self.rooms, cmd)
            {
                info!("{} learned rooms from its last cleaning", self.name);
                let _ = storage::set_json(&format!("rooms:{}", self.blid), &self.rooms);
            }
            changed = true;
        }
        if changed && let Some(maps) = pmaps(&self.state).filter(|m| !m.is_empty()) {
            let before = self.rooms.len();
            self.rooms.retain(|_, r| maps.contains_key(&r.pmap));
            if self.rooms.len() != before {
                let _ = storage::set_json(&format!("rooms:{}", self.blid), &self.rooms);
            }
        }
        if let Some(e) = fail {
            self.lost(&e);
        }
        changed
    }

    /// Keep the connection alive, and notice when it died quietly.
    fn keepalive(&mut self) {
        let t = now();
        let Some(link) = self.link.as_mut() else { return };
        if let Some(at) = link.ping_at {
            if t.saturating_sub(at) >= PONG_MS {
                self.lost("it stopped answering");
            }
            return;
        }
        if t.saturating_sub(link.last_tx) >= PING_MS {
            match link.send(&mqtt::pingreq()) {
                Ok(()) => link.ping_at = Some(t),
                Err(e) => self.lost(&e.to_string()),
            }
        }
    }

    fn phase(&self) -> &str {
        self.state.get("cleanMissionStatus").and_then(|c| c["phase"].as_str()).unwrap_or("")
    }

    fn suction(&self) -> Option<&'static str> {
        let b = self.state.get("carpetBoost").and_then(Value::as_bool);
        let h = self.state.get("vacHigh").and_then(Value::as_bool);
        match (b, h) {
            (None, None) => None,
            (b, h) => Some(codes::suction(b.unwrap_or(false), h.unwrap_or(false))),
        }
    }

    fn show(&mut self) -> Result<()> {
        if self.link.is_none() || !self.state.contains_key("cleanMissionStatus") {
            return Ok(());
        }
        let cms = self.state.get("cleanMissionStatus").cloned().unwrap_or(Value::Null);
        let phase = cms["phase"].as_str().unwrap_or("").to_string();
        let error = cms["error"].as_i64().unwrap_or(0);
        let battery = self.state.get("batPct").and_then(Value::as_i64).map(|b| b.clamp(0, 100));
        let bin = self.state.get("bin").cloned().unwrap_or(Value::Null);
        let mut features = FEATURES;
        let mut attrs = json!({ "status": codes::status(&phase) });
        if let Some(b) = battery {
            attrs["battery_level"] = json!(b);
        }
        if let Some(s) = self.suction() {
            features |= FAN_SPEED;
            attrs["fan_speed"] = json!(s);
            attrs["fan_speed_list"] = json!(codes::SUCTION.iter().map(|(n, _, _)| *n).collect::<Vec<_>>());
        }
        if let Some(full) = bin["full"].as_bool() {
            attrs["bin_full"] = json!(full);
        }
        let names = room_names(&self.rooms);
        if !names.is_empty() && json!(names).to_string().len() <= 2048 {
            features |= CLEAN_AREA;
            attrs["segments"] = json!(names);
        }
        attrs["supported_features"] = json!(features);
        self.ents.vacuum.set(codes::vacuum(&phase, error), attrs)?;
        match battery {
            Some(b) => self.ents.battery.set(&b.to_string(), json!({}))?,
            None => self.ents.battery.set("unknown", json!({}))?,
        };
        self.ents.status.set(
            codes::status(&phase),
            json!({ "options": codes::STATUSES, "phase": phase, "cycle": cms["cycle"].as_str().unwrap_or("") }),
        )?;
        let mut eattrs = json!({ "options": codes::ERRORS, "code": error });
        if let Some(n) = cms["notReady"].as_i64().filter(|n| *n != 0) {
            eattrs["not_ready"] = json!(n);
        }
        self.ents.error.set(codes::error(error), eattrs)?;
        match bin["full"].as_bool() {
            Some(full) => {
                let present = bin["present"].as_bool().unwrap_or(true);
                self.ents.bin_full.set(if full { "on" } else { "off" }, json!({ "present": present }))?
            }
            None => self.ents.bin_full.set("unknown", json!({}))?,
        };
        match cms["mssnM"].as_i64() {
            Some(m) => self.ents.mission_time.set(&m.max(0).to_string(), json!({}))?,
            None => self.ents.mission_time.set("unknown", json!({}))?,
        };
        match cms["sqft"].as_f64() {
            Some(ft) => self.ents.mission_area.set(&format!("{:.1}", ft.max(0.0) * 0.092_903), json!({}))?,
            None => self.ents.mission_area.set("unknown", json!({}))?,
        };
        let run = self.state.get("bbrun").cloned().unwrap_or(Value::Null);
        match run["hr"].as_i64() {
            Some(h) => {
                let hours = h as f64 + run["min"].as_i64().unwrap_or(0) as f64 / 60.0;
                self.ents.hours.set(&format!("{hours:.1}"), json!({}))?
            }
            None => self.ents.hours.set("unknown", json!({}))?,
        };
        match self.state.get("bbmssn").and_then(|m| m["nMssn"].as_i64()) {
            Some(n) => self.ents.missions.set(&n.to_string(), json!({}))?,
            None => self.ents.missions.set("unknown", json!({}))?,
        };
        Ok(())
    }

    fn command(&mut self, name: &str, extra: Value) -> Result<()> {
        let mut cmd = json!({ "command": name, "time": now() / 1000, "initiator": "localApp" });
        if let (Some(c), Some(e)) = (cmd.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                c.insert(k.clone(), v.clone());
            }
        }
        self.publish("cmd", &cmd)
    }

    fn publish(&mut self, topic: &str, body: &Value) -> Result<()> {
        let Some(link) = self.link.as_mut() else {
            return Err(Error::unavailable(format!("{} isn't connected", self.name)));
        };
        if let Err(e) = link.send(&mqtt::publish(topic, body.to_string().as_bytes())) {
            let text = e.to_string();
            self.lost(&text);
            bail!("{} didn't take the command: {text}", self.name);
        }
        Ok(())
    }

    /// Carry out a vacuum action.
    fn act(&mut self, service: &str, data: &Value, eid: &str) -> Result<()> {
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
        if self.link.is_none() {
            return Err(Error::unavailable(format!("{} isn't connected", self.name)));
        }
        let phase = self.phase().to_string();
        match service {
            "start" => self.command(if phase == "pause" { "resume" } else { "start" }, json!({})),
            "pause" => self.command("pause", json!({})),
            "stop" => self.command("stop", json!({})),
            "locate" => self.command("find", json!({})),
            "return_to_base" => {
                // A cleaning robot has to stop its mission before it will dock.
                if matches!(phase.as_str(), "run" | "new" | "resume" | "spot") {
                    self.command("pause", json!({}))?;
                    self.dock_at = Some(now() + DOCK_AFTER_PAUSE_MS);
                    Ok(())
                } else {
                    self.command("dock", json!({}))
                }
            }
            "set_fan_speed" => {
                if self.suction().is_none() {
                    return Err(Error::unsupported(format!("{} doesn't report a suction setting", self.name)));
                }
                let want = data.get("fan_speed").and_then(Value::as_str).unwrap_or("");
                let (_, boost, high) = codes::SUCTION
                    .iter()
                    .find(|(n, _, _)| *n == want)
                    .ok_or_else(|| Error::invalid("Choose an advertised vacuum fan speed"))?;
                // The robot reads the pair together and ignores half of it.
                self.publish("delta", &json!({ "state": { "carpetBoost": boost, "vacHigh": high } }))
            }
            "clean_segments" => {
                let extra = self.rooms_command(data, eid)?;
                self.command("start", extra)
            }
            _ => Err(Error::unsupported(format!("Roomba robots don't support vacuum.{service}"))),
        }
    }

    /// The `start` parameters for a room-cleaning call, checked against the room list it was
    /// made for.
    fn rooms_command(&self, data: &serde_json::Map<String, Value>, eid: &str) -> Result<Value> {
        let map = json!(room_names(&self.rooms));
        if self.rooms.is_empty() || data.get("expected_segments_by_entity").and_then(|v| v.get(eid)) != Some(&map) {
            return Err(Error::invalid("The vacuum map changed; review room assignments before cleaning"));
        }
        let ids = data
            .get("segments_by_entity")
            .and_then(|v| v.get(eid))
            .and_then(Value::as_array)
            .filter(|ids| !ids.is_empty() && ids.len() <= 64)
            .ok_or_else(|| Error::invalid("Choose vacuum segments"))?;
        let mut chosen: Vec<&Room> = vec![];
        let mut seen = BTreeSet::new();
        for v in ids {
            let room = v
                .as_str()
                .filter(|id| seen.insert(*id))
                .and_then(|id| self.rooms.get(id))
                .ok_or_else(|| Error::invalid("Unknown or duplicate vacuum segment; nothing was sent"))?;
            chosen.push(room);
        }
        let pmap = chosen[0].pmap.clone();
        if chosen.iter().any(|r| r.pmap != pmap) {
            return Err(Error::invalid("Choose rooms from one map at a time"));
        }
        let version = pmaps(&self.state).and_then(|m| m.get(&pmap).cloned()).filter(|v| !v.is_empty());
        let version = version.or_else(|| {
            let last = self.state.get("lastCommand")?;
            (last["pmap_id"].as_str() == Some(pmap.as_str()))
                .then(|| last["user_pmapv_id"].as_str().map(str::to_string))?
        });
        let Some(version) = version else {
            return Err(Error::invalid("The robot hasn't reported that map's version yet; try again in a minute"));
        };
        let regions: Vec<Value> = chosen.iter().map(|r| json!({ "region_id": r.region, "type": r.kind })).collect();
        Ok(json!({ "ordered": 1, "pmap_id": pmap, "regions": regions, "user_pmapv_id": version }))
    }
}

struct Roomba {
    cfg: Cfg,
    conn: Entity,
    robots: Vec<Robot>,
    /// Robots heard on the network, by BLID.
    found: BTreeMap<String, Heard>,
    /// Robots heard since this start, whose addresses may be reached.
    heard_now: BTreeSet<String>,
    /// Passwords the robots or the account gave, by BLID.
    passwords: BTreeMap<String, String>,
    account: Vec<cloud::Robot>,
    account_error: Option<String>,
    sock: Option<UdpSocket>,
    scan_at: u64,
    listen_until: u64,
    recloud_at: u64,
}

/// What's kept of the account between starts.
#[derive(Serialize, Deserialize)]
struct Account {
    binding: String,
    robots: Vec<(String, String, String, String)>,
}

impl Roomba {
    /// The BLID a settings entry names, or the one heard at its address.
    fn line_blid(&self, line: &Line) -> Option<String> {
        nonempty(&line.blid).filter(|b| valid_blid(b)).or_else(|| {
            let addr = nonempty(&line.address)?;
            self.found.values().find(|h| h.ip == addr).map(|h| h.blid.clone())
        })
    }

    fn password_for(&self, blid: &str) -> Option<String> {
        self.passwords
            .get(blid)
            .cloned()
            .or_else(|| self.account.iter().find(|r| r.blid == blid).map(|r| r.password.clone()))
    }

    /// Match the robots to the settings, the account and the network.
    fn sync_robots(&mut self) -> Result<()> {
        let mut want: Vec<Spec> = vec![];
        let add = |want: &mut Vec<Spec>, s: Spec| {
            if !want.iter().any(|w| w.blid == s.blid) {
                want.push(s);
            }
        };
        for line in &self.cfg.robots {
            let Some(blid) = self.line_blid(line) else { continue };
            let heard = self.found.get(&blid);
            let password = nonempty(&line.password).or_else(|| self.password_for(&blid));
            let Some(password) = password else { continue };
            add(
                &mut want,
                Spec {
                    name: nonempty(&line.name)
                        .or_else(|| heard.map(|h| h.name.clone()))
                        .unwrap_or_else(|| "Roomba".into()),
                    sku: heard.map(|h| h.sku.clone()).unwrap_or_default(),
                    firmware: heard.map(|h| h.firmware.clone()).unwrap_or_default(),
                    manual: nonempty(&line.address),
                    password,
                    blid,
                },
            );
        }
        for r in &self.account {
            let heard = self.found.get(&r.blid);
            add(
                &mut want,
                Spec {
                    blid: r.blid.clone(),
                    name: nonempty(&r.name)
                        .or_else(|| heard.map(|h| h.name.clone()))
                        .unwrap_or_else(|| "Roomba".into()),
                    sku: r.sku.clone(),
                    firmware: nonempty(&r.firmware).or_else(|| heard.map(|h| h.firmware.clone())).unwrap_or_default(),
                    password: self.passwords.get(&r.blid).cloned().unwrap_or_else(|| r.password.clone()),
                    manual: None,
                },
            );
        }
        for h in self.found.values() {
            let Some(password) = self.passwords.get(&h.blid).cloned() else { continue };
            add(
                &mut want,
                Spec {
                    blid: h.blid.clone(),
                    name: nonempty(&h.name).unwrap_or_else(|| "Roomba".into()),
                    sku: h.sku.clone(),
                    firmware: h.firmware.clone(),
                    password,
                    manual: None,
                },
            );
        }
        if want.len() > MAX_ROBOTS {
            warn!("only the first {MAX_ROBOTS} robots are used");
            want.truncate(MAX_ROBOTS);
        }
        let mut old = std::mem::take(&mut self.robots);
        for s in want {
            match old.iter().position(|r| r.blid == s.blid) {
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

    /// Robots that are known but have no password yet: (name, address, BLID if known).
    fn waiting(&self) -> Vec<(String, Option<String>, Option<String>)> {
        let mut out = vec![];
        for line in &self.cfg.robots {
            let blid = self.line_blid(line);
            if blid.as_ref().is_some_and(|b| self.robots.iter().any(|r| r.blid == *b)) {
                continue;
            }
            let addr =
                nonempty(&line.address).or_else(|| blid.as_ref().and_then(|b| self.found.get(b)).map(|h| h.ip.clone()));
            out.push((nonempty(&line.name).unwrap_or_else(|| "Roomba".into()), addr, blid));
        }
        for h in self.found.values() {
            if self.robots.iter().any(|r| r.blid == h.blid)
                || out.iter().any(|w| w.2.as_deref() == Some(h.blid.as_str()))
            {
                continue;
            }
            let name = nonempty(&h.name).unwrap_or_else(|| format!("Roomba {}", h.blid));
            out.push((name, Some(h.ip.clone()), Some(h.blid.clone())));
        }
        out
    }

    fn save_found(&self) {
        if let Err(e) = storage::set_json("found", &self.found) {
            warn!("couldn't save where the robots are: {e}");
        }
    }

    fn take_heard(&mut self, h: Heard) -> bool {
        self.heard_now.insert(h.blid.clone());
        if self.found.get(&h.blid) == Some(&h) {
            return false;
        }
        info!("heard {} ({}) at {}", if h.name.is_empty() { "a robot" } else { &h.name }, h.blid, h.ip);
        if let Some(r) = self.robots.iter_mut().find(|r| r.blid == h.blid && r.manual.is_none()) {
            if r.link.as_ref().is_some_and(|l| l.host != h.ip) {
                r.lost("it moved to another address");
            }
            r.retry_at = 0;
        }
        self.found.insert(h.blid.clone(), h);
        while self.found.len() > 32 {
            let k = self.found.keys().next().cloned().unwrap();
            self.found.remove(&k);
        }
        true
    }

    /// Ask the network who's there, and listen for the answers.
    fn listen(&mut self, t: u64) -> Result<()> {
        let Some(sock) = &self.sock else { return Ok(()) };
        if t >= self.scan_at {
            let wanted = self.robots.is_empty()
                || !self.waiting().is_empty()
                || self.robots.iter().any(|r| r.link.is_none() && r.manual.is_none());
            self.scan_at = t + if wanted { SCAN_WANTED_MS } else { SCAN_IDLE_MS };
            if self.cfg.discover {
                match sock.broadcast(DISCOVERY_PORT, DISCOVERY) {
                    Ok(()) => self.listen_until = t + LISTEN_MS,
                    Err(e) => debug!("couldn't look for robots: {e}"),
                }
            }
            // Robots entered by address answer even across subnets.
            for line in &self.cfg.robots {
                if let Some(a) = nonempty(&line.address) {
                    let _ = sock.send_to(&a, DISCOVERY_PORT, DISCOVERY);
                }
            }
            self.listen_until = self.listen_until.max(t + LISTEN_MS);
        }
        if t > self.listen_until {
            return Ok(());
        }
        let mut got = vec![];
        for _ in 0..32 {
            match sock.receive(2048, Duration::ZERO) {
                Ok(Some(d)) => got.extend(heard(&d.data)),
                _ => break,
            }
        }
        let mut changed = false;
        for h in got {
            changed |= self.take_heard(h);
        }
        if changed {
            self.save_found();
            self.sync_robots()?;
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        let t = now();
        self.listen(t)?;
        let mut refused = false;
        for i in 0..self.robots.len() {
            let host = {
                let r = &self.robots[i];
                r.manual.clone().or_else(|| {
                    self.found.get(&r.blid).filter(|_| self.heard_now.contains(&r.blid)).map(|h| h.ip.clone())
                })
            };
            let discover = self.sock.is_some();
            let r = &mut self.robots[i];
            if r.link.is_none() {
                if t < r.retry_at {
                    refused |= r.refused;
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
                        info!("{} connected", r.name);
                        r.fails = 0;
                        r.problem = None;
                    }
                    Err(e) => {
                        if r.fails == 0 {
                            warn!("can't use {} at {host}: {e}", r.name);
                        }
                        r.lost(&e);
                        refused |= r.refused;
                        continue;
                    }
                }
            }
            if r.drain() {
                r.show()?;
            }
            if let Some(at) = r.dock_at
                && t >= at
            {
                r.dock_at = None;
                if let Err(e) = r.command("dock", json!({})) {
                    warn!("couldn't send {} home: {e}", r.name);
                }
            }
            r.keepalive();
        }
        // A refused password may be a new one: the account knows.
        if refused && self.cfg.has_cloud() && t >= self.recloud_at {
            self.recloud_at = t + RECLOUD_MS;
            let _ = self.read_account();
        }
        self.present()
    }

    fn read_account(&mut self) -> Result<Option<Value>> {
        let r = cloud::fetch(&self.cfg.email(), &self.cfg.cloud_password, &self.cfg.country());
        let robots = match r {
            Ok(r) => r,
            Err(e) => {
                warn!("iRobot account: {e}");
                self.account_error = Some(e.to_string());
                return Err(e);
            }
        };
        info!("the iRobot account lists {} robot{}", robots.len(), if robots.len() == 1 { "" } else { "s" });
        self.account_error = None;
        for r in &robots {
            self.passwords.remove(&r.blid);
        }
        storage::set_json("passwords", &self.passwords)?;
        let kept = Account {
            binding: self.cfg.binding(),
            robots: robots
                .iter()
                .map(|r| (r.blid.clone(), r.password.clone(), r.name.clone(), r.sku.clone()))
                .collect(),
        };
        storage::set_json("account", &kept)?;
        let names: Vec<String> = robots.iter().map(|r| r.name.clone()).collect();
        self.account = robots;
        self.sync_robots()?;
        self.present()?;
        Ok(Some(json!({ "robots": names })))
    }

    /// Ask every robot that has no password yet for it.
    fn get_password(&mut self) -> Result<Option<Value>> {
        if self.cfg.discover
            && self.waiting().iter().all(|w| w.1.is_none())
            && let Some(sock) = &self.sock
        {
            let _ = sock.broadcast(DISCOVERY_PORT, DISCOVERY);
            let got: Vec<Heard> =
                sock.collect(Duration::from_secs(3), 2048).iter().filter_map(|d| heard(&d.data)).collect();
            let mut changed = false;
            for h in got {
                changed |= self.take_heard(h);
            }
            if changed {
                self.save_found();
            }
        }
        let waiting = self.waiting();
        if waiting.is_empty() {
            return if self.robots.is_empty() {
                Err(Error::needs_setup(
                    "No robot was found on the network. Add it under Robots with its address, then try again",
                ))
            } else {
                Ok(Some(json!({ "message": "Every robot already has its password" })))
            };
        }
        let mut got = vec![];
        let mut idle = vec![];
        let mut cloud_only = vec![];
        let mut failed = vec![];
        for (name, addr, blid) in waiting {
            let Some(addr) = addr else {
                failed.push(format!("{name}: enter its address"));
                continue;
            };
            // The password answer doesn't say whose it is: the robot's discovery answer does.
            let blid = match blid {
                Some(b) => b,
                None => match self.sock.as_ref().and_then(|s| {
                    s.request(&addr, DISCOVERY_PORT, DISCOVERY, 2048, Duration::from_secs(2)).ok().flatten()
                }) {
                    Some(d) => match heard(&d.data) {
                        Some(h) => {
                            let b = h.blid.clone();
                            self.take_heard(h);
                            b
                        }
                        None => {
                            failed.push(format!("{name}: what answered at {addr} isn't a Roomba"));
                            continue;
                        }
                    },
                    None => {
                        failed.push(format!("{name}: no robot answered at {addr}"));
                        continue;
                    }
                },
            };
            match ask_password(&addr) {
                Ok(Answer::Password(p)) => {
                    info!("{name} gave its password");
                    self.passwords.insert(blid, p);
                    got.push(name);
                }
                Ok(Answer::CloudOnly) => cloud_only.push(name),
                Ok(Answer::Nothing) => idle.push(name),
                Err(e) => failed.push(format!("{name}: {e}")),
            }
        }
        self.save_found();
        storage::set_json("passwords", &self.passwords)?;
        self.sync_robots()?;
        self.present()?;
        if got.is_empty() {
            let mut why = vec![];
            if !idle.is_empty() {
                why.push(format!(
                    "{} didn't give a password: put it on its dock, hold its Home button until it plays a tone (about 2 seconds), and try again within 2 minutes",
                    idle.join(", ")
                ));
            }
            if !cloud_only.is_empty() {
                why.push(format!(
                    "{} only gives its password through the iRobot account: enter the account in Settings",
                    cloud_only.join(", ")
                ));
            }
            why.extend(failed);
            return Err(Error::msg(why.join(". ")));
        }
        Ok(Some(json!({ "got": got, "not_in_pairing_mode": idle, "cloud_only": cloud_only, "failed": failed })))
    }

    fn present(&mut self) -> Result<()> {
        let mut notes: Vec<String> = vec![];
        if let Some(e) = &self.account_error {
            notes.push(format!("iRobot account: {e}"));
        }
        let waiting = self.waiting();
        if !waiting.is_empty() {
            let names: Vec<String> = waiting
                .iter()
                .map(|(n, a, _)| match a {
                    Some(a) => format!("{n} at {a}"),
                    None => n.clone(),
                })
                .collect();
            notes.push(format!(
                "Waiting for a password: {}. Hold the robot's Home button until it plays a tone, then choose Get password",
                names.join(", ")
            ));
        }
        if self.robots.is_empty() {
            let mut text = String::from(
                "Hold the robot's Home button until it plays a tone, then choose Get password; or enter your iRobot account; or add the robot with its BLID and password.",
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
                "There are no robots with a password yet: choose Get password while holding Home, or enter your iRobot account",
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

impl Plugin for Roomba {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        for (name, description) in [
            ("get_password", "Ask robots in pairing mode (Home button held) for their local passwords."),
            ("read_account", "Read the robots and their local passwords from the iRobot account."),
            ("test_connection", "Connect to every robot now."),
        ] {
            ServiceDef::new("roomba", name).description(description).register()?;
        }
        let conn = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
            "needs_setup",
            json!({}),
        )?;
        let binding = cfg.binding();
        let account: Vec<cloud::Robot> = storage::get_json::<Account>("account")?
            .filter(|a| a.binding == binding)
            .map(|a| {
                a.robots
                    .into_iter()
                    .map(|(blid, password, name, sku)| cloud::Robot {
                        blid,
                        password,
                        name,
                        sku,
                        firmware: String::new(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let fresh_account =
            cfg.has_cloud() && storage::get_json::<Account>("account")?.is_none_or(|a| a.binding != binding);
        let sock = if cfg.discover || cfg.robots.iter().any(|l| !l.address.trim().is_empty()) {
            match UdpSocket::open() {
                Ok(s) => Some(s),
                Err(e) => {
                    warn!("can't look for robots on the network: {e}");
                    None
                }
            }
        } else {
            None
        };
        let mut me = Roomba {
            cfg,
            conn,
            robots: vec![],
            found: storage::get_json("found")?.unwrap_or_default(),
            heard_now: BTreeSet::new(),
            passwords: storage::get_json("passwords")?.unwrap_or_default(),
            account,
            account_error: None,
            sock,
            scan_at: 0,
            listen_until: 0,
            recloud_at: 0,
        };
        me.sync_robots()?;
        // A newly entered account is read by itself.
        if fresh_account {
            let _ = me.read_account();
        }
        timers::every("tick", Duration::from_secs(1))?;
        me.present()?;
        Ok(me)
    }

    fn on_timer(&mut self, _: &str) -> Result<()> {
        self.tick()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain == "roomba" {
            let r = match call.service.as_str() {
                "get_password" => self.get_password(),
                "read_account" => {
                    if !self.cfg.has_cloud() {
                        return Err(Error::needs_setup(
                            "Enter the iRobot account's email and password in Settings and save",
                        ));
                    }
                    self.read_account()
                }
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
                    .ok_or_else(|| Error::not_found(format!("{eid} isn't a Roomba")))?;
                r.act(&call.service, &call.data, eid)?;
            }
            self.present()?;
            return Ok(None);
        }
        Err(call.unsupported())
    }
}

export_plugin!(Roomba);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_discovery_answers() {
        let a = br#"{"ver":"3","hostname":"Roomba-3115C80093210970","robotname":"Rosie","ip":"192.168.1.40","mac":"aa:bb:cc:dd:ee:ff","sw":"v2.4.16-126","sku":"R980020","nc":0,"proto":"mqtt","cap":{"pose":1}}"#;
        let h = heard(a).unwrap();
        assert_eq!(h.blid, "3115C80093210970");
        assert_eq!(h.ip, "192.168.1.40");
        assert_eq!(h.name, "Rosie");
        assert_eq!(h.sku, "R980020");
        assert!(heard(DISCOVERY).is_none(), "our own broadcast");
        assert!(heard(br#"{"hostname":"Printer-1","ip":"192.168.1.9"}"#).is_none());
        assert!(heard(br#"{"hostname":"iRobot-AB12","ip":"not an ip"}"#).is_none());
        assert!(heard(br#"{"hostname":"iRobot-AB 12","ip":"192.168.1.9"}"#).is_none());
        assert_eq!(heard(br#"{"hostname":"iRobot-AB12","ip":"192.168.1.9"}"#).unwrap().blid, "AB12");
    }

    #[test]
    fn reads_password_answers() {
        let mut a = vec![0xf0, 0x23, 0xef, 0xcc, 0x3b, 0x29, 0x00];
        a.extend(b":1:1486937829:gOizXUYxxGq4WTYv");
        a.extend([0u8; 4]);
        a[1] = (a.len() - 2) as u8;
        assert_eq!(password_answer(&a), Answer::Password(":1:1486937829:gOizXUYxxGq4WTYv".into()));
        assert_eq!(password_answer(&CLOUD_ONLY), Answer::CloudOnly);
        assert_eq!(password_answer(&[]), Answer::Nothing);
        assert_eq!(password_answer(&[0xf0, 0x05, 0xef, 0xcc, 0x3b, 0x29, 0x00]), Answer::Nothing);
    }

    #[test]
    fn merges_shadow_updates() {
        let mut s = serde_json::Map::new();
        merge(
            &mut s,
            json!({"cleanMissionStatus": {"phase": "charge", "error": 0}, "batPct": 90}).as_object().unwrap(),
        );
        merge(&mut s, json!({"cleanMissionStatus": {"phase": "run"}}).as_object().unwrap());
        assert_eq!(s["cleanMissionStatus"], json!({"phase": "run", "error": 0}));
        assert_eq!(s["batPct"], 90);
    }

    #[test]
    fn learns_rooms_from_commands() {
        let mut rooms = BTreeMap::new();
        let cmd = json!({"command": "start", "pmap_id": "P1", "regions": [{"region_id": "3", "type": "rid"}, {"region_id": 7, "type": "rid"}], "user_pmapv_id": "V1"});
        assert!(learn(&mut rooms, &cmd));
        assert!(!learn(&mut rooms, &cmd), "nothing new");
        assert_eq!(room_names(&rooms), BTreeMap::from([("1".into(), "Room 3".into()), ("2".into(), "Room 7".into())]));
        let other = json!({"pmap_id": "P2", "regions": [{"region_id": "1", "type": "zid"}]});
        assert!(learn(&mut rooms, &other));
        assert_eq!(room_names(&rooms)["3"], "Zone 1 (map 2)");
        assert_eq!(room_names(&rooms)["1"], "Room 3 (map 1)");
        assert!(!learn(&mut rooms, &json!({"command": "start"})));
    }
}
