//! A made-up pool controller with a small web API, the kind of device the HTTP devices plugin is
//! for: `GET /status` (JSON), `GET /info.txt` (text), `POST /pump` with `{"state": "on"}`,
//! `PUT /speed` with `{"rpm": 1200}`, `POST /backwash`, and `POST /light?on=1` for a lamp
//! nothing reads back. With `token` set, every request needs `Authorization: Bearer <token>`.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::json;
use std::sync::{Arc, Mutex};

pub struct State {
    pub token: Option<String>,
    pub temp: f64,
    pub pump: bool,
    pub rpm: i64,
    /// 0 idle, 1 heating, 2 cooling.
    pub mode: u8,
    pub backwashes: u32,
    pub light: bool,
    pub offline: bool,
    /// Every request as `METHOD /path body`.
    pub seen: Vec<String>,
}

#[derive(Clone)]
pub struct Pool(pub Arc<Mutex<State>>);

impl Pool {
    pub fn new() -> Self {
        Pool(Arc::new(Mutex::new(State {
            token: None,
            temp: 26.54,
            pump: true,
            rpm: 1800,
            mode: 1,
            backwashes: 0,
            light: false,
            offline: false,
            seen: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

impl Default for Pool {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeHttp for Pool {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "busy");
        }
        let line = format!("{} {} {}", r.method, r.path, r.text()).trim_end().to_string();
        s.seen.push(line);
        if let Some(t) = &s.token
            && r.header("authorization") != Some(&format!("Bearer {t}"))
        {
            return Resp::json(401, &json!({ "error": "unauthorized" }));
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/status") => Resp::json(
                200,
                &json!({ "temp": s.temp, "pump": if s.pump { "on" } else { "off" }, "mode": s.mode,
                    "flow": { "rpm": s.rpm, "lpm": if s.pump { 42 } else { 0 } }, "filters": [{ "dp": 0.31 }] }),
            ),
            ("GET", "/info.txt") => Resp::text(200, "fw=2.1.7\nuptime=86400\n"),
            ("POST", "/pump") => match r.json()["state"].as_str() {
                Some("on") => {
                    s.pump = true;
                    Resp::json(200, &json!({ "ok": true }))
                }
                Some("off") => {
                    s.pump = false;
                    Resp::json(200, &json!({ "ok": true }))
                }
                _ => Resp::json(400, &json!({ "error": "state must be on or off" })),
            },
            ("PUT", "/speed") => match r.json()["rpm"].as_i64() {
                Some(n) if (600..=3450).contains(&n) => {
                    s.rpm = n;
                    Resp::json(200, &json!({ "rpm": n }))
                }
                _ => Resp::json(400, &json!({ "error": "rpm must be a whole number from 600 to 3450" })),
            },
            ("POST", "/backwash") => {
                s.backwashes += 1;
                Resp::json(202, &json!({ "started": true }))
            }
            ("POST", "/light") => {
                s.light = r.q("on") == Some("1");
                Resp::text(200, "OK")
            }
            _ => Resp::not_found(),
        }
    }
}
