//! Kodi media centers over JSON-RPC: `POST /jsonrpc` on the web server's port (8080 unless
//! changed), with the web server's username and password when one is set.
//!
//! `Application.GetProperties` gives volume and mute, `Player.GetActivePlayers` whether
//! something plays, `Player.GetProperties` its speed (0 is paused), time, shuffle and repeat,
//! and `Player.GetItem` what it is. Commands are `Player.PlayPause`, `Player.Stop`,
//! `Player.GoTo`, `Player.Seek`, `Player.Open`, `Application.SetVolume`, `Application.SetMute`
//! and `Input.*`. Kodi only answers when Settings › Services › Control › "Allow remote control
//! via HTTP" is on; it then advertises `_xbmc-jsonrpc-h._tcp` over mDNS.

use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::util::{base64_encode, percent_encode};
use serde::Deserialize;
use std::collections::BTreeMap;

const MDNS: &str = "_xbmc-jsonrpc-h._tcp.local.";
const PORT: u16 = 8080;
const TIMEOUT: Duration = Duration::from_secs(5);
/// Polls in a row a box can miss before it shows as off (Kodi closed or the box asleep).
const MISSES: u32 = 3;
/// Pause, seek, volume set, mute, previous, next, play media, volume step, stop, play, shuffle,
/// repeat.
const FEATURES: u32 = 1 | 2 | 4 | 8 | 16 | 32 | 512 | 1024 | 4096 | 16384 | 32768 | 262144;
/// Remote buttons `kodi.send_key` takes, and the `Input.*` method each one calls.
const KEYS: &[(&str, &str)] = &[
    ("up", "Input.Up"),
    ("down", "Input.Down"),
    ("left", "Input.Left"),
    ("right", "Input.Right"),
    ("select", "Input.Select"),
    ("back", "Input.Back"),
    ("home", "Input.Home"),
    ("info", "Input.Info"),
    ("menu", "Input.ContextMenu"),
    ("osd", "Input.ShowOSD"),
];
/// Typed addresses not answering yet are tried again this often; mDNS every tenth time.
const RETRY: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    5
}

/// `http://host:8080` from what was typed: `192.168.1.5`, `kodi.lan:8081`, `https://kodi.home/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let (scheme, rest) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            (s.to_ascii_lowercase(), r)
        }
        Some(_) => return None,
        None => ("http".to_string(), h),
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    let bare = !h.contains("://");
    let has_port = authority.rsplit_once(':').is_some_and(|(_, p)| p.chars().all(|c| c.is_ascii_digit()))
        && !authority.ends_with(']');
    let authority = if bare && !has_port { format!("{authority}:{PORT}") } else { authority.to_string() };
    Some(format!("{scheme}://{authority}"))
}

/// A slug for ids: lowercase letters and digits joined by `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').chars().take(48).collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = b.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A picture the browser can load for Kodi's `image://…/` thumbnail. Scraped art wraps the
/// address it came from, which is used as is; local art comes through Kodi's `/image/`, which
/// only works without a password (a browser can't send it).
pub fn picture(thumb: &str, base: &str, open: bool) -> Option<String> {
    let inner = thumb.strip_prefix("image://")?.trim_end_matches('/');
    let url = percent_decode(inner);
    if url.starts_with("http://") || url.starts_with("https://") {
        return Some(url);
    }
    open.then(|| format!("{base}/image/{}", percent_encode(thumb)))
}

/// Seconds in a Kodi time: `{hours, minutes, seconds, milliseconds}`.
pub fn seconds(t: &Value) -> Option<f64> {
    let part = |k: &str| t[k].as_f64().unwrap_or(0.0);
    t.is_object()
        .then(|| part("hours") * 3600.0 + part("minutes") * 60.0 + part("seconds") + part("milliseconds") / 1000.0)
}

/// The time `Player.Seek` takes.
pub fn kodi_time(s: f64) -> Value {
    let ms = (s.max(0.0) * 1000.0).round() as u64;
    json!({ "hours": ms / 3_600_000, "minutes": ms / 60_000 % 60, "seconds": ms / 1000 % 60, "milliseconds": ms % 1000 })
}

/// The player's state and media attributes from `Player.GetProperties` and `Player.GetItem`.
pub fn playing(kind: &str, props: &Value, item: &Value, base: &str, open: bool) -> (&'static str, Value) {
    let state = if props["speed"].as_f64() == Some(0.0) { "paused" } else { "playing" };
    let mut a = json!({});
    let typ = item["type"].as_str().unwrap_or("unknown");
    a["media_content_type"] = json!(match typ {
        "movie" => "movie",
        "episode" => "episode",
        "song" => "music",
        "channel" => "channel",
        "musicvideo" => "video",
        "picture" => "image",
        _ if kind == "audio" => "music",
        _ => "video",
    });
    let title = item["title"].as_str().filter(|t| !t.is_empty()).or(item["label"].as_str());
    if let Some(t) = title {
        a["media_title"] = json!(t);
    }
    if typ == "channel"
        && let Some(c) = item["label"].as_str()
    {
        a["media_channel"] = json!(c);
    }
    if let Some(s) = item["showtitle"].as_str().filter(|s| !s.is_empty()) {
        a["media_series_title"] = json!(s);
    }
    if let Some(n) = item["season"].as_i64().filter(|n| *n >= 0 && typ == "episode") {
        a["media_season"] = json!(n.to_string());
    }
    if let Some(n) = item["episode"].as_i64().filter(|n| *n >= 0 && typ == "episode") {
        a["media_episode"] = json!(n.to_string());
    }
    let artists: Vec<&str> = item["artist"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !artists.is_empty() {
        a["media_artist"] = json!(artists.join(", "));
    }
    if let Some(n) = item["album"].as_str().filter(|s| !s.is_empty()) {
        a["media_album_name"] = json!(n);
    }
    if let Some(d) = seconds(&props["totaltime"]).filter(|d| *d > 0.0) {
        a["media_duration"] = json!(d.round());
    }
    if let Some(p) = seconds(&props["time"]) {
        a["media_position"] = json!(p.round());
    }
    if let Some(s) = props["shuffled"].as_bool() {
        a["shuffle"] = json!(s);
    }
    if let Some(r) = props["repeat"].as_str() {
        a["repeat"] = json!(r);
    }
    let thumb = [&item["thumbnail"], &item["art"]["poster"], &item["art"]["thumb"]]
        .into_iter()
        .filter_map(|v| v.as_str())
        .find_map(|t| picture(t, base, open));
    if let Some(p) = thumb {
        a["entity_picture"] = json!(p);
    }
    (state, a)
}

struct Kodi {
    base: String,
    name: String,
    entity: Entity,
    /// The playing player's id and type (`video`, `audio`).
    player: Option<(i64, String)>,
    misses: u32,
}

struct KodiPlugin {
    cfg: Cfg,
    auth: Option<String>,
    /// By the slug of the address.
    boxes: BTreeMap<String, Kodi>,
    ticks: u32,
}

fn rpc(base: &str, auth: Option<&str>, method: &str, params: Value) -> Result<Value> {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let mut r = Request::post(format!("{base}/jsonrpc")).timeout(TIMEOUT).json(&body)?;
    if let Some(a) = auth {
        r = r.header("Authorization", a);
    }
    let resp = r.send_lan(Trust::TrustOnFirstUse)?;
    if resp.status == 401 {
        return Err(Error::invalid(format!(
            "Kodi at {base} wants its web server's username and password (Settings › Services › Control)"
        )));
    }
    let v: Value = resp.error_for_status()?.json()?;
    if let Some(e) = v.get("error") {
        bail!("Kodi {method}: {}", e["message"].as_str().unwrap_or("failed"));
    }
    Ok(v["result"].clone())
}

impl Kodi {
    fn call(&self, auth: Option<&str>, method: &str, params: Value) -> Result<Value> {
        rpc(&self.base, auth, method, params)
    }

    fn poll(&mut self, auth: Option<&str>, open: bool) -> Result<()> {
        let app = self.call(auth, "Application.GetProperties", json!({ "properties": ["volume", "muted"] }))?;
        let players = self.call(auth, "Player.GetActivePlayers", json!({}))?;
        let list = players.as_array().cloned().unwrap_or_default();
        // A slideshow over music: show the music.
        let pick =
            list.iter().find(|p| p["type"] == "video").or(list.iter().find(|p| p["type"] == "audio")).or(list.first());
        self.player = pick.and_then(|p| Some((p["playerid"].as_i64()?, p["type"].as_str().unwrap_or("").to_string())));
        let (state, mut a) = match &self.player {
            Some((id, kind)) => {
                let props = self.call(
                    auth,
                    "Player.GetProperties",
                    json!({ "playerid": id, "properties": ["speed", "time", "totaltime", "shuffled", "repeat"] }),
                )?;
                let item = self.call(
                    auth,
                    "Player.GetItem",
                    json!({ "playerid": id, "properties": ["title", "artist", "album", "showtitle", "season", "episode", "thumbnail", "art"] }),
                )?;
                playing(kind, &props, &item["item"], &self.base, open)
            }
            None => ("idle", json!({})),
        };
        a["app_name"] = json!("Kodi");
        if let Some(v) = app["volume"].as_f64() {
            a["volume_level"] = json!(v / 100.0);
        }
        if let Some(m) = app["muted"].as_bool() {
            a["is_volume_muted"] = json!(m);
        }
        self.entity.set(state, a)?;
        Ok(())
    }

    fn player_id(&self) -> Result<i64> {
        self.player
            .as_ref()
            .map(|(id, _)| *id)
            .ok_or_else(|| Error::msg(format!("nothing is playing on {}", self.name)))
    }
}

impl KodiPlugin {
    fn auth(&self) -> Option<&str> {
        self.auth.as_deref()
    }

    fn open(&self) -> bool {
        self.auth.is_none()
    }

    fn add(&mut self, base: &str) -> Result<()> {
        let key = slug(base.split_once("://").map_or(base, |(_, r)| r));
        if self.boxes.contains_key(&key) {
            return Ok(());
        }
        let app = rpc(base, self.auth(), "Application.GetProperties", json!({ "properties": ["name", "version"] }))?;
        let labels = rpc(base, self.auth(), "XBMC.GetInfoLabels", json!({ "labels": ["System.FriendlyName"] }))
            .unwrap_or_default();
        let name = labels["System.FriendlyName"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or("Kodi")
            .to_string();
        let v = &app["version"];
        let version = match (v["major"].as_u64(), v["minor"].as_u64()) {
            (Some(a), Some(b)) => format!("{a}.{b}"),
            _ => String::new(),
        };
        let dev = DeviceInfo::new(format!("kodi:{key}"), &name)
            .manufacturer("Team Kodi")
            .model(app["name"].as_str().unwrap_or("Kodi"))
            .sw_version(version.clone());
        let entity = Entity::register(
            EntityDescription::new("media_player", format!("kodi-{key}")).name(&name).device(&dev).features(FEATURES),
            "unknown",
            json!({}),
        )?;
        info!("Kodi {version} \"{name}\" at {base}");
        let mut k = Kodi { base: base.to_string(), name, entity, player: None, misses: 0 };
        let (auth, open) = (self.auth.clone(), self.open());
        if let Err(e) = k.poll(auth.as_deref(), open) {
            warn!("{base}: {e}");
        }
        self.boxes.insert(key, k);
        Ok(())
    }

    /// Adds what answers; the first trouble with a typed address, for settings to show.
    fn scan(&mut self, mdns: bool) -> Option<Error> {
        let mut bases: Vec<String> = self.cfg.hosts.iter().filter_map(|h| base_url(h)).collect();
        if mdns && self.cfg.discover {
            match browse_mdns(MDNS, Duration::from_secs(3)) {
                Ok(found) => {
                    for s in found {
                        let Some(ip) = s.addresses.first() else { continue };
                        let port = if s.port == 0 { PORT } else { s.port };
                        bases.push(if ip.contains(':') {
                            format!("http://[{ip}]:{port}")
                        } else {
                            format!("http://{ip}:{port}")
                        });
                    }
                }
                Err(e) => warn!("looking for Kodi: {e}"),
            }
        }
        bases.dedup();
        let mut first = None;
        for b in bases {
            if let Err(e) = self.add(&b) {
                warn!("{b}: {e}");
                first.get_or_insert(e);
            }
        }
        first
    }

    fn refresh(&mut self) -> Result<()> {
        let (auth, open) = (self.auth.clone(), self.open());
        for k in self.boxes.values_mut() {
            match k.poll(auth.as_deref(), open) {
                Ok(()) => {
                    if k.misses >= MISSES {
                        info!("{} at {} answers again", k.name, k.base);
                    }
                    k.misses = 0;
                }
                Err(e) => {
                    k.misses += 1;
                    if k.misses == MISSES {
                        info!("{} at {} isn't answering, so it shows as off: {e}", k.name, k.base);
                        k.player = None;
                        k.entity.set("off", json!({ "app_name": "Kodi" }))?;
                    }
                }
            }
        }
        Ok(())
    }

    fn find(&self, entity_id: &str) -> Option<&Kodi> {
        self.boxes.values().find(|k| k.entity.id == entity_id)
    }

    fn targets(&self, call: &ServiceCall) -> Vec<String> {
        if call.entity_ids.is_empty() {
            self.boxes.values().map(|k| k.entity.id.clone()).collect()
        } else {
            call.entity_ids.clone()
        }
    }

    fn media(&mut self, call: &ServiceCall, eid: &str) -> Result<()> {
        let auth = self.auth.clone();
        let auth = auth.as_deref();
        let Some(k) = self.find(eid) else { return Ok(()) };
        let rpc = |method: &str, params: Value| k.call(auth, method, params).map(|_| ());
        match call.service.as_str() {
            "media_play" => rpc("Player.PlayPause", json!({ "playerid": k.player_id()?, "play": true }))?,
            "media_pause" => rpc("Player.PlayPause", json!({ "playerid": k.player_id()?, "play": false }))?,
            "media_play_pause" => rpc("Player.PlayPause", json!({ "playerid": k.player_id()?, "play": "toggle" }))?,
            "media_stop" => rpc("Player.Stop", json!({ "playerid": k.player_id()? }))?,
            "media_next_track" => rpc("Player.GoTo", json!({ "playerid": k.player_id()?, "to": "next" }))?,
            "media_previous_track" => rpc("Player.GoTo", json!({ "playerid": k.player_id()?, "to": "previous" }))?,
            "media_seek" => {
                let at = call.f64("seek_position").ok_or_else(|| Error::invalid("media_seek needs `seek_position`"))?;
                rpc("Player.Seek", json!({ "playerid": k.player_id()?, "value": { "time": kodi_time(at) } }))?
            }
            "volume_set" => {
                let v = call.f64("volume_level").ok_or_else(|| Error::invalid("volume_set needs `volume_level`"))?;
                rpc("Application.SetVolume", json!({ "volume": (v.clamp(0.0, 1.0) * 100.0).round() as u64 }))?
            }
            "volume_up" => rpc("Application.SetVolume", json!({ "volume": "increment" }))?,
            "volume_down" => rpc("Application.SetVolume", json!({ "volume": "decrement" }))?,
            "volume_mute" => {
                rpc("Application.SetMute", json!({ "mute": call.bool("is_volume_muted").unwrap_or(true) }))?
            }
            "shuffle_set" => {
                let s = call.bool("shuffle").ok_or_else(|| Error::invalid("shuffle_set needs `shuffle`"))?;
                rpc("Player.SetShuffle", json!({ "playerid": k.player_id()?, "shuffle": s }))?
            }
            "repeat_set" => {
                let r = call.str("repeat").filter(|r| ["off", "one", "all"].contains(r));
                let r = r.ok_or_else(|| Error::invalid("repeat_set needs `repeat`: off, one or all"))?;
                rpc("Player.SetRepeat", json!({ "playerid": k.player_id()?, "repeat": r }))?
            }
            "play_media" => {
                let id = call
                    .str("media_content_id")
                    .ok_or_else(|| Error::invalid("play_media needs `media_content_id`"))?;
                let kind = call.str("media_content_type").unwrap_or("");
                let item = match id.trim().parse::<i64>() {
                    Ok(n) if kind.eq_ignore_ascii_case("channel") => json!({ "channelid": n }),
                    _ => json!({ "file": id }),
                };
                rpc("Player.Open", json!({ "item": item }))?
            }
            _ => return Err(call.unsupported()),
        }
        Ok(())
    }
}

impl Plugin for KodiPlugin {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no addresses are set: turn discovery on or add an address");
        }
        if let Some(bad) = cfg.hosts.iter().find(|h| !h.trim().is_empty() && base_url(h).is_none()) {
            return Err(Error::invalid(format!("{bad:?} isn't a Kodi address (like 192.168.1.5 or kodi.lan:8080)")));
        }
        let auth = (!cfg.password.is_empty()).then(|| {
            let user = if cfg.username.trim().is_empty() { "kodi" } else { cfg.username.trim() };
            format!("Basic {}", base64_encode(format!("{user}:{}", cfg.password).as_bytes()))
        });
        let mut me = KodiPlugin { cfg, auth, boxes: BTreeMap::new(), ticks: 0 };
        // A wrong password is a settings problem: say so now rather than as a quiet log line.
        if let Some(e) = me.scan(true)
            && me.boxes.is_empty()
            && e.to_string().contains("username and password")
        {
            return Err(e);
        }
        info!("{} Kodi boxes", me.boxes.len());
        ServiceDef::new("kodi", "send_key")
            .description("Press a remote button: up, down, left, right, select, back, home, info, menu or osd.")
            .schema(json!({ "type": "object", "required": ["key"], "properties": {
                "key": { "type": "string", "enum": KEYS.iter().map(|(k, _)| *k).collect::<Vec<_>>() } } }))
            .register()?;
        ServiceDef::new("kodi", "notify")
            .description("Show a notification on the screen.")
            .schema(json!({ "type": "object", "required": ["message"], "properties": {
                "message": { "type": "string" }, "title": { "type": "string" },
                "seconds": { "type": "number", "minimum": 1, "maximum": 60 } } }))
            .register()?;
        ServiceDef::new("kodi", "call_method")
            .description(
                "Call any Kodi JSON-RPC method (like Input.ExecuteAction or VideoLibrary.Scan) and return its result.",
            )
            .schema(json!({ "type": "object", "required": ["method"], "properties": {
                "method": { "type": "string" }, "params": { "type": "object" } } }))
            .register()?;
        ServiceDef::new("kodi", "discover").description("Look for Kodi on the network again.").register()?;
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("discover", RETRY)?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            self.ticks = self.ticks.wrapping_add(1);
            self.scan(self.ticks.is_multiple_of(10));
            return Ok(());
        }
        self.refresh()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("kodi", "discover") {
            let before = self.boxes.len();
            self.scan(true);
            return Ok(Some(json!({ "found": self.boxes.len() - before, "boxes": self.boxes.len() })));
        }
        let auth = self.auth.clone();
        let auth = auth.as_deref();
        if call.is("kodi", "call_method") {
            let method = call.str("method").ok_or_else(|| Error::invalid("kodi.call_method needs `method`"))?;
            let params = call.data.get("params").cloned().unwrap_or(json!({}));
            let mut out = serde_json::Map::new();
            for eid in self.targets(&call) {
                let Some(k) = self.find(&eid) else { continue };
                out.insert(eid.clone(), k.call(auth, method, params.clone())?);
            }
            let _ = self.refresh();
            return Ok(Some(Value::Object(out)));
        }
        for eid in self.targets(&call) {
            let Some(k) = self.find(&eid) else { continue };
            match (call.domain.as_str(), call.service.as_str()) {
                ("kodi", "send_key") => {
                    let want = call.str("key").ok_or_else(|| Error::invalid("kodi.send_key needs `key`"))?;
                    let (_, method) = KEYS
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(want))
                        .ok_or_else(|| Error::invalid(format!("unknown key \"{want}\"")))?;
                    k.call(auth, method, json!({}))?;
                }
                ("kodi", "notify") => {
                    let msg = call.str("message").ok_or_else(|| Error::invalid("kodi.notify needs `message`"))?;
                    let ms = (call.f64("seconds").unwrap_or(5.0).clamp(1.0, 60.0) * 1000.0).round() as u64;
                    let title = call.str("title").unwrap_or("Runewatt");
                    k.call(auth, "GUI.ShowNotification", json!({ "title": title, "message": msg, "displaytime": ms }))?;
                }
                ("media_player", _) => self.media(&call, &eid)?,
                _ => return Err(call.unsupported()),
            }
        }
        // Kodi takes a moment; show what it says now and let the next poll catch up.
        let _ = self.refresh();
        Ok(None)
    }
}

export_plugin!(KodiPlugin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.5").as_deref(), Some("http://192.168.1.5:8080"));
        assert_eq!(base_url("kodi.lan:8081").as_deref(), Some("http://kodi.lan:8081"));
        assert_eq!(base_url("https://kodi.home/").as_deref(), Some("https://kodi.home"));
        assert_eq!(base_url("[fd00::5]").as_deref(), Some("http://[fd00::5]:8080"));
        assert_eq!(base_url("smb://x"), None);
        assert_eq!(slug("192.168.1.5:8080"), "192_168_1_5_8080");
    }

    #[test]
    fn times_and_pictures() {
        let t = json!({ "hours": 1, "minutes": 2, "seconds": 3, "milliseconds": 500 });
        assert_eq!(seconds(&t), Some(3723.5));
        assert_eq!(kodi_time(3723.5), t);
        let web = "image://https%3a%2f%2fimage.tmdb.org%2ft%2fp%2foriginal%2fx.jpg/";
        assert_eq!(picture(web, "http://k:8080", false).as_deref(), Some("https://image.tmdb.org/t/p/original/x.jpg"));
        let local = "image://%2fstorage%2fposter.jpg/";
        assert_eq!(picture(local, "http://k:8080", false), None);
        assert_eq!(
            picture(local, "http://k:8080", true).as_deref(),
            Some("http://k:8080/image/image%3A%2F%2F%252fstorage%252fposter.jpg%2F")
        );
        assert_eq!(picture("", "", true), None);
    }

    #[test]
    fn reads_what_plays() {
        let props = json!({ "speed": 0, "time": { "hours": 0, "minutes": 10, "seconds": 0, "milliseconds": 0 },
            "totaltime": { "hours": 0, "minutes": 43, "seconds": 20, "milliseconds": 0 }, "shuffled": false, "repeat": "off" });
        let item = json!({ "type": "episode", "label": "Pilot", "title": "Pilot", "showtitle": "Show",
            "season": 1, "episode": 2, "artist": [], "album": "", "thumbnail": "" });
        let (state, a) = playing("video", &props, &item, "http://k:8080", true);
        assert_eq!(state, "paused");
        assert_eq!(a["media_content_type"], "episode");
        assert_eq!(a["media_series_title"], "Show");
        assert_eq!(a["media_episode"], "2");
        assert_eq!(a["media_position"], 600.0);
        assert_eq!(a["media_duration"], 2600.0);
        assert_eq!(a["repeat"], "off");
        assert!(a.get("media_album_name").is_none());
        let song = json!({ "type": "unknown", "label": "track01.flac", "title": "", "artist": ["A", "B"] });
        let (state, a) = playing("audio", &json!({ "speed": 1 }), &song, "", true);
        assert_eq!(state, "playing");
        assert_eq!(a["media_content_type"], "music");
        assert_eq!(a["media_title"], "track01.flac");
        assert_eq!(a["media_artist"], "A, B");
        let tv = json!({ "type": "channel", "label": "BBC One", "title": "News" });
        let (_, a) = playing("video", &json!({ "speed": 1 }), &tv, "", true);
        assert_eq!(a["media_channel"], "BBC One");
        assert_eq!(a["media_title"], "News");
    }
}
