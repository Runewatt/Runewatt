//! Simulated WiZ bulbs: JSON over UDP port 38899 (`registration`, `getSystemConfig`,
//! `getPilot`, `setPilot`). Register each with `FakeNet::udp(ip, wiz::PORT, bulb.device())`.

use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 38899;

#[derive(Debug, Clone)]
pub struct State {
    pub mac: String,
    pub module: String,
    /// What `getPilot` reports: state, dimming, and temp or r/g/b.
    pub pilot: Map<String, Value>,
    /// Off the network: answers nothing.
    pub offline: bool,
    /// Every request it got, in order.
    pub requests: Vec<Value>,
}

#[derive(Clone)]
pub struct Bulb(pub Arc<Mutex<State>>);

impl Bulb {
    pub fn new(mac: &str, module: &str, pilot: Value) -> Self {
        let Value::Object(pilot) = pilot else { panic!("pilot must be an object") };
        Bulb(Arc::new(Mutex::new(State {
            mac: mac.into(),
            module: module.into(),
            pilot,
            offline: false,
            requests: vec![],
        })))
    }
    /// A color bulb, on in white at 2700 K, half brightness.
    pub fn rgb(mac: &str) -> Self {
        Self::new(mac, "ESP01_SHRGB_03", json!({ "state": true, "dimming": 50, "temp": 2700 }))
    }
    /// A tunable-white bulb, off.
    pub fn tunable(mac: &str) -> Self {
        Self::new(mac, "ESP56_SHTW3_01", json!({ "state": false, "dimming": 100, "temp": 4000 }))
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set_offline(&self, offline: bool) {
        self.0.lock().unwrap().offline = offline;
    }
    /// The last `setPilot` params it got.
    pub fn last_set(&self) -> Option<Value> {
        self.state().requests.iter().rev().find(|r| r["method"] == "setPilot").map(|r| r["params"].clone())
    }

    /// The responder for `FakeNet::udp`.
    pub fn device(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        move |d: &[u8]| me.answer(d).map(|v| v.to_string().into_bytes()).into_iter().collect()
    }

    fn answer(&self, d: &[u8]) -> Option<Value> {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return None;
        }
        let req: Value = serde_json::from_slice(d).ok()?;
        s.requests.push(req.clone());
        let method = req["method"].as_str()?.to_string();
        let result = match method.as_str() {
            "registration" => json!({ "mac": s.mac, "success": true }),
            "getSystemConfig" => json!({
                "mac": s.mac, "homeId": 1234, "roomId": 5678, "moduleName": s.module,
                "fwVersion": "1.26.1", "groupId": 0, "drvConf": [20, 2], "ewf": [255, 0, 255, 255, 0, 0, 0],
            }),
            "getPilot" => {
                let mut p = s.pilot.clone();
                p.insert("mac".into(), json!(s.mac));
                p.insert("rssi".into(), json!(-55));
                p.insert("src".into(), json!(""));
                Value::Object(p)
            }
            "setPilot" => {
                let params = req["params"].as_object().cloned().unwrap_or_default();
                if params.contains_key("temp") {
                    for k in ["r", "g", "b"] {
                        s.pilot.remove(k);
                    }
                }
                if params.contains_key("r") {
                    s.pilot.remove("temp");
                }
                for (k, v) in params {
                    s.pilot.insert(k, v);
                }
                json!({ "success": true })
            }
            _ => return Some(json!({ "method": method, "error": { "code": -32601, "message": "Method not found" } })),
        };
        Some(json!({ "method": method, "env": "pro", "result": result }))
    }
}
