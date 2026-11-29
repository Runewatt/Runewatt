//! LIFX lights over the LAN protocol (binary, UDP port 56700).
//!
//! Discovery: a tagged `GetService` broadcast; each bulb answers with `StateService` and
//! becomes `{discovered}`. Bulbs typed into `hosts` are used as well. Per bulb: `GetVersion`
//! (product, for what it can do), `GetLabel` (its name) and `LightGet` (its state, polled).
//! Control: `SetLightPower` and `LightSetColor`, both with a transition, acknowledged.

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Instant;

const PORT: u16 = 56700;
const ANSWER: Duration = Duration::from_millis(800);
const MISSES: u32 = 3;
/// Who we are in each packet's `source`, so answers can be told from other controllers'.
const SOURCE: u32 = 0x5257_0001;
/// The light entity's transition support.
const TRANSITION: u32 = 32;

mod msg {
    pub const GET_SERVICE: u16 = 2;
    pub const STATE_SERVICE: u16 = 3;
    pub const GET_LABEL: u16 = 23;
    pub const STATE_LABEL: u16 = 25;
    pub const GET_VERSION: u16 = 32;
    pub const STATE_VERSION: u16 = 33;
    pub const ACK: u16 = 45;
    pub const LIGHT_GET: u16 = 101;
    pub const LIGHT_SET_COLOR: u16 = 102;
    pub const LIGHT_STATE: u16 = 107;
    pub const SET_LIGHT_POWER: u16 = 117;
}

/// Products without color (white or warm-to-white only), from LIFX's product list.
const WHITE_ONLY: &[u32] = &[10, 11, 18, 50, 51, 60, 61, 66, 81, 82, 87, 88, 96];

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

/// A packet: 36-byte header, then the payload. All fields little-endian.
struct Packet {
    target: [u8; 8],
    source: u32,
    sequence: u8,
    kind: u16,
    payload: Vec<u8>,
}

fn encode(target: [u8; 8], sequence: u8, kind: u16, flags: u8, payload: &[u8]) -> Vec<u8> {
    let size = (36 + payload.len()) as u16;
    let tagged = target == [0; 8];
    // protocol 1024, addressable, tagged when it's for every bulb.
    let proto: u16 = 1024 | (1 << 12) | if tagged { 1 << 13 } else { 0 };
    let mut p = Vec::with_capacity(size as usize);
    p.extend_from_slice(&size.to_le_bytes());
    p.extend_from_slice(&proto.to_le_bytes());
    p.extend_from_slice(&SOURCE.to_le_bytes());
    p.extend_from_slice(&target);
    p.extend_from_slice(&[0; 6]);
    p.push(flags);
    p.push(sequence);
    p.extend_from_slice(&[0; 8]);
    p.extend_from_slice(&kind.to_le_bytes());
    p.extend_from_slice(&[0; 2]);
    p.extend_from_slice(payload);
    p
}

fn decode(d: &[u8]) -> Option<Packet> {
    if d.len() < 36 {
        return None;
    }
    let size = u16::from_le_bytes([d[0], d[1]]) as usize;
    if size < 36 || size > d.len() {
        return None;
    }
    let mut target = [0; 8];
    target.copy_from_slice(&d[8..16]);
    Some(Packet {
        target,
        source: u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
        sequence: d[23],
        kind: u16::from_le_bytes([d[32], d[33]]),
        payload: d[36..size].to_vec(),
    })
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    b.get(i..i + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    b.get(i..i + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn label_at(b: &[u8], i: usize) -> String {
    let raw = b.get(i..(i + 32).min(b.len())).unwrap_or_default();
    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).trim().to_string()
}

fn mac_of(target: &[u8; 8]) -> String {
    target[..6].iter().map(|b| format!("{b:02x}")).collect()
}

/// `LightState`: what a bulb shows now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Light {
    hue: u16,
    saturation: u16,
    brightness: u16,
    kelvin: u16,
    power: bool,
}

impl Light {
    fn parse(p: &[u8]) -> Self {
        Light {
            hue: u16_at(p, 0),
            saturation: u16_at(p, 2),
            brightness: u16_at(p, 4),
            kelvin: u16_at(p, 6),
            power: u16_at(p, 10) > 0,
        }
    }
}

struct Bulb {
    host: String,
    target: [u8; 8],
    color: bool,
    entity: Entity,
    light: Light,
    misses: u32,
}

struct Lifx {
    sock: UdpSocket,
    cfg: Cfg,
    /// By MAC address.
    bulbs: BTreeMap<String, Bulb>,
    sequence: u8,
}

fn attrs(color: bool, l: &Light) -> (String, Value) {
    let modes: Vec<&str> = if color { vec!["color_temp", "hs"] } else { vec!["color_temp"] };
    let mut a = json!({
        "supported_color_modes": modes,
        "min_color_temp_kelvin": if color { 1500 } else { 2700 },
        "max_color_temp_kelvin": if color { 9000 } else { 6500 },
    });
    if l.power {
        a["brightness"] = json!(((l.brightness as f64 / 65535.0) * 255.0).round().clamp(1.0, 255.0) as u8);
        if color && l.saturation > 0 {
            a["color_mode"] = json!("hs");
            let h = (l.hue as f64 / 65535.0 * 360.0 * 10.0).round() / 10.0;
            let s = (l.saturation as f64 / 65535.0 * 100.0 * 10.0).round() / 10.0;
            a["hs_color"] = json!([h, s]);
        } else {
            a["color_mode"] = json!("color_temp");
            a["color_temp_kelvin"] = json!(l.kelvin);
        }
    }
    ((if l.power { "on" } else { "off" }).to_string(), a)
}

/// sRGB 0-255 -> (hue 0-360, saturation 0-100, value 0-1).
fn rgb_to_hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max == 0.0 { 0.0 } else { d / max * 100.0 };
    (h, s, max)
}

impl Lifx {
    fn next_seq(&mut self) -> u8 {
        self.sequence = self.sequence.wrapping_add(1);
        self.sequence
    }

    /// Send `kind` to one bulb and wait for an answer of `want`, trying twice.
    fn ask(&mut self, host: &str, target: [u8; 8], kind: u16, payload: &[u8], want: u16) -> Result<Packet> {
        // res_required for gets, ack_required for sets.
        let flags = if want == msg::ACK { 0b10 } else { 0b01 };
        for _ in 0..2 {
            let seq = self.next_seq();
            self.sock.send_to(host, PORT, &encode(target, seq, kind, flags, payload))?;
            let end = Instant::now() + ANSWER;
            loop {
                let left = end.saturating_duration_since(Instant::now());
                let Some(d) = self.sock.receive(1024, left)? else { break };
                let Some(p) = decode(&d.data) else { continue };
                if d.address == host && p.source == SOURCE && p.sequence == seq && p.kind == want {
                    return Ok(p);
                }
            }
        }
        Err(Error::unavailable(format!("{host} didn't answer")))
    }

    /// Addresses and MACs of the bulbs that answer a broadcast.
    fn discover(&mut self) -> Result<Vec<(String, [u8; 8])>> {
        let seq = self.next_seq();
        self.sock.broadcast(PORT, &encode([0; 8], seq, msg::GET_SERVICE, 0b01, &[]))?;
        let mut found: Vec<(String, [u8; 8])> = vec![];
        for d in self.sock.collect(Duration::from_secs(2), 1024) {
            let Some(p) = decode(&d.data) else { continue };
            // service 1 is UDP; the port is where it listens (56700 for every bulb so far).
            let udp_here = p.payload.first() == Some(&1) && u32_at(&p.payload, 1) == PORT as u32;
            if p.kind == msg::STATE_SERVICE && udp_here && d.port == PORT && !found.iter().any(|(a, _)| *a == d.address)
            {
                found.push((d.address, p.target));
            }
        }
        Ok(found)
    }

    fn scan(&mut self) -> Result<()> {
        let mut todo: Vec<(String, [u8; 8])> =
            self.cfg.hosts.iter().filter(|h| !h.trim().is_empty()).map(|h| (h.clone(), [0; 8])).collect();
        if self.cfg.discover {
            match self.discover() {
                Ok(found) => todo.extend(found.into_iter().filter(|(a, _)| !self.cfg.hosts.contains(a))),
                Err(e) => warn!("couldn't look for LIFX bulbs: {e}"),
            }
        }
        for (host, target) in todo {
            if self.bulbs.values().any(|b| b.host == host) {
                continue;
            }
            if let Err(e) = self.add(&host, target) {
                warn!("LIFX bulb at {host}: {e}");
            }
        }
        Ok(())
    }

    fn add(&mut self, host: &str, target: [u8; 8]) -> Result<()> {
        // A typed address's MAC isn't known yet: ask with an all-zero target, which every bulb takes.
        let v = self.ask(host, target, msg::GET_VERSION, &[], msg::STATE_VERSION)?;
        let target = if target == [0; 8] { v.target } else { target };
        let mac = mac_of(&target);
        if let Some(b) = self.bulbs.get_mut(&mac) {
            b.host = host.to_string();
            return Ok(());
        }
        let product = u32_at(&v.payload, 4);
        let color = !WHITE_ONLY.contains(&product);
        let label = label_at(&self.ask(host, target, msg::GET_LABEL, &[], msg::STATE_LABEL)?.payload, 0);
        let light = Light::parse(&self.ask(host, target, msg::LIGHT_GET, &[], msg::LIGHT_STATE)?.payload);
        let name = if label.is_empty() { format!("LIFX {}", &mac[6..]) } else { label };
        let mac_colons = target[..6].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":");
        let dev = DeviceInfo::new(format!("lifx:{mac}"), &name)
            .manufacturer("LIFX")
            .model_id(product.to_string())
            .mac(mac_colons);
        let (state, a) = attrs(color, &light);
        let entity = Entity::register(
            EntityDescription::new("light", &mac).name(&name).features(TRANSITION).device(&dev),
            &state,
            a,
        )?;
        info!("found LIFX bulb {name} ({mac}, product {product}) at {host}");
        self.bulbs.insert(mac, Bulb { host: host.to_string(), target, color, entity, light, misses: 0 });
        Ok(())
    }

    fn refresh(&mut self, mac: &str) -> Result<()> {
        let (host, target) = (self.bulbs[mac].host.clone(), self.bulbs[mac].target);
        let got = self.ask(&host, target, msg::LIGHT_GET, &[], msg::LIGHT_STATE);
        let b = self.bulbs.get_mut(mac).expect("bulb");
        match got {
            Ok(p) => {
                b.misses = 0;
                b.light = Light::parse(&p.payload);
                let (state, a) = attrs(b.color, &b.light);
                b.entity.set(&state, a)?;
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

    /// The color to set for `turn_on`, if the call changes one.
    fn color_for(call: &ServiceCall, b: &Bulb) -> Result<Option<Light>> {
        let mut l = b.light;
        let mut changed = false;
        let level = match (call.f64("brightness"), call.f64("brightness_pct")) {
            (Some(v), _) => Some(v / 255.0),
            (None, Some(v)) => Some(v / 100.0),
            _ => None,
        };
        if let Some(k) = call.f64("color_temp_kelvin") {
            let (lo, hi) = if b.color { (1500.0, 9000.0) } else { (2700.0, 6500.0) };
            l.kelvin = k.clamp(lo, hi).round() as u16;
            l.saturation = 0;
            changed = true;
        }
        let hs = match (call.data.get("hs_color"), call.data.get("rgb_color")) {
            (Some(Value::Array(a)), _) if a.len() == 2 => {
                Some((a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0), None))
            }
            (_, Some(Value::Array(a))) if a.len() == 3 => {
                let c: Vec<f64> = a.iter().map(|v| v.as_f64().unwrap_or(0.0).clamp(0.0, 255.0)).collect();
                let (h, s, v) = rgb_to_hsv(c[0], c[1], c[2]);
                Some((h, s, Some(v)))
            }
            _ => None,
        };
        if let Some((h, s, v)) = hs {
            if !b.color {
                return Err(Error::unsupported("this bulb has no color"));
            }
            l.hue = ((h.rem_euclid(360.0) / 360.0) * 65535.0).round() as u16;
            l.saturation = ((s.clamp(0.0, 100.0) / 100.0) * 65535.0).round() as u16;
            if let (Some(v), None) = (v, level) {
                l.brightness = (v * 65535.0).round() as u16;
            }
            changed = true;
        }
        if let Some(level) = level {
            l.brightness = (level.clamp(0.0, 1.0) * 65535.0).round() as u16;
            changed = true;
        }
        Ok(changed.then_some(l))
    }

    fn set_power(&mut self, host: &str, target: [u8; 8], on: bool, ms: u32) -> Result<()> {
        let mut p = Vec::with_capacity(6);
        p.extend_from_slice(&(if on { 65535u16 } else { 0 }).to_le_bytes());
        p.extend_from_slice(&ms.to_le_bytes());
        self.ask(host, target, msg::SET_LIGHT_POWER, &p, msg::ACK).map(|_| ())
    }

    fn set_color(&mut self, host: &str, target: [u8; 8], l: &Light, ms: u32) -> Result<()> {
        let mut p = vec![0u8];
        for v in [l.hue, l.saturation, l.brightness, l.kelvin] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&ms.to_le_bytes());
        self.ask(host, target, msg::LIGHT_SET_COLOR, &p, msg::ACK).map(|_| ())
    }
}

impl Plugin for Lifx {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no bulb addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("lifx_lights", "discover").description("Look for new LIFX bulbs on the network.").register()?;
        let poll = Duration::from_secs(cfg.poll_seconds.max(2));
        let mut me = Lifx { sock: UdpSocket::open()?, cfg, bulbs: BTreeMap::new(), sequence: 0 };
        me.scan()?;
        info!("{} LIFX bulbs", me.bulbs.len());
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
        if call.is("lifx_lights", "discover") {
            let before = self.bulbs.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.bulbs.len() - before, "bulbs": self.bulbs.len() })));
        }
        let ms = call.f64("transition").map_or(0, |t| (t.max(0.0) * 1000.0).round() as u32);
        for eid in call.entity_ids.clone() {
            let Some(mac) = self.mac_for(&eid) else { continue };
            let b = &self.bulbs[&mac];
            let (host, target, power) = (b.host.clone(), b.target, b.light.power);
            match call.service.as_str() {
                "turn_on" => {
                    if let Some(l) = Self::color_for(&call, b)? {
                        // Set the color first, so it doesn't flash the old one.
                        self.set_color(&host, target, &l, if power { ms } else { 0 })?;
                    }
                    self.set_power(&host, target, true, ms)?;
                }
                "turn_off" => self.set_power(&host, target, false, ms)?,
                "toggle" => self.set_power(&host, target, !power, ms)?,
                _ => return Err(call.unsupported()),
            }
            self.refresh(&mac)?;
        }
        Ok(None)
    }
}

export_plugin!(Lifx);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_round_trips() {
        let p = encode([1, 2, 3, 4, 5, 6, 0, 0], 7, msg::LIGHT_GET, 0b01, &[9, 9]);
        assert_eq!(p.len(), 38);
        assert_eq!(u16_at(&p, 2), 0x1400);
        let d = decode(&p).unwrap();
        assert_eq!((d.sequence, d.kind, d.source, d.payload.as_slice()), (7, msg::LIGHT_GET, SOURCE, &[9u8, 9][..]));
        assert_eq!(mac_of(&d.target), "010203040506");
        assert_eq!(u16_at(&encode([0; 8], 1, msg::GET_SERVICE, 0, &[]), 2), 0x3400);
    }

    #[test]
    fn rgb_to_hue_and_saturation() {
        assert_eq!(rgb_to_hsv(255.0, 0.0, 0.0), (0.0, 100.0, 1.0));
        let (h, s, _) = rgb_to_hsv(0.0, 0.0, 255.0);
        assert_eq!((h.round(), s.round()), (240.0, 100.0));
    }
}
