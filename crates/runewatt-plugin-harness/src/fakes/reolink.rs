//! A simulated Reolink camera or NVR's HTTP API (`/cgi-bin/api.cgi`, HTTPS only, like recent
//! firmware): `Login` and `Logout` with a session token, and the batch commands the plugin uses:
//! device info, ports (RTSP starts off), channel status, encoding, the spotlight, IR lights, the
//! siren, `GetEvents` for motion and detection, and `Snap`.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct Cam {
    pub name: String,
    pub online: bool,
    pub motion: bool,
    pub person: bool,
    pub visitor: Option<bool>,
    pub spotlight: Option<(u8, u8)>,
    pub ir: String,
    pub siren: bool,
}

pub struct State {
    pub nvr: bool,
    pub password: String,
    pub cams: Vec<Cam>,
    pub rtsp_enabled: bool,
    /// The firmware has `GetEvents`; otherwise `GetMdState` and `GetAiState`.
    pub events: bool,
    pub offline: bool,
    pub token: Option<String>,
    pub logins: u32,
    pub logouts: u32,
    /// Every command, as `Cmd` or `Cmd:channel`.
    pub commands: Vec<String>,
    /// The last `AudioAlarmPlay`/`SetWhiteLed`/`SetIrLights`/`PtzCtrl` params.
    pub sets: Vec<(String, Value)>,
}

#[derive(Clone)]
pub struct Reolink(pub Arc<Mutex<State>>);

fn cam(name: &str) -> Cam {
    Cam {
        name: name.into(),
        online: true,
        motion: false,
        person: false,
        visitor: None,
        spotlight: None,
        ir: "Auto".into(),
        siren: false,
    }
}

impl Reolink {
    /// A lone floodlight camera (RLC-811A): spotlight, IR lights, siren.
    pub fn camera() -> Self {
        let mut c = cam("Driveway");
        c.spotlight = Some((0, 80));
        c.siren = true;
        Self::with(false, vec![c])
    }

    /// An NVR with a doorbell on channel 1, a camera on 2, and an empty channel 3.
    pub fn nvr() -> Self {
        let mut door = cam("Front door");
        door.visitor = Some(false);
        let mut empty = cam("");
        empty.online = false;
        Self::with(true, vec![door, cam("Garden"), empty])
    }

    fn with(nvr: bool, cams: Vec<Cam>) -> Self {
        Reolink(Arc::new(Mutex::new(State {
            nvr,
            password: "s3cret!".into(),
            cams,
            rtsp_enabled: false,
            events: true,
            offline: false,
            token: None,
            logins: 0,
            logouts: 0,
            commands: vec![],
            sets: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

fn ok(cmd: &str, value: Value) -> Value {
    json!({ "cmd": cmd, "code": 0, "value": value })
}

fn err(cmd: &str, code: i64, detail: &str) -> Value {
    json!({ "cmd": cmd, "code": 1, "error": { "rspCode": code, "detail": detail } })
}

fn alarm(on: bool) -> Value {
    json!({ "alarm_state": u8::from(on), "support": 1 })
}

impl State {
    fn run(&mut self, c: &Value) -> Value {
        let cmd = c["cmd"].as_str().unwrap_or("");
        let p = &c["param"];
        let ch = p["channel"].as_u64().or(p["WhiteLed"]["channel"].as_u64()).or(p["IrLights"]["channel"].as_u64());
        self.commands.push(match ch {
            Some(n) => format!("{cmd}:{n}"),
            None => cmd.to_string(),
        });
        let idx = ch.unwrap_or(0) as usize;
        let nvr = self.nvr;
        match cmd {
            "Logout" => {
                self.logouts += 1;
                self.token = None;
                return ok(cmd, json!({ "rspCode": 200 }));
            }
            "GetDevInfo" => {
                return ok(
                    cmd,
                    json!({ "DevInfo": {
                        "model": if nvr { "RLN8-410" } else { "RLC-811A" },
                        "name": if nvr { "NVR" } else { "Driveway" },
                        "serial": if nvr { "00000034B9C1A2F" } else { "00000080A1B2C3D" },
                        "firmVer": "v3.1.0.2368_23062508",
                        "type": if nvr { "NVR" } else { "IPC" },
                        "exactType": if nvr { "NVR" } else { "IPC" },
                        "channelNum": self.cams.len(),
                    } }),
                );
            }
            "GetNetPort" => {
                return ok(
                    cmd,
                    json!({ "NetPort": {
                        "httpEnable": 0, "httpPort": 80, "httpsEnable": 1, "httpsPort": 443, "mediaPort": 9000,
                        "onvifEnable": 1, "onvifPort": 8000, "rtmpEnable": 0, "rtmpPort": 1935,
                        "rtspEnable": u8::from(self.rtsp_enabled), "rtspPort": 554,
                    } }),
                );
            }
            "SetNetPort" => {
                self.rtsp_enabled = p["NetPort"]["rtspEnable"].as_i64() == Some(1);
                // Changing ports ends every session.
                self.token = None;
                return ok(cmd, json!({ "rspCode": 200 }));
            }
            "GetChannelstatus" => {
                let status: Vec<Value> = self
                    .cams
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        json!({ "channel": i, "name": c.name, "online": u8::from(c.online), "typeInfo": if c.online { "RLC-510A" } else { "" } })
                    })
                    .collect();
                return ok(cmd, json!({ "count": status.len(), "status": status }));
            }
            _ => {}
        }
        let Some(c) = self.cams.get_mut(idx) else { return err(cmd, -49, "channel invalid") };
        match cmd {
            "GetEnc" => ok(
                cmd,
                json!({ "Enc": { "channel": idx, "mainStream": { "vType": "h265" }, "subStream": { "vType": "h264" } } }),
            ),
            "GetWhiteLed" => match c.spotlight {
                Some((state, bright)) => {
                    ok(cmd, json!({ "WhiteLed": { "channel": idx, "state": state, "bright": bright, "mode": 1 } }))
                }
                None => err(cmd, -9, "not support"),
            },
            "SetWhiteLed" => {
                let w = &p["WhiteLed"];
                let Some((state, bright)) = c.spotlight.as_mut() else { return err(cmd, -9, "not support") };
                if let Some(s) = w["state"].as_u64() {
                    *state = s as u8;
                }
                if let Some(b) = w["bright"].as_u64() {
                    *bright = b as u8;
                }
                self.sets.push((cmd.into(), p.clone()));
                ok(cmd, json!({ "rspCode": 200 }))
            }
            "GetIrLights" => ok(cmd, json!({ "IrLights": { "channel": idx, "state": c.ir } })),
            "SetIrLights" => {
                c.ir = p["IrLights"]["state"].as_str().unwrap_or("Auto").to_string();
                self.sets.push((cmd.into(), p.clone()));
                ok(cmd, json!({ "rspCode": 200 }))
            }
            "GetAudioAlarmV20" if c.siren => ok(cmd, json!({ "Audio": { "enable": 1 } })),
            "AudioAlarmPlay" if c.siren => {
                self.sets.push((cmd.into(), p.clone()));
                ok(cmd, json!({ "rspCode": 200 }))
            }
            "PtzCtrl" => {
                self.sets.push((cmd.into(), p.clone()));
                ok(cmd, json!({ "rspCode": 200 }))
            }
            "GetEvents" if self.events => {
                let mut v = json!({
                    "channel": idx,
                    "md": alarm(c.motion),
                    "ai": {
                        "people": alarm(c.person),
                        "vehicle": alarm(false),
                        "dog_cat": { "alarm_state": 0, "support": 0 },
                    },
                });
                if let Some(pressed) = c.visitor {
                    v["visitor"] = alarm(pressed);
                }
                ok(cmd, v)
            }
            "GetMdState" => ok(cmd, json!({ "state": u8::from(c.motion) })),
            "GetAiState" => ok(cmd, json!({ "channel": idx, "people": u8::from(c.person), "vehicle": 0 })),
            _ => err(cmd, -9, "not support"),
        }
    }
}

impl FakeHttp for Reolink {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if r.scheme != "https" {
            return Resp::text(404, "not found");
        }
        if r.path != "/cgi-bin/api.cgi" {
            return Resp::not_found();
        }
        if r.method == "GET" && r.q("cmd") == Some("Snap") {
            if r.q("token").is_none() || r.q("token") != s.token.as_deref() {
                return Resp::json(200, &json!([err("Snap", -6, "please login first")]));
            }
            return Resp::text(200, "jpeg");
        }
        let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        let cmds = body.as_array().cloned().unwrap_or_default();
        if r.q("cmd") == Some("Login") {
            let u = &cmds.first().cloned().unwrap_or(Value::Null)["param"]["User"];
            if u["userName"] != "admin" || u["password"].as_str() != Some(&s.password) {
                return Resp::json(200, &json!([err("Login", -502, "password wrong")]));
            }
            s.logins += 1;
            let token = format!("tok{:04}", s.logins);
            s.token = Some(token.clone());
            return Resp::json(200, &json!([ok("Login", json!({ "Token": { "leaseTime": 3600, "name": token } }))]));
        }
        if r.q("token").is_none() || r.q("token") != s.token.as_deref() {
            let out: Vec<Value> =
                cmds.iter().map(|c| err(c["cmd"].as_str().unwrap_or(""), -6, "please login first")).collect();
            return Resp::json(200, &Value::Array(out));
        }
        let out: Vec<Value> = cmds.iter().map(|c| s.run(c)).collect();
        Resp::json(200, &Value::Array(out))
    }
}
