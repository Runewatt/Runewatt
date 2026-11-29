//! Shelly Gen2 and later devices (Plus, Pro, Mini, Gen3, Gen4) over their local RPC.
//!
//! `GET /shelly` says what a device is (id, MAC, model, generation, whether a password is on)
//! and never needs the password. Everything else is JSON-RPC posted to `/rpc`:
//! `Shelly.GetConfig` for the channel names, `Shelly.GetStatus` for the state of every
//! component (`switch:0`, `cover:0`, `light:0`, `input:0`, `pm1:0`, `em:0`, `temperature:0`
//! ...), and `Switch.Set`, `Cover.GoToPosition`, `Light.Set` and the rest to change them.
//! With a password on, requests are signed with HTTP digest authentication (SHA-256, user
//! `admin`). Devices announce themselves over mDNS as `_shelly._tcp`, or are typed in.
//!
//! The same RPC also runs over a WebSocket on `/rpc`. Once a client has called something
//! there with a `src` of its own, the device sends it `NotifyStatus` (what changed, part of
//! a component's status at a time), `NotifyFullStatus` and `NotifyEvent` (button presses:
//! `single_push`, `double_push`, `triple_push`, `long_push`, `btn_down`, `btn_up`). With a
//! password on, the first call is refused with a digest challenge as JSON in the error's
//! message, and each frame after carries an `auth` object. Changes show as they happen and
//! presses fire `shelly_devices_click`; polling carries on underneath, for devices whose
//! socket is down.
//!
//! First-generation devices speak a different API; they're left to MQTT.

use runewatt_plugin_sdk::lan::{TcpConn, Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::ws::{Message, WebSocket};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const MDNS: &str = "_shelly._tcp.local.";
const TIMEOUT: Duration = Duration::from_secs(5);
/// Polls in a row a device can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// How long to wait before trying a device's notification socket again, after it couldn't
/// be opened and after it closed.
const PUSH_RETRY_MS: u64 = 60_000;
const PUSH_AGAIN_MS: u64 = 10_000;
/// Cover features: open, close, set position, stop.
const COVER_OPEN_CLOSE_STOP: u32 = 1 | 2 | 8;
const COVER_POSITION: u32 = 4;
/// Light features: transition.
const LIGHT_FEATURES: u32 = 32;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default)]
    password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    10
}

/// A number read from a component's status: (component type, field path, key, label, device
/// class, unit, state class, factor, decimals).
pub type ReadingDef =
    (&'static str, &'static str, &'static str, &'static str, &'static str, &'static str, &'static str, f64, u32);

/// Every number the plugin shows, by the component it comes from. Energy is reported in Wh
/// and shown in kWh.
pub const READINGS: &[ReadingDef] = &[
    ("switch", "apower", "power", "Power", "power", "W", "measurement", 1.0, 1),
    ("switch", "voltage", "voltage", "Voltage", "voltage", "V", "measurement", 1.0, 1),
    ("switch", "current", "current", "Current", "current", "A", "measurement", 1.0, 3),
    ("switch", "aenergy.total", "energy", "Energy", "energy", "kWh", "total_increasing", 0.001, 3),
    ("cover", "apower", "power", "Power", "power", "W", "measurement", 1.0, 1),
    ("cover", "aenergy.total", "energy", "Energy", "energy", "kWh", "total_increasing", 0.001, 3),
    ("light", "apower", "power", "Power", "power", "W", "measurement", 1.0, 1),
    ("light", "aenergy.total", "energy", "Energy", "energy", "kWh", "total_increasing", 0.001, 3),
    ("pm1", "apower", "power", "Power", "power", "W", "measurement", 1.0, 1),
    ("pm1", "voltage", "voltage", "Voltage", "voltage", "V", "measurement", 1.0, 1),
    ("pm1", "current", "current", "Current", "current", "A", "measurement", 1.0, 3),
    ("pm1", "aenergy.total", "energy", "Energy", "energy", "kWh", "total_increasing", 0.001, 3),
    ("em1", "act_power", "power", "Power", "power", "W", "measurement", 1.0, 1),
    ("em1", "voltage", "voltage", "Voltage", "voltage", "V", "measurement", 1.0, 1),
    ("em1", "current", "current", "Current", "current", "A", "measurement", 1.0, 3),
    ("em1data", "total_act_energy", "energy", "Energy", "energy", "kWh", "total_increasing", 0.001, 3),
    ("em", "total_act_power", "power", "Power", "power", "W", "measurement", 1.0, 1),
    ("em", "total_current", "current", "Current", "current", "A", "measurement", 1.0, 3),
    ("emdata", "total_act", "energy", "Energy", "energy", "kWh", "total_increasing", 0.001, 3),
    ("temperature", "tC", "temperature", "Temperature", "temperature", "°C", "measurement", 1.0, 1),
    ("humidity", "rh", "humidity", "Humidity", "humidity", "%", "measurement", 1.0, 1),
    ("illuminance", "lux", "illuminance", "Illuminance", "illuminance", "lx", "measurement", 1.0, 0),
    ("devicepower", "battery.percent", "battery", "Battery", "battery", "%", "measurement", 1.0, 0),
];

/// A number with `decimals` places, without trailing zeros past the point.
pub fn number(v: f64, decimals: u32) -> String {
    let s = format!("{v:.*}", decimals as usize);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

fn path<'a>(v: &'a Value, p: &str) -> &'a Value {
    p.split('.').fold(v, |v, k| &v[k])
}

/// `switch:0` → ("switch", 0).
pub fn split_key(key: &str) -> Option<(&str, u32)> {
    let (t, n) = key.split_once(':')?;
    Some((t, n.parse().ok()?))
}

/// What a cover shows: its state and position, from a `cover:N` status.
pub fn cover_state(s: &Value) -> (&'static str, Option<u64>) {
    let pos = s["current_pos"].as_u64().map(|p| p.min(100));
    let state = match s["state"].as_str().unwrap_or("") {
        "opening" => "opening",
        "closing" => "closing",
        "closed" => "closed",
        "open" => "open",
        _ => match pos {
            Some(0) => "closed",
            Some(_) => "open",
            None => "unknown",
        },
    };
    (state, pos)
}

/// The light's state and attributes, from a `light:N` status (brightness 0–100).
pub fn light_attrs(s: &Value) -> (&'static str, Value) {
    let mut a = json!({ "supported_color_modes": ["brightness"] });
    if !s["output"].as_bool().unwrap_or(false) {
        return ("off", a);
    }
    let pct = s["brightness"].as_f64().unwrap_or(100.0).clamp(0.0, 100.0);
    a["color_mode"] = json!("brightness");
    a["brightness"] = json!(((pct / 100.0 * 255.0).round() as u64).max(1));
    ("on", a)
}

/// The `Light.Set` parameters for a `light.turn_on` call.
pub fn light_set(call: &ServiceCall, id: u32) -> Value {
    let mut p = json!({ "id": id, "on": true });
    let pct = match (call.f64("brightness"), call.f64("brightness_pct")) {
        (Some(v), _) => Some(v / 255.0 * 100.0),
        (None, Some(p)) => Some(p),
        _ => None,
    };
    if let Some(b) = pct {
        if b <= 0.0 {
            p["on"] = json!(false);
        } else {
            p["brightness"] = json!(b.round().clamp(1.0, 100.0) as u64);
        }
    }
    if let Some(t) = call.f64("transition") {
        p["transition_duration"] = json!(t.clamp(0.0, 10800.0));
    }
    p
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn sha(s: &str) -> String {
    hex(&Sha256::digest(s.as_bytes()))
}

/// The device's name: its own, else the name of its one switch, cover or light, else its model.
pub fn device_name(
    me: &Value,
    config: &Value,
    names: &BTreeMap<String, String>,
    counts: &BTreeMap<String, usize>,
) -> String {
    let own = me["name"].as_str().or(config["sys"]["device"]["name"].as_str()).filter(|n| !n.trim().is_empty());
    if let Some(n) = own {
        return n.trim().to_string();
    }
    let outputs: usize = ["switch", "cover", "light"].iter().map(|t| counts.get(*t).copied().unwrap_or(0)).sum();
    if outputs == 1 {
        let named = ["switch:0", "cover:0", "light:0"].iter().find_map(|k| names.get(*k));
        if let Some(n) = named {
            return n.clone();
        }
    }
    match me["app"].as_str().filter(|a| !a.is_empty()) {
        Some(app) => format!("Shelly {app}"),
        None => "Shelly".to_string(),
    }
}

/// The pairs in a `WWW-Authenticate: Digest a="b", c=d` header.
pub fn challenge(header: &str) -> BTreeMap<String, String> {
    let rest = header.trim().strip_prefix("Digest").unwrap_or(header);
    let mut out = BTreeMap::new();
    let mut s = rest.trim();
    while !s.is_empty() {
        let Some((k, v)) = s.split_once('=') else { break };
        let k = k.trim().trim_start_matches(',').trim().to_ascii_lowercase();
        let v = v.trim_start();
        let (val, tail) = if let Some(q) = v.strip_prefix('"') {
            match q.find('"') {
                Some(end) => (&q[..end], &q[end + 1..]),
                None => (q, ""),
            }
        } else {
            match v.find(',') {
                Some(end) => (&v[..end], &v[end..]),
                None => (v, ""),
            }
        };
        out.insert(k, val.trim().to_string());
        s = tail.trim_start().trim_start_matches(',').trim_start();
    }
    out
}

/// The `Authorization` header for a POST to `/rpc` (RFC 7616 with SHA-256, `qop=auth`).
pub fn authorization(realm: &str, nonce: &str, password: &str, nc: u32, cnonce: &str) -> String {
    let ha1 = sha(&format!("admin:{realm}:{password}"));
    let ha2 = sha("POST:/rpc");
    let response = sha(&format!("{ha1}:{nonce}:{nc:08x}:{cnonce}:auth:{ha2}"));
    format!(
        "Digest username=\"admin\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"/rpc\", algorithm=SHA-256, \
         qop=auth, nc={nc:08x}, cnonce=\"{cnonce}\", response=\"{response}\""
    )
}

/// `host[:port]` → (host, port), port 80 when there's none.
pub fn host_port(h: &str) -> (&str, u16) {
    match h.rsplit_once(':').map(|(a, p)| (a, p.parse::<u16>())) {
        Some((a, Ok(p))) => (a, p),
        _ => (h, 80),
    }
}

/// The `auth` object a WebSocket frame carries once the device asked for a password: the
/// HTTP digest's sums, over `dummy_method:dummy_uri` instead of a request line, with `nc`
/// a plain number.
pub fn ws_auth(realm: &str, nonce: &Value, nc: u64, password: &str, cnonce: &str) -> Value {
    let ha1 = sha(&format!("admin:{realm}:{password}"));
    let ha2 = sha("dummy_method:dummy_uri");
    let n = match nonce {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    let response = sha(&format!("{ha1}:{n}:{nc}:{cnonce}:auth:{ha2}"));
    json!({ "realm": realm, "username": "admin", "nonce": nonce, "nc": nc, "cnonce": cnonce,
            "response": response, "algorithm": "SHA-256" })
}

/// Lay `src` over `dst`, object by object (a `NotifyStatus` carries only what changed).
pub fn merge(dst: &mut Value, src: &Value) {
    match (dst, src) {
        (Value::Object(d), Value::Object(s)) => {
            for (k, v) in s {
                merge(d.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (d, s) => *d = s.clone(),
    }
}

/// A button input's event, as `shelly_devices_click` names it.
pub fn click(event: &str) -> Option<&'static str> {
    Some(match event {
        "single_push" => "single",
        "double_push" => "double",
        "triple_push" => "triple",
        "long_push" => "long",
        "btn_down" => "down",
        "btn_up" => "up",
        _ => return None,
    })
}

/// The WebSocket on `/rpc` a device sends its changes and button presses over, to the
/// `src` that last called it over the socket.
struct Push {
    ws: WebSocket,
    src: String,
    next_id: u64,
    /// (realm, nonce, nc) once the device asked for a password.
    auth: Option<(String, Value, u64)>,
}

impl Push {
    /// Connect and call `Shelly.GetStatus`, signing in when asked to. Gives back the status.
    fn open(host: &str, password: &str, src: &str) -> Result<(Push, Value)> {
        let (ip, port) = host_port(host);
        let conn = TcpConn::connect(ip, port, TIMEOUT)?;
        let ws = WebSocket::handshake(conn, host, "/rpc", TIMEOUT)?;
        let mut p = Push { ws, src: src.to_string(), next_id: 0, auth: None };
        let status = p.call("Shelly.GetStatus", password)?;
        Ok((p, status))
    }

    fn call(&mut self, method: &str, password: &str) -> Result<Value> {
        loop {
            self.next_id += 1;
            let mut f = json!({ "id": self.next_id, "src": self.src, "method": method });
            if let Some((realm, nonce, nc)) = &mut self.auth {
                let mut c = [0u8; 8];
                getrandom::fill(&mut c).map_err(|e| Error::msg(format!("random: {e}")))?;
                f["auth"] = ws_auth(realm, nonce, *nc, password, &hex(&c));
                *nc += 1;
            }
            self.ws.send_text(&f.to_string())?;
            let answer = self.answer(self.next_id)?;
            if let Some(r) = answer.get("result") {
                return Ok(r.clone());
            }
            let e = &answer["error"];
            if e["code"] != json!(401) {
                bail!("{method}: {}", e["message"].as_str().unwrap_or("refused"));
            }
            if password.is_empty() {
                bail!("it has a password: enter it in the plugin's settings");
            }
            if self.auth.is_some() {
                bail!("it didn't take the password");
            }
            let c: Value = serde_json::from_str(e["message"].as_str().unwrap_or(""))
                .map_err(|_| Error::msg("it asked for a password in a way this plugin doesn't understand"))?;
            let realm = c["realm"].as_str().unwrap_or("").to_string();
            let nc = c["nc"].as_u64().or_else(|| c["nc"].as_str().and_then(|s| s.parse().ok())).unwrap_or(1);
            self.auth = Some((realm, c["nonce"].clone(), nc));
        }
    }

    fn answer(&mut self, id: u64) -> Result<Value> {
        for _ in 0..50 {
            match self.ws.recv(TIMEOUT)? {
                Some(Message::Text(t)) => {
                    let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                    if v["id"] == json!(id) {
                        return Ok(v);
                    }
                }
                Some(Message::Close) => bail!("it closed the connection"),
                Some(Message::Binary(_)) => {}
                None => break,
            }
        }
        bail!("no answer")
    }
}

/// One device's address and sign-in.
struct Conn {
    host: String,
    password: String,
    /// The last (realm, nonce) the device asked for, used until it asks again.
    nonce: Option<(String, String)>,
    nc: u32,
    next_id: u64,
}

impl Conn {
    fn post(&mut self, body: &Value) -> Result<runewatt_plugin_sdk::http::Response> {
        let mut req = Request::post(format!("http://{}/rpc", self.host)).timeout(TIMEOUT).json(body)?;
        if let Some((realm, nonce)) = &self.nonce {
            self.nc += 1;
            let mut c = [0u8; 8];
            getrandom::fill(&mut c).map_err(|e| Error::msg(format!("random: {e}")))?;
            req = req.header("authorization", authorization(realm, nonce, &self.password, self.nc, &hex(&c)));
        }
        req.send_lan(Trust::PublicRoots)
    }

    /// Calls `method` and gives back its `result`.
    fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next_id += 1;
        let body = json!({ "id": self.next_id, "method": method, "params": params });
        let mut r = self.post(&body)?;
        if r.status == 401 {
            if self.password.is_empty() {
                bail!("{} has a password: enter it in the plugin's settings", self.host);
            }
            let c = challenge(r.header("www-authenticate").unwrap_or(""));
            let (Some(realm), Some(nonce)) = (c.get("realm"), c.get("nonce")) else {
                bail!("{} asked for a password in a way this plugin doesn't understand", self.host);
            };
            self.nonce = Some((realm.clone(), nonce.clone()));
            self.nc = 0;
            r = self.post(&body)?;
            if r.status == 401 {
                self.nonce = None;
                bail!("{} didn't take the password", self.host);
            }
        }
        let v: Value = r.error_for_status()?.json()?;
        if let Some(e) = v.get("error") {
            bail!("{} {method}: {}", self.host, e["message"].as_str().unwrap_or("failed"));
        }
        Ok(v["result"].clone())
    }
}

/// A switch, cover or light: a component that can be changed.
struct Output {
    kind: &'static str,
    n: u32,
    entity: Entity,
}

struct Device {
    conn: Conn,
    id: String,
    name: String,
    info: DeviceInfo,
    /// Channel names from `Shelly.GetConfig`, by component key.
    names: BTreeMap<String, String>,
    /// How many of each component type it has (to name single-channel devices after themselves).
    counts: BTreeMap<String, usize>,
    outputs: BTreeMap<String, Output>,
    /// `input:N` switch inputs, by key.
    inputs: BTreeMap<String, Entity>,
    /// By `{component key}-{reading key}`.
    sensors: BTreeMap<String, Entity>,
    misses: u32,
    /// The last full status, which notifications are laid over.
    status: Value,
    push: Option<Push>,
    /// When to try the notification socket next.
    push_at: u64,
    /// Said already that it couldn't be opened.
    push_said: bool,
}

impl Device {
    /// A component's name: its own, or the device's (and a number when there are several).
    fn label(&self, key: &str) -> String {
        let (t, n) = split_key(key).unwrap_or((key, 0));
        // `em1data:0` holds `em1:0`'s energy and goes by its name.
        let base = t.trim_end_matches("data");
        if let Some(name) = self.names.get(&format!("{base}:{n}")) {
            return name.clone();
        }
        if self.counts.get(base).copied().unwrap_or(1) <= 1 {
            self.name.clone()
        } else {
            format!("{} {}", self.name, n + 1)
        }
    }

    fn update(&mut self, status: &Value) -> Result<()> {
        let Some(obj) = status.as_object() else { return Ok(()) };
        for (key, s) in obj {
            let Some((t, n)) = split_key(key) else { continue };
            let uid = format!("{}-{}-{n}", self.id, t);
            match t {
                "switch" | "cover" | "light" => {
                    if !self.outputs.contains_key(key) {
                        let mut d = EntityDescription::new(t, &uid).name(self.label(key)).device(&self.info);
                        if t == "cover" {
                            let pos = s["pos_control"].as_bool().unwrap_or(false);
                            d = d.features(COVER_OPEN_CLOSE_STOP | if pos { COVER_POSITION } else { 0 });
                        } else if t == "light" {
                            d = d.features(LIGHT_FEATURES);
                        }
                        let kind = match t {
                            "switch" => "switch",
                            "cover" => "cover",
                            _ => "light",
                        };
                        let entity = Entity::register(d, "unknown", json!({}))?;
                        self.outputs.insert(key.clone(), Output { kind, n, entity });
                    }
                    let (state, attrs) = match t {
                        "switch" => (if s["output"].as_bool().unwrap_or(false) { "on" } else { "off" }, json!({})),
                        "cover" => {
                            let (st, pos) = cover_state(s);
                            (st, pos.map_or(json!({}), |p| json!({ "current_position": p })))
                        }
                        _ => light_attrs(s),
                    };
                    self.outputs.get_mut(key).expect("registered").entity.set(state, attrs)?;
                }
                "input" => {
                    // Button inputs have no state (`null`); only switch inputs are shown.
                    let Some(on) = s["state"].as_bool() else { continue };
                    if !self.inputs.contains_key(key) {
                        let d = EntityDescription::new("binary_sensor", format!("{uid}-input"))
                            .name(format!("{} Input", self.label(key)))
                            .device(&self.info);
                        self.inputs.insert(key.clone(), Entity::register(d, "unknown", json!({}))?);
                    }
                    self.inputs.get_mut(key).expect("registered").set(if on { "on" } else { "off" }, json!({}))?;
                }
                _ => {}
            }
            for (ct, field, rkey, label, class, unit, sc, factor, decimals) in READINGS {
                if *ct != t {
                    continue;
                }
                let Some(v) = path(s, field).as_f64() else { continue };
                let skey = format!("{key}-{rkey}");
                if !self.sensors.contains_key(&skey) {
                    let mut d = EntityDescription::new("sensor", format!("{uid}-{rkey}"))
                        .name(format!("{} {label}", self.label(key)))
                        .device(&self.info)
                        .device_class(class)
                        .unit(unit)
                        .state_class(sc);
                    if *rkey == "voltage" || *rkey == "current" {
                        d = d.entity_category("diagnostic");
                    }
                    self.sensors.insert(skey.clone(), Entity::register(d, "unknown", json!({}))?);
                }
                let a = json!({ "unit_of_measurement": unit, "device_class": class, "state_class": sc });
                self.sensors.get_mut(&skey).expect("registered").set(&number(v * factor, *decimals), a)?;
            }
        }
        Ok(())
    }

    fn unavailable(&mut self) -> Result<()> {
        for o in self.outputs.values_mut() {
            o.entity.unavailable()?;
        }
        for e in self.inputs.values_mut().chain(self.sensors.values_mut()) {
            e.unavailable()?;
        }
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        let status = self.conn.rpc("Shelly.GetStatus", json!({}))?;
        self.update(&status)?;
        self.status = status;
        Ok(())
    }

    /// Open the notification socket when it's down and due.
    fn connect_push(&mut self, src: &str) -> Result<()> {
        let now = timers::now_ms();
        if self.push.is_some() || now < self.push_at {
            return Ok(());
        }
        match Push::open(&self.conn.host, &self.conn.password, src) {
            Ok((p, status)) => {
                info!("{}: hearing its changes and button presses as they happen", self.name);
                self.push = Some(p);
                self.push_said = false;
                self.update(&status)?;
                self.status = status;
            }
            Err(e) => {
                self.push_at = now + PUSH_RETRY_MS;
                if !self.push_said {
                    info!("{}: no notification socket ({e}), so changes show at the next poll", self.name);
                    self.push_said = true;
                }
            }
        }
        Ok(())
    }

    /// Everything the socket brought since the last look.
    fn listen(&mut self) -> Result<()> {
        loop {
            let Some(p) = self.push.as_mut() else { return Ok(()) };
            let text = match p.ws.recv(Duration::ZERO) {
                Ok(Some(Message::Text(t))) => t,
                Ok(Some(Message::Binary(_))) => continue,
                Ok(None) => return Ok(()),
                Ok(Some(Message::Close)) | Err(_) => {
                    info!("{}: its notification socket closed; opening it again soon", self.name);
                    self.push = None;
                    self.push_at = timers::now_ms() + PUSH_AGAIN_MS;
                    return Ok(());
                }
            };
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            self.notified(&v)?;
        }
    }

    fn notified(&mut self, v: &Value) -> Result<()> {
        let mut params = v["params"].clone();
        if let Some(o) = params.as_object_mut() {
            o.remove("ts");
        }
        match v["method"].as_str().unwrap_or("") {
            "NotifyStatus" => {
                merge(&mut self.status, &params);
                let mut changed = serde_json::Map::new();
                for k in params.as_object().into_iter().flat_map(|o| o.keys()) {
                    changed.insert(k.clone(), self.status[k].clone());
                }
                self.update(&Value::Object(changed))?;
            }
            "NotifyFullStatus" => {
                self.update(&params)?;
                self.status = params;
            }
            "NotifyEvent" => {
                for ev in params["events"].as_array().into_iter().flatten() {
                    let comp = ev["component"].as_str().unwrap_or("");
                    let (Some(kind), Some(("input", n))) = (ev["event"].as_str().and_then(click), split_key(comp))
                    else {
                        continue;
                    };
                    debug!("{} {comp}: {kind}", self.name);
                    events::fire(
                        "shelly_devices_click",
                        &json!({ "device_id": self.id, "device": self.name, "input": self.label(comp),
                                 "channel": n + 1, "click_type": kind }),
                    )?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn owns(&self, eid: &str) -> Option<String> {
        self.outputs.iter().find(|(_, o)| o.entity.id == eid).map(|(k, _)| k.clone())
    }

    fn command(&mut self, key: &str, call: &ServiceCall) -> Result<()> {
        let o = &self.outputs[key];
        let (kind, id) = (o.kind, o.n);
        let (method, params) = match (kind, call.domain.as_str(), call.service.as_str()) {
            ("switch", "switch", "turn_on") => ("Switch.Set", json!({ "id": id, "on": true })),
            ("switch", "switch", "turn_off") => ("Switch.Set", json!({ "id": id, "on": false })),
            ("switch", "switch", "toggle") => ("Switch.Toggle", json!({ "id": id })),
            ("light", "light", "turn_on") => ("Light.Set", light_set(call, id)),
            ("light", "light", "turn_off") => {
                let mut p = json!({ "id": id, "on": false });
                if let Some(t) = call.f64("transition") {
                    p["transition_duration"] = json!(t.clamp(0.0, 10800.0));
                }
                ("Light.Set", p)
            }
            ("light", "light", "toggle") => ("Light.Toggle", json!({ "id": id })),
            ("cover", "cover", "open_cover") => ("Cover.Open", json!({ "id": id })),
            ("cover", "cover", "close_cover") => ("Cover.Close", json!({ "id": id })),
            ("cover", "cover", "stop_cover") => ("Cover.Stop", json!({ "id": id })),
            ("cover", "cover", "set_cover_position") => {
                let pos = call
                    .f64("position")
                    .ok_or_else(|| Error::invalid("set_cover_position needs `position`"))?
                    .round()
                    .clamp(0.0, 100.0) as u64;
                ("Cover.GoToPosition", json!({ "id": id, "pos": pos }))
            }
            _ => return Err(call.unsupported()),
        };
        self.conn.rpc(method, params)?;
        debug!("{} {method}", self.name);
        self.refresh()
    }
}

struct Shelly {
    cfg: Cfg,
    /// The `src` its WebSocket calls carry, which notifications are addressed to.
    src: String,
    /// By device id (`shellyplus1pm-a8032ab12345`).
    devices: BTreeMap<String, Device>,
}

fn identify(host: &str) -> Result<Value> {
    let r = Request::get(format!("http://{host}/shelly")).timeout(TIMEOUT).send_lan(Trust::PublicRoots)?;
    r.error_for_status()?.json()
}

impl Shelly {
    /// Ask a device what it is and add it (or move it to its new address).
    fn add(&mut self, host: &str) -> Result<()> {
        let me = identify(host)?;
        // First-generation devices answer with `type` and no `gen`.
        if me["gen"].as_u64().unwrap_or(0) < 2 {
            if me["type"].is_string() || me["gen"].is_number() {
                bail!("{host} is a first-generation Shelly, which this plugin doesn't speak: use MQTT for it");
            }
            bail!("{host} doesn't look like a Shelly");
        }
        let Some(id) = me["id"].as_str().map(str::to_ascii_lowercase) else {
            bail!("{host} doesn't look like a Shelly");
        };
        if let Some(d) = self.devices.get_mut(&id) {
            if d.conn.host != host {
                info!("{} moved to {host}", d.name);
                d.conn.host = host.to_string();
            }
            return Ok(());
        }
        if me["auth_en"].as_bool().unwrap_or(false) && self.cfg.password.is_empty() {
            bail!("{host} has a password: enter it in the plugin's settings");
        }
        let mut conn =
            Conn { host: host.to_string(), password: self.cfg.password.clone(), nonce: None, nc: 0, next_id: 0 };
        let config = conn.rpc("Shelly.GetConfig", json!({}))?;
        let status = conn.rpc("Shelly.GetStatus", json!({}))?;
        let app = me["app"].as_str().unwrap_or("");
        let mac = me["mac"].as_str().unwrap_or("").to_ascii_lowercase();
        let mut names = BTreeMap::new();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(obj) = config.as_object() {
            for (key, c) in obj {
                if let Some(n) = c["name"].as_str().filter(|n| !n.trim().is_empty()) {
                    names.insert(key.clone(), n.trim().to_string());
                }
            }
        }
        if let Some(obj) = status.as_object() {
            for key in obj.keys() {
                if let Some((t, _)) = split_key(key) {
                    *counts.entry(t.to_string()).or_default() += 1;
                }
            }
        }
        let name = device_name(&me, &config, &names, &counts);
        let mut info = DeviceInfo::new(format!("shelly:{id}"), &name)
            .manufacturer("Shelly")
            .model(if app.is_empty() { me["model"].as_str().unwrap_or("") } else { app })
            .sw_version(me["ver"].as_str().unwrap_or(""));
        if !mac.is_empty() {
            info = info.mac(mac);
        }
        let mut d = Device {
            conn,
            id: id.clone(),
            name,
            info,
            names,
            counts,
            outputs: BTreeMap::new(),
            inputs: BTreeMap::new(),
            sensors: BTreeMap::new(),
            misses: 0,
            status: Value::Null,
            push: None,
            push_at: 0,
            push_said: false,
        };
        d.update(&status)?;
        d.status = status;
        info!("{} ({id}) at {host}: {} outputs, {} sensors", d.name, d.outputs.len(), d.sensors.len());
        self.devices.insert(id, d);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut hosts: Vec<String> =
            self.cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        if self.cfg.discover {
            match browse_mdns(MDNS, Duration::from_secs(3)) {
                Ok(found) => {
                    for s in found {
                        if let Some(ip) = s.addresses.first() {
                            hosts.push(if s.port == 80 || s.port == 0 {
                                ip.clone()
                            } else {
                                format!("{ip}:{}", s.port)
                            });
                        }
                    }
                }
                Err(e) => warn!("looking for Shelly devices: {e}"),
            }
        }
        for h in hosts {
            if let Err(e) = self.add(&h) {
                warn!("{h}: {e}");
            }
        }
        Ok(())
    }

    fn poll(&mut self, id: &str) -> Result<()> {
        let d = self.devices.get_mut(id).expect("device");
        match d.refresh() {
            Ok(()) => {
                d.misses = 0;
                Ok(())
            }
            Err(e) => {
                d.misses += 1;
                if d.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", d.name, d.conn.host);
                }
                if d.misses >= MISSES {
                    d.unavailable()?;
                }
                Ok(())
            }
        }
    }
}

impl Plugin for Shelly {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no device addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("shelly_devices", "discover")
            .description("Look for new Shelly devices on the network.")
            .register()?;
        let mut r = [0u8; 4];
        getrandom::fill(&mut r).map_err(|e| Error::msg(format!("random: {e}")))?;
        let mut me = Shelly { cfg, src: format!("runewatt-{}", hex(&r)), devices: BTreeMap::new() };
        me.scan()?;
        info!("{} Shelly devices", me.devices.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("discover", Duration::from_secs(600))?;
        timers::every("listen", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            return self.scan();
        }
        if timer == "listen" {
            for d in self.devices.values_mut() {
                d.connect_push(&self.src)?;
                d.listen()?;
            }
            return Ok(());
        }
        let ids: Vec<String> = self.devices.keys().cloned().collect();
        for id in ids {
            self.poll(&id)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("shelly_devices", "discover") {
            let before = self.devices.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.devices.len() - before, "devices": self.devices.len() })));
        }
        for eid in &call.entity_ids {
            for d in self.devices.values_mut() {
                if let Some(key) = d.owns(eid) {
                    d.command(&key, &call)?;
                }
            }
        }
        Ok(None)
    }
}

export_plugin!(Shelly);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_covers_and_lights() {
        assert_eq!(cover_state(&json!({ "state": "stopped", "current_pos": 40 })), ("open", Some(40)));
        assert_eq!(cover_state(&json!({ "state": "stopped", "current_pos": 0 })), ("closed", Some(0)));
        assert_eq!(cover_state(&json!({ "state": "closing", "current_pos": 70 })), ("closing", Some(70)));
        assert_eq!(cover_state(&json!({ "state": "stopped" })), ("unknown", None));
        let (st, a) = light_attrs(&json!({ "output": true, "brightness": 50 }));
        assert_eq!((st, a["brightness"].clone()), ("on", json!(128)));
        assert_eq!(light_attrs(&json!({ "output": false, "brightness": 50 })).0, "off");
        assert_eq!(split_key("em1data:1"), Some(("em1data", 1)));
        assert_eq!(split_key("sys"), None);
        assert_eq!(number(1234.5678 * 0.001, 3), "1.235");
    }

    #[test]
    fn signs_requests() {
        let c =
            challenge(r#"Digest qop="auth", realm="shellyplus1pm-a8032ab12345", nonce="60dc59c6", algorithm=SHA-256"#);
        assert_eq!(c["realm"], "shellyplus1pm-a8032ab12345");
        assert_eq!(c["nonce"], "60dc59c6");
        assert_eq!(c["algorithm"], "SHA-256");
        assert_eq!(c["qop"], "auth");
        let h = authorization("shellyplus1pm-a8032ab12345", "60dc59c6", "pa55word", 1, "abcd");
        assert!(h.contains("nc=00000001"), "{h}");
        let ha1 = sha("admin:shellyplus1pm-a8032ab12345:pa55word");
        let ha2 = sha("POST:/rpc");
        let want = sha(&format!("{ha1}:60dc59c6:00000001:abcd:auth:{ha2}"));
        assert!(h.contains(&format!("response=\"{want}\"")), "{h}");
        // Over the WebSocket: the request line is a dummy one and nc a plain number.
        let a = ws_auth("shellypro4pm-f008d1d8b8b8", &json!(1625038762), 1, "pa55word", "abcd");
        let ha1 = sha("admin:shellypro4pm-f008d1d8b8b8:pa55word");
        let ha2 = sha("dummy_method:dummy_uri");
        assert_eq!(a["response"], json!(sha(&format!("{ha1}:1625038762:1:abcd:auth:{ha2}"))));
        assert_eq!(
            (a["nonce"].clone(), a["nc"].clone(), a["username"].clone()),
            (json!(1625038762), json!(1), json!("admin"))
        );
    }

    #[test]
    fn lays_notifications_over_the_status() {
        let mut s = json!({ "switch:0": { "id": 0, "output": false, "apower": 0.0, "aenergy": { "total": 10.0, "by_minute": [1, 2] } } });
        merge(
            &mut s,
            &json!({ "switch:0": { "apower": 52.5, "aenergy": { "total": 10.5 } }, "input:0": { "id": 0, "state": true } }),
        );
        assert_eq!(s["switch:0"]["output"], json!(false));
        assert_eq!(s["switch:0"]["apower"], json!(52.5));
        assert_eq!(s["switch:0"]["aenergy"], json!({ "total": 10.5, "by_minute": [1, 2] }));
        assert_eq!(s["input:0"]["state"], json!(true));
        assert_eq!(host_port("192.168.1.20"), ("192.168.1.20", 80));
        assert_eq!(host_port("192.168.1.20:8080"), ("192.168.1.20", 8080));
        assert_eq!((click("double_push"), click("config_changed")), (Some("double"), None));
    }
}
