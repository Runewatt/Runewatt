//! A simulated Tesla Backup Gateway 2 (Powerwall 2 and Powerwall+).
//!
//! `POST /api/login/Basic` with `customer` and the password gives a token and the `AuthCookie`
//! and `UserRecord` cookies; every path but `/api/status` wants one of them.
//! [`Powerwall::expire`] ends every session so far, as the gateway does after a while. Too many
//! sign-ins answer 429; a Powerwall 3 ([`State::powerwall_3`]) answers 404 to everything.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::json;
use std::sync::{Arc, Mutex};

pub const PASSWORD: &str = "A1B2C";
pub const DIN: &str = "1232100-00-E--TG123456789012";

pub struct State {
    /// Power (W): the grid positive while the home draws from it, the batteries positive
    /// while they discharge.
    pub solar: f64,
    pub site: f64,
    pub battery: f64,
    pub load: f64,
    /// Lifetime counters (Wh).
    pub solar_wh: f64,
    pub imported_wh: f64,
    pub exported_wh: f64,
    pub charged_wh: f64,
    pub discharged_wh: f64,
    pub load_wh: f64,
    /// Charge and reserve on the gateway's own scale.
    pub soe: f64,
    pub reserve: f64,
    pub grid_status: String,
    pub mode: String,
    pub offline: bool,
    /// Sign-ins are refused with 429.
    pub locked: bool,
    /// A Powerwall 3: no local API.
    pub powerwall_3: bool,
    pub sessions: Vec<String>,
    pub logins: u32,
    pub failed_logins: u32,
    /// Paths read with a session.
    pub reads: u32,
}

#[derive(Clone)]
pub struct Powerwall(pub Arc<Mutex<State>>);

impl Powerwall {
    /// Two Powerwalls at half charge, charging at 1.2 kW from 3 kW of solar, the home using
    /// 800 W and 1 kW going to the grid.
    pub fn new() -> Self {
        Powerwall(Arc::new(Mutex::new(State {
            solar: 3000.0,
            site: -1000.0,
            battery: -1200.0,
            load: 800.0,
            solar_wh: 9_800_000.0,
            imported_wh: 3_200_000.0,
            exported_wh: 5_100_000.0,
            charged_wh: 4_000_000.0,
            discharged_wh: 3_500_000.0,
            load_wh: 7_000_000.0,
            soe: 52.5,
            reserve: 24.0,
            grid_status: "SystemGridConnected".into(),
            mode: "self_consumption".into(),
            offline: false,
            locked: false,
            powerwall_3: false,
            sessions: vec![],
            logins: 0,
            failed_logins: 0,
            reads: 0,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Ends every session so far.
    pub fn expire(&self) {
        self.state().sessions.clear();
    }
}

impl Default for Powerwall {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeHttp for Powerwall {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.state();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if s.powerwall_3 {
            return Resp::not_found();
        }
        if r.is("POST", "/api/login/Basic") {
            if s.locked {
                return Resp::json(
                    429,
                    &json!({ "code": 429, "error": "Too many requests", "message": "Login Error" }),
                );
            }
            let b = r.json();
            if b["username"] != "customer" || b["password"] != PASSWORD {
                s.failed_logins += 1;
                return Resp::json(401, &json!({ "code": 401, "error": "bad credentials", "message": "Login Error" }));
            }
            s.logins += 1;
            let token = format!("tok-{}", s.logins);
            s.sessions.push(token.clone());
            return Resp {
                status: 200,
                headers: vec![
                    ("content-type".into(), "application/json".into()),
                    ("set-cookie".into(), format!("AuthCookie={token}; Path=/; HttpOnly; Secure")),
                    ("set-cookie".into(), "UserRecord=eyJyZWNvcmQiOjF9; Path=/; Secure".into()),
                ],
                body: serde_json::to_vec(&json!({
                    "email": b["email"], "firstname": "Tesla", "lastname": "Energy", "roles": ["Home_Owner"],
                    "token": token, "provider": "Basic", "loginTime": "2026-01-01T00:00:00Z"
                }))
                .unwrap(),
            };
        }
        if r.path == "/api/status" {
            return Resp::json(
                200,
                &json!({ "din": DIN, "version": "24.12.1 1b2c3d4e", "device_type": "teg", "up_time_seconds": "86400s", "is_new": false }),
            );
        }
        let cookie_ok = r.header("cookie").is_some_and(|c| {
            c.split(';')
                .any(|p| p.trim().strip_prefix("AuthCookie=").is_some_and(|t| s.sessions.iter().any(|x| x == t)))
        });
        let bearer_ok = r
            .header("authorization")
            .and_then(|h| h.strip_prefix("Bearer "))
            .is_some_and(|t| s.sessions.iter().any(|x| x == t));
        // Firmware differs in which of the two it checks; this fake takes either.
        if !(cookie_ok || bearer_ok) {
            return Resp::json(401, &json!({ "code": 401, "error": "token invalid", "message": "Invalid Token" }));
        }
        s.reads += 1;
        let meter = |power: f64, imported: f64, exported: f64| {
            json!({ "last_communication_time": "2026-01-01T00:00:00Z", "instant_power": power, "instant_reactive_power": 0,
                    "frequency": 60, "energy_exported": exported, "energy_imported": imported, "instant_average_voltage": 240.1 })
        };
        match r.path.as_str() {
            "/api/meters/aggregates" => Resp::json(
                200,
                &json!({
                    "site": meter(s.site, s.imported_wh, s.exported_wh),
                    "battery": meter(s.battery, s.charged_wh, s.discharged_wh),
                    "load": meter(s.load, s.load_wh, 0.0),
                    "solar": meter(s.solar, 0.0, s.solar_wh),
                }),
            ),
            "/api/system_status/soe" => Resp::json(200, &json!({ "percentage": s.soe })),
            "/api/system_status/grid_status" => {
                Resp::json(200, &json!({ "grid_status": s.grid_status, "grid_services_active": false }))
            }
            "/api/operation" => Resp::json(200, &json!({ "real_mode": s.mode, "backup_reserve_percent": s.reserve })),
            "/api/system_status" => Resp::json(
                200,
                &json!({ "nominal_full_pack_energy": 27_000, "nominal_energy_remaining": 27_000.0 * (s.soe - 5.0) / 95.0 }),
            ),
            "/api/site_info/site_name" => {
                Resp::json(200, &json!({ "site_name": "Home Energy", "timezone": "America/Denver" }))
            }
            _ => Resp::not_found(),
        }
    }
}
