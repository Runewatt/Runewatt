//! A simulated Jellyfin (or Emby) server: `/System/Info`, `/Sessions` with what each app is
//! playing, the playing and command endpoints, messages, and `/Items/Counts`.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct Session {
    pub id: String,
    pub device_id: String,
    pub device: String,
    pub client: String,
    pub remote: bool,
    /// What's playing: (item id, name, type).
    pub item: Option<(String, String, String)>,
    pub paused: bool,
    pub position_s: u64,
    pub volume: u64,
    pub muted: bool,
}

impl Session {
    pub fn new(id: &str, device_id: &str, device: &str, client: &str) -> Self {
        Session {
            id: id.into(),
            device_id: device_id.into(),
            device: device.into(),
            client: client.into(),
            remote: true,
            item: None,
            paused: false,
            position_s: 0,
            volume: 100,
            muted: false,
        }
    }

    pub fn playing(mut self, id: &str, name: &str, kind: &str) -> Self {
        self.item = Some((id.into(), name.into(), kind.into()));
        self
    }
}

pub struct State {
    pub api_key: String,
    pub emby: bool,
    pub sessions: Vec<Session>,
    /// Every command and message an app was sent: `(session, what)`.
    pub sent: Vec<(String, String)>,
    pub movies: u64,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Jellyfin(pub Arc<Mutex<State>>);

impl Jellyfin {
    pub fn new(api_key: &str) -> Self {
        Jellyfin(Arc::new(Mutex::new(State {
            api_key: api_key.into(),
            emby: false,
            sessions: vec![
                Session::new("s1", "tv-1", "Living Room", "Jellyfin Android TV").playing("ep1", "Pilot", "Episode"),
                Session::new("s2", "web-1", "Firefox", "Jellyfin Web"),
            ],
            sent: vec![],
            movies: 412,
            offline: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

fn token(r: &Req) -> Option<String> {
    if let Some(t) = r.header("x-emby-token") {
        return Some(t.to_string());
    }
    let a = r.header("authorization")?;
    let i = a.find("Token=\"")? + 7;
    Some(a[i..].split('"').next()?.to_string())
}

fn session_json(s: &Session) -> Value {
    let mut v = json!({ "Id": s.id, "DeviceId": s.device_id, "DeviceName": s.device, "Client": s.client,
        "UserName": "sam", "SupportsRemoteControl": s.remote,
        "PlayState": { "PositionTicks": s.position_s * 10_000_000, "IsPaused": s.paused, "IsMuted": s.muted,
                       "VolumeLevel": s.volume, "CanSeek": true } });
    if let Some((id, name, kind)) = &s.item {
        v["NowPlayingItem"] = json!({ "Id": id, "Name": name, "Type": kind, "RunTimeTicks": 26_000_000_000u64,
            "SeriesName": if kind == "Episode" { json!("The Show") } else { Value::Null },
            "ParentIndexNumber": 1, "IndexNumber": 2, "ImageTags": { "Primary": "tag1" } });
    }
    v
}

impl FakeHttp for Jellyfin {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut st = self.0.lock().unwrap();
        if st.offline {
            return Resp::text(503, "offline");
        }
        if token(r).as_deref() != Some(st.api_key.as_str()) {
            return Resp::text(401, "Unauthorized");
        }
        let path = r.path.as_str();
        match (r.method.as_str(), path) {
            ("GET", "/System/Info") => {
                let mut v = json!({ "ServerName": "Basement", "Version": if st.emby { "4.8.10.0" } else { "10.10.3" },
                    "Id": "f00d", "OperatingSystem": "Linux" });
                if !st.emby {
                    v["ProductName"] = json!("Jellyfin Server");
                }
                Resp::json(200, &v)
            }
            ("GET", "/Sessions") => {
                // The plugin's own API-key session shows up too, as Jellyfin's does.
                let mut list: Vec<Value> = st.sessions.iter().map(session_json).collect();
                list.push(
                    json!({ "Id": "self", "DeviceId": "runewatt-x", "DeviceName": "Runewatt", "Client": "Runewatt",
                    "SupportsRemoteControl": false, "PlayState": {} }),
                );
                Resp::json(200, &Value::Array(list))
            }
            ("GET", "/Items/Counts") => Resp::json(
                200,
                &json!({ "MovieCount": st.movies, "SeriesCount": 38, "EpisodeCount": 1904, "SongCount": 0,
                         "AlbumCount": 0, "BookCount": 0, "ArtistCount": 0 }),
            ),
            ("POST", p) if p.starts_with("/Sessions/") => {
                let rest = &p["/Sessions/".len()..];
                let (id, what) = rest.split_once('/').unwrap_or((rest, ""));
                let id = id.to_string();
                let Some(s) = st.sessions.iter_mut().find(|s| s.id == id) else {
                    return Resp::not_found();
                };
                let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                let what = match what {
                    "Playing/Pause" => {
                        s.paused = true;
                        "Pause".to_string()
                    }
                    "Playing/Unpause" => {
                        s.paused = false;
                        "Unpause".to_string()
                    }
                    "Playing/PlayPause" => {
                        s.paused = !s.paused;
                        "PlayPause".to_string()
                    }
                    "Playing/Stop" => {
                        s.item = None;
                        "Stop".to_string()
                    }
                    "Playing/Seek" => {
                        let ticks: u64 = r
                            .query
                            .iter()
                            .find(|(k, _)| k == "seekPositionTicks")
                            .and_then(|(_, v)| v.parse().ok())
                            .unwrap_or(0);
                        s.position_s = ticks / 10_000_000;
                        format!("Seek {}", s.position_s)
                    }
                    "Command" if body["Name"] == "SetVolume" => {
                        s.volume =
                            body["Arguments"]["Volume"].as_str().and_then(|v| v.parse().ok()).unwrap_or(s.volume);
                        format!("SetVolume {}", s.volume)
                    }
                    "Command/Mute" => {
                        s.muted = true;
                        "Mute".to_string()
                    }
                    "Command/Unmute" => {
                        s.muted = false;
                        "Unmute".to_string()
                    }
                    "Message" => format!("Message {}: {} ({})", body["Header"], body["Text"], body["TimeoutMs"]),
                    other => other.to_string(),
                };
                st.sent.push((id, what));
                Resp { status: 204, headers: vec![], body: vec![] }
            }
            _ => Resp::not_found(),
        }
    }
}
