//! Bluetooth thermometers and sensors that announce their readings in their own formats,
//! heard by the host's adapter (`runewatt:ble`): Xiaomi's MiBeacon, Qingping, Govee, Inkbird
//! (thermometers and barbecue probes), ThermoBeacon and SensorPush. (BTHome devices have
//! their own plugin.)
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
//! The decoders and the devices they make are in the `ble-formats` crate, which the
//! `esphome` plugin uses for its Bluetooth proxies too.
//!
//! It only listens, and only to these: the grants are `ble:scan:service:` for each format's
//! service, `ble:scan:manufacturer:` for Govee's companies and `ble:scan:name:` for the
//! devices known by their names.

use ble_formats::{Ad, Bindkey, Devices, Keys, MIBEACON, QINGPING, bindkeys};
use runewatt_plugin_sdk::ble;
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;

/// How often it collects what the adapter heard.
const LISTEN: Duration = Duration::from_secs(1);

#[derive(Deserialize)]
struct Cfg {
    /// Encrypted devices: each one's address and bindkey.
    #[serde(default)]
    encrypted_devices: Vec<Bindkey>,
    /// The older form of the same, from before the list: `<address> <bindkey>` per line.
    /// Still read; the list wins for an address in both.
    #[serde(default)]
    keys: Vec<String>,
    #[serde(default = "default_unavailable")]
    unavailable_minutes: u64,
}
fn default_unavailable() -> u64 {
    60
}

struct Sensors {
    cfg: Cfg,
    keys: BTreeMap<String, [u8; 16]>,
    devices: Devices,
    trouble: Option<String>,
}

impl Sensors {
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
                let heard = Ad {
                    name: ad.name.as_deref().unwrap_or_default(),
                    mibeacon: ad.service_data_for(MIBEACON),
                    qingping: ad.service_data_for(QINGPING),
                    manufacturer: ad.manufacturer_data.iter().map(|m| (m.company, m.data.as_slice())).collect(),
                    services: ad.service_uuids.clone(),
                };
                let heard = self.devices.heard(&ad.address, &heard, &self.keys, json!({ "rssi": ad.rssi }));
                if let Err(e) = heard {
                    warn!("{}: {e}", ad.address);
                }
            }
            if n < 256 {
                return Ok(());
            }
        }
    }
}

impl Plugin for Sensors {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let keys = bindkeys(&cfg.keys, &cfg.encrypted_devices, Keys::WithOlder)?;
        let mut me = Sensors { cfg, keys, devices: Devices::new("ble_sensors_button"), trouble: None };
        me.listen().map_err(|e| Error::unavailable(format!("this Runewatt can't use Bluetooth: {e}")))?;
        timers::every("listen", LISTEN)?;
        timers::every("expire", Duration::from_secs(60))?;
        info!("listening for Bluetooth sensors ({} bindkeys)", me.keys.len());
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "expire" => self.devices.expire(self.cfg.unavailable_minutes),
            _ => self.listen(),
        }
    }
}

export_plugin!(Sensors);
