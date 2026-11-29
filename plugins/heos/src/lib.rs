//! Denon and Marantz HEOS speakers and receivers over the HEOS CLI: TCP port 1255, one
//! connection to any HEOS device reaches every player on the network.
//!
//! Commands are lines like `heos://player/get_volume?pid=1\r\n`; answers are JSON lines
//! `{"heos": {"command", "result", "message"}, "payload": ...}` with the details in the
//! message as `key=value&...`. A slow command first answers "command under process", then
//! again when it's done. After `system/register_for_change_events?enable=on` the device
//! also sends `event/...` lines when anything changes: play state, volume, what's playing,
//! its progress, repeat and shuffle, the list of players. Favorites (the sources) need the
//! device signed in to a HEOS account, which `system/sign_in` does with the account in the
//! settings, if there is one. Devices answer SSDP searches for
//! `urn:schemas-denon-com:device:ACT-Denon:1`, or are typed in.

use runewatt_plugin_sdk::lan::{TcpConn, search_ssdp};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use serde::Deserialize;
use std::collections::{BTreeMap, VecDeque};

const PORT: u16 = 1255;
const IO: Duration = Duration::from_secs(5);
const ST: &str = "urn:schemas-denon-com:device:ACT-Denon:1";
/// Pause, set volume, mute, previous, next, play media, volume steps, select source, stop,
/// play, shuffle, repeat.
const FEATURES: u32 = 1 | 4 | 8 | 16 | 32 | 512 | 1024 | 2048 | 4096 | 16384 | 32768 | 262144;
const VOLUME_STEP: u32 = 5;
const RETRY_MS: u64 = 30_000;
/// The favorites, as a music source.
const FAVORITES: &str = "1028";

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    /// A HEOS account, for the favorites.
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
}
fn yes() -> bool {
    true
}

/// `key=value&key=value` from a message, with `%XX` escapes undone.
pub fn qs(msg: &str) -> BTreeMap<String, String> {
    msg.split('&')
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (!k.is_empty()).then(|| (k.to_string(), unescape(v)))
        })
        .collect()
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// The characters HEOS wants escaped in a value: `&`, `=` and `%`.
pub fn escape(s: &str) -> String {
    s.replace('%', "%25").replace('&', "%26").replace('=', "%3D")
}

/// The CLI connection, with lines read ahead and events waiting to be handled.
struct Link {
    host: String,
    conn: TcpConn,
    buf: Vec<u8>,
    events: VecDeque<Value>,
}

impl Link {
    fn open(host: &str) -> Result<Link> {
        Ok(Link {
            host: host.to_string(),
            conn: TcpConn::connect(host, PORT, IO)?,
            buf: vec![],
            events: VecDeque::new(),
        })
    }

    /// The next whole line, waiting up to `wait` for one. None when none came.
    fn line(&mut self, wait: Duration) -> Result<Option<Value>> {
        loop {
            if let Some(i) = self.buf.iter().position(|b| *b == b'\n') {
                let raw: Vec<u8> = self.buf.drain(..=i).collect();
                let text = String::from_utf8_lossy(&raw);
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                match serde_json::from_str::<Value>(text) {
                    Ok(v) => return Ok(Some(v)),
                    Err(_) => continue,
                }
            }
            let chunk = self.conn.read(16384, wait)?;
            if chunk.is_empty() {
                return Ok(None);
            }
            self.buf.extend_from_slice(&chunk);
        }
    }

    /// Send `cmd` (`player/get_volume?pid=1`) and wait for its answer; events read on the
    /// way are kept for later.
    fn call(&mut self, cmd: &str) -> Result<Value> {
        self.conn.write(format!("heos://{cmd}\r\n").as_bytes())?;
        let want = cmd.split('?').next().unwrap_or(cmd);
        loop {
            let Some(v) = self.line(IO)? else { bail!("{} didn't answer {want}", self.host) };
            let command = v["heos"]["command"].as_str().unwrap_or("");
            if command.starts_with("event/") {
                self.events.push_back(v);
                continue;
            }
            if command != want {
                continue;
            }
            let msg = v["heos"]["message"].as_str().unwrap_or("");
            if msg.contains("command under process") {
                continue;
            }
            if v["heos"]["result"] == "fail" {
                let m = qs(msg);
                let text = m.get("text").cloned().unwrap_or_else(|| msg.to_string());
                bail!("{want}: {text}");
            }
            return Ok(v);
        }
    }
}

#[derive(Default)]
struct Now {
    /// `play`, `pause` or `stop`.
    state: String,
    volume: Option<u32>,
    mute: bool,
    media: Value,
    position_ms: Option<u64>,
    duration_ms: Option<u64>,
    /// `off`, `on_all` or `on_one`.
    repeat: String,
    shuffle: bool,
}

struct Player {
    name: String,
    entity: Entity,
    now: Now,
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

impl Player {
    fn attrs(&self, favorites: &[String]) -> Value {
        let n = &self.now;
        let mut a = json!({
            "device_class": "speaker",
            "source_list": favorites,
            "shuffle": n.shuffle,
            "repeat": match n.repeat.as_str() { "on_all" => "all", "on_one" => "one", _ => "off" },
        });
        if let Some(v) = n.volume {
            a["volume_level"] = json!(v as f64 / 100.0);
            a["is_volume_muted"] = json!(n.mute);
        }
        if n.state != "stop" {
            let m = &n.media;
            if let Some(t) = text(m, "song") {
                a["media_title"] = json!(t);
                a["media_content_type"] = json!("music");
            }
            for (k, attr) in
                [("artist", "media_artist"), ("album", "media_album_name"), ("image_url", "media_image_url")]
            {
                if let Some(t) = text(m, k) {
                    a[attr] = json!(t);
                }
            }
            if let Some(s) = text(m, "station") {
                a["source"] = json!(s);
            }
            if let Some(p) = n.position_ms {
                a["media_position"] = json!(p / 1000);
            }
            if let Some(d) = n.duration_ms.filter(|d| *d > 0) {
                a["media_duration"] = json!(d / 1000);
            }
        }
        a
    }

    fn show(&mut self, favorites: &[String]) -> Result<()> {
        let state = match self.now.state.as_str() {
            "play" => "playing",
            "pause" => "paused",
            "stop" => "idle",
            _ => "on",
        };
        let a = self.attrs(favorites);
        self.entity.set(state, a)?;
        Ok(())
    }
}

struct Heos {
    cfg: Cfg,
    link: Option<Link>,
    players: BTreeMap<i64, Player>,
    favorites: Vec<String>,
    retry_at: u64,
    /// Said that it can't reach a HEOS device, until it can again.
    trouble: bool,
}

impl Heos {
    /// A command on the open connection. A failure that isn't the device's answer closes
    /// it, to be opened again.
    fn cmd(&mut self, c: &str) -> Result<Value> {
        let Some(link) = self.link.as_mut() else { bail!("not connected to a HEOS device") };
        match link.call(c) {
            Ok(v) => Ok(v),
            Err(e) if e.to_string().starts_with(c.split('?').next().unwrap_or(c)) => Err(e),
            Err(e) => {
                self.lost(&e.to_string());
                Err(e)
            }
        }
    }

    fn msg(&mut self, c: &str) -> Result<BTreeMap<String, String>> {
        let v = self.cmd(c)?;
        Ok(qs(v["heos"]["message"].as_str().unwrap_or("")))
    }

    fn lost(&mut self, why: &str) {
        if let Some(l) = self.link.take() {
            warn!("lost the HEOS connection to {}: {why}", l.host);
        }
        for p in self.players.values_mut() {
            let _ = p.entity.unavailable();
        }
        self.retry_at = timers::now_ms() + 5_000;
    }

    fn candidates(&self) -> Vec<String> {
        let mut hosts: Vec<String> =
            self.cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        if self.cfg.discover {
            match search_ssdp(ST, Duration::from_secs(3)) {
                Ok(found) => hosts.extend(found.into_iter().map(|r| r.address)),
                Err(e) => warn!("looking for HEOS devices: {e}"),
            }
        }
        let mut seen = vec![];
        hosts.retain(|h| {
            let new = !seen.contains(h);
            seen.push(h.clone());
            new
        });
        hosts
    }

    fn connect(&mut self) -> Result<()> {
        let hosts = self.candidates();
        if hosts.is_empty() {
            bail!("no HEOS device found on the network; add one's address in the settings");
        }
        let mut last = None;
        for h in hosts {
            match Link::open(&h) {
                Ok(l) => {
                    self.link = Some(l);
                    last = None;
                    break;
                }
                Err(e) => last = Some(format!("{h}: {e}")),
            }
        }
        if let Some(e) = last {
            bail!("{e}");
        }
        self.cmd("system/register_for_change_events?enable=on")?;
        if !self.cfg.username.trim().is_empty() {
            let c = format!("system/sign_in?un={}&pw={}", escape(self.cfg.username.trim()), escape(&self.cfg.password));
            if let Err(e) = self.cmd(&c) {
                warn!("couldn't sign in to the HEOS account {}: {e}", self.cfg.username.trim());
            }
        }
        self.players()?;
        self.load_favorites();
        let pids: Vec<i64> = self.players.keys().copied().collect();
        for pid in pids {
            self.refresh(pid)?;
        }
        if std::mem::take(&mut self.trouble) {
            info!("reaching HEOS devices again");
        }
        let host = self.link.as_ref().map(|l| l.host.clone()).unwrap_or_default();
        info!("connected to HEOS through {host}: {} players, {} favorites", self.players.len(), self.favorites.len());
        Ok(())
    }

    /// Read the players, adding new ones.
    fn players(&mut self) -> Result<()> {
        let v = self.cmd("player/get_players")?;
        let list = v["payload"].as_array().cloned().unwrap_or_default();
        for p in &list {
            let Some(pid) = p["pid"].as_i64() else { continue };
            let name = text(p, "name").unwrap_or_else(|| format!("HEOS {pid}"));
            if let Some(known) = self.players.get_mut(&pid) {
                known.name = name;
                continue;
            }
            let model = text(p, "model").unwrap_or_else(|| "HEOS".into());
            let maker = if model.starts_with("Marantz") { "Marantz" } else { "Denon" };
            let mut dev = DeviceInfo::new(format!("heos:{pid}"), &name)
                .manufacturer(maker)
                .model(&model)
                .sw_version(text(p, "version").unwrap_or_default());
            if let Some(s) = text(p, "serial") {
                dev = dev.serial_number(s);
            }
            let entity = Entity::register(
                EntityDescription::new("media_player", format!("heos-{pid}"))
                    .name(&name)
                    .device(&dev)
                    .device_class("speaker")
                    .features(FEATURES),
                "unknown",
                json!({}),
            )?;
            info!("HEOS player {name} ({model})");
            self.players.insert(pid, Player { name, entity, now: Now::default() });
        }
        let present: Vec<i64> = list.iter().filter_map(|p| p["pid"].as_i64()).collect();
        for (pid, p) in self.players.iter_mut() {
            if !present.contains(pid) {
                p.entity.unavailable()?;
            }
        }
        Ok(())
    }

    fn load_favorites(&mut self) {
        match self.cmd(&format!("browse/browse?sid={FAVORITES}")) {
            Ok(v) => {
                let list = v["payload"].as_array().cloned().unwrap_or_default();
                self.favorites = list.iter().filter_map(|f| text(f, "name")).collect();
            }
            Err(e) => {
                if self.favorites.is_empty() {
                    debug!("no HEOS favorites: {e}");
                }
                self.favorites.clear();
            }
        }
    }

    fn refresh(&mut self, pid: i64) -> Result<()> {
        let state = self.msg(&format!("player/get_play_state?pid={pid}"))?;
        let volume = self.msg(&format!("player/get_volume?pid={pid}"))?;
        let mute = self.msg(&format!("player/get_mute?pid={pid}"))?;
        let media = self.cmd(&format!("player/get_now_playing_media?pid={pid}"))?;
        let mode = self.msg(&format!("player/get_play_mode?pid={pid}"))?;
        let Some(p) = self.players.get_mut(&pid) else { return Ok(()) };
        let n = &mut p.now;
        n.state = state.get("state").cloned().unwrap_or_default();
        n.volume = volume.get("level").and_then(|l| l.parse().ok());
        n.mute = mute.get("state").is_some_and(|s| s == "on");
        n.media = media["payload"].clone();
        n.repeat = mode.get("repeat").cloned().unwrap_or_default();
        n.shuffle = mode.get("shuffle").is_some_and(|s| s == "on");
        p.show(&self.favorites)
    }

    /// Handle whatever the device sent since last time.
    fn drain(&mut self) -> Result<()> {
        loop {
            let next = match self.link.as_mut() {
                None => return Ok(()),
                Some(l) => match l.events.pop_front() {
                    Some(e) => Some(e),
                    None => match l.line(Duration::ZERO) {
                        Ok(v) => v,
                        Err(e) => {
                            self.lost(&e.to_string());
                            return Ok(());
                        }
                    },
                },
            };
            let Some(ev) = next else { return Ok(()) };
            if let Err(e) = self.event(&ev) {
                debug!("HEOS event {}: {e}", ev["heos"]["command"]);
            }
        }
    }

    fn event(&mut self, ev: &Value) -> Result<()> {
        let command = ev["heos"]["command"].as_str().unwrap_or("");
        let m = qs(ev["heos"]["message"].as_str().unwrap_or(""));
        let pid = m.get("pid").and_then(|p| p.parse::<i64>().ok());
        match command {
            "event/players_changed" => {
                self.players()?;
                let pids: Vec<i64> = self.players.keys().copied().collect();
                for pid in pids {
                    self.refresh(pid)?;
                }
                return Ok(());
            }
            "event/sources_changed" | "event/user_changed" => {
                self.load_favorites();
                for p in self.players.values_mut() {
                    p.show(&self.favorites)?;
                }
                return Ok(());
            }
            "event/player_now_playing_changed" => {
                if let Some(pid) = pid {
                    let media = self.cmd(&format!("player/get_now_playing_media?pid={pid}"))?;
                    if let Some(p) = self.players.get_mut(&pid) {
                        p.now.media = media["payload"].clone();
                        p.now.position_ms = None;
                        p.now.duration_ms = None;
                    }
                }
            }
            _ => {}
        }
        let Some(p) = pid.and_then(|pid| self.players.get_mut(&pid)) else { return Ok(()) };
        let n = &mut p.now;
        match command {
            "event/player_state_changed" => n.state = m.get("state").cloned().unwrap_or_default(),
            "event/player_volume_changed" => {
                n.volume = m.get("level").and_then(|l| l.parse().ok()).or(n.volume);
                n.mute = m.get("mute").map_or(n.mute, |s| s == "on");
            }
            "event/player_now_playing_progress" => {
                n.position_ms = m.get("cur_pos").and_then(|v| v.parse().ok());
                n.duration_ms = m.get("duration").and_then(|v| v.parse().ok());
            }
            "event/repeat_mode_changed" => n.repeat = m.get("repeat").cloned().unwrap_or_default(),
            "event/shuffle_mode_changed" => n.shuffle = m.get("shuffle").is_some_and(|s| s == "on"),
            "event/player_now_playing_changed" => {}
            _ => return Ok(()),
        }
        p.show(&self.favorites)
    }

    fn tick(&mut self) -> Result<()> {
        if self.link.is_none() {
            if timers::now_ms() < self.retry_at {
                return Ok(());
            }
            if let Err(e) = self.connect() {
                self.link = None;
                self.retry_at = timers::now_ms() + RETRY_MS;
                if !self.trouble {
                    warn!("can't reach a HEOS device: {e}");
                    self.trouble = true;
                }
                for p in self.players.values_mut() {
                    p.entity.unavailable()?;
                }
            }
            return Ok(());
        }
        self.drain()
    }
}

impl Plugin for Heos {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no device addresses are set: turn discovery on or add an address");
        }
        let mut me = Heos { cfg, link: None, players: BTreeMap::new(), favorites: vec![], retry_at: 0, trouble: false };
        me.tick()?;
        timers::every("tick", Duration::from_secs(1))?;
        timers::every("heartbeat", Duration::from_secs(30))?;
        timers::every("favorites", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "heartbeat" if self.link.is_some() => {
                let _ = self.cmd("system/heart_beat");
                self.drain()
            }
            "favorites" if self.link.is_some() => {
                self.load_favorites();
                for p in self.players.values_mut() {
                    p.show(&self.favorites)?;
                }
                Ok(())
            }
            "tick" => self.tick(),
            _ => Ok(()),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        for eid in &call.entity_ids {
            let Some(pid) = self.players.iter().find(|(_, p)| p.entity.id == *eid).map(|(pid, _)| *pid) else {
                continue;
            };
            let state = self.players[&pid].now.state.clone();
            let set_state = |s: &str| format!("player/set_play_state?pid={pid}&state={s}");
            let c = match call.service.as_str() {
                "media_play" => set_state("play"),
                "media_pause" => set_state("pause"),
                "media_stop" => set_state("stop"),
                "media_play_pause" => set_state(if state == "play" { "pause" } else { "play" }),
                "media_next_track" => format!("player/play_next?pid={pid}"),
                "media_previous_track" => format!("player/play_previous?pid={pid}"),
                "volume_set" => {
                    let level = call
                        .data
                        .get("volume_level")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| Error::invalid("volume_set needs `volume_level` (0 to 1)"))?;
                    format!("player/set_volume?pid={pid}&level={}", (level.clamp(0.0, 1.0) * 100.0).round() as u32)
                }
                "volume_up" => format!("player/volume_up?pid={pid}&step={VOLUME_STEP}"),
                "volume_down" => format!("player/volume_down?pid={pid}&step={VOLUME_STEP}"),
                "volume_mute" => {
                    let mute = call
                        .data
                        .get("is_volume_muted")
                        .and_then(Value::as_bool)
                        .ok_or_else(|| Error::invalid("volume_mute needs `is_volume_muted`"))?;
                    format!("player/set_mute?pid={pid}&state={}", if mute { "on" } else { "off" })
                }
                "shuffle_set" => {
                    let on = call
                        .data
                        .get("shuffle")
                        .and_then(Value::as_bool)
                        .ok_or_else(|| Error::invalid("shuffle_set needs `shuffle`"))?;
                    format!("player/set_play_mode?pid={pid}&shuffle={}", if on { "on" } else { "off" })
                }
                "repeat_set" => {
                    let r = match call.str("repeat") {
                        Some("all") => "on_all",
                        Some("one") => "on_one",
                        Some("off") => "off",
                        _ => bail!("repeat_set needs `repeat`: off, all or one"),
                    };
                    format!("player/set_play_mode?pid={pid}&repeat={r}")
                }
                "select_source" => {
                    let want = call.str("source").ok_or_else(|| Error::invalid("select_source needs `source`"))?;
                    let i = self
                        .favorites
                        .iter()
                        .position(|f| f.eq_ignore_ascii_case(want))
                        .ok_or_else(|| Error::invalid(format!("no HEOS favorite \"{want}\"")))?;
                    format!("browse/play_preset?pid={pid}&preset={}", i + 1)
                }
                "play_media" => {
                    let url = call
                        .str("media_content_id")
                        .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                        .ok_or_else(|| Error::invalid("play_media needs an http(s) URL as `media_content_id`"))?;
                    // The url goes last and as it is: HEOS reads the rest of the line.
                    format!("browse/play_stream?pid={pid}&url={url}")
                }
                _ => return Err(call.unsupported()),
            };
            self.cmd(&c)?;
            debug!("{} {}", self.players[&pid].name, call.service);
        }
        // The device answers with events; take them in now rather than at the next tick.
        self.drain()?;
        Ok(None)
    }
}

export_plugin!(Heos);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_messages() {
        let m = qs("pid=123&level=30&mute=off");
        assert_eq!(m["pid"], "123");
        assert_eq!(m["level"], "30");
        assert_eq!(qs("pid=1&text=Rock%20%26%20Roll%3D")["text"], "Rock & Roll=");
        assert_eq!(qs("signed_in&un=me@example.com")["un"], "me@example.com");
        assert!(qs("signed_in&un=x").contains_key("signed_in"));
        assert_eq!(escape("a&b=c%"), "a%26b%3Dc%25");
        assert_eq!(unescape("100%"), "100%");
    }
}
