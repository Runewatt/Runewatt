//! Yeelight lights over their LAN protocol.
//!
//! Discovery: an SSDP-style `M-SEARCH` (`ST: wifi_bulb`) to multicast group 239.255.255.250
//! port 1982, or straight to each address typed into `hosts`; each bulb answers with its id,
//! model, what it supports and its state. Control: JSON lines over TCP port 55443, one
//! connection per bulb, kept open. Bulbs send `props` notifications on that connection when
//! anything changes, so state between polls comes from them too. "LAN Control" has to be
//! switched on per bulb in the Yeelight app.

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::BTreeMap;

const GROUP: &str = "239.255.255.250";
const SEARCH_PORT: u16 = 1982;
const PORT: u16 = 55443;
const IO: Duration = Duration::from_secs(2);
const SEARCH: &[u8] =
    b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1982\r\nMAN: \"ssdp:discover\"\r\nST: wifi_bulb\r\n";
const PROPS: [&str; 6] = ["power", "bright", "ct", "rgb", "color_mode", "name"];
/// Polls in a row a bulb can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// The light entity's transition support.
const TRANSITION: u32 = 32;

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
    30
}

/// What a bulb can do, from the methods its search answer says it supports.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Color,
    White,
    Dimmable,
}

impl Kind {
    fn of(support: &str) -> Self {
        let has = |m: &str| support.split_whitespace().any(|s| s == m);
        if has("set_rgb") {
            Kind::Color
        } else if has("set_ct_abx") {
            Kind::White
        } else {
            Kind::Dimmable
        }
    }
    fn modes(self) -> Vec<&'static str> {
        match self {
            Kind::Color => vec!["color_temp", "rgb"],
            Kind::White => vec!["color_temp"],
            Kind::Dimmable => vec!["brightness"],
        }
    }
    fn kelvin(self) -> (u32, u32) {
        if self == Kind::Color { (1700, 6500) } else { (2700, 6500) }
    }
}

/// A bulb's state, as `get_prop`, the search answer and `props` notifications give it.
#[derive(Debug, Clone, Default, PartialEq)]
struct Props {
    on: bool,
    /// 1-100.
    bright: u32,
    ct: u32,
    rgb: u32,
    /// 1 RGB, 2 color temperature, 3 HSV.
    color_mode: u32,
    name: String,
}

impl Props {
    /// Apply one property, as a string or a number.
    fn set(&mut self, key: &str, v: &Value) {
        let n = || v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).unwrap_or(0) as u32;
        match key {
            "power" => self.on = v.as_str() == Some("on"),
            "bright" => self.bright = n().min(100),
            "ct" => self.ct = n(),
            "rgb" => self.rgb = n() & 0xff_ffff,
            "color_mode" => self.color_mode = n(),
            "name" => self.name = v.as_str().unwrap_or_default().to_string(),
            _ => {}
        }
    }
}

fn attrs(kind: Kind, p: &Props) -> (String, Value) {
    let (lo, hi) = kind.kelvin();
    let mut a = json!({ "supported_color_modes": kind.modes() });
    if kind != Kind::Dimmable {
        a["min_color_temp_kelvin"] = json!(lo);
        a["max_color_temp_kelvin"] = json!(hi);
    }
    if p.on {
        a["brightness"] = json!(((p.bright as f64 / 100.0) * 255.0).round().clamp(1.0, 255.0) as u8);
        match kind {
            Kind::Dimmable => a["color_mode"] = json!("brightness"),
            Kind::Color if p.color_mode == 1 => {
                a["color_mode"] = json!("rgb");
                a["rgb_color"] = json!([p.rgb >> 16, (p.rgb >> 8) & 0xff, p.rgb & 0xff]);
            }
            _ => {
                a["color_mode"] = json!("color_temp");
                a["color_temp_kelvin"] = json!(p.ct);
            }
        }
    }
    ((if p.on { "on" } else { "off" }).to_string(), a)
}

/// A search answer's headers, lowercased keys.
fn headers(d: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(d)
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect()
}

struct Bulb {
    host: String,
    kind: Kind,
    entity: Entity,
    props: Props,
    conn: Option<TcpConn>,
    misses: u32,
}

impl Bulb {
    fn publish(&mut self) -> Result<()> {
        let (state, a) = attrs(self.kind, &self.props);
        self.entity.set(&state, a).map(|_| ())
    }

    /// Call `method` and return its result, connecting first if need be. Notifications read
    /// on the way update the state. A failure drops the connection, to be made again next time.
    fn call(&mut self, next_id: &mut u64, method: &str, params: Value) -> Result<Value> {
        let got = self.try_call(next_id, method, params);
        if got.is_err() {
            self.conn = None;
        }
        got
    }

    fn try_call(&mut self, next_id: &mut u64, method: &str, params: Value) -> Result<Value> {
        if self.conn.is_none() {
            self.conn = Some(TcpConn::connect(&self.host, PORT, IO)?);
        }
        *next_id += 1;
        let id = *next_id;
        let line = json!({ "id": id, "method": method, "params": params }).to_string() + "\r\n";
        let conn = self.conn.as_ref().expect("connected");
        conn.write(line.as_bytes())?;
        loop {
            let raw = conn.read_until(b"\n", 4096, IO)?;
            let Ok(v) = serde_json::from_slice::<Value>(&raw) else { continue };
            if v["method"] == "props" {
                if let Some(p) = v["params"].as_object() {
                    for (k, val) in p {
                        self.props.set(k, val);
                    }
                }
                continue;
            }
            if v["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(e) = v.get("error") {
                bail!("{method} failed: {}", e["message"].as_str().unwrap_or("error"));
            }
            return Ok(v["result"].clone());
        }
    }
}

struct Yeelight {
    sock: UdpSocket,
    cfg: Cfg,
    /// By bulb id.
    bulbs: BTreeMap<String, Bulb>,
    next_id: u64,
}

impl Yeelight {
    /// (address, search answer headers) of each bulb that answers.
    fn search(&self) -> Result<Vec<(String, BTreeMap<String, String>)>> {
        if self.cfg.discover
            && let Err(e) = self.sock.multicast(GROUP, SEARCH_PORT, SEARCH)
        {
            warn!("couldn't look for Yeelight bulbs: {e}");
        }
        for h in self.cfg.hosts.iter().map(|h| h.trim()).filter(|h| !h.is_empty()) {
            if let Err(e) = self.sock.send_to(h, SEARCH_PORT, SEARCH) {
                warn!("Yeelight bulb at {h}: {e}");
            }
        }
        let mut found: Vec<(String, BTreeMap<String, String>)> = vec![];
        for d in self.sock.collect(Duration::from_secs(2), 2048) {
            let h = headers(&d.data);
            if h.get("location").is_some_and(|l| l.starts_with("yeelight://"))
                && h.contains_key("id")
                && !found.iter().any(|(a, _)| *a == d.address)
            {
                found.push((d.address, h));
            }
        }
        Ok(found)
    }

    fn scan(&mut self) -> Result<()> {
        for (host, h) in self.search()? {
            let id = h["id"].trim_start_matches("0x").to_ascii_lowercase();
            if let Some(b) = self.bulbs.get_mut(&id) {
                if b.host != host {
                    b.host = host;
                    b.conn = None;
                }
                continue;
            }
            if let Err(e) = self.add(&host, &id, &h) {
                warn!("Yeelight bulb at {host}: {e}");
            }
        }
        Ok(())
    }

    fn add(&mut self, host: &str, id: &str, h: &BTreeMap<String, String>) -> Result<()> {
        let kind = Kind::of(h.get("support").map_or("", String::as_str));
        let model = h.get("model").cloned().unwrap_or_else(|| "yeelight".into());
        let mut props = Props::default();
        for k in PROPS {
            if let Some(v) = h.get(k) {
                props.set(k, &json!(v));
            }
        }
        let short = &id[id.len().saturating_sub(4)..];
        let name = if props.name.is_empty() { format!("Yeelight {model} {short}") } else { props.name.clone() };
        let mut dev = DeviceInfo::new(format!("yeelight:{id}"), &name).manufacturer("Yeelight").model_id(&model);
        if let Some(v) = h.get("fw_ver") {
            dev = dev.sw_version(v);
        }
        let (state, a) = attrs(kind, &props);
        let desc = EntityDescription::new("light", id).name(&name).features(TRANSITION).device(&dev);
        let entity = Entity::register(desc, &state, a)?;
        info!("found Yeelight {model} ({id}) at {host}");
        self.bulbs.insert(id.to_string(), Bulb { host: host.to_string(), kind, entity, props, conn: None, misses: 0 });
        Ok(())
    }

    fn refresh(&mut self, id: &str) -> Result<()> {
        let b = self.bulbs.get_mut(id).expect("bulb");
        match b.call(&mut self.next_id, "get_prop", json!(PROPS)) {
            Ok(r) => {
                b.misses = 0;
                for (k, v) in PROPS.iter().zip(r.as_array().into_iter().flatten()) {
                    b.props.set(k, v);
                }
                b.publish()
            }
            Err(e) => {
                b.misses += 1;
                if b.misses >= MISSES {
                    b.entity.unavailable()?;
                }
                Err(e)
            }
        }
    }

    fn id_for(&self, entity_id: &str) -> Option<String> {
        self.bulbs.iter().find(|(_, b)| b.entity.id == entity_id).map(|(k, _)| k.clone())
    }

    fn turn_on(&mut self, id: &str, call: &ServiceCall, effect: &str, ms: u64) -> Result<()> {
        let mut n = self.next_id;
        let b = self.bulbs.get_mut(id).expect("bulb");
        let (lo, hi) = b.kind.kelvin();
        let ct = call.f64("color_temp_kelvin");
        let rgb = call.data.get("rgb_color");
        if ct.is_some() && b.kind == Kind::Dimmable {
            return Err(Error::unsupported("this bulb has no color temperature"));
        }
        if rgb.is_some() && b.kind != Kind::Color {
            return Err(Error::unsupported("this bulb has no color"));
        }
        let rgb = match rgb {
            Some(c) => {
                let Some(c) = c.as_array().filter(|c| c.len() == 3) else {
                    return Err(Error::invalid("rgb_color needs three numbers"));
                };
                let c: Vec<u32> =
                    c.iter().map(|v| v.as_f64().unwrap_or(0.0).round().clamp(0.0, 255.0) as u32).collect();
                // Black isn't a color Yeelight takes.
                Some(((c[0] << 16) | (c[1] << 8) | c[2]).max(1))
            }
            None => None,
        };
        let bright = match (call.f64("brightness"), call.f64("brightness_pct")) {
            (Some(v), _) => Some(v / 255.0 * 100.0),
            (None, Some(v)) => Some(v),
            _ => None,
        };
        let result = (|| {
            // Bulbs refuse changes while off.
            if !b.props.on {
                b.call(&mut n, "set_power", json!(["on", effect, ms]))?;
            }
            if let Some(v) = bright {
                b.call(&mut n, "set_bright", json!([v.round().clamp(1.0, 100.0) as u32, effect, ms]))?;
            }
            if let Some(k) = ct {
                b.call(&mut n, "set_ct_abx", json!([k.round().clamp(lo as f64, hi as f64) as u32, effect, ms]))?;
            } else if let Some(c) = rgb {
                b.call(&mut n, "set_rgb", json!([c, effect, ms]))?;
            }
            Ok(())
        })();
        self.next_id = n;
        result
    }
}

impl Plugin for Yeelight {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no bulb addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("yeelight_lights", "discover")
            .description("Look for new Yeelight bulbs on the network.")
            .register()?;
        let poll = Duration::from_secs(cfg.poll_seconds.max(5));
        let mut me = Yeelight { sock: UdpSocket::open()?, cfg, bulbs: BTreeMap::new(), next_id: 0 };
        me.scan()?;
        info!("{} Yeelight bulbs", me.bulbs.len());
        timers::every("poll", poll)?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            return self.scan();
        }
        let ids: Vec<String> = self.bulbs.keys().cloned().collect();
        let mut first_err = None;
        for id in ids {
            if let Err(e) = self.refresh(&id) {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("yeelight_lights", "discover") {
            let before = self.bulbs.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.bulbs.len() - before, "bulbs": self.bulbs.len() })));
        }
        // Yeelight's shortest smooth change is 30 ms; none at all is "sudden".
        let ms = call.f64("transition").map_or(0, |t| (t.max(0.0) * 1000.0).round() as u64);
        let (effect, ms) = if ms == 0 { ("sudden", 0) } else { ("smooth", ms.max(30)) };
        for eid in call.entity_ids.clone() {
            let Some(id) = self.id_for(&eid) else { continue };
            match call.service.as_str() {
                "turn_on" => self.turn_on(&id, &call, effect, ms)?,
                "turn_off" | "toggle" => {
                    let b = self.bulbs.get_mut(&id).expect("bulb");
                    let to = if call.service == "toggle" && !b.props.on { "on" } else { "off" };
                    b.call(&mut self.next_id, "set_power", json!([to, effect, ms]))?;
                }
                _ => return Err(call.unsupported()),
            }
            self.refresh(&id)?;
        }
        Ok(None)
    }
}

export_plugin!(Yeelight);
