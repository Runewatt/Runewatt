//! Nuki Smart Locks and Openers through a Nuki Bridge on the home network, with the bridge's
//! own HTTP API (version 1.13).
//!
//! Every request is signed with the hashed token (`ts`, `rnr`, `hash`), so the API token never
//! crosses the network. The bridge serves one request at a time and is slow, so the plugin
//! reads only `/list` (the states the bridge already holds), never `/lockState` (which wakes
//! each lock and drains its batteries), one request at a time, every 30 seconds by default.
//! When the owner enters this server's address, the bridge also pushes each change to a
//! callback the plugin listens on (`lan:listen:callback`), and `/list` is read only every five
//! minutes.
//!
//! Lock commands are sent once, never repeated by the plugin, and use `nowait`, so the answer
//! comes back at once; the result follows by callback or by the reads three, ten and thirty
//! seconds later. When an unlock code is set, unlocking and opening need it.
use lock_common::{UnlockCode, iso_utc, parse_iso};
use runewatt_plugin_sdk::lan::{READY_EVENT, Server, TcpConn, Trust};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::BTreeMap;

mod api;

use api::{Device, Kind, Signer, State};

/// Reading `/list` and `/info`.
const READ_TIMEOUT: Duration = Duration::from_secs(8);
/// Sending a command (with `nowait`, the bridge answers before the lock moves).
const ACTION_TIMEOUT: Duration = Duration::from_secs(8);
/// With callbacks working, `/list` is still read this often.
const PUSHED_POLL_MS: u64 = 300_000;
/// After a command, the bridge is read again after these many seconds.
const FOLLOW_UPS: [u64; 3] = [3, 10, 30];
/// A command's in-between state (locking, unlocking, opening) is kept at most this long while
/// the bridge still reports the state from before it.
const MOVING_MS: u64 = 40_000;
/// The longest pause between tries while a bridge can't be reached.
const MAX_BACKOFF_MS: u64 = 300_000;
/// Failed reads in a row before a bridge's devices show as unavailable.
const UNAVAILABLE_AFTER: u32 = 2;
/// Bridges are looked for again this often (when Find bridges is on).
const DISCOVER_MS: u64 = 6 * 3600 * 1000;
/// The path the bridge posts callbacks to, before the secret part.
const CALLBACK_PATH: &str = "/runewatt-nuki/";

fn d_port() -> u16 {
    8080
}
fn d_poll() -> u64 {
    30
}
fn yes() -> bool {
    true
}

#[derive(Deserialize, Default)]
struct Cfg {
    #[serde(default)]
    bridges: Vec<BridgeCfg>,
    #[serde(default)]
    callback_address: String,
    #[serde(default)]
    unlock_code: String,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "d_poll")]
    poll_seconds: u64,
}

#[derive(Deserialize, Clone, PartialEq)]
struct BridgeCfg {
    #[serde(rename = "address")]
    host: String,
    #[serde(default = "d_port")]
    port: u16,
    #[serde(default)]
    token: String,
}

/// Why a request failed.
#[derive(Debug, Clone)]
enum Fail {
    /// The token was refused, or the API is off: the settings need changing.
    Auth(String),
    /// The bridge couldn't be reached or didn't answer in time.
    Down(String),
    /// The bridge answered with an error status.
    Status(u16),
}

impl Fail {
    fn text(&self) -> String {
        match self {
            Self::Auth(m) | Self::Down(m) => m.clone(),
            Self::Status(s) => format!("The bridge answered with error {s}."),
        }
    }
}

/// Whether the bridge pushes changes to Runewatt.
#[derive(Debug, Clone, PartialEq)]
enum Push {
    Off(String),
    On,
}

struct Bridge {
    cfg: BridgeCfg,
    connected: bool,
    failures: u32,
    error: Option<Fail>,
    due_ms: u64,
    push: Push,
    firmware: Option<String>,
    devices: usize,
}

impl Bridge {
    fn new(cfg: BridgeCfg) -> Self {
        Self {
            cfg,
            connected: false,
            failures: 0,
            error: None,
            due_ms: 0,
            push: Push::Off(String::new()),
            firmware: None,
            devices: 0,
        }
    }
}

/// One Smart Lock or Opener and its entities.
struct Dev {
    bridge: usize,
    nuki_id: u64,
    device_type: u8,
    kind: Kind,
    name: String,
    device: DeviceInfo,
    lock: Entity,
    extras: BTreeMap<&'static str, Entity>,
    state: Option<State>,
    /// A command's in-between state, the state from before it, and until when it is kept.
    moving: Option<(&'static str, &'static str, u64)>,
}

struct Nuki {
    cfg: Cfg,
    bridges: Vec<Bridge>,
    devs: BTreeMap<String, Dev>,
    status: Entity,
    code: UnlockCode,
    signer: Signer,
    server: Option<Server>,
    secret: String,
    /// Bridges found on the network that aren't in the settings: addresses.
    found: Vec<String>,
    discovered_at: Option<u64>,
}

fn now() -> u64 {
    timers::now_ms()
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    // Without randomness the counter in the signer still keeps numbers apart.
    let _ = getrandom::fill(&mut b);
    b
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The address without a port: `192.168.1.50` from `192.168.1.50:51234` too.
fn peer_ip(peer: &str) -> String {
    if let Ok(sa) = peer.parse::<std::net::SocketAddr>() {
        return sa.ip().to_string();
    }
    peer.trim_matches(['[', ']']).to_owned()
}

/// What went wrong reaching a bridge, in words, without the request's address (it carries the
/// signature).
fn unreachable(e: &Error, host: &str) -> String {
    let timed_out = matches!(e, Error::Host(HostError::Timeout(_))) || e.to_string().contains("timed out");
    if timed_out {
        format!("The Nuki Bridge at {host} didn't answer in time. It may be busy or restarting.")
    } else if e.is_denied() {
        format!("Runewatt isn't allowed to reach {host}. Allow the local network permission for this plugin.")
    } else {
        format!("The Nuki Bridge at {host} can't be reached. Check its address and that it is on.")
    }
}

impl Nuki {
    // ---- requests ----

    /// A signed GET to bridge `b`.
    fn get(&mut self, b: usize, path: &str, params: &[(&str, String)], timeout: Duration) -> Result<Value, Fail> {
        let cfg = self.bridges[b].cfg.clone();
        if cfg.token.trim().is_empty() {
            return Err(Fail::Auth(format!(
                "Enter the API token for the bridge at {}. Turn on the bridge's HTTP API in the Nuki app (Manage bridge) to see it.",
                cfg.host
            )));
        }
        let [r1, r2] = random_bytes::<2>();
        let sig = self.signer.sign(iso_utc(now()), cfg.token.trim(), u16::from_le_bytes([r1, r2]));
        let mut req = Request::get(format!("http://{}:{}{path}", cfg.host, cfg.port)).timeout(timeout);
        for (k, v) in params.iter().chain(sig.iter()) {
            req = req.query(k, v);
        }
        let r = req.send_lan(Trust::PublicRoots).map_err(|e| Fail::Down(unreachable(&e, &cfg.host)))?;
        match r.status {
            401 => Err(Fail::Auth(format!(
                "The bridge at {} refused the API token. Check the token in the Nuki app (Manage bridge), and that this server's clock is right: each request is signed with the time.",
                cfg.host
            ))),
            403 => Err(Fail::Auth(format!(
                "The HTTP API of the bridge at {} is turned off. Turn it on in the Nuki app (Manage bridge).",
                cfg.host
            ))),
            s if !(200..300).contains(&s) => Err(Fail::Status(s)),
            _ => r
                .json::<Value>()
                .map_err(|_| Fail::Down(format!("The device at {} answered, but not like a Nuki Bridge.", cfg.host))),
        }
    }

    // ---- reading ----

    /// Read bridge `b`: its details the first time, then its devices.
    fn read(&mut self, b: usize) -> Result<(), Fail> {
        if !self.bridges[b].connected {
            let info = self.get(b, "/info", &[], READ_TIMEOUT)?;
            let br = &mut self.bridges[b];
            br.firmware = info["versions"]["firmwareVersion"].as_str().map(|s| s.chars().take(32).collect());
            br.connected = true;
            self.register_callback(b);
        }
        let list = self.get(b, "/list", &[], READ_TIMEOUT)?;
        let devices = api::devices(&list);
        self.bridges[b].devices = devices.len();
        for d in devices {
            self.seen(b, d).map_err(|_| busy())?;
        }
        Ok(())
    }

    /// Poll every bridge that is due.
    fn poll(&mut self, force: bool) -> Result<()> {
        for b in 0..self.bridges.len() {
            if force || self.bridges[b].due_ms <= now() {
                self.read_bridge(b)?;
            }
        }
        self.show_status()
    }

    fn read_bridge(&mut self, b: usize) -> Result<()> {
        let result = self.read(b);
        let pushed = self.bridges[b].push == Push::On;
        let br = &mut self.bridges[b];
        match result {
            Ok(()) => {
                br.failures = 0;
                br.error = None;
                let every = if pushed { PUSHED_POLL_MS } else { self.cfg.poll_seconds.max(10) * 1000 };
                br.due_ms = now() + every;
            }
            Err(f) => {
                br.failures = br.failures.saturating_add(1);
                br.connected = matches!(f, Fail::Status(_)) && br.connected;
                br.due_ms = match f {
                    Fail::Auth(_) => now() + 1_800_000,
                    _ => now() + (15_000u64 << br.failures.min(5)).min(MAX_BACKOFF_MS),
                };
                let gone = matches!(f, Fail::Auth(_)) || br.failures >= UNAVAILABLE_AFTER;
                br.error = Some(f);
                if gone {
                    for d in self.devs.values_mut().filter(|d| d.bridge == b) {
                        d.lock.unavailable()?;
                        for e in d.extras.values_mut() {
                            e.unavailable()?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// A device the bridge listed: make its entities the first time, then show its state.
    fn seen(&mut self, b: usize, d: Device) -> Result<()> {
        let key = format!("{}-{}", d.kind.key(), d.nuki_id);
        if !self.devs.contains_key(&key) {
            let mut device = DeviceInfo::new(format!("nuki:{key}"), d.name.clone())
                .manufacturer("Nuki")
                .model(api::model(d.device_type))
                .serial_number(format!("{:X}", d.nuki_id));
            if let Some(fw) = &d.firmware {
                device = device.sw_version(fw.clone());
            }
            let desc = EntityDescription::new("lock", key.clone()).name(d.name.clone()).features(1).device(&device);
            let lock = Entity::register(desc, "unknown", self.lock_attrs(d.nuki_id, d.device_type, None))?;
            self.devs.insert(
                key.clone(),
                Dev {
                    bridge: b,
                    nuki_id: d.nuki_id,
                    device_type: d.device_type,
                    kind: d.kind,
                    name: d.name.clone(),
                    device,
                    lock,
                    extras: BTreeMap::new(),
                    state: None,
                    moving: None,
                },
            );
        }
        if let Some(dev) = self.devs.get_mut(&key) {
            dev.bridge = b;
        }
        match d.state {
            Some(s) => self.show(&key, s),
            None => Ok(()),
        }
    }

    fn lock_attrs(&self, nuki_id: u64, device_type: u8, s: Option<&State>) -> Value {
        json!({
            "code_format": self.code.code_format(),
            "changed_by": null,
            "nuki_id": nuki_id,
            "model": api::model(device_type),
            "nuki_state": s.map(|s| s.state_name.clone()),
            "continuous_mode": s.map(|s| s.mode == 3).filter(|_| Kind::of(device_type) == Some(Kind::Opener)),
        })
    }

    /// Show a device's state, from `/list` or a callback.
    fn show(&mut self, key: &str, s: State) -> Result<()> {
        let attrs = {
            let Some(d) = self.devs.get(key) else { return Ok(()) };
            self.lock_attrs(d.nuki_id, d.device_type, Some(&s))
        };
        let Some(d) = self.devs.get_mut(key) else { return Ok(()) };
        let reported = api::lock_state(d.kind, s.state, s.mode);
        let shown = match d.moving {
            // The bridge still has the state from before the command: keep showing it moving.
            Some((moving, before, until)) if now() < until && reported == before => moving,
            _ => {
                d.moving = None;
                reported
            }
        };
        d.lock.set(shown, attrs)?;
        let device = d.device.clone();
        let base = format!("{}-{}", d.kind.key(), d.nuki_id);
        let extra = |d: &mut Dev, id: &'static str, desc: fn(EntityDescription) -> EntityDescription| -> Result<()> {
            if !d.extras.contains_key(id) {
                let e = desc(EntityDescription::new(domain_of(id), format!("{base}-{id}")).translation_key(id))
                    .device(&device);
                d.extras.insert(id, Entity::register(e, "unknown", json!({}))?);
            }
            Ok(())
        };
        let on_off = |b: bool| if b { "on" } else { "off" };
        match api::door(s.door) {
            Some(door) => {
                extra(d, "door", |e| e.device_class("door"))?;
                let state = door.map_or("unknown", on_off);
                if let Some(e) = d.extras.get_mut("door") {
                    e.set(state, json!({ "nuki_state": s.door }))?;
                }
            }
            None => {
                if let Some(e) = d.extras.get_mut("door") {
                    e.unavailable()?;
                }
            }
        }
        if let Some(p) = s.battery_percent {
            extra(d, "battery", |e| e.device_class("battery").unit("%").state_class("measurement").diagnostic())?;
            if let Some(e) = d.extras.get_mut("battery") {
                e.set(&p.to_string(), json!({}))?;
            }
        }
        if let Some(low) = s.battery_critical {
            extra(d, "battery_low", |e| e.device_class("battery").diagnostic())?;
            if let Some(e) = d.extras.get_mut("battery_low") {
                e.set(on_off(low), json!({}))?;
            }
        }
        if let Some(charging) = s.battery_charging {
            extra(d, "charging", |e| e.device_class("battery_charging").diagnostic())?;
            if let Some(e) = d.extras.get_mut("charging") {
                e.set(on_off(charging), json!({}))?;
            }
        }
        if let Some(low) = s.keypad_critical {
            extra(d, "keypad_battery_low", |e| e.device_class("battery").diagnostic())?;
            if let Some(e) = d.extras.get_mut("keypad_battery_low") {
                e.set(on_off(low), json!({}))?;
            }
        }
        if d.kind == Kind::Opener
            && let Some(at) = s.ring_at.as_deref().and_then(parse_iso)
        {
            extra(d, "last_ring", |e| e.device_class("timestamp"))?;
            let text = iso_utc(at);
            let before = d.extras.get("last_ring").and_then(|e| e.state().map(str::to_owned));
            let rang = before.as_deref().is_some_and(|b| b != "unknown" && b != "unavailable" && b != text);
            if let Some(e) = d.extras.get_mut("last_ring") {
                e.set(&text, json!({}))?;
            }
            if rang {
                events::fire("nuki_ring", &json!({ "entity_id": d.lock.id, "time": text }))?;
            }
        }
        d.state = Some(s);
        Ok(())
    }

    // ---- commands ----

    fn command(&mut self, entity_id: &str, service: &str, data: &Value) -> Result<()> {
        let key = self
            .devs
            .iter()
            .find(|(_, d)| d.lock.id == entity_id)
            .map(|(k, _)| k.clone())
            .ok_or_else(|| Error::not_found(format!("{entity_id} isn't a Nuki lock")))?;
        let action = api::action(service).ok_or_else(|| Error::unsupported(format!("Nuki locks can't {service}")))?;
        self.code.check(service, data, now())?;
        let (b, nuki_id, device_type, name) = {
            let d = &self.devs[&key];
            (d.bridge, d.nuki_id, d.device_type, d.name.clone())
        };
        if b >= self.bridges.len() {
            bail!("The bridge {name} was on is no longer in the settings.");
        }
        let params = [
            ("nukiId", nuki_id.to_string()),
            ("deviceType", device_type.to_string()),
            ("action", action.to_string()),
            ("nowait", "1".to_owned()),
        ];
        let result = self.get(b, "/lockAction", &params, ACTION_TIMEOUT);
        // Whatever happened, read the bridge again soon: the lock may have moved.
        for (i, s) in FOLLOW_UPS.iter().enumerate() {
            timers::after(&format!("follow-{b}-{i}"), Duration::from_secs(*s))?;
        }
        match result {
            Ok(v) if v["success"] == true => {
                info!("{service} sent to {name}");
                let d = self.devs.get_mut(&key).expect("found above");
                let before = d.lock.state().unwrap_or("unknown");
                let before = ["locked", "unlocked", "open", "jammed", "unknown"].into_iter().find(|s| *s == before);
                let moving = api::moving(service);
                d.moving = before.map(|b| (moving, b, now() + MOVING_MS));
                let a = self.lock_attrs(nuki_id, device_type, self.devs[&key].state.as_ref());
                self.devs.get_mut(&key).expect("found above").lock.set(moving, a)?;
                Ok(())
            }
            Ok(_) => Err(Error::unavailable(format!(
                "The bridge didn't accept the command for {name}. Check the lock in the Nuki app."
            ))),
            Err(Fail::Status(503)) => Err(Error::unavailable(format!(
                "The bridge can't reach {name} right now: it is out of range, or its batteries are flat."
            ))),
            Err(Fail::Status(404)) => Err(Error::not_found(format!("The bridge no longer knows {name}."))),
            Err(Fail::Status(s)) => Err(Error::unavailable(format!("The bridge refused the command (error {s})."))),
            Err(f @ Fail::Auth(_)) => {
                let text = f.text();
                self.bridges[b].error = Some(f);
                self.bridges[b].connected = false;
                self.show_status()?;
                Err(Error::needs_setup(text))
            }
            Err(Fail::Down(m)) => {
                warn!("{service} for {name}: no answer from the bridge");
                Err(Error::unavailable(format!(
                    "{m} The lock may still have moved: check its state before trying again."
                )))
            }
        }
    }

    // ---- callbacks ----

    fn callback_url(&self) -> Option<String> {
        let server = self.server.as_ref()?;
        let addr = self.cfg.callback_address.trim();
        (!addr.is_empty()).then(|| format!("http://{addr}:{}{CALLBACK_PATH}{}", server.port(), self.secret))
    }

    /// Ask bridge `b` to post changes to this server: remove callbacks this server added
    /// before (another port or secret), then add the current one unless it is there.
    fn register_callback(&mut self, b: usize) {
        let Some(url) = self.callback_url() else {
            let why = if self.server.is_none() && !self.cfg.callback_address.trim().is_empty() {
                "Runewatt can't listen for the bridge's updates: allow the plugin's permission to accept connections from your network."
            } else {
                ""
            };
            self.bridges[b].push = Push::Off(why.into());
            return;
        };
        let mine = format!("http://{}:", self.cfg.callback_address.trim());
        let push = match self.get(b, "/callback/list", &[], READ_TIMEOUT) {
            Ok(v) => {
                let list: Vec<(u64, String)> = v["callbacks"]
                    .as_array()
                    .map(|l| {
                        l.iter().filter_map(|c| Some((c["id"].as_u64()?, c["url"].as_str()?.to_owned()))).collect()
                    })
                    .unwrap_or_default();
                let mut count = list.len();
                let mut present = false;
                for (id, u) in list {
                    if u == url {
                        present = true;
                    } else if u.starts_with(&mine)
                        && u.contains(CALLBACK_PATH)
                        && self.get(b, "/callback/remove", &[("id", id.to_string())], READ_TIMEOUT).is_ok()
                    {
                        count -= 1;
                    }
                }
                if present {
                    Push::On
                } else if count >= 3 {
                    Push::Off("The bridge already has three callbacks, its most. Remove one with another app to get updates pushed.".into())
                } else {
                    match self.get(b, "/callback/add", &[("url", url)], READ_TIMEOUT) {
                        Ok(v) if v["success"] == true => Push::On,
                        Ok(v) => Push::Off(format!(
                            "The bridge didn't take the callback address: {}",
                            lock_common::clip(v["message"].as_str().unwrap_or("no reason given"), 120)
                        )),
                        Err(f) => Push::Off(f.text()),
                    }
                }
            }
            Err(f) => Push::Off(f.text()),
        };
        if push == Push::On {
            info!("The bridge at {} pushes changes to Runewatt", self.bridges[b].cfg.host);
        }
        self.bridges[b].push = push;
    }

    /// Accept the bridges' posts and show what they say.
    fn serve(&mut self) -> Result<()> {
        let Some(server) = &self.server else { return Ok(()) };
        let mut bodies = vec![];
        let expected = format!("{CALLBACK_PATH}{}", self.secret);
        let ips: Vec<&str> = self.bridges.iter().map(|b| b.cfg.host.as_str()).collect();
        let by_name = ips.iter().any(|h| h.parse::<std::net::IpAddr>().is_err());
        for _ in 0..16 {
            let Some((conn, peer)) = server.accept(Duration::from_millis(0))? else { break };
            let from = peer_ip(&peer);
            // Bridges given by address must post from it; with a bridge given by name the
            // secret path is the check.
            let known = by_name || ips.contains(&from.as_str());
            match read_post(&conn, &expected) {
                Some(body) if known => {
                    let _ = conn.write(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    bodies.push(body);
                }
                _ => {
                    let _ = conn.write(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    debug!("refused a callback from {from}");
                }
            }
        }
        for body in bodies {
            let Some((nuki_id, device_type, s)) =
                serde_json::from_slice::<Value>(&body).ok().as_ref().and_then(api::pushed)
            else {
                continue;
            };
            let Some(kind) = Kind::of(device_type) else { continue };
            let key = format!("{}-{nuki_id}", kind.key());
            if self.devs.contains_key(&key) {
                self.show(&key, s)?;
            }
        }
        Ok(())
    }

    // ---- discovery ----

    /// Look for bridges: Runewatt's own network scan, and Nuki's discovery service.
    fn discover(&mut self) {
        self.discovered_at = Some(now());
        let mut found: Vec<String> = vec![];
        if let Ok(hosts) = runewatt_plugin_sdk::scan::matched_hosts() {
            found.extend(hosts.into_iter().map(|h| h.address));
        }
        let web = Request::get("https://api.nuki.io/discover/bridges").timeout(Duration::from_secs(10)).send();
        if let Ok(r) = web
            && r.ok()
            && let Ok(v) = r.json::<Value>()
        {
            found.extend(api::discovered(&v).into_iter().map(|(_, ip, _)| ip));
        }
        found.sort();
        found.dedup();
        found.retain(|a| !self.bridges.iter().any(|b| &b.cfg.host == a));
        found.truncate(8);
        self.found = found;
    }

    // ---- status ----

    fn show_status(&mut self) -> Result<()> {
        let found = if self.found.is_empty() {
            String::new()
        } else {
            format!(" Found a Nuki Bridge at {}: add it under Bridges with its API token.", self.found.join(", "))
        };
        let bridges: Vec<Value> = self
            .bridges
            .iter()
            .map(|b| {
                json!({
                    "host": b.cfg.host,
                    "connected": b.error.is_none() && b.connected,
                    "devices": b.devices,
                    "firmware": b.firmware,
                    "push": b.push == Push::On,
                })
            })
            .collect();
        let (state, text) = if self.bridges.is_empty() {
            (
                "needs_setup",
                format!(
                    "Add your Nuki Bridge under Bridges: its address and API token (turn on the HTTP API in the Nuki app, Manage bridge).{found}"
                ),
            )
        } else if let Some(f) =
            self.bridges.iter().find_map(|b| b.error.as_ref().filter(|f| matches!(f, Fail::Auth(_))))
        {
            ("needs_setup", f.text())
        } else if let Some(f) = self.bridges.iter().find_map(|b| b.error.as_ref()) {
            ("unavailable", f.text())
        } else if self.bridges.iter().any(|b| !b.connected) {
            ("unavailable", "Connecting to the bridge.".to_owned())
        } else {
            let n = self.devs.len();
            let mut t = format!(
                "Connected to {} bridge{} with {n} Nuki device{}.",
                self.bridges.len(),
                if self.bridges.len() == 1 { "" } else { "s" },
                if n == 1 { "" } else { "s" }
            );
            if self.bridges.iter().all(|b| b.push == Push::On) {
                t.push_str(" Changes are pushed as they happen.");
            } else if let Some(why) = self.bridges.iter().find_map(|b| match &b.push {
                Push::Off(why) if !why.is_empty() => Some(why.clone()),
                _ => None,
            }) {
                t.push_str(&format!(" {why}"));
            } else {
                t.push_str(&format!(
                    " Read every {} seconds; enter this server's address under Push updates to see changes at once.",
                    self.cfg.poll_seconds.max(10)
                ));
            }
            t.push_str(&found);
            ("connected", t)
        };
        self.status.set(state, json!({ "error": text, "bridges": bridges, "found": self.found }))?;
        Ok(())
    }

    // ---- settings ----

    fn apply(&mut self, cfg: Cfg) -> Result<()> {
        self.code.set(Some(cfg.unlock_code.as_str()));
        let mut bridges: Vec<BridgeCfg> = vec![];
        for b in cfg.bridges.iter() {
            let host = b.host.trim().trim_start_matches("http://").trim_end_matches('/').to_owned();
            if !host.is_empty() && !bridges.iter().any(|x| x.host == host) {
                bridges.push(BridgeCfg { host, port: if b.port == 0 { 8080 } else { b.port }, token: b.token.clone() });
            }
        }
        self.bridges = bridges.into_iter().map(Bridge::new).collect();
        // Devices keep their entities; they are matched to their bridge again on the next read.
        let wants_push = !cfg.callback_address.trim().is_empty();
        let may_listen = runewatt_plugin_sdk::host_info::capabilities().iter().any(|c| c == "lan:listen:callback");
        if wants_push && may_listen && self.server.is_none() {
            match Server::open("callback") {
                Ok(s) => self.server = Some(s),
                Err(e) => warn!("can't listen for the bridge's updates: {e}"),
            }
        } else if !wants_push {
            self.server = None;
        }
        self.cfg = cfg;
        timers::every("poll", Duration::from_secs(self.cfg.poll_seconds.clamp(10, 3600).min(30)))?;
        // The code format may have changed.
        let keys: Vec<String> = self.devs.keys().cloned().collect();
        for k in keys {
            let d = &self.devs[&k];
            if let (Some(state), Some(s)) = (d.lock.state().map(str::to_owned), d.state.clone()) {
                let a = self.lock_attrs(d.nuki_id, d.device_type, Some(&s));
                self.devs.get_mut(&k).expect("listed").lock.set(&state, a)?;
            }
        }
        Ok(())
    }

    /// Before the settings change or the plugin stops: take this server's callback off each
    /// bridge, so the bridge doesn't keep posting to an address nobody answers.
    fn unregister(&mut self) {
        let Some(url) = self.callback_url() else { return };
        for b in 0..self.bridges.len() {
            if self.bridges[b].push != Push::On {
                continue;
            }
            if let Ok(v) = self.get(b, "/callback/list", &[], READ_TIMEOUT) {
                let ids: Vec<u64> = v["callbacks"]
                    .as_array()
                    .map(|l| l.iter().filter(|c| c["url"] == url.as_str()).filter_map(|c| c["id"].as_u64()).collect())
                    .unwrap_or_default();
                for id in ids {
                    let _ = self.get(b, "/callback/remove", &[("id", id.to_string())], READ_TIMEOUT);
                }
            }
            self.bridges[b].push = Push::Off(String::new());
        }
    }
}

/// The entity domain of an extra.
fn domain_of(id: &str) -> &'static str {
    match id {
        "battery" | "last_ring" => "sensor",
        _ => "binary_sensor",
    }
}

/// The host refused to publish a state (it is shutting the plugin down): try again later.
fn busy() -> Fail {
    Fail::Down("Runewatt is busy; reading the bridge again shortly.".into())
}

/// A callback's body, if it is a POST to `expected` of at most 8 KiB.
fn read_post(conn: &TcpConn, expected: &str) -> Option<Vec<u8>> {
    let head = conn.read_until(b"\r\n\r\n", 4096, Duration::from_secs(2)).ok()?;
    let (method, path, length) = api::request_head(&head)?;
    if method != "POST" || !lock_common::same(path.as_bytes(), expected.as_bytes()) || length > 8192 {
        return None;
    }
    conn.read_exact(length, Duration::from_secs(2)).ok()
}

impl Plugin for Nuki {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("nuki", "test_connection")
            .description("Read every bridge and its locks now.")
            .response(ResponseSupport::Optional)
            .register()?;
        ServiceDef::new("nuki", "find_bridges")
            .description("Look for Nuki Bridges on your network.")
            .response(ResponseSupport::Optional)
            .register()?;
        let status = Entity::register(
            EntityDescription::new("sensor", "connection")
                .translation_key("connection")
                .diagnostic()
                .device(&DeviceInfo::new("nuki:bridges", "Nuki Bridge").manufacturer("Nuki")),
            "needs_setup",
            json!({"error": "Add your Nuki Bridge under Bridges."}),
        )?;
        let secret = match storage::get_string("callback_secret")? {
            Some(s) if s.len() == 32 => s,
            _ => {
                let s = hex(&random_bytes::<16>());
                storage::set_string("callback_secret", &s)?;
                s
            }
        };
        let mut me = Self {
            cfg: Cfg::default(),
            bridges: vec![],
            devs: BTreeMap::new(),
            status,
            code: UnlockCode::default(),
            signer: Signer::default(),
            server: None,
            secret,
            found: vec![],
            discovered_at: None,
        };
        me.apply(cfg)?;
        if me.cfg.discover && me.bridges.is_empty() {
            me.discover();
        }
        me.poll(true)?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "poll" {
            self.serve()?;
            if self.cfg.discover && self.discovered_at.is_none_or(|at| now().saturating_sub(at) >= DISCOVER_MS) {
                self.discover();
            }
            return self.poll(false);
        }
        // A follow-up after a command; a bridge already failing waits for its backoff instead.
        if let Some(b) = timer.strip_prefix("follow-").and_then(|r| r.split('-').next()?.parse::<usize>().ok())
            && b < self.bridges.len()
            && self.bridges[b].error.is_none()
        {
            self.read_bridge(b)?;
            return self.show_status();
        }
        Ok(())
    }

    fn on_event(&mut self, ev: Event) -> Result<()> {
        if ev.event_type == READY_EVENT {
            self.serve()?;
        }
        Ok(())
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        let cfg: Cfg = config.de()?;
        // A bridge or the callback address changed: take the old callback off the bridges.
        let moved = cfg.bridges != self.cfg.bridges || cfg.callback_address.trim() != self.cfg.callback_address.trim();
        if moved && self.callback_url().is_some() {
            self.unregister();
        }
        self.apply(cfg)?;
        self.poll(true)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let data = call.data.clone();
        match (call.domain.as_str(), call.service.as_str()) {
            ("lock", service @ ("lock" | "unlock" | "open")) => {
                if call.entity_ids.is_empty() {
                    bail!("Name the lock to {service}.");
                }
                for id in &call.entity_ids {
                    self.command(id, service, &data)?;
                }
                Ok(None)
            }
            ("nuki", "test_connection") => {
                for b in &mut self.bridges {
                    b.connected = false;
                    b.error = None;
                }
                self.poll(true)?;
                match self.status.state() {
                    Some("connected") => {
                        Ok(Some(json!({ "result": format!("Connected to {} Nuki devices", self.devs.len()) })))
                    }
                    _ => bail!("Not connected. The connection status says why."),
                }
            }
            ("nuki", "find_bridges") => {
                self.discover();
                self.show_status()?;
                let result = if self.found.is_empty() {
                    "No new Nuki Bridges found. Enter the bridge's address from the Nuki app (Manage bridge) instead."
                        .to_owned()
                } else {
                    format!("Found a Nuki Bridge at {}", self.found.join(", "))
                };
                Ok(Some(json!({ "result": result, "found": self.found })))
            }
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(Nuki);
