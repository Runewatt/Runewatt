//! BTHome v2 sensors heard through ESPHome Bluetooth proxies, and Xiaomi (MiBeacon),
//! Qingping, Govee and Inkbird sensors, read by the `ble-formats` crate the `ble-sensors` plugin uses.
//!
//! An advertisement carries AD structures; BTHome lives in service data
//! (AD type 0x16) for UUID 0xFCD2: one device-info byte (bit 0 = encrypted,
//! bits 5-7 = version 2), then objects of `id | little-endian value`.
//! Object sizes come from the spec table, so decoding stops at an unknown id.

use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

/// (id, bytes, signed, divisor, key, unit, device class); unit None = binary sensor.
type Object = (u8, usize, bool, f64, &'static str, Option<&'static str>, &'static str);
const OBJECTS: &[Object] = &[
    (0x01, 1, false, 1.0, "battery", Some("%"), "battery"),
    (0x02, 2, true, 100.0, "temperature", Some("°C"), "temperature"),
    (0x03, 2, false, 100.0, "humidity", Some("%"), "humidity"),
    (0x04, 3, false, 100.0, "pressure", Some("hPa"), "pressure"),
    (0x05, 3, false, 100.0, "illuminance", Some("lx"), "illuminance"),
    (0x08, 2, true, 100.0, "dewpoint", Some("°C"), "temperature"),
    (0x09, 1, false, 1.0, "count", Some(""), ""),
    (0x0A, 3, false, 1000.0, "energy", Some("kWh"), "energy"),
    (0x0B, 3, false, 100.0, "power", Some("W"), "power"),
    (0x0C, 2, false, 1000.0, "voltage", Some("V"), "voltage"),
    (0x0D, 2, false, 1.0, "pm25", Some("µg/m³"), "pm25"),
    (0x0E, 2, false, 1.0, "pm10", Some("µg/m³"), "pm10"),
    (0x0F, 1, false, 1.0, "generic", None, ""),
    (0x10, 1, false, 1.0, "power_on", None, "power"),
    (0x11, 1, false, 1.0, "opening", None, "opening"),
    (0x12, 2, false, 1.0, "co2", Some("ppm"), "carbon_dioxide"),
    (0x13, 2, false, 1.0, "tvoc", Some("µg/m³"), "volatile_organic_compounds"),
    (0x14, 2, false, 100.0, "moisture", Some("%"), "moisture"),
    (0x15, 1, false, 1.0, "battery_low", None, "battery"),
    (0x16, 1, false, 1.0, "battery_charging", None, "battery_charging"),
    (0x1A, 1, false, 1.0, "door", None, "door"),
    (0x1B, 1, false, 1.0, "garage_door", None, "garage_door"),
    (0x1F, 1, false, 1.0, "lock", None, "lock"),
    (0x20, 1, false, 1.0, "moisture_detected", None, "moisture"),
    (0x21, 1, false, 1.0, "motion", None, "motion"),
    (0x23, 1, false, 1.0, "occupancy", None, "occupancy"),
    (0x29, 1, false, 1.0, "smoke", None, "smoke"),
    (0x2C, 1, false, 1.0, "vibration", None, "vibration"),
    (0x2D, 1, false, 1.0, "window", None, "window"),
    (0x2E, 1, false, 1.0, "humidity", Some("%"), "humidity"),
    (0x2F, 1, false, 1.0, "moisture", Some("%"), "moisture"),
    (0x3F, 2, true, 10.0, "rotation", Some("°"), ""),
    (0x40, 2, false, 1.0, "distance", Some("mm"), "distance"),
    (0x45, 2, true, 10.0, "temperature", Some("°C"), "temperature"),
    (0x46, 1, false, 10.0, "uv_index", Some(""), ""),
    (0x4A, 2, false, 10.0, "voltage", Some("V"), "voltage"),
];
const PACKET_ID: u8 = 0x00;
const BUTTON: u8 = 0x3A;
const BUTTON_EVENTS: &[&str] = &[
    "none",
    "press",
    "double_press",
    "triple_press",
    "long_press",
    "long_double_press",
    "long_triple_press",
    "hold_press",
];

#[derive(Debug, PartialEq)]
pub enum Reading {
    Value { key: &'static str, value: f64, unit: Option<&'static str>, class: &'static str },
    Button(String),
}

/// Decode BTHome v2 service data (after the UUID). None = not BTHome v2, or encrypted.
pub fn decode(sd: &[u8]) -> Option<(Option<u8>, Vec<Reading>)> {
    let info = *sd.first()?;
    if info >> 5 != 2 || info & 1 == 1 {
        return None;
    }
    let mut out = vec![];
    let mut pid = None;
    let mut i = 1;
    while i < sd.len() {
        let id = sd[i];
        i += 1;
        if id == PACKET_ID {
            pid = Some(*sd.get(i)?);
            i += 1;
            continue;
        }
        if id == BUTTON {
            let e = *sd.get(i)?;
            i += 1;
            out.push(Reading::Button(BUTTON_EVENTS.get(e as usize).map(|s| s.to_string()).unwrap_or(if e == 0xFE {
                "hold".into()
            } else {
                format!("event_{e}")
            })));
            continue;
        }
        let Some(&(_, n, signed, div, key, unit, class)) = OBJECTS.iter().find(|o| o.0 == id) else {
            break;
        };
        let raw = sd.get(i..i + n)?;
        i += n;
        let mut v: i64 = 0;
        for (j, b) in raw.iter().enumerate() {
            v |= (*b as i64) << (8 * j);
        }
        if signed && raw[n - 1] & 0x80 != 0 {
            v -= 1 << (8 * n);
        }
        out.push(Reading::Value { key, value: v as f64 / div, unit, class });
    }
    Some((pid, out))
}

/// What a raw advertisement carries that's read here.
#[derive(Debug, Default, PartialEq)]
pub struct Adv {
    /// Service data for 0xFCD2 (BTHome).
    pub bthome: Option<Vec<u8>>,
    /// Service data for 0xFE95 (Xiaomi's MiBeacon).
    pub mibeacon: Option<Vec<u8>>,
    /// Service data for 0xFDCD (Qingping's own format).
    pub qingping: Option<Vec<u8>>,
    /// Manufacturer data: company id, then the rest.
    pub manufacturer: Vec<(u16, Vec<u8>)>,
    pub name: Option<String>,
    /// The services it lists, as full lowercase UUIDs.
    pub services: Vec<String>,
}

/// Pull service data, manufacturer data and the local name out of raw advertisement data.
pub fn parse_adv(data: &[u8]) -> Adv {
    let mut adv = Adv::default();
    let mut i = 0;
    while i < data.len() {
        let len = data[i] as usize;
        if len == 0 || i + 1 + len > data.len() {
            break;
        }
        let (ty, body) = (data[i + 1], &data[i + 2..i + 1 + len]);
        match ty {
            0x16 if body.starts_with(&[0xD2, 0xFC]) => adv.bthome = Some(body[2..].to_vec()),
            0x16 if body.starts_with(&[0x95, 0xFE]) => adv.mibeacon = Some(body[2..].to_vec()),
            0x16 if body.starts_with(&[0xCD, 0xFD]) => adv.qingping = Some(body[2..].to_vec()),
            0xFF if body.len() >= 2 => {
                adv.manufacturer.push((u16::from_le_bytes([body[0], body[1]]), body[2..].to_vec()))
            }
            0x08 | 0x09 => adv.name = Some(String::from_utf8_lossy(body).to_string()),
            0x02 | 0x03 => {
                adv.services.extend(body.as_chunks::<2>().0.iter().map(|u| ble_formats::uuid16(u16::from_le_bytes(*u))))
            }
            0x06 | 0x07 => adv.services.extend(body.as_chunks::<16>().0.iter().filter_map(|u| ble_formats::uuid128(u))),
            _ => {}
        }
        i += 1 + len;
    }
    adv
}

fn mac(addr: u64) -> String {
    (0..6).rev().map(|i| format!("{:02X}", (addr >> (8 * i)) & 0xFF)).collect::<Vec<_>>().join(":")
}

struct BleDev {
    name: String,
    last_pid: Option<u8>,
    last_seen: u64,
    via: String,
    rssi: i64,
    ents: BTreeMap<String, Entity>,
}

pub struct Ble {
    devs: BTreeMap<u64, BleDev>,
    /// Xiaomi and Govee sensors, and Yeelight remotes.
    others: ble_formats::Devices,
    /// Bindkeys for Xiaomi sensors that encrypt their readings, by address.
    pub keys: BTreeMap<String, [u8; 16]>,
}

impl Default for Ble {
    fn default() -> Self {
        // Remote buttons fire the same event BTHome buttons do.
        Ble {
            devs: BTreeMap::new(),
            others: ble_formats::Devices::new("esphome_native_ble_button"),
            keys: BTreeMap::new(),
        }
    }
}

impl Ble {
    pub fn advert(&mut self, via: &str, addr: u64, rssi: i64, data: &[u8]) -> Result<()> {
        let adv = parse_adv(data);
        let name = adv.name;
        let Some(sd) = adv.bthome else {
            let other = ble_formats::Ad {
                name: name.as_deref().unwrap_or_default(),
                mibeacon: adv.mibeacon.as_deref(),
                qingping: adv.qingping.as_deref(),
                manufacturer: adv.manufacturer.iter().map(|m| (m.0, m.1.as_slice())).collect(),
                services: adv.services.clone(),
            };
            self.others.heard(&mac(addr), &other, &self.keys, json!({ "rssi": rssi, "via": via }))?;
            return Ok(());
        };
        let Some((pid, readings)) = decode(&sd) else { return Ok(()) };
        let now = timers::now_ms();
        let m = mac(addr);
        let d = self.devs.entry(addr).or_insert_with(|| {
            info!("BTHome device {m} heard via {via}");
            BleDev {
                name: name.clone().unwrap_or_else(|| format!("BTHome {}", &m[9..])),
                last_pid: None,
                last_seen: now,
                via: via.to_string(),
                rssi,
                ents: BTreeMap::new(),
            }
        });
        // Several proxies hear the same packet; process each packet id once.
        let dup = pid.is_some() && pid == d.last_pid && now.saturating_sub(d.last_seen) < 60_000;
        d.last_seen = now;
        if dup {
            return Ok(());
        }
        d.last_pid = pid;
        d.via = via.to_string();
        d.rssi = rssi;
        let dev = DeviceInfo::new(format!("bthome:{m}"), &d.name).manufacturer("BTHome");
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for r in readings {
            match r {
                Reading::Button(ev) => {
                    if ev != "none" {
                        events::fire(
                            "esphome_native_ble_button",
                            &json!({ "address": m, "name": d.name, "event": ev }),
                        )?;
                    }
                }
                Reading::Value { key, value, unit, class } => {
                    // Devices may repeat an object (two temperature probes): number the extras.
                    let n = counts.entry(key).or_default();
                    *n += 1;
                    let slot = if *n == 1 { key.to_string() } else { format!("{key}_{n}") };
                    let domain = if unit.is_some() { "sensor" } else { "binary_sensor" };
                    if !d.ents.contains_key(&slot) {
                        let label = slot.replace('_', " ");
                        let mut desc = EntityDescription::new(
                            domain,
                            format!("bthome-{}-{slot}", m.replace(':', "").to_lowercase()),
                        )
                        .name(format!("{} {}{}", d.name, label[..1].to_uppercase(), &label[1..]))
                        .device(&dev);
                        if !class.is_empty() {
                            desc = desc.device_class(class);
                        }
                        if let Some(u) = unit.filter(|u| !u.is_empty()) {
                            desc = desc.unit(u);
                        }
                        d.ents.insert(slot.clone(), Entity::register(desc, "unknown", json!({}))?);
                    }
                    let e = d.ents.get_mut(&slot).unwrap();
                    let attrs = json!({ "rssi": rssi, "via": via, "unit_of_measurement": unit });
                    if unit.is_some() {
                        let r = (value * 100.0).round() / 100.0;
                        e.set(&if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }, attrs)?;
                    } else {
                        e.set(if value != 0.0 { "on" } else { "off" }, attrs)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// BTHome sensors not heard for 15 minutes go unavailable (out of range, battery dead);
    /// Xiaomi and Govee thermometers after an hour, as the `ble-sensors` plugin does.
    pub fn expire(&mut self, now: u64) -> Result<()> {
        self.others.expire(60)?;
        for d in self.devs.values_mut() {
            if now.saturating_sub(d.last_seen) > 15 * 60_000 {
                for e in d.ents.values_mut() {
                    e.unavailable()?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_example_and_objects() {
        // bthome.io example: info 0x40, temperature 0x02 C409 = 25.00 °C, humidity 0x03 BF13 = 50.55 %
        let (pid, r) = decode(&[0x40, 0x02, 0xC4, 0x09, 0x03, 0xBF, 0x13]).unwrap();
        assert_eq!(pid, None);
        assert_eq!(r[0], Reading::Value { key: "temperature", value: 25.0, unit: Some("°C"), class: "temperature" });
        assert_eq!(r[1], Reading::Value { key: "humidity", value: 50.55, unit: Some("%"), class: "humidity" });
        // negative 0.1 °C temperature (0x45, -5.5 = 0xFFC9), packet id, window open, button double press
        let (pid, r) = decode(&[0x40, 0x00, 0x07, 0x2D, 0x01, 0x3A, 0x02, 0x45, 0xC9, 0xFF]).unwrap();
        assert_eq!(pid, Some(7));
        assert_eq!(r[0], Reading::Value { key: "window", value: 1.0, unit: None, class: "window" });
        assert_eq!(r[1], Reading::Button("double_press".into()));
        assert_eq!(r[2], Reading::Value { key: "temperature", value: -5.5, unit: Some("°C"), class: "temperature" });
        // encrypted (bit 0) and v1 payloads are skipped
        assert!(decode(&[0x41, 0x02, 0xC4, 0x09]).is_none());
        assert!(decode(&[0x02, 0x02, 0xC4, 0x09]).is_none());
        // unknown object stops decoding without panicking
        let (_, r) = decode(&[0x40, 0x01, 0x64, 0xEE, 0x01, 0x02]).unwrap();
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn advertisement_parsing() {
        // flags, complete local name "Shelly", service data FCD2
        let adv = [
            0x02, 0x01, 0x06, 0x07, 0x09, b'S', b'h', b'e', b'l', b'l', b'y', 0x06, 0x16, 0xD2, 0xFC, 0x40, 0x01, 0x5A,
        ];
        let a = parse_adv(&adv);
        assert_eq!(a.name.as_deref(), Some("Shelly"));
        assert_eq!(a.bthome.unwrap(), vec![0x40, 0x01, 0x5A]);
        // MiBeacon service data and Govee manufacturer data
        let a = parse_adv(&[0x06, 0x16, 0x95, 0xFE, 0x50, 0x20, 0x05, 0x05, 0xFF, 0x88, 0xEC, 0x00, 0x03]);
        assert_eq!(a.mibeacon.unwrap(), vec![0x50, 0x20, 0x05]);
        assert_eq!(a.manufacturer, vec![(0xEC88, vec![0x00, 0x03])]);
        assert!(a.bthome.is_none());
        assert_eq!(mac(0x00A4C1381A2B3C), "A4:C1:38:1A:2B:3C");
    }
}
