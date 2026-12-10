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
//! Plugins, devices and anonymous clients don't, whatever they subscribe to.
//!
//! What it does: retained messages, wills, `+` and `#` wildcards, keepalive. Messages go out
//! at QoS 0 (subscriptions are granted QoS 0; QoS 1 and 2 publishes are acknowledged as the
//! protocol asks). A session ends with its connection. A client that falls more than
//! [`MAX_QUEUE`] messages (or [`MAX_QUEUED_BYTES`]) behind misses the newest ones rather than
//! holding memory.
//!
//! Before a device has said who it is (CONNECT, with the password), it gets little: a packet of
//! at most [`MAX_PREAUTH_PACKET`], [`CONNECT_WITHIN`] from when it connected whatever it sends,
//! and only [`MAX_PENDING`] such connections at once ([`MAX_PENDING_PER_IP`] from one address).
//! Otherwise anyone on the network could make the broker hold memory without the password
//! (v0.4 review).

use parking_lot::Mutex;
use runewatt_lan::{LanError, LocalService, Stream};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;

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
/// Messages waiting for one client before newer ones are dropped.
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
/// Retained messages, all topics together.
pub const MAX_RETAINED_BYTES: usize = 64 << 20;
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
}

struct Client {
    id: String,
    sink: Sink,
    subs: Vec<String>,
    will: Option<Will>,
    /// Messages it missed because it was behind; warned about once.
    dropped: u64,
    /// The [`Reserved`] topics it owns (a radio program's session), by index.
    owns: Option<usize>,
    /// Whether it was told off for publishing to topics it doesn't own (logged once).
    refused: bool,
}

/// Topics only one client may publish to or hear: a built-in radio program's control topics.
struct Reserved {
    username: String,
    password: String,
    filters: Vec<String>,
}

#[derive(Default)]
struct State {
    clients: HashMap<u64, Client>,
    by_id: HashMap<String, u64>,
    retained: BTreeMap<String, Vec<u8>>,
    retained_bytes: usize,
    retained_full_warned: bool,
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

fn publish_packet(topic: &str, payload: &[u8], retain: bool) -> Vec<u8> {
    let len = 2 + topic.len() + payload.len();
    let mut out = Vec::with_capacity(len + 5);
    out.push(0x30 | u8::from(retain));
    encode_len(len, &mut out);
    out.extend((topic.len() as u16).to_be_bytes());
    out.extend(topic.as_bytes());
    out.extend(payload);
    out
}

fn ack(kind: u8, id: u16) -> Vec<u8> {
    let [a, b] = id.to_be_bytes();
    vec![kind, 2, a, b]
}

impl State {
    /// The [`Reserved`] entry `topic` belongs to, if any.
    fn reserved_by(&self, topic: &str) -> Option<usize> {
        self.reserved.iter().position(|r| r.filters.iter().any(|f| topic_matches(f, topic)))
    }

    /// Whether a client owning `owns` may publish to or hear `topic`.
    fn may(&self, owns: Option<usize>, topic: &str) -> bool {
        self.reserved_by(topic).is_none_or(|i| owns == Some(i))
    }

    fn route(&mut self, topic: &str, payload: &[u8], retain: bool) {
        if retain {
            if let Some(old) = self.retained.remove(topic) {
                self.retained_bytes -= old.len() + topic.len();
            }
            if !payload.is_empty() {
                if self.retained_bytes + payload.len() + topic.len() <= MAX_RETAINED_BYTES {
                    self.retained_bytes += payload.len() + topic.len();
                    self.retained.insert(topic.to_string(), payload.to_vec());
                } else if !self.retained_full_warned {
                    self.retained_full_warned = true;
                    tracing::warn!(
                        topic,
                        "MQTT broker: retained messages are past {} MiB; not keeping more",
                        MAX_RETAINED_BYTES >> 20
                    );
                }
            }
        }
        for (f, tap) in &self.taps {
            if topic_matches(f, topic) {
                tap(topic, payload);
            }
        }
        // Subscribers get it without the retain flag: it's news, not a stored value.
        let packet = publish_packet(topic, payload, false);
        let reserved = self.reserved_by(topic);
        for c in self.clients.values_mut() {
            if reserved.is_some_and(|i| c.owns != Some(i)) {
                continue;
            }
            if c.subs.iter().any(|f| topic_matches(f, topic)) && !c.sink.send(packet.clone()) {
                c.dropped += 1;
                if c.dropped == 1 {
                    tracing::warn!(client = %c.id, "MQTT broker: client is too far behind; dropping messages for it");
                }
            }
        }
    }

    /// Take client `key` off the broker, sending its will if it has one.
    fn remove(&mut self, key: u64) {
        let Some(c) = self.clients.remove(&key) else { return };
        if self.by_id.get(&c.id) == Some(&key) {
            self.by_id.remove(&c.id);
        }
        if let Some(w) = c.will {
            self.route(&w.topic, &w.payload, w.retain);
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
    /// QoS 2 publishes received and not yet released.
    qos2: HashSet<u16>,
}

impl Session {
    fn new(broker: Arc<Broker>, sink: Sink, internal: bool, who: String) -> Self {
        Session { broker, key: None, sink: Some(sink), buf: vec![], internal, who, keepalive: 0, qos2: HashSet::new() }
    }

    /// Send to this client.
    fn reply(&self, st: &State, b: Vec<u8>) {
        if let Some(c) = self.key.and_then(|k| st.clients.get(&k)) {
            c.sink.send(b);
        } else if let Some(s) = &self.sink {
            s.send(b);
        }
    }

    /// Handle whatever complete packets `data` finishes.
    fn feed(&mut self, data: &[u8]) -> Flow {
        self.buf.extend_from_slice(data);
        loop {
            let (mut len, mut i) = (0usize, 1usize);
            loop {
                let Some(&b) = self.buf.get(i) else { return Flow::Continue };
                len |= ((b & 0x7f) as usize) << (7 * (i - 1));
                i += 1;
                if b & 0x80 == 0 {
                    break;
                }
                if i > 4 {
                    return Flow::Close;
                }
            }
            if len > MAX_PACKET || (self.key.is_none() && len > MAX_PREAUTH_PACKET) {
                tracing::debug!(who = %self.who, len, "MQTT broker: packet too large");
                return Flow::Close;
            }
            if self.buf.len() < i + len {
                return Flow::Continue;
            }
            let header = self.buf[0];
            let body: Vec<u8> = self.buf[i..i + len].to_vec();
            self.buf.drain(..i + len);
            if self.packet(header, &body) == Flow::Close {
                return Flow::Close;
            }
        }
    }

    fn packet(&mut self, header: u8, body: &[u8]) -> Flow {
        let kind = header >> 4;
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
                        Some(id) => id,
                        None => return Flow::Close,
                    }
                } else {
                    0
                };
                // Another program's control topics: acknowledged as usual, delivered nowhere.
                let key = self.key.expect("connected");
                let owns = st.clients.get(&key).and_then(|c| c.owns);
                let ok = st.may(owns, &topic);
                if !ok && let Some(c) = st.clients.get_mut(&key).filter(|c| !c.refused) {
                    c.refused = true;
                    tracing::warn!(who = %self.who, client = %c.id, topic, "MQTT broker: refused a publish to a radio program's control topic");
                }
                match qos {
                    0 if ok => st.route(&topic, b.0, retain),
                    0 => {}
                    1 => {
                        if ok {
                            st.route(&topic, b.0, retain);
                        }
                        self.reply(&st, ack(0x40, id));
                    }
                    2 => {
                        // Delivered once, however often the client sends it before PUBREL.
                        if self.qos2.insert(id) && ok {
                            st.route(&topic, b.0, retain);
                        }
                        self.reply(&st, ack(0x50, id));
                    }
                    _ => return Flow::Close,
                }
            }
            // PUBREL
            6 => {
                let Some(id) = b.u16() else { return Flow::Close };
                self.qos2.remove(&id);
                self.reply(&st, ack(0x70, id));
            }
            // PUBACK, PUBREC, PUBCOMP: everything goes out at QoS 0, so there's nothing to do.
            4 | 5 | 7 => {}
            8 => {
                let Some(id) = b.u16() else { return Flow::Close };
                let mut granted = vec![];
                let mut added = vec![];
                while !b.0.is_empty() {
                    let (Some(f), Some(q)) = (b.string(), b.u8()) else { return Flow::Close };
                    let c = st.clients.get_mut(&self.key.expect("connected")).expect("checked");
                    if valid_filter(&f) && q <= 2 && (c.subs.contains(&f) || c.subs.len() < MAX_SUBSCRIPTIONS) {
                        if !c.subs.contains(&f) {
                            c.subs.push(f.clone());
                        }
                        granted.push(0);
                        added.push(f);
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
                self.reply(&st, out);
                // What's retained under the new filters, flagged as stored values.
                let owns = st.clients.get(&self.key.expect("connected")).and_then(|c| c.owns);
                let mut sent = HashSet::new();
                for f in &added {
                    for (t, p) in st.retained.iter().filter(|(t, _)| topic_matches(f, t) && st.may(owns, t)) {
                        if sent.insert(t.clone()) {
                            self.reply(&st, publish_packet(t, p, true));
                        }
                    }
                }
            }
            10 => {
                let Some(id) = b.u16() else { return Flow::Close };
                let c = st.clients.get_mut(&self.key.expect("connected")).expect("checked");
                while !b.0.is_empty() {
                    let Some(f) = b.string() else { return Flow::Close };
                    c.subs.retain(|s| *s != f);
                }
                self.reply(&st, ack(0xB0, id));
            }
            12 => self.reply(&st, vec![0xD0, 0]),
            14 => {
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
        if flags & 1 != 0 {
            return Flow::Close;
        }
        let clean = flags & 0x02 != 0;
        let Some(mut id) = b.string() else { return Flow::Close };
        let will = if flags & 0x04 != 0 {
            let (Some(topic), Some(payload)) = (b.string(), b.bytes()) else { return Flow::Close };
            if !valid_topic(&topic) {
                return Flow::Close;
            }
            Some(Will { topic, payload: payload.to_vec(), retain: flags & 0x20 != 0 })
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
        if st.clients.len() >= MAX_CLIENTS {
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
        let will = will.filter(|w| st.may(owns, &w.topic));
        st.clients.insert(key, Client { id, sink, subs: vec![], will, dropped: 0, owns, refused: false });
        self.key = Some(key);
        self.keepalive = keepalive;
        Flow::Continue
    }

    /// The connection ended without a goodbye: its will goes out.
    fn close(&mut self) {
        self.sink = None;
        if let Some(k) = self.key.take() {
            self.broker.state.lock().remove(k);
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
        Arc::new(Broker { opts, state: Mutex::new(State::default()), pending: Mutex::default() })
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
        self.state.lock().route(topic, payload, retain);
    }

    /// Have `tap` called with every message to a topic `filter` matches (Z-Wave JS UI's
    /// events, for one). See [`Tap`].
    pub fn tap(&self, filter: &str, tap: Tap) {
        self.state.lock().taps.push((filter.to_string(), tap));
    }

    /// Give a built-in radio program its own user name, with a password made up for it (the
    /// same one while Runewatt runs), and make the topics `filters` match its alone: only its
    /// session, and Runewatt itself, publishes or hears them. Returns the password.
    ///
    /// Whatever is retained under those topics is forgotten: anyone could have left a message
    /// there before they were reserved, for the program to find when it subscribes (v0.4 review).
    pub fn reserve(&self, username: &str, filters: &[&str]) -> String {
        let mut st = self.state.lock();
        let planted: Vec<String> =
            st.retained.keys().filter(|t| filters.iter().any(|f| topic_matches(f, t))).cloned().collect();
        for t in planted {
            if let Some(old) = st.retained.remove(&t) {
                st.retained_bytes -= old.len() + t.len();
            }
        }
        let filters = filters.iter().map(ToString::to_string).collect();
        if let Some(r) = st.reserved.iter_mut().find(|r| r.username == username) {
            r.filters = filters;
            return r.password.clone();
        }
        let password = hex::encode(rand::random::<[u8; 24]>());
        st.reserved.push(Reserved { username: username.to_string(), password: password.clone(), filters });
        password
    }

    /// What's retained under `topic` (Zigbee2MQTT's `bridge/state`, for one).
    pub fn retained(&self, topic: &str) -> Option<Vec<u8>> {
        self.state.lock().retained.get(topic).cloned()
    }

    /// Retained messages under any of `filters`, at most `max` of them, each at most `bytes`
    /// long (discovery reads devices' announcements from these). Reserved topics are left out.
    pub fn retained_under(&self, filters: &[String], max: usize, bytes: usize) -> Vec<(String, Vec<u8>)> {
        let st = self.state.lock();
        st.retained
            .iter()
            .filter(|(t, p)| p.len() <= bytes && filters.iter().any(|f| topic_matches(f, t)))
            .filter(|(t, _)| !st.reserved.iter().any(|r| r.filters.iter().any(|f| topic_matches(f, t))))
            .take(max)
            .map(|(t, p)| (t.clone(), p.clone()))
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
                        let written = wr.write_all(&b).await;
                        queued.fetch_sub(b.len(), Ordering::Relaxed);
                        if written.is_err() {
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
        // A refusal (or anything else already queued) still goes out.
        while let Ok(b) = rx.try_recv() {
            if wr.write_all(&b).await.is_err() {
                break;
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
        if self.pending.is_empty() {
            match self.rx.recv_timeout(timeout) {
                Ok(b) => self.pending = self.took(b),
                Err(RecvTimeoutError::Timeout) => return Ok(vec![]),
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
            body.push(1);
        }
        packet(0x82, body)
    }
    fn publish(topic: &str, payload: &str, retain: bool) -> Vec<u8> {
        publish_packet(topic, payload.as_bytes(), retain)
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
        Internal(b.clone()).connect("dev.runewatt.examples.mqtt").unwrap()
    }
    fn drain(rx: &std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<Vec<u8>> {
        rx.try_iter().collect()
    }
    fn read_all(s: &mut Box<dyn Stream>) -> Vec<u8> {
        s.read(1 << 20, Duration::from_millis(10)).unwrap()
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
        b.reserve("zigbee", &["zigbee2mqtt/#"]);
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
        assert_eq!(b.state.lock().retained.get("zigbee2mqtt/bridge/state").map(Vec::as_slice), Some(&b"offline"[..]));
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
        let pass = b.reserve("runewatt-zwave", &["zwave/_CLIENTS/+/api/#"]);
        assert_eq!(b.reserve("runewatt-zwave", &["zwave/_CLIENTS/+/api/#"]), pass, "the same while Runewatt runs");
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
        let pass = b.reserve("runewatt-zigbee", &["zigbee2mqtt/bridge/request/#"]);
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
}
