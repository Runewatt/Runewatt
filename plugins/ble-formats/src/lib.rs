//! Bluetooth LE advertisement formats for thermometers and sensors, shared by the plugins
//! that hear them: `ble-sensors` (this machine's own adapter) and `esphome` (Bluetooth
//! proxies). The decoders are plain functions; [`Devices`] turns what they read into
//! devices and entities the same way for both.
//!
//! **MiBeacon** is service data for UUID 0xFE95: a 2-byte frame control (bit 3 encrypted,
//! bit 4 MAC included, bit 5 capability included, bit 6 objects included, bits 12-15 the
//! version), the device type, a packet id, then the MAC (reversed), a capability byte and
//! objects of `id (2 bytes) | length | value`. Version 4 and 5 encryption is AES-CCM with
//! the device's 16-byte bindkey: the nonce is the reversed MAC, the device type, the packet
//! id and a 3-byte counter that follows the objects, with a 4-byte tag after it and `0x11`
//! as associated data.
//!
//! **Govee** thermometers put their readings in manufacturer data: company 0xEC88 (H5072,
//! H5075 and H5074), 0x8801 (H5179), or 0x0001 with a `GVH51` name (H5101, H5102, H5177 and
//! others). Most pack temperature and humidity into one 24-bit number: the temperature in
//! tenths times 1000 plus the humidity in tenths, with the top bit for below zero.
//!
//! **Qingping** devices also have a format of their own: service data for UUID 0xFDCD, a
//! frame control byte, the device id, the MAC, then objects of `id | length | value`.
//!
//! **Inkbird** thermometers (IBS-TH, IBS-TH2, ITH-11-B ...) are known by their names (`sps`,
//! `tps`, `ITH-`) and put their readings in manufacturer data, starting with the two bytes
//! where the company id belongs.

use aes::Aes128;
use ccm::Ccm;
use ccm::aead::generic_array::GenericArray;
use ccm::aead::{Aead, KeyInit, Payload};
use ccm::consts::{U4, U12};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

/// The service data UUID MiBeacon uses.
pub const MIBEACON: &str = "fe95";
/// The service data UUID Qingping's own format uses.
pub const QINGPING: &str = "fdcd";
/// Companies whose manufacturer data carries Govee readings.
pub const GOVEE: [u16; 3] = [0xEC88, 0x8801, 0x0001];
/// A packet id repeated within this window is the same packet sent again.
const SAME_PACKET_MS: u64 = 60_000;

/// `AA:BB:CC:DD:EE:FF`, from any case, with `:` or `-` or nothing between.
pub fn address(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-')).collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let up = hex.to_ascii_uppercase();
    Some((0..6).map(|i| &up[2 * i..2 * i + 2]).collect::<Vec<_>>().join(":"))
}

pub fn mac_bytes(addr: &str) -> [u8; 6] {
    let mut out = [0; 6];
    for (o, h) in out.iter_mut().zip(addr.split(':')) {
        *o = u8::from_str_radix(h, 16).unwrap_or(0);
    }
    out
}

/// Bindkeys, one per line: `<address> <32 hex digits>` (or `=` between them).
pub fn parse_keys(lines: &[String]) -> Result<BTreeMap<String, [u8; 16]>> {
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

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Measure { key: &'static str, value: f64, unit: &'static str, class: &'static str },
    Binary { key: &'static str, on: bool, class: &'static str },
}

fn measure(key: &'static str, value: f64, unit: &'static str, class: &'static str) -> Reading {
    Reading::Measure { key, value, unit, class }
}

fn binary(key: &'static str, on: bool, class: &'static str) -> Reading {
    Reading::Binary { key, on, class }
}

// ---- MiBeacon ------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Packet {
    NotMine,
    /// Encrypted, and no bindkey for it.
    NeedsKey,
    /// Encrypted, and the bindkey didn't open it.
    BadKey,
    /// Encrypted the old way (versions 2 and 3), which isn't read.
    OldEncryption,
    Readings {
        device_type: u16,
        pid: u8,
        readings: Vec<Reading>,
    },
}

/// The model and a name for a MiBeacon device type.
pub fn mi_model(device_type: u16) -> (&'static str, &'static str) {
    match device_type {
        0x0098 => ("HHCCJCY01", "Flower Care"),
        0x01AA => ("LYWSDCGQ", "Xiaomi thermometer"),
        0x045B => ("LYWSD02", "Xiaomi clock"),
        0x055B => ("LYWSD03MMC", "Xiaomi thermometer"),
        0x0347 => ("CGG1", "Qingping thermometer"),
        0x066F => ("CGDK2", "Qingping thermometer"),
        0x0576 => ("CGD1", "Qingping alarm clock"),
        _ => ("", "Xiaomi sensor"),
    }
}

fn u24(b: &[u8]) -> f64 {
    (b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16) as f64
}

/// MiBeacon objects: `id (2 bytes, little-endian) | length | value`.
pub fn mi_objects(mut b: &[u8]) -> Vec<Reading> {
    let mut out = vec![];
    while b.len() >= 3 {
        let id = u16::from_le_bytes([b[0], b[1]]);
        let len = b[2] as usize;
        let Some(v) = b.get(3..3 + len) else { break };
        let i16_at = |i: usize| i16::from_le_bytes([v[i], v[i + 1]]) as f64;
        let u16_at = |i: usize| u16::from_le_bytes([v[i], v[i + 1]]) as f64;
        match (id, len) {
            (0x1004, 2) => out.push(measure("temperature", i16_at(0) / 10.0, "°C", "temperature")),
            (0x1006, 2) => out.push(measure("humidity", u16_at(0) / 10.0, "%", "humidity")),
            (0x100D, 4) => {
                out.push(measure("temperature", i16_at(0) / 10.0, "°C", "temperature"));
                out.push(measure("humidity", u16_at(2) / 10.0, "%", "humidity"));
            }
            (0x100A, 1) => out.push(measure("battery", v[0].min(100) as f64, "%", "battery")),
            (0x1007, 3) => out.push(measure("illuminance", u24(v), "lx", "illuminance")),
            (0x1008, 1) => out.push(measure("moisture", v[0] as f64, "%", "moisture")),
            (0x1009, 2) => out.push(measure("conductivity", u16_at(0), "µS/cm", "")),
            (0x1018, 1) => out.push(binary("light", v[0] != 0, "light")),
            // 0 open, 1 closed, 2 left open too long; 3 is a reset and says nothing.
            (0x1019, 1) if v[0] != 3 => out.push(binary("opening", v[0] != 1, "opening")),
            (0x1014, 1) => out.push(binary("moisture", v[0] != 0, "moisture")),
            (0x000F, 3) => {
                out.push(binary("motion", true, "motion"));
                out.push(measure("illuminance", u24(v), "lx", "illuminance"));
            }
            (0x1017, 4) => out.push(binary("motion", false, "motion")),
            (0x4C01, 4) => {
                let t = f32::from_le_bytes([v[0], v[1], v[2], v[3]]) as f64;
                if t.is_finite() {
                    out.push(measure("temperature", (t * 100.0).round() / 100.0, "°C", "temperature"));
                }
            }
            (0x4C02, 1) => out.push(measure("humidity", v[0] as f64, "%", "humidity")),
            (0x4C03, 1) => out.push(measure("battery", v[0].min(100) as f64, "%", "battery")),
            _ => {}
        }
        b = &b[3 + len..];
    }
    out
}

/// Decode MiBeacon service data from `addr`.
pub fn mibeacon(addr: &str, sd: &[u8], key: Option<&[u8; 16]>) -> Packet {
    if sd.len() < 5 {
        return Packet::NotMine;
    }
    let fc = u16::from_le_bytes([sd[0], sd[1]]);
    let (encrypted, has_mac, has_cap, has_objects) = (fc & 0x08 != 0, fc & 0x10 != 0, fc & 0x20 != 0, fc & 0x40 != 0);
    let version = fc >> 12;
    let device_type = u16::from_le_bytes([sd[2], sd[3]]);
    let pid = sd[4];
    let mut i = 5;
    let mac: Vec<u8> = if has_mac {
        let Some(m) = sd.get(i..i + 6) else { return Packet::NotMine };
        i += 6;
        m.to_vec()
    } else {
        mac_bytes(addr).iter().rev().copied().collect()
    };
    if has_cap {
        let Some(&cap) = sd.get(i) else { return Packet::NotMine };
        i += 1;
        if cap & 0x20 != 0 {
            i += 2;
        }
    }
    if !has_objects {
        return Packet::Readings { device_type, pid, readings: vec![] };
    }
    if !encrypted {
        return Packet::Readings { device_type, pid, readings: mi_objects(sd.get(i..).unwrap_or(&[])) };
    }
    if version < 4 {
        return Packet::OldEncryption;
    }
    let Some(key) = key else { return Packet::NeedsKey };
    let n = sd.len();
    if n < i + 7 {
        return Packet::BadKey;
    }
    let mut nonce = mac.clone();
    nonce.extend_from_slice(&sd[2..5]);
    nonce.extend_from_slice(&sd[n - 7..n - 4]);
    let sealed = [&sd[i..n - 7], &sd[n - 4..]].concat();
    let cipher = Ccm::<Aes128, U4, U12>::new(GenericArray::from_slice(key));
    match cipher.decrypt(GenericArray::from_slice(&nonce), Payload { msg: &sealed, aad: &[0x11] }) {
        Ok(plain) => Packet::Readings { device_type, pid, readings: mi_objects(&plain) },
        Err(_) => Packet::BadKey,
    }
}

// ---- Govee ---------------------------------------------------------------------------

/// Temperature and humidity packed into 24 bits (big-endian).
fn packed(b: &[u8]) -> (f64, f64) {
    let raw = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
    let v = raw & 0x7F_FFFF;
    let t = (v / 1000) as f64 / 10.0;
    (if raw & 0x80_0000 != 0 { -t } else { t }, (v % 1000) as f64 / 10.0)
}

fn climate(t: f64, h: f64, battery: u8) -> Vec<Reading> {
    vec![
        measure("temperature", t, "°C", "temperature"),
        measure("humidity", h, "%", "humidity"),
        measure("battery", battery.min(100) as f64, "%", "battery"),
    ]
}

/// The readings in a Govee thermometer's manufacturer data (without the company id).
pub fn govee(name: &str, company: u16, d: &[u8]) -> Option<Vec<Reading>> {
    let le = |i: usize| i16::from_le_bytes([d[i], d[i + 1]]) as f64 / 100.0;
    let ule = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]) as f64 / 100.0;
    match (company, d.len()) {
        (0xEC88, 6) => {
            let (t, h) = packed(&d[1..4]);
            Some(climate(t, h, d[4]))
        }
        (0xEC88, 7) => Some(climate(le(1), ule(3), d[5])),
        (0x8801, 9) => Some(climate(le(4), ule(6), d[8])),
        (0x0001, 6) if name.starts_with("GVH51") => {
            let (t, h) = packed(&d[2..5]);
            Some(climate(t, h, d[5] & 0x7F))
        }
        _ => None,
    }
}

/// `H5075` from a Govee name (`GVH5075_1A2B`, `Govee_H5074_1A2B`).
pub fn govee_model(name: &str) -> Option<String> {
    let at = name.find("H5")?;
    let m: String = name[at..].chars().take(5).collect();
    (m.len() == 5 && m[1..].chars().all(|c| c.is_ascii_digit())).then_some(m)
}

// ---- Qingping ------------------------------------------------------------------------

/// The model and a name for a Qingping device id (the second byte of its 0xFDCD service
/// data). None for devices it doesn't know, which are skipped.
pub fn qingping_model(id: u8) -> Option<(&'static str, &'static str)> {
    Some(match id {
        0x01 | 0x07 | 0x16 => ("CGG1", "Qingping thermometer"),
        0x4F => ("CGG3", "Qingping thermometer"),
        0x0F => ("CGM1", "Qingping thermometer"),
        0x10 => ("CGDK2", "Qingping thermometer"),
        0x15 => ("CGF1W", "Qingping thermometer"),
        0x04 => ("CGH1", "Qingping door sensor"),
        0x09 => ("CGP1W", "Qingping barometer"),
        0x18 | 0x26 => ("CGP23W", "Qingping barometer"),
        0x0C => ("CGD1", "Qingping alarm clock"),
        0x1E => ("CGC1", "Qingping clock"),
        0x0E | 0x24 => ("CGDN1", "Qingping air monitor"),
        0x52 | 0x62 => ("CGR1PC", "Qingping air monitor"),
        0x12 => ("CGPR1", "Qingping motion sensor"),
        0x33 | 0x5D => ("CGP22C", "Qingping CO2 monitor"),
        _ => return None,
    })
}

/// Qingping's own format, service data for UUID 0xFDCD: a frame control byte (0x40: an
/// event), the device id, six bytes of MAC, then objects of `id | length | value`. Returns
/// the device id, the packet counter when it sends one, and the readings.
pub fn qingping(sd: &[u8]) -> Option<(u8, Option<u8>, Vec<Reading>)> {
    if sd.len() < 8 {
        return None;
    }
    let (event, id) = (sd[0] & 0x40 != 0, sd[1]);
    qingping_model(id)?;
    let mut out = vec![];
    let mut counter = None;
    let mut b = &sd[8..];
    while b.len() >= 2 {
        let (obj, len) = (b[0], b[1] as usize);
        let Some(v) = b.get(2..2 + len) else { break };
        let u16_at = |i: usize| u16::from_le_bytes([v[i], v[i + 1]]) as f64;
        match (obj, len) {
            (0x01, 4) => {
                out.push(measure("temperature", i16::from_le_bytes([v[0], v[1]]) as f64 / 10.0, "°C", "temperature"));
                out.push(measure("humidity", u16_at(2) / 10.0, "%", "humidity"));
            }
            // 0xFF: on mains power.
            (0x02, 1) => out.push(measure("battery", v[0].min(100) as f64, "%", "battery")),
            // As Xiaomi's: 0 open, 1 closed, 2 left open too long.
            (0x04, 1) => out.push(binary("opening", v[0] != 1, "opening")),
            (0x07, 2) => out.push(measure("pressure", u16_at(0) / 10.0, "hPa", "pressure")),
            (0x08, 4) => {
                out.push(binary("motion", v[0] != 0, "motion"));
                if !event {
                    let lux = u16_at(1) + v[3] as f64 * 65536.0;
                    out.push(measure("illuminance", lux, "lx", "illuminance"));
                }
            }
            (0x09, 4) => {
                let lux = u32::from_le_bytes([v[0], v[1], v[2], v[3]]) as f64;
                out.push(measure("illuminance", lux, "lx", "illuminance"));
            }
            (0x0F, 1) => counter = Some(v[0]),
            (0x11, 1) => out.push(binary("light", v[0] != 0, "light")),
            (0x12, 4) => {
                out.push(measure("pm25", u16_at(0), "µg/m³", "pm25"));
                out.push(measure("pm10", u16_at(2), "µg/m³", "pm10"));
            }
            (0x13, 2) => out.push(measure("co2", u16_at(0), "ppm", "carbon_dioxide")),
            (0x15, 2) => out.push(measure("voc_index", u16_at(0), "", "")),
            (0x19, 1) => out.push(measure("noise", v[0] as f64, "dB", "sound_pressure")),
            // 0x18 is a capability bitmap, not a reading.
            _ => {}
        }
        b = &b[2 + len..];
    }
    Some((id, counter, out))
}

// ---- Inkbird -------------------------------------------------------------------------

/// The Inkbird model a local name belongs to.
pub fn inkbird_model(name: &str) -> Option<String> {
    let n = name.to_ascii_lowercase();
    match n.as_str() {
        "sps" => Some("IBS-TH".into()),
        "tps" => Some("IBS-TH2".into()),
        "ibs-p02b" => Some("IBS-P02B".into()),
        _ if n.starts_with("ith-") => Some(name.to_ascii_uppercase()),
        _ => None,
    }
}

/// An Inkbird thermometer's manufacturer data. Inkbird puts readings where the company id
/// belongs, so `company` is data too: the 9-byte thermometers (IBS-TH, IBS-TH2) send the
/// temperature in hundredths there, then humidity in hundredths and the battery; the
/// 18-byte ones (ITH-11-B, ITH-13-B, IBS-P02B) send tenths at bytes 6 to 9 and the battery
/// at 10 (counting the company id's two bytes).
pub fn inkbird(name: &str, company: u16, d: &[u8]) -> Option<Vec<Reading>> {
    let model = inkbird_model(name)?;
    let (t, h, battery) = match d.len() + 2 {
        9 if model.starts_with("IBS-TH") => {
            let h = u16::from_le_bytes([d[0], d[1]]);
            let h = (h != 0 && h != 0xFFFF).then_some(h as f64 / 100.0);
            (company as i16 as f64 / 100.0, h, d[5])
        }
        18 if !model.starts_with("IBS-TH") => {
            let h = u16::from_le_bytes([d[6], d[7]]);
            (i16::from_le_bytes([d[4], d[5]]) as f64 / 10.0, (h != 0).then_some(h as f64 / 10.0), d[8])
        }
        _ => return None,
    };
    if h.is_some_and(|h| h > 100.0) || battery > 100 {
        return None;
    }
    let mut out = vec![measure("temperature", t, "°C", "temperature")];
    if let Some(h) = h {
        out.push(measure("humidity", h, "%", "humidity"));
    }
    out.push(measure("battery", battery as f64, "%", "battery"));
    Some(out)
}

// ---- Helpers ------------------------------------------------------------------------

fn title(slot: &str) -> String {
    let label = slot.replace('_', " ");
    let mut c = label.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn number(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }
}

// ---- Advertisements ------------------------------------------------------------------

/// A sensor's readings, with what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    pub maker: &'static str,
    pub model: String,
    /// Its model and the address's last four digits: `Xiaomi thermometer 2B3C`.
    pub name: String,
    pub pid: Option<u8>,
    pub readings: Vec<Reading>,
}

/// What an advertisement carries that these formats use.
#[derive(Debug, Clone, Default)]
pub struct Ad<'a> {
    /// Its local name, or "".
    pub name: &'a str,
    /// Service data for 0xFE95.
    pub mibeacon: Option<&'a [u8]>,
    /// Service data for 0xFDCD.
    pub qingping: Option<&'a [u8]>,
    /// Manufacturer data: the company id, then the rest.
    pub manufacturer: Vec<(u16, &'a [u8])>,
}

/// Read an advertisement from `addr` (`AA:BB:CC:DD:EE:FF`). `Ok(None)` when it's none of
/// these formats; `Err` with the reason when it's MiBeacon that can't be opened.
pub fn decode(addr: &str, ad: &Ad, key: Option<&[u8; 16]>) -> std::result::Result<Option<Heard>, Packet> {
    let short = addr.get(12..).unwrap_or(addr).replace(':', "");
    if let Some(sd) = ad.mibeacon {
        match mibeacon(addr, sd, key) {
            Packet::Readings { device_type, pid, readings } => {
                let (model, friendly) = mi_model(device_type);
                let model = if model.is_empty() { format!("type 0x{device_type:04X}") } else { model.to_string() };
                let name = format!("{friendly} {short}");
                return Ok(Some(Heard { maker: "Xiaomi", model, name, pid: Some(pid), readings }));
            }
            Packet::NotMine => {}
            bad => return Err(bad),
        }
    }
    if let Some((id, pid, readings)) = ad.qingping.and_then(qingping) {
        let (model, friendly) = qingping_model(id).expect("known");
        let name = format!("{friendly} {short}");
        return Ok(Some(Heard { maker: "Qingping", model: model.into(), name, pid, readings }));
    }
    let govee_data = GOVEE.iter().find_map(|c| {
        let d = ad.manufacturer.iter().find(|m| m.0 == *c)?;
        govee(ad.name, *c, d.1)
    });
    if let Some(readings) = govee_data {
        let model = govee_model(ad.name).unwrap_or_else(|| "thermometer".into());
        return Ok(Some(Heard { maker: "Govee", name: format!("Govee {model} {short}"), model, pid: None, readings }));
    }
    // The company id changes with the temperature: whichever one it sent.
    if let Some(readings) = ad.manufacturer.last().and_then(|(c, d)| inkbird(ad.name, *c, d)) {
        let model = inkbird_model(ad.name).expect("an Inkbird name");
        return Ok(Some(Heard {
            maker: "Inkbird",
            name: format!("Inkbird {model} {short}"),
            model,
            pid: None,
            readings,
        }));
    }
    Ok(None)
}

/// What to tell someone about a packet that couldn't be read.
pub fn trouble(addr: &str, bad: &Packet) -> String {
    match bad {
        Packet::NeedsKey => format!("{addr} sends encrypted readings: add its bindkey in the settings"),
        Packet::OldEncryption => format!(
            "{addr} uses Xiaomi's older encryption, which isn't read yet; firmware that sends BTHome works instead"
        ),
        _ => format!("{addr}: its bindkey doesn't open its readings; check the key in the settings"),
    }
}

// ---- Devices -------------------------------------------------------------------------

struct Device {
    name: String,
    device: DeviceInfo,
    last_pid: Option<u8>,
    last_seen: u64,
    /// Sends only when something happens (doors, motion), so silence isn't trouble.
    events_only: bool,
    entities: BTreeMap<String, Entity>,
}

/// The sensors heard so far, each a device (`ble:<address>`) with an entity per reading
/// (`ble-<address>-<reading>`).
#[derive(Default)]
pub struct Devices {
    devices: BTreeMap<String, Device>,
    /// Devices it told about a missing or wrong key already.
    warned: BTreeMap<String, Packet>,
}

impl Devices {
    /// Take in an advertisement (see [`decode`]); `attrs` go on every entity it updates
    /// (`rssi`, the proxy it came through). Returns whether it was one of these formats.
    pub fn heard(&mut self, addr: &str, ad: &Ad, keys: &BTreeMap<String, [u8; 16]>, attrs: Value) -> Result<bool> {
        let Some(addr) = address(addr) else { return Ok(false) };
        let heard = match decode(&addr, ad, keys.get(&addr)) {
            Ok(Some(h)) => {
                self.warned.remove(&addr);
                h
            }
            Ok(None) => return Ok(false),
            Err(bad) => {
                if self.warned.get(&addr) != Some(&bad) {
                    warn!("{}", trouble(&addr, &bad));
                    self.warned.insert(addr, bad);
                }
                return Ok(true);
            }
        };
        if heard.readings.is_empty() {
            return Ok(true);
        }
        let now = timers::now_ms();
        let d = self.devices.entry(addr.clone()).or_insert_with(|| {
            info!("{} {} {addr} ({})", heard.maker, heard.model, heard.name);
            Device {
                device: DeviceInfo::new(format!("ble:{addr}"), &heard.name)
                    .manufacturer(heard.maker)
                    .model(&heard.model)
                    .connection("bluetooth", addr.clone()),
                name: heard.name.clone(),
                last_pid: None,
                last_seen: 0,
                events_only: false,
                entities: BTreeMap::new(),
            }
        });
        // A packet heard again (sent twice, or through another proxy) changes nothing.
        let pid = heard.pid;
        let same = pid.is_some() && pid == d.last_pid && now.saturating_sub(d.last_seen) < SAME_PACKET_MS;
        d.last_seen = now;
        if same {
            return Ok(true);
        }
        d.last_pid = pid;
        let id = addr.replace(':', "").to_lowercase();
        for r in heard.readings {
            let (slot, domain) = match &r {
                Reading::Measure { key, .. } => (*key, "sensor"),
                Reading::Binary { key, .. } => (*key, "binary_sensor"),
            };
            if matches!(r, Reading::Binary { class: "opening" | "motion" | "moisture", .. }) {
                d.events_only = true;
            }
            if !d.entities.contains_key(slot) {
                let mut desc = EntityDescription::new(domain, format!("ble-{id}-{slot}"))
                    .name(format!("{} {}", d.name, title(slot)))
                    .device(&d.device);
                let class = match &r {
                    Reading::Measure { unit, class, .. } => {
                        if !unit.is_empty() {
                            desc = desc.unit(unit);
                        }
                        desc = desc.state_class("measurement");
                        *class
                    }
                    Reading::Binary { class, .. } => *class,
                };
                if !class.is_empty() {
                    desc = desc.device_class(class);
                }
                if class == "battery" {
                    desc = desc.diagnostic();
                }
                d.entities.insert(slot.to_string(), Entity::register(desc, "unknown", json!({}))?);
            }
            let e = d.entities.get_mut(slot).expect("registered");
            let mut a = attrs.clone();
            match r {
                Reading::Measure { value, unit, .. } => {
                    if !unit.is_empty() {
                        a["unit_of_measurement"] = json!(unit);
                    }
                    e.set(&number(value), a)?;
                }
                Reading::Binary { on, .. } => {
                    e.set(if on { "on" } else { "off" }, a)?;
                }
            }
        }
        Ok(true)
    }

    /// Sensors that send on a schedule and haven't been heard for `minutes` are out of
    /// range or out of battery: their entities go unavailable.
    pub fn expire(&mut self, minutes: u64) -> Result<()> {
        let now = timers::now_ms();
        let limit = minutes.max(1) * 60_000;
        for (addr, d) in self.devices.iter_mut() {
            if !d.events_only && now.saturating_sub(d.last_seen) > limit {
                let mut changed = false;
                for e in d.entities.values_mut() {
                    changed |= e.unavailable()?;
                }
                if changed {
                    info!("{addr} ({}) hasn't been heard for {minutes} minutes", d.name);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: &str = "A4:C1:38:5D:6E:7F";
    const KEY: &str = "b853075158487ca39a5b5ea9b4f18f9c";

    fn key() -> [u8; 16] {
        parse_keys(&[format!("{MAC} {KEY}")]).unwrap()[MAC]
    }

    /// A version 5 encrypted MiBeacon packet with the MAC included.
    fn seal(device_type: u16, pid: u8, objects: &[u8], counter: [u8; 3]) -> Vec<u8> {
        let mac: Vec<u8> = mac_bytes(MAC).iter().rev().copied().collect();
        let fc: u16 = 0x5000 | 0x40 | 0x10 | 0x08;
        let mut head = fc.to_le_bytes().to_vec();
        head.extend_from_slice(&device_type.to_le_bytes());
        head.push(pid);
        let mut nonce = mac.clone();
        nonce.extend_from_slice(&head[2..5]);
        nonce.extend_from_slice(&counter);
        let c = Ccm::<Aes128, U4, U12>::new(GenericArray::from_slice(&key()));
        let sealed = c.encrypt(GenericArray::from_slice(&nonce), Payload { msg: objects, aad: &[0x11] }).unwrap();
        let (ct, tag) = sealed.split_at(sealed.len() - 4);
        [&head[..], &mac, ct, &counter, tag].concat()
    }

    #[test]
    fn reads_plain_mibeacon() {
        // LYWSDCGQ: version 2, MAC and objects; 0x100D 23.4 °C 56.7 %.
        let mac: Vec<u8> = mac_bytes(MAC).iter().rev().copied().collect();
        let sd = [&[0x50, 0x20, 0xAA, 0x01, 0x07][..], &mac, &[0x0D, 0x10, 0x04, 0xEA, 0x00, 0x37, 0x02]].concat();
        let Packet::Readings { device_type, pid, readings } = mibeacon(MAC, &sd, None) else { panic!() };
        assert_eq!((device_type, pid), (0x01AA, 7));
        assert_eq!(
            readings,
            vec![measure("temperature", 23.4, "°C", "temperature"), measure("humidity", 56.7, "%", "humidity")]
        );
        // Flower Care: moisture, conductivity, illuminance; negative temperature.
        let r = mi_objects(&[
            0x08, 0x10, 0x01, 41, 0x09, 0x10, 0x02, 0x5E, 0x01, 0x07, 0x10, 0x03, 0x10, 0x27, 0x00, 0x04, 0x10, 0x02,
            0xF6, 0xFF,
        ]);
        assert_eq!(r[0], measure("moisture", 41.0, "%", "moisture"));
        assert_eq!(r[1], measure("conductivity", 350.0, "µS/cm", ""));
        assert_eq!(r[2], measure("illuminance", 10000.0, "lx", "illuminance"));
        assert_eq!(r[3], measure("temperature", -1.0, "°C", "temperature"));
        // Door: 0 open, 1 closed, 3 says nothing.
        assert_eq!(mi_objects(&[0x19, 0x10, 0x01, 0x00]), vec![binary("opening", true, "opening")]);
        assert_eq!(mi_objects(&[0x19, 0x10, 0x01, 0x01]), vec![binary("opening", false, "opening")]);
        assert!(mi_objects(&[0x19, 0x10, 0x01, 0x03]).is_empty());
    }

    #[test]
    fn opens_encrypted_mibeacon() {
        // LYWSD03MMC: 0x4C01 21.5 °C as a float, 0x4C02 48 %.
        let objects = [&[0x01, 0x4C, 0x04][..], &21.5f32.to_le_bytes(), &[0x02, 0x4C, 0x01, 48]].concat();
        let sd = seal(0x055B, 9, &objects, [1, 0, 0]);
        let Packet::Readings { readings, .. } = mibeacon(MAC, &sd, Some(&key())) else { panic!() };
        assert_eq!(readings[0], measure("temperature", 21.5, "°C", "temperature"));
        assert_eq!(readings[1], measure("humidity", 48.0, "%", "humidity"));
        assert_eq!(mibeacon(MAC, &sd, None), Packet::NeedsKey);
        assert_eq!(mibeacon(MAC, &sd, Some(&[7; 16])), Packet::BadKey);
        let mut old = sd.clone();
        old[1] = 0x30;
        assert_eq!(mibeacon(MAC, &old, Some(&key())), Packet::OldEncryption);
    }

    #[test]
    fn decodes_by_format() {
        let mac: Vec<u8> = mac_bytes(MAC).iter().rev().copied().collect();
        let sd = [&[0x50, 0x20, 0xAA, 0x01, 0x07][..], &mac, &[0x0A, 0x10, 0x01, 87]].concat();
        let ad = Ad { name: "MJ_HT_V1", mibeacon: Some(&sd), ..Ad::default() };
        let h = decode(MAC, &ad, None).unwrap().unwrap();
        assert_eq!(
            (h.maker, h.model.as_str(), h.name.as_str(), h.pid),
            ("Xiaomi", "LYWSDCGQ", "Xiaomi thermometer 6E7F", Some(7))
        );
        let g = [0x00, 0x03, 0x94, 0x47, 88, 0x00];
        let ad = Ad { name: "GVH5075_6E7F", manufacturer: vec![(0xEC88, &g[..])], ..Ad::default() };
        let h = decode(MAC, &ad, None).unwrap().unwrap();
        assert_eq!((h.maker, h.name.as_str(), h.pid), ("Govee", "Govee H5075 6E7F", None));
        // Company 0x0001 is everybody's: only a Govee name makes it one.
        let h5101 = [0x01, 0x01, 0x03, 0x94, 0x47, 77];
        let ad = Ad { name: "Speaker", manufacturer: vec![(0x0001, &h5101[..])], ..Ad::default() };
        assert_eq!(decode(MAC, &ad, None), Ok(None));
        let sealed = seal(0x055B, 9, &[0x02, 0x4C, 0x01, 48], [1, 0, 0]);
        let ad = Ad { mibeacon: Some(&sealed), ..Ad::default() };
        assert_eq!(decode(MAC, &ad, None), Err(Packet::NeedsKey));
        // Qingping's own format, and an Inkbird with its temperature as the company id.
        let qp = [0x08, 0x10, 0x7F, 0x6E, 0x5D, 0x38, 0xC1, 0xA4, 0x02, 0x01, 0x55];
        let h = decode(MAC, &Ad { qingping: Some(&qp), ..Ad::default() }, None).unwrap().unwrap();
        assert_eq!((h.maker, h.name.as_str()), ("Qingping", "Qingping thermometer 6E7F"));
        let ink = [0x26, 0x16, 0x00, 0x00, 0x00, 77, 0x00];
        let ad = Ad { name: "sps", manufacturer: vec![(0x0931, &ink[..])], ..Ad::default() };
        let h = decode(MAC, &ad, None).unwrap().unwrap();
        assert_eq!((h.maker, h.name.as_str()), ("Inkbird", "Inkbird IBS-TH 6E7F"));
        assert!(trouble(MAC, &Packet::NeedsKey).contains("bindkey"));
    }

    #[test]
    fn reads_qingping() {
        // CGDK2: counter 9, 21.5 °C and 48.3 %, battery 80.
        let mac = [0x7F, 0x6E, 0x5D, 0x38, 0xC1, 0xA4];
        let objects = [0x0F, 0x01, 9, 0x01, 0x04, 0xD7, 0x00, 0xE3, 0x01, 0x02, 0x01, 80];
        let sd = [&[0x88, 0x10][..], &mac, &objects].concat();
        let (id, counter, r) = qingping(&sd).unwrap();
        assert_eq!((id, counter), (0x10, Some(9)));
        assert_eq!(r, climate(21.5, 48.3, 80));
        // CGP22C: CO2 and particulates, below-zero temperature, the capability bitmap skipped.
        let objects = [
            0x13, 0x02, 0x20, 0x03, 0x12, 0x04, 12, 0, 20, 0, 0x18, 0x02, 0x22, 0x01, 0x01, 0x04, 0xF6, 0xFF, 0x10,
            0x02,
        ];
        let (_, _, r) = qingping(&[&[0x88, 0x33][..], &mac, &objects].concat()).unwrap();
        assert_eq!(r[0], measure("co2", 800.0, "ppm", "carbon_dioxide"));
        assert_eq!(r[1], measure("pm25", 12.0, "µg/m³", "pm25"));
        assert_eq!(r[2], measure("pm10", 20.0, "µg/m³", "pm10"));
        assert_eq!(r[3], measure("temperature", -1.0, "°C", "temperature"));
        assert_eq!(r.len(), 5);
        // CGPR1: motion with illuminance; in an event packet only the motion.
        let (_, _, r) = qingping(&[&[0x08, 0x12][..], &mac, &[0x08, 0x04, 1, 0x10, 0x27, 0x00]].concat()).unwrap();
        assert_eq!(r, vec![binary("motion", true, "motion"), measure("illuminance", 10000.0, "lx", "illuminance")]);
        let (_, _, r) = qingping(&[&[0x48, 0x12][..], &mac, &[0x08, 0x04, 1, 0x10, 0x27, 0x00]].concat()).unwrap();
        assert_eq!(r, vec![binary("motion", true, "motion")]);
        // A door sensor: 0 open, 1 closed. Battery 0xFF is mains power.
        let (_, _, r) = qingping(&[&[0x08, 0x04][..], &mac, &[0x04, 0x01, 1, 0x02, 0x01, 0xFF]].concat()).unwrap();
        assert_eq!(r, vec![binary("opening", false, "opening"), measure("battery", 100.0, "%", "battery")]);
        // Unknown devices, short packets and a value running off the end.
        assert!(qingping(&[&[0x08, 0x77][..], &mac, &[0x02, 0x01, 50]].concat()).is_none());
        assert!(qingping(&[0x08, 0x10, 1, 2]).is_none());
        let (_, _, r) = qingping(&[&[0x08, 0x10][..], &mac, &[0x02, 0x01, 50, 0x01, 0x04, 0xD7]].concat()).unwrap();
        assert_eq!(r, vec![measure("battery", 50.0, "%", "battery")]);
    }

    #[test]
    fn reads_inkbird() {
        // IBS-TH: 22.54 °C as the company id (0x08CE), 47.1 % (0x1266), battery 77.
        let r = inkbird("sps", 0x08CE, &[0x66, 0x12, 0x00, 0x00, 0x00, 77, 0x00]).unwrap();
        assert_eq!(
            r,
            vec![
                measure("temperature", 22.54, "°C", "temperature"),
                measure("humidity", 47.1, "%", "humidity"),
                measure("battery", 77.0, "%", "battery")
            ]
        );
        // Below zero: -3.5 °C. An IBS-TH2 without a humidity probe sends 0.
        let r = inkbird("tps", (-350i16) as u16, &[0x00, 0x00, 0x00, 0x00, 0x00, 60, 0x00]).unwrap();
        assert_eq!(
            r,
            vec![measure("temperature", -3.5, "°C", "temperature"), measure("battery", 60.0, "%", "battery")]
        );
        // ITH-13-B: tenths at bytes 6 to 9, battery at 10.
        let d = [0, 0, 0, 0, 0xD7, 0x00, 0xE3, 0x01, 90, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(inkbird("ITH-13-B", 0x2449, &d).unwrap(), climate(21.5, 48.3, 90));
        assert_eq!(inkbird_model("ITH-13-B").as_deref(), Some("ITH-13-B"));
        // Out of range, the wrong length, or not an Inkbird name.
        assert!(inkbird("sps", 0x08CE, &[0x66, 0x52, 0, 0, 0, 77, 0]).is_none());
        assert!(inkbird("sps", 0x08CE, &[0x66, 0x12, 0, 0, 0, 177, 0]).is_none());
        assert!(inkbird("sps", 0x08CE, &d).is_none());
        assert!(inkbird("Speaker", 0x08CE, &[0x66, 0x12, 0, 0, 0, 77, 0]).is_none());
    }

    #[test]
    fn reads_govee() {
        // H5075: 23.4 °C, 56.7 % packed as 234567; battery 88.
        let r = govee("GVH5075_6E7F", 0xEC88, &[0x00, 0x03, 0x94, 0x47, 88, 0x00]).unwrap();
        assert_eq!(r, climate(23.4, 56.7, 88));
        // Below zero: the top bit.
        let (t, h) = packed(&[0x80, 0xD0, 0xD0]);
        assert_eq!((t, h), (-5.3, 45.6));
        // H5074: little-endian hundredths.
        let r = govee("Govee_H5074_6E7F", 0xEC88, &[0x00, 0x2A, 0x09, 0x26, 0x16, 64, 0x02]).unwrap();
        assert_eq!(r, climate(23.46, 56.70, 64));
        // H5179.
        let r = govee("Govee_H5179_6E7F", 0x8801, &[0x01, 0x01, 0x00, 0x00, 0x2A, 0x09, 0x26, 0x16, 100]).unwrap();
        assert_eq!(r, climate(23.46, 56.70, 100));
        // H5101 shares company 0x0001: only with its name.
        let d = [0x01, 0x01, 0x03, 0x94, 0x47, 0x80 | 77];
        assert_eq!(govee("GVH5101_6E7F", 0x0001, &d).unwrap(), climate(23.4, 56.7, 77));
        assert!(govee("Something", 0x0001, &d).is_none());
        assert_eq!(govee_model("GVH5075_6E7F").as_deref(), Some("H5075"));
        assert_eq!(govee_model("Govee_H5179_6E7F").as_deref(), Some("H5179"));
    }
}
