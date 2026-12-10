//! Devices with a local web API that no plugin knows, described in the plugin's settings: the
//! readings to take from `GET` answers (a JSON path or a regular expression), and the requests
//! that switch, press or set something. Written by hand, or by an AI agent that has worked the
//! device out with Runewatt's network tools (Plugins › Network › Inspect).
//!
//! The settings hold the addresses the plugin may talk to (`hosts`, which is what the
//! `lan:http` grant covers) and the devices as JSON:
//!
//! ```json
//! [{ "name": "Pool pump", "url": "http://192.168.1.60",
//!    "entities": [
//!      { "type": "sensor", "name": "Water temperature", "get": "/status", "value": "temp",
//!        "unit": "°C", "device_class": "temperature" },
//!      { "type": "switch", "name": "Pump", "get": "/status", "value": "pump", "on": "on",
//!        "turn_on": { "method": "POST", "path": "/pump", "body": { "state": "on" } },
//!        "turn_off": { "method": "POST", "path": "/pump", "body": { "state": "off" } } }] }]
//! ```
//!
//! Each `get` is asked once per poll however many entities read it. `rest.request` sends any
//! request to one of the hosts and returns the answer, for automations.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::BTreeMap;

mod spec;
pub use spec::*;

const TIMEOUT: Duration = Duration::from_secs(8);
/// Polls in a row a reading can fail before its entities show as unavailable.
const MISSES: u32 = 3;
/// The most of an answer `rest.request` returns.
const MAX_RESPONSE: usize = 64 * 1024;

#[derive(Deserialize)]
struct Cfg {
    hosts: Vec<String>,
    devices: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    30
}

struct Live {
    spec: EntitySpec,
    entity: Entity,
    /// The device's index in `Rest::devices`.
    device: usize,
}

struct Device {
    spec: DeviceSpec,
    /// Polls in a row each `get` failed.
    misses: BTreeMap<String, u32>,
    last_poll: Option<u64>,
}

struct Rest {
    hosts: Vec<String>,
    devices: Vec<Device>,
    entities: Vec<Live>,
    poll: u64,
    ticks: u64,
}

fn send(d: &DeviceSpec, a: &Action, value: Option<&Value>) -> Result<Response> {
    let url = d.resolve(&fill(&a.path, value))?;
    let mut r = Request::new(&a.method.to_ascii_uppercase(), url).timeout(TIMEOUT);
    for (k, v) in d.headers.iter().chain(a.headers.iter()) {
        r = r.header(k, v);
    }
    if let Some(body) = &a.body {
        r = match fill_json(body, value) {
            Value::String(s) => r.body(s.into_bytes()),
            v => r.json(&v)?,
        };
    }
    r.send_lan(Trust::TrustOnFirstUse)
}

fn get(d: &DeviceSpec, path: &str) -> Result<Response> {
    let mut r = Request::get(d.resolve(path)?).timeout(TIMEOUT);
    for (k, v) in &d.headers {
        r = r.header(k, v);
    }
    r.send_lan(Trust::TrustOnFirstUse)?.error_for_status()
}

impl Rest {
    fn read_device(&mut self, i: usize) -> Result<()> {
        let paths: Vec<String> = {
            let mut p: Vec<String> =
                self.entities.iter().filter(|e| e.device == i).filter_map(|e| e.spec.get.clone()).collect();
            p.sort();
            p.dedup();
            p
        };
        for path in paths {
            let answer = get(&self.devices[i].spec, &path).and_then(|r| r.text());
            match answer {
                Ok(body) => {
                    let misses = self.devices[i].misses.insert(path.clone(), 0).unwrap_or(0);
                    if misses >= MISSES {
                        info!("{} answers {path} again", self.devices[i].spec.name);
                    }
                    let parsed: Option<Value> = serde_json::from_str(&body).ok();
                    for e in self.entities.iter_mut().filter(|e| e.device == i && e.spec.get.as_deref() == Some(&path))
                    {
                        let (state, attrs) = match e.spec.read(&body, parsed.as_ref()) {
                            Ok(v) => e.spec.show(&v),
                            Err(why) => {
                                debug!("{}: {why}", e.spec.name);
                                ("unknown".to_string(), e.spec.attributes())
                            }
                        };
                        e.entity.set(&state, attrs)?;
                    }
                }
                Err(err) => {
                    let n = self.devices[i].misses.entry(path.clone()).or_insert(0);
                    *n += 1;
                    if *n == MISSES {
                        warn!("{} didn't answer {path}: {err}", self.devices[i].spec.name);
                        for e in
                            self.entities.iter_mut().filter(|e| e.device == i && e.spec.get.as_deref() == Some(&path))
                        {
                            e.entity.unavailable()?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        self.ticks += 1;
        let now = self.ticks * self.poll;
        for i in 0..self.devices.len() {
            let every = self.devices[i].spec.poll_seconds.unwrap_or(self.poll).max(self.poll);
            let due = self.devices[i].last_poll.is_none_or(|t| now >= t + every);
            if due {
                self.devices[i].last_poll = Some(now);
                self.read_device(i)?;
            }
        }
        Ok(())
    }

    /// `rest.request`: any request to a host the plugin may talk to.
    fn request(&self, data: &Value) -> Result<Value> {
        let url = data["url"]
            .as_str()
            .ok_or_else(|| Error::invalid("request needs `url`, like http://192.168.1.60/status"))?;
        let host =
            authority(url).ok_or_else(|| Error::invalid(format!("{url:?} isn't an http:// or https:// address")))?;
        if !host_allowed(&self.hosts, &host) {
            bail!("{host} isn't one of this plugin's addresses; add it under Addresses in its settings");
        }
        let method = data["method"].as_str().unwrap_or("GET").to_ascii_uppercase();
        let mut r = Request::new(&method, url).timeout(TIMEOUT);
        if let Some(h) = data["headers"].as_object() {
            for (k, v) in h {
                r = r.header(k, v.as_str().map_or_else(|| v.to_string(), str::to_string));
            }
        }
        match &data["body"] {
            Value::Null => {}
            Value::String(s) => r = r.body(s.clone().into_bytes()),
            v => r = r.json(v)?,
        }
        let resp = r.send_lan(Trust::TrustOnFirstUse)?;
        let mut text = resp.text().unwrap_or_default();
        if text.len() > MAX_RESPONSE {
            let mut end = MAX_RESPONSE;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        let json = serde_json::from_str::<Value>(&text).ok();
        Ok(
            json!({ "status": resp.status, "ok": resp.ok(), "json": json, "text": if json.is_some() { Value::Null } else { Value::String(text) } }),
        )
    }
}

impl Plugin for Rest {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let hosts: Vec<String> = cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        if hosts.is_empty() {
            bail!("add the devices' addresses under Addresses: the plugin may only talk to those");
        }
        let specs = parse_devices(&cfg.devices)?;
        for d in &specs {
            let host = authority(&d.url).unwrap_or_default();
            if !host_allowed(&hosts, &host) {
                bail!("{}: {host} isn't under Addresses; add it there so the plugin may talk to it", d.name);
            }
        }
        ServiceDef::new("rest", "request")
            .description("Send a request to one of this plugin's addresses and return the answer (status, and the JSON or text).")
            .schema(json!({ "type": "object", "required": ["url"], "properties": {
                "url": { "type": "string", "description": "Like http://192.168.1.60/status." },
                "method": { "type": "string", "description": "GET (the default), POST, PUT, PATCH or DELETE." },
                "headers": { "type": "object", "additionalProperties": { "type": "string" } },
                "body": { "description": "JSON, or text sent as it is." } } }))
            .response(ResponseSupport::Optional)
            .register()?;
        let mut devices = vec![];
        let mut entities = vec![];
        for (i, d) in specs.into_iter().enumerate() {
            let key = d.key();
            let mut info = DeviceInfo::new(format!("rest:{key}"), &d.name);
            if let Some(m) = &d.manufacturer {
                info = info.manufacturer(m);
            }
            if let Some(m) = &d.model {
                info = info.model(m);
            }
            for e in &d.entities {
                let mut desc =
                    EntityDescription::new(e.kind.domain(), format!("{key}_{}", e.key())).name(&e.name).device(&info);
                if let Some(v) = &e.icon {
                    desc = desc.icon(v);
                }
                if let Some(v) = &e.device_class {
                    desc = desc.device_class(v);
                }
                if let Some(v) = &e.unit {
                    desc = desc.unit(v);
                }
                if let Some(v) = &e.state_class {
                    desc = desc.state_class(v);
                }
                let state = if e.get.is_some() { "unknown" } else { e.kind.idle_state() };
                let entity = Entity::register(desc, state, e.attributes())?;
                entities.push(Live { spec: e.clone(), entity, device: i });
            }
            devices.push(Device { spec: d, misses: BTreeMap::new(), last_poll: None });
        }
        let poll = cfg.poll_seconds.max(5);
        let mut me = Rest { hosts, devices, entities, poll, ticks: 0 };
        // A device that's off at start is fine: its entities show unknown until it answers.
        let _ = me.tick();
        info!("{} HTTP devices, {} entities", me.devices.len(), me.entities.len());
        timers::every("poll", Duration::from_secs(poll))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.tick()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("rest", "request") {
            return self.request(&call.data).map(Some);
        }
        let mut touched = vec![];
        for eid in &call.entity_ids {
            let Some(e) = self.entities.iter().find(|e| e.entity.id == *eid) else { continue };
            let (action, value) = match (e.spec.kind, call.service.as_str()) {
                (Kind::Switch, "turn_on") => (e.spec.turn_on.as_ref(), None),
                (Kind::Switch, "turn_off") => (e.spec.turn_off.as_ref(), None),
                (Kind::Switch, "toggle") => {
                    let on = e.entity.state() == Some("on");
                    (if on { e.spec.turn_off.as_ref() } else { e.spec.turn_on.as_ref() }, None)
                }
                (Kind::Button, "press") => (e.spec.press.as_ref(), None),
                (Kind::Number, "set_value") => {
                    let v = call.f64("value").ok_or_else(|| Error::invalid("set_value needs `value`"))?;
                    // Whole numbers go as integers: plenty of devices refuse 1200.0.
                    let n = if v.fract() == 0.0 && v.abs() < 1e15 { json!(v as i64) } else { json!(v) };
                    (e.spec.set.as_ref(), Some(n))
                }
                _ => return Err(call.unsupported()),
            };
            let Some(action) = action else {
                bail!("{} has no request for {}; add one in the plugin's settings", e.spec.name, call.service);
            };
            let d = &self.devices[e.device].spec;
            let r = send(d, action, value.as_ref())?;
            if !r.ok() {
                bail!("{} answered HTTP {} to {} {}", d.name, r.status, action.method, action.path);
            }
            // Without a reading to confirm it, show what was asked.
            let assumed = match (e.spec.kind, call.service.as_str()) {
                (_, _) if e.spec.get.is_some() => None,
                (Kind::Switch, "turn_on") => Some("on".to_string()),
                (Kind::Switch, "turn_off") => Some("off".to_string()),
                (Kind::Switch, "toggle") => Some(if e.entity.state() == Some("on") { "off" } else { "on" }.to_string()),
                (Kind::Number, _) => value.map(|v| fmt_number(v.as_f64().unwrap_or(0.0), e.spec.precision)),
                _ => None,
            };
            touched.push((eid.clone(), e.device, assumed));
        }
        for (eid, device, assumed) in touched {
            if let Some(s) = assumed {
                if let Some(e) = self.entities.iter_mut().find(|e| e.entity.id == eid) {
                    let attrs = e.spec.attributes();
                    e.entity.set(&s, attrs)?;
                }
            } else {
                let _ = self.read_device(device);
            }
        }
        Ok(None)
    }
}

export_plugin!(Rest);
