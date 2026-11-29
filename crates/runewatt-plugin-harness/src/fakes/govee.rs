//! Simulated Govee lights: the LAN API, JSON over UDP. They hear `scan` on port 4001 and
//! commands on 4003, and always answer to port 4002, whoever asked. Register each with
//! [`Light::register`].

use runewatt_lan::FakeNet;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const SCAN_PORT: u16 = 4001;
pub const LISTEN_PORT: u16 = 4002;
pub const COMMAND_PORT: u16 = 4003;

#[derive(Debug, Clone)]
pub struct State {
    pub ip: String,
    pub device: String,
    pub sku: String,
    pub on: bool,
    pub brightness: u32,
    pub rgb: [u32; 3],
    pub kelvin: u32,
    /// LAN control switched off, or off the network: answers nothing.
    pub offline: bool,
    /// Every message it got, in order.
    pub requests: Vec<Value>,
}

#[derive(Clone)]
pub struct Light(pub Arc<Mutex<State>>);

impl Light {
    /// An LED strip, on in red at full brightness.
    pub fn strip(ip: &str, device: &str) -> Self {
        Light(Arc::new(Mutex::new(State {
            ip: ip.into(),
            device: device.into(),
            sku: "H6159".into(),
            on: true,
            brightness: 100,
            rgb: [255, 0, 0],
            kelvin: 0,
            offline: false,
            requests: vec![],
        })))
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set_offline(&self, offline: bool) {
        self.0.lock().unwrap().offline = offline;
    }
    /// The commands it got (not scans or status requests), in order.
    pub fn commands(&self) -> Vec<Value> {
        let s = self.state();
        s.requests.iter().filter(|r| !matches!(r["msg"]["cmd"].as_str(), Some("scan" | "devStatus"))).cloned().collect()
    }

    /// Put it on `net` at its address, on both ports it listens on.
    pub fn register(&self, net: FakeNet) -> FakeNet {
        let ip = self.state().ip;
        let (a, b) = (self.clone(), self.clone());
        net.udp_replying_to(&ip, SCAN_PORT, LISTEN_PORT, move |d: &[u8]| a.answer(d, SCAN_PORT)).udp_replying_to(
            &ip,
            COMMAND_PORT,
            LISTEN_PORT,
            move |d: &[u8]| b.answer(d, COMMAND_PORT),
        )
    }

    fn answer(&self, d: &[u8], port: u16) -> Vec<Vec<u8>> {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return vec![];
        }
        let Ok(req) = serde_json::from_slice::<Value>(d) else { return vec![] };
        s.requests.push(req.clone());
        let data = &req["msg"]["data"];
        let reply = match (port, req["msg"]["cmd"].as_str().unwrap_or("")) {
            (SCAN_PORT, "scan") => json!({ "cmd": "scan", "data": {
                "ip": s.ip, "device": s.device, "sku": s.sku,
                "bleVersionHard": "3.01.01", "bleVersionSoft": "1.03.01",
                "wifiVersionHard": "1.00.10", "wifiVersionSoft": "1.02.03",
            }}),
            (COMMAND_PORT, "devStatus") => json!({ "cmd": "devStatus", "data": {
                "onOff": u8::from(s.on), "brightness": s.brightness,
                "color": { "r": s.rgb[0], "g": s.rgb[1], "b": s.rgb[2] }, "colorTemInKelvin": s.kelvin,
            }}),
            (COMMAND_PORT, "turn") => {
                s.on = data["value"] == 1;
                return vec![];
            }
            (COMMAND_PORT, "brightness") => {
                s.brightness = data["value"].as_u64().unwrap_or(0).clamp(1, 100) as u32;
                return vec![];
            }
            (COMMAND_PORT, "colorwc") => {
                let c = &data["color"];
                let n = |v: &Value| v.as_u64().unwrap_or(0) as u32;
                s.kelvin = n(&data["colorTemInKelvin"]);
                if s.kelvin == 0 {
                    s.rgb = [n(&c["r"]), n(&c["g"]), n(&c["b"])];
                }
                return vec![];
            }
            _ => return vec![],
        };
        vec![json!({ "msg": reply }).to_string().into_bytes()]
    }
}
