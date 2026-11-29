//! BACnet/IP building controllers: thermostats, VAV boxes, air handlers, chillers, boilers,
//! lighting panels and the meters in commercial buildings (and some homes with a building
//! management system).
//!
//! Devices are found with a Who-Is broadcast (every network, so devices on an MS/TP bus behind a
//! BACnet router answer too, through it), or by address: a device asked for its own
//! device object (instance 4194303 means "this device") says its instance. Each device's
//! object list is read (whole, or one entry at a time when it's too big for one answer),
//! and its analog, binary and multi-state inputs, outputs and values become entities:
//! inputs read-only, outputs controllable (written at the configured priority), values
//! read-only unless the settings say otherwise. Present values are polled with
//! ReadPropertyMultiple, 20 objects to a request (ReadProperty, one at a time, for devices
//! that don't know it),
//! and where a device allows it, each object is subscribed to (SubscribeCOV, unconfirmed
//! notifications, renewed every 5 minutes for 10) so changes show within a second.

mod proto;

use proto::{Apdu, ObjectId, Route, Value as BValue};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Instant;

const ANSWER: Duration = Duration::from_millis(1500);
/// Polls in a row a device can miss before its entities show as unavailable.
const MISSES: u32 = 3;
/// Objects per ReadPropertyMultiple: about 300 bytes of answer, inside the 480 an MS/TP
/// device can send unsegmented.
const BATCH: usize = 20;
/// How long a COV subscription lasts, and how often it's renewed.
const COV_LIFETIME: u32 = 600;
const COV_RENEW: Duration = Duration::from_secs(300);
/// The subscriber process id notifications carry.
const PROCESS: u32 = 1;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
    #[serde(default)]
    writable_values: bool,
    #[serde(default = "default_priority")]
    priority: u8,
    #[serde(default = "default_max")]
    max_objects: usize,
    #[serde(default = "yes")]
    cov: bool,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    30
}
fn default_priority() -> u8 {
    8
}
fn default_max() -> usize {
    200
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Sensor,
    BinarySensor,
    Switch,
    Number,
    /// A multi-state object shown by its state texts, read-only or a select.
    States {
        select: bool,
    },
}

struct Point {
    obj: ObjectId,
    kind: Kind,
    entity: Entity,
    /// Multi-state objects' names for 1, 2, 3 ...
    states: Vec<String>,
    attrs: Value,
    state: String,
    /// Subscribed to its changes.
    cov: bool,
}

struct Device {
    addr: String,
    route: Route,
    name: String,
    points: Vec<Point>,
    misses: u32,
    /// Reads present values with ReadPropertyMultiple (until it says it can't).
    multiple: bool,
}

struct Bacnet {
    sock: UdpSocket,
    cfg: Cfg,
    /// By device instance.
    devices: BTreeMap<u32, Device>,
    invoke: u8,
    /// COV notifications that arrived while waiting for an answer.
    notes: Vec<Vec<u8>>,
}

fn kind_name(kind: u16) -> &'static str {
    match kind {
        proto::ANALOG_INPUT => "analog-input",
        proto::ANALOG_OUTPUT => "analog-output",
        proto::ANALOG_VALUE => "analog-value",
        proto::BINARY_INPUT => "binary-input",
        proto::BINARY_OUTPUT => "binary-output",
        proto::BINARY_VALUE => "binary-value",
        proto::MULTI_STATE_INPUT => "multi-state-input",
        proto::MULTI_STATE_OUTPUT => "multi-state-output",
        proto::MULTI_STATE_VALUE => "multi-state-value",
        _ => "object",
    }
}

fn number(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }
}

impl Bacnet {
    fn next_invoke(&mut self) -> u8 {
        self.invoke = self.invoke.wrapping_add(1);
        self.invoke
    }

    /// A confirmed request to the device at `addr` and `route`, tried twice (UDP can drop);
    /// the answer's body, or the device's error.
    fn ask(&mut self, addr: &str, route: &Route, service: u8, body: &[u8]) -> Result<Vec<u8>> {
        let invoke = self.next_invoke();
        let frame = proto::confirmed(route, invoke, service, body);
        for _ in 0..2 {
            self.sock.send_to(addr, proto::PORT, &frame)?;
            let end = Instant::now() + ANSWER;
            loop {
                let left = end.saturating_duration_since(Instant::now());
                let Some(d) = self.sock.receive(1500, left)? else { break };
                let Some((from, a)) = proto::parse(&d.data) else { continue };
                if matches!(proto::apdu(a), Apdu::Cov { .. }) {
                    self.notes.push(d.data.clone());
                    continue;
                }
                if d.address != addr {
                    continue;
                }
                if from != *route {
                    continue;
                }
                match proto::apdu(a) {
                    Apdu::Ack { invoke: i, body } if i == invoke => return Ok(body.to_vec()),
                    Apdu::Error { invoke: i, class, code } if i == invoke => {
                        bail!("{}", proto::error_text(class, code))
                    }
                    Apdu::Reject { invoke: i, reason } if i == invoke => bail!("{}", proto::reject_text(reason)),
                    Apdu::Abort { invoke: i, reason } if i == invoke => bail!("{}", proto::abort_text(reason)),
                    _ => continue,
                }
            }
        }
        Err(Error::unavailable(format!("{addr} didn't answer")))
    }

    fn read(&mut self, addr: &str, route: &Route, obj: ObjectId, prop: u32, index: Option<u32>) -> Result<Vec<BValue>> {
        let body = self.ask(addr, route, proto::READ_PROPERTY, &proto::read_property(obj, prop, index))?;
        proto::read_ack(&body).ok_or_else(|| Error::from(format!("{addr} sent an answer it couldn't read")))
    }

    fn read_one(&mut self, addr: &str, route: &Route, obj: ObjectId, prop: u32) -> Result<BValue> {
        self.read(addr, route, obj, prop, None)?.into_iter().next().ok_or_else(|| Error::from("an empty answer"))
    }

    /// Present values of `objs` in one request: each object's value, or the device's error for it.
    fn read_many(&mut self, addr: &str, route: &Route, objs: &[ObjectId]) -> Result<Vec<Result<BValue>>> {
        let body = self.ask(
            addr,
            route,
            proto::READ_PROPERTY_MULTIPLE,
            &proto::read_property_multiple(objs, proto::PRESENT_VALUE),
        )?;
        let got =
            proto::read_multiple_ack(&body, proto::PRESENT_VALUE).ok_or_else(|| Error::from("a garbled answer"))?;
        Ok(objs
            .iter()
            .map(|o| match got.iter().find(|(g, _)| g == o) {
                Some((_, Ok(v))) => Ok(v.clone()),
                Some((_, Err(e))) => Err(Error::from(e.clone())),
                None => Err(Error::from("missing from the answer")),
            })
            .collect())
    }

    fn read_text(&mut self, addr: &str, route: &Route, obj: ObjectId, prop: u32) -> Option<String> {
        match self.read_one(addr, route, obj, prop) {
            Ok(BValue::Text(t)) => Some(t.trim().to_string()).filter(|t| !t.is_empty()),
            _ => None,
        }
    }

    /// Devices that answer a Who-Is: (address, route, instance).
    fn discover(&mut self) -> Result<Vec<(String, Route, u32)>> {
        self.sock.broadcast(proto::PORT, &proto::who_is())?;
        let mut found = vec![];
        for d in self.sock.collect(Duration::from_secs(3), 1500) {
            let Some((route, a)) = proto::parse(&d.data) else { continue };
            if let Apdu::IAm { device, .. } = proto::apdu(a)
                && device.kind == proto::DEVICE
                && !found.iter().any(|(_, _, i)| *i == device.instance)
            {
                found.push((d.address, route, device.instance));
            }
        }
        Ok(found)
    }

    /// Finds devices (by address and on the network) and adds the new ones.
    fn scan(&mut self) -> Result<()> {
        let mut found: Vec<(String, Route, u32)> = vec![];
        let hosts: Vec<String> =
            self.cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        for h in hosts {
            let me = ObjectId::new(proto::DEVICE, proto::ANY_DEVICE);
            match self.read_one(&h, &Route::default(), me, proto::OBJECT_IDENTIFIER) {
                Ok(BValue::Object(o)) if o.kind == proto::DEVICE => found.push((h, Route::default(), o.instance)),
                Ok(_) => warn!("{h} answered with something other than its device id"),
                Err(e) => warn!("BACnet device at {h}: {e}"),
            }
        }
        if self.cfg.discover {
            match self.discover() {
                Ok(f) => found.extend(f),
                Err(e) => warn!("couldn't look for BACnet devices: {e}"),
            }
        }
        for (addr, route, instance) in found {
            if let Some(d) = self.devices.get_mut(&instance) {
                if d.addr != addr || d.route != route {
                    info!("BACnet device {instance} moved to {addr}");
                    d.addr = addr;
                    d.route = route;
                }
                continue;
            }
            if let Err(e) = self.add(&addr, route, instance) {
                warn!("BACnet device {instance} at {addr}: {e}");
            }
        }
        Ok(())
    }

    fn objects(&mut self, addr: &str, route: &Route, dev: ObjectId) -> Result<Vec<ObjectId>> {
        let whole = self.read(addr, route, dev, proto::OBJECT_LIST, None);
        let list = match whole {
            Ok(v) => v,
            // Too big for one answer: one entry at a time.
            Err(_) => {
                let n = match self.read_one_index(addr, route, dev, 0)? {
                    BValue::Unsigned(n) => n as u32,
                    _ => bail!("its object list has no length"),
                };
                let mut out = vec![];
                for i in 1..=n.min(5000) {
                    out.push(self.read_one_index(addr, route, dev, i)?);
                }
                out
            }
        };
        Ok(list
            .into_iter()
            .filter_map(|v| match v {
                BValue::Object(o) => Some(o),
                _ => None,
            })
            .collect())
    }

    fn read_one_index(&mut self, addr: &str, route: &Route, obj: ObjectId, index: u32) -> Result<BValue> {
        self.read(addr, route, obj, proto::OBJECT_LIST, Some(index))?
            .into_iter()
            .next()
            .ok_or_else(|| Error::from("an empty answer"))
    }

    fn add(&mut self, addr: &str, route: Route, instance: u32) -> Result<()> {
        let dev_obj = ObjectId::new(proto::DEVICE, instance);
        let name =
            self.read_text(addr, &route, dev_obj, proto::OBJECT_NAME).unwrap_or_else(|| format!("BACnet {instance}"));
        let mut info = DeviceInfo::new(format!("bacnet:{instance}"), &name);
        if let Some(v) = self.read_text(addr, &route, dev_obj, proto::VENDOR_NAME) {
            info = info.manufacturer(&v);
        }
        if let Some(m) = self.read_text(addr, &route, dev_obj, proto::MODEL_NAME) {
            info = info.model(&m);
        }
        if let Some(f) = self.read_text(addr, &route, dev_obj, proto::FIRMWARE_REVISION) {
            info = info.sw_version(&f);
        }
        let objects = self.objects(addr, &route, dev_obj)?;
        let wanted: Vec<ObjectId> = objects.into_iter().filter(|o| kind_name(o.kind) != "object").collect();
        if wanted.len() > self.cfg.max_objects {
            warn!(
                "{name} ({instance}) has {} inputs, outputs and values; showing the first {} (raise Most objects per device to see more)",
                wanted.len(),
                self.cfg.max_objects
            );
        }
        let mut points = vec![];
        for obj in wanted.into_iter().take(self.cfg.max_objects) {
            match self.point(addr, &route, instance, obj, &info, &name) {
                Ok(p) => points.push(p),
                Err(e) => warn!("{name}: {} {}: {e}", kind_name(obj.kind), obj.instance),
            }
        }
        info!("BACnet device {name} ({instance}) at {addr}: {} points", points.len());
        let mut d = Device { addr: addr.to_string(), route, name, points, misses: 0, multiple: true };
        if let Err(e) = self.poll_device(&mut d) {
            warn!("{}: {e}", d.name);
        }
        if self.cfg.cov {
            self.subscribe(&mut d, true);
        }
        self.devices.insert(instance, d);
        Ok(())
    }

    /// Subscribes to each point's changes (`all`), or renews the subscriptions it has.
    fn subscribe(&mut self, d: &mut Device, all: bool) {
        let mut n = 0;
        for p in &mut d.points {
            if !all && !p.cov {
                continue;
            }
            match self.ask(&d.addr, &d.route, proto::SUBSCRIBE_COV, &proto::subscribe_cov(PROCESS, p.obj, COV_LIFETIME))
            {
                Ok(_) => {
                    p.cov = true;
                    n += 1;
                }
                // Not answering at all: try again at the next renewal.
                Err(Error::Host(HostError::Unavailable(_))) => break,
                Err(e) => {
                    if p.cov || all {
                        debug!("{}: no changes pushed for {} {}: {e}", d.name, kind_name(p.obj.kind), p.obj.instance);
                    }
                    p.cov = false;
                    // A device that doesn't know the service at all: don't ask for each object.
                    if all && e.to_string().contains("unrecognized service") {
                        break;
                    }
                }
            }
        }
        if all {
            info!("{}: changes pushed for {n} of {} points", d.name, d.points.len());
        }
    }

    /// Applies the COV notifications waiting (and any already received).
    fn pump(&mut self) -> Result<()> {
        while let Some(d) = self.sock.receive(1500, Duration::ZERO)? {
            self.notes.push(d.data);
        }
        for n in std::mem::take(&mut self.notes) {
            let Some((_, a)) = proto::parse(&n) else { continue };
            let Apdu::Cov { device, obj, value: Some(v) } = proto::apdu(a) else { continue };
            let Some(d) = self.devices.get_mut(&device) else { continue };
            if let Some(p) = d.points.iter_mut().find(|p| p.obj == obj) {
                d.misses = 0;
                Self::show(p, &v)?;
            }
        }
        Ok(())
    }

    fn point(
        &mut self,
        addr: &str,
        route: &Route,
        instance: u32,
        obj: ObjectId,
        info: &DeviceInfo,
        device: &str,
    ) -> Result<Point> {
        let label = self
            .read_text(addr, route, obj, proto::OBJECT_NAME)
            .unwrap_or_else(|| format!("{} {}", kind_name(obj.kind), obj.instance));
        let writable = self.cfg.writable_values;
        let kind = match obj.kind {
            proto::ANALOG_INPUT => Kind::Sensor,
            proto::ANALOG_VALUE if !writable => Kind::Sensor,
            proto::ANALOG_OUTPUT | proto::ANALOG_VALUE => Kind::Number,
            proto::BINARY_INPUT => Kind::BinarySensor,
            proto::BINARY_VALUE if !writable => Kind::BinarySensor,
            proto::BINARY_OUTPUT | proto::BINARY_VALUE => Kind::Switch,
            proto::MULTI_STATE_INPUT => Kind::States { select: false },
            proto::MULTI_STATE_VALUE if !writable => Kind::States { select: false },
            _ => Kind::States { select: true },
        };
        let domain = match kind {
            Kind::Sensor => "sensor",
            Kind::BinarySensor => "binary_sensor",
            Kind::Switch => "switch",
            Kind::Number => "number",
            Kind::States { select: true } => "select",
            Kind::States { select: false } => "sensor",
        };
        let mut desc = EntityDescription::new(domain, format!("{instance}-{}-{}", kind_name(obj.kind), obj.instance))
            .name(format!("{device} {label}"))
            .device(info);
        let mut attrs = json!({});
        let mut states = vec![];
        match kind {
            Kind::Sensor | Kind::Number => {
                let u = match self.read_one(addr, route, obj, proto::UNITS) {
                    Ok(BValue::Enumerated(u)) => u,
                    _ => 95,
                };
                let (unit, class, total) = proto::unit(u);
                if !unit.is_empty() {
                    desc = desc.unit(unit);
                    attrs["unit_of_measurement"] = json!(unit);
                }
                if !class.is_empty() {
                    desc = desc.device_class(class);
                    attrs["device_class"] = json!(class);
                }
                if kind == Kind::Sensor {
                    let sc = if total { "total_increasing" } else { "measurement" };
                    desc = desc.state_class(sc);
                    attrs["state_class"] = json!(sc);
                } else {
                    let bound = |me: &mut Self, prop| me.read_one(addr, route, obj, prop).ok().and_then(|v| v.as_f64());
                    let (lo, hi) = if unit == "%" { (0.0, 100.0) } else { (-1000.0, 1000.0) };
                    attrs["min"] = json!(bound(self, proto::MIN_PRES_VALUE).unwrap_or(lo));
                    attrs["max"] = json!(bound(self, proto::MAX_PRES_VALUE).unwrap_or(hi));
                    attrs["step"] = json!(0.1);
                    attrs["mode"] = json!("box");
                }
            }
            Kind::States { .. } => {
                if let Ok(v) = self.read(addr, route, obj, proto::STATE_TEXT, None) {
                    states = v
                        .into_iter()
                        .map(|t| match t {
                            BValue::Text(t) => t,
                            _ => String::new(),
                        })
                        .collect();
                }
                for (i, s) in states.iter_mut().enumerate() {
                    if s.trim().is_empty() {
                        *s = format!("state {}", i + 1);
                    }
                }
                if !states.is_empty() {
                    attrs["options"] = json!(states);
                    if domain == "sensor" {
                        desc = desc.device_class("enum");
                        attrs["device_class"] = json!("enum");
                    }
                }
            }
            Kind::BinarySensor | Kind::Switch => {}
        }
        let entity = Entity::register(desc, "unknown", attrs.clone())?;
        Ok(Point { obj, kind, entity, states, attrs, state: "unknown".into(), cov: false })
    }

    fn show(p: &mut Point, v: &BValue) -> Result<()> {
        let state = match p.kind {
            Kind::BinarySensor | Kind::Switch => match v.as_f64() {
                Some(x) => (if x != 0.0 { "on" } else { "off" }).to_string(),
                None => "unknown".into(),
            },
            Kind::Sensor | Kind::Number => v.as_f64().map(number).unwrap_or_else(|| "unknown".into()),
            Kind::States { .. } => match v.as_f64() {
                Some(x) if x >= 1.0 => {
                    p.states.get(x as usize - 1).cloned().unwrap_or_else(|| format!("state {}", x as u64))
                }
                _ => "unknown".into(),
            },
        };
        p.entity.set(&state, p.attrs.clone())?;
        p.state = state;
        Ok(())
    }

    fn poll_device(&mut self, d: &mut Device) -> Result<()> {
        let mut answered = false;
        let mut last_err = None;
        let mut i = 0;
        while i < d.points.len() {
            if d.multiple {
                let end = (i + BATCH).min(d.points.len());
                let objs: Vec<ObjectId> = d.points[i..end].iter().map(|p| p.obj).collect();
                match self.read_many(&d.addr, &d.route, &objs) {
                    Ok(values) => {
                        answered = true;
                        for (p, v) in d.points[i..end].iter_mut().zip(values) {
                            match v {
                                Ok(v) => Self::show(p, &v)?,
                                Err(e) => {
                                    debug!("{}: {} {}: {e}", d.name, kind_name(p.obj.kind), p.obj.instance);
                                    p.entity.set("unknown", p.attrs.clone())?;
                                }
                            }
                        }
                        i = end;
                        continue;
                    }
                    Err(e @ Error::Host(HostError::Unavailable(_))) => {
                        last_err = Some(e);
                        break;
                    }
                    // Refused (an older device, or an answer too big): one at a time from now on.
                    Err(e) => {
                        info!("{}: reading its points one at a time ({e})", d.name);
                        d.multiple = false;
                    }
                }
            }
            let p = &mut d.points[i];
            i += 1;
            match self.read_one(&d.addr, &d.route, p.obj, proto::PRESENT_VALUE) {
                Ok(v) => {
                    answered = true;
                    Self::show(p, &v)?;
                }
                Err(e @ Error::Host(HostError::Unavailable(_))) => {
                    last_err = Some(e);
                    break;
                }
                // The device answered with an error for this object: it's there, this one isn't readable.
                Err(e) => {
                    answered = true;
                    debug!("{}: {} {}: {e}", d.name, kind_name(p.obj.kind), p.obj.instance);
                    p.entity.set("unknown", p.attrs.clone())?;
                }
            }
        }
        if answered || d.points.is_empty() {
            d.misses = 0;
            return Ok(());
        }
        d.misses += 1;
        if d.misses >= MISSES {
            for p in &mut d.points {
                p.entity.unavailable()?;
            }
        }
        match last_err {
            Some(e) if d.misses == MISSES => Err(Error::from(format!("{}: {e}", d.name))),
            _ => Ok(()),
        }
    }

    fn poll(&mut self) -> Result<()> {
        let ids: Vec<u32> = self.devices.keys().copied().collect();
        let mut first = None;
        for id in ids {
            let mut d = self.devices.remove(&id).expect("device");
            if let Err(e) = self.poll_device(&mut d) {
                first.get_or_insert(e);
            }
            self.devices.insert(id, d);
        }
        first.map_or(Ok(()), Err)
    }

    fn write(&mut self, id: u32, i: usize, value: BValue) -> Result<()> {
        let (addr, route, obj) = {
            let d = &self.devices[&id];
            (d.addr.clone(), d.route.clone(), d.points[i].obj)
        };
        let priority = Some(self.cfg.priority.clamp(1, 16));
        let body = proto::write_property(obj, proto::PRESENT_VALUE, &value, priority);
        self.ask(&addr, &route, proto::WRITE_PROPERTY, &body)
            .map_err(|e| Error::from(format!("{} {}: {e}", kind_name(obj.kind), obj.instance)))?;
        let v = self.read_one(&addr, &route, obj, proto::PRESENT_VALUE)?;
        let d = self.devices.get_mut(&id).expect("device");
        Self::show(&mut d.points[i], &v)
    }

    fn find(&self, entity_id: &str) -> Option<(u32, usize)> {
        self.devices.iter().find_map(|(id, d)| d.points.iter().position(|p| p.entity.id == entity_id).map(|i| (*id, i)))
    }
}

impl Plugin for Bacnet {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no device addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("bacnet", "discover").description("Look for new BACnet devices on the network.").register()?;
        // Devices broadcast their I-Am to port 47808, so listen there when it's free.
        let sock = match UdpSocket::open_on(proto::PORT) {
            Ok(s) => s,
            Err(e) => {
                info!("port {} is taken ({e}); devices that only broadcast their answer won't be found", proto::PORT);
                UdpSocket::open()?
            }
        };
        let poll = Duration::from_secs(cfg.poll_seconds.max(5));
        let mut me = Bacnet { sock, cfg, devices: BTreeMap::new(), invoke: 0, notes: vec![] };
        me.scan()?;
        info!("{} BACnet devices", me.devices.len());
        timers::every("poll", poll)?;
        if me.cfg.cov {
            timers::every("rx", Duration::from_secs(1))?;
            timers::every("cov", COV_RENEW)?;
        }
        if me.cfg.discover {
            timers::every("discover", Duration::from_secs(900))?;
        }
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "discover" => self.scan(),
            "rx" => self.pump(),
            "cov" => {
                let ids: Vec<u32> = self.devices.keys().copied().collect();
                for id in ids {
                    let mut d = self.devices.remove(&id).expect("device");
                    // A device that had nothing to push may have restarted with more.
                    let all = !d.points.iter().any(|p| p.cov);
                    self.subscribe(&mut d, all);
                    self.devices.insert(id, d);
                }
                self.pump()
            }
            _ => {
                self.poll()?;
                self.pump()
            }
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("bacnet", "discover") {
            let before = self.devices.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.devices.len() - before, "devices": self.devices.len() })));
        }
        for eid in call.entity_ids.clone() {
            let Some((id, i)) = self.find(&eid) else { continue };
            let p = &self.devices[&id].points[i];
            let value = match (p.kind, call.service.as_str()) {
                (Kind::Switch, "turn_on") => BValue::Enumerated(1),
                (Kind::Switch, "turn_off") => BValue::Enumerated(0),
                (Kind::Switch, "toggle") => BValue::Enumerated(if p.state == "on" { 0 } else { 1 }),
                (Kind::Number, "set_value") => {
                    let v = call.f64("value").ok_or_else(|| Error::invalid("set_value needs `value`"))?;
                    BValue::Real(v as f32)
                }
                (Kind::States { select: true }, "select_option") => {
                    let want = call.str("option").ok_or_else(|| Error::invalid("select_option needs `option`"))?;
                    let Some(n) = p.states.iter().position(|s| s.eq_ignore_ascii_case(want)) else {
                        bail!("\"{want}\" isn't one of {}", p.states.join(", "));
                    };
                    BValue::Unsigned(n as u64 + 1)
                }
                _ => return Err(call.unsupported()),
            };
            self.write(id, i, value)?;
        }
        Ok(None)
    }
}

export_plugin!(Bacnet);
