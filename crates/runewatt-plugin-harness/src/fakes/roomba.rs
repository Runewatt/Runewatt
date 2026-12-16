//! Simulated iRobot Roomba and Braava robots: the MQTT 3.1.1 broker each robot runs on TLS
//! port 8883 (BLID as client id and user name, plus the local password), its state as
//! `state.reported` shadow updates, commands on `cmd` and settings on `delta`; the password
//! request it answers while its Home button is held; and its answer to `irobotmcs` on UDP
//! 5678. A robot takes one local client at a time. [`Cloud`] is the iRobot account the
//! passwords can also come from: the endpoint discovery, the account sign-in and the robot
//! list.

use runewatt_lan::{FakeHttp, FakeNet, FakeTcpSession, Req, Resp};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 8883;
pub const DISCOVERY_PORT: u16 = 5678;
const ASK_PASSWORD: [u8; 7] = [0xf0, 0x05, 0xef, 0xcc, 0x3b, 0x29, 0x00];
const CLOUD_ONLY: [u8; 7] = [0xf0, 0x05, 0xef, 0xcc, 0x3b, 0x29, 0x03];

#[derive(Debug, Clone)]
pub struct State {
    pub ip: String,
    pub blid: String,
    pub password: String,
    pub name: String,
    pub sku: String,
    /// Everything the robot reports, as one shadow document.
    pub reported: Map<String, Value>,
    /// The Home button is held: it gives its password.
    pub pairing: bool,
    /// It keeps its password in the cloud and says so instead.
    pub cloud_only: bool,
    pub offline: bool,
    /// Another local app is connected: sign-ins are refused.
    pub busy: bool,
    pub connections: u32,
    /// Connections made without TLS, which it refuses.
    pub plain_connections: u32,
    pub password_requests: u32,
    /// Every sign-in: (client id, user name, whether the password was right).
    pub sign_ins: Vec<(String, String, bool)>,
    pub subscriptions: Vec<String>,
    /// What clients published to `cmd`, and to `delta`.
    pub commands: Vec<Value>,
    pub deltas: Vec<Value>,
    /// Send its state updates at QoS 1, and the acknowledgments it got.
    pub qos1: bool,
    pub pubacks: Vec<u16>,
    pub pings: u32,
    updates: Vec<Value>,
}

#[derive(Clone)]
pub struct Robot(pub Arc<Mutex<State>>);

fn merge(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (k, v) in from {
        match (into.get_mut(k), v) {
            (Some(Value::Object(a)), Value::Object(b)) => merge(a, b),
            _ => {
                into.insert(k.clone(), v.clone());
            }
        }
    }
}

impl Robot {
    pub fn new(ip: &str, blid: &str, password: &str) -> Self {
        let reported = json!({
            "name": "Rosie", "sku": "R980020", "softwareVer": "v2.4.16", "batPct": 90,
            "bin": { "present": true, "full": false },
            "cleanMissionStatus": {
                "cycle": "none", "phase": "charge", "error": 0, "notReady": 0, "mssnM": 0, "sqft": 0,
                "initiator": "none", "nMssn": 41,
            },
            "bbrun": { "hr": 120, "min": 30 },
            "bbmssn": { "nMssn": 41 },
            "carpetBoost": false, "vacHigh": false,
            "pmaps": [{ "Kd7aVnUQmYbZ3CFzDZ5Ksw": "201101T120000" }],
        });
        Robot(Arc::new(Mutex::new(State {
            ip: ip.into(),
            blid: blid.into(),
            password: password.into(),
            name: "Rosie".into(),
            sku: "R980020".into(),
            reported: reported.as_object().cloned().unwrap(),
            pairing: false,
            cloud_only: false,
            offline: false,
            busy: false,
            connections: 0,
            plain_connections: 0,
            password_requests: 0,
            sign_ins: vec![],
            subscriptions: vec![],
            commands: vec![],
            deltas: vec![],
            qos1: false,
            pubacks: vec![],
            pings: 0,
            updates: vec![],
        })))
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    /// The command names clients sent, in order.
    pub fn command_names(&self) -> Vec<String> {
        self.state().commands.iter().map(|c| c["command"].as_str().unwrap_or("").to_string()).collect()
    }
    /// Report a change, as the robot does when something happens.
    pub fn report(&self, update: Value) {
        let mut s = self.0.lock().unwrap();
        s.report(update);
    }

    /// The robot's answer to `irobotmcs`.
    pub fn discovery_answer(&self) -> Vec<u8> {
        let s = self.state();
        json!({
            "ver": "3", "hostname": format!("Roomba-{}", s.blid), "robotname": s.name, "ip": s.ip,
            "mac": "50:14:79:00:00:01", "sw": "v2.4.16-138", "sku": s.sku, "nc": 0, "proto": "mqtt",
            "cap": { "pose": 1, "ota": 2, "multiPass": 2, "carpetBoost": 1, "pp": 1, "binFullDetect": 1 },
        })
        .to_string()
        .into_bytes()
    }

    pub fn register(&self, net: FakeNet) -> FakeNet {
        let ip = self.state().ip;
        let r = self.clone();
        let answers = self.clone();
        net.tcp_with(&ip, PORT, move |info| {
            let mut s = r.0.lock().unwrap();
            if s.offline {
                return None;
            }
            if !info.tls {
                s.plain_connections += 1;
                return None;
            }
            s.connections += 1;
            drop(s);
            Some(Box::new(Session { robot: r.clone(), buf: vec![], signed_in: false, seen: 0, closed: false }))
        })
        .udp(&ip, DISCOVERY_PORT, move |d| {
            if d == b"irobotmcs" && !answers.state().offline { vec![answers.discovery_answer()] } else { vec![] }
        })
    }
}

impl State {
    fn report(&mut self, update: Value) {
        if let Some(u) = update.as_object() {
            merge(&mut self.reported, u);
        }
        self.updates.push(update);
    }

    fn phase(&mut self, cycle: &str, phase: &str) {
        self.report(json!({ "cleanMissionStatus": { "cycle": cycle, "phase": phase } }));
    }

    /// Act on a command, reporting what changed.
    fn command(&mut self, cmd: &Value) {
        let name = cmd["command"].as_str().unwrap_or("");
        let last = cmd.as_object().cloned().unwrap_or_default();
        match name {
            "start" => {
                self.report(json!({ "lastCommand": last }));
                self.phase("clean", "run");
            }
            "resume" => self.phase("clean", "run"),
            "pause" => {
                let cycle = self.reported["cleanMissionStatus"]["cycle"].as_str().unwrap_or("clean").to_string();
                self.phase(&cycle, "pause");
            }
            "stop" => self.phase("none", "stop"),
            "dock" => self.phase("dock", "hmUsrDock"),
            _ => {}
        }
    }
}

fn enc_len(mut n: usize) -> Vec<u8> {
    let mut out = vec![];
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            return out;
        }
    }
}

fn publish_packet(topic: &str, payload: &[u8], packet_id: Option<u16>) -> Vec<u8> {
    let mut body = (topic.len() as u16).to_be_bytes().to_vec();
    body.extend(topic.as_bytes());
    if let Some(id) = packet_id {
        body.extend(id.to_be_bytes());
    }
    body.extend(payload);
    let mut out = vec![if packet_id.is_some() { 0x32 } else { 0x30 }];
    out.extend(enc_len(body.len()));
    out.extend(body);
    out
}

fn read_str(b: &[u8], at: &mut usize) -> Option<String> {
    let l = usize::from(u16::from_be_bytes([*b.get(*at)?, *b.get(*at + 1)?]));
    let s = String::from_utf8_lossy(b.get(*at + 2..*at + 2 + l)?).to_string();
    *at += 2 + l;
    Some(s)
}

struct Session {
    robot: Robot,
    buf: Vec<u8>,
    signed_in: bool,
    /// Updates sent so far.
    seen: usize,
    closed: bool,
}

impl Session {
    fn shadow(&self, s: &State, reported: &Value, id: &mut u16) -> Vec<u8> {
        let topic = format!("$aws/things/{}/shadow/update", s.blid);
        let body = json!({ "state": { "reported": reported } }).to_string();
        *id = id.wrapping_add(1).max(1);
        publish_packet(&topic, body.as_bytes(), s.qos1.then_some(*id))
    }

    fn packet(&mut self, header: u8, body: &[u8]) -> Option<Vec<u8>> {
        let mut s = self.robot.0.lock().unwrap();
        match header >> 4 {
            1 => {
                let mut at = 0;
                read_str(body, &mut at)?;
                let flags = *body.get(at + 1)?;
                at += 4;
                let client = read_str(body, &mut at)?;
                let user = if flags & 0x80 != 0 { read_str(body, &mut at)? } else { String::new() };
                let pass = if flags & 0x40 != 0 { read_str(body, &mut at)? } else { String::new() };
                if s.busy {
                    return None;
                }
                let ok = client == s.blid && user == s.blid && pass == s.password;
                s.sign_ins.push((client, user, ok));
                if !ok {
                    self.closed = true;
                    return Some(vec![0x20, 2, 0, 5]);
                }
                self.signed_in = true;
                Some(vec![0x20, 2, 0, 0])
            }
            _ if !self.signed_in => None,
            8 => {
                let mut at = 2;
                let mut n = 0;
                while at < body.len() {
                    s.subscriptions.push(read_str(body, &mut at)?);
                    at += 1;
                    n += 1;
                }
                let mut out = vec![0x90, 2 + n as u8, body[0], body[1]];
                out.extend(vec![0u8; n]);
                // The whole state follows a subscription, in a few documents.
                let mut id = 0;
                let (first, rest): (Map<String, Value>, Map<String, Value>) =
                    s.reported.clone().into_iter().partition(|(k, _)| k != "cleanMissionStatus");
                out.extend(self.shadow(&s, &Value::Object(first), &mut id));
                out.extend(self.shadow(&s, &Value::Object(rest), &mut id));
                self.seen = s.updates.len();
                Some(out)
            }
            3 => {
                let mut at = 0;
                let topic = read_str(body, &mut at)?;
                if (header >> 1) & 3 > 0 {
                    at += 2;
                }
                let v: Value = serde_json::from_slice(body.get(at..)?).ok()?;
                match topic.as_str() {
                    "cmd" => {
                        s.commands.push(v.clone());
                        s.command(&v);
                    }
                    "delta" => {
                        s.deltas.push(v.clone());
                        if let Some(state) = v["state"].as_object() {
                            s.report(Value::Object(state.clone()));
                        }
                    }
                    _ => {}
                }
                Some(vec![])
            }
            4 => {
                s.pubacks.push(u16::from_be_bytes([*body.first()?, *body.get(1)?]));
                Some(vec![])
            }
            12 => {
                s.pings += 1;
                Some(vec![0xd0, 0])
            }
            14 => {
                self.closed = true;
                Some(vec![])
            }
            _ => Some(vec![]),
        }
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.closed {
            return None;
        }
        self.buf.extend_from_slice(data);
        // The password request comes on a connection of its own.
        if !self.signed_in && self.buf.starts_with(&ASK_PASSWORD) {
            let mut s = self.robot.0.lock().unwrap();
            s.password_requests += 1;
            self.closed = true;
            if s.cloud_only {
                return Some(CLOUD_ONLY.to_vec());
            }
            if !s.pairing {
                return None;
            }
            let mut out = vec![0xf0, (5 + s.password.len() + 1) as u8, 0xef, 0xcc, 0x3b, 0x29, 0x00];
            out.extend(s.password.as_bytes());
            out.push(0);
            return Some(out);
        }
        let mut out = vec![];
        loop {
            if self.buf.len() < 2 {
                break;
            }
            let (mut len, mut mult, mut i) = (0usize, 1usize, 1usize);
            loop {
                let Some(b) = self.buf.get(i) else { return Some(out) };
                len += usize::from(b & 0x7f) * mult;
                mult *= 128;
                i += 1;
                if b & 0x80 == 0 {
                    break;
                }
            }
            if self.buf.len() < i + len {
                break;
            }
            let header = self.buf[0];
            let body: Vec<u8> = self.buf[i..i + len].to_vec();
            self.buf.drain(..i + len);
            match self.packet(header, &body) {
                Some(o) => out.extend(o),
                None => {
                    self.closed = true;
                    return if out.is_empty() { None } else { Some(out) };
                }
            }
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        if !self.signed_in || self.closed {
            return vec![];
        }
        let s = self.robot.0.lock().unwrap();
        if s.offline {
            return vec![];
        }
        let mut out = vec![];
        let mut id = 100 + self.seen as u16;
        for u in s.updates.iter().skip(self.seen) {
            out.extend(self.shadow(&s, u, &mut id));
        }
        drop(s);
        self.seen = self.robot.0.lock().unwrap().updates.len();
        out
    }

    fn is_closed(&self) -> bool {
        self.closed || self.robot.0.lock().unwrap().offline
    }
}

// ------------------------------------------------------------------ cloud ----

pub const DISCOVERY_HOST: &str = "disc-prod.iot.irobotapi.com";
pub const GIGYA_HOST: &str = "accounts.us1.gigya.com";
pub const API_HOST: &str = "unauth2.prod.iot.irobotapi.com";
const API_KEY: &str = "3_fake-api-key";

#[derive(Debug, Clone)]
pub struct CloudState {
    pub email: String,
    pub password: String,
    /// The account's robots: (BLID, password, name, sku).
    pub robots: Vec<(String, String, String, String)>,
    /// Too many tries: the account is locked.
    pub locked: bool,
    pub sign_ins: u32,
    pub logins: u32,
    /// Countries the endpoint discovery was asked for.
    pub countries: Vec<String>,
}

#[derive(Clone)]
pub struct Cloud(pub Arc<Mutex<CloudState>>);

impl Cloud {
    pub fn new(email: &str, password: &str) -> Self {
        Cloud(Arc::new(Mutex::new(CloudState {
            email: email.into(),
            password: password.into(),
            robots: vec![],
            locked: false,
            sign_ins: 0,
            logins: 0,
            countries: vec![],
        })))
    }
    pub fn with_robot(self, r: &Robot) -> Self {
        let s = r.state();
        self.0.lock().unwrap().robots.push((s.blid, s.password, s.name, s.sku));
        self
    }
    pub fn state(&self) -> CloudState {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut CloudState)) {
        f(&mut self.0.lock().unwrap());
    }
    pub fn register(&self, net: FakeNet) -> FakeNet {
        net.http(DISCOVERY_HOST, self.clone()).http(GIGYA_HOST, self.clone()).http(API_HOST, self.clone())
    }
}

const SIGNATURE: &str = "sig-from-gigya";

impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        match (r.host.as_str(), r.method.as_str(), r.path.as_str()) {
            (DISCOVERY_HOST, "GET", "/v1/discover/endpoints") => {
                s.countries.push(r.q("country_code").unwrap_or("").to_string());
                Resp::json(
                    200,
                    &json!({
                        "current_deployment": "v011",
                        "deployments": { "v011": { "httpBase": format!("https://{API_HOST}"), "httpBaseAuth": "https://auth2.prod.iot.irobotapi.com" } },
                        "gigya": { "api_key": API_KEY, "datacenter_domain": "us1.gigya.com" },
                    }),
                )
            }
            (GIGYA_HOST, "POST", "/accounts.login") => {
                if r.form("apiKey").as_deref() != Some(API_KEY) || r.form("targetEnv").as_deref() != Some("mobile") {
                    return Resp::json(
                        200,
                        &json!({ "statusCode": 400, "errorCode": 400093, "errorMessage": "Invalid ApiKey parameter" }),
                    );
                }
                if s.locked {
                    return Resp::json(
                        200,
                        &json!({ "statusCode": 403, "errorCode": 403120, "errorMessage": "Account temporarily locked out" }),
                    );
                }
                let right = r.form("loginID").is_some_and(|e| e.eq_ignore_ascii_case(&s.email))
                    && r.form("password").as_deref() == Some(s.password.as_str());
                if !right {
                    return Resp::json(
                        200,
                        &json!({ "statusCode": 403, "errorCode": 403042, "errorMessage": "Invalid LoginID" }),
                    );
                }
                s.sign_ins += 1;
                Resp::json(
                    200,
                    &json!({
                        "statusCode": 200, "errorCode": 0, "UID": "gigya-uid-1",
                        "UIDSignature": SIGNATURE, "signatureTimestamp": "1700000000",
                    }),
                )
            }
            (API_HOST, "POST", "/v2/login") => {
                let v = r.json();
                if v["gigya"]["signature"] != json!(SIGNATURE) || v["gigya"]["uid"] != json!("gigya-uid-1") {
                    return Resp::json(200, &json!({ "errorCode": "AuthenticationFailed" }));
                }
                s.logins += 1;
                let robots: Map<String, Value> = s
                    .robots
                    .iter()
                    .map(|(blid, password, name, sku)| {
                        (
                            blid.clone(),
                            json!({ "password": password, "name": name, "sku": sku, "softwareVer": "v2.4.16-138", "user_cert": false }),
                        )
                    })
                    .collect();
                Resp::json(200, &json!({ "credentials": { "AccessKeyId": "x" }, "robots": robots }))
            }
            _ => Resp::not_found(),
        }
    }
}
