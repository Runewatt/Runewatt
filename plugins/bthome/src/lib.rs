//! BTHome v2 Bluetooth sensors, heard directly by the host's adapter (`runewatt:ble`).
//!
//! BTHome devices (Shelly BLU, thermometers flashed with PVVX or ATC firmware, b-parasite,
//! DIY ESP32 sensors ...) put their readings in service data for UUID 0xFCD2: one device-info
//! byte (bit 0 encrypted, bit 1 MAC included, bit 2 sends only on events, bits 5-7 version 2),
//! then objects of `id | little-endian value`. Object sizes come from the spec's table, so
//! decoding stops at an id it doesn't know.
//!
//! Encrypted devices use AES-CCM with the device's 16-byte bindkey: the nonce is the MAC,
//! `d2 fc`, the device-info byte and a 4-byte counter, and the payload ends with that
//! counter and a 4-byte tag. Packets with an older counter are dropped as replays.
//!
//! It only listens: the one grant is `ble:scan:service:fcd2`, so it hears nothing else.

use aes::Aes128;
use ccm::Ccm;
use ccm::aead::generic_array::GenericArray;
use ccm::aead::{Aead, KeyInit};
use ccm::consts::{U4, U13};
use runewatt_plugin_sdk::ble::{self, Advertisement};
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;

const SERVICE: &str = "fcd2";
/// How often it collects what the adapter heard.
const LISTEN: Duration = Duration::from_secs(1);
/// Readings a device repeats with the same packet id within this window are the same packet.
const SAME_PACKET_MS: u64 = 60_000;

#[derive(Deserialize)]
struct Cfg {
    /// `<address> <bindkey>`, one per encrypted device.
    #[serde(default)]
    keys: Vec<String>,
    /// Sensors that send on a schedule go unavailable after this long without a word.
    #[serde(default = "default_unavailable")]
    unavailable_minutes: u64,
}
fn default_unavailable() -> u64 {
    60
}

/// `AA:BB:CC:DD:EE:FF`, from any case, with `:` or `-`.
fn address(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-')).collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let up = hex.to_ascii_uppercase();
    Some((0..6).map(|i| &up[2 * i..2 * i + 2]).collect::<Vec<_>>().join(":"))
}

fn mac_bytes(addr: &str) -> [u8; 6] {
    let mut out = [0; 6];
    for (o, h) in out.iter_mut().zip(addr.split(':')) {
        *o = u8::from_str_radix(h, 16).unwrap_or(0);
    }
    out
}

/// The `keys` setting: `<address> <32 hex digits>` (or `=` between them).
fn parse_keys(lines: &[String]) -> Result<BTreeMap<String, [u8; 16]>> {
    let mut out = BTreeMap::new();
    for line in lines.iter().flat_map(|l| l.lines()).map(str::trim).filter(|l| !l.is_empty()) {
        let mut parts = line.split(|c: char| c.is_whitespace() || c == '=').filter(|p| !p.is_empty());
        let (Some(a), Some(k), None) = (parts.next(), parts.next(), parts.next()) else {
            bail!("\"{line}\": write a device's address, a space and its bindkey");
        };
        let a = address(a).ok_or_else(|| Error::invalid(format!("\"{a}\" isn't a Bluetooth address")))?;
        if k.len() != 32 || !k.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!("the bindkey for {a} should be 32 hex digits");
        }
        let mut key = [0; 16];
        for (i, b) in key.iter_mut().enumerate() {
            *b = u8::from_str_radix(&k[2 * i..2 * i + 2], 16).unwrap_or(0);
        }
        out.insert(a, key);
    }
    Ok(out)
}

/// A sensor object: (id, bytes, signed, divisor, key, unit, device class, counts up).
type Measure = (u8, usize, bool, f64, &'static str, &'static str, &'static str, bool);
const MEASURES: &[Measure] = &[
    (0x01, 1, false, 1.0, "battery", "%", "battery", false),
    (0x02, 2, true, 100.0, "temperature", "°C", "temperature", false),
    (0x03, 2, false, 100.0, "humidity", "%", "humidity", false),
    (0x04, 3, false, 100.0, "pressure", "hPa", "pressure", false),
    (0x05, 3, false, 100.0, "illuminance", "lx", "illuminance", false),
    (0x06, 2, false, 100.0, "weight", "kg", "weight", false),
    (0x07, 2, false, 100.0, "weight", "lb", "weight", false),
    (0x08, 2, true, 100.0, "dew_point", "°C", "temperature", false),
    (0x09, 1, false, 1.0, "count", "", "", false),
    (0x0A, 3, false, 1000.0, "energy", "kWh", "energy", true),
    (0x0B, 3, false, 100.0, "power", "W", "power", false),
    (0x0C, 2, false, 1000.0, "voltage", "V", "voltage", false),
    (0x0D, 2, false, 1.0, "pm25", "µg/m³", "pm25", false),
    (0x0E, 2, false, 1.0, "pm10", "µg/m³", "pm10", false),
    (0x12, 2, false, 1.0, "co2", "ppm", "carbon_dioxide", false),
    (0x13, 2, false, 1.0, "tvoc", "µg/m³", "volatile_organic_compounds", false),
    (0x14, 2, false, 100.0, "moisture", "%", "moisture", false),
    (0x2E, 1, false, 1.0, "humidity", "%", "humidity", false),
    (0x2F, 1, false, 1.0, "moisture", "%", "moisture", false),
    (0x3D, 2, false, 1.0, "count", "", "", false),
    (0x3E, 4, false, 1.0, "count", "", "", false),
    (0x3F, 2, true, 10.0, "rotation", "°", "", false),
    (0x40, 2, false, 1.0, "distance", "mm", "distance", false),
    (0x41, 2, false, 10.0, "distance", "m", "distance", false),
    (0x42, 3, false, 1000.0, "duration", "s", "duration", false),
    (0x43, 2, false, 1000.0, "current", "A", "current", false),
    (0x44, 2, false, 100.0, "speed", "m/s", "speed", false),
    (0x45, 2, true, 10.0, "temperature", "°C", "temperature", false),
    (0x46, 1, false, 10.0, "uv_index", "", "", false),
    (0x47, 2, false, 10.0, "volume", "L", "volume", false),
    (0x48, 2, false, 1.0, "volume", "mL", "volume", false),
    (0x49, 2, false, 1000.0, "flow_rate", "m³/h", "volume_flow_rate", false),
    (0x4A, 2, false, 10.0, "voltage", "V", "voltage", false),
    (0x4B, 3, false, 1000.0, "gas", "m³", "gas", true),
    (0x4C, 4, false, 1000.0, "gas", "m³", "gas", true),
    (0x4D, 4, false, 1000.0, "energy", "kWh", "energy", true),
    (0x4E, 4, false, 1000.0, "volume", "L", "volume", true),
    (0x4F, 4, false, 1000.0, "water", "L", "water", true),
];

/// A one-byte on/off object: (id, key, device class).
const BINARIES: &[(u8, &str, &str)] = &[
    (0x0F, "generic", ""),
    (0x10, "power", "power"),
    (0x11, "opening", "opening"),
    (0x15, "battery_low", "battery"),
    (0x16, "battery_charging", "battery_charging"),
    (0x17, "carbon_monoxide", "carbon_monoxide"),
    (0x18, "cold", "cold"),
    (0x19, "connectivity", "connectivity"),
    (0x1A, "door", "door"),
    (0x1B, "garage_door", "garage_door"),
    (0x1C, "gas", "gas"),
    (0x1D, "heat", "heat"),
    (0x1E, "light", "light"),
    (0x1F, "lock", "lock"),
    (0x20, "moisture", "moisture"),
    (0x21, "motion", "motion"),
    (0x22, "moving", "moving"),
    (0x23, "occupancy", "occupancy"),
    (0x24, "plug", "plug"),
    (0x25, "presence", "presence"),
    (0x26, "problem", "problem"),
    (0x27, "running", "running"),
    (0x28, "safety", "safety"),
    (0x29, "smoke", "smoke"),
    (0x2A, "sound", "sound"),
    (0x2B, "tamper", "tamper"),
    (0x2C, "vibration", "vibration"),
    (0x2D, "window", "window"),
];

const PACKET_ID: u8 = 0x00;
const BUTTON: u8 = 0x3A;
const DIMMER: u8 = 0x3C;
const BUTTON_EVENTS: &[&str] =
    &["none", "press", "double_press", "triple_press", "long_press", "long_double_press", "long_triple_press"];

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Measure {
        key: &'static str,
        value: f64,
        unit: &'static str,
        class: &'static str,
        total: bool,
    },
    Binary {
        key: &'static str,
        on: bool,
        class: &'static str,
    },
    /// A button press or dimmer turn: (class, event, steps).
    Event {
        class: &'static str,
        kind: String,
        steps: Option<u8>,
    },
}

/// What a device's objects said, and its packet id when it sends one.
pub fn decode_objects(mut b: &[u8]) -> (Option<u8>, Vec<Reading>) {
    let (mut pid, mut out) = (None, vec![]);
    while let Some((&id, rest)) = b.split_first() {
        b = rest;
        let take = |b: &mut &[u8], n: usize| -> Option<Vec<u8>> {
            let v = b.get(..n)?.to_vec();
            *b = &b[n..];
            Some(v)
        };
        match id {
            PACKET_ID => {
                let Some(v) = take(&mut b, 1) else { break };
                pid = Some(v[0]);
            }
            BUTTON => {
                let Some(v) = take(&mut b, 1) else { break };
                let kind = match v[0] {
                    0x80 => "hold_press".to_string(),
                    0xFE => "hold".to_string(),
                    e => BUTTON_EVENTS.get(e as usize).map_or_else(|| format!("event_{e}"), |s| s.to_string()),
                };
                out.push(Reading::Event { class: "button", kind, steps: None });
            }
            DIMMER => {
                let Some(v) = take(&mut b, 2) else { break };
                let kind = match v[0] {
                    0 => "none",
                    1 => "rotate_left",
                    2 => "rotate_right",
                    _ => "unknown",
                };
                out.push(Reading::Event { class: "dimmer", kind: kind.into(), steps: Some(v[1]) });
            }
            _ => {
                if let Some(&(_, key, class)) = BINARIES.iter().find(|o| o.0 == id) {
                    let Some(v) = take(&mut b, 1) else { break };
                    out.push(Reading::Binary { key, on: v[0] != 0, class });
                    continue;
                }
                let Some(&(_, n, signed, div, key, unit, class, total)) = MEASURES.iter().find(|o| o.0 == id) else {
                    break;
                };
                let Some(raw) = take(&mut b, n) else { break };
                let mut v: i64 = 0;
                for (j, x) in raw.iter().enumerate() {
                    v |= (*x as i64) << (8 * j);
                }
                if signed && raw[n - 1] & 0x80 != 0 {
                    v -= 1 << (8 * n);
                }
                out.push(Reading::Measure { key, value: v as f64 / div, unit, class, total });
            }
        }
    }
    (pid, out)
}

#[derive(Debug, PartialEq)]
pub enum Packet {
    /// Not BTHome v2.
    NotBthome,
    /// Encrypted, and no bindkey for it.
    NeedsKey,
    /// Encrypted, and the bindkey didn't open it.
    BadKey,
    /// A decoded packet: whether the device sends only on events, the encryption counter.
    Readings { trigger: bool, counter: Option<u32>, pid: Option<u8>, readings: Vec<Reading> },
}

/// Decode BTHome v2 service data (the bytes after the UUID) from `addr`.
pub fn decode(addr: &str, sd: &[u8], key: Option<&[u8; 16]>) -> Packet {
    let Some(&info) = sd.first() else { return Packet::NotBthome };
    if info >> 5 != 2 {
        return Packet::NotBthome;
    }
    let (encrypted, has_mac, trigger) = (info & 1 == 1, info & 2 == 2, info & 4 == 4);
    let start = if has_mac { 7 } else { 1 };
    let Some(body) = sd.get(start..) else { return Packet::NotBthome };
    if !encrypted {
        let (pid, readings) = decode_objects(body);
        return Packet::Readings { trigger, counter: None, pid, readings };
    }
    let Some(key) = key else { return Packet::NeedsKey };
    if body.len() < 8 {
        return Packet::BadKey;
    }
    let (ct, tail) = body.split_at(body.len() - 8);
    let (count, mic) = tail.split_at(4);
    let mut nonce = Vec::with_capacity(13);
    nonce.extend_from_slice(&mac_bytes(addr));
    nonce.extend_from_slice(&[0xD2, 0xFC, info]);
    nonce.extend_from_slice(count);
    let cipher = Ccm::<Aes128, U4, U13>::new(GenericArray::from_slice(key));
    let sealed = [ct, mic].concat();
    let Ok(plain) = cipher.decrypt(GenericArray::from_slice(&nonce), sealed.as_slice()) else {
        return Packet::BadKey;
    };
    let counter = u32::from_le_bytes([count[0], count[1], count[2], count[3]]);
    let (pid, readings) = decode_objects(&plain);
    Packet::Readings { trigger, counter: Some(counter), pid, readings }
}

struct Device {
    name: String,
    device: DeviceInfo,
    last_pid: Option<u8>,
    last_counter: Option<u32>,
    last_seen: u64,
    /// Sends only when something happens (a door, a button), so silence isn't trouble.
    trigger: bool,
    entities: BTreeMap<String, Entity>,
}

struct Bthome {
    cfg: Cfg,
    keys: BTreeMap<String, [u8; 16]>,
    devices: BTreeMap<String, Device>,
    /// Devices it told about a missing or wrong key already.
    warned: BTreeMap<String, Packet>,
    trouble: Option<String>,
}

fn title(slot: &str) -> String {
    let label = slot.replace('_', " ");
    let mut c = label.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn number(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }
}

impl Bthome {
    fn listen(&mut self) -> Result<()> {
        loop {
            let ads = match ble::advertisements(256, Duration::ZERO) {
                Ok(a) => a,
                // No Bluetooth backend on this host at all: nothing will change.
                Err(e) if e.is_unsupported() => return Err(e),
                Err(e) => {
                    let msg = e.to_string();
                    if self.trouble.as_deref() != Some(msg.as_str()) {
                        warn!("can't hear Bluetooth devices: {msg}");
                        self.trouble = Some(msg);
                    }
                    return Ok(());
                }
            };
            if self.trouble.take().is_some() {
                info!("hearing Bluetooth devices again");
            }
            let n = ads.len();
            for ad in ads {
                if let Err(e) = self.heard(&ad) {
                    warn!("{}: {e}", ad.address);
                }
            }
            if n < 256 {
                return Ok(());
            }
        }
    }

    fn heard(&mut self, ad: &Advertisement) -> Result<()> {
        let Some(sd) = ad.service_data_for(SERVICE) else { return Ok(()) };
        let Some(addr) = address(&ad.address) else { return Ok(()) };
        let (trigger, counter, pid, readings) = match decode(&addr, sd, self.keys.get(&addr)) {
            Packet::Readings { trigger, counter, pid, readings } => (trigger, counter, pid, readings),
            Packet::NotBthome => return Ok(()),
            bad => {
                if self.warned.get(&addr) != Some(&bad) {
                    match bad {
                        Packet::NeedsKey => warn!("{addr} sends encrypted readings: add its bindkey in the settings"),
                        _ => warn!("{addr}: its bindkey doesn't open its readings; check the key in the settings"),
                    }
                    self.warned.insert(addr.clone(), bad);
                }
                return Ok(());
            }
        };
        self.warned.remove(&addr);
        let now = timers::now_ms();
        let d = self.devices.entry(addr.clone()).or_insert_with(|| {
            let name = ad.name.clone().unwrap_or_else(|| format!("BTHome {}", addr[12..].replace(':', "")));
            info!("BTHome device {addr} ({name})");
            Device {
                device: DeviceInfo::new(format!("bthome:{addr}"), &name)
                    .manufacturer("BTHome")
                    .connection("bluetooth", addr.clone()),
                name,
                last_pid: None,
                last_counter: None,
                last_seen: 0,
                trigger,
                entities: BTreeMap::new(),
            }
        });
        if let (Some(c), Some(last)) = (counter, d.last_counter) {
            // An older counter is a replay, unless the device restarted (counters start at 0).
            if c == last || (c < last && c >= 100) {
                return Ok(());
            }
        }
        let same = pid.is_some() && pid == d.last_pid && now.saturating_sub(d.last_seen) < SAME_PACKET_MS;
        d.last_seen = now;
        d.trigger = trigger;
        if counter.is_some() {
            d.last_counter = counter;
        }
        if same {
            return Ok(());
        }
        d.last_pid = pid;
        let id = addr.replace(':', "").to_lowercase();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for r in readings {
            let (key, domain) = match &r {
                Reading::Event { class, kind, steps } => {
                    if kind != "none" {
                        let mut data =
                            json!({ "address": addr, "name": d.name, "event_class": class, "event_type": kind });
                        if let Some(s) = steps {
                            data["steps"] = json!(s);
                        }
                        events::fire("bthome_ble_event", &data)?;
                    }
                    continue;
                }
                Reading::Measure { key, .. } => (*key, "sensor"),
                Reading::Binary { key, .. } => (*key, "binary_sensor"),
            };
            // A device may send an object twice (two temperature probes): number the extras.
            let n = counts.entry(key).or_default();
            *n += 1;
            let slot = if *n == 1 { key.to_string() } else { format!("{key}_{n}") };
            if !d.entities.contains_key(&slot) {
                let mut desc = EntityDescription::new(domain, format!("bthome-{id}-{slot}"))
                    .name(format!("{} {}", d.name, title(&slot)))
                    .device(&d.device);
                match &r {
                    Reading::Measure { unit, class, total, .. } => {
                        if !class.is_empty() {
                            desc = desc.device_class(class);
                        }
                        if !unit.is_empty() {
                            desc = desc.unit(unit);
                        }
                        desc = desc.state_class(if *total { "total_increasing" } else { "measurement" });
                        if *class == "battery" {
                            desc = desc.diagnostic();
                        }
                    }
                    Reading::Binary { class, .. } => {
                        if !class.is_empty() {
                            desc = desc.device_class(class);
                        }
                        if class.starts_with("battery") {
                            desc = desc.diagnostic();
                        }
                    }
                    Reading::Event { .. } => {}
                }
                d.entities.insert(slot.clone(), Entity::register(desc, "unknown", json!({}))?);
            }
            let e = d.entities.get_mut(&slot).expect("registered");
            let attrs = json!({ "rssi": ad.rssi });
            match r {
                Reading::Measure { value, unit, .. } => {
                    let mut a = attrs;
                    if !unit.is_empty() {
                        a["unit_of_measurement"] = json!(unit);
                    }
                    e.set(&number(value), a)?;
                }
                Reading::Binary { on, .. } => {
                    e.set(if on { "on" } else { "off" }, attrs)?;
                }
                Reading::Event { .. } => {}
            }
        }
        Ok(())
    }

    /// Sensors that send on a schedule and went quiet are out of range or out of battery.
    fn expire(&mut self) -> Result<()> {
        let now = timers::now_ms();
        let limit = self.cfg.unavailable_minutes.max(1) * 60_000;
        for (addr, d) in self.devices.iter_mut() {
            if !d.trigger && now.saturating_sub(d.last_seen) > limit {
                let mut changed = false;
                for e in d.entities.values_mut() {
                    changed |= e.unavailable()?;
                }
                if changed {
                    info!("{addr} ({}) hasn't been heard for {} minutes", d.name, self.cfg.unavailable_minutes);
                }
            }
        }
        Ok(())
    }
}

impl Plugin for Bthome {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let keys = parse_keys(&cfg.keys)?;
        let mut me = Bthome { cfg, keys, devices: BTreeMap::new(), warned: BTreeMap::new(), trouble: None };
        me.listen().map_err(|e| Error::unavailable(format!("this Runewatt can't use Bluetooth: {e}")))?;
        timers::every("listen", LISTEN)?;
        timers::every("expire", Duration::from_secs(60))?;
        info!("listening for BTHome devices ({} bindkeys)", me.keys.len());
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "expire" => self.expire(),
            _ => self.listen(),
        }
    }
}

export_plugin!(Bthome);

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "231d39c1d7cc1ab1aee224cd096db932";
    const MAC: &str = "54:48:E6:8F:80:A5";

    fn key() -> [u8; 16] {
        parse_keys(&[format!("{MAC} {KEY}")]).unwrap()[MAC]
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn seal(plain: &[u8], counter: u32) -> Vec<u8> {
        let mut nonce = mac_bytes(MAC).to_vec();
        nonce.extend_from_slice(&[0xD2, 0xFC, 0x41]);
        nonce.extend_from_slice(&counter.to_le_bytes());
        let c = Ccm::<Aes128, U4, U13>::new(GenericArray::from_slice(&key()));
        let sealed = c.encrypt(GenericArray::from_slice(&nonce), plain).unwrap();
        let (ct, mic) = sealed.split_at(sealed.len() - 4);
        [&[0x41][..], ct, &counter.to_le_bytes(), mic].concat()
    }

    #[test]
    fn spec_examples() {
        // bthome.io: temperature 0x02 C409 = 25.00 °C, humidity 0x03 BF13 = 50.55 %
        let Packet::Readings { counter, readings, .. } = decode(MAC, &[0x40, 0x02, 0xC4, 0x09, 0x03, 0xBF, 0x13], None)
        else {
            panic!()
        };
        assert_eq!(counter, None);
        assert!(matches!(readings[0], Reading::Measure { key: "temperature", value: 25.0, .. }));
        assert!(matches!(readings[1], Reading::Measure { key: "humidity", value: 50.55, .. }));
        // The encryption example: d2fc 41 e445f3c9962b 33221100 6c7c4519
        let sd = hex("41e445f3c9962b332211006c7c4519");
        assert_eq!(decode(MAC, &sd, None), Packet::NeedsKey);
        let Packet::Readings { counter, readings, .. } = decode(MAC, &sd, Some(&key())) else { panic!() };
        assert_eq!(counter, Some(0x0011_2233));
        assert!(matches!(readings[0], Reading::Measure { key: "temperature", value: 25.06, .. }));
        assert!(matches!(readings[1], Reading::Measure { key: "humidity", value: 50.55, .. }));
        assert_eq!(seal(&hex("02ca0903bf13"), 0x0011_2233), sd);
        // A different key, or a flipped bit, doesn't open it.
        let mut other = key();
        other[0] ^= 1;
        assert_eq!(decode(MAC, &sd, Some(&other)), Packet::BadKey);
        let mut flipped = sd.clone();
        flipped[2] ^= 1;
        assert_eq!(decode(MAC, &flipped, Some(&key())), Packet::BadKey);
        // v1 and non-BTHome data are ignored.
        assert_eq!(decode(MAC, &[0x02, 0x02, 0xC4, 0x09], None), Packet::NotBthome);
        assert_eq!(decode(MAC, &[], None), Packet::NotBthome);
    }

    #[test]
    fn objects() {
        // packet id 7, window open, button double press, -5.5 °C, dimmer 3 steps right, then an unknown id
        let (pid, r) =
            decode_objects(&[0x00, 0x07, 0x2D, 0x01, 0x3A, 0x02, 0x45, 0xC9, 0xFF, 0x3C, 0x02, 0x03, 0xEE, 1]);
        assert_eq!(pid, Some(7));
        assert_eq!(r[0], Reading::Binary { key: "window", on: true, class: "window" });
        assert_eq!(r[1], Reading::Event { class: "button", kind: "double_press".into(), steps: None });
        assert!(matches!(r[2], Reading::Measure { key: "temperature", value: -5.5, .. }));
        assert_eq!(r[3], Reading::Event { class: "dimmer", kind: "rotate_right".into(), steps: Some(3) });
        assert_eq!(r.len(), 4);
        // energy (3 bytes, 0.001 kWh) counts up; a cut-off value stops decoding
        let (_, r) = decode_objects(&[0x0A, 0x13, 0x8A, 0x14, 0x02, 0xC4]);
        assert!(matches!(r[0], Reading::Measure { key: "energy", value: 1346.067, total: true, .. }));
        assert_eq!(r.len(), 1);
        // MAC included (bit 1): skipped before the objects
        let sd = [0x42, 0xA5, 0x80, 0x8F, 0xE6, 0x48, 0x54, 0x01, 0x5A];
        let Packet::Readings { readings, .. } = decode(MAC, &sd, None) else { panic!() };
        assert!(matches!(readings[0], Reading::Measure { key: "battery", value: 90.0, .. }));
    }

    #[test]
    fn keys_and_addresses() {
        assert_eq!(address("54-48-e6-8f-80-a5").as_deref(), Some(MAC));
        assert_eq!(address("5448E68F80A5").as_deref(), Some(MAC));
        assert_eq!(address("54:48"), None);
        let k = parse_keys(&[format!("{MAC}={KEY}\n\n aa:bb:cc:dd:ee:ff  {KEY}")]).unwrap();
        assert_eq!(k.len(), 2);
        assert!(parse_keys(&[format!("{MAC} 1234")]).is_err());
        assert!(parse_keys(&["hello".into()]).is_err());
        assert_eq!(title("garage_door_2"), "Garage door 2");
        assert_eq!(number(25.0), "25");
        assert_eq!(number(50.549_999), "50.55");
    }
}
