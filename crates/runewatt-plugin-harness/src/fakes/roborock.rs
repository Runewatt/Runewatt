//! Simulated Roborock robots on TCP 58867, speaking the "1.0" framing (AES-ECB with a key
//! from md5 of the scrambled timestamp, the local key and a salt) or the "L01" framing
//! (AES-256-GCM with nonces from the hello), each message ending in a CRC32. A robot only
//! answers a hello in its own version, and a request that doesn't open with its local key
//! goes unanswered, as real robots do. Commands are JSON-RPC in data point 101, answered in
//! 102. [`Device::push`] sends data points the way a robot reports changes by itself.
//! [`Device::announcement`] is the broadcast robots send on UDP 58866. [`Cloud`] is the
//! Roborock account: region lookup, the emailed code, sign-in and the Hawk-signed home.

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, Payload};
use hmac::{Hmac, Mac};
use md5::Md5;
use runewatt_lan::{FakeHttp, FakeNet, FakeTcpSession, Req, Resp};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 58867;
pub const BROADCAST_PORT: u16 = 58866;
const SALT: &[u8] = b"TXdfu$jyZ#TZHsg4";
const BROADCAST_KEY: &[u8; 16] = b"qWKYcdQWrbm9hPqe";
const HEADER: usize = 17;

#[derive(Debug, Clone)]
pub struct State {
    pub ip: String,
    pub duid: String,
    pub key: String,
    /// "1.0" or "L01".
    pub ver: String,
    /// What `get_status` answers.
    pub status: Map<String, Value>,
    pub consumables: Value,
    /// What `get_room_mapping` answers; None: the robot doesn't know the method.
    pub rooms: Option<Value>,
    /// Methods answered with an error instead: (code, message).
    pub refuse: BTreeMap<String, (i64, String)>,
    /// Off the network: refuses connections.
    pub offline: bool,
    pub connections: u32,
    /// The version of every hello it got.
    pub hellos: Vec<String>,
    /// Every request it understood: (method, params).
    pub calls: Vec<(String, Value)>,
    /// Requests that didn't open with its key.
    pub unreadable: u32,
    pub pings: u32,
    pushes: Vec<Value>,
}

#[derive(Clone)]
pub struct Device(pub Arc<Mutex<State>>);

impl Device {
    pub fn new(ip: &str, duid: &str, key: &str, ver: &str) -> Self {
        let status = json!({
            "state": 8, "battery": 100, "fan_power": 102, "error_code": 0,
            "clean_area": 32_500_000, "clean_time": 1_800, "in_cleaning": 0, "msg_ver": 2,
        });
        Device(Arc::new(Mutex::new(State {
            ip: ip.into(),
            duid: duid.into(),
            key: key.into(),
            ver: ver.into(),
            status: status.as_object().cloned().unwrap(),
            consumables: json!({
                "main_brush_work_time": 540_000, "side_brush_work_time": 72_000,
                "filter_work_time": 540_000, "sensor_dirty_time": 3_600,
            }),
            rooms: Some(json!([[16, "11"], [17, "12"], [18, "99"]])),
            refuse: BTreeMap::new(),
            offline: false,
            connections: 0,
            hellos: vec![],
            calls: vec![],
            unreadable: 0,
            pings: 0,
            pushes: vec![],
        })))
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    /// The methods it was asked to run, in order.
    pub fn methods(&self) -> Vec<String> {
        self.state().calls.into_iter().map(|(m, _)| m).collect()
    }
    /// Report data points by itself (121 state, 122 battery, 123 fan power, 120 error).
    pub fn push(&self, dps: Value) {
        let mut s = self.0.lock().unwrap();
        for (dp, field) in [("121", "state"), ("122", "battery"), ("123", "fan_power"), ("120", "error_code")] {
            if let Some(v) = dps.get(dp) {
                s.status.insert(field.into(), v.clone());
            }
        }
        s.pushes.push(dps);
    }

    /// The broadcast a robot sends to UDP 58866 with its duid and address.
    pub fn announcement(&self) -> Vec<u8> {
        let s = self.state();
        let body = json!({ "duid": s.duid, "ip": s.ip, "version": s.ver }).to_string();
        let mut d = s.ver.as_bytes().to_vec();
        d.extend([0, 0, 0, 1, 0, 1]);
        let sealed = if s.ver == "L01" {
            let key: [u8; 32] = Sha256::digest(BROADCAST_KEY).into();
            let iv = &Sha256::digest(&d[..9])[..12];
            gcm(&key).encrypt(GenericArray::from_slice(iv), Payload { msg: body.as_bytes(), aad: &[] }).unwrap()
        } else {
            ecb(BROADCAST_KEY, body.as_bytes())
        };
        d.extend((sealed.len() as u16).to_be_bytes());
        d.extend(sealed);
        let crc = crc32(&d);
        d.extend(crc.to_be_bytes());
        d
    }

    /// The robot on TCP 58867, and its broadcast as the answer to anything sent to UDP 58866.
    pub fn register(&self, net: FakeNet) -> FakeNet {
        let ip = self.state().ip;
        let d = self.clone();
        let announce = self.clone();
        net.tcp_with(&ip, PORT, move |_| {
            let mut s = d.0.lock().unwrap();
            if s.offline {
                return None;
            }
            s.connections += 1;
            let seen = s.pushes.len();
            drop(s);
            Some(Box::new(Session { dev: d.clone(), buf: vec![], codec: None, seen }))
        })
        .udp_replying_to(&ip, BROADCAST_PORT, BROADCAST_PORT, move |_| {
            if announce.state().offline { vec![] } else { vec![announce.announcement()] }
        })
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for b in data {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn ecb(key: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let n = 16 - data.len() % 16;
    let mut out = data.to_vec();
    out.extend(std::iter::repeat_n(n as u8, n));
    let c = Aes128::new(GenericArray::from_slice(key));
    for b in out.as_chunks_mut::<16>().0 {
        c.encrypt_block(GenericArray::from_mut_slice(&mut b[..]));
    }
    out
}

fn unecb(key: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || !data.len().is_multiple_of(16) {
        return None;
    }
    let mut out = data.to_vec();
    let c = Aes128::new(GenericArray::from_slice(key));
    for b in out.as_chunks_mut::<16>().0 {
        c.decrypt_block(GenericArray::from_mut_slice(&mut b[..]));
    }
    let n = usize::from(*out.last()?);
    if n == 0 || n > 16 || out[out.len() - n..].iter().any(|b| usize::from(*b) != n) {
        return None;
    }
    out.truncate(out.len() - n);
    Some(out)
}

fn gcm(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(GenericArray::from_slice(key))
}

fn key_input(ts: u32, key: &str) -> Vec<u8> {
    let hex = format!("{ts:08x}");
    let h = hex.as_bytes();
    let scrambled: Vec<u8> = [5, 6, 3, 7, 1, 2, 0, 4].iter().map(|i| h[*i]).collect();
    [&scrambled[..], key.as_bytes(), SALT].concat()
}

/// The session's keys and nonces.
struct Codec {
    ver: String,
    key: String,
    /// The client's hello nonce, then the robot's.
    nonces: (u32, u32),
}

impl Codec {
    fn iv_aad(&self, seq: u32, random: u32, ts: u32) -> ([u8; 12], Vec<u8>) {
        let d = Sha256::digest([seq.to_be_bytes(), random.to_be_bytes(), ts.to_be_bytes()].concat());
        let mut aad = seq.to_be_bytes().to_vec();
        aad.extend(self.nonces.0.to_be_bytes());
        aad.extend(self.nonces.1.to_be_bytes());
        aad.extend(random.to_be_bytes());
        aad.extend(ts.to_be_bytes());
        (d[..12].try_into().unwrap(), aad)
    }

    fn seal(&self, seq: u32, random: u32, ts: u32, plain: &[u8]) -> Vec<u8> {
        if self.ver == "L01" {
            let key: [u8; 32] = Sha256::digest(key_input(ts, &self.key)).into();
            let (iv, aad) = self.iv_aad(seq, random, ts);
            return gcm(&key).encrypt(GenericArray::from_slice(&iv), Payload { msg: plain, aad: &aad }).unwrap();
        }
        ecb(&Md5::digest(key_input(ts, &self.key)).into(), plain)
    }

    fn open(&self, seq: u32, random: u32, ts: u32, sealed: &[u8]) -> Option<Vec<u8>> {
        if self.ver == "L01" {
            let key: [u8; 32] = Sha256::digest(key_input(ts, &self.key)).into();
            let (iv, aad) = self.iv_aad(seq, random, ts);
            return gcm(&key).decrypt(GenericArray::from_slice(&iv), Payload { msg: sealed, aad: &aad }).ok();
        }
        unecb(&Md5::digest(key_input(ts, &self.key)).into(), sealed)
    }
}

/// A framed message: length, version, seq, random, timestamp, protocol, then the sealed
/// payload with its length, and the CRC32 of all of it.
fn frame(ver: &str, seq: u32, random: u32, ts: u32, protocol: u16, sealed: Option<Vec<u8>>) -> Vec<u8> {
    let mut body = ver.as_bytes().to_vec();
    body.extend(seq.to_be_bytes());
    body.extend(random.to_be_bytes());
    body.extend(ts.to_be_bytes());
    body.extend(protocol.to_be_bytes());
    if let Some(s) = sealed {
        body.extend((s.len() as u16).to_be_bytes());
        body.extend(s);
    }
    let crc = crc32(&body);
    body.extend(crc.to_be_bytes());
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend(body);
    out
}

struct Session {
    dev: Device,
    buf: Vec<u8>,
    codec: Option<Codec>,
    seen: usize,
}

impl Session {
    fn reply(&mut self, protocol: u16, plain: Option<&[u8]>) -> Vec<u8> {
        let c = self.codec.as_ref().unwrap();
        let (seq, random, ts) =
            (rand::random::<u32>() % 900_000 + 100_000, rand::random::<u32>() % 90_000, 1_700_000_000);
        let sealed = plain.map(|p| c.seal(seq, random, ts, p));
        frame(&c.ver, seq, random, ts, protocol, sealed)
    }

    fn answer(&mut self, method: &str, params: &Value) -> Value {
        let mut s = self.dev.0.lock().unwrap();
        s.calls.push((method.to_string(), params.clone()));
        if let Some((code, message)) = s.refuse.get(method) {
            return json!({ "error": { "code": code, "message": message } });
        }
        let cleaning = s.status.get("in_cleaning").and_then(Value::as_i64).unwrap_or(0);
        let mut set = |state: i64, in_cleaning: i64| {
            s.status.insert("state".into(), json!(state));
            s.status.insert("in_cleaning".into(), json!(in_cleaning));
        };
        let result = match method {
            "get_status" => json!([s.status]),
            "get_consumable" => json!([s.consumables]),
            "get_room_mapping" => s.rooms.clone().unwrap_or(json!("unknown_method")),
            "app_start" => {
                set(5, 1);
                json!(["ok"])
            }
            "app_segment_clean" => {
                set(18, 3);
                json!(["ok"])
            }
            "resume_segment_clean" => {
                set(18, 3);
                json!(["ok"])
            }
            "app_spot" => {
                set(11, 0);
                json!(["ok"])
            }
            "app_pause" => {
                set(10, cleaning);
                json!(["ok"])
            }
            "app_stop" => {
                set(3, 0);
                json!(["ok"])
            }
            "app_charge" => {
                set(6, 0);
                json!(["ok"])
            }
            "find_me" => json!(["ok"]),
            "set_custom_mode" => {
                let code = params[0].clone();
                s.status.insert("fan_power".into(), code);
                json!(["ok"])
            }
            _ => json!("unknown_method"),
        };
        json!({ "result": result })
    }

    fn handle(&mut self, m: &[u8]) -> Option<Vec<u8>> {
        if m.len() < HEADER {
            return Some(vec![]);
        }
        let ver = String::from_utf8_lossy(&m[..3]).to_string();
        let u32_at = |i: usize| u32::from_be_bytes(m[i..i + 4].try_into().unwrap());
        let (seq, random, ts) = (u32_at(3), u32_at(7), u32_at(11));
        let protocol = u16::from_be_bytes([m[15], m[16]]);
        let (my_ver, key) = {
            let s = self.dev.state();
            (s.ver, s.key)
        };
        match protocol {
            // Hello: answered only in the robot's own version.
            0 => {
                self.dev.0.lock().unwrap().hellos.push(ver.clone());
                if ver != my_ver {
                    return Some(vec![]);
                }
                let mine = rand::random::<u32>() % 20_000 + 10_000;
                self.codec = Some(Codec { ver: ver.clone(), key, nonces: (random, mine) });
                Some(frame(&ver, seq + 1, mine, 1_700_000_000, 1, None))
            }
            2 if self.codec.is_some() => {
                self.dev.0.lock().unwrap().pings += 1;
                Some(self.reply(3, None))
            }
            4 if self.codec.is_some() => {
                let c = self.codec.as_ref().unwrap();
                if ver != c.ver || m.len() < HEADER + 2 {
                    return Some(vec![]);
                }
                let len = usize::from(u16::from_be_bytes([m[17], m[18]]));
                let end = HEADER + 2 + len;
                if m.len() < end + 4 || crc32(&m[..end]) != u32::from_be_bytes(m[end..end + 4].try_into().unwrap()) {
                    return Some(vec![]);
                }
                let Some(plain) = c.open(seq, random, ts, &m[HEADER + 2..end]) else {
                    self.dev.0.lock().unwrap().unreadable += 1;
                    return Some(vec![]);
                };
                let v: Value = serde_json::from_slice(&plain).ok()?;
                let req: Value = serde_json::from_str(v["dps"]["101"].as_str()?).ok()?;
                let method = req["method"].as_str().unwrap_or("").to_string();
                let mut answer = self.answer(&method, &req["params"]);
                answer["id"] = req["id"].clone();
                let body = json!({ "dps": { "102": answer.to_string() }, "t": 1_700_000_000 }).to_string();
                Some(self.reply(4, Some(body.as_bytes())))
            }
            _ => Some(vec![]),
        }
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        while self.buf.len() >= 4 {
            let len = u32::from_be_bytes(self.buf[..4].try_into().unwrap()) as usize;
            if self.buf.len() < 4 + len {
                break;
            }
            let m: Vec<u8> = self.buf.drain(..4 + len).skip(4).collect();
            out.extend(self.handle(&m)?);
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        if self.codec.is_none() {
            return vec![];
        }
        let pushes: Vec<Value> = {
            let s = self.dev.0.lock().unwrap();
            s.pushes[self.seen.min(s.pushes.len())..].to_vec()
        };
        self.seen += pushes.len();
        let mut out = vec![];
        for dps in pushes {
            let body = json!({ "dps": dps, "t": 1_700_000_000 }).to_string();
            out.extend(self.reply(4, Some(body.as_bytes())));
        }
        out
    }

    fn is_closed(&self) -> bool {
        self.dev.0.lock().unwrap().offline
    }
}

// ------------------------------------------------------------------ cloud ----

pub const CLOUD_HOST: &str = "usiot.roborock.com";
pub const API_HOST: &str = "api-us.roborock.com";

#[derive(Debug, Clone)]
pub struct CloudState {
    pub email: String,
    /// The code the last email carried.
    pub code: Option<String>,
    pub codes_sent: u32,
    pub sign_ins: u32,
    pub home_reads: u32,
    pub rooms: Value,
    /// The devices the home lists, as the API gives them (`duid`, `name`, `localKey`, ...).
    pub devices: Vec<Value>,
    /// Paths asked for, in order.
    pub requests: Vec<String>,
    /// The session ran out: the home answers "expired".
    pub expired: bool,
    /// Signed requests whose Hawk header didn't check out.
    pub bad_signatures: u32,
}

#[derive(Clone)]
pub struct Cloud(pub Arc<Mutex<CloudState>>);

const TOKEN: &str = "rr-token-1";
const RRIOT_U: &str = "user-u";
const RRIOT_S: &str = "sess-s";
const RRIOT_H: &str = "hawk-key-h";
const HOME_ID: u64 = 1_234_567;

impl Cloud {
    pub fn new(email: &str) -> Self {
        Cloud(Arc::new(Mutex::new(CloudState {
            email: email.into(),
            code: None,
            codes_sent: 0,
            sign_ins: 0,
            home_reads: 0,
            rooms: json!([{ "id": 11, "name": "Kitchen" }, { "id": 12, "name": "Hall" }]),
            devices: vec![],
            requests: vec![],
            expired: false,
            bad_signatures: 0,
        })))
    }
    /// A robot in the home, with its local key and the product the cloud lists it under.
    pub fn with_robot(self, d: &Device, name: &str) -> Self {
        let s = d.state();
        self.0.lock().unwrap().devices.push(json!({
            "duid": s.duid, "name": name, "localKey": s.key, "productId": "p1", "pv": "1.0", "fv": "02.16.12",
        }));
        self
    }
    pub fn state(&self) -> CloudState {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut CloudState)) {
        f(&mut self.0.lock().unwrap());
    }
    pub fn register(&self, net: FakeNet) -> FakeNet {
        net.http(CLOUD_HOST, self.clone()).http(API_HOST, self.clone())
    }
}

fn b64(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The Hawk header the home request should carry, from the fields the client sent.
fn hawk_ok(header: &str, path: &str) -> bool {
    let field = |name: &str| {
        let start = header.find(&format!("{name}=\""))? + name.len() + 2;
        let end = header[start..].find('"')? + start;
        Some(header[start..end].to_string())
    };
    let (Some(id), Some(s), Some(ts), Some(nonce), Some(mac)) =
        (field("id"), field("s"), field("ts"), field("nonce"), field("mac"))
    else {
        return false;
    };
    let md5: String = Md5::digest(path.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let prestr = [RRIOT_U, RRIOT_S, &nonce, &ts, &md5, "", ""].join(":");
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(RRIOT_H.as_bytes()).unwrap();
    m.update(prestr.as_bytes());
    id == RRIOT_U && s == RRIOT_S && mac == b64(&m.finalize().into_bytes())
}

impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.path.clone());
        let ok = |data: Value| Resp::json(200, &json!({ "code": 200, "msg": "success", "data": data }));
        let fail = |code: i64, msg: &str| Resp::json(200, &json!({ "code": code, "msg": msg, "data": null }));
        let known = |email: Option<String>, s: &CloudState| email.is_some_and(|e| e.eq_ignore_ascii_case(&s.email));
        if r.host == API_HOST {
            let path = r.path.clone();
            if r.method != "GET" || !path.ends_with(&format!("/user/homes/{HOME_ID}")) {
                return Resp::not_found();
            }
            if !hawk_ok(r.header("authorization").unwrap_or(""), &path) {
                s.bad_signatures += 1;
                return Resp::json(200, &json!({ "success": false, "msg": "signature error" }));
            }
            if !path.starts_with("/v3/") {
                return Resp::not_found();
            }
            s.home_reads += 1;
            return Resp::json(
                200,
                &json!({ "success": true, "result": {
                    "id": HOME_ID, "name": "Home",
                    "products": [{ "id": "p1", "model": "roborock.vacuum.a15", "category": "robot.vacuum.cleaner" }],
                    "devices": s.devices, "receivedDevices": [], "rooms": s.rooms,
                }}),
            );
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("POST", "/api/v1/getUrlByEmail") => {
                if known(r.q("email").map(str::to_string), &s) {
                    ok(json!({ "url": format!("https://{CLOUD_HOST}"), "country": "US", "countrycode": "1" }))
                } else {
                    ok(json!({ "url": format!("https://{CLOUD_HOST}"), "country": null, "countrycode": null }))
                }
            }
            ("POST", "/api/v4/email/code/send") => {
                if !known(r.form("email"), &s) {
                    return fail(2008, "account does not exist");
                }
                s.codes_sent += 1;
                s.code = Some(format!("{:06}", 123_456 + s.codes_sent));
                ok(Value::Null)
            }
            ("POST", "/api/v3/key/sign") => ok(json!({ "k": "signed-k" })),
            ("GET", "/api/v3/app/agreement/latest") => ok(json!({ "majorVersion": 14, "minorVersion": 0 })),
            ("POST", "/api/v4/auth/email/login/code") => {
                if r.header("x-mercy-k") != Some("signed-k") {
                    return fail(1001, "missing signature");
                }
                if !known(r.form("email"), &s) {
                    return fail(3039, "account does not exist");
                }
                if s.code.is_none() || r.form("code") != s.code {
                    return fail(2018, "verification code is invalid");
                }
                s.code = None;
                s.sign_ins += 1;
                ok(json!({
                    "uid": 1, "token": TOKEN,
                    "rriot": { "u": RRIOT_U, "s": RRIOT_S, "h": RRIOT_H, "k": "k", "r": { "a": format!("https://{API_HOST}") } },
                }))
            }
            ("GET", "/api/v1/getHomeDetail") => {
                if s.expired || r.header("authorization") != Some(TOKEN) {
                    return fail(2010, "token expired");
                }
                ok(json!({ "id": 1, "name": "Home", "rrHomeId": HOME_ID }))
            }
            _ => Resp::not_found(),
        }
    }
}
