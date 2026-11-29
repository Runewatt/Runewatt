//! Simulated Yeelight bulbs: answers `M-SEARCH` (`ST: wifi_bulb`) on UDP port 1982, and JSON
//! lines over TCP port 55443 (`get_prop`, `set_power`, `toggle`, `set_bright`, `set_ct_abx`,
//! `set_rgb`), with a `props` notification after each change. Register each with
//! [`Bulb::register`].

use runewatt_lan::{FakeNet, FakeTcpSession};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const SEARCH_PORT: u16 = 1982;
pub const PORT: u16 = 55443;

#[derive(Debug, Clone)]
pub struct State {
    pub ip: String,
    pub id: String,
    pub model: String,
    pub support: String,
    pub on: bool,
    pub bright: u32,
    pub ct: u32,
    pub rgb: u32,
    pub color_mode: u32,
    pub name: String,
    /// LAN control switched off, or off the network: answers nothing, hangs up.
    pub offline: bool,
    /// Every request it got over TCP, in order.
    pub requests: Vec<Value>,
    pub connections: u32,
}

#[derive(Clone)]
pub struct Bulb(pub Arc<Mutex<State>>);

const COLOR_SUPPORT: &str = "get_prop set_default set_power toggle set_bright start_cf stop_cf set_scene cron_add cron_get cron_del set_ct_abx set_rgb set_hsv set_adjust set_music set_name";
const WHITE_SUPPORT: &str = "get_prop set_default set_power toggle set_bright start_cf stop_cf set_scene cron_add cron_get cron_del set_ct_abx set_name";

impl Bulb {
    fn new(ip: &str, id: &str, model: &str, support: &str, on: bool, color_mode: u32) -> Self {
        Bulb(Arc::new(Mutex::new(State {
            ip: ip.into(),
            id: id.into(),
            model: model.into(),
            support: support.into(),
            on,
            bright: 80,
            ct: 4000,
            rgb: 0xff0000,
            color_mode,
            name: String::new(),
            offline: false,
            requests: vec![],
            connections: 0,
        })))
    }
    /// A color bulb, on in red at 80%.
    pub fn color(ip: &str, id: &str) -> Self {
        Self::new(ip, id, "color", COLOR_SUPPORT, true, 1)
    }
    /// A color-temperature bulb, off.
    pub fn white(ip: &str, id: &str) -> Self {
        Self::new(ip, id, "ct_bulb", WHITE_SUPPORT, false, 2)
    }
    pub fn named(self, name: &str) -> Self {
        self.0.lock().unwrap().name = name.into();
        self
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    /// The methods it was asked to run over TCP, in order, with their params.
    pub fn calls(&self) -> Vec<(String, Value)> {
        let s = self.state();
        s.requests.iter().map(|r| (r["method"].as_str().unwrap_or("").to_string(), r["params"].clone())).collect()
    }

    /// Put it on `net`: search answers on UDP 1982, control on TCP 55443.
    pub fn register(&self, net: FakeNet) -> FakeNet {
        let ip = self.state().ip;
        let (a, b) = (self.clone(), self.clone());
        net.udp(&ip, SEARCH_PORT, move |d: &[u8]| a.search(d)).tcp(&ip, PORT, move || {
            b.0.lock().unwrap().connections += 1;
            Box::new(Session { bulb: b.clone(), buf: vec![] })
        })
    }

    fn search(&self, d: &[u8]) -> Vec<Vec<u8>> {
        let s = self.0.lock().unwrap();
        let req = String::from_utf8_lossy(d);
        if s.offline || !req.starts_with("M-SEARCH") || !req.contains("wifi_bulb") {
            return vec![];
        }
        let answer = format!(
            "HTTP/1.1 200 OK\r\nCache-Control: max-age=3600\r\nDate: \r\nExt: \r\nLocation: yeelight://{}:{PORT}\r\n\
             Server: POSIX UPnP/1.0 YGLC/1\r\nid: {}\r\nmodel: {}\r\nfw_ver: 18\r\nsupport: {}\r\npower: {}\r\n\
             bright: {}\r\ncolor_mode: {}\r\nct: {}\r\nrgb: {}\r\nhue: 0\r\nsat: 0\r\nname: {}\r\n",
            s.ip,
            s.id,
            s.model,
            s.support,
            if s.on { "on" } else { "off" },
            s.bright,
            s.color_mode,
            s.ct,
            s.rgb,
            s.name
        );
        vec![answer.into_bytes()]
    }
}

struct Session {
    bulb: Bulb,
    buf: Vec<u8>,
}

impl Session {
    /// One request's reply lines.
    fn handle(&self, req: Value) -> String {
        let mut s = self.bulb.0.lock().unwrap();
        s.requests.push(req.clone());
        let id = req["id"].clone();
        let p = &req["params"];
        let method = req["method"].as_str().unwrap_or("");
        let supported = s.support.split_whitespace().any(|m| m == method);
        if !supported {
            return format!("{}\r\n", json!({ "id": id, "error": { "code": -1, "message": "method not supported" } }));
        }
        let n = |v: &Value| v.as_u64().unwrap_or(0) as u32;
        let mut changed = json!({});
        match method {
            "get_prop" => {
                let vals: Vec<String> = p
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|k| match k.as_str().unwrap_or("") {
                        "power" => (if s.on { "on" } else { "off" }).to_string(),
                        "bright" => s.bright.to_string(),
                        "ct" => s.ct.to_string(),
                        "rgb" => s.rgb.to_string(),
                        "color_mode" => s.color_mode.to_string(),
                        "name" => s.name.clone(),
                        _ => String::new(),
                    })
                    .collect();
                return format!("{}\r\n", json!({ "id": id, "result": vals }));
            }
            "set_power" | "toggle" => {
                s.on = if method == "toggle" { !s.on } else { p[0] == "on" };
                changed["power"] = json!(if s.on { "on" } else { "off" });
            }
            // Changes while off are refused, as real bulbs do.
            _ if !s.on => {
                return format!(
                    "{}\r\n",
                    json!({ "id": id, "error": { "code": -1, "message": "client quota exceeded" } })
                );
            }
            "set_bright" => {
                s.bright = n(&p[0]).clamp(1, 100);
                changed["bright"] = json!(s.bright);
            }
            "set_ct_abx" => {
                s.ct = n(&p[0]);
                s.color_mode = 2;
                changed["ct"] = json!(s.ct);
                changed["color_mode"] = json!(2);
            }
            "set_rgb" => {
                s.rgb = n(&p[0]) & 0xff_ffff;
                s.color_mode = 1;
                changed["rgb"] = json!(s.rgb);
                changed["color_mode"] = json!(1);
            }
            _ => {}
        }
        format!("{}\r\n{}\r\n", json!({ "id": id, "result": ["ok"] }), json!({ "method": "props", "params": changed }))
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.bulb.state().offline {
            return None;
        }
        self.buf.extend_from_slice(data);
        let mut out = String::new();
        while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            if let Ok(req) = serde_json::from_slice::<Value>(&line) {
                out += &self.handle(req);
            }
        }
        Some(out.into_bytes())
    }
    fn is_closed(&self) -> bool {
        self.bulb.state().offline
    }
}
