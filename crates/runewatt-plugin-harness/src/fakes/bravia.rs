//! A simulated Sony BRAVIA TV: the REST API subset on port 80 (`/sony/system`,
//! `/sony/audio`, `/sony/avContent`, `/sony/appControl`) and IRCC remote buttons
//! (`/sony/IRCC`), checking the pre-shared key.

use runewatt_lan::{FakeHttp, Req, Resp, SsdpResponse};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// The remote buttons it knows: (name, IRCC code).
pub const CODES: &[(&str, &str)] = &[
    ("Home", "AAAAAQAAAAEAAABgAw=="),
    ("Play", "AAAAAgAAAJcAAAAaAw=="),
    ("Pause", "AAAAAgAAAJcAAAAZAw=="),
    ("Stop", "AAAAAgAAAJcAAAAYAw=="),
    ("Next", "AAAAAgAAAJcAAAA9Aw=="),
    ("Prev", "AAAAAgAAAJcAAAA8Aw=="),
    ("Netflix", "AAAAAgAAABoAAAB8Aw=="),
];

pub struct State {
    pub model: String,
    pub serial: String,
    pub psk: String,
    /// `active` or `standby`.
    pub power: String,
    pub volume: u32,
    pub max_volume: u32,
    pub mute: bool,
    /// (uri, title, label).
    pub inputs: Vec<(String, String, String)>,
    /// (title, uri).
    pub apps: Vec<(String, String)>,
    /// The content uri showing; None in an app or on the home screen.
    pub playing: Option<String>,
    pub app: Option<String>,
    /// Every IRCC code sent, by name.
    pub buttons: Vec<String>,
    pub offline: bool,
    /// Every method called, in order.
    pub calls: Vec<String>,
}

#[derive(Clone)]
pub struct Tv(pub Arc<Mutex<State>>);

impl Tv {
    pub fn new(model: &str, serial: &str, psk: &str) -> Self {
        Tv(Arc::new(Mutex::new(State {
            model: model.into(),
            serial: serial.into(),
            psk: psk.into(),
            power: "active".into(),
            volume: 18,
            max_volume: 100,
            mute: false,
            inputs: vec![
                ("extInput:hdmi?port=1".into(), "HDMI 1".into(), String::new()),
                ("extInput:hdmi?port=2".into(), "HDMI 2".into(), "PlayStation".into()),
            ],
            apps: vec![
                ("Netflix".into(), "com.sony.dtv.com.netflix.ninja.com.netflix.ninja.MainActivity".into()),
                ("YouTube".into(), "com.sony.dtv.com.google.android.youtube.tv".into()),
            ],
            playing: Some("extInput:hdmi?port=2".into()),
            app: None,
            buttons: vec![],
            offline: false,
            calls: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Its answer to an SSDP search for the ScalarWebAPI service from `ip`.
    pub fn ssdp(&self, ip: &str) -> SsdpResponse {
        let s = self.state();
        SsdpResponse {
            address: ip.into(),
            location: format!("http://{ip}:52323/dmr.xml"),
            search_target: "urn:schemas-sony-com:service:ScalarWebAPI:1".into(),
            usn: format!("uuid:00000000-0000-1010-8000-{}::urn:schemas-sony-com:service:ScalarWebAPI:1", s.serial),
            server: Some("Linux/4.9 UPnP/1.0 Sony-BDP/2.0".into()),
            headers: vec![],
        }
    }
}

fn ok(result: Value) -> Resp {
    Resp::json(200, &json!({ "result": result, "id": 1 }))
}

fn refuse(code: i64, msg: &str) -> Resp {
    Resp::json(200, &json!({ "error": [code, msg], "id": 1 }))
}

impl FakeHttp for Tv {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if r.method != "POST" || !r.path.starts_with("/sony/") {
            return Resp::not_found();
        }
        if r.header("X-Auth-PSK") != Some(s.psk.as_str()) {
            return Resp::text(403, "Forbidden");
        }
        let service = r.path["/sony/".len()..].to_string();
        if service == "IRCC" {
            let body = String::from_utf8_lossy(&r.body).to_string();
            let Some(code) = body.split("<IRCCCode>").nth(1).and_then(|b| b.split("</IRCCCode>").next()) else {
                return Resp::text(500, "no code");
            };
            let Some((name, _)) = CODES.iter().find(|(_, c)| *c == code) else { return Resp::text(500, "bad code") };
            s.buttons.push(name.to_string());
            return Resp::text(200, "");
        }
        let req: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        let method = req["method"].as_str().unwrap_or("").to_string();
        let p = req["params"][0].clone();
        s.calls.push(method.clone());
        let on = s.power == "active";
        match (service.as_str(), method.as_str()) {
            ("system", "getSystemInformation") => ok(json!([{
                "product": "TV", "region": "US", "language": "eng", "model": s.model, "serial": s.serial,
                "macAddr": "fc:f1:52:12:34:56", "name": "BRAVIA", "generation": "5.6.0", "area": "USA", "cid": "x"
            }])),
            ("system", "getPowerStatus") => ok(json!([{ "status": s.power }])),
            ("system", "setPowerStatus") => {
                let up = p["status"] == true;
                s.power = if up { "active" } else { "standby" }.into();
                if !up {
                    s.app = None;
                }
                ok(json!([]))
            }
            ("system", "getRemoteControllerInfo") => {
                let list: Vec<Value> = CODES.iter().map(|(n, c)| json!({ "name": n, "value": c })).collect();
                ok(json!([{ "bundled": true, "type": "IR_REMOTE_BUNDLE_TYPE_AEP_N" }, list]))
            }
            ("audio", _) if !on => refuse(40005, "Display Is Turned off"),
            ("audio", "getVolumeInformation") => ok(json!([[
                { "target": "speaker", "volume": s.volume, "mute": s.mute, "maxVolume": s.max_volume, "minVolume": 0 },
                { "target": "headphone", "volume": 5, "mute": false, "maxVolume": 100, "minVolume": 0 }
            ]])),
            ("audio", "setAudioVolume") => {
                let v = p["volume"].as_str().unwrap_or("");
                let n = if let Some(d) = v.strip_prefix('+') {
                    s.volume + d.parse::<u32>().unwrap_or(0)
                } else if let Some(d) = v.strip_prefix('-') {
                    s.volume.saturating_sub(d.parse::<u32>().unwrap_or(0))
                } else {
                    v.parse().unwrap_or(s.volume)
                };
                s.volume = n.min(s.max_volume);
                ok(json!([]))
            }
            ("audio", "setAudioMute") => {
                s.mute = p["status"] == true;
                ok(json!([]))
            }
            ("avContent", "getCurrentExternalInputsStatus") => {
                let list: Vec<Value> = s
                    .inputs
                    .iter()
                    .map(|(uri, title, label)| {
                        json!({ "uri": uri, "title": title, "label": label, "connection": true, "icon": "meta:hdmi" })
                    })
                    .collect();
                ok(json!([list]))
            }
            ("avContent", "getPlayingContentInfo") => match (&s.playing, &s.app, on) {
                (Some(uri), None, true) => {
                    let title = s.inputs.iter().find(|i| i.0 == *uri).map(|i| i.1.clone()).unwrap_or_default();
                    ok(json!([{ "uri": uri, "source": "extInput:hdmi", "title": title }]))
                }
                (_, _, false) => refuse(40005, "Display Is Turned off"),
                _ => refuse(7, "Illegal State"),
            },
            ("avContent", "setPlayContent") => {
                let uri = p["uri"].as_str().unwrap_or("").to_string();
                if !s.inputs.iter().any(|i| i.0 == uri) {
                    return refuse(3, "Illegal Argument");
                }
                s.playing = Some(uri);
                s.app = None;
                ok(json!([]))
            }
            ("appControl", "getApplicationList") => {
                let list: Vec<Value> =
                    s.apps.iter().map(|(t, u)| json!({ "title": t, "uri": u, "icon": "" })).collect();
                ok(json!([list]))
            }
            ("appControl", "setActiveApp") => {
                let uri = p["uri"].as_str().unwrap_or("").to_string();
                if !s.apps.iter().any(|a| a.1 == uri) {
                    return refuse(3, "Illegal Argument");
                }
                s.app = Some(uri);
                ok(json!([]))
            }
            _ => refuse(12, "No Such Method"),
        }
    }
}
