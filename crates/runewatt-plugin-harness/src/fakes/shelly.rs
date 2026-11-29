//! A simulated Shelly Gen2+ device: `GET /shelly` and JSON-RPC on `POST /rpc`, with HTTP
//! digest authentication (SHA-256, user `admin`) when a password is set, and the same RPC
//! over a WebSocket on `/rpc` that sends `NotifyStatus` and `NotifyEvent` to the `src`
//! that called it (signed with an `auth` object once a password is set).

use super::wsserver::{client_frames, text_frame, upgrade};
use runewatt_lan::{ConnInfo, FakeHttp, FakeNet, FakeTcpSession, MdnsService, Req, Resp};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub struct State {
    pub id: String,
    pub mac: String,
    pub app: String,
    pub model: String,
    pub name: Option<String>,
    /// 1 for a first-generation device, which has no `gen` field and no RPC.
    pub generation: u32,
    pub password: Option<String>,
    pub nonce: String,
    /// What `Shelly.GetConfig` answers.
    pub config: Value,
    /// What `Shelly.GetStatus` answers.
    pub status: Value,
    /// Every RPC method called (after sign-in), with its params.
    pub calls: Vec<(String, Value)>,
    /// Requests turned away for a missing or wrong signature.
    pub refused: u32,
    pub offline: bool,
    /// The nonce WebSocket clients are challenged with (a number, as devices send it).
    pub ws_nonce: u64,
    /// WebSocket clients that have called something (signed in, with a password set).
    pub ws_clients: u32,
    /// Notifications waiting for the WebSocket client.
    pub outbox: Vec<Value>,
    /// Hang up every WebSocket.
    pub ws_hang_up: bool,
}

#[derive(Clone)]
pub struct Device(pub Arc<Mutex<State>>);

fn sha(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn mac(n: u32) -> String {
    format!("A8032A{:06X}", n & 0xff_ffff)
}

impl Device {
    fn new(app: &str, model: &str, n: u32, config: Value, status: Value) -> Self {
        let mac = mac(n);
        Device(Arc::new(Mutex::new(State {
            id: format!("shelly{}-{}", app.to_ascii_lowercase(), mac.to_ascii_lowercase()),
            mac,
            app: app.into(),
            model: model.into(),
            name: None,
            generation: 2,
            password: None,
            nonce: "60dc59c6".into(),
            config,
            status,
            calls: vec![],
            refused: 0,
            offline: false,
            ws_nonce: 1_625_038_762,
            ws_clients: 0,
            outbox: vec![],
            ws_hang_up: false,
        })))
    }

    /// A Plus 1PM: one relay with a power meter and a switch input.
    pub fn plus_1pm(n: u32) -> Self {
        Self::new(
            "Plus1PM",
            "SNSW-001P16EU",
            n,
            json!({ "switch:0": { "id": 0, "name": null }, "input:0": { "id": 0, "name": null, "type": "switch" },
                    "sys": { "device": { "name": null } } }),
            json!({ "switch:0": { "id": 0, "source": "init", "output": false, "apower": 0.0, "voltage": 230.4,
                                  "current": 0.0, "aenergy": { "total": 1234.5678 }, "temperature": { "tC": 41.2 } },
                    "input:0": { "id": 0, "state": false },
                    "sys": { "mac": "", "uptime": 100 }, "wifi": { "rssi": -55 } }),
        )
    }

    /// A Plus 2PM in cover mode, calibrated, with two button inputs.
    pub fn plus_2pm_cover(n: u32) -> Self {
        Self::new(
            "Plus2PM",
            "SNSW-102P16EU",
            n,
            json!({ "cover:0": { "id": 0, "name": "Patio Shutter" },
                    "input:0": { "id": 0, "type": "button" }, "input:1": { "id": 1, "type": "button" } }),
            json!({ "cover:0": { "id": 0, "state": "stopped", "current_pos": 100, "pos_control": true,
                                 "apower": 0.0, "aenergy": { "total": 50.0 } },
                    "input:0": { "id": 0, "state": null }, "input:1": { "id": 1, "state": null } }),
        )
    }

    /// A Plus Wall Dimmer.
    pub fn dimmer(n: u32) -> Self {
        Self::new(
            "PlusWallDimmer",
            "SNDM-0013US",
            n,
            json!({ "light:0": { "id": 0, "name": "Hall" } }),
            json!({ "light:0": { "id": 0, "output": true, "brightness": 50 } }),
        )
    }

    /// A Pro 4PM: four relays, each with its own name or none.
    pub fn pro_4pm(n: u32) -> Self {
        let mut config = serde_json::Map::new();
        let mut status = serde_json::Map::new();
        for i in 0..4 {
            config.insert(
                format!("switch:{i}"),
                json!({ "id": i, "name": if i == 0 { json!("Pool Pump") } else { Value::Null } }),
            );
            status.insert(
                format!("switch:{i}"),
                json!({ "id": i, "output": i == 0, "apower": if i == 0 { 812.3 } else { 0.0 }, "aenergy": { "total": 0.0 } }),
            );
        }
        Self::new("Pro4PM", "SPSW-104PE16EU", n, Value::Object(config), Value::Object(status))
    }

    /// A first-generation Shelly 1.
    pub fn gen1(n: u32) -> Self {
        let d = Self::new("SHSW-1", "SHSW-1", n, json!({}), json!({}));
        d.state().generation = 1;
        d
    }

    pub fn named(self, name: &str) -> Self {
        self.state().name = Some(name.into());
        self
    }

    pub fn with_password(self, p: &str) -> Self {
        self.state().password = Some(p.into());
        self
    }

    /// Answer HTTP at `ip` and WebSockets on its port 80.
    pub fn register(&self, net: FakeNet, ip: &str) -> FakeNet {
        let d = self.clone();
        net.http(ip, self.clone()).tcp_with(ip, 80, move |_: &ConnInfo| {
            Some(Box::new(WsSession { dev: d.clone(), buf: vec![], open: false, src: None, closed: false })
                as Box<dyn FakeTcpSession>)
        })
    }

    /// Something changed on the device: lay `partial` over its status and tell the client.
    pub fn notify_status(&self, partial: Value) {
        let mut s = self.state();
        merge(&mut s.status, &partial);
        let mut params = partial;
        params["ts"] = json!(1_700_000_000.5);
        s.outbox.push(json!({ "method": "NotifyStatus", "params": params }));
    }

    /// A button input was pressed (`single_push`, `double_push`, `long_push` ...).
    pub fn press(&self, input: u32, event: &str) {
        self.state().outbox.push(json!({ "method": "NotifyEvent", "params": { "ts": 1_700_000_000.5, "events": [
            { "component": format!("input:{input}"), "id": input, "event": event, "ts": 1_700_000_000.5 }
        ] } }));
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Its mDNS announcement at `ip`.
    pub fn mdns(&self, ip: &str) -> MdnsService {
        let s = self.state();
        MdnsService {
            instance_name: s.id.clone(),
            service_type: "_shelly._tcp.local.".into(),
            hostname: format!("{}.local.", s.id),
            addresses: vec![ip.into()],
            port: 80,
            txt: vec![("gen".into(), s.generation.to_string())],
        }
    }
}

fn digest_ok(s: &State, password: &str, auth: Option<&str>) -> bool {
    let Some(h) = auth.and_then(|h| h.strip_prefix("Digest ")) else { return false };
    let mut f = BTreeMap::new();
    for part in h.split(", ") {
        if let Some((k, v)) = part.split_once('=') {
            f.insert(k.trim(), v.trim().trim_matches('"'));
        }
    }
    let get = |k: &str| f.get(k).copied().unwrap_or("");
    if get("username") != "admin" || get("realm") != s.id || get("nonce") != s.nonce || get("algorithm") != "SHA-256" {
        return false;
    }
    let ha1 = sha(&format!("admin:{}:{password}", s.id));
    let ha2 = sha(&format!("POST:{}", get("uri")));
    let want = sha(&format!("{ha1}:{}:{}:{}:auth:{ha2}", s.nonce, get("nc"), get("cnonce")));
    get("response") == want
}

fn component<'a>(status: &'a mut Value, id: u64, kind: &str) -> Result<&'a mut Value, String> {
    let key = format!("{kind}:{id}");
    status.get_mut(&key).ok_or_else(|| format!("no {key}"))
}

impl State {
    fn rpc(&mut self, method: &str, p: &Value) -> Result<Value, String> {
        let id = p["id"].as_u64().unwrap_or(0);
        match method {
            "Shelly.GetConfig" => return Ok(self.config.clone()),
            "Shelly.GetStatus" => return Ok(self.status.clone()),
            "Switch.Set" => {
                let s = component(&mut self.status, id, "switch")?;
                let was = s["output"].clone();
                s["output"] = p["on"].clone();
                return Ok(json!({ "was_on": was }));
            }
            "Switch.Toggle" => {
                let s = component(&mut self.status, id, "switch")?;
                let was = s["output"].as_bool().unwrap_or(false);
                s["output"] = json!(!was);
                return Ok(json!({ "was_on": was }));
            }
            "Light.Set" => {
                let s = component(&mut self.status, id, "light")?;
                if let Some(on) = p["on"].as_bool() {
                    s["output"] = json!(on);
                }
                if let Some(b) = p["brightness"].as_u64() {
                    s["brightness"] = json!(b);
                }
            }
            "Light.Toggle" => {
                let s = component(&mut self.status, id, "light")?;
                s["output"] = json!(!s["output"].as_bool().unwrap_or(false));
            }
            "Cover.Open" | "Cover.Close" | "Cover.GoToPosition" => {
                let s = component(&mut self.status, id, "cover")?;
                let to = match method {
                    "Cover.Open" => 100,
                    "Cover.Close" => 0,
                    _ => p["pos"].as_u64().ok_or("pos is required")?,
                };
                let from = s["current_pos"].as_u64().unwrap_or(0);
                s["state"] = json!(if to > from {
                    "opening"
                } else if to < from {
                    "closing"
                } else {
                    "stopped"
                });
                s["target_pos"] = json!(to);
            }
            "Cover.Stop" => {
                component(&mut self.status, id, "cover")?["state"] = json!("stopped");
            }
            _ => return Err(format!("No handler for {method}")),
        }
        Ok(Value::Null)
    }

    /// A moving cover gets where it was going.
    pub fn finish_moves(&mut self) {
        if let Some(obj) = self.status.as_object_mut() {
            for (k, s) in obj.iter_mut() {
                if k.starts_with("cover:") && s.get("target_pos").is_some() {
                    s["current_pos"] = s["target_pos"].take();
                    s.as_object_mut().unwrap().remove("target_pos");
                    s["state"] = json!(if s["current_pos"] == json!(0) { "closed" } else { "stopped" });
                }
            }
        }
    }
}

fn merge(dst: &mut Value, src: &Value) {
    match (dst, src) {
        (Value::Object(d), Value::Object(s)) => {
            for (k, v) in s {
                merge(d.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (d, s) => *d = s.clone(),
    }
}

/// A WebSocket client of the device.
struct WsSession {
    dev: Device,
    buf: Vec<u8>,
    open: bool,
    /// The client's `src`, once it has called something.
    src: Option<String>,
    closed: bool,
}

impl WsSession {
    fn frame(&mut self, f: &Value) -> Value {
        let mut s = self.dev.state();
        let (id, src) = (f["id"].clone(), f["src"].as_str().unwrap_or("").to_string());
        let me = s.id.clone();
        if let Some(p) = s.password.clone() {
            let a = &f["auth"];
            let nonce = match &a["nonce"] {
                Value::String(n) => n.clone(),
                v => v.to_string(),
            };
            let ha1 = sha(&format!("admin:{}:{p}", s.id));
            let want = sha(&format!(
                "{ha1}:{nonce}:{}:{}:auth:{}",
                a["nc"],
                a["cnonce"].as_str().unwrap_or(""),
                sha("dummy_method:dummy_uri")
            ));
            let ok = a["realm"] == json!(s.id)
                && a["username"] == json!("admin")
                && nonce == s.ws_nonce.to_string()
                && a["response"] == json!(want);
            if !ok {
                s.refused += 1;
                let challenge = json!({ "auth_type": "digest", "nonce": s.ws_nonce, "nc": 1, "realm": s.id,
                                        "algorithm": "SHA-256" });
                return json!({ "id": id, "src": me, "dst": src,
                               "error": { "code": 401, "message": challenge.to_string() } });
            }
        }
        if self.src.is_none() {
            s.ws_clients += 1;
        }
        self.src = Some(src.clone());
        let params = f.get("params").cloned().unwrap_or(json!({}));
        match s.rpc(f["method"].as_str().unwrap_or(""), &params) {
            Ok(result) => json!({ "id": id, "src": me, "dst": src, "result": result }),
            Err(m) => json!({ "id": id, "src": me, "dst": src, "error": { "code": -105, "message": m } }),
        }
    }
}

impl FakeTcpSession for WsSession {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.closed {
            return None;
        }
        self.buf.extend_from_slice(data);
        if !self.open {
            match upgrade(&mut self.buf)? {
                Ok((path, resp)) if path == "/rpc" => {
                    self.open = true;
                    return Some(resp);
                }
                _ => return Some(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()),
            }
        }
        let mut out = vec![];
        for (op, payload) in client_frames(&mut self.buf)? {
            match op {
                0x1 => {
                    let f: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
                    out.extend(text_frame(&self.frame(&f).to_string()));
                }
                0x8 => return None,
                _ => {}
            }
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        let mut s = self.dev.state();
        if s.ws_hang_up {
            self.closed = true;
        }
        let Some(src) = self.src.clone().filter(|_| !self.closed) else { return vec![] };
        let me = s.id.clone();
        let mut out = vec![];
        for mut n in s.outbox.drain(..) {
            n["src"] = json!(me);
            n["dst"] = json!(src);
            out.extend(text_frame(&n.to_string()));
        }
        out
    }

    fn is_closed(&self) -> bool {
        self.closed
    }
}

impl FakeHttp for Device {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/shelly") => {
                if s.generation < 2 {
                    return Resp::json(
                        200,
                        &json!({ "type": s.app, "mac": s.mac, "auth": false, "fw": "20230913-112003" }),
                    );
                }
                Resp::json(
                    200,
                    &json!({ "name": s.name, "id": s.id, "mac": s.mac, "slot": 0, "model": s.model, "gen": s.generation,
                             "fw_id": "20241011-114455/1.4.4-g6d2a586", "ver": "1.4.4", "app": s.app,
                             "auth_en": s.password.is_some(), "auth_domain": s.password.as_ref().map(|_| s.id.clone()) }),
                )
            }
            ("POST", "/rpc") if s.generation >= 2 => {
                if let Some(p) = s.password.clone() {
                    let auth = r
                        .headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                        .map(|(_, v)| v.as_str());
                    if !digest_ok(&s, &p, auth) {
                        s.refused += 1;
                        let mut resp = Resp::json(401, &json!({ "code": 401, "message": "unauthorized" }));
                        resp.headers.push((
                            "www-authenticate".into(),
                            format!(
                                "Digest qop=\"auth\", realm=\"{}\", nonce=\"{}\", algorithm=SHA-256",
                                s.id, s.nonce
                            ),
                        ));
                        return resp;
                    }
                }
                let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                let method = body["method"].as_str().unwrap_or("").to_string();
                let params = body.get("params").cloned().unwrap_or(json!({}));
                s.calls.push((method.clone(), params.clone()));
                let src = s.id.clone();
                match s.rpc(&method, &params) {
                    Ok(result) => Resp::json(200, &json!({ "id": body["id"], "src": src, "result": result })),
                    Err(m) => Resp::json(
                        200,
                        &json!({ "id": body["id"], "src": src, "error": { "code": -105, "message": m } }),
                    ),
                }
            }
            _ => Resp::not_found(),
        }
    }
}
