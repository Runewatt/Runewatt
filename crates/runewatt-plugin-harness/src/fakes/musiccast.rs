//! A simulated Yamaha MusicCast receiver with a main zone and a second zone: the YXC subset
//! under `/YamahaExtendedControl/v1/` (system info, zone status and setters, netusb play info
//! and playback).

use runewatt_lan::{FakeHttp, Req, Resp, SsdpResponse};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct ZoneState {
    pub power: String,
    pub volume: i64,
    pub max: i64,
    pub mute: bool,
    pub input: String,
    pub program: String,
}

pub struct State {
    pub name: String,
    pub device_id: String,
    pub zones: BTreeMap<String, ZoneState>,
    /// `play`, `pause` or `stop`.
    pub playback: String,
    pub track: String,
    pub play_time: i64,
    /// Every request path with its query, in order.
    pub requests: Vec<String>,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Receiver(pub Arc<Mutex<State>>);

const INPUTS: [&str; 4] = ["spotify", "net_radio", "hdmi1", "optical"];
const NETUSB: [&str; 2] = ["spotify", "net_radio"];

impl Receiver {
    pub fn new(name: &str, device_id: &str) -> Self {
        let zone = |power: &str, max: i64| ZoneState {
            power: power.into(),
            volume: max / 2,
            max,
            mute: false,
            input: "hdmi1".into(),
            program: "straight".into(),
        };
        let zones = BTreeMap::from([("main".to_string(), zone("on", 160)), ("zone2".to_string(), zone("standby", 60))]);
        Receiver(Arc::new(Mutex::new(State {
            name: name.into(),
            device_id: device_id.into(),
            zones,
            playback: "stop".into(),
            track: "Blue in Green".into(),
            play_time: 0,
            requests: vec![],
            offline: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn zone(&self, z: &str) -> ZoneState {
        self.state().zones[z].clone()
    }

    pub fn set_zone(&self, z: &str, f: impl FnOnce(&mut ZoneState)) {
        f(self.state().zones.get_mut(z).unwrap());
    }

    /// Its answer to an SSDP search for media renderers from `ip`.
    pub fn ssdp(&self, ip: &str) -> SsdpResponse {
        let id = self.state().device_id.clone();
        SsdpResponse {
            address: ip.into(),
            location: format!("http://{ip}:49154/MediaRenderer/desc.xml"),
            search_target: "urn:schemas-upnp-org:device:MediaRenderer:1".into(),
            usn: format!("uuid:9ab0c000-f668-11de-9976-{id}::urn:schemas-upnp-org:device:MediaRenderer:1"),
            server: Some("Network_Module/1.0 (RX-V685) UPnP/1.0".into()),
            headers: vec![],
        }
    }
}

/// Another media renderer that isn't MusicCast (a TV, say): it 404s the YXC paths.
pub struct OtherRenderer;

impl FakeHttp for OtherRenderer {
    fn handle(&mut self, _r: &Req) -> Resp {
        Resp::not_found()
    }
}

pub fn other_ssdp(ip: &str) -> SsdpResponse {
    SsdpResponse {
        address: ip.into(),
        location: format!("http://{ip}:9197/dmr"),
        search_target: "urn:schemas-upnp-org:device:MediaRenderer:1".into(),
        usn: "uuid:other::urn:schemas-upnp-org:device:MediaRenderer:1".into(),
        server: None,
        headers: vec![],
    }
}

fn ok(mut v: Value) -> Resp {
    v["response_code"] = json!(0);
    Resp::json(200, &v)
}

fn code(c: i64) -> Resp {
    Resp::json(200, &json!({ "response_code": c }))
}

impl FakeHttp for Receiver {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        let Some(path) = r.path.strip_prefix("/YamahaExtendedControl/v1/") else { return Resp::not_found() };
        let query: Vec<String> = r.query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        s.requests.push(if query.is_empty() { path.to_string() } else { format!("{path}?{}", query.join("&")) });
        let (head, call) = path.split_once('/').unwrap_or((path, ""));
        match (head, call) {
            ("system", "getDeviceInfo") => {
                ok(json!({ "model_name": "RX-V685", "destination": "U", "device_id": s.device_id,
                "system_version": 2.73, "api_version": 2.12, "netmodule_version": "2770" }))
            }
            ("system", "getNetworkStatus") => ok(json!({ "network_name": s.name, "connection": "wired" })),
            ("system", "getNameText") => ok(json!({
                "zone_list": [{ "id": "main", "text": "Main" }, { "id": "zone2", "text": "Patio" }],
                "input_list": [{ "id": "hdmi1", "text": "Apple TV" }, { "id": "optical", "text": "" }],
                "sound_program_list": [{ "id": "munich", "text": "Hall in Munich" }],
            })),
            ("system", "getFeatures") => {
                let list: Vec<Value> = INPUTS
                    .iter()
                    .map(|i| json!({ "id": i, "play_info_type": if NETUSB.contains(i) { "netusb" } else { "none" } }))
                    .collect();
                ok(json!({
                    "system": { "func_list": ["wired_lan"], "zone_num": 2, "input_list": list },
                    "zone": [
                        { "id": "main", "func_list": ["power", "volume", "mute", "sound_program"], "input_list": INPUTS,
                          "sound_program_list": ["straight", "munich", "2ch_stereo"],
                          "range_step": [{ "id": "volume", "min": 0, "max": s.zones["main"].max, "step": 1 }] },
                        { "id": "zone2", "func_list": ["power", "volume", "mute"], "input_list": ["spotify", "net_radio", "optical"],
                          "range_step": [{ "id": "volume", "min": 0, "max": s.zones["zone2"].max, "step": 1 }] },
                    ],
                }))
            }
            ("netusb", "getPlayInfo") => {
                ok(json!({ "input": "spotify", "playback": s.playback, "artist": "Miles Davis",
                "album": "Kind of Blue", "track": s.track, "albumart_url": "/YamahaRemoteControl/AllArtwork/0.jpg",
                "play_time": s.play_time, "total_time": 337 }))
            }
            ("netusb", "setPlayback") => {
                let p = r.q("playback").unwrap_or("");
                let now = s.playback.clone();
                s.playback = match (p, now.as_str()) {
                    ("play", _) => "play",
                    ("pause", _) => "pause",
                    ("stop", _) => "stop",
                    ("play_pause", "play") => "pause",
                    ("play_pause", _) => "play",
                    ("next" | "previous", now) => {
                        s.track = format!("{p} track");
                        if now == "play" { "play" } else { "pause" }
                    }
                    _ => return code(3),
                }
                .into();
                ok(json!({}))
            }
            (zone, call) if s.zones.contains_key(zone) => {
                let z = s.zones.get_mut(zone).unwrap();
                let on = z.power == "on";
                match call {
                    "getStatus" => ok(json!({ "power": z.power, "sleep": 0, "volume": z.volume, "mute": z.mute,
                        "max_volume": z.max, "input": z.input, "distribution_enable": true, "sound_program": z.program })),
                    "setPower" => {
                        z.power = match r.q("power") {
                            Some("on") => "on".into(),
                            Some("standby") => "standby".into(),
                            Some("toggle") => {
                                if on {
                                    "standby".into()
                                } else {
                                    "on".into()
                                }
                            }
                            _ => return code(4),
                        };
                        ok(json!({}))
                    }
                    // A zone in standby refuses the rest (guarded).
                    _ if !on => code(5),
                    "setVolume" => {
                        let step = r.q("step").and_then(|v| v.parse().ok()).unwrap_or(1);
                        z.volume = match r.q("volume") {
                            Some("up") => (z.volume + step).min(z.max),
                            Some("down") => (z.volume - step).max(0),
                            Some(v) => match v.parse::<i64>() {
                                Ok(n) if (0..=z.max).contains(&n) => n,
                                _ => return code(4),
                            },
                            None => return code(4),
                        };
                        ok(json!({}))
                    }
                    "setMute" => {
                        z.mute = r.q("enable") == Some("true");
                        ok(json!({}))
                    }
                    "setInput" => {
                        let i = r.q("input").unwrap_or("");
                        if !INPUTS.contains(&i) {
                            return code(4);
                        }
                        z.input = i.into();
                        ok(json!({}))
                    }
                    "setSoundProgram" => {
                        z.program = r.q("program").unwrap_or("").into();
                        ok(json!({}))
                    }
                    _ => code(3),
                }
            }
            _ => code(3),
        }
    }
}
