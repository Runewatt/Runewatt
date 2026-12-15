//! Apple TVs over the Companion protocol, the one Apple's own remote apps use: power, play,
//! pause and skip, volume steps, launching apps, and every button of the Siri Remote.
//!
//! Apple TVs announce themselves by mDNS (`_companion-link._tcp`, the model in `rpMd`) on a
//! port of their choosing. Pairing is pair-setup with a PIN: the Apple TV shows four digits,
//! the owner enters them, and both sides keep long-term Ed25519 keys (this plugin's in its
//! storage, never in logs). Every connection then starts with pair-verify, and everything
//! after it is encrypted (see [`link`]). On a connection the plugin introduces itself
//! (`_systemInfo`), opens a remote session (`_sessionStart`, `TVRCSessionStart`), asks for
//! the events it wants (`_iMC` for what the media controls can do, `SystemStatus` and
//! `TVSystemStatus` for power) and reads the launchable apps.
//!
//! What the Apple TV plays (title, artwork, position) is not sent over Companion; it needs
//! AirPlay's remote control channel, which this plugin does not speak.
//!
//! The host allows a plugin eight connections at once: seven Apple TVs stay connected and
//! one connection is kept for pairing. Any more Apple TVs are reached when a command is sent.

mod hap;
mod link;
mod opack;

use link::{Fail, Keys, Link, Started, clip};
use opack::Op;
use runewatt_plugin_sdk::lan::browse_mdns;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::setup;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::collections::{BTreeMap, BTreeSet};

const MDNS: &str = "_companion-link._tcp.local.";
const CONNECT: Duration = Duration::from_secs(5);
/// How long an answer may take.
const ANSWER: Duration = Duration::from_secs(5);
/// How long a pairing step may take: the Apple TV does slow arithmetic for some.
const PAIR_ANSWER: Duration = Duration::from_secs(15);
/// How long a started pairing waits for its PIN.
const PAIRING_MS: u64 = 5 * 60_000;
/// How often a connection is checked with a request.
const CHECK_MS: u64 = 30_000;
/// How often the list of apps is read again.
const APPS_MS: u64 = 30 * 60_000;
const RETRY_MIN_MS: u64 = 5_000;
const RETRY_MAX_MS: u64 = 300_000;
/// Apple TVs kept connected; the host allows eight connections and one is kept for pairing.
const LIVE: usize = 7;
const CONNECTIONS: usize = 8;
/// Most apps kept from the Apple TV's list.
const MAX_APPS: usize = 300;
/// The pause before each command after the first, and any hold, may add up to this much.
const MAX_PAUSES: f64 = 6.0;

/// Media player features: pause, previous, next, turn on, turn off, volume step, select
/// source and play. Volume set (4) is added while the Apple TV says it takes a level.
const FEATURES: u32 = 1 | 16 | 32 | 128 | 256 | 1024 | 2048 | 16384;
const VOLUME_SET: u32 = 4;

/// `_mcF` bits: what the media controls can do now.
const MC_PLAY: i64 = 0x1;
const MC_PAUSE: i64 = 0x2;
const MC_VOLUME: i64 = 0x100;

/// HID buttons, by the names `send_command` takes.
const BUTTONS: &[(&str, i64)] = &[
    ("up", 1),
    ("down", 2),
    ("left", 3),
    ("right", 4),
    ("menu", 5),
    ("back", 5),
    ("select", 6),
    ("ok", 6),
    ("enter", 6),
    ("center", 6),
    ("home", 7),
    ("volume_up", 8),
    ("volume_down", 9),
    ("siri", 10),
    ("screensaver", 11),
    ("sleep", 12),
    ("wake", 13),
    ("play_pause", 14),
    ("channel_up", 15),
    ("channel_down", 16),
    ("guide", 17),
    ("page_up", 18),
    ("page_down", 19),
];
const HID_SLEEP: i64 = 12;
const HID_WAKE: i64 = 13;
const HID_PLAY_PAUSE: i64 = 14;
const HID_VOLUME_UP: i64 = 8;
const HID_VOLUME_DOWN: i64 = 9;

/// Media control commands (`_mcc`), by the names `send_command` takes.
const MEDIA: &[(&str, i64)] = &[("play", 1), ("pause", 2), ("next", 3), ("previous", 4)];
const MCC_GET_VOLUME: i64 = 5;
const MCC_SET_VOLUME: i64 = 6;
const MCC_SKIP: i64 = 7;
const SKIP_SECONDS: f64 = 10.0;

#[derive(Deserialize, Default)]
struct Cfg {
    #[serde(default)]
    pair_device: String,
    #[serde(default)]
    pin: String,
}

impl Cfg {
    /// The PIN, when it is four digits.
    fn pin(&self) -> Option<&str> {
        let p = self.pin.trim();
        (p.len() == 4 && p.bytes().all(|b| b.is_ascii_digit())).then_some(p)
    }
}

/// An Apple TV found by mDNS.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    pub model: String,
    pub host: String,
    pub port: u16,
}

impl Found {
    /// From an mDNS answer; None for anything that isn't an Apple TV (phones, Macs, HomePods
    /// announce the same service).
    pub fn from_mdns(instance: &str, txt: &[(String, String)], addresses: &[String], port: u16) -> Option<Found> {
        let model = txt.iter().find(|(k, _)| k.eq_ignore_ascii_case("rpMd")).map(|(_, v)| clip(v.trim(), 32))?;
        if !model.starts_with("AppleTV") || port == 0 {
            return None;
        }
        let host = addresses.iter().find(|a| !a.contains(':')).or(addresses.first())?.clone();
        let name = clip(instance.trim(), 64);
        if name.is_empty() {
            return None;
        }
        Some(Found { name, model, host, port })
    }
}

/// The model's name, from its identifier.
pub fn model_name(model: &str) -> &'static str {
    match model {
        "AppleTV5,3" => "Apple TV HD",
        "AppleTV6,2" => "Apple TV 4K",
        "AppleTV11,1" => "Apple TV 4K (2nd generation)",
        "AppleTV14,1" => "Apple TV 4K (3rd generation)",
        _ => "Apple TV",
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// One pairing, as kept in storage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Record {
    /// The Apple TV's pairing identifier, in hex.
    id: String,
    /// Its long-term public key, in hex.
    ltpk: String,
    /// This controller's long-term secret key for it, in hex.
    ltsk: String,
    client_id: String,
    name: String,
    #[serde(default)]
    model: String,
}

impl Record {
    fn new(k: &Keys, name: &str, model: &str) -> Record {
        Record {
            id: hex(&k.atv_id),
            ltpk: hex(&k.atv_ltpk),
            ltsk: hex(&k.ltsk),
            client_id: k.client_id.clone(),
            name: name.into(),
            model: model.into(),
        }
    }

    fn keys(&self) -> Option<Keys> {
        Some(Keys {
            atv_id: unhex(&self.id).filter(|i| !i.is_empty())?,
            atv_ltpk: unhex(&self.ltpk)?.try_into().ok()?,
            ltsk: unhex(&self.ltsk)?.try_into().ok()?,
            client_id: self.client_id.clone(),
        })
    }

    /// A short stable key for the entities: survives renaming the Apple TV.
    fn key(&self) -> String {
        hex(&Sha512::digest(self.id.as_bytes())[..6])
    }
}

/// Who this controller says it is in `_systemInfo`: random, made once and kept.
#[derive(Clone, Serialize, Deserialize)]
struct Identity {
    rp_id: String,
    device_id: String,
}

impl Identity {
    fn load() -> Result<Identity> {
        if let Ok(Some(i)) = storage::get_json::<Identity>("identity") {
            return Ok(i);
        }
        let r = hap::random::<12>()?;
        let mac: Vec<String> = r[6..11].iter().map(|b| format!("{b:02X}")).collect();
        let i = Identity { rp_id: hex(&r[..6]), device_id: format!("FF:{}", mac.join(":")) };
        storage::set_json("identity", &i)?;
        Ok(i)
    }
}

/// An error's text without the host's prefix.
fn describe(e: &Error) -> String {
    if let Some(r) = e.setup_reason() {
        return r.to_string();
    }
    let s = e.to_string();
    for p in ["unavailable: ", "invalid: ", "timed out: ", "not found: ", "limit exceeded: ", "permission denied: "] {
        if let Some(rest) = s.strip_prefix(p) {
            return rest.to_string();
        }
    }
    s
}

impl From<Fail> for Error {
    fn from(f: Fail) -> Error {
        match f {
            Fail::Refused(e) | Fail::Broken(e) => e,
        }
    }
}

/// A request's content, or None when the Apple TV refused it (it doesn't know it).
fn unless_refused(r: Result<Op, Fail>) -> Result<Option<Op>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Fail::Refused(e)) => {
            debug!("{}", describe(&e));
            Ok(None)
        }
        Err(Fail::Broken(e)) => Err(e),
    }
}

/// The media player's state from the power state and the media control flags.
pub fn shown(power: Option<bool>, flags: Option<i64>) -> &'static str {
    match (power, flags) {
        (Some(false), _) => "off",
        (_, Some(f)) if f & MC_PAUSE != 0 => "playing",
        (_, Some(f)) if f & MC_PLAY != 0 => "paused",
        (Some(true), _) => "idle",
        _ => "on",
    }
}

/// The apps in a `FetchLaunchableApplicationsEvent` answer: (bundle id, name), by name.
pub fn apps(content: &Op) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = content
        .as_dict()
        .unwrap_or_default()
        .iter()
        .filter_map(|(k, v)| {
            let id = clip(k.as_str()?, 200);
            let name = clip(v.as_str()?.trim(), 64);
            (!id.is_empty() && !name.is_empty()).then_some((id, name))
        })
        .take(MAX_APPS)
        .collect();
    out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.0.cmp(&b.0)));
    out
}

/// A `send_command` name in the form the tables use.
fn command_name(s: &str) -> String {
    s.trim().to_ascii_lowercase().replace(['-', ' '], "_")
}

/// The setup status from the paired Apple TVs (name, why it isn't answering), how many
/// answer, and the ones found but not paired, as (state, message).
pub fn connection(
    paired: &[(String, Option<String>)],
    reachable: usize,
    unpaired: &[String],
) -> (&'static str, String) {
    if paired.is_empty() {
        let msg = match unpaired {
            [] => "No Apple TV found yet. Check that it is on and on the same network as Runewatt, then choose \
                   Test connection. Apple TVs are found by mDNS, so one on another subnet or VLAN needs mDNS \
                   forwarded to Runewatt's network."
                .to_string(),
            [one] => format!("Found the Apple TV \"{one}\". Choose Start pairing; it then shows a 4-digit PIN."),
            many => format!(
                "Found Apple TVs: {}. Pick one under Apple TV to pair in Settings and save, then choose Start \
                 pairing; it then shows a 4-digit PIN.",
                many.join(", ")
            ),
        };
        return ("needs_setup", msg);
    }
    let trouble: Vec<&(String, Option<String>)> = paired.iter().filter(|(_, t)| t.is_some()).collect();
    let first = trouble.first().map(|(n, why)| format!("{n}: {}.", why.as_deref().unwrap_or(""))).unwrap_or_default();
    let mut msg = if reachable == 0 {
        let s = if paired.len() == 1 { "The Apple TV isn't" } else { "None of the Apple TVs is" };
        format!("{s} answering. {first}").trim().to_string()
    } else {
        let s = if paired.len() == 1 { "" } else { "s" };
        let mut m = format!("Connected to {reachable} of {} Apple TV{s}.", paired.len());
        if !trouble.is_empty() {
            let names: Vec<&str> = trouble.iter().map(|(n, _)| n.as_str()).collect();
            m += &format!(" Not answering: {}. {first}", names.join(", "));
        }
        m.trim().to_string()
    };
    if !unpaired.is_empty() {
        msg += &format!(
            " Not paired yet: {}. To add one, pick it under Apple TV to pair in Settings, save and choose Start pairing.",
            unpaired.join(", ")
        );
    }
    (if reachable == 0 { "unavailable" } else { "connected" }, msg)
}

/// A pairing waiting for its PIN, on its own connection.
struct Pairing {
    found: Found,
    link: Link,
    started: Started,
    expires_at: u64,
    /// The PIN in the settings when it started: saving the same one again doesn't finish.
    pin_at_start: String,
}

struct Tv {
    rec: Record,
    keys: Keys,
    found: Option<Found>,
    media: Entity,
    remote: Entity,
    link: Option<Link>,
    /// Awake (true) or asleep (false), when known.
    power: Option<bool>,
    /// The latest `_mcF`.
    flags: Option<i64>,
    volume: Option<f64>,
    want_volume: bool,
    apps: Vec<(String, String)>,
    apps_at: u64,
    checked_at: u64,
    /// The session id for `_sessionStop`.
    sid: u64,
    retry_at: u64,
    backoff: u64,
    /// Why it can't be reached, while it can't.
    trouble: Option<String>,
    /// Has answered since the plugin started.
    answered: bool,
}

impl Tv {
    fn new(rec: Record, keys: Keys) -> Result<Tv> {
        let key = rec.key();
        let dev =
            DeviceInfo::new(format!("apple_tv:{key}"), &rec.name).manufacturer("Apple").model(model_name(&rec.model));
        let media = Entity::register(
            EntityDescription::new("media_player", format!("atv-{key}"))
                .name(&rec.name)
                .device(&dev)
                .device_class("tv")
                .features(FEATURES),
            "unknown",
            json!({}),
        )?;
        let remote = Entity::register(
            EntityDescription::new("remote", format!("atv-{key}-remote")).name(&rec.name).device(&dev),
            "unknown",
            json!({}),
        )?;
        Ok(Tv {
            rec,
            keys,
            found: None,
            media,
            remote,
            link: None,
            power: None,
            flags: None,
            volume: None,
            want_volume: false,
            apps: vec![],
            apps_at: 0,
            checked_at: 0,
            sid: 0,
            retry_at: 0,
            backoff: 0,
            trouble: None,
            answered: false,
        })
    }

    fn name(&self) -> &str {
        &self.rec.name
    }

    fn show(&mut self) -> Result<()> {
        if self.trouble.is_some() {
            self.media.unavailable()?;
            self.remote.unavailable()?;
            return Ok(());
        }
        if !self.answered {
            return Ok(());
        }
        let mut features = FEATURES;
        if self.flags.is_some_and(|f| f & MC_VOLUME != 0) {
            features |= VOLUME_SET;
        }
        let names: Vec<&str> = self.apps.iter().map(|(_, n)| n.as_str()).collect();
        let mut attrs = json!({ "source_list": names, "supported_features": features });
        if let Some(v) = self.volume {
            attrs["volume_level"] = json!(v);
        }
        self.media.set(shown(self.power, self.flags), attrs)?;
        let on = if self.power == Some(false) { "off" } else { "on" };
        self.remote.set(on, json!({}))?;
        Ok(())
    }

    fn on_event(&mut self, name: &str, c: &Op) {
        match name {
            "_iMC" => {
                if let Some(f) = c.get("_mcF").and_then(Op::as_i64).filter(|f| *f >= 0) {
                    self.flags = Some(f);
                    if f & MC_VOLUME != 0 {
                        self.want_volume = true;
                    } else {
                        self.volume = None;
                    }
                }
            }
            "SystemStatus" | "TVSystemStatus" => {
                if let Some(s) = c.get("state").and_then(Op::as_i64) {
                    self.set_power(s);
                }
            }
            _ => {}
        }
    }

    /// From a system status: 1 asleep, 2 screensaver, 3 awake, 4 idle.
    fn set_power(&mut self, state: i64) {
        match state {
            1 => self.power = Some(false),
            2..=4 => self.power = Some(true),
            _ => {}
        }
    }

    fn events(&mut self) {
        let Some(link) = self.link.as_mut() else { return };
        let events: Vec<(String, Op)> = link.events.drain(..).collect();
        for (name, c) in events {
            self.on_event(&name, &c);
        }
    }

    fn ask(&mut self, name: &str, content: Op) -> Result<Op, Fail> {
        let who = self.rec.name.clone();
        let link =
            self.link.as_mut().ok_or_else(|| Fail::Broken(Error::unavailable(format!("not connected to {who}"))))?;
        let r = link.request(name, content, ANSWER);
        self.events();
        r
    }

    /// [`Self::ask`], dropping the connection when it broke.
    fn request(&mut self, name: &str, content: Op) -> Result<Op> {
        match self.ask(name, content) {
            Ok(v) => Ok(v),
            Err(Fail::Refused(e)) => Err(e),
            Err(Fail::Broken(e)) => {
                self.lost(&describe(&e));
                Err(e)
            }
        }
    }

    /// A HID button: pressed (down then up), or only `up` as power buttons are sent.
    fn button(&mut self, code: i64, down: bool) -> Result<()> {
        if down {
            self.request("_hidC", Op::dict(vec![("_hBtS", Op::Int(1)), ("_hidC", Op::Int(code))]))?;
        }
        self.request("_hidC", Op::dict(vec![("_hBtS", Op::Int(2)), ("_hidC", Op::Int(code))]))?;
        Ok(())
    }

    fn hold(&mut self, code: i64, secs: f64) -> Result<()> {
        self.request("_hidC", Op::dict(vec![("_hBtS", Op::Int(1)), ("_hidC", Op::Int(code))]))?;
        std::thread::sleep(Duration::from_secs_f64(secs));
        self.request("_hidC", Op::dict(vec![("_hBtS", Op::Int(2)), ("_hidC", Op::Int(code))]))?;
        Ok(())
    }

    fn media_control(&mut self, command: i64, extra: Vec<(&str, Op)>) -> Result<Op> {
        let mut items = vec![("_mcc", Op::Int(command))];
        items.extend(extra);
        self.request("_mcc", Op::dict(items))
    }

    fn fetch_apps(&mut self) -> Result<()> {
        self.apps_at = timers::now_ms();
        if let Some(c) = unless_refused(self.ask("FetchLaunchableApplicationsEvent", Op::dict(vec![])))? {
            self.apps = apps(&c);
        }
        Ok(())
    }

    fn fetch_volume(&mut self) -> Result<()> {
        self.want_volume = false;
        let r = self.ask("_mcc", Op::dict(vec![("_mcc", Op::Int(MCC_GET_VOLUME))]));
        if let Some(c) = unless_refused(r)?
            && let Some(v) = c.get("_vol").and_then(Op::as_f64).filter(|v| v.is_finite())
        {
            self.volume = Some(v.clamp(0.0, 1.0));
        }
        Ok(())
    }

    /// Open a connection, pair-verify, start a remote session and read the state.
    fn connect(&mut self, me: &Identity) -> Result<()> {
        let f = self.found.clone().ok_or_else(|| Error::unavailable("not found on the network"))?;
        let mut link = Link::open(&f.host, f.port, CONNECT)?;
        link.verify(&[&self.keys], PAIR_ANSWER)?;
        self.link = Some(link);
        self.power = None;
        self.flags = None;
        self.volume = None;
        let info = Op::dict(vec![
            ("_bf", Op::Int(0)),
            ("_cf", Op::Int(512)),
            ("_clFl", Op::Int(128)),
            ("_i", me.rp_id.as_str().into()),
            ("_idsID", self.keys.client_id.as_str().into()),
            ("_pubID", me.device_id.as_str().into()),
            ("_sf", Op::Int(256)),
            ("_sv", "170.18".into()),
            // A phone model: the Apple TV treats the controller as a remote app on a phone.
            ("model", "iPhone10,6".into()),
            ("name", link::CONTROLLER_NAME.into()),
        ]);
        self.ask("_systemInfo", info)?;
        let touch = Op::dict(vec![("_height", Op::Float(1000.0)), ("_tFl", Op::Int(0)), ("_width", Op::Float(1000.0))]);
        unless_refused(self.ask("_touchStart", touch))?;
        let local = u32::from_le_bytes(hap::random::<4>()?);
        let start = Op::dict(vec![("_srvT", "com.apple.tvremoteservices".into()), ("_sid", Op::Int(i64::from(local)))]);
        let c = self.ask("_sessionStart", start)?;
        let remote = c.get("_sid").and_then(Op::as_i64).and_then(|s| u32::try_from(s).ok()).unwrap_or(0);
        self.sid = (u64::from(remote) << 32) | u64::from(local);
        unless_refused(self.ask("TVRCSessionStart", Op::dict(vec![("ProtocolVersionKey", "1.2".into())])))?;
        if let Some(link) = self.link.as_mut() {
            for event in ["_iMC", "SystemStatus", "TVSystemStatus"] {
                link.event("_interest", Op::dict(vec![("_regEvents", Op::Array(vec![event.into()]))]))?;
            }
        }
        self.checked_at = timers::now_ms();
        if let Some(c) = unless_refused(self.ask("FetchAttentionState", Op::dict(vec![])))?
            && let Some(s) = c.get("state").and_then(Op::as_i64)
        {
            self.set_power(s);
        }
        self.fetch_apps()?;
        if self.want_volume {
            self.fetch_volume()?;
        }
        Ok(())
    }

    /// Say goodbye; the connection closes when dropped.
    fn close(&mut self) {
        if let Some(mut l) = self.link.take() {
            for event in ["_iMC", "SystemStatus", "TVSystemStatus"] {
                let _ = l.event("_interest", Op::dict(vec![("_deregEvents", Op::Array(vec![event.into()]))]));
            }
            let stop =
                Op::dict(vec![("_srvT", "com.apple.tvremoteservices".into()), ("_sid", Op::Int(self.sid as i64))]);
            let _ = l.tell("_sessionStop", stop);
        }
    }

    /// The connection broke: try again at the next tick.
    fn lost(&mut self, why: &str) {
        if self.link.take().is_some() {
            debug!("lost the connection to {}: {why}", self.rec.name);
        }
        self.retry_at = 0;
    }

    fn reached(&mut self) -> Result<()> {
        if self.trouble.take().is_some() {
            info!("reaching {} again", self.rec.name);
        }
        self.backoff = 0;
        self.answered = true;
        self.show()
    }

    fn failed(&mut self, e: &Error) {
        self.close();
        self.backoff = (self.backoff * 2).clamp(RETRY_MIN_MS, RETRY_MAX_MS);
        self.retry_at = timers::now_ms() + self.backoff;
        let why = describe(e);
        if self.trouble.is_none() {
            match &self.found {
                Some(f) => warn!("can't reach {} at {}:{}: {why}", self.rec.name, f.host, f.port),
                None => warn!("can't reach {}: {why}", self.rec.name),
            }
        }
        self.trouble = Some(why);
        let _ = self.show();
    }

    /// Take in what the Apple TV sent, and check the connection now and then.
    fn pump(&mut self) -> Result<()> {
        let Some(link) = self.link.as_mut() else { return Ok(()) };
        link.pump()?;
        self.events();
        let now = timers::now_ms();
        if now.saturating_sub(self.checked_at) >= CHECK_MS {
            self.checked_at = now;
            // Newer Apple TVs refuse this one; a refusal shows the connection works too.
            if let Some(c) = unless_refused(self.ask("FetchAttentionState", Op::dict(vec![])))?
                && let Some(s) = c.get("state").and_then(Op::as_i64)
            {
                self.set_power(s);
            }
        }
        if self.want_volume {
            self.fetch_volume()?;
        }
        if now.saturating_sub(self.apps_at) >= APPS_MS {
            self.fetch_apps()?;
        }
        self.show()
    }

    fn launch(&mut self, source: &str) -> Result<()> {
        let pick = |apps: &[(String, String)]| {
            apps.iter()
                .find(|(id, n)| n.eq_ignore_ascii_case(source) || id.eq_ignore_ascii_case(source))
                .map(|(id, _)| id.clone())
        };
        let id = match pick(&self.apps) {
            Some(id) => id,
            None => {
                self.fetch_apps()?;
                pick(&self.apps).ok_or_else(|| {
                    Error::invalid(format!("{} has no app called {}", self.rec.name, clip(source, 64)))
                })?
            }
        };
        self.request("_launchApp", Op::dict(vec![("_bundleID", id.into())]))?;
        Ok(())
    }

    fn media_call(&mut self, call: &ServiceCall) -> Result<()> {
        match call.service.as_str() {
            "turn_on" => {
                self.button(HID_WAKE, false)?;
                self.power = Some(true);
            }
            "turn_off" => {
                self.button(HID_SLEEP, false)?;
                self.power = Some(false);
            }
            "toggle" => {
                let off = self.power == Some(false);
                self.button(if off { HID_WAKE } else { HID_SLEEP }, false)?;
                self.power = Some(off);
            }
            "media_play" => drop(self.media_control(1, vec![])?),
            "media_pause" => drop(self.media_control(2, vec![])?),
            "media_next_track" => drop(self.media_control(3, vec![])?),
            "media_previous_track" => drop(self.media_control(4, vec![])?),
            "media_play_pause" => self.button(HID_PLAY_PAUSE, true)?,
            "volume_up" | "volume_down" => {
                self.button(if call.service == "volume_up" { HID_VOLUME_UP } else { HID_VOLUME_DOWN }, true)?;
                // Read the level it stepped to at the next tick.
                self.want_volume = self.flags.is_some_and(|f| f & MC_VOLUME != 0);
            }
            "volume_set" => {
                let level = call
                    .f64("volume_level")
                    .filter(|l| l.is_finite())
                    .ok_or_else(|| Error::invalid("volume_set needs `volume_level` (0 to 1)"))?
                    .clamp(0.0, 1.0);
                if !self.flags.is_some_and(|f| f & MC_VOLUME != 0) {
                    return Err(Error::unsupported(format!(
                        "{} doesn't take a volume level now; use volume up and down",
                        self.rec.name
                    )));
                }
                self.media_control(MCC_SET_VOLUME, vec![("_vol", Op::Float(level))])?;
                self.volume = Some(level);
            }
            "select_source" => {
                let source = call.str("source").ok_or_else(|| Error::invalid("select_source needs `source`"))?;
                self.launch(source)?;
            }
            _ => return Err(call.unsupported()),
        }
        Ok(())
    }

    fn remote_call(&mut self, call: &ServiceCall) -> Result<()> {
        match call.service.as_str() {
            "turn_on" => {
                self.button(HID_WAKE, false)?;
                self.power = Some(true);
                Ok(())
            }
            "turn_off" => {
                self.button(HID_SLEEP, false)?;
                self.power = Some(false);
                Ok(())
            }
            "toggle" => {
                let off = self.power == Some(false);
                self.button(if off { HID_WAKE } else { HID_SLEEP }, false)?;
                self.power = Some(off);
                Ok(())
            }
            "send_command" => self.send_command(call),
            _ => Err(call.unsupported()),
        }
    }

    fn send_command(&mut self, call: &ServiceCall) -> Result<()> {
        let commands = commands(call)?;
        let repeats = call.f64("num_repeats").unwrap_or(1.0).clamp(1.0, 20.0) as u32;
        let delay = call.f64("delay_secs").filter(|d| d.is_finite()).unwrap_or(0.0).clamp(0.0, 60.0);
        let hold = call.f64("hold_secs").filter(|d| d.is_finite()).unwrap_or(0.0).clamp(0.0, 5.0);
        let presses = commands.len() as f64 * f64::from(repeats);
        if delay * (presses - 1.0) + hold * presses > MAX_PAUSES {
            return Err(Error::invalid(format!(
                "that's more than {MAX_PAUSES} seconds of pauses and holds; send fewer commands, or a shorter delay_secs or hold_secs"
            )));
        }
        let mut first = true;
        for c in &commands {
            for _ in 0..repeats {
                if !first && delay > 0.0 {
                    std::thread::sleep(Duration::from_secs_f64(delay));
                }
                first = false;
                match c {
                    Command::Button(code) if hold > 0.0 => self.hold(*code, hold)?,
                    Command::Button(code) => self.button(*code, true)?,
                    Command::Media(n) => drop(self.media_control(*n, vec![])?),
                    Command::Skip(s) => drop(self.media_control(MCC_SKIP, vec![("_skpS", Op::Float(*s))])?),
                }
                match c {
                    Command::Button(HID_WAKE) => self.power = Some(true),
                    Command::Button(HID_SLEEP) => self.power = Some(false),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

/// What a `send_command` name does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Command {
    Button(i64),
    Media(i64),
    Skip(f64),
}

fn command(name: &str) -> Option<Command> {
    let n = command_name(name);
    let look = |t: &[(&str, i64)]| t.iter().find(|(k, _)| *k == n).map(|(_, v)| *v);
    look(BUTTONS).map(Command::Button).or_else(|| look(MEDIA).map(Command::Media)).or(match n.as_str() {
        "skip_forward" => Some(Command::Skip(SKIP_SECONDS)),
        "skip_backward" => Some(Command::Skip(-SKIP_SECONDS)),
        _ => None,
    })
}

fn commands(call: &ServiceCall) -> Result<Vec<Command>> {
    let names: Vec<String> = match call.data.get("command") {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    if names.is_empty() || names.len() > 50 {
        return Err(Error::invalid("send_command needs `command`: a button name, or a list of up to 50"));
    }
    names
        .iter()
        .map(|n| {
            command(n).ok_or_else(|| {
                let known: Vec<&str> = BUTTONS.iter().chain(MEDIA).map(|(k, _)| *k).collect();
                Error::invalid(format!(
                    "unknown command {}; use one of {}, skip_forward, skip_backward",
                    clip(n, 40),
                    known.join(", ")
                ))
            })
        })
        .collect()
}

struct AppleTv {
    cfg: Cfg,
    me: Identity,
    tvs: BTreeMap<String, Tv>,
    /// Apple TVs announced in the last scan.
    found: Vec<Found>,
    pairing: Option<Pairing>,
    /// The outcome of the last pairing attempt, shown with the status until the next one.
    note: Option<String>,
    connection: Entity,
    /// (announced Apple TV as name@host:port, paired key) found not to be the same Apple TV.
    not_renamed: BTreeSet<(String, String)>,
}

impl AppleTv {
    fn save(&self) -> Result<()> {
        let recs: Vec<&Record> = self.tvs.values().map(|t| &t.rec).collect();
        storage::set_json("paired", &recs)
    }

    fn add(&mut self, rec: Record) -> Result<Option<String>> {
        let Some(keys) = rec.keys() else {
            warn!("a stored pairing for {} is damaged; pair it again", rec.name);
            return Ok(None);
        };
        let key = rec.key();
        let tv = Tv::new(rec, keys)?;
        self.tvs.insert(key.clone(), tv);
        Ok(Some(key))
    }

    fn open(&self) -> usize {
        self.tvs.values().filter(|t| t.link.is_some()).count() + usize::from(self.pairing.is_some())
    }

    fn unpaired(&self) -> Vec<&Found> {
        self.found.iter().filter(|f| !self.tvs.values().any(|t| t.rec.name == f.name)).collect()
    }

    fn scan(&mut self) -> Result<()> {
        match browse_mdns(MDNS, Duration::from_secs(3)) {
            Ok(services) => {
                let mut found: Vec<Found> = vec![];
                for s in services {
                    if let Some(f) = Found::from_mdns(&s.instance_name, &s.txt, &s.addresses, s.port)
                        && !found.iter().any(|o| o.name == f.name)
                    {
                        found.push(f);
                    }
                }
                found.truncate(64);
                self.found = found;
            }
            Err(e) => warn!("looking for Apple TVs: {}", describe(&e)),
        }
        let mut changed = false;
        for tv in self.tvs.values_mut() {
            let f = self.found.iter().find(|f| f.name == tv.rec.name).cloned();
            match (&tv.found, f) {
                (Some(old), Some(new)) if (old.host.as_str(), old.port) != (new.host.as_str(), new.port) => {
                    info!("{} moved to {}:{}", tv.rec.name, new.host, new.port);
                    tv.close();
                    tv.retry_at = 0;
                    tv.found = Some(new);
                }
                (None, Some(new)) => {
                    info!("{} \"{}\" at {}:{}", model_name(&new.model), tv.rec.name, new.host, new.port);
                    tv.retry_at = 0;
                    tv.found = Some(new);
                }
                (_, Some(new)) => tv.found = Some(new),
                // Gone from mDNS: keep the address while it still answers.
                (_, None) => {}
            }
            if let Some(f) = &tv.found
                && !f.model.is_empty()
                && f.model != tv.rec.model
            {
                tv.rec.model = f.model.clone();
                changed = true;
            }
        }
        changed |= self.adopt()?;
        if changed {
            self.save()?;
        }
        Ok(())
    }

    /// A paired Apple TV no longer announced under its name may have been renamed: try
    /// pair-verify with its keys on the Apple TVs announced that aren't paired. The Apple TV
    /// says who it is before any key is used. Each pair is tried once.
    fn adopt(&mut self) -> Result<bool> {
        let named = |n: &str| self.found.iter().any(|f| f.name == n);
        let orphans: Vec<String> =
            self.tvs.iter().filter(|(_, t)| !named(&t.rec.name)).map(|(k, _)| k.clone()).collect();
        let strangers: Vec<Found> = self.unpaired().into_iter().cloned().collect();
        let mut changed = false;
        let mut tries = 0;
        for f in strangers {
            let at = format!("{}@{}:{}", f.name, f.host, f.port);
            let keys: Vec<(String, Keys)> = orphans
                .iter()
                .filter(|k| !self.not_renamed.contains(&(at.clone(), (*k).clone())))
                .filter_map(|k| self.tvs.get(k).filter(|t| !named(&t.rec.name)).map(|t| (k.clone(), t.keys.clone())))
                .collect();
            if keys.is_empty() {
                continue;
            }
            if tries == 3 || self.open() + 1 >= CONNECTIONS {
                break;
            }
            tries += 1;
            let refs: Vec<&Keys> = keys.iter().map(|(_, k)| k).collect();
            let which = Link::open(&f.host, f.port, CONNECT).and_then(|mut l| l.verify(&refs, PAIR_ANSWER));
            match which {
                Ok(i) => {
                    let Some(tv) = keys.get(i).and_then(|(k, _)| self.tvs.get_mut(k)) else { continue };
                    info!("the Apple TV \"{}\" is now called \"{}\"", tv.rec.name, f.name);
                    tv.rec.name = f.name.clone();
                    tv.rec.model = f.model.clone();
                    if tv.found.as_ref().is_some_and(|o| (&o.host, o.port) != (&f.host, f.port)) {
                        tv.close();
                        tv.retry_at = 0;
                    } else if tv.link.is_none() {
                        tv.retry_at = 0;
                    }
                    tv.found = Some(f);
                    changed = true;
                }
                // Only a refusal says it is not one of them; a timeout is tried again later.
                Err(e) if e.setup_reason().is_some() => {
                    debug!("{} is not a renamed Apple TV: {}", f.name, describe(&e));
                    self.not_renamed.extend(keys.into_iter().map(|(k, _)| (at.clone(), k)));
                }
                Err(e) => debug!("checking whether {} is a renamed Apple TV: {}", f.name, describe(&e)),
            }
        }
        if self.not_renamed.len() > 1024 {
            self.not_renamed.clear();
        }
        Ok(changed)
    }

    fn report(&mut self) -> Result<()> {
        let mut choices: Vec<Value> = vec![];
        for f in &self.found {
            let paired = self.tvs.values().find(|t| t.rec.name == f.name);
            let what = match paired {
                Some(t) if t.answered && t.trouble.is_none() => "paired; verified by pair-verify",
                Some(_) => "paired",
                None => "announced on the network (unverified); not paired",
            };
            choices.push(
                json!({ "value": f.name, "label": f.name, "description": format!("{}, {what}", model_name(&f.model)) }),
            );
        }
        let choices = json!({ "pair_device": choices });
        if let Some(p) = &self.pairing {
            let text = format!(
                "Enter the 4-digit PIN shown on {} as PIN in Settings and save. Pairing then finishes by itself; if it doesn't, choose Finish pairing.",
                p.found.name
            );
            let mut attrs = setup::Prompt { text, expires_at: Some(p.expires_at) }.attributes();
            attrs["config_choices"] = choices;
            self.connection.set("needs_pairing", attrs)?;
            return Ok(());
        }
        let paired: Vec<(String, Option<String>)> =
            self.tvs.values().map(|t| (t.rec.name.clone(), t.trouble.clone())).collect();
        let reachable = self.tvs.values().filter(|t| t.trouble.is_none() && t.answered).count();
        let unpaired: Vec<String> = self.unpaired().iter().map(|f| f.name.clone()).collect();
        let (state, mut message) = connection(&paired, reachable, &unpaired);
        if let Some(n) = &self.note {
            message = format!("{n} {message}");
        }
        self.connection.set(state, json!({ "error": message, "config_choices": choices }))?;
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        let now = timers::now_ms();
        if self.pairing.as_ref().is_some_and(|p| now >= p.expires_at) {
            let p = self.pairing.take();
            let name = p.map(|p| p.found.name).unwrap_or_default();
            self.note = Some(format!("Pairing with {name} timed out. Choose Start pairing to get a new PIN."));
        }
        let mut live = self.tvs.values().filter(|t| t.link.is_some()).count();
        let keys: Vec<String> = self.tvs.keys().cloned().collect();
        let me = self.me.clone();
        for key in keys {
            let Some(tv) = self.tvs.get_mut(&key) else { continue };
            if tv.link.is_some() {
                if let Err(e) = tv.pump() {
                    tv.lost(&describe(&e));
                    live -= 1;
                }
                continue;
            }
            if now < tv.retry_at || live >= LIVE {
                continue;
            }
            if tv.found.is_none() {
                if tv.trouble.is_none() {
                    tv.failed(&Error::unavailable("not found on the network; check that it is on"));
                }
                continue;
            }
            match tv.connect(&me) {
                Ok(()) => {
                    live += 1;
                    tv.reached()?;
                }
                Err(e) => tv.failed(&e),
            }
        }
        self.report()
    }

    fn call_one(&mut self, key: &str, call: &ServiceCall) -> Result<()> {
        let free = self.open() < CONNECTIONS;
        let me = self.me.clone();
        let Some(tv) = self.tvs.get_mut(key) else { return Ok(()) };
        let visiting = tv.link.is_none();
        if visiting {
            if !free {
                return Err(Error::unavailable("all of the plugin's connections are in use; try again in a moment"));
            }
            if let Err(e) = tv.connect(&me) {
                tv.failed(&e);
                return Err(Error::unavailable(format!("can't reach {}: {}", tv.name(), describe(&e))));
            }
            tv.reached()?;
        }
        let r = if call.domain == "remote" { tv.remote_call(call) } else { tv.media_call(call) };
        let _ = tv.show();
        if visiting
            && self.tvs.values().filter(|t| t.link.is_some()).count() > LIVE
            && let Some(tv) = self.tvs.get_mut(key)
        {
            tv.close();
        }
        debug!("{} {}.{}", self.tvs.get(key).map(Tv::name).unwrap_or(""), call.domain, call.service);
        r
    }

    /// The Apple TV to pair: the one named in the settings, or the only one not paired.
    fn target(&self) -> Result<Found> {
        let want = self.cfg.pair_device.trim();
        if !want.is_empty() {
            return self.found.iter().find(|f| f.name.eq_ignore_ascii_case(want)).cloned().ok_or_else(|| {
                Error::invalid(format!(
                    "no Apple TV called {} was found; check the name under Apple TV to pair, and that it is on",
                    clip(want, 64)
                ))
            });
        }
        match self.unpaired().as_slice() {
            [one] => Ok((*one).clone()),
            [] if self.found.is_empty() => Err(Error::invalid(
                "no Apple TV found on the network; check that it is on and on the same network as Runewatt",
            )),
            [] => Err(Error::invalid(
                "every Apple TV found is paired already; to pair one again, enter its name under Apple TV to pair",
            )),
            many => {
                let names: Vec<&str> = many.iter().map(|f| f.name.as_str()).collect();
                Err(Error::invalid(format!(
                    "several Apple TVs aren't paired: {}; pick one under Apple TV to pair in Settings and save first",
                    names.join(", ")
                )))
            }
        }
    }

    fn start_pairing(&mut self) -> Result<Value> {
        self.pairing = None;
        self.note = None;
        self.scan()?;
        let r = self.begin();
        if let Err(e) = &r {
            self.note = Some(format!("Pairing didn't start: {}.", describe(e)));
        }
        self.report()?;
        r
    }

    fn begin(&mut self) -> Result<Value> {
        let found = self.target()?;
        if self.open() >= CONNECTIONS {
            return Err(Error::unavailable("all of the plugin's connections are in use; try again in a moment"));
        }
        let mut link = Link::open(&found.host, found.port, CONNECT)?;
        let started = link.pair_start(PAIR_ANSWER)?;
        info!("pairing with {}: waiting for the PIN it shows", found.name);
        let name = found.name.clone();
        self.pairing = Some(Pairing {
            found,
            link,
            started,
            expires_at: timers::now_ms() + PAIRING_MS,
            pin_at_start: self.cfg.pin.trim().to_string(),
        });
        Ok(json!({ "pairing": name }))
    }

    fn finish_pairing(&mut self) -> Result<Value> {
        let Some(mut p) = self.pairing.take() else {
            return Err(Error::invalid("no pairing is waiting for a PIN; choose Start pairing first"));
        };
        let Some(pin) = self.cfg.pin().map(str::to_string) else {
            self.pairing = Some(p);
            return Err(Error::invalid("enter the 4-digit PIN the Apple TV shows as PIN in Settings and save first"));
        };
        let name = p.found.name.clone();
        let r = p.link.pair_finish(&p.started, &pin, PAIR_ANSWER);
        drop(p.link);
        let keys = match r {
            Ok(k) => k,
            Err(e) => {
                let why = describe(&e);
                warn!("pairing with {name} failed: {why}");
                self.note = Some(format!("Pairing with {name} failed: {why}. Choose Start pairing to get a new PIN."));
                self.report()?;
                return Err(Error::invalid(format!("pairing with {name} failed: {why}")));
            }
        };
        let rec = Record::new(&keys, &name, &p.found.model);
        let key = rec.key();
        // Paired again: the new keys replace the old ones.
        if let Some(old) = self.tvs.get_mut(&key) {
            old.close();
            old.rec = rec;
            old.keys = keys;
            old.trouble = None;
            old.backoff = 0;
            old.retry_at = 0;
        } else {
            self.add(rec)?;
        }
        if let Some(tv) = self.tvs.get_mut(&key) {
            tv.found = Some(p.found.clone());
        }
        self.not_renamed.clear();
        self.save()?;
        info!("paired with {name}");
        self.note = None;
        self.tick()?;
        Ok(json!({ "paired": name }))
    }

    fn test_connection(&mut self) -> Result<Value> {
        self.scan()?;
        for tv in self.tvs.values_mut() {
            if tv.link.is_none() {
                tv.retry_at = 0;
            }
        }
        self.tick()?;
        let reachable = self.tvs.values().filter(|t| t.trouble.is_none() && t.answered).count();
        Ok(json!({ "found": self.found.len(), "paired": self.tvs.len(), "reachable": reachable }))
    }
}

impl Plugin for AppleTv {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        for (service, description) in [
            ("start_pairing", "Ask the Apple TV for a PIN to pair with; it shows four digits."),
            ("finish_pairing", "Finish pairing with the PIN saved in Settings."),
            ("test_connection", "Look for Apple TVs and connect to the paired ones."),
        ] {
            ServiceDef::new("apple_tv", service)
                .description(description)
                .response(ResponseSupport::Optional)
                .register()?;
        }
        let connection = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
            "needs_setup",
            json!({}),
        )?;
        let me = Identity::load()?;
        let records: Vec<Record> = match storage::get_json("paired") {
            Ok(r) => r.unwrap_or_default(),
            Err(e) => {
                warn!("the stored pairings can't be read ({}); pair the Apple TVs again", describe(&e));
                vec![]
            }
        };
        let mut atv = AppleTv {
            cfg,
            me,
            tvs: BTreeMap::new(),
            found: vec![],
            pairing: None,
            note: None,
            connection,
            not_renamed: BTreeSet::new(),
        };
        for rec in records {
            atv.add(rec)?;
        }
        atv.scan()?;
        atv.tick()?;
        info!("{} Apple TVs found, {} paired", atv.found.len(), atv.tvs.len());
        timers::every("tick", Duration::from_secs(1))?;
        timers::every("discover", Duration::from_secs(300))?;
        Ok(atv)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "discover" => {
                self.scan()?;
                self.report()
            }
            "tick" => self.tick(),
            _ => Ok(()),
        }
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        self.cfg = config.de()?;
        // A new PIN saved while a pairing waits finishes it.
        let new_pin = self.cfg.pin().is_some_and(|p| self.pairing.as_ref().is_some_and(|w| w.pin_at_start != p));
        if new_pin && let Err(e) = self.finish_pairing() {
            debug!("finishing pairing on save: {}", describe(&e));
        }
        self.report()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match (call.domain.as_str(), call.service.as_str()) {
            ("apple_tv", "start_pairing") => return self.start_pairing().map(Some),
            ("apple_tv", "finish_pairing") => return self.finish_pairing().map(Some),
            ("apple_tv", "test_connection") => return self.test_connection().map(Some),
            ("apple_tv", _) => return Err(call.unsupported()),
            _ => {}
        }
        for eid in &call.entity_ids {
            let Some(key) =
                self.tvs.iter().find(|(_, t)| t.media.id == *eid || t.remote.id == *eid).map(|(k, _)| k.clone())
            else {
                continue;
            };
            self.call_one(&key, &call)?;
        }
        Ok(None)
    }

    fn shutdown(&mut self) {
        for tv in self.tvs.values_mut() {
            tv.close();
        }
    }
}

export_plugin!(AppleTv);

#[cfg(test)]
mod tests {
    use super::*;

    fn txt(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn reads_mdns_answers() {
        let t =
            txt(&[("rpMac", "0"), ("rpHN", "1a2b"), ("rpFl", "0x36782"), ("rpMd", "AppleTV6,2"), ("rpVr", "715.2")]);
        let f = Found::from_mdns("Living Room", &t, &["fe80::1".into(), "192.168.1.60".into()], 49153).unwrap();
        assert_eq!(
            f,
            Found { name: "Living Room".into(), model: "AppleTV6,2".into(), host: "192.168.1.60".into(), port: 49153 }
        );
        assert_eq!(model_name(&f.model), "Apple TV 4K");
        assert_eq!(model_name("AppleTV14,1"), "Apple TV 4K (3rd generation)");
        assert_eq!(model_name("AppleTV99,9"), "Apple TV");
        let phone = txt(&[("rpMd", "iPhone15,2")]);
        assert_eq!(Found::from_mdns("Phone", &phone, &["192.168.1.61".into()], 49153), None);
        let pod = txt(&[("rpMd", "AudioAccessory5,1")]);
        assert_eq!(Found::from_mdns("Kitchen", &pod, &["192.168.1.62".into()], 49153), None);
        assert_eq!(Found::from_mdns("Bedroom", &txt(&[("rpMd", "AppleTV5,3")]), &[], 49153), None, "no address");
        assert_eq!(Found::from_mdns("Bedroom", &[], &["192.168.1.63".into()], 49153), None, "no model");
    }

    #[test]
    fn keeps_records() {
        let k = Keys { atv_id: b"ATV-1".to_vec(), atv_ltpk: [7; 32], ltsk: [9; 32], client_id: "C".into() };
        let r = Record::new(&k, "Den", "AppleTV11,1");
        let back = r.keys().unwrap();
        assert_eq!((back.atv_id, back.atv_ltpk, back.ltsk), (k.atv_id.clone(), k.atv_ltpk, k.ltsk));
        assert_eq!(r.key().len(), 12);
        assert_eq!(r.key(), Record { name: "Lounge".into(), ..r.clone() }.key(), "renaming keeps the key");
        let bad = Record { ltpk: "zz".into(), ..r.clone() };
        assert!(bad.keys().is_none());
        assert_eq!(unhex("0aFF"), Some(vec![10, 255]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("é1"), None);
    }

    #[test]
    fn reads_power_and_controls() {
        assert_eq!(shown(Some(false), Some(MC_PAUSE)), "off");
        assert_eq!(shown(Some(true), Some(MC_PAUSE | MC_VOLUME)), "playing");
        assert_eq!(shown(None, Some(MC_PLAY)), "paused");
        assert_eq!(shown(Some(true), Some(MC_VOLUME)), "idle");
        assert_eq!(shown(None, None), "on");
    }

    #[test]
    fn reads_apps() {
        let c = Op::Dict(vec![
            (Op::from("com.netflix.Netflix"), Op::from("Netflix")),
            (Op::from("com.apple.TVMusic"), Op::from("Music\n")),
            (Op::from("bad"), Op::Int(3)),
            (Op::Int(4), Op::from("Nope")),
            (Op::from("com.apple.Arcade"), Op::from("arcade")),
        ]);
        assert_eq!(
            apps(&c),
            vec![
                ("com.apple.Arcade".into(), "arcade".into()),
                ("com.apple.TVMusic".into(), "Music".into()),
                ("com.netflix.Netflix".into(), "Netflix".into()),
            ]
        );
        assert!(apps(&Op::Null).is_empty());
    }

    #[test]
    fn names_commands() {
        assert_eq!(command("Volume Up"), Some(Command::Button(8)));
        assert_eq!(command("select"), Some(Command::Button(6)));
        assert_eq!(command("ok"), Some(Command::Button(6)));
        assert_eq!(command("back"), Some(Command::Button(5)));
        assert_eq!(command("page-down"), Some(Command::Button(19)));
        assert_eq!(command("next"), Some(Command::Media(3)));
        assert_eq!(command("skip_backward"), Some(Command::Skip(-10.0)));
        assert_eq!(command("eject"), None);
    }

    #[test]
    fn says_how_the_connection_is() {
        let (s, m) = connection(&[], 0, &[]);
        assert_eq!(s, "needs_setup");
        assert!(m.contains("No Apple TV found"), "{m}");
        let (s, m) = connection(&[], 0, &["Den".into()]);
        assert_eq!(
            (s, m.as_str()),
            ("needs_setup", "Found the Apple TV \"Den\". Choose Start pairing; it then shows a 4-digit PIN.")
        );
        let (_, m) = connection(&[], 0, &["Den".into(), "Loft".into()]);
        assert!(m.starts_with("Found Apple TVs: Den, Loft. Pick one"), "{m}");
        let down = vec![("Den".to_string(), Some("timed out".to_string()))];
        assert_eq!(connection(&down, 0, &[]), ("unavailable", "The Apple TV isn't answering. Den: timed out.".into()));
        let two = vec![("Den".to_string(), None), ("Loft".to_string(), Some("timed out".to_string()))];
        assert_eq!(
            connection(&two, 1, &[]),
            ("connected", "Connected to 1 of 2 Apple TVs. Not answering: Loft. Loft: timed out.".into())
        );
        let (s, m) = connection(&two[..1], 1, &["Loft".into()]);
        assert_eq!(s, "connected");
        assert!(m.starts_with("Connected to 1 of 1 Apple TV. Not paired yet: Loft."), "{m}");
    }

    #[test]
    fn describes_errors() {
        assert_eq!(describe(&Error::unavailable("connection refused")), "connection refused");
        assert_eq!(describe(&Error::needs_setup("pair it again")), "pair it again");
        assert_eq!(describe(&Error::msg("the PIN was wrong")), "the PIN was wrong");
    }
}
