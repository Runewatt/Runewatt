//! A simulated Nanoleaf panel set: the Open API on port 16021, pairing with
//! `POST /api/v1/new` while its power button is held, and `GET /api/v1/<token>/`,
//! `PUT .../state` and `PUT .../effects` with a token it gave.

use runewatt_lan::{FakeHttp, MdnsService, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const EFFECTS: [&str; 4] = ["Flames", "Forest", "Northern Lights", "Snowfall"];

pub struct State {
    pub name: String,
    pub serial: String,
    pub model: String,
    pub on: bool,
    pub brightness: u64,
    pub hue: u64,
    pub sat: u64,
    pub ct: u64,
    /// "hs", "ct" or "effect".
    pub color_mode: String,
    pub effect: String,
    pub effects: Vec<String>,
    /// Tokens it has given and still takes.
    pub tokens: Vec<String>,
    /// The power button is being held: the next `POST /api/v1/new` gets a token.
    pub pairing: bool,
    /// `POST /api/v1/new` asks it refused.
    pub refused: u32,
    /// Every PUT: (path after the token, body).
    pub puts: Vec<(String, Value)>,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Panel(pub Arc<Mutex<State>>);

impl Panel {
    pub fn new(name: &str, serial: &str, model: &str) -> Self {
        Panel(Arc::new(Mutex::new(State {
            name: name.into(),
            serial: serial.into(),
            model: model.into(),
            on: true,
            brightness: 60,
            hue: 30,
            sat: 90,
            ct: 2700,
            color_mode: "effect".into(),
            effect: "Forest".into(),
            effects: EFFECTS.iter().map(ToString::to_string).collect(),
            tokens: vec![],
            pairing: false,
            refused: 0,
            puts: vec![],
            offline: false,
        })))
    }

    pub fn canvas(n: u32) -> Self {
        Self::new(&format!("Canvas {n:04X}"), &format!("S19{n:06}"), "NL29")
    }

    pub fn shapes(n: u32) -> Self {
        Self::new(&format!("Shapes {n:04X}"), &format!("S20{n:06}"), "NL42")
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Hold the power button: pairing is open for the next ask.
    pub fn hold_button(&self) {
        self.state().pairing = true;
    }

    /// Its mDNS announcement at `ip`.
    pub fn mdns(&self, ip: &str) -> MdnsService {
        let s = self.state();
        MdnsService {
            instance_name: s.name.clone(),
            service_type: "_nanoleafapi._tcp.local.".into(),
            hostname: format!("{}.local.", s.serial.to_ascii_lowercase()),
            addresses: vec![ip.into()],
            port: 16021,
            txt: vec![("md".into(), s.model.clone()), ("srcvers".into(), "6.5.1".into())],
        }
    }

    fn info(s: &State) -> Value {
        json!({
            "name": s.name,
            "serialNo": s.serial,
            "manufacturer": "Nanoleaf",
            "firmwareVersion": "6.5.1",
            "hardwareVersion": "1.6-2",
            "model": s.model,
            "state": {
                "on": { "value": s.on },
                "brightness": { "value": s.brightness, "max": 100, "min": 0 },
                "hue": { "value": s.hue, "max": 360, "min": 0 },
                "sat": { "value": s.sat, "max": 100, "min": 0 },
                "ct": { "value": s.ct, "max": 6500, "min": 1200 },
                "colorMode": s.color_mode,
            },
            "effects": { "select": s.effect, "effectsList": s.effects },
            "panelLayout": { "layout": { "numPanels": 9, "sideLength": 100, "positionData": [] } },
        })
    }
}

fn empty(status: u16) -> Resp {
    Resp { status, headers: vec![], body: vec![] }
}

impl FakeHttp for Panel {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if r.is("POST", "/api/v1/new") {
            if !s.pairing {
                s.refused += 1;
                return empty(403);
            }
            s.pairing = false;
            let token = format!("tok{}{}", s.serial, s.tokens.len() + 1);
            s.tokens.push(token.clone());
            return Resp::json(200, &json!({ "auth_token": token }));
        }
        let Some(rest) = r.path.strip_prefix("/api/v1/") else { return Resp::not_found() };
        let (token, path) = rest.split_once('/').unwrap_or((rest, ""));
        if !s.tokens.iter().any(|t| t == token) {
            return empty(401);
        }
        match (r.method.as_str(), path) {
            ("GET", "") => Resp::json(200, &Self::info(&s)),
            ("PUT", "state") => {
                let Ok(b) = serde_json::from_slice::<Value>(&r.body) else { return empty(400) };
                s.puts.push(("state".into(), b.clone()));
                if let Some(on) = b["on"]["value"].as_bool() {
                    s.on = on;
                }
                if let Some(v) = b["brightness"]["value"].as_u64() {
                    s.brightness = v.min(100);
                }
                if let Some(v) = b["hue"]["value"].as_u64() {
                    s.hue = v.min(360);
                    s.color_mode = "hs".into();
                    s.effect = "*Solid*".into();
                }
                if let Some(v) = b["sat"]["value"].as_u64() {
                    s.sat = v.min(100);
                    s.color_mode = "hs".into();
                    s.effect = "*Solid*".into();
                }
                if let Some(v) = b["ct"]["value"].as_u64() {
                    s.ct = v.clamp(1200, 6500);
                    s.color_mode = "ct".into();
                    s.effect = "*Solid*".into();
                }
                empty(204)
            }
            ("PUT", "effects") => {
                let Ok(b) = serde_json::from_slice::<Value>(&r.body) else { return empty(400) };
                s.puts.push(("effects".into(), b.clone()));
                let Some(name) = b["select"].as_str() else { return empty(400) };
                if !s.effects.iter().any(|e| e == name) {
                    return empty(404);
                }
                s.effect = name.into();
                s.color_mode = "effect".into();
                s.on = true;
                empty(204)
            }
            _ => Resp::not_found(),
        }
    }
}
