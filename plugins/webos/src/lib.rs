//! LG webOS TVs over their local second-screen API: a WebSocket on port 3001 (TLS with the
//! TV's own certificate) or 3000 (plain, older TVs), carrying JSON messages.
//!
//! The first time, `register` without a key makes the TV ask the viewer whether to allow
//! the connection; once allowed, the TV answers `registered` with a client key, kept and
//! sent with every later `register`. Requests are `{"type": "request", "id", "uri":
//! "ssap://...", "payload"}` and answered with the same id; a `subscribe` keeps answering
//! with its id whenever the thing changes, so power, the app in front and the volume are
//! followed without polling. Remote buttons go over a second socket the TV hands out
//! (`getPointerInputSocket`) as `type:button\nname:HOME\n\n`. TVs answer SSDP searches for
//! `urn:lge-com:service:webos-second-screen:1`; turning one on is Wake-on-LAN.

use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, Trust, search_ssdp, tls, wake_on_lan};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::ws::{Message, WebSocket};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const ST: &str = "urn:lge-com:service:webos-second-screen:1";
const WSS_PORT: u16 = 3001;
const WS_PORT: u16 = 3000;
const IO: Duration = Duration::from_secs(5);
const CONNECT: Duration = Duration::from_secs(2);
/// The TV gives up on its prompt after two minutes.
const PROMPT_MS: u64 = 125_000;
const RETRY_MS: u64 = 15_000;
/// The client manifest LG's own remote apps register with, signed by LG (from the Connect
/// SDK, Apache-2.0).
const MANIFEST: &str = include_str!("manifest.json");
/// Pause, set volume, mute, previous, next, turn off, volume steps, select source, stop,
/// play.
const FEATURES: u32 = 1 | 4 | 8 | 16 | 32 | 256 | 1024 | 2048 | 4096 | 16384;
const TURN_ON: u32 = 128;
/// Power states that mean the TV is off, though it may still answer.
const OFF_STATES: &[&str] = &["Power Off", "Suspend", "Active Standby"];

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    /// The TV's MAC address, to turn it on with Wake-on-LAN.
    #[serde(default)]
    mac: String,
}
fn yes() -> bool {
    true
}

/// What's kept of each paired TV, by address.
#[derive(Serialize, Deserialize, Clone, Default)]
struct Saved {
    key: String,
    id: String,
    name: String,
    model: String,
    #[serde(default)]
    macs: Vec<String>,
}

fn load_saved() -> BTreeMap<String, Saved> {
    storage::get_json("tvs").ok().flatten().unwrap_or_default()
}

/// `aa:bb:cc:dd:ee:ff`, lowercase, from any common spelling.
pub fn norm_mac(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_ascii_lowercase();
    let seps = s.chars().filter(|c| !c.is_ascii_hexdigit()).all(|c| c == ':' || c == '-' || c == '.');
    (hex.len() == 12 && seps)
        .then(|| hex.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c)).collect::<Vec<_>>().join(":"))
}

/// The registration payload: signed manifest, or the same permissions unsigned for
/// firmware that turns the signature down.
pub fn register_payload(key: Option<&str>, signed: bool) -> Value {
    let mut m: Value = serde_json::from_str(MANIFEST).unwrap_or_default();
    if !signed && let Some(obj) = m.as_object_mut() {
        obj.remove("signatures");
        let extra = obj.remove("signed").map(|s| s["permissions"].clone()).unwrap_or_default();
        let mut all: BTreeSet<String> = BTreeSet::new();
        for p in obj["permissions"].as_array().into_iter().flatten().chain(extra.as_array().into_iter().flatten()) {
            if let Some(p) = p.as_str() {
                all.insert(p.to_string());
            }
        }
        obj.insert("permissions".into(), json!(all));
    }
    let mut p = json!({ "forcePairing": false, "pairingType": "PROMPT", "manifest": m });
    if let Some(k) = key {
        p["client-key"] = json!(k);
    }
    p
}

/// Volume and mute from a `getVolume` answer, nested under `volumeStatus` on newer TVs.
pub fn volume_of(p: &Value) -> (Option<u32>, Option<bool>) {
    let vs = p.get("volumeStatus").unwrap_or(p);
    let volume = vs["volume"].as_u64().map(|v| v as u32);
    let muted = vs["muteStatus"].as_bool().or(vs["muted"].as_bool()).or(p["muted"].as_bool());
    (volume, muted)
}

/// (secure, host, port, path) of a `ws://` or `wss://` URL.
fn split_ws_url(url: &str) -> Option<(bool, String, u16, String)> {
    let (secure, rest) = match url.split_once("://")? {
        ("wss", r) => (true, r),
        ("ws", r) => (false, r),
        _ => return None,
    };
    let (authority, path) = rest.split_once('/').map(|(a, p)| (a, format!("/{p}"))).unwrap_or((rest, "/".into()));
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().ok()?),
        None => (authority.to_string(), if secure { WSS_PORT } else { WS_PORT }),
    };
    Some((secure, host, port, path))
}

fn open_ws(host: &str, port: u16, secure: bool, path: &str) -> Result<WebSocket> {
    let conn = if secure {
        TcpConn::connect_tls(host, port, tls(Trust::TrustOnFirstUse).no_hostname(), CONNECT)?
    } else {
        TcpConn::connect(host, port, CONNECT)?
    };
    WebSocket::handshake(conn, &format!("{host}:{port}"), path, IO)
}

/// The control socket, with the subscription updates read while waiting for an answer.
struct Link {
    ws: WebSocket,
    secure: bool,
    next: u64,
    events: VecDeque<Value>,
}

impl Link {
    fn open(host: &str) -> Result<Link> {
        let (ws, secure) = match open_ws(host, WSS_PORT, true, "/") {
            Ok(ws) => (ws, true),
            Err(e) => match open_ws(host, WS_PORT, false, "/") {
                Ok(ws) => (ws, false),
                Err(_) => return Err(e),
            },
        };
        Ok(Link { ws, secure, next: 0, events: VecDeque::new() })
    }

    fn send(&mut self, v: &Value) -> Result<()> {
        self.ws.send_text(&v.to_string())
    }

    /// The next message off the socket, waiting up to `wait`.
    fn recv(&mut self, wait: Duration) -> Result<Option<Value>> {
        loop {
            match self.ws.recv(wait)? {
                None => return Ok(None),
                Some(Message::Close) => bail!("the TV closed the connection"),
                Some(Message::Binary(_)) => continue,
                Some(Message::Text(t)) => match serde_json::from_str::<Value>(&t) {
                    Ok(v) => return Ok(Some(v)),
                    Err(_) => continue,
                },
            }
        }
    }

    /// The answer to message `id`, keeping subscription updates that come first.
    fn wait(&mut self, id: &str) -> Result<Value> {
        loop {
            let Some(v) = self.recv(IO)? else { bail!("the TV didn't answer") };
            if v["id"] == id {
                return Ok(v);
            }
            if v["id"].as_str().is_some_and(|i| !i.starts_with('r')) {
                self.events.push_back(v);
            }
        }
    }

    fn ask(&mut self, typ: &str, id: String, uri: &str, payload: Value) -> Result<Value> {
        self.send(&json!({ "type": typ, "id": id, "uri": format!("ssap://{uri}"), "payload": payload }))?;
        let v = self.wait(&id)?;
        if v["type"] == "error" {
            bail!("{uri}: {}", v["error"].as_str().unwrap_or("refused"));
        }
        let p = v.get("payload").cloned().unwrap_or(Value::Null);
        if p["returnValue"] == false {
            bail!("{uri}: {}", p["errorText"].as_str().unwrap_or("failed"));
        }
        Ok(p)
    }

    fn request(&mut self, uri: &str, payload: Value) -> Result<Value> {
        self.next += 1;
        self.ask("request", format!("r{}", self.next), uri, payload)
    }

    /// Subscribe under the fixed id `name`, returning the first answer.
    fn subscribe(&mut self, name: &str, uri: &str) -> Result<Value> {
        self.ask("subscribe", name.to_string(), uri, json!({}))
    }

    /// Send without waiting: the TV may not answer `turnOff` before it goes.
    fn fire(&mut self, uri: &str) -> Result<()> {
        self.next += 1;
        self.send(&json!({ "type": "request", "id": format!("r{}", self.next), "uri": format!("ssap://{uri}"), "payload": {} }))
    }
}

/// How a registration went.
enum Reg {
    Registered(String),
    /// The TV is asking the viewer.
    Prompt,
}

fn register(link: &mut Link, key: Option<&str>) -> Result<Reg> {
    let mut last = String::new();
    for signed in [true, false] {
        link.send(&json!({ "type": "register", "id": "register_0", "payload": register_payload(key, signed) }))?;
        let v = link.wait("register_0")?;
        match v["type"].as_str() {
            Some("registered") => {
                let k = v["payload"]["client-key"].as_str().or(key).unwrap_or_default();
                return Ok(Reg::Registered(k.to_string()));
            }
            Some("response") if v["payload"]["pairingType"] == "PROMPT" => return Ok(Reg::Prompt),
            Some("error") => last = v["error"].as_str().unwrap_or("refused").to_string(),
            _ => last = format!("unexpected answer {v}"),
        }
    }
    bail!("{last}")
}

struct Tv {
    host: String,
    id: String,
    name: String,
    entity: Entity,
    link: Option<Link>,
    macs: Vec<String>,
    power: String,
    app: String,
    volume: Option<u32>,
    muted: bool,
    /// (id, label, app id).
    inputs: Vec<(String, String, String)>,
    /// (id, title).
    apps: Vec<(String, String)>,
    retry_at: u64,
}

impl Tv {
    fn on(&self) -> bool {
        self.link.is_some() && !OFF_STATES.contains(&self.power.as_str())
    }

    fn sources(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for name in self.inputs.iter().map(|i| &i.1).chain(self.apps.iter().map(|a| &a.1)) {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(name)) {
                out.push(name.clone());
            }
        }
        out
    }

    fn source(&self) -> Option<String> {
        if self.app.is_empty() {
            return None;
        }
        let input = self.inputs.iter().find(|i| i.2 == self.app).map(|i| i.1.clone());
        input.or_else(|| self.apps.iter().find(|a| a.0 == self.app).map(|a| a.1.clone()))
    }

    fn show(&mut self) -> Result<()> {
        let mut a = json!({ "device_class": "tv", "source_list": self.sources() });
        if self.on() {
            if let Some(v) = self.volume {
                a["volume_level"] = json!(v as f64 / 100.0);
            }
            a["is_volume_muted"] = json!(self.muted);
            if let Some(s) = self.source() {
                a["source"] = json!(s);
            }
            if !self.app.is_empty() {
                a["app_id"] = json!(self.app);
            }
            if self.power == "Screen Off" {
                a["screen_off"] = json!(true);
            }
        }
        let state = if self.on() { "on" } else { "off" };
        self.entity.set(state, a)?;
        Ok(())
    }

    /// Take a subscription update.
    fn update(&mut self, v: &Value) {
        let p = &v["payload"];
        match v["id"].as_str() {
            Some("power") => {
                if let Some(s) = p["state"].as_str() {
                    self.power = s.to_string();
                }
            }
            Some("app") => {
                if let Some(a) = p["appId"].as_str() {
                    self.app = a.to_string();
                }
            }
            Some("volume") => {
                let (v, m) = volume_of(p);
                self.volume = v.or(self.volume);
                self.muted = m.unwrap_or(self.muted);
            }
            _ => {}
        }
    }

    fn lost(&mut self, why: &str) {
        if self.link.take().is_some() {
            info!("{} went away: {why}", self.name);
        }
        self.power.clear();
        self.app.clear();
        self.retry_at = timers::now_ms() + RETRY_MS;
    }

    fn link(&mut self) -> Result<&mut Link> {
        let name = self.name.clone();
        self.link.as_mut().ok_or_else(|| Error::msg(format!("{name} is off or unreachable")))
    }

    /// Press remote buttons over the pointer input socket the TV hands out.
    fn buttons(&mut self, names: &[&str]) -> Result<()> {
        let link = self.link()?;
        let secure = link.secure;
        let p = link.request("com.webos.service.networkinput/getPointerInputSocket", json!({}))?;
        let url = p["socketPath"].as_str().ok_or_else(|| Error::msg("the TV gave no input socket"))?;
        let (wss, host, port, path) = split_ws_url(url).ok_or_else(|| Error::msg(format!("odd input socket {url}")))?;
        // Some TVs hand out ws:// on 3000 though only wss:// is open; follow the control socket.
        let (wss, port) = if secure && !wss { (true, WSS_PORT) } else { (wss, port) };
        let mut ws = open_ws(&host, port, wss, &path)?;
        for n in names {
            ws.send_text(&format!("type:button\nname:{n}\n\n"))?;
        }
        ws.close()
    }
}

struct WebOs {
    cfg: Cfg,
    tvs: BTreeMap<String, Tv>,
    /// TVs showing the prompt: host -> (link, deadline).
    pairing: BTreeMap<String, (Link, u64)>,
    /// Hosts already asked this run; asked again only with `webos.pair`.
    asked: BTreeSet<String>,
    saved: BTreeMap<String, Saved>,
}

impl WebOs {
    fn wake_mac(&self) -> Option<String> {
        norm_mac(&self.cfg.mac)
    }

    /// Whether the MAC address in the settings is this TV's (or it never said its own).
    fn wakes(&self, macs: &[String]) -> bool {
        self.wake_mac().is_some_and(|m| macs.contains(&m) || macs.is_empty())
    }

    fn save(&self) {
        if let Err(e) = storage::set_json("tvs", &self.saved) {
            warn!("couldn't keep the TV keys: {e}");
        }
    }

    fn show(&mut self, host: &str) -> Result<()> {
        if let Some(tv) = self.tvs.get_mut(host) {
            tv.show()?;
        }
        Ok(())
    }

    /// A TV entity from what's known of it.
    fn add(&mut self, host: &str, s: &Saved) -> Result<()> {
        if self.tvs.contains_key(host) {
            return Ok(());
        }
        if let Some(old) = self.tvs.iter().find(|(_, t)| t.id == s.id).map(|(h, _)| h.clone()) {
            // The same TV at a new address.
            let mut tv = self.tvs.remove(&old).unwrap();
            tv.host = host.to_string();
            self.tvs.insert(host.to_string(), tv);
            return Ok(());
        }
        let dev = DeviceInfo::new(format!("webos:{}", s.id), &s.name).manufacturer("LG").model(&s.model);
        let entity = Entity::register(
            EntityDescription::new("media_player", format!("webos-{}", s.id))
                .name(&s.name)
                .device(&dev)
                .device_class("tv")
                .features(FEATURES | if self.wakes(&s.macs) { TURN_ON } else { 0 }),
            "off",
            json!({}),
        )?;
        self.tvs.insert(
            host.to_string(),
            Tv {
                host: host.to_string(),
                id: s.id.clone(),
                name: s.name.clone(),
                entity,
                link: None,
                macs: s.macs.clone(),
                power: String::new(),
                app: String::new(),
                volume: None,
                muted: false,
                inputs: vec![],
                apps: vec![],
                retry_at: 0,
            },
        );
        Ok(())
    }

    /// Open, register and follow the TV at `host`. Ok(false) while the TV asks the viewer.
    fn connect(&mut self, host: &str) -> Result<bool> {
        let key = self.saved.get(host).map(|s| s.key.clone()).filter(|k| !k.is_empty());
        if key.is_none() && self.asked.contains(host) {
            bail!("not allowed on the TV yet; call webos.pair to ask again");
        }
        let mut link = Link::open(host)?;
        match register(&mut link, key.as_deref()) {
            Ok(Reg::Registered(k)) => {
                self.setup(host, link, k)?;
                Ok(true)
            }
            Ok(Reg::Prompt) => {
                self.asked.insert(host.to_string());
                info!("the TV at {host} is asking whether to allow Runewatt: accept it with the TV's remote");
                self.pairing.insert(host.to_string(), (link, timers::now_ms() + PROMPT_MS));
                Ok(false)
            }
            Err(e) if key.is_some() => Err(e),
            Err(e) => {
                self.asked.insert(host.to_string());
                bail!("the TV at {host} refused Runewatt: {e}")
            }
        }
    }

    /// After registering: what the TV is, then its subscriptions.
    fn setup(&mut self, host: &str, mut link: Link, key: String) -> Result<()> {
        let sw = link.request("com.webos.service.update/getCurrentSWInformation", json!({})).unwrap_or_default();
        let sys = link.request("system/getSystemInfo", json!({})).unwrap_or_default();
        let conn = link.request("com.webos.service.connectionmanager/getinfo", json!({})).unwrap_or_default();
        let macs: Vec<String> = ["wiredInfo", "wifiInfo"]
            .iter()
            .filter_map(|k| conn[k]["macAddress"].as_str().and_then(norm_mac))
            .collect();
        let model = sys["modelName"].as_str().or(sw["model_name"].as_str()).unwrap_or("webOS TV").to_string();
        let id = macs
            .first()
            .map(|m| m.replace(':', ""))
            .or_else(|| sw["device_id"].as_str().and_then(norm_mac).map(|m| m.replace(':', "")))
            .unwrap_or_else(|| host.replace(['.', ':'], "-"));
        let old = self.saved.get(host).cloned().unwrap_or_default();
        let name = if old.name.is_empty() { format!("LG {model}") } else { old.name.clone() };
        let saved = Saved { key, id, name, model, macs };
        // A TV that moved: drop its old address.
        self.saved.retain(|h, s| h == host || s.id != saved.id);
        self.saved.insert(host.to_string(), saved.clone());
        self.save();
        self.add(host, &saved)?;

        let inputs: Vec<(String, String, String)> = link
            .request("tv/getExternalInputList", json!({}))
            .map(|p| {
                p["devices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|d| {
                        Some((
                            d["id"].as_str()?.into(),
                            d["label"].as_str()?.into(),
                            d["appId"].as_str().unwrap_or("").into(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let apps: Vec<(String, String)> = link
            .request("com.webos.applicationManager/listLaunchPoints", json!({}))
            .map(|p| {
                p["launchPoints"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| Some((a["id"].as_str()?.into(), a["title"].as_str()?.into())))
                    .collect()
            })
            .unwrap_or_default();
        // Older TVs have no power state: answering means on.
        let power = match link.subscribe("power", "com.webos.service.tvpower/power/getPowerState") {
            Ok(p) => p["state"].as_str().unwrap_or("Active").to_string(),
            Err(_) => "Active".into(),
        };
        let app = link.subscribe("app", "com.webos.applicationManager/getForegroundAppInfo")?;
        let vol = link.subscribe("volume", "audio/getVolume")?;
        let Some(tv) = self.tvs.get_mut(host) else { return Ok(()) };
        tv.macs = saved.macs.clone();
        tv.power = power;
        tv.app = app["appId"].as_str().unwrap_or("").to_string();
        let (v, m) = volume_of(&vol);
        tv.volume = v;
        tv.muted = m.unwrap_or(false);
        tv.inputs = inputs;
        tv.apps = apps;
        tv.link = Some(link);
        info!("connected to {} at {host}: {} inputs, {} apps", tv.name, tv.inputs.len(), tv.apps.len());
        self.drain(host)?;
        self.show(host)
    }

    /// Take in whatever the TV sent; a broken connection means it went off.
    fn drain(&mut self, host: &str) -> Result<()> {
        let Some(tv) = self.tvs.get_mut(host) else { return Ok(()) };
        while let Some(link) = tv.link.as_mut() {
            let next = match link.events.pop_front() {
                Some(v) => Ok(Some(v)),
                None => link.recv(Duration::ZERO),
            };
            match next {
                Ok(Some(v)) => tv.update(&v),
                Ok(None) => break,
                Err(e) => tv.lost(&e.to_string()),
            }
        }
        self.show(host)
    }

    fn try_connect(&mut self, host: &str) {
        match self.connect(host) {
            Ok(_) => {}
            Err(e) => {
                if let Some(tv) = self.tvs.get_mut(host) {
                    tv.retry_at = timers::now_ms() + RETRY_MS;
                    debug!("{} not reachable: {e}", tv.name);
                } else {
                    warn!("{e}");
                }
            }
        }
    }

    fn step_pairing(&mut self) {
        let hosts: Vec<String> = self.pairing.keys().cloned().collect();
        for host in hosts {
            let Some((mut link, deadline)) = self.pairing.remove(&host) else { continue };
            let reply = loop {
                match link.recv(Duration::ZERO) {
                    Ok(Some(v)) if v["id"] == "register_0" => break Ok(Some(v)),
                    Ok(Some(_)) => continue,
                    Ok(None) => break Ok(None),
                    Err(e) => break Err(e),
                }
            };
            match reply {
                Ok(Some(v)) if v["type"] == "registered" => {
                    let key = v["payload"]["client-key"].as_str().unwrap_or_default().to_string();
                    info!("the TV at {host} allowed Runewatt");
                    if let Err(e) = self.setup(&host, link, key) {
                        warn!("setting up the TV at {host}: {e}");
                    }
                }
                Ok(Some(v)) => warn!(
                    "the TV at {host} refused Runewatt ({}); call webos.pair to ask again",
                    v["error"].as_str().unwrap_or("denied")
                ),
                Ok(None) if timers::now_ms() < deadline => {
                    self.pairing.insert(host, (link, deadline));
                }
                Ok(None) => warn!("nobody answered the prompt on the TV at {host}; call webos.pair to ask again"),
                Err(e) => warn!("the TV at {host} hung up while asking: {e}"),
            }
        }
    }

    fn scan(&mut self) {
        let mut hosts: Vec<String> =
            self.cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        if self.cfg.discover {
            match search_ssdp(ST, Duration::from_secs(3)) {
                Ok(found) => hosts.extend(found.into_iter().map(|r| r.address)),
                Err(e) => warn!("looking for LG TVs: {e}"),
            }
        }
        for h in hosts {
            if self.tvs.get(&h).is_some_and(|t| t.link.is_some()) || self.pairing.contains_key(&h) {
                continue;
            }
            if self.saved.contains_key(&h) || !self.asked.contains(&h) {
                self.try_connect(&h);
            }
        }
    }

    fn tick(&mut self) -> Result<()> {
        self.step_pairing();
        let hosts: Vec<String> = self.tvs.keys().cloned().collect();
        let now = timers::now_ms();
        for h in hosts {
            let (linked, due) = match self.tvs.get(&h) {
                Some(t) => (t.link.is_some(), now >= t.retry_at),
                None => continue,
            };
            if linked {
                self.drain(&h)?;
            } else if due && !self.pairing.contains_key(&h) {
                self.try_connect(&h);
            }
        }
        Ok(())
    }

    fn by_entity(&self, eid: &str) -> Option<String> {
        self.tvs.iter().find(|(_, t)| t.entity.id == eid).map(|(h, _)| h.clone())
    }
}

impl Plugin for WebOs {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no TV addresses are set: turn discovery on or add an address");
        }
        if !cfg.mac.trim().is_empty() && norm_mac(&cfg.mac).is_none() {
            bail!("\"{}\" isn't a MAC address (like a8:23:fe:12:34:56)", cfg.mac.trim());
        }
        ServiceDef::new("webos", "pair")
            .description("Ask the TVs that weren't allowed yet again; accept the prompt on the TV.")
            .register()?;
        ServiceDef::new("webos", "button")
            .description(
                "Press a remote button: HOME, BACK, ENTER, UP, DOWN, LEFT, RIGHT, MENU, INFO, EXIT, RED, 1 ...",
            )
            .register()?;
        ServiceDef::new("webos", "notify").description("Show a short message on the TV.").register()?;
        ServiceDef::new("webos", "command")
            .description("Send any ssap:// request, like `system.launcher/launch` with a payload, and answer with the TV's reply.")
            .response(ResponseSupport::Optional)
            .register()?;
        let saved = load_saved();
        let mut me =
            WebOs { cfg, tvs: BTreeMap::new(), pairing: BTreeMap::new(), asked: BTreeSet::new(), saved: saved.clone() };
        for (host, s) in &saved {
            me.add(host, s)?;
            me.show(host)?;
        }
        me.scan();
        timers::every("tick", Duration::from_secs(1))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "tick" => self.tick(),
            "discover" => {
                self.scan();
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("webos", "pair") {
            self.asked.clear();
            self.scan();
            return Ok(None);
        }
        let mut answer = None;
        for eid in &call.entity_ids {
            let Some(host) = self.by_entity(eid) else { continue };
            if call.service == "turn_on" {
                let tv = &self.tvs[&host];
                if tv.on() {
                    continue;
                }
                let mac = self.wake_mac().filter(|_| self.wakes(&tv.macs)).ok_or_else(|| {
                    Error::invalid(
                        "turning the TV on needs its MAC address in the settings, and \"Turn on via Wi-Fi\" on the TV",
                    )
                })?;
                wake_on_lan(&mac)?;
                self.tvs.get_mut(&host).unwrap().retry_at = 0;
                continue;
            }
            let tv = self.tvs.get_mut(&host).unwrap();
            let r = |uri: &str, p: Value| (uri.to_string(), p);
            let (uri, payload) = match (call.domain.as_str(), call.service.as_str()) {
                ("webos", "button") => {
                    let b = call.str("button").ok_or_else(|| Error::invalid("button needs `button`"))?;
                    tv.buttons(&[&b.to_ascii_uppercase()])?;
                    continue;
                }
                ("webos", "notify") => {
                    let m = call.str("message").ok_or_else(|| Error::invalid("notify needs `message`"))?;
                    r("system.notifications/createToast", json!({ "message": m }))
                }
                ("webos", "command") => {
                    let c = call.str("command").ok_or_else(|| Error::invalid("command needs `command`"))?;
                    let c = c.strip_prefix("ssap://").unwrap_or(c);
                    r(c, call.data.get("payload").cloned().unwrap_or(json!({})))
                }
                (_, "turn_off") => {
                    tv.link()?.fire("system/turnOff")?;
                    tv.power = "Suspend".into();
                    continue;
                }
                (_, "media_play") => r("media.controls/play", json!({})),
                (_, "media_pause") => r("media.controls/pause", json!({})),
                (_, "media_stop") => r("media.controls/stop", json!({})),
                (_, "media_next_track") => r("tv/channelUp", json!({})),
                (_, "media_previous_track") => r("tv/channelDown", json!({})),
                (_, "volume_up") => r("audio/volumeUp", json!({})),
                (_, "volume_down") => r("audio/volumeDown", json!({})),
                (_, "volume_set") => {
                    let level = call
                        .data
                        .get("volume_level")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| Error::invalid("volume_set needs `volume_level` (0 to 1)"))?;
                    r("audio/setVolume", json!({ "volume": (level.clamp(0.0, 1.0) * 100.0).round() as u32 }))
                }
                (_, "volume_mute") => {
                    let mute = call
                        .data
                        .get("is_volume_muted")
                        .and_then(Value::as_bool)
                        .ok_or_else(|| Error::invalid("volume_mute needs `is_volume_muted`"))?;
                    r("audio/setMute", json!({ "mute": mute }))
                }
                (_, "select_source") => {
                    let want = call.str("source").ok_or_else(|| Error::invalid("select_source needs `source`"))?;
                    if let Some(i) = tv.inputs.iter().find(|i| i.1.eq_ignore_ascii_case(want)) {
                        r("tv/switchInput", json!({ "inputId": i.0 }))
                    } else if let Some(a) = tv.apps.iter().find(|a| a.1.eq_ignore_ascii_case(want)) {
                        r("system.launcher/launch", json!({ "id": a.0 }))
                    } else {
                        return Err(Error::invalid(format!("{} has no input or app \"{want}\"", tv.name)));
                    }
                }
                _ => return Err(call.unsupported()),
            };
            let reply = tv.link()?.request(&uri, payload);
            match reply {
                Ok(p) => answer = Some(p),
                Err(e) if e.to_string().starts_with(&uri) => return Err(e),
                Err(e) => {
                    tv.lost(&e.to_string());
                    self.show(&host)?;
                    return Err(e);
                }
            }
        }
        let hosts: Vec<String> = self.tvs.keys().cloned().collect();
        for h in hosts {
            self.drain(&h)?;
        }
        Ok(if call.is("webos", "command") { answer } else { None })
    }
}

export_plugin!(WebOs);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_tv_says() {
        assert_eq!(norm_mac("A8-23-FE-12-34-56").as_deref(), Some("a8:23:fe:12:34:56"));
        assert_eq!(norm_mac("a823fe123456").as_deref(), Some("a8:23:fe:12:34:56"));
        assert_eq!(norm_mac("a8:23:fe"), None);
        assert_eq!(volume_of(&json!({ "volumeStatus": { "volume": 12, "muteStatus": true } })), (Some(12), Some(true)));
        assert_eq!(volume_of(&json!({ "volume": 7, "muted": false })), (Some(7), Some(false)));
        assert_eq!(
            split_ws_url("wss://192.168.1.5:3001/resources/abc/netinput.pointer.sock"),
            Some((true, "192.168.1.5".into(), 3001, "/resources/abc/netinput.pointer.sock".into()))
        );
        assert_eq!(split_ws_url("ws://tv/x"), Some((false, "tv".into(), 3000, "/x".into())));
    }

    #[test]
    fn registers_signed_then_unsigned() {
        let signed = register_payload(Some("k1"), true);
        assert_eq!(signed["client-key"], "k1");
        assert_eq!(signed["manifest"]["signed"]["appId"], "com.lge.test");
        assert!(signed["manifest"]["signatures"][0]["signature"].as_str().unwrap().starts_with("eyJhbGdvcml0aG0i"));
        let plain = register_payload(None, false);
        assert!(plain.get("client-key").is_none());
        assert!(plain["manifest"].get("signed").is_none() && plain["manifest"].get("signatures").is_none());
        let perms: Vec<&str> =
            plain["manifest"]["permissions"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(perms.contains(&"READ_LGE_TV_INPUT_EVENTS") && perms.contains(&"CONTROL_AUDIO"));
        assert!(perms.windows(2).all(|w| w[0] < w[1]));
    }
}
