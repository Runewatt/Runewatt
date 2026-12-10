//! Tasmota, and Tasmota-compatible firmware such as OpenBeken, over MQTT with Tasmota's own
//! discovery.
//!
//! Each device publishes a retained `tasmota/discovery/<MAC>/config` (what it is: relays,
//! light channels, shutters, topics) and `tasmota/discovery/<MAC>/sensors` (its sensors'
//! readings). From there the plugin follows `stat/<topic>/RESULT`, `stat/<topic>/POWER<n>`,
//! `tele/<topic>/STATE`, `tele/<topic>/SENSOR` and `tele/<topic>/LWT` (all built from the
//! device's full topic pattern), and sends `cmnd/<topic>/POWER<n>`, `Dimmer`, `CT`,
//! `HSBColor`, `Color` and `Shutter...` commands. Devices that don't use MQTT can be listed by
//! address instead: they're polled with `/cm?cmnd=Status 0` and commanded with `/cm?cmnd=`.
//! The parsing lives in [`tasmota`], with no host calls, so it's unit-tested natively.

mod proto;
mod tasmota;

use proto::Packet;
use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, Trust, tls};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use tasmota::{CMND, Discovered, Kind, Map, Output, STAT, TELE};

const KEEPALIVE: u16 = 60;
const IO: Duration = Duration::from_secs(5);
const DISCOVERY: &str = "tasmota/discovery/";
/// Polls in a row an HTTP device can miss before it shows as unavailable.
const MISSES: u32 = 3;

/// Runewatt's built-in broker, reached in memory.
fn runewatt() -> String {
    "runewatt".into()
}
fn client() -> String {
    "runewatt-tasmota".into()
}
fn default_poll() -> u64 {
    10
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
    #[serde(default = "client")]
    client_id: String,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    web_password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}

/// How a device is reached.
enum Link {
    Mqtt,
    Http { host: String, misses: u32 },
}

struct Out {
    def: Output,
    entity: Entity,
}

struct Sensor {
    entity: Entity,
    last: Option<(String, Value)>,
}

struct Device {
    d: Discovered,
    link: Link,
    info: DeviceInfo,
    outs: BTreeMap<String, Out>,
    sensors: BTreeMap<String, Sensor>,
    /// Power, light and shutter state, laid over from every message.
    state: Map,
    online: bool,
}

fn device_info(d: &Discovered) -> DeviceInfo {
    let mut i =
        DeviceInfo::new(format!("tasmota:{}", d.mac), &d.name).manufacturer("Tasmota").mac(tasmota::mac_colons(&d.mac));
    if !d.model.is_empty() {
        i = i.model(&d.model);
    }
    if !d.sw.is_empty() {
        i = i.sw_version(&d.sw);
    }
    i
}

fn json_object(payload: &str) -> Option<Value> {
    serde_json::from_str::<Value>(payload).ok().filter(Value::is_object)
}

impl Device {
    fn new(d: Discovered, link: Link) -> Device {
        Device {
            info: device_info(&d),
            d,
            link,
            outs: BTreeMap::new(),
            sensors: BTreeMap::new(),
            state: Map::new(),
            online: true,
        }
    }

    fn is_mqtt(&self) -> bool {
        matches!(self.link, Link::Mqtt)
    }

    /// Register the relays, lights and shutters the device has now, and drop the ones it
    /// no longer has.
    fn sync_outputs(&mut self) -> Result<()> {
        let defs: BTreeMap<String, Output> =
            tasmota::outputs(&self.d).into_iter().map(|o| (o.key.clone(), o)).collect();
        let stale: Vec<String> = self
            .outs
            .iter()
            .filter(|(k, o)| defs.get(*k).is_none_or(|d| d.kind != o.def.kind || d.index != o.def.index))
            .map(|(k, _)| k.clone())
            .collect();
        for k in stale {
            if let Some(o) = self.outs.remove(&k) {
                runewatt_plugin_sdk::entity::remove(&o.entity.id)?;
            }
        }
        for (k, def) in defs {
            if self.outs.contains_key(&k) {
                continue;
            }
            let mut desc = EntityDescription::new(def.kind.domain(), format!("{}_{k}", self.d.mac))
                .name(&def.name)
                .device(&self.info);
            if let Kind::Cover(_) = def.kind {
                desc = desc.features(tasmota::COVER_FEATURES);
            }
            let entity = Entity::register(desc, "unknown", json!({}))?;
            self.outs.insert(k, Out { def, entity });
        }
        self.render()
    }

    fn render(&mut self) -> Result<()> {
        if !self.online {
            for o in self.outs.values_mut() {
                o.entity.unavailable()?;
            }
            for s in self.sensors.values_mut() {
                s.entity.unavailable()?;
            }
            return Ok(());
        }
        let (on, off) = (self.d.on.clone(), self.d.off.clone());
        for o in self.outs.values_mut() {
            let power = tasmota::power(&self.state, o.def.index, &on, &off);
            let (state, attrs) = match &o.def.kind {
                Kind::Switch => (
                    match power {
                        Some(true) => "on",
                        Some(false) => "off",
                        None => "unknown",
                    },
                    json!({}),
                ),
                Kind::Light(l) => tasmota::light_state(l, power, &self.state),
                Kind::Cover(inverted) => {
                    let (s, pos) = tasmota::cover_state(&self.state, o.def.index, *inverted);
                    (s, pos.map_or(json!({}), |p| json!({ "current_position": p })))
                }
            };
            o.entity.set(state, attrs)?;
        }
        for s in self.sensors.values_mut() {
            if let Some((state, attrs)) = &s.last {
                s.entity.set(state, attrs.clone())?;
            }
        }
        Ok(())
    }

    /// A `RESULT`, `STATE` or `StatusSTS` object.
    fn apply_state(&mut self, v: &Value) -> Result<()> {
        if tasmota::merge_state(&mut self.state, v) { self.render() } else { Ok(()) }
    }

    /// A `SENSOR`, `StatusSNS` or discovery `sn` object.
    fn apply_sensors(&mut self, sn: &Value) -> Result<()> {
        // Shutter positions come with the sensors too.
        self.apply_state(sn)?;
        for r in tasmota::readings(sn) {
            if !self.sensors.contains_key(&r.key) {
                let mut desc = EntityDescription::new("sensor", format!("{}_sensor_{}", self.d.mac, r.key))
                    .name(&r.name)
                    .device(&self.info)
                    .device_class(r.class);
                if !r.unit.is_empty() {
                    desc = desc.unit(&r.unit);
                }
                if !r.state_class.is_empty() {
                    desc = desc.state_class(r.state_class);
                }
                if r.diagnostic {
                    desc = desc.diagnostic();
                }
                let entity = Entity::register(desc, "unknown", json!({}))?;
                self.sensors.insert(r.key.clone(), Sensor { entity, last: None });
            }
            let mut a = json!({ "device_class": r.class });
            if !r.unit.is_empty() {
                a["unit_of_measurement"] = json!(r.unit);
            }
            if !r.state_class.is_empty() {
                a["state_class"] = json!(r.state_class);
            }
            let s = self.sensors.get_mut(&r.key).expect("registered");
            let value = tasmota::number(r.value);
            if self.online {
                s.entity.set(&value, a.clone())?;
            }
            s.last = Some((value, a));
        }
        Ok(())
    }

    /// Something under `stat/<topic>/`.
    fn on_stat(&mut self, suffix: &str, payload: &str) -> Result<()> {
        let obj = json_object(payload);
        if let (Some(n), None) = (suffix.strip_prefix("POWER"), &obj) {
            let n = if n.is_empty() { Some(1) } else { n.parse::<usize>().ok() };
            if let Some(n) = n {
                self.state.insert(format!("POWER{n}"), json!(payload.trim()));
                return self.render();
            }
            return Ok(());
        }
        let Some(v) = obj else { return Ok(()) };
        match suffix {
            "STATUS10" | "STATUS8" => self.apply_sensors(&v["StatusSNS"]),
            "STATUS11" => self.apply_state(&v["StatusSTS"]),
            // RESULT, or with SetOption4 on, a topic named after the command.
            _ => self.apply_state(&v),
        }
    }

    /// Something under `tele/<topic>/`. True when the device just came back online.
    fn on_tele(&mut self, suffix: &str, payload: &str) -> Result<bool> {
        match suffix {
            "LWT" => {
                let p = payload.trim();
                let online = if p.eq_ignore_ascii_case(&self.d.online) {
                    true
                } else if p.eq_ignore_ascii_case(&self.d.offline) {
                    false
                } else {
                    return Ok(false);
                };
                let back = online && !self.online;
                if online != self.online {
                    info!("{} is {}", self.d.name, if online { "online" } else { "offline" });
                }
                self.online = online;
                self.render()?;
                Ok(back)
            }
            "STATE" => json_object(payload).map_or(Ok(()), |v| self.apply_state(&v)).map(|_| false),
            "SENSOR" => json_object(payload).map_or(Ok(()), |v| self.apply_sensors(&v)).map(|_| false),
            _ => Ok(false),
        }
    }

    fn remove(self) -> Result<()> {
        for o in self.outs.into_values() {
            runewatt_plugin_sdk::entity::remove(&o.entity.id)?;
        }
        for s in self.sensors.into_values() {
            runewatt_plugin_sdk::entity::remove(&s.entity.id)?;
        }
        Ok(())
    }
}

/// `GET http://<host>/cm?cmnd=<line>`, signed in as `admin` when there's a web password.
fn http_command(host: &str, password: &str, line: &str) -> Result<Value> {
    let mut r = Request::get(format!("http://{host}/cm")).timeout(IO);
    if !password.is_empty() {
        r = r.query("user", "admin").query("password", password);
    }
    let resp = r.query("cmnd", line).send_lan(Trust::PublicRoots)?;
    if resp.status == 401 {
        bail!("{host} has a web password: enter it in the plugin's settings");
    }
    let v: Value = resp.error_for_status()?.json()?;
    if let Some(w) = v["WARNING"].as_str() {
        bail!("{host}: {w}");
    }
    Ok(v)
}

struct Conn {
    conn: TcpConn,
    buf: Vec<u8>,
    next_id: u16,
}

struct Tasmota {
    cfg: Cfg,
    conn: Option<Conn>,
    /// By MAC (twelve uppercase hex digits).
    devices: BTreeMap<String, Device>,
    /// `sensors` messages that came before their device's `config`.
    pending: BTreeMap<String, Value>,
    subscribed: BTreeSet<String>,
    last_ping: u64,
    retry_at: u64,
    /// Addresses that haven't answered yet.
    hosts_todo: Vec<String>,
}

impl Tasmota {
    fn mqtt_on(&self) -> bool {
        !self.cfg.broker.trim().is_empty()
    }

    fn open(&mut self) -> Result<()> {
        let broker = self.cfg.broker.trim().to_string();
        let (port, conn) = if self.cfg.tls {
            let trust = match &self.cfg.ca_pem {
                Some(ca) => Trust::CaPem(ca.clone()),
                None => Trust::TrustOnFirstUse,
            };
            let mut opts = tls(trust);
            if broker.parse::<std::net::IpAddr>().is_ok() {
                opts = opts.no_hostname();
            }
            (8883, TcpConn::connect_tls(&broker, 8883, opts, IO)?)
        } else {
            (1883, TcpConn::connect(&broker, 1883, IO)?)
        };
        conn.write(&proto::connect(
            &self.cfg.client_id,
            self.cfg.username.as_deref().filter(|u| !u.is_empty()),
            self.cfg.password.as_deref().filter(|p| !p.is_empty()),
            KEEPALIVE,
        ))?;
        let mut c = Conn { conn, buf: vec![], next_id: 1 };
        loop {
            match proto::parse(&mut c.buf)? {
                Some(Packet::ConnAck { code: 0 }) => break,
                Some(Packet::ConnAck { code }) => bail!("broker refused the connection: {}", proto::connack_text(code)),
                Some(_) => {}
                None => {
                    let chunk = c.conn.read(4096, IO)?;
                    if chunk.is_empty() {
                        bail!("broker sent no CONNACK");
                    }
                    c.buf.extend(chunk);
                }
            }
        }
        info!("connected to MQTT broker {broker}:{port}");
        self.conn = Some(c);
        self.subscribed.clear();
        let mut topics = vec![format!("{DISCOVERY}+/config"), format!("{DISCOVERY}+/sensors")];
        for d in self.devices.values().filter(|d| d.is_mqtt()) {
            topics.push(d.d.topic(STAT, "+"));
            topics.push(d.d.topic(TELE, "+"));
        }
        self.subscribe(topics)?;
        self.last_ping = timers::now_ms();
        Ok(())
    }

    fn subscribe(&mut self, topics: Vec<String>) -> Result<()> {
        let fresh: Vec<String> = topics.into_iter().filter(|t| !self.subscribed.contains(t)).collect();
        if fresh.is_empty() {
            return Ok(());
        }
        let Some(c) = self.conn.as_mut() else { return Ok(()) };
        for chunk in fresh.chunks(16) {
            let id = c.next_id;
            c.next_id = c.next_id.wrapping_add(1).max(1);
            c.conn.write(&proto::subscribe(id, chunk))?;
        }
        self.subscribed.extend(fresh);
        Ok(())
    }

    fn publish(&mut self, topic: &str, payload: &str) -> Result<()> {
        let c = self.conn.as_mut().ok_or("not connected to the MQTT broker")?;
        c.conn.write(&proto::publish(topic, payload.as_bytes(), false))
    }

    /// Ask a device for its state and sensors (the answers come as `RESULT` and `STATUS10`).
    fn ask(&mut self, mac: &str) -> Result<()> {
        let Some(d) = self.devices.get(mac) else { return Ok(()) };
        let (state, status) = (d.d.topic(CMND, "STATE"), d.d.topic(CMND, "STATUS"));
        self.publish(&state, "")?;
        self.publish(&status, "10")
    }

    fn drain(&mut self) -> Result<()> {
        let mut msgs = vec![];
        {
            let Some(c) = self.conn.as_mut() else { return Ok(()) };
            loop {
                let chunk = c.conn.read(64 * 1024, Duration::from_millis(0))?;
                if chunk.is_empty() {
                    break;
                }
                c.buf.extend(chunk);
            }
            while let Some(pk) = proto::parse(&mut c.buf)? {
                if let Packet::Publish { topic, payload, qos, id } = pk {
                    if qos == 1
                        && let Some(id) = id
                    {
                        c.conn.write(&proto::puback(id))?;
                    }
                    msgs.push((topic, payload));
                }
            }
        }
        for (topic, payload) in msgs {
            self.on_message(&topic, &String::from_utf8_lossy(&payload))?;
        }
        Ok(())
    }

    fn on_message(&mut self, topic: &str, payload: &str) -> Result<()> {
        if let Some(rest) = topic.strip_prefix(DISCOVERY) {
            return match rest.split_once('/') {
                Some((mac, "config")) => self.on_config(topic, mac, payload),
                Some((mac, "sensors")) => self.on_sensors(mac, payload),
                _ => Ok(()),
            };
        }
        let mut back = None;
        for (mac, d) in self.devices.iter_mut().filter(|(_, d)| d.is_mqtt()) {
            if let Some(s) = topic.strip_prefix(&d.d.topic(STAT, "")) {
                return d.on_stat(s, payload);
            }
            if let Some(s) = topic.strip_prefix(&d.d.topic(TELE, "")) {
                if d.on_tele(s, payload)? {
                    back = Some(mac.clone());
                }
                break;
            }
        }
        match back {
            Some(mac) => self.ask(&mac),
            None => Ok(()),
        }
    }

    fn on_config(&mut self, topic: &str, mac: &str, payload: &str) -> Result<()> {
        let mac = tasmota::clean_mac(mac);
        if payload.trim().is_empty() {
            if self.devices.get(&mac).is_some_and(Device::is_mqtt)
                && let Some(d) = self.devices.remove(&mac)
            {
                info!("{} ({mac}) removed", d.d.name);
                d.remove()?;
            }
            return Ok(());
        }
        let Some(v) = json_object(payload) else {
            warn!("ignoring a discovery message that isn't JSON on {topic}");
            return Ok(());
        };
        let Some(d) = tasmota::parse_config(&v) else {
            warn!("ignoring a discovery message without a topic or MAC on {topic}");
            return Ok(());
        };
        let mac = d.mac.clone();
        let fresh = match self.devices.get_mut(&mac) {
            Some(dev) => {
                // Announced again (it does on every restart): keep the entities.
                dev.info = device_info(&d);
                dev.d = d;
                dev.link = Link::Mqtt;
                dev.sync_outputs()?;
                false
            }
            None => {
                let mut dev = Device::new(d, Link::Mqtt);
                dev.sync_outputs()?;
                info!("{} ({mac}) at {}: {} outputs", dev.d.name, dev.d.ip, dev.outs.len());
                self.devices.insert(mac.clone(), dev);
                true
            }
        };
        if let Some(sn) = self.pending.remove(&mac)
            && let Some(dev) = self.devices.get_mut(&mac)
        {
            dev.apply_sensors(&sn)?;
        }
        let dev = &self.devices[&mac];
        let topics = vec![dev.d.topic(STAT, "+"), dev.d.topic(TELE, "+")];
        self.subscribe(topics)?;
        if fresh { self.ask(&mac) } else { Ok(()) }
    }

    fn on_sensors(&mut self, mac: &str, payload: &str) -> Result<()> {
        let mac = tasmota::clean_mac(mac);
        let Some(v) = json_object(payload) else { return Ok(()) };
        let sn = v.get("sn").cloned().unwrap_or(Value::Null);
        match self.devices.get_mut(&mac) {
            Some(d) => d.apply_sensors(&sn),
            None => {
                self.pending.insert(mac, sn);
                Ok(())
            }
        }
    }

    fn on_disconnect(&mut self, e: &Error) {
        warn!("lost the MQTT broker: {e}; reconnecting in 15 s");
        self.conn = None;
        for d in self.devices.values_mut().filter(|d| d.is_mqtt()) {
            for o in d.outs.values_mut() {
                let _ = o.entity.unavailable();
            }
            for s in d.sensors.values_mut() {
                let _ = s.entity.unavailable();
            }
        }
        self.retry_at = timers::now_ms() + 15_000;
    }

    /// Read a device at an address typed in and add it (unless it's already here over MQTT).
    fn add_host(&mut self, host: &str) -> Result<()> {
        let v = http_command(host, &self.cfg.web_password, "Status 0")?;
        let Some(d) = tasmota::from_status(&v, host) else {
            bail!("{host} doesn't look like Tasmota");
        };
        if let Some(known) = self.devices.get(&d.mac) {
            info!("{host} is {}, already here", known.d.name);
            return Ok(());
        }
        let mac = d.mac.clone();
        let mut dev = Device::new(d, Link::Http { host: host.to_string(), misses: 0 });
        dev.sync_outputs()?;
        dev.apply_state(&v["StatusSTS"])?;
        dev.apply_sensors(&v["StatusSNS"])?;
        info!("{} ({mac}) at {host}: {} outputs, {} sensors", dev.d.name, dev.outs.len(), dev.sensors.len());
        self.devices.insert(mac, dev);
        Ok(())
    }

    fn poll_http(&mut self) -> Result<()> {
        let todo = std::mem::take(&mut self.hosts_todo);
        for h in todo {
            if let Err(e) = self.add_host(&h) {
                warn!("{h}: {e}");
                self.hosts_todo.push(h);
            }
        }
        let password = self.cfg.web_password.clone();
        for d in self.devices.values_mut() {
            let Link::Http { host, misses } = &mut d.link else { continue };
            match http_command(host, &password, "Status 0") {
                Ok(v) => {
                    *misses = 0;
                    if !d.online {
                        info!("{} at {host} is answering again", d.d.name);
                        d.online = true;
                    }
                    d.apply_state(&v["StatusSTS"])?;
                    d.apply_sensors(&v["StatusSNS"])?;
                    d.render()?;
                }
                Err(e) => {
                    *misses += 1;
                    if *misses == MISSES {
                        warn!("{} at {host} isn't answering: {e}", d.d.name);
                        d.online = false;
                        d.render()?;
                    }
                }
            }
        }
        Ok(())
    }
}

impl Plugin for Tasmota {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let hosts: Vec<String> = cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        let mut me = Tasmota {
            cfg,
            conn: None,
            devices: BTreeMap::new(),
            pending: BTreeMap::new(),
            subscribed: BTreeSet::new(),
            last_ping: 0,
            retry_at: 0,
            hosts_todo: hosts,
        };
        if !me.mqtt_on() && me.hosts_todo.is_empty() {
            bail!(
                "no broker and no device addresses are set: set the broker (runewatt for Runewatt's own) or add an address"
            );
        }
        if me.mqtt_on() {
            if let Err(e) = me.open() {
                me.on_disconnect(&e);
            } else {
                // Retained discovery messages arrive right after subscribing.
                me.drain()?;
            }
            timers::every("mqtt", Duration::from_secs(1))?;
        }
        if !me.hosts_todo.is_empty() {
            let todo = std::mem::take(&mut me.hosts_todo);
            for h in todo {
                if let Err(e) = me.add_host(&h) {
                    warn!("{h}: {e}");
                    me.hosts_todo.push(h);
                }
            }
            timers::every("http", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        }
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "http" {
            return self.poll_http();
        }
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
        if now.saturating_sub(self.last_ping) >= (KEEPALIVE as u64 / 2) * 1000 {
            self.last_ping = now;
            if let Some(c) = self.conn.as_mut()
                && let Err(e) = c.conn.write(&proto::pingreq())
            {
                self.on_disconnect(&e);
            }
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let mut handled = false;
        for eid in &call.entity_ids {
            let found = self.devices.iter().find_map(|(mac, d)| {
                d.outs.values().find(|o| &o.entity.id == eid).map(|o| (mac.clone(), o.def.clone()))
            });
            let Some((mac, def)) = found else { continue };
            handled = true;
            let d = &self.devices[&mac];
            let cmds = tasmota::commands(&def, &call, &d.state)?;
            match &d.link {
                Link::Mqtt => {
                    let topics: Vec<(String, String)> =
                        cmds.into_iter().map(|(c, p)| (d.d.topic(CMND, &c), p)).collect();
                    for (t, p) in topics {
                        self.publish(&t, &p)?;
                    }
                }
                Link::Http { host, .. } => {
                    let host = host.clone();
                    let password = self.cfg.web_password.clone();
                    for (c, p) in cmds {
                        let v = http_command(&host, &password, &tasmota::command_line(&c, &p))?;
                        if let Some(d) = self.devices.get_mut(&mac) {
                            d.apply_state(&v)?;
                        }
                    }
                }
            }
        }
        if handled { Ok(None) } else { Err(call.unsupported()) }
    }
}

export_plugin!(Tasmota);
