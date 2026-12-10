//! A simulated AdGuard Home: its `/control` HTTP API with basic auth.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct State {
    pub username: String,
    pub password: String,
    pub queries: u64,
    pub blocked: u64,
    pub protection: bool,
    /// Milliseconds until protection comes back on by itself.
    pub pause_ms: Option<u64>,
    pub filtering: bool,
    /// Filter update interval in hours, which must survive a filtering change.
    pub interval: u64,
    pub safe_browsing: bool,
    pub parental: bool,
    pub safe_search: bool,
    /// Safe search's per-engine switches, which must survive a change.
    pub youtube: bool,
    pub refreshed: usize,
    pub new_version: String,
    /// The update check is turned off (Docker images).
    pub updates_disabled: bool,
    pub offline: bool,
}

#[derive(Clone)]
pub struct AdGuard(pub Arc<Mutex<State>>);

impl AdGuard {
    pub fn new(username: &str, password: &str) -> Self {
        AdGuard(Arc::new(Mutex::new(State {
            username: username.into(),
            password: password.into(),
            queries: 20000,
            blocked: 2500,
            protection: true,
            pause_ms: None,
            filtering: true,
            interval: 12,
            safe_browsing: false,
            parental: false,
            safe_search: false,
            youtube: false,
            refreshed: 0,
            new_version: String::new(),
            updates_disabled: false,
            offline: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

const VERSION: &str = "v0.107.55";

pub(crate) fn b64(s: &str) -> String {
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

fn ok() -> Resp {
    Resp::text(200, "OK")
}

fn safe_search(s: &State) -> Value {
    json!({ "enabled": s.safe_search, "bing": true, "duckduckgo": true, "ecosia": true, "google": true,
            "pixabay": true, "yandex": true, "youtube": s.youtube })
}

impl FakeHttp for AdGuard {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if !s.username.is_empty() {
            let want = format!("Basic {}", b64(&format!("{}:{}", s.username, s.password)));
            if r.header("authorization") != Some(want.as_str()) {
                return Resp::text(401, "Unauthorized");
            }
        }
        let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/control/status") => Resp::json(
                200,
                &json!({ "dns_addresses": ["192.168.1.2"], "dns_port": 53, "http_port": 80, "protection_enabled": s.protection,
                         "protection_disabled_duration": s.pause_ms.unwrap_or(0), "dhcp_available": true, "running": true,
                         "version": VERSION, "language": "en" }),
            ),
            ("GET", "/control/stats") => Resp::json(
                200,
                &json!({ "time_units": "hours", "num_dns_queries": s.queries, "num_blocked_filtering": s.blocked,
                         "num_replaced_safebrowsing": 3, "num_replaced_safesearch": 12, "num_replaced_parental": 0,
                         "avg_processing_time": 0.01234, "top_queried_domains": [], "top_clients": [], "top_blocked_domains": [],
                         "dns_queries": [], "blocked_filtering": [] }),
            ),
            ("GET", "/control/filtering/status") => Resp::json(
                200,
                &json!({ "enabled": s.filtering, "interval": s.interval, "user_rules": [], "filters": [
                    { "id": 1, "enabled": true, "name": "AdGuard DNS filter", "rules_count": 50000, "url": "https://example.invalid/1.txt" },
                    { "id": 2, "enabled": false, "name": "Off list", "rules_count": 9999, "url": "https://example.invalid/2.txt" },
                    { "id": 3, "enabled": true, "name": "Trackers", "rules_count": 1200, "url": "https://example.invalid/3.txt" } ] }),
            ),
            ("GET", "/control/safebrowsing/status") => Resp::json(200, &json!({ "enabled": s.safe_browsing })),
            ("GET", "/control/parental/status") => Resp::json(200, &json!({ "enabled": s.parental })),
            ("GET", "/control/safesearch/status") => Resp::json(200, &safe_search(&s)),
            ("POST", "/control/protection") => {
                let Some(on) = body["enabled"].as_bool() else { return Resp::text(400, "enabled missing") };
                s.protection = on;
                s.pause_ms = if on { None } else { body["duration"].as_u64() };
                ok()
            }
            ("POST", "/control/filtering/config") => {
                let (Some(on), Some(interval)) = (body["enabled"].as_bool(), body["interval"].as_u64()) else {
                    return Resp::text(400, "enabled and interval needed");
                };
                s.filtering = on;
                s.interval = interval;
                ok()
            }
            ("POST", "/control/filtering/refresh") => {
                s.refreshed += 1;
                Resp::json(200, &json!({ "updated": 2 }))
            }
            ("POST", "/control/safebrowsing/enable") => {
                s.safe_browsing = true;
                ok()
            }
            ("POST", "/control/safebrowsing/disable") => {
                s.safe_browsing = false;
                ok()
            }
            ("POST", "/control/parental/enable") => {
                s.parental = true;
                ok()
            }
            ("POST", "/control/parental/disable") => {
                s.parental = false;
                ok()
            }
            ("PUT", "/control/safesearch/settings") => {
                let Some(on) = body["enabled"].as_bool() else { return Resp::text(400, "enabled missing") };
                s.safe_search = on;
                s.youtube = body["youtube"].as_bool().unwrap_or(false);
                ok()
            }
            ("POST", "/control/version.json") => {
                if s.updates_disabled {
                    return Resp::json(200, &json!({ "disabled": true }));
                }
                Resp::json(
                    200,
                    &json!({ "disabled": false, "new_version": s.new_version, "announcement": "", "announcement_url": "",
                             "can_autoupdate": true }),
                )
            }
            _ => Resp::not_found(),
        }
    }
}
