//! Simulated TP-Link devices: an older Kasa plug that meters energy, speaking scrambled JSON
//! (an answer to the `get_sysinfo` broadcast on UDP 9999, framed requests on TCP 9999), and a
//! Tapo color bulb speaking KLAP (an answer to the discovery query on UDP 20002, then the
//! two-step handshake and encrypted requests over HTTP). Register them with
//! `FakeNet::udp(ip, IOT_PORT, plug.udp()).tcp(ip, IOT_PORT, plug.factory())` and
//! `FakeNet::udp(ip, DISCOVERY_PORT, bulb.udp()).http(ip, bulb.clone())`.

use runewatt_kasa::{self as kasa, Session};
use runewatt_lan::{FakeHttp, FakeTcpSession, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub use runewatt_kasa::{DISCOVERY_PORT, IOT_PORT};

#[derive(Debug, Clone)]
pub struct PlugState {
    pub alias: String,
    pub mac: String,
    pub on: bool,
    pub power_mw: u64,
    pub total_wh: u64,
    /// Every request it took over TCP.
    pub requests: Vec<Value>,
    /// It stops answering.
    pub offline: bool,
}

/// An HS110: a plug with an energy meter.
#[derive(Clone)]
pub struct Plug(pub Arc<Mutex<PlugState>>);

impl Plug {
    pub fn new(alias: &str, mac: &str) -> Self {
        Plug(Arc::new(Mutex::new(PlugState {
            alias: alias.into(),
            mac: mac.into(),
            on: true,
            power_mw: 61_200,
            total_wh: 12_345,
            requests: vec![],
            offline: false,
        })))
    }
    pub fn state(&self) -> PlugState {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut PlugState)) {
        f(&mut self.0.lock().unwrap());
    }

    fn sysinfo(s: &PlugState) -> Value {
        json!({
            "sw_ver": "1.5.4 Build 180815 Rel.121440", "hw_ver": "2.0", "type": "IOT.SMARTPLUGSWITCH",
            "model": "HS110(US)", "mac": s.mac, "deviceId": "8006ABCDEF0123456789", "alias": s.alias,
            "relay_state": u8::from(s.on), "feature": "TIM:ENE", "led_off": 0, "err_code": 0,
        })
    }

    /// The responder for `FakeNet::udp` on [`IOT_PORT`].
    pub fn udp(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let p = self.clone();
        move |d| {
            let s = p.0.lock().unwrap();
            if s.offline || kasa::xor_decrypt(d) != kasa::SYSINFO.as_bytes() {
                return vec![];
            }
            let answer = json!({ "system": { "get_sysinfo": Self::sysinfo(&s) } });
            vec![kasa::xor_encrypt(answer.to_string().as_bytes())]
        }
    }

    /// The factory for `FakeNet::tcp` on [`IOT_PORT`].
    pub fn factory(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let p = self.clone();
        move || Box::new(PlugConn { p: p.clone(), buf: vec![] })
    }

    fn answer(&self, q: &Value) -> Value {
        let mut s = self.0.lock().unwrap();
        s.requests.push(q.clone());
        let mut out = json!({});
        if let Some(st) = q["system"]["set_relay_state"]["state"].as_u64() {
            s.on = st == 1;
            out["system"] = json!({ "set_relay_state": { "err_code": 0 } });
        }
        if q["system"].get("get_sysinfo").is_some() {
            out["system"] = json!({ "get_sysinfo": Self::sysinfo(&s) });
        }
        if q["emeter"].get("get_realtime").is_some() {
            let mw = if s.on { s.power_mw } else { 0 };
            out["emeter"] = json!({ "get_realtime": {
                "power_mw": mw, "voltage_mv": 120_100, "current_ma": mw / 120, "total_wh": s.total_wh, "err_code": 0,
            } });
        }
        out
    }
}

struct PlugConn {
    p: Plug,
    buf: Vec<u8>,
}

impl FakeTcpSession for PlugConn {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.p.0.lock().unwrap().offline {
            return None;
        }
        self.buf.extend_from_slice(data);
        let len = kasa::frame_len(self.buf.get(..4)?)?;
        if self.buf.len() < 4 + len {
            return Some(vec![]);
        }
        let body: Vec<u8> = self.buf.drain(..4 + len).skip(4).collect();
        let q: Value = serde_json::from_slice(&kasa::xor_decrypt(&body)).ok()?;
        Some(kasa::frame(self.p.answer(&q).to_string().as_bytes()))
    }
}

#[derive(Clone)]
pub struct BulbState {
    pub nickname: String,
    pub mac: String,
    /// The account it was set up with; `None` for a factory default.
    pub account: Option<(String, String)>,
    pub on: bool,
    pub brightness: u64,
    pub color_temp: u64,
    pub hue: u64,
    pub saturation: u64,
    /// Handshakes that got through.
    pub handshakes: u32,
    /// Every request it decrypted.
    pub requests: Vec<Value>,
    /// The handshake in progress: both seeds and the cookie.
    pending: Option<([u8; 16], [u8; 16], String)>,
    session: Option<(Session, String)>,
}

/// An L530: a Tapo color bulb with KLAP v2.
#[derive(Clone)]
pub struct Bulb(pub Arc<Mutex<BulbState>>);

impl Bulb {
    pub fn new(nickname: &str, mac: &str, account: Option<(&str, &str)>) -> Self {
        Bulb(Arc::new(Mutex::new(BulbState {
            nickname: nickname.into(),
            mac: mac.into(),
            account: account.map(|(e, p)| (e.into(), p.into())),
            on: true,
            brightness: 60,
            color_temp: 2700,
            hue: 0,
            saturation: 100,
            handshakes: 0,
            requests: vec![],
            pending: None,
            session: None,
        })))
    }
    pub fn state(&self) -> BulbState {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut BulbState)) {
        f(&mut self.0.lock().unwrap());
    }
    /// Forget the session, as a restart or the day-long timeout does.
    pub fn expire(&self) {
        self.0.lock().unwrap().session = None;
    }

    /// The responder for `FakeNet::udp` on [`DISCOVERY_PORT`].
    pub fn udp(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let b = self.clone();
        move |d| {
            if d != kasa::DISCOVERY_QUERY {
                return vec![];
            }
            let s = b.0.lock().unwrap();
            let mut a = vec![0x02, 0, 0, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            a.extend(
                json!({ "result": {
                    "device_id": "802D7E1A", "owner": "", "device_type": "SMART.TAPOBULB",
                    "device_model": "L530E(US)", "ip": "", "mac": s.mac,
                    "mgt_encrypt_schm": { "is_support_https": false, "encrypt_type": "KLAP", "http_port": 80, "lv": 2 },
                }, "error_code": 0 })
                .to_string()
                .into_bytes(),
            );
            vec![a]
        }
    }

    fn auth(s: &BulbState) -> Vec<u8> {
        let (e, p) = s.account.clone().unwrap_or_default();
        kasa::auth_hash(2, &e, &p)
    }

    fn info(s: &BulbState) -> Value {
        json!({
            "device_id": "802D7E1A", "fw_ver": "1.1.0 Build 230823 Rel.201226", "hw_ver": "3.0",
            "type": "SMART.TAPOBULB", "model": "L530", "mac": s.mac, "nickname": kasa::base64(s.nickname.as_bytes()),
            "device_on": s.on, "brightness": s.brightness, "color_temp": s.color_temp, "hue": s.hue,
            "saturation": s.saturation, "color_temp_range": [2500, 6500],
        })
    }

    fn request(s: &mut BulbState, q: &Value) -> Value {
        s.requests.push(q.clone());
        match q["method"].as_str() {
            Some("get_device_info") => json!({ "error_code": 0, "result": Self::info(s) }),
            Some("set_device_info") => {
                let p = &q["params"];
                if let Some(on) = p["device_on"].as_bool() {
                    s.on = on;
                }
                for (k, slot) in [
                    ("brightness", &mut s.brightness),
                    ("color_temp", &mut s.color_temp),
                    ("hue", &mut s.hue),
                    ("saturation", &mut s.saturation),
                ] {
                    if let Some(v) = p[k].as_u64() {
                        *slot = v;
                    }
                }
                json!({ "error_code": 0 })
            }
            // Bulbs don't meter.
            _ => json!({ "error_code": -1002 }),
        }
    }
}

impl FakeHttp for Bulb {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        let cookie = r.header("cookie").unwrap_or_default().to_string();
        match (r.method.as_str(), r.path.as_str()) {
            ("POST", "/app/handshake1") => {
                let Ok(local) = <[u8; 16]>::try_from(r.body.as_slice()) else { return Resp::text(400, "") };
                let n = s.handshakes as u8;
                let remote: [u8; 16] = std::array::from_fn(|i| (i as u8).wrapping_mul(7).wrapping_add(n));
                let id = format!("TP_SESSIONID=F00D{n:02X}");
                let proof = kasa::device_proof(2, &local, &remote, &Self::auth(&s));
                s.pending = Some((local, remote, id.clone()));
                Resp {
                    status: 200,
                    headers: vec![("set-cookie".into(), format!("{id};TIMEOUT=86400"))],
                    body: [&remote[..], &proof].concat(),
                }
            }
            ("POST", "/app/handshake2") => {
                let Some((local, remote, id)) = s.pending.take() else { return Resp::text(400, "") };
                let auth = Self::auth(&s);
                if cookie != id || r.body != kasa::client_proof(2, &local, &remote, &auth) {
                    return Resp::text(403, "");
                }
                s.handshakes += 1;
                s.session = Some((Session::new(&local, &remote, &auth), id));
                Resp::text(200, "")
            }
            ("POST", "/app/request") => {
                let Some((session, id)) = s.session.clone() else { return Resp::text(403, "") };
                let Some(seq) = r.q("seq").and_then(|q| q.parse::<i32>().ok()) else { return Resp::text(400, "") };
                if cookie != id {
                    return Resp::text(403, "");
                }
                let Some(q) = session.open(seq, &r.body).and_then(|p| serde_json::from_slice::<Value>(&p).ok()) else {
                    return Resp::text(400, "");
                };
                let a = Self::request(&mut s, &q);
                Resp { status: 200, headers: vec![], body: session.seal(seq, a.to_string().as_bytes()) }
            }
            _ => Resp::not_found(),
        }
    }
}
