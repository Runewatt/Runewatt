//! Simulated serial ports for tests and the harness. [`FakeSerial`] is the machine's set of
//! ports, keyed by path; each [`FakeSerialPort`] answers writes with its responder, takes
//! bytes tests inject as if the device sent them unasked, and records what was written and
//! how it was opened. Waits never sleep: a read returns at once with whatever is there.

use crate::*;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

type Responder = Box<dyn FnMut(&[u8]) -> Vec<u8> + Send>;

#[derive(Default)]
struct Bus {
    ports: BTreeMap<String, FakeSerialPort>,
    /// Other paths for a port (a `/dev/serial/by-id` link) -> its path.
    aliases: HashMap<String, String>,
}

/// The machine's serial ports.
#[derive(Clone, Default)]
pub struct FakeSerial(Arc<Mutex<Bus>>);

impl FakeSerial {
    pub fn new() -> Self {
        Self::default()
    }

    /// The ports as one plugin sees them.
    pub fn serial(&self) -> Box<dyn Serial> {
        Box::new(FakeBackend(self.clone()))
    }

    /// Plug in a port at `path`.
    pub fn port(&self, path: &str, p: FakeSerialPort) -> &Self {
        self.0.lock().unwrap().ports.insert(path.to_string(), p);
        self
    }

    /// Another name for the port at `path`, as a `/dev/serial/by-id` link is.
    pub fn alias(&self, link: &str, path: &str) -> &Self {
        self.0.lock().unwrap().aliases.insert(link.to_string(), path.to_string());
        self
    }

    /// The port at `path` (or an alias of it).
    pub fn get(&self, path: &str) -> Option<FakeSerialPort> {
        let bus = self.0.lock().unwrap();
        bus.ports.get(resolve(&bus, path)).cloned()
    }
}

fn resolve<'a>(bus: &'a Bus, path: &'a str) -> &'a str {
    bus.aliases.get(path).map_or(path, String::as_str)
}

/// What a fake port saw, for tests to check.
#[derive(Default)]
pub struct FakePortState {
    pub info: PortInfo,
    /// Every write, in order.
    pub writes: Vec<Vec<u8>>,
    /// The settings of the latest open.
    pub settings: Option<Settings>,
    /// (DTR, RTS), as last set.
    pub signals: Option<(bool, bool)>,
    pub opens: u32,
    pub open: bool,
    /// False: unplugged; it's gone from the list and every call fails.
    pub plugged: bool,
    /// Bytes waiting to be read.
    pub input: Vec<u8>,
    generation: u32,
}

/// A serial device on a port.
#[derive(Clone)]
pub struct FakeSerialPort(Arc<Mutex<FakePortState>>, Arc<Mutex<Option<Responder>>>);

impl Default for FakeSerialPort {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeSerialPort {
    pub fn new() -> Self {
        let st = FakePortState { plugged: true, ..Default::default() };
        FakeSerialPort(Arc::new(Mutex::new(st)), Arc::new(Mutex::new(None)))
    }

    /// On a USB device with these vendor and product ids.
    pub fn usb(self, vid: u16, pid: u16) -> Self {
        {
            let mut st = self.state();
            st.info.vid = Some(vid);
            st.info.pid = Some(pid);
        }
        self
    }

    pub fn product(self, name: &str) -> Self {
        self.state().info.product = Some(name.into());
        self
    }

    pub fn serial_number(self, s: &str) -> Self {
        self.state().info.serial_number = Some(s.into());
        self
    }

    /// Called with every write; what it returns arrives to be read.
    pub fn on_write(self, f: impl FnMut(&[u8]) -> Vec<u8> + Send + 'static) -> Self {
        *self.1.lock().unwrap() = Some(Box::new(f));
        self
    }

    pub fn state(&self) -> MutexGuard<'_, FakePortState> {
        self.0.lock().unwrap()
    }

    /// The device sends `data` unasked (a telegram from a sensor, say).
    pub fn inject(&self, data: &[u8]) {
        self.state().input.extend_from_slice(data);
    }

    /// Everything written to it, run together.
    pub fn written(&self) -> Vec<u8> {
        self.state().writes.concat()
    }

    /// Every write, one by one.
    pub fn writes(&self) -> Vec<Vec<u8>> {
        self.state().writes.clone()
    }

    /// How it was opened last.
    pub fn settings(&self) -> Option<Settings> {
        self.state().settings
    }

    pub fn is_open(&self) -> bool {
        self.state().open
    }

    /// Pull it out: an open handle fails from now on, and it's gone from the list.
    pub fn unplug(&self) {
        let mut st = self.state();
        st.plugged = false;
        st.open = false;
    }

    /// Plug it back in.
    pub fn plug(&self) {
        self.state().plugged = true;
    }
}

struct FakeBackend(FakeSerial);

impl Serial for FakeBackend {
    fn ports(&self) -> SerialResult<Vec<PortInfo>> {
        let bus = self.0.0.lock().unwrap();
        Ok(bus
            .ports
            .iter()
            .filter_map(|(path, p)| {
                let st = p.state();
                st.plugged.then(|| PortInfo { path: path.clone(), ..st.info.clone() })
            })
            .collect())
    }

    fn identity(&self, path: &str) -> String {
        let bus = self.0.0.lock().unwrap();
        resolve(&bus, path).to_string()
    }

    fn open(&mut self, path: &str, settings: &Settings) -> SerialResult<Box<dyn Port>> {
        settings.check().map_err(SerialError::Invalid)?;
        let p = self.0.get(path).ok_or_else(|| SerialError::NotFound(format!("no serial port at {path}")))?;
        let generation = {
            let mut st = p.state();
            if !st.plugged {
                return Err(SerialError::NotFound(format!("no serial port at {path}")));
            }
            if st.open {
                return Err(SerialError::Busy(format!("another program has {path} open")));
            }
            st.open = true;
            st.opens += 1;
            st.generation += 1;
            st.settings = Some(*settings);
            st.generation
        };
        Ok(Box::new(FakeHandle { p, path: path.to_string(), generation }))
    }
}

struct FakeHandle {
    p: FakeSerialPort,
    path: String,
    generation: u32,
}

impl FakeHandle {
    fn live(&self) -> SerialResult<MutexGuard<'_, FakePortState>> {
        let st = self.p.state();
        if !st.plugged || !st.open || st.generation != self.generation {
            return Err(SerialError::Unavailable(format!("{} closed (unplugged?)", self.path)));
        }
        Ok(st)
    }
}

impl Drop for FakeHandle {
    fn drop(&mut self) {
        let mut st = self.p.state();
        if st.generation == self.generation {
            st.open = false;
        }
    }
}

impl Port for FakeHandle {
    fn write(&mut self, data: &[u8], _timeout: Duration) -> SerialResult<()> {
        self.live()?.writes.push(data.to_vec());
        let answer = match self.p.1.lock().unwrap().as_mut() {
            Some(f) => f(data),
            None => vec![],
        };
        self.p.state().input.extend_from_slice(&answer);
        Ok(())
    }

    fn read(&mut self, max: usize, _timeout: Duration) -> SerialResult<Vec<u8>> {
        let mut st = self.live()?;
        let n = max.min(st.input.len());
        Ok(st.input.drain(..n).collect())
    }

    fn set_signals(&mut self, dtr: bool, rts: bool) -> SerialResult<()> {
        self.live()?.signals = Some((dtr, rts));
        Ok(())
    }

    fn clear_input(&mut self) -> SerialResult<()> {
        self.live()?.input.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_answers_and_unasked_bytes() {
        let bus = FakeSerial::new();
        let stick = FakeSerialPort::new()
            .usb(0x0403, 0x6001)
            .product("EnOcean USB 300")
            .on_write(|w| if w == b"ping" { b"pong".to_vec() } else { vec![] });
        bus.port("/dev/ttyUSB0", stick.clone()).port("/dev/ttyS0", FakeSerialPort::new());
        bus.alias("/dev/serial/by-id/usb-EnOcean-if00-port0", "/dev/ttyUSB0");
        let mut s = bus.serial();
        let ports = s.ports().unwrap();
        assert_eq!(ports.len(), 2);
        assert_eq!(ports[1].usb_ids(), Some((0x0403, 0x6001)));
        assert_eq!(s.identity("/dev/serial/by-id/usb-EnOcean-if00-port0"), "/dev/ttyUSB0");

        let mut p = s.open("/dev/serial/by-id/usb-EnOcean-if00-port0", &Settings::baud(57600)).unwrap();
        assert_eq!(stick.settings().unwrap().baud, 57600);
        assert!(matches!(s.open("/dev/ttyUSB0", &Settings::default()), Err(SerialError::Busy(_))));
        p.write(b"ping", Duration::ZERO).unwrap();
        stick.inject(b"!");
        assert_eq!(p.read(3, Duration::ZERO).unwrap(), b"pon");
        assert_eq!(p.read(16, Duration::ZERO).unwrap(), b"g!");
        assert!(p.read(16, Duration::ZERO).unwrap().is_empty());
        stick.inject(b"old");
        p.clear_input().unwrap();
        assert!(p.read(16, Duration::ZERO).unwrap().is_empty());
        p.set_signals(true, false).unwrap();
        assert_eq!(stick.state().signals, Some((true, false)));
        assert_eq!(stick.written(), b"ping");

        stick.unplug();
        assert!(matches!(p.read(1, Duration::ZERO), Err(SerialError::Unavailable(_))));
        assert_eq!(s.ports().unwrap().len(), 1);
        drop(p);
        stick.plug();
        let _again = s.open("/dev/ttyUSB0", &Settings::default()).unwrap();
        assert_eq!(stick.state().opens, 2);
        assert!(stick.is_open());
        assert!(matches!(s.open("/dev/ttyUSB7", &Settings::default()), Err(SerialError::NotFound(_))));
    }
}
