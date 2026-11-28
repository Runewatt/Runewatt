//! Simulated Z-Wave JS Server (zwave-js-server WebSocket API) with a small
//! network: a plug with metering, a dimmer with scene buttons, a battery
//! multisensor, a lock, a thermostat, a garage door controller and a door
//! sensor. Writes behave like devices (targetValue -> currentValue reports).

use super::wsserver::{client_frames, text_frame, upgrade};
use runewatt_lan::FakeTcpSession;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

pub struct State {
    pub max_schema: u64,
    pub schema_set: Option<u64>,
    pub nodes: BTreeMap<u64, Value>,
    pub commands: Vec<Value>,
    pub including: bool,
    pub pin_received: Option<String>,
    pub granted: Option<Value>,
    pub driver_ready: bool,
    sessions: BTreeMap<u64, (bool, VecDeque<String>, bool)>,
    next: u64,
}

#[derive(Clone)]
pub struct Server(pub Arc<Mutex<State>>);

fn v(ep: u64, cc: u64, cc_name: &str, prop: &str, key: Option<Value>, value: Value, meta: Value) -> Value {
    let mut x = json!({ "endpoint": ep, "commandClass": cc, "commandClassName": cc_name, "property": prop, "propertyName": prop, "ccVersion": 1, "metadata": meta, "value": value });
    if let Some(k) = key {
        x["propertyKey"] = k;
    }
    x
}
fn meta(ty: &str, label: &str, rw: (bool, bool)) -> Value {
    json!({ "type": ty, "label": label, "readable": rw.0, "writeable": rw.1 })
}
#[allow(clippy::too_many_arguments, reason = "builds a fake node from a table of fixture values")]
fn node(
    id: u64,
    name: &str,
    maker: &str,
    label: &str,
    desc: &str,
    generic: &str,
    specific: &str,
    status: u64,
    values: Vec<Value>,
) -> Value {
    json!({
        "nodeId": id, "name": name, "location": "", "status": status, "ready": true, "isControllerNode": false,
        "firmwareVersion": "1.10", "label": label,
        "deviceConfig": { "manufacturer": maker, "label": label, "description": desc },
        "deviceClass": { "basic": { "key": 4, "label": "Routing End Node" }, "generic": { "key": 0, "label": generic }, "specific": { "key": 0, "label": specific } },
        "values": values
    })
}

impl Default for Server {
    fn default() -> Self {
        Self::new()
    }
}

impl Server {
    pub fn new() -> Self {
        let r = (true, false);
        let rw = (true, true);
        let w = (false, true);
        let mut nodes = BTreeMap::new();
        nodes.insert(1, json!({ "nodeId": 1, "isControllerNode": true, "status": 4, "ready": true, "values": [] }));
        nodes.insert(
            5,
            node(5, "", "Zooz", "ZEN15", "Power Switch", "Binary Switch", "Binary Power Switch", 4, vec![
                v(0, 37, "Binary Switch", "currentValue", None, json!(false), meta("boolean", "Current value", r)),
                v(0, 37, "Binary Switch", "targetValue", None, json!(false), meta("boolean", "Target value", rw)),
                v(0, 50, "Meter", "value", Some(json!(66049)), json!(0.0), json!({ "type": "number", "label": "Electric Consumption [W]", "unit": "W", "readable": true, "writeable": false })),
                v(0, 50, "Meter", "value", Some(json!(65537)), json!(12.34), json!({ "type": "number", "label": "Electric Consumption [kWh]", "unit": "kWh", "readable": true, "writeable": false })),
            ]),
        );
        nodes.insert(
            7,
            node(7, "Kitchen Dimmer", "Inovelli", "LZW31-SN", "Red Series Dimmer", "Multilevel Switch", "Multilevel Power Switch", 4, vec![
                v(0, 38, "Multilevel Switch", "currentValue", None, json!(50), json!({ "type": "number", "label": "Current value", "min": 0, "max": 99, "readable": true, "writeable": false })),
                v(0, 38, "Multilevel Switch", "targetValue", None, json!(50), json!({ "type": "number", "label": "Target value", "min": 0, "max": 99, "readable": true, "writeable": true })),
                v(0, 91, "Central Scene", "scene", Some(json!("001")), Value::Null, json!({ "type": "number", "label": "Scene 001", "readable": true, "writeable": false, "states": { "0": "KeyPressed", "1": "KeyReleased", "2": "KeyHeldDown", "3": "KeyPressed2x" } })),
            ]),
        );
        nodes.insert(
            9,
            node(9, "Hall Sensor", "Aeotec", "ZW100", "MultiSensor 6", "Multilevel Sensor", "Routing Multilevel Sensor", 1, vec![
                v(0, 49, "Multilevel Sensor", "Air temperature", None, json!(70.7), json!({ "type": "number", "label": "Air temperature", "unit": "°F", "readable": true, "writeable": false })),
                v(0, 49, "Multilevel Sensor", "Humidity", None, json!(41), json!({ "type": "number", "label": "Humidity", "unit": "%", "readable": true, "writeable": false })),
                v(0, 113, "Notification", "Home Security", Some(json!("Motion sensor status")), json!(0), json!({ "type": "number", "label": "Motion sensor status", "readable": true, "writeable": false, "states": { "0": "idle", "8": "Motion detection" } })),
                v(0, 128, "Battery", "level", None, json!(88), json!({ "type": "number", "label": "Battery level", "unit": "%", "readable": true, "writeable": false })),
            ]),
        );
        nodes.insert(
            12,
            node(
                12,
                "Front Door Lock",
                "Yale",
                "YRD256",
                "Assure Lock",
                "Entry Control",
                "Secure Keypad Door Lock",
                4,
                vec![
                    v(
                        0,
                        98,
                        "Door Lock",
                        "currentMode",
                        None,
                        json!(255),
                        json!({ "type": "number", "label": "Current lock mode", "readable": true, "writeable": false }),
                    ),
                    v(
                        0,
                        98,
                        "Door Lock",
                        "targetMode",
                        None,
                        json!(255),
                        json!({ "type": "number", "label": "Target lock mode", "readable": true, "writeable": true }),
                    ),
                    v(
                        0,
                        128,
                        "Battery",
                        "level",
                        None,
                        json!(64),
                        json!({ "type": "number", "label": "Battery level", "unit": "%", "readable": true, "writeable": false }),
                    ),
                ],
            ),
        );
        nodes.insert(
            14,
            node(14, "Hallway Thermostat", "Honeywell", "TH6320ZW", "T6 Pro Z-Wave", "Thermostat", "General Thermostat V2", 4, vec![
                v(0, 64, "Thermostat Mode", "mode", None, json!(1), json!({ "type": "number", "label": "Thermostat mode", "readable": true, "writeable": true, "states": { "0": "Off", "1": "Heat", "2": "Cool", "3": "Auto" } })),
                v(0, 66, "Thermostat Operating State", "state", None, json!(1), meta("number", "Operating state", r)),
                v(0, 67, "Thermostat Setpoint", "setpoint", Some(json!(1)), json!(68), json!({ "type": "number", "label": "Setpoint (Heating)", "unit": "°F", "readable": true, "writeable": true })),
                v(0, 67, "Thermostat Setpoint", "setpoint", Some(json!(2)), json!(76), json!({ "type": "number", "label": "Setpoint (Cooling)", "unit": "°F", "readable": true, "writeable": true })),
                v(0, 49, "Multilevel Sensor", "Air temperature", None, json!(66.5), json!({ "type": "number", "label": "Air temperature", "unit": "°F", "readable": true, "writeable": false })),
            ]),
        );
        nodes.insert(
            16,
            node(
                16,
                "Garage Door",
                "Nortek",
                "GD00Z",
                "Garage Door Opener Remote Controller",
                "Entry Control",
                "Secure Barrier Add-on",
                4,
                vec![
                    v(
                        0,
                        102,
                        "Barrier Operator",
                        "currentState",
                        None,
                        json!(0),
                        meta("number", "Current barrier state", r),
                    ),
                    v(
                        0,
                        102,
                        "Barrier Operator",
                        "targetState",
                        None,
                        json!(0),
                        meta("number", "Target barrier state", rw),
                    ),
                ],
            ),
        );
        nodes.insert(
            18,
            node(18, "Back Door", "Zooz", "ZSE41", "Open / Close XS Sensor", "Notification Sensor", "Notification Sensor", 1, vec![
                v(0, 113, "Notification", "Access Control", Some(json!("Door state")), json!(23), json!({ "type": "number", "label": "Door state", "readable": true, "writeable": false, "states": { "22": "Window/door is open", "23": "Window/door is closed" } })),
                v(0, 38, "Multilevel Switch", "Up", None, Value::Null, meta("boolean", "Perform a level change (Up)", w)),
            ]),
        );
        Server(Arc::new(Mutex::new(State {
            max_schema: 52,
            schema_set: None,
            nodes,
            commands: vec![],
            including: false,
            pin_received: None,
            granted: None,
            driver_ready: true,
            sessions: BTreeMap::new(),
            next: 0,
        })))
    }

    pub fn value(&self, node: u64, cc: u64, prop: &str) -> Value {
        let s = self.0.lock().unwrap();
        s.nodes[&node]["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["commandClass"] == cc && x["property"] == prop)
            .map(|x| x["value"].clone())
            .unwrap_or(Value::Null)
    }
    pub fn setpoint(&self, node: u64, key: u64) -> Value {
        let s = self.0.lock().unwrap();
        s.nodes[&node]["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["commandClass"] == 67 && x["propertyKey"] == key)
            .map(|x| x["value"].clone())
            .unwrap()
    }

    /// Device-side change.
    pub fn report(&self, node: u64, cc: u64, prop: &str, key: Option<Value>, value: Value) {
        self.0.lock().unwrap().update(node, cc, prop, key.as_ref(), value);
    }

    pub fn event(&self, ev: Value) {
        self.0.lock().unwrap().broadcast(json!({ "type": "event", "event": ev }));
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
        let t = msg.to_string();
        for (listening, out, closed) in self.sessions.values_mut() {
            if *listening && !*closed {
                out.push_back(t.clone());
            }
        }
    }

    fn update(&mut self, node: u64, cc: u64, prop: &str, key: Option<&Value>, value: Value) {
        let n = self.nodes.get_mut(&node).unwrap();
        let mut found = None;
        for x in n["values"].as_array_mut().unwrap() {
            if x["commandClass"] == cc && x["property"] == prop && key.is_none_or(|k| x.get("propertyKey") == Some(k)) {
                let prev = x["value"].clone();
                x["value"] = value.clone();
                found =
                    Some((x["endpoint"].clone(), x["commandClassName"].clone(), x.get("propertyKey").cloned(), prev));
            }
        }
        let Some((ep, name, pk, prev)) = found else { return };
        let mut args = json!({ "commandClass": cc, "commandClassName": name, "endpoint": ep, "property": prop, "propertyName": prop, "newValue": value, "prevValue": prev });
        if let Some(k) = pk {
            args["propertyKey"] = k;
        }
        self.broadcast(json!({ "type": "event", "event": { "source": "node", "event": "value updated", "nodeId": node, "args": args } }));
    }

    fn handle(&mut self, sid: u64, msg: &Value) -> Vec<String> {
        self.commands.push(msg.clone());
        let id = msg["messageId"].clone();
        let ok = |r: Value| json!({ "type": "result", "messageId": id, "success": true, "result": r }).to_string();
        let err = |code: &str, m: &str| {
            json!({ "type": "result", "messageId": id, "success": false, "errorCode": code, "message": m }).to_string()
        };
        match msg["command"].as_str().unwrap_or("") {
            "initialize" | "set_api_schema" => {
                let v = msg["schemaVersion"].as_u64().unwrap_or(0);
                if v > self.max_schema {
                    return vec![err("schema_incompatible", "schema too new")];
                }
                self.schema_set = Some(v);
                vec![ok(json!({}))]
            }
            "start_listening" => {
                self.sessions.get_mut(&sid).unwrap().0 = true;
                vec![ok(
                    json!({ "state": { "driver": {}, "controller": { "homeId": 3_735_928_559u64 }, "nodes": self.nodes.values().cloned().collect::<Vec<_>>() } }),
                )]
            }
            "node.set_value" => {
                let node = msg["nodeId"].as_u64().unwrap_or(0);
                if !self.nodes.contains_key(&node) {
                    return vec![err("node_not_found", "no such node")];
                }
                let vid = &msg["valueId"];
                let cc = vid["commandClass"].as_u64().unwrap_or(0);
                let prop = vid["property"].as_str().unwrap_or("").to_string();
                let key = vid.get("propertyKey").cloned();
                let value = msg["value"].clone();
                self.update(node, cc, &prop, key.as_ref(), value.clone());
                // targetX -> currentX, as devices report back
                match (cc, prop.as_str()) {
                    (37, "targetValue") => self.update(node, 37, "currentValue", None, value),
                    (38, "targetValue") => {
                        let lvl = if value == 255 { json!(99) } else { value };
                        self.update(node, 38, "currentValue", None, lvl);
                    }
                    (98, "targetMode") => self.update(node, 98, "currentMode", None, value),
                    (102, "targetState") => {
                        self.update(node, 102, "currentState", None, json!(if value == 255 { 254 } else { 252 }));
                        self.update(node, 102, "currentState", None, value);
                    }
                    _ => {}
                }
                vec![ok(json!({ "result": { "status": 255 } }))]
            }
            "controller.begin_inclusion" => {
                self.including = true;
                self.broadcast(json!({ "type": "event", "event": { "source": "controller", "event": "inclusion started", "strategy": msg["options"]["strategy"] } }));
                // A device in pairing mode answers: S2 asks for grants, then the PIN.
                self.broadcast(json!({ "type": "event", "event": { "source": "controller", "event": "grant security classes", "requested": { "securityClasses": [1, 7], "clientSideAuth": false } } }));
                vec![ok(json!({ "success": true }))]
            }
            "controller.grant_security_classes" => {
                self.granted = Some(msg["inclusionGrant"].clone());
                self.broadcast(json!({ "type": "event", "event": { "source": "controller", "event": "validate dsk and enter pin", "dsk": "-12345-23456-34567-45678-56789-01234-12345" } }));
                vec![ok(json!({}))]
            }
            "controller.validate_dsk_and_enter_pin" => {
                let pin = msg["pin"].as_str().unwrap_or("").to_string();
                self.pin_received = Some(pin.clone());
                if pin != "54321" {
                    self.broadcast(
                        json!({ "type": "event", "event": { "source": "controller", "event": "inclusion aborted" } }),
                    );
                    return vec![ok(json!({}))];
                }
                let n = node(
                    20,
                    "",
                    "Zooz",
                    "ZEN71",
                    "On Off Switch",
                    "Binary Switch",
                    "Binary Power Switch",
                    4,
                    vec![
                        v(
                            0,
                            37,
                            "Binary Switch",
                            "currentValue",
                            None,
                            json!(true),
                            meta("boolean", "Current value", (true, false)),
                        ),
                        v(
                            0,
                            37,
                            "Binary Switch",
                            "targetValue",
                            None,
                            json!(true),
                            meta("boolean", "Target value", (true, true)),
                        ),
                    ],
                );
                self.nodes.insert(20, n.clone());
                self.including = false;
                self.broadcast(json!({ "type": "event", "event": { "source": "controller", "event": "node added", "node": n, "result": { "lowSecurity": false } } }));
                self.broadcast(
                    json!({ "type": "event", "event": { "source": "controller", "event": "inclusion stopped" } }),
                );
                vec![ok(json!({}))]
            }
            "controller.begin_exclusion" => {
                if let Some(n) = self.nodes.remove(&20) {
                    self.broadcast(
                        json!({ "type": "event", "event": { "source": "controller", "event": "node removed", "node": n, "reason": 0 } }),
                    );
                }
                vec![ok(json!({ "success": true }))]
            }
            "controller.stop_inclusion" | "controller.stop_exclusion" => vec![ok(json!({ "success": true }))],
            other => vec![err("unknown_command", other)],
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
        let mut s = self.server.0.lock().unwrap();
        if s.sessions.get(&self.id).is_none_or(|x| x.2) {
            return None;
        }
        let mut out = vec![];
        if !self.upgraded {
            match upgrade(&mut self.buf)? {
                Ok((_, resp)) => {
                    out.extend(resp);
                    self.upgraded = true;
                    if !s.driver_ready {
                        out.extend([0x88, 0x02, 0x03, 0xF5]); // close 1013 Try Again Later
                        s.sessions.get_mut(&self.id).unwrap().2 = true;
                        return Some(out);
                    }
                    let banner = json!({ "type": "version", "driverVersion": "15.8.0", "serverVersion": "3.2.0", "homeId": 3_735_928_559u64, "minSchemaVersion": 0, "maxSchemaVersion": s.max_schema });
                    out.extend(text_frame(&banner.to_string()));
                }
                Err(resp) => return Some(resp),
            }
        }
        for (op, payload) in client_frames(&mut self.buf)? {
            match op {
                0x1 => {
                    let msg: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
                    for r in s.handle(self.id, &msg) {
                        out.extend(text_frame(&r));
                    }
                    let queued: Vec<String> =
                        s.sessions.get_mut(&self.id).map(|x| x.1.drain(..).collect()).unwrap_or_default();
                    for q in queued {
                        out.extend(text_frame(&q));
                    }
                }
                0x8 => return None,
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
