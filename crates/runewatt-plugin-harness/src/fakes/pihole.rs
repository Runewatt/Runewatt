//! A simulated Pi-hole: version 6's REST API (`/api/auth`, `/api/stats/summary`,
//! `/api/dns/blocking`, `/api/info/version`) or version 5's `/admin/api.php`.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct State {
    /// 6 or 5.
    pub version: u8,
    /// The web password (6) or API token (5); empty for none.
    pub password: String,
    pub queries: u64,
    pub blocked: u64,
    pub blocking: bool,
    /// Seconds until blocking comes back on by itself.
    pub timer: Option<f64>,
    pub ftl_remote: String,
    /// Session ids handed out and still valid.
    pub sessions: Vec<String>,
    pub max_sessions: usize,
    /// Every session ever handed out.
    pub sign_ins: usize,
    pub signed_out: usize,
    pub offline: bool,
}

#[derive(Clone)]
pub struct PiHole(pub Arc<Mutex<State>>);

impl PiHole {
    pub fn v6(password: &str) -> Self {
        PiHole(Arc::new(Mutex::new(State {
            version: 6,
            password: password.into(),
            queries: 48211,
            blocked: 7311,
            blocking: true,
            timer: None,
            ftl_remote: "v6.0.2".into(),
            sessions: vec![],
            max_sessions: 16,
            sign_ins: 0,
            signed_out: 0,
            offline: false,
        })))
    }

    pub fn v5(token: &str) -> Self {
        let p = Self::v6(token);
        p.state().version = 5;
        p
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Every session runs out (Pi-hole restarted, or the validity passed).
    pub fn expire(&self) {
        self.state().sessions.clear();
    }
}

fn percent(s: &State) -> f64 {
    if s.queries == 0 { 0.0 } else { s.blocked as f64 * 100.0 / s.queries as f64 }
}

fn blocking(s: &State) -> Value {
    json!({ "blocking": if s.blocking { "enabled" } else { "disabled" }, "timer": s.timer, "took": 0.0001 })
}

fn unauthorized() -> Resp {
    Resp::json(
        401,
        &json!({ "error": { "key": "unauthorized", "message": "Unauthorized", "hint": null }, "took": 0.0 }),
    )
}

impl PiHole {
    fn v6_handle(s: &mut State, r: &Req) -> Resp {
        let path = r.path.as_str();
        if path == "/api/auth" && r.method == "POST" {
            let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
            if body["password"].as_str() != Some(s.password.as_str()) {
                return unauthorized();
            }
            if s.password.is_empty() {
                return Resp::json(
                    200,
                    &json!({ "session": { "valid": true, "totp": false, "sid": null, "validity": -1, "message": "no password set" } }),
                );
            }
            if s.sessions.len() >= s.max_sessions {
                return Resp::json(
                    429,
                    &json!({ "error": { "key": "api_seats_exceeded", "message": "API seats exceeded" } }),
                );
            }
            s.sign_ins += 1;
            let sid = format!("sid{}", s.sign_ins);
            s.sessions.push(sid.clone());
            return Resp::json(
                200,
                &json!({ "session": { "valid": true, "totp": false, "sid": sid, "csrf": "c", "validity": 1800, "message": "password correct" } }),
            );
        }
        let sid = r.header("x-ftl-sid").unwrap_or("");
        if !s.password.is_empty() && !s.sessions.iter().any(|x| x == sid) {
            return unauthorized();
        }
        match (r.method.as_str(), path) {
            ("DELETE", "/api/auth") => {
                s.sessions.retain(|x| x != sid);
                s.signed_out += 1;
                Resp { status: 204, headers: vec![], body: vec![] }
            }
            ("GET", "/api/stats/summary") => Resp::json(
                200,
                &json!({ "queries": { "total": s.queries, "blocked": s.blocked, "percent_blocked": percent(s), "unique_domains": 3120,
                                      "forwarded": 30111, "cached": 10789 },
                         "clients": { "active": 23, "total": 31 },
                         "gravity": { "domains_being_blocked": 182344, "last_update": 1733800000 }, "took": 0.002 }),
            ),
            ("GET", "/api/dns/blocking") => Resp::json(200, &blocking(s)),
            ("POST", "/api/dns/blocking") => {
                let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                let Some(on) = body["blocking"].as_bool() else {
                    return Resp::json(
                        400,
                        &json!({ "error": { "key": "bad_request", "message": "blocking missing" } }),
                    );
                };
                s.blocking = on;
                s.timer = if on { None } else { body["timer"].as_f64() };
                Resp::json(200, &blocking(s))
            }
            ("GET", "/api/info/version") => Resp::json(
                200,
                &json!({ "version": {
                    "core": { "local": { "version": "v6.0.4", "branch": "master" }, "remote": { "version": "v6.0.4" } },
                    "web": { "local": { "version": "v6.0.1" }, "remote": { "version": "v6.0.1" } },
                    "ftl": { "local": { "version": "v6.0.2" }, "remote": { "version": s.ftl_remote } } }, "took": 0.01 }),
            ),
            _ => Resp::not_found(),
        }
    }

    fn v5_handle(s: &mut State, r: &Req) -> Resp {
        if r.path != "/admin/api.php" {
            return Resp::not_found();
        }
        let q = |k: &str| r.query.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        if !s.password.is_empty() && q("auth").as_deref() != Some(s.password.as_str()) {
            return Resp::json(200, &json!([]));
        }
        if q("enable").is_some() {
            s.blocking = true;
            return Resp::json(200, &json!({ "status": "enabled" }));
        }
        if q("disable").is_some() {
            s.blocking = false;
            return Resp::json(200, &json!({ "status": "disabled" }));
        }
        if q("versions").is_some() {
            return Resp::json(
                200,
                &json!({ "core_update": false, "web_update": false, "FTL_update": true, "core_current": "v5.18.3",
                         "web_current": "v5.21", "FTL_current": "v5.25.2" }),
            );
        }
        if q("summaryRaw").is_some() {
            return Resp::json(
                200,
                &json!({ "domains_being_blocked": 120044, "dns_queries_today": s.queries, "ads_blocked_today": s.blocked,
                         "ads_percentage_today": percent(s), "unique_clients": 14,
                         "status": if s.blocking { "enabled" } else { "disabled" } }),
            );
        }
        Resp::json(200, &json!([]))
    }
}

impl FakeHttp for PiHole {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if s.version == 5 {
            if r.path.starts_with("/api/") {
                return Resp::not_found();
            }
            return Self::v5_handle(&mut s, r);
        }
        Self::v6_handle(&mut s, r)
    }
}
