//! Independent synthetic P2/P2S HTTP and TLS-WebSocket fixtures, not physical captures.
use super::wsserver;
use runewatt_lan::{ConnInfo, FakeHttp, FakeTcpSession, Req, Resp};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

pub struct State {
    pub legacy: bool,
    pub offline: bool,
    pub info: Value,
    pub status: Value,
    pub progress: Value,
    pub gap: Value,
    pub peripherals: BTreeMap<String, Value>,
    pub peripheral_codes: BTreeMap<String, i64>,
    pub during_peripheral: Vec<Value>,
    pub require_pair: bool,
    pub public_identity: bool,
    pub confirmed: bool,
    pub denied: bool,
    pub busy: bool,
    pub wait_with_success_code: bool,
    pub wrong_id: bool,
    pub nested_id: bool,
    pub fragment: bool,
    pub oversized: bool,
    pub fragment_overflow: bool,
    pub requests: Vec<Value>,
    pub pushes: Vec<Value>,
    pub connections: usize,
    pub legacy_pushes: Vec<Value>,
    pub during_status: Vec<Value>,
    pub legacy_connections: usize,
    pub legacy_disabled: bool,
    pub legacy_silent: bool,
    pub legacy_text: bool,
    pub legacy_corrupt: bool,
    pub legacy_pings: usize,
}

#[derive(Clone)]
pub struct Cutter(Arc<Mutex<State>>);
impl Cutter {
    pub fn new(legacy: bool) -> Self {
        Self(Arc::new(Mutex::new(State {
            legacy,
            offline: false,
            info: json!({"deviceName":if legacy {"P2"} else {"P2S"},"sn":"fixture-1","firmware":{"package_version":"test-1"}}),
            status: json!({"curMode":{"mode":"P_IDLE","taskId":"job-1"},"cpuTemp":if legacy {42} else {42000}}),
            progress: json!({"total":200,"value":50,"time":30}),
            gap: json!({"state":"off"}),
            peripherals: BTreeMap::new(),
            peripheral_codes: BTreeMap::new(),
            during_peripheral: vec![],
            require_pair: false,
            public_identity: false,
            confirmed: false,
            denied: false,
            busy: false,
            wait_with_success_code: false,
            wrong_id: false,
            nested_id: false,
            fragment: false,
            oversized: false,
            fragment_overflow: false,
            requests: vec![],
            pushes: vec![],
            connections: 0,
            legacy_pushes: vec![],
            during_status: vec![],
            legacy_connections: 0,
            legacy_disabled: false,
            legacy_silent: false,
            legacy_text: false,
            legacy_corrupt: false,
            legacy_pings: 0,
        })))
    }
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
    pub fn mode(&self, mode: &str, task: &str) {
        let mut state = self.state();
        state.status = json!({"curMode":{"mode":mode,"taskId":task},"cpuTemp":if state.legacy {42} else {42000}});
    }
    pub fn factory(&self) -> impl FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send + 'static {
        let cutter = self.clone();
        move |info| {
            let mut state = cutter.state();
            if !info.tls || state.offline {
                return None;
            }
            state.connections += 1;
            Some(Box::new(Session { cutter: cutter.clone(), upgraded: false, buffer: vec![], authenticated: false }))
        }
    }
    pub fn legacy_factory(&self) -> impl FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send + 'static {
        let cutter = self.clone();
        move |info| {
            let mut state = cutter.state();
            if info.tls || !state.legacy || state.offline || state.legacy_disabled {
                return None;
            }
            state.legacy_connections += 1;
            Some(Box::new(LegacySession { cutter: cutter.clone(), buffer: vec![], upgraded: false }))
        }
    }
}

fn read(state: &State, path: &str) -> Option<Value> {
    Some(match path.trim_start_matches("/v1") {
        "/device/machineInfo" => state.info.clone(),
        "/device/runningStatus" => state.status.clone(),
        "/processing/progress" => state.progress.clone(),
        "/peripheral/gap" => state.gap.clone(),
        _ => return None,
    })
}

fn peripheral(state: &State, kind: &str) -> (i64, Value) {
    let value = state.peripherals.get(kind).cloned().or_else(|| (kind == "gap").then(|| state.gap.clone()));
    let code = state.peripheral_codes.get(kind).copied().unwrap_or(if value.is_some() { 0 } else { 404 });
    (code, value.unwrap_or(json!({})))
}

impl FakeHttp for Cutter {
    fn handle(&mut self, request: &Req) -> Resp {
        let mut state = self.state();
        if state.offline {
            return Resp::text(503, "offline");
        }
        if !state.legacy {
            return Resp::not_found();
        }
        if request.method == "GET"
            && let Some(kind) = request.path.strip_prefix("/peripheral/")
        {
            state.requests.push(json!({"method":"GET","url":request.path,"query":request.query}));
            if matches!(kind, "water_pump" | "water_tmp" | "water_flow" | "cooling_fan" | "smoking_fan")
                && request.q("action") != Some("get")
            {
                return Resp::json(400, &json!({"code":1}));
            }
            let (code, data) = peripheral(&state, kind);
            let pending = std::mem::take(&mut state.during_peripheral);
            state.legacy_pushes.extend(pending);
            return Resp::json(200, &json!({"code":code,"data":data}));
        }
        for path in ["/device/machineInfo", "/device/runningStatus", "/processing/progress"] {
            if request.is("GET", path) {
                if path == "/device/runningStatus" {
                    let pending = std::mem::take(&mut state.during_status);
                    state.legacy_pushes.extend(pending);
                }
                state.requests.push(json!({"method":"GET","url":path}));
                return Resp::json(200, &json!({"code":0,"data":read(&state,path).unwrap()}));
            }
        }
        Resp::not_found()
    }
}

struct LegacySession {
    cutter: Cutter,
    buffer: Vec<u8>,
    upgraded: bool,
}
impl FakeTcpSession for LegacySession {
    fn is_closed(&self) -> bool {
        let state = self.cutter.state();
        state.offline || state.legacy_disabled
    }
    fn poll(&mut self) -> Vec<u8> {
        let mut state = self.cutter.state();
        if state.legacy_silent || !self.upgraded {
            return vec![];
        }
        if state.legacy_corrupt {
            state.legacy_corrupt = false;
            return frame(2, true, &[0; 9]);
        }
        let mut out = vec![];
        for value in std::mem::take(&mut state.legacy_pushes) {
            let json = serde_json::to_vec(&value).unwrap();
            let (op, payload) = if state.legacy_text {
                (1, json)
            } else {
                let mut bytes = vec![0; 10];
                bytes[2..6].copy_from_slice(&(json.len() as u32).to_le_bytes());
                bytes.extend(json);
                (2, bytes)
            };
            if state.fragment {
                let split = payload.len() / 2;
                out.extend(frame(op, false, &payload[..split]));
                out.extend(frame(0, true, &payload[split..]));
            } else {
                out.extend(frame(op, true, &payload));
            }
        }
        out
    }
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.buffer.extend(data);
        if !self.upgraded {
            return match wsserver::upgrade(&mut self.buffer)? {
                Ok((path, response)) if path == "/" => {
                    self.upgraded = true;
                    Some(response)
                }
                _ => None,
            };
        }
        let mut out = vec![];
        for (op, data) in wsserver::client_frames(&mut self.buffer)? {
            if op == 10 {
                continue;
            }
            if op != 1 || data != b"ping" {
                return None;
            }
            let mut state = self.cutter.state();
            state.legacy_pings += 1;
            if !state.legacy_silent {
                out.extend(frame(2, true, &[0; 10]));
            }
        }
        Some(out)
    }
}

fn crc(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0u16, |mut crc, byte| {
        crc ^= u16::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { crc >> 1 ^ 0xa001 } else { crc >> 1 };
        }
        crc
    })
}
fn instruction(value: &Value) -> Vec<u8> {
    let payload = serde_json::to_vec(value).unwrap();
    let mut head = vec![0xba, 0xbe, 0, (payload.len() >> 8) as u8, payload.len() as u8, 4];
    head.extend(crc(&payload).to_be_bytes());
    head.extend(crc(&head).to_be_bytes());
    head.extend(payload);
    head
}
fn frame(op: u8, fin: bool, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![op | if fin { 0x80 } else { 0 }];
    if data.len() < 126 {
        bytes.push(data.len() as u8);
    } else if data.len() <= 65535 {
        bytes.push(126);
        bytes.extend((data.len() as u16).to_be_bytes());
    } else {
        bytes.push(127);
        bytes.extend((data.len() as u64).to_be_bytes());
    }
    bytes.extend(data);
    bytes
}
fn reply(value: &Value, fragment: bool) -> Vec<u8> {
    let data = instruction(value);
    if !fragment {
        return frame(2, true, &data);
    }
    let split = data.len() / 2;
    let mut bytes = frame(2, false, &data[..split]);
    bytes.extend(frame(9, true, b"ping"));
    bytes.extend(frame(0, true, &data[split..]));
    bytes
}

struct Session {
    cutter: Cutter,
    upgraded: bool,
    buffer: Vec<u8>,
    authenticated: bool,
}
impl FakeTcpSession for Session {
    fn is_closed(&self) -> bool {
        self.cutter.state().offline
    }
    fn poll(&mut self) -> Vec<u8> {
        if !self.authenticated {
            return vec![];
        }
        let mut state = self.cutter.state();
        std::mem::take(&mut state.pushes).iter().flat_map(|push| reply(push, state.fragment)).collect()
    }
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.buffer.extend(data);
        if !self.upgraded {
            return match wsserver::upgrade(&mut self.buffer)? {
                Ok((path, response))
                    if path.starts_with("/websocket?id=") && path.ends_with("&function=instruction") =>
                {
                    self.upgraded = true;
                    Some(response)
                }
                _ => None,
            };
        }
        let mut out = vec![];
        for (opcode, data) in wsserver::client_frames(&mut self.buffer)? {
            if opcode == 10 {
                continue;
            }
            if opcode != 2
                || data.len() < 10
                || data[..2] != [0xba, 0xbe]
                || data[5] != 4
                || crc(&data[..8]) != u16::from_be_bytes([data[8], data[9]])
                || crc(&data[10..]) != u16::from_be_bytes([data[6], data[7]])
            {
                return None;
            }
            let value: Value = serde_json::from_slice(&data[10..]).ok()?;
            let mut state = self.cutter.state();
            state.requests.push(value.clone());
            if value["method"] != "GET" {
                return None;
            }
            let path = value["url"].as_str()?;
            let (code, body) = if matches!(path, "/v1/user/parity" | "/v1/user/auth-status") {
                if state.busy {
                    (503, json!({}))
                } else if state.denied {
                    (0, json!({"authState":"DENIED"}))
                } else if state.require_pair && !state.confirmed && value["data"]["token"] != "fixture-permanent" {
                    (if state.wait_with_success_code { 0 } else { 406 }, json!({"authState":"WAITING_BUTTON_CONFIRM"}))
                } else {
                    self.authenticated = true;
                    (
                        0,
                        json!({"authState":"TOKEN_AUTHORIZED","token":"fixture-permanent","sessionToken":"fixture-session"}),
                    )
                }
            } else if state.public_identity && path == "/v1/device/machineInfo" {
                (0, state.info.clone())
            } else if !self.authenticated || value["sessionToken"] != "fixture-session" {
                (401, json!({}))
            } else if path == "/v1/user/ping" {
                (0, json!({}))
            } else if path == "/v1/peripheral/param" {
                let kind = value["params"]["type"].as_str()?;
                if value["data"] != json!({}) {
                    return None;
                }
                let response = peripheral(&state, kind);
                let pending = std::mem::take(&mut state.during_peripheral);
                state.pushes.extend(pending);
                response
            } else {
                read(&state, path).map(|body| (0, body)).unwrap_or((404, json!({})))
            };
            let id = if state.wrong_id { json!(60000) } else { value["transactionId"].clone() };
            let mut response = json!({"type":"response","code":code,"data":body});
            if state.nested_id {
                response["data"]["transactionId"] = id;
            } else {
                response["transactionId"] = id;
            }
            if state.oversized && path == "/v1/device/runningStatus" {
                out.extend([0x82, 127]);
                out.extend(u64::MAX.to_be_bytes());
            } else if state.fragment_overflow && path == "/v1/device/runningStatus" {
                out.extend(frame(2, false, &vec![0; 70_000]));
                out.extend(frame(0, true, &vec![0; 70_000]));
            } else {
                out.extend(reply(&response, state.fragment));
            }
        }
        Some(out)
    }
}
