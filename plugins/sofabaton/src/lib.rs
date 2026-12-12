//! SofaBaton X2 hubs over MQTT: the hub's own Home Assistant link, which talks to an MQTT
//! broker on your network.
//!
//! Topics are `activity/<hub MAC>/...` (lowercase hex, no separators). The plugin publishes
//! `list_request` (`{"data":"activity_list"}`), `keys_request`, `macro_keys_request` and
//! `favorites_keys_request` (`{"data":{"activity_id":101}}`), and the hub answers on `list`,
//! `keys_list`, `macro_keys_list` and `favorites_keys_list`, one request at a time.
//! Activities start and stop with `activity_control_down`
//! (`{"data":{"activity_id":101,"state":"on"}}`; id 255 with `off` stops everything), and the
//! hub reports changes, including ones made on the remote, on `activity_control_up`. Keys are
//! sent with `keys_control`, `macro_keys_control` and `favorites_keys_control`.
//!
//! This follows the community's reading of the protocol (there's no published spec), and
//! accepts the activity id at the top of an answer or inside `data`.

// Shared codec includes packet types and writers this QoS 0 client does not use.
#[allow(dead_code)]
#[path = "../../mqtt/src/proto.rs"]
mod proto;

use proto::Packet;
use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, Trust, tls};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::{BTreeMap, VecDeque};

const KEEPALIVE: u16 = 60;
const IO: Duration = Duration::from_secs(5);
/// The hub answers one request at a time; this long without an answer is a miss.
const ANSWER_MS: u64 = 15_000;
/// How often to ask each hub for its activities, which is also how it's known to be there.
const CHECK_MS: u64 = 300_000;
/// Missed answers in a row before a hub shows as unavailable.
const MISSES: u32 = 2;
/// "Every activity" in `activity_control_*`.
const ALL: i64 = 255;
/// The remote's hard keys and their ids.
pub const KEYS: &[(&str, i64)] = &[
    ("up", 174),
    ("down", 178),
    ("left", 175),
    ("right", 177),
    ("ok", 176),
    ("back", 179),
    ("home", 180),
    ("menu", 181),
    ("volume_up", 182),
    ("volume_down", 185),
    ("mute", 184),
    ("channel_up", 183),
    ("channel_down", 186),
    ("guide", 157),
    ("dvr", 155),
    ("exit", 154),
    ("play", 156),
    ("pause", 188),
    ("rewind", 187),
    ("fast_forward", 189),
    ("red", 190),
    ("green", 191),
    ("yellow", 192),
    ("blue", 193),
    ("a", 153),
    ("b", 152),
    ("c", 151),
];

/// Runewatt's built-in broker, reached in memory.
fn runewatt() -> String {
    "runewatt".into()
}

#[derive(Deserialize)]
struct Cfg {
    #[serde(default = "runewatt")]
    broker: String,
    #[serde(default)]
    tls: bool,
    ca_pem: Option<String>,
    username: Option<String>,
    password: Option<String>,
    /// Hub MACs; hubs heard on the broker are added too.
    #[serde(default)]
    hubs: Vec<String>,
    #[serde(default = "default_client")]
    client_id: String,
}
fn default_client() -> String {
    "runewatt-sofabaton".into()
}

/// `AA:BB:CC:DD:EE:FF` → `aabbccddeeff`; None if it isn't 12 hex digits.
pub fn mac(s: &str) -> Option<String> {
    let m: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_ascii_lowercase();
    (m.len() == 12 && s.chars().all(|c| c.is_ascii_hexdigit() || ":-. ".contains(c))).then_some(m)
}

/// A key name or number → its id.
pub fn key_id(k: &str) -> Option<i64> {
    let norm = k.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    KEYS.iter().find(|(n, _)| *n == norm).map(|(_, id)| *id).or_else(|| norm.parse().ok())
}

/// The activity id of an answer: at the top, or inside `data`.
fn activity_of(v: &Value) -> Option<i64> {
    v["activity_id"].as_i64().or_else(|| v["data"]["activity_id"].as_i64())
}

/// The entries of an answer: `data` as a list, or `data.data`, `data.keys` ...
fn entries(v: &Value) -> Vec<Value> {
    for c in [&v["data"], &v["data"]["data"], &v["data"]["keys"], &v["keys"]] {
        if let Some(a) = c.as_array() {
            return a.clone();
        }
    }
    vec![]
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ask {
    List,
    Keys,
    Macros,
    Favorites,
}

impl Ask {
    fn request(self) -> &'static str {
        match self {
            Ask::List => "list_request",
            Ask::Keys => "keys_request",
            Ask::Macros => "macro_keys_request",
            Ask::Favorites => "favorites_keys_request",
        }
    }
    fn answer(topic_end: &str) -> Option<Ask> {
        Some(match topic_end {
            "list" => Ask::List,
            "keys_list" => Ask::Keys,
            "macro_keys_list" => Ask::Macros,
            "favorites_keys_list" => Ask::Favorites,
            _ => return None,
        })
    }
}

struct Pending {
    hub: String,
    ask: Ask,
    activity: Option<i64>,
    sent: u64,
}

/// A macro or favorite: a button.
struct Shortcut {
    key: i64,
    /// For favorites: the device the key belongs to.
    device: Option<i64>,
    entity: Entity,
}

struct Activity {
    name: String,
    on: bool,
    switch: Entity,
    keys: Vec<i64>,
    shortcuts: BTreeMap<String, Shortcut>,
}

struct Hub {
    mac: String,
    name: String,
    info: DeviceInfo,
    select: Entity,
    activities: BTreeMap<i64, Activity>,
    online: bool,
    misses: u32,
    last_check: u64,
}

impl Hub {
    fn current(&self) -> Option<i64> {
        self.activities.iter().find(|(_, a)| a.on).map(|(id, _)| *id)
    }

    fn show(&mut self) -> Result<()> {
        if !self.online {
            self.select.unavailable()?;
            for a in self.activities.values_mut() {
                a.switch.unavailable()?;
                for s in a.shortcuts.values_mut() {
                    s.entity.unavailable()?;
                }
            }
            return Ok(());
        }
        let mut options = vec!["Off".to_string()];
        options.extend(self.activities.values().map(|a| a.name.clone()));
        let current = self.current().and_then(|id| self.activities.get(&id)).map(|a| a.name.clone());
        let attrs = json!({ "options": options, "hub_mac": self.mac });
        self.select.set(current.as_deref().unwrap_or("Off"), attrs)?;
        for (id, a) in &mut self.activities {
            a.switch.set(if a.on { "on" } else { "off" }, json!({ "activity_id": id }))?;
            for s in a.shortcuts.values_mut() {
                s.entity.set("unknown", json!({ "activity_id": id, "key_id": s.key }))?;
            }
        }
        Ok(())
    }
}

struct Conn {
    conn: TcpConn,
    buf: Vec<u8>,
    next_id: u16,
}

struct SofaBaton {
    cfg: Cfg,
    conn: Option<Conn>,
    hubs: BTreeMap<String, Hub>,
    queue: VecDeque<Pending>,
    pending: Option<Pending>,
    last_ping: u64,
    retry_at: u64,
}

impl SofaBaton {
    fn open(&mut self) -> Result<()> {
        let (port, conn) = if self.cfg.tls {
            let trust = match &self.cfg.ca_pem {
                Some(ca) => Trust::CaPem(ca.clone()),
                None => Trust::TrustOnFirstUse,
            };
            let mut opts = tls(trust);
            if self.cfg.broker.parse::<std::net::IpAddr>().is_ok() {
                opts = opts.no_hostname();
            }
            (8883, TcpConn::connect_tls(&self.cfg.broker, 8883, opts, IO)?)
        } else {
            (1883, TcpConn::connect(&self.cfg.broker, 1883, IO)?)
        };
        conn.write(&proto::connect(
            &self.cfg.client_id,
            self.cfg.username.as_deref(),
            self.cfg.password.as_deref(),
            KEEPALIVE,
            None,
        ))?;
        let mut c = Conn { conn, buf: vec![], next_id: 1 };
        loop {
            match proto::parse(&mut c.buf)? {
                Some(Packet::ConnAck { code: 0 }) => break,
                Some(Packet::ConnAck { code }) => bail!("broker refused the connection: {}", proto::connack_text(code)),
                Some(_) => {}
                None => {
                    let chunk = c.conn.read(4096, IO)?;
                    if chunk.is_empty() {
                        bail!("broker sent no CONNACK");
                    }
                    c.buf.extend(chunk);
                }
            }
        }
        info!("connected to MQTT broker {}:{port}", self.cfg.broker);
        let topics: Vec<(String, u8)> =
            ["list", "activity_control_up", "keys_list", "macro_keys_list", "favorites_keys_list"]
                .iter()
                .map(|t| (format!("activity/+/{t}"), 0))
                .collect();
        c.conn.write(&proto::subscribe(c.next_id, &topics))?;
        c.next_id += 1;
        self.conn = Some(c);
        self.last_ping = timers::now_ms();
        self.pending = None;
        self.queue.clear();
        let macs: Vec<String> = self.hubs.keys().cloned().collect();
        for m in macs {
            self.ask(&m, Ask::List, None);
        }
        self.next()
    }

    fn publish(&mut self, topic: &str, payload: &Value) -> Result<()> {
        let c = self.conn.as_mut().ok_or_else(|| Error::unavailable("not connected to the MQTT broker"))?;
        debug!("→ {topic} {payload}");
        c.conn.write(&proto::publish(topic, payload.to_string().as_bytes(), false))
    }

    fn ask(&mut self, hub: &str, ask: Ask, activity: Option<i64>) {
        let dup = |p: &Pending| p.hub == hub && p.ask == ask && p.activity == activity;
        if self.queue.iter().any(dup) || self.pending.as_ref().is_some_and(dup) {
            return;
        }
        self.queue.push_back(Pending { hub: hub.to_string(), ask, activity, sent: 0 });
    }

    /// Send the next request if none is waiting for its answer.
    fn next(&mut self) -> Result<()> {
        if self.pending.is_some() || self.conn.is_none() {
            return Ok(());
        }
        let Some(mut p) = self.queue.pop_front() else { return Ok(()) };
        let body = match p.activity {
            Some(a) => json!({ "data": { "activity_id": a } }),
            None => json!({ "data": "activity_list" }),
        };
        self.publish(&format!("activity/{}/{}", p.hub, p.ask.request()), &body)?;
        p.sent = timers::now_ms();
        self.pending = Some(p);
        Ok(())
    }

    fn add_hub(&mut self, m: &str) -> Result<()> {
        if self.hubs.contains_key(m) {
            return Ok(());
        }
        let name = if self.hubs.is_empty() {
            "SofaBaton X2".to_string()
        } else {
            format!("SofaBaton X2 {}", self.hubs.len() + 1)
        };
        let info = DeviceInfo::new(format!("sofabaton:{m}"), &name).manufacturer("SofaBaton").model("X2").connection(
            "mac",
            m.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join(":"),
        );
        let select = Entity::register(
            EntityDescription::new("select", format!("sofabaton-{m}-activity"))
                .name(format!("{name} Activity"))
                .device(&info)
                .icon("mdi:remote-tv"),
            "unknown",
            json!({ "options": ["Off"] }),
        )?;
        info!("{name} ({m})");
        self.hubs.insert(
            m.to_string(),
            Hub {
                mac: m.to_string(),
                name,
                info,
                select,
                activities: BTreeMap::new(),
                online: true,
                misses: 0,
                last_check: timers::now_ms(),
            },
        );
        self.ask(m, Ask::List, None);
        Ok(())
    }

    fn on_message(&mut self, topic: &str, payload: &str) -> Result<()> {
        let parts: Vec<&str> = topic.split('/').collect();
        let [_, raw, end] = parts[..] else { return Ok(()) };
        let Some(m) = mac(raw) else { return Ok(()) };
        let Ok(v) = runewatt_plugin_sdk::serde_json::from_str::<Value>(payload) else {
            debug!("{topic}: not JSON");
            return Ok(());
        };
        self.add_hub(&m)?;
        let answered = Ask::answer(end);
        // The answer to what's waiting, whose activity id it may leave out.
        let waiting = match (&self.pending, answered) {
            (Some(p), Some(a)) if p.hub == m && p.ask == a => self.pending.take(),
            _ => None,
        };
        let hub = self.hubs.get_mut(&m).expect("added");
        let was_offline = !hub.online;
        hub.online = true;
        hub.misses = 0;
        if was_offline {
            info!("{} is back", hub.name);
        }
        let mut asks = vec![];
        match (end, answered) {
            ("activity_control_up", _) => {
                let (Some(id), Some(state)) = (activity_of(&v), v["state"].as_str().or(v["data"]["state"].as_str()))
                else {
                    return Ok(());
                };
                let on = state == "on";
                for (aid, a) in &mut hub.activities {
                    if id == ALL {
                        a.on = false;
                    } else if *aid == id {
                        a.on = on;
                    } else if on {
                        a.on = false;
                    }
                }
            }
            (_, Some(Ask::List)) => {
                for e in entries(&v) {
                    let Some(id) = e["activity_id"].as_i64() else { continue };
                    let name = e["activity_name"].as_str().or(e["name"].as_str()).unwrap_or("Activity").to_string();
                    let on = e["state"] == "on";
                    match hub.activities.get_mut(&id) {
                        Some(a) => a.on = on,
                        None => {
                            let switch = Entity::register(
                                EntityDescription::new("switch", format!("sofabaton-{m}-{id}"))
                                    .name(&name)
                                    .device(&hub.info)
                                    .icon("mdi:television-play"),
                                "unknown",
                                json!({}),
                            )?;
                            hub.activities
                                .insert(id, Activity { name, on, switch, keys: vec![], shortcuts: BTreeMap::new() });
                            asks.extend([(Ask::Keys, id), (Ask::Macros, id), (Ask::Favorites, id)]);
                        }
                    }
                }
            }
            (_, Some(kind)) => {
                let Some(id) = activity_of(&v).or(waiting.as_ref().and_then(|p| p.activity)) else {
                    debug!("{topic}: no activity id");
                    return Ok(());
                };
                let Some(a) = hub.activities.get_mut(&id) else { return Ok(()) };
                let list = entries(&v);
                if kind == Ask::Keys {
                    a.keys = list.iter().filter_map(|k| k["key_id"].as_i64()).collect();
                } else {
                    let tag = if kind == Ask::Macros { "macro" } else { "favorite" };
                    for k in list {
                        let Some(key) = k["key_id"].as_i64() else { continue };
                        let label = k["key_name"].as_str().or(k["name"].as_str()).unwrap_or("Key").to_string();
                        let slot = format!("{tag}-{key}");
                        if a.shortcuts.contains_key(&slot) {
                            continue;
                        }
                        let entity = Entity::register(
                            EntityDescription::new("button", format!("sofabaton-{m}-{id}-{slot}"))
                                .name(format!("{} {label}", a.name))
                                .device(&hub.info)
                                .icon(if tag == "macro" { "mdi:script-text-play" } else { "mdi:star" }),
                            "unknown",
                            json!({}),
                        )?;
                        let device = if tag == "favorite" { k["device_id"].as_i64() } else { None };
                        a.shortcuts.insert(slot, Shortcut { key, device, entity });
                    }
                }
            }
            _ => return Ok(()),
        }
        hub.show()?;
        for (ask, id) in asks {
            self.ask(&m, ask, Some(id));
        }
        self.next()
    }

    /// Read and handle what the broker sent, again while answers keep coming (each answer can
    /// send the next queued request).
    fn drain(&mut self) -> Result<()> {
        for _ in 0..64 {
            if self.drain_once()? == 0 {
                break;
            }
        }
        Ok(())
    }

    fn drain_once(&mut self) -> Result<usize> {
        let mut msgs = vec![];
        {
            let Some(c) = self.conn.as_mut() else { return Ok(0) };
            loop {
                let chunk = c.conn.read(64 * 1024, Duration::from_millis(0))?;
                if chunk.is_empty() {
                    break;
                }
                c.buf.extend(chunk);
            }
            while let Some(pk) = proto::parse(&mut c.buf)? {
                match pk {
                    // Retained hub state is handled like a live update.
                    Packet::Publish { topic, payload, qos, id, retained: _retained } => {
                        if qos == 1
                            && let Some(id) = id
                        {
                            c.conn.write(&proto::ack(0x40, id))?;
                        }
                        if qos > 1 {
                            bail!("broker delivered QoS 2 to a QoS 0 subscription");
                        }
                        msgs.push((topic, payload));
                    }
                    // The shared parser validates acknowledgments; no birth barrier here.
                    Packet::SubAck { id: _id, granted } => {
                        if granted.iter().any(|qos| *qos != 0) {
                            bail!("broker granted more than the requested QoS 0");
                        }
                    }
                    Packet::UnsubAck { id: _id } => {}
                    _ => {}
                }
            }
        }
        let n = msgs.len();
        for (topic, payload) in msgs {
            self.on_message(&topic, &String::from_utf8_lossy(&payload))?;
        }
        Ok(n)
    }

    fn on_disconnect(&mut self, e: &Error) {
        warn!("lost the MQTT broker: {e}; reconnecting in 15 s");
        self.conn = None;
        for h in self.hubs.values_mut() {
            h.online = false;
            let _ = h.show();
        }
        self.retry_at = timers::now_ms() + 15_000;
    }

    /// Requests that went unanswered, and the periodic check of each hub.
    fn housekeeping(&mut self, now: u64) -> Result<()> {
        if let Some(p) = &self.pending
            && now.saturating_sub(p.sent) >= ANSWER_MS
        {
            let p = self.pending.take().expect("pending");
            if let Some(h) = self.hubs.get_mut(&p.hub) {
                h.misses += 1;
                if h.misses >= MISSES && h.online {
                    warn!("{} isn't answering on the MQTT broker; is its Home Assistant link on?", h.name);
                    h.online = false;
                    h.show()?;
                }
            }
            if p.ask != Ask::List {
                // A hub may simply not answer for an activity without such keys.
                debug!("no answer to {:?} for activity {:?}", p.ask, p.activity);
            }
        }
        let due: Vec<String> = self
            .hubs
            .values()
            .filter(|h| now.saturating_sub(h.last_check) >= CHECK_MS)
            .map(|h| h.mac.clone())
            .collect();
        for m in due {
            self.hubs.get_mut(&m).expect("hub").last_check = now;
            self.ask(&m, Ask::List, None);
        }
        self.next()
    }

    fn control(&mut self, m: &str, id: i64, on: bool) -> Result<()> {
        self.publish(
            &format!("activity/{m}/activity_control_down"),
            &json!({ "data": { "activity_id": id, "state": if on { "on" } else { "off" } } }),
        )
    }

    fn find(&self, eid: &str) -> Option<(String, Option<i64>, Option<String>)> {
        for (m, h) in &self.hubs {
            if h.select.id == eid {
                return Some((m.clone(), None, None));
            }
            for (aid, a) in &h.activities {
                if a.switch.id == eid {
                    return Some((m.clone(), Some(*aid), None));
                }
                for (slot, s) in &a.shortcuts {
                    if s.entity.id == eid {
                        return Some((m.clone(), Some(*aid), Some(slot.clone())));
                    }
                }
            }
        }
        None
    }
}

impl Plugin for SofaBaton {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if cfg.broker.trim().is_empty() {
            bail!("set the address of the MQTT broker your X2 is linked to, or runewatt for Runewatt's own");
        }
        let macs: Vec<String> = cfg
            .hubs
            .iter()
            .filter(|h| !h.trim().is_empty())
            .map(|h| mac(h).ok_or_else(|| Error::invalid(format!("\"{h}\" isn't a MAC address"))))
            .collect::<Result<_>>()?;
        ServiceDef::new("sofabaton", "send_key")
            .description("Press a key on the remote: up, down, left, right, ok, back, home, menu, volume_up, mute, play, pause ... or a key number.")
            .register()?;
        ServiceDef::new("sofabaton", "refresh")
            .description("Read the activities, macros and favorites from the hubs again.")
            .register()?;
        let mut me = SofaBaton {
            cfg,
            conn: None,
            hubs: BTreeMap::new(),
            queue: VecDeque::new(),
            pending: None,
            last_ping: 0,
            retry_at: 0,
        };
        for m in macs {
            me.add_hub(&m)?;
        }
        if me.hubs.is_empty() {
            info!("no hub MAC set: waiting to hear from a hub on the broker");
        }
        if let Err(e) = me.open() {
            me.on_disconnect(&e);
        }
        timers::every("poll", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        let now = timers::now_ms();
        if self.conn.is_none() {
            if now >= self.retry_at
                && let Err(e) = self.open()
            {
                self.on_disconnect(&e);
            }
            return Ok(());
        }
        if let Err(e) = self.drain() {
            self.on_disconnect(&e);
            return Ok(());
        }
        self.housekeeping(now)?;
        if now.saturating_sub(self.last_ping) >= (KEEPALIVE as u64 / 2) * 1000 {
            self.last_ping = now;
            if let Some(c) = self.conn.as_mut()
                && let Err(e) = c.conn.write(&proto::pingreq())
            {
                self.on_disconnect(&e);
            }
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("sofabaton", "refresh") {
            let macs: Vec<String> = self.hubs.keys().cloned().collect();
            for m in macs {
                self.ask(&m, Ask::List, None);
                let ids: Vec<i64> = self.hubs[&m].activities.keys().copied().collect();
                for id in ids {
                    self.ask(&m, Ask::Macros, Some(id));
                    self.ask(&m, Ask::Favorites, Some(id));
                }
            }
            self.next()?;
            return Ok(None);
        }
        for eid in &call.entity_ids {
            let Some((m, activity, slot)) = self.find(eid) else { continue };
            if !self.hubs[&m].online {
                return Err(Error::unavailable(format!("{} isn't answering", self.hubs[&m].name)));
            }
            match (call.domain.as_str(), call.service.as_str()) {
                ("switch", "turn_on" | "turn_off" | "toggle") if slot.is_none() && activity.is_some() => {
                    let id = activity.expect("activity");
                    let on = match call.service.as_str() {
                        "toggle" => !self.hubs[&m].activities[&id].on,
                        s => s == "turn_on",
                    };
                    self.control(&m, id, on)?;
                }
                ("select", "select_option") => {
                    let want = call.str("option").ok_or_else(|| Error::invalid("select_option needs `option`"))?;
                    if want.eq_ignore_ascii_case("off") {
                        self.control(&m, ALL, false)?;
                    } else {
                        let id = self.hubs[&m]
                            .activities
                            .iter()
                            .find(|(_, a)| a.name.eq_ignore_ascii_case(want))
                            .map(|(id, _)| *id)
                            .ok_or_else(|| Error::invalid(format!("no activity \"{want}\"")))?;
                        self.control(&m, id, true)?;
                    }
                }
                ("button", "press") if slot.is_some() => {
                    let (aid, slot) = (activity.expect("activity"), slot.expect("slot"));
                    let s = &self.hubs[&m].activities[&aid].shortcuts[&slot];
                    let (topic, body) = match s.device {
                        // The firmware wants the favorite's device id in `activity_id`.
                        Some(dev) => {
                            ("favorites_keys_control", json!({ "data": { "activity_id": dev, "key_id": s.key } }))
                        }
                        None => ("macro_keys_control", json!({ "data": { "activity_id": aid, "key_id": s.key } })),
                    };
                    self.publish(&format!("activity/{m}/{topic}"), &body)?;
                }
                ("sofabaton", "send_key") => {
                    let k = call.str("key").ok_or_else(|| Error::invalid("send_key needs `key`"))?;
                    let key = key_id(k).ok_or_else(|| Error::invalid(format!("unknown key \"{k}\"")))?;
                    let hub = &self.hubs[&m];
                    let aid = match call.str("activity") {
                        Some(want) => hub
                            .activities
                            .iter()
                            .find(|(id, a)| a.name.eq_ignore_ascii_case(want) || id.to_string() == want)
                            .map(|(id, _)| *id)
                            .ok_or_else(|| Error::invalid(format!("no activity \"{want}\"")))?,
                        None => activity.or(hub.current()).ok_or_else(|| {
                            Error::invalid("no activity is on: start one, or say which with `activity`")
                        })?,
                    };
                    self.publish(
                        &format!("activity/{m}/keys_control"),
                        &json!({ "data": { "activity_id": aid, "key_id": key } }),
                    )?;
                }
                _ => return Err(call.unsupported()),
            }
            debug!("{eid} {}.{}", call.domain, call.service);
        }
        // Read what happened back right away.
        self.drain()?;
        Ok(None)
    }
}

export_plugin!(SofaBaton);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macs_keys_and_answers() {
        assert_eq!(mac("AA:BB:CC:00:11:2f").as_deref(), Some("aabbcc00112f"));
        assert_eq!(mac("aabbcc00112f").as_deref(), Some("aabbcc00112f"));
        assert_eq!(mac("not a mac"), None);
        assert_eq!(key_id("Volume Up"), Some(182));
        assert_eq!(key_id("ok"), Some(176));
        assert_eq!(key_id("42"), Some(42));
        assert_eq!(key_id("launch"), None);
        let a = json!({ "activity_id": 101, "data": [{ "key_id": 1 }] });
        assert_eq!((activity_of(&a), entries(&a).len()), (Some(101), 1));
        let b = json!({ "data": { "activity_id": 102, "keys": [{ "key_id": 1 }, { "key_id": 2 }] } });
        assert_eq!((activity_of(&b), entries(&b).len()), (Some(102), 2));
    }
}
