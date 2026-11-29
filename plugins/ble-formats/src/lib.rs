//! Bluetooth LE advertisement formats for thermometers and sensors, shared by the plugins
//! that hear them: `ble-sensors` (this machine's own adapter) and `esphome` (Bluetooth
//! proxies), and [`bthome`], shared by the `bthome` plugin and `esphome`. The decoders are
//! plain functions; [`Devices`] turns what they read into devices and entities the same way
//! for both.
//!
//! **MiBeacon** is service data for UUID 0xFE95: a 2-byte frame control (bit 3 encrypted,
//! bit 4 MAC included, bit 5 capability included, bit 6 objects included, bits 12-15 the
//! version), the device type, a packet id, then the MAC (reversed), a capability byte and
//! objects of `id (2 bytes) | length | value`. Version 4 and 5 encryption is AES-CCM with
//! the device's 16-byte bindkey: the nonce is the reversed MAC, the device type, the packet
//! id and a 3-byte counter that follows the objects, with a 4-byte tag after it and `0x11`
//! as associated data. Versions 2 and 3 (Yeelight remotes and dimmers) use AES-CCM's
//! counter mode without checking the tag: the key is the 12-byte bindkey with `8d3d3c97`
//! in its middle, the nonce the first five bytes, three of the four bytes after the
//! objects and five bytes of the reversed MAC. A wrong key can't be told apart except by
//! objects that don't fit. Buttons (object 0x1001) are fired as events, not entities.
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
//! where the company id belongs. Their barbecue thermometers (iBBQ, xBBQ) send up to six
//! probes the same way.
//!
//! **ThermoBeacon** hygrometers (sold under many names) are known by their name and send
//! temperature, humidity and their battery voltage in manufacturer data whose company id
//! is the device type.
//!
//! **SensorPush** thermometers list a service of their own and pack their readings into
//! one number in manufacturer data (company id included).

pub mod bthome;

use aes::Aes128;
use aes::cipher::BlockEncrypt;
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

/// Bindkeys, one per line: `<address> <32 hex digits>` (or `=` between them), or 24 hex
/// digits for devices with the older encryption, made into the 16-byte key they use.
pub fn parse_keys(lines: &[String]) -> Result<BTreeMap<String, [u8; 16]>> {
    let mut out = BTreeMap::new();
    for line in lines.iter().flat_map(|l| l.lines()).map(str::trim).filter(|l| !l.is_empty()) {
        let mut parts = line.split(|c: char| c.is_whitespace() || c == '=').filter(|p| !p.is_empty());
        let (Some(a), Some(k), None) = (parts.next(), parts.next(), parts.next()) else {
            bail!("\"{line}\": write a device's address, a space and its bindkey");
        };
        let a = address(a).ok_or_else(|| Error::invalid(format!("\"{a}\" isn't a Bluetooth address")))?;
        if !matches!(k.len(), 24 | 32) || !k.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!("the bindkey for {a} should be 32 hex digits (24 for older devices)");
        }
        let bytes: Vec<u8> =
            (0..k.len() / 2).map(|i| u8::from_str_radix(&k[2 * i..2 * i + 2], 16).unwrap_or(0)).collect();
        let key: [u8; 16] = if bytes.len() == 12 {
            [&bytes[..6], &[0x8d, 0x3d, 0x3c, 0x97], &bytes[6..]].concat().try_into().expect("16 bytes")
        } else {
            bytes.try_into().expect("16 bytes")
        };
        out.insert(a, key);
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Measure {
        key: &'static str,
        value: f64,
        unit: &'static str,
        class: &'static str,
    },
    Binary {
        key: &'static str,
        on: bool,
        class: &'static str,
    },
    /// Nothing to read there now (a probe that isn't plugged in): unavailable.
    Gone {
        key: &'static str,
    },
    /// A button pressed or a dimmer turned: an event, not an entity. `count` is how many
    /// steps, presses or seconds, when the device says.
    Button {
        button: &'static str,
        event: &'static str,
        count: Option<(&'static str, u32)>,
    },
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
        0x0153 => ("YLYK01YL", "Yeelight remote"),
        0x068E => ("YLYK01YL-FANCL", "Yeelight fan remote"),
        0x04E6 => ("YLYK01YL-VENFAN", "Yeelight ventilator remote"),
        0x03BF => ("YLYB01YL-BHFRC", "Yeelight bathroom heater remote"),
        0x03B6 => ("YLKG07YL", "Yeelight dimmer"),
        0x07BF => ("YLAI003", "Yeelight button"),
        _ => ("", "Xiaomi sensor"),
    }
}

fn u24(b: &[u8]) -> f64 {
    (b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16) as f64
}

/// Each button of a remote, by the number it sends.
fn buttons(device_type: u16) -> &'static [&'static str] {
    match device_type {
        0x0153 => &["on", "off", "brightness", "plus", "m", "minus"],
        0x068E => &["fan", "light", "wind_speed", "color_temperature", "wind_mode", "brightness"],
        0x04E6 => &["swing", "power", "timer_60_minutes", "faster", "timer_30_minutes", "slower"],
        0x03BF => &["stop", "air_exchange", "fan", "faster", "slower", "dry", "light", "swing", "heat"],
        _ => &[],
    }
}

/// Object 0x1001: which button, a value, and how it was pressed.
fn button(device_type: u16, v: &[u8]) -> Option<Reading> {
    let (b, value, how) = (v[0], v[1] as u32, v[2]);
    let press = |e| match e {
        0 => Some("press"),
        1 => Some("double_press"),
        2 => Some("long_press"),
        _ => None,
    };
    if device_type == 0x03B6 {
        // The dimmer: presses (and how many), long presses (and how long), and turns,
        // pressed or not, by a number of steps (above 127 to the left).
        let turn = |n: u32| if n <= 127 { ("rotate_right", n) } else { ("rotate_left", 256 - n) };
        let (event, count) = match (how, b) {
            (3, 0) => ("press", ("presses", value)),
            (3, 1) => ("long_press", ("seconds", value)),
            (4, 0) => {
                let (e, n) = turn(value);
                (e, ("steps", n))
            }
            (4, _) => {
                let (e, n) = turn(b as u32);
                (if e == "rotate_right" { "rotate_right_pressed" } else { "rotate_left_pressed" }, ("steps", n))
            }
            _ => return None,
        };
        return Some(Reading::Button { button: "dimmer", event, count: Some(count) });
    }
    let names = buttons(device_type);
    let button = if names.is_empty() { "button" } else { names.get(b as usize)? };
    Some(Reading::Button { button, event: press(how)?, count: None })
}

/// Whether `b` is whole objects and nothing else: the only check the older encryption
/// allows.
fn whole_objects(mut b: &[u8]) -> bool {
    while b.len() >= 3 {
        let Some(rest) = b.get(3 + b[2] as usize..) else { return false };
        b = rest;
    }
    b.is_empty()
}

/// MiBeacon objects: `id (2 bytes, little-endian) | length | value`.
pub fn mi_objects(device_type: u16, mut b: &[u8]) -> Vec<Reading> {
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
            (0x1001, 3) => out.extend(button(device_type, v)),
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
        return Packet::Readings { device_type, pid, readings: mi_objects(device_type, sd.get(i..).unwrap_or(&[])) };
    }
    let Some(key) = key else { return Packet::NeedsKey };
    let n = sd.len();
    if n < i + 7 {
        return Packet::BadKey;
    }
    if version < 4 {
        let mut nonce = [0u8; 13];
        nonce[..5].copy_from_slice(&sd[..5]);
        nonce[5..8].copy_from_slice(&sd[n - 4..n - 1]);
        nonce[8..].copy_from_slice(&mac[..5]);
        let plain = ctr(key, &nonce, &sd[i..n - 4]);
        if plain.is_empty() || !whole_objects(&plain) {
            return Packet::BadKey;
        }
        return Packet::Readings { device_type, pid, readings: mi_objects(device_type, &plain) };
    }
    let mut nonce = mac.clone();
    nonce.extend_from_slice(&sd[2..5]);
    nonce.extend_from_slice(&sd[n - 7..n - 4]);
    let sealed = [&sd[i..n - 7], &sd[n - 4..]].concat();
    let cipher = Ccm::<Aes128, U4, U12>::new(GenericArray::from_slice(key));
    match cipher.decrypt(GenericArray::from_slice(&nonce), Payload { msg: &sealed, aad: &[0x11] }) {
        Ok(plain) => Packet::Readings { device_type, pid, readings: mi_objects(device_type, &plain) },
        Err(_) => Packet::BadKey,
    }
}

/// AES-CCM's counter mode alone (blocks `01 | nonce | counter from 1`), for the older
/// MiBeacon encryption, which leaves the tag unchecked.
fn ctr(key: &[u8; 16], nonce: &[u8; 13], data: &[u8]) -> Vec<u8> {
    let c = Aes128::new(GenericArray::from_slice(key));
    let mut out = data.to_vec();
    for (n, chunk) in out.chunks_mut(16).enumerate() {
        let mut block = [0u8; 16];
        block[0] = 0x01;
        block[1..14].copy_from_slice(nonce);
        block[14..].copy_from_slice(&(n as u16 + 1).to_be_bytes());
        let mut ga = GenericArray::from(block);
        c.encrypt_block(&mut ga);
        for (x, k) in chunk.iter_mut().zip(ga.iter()) {
            *x ^= k;
        }
    }
    out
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

/// Inkbird's barbecue thermometers (iBBQ, xBBQ): up to six probes, in manufacturer data
/// whose company id is data too. The probes follow eight bytes of it, each a signed
/// little-endian number of tenths of a degree; 0xFFFF is a probe that isn't plugged in.
pub fn ibbq(name: &str, d: &[u8]) -> Option<Vec<Reading>> {
    let n = name.to_ascii_lowercase();
    if !(n.contains("ibbq") || n.contains("xbbq")) {
        return None;
    }
    let probes = match d.len() {
        10 => 1,
        12 => 2,
        16 => 4,
        20 => 6,
        _ => return None,
    };
    Some(
        PROBES[..probes]
            .iter()
            .enumerate()
            .map(|(i, &key)| match i16::from_le_bytes([d[8 + 2 * i], d[9 + 2 * i]]) {
                -1 => Reading::Gone { key },
                t => measure(key, t as f64 / 10.0, "°C", "temperature"),
            })
            .collect(),
    )
}

const PROBES: [&str; 6] = ["probe_1", "probe_2", "probe_3", "probe_4", "probe_5", "probe_6"];

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

// ---- ThermoBeacon --------------------------------------------------------------------

/// ThermoBeacon models, by company id (which is the device type).
const THERMOBEACON: [(u16, &str); 7] = [
    (0x10, "Mini hygrometer"),
    (0x11, "Smart hygrometer"),
    (0x14, "Smart hygrometer"),
    (0x15, "Smart hygrometer"),
    (0x18, "Smart hygrometer"),
    (0x1B, "Smart hygrometer"),
    (0x30, "Smart hygrometer"),
];

/// A ThermoBeacon hygrometer's manufacturer data: 18 bytes, the battery in millivolts at
/// 8, then temperature and humidity in sixteenths (little-endian). The 20-byte packets in
/// between carry the day's highs and lows and are skipped. Returns the model too.
pub fn thermobeacon(company: u16, d: &[u8]) -> Option<(&'static str, Vec<Reading>)> {
    let (_, model) = THERMOBEACON.iter().find(|(c, _)| *c == company)?;
    if d.len() != 18 {
        return None;
    }
    let mv = u16::from_le_bytes([d[8], d[9]]);
    let t = i16::from_le_bytes([d[10], d[11]]) as f64 / 16.0;
    let h = u16::from_le_bytes([d[12], d[13]]) as f64 / 16.0;
    if t > 100.0 || h > 100.0 {
        return None;
    }
    // Two AAA cells: full at 3 V, flat by 2.45 V, falling faster near the end.
    let battery = match mv {
        3000.. => 100.0,
        2600.. => 60.0 + (mv - 2600) as f64 * 0.1,
        2500.. => 40.0 + (mv - 2500) as f64 * 0.2,
        2450.. => 20.0 + (mv - 2450) as f64 * 0.4,
        _ => 0.0,
    };
    let readings = vec![
        measure("temperature", round2(t), "°C", "temperature"),
        measure("humidity", round2(h), "%", "humidity"),
        measure("battery", battery.round(), "%", "battery"),
    ];
    Some((model, readings))
}

// ---- SensorPush ----------------------------------------------------------------------

/// The service the first SensorPush (HT1, named `s`) lists.
pub const SENSORPUSH_HT1: &str = "ef090000-11d6-42ba-93b8-9dd7ec090aa9";
/// The service the newer ones (HT.w, HTP.xw, TC.x) list.
pub const SENSORPUSH: &str = "ef090000-11d6-42ba-93b8-9dd7ec090ab0";

/// A SensorPush's readings, all in the manufacturer data with its company id. The HT1
/// packs 12 bits of humidity and 14 of temperature (Sensirion's raw scales) with a device
/// type of 1. The newer ones send a page byte (low two bits 0 for readings, the rest the
/// model) and then one number that holds each reading as a digit in a mixed radix: each
/// reading's count of steps from its minimum, times the number of steps of every reading
/// before it. Returns the model too.
pub fn sensorpush(ad: &Ad) -> Option<(&'static str, Vec<Reading>)> {
    let has = |u: &str| ad.services.iter().any(|s| s == u);
    let full = |(c, d): &(u16, &[u8])| [&c.to_le_bytes()[..], d].concat();
    if has(SENSORPUSH_HT1) {
        let b = ad.manufacturer.iter().rev().map(full).find(|b| b.len() == 4 && (b[3] & 0x7C) >> 2 == 1)?;
        let h = (b[0] as u32 | (b[1] as u32 & 0x0F) << 8) as f64;
        let t = (b[1] as u32 >> 4 | (b[2] as u32) << 4 | (b[3] as u32 & 0x03) << 12) as f64;
        let h = (-6.0 + 125.0 * h / 4096.0).clamp(0.0, 100.0);
        let t = -46.85 + 175.72 * t / 16384.0;
        let r = vec![
            measure("temperature", round2(t), "°C", "temperature"),
            measure("humidity", round2(h), "%", "humidity"),
        ];
        return Some(("HT1", r));
    }
    if !has(SENSORPUSH) && !ad.name.starts_with("SensorPush") {
        return None;
    }
    // (key, minimum, steps per unit, number of steps)
    type Block = (&'static str, f64, f64, u64);
    const HTP: [Block; 3] =
        [("temperature", -40.0, 400.0, 72001), ("humidity", 0.0, 400.0, 40001), ("pressure", 30000.0, 1.0, 95001)];
    const HT: [Block; 2] = [("temperature", -40.0, 400.0, 66001), ("humidity", 0.0, 400.0, 40001)];
    const TC: [Block; 1] = [("temperature", -200.0, 16.0, 32001)];
    let b = ad.manufacturer.iter().rev().map(full).find(|b| b[0] & 0x03 == 0)?;
    let (model, blocks): (&str, &[Block]) = match b[0] >> 2 {
        0 => ("HTP.xw", &HTP),
        1 => ("HT.w", &HT),
        2 => ("TC.x", &TC),
        _ => return None,
    };
    let mut packed: u64 = 0;
    for (i, x) in b[1..].iter().take(8).enumerate() {
        packed |= (*x as u64) << (8 * i);
    }
    let mut out = vec![];
    for (key, min, per, steps) in blocks {
        let v = min + (packed % steps) as f64 / per;
        packed /= steps;
        out.push(match *key {
            "temperature" => measure(key, round2(v), "°C", "temperature"),
            "humidity" => measure(key, round2(v), "%", "humidity"),
            _ => measure(key, round2(v / 100.0), "hPa", "pressure"),
        });
    }
    Some((model, out))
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
    /// The services it lists, as full lowercase UUIDs.
    pub services: Vec<String>,
}

/// `0000fff0-0000-1000-8000-00805f9b34fb` for 0xFFF0.
pub fn uuid16(u: u16) -> String {
    format!("{u:08x}-0000-1000-8000-00805f9b34fb")
}

/// A 128-bit UUID as advertisements carry it (little-endian), written out.
pub fn uuid128(le: &[u8]) -> Option<String> {
    if le.len() != 16 {
        return None;
    }
    let h: String = le.iter().rev().map(|x| format!("{x:02x}")).collect();
    Some(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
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
    if ad.name.starts_with("ThermoBeacon") || ad.services.iter().any(|s| *s == uuid16(0xFFF0)) {
        let tb = ad.manufacturer.iter().rev().find_map(|(c, d)| thermobeacon(*c, d));
        if let Some((model, readings)) = tb {
            let name = format!("ThermoBeacon {short}");
            return Ok(Some(Heard { maker: "ThermoBeacon", model: model.into(), name, pid: None, readings }));
        }
    }
    if let Some((model, readings)) = sensorpush(ad) {
        let name = format!("SensorPush {model} {short}");
        return Ok(Some(Heard { maker: "SensorPush", model: model.into(), name, pid: None, readings }));
    }
    if let Some(readings) = ad.manufacturer.last().and_then(|(_, d)| ibbq(ad.name, d)) {
        let probes = readings.len();
        let model = format!("{}BBQ-{probes}", if ad.name.to_ascii_lowercase().contains("xbbq") { "x" } else { "i" });
        let name = format!("Inkbird {model} {short}");
        return Ok(Some(Heard { maker: "Inkbird", model, name, pid: None, readings }));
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
    /// What button presses are fired as (the plugin's own domain first).
    button_event: &'static str,
}

impl Devices {
    /// Button presses and dimmer turns are fired as `button_event` with the device's
    /// `address` and `name`, the `button`, the `event` and, when the device says, `steps`,
    /// `presses` or `seconds`.
    pub fn new(button_event: &'static str) -> Self {
        Devices { button_event, ..Default::default() }
    }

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
                Reading::Gone { key } => {
                    if let Some(e) = d.entities.get_mut(*key) {
                        e.unavailable()?;
                    }
                    continue;
                }
                Reading::Button { button, event, count } => {
                    d.events_only = true;
                    if !self.button_event.is_empty() {
                        let mut data = json!({ "address": addr, "name": d.name, "button": button, "event": event });
                        if let Some((what, n)) = count {
                            data[*what] = json!(n);
                        }
                        events::fire(self.button_event, &data)?;
                    }
                    continue;
                }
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
                    Reading::Gone { .. } | Reading::Button { .. } => "",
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
                Reading::Gone { .. } | Reading::Button { .. } => {}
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
        let r = mi_objects(
            0x0098,
            &[
                0x08, 0x10, 0x01, 41, 0x09, 0x10, 0x02, 0x5E, 0x01, 0x07, 0x10, 0x03, 0x10, 0x27, 0x00, 0x04, 0x10,
                0x02, 0xF6, 0xFF,
            ],
        );
        assert_eq!(r[0], measure("moisture", 41.0, "%", "moisture"));
        assert_eq!(r[1], measure("conductivity", 350.0, "µS/cm", ""));
        assert_eq!(r[2], measure("illuminance", 10000.0, "lx", "illuminance"));
        assert_eq!(r[3], measure("temperature", -1.0, "°C", "temperature"));
        // Door: 0 open, 1 closed, 3 says nothing.
        assert_eq!(mi_objects(0, &[0x19, 0x10, 0x01, 0x00]), vec![binary("opening", true, "opening")]);
        assert_eq!(mi_objects(0, &[0x19, 0x10, 0x01, 0x01]), vec![binary("opening", false, "opening")]);
        assert!(mi_objects(0, &[0x19, 0x10, 0x01, 0x03]).is_empty());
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
    }

    #[test]
    fn opens_the_older_encryption() {
        // A YLKG07YL dimmer pressed once, then turned one step left (captured packets).
        const DIMMER: &str = "F8:24:41:C5:98:8B";
        let keys = parse_keys(&[format!("{DIMMER} b853075158487ca39a5b5ea9")]).unwrap();
        let key = &keys[DIMMER];
        let pressed = b"X0\xb6\x03\xd2\x8b\x98\xc5A$\xf8\xc3I\x14vu~\x00\x00\x00\x99";
        let Packet::Readings { device_type, readings, .. } = mibeacon(DIMMER, pressed, Some(key)) else { panic!() };
        assert_eq!(device_type, 0x03B6);
        assert_eq!(readings, vec![Reading::Button { button: "dimmer", event: "press", count: Some(("presses", 1)) }]);
        let turned = b"X0\xb6\x036\x8b\x98\xc5A$\xf8\x8b\xb8\xf2f\x13Q\x00\x00\x00\xd6";
        let Packet::Readings { readings, .. } = mibeacon(DIMMER, turned, Some(key)) else { panic!() };
        assert_eq!(
            readings,
            vec![Reading::Button { button: "dimmer", event: "rotate_left", count: Some(("steps", 1)) }]
        );
        assert_eq!(mibeacon(DIMMER, pressed, None), Packet::NeedsKey);
        // The wrong key gives objects that don't fit.
        let wrong = parse_keys(&[format!("{DIMMER} b853075158487aa39a5b5ea9")]).unwrap();
        assert_eq!(mibeacon(DIMMER, pressed, Some(&wrong[DIMMER])), Packet::BadKey);

        // A remote's buttons by name.
        assert_eq!(
            mi_objects(0x0153, &[0x01, 0x10, 0x03, 0x03, 0x00, 0x02]),
            vec![Reading::Button { button: "plus", event: "long_press", count: None }]
        );
        assert!(parse_keys(&[format!("{DIMMER} b853075158")]).unwrap_err().to_string().contains("24 for older"));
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

    #[test]
    fn reads_thermobeacon() {
        // Captured from a smart hygrometer (company 0x10): 3298 mV, 24.0 °C, 43.38 %.
        let d = b"\x00\x00\xb0\x02\x00\x00G\xa4\xe2\x0c\x80\x01\xb6\x02J\x00\x00\x00";
        let (model, r) = thermobeacon(0x10, d).unwrap();
        assert_eq!(model, "Mini hygrometer");
        assert_eq!(r, climate(24.0, 43.38, 100));
        // 3141 mV, 28.31 °C, 40.44 %; a lower battery.
        let mut d = *b"\x00\x00\x9c\r\x00\x00\xfeDE\x0c\xc5\x01\x87\x02\x17\x00\x00\x00";
        assert_eq!(thermobeacon(0x10, &d).unwrap().1, climate(28.31, 40.44, 100));
        d[8..10].copy_from_slice(&2550u16.to_le_bytes());
        assert_eq!(thermobeacon(0x10, &d).unwrap().1[2], measure("battery", 50.0, "%", "battery"));
        // The highs-and-lows packet, and a company that isn't one of its device types.
        assert!(thermobeacon(0x10, &[0; 20]).is_none());
        assert!(thermobeacon(0x99, &d).is_none());
        // Known by its name, or by the 0xFFF0 service it lists.
        let ad = Ad { name: "ThermoBeacon", manufacturer: vec![(0x10, &d[..])], ..Ad::default() };
        let h = decode(MAC, &ad, None).unwrap().unwrap();
        assert_eq!((h.maker, h.name.as_str()), ("ThermoBeacon", "ThermoBeacon 6E7F"));
        let ad = Ad { manufacturer: vec![(0x10, &d[..])], services: vec![uuid16(0xFFF0)], ..Ad::default() };
        assert!(decode(MAC, &ad, None).unwrap().is_some());
        let ad = Ad { manufacturer: vec![(0x10, &d[..])], ..Ad::default() };
        assert_eq!(decode(MAC, &ad, None), Ok(None));
    }

    #[test]
    fn reads_sensorpush() {
        let v2 = vec![SENSORPUSH.to_string()];
        // Captured: an HT.w, 20.53 °C and 44.9 %.
        let ad = Ad { name: "SensorPush HT.w 0CA1", manufacturer: vec![(0x9A04, b"\xc9\xa5F")], ..Ad::default() };
        let (model, r) = sensorpush(&ad).unwrap();
        assert_eq!(model, "HT.w");
        assert_eq!(
            r,
            vec![measure("temperature", 20.53, "°C", "temperature"), measure("humidity", 44.9, "%", "humidity")]
        );
        // A TC.x thermocouple with no name, known by its service: 23.56 °C.
        let ad = Ad { manufacturer: vec![(0xF908, b"\r\x00\x00")], services: v2.clone(), ..Ad::default() };
        assert_eq!(sensorpush(&ad).unwrap(), ("TC.x", vec![measure("temperature", 23.56, "°C", "temperature")]));
        // An HTP.xw: 21.5 °C, 40 %, 1013.25 hPa, packed as digits of a mixed radix.
        let n: u64 = 24600 + 72001 * (16000 + 40001 * 71325);
        let b = n.to_le_bytes();
        let ad = Ad {
            manufacturer: vec![(u16::from_le_bytes([0x00, b[0]]), &b[1..6])],
            services: v2.clone(),
            ..Ad::default()
        };
        let (model, r) = sensorpush(&ad).unwrap();
        assert_eq!(model, "HTP.xw");
        assert_eq!(r[0], measure("temperature", 21.5, "°C", "temperature"));
        assert_eq!(r[1], measure("humidity", 40.0, "%", "humidity"));
        assert_eq!(r[2], measure("pressure", 1013.25, "hPa", "pressure"));
        // Pages other than the readings are skipped.
        let ad = Ad { manufacturer: vec![(0x9A05, b"\xc9\xa5F")], services: v2, ..Ad::default() };
        assert!(sensorpush(&ad).is_none());
        // Captured: an HT1 (named "s"), 13.94 °C and 58.09 %, next to an iBeacon it also sends.
        let beacon = b"\x02\x15\xef\t\x00\x00\x11\xd6B\xba\x93\xb8\x9d\xd7\xec\t\n\xa9\x00\x01\tV\xc8";
        let ad = Ad {
            name: "s",
            manufacturer: vec![(0x4834, b"b\x05"), (0x004C, beacon)],
            services: vec![SENSORPUSH_HT1.into()],
            ..Ad::default()
        };
        let h = decode(MAC, &ad, None).unwrap().unwrap();
        assert_eq!((h.maker, h.name.as_str()), ("SensorPush", "SensorPush HT1 6E7F"));
        assert_eq!(
            h.readings,
            vec![measure("temperature", 13.94, "°C", "temperature"), measure("humidity", 58.09, "%", "humidity")]
        );
        // Nothing of SensorPush about it.
        let ad = Ad { name: "Speaker", manufacturer: vec![(0x9A04, b"\xc9\xa5F")], ..Ad::default() };
        assert!(sensorpush(&ad).is_none());
    }

    #[test]
    fn reads_bbq_probes() {
        // Captured: an iBBQ with four probes, 26.0, 25.0, 26.0 and 25.0 °C.
        let d = b"\x00\x000\xe2\x83}\xb5\x02\x04\x01\xfa\x00\x04\x01\xfa\x00";
        let r = ibbq("iBBQ", d).unwrap();
        assert_eq!(r.len(), 4);
        assert_eq!(r[0], measure("probe_1", 26.0, "°C", "temperature"));
        assert_eq!(r[3], measure("probe_4", 25.0, "°C", "temperature"));
        // An xBBQ with two, the second not plugged in.
        let d = b"\x00\x00V\x11\x00\x00\x7fs\xf8\x00\xff\xff";
        let ad = Ad { name: "xBBQ", manufacturer: vec![(0x0001, &d[..])], ..Ad::default() };
        let h = decode(MAC, &ad, None).unwrap().unwrap();
        assert_eq!((h.maker, h.model.as_str(), h.name.as_str()), ("Inkbird", "xBBQ-2", "Inkbird xBBQ-2 6E7F"));
        assert_eq!(h.readings, vec![measure("probe_1", 24.8, "°C", "temperature"), Reading::Gone { key: "probe_2" }]);
        // Below zero, an odd length, another name.
        let d = [&[0u8; 8][..], &(-52i16).to_le_bytes()].concat();
        assert_eq!(ibbq("iBBQ", &d).unwrap(), vec![measure("probe_1", -5.2, "°C", "temperature")]);
        assert!(ibbq("iBBQ", &d[..9]).is_none());
        assert!(ibbq("Speaker", &d).is_none());
        assert_eq!(
            uuid128(&[0xa9, 0x0a, 0x09, 0xec, 0xd7, 0x9d, 0xb8, 0x93, 0xba, 0x42, 0xd6, 0x11, 0, 0, 0x09, 0xef])
                .unwrap(),
            SENSORPUSH_HT1
        );
    }
}
