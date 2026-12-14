//! Samsung Tizen TVs, local control. Each TV is one media player that keeps its own pairing.
//!
//! State:   GET http://<tv>:8001/api/v2/  -> device.PowerState ("on" | "standby"), name, modelName,
//!          wifiMac, FrameTVSupport. No answer at all = off (deep standby) or unreachable.
//! Control: wss://<tv>:8002/api/v2/channels/samsung.remote.control?name=<b64 name>[&token=<t>]
//!          -> {"event":"ms.channel.connect","data":{"token":...}} once allowed on the TV
//!          -> {"event":"ms.channel.unauthorized"} if denied.
//!          keys: {"method":"ms.remote.control","params":{"Cmd":"Click","DataOfCmd":"KEY_VOLUP",...}}
//!          apps: ms.channel.emit ed.installedApp.get / ed.apps.launch
//! Power on: Wake-on-LAN (host-sent magic packet to the configured MAC).
//! Finding: SSDP urn:samsung.com:device:RemoteControlReceiver:1, and upnp:rootdevice answers from
//!          Samsung's UPnP stack (newer TVs, Frames included, answer only that), then the REST answer above.
//!
//! Every TV asks for its own "Allow" the first time Runewatt connects, so pairing, the token
//! and the reason a TV can't be used are kept per TV and published on its entity
//! (`connection`, `paired`, `connection_error`), with every TV's summary in `tvs` so a page
//! about one TV can say what the others are waiting for.

use runewatt_plugin_sdk::lan::{SsdpResponse, TcpConn, TlsExt, Trust, search_ssdp, tls, wake_on_lan};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::scan::{MatchedHost, matched_hosts};
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::util::base64_encode;
use runewatt_plugin_sdk::ws::{Message, WebSocket};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
mod art;

const NAME: &str = "Runewatt";
const IO: Duration = Duration::from_secs(5);
const PROMPT_WINDOW_MS: u64 = 60_000;
// PAUSE|VOLUME_MUTE|PREVIOUS|NEXT|TURN_OFF|VOLUME_STEP|SELECT_SOURCE|STOP|PLAY (+TURN_ON with a MAC)
const BASE_FEATURES: u32 = 1 | 8 | 16 | 32 | 256 | 1024 | 2048 | 4096 | 16384;
const TURN_ON: u32 = 128;
const INPUTS: &[(&str, &str)] =
    &[("TV", "KEY_TV"), ("HDMI1", "KEY_HDMI1"), ("HDMI2", "KEY_HDMI2"), ("HDMI3", "KEY_HDMI3"), ("HDMI4", "KEY_HDMI4")];
const ST: &str = "urn:samsung.com:device:RemoteControlReceiver:1";
/// Tizen TVs from about 2018 on (Frames included) don't answer `ST` at all, only the root-device
/// search, as `Samsung-Linux/4.1, UPnP/1.0, Samsung_UPnP_SDK/1.0`.
const ROOT_ST: &str = "upnp:rootdevice";
/// At most this many addresses are asked whether they're a TV, per search.
const MAX_CANDIDATES: usize = 32;
/// Looks for TVs this often, or every tick of the timer while a TV found before is missing.
const RESCAN_MS: u64 = 600_000;
const DISCOVER_TIMER: &str = "discover";
const REFUSED: &str = "allow it on the TV under Settings > General > External Device Manager > Device Connection Manager > Device List, then pair again";

/// Add the addresses in `answers` worth asking whether they're a TV to `hosts`, once each and at
/// most [`MAX_CANDIDATES`]. With `samsung_only`, only answers from Samsung's UPnP stack count (the
/// root-device search reaches every UPnP device on the network).
fn candidates(answers: Vec<SsdpResponse>, samsung_only: bool, hosts: &mut Vec<String>) {
    for a in answers {
        if samsung_only && !a.server.as_deref().is_some_and(|s| s.to_ascii_lowercase().contains("samsung")) {
            continue;
        }
        candidate(a.address, hosts);
    }
}

/// Add the hosts Runewatt's own network scan matched to this plugin (by maker, name or model:
/// TVs that answer no search, like some Frame TVs, are found this way) to `hosts`, like
/// [`candidates`].
fn matched_candidates(found: Vec<MatchedHost>, hosts: &mut Vec<String>) {
    for h in found {
        candidate(h.address, hosts);
    }
}

fn candidate(address: String, hosts: &mut Vec<String>) {
    if hosts.len() < MAX_CANDIDATES && !hosts.iter().any(|h| h.eq_ignore_ascii_case(&address)) {
        hosts.push(address);
    }
}

/// Most addresses [`Misses`] remembers.
const MAX_MISSES: usize = 64;

/// Samsung devices a scan found but couldn't add as a TV, by address: each is reported once at
/// info level, and the scans after it (every 2 minutes while a TV is missing) only in debug logs.
#[derive(Default)]
struct Misses(BTreeSet<String>);

impl Misses {
    /// `host` couldn't be added: true the first time (until it's added, or the list is full).
    fn first(&mut self, host: &str) -> bool {
        self.0.len() < MAX_MISSES && self.0.insert(host.to_ascii_lowercase())
    }

    /// `host` answered as a TV: a later miss is news again.
    fn clear(&mut self, host: &str) {
        self.0.remove(&host.to_ascii_lowercase());
    }
}

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    host: Option<String>,
    /// More TVs, by address.
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    frame_art: bool,
    #[serde(default)]
    mac: Option<String>,
    /// MAC addresses to wake TVs with; each goes to the TV that reports it.
    #[serde(default)]
    macs: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    10
}
fn yes() -> bool {
    true
}

/// A MAC address as `aa:bb:cc:dd:ee:ff`, whichever way it was written.
fn norm_mac(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-' | '.' | ' ')).collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let hex = hex.to_ascii_lowercase();
    Some((0..6).map(|i| &hex[i * 2..i * 2 + 2]).collect::<Vec<_>>().join(":"))
}

impl Cfg {
    /// The TV addresses entered in the settings, without blanks or repeats.
    fn hosts(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for h in self.host.iter().chain(&self.hosts).map(|h| h.trim()).filter(|h| !h.is_empty()) {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(h)) {
                out.push(h.to_string());
            }
        }
        out
    }
}

/// Polls the pairing sockets while a TV shows its prompt.
const PAIRING_TIMER: &str = "pairing";

/// What's kept about a TV between restarts (storage key `tvs`, by address).
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
struct Saved {
    /// The entity's unique id: fixed the first time the TV is seen.
    uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wifi_mac: Option<String>,
    /// FrameTVSupport, when the TV says (older models don't).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    art: Option<bool>,
    /// The token the TV handed out when someone pressed Allow on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    /// Found on the network rather than entered in the settings.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    found: bool,
}

impl Saved {
    fn name(&self) -> String {
        self.name.clone().unwrap_or_else(|| "Samsung TV".into())
    }

    /// Take in what the TV says about itself: (anything changed, the name changed).
    fn learn(&mut self, i: &Info) -> (bool, bool) {
        let before = self.clone();
        self.name = i.name.clone().or(self.name.take());
        self.model = i.model.clone().or(self.model.take());
        self.wifi_mac = i.wifi_mac.clone().or(self.wifi_mac.take());
        self.art = i.art.or(self.art);
        (before != *self, before.name != self.name)
    }
}

/// What `GET /api/v2/` says about a TV.
#[derive(Debug, Default, PartialEq)]
struct Info {
    power: String,
    name: Option<String>,
    model: Option<String>,
    wifi_mac: Option<String>,
    art: Option<bool>,
}

fn flag(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| match v.as_str()?.to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    })
}

fn parse_info(v: &Value) -> Info {
    let d = &v["device"];
    let text = |x: &Value| x.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    // The TV calls itself "[TV] Living Room"; the prefix says nothing here.
    let name = text(&d["name"])
        .or_else(|| text(&v["name"]))
        .map(|n| n.strip_prefix("[TV]").map(str::trim).unwrap_or(&n).to_string())
        .filter(|n| !n.is_empty());
    Info {
        // Pre-2019 models don't report PowerState; answering at all means on.
        power: d["PowerState"].as_str().unwrap_or("on").to_string(),
        name,
        model: text(&d["modelName"]),
        wifi_mac: text(&d["wifiMac"]),
        art: flag(&d["FrameTVSupport"]).or_else(|| {
            let support: Value = runewatt_plugin_sdk::serde_json::from_str(v["isSupport"].as_str()?).ok()?;
            flag(&support["FrameTVSupport"])
        }),
    }
}

fn info(host: &str) -> Result<Info> {
    let r = Request::get(format!("http://{host}:8001/api/v2/"))
        .timeout(Duration::from_secs(3))
        .send_lan(Trust::PublicRoots)?;
    if !r.ok() {
        bail!("TV answered HTTP {}", r.status);
    }
    Ok(parse_info(&r.json()?))
}

/// The TV's first message on a channel.
#[derive(Debug, PartialEq)]
enum Hello {
    /// Allowed; the token, if the TV handed one out.
    Connected(Option<String>),
    Refused,
}

fn on_hello(msg: &Message) -> Result<Option<Hello>> {
    let Message::Text(t) = msg else { return Ok(None) };
    let v: Value = runewatt_plugin_sdk::serde_json::from_str(t)?;
    Ok(match v["event"].as_str() {
        Some("ms.channel.connect") => {
            Some(Hello::Connected(v.pointer("/data/token").and_then(Value::as_str).map(String::from)))
        }
        Some("ms.channel.unauthorized") => Some(Hello::Refused),
        _ => None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Link {
    NotPaired,
    /// The TV is showing its Allow prompt now.
    Waiting,
    Paired,
    Refused,
}

/// The `connection` attribute: the one thing standing between the owner and this TV.
fn connection(link: Link, reachable: bool) -> &'static str {
    match link {
        Link::Waiting => "waiting",
        Link::Refused => "refused",
        _ if !reachable => "unreachable",
        Link::Paired => "paired",
        Link::NotPaired => "not_paired",
    }
}

/// The entity's unique id for a TV seen for the first time. The single `host` TV keeps the
/// id it had before multi-TV support (the MAC entered, else the one reported, else the address).
fn first_uid(legacy: bool, cfg_mac: Option<&str>, wifi_mac: Option<&str>, host: &str) -> String {
    if legacy {
        return cfg_mac.or(wifi_mac).unwrap_or(host).to_string();
    }
    wifi_mac.map(str::to_ascii_lowercase).unwrap_or_else(|| host.to_string())
}

/// `host`: the TV's address now, so Runewatt can make it one device with the same TV other
/// plugins found.
fn register(saved: &Saved, host: &str, wake: Option<&str>) -> Result<Entity> {
    let name = saved.name();
    let features = BASE_FEATURES | if wake.is_some() { TURN_ON } else { 0 };
    let dev = DeviceInfo::new(format!("samsung-tv:{}", saved.uid), &name)
        .manufacturer("Samsung")
        .model(saved.model.as_deref().unwrap_or("Samsung TV"))
        .address(host);
    Entity::register(
        EntityDescription::new("media_player", &saved.uid)
            .name(&name)
            .device_class("tv")
            .features(features)
            .device(&dev),
        "off",
        json!({}),
    )
}

enum Pairing {
    Idle,
    Waiting { ws: WebSocket, deadline: u64 },
}

struct Tv {
    host: String,
    saved: Saved,
    /// `saved` changed and wants writing.
    dirty: bool,
    /// Entered as the single `host`, whose entity predates multi-TV support.
    legacy: bool,
    art: art::Art,
    entity: Entity,
    apps: Vec<(String, String)>,
    pairing: Pairing,
    link: Link,
    reachable: bool,
    power: String,
    error: Option<String>,
}

impl Tv {
    fn name(&self) -> String {
        self.saved.name()
    }

    fn open(&self) -> Result<WebSocket> {
        let mut path = format!("/api/v2/channels/samsung.remote.control?name={}", base64_encode(NAME.as_bytes()));
        if let Some(t) = self.saved.token.as_deref().filter(|t| !t.is_empty()) {
            path.push_str(&format!("&token={t}"));
        }
        let conn = TcpConn::connect_tls(&self.host, 8002, tls(Trust::TrustOnFirstUse).no_hostname(), IO)?;
        WebSocket::handshake(conn, &format!("{}:8002", self.host), &path, IO)
    }

    fn not_paired(&self) -> String {
        format!(
            "{} isn't paired yet: press Pair on its Frame gallery page (or call samsung_tv.pair), then choose Allow on the TV's screen with its remote",
            self.name()
        )
    }

    /// Keep a token the TV handed out.
    fn keep(&mut self, token: Option<String>) {
        // TVs without token support connect with none; an empty token marks them allowed.
        let token = token.unwrap_or_default();
        if self.saved.token.as_deref() != Some(token.as_str()) && !(token.is_empty() && self.saved.token.is_some()) {
            self.saved.token = Some(token);
            self.dirty = true;
            info!("{} ({}) allowed Runewatt; token saved", self.name(), self.host);
        }
        self.link = Link::Paired;
        self.error = None;
    }

    fn refused(&mut self) -> String {
        self.link = Link::Refused;
        if self.saved.token.take().is_some() {
            self.dirty = true;
        }
        let e = format!("{} refused Runewatt; {REFUSED}", self.name());
        self.error = Some(e.clone());
        e
    }

    /// Open an authorized remote session (requires a prior pairing).
    fn session(&mut self) -> Result<WebSocket> {
        if self.saved.token.is_none() {
            bail!("{}", self.not_paired());
        }
        let mut ws = self.open()?;
        loop {
            let Some(m) = ws.recv(IO)? else {
                bail!(
                    "{} didn't answer the remote channel. If the TV is showing an Allow prompt for Runewatt, press Allow",
                    self.name()
                )
            };
            match on_hello(&m)? {
                Some(Hello::Connected(t)) => {
                    self.keep(t);
                    return Ok(ws);
                }
                Some(Hello::Refused) => {
                    let e = self.refused();
                    bail!("{e}")
                }
                None => continue,
            }
        }
    }

    fn keys(&mut self, keys: &[&str]) -> Result<()> {
        let mut ws = self.session()?;
        for k in keys {
            ws.send_text(&json!({ "method": "ms.remote.control", "params": { "Cmd": "Click", "DataOfCmd": k, "Option": "false", "TypeOfRemote": "SendRemoteKey" } }).to_string())?;
        }
        ws.close()
    }

    fn emit(&mut self, event: &str, data: Option<Value>) -> Result<WebSocket> {
        let ws = self.session()?;
        let mut params = json!({ "event": event, "to": "host" });
        if let Some(d) = data {
            params["data"] = d;
        }
        ws.send_text(&json!({ "method": "ms.channel.emit", "params": params }).to_string())?;
        Ok(ws)
    }

    fn load_apps(&mut self) -> Result<()> {
        let mut ws = self.emit("ed.installedApp.get", None)?;
        while let Some(m) = ws.recv(IO)? {
            let Message::Text(t) = m else { continue };
            let v: Value = runewatt_plugin_sdk::serde_json::from_str(&t)?;
            if v["event"] == "ed.installedApp.get" {
                self.apps = v
                    .pointer("/data/data")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|a| Some((a["name"].as_str()?.to_string(), a["appId"].as_str()?.to_string())))
                    .collect();
                break;
            }
        }
        ws.close()
    }

    fn connection(&self) -> &'static str {
        connection(self.link, self.reachable)
    }

    /// Not in the middle of a gallery job or a pairing.
    fn idle(&self) -> bool {
        !self.art.busy() && matches!(self.pairing, Pairing::Idle)
    }

    fn same_tv(&self, i: &Info) -> bool {
        let mac = |m: Option<&str>| m.and_then(norm_mac);
        mac(i.wifi_mac.as_deref()).is_some_and(|m| mac(self.saved.wifi_mac.as_deref()) == Some(m))
    }

    /// The TV turned up at another address (a new DHCP lease): follow it.
    fn move_to(&mut self, host: &str) {
        info!("{} moved from {} to {host}", self.name(), self.host);
        self.host = host.to_string();
        self.art = art::Art::new(format!("{}:{host}", art::TIMER));
        self.apps.clear();
        self.dirty = true;
    }

    /// The gallery page shows for TVs that may have art: Frame Art Mode is on and the TV
    /// hasn't said it isn't a Frame.
    fn frame_art(&self, cfg: &Cfg) -> bool {
        cfg.frame_art && self.saved.art != Some(false)
    }

    fn summary(&self, cfg: &Cfg) -> Value {
        json!({
            "entity_id": self.entity.id, "name": self.name(), "connection": self.connection(),
            "art_supported": self.saved.art, "frame_art": self.frame_art(cfg),
        })
    }

    fn publish(&mut self, cfg: &Cfg, tvs: &Value) -> Result<()> {
        let mut sources: Vec<String> = INPUTS.iter().map(|(n, _)| n.to_string()).collect();
        sources.extend(self.apps.iter().map(|(n, _)| n.clone()));
        let state = if self.power == "on" { "on" } else { "off" };
        let mut attrs = json!({
            "device_class": "tv", "source_list": sources, "power_state": self.power,
            "model": self.saved.model.as_deref().unwrap_or("Samsung TV"), "frame_art": self.frame_art(cfg),
            "tv_name": self.name(), "address": self.host, "connection": self.connection(),
            "paired": self.saved.token.is_some(), "art_supported": self.saved.art, "tvs": tvs,
        });
        if let Some(e) = &self.error {
            attrs["connection_error"] = json!(e);
        }
        if let Some(m) = &self.saved.wifi_mac {
            attrs["mac_address"] = json!(m);
        }
        self.entity.set(state, attrs)?;
        Ok(())
    }

    fn refresh(&mut self, wake: Option<&str>) -> Result<()> {
        match info(&self.host) {
            Ok(i) => {
                self.reachable = true;
                if self.error.as_deref().is_some_and(|e| e.starts_with("couldn't reach")) {
                    self.error = None;
                }
                self.power = i.power.clone();
                let (changed, renamed) = self.saved.learn(&i);
                self.dirty |= changed;
                if renamed {
                    self.entity = register(&self.saved, &self.host, wake)?;
                }
            }
            Err(e) => {
                debug!("{} isn't answering: {e}", self.host);
                self.reachable = false;
                self.power = "off".into();
            }
        }
        if self.power == "on"
            && self.apps.is_empty()
            && self.saved.token.is_some()
            && let Err(e) = self.load_apps()
        {
            debug!("couldn't list apps: {e}");
        }
        Ok(())
    }

    fn start_pairing(&mut self) -> Result<String> {
        let ask = format!("press Allow on {}'s screen with the TV remote to accept Runewatt", self.name());
        if matches!(self.pairing, Pairing::Waiting { .. }) {
            return Ok(ask);
        }
        let ws = match self.open() {
            Ok(ws) => ws,
            Err(e) => {
                self.reachable = false;
                let msg = format!("couldn't reach {} at {}: is it on? ({e})", self.name(), self.host);
                self.error = Some(msg.clone());
                bail!("{msg}")
            }
        };
        self.reachable = true;
        self.pairing = Pairing::Waiting { ws, deadline: timers::now_ms() + PROMPT_WINDOW_MS };
        self.link = Link::Waiting;
        self.error = None;
        Ok(ask)
    }

    /// Read the pairing socket once. True while still waiting.
    fn step_pairing(&mut self) -> bool {
        let Pairing::Waiting { mut ws, deadline } = std::mem::replace(&mut self.pairing, Pairing::Idle) else {
            return false;
        };
        // None: still waiting; Some(Err("")): nobody answered the prompt in time.
        let outcome = match ws.recv(Duration::from_millis(0)) {
            Ok(Some(m)) => match on_hello(&m) {
                Ok(Some(h)) => Some(Ok(h)),
                Ok(None) => None,
                Err(e) => Some(Err(e.to_string())),
            },
            Ok(None) if timers::now_ms() > deadline => Some(Err(String::new())),
            Ok(None) => None,
            Err(e) => Some(Err(e.to_string())),
        };
        let Some(outcome) = outcome else {
            self.pairing = Pairing::Waiting { ws, deadline };
            return true;
        };
        let _ = ws.close();
        let name = self.name();
        let unpaired = if self.saved.token.is_some() { Link::Paired } else { Link::NotPaired };
        match outcome {
            Ok(Hello::Connected(t)) => {
                self.keep(t);
                info!("paired with the Samsung TV {name} ({})", self.host);
            }
            Ok(Hello::Refused) => {
                self.refused();
                warn!("{name} denied Runewatt; {REFUSED}");
            }
            Err(e) if e.is_empty() => {
                self.link = unpaired;
                self.error = Some(format!("Nobody pressed Allow on {name} in time. Pair again and accept the prompt"));
                warn!("pairing timed out: nobody accepted the prompt on {name}");
            }
            Err(e) => {
                self.link = unpaired;
                self.error = Some(format!("Pairing with {name} failed: {e}"));
                warn!("pairing with {name} failed: {e}");
            }
        }
        false
    }

    fn handle(&mut self, call: &ServiceCall, wake: Option<&str>) -> Result<()> {
        match (call.domain.as_str(), call.service.as_str()) {
            ("samsung_tv", "send_key") => self.keys(&[call.str("key").ok_or("send_key needs key")?])?,
            ("samsung_tv", "launch_app") => {
                let id = call.str("app_id").ok_or("launch_app needs app_id")?;
                self.emit("ed.apps.launch", Some(json!({ "appId": id, "action_type": "DEEP_LINK" })))?.close()?;
            }
            ("media_player", "turn_on") => match wake {
                Some(mac) => wake_on_lan(mac)?,
                None => bail!(
                    "add the TV's MAC address{} under \"TV MAC addresses\" in the settings to turn it on",
                    self.saved.wifi_mac.as_ref().map(|m| format!(" ({m})")).unwrap_or_default()
                ),
            },
            ("media_player", "turn_off") if self.power == "on" => self.keys(&["KEY_POWER"])?,
            ("media_player", "turn_off") => {}
            ("media_player", "volume_up") => self.keys(&["KEY_VOLUP"])?,
            ("media_player", "volume_down") => self.keys(&["KEY_VOLDOWN"])?,
            ("media_player", "volume_mute") => self.keys(&["KEY_MUTE"])?,
            ("media_player", "media_play") => self.keys(&["KEY_PLAY"])?,
            ("media_player", "media_pause") => self.keys(&["KEY_PAUSE"])?,
            ("media_player", "media_stop") => self.keys(&["KEY_STOP"])?,
            ("media_player", "media_next_track") => self.keys(&["KEY_FF"])?,
            ("media_player", "media_previous_track") => self.keys(&["KEY_REWIND"])?,
            ("media_player", "select_source") => {
                let src = call.str("source").ok_or("select_source needs source")?;
                if let Some((_, key)) = INPUTS.iter().find(|(n, _)| n.eq_ignore_ascii_case(src)) {
                    self.keys(&[key])?;
                } else if let Some((_, id)) = self.apps.iter().find(|(n, _)| n.eq_ignore_ascii_case(src)).cloned() {
                    self.emit("ed.apps.launch", Some(json!({ "appId": id, "action_type": "DEEP_LINK" })))?.close()?;
                } else {
                    bail!("unknown source {src}");
                }
            }
            _ => return Err(call.unsupported()),
        }
        Ok(())
    }
}

struct Samsung {
    cfg: Cfg,
    tvs: Vec<Tv>,
    /// Saved TVs not in use now (taken off the settings, or found while discovery was on).
    rest: BTreeMap<String, Saved>,
    last_scan: Option<u64>,
    misses: Misses,
}

impl Samsung {
    /// The MAC address that wakes a TV: `mac` for the `host` TV, else the one in `mac` or
    /// `macs` that the TV reports as its own.
    fn wake(&self, legacy: bool, reported: Option<&str>) -> Option<String> {
        let entered = |m: &&String| !m.trim().is_empty();
        if legacy && let Some(m) = self.cfg.mac.iter().find(entered) {
            return Some(m.trim().to_string());
        }
        let want = norm_mac(reported?)?;
        self.cfg
            .mac
            .iter()
            .chain(&self.cfg.macs)
            .find(|m| norm_mac(m).as_ref() == Some(&want))
            .map(|m| m.trim().to_string())
    }

    fn wake_for(&self, i: usize) -> Option<String> {
        self.wake(self.tvs[i].legacy, self.tvs[i].saved.wifi_mac.as_deref())
    }

    /// Start keeping a TV: what was saved about it (by address, or by MAC address when it
    /// moved), else a new one. `probe`: its REST answer, when the caller has it.
    fn add(
        &mut self,
        host: &str,
        legacy: bool,
        legacy_token: Option<String>,
        found: bool,
        probe: Option<Info>,
    ) -> Result<usize> {
        let probe = probe.or_else(|| info(host).ok());
        let saved = self.rest.remove(host).or_else(|| {
            let i = probe.as_ref()?;
            let mac = norm_mac(i.wifi_mac.as_deref()?)?;
            let old = self.rest.iter().find(|(_, s)| s.wifi_mac.as_deref().and_then(norm_mac) == Some(mac.clone()))?;
            let old = old.0.clone();
            info!("{host} is the TV saved at {old}");
            self.rest.remove(&old)
        });
        let mut dirty = saved.is_none();
        let mut s = saved.unwrap_or_default();
        if s.found != found {
            s.found = found;
            dirty = true;
        }
        if let Some(i) = &probe {
            dirty |= s.learn(i).0;
        }
        if s.uid.is_empty() {
            s.uid = first_uid(legacy, self.cfg.mac.as_deref(), s.wifi_mac.as_deref(), host);
        }
        let migrated = s.token.is_none() && legacy_token.is_some();
        if migrated {
            s.token = legacy_token;
        }
        let entity = register(&s, host, self.wake(legacy, s.wifi_mac.as_deref()).as_deref())?;
        self.tvs.push(Tv {
            host: host.to_string(),
            link: if s.token.is_some() { Link::Paired } else { Link::NotPaired },
            saved: s,
            dirty: dirty || migrated,
            legacy,
            art: art::Art::new(format!("{}:{host}", art::TIMER)),
            entity,
            apps: vec![],
            pairing: Pairing::Idle,
            reachable: probe.is_some(),
            power: probe.map_or_else(|| "off".into(), |i| i.power),
            error: None,
        });
        Ok(self.tvs.len() - 1)
    }

    /// Look for TVs on the network. Returns the ones it added.
    fn scan(&mut self) -> Vec<usize> {
        if !self.cfg.discover {
            return vec![];
        }
        self.last_scan = Some(timers::now_ms());
        let mut hosts = vec![];
        for (st, samsung_only) in [(ST, false), (ROOT_ST, true)] {
            match search_ssdp(st, Duration::from_secs(3)) {
                Ok(answers) => candidates(answers, samsung_only, &mut hosts),
                Err(e) => debug!("looking for Samsung TVs ({st}): {e}"),
            }
        }
        // TVs that answer neither search, which Runewatt's own scan knows by maker or name.
        match matched_hosts() {
            Ok(found) => matched_candidates(found, &mut hosts),
            Err(e) => debug!("the Samsung devices Runewatt's network scan found: {e}"),
        }
        let mut added = vec![];
        for host in hosts {
            if self.tvs.iter().any(|t| t.host.eq_ignore_ascii_case(&host)) {
                continue;
            }
            let i = match info(&host) {
                Ok(i) => i,
                Err(e) => {
                    if self.misses.first(&host) {
                        info!("found a Samsung device at {host}, but couldn't add it as a TV: {e}");
                    } else {
                        debug!("{host} is still not a Samsung TV it can add: {e}");
                    }
                    continue;
                }
            };
            self.misses.clear(&host);
            // A TV entered by name, or one that moved to a new address.
            if let Some(t) = self.tvs.iter_mut().find(|t| t.same_tv(&i)) {
                if t.saved.found && !t.reachable && t.idle() {
                    t.move_to(&host);
                } else if !t.saved.found {
                    debug!("{host} is {}, already entered as {}", t.name(), t.host);
                }
                continue;
            }
            match self.add(&host, false, None, true, Some(i)) {
                Ok(n) => {
                    info!("found the Samsung TV {} at {host}", self.tvs[n].name());
                    added.push(n);
                }
                Err(e) if self.misses.first(&host) => warn!("couldn't add the TV at {host}: {e}"),
                Err(e) => debug!("still couldn't add the TV at {host}: {e}"),
            }
        }
        added
    }

    /// Time to look again: every so often, and sooner while a TV found before is missing.
    fn scan_due(&self) -> bool {
        let missing = self.tvs.iter().any(|t| t.saved.found && !t.reachable);
        missing || self.last_scan.is_none_or(|at| timers::now_ms().saturating_sub(at) >= RESCAN_MS)
    }

    fn publish(&mut self) -> Result<()> {
        let tvs = Value::from(self.tvs.iter().map(|t| t.summary(&self.cfg)).collect::<Vec<_>>());
        for tv in &mut self.tvs {
            tv.publish(&self.cfg, &tvs)?;
        }
        if self.tvs.iter().any(|t| t.dirty) {
            let mut all: BTreeMap<&str, &Saved> = self.rest.iter().map(|(h, s)| (h.as_str(), s)).collect();
            all.extend(self.tvs.iter().map(|t| (t.host.as_str(), &t.saved)));
            storage::set_json("tvs", &all)?;
            for tv in &mut self.tvs {
                tv.dirty = false;
            }
        }
        Ok(())
    }

    fn refresh(&mut self, index: usize) -> Result<()> {
        let wake = self.wake_for(index);
        self.tvs[index].refresh(wake.as_deref())
    }

    fn step_pairing(&mut self) -> Result<()> {
        let mut waiting = false;
        let mut paired = vec![];
        for (i, tv) in self.tvs.iter_mut().enumerate() {
            let was = tv.link;
            waiting |= tv.step_pairing();
            if was == Link::Waiting && tv.link == Link::Paired {
                paired.push(i);
            }
        }
        if !waiting {
            timers::cancel(PAIRING_TIMER)?;
        }
        for i in paired {
            self.refresh(i)?;
        }
        self.publish()
    }

    /// `samsung_tv.pair`: the TVs targeted, or with no target every TV not paired yet.
    fn pair(&mut self, targets: &[usize]) -> Result<Value> {
        let chosen: Vec<usize> = if targets.is_empty() {
            (0..self.tvs.len()).filter(|&i| self.tvs[i].link != Link::Paired).collect()
        } else {
            targets.to_vec()
        };
        if chosen.is_empty() {
            return Ok(json!({ "status": "every TV is paired already", "tvs": [] }));
        }
        let mut out = vec![];
        let mut errors = vec![];
        for &i in &chosen {
            let tv = &mut self.tvs[i];
            match tv.start_pairing() {
                Ok(s) => out.push(json!({ "entity_id": tv.entity.id, "name": tv.name(), "status": s })),
                Err(e) => {
                    out.push(json!({ "entity_id": tv.entity.id, "name": tv.name(), "error": e.to_string() }));
                    errors.push(e.to_string());
                }
            }
        }
        if self.tvs.iter().any(|t| t.link == Link::Waiting) {
            timers::every(PAIRING_TIMER, Duration::from_secs(1))?;
        }
        self.publish()?;
        if errors.len() == chosen.len() {
            bail!("{}", errors.join("; "));
        }
        let status = out.iter().filter_map(|o| o["status"].as_str()).collect::<Vec<_>>().join("; ");
        Ok(json!({ "status": status, "tvs": out }))
    }

    fn art_tick(&mut self, timer: &str) -> Result<()> {
        let Some(tv) = self.tvs.iter_mut().find(|t| t.art.timer() == timer) else {
            return timers::cancel(timer);
        };
        let token = tv.saved.token.clone();
        match tv.art.tick(&tv.host, token.as_deref())? {
            Some(Hello::Connected(t)) if t.is_some() => tv.keep(t),
            Some(Hello::Refused) => {
                tv.refused();
            }
            _ => return Ok(()),
        }
        self.publish()
    }
}

impl Plugin for Samsung {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let hosts = cfg.hosts();
        if hosts.is_empty() && !cfg.discover {
            bail!("enter a TV address in the settings, or turn on finding TVs on the network");
        }
        for m in cfg.mac.iter().chain(&cfg.macs).filter(|m| !m.trim().is_empty()) {
            if norm_mac(m).is_none() {
                bail!("\"{}\" isn't a MAC address (like 64:1c:ae:12:34:56)", m.trim());
            }
        }
        for (svc, desc) in [
            (
                "pair",
                "Ask a TV to allow Runewatt, then press Allow on that TV's screen. With no target, every TV not paired yet is asked.",
            ),
            ("send_key", "Send any remote key, e.g. {\"key\": \"KEY_HOME\"}."),
            ("launch_app", "Launch an app by id, e.g. {\"app_id\": \"3201907018807\"}."),
        ] {
            ServiceDef::new("samsung_tv", svc).description(desc).response(ResponseSupport::Optional).register()?;
        }
        if cfg.frame_art {
            for svc in ["art_request", "art_job", "art_upload_begin", "art_upload_chunk"] {
                ServiceDef::new("samsung_tv", svc)
                    .description("Frame gallery operation; target exactly one TV. Photos remain local.")
                    .schema(json!({"type":"object","properties":{"bytes":{"type":"string","writeOnly":true}}}))
                    .response(ResponseSupport::Only)
                    .register()?;
            }
        }
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(5)))?;
        timers::every(DISCOVER_TIMER, Duration::from_secs(120))?;
        let rest: BTreeMap<String, Saved> = storage::get_json("tvs")?.unwrap_or_default();
        // Before 0.2.4 the one TV's token was kept on its own.
        let legacy_token = storage::get_string("token")?;
        let legacy_host = cfg.host.as_deref().map(str::trim).map(String::from);
        let mut me = Samsung { cfg, tvs: vec![], rest, last_scan: None, misses: Misses::default() };
        for host in hosts {
            let legacy = legacy_host.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(&host));
            let token = if legacy { legacy_token.clone() } else { None };
            me.add(&host, legacy, token, false, None)?;
        }
        me.scan();
        // TVs found before that didn't answer this time: shown, and looked for again soon.
        if me.cfg.discover {
            let missing: Vec<String> = me.rest.iter().filter(|(_, s)| s.found).map(|(h, _)| h.clone()).collect();
            for host in missing {
                me.add(&host, false, None, true, None)?;
            }
        }
        for i in 0..me.tvs.len() {
            me.refresh(i)?;
        }
        me.publish()?;
        if legacy_token.is_some() {
            storage::delete("token")?;
        }
        for tv in me.tvs.iter().filter(|t| t.saved.token.is_none()) {
            warn!(
                "{} ({}) isn't paired yet: press Pair on its Frame gallery page or call samsung_tv.pair, then press Allow on the TV",
                tv.name(),
                tv.host
            );
        }
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer.starts_with(art::TIMER) {
            return self.art_tick(timer);
        }
        if timer == PAIRING_TIMER {
            return self.step_pairing();
        }
        if timer == DISCOVER_TIMER {
            if !self.scan_due() {
                return Ok(());
            }
            for i in self.scan() {
                self.refresh(i)?;
                if self.tvs[i].saved.token.is_none() {
                    warn!("{} isn't paired yet: {}", self.tvs[i].host, self.tvs[i].not_paired());
                }
            }
            return self.publish();
        }
        for i in 0..self.tvs.len() {
            if self.tvs[i].idle() {
                self.refresh(i)?;
            }
        }
        self.publish()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let targets: Vec<usize> =
            call.entity_ids.iter().filter_map(|e| self.tvs.iter().position(|t| &t.entity.id == e)).collect();
        if !call.entity_ids.is_empty() && targets.is_empty() {
            bail!("that isn't one of this plugin's TVs");
        }
        if call.domain == "samsung_tv" && call.service.starts_with("art_") {
            if !self.cfg.frame_art {
                bail!("Enable Frame Art Mode in this TV plugin's settings first")
            }
            let (&[i], 1) = (&targets[..], call.entity_ids.len()) else { bail!("Choose exactly one Frame TV") };
            let tv = &mut self.tvs[i];
            if tv.saved.art == Some(false) {
                bail!("{} isn't a Frame TV, so it has no Art Mode", tv.name())
            }
            if call.service == "art_request" {
                match tv.connection() {
                    "not_paired" => bail!("{}", tv.not_paired()),
                    "waiting" => bail!("{} is waiting for someone to press Allow on its screen", tv.name()),
                    "refused" => bail!("{} refused Runewatt; {REFUSED}", tv.name()),
                    _ => {}
                }
            }
            return tv.art.call(&call).map(Some);
        }
        if call.is("samsung_tv", "pair") {
            return self.pair(&targets).map(Some);
        }
        let targets = if call.entity_ids.is_empty() && self.tvs.len() == 1 { vec![0] } else { targets };
        if targets.is_empty() {
            bail!("choose which TV");
        }
        for i in targets {
            let wake = self.wake_for(i);
            let result = self.tvs[i].handle(&call, wake.as_deref());
            self.refresh(i)?;
            if let Err(e) = result {
                self.publish()?;
                return Err(e);
            }
        }
        self.publish()?;
        Ok(None)
    }
}

export_plugin!(Samsung);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_device_answers_count_only_from_samsung() {
        let answer = |address: &str, server: Option<&str>| SsdpResponse {
            address: address.into(),
            location: format!("http://{address}:9119/screen_sharing"),
            search_target: ROOT_ST.into(),
            usn: format!("uuid:{address}::upnp:rootdevice"),
            server: server.map(String::from),
            headers: vec![],
        };
        let mut hosts = vec![];
        candidates(
            vec![answer("192.168.0.17", Some("Samsung-Linux/4.1, UPnP/1.0, Samsung_UPnP_SDK/1.0"))],
            false,
            &mut hosts,
        );
        candidates(
            vec![
                answer("192.168.0.17", Some("Samsung-Linux/4.1, UPnP/1.0, Samsung_UPnP_SDK/1.0")),
                answer("192.168.0.169", Some("Samsung-Linux/4.1, UPnP/1.0, Samsung_UPnP_SDK/1.0")),
                answer("192.168.0.20", Some("Linux/5.10 UPnP/1.0 Sonos/80.1")),
                answer("192.168.0.21", None),
            ],
            true,
            &mut hosts,
        );
        assert_eq!(hosts, ["192.168.0.17", "192.168.0.169"]);
        let many = (0..40).map(|i| answer(&format!("10.0.0.{i}"), Some("Samsung"))).collect();
        candidates(many, true, &mut hosts);
        assert_eq!(hosts.len(), MAX_CANDIDATES);
    }

    #[test]
    fn devices_runewatts_scan_matched_are_candidates_too() {
        let matched = |address: &str| MatchedHost {
            address: address.into(),
            name: None,
            hostname: Some("Samsung.local".into()),
            maker: Some("Samsung Electronics Co.,Ltd".into()),
            model: None,
            via: "host".into(),
        };
        let mut hosts = vec!["192.168.0.17".to_string()];
        matched_candidates(vec![matched("192.168.0.17"), matched("192.168.0.169")], &mut hosts);
        assert_eq!(hosts, ["192.168.0.17", "192.168.0.169"]);
        matched_candidates((0..40).map(|i| matched(&format!("10.0.0.{i}"))).collect(), &mut hosts);
        assert_eq!(hosts.len(), MAX_CANDIDATES);
    }

    #[test]
    fn a_device_that_cant_be_added_is_reported_once() {
        let mut misses = Misses::default();
        assert!(misses.first("192.168.0.169"));
        assert!(!misses.first("192.168.0.169"));
        assert!(misses.first("192.168.0.170"));
        // Once it answers as a TV, a later miss is reported again.
        misses.clear("192.168.0.169");
        assert!(misses.first("192.168.0.169"));
        // Bounded: past the cap nothing more is reported at info level.
        for i in 0..MAX_MISSES {
            misses.first(&format!("10.0.0.{i}"));
        }
        assert!(!misses.first("10.1.0.1"));
    }

    #[test]
    fn reads_name_model_and_frame_support() {
        let v = json!({
            "device": { "FrameTVSupport": "true", "PowerState": "standby", "modelName": "QN65LS03TAFXZA",
                "name": "[TV] [Darnell] Living Room", "wifiMac": "44:5c:e9:40:55:be" },
            "name": "[TV] [Darnell] Living Room"
        });
        let i = parse_info(&v);
        assert_eq!(i.name.as_deref(), Some("[Darnell] Living Room"));
        assert_eq!(i.power, "standby");
        assert_eq!(i.model.as_deref(), Some("QN65LS03TAFXZA"));
        assert_eq!(i.art, Some(true));
        assert_eq!(i.wifi_mac.as_deref(), Some("44:5c:e9:40:55:be"));

        // Pre-2019 TVs: no PowerState (answering means on), support only in isSupport, or not at all.
        let old =
            parse_info(&json!({ "device": { "name": "Bedroom" }, "isSupport": "{\"FrameTVSupport\":\"false\"}" }));
        assert_eq!((old.power.as_str(), old.art, old.name.as_deref()), ("on", Some(false), Some("Bedroom")));
        assert_eq!(parse_info(&json!({ "device": { "name": "[TV]" } })).name, None);
        assert_eq!(parse_info(&json!({})).art, None);
    }

    #[test]
    fn learning_keeps_what_the_tv_stops_saying() {
        let mut s = Saved { uid: "u".into(), name: Some("Fireplace".into()), art: Some(true), ..Default::default() };
        assert_eq!(s.learn(&Info { power: "on".into(), ..Default::default() }), (false, false));
        assert_eq!(s.name(), "Fireplace");
        let renamed = Info { power: "on".into(), name: Some("Den".into()), ..Default::default() };
        assert_eq!(s.learn(&renamed), (true, true));
        assert_eq!(Saved::default().name(), "Samsung TV");
    }

    #[test]
    fn tells_why_a_tv_cant_be_used() {
        assert_eq!(connection(Link::Paired, true), "paired");
        assert_eq!(connection(Link::Paired, false), "unreachable");
        assert_eq!(connection(Link::NotPaired, true), "not_paired");
        assert_eq!(connection(Link::NotPaired, false), "unreachable");
        // Mid-pairing and refusals matter more than reachability: they say what to do on the TV.
        assert_eq!(connection(Link::Waiting, false), "waiting");
        assert_eq!(connection(Link::Refused, true), "refused");
    }

    #[test]
    fn hello_messages() {
        let text = |s: &str| Message::Text(s.into());
        assert_eq!(
            on_hello(&text(r#"{"event":"ms.channel.connect","data":{"token":"123"}}"#)).unwrap(),
            Some(Hello::Connected(Some("123".into())))
        );
        assert_eq!(
            on_hello(&text(r#"{"event":"ms.channel.connect","data":{}}"#)).unwrap(),
            Some(Hello::Connected(None))
        );
        assert_eq!(on_hello(&text(r#"{"event":"ms.channel.unauthorized"}"#)).unwrap(), Some(Hello::Refused));
        assert_eq!(on_hello(&text(r#"{"event":"ms.channel.ready"}"#)).unwrap(), None);
        assert!(on_hello(&text("not json")).is_err());
    }

    #[test]
    fn the_single_tv_keeps_its_entity() {
        assert_eq!(
            first_uid(true, Some("44:5C:E9:40:55:BE"), Some("44:5c:e9:40:55:be"), "10.0.0.2"),
            "44:5C:E9:40:55:BE"
        );
        assert_eq!(first_uid(true, None, Some("44:5C:E9:40:55:BE"), "10.0.0.2"), "44:5C:E9:40:55:BE");
        assert_eq!(first_uid(true, None, None, "10.0.0.2"), "10.0.0.2");
        assert_eq!(first_uid(false, Some("aa"), Some("5C:C1:D7:9B:22:66"), "10.0.0.3"), "5c:c1:d7:9b:22:66");
        assert_eq!(first_uid(false, None, None, "10.0.0.3"), "10.0.0.3");
    }

    #[test]
    fn addresses_without_blanks_or_repeats() {
        let cfg = |host: Option<&str>, hosts: &[&str]| Cfg {
            host: host.map(String::from),
            hosts: hosts.iter().map(|h| h.to_string()).collect(),
            frame_art: false,
            mac: None,
            macs: vec![],
            discover: true,
            poll_seconds: 10,
        };
        assert_eq!(cfg(Some(" 10.0.0.2 "), &[]).hosts(), ["10.0.0.2"]);
        assert!(cfg(Some("  "), &[" "]).hosts().is_empty());
        assert!(cfg(None, &[]).hosts().is_empty());
        assert_eq!(cfg(Some("TV.local"), &["10.0.0.3", "tv.local", "10.0.0.3"]).hosts(), ["TV.local", "10.0.0.3"]);
    }

    #[test]
    fn each_tv_wakes_with_its_own_mac() {
        assert_eq!(norm_mac("64-1C-AE-12-34-56").as_deref(), Some("64:1c:ae:12:34:56"));
        assert_eq!(norm_mac("641cae123456").as_deref(), Some("64:1c:ae:12:34:56"));
        assert_eq!(norm_mac("64:1c:ae:12:34"), None);
        assert_eq!(norm_mac("not a mac addr"), None);
        let me = Samsung {
            cfg: Cfg {
                host: Some("10.0.0.2".into()),
                hosts: vec![],
                frame_art: false,
                mac: Some(" 44:5C:E9:40:55:BE ".into()),
                macs: vec!["5C-C1-D7-9B-22-66".into(), " ".into()],
                discover: true,
                poll_seconds: 10,
            },
            tvs: vec![],
            rest: BTreeMap::new(),
            last_scan: None,
            misses: Misses::default(),
        };
        // The `host` TV keeps the MAC entered for it, whatever it reports.
        assert_eq!(me.wake(true, None).as_deref(), Some("44:5C:E9:40:55:BE"));
        // Others get the one they report, written as it was entered (the permission matches it).
        assert_eq!(me.wake(false, Some("5c:c1:d7:9b:22:66")).as_deref(), Some("5C-C1-D7-9B-22-66"));
        assert_eq!(me.wake(false, Some("44:5c:e9:40:55:be")).as_deref(), Some("44:5C:E9:40:55:BE"));
        assert_eq!(me.wake(false, Some("00:11:22:33:44:55")), None);
        assert_eq!(me.wake(false, None), None);
    }

    #[test]
    fn saved_tvs_round_trip_without_empty_fields() {
        let s = Saved { uid: "u".into(), token: Some("1".into()), ..Default::default() };
        let v = runewatt_plugin_sdk::serde_json::to_value(&s).unwrap();
        assert_eq!(v, json!({ "uid": "u", "token": "1" }));
        assert_eq!(runewatt_plugin_sdk::serde_json::from_value::<Saved>(v).unwrap(), s);
    }
}
