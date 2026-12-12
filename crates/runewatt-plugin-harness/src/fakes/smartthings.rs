//! Simulated SmartThings API: OAuth (code + rotating refresh tokens), paged
//! device list, status and commands.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const CLIENT_ID: &str = "st-client";
pub const CLIENT_SECRET: &str = "st-secret";
pub const CODE: &str = "Ab12Cd";
pub const REDIRECT: &str = "https://runewatt.example/smartthings";

pub struct State {
    pub access: String,
    pub refresh: String,
    pub token_gen: u32,
    pub refreshes: u32,
    pub devices: Vec<Value>,
    /// deviceId -> status JSON ("components" object)
    pub status: std::collections::BTreeMap<String, Value>,
    pub commands: Vec<(String, Value)>,
    pub health: std::collections::BTreeMap<String, String>,
    pub status_errors: std::collections::BTreeMap<String, u16>,
    pub requests: Vec<String>,
    pub revoke_refresh: bool,
    pub next_page: Option<String>,
    pub failed_inventory_page: Option<u8>,
    pub token_error: Option<u16>,
    pub incomplete_tokens: bool,
    pub token_error_text: bool,
}

#[derive(Clone)]
pub struct Cloud(pub Arc<Mutex<State>>);

impl Default for Cloud {
    fn default() -> Self {
        Self::new()
    }
}

fn caps(list: &[&str]) -> Value {
    json!([{ "id": "main", "capabilities": list.iter().map(|c| json!({ "id": c, "version": 1 })).collect::<Vec<_>>() }])
}

fn attr(v: Value) -> Value {
    json!({ "value": v })
}

impl Cloud {
    pub fn new() -> Self {
        let devices = vec![
            json!({ "deviceId": "washer-1", "label": "Washer", "manufacturerName": "Samsung Electronics", "components": caps(&["switch", "washerOperatingState", "powerMeter", "energyMeter"]) }),
            json!({ "deviceId": "tv-1", "label": "Bedroom TV", "manufacturerName": "Samsung Electronics", "ocf": { "deviceType": "oic.d.tv" }, "components": caps(&["switch", "audioVolume", "audioMute", "mediaInputSource", "tvChannel"]) }),
            json!({ "deviceId": "dimmer-1", "label": "Hall Dimmer", "manufacturerName": "SmartThings", "components": caps(&["switch", "switchLevel"]) }),
            json!({ "deviceId": "contact-1", "label": "Back Door", "manufacturerName": "SmartThings", "components": caps(&["contactSensor", "battery", "temperatureMeasurement"]) }),
            json!({ "deviceId": "lock-1", "label": "Front Door Lock", "manufacturerName": "Yale", "components": caps(&["lock", "battery"]) }),
            json!({ "deviceId": "ecobee-1", "label": "Upstairs Thermostat", "manufacturerName": "ecobee", "components": caps(&["thermostatMode", "thermostatHeatingSetpoint", "thermostatCoolingSetpoint", "thermostatOperatingState", "temperatureMeasurement", "relativeHumidityMeasurement"]) }),
            json!({ "deviceId": "weird-1", "label": "Mystery Hub", "components": caps(&["healthCheck"]) }),
        ];
        let mut status = std::collections::BTreeMap::new();
        status.insert("washer-1".into(), json!({ "main": {
            "switch": { "switch": attr(json!("on")) },
            "washerOperatingState": { "machineState": attr(json!("run")), "washerJobState": attr(json!("rinse")), "completionTime": attr(json!("2026-11-25T21:10:00Z")) },
            "powerMeter": { "power": { "value": 410, "unit": "W" } }, "energyMeter": { "energy": { "value": 12.3, "unit": "kWh" } } } }));
        status.insert("tv-1".into(), json!({ "main": {
            "switch": { "switch": attr(json!("on")) }, "audioVolume": { "volume": { "value": 14, "unit": "%" } }, "audioMute": { "mute": attr(json!("unmuted")) },
            "mediaInputSource": { "inputSource": attr(json!("HDMI1")), "supportedInputSources": attr(json!(["digitalTv", "HDMI1", "HDMI2"])) } } }));
        status.insert(
            "dimmer-1".into(),
            json!({ "main": { "switch": { "switch": attr(json!("off")) }, "switchLevel": { "level": { "value": 60, "unit": "%" } } } }),
        );
        status.insert("contact-1".into(), json!({ "main": { "contactSensor": { "contact": attr(json!("closed")) }, "battery": { "battery": { "value": 88, "unit": "%" } }, "temperatureMeasurement": { "temperature": { "value": 64, "unit": "F" } } } }));
        status.insert(
            "lock-1".into(),
            json!({ "main": { "lock": { "lock": attr(json!("locked")) }, "battery": { "battery": { "value": 71, "unit": "%" } } } }),
        );
        status.insert("ecobee-1".into(), json!({ "main": {
            "thermostatMode": { "thermostatMode": attr(json!("auto")) }, "thermostatHeatingSetpoint": { "heatingSetpoint": { "value": 68, "unit": "F" } },
            "thermostatCoolingSetpoint": { "coolingSetpoint": { "value": 75, "unit": "F" } }, "thermostatOperatingState": { "thermostatOperatingState": attr(json!("idle")) },
            "temperatureMeasurement": { "temperature": { "value": 70.5, "unit": "F" } }, "relativeHumidityMeasurement": { "humidity": { "value": 38, "unit": "%" } } } }));
        status.insert("weird-1".into(), json!({ "main": {} }));
        Cloud(Arc::new(Mutex::new(State {
            access: String::new(),
            refresh: String::new(),
            token_gen: 0,
            refreshes: 0,
            devices,
            status,
            commands: vec![],
            health: Default::default(),
            status_errors: Default::default(),
            requests: vec![],
            revoke_refresh: false,
            next_page: None,
            failed_inventory_page: None,
            token_error: None,
            incomplete_tokens: false,
            token_error_text: false,
        })))
    }
    pub fn expire(&self) {
        self.0.lock().unwrap().access = "expired".into();
    }
    pub fn get(&self, id: &str, cap: &str, a: &str) -> Value {
        self.0.lock().unwrap().status[id]["main"][cap][a]["value"].clone()
    }
}

fn set(st: &mut State, id: &str, cap: &str, a: &str, v: Value) {
    let s = st.status.get_mut(id).unwrap();
    s["main"][cap][a]["value"] = v;
}

impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.path.clone());
        if r.path == "/oauth/token" && r.method == "POST" {
            if let Some(status) = s.token_error {
                let mut response = if s.token_error_text {
                    Resp::text(status, if status == 401 { "" } else { "never-print-this-token" })
                } else {
                    Resp::json(
                        status,
                        &json!({"error":"private-token-error", "client_secret":CLIENT_SECRET, "refresh_token":"never-print-this-token"}),
                    )
                };
                response.headers.push(("Retry-After".into(), "90".into()));
                return response;
            }
            let want = format!("Basic {}", b64(&format!("{CLIENT_ID}:{CLIENT_SECRET}")));
            if r.header("authorization") != Some(want.as_str()) || r.form("client_id").as_deref() != Some(CLIENT_ID) {
                return Resp::json(401, &json!({ "error": "invalid_client" }));
            }
            let ok = match r.form("grant_type").as_deref() {
                Some("authorization_code") => {
                    r.form("code").as_deref() == Some(CODE) && r.form("redirect_uri").as_deref() == Some(REDIRECT)
                }
                Some("refresh_token") => {
                    let ok = !s.revoke_refresh
                        && !s.refresh.is_empty()
                        && r.form("refresh_token").as_deref() == Some(s.refresh.as_str());
                    if ok {
                        s.refreshes += 1;
                    }
                    ok
                }
                _ => false,
            };
            if !ok {
                return Resp::json(400, &json!({ "error": "invalid_grant", "private":"never-print-this-token" }));
            }
            s.token_gen += 1;
            s.access = format!("at-{}", s.token_gen);
            s.refresh = format!("rt-{}", s.token_gen);
            if s.incomplete_tokens {
                return Resp::json(200, &json!({"access_token":s.access,"expires_in":86399}));
            }
            return Resp::json(
                200,
                &json!({ "access_token": s.access, "refresh_token": s.refresh, "token_type": "bearer", "expires_in": 86399, "scope": "r:devices:* x:devices:*", "installed_app_id":"fixture-installation" }),
            );
        }
        if r.header("authorization") != Some(&format!("Bearer {}", s.access)) || s.access == "expired" {
            return Resp::json(401, &json!({ "error": { "code": "UnauthorizedError" } }));
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/v1/devices") => {
                // Two pages, to exercise _links.next.
                let page2 = r.q("page") == Some("2");
                if s.failed_inventory_page == Some(if page2 { 2 } else { 1 }) {
                    return Resp::json(503, &json!({"error":"inventory unavailable"}));
                }
                let items: Vec<Value> = if page2 {
                    s.devices[s.devices.len().min(4)..].to_vec()
                } else {
                    s.devices[..s.devices.len().min(4)].to_vec()
                };
                let mut body = json!({ "items": items, "_links": {} });
                if !page2 {
                    body["_links"]["next"] = json!({ "href": s.next_page.as_deref().unwrap_or("https://api.smartthings.com/v1/devices?page=2") });
                }
                Resp::json(200, &body)
            }
            ("GET", p) if p.starts_with("/v1/devices/") && p.ends_with("/health") => {
                let id = p.trim_start_matches("/v1/devices/").trim_end_matches("/health");
                Resp::json(
                    200,
                    &json!({"deviceId":id,"state":s.health.get(id).map(String::as_str).unwrap_or("ONLINE")}),
                )
            }
            ("GET", p) if p.starts_with("/v1/devices/") && p.ends_with("/status") => {
                let id = p.trim_start_matches("/v1/devices/").trim_end_matches("/status");
                if let Some(code) = s.status_errors.get(id) {
                    return Resp::json(*code, &json!({"error":"fixture failure"}));
                }
                match s.status.get(id) {
                    Some(st) => Resp::json(200, &json!({ "components": st })),
                    None => Resp::json(404, &json!({})),
                }
            }
            ("POST", p) if p.starts_with("/v1/devices/") && p.ends_with("/commands") => {
                let id = p.trim_start_matches("/v1/devices/").trim_end_matches("/commands").to_string();
                let body = r.json();
                let mut results = vec![];
                for c in body["commands"].as_array().cloned().unwrap_or_default() {
                    s.commands.push((id.clone(), c.clone()));
                    let (cap, cmd, args) = (
                        c["capability"].as_str().unwrap_or(""),
                        c["command"].as_str().unwrap_or(""),
                        c["arguments"].clone(),
                    );
                    let ok = match (cap, cmd) {
                        ("switch", "on" | "off") => {
                            set(&mut s, &id, "switch", "switch", json!(cmd));
                            true
                        }
                        ("switchLevel", "setLevel") => {
                            set(&mut s, &id, "switchLevel", "level", args[0].clone());
                            true
                        }
                        ("audioVolume", "setVolume") => {
                            set(&mut s, &id, "audioVolume", "volume", args[0].clone());
                            true
                        }
                        ("audioVolume", "volumeUp" | "volumeDown") => true,
                        ("audioMute", "mute" | "unmute") => {
                            set(
                                &mut s,
                                &id,
                                "audioMute",
                                "mute",
                                json!(if cmd == "mute" { "muted" } else { "unmuted" }),
                            );
                            true
                        }
                        ("mediaInputSource", "setInputSource") => {
                            set(&mut s, &id, "mediaInputSource", "inputSource", args[0].clone());
                            true
                        }
                        ("lock", "lock" | "unlock") => {
                            set(&mut s, &id, "lock", "lock", json!(if cmd == "lock" { "locked" } else { "unlocked" }));
                            true
                        }
                        ("thermostatMode", "setThermostatMode") => {
                            set(&mut s, &id, "thermostatMode", "thermostatMode", args[0].clone());
                            true
                        }
                        ("thermostatHeatingSetpoint", "setHeatingSetpoint") => {
                            set(&mut s, &id, "thermostatHeatingSetpoint", "heatingSetpoint", args[0].clone());
                            true
                        }
                        ("thermostatCoolingSetpoint", "setCoolingSetpoint") => {
                            set(&mut s, &id, "thermostatCoolingSetpoint", "coolingSetpoint", args[0].clone());
                            true
                        }
                        _ => false,
                    };
                    results.push(json!({ "id": format!("cmd-{}", s.commands.len()), "status": if ok { "ACCEPTED" } else { "FAILED" } }));
                }
                Resp::json(200, &json!({ "results": results }))
            }
            _ => Resp::json(404, &json!({})),
        }
    }
}

fn b64(s: &str) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let d = s.as_bytes();
    let mut out = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}
