//! `runewatt:ble@0.1.0` on the plugin's session: its scan grants decide which advertisements
//! it gets, its connect grants which devices it may connect to, and the limits and log are
//! the session's.

use super::LanSession;
use crate::policy;
use crate::types::{LanError, LanResult, LogLevel};
use runewatt_ble::{
    Advertisement, BleError, Gatt, GattService, Notification, full_uuid, normalize_address, short_uuid,
};
use runewatt_pkg::ble::{AdView, BleCapability, BleTarget};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

pub(crate) struct Peripheral {
    address: String,
    gatt: Box<dyn Gatt>,
}

fn ble_err(e: BleError) -> LanError {
    match e {
        BleError::Unavailable(m) => LanError::Unavailable(m),
        BleError::Timeout(m) => LanError::Unavailable(m),
        BleError::NotFound(m) => LanError::NotFound(m),
        BleError::Invalid(m) => LanError::Invalid(m),
        BleError::Unsupported(m) => LanError::Unsupported(m),
        BleError::Internal(m) => LanError::Internal(m),
    }
}

/// Does this config field hold `address` (one address, or a list)?
fn config_has(config: &Value, key: &str, address: &str) -> bool {
    let same = |v: &str| normalize_address(v).as_deref() == Some(address);
    match config.get(key) {
        Some(Value::String(v)) => v.split([',', ' ', '\n']).any(same),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).any(same),
        _ => false,
    }
}

fn uuid(u: &str) -> LanResult<String> {
    full_uuid(u).ok_or_else(|| LanError::Invalid(format!("\"{u}\" isn't a UUID")))
}

impl LanSession {
    fn scan_grants(&self) -> Vec<BleCapability> {
        self.cfg.ble.iter().filter(|c| !matches!(c, BleCapability::Connect(_))).cloned().collect()
    }

    fn admits(grants: &[BleCapability], ad: &Advertisement) -> bool {
        let (services, companies) = (ad.services(), ad.company_ids());
        let view = AdView { name: ad.name.as_deref(), company_ids: &companies, services: &services };
        grants.iter().any(|g| g.admits(&view))
    }

    fn gatt_op(&mut self) -> LanResult<()> {
        if !self.limits.gatt_ops.allow(self.now(), 60_000, policy::MAX_GATT_OPS_PER_MIN) {
            return Err(LanError::LimitExceeded(format!(
                "at most {} Bluetooth operations a minute",
                policy::MAX_GATT_OPS_PER_MIN
            )));
        }
        Ok(())
    }

    fn peripheral(&mut self, h: u32) -> LanResult<&mut Peripheral> {
        self.peripherals.get_mut(&h).ok_or_else(|| LanError::Invalid("unknown Bluetooth connection".into()))
    }

    /// `ble.advertisements`: what the plugin's scan grants admit, since the last call.
    pub fn ble_advertisements(&mut self, max: u32, timeout_ms: u32) -> LanResult<Vec<Advertisement>> {
        let grants = self.scan_grants();
        if grants.is_empty() {
            return Err(LanError::Denied("a ble:scan grant".into()));
        }
        if !self.ble_listening {
            let g = grants.clone();
            self.radio.listen(Arc::new(move |ad: &Advertisement| Self::admits(&g, ad))).map_err(ble_err)?;
            self.ble_listening = true;
        }
        let max = (max as usize).clamp(1, policy::MAX_BLE_ADS);
        let ads = self.radio.advertisements(max, self.clamp(timeout_ms)).map_err(ble_err)?;
        let ads: Vec<Advertisement> = ads.into_iter().filter(|a| Self::admits(&grants, a)).collect();
        for a in &ads {
            if !self.ble_discovered.contains(&a.address) {
                if self.ble_discovered.len() >= super::MAX_DISCOVERED {
                    self.ble_discovered.remove(0);
                }
                self.ble_discovered.push(a.address.clone());
            }
        }
        Ok(ads)
    }

    /// `ble.connect`: needs a ble:connect grant that matches `address`.
    pub fn ble_connect(&mut self, address: &str, timeout_ms: u32) -> LanResult<u32> {
        let a = normalize_address(address)
            .ok_or_else(|| LanError::Invalid(format!("\"{address}\" isn't a Bluetooth address (AA:BB:CC:DD:EE:FF)")))?;
        let allowed = self.cfg.ble.iter().any(|c| match c {
            BleCapability::Connect(BleTarget::Discovered) => self.ble_discovered.contains(&a),
            BleCapability::Connect(BleTarget::Config(k)) => config_has(&self.cfg.config, k, &a),
            _ => false,
        });
        if !allowed {
            let has_connect = self.cfg.ble.iter().any(|c| matches!(c, BleCapability::Connect(_)));
            return Err(LanError::Denied(if has_connect {
                format!("{a} isn't a device this plugin found or was given")
            } else {
                "a ble:connect grant".into()
            }));
        }
        if self.peripherals.len() >= policy::MAX_BLE_CONNECTIONS {
            return Err(LanError::LimitExceeded(format!(
                "at most {} Bluetooth connections per plugin",
                policy::MAX_BLE_CONNECTIONS
            )));
        }
        self.gatt_op()?;
        let gatt = self.radio.connect(&a, self.clamp(timeout_ms)).map_err(ble_err)?;
        self.log(LogLevel::Info, format!("BLUETOOTH CONNECT {a}"));
        self.io_log(format!("ble connect {a}"));
        let h = self.handle();
        self.peripherals.insert(h, Peripheral { address: a, gatt });
        Ok(h)
    }

    pub fn ble_address(&self, h: u32) -> String {
        self.peripherals.get(&h).map(|p| p.address.clone()).unwrap_or_default()
    }

    pub fn ble_connected(&self, h: u32) -> bool {
        self.peripherals.get(&h).is_some_and(|p| p.gatt.connected())
    }

    pub fn ble_services(&mut self, h: u32) -> LanResult<Vec<GattService>> {
        self.gatt_op()?;
        self.peripheral(h)?.gatt.services().map_err(ble_err)
    }

    pub fn ble_read(&mut self, h: u32, service: &str, characteristic: &str) -> LanResult<Vec<u8>> {
        let (s, c) = (uuid(service)?, uuid(characteristic)?);
        self.gatt_op()?;
        let p = self.peripheral(h)?;
        let line = format!("ble {} read {}", p.address, short_uuid(&c));
        let v = p.gatt.read(&s, &c).map_err(ble_err)?;
        self.io_log(format!("{line} < {v:02x?}"));
        Ok(v)
    }

    pub fn ble_write(
        &mut self,
        h: u32,
        service: &str,
        characteristic: &str,
        data: &[u8],
        with_response: bool,
    ) -> LanResult<()> {
        let (s, c) = (uuid(service)?, uuid(characteristic)?);
        if data.len() > policy::MAX_GATT_WRITE {
            return Err(LanError::Invalid(format!("at most {} bytes a write", policy::MAX_GATT_WRITE)));
        }
        self.gatt_op()?;
        let p = self.peripheral(h)?;
        let line = format!("ble {} write {} > {data:02x?}", p.address, short_uuid(&c));
        p.gatt.write(&s, &c, data, with_response).map_err(ble_err)?;
        self.io_log(line);
        Ok(())
    }

    pub fn ble_subscribe(&mut self, h: u32, service: &str, characteristic: &str) -> LanResult<()> {
        let (s, c) = (uuid(service)?, uuid(characteristic)?);
        self.gatt_op()?;
        self.peripheral(h)?.gatt.subscribe(&s, &c).map_err(ble_err)
    }

    pub fn ble_notification(&mut self, h: u32, timeout_ms: u32) -> LanResult<Option<Notification>> {
        let t: Duration = self.clamp(timeout_ms);
        self.peripheral(h)?.gatt.notification(t).map_err(ble_err)
    }

    pub fn ble_close(&mut self, h: u32) {
        if let Some(p) = self.peripherals.remove(&h) {
            self.io_log(format!("ble close {}", p.address));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::session::{LanConfig, LanSession};
    use crate::{FakeNet, LanError};
    use runewatt_ble::fake::{FakeBle, FakePeripheral};
    use runewatt_ble::{Advertisement, full_uuid};
    use runewatt_pkg::ble::BleCapability;
    use serde_json::json;

    fn session(caps: &[&str], config: serde_json::Value, air: &FakeBle) -> LanSession {
        let mut cfg = LanConfig::new("t", vec![], config);
        cfg.ble = caps.iter().map(|c| BleCapability::parse(&c[4..]).unwrap()).collect();
        let mut s = LanSession::new(cfg, Box::new(FakeNet::new()));
        s.radio = air.radio();
        s
    }

    #[test]
    fn scan_grants_decide_what_a_plugin_hears() {
        let air = FakeBle::new();
        let mut s = session(&["ble:scan:service:fcd2", "ble:scan:name:GVH5"], json!({}), &air);
        air.advertise(Advertisement::new("a4:c1:38:00:00:01").service_data("fcd2", &[0x40]));
        air.advertise(Advertisement::new("a4:c1:38:00:00:02").name("GVH5075_2B"));
        air.advertise(Advertisement::new("11:22:33:44:55:66").name("Someone's phone"));
        let got = s.ble_advertisements(10, 0).unwrap();
        let addrs: Vec<&str> = got.iter().map(|a| a.address.as_str()).collect();
        assert_eq!(addrs, ["A4:C1:38:00:00:01", "A4:C1:38:00:00:02"]);
        assert_eq!(s.ble_discovered.len(), 2);

        let mut none = session(&["ble:connect:{discovered}"], json!({}), &air);
        assert!(matches!(none.ble_advertisements(10, 0), Err(LanError::Denied(_))));
    }

    #[test]
    fn connect_grants_and_gatt() {
        let air = FakeBle::new();
        let p = FakePeripheral::new().service("fff0", &[("fff1", &["read", "write", "notify"])]);
        p.set("fff0", "fff1", &[1]);
        air.peripheral("aa:bb:cc:dd:ee:01", p.clone());
        air.peripheral("aa:bb:cc:dd:ee:02", FakePeripheral::new());
        air.peripheral("aa:bb:cc:dd:ee:03", FakePeripheral::new());
        air.advertise(Advertisement::new("aa:bb:cc:dd:ee:01").manufacturer(0x0969, &[]));
        let mut s = session(
            &["ble:scan:manufacturer:0x0969", "ble:connect:{discovered}", "ble:connect:{config.locks}"],
            json!({ "locks": "AA:BB:CC:DD:EE:02, aa:bb:cc:dd:ee:03" }),
            &air,
        );
        // Not heard yet: not discovered.
        assert!(matches!(s.ble_connect("aa:bb:cc:dd:ee:01", 100), Err(LanError::Denied(_))));
        s.ble_advertisements(10, 0).unwrap();
        let h = s.ble_connect("aa:bb:cc:dd:ee:01", 100).unwrap();
        assert_eq!(s.ble_address(h), "AA:BB:CC:DD:EE:01");
        assert_eq!(s.ble_read(h, "fff0", "FFF1").unwrap(), vec![1]);
        s.ble_subscribe(h, "fff0", "fff1").unwrap();
        s.ble_write(h, "fff0", "fff1", &[3], true).unwrap();
        assert_eq!(p.written("fff0", "fff1"), Some(vec![3]));
        p.set("fff0", "fff1", &[2]);
        let n = s.ble_notification(h, 0).unwrap().unwrap();
        assert_eq!((n.characteristic, n.data), (full_uuid("fff1").unwrap(), vec![2]));
        assert!(matches!(s.ble_write(h, "fff0", "fff1", &[0; 513], true), Err(LanError::Invalid(_))));
        assert!(matches!(s.ble_read(h, "xyz", "fff1"), Err(LanError::Invalid(_))));
        // Typed addresses, up to two connections.
        let h2 = s.ble_connect("aa:bb:cc:dd:ee:02", 100).unwrap();
        assert!(matches!(s.ble_connect("aa:bb:cc:dd:ee:03", 100), Err(LanError::LimitExceeded(_))));
        s.ble_close(h2);
        s.ble_connect("aa:bb:cc:dd:ee:03", 100).unwrap();
        assert!(matches!(s.ble_connect("11:22:33:44:55:66", 100), Err(LanError::Denied(_))));
        // Closing the connection disconnects the device.
        s.ble_close(h);
        assert!(!p.state().connected);
        assert!(s.take_logs().iter().any(|(_, m)| m == "BLUETOOTH CONNECT AA:BB:CC:DD:EE:01"));
    }
}
