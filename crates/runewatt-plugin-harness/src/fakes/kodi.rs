//! A simulated Kodi web server: `POST /jsonrpc` with the application, player, input and GUI
//! methods the plugin uses, an optional web server password, and every call kept.

use runewatt_lan::{FakeHttp, MdnsService, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// What's playing.
pub struct Item {
    pub kind: String,
    pub title: String,
    pub show: String,
    pub season: i64,
    pub episode: i64,
    pub artists: Vec<String>,
    pub thumbnail: String,
}

pub struct State {
    pub name: String,
    pub volume: u64,
    pub muted: bool,
    /// The player type (`video`, `audio`) and its item.
    pub playing: Option<(String, Item)>,
    pub speed: i64,
    pub time_s: u64,
    pub total_s: u64,
    pub shuffled: bool,
    pub repeat: String,
    /// `Basic …` the web server wants, if a password is set.
    pub auth: Option<String>,
    pub calls: Vec<(String, Value)>,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Kodi(pub Arc<Mutex<State>>);

fn time(s: u64) -> Value {
    json!({ "hours": s / 3600, "minutes": s / 60 % 60, "seconds": s % 60, "milliseconds": 0 })
}

impl Kodi {
    pub fn new(name: &str) -> Self {
        Kodi(Arc::new(Mutex::new(State {
            name: name.into(),
            volume: 80,
            muted: false,
            playing: None,
            speed: 0,
            time_s: 0,
            total_s: 0,
            shuffled: false,
            repeat: "off".into(),
            auth: None,
            calls: vec![],
            offline: false,
        })))
    }

    /// Plays an episode with scraped (web) art.
    pub fn episode(self, show: &str, title: &str, season: i64, episode: i64) -> Self {
        {
            let mut s = self.state();
            s.playing = Some((
                "video".into(),
                Item {
                    kind: "episode".into(),
                    title: title.into(),
                    show: show.into(),
                    season,
                    episode,
                    artists: vec![],
                    thumbnail: "image://https%3a%2f%2fimage.tmdb.org%2ft%2fp%2fw500%2fep.jpg/".into(),
                },
            ));
            s.speed = 1;
            s.time_s = 600;
            s.total_s = 2600;
        }
        self
    }

    /// Plays a song with art from the box's own disk.
    pub fn song(self, title: &str, artist: &str) -> Self {
        {
            let mut s = self.state();
            s.playing = Some((
                "audio".into(),
                Item {
                    kind: "song".into(),
                    title: title.into(),
                    show: String::new(),
                    season: -1,
                    episode: -1,
                    artists: vec![artist.into()],
                    thumbnail: "image://%2fstorage%2fmusic%2fcover.jpg/".into(),
                },
            ));
            s.speed = 1;
            s.time_s = 30;
            s.total_s = 200;
        }
        self
    }

    pub fn password(self, user: &str, password: &str) -> Self {
        self.state().auth = Some(format!("Basic {}", super::adguard::b64(&format!("{user}:{password}"))));
        self
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// The methods called, in order, leaving out the reads a poll makes.
    pub fn commands(&self) -> Vec<(String, Value)> {
        const READS: &[&str] = &[
            "Application.GetProperties",
            "Player.GetActivePlayers",
            "Player.GetProperties",
            "Player.GetItem",
            "XBMC.GetInfoLabels",
        ];
        self.state().calls.iter().filter(|(m, _)| !READS.contains(&m.as_str())).cloned().collect()
    }

    pub fn mdns(&self, ip: &str) -> MdnsService {
        MdnsService {
            instance_name: format!("Kodi ({})", self.state().name),
            service_type: "_xbmc-jsonrpc-h._tcp.local.".into(),
            hostname: "libreelec.local.".into(),
            addresses: vec![ip.into()],
            port: 8080,
            txt: vec![("uuid".into(), "2a6c6c1f-5e5e-4bd0-9d0b-6a2a0b2b4f8e".into())],
        }
    }
}

fn rpc(s: &mut State, method: &str, p: &Value) -> Result<Value, &'static str> {
    let player_ok = |s: &State| s.playing.is_some() && p["playerid"].as_i64() == Some(player_id(s));
    Ok(match method {
        "JSONRPC.Ping" => json!("pong"),
        "Application.GetProperties" => json!({ "volume": s.volume, "muted": s.muted, "name": "Kodi",
            "version": { "major": 21, "minor": 2, "revision": "", "tag": "stable" } }),
        "XBMC.GetInfoLabels" => json!({ "System.FriendlyName": s.name }),
        "Player.GetActivePlayers" => match &s.playing {
            Some((kind, _)) => json!([{ "playerid": player_id(s), "playertype": "internal", "type": kind }]),
            None => json!([]),
        },
        "Player.GetProperties" if player_ok(s) => json!({ "speed": s.speed, "time": time(s.time_s),
            "totaltime": time(s.total_s), "shuffled": s.shuffled, "repeat": s.repeat }),
        "Player.GetItem" if player_ok(s) => {
            let (_, i) = s.playing.as_ref().unwrap();
            json!({ "item": { "type": i.kind, "label": i.title, "title": i.title, "showtitle": i.show,
                "season": i.season, "episode": i.episode, "artist": i.artists, "album": "",
                "thumbnail": i.thumbnail, "art": {} } })
        }
        "Player.PlayPause" if player_ok(s) => {
            s.speed = match &p["play"] {
                Value::Bool(b) => *b as i64,
                _ => (s.speed == 0) as i64,
            };
            json!({ "speed": s.speed })
        }
        "Player.Stop" if player_ok(s) => {
            s.playing = None;
            json!("OK")
        }
        "Player.GoTo" if player_ok(s) => json!("OK"),
        "Player.Seek" if player_ok(s) => {
            let t = &p["value"]["time"];
            let at = |k: &str| t[k].as_u64().unwrap_or(0);
            s.time_s = at("hours") * 3600 + at("minutes") * 60 + at("seconds");
            json!({ "time": time(s.time_s), "totaltime": time(s.total_s) })
        }
        "Player.SetShuffle" if player_ok(s) => {
            s.shuffled = p["shuffle"].as_bool().ok_or("Invalid params.")?;
            json!("OK")
        }
        "Player.SetRepeat" if player_ok(s) => {
            s.repeat = p["repeat"].as_str().ok_or("Invalid params.")?.into();
            json!("OK")
        }
        m if m.starts_with("Player.") && m != "Player.Open" => return Err("Failed to execute method."),
        "Player.Open" => json!("OK"),
        "Application.SetVolume" => {
            s.volume = match &p["volume"] {
                Value::String(x) if x == "increment" => (s.volume + 1).min(100),
                Value::String(x) if x == "decrement" => s.volume.saturating_sub(1),
                v => v.as_u64().ok_or("Invalid params.")?.min(100),
            };
            json!(s.volume)
        }
        "Application.SetMute" => {
            s.muted = p["mute"].as_bool().ok_or("Invalid params.")?;
            json!(s.muted)
        }
        m if m.starts_with("Input.") => json!("OK"),
        "GUI.ShowNotification" => json!("OK"),
        "VideoLibrary.Scan" => json!("OK"),
        _ => return Err("Method not found."),
    })
}

fn player_id(s: &State) -> i64 {
    match &s.playing {
        Some((k, _)) if k == "audio" => 0,
        _ => 1,
    }
}

impl FakeHttp for Kodi {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if let Some(want) = &s.auth
            && r.header("authorization") != Some(want.as_str())
        {
            return Resp::text(401, "Unauthorized");
        }
        if (r.method.as_str(), r.path.as_str()) != ("POST", "/jsonrpc") {
            return Resp::text(404, "not found");
        }
        let body = r.json();
        let method = body["method"].as_str().unwrap_or("").to_string();
        let params = body.get("params").cloned().unwrap_or(json!({}));
        s.calls.push((method.clone(), params.clone()));
        match rpc(&mut s, &method, &params) {
            Ok(v) => Resp::json(200, &json!({ "id": body["id"], "jsonrpc": "2.0", "result": v })),
            Err(m) => Resp::json(
                200,
                &json!({ "id": body["id"], "jsonrpc": "2.0", "error": { "code": -32100, "message": m } }),
            ),
        }
    }
}
