//! Matter (and Thread) devices through the Open Home Foundation Matter Server,
//! the certified open-source Matter controller Home Assistant uses (matter.js
//! since mid-2026; the archived python-matter-server speaks the same API).
//!
//! ```text
//! ws://<server>:5580/ws
//!  <- server info {fabric_id, compressed_fabric_id, schema_version, sdk_version, ...}
//!  -> {"message_id":"1","command":"start_listening"}
//!  <- {"message_id":"1","result":[node, ...]}   node.attributes: {"<endpoint>/<cluster>/<attribute>": value}
//!  <- {"event":"attribute_updated","data":[node_id,"1/6/0",true]}  (+ node_added/updated/removed, node_event)
//!  -> device_command {node_id, endpoint_id, cluster_id, command_name, payload, timed_request_timeout_ms?}
//!  -> write_attribute {node_id, attribute_path, value}
//!  -> commission_with_code {code}, remove_node, set_wifi_credentials, set_thread_dataset
//! ```
//! Running the Matter stack (fabric keys, CASE sessions, BLE/Thread
//! commissioning) in the server keeps the plugin small and lets one controller
//! serve several clients. A native wasm controller is in docs/STANDARDS.md.

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::ws::{Message, WebSocket};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

const IO: Duration = Duration::from_secs(5);
const MIN_SCHEMA: u64 = 9;
const CLIENT_SCHEMA: u64 = 11;

// Cluster ids
const BASIC: u64 = 0x28;
const BRIDGED_BASIC: u64 = 0x39;
const DESCRIPTOR: u64 = 0x1D;
const ON_OFF: u64 = 0x06;
const LEVEL: u64 = 0x08;
const COLOR: u64 = 0x300;
const DOOR_LOCK: u64 = 0x101;
const COVERING: u64 = 0x102;
const THERMOSTAT: u64 = 0x201;
const TEMPERATURE: u64 = 0x402;
const HUMIDITY: u64 = 0x405;
const OCCUPANCY: u64 = 0x406;
const BOOLEAN_STATE: u64 = 0x45;
const ILLUMINANCE: u64 = 0x400;
const POWER_SOURCE: u64 = 0x2F;

const LIGHT_TYPES: &[u64] = &[0x0100, 0x0101, 0x010C, 0x010D];
const PLUG_TYPES: &[u64] = &[0x010A, 0x010B];
const CONTACT_SENSOR: u64 = 0x0015;
const WATER_LEAK: u64 = 0x0043;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    host: String,
    #[serde(default = "port")]
    port: u16,
}
fn port() -> u16 {
    5580
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Light,
    Switch,
    Outlet,
    Lock,
    Cover,
    Climate,
    Temperature,
    Humidity,
    Illuminance,
    Occupancy,
    Contact,
    Leak,
    Battery,
}

impl Kind {
    fn domain(self) -> &'static str {
        match self {
            Kind::Light => "light",
            Kind::Switch | Kind::Outlet => "switch",
            Kind::Lock => "lock",
            Kind::Cover => "cover",
            Kind::Climate => "climate",
            Kind::Temperature | Kind::Humidity | Kind::Illuminance | Kind::Battery => "sensor",
            Kind::Occupancy | Kind::Contact | Kind::Leak => "binary_sensor",
        }
    }
    fn suffix(self) -> &'static str {
        match self {
            Kind::Light => "light",
            Kind::Switch | Kind::Outlet => "switch",
            Kind::Lock => "lock",
            Kind::Cover => "cover",
            Kind::Climate => "climate",
            Kind::Temperature => "temperature",
            Kind::Humidity => "humidity",
            Kind::Illuminance => "illuminance",
            Kind::Occupancy => "occupancy",
            Kind::Contact => "contact",
            Kind::Leak => "leak",
            Kind::Battery => "battery",
        }
    }
}

struct Ep {
    uid: String,
    endpoint: u64,
    kind: Kind,
    entity: Entity,
}

#[derive(Default)]
struct Node {
    attrs: BTreeMap<String, Value>,
    available: bool,
    eps: Vec<Ep>,
}

impl Node {
    fn a(&self, ep: u64, cluster: u64, attr: u64) -> Option<&Value> {
        self.attrs.get(&format!("{ep}/{cluster}/{attr}")).filter(|v| !v.is_null())
    }
    fn f(&self, ep: u64, cluster: u64, attr: u64) -> Option<f64> {
        self.a(ep, cluster, attr).and_then(Value::as_f64)
    }
    fn has(&self, ep: u64, cluster: u64) -> bool {
        let p = format!("{ep}/{cluster}/");
        self.attrs.keys().any(|k| k.starts_with(&p))
    }
    fn endpoints(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.attrs.keys().filter_map(|k| k.split('/').next()?.parse().ok()).collect();
        v.dedup();
        v.sort();
        v.dedup();
        v
    }
    fn device_types(&self, ep: u64) -> Vec<u64> {
        self.a(ep, DESCRIPTOR, 0)
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(|d| d.get("0").or(d.get("deviceType")).and_then(Value::as_u64)).collect())
            .unwrap_or_default()
    }
    fn text(&self, ep: u64, cluster: u64, attr: u64) -> Option<String> {
        self.a(ep, cluster, attr).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from)
    }

    fn kinds(&self, ep: u64) -> Vec<Kind> {
        let types = self.device_types(ep);
        let mut k = vec![];
        if self.has(ep, THERMOSTAT) {
            k.push(Kind::Climate);
        } else if self.has(ep, COVERING) {
            k.push(Kind::Cover);
        } else if self.has(ep, DOOR_LOCK) {
            k.push(Kind::Lock);
        } else if self.has(ep, ON_OFF) {
            k.push(
                if types.iter().any(|t| LIGHT_TYPES.contains(t))
                    || self.has(ep, COLOR)
                    || (self.has(ep, LEVEL) && !types.iter().any(|t| PLUG_TYPES.contains(t)))
                {
                    Kind::Light
                } else if types.iter().any(|t| PLUG_TYPES.contains(t)) {
                    Kind::Outlet
                } else {
                    Kind::Switch
                },
            );
        }
        if self.has(ep, TEMPERATURE) && !self.has(ep, THERMOSTAT) {
            k.push(Kind::Temperature);
        }
        if self.has(ep, HUMIDITY) {
            k.push(Kind::Humidity);
        }
        if self.has(ep, ILLUMINANCE) {
            k.push(Kind::Illuminance);
        }
        if self.has(ep, OCCUPANCY) {
            k.push(Kind::Occupancy);
        }
        if self.has(ep, BOOLEAN_STATE) {
            k.push(if types.contains(&WATER_LEAK) { Kind::Leak } else { Kind::Contact });
        }
        if self.f(ep, POWER_SOURCE, 12).is_some() {
            k.push(Kind::Battery);
        }
        k
    }

    fn render(&self, ep: u64, kind: Kind) -> (String, Value) {
        let f = |c, a| self.f(ep, c, a);
        let on_off = |v: Option<bool>| match v {
            Some(true) => "on".to_string(),
            Some(false) => "off".to_string(),
            None => "unknown".to_string(),
        };
        let measure =
            |v: Option<f64>| v.map(|x| format!("{}", (x * 100.0).round() / 100.0)).unwrap_or_else(|| "unknown".into());
        match kind {
            Kind::Light => {
                let on = self.a(ep, ON_OFF, 0).and_then(Value::as_bool);
                let mode = if self.has(ep, COLOR) && self.a(ep, COLOR, 7).is_some() {
                    "color_temp"
                } else if self.has(ep, LEVEL) {
                    "brightness"
                } else {
                    "onoff"
                };
                let mut a = json!({ "supported_color_modes": [mode] });
                if on == Some(true) {
                    a["color_mode"] = json!(mode);
                    if let Some(l) = f(LEVEL, 0) {
                        a["brightness"] = json!((l / 254.0 * 255.0).round() as i64);
                    }
                    if let Some(m) = f(COLOR, 7).filter(|m| *m > 0.0) {
                        a["color_temp_kelvin"] = json!((1_000_000.0 / m).round() as i64);
                    }
                }
                (on_off(on), a)
            }
            Kind::Switch | Kind::Outlet => (on_off(self.a(ep, ON_OFF, 0).and_then(Value::as_bool)), json!({})),
            Kind::Lock => (
                match f(DOOR_LOCK, 0).map(|v| v as i64) {
                    Some(1) => "locked",
                    Some(2) | Some(3) => "unlocked",
                    Some(0) => "jammed",
                    _ => "unknown",
                }
                .into(),
                json!({}),
            ),
            Kind::Cover => {
                // Matter: 0 % = fully open, 100 % = closed (in 1/100ths). Runewatt: 100 = open.
                let pos = f(COVERING, 14).map(|v| (100.0 - v / 100.0).round().clamp(0.0, 100.0) as i64);
                let moving = f(COVERING, 10).map(|v| v as i64 & 0b11).unwrap_or(0);
                let state = match (moving, pos) {
                    (1, _) => "opening",
                    (2, _) => "closing",
                    (_, Some(0)) => "closed",
                    (_, Some(_)) => "open",
                    _ => "unknown",
                };
                (state.into(), json!({ "current_position": pos }))
            }
            Kind::Climate => {
                let mode = match f(THERMOSTAT, 0x1C).map(|v| v as i64) {
                    Some(0) => "off",
                    Some(1) => "heat_cool",
                    Some(3) => "cool",
                    Some(4) => "heat",
                    Some(7) => "fan_only",
                    Some(8) => "dry",
                    _ => "unknown",
                };
                let running = f(THERMOSTAT, 0x29).map(|v| v as i64).unwrap_or(0);
                let action = if mode == "off" {
                    "off"
                } else if running & 0b1 != 0 {
                    "heating"
                } else if running & 0b10 != 0 {
                    "cooling"
                } else if running & 0b100 != 0 {
                    "fan"
                } else {
                    "idle"
                };
                let c = |a| f(THERMOSTAT, a).map(|v| v / 100.0);
                let mut a = json!({
                    "hvac_modes": ["off", "heat", "cool", "heat_cool"],
                    "hvac_action": action,
                    "current_temperature": c(0),
                    "min_temp": c(0x15).unwrap_or(7.0), "max_temp": c(0x16).unwrap_or(32.0),
                    "target_temp_step": 0.5, "temperature_unit": "°C",
                });
                match mode {
                    "heat" => a["temperature"] = json!(c(0x12)),
                    "cool" => a["temperature"] = json!(c(0x11)),
                    "heat_cool" => {
                        a["target_temp_low"] = json!(c(0x12));
                        a["target_temp_high"] = json!(c(0x11));
                    }
                    _ => {}
                }
                (mode.into(), a)
            }
            Kind::Temperature => (
                measure(f(TEMPERATURE, 0).map(|v| v / 100.0)),
                json!({ "unit_of_measurement": "°C", "state_class": "measurement" }),
            ),
            Kind::Humidity => (
                measure(f(HUMIDITY, 0).map(|v| v / 100.0)),
                json!({ "unit_of_measurement": "%", "state_class": "measurement" }),
            ),
            Kind::Illuminance => (
                f(ILLUMINANCE, 0)
                    .map(|v| format!("{}", 10f64.powf((v - 1.0) / 10000.0).round()))
                    .unwrap_or_else(|| "unknown".into()),
                json!({ "unit_of_measurement": "lx", "state_class": "measurement" }),
            ),
            Kind::Battery => {
                (measure(f(POWER_SOURCE, 12).map(|v| (v / 2.0).round())), json!({ "unit_of_measurement": "%" }))
            }
            Kind::Occupancy => (on_off(f(OCCUPANCY, 0).map(|v| v as i64 & 1 == 1)), json!({})),
            // BooleanState true = contact made (closed) for contact sensors, = leak for leak sensors.
            Kind::Contact => (on_off(self.a(ep, BOOLEAN_STATE, 0).and_then(Value::as_bool).map(|v| !v)), json!({})),
            Kind::Leak => (on_off(self.a(ep, BOOLEAN_STATE, 0).and_then(Value::as_bool)), json!({})),
        }
    }
}

struct Matter {
    cfg: Cfg,
    status: Entity,
    server_info: Value,
    ws: Option<WebSocket>,
    fabric: String,
    nodes: BTreeMap<u64, Node>,
    /// Entities of nodes that went away during a reconnect, for reuse.
    spare: BTreeMap<String, Entity>,
    next_id: u64,
    /// message_id -> what it was (for async results like commissioning)
    pending: BTreeMap<String, String>,
    retry_at: u64,
}

impl Matter {
    fn connect(&mut self) -> Result<()> {
        if self.cfg.host.is_empty() {
            self.status.set("needs_setup", json!({"error":"Enter the address of your Matter Server."}))?;
            return Ok(());
        }
        self.status.set("installed", json!({}))?;
        let deadline = Instant::now() + IO;
        let conn = TcpConn::connect(&self.cfg.host, self.cfg.port, IO)?;
        let mut ws =
            WebSocket::handshake(conn, &self.cfg.host, "/ws", deadline.saturating_duration_since(Instant::now()))?;
        let info = match ws.recv(deadline.saturating_duration_since(Instant::now()))? {
            Some(Message::Text(t)) => runewatt_plugin_sdk::serde_json::from_str::<Value>(&t)?,
            _ => bail!("matter server sent no server info"),
        };
        let schema = info["schema_version"].as_u64().unwrap_or(0);
        if schema < MIN_SCHEMA {
            bail!(
                "matter server schema {schema} is too old (need {MIN_SCHEMA}+); update to the current Matter Server (matterjs-server)"
            );
        }
        let minimum = match info.get("min_supported_schema_version") {
            None => MIN_SCHEMA,
            Some(value) => {
                value.as_u64().filter(|v| *v <= schema).ok_or("Matter Server sent an invalid minimum schema version")?
            }
        };
        if minimum > CLIENT_SCHEMA {
            bail!("Matter Server requires client schema {minimum}; update the Runewatt Matter integration");
        }
        let fabric = info["compressed_fabric_id"].as_u64().ok_or("Matter Server sent no valid fabric ID")?;
        self.fabric = format!("{fabric:x}");
        self.server_info = info.clone();
        self.ws = Some(ws);
        let nodes =
            self.request_budget("start_listening", json!({}), deadline.saturating_duration_since(Instant::now()))?;
        self.replace_nodes(&nodes)?;
        self.connected()?;
        info!(
            "connected to matter server {} (sdk {}, schema {schema}): {} nodes",
            self.cfg.host,
            info["sdk_version"].as_str().unwrap_or("?"),
            self.nodes.len()
        );
        Ok(())
    }

    fn replace_nodes(&mut self, nodes: &Value) -> Result<()> {
        let nodes = nodes.as_array().ok_or("Matter Server returned an invalid node list")?;
        let mut ids = BTreeSet::new();
        if nodes.len() > 4096
            || nodes.iter().any(|n| {
                n["node_id"].as_u64().is_none_or(|id| !ids.insert(id))
                    || !n["attributes"].is_object()
                    || !n["available"].is_boolean()
            })
        {
            bail!("Matter Server returned invalid or duplicate nodes (maximum 4096)");
        }
        for (_, n) in std::mem::take(&mut self.nodes) {
            for ep in n.eps {
                self.spare.insert(ep.uid, ep.entity);
            }
        }
        for n in nodes {
            self.upsert_node(n)?;
        }
        for (_, e) in std::mem::take(&mut self.spare) {
            let _ = runewatt_plugin_sdk::entity::remove(&e.id);
        }
        Ok(())
    }

    fn connected(&mut self) -> Result<()> {
        let mut attrs = json!({"schema_version":self.server_info["schema_version"],"node_count":self.nodes.len()});
        // Only presence flags, never credentials or arbitrary server-info fields.
        for key in ["wifi_credentials_set", "thread_credentials_set", "bluetooth_enabled"] {
            if let Some(value) = self.server_info[key].as_bool() {
                attrs[key] = json!(value);
            }
        }
        self.status.set("connected", attrs).map(|_| ())
    }

    fn test_connection(&mut self) -> Result<()> {
        let deadline = Instant::now() + IO;
        if self.ws.is_none() {
            self.connect()?;
            if self.ws.is_none() {
                bail!("Enter the address of your Matter Server");
            }
        }
        let nodes = self.request_budget("get_nodes", json!({}), deadline.saturating_duration_since(Instant::now()))?;
        self.replace_nodes(&nodes)?;
        self.connected()
    }

    fn send(&mut self, command: &str, args: Value) -> Result<String> {
        self.next_id += 1;
        let id = self.next_id.to_string();
        let ws = self.ws.as_ref().ok_or("not connected to the matter server")?;
        ws.send_text(&json!({ "message_id": id, "command": command, "args": args }).to_string())?;
        Ok(id)
    }

    /// Send a command and wait for its result, handling events that arrive meanwhile.
    fn request(&mut self, command: &str, args: Value) -> Result<Value> {
        self.request_budget(command, args, Duration::from_secs(30))
    }

    fn request_budget(&mut self, command: &str, args: Value, timeout: Duration) -> Result<Value> {
        let id = self.send(command, args)?;
        let deadline = Instant::now() + timeout;
        for _ in 0..256 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let msg = {
                let ws = self.ws.as_mut().ok_or("not connected")?;
                ws.recv(left)?
            };
            match msg {
                Some(Message::Text(t)) => {
                    let v: Value = runewatt_plugin_sdk::serde_json::from_str(&t)?;
                    if v["message_id"].as_str() == Some(&id) {
                        if let Some(code) = v.get("error_code") {
                            bail!("{command} failed ({code}): {}", v["details"].as_str().unwrap_or(""));
                        }
                        return v
                            .get("result")
                            .cloned()
                            .ok_or_else(|| Error::msg("Matter Server response has no result"));
                    }
                    self.dispatch(&v)?;
                }
                Some(Message::Close) => bail!("matter server closed the connection"),
                Some(_) => {}
                None => break,
            }
        }
        bail!("{command}: no answer from the Matter Server within the request budget")
    }

    fn upsert_node(&mut self, n: &Value) -> Result<()> {
        let Some(id) = n["node_id"].as_u64() else { return Ok(()) };
        let mut node =
            Node { attrs: BTreeMap::new(), available: n["available"].as_bool().unwrap_or(true), eps: vec![] };
        for (k, v) in n["attributes"].as_object().into_iter().flatten() {
            node.attrs.insert(k.clone(), v.clone());
        }
        let mut old: BTreeMap<String, Entity> =
            self.nodes.remove(&id).map(|o| o.eps.into_iter().map(|e| (e.uid, e.entity)).collect()).unwrap_or_default();
        let base_name =
            node.text(0, BASIC, 5).or(node.text(0, BASIC, 3)).unwrap_or_else(|| format!("Matter node {id}"));
        let vendor = node.text(0, BASIC, 1).unwrap_or_default();
        let product = node.text(0, BASIC, 3).unwrap_or_default();
        let root_dev = DeviceInfo::new(format!("matter:{}:{id}", self.fabric), &base_name)
            .manufacturer(&vendor)
            .model(&product)
            .sw_version(node.text(0, BASIC, 10).unwrap_or_default());
        let multi = node.endpoints().iter().filter(|e| **e != 0 && !node.kinds(**e).is_empty()).count() > 1;
        for ep in node.endpoints().into_iter().filter(|e| *e != 0) {
            let kinds = node.kinds(ep);
            if kinds.is_empty() {
                continue;
            }
            // Bridged devices (e.g. a Matter bridge for Hue/Aqara) describe themselves per endpoint.
            let bridged = node.has(ep, BRIDGED_BASIC);
            let ep_name = if bridged {
                node.text(ep, BRIDGED_BASIC, 5)
                    .or(node.text(ep, BRIDGED_BASIC, 3))
                    .unwrap_or_else(|| format!("{base_name} {ep}"))
            } else if multi && kinds.iter().any(|k| matches!(k, Kind::Light | Kind::Switch | Kind::Outlet)) {
                format!("{base_name} {ep}")
            } else {
                base_name.clone()
            };
            let dev = if bridged {
                DeviceInfo::new(format!("matter:{}:{id}:{ep}", self.fabric), &ep_name)
                    .manufacturer(node.text(ep, BRIDGED_BASIC, 1).unwrap_or(vendor.clone()))
                    .model(node.text(ep, BRIDGED_BASIC, 3).unwrap_or_default())
                    .via(format!("matter:{}:{id}", self.fabric))
            } else {
                root_dev.clone()
            };
            for kind in kinds {
                let uid = format!("{}-{id}-{ep}-{}", self.fabric, kind.suffix());
                let entity = match old.remove(&uid).or_else(|| self.spare.remove(&uid)) {
                    Some(e) => e,
                    None => {
                        let name = match kind {
                            Kind::Temperature
                            | Kind::Humidity
                            | Kind::Illuminance
                            | Kind::Occupancy
                            | Kind::Battery
                                if node.kinds(ep).len() > 1 || bridged =>
                            {
                                let s = kind.suffix();
                                format!("{ep_name} {}{}", s[..1].to_uppercase(), &s[1..])
                            }
                            _ => ep_name.clone(),
                        };
                        let mut d = EntityDescription::new(kind.domain(), &uid).name(name).device(&dev);
                        d = match kind {
                            Kind::Light if node.has(ep, LEVEL) => d.features(32),
                            Kind::Outlet => d.device_class("outlet"),
                            Kind::Cover => d.features(1 | 2 | 4 | 8).device_class("shade"),
                            Kind::Climate => d.features(1 | 2 | 128 | 256),
                            Kind::Temperature => d.device_class("temperature").unit("°C"),
                            Kind::Humidity => d.device_class("humidity").unit("%"),
                            Kind::Illuminance => d.device_class("illuminance").unit("lx"),
                            Kind::Battery => d.device_class("battery").unit("%").diagnostic(),
                            Kind::Occupancy => d.device_class("occupancy"),
                            Kind::Contact => d.device_class(if node.device_types(ep).contains(&CONTACT_SENSOR) {
                                "door"
                            } else {
                                "opening"
                            }),
                            Kind::Leak => d.device_class("moisture"),
                            _ => d,
                        };
                        Entity::register(d, "unknown", json!({}))?
                    }
                };
                node.eps.push(Ep { uid, endpoint: ep, kind, entity });
            }
        }
        for (_, e) in old {
            let _ = runewatt_plugin_sdk::entity::remove(&e.id);
        }
        self.nodes.insert(id, node);
        self.render_node(id, None)
    }

    fn render_node(&mut self, id: u64, only_ep: Option<u64>) -> Result<()> {
        let Some(node) = self.nodes.get_mut(&id) else { return Ok(()) };
        let renders: Vec<(usize, String, Value)> = node
            .eps
            .iter()
            .enumerate()
            .filter(|(_, e)| only_ep.is_none_or(|x| x == e.endpoint))
            .map(|(i, e)| {
                let (s, a) = node.render(e.endpoint, e.kind);
                (i, s, a)
            })
            .collect();
        let available = node.available;
        for (i, s, a) in renders {
            let e = &mut node.eps[i].entity;
            if available {
                e.set(&s, a)?;
            } else {
                e.unavailable()?;
            }
        }
        Ok(())
    }

    fn dispatch(&mut self, v: &Value) -> Result<()> {
        if let Some(mid) = v["message_id"].as_str() {
            if let Some(what) = self.pending.remove(mid) {
                match v.get("error_code") {
                    Some(code) => {
                        warn!("{what} failed ({code}): {}", v["details"].as_str().unwrap_or(""));
                        events::fire(
                            "matter_server_commissioning",
                            &json!({ "success": false, "error": v["details"] }),
                        )?;
                    }
                    None => {
                        let node = v["result"]["node_id"].as_u64();
                        info!("{what} finished: node {node:?}");
                        events::fire("matter_server_commissioning", &json!({ "success": true, "node_id": node }))?;
                    }
                }
            }
            return Ok(());
        }
        let data = &v["data"];
        match v["event"].as_str().unwrap_or("") {
            "attribute_updated" => {
                let (Some(id), Some(path)) = (data[0].as_u64(), data[1].as_str()) else {
                    return Ok(());
                };
                let ep: Option<u64> = path.split('/').next().and_then(|e| e.parse().ok());
                let changes_shape = {
                    let Some(node) = self.nodes.get_mut(&id) else { return Ok(()) };
                    let is_new = !node.attrs.contains_key(path);
                    node.attrs.insert(path.to_string(), data[2].clone());
                    is_new && ep.is_some_and(|e| node.eps.iter().all(|x| x.endpoint != e))
                };
                if changes_shape {
                    let n = self.node_json(id);
                    self.upsert_node(&n)?;
                } else {
                    self.render_node(id, ep)?;
                }
            }
            "node_added" | "node_updated" => self.upsert_node(data)?,
            "node_removed" => {
                if let Some(n) = data.as_u64().and_then(|id| self.nodes.remove(&id)) {
                    for e in n.eps {
                        runewatt_plugin_sdk::entity::remove(&e.entity.id)?;
                    }
                }
            }
            "node_event" => {
                // Switch/button presses (cluster 0x3B) and similar.
                events::fire("matter_server_event", data)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn node_json(&self, id: u64) -> Value {
        let n = &self.nodes[&id];
        json!({ "node_id": id, "available": n.available, "attributes": n.attrs })
    }

    fn drain(&mut self) -> Result<()> {
        for _ in 0..256 {
            let msg = match self.ws.as_mut() {
                Some(ws) => ws.recv(Duration::from_millis(0))?,
                None => return Ok(()),
            };
            match msg {
                Some(Message::Text(t)) => {
                    let v: Value = runewatt_plugin_sdk::serde_json::from_str(&t)?;
                    self.dispatch(&v)?;
                }
                Some(Message::Close) => bail!("matter server closed the connection"),
                Some(_) => {}
                None => return Ok(()),
            }
        }
        Ok(())
    }

    fn on_disconnect(&mut self, e: &Error) {
        let _ = self
            .status
            .set(if self.cfg.host.is_empty() { "needs_setup" } else { "unavailable" }, json!({"error":e.to_string()}));
        warn!("lost the matter server: {e}; reconnecting in 15 s");
        self.ws = None;
        for n in self.nodes.values_mut() {
            for ep in &mut n.eps {
                let _ = ep.entity.unavailable();
            }
        }
        self.retry_at = timers::now_ms() + 15_000;
    }

    fn command(&mut self, node: u64, ep: u64, cluster: u64, name: &str, payload: Value, timed: bool) -> Result<()> {
        let mut args = json!({ "node_id": node, "endpoint_id": ep, "cluster_id": cluster, "command_name": name, "payload": payload });
        if timed {
            args["timed_request_timeout_ms"] = json!(10_000);
        }
        self.request("device_command", args)?;
        Ok(())
    }

    fn write(&mut self, node: u64, ep: u64, cluster: u64, attr: u64, value: Value) -> Result<()> {
        self.request(
            "write_attribute",
            json!({ "node_id": node, "attribute_path": format!("{ep}/{cluster}/{attr}"), "value": value }),
        )?;
        // Reflect immediately; the server's attribute report confirms it.
        if let Some(n) = self.nodes.get_mut(&node) {
            n.attrs.insert(format!("{ep}/{cluster}/{attr}"), value);
        }
        self.render_node(node, Some(ep))
    }
}

impl Plugin for Matter {
    fn init(config: Config) -> Result<Self> {
        let mut cfg: Cfg = config.de()?;
        cfg.host = cfg.host.trim().into();
        if cfg.port == 0
            || cfg.host.len() > 253
            || cfg.host.bytes().any(|b| !b.is_ascii_alphanumeric() && !b".-:[]".contains(&b))
        {
            bail!("Enter a Matter Server hostname or IP address and a port from 1 to 65535");
        }
        let svc = |name: &str, desc: &str, schema: Value| {
            ServiceDef::new("matter_server", name)
                .description(desc)
                .schema(schema)
                .response(ResponseSupport::Optional)
                .register()
        };
        svc(
            "commission",
            "Add a Matter device using its pairing code (the 11-digit manual code, or the MT:... QR payload). For a device already in Apple/Google Home, use that app's 'turn on pairing mode' code.",
            json!({ "type": "object", "required": ["code"], "properties": { "code": { "type": "string" } } }),
        )?;
        svc(
            "remove",
            "Remove a node from the fabric.",
            json!({ "type": "object", "required": ["node_id"], "properties": { "node_id": { "type": "integer" } } }),
        )?;
        svc(
            "set_wifi",
            "Wi-Fi credentials the server gives to Wi-Fi Matter devices during commissioning.",
            json!({ "type": "object", "required": ["ssid", "password"], "properties": { "ssid": { "type": "string" }, "password": { "type": "string" } } }),
        )?;
        svc(
            "set_thread",
            "Thread operational dataset (hex TLVs from your border router) for Thread devices.",
            json!({ "type": "object", "required": ["dataset"], "properties": { "dataset": { "type": "string" } } }),
        )?;
        svc(
            "test_connection",
            "Check the Matter Server and refresh its node list without commissioning or controlling devices.",
            json!({"type":"object"}),
        )?;
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("Matter connection").diagnostic(),
            "installed",
            json!({}),
        )?;
        let mut me = Matter {
            cfg,
            status,
            server_info: json!({}),
            ws: None,
            fabric: String::new(),
            nodes: BTreeMap::new(),
            spare: BTreeMap::new(),
            next_id: 0,
            pending: BTreeMap::new(),
            retry_at: 0,
        };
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
        if call.is("matter_server", "test_connection") {
            let result = self.test_connection();
            if let Err(e) = &result {
                self.on_disconnect(e);
            }
            return result.map(|()| Some(json!({"connected":true})));
        }
        if call.is("matter_server", "commission") {
            let raw = call.str("code").ok_or("commission needs code")?.trim();
            // Manual codes are printed as 1234-567-8901; the server wants the digits.
            let code = if raw.starts_with("MT:") {
                raw.to_string()
            } else {
                raw.chars().filter(char::is_ascii_digit).collect()
            };
            if !code.starts_with("MT:") && code.len() != 11 && code.len() != 21 {
                bail!("that doesn't look like a Matter pairing code (11 or 21 digits, or an MT:... QR payload)");
            }
            let id = self.send("commission_with_code", json!({ "code": code, "network_only": false }))?;
            self.pending.insert(id, "commissioning".into());
            info!(
                "commissioning started; the device appears when it finishes (watch for the matter_commissioning event)"
            );
            return Ok(Some(json!({ "status": "commissioning started" })));
        }
        if call.is("matter_server", "remove") {
            let node = call.f64("node_id").ok_or("remove needs node_id")? as u64;
            self.request("remove_node", json!({ "node_id": node }))?;
            return Ok(Some(json!({ "removed": node })));
        }
        if call.is("matter_server", "set_wifi") {
            self.request(
                "set_wifi_credentials",
                json!({ "ssid": call.str("ssid"), "credentials": call.str("password") }),
            )?;
            return Ok(None);
        }
        if call.is("matter_server", "set_thread") {
            self.request("set_thread_dataset", json!({ "dataset": call.str("dataset") }))?;
            return Ok(None);
        }

        let targets: Vec<(u64, u64, Kind)> = self
            .nodes
            .iter()
            .flat_map(|(id, n)| {
                n.eps.iter().filter(|e| call.entity_ids.contains(&e.entity.id)).map(move |e| (*id, e.endpoint, e.kind))
            })
            .collect();
        if targets.is_empty() {
            return Err(call.unsupported());
        }
        for (node, ep, kind) in targets {
            let tt = call.f64("transition").map(|t| (t * 10.0).round() as i64).unwrap_or(0);
            match (kind, call.service.as_str()) {
                (Kind::Light, "turn_on") => {
                    let level = call
                        .f64("brightness")
                        .map(|b| (b / 255.0 * 254.0).round().clamp(1.0, 254.0))
                        .or(call.f64("brightness_pct").map(|p| (p / 100.0 * 254.0).round().clamp(1.0, 254.0)));
                    if let Some(k) = call.f64("color_temp_kelvin").filter(|k| *k > 0.0) {
                        let m = (1_000_000.0 / k).round() as i64;
                        self.command(
                            node,
                            ep,
                            COLOR,
                            "MoveToColorTemperature",
                            json!({ "colorTemperatureMireds": m, "transitionTime": tt, "optionsMask": 0, "optionsOverride": 0 }),
                            false,
                        )?;
                    }
                    match level {
                        Some(l) => self.command(
                            node,
                            ep,
                            LEVEL,
                            "MoveToLevelWithOnOff",
                            json!({ "level": l as i64, "transitionTime": tt, "optionsMask": 0, "optionsOverride": 0 }),
                            false,
                        )?,
                        None => self.command(node, ep, ON_OFF, "On", json!({}), false)?,
                    }
                }
                (Kind::Light | Kind::Switch | Kind::Outlet, "turn_off") => {
                    self.command(node, ep, ON_OFF, "Off", json!({}), false)?
                }
                (Kind::Switch | Kind::Outlet, "turn_on") => self.command(node, ep, ON_OFF, "On", json!({}), false)?,
                (Kind::Lock, "lock") => self.command(node, ep, DOOR_LOCK, "LockDoor", json!({}), true)?,
                (Kind::Lock, "unlock") => self.command(node, ep, DOOR_LOCK, "UnlockDoor", json!({}), true)?,
                (Kind::Cover, "open_cover") => self.command(node, ep, COVERING, "UpOrOpen", json!({}), false)?,
                (Kind::Cover, "close_cover") => self.command(node, ep, COVERING, "DownOrClose", json!({}), false)?,
                (Kind::Cover, "stop_cover") => self.command(node, ep, COVERING, "StopMotion", json!({}), false)?,
                (Kind::Cover, "set_cover_position") => {
                    let pos = call.f64("position").ok_or("set_cover_position needs position")?.clamp(0.0, 100.0);
                    self.command(
                        node,
                        ep,
                        COVERING,
                        "GoToLiftPercentage",
                        json!({ "liftPercent100thsValue": ((100.0 - pos) * 100.0).round() as i64 }),
                        false,
                    )?;
                }
                (Kind::Climate, "set_hvac_mode") => {
                    let m = match call.str("hvac_mode").ok_or("set_hvac_mode needs hvac_mode")? {
                        "off" => 0,
                        "heat_cool" | "auto" => 1,
                        "cool" => 3,
                        "heat" => 4,
                        "fan_only" => 7,
                        "dry" => 8,
                        other => bail!("unsupported hvac_mode {other}"),
                    };
                    self.write(node, ep, THERMOSTAT, 0x1C, json!(m))?;
                }
                (Kind::Climate, "set_temperature") => {
                    let mode = self.nodes[&node].f(ep, THERMOSTAT, 0x1C).unwrap_or(4.0) as i64;
                    let c = |t: f64| json!((t * 100.0).round() as i64);
                    if let (Some(lo), Some(hi)) = (call.f64("target_temp_low"), call.f64("target_temp_high")) {
                        self.write(node, ep, THERMOSTAT, 0x12, c(lo))?;
                        self.write(node, ep, THERMOSTAT, 0x11, c(hi))?;
                    } else {
                        let t = call.f64("temperature").ok_or("set_temperature needs temperature")?;
                        self.write(node, ep, THERMOSTAT, if mode == 3 { 0x11 } else { 0x12 }, c(t))?;
                    }
                }
                _ => return Err(call.unsupported()),
            }
        }
        Ok(None)
    }
}

export_plugin!(Matter);
