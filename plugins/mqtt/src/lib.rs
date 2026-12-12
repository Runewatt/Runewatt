//! MQTT with Home Assistant-style discovery.
//!
//! Devices (or bridges like Zigbee2MQTT / Z-Wave JS UI) publish retained
//! `<prefix>/<component>/[<node>/]<object>/config` messages describing each
//! entity: which topics carry its state, which accept commands, and how to
//! read values (templates). This plugin keeps one broker connection, follows
//! those descriptions and turns them into Runewatt entities.

mod attributes;
mod discovery;
mod event_devices;
mod proto;
mod tpl;
mod triggers;

use proto::Packet;
use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, Trust, tls};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

const KEEPALIVE: u16 = 60;
const IO: Duration = Duration::from_secs(5);
const CONNECTION_ID: &str = "__runewatt_mqtt_connection";

/// Runewatt's built-in broker, reached in memory.
fn runewatt() -> String {
    "runewatt".into()
}

#[derive(Deserialize)]
struct Cfg {
    #[serde(default = "runewatt")]
    broker: String,
    #[serde(default)]
    tls: bool,
    ca_pem: Option<String>,
    username: Option<String>,
    password: Option<String>,
    #[serde(default = "prefix")]
    discovery_prefix: String,
    #[serde(default = "client")]
    client_id: String,
    #[serde(default)]
    trigger_topics: Vec<String>,
    #[serde(default = "status_topic")]
    status_topic: String,
    #[serde(default = "online")]
    birth_payload: String,
    #[serde(default = "offline")]
    will_payload: String,
    #[serde(default = "yes")]
    status_retain: bool,
}
fn status_topic() -> String {
    "homeassistant/status".into()
}
fn online() -> String {
    "online".into()
}
fn offline() -> String {
    "offline".into()
}
fn yes() -> bool {
    true
}
fn prefix() -> String {
    "homeassistant".into()
}
fn client() -> String {
    "runewatt".into()
}

/// HA's discovery abbreviations (the ones this plugin reads).
const ABBREV: &[(&str, &str)] = &[
    ("atype", "automation_type"),
    ("pl", "payload"),
    ("stype", "subtype"),
    ("act_t", "action_topic"),
    ("act_tpl", "action_template"),
    ("avty", "availability"),
    ("avty_mode", "availability_mode"),
    ("avty_t", "availability_topic"),
    ("avty_tpl", "availability_template"),
    ("bri_cmd_t", "brightness_command_topic"),
    ("bri_cmd_tpl", "brightness_command_template"),
    ("bri_scl", "brightness_scale"),
    ("bri_stat_t", "brightness_state_topic"),
    ("bri_val_tpl", "brightness_value_template"),
    ("clr_temp_cmd_t", "color_temp_command_topic"),
    ("clr_temp_cmd_tpl", "color_temp_command_template"),
    ("clr_temp_stat_t", "color_temp_state_topic"),
    ("clr_temp_val_tpl", "color_temp_value_template"),
    ("cmd_t", "command_topic"),
    ("cmd_tpl", "command_template"),
    ("cmps", "components"),
    ("cdevs", "child_devices"),
    ("curr_temp_t", "current_temperature_topic"),
    ("curr_temp_tpl", "current_temperature_template"),
    ("dev", "device"),
    ("dev_cla", "device_class"),
    ("ent_cat", "entity_category"),
    ("exp_aft", "expire_after"),
    ("ic", "icon"),
    ("json_attr_t", "json_attributes_topic"),
    ("json_attr_tpl", "json_attributes_template"),
    ("max_temp", "max_temp"),
    ("min_temp", "min_temp"),
    ("mode_cmd_t", "mode_command_topic"),
    ("mode_cmd_tpl", "mode_command_template"),
    ("mode_stat_t", "mode_state_topic"),
    ("mode_stat_tpl", "mode_state_template"),
    ("obj_id", "object_id"),
    ("off_dly", "off_delay"),
    ("on_cmd_type", "on_command_type"),
    ("opt", "optimistic"),
    ("o", "origin"),
    ("p", "platform"),
    ("migr_discvry", "migrate_discovery"),
    ("ops", "options"),
    ("ptrn", "pattern"),
    ("pct_cmd_t", "percentage_command_topic"),
    ("pct_cmd_tpl", "percentage_command_template"),
    ("pct_stat_t", "percentage_state_topic"),
    ("pct_val_tpl", "percentage_value_template"),
    ("pl_avail", "payload_available"),
    ("pl_cls", "payload_close"),
    ("pl_lock", "payload_lock"),
    ("pl_not_avail", "payload_not_available"),
    ("pl_off", "payload_off"),
    ("pl_on", "payload_on"),
    ("pl_open", "payload_open"),
    ("pl_prs", "payload_press"),
    ("pl_stop", "payload_stop"),
    ("pl_unlk", "payload_unlock"),
    ("pos_clsd", "position_closed"),
    ("pos_open", "position_open"),
    ("pos_t", "position_topic"),
    ("pos_tpl", "position_template"),
    ("set_pos_t", "set_position_topic"),
    ("set_pos_tpl", "set_position_template"),
    ("spd_rng_max", "speed_range_max"),
    ("spd_rng_min", "speed_range_min"),
    ("stat_cla", "state_class"),
    ("stat_clsd", "state_closed"),
    ("stat_closing", "state_closing"),
    ("stat_locked", "state_locked"),
    ("stat_off", "state_off"),
    ("stat_on", "state_on"),
    ("stat_open", "state_open"),
    ("stat_opening", "state_opening"),
    ("stat_t", "state_topic"),
    ("stat_tpl", "state_template"),
    ("stat_unlocked", "state_unlocked"),
    ("stat_val_tpl", "state_value_template"),
    ("sup_clrm", "supported_color_modes"),
    ("t", "topic"),
    ("temp_cmd_t", "temperature_command_topic"),
    ("temp_cmd_tpl", "temperature_command_template"),
    ("temp_hi_cmd_t", "temperature_high_command_topic"),
    ("temp_lo_cmd_t", "temperature_low_command_topic"),
    ("temp_stat_t", "temperature_state_topic"),
    ("temp_stat_tpl", "temperature_state_template"),
    ("temp_step", "temp_step"),
    ("uniq_id", "unique_id"),
    ("unit_of_meas", "unit_of_measurement"),
    ("val_tpl", "value_template"),
];
const DEV_ABBREV: &[(&str, &str)] = &[
    ("ids", "identifiers"),
    ("mf", "manufacturer"),
    ("mdl", "model"),
    ("sw", "sw_version"),
    ("hw", "hw_version"),
    ("sn", "serial_number"),
    ("sa", "suggested_area"),
    ("via_dev", "via_device"),
];

fn expand(v: &Value, table: &[(&str, &str)]) -> Value {
    match v {
        Value::Object(m) => {
            let mut out = runewatt_plugin_sdk::serde_json::Map::new();
            for (k, val) in m {
                let key = table.iter().find(|(a, _)| a == k).map(|(_, b)| b.to_string()).unwrap_or_else(|| k.clone());
                let val = match key.as_str() {
                    "device" => expand(val, DEV_ABBREV),
                    "availability" => {
                        Value::Array(val.as_array().into_iter().flatten().map(|x| expand(x, ABBREV)).collect())
                    }
                    _ => val.clone(),
                };
                out.insert(key, val);
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Expand abbreviations and the `~` base-topic shorthand.
fn normalize(raw: &Value) -> Value {
    let mut v = expand(raw, ABBREV);
    let base = v.get("~").and_then(Value::as_str).map(String::from);
    if let (Some(base), Some(m)) = (base, v.as_object_mut()) {
        let fix = |s: &str| {
            if let Some(r) = s.strip_prefix('~') {
                format!("{base}{r}")
            } else if let Some(r) = s.strip_suffix('~') {
                format!("{r}{base}")
            } else {
                s.to_string()
            }
        };
        for (k, val) in m.iter_mut() {
            if k.ends_with("topic")
                && let Some(s) = val.as_str()
            {
                *val = Value::String(fix(s));
            }
            if k == "availability" {
                for a in val.as_array_mut().into_iter().flatten() {
                    if let Some(s) = a.get("topic").and_then(Value::as_str) {
                        a["topic"] = Value::String(fix(s));
                    }
                }
            }
        }
    }
    v
}

fn s<'a>(c: &'a Value, k: &str) -> Option<&'a str> {
    c.get(k).and_then(Value::as_str)
}
/// Payload settings can be strings, numbers or booleans in discovery JSON.
fn p(c: &Value, k: &str, default: &str) -> String {
    c.get(k).map(tpl::text).unwrap_or_else(|| default.to_string())
}

struct Ent {
    component: String,
    cfg: Value,
    entity: Entity,
    /// role -> last raw value
    values: BTreeMap<String, String>,
    /// availability topic -> online?
    avail: BTreeMap<String, bool>,
    last_avail: Option<bool>,
    warned: bool,
    attributes: Value,
    warned_attributes: bool,
    expires_at: Option<u64>,
    off_at: Option<u64>,
    template_issues: Value,
}

impl Ent {
    fn role_value(&self, role: &str) -> Option<&str> {
        self.values.get(role).map(String::as_str)
    }

    fn expire_after(&self) -> Option<u64> {
        matches!(self.component.as_str(), "sensor" | "binary_sensor")
            .then(|| self.cfg["expire_after"].as_u64())
            .flatten()
            .filter(|s| *s > 0)
    }

    fn clear_readings(&mut self) {
        self.values.clear();
        self.attributes = json!({});
        self.expires_at = None;
        self.off_at = None;
    }

    fn state_received(&mut self, value: &str, now: u64) -> bool {
        if self.component == "binary_sensor" {
            let on = p(&self.cfg, "payload_on", "ON");
            if value != on && value != p(&self.cfg, "payload_off", "OFF") && value != "None" {
                return false;
            }
            self.off_at =
                (value == on).then(|| self.cfg["off_delay"].as_u64()).flatten().map(|s| now.saturating_add(s * 1000));
        }
        self.expires_at = self.expire_after().map(|s| now.saturating_add(s * 1000));
        true
    }

    fn advance(&mut self, now: u64) -> Result<()> {
        let off = self.off_at.is_some_and(|t| now >= t);
        let expired = self.expires_at.is_some_and(|t| now >= t);
        if off {
            self.off_at = None;
            self.values.insert("state".into(), p(&self.cfg, "payload_off", "OFF"));
        }
        if expired {
            self.expires_at = None;
        }
        if off || expired {
            self.render()?;
        }
        Ok(())
    }

    fn render(&mut self) -> Result<()> {
        let available = self.avail.is_empty()
            || match s(&self.cfg, "availability_mode").unwrap_or("latest") {
                "all" => self.avail.values().all(|v| *v),
                "any" => self.avail.values().any(|v| *v),
                _ => self.last_avail.unwrap_or(false),
            };
        if !available || (self.expire_after().is_some() && self.expires_at.is_none_or(|t| timers::now_ms() >= t)) {
            let mut attrs = json!({});
            self.add_template_issues(&mut attrs);
            self.entity.set("unavailable", attrs)?;
            return Ok(());
        }
        let c = &self.cfg;
        let st = self.role_value("state");
        let num = |r: &str| self.role_value(r).and_then(|v| v.trim().parse::<f64>().ok());
        let (state, attrs): (String, Value) = match self.component.as_str() {
            "sensor" => {
                let mut a = json!({});
                if let Some(u) = s(c, "unit_of_measurement") {
                    a["unit_of_measurement"] = json!(u);
                }
                if let Some(sc) = s(c, "state_class") {
                    a["state_class"] = json!(sc);
                }
                (st.unwrap_or("unknown").to_string(), a)
            }
            "number" => (
                num("state").filter(|n| n.is_finite()).map(|n| n.to_string()).unwrap_or_else(|| "unknown".into()),
                json!({"min":c["min"].as_f64().unwrap_or(1.0), "max":c["max"].as_f64().unwrap_or(100.0),
                    "step":c["step"].as_f64().unwrap_or(1.0), "mode":s(c,"mode").unwrap_or("auto")}),
            ),
            "select" => (
                st.filter(|v| {
                    c["options"].as_array().is_some_and(|options| options.iter().any(|o| o.as_str() == Some(v)))
                })
                .unwrap_or("unknown")
                .into(),
                json!({"options":c["options"]}),
            ),
            "text" => (
                st.unwrap_or("unknown").into(),
                json!({"min":c["min"].as_u64().unwrap_or(0),
                "max":c["max"].as_u64().unwrap_or(255), "mode":s(c,"mode").unwrap_or("text"), "pattern":c["pattern"]}),
            ),
            "binary_sensor" => {
                let on = p(c, "payload_on", "ON");
                let off = p(c, "payload_off", "OFF");
                (
                    match st {
                        Some(v) if v == on => "on",
                        Some(v) if v == off => "off",
                        _ => "unknown",
                    }
                    .into(),
                    json!({}),
                )
            }
            "switch" | "fan" => {
                let on = p(c, "state_on", &p(c, "payload_on", "ON"));
                let off = p(c, "state_off", &p(c, "payload_off", "OFF"));
                let state = match st {
                    Some(v) if v == on => "on",
                    Some(v) if v == off => "off",
                    _ => "unknown",
                };
                let mut a = json!({});
                if self.component == "fan" && c.get("percentage_command_topic").is_some() {
                    let (lo, hi) =
                        (c["speed_range_min"].as_f64().unwrap_or(1.0), c["speed_range_max"].as_f64().unwrap_or(100.0));
                    let pct = num("pct")
                        .map(|v| if v <= 0.0 { 0.0 } else { ((v - lo + 1.0) / (hi - lo + 1.0) * 100.0).round() });
                    a["percentage"] = json!(if state == "on" { pct.unwrap_or(100.0) } else { 0.0 });
                }
                (state.into(), a)
            }
            "light" if s(c, "schema") == Some("json") => {
                let v: Value =
                    st.and_then(|x| runewatt_plugin_sdk::serde_json::from_str(x).ok()).unwrap_or(Value::Null);
                let on = v["state"].as_str().map(|x| x.eq_ignore_ascii_case("ON"));
                let modes = light_modes(c);
                let mut a = json!({ "supported_color_modes": modes });
                if on == Some(true) {
                    let scale = c["brightness_scale"].as_f64().unwrap_or(255.0);
                    if let Some(b) = v["brightness"].as_f64() {
                        a["brightness"] = json!((b / scale * 255.0).round() as i64);
                    }
                    if let Some(m) = v["color_temp"].as_f64().filter(|m| *m > 0.0) {
                        a["color_temp_kelvin"] = json!((1_000_000.0 / m).round() as i64);
                    }
                    let cm = v["color_mode"].as_str().filter(|m| modes.contains(m)).unwrap_or(modes[0]);
                    a["color_mode"] = json!(cm);
                }
                (on.map(|o| if o { "on" } else { "off" }).unwrap_or("unknown").into(), a)
            }
            "light" => {
                let on = p(c, "state_on", &p(c, "payload_on", "ON"));
                let off = p(c, "state_off", &p(c, "payload_off", "OFF"));
                let modes = light_modes(c);
                let mut a = json!({ "supported_color_modes": modes });
                let state = match st {
                    Some(v) if v == on => "on",
                    Some(v) if v == off => "off",
                    _ => "unknown",
                };
                if state == "on" {
                    a["color_mode"] = json!(modes[0]);
                    if let Some(b) = num("bri") {
                        a["brightness"] =
                            json!((b / c["brightness_scale"].as_f64().unwrap_or(255.0) * 255.0).round() as i64);
                    }
                    if let Some(m) = num("ct").filter(|m| *m > 0.0) {
                        a["color_temp_kelvin"] = json!((1_000_000.0 / m).round() as i64);
                    }
                }
                (state.into(), a)
            }
            "cover" => {
                let mut a = json!({});
                let pos = num("pos").map(|v| {
                    let (o, cl) =
                        (c["position_open"].as_f64().unwrap_or(100.0), c["position_closed"].as_f64().unwrap_or(0.0));
                    ((v - cl) / (o - cl) * 100.0).round().clamp(0.0, 100.0) as i64
                });
                if let Some(pos) = pos {
                    a["current_position"] = json!(pos);
                }
                let state = match st {
                    Some(v) if v == p(c, "state_opening", "opening") => "opening",
                    Some(v) if v == p(c, "state_closing", "closing") => "closing",
                    Some(v) if v == p(c, "state_open", "open") => "open",
                    Some(v) if v == p(c, "state_closed", "closed") => "closed",
                    _ => match pos {
                        Some(0) => "closed",
                        Some(_) => "open",
                        None => "unknown",
                    },
                };
                (state.into(), a)
            }
            "lock" => (
                match st {
                    Some(v) if v == p(c, "state_locked", "LOCKED") => "locked",
                    Some(v) if v == p(c, "state_unlocked", "UNLOCKED") => "unlocked",
                    Some(v) if v == p(c, "state_jammed", "JAMMED") => "jammed",
                    Some(v) if v == p(c, "state_locking", "LOCKING") => "locking",
                    Some(v) if v == p(c, "state_unlocking", "UNLOCKING") => "unlocking",
                    _ => "unknown",
                }
                .into(),
                json!({}),
            ),
            "climate" => {
                let modes: Vec<String> = c["modes"]
                    .as_array()
                    .map(|m| m.iter().map(tpl::text).collect())
                    .unwrap_or_else(|| ["auto", "off", "cool", "heat", "dry", "fan_only"].map(String::from).to_vec());
                let mut a = json!({
                    "hvac_modes": modes,
                    "min_temp": c["min_temp"].as_f64().unwrap_or(7.0),
                    "max_temp": c["max_temp"].as_f64().unwrap_or(35.0),
                    "target_temp_step": c["temp_step"].as_f64().unwrap_or(0.5),
                });
                if let Some(t) = num("curr") {
                    a["current_temperature"] = json!(t);
                }
                if let Some(t) = num("temp") {
                    a["temperature"] = json!(t);
                }
                if let Some(act) = self.role_value("action") {
                    a["hvac_action"] = json!(act);
                }
                (self.role_value("mode").unwrap_or("unknown").to_string(), a)
            }
            "button" => ("unknown".into(), json!({})),
            _ => return Ok(()),
        };
        let mut attrs = attributes::merge(&self.attributes, attrs);
        self.add_template_issues(&mut attrs);
        self.entity.set(&state, attrs)?;
        Ok(())
    }

    fn add_template_issues(&self, attrs: &mut Value) {
        if self.template_issues.as_object().is_some_and(|m| !m.is_empty()) {
            attrs["mqtt_template_errors"] = self.template_issues.clone();
        }
    }
}

fn light_modes(c: &Value) -> Vec<&'static str> {
    let listed: Vec<&str> =
        c["supported_color_modes"].as_array().map(|m| m.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let ct = listed.contains(&"color_temp")
        || c["color_temp"].as_bool() == Some(true)
        || c.get("color_temp_command_topic").is_some();
    let bri = c["brightness"].as_bool() == Some(true)
        || c.get("brightness_command_topic").is_some()
        || listed.contains(&"brightness");
    if ct {
        vec!["color_temp"]
    } else if bri {
        vec!["brightness"]
    } else {
        vec!["onoff"]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PublishStage {
    Ack,
    Rec,
    Comp,
}

struct Conn {
    conn: TcpConn,
    buf: Vec<u8>,
    next_id: u16,
    pending: BTreeMap<u16, (Vec<u8>, u64)>,
    incoming_qos2: BTreeSet<u16>,
    outgoing: Option<(u16, PublishStage)>,
    birth_sent: bool,
    ping_since: Option<u64>,
}

impl Conn {
    fn packet_id(&mut self) -> Result<u16> {
        for _ in 0..u16::MAX {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1).max(1);
            if !self.pending.contains_key(&id) && self.outgoing.is_none_or(|(active, _)| active != id) {
                return Ok(id);
            }
        }
        bail!("too many pending MQTT packets")
    }
}

fn qos(config: &Value) -> Result<u8> {
    match config.get("qos") {
        None => Ok(0),
        Some(value) => value
            .as_u64()
            .filter(|q| *q <= 2)
            .map(|q| q as u8)
            .ok_or_else(|| Error::invalid("MQTT QoS must be 0, 1 or 2")),
    }
}

struct Mqtt {
    cfg: Cfg,
    status: Entity,
    auth_failed: bool,
    conn: Option<Conn>,
    ents: BTreeMap<String, Ent>,
    /// config topic -> unique id (so an empty retained config removes it)
    config_topics: BTreeMap<String, String>,
    /// Device discovery topic -> internal component keys (not MQTT subscription topics).
    envelopes: BTreeMap<String, BTreeSet<String>>,
    automation_topics: BTreeMap<String, BTreeMap<String, u8>>,
    /// state topic -> [(unique id, role, template key)]
    routes: BTreeMap<String, Vec<(String, String, Option<String>)>>,
    device_triggers: BTreeMap<String, Value>,
    trigger_devices: BTreeMap<String, event_devices::TriggerDevice>,
    warned_triggers: BTreeSet<String>,
    subscribed: BTreeMap<String, u8>,
    last_ping: u64,
    retry_at: u64,
}

impl Mqtt {
    fn open(&mut self) -> Result<()> {
        self.auth_failed = false;
        self.status.set("installed", json!({}))?;
        let (port, conn) = if self.cfg.tls {
            let trust = match &self.cfg.ca_pem {
                Some(ca) => Trust::CaPem(ca.clone()),
                None => Trust::TrustOnFirstUse,
            };
            let mut opts = tls(trust);
            if self.cfg.broker.parse::<std::net::IpAddr>().is_ok() {
                opts = opts.no_hostname();
            }
            (8883, TcpConn::connect_tls(&self.cfg.broker, 8883, opts, IO)?)
        } else {
            (1883, TcpConn::connect(&self.cfg.broker, 1883, IO)?)
        };
        conn.write(&proto::connect(
            &self.cfg.client_id,
            self.cfg.username.as_deref(),
            self.cfg.password.as_deref(),
            KEEPALIVE,
            (!self.cfg.status_topic.is_empty()).then_some((
                &self.cfg.status_topic,
                &self.cfg.will_payload,
                self.cfg.status_retain,
            )),
        ))?;
        let mut c = Conn {
            conn,
            buf: vec![],
            next_id: 1,
            pending: BTreeMap::new(),
            incoming_qos2: BTreeSet::new(),
            outgoing: None,
            birth_sent: false,
            ping_since: None,
        };
        let deadline = Instant::now() + IO;
        loop {
            match proto::parse(&mut c.buf)? {
                Some(Packet::ConnAck { code: 0 }) => break,
                Some(Packet::ConnAck { code }) => {
                    self.auth_failed = matches!(code, 4 | 5);
                    bail!("broker refused the connection: {}", proto::connack_text(code));
                }
                Some(_) => bail!("MQTT broker did not send CONNACK first"),
                None => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        bail!("MQTT broker sent no CONNACK within 5 seconds");
                    }
                    let chunk = c.conn.read(4096, left)?;
                    if chunk.is_empty() {
                        bail!("broker sent no CONNACK");
                    }
                    c.buf.extend(chunk);
                }
            }
        }
        info!("connected to MQTT broker {}:{port}", self.cfg.broker);
        self.conn = Some(c);
        self.subscribed.clear();
        self.reconcile_subscriptions()?;
        self.last_ping = timers::now_ms();
        Ok(())
    }

    fn subscribe(&mut self, topics: BTreeMap<String, u8>) -> Result<()> {
        let fresh: Vec<_> = topics.into_iter().filter(|(t, q)| self.subscribed.get(t) != Some(q)).collect();
        let Some(c) = self.conn.as_mut() else { return Ok(()) };
        for chunk in fresh.chunks(16) {
            let id = c.packet_id()?;
            c.conn.write(&proto::subscribe(id, chunk))?;
            c.pending.insert(id, (chunk.iter().map(|(_, q)| *q).collect(), timers::now_ms()));
        }
        self.subscribed.extend(fresh);
        Ok(())
    }

    fn publish(&mut self, topic: &str, payload: &str, qos: u8, deadline: Instant) -> Result<()> {
        if topic.is_empty()
            || topic.len() > u16::MAX as usize
            || topic.contains(['+', '#', '\0'])
            || topic.len() + payload.len() + 4 > proto::MAX_PACKET
        {
            return Err(Error::invalid("invalid or oversized MQTT command; nothing was sent"));
        }
        let result = self.publish_confirmed(topic, payload, qos, deadline);
        if let Err(e) = &result {
            self.on_disconnect(e);
        }
        result
    }

    fn publish_confirmed(&mut self, topic: &str, payload: &str, qos: u8, deadline: Instant) -> Result<()> {
        if Instant::now() >= deadline {
            bail!("MQTT command deadline exceeded; no further commands sent");
        }
        let c = self.conn.as_mut().ok_or("not connected to the MQTT broker")?;
        if qos == 0 {
            return c.conn.write(&proto::publish(topic, payload.as_bytes(), false));
        }
        let id = c.packet_id()?;
        c.outgoing = Some((id, if qos == 1 { PublishStage::Ack } else { PublishStage::Rec }));
        c.conn.write(&proto::publish_qos(topic, payload.as_bytes(), qos, id))?;
        // Acknowledgment is broker receipt, not device execution. Never retry a command
        // after an uncertain outcome or carry it into a fresh clean session.
        for _ in 0..8 {
            self.drain_wait(deadline.saturating_duration_since(Instant::now()))?;
            if self.conn.as_ref().is_some_and(|c| c.outgoing.is_none()) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        bail!("MQTT broker did not confirm the command; delivery is uncertain and was not retried")
    }

    fn drain(&mut self) -> Result<()> {
        self.drain_wait(Duration::ZERO)
    }

    fn drain_wait(&mut self, wait: Duration) -> Result<()> {
        let deadline = Instant::now() + wait;
        let mut reads = 0;
        // Bound work and process each accepted publication before parsing the next packet.
        for _ in 0..512 {
            let Some(c) = self.conn.as_mut() else { return Ok(()) };
            let Some(pk) = proto::parse(&mut c.buf)? else {
                if reads >= 64 {
                    break;
                }
                let left = if c.ping_since.is_some() || !c.pending.is_empty() || c.outgoing.is_some() {
                    deadline.saturating_duration_since(Instant::now())
                } else {
                    Duration::ZERO
                };
                let chunk = c.conn.read(64 * 1024, left)?;
                if chunk.is_empty() {
                    break;
                }
                c.buf.extend(chunk);
                reads += 1;
                continue;
            };
            match pk {
                Packet::Publish { topic, payload, qos, id, retained } => {
                    let mut deliver = true;
                    if let Some(id) = id {
                        if qos == 2 {
                            if c.incoming_qos2.len() >= 128 && !c.incoming_qos2.contains(&id) {
                                bail!("too many incomplete MQTT QoS 2 deliveries");
                            }
                            // Receiver method B: deliver once on PUBLISH, retain only its
                            // ID until PUBREL, acknowledge duplicates without replay.
                            deliver = c.incoming_qos2.insert(id);
                        }
                        c.conn.write(&proto::ack(if qos == 1 { 0x40 } else { 0x50 }, id))?;
                    }
                    if deliver && let Ok(payload) = std::str::from_utf8(&payload) {
                        self.on_message(&topic, payload, retained, qos)?;
                    }
                }
                Packet::PubRel { id } => {
                    c.incoming_qos2.remove(&id);
                    c.conn.write(&proto::ack(0x70, id))?;
                }
                Packet::PubRec { id } => {
                    if let Some((active, stage)) = c.outgoing
                        && active == id
                    {
                        if stage == PublishStage::Ack {
                            bail!("unexpected MQTT PUBREC");
                        }
                        c.outgoing = Some((id, PublishStage::Comp));
                        c.conn.write(&proto::ack(0x62, id))?;
                    }
                }
                Packet::PubAck { id } | Packet::PubComp { id } => {
                    if let Some((active, stage)) = c.outgoing
                        && active == id
                    {
                        let expected =
                            if matches!(pk, Packet::PubAck { .. }) { PublishStage::Ack } else { PublishStage::Comp };
                        if stage != expected {
                            bail!("unexpected MQTT publish acknowledgment");
                        }
                        c.outgoing = None;
                    }
                }
                Packet::PingResp => {
                    c.ping_since = None;
                }
                Packet::SubAck { id, granted } => {
                    let Some((requested, _)) = c.pending.remove(&id) else {
                        bail!("unexpected MQTT subscription acknowledgment");
                    };
                    if requested.is_empty()
                        || requested.len() != granted.len()
                        || requested.iter().zip(&granted).any(|(r, g)| g > r)
                    {
                        bail!("unexpected MQTT subscription acknowledgment");
                    }
                }
                Packet::UnsubAck { id } if c.pending.remove(&id).is_none_or(|(requested, _)| !requested.is_empty()) => {
                    bail!("unexpected MQTT unsubscribe acknowledgment");
                }
                _ => {}
            }
        }
        if let Some(c) = self.conn.as_mut() {
            if c.ping_since.is_some_and(|since| timers::now_ms().saturating_sub(since) >= 10_000) {
                bail!("MQTT broker did not answer a ping within 10 seconds");
            }
            if c.pending.values().any(|(_, since)| timers::now_ms().saturating_sub(*since) >= 10_000) {
                bail!("MQTT broker did not acknowledge subscriptions within 10 seconds");
            }
            if !c.birth_sent && c.pending.is_empty() {
                if !self.cfg.status_topic.is_empty() {
                    c.conn.write(&proto::publish(
                        &self.cfg.status_topic,
                        self.cfg.birth_payload.as_bytes(),
                        self.cfg.status_retain,
                    ))?;
                }
                c.birth_sent = true;
            }
            if c.birth_sent && c.pending.is_empty() && c.ping_since.is_none() {
                self.status.set("connected", json!({}))?;
            }
        }
        Ok(())
    }

    fn on_message(&mut self, topic: &str, payload: &str, retained: bool, qos: u8) -> Result<()> {
        let pre = format!("{}/", self.cfg.discovery_prefix);
        if let Some(rest) = topic.strip_prefix(&pre)
            && rest.ends_with("/config")
        {
            return self.on_config(topic, rest, payload);
        }
        // Retained state is useful for entities, but must not replay an old button press.
        if !retained && payload.len() <= 16 * 1024 {
            let data = json!({"topic":topic, "payload":payload, "qos":qos,
                "payload_json":runewatt_plugin_sdk::serde_json::from_str::<Value>(payload).unwrap_or(Value::Null)});
            if self
                .cfg
                .trigger_topics
                .iter()
                .chain(self.automation_topics.values().flat_map(|topics| topics.keys()))
                .any(|f| triggers::matches(f, topic))
            {
                runewatt_plugin_sdk::events::fire("mqtt_client_message", &data)?;
            }
            for (discovery, cfg) in &self.device_triggers {
                if !triggers::matches(s(cfg, "topic").unwrap_or(""), topic) {
                    continue;
                }
                let value = match s(cfg, "value_template") {
                    Some(t) => match tpl::render_message(t, payload, "value") {
                        Some((_, false)) => continue,
                        Some((v, true)) => v,
                        None => {
                            if self.warned_triggers.insert(discovery.clone()) {
                                warn!("MQTT device trigger on {discovery}: unsupported template or missing value");
                            }
                            continue;
                        }
                    },
                    None => payload.to_string(),
                };
                if s(cfg, "payload").is_some_and(|p| p != value) {
                    continue;
                }
                let mut event = data.clone();
                let (discovery, component) =
                    discovery.split_once('\0').map_or((discovery.as_str(), None), |(t, c)| (t, Some(c)));
                event["discovery_id"] = json!(discovery);
                if let Some(component) = component {
                    event["component_id"] = json!(component);
                }
                event["device_identifier"] = json!(triggers::device_identifier(cfg));
                event["type"] = cfg["type"].clone();
                event["subtype"] = cfg["subtype"].clone();
                if let Some(device) = triggers::device_identifier(cfg).and_then(|id| self.trigger_devices.get_mut(&id))
                {
                    event["entity_id"] = json!(device.entity.id);
                    event["domain"] = json!("mqtt");
                    event["device_trigger"] = json!(true);
                    device.attributes["event_type"] = cfg["type"].clone();
                    device.attributes["subtype"] = cfg["subtype"].clone();
                    let time = chrono::DateTime::from_timestamp_millis(timers::now_ms().min(i64::MAX as u64) as i64)
                        .unwrap_or(chrono::DateTime::UNIX_EPOCH)
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    device.entity.set(&time, device.attributes.clone())?;
                }
                runewatt_plugin_sdk::events::fire("mqtt_client_trigger", &event)?;
            }
        }
        let mut targets = self.routes.get(topic).cloned().unwrap_or_default();
        for (filter, routes) in &self.routes {
            if filter.contains(['+', '#']) && triggers::matches(filter, topic) {
                targets.extend(routes.iter().cloned());
            }
        }
        let mut touched = BTreeSet::new();
        for (uid, role, tpl_key) in targets {
            let Some(e) = self.ents.get_mut(&uid) else { continue };
            if let Some(avail_topic) = role.strip_prefix("avty:") {
                let (on, off, t) = availability_entry(&e.cfg, avail_topic);
                let v = match t {
                    Some(t) => match tpl::render(&t, payload) {
                        Some(v) => v,
                        None => continue,
                    },
                    None => payload.trim().to_string(),
                };
                if v == on {
                    e.avail.insert(avail_topic.to_string(), true);
                    e.last_avail = Some(true);
                } else if v == off {
                    e.avail.insert(avail_topic.to_string(), false);
                    e.last_avail = Some(false);
                }
                touched.insert(uid);
                continue;
            }
            let template = tpl_key.and_then(|k| s(&e.cfg, &k).map(String::from));
            let templated = template.is_some();
            let v = match template {
                Some(t) => match tpl::render_message(&t, payload, "value") {
                    Some((_, false)) => continue,
                    Some((v, true)) => v,
                    None => {
                        if !e.warned {
                            warn!("{}: template {t:?} isn't supported (or the value is missing)", e.entity.id);
                            e.warned = true;
                        }
                        continue;
                    }
                },
                None if e.component == "text" => payload.to_string(),
                None => payload.trim().to_string(),
            };
            // Presence guards deliberately return nothing for unrelated fields
            // on a shared state topic. This must not erase or refresh a reading.
            if templated && v.is_empty() && role != "attributes" && e.component != "text" {
                continue;
            }
            if role == "attributes" {
                let Some(attrs) = attributes::parse(&v) else {
                    if !e.warned_attributes {
                        warn!(
                            "{}: MQTT attributes need a JSON object within 8 KiB, 256 values and 16 levels",
                            e.entity.id
                        );
                        e.warned_attributes = true;
                    }
                    continue;
                };
                e.attributes = attrs;
            } else {
                if role == "state" && !e.state_received(&v, timers::now_ms()) {
                    continue;
                }
                e.values.insert(role, v);
            }
            touched.insert(uid);
        }
        for uid in touched {
            if let Some(e) = self.ents.get_mut(&uid) {
                e.render()?;
            }
        }
        Ok(())
    }

    fn on_config(&mut self, topic: &str, rest: &str, payload: &str) -> Result<()> {
        let migrating = runewatt_plugin_sdk::serde_json::from_str::<Value>(payload)
            .ok()
            .is_some_and(|v| v["migrate_discovery"] == true);
        self.on_config_inner(topic, rest, payload)?;
        self.sync_trigger_devices(migrating)?;
        self.reconcile_subscriptions()
    }

    fn on_config_inner(&mut self, topic: &str, rest: &str, payload: &str) -> Result<()> {
        let parts: Vec<&str> = rest.split('/').collect();
        if !(3..=4).contains(&parts.len()) || parts.iter().any(|s| s.is_empty()) {
            return Ok(());
        }
        let component = parts[0].to_string();
        if payload.trim().is_empty() {
            if component == "device" {
                for key in self.envelopes.remove(topic).unwrap_or_default() {
                    self.remove_config(&key, false)?;
                }
            } else {
                self.remove_config(topic, false)?;
            }
            return Ok(());
        }
        let raw: Value = match runewatt_plugin_sdk::serde_json::from_str(payload) {
            Ok(v) => v,
            Err(e) => {
                warn!("ignoring bad discovery config on {topic}: {e}");
                return Ok(());
            }
        };
        let cfg = normalize(&raw);
        if !cfg.is_object() {
            return Ok(());
        }
        if cfg["migrate_discovery"] == true {
            if component == "device" {
                for key in self.envelopes.remove(topic).unwrap_or_default() {
                    self.remove_config(&key, true)?;
                }
            } else {
                self.remove_config(topic, true)?;
            }
            return Ok(());
        }
        if component == "device" {
            return self.on_device_config(topic, &cfg);
        }
        self.apply_config(topic, &component, &parts[..parts.len() - 1].join("_"), cfg)
    }

    fn remove_config(&mut self, key: &str, migrating: bool) -> Result<()> {
        self.device_triggers.remove(key);
        self.warned_triggers.remove(key);
        if let Some(uid) = self.config_topics.remove(key) {
            self.unroute(&uid);
            if migrating {
                if let Some(e) = self.ents.get_mut(&uid) {
                    e.entity.unavailable()?;
                }
            } else if let Some(e) = self.ents.remove(&uid) {
                runewatt_plugin_sdk::entity::remove(&e.entity.id)?;
            }
        }
        Ok(())
    }

    fn on_device_config(&mut self, topic: &str, cfg: &Value) -> Result<()> {
        // Validate the entire envelope before removing or changing any current entities.
        let components = match discovery::components(cfg) {
            Ok(v) => v,
            Err(e) => {
                warn!("ignoring MQTT device config on {topic}: {e}");
                return Ok(());
            }
        };
        let mut keys = BTreeSet::new();
        let old_keys = self.envelopes.get(topic).cloned().unwrap_or_default();
        let mut trigger_keys = BTreeSet::new();
        for cfg in
            self.device_triggers.iter().filter(|(key, _)| !old_keys.contains(*key)).map(|(_, cfg)| cfg).chain(
                components.iter().filter(|c| c.platform == "device_automation").filter_map(|c| c.config.as_ref()),
            )
        {
            let key = (triggers::device_identifier(cfg), cfg["type"].to_string(), cfg["subtype"].to_string());
            if !trigger_keys.insert(key) {
                warn!("ignoring MQTT device config with duplicate trigger type/subtype on {topic}");
                return Ok(());
            }
        }
        let trigger_count = self.device_triggers.keys().filter(|k| !old_keys.contains(*k)).count()
            + components.iter().filter(|c| c.platform == "device_automation" && c.config.is_some()).count();
        if trigger_count > 256 {
            warn!("ignoring MQTT device config exceeding the device trigger limit on {topic}");
            return Ok(());
        }
        for c in &components {
            let key = format!("{topic}\0{}", c.id);
            if c.config.is_some() {
                keys.insert(key.clone());
            }
            if let Some(cfg) = &c.config {
                let uid = format!("{}:{}", c.platform, s(cfg, "unique_id").unwrap_or(""));
                if self.config_topics.iter().any(|(t, u)| u == &uid && t != &key) {
                    warn!("ignoring MQTT device config with a duplicate unique ID on {topic}");
                    return Ok(());
                }
            }
        }
        for key in self.envelopes.get(topic).cloned().unwrap_or_default().difference(&keys) {
            self.remove_config(key, false)?;
        }
        // The validated snapshot can rename or swap actions between component IDs.
        // Retire its old trigger definitions together so they cannot conflict mid-update.
        for key in &old_keys {
            self.device_triggers.remove(key);
            self.warned_triggers.remove(key);
        }
        for c in components {
            let key = format!("{topic}\0{}", c.id);
            if let Some(cfg) = c.config {
                if (c.platform == "device_automation" && self.config_topics.contains_key(&key))
                    || (c.platform != "device_automation" && self.device_triggers.contains_key(&key))
                {
                    self.remove_config(&key, false)?;
                }
                self.apply_config(&key, &c.platform, &c.id, cfg)?;
            } else {
                self.remove_config(&key, false)?;
            }
        }
        self.envelopes.insert(topic.into(), keys);
        Ok(())
    }

    fn apply_config(&mut self, topic: &str, component: &str, fallback_id: &str, cfg: Value) -> Result<()> {
        if let Err(e) = qos(&cfg) {
            warn!("ignoring invalid MQTT discovery on {topic}: {e}");
            return Ok(());
        }
        let component = component.to_string();
        if component == "device_automation" {
            if self.device_triggers.iter().any(|(key, existing)| {
                key != topic
                    && triggers::device_identifier(existing) == triggers::device_identifier(&cfg)
                    && existing["type"] == cfg["type"]
                    && existing["subtype"] == cfg["subtype"]
            }) {
                warn!("ignoring duplicate MQTT device trigger type/subtype on {topic}");
                return Ok(());
            }
            if triggers::valid_device(&cfg)
                && (self.device_triggers.len() < 256 || self.device_triggers.contains_key(topic))
            {
                if self.device_triggers.get(topic) != Some(&cfg) {
                    self.warned_triggers.remove(topic);
                    if let Some(t) = s(&cfg, "value_template")
                        && let Err(reason) = tpl::check(t)
                    {
                        warn!("MQTT device trigger on {topic}: template isn't supported: {reason}");
                        self.warned_triggers.insert(topic.into());
                    }
                }
                self.device_triggers.insert(topic.into(), cfg);
                return Ok(());
            }
            self.device_triggers.remove(topic);
            warn!("ignoring invalid or excess MQTT device trigger on {topic}");
            return Ok(());
        }
        if ![
            "sensor",
            "binary_sensor",
            "switch",
            "light",
            "cover",
            "lock",
            "fan",
            "climate",
            "button",
            "number",
            "select",
            "text",
        ]
        .contains(&component.as_str())
        {
            return Ok(());
        }
        if !valid_control(&component, &cfg) {
            warn!("ignoring invalid MQTT {component} config on {topic}");
            return Ok(());
        }
        let unique_id = s(&cfg, "unique_id").unwrap_or(fallback_id).to_string();
        if component == "sensor" && unique_id == CONNECTION_ID {
            warn!("ignoring MQTT discovery using the reserved connection sensor ID");
            return Ok(());
        }
        let uid = format!("{component}:{unique_id}");
        if self.config_topics.iter().any(|(t, u)| u == &uid && t != topic) {
            warn!("ignoring duplicate MQTT unique ID on {topic}");
            return Ok(());
        }
        if let Some(old) = self.config_topics.get(topic).filter(|old| **old != uid).cloned() {
            if let Some(e) = self.ents.remove(&old) {
                runewatt_plugin_sdk::entity::remove(&e.entity.id)?;
            }
            self.unroute(&old);
        }
        let refresh_metadata = self.ents.get(&uid).is_none_or(|e| e.cfg != cfg);
        if self.ents.contains_key(&uid) {
            if self.ents[&uid].component != component {
                return Ok(());
            }
            // Re-announced (bridges do this on restart): refresh the config, keep the entity.
            self.unroute(&uid);
            let e = self.ents.get_mut(&uid).unwrap();
            if e.cfg != cfg {
                e.clear_readings();
                e.avail.clear();
                e.last_avail = None;
                e.warned = false;
                e.warned_attributes = false;
            }
            e.cfg = cfg.clone();
        }
        if refresh_metadata {
            let dev = &cfg["device"];
            let dev_name = s(dev, "name").unwrap_or("");
            let name = match cfg.get("name") {
                Some(Value::String(n)) if !dev_name.is_empty() && !n.starts_with(dev_name) => format!("{dev_name} {n}"),
                Some(Value::String(n)) => n.clone(),
                _ => dev_name.to_string(),
            };
            let mut desc = EntityDescription::new(&component, &unique_id).name(if name.is_empty() {
                unique_id.clone()
            } else {
                name
            });
            if let Some(dc) = s(&cfg, "device_class") {
                desc = desc.device_class(dc);
            }
            if let Some(u) = s(&cfg, "unit_of_measurement") {
                desc = desc.unit(u);
            }
            if let Some(i) = s(&cfg, "icon") {
                desc = desc.icon(i);
            }
            if matches!(s(&cfg, "entity_category"), Some("diagnostic" | "config")) {
                desc = desc.diagnostic();
            }
            desc = desc.features(features(&component, &cfg));
            let ident = dev["identifiers"]
                .as_array()
                .and_then(|a| a.first())
                .map(tpl::text)
                .or_else(|| s(dev, "identifiers").map(String::from));
            if let Some(ident) = ident {
                let mut d = DeviceInfo::new(format!("mqtt:{ident}"), dev_name);
                if let Some(m) = s(dev, "manufacturer") {
                    d = d.manufacturer(m);
                }
                if let Some(m) = s(dev, "model") {
                    d = d.model(m);
                }
                if let Some(m) = s(dev, "sw_version") {
                    d = d.sw_version(m);
                }
                if let Some(m) = s(dev, "hw_version") {
                    d = d.hw_version(m);
                }
                if let Some(m) = s(dev, "serial_number") {
                    d = d.serial_number(m);
                }
                if let Some(a) = s(dev, "suggested_area") {
                    d = d.area(a);
                }
                if let Some(v) = s(dev, "via_device") {
                    d = d.via(format!("mqtt:{v}"));
                }
                desc = desc.device(&d);
            }
            let entity = Entity::register(desc, "unknown", json!({}))?;
            if let Some(e) = self.ents.get_mut(&uid) {
                e.entity = entity;
            } else {
                self.ents.insert(
                    uid.clone(),
                    Ent {
                        component: component.clone(),
                        cfg: cfg.clone(),
                        entity,
                        values: BTreeMap::new(),
                        avail: BTreeMap::new(),
                        last_avail: None,
                        warned: false,
                        attributes: json!({}),
                        warned_attributes: false,
                        expires_at: None,
                        off_at: None,
                        template_issues: json!({}),
                    },
                );
            }
        }
        self.config_topics.insert(topic.to_string(), uid.clone());

        // Route state topics to roles.
        let mut routes: Vec<(String, &str, Option<&str>)> = vec![];
        let mut add = |k: &str, role: &'static str, tk: Option<&'static str>| {
            if let Some(t) = s(&cfg, k) {
                routes.push((t.to_string(), role, tk));
            }
        };
        match component.as_str() {
            "fan" => {
                add("state_topic", "state", Some("state_value_template"));
                add("percentage_state_topic", "pct", Some("percentage_value_template"));
            }
            "light" if s(&cfg, "schema") == Some("json") => add("state_topic", "state", None),
            "light" => {
                add("state_topic", "state", Some("state_value_template"));
                add("brightness_state_topic", "bri", Some("brightness_value_template"));
                add("color_temp_state_topic", "ct", Some("color_temp_value_template"));
            }
            "cover" => {
                add("state_topic", "state", Some("value_template"));
                add("position_topic", "pos", Some("position_template"));
            }
            "climate" => {
                add("mode_state_topic", "mode", Some("mode_state_template"));
                add("temperature_state_topic", "temp", Some("temperature_state_template"));
                add("current_temperature_topic", "curr", Some("current_temperature_template"));
                add("action_topic", "action", Some("action_template"));
            }
            "button" => {}
            _ => add("state_topic", "state", Some("value_template")),
        }
        add("json_attributes_topic", "attributes", Some("json_attributes_template"));
        let mut avail: Vec<String> = cfg["availability"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| s(a, "topic").map(String::from))
            .collect();
        if let Some(t) = s(&cfg, "availability_topic") {
            avail.push(t.to_string());
        }
        for (t, role, tk) in routes {
            self.routes.entry(t.clone()).or_default().push((uid.clone(), role.to_string(), tk.map(String::from)));
        }
        for t in avail {
            self.ents.get_mut(&uid).unwrap().avail.entry(t.clone()).or_insert(false);
            self.routes.entry(t.clone()).or_default().push((uid.clone(), format!("avty:{t}"), None));
        }
        if let Some(e) = self.ents.get_mut(&uid) {
            if refresh_metadata {
                e.template_issues = tpl::issues(&cfg);
                if e.template_issues.as_object().is_some_and(|m| !m.is_empty()) {
                    warn!("{}: MQTT template syntax isn't supported: {}", e.entity.id, e.template_issues);
                    e.warned = true;
                }
            }
            e.render()?;
        }
        Ok(())
    }

    fn unroute(&mut self, uid: &str) {
        for v in self.routes.values_mut() {
            v.retain(|(u, _, _)| u != uid);
        }
        self.routes.retain(|_, v| !v.is_empty());
    }

    fn on_disconnect(&mut self, e: &Error) {
        let _ = self
            .status
            .set(if self.auth_failed { "needs_setup" } else { "unavailable" }, json!({"error":e.to_string()}));
        warn!("lost the MQTT broker: {e}; reconnecting in 15 s");
        self.conn = None;
        for e in self.ents.values_mut() {
            let mut attrs = json!({});
            e.add_template_issues(&mut attrs);
            let _ = e.entity.set("unavailable", attrs);
            e.avail.values_mut().for_each(|v| *v = false);
            e.last_avail = None;
            e.clear_readings();
        }
        self.retry_at = timers::now_ms() + 15_000;
        for device in self.trigger_devices.values_mut() {
            let mut attrs = json!({});
            if let Some(errors) = device.attributes.get("mqtt_template_errors") {
                attrs["mqtt_template_errors"] = errors.clone();
            }
            let _ = device.entity.set("unavailable", attrs);
        }
    }
}

fn availability_entry(cfg: &Value, topic: &str) -> (String, String, Option<String>) {
    let entry = cfg["availability"].as_array().into_iter().flatten().find(|a| s(a, "topic") == Some(topic));
    let src = entry.unwrap_or(cfg);
    let tk = if entry.is_some() { "value_template" } else { "availability_template" };
    (p(src, "payload_available", "online"), p(src, "payload_not_available", "offline"), s(src, tk).map(String::from))
}

fn features(component: &str, c: &Value) -> u32 {
    match component {
        "light" if light_modes(c)[0] != "onoff" => 32,
        "cover" => {
            let mut f = 0;
            if c.get("command_topic").is_some() {
                f |= 1 | 2;
                if c.get("payload_stop").is_none_or(|v| !v.is_null()) {
                    f |= 8;
                }
            }
            if c.get("set_position_topic").is_some() {
                f |= 4;
            }
            f
        }
        "fan" => (if c.get("percentage_command_topic").is_some() { 1 } else { 0 }) | 16 | 32,
        "climate" => {
            if c.get("temperature_command_topic").is_some() {
                1 | 128 | 256
            } else {
                128 | 256
            }
        }
        _ => 0,
    }
}

impl Plugin for Mqtt {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if cfg.client_id.is_empty()
            || cfg.client_id.len() > 65535
            || cfg.client_id.contains('\0')
            || cfg.username.as_ref().is_some_and(|s| s.len() > 65535 || s.contains('\0'))
            || cfg.password.as_ref().is_some_and(|s| s.len() > 65535)
            || (cfg.password.is_some() && cfg.username.is_none())
        {
            bail!("MQTT client ID and credentials must fit the protocol limits; a password needs a username");
        }
        if !cfg.status_topic.is_empty()
            && (cfg.status_topic.len() > 1024
                || cfg.status_topic.contains(['+', '#', '\0'])
                || cfg.birth_payload.len() > 16 * 1024
                || cfg.will_payload.len() > 16 * 1024)
        {
            bail!(
                "MQTT status needs a literal topic (up to 1024 bytes) and payloads up to 16 KiB; leave the topic empty to disable it"
            );
        }
        if cfg.trigger_topics.len() > 64 || cfg.trigger_topics.iter().any(|f| !triggers::valid_filter(f)) {
            bail!("Trigger topics must be valid MQTT topic filters (at most 64)");
        }
        ServiceDef::new("mqtt_client", "test_connection")
            .name("Test connection")
            .description("Check broker authentication, subscriptions and a ping reply without sending device commands.")
            .response(ResponseSupport::Optional)
            .register()?;
        let status = Entity::register(
            EntityDescription::new("sensor", CONNECTION_ID).name("MQTT connection").diagnostic(),
            "installed",
            json!({}),
        )?;
        let mut me = Mqtt {
            cfg,
            status,
            auth_failed: false,
            conn: None,
            ents: BTreeMap::new(),
            config_topics: BTreeMap::new(),
            envelopes: BTreeMap::new(),
            automation_topics: BTreeMap::new(),
            routes: BTreeMap::new(),
            device_triggers: BTreeMap::new(),
            trigger_devices: BTreeMap::new(),
            warned_triggers: BTreeSet::new(),
            subscribed: BTreeMap::new(),
            last_ping: 0,
            retry_at: 0,
        };
        runewatt_plugin_sdk::events::subscribe("runewatt_mqtt_topics")?;
        runewatt_plugin_sdk::events::fire("mqtt_client_subscription_request", &json!({}))?;
        if let Err(e) = me.open().and_then(|()| me.drain()) {
            me.on_disconnect(&e);
        }
        timers::every("poll", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        let now = timers::now_ms();
        if self.conn.is_none() {
            if now >= self.retry_at
                && let Err(e) = self.open()
            {
                self.on_disconnect(&e);
            }
            return Ok(());
        }
        if let Err(e) = self.drain() {
            self.on_disconnect(&e);
            return Ok(());
        }
        for e in self.ents.values_mut() {
            e.advance(timers::now_ms())?;
        }
        if now.saturating_sub(self.last_ping) >= (KEEPALIVE as u64 / 2) * 1000 {
            self.last_ping = now;
            if let Err(e) = self.ping() {
                self.on_disconnect(&e);
            }
        }
        Ok(())
    }

    fn on_event(&mut self, event: Event) -> Result<()> {
        if event.event_type != "runewatt_mqtt_topics" {
            return Ok(());
        }
        let source = s(&event.data, "source")
            .filter(|s| matches!(*s, "automation" | "script"))
            .ok_or("invalid MQTT subscription source")?;
        let topics = event.data["topics"].as_array().ok_or("MQTT topics must be a list")?;
        if topics.len() > 256 || topics.iter().any(|t| t.as_str().is_none_or(|s| !triggers::valid_filter(s))) {
            bail!("automations need at most 256 valid MQTT topic filters per source");
        }
        let mut topics: BTreeMap<String, u8> =
            topics.iter().filter_map(Value::as_str).map(|t| (t.to_string(), 0)).collect();
        if let Some(subscriptions) = event.data.get("subscriptions") {
            let subscriptions = subscriptions.as_object().ok_or("MQTT subscriptions must be an object")?;
            if subscriptions.len() != topics.len() || subscriptions.keys().any(|t| !topics.contains_key(t)) {
                bail!("MQTT subscription levels must match the topic list");
            }
            for (topic, value) in subscriptions {
                let level = value.as_u64().filter(|q| *q <= 2).ok_or("MQTT QoS must be 0, 1 or 2")?;
                topics.insert(topic.clone(), level as u8);
            }
        }
        self.automation_topics.insert(source.into(), topics);
        let result = self.reconcile_subscriptions();
        if let Err(e) = &result {
            self.on_disconnect(e);
        }
        result
    }

    fn shutdown(&mut self) {
        self.close_connection();
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("mqtt_client", "test_connection") {
            let result = self.test_connection();
            if let Err(e) = &result {
                self.on_disconnect(e);
            }
            return result.map(|()| Some(json!({"connected":true})));
        }
        self.handle_service_call(call)
    }
}

impl Mqtt {
    fn ping(&mut self) -> Result<()> {
        let c = self.conn.as_mut().ok_or("not connected to the MQTT broker")?;
        if c.ping_since.is_none() {
            c.conn.write(&proto::pingreq())?;
            c.ping_since = Some(timers::now_ms());
        }
        Ok(())
    }

    fn test_connection(&mut self) -> Result<()> {
        if self.conn.is_none() {
            self.open()?;
        }
        self.drain()?;
        self.status.set("installed", json!({}))?;
        self.ping()?;
        let deadline = Instant::now() + IO;
        // Discovery received during a read can create more subscriptions. Let their
        // acknowledgments settle too, within the same deadline and a bounded work budget.
        for _ in 0..8 {
            self.drain_wait(deadline.saturating_duration_since(Instant::now()))?;
            let c = self.conn.as_ref().ok_or("not connected to the MQTT broker")?;
            if c.ping_since.is_none() && c.pending.is_empty() && c.birth_sent {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        bail!("MQTT broker has not answered the connection test or acknowledged subscriptions")
    }

    fn reconcile_subscriptions(&mut self) -> Result<()> {
        let pre = &self.cfg.discovery_prefix;
        let mut wanted = BTreeMap::from([(format!("{pre}/+/+/config"), 0), (format!("{pre}/+/+/+/config"), 0)]);
        for topic in &self.cfg.trigger_topics {
            wanted.entry(topic.clone()).or_insert(0);
        }
        for (topic, qos) in self.automation_topics.values().flat_map(|topics| topics.iter()) {
            let level = wanted.entry(topic.clone()).or_insert(0);
            *level = (*level).max(*qos);
        }
        for (topic, routes) in &self.routes {
            let level = routes
                .iter()
                .filter_map(|(uid, _, _)| self.ents.get(uid))
                .map(|e| qos(&e.cfg).unwrap_or(0))
                .max()
                .unwrap_or(0);
            let entry = wanted.entry(topic.clone()).or_insert(0);
            *entry = (*entry).max(level);
        }
        for config in self.device_triggers.values() {
            if let Some(topic) = s(config, "topic") {
                let entry = wanted.entry(topic.to_string()).or_insert(0);
                *entry = (*entry).max(qos(config)?);
            }
        }
        let obsolete: Vec<_> = self.subscribed.keys().filter(|t| !wanted.contains_key(*t)).cloned().collect();
        if let Some(c) = self.conn.as_mut() {
            for chunk in obsolete.chunks(16) {
                let id = c.packet_id()?;
                // Same MQTT string encoding as SUBSCRIBE, without a requested QoS byte.
                let mut body = id.to_be_bytes().to_vec();
                for topic in chunk {
                    body.extend((topic.len() as u16).to_be_bytes());
                    body.extend(topic.as_bytes());
                }
                c.conn.write(&proto::packet(0xa2, body))?;
                c.pending.insert(id, (vec![], timers::now_ms()));
            }
        }
        for topic in obsolete {
            self.subscribed.remove(&topic);
        }
        self.subscribe(wanted)
    }

    fn close_connection(&mut self) {
        if let Some(c) = self.conn.take() {
            let offline = self.cfg.status_topic.is_empty()
                || c.conn
                    .write(&proto::publish(
                        &self.cfg.status_topic,
                        self.cfg.will_payload.as_bytes(),
                        self.cfg.status_retain,
                    ))
                    .is_ok();
            // If publishing failed, close without DISCONNECT so the broker still sends the will.
            if offline {
                let _ = c.conn.write(&[0xe0, 0]);
            }
        }
    }

    fn handle_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let targets: Vec<String> =
            self.ents.iter().filter(|(_, e)| call.entity_ids.contains(&e.entity.id)).map(|(k, _)| k.clone()).collect();
        if targets.is_empty() {
            return Err(call.unsupported());
        }
        if targets.iter().any(|uid| !self.config_topics.values().any(|active| active == uid)) {
            bail!("MQTT discovery migration is in progress; wait for the replacement configuration");
        }
        let deadline = Instant::now() + IO;
        for uid in targets {
            let e = self.ents.get(&uid).ok_or("MQTT entity changed during the command")?;
            let c = e.cfg.clone();
            let comp = e.component.clone();
            let cmd_t = s(&c, "command_topic").map(String::from);
            let cmd_tpl = s(&c, "command_template");
            let mut out: Vec<(String, String)> = vec![];
            let need =
                |t: Option<String>, what: &str| t.ok_or_else(|| Error::msg(format!("{} has no {what}", e.entity.id)));
            match (comp.as_str(), call.service.as_str()) {
                ("number", "set_value") => {
                    let value = call.f64("value").filter(|v| v.is_finite()).ok_or("set_value needs a finite value")?;
                    let min = c["min"].as_f64().unwrap_or(1.0);
                    let max = c["max"].as_f64().unwrap_or(100.0);
                    let step = c["step"].as_f64().unwrap_or(1.0);
                    let steps = (value - min) / step;
                    if value < min
                        || value > max
                        || step <= 0.0
                        || !steps.is_finite()
                        || (steps - steps.round()).abs() > 1e-6
                    {
                        bail!("value must fit the advertised range and step");
                    }
                    out.push((need(cmd_t, "command topic")?, control_command(cmd_tpl, &value.to_string())?));
                }
                ("select", "select_option") => {
                    let option = call.str("option").ok_or("select_option needs option")?;
                    if !c["options"]
                        .as_array()
                        .is_some_and(|options| options.iter().any(|o| o.as_str() == Some(option)))
                    {
                        bail!("option must be one of the advertised choices");
                    }
                    out.push((need(cmd_t, "command topic")?, control_command(cmd_tpl, option)?));
                }
                ("text", "set_value") => {
                    let value = call.str("value").ok_or("set_value needs text")?;
                    let len = value.chars().count() as u64;
                    if len < c["min"].as_u64().unwrap_or(0) || len > c["max"].as_u64().unwrap_or(255) {
                        bail!("text must fit the advertised length limits");
                    }
                    if let Some(pattern) = s(&c, "pattern") {
                        let re =
                            regex_lite::Regex::new(pattern).map_err(|_| Error::invalid("unsupported text pattern"))?;
                        if !re.is_match(value) {
                            bail!("text does not match the advertised pattern");
                        }
                    }
                    out.push((need(cmd_t, "command topic")?, control_command(cmd_tpl, value)?));
                }
                ("switch" | "fan" | "light", "turn_on" | "turn_off")
                    if !(comp == "light" && s(&c, "schema") == Some("json")) =>
                {
                    let on = call.service == "turn_on";
                    let payload = if on { p(&c, "payload_on", "ON") } else { p(&c, "payload_off", "OFF") };
                    let topic = need(cmd_t.clone(), "command topic")?;
                    if comp == "light" && on {
                        let scale = c["brightness_scale"].as_f64().unwrap_or(255.0);
                        if let (Some(b), Some(bt)) = (call.f64("brightness"), s(&c, "brightness_command_topic")) {
                            out.push((
                                bt.into(),
                                control_command(
                                    s(&c, "brightness_command_template"),
                                    &format!("{}", (b / 255.0 * scale).round() as i64),
                                )?,
                            ));
                        }
                        if let (Some(k), Some(ct)) = (call.f64("color_temp_kelvin"), s(&c, "color_temp_command_topic"))
                        {
                            out.push((
                                ct.into(),
                                control_command(
                                    s(&c, "color_temp_command_template"),
                                    &format!("{}", (1_000_000.0 / k).round() as i64),
                                )?,
                            ));
                        }
                        if !out.is_empty() && s(&c, "on_command_type") == Some("brightness") {
                            // device turns on from the brightness command alone
                        } else {
                            out.insert(0, (topic, control_command(cmd_tpl, &payload)?));
                        }
                    } else {
                        out.push((topic, control_command(cmd_tpl, &payload)?));
                    }
                    if comp == "fan"
                        && on
                        && let (Some(pct), Some(pt)) = (call.f64("percentage"), s(&c, "percentage_command_topic"))
                    {
                        out.push((pt.into(), fan_speed(&c, pct)?));
                    }
                }
                ("light", "turn_on" | "turn_off") => {
                    let mut body = json!({ "state": if call.service == "turn_on" { "ON" } else { "OFF" } });
                    if call.service == "turn_on" {
                        let scale = c["brightness_scale"].as_f64().unwrap_or(255.0);
                        if let Some(b) = call.f64("brightness") {
                            body["brightness"] = json!((b / 255.0 * scale).round() as i64);
                        }
                        if let Some(k) = call.f64("color_temp_kelvin") {
                            body["color_temp"] = json!((1_000_000.0 / k).round() as i64);
                        }
                    }
                    if let Some(t) = call.f64("transition") {
                        body["transition"] = json!(t);
                    }
                    out.push((need(cmd_t, "command topic")?, body.to_string()));
                }
                ("fan", "set_percentage") => {
                    let pct = call.f64("percentage").ok_or("set_percentage needs percentage")?;
                    if pct <= 0.0 {
                        out.push((
                            need(cmd_t, "command topic")?,
                            control_command(cmd_tpl, &p(&c, "payload_off", "OFF"))?,
                        ));
                    } else {
                        out.push((
                            need(s(&c, "percentage_command_topic").map(String::from), "percentage topic")?,
                            fan_speed(&c, pct)?,
                        ));
                    }
                }
                ("cover", "open_cover") => {
                    out.push((need(cmd_t, "command topic")?, control_command(cmd_tpl, &p(&c, "payload_open", "OPEN"))?))
                }
                ("cover", "close_cover") => out
                    .push((need(cmd_t, "command topic")?, control_command(cmd_tpl, &p(&c, "payload_close", "CLOSE"))?)),
                ("cover", "stop_cover") => {
                    out.push((need(cmd_t, "command topic")?, control_command(cmd_tpl, &p(&c, "payload_stop", "STOP"))?))
                }
                ("cover", "set_cover_position") => {
                    let pos = call.f64("position").ok_or("set_cover_position needs position")?;
                    let (o, cl) =
                        (c["position_open"].as_f64().unwrap_or(100.0), c["position_closed"].as_f64().unwrap_or(0.0));
                    let raw = format!("{}", (cl + (o - cl) * pos / 100.0).round() as i64);
                    out.push((
                        need(s(&c, "set_position_topic").map(String::from), "set position topic")?,
                        control_command_input(s(&c, "set_position_template"), &raw, "position")?,
                    ));
                }
                ("lock", "lock") => {
                    out.push((need(cmd_t, "command topic")?, control_command(cmd_tpl, &p(&c, "payload_lock", "LOCK"))?))
                }
                ("lock", "unlock") => out.push((
                    need(cmd_t, "command topic")?,
                    control_command(cmd_tpl, &p(&c, "payload_unlock", "UNLOCK"))?,
                )),
                ("button", "press") => out
                    .push((need(cmd_t, "command topic")?, control_command(cmd_tpl, &p(&c, "payload_press", "PRESS"))?)),
                ("climate", "set_hvac_mode") => {
                    let m = call.str("hvac_mode").ok_or("set_hvac_mode needs hvac_mode")?.to_string();
                    out.push((
                        need(s(&c, "mode_command_topic").map(String::from), "mode command topic")?,
                        control_command(s(&c, "mode_command_template"), &m)?,
                    ));
                }
                ("climate", "set_temperature") => {
                    if let Some(m) = call.str("hvac_mode").map(String::from)
                        && let Some(t) = s(&c, "mode_command_topic")
                    {
                        out.push((t.into(), control_command(s(&c, "mode_command_template"), &m)?));
                    }
                    let t = call.f64("temperature").ok_or("set_temperature needs temperature")?;
                    out.push((
                        need(s(&c, "temperature_command_topic").map(String::from), "temperature command topic")?,
                        control_command(s(&c, "temperature_command_template"), &tpl::text(&json!(t)))?,
                    ));
                }
                _ => return Err(call.unsupported()),
            }
            for (t, payload) in out {
                self.publish(&t, &payload, qos(&c)?, deadline)?;
            }
            if matches!(comp.as_str(), "number" | "select" | "text")
                && (s(&c, "state_topic").is_none() || c["optimistic"] == true)
            {
                let value = if comp == "number" {
                    call.f64("value").unwrap().to_string()
                } else {
                    call.str(if comp == "select" { "option" } else { "value" }).unwrap().to_string()
                };
                let Some(e) = self.ents.get_mut(&uid).filter(|e| e.cfg == c) else { continue };
                e.values.insert("state".into(), value);
                e.render()?;
            }
        }
        Ok(None)
    }
}

fn control_command(template: Option<&str>, value: &str) -> Result<String> {
    control_command_input(template, value, "value")
}

fn control_command_input(template: Option<&str>, value: &str, input: &str) -> Result<String> {
    match template {
        Some(t) => tpl::render_input(t, value, input)
            .ok_or_else(|| Error::invalid("unsupported or invalid MQTT command template; nothing was sent")),
        None => Ok(value.to_string()),
    }
}

fn valid_control(component: &str, cfg: &Value) -> bool {
    if cfg.as_object().is_some_and(|m| m.iter().any(|(k, v)| k.ends_with("template") && !v.is_string()))
        || cfg["availability"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|a| a.get("value_template").is_some_and(|v| !v.is_string()))
    {
        return false;
    }
    if cfg.get("json_attributes_topic").is_some_and(|v| v.as_str().is_none_or(|s| !triggers::valid_filter(s)))
        || cfg.get("json_attributes_template").is_some_and(|v| !v.is_string())
        || ["expire_after", "off_delay"]
            .iter()
            .any(|key| cfg.get(key).is_some_and(|v| v.as_u64().and_then(|s| s.checked_mul(1000)).is_none()))
    {
        return false;
    }
    if !matches!(component, "number" | "select" | "text") {
        return true;
    }
    if s(cfg, "command_topic").is_none_or(|t| t.is_empty() || t.contains(['+', '#', '\0'])) {
        return false;
    }
    match component {
        "number" => {
            let min = cfg["min"].as_f64().unwrap_or(1.0);
            let max = cfg["max"].as_f64().unwrap_or(100.0);
            let step = cfg["step"].as_f64().unwrap_or(1.0);
            ["min", "max", "step"].iter().all(|k| cfg.get(k).is_none_or(Value::is_number)) && min <= max && step > 0.0
        }
        "select" => cfg["options"].as_array().is_some_and(|options| {
            !options.is_empty()
                && options.len() <= 256
                && options.iter().all(Value::is_string)
                && options.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>().len() == options.len()
        }),
        _ => {
            let min = cfg["min"].as_u64().unwrap_or(0);
            let max = cfg["max"].as_u64().unwrap_or(255);
            ["min", "max"].iter().all(|k| cfg.get(k).is_none_or(Value::is_u64))
                && min <= max
                && max <= 255
                && cfg
                    .get("pattern")
                    .is_none_or(|p| p.as_str().is_some_and(|s| s.len() <= 1024 && regex_lite::Regex::new(s).is_ok()))
        }
    }
}

fn fan_speed(c: &Value, pct: f64) -> Result<String> {
    let (lo, hi) = (c["speed_range_min"].as_f64().unwrap_or(1.0), c["speed_range_max"].as_f64().unwrap_or(100.0));
    let v = (lo - 1.0 + pct / 100.0 * (hi - lo + 1.0)).round().clamp(lo, hi);
    control_command(s(c, "percentage_command_template"), &format!("{}", v as i64))
}

export_plugin!(Mqtt);
