//! Simulated Samsung Tizen TV: REST on :8001, WebSocket remote on :8002.

use runewatt_lan::{ConnInfo, FakeHttp, FakeTcpSession, Req, Resp, ScanMatch, SsdpResponse};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::sync::{Arc, Mutex};

pub const MAC: &str = "64:1C:AE:12:34:56";

#[derive(Debug, Clone, PartialEq)]
pub enum Prompt {
    /// The viewer accepts as soon as the prompt appears.
    Accept,
    Deny,
    /// Waits until the test calls `accept_prompt`.
    Pending,
}

#[derive(Debug, Clone)]
pub struct State {
    /// "on" | "standby" | "off" (off = doesn't answer at all)
    pub power: String,
    pub prompt: Prompt,
    pub accepted: bool,
    pub tokens: Vec<String>,
    pub keys: Vec<String>,
    pub launched: Vec<String>,
    pub prompts_shown: u32,
    pub unmasked_frames: u32,
    /// What the TV calls itself (the API adds a "[TV] " prefix).
    pub name: String,
    pub mac: String,
    /// FrameTVSupport, when the model reports it.
    pub frame: Option<bool>,
}

#[derive(Clone)]
pub struct Tv(pub Arc<Mutex<State>>);

impl Tv {
    pub fn new(power: &str, prompt: Prompt) -> Self {
        Tv(Arc::new(Mutex::new(State {
            power: power.into(),
            prompt,
            accepted: false,
            tokens: vec![],
            keys: vec![],
            launched: vec![],
            prompts_shown: 0,
            unmasked_frames: 0,
            name: "Living Room".into(),
            mac: MAC.into(),
            frame: None,
        })))
    }
    /// Another TV: its own name, MAC address and Frame support.
    pub fn named(self, name: &str, mac: &str, frame: Option<bool>) -> Self {
        {
            let mut s = self.0.lock().unwrap();
            s.name = name.into();
            s.mac = mac.into();
            s.frame = frame;
        }
        self
    }
    /// The TV's answer to an SSDP search for Samsung remote-control receivers.
    pub fn ssdp(&self, ip: &str) -> SsdpResponse {
        let st = "urn:samsung.com:device:RemoteControlReceiver:1";
        SsdpResponse {
            address: ip.into(),
            location: format!("http://{ip}:7676/smp_15_"),
            search_target: st.into(),
            usn: format!("uuid:{}::{st}", self.state().mac.to_ascii_lowercase()),
            server: Some("SHP, UPnP/1.0, Samsung UPnP SDK/1.0".into()),
            headers: vec![],
        }
    }
    /// What newer TVs (2020 Frames among them) answer instead: only the root-device search.
    pub fn ssdp_root(&self, ip: &str) -> SsdpResponse {
        SsdpResponse {
            address: ip.into(),
            location: format!("http://{ip}:9119/screen_sharing"),
            search_target: "upnp:rootdevice".into(),
            usn: format!("uuid:{}::upnp:rootdevice", self.state().mac.to_ascii_lowercase()),
            server: Some("Samsung-Linux/4.1, UPnP/1.0, Samsung_UPnP_SDK/1.0".into()),
            headers: vec![],
        }
    }
    /// How Runewatt's own network scan knows a TV that answers no search (some Frame TVs):
    /// by the maker of its network card and its host name (`runewatt:scan`).
    pub fn scan_match(ip: &str) -> ScanMatch {
        ScanMatch {
            address: ip.into(),
            name: None,
            hostname: Some("Samsung.local".into()),
            maker: Some("Samsung Electronics Co.,Ltd".into()),
            model: None,
            via: "host".into(),
        }
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn accept_prompt(&self) {
        self.0.lock().unwrap().accepted = true;
    }
    /// Closure for FakeNet::on_wol: a magic packet wakes the TV.
    pub fn waker(&self) -> impl FnMut() + Send + 'static {
        let t = self.clone();
        move || t.0.lock().unwrap().power = "on".into()
    }
    pub fn remote(&self) -> impl FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send + 'static {
        let t = self.clone();
        move |info| {
            if !info.tls || t.0.lock().unwrap().power == "off" {
                return None;
            }
            Some(Box::new(Session {
                tv: t.clone(),
                buf: vec![],
                upgraded: false,
                waiting: false,
                authed: false,
                closed: false,
            }))
        }
    }
}

impl FakeHttp for Tv {
    fn handle(&mut self, r: &Req) -> Resp {
        let s = self.0.lock().unwrap();
        if s.power == "off" {
            return Resp::text(503, "no route to host");
        }
        if !r.is("GET", "/api/v2/") {
            return Resp::not_found();
        }
        let mut device = json!({ "PowerState": s.power, "modelName": "QN65QN90BAFXZA", "name": format!("[TV] {}", s.name), "wifiMac": s.mac.to_ascii_lowercase(), "TokenAuthSupport": "true", "OS": "Tizen" });
        if let Some(f) = s.frame {
            device["FrameTVSupport"] = json!(f.to_string());
        }
        Resp::json(
            200,
            &json!({ "device": device, "id": "uuid:0b0c0d0e", "name": format!("[TV] {}", s.name), "type": "Samsung SmartTV", "version": "2.0.25" }),
        )
    }
}

struct Session {
    tv: Tv,
    buf: Vec<u8>,
    upgraded: bool,
    waiting: bool,
    authed: bool,
    closed: bool,
}

fn b64(d: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Server frames are unmasked.
fn frame(text: &str) -> Vec<u8> {
    let p = text.as_bytes();
    let mut f = vec![0x81];
    match p.len() {
        n if n < 126 => f.push(n as u8),
        n if n <= 0xffff => {
            f.push(126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            f.push(127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    f.extend_from_slice(p);
    f
}

impl Session {
    /// Known clients get their token back; new ones get a fresh token.
    fn connected(&mut self, s: &mut State, existing: Option<String>) -> Vec<u8> {
        self.authed = true;
        let token = existing.unwrap_or_else(|| {
            let t = format!("{}", 11_110_000 + s.tokens.len() as u32 + 1);
            s.tokens.push(t.clone());
            t
        });
        frame(
            &json!({ "event": "ms.channel.connect", "data": { "id": "c1", "clients": [], "token": token } })
                .to_string(),
        )
    }

    /// Parse masked client frames; returns (opcode, payload) list.
    fn client_frames(&mut self) -> Vec<(u8, Vec<u8>)> {
        let mut out = vec![];
        loop {
            let b = &self.buf;
            if b.len() < 2 {
                break;
            }
            let op = b[0] & 0x0f;
            if b[1] & 0x80 == 0 {
                self.tv.0.lock().unwrap().unmasked_frames += 1;
                self.closed = true;
                break;
            }
            let (len, mut i) = match b[1] & 0x7f {
                126 if b.len() >= 4 => (u16::from_be_bytes([b[2], b[3]]) as usize, 4),
                127 if b.len() >= 10 => (u64::from_be_bytes(b[2..10].try_into().unwrap()) as usize, 10),
                126 | 127 => break,
                n => (n as usize, 2),
            };
            if b.len() < i + 4 + len {
                break;
            }
            let mask = [b[i], b[i + 1], b[i + 2], b[i + 3]];
            i += 4;
            let payload: Vec<u8> = b[i..i + len].iter().enumerate().map(|(j, x)| x ^ mask[j % 4]).collect();
            self.buf.drain(..i + len);
            out.push((op, payload));
        }
        out
    }
}

impl FakeTcpSession for Session {
    fn poll(&mut self) -> Vec<u8> {
        if self.waiting && !self.authed {
            let tv = self.tv.clone();
            let mut s = tv.0.lock().unwrap();
            if s.accepted {
                self.waiting = false;
                return self.connected(&mut s, None);
            }
        }
        vec![]
    }

    fn is_closed(&self) -> bool {
        self.closed
    }

    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.closed {
            return None;
        }
        self.buf.extend_from_slice(data);
        if !self.upgraded {
            let Some(end) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                return Some(vec![]);
            };
            let head = String::from_utf8_lossy(&self.buf[..end]).to_string();
            self.buf.drain(..end + 4);
            let path = head.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
            let key = head.lines().find_map(|l| {
                l.split_once(':')
                    .filter(|(k, _)| k.trim().eq_ignore_ascii_case("sec-websocket-key"))
                    .map(|(_, v)| v.trim().to_string())
            });
            let (Some(key), true) = (key, path.starts_with("/api/v2/channels/samsung.remote.control?name=")) else {
                return Some(b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec());
            };
            self.upgraded = true;
            let accept = b64(&Sha1::digest(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes()));
            let mut out = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )
            .into_bytes();
            let token = path.split("token=").nth(1).map(|t| t.split('&').next().unwrap_or("").to_string());
            let tv = self.tv.clone();
            let mut s = tv.0.lock().unwrap();
            if let Some(t) = token.filter(|t| s.tokens.contains(t)) {
                out.extend(self.connected(&mut s, Some(t)));
                return Some(out);
            }
            s.prompts_shown += 1;
            match s.prompt {
                Prompt::Accept => out.extend(self.connected(&mut s, None)),
                Prompt::Deny => {
                    out.extend(frame(r#"{"event":"ms.channel.unauthorized"}"#));
                    self.closed = true;
                }
                Prompt::Pending => self.waiting = true,
            }
            return Some(out);
        }
        let mut out = vec![];
        for (op, payload) in self.client_frames() {
            if op == 0x8 {
                self.closed = true;
                break;
            }
            if op != 0x1 || !self.authed {
                continue;
            }
            let Ok(m) = serde_json::from_slice::<Value>(&payload) else {
                continue;
            };
            let mut s = self.tv.0.lock().unwrap();
            match (m["method"].as_str(), m.pointer("/params/event").and_then(Value::as_str)) {
                (Some("ms.remote.control"), _) => {
                    let key = m.pointer("/params/DataOfCmd").and_then(Value::as_str).unwrap_or("").to_string();
                    if key == "KEY_POWER" {
                        s.power = if s.power == "on" { "standby".into() } else { "on".into() };
                    }
                    s.keys.push(key);
                }
                (Some("ms.channel.emit"), Some("ed.installedApp.get")) => {
                    // Long enough to need a 16-bit extended payload length.
                    let apps = json!({ "event": "ed.installedApp.get", "from": "host", "data": { "data": [
                        { "appId": "3201907018807", "app_type": 2, "name": "Netflix", "icon": "/opt/share/webappservice/apps_icon/FirstScreen/3201907018807/250x250.png" },
                        { "appId": "111299001912", "app_type": 2, "name": "YouTube", "icon": "/opt/share/webappservice/apps_icon/FirstScreen/111299001912/250x250.png" },
                        { "appId": "3201910019365", "app_type": 2, "name": "Prime Video", "icon": "/opt/share/webappservice/apps_icon/FirstScreen/3201910019365/250x250.png" }
                    ] } });
                    out.extend(frame(&apps.to_string()));
                }
                (Some("ms.channel.emit"), Some("ed.apps.launch")) => {
                    let id = m.pointer("/params/data/appId").and_then(Value::as_str).unwrap_or("").to_string();
                    s.launched.push(id);
                }
                _ => {}
            }
        }
        Some(out)
    }
}
