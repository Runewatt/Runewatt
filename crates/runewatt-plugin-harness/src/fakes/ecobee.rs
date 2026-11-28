//! Simulated ecobee: Auth0 universal login on auth.ecobee.com (cookies,
//! state, PKCE S256, optional TOTP) and the thermostat API on api.ecobee.com.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

pub const CLIENT_ID: &str = "183eORFPlXyz9BbDZwqexHPBQoVjgadh";
pub const REDIRECT_URI: &str = "https://www.ecobee.com/home/authCallback";

#[derive(Debug, Clone)]
pub struct State {
    pub username: String,
    pub password: String,
    pub mfa_code: Option<String>,
    // auth flow
    challenge: String,
    cookie: String,
    mfa_passed: bool,
    code: String,
    pub access_token: String,
    pub refresh_token: String,
    pub token_gen: u32,
    pub refreshes: u32,
    // thermostat
    pub thermostat: Value,
    pub posts: Vec<Value>,
}

#[derive(Clone)]
pub struct Ecobee(pub Arc<Mutex<State>>);

impl Default for Ecobee {
    fn default() -> Self {
        Self::new()
    }
}

impl Ecobee {
    pub fn new() -> Self {
        let thermostat = json!({
            "identifier": "511863779432", "name": "Main Floor", "modelNumber": "aresSmart", "brand": "ecobee",
            "runtime": { "connected": true, "actualTemperature": 712, "actualHumidity": 41, "desiredHeat": 680, "desiredCool": 760, "desiredFanMode": "auto" },
            "settings": { "hvacMode": "auto", "heatCoolMinDelta": 50 },
            "equipmentStatus": "heatPump,fan",
            "remoteSensors": [
                { "id": "ei:0", "name": "Main Floor", "type": "thermostat", "capability": [
                    { "id": "1", "type": "temperature", "value": "712" }, { "id": "2", "type": "humidity", "value": "41" }, { "id": "3", "type": "occupancy", "value": "true" } ] },
                { "id": "rs:100", "name": "Bedroom", "type": "ecobee3_remote_sensor", "capability": [
                    { "id": "1", "type": "temperature", "value": "684" }, { "id": "2", "type": "occupancy", "value": "false" } ] }
            ]
        });
        Ecobee(Arc::new(Mutex::new(State {
            username: "nick@example.com".into(),
            password: "pa55word".into(),
            mfa_code: None,
            challenge: String::new(),
            cookie: String::new(),
            mfa_passed: false,
            code: String::new(),
            access_token: String::new(),
            refresh_token: String::new(),
            token_gen: 0,
            refreshes: 0,
            thermostat,
            posts: vec![],
        })))
    }
    pub fn with_mfa(self, code: &str) -> Self {
        self.0.lock().unwrap().mfa_code = Some(code.into());
        self
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    pub fn expire_access_token(&self) {
        self.0.lock().unwrap().access_token = "expired".into();
    }
}

fn redirect(to: &str) -> Resp {
    Resp { status: 302, headers: vec![("location".into(), to.into())], body: vec![] }
}
fn html(status: u16, s: &str) -> Resp {
    Resp { status, headers: vec![("content-type".into(), "text/html".into())], body: s.as_bytes().to_vec() }
}
fn b64url(d: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

impl FakeHttp for Ecobee {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        let has_cookie = r.header("cookie").is_some_and(|c| !s.cookie.is_empty() && c.contains(&s.cookie));
        let st_ok = r.q("state") == Some("st-1");
        if r.host == "auth.ecobee.com" {
            return match (r.method.as_str(), r.path.as_str()) {
                ("GET", "/authorize") => {
                    if r.q("client_id") != Some(CLIENT_ID)
                        || r.q("redirect_uri") != Some(REDIRECT_URI)
                        || r.q("code_challenge_method") != Some("S256")
                        || !r.q("scope").unwrap_or("").contains("offline_access")
                    {
                        return html(400, "bad authorize request");
                    }
                    s.challenge = r.q("code_challenge").unwrap_or("").to_string();
                    s.cookie = "auth0=sess-abc".into();
                    s.mfa_passed = false;
                    let mut resp = redirect("/u/login/identifier?state=st-1");
                    resp.headers
                        .push(("set-cookie".into(), "auth0=sess-abc; Path=/; Secure; HttpOnly; SameSite=None".into()));
                    resp.headers.push(("set-cookie".into(), "did=xyz; Path=/; Secure".into()));
                    resp
                }
                (_, p) if p.starts_with("/u/") && !has_cookie => html(403, "session cookie missing"),
                ("GET", "/u/login/identifier" | "/u/login/password" | "/u/mfa-otp-challenge") if st_ok => {
                    html(200, "<form>...</form>")
                }
                ("POST", "/u/login/identifier") if st_ok && r.form("state").as_deref() == Some("st-1") => {
                    if r.form("username").as_deref() == Some(s.username.as_str()) {
                        redirect("/u/login/password?state=st-1")
                    } else {
                        html(400, "unknown user")
                    }
                }
                ("POST", "/u/login/password") if st_ok => {
                    if r.form("password").as_deref() == Some(s.password.as_str())
                        && r.form("username").as_deref() == Some(s.username.as_str())
                    {
                        redirect("/authorize/resume?state=st-1")
                    } else {
                        html(400, "wrong email or password")
                    }
                }
                ("GET", "/authorize/resume") if st_ok && has_cookie => {
                    if s.mfa_code.is_some() && !s.mfa_passed {
                        return redirect("/u/mfa-otp-challenge?state=st-1");
                    }
                    s.code = "authcode-1".into();
                    redirect(&format!("{REDIRECT_URI}?code=authcode-1&state=st-1"))
                }
                ("POST", "/u/mfa-otp-challenge") if st_ok => {
                    if r.form("code") == s.mfa_code {
                        s.mfa_passed = true;
                        redirect("/authorize/resume?state=st-1")
                    } else {
                        redirect("/u/mfa-otp-challenge?state=st-1")
                    }
                }
                ("POST", "/oauth/token") => {
                    let grant = r.form("grant_type").unwrap_or_default();
                    if r.form("client_id").as_deref() != Some(CLIENT_ID) {
                        return Resp::json(401, &json!({ "error": "invalid_client" }));
                    }
                    let ok = match grant.as_str() {
                        "authorization_code" => {
                            let verifier = r.form("code_verifier").unwrap_or_default();
                            let pkce_ok = b64url(&Sha256::digest(verifier.as_bytes())) == s.challenge;
                            let ok = !s.code.is_empty()
                                && r.form("code").as_deref() == Some(s.code.as_str())
                                && pkce_ok
                                && r.form("redirect_uri").as_deref() == Some(REDIRECT_URI);
                            s.code.clear();
                            ok
                        }
                        "refresh_token" => {
                            let ok = !s.refresh_token.is_empty()
                                && r.form("refresh_token").as_deref() == Some(s.refresh_token.as_str());
                            if ok {
                                s.refreshes += 1;
                            }
                            ok
                        }
                        _ => false,
                    };
                    if !ok {
                        return Resp::json(
                            403,
                            &json!({ "error": "invalid_grant", "error_description": "Unknown or invalid refresh token." }),
                        );
                    }
                    s.token_gen += 1;
                    s.access_token = format!("at-{}", s.token_gen);
                    s.refresh_token = format!("rt-{}", s.token_gen); // rotated
                    Resp::json(
                        200,
                        &json!({ "access_token": s.access_token, "refresh_token": s.refresh_token, "expires_in": 3600, "token_type": "Bearer" }),
                    )
                }
                _ => html(404, "not found"),
            };
        }
        // api.ecobee.com
        if r.header("authorization") != Some(&format!("Bearer {}", s.access_token)) || s.access_token == "expired" {
            return Resp::json(
                500,
                &json!({ "status": { "code": 14, "message": "Authentication token has expired. Refresh your tokens." } }),
            );
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/1/thermostat") => {
                let sel: Value = serde_json::from_str(r.q("json").unwrap_or("{}")).unwrap_or(Value::Null);
                if sel.pointer("/selection/selectionType") != Some(&json!("registered")) {
                    return Resp::json(400, &json!({ "status": { "code": 4, "message": "selection required" } }));
                }
                Resp::json(200, &json!({ "thermostatList": [s.thermostat], "status": { "code": 0, "message": "" } }))
            }
            ("POST", "/1/thermostat") => {
                let b = r.json();
                if b.pointer("/selection/selectionMatch") != Some(&json!("511863779432")) {
                    return Resp::json(400, &json!({ "status": { "code": 4, "message": "bad selection" } }));
                }
                s.posts.push(b.clone());
                let t = &mut s.thermostat;
                if let Some(m) = b.pointer("/thermostat/settings/hvacMode") {
                    t["settings"]["hvacMode"] = m.clone();
                }
                for func in b["functions"].as_array().into_iter().flatten() {
                    match func["type"].as_str() {
                        Some("setHold") => {
                            let p = &func["params"];
                            t["runtime"]["desiredHeat"] = p["heatHoldTemp"].clone();
                            t["runtime"]["desiredCool"] = p["coolHoldTemp"].clone();
                            if let Some(fan) = p.get("fan") {
                                t["runtime"]["desiredFanMode"] = fan.clone();
                            }
                        }
                        Some("resumeProgram") => {
                            t["runtime"]["desiredHeat"] = json!(680);
                            t["runtime"]["desiredCool"] = json!(760);
                            t["runtime"]["desiredFanMode"] = json!("auto");
                        }
                        _ => {}
                    }
                }
                Resp::json(200, &json!({ "status": { "code": 0, "message": "" } }))
            }
            _ => Resp::json(404, &json!({ "status": { "code": 404, "message": "not found" } })),
        }
    }
}
