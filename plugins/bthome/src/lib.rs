//! BTHome v2 Bluetooth sensors, heard directly by the host's adapter (`runewatt:ble`).
//!
//! BTHome devices (Shelly BLU, thermometers flashed with PVVX or ATC firmware, b-parasite,
//! DIY ESP32 sensors ...) put their readings in service data for UUID 0xFCD2, encrypted or
//! not; the decoder is shared with the `esphome` plugin's Bluetooth proxies (see
//! [`ble_formats::bthome`]). Packets with an older encryption counter are dropped as replays.
//!
//! It only listens: the one grant is `ble:scan:service:fcd2`, so it hears nothing else.

use ble_formats::bthome::{Packet, Reading, SERVICE, decode};
use runewatt_plugin_sdk::ble::{self, Advertisement};
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;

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
