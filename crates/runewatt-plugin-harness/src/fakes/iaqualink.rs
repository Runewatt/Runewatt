//! Simulated Zodiac/iAqualink cloud (three hosts, one shared state).

use hmac::{Hmac, Mac};
use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use sha1::Sha1;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const HOSTS: [&str; 3] = ["prod.zodiac-io.com", "r-api.iaqualink.net", "p-api.iaqualink.net"];
const API_KEY: &str = "EOOEMOW4YR6QNB07";
const SIGNING_KEY: &str = "cj7iYKjiKxOqiLcN65PffA";

#[derive(Debug, Clone)]
pub struct State {
    pub email: String,
    pub password: String,
    pub serial: String,
    pub id_token: String,
    pub refresh_token: String,
    pub token_gen: u32,
    pub logins: u32,
    pub refreshes: u32,
    pub home: BTreeMap<String, String>,
    /// (key, label, state, type)
    pub aux: Vec<(String, String, String, String)>,
    pub commands: Vec<String>,
    pub systems: Option<Value>,
    pub inventory_status: u16,
    pub login_status: u16,
    pub refresh_status: u16,
    pub session_status: u16,
    pub reject_bearer: bool,
    pub requests: u32,
    pub login_attempts: u32,
    pub session_serials: Vec<String>,
}

#[derive(Clone)]
pub struct Cloud(pub Arc<Mutex<State>>);

impl Default for Cloud {
    fn default() -> Self {
        Self::new()
    }
}

impl Cloud {
    pub fn new() -> Self {
        let home = [
            ("status", "Online"),
            ("temp_scale", "F"),
            ("pool_temp", "78"),
            ("spa_temp", "101"),
            ("air_temp", "70"),
            ("pool_set_point", "82"),
            ("spa_set_point", "102"),
            ("pool_pump", "1"),
            ("spa_pump", "0"),
            ("pool_heater", "0"),
            ("spa_heater", "3"),
            ("solar_heater", ""),
            ("freeze_protection", "0"),
            ("ph", ""),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let aux = vec![
            ("aux_1".into(), "Cleaner".into(), "0".into(), "0".into()),
            ("aux_2".into(), "Pool Light".into(), "0".into(), "0".into()),
            ("aux_3".into(), "Waterfall".into(), "1".into(), "0".into()),
        ];
        Cloud(Arc::new(Mutex::new(State {
            email: "nick@example.com".into(),
            password: "hunter2".into(),
            serial: "ABC123XYZ".into(),
            id_token: String::new(),
            refresh_token: String::new(),
            token_gen: 0,
            logins: 0,
            refreshes: 0,
            home,
            aux,
            commands: vec![],
            systems: None,
            inventory_status: 0,
            login_status: 0,
            refresh_status: 0,
            session_status: 0,
            reject_bearer: false,
            requests: 0,
            login_attempts: 0,
            session_serials: vec![],
        })))
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    /// Invalidate the current id token (simulates expiry).
    pub fn expire_token(&self) {
        self.0.lock().unwrap().id_token = "expired".into();
    }
}

fn home_screen(s: &State) -> Value {
    let mut list = vec![];
    for k in [
        "status",
        "response",
        "system_type",
        "temp_scale",
        "spa_temp",
        "pool_temp",
        "air_temp",
        "spa_set_point",
        "pool_set_point",
        "cover_pool",
        "freeze_protection",
        "spa_pump",
        "pool_pump",
        "spa_heater",
        "pool_heater",
        "solar_heater",
        "ph",
        "orp",
        "pool_salinity",
    ] {
        list.push(json!({ k: s.home.get(k).cloned().unwrap_or_default() }));
    }
    json!({ "message": "", "home_screen": list })
}

fn devices_screen(s: &State) -> Value {
    let mut list = vec![json!({"status": s.home["status"]}), json!({"response": ""}), json!({"group": "1"})];
    for (k, label, st, ty) in &s.aux {
        list.push(
            json!({ k: [{"state": st}, {"label": label}, {"icon": "aux_1_0.png"}, {"type": ty}, {"subtype": "0"}] }),
        );
    }
    json!({ "message": "", "devices_screen": list })
}

impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests += 1;
        let issue = |s: &mut State| {
            s.token_gen += 1;
            s.id_token = format!("id-{}", s.token_gen);
        };
        let login_body = |s: &State, with_refresh: bool| {
            let mut oauth =
                json!({ "IdToken": s.id_token, "AccessToken": "a", "TokenType": "Bearer", "ExpiresIn": 3600 });
            if with_refresh {
                oauth["RefreshToken"] = json!(s.refresh_token);
            }
            json!({ "session_id": format!("sess-{}", s.token_gen), "authentication_token": "authtok", "id": 424242, "email": s.email, "userPoolOAuth": oauth })
        };
        match (r.host.as_str(), r.method.as_str(), r.path.as_str()) {
            ("prod.zodiac-io.com", "POST", "/users/v1/login") => {
                s.login_attempts += 1;
                if s.login_status != 0 {
                    return Resp::json(s.login_status, &json!({"message":"hunter2 id-1 rt-1 sess-1"}));
                }
                let b = r.json();
                if b["api_key"] != API_KEY || b["email"] != s.email.as_str() || b["password"] != s.password.as_str() {
                    return Resp::json(401, &json!({"message": "Unauthorized"}));
                }
                s.logins += 1;
                issue(&mut s);
                s.refresh_token = format!("rt-{}", s.logins);
                Resp::json(200, &login_body(&s, true))
            }
            ("prod.zodiac-io.com", "POST", "/users/v1/refresh") => {
                if s.refresh_status != 0 {
                    return Resp::json(s.refresh_status, &json!({"message":"hunter2 id-1 rt-1 sess-1"}));
                }
                let b = r.json();
                if b["email"] != s.email.as_str() || b["refresh_token"] != s.refresh_token.as_str() {
                    return Resp::json(401, &json!({"message": "invalid refresh token"}));
                }
                s.refreshes += 1;
                issue(&mut s);
                Resp::json(200, &login_body(&s, false))
            }
            (_, _, _)
                if r.header("authorization") != Some(&format!("Bearer {}", s.id_token))
                    || s.id_token == "expired"
                    || s.reject_bearer =>
            {
                Resp::json(401, &json!({"message": "token expired"}))
            }
            (_, _, _) if r.header("api_key") != Some(API_KEY) => {
                Resp::json(403, &json!({"message": "missing api_key"}))
            }
            ("r-api.iaqualink.net", "GET", "/v2/devices.json") => {
                if s.inventory_status != 0 {
                    return Resp::json(s.inventory_status, &json!({"message":"hunter2 id-1 rt-1 sess-1"}));
                }
                let (uid, ts, sig) =
                    (r.q("user_id").unwrap_or(""), r.q("timestamp").unwrap_or(""), r.q("signature").unwrap_or(""));
                let mut mac = Hmac::<Sha1>::new_from_slice(SIGNING_KEY.as_bytes()).unwrap();
                mac.update(format!("{uid},{ts}").as_bytes());
                let want: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect();
                if uid != "424242" || sig != want {
                    return Resp::json(403, &json!({"message": "bad signature"}));
                }
                Resp::json(
                    200,
                    &s.systems.clone().unwrap_or_else(|| {
                        json!([
                            { "serial_number": "ROBOT1", "name": "Polaris", "device_type": "i2d_robot" },
                            { "serial_number": s.serial, "name": "Backyard", "device_type": "iaqua", "id": 1 }
                        ])
                    }),
                )
            }
            ("p-api.iaqualink.net", "GET", "/v2/mobile/session.json") => {
                s.session_serials.push(r.q("serial").unwrap_or("").into());
                if s.session_status != 0 {
                    return Resp::json(s.session_status, &json!({"message":"hunter2 id-1 rt-1 sess-1"}));
                }
                let serial_allowed = s
                    .systems
                    .as_ref()
                    .and_then(Value::as_array)
                    .map(|systems| {
                        systems.iter().any(|system| {
                            system["device_type"] == "iaqua" && system["serial_number"] == r.q("serial").unwrap_or("")
                        })
                    })
                    .unwrap_or(r.q("serial") == Some(&s.serial));
                if !serial_allowed
                    || r.q("actionID") != Some("command")
                    || r.q("sessionID") != Some(&format!("sess-{}", s.token_gen))
                {
                    return Resp::json(400, &json!({"message": "bad session request"}));
                }
                let cmd = r.q("command").unwrap_or("").to_string();
                if cmd != "get_home" && cmd != "get_devices" {
                    s.commands.push(cmd.clone());
                }
                let toggle = |v: &mut String, on: &str| *v = if v == "0" { on.into() } else { "0".into() };
                match cmd.as_str() {
                    "get_home" => Resp::json(200, &home_screen(&s)),
                    "get_devices" => Resp::json(200, &devices_screen(&s)),
                    "set_pool_pump" | "set_spa_pump" => {
                        toggle(s.home.get_mut(&cmd[4..]).unwrap(), "1");
                        Resp::json(200, &home_screen(&s))
                    }
                    "set_pool_heater" | "set_spa_heater" => {
                        toggle(s.home.get_mut(&cmd[4..]).unwrap(), "3");
                        Resp::json(200, &home_screen(&s))
                    }
                    "set_temps" => {
                        let (t1, t2) = (r.q("temp1").map(String::from), r.q("temp2").map(String::from));
                        match (t1, t2) {
                            (Some(spa), Some(pool)) => {
                                s.home.insert("spa_set_point".into(), spa);
                                s.home.insert("pool_set_point".into(), pool);
                            }
                            (Some(pool), None) => {
                                s.home.insert("pool_set_point".into(), pool);
                            }
                            _ => return Resp::json(400, &json!({"message": "temp1 required"})),
                        }
                        Resp::json(200, &home_screen(&s))
                    }
                    c if c.starts_with("set_aux_") => {
                        let key = format!("aux_{}", &c[8..]);
                        if let Some(a) = s.aux.iter_mut().find(|a| a.0 == key) {
                            a.2 = if a.2 == "0" { "1".into() } else { "0".into() };
                        }
                        Resp::json(200, &devices_screen(&s))
                    }
                    _ => Resp::json(400, &json!({"message": format!("unknown command {cmd}")})),
                }
            }
            _ => Resp::not_found(),
        }
    }
}
