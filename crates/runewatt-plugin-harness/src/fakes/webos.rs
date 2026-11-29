//! A simulated LG webOS TV: the second-screen WebSocket on port 3001 (TLS) or 3000 (plain,
//! older TVs) with registration and its on-screen prompt, requests and subscriptions, the
//! pointer input socket for buttons, SSDP and Wake-on-LAN. Put it on a [`FakeNet`] with
//! [`Tv::register`].

use super::wsserver::{client_frames, text_frame, upgrade};
use runewatt_lan::{ConnInfo, FakeNet, FakeTcpSession, SsdpResponse};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const ST: &str = "urn:lge-com:service:webos-second-screen:1";

#[derive(Debug, Clone, PartialEq)]
pub enum Prompt {
    /// The viewer allows it as soon as the prompt shows.
    Accept,
    Deny,
    /// Waits for [`Tv::accept_prompt`].
    Pending,
}

#[derive(Debug, Clone)]
pub struct State {
    pub ip: String,
    pub model: String,
    pub mac: String,
    /// TLS on 3001 (newer firmware), or plain on 3000.
    pub secure: bool,
    /// Newer firmware that turns the signed manifest down.
    pub rejects_signed: bool,
    /// Older TVs: no power state service, volume at the top level.
    pub old: bool,
    pub prompt: Prompt,
    pub accepted: bool,
    pub prompts_shown: u32,
    /// Keys it has handed out.
    pub keys: Vec<String>,
    /// `Active`, `Active Standby`, `Screen Off`, or `off` (not answering at all).
    pub power: String,
    pub app: String,
    pub volume: u32,
    pub muted: bool,
    /// Every ssap:// uri asked for, in order.
    pub requests: Vec<String>,
    pub buttons: Vec<String>,
    pub toasts: Vec<String>,
    /// Bumped on every change, so subscribers hear about it.
    pub version: u64,
    pub connections: u32,
}

#[derive(Clone)]
pub struct Tv(pub Arc<Mutex<State>>);

/// (id, label, app id).
pub const INPUTS: &[(&str, &str, &str)] =
    &[("HDMI_1", "HDMI 1", "com.webos.app.hdmi1"), ("HDMI_2", "PlayStation 5", "com.webos.app.hdmi2")];
/// (id, title). HDMI 1 is a launch point too, as on real TVs.
pub const APPS: &[(&str, &str)] = &[
    ("netflix", "Netflix"),
    ("youtube.leanback.v4", "YouTube"),
    ("com.webos.app.livetv", "Live TV"),
    ("com.webos.app.hdmi1", "HDMI 1"),
];

impl Tv {
    pub fn new(ip: &str, model: &str, mac: &str, prompt: Prompt) -> Self {
        Tv(Arc::new(Mutex::new(State {
            ip: ip.into(),
            model: model.into(),
            mac: mac.into(),
            secure: true,
            rejects_signed: false,
            old: false,
            prompt,
            accepted: false,
            prompts_shown: 0,
            keys: vec![],
            power: "Active".into(),
            app: "netflix".into(),
            volume: 12,
            muted: false,
            requests: vec![],
            buttons: vec![],
            toasts: vec![],
            version: 0,
            connections: 0,
        })))
    }

    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }

    /// Change it as if from its own remote; subscribers hear about it.
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        let mut s = self.0.lock().unwrap();
        f(&mut s);
        s.version += 1;
    }

    pub fn accept_prompt(&self) {
        self.set(|s| s.accepted = true);
    }

    pub fn ssdp(&self) -> SsdpResponse {
        let s = self.state();
        SsdpResponse {
            address: s.ip.clone(),
            location: format!("http://{}:1914/", s.ip),
            search_target: ST.into(),
            usn: format!("uuid:{}::{ST}", s.mac.replace(':', "")),
            server: Some("WebOS/4.1.0 UPnP/1.0".into()),
            headers: vec![],
        }
    }

    /// Put it on `net`: its socket, an SSDP answer, and a Wake-on-LAN hook.
    pub fn register(&self, net: FakeNet) -> FakeNet {
        let s = self.state();
        let (port, tls) = if s.secure { (3001, true) } else { (3000, false) };
        let tv = self.clone();
        let waker = self.clone();
        net.ssdp(self.ssdp())
            .on_wol(&s.mac, move || {
                waker.set(|s| {
                    if s.power == "off" {
                        s.power = "Active".into();
                    }
                });
            })
            .tcp_with(&s.ip, port, move |info: &ConnInfo| {
                let mut st = tv.0.lock().unwrap();
                if info.tls != tls || st.power == "off" {
                    return None;
                }
                st.connections += 1;
                drop(st);
                Some(Box::new(Session {
                    tv: tv.clone(),
                    buf: vec![],
                    kind: Kind::New,
                    registered: false,
                    waiting: false,
                    subs: vec![],
                    seen: 0,
                    closed: false,
                }) as Box<dyn FakeTcpSession>)
            })
    }
}

#[derive(PartialEq)]
enum Kind {
    New,
    Control,
    Pointer,
}

struct Session {
    tv: Tv,
    buf: Vec<u8>,
    kind: Kind,
    registered: bool,
    /// Showing the prompt for this connection.
    waiting: bool,
    /// (id, uri) of each subscription.
    subs: Vec<(Value, String)>,
    seen: u64,
    closed: bool,
}

fn msg(v: Value) -> Vec<u8> {
    text_frame(&v.to_string())
}

fn answer(s: &State, uri: &str) -> Option<Value> {
    Some(match uri {
        "com.webos.service.tvpower/power/getPowerState" if !s.old => {
            json!({ "returnValue": true, "state": s.power, "subscribed": true })
        }
        "com.webos.applicationManager/getForegroundAppInfo" => {
            json!({ "returnValue": true, "appId": s.app, "windowId": "", "processId": "", "subscribed": true })
        }
        "audio/getVolume" if s.old => {
            json!({ "returnValue": true, "volume": s.volume, "muted": s.muted, "scenario": "mastervolume_tv_speaker" })
        }
        "audio/getVolume" => json!({
            "returnValue": true, "callerId": "secondscreen.client",
            "volumeStatus": { "volume": s.volume, "muteStatus": s.muted, "maxVolume": 100, "soundOutput": "tv_speaker" }
        }),
        _ => return None,
    })
}

impl Session {
    fn control(&mut self, text: &str) -> Vec<u8> {
        let Ok(req) = serde_json::from_str::<Value>(text) else { return vec![] };
        let id = req["id"].clone();
        let typ = req["type"].as_str().unwrap_or("");
        let tv = self.tv.clone();
        let mut s = tv.0.lock().unwrap();
        let err = |e: &str| msg(json!({ "type": "error", "id": id, "error": e, "payload": {} }));
        let ok = |p: Value| msg(json!({ "type": "response", "id": id, "payload": p }));
        if typ == "register" {
            let p = &req["payload"];
            if let Some(k) = p["client-key"].as_str()
                && s.keys.iter().any(|x| x == k)
            {
                self.registered = true;
                return msg(json!({ "type": "registered", "id": id, "payload": { "client-key": k } }));
            }
            if s.rejects_signed && p["manifest"].get("signatures").is_some() {
                return err("401 insufficient permissions");
            }
            s.prompts_shown += 1;
            let mut out = ok(json!({ "pairingType": "PROMPT", "returnValue": true }));
            match s.prompt {
                Prompt::Deny => out.extend(err("403 User denied access")),
                Prompt::Accept => out.extend(self.allow(&mut s)),
                Prompt::Pending => self.waiting = true,
            }
            return out;
        }
        if !self.registered {
            return err("401 insufficient permissions");
        }
        let uri = req["uri"].as_str().unwrap_or("").strip_prefix("ssap://").unwrap_or("").to_string();
        s.requests.push(uri.clone());
        let p = &req["payload"];
        if typ == "subscribe" {
            return match answer(&s, &uri) {
                Some(a) => {
                    self.subs.push((id.clone(), uri));
                    ok(a)
                }
                None => err("404 no such service or method"),
            };
        }
        if let Some(a) = answer(&s, &uri) {
            return ok(a);
        }
        let done = json!({ "returnValue": true });
        let reply = match uri.as_str() {
            "system/getSystemInfo" => {
                json!({ "returnValue": true, "modelName": s.model, "receiverType": "atsc", "features": { "3d": false, "dvr": true } })
            }
            "com.webos.service.update/getCurrentSWInformation" => json!({
                "returnValue": true, "product_name": "webOSTV 6.0", "model_name": "HE_DTV_W21O_AFABATPU",
                "major_ver": "03", "minor_ver": "21.40", "device_id": s.mac
            }),
            "com.webos.service.connectionmanager/getinfo" => json!({
                "returnValue": true, "wiredInfo": { "macAddress": s.mac }, "wifiInfo": { "macAddress": "a8:23:fe:00:00:01" }
            }),
            "tv/getExternalInputList" => {
                let d: Vec<Value> = INPUTS
                    .iter()
                    .map(|(i, l, a)| json!({ "id": i, "label": l, "appId": a, "connected": true }))
                    .collect();
                json!({ "returnValue": true, "devices": d })
            }
            "com.webos.applicationManager/listLaunchPoints" => {
                let a: Vec<Value> = APPS.iter().map(|(i, t)| json!({ "id": i, "title": t, "icon": "" })).collect();
                json!({ "returnValue": true, "launchPoints": a })
            }
            "audio/setVolume" => {
                s.volume = p["volume"].as_u64().unwrap_or(0).min(100) as u32;
                done
            }
            "audio/volumeUp" => {
                s.volume = (s.volume + 1).min(100);
                done
            }
            "audio/volumeDown" => {
                s.volume = s.volume.saturating_sub(1);
                done
            }
            "audio/setMute" => {
                s.muted = p["mute"] == true;
                done
            }
            "tv/switchInput" => match INPUTS.iter().find(|i| p["inputId"] == i.0) {
                Some(i) => {
                    s.app = i.2.into();
                    done
                }
                None => json!({ "returnValue": false, "errorText": "no such input" }),
            },
            "system.launcher/launch" => match APPS.iter().find(|a| p["id"] == a.0) {
                Some(a) => {
                    s.app = a.0.into();
                    json!({ "returnValue": true, "id": a.0, "sessionId": "x" })
                }
                None => json!({ "returnValue": false, "errorCode": -101, "errorText": "app not found" }),
            },
            "media.controls/play"
            | "media.controls/pause"
            | "media.controls/stop"
            | "tv/channelUp"
            | "tv/channelDown" => done,
            "system.notifications/createToast" => {
                s.toasts.push(p["message"].as_str().unwrap_or("").into());
                json!({ "returnValue": true, "toastId": "t1" })
            }
            "com.webos.service.networkinput/getPointerInputSocket" => {
                let url = if s.secure {
                    format!("wss://{}:3001/resources/0f9e8d/netinput.pointer.sock", s.ip)
                } else {
                    format!("ws://{}:3000/resources/0f9e8d/netinput.pointer.sock", s.ip)
                };
                json!({ "returnValue": true, "socketPath": url })
            }
            "system/turnOff" => {
                s.power = "off".into();
                s.version += 1;
                return ok(done);
            }
            _ => return err("404 no such service or method"),
        };
        if uri.starts_with("audio/set")
            || uri.starts_with("audio/volume")
            || uri == "tv/switchInput"
            || uri == "system.launcher/launch"
        {
            s.version += 1;
        }
        ok(reply)
    }

    fn allow(&mut self, s: &mut State) -> Vec<u8> {
        let key = format!("key-{}", s.keys.len() + 1);
        s.keys.push(key.clone());
        self.registered = true;
        self.waiting = false;
        msg(json!({ "type": "registered", "id": "register_0", "payload": { "client-key": key } }))
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.closed {
            return None;
        }
        self.buf.extend_from_slice(data);
        if self.kind == Kind::New {
            let Some(up) = upgrade(&mut self.buf) else { return Some(vec![]) };
            match up {
                Ok((path, resp)) => {
                    self.kind = if path.starts_with("/resources/") { Kind::Pointer } else { Kind::Control };
                    return Some(resp);
                }
                Err(resp) => {
                    self.closed = true;
                    return Some(resp);
                }
            }
        }
        let Some(frames) = client_frames(&mut self.buf) else {
            self.closed = true;
            return None;
        };
        let mut out = vec![];
        for (op, payload) in frames {
            if op == 0x8 {
                self.closed = true;
                break;
            }
            let text = String::from_utf8_lossy(&payload).to_string();
            match self.kind {
                Kind::Pointer => {
                    if let Some(name) = text.lines().find_map(|l| l.strip_prefix("name:")) {
                        self.tv.0.lock().unwrap().buttons.push(name.to_string());
                    }
                }
                _ => out.extend(self.control(&text)),
            }
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        if self.kind != Kind::Control || self.closed {
            return vec![];
        }
        let tv = self.tv.clone();
        let mut s = tv.0.lock().unwrap();
        if self.waiting && s.accepted {
            let out = self.allow(&mut s);
            return out;
        }
        if s.version == self.seen {
            return vec![];
        }
        self.seen = s.version;
        let mut out = vec![];
        for (id, uri) in &self.subs {
            if let Some(a) = answer(&s, uri) {
                out.extend(msg(json!({ "type": "response", "id": id, "payload": a })));
            }
        }
        out
    }

    fn is_closed(&self) -> bool {
        self.closed || self.tv.0.lock().unwrap().power == "off"
    }
}
