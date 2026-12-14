//! A simulated Plex Media Server: `/identity`, `/`, `/status/sessions`, `/clients`, the library
//! sections and their counts and scans, `/player/playback/*` passed on to an app, item pictures,
//! a token (or a LAN that's let in without one), and GDM answers with [`Plex::gdm`].
//!
//! [`PlexTv`] is plex.tv's PIN sign-in: `POST /api/v2/pins` makes a four-character code for
//! plex.tv/link, and `GET /api/v2/pins/{id}` (from the same client) carries the token once
//! [`PlexTv::link`] has entered it.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// An app playing something.
pub struct Session {
    pub client: String,
    pub name: String,
    pub product: String,
    /// It takes remote commands (shows in `/clients` with `playback`).
    pub remote: bool,
    pub user: String,
    /// `episode`, `movie` or `track`.
    pub kind: String,
    pub title: String,
    pub show: String,
    pub season: i64,
    pub episode: i64,
    pub state: String,
    pub offset_ms: u64,
    pub duration_ms: u64,
}

/// A playback command passed on: (app, command, query).
pub type Command = (String, String, Vec<(String, String)>);

pub struct State {
    pub id: String,
    pub name: String,
    /// The token it wants, if any.
    pub token: Option<String>,
    /// Lets requests in without the token (its "allowed without auth" networks).
    pub open_lan: bool,
    pub sessions: Vec<Session>,
    /// (key, title, type, items)
    pub libraries: Vec<(String, String, String, u64)>,
    /// Libraries scanned, by key (`all` for every one).
    pub scanned: Vec<String>,
    pub commands: Vec<Command>,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Plex(pub Arc<Mutex<State>>);

impl Plex {
    pub fn new(name: &str) -> Self {
        Plex(Arc::new(Mutex::new(State {
            id: "4f8a2c1d77e0".into(),
            name: name.into(),
            token: None,
            open_lan: false,
            sessions: vec![],
            libraries: vec![
                ("1".into(), "Movies".into(), "movie".into(), 412),
                ("2".into(), "TV Shows".into(), "show".into(), 58),
                ("3".into(), "Music".into(), "artist".into(), 230),
            ],
            scanned: vec![],
            commands: vec![],
            offline: false,
        })))
    }

    pub fn token(self, t: &str) -> Self {
        self.state().token = Some(t.into());
        self
    }

    pub fn open_lan(self) -> Self {
        self.state().open_lan = true;
        self
    }

    /// An episode playing on a TV app that takes commands.
    pub fn episode_on_tv(self) -> Self {
        self.state().sessions.push(Session {
            client: "tv-7d3e".into(),
            name: "Living Room TV".into(),
            product: "Plex for Android (TV)".into(),
            remote: true,
            user: "sam".into(),
            kind: "episode".into(),
            title: "Pilot".into(),
            show: "Show".into(),
            season: 1,
            episode: 2,
            state: "playing".into(),
            offset_ms: 600_000,
            duration_ms: 2_600_000,
        });
        self
    }

    /// A song playing in a browser, which doesn't take commands.
    pub fn song_in_browser(self) -> Self {
        self.state().sessions.push(Session {
            client: "web-91aa".into(),
            name: "Firefox".into(),
            product: "Plex Web".into(),
            remote: false,
            user: "alex".into(),
            kind: "track".into(),
            title: "Song".into(),
            show: String::new(),
            season: -1,
            episode: -1,
            state: "playing".into(),
            offset_ms: 30_000,
            duration_ms: 200_000,
        });
        self
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// The responder for `FakeNet::udp(ip, 32414, …)`.
    pub fn gdm(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        move |d: &[u8]| {
            let s = me.state();
            if s.offline || !d.starts_with(b"M-SEARCH") {
                return vec![];
            }
            vec![
                format!(
                    "HTTP/1.0 200 OK\r\nContent-Type: plex/media-server\r\nResource-Identifier: {}\r\nName: {}\r\nPort: 32400\r\nVersion: 1.41.3\r\n\r\n",
                    s.id, s.name
                )
                .into_bytes(),
            ]
        }
    }
}

fn item(s: &Session) -> Value {
    let mut m = json!({
        "type": s.kind, "title": s.title, "ratingKey": "42", "duration": s.duration_ms, "viewOffset": s.offset_ms,
        "thumb": "/library/metadata/42/thumb/1700000000",
        "User": { "title": s.user },
        "Player": { "machineIdentifier": s.client, "title": s.name, "product": s.product, "state": s.state, "local": true },
        "Session": { "id": format!("s-{}", s.client) },
    });
    if s.kind == "episode" {
        m["grandparentTitle"] = json!(s.show);
        m["parentIndex"] = json!(s.season);
        m["index"] = json!(s.episode);
    }
    if s.kind == "track" {
        m["grandparentTitle"] = json!("Band");
        m["parentTitle"] = json!("Album");
    }
    m
}

impl FakeHttp for Plex {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        let c = |v: Value| Resp::json(200, &json!({ "MediaContainer": v }));
        if r.path == "/identity" {
            return c(json!({ "size": 0, "claimed": true, "machineIdentifier": s.id, "version": "1.41.3.9314" }));
        }
        let q = |k: &str| r.query.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        if let Some(want) = &s.token {
            let given = r.header("x-plex-token").or(q("X-Plex-Token"));
            if !s.open_lan && given != Some(want.as_str()) {
                return Resp::text(401, "Unauthorized");
            }
        }
        let path = r.path.clone();
        match path.as_str() {
            "/" => c(json!({ "friendlyName": s.name, "machineIdentifier": s.id, "version": "1.41.3.9314" })),
            "/status/sessions" => {
                let list: Vec<Value> = s.sessions.iter().map(item).collect();
                if list.is_empty() {
                    c(json!({ "size": 0 }))
                } else {
                    c(json!({ "size": list.len(), "Metadata": list }))
                }
            }
            "/clients" => {
                let list: Vec<Value> = s
                    .sessions
                    .iter()
                    .filter(|x| x.remote)
                    .map(|x| {
                        json!({ "name": x.name, "machineIdentifier": x.client, "product": x.product,
                        "protocolCapabilities": "timeline,playback,navigation,playqueues" })
                    })
                    .collect();
                c(json!({ "size": list.len(), "Server": list }))
            }
            "/library/sections" => {
                let list: Vec<Value> =
                    s.libraries.iter().map(|(k, t, ty, _)| json!({ "key": k, "title": t, "type": ty })).collect();
                c(json!({ "size": list.len(), "Directory": list }))
            }
            p if p.starts_with("/library/sections/") && p.ends_with("/all") => {
                let key = &p["/library/sections/".len()..p.len() - 4];
                match s.libraries.iter().find(|(k, ..)| k == key) {
                    Some((.., n)) => c(json!({ "size": 0, "totalSize": n })),
                    None => Resp::not_found(),
                }
            }
            p if p.starts_with("/library/sections/") && p.ends_with("/refresh") => {
                let key = p["/library/sections/".len()..p.len() - 8].to_string();
                if key != "all" && !s.libraries.iter().any(|(k, ..)| *k == key) {
                    return Resp::not_found();
                }
                s.scanned.push(key);
                Resp::text(200, "")
            }
            p if p.starts_with("/library/metadata/") => Resp {
                status: 200,
                headers: vec![("content-type".into(), "image/jpeg".into())],
                body: vec![0xFF, 0xD8, 0xFF, 0xD9],
            },
            p if p.starts_with("/player/playback/") => {
                let cmd = p["/player/playback/".len()..].to_string();
                let Some(target) = r.header("x-plex-target-client-identifier").map(str::to_string) else {
                    return Resp::text(400, "no target");
                };
                let query = r.query.clone();
                let Some(i) = s.sessions.iter().position(|x| x.client == target && x.remote) else {
                    return Resp::not_found();
                };
                s.commands.push((target, cmd.clone(), query));
                match cmd.as_str() {
                    "pause" => s.sessions[i].state = "paused".into(),
                    "play" => s.sessions[i].state = "playing".into(),
                    "stop" => {
                        s.sessions.remove(i);
                    }
                    "seekTo" => {
                        s.sessions[i].offset_ms = q("offset").and_then(|v| v.parse().ok()).unwrap_or(0);
                    }
                    "skipNext" | "skipPrevious" => {}
                    _ => return Resp::not_found(),
                }
                Resp::text(200, "")
            }
            _ => Resp::not_found(),
        }
    }
}

/// A PIN plex.tv made.
#[derive(Debug, Clone)]
pub struct PinRecord {
    pub id: u64,
    pub code: String,
    pub client: String,
    pub token: Option<String>,
    /// plex.tv forgot it (it ran out on its side).
    pub gone: bool,
}

#[derive(Debug, Default)]
pub struct PlexTvState {
    pub pins: Vec<PinRecord>,
    /// Times a PIN was asked about.
    pub checks: u32,
    /// Requests without a product name or client identifier.
    pub bad_requests: u32,
    pub offline: bool,
}

#[derive(Clone, Default)]
pub struct PlexTv(pub Arc<Mutex<PlexTvState>>);

impl PlexTv {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, PlexTvState> {
        self.0.lock().unwrap()
    }

    /// The person enters the newest code at plex.tv/link while signed in: its PIN carries
    /// `token` from now on. The code entered, if there was one.
    pub fn link(&self, token: &str) -> Option<String> {
        let mut s = self.state();
        let pin = s.pins.last_mut()?;
        pin.token = Some(token.into());
        Some(pin.code.clone())
    }
}

impl FakeHttp for PlexTv {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        let Some(client) = r.header("x-plex-client-identifier").map(str::to_string) else {
            s.bad_requests += 1;
            return Resp::text(400, "X-Plex-Client-Identifier missing");
        };
        if r.header("x-plex-product").is_none() {
            s.bad_requests += 1;
            return Resp::text(400, "X-Plex-Product missing");
        }
        let pin_json = |p: &PinRecord| {
            json!({ "id": p.id, "code": p.code, "product": "Runewatt", "trusted": false, "clientIdentifier": p.client,
                "expiresIn": 900, "authToken": p.token })
        };
        if r.method == "POST" && r.path == "/api/v2/pins" {
            let id = 1000 + s.pins.len() as u64;
            let code: String = format!("{:04X}", 0xA1B2 + s.pins.len() as u32 * 0x111);
            let pin = PinRecord { id, code, client, token: None, gone: false };
            let body = pin_json(&pin);
            s.pins.push(pin);
            return Resp::json(201, &body);
        }
        if r.method == "GET"
            && let Some(id) = r.path.strip_prefix("/api/v2/pins/").and_then(|i| i.parse::<u64>().ok())
        {
            s.checks += 1;
            return match s.pins.iter().find(|p| p.id == id && !p.gone) {
                Some(p) if p.client == client => Resp::json(200, &pin_json(p)),
                _ => Resp::not_found(),
            };
        }
        Resp::not_found()
    }
}
