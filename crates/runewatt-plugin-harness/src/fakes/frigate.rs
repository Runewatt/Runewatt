//! A simulated Frigate NVR's HTTP API: `/api/version`, `/api/config` (a front door camera
//! tracking people and cars with a porch zone and a go2rtc restream, and a garage camera
//! without one), `/api/events` (the events in [`State::events`]), `/api/stats`, and
//! `POST /api/login` when [`Frigate::with_login`] turns sign-in on: then every other call wants
//! the `frigate_token` cookie it handed out.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct State {
    /// User and password when sign-in is on.
    pub login: Option<(String, String)>,
    /// The token Frigate takes right now.
    pub token: Option<String>,
    pub logins: u32,
    pub events: Vec<Value>,
    /// Cameras missing from `/api/stats` (Frigate lost them).
    pub dropped: Vec<String>,
    pub offline: bool,
    pub requests: Vec<String>,
}

#[derive(Clone)]
pub struct Frigate(pub Arc<Mutex<State>>);

impl Frigate {
    pub fn new() -> Self {
        Frigate(Arc::new(Mutex::new(State {
            login: None,
            token: None,
            logins: 0,
            events: vec![],
            dropped: vec![],
            offline: false,
            requests: vec![],
        })))
    }

    pub fn with_login(self, user: &str, password: &str) -> Self {
        self.state().login = Some((user.into(), password.into()));
        self
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// An object in view: `camera`, `label`, `zones`.
    pub fn event(camera: &str, label: &str, zones: &[&str]) -> Value {
        json!({
            "id": format!("1700000000.{camera}-{label}"),
            "camera": camera, "label": label, "sub_label": null, "zones": zones,
            "start_time": 1700000000.0, "end_time": null, "false_positive": false,
            "has_clip": true, "has_snapshot": true, "top_score": 0.81,
        })
    }

    fn config() -> Value {
        json!({
            "mqtt": { "enabled": false },
            "go2rtc": { "streams": { "front_door": ["rtsp://192.168.1.60:554/stream1"] } },
            "cameras": {
                "front_door": {
                    "enabled": true,
                    "objects": { "track": ["person", "car"] },
                    "record": { "enabled": true },
                    "zones": { "porch": { "coordinates": "0,0,1,1", "objects": ["person"] } },
                },
                "garage": {
                    "enabled": true,
                    "objects": { "track": ["person"] },
                    "record": { "enabled": false },
                    "zones": {},
                },
                "attic": { "enabled": false, "objects": { "track": ["person"] } },
            },
        })
    }
}

impl Default for Frigate {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeHttp for Frigate {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(format!("{} {}", r.method, r.path));
        if s.offline {
            return Resp::text(502, "Bad Gateway");
        }
        if r.is("POST", "/api/login") {
            let body = r.json();
            let ok = s.login.as_ref().is_some_and(|(u, p)| body["user"] == *u && body["password"] == *p);
            if !ok {
                return Resp::json(401, &json!({ "message": "Login failed" }));
            }
            s.logins += 1;
            let token = format!("eyJhbGciOiJIUzI1NiJ9.fake{}.sig", s.logins);
            s.token = Some(token.clone());
            let mut resp = Resp::json(200, &json!({}));
            resp.headers.push(("set-cookie".into(), format!("frigate_token={token}; Path=/; HttpOnly; SameSite=lax")));
            return resp;
        }
        if s.login.is_some() {
            let want = s.token.as_ref().map(|t| format!("frigate_token={t}"));
            if want.is_none() || r.header("cookie") != want.as_deref() {
                return Resp::text(401, "Unauthorized");
            }
        }
        match r.path.as_str() {
            "/api/version" => Resp::text(200, "0.14.1-f4f3cfa"),
            "/api/config" => Resp::json(200, &Self::config()),
            "/api/events" => {
                let live: Vec<Value> = if r.q("in_progress") == Some("1") {
                    s.events.iter().filter(|e| e["end_time"].is_null()).cloned().collect()
                } else {
                    s.events.clone()
                };
                Resp::json(200, &Value::Array(live))
            }
            "/api/stats" => {
                let mut cams = serde_json::Map::new();
                for c in ["front_door", "garage"] {
                    if !s.dropped.iter().any(|d| d == c) {
                        cams.insert(c.into(), json!({ "camera_fps": 5.0, "process_fps": 5.0, "detection_fps": 1.2, "detection_enabled": 1 }));
                    }
                }
                Resp::json(
                    200,
                    &json!({
                        "cameras": cams,
                        "detectors": { "coral": { "inference_speed": 8.42, "detection_start": 0.0, "pid": 410 } },
                        "service": {
                            "uptime": 3600, "version": "0.14.1-f4f3cfa",
                            "storage": {
                                "/media/frigate/recordings": { "total": 1000000.0, "used": 250000.0, "free": 750000.0, "mount_type": "ext4" },
                                "/dev/shm": { "total": 512.0, "used": 30.0, "free": 482.0, "mount_type": "tmpfs" }
                            }
                        }
                    }),
                )
            }
            _ => Resp::not_found(),
        }
    }
}
