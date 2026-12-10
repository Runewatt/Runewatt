//! A simulated Bond Bridge: `/v2/sys/version` (open), `/v2/token` (handed out while
//! unlocked), and with a `BOND-Token`: `/v2/bridge`, `/v2/devices`, each device, its
//! properties and state, `PUT …/actions/{Action}` and `PATCH …/state`. It holds a ceiling fan
//! with a light, a shade and a fireplace, and keeps every action it was sent.

use runewatt_lan::{FakeHttp, MdnsService, Req, Resp};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub struct Device {
    pub name: String,
    pub kind: String,
    pub location: String,
    pub actions: Vec<String>,
    pub max_speed: Option<u32>,
    pub state: Value,
}

pub struct State {
    pub bond_id: String,
    pub name: String,
    pub token: String,
    /// Handing out the token from `/v2/token`, as just after power-on.
    pub unlocked: bool,
    pub devices: BTreeMap<String, Device>,
    /// (device id, action, argument).
    pub sent: Vec<(String, String, Value)>,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Bond(pub Arc<Mutex<State>>);

fn strings(a: &[&str]) -> Vec<String> {
    a.iter().map(ToString::to_string).collect()
}

impl Bond {
    pub fn new() -> Self {
        let mut devices = BTreeMap::new();
        devices.insert(
            "aa11".into(),
            Device {
                name: "Bedroom fan".into(),
                kind: "CF".into(),
                location: "Bedroom".into(),
                actions: strings(&[
                    "TurnOn",
                    "TurnOff",
                    "SetSpeed",
                    "IncreaseSpeed",
                    "DecreaseSpeed",
                    "SetDirection",
                    "ToggleDirection",
                    "TurnLightOn",
                    "TurnLightOff",
                    "SetBrightness",
                    "StartDimmer",
                    "Stop",
                ]),
                max_speed: Some(6),
                state: json!({ "power": 1, "speed": 2, "direction": 1, "light": 0, "brightness": 60 }),
            },
        );
        devices.insert(
            "bb22".into(),
            Device {
                name: "Patio shade".into(),
                kind: "MS".into(),
                location: "Patio".into(),
                actions: strings(&["Open", "Close", "Hold", "SetPosition", "Preset"]),
                max_speed: None,
                state: json!({ "open": 0, "position": 100 }),
            },
        );
        devices.insert(
            "cc33".into(),
            Device {
                name: "Den fireplace".into(),
                kind: "FP".into(),
                location: String::new(),
                actions: strings(&["TurnOn", "TurnOff", "SetFlame"]),
                max_speed: None,
                state: json!({ "power": 0, "flame": 40 }),
            },
        );
        Bond(Arc::new(Mutex::new(State {
            bond_id: "ZZBL12345".into(),
            name: "Upstairs".into(),
            token: "f00dfeed".into(),
            unlocked: false,
            devices,
            sent: vec![],
            offline: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn mdns(&self, ip: &str) -> MdnsService {
        let s = self.state();
        MdnsService {
            instance_name: s.bond_id.clone(),
            service_type: "_bond._tcp.local.".into(),
            hostname: format!("{}.local.", s.bond_id),
            addresses: vec![ip.into()],
            port: 80,
            txt: vec![],
        }
    }
}

impl Default for Bond {
    fn default() -> Self {
        Self::new()
    }
}

/// What an action does to a device's state.
fn apply(st: &mut Value, action: &str, arg: &Value) {
    match action {
        "TurnOn" => st["power"] = json!(1),
        "TurnOff" => st["power"] = json!(0),
        "SetSpeed" => {
            st["power"] = json!(1);
            st["speed"] = arg.clone();
        }
        "SetDirection" => st["direction"] = arg.clone(),
        "TurnLightOn" => st["light"] = json!(1),
        "TurnLightOff" => st["light"] = json!(0),
        "SetBrightness" => {
            st["light"] = json!(1);
            st["brightness"] = arg.clone();
        }
        "Open" => {
            st["open"] = json!(1);
            st["position"] = json!(0);
        }
        "Close" => {
            st["open"] = json!(0);
            st["position"] = json!(100);
        }
        "SetPosition" => {
            st["position"] = arg.clone();
            st["open"] = json!(if arg.as_u64() == Some(100) { 0 } else { 1 });
        }
        "SetFlame" => {
            st["power"] = json!(1);
            st["flame"] = arg.clone();
        }
        _ => {}
    }
}

impl FakeHttp for Bond {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        let path = r.path.as_str();
        match (r.method.as_str(), path) {
            ("GET", "/v2/sys/version") => {
                return Resp::json(
                    200,
                    &json!({ "target": "zermatt", "fw_ver": "v3.10.18", "bondid": s.bond_id, "model": "BD-1000",
                        "make": "Olibra", "api": 2 }),
                );
            }
            ("GET", "/v2/token") => {
                return Resp::json(
                    200,
                    &if s.unlocked { json!({ "locked": 0, "token": s.token }) } else { json!({ "locked": 1 }) },
                );
            }
            _ => {}
        }
        if r.header("BOND-Token") != Some(s.token.as_str()) {
            return Resp::text(401, "{\"_error_id\":1,\"_error_msg\":\"You need authentication credentials\"}");
        }
        let parts: Vec<&str> = path.trim_start_matches("/v2/").split('/').collect();
        match (r.method.as_str(), parts.as_slice()) {
            ("GET", ["bridge"]) => Resp::json(200, &json!({ "name": s.name, "location": "", "bluelight": 127 })),
            ("GET", ["devices"]) => {
                let mut o = serde_json::Map::new();
                o.insert("_".into(), json!("7fc1e84b"));
                for id in s.devices.keys() {
                    o.insert(id.clone(), json!({ "_": "9a1b" }));
                }
                Resp::json(200, &Value::Object(o))
            }
            ("GET", ["devices", id]) => match s.devices.get(*id) {
                Some(d) => Resp::json(
                    200,
                    &json!({ "name": d.name, "type": d.kind, "location": d.location, "template": "A1",
                        "actions": d.actions, "_": "ab12" }),
                ),
                None => Resp::not_found(),
            },
            ("GET", ["devices", id, "properties"]) => match s.devices.get(*id) {
                Some(d) => Resp::json(200, &d.max_speed.map_or(json!({}), |m| json!({ "max_speed": m }))),
                None => Resp::not_found(),
            },
            ("GET", ["devices", id, "state"]) => match s.devices.get(*id) {
                Some(d) => Resp::json(200, &d.state),
                None => Resp::not_found(),
            },
            ("PATCH", ["devices", id, "state"]) => {
                let body = r.json();
                let Some(d) = s.devices.get_mut(*id) else { return Resp::not_found() };
                if let Some(o) = body.as_object() {
                    for (k, v) in o {
                        d.state[k] = v.clone();
                    }
                }
                Resp::json(200, &json!({}))
            }
            ("PUT", ["devices", id, "actions", action]) => {
                let arg = r.json()["argument"].clone();
                let (id, action) = (id.to_string(), action.to_string());
                let Some(d) = s.devices.get_mut(&id) else { return Resp::not_found() };
                if !d.actions.contains(&action) {
                    return Resp::text(400, "unknown action");
                }
                apply(&mut d.state, &action, &arg);
                s.sent.push((id, action, arg));
                Resp::text(204, "")
            }
            _ => Resp::not_found(),
        }
    }
}
