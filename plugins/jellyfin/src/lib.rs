//! Jellyfin (and Emby, which shares the API): what each app is playing, as a media player per
//! device with pause, seek, skip, stop and volume; library counts; a message on a screen.
//!
//! The server's REST API with an API key (Dashboard › API Keys): `GET /System/Info`,
//! `GET /Sessions` (every app signed in lately, with `NowPlayingItem` and `PlayState`),
//! `POST /Sessions/{id}/Playing/{Pause|Unpause|PlayPause|Stop|NextTrack|PreviousTrack|Seek}`,
//! `POST /Sessions/{id}/Command/{Mute|Unmute|VolumeUp|VolumeDown|SetVolume}`,
//! `POST /Sessions/{id}/Message`, and `GET /Items/Counts`. Item pictures need no key.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::BTreeMap;

const TIMEOUT: Duration = Duration::from_secs(6);
/// Polls in a row the server can miss before everything shows as unavailable.
const MISSES: u32 = 3;
/// Library counts change slowly: every this many polls.
const COUNTS_EVERY: u32 = 60;
/// 100-nanosecond ticks in a second.
const TICKS: f64 = 10_000_000.0;
/// Pause, seek, volume set, mute, previous, next, volume step, stop, play.
const FEATURES: u32 = 1 | 2 | 4 | 8 | 16 | 32 | 1024 | 4096 | 16384;
/// What this plugin calls itself, so its own session isn't shown as a player.
const CLIENT: &str = "Runewatt";

#[derive(Deserialize)]
struct Cfg {
    host: String,
    api_key: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    10
}

/// `http://host:8096` from what was typed: `192.168.1.5`, `media.lan:8920`, `https://jf.home/web/`.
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
    // A bare host gets Jellyfin's port; a URL keeps the scheme's own.
    let bare = !h.contains("://");
    let has_port = authority.rsplit_once(':').is_some_and(|(_, p)| p.chars().all(|c| c.is_ascii_digit()))
        && !authority.ends_with(']');
    let authority = if bare && !has_port { format!("{authority}:8096") } else { authority.to_string() };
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

/// One app's session, as a player shows it.
#[derive(Debug, PartialEq)]
pub struct Playing {
    pub session: String,
    pub device_id: String,
    pub device: String,
    pub client: String,
    pub user: String,
    pub remote: bool,
    pub state: &'static str,
    pub attrs: Value,
}

/// What a session from `/Sessions` shows: its state and media attributes.
pub fn playing(s: &Value, base: &str) -> Option<Playing> {
    let device_id = s["DeviceId"].as_str()?.to_string();
    let client = s["Client"].as_str().unwrap_or("").to_string();
    let item = &s["NowPlayingItem"];
    let ps = &s["PlayState"];
    let mut a = json!({ "app_name": client });
    if let Some(u) = s["UserName"].as_str() {
        a["user"] = json!(u);
    }
    let state = if item.is_object() {
        if ps["IsPaused"].as_bool() == Some(true) { "paused" } else { "playing" }
    } else {
        "idle"
    };
    if item.is_object() {
        let kind = item["Type"].as_str().unwrap_or("");
        a["media_content_type"] = json!(match kind {
            "Episode" => "episode",
            "Movie" => "movie",
            "Audio" => "music",
            "MusicVideo" => "video",
            "TvChannel" => "channel",
            _ => "video",
        });
        if let Some(n) = item["Name"].as_str() {
            a["media_title"] = json!(n);
        }
        if let Some(n) = item["SeriesName"].as_str() {
            a["media_series_title"] = json!(n);
        }
        if let Some(n) = item["ParentIndexNumber"].as_u64() {
            a["media_season"] = json!(n.to_string());
        }
        if let Some(n) = item["IndexNumber"].as_u64().filter(|_| kind == "Episode") {
            a["media_episode"] = json!(n.to_string());
        }
        let artists: Vec<&str> = item["Artists"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !artists.is_empty() {
            a["media_artist"] = json!(artists.join(", "));
        }
        if let Some(n) = item["Album"].as_str() {
            a["media_album_name"] = json!(n);
        }
        if let Some(t) = item["RunTimeTicks"].as_f64().filter(|t| *t > 0.0) {
            a["media_duration"] = json!((t / TICKS).round());
        }
        if let Some(t) = ps["PositionTicks"].as_f64() {
            a["media_position"] = json!((t / TICKS).round());
        }
        // A song shows its album's picture, an episode its own, then the series'.
        let picture = match (item["Id"].as_str(), item["ImageTags"]["Primary"].as_str()) {
            (Some(id), Some(tag)) => Some((id, tag)),
            _ => item["AlbumId"]
                .as_str()
                .zip(item["AlbumPrimaryImageTag"].as_str())
                .or(item["SeriesId"].as_str().zip(item["SeriesPrimaryImageTag"].as_str())),
        };
        if let Some((id, tag)) = picture {
            a["entity_picture"] = json!(format!("{base}/Items/{id}/Images/Primary?maxHeight=400&tag={tag}"));
        }
    }
    if let Some(v) = ps["VolumeLevel"].as_f64() {
        a["volume_level"] = json!(v / 100.0);
    }
    if let Some(m) = ps["IsMuted"].as_bool() {
        a["is_volume_muted"] = json!(m);
    }
    Some(Playing {
        session: s["Id"].as_str().unwrap_or("").to_string(),
        device: s["DeviceName"].as_str().unwrap_or(&client).to_string(),
        device_id,
        user: s["UserName"].as_str().unwrap_or("").to_string(),
        remote: s["SupportsRemoteControl"].as_bool() == Some(true),
        client,
        state,
        attrs: a,
    })
}

/// Library counts: (key, name, field in `/Items/Counts`).
const COUNTS: &[(&str, &str, &str, &str)] = &[
    ("movies", "Movies", "MovieCount", "mdi:movie-open"),
    ("series", "Shows", "SeriesCount", "mdi:television-classic"),
    ("episodes", "Episodes", "EpisodeCount", "mdi:television-play"),
    ("songs", "Songs", "SongCount", "mdi:music-note"),
    ("albums", "Albums", "AlbumCount", "mdi:album"),
    ("books", "Books", "BookCount", "mdi:book-open-variant"),
];

struct Player {
    entity: Entity,
    session: String,
    remote: bool,
}

struct Jellyfin {
    cfg: Cfg,
    base: String,
    key: String,
    product: String,
    info: DeviceInfo,
    players: BTreeMap<String, Player>,
    streams: Option<Entity>,
    counts: Vec<(&'static str, Entity)>,
    misses: u32,
    polls: u32,
}

impl Jellyfin {
    fn request(&self, method: &str, path: &str) -> Request {
        let auth = format!(
            "MediaBrowser Client=\"{CLIENT}\", Device=\"{CLIENT}\", DeviceId=\"runewatt-{}\", Version=\"{}\", Token=\"{}\"",
            self.key,
            env!("CARGO_PKG_VERSION"),
            self.cfg.api_key
        );
        Request::new(method, format!("{}{path}", self.base))
            .timeout(TIMEOUT)
            // Jellyfin reads `Authorization`; Emby reads `X-Emby-Authorization` and `X-Emby-Token`.
            .header("Authorization", auth.clone())
            .header("X-Emby-Authorization", auth)
            .header("X-Emby-Token", self.cfg.api_key.clone())
    }

    fn send(&self, r: Request) -> Result<Response> {
        let resp = r.send_lan(Trust::TrustOnFirstUse)?;
        match resp.status {
            401 | 403 => Err(Error::needs_setup(format!(
                "{} turned the API key down: make one in Dashboard › API Keys",
                self.product
            ))),
            _ => resp.error_for_status(),
        }
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.send(self.request("GET", path))?.json()
    }

    fn post(&self, path: &str, body: Option<&Value>) -> Result<()> {
        let mut r = self.request("POST", path);
        if let Some(b) = body {
            r = r.json(b)?;
        }
        self.send(r)?;
        Ok(())
    }

    fn sessions(&mut self) -> Result<()> {
        let list = self.get("/Sessions?activeWithinSeconds=960")?;
        let mut seen = vec![];
        let mut streams = 0;
        for s in list.as_array().into_iter().flatten() {
            let Some(p) = playing(s, &self.base) else { continue };
            if p.client == CLIENT || p.device_id.starts_with("runewatt-") {
                continue;
            }
            if p.state != "idle" {
                streams += 1;
            }
            let id = slug(&p.device_id);
            if id.is_empty() || seen.contains(&id) {
                continue;
            }
            seen.push(id.clone());
            if !self.players.contains_key(&id) {
                let name = if p.device.is_empty() { p.client.clone() } else { p.device.clone() };
                let dev = DeviceInfo::new(format!("jellyfin:{}:{id}", self.key), &name)
                    .model(p.client.clone())
                    .via(format!("jellyfin:{}", self.key));
                let d = EntityDescription::new("media_player", format!("{}_{id}", self.key))
                    .name(&name)
                    .device(&dev)
                    .features(if p.remote { FEATURES } else { 0 });
                info!("{} app {} on {name}", self.product, p.client);
                let entity = Entity::register(d, "unknown", json!({}))?;
                self.players.insert(id.clone(), Player { entity, session: String::new(), remote: p.remote });
            }
            let pl = self.players.get_mut(&id).expect("inserted");
            pl.session = p.session;
            pl.remote = p.remote;
            pl.entity.set(p.state, p.attrs)?;
        }
        for (id, pl) in &mut self.players {
            if !seen.contains(id) {
                pl.session.clear();
                pl.entity.set("off", json!({}))?;
            }
        }
        if self.streams.is_none() {
            let d = EntityDescription::new("sensor", format!("{}_streams", self.key))
                .name("Playing now")
                .device(&self.info)
                .unit("streams")
                .icon("mdi:play-network")
                .state_class("measurement");
            self.streams = Some(Entity::register(d, "unknown", json!({}))?);
        }
        self.streams
            .as_mut()
            .expect("registered")
            .set(&streams.to_string(), json!({ "unit_of_measurement": "streams" }))?;
        Ok(())
    }

    fn library(&mut self) -> Result<()> {
        let c = self.get("/Items/Counts")?;
        for (key, name, field, icon) in COUNTS {
            let Some(n) = c[*field].as_u64() else { continue };
            if n == 0 && !self.counts.iter().any(|(k, _)| k == key) {
                continue;
            }
            if !self.counts.iter().any(|(k, _)| k == key) {
                let d = EntityDescription::new("sensor", format!("{}_{key}", self.key))
                    .name(*name)
                    .device(&self.info)
                    .icon(icon)
                    .state_class("measurement");
                self.counts.push((key, Entity::register(d, "unknown", json!({}))?));
            }
            if let Some((_, e)) = self.counts.iter_mut().find(|(k, _)| k == key) {
                e.set(&n.to_string(), json!({}))?;
            }
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        self.polls = self.polls.wrapping_add(1);
        if let Err(e) = self.sessions() {
            self.misses += 1;
            if self.misses == MISSES {
                warn!("{} at {} isn't answering: {e}", self.product, self.base);
                for pl in self.players.values_mut() {
                    pl.entity.unavailable()?;
                }
                for e in self.streams.iter_mut().chain(self.counts.iter_mut().map(|(_, e)| e)) {
                    e.unavailable()?;
                }
            }
            return Ok(());
        }
        if self.misses >= MISSES {
            info!("{} at {} answers again", self.product, self.base);
            self.misses = 0;
            return self.library();
        }
        self.misses = 0;
        if self.polls.is_multiple_of(COUNTS_EVERY) {
            self.library()?;
        }
        Ok(())
    }

    fn player(&self, entity_id: &str) -> Option<&Player> {
        self.players.values().find(|p| p.entity.id == entity_id)
    }
}

impl Plugin for Jellyfin {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let base = base_url(&cfg.host).ok_or_else(|| {
            Error::invalid(format!("{:?} isn't a Jellyfin address (like 192.168.1.5 or media.lan:8096)", cfg.host))
        })?;
        if cfg.api_key.trim().is_empty() {
            return Err(Error::needs_setup("Jellyfin needs an API key: make one in Dashboard › API Keys"));
        }
        let key = slug(base.split_once("://").map_or(base.as_str(), |(_, r)| r));
        let mut me = Jellyfin {
            cfg,
            base,
            key: key.clone(),
            product: "Jellyfin".into(),
            info: DeviceInfo::new(format!("jellyfin:{key}"), "Jellyfin"),
            players: BTreeMap::new(),
            streams: None,
            counts: vec![],
            misses: 0,
            polls: 0,
        };
        let sys = me.get("/System/Info")?;
        let product = sys["ProductName"].as_str().unwrap_or("").to_string();
        // Jellyfin says so; Emby leaves the product name out.
        if !product.contains("Jellyfin") {
            me.product = "Emby".into();
        }
        let name = sys["ServerName"].as_str().filter(|n| !n.is_empty()).unwrap_or(&me.product).to_string();
        me.info = DeviceInfo::new(format!("jellyfin:{key}"), &name)
            .manufacturer(me.product.clone())
            .model(format!("{} Server", me.product))
            .sw_version(sys["Version"].as_str().unwrap_or(""));
        me.sessions()?;
        me.library()?;
        info!("{} {name} at {} ({} apps)", me.product, me.base, me.players.len());
        ServiceDef::new("jellyfin", "message")
            .description("Show a message on the screens of these players' apps.")
            .schema(json!({ "type": "object", "required": ["message"], "properties": {
                "message": { "type": "string" }, "title": { "type": "string" },
                "seconds": { "type": "number", "minimum": 1, "description": "How long it stays; leave out for until dismissed." } } }))
            .register()?;
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(5)))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("jellyfin", "message") {
            let text = call.str("message").ok_or_else(|| Error::invalid("jellyfin.message needs `message`"))?;
            let mut body = json!({ "Header": call.str("title").unwrap_or(""), "Text": text });
            if let Some(s) = call.f64("seconds") {
                body["TimeoutMs"] = json!((s * 1000.0).round() as u64);
            }
            for id in &call.entity_ids {
                let Some(p) = self.player(id).filter(|p| !p.session.is_empty()) else { continue };
                self.post(&format!("/Sessions/{}/Message", p.session), Some(&body))?;
            }
            return Ok(None);
        }
        if call.domain != "media_player" {
            return Err(call.unsupported());
        }
        for id in call.entity_ids.clone() {
            let Some(p) = self.player(&id) else { continue };
            if p.session.is_empty() {
                bail!("{id} isn't open right now");
            }
            if !p.remote {
                bail!("{id}'s app can't be controlled from elsewhere");
            }
            let s = p.session.clone();
            match call.service.as_str() {
                "media_play" => self.post(&format!("/Sessions/{s}/Playing/Unpause"), None)?,
                "media_pause" => self.post(&format!("/Sessions/{s}/Playing/Pause"), None)?,
                "media_play_pause" => self.post(&format!("/Sessions/{s}/Playing/PlayPause"), None)?,
                "media_stop" => self.post(&format!("/Sessions/{s}/Playing/Stop"), None)?,
                "media_next_track" => self.post(&format!("/Sessions/{s}/Playing/NextTrack"), None)?,
                "media_previous_track" => self.post(&format!("/Sessions/{s}/Playing/PreviousTrack"), None)?,
                "media_seek" => {
                    let at =
                        call.f64("seek_position").ok_or_else(|| Error::invalid("media_seek needs `seek_position`"))?;
                    let ticks = (at.max(0.0) * TICKS).round() as u64;
                    self.post(&format!("/Sessions/{s}/Playing/Seek?seekPositionTicks={ticks}"), None)?
                }
                "volume_set" => {
                    let v =
                        call.f64("volume_level").ok_or_else(|| Error::invalid("volume_set needs `volume_level`"))?;
                    let level = (v.clamp(0.0, 1.0) * 100.0).round() as u64;
                    let body = json!({ "Name": "SetVolume", "Arguments": { "Volume": level.to_string() } });
                    self.post(&format!("/Sessions/{s}/Command"), Some(&body))?
                }
                "volume_mute" => {
                    let mute = call.bool("is_volume_muted").unwrap_or(true);
                    self.post(&format!("/Sessions/{s}/Command/{}", if mute { "Mute" } else { "Unmute" }), None)?
                }
                "volume_up" => self.post(&format!("/Sessions/{s}/Command/VolumeUp"), None)?,
                "volume_down" => self.post(&format!("/Sessions/{s}/Command/VolumeDown"), None)?,
                _ => return Err(call.unsupported()),
            }
        }
        // Apps report back a moment later; the next poll shows it.
        let _ = self.sessions();
        Ok(None)
    }
}

export_plugin!(Jellyfin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.5").as_deref(), Some("http://192.168.1.5:8096"));
        assert_eq!(base_url("media.lan:8920").as_deref(), Some("http://media.lan:8920"));
        assert_eq!(base_url("https://jf.home/web/").as_deref(), Some("https://jf.home"));
        assert_eq!(base_url("[fd00::5]").as_deref(), Some("http://[fd00::5]:8096"));
        assert_eq!(base_url("smb://x"), None);
        assert_eq!(slug("192.168.1.5:8096"), "192_168_1_5_8096");
    }

    #[test]
    fn reads_sessions() {
        let s = json!({ "Id": "s1", "DeviceId": "abc", "DeviceName": "Living Room", "Client": "Jellyfin Android TV",
            "UserName": "sam", "SupportsRemoteControl": true,
            "PlayState": { "PositionTicks": 6_000_000_000u64, "IsPaused": true, "IsMuted": false, "VolumeLevel": 80 },
            "NowPlayingItem": { "Id": "ep1", "Name": "Pilot", "Type": "Episode", "SeriesName": "Show", "ParentIndexNumber": 1,
                "IndexNumber": 2, "RunTimeTicks": 26_000_000_000u64, "SeriesId": "sr", "SeriesPrimaryImageTag": "t9" } });
        let p = playing(&s, "http://jf:8096").unwrap();
        assert_eq!(p.state, "paused");
        assert_eq!(p.attrs["media_content_type"], "episode");
        assert_eq!(p.attrs["media_series_title"], "Show");
        assert_eq!(p.attrs["media_episode"], "2");
        assert_eq!(p.attrs["media_position"], 600.0);
        assert_eq!(p.attrs["media_duration"], 2600.0);
        assert_eq!(p.attrs["volume_level"], 0.8);
        assert_eq!(p.attrs["entity_picture"], "http://jf:8096/Items/sr/Images/Primary?maxHeight=400&tag=t9");
        let idle = playing(&json!({ "Id": "s2", "DeviceId": "d", "Client": "Jellyfin Web" }), "").unwrap();
        assert_eq!(idle.state, "idle");
        assert_eq!(idle.device, "Jellyfin Web");
        assert!(playing(&json!({ "Id": "s3" }), "").is_none());
    }
}
