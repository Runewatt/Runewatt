//! Z-Wave through Z-Wave JS Server (the WebSocket server in Z-Wave JS UI and
//! the Home Assistant add-on), same shape as the Matter plugin: the server owns
//! the radio and the protocol, the plugin follows node values.
//!
//! ```text
//! ws://<server>:3000
//!  <- {"type":"version","driverVersion","serverVersion","homeId","minSchemaVersion","maxSchemaVersion"}
//!  -> {"messageId","command":"initialize","schemaVersion"}   (older servers: set_api_schema)
//!  -> start_listening  <- {"type":"result","success":true,"result":{"state":{"controller","nodes":[...]}}}
//!  <- {"type":"event","event":{"source":"node","event":"value updated","nodeId","args":{commandClass,endpoint,property,propertyKey,newValue}}}
//!     (+ value added / value notification / notification / dead / alive / ready, controller node added / removed,
//!      grant security classes / validate dsk and enter pin during S2 inclusion)
//!  -> node.set_value {nodeId, valueId:{commandClass,endpoint,property,propertyKey}, value}
//!  -> controller.begin_inclusion / begin_exclusion / stop_inclusion / grant_security_classes / validate_dsk_and_enter_pin
//! ```

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::ws::{Message, WebSocket};
use serde::Deserialize;
use std::collections::BTreeMap;

const IO: Duration = Duration::from_secs(10);
const SCHEMA: u64 = 44;

// Command classes
const BINARY_SWITCH: u64 = 37;
const MULTILEVEL_SWITCH: u64 = 38;
const BINARY_SENSOR: u64 = 48;
const MULTILEVEL_SENSOR: u64 = 49;
const METER: u64 = 50;
const THERMOSTAT_MODE: u64 = 64;
const THERMOSTAT_OPSTATE: u64 = 66;
const THERMOSTAT_SETPOINT: u64 = 67;
const CENTRAL_SCENE: u64 = 91;
const DOOR_LOCK: u64 = 98;
const BARRIER: u64 = 102;
const NOTIFICATION: u64 = 113;
const BATTERY: u64 = 128;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default = "port")]
    port: u16,
}
fn port() -> u16 {
    3000
}

/// "endpoint-cc-property-propertyKey"
fn vid(endpoint: u64, cc: u64, property: &Value, key: &Value) -> String {
    let p = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        o => o.to_string(),
    };
    format!("{endpoint}-{cc}-{}-{}", p(property), p(key))
}

fn value_id(v: &Value) -> String {
    vid(
        v["endpoint"].as_u64().unwrap_or(0),
        v["commandClass"].as_u64().unwrap_or(0),
        &v["property"],
        v.get("propertyKey").unwrap_or(&Value::Null),
    )
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Switch,
    Dimmer,
    Shade,
    Lock,
    Garage,
    Climate,
    Sensor,
    Binary { on_values: &'static [i64] },
    BinaryBool,
    NotificationText,
}

struct Bind {
    uid: String,
    kind: Kind,
    endpoint: u64,
    /// value used for state (vid)
    read: String,
    entity: Entity,
}

#[derive(Default)]
struct Node {
    status: u64,
    values: BTreeMap<String, Value>,
    binds: Vec<Bind>,
    raw: Value,
}

impl Node {
    fn val(&self, id: &str) -> Option<&Value> {
        self.values.get(id).and_then(|v| v.get("value")).filter(|v| !v.is_null())
    }
    fn find(&self, endpoint: u64, cc: u64, property: &str, key: Option<i64>) -> Option<&Value> {
        self.values.values().find(|v| {
            v["endpoint"].as_u64().unwrap_or(0) == endpoint
                && v["commandClass"].as_u64() == Some(cc)
                && v["property"].as_str() == Some(property)
                && key.is_none_or(|k| v["propertyKey"].as_i64() == Some(k))
        })
    }
    fn fval(&self, endpoint: u64, cc: u64, property: &str, key: Option<i64>) -> Option<f64> {
        self.find(endpoint, cc, property, key).and_then(|v| v["value"].as_f64())
    }

    fn render(&self, b: &Bind) -> (String, Value) {
        let v = self.val(&b.read);
        let meta = &self.values.get(&b.read).map(|x| x["metadata"].clone()).unwrap_or(Value::Null);
        let num = v.and_then(Value::as_f64);
        match b.kind {
            Kind::Switch | Kind::BinaryBool => (
                match v.and_then(Value::as_bool) {
                    Some(true) => "on",
                    Some(false) => "off",
                    None => "unknown",
                }
                .into(),
                json!({}),
            ),
            Kind::Dimmer => {
                let mut a = json!({ "supported_color_modes": ["brightness"] });
                let lvl = num.unwrap_or(0.0);
                if lvl > 0.0 {
                    a["color_mode"] = json!("brightness");
                    a["brightness"] = json!((lvl.min(99.0) / 99.0 * 255.0).round() as i64);
                }
                (
                    if num.is_none() {
                        "unknown"
                    } else if lvl > 0.0 {
                        "on"
                    } else {
                        "off"
                    }
                    .into(),
                    a,
                )
            }
            Kind::Shade => {
                let pos = num.map(|p| (p.min(99.0) / 99.0 * 100.0).round() as i64);
                (
                    match pos {
                        None => "unknown",
                        Some(0) => "closed",
                        _ => "open",
                    }
                    .into(),
                    json!({ "current_position": pos }),
                )
            }
            Kind::Garage => (
                match num.map(|x| x as i64) {
                    Some(0) => "closed",
                    Some(252) => "closing",
                    Some(254) => "opening",
                    Some(253) | Some(255) => "open",
                    _ => "unknown",
                }
                .into(),
                json!({}),
            ),
            Kind::Lock => (
                match num.map(|x| x as i64) {
                    Some(255) => "locked",
                    Some(0) | Some(1) | Some(16) | Some(17) | Some(32) | Some(33) => "unlocked",
                    Some(254) => "unknown",
                    _ => "unknown",
                }
                .into(),
                json!({}),
            ),
            Kind::Sensor => {
                let unit = meta["unit"].as_str().unwrap_or("");
                let state = match num {
                    Some(x) => {
                        let r = (x * 100.0).round() / 100.0;
                        if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }
                    }
                    None => "unknown".into(),
                };
                (state, json!({ "unit_of_measurement": unit, "state_class": "measurement" }))
            }
            Kind::Binary { on_values } => (
                match num.map(|x| x as i64) {
                    Some(x) if on_values.is_empty() => {
                        if x != 0 {
                            "on"
                        } else {
                            "off"
                        }
                    }
                    Some(x) => {
                        if on_values.contains(&x) {
                            "on"
                        } else {
                            "off"
                        }
                    }
                    None => "unknown",
                }
                .into(),
                json!({}),
            ),
            Kind::NotificationText => {
                let label = num.and_then(|x| meta["states"].get(format!("{}", x as i64)).and_then(Value::as_str));
                (
                    label.map(String::from).unwrap_or_else(|| v.map(|x| x.to_string()).unwrap_or("unknown".into())),
                    json!({}),
                )
            }
            Kind::Climate => {
                let ep = b.endpoint;
                let mode = match self.fval(ep, THERMOSTAT_MODE, "mode", None).map(|m| m as i64) {
                    Some(0) => "off",
                    Some(1) => "heat",
                    Some(2) => "cool",
                    Some(3) => "heat_cool",
                    Some(6) => "fan_only",
                    Some(8) => "dry",
                    _ => "unknown",
                };
                let action = match self.fval(ep, THERMOSTAT_OPSTATE, "state", None).map(|m| m as i64) {
                    Some(1) | Some(4) | Some(6) => "heating",
                    Some(2) | Some(5) | Some(7) => "cooling",
                    Some(3) => "fan",
                    _ if mode == "off" => "off",
                    _ => "idle",
                };
                let unit = self
                    .find(ep, THERMOSTAT_SETPOINT, "setpoint", Some(1))
                    .and_then(|v| v["metadata"]["unit"].as_str())
                    .unwrap_or("°F");
                let mut a = json!({
                    "hvac_modes": ["off", "heat", "cool", "heat_cool"],
                    "hvac_action": action,
                    "current_temperature": self.find(ep, MULTILEVEL_SENSOR, "Air temperature", None).and_then(|v| v["value"].as_f64()),
                    "temperature_unit": unit,
                });
                let heat = self.fval(ep, THERMOSTAT_SETPOINT, "setpoint", Some(1));
                let cool = self.fval(ep, THERMOSTAT_SETPOINT, "setpoint", Some(2));
                match mode {
                    "heat" => a["temperature"] = json!(heat),
                    "cool" => a["temperature"] = json!(cool),
                    "heat_cool" => {
                        a["target_temp_low"] = json!(heat);
                        a["target_temp_high"] = json!(cool);
                    }
                    _ => {}
                }
                (mode.into(), a)
            }
        }
    }
}

fn sensor_class(name: &str, unit: &str) -> &'static str {
    match (name, unit) {
        (n, _) if n.contains("temperature") => "temperature",
        (n, _) if n.contains("Humidity") => "humidity",
        (n, _) if n.contains("Illuminance") => "illuminance",
        (_, "kWh") => "energy",
        (_, "W") => "power",
        (_, "V") => "voltage",
        (_, "A") => "current",
        _ => "",
    }
}

struct ZWave {
    cfg: Cfg,
    ws: Option<WebSocket>,
    home: u64,
    nodes: BTreeMap<u64, Node>,
    next_id: u64,
    pending_pin: Option<String>,
    retry_at: u64,
}

impl ZWave {
    fn send(&mut self, command: &str, mut args: Value) -> Result<String> {
        self.next_id += 1;
        let id = self.next_id.to_string();
        args["messageId"] = json!(id);
        args["command"] = json!(command);
        self.ws.as_ref().ok_or("not connected to Z-Wave JS")?.send_text(&args.to_string())?;
        Ok(id)
    }

    fn request(&mut self, command: &str, args: Value) -> Result<Value> {
        let id = self.send(command, args)?;
        let deadline = timers::now_ms() + 30_000;
        loop {
            let msg = self.ws.as_mut().ok_or("not connected")?.recv(IO)?;
            match msg {
                Some(Message::Text(t)) => {
                    let v: Value = runewatt_plugin_sdk::serde_json::from_str(&t)?;
                    if v["type"] == "result" && v["messageId"].as_str() == Some(&id) {
                        if v["success"] != json!(true) {
                            let why =
                                v["zwaveErrorMessage"].as_str().or(v["message"].as_str()).unwrap_or("").to_string();
                            bail!("{command} failed ({}): {why}", v["errorCode"].as_str().unwrap_or("?"));
                        }
                        return Ok(v["result"].clone());
                    }
                    self.dispatch(&v)?;
                }
                Some(Message::Close) => bail!("Z-Wave JS closed the connection"),
                Some(_) => {}
                None if timers::now_ms() > deadline => bail!("{command}: no answer from Z-Wave JS"),
                None => {}
            }
        }
    }

    fn connect(&mut self) -> Result<()> {
        let conn = TcpConn::connect(&self.cfg.host, self.cfg.port, IO)?;
        let mut ws = WebSocket::handshake(conn, &self.cfg.host, "/", IO)?;
        let version = match ws.recv(IO)? {
            Some(Message::Text(t)) => runewatt_plugin_sdk::serde_json::from_str::<Value>(&t)?,
            Some(Message::Close) => bail!("Z-Wave JS isn't ready yet (driver starting)"),
            _ => bail!("Z-Wave JS sent no version message"),
        };
        let (min, max) =
            (version["minSchemaVersion"].as_u64().unwrap_or(0), version["maxSchemaVersion"].as_u64().unwrap_or(0));
        let schema = SCHEMA.min(max);
        if schema < min {
            bail!("Z-Wave JS server needs schema {min}+; this plugin speaks up to {SCHEMA}");
        }
        self.home = version["homeId"].as_u64().unwrap_or(0);
        self.ws = Some(ws);
        if self
            .request(
                "initialize",
                json!({ "schemaVersion": schema, "additionalUserAgentComponents": { "runewatt": "0.1" } }),
            )
            .is_err()
        {
            self.request("set_api_schema", json!({ "schemaVersion": schema }))?;
        }
        let state = self.request("start_listening", json!({}))?;
        let mut old: BTreeMap<String, Entity> = BTreeMap::new();
        for (_, n) in std::mem::take(&mut self.nodes) {
            for b in n.binds {
                old.insert(b.uid, b.entity);
            }
        }
        for n in state["state"]["nodes"].as_array().cloned().unwrap_or_default() {
            self.upsert(&n, &mut old)?;
        }
        for (_, e) in old {
            let _ = runewatt_plugin_sdk::entity::remove(&e.id);
        }
        info!(
            "connected to Z-Wave JS {} (driver {}, home {:08x}, schema {schema}): {} nodes",
            version["serverVersion"].as_str().unwrap_or("?"),
            version["driverVersion"].as_str().unwrap_or("?"),
            self.home,
            self.nodes.len()
        );
        Ok(())
    }

    fn upsert(&mut self, n: &Value, spare: &mut BTreeMap<String, Entity>) -> Result<()> {
        let Some(id) = n["nodeId"].as_u64() else { return Ok(()) };
        let mut node = Node { status: n["status"].as_u64().unwrap_or(0), raw: n.clone(), ..Default::default() };
        for v in n["values"].as_array().into_iter().flatten() {
            node.values.insert(value_id(v), v.clone());
        }
        if let Some(prev) = self.nodes.remove(&id) {
            for b in prev.binds {
                spare.insert(b.uid, b.entity);
            }
        }
        if n["isControllerNode"] == json!(true) || node.values.is_empty() {
            self.nodes.insert(id, node);
            return Ok(());
        }
        let cfg = &n["deviceConfig"];
        let base = n["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| cfg["description"].as_str().map(String::from))
            .or_else(|| n["label"].as_str().map(String::from))
            .unwrap_or_else(|| format!("Z-Wave node {id}"));
        let dev = DeviceInfo::new(format!("zwave_js:{:08x}:{id}", self.home), &base)
            .manufacturer(cfg["manufacturer"].as_str().unwrap_or(""))
            .model(cfg["label"].as_str().or(n["label"].as_str()).unwrap_or(""))
            .sw_version(n["firmwareVersion"].as_str().unwrap_or(""))
            .area(n["location"].as_str().unwrap_or(""));
        let specific = n["deviceClass"]["specific"]["label"].as_str().unwrap_or("").to_string();
        let generic = n["deviceClass"]["generic"]["label"].as_str().unwrap_or("").to_string();
        let shade_like = specific.contains("Motor") || generic.contains("Window") || specific.contains("Window");

        // (vid, kind, endpoint, name suffix, device class, unit)
        let mut plan: Vec<(String, Kind, u64, String, &'static str, String)> = vec![];
        for (k, v) in &node.values {
            let cc = v["commandClass"].as_u64().unwrap_or(0);
            let ep = v["endpoint"].as_u64().unwrap_or(0);
            let prop = v["property"].as_str().unwrap_or("");
            let pkey = v.get("propertyKey").and_then(Value::as_str).unwrap_or("");
            let meta = &v["metadata"];
            let label = meta["label"].as_str().unwrap_or(prop).to_string();
            let unit = meta["unit"].as_str().unwrap_or("").to_string();
            let item = match (cc, prop) {
                (BINARY_SWITCH, "currentValue") => Some((Kind::Switch, String::new(), "")),
                (MULTILEVEL_SWITCH, "currentValue") => Some((
                    if shade_like { Kind::Shade } else { Kind::Dimmer },
                    String::new(),
                    if shade_like { "shade" } else { "" },
                )),
                (DOOR_LOCK, "currentMode") => Some((Kind::Lock, String::new(), "")),
                (BARRIER, "currentState") => Some((Kind::Garage, String::new(), "garage")),
                (THERMOSTAT_MODE, "mode") => Some((Kind::Climate, String::new(), "")),
                (MULTILEVEL_SENSOR, p) if meta["readable"] != json!(false) => {
                    Some((Kind::Sensor, p.to_string(), sensor_class(p, &unit)))
                }
                (METER, "value") if meta["readable"] != json!(false) => {
                    Some((Kind::Sensor, label.clone(), sensor_class(&label, &unit)))
                }
                (BATTERY, "level") => Some((Kind::Sensor, "Battery".into(), "battery")),
                (BINARY_SENSOR, p) => {
                    let class = match p {
                        "Motion" => "motion",
                        "Door/Window" => "door",
                        "Water" => "moisture",
                        "Smoke" => "smoke",
                        _ => "",
                    };
                    Some((Kind::BinaryBool, p.to_string(), class))
                }
                (NOTIFICATION, "Home Security") if pkey == "Motion sensor status" => {
                    Some((Kind::Binary { on_values: &[7, 8] }, "Motion".into(), "motion"))
                }
                (NOTIFICATION, "Access Control") if pkey == "Door state" => {
                    Some((Kind::Binary { on_values: &[22, 5632, 5633] }, "Door".into(), "door"))
                }
                (NOTIFICATION, "Water Alarm") if pkey == "Water leak status" => {
                    Some((Kind::Binary { on_values: &[] }, "Water leak".into(), "moisture"))
                }
                (NOTIFICATION, "Smoke Alarm") if pkey == "Sensor status" => {
                    Some((Kind::Binary { on_values: &[] }, "Smoke".into(), "smoke"))
                }
                (NOTIFICATION, p) if meta["states"].is_object() && !pkey.is_empty() => {
                    Some((Kind::NotificationText, format!("{p} {pkey}"), ""))
                }
                _ => None,
            };
            if let Some((kind, suffix, class)) = item {
                plan.push((k.clone(), kind, ep, suffix, class, unit));
            }
        }
        for (read, kind, ep, suffix, class, unit) in plan {
            let uid = format!("{:08x}.{id}.{read}", self.home);
            let entity = match spare.remove(&uid) {
                Some(e) => e,
                None => {
                    // Multi-channel devices (double relays, power strips) get the endpoint number.
                    let name = if !suffix.is_empty() {
                        format!("{base} {suffix}")
                    } else if ep > 0 {
                        format!("{base} {ep}")
                    } else {
                        base.clone()
                    };
                    let domain = match kind {
                        Kind::Switch => "switch",
                        Kind::Dimmer => "light",
                        Kind::Shade | Kind::Garage => "cover",
                        Kind::Lock => "lock",
                        Kind::Climate => "climate",
                        Kind::Sensor | Kind::NotificationText => "sensor",
                        Kind::Binary { .. } | Kind::BinaryBool => "binary_sensor",
                    };
                    let mut d = EntityDescription::new(domain, &uid).name(name).device(&dev);
                    if !class.is_empty() {
                        d = d.device_class(class);
                    }
                    if !unit.is_empty() && matches!(kind, Kind::Sensor) {
                        d = d.unit(&unit);
                    }
                    if class == "battery" {
                        d = d.diagnostic();
                    }
                    d = d.features(match kind {
                        Kind::Dimmer => 32,
                        Kind::Shade => 1 | 2 | 4 | 8,
                        Kind::Garage => 1 | 2,
                        Kind::Climate => 1 | 2 | 128 | 256,
                        _ => 0,
                    });
                    Entity::register(d, "unknown", json!({}))?
                }
            };
            node.binds.push(Bind { uid, kind, endpoint: ep, read, entity });
        }
        self.nodes.insert(id, node);
        self.render(id, None)
    }

    fn render(&mut self, id: u64, only: Option<(u64, u64)>) -> Result<()> {
        let Some(node) = self.nodes.get_mut(&id) else { return Ok(()) };
        let dead = node.status == 3;
        let out: Vec<(usize, String, Value)> = node
            .binds
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                only.is_none_or(|(ep, cc)| {
                    b.endpoint == ep
                        && (b.read.split('-').nth(1) == Some(&cc.to_string())
                            || (b.kind == Kind::Climate
                                && [THERMOSTAT_MODE, THERMOSTAT_SETPOINT, THERMOSTAT_OPSTATE, MULTILEVEL_SENSOR]
                                    .contains(&cc)))
                })
            })
            .map(|(i, b)| {
                let (s, a) = node.render(b);
                (i, s, a)
            })
            .collect();
        for (i, s, a) in out {
            let e = &mut node.binds[i].entity;
            if dead {
                e.unavailable()?;
            } else {
                e.set(&s, a)?;
            }
        }
        Ok(())
    }

    fn dispatch(&mut self, v: &Value) -> Result<()> {
        if v["type"] != "event" {
            return Ok(());
        }
        let ev = &v["event"];
        let name = ev["event"].as_str().unwrap_or("");
        let node_id = ev["nodeId"].as_u64();
        match (ev["source"].as_str().unwrap_or(""), name) {
            ("node", "value updated" | "value added") => {
                let Some(id) = node_id else { return Ok(()) };
                let a = &ev["args"];
                let k = value_id(a);
                let ep = a["endpoint"].as_u64().unwrap_or(0);
                let cc = a["commandClass"].as_u64().unwrap_or(0);
                let known = {
                    let Some(node) = self.nodes.get_mut(&id) else { return Ok(()) };
                    let known = node.values.contains_key(&k);
                    let entry = node.values.entry(k).or_insert_with(|| {
                        let mut base = a.clone();
                        base["metadata"] = a.get("metadata").cloned().unwrap_or(json!({}));
                        base
                    });
                    entry["value"] = a["newValue"].clone();
                    known
                };
                if known {
                    self.render(id, Some((ep, cc)))?;
                } else {
                    self.rebuild(id)?;
                }
            }
            ("node", "value notification") => {
                let (Some(id), a) = (node_id, &ev["args"]) else { return Ok(()) };
                if a["commandClass"].as_u64() == Some(CENTRAL_SCENE) {
                    let k = value_id(a);
                    let label = self
                        .nodes
                        .get(&id)
                        .and_then(|n| n.values.get(&k))
                        .and_then(|m| {
                            m["metadata"]["states"]
                                .get(a["value"].to_string())
                                .and_then(Value::as_str)
                                .map(String::from)
                        })
                        .unwrap_or_else(|| a["value"].to_string());
                    events::fire(
                        "zwave_js_server_central_scene",
                        &json!({ "node_id": id, "endpoint": a["endpoint"], "scene": a["propertyKey"], "action": label }),
                    )?;
                }
            }
            ("node", "notification") => {
                if let Some(id) = node_id {
                    events::fire(
                        "zwave_js_server_notification",
                        &json!({ "node_id": id, "command_class": ev["ccId"], "args": ev["args"] }),
                    )?;
                }
            }
            ("node", "dead" | "alive" | "sleep" | "wake up") => {
                let Some(id) = node_id else { return Ok(()) };
                if let Some(n) = self.nodes.get_mut(&id) {
                    n.status = match name {
                        "dead" => 3,
                        "alive" => 4,
                        "sleep" => 1,
                        _ => 2,
                    };
                }
                self.render(id, None)?;
            }
            ("node", "ready") => {
                let mut spare = BTreeMap::new();
                self.upsert(&ev["nodeState"], &mut spare)?;
                for (_, e) in spare {
                    runewatt_plugin_sdk::entity::remove(&e.id)?;
                }
            }
            ("controller", "node added") => {
                let mut spare = BTreeMap::new();
                self.upsert(&ev["node"], &mut spare)?;
                let id = ev["node"]["nodeId"].clone();
                info!("Z-Wave node {id} added");
                events::fire("zwave_js_server_inclusion", &json!({ "stage": "added", "node_id": id }))?;
            }
            ("controller", "node removed") => {
                if let Some(n) = ev["node"]["nodeId"].as_u64().and_then(|id| self.nodes.remove(&id)) {
                    for b in n.binds {
                        runewatt_plugin_sdk::entity::remove(&b.entity.id)?;
                    }
                }
            }
            ("controller", "grant security classes") => {
                // Grant what the device asked for (S2 Access Control / Authenticated / Unauthenticated, S0).
                let grant = ev["requested"].clone();
                info!("inclusion: granting security classes {}", grant["securityClasses"]);
                self.send("controller.grant_security_classes", json!({ "inclusionGrant": grant }))?;
            }
            ("controller", "validate dsk and enter pin") => {
                let dsk = ev["dsk"].as_str().unwrap_or("").to_string();
                match self.pending_pin.take() {
                    Some(pin) => {
                        self.send("controller.validate_dsk_and_enter_pin", json!({ "pin": pin }))?;
                    }
                    None => {
                        warn!(
                            "inclusion needs the 5-digit PIN from the device label (DSK {dsk}): call zwave_js.provide_pin"
                        );
                        events::fire("zwave_js_server_inclusion", &json!({ "stage": "pin_needed", "dsk": dsk }))?;
                    }
                }
            }
            (
                "controller",
                "inclusion started" | "inclusion stopped" | "exclusion started" | "exclusion stopped"
                | "inclusion failed" | "exclusion failed" | "inclusion aborted",
            ) => {
                info!("Z-Wave {name}");
                events::fire("zwave_js_server_inclusion", &json!({ "stage": name.replace(' ', "_") }))?;
            }
            _ => {}
        }
        Ok(())
    }

    fn rebuild(&mut self, id: u64) -> Result<()> {
        let Some(n) = self.nodes.get(&id) else { return Ok(()) };
        let mut raw = n.raw.clone();
        raw["values"] = Value::Array(n.values.values().cloned().collect());
        raw["status"] = json!(n.status);
        let mut spare = BTreeMap::new();
        self.upsert(&raw, &mut spare)?;
        for (_, e) in spare {
            runewatt_plugin_sdk::entity::remove(&e.id)?;
        }
        Ok(())
    }

    fn drain(&mut self) -> Result<()> {
        loop {
            let msg = match self.ws.as_mut() {
                Some(ws) => ws.recv(Duration::from_millis(0))?,
                None => return Ok(()),
            };
            match msg {
                Some(Message::Text(t)) => {
                    let v: Value = runewatt_plugin_sdk::serde_json::from_str(&t)?;
                    self.dispatch(&v)?;
                }
                Some(Message::Close) => bail!("Z-Wave JS closed the connection"),
                Some(_) => {}
                None => return Ok(()),
            }
        }
    }

    fn on_disconnect(&mut self, e: &Error) {
        warn!("lost Z-Wave JS: {e}; reconnecting in 15 s");
        self.ws = None;
        for n in self.nodes.values_mut() {
            for b in &mut n.binds {
                let _ = b.entity.unavailable();
            }
        }
        self.retry_at = timers::now_ms() + 15_000;
    }

    fn set_value(
        &mut self,
        node: u64,
        endpoint: u64,
        cc: u64,
        property: &str,
        key: Option<i64>,
        value: Value,
    ) -> Result<()> {
        let mut value_id = json!({ "commandClass": cc, "endpoint": endpoint, "property": property });
        if let Some(k) = key {
            value_id["propertyKey"] = json!(k);
        }
        self.request("node.set_value", json!({ "nodeId": node, "valueId": value_id, "value": value }))?;
        Ok(())
    }
}

impl Plugin for ZWave {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let svc = |name: &str, desc: &str, schema: Value| {
            ServiceDef::new("zwave_js_server", name)
                .description(desc)
                .schema(schema)
                .response(ResponseSupport::Optional)
                .register()
        };
        svc(
            "include",
            "Start adding a Z-Wave device (S2 when the device supports it). Pass the 5-digit PIN printed on the device (its DSK label) to finish S2 without a prompt.",
            json!({ "type": "object", "properties": { "pin": { "type": "string" }, "insecure": { "type": "boolean" } } }),
        )?;
        svc(
            "provide_pin",
            "Give the 5-digit DSK PIN when inclusion asks for it.",
            json!({ "type": "object", "required": ["pin"], "properties": { "pin": { "type": "string" } } }),
        )?;
        svc("exclude", "Start removing a Z-Wave device (put it in exclusion mode).", json!({ "type": "object" }))?;
        svc("stop", "Stop inclusion or exclusion.", json!({ "type": "object" }))?;
        let mut me =
            ZWave { cfg, ws: None, home: 0, nodes: BTreeMap::new(), next_id: 0, pending_pin: None, retry_at: 0 };
        if let Err(e) = me.connect() {
            me.on_disconnect(&e);
        }
        timers::every("poll", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        if self.ws.is_none() {
            if timers::now_ms() >= self.retry_at
                && let Err(e) = self.connect()
            {
                self.on_disconnect(&e);
            }
            return Ok(());
        }
        if let Err(e) = self.drain() {
            self.on_disconnect(&e);
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("zwave_js_server", "include") {
            self.pending_pin = call.str("pin").map(|p| p.chars().filter(char::is_ascii_digit).collect());
            let strategy = if call.bool("insecure") == Some(true) { 2 } else { 0 };
            self.request("controller.begin_inclusion", json!({ "options": { "strategy": strategy } }))?;
            return Ok(Some(json!({ "status": "inclusion started: put the device in pairing mode" })));
        }
        if call.is("zwave_js_server", "provide_pin") {
            let pin: String =
                call.str("pin").ok_or("provide_pin needs pin")?.chars().filter(char::is_ascii_digit).collect();
            if pin.len() != 5 {
                bail!("the DSK PIN is the first 5 digits of the device's DSK");
            }
            self.send("controller.validate_dsk_and_enter_pin", json!({ "pin": pin }))?;
            return Ok(None);
        }
        if call.is("zwave_js_server", "exclude") {
            self.request("controller.begin_exclusion", json!({}))?;
            return Ok(Some(json!({ "status": "exclusion started: put the device in exclusion mode" })));
        }
        if call.is("zwave_js_server", "stop") {
            let _ = self.request("controller.stop_inclusion", json!({}));
            let _ = self.request("controller.stop_exclusion", json!({}));
            return Ok(None);
        }

        let targets: Vec<(u64, u64, Kind)> = self
            .nodes
            .iter()
            .flat_map(|(id, n)| {
                n.binds
                    .iter()
                    .filter(|b| call.entity_ids.contains(&b.entity.id))
                    .map(move |b| (*id, b.endpoint, b.kind))
            })
            .collect();
        if targets.is_empty() {
            return Err(call.unsupported());
        }
        for (node, ep, kind) in targets {
            let s = call.service.as_str();
            match (kind, s) {
                (Kind::Switch, "turn_on" | "turn_off") => {
                    self.set_value(node, ep, BINARY_SWITCH, "targetValue", None, json!(s == "turn_on"))?
                }
                (Kind::Dimmer, "turn_on") => {
                    let lvl = call
                        .f64("brightness")
                        .map(|b| (b / 255.0 * 99.0).round().clamp(1.0, 99.0))
                        .or(call.f64("brightness_pct").map(|p| (p / 100.0 * 99.0).round().clamp(1.0, 99.0)));
                    // 255 = "on at the last level"
                    self.set_value(
                        node,
                        ep,
                        MULTILEVEL_SWITCH,
                        "targetValue",
                        None,
                        json!(lvl.map(|l| l as i64).unwrap_or(255)),
                    )?;
                }
                (Kind::Dimmer, "turn_off") => {
                    self.set_value(node, ep, MULTILEVEL_SWITCH, "targetValue", None, json!(0))?
                }
                (Kind::Shade, "open_cover") => {
                    self.set_value(node, ep, MULTILEVEL_SWITCH, "targetValue", None, json!(99))?
                }
                (Kind::Shade, "close_cover") => {
                    self.set_value(node, ep, MULTILEVEL_SWITCH, "targetValue", None, json!(0))?
                }
                (Kind::Shade, "set_cover_position") => {
                    let p = call.f64("position").ok_or("set_cover_position needs position")?.clamp(0.0, 100.0);
                    self.set_value(
                        node,
                        ep,
                        MULTILEVEL_SWITCH,
                        "targetValue",
                        None,
                        json!((p / 100.0 * 99.0).round() as i64),
                    )?;
                }
                (Kind::Shade, "stop_cover") => {
                    // Multilevel Switch "Up"/"Down" stop: set the opposite motion to false.
                    self.set_value(node, ep, MULTILEVEL_SWITCH, "Up", None, json!(false))?;
                    self.set_value(node, ep, MULTILEVEL_SWITCH, "Down", None, json!(false))?;
                }
                (Kind::Garage, "open_cover") => self.set_value(node, ep, BARRIER, "targetState", None, json!(255))?,
                (Kind::Garage, "close_cover") => self.set_value(node, ep, BARRIER, "targetState", None, json!(0))?,
                (Kind::Lock, "lock") => self.set_value(node, ep, DOOR_LOCK, "targetMode", None, json!(255))?,
                (Kind::Lock, "unlock") => self.set_value(node, ep, DOOR_LOCK, "targetMode", None, json!(0))?,
                (Kind::Climate, "set_hvac_mode") => {
                    let m = match call.str("hvac_mode").ok_or("set_hvac_mode needs hvac_mode")? {
                        "off" => 0,
                        "heat" => 1,
                        "cool" => 2,
                        "heat_cool" | "auto" => 3,
                        "fan_only" => 6,
                        "dry" => 8,
                        o => bail!("unsupported hvac_mode {o}"),
                    };
                    self.set_value(node, ep, THERMOSTAT_MODE, "mode", None, json!(m))?;
                }
                (Kind::Climate, "set_temperature") => {
                    let mode = self.nodes[&node].fval(ep, THERMOSTAT_MODE, "mode", None).unwrap_or(1.0) as i64;
                    if let (Some(lo), Some(hi)) = (call.f64("target_temp_low"), call.f64("target_temp_high")) {
                        self.set_value(node, ep, THERMOSTAT_SETPOINT, "setpoint", Some(1), json!(lo))?;
                        self.set_value(node, ep, THERMOSTAT_SETPOINT, "setpoint", Some(2), json!(hi))?;
                    } else {
                        let t = call.f64("temperature").ok_or("set_temperature needs temperature")?;
                        self.set_value(
                            node,
                            ep,
                            THERMOSTAT_SETPOINT,
                            "setpoint",
                            Some(if mode == 2 { 2 } else { 1 }),
                            json!(t),
                        )?;
                    }
                }
                _ => return Err(call.unsupported()),
            }
        }
        Ok(None)
    }
}

export_plugin!(ZWave);
