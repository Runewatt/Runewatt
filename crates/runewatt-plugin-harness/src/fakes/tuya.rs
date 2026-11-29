//! Simulated Tuya Wi-Fi devices on TCP port 6668, speaking protocol 3.3, 3.4 or 3.5 with
//! their local key: status queries, changes with a status frame after each, heartbeats,
//! and the session-key exchange 3.4 and 3.5 start with. A frame in another version, or
//! under another key, gets the connection closed, as real devices do. Changes made with
//! [`Device::set_dp`] reach connected clients as status frames. [`Cloud`] is the Tuya cloud
//! the local keys and thing models come from.

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes_gcm::Aes128Gcm;
use aes_gcm::aead::{Aead, Payload};
use hmac::{Hmac, Mac};
use rand::RngCore;
use runewatt_lan::{FakeHttp, FakeNet, FakeTcpSession, Req, Resp};
use serde_json::{Map, Value, json};
use sha2::Sha256;
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 6668;
/// Where devices announce themselves (encrypted; 6666 is the old, plain one).
pub const ANNOUNCE_PORT: u16 = 6667;
/// The key every device encrypts its announcements with: MD5 of `yGAdlopoPVldABfn`.
const UDP_KEY: [u8; 16] = [108, 30, 200, 226, 187, 155, 181, 154, 181, 11, 13, 175, 100, 155, 65, 10];

#[derive(Debug, Clone)]
pub struct State {
    pub ip: String,
    pub id: String,
    pub key: [u8; 16],
    /// "3.3", "3.4" or "3.5".
    pub ver: String,
    pub dps: Map<String, Value>,
    /// Off the network: refuses connections and drops the open ones.
    pub offline: bool,
    pub connections: u32,
    /// Every command it understood, in order.
    pub commands: Vec<u32>,
    /// The `dps` of every change it was sent.
    pub controls: Vec<Value>,
    /// Changes made on the device, numbered, for the status frames.
    changes: Vec<(u64, String, Value)>,
}

#[derive(Clone)]
pub struct Device(pub Arc<Mutex<State>>);

impl Device {
    pub fn new(ip: &str, id: &str, key: &str, ver: &str, dps: Value) -> Self {
        Device(Arc::new(Mutex::new(State {
            ip: ip.into(),
            id: id.into(),
            key: key.as_bytes().try_into().expect("16-byte key"),
            ver: ver.into(),
            dps: dps.as_object().cloned().unwrap_or_default(),
            offline: false,
            connections: 0,
            commands: vec![],
            controls: vec![],
            changes: vec![],
        })))
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    /// Change a DP on the device, as its own button or app would.
    pub fn set_dp(&self, dp: &str, v: Value) {
        let mut s = self.0.lock().unwrap();
        s.dps.insert(dp.into(), v.clone());
        let n = s.changes.len() as u64 + 1;
        s.changes.push((n, dp.into(), v));
    }

    /// What the device broadcasts every few seconds to UDP 6667: its id, address and
    /// version, encrypted with the key every device shares (in a 3.5 frame for 3.5 devices).
    pub fn announcement(&self) -> Vec<u8> {
        let s = self.state();
        let body = json!({
            "ip": s.ip, "gwId": s.id, "active": 2, "ability": 0, "mode": 0, "encrypt": true,
            "productKey": "keyjup78v54myhan", "version": s.ver,
        })
        .to_string();
        let plain = [&[0u8, 0, 0, 0][..], body.as_bytes()].concat();
        if s.ver == "3.5" {
            let mut f = vec![0, 0, 0x66, 0x99, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x13];
            f.extend(((12 + plain.len() + 16 + 4) as u32).to_be_bytes());
            let iv = [7u8; 12];
            let c = Aes128Gcm::new(GenericArray::from_slice(&UDP_KEY));
            let sealed = c.encrypt(GenericArray::from_slice(&iv), Payload { msg: &plain, aad: &f[4..18] }).unwrap();
            f.extend(iv);
            f.extend(sealed);
            f.extend([0, 0, 0x99, 0x66]);
            return f;
        }
        let body = [&[0u8, 0, 0, 0][..], &ecb(&UDP_KEY, body.as_bytes(), true)].concat();
        let mut f = vec![0, 0, 0x55, 0xAA, 0, 0, 0, 0, 0, 0, 0, 0x13];
        f.extend(((body.len() + 8) as u32).to_be_bytes());
        f.extend(body);
        let c = crc32(&f);
        f.extend(c.to_be_bytes());
        f.extend([0, 0, 0xAA, 0x55]);
        f
    }

    pub fn register(&self, net: FakeNet) -> FakeNet {
        let ip = self.state().ip;
        let d = self.clone();
        net.tcp_with(&ip, PORT, move |_| {
            let mut s = d.0.lock().unwrap();
            if s.offline {
                return None;
            }
            s.connections += 1;
            let seen = s.changes.len() as u64;
            let (ver, key) = (s.ver.clone(), s.key);
            drop(s);
            Some(Box::new(Session {
                dev: d.clone(),
                ready: ver == "3.3",
                ver,
                key,
                buf: vec![],
                seq: 0,
                nonce: None,
                seen,
                closed: false,
            }))
        })
    }
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).unwrap();
    m.update(data);
    m.finalize().into_bytes().to_vec()
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for b in data {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn ecb(key: &[u8; 16], data: &[u8], pad: bool) -> Vec<u8> {
    let mut out = data.to_vec();
    if pad {
        let n = 16 - data.len() % 16;
        out.extend(std::iter::repeat_n(n as u8, n));
    }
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
    let n = *out.last()? as usize;
    if n == 0 || n > 16 || out[out.len() - n..].iter().any(|b| *b as usize != n) {
        return None;
    }
    out.truncate(out.len() - n);
    Some(out)
}

fn bare(cmd: u32) -> bool {
    matches!(cmd, 3 | 4 | 5 | 9 | 10 | 16 | 18 | 64)
}

struct Session {
    dev: Device,
    ver: String,
    /// The local key, then the session key.
    key: [u8; 16],
    buf: Vec<u8>,
    seq: u32,
    /// The device's nonce and the client's, during the session exchange.
    nonce: Option<([u8; 16], [u8; 16])>,
    /// Past the session exchange (always, for 3.3).
    ready: bool,
    seen: u64,
    closed: bool,
}

impl Session {
    fn header(&self) -> Vec<u8> {
        let mut h = self.ver.as_bytes().to_vec();
        h.extend([0u8; 12]);
        h
    }

    /// A client frame to its command and payload; None when it isn't one this device can
    /// read.
    fn open(&self, f: &[u8]) -> Option<(u32, Vec<u8>)> {
        let ver = self.ver.as_str();
        if ver == "3.5" {
            if f[..4] != [0, 0, 0x66, 0x99] || f.len() < 18 + 12 + 16 + 4 {
                return None;
            }
            let cmd = u32::from_be_bytes(f[10..14].try_into().ok()?);
            let c = Aes128Gcm::new(GenericArray::from_slice(&self.key));
            let plain = c
                .decrypt(GenericArray::from_slice(&f[18..30]), Payload { msg: &f[30..f.len() - 4], aad: &f[4..18] })
                .ok()?;
            let h = self.header();
            return Some((cmd, plain.strip_prefix(&h[..]).unwrap_or(&plain).to_vec()));
        }
        if f[..4] != [0, 0, 0x55, 0xAA] {
            return None;
        }
        let cmd = u32::from_be_bytes(f[8..12].try_into().ok()?);
        let body = if ver == "3.3" {
            let end = f.len().checked_sub(8).filter(|e| *e >= 16)?;
            if crc32(&f[..end]) != u32::from_be_bytes(f[end..end + 4].try_into().ok()?) {
                return None;
            }
            &f[16..end]
        } else {
            let end = f.len().checked_sub(36).filter(|e| *e >= 16)?;
            if hmac(&self.key, &f[..end]) != f[end..end + 32] {
                return None;
            }
            &f[16..end]
        };
        let h = self.header();
        if ver == "3.3" {
            let body = body.strip_prefix(&h[..]).unwrap_or(body);
            if body.is_empty() {
                return Some((cmd, vec![]));
            }
            return Some((cmd, unecb(&self.key, body)?));
        }
        if body.is_empty() {
            return Some((cmd, vec![]));
        }
        let plain = unecb(&self.key, body)?;
        Some((cmd, plain.strip_prefix(&h[..]).unwrap_or(&plain).to_vec()))
    }

    /// A device frame: the return code first unless it's a status frame.
    fn seal(&mut self, cmd: u32, payload: &[u8]) -> Vec<u8> {
        self.seq += 1;
        let code: &[u8] = if cmd == 8 { &[] } else { &[0, 0, 0, 0] };
        let header = if bare(cmd) || payload.is_empty() { vec![] } else { self.header() };
        if self.ver == "3.5" {
            let plain = [code, &header, payload].concat();
            let mut f = vec![0, 0, 0x66, 0x99, 0, 0];
            f.extend(self.seq.to_be_bytes());
            f.extend(cmd.to_be_bytes());
            f.extend(((12 + plain.len() + 16 + 4) as u32).to_be_bytes());
            let mut iv = [0u8; 12];
            rand::thread_rng().fill_bytes(&mut iv);
            let c = Aes128Gcm::new(GenericArray::from_slice(&self.key));
            let sealed = c.encrypt(GenericArray::from_slice(&iv), Payload { msg: &plain, aad: &f[4..18] }).unwrap();
            f.extend(iv);
            f.extend(sealed);
            f.extend([0, 0, 0x99, 0x66]);
            return f;
        }
        let body = if self.ver == "3.3" {
            let enc = if payload.is_empty() { vec![] } else { ecb(&self.key, payload, true) };
            [code, &header, &enc].concat()
        } else {
            let plain = [&header[..], payload].concat();
            let enc = if plain.is_empty() { vec![] } else { ecb(&self.key, &plain, true) };
            [code, &enc].concat()
        };
        let tail = if self.ver == "3.3" { 4 } else { 32 };
        let mut f = vec![0, 0, 0x55, 0xAA];
        f.extend(self.seq.to_be_bytes());
        f.extend(cmd.to_be_bytes());
        f.extend(((body.len() + tail + 4) as u32).to_be_bytes());
        f.extend(body);
        if self.ver == "3.3" {
            let c = crc32(&f);
            f.extend(c.to_be_bytes());
        } else {
            let h = hmac(&self.key, &f);
            f.extend(h);
        }
        f.extend([0, 0, 0xAA, 0x55]);
        f
    }

    fn status(&mut self, dps: Map<String, Value>) -> Vec<u8> {
        let (id, ver) = {
            let s = self.dev.0.lock().unwrap();
            (s.id.clone(), s.ver.clone())
        };
        let body = if ver == "3.3" {
            json!({ "devId": id, "dps": dps, "t": 1_700_000_000 })
        } else {
            json!({ "protocol": 4, "t": 1_700_000_000, "data": { "dps": dps } })
        };
        self.seal(8, body.to_string().as_bytes())
    }

    /// One frame's answer; None hangs up.
    fn handle(&mut self, cmd: u32, p: &[u8]) -> Option<Vec<u8>> {
        let local_key = self.dev.state().key;
        if !self.ready {
            // 3.4 and 3.5 start with the session exchange.
            match cmd {
                3 if p.len() == 16 => {
                    let mut remote = [0u8; 16];
                    rand::thread_rng().fill_bytes(&mut remote);
                    let local: [u8; 16] = p.try_into().ok()?;
                    self.nonce = Some((remote, local));
                    let answer = [&remote[..], &hmac(&local_key, &local)].concat();
                    return Some(self.seal(4, &answer));
                }
                5 => {
                    let (remote, local) = self.nonce?;
                    if p != hmac(&local_key, &remote) {
                        return None;
                    }
                    let x: Vec<u8> = local.iter().zip(remote).map(|(a, b)| a ^ b).collect();
                    let k = if self.ver == "3.5" {
                        let c = Aes128Gcm::new(GenericArray::from_slice(&local_key));
                        c.encrypt(GenericArray::from_slice(&local[..12]), Payload { msg: &x, aad: &[] }).unwrap()
                    } else {
                        ecb(&local_key, &x, false)
                    };
                    self.key = k[..16].try_into().unwrap();
                    self.ready = true;
                    self.dev.0.lock().unwrap().commands.push(5);
                    return Some(vec![]);
                }
                _ => return None,
            }
        }
        let v: Value = if p.is_empty() { json!({}) } else { serde_json::from_slice(p).ok()? };
        let mut s = self.dev.0.lock().unwrap();
        s.commands.push(cmd);
        let old = s.ver == "3.3";
        let id = s.id.clone();
        match (cmd, old) {
            (10, true) | (16, false) => {
                if old && v["devId"] != id.as_str() {
                    drop(s);
                    return Some(self.seal(cmd, b"data format error"));
                }
                let dps = s.dps.clone();
                drop(s);
                let body = if old { json!({ "devId": id, "dps": dps }) } else { json!({ "dps": dps }) };
                Some(self.seal(cmd, body.to_string().as_bytes()))
            }
            (9, _) => {
                drop(s);
                Some(self.seal(9, b""))
            }
            (7, true) | (13, false) => {
                let dps = if old { v["dps"].clone() } else { v["data"]["dps"].clone() };
                let dps = dps.as_object().cloned()?;
                if old && v["devId"] != id.as_str() {
                    return None;
                }
                s.controls.push(Value::Object(dps.clone()));
                for (k, val) in &dps {
                    s.dps.insert(k.clone(), val.clone());
                }
                drop(s);
                let mut out = self.seal(cmd, b"");
                out.extend(self.status(dps));
                Some(out)
            }
            _ => None,
        }
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.closed || self.dev.state().offline {
            self.closed = true;
            return None;
        }
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        loop {
            if self.buf.len() < 18 {
                break;
            }
            let (head, len_at) = match self.buf[..4] {
                [0, 0, 0x55, 0xAA] => (16, 12),
                [0, 0, 0x66, 0x99] => (18, 14),
                _ => {
                    self.closed = true;
                    return None;
                }
            };
            let len = u32::from_be_bytes(self.buf[len_at..len_at + 4].try_into().unwrap()) as usize;
            if self.buf.len() < head + len {
                break;
            }
            let f: Vec<u8> = self.buf.drain(..head + len).collect();
            let Some((cmd, p)) = self.open(&f) else {
                self.closed = true;
                return None;
            };
            match self.handle(cmd, &p) {
                Some(b) => out.extend(b),
                None => {
                    self.closed = true;
                    return None;
                }
            }
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        if !self.ready && self.ver != "3.3" || self.closed {
            return vec![];
        }
        let fresh: Vec<(u64, String, Value)> = {
            let s = self.dev.0.lock().unwrap();
            if s.offline {
                return vec![];
            }
            s.changes.iter().filter(|(n, _, _)| *n > self.seen).cloned().collect()
        };
        let Some(last) = fresh.last().map(|c| c.0) else { return vec![] };
        self.seen = last;
        let dps: Map<String, Value> = fresh.into_iter().map(|(_, k, v)| (k, v)).collect();
        self.status(dps)
    }

    fn is_closed(&self) -> bool {
        self.closed || self.dev.state().offline
    }
}

/// The Tuya cloud's Western America data center.
pub const CLOUD_HOST: &str = "openapi.tuyaus.com";

/// A device as the Tuya cloud knows it.
#[derive(Debug, Clone)]
pub struct CloudDevice {
    pub id: String,
    pub name: String,
    pub key: String,
    pub category: String,
    pub product: String,
    /// The thing model (`services[].properties[]`).
    pub model: Value,
}

#[derive(Debug, Clone)]
pub struct CloudState {
    pub access_id: String,
    pub secret: String,
    /// The app account the devices belong to.
    pub uid: String,
    pub devices: Vec<CloudDevice>,
    /// The paths asked for, in order.
    pub requests: Vec<String>,
    pub tokens: u32,
}

/// A simulated Tuya cloud project: signed requests (checked), tokens, device details with
/// their local keys, thing models, and the devices of the linked app account.
#[derive(Clone)]
pub struct Cloud(pub Arc<Mutex<CloudState>>);

impl Cloud {
    pub fn new(access_id: &str, secret: &str) -> Self {
        Cloud(Arc::new(Mutex::new(CloudState {
            access_id: access_id.into(),
            secret: secret.into(),
            uid: "az1700000000abcd".into(),
            devices: vec![],
            requests: vec![],
            tokens: 0,
        })))
    }
    pub fn with(self, d: CloudDevice) -> Self {
        self.0.lock().unwrap().devices.push(d);
        self
    }
    pub fn state(&self) -> CloudState {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut CloudState)) {
        f(&mut self.0.lock().unwrap());
    }
    pub fn register(&self, net: FakeNet) -> FakeNet {
        net.http(CLOUD_HOST, self.clone())
    }
}

/// The request signature, as Tuya documents it.
pub fn cloud_sign(id: &str, secret: &str, token: &str, t: &str, method: &str, url: &str, body: &[u8]) -> String {
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let to_sign = format!("{method}\n{}\n\n{url}", hex(&<Sha256 as sha2::Digest>::digest(body)));
    hex(&hmac(secret.as_bytes(), format!("{id}{token}{t}{to_sign}").as_bytes())).to_uppercase()
}

impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.path.clone());
        let ok = |v: Value| Resp::json(200, &json!({ "success": true, "result": v, "t": 1_700_000_000_000u64 }));
        let fail =
            |code: u32, msg: &str| Resp::json(200, &json!({ "success": false, "code": code, "msg": msg, "t": 1 }));
        if r.method != "GET" {
            return fail(1108, "uri path invalid");
        }
        if r.header("client_id") != Some(s.access_id.as_str()) {
            return fail(1005, "clientId is invalid");
        }
        let t = r.header("t").unwrap_or("");
        let token = r.header("access_token").unwrap_or("");
        let mut url = r.path.clone();
        if !r.query.is_empty() {
            let q: Vec<String> = r.query.iter().map(|(k, v)| format!("{k}={v}")).collect();
            url = format!("{url}?{}", q.join("&"));
        }
        let want = cloud_sign(&s.access_id, &s.secret, token, t, "GET", &url, &r.body);
        if r.header("sign") != Some(want.as_str()) || r.header("sign_method") != Some("HMAC-SHA256") {
            return fail(1004, "sign invalid");
        }
        if r.path == "/v1.0/token" {
            if !r.query.iter().any(|(k, v)| k == "grant_type" && v == "1") {
                return fail(1108, "uri path invalid");
            }
            s.tokens += 1;
            return ok(json!({
                "access_token": format!("tok-{}", s.tokens), "expire_time": 7200,
                "refresh_token": "refresh", "uid": "owner-uid",
            }));
        }
        if token.is_empty() || token != format!("tok-{}", s.tokens) {
            return fail(1010, "token invalid");
        }
        let parts: Vec<&str> = r.path.trim_start_matches('/').split('/').collect();
        let details = |d: &CloudDevice, uid: &str| {
            json!({
                "id": d.id, "name": d.name, "local_key": d.key, "category": d.category,
                "product_name": d.product, "uid": uid, "online": true, "ip": "203.0.113.7",
            })
        };
        match parts.as_slice() {
            ["v1.0", "devices", id] => match s.devices.iter().find(|d| d.id == *id) {
                Some(d) => ok(details(d, &s.uid)),
                None => fail(1106, "permission deny"),
            },
            ["v2.0", "cloud", "thing", id, "model"] => match s.devices.iter().find(|d| d.id == *id) {
                Some(d) => ok(json!({ "model": d.model.to_string() })),
                None => fail(1106, "permission deny"),
            },
            ["v1.0", "users", uid, "devices"] if *uid == s.uid => {
                ok(Value::Array(s.devices.iter().map(|d| details(d, &s.uid)).collect()))
            }
            _ => fail(1106, "permission deny"),
        }
    }
}
