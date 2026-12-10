//! A simulated Unfolded Circle Remote 3 and its dock, over the remote's REST API: the public
//! version, the battery, activities and the entity command that starts and stops them, and the
//! IR emitters with their `send`. Everything but `/api/pub/*` needs the PIN (basic auth as
//! `web-configurator`) or the API key (bearer).

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const PIN: &str = "4321";
pub const API_KEY: &str = "uc-key-0123456789";

pub struct Activity {
    pub entity_id: String,
    pub name: String,
    pub on: bool,
}

pub struct State {
    pub battery: u64,
    pub charging: bool,
    pub docked: bool,
    pub activities: Vec<Activity>,
    /// Bodies of IR sends, with the emitter they went to.
    pub ir: Vec<(String, Value)>,
    pub commands: Vec<(String, String)>,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Remote(pub Arc<Mutex<State>>);

impl Remote {
    pub fn new() -> Self {
        Remote(Arc::new(Mutex::new(State {
            battery: 76,
            charging: false,
            docked: false,
            activities: vec![
                Activity { entity_id: "uc.main.watch_tv".into(), name: "Watch TV".into(), on: false },
                Activity { entity_id: "uc.main.play_games".into(), name: "Play games".into(), on: true },
            ],
            ir: vec![],
            commands: vec![],
            offline: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

impl Default for Remote {
    fn default() -> Self {
        Self::new()
    }
}

fn signed_in(r: &Req) -> bool {
    let auth = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("authorization")).map(|(_, v)| v.as_str());
    // base64("web-configurator:4321")
    auth == Some("Basic d2ViLWNvbmZpZ3VyYXRvcjo0MzIx") || auth == Some(&format!("Bearer {API_KEY}"))
}

impl FakeHttp for Remote {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if r.path == "/api/pub/version" {
            return Resp::json(
                200,
                &json!({ "model": "UCR3", "device_name": "Remote 3", "hostname": "Remote3-ab12", "address": "aa:bb:cc:dd:ee:ff",
                    "api": "0.61.0", "core": "0.60.4", "ui": "0.55.1", "os": "2.1.0", "integrations": {} }),
            );
        }
        if !signed_in(r) {
            return Resp::json(401, &json!({ "code": 401, "message": "Unauthorized" }));
        }
        let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        let path = r.path.as_str();
        match (r.method.as_str(), path) {
            ("GET", "/api/system/power/battery") => Resp::json(
                200,
                &json!({ "capacity": s.battery, "status": if s.charging { "CHARGING" } else if s.battery == 100 && s.docked { "FULL" } else { "DISCHARGING" },
                    "power_supply": s.docked }),
            ),
            ("GET", "/api/activities") => Resp::json(
                200,
                &Value::Array(
                    s.activities
                        .iter()
                        .map(|a| {
                            json!({ "entity_id": a.entity_id, "entity_type": "activity", "name": { "en": a.name },
                            "enabled": true, "attributes": { "state": if a.on { "ON" } else { "OFF" } } })
                        })
                        .collect(),
                ),
            ),
            ("GET", "/api/ir/emitters") => Resp::json(
                200,
                &json!([
                    { "device_id": "UCD3-1", "type": "DOCK", "name": "Living room dock", "active": true, "capabilities": { "learning": true },
                      "ports": [ { "port_id": "1", "name": "Top", "mode": "IR_BLASTER", "state": "ACTIVE" },
                                 { "port_id": "2", "name": "Ext 1", "mode": "IR_EMITTER", "state": "ACTIVE" } ] },
                    { "device_id": "UCD3-2", "type": "DOCK", "name": "Old dock", "active": false, "ports": [] }
                ]),
            ),
            ("PUT", p) if p.starts_with("/api/ir/emitters/") && p.ends_with("/send") => {
                let id = p.trim_start_matches("/api/ir/emitters/").trim_end_matches("/send").to_string();
                if id != "UCD3-1" {
                    return Resp::json(404, &json!({ "code": 404, "message": "Emitter not found" }));
                }
                if body["format"] != "PRONTO" && body["format"] != "HEX" {
                    return Resp::json(400, &json!({ "code": 400, "message": "Invalid format" }));
                }
                s.ir.push((id, body));
                Resp::json(200, &json!({ "code": 200, "message": "OK" }))
            }
            ("PUT", p) if p.starts_with("/api/entities/") && p.ends_with("/command") => {
                let id = p.trim_start_matches("/api/entities/").trim_end_matches("/command").to_string();
                let cmd = body["cmd_id"].as_str().unwrap_or_default().to_string();
                let Some(a) = s.activities.iter_mut().find(|a| a.entity_id == id) else {
                    return Resp::json(404, &json!({ "code": 404, "message": "Entity not found" }));
                };
                match cmd.as_str() {
                    "activity.on" | "activity.start" => a.on = true,
                    "activity.off" | "activity.stop" => a.on = false,
                    _ => return Resp::json(400, &json!({ "code": 400, "message": "Unknown command" })),
                }
                s.commands.push((id, cmd));
                Resp::json(200, &json!({ "code": 200, "message": "OK" }))
            }
            _ => Resp::not_found(),
        }
    }
}
