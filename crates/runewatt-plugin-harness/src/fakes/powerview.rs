//! Simulated PowerView Gen 2 hub / Gen 3 gateway.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct ShadeState {
    pub id: i64,
    pub name: String,
    /// 0.0 closed .. 1.0 open
    pub primary: f64,
    pub battery: i64,
    pub moving: bool,
}

#[derive(Debug, Clone)]
pub struct State {
    pub generation: u8,
    pub shades: Vec<ShadeState>,
    pub requests: Vec<String>,
}

#[derive(Clone)]
pub struct Hub(pub Arc<Mutex<State>>);

fn b64(s: &str) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let d = s.as_bytes();
    let mut out = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

impl Hub {
    pub fn new(generation: u8) -> Self {
        let shades = vec![
            ShadeState { id: 11, name: "Living Room Left".into(), primary: 1.0, battery: 3, moving: false },
            ShadeState { id: 13, name: "Right".into(), primary: 0.0, battery: 3, moving: false },
            ShadeState { id: 22, name: "Bedroom".into(), primary: 0.5, battery: 2, moving: false },
        ];
        Hub(Arc::new(Mutex::new(State { generation, shades, requests: vec![] })))
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn shade(&self, id: i64) -> ShadeState {
        self.state().shades.into_iter().find(|s| s.id == id).unwrap()
    }
}

impl FakeHttp for Hub {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(format!("{} {}", r.method, r.url));
        if r.scheme != "http" {
            return Resp::text(400, "the hub only speaks plain HTTP");
        }
        let generation = s.generation;
        match (generation, r.method.as_str(), r.path.as_str()) {
            (3, "GET", "/gateway/info") => Resp::json(
                200,
                &json!({ "config": { "firmware": { "mainProcessor": { "name": "PowerView Gateway", "revision": 3, "subRevision": 1, "build": 485 } } } }),
            ),
            (3, "GET", "/home/shades" | "/home/shades/") => {
                let list: Vec<Value> = s
                    .shades
                    .iter()
                    .map(|x| {
                        json!({
                            "id": x.id, "type": 9, "name": b64(&x.name), "ptName": x.name, "roomId": 1, "capabilities": 7,
                            "powerType": 2, "batteryStatus": x.battery,
                            "positions": { "primary": x.primary, "secondary": 0, "tilt": 0, "velocity": 0 }
                        })
                    })
                    .collect();
                Resp::json(200, &Value::Array(list))
            }
            (3, "PUT", "/home/shades/positions") => {
                let ids: Vec<i64> = r.q("ids").unwrap_or("").split(',').filter_map(|x| x.parse().ok()).collect();
                let p = r.json()["positions"]["primary"].as_f64();
                let Some(p) = p else {
                    return Resp::json(400, &json!({ "errMsg": "positions.primary required" }));
                };
                for x in s.shades.iter_mut().filter(|x| ids.contains(&x.id)) {
                    x.primary = p;
                    x.moving = true;
                }
                Resp::json(200, &json!({ "responseType": 0 }))
            }
            (3, "PUT", "/home/shades/stop") => {
                let ids: Vec<i64> = r.q("ids").unwrap_or("").split(',').filter_map(|x| x.parse().ok()).collect();
                for x in s.shades.iter_mut().filter(|x| ids.contains(&x.id)) {
                    x.moving = false;
                }
                Resp::json(200, &json!({}))
            }
            (2, "GET", "/api/fwversion") => Resp::json(
                200,
                &json!({ "firmware": { "mainProcessor": { "name": "PV Hub2.0", "revision": 2, "subRevision": 0, "build": 1056 } } }),
            ),
            (2, "GET", "/api/shades") => {
                let data: Vec<Value> = s
                    .shades
                    .iter()
                    .map(|x| {
                        json!({
                            "id": x.id, "name": b64(&x.name), "roomId": 1, "type": 6, "batteryStrength": 160 + x.battery,
                            "positions": { "posKind1": 1, "position1": (x.primary * 65535.0).round() as i64 }
                        })
                    })
                    .collect();
                Resp::json(
                    200,
                    &json!({ "shadeIds": s.shades.iter().map(|x| x.id).collect::<Vec<_>>(), "shadeData": data }),
                )
            }
            (2, "PUT", p) if p.starts_with("/api/shades/") => {
                let id: i64 = p["/api/shades/".len()..].parse().unwrap_or(-1);
                let b = r.json();
                let Some(x) = s.shades.iter_mut().find(|x| x.id == id) else {
                    return Resp::not_found();
                };
                if b["shade"]["motion"] == "stop" {
                    x.moving = false;
                } else if let Some(raw) = b["shade"]["positions"]["position1"].as_f64() {
                    if b["shade"]["positions"]["posKind1"] != 1 {
                        return Resp::json(400, &json!({ "message": "posKind1 must be 1 for the primary rail" }));
                    }
                    x.primary = raw / 65535.0;
                    x.moving = true;
                } else {
                    return Resp::json(400, &json!({ "message": "bad shade body" }));
                }
                let echo = json!({ "shade": { "id": x.id, "positions": { "posKind1": 1, "position1": (x.primary * 65535.0).round() as i64 } } });
                Resp::json(200, &echo)
            }
            _ => Resp::not_found(),
        }
    }
}
