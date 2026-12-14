//! Google Cast devices (Chromecast, Google TV, Nest and Google Home speakers, TVs and speakers
//! with Cast built in, and speaker groups) over CASTV2: TLS on port 8009 (a group's own port),
//! length-prefixed protobuf `CastMessage`s with JSON payloads (see [`proto`]).
//!
//! On each connection the sender opens a virtual connection to `receiver-0` (`CONNECT` in the
//! connection namespace), answers the receiver's heartbeat `PING`s and sends its own, and asks
//! the receiver for its status (`GET_STATUS`): the volume and the app running. When the app
//! speaks the media namespace the sender connects to the app's transport id too and asks what
//! it plays; from then on both send `RECEIVER_STATUS` and `MEDIA_STATUS` by themselves when
//! anything changes, so nothing is polled. Volume and mute are `SET_VOLUME` and turning off is
//! `STOP` on the receiver; play, pause, stop and seek go to the app. A URL is played by
//! launching the Default Media Receiver (`CC1AD845`) and sending it `LOAD`.
//!
//! Devices are found by mDNS (`_googlecast._tcp`, with the name in `fn`, the model in `md`, a
//! stable id in `id` and the capabilities in `ca`) or typed in. The host allows a plugin eight
//! connections at once, so seven devices stay connected and any more are visited in turn.

mod proto;
mod status;

use proto::{CastMessage, Frames, NS_CONNECTION, NS_HEARTBEAT, NS_MEDIA, NS_RECEIVER, RECEIVER, SENDER};
use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, Trust, browse_mdns, tls};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use status::{DEFAULT_MEDIA_RECEIVER, Media, Receiver, content_type, shown};
use std::collections::BTreeMap;

const MDNS: &str = "_googlecast._tcp.local.";
const PORT: u16 = 8009;
const CONNECT: Duration = Duration::from_secs(5);
/// How long a device has to answer; launching an app and loading media take longer.
const ANSWER: Duration = Duration::from_secs(5);
const SLOW: Duration = Duration::from_secs(12);
/// Messages read while waiting for one answer, at most.
const MAX_WAIT: usize = 200;
const PING_MS: u64 = 5_000;
/// Silence after which a connection counts as dead: receivers ping every 5 seconds.
const SILENT_MS: u64 = 20_000;
const RETRY_MIN_MS: u64 = 5_000;
const RETRY_MAX_MS: u64 = 300_000;
/// Devices kept connected. The host allows eight connections; one stays free for visiting
/// the devices past these and for commands to them.
const LIVE: usize = 7;
const CONNECTIONS: usize = 8;
/// How often a device past [`LIVE`] is visited, and the least time between two visits (the
/// host allows 30 connections a minute).
const VISIT_EVERY_MS: u64 = 30_000;
const VISIT_GAP_MS: u64 = 5_000;
const VOLUME_STEP: f64 = 0.05;
/// Pause, seek, volume set, mute, turn off, play media, volume step, stop, play.
const FEATURES: u32 = 1 | 2 | 4 | 8 | 256 | 512 | 1024 | 4096 | 16384;
const GROUP_MODEL: &str = "Google Cast Group";

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "yes")]
    groups: bool,
}
fn yes() -> bool {
    true
}

/// A device to talk to, from discovery or the settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// The device's own id (`id` in its TXT record), or `host-<address>` when typed in.
    pub key: String,
    pub name: String,
    pub model: String,
    pub host: String,
    pub port: u16,
    /// Has a video output (`ca` bit 0), when known.
    pub video: Option<bool>,
    pub group: bool,
}

impl Found {
    /// From an mDNS answer: its TXT record, addresses and port.
    pub fn from_mdns(instance: &str, txt: &[(String, String)], addresses: &[String], port: u16) -> Option<Found> {
        let get = |k: &str| txt.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string());
        let host = addresses.iter().find(|a| !a.contains(':')).or(addresses.first())?.clone();
        let key: String = get("id")
            .unwrap_or_else(|| instance.to_string())
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        if key.is_empty() {
            return None;
        }
        let model = get("md").unwrap_or_default();
        let name = get("fn").filter(|n| !n.is_empty()).unwrap_or_else(|| instance.to_string());
        let video = get("ca").and_then(|c| c.parse::<u64>().ok()).map(|c| c & 1 == 1);
        let group = model == GROUP_MODEL;
        Some(Found { key, name, model, host, port: if port == 0 { PORT } else { port }, video, group })
    }

    /// A device typed into the settings.
    pub fn typed(host: &str) -> Found {
        let key = format!(
            "host-{}",
            host.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>()
        );
        Found {
            key,
            name: format!("Cast device {host}"),
            model: String::new(),
            host: host.into(),
            port: PORT,
            video: None,
            group: false,
        }
    }

    fn device_class(&self) -> Option<&'static str> {
        if self.group {
            return Some("speaker");
        }
        self.video.map(|v| if v { "tv" } else { "speaker" })
    }
}

/// An address from the settings: `192.168.1.40`, `living-room.local` or `192.168.1.40:8009`.
pub fn typed_host(h: &str) -> Result<Option<String>, String> {
    let h = h.trim();
    if h.is_empty() {
        return Ok(None);
    }
    if h.contains(char::is_whitespace) || h.contains('/') {
        return Err(format!("{h:?} isn't a device address (like 192.168.1.40)"));
    }
    let (host, port) = match h.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((ip, p)) => (ip, p.strip_prefix(':')),
            None => return Err(format!("{h:?} isn't a device address")),
        },
        None if h.matches(':').count() == 1 => {
            let (a, p) = h.split_once(':').unwrap_or((h, ""));
            (a, Some(p))
        }
        None => (h, None),
    };
    match port {
        None => Ok(Some(host.to_string())),
        Some(p) if p.parse::<u16>().ok() == Some(PORT) => Ok(Some(host.to_string())),
        Some(_) => Err(format!(
            "{h}: Cast devices are reached on port {PORT}; enter the address without a port (speaker groups are found on the network)"
        )),
    }
}

/// The text for a failure to reach a device. A changed certificate is explained, since the
/// host's own message talks about replacing the device. With `lan:tls:repin` granted the host
/// follows the new certificate itself, so this shows only when that permission was declined.
pub fn describe(e: &Error) -> String {
    let s = e.to_string();
    if s.contains("certificate changed") {
        return "it presented a different TLS certificate than the one Runewatt trusted the first time, so the \
                connection was refused. Cast devices replace their certificate every few days; allow this \
                plugin's permission to accept a device's new certificate so Runewatt follows the change"
            .into();
    }
    s.strip_prefix("unavailable: ").unwrap_or(&s).to_string()
}

/// The setup status from how many devices are answering of those known, and the ones that
/// aren't with why, as (state, message).
pub fn connection(reachable: usize, known: usize, trouble: &[(String, String)]) -> (&'static str, String) {
    if known == 0 {
        return (
            "needs_setup",
            "No Cast device found yet. Check that the devices are on and on the same network as Runewatt, then \
             choose Test connection. If they are on another subnet or VLAN, or the network blocks mDNS, enter \
             their addresses in Settings."
                .into(),
        );
    }
    let first = trouble.first().map(|(n, why)| format!("{n}: {why}.")).unwrap_or_default();
    if reachable == 0 {
        let s = if known == 1 { "The Cast device isn't" } else { "None of the Cast devices is" };
        return ("unavailable", format!("{s} answering. {first}").trim().to_string());
    }
    let s = if known == 1 { "" } else { "s" };
    let mut msg = format!("Connected to {reachable} of {known} Cast device{s}.");
    if !trouble.is_empty() {
        let names: Vec<&str> = trouble.iter().map(|(n, _)| n.as_str()).collect();
        msg += &format!(" Not answering: {}. {first}", names.join(", "));
    }
    ("connected", msg)
}

/// One TLS connection to a device.
struct Link {
    conn: TcpConn,
    frames: Frames,
    next_id: i64,
    /// The app transport this sender has a virtual connection to.
    joined: Option<String>,
    heard_ms: u64,
    pinged_ms: u64,
}

impl Link {
    fn open(host: &str, port: u16) -> Result<Link> {
        // Cast devices present a self-signed certificate; the first one seen is trusted, and
        // with `lan:tls:repin` the host moves the pin when the device replaces it.
        let conn = TcpConn::connect_tls(host, port, tls(Trust::TrustOnFirstUse).no_hostname(), CONNECT)?;
        let now = timers::now_ms();
        let mut l = Link { conn, frames: Frames::default(), next_id: 0, joined: None, heard_ms: now, pinged_ms: now };
        l.send(RECEIVER, NS_CONNECTION, &json!({ "type": "CONNECT" }))?;
        Ok(l)
    }

    fn send(&mut self, to: &str, ns: &str, payload: &Value) -> Result<()> {
        self.conn.write(&CastMessage::json(SENDER, to, ns, payload).frame())
    }

    /// The next message, waiting up to `wait` for one. None when none came.
    fn recv(&mut self, wait: Duration) -> Result<Option<CastMessage>> {
        loop {
            if let Some(m) = self.frames.next().map_err(Error::msg)? {
                self.heard_ms = timers::now_ms();
                return Ok(Some(m));
            }
            let chunk = self.conn.read(16384, wait)?;
            if chunk.is_empty() {
                return Ok(None);
            }
            self.frames.push(&chunk);
        }
    }

    fn id(&mut self) -> i64 {
        self.next_id += 1;
        self.next_id
    }

    /// Say goodbye to the app and the receiver; the connection closes when dropped.
    fn close(mut self) {
        if let Some(t) = self.joined.take() {
            let _ = self.send(&t, NS_CONNECTION, &json!({ "type": "CLOSE" }));
        }
        let _ = self.send(RECEIVER, NS_CONNECTION, &json!({ "type": "CLOSE" }));
    }
}

/// Why a request failed: the device said no, or the connection is no good any more.
enum Fail {
    Refused(Error),
    Broken(Error),
}

struct Device {
    found: Found,
    entity: Entity,
    link: Option<Link>,
    receiver: Receiver,
    media: Option<Media>,
    retry_at: u64,
    backoff: u64,
    /// Why it can't be reached, while it can't.
    trouble: Option<String>,
    /// Has answered since the plugin started.
    answered: bool,
    visited_at: u64,
}

impl Device {
    fn name(&self) -> &str {
        &self.found.name
    }

    fn show(&mut self) -> Result<()> {
        if self.trouble.is_some() {
            self.entity.unavailable()?;
            return Ok(());
        }
        let (state, attrs) = shown(&self.receiver, self.media.as_ref(), self.found.device_class());
        self.entity.set(state, attrs)?;
        Ok(())
    }

    /// Take in one message from the device.
    fn handle(&mut self, m: &CastMessage, p: &Value) -> Result<()> {
        let Some(link) = self.link.as_mut() else { return Ok(()) };
        match (m.namespace.as_str(), p["type"].as_str().unwrap_or("")) {
            (NS_HEARTBEAT, "PING") => link.send(&m.source, NS_HEARTBEAT, &json!({ "type": "PONG" }))?,
            (NS_CONNECTION, "CLOSE") if m.source == RECEIVER => bail!("{} closed the connection", self.found.name),
            (NS_CONNECTION, "CLOSE") => {
                if link.joined.as_deref() == Some(m.source.as_str()) {
                    link.joined = None;
                    self.media = None;
                }
            }
            (NS_RECEIVER, "RECEIVER_STATUS") => {
                self.receiver = Receiver::parse(&p["status"], &self.receiver);
                self.follow_app()?;
            }
            (NS_MEDIA, "MEDIA_STATUS") if link.joined.as_deref() == Some(m.source.as_str()) => {
                self.media = Media::update(self.media.as_ref(), &p["status"], timers::now_ms());
            }
            _ => return Ok(()),
        }
        self.show()
    }

    /// After a receiver status: connect to the app that runs now, if it plays media, and ask
    /// what it plays.
    fn follow_app(&mut self) -> Result<()> {
        let Some(link) = self.link.as_mut() else { return Ok(()) };
        let want = self
            .receiver
            .active_app()
            .filter(|a| a.media && !a.transport_id.is_empty())
            .map(|a| a.transport_id.clone());
        if link.joined == want {
            return Ok(());
        }
        self.media = None;
        if let Some(old) = link.joined.take() {
            let _ = link.send(&old, NS_CONNECTION, &json!({ "type": "CLOSE" }));
        }
        if let Some(t) = want {
            link.send(&t, NS_CONNECTION, &json!({ "type": "CONNECT" }))?;
            let id = link.id();
            link.send(&t, NS_MEDIA, &json!({ "type": "GET_STATUS", "requestId": id }))?;
            link.joined = Some(t);
        }
        Ok(())
    }

    /// Send `payload` (its `requestId` added) and wait for the answer to it, taking in
    /// whatever else arrives on the way.
    fn exchange(&mut self, to: &str, ns: &str, mut payload: Value, wait: Duration) -> Result<Value, Fail> {
        let name = self.found.name.clone();
        let ty = payload["type"].as_str().unwrap_or("").to_string();
        let link =
            self.link.as_mut().ok_or_else(|| Fail::Broken(Error::unavailable(format!("not connected to {name}"))))?;
        let id = link.id();
        payload["requestId"] = json!(id);
        link.send(to, ns, &payload).map_err(Fail::Broken)?;
        let deadline = timers::now_ms() + wait.as_millis() as u64;
        for _ in 0..MAX_WAIT {
            let Some(link) = self.link.as_mut() else { break };
            let Some(m) = link.recv(wait).map_err(Fail::Broken)? else { break };
            let Some(p) = m.json_payload() else { continue };
            self.handle(&m, &p).map_err(Fail::Broken)?;
            if p["requestId"].as_i64() == Some(id) {
                let answer = p["type"].as_str().unwrap_or("");
                if matches!(
                    answer,
                    "LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST" | "INVALID_PLAYER_STATE" | "LAUNCH_ERROR"
                ) {
                    let reason = p["reason"].as_str().or(p["detailedErrorCode"].as_str()).unwrap_or(answer);
                    return Err(Fail::Refused(Error::msg(format!("{name} refused {ty}: {reason}"))));
                }
                return Ok(p);
            }
            if timers::now_ms() > deadline {
                break;
            }
        }
        Err(Fail::Broken(Error::unavailable(format!("{name} didn't answer {ty}"))))
    }

    /// [`Self::exchange`], dropping the connection when it broke.
    fn request(&mut self, to: &str, ns: &str, payload: Value, wait: Duration) -> Result<Value> {
        match self.exchange(to, ns, payload, wait) {
            Ok(v) => Ok(v),
            Err(Fail::Refused(e)) => Err(e),
            Err(Fail::Broken(e)) => {
                self.lost(&e.to_string());
                Err(e)
            }
        }
    }

    /// Open a connection and read the receiver's status and what its app plays.
    fn connect(&mut self) -> Result<()> {
        self.link = Some(Link::open(&self.found.host, self.found.port)?);
        self.request(RECEIVER, NS_RECEIVER, json!({ "type": "GET_STATUS" }), ANSWER)?;
        if let Some(t) = self.link.as_ref().and_then(|l| l.joined.clone()) {
            self.request(&t, NS_MEDIA, json!({ "type": "GET_STATUS" }), ANSWER)?;
        }
        Ok(())
    }

    fn close(&mut self) {
        if let Some(l) = self.link.take() {
            l.close();
        }
    }

    /// The connection broke: try again at the next tick.
    fn lost(&mut self, why: &str) {
        if self.link.take().is_some() {
            debug!("lost the connection to {}: {why}", self.found.name);
        }
        self.retry_at = 0;
    }

    fn reached(&mut self) -> Result<()> {
        if self.trouble.take().is_some() {
            info!("reaching {} again", self.found.name);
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
            warn!("can't reach {} at {}:{}: {why}", self.found.name, self.found.host, self.found.port);
        }
        self.trouble = Some(why);
        let _ = self.show();
    }

    /// Take in what the device sent since last time, and keep the heartbeat going.
    fn pump(&mut self) -> Result<()> {
        for _ in 0..MAX_WAIT {
            let Some(link) = self.link.as_mut() else { return Ok(()) };
            let Some(m) = link.recv(Duration::ZERO)? else { break };
            if let Some(p) = m.json_payload() {
                self.handle(&m, &p)?;
            }
        }
        let Some(link) = self.link.as_mut() else { return Ok(()) };
        let now = timers::now_ms();
        if now.saturating_sub(link.heard_ms) > SILENT_MS {
            bail!("nothing heard from {} for {} seconds", self.found.name, SILENT_MS / 1000);
        }
        if now.saturating_sub(link.pinged_ms) >= PING_MS {
            link.pinged_ms = now;
            link.send(RECEIVER, NS_HEARTBEAT, &json!({ "type": "PING" }))?;
        }
        Ok(())
    }

    /// The app's transport and the media session, for a media command.
    fn session(&self) -> Result<(String, i64)> {
        let t = self.link.as_ref().and_then(|l| l.joined.clone());
        match (t, &self.media) {
            (Some(t), Some(m)) => Ok((t, m.session_id)),
            _ => Err(Error::invalid(format!("nothing is playing on {}", self.found.name))),
        }
    }

    fn media_command(&mut self, ty: &str, extra: Value) -> Result<()> {
        let (t, sid) = self.session()?;
        let mut p = json!({ "type": ty, "mediaSessionId": sid });
        if let (Some(p), Value::Object(e)) = (p.as_object_mut(), extra) {
            p.extend(e);
        }
        self.request(&t, NS_MEDIA, p, ANSWER)?;
        Ok(())
    }

    fn set_volume(&mut self, volume: Value) -> Result<()> {
        self.request(RECEIVER, NS_RECEIVER, json!({ "type": "SET_VOLUME", "volume": volume }), ANSWER)?;
        Ok(())
    }

    fn level(&mut self, level: f64) -> Result<()> {
        if self.receiver.fixed {
            return Err(Error::invalid(format!(
                "{}'s volume is fixed: it is set on the TV or amplifier it is plugged into",
                self.found.name
            )));
        }
        self.set_volume(json!({ "level": (level.clamp(0.0, 1.0) * 100.0).round() / 100.0 }))
    }

    /// Play a URL with the Default Media Receiver, starting it first when another app (or
    /// none) runs.
    fn play(&mut self, call: &ServiceCall) -> Result<()> {
        let url = call
            .str("media_content_id")
            .map(str::trim)
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .ok_or_else(|| Error::invalid("play_media needs an http(s) URL as `media_content_id`"))?
            .to_string();
        let kind = call.str("media_content_type").unwrap_or("music");
        let ctype = content_type(&url, kind);
        let extra = call.data.get("extra").cloned().unwrap_or(Value::Null);
        let dmr = |r: &Receiver| {
            r.active_app()
                .filter(|a| a.app_id == DEFAULT_MEDIA_RECEIVER && !a.transport_id.is_empty())
                .map(|a| (a.transport_id.clone(), a.session_id.clone()))
        };
        if dmr(&self.receiver).is_none() {
            self.request(RECEIVER, NS_RECEIVER, json!({ "type": "LAUNCH", "appId": DEFAULT_MEDIA_RECEIVER }), SLOW)?;
        }
        let (transport, session) = dmr(&self.receiver)
            .ok_or_else(|| Error::msg(format!("{} didn't start its media receiver", self.found.name)))?;
        let mut metadata = json!({ "metadataType": if ctype.starts_with("audio/") { 3 } else { 0 } });
        if let Some(t) = extra["title"].as_str() {
            metadata["title"] = json!(t);
        }
        if let Some(i) = extra["thumb"].as_str() {
            metadata["images"] = json!([{ "url": i }]);
        }
        let stream = match extra["stream_type"].as_str().map(str::to_ascii_uppercase).as_deref() {
            Some("LIVE") => "LIVE",
            _ => "BUFFERED",
        };
        let load = json!({
            "type": "LOAD",
            "sessionId": session,
            "media": { "contentId": url, "contentType": ctype, "streamType": stream, "metadata": metadata },
            "autoplay": true,
            "currentTime": 0,
        });
        self.request(&transport, NS_MEDIA, load, SLOW)?;
        Ok(())
    }

    fn command(&mut self, call: &ServiceCall) -> Result<()> {
        match call.service.as_str() {
            "turn_off" => {
                if let Some(app) = self.receiver.active_app() {
                    let session = app.session_id.clone();
                    self.request(RECEIVER, NS_RECEIVER, json!({ "type": "STOP", "sessionId": session }), ANSWER)?;
                }
                Ok(())
            }
            "volume_set" => {
                let level = call
                    .f64("volume_level")
                    .ok_or_else(|| Error::invalid("volume_set needs `volume_level` (0 to 1)"))?;
                self.level(level)
            }
            "volume_up" | "volume_down" => {
                let now = self
                    .receiver
                    .level
                    .ok_or_else(|| Error::unavailable(format!("{} hasn't said its volume yet", self.found.name)))?;
                let step = if call.service == "volume_up" { VOLUME_STEP } else { -VOLUME_STEP };
                self.level(now + step)
            }
            "volume_mute" => {
                let mute = call
                    .bool("is_volume_muted")
                    .ok_or_else(|| Error::invalid("volume_mute needs `is_volume_muted`"))?;
                self.set_volume(json!({ "muted": mute }))
            }
            "media_play" => self.media_command("PLAY", json!({})),
            "media_pause" => self.media_command("PAUSE", json!({})),
            "media_stop" => self.media_command("STOP", json!({})),
            "media_play_pause" => {
                let playing = self.media.as_ref().is_some_and(|m| m.player_state != "PAUSED");
                self.media_command(if playing { "PAUSE" } else { "PLAY" }, json!({}))
            }
            "media_seek" => {
                let at = call
                    .f64("seek_position")
                    .ok_or_else(|| Error::invalid("media_seek needs `seek_position` (seconds)"))?;
                self.media_command("SEEK", json!({ "currentTime": at.max(0.0) }))
            }
            "play_media" => self.play(call),
            _ => Err(call.unsupported()),
        }
    }
}

struct Cast {
    cfg: Cfg,
    typed: Vec<String>,
    devices: BTreeMap<String, Device>,
    connection: Entity,
    visit_at: u64,
}

impl Cast {
    fn add(&mut self, f: Found) -> Result<()> {
        if let Some(d) = self.devices.get_mut(&f.key) {
            if (d.found.host.as_str(), d.found.port) != (f.host.as_str(), f.port) {
                info!("{} moved to {}:{}", d.found.name, f.host, f.port);
                d.close();
                d.retry_at = 0;
            }
            d.found = Found { name: d.found.name.clone(), ..f };
            return Ok(());
        }
        // A typed-in device that discovery also finds is kept as typed.
        if self.devices.values().any(|d| d.found.host == f.host && d.found.port == f.port) {
            return Ok(());
        }
        let mut dev = DeviceInfo::new(format!("google_cast:{}", f.key), &f.name);
        if !f.model.is_empty() {
            dev = dev.model(&f.model);
        }
        if ["Chromecast", "Google", "Nest"].iter().any(|g| f.model.starts_with(g)) {
            dev = dev.manufacturer("Google");
        }
        let mut desc = EntityDescription::new("media_player", format!("cast-{}", f.key))
            .name(&f.name)
            .device(&dev)
            .features(FEATURES);
        if let Some(c) = f.device_class() {
            desc = desc.device_class(c);
        }
        let entity = Entity::register(desc, "unknown", json!({}))?;
        let model = if f.model.is_empty() { "Cast device" } else { &f.model };
        info!("{model} \"{}\" at {}:{}", f.name, f.host, f.port);
        let d = Device {
            found: f,
            entity,
            link: None,
            receiver: Receiver::default(),
            media: None,
            retry_at: 0,
            backoff: 0,
            trouble: None,
            answered: false,
            visited_at: 0,
        };
        self.devices.insert(d.found.key.clone(), d);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut found = vec![];
        if self.cfg.discover {
            match browse_mdns(MDNS, Duration::from_secs(3)) {
                Ok(services) => {
                    for s in services {
                        if let Some(f) = Found::from_mdns(&s.instance_name, &s.txt, &s.addresses, s.port)
                            && (self.cfg.groups || !f.group)
                        {
                            found.push(f);
                        }
                    }
                }
                Err(e) => warn!("looking for Cast devices: {e}"),
            }
        }
        for h in &self.typed {
            if !found.iter().any(|f| f.host.eq_ignore_ascii_case(h) && f.port == PORT) {
                found.push(Found::typed(h));
            }
        }
        for f in found {
            self.add(f)?;
        }
        self.report()
    }

    fn report(&mut self) -> Result<()> {
        let reachable = self.devices.values().filter(|d| d.trouble.is_none() && d.answered).count();
        let trouble: Vec<(String, String)> = self
            .devices
            .values()
            .filter_map(|d| d.trouble.as_ref().map(|t| (d.found.name.clone(), t.clone())))
            .collect();
        let (state, message) = connection(reachable, self.devices.len(), &trouble);
        self.connection.set(state, json!({ "error": message }))?;
        Ok(())
    }

    /// Devices in the order they get connections: single devices before groups.
    fn order(&self) -> Vec<String> {
        let mut keys: Vec<(bool, String)> =
            self.devices.values().map(|d| (d.found.group, d.found.key.clone())).collect();
        keys.sort();
        keys.into_iter().map(|(_, k)| k).collect()
    }

    fn open(&self) -> usize {
        self.devices.values().filter(|d| d.link.is_some()).count()
    }

    fn tick(&mut self) -> Result<()> {
        let now = timers::now_ms();
        let mut live = self.open();
        for key in self.order() {
            let can_visit = now >= self.visit_at;
            let Some(d) = self.devices.get_mut(&key) else { continue };
            if d.link.is_some() {
                if let Err(e) = d.pump() {
                    d.lost(&e.to_string());
                    live -= 1;
                }
                continue;
            }
            if now < d.retry_at {
                continue;
            }
            if live < LIVE {
                match d.connect() {
                    Ok(()) => {
                        live += 1;
                        d.visited_at = now;
                        d.reached()?;
                    }
                    Err(e) => d.failed(&e),
                }
            } else if can_visit && now >= d.visited_at + VISIT_EVERY_MS {
                self.visit_at = now + VISIT_GAP_MS;
                let r = d.connect();
                d.close();
                match r {
                    Ok(()) => {
                        d.visited_at = now;
                        d.reached()?;
                    }
                    Err(e) => d.failed(&e),
                }
            }
        }
        self.report()
    }

    fn call_one(&mut self, key: &str, call: &ServiceCall) -> Result<()> {
        let free = self.open() < CONNECTIONS;
        let Some(d) = self.devices.get_mut(key) else { return Ok(()) };
        let visiting = d.link.is_none();
        if visiting {
            if !free {
                return Err(Error::unavailable("all of the plugin's connections are in use; try again in a moment"));
            }
            if let Err(e) = d.connect() {
                d.failed(&e);
                return Err(Error::unavailable(format!("can't reach {}: {}", d.found.name, describe(&e))));
            }
            d.reached()?;
        }
        let r = d.command(call);
        if visiting {
            d.close();
        }
        debug!("{} {}", d.name(), call.service);
        r
    }
}

impl Plugin for Cast {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let mut typed = vec![];
        for h in &cfg.hosts {
            if let Some(h) = typed_host(h).map_err(Error::invalid)? {
                typed.push(h);
            }
        }
        if !cfg.discover && typed.is_empty() {
            return Err(Error::needs_setup(
                "discovery is off and no device addresses are set: turn on Find Cast devices on the network, or enter a device's address",
            ));
        }
        ServiceDef::new("google_cast", "discover")
            .description("Look for new Cast devices on the network.")
            .register()?;
        let connection = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
            "connecting",
            json!({}),
        )?;
        let mut me = Cast { cfg, typed, devices: BTreeMap::new(), connection, visit_at: 0 };
        me.scan()?;
        me.tick()?;
        info!("{} Cast devices", me.devices.len());
        timers::every("tick", Duration::from_secs(1))?;
        timers::every("discover", Duration::from_secs(300))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "discover" => self.scan(),
            "tick" => self.tick(),
            _ => Ok(()),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("google_cast", "discover") {
            let before = self.devices.len();
            self.scan()?;
            self.tick()?;
            let reachable = self.devices.values().filter(|d| d.trouble.is_none() && d.answered).count();
            return Ok(Some(json!({
                "found": self.devices.len() - before,
                "devices": self.devices.len(),
                "reachable": reachable,
            })));
        }
        for eid in &call.entity_ids {
            let Some(key) = self.devices.values().find(|d| d.entity.id == *eid).map(|d| d.found.key.clone()) else {
                continue;
            };
            self.call_one(&key, &call)?;
        }
        Ok(None)
    }
}

export_plugin!(Cast);

#[cfg(test)]
mod tests {
    use super::*;

    fn txt(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn reads_mdns_answers() {
        let t = txt(&[
            ("id", "0d4f6b1c9a8e2f3b5c7d9e1f2a3b4c5d"),
            ("md", "Chromecast"),
            ("fn", "Living Room TV"),
            ("ca", "463365"),
        ]);
        let f = Found::from_mdns("Chromecast-0d4f", &t, &["fe80::1".into(), "192.168.1.50".into()], 8009).unwrap();
        assert_eq!(f.key, "0d4f6b1c9a8e2f3b5c7d9e1f2a3b4c5d");
        assert_eq!((f.name.as_str(), f.host.as_str(), f.port), ("Living Room TV", "192.168.1.50", 8009));
        assert_eq!(f.device_class(), Some("tv"));

        let t = txt(&[("id", "1A2B-3C"), ("md", "Google Nest Mini"), ("fn", "Kitchen speaker"), ("ca", "199172")]);
        let f = Found::from_mdns("x", &t, &["192.168.1.51".into()], 0).unwrap();
        assert_eq!((f.key.as_str(), f.port), ("1a2b3c", 8009));
        assert_eq!(f.device_class(), Some("speaker"));

        let t = txt(&[("id", "abc"), ("md", "Google Cast Group"), ("fn", "Downstairs")]);
        let f = Found::from_mdns("g", &t, &["192.168.1.51".into()], 32187).unwrap();
        assert!(f.group);
        assert_eq!((f.port, f.device_class()), (32187, Some("speaker")));

        assert_eq!(Found::from_mdns("x", &[], &[], 8009), None, "no address");
        let f = Found::from_mdns("Chromecast-Ultra-77", &[], &["10.0.0.9".into()], 8009).unwrap();
        assert_eq!(
            (f.key.as_str(), f.name.as_str(), f.device_class()),
            ("chromecastultra77", "Chromecast-Ultra-77", None)
        );
    }

    #[test]
    fn reads_typed_addresses() {
        assert_eq!(typed_host(" 192.168.1.40 "), Ok(Some("192.168.1.40".into())));
        assert_eq!(typed_host("tv.local:8009"), Ok(Some("tv.local".into())));
        assert_eq!(typed_host("[fe80::1]:8009"), Ok(Some("fe80::1".into())));
        assert_eq!(typed_host("fe80::1"), Ok(Some("fe80::1".into())));
        assert_eq!(typed_host(""), Ok(None));
        assert!(typed_host("192.168.1.40:8008").unwrap_err().contains("port 8009"));
        assert!(typed_host("http://tv/").is_err());
        assert_eq!(Found::typed("192.168.1.40").key, "host-192-168-1-40");
    }

    #[test]
    fn says_how_the_connection_is() {
        let (s, m) = connection(0, 0, &[]);
        assert_eq!(s, "needs_setup");
        assert!(m.contains("enter their addresses"), "{m}");
        let trouble = vec![("Kitchen".to_string(), "timed out".to_string())];
        assert_eq!(
            connection(0, 1, &trouble),
            ("unavailable", "The Cast device isn't answering. Kitchen: timed out.".into())
        );
        assert_eq!(connection(2, 2, &[]), ("connected", "Connected to 2 of 2 Cast devices.".into()));
        assert_eq!(
            connection(1, 2, &trouble),
            ("connected", "Connected to 1 of 2 Cast devices. Not answering: Kitchen. Kitchen: timed out.".into())
        );
        let pin = Error::Host(HostError::Denied(
            "192.168.1.50:8009 certificate changed (pinned 1..., got 2...); if you replaced the device, clear its pin"
                .into(),
        ));
        assert!(describe(&pin).contains("replace their certificate every few days"));
        assert!(describe(&pin).contains("accept a device's new certificate"));
        assert_eq!(describe(&Error::unavailable("connection refused")), "connection refused");
    }
}
