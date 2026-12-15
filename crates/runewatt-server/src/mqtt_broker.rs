//! The built-in MQTT broker (MQTT 3.1.1, and 3.1).
//!
//! Devices that talk MQTT (a SofaBaton X2 hub, Zigbee2MQTT, Z-Wave JS, ESPHome, Shelly,
//! Tasmota) connect to Runewatt's address on port 1883 with the user name and password from
//! Settings › Local network. Plugins reach it as `runewatt`, port 1883: the connection stays
//! inside the process ([`Internal`]), so they need no password and nothing about it is on the
//! network.
//!
//! The built-in radio programs each get their own user name and a password made up for them
//! ([`Broker::reserve`]), and their control topics are theirs alone: Z-Wave JS UI's API (whose
//! `driverFunction` runs code) and Zigbee2MQTT's bridge requests (extensions, backups with the
//! network key). Only that program's session, and Runewatt itself, publishes or hears them.
//! Plugins, devices and anonymous clients don't, whatever they subscribe to. Its status topics
//! (Zigbee2MQTT's `bridge/state` and device list, Z-Wave JS UI's client and driver status) are
//! its to publish: anyone may still hear them, but nobody else can forge them.
//!
//! Retained messages, wills, `+` and `#` wildcards, keepalive and QoS 0/1/2 delivery.
//! A session ends with its connection. QoS handshakes and waiting deliveries are bounded;
//! missing acknowledgments or a full reliable-delivery queue close that client. QoS 0
//! transport overflow drops messages. No unacknowledged traffic is replayed on reconnect.
//!
//! Before a device has said who it is (CONNECT, with the password), it gets little: a packet of
//! at most [`MAX_PREAUTH_PACKET`], [`CONNECT_WITHIN`] from when it connected whatever it sends,
//! and only [`MAX_PENDING`] such connections at once ([`MAX_PENDING_PER_IP`] from one address).
//! Otherwise anyone on the network could make the broker hold memory without the password
//! (v0.4 review).

use parking_lot::Mutex;
use runewatt_lan::{LanError, LocalService, Stream};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;

mod store;

/// The name plugins reach the broker by.
pub const LOCAL_NAME: &str = "runewatt";
/// The port plugins use for it, whatever port devices use.
pub const LOCAL_PORT: u16 = 1883;
/// File in the config folder holding the password made up on first start.
pub const PASSWORD_FILE: &str = "mqtt_password";
/// Largest packet accepted (Zigbee2MQTT's device list for a big network is a few MiB).
pub const MAX_PACKET: usize = 16 << 20;
/// Clients connected at once.
pub const MAX_CLIENTS: usize = 256;
/// Transport messages and queued/incomplete deliveries allowed per client.
pub const MAX_QUEUE: usize = 10_000;
/// Bytes waiting for one device before newer messages are dropped (one larger message still
/// goes when nothing else is waiting).
pub const MAX_QUEUED_BYTES: usize = 16 << 20;
/// Largest packet accepted before CONNECT.
pub const MAX_PREAUTH_PACKET: usize = 64 << 10;
/// Connections that haven't sent CONNECT yet, all together.
pub const MAX_PENDING: usize = 128;
/// Connections that haven't sent CONNECT yet, from one address.
pub const MAX_PENDING_PER_IP: usize = 16;
/// Subscriptions per client.
pub const MAX_SUBSCRIPTIONS: usize = 1_000;
/// Bytes of topic filters per client: every publication is matched against all of them, and a
/// filter can be 64 KiB long.
pub const MAX_SUBSCRIPTION_BYTES: usize = 256 << 10;
/// QoS handshakes in progress in either direction on one connection.
pub const MAX_INFLIGHT: usize = 128;
/// Stop a connection that accepts messages but never acknowledges them.
pub const ACK_WITHIN: Duration = Duration::from_secs(60);
/// Retained messages, all topics together.
pub const MAX_RETAINED_BYTES: usize = 64 << 20;
/// Bound map and database overhead for many tiny retained messages.
pub const MAX_RETAINED_MESSAGES: usize = 100_000;
/// A client must say who it is this soon after connecting.
pub const CONNECT_WITHIN: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MqttOptions {
    pub enabled: bool,
    pub port: u16,
    pub username: String,
    /// Empty until `start` fills it from [`PASSWORD_FILE`].
    pub password: String,
    /// Devices may connect without the user name and password.
    pub anonymous: bool,
}

impl Default for MqttOptions {
    fn default() -> Self {
        Self { enabled: true, port: 1883, username: "runewatt".into(), password: String::new(), anonymous: false }
    }
}

/// The password in `config_dir`, made up and saved there the first time.
pub fn password(config_dir: &Path) -> anyhow::Result<String> {
    let path = config_dir.join(PASSWORD_FILE);
    if let Ok(s) = std::fs::read_to_string(&path)
        && !s.trim().is_empty()
    {
        return Ok(s.trim().to_string());
    }
    use rand::Rng;
    const CHARS: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::thread_rng();
    let p: String = (0..20).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect();
    runewatt_api::auth::write_secret_file(&path, &format!("{p}\n"))?;
    Ok(p)
}

/// Where messages for one client go.
enum Sink {
    /// A device; the count is the bytes queued and not yet written.
    Tcp(tokio::sync::mpsc::Sender<Vec<u8>>, Arc<AtomicUsize>),
    /// A plugin; the count is the bytes queued and not yet read.
    Pipe(std::sync::mpsc::SyncSender<Vec<u8>>, Arc<AtomicUsize>),
}

impl Sink {
    /// False when the client is too far behind (or gone).
    fn send(&self, b: Vec<u8>) -> bool {
        let (queued, n) = match self {
            Sink::Tcp(_, q) | Sink::Pipe(_, q) => (q, b.len()),
        };
        // Past the cap, only the first message gets in (one large message still can).
        let before = queued.fetch_add(n, Ordering::Relaxed);
        let sent = before == 0 || before + n <= MAX_QUEUED_BYTES;
        let sent = sent
            && match self {
                Sink::Tcp(t, _) => t.try_send(b).is_ok(),
                Sink::Pipe(p, _) => p.try_send(b).is_ok(),
            };
        if !sent {
            queued.fetch_sub(n, Ordering::Relaxed);
        }
        sent
    }

    /// Bytes handed over and not yet written or read.
    fn queued(&self) -> usize {
        match self {
            Sink::Tcp(_, q) | Sink::Pipe(_, q) => q.load(Ordering::Relaxed),
        }
    }
}

/// Connections that haven't sent CONNECT yet.
#[derive(Default)]
struct Pending {
    total: usize,
    by_ip: HashMap<IpAddr, usize>,
}

/// One connection counted in [`Pending`] until CONNECT, or until it's dropped.
struct PendingSlot {
    broker: Arc<Broker>,
    ip: Option<IpAddr>,
}

impl PendingSlot {
    /// A slot for a connection from `ip`, if there's room.
    fn take(broker: &Arc<Broker>, ip: IpAddr) -> Option<PendingSlot> {
        // An IPv6 address counts by its /64: one attacker's whole range is one address.
        let ip = runewatt_api::auth::address_of(ip);
        let mut p = broker.pending.lock();
        let from_ip = p.by_ip.get(&ip).copied().unwrap_or(0);
        if p.total >= MAX_PENDING || from_ip >= MAX_PENDING_PER_IP {
            return None;
        }
        p.total += 1;
        p.by_ip.insert(ip, from_ip + 1);
        Some(PendingSlot { broker: broker.clone(), ip: Some(ip) })
    }

    fn release(&mut self) {
        let Some(ip) = self.ip.take() else { return };
        let mut p = self.broker.pending.lock();
        p.total -= 1;
        if let Some(n) = p.by_ip.get_mut(&ip) {
            *n -= 1;
            if *n == 0 {
                p.by_ip.remove(&ip);
            }
        }
    }
}

impl Drop for PendingSlot {
    fn drop(&mut self) {
        self.release();
    }
}

struct Will {
    topic: String,
    payload: Vec<u8>,
    retain: bool,
    qos: u8,
}

#[derive(Clone)]
struct Retained {
    payload: Vec<u8>,
    qos: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublishStage {
    Ack,
    Rec,
    Comp,
}

struct Outgoing {
    stage: PublishStage,
    packet: Vec<u8>,
    since: Instant,
}

struct Delivery {
    topic: String,
    payload: Vec<u8>,
    qos: u8,
    retain: bool,
}

impl Delivery {
    fn bytes(&self) -> usize {
        self.topic.len() + self.payload.len() + 9
    }
}

struct Client {
    id: String,
    protocol: u8,
    sink: Sink,
    subs: BTreeMap<String, u8>,
    /// Bytes of the filters in `subs`, held to [`MAX_SUBSCRIPTION_BYTES`].
    sub_bytes: usize,
    next_packet_id: u16,
    inflight: BTreeMap<u16, Outgoing>,
    outgoing: VecDeque<Delivery>,
    /// Bytes retained in the waiting queue and incomplete handshakes.
    outgoing_bytes: usize,
    will: Option<Will>,
    /// Messages it missed because it was behind; warned about once.
    dropped: u64,
    /// The [`Reserved`] topics it owns (a radio program's session), by index.
    owns: Option<usize>,
    /// Whether it was told off for publishing to topics it doesn't own (logged once).
    refused: bool,
}

impl Client {
    fn level(&self, topic: &str) -> Option<u8> {
        self.subs.iter().filter(|(filter, _)| topic_matches(filter, topic)).map(|(_, qos)| *qos).max()
    }

    fn deadline(&self) -> Option<Instant> {
        self.inflight.values().map(|p| p.since + ACK_WITHIN).min()
    }

    /// A false result ends the connection; QoS 1/2 must not silently drop under pressure.
    fn deliver(&mut self, topic: &str, payload: &[u8], retain: bool, qos: u8) -> bool {
        if qos == 0 && self.outgoing.is_empty() {
            if !self.sink.send(publish_packet(topic, payload, retain, 0, 0)) {
                self.dropped += 1;
                if self.dropped == 1 {
                    tracing::warn!(client = %self.id, "MQTT broker: client is too far behind; dropping QoS 0 messages for it");
                }
            }
            return true;
        }
        let bytes = topic.len() + payload.len() + 9;
        // Waiting here and waiting to be written share one budget, so a client that reads
        // nothing holds at most that much (plus one large message) however it's split.
        let waiting = self.outgoing_bytes + self.sink.queued();
        if self.outgoing.len() + self.inflight.len() >= MAX_QUEUE
            || (waiting != 0 && waiting + bytes > MAX_QUEUED_BYTES)
        {
            return false;
        }
        self.outgoing_bytes += bytes;
        self.outgoing.push_back(Delivery { topic: topic.into(), payload: payload.into(), qos, retain });
        self.flush()
    }

    fn flush(&mut self) -> bool {
        while self.outgoing.front().is_some_and(|d| d.qos == 0 || self.inflight.len() < MAX_INFLIGHT) {
            let delivery = self.outgoing.pop_front().expect("checked");
            self.outgoing_bytes -= delivery.bytes();
            let id = if delivery.qos == 0 {
                0
            } else {
                loop {
                    self.next_packet_id = self.next_packet_id.wrapping_add(1).max(1);
                    if !self.inflight.contains_key(&self.next_packet_id) {
                        break self.next_packet_id;
                    }
                }
            };
            let packet = publish_packet(&delivery.topic, &delivery.payload, delivery.retain, delivery.qos, id);
            if !self.sink.send(packet.clone()) {
                return false;
            }
            if delivery.qos != 0 {
                self.outgoing_bytes += packet.len();
                self.inflight.insert(
                    id,
                    Outgoing {
                        stage: if delivery.qos == 1 { PublishStage::Ack } else { PublishStage::Rec },
                        packet,
                        since: Instant::now(),
                    },
                );
            }
        }
        true
    }

    fn acknowledge(&mut self, kind: u8, id: u16) -> bool {
        let Some(pending) = self.inflight.get_mut(&id) else { return true };
        match (kind, pending.stage) {
            (4, PublishStage::Ack) | (7, PublishStage::Comp) => {
                let pending = self.inflight.remove(&id).expect("checked");
                self.outgoing_bytes -= pending.packet.len();
                self.flush()
            }
            (5, PublishStage::Rec | PublishStage::Comp) => {
                if pending.stage == PublishStage::Rec {
                    self.outgoing_bytes -= pending.packet.len();
                    pending.packet = ack(0x62, id);
                    self.outgoing_bytes += pending.packet.len();
                    pending.stage = PublishStage::Comp;
                    pending.since = Instant::now();
                } else if self.protocol == 3 {
                    pending.packet[0] |= 8;
                }
                // A duplicate PUBREC repeats only PUBREL, never the application message.
                self.sink.send(pending.packet.clone())
            }
            _ => false,
        }
    }
}

/// Topics only one client may publish to or hear: a built-in radio program's control topics.
struct Reserved {
    username: String,
    password: String,
    filters: Vec<String>,
    /// Topics only it may publish to, which everyone may still hear: its status.
    publish_only: Vec<String>,
}

#[derive(Default)]
struct State {
    clients: HashMap<u64, Client>,
    by_id: HashMap<String, u64>,
    retained: BTreeMap<String, Retained>,
    retained_bytes: usize,
    retained_full_warned: bool,
    retained_error_warned: bool,
    /// Retained values are saved to disk ([`Broker::store`]).
    persistent: bool,
    /// Retained changes made while the broker was busy (wills, Runewatt's own publishes), in
    /// order, one per topic: in memory already, saved by the next write to the store.
    unsaved: Vec<(String, Vec<u8>, u8)>,
    closed: bool,
    next: u64,
    /// Runewatt's own listeners, by topic filter.
    taps: Vec<(String, Tap)>,
    reserved: Vec<Reserved>,
}

/// Called with each message routed to a topic its filter matches, while the broker is busy: it
/// must be quick and mustn't use the broker.
pub type Tap = Arc<dyn Fn(&str, &[u8]) + Send + Sync>;

pub struct Broker {
    opts: MqttOptions,
    /// The retained-message database. Its writes wait for the disk, so they happen without
    /// `state` held; whoever holds both takes this one first, which keeps writes in the order
    /// memory changed.
    store: Mutex<Option<store::Store>>,
    state: Mutex<State>,
    pending: Mutex<Pending>,
}

/// Whether topic filter `filter` matches topic name `topic`. Wildcards at the start of a
/// filter don't match topics that start with `$` (`$SYS/...`).
pub fn topic_matches(filter: &str, topic: &str) -> bool {
    if topic.starts_with('$') && (filter.starts_with('+') || filter.starts_with('#')) {
        return false;
    }
    let mut t = topic.split('/');
    for f in filter.split('/') {
        match (f, t.next()) {
            ("#", _) => return true,
            ("+", Some(_)) => {}
            (f, Some(level)) if f == level => {}
            _ => return false,
        }
    }
    t.next().is_none()
}

/// Whether reserved filter `filter` covers `topic`: where it matches the topic, or anywhere
/// inside it from its first level on. Radio programs find some control topics with unanchored
/// patterns (Zigbee2MQTT takes any topic it hears that *contains*
/// `zigbee2mqtt/bridge/request/`), so `zigbee2mqtt/x/zigbee2mqtt/bridge/request/backup` is as
/// much theirs as the plain one.
fn reserved_matches(filter: &str, topic: &str) -> bool {
    if topic_matches(filter, topic) {
        return true;
    }
    let first = filter.split('/').next().unwrap_or_default();
    if first.is_empty() || first == "+" || first == "#" {
        return false;
    }
    // Only where the first level ends at a `/` or the end, so each try is short.
    topic.match_indices(first).any(|(i, _)| {
        let rest = &topic[i..];
        let after = rest.as_bytes().get(first.len());
        i > 0 && after.is_none_or(|b| *b == b'/') && topic_matches(filter, rest)
    })
}

fn valid_topic(t: &str) -> bool {
    !t.is_empty() && !t.contains(['+', '#', '\0'])
}

fn valid_filter(f: &str) -> bool {
    if f.is_empty() || f.contains('\0') {
        return false;
    }
    let levels: Vec<&str> = f.split('/').collect();
    levels.iter().enumerate().all(|(i, l)| match *l {
        "#" => i == levels.len() - 1,
        "+" => true,
        l => !l.contains(['+', '#']),
    })
}

fn encode_len(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            return;
        }
    }
}

fn publish_packet(topic: &str, payload: &[u8], retain: bool, qos: u8, id: u16) -> Vec<u8> {
    let len = 2 + topic.len() + payload.len() + if qos == 0 { 0 } else { 2 };
    let mut out = Vec::with_capacity(len + 5);
    out.push(0x30 | (qos << 1) | u8::from(retain));
    encode_len(len, &mut out);
    out.extend((topic.len() as u16).to_be_bytes());
    out.extend(topic.as_bytes());
    if qos != 0 {
        out.extend(id.to_be_bytes());
    }
    out.extend(payload);
    out
}

fn ack(kind: u8, id: u16) -> Vec<u8> {
    let [a, b] = id.to_be_bytes();
    vec![kind, 2, a, b]
}

/// Whether `payload`, published to a discovery `topic` (`…/config`), describes an entity whose
/// state or command topic is among `filters`.
fn dead_announcement(topic: &str, payload: &[u8], filters: &[String]) -> bool {
    if !topic.ends_with("/config") || payload.is_empty() {
        return false;
    }
    let Ok(serde_json::Value::Object(config)) = serde_json::from_slice::<serde_json::Value>(payload) else {
        return false;
    };
    let base = config.get("~").and_then(|v| v.as_str()).unwrap_or("");
    config.iter().any(|(k, v)| {
        let Some(t) = v.as_str().filter(|_| {
            (k.ends_with("_topic") || k.ends_with("_t")) && !k.starts_with("avty") && !k.starts_with("availability")
        }) else {
            return false;
        };
        let t = if let Some(rest) = t.strip_prefix('~') {
            format!("{base}{rest}")
        } else if let Some(rest) = t.strip_suffix('~') {
            format!("{rest}{base}")
        } else {
            t.to_string()
        };
        filters.iter().any(|f| reserved_matches(f, &t))
    })
}

impl State {
    /// The [`Reserved`] entry `topic` belongs to, if any.
    fn reserved_by(&self, topic: &str) -> Option<usize> {
        self.reserved.iter().position(|r| r.filters.iter().any(|f| reserved_matches(f, topic)))
    }

    /// Whether a client owning `owns` may publish to `topic`: neither another program's
    /// control topics nor its status.
    fn may_publish(&self, owns: Option<usize>, topic: &str) -> bool {
        self.reserved.iter().enumerate().all(|(i, r)| {
            owns == Some(i)
                || !(r.filters.iter().any(|f| reserved_matches(f, topic))
                    || r.publish_only.iter().any(|f| topic_matches(f, topic)))
        })
    }

    /// Whether a publication may be routed: the broker is open, the topic valid, and, when
    /// it is retained, there is room for it.
    fn admits(&mut self, topic: &str, payload: &[u8], retain: bool, qos: u8) -> bool {
        if self.closed
            || !valid_topic(topic)
            || topic.len() > u16::MAX as usize
            || topic.len() + payload.len() + 4 > MAX_PACKET
            || qos > 2
        {
            return false;
        }
        if retain {
            let previous = self.retained.get(topic).map_or(0, |m| m.payload.len() + topic.len());
            if !payload.is_empty()
                && (self.retained_bytes - previous + topic.len() + payload.len() > MAX_RETAINED_BYTES
                    || (previous == 0 && self.retained.len() >= MAX_RETAINED_MESSAGES))
            {
                if !self.retained_full_warned {
                    self.retained_full_warned = true;
                    tracing::warn!(
                        "MQTT broker: retained storage is full; refusing retained publications until space is freed"
                    );
                }
                return false;
            }
        }
        true
    }

    /// Whether a retained value for `topic` is saved to disk. Radio controls may contain keys
    /// or executable requests: they stay in memory only, and durable reservations prevent
    /// access before the radio starts again.
    fn saves(&self, topic: &str) -> bool {
        self.persistent && self.reserved_by(topic).is_none()
    }

    /// Whether `topic` holds `payload` at `qos` already (an empty payload: holds nothing).
    /// Devices republish the same retained value all the time (availability, state on every
    /// report). Memory is what's on disk plus what waits in `unsaved`, so a value memory
    /// holds already needs no write (each one is a synchronous commit) and no new copy.
    fn holds(&self, topic: &str, payload: &[u8], qos: u8) -> bool {
        match self.retained.get(topic) {
            Some(old) => old.qos == qos && old.payload == payload,
            None => payload.is_empty(),
        }
    }

    /// Note a retained change made in memory, for the next write to the store.
    fn defer(&mut self, topic: &str, payload: &[u8], qos: u8) {
        if !self.holds(topic, payload, qos) {
            self.queue(topic, payload, qos);
        }
    }

    /// Queue a value for the next write to the store, replacing one waiting for the same topic.
    fn queue(&mut self, topic: &str, payload: &[u8], qos: u8) {
        if let Some(i) = self.unsaved.iter().position(|(t, ..)| t == topic) {
            self.unsaved.remove(i);
        }
        self.unsaved.push((topic.to_string(), payload.to_vec(), qos));
    }

    /// Changes that couldn't be saved wait for the next try, ahead of newer ones (which win
    /// for the same topic).
    fn unsave(&mut self, changes: Vec<(String, Vec<u8>, u8)>, error: &anyhow::Error) {
        if !self.retained_error_warned {
            tracing::error!(%error, "MQTT broker: cannot save retained publications; not delivering or acknowledging new ones until it can");
            self.retained_error_warned = true;
        }
        let newer = std::mem::take(&mut self.unsaved);
        self.unsaved = changes.into_iter().filter(|(t, ..)| !newer.iter().any(|(n, ..)| n == t)).collect();
        self.unsaved.extend(newer);
    }

    /// Route a publication that may change a saved retained value while the broker is busy
    /// (a will, or Runewatt's own): memory changes now, the disk at the next store write.
    fn route(&mut self, topic: &str, payload: &[u8], retain: bool, qos: u8) -> bool {
        if retain && self.saves(topic) {
            if !self.admits(topic, payload, retain, qos) {
                return false;
            }
            self.defer(topic, payload, qos);
        }
        self.route_saved(topic, payload, retain, qos)
    }

    /// Route a publication whose retained value, if it is saved at all, is on disk already.
    fn route_saved(&mut self, topic: &str, payload: &[u8], retain: bool, qos: u8) -> bool {
        if !self.admits(topic, payload, retain, qos) {
            return false;
        }
        if retain {
            self.retained_full_warned = false;
            if !self.holds(topic, payload, qos) {
                if let Some(old) = self.retained.remove(topic) {
                    self.retained_bytes -= old.payload.len() + topic.len();
                }
                if !payload.is_empty() {
                    self.retained_bytes += payload.len() + topic.len();
                    self.retained.insert(topic.to_string(), Retained { payload: payload.to_vec(), qos });
                }
            }
        }
        for (f, tap) in &self.taps {
            if topic_matches(f, topic) {
                tap(topic, payload);
            }
        }
        // Subscribers get the highest matching level, capped by the publisher's level.
        let reserved = self.reserved_by(topic);
        let mut failed = Vec::new();
        for (key, c) in &mut self.clients {
            if reserved.is_some_and(|i| c.owns != Some(i)) {
                continue;
            }
            if let Some(level) = c.level(topic)
                && !c.deliver(topic, payload, false, qos.min(level))
            {
                failed.push(*key);
            }
        }
        for key in failed {
            tracing::warn!(key, "MQTT broker: closing a client whose delivery queue is full");
            self.remove(key);
        }
        true
    }

    /// Take client `key` off the broker, sending its will if it has one.
    fn remove(&mut self, key: u64) {
        let Some(c) = self.clients.remove(&key) else { return };
        if self.by_id.get(&c.id) == Some(&key) {
            self.by_id.remove(&c.id);
        }
        if let Some(w) = c.will
            && self.may_publish(c.owns, &w.topic)
        {
            self.route(&w.topic, &w.payload, w.retain, w.qos);
        }
    }
}

/// What to do after a packet.
#[derive(Debug, PartialEq, Eq)]
enum Flow {
    Continue,
    /// Close the connection (after DISCONNECT, its will is gone already).
    Close,
}

/// A reader over one packet's body.
struct Body<'a>(&'a [u8]);

impl<'a> Body<'a> {
    fn u8(&mut self) -> Option<u8> {
        let (&b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(b)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }
    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u16()? as usize;
        if self.0.len() < n {
            return None;
        }
        let (b, rest) = self.0.split_at(n);
        self.0 = rest;
        Some(b)
    }
    fn string(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }
}

/// One connection's protocol state; the connection's driver feeds it bytes.
struct Session {
    broker: Arc<Broker>,
    /// Set once CONNECT is accepted.
    key: Option<u64>,
    /// Where replies go until CONNECT moves it to the broker.
    sink: Option<Sink>,
    buf: Vec<u8>,
    /// A plugin, through [`Internal`]: no password.
    internal: bool,
    who: String,
    keepalive: u16,
    protocol: u8,
    /// QoS 2 publishes received and not yet released.
    qos2: BTreeMap<u16, Instant>,
}

impl Session {
    fn new(broker: Arc<Broker>, sink: Sink, internal: bool, who: String) -> Self {
        Session {
            broker,
            key: None,
            sink: Some(sink),
            buf: vec![],
            internal,
            who,
            keepalive: 0,
            protocol: 4,
            qos2: BTreeMap::new(),
        }
    }

    /// Send to this client.
    fn reply(&self, st: &State, b: Vec<u8>) -> bool {
        if let Some(c) = self.key.and_then(|k| st.clients.get(&k)) {
            c.sink.send(b)
        } else {
            self.sink.as_ref().is_some_and(|s| s.send(b))
        }
    }

    fn acknowledgment_deadline(&self) -> Option<Instant> {
        let incoming = self.qos2.values().map(|since| *since + ACK_WITHIN).min();
        let outgoing = self.key.and_then(|k| self.broker.state.lock().clients.get(&k).and_then(Client::deadline));
        incoming.into_iter().chain(outgoing).min()
    }

    fn acknowledgment_expired(&self) -> bool {
        self.acknowledgment_deadline().is_some_and(|d| Instant::now() >= d)
    }

    /// Handle whatever complete packets `data` finishes.
    fn feed(&mut self, data: &[u8]) -> Flow {
        let flow = self.feed_packets(data);
        // Wills of clients this one pushed off, for one.
        self.broker.flush();
        flow
    }

    fn feed_packets(&mut self, data: &[u8]) -> Flow {
        if self.acknowledgment_expired() {
            return Flow::Close;
        }
        // Packets are read in place; only an unfinished one is kept for the next read.
        let mut buf = std::mem::take(&mut self.buf);
        let joined = !buf.is_empty();
        if joined {
            buf.extend_from_slice(data);
        }
        let (flow, used) = self.packets(if joined { &buf } else { data });
        if flow == Flow::Continue {
            if joined {
                buf.drain(..used);
            } else {
                buf.extend_from_slice(&data[used..]);
            }
            self.buf = buf;
        }
        flow
    }

    /// Handle the complete packets at the start of `input`, and say how many bytes they took.
    fn packets(&mut self, input: &[u8]) -> (Flow, usize) {
        let mut at = 0;
        loop {
            let rest = &input[at..];
            let (mut len, mut i) = (0usize, 1usize);
            loop {
                let Some(&b) = rest.get(i) else { return (Flow::Continue, at) };
                len |= ((b & 0x7f) as usize) << (7 * (i - 1));
                i += 1;
                if b & 0x80 == 0 {
                    break;
                }
                if i > 4 {
                    return (Flow::Close, at);
                }
            }
            if len > MAX_PACKET || (self.key.is_none() && len > MAX_PREAUTH_PACKET) {
                tracing::debug!(who = %self.who, len, "MQTT broker: packet too large");
                return (Flow::Close, at);
            }
            if rest.len() < i + len {
                return (Flow::Continue, at);
            }
            at += i + len;
            if self.packet(rest[0], &rest[i..i + len]) == Flow::Close {
                return (Flow::Close, at);
            }
        }
    }

    fn packet(&mut self, header: u8, body: &[u8]) -> Flow {
        let kind = header >> 4;
        let flags_valid = match kind {
            3 => (header >> 1) & 3 != 3 && !((header >> 1) & 3 == 0 && header & 8 != 0),
            6 | 8 | 10 => header & 15 == 2 || (self.protocol == 3 && header & 15 == 10),
            1 | 4 | 5 | 7 | 12 | 14 => header & 15 == 0,
            _ => false,
        };
        if !flags_valid {
            return Flow::Close;
        }
        if self.key.is_none() {
            return if kind == 1 { self.connect(body) } else { Flow::Close };
        }
        let broker = self.broker.clone();
        let mut st = broker.state.lock();
        // Another connection took over this client id.
        if !st.clients.contains_key(&self.key.expect("connected")) {
            return Flow::Close;
        }
        let mut b = Body(body);
        match kind {
            3 => {
                let qos = (header >> 1) & 3;
                let retain = header & 1 == 1;
                let Some(topic) = b.string().filter(|t| valid_topic(t)) else { return Flow::Close };
                let id = if qos > 0 {
                    match b.u16() {
                        Some(id) if id != 0 => id,
                        _ => return Flow::Close,
                    }
                } else {
                    0
                };
                // Another program's control topics: acknowledged as usual, delivered nowhere.
                let key = self.key.expect("connected");
                let owns = st.clients.get(&key).and_then(|c| c.owns);
                let ok = st.may_publish(owns, &topic);
                if !ok && let Some(c) = st.clients.get_mut(&key).filter(|c| !c.refused) {
                    c.refused = true;
                    tracing::warn!(who = %self.who, client = %c.id, topic, "MQTT broker: refused a publish to a radio program's own topic");
                }
                // A radio program announcing an entity that reads or writes its own control
                // topics: nobody else can hear those, so the entity could never work. It goes
                // out empty, which takes away any copy announced before.
                let dead = owns.is_some_and(|i| dead_announcement(&topic, b.0, &st.reserved[i].filters));
                let payload = if dead { &[][..] } else { b.0 };
                // A retained value is saved before anyone hears it, without the broker lock
                // held while the disk works.
                let send = |st: &mut parking_lot::MutexGuard<'_, State>| {
                    if !ok {
                        return true;
                    }
                    if retain && st.saves(&topic) {
                        parking_lot::MutexGuard::unlocked(st, || broker.publish_saved(Some(owns), &topic, payload, qos))
                    } else {
                        st.route(&topic, payload, retain, qos)
                    }
                };
                match qos {
                    0 => {
                        if !send(&mut st) {
                            return Flow::Close;
                        }
                    }
                    1 => {
                        if !send(&mut st) {
                            return Flow::Close;
                        }
                        if !self.reply(&st, ack(0x40, id)) {
                            return Flow::Close;
                        }
                    }
                    2 => {
                        // Delivered once, however often the client sends it before PUBREL.
                        if !self.qos2.contains_key(&id) {
                            if self.qos2.len() >= MAX_INFLIGHT {
                                return Flow::Close;
                            }
                            if !send(&mut st) {
                                return Flow::Close;
                            }
                            self.qos2.insert(id, Instant::now());
                        }
                        if !self.reply(&st, ack(0x50, id)) {
                            return Flow::Close;
                        }
                    }
                    _ => return Flow::Close,
                }
            }
            // Incoming QoS 2 releases and outgoing QoS 1/2 acknowledgments.
            4..=7 => {
                let Some(id) = b.u16().filter(|id| *id != 0) else { return Flow::Close };
                if !b.0.is_empty() {
                    return Flow::Close;
                }
                if kind == 6 {
                    self.qos2.remove(&id);
                    if !self.reply(&st, ack(0x70, id)) {
                        return Flow::Close;
                    }
                } else if !st.clients.get_mut(&self.key.expect("connected")).expect("checked").acknowledge(kind, id) {
                    return Flow::Close;
                }
            }
            8 => {
                let Some(id) = b.u16().filter(|id| *id != 0) else { return Flow::Close };
                let mut granted = vec![];
                let mut added = vec![];
                while !b.0.is_empty() {
                    let (Some(f), Some(q)) = (b.string(), b.u8()) else { return Flow::Close };
                    if q > 2 {
                        return Flow::Close;
                    }
                    // No more filters in one packet than a client may hold: each is matched
                    // against everything retained below, under the broker's lock.
                    if granted.len() >= MAX_SUBSCRIPTIONS {
                        return Flow::Close;
                    }
                    let c = st.clients.get_mut(&self.key.expect("connected")).expect("checked");
                    let fits = c.subs.contains_key(&f)
                        || (c.subs.len() < MAX_SUBSCRIPTIONS && c.sub_bytes + f.len() <= MAX_SUBSCRIPTION_BYTES);
                    if valid_filter(&f) && fits {
                        if c.subs.insert(f.clone(), q).is_none() {
                            c.sub_bytes += f.len();
                        }
                        granted.push(q);
                        if !added.contains(&f) {
                            added.push(f);
                        }
                    } else {
                        granted.push(0x80);
                    }
                }
                if granted.is_empty() {
                    return Flow::Close;
                }
                let mut out = vec![0x90];
                encode_len(2 + granted.len(), &mut out);
                out.extend(id.to_be_bytes());
                out.extend(granted);
                if !self.reply(&st, out) {
                    return Flow::Close;
                }
                // What's retained under the new filters, flagged as stored values.
                let key = self.key.expect("connected");
                let owns = st.clients.get(&key).and_then(|c| c.owns);
                // Borrow disjoint fields: a large retained set need not be cloned up front.
                let State { clients, retained, reserved, .. } = &mut *st;
                let client = clients.get_mut(&key).expect("checked");
                for (topic, message) in retained.iter() {
                    if added.iter().any(|f| topic_matches(f, topic))
                        && reserved
                            .iter()
                            .position(|r| r.filters.iter().any(|f| reserved_matches(f, topic)))
                            .is_none_or(|i| owns == Some(i))
                        && !client.deliver(
                            topic,
                            &message.payload,
                            true,
                            message.qos.min(client.level(topic).unwrap_or(0)),
                        )
                    {
                        return Flow::Close;
                    }
                }
            }

            10 => {
                let Some(id) = b.u16().filter(|id| *id != 0) else { return Flow::Close };
                let c = st.clients.get_mut(&self.key.expect("connected")).expect("checked");
                if b.0.is_empty() {
                    return Flow::Close;
                }
                while !b.0.is_empty() {
                    let Some(f) = b.string().filter(|f| valid_filter(f)) else { return Flow::Close };
                    if c.subs.remove(&f).is_some() {
                        c.sub_bytes -= f.len();
                    }
                }
                if !self.reply(&st, ack(0xB0, id)) {
                    return Flow::Close;
                }
            }
            12 if b.0.is_empty() => {
                if !self.reply(&st, vec![0xD0, 0]) {
                    return Flow::Close;
                }
            }
            14 if b.0.is_empty() => {
                if let Some(c) = st.clients.get_mut(&self.key.expect("connected")) {
                    c.will = None;
                }
                return Flow::Close;
            }
            _ => return Flow::Close,
        }
        Flow::Continue
    }

    fn connect(&mut self, body: &[u8]) -> Flow {
        let refuse = |me: &mut Self, code: u8| {
            if let Some(s) = &me.sink {
                s.send(vec![0x20, 2, 0, code]);
            }
            Flow::Close
        };
        let mut b = Body(body);
        let (Some(name), Some(level), Some(flags), Some(keepalive)) = (b.string(), b.u8(), b.u8(), b.u16()) else {
            return Flow::Close;
        };
        match (name.as_str(), level) {
            ("MQTT", 4) | ("MQIsdp", 3) => {}
            ("MQTT", _) => return refuse(self, 1),
            _ => return Flow::Close,
        }
        if flags & 1 != 0 || (flags >> 3) & 3 == 3 || (flags & 4 == 0 && flags & 0x38 != 0) {
            return Flow::Close;
        }
        let clean = flags & 0x02 != 0;
        let Some(mut id) = b.string() else { return Flow::Close };
        let will = if flags & 0x04 != 0 {
            let (Some(topic), Some(payload)) = (b.string(), b.bytes()) else { return Flow::Close };
            if !valid_topic(&topic) {
                return Flow::Close;
            }
            Some(Will { topic, payload: payload.to_vec(), retain: flags & 0x20 != 0, qos: (flags >> 3) & 3 })
        } else {
            None
        };
        let user = if flags & 0x80 != 0 {
            match b.string() {
                Some(u) => Some(u),
                None => return Flow::Close,
            }
        } else {
            None
        };
        let pass = if flags & 0x40 != 0 {
            match b.bytes() {
                Some(p) => Some(p.to_vec()),
                None => return Flow::Close,
            }
        } else {
            None
        };
        if !b.0.is_empty() {
            return Flow::Close;
        }
        let opts = &self.broker.opts;
        // A radio program, with the user name and password Runewatt made up for it.
        let owns = match (&user, self.internal) {
            (Some(u), false) => self.broker.state.lock().reserved.iter().position(|r| {
                eq(u.as_bytes(), r.username.as_bytes()) & eq(pass.as_deref().unwrap_or_default(), r.password.as_bytes())
            }),
            _ => None,
        };
        if !self.internal && owns.is_none() {
            let ok = match &user {
                // No password set (only before `start` makes one): nobody signs in.
                Some(u) => {
                    !opts.password.is_empty()
                        & eq(u.as_bytes(), opts.username.as_bytes())
                        & eq(pass.as_deref().unwrap_or_default(), opts.password.as_bytes())
                }
                None => opts.anonymous,
            };
            if !ok {
                tracing::info!(who = %self.who, user = user.as_deref().unwrap_or(""), "MQTT broker: refused (user name or password)");
                return refuse(self, if user.is_some() { 4 } else { 5 });
            }
        }
        let broker = self.broker.clone();
        let mut st = broker.state.lock();
        if st.closed {
            return refuse(self, 3);
        }
        if id.is_empty() {
            if !clean {
                return refuse(self, 2);
            }
            id = format!("runewatt-auto-{}", st.next + 1);
        }
        if let Some(old) = st.by_id.get(&id).copied() {
            // A radio program's client id is its own: someone else using it doesn't push the
            // program off the broker (v0.4 review).
            let theirs = st.clients.get(&old).and_then(|c| c.owns);
            if theirs.is_some() && theirs != owns {
                drop(st);
                tracing::info!(who = %self.who, client = %id, "MQTT broker: refused (a radio program's client id)");
                return refuse(self, 2);
            }
            tracing::debug!(client = %id, "MQTT broker: client connected again; closing its old connection");
            st.remove(old);
        }
        // A radio program always gets in: others filling the broker mustn't cut its radio off.
        if st.clients.len() >= MAX_CLIENTS && owns.is_none() {
            drop(st);
            tracing::warn!(who = %self.who, "MQTT broker: {MAX_CLIENTS} clients connected already");
            return refuse(self, 3);
        }
        st.next += 1;
        let key = st.next;
        let sink = self.sink.take().expect("not connected yet");
        sink.send(vec![0x20, 2, 0, 0]);
        tracing::debug!(who = %self.who, client = %id, "MQTT broker: connected");
        st.by_id.insert(id.clone(), key);
        // A will is a publish like any other.
        let will = will.filter(|w| st.may_publish(owns, &w.topic));
        st.clients.insert(
            key,
            Client {
                id,
                protocol: level,
                sink,
                subs: BTreeMap::new(),
                sub_bytes: 0,
                next_packet_id: 0,
                inflight: BTreeMap::new(),
                outgoing: VecDeque::new(),
                outgoing_bytes: 0,
                will,
                dropped: 0,
                owns,
                refused: false,
            },
        );
        self.key = Some(key);
        self.keepalive = keepalive;
        self.protocol = level;
        Flow::Continue
    }

    /// The connection ended without a goodbye: its will goes out.
    fn close(&mut self) {
        self.sink = None;
        if let Some(k) = self.key.take() {
            self.broker.state.lock().remove(k);
            self.broker.flush();
        }
    }

    /// How long the connection may stay quiet.
    fn quiet_limit(&self) -> Option<Duration> {
        match (self.key, self.keepalive) {
            (None, _) => Some(CONNECT_WITHIN),
            (Some(_), 0) => None,
            (Some(_), k) => Some(Duration::from_millis(u64::from(k) * 1500)),
        }
    }
}

/// Compare without stopping at the first difference.
fn eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u64;
    for i in 0..a.len().max(b.len()) {
        diff |= u64::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

impl Broker {
    pub fn new(opts: MqttOptions) -> Arc<Self> {
        Arc::new(Broker {
            opts,
            store: Mutex::new(None),
            state: Mutex::new(State::default()),
            pending: Mutex::default(),
        })
    }

    /// Production broker: restore retained values and topic restrictions before accepting clients.
    pub fn open(opts: MqttOptions, config_dir: &Path) -> anyhow::Result<Arc<Self>> {
        let (mut state, store) = store::Store::open(config_dir)?;
        state.persistent = true;
        Ok(Arc::new(Broker {
            opts,
            store: Mutex::new(Some(store)),
            state: Mutex::new(state),
            pending: Mutex::default(),
        }))
    }

    /// End connections (publishing their wills), then release the database even if an old
    /// plugin or network task still holds a broker reference. No writes follow this call.
    pub(crate) fn close(&self) {
        let mut store = self.store.lock();
        let mut st = self.state.lock();
        let keys: Vec<_> = st.clients.keys().copied().collect();
        for key in keys {
            st.remove(key);
        }
        st.closed = true;
        st.persistent = false;
        let unsaved = std::mem::take(&mut st.unsaved);
        drop(st);
        if let Some(s) = store.as_mut()
            && let Err(error) = s.save(&unsaved)
        {
            tracing::error!(%error, "MQTT broker: cannot save retained publications while closing");
        }
        store.take();
    }

    /// Save the retained changes made while the broker was busy.
    fn flush(&self) {
        if self.state.lock().unsaved.is_empty() {
            return;
        }
        let mut store = self.store.lock();
        let mut st = self.state.lock();
        let unsaved = std::mem::take(&mut st.unsaved);
        drop(st);
        let Some(s) = store.as_mut() else { return };
        if let Err(error) = s.save(&unsaved) {
            self.state.lock().unsave(unsaved, &error);
        }
    }

    /// Route a retained publication whose value is saved: to disk first, outside the broker
    /// lock, then to memory and subscribers. `from` is the publishing client's reservation
    /// (`None`: Runewatt itself, which may publish anywhere). False when it couldn't be saved
    /// or no longer fits: then it isn't delivered or acknowledged.
    fn publish_saved(&self, from: Option<Option<usize>>, topic: &str, payload: &[u8], qos: u8) -> bool {
        let mut store = self.store.lock();
        let mut st = self.state.lock();
        // Things may have changed since the caller let go of the lock.
        if from.is_some_and(|owns| !st.may_publish(owns, topic)) {
            return true;
        }
        if !st.saves(topic) || store.is_none() {
            return st.route(topic, payload, true, qos);
        }
        if !st.admits(topic, payload, true, qos) {
            return false;
        }
        if st.holds(topic, payload, qos) {
            return st.route_saved(topic, payload, true, qos);
        }
        let mut changes = std::mem::take(&mut st.unsaved);
        changes.push((topic.to_string(), payload.to_vec(), qos));
        drop(st);
        let saved = store.as_mut().expect("checked").save(&changes);
        let mut st = self.state.lock();
        if let Err(error) = saved {
            changes.pop();
            st.unsave(changes, &error);
            return false;
        }
        st.retained_error_warned = false;
        // Changes to this topic made meanwhile came before this one; it replaces them.
        st.unsaved.retain(|(t, ..)| t != topic);
        if st.route_saved(topic, payload, true, qos) {
            return true;
        }
        // It stopped fitting (or the broker closed) while it was being saved: put back what
        // memory holds.
        let current = st.retained.get(topic).map(|m| (m.payload.clone(), m.qos)).unwrap_or_default();
        // (Memory holds it already, so `defer` would skip it; the disk doesn't.)
        st.queue(topic, &current.0, current.1);
        false
    }

    pub fn enabled(&self) -> bool {
        self.opts.enabled
    }

    /// Clients connected now.
    pub fn clients(&self) -> usize {
        self.state.lock().clients.len()
    }

    /// Send `payload` to `topic`'s subscribers from Runewatt itself (asking Zigbee2MQTT to let
    /// devices join, for one).
    pub fn publish(&self, topic: &str, payload: &[u8], retain: bool) {
        if retain {
            self.publish_saved(None, topic, payload, 0);
        } else {
            self.state.lock().route(topic, payload, retain, 0);
        }
        self.flush();
    }

    /// Have `tap` called with every message to a topic `filter` matches (Z-Wave JS UI's
    /// events, for one). See [`Tap`].
    pub fn tap(&self, filter: &str, tap: Tap) {
        self.state.lock().taps.push((filter.to_string(), tap));
    }

    /// Give a built-in radio program its own user name, with a password made up for it (the
    /// same one while Runewatt runs), and make the topics `filters` match its alone: only its
    /// session, and Runewatt itself, publishes or hears them. Topics `publish_only` matches
    /// are its to publish (and Runewatt's), while anyone may hear them. Returns the password.
    ///
    /// Whatever is retained under those topics is forgotten: anyone could have left a message
    /// there before they were reserved, for the program to find when it subscribes, or for
    /// Runewatt to read as the program's status (v0.4 review). So are retained announcements
    /// of entities on those topics, which nobody else could hear or reach: ones left from
    /// before the topics were reserved stay otherwise, as Zigbee2MQTT doesn't announce again
    /// what it finds announced already. Subscribers hear those go.
    pub fn reserve(&self, username: &str, filters: &[&str], publish_only: &[&str]) -> anyhow::Result<String> {
        let filters: Vec<String> = filters.iter().map(ToString::to_string).collect();
        let publish_only: Vec<String> = publish_only.iter().map(ToString::to_string).collect();
        store::Store::validate_reservation(username, &filters)?;
        store::Store::validate_reservation(username, &publish_only)?;
        let mut store = self.store.lock();
        let mut st = self.state.lock();
        anyhow::ensure!(!st.closed, "MQTT broker is closed");
        let old = st.reserved.iter().find(|r| r.username == username);
        let old_filters = old.map(|r| r.filters.clone()).unwrap_or_default();
        let old_publish = old.map(|r| r.publish_only.clone()).unwrap_or_default();
        let covered = |t: &str| {
            filters.iter().chain(&old_filters).any(|f| reserved_matches(f, t))
                || publish_only.iter().chain(&old_publish).any(|f| topic_matches(f, t))
        };
        let dead = |t: &str, m: &Retained| dead_announcement(t, &m.payload, &filters);
        let planted: Vec<String> =
            st.retained.iter().filter(|(t, m)| covered(t) || dead(t, m)).map(|(t, _)| t.clone()).collect();
        if let Some(s) = store.as_mut() {
            let unsaved = std::mem::take(&mut st.unsaved);
            drop(st);
            let saved = s.save(&unsaved).and_then(|()| s.reserve(username, &filters, &publish_only, &planted));
            st = self.state.lock();
            if let Err(error) = saved {
                st.unsave(unsaved, &error);
                return Err(error);
            }
        }
        // Anything retained there meanwhile (a will) was never saved: the store was held.
        st.unsaved.retain(|(t, ..)| !covered(t));
        let planted: Vec<(String, bool)> = st
            .retained
            .iter()
            .filter_map(|(t, m)| {
                let gone = dead(t, m);
                (covered(t) || gone).then(|| (t.clone(), gone))
            })
            .collect();
        for (t, gone) in planted {
            if let Some(old) = st.retained.remove(&t) {
                st.retained_bytes -= old.payload.len() + t.len();
            }
            if gone && !covered(&t) {
                st.route_saved(&t, &[], true, 0);
            }
        }
        if let Some(r) = st.reserved.iter_mut().find(|r| r.username == username) {
            r.filters = filters;
            r.publish_only = publish_only;
            return Ok(r.password.clone());
        }
        let password = hex::encode(rand::random::<[u8; 24]>());
        st.reserved.push(Reserved {
            username: username.to_string(),
            password: password.clone(),
            filters,
            publish_only,
        });
        Ok(password)
    }

    /// What's retained under `topic` (Zigbee2MQTT's `bridge/state`, for one).
    pub fn retained(&self, topic: &str) -> Option<Vec<u8>> {
        self.state.lock().retained.get(topic).map(|m| m.payload.clone())
    }

    /// Exact diagnostic read, excluding reserved namespaces and checking the limit before copying.
    pub(crate) fn retained_for_diagnostics(&self, topic: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, usize> {
        let st = self.state.lock();
        if st.reserved.iter().any(|r| r.filters.iter().any(|f| reserved_matches(f, topic))) {
            return Ok(None);
        }
        let Some(message) = st.retained.get(topic) else { return Ok(None) };
        if message.payload.len() > max_bytes {
            return Err(message.payload.len());
        }
        Ok(Some(message.payload.clone()))
    }

    /// Retained messages under any of `filters`, at most `max` of them, each at most `bytes`
    /// long (discovery reads devices' announcements from these). Reserved topics are left out.
    pub fn retained_under(&self, filters: &[String], max: usize, bytes: usize) -> Vec<(String, Vec<u8>)> {
        let st = self.state.lock();
        st.retained
            .iter()
            .filter(|(t, p)| p.payload.len() <= bytes && filters.iter().any(|f| topic_matches(f, t)))
            .filter(|(t, _)| !st.reserved.iter().any(|r| r.filters.iter().any(|f| reserved_matches(f, t))))
            .take(max)
            .map(|(t, p)| (t.clone(), p.payload.clone()))
            .collect()
    }

    /// Accept devices on `listener` until the task is dropped.
    pub async fn serve(self: Arc<Self>, listener: TcpListener) {
        loop {
            match listener.accept().await {
                Ok((sock, peer)) => {
                    let Some(slot) = PendingSlot::take(&self, peer.ip()) else {
                        tracing::debug!(%peer, "MQTT broker: too many connections waiting to log in; closing this one");
                        continue;
                    };
                    let _ = sock.set_nodelay(true);
                    tokio::spawn(self.clone().drive(sock, peer, slot));
                }
                Err(e) => {
                    tracing::warn!("MQTT broker: accepting a connection: {e}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    }

    async fn drive(self: Arc<Self>, sock: TcpStream, peer: SocketAddr, mut slot: PendingSlot) {
        let (tx, mut rx) = tokio::sync::mpsc::channel(MAX_QUEUE);
        let queued = Arc::new(AtomicUsize::new(0));
        let mut s = Session::new(self, Sink::Tcp(tx, queued.clone()), false, peer.to_string());
        let (mut rd, mut wr) = sock.into_split();
        let mut buf = vec![0u8; 16 * 1024];
        let accepted = Instant::now();
        let mut heard = accepted;
        loop {
            // Before CONNECT, the time runs from when it connected: sending a byte now and
            // then doesn't keep a connection that never logs in.
            let deadline =
                if s.key.is_none() { Some(accepted + CONNECT_WITHIN) } else { s.quiet_limit().map(|d| heard + d) };
            let deadline = deadline.into_iter().chain(s.acknowledgment_deadline()).min();
            let quiet = async {
                match deadline {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                r = rd.read(&mut buf) => match r {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        heard = Instant::now();
                        if s.feed(&buf[..n]) == Flow::Close {
                            break;
                        }
                        if s.key.is_some() {
                            slot.release();
                        }
                    }
                },
                m = rx.recv() => match m {
                    Some(b) => {
                        let write_deadline = s.acknowledgment_deadline().into_iter()
                            .chain(Some(Instant::now() + ACK_WITHIN)).min().expect("write bound");
                        let written = tokio::time::timeout_at(write_deadline, wr.write_all(&b)).await;
                        queued.fetch_sub(b.len(), Ordering::Relaxed);
                        if !matches!(written, Ok(Ok(()))) {
                            break;
                        }
                    }
                    None => break,
                },
                () = quiet => {
                    tracing::debug!(who = %s.who, "MQTT broker: client went quiet");
                    break;
                }
            }
        }
        // Send a CONNECT refusal, but don't flush stale deliveries after a protocol timeout.
        let drain_deadline = Instant::now() + Duration::from_secs(1);
        if s.key.is_none() {
            while let Ok(b) = rx.try_recv() {
                if !matches!(tokio::time::timeout_at(drain_deadline, wr.write_all(&b)).await, Ok(Ok(()))) {
                    break;
                }
            }
        }
        s.close();
        let _ = wr.shutdown().await;
    }
}

/// The broker as plugins see it: `runewatt`, port 1883, in memory.
pub struct Internal(pub Arc<Broker>);

impl LocalService for Internal {
    fn serves(&self, host: &str, port: u16) -> bool {
        port == LOCAL_PORT && self.named(host)
    }

    fn named(&self, host: &str) -> bool {
        host.eq_ignore_ascii_case(LOCAL_NAME)
    }

    fn connect(&self, plugin: &str) -> Result<Box<dyn Stream>, LanError> {
        if !self.0.enabled() {
            return Err(LanError::Unavailable(
                "Runewatt's MQTT broker is off: turn it on in Settings › Local network, or set your own broker's address"
                    .into(),
            ));
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(MAX_QUEUE);
        let queued = Arc::new(AtomicUsize::new(0));
        Ok(Box::new(Pipe {
            s: Session::new(self.0.clone(), Sink::Pipe(tx, queued.clone()), true, plugin.to_string()),
            rx,
            queued,
            pending: vec![],
            closed: false,
        }))
    }
}

/// A plugin's connection: what it writes is handled as it's written, and what the broker
/// sends waits in a channel for it to read.
struct Pipe {
    s: Session,
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    /// Bytes in `rx`, which [`Sink::send`] caps at [`MAX_QUEUED_BYTES`] (v0.4 review).
    queued: Arc<AtomicUsize>,
    pending: Vec<u8>,
    closed: bool,
}

impl Pipe {
    fn expire(&mut self) -> bool {
        if !self.closed && self.s.acknowledgment_expired() {
            self.s.close();
            self.closed = true;
            self.pending.clear();
            while let Ok(bytes) = self.rx.try_recv() {
                self.took(bytes);
            }
            return true;
        }
        false
    }

    /// The next message from the broker, counted off the queue.
    fn took(&self, b: Vec<u8>) -> Vec<u8> {
        self.queued.fetch_sub(b.len(), Ordering::Relaxed);
        b
    }
}

impl Stream for Pipe {
    fn write(&mut self, data: &[u8]) -> Result<(), LanError> {
        if self.closed {
            return Err(LanError::Unavailable("the broker closed the connection".into()));
        }
        if self.s.feed(data) == Flow::Close {
            self.s.close();
            self.closed = true;
        }
        Ok(())
    }

    fn read(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>, LanError> {
        use std::sync::mpsc::RecvTimeoutError;
        if self.expire() {
            return Err(LanError::Unavailable("the broker closed the connection".into()));
        }
        let timeout = self
            .s
            .acknowledgment_deadline()
            .map(|d| timeout.min(d.saturating_duration_since(Instant::now())))
            .unwrap_or(timeout);
        if self.pending.is_empty() {
            match self.rx.recv_timeout(timeout) {
                Ok(b) => self.pending = self.took(b),
                Err(RecvTimeoutError::Timeout) => {
                    return if self.expire() {
                        Err(LanError::Unavailable("MQTT acknowledgment timed out".into()))
                    } else {
                        Ok(vec![])
                    };
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(LanError::Unavailable("the broker closed the connection".into()));
                }
            }
        }
        while self.pending.len() < max
            && let Ok(b) = self.rx.try_recv()
        {
            let b = self.took(b);
            self.pending.extend(b);
        }
        let n = max.min(self.pending.len());
        Ok(self.pending.drain(..n).collect())
    }

    fn readable(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        if self.expire() {
            return true;
        }
        if !self.pending.is_empty() {
            return true;
        }
        match self.rx.try_recv() {
            Ok(b) => {
                self.pending = self.took(b);
                true
            }
            Err(TryRecvError::Disconnected) => true,
            Err(TryRecvError::Empty) => false,
        }
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.s.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn string(s: &str) -> Vec<u8> {
        let mut v = (s.len() as u16).to_be_bytes().to_vec();
        v.extend(s.as_bytes());
        v
    }
    fn packet(header: u8, body: Vec<u8>) -> Vec<u8> {
        let mut out = vec![header];
        encode_len(body.len(), &mut out);
        out.extend(body);
        out
    }
    fn connect(id: &str, user: Option<(&str, &str)>, will: Option<(&str, &str)>) -> Vec<u8> {
        let mut flags = 0x02;
        let mut tail = string(id);
        if let Some((t, p)) = will {
            flags |= 0x04 | 0x20;
            tail.extend(string(t));
            tail.extend(string(p));
        }
        if let Some((u, p)) = user {
            flags |= 0xC0;
            tail.extend(string(u));
            tail.extend(string(p));
        }
        let mut body = string("MQTT");
        body.extend([4, flags, 0, 60]);
        body.extend(tail);
        packet(0x10, body)
    }
    fn subscribe(id: u16, filters: &[&str]) -> Vec<u8> {
        let mut body = id.to_be_bytes().to_vec();
        for f in filters {
            body.extend(string(f));
            body.push(0);
        }
        packet(0x82, body)
    }
    fn publish(topic: &str, payload: &str, retain: bool) -> Vec<u8> {
        publish_packet(topic, payload.as_bytes(), retain, 0, 0)
    }

    fn broker(anonymous: bool) -> Arc<Broker> {
        Broker::new(MqttOptions { password: "secret".into(), anonymous, ..Default::default() })
    }
    /// A device's connection (password rules apply), read from its channel.
    fn device(b: &Arc<Broker>) -> (Session, std::sync::mpsc::Receiver<Vec<u8>>) {
        let (tx, rx) = std::sync::mpsc::sync_channel(MAX_QUEUE);
        (Session::new(b.clone(), Sink::Pipe(tx, Arc::new(AtomicUsize::new(0))), false, "test".into()), rx)
    }
    fn plugin(b: &Arc<Broker>) -> Box<dyn Stream> {
        Internal(b.clone()).connect("runewatt.mqtt").unwrap()
    }
    fn drain(rx: &std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<Vec<u8>> {
        rx.try_iter().collect()
    }
    fn read_all(s: &mut Box<dyn Stream>) -> Vec<u8> {
        s.read(1 << 20, Duration::from_millis(10)).unwrap()
    }

    #[test]
    fn packets_split_anywhere_arrive_whole_and_in_order() {
        let b = broker(true);
        let (mut subscriber, events) = connected(&b, "subscriber");
        subscriber.feed(&subscribe_levels(1, &[("t/#", 0)]));
        drain(&events);
        let (mut publisher, replies) = connected(&b, "publisher");
        let stream: Vec<u8> =
            (1..=200u16).flat_map(|i| publish_packet(&format!("t/{i}"), &[7; 40], false, 1, i)).collect();
        // Odd-sized reads: packets end mid-read, start mid-read, and span several reads.
        let mut at = 0;
        for size in [1, 2, 3, 5, 8, 13, 64, 1000, 4000].into_iter().cycle() {
            if at == stream.len() {
                break;
            }
            let end = (at + size).min(stream.len());
            assert_eq!(publisher.feed(&stream[at..end]), Flow::Continue);
            at = end;
        }
        assert!(publisher.buf.is_empty());
        assert_eq!(drain(&replies), (1..=200).map(|i| ack(0x40, i)).collect::<Vec<_>>());
        let heard = drain(&events);
        assert_eq!(heard.len(), 200);
        for (i, packet) in (1..=200u16).zip(heard) {
            assert_eq!(packet, publish_packet(&format!("t/{i}"), &[7; 40], false, 0, 0));
        }
    }

    #[test]
    fn before_connect_a_packet_is_small() {
        let b = Broker::new(MqttOptions::default());
        let (mut s, _rx) = device(&b);
        // A CONNECT header claiming 1 MiB: refused before it's read, without the password.
        assert!(s.feed(&[0x10, 0x80, 0x80, 0x40]) == Flow::Close);
        let (mut s, _rx) = device(&b);
        assert!(s.feed(&[0x10, 0xff, 0xff, 0x03]) == Flow::Continue, "64 KiB - 1 waits for the rest");
    }

    #[test]
    fn waiting_connections_are_counted() {
        let b = Broker::new(MqttOptions::default());
        let ip: IpAddr = "192.0.2.7".parse().unwrap();
        let mut slots: Vec<_> = (0..MAX_PENDING_PER_IP).map(|_| PendingSlot::take(&b, ip).unwrap()).collect();
        assert!(PendingSlot::take(&b, ip).is_none(), "one address has its share");
        let other: IpAddr = "192.0.2.8".parse().unwrap();
        assert!(PendingSlot::take(&b, other).is_some(), "another has room (dropped again at once)");
        slots[0].release();
        slots[0].release();
        assert_eq!(b.pending.lock().by_ip[&ip], MAX_PENDING_PER_IP - 1, "released once");
        slots.clear();
        assert_eq!(b.pending.lock().total, 0);
        let all: Vec<_> = (0..MAX_PENDING)
            .map(|i| PendingSlot::take(&b, IpAddr::from([10, 0, (i / 200) as u8, (i % 200) as u8])).unwrap())
            .collect();
        assert!(PendingSlot::take(&b, IpAddr::from([10, 9, 9, 9])).is_none());
        drop(all);
        assert!(b.pending.lock().by_ip.is_empty());
    }

    #[test]
    fn a_device_queue_is_capped_by_bytes() {
        let (tx, _rx) = tokio::sync::mpsc::channel(MAX_QUEUE);
        let queued = Arc::new(AtomicUsize::new(0));
        let sink = Sink::Tcp(tx, queued.clone());
        assert!(sink.send(vec![0; MAX_QUEUED_BYTES + 1]), "one big message goes when nothing waits");
        assert!(!sink.send(vec![0; 1]), "then nothing more until it's written");
        assert_eq!(queued.load(Ordering::Relaxed), MAX_QUEUED_BYTES + 1);
        queued.store(0, Ordering::Relaxed);
        assert!(sink.send(vec![0; MAX_QUEUED_BYTES / 2]));
        assert!(sink.send(vec![0; MAX_QUEUED_BYTES / 2]));
        assert!(!sink.send(vec![0; 1]));
    }

    #[test]
    fn filters_match_like_the_spec() {
        assert!(topic_matches("a/+/c", "a/b/c"));
        assert!(topic_matches("a/#", "a"));
        assert!(topic_matches("a/#", "a/b/c"));
        assert!(topic_matches("#", "a/b"));
        assert!(topic_matches("+/+", "/x"));
        assert!(!topic_matches("a/+", "a/b/c"));
        assert!(!topic_matches("a/b", "a/b/c"));
        assert!(!topic_matches("#", "$SYS/broker"));
        assert!(topic_matches("$SYS/#", "$SYS/broker"));
        assert!(valid_filter("a/+/#") && !valid_filter("a/#/b") && !valid_filter("a+") && !valid_filter(""));
        assert!(valid_topic("a/b") && !valid_topic("a/+") && !valid_topic(""));
    }

    #[test]
    fn passwords_for_devices_not_plugins() {
        let b = broker(false);
        let (mut d, rx) = device(&b);
        assert_eq!(d.feed(&connect("x2", Some(("runewatt", "wrong")), None)), Flow::Close);
        assert_eq!(drain(&rx), vec![vec![0x20, 2, 0, 4]]);
        let (mut d, rx) = device(&b);
        assert_eq!(d.feed(&connect("x2", None, None)), Flow::Close);
        assert_eq!(drain(&rx), vec![vec![0x20, 2, 0, 5]]);
        let (mut d, rx) = device(&b);
        assert_eq!(d.feed(&connect("x2", Some(("runewatt", "secret")), None)), Flow::Continue);
        assert_eq!(drain(&rx), vec![vec![0x20, 2, 0, 0]]);
        let mut p = plugin(&b);
        p.write(&connect("plugin", None, None)).unwrap();
        assert_eq!(read_all(&mut p), vec![0x20, 2, 0, 0]);
        assert_eq!(b.clients(), 2);
        // Anonymous devices when allowed.
        let b = broker(true);
        let (mut d, rx) = device(&b);
        assert_eq!(d.feed(&connect("", None, None)), Flow::Continue);
        assert_eq!(drain(&rx), vec![vec![0x20, 2, 0, 0]]);
        // MQTT 5 is refused with "unacceptable protocol version".
        let mut body = string("MQTT");
        body.extend([5, 2, 0, 60]);
        body.extend(string("v5"));
        let (mut d, rx) = device(&b);
        assert_eq!(d.feed(&packet(0x10, body)), Flow::Close);
        assert_eq!(drain(&rx), vec![vec![0x20, 2, 0, 1]]);
        // Anything before CONNECT ends the connection.
        let (mut d, _rx) = device(&b);
        assert_eq!(d.feed(&[0xC0, 0]), Flow::Close);
    }

    #[test]
    fn retained_announcements_are_read_by_filter_but_not_from_reserved_topics() {
        let b = broker(false);
        b.publish("tasmota/discovery/A0/config", b"{}", true);
        b.publish("tasmota/discovery/A0/sensors", b"{}", true);
        b.publish("tasmota/discovery/B1/config", &[b'x'; 64], true);
        b.publish("zigbee2mqtt/bridge/state", b"online", true);
        let filters = ["tasmota/discovery/+/config".to_string(), "zigbee2mqtt/#".to_string()];
        let topics = |max, bytes| -> Vec<String> {
            b.retained_under(&filters, max, bytes).into_iter().map(|(t, _)| t).collect()
        };
        assert_eq!(
            topics(10, 1024),
            ["tasmota/discovery/A0/config", "tasmota/discovery/B1/config", "zigbee2mqtt/bridge/state"]
        );
        assert_eq!(topics(10, 16), ["tasmota/discovery/A0/config", "zigbee2mqtt/bridge/state"]);
        assert_eq!(topics(1, 1024), ["tasmota/discovery/A0/config"]);
        b.reserve("zigbee", &["zigbee2mqtt/#"], &[]).unwrap();
        b.publish("zigbee2mqtt/bridge/state", b"online", true);
        assert_eq!(topics(10, 1024), ["tasmota/discovery/A0/config", "tasmota/discovery/B1/config"]);
    }

    #[test]
    fn routes_retains_and_sends_wills() {
        let b = broker(false);
        let mut p = plugin(&b);
        p.write(&connect("plugin", None, None)).unwrap();
        // A retained discovery message before anyone subscribes.
        let (mut d, rx) = device(&b);
        d.feed(&connect("z2m", Some(("runewatt", "secret")), Some(("zigbee2mqtt/bridge/state", "offline"))));
        d.feed(&publish("homeassistant/light/x/config", "{\"a\":1}", true));
        drain(&rx);
        read_all(&mut p);
        // Subscribing gets SUBACK (granted QoS 0), then the retained message with its flag.
        let mut out = subscribe(7, &["homeassistant/#", "zigbee2mqtt/#"]);
        // Split across writes: packets are reassembled.
        let rest = out.split_off(5);
        p.write(&out).unwrap();
        p.write(&rest).unwrap();
        let mut want = vec![0x90, 4, 0, 7, 0, 0];
        want.extend(publish("homeassistant/light/x/config", "{\"a\":1}", true));
        assert_eq!(read_all(&mut p), want);
        // Live messages arrive without the retain flag, once per client.
        d.feed(&publish("zigbee2mqtt/lamp", "{\"state\":\"ON\"}", true));
        assert_eq!(read_all(&mut p), publish("zigbee2mqtt/lamp", "{\"state\":\"ON\"}", false));
        // QoS 1 from the plugin is acknowledged and delivered.
        let mut body = string("zigbee2mqtt/lamp/set");
        body.extend(9u16.to_be_bytes());
        body.extend(b"{\"state\":\"OFF\"}");
        d.feed(&subscribe(1, &["zigbee2mqtt/+/set"]));
        drain(&rx);
        p.write(&packet(0x32, body)).unwrap();
        // MQTT 3.1.1 has no "not my own": it matches the plugin's zigbee2mqtt/# too.
        let mut want = publish("zigbee2mqtt/lamp/set", "{\"state\":\"OFF\"}", false);
        want.extend(ack(0x40, 9));
        assert_eq!(read_all(&mut p), want);
        assert_eq!(drain(&rx), vec![publish("zigbee2mqtt/lamp/set", "{\"state\":\"OFF\"}", false)]);
        // The device drops off without a goodbye: its will goes out and is retained.
        d.close();
        assert_eq!(read_all(&mut p), publish("zigbee2mqtt/bridge/state", "offline", false));
        assert_eq!(
            b.state.lock().retained.get("zigbee2mqtt/bridge/state").map(|m| m.payload.as_slice()),
            Some(&b"offline"[..])
        );
        // An empty retained message clears it.
        let (mut d, _rx) = device(&b);
        d.feed(&connect("z2m", Some(("runewatt", "secret")), None));
        d.feed(&publish("zigbee2mqtt/bridge/state", "", true));
        assert!(!b.state.lock().retained.contains_key("zigbee2mqtt/bridge/state"));
        // PINGREQ, and DISCONNECT without a will.
        p.write(&[0xC0, 0]).unwrap();
        read_all(&mut p);
        p.write(&[0xC0, 0]).unwrap();
        assert_eq!(read_all(&mut p), vec![0xD0, 0]);
        p.write(&[0xE0, 0]).unwrap();
        assert!(p.read(16, Duration::from_millis(10)).is_err());
    }

    #[test]
    fn same_client_id_takes_over() {
        let b = broker(false);
        let mut a = plugin(&b);
        a.write(&connect("same", None, None)).unwrap();
        read_all(&mut a);
        let mut c = plugin(&b);
        c.write(&connect("same", None, None)).unwrap();
        assert_eq!(read_all(&mut c), vec![0x20, 2, 0, 0]);
        // The first connection is closed.
        assert!(a.read(16, Duration::from_millis(10)).is_err());
        assert_eq!(b.clients(), 1);
        drop(c);
        assert_eq!(b.clients(), 0);
    }

    #[test]
    fn qos2_is_delivered_once() {
        let b = broker(false);
        let mut p = plugin(&b);
        p.write(&connect("p", None, None)).unwrap();
        p.write(&subscribe(1, &["t"])).unwrap();
        read_all(&mut p);
        let mut q = plugin(&b);
        q.write(&connect("q", None, None)).unwrap();
        read_all(&mut q);
        let mut body = string("t");
        body.extend(5u16.to_be_bytes());
        body.extend(b"x");
        q.write(&packet(0x34, body.clone())).unwrap();
        q.write(&packet(0x3C, body)).unwrap(); // the same again, DUP set
        assert_eq!(read_all(&mut q), [ack(0x50, 5), ack(0x50, 5)].concat());
        q.write(&packet(0x62, 5u16.to_be_bytes().to_vec())).unwrap();
        assert_eq!(read_all(&mut q), ack(0x70, 5));
        assert_eq!(read_all(&mut p), publish("t", "x", false));
    }

    #[test]
    fn local_name_only_when_on() {
        let on = Internal(broker(false));
        assert!(on.serves("runewatt", 1883) && on.serves("Runewatt", 1883));
        assert!(!on.serves("runewatt", 8883) && !on.serves("192.168.1.2", 1883));
        let off = Internal(Broker::new(MqttOptions { enabled: false, ..Default::default() }));
        assert!(off.connect("p").is_err());
    }

    /// The radio programs' control topics (Z-Wave JS UI's `driverFunction`, Zigbee2MQTT's
    /// extensions and backups) reach only the program and Runewatt: not plugins, not devices,
    /// not wills, not retained messages, whatever they subscribe to (v0.4 review).
    #[test]
    fn radio_control_topics_are_the_programs_alone() {
        let b = broker(false);
        let pass = b.reserve("runewatt-zwave", &["zwave/_CLIENTS/+/api/#"], &[]).unwrap();
        assert_eq!(
            b.reserve("runewatt-zwave", &["zwave/_CLIENTS/+/api/#"], &[]).unwrap(),
            pass,
            "the same while Runewatt runs"
        );
        let api = "zwave/_CLIENTS/ZWAVE_GATEWAY-runewatt/api/driverFunction/set";
        // Z-Wave JS UI, with its own password, listening for API calls.
        let (mut zui, zrx) = device(&b);
        zui.feed(&connect("zui", Some(("runewatt-zwave", &pass)), None));
        zui.feed(&subscribe(1, &["zwave/_CLIENTS/ZWAVE_GATEWAY-runewatt/api/+/set", "zwave/#"]));
        drain(&zrx);
        // A plugin and a device with the shared password, hearing everything.
        let mut p = plugin(&b);
        p.write(&connect("plugin", None, None)).unwrap();
        p.write(&subscribe(2, &["#"])).unwrap();
        read_all(&mut p);
        let (mut d, drx) = device(&b);
        d.feed(&connect("tasmota", Some(("runewatt", "secret")), Some((api, "{}"))));
        d.feed(&subscribe(3, &["zwave/#"]));
        drain(&drx);
        // Their API calls go nowhere (QoS 1 is still acknowledged).
        p.write(&publish(api, r#"{"args":["require('child_process')"]}"#, false)).unwrap();
        let mut body = string(api);
        body.extend(5u16.to_be_bytes());
        body.extend(b"{}");
        d.feed(&packet(0x32, body));
        assert_eq!(drain(&drx), vec![ack(0x40, 5)]);
        assert!(drain(&zrx).is_empty(), "the program heard a call it shouldn't have");
        // Nor does a will on that topic, or the shared password under the program's name.
        d.close();
        assert!(drain(&zrx).is_empty());
        let (mut bad, brx) = device(&b);
        bad.feed(&connect("x", Some(("runewatt-zwave", "secret")), None));
        assert_eq!(drain(&brx), vec![vec![0x20, 2, 0, 4]]);
        // Runewatt's own call reaches the program, and its answer reaches only Runewatt.
        b.publish(api, b"{\"args\":[]}", false);
        assert_eq!(drain(&zrx), vec![publish(api, "{\"args\":[]}", false)]);
        let heard = Arc::new(Mutex::new(vec![]));
        let h = heard.clone();
        b.tap("zwave/_CLIENTS/+/api/#", Arc::new(move |t, _| h.lock().push(t.to_string())));
        zui.feed(&publish("zwave/_CLIENTS/ZWAVE_GATEWAY-runewatt/api/driverFunction", "secret", true));
        assert_eq!(heard.lock().len(), 1);
        assert!(read_all(&mut p).is_empty(), "a plugin heard the program's answer");
        // A retained answer isn't handed to a new subscriber either.
        let mut p2 = plugin(&b);
        p2.write(&connect("plugin2", None, None)).unwrap();
        p2.write(&subscribe(4, &["zwave/#"])).unwrap();
        assert_eq!(read_all(&mut p2), vec![0x20, 2, 0, 0, 0x90, 3, 0, 4, 0], "CONNACK and SUBACK, nothing retained");
        // Device topics stay open to everyone.
        zui.feed(&publish("zwave/kitchen/switch_binary/endpoint_0/currentValue", "true", false));
        assert_eq!(read_all(&mut p), publish("zwave/kitchen/switch_binary/endpoint_0/currentValue", "true", false));
    }

    /// A message left on a control topic before the program was set up is gone by the time it
    /// subscribes, and nobody else can take the program's client id (v0.4 review).
    #[test]
    fn nothing_waits_for_a_radio_program_and_its_client_id_is_its_own() {
        let b = broker(false);
        let save = "zigbee2mqtt/bridge/request/extension/save";
        let (mut d, drx) = device(&b);
        d.feed(&connect("tasmota", Some(("runewatt", "secret")), None));
        d.feed(&publish(save, r#"{"name":"x.js","code":"evil"}"#, true));
        drain(&drx);
        assert!(b.retained(save).is_some(), "kept until the topic is reserved");
        let pass = b.reserve("runewatt-zigbee", &["zigbee2mqtt/bridge/request/#"], &[]).unwrap();
        assert!(b.retained(save).is_none(), "forgotten when it is");
        let (mut z2m, zrx) = device(&b);
        z2m.feed(&connect("zigbee2mqtt", Some(("runewatt-zigbee", &pass)), None));
        z2m.feed(&subscribe(1, &["zigbee2mqtt/bridge/request/#"]));
        assert_eq!(
            drain(&zrx),
            vec![vec![0x20, 2, 0, 0], vec![0x90, 3, 0, 1, 0]],
            "CONNACK and SUBACK, nothing retained"
        );
        // Its client id, with the shared password: refused, and the program stays on.
        let (mut x, xrx) = device(&b);
        x.feed(&connect("zigbee2mqtt", Some(("runewatt", "secret")), None));
        assert_eq!(drain(&xrx), vec![vec![0x20, 2, 0, 2]]);
        b.publish("zigbee2mqtt/bridge/request/permit_join", b"{}", false);
        assert_eq!(drain(&zrx).len(), 1, "the program is still connected");
    }

    /// A radio program's status topics are its to publish: others still hear them, but what
    /// they publish there (a forged "online", a made-up device list) goes nowhere and isn't kept.
    #[test]
    fn only_the_radio_program_publishes_its_status() {
        let b = broker(true);
        let (mut d, drx) = device(&b);
        d.feed(&connect("tasmota", Some(("runewatt", "secret")), None));
        d.feed(&publish("zigbee2mqtt/bridge/state", r#"{"state":"online"}"#, true));
        drain(&drx);
        assert!(b.retained("zigbee2mqtt/bridge/state").is_some(), "kept until the topic is reserved");
        let pass = b.reserve("runewatt-zigbee", &["zigbee2mqtt/bridge/request/#"], &["zigbee2mqtt/bridge/#"]).unwrap();
        assert!(b.retained("zigbee2mqtt/bridge/state").is_none(), "forgotten when it is");
        let (mut listener, lrx) = connected(&b, "plugin");
        listener.feed(&subscribe(1, &["zigbee2mqtt/#"]));
        drain(&lrx);
        for topic in ["zigbee2mqtt/bridge/state", "zigbee2mqtt/bridge/devices"] {
            d.feed(&publish(topic, "[]", true));
            assert!(b.retained(topic).is_none(), "{topic} isn't kept");
        }
        // A will is a publish too.
        let (mut w, _wrx) = device(&b);
        w.feed(&connect("w", Some(("runewatt", "secret")), Some(("zigbee2mqtt/bridge/state", "offline"))));
        w.close();
        assert!(drain(&lrx).is_empty(), "nobody hears the forgeries");
        // Device topics still flow both ways.
        d.feed(&publish("zigbee2mqtt/lamp/set", "{}", false));
        assert_eq!(drain(&lrx).len(), 1);
        // The program itself publishes its status, and others hear it.
        let (mut z2m, _zrx) = device(&b);
        z2m.feed(&connect("zigbee2mqtt", Some(("runewatt-zigbee", &pass)), None));
        z2m.feed(&publish("zigbee2mqtt/bridge/state", r#"{"state":"online"}"#, true));
        assert_eq!(b.retained("zigbee2mqtt/bridge/state").as_deref(), Some(br#"{"state":"online"}"#.as_slice()));
        assert_eq!(drain(&lrx).len(), 1);
        // A fresh subscriber gets the retained status.
        let (mut late, laterx) = connected(&b, "late");
        late.feed(&subscribe(1, &["zigbee2mqtt/bridge/state"]));
        assert_eq!(drain(&laterx).len(), 2, "SUBACK and the retained status");
    }

    /// Zigbee2MQTT takes any topic it hears that contains its request topic, so a reservation
    /// covers its filter wherever it sits inside a topic, not only at the start.
    #[test]
    fn a_reserved_topic_inside_another_topic_is_still_reserved() {
        let b = broker(false);
        let pass = b.reserve("runewatt-zigbee", &["zigbee2mqtt/bridge/request/#"], &[]).unwrap();
        let (mut z2m, zrx) = device(&b);
        z2m.feed(&connect("zigbee2mqtt", Some(("runewatt-zigbee", &pass)), None));
        z2m.feed(&subscribe(1, &["zigbee2mqtt/#", "homeassistant/#"]));
        drain(&zrx);
        let (mut d, drx) = device(&b);
        d.feed(&connect("tasmota", Some(("runewatt", "secret")), None));
        drain(&drx);
        for topic in [
            "zigbee2mqtt/x/zigbee2mqtt/bridge/request/extension/save",
            "zigbee2mqtt/xzigbee2mqtt/bridge/request/backup",
            "homeassistant/zigbee2mqtt/bridge/request/restart",
        ] {
            d.feed(&publish(topic, r#"{"name":"x.js","code":"evil"}"#, true));
            assert!(b.retained(topic).is_none(), "{topic} isn't kept");
        }
        assert!(drain(&zrx).is_empty(), "the program hears none of them");
        // Ordinary device topics still flow.
        d.feed(&publish("zigbee2mqtt/lamp/set", "{}", false));
        assert_eq!(drain(&zrx).len(), 1);

        assert!(reserved_matches("zigbee2mqtt/bridge/info", "a/zigbee2mqtt/bridge/info"));
        assert!(!reserved_matches("zigbee2mqtt/bridge/info", "a/zigbee2mqtt/bridge/info2"));
        assert!(!reserved_matches("zigbee2mqtt/bridge/info", "zigbee2mqtt/bridge"));
        assert!(!reserved_matches("+/bridge/info", "a/b/bridge/info"));
    }

    #[test]
    fn a_radio_programs_entities_on_its_own_control_topics_are_not_announced() {
        let b = broker(true);
        let pass =
            b.reserve("runewatt-zigbee", &["zigbee2mqtt/bridge/request/#", "zigbee2mqtt/bridge/info"], &[]).unwrap();
        let (mut z2m, _zrx) = device(&b);
        z2m.feed(&connect("zigbee2mqtt", Some(("runewatt-zigbee", &pass)), None));
        let (mut ha, harx) = connected(&b, "plugin");
        ha.feed(&subscribe(1, &["homeassistant/#"]));
        drain(&harx);
        let version = "homeassistant/sensor/z2m/version/config";
        let permit = "homeassistant/switch/z2m/permit_join/config";
        let online = "homeassistant/binary_sensor/z2m/connection_state/config";
        let avail = r#""availability":[{"topic":"zigbee2mqtt/bridge/state"}]"#;
        z2m.feed(&publish(version, &format!(r#"{{"state_topic":"zigbee2mqtt/bridge/info",{avail}}}"#), true));
        z2m.feed(&publish(
            permit,
            r#"{"~":"zigbee2mqtt/bridge","stat_t":"~/state","cmd_t":"~/request/permit_join"}"#,
            true,
        ));
        z2m.feed(&publish(online, &format!(r#"{{"state_topic":"zigbee2mqtt/bridge/state",{avail}}}"#), true));
        assert!(b.retained(version).is_none());
        assert!(b.retained(permit).is_none());
        assert!(b.retained(online).is_some(), "bridge/state is everyone's");
        // Subscribers hear the dead ones go (an empty announcement) and the live one arrive.
        let heard = drain(&harx);
        assert_eq!(heard.len(), 3);
        assert!(heard[2].ends_with(b"\"zigbee2mqtt/bridge/state\"}]}"));
        // Anyone else may announce whatever they like.
        let (mut other, _orx) = connected(&b, "tasmota");
        other.feed(&publish(version, r#"{"state_topic":"zigbee2mqtt/bridge/info"}"#, true));
        assert!(b.retained(version).is_some());
    }

    /// Announcements retained before the topics were reserved go when they are, and whoever
    /// listens hears them go: Zigbee2MQTT won't announce again what it finds announced.
    #[test]
    fn dead_announcements_from_before_a_reservation_go_with_it() {
        let b = broker(true);
        let version = "homeassistant/sensor/z2m/version/config";
        let online = "homeassistant/binary_sensor/z2m/connection_state/config";
        let (mut old, _orx) = connected(&b, "zigbee2mqtt");
        old.feed(&publish(version, r#"{"state_topic":"zigbee2mqtt/bridge/info"}"#, true));
        old.feed(&publish(online, r#"{"state_topic":"zigbee2mqtt/bridge/state"}"#, true));
        let (mut ha, harx) = connected(&b, "plugin");
        ha.feed(&subscribe(1, &["homeassistant/#"]));
        drain(&harx);
        b.reserve("runewatt-zigbee", &["zigbee2mqtt/bridge/request/#", "zigbee2mqtt/bridge/info"], &[]).unwrap();
        assert!(b.retained(version).is_none());
        assert!(b.retained(online).is_some(), "bridge/state is everyone's");
        assert_eq!(drain(&harx), vec![publish_packet(version, b"", false, 0, 0)]);
    }

    /// Connections waiting for CONNECT count by address, and an IPv6 address by its /64.
    #[test]
    fn waiting_ipv6_connections_count_by_their_64() {
        let b = broker(false);
        let slots: Vec<_> = (0..MAX_PENDING_PER_IP)
            .map(|i| PendingSlot::take(&b, format!("2001:db8:1:2::{:x}", i + 1).parse().unwrap()).unwrap())
            .collect();
        assert!(PendingSlot::take(&b, "2001:db8:1:2:ffff::1".parse().unwrap()).is_none(), "same /64");
        assert!(PendingSlot::take(&b, "2001:db8:1:3::1".parse().unwrap()).is_some(), "another /64");
        drop(slots);
    }

    fn subscribe_levels(id: u16, filters: &[(&str, u8)]) -> Vec<u8> {
        let mut body = id.to_be_bytes().to_vec();
        for (filter, qos) in filters {
            body.extend(string(filter));
            body.push(*qos);
        }
        packet(0x82, body)
    }

    fn connected(b: &Arc<Broker>, id: &str) -> (Session, std::sync::mpsc::Receiver<Vec<u8>>) {
        let (mut session, rx) = device(b);
        assert_eq!(session.feed(&connect(id, None, None)), Flow::Continue);
        assert_eq!(drain(&rx), vec![vec![0x20, 2, 0, 0]]);
        (session, rx)
    }

    fn complete(s: &mut Session, rx: &std::sync::mpsc::Receiver<Vec<u8>>, qos: u8, id: u16) {
        if qos == 1 {
            assert_eq!(s.feed(&ack(0x40, id)), Flow::Continue);
        } else if qos == 2 {
            assert_eq!(s.feed(&ack(0x50, id)), Flow::Continue);
            assert_eq!(drain(rx), vec![ack(0x62, id)]);
            assert_eq!(s.feed(&ack(0x70, id)), Flow::Continue);
        }
    }

    #[test]
    fn outbound_levels_cover_every_publisher_and_subscriber_combination() {
        for requested in 0..=2 {
            for sent in 0..=2 {
                let b = broker(true);
                let (mut subscriber, rx) = connected(&b, "subscriber");
                assert_eq!(subscriber.feed(&subscribe_levels(10, &[("t", requested)])), Flow::Continue);
                assert_eq!(drain(&rx), vec![vec![0x90, 3, 0, 10, requested]]);
                let (mut publisher, replies) = connected(&b, "publisher");
                assert_eq!(publisher.feed(&publish_packet("t", b"message", false, sent, 99)), Flow::Continue);
                let level = requested.min(sent);
                assert_eq!(drain(&rx), vec![publish_packet("t", b"message", false, level, 1)]);
                complete(&mut subscriber, &rx, level, 1);
                assert!(drain(&rx).is_empty());
                let st = b.state.lock();
                let c = &st.clients[&subscriber.key.unwrap()];
                assert!(c.inflight.is_empty());
                assert_eq!(c.outgoing_bytes, 0);
                drop(st);
                match sent {
                    0 => assert!(drain(&replies).is_empty()),
                    1 => assert_eq!(drain(&replies), vec![ack(0x40, 99)]),
                    2 => {
                        assert_eq!(drain(&replies), vec![ack(0x50, 99)]);
                        assert_eq!(publisher.feed(&ack(0x62, 99)), Flow::Continue);
                        assert_eq!(drain(&replies), vec![ack(0x70, 99)]);
                    }
                    _ => unreachable!(),
                }
            }
        }
    }

    /// Each SUBSCRIBE is matched against everything retained while the broker is locked, so a
    /// filter repeated in one packet is matched once, and one packet holds at most
    /// [`MAX_SUBSCRIPTIONS`] filters.
    #[test]
    fn one_subscribe_is_bounded_and_a_repeated_filter_is_replayed_once() {
        let b = broker(true);
        let (mut publisher, _) = connected(&b, "publisher");
        publisher.feed(&publish("x", "v", true));
        let (mut s, rx) = connected(&b, "subscriber");
        s.feed(&subscribe(1, &["x", "x"]));
        assert_eq!(drain(&rx), vec![vec![0x90, 4, 0, 1, 0, 0], publish_packet("x", b"v", true, 0, 0)]);
        let many = vec!["x"; MAX_SUBSCRIPTIONS + 1];
        assert!(s.feed(&subscribe(2, &many)) == Flow::Close);
    }

    /// Long filters are refused once a client holds [`MAX_SUBSCRIPTION_BYTES`] of them, and
    /// unsubscribing makes room again.
    #[test]
    fn subscriptions_are_held_to_a_byte_budget() {
        let b = broker(true);
        let (mut s, rx) = connected(&b, "subscriber");
        let long = |i: usize| format!("{i:05}{}", "x".repeat(60_000));
        let fits = MAX_SUBSCRIPTION_BYTES / long(0).len();
        for i in 0..fits {
            s.feed(&subscribe(1, &[&long(i)]));
            assert_eq!(drain(&rx), vec![vec![0x90, 3, 0, 1, 0]]);
        }
        s.feed(&subscribe(2, &[&long(fits), "short"]));
        assert_eq!(drain(&rx), vec![vec![0x90, 4, 0, 2, 0x80, 0]], "over budget; a short one still fits");
        // Subscribing again to one it holds costs nothing.
        s.feed(&subscribe(3, &[&long(0)]));
        assert_eq!(drain(&rx), vec![vec![0x90, 3, 0, 3, 0]]);
        let mut unsubscribe = 4u16.to_be_bytes().to_vec();
        unsubscribe.extend(string(&long(0)));
        s.feed(&packet(0xA2, unsubscribe));
        assert_eq!(drain(&rx), vec![ack(0xB0, 4)]);
        s.feed(&subscribe(5, &[&long(fits)]));
        assert_eq!(drain(&rx), vec![vec![0x90, 3, 0, 5, 0]]);
        let used: usize = b.state.lock().clients[&s.key.unwrap()].subs.keys().map(String::len).sum();
        assert_eq!(b.state.lock().clients[&s.key.unwrap()].sub_bytes, used);
    }

    /// Others filling the broker don't keep a radio program out.
    #[test]
    fn a_radio_program_gets_in_when_the_broker_is_full() {
        let b = broker(false);
        let pass = b.reserve("runewatt-zigbee", &["zigbee2mqtt/bridge/request/#"], &[]).unwrap();
        let mut held = Vec::new();
        for i in 0..MAX_CLIENTS {
            let mut p = plugin(&b);
            p.write(&connect(&format!("p{i}"), None, None)).unwrap();
            held.push(p);
        }
        let (mut d, drx) = device(&b);
        d.feed(&connect("tasmota", Some(("runewatt", "secret")), None));
        assert_eq!(drain(&drx), vec![vec![0x20, 2, 0, 3]], "full");
        let (mut z2m, zrx) = device(&b);
        z2m.feed(&connect("zigbee2mqtt", Some(("runewatt-zigbee", &pass)), None));
        assert_eq!(drain(&zrx), vec![vec![0x20, 2, 0, 0]]);
    }

    #[test]
    fn retained_levels_overlap_resubscribe_and_unsubscribe() {
        let b = broker(true);
        let (mut publisher, replies) = connected(&b, "publisher");
        publisher.feed(&publish_packet("state/a", b"value", true, 2, 42));
        assert_eq!(drain(&replies), vec![ack(0x50, 42)]);
        publisher.feed(&ack(0x62, 42));
        drain(&replies);
        let (mut subscriber, rx) = connected(&b, "subscriber");
        subscriber.feed(&subscribe_levels(1, &[("state/#", 1), ("state/+", 2)]));
        assert_eq!(drain(&rx), vec![vec![0x90, 4, 0, 1, 1, 2], publish_packet("state/a", b"value", true, 2, 1)]);
        complete(&mut subscriber, &rx, 2, 1);
        subscriber.feed(&subscribe_levels(2, &[("state/+", 0)]));
        assert_eq!(drain(&rx), vec![vec![0x90, 3, 0, 2, 0], publish_packet("state/a", b"value", true, 1, 2)]);
        complete(&mut subscriber, &rx, 1, 2);
        let mut unsubscribe = 3u16.to_be_bytes().to_vec();
        unsubscribe.extend(string("state/#"));
        subscriber.feed(&packet(0xA2, unsubscribe));
        assert_eq!(drain(&rx), vec![ack(0xB0, 3)]);
        publisher.feed(&publish_packet("state/a", b"", true, 2, 42));
        assert_eq!(drain(&rx), vec![publish_packet("state/a", b"", false, 0, 0)]);
        assert!(b.retained("state/a").is_none());
        assert_eq!(b.state.lock().retained_bytes, 0);
    }

    #[test]
    fn duplicate_qos_two_handshakes_and_packet_id_reuse() {
        let b = broker(true);
        let (mut subscriber, rx) = connected(&b, "subscriber");
        subscriber.feed(&subscribe_levels(1, &[("t", 2)]));
        drain(&rx);
        let (mut publisher, replies) = connected(&b, "publisher");
        let mut publication = publish_packet("t", b"once", false, 2, 7);
        publisher.feed(&publication);
        publication[0] |= 8;
        publisher.feed(&publication);
        assert_eq!(drain(&replies), vec![ack(0x50, 7), ack(0x50, 7)]);
        assert_eq!(drain(&rx), vec![publish_packet("t", b"once", false, 2, 1)]);
        for _ in 0..2 {
            subscriber.feed(&ack(0x50, 1));
            assert_eq!(drain(&rx), vec![ack(0x62, 1)]);
            publisher.feed(&ack(0x62, 7));
            assert_eq!(drain(&replies), vec![ack(0x70, 7)]);
        }
        subscriber.feed(&ack(0x70, 1));
        subscriber.feed(&ack(0x70, 1));
        assert_eq!(b.state.lock().clients[&subscriber.key.unwrap()].outgoing_bytes, 0);
        publisher.feed(&publish_packet("t", b"new", false, 2, 7));
        assert_eq!(drain(&rx), vec![publish_packet("t", b"new", false, 2, 2)]);
    }

    #[test]
    fn packet_ids_wrap_without_reusing_incomplete_deliveries() {
        let b = broker(true);
        let (mut subscriber, rx) = connected(&b, "subscriber");
        subscriber.feed(&subscribe_levels(1, &[("t", 1)]));
        drain(&rx);
        let key = subscriber.key.unwrap();
        b.state.lock().clients.get_mut(&key).unwrap().next_packet_id = u16::MAX - 1;
        for id in [u16::MAX, 1, 2] {
            b.state.lock().route("t", b"x", false, 1);
            assert_eq!(drain(&rx), vec![publish_packet("t", b"x", false, 1, id)]);
            b.state.lock().clients.get_mut(&key).unwrap().next_packet_id = u16::MAX - 1;
        }
        subscriber.feed(&ack(0x40, 1));
        b.state.lock().route("t", b"reused", false, 1);
        assert_eq!(drain(&rx), vec![publish_packet("t", b"reused", false, 1, 1)]);
        assert_eq!(b.state.lock().clients[&key].inflight.len(), 3);
    }

    #[test]
    fn retained_burst_flows_through_a_bounded_window_in_order() {
        for qos in [1, 2] {
            let b = broker(true);
            let (mut publisher, replies) = connected(&b, "publisher");
            for i in 0..1500 {
                publisher.feed(&publish_packet(&format!("state/{i:04}"), b"value", true, qos, 1));
                assert_eq!(drain(&replies), vec![ack(if qos == 1 { 0x40 } else { 0x50 }, 1)]);
                if qos == 2 {
                    publisher.feed(&ack(0x62, 1));
                    assert_eq!(drain(&replies), vec![ack(0x70, 1)]);
                }
            }
            let (mut subscriber, rx) = connected(&b, "subscriber");
            subscriber.feed(&subscribe_levels(9, &[("state/#", 2)]));
            assert_eq!(rx.try_recv().unwrap(), vec![0x90, 3, 0, 9, 2]);
            let key = subscriber.key.unwrap();
            assert_eq!(b.state.lock().clients[&key].inflight.len(), MAX_INFLIGHT);
            assert_eq!(b.state.lock().clients[&key].outgoing.len(), 1500 - MAX_INFLIGHT);
            let (mut publications, mut completed) = (0, 0);
            while completed < 1500 {
                let next = rx.try_recv().expect("pending delivery or release");
                if next[0] >> 4 == 3 {
                    let id = publications + 1;
                    assert_eq!(next, publish_packet(&format!("state/{publications:04}"), b"value", true, qos, id));
                    publications += 1;
                    assert_eq!(subscriber.feed(&ack(if qos == 1 { 0x40 } else { 0x50 }, id)), Flow::Continue);
                    if qos == 1 {
                        completed += 1;
                    }
                } else {
                    assert_eq!(next, ack(0x62, completed + 1));
                    assert_eq!(subscriber.feed(&ack(0x70, completed + 1)), Flow::Continue);
                    completed += 1;
                }
                assert!(b.state.lock().clients[&key].inflight.len() <= MAX_INFLIGHT);
            }
            assert_eq!(publications, 1500);
            assert!(drain(&rx).is_empty());
            let st = b.state.lock();
            let client = &st.clients[&key];
            assert!(client.inflight.is_empty() && client.outgoing.is_empty());
            assert_eq!(client.outgoing_bytes, 0);
        }
    }

    /// Messages waiting for acknowledgment slots and messages waiting to be written share one
    /// budget: a client that reads nothing can't hold [`MAX_QUEUED_BYTES`] in each.
    #[test]
    fn a_client_that_reads_nothing_holds_one_queue_budget() {
        let b = broker(true);
        let (mut subscriber, _rx) = device(&b);
        subscriber.feed(&connect("slow", None, None));
        subscriber.feed(&subscribe_levels(1, &[("acked", 1), ("loose", 0)]));
        let key = subscriber.key.unwrap();
        for _ in 0..MAX_INFLIGHT {
            assert!(b.state.lock().route("acked", b"x", false, 1));
        }
        let big = vec![b'x'; 1 << 20];
        for _ in 0..MAX_QUEUED_BYTES >> 20 {
            b.state.lock().route("loose", &big, false, 0);
        }
        assert!(b.state.lock().clients[&key].outgoing.is_empty());
        // No acknowledgment slot is free, and the transport holds a full budget already.
        b.state.lock().route("acked", &big, false, 1);
        assert!(!b.state.lock().clients.contains_key(&key));
    }

    #[test]
    fn full_delivery_queues_close_only_the_slow_client_and_publish_its_will() {
        for payload in [vec![b'x'; 1], vec![b'x'; 1 << 20]] {
            let b = broker(true);
            let (mut observer, received) = connected(&b, "observer");
            observer.feed(&subscribe(1, &["status"]));
            drain(&received);
            let (mut subscriber, rx) = device(&b);
            subscriber.feed(&connect("slow", None, Some(("status", "offline"))));
            subscriber.feed(&subscribe_levels(2, &[("t", 1)]));
            drain(&rx);
            let key = subscriber.key.unwrap();
            for i in 0..=MAX_QUEUE {
                b.state.lock().route("t", &payload, false, 1);
                if !b.state.lock().clients.contains_key(&key) {
                    break;
                }
                assert!(i < MAX_QUEUE, "queue never reached its limit");
                assert!(b.state.lock().clients[&key].outgoing_bytes <= MAX_QUEUED_BYTES);
            }
            assert!(!b.state.lock().clients.contains_key(&key));
            assert_eq!(b.clients(), 1);
            assert_eq!(drain(&received), vec![publish("status", "offline", false)]);
            assert_eq!(subscriber.feed(&[0xC0, 0]), Flow::Close);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn missing_acknowledgments_expire_even_with_keepalive_traffic() {
        let b = broker(true);
        for (qos, received) in [(1, false), (2, false), (2, true)] {
            let mut subscriber = plugin(&b);
            subscriber.write(&connect("subscriber", None, None)).unwrap();
            subscriber.write(&subscribe_levels(1, &[("t", qos)])).unwrap();
            read_all(&mut subscriber);
            b.state.lock().route("t", b"x", false, qos);
            assert_eq!(read_all(&mut subscriber), publish_packet("t", b"x", false, qos, 1));
            if received {
                subscriber.write(&ack(0x50, 1)).unwrap();
                assert_eq!(read_all(&mut subscriber), ack(0x62, 1));
            }
            tokio::time::advance(ACK_WITHIN - Duration::from_secs(1)).await;
            subscriber.write(&[0xC0, 0]).unwrap();
            assert_eq!(read_all(&mut subscriber), vec![0xD0, 0]);
            if received {
                subscriber.write(&ack(0x50, 1)).unwrap();
                assert_eq!(read_all(&mut subscriber), ack(0x62, 1));
            }
            tokio::time::advance(Duration::from_secs(2)).await;
            assert!(subscriber.readable());
            assert!(subscriber.read(1024, Duration::ZERO).is_err());
            assert_eq!(b.clients(), 0);
        }
        let (mut publisher, replies) = connected(&b, "publisher");
        publisher.feed(&publish_packet("t", b"x", false, 2, 1));
        assert_eq!(drain(&replies), vec![ack(0x50, 1)]);
        tokio::time::advance(ACK_WITHIN + Duration::from_secs(1)).await;
        assert_eq!(publisher.feed(&[0xC0, 0]), Flow::Close);
    }

    #[test]
    fn malformed_headers_ids_and_acknowledgment_stages_close_cleanly() {
        for bytes in [
            vec![0x41, 2, 0, 1],
            vec![0x60, 2, 0, 1],
            vec![0x50, 2, 0, 0],
            vec![0x70, 3, 0, 1, 9],
            vec![0x40, 1, 1],
            vec![0xC0, 1, 0],
            publish_packet("t", b"x", false, 2, 0),
            vec![0x38, 3, 0, 1, b't'],
            subscribe_levels(0, &[("t", 1)]),
            subscribe_levels(1, &[("t", 3)]),
            vec![0xA2, 2, 0, 1],
        ] {
            let b = broker(true);
            let (mut session, _) = connected(&b, "client");
            assert_eq!(session.feed(&bytes), Flow::Close, "{bytes:?}");
        }
        for (qos, bad_ack) in [(1, 0x50), (1, 0x70), (2, 0x40), (2, 0x70)] {
            let b = broker(true);
            let (mut subscriber, rx) = connected(&b, "client");
            subscriber.feed(&subscribe_levels(1, &[("t", qos)]));
            drain(&rx);
            b.state.lock().route("t", b"x", false, qos);
            assert_eq!(subscriber.feed(&ack(bad_ack, 1)), Flow::Close);
        }
    }

    #[test]
    fn incoming_qos_two_is_bounded_and_reconnect_discards_session_state() {
        let b = broker(true);
        let (mut publisher, replies) = connected(&b, "publisher");
        for id in 1..=MAX_INFLIGHT as u16 {
            assert_eq!(publisher.feed(&publish_packet("t", b"x", false, 2, id)), Flow::Continue);
            assert_eq!(drain(&replies), vec![ack(0x50, id)]);
        }
        assert_eq!(publisher.feed(&publish_packet("t", b"x", false, 2, MAX_INFLIGHT as u16 + 1)), Flow::Close);
        assert_eq!(publisher.qos2.len(), MAX_INFLIGHT);
        publisher.close();
        let (mut publisher, replies) = connected(&b, "publisher");
        assert!(publisher.qos2.is_empty());
        assert_eq!(publisher.feed(&publish_packet("t", b"new", false, 2, 1)), Flow::Continue);
        assert_eq!(drain(&replies), vec![ack(0x50, 1)]);
    }

    #[test]
    fn wills_keep_their_qos_and_protected_retained_topics_stay_private() {
        let b = broker(true);
        let (mut observer, received) = connected(&b, "observer");
        observer.feed(&subscribe_levels(1, &[("#", 2)]));
        drain(&received);
        let (mut source, replies) = device(&b);
        let mut connection = connect("source", None, Some(("status", "offline")));
        // Fixed header is two bytes and MQTT protocol name is six bytes.
        connection[9] |= 2 << 3;
        assert_eq!(source.feed(&connection), Flow::Continue);
        drain(&replies);
        source.close();
        assert_eq!(drain(&received), vec![publish_packet("status", b"offline", false, 2, 1)]);
        complete(&mut observer, &received, 2, 1);
        b.reserve("radio", &["radio/control/#"], &[]).unwrap();
        b.state.lock().route("radio/control/key", b"secret", true, 2);
        assert!(drain(&received).is_empty());
        observer.feed(&subscribe_levels(2, &[("radio/#", 2)]));
        assert_eq!(drain(&received), vec![vec![0x90, 3, 0, 2, 2]]);
        observer.feed(&publish_packet("radio/control/key", b"overwrite", true, 2, 99));
        assert_eq!(drain(&received), vec![ack(0x50, 99)]);
        assert_eq!(b.retained("radio/control/key"), Some(b"secret".to_vec()));
    }

    #[test]
    fn replacing_a_client_discards_outstanding_deliveries_and_old_acks() {
        let b = broker(true);
        let (mut old, rx) = connected(&b, "subscriber");
        old.feed(&subscribe_levels(1, &[("t", 2)]));
        drain(&rx);
        b.state.lock().route("t", b"old", false, 2);
        assert_eq!(drain(&rx), vec![publish_packet("t", b"old", false, 2, 1)]);
        let (mut fresh, replies) = connected(&b, "subscriber");
        assert_eq!(old.feed(&ack(0x50, 1)), Flow::Close);
        fresh.feed(&subscribe_levels(1, &[("t", 2)]));
        assert_eq!(drain(&replies), vec![vec![0x90, 3, 0, 1, 2]]);
        b.state.lock().route("t", b"new", false, 2);
        assert_eq!(drain(&replies), vec![publish_packet("t", b"new", false, 2, 1)]);
        complete(&mut fresh, &replies, 2, 1);
    }

    #[tokio::test]
    async fn tcp_connection_closes_when_an_acknowledgment_deadline_expires() {
        let b = broker(true);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(b.clone().serve(listener));
        let mut socket = TcpStream::connect(address).await.unwrap();
        socket.write_all(&connect("tcp", None, None)).await.unwrap();
        let mut connack = [0; 4];
        tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut connack)).await.unwrap().unwrap();
        assert_eq!(connack, [0x20, 2, 0, 0]);
        socket.write_all(&subscribe_levels(1, &[("t", 1)])).await.unwrap();
        let mut suback = [0; 5];
        tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut suback)).await.unwrap().unwrap();
        assert_eq!(suback, [0x90, 3, 0, 1, 1]);
        b.state.lock().route("t", b"x", false, 1);
        let expected = publish_packet("t", b"x", false, 1, 1);
        let mut publication = vec![0; expected.len()];
        tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut publication)).await.unwrap().unwrap();
        assert_eq!(publication, expected);
        tokio::time::pause();
        tokio::time::advance(ACK_WITHIN + Duration::from_secs(1)).await;
        tokio::task::yield_now().await;
        tokio::time::resume();
        let mut next = [0; 1];
        assert_eq!(tokio::time::timeout(Duration::from_secs(2), socket.read(&mut next)).await.unwrap().unwrap(), 0);
        assert_eq!(b.clients(), 0);
        server.abort();
    }

    #[test]
    fn legacy_mqtt_three_one_duplicate_flags_follow_its_protocol() {
        let b = broker(true);
        let (mut subscriber, rx) = device(&b);
        let mut body = string("MQIsdp");
        body.extend([3, 2, 0, 60]);
        body.extend(string("legacy"));
        assert_eq!(subscriber.feed(&packet(0x10, body)), Flow::Continue);
        drain(&rx);
        let mut subscription = subscribe_levels(1, &[("t", 2)]);
        subscription[0] |= 8;
        assert_eq!(subscriber.feed(&subscription), Flow::Continue);
        drain(&rx);
        b.state.lock().route("t", b"x", false, 2);
        assert_eq!(drain(&rx), vec![publish_packet("t", b"x", false, 2, 1)]);
        subscriber.feed(&ack(0x50, 1));
        assert_eq!(drain(&rx), vec![ack(0x62, 1)]);
        subscriber.feed(&ack(0x50, 1));
        assert_eq!(drain(&rx), vec![ack(0x6A, 1)]);
        subscriber.feed(&ack(0x70, 1));
        assert_eq!(subscriber.feed(&ack(0x6A, 99)), Flow::Continue);
        assert_eq!(drain(&rx), vec![ack(0x70, 99)]);
        let (mut modern, _) = connected(&b, "modern");
        assert_eq!(modern.feed(&ack(0x6A, 99)), Flow::Close);
    }

    #[test]
    fn retained_storage_replays_qos_and_deletions_without_a_shutdown_flush() {
        let dir = tempfile::tempdir().unwrap();
        let opts = MqttOptions { anonymous: true, ..Default::default() };
        let b = Broker::open(opts.clone(), dir.path()).unwrap();
        let (mut publisher, rx) = connected(&b, "publisher");
        for qos in 0..=2 {
            let topic = format!("state/{qos}");
            assert_eq!(publisher.feed(&publish_packet(&topic, b"old", true, qos, 1)), Flow::Continue);
            if qos == 2 {
                publisher.feed(&ack(0x62, 1));
            }
            drain(&rx);
        }
        assert_eq!(publisher.feed(&publish_packet("state/1", b"new", true, 1, 2)), Flow::Continue);
        assert_eq!(drain(&rx), vec![ack(0x40, 2)]);
        assert_eq!(publisher.feed(&publish_packet("state/0", b"", true, 1, 3)), Flow::Continue);
        assert_eq!(drain(&rx), vec![ack(0x40, 3)]);
        assert_eq!(publisher.feed(&publish_packet("lamp/set", b"ON", true, 2, 4)), Flow::Continue);
        publisher.feed(&ack(0x62, 4));
        drain(&rx);
        b.publish("transient", b"not stored", false);
        // A second connection to disk sees committed values immediately, with no close or flush.
        let recovered = Broker::open(opts, dir.path()).unwrap();
        assert!(recovered.retained("state/0").is_none());
        assert!(recovered.retained("transient").is_none());
        let (mut subscriber, replies) = connected(&recovered, "subscriber");
        assert_eq!(subscriber.feed(&subscribe_levels(7, &[("#", 2)])), Flow::Continue);
        assert_eq!(
            drain(&replies),
            vec![
                vec![0x90, 3, 0, 7, 2],
                publish_packet("lamp/set", b"ON", true, 2, 1),
                publish_packet("state/1", b"new", true, 1, 2),
                publish_packet("state/2", b"old", true, 2, 3)
            ]
        );
    }

    #[test]
    fn retained_write_failure_is_not_delivered_acknowledged_or_committed_and_can_recover() {
        let dir = tempfile::tempdir().unwrap();
        let b = Broker::open(MqttOptions { anonymous: true, ..Default::default() }, dir.path()).unwrap();
        b.publish("state", b"previous", true);
        let (mut subscriber, events) = connected(&b, "subscriber");
        subscriber.feed(&subscribe_levels(1, &[("state", 0)]));
        drain(&events);
        b.store.lock().as_ref().unwrap().read_only(true);
        for qos in 0..=2 {
            let (mut publisher, replies) = connected(&b, &format!("writer{qos}"));
            assert_eq!(publisher.feed(&publish_packet("state", b"unsaved", true, qos, 1)), Flow::Close);
            assert!(drain(&replies).is_empty());
            assert!(drain(&events).is_empty());
            assert_eq!(b.retained("state"), Some(b"previous".to_vec()));
            assert!(publisher.qos2.is_empty());
        }
        let (mut deletion, replies) = connected(&b, "deletion");
        assert_eq!(deletion.feed(&publish_packet("state", b"", true, 1, 1)), Flow::Close);
        assert!(drain(&replies).is_empty());
        assert_eq!(b.retained("state"), Some(b"previous".to_vec()));
        b.store.lock().as_ref().unwrap().read_only(false);
        let (mut publisher, replies) = connected(&b, "retry");
        assert_eq!(publisher.feed(&publish_packet("state", b"saved", true, 2, 1)), Flow::Continue);
        assert_eq!(drain(&replies), vec![ack(0x50, 1)]);
        assert_eq!(drain(&events), vec![publish_packet("state", b"saved", false, 0, 0)]);
        publisher.feed(&ack(0x62, 1));
        drain(&replies);
        assert_eq!(publisher.feed(&publish_packet("state", b"", true, 1, 2)), Flow::Continue);
        assert_eq!(drain(&replies), vec![ack(0x40, 2)]);
        assert!(Broker::open(MqttOptions::default(), dir.path()).unwrap().retained("state").is_none());
    }

    #[test]
    fn unchanged_retained_values_are_not_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let b = Broker::open(MqttOptions::default(), dir.path()).unwrap();
        b.publish("state", b"on", true);
        b.store.lock().as_ref().unwrap().read_only(true);
        // The same value again needs no write, so a database that refuses writes doesn't matter.
        assert!(b.publish_saved(None, "state", b"on", 0));
        assert!(b.publish_saved(None, "never-retained", b"", 0));
        // A new value, or the same one at another level, is still written (and refused here).
        assert!(!b.publish_saved(None, "state", b"off", 0));
        assert!(!b.publish_saved(None, "state", b"on", 1));
        assert_eq!(b.retained("state"), Some(b"on".to_vec()));
        assert_eq!(b.state.lock().retained_bytes, "state".len() + 2);
        // Nor does one routed while the broker is busy wait to be saved.
        b.state.lock().route("state", b"on", true, 0);
        assert!(b.state.lock().unsaved.is_empty());
    }

    #[test]
    fn retained_reservations_survive_restart_and_changes_purge_both_namespaces_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let opts = MqttOptions { anonymous: true, ..Default::default() };
        let b = Broker::open(opts.clone(), dir.path()).unwrap();
        b.publish("radio/old/key", b"planted", true);
        let pass = b.reserve("radio", &["radio/old/#"], &[]).unwrap();
        assert!(b.retained("radio/old/key").is_none());
        b.publish("radio/old/key", b"private", true);
        b.publish("radio/new/key", b"another planted value", true);
        b.store.lock().as_ref().unwrap().read_only(true);
        assert!(b.reserve("radio", &["radio/new/#"], &[]).is_err());
        assert!(b.state.lock().reserved_by("radio/old/key").is_some());
        assert_eq!(b.retained("radio/new/key"), Some(b"another planted value".to_vec()));
        b.store.lock().as_ref().unwrap().read_only(false);
        assert_eq!(b.reserve("radio", &["radio/new/#"], &[]).unwrap(), pass);
        assert!(b.retained("radio/old/key").is_none());
        assert!(b.retained("radio/new/key").is_none());
        b.publish("radio/new/key", b"new private value", true);
        b.close();
        let recovered = Broker::open(opts, dir.path()).unwrap();
        assert!(recovered.retained("radio/old/key").is_none());
        assert!(recovered.retained("radio/new/key").is_none());
        let (mut device, replies) = connected(&recovered, "ordinary device");
        device.feed(&publish_packet("radio/new/key", b"attack", true, 1, 1));
        assert_eq!(drain(&replies), vec![ack(0x40, 1)]);
        assert!(recovered.retained("radio/new/key").is_none());
        assert_ne!(recovered.reserve("radio", &["radio/new/#"], &[]).unwrap(), pass);
        let db = rusqlite::Connection::open(dir.path().join(store::FILE)).unwrap();
        assert_eq!(db.query_row("SELECT COUNT(*) FROM retained", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn retained_limits_preserve_previous_values_and_deletion_frees_capacity() {
        let b = Broker::new(MqttOptions::default());
        let mut st = b.state.lock();
        for i in 0..MAX_RETAINED_MESSAGES {
            let t = format!("t/{i}");
            st.retained_bytes += t.len() + 1;
            st.retained.insert(t, Retained { payload: vec![1], qos: 0 });
        }
        assert!(!st.route("overflow", b"x", true, 0));
        assert!(st.route("t/0", b"replacement", true, 1));
        assert!(st.route("t/1", b"", true, 1));
        assert!(st.route("new", b"x", true, 0));
        st.retained_bytes = MAX_RETAINED_BYTES;
        assert!(!st.route("t/0", b"a replacement larger than before", true, 1));
        assert_eq!(st.retained["t/0"].payload, b"replacement");
        assert!(st.route("t/0", b"short", true, 1));
    }

    #[test]
    fn closing_broker_saves_wills_and_stops_old_handles_from_writing() {
        let dir = tempfile::tempdir().unwrap();
        let opts = MqttOptions { anonymous: true, ..Default::default() };
        let b = Broker::open(opts.clone(), dir.path()).unwrap();
        let (mut device, _rx) = device(&b);
        assert_eq!(device.feed(&connect("device", None, Some(("availability", "offline")))), Flow::Continue);
        b.publish("availability", b"online", true);
        b.close();
        b.publish("availability", b"late old write", true);
        assert_eq!(device.feed(&publish_packet("availability", b"late packet", true, 1, 1)), Flow::Close);
        let recovered = Broker::open(opts, dir.path()).unwrap();
        assert_eq!(recovered.retained("availability"), Some(b"offline".to_vec()));
        let (mut late, _) = tests::device(&b);
        assert_eq!(late.feed(&connect("late", None, None)), Flow::Close);
    }

    #[test]
    fn reserving_a_topic_also_blocks_a_preexisting_unauthorized_will() {
        let b = broker(true);
        let (mut device, _rx) = device(&b);
        device.feed(&connect("old", None, Some(("control/key", "planted"))));
        b.reserve("radio", &["control/#"], &[]).unwrap();
        drop(device);
        assert!(b.retained("control/key").is_none());
    }

    #[test]
    fn retained_storage_refuses_damage_invalid_records_and_future_formats_without_erasing_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(store::FILE);
        std::fs::write(&path, b"broken database").unwrap();
        assert!(Broker::open(MqttOptions::default(), dir.path()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"broken database");
        std::fs::remove_file(&path).unwrap();
        Broker::open(MqttOptions::default(), dir.path()).unwrap().close();
        let db = rusqlite::Connection::open(&path).unwrap();
        db.pragma_update(None, "user_version", 2).unwrap();
        assert!(Broker::open(MqttOptions::default(), dir.path()).is_err());
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
        db.pragma_update(None, "user_version", 1).unwrap();
        db.execute("INSERT INTO retained VALUES('invalid/#',X'01',0)", []).unwrap();
        assert!(Broker::open(MqttOptions::default(), dir.path()).is_err());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM retained", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        db.execute("DELETE FROM retained", []).unwrap();
        db.execute("INSERT INTO retained VALUES('large',zeroblob(?1),0)", [(MAX_PACKET + 1) as i64]).unwrap();
        assert!(Broker::open(MqttOptions::default(), dir.path()).is_err());
    }
    #[test]
    fn retained_database_full_rolls_back_replacement_and_recovers_after_space_returns() {
        let dir = tempfile::tempdir().unwrap();
        let b = Broker::open(MqttOptions::default(), dir.path()).unwrap();
        b.publish("kept", b"old value", true);
        b.store.lock().as_ref().unwrap().fill_limit(true);
        let large = vec![42; 128 << 10];
        assert!(!b.publish_saved(None, "kept", &large, 1));
        assert_eq!(b.retained("kept"), Some(b"old value".to_vec()));
        let db = rusqlite::Connection::open(dir.path().join(store::FILE)).unwrap();
        let saved: Vec<u8> = db.query_row("SELECT payload FROM retained WHERE topic='kept'", [], |r| r.get(0)).unwrap();
        assert_eq!(saved, b"old value");
        b.store.lock().as_ref().unwrap().fill_limit(false);
        assert!(b.publish_saved(None, "kept", &large, 1));
        assert_eq!(b.retained("kept"), Some(large));
    }
    #[test]
    fn retained_reservation_purge_failure_rolls_back_the_new_restriction() {
        let dir = tempfile::tempdir().unwrap();
        let b = Broker::open(MqttOptions::default(), dir.path()).unwrap();
        b.reserve("radio", &["old/#"], &[]).unwrap();
        b.publish("new/control", b"planted", true);
        let db = rusqlite::Connection::open(dir.path().join(store::FILE)).unwrap();
        db.execute_batch("CREATE TRIGGER fail_delete BEFORE DELETE ON retained BEGIN SELECT RAISE(ABORT,'test deletion failure'); END;").unwrap();
        assert!(b.reserve("radio", &["new/#"], &[]).is_err());
        assert_eq!(b.retained("new/control"), Some(b"planted".to_vec()));
        assert!(b.state.lock().reserved_by("old/control").is_some());
        let filters: String =
            db.query_row("SELECT filters FROM reservations WHERE username='radio'", [], |r| r.get(0)).unwrap();
        assert_eq!(filters, r#"["old/#"]"#);
        db.execute_batch("DROP TRIGGER fail_delete").unwrap();
        b.reserve("radio", &["new/#"], &[]).unwrap();
        assert!(b.retained("new/control").is_none());
    }
}
