//! Elgato lights (Key Light, Key Light Air, Key Light Mini, Ring Light, Light Strip) over
//! their local HTTP API on port 9123.
//!
//! `GET /elgato/accessory-info` names the light (product, serial number, firmware, the name
//! given in Control Center); `GET /elgato/lights` reads `{ numberOfLights, lights: [{ on,
//! brightness, temperature }] }` and `PUT` the same shape changes it. Brightness is 0-100 and
//! temperature is in mireds (143 is about 7000 K, 344 about 2900 K). A Light Strip in color
//! mode answers `hue` (0-360) and `saturation` (0-100) instead of a temperature.
//! `POST /elgato/identify` makes the light blink, and `GET /elgato/battery-info` gives a Key
//! Light Mini's battery level. Lights are found by mDNS (`_elg._tcp`) or typed in.

use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::BTreeMap;

const MDNS: &str = "_elg._tcp.local.";
const PORT: u16 = 9123;
const TIMEOUT: Duration = Duration::from_secs(5);
/// Light features: transition isn't supported, so none.
const FEATURES: u32 = 0;
/// Polls in a row a light can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// The mired range every Elgato light with a temperature takes.
const MIRED_MIN: f64 = 143.0;
const MIRED_MAX: f64 = 344.0;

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

/// `host:port` from what was typed: `192.168.1.30` gets port 9123.
pub fn host_port(h: &str) -> Option<String> {
    let h = h.trim().trim_start_matches("http://").trim_end_matches('/');
    if h.is_empty() || h.contains(char::is_whitespace) || h.contains('/') {
        return None;
    }
    // A bare IPv6 address has more than one colon; leave those as they are.
    if h.contains(':') { Some(h.to_string()) } else { Some(format!("{h}:{PORT}")) }
}

/// One light's state, as `/elgato/lights` gives it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    pub on: bool,
    /// 0-100.
    pub brightness: f64,
    pub mireds: Option<f64>,
    pub hs: Option<(f64, f64)>,
}

impl Shown {
    pub fn parse(lights: &Value) -> Option<Self> {
        let l = lights["lights"].get(0)?;
        let hs = match (l["hue"].as_f64(), l["saturation"].as_f64()) {
            (Some(h), Some(s)) => Some((h, s)),
            _ => None,
        };
        Some(Shown {
            on: l["on"].as_u64().map(|v| v != 0).or(l["on"].as_bool()).unwrap_or(false),
            brightness: l["brightness"].as_f64().unwrap_or(0.0),
            mireds: l["temperature"].as_f64(),
            hs,
        })
    }
}

/// Which color modes a light has, from the first answer: a temperature, a color, or both.
pub fn modes(s: &Shown, strip: bool) -> Vec<&'static str> {
    let mut m = vec![];
    if s.mireds.is_some() || !strip {
        m.push("color_temp");
    }
    if s.hs.is_some() || strip {
        m.push("hs");
    }
    m
}

/// The light's state and attributes.
pub fn light_attrs(s: &Shown, modes: &[&str]) -> (&'static str, Value) {
    let mut a = json!({ "supported_color_modes": modes });
    if modes.contains(&"color_temp") {
        a["min_color_temp_kelvin"] = json!((1_000_000.0 / MIRED_MAX).round() as u32);
        a["max_color_temp_kelvin"] = json!((1_000_000.0 / MIRED_MIN).round() as u32);
    }
    if !s.on {
        return ("off", a);
    }
    a["brightness"] = json!((s.brightness / 100.0 * 255.0).round().clamp(1.0, 255.0) as u8);
    if let Some((h, sat)) = s.hs {
        a["color_mode"] = json!("hs");
        a["hs_color"] = json!([h, sat]);
    } else if let Some(m) = s.mireds {
        a["color_mode"] = json!("color_temp");
        a["color_temp_kelvin"] = json!((1_000_000.0 / m.max(1.0)).round() as u32);
    } else {
        a["color_mode"] = json!(modes.first().copied().unwrap_or("onoff"));
    }
    ("on", a)
}

/// sRGB 0-255 to (hue 0-360, saturation 0-100).
fn rgb_to_hs(r: f64, g: f64, b: f64) -> (f64, f64) {
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max == 0.0 { 0.0 } else { d / max * 100.0 };
    ((h * 10.0).round() / 10.0, (s * 10.0).round() / 10.0)
}

/// The light object to `PUT` for a `light.turn_on` call.
pub fn turn_on_body(call: &ServiceCall, modes: &[&str]) -> Result<Value> {
    let mut l = json!({ "on": 1 });
    let bri = match (call.f64("brightness"), call.f64("brightness_pct")) {
        (Some(v), _) => Some(v / 255.0 * 100.0),
        (None, Some(p)) => Some(p),
        _ => None,
    };
    if let Some(b) = bri {
        if b <= 0.0 {
            l["on"] = json!(0);
        } else {
            l["brightness"] = json!(b.round().clamp(1.0, 100.0) as u32);
        }
    }
    let kelvin = call.f64("color_temp_kelvin").or_else(|| call.f64("kelvin"));
    if let Some(k) = kelvin {
        if !modes.contains(&"color_temp") {
            bail!("this light has no white temperature");
        }
        l["temperature"] = json!((1_000_000.0 / k.max(1.0)).round().clamp(MIRED_MIN, MIRED_MAX) as u32);
    }
    let hs = if let Some(v) = call.data.get("hs_color") {
        let c = v.as_array().filter(|c| c.len() == 2).ok_or_else(|| Error::invalid("hs_color needs 2 numbers"))?;
        Some((c[0].as_f64().unwrap_or(0.0), c[1].as_f64().unwrap_or(0.0)))
    } else if let Some(v) = call.data.get("rgb_color") {
        let c = v.as_array().filter(|c| c.len() == 3).ok_or_else(|| Error::invalid("rgb_color needs 3 numbers"))?;
        let n = |i: usize| c[i].as_f64().unwrap_or(0.0).clamp(0.0, 255.0);
        Some(rgb_to_hs(n(0), n(1), n(2)))
    } else {
        None
    };
    if let Some((h, s)) = hs {
        if !modes.contains(&"hs") {
            bail!("this light has no color, only white");
        }
        l["hue"] = json!(h.rem_euclid(360.0));
        l["saturation"] = json!(s.clamp(0.0, 100.0));
    }
    Ok(l)
}

struct Light {
    host: String,
    name: String,
    modes: Vec<&'static str>,
    shown: Shown,
    entity: Entity,
    identify: Entity,
    battery: Option<Entity>,
    misses: u32,
}

struct Elgato {
    cfg: Cfg,
    /// By serial number.
    lights: BTreeMap<String, Light>,
}

fn send(r: Request) -> Result<Response> {
    r.timeout(TIMEOUT).send_lan(Trust::PublicRoots)?.error_for_status()
}

fn get(host: &str, path: &str) -> Result<Value> {
    send(Request::get(format!("http://{host}/elgato/{path}")))?.json()
}

impl Light {
    fn show(&mut self) -> Result<()> {
        let (state, attrs) = light_attrs(&self.shown, &self.modes);
        self.entity.set(state, attrs)?;
        Ok(())
    }

    fn put(&mut self, light: Value) -> Result<()> {
        let body = json!({ "numberOfLights": 1, "lights": [light] });
        let r = send(Request::new("PUT", format!("http://{}/elgato/lights", self.host)).json(&body)?)?;
        // The answer is the new state; older firmware answers nothing, so read it back.
        let v: Value = r.json().unwrap_or(Value::Null);
        let v = if v["lights"].is_array() { v } else { get(&self.host, "lights")? };
        if let Some(s) = Shown::parse(&v) {
            self.shown = s;
        }
        self.show()
    }

    fn read_battery(&mut self) -> Result<()> {
        if let Some(b) = self.battery.as_mut()
            && let Ok(v) = get(&self.host, "battery-info")
            && let Some(level) = v["level"].as_f64()
        {
            b.set(
                &format!("{:.0}", level.clamp(0.0, 100.0)),
                json!({ "unit_of_measurement": "%", "device_class": "battery", "state_class": "measurement" }),
            )?;
        }
        Ok(())
    }
}

impl Elgato {
    /// Asks a light what it is and adds it (or moves it to its new address).
    fn add(&mut self, host: &str) -> Result<()> {
        let info = get(host, "accessory-info")?;
        let serial = info["serialNumber"].as_str().unwrap_or("").trim().to_string();
        let product = info["productName"].as_str().unwrap_or("").trim().to_string();
        if serial.is_empty() || product.is_empty() {
            bail!("{host} doesn't look like an Elgato light");
        }
        if let Some(l) = self.lights.get_mut(&serial) {
            if l.host != host {
                info!("{} moved to {host}", l.name);
                l.host = host.to_string();
            }
            return Ok(());
        }
        let shown =
            Shown::parse(&get(host, "lights")?).ok_or_else(|| Error::msg(format!("{host} says it has no lights")))?;
        let name =
            info["displayName"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&product).to_string();
        let strip = product.to_ascii_lowercase().contains("strip");
        let modes = modes(&shown, strip);
        let key = serial.to_ascii_lowercase();
        let mut dev = DeviceInfo::new(format!("elgato:{key}"), &name)
            .manufacturer("Elgato")
            .model(&product)
            .sw_version(info["firmwareVersion"].as_str().unwrap_or(""));
        if let Some(mac) = info["macAddress"].as_str() {
            let mac: String = mac.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_ascii_lowercase();
            if mac.len() == 12 {
                dev = dev.mac(mac);
            }
        }
        let (state, attrs) = light_attrs(&shown, &modes);
        let entity = Entity::register(
            EntityDescription::new("light", format!("elgato-{key}")).name(&name).device(&dev).features(FEATURES),
            state,
            attrs,
        )?;
        let identify = Entity::register(
            EntityDescription::new("button", format!("elgato-{key}-identify"))
                .name(format!("{name} Identify"))
                .device(&dev)
                .icon("mdi:help")
                .diagnostic(),
            "unknown",
            json!({}),
        )?;
        let battery = if get(host, "battery-info").is_ok_and(|v| v["level"].is_number()) {
            Some(Entity::register(
                EntityDescription::new("sensor", format!("elgato-{key}-battery"))
                    .name(format!("{name} Battery"))
                    .device(&dev)
                    .unit("%")
                    .device_class("battery")
                    .state_class("measurement"),
                "unknown",
                json!({}),
            )?)
        } else {
            None
        };
        info!("Elgato {product} \"{name}\" at {host}");
        let mut l = Light { host: host.to_string(), name, modes, shown, entity, identify, battery, misses: 0 };
        l.show()?;
        l.read_battery()?;
        self.lights.insert(serial, l);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut hosts: Vec<String> = self.cfg.hosts.iter().filter_map(|h| host_port(h)).collect();
        if self.cfg.discover {
            match browse_mdns(MDNS, Duration::from_secs(3)) {
                Ok(found) => {
                    for s in found {
                        if let Some(ip) = s.addresses.first() {
                            let port = if s.port == 0 { PORT } else { s.port };
                            hosts.push(if ip.contains(':') {
                                format!("[{ip}]:{port}")
                            } else {
                                format!("{ip}:{port}")
                            });
                        }
                    }
                }
                Err(e) => warn!("looking for Elgato lights: {e}"),
            }
        }
        hosts.dedup();
        for h in hosts {
            if let Err(e) = self.add(&h) {
                warn!("{h}: {e}");
            }
        }
        Ok(())
    }

    fn refresh(&mut self, serial: &str, battery: bool) -> Result<()> {
        let l = self.lights.get_mut(serial).expect("light");
        match get(&l.host, "lights").map(|v| Shown::parse(&v)) {
            Ok(Some(s)) => {
                if l.misses >= MISSES {
                    info!("{} answers again", l.name);
                }
                l.misses = 0;
                l.shown = s;
                l.show()?;
                if battery {
                    l.read_battery()?;
                }
                Ok(())
            }
            Ok(None) | Err(_) => {
                l.misses += 1;
                if l.misses == MISSES {
                    warn!("{} at {} isn't answering", l.name, l.host);
                    l.entity.unavailable()?;
                    l.identify.unavailable()?;
                    if let Some(b) = l.battery.as_mut() {
                        b.unavailable()?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl Plugin for Elgato {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no light addresses are set: turn discovery on or add an address");
        }
        for h in &cfg.hosts {
            if !h.trim().is_empty() && host_port(h).is_none() {
                return Err(Error::invalid(format!("{h:?} isn't a light address (like 192.168.1.30)")));
            }
        }
        ServiceDef::new("elgato", "discover").description("Look for new Elgato lights on the network.").register()?;
        let mut me = Elgato { cfg, lights: BTreeMap::new() };
        me.scan()?;
        info!("{} Elgato lights", me.lights.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("battery", Duration::from_secs(300))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            return self.scan();
        }
        let battery = timer == "battery";
        let serials: Vec<String> = self.lights.keys().cloned().collect();
        for s in serials {
            self.refresh(&s, battery)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("elgato", "discover") {
            let before = self.lights.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.lights.len() - before, "lights": self.lights.len() })));
        }
        for eid in &call.entity_ids {
            let Some(l) = self.lights.values_mut().find(|l| l.entity.id == *eid || l.identify.id == *eid) else {
                continue;
            };
            match (call.domain.as_str(), call.service.as_str()) {
                ("button", "press") => {
                    send(Request::post(format!("http://{}/elgato/identify", l.host)))?;
                }
                ("light", "turn_on") => {
                    let body = turn_on_body(&call, &l.modes)?;
                    l.put(body)?
                }
                ("light", "turn_off") => l.put(json!({ "on": 0 }))?,
                ("light", "toggle") => l.put(json!({ "on": if l.shown.on { 0 } else { 1 } }))?,
                _ => return Err(call.unsupported()),
            }
            debug!("{} {}.{}", l.name, call.domain, call.service);
        }
        Ok(None)
    }
}

export_plugin!(Elgato);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(host_port("192.168.1.30").as_deref(), Some("192.168.1.30:9123"));
        assert_eq!(host_port(" http://keylight.local:9123/ ").as_deref(), Some("keylight.local:9123"));
        assert_eq!(host_port(""), None);
        assert_eq!(host_port("a b"), None);
    }

    #[test]
    fn reads_a_key_light() {
        let s = Shown::parse(
            &json!({ "numberOfLights": 1, "lights": [{ "on": 1, "brightness": 40, "temperature": 200 }] }),
        )
        .unwrap();
        assert_eq!(s, Shown { on: true, brightness: 40.0, mireds: Some(200.0), hs: None });
        let m = modes(&s, false);
        assert_eq!(m, vec!["color_temp"]);
        let (st, a) = light_attrs(&s, &m);
        assert_eq!(st, "on");
        assert_eq!(a["brightness"], 102);
        assert_eq!(a["color_temp_kelvin"], 5000);
        assert_eq!(a["min_color_temp_kelvin"], 2907);
        assert_eq!(a["max_color_temp_kelvin"], 6993);
        let (st, a) = light_attrs(&Shown { on: false, ..s }, &m);
        assert_eq!(st, "off");
        assert!(a.get("brightness").is_none());
    }

    #[test]
    fn reads_a_light_strip() {
        let s = Shown::parse(&json!({ "numberOfLights": 1, "lights": [{ "on": 1, "brightness": 100, "hue": 40.0, "saturation": 77.0 }] })).unwrap();
        let m = modes(&s, true);
        assert_eq!(m, vec!["hs"]);
        let (_, a) = light_attrs(&s, &m);
        assert_eq!(a["color_mode"], "hs");
        assert_eq!(a["hs_color"], json!([40.0, 77.0]));
        assert_eq!(rgb_to_hs(255.0, 0.0, 0.0), (0.0, 100.0));
        assert_eq!(rgb_to_hs(0.0, 0.0, 255.0), (240.0, 100.0));
        assert!(Shown::parse(&json!({ "numberOfLights": 0, "lights": [] })).is_none());
    }
}
