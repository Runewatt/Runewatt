//! WiZ lights over their local UDP API (port 38899, JSON).
//!
//! Discovery: a `registration` broadcast; each bulb that answers becomes `{discovered}`.
//! Bulbs typed into `hosts` are used as well, and are all it uses when discovery is off.
//! State: `getPilot`; control: `setPilot`; model: `getSystemConfig` (`moduleName` says
//! whether a bulb does color, tunable white or dimming only). Bulbs don't push changes on
//! their own, so state is polled.

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::BTreeMap;

const PORT: u16 = 38899;
const ANSWER: Duration = Duration::from_millis(800);
const MIN_KELVIN: u32 = 2200;
const MAX_KELVIN: u32 = 6500;
/// Polls in a row a bulb can miss before it shows as unavailable.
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

/// What a bulb can do, from its module name (`ESP01_SHRGB_03`, `ESP56_SHTW3_01`, `ESP06_SHDW9_01`).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Rgb,
    TunableWhite,
    Dimmable,
}

impl Kind {
    fn of(module: &str) -> Self {
        let m = module.to_ascii_uppercase();
        if m.contains("RGB") {
            Kind::Rgb
        } else if m.contains("TW") {
            Kind::TunableWhite
        } else {
            Kind::Dimmable
        }
    }
    fn modes(self) -> Vec<&'static str> {
        match self {
            Kind::Rgb => vec!["color_temp", "rgb"],
            Kind::TunableWhite => vec!["color_temp"],
            Kind::Dimmable => vec!["brightness"],
        }
    }
}

/// `getPilot`'s result: the bulb's state now.
#[derive(Deserialize, Debug, Clone, Default)]
struct Pilot {
    #[serde(default)]
    state: bool,
    #[serde(default)]
    dimming: Option<u32>,
    #[serde(default)]
    temp: Option<u32>,
    #[serde(default)]
    r: Option<u32>,
    #[serde(default)]
    g: Option<u32>,
    #[serde(default)]
    b: Option<u32>,
}

struct Bulb {
    host: String,
    kind: Kind,
    entity: Entity,
    pilot: Pilot,
    misses: u32,
}

struct Wiz {
    sock: UdpSocket,
    cfg: Cfg,
    /// By MAC address.
    bulbs: BTreeMap<String, Bulb>,
    next_id: u64,
}

fn attrs(kind: Kind, p: &Pilot) -> (String, Value) {
    let mut a = json!({ "supported_color_modes": kind.modes() });
    if kind != Kind::Dimmable {
        a["min_color_temp_kelvin"] = json!(MIN_KELVIN);
        a["max_color_temp_kelvin"] = json!(MAX_KELVIN);
    }
    if p.state {
        let rgb = match (p.r, p.g, p.b) {
            (Some(r), Some(g), Some(b)) if kind == Kind::Rgb && r + g + b > 0 => Some([r, g, b]),
            _ => None,
        };
        let mode = match (kind, rgb, p.temp) {
            (Kind::Dimmable, ..) => "brightness",
            (_, Some(_), _) => "rgb",
            _ => "color_temp",
        };
        a["color_mode"] = json!(mode);
        if let Some(d) = p.dimming {
            a["brightness"] = json!(((d.min(100) as f64 / 100.0) * 255.0).round().clamp(1.0, 255.0) as u8);
        }
        if let Some(c) = rgb {
            a["rgb_color"] = json!(c);
        } else if let Some(t) = p.temp.filter(|_| kind != Kind::Dimmable) {
            a["color_temp_kelvin"] = json!(t);
        }
    }
    ((if p.state { "on" } else { "off" }).to_string(), a)
}

/// `a8bb5006033d` -> `a8:bb:50:06:03:3d`.
fn colons(mac: &str) -> String {
    let b = mac.as_bytes();
    b.chunks(2).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(":")
}

impl Wiz {
    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Send `method` to the bulb at `host` and return its `result`, trying twice: UDP can drop.
    fn ask(&mut self, host: &str, method: &str, params: Value) -> Result<Value> {
        let msg = json!({ "id": self.id(), "method": method, "params": params }).to_string();
        for _ in 0..2 {
            let Some(d) = self.sock.request(host, PORT, msg.as_bytes(), 4096, ANSWER)? else { continue };
            let v: Value = serde_json::from_slice(&d.data).map_err(|e| format!("{host}: bad answer: {e}"))?;
            if let Some(e) = v.get("error") {
                bail!("{host}: {method} failed: {}", e.get("message").and_then(Value::as_str).unwrap_or("error"));
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
        Err(Error::unavailable(format!("{host} didn't answer {method}")))
    }

    /// Addresses of the bulbs on the LAN that answer a broadcast.
    fn discover(&mut self) -> Result<Vec<String>> {
        let msg = json!({ "method": "registration", "params": {
            "phoneMac": "AAAAAAAAAAAA", "register": false, "phoneIp": "1.2.3.4", "id": "1" } });
        self.sock.broadcast(PORT, msg.to_string().as_bytes())?;
        let mut found = vec![];
        for d in self.sock.collect(Duration::from_secs(2), 4096) {
            let ok = serde_json::from_slice::<Value>(&d.data)
                .is_ok_and(|v| v.get("method").and_then(Value::as_str) == Some("registration"));
            if ok && d.port == PORT && !found.contains(&d.address) {
                found.push(d.address);
            }
        }
        Ok(found)
    }

    /// Find bulbs (configured and discovered) and add the new ones.
    fn scan(&mut self) -> Result<()> {
        let mut hosts: Vec<String> = self.cfg.hosts.iter().filter(|h| !h.trim().is_empty()).cloned().collect();
        if self.cfg.discover {
            match self.discover() {
                Ok(found) => hosts.extend(found.into_iter().filter(|f| !self.cfg.hosts.contains(f))),
                Err(e) => warn!("couldn't look for WiZ bulbs: {e}"),
            }
        }
        for host in hosts {
            if self.bulbs.values().any(|b| b.host == host) {
                continue;
            }
            if let Err(e) = self.add(&host) {
                warn!("WiZ bulb at {host}: {e}");
            }
        }
        Ok(())
    }

    fn add(&mut self, host: &str) -> Result<()> {
        let sys = self.ask(host, "getSystemConfig", json!({}))?;
        let mac = sys.get("mac").and_then(Value::as_str).ok_or("no MAC address in its answer")?.to_ascii_lowercase();
        let module = sys.get("moduleName").and_then(Value::as_str).unwrap_or_default().to_string();
        let kind = Kind::of(&module);
        if let Some(b) = self.bulbs.get_mut(&mac) {
            // The bulb moved to a new address.
            b.host = host.to_string();
            return Ok(());
        }
        let pilot: Pilot = serde_json::from_value(self.ask(host, "getPilot", json!({}))?)?;
        let name = format!("WiZ {}", &mac[mac.len().saturating_sub(6)..]);
        let mut dev = DeviceInfo::new(format!("wiz:{mac}"), &name).manufacturer("WiZ").mac(colons(&mac));
        if !module.is_empty() {
            dev = dev.model(&module);
        }
        if let Some(fw) = sys.get("fwVersion").and_then(Value::as_str) {
            dev = dev.sw_version(fw);
        }
        let (state, a) = attrs(kind, &pilot);
        let entity = Entity::register(EntityDescription::new("light", &mac).name(&name).device(&dev), &state, a)?;
        info!("found WiZ bulb {mac} ({module}) at {host}");
        self.bulbs.insert(mac, Bulb { host: host.to_string(), kind, entity, pilot, misses: 0 });
        Ok(())
    }

    fn refresh(&mut self, mac: &str) -> Result<()> {
        let host = self.bulbs[mac].host.clone();
        let got = self.ask(&host, "getPilot", json!({})).and_then(|v| Ok(serde_json::from_value::<Pilot>(v)?));
        let b = self.bulbs.get_mut(mac).expect("bulb");
        match got {
            Ok(p) => {
                b.misses = 0;
                let (state, a) = attrs(b.kind, &p);
                b.entity.set(&state, a)?;
                b.pilot = p;
            }
            Err(e) => {
                b.misses += 1;
                if b.misses >= MISSES {
                    b.entity.unavailable()?;
                }
                return Err(e);
            }
        }
        Ok(())
    }

    fn mac_for(&self, entity_id: &str) -> Option<String> {
        self.bulbs.iter().find(|(_, b)| b.entity.id == entity_id).map(|(m, _)| m.clone())
    }

    fn turn_on_params(call: &ServiceCall, b: &Bulb) -> Result<Value> {
        let mut p = json!({ "state": true });
        let pct = match (call.f64("brightness"), call.f64("brightness_pct")) {
            (Some(v), _) => Some(v / 255.0 * 100.0),
            (None, Some(v)) => Some(v),
            _ => None,
        };
        if let Some(pct) = pct {
            // WiZ dims from 10% to 100%.
            p["dimming"] = json!(pct.round().clamp(10.0, 100.0) as u32);
        }
        if let Some(k) = call.f64("color_temp_kelvin") {
            if b.kind == Kind::Dimmable {
                return Err(Error::unsupported("this bulb has no color temperature"));
            }
            p["temp"] = json!((k.round() as u32).clamp(MIN_KELVIN, MAX_KELVIN));
        }
        if let Some(Value::Array(c)) = call.data.get("rgb_color") {
            if b.kind != Kind::Rgb {
                return Err(Error::unsupported("this bulb has no color"));
            }
            let c: Vec<u32> = c.iter().map(|v| v.as_f64().unwrap_or(0.0).clamp(0.0, 255.0) as u32).collect();
            if c.len() != 3 {
                return Err(Error::invalid("rgb_color needs three numbers"));
            }
            p["r"] = json!(c[0]);
            p["g"] = json!(c[1]);
            p["b"] = json!(c[2]);
        }
        Ok(p)
    }
}

impl Plugin for Wiz {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no bulb addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("wiz_lights", "discover").description("Look for new WiZ bulbs on the network.").register()?;
        let poll = Duration::from_secs(cfg.poll_seconds.max(2));
        let mut me = Wiz { sock: UdpSocket::open()?, cfg, bulbs: BTreeMap::new(), next_id: 0 };
        me.scan()?;
        info!("{} WiZ bulbs", me.bulbs.len());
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
        let macs: Vec<String> = self.bulbs.keys().cloned().collect();
        let mut first_err = None;
        for mac in macs {
            if let Err(e) = self.refresh(&mac) {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("wiz_lights", "discover") {
            let before = self.bulbs.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.bulbs.len() - before, "bulbs": self.bulbs.len() })));
        }
        for eid in call.entity_ids.clone() {
            let Some(mac) = self.mac_for(&eid) else { continue };
            let b = &self.bulbs[&mac];
            let params = match call.service.as_str() {
                "turn_on" => Self::turn_on_params(&call, b)?,
                "turn_off" => json!({ "state": false }),
                "toggle" => json!({ "state": !b.pilot.state }),
                _ => return Err(call.unsupported()),
            };
            let host = b.host.clone();
            self.ask(&host, "setPilot", params)?;
            self.refresh(&mac)?;
        }
        Ok(None)
    }
}

export_plugin!(Wiz);
