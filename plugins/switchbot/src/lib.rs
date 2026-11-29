//! SwitchBot Bluetooth devices, through the host's adapter (`runewatt:ble`).
//!
//! Every SwitchBot device advertises its state in service data (UUID 0xFD3D, 0x0D00 on older
//! firmware): byte 0 is the model letter (low 7 bits), the rest depends on the model. Meters,
//! contact and motion sensors are only heard. Bots and Curtains take commands over GATT: a
//! write to the `cba20002` characteristic, answered by a notification on `cba20003` whose
//! first byte is 1 when it worked. Each command opens a connection and closes it after, as
//! the devices sleep between them.
//!
//! Supported: Bot (switch or press mode), Curtain, Meter and Meter Plus, Contact Sensor,
//! Motion Sensor. Bots with a password aren't.

use runewatt_plugin_sdk::ble::{self, Advertisement, Peripheral};
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;

const SERVICE_DATA: [&str; 2] = ["fd3d", "0d00"];
const GATT: &str = "cba20d00-224d-11e6-9fb8-0002a5d5c51b";
const TX: &str = "cba20002-224d-11e6-9fb8-0002a5d5c51b";
const RX: &str = "cba20003-224d-11e6-9fb8-0002a5d5c51b";
const CONNECT: Duration = Duration::from_secs(10);
const ANSWER: Duration = Duration::from_secs(5);
const LISTEN: Duration = Duration::from_secs(1);
/// Cover features: open, close, set position, stop.
const COVER_FEATURES: u32 = 1 | 2 | 4 | 8;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default = "default_unavailable")]
    unavailable_minutes: u64,
}
fn default_unavailable() -> u64 {
    60
}

/// What one advertisement says.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// `on` only means something in switch mode.
    Bot {
        switch_mode: bool,
        on: bool,
        battery: u8,
    },
    /// Position as Home Assistant counts it (100 open).
    Curtain {
        position: u8,
        moving: bool,
        calibrated: bool,
        battery: u8,
    },
    Meter {
        temperature: f64,
        humidity: u8,
        battery: u8,
    },
    Contact {
        open: bool,
        motion: bool,
        battery: u8,
    },
    Motion {
        motion: bool,
        battery: u8,
    },
}

impl Status {
    fn battery(&self) -> u8 {
        match self {
            Status::Bot { battery, .. }
            | Status::Curtain { battery, .. }
            | Status::Meter { battery, .. }
            | Status::Contact { battery, .. }
            | Status::Motion { battery, .. } => *battery,
        }
    }
    fn model(&self) -> &'static str {
        match self {
            Status::Bot { .. } => "Bot",
            Status::Curtain { .. } => "Curtain",
            Status::Meter { .. } => "Meter",
            Status::Contact { .. } => "Contact Sensor",
            Status::Motion { .. } => "Motion Sensor",
        }
    }
}

/// Decode SwitchBot service data. None: a model it doesn't know, or too short.
pub fn decode(d: &[u8]) -> Option<Status> {
    let model = d.first()? & 0x7f;
    let need = |n: usize| (d.len() >= n).then_some(());
    let battery = |d: &[u8]| (d[2] & 0x7f).min(100);
    Some(match model {
        b'H' => {
            need(3)?;
            let switch_mode = d[1] & 0x80 != 0;
            Status::Bot { switch_mode, on: switch_mode && d[1] & 0x40 == 0, battery: battery(d) }
        }
        b'c' => {
            need(4)?;
            Status::Curtain {
                position: 100 - (d[3] & 0x7f).min(100),
                moving: d[3] & 0x80 != 0,
                calibrated: d[1] & 0x40 != 0,
                battery: battery(d),
            }
        }
        b'T' | b'i' => {
            need(6)?;
            let sign = if d[4] & 0x80 != 0 { 1.0 } else { -1.0 };
            let t = sign * ((d[4] & 0x7f) as f64 + (d[3] & 0x0f) as f64 / 10.0);
            Status::Meter { temperature: t, humidity: (d[5] & 0x7f).min(100), battery: battery(d) }
        }
        b'd' => {
            need(4)?;
            Status::Contact { open: d[3] & 0b110 != 0, motion: d[1] & 0x40 != 0, battery: battery(d) }
        }
        b's' => {
            need(3)?;
            Status::Motion { motion: d[1] & 0x40 != 0, battery: battery(d) }
        }
        _ => return None,
    })
}

/// The command bytes for a Bot or Curtain action.
pub fn command(service: &str, position: Option<f64>) -> Option<Vec<u8>> {
    // Curtains count 0 as open; Home Assistant counts 100 as open.
    let curtain = |ha: f64| vec![0x57, 0x0f, 0x45, 0x01, 0x05, 0xff, 100 - ha.clamp(0.0, 100.0).round() as u8];
    Some(match service {
        "press" => vec![0x57, 0x01, 0x00],
        "turn_on" => vec![0x57, 0x01, 0x01],
        "turn_off" => vec![0x57, 0x01, 0x02],
        "open_cover" => curtain(100.0),
        "close_cover" => curtain(0.0),
        "stop_cover" => vec![0x57, 0x0f, 0x45, 0x00, 0x01],
        "set_cover_position" => curtain(position?),
        _ => return None,
    })
}

struct Device {
    name: String,
    status: Status,
    last_seen: u64,
    /// By role: switch, button, cover, temperature, door, battery ...
    entities: BTreeMap<&'static str, Entity>,
    /// Where a curtain was sent, until it gets there.
    target: Option<u8>,
}

struct SwitchBot {
    cfg: Cfg,
    devices: BTreeMap<String, Device>,
    trouble: Option<String>,
}

fn reading(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }
}

impl SwitchBot {
    fn listen(&mut self) -> Result<()> {
        loop {
            let ads = match ble::advertisements(256, Duration::ZERO) {
                Ok(a) => a,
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
        let Some(status) = SERVICE_DATA.iter().find_map(|u| ad.service_data_for(u)).and_then(decode) else {
            return Ok(());
        };
        let addr = ad.address.clone();
        let now = timers::now_ms();
        if !self.devices.contains_key(&addr) {
            let name = ad
                .name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| format!("SwitchBot {} {}", status.model(), addr[12..].replace(':', "")));
            info!("SwitchBot {} {addr} ({name})", status.model());
            let entities = Self::register(&addr, &name, &status)?;
            self.devices
                .insert(addr.clone(), Device { name, status: status.clone(), last_seen: now, entities, target: None });
        }
        let d = self.devices.get_mut(&addr).expect("added");
        d.last_seen = now;
        if let (Status::Curtain { position, moving: false, .. }, Some(_)) = (&status, d.target) {
            d.target = None;
            debug!("{addr} stopped at {position}");
        }
        d.status = status;
        Self::show(d, ad.rssi)
    }

    fn register(addr: &str, name: &str, s: &Status) -> Result<BTreeMap<&'static str, Entity>> {
        let id = addr.replace(':', "").to_lowercase();
        let dev = DeviceInfo::new(format!("switchbot:{addr}"), name)
            .manufacturer("SwitchBot")
            .model(s.model())
            .connection("bluetooth", addr);
        let mk = |domain: &str, key: &str, label: &str| {
            let n = if label.is_empty() { name.to_string() } else { format!("{name} {label}") };
            EntityDescription::new(domain, format!("switchbot-{id}-{key}")).name(n).device(&dev)
        };
        let mut out = BTreeMap::new();
        let mut add = |key: &'static str, desc: EntityDescription| -> Result<()> {
            out.insert(key, Entity::register(desc, "unknown", json!({}))?);
            Ok(())
        };
        match s {
            Status::Bot { switch_mode: true, .. } => add("switch", mk("switch", "switch", ""))?,
            Status::Bot { .. } => add("button", mk("button", "press", "Press"))?,
            Status::Curtain { .. } => {
                add("cover", mk("cover", "cover", "").device_class("curtain").features(COVER_FEATURES))?
            }
            Status::Meter { .. } => {
                add(
                    "temperature",
                    mk("sensor", "temperature", "Temperature")
                        .device_class("temperature")
                        .unit("°C")
                        .state_class("measurement"),
                )?;
                add(
                    "humidity",
                    mk("sensor", "humidity", "Humidity").device_class("humidity").unit("%").state_class("measurement"),
                )?;
            }
            Status::Contact { .. } => {
                add("door", mk("binary_sensor", "door", "Door").device_class("door"))?;
                add("motion", mk("binary_sensor", "motion", "Motion").device_class("motion"))?;
            }
            Status::Motion { .. } => add("motion", mk("binary_sensor", "motion", "Motion").device_class("motion"))?,
        }
        add(
            "battery",
            mk("sensor", "battery", "Battery")
                .device_class("battery")
                .unit("%")
                .state_class("measurement")
                .diagnostic(),
        )?;
        Ok(out)
    }

    fn show(d: &mut Device, rssi: i16) -> Result<()> {
        let a = json!({ "rssi": rssi });
        let onoff = |b: bool| if b { "on" } else { "off" };
        let mut set = |key: &str, state: &str, attrs: Value| -> Result<()> {
            if let Some(e) = d.entities.get_mut(key) {
                e.set(state, attrs)?;
            }
            Ok(())
        };
        match &d.status {
            Status::Bot { switch_mode, on, .. } => {
                if *switch_mode {
                    set("switch", onoff(*on), a.clone())?;
                } else {
                    set("button", "unknown", a.clone())?;
                }
            }
            Status::Curtain { position, moving, calibrated, .. } => {
                let state = match (moving, d.target) {
                    (true, Some(t)) if t > *position => "opening",
                    (true, Some(t)) if t < *position => "closing",
                    _ if *position == 0 => "closed",
                    _ => "open",
                };
                let mut attrs = a.clone();
                attrs["current_position"] = json!(position);
                attrs["calibrated"] = json!(calibrated);
                set("cover", state, attrs)?;
            }
            Status::Meter { temperature, humidity, .. } => {
                set("temperature", &reading(*temperature), json!({ "rssi": rssi, "unit_of_measurement": "°C" }))?;
                set("humidity", &humidity.to_string(), json!({ "rssi": rssi, "unit_of_measurement": "%" }))?;
            }
            Status::Contact { open, motion, .. } => {
                set("door", onoff(*open), a.clone())?;
                set("motion", onoff(*motion), a.clone())?;
            }
            Status::Motion { motion, .. } => set("motion", onoff(*motion), a.clone())?,
        }
        let battery = d.status.battery();
        set("battery", &battery.to_string(), json!({ "rssi": rssi, "unit_of_measurement": "%" }))
    }

    /// Connect, send one command, and wait for the device to say it worked.
    fn send(addr: &str, cmd: &[u8]) -> Result<()> {
        let p = Peripheral::connect(addr, CONNECT)?;
        p.subscribe(GATT, RX)?;
        let answer = p.request(GATT, TX, cmd, RX, ANSWER)?;
        match answer.as_deref() {
            Some([1, ..]) => Ok(()),
            Some([5, ..]) => {
                Err(Error::unsupported(format!("{addr} has a password set; remove it in the SwitchBot app")))
            }
            Some([b, ..]) => Err(Error::msg(format!("{addr} answered {b:#04x}"))),
            _ => Err(Error::unavailable(format!("{addr} didn't answer"))),
        }
    }

    fn expire(&mut self) -> Result<()> {
        let now = timers::now_ms();
        let limit = self.cfg.unavailable_minutes.max(1) * 60_000;
        for (addr, d) in self.devices.iter_mut() {
            if now.saturating_sub(d.last_seen) > limit {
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

impl Plugin for SwitchBot {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let mut me = SwitchBot { cfg, devices: BTreeMap::new(), trouble: None };
        me.listen().map_err(|e| Error::unavailable(format!("this Runewatt can't use Bluetooth: {e}")))?;
        timers::every("listen", LISTEN)?;
        timers::every("expire", Duration::from_secs(60))?;
        info!("listening for SwitchBot devices");
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "expire" => self.expire(),
            _ => self.listen(),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        for eid in &call.entity_ids {
            let Some((addr, d)) = self.devices.iter_mut().find(|(_, d)| d.entities.values().any(|e| e.id == *eid))
            else {
                continue;
            };
            let service = match (&d.status, call.service.as_str()) {
                (Status::Bot { switch_mode: true, on, .. }, "toggle") => {
                    if *on {
                        "turn_off"
                    } else {
                        "turn_on"
                    }
                }
                (Status::Bot { switch_mode: true, .. }, s @ ("turn_on" | "turn_off")) => s,
                (Status::Bot { switch_mode: false, .. }, "press") => "press",
                (Status::Curtain { .. }, s @ ("open_cover" | "close_cover" | "stop_cover" | "set_cover_position")) => s,
                _ => return Err(call.unsupported()),
            };
            let cmd = command(service, call.f64("position"))
                .ok_or_else(|| Error::invalid("set_cover_position needs `position`"))?;
            Self::send(addr, &cmd)?;
            debug!("{addr} {service}");
            // Show what was asked until the next advertisement says otherwise.
            match &mut d.status {
                Status::Bot { on, .. } if service != "press" => *on = service == "turn_on",
                Status::Curtain { position, moving, .. } => {
                    let target = match service {
                        "open_cover" => Some(100),
                        "close_cover" => Some(0),
                        "set_cover_position" => call.f64("position").map(|p| p.clamp(0.0, 100.0).round() as u8),
                        _ => None,
                    };
                    d.target = target.filter(|t| t != position);
                    *moving = d.target.is_some();
                }
                _ => {}
            }
            if service != "press" {
                Self::show(d, 0)?;
            }
        }
        Ok(None)
    }
}

export_plugin!(SwitchBot);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertisements() {
        // Bot in switch mode, off (bit 6 set), battery 95
        assert_eq!(decode(&[0x48, 0xC0, 95]), Some(Status::Bot { switch_mode: true, on: false, battery: 95 }));
        assert_eq!(decode(&[0x48, 0x80, 95]), Some(Status::Bot { switch_mode: true, on: true, battery: 95 }));
        assert_eq!(decode(&[0x48, 0x00, 95]), Some(Status::Bot { switch_mode: false, on: false, battery: 95 }));
        // Curtain 30% closed (70% open in Home Assistant's terms), moving, calibrated
        assert_eq!(
            decode(&[0x63, 0x40, 80, 0x80 | 30, 0x00]),
            Some(Status::Curtain { position: 70, moving: true, calibrated: true, battery: 80 })
        );
        // Meter: 21.5 °C (bit 7 set: above zero), 48 %; and -3.2 °C
        assert_eq!(
            decode(&[0x54, 0x00, 0xE4, 0x05, 0x80 | 21, 48]),
            Some(Status::Meter { temperature: 21.5, humidity: 48, battery: 100 })
        );
        let Some(Status::Meter { temperature, .. }) = decode(&[0x69, 0x00, 50, 0x02, 3, 60]) else { panic!() };
        assert_eq!(temperature, -3.2);
        // Contact sensor open (or left open), motion
        assert_eq!(decode(&[0x64, 0x40, 90, 0x02]), Some(Status::Contact { open: true, motion: true, battery: 90 }));
        assert_eq!(decode(&[0x64, 0x00, 90, 0x04]), Some(Status::Contact { open: true, motion: false, battery: 90 }));
        assert_eq!(decode(&[0x73, 0x40, 70]), Some(Status::Motion { motion: true, battery: 70 }));
        // Unknown models and short data
        assert_eq!(decode(&[0x7a, 0, 0]), None);
        assert_eq!(decode(&[0x54, 0, 0]), None);
        assert_eq!(decode(&[]), None);
    }

    #[test]
    fn commands() {
        assert_eq!(command("press", None).unwrap(), [0x57, 0x01, 0x00]);
        assert_eq!(command("turn_off", None).unwrap(), [0x57, 0x01, 0x02]);
        assert_eq!(command("open_cover", None).unwrap(), [0x57, 0x0f, 0x45, 0x01, 0x05, 0xff, 0]);
        assert_eq!(command("set_cover_position", Some(25.0)).unwrap(), [0x57, 0x0f, 0x45, 0x01, 0x05, 0xff, 75]);
        assert_eq!(command("set_cover_position", None), None);
        assert_eq!(reading(21.0), "21");
        assert_eq!(reading(-3.2), "-3.2");
    }
}
