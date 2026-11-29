//! A simulated WLED controller: `GET /json`, `/json/state`, `/presets.json` and
//! `POST /json/state` with partial states.

use runewatt_lan::{FakeHttp, MdnsService, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const EFFECTS: [&str; 4] = ["Solid", "Blink", "Breathe", "Rainbow"];

pub struct State {
    pub name: String,
    pub mac: String,
    pub rgbw: bool,
    pub on: bool,
    pub bri: u64,
    pub color: Vec<u64>,
    pub fx: u64,
    pub ps: i64,
    /// (id, name, fx it switches to).
    pub presets: Vec<(i64, String, u64)>,
    /// Every POSTed body.
    pub posts: Vec<Value>,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Controller(pub Arc<Mutex<State>>);

impl Controller {
    pub fn new(name: &str, mac: &str, rgbw: bool) -> Self {
        Controller(Arc::new(Mutex::new(State {
            name: name.into(),
            mac: mac.into(),
            rgbw,
            on: true,
            bri: 128,
            color: if rgbw { vec![255, 160, 0, 0] } else { vec![255, 160, 0] },
            fx: 0,
            ps: -1,
            presets: vec![(1, "Evening".into(), 2), (2, "Party".into(), 3)],
            posts: vec![],
            offline: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Its mDNS announcement at `ip`.
    pub fn mdns(&self, ip: &str) -> MdnsService {
        // One lock: guards in a struct expression live until its end, so a second would deadlock.
        let s = self.state();
        MdnsService {
            instance_name: s.name.clone(),
            service_type: "_wled._tcp.local.".into(),
            hostname: format!("wled-{}.local.", &s.mac[6..]),
            addresses: vec![ip.into()],
            port: 80,
            txt: vec![("mac".into(), s.mac.clone())],
        }
    }

    fn state_json(s: &State) -> Value {
        json!({ "on": s.on, "bri": s.bri, "transition": 7, "ps": s.ps, "pl": -1, "mainseg": 0, "seg": [
            { "id": 0, "start": 0, "stop": 60, "len": 60, "col": [s.color, [0, 0, 0], [0, 0, 0]], "fx": s.fx, "sx": 128, "ix": 128, "pal": 0, "on": true, "bri": 255 },
        ] })
    }
}

impl FakeHttp for Controller {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/json") => Resp::json(
                200,
                &json!({
                    "state": Self::state_json(&s),
                    "info": { "ver": "0.15.0", "vid": 2410270, "name": s.name, "mac": s.mac, "brand": "WLED",
                              "leds": { "count": 60, "rgbw": s.rgbw, "wv": s.rgbw, "cct": 0, "maxpwr": 850 } },
                    "effects": EFFECTS,
                    "palettes": ["Default"],
                }),
            ),
            ("GET", "/json/state") => Resp::json(200, &Self::state_json(&s)),
            ("GET", "/presets.json") => {
                let mut p = json!({ "0": {} });
                for (id, name, fx) in &s.presets {
                    p[id.to_string()] = json!({ "n": name, "on": true, "seg": [{ "fx": fx }] });
                }
                Resp::json(200, &p)
            }
            ("POST", "/json/state") => {
                let Ok(b) = serde_json::from_slice::<Value>(&r.body) else { return Resp::text(400, "bad json") };
                s.posts.push(b.clone());
                if let Some(on) = b["on"].as_bool() {
                    s.on = on;
                }
                if let Some(bri) = b["bri"].as_u64() {
                    s.bri = bri;
                }
                if let Some(ps) = b["ps"].as_i64()
                    && let Some(fx) = s.presets.iter().find(|p| p.0 == ps).map(|p| p.2)
                {
                    s.ps = ps;
                    s.fx = fx;
                    s.on = true;
                }
                if let Some(seg) = b["seg"].get(0) {
                    if let Some(c) = seg["col"][0].as_array() {
                        s.color = c.iter().filter_map(Value::as_u64).collect();
                        s.ps = -1;
                    }
                    if let Some(fx) = seg["fx"].as_u64() {
                        s.fx = fx;
                        s.ps = -1;
                    }
                }
                if b["v"].as_bool() == Some(true) {
                    Resp::json(200, &Self::state_json(&s))
                } else {
                    Resp::json(200, &json!({ "success": true }))
                }
            }
            _ => Resp::not_found(),
        }
    }
}
