//! Simulated Bluetooth devices for tests and the harness. [`FakeBle`] is the air: tests put
//! advertisements on it and register [`FakePeripheral`]s to connect to; every [`Radio`] it
//! hands out hears what its filter admits, as the BlueZ backend does. Waits never sleep: a
//! fake call returns at once with whatever is there.

use crate::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

/// At most this many advertisements wait for one radio; the oldest go first.
const QUEUE: usize = 256;

#[derive(Default)]
struct Sub {
    filter: Option<AdFilter>,
    queue: VecDeque<Advertisement>,
}

#[derive(Default)]
struct AirState {
    subs: Vec<Arc<Mutex<Sub>>>,
    /// The latest advertisement from each address.
    latest: BTreeMap<String, Advertisement>,
    peripherals: HashMap<String, FakePeripheral>,
    clock_ms: u64,
}

/// The air around the host's adapter.
#[derive(Clone, Default)]
pub struct FakeBle(Arc<Mutex<AirState>>);

impl FakeBle {
    pub fn new() -> Self {
        Self::default()
    }

    /// A radio for one plugin.
    pub fn radio(&self) -> Box<dyn Radio> {
        let sub = Arc::new(Mutex::new(Sub::default()));
        self.0.lock().unwrap().subs.push(sub.clone());
        Box::new(FakeRadio { air: self.clone(), sub })
    }

    /// A device advertises; every listening radio whose filter admits it hears it.
    pub fn advertise(&self, ad: Advertisement) {
        let mut st = self.0.lock().unwrap();
        st.clock_ms += 1;
        let mut ad = ad;
        if ad.seen_ms == 0 {
            ad.seen_ms = st.clock_ms;
        }
        st.latest.insert(ad.address.clone(), ad.clone());
        for s in &st.subs {
            let mut s = s.lock().unwrap();
            if s.filter.as_ref().is_some_and(|f| f(&ad)) {
                if s.queue.len() >= QUEUE {
                    s.queue.pop_front();
                }
                s.queue.push_back(ad.clone());
            }
        }
    }

    /// A device that accepts connections at `address`.
    pub fn peripheral(&self, address: &str, p: FakePeripheral) -> &Self {
        let a = normalize_address(address).expect("a Bluetooth address");
        self.0.lock().unwrap().peripherals.insert(a, p);
        self
    }
}

struct FakeRadio {
    air: FakeBle,
    sub: Arc<Mutex<Sub>>,
}

impl Radio for FakeRadio {
    fn listen(&mut self, filter: AdFilter) -> BleResult<()> {
        let st = self.air.0.lock().unwrap();
        let mut s = self.sub.lock().unwrap();
        s.queue = st.latest.values().filter(|a| filter(a)).cloned().collect();
        s.filter = Some(filter);
        Ok(())
    }

    fn advertisements(&mut self, max: usize, _timeout: Duration) -> BleResult<Vec<Advertisement>> {
        let mut s = self.sub.lock().unwrap();
        let n = max.min(s.queue.len());
        Ok(s.queue.drain(..n).collect())
    }

    fn connect(&mut self, address: &str, _timeout: Duration) -> BleResult<Box<dyn Gatt>> {
        let p = self.air.0.lock().unwrap().peripherals.get(address).cloned();
        let Some(p) = p else { return Err(BleError::Timeout(format!("{address} didn't answer"))) };
        let generation = {
            let mut st = p.0.lock().unwrap();
            if !st.reachable {
                return Err(BleError::Timeout(format!("{address} didn't answer")));
            }
            st.connects += 1;
            st.connected = true;
            st.generation += 1;
            st.subscribed.clear();
            st.pending.clear();
            st.generation
        };
        Ok(Box::new(FakeLink { p, generation }))
    }
}

type OnWrite = Box<dyn FnMut(&str, &str, &[u8]) -> Vec<(String, String, Vec<u8>)> + Send>;

#[derive(Default)]
pub struct PeripheralState {
    pub services: Vec<GattService>,
    /// (service, characteristic) -> value.
    pub values: BTreeMap<(String, String), Vec<u8>>,
    pub subscribed: BTreeSet<(String, String)>,
    /// Every write: (service, characteristic, data, with response).
    pub writes: Vec<(String, String, Vec<u8>, bool)>,
    pub connects: u32,
    pub connected: bool,
    /// False: connections time out.
    pub reachable: bool,
    pending: VecDeque<Notification>,
    generation: u32,
}

/// A device that accepts GATT connections. Characteristics with "read" answer with their
/// value; a write sets the value, then `on_write` may change others, and every changed value
/// a connection subscribed to comes to it as a notification.
#[derive(Clone)]
pub struct FakePeripheral(pub Arc<Mutex<PeripheralState>>, Arc<Mutex<Option<OnWrite>>>);

impl Default for FakePeripheral {
    fn default() -> Self {
        Self::new()
    }
}

impl FakePeripheral {
    pub fn new() -> Self {
        let st = PeripheralState { reachable: true, ..Default::default() };
        FakePeripheral(Arc::new(Mutex::new(st)), Arc::new(Mutex::new(None)))
    }

    /// Add a service with (characteristic, properties) pairs.
    pub fn service(self, uuid: &str, chars: &[(&str, &[&str])]) -> Self {
        let s = GattService {
            uuid: full(uuid),
            characteristics: chars
                .iter()
                .map(|(c, props)| Characteristic {
                    uuid: full(c),
                    properties: props.iter().map(ToString::to_string).collect(),
                })
                .collect(),
        };
        self.0.lock().unwrap().services.push(s);
        self
    }

    pub fn on_write(self, f: impl FnMut(&str, &str, &[u8]) -> Vec<(String, String, Vec<u8>)> + Send + 'static) -> Self {
        *self.1.lock().unwrap() = Some(Box::new(f));
        self
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, PeripheralState> {
        self.0.lock().unwrap()
    }

    /// Set a value; a subscribed connection is notified.
    pub fn set(&self, service: &str, characteristic: &str, data: &[u8]) {
        let mut st = self.0.lock().unwrap();
        st.set(&full(service), &full(characteristic), data);
    }

    /// The device drops the connection.
    pub fn disconnect(&self) {
        let mut st = self.0.lock().unwrap();
        st.connected = false;
        st.subscribed.clear();
    }

    /// The last value written to a characteristic.
    pub fn written(&self, service: &str, characteristic: &str) -> Option<Vec<u8>> {
        let (s, c) = (full(service), full(characteristic));
        self.state().writes.iter().rev().find(|w| w.0 == s && w.1 == c).map(|w| w.2.clone())
    }
}

impl PeripheralState {
    fn set(&mut self, s: &str, c: &str, data: &[u8]) {
        self.values.insert((s.into(), c.into()), data.to_vec());
        if self.connected && self.subscribed.contains(&(s.into(), c.into())) {
            self.pending.push_back(Notification { service: s.into(), characteristic: c.into(), data: data.to_vec() });
        }
    }

    fn props(&self, s: &str, c: &str) -> Option<&[String]> {
        let svc = self.services.iter().find(|x| x.uuid == s)?;
        svc.characteristics.iter().find(|x| x.uuid == c).map(|x| x.properties.as_slice())
    }
}

fn full(u: &str) -> String {
    full_uuid(u).unwrap_or_else(|| u.to_ascii_lowercase())
}

struct FakeLink {
    p: FakePeripheral,
    generation: u32,
}

impl FakeLink {
    fn live(&self) -> BleResult<std::sync::MutexGuard<'_, PeripheralState>> {
        let st = self.p.0.lock().unwrap();
        if !st.connected || st.generation != self.generation {
            return Err(BleError::Unavailable("the device disconnected".into()));
        }
        Ok(st)
    }

    fn check(st: &PeripheralState, s: &str, c: &str, prop: &[&str]) -> BleResult<()> {
        let Some(props) = st.props(s, c) else {
            return Err(BleError::NotFound(format!(
                "no characteristic {} in service {}",
                short_uuid(c),
                short_uuid(s)
            )));
        };
        if !props.iter().any(|p| prop.contains(&p.as_str())) {
            return Err(BleError::Unsupported(format!("characteristic {} doesn't allow {}", short_uuid(c), prop[0])));
        }
        Ok(())
    }
}

impl Drop for FakeLink {
    fn drop(&mut self) {
        let mut st = self.p.0.lock().unwrap();
        if st.generation == self.generation {
            st.connected = false;
            st.subscribed.clear();
        }
    }
}

impl Gatt for FakeLink {
    fn connected(&self) -> bool {
        self.live().is_ok()
    }

    fn services(&mut self) -> BleResult<Vec<GattService>> {
        Ok(self.live()?.services.clone())
    }

    fn read(&mut self, service: &str, characteristic: &str) -> BleResult<Vec<u8>> {
        let st = self.live()?;
        Self::check(&st, service, characteristic, &["read"])?;
        Ok(st.values.get(&(service.into(), characteristic.into())).cloned().unwrap_or_default())
    }

    fn write(&mut self, service: &str, characteristic: &str, data: &[u8], with_response: bool) -> BleResult<()> {
        {
            let mut st = self.live()?;
            let need: &[&str] = if with_response { &["write"] } else { &["write-without-response", "write"] };
            Self::check(&st, service, characteristic, need)?;
            st.writes.push((service.into(), characteristic.into(), data.to_vec(), with_response));
            st.values.insert((service.into(), characteristic.into()), data.to_vec());
        }
        let changes = match self.p.1.lock().unwrap().as_mut() {
            Some(f) => f(service, characteristic, data),
            None => vec![],
        };
        let mut st = self.p.0.lock().unwrap();
        for (s, c, v) in changes {
            st.set(&full(&s), &full(&c), &v);
        }
        Ok(())
    }

    fn subscribe(&mut self, service: &str, characteristic: &str) -> BleResult<()> {
        let mut st = self.live()?;
        Self::check(&st, service, characteristic, &["notify", "indicate"])?;
        st.subscribed.insert((service.into(), characteristic.into()));
        Ok(())
    }

    fn notification(&mut self, _timeout: Duration) -> BleResult<Option<Notification>> {
        let mut st = self.p.0.lock().unwrap();
        if st.generation != self.generation {
            return Err(BleError::Unavailable("the device disconnected".into()));
        }
        // What came before the device dropped the connection still arrives.
        match st.pending.pop_front() {
            Some(n) => Ok(Some(n)),
            None if !st.connected => Err(BleError::Unavailable("the device disconnected".into())),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radios_hear_what_their_filter_admits() {
        let air = FakeBle::new();
        air.advertise(Advertisement::new("a4:c1:38:00:00:01").service_data("fcd2", &[0x40, 1]));
        let mut r = air.radio();
        r.listen(Arc::new(|a: &Advertisement| a.services().iter().any(|s| s.starts_with("0000fcd2")))).unwrap();
        // The latest from each known device first.
        assert_eq!(r.advertisements(10, Duration::ZERO).unwrap().len(), 1);
        air.advertise(Advertisement::new("a4:c1:38:00:00:02").manufacturer(0x0969, &[1]));
        air.advertise(Advertisement::new("a4:c1:38:00:00:01").service_data("fcd2", &[0x40, 2]));
        let got = r.advertisements(10, Duration::ZERO).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].address, "A4:C1:38:00:00:01");
        assert_eq!(got[0].service_data[0].1, vec![0x40, 2]);
    }

    #[test]
    fn gatt_reads_writes_and_notifications() {
        let air = FakeBle::new();
        let p = FakePeripheral::new()
            .service("fff0", &[("fff1", &["read", "write"]), ("fff2", &["notify"])])
            .on_write(|_, _, d| vec![("fff0".into(), "fff2".into(), d.to_vec())]);
        p.set("fff0", "fff1", &[7]);
        air.peripheral("aa:bb:cc:dd:ee:ff", p.clone());
        let mut r = air.radio();
        let mut g = r.connect("AA:BB:CC:DD:EE:FF", Duration::from_secs(1)).unwrap();
        let (s, c1, c2) = (full("fff0"), full("fff1"), full("fff2"));
        assert_eq!(g.read(&s, &c1).unwrap(), vec![7]);
        assert!(matches!(g.read(&s, &c2), Err(BleError::Unsupported(_))));
        g.subscribe(&s, &c2).unwrap();
        g.write(&s, &c1, &[9], true).unwrap();
        assert_eq!(g.notification(Duration::ZERO).unwrap().unwrap().data, vec![9]);
        assert_eq!(p.written("fff0", "fff1"), Some(vec![9]));
        p.disconnect();
        assert!(!g.connected());
        assert!(g.read(&s, &c1).is_err());
        drop(g);
        assert!(r.connect("AA:BB:CC:DD:EE:FF", Duration::ZERO).unwrap().connected());
        assert_eq!(p.state().connects, 2);
    }
}
