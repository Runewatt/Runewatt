//! A simulated Enphase IQ Gateway and the Enlighten account behind its tokens.
//!
//! The gateway serves `/info`, `/auth/check_jwt`, `/production.json?details=1`, `/ivp/meters`,
//! `/ivp/meters/readings`, `/api/v1/production`, `/api/v1/production/inverters` and
//! `/ivp/ensemble/{inventory,power,secctrl}`. On firmware 7 every path but `/info` wants a bearer
//! token the account made for it; [`Enphase::revoke`] makes it refuse every token so far, as a
//! gateway does once a token expires.
//!
//! Enlighten is `POST enlighten.enphaseenergy.com/login/login.json` (form email and password →
//! `session_id`) and `POST entrez.enphaseenergy.com/tokens` (JSON session, serial, username → the
//! token as text). Register the same fake for the gateway's address and both cloud hosts.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const SERIAL: &str = "122302045678";
pub const EMAIL: &str = "owner@example.com";
pub const PASSWORD: &str = "sunny-day";
/// 2027-01-01, a year after the harness clock starts.
pub const NEXT_YEAR: u64 = 1_798_761_600;

pub struct State {
    pub firmware: String,
    /// Production and consumption CTs.
    pub metered: bool,
    /// W: production, and the grid (positive while importing).
    pub solar: f64,
    pub grid: f64,
    /// Wh.
    pub solar_wh: f64,
    pub imported_wh: f64,
    pub exported_wh: f64,
    pub today_wh: f64,
    pub micros: Vec<(String, f64)>,
    /// IQ Batteries: serial, %, W (positive while discharging).
    pub batteries: Vec<(String, f64, f64)>,
    pub offline: bool,
    /// Tokens the gateway takes.
    pub accepted: Vec<String>,
    /// `exp` of the tokens the account makes.
    pub token_exp: u64,
    /// The account signs in with two-step sign-in (no session from the password alone).
    pub mfa: bool,
    /// Enlighten is down.
    pub cloud_down: bool,
    pub logins: u32,
    pub tokens_made: u32,
    /// Paths asked of the gateway, with the cookie sent, if any.
    pub requests: Vec<(String, Option<String>)>,
}

#[derive(Clone)]
pub struct Enphase(pub Arc<Mutex<State>>);

fn b64url(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// A token as Entrez makes them (the signature is not checked by anyone here).
pub fn token(serial: &str, exp: u64, n: u32) -> String {
    let claims = json!({ "aud": serial, "iss": "Entrez", "enphaseUser": "owner", "exp": exp, "iat": exp - 31_536_000, "jti": format!("t{n}"), "username": EMAIL });
    format!("{}.{}.sig{n}", b64url(br#"{"kid":"x","typ":"JWT","alg":"ES256"}"#), b64url(claims.to_string().as_bytes()))
}

impl Enphase {
    /// A metered firmware 7 gateway with eight microinverters and no batteries.
    pub fn metered() -> Self {
        Enphase(Arc::new(Mutex::new(State {
            firmware: "D7.6.175".into(),
            metered: true,
            solar: 2310.0,
            grid: -1500.0,
            solar_wh: 4_552_817.0,
            imported_wh: 3_200_000.0,
            exported_wh: 5_100_000.0,
            today_wh: 10_240.0,
            micros: (0..8).map(|i| (format!("48230101234{i}"), 280.0 + i as f64)).collect(),
            batteries: vec![],
            offline: false,
            accepted: vec![],
            token_exp: NEXT_YEAR,
            mfa: false,
            cloud_down: false,
            logins: 0,
            tokens_made: 0,
            requests: vec![],
        })))
    }

    /// A gateway without CTs and with two IQ Batteries.
    pub fn with_batteries() -> Self {
        let e = Self::metered();
        {
            let mut s = e.state();
            s.metered = false;
            s.micros.truncate(2);
            s.batteries = vec![("122249012345".into(), 40.0, -600.0), ("122249012346".into(), 60.0, -400.0)];
        }
        e
    }

    /// An older gateway (firmware 5) that answers without a token.
    pub fn legacy() -> Self {
        let e = Self::metered();
        e.state().firmware = "R5.0.49".into();
        e
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Refuse every token made so far, as the gateway does once they expire.
    pub fn revoke(&self) {
        self.state().accepted.clear();
    }

    /// A token for this gateway that it takes, as if pasted from Entrez.
    pub fn issue(&self, exp: u64) -> String {
        let mut s = self.state();
        s.tokens_made += 1;
        let t = token(SERIAL, exp, 100 + s.tokens_made);
        s.accepted.push(t.clone());
        t
    }

    fn cloud(&self, r: &Req) -> Resp {
        let mut s = self.state();
        if s.cloud_down {
            return Resp::text(503, "unavailable");
        }
        if r.is("POST", "/login/login.json") {
            s.logins += 1;
            if r.form("user[email]").as_deref() != Some(EMAIL) || r.form("user[password]").as_deref() != Some(PASSWORD)
            {
                return Resp::json(401, &json!({ "message": "Invalid email or password." }));
            }
            if s.mfa {
                return Resp::json(200, &json!({ "message": "success", "session_id": null, "requires_mfa": true }));
            }
            return Resp::json(
                200,
                &json!({ "message": "success", "session_id": "enlighten-session", "is_consumer": true }),
            );
        }
        if r.is("POST", "/tokens") {
            let b = r.json();
            if b["session_id"] != "enlighten-session" || b["username"] != EMAIL {
                return Resp::text(401, "unauthorized");
            }
            if b["serial_num"] != SERIAL {
                return Resp::text(400, "serial not on this account");
            }
            s.tokens_made += 1;
            let t = token(SERIAL, s.token_exp, s.tokens_made);
            s.accepted.push(t.clone());
            return Resp::text(200, &t);
        }
        Resp::not_found()
    }

    fn gateway(&self, r: &Req) -> Resp {
        let mut s = self.state();
        s.requests.push((r.path.clone(), r.header("cookie").map(str::to_string)));
        if s.offline {
            return Resp::text(503, "offline");
        }
        if r.path == "/info" {
            return Resp::xml(&format!(
                "<?xml version='1.0' encoding='UTF-8'?><envoy_info><time>1767225600</time><device><sn>{SERIAL}</sn>\
                 <pn>800-00654-r08</pn><software>{}</software><euaid>4c8675</euaid><seqnum>0</seqnum><apiver>1</apiver>\
                 <imeter>{}</imeter></device></envoy_info>",
                s.firmware, s.metered
            ));
        }
        let needs_token = s.firmware.starts_with("D7") || s.firmware.starts_with("D8");
        if needs_token {
            let bearer = r.header("authorization").and_then(|h| h.strip_prefix("Bearer ")).unwrap_or("");
            if !s.accepted.iter().any(|t| t == bearer) {
                return Resp::text(401, "Unauthorized");
            }
        }
        let active = |on: bool| if on { 1 } else { 0 };
        let micro_w: f64 = s.micros.iter().map(|m| m.1).sum();
        let battery_w: f64 = s.batteries.iter().map(|b| b.2).sum();
        let home = (s.solar + s.grid + battery_w).max(0.0);
        match r.path.as_str() {
            "/auth/check_jwt" => Resp {
                status: 200,
                headers: vec![
                    ("content-type".into(), "text/html".into()),
                    ("set-cookie".into(), "sessionId=gw-session; Path=/; HttpOnly; Secure".into()),
                ],
                body: b"<!DOCTYPE html><h2>Valid token.</h2>".to_vec(),
            },
            "/production.json" => Resp::json(
                200,
                &json!({
                    "production": [
                        { "type": "inverters", "activeCount": s.micros.len(), "readingTime": 1767225600, "wNow": micro_w, "whLifetime": s.solar_wh - 1000.0 },
                        { "type": "eim", "activeCount": active(s.metered), "measurementType": "production", "wNow": s.solar, "whLifetime": s.solar_wh, "whToday": s.today_wh }
                    ],
                    "consumption": [
                        { "type": "eim", "activeCount": active(s.metered), "measurementType": "total-consumption", "wNow": home, "whLifetime": 9_000_000.0 },
                        { "type": "eim", "activeCount": active(s.metered), "measurementType": "net-consumption", "wNow": s.grid, "whLifetime": s.imported_wh - s.exported_wh }
                    ],
                    "storage": [{ "type": "acb", "activeCount": 0, "readingTime": 0, "wNow": 0, "whNow": 0, "state": "idle", "percentFull": 0 }]
                }),
            ),
            "/ivp/meters" => Resp::json(
                200,
                &if s.metered {
                    json!([
                        { "eid": 704643328, "state": "enabled", "measurementType": "production", "phaseMode": "split", "phaseCount": 2, "meteringStatus": "normal", "statusFlags": [] },
                        { "eid": 704643584, "state": "enabled", "measurementType": "net-consumption", "phaseMode": "split", "phaseCount": 2, "meteringStatus": "normal", "statusFlags": [] }
                    ])
                } else {
                    json!([])
                },
            ),
            "/ivp/meters/readings" => Resp::json(
                200,
                &json!([
                    { "eid": 704643328, "timestamp": 1767225600, "actEnergyDlvd": s.solar_wh, "actEnergyRcvd": 12.0, "activePower": s.solar },
                    { "eid": 704643584, "timestamp": 1767225600, "actEnergyDlvd": s.imported_wh, "actEnergyRcvd": s.exported_wh, "activePower": s.grid }
                ]),
            ),
            "/api/v1/production" => Resp::json(
                200,
                &json!({ "wattHoursToday": s.today_wh, "wattHoursSevenDays": 70_000, "wattHoursLifetime": s.solar_wh, "wattsNow": micro_w }),
            ),
            "/api/v1/production/inverters" => Resp::json(
                200,
                &Value::Array(
                    s.micros
                        .iter()
                        .map(|(serial, w)| json!({ "serialNumber": serial, "lastReportDate": 1767225300, "devType": 1, "lastReportWatts": w, "maxReportWatts": 295 }))
                        .collect(),
                ),
            ),
            "/ivp/ensemble/inventory" => Resp::json(
                200,
                &if s.batteries.is_empty() {
                    json!([])
                } else {
                    json!([{ "type": "ENCHARGE", "devices": s.batteries.iter().map(|(serial, pct, _)| json!({
                        "part_num": "830-01760-r37", "serial_num": serial, "percentFull": pct, "encharge_capacity": 3360, "temperature": 29, "led_status": 17
                    })).collect::<Vec<_>>() }])
                },
            ),
            "/ivp/ensemble/power" => Resp::json(
                200,
                &json!({ "devices:": s.batteries.iter().map(|(serial, pct, w)| json!({
                    "serial_num": serial, "real_power_mw": w * 1000.0, "apparent_power_mva": 0, "soc": pct
                })).collect::<Vec<_>>() }),
            ),
            "/ivp/ensemble/secctrl" if !s.batteries.is_empty() => {
                let soc = s.batteries.iter().map(|b| b.1).sum::<f64>() / s.batteries.len() as f64;
                Resp::json(200, &json!({ "ENC_agg_soc": soc, "ENC_agg_avail_energy": 3360.0 * 2.0 * soc / 100.0, "Enc_max_available_capacity": 6720 }))
            }
            _ => Resp::not_found(),
        }
    }
}

impl FakeHttp for Enphase {
    fn handle(&mut self, r: &Req) -> Resp {
        if r.host.ends_with("enphaseenergy.com") { self.cloud(r) } else { self.gateway(r) }
    }
}
