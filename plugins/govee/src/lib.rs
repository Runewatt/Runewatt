//! Govee lights over their LAN API (JSON over UDP).
//!
//! Discovery: a `scan` sent to multicast group 239.255.255.250 port 4001 (or to each address
//! typed into `hosts`). Devices answer to port 4002 on this machine, whoever asked, so the
//! plugin listens there. Commands (`turn`, `brightness`, `colorwc`) go to the device's port
//! 4003 and aren't acknowledged; `devStatus` asks for the state, which comes back to 4002.
//! The LAN API has to be switched on per device in the Govee app.

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Instant;

const GROUP: &str = "239.255.255.250";
const SCAN_PORT: u16 = 4001;
const LISTEN_PORT: u16 = 4002;
const COMMAND_PORT: u16 = 4003;
const ANSWER: Duration = Duration::from_millis(800);
const MIN_KELVIN: u32 = 2000;
const MAX_KELVIN: u32 = 9000;
/// Polls in a row a device can miss before it shows as unavailable.
const MISSES: u32 = 3;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    10
}

/// `devStatus`: what a device shows now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Status {
    on: bool,
    /// 1-100.
    brightness: u32,
    rgb: [u32; 3],
    /// 0 when it shows the color instead.
    kelvin: u32,
}

impl Status {
    fn parse(d: &Value) -> Self {
        let n = |v: &Value| v.as_u64().unwrap_or(0) as u32;
        let c = &d["color"];
        Status {
            on: n(&d["onOff"]) == 1,
            brightness: n(&d["brightness"]).min(100),
            rgb: [n(&c["r"]).min(255), n(&c["g"]).min(255), n(&c["b"]).min(255)],
            kelvin: n(&d["colorTemInKelvin"]),
        }
    }
}

fn attrs(s: &Status) -> (String, Value) {
    let mut a = json!({
        "supported_color_modes": ["color_temp", "rgb"],
        "min_color_temp_kelvin": MIN_KELVIN,
        "max_color_temp_kelvin": MAX_KELVIN,
    });
    if s.on {
        a["brightness"] = json!(((s.brightness as f64 / 100.0) * 255.0).round().clamp(1.0, 255.0) as u8);
        if s.kelvin > 0 {
            a["color_mode"] = json!("color_temp");
            a["color_temp_kelvin"] = json!(s.kelvin);
        } else {
            a["color_mode"] = json!("rgb");
            a["rgb_color"] = json!(s.rgb);
        }
    }
    ((if s.on { "on" } else { "off" }).to_string(), a)
}

fn msg(cmd: &str, data: Value) -> Vec<u8> {
    json!({ "msg": { "cmd": cmd, "data": data } }).to_string().into_bytes()
}

/// A datagram's command and data, if it's a Govee message.
fn parse(d: &[u8]) -> Option<(String, Value)> {
    let v: Value = serde_json::from_slice(d).ok()?;
    let m = v.get("msg")?;
    Some((m.get("cmd")?.as_str()?.to_string(), m.get("data").cloned().unwrap_or(Value::Null)))
}

/// `1F:80:C5:32:32:36:72:4E` -> `1f80c5323236724e`.
fn device_key(id: &str) -> String {
    id.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_ascii_lowercase()
}

struct Light {
    host: String,
    sku: String,
    entity: Entity,
    status: Status,
    misses: u32,
}

struct Govee {
    sock: UdpSocket,
    cfg: Cfg,
    /// By device id.
    lights: BTreeMap<String, Light>,
}

impl Govee {
    /// Send `cmd` to `host` and wait for its answer of the same command, trying twice.
    fn ask(&self, host: &str, port: u16, cmd: &str) -> Result<Value> {
        let data = if cmd == "scan" { json!({ "account_topic": "reserve" }) } else { json!({}) };
        for _ in 0..2 {
            self.sock.send_to(host, port, &msg(cmd, data.clone()))?;
            let end = Instant::now() + ANSWER;
            loop {
                let left = end.saturating_duration_since(Instant::now());
                let Some(d) = self.sock.receive(2048, left)? else { break };
                match parse(&d.data) {
                    Some((c, v)) if c == cmd && d.address == host => return Ok(v),
                    _ => continue,
                }
            }
        }
        Err(Error::unavailable(format!("{host} didn't answer {cmd}")))
    }

    fn send(&self, host: &str, cmd: &str, data: Value) -> Result<()> {
        self.sock.send_to(host, COMMAND_PORT, &msg(cmd, data))
    }

    /// (address, scan data) for each device that answers the multicast scan.
    fn discover(&self) -> Result<Vec<(String, Value)>> {
        self.sock.multicast(GROUP, SCAN_PORT, &msg("scan", json!({ "account_topic": "reserve" })))?;
        let mut found: Vec<(String, Value)> = vec![];
        for d in self.sock.collect(Duration::from_secs(2), 2048) {
            if let Some((c, v)) = parse(&d.data)
                && c == "scan"
                && !found.iter().any(|(a, _)| *a == d.address)
            {
                found.push((d.address, v));
            }
        }
        Ok(found)
    }

    fn scan(&mut self) -> Result<()> {
        let mut todo: Vec<(String, Option<Value>)> = vec![];
        for h in self.cfg.hosts.iter().map(|h| h.trim()).filter(|h| !h.is_empty()) {
            todo.push((h.to_string(), None));
        }
        if self.cfg.discover {
            match self.discover() {
                Ok(found) => todo
                    .extend(found.into_iter().filter(|(a, _)| !self.cfg.hosts.contains(a)).map(|(a, v)| (a, Some(v)))),
                Err(e) => warn!("couldn't look for Govee lights: {e}"),
            }
        }
        for (host, scan) in todo {
            if self.lights.values().any(|l| l.host == host) {
                continue;
            }
            if let Err(e) = self.add(&host, scan) {
                warn!("Govee light at {host}: {e}");
            }
        }
        Ok(())
    }

    fn add(&mut self, host: &str, scan: Option<Value>) -> Result<()> {
        // A typed address: ask it directly what it is.
        let scan = match scan {
            Some(v) => v,
            None => self.ask(host, SCAN_PORT, "scan")?,
        };
        let id = scan["device"].as_str().unwrap_or_default().to_string();
        let key = device_key(&id);
        if key.is_empty() {
            bail!("{host} didn't say which device it is");
        }
        if let Some(l) = self.lights.get_mut(&key) {
            l.host = host.to_string();
            return Ok(());
        }
        let sku = scan["sku"].as_str().unwrap_or("Govee").to_string();
        let status = Status::parse(&self.ask(host, COMMAND_PORT, "devStatus")?);
        let name = format!("Govee {sku} {}", &key[key.len().saturating_sub(4)..]);
        let mut dev = DeviceInfo::new(format!("govee:{key}"), &name).manufacturer("Govee").model_id(&sku);
        if let Some(v) = scan["wifiVersionSoft"].as_str() {
            dev = dev.sw_version(v);
        }
        let (state, a) = attrs(&status);
        let entity = Entity::register(EntityDescription::new("light", &key).name(&name).device(&dev), &state, a)?;
        info!("found Govee {sku} ({id}) at {host}");
        self.lights.insert(key, Light { host: host.to_string(), sku, entity, status, misses: 0 });
        Ok(())
    }

    fn refresh(&mut self, key: &str) -> Result<()> {
        let host = self.lights[key].host.clone();
        let got = self.ask(&host, COMMAND_PORT, "devStatus");
        let l = self.lights.get_mut(key).expect("light");
        match got {
            Ok(v) => {
                l.misses = 0;
                l.status = Status::parse(&v);
                let (state, a) = attrs(&l.status);
                l.entity.set(&state, a)?;
                Ok(())
            }
            Err(e) => {
                l.misses += 1;
                if l.misses >= MISSES {
                    l.entity.unavailable()?;
                }
                Err(e)
            }
        }
    }

    fn key_for(&self, entity_id: &str) -> Option<String> {
        self.lights.iter().find(|(_, l)| l.entity.id == entity_id).map(|(k, _)| k.clone())
    }

    /// Carry out `turn_on`, and what the device shows after it. Commands aren't acknowledged,
    /// so the state is what was sent until the next poll says otherwise.
    fn turn_on(&self, call: &ServiceCall, host: &str, mut s: Status) -> Result<Status> {
        self.send(host, "turn", json!({ "value": 1 }))?;
        s.on = true;
        let pct = match (call.f64("brightness"), call.f64("brightness_pct")) {
            (Some(v), _) => Some(v / 255.0 * 100.0),
            (None, Some(v)) => Some(v),
            _ => None,
        };
        if let Some(p) = pct {
            s.brightness = p.round().clamp(1.0, 100.0) as u32;
            self.send(host, "brightness", json!({ "value": s.brightness }))?;
        }
        if let Some(k) = call.f64("color_temp_kelvin") {
            s.kelvin = k.round().clamp(MIN_KELVIN as f64, MAX_KELVIN as f64) as u32;
            let c = json!({ "color": { "r": 0, "g": 0, "b": 0 }, "colorTemInKelvin": s.kelvin });
            self.send(host, "colorwc", c)?;
        } else if let Some(c) = call.data.get("rgb_color") {
            let Some(c) = c.as_array().filter(|c| c.len() == 3) else {
                return Err(Error::invalid("rgb_color needs three numbers"));
            };
            for (i, v) in c.iter().enumerate() {
                s.rgb[i] = v.as_f64().unwrap_or(0.0).round().clamp(0.0, 255.0) as u32;
            }
            s.kelvin = 0;
            let [r, g, b] = s.rgb;
            self.send(host, "colorwc", json!({ "color": { "r": r, "g": g, "b": b }, "colorTemInKelvin": 0 }))?;
        }
        Ok(s)
    }
}

impl Plugin for Govee {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no device addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("govee_lights", "discover")
            .description("Look for new Govee lights on the network.")
            .register()?;
        let poll = Duration::from_secs(cfg.poll_seconds.max(2));
        let sock = UdpSocket::open_on(LISTEN_PORT).map_err(|e| {
            Error::unavailable(format!(
                "can't listen on UDP port {LISTEN_PORT}, where Govee lights answer ({e}); is another Govee integration running on this machine?"
            ))
        })?;
        let mut me = Govee { sock, cfg, lights: BTreeMap::new() };
        me.scan()?;
        info!("{} Govee lights", me.lights.len());
        timers::every("poll", poll)?;
        if me.cfg.discover {
            timers::every("discover", Duration::from_secs(600))?;
        }
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            return self.scan();
        }
        let keys: Vec<String> = self.lights.keys().cloned().collect();
        let mut first_err = None;
        for k in keys {
            if let Err(e) = self.refresh(&k) {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("govee_lights", "discover") {
            let before = self.lights.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.lights.len() - before, "lights": self.lights.len() })));
        }
        for eid in call.entity_ids.clone() {
            let Some(key) = self.key_for(&eid) else { continue };
            let (host, s) = (self.lights[&key].host.clone(), self.lights[&key].status);
            let s = match call.service.as_str() {
                "turn_on" => self.turn_on(&call, &host, s)?,
                "turn_off" => {
                    self.send(&host, "turn", json!({ "value": 0 }))?;
                    Status { on: false, ..s }
                }
                "toggle" => {
                    self.send(&host, "turn", json!({ "value": u8::from(!s.on) }))?;
                    Status { on: !s.on, ..s }
                }
                _ => return Err(call.unsupported()),
            };
            let l = self.lights.get_mut(&key).expect("light");
            l.status = s;
            let (state, a) = attrs(&s);
            l.entity.set(&state, a)?;
            debug!("{} {}: {}", l.sku, call.service, state);
        }
        Ok(None)
    }
}

export_plugin!(Govee);
