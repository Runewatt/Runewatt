//! Simulated Open Home Foundation Matter Server (matterjs-server / python-matter-server API): the WebSocket API with a small fabric
//! (a color-temperature bulb, a smart plug, a door lock, a blind, a
//! thermostat, a contact sensor, and a 2-device Matter bridge). Commands change
//! attributes the way devices do and are reported back as attribute_updated.

use super::wsserver::{client_frames, text_frame, upgrade};
use runewatt_lan::FakeTcpSession;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

pub struct State {
    pub schema_version: u64,
    pub nodes: BTreeMap<u64, Value>,
    pub commands: Vec<Value>,
    pub info_overrides: Value,
    pub node_list: Option<Value>,
    pub fail_command: Option<String>,
    pub omit_command: Option<String>,
    pub before_reply: Vec<Value>,
    sessions: BTreeMap<u64, (bool, VecDeque<String>, bool)>, // (listening, outbox, closed)
    next: u64,
    pub wifi: Option<(String, String)>,
}

#[derive(Clone)]
pub struct Server(pub Arc<Mutex<State>>);

fn basic(name: &str, vendor: &str, product: &str) -> Vec<(String, Value)> {
    vec![
        ("0/40/1".into(), json!(vendor)),
        ("0/40/3".into(), json!(product)),
        ("0/40/5".into(), json!(name)),
        ("0/40/10".into(), json!("1.2.3")),
        ("0/29/0".into(), json!([{ "0": 22, "1": 1 }])),
    ]
}

fn node(id: u64, attrs: Vec<(String, Value)>) -> Value {
    let map: serde_json::Map<String, Value> = attrs.into_iter().collect();
    json!({ "node_id": id, "available": true, "is_bridge": false, "date_commissioned": "2026-11-01T10:00:00", "attributes": map })
}

fn a(path: &str, v: Value) -> (String, Value) {
    (path.into(), v)
}

impl Default for Server {
    fn default() -> Self {
        Self::new()
    }
}

impl Server {
    pub fn new() -> Self {
        let mut nodes = BTreeMap::new();
        let mut bulb = basic("Reading Lamp", "Nanoleaf", "Essentials A19");
        bulb.extend([
            a("1/29/0", json!([{ "0": 0x010C, "1": 1 }])),
            a("1/6/0", json!(true)),
            a("1/8/0", json!(127)),
            a("1/768/7", json!(370)),
        ]);
        nodes.insert(1, node(1, bulb));
        let mut plug = basic("Coffee Maker", "Eve Systems", "Eve Energy");
        plug.extend([a("1/29/0", json!([{ "0": 0x010A, "1": 1 }])), a("1/6/0", json!(false))]);
        nodes.insert(2, node(2, plug));
        let mut lock = basic("Back Door", "Yale", "Assure Lock 2");
        lock.extend([a("1/29/0", json!([{ "0": 0x000A, "1": 1 }])), a("1/257/0", json!(1)), a("1/47/12", json!(170))]);
        nodes.insert(3, node(3, lock));
        let mut blind = basic("Bedroom Blind", "IKEA of Sweden", "PRAKTLYSING");
        blind.extend([
            a("1/29/0", json!([{ "0": 0x0202, "1": 1 }])),
            a("1/258/14", json!(2500)),
            a("1/258/10", json!(0)),
        ]);
        nodes.insert(4, node(4, blind));
        let mut tstat = basic("Upstairs", "Google", "Nest Thermostat");
        tstat.extend([
            a("1/29/0", json!([{ "0": 0x0301, "1": 1 }])),
            a("1/513/0", json!(2050)),
            a("1/513/17", json!(2500)),
            a("1/513/18", json!(2000)),
            a("1/513/28", json!(4)),
            a("1/513/41", json!(1)),
            a("1/513/21", json!(700)),
            a("1/513/22", json!(3000)),
            a("1/1029/0", json!(4400)),
        ]);
        nodes.insert(5, node(5, tstat));
        let mut contact = basic("Garage Door Sensor", "Eve Systems", "Eve Door & Window");
        contact.extend([
            a("1/29/0", json!([{ "0": 0x0015, "1": 1 }])),
            a("1/69/0", json!(true)),
            a("1/47/12", json!(200)),
        ]);
        nodes.insert(6, node(6, contact));
        // A Matter bridge exposing two Zigbee devices on endpoints 3 and 4.
        let mut bridge = basic("Aqara Hub", "Aqara", "Hub M3");
        bridge.extend([
            a("1/29/0", json!([{ "0": 0x000E, "1": 1 }])),
            a("3/29/0", json!([{ "0": 0x0107, "1": 1 }, { "0": 0x0013, "1": 1 }])),
            a("3/57/5", json!("Hall Motion")),
            a("3/57/3", json!("Motion Sensor P1")),
            a("3/1030/0", json!(0)),
            a("3/1024/0", json!(20001)),
            a("4/29/0", json!([{ "0": 0x0302, "1": 1 }, { "0": 0x0013, "1": 1 }])),
            a("4/57/5", json!("Patio Climate")),
            a("4/1026/0", json!(1234)),
            a("4/1029/0", json!(6550)),
        ]);
        let mut b = node(7, bridge);
        b["is_bridge"] = json!(true);
        nodes.insert(7, b);
        Server(Arc::new(Mutex::new(State {
            schema_version: 11,
            nodes,
            commands: vec![],
            info_overrides: json!({}),
            node_list: None,
            fail_command: None,
            omit_command: None,
            before_reply: vec![],
            sessions: BTreeMap::new(),
            next: 0,
            wifi: None,
        })))
    }

    pub fn attr(&self, node: u64, path: &str) -> Value {
        self.0.lock().unwrap().nodes[&node]["attributes"][path].clone()
    }

    /// A device-side change (someone pressed a button, a sensor tripped).
    pub fn report(&self, node: u64, path: &str, value: Value) {
        self.0.lock().unwrap().set(node, path, value);
    }

    pub fn set_available(&self, node: u64, available: bool) {
        let mut s = self.0.lock().unwrap();
        s.nodes.get_mut(&node).unwrap()["available"] = json!(available);
        let n = s.nodes[&node].clone();
        s.broadcast(json!({ "event": "node_updated", "data": n }));
    }

    pub fn kick(&self) {
        for s in self.0.lock().unwrap().sessions.values_mut() {
            s.2 = true;
        }
    }

    pub fn session(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let me = self.clone();
        move || {
            let mut s = me.0.lock().unwrap();
            s.next += 1;
            let id = s.next;
            s.sessions.insert(id, (false, VecDeque::new(), false));
            Box::new(Session { server: me.clone(), id, buf: vec![], upgraded: false })
        }
    }
}

impl State {
    fn broadcast(&mut self, msg: Value) {
        let text = msg.to_string();
        for (listening, out, closed) in self.sessions.values_mut() {
            if *listening && !*closed {
                out.push_back(text.clone());
            }
        }
    }

    fn set(&mut self, node: u64, path: &str, value: Value) {
        self.nodes.get_mut(&node).unwrap()["attributes"][path] = value.clone();
        self.broadcast(json!({ "event": "attribute_updated", "data": [node, path, value] }));
    }

    fn command(&mut self, args: &Value) -> Result<Value, (u64, String)> {
        let node = args["node_id"].as_u64().unwrap_or(0);
        if !self.nodes.contains_key(&node) {
            return Err((5, format!("node {node} does not exist")));
        }
        let ep = args["endpoint_id"].as_u64().unwrap_or(0);
        let cluster = args["cluster_id"].as_u64().unwrap_or(0);
        let name = args["command_name"].as_str().unwrap_or("");
        let p = &args["payload"];
        let path = |attr: u64| format!("{ep}/{cluster}/{attr}");
        match (cluster, name) {
            (6, "On") => self.set(node, &path(0), json!(true)),
            (6, "Off") => self.set(node, &path(0), json!(false)),
            (8, "MoveToLevelWithOnOff") => {
                self.set(node, &path(0), p["level"].clone());
                self.set(node, &format!("{ep}/6/0"), json!(p["level"].as_u64().unwrap_or(0) > 0));
            }
            (0x300, "MoveToColorTemperature") => self.set(node, &path(7), p["colorTemperatureMireds"].clone()),
            (0x101, "LockDoor" | "UnlockDoor") => {
                if args.get("timed_request_timeout_ms").is_none() {
                    return Err((1, "DoorLock commands need a timed invoke (NEEDS_TIMED_INTERACTION)".into()));
                }
                self.set(node, &path(0), json!(if name == "LockDoor" { 1 } else { 2 }));
            }
            (0x102, "GoToLiftPercentage") => self.set(node, &path(14), p["liftPercent100thsValue"].clone()),
            (0x102, "UpOrOpen") => self.set(node, &path(14), json!(0)),
            (0x102, "DownOrClose") => self.set(node, &path(14), json!(10000)),
            (0x102, "StopMotion") => self.set(node, &path(10), json!(0)),
            _ => return Err((1, format!("unsupported command {cluster:#x}/{name}"))),
        }
        Ok(Value::Null)
    }

    fn handle(&mut self, sid: u64, msg: &Value) -> Vec<String> {
        let id = msg["message_id"].clone();
        let args = &msg["args"];
        let ok = |r: Value| json!({ "message_id": id, "result": r }).to_string();
        let err = |code: u64, d: String| json!({ "message_id": id, "error_code": code, "details": d }).to_string();
        self.commands.push(msg.clone());
        if self.omit_command.as_deref() == msg["command"].as_str() {
            return vec![];
        }
        if self.fail_command.as_deref() == msg["command"].as_str() {
            return vec![err(9, "command unavailable".into())];
        }
        match msg["command"].as_str().unwrap_or("") {
            "start_listening" => {
                self.sessions.get_mut(&sid).unwrap().0 = true;
                vec![ok(self.node_list.clone().unwrap_or_else(|| Value::Array(self.nodes.values().cloned().collect())))]
            }
            "get_nodes" => {
                vec![ok(self.node_list.clone().unwrap_or_else(|| Value::Array(self.nodes.values().cloned().collect())))]
            }
            "device_command" => vec![match self.command(args) {
                Ok(r) => ok(r),
                Err((c, d)) => err(c, d),
            }],
            "write_attribute" => {
                let node = args["node_id"].as_u64().unwrap_or(0);
                let path = args["attribute_path"].as_str().unwrap_or("").to_string();
                if !self.nodes.get(&node).is_some_and(|n| n["attributes"].get(&path).is_some()) {
                    return vec![err(1, format!("unknown attribute {path}"))];
                }
                self.set(node, &path, args["value"].clone());
                vec![ok(json!([{ "Path": { "EndpointId": 1, "ClusterId": 513, "AttributeId": 18 }, "Status": 0 }]))]
            }
            "commission_with_code" => {
                let code = args["code"].as_str().unwrap_or("");
                if code != "34970112332" && !code.starts_with("MT:") {
                    return vec![err(1, "commissioning failed: invalid setup code".into())];
                }
                let new_id = self.nodes.keys().max().unwrap() + 1;
                let mut attrs = basic("Desk Strip", "Meross", "MSS315");
                attrs.extend([a("1/29/0", json!([{ "0": 0x010A, "1": 1 }])), a("1/6/0", json!(true))]);
                let n = node(new_id, attrs);
                self.nodes.insert(new_id, n.clone());
                self.broadcast(json!({ "event": "node_added", "data": n.clone() }));
                vec![ok(n)]
            }
            "remove_node" => {
                let node = args["node_id"].as_u64().unwrap_or(0);
                if self.nodes.remove(&node).is_none() {
                    return vec![err(5, format!("node {node} does not exist"))];
                }
                self.broadcast(json!({ "event": "node_removed", "data": node }));
                vec![ok(Value::Null)]
            }
            "set_wifi_credentials" => {
                self.wifi = Some((
                    args["ssid"].as_str().unwrap_or("").into(),
                    args["credentials"].as_str().unwrap_or("").into(),
                ));
                vec![ok(Value::Null)]
            }
            other => vec![err(9, format!("unknown command {other}"))],
        }
    }
}

struct Session {
    server: Server,
    id: u64,
    buf: Vec<u8>,
    upgraded: bool,
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        let mut s = self.server.0.lock().unwrap();
        if s.sessions.get(&self.id).is_none_or(|x| x.2) {
            return None;
        }
        if !self.upgraded {
            match upgrade(&mut self.buf)? {
                Ok((path, resp)) if path == "/ws" => {
                    out.extend(resp);
                    self.upgraded = true;
                    let mut info = json!({
                        "fabric_id": 1, "compressed_fabric_id": 0x2906C908D115D362u64, "schema_version": s.schema_version,
                        "min_supported_schema_version": 9, "sdk_version": "2025.11.0", "wifi_credentials_set": s.wifi.is_some(),
                        "thread_credentials_set": false, "bluetooth_enabled": false
                    });
                    for (key, value) in s.info_overrides.as_object().into_iter().flatten() {
                        info[key] = value.clone();
                    }
                    out.extend(text_frame(&info.to_string()));
                }
                Ok(_) => return Some(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()),
                Err(resp) => return Some(resp),
            }
        }
        let frames = client_frames(&mut self.buf)?;
        for (op, payload) in frames {
            match op {
                0x1 => {
                    let msg: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
                    // Our own result goes first; events caused by it follow (as the real server does).
                    let replies = s.handle(self.id, &msg);
                    for event in std::mem::take(&mut s.before_reply) {
                        out.extend(text_frame(&event.to_string()));
                    }
                    for r in replies {
                        out.extend(text_frame(&r));
                    }
                    let queued: Vec<String> =
                        s.sessions.get_mut(&self.id).map(|x| x.1.drain(..).collect()).unwrap_or_default();
                    for q in queued {
                        out.extend(text_frame(&q));
                    }
                }
                0x8 => return None,
                0x9 => out.extend([0x8A, 0]),
                _ => {}
            }
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        let mut s = self.server.0.lock().unwrap();
        s.sessions.get_mut(&self.id).map(|x| x.1.drain(..).flat_map(|m| text_frame(&m)).collect()).unwrap_or_default()
    }

    fn is_closed(&self) -> bool {
        self.server.0.lock().unwrap().sessions.get(&self.id).is_none_or(|x| x.2)
    }
}
