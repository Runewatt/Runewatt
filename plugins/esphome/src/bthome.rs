//! BTHome v2 sensors heard through ESPHome Bluetooth proxies, encrypted too, decoded as the
//! `bthome` plugin decodes them; and Xiaomi (MiBeacon), Qingping, Govee and Inkbird
//! sensors, read by the `ble-formats` crate the `ble-sensors` plugin uses.
//!
//! An advertisement carries AD structures; BTHome lives in service data (AD type 0x16) for
//! UUID 0xFCD2.

use ble_formats::bthome::{self, Packet, Reading};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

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
    last_counter: Option<u32>,
    last_seen: u64,
    /// Sends only when something happens (a door, a button), so silence isn't trouble.
    trigger: bool,
    via: String,
    rssi: i64,
    ents: BTreeMap<String, Entity>,
}

pub struct Ble {
    devs: BTreeMap<u64, BleDev>,
    /// Xiaomi and Govee sensors, and Yeelight remotes.
    others: ble_formats::Devices,
    /// Bindkeys for Xiaomi and BTHome sensors that encrypt their readings, by address.
    pub keys: BTreeMap<String, [u8; 16]>,
    /// BTHome devices it told about a missing or wrong key already.
    warned: BTreeMap<String, Packet>,
}

impl Default for Ble {
    fn default() -> Self {
        // Remote buttons fire the same event BTHome buttons do.
        Ble {
            devs: BTreeMap::new(),
            others: ble_formats::Devices::new("esphome_native_ble_button"),
            keys: BTreeMap::new(),
            warned: BTreeMap::new(),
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
        let m = mac(addr);
        let (trigger, counter, pid, readings) = match bthome::decode(&m, &sd, self.keys.get(&m)) {
            Packet::Readings { trigger, counter, pid, readings } => (trigger, counter, pid, readings),
            Packet::NotBthome => return Ok(()),
            bad => {
                if self.warned.get(&m) != Some(&bad) {
                    match bad {
                        Packet::NeedsKey => warn!("{m} sends encrypted readings: add its bindkey in the settings"),
                        _ => warn!("{m}: its bindkey doesn't open its readings; check the key in the settings"),
                    }
                    self.warned.insert(m.clone(), bad);
                }
                return Ok(());
            }
        };
        self.warned.remove(&m);
        let now = timers::now_ms();
        let d = self.devs.entry(addr).or_insert_with(|| {
            info!("BTHome device {m} heard via {via}");
            BleDev {
                name: name.clone().unwrap_or_else(|| format!("BTHome {}", m[12..].replace(':', ""))),
                last_pid: None,
                last_counter: None,
                last_seen: now,
                trigger,
                via: via.to_string(),
                rssi,
                ents: BTreeMap::new(),
            }
        });
        if let (Some(c), Some(last)) = (counter, d.last_counter) {
            // An older counter is a replay (or another proxy's copy), unless the device
            // restarted (counters start at 0).
            if c == last || (c < last && c >= 100) {
                return Ok(());
            }
        }
        // Several proxies hear the same packet; process each packet id once.
        let dup = pid.is_some() && pid == d.last_pid && now.saturating_sub(d.last_seen) < 60_000;
        d.last_seen = now;
        d.trigger = trigger;
        if counter.is_some() {
            d.last_counter = counter;
        }
        if dup {
            return Ok(());
        }
        d.last_pid = pid;
        d.via = via.to_string();
        d.rssi = rssi;
        let dev = DeviceInfo::new(format!("bthome:{m}"), &d.name).manufacturer("BTHome");
        let id = m.replace(':', "").to_lowercase();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for r in readings {
            let (key, domain) = match &r {
                Reading::Event { class, kind, steps } => {
                    if kind != "none" {
                        let mut data = json!({ "address": m, "name": d.name, "button": class, "event": kind });
                        if let Some(s) = steps {
                            data["steps"] = json!(s);
                        }
                        events::fire("esphome_native_ble_button", &data)?;
                    }
                    continue;
                }
                Reading::Measure { key, .. } => (*key, "sensor"),
                Reading::Binary { key, .. } => (*key, "binary_sensor"),
            };
            // Devices may repeat an object (two temperature probes): number the extras.
            let n = counts.entry(key).or_default();
            *n += 1;
            let slot = if *n == 1 { key.to_string() } else { format!("{key}_{n}") };
            if !d.ents.contains_key(&slot) {
                let label = slot.replace('_', " ");
                let mut desc = EntityDescription::new(domain, format!("bthome-{id}-{slot}"))
                    .name(format!("{} {}{}", d.name, label[..1].to_uppercase(), &label[1..]))
                    .device(&dev);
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
                d.ents.insert(slot.clone(), Entity::register(desc, "unknown", json!({}))?);
            }
            let e = d.ents.get_mut(&slot).expect("registered");
            let mut attrs = json!({ "rssi": rssi, "via": via });
            match r {
                Reading::Measure { value, unit, .. } => {
                    if !unit.is_empty() {
                        attrs["unit_of_measurement"] = json!(unit);
                    }
                    let r = (value * 100.0).round() / 100.0;
                    e.set(&if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }, attrs)?;
                }
                Reading::Binary { on, .. } => {
                    e.set(if on { "on" } else { "off" }, attrs)?;
                }
                Reading::Event { .. } => {}
            }
        }
        Ok(())
    }

    /// BTHome sensors not heard for 15 minutes go unavailable (out of range, battery dead);
    /// Xiaomi and Govee thermometers after an hour, as the `ble-sensors` plugin does.
    pub fn expire(&mut self, now: u64) -> Result<()> {
        self.others.expire(60)?;
        for d in self.devs.values_mut() {
            if !d.trigger && now.saturating_sub(d.last_seen) > 15 * 60_000 {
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
