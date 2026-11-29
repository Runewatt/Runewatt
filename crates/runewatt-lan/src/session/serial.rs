//! `runewatt:serial@0.1.0` on the plugin's session: its grants decide which ports it sees and
//! opens, a port has one owner at a time across every plugin, the sticks Runewatt runs its own
//! radios on stay Runewatt's, and the limits and log are the session's.

use super::LanSession;
use crate::policy;
use crate::types::{LanError, LanResult, LogLevel};
use runewatt_pkg::serial::parse_usb_ids;
use runewatt_serial::{Port, PortInfo, SerialError, Settings};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Who has which serial port open, across every plugin the host runs: the port's identity
/// (see [`runewatt_serial::Serial::identity`]) -> plugin id.
#[derive(Clone, Default)]
pub struct SerialClaims(Arc<Mutex<BTreeMap<String, String>>>);

impl SerialClaims {
    /// The plugin that has the port open, if one has.
    pub fn holder(&self, identity: &str) -> Option<String> {
        self.0.lock().unwrap().get(identity).cloned()
    }

    fn claim(&self, identity: &str, plugin: &str) -> Result<Claim, String> {
        let mut m = self.0.lock().unwrap();
        if let Some(other) = m.get(identity) {
            return Err(other.clone());
        }
        m.insert(identity.to_string(), plugin.to_string());
        Ok(Claim { claims: self.clone(), identity: identity.to_string() })
    }
}

impl std::fmt::Debug for SerialClaims {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SerialClaims({})", self.0.lock().map(|m| m.len()).unwrap_or(0))
    }
}

/// A port's place in [`SerialClaims`], given up when the port closes.
struct Claim {
    claims: SerialClaims,
    identity: String,
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Ok(mut m) = self.claims.0.lock() {
            m.remove(&self.identity);
        }
    }
}

/// Something in Runewatt that uses serial ports itself: the Zigbee and Z-Wave sticks it runs
/// Zigbee2MQTT and Z-Wave JS on (Settings › Radios). Plugins can't open them.
pub trait ReservedPorts: Send + Sync {
    /// The ports in use now, each with what uses it (`Zigbee2MQTT`).
    fn reserved(&self) -> Vec<(String, String)>;
}

/// Every [`ReservedPorts`] the host knows.
#[derive(Clone, Default)]
pub struct ReservedSerialPorts(pub Vec<Arc<dyn ReservedPorts>>);

impl std::fmt::Debug for ReservedSerialPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ReservedSerialPorts({})", self.0.len())
    }
}

/// What every plugin's serial ports share; the host gives each session a clone.
#[derive(Clone, Default, Debug)]
pub struct SerialHost {
    pub claims: SerialClaims,
    pub reserved: ReservedSerialPorts,
}

pub(crate) struct OpenPort {
    path: String,
    port: Box<dyn Port>,
    /// Dropped after the port has closed (fields drop in order).
    _claim: Claim,
}

fn serial_err(e: SerialError) -> LanError {
    match e {
        SerialError::Unavailable(m) | SerialError::Timeout(m) => LanError::Unavailable(m),
        SerialError::Busy(m) => LanError::Conflict(m),
        SerialError::NotFound(m) => LanError::NotFound(m),
        SerialError::Invalid(m) => LanError::Invalid(m),
        SerialError::Unsupported(m) => LanError::Unsupported(m),
        SerialError::Internal(m) => LanError::Internal(m),
    }
}

impl LanSession {
    /// Does the config field `key` name the same device as `identity` (one path, or a list)?
    fn serial_config_has(&self, key: &str, identity: &str) -> bool {
        let same = |v: &str| !v.trim().is_empty() && self.serial.identity(v.trim()) == identity;
        match self.cfg.config.get(key) {
            Some(Value::String(v)) => same(v),
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).any(same),
            _ => false,
        }
    }

    /// Whether a grant names the port at `path` (with these USB ids, if it's on USB).
    fn serial_admits(&self, path: &str, ids: Option<(u16, u16)>) -> bool {
        let identity = self.serial.identity(path);
        self.cfg.serial.iter().any(|g| g.admits(ids, |k| self.serial_config_has(k, &identity)))
    }

    fn serial_port(&mut self, h: u32) -> LanResult<&mut OpenPort> {
        self.serial_ports.get_mut(&h).ok_or_else(|| LanError::Invalid("unknown serial port".into()))
    }

    /// `serial.list-ports`: the ports the plugin's grants name that are plugged in.
    pub fn serial_list_ports(&mut self) -> LanResult<Vec<PortInfo>> {
        if self.cfg.serial.is_empty() {
            return Err(LanError::Denied("a dev:serial grant".into()));
        }
        let ports = self.serial.ports().map_err(serial_err)?;
        Ok(ports.into_iter().filter(|p| self.serial_admits(&p.path, p.usb_ids())).collect())
    }

    /// `port.open`: `device` is a path or `usb:<vid>:<pid>`; needs a dev:serial grant that
    /// names it, a port nobody else has open, and one Runewatt doesn't use itself.
    pub fn serial_open(&mut self, device: &str, settings: &Settings) -> LanResult<u32> {
        if self.cfg.serial.is_empty() {
            return Err(LanError::Denied("a dev:serial grant".into()));
        }
        settings.check().map_err(LanError::Invalid)?;
        let device = device.trim();
        if device.is_empty() {
            return Err(LanError::Invalid("no serial port given".into()));
        }
        let ports = self.serial.ports().map_err(serial_err)?;
        let (path, ids) = if let Some(want) = device.strip_prefix("usb:") {
            let (vid, pid) = parse_usb_ids(want).ok_or_else(|| {
                LanError::Invalid(format!("\"{device}\" isn't usb:<vid>:<pid> with 4 hex digits each (usb:0403:6001)"))
            })?;
            let ids = Some((vid, pid));
            // Whether such a device is plugged in is only told to plugins that may use it.
            let Some(p) = ports.iter().find(|p| p.usb_ids() == ids && self.serial_admits(&p.path, ids)) else {
                return Err(if self.cfg.serial.iter().any(|g| g.admits(ids, |_| false)) {
                    LanError::NotFound(format!(
                        "no serial port on a USB device with ids {vid:04x}:{pid:04x} is plugged in"
                    ))
                } else {
                    LanError::Denied(format!("{device} isn't a serial port this plugin was given"))
                });
            };
            (p.path.clone(), ids)
        } else {
            let identity = self.serial.identity(device);
            let ids = ports.iter().find(|p| self.serial.identity(&p.path) == identity).and_then(PortInfo::usb_ids);
            (device.to_string(), ids)
        };
        if !self.serial_admits(&path, ids) {
            return Err(LanError::Denied(format!("{path} isn't a serial port this plugin was given")));
        }
        if self.serial_ports.len() >= policy::MAX_SERIAL_PORTS {
            return Err(LanError::LimitExceeded(format!(
                "at most {} serial ports open per plugin",
                policy::MAX_SERIAL_PORTS
            )));
        }
        let identity = self.serial.identity(&path);
        for r in &self.cfg.serial_host.reserved.0 {
            if let Some((_, what)) = r.reserved().into_iter().find(|(p, _)| self.serial.identity(p) == identity) {
                return Err(LanError::Denied(format!(
                    "{path} is the stick Runewatt runs {what} on; it can't be shared with a plugin (Settings › Radios)"
                )));
            }
        }
        let plugin = self.cfg.plugin_id.clone();
        let claim = self.cfg.serial_host.claims.claim(&identity, &plugin).map_err(|other| {
            LanError::Conflict(if other == plugin {
                format!("this plugin already has {path} open")
            } else {
                format!("another plugin has {path} open")
            })
        })?;
        let port = self.serial.open(&path, settings).map_err(serial_err)?;
        let usb = ids.map(|(v, p)| format!(" (USB {v:04x}:{p:04x})")).unwrap_or_default();
        self.log(LogLevel::Info, format!("SERIAL OPEN {path}{usb} at {settings}"));
        self.io_log(format!("serial open {path} {settings}"));
        let h = self.handle();
        self.serial_ports.insert(h, OpenPort { path, port, _claim: claim });
        Ok(h)
    }

    pub fn serial_path(&self, h: u32) -> String {
        self.serial_ports.get(&h).map(|p| p.path.clone()).unwrap_or_default()
    }

    /// `port.write`: at most [`policy::MAX_SERIAL_IO`] bytes, within the per-call budget.
    pub fn serial_write(&mut self, h: u32, data: &[u8]) -> LanResult<()> {
        if data.len() > policy::MAX_SERIAL_IO {
            return Err(LanError::Invalid(format!("at most {} bytes a write", policy::MAX_SERIAL_IO)));
        }
        let budget = Duration::from_millis(self.cfg.max_io_timeout_ms as u64);
        let p = self.serial_port(h)?;
        let line = format!("serial {} > {data:02x?}", p.path);
        p.port.write(data, budget).map_err(serial_err)?;
        self.io_log(line);
        Ok(())
    }

    /// `port.read`: at most [`policy::MAX_SERIAL_IO`] bytes; empty if nothing came in time.
    pub fn serial_read(&mut self, h: u32, max: u32, timeout_ms: u32) -> LanResult<Vec<u8>> {
        let max = (max as usize).clamp(1, policy::MAX_SERIAL_IO);
        let t = self.clamp(timeout_ms);
        let p = self.serial_port(h)?;
        let path = p.path.clone();
        let got = p.port.read(max, t).map_err(serial_err)?;
        if !got.is_empty() {
            self.io_log(format!("serial {path} < {got:02x?}"));
        }
        Ok(got)
    }

    pub fn serial_set_signals(&mut self, h: u32, dtr: bool, rts: bool) -> LanResult<()> {
        self.serial_port(h)?.port.set_signals(dtr, rts).map_err(serial_err)
    }

    pub fn serial_clear_input(&mut self, h: u32) -> LanResult<()> {
        self.serial_port(h)?.port.clear_input().map_err(serial_err)
    }

    pub fn serial_close(&mut self, h: u32) {
        if let Some(p) = self.serial_ports.remove(&h) {
            self.io_log(format!("serial close {}", p.path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakeNet;
    use crate::session::LanConfig;
    use runewatt_pkg::serial::SerialCapability;
    use runewatt_serial::fake::{FakeSerial, FakeSerialPort};
    use serde_json::json;

    struct Radios(Vec<(String, String)>);
    impl ReservedPorts for Radios {
        fn reserved(&self) -> Vec<(String, String)> {
            self.0.clone()
        }
    }

    fn session(id: &str, caps: &[&str], config: Value, bus: &FakeSerial, host: &SerialHost) -> LanSession {
        let mut cfg = LanConfig::new(id, vec![], config);
        cfg.serial =
            caps.iter().map(|c| SerialCapability::parse(&c[runewatt_pkg::serial::PREFIX.len()..]).unwrap()).collect();
        cfg.serial_host = host.clone();
        cfg.record_io = true;
        let mut s = LanSession::new(cfg, Box::new(FakeNet::new()));
        s.serial = bus.serial();
        s
    }

    fn bus() -> (FakeSerial, FakeSerialPort) {
        let bus = FakeSerial::new();
        let enocean = FakeSerialPort::new().usb(0x0403, 0x6001).on_write(|w| w.iter().rev().copied().collect());
        bus.port("/dev/ttyUSB0", enocean.clone())
            .port("/dev/ttyUSB1", FakeSerialPort::new().usb(0x10c4, 0xea60))
            .port("/dev/ttyACM0", FakeSerialPort::new().usb(0x1cf1, 0x0030))
            .port("/dev/ttyS0", FakeSerialPort::new());
        bus.alias("/dev/serial/by-id/usb-EnOcean_GmbH_USB_300-if00-port0", "/dev/ttyUSB0");
        (bus, enocean)
    }

    #[test]
    fn grants_decide_which_ports_a_plugin_sees_and_opens() {
        let (bus, enocean) = bus();
        let host = SerialHost::default();
        let mut s = session(
            "enocean",
            &["dev:serial:usb:0403:6001", "dev:serial:{config.port}"],
            json!({ "port": "/dev/ttyS0" }),
            &bus,
            &host,
        );
        let listed: Vec<String> = s.serial_list_ports().unwrap().into_iter().map(|p| p.path).collect();
        assert_eq!(listed, ["/dev/ttyS0", "/dev/ttyUSB0"]);

        // By USB ids, and through its by-id link.
        let h = s.serial_open("usb:0403:6001", &Settings::baud(57600)).unwrap();
        assert_eq!(s.serial_path(h), "/dev/ttyUSB0");
        assert_eq!(enocean.settings(), Some(Settings::baud(57600)));
        s.serial_write(h, &[1, 2, 3]).unwrap();
        assert_eq!(s.serial_read(h, 2, 0).unwrap(), [3, 2]);
        assert_eq!(s.serial_read(h, 4096, 0).unwrap(), [1]);
        assert!(s.serial_read(h, 4096, 0).unwrap().is_empty());
        enocean.inject(&[0x55, 0x00]);
        assert_eq!(s.serial_read(h, 0, 50).unwrap(), [0x55], "max 0 still reads a byte");
        s.serial_clear_input(h).unwrap();
        assert!(s.serial_read(h, 16, 0).unwrap().is_empty());
        s.serial_set_signals(h, false, true).unwrap();
        assert_eq!(enocean.state().signals, Some((false, true)));
        assert!(matches!(s.serial_write(h, &[0; 4097]), Err(LanError::Invalid(_))));
        assert!(matches!(
            s.serial_open("/dev/serial/by-id/usb-EnOcean_GmbH_USB_300-if00-port0", &Settings::baud(57600)),
            Err(LanError::Conflict(_))
        ));
        s.serial_close(h);
        assert!(!enocean.is_open());
        let h = s.serial_open("/dev/serial/by-id/usb-EnOcean_GmbH_USB_300-if00-port0", &Settings::baud(57600)).unwrap();
        assert_eq!(s.serial_path(h), "/dev/serial/by-id/usb-EnOcean_GmbH_USB_300-if00-port0");
        // The typed path.
        s.serial_open("/dev/ttyS0", &Settings::default()).unwrap();
        // Not granted: other USB ids, another path, a bad device string, bad settings.
        assert!(matches!(s.serial_open("usb:10c4:ea60", &Settings::default()), Err(LanError::Denied(_))));
        assert!(matches!(s.serial_open("/dev/ttyACM0", &Settings::default()), Err(LanError::Denied(_))));
        assert!(matches!(s.serial_open("usb:10c4", &Settings::default()), Err(LanError::Invalid(_))));
        assert!(matches!(s.serial_open("usb:0403:6015", &Settings::default()), Err(LanError::Denied(_))));
        assert!(matches!(s.serial_open("/dev/ttyS0", &Settings::baud(7)), Err(LanError::Invalid(_))));
        let logs = s.take_logs();
        assert!(logs.iter().any(|(_, m)| m == "SERIAL OPEN /dev/ttyUSB0 (USB 0403:6001) at 57600 8N1"), "{logs:?}");
        assert!(s.tcp_log.iter().any(|l| l == "serial /dev/ttyUSB0 > [01, 02, 03]"), "{:?}", s.tcp_log);

        // Unplugged: calls fail; the plugin stopping closes what's left.
        enocean.unplug();
        assert!(matches!(s.serial_read(h, 1, 0), Err(LanError::Unavailable(_))));
        assert!(matches!(s.serial_open("usb:0403:6001", &Settings::default()), Err(LanError::NotFound(_))));
        s.close_all();
        assert!(host.claims.holder("/dev/ttyS0").is_none());

        let mut none = session("other", &[], json!({}), &bus, &host);
        assert!(matches!(none.serial_list_ports(), Err(LanError::Denied(_))));
        assert!(matches!(none.serial_open("/dev/ttyS0", &Settings::default()), Err(LanError::Denied(_))));
    }

    #[test]
    fn one_owner_per_port_and_runewatts_radios_stay_its_own() {
        let (bus, _) = bus();
        let host = SerialHost {
            reserved: ReservedSerialPorts(vec![Arc::new(Radios(vec![("/dev/ttyUSB1".into(), "Zigbee2MQTT".into())]))]),
            ..Default::default()
        };
        let grants = ["dev:serial:usb:0403:6001", "dev:serial:usb:10c4:ea60", "dev:serial:{config.port}"];
        let mut a = session("a", &grants, json!({ "port": "/dev/ttyS0" }), &bus, &host);
        let mut b = session("b", &grants, json!({ "port": "/dev/ttyS0" }), &bus, &host);
        let h = a.serial_open("/dev/ttyUSB0", &Settings::default()).unwrap();
        let e = b.serial_open("usb:0403:6001", &Settings::default()).unwrap_err();
        assert_eq!(e, LanError::Conflict("another plugin has /dev/ttyUSB0 open".into()));
        assert_eq!(host.claims.holder("/dev/ttyUSB0").as_deref(), Some("a"));
        a.serial_close(h);
        b.serial_open("usb:0403:6001", &Settings::default()).unwrap();
        // A plugin that stops gives its ports back.
        b.serial_open("/dev/ttyS0", &Settings::default()).unwrap();
        drop(b);
        a.serial_open("/dev/ttyS0", &Settings::default()).unwrap();

        // The Zigbee stick is Runewatt's.
        match a.serial_open("usb:10c4:ea60", &Settings::default()) {
            Err(LanError::Denied(m)) => assert!(m.contains("Zigbee2MQTT"), "{m}"),
            other => panic!("{other:?}"),
        }

        // At most four at once.
        let more = FakeSerial::new();
        let mut paths = vec![];
        for i in 0..5 {
            let p = format!("/dev/ttyUSB{i}");
            more.port(&p, FakeSerialPort::new().usb(0x0403, 0x6001));
            paths.push(p);
        }
        let mut c = session("c", &["dev:serial:usb:0403:6001"], json!({}), &more, &SerialHost::default());
        for p in &paths[..4] {
            c.serial_open(p, &Settings::default()).unwrap();
        }
        assert!(matches!(c.serial_open(&paths[4], &Settings::default()), Err(LanError::LimitExceeded(_))));
    }
}
