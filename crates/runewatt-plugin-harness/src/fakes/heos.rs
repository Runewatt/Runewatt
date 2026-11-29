//! A simulated HEOS system: the HEOS CLI on TCP port 1255 of every device, any of which
//! controls all the players. Answers JSON lines, sends `event/...` lines to connections that
//! registered for change events, needs a signed-in account for the favorites, and answers
//! SSDP searches for `urn:schemas-denon-com:device:ACT-Denon:1`.

use runewatt_lan::{ConnInfo, FakeNet, FakeTcpSession, SsdpResponse};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 1255;
pub const ST: &str = "urn:schemas-denon-com:device:ACT-Denon:1";

/// The queue every player plays through on next and previous: (song, artist, album).
pub const SONGS: &[(&str, &str, &str)] = &[
    ("Blue in Green", "Miles Davis", "Kind of Blue"),
    ("So What", "Miles Davis", "Kind of Blue"),
    ("Freddie Freeloader", "Miles Davis", "Kind of Blue"),
];

#[derive(Debug, Clone)]
pub struct Player {
    pub pid: i64,
    pub name: String,
    pub model: String,
    pub serial: String,
    /// `play`, `pause` or `stop`.
    pub state: String,
    pub volume: u32,
    pub mute: bool,
    /// `off`, `on_all` or `on_one`.
    pub repeat: String,
    pub shuffle: bool,
    /// Where it is in [`SONGS`], or None for a station or stream.
    pub track: Option<usize>,
    pub station: Option<String>,
}

impl Player {
    pub fn new(pid: i64, name: &str, model: &str) -> Self {
        Player {
            pid,
            name: name.into(),
            model: model.into(),
            serial: format!("SER{}", pid.unsigned_abs()),
            state: "stop".into(),
            volume: 20,
            mute: false,
            repeat: "off".into(),
            shuffle: false,
            track: Some(0),
            station: None,
        }
    }

    fn media(&self) -> Value {
        match (&self.station, self.track) {
            (Some(st), _) => json!({
                "type": "station", "song": format!("Live on {st}"), "album": "", "artist": "",
                "image_url": "http://img.example/station.png", "mid": st, "qid": 1, "sid": 1028, "station": st
            }),
            (None, Some(t)) => {
                let (song, artist, album) = SONGS[t % SONGS.len()];
                json!({
                    "type": "song", "song": song, "album": album, "artist": artist,
                    "image_url": format!("http://img.example/{t}.jpg"), "album_id": "1", "mid": format!("m{t}"), "qid": t + 1, "sid": 10
                })
            }
            (None, None) => json!({ "type": "song", "song": "", "album": "", "artist": "", "image_url": "" }),
        }
    }
}

pub struct State {
    pub players: Vec<Player>,
    /// The account's favorites, by name.
    pub favorites: Vec<String>,
    /// The HEOS account (email, password) sign-in accepts.
    pub account: (String, String),
    pub signed_in: bool,
    /// Every device hangs up and refuses connections.
    pub offline: bool,
    /// Every event sent, as (command, message); each connection keeps its place.
    pub events: Vec<(String, String)>,
    /// Every command received, without `heos://`.
    pub commands: Vec<String>,
    /// URLs played with `play_stream`: (pid, url).
    pub streams: Vec<(i64, String)>,
    pub connections: u32,
}

#[derive(Clone)]
pub struct Heos(pub Arc<Mutex<State>>);

impl Heos {
    /// A living room speaker (playing) and a kitchen soundbar, signed out, with two
    /// favorites on the account.
    pub fn new() -> Self {
        let mut lr = Player::new(-1_465_850_739, "Living Room", "Denon Home 250");
        lr.state = "play".into();
        lr.volume = 25;
        let kitchen = Player::new(845_123_456, "Kitchen", "Marantz Cinema 70s");
        Heos(Arc::new(Mutex::new(State {
            players: vec![lr, kitchen],
            favorites: vec!["Jazz FM".into(), "Morning Mix".into()],
            account: ("me@example.com".into(), "secret&=pw".into()),
            signed_in: false,
            offline: false,
            events: vec![],
            commands: vec![],
            streams: vec![],
            connections: 0,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn player(&self, pid: i64) -> Player {
        self.state().players.iter().find(|p| p.pid == pid).cloned().unwrap()
    }

    /// Change a player as if from the HEOS app or its buttons, and send `event` with
    /// `message` to whoever listens.
    pub fn change(&self, pid: i64, f: impl FnOnce(&mut Player), event: &str, message: &str) {
        let mut s = self.state();
        if let Some(p) = s.players.iter_mut().find(|p| p.pid == pid) {
            f(p);
        }
        s.events.push((format!("event/{event}"), message.into()));
    }

    /// Send an event with nothing changed.
    pub fn event(&self, event: &str, message: &str) {
        self.state().events.push((format!("event/{event}"), message.into()));
    }

    /// Its answer to an SSDP search, from the device at `ip`.
    pub fn ssdp(ip: &str) -> SsdpResponse {
        SsdpResponse {
            address: ip.into(),
            location: format!("http://{ip}:60006/upnp/desc/aios_device/aios_device.xml"),
            search_target: ST.into(),
            usn: format!("uuid:heos-{ip}::{ST}"),
            server: Some("LINUX UPnP/1.0 Denon-Heos/1.0".into()),
            headers: vec![],
        }
    }

    /// Put a device of this system at `ip` on `net`.
    pub fn register(&self, net: FakeNet, ip: &str) -> FakeNet {
        let sys = self.clone();
        net.tcp_with(ip, PORT, move |_: &ConnInfo| {
            let mut s = sys.state();
            if s.offline {
                return None;
            }
            s.connections += 1;
            let seen = s.events.len();
            drop(s);
            Some(Box::new(Session { sys: sys.clone(), buf: vec![], registered: false, seen }) as Box<dyn FakeTcpSession>)
        })
    }
}

impl Default for Heos {
    fn default() -> Self {
        Self::new()
    }
}

struct Session {
    sys: Heos,
    buf: Vec<u8>,
    registered: bool,
    seen: usize,
}

fn line(command: &str, result: &str, message: &str, payload: Option<Value>) -> String {
    let mut v = json!({ "heos": { "command": command, "result": result, "message": message } });
    if let Some(p) = payload {
        v["payload"] = p;
    }
    format!("{v}\r\n")
}

fn unescape(s: &str) -> String {
    s.replace("%26", "&").replace("%3D", "=").replace("%25", "%")
}

/// `pid=1&level=2`, with a `url` taking the rest of the line.
fn args(q: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let (q, url) = match q.find("url=") {
        Some(i) => (&q[..i], Some(&q[i + 4..])),
        None => (q, None),
    };
    for kv in q.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        out.insert(k.to_string(), unescape(v));
    }
    if let Some(u) = url {
        out.insert("url".into(), u.to_string());
    }
    out
}

impl Session {
    fn handle(&mut self, raw: &str) -> String {
        let Some(cmd) = raw.strip_prefix("heos://") else {
            return line("", "fail", "eid=1&text=Unrecognized Command", None);
        };
        let mut guard = self.sys.state();
        let s = &mut *guard;
        s.commands.push(cmd.to_string());
        let (command, q) = cmd.split_once('?').unwrap_or((cmd, ""));
        let a = args(q);
        let ok = |msg: &str| line(command, "success", msg, None);
        let fail = |eid: u32, text: &str| line(command, "fail", &format!("eid={eid}&text={text}"), None);
        match command {
            "system/register_for_change_events" => {
                self.registered = a.get("enable").is_some_and(|v| v == "on");
                self.seen = s.events.len();
                return ok(q);
            }
            "system/heart_beat" => return ok(""),
            "system/sign_in" => {
                let under = line(command, "success", "command under process", None);
                if a.get("un") == Some(&s.account.0) && a.get("pw") == Some(&s.account.1) {
                    s.signed_in = true;
                    s.events.push(("event/user_changed".into(), format!("signed_in&un={}", s.account.0)));
                    return under + &ok(&format!("signed_in&un={}", s.account.0));
                }
                return under + &fail(6, "Invalid credentials");
            }
            "player/get_players" => {
                let list: Vec<Value> = s
                    .players
                    .iter()
                    .map(|p| {
                        json!({ "name": p.name, "pid": p.pid, "model": p.model, "version": "3.34.620",
                                "ip": "192.168.1.80", "network": "wifi", "lineout": 0, "serial": p.serial })
                    })
                    .collect();
                return line(command, "success", "", Some(json!(list)));
            }
            "browse/browse" if a.get("sid").is_some_and(|v| v == "1028") => {
                if !s.signed_in {
                    return fail(8, "User not logged in");
                }
                let list: Vec<Value> = s
                    .favorites
                    .iter()
                    .map(|f| json!({ "container": "no", "mid": f, "type": "station", "playable": "yes", "name": f, "image_url": "" }))
                    .collect();
                let msg = format!("sid=1028&returned={}&count={}", list.len(), list.len());
                return line(command, "success", &msg, Some(json!(list)));
            }
            _ => {}
        }
        let Some(pid) = a.get("pid").and_then(|p| p.parse::<i64>().ok()) else {
            return fail(9, "Parameters not recognized");
        };
        let favorites = s.favorites.clone();
        let signed_in = s.signed_in;
        let Some(p) = s.players.iter_mut().find(|p| p.pid == pid) else {
            return fail(2, "Invalid ID");
        };
        let mut events: Vec<(&str, String)> = vec![];
        let reply = match command {
            "player/get_play_state" => ok(&format!("pid={pid}&state={}", p.state)),
            "player/get_volume" => ok(&format!("pid={pid}&level={}", p.volume)),
            "player/get_mute" => ok(&format!("pid={pid}&state={}", if p.mute { "on" } else { "off" })),
            "player/get_play_mode" => {
                ok(&format!("pid={pid}&repeat={}&shuffle={}", p.repeat, if p.shuffle { "on" } else { "off" }))
            }
            "player/get_now_playing_media" => line(command, "success", &format!("pid={pid}"), Some(p.media())),
            "player/set_play_state" => {
                p.state = a.get("state").cloned().unwrap_or_default();
                events.push(("player_state_changed", format!("pid={pid}&state={}", p.state)));
                ok(q)
            }
            "player/set_volume" | "player/volume_up" | "player/volume_down" => {
                let step = a.get("step").and_then(|v| v.parse::<u32>().ok()).unwrap_or(5);
                p.volume = match command {
                    "player/set_volume" => a.get("level").and_then(|v| v.parse().ok()).unwrap_or(p.volume),
                    "player/volume_up" => p.volume + step,
                    _ => p.volume.saturating_sub(step),
                }
                .min(100);
                let mute = if p.mute { "on" } else { "off" };
                events.push(("player_volume_changed", format!("pid={pid}&level={}&mute={mute}", p.volume)));
                ok(q)
            }
            "player/set_mute" => {
                p.mute = a.get("state").is_some_and(|v| v == "on");
                let mute = if p.mute { "on" } else { "off" };
                events.push(("player_volume_changed", format!("pid={pid}&level={}&mute={mute}", p.volume)));
                ok(q)
            }
            "player/play_next" | "player/play_previous" => {
                let t = p.track.unwrap_or(0);
                let t = if command == "player/play_next" { t + 1 } else { t + SONGS.len() - 1 };
                p.track = Some(t % SONGS.len());
                p.station = None;
                events.push(("player_now_playing_changed", format!("pid={pid}")));
                ok(q)
            }
            "player/set_play_mode" => {
                if let Some(r) = a.get("repeat") {
                    p.repeat = r.clone();
                    events.push(("repeat_mode_changed", format!("pid={pid}&repeat={r}")));
                }
                if let Some(sh) = a.get("shuffle") {
                    p.shuffle = sh == "on";
                    events.push(("shuffle_mode_changed", format!("pid={pid}&shuffle={sh}")));
                }
                ok(q)
            }
            "browse/play_preset" => {
                let n = a.get("preset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                match favorites.get(n.wrapping_sub(1)) {
                    Some(f) if signed_in => {
                        p.station = Some(f.clone());
                        p.state = "play".into();
                        events.push(("player_now_playing_changed", format!("pid={pid}")));
                        events.push(("player_state_changed", format!("pid={pid}&state=play")));
                        ok(q)
                    }
                    _ => fail(9, "Parameters not recognized"),
                }
            }
            "browse/play_stream" => {
                let url = a.get("url").cloned().unwrap_or_default();
                p.station = Some(url.clone());
                p.state = "play".into();
                events.push(("player_now_playing_changed", format!("pid={pid}")));
                s.streams.push((pid, url));
                ok(q)
            }
            _ => fail(1, "Unrecognized Command"),
        };
        for (e, m) in events {
            s.events.push((format!("event/{e}"), m));
        }
        reply
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.sys.state().offline {
            return None;
        }
        self.buf.extend_from_slice(data);
        let mut out = String::new();
        while let Some(i) = self.buf.windows(2).position(|w| w == b"\r\n") {
            let raw: Vec<u8> = self.buf.drain(..i + 2).collect();
            let text = String::from_utf8_lossy(&raw[..i]).to_string();
            out += &self.handle(&text);
        }
        Some(out.into_bytes())
    }

    fn poll(&mut self) -> Vec<u8> {
        let s = self.sys.state();
        if !self.registered {
            self.seen = s.events.len();
            return vec![];
        }
        let out: String = s.events[self.seen..].iter().map(|(c, m)| line(c, "", m, None)).collect();
        self.seen = s.events.len();
        out.into_bytes()
    }

    fn is_closed(&self) -> bool {
        self.sys.state().offline
    }
}
