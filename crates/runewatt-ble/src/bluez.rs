//! The host's Bluetooth adapter through BlueZ (`bluetoothd`) on the D-Bus system bus.
//!
//! One scanner serves every plugin: the first radio that listens starts discovery on the first
//! adapter (LE only, duplicates reported, so sensor readings keep coming), and a thread reads
//! BlueZ's device objects once a second. A device whose advertised data or signal changed is
//! handed to each radio whose filter admits it. BlueZ forgets devices it stops hearing.
//!
//! GATT goes through BlueZ too: `Device1.Connect`, the `GattService1` and
//! `GattCharacteristic1` objects under the device, `ReadValue`, `WriteValue`, `StartNotify`
//! and the characteristic's `Value` changes. Every call runs with a deadline, so a device that
//! went out of range can't hold a plugin past its budget.
//!
//! In a container, BlueZ runs on the host: mount `/run/dbus` (docs/docker.md).

use crate::*;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::Instant;
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const BLUEZ: &str = "org.bluez";
const DEVICE: &str = "org.bluez.Device1";
const ADAPTER: &str = "org.bluez.Adapter1";
const SERVICE: &str = "org.bluez.GattService1";
const CHARACTERISTIC: &str = "org.bluez.GattCharacteristic1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const QUEUE: usize = 256;
const POLL: Duration = Duration::from_secs(1);

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

#[derive(Default)]
struct Sub {
    filter: Option<AdFilter>,
    queue: VecDeque<Advertisement>,
}

#[derive(Default)]
struct HubState {
    subs: Vec<Weak<(Mutex<Sub>, Condvar)>>,
    latest: BTreeMap<String, Advertisement>,
    running: bool,
    /// Why the scanner isn't working, when it isn't.
    error: Option<String>,
}

struct Hub {
    state: Mutex<HubState>,
}

fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| Hub { state: Mutex::new(HubState::default()) })
}

/// The latest advertisement from each device the scanner hears, without starting it: empty
/// unless a plugin is already listening. The shared scanner, once started, scans on until
/// Runewatt stops; [`sweep`] scans briefly instead.
pub fn heard() -> Vec<Advertisement> {
    let st = hub().state.lock().unwrap();
    if st.running { st.latest.values().cloned().collect() } else { vec![] }
}

/// For device discovery: what the shared scanner hears if a plugin started it, or else one
/// short scan of its own. BlueZ keeps a discovery session per D-Bus client, so this one ends
/// with its `StopDiscovery` (or its connection) without touching anyone else's. Empty when
/// there is no Bluetooth.
pub fn sweep(wait: Duration) -> Vec<Advertisement> {
    if hub().state.lock().unwrap().running {
        return heard();
    }
    let run = || -> BleResult<Vec<Advertisement>> {
        let conn = bus()?;
        let adapter = start_discovery(&conn)?;
        std::thread::sleep(wait);
        let objs = objects(&conn).map_err(|e| zerr("reading Bluetooth devices", e));
        let _ = conn.call_method(Some(BLUEZ), adapter.as_str(), Some(ADAPTER), "StopDiscovery", &());
        let prefix = format!("{adapter}/");
        let now = now_ms();
        Ok(objs?
            .iter()
            .filter(|(path, _)| path.as_str().starts_with(&prefix))
            .filter_map(|(_, ifaces)| ifaces.get(DEVICE).and_then(advertisement))
            .map(|mut ad| {
                ad.seen_ms = now;
                ad
            })
            .collect())
    };
    run().unwrap_or_default()
}

/// A radio for one plugin on the host's adapter.
pub fn radio() -> Box<dyn Radio> {
    Box::new(BluezRadio { sub: Arc::new((Mutex::new(Sub::default()), Condvar::new())) })
}

fn bus() -> BleResult<Connection> {
    Connection::system().map_err(|e| {
        BleError::Unavailable(format!(
            "can't reach BlueZ on the D-Bus system bus ({e}); Bluetooth needs Linux with bluetoothd running"
        ))
    })
}

fn zerr(what: &str, e: zbus::Error) -> BleError {
    let s = e.to_string();
    if s.contains("ServiceUnknown") || s.contains("NameHasNoOwner") {
        BleError::Unavailable(format!("{what}: bluetoothd isn't running"))
    } else if s.contains("NotSupported") {
        BleError::Unsupported(format!("{what}: {s}"))
    } else if s.contains("NotPermitted") || s.contains("InvalidValueLength") || s.contains("InvalidArguments") {
        BleError::Invalid(format!("{what}: {s}"))
    } else {
        BleError::Unavailable(format!("{what}: {s}"))
    }
}

/// Run a blocking D-Bus call with a deadline.
fn timed<T: Send + 'static>(
    timeout: Duration,
    what: &str,
    f: impl FnOnce() -> zbus::Result<T> + Send + 'static,
) -> BleResult<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(zerr(what, e)),
        Err(_) => Err(BleError::Timeout(format!("{what} took longer than {} ms", timeout.as_millis()))),
    }
}

fn objects(conn: &Connection) -> zbus::Result<Objects> {
    conn.call_method(Some(BLUEZ), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())?
        .body()
        .deserialize::<Objects>()
}

// ---------------------------------------------------------------- values --

fn inner<'a, 'b>(v: &'a Value<'b>) -> &'a Value<'b> {
    match v {
        Value::Value(b) => inner(b),
        v => v,
    }
}

fn bytes(v: &Value<'_>) -> Option<Vec<u8>> {
    match inner(v) {
        Value::Array(a) => a
            .iter()
            .map(|x| match inner(x) {
                Value::U8(b) => Some(*b),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

fn string(v: &Value<'_>) -> Option<String> {
    match inner(v) {
        Value::Str(s) => Some(s.to_string()),
        Value::ObjectPath(p) => Some(p.to_string()),
        _ => None,
    }
}

fn strings(v: &Value<'_>) -> Vec<String> {
    match inner(v) {
        Value::Array(a) => a.iter().filter_map(string).collect(),
        _ => vec![],
    }
}

fn flag(v: Option<&OwnedValue>) -> bool {
    matches!(v.map(|v| inner(v)), Some(Value::Bool(true)))
}

/// An advertisement from a `Device1`'s properties; none without a signal (not heard lately).
fn advertisement(p: &Props) -> Option<Advertisement> {
    let rssi = match inner(p.get("RSSI")?) {
        Value::I16(r) => *r,
        _ => return None,
    };
    let address = normalize_address(&string(p.get("Address")?)?)?;
    let mut ad = Advertisement { address, rssi, ..Default::default() };
    ad.name = p.get("Name").and_then(|v| string(v));
    if let Some(Value::Dict(d)) = p.get("ManufacturerData").map(|v| inner(v)) {
        for (k, v) in d.iter() {
            if let (Value::U16(c), Some(b)) = (inner(k), bytes(v)) {
                ad.manufacturer_data.push((*c, b));
            }
        }
        ad.manufacturer_data.sort();
    }
    if let Some(Value::Dict(d)) = p.get("ServiceData").map(|v| inner(v)) {
        for (k, v) in d.iter() {
            if let (Some(u), Some(b)) = (string(k).and_then(|u| full_uuid(&u)), bytes(v)) {
                ad.service_data.push((u, b));
            }
        }
        ad.service_data.sort();
    }
    ad.service_uuids =
        p.get("UUIDs").map(|v| strings(v)).unwrap_or_default().iter().filter_map(|u| full_uuid(u)).collect();
    Some(ad)
}

// --------------------------------------------------------------- scanner --

fn start_scanner() {
    let mut st = hub().state.lock().unwrap();
    if st.running {
        return;
    }
    st.running = true;
    drop(st);
    std::thread::Builder::new()
        .name("bluez-scan".into())
        .spawn(|| {
            loop {
                if let Err(e) = scan() {
                    hub().state.lock().unwrap().error = Some(e.to_string());
                }
                std::thread::sleep(Duration::from_secs(10));
            }
        })
        .expect("spawn the Bluetooth scanner");
}

/// Start LE discovery (duplicates reported) on the first adapter, for this connection; its path.
fn start_discovery(conn: &Connection) -> BleResult<String> {
    let objs = objects(conn).map_err(|e| zerr("listing Bluetooth adapters", e))?;
    let mut adapters: Vec<&OwnedObjectPath> =
        objs.iter().filter(|(_, i)| i.contains_key(ADAPTER)).map(|(p, _)| p).collect();
    adapters.sort_by_key(|p| p.as_str().to_string());
    let adapter =
        adapters.first().ok_or_else(|| BleError::Unavailable("no Bluetooth adapter".into()))?.as_str().to_string();
    let filter: HashMap<&str, Value<'_>> =
        HashMap::from([("Transport", Value::from("le")), ("DuplicateData", Value::from(true))]);
    conn.call_method(Some(BLUEZ), adapter.as_str(), Some(ADAPTER), "SetDiscoveryFilter", &(filter,))
        .map_err(|e| zerr("setting the scan filter", e))?;
    if let Err(e) = conn.call_method(Some(BLUEZ), adapter.as_str(), Some(ADAPTER), "StartDiscovery", &()) {
        // Someone else's discovery serves as well.
        if !e.to_string().contains("InProgress") {
            return Err(zerr("starting a scan", e));
        }
    }
    Ok(adapter)
}

/// Discover and hand out advertisements until something breaks.
fn scan() -> BleResult<()> {
    let conn = bus()?;
    let adapter = start_discovery(&conn)?;
    hub().state.lock().unwrap().error = None;
    let prefix = format!("{adapter}/");
    let mut last: HashMap<String, Advertisement> = HashMap::new();
    loop {
        let objs = objects(&conn).map_err(|e| zerr("reading Bluetooth devices", e))?;
        let now = now_ms();
        let mut heard = vec![];
        for (path, ifaces) in &objs {
            if !path.as_str().starts_with(&prefix) {
                continue;
            }
            let Some(mut ad) = ifaces.get(DEVICE).and_then(advertisement) else { continue };
            if last.get(&ad.address) == Some(&ad) {
                continue;
            }
            last.insert(ad.address.clone(), ad.clone());
            ad.seen_ms = now;
            heard.push(ad);
        }
        if !heard.is_empty() {
            deliver(heard);
        }
        std::thread::sleep(POLL);
    }
}

fn deliver(ads: Vec<Advertisement>) {
    let mut st = hub().state.lock().unwrap();
    st.subs.retain(|s| s.strong_count() > 0);
    let subs: Vec<_> = st.subs.iter().filter_map(Weak::upgrade).collect();
    for ad in ads {
        for s in &subs {
            let mut q = s.0.lock().unwrap();
            if q.filter.as_ref().is_some_and(|f| f(&ad)) {
                if q.queue.len() >= QUEUE {
                    q.queue.pop_front();
                }
                q.queue.push_back(ad.clone());
                s.1.notify_all();
            }
        }
        if st.latest.len() < 4096 || st.latest.contains_key(&ad.address) {
            st.latest.insert(ad.address.clone(), ad);
        }
    }
}

struct BluezRadio {
    sub: Arc<(Mutex<Sub>, Condvar)>,
}

impl Radio for BluezRadio {
    fn listen(&mut self, filter: AdFilter) -> BleResult<()> {
        // Fail early, with the reason, where there's no BlueZ at all.
        let _ = bus()?;
        start_scanner();
        let mut st = hub().state.lock().unwrap();
        {
            let mut s = self.sub.0.lock().unwrap();
            s.queue = st.latest.values().filter(|a| filter(a)).cloned().collect();
            s.filter = Some(filter);
        }
        st.subs.push(Arc::downgrade(&self.sub));
        Ok(())
    }

    fn advertisements(&mut self, max: usize, timeout: Duration) -> BleResult<Vec<Advertisement>> {
        let deadline = Instant::now() + timeout;
        let mut s = self.sub.0.lock().unwrap();
        while s.queue.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                if let Some(e) = hub().state.lock().unwrap().error.clone() {
                    return Err(BleError::Unavailable(e));
                }
                return Ok(vec![]);
            }
            s = self.sub.1.wait_timeout(s, left).unwrap().0;
        }
        let n = max.min(s.queue.len());
        Ok(s.queue.drain(..n).collect())
    }

    fn connect(&mut self, address: &str, timeout: Duration) -> BleResult<Box<dyn Gatt>> {
        let deadline = Instant::now() + timeout;
        let conn = bus()?;
        let objs = objects(&conn).map_err(|e| zerr("finding the device", e))?;
        let path = objs
            .iter()
            .find(|(_, i)| {
                i.get(DEVICE).and_then(|p| p.get("Address")).and_then(|v| string(v)).and_then(|a| normalize_address(&a))
                    == Some(address.to_string())
            })
            .map(|(p, _)| p.as_str().to_string())
            .ok_or_else(|| BleError::NotFound(format!("{address} hasn't been heard lately")))?;
        let (c, p) = (conn.clone(), path.clone());
        timed(timeout, &format!("connecting to {address}"), move || {
            c.call_method(Some(BLUEZ), p.as_str(), Some(DEVICE), "Connect", &()).map(|_| ())
        })?;
        let link = BluezLink { conn, path, chars: HashMap::new(), inbox: None };
        // Services are usable once BlueZ has resolved them.
        while !link.property(DEVICE, "ServicesResolved") {
            if Instant::now() >= deadline {
                return Err(BleError::Timeout(format!("{address} connected but didn't list its services in time")));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(Box::new(link))
    }
}

// ------------------------------------------------------------------ GATT --

/// What a connection's notification reader shares with it.
#[derive(Default)]
struct Inbox {
    queue: Mutex<VecDeque<Notification>>,
    ready: Condvar,
    /// Characteristic object path -> (service, characteristic).
    paths: Mutex<HashMap<String, (String, String)>>,
    disconnected: AtomicBool,
}

struct BluezLink {
    conn: Connection,
    path: String,
    /// (service, characteristic) -> object path.
    chars: HashMap<(String, String), String>,
    inbox: Option<Arc<Inbox>>,
}

impl BluezLink {
    fn property(&self, iface: &str, name: &str) -> bool {
        let r = self.conn.call_method(Some(BLUEZ), self.path.as_str(), Some(PROPERTIES), "Get", &(iface, name));
        flag(r.ok().and_then(|m| m.body().deserialize::<OwnedValue>().ok()).as_ref())
    }

    fn char_path(&mut self, service: &str, characteristic: &str) -> BleResult<String> {
        let key = (service.to_string(), characteristic.to_string());
        if !self.chars.contains_key(&key) {
            self.services()?;
        }
        self.chars.get(&key).cloned().ok_or_else(|| {
            BleError::NotFound(format!(
                "no characteristic {} in service {}",
                short_uuid(characteristic),
                short_uuid(service)
            ))
        })
    }

    fn call<B>(&self, path: String, method: &'static str, body: B, what: String) -> BleResult<zbus::message::Message>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType + Send + 'static,
    {
        let c = self.conn.clone();
        timed(Duration::from_secs(10), &what, move || {
            c.call_method(Some(BLUEZ), path.as_str(), Some(CHARACTERISTIC), method, &body)
        })
    }

    /// Start the thread that reads this device's property changes into the inbox. It ends
    /// with the connection: dropping it disconnects, and the disconnect is a change too.
    fn inbox(&mut self) -> BleResult<Arc<Inbox>> {
        if let Some(i) = &self.inbox {
            return Ok(i.clone());
        }
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(PROPERTIES)
            .and_then(|b| b.member("PropertiesChanged"))
            .and_then(|b| b.path_namespace(self.path.clone()))
            .map_err(|e| zerr("watching notifications", e))?
            .build();
        let it = zbus::blocking::MessageIterator::for_match_rule(rule, &self.conn, Some(256))
            .map_err(|e| zerr("watching notifications", e))?;
        let inbox = Arc::new(Inbox::default());
        let weak = Arc::downgrade(&inbox);
        let device = self.path.clone();
        std::thread::Builder::new()
            .name("bluez-notify".into())
            .spawn(move || {
                for m in it {
                    let Some(inbox) = weak.upgrade() else { break };
                    let Ok(m) = m else { continue };
                    let path = m.header().path().map(ToString::to_string).unwrap_or_default();
                    let Ok((iface, changed, _)) = m.body().deserialize::<(String, Props, Vec<String>)>() else {
                        continue;
                    };
                    if iface == DEVICE && path == device {
                        if changed.get("Connected").is_some_and(|v| matches!(inner(v), Value::Bool(false))) {
                            inbox.disconnected.store(true, Ordering::SeqCst);
                            inbox.ready.notify_all();
                            break;
                        }
                        continue;
                    }
                    if iface != CHARACTERISTIC {
                        continue;
                    }
                    let target = inbox.paths.lock().unwrap().get(&path).cloned();
                    let (Some(data), Some((s, c))) = (changed.get("Value").and_then(|v| bytes(v)), target) else {
                        continue;
                    };
                    let mut q = inbox.queue.lock().unwrap();
                    if q.len() >= QUEUE {
                        q.pop_front();
                    }
                    q.push_back(Notification { service: s, characteristic: c, data });
                    inbox.ready.notify_all();
                }
            })
            .map_err(|e| BleError::Internal(format!("starting the notification reader: {e}")))?;
        self.inbox = Some(inbox.clone());
        Ok(inbox)
    }
}

impl Drop for BluezLink {
    fn drop(&mut self) {
        let (c, p) = (self.conn.clone(), self.path.clone());
        std::thread::spawn(move || {
            let _ = c.call_method(Some(BLUEZ), p.as_str(), Some(DEVICE), "Disconnect", &());
        });
    }
}

impl Gatt for BluezLink {
    fn connected(&self) -> bool {
        self.property(DEVICE, "Connected")
    }

    fn services(&mut self) -> BleResult<Vec<GattService>> {
        let objs = objects(&self.conn).map_err(|e| zerr("listing services", e))?;
        let prefix = format!("{}/", self.path);
        let mut services: BTreeMap<String, GattService> = BTreeMap::new();
        for (path, ifaces) in &objs {
            if let Some(p) = ifaces.get(SERVICE).filter(|_| path.as_str().starts_with(&prefix))
                && let Some(u) = p.get("UUID").and_then(|v| string(v)).and_then(|u| full_uuid(&u))
            {
                services.insert(path.as_str().to_string(), GattService { uuid: u, characteristics: vec![] });
            }
        }
        self.chars.clear();
        for (path, ifaces) in &objs {
            let Some(p) = ifaces.get(CHARACTERISTIC).filter(|_| path.as_str().starts_with(&prefix)) else { continue };
            let (Some(svc), Some(u)) = (
                p.get("Service").and_then(|v| string(v)),
                p.get("UUID").and_then(|v| string(v)).and_then(|u| full_uuid(&u)),
            ) else {
                continue;
            };
            let Some(s) = services.get_mut(&svc) else { continue };
            let flags = p.get("Flags").map(|v| strings(v)).unwrap_or_default();
            const KNOWN: [&str; 5] = ["read", "write", "write-without-response", "notify", "indicate"];
            let properties = flags.into_iter().filter(|f| KNOWN.contains(&f.as_str())).collect();
            self.chars.insert((s.uuid.clone(), u.clone()), path.as_str().to_string());
            s.characteristics.push(Characteristic { uuid: u, properties });
        }
        Ok(services.into_values().collect())
    }

    fn read(&mut self, service: &str, characteristic: &str) -> BleResult<Vec<u8>> {
        let path = self.char_path(service, characteristic)?;
        let opts: HashMap<String, OwnedValue> = HashMap::new();
        let m = self.call(path, "ReadValue", (opts,), format!("reading {}", short_uuid(characteristic)))?;
        m.body().deserialize::<Vec<u8>>().map_err(|e| zerr("reading", e))
    }

    fn write(&mut self, service: &str, characteristic: &str, data: &[u8], with_response: bool) -> BleResult<()> {
        let path = self.char_path(service, characteristic)?;
        let kind = if with_response { "request" } else { "command" };
        let opts: HashMap<String, OwnedValue> =
            HashMap::from([("type".to_string(), OwnedValue::from(zbus::zvariant::Str::from(kind)))]);
        self.call(path, "WriteValue", (data.to_vec(), opts), format!("writing {}", short_uuid(characteristic)))?;
        Ok(())
    }

    fn subscribe(&mut self, service: &str, characteristic: &str) -> BleResult<()> {
        let path = self.char_path(service, characteristic)?;
        let inbox = self.inbox()?;
        inbox.paths.lock().unwrap().insert(path.clone(), (service.to_string(), characteristic.to_string()));
        self.call(path, "StartNotify", (), format!("subscribing to {}", short_uuid(characteristic)))?;
        Ok(())
    }

    fn notification(&mut self, timeout: Duration) -> BleResult<Option<Notification>> {
        let Some(inbox) = self.inbox.clone() else { return Ok(None) };
        let deadline = Instant::now() + timeout;
        let mut q = inbox.queue.lock().unwrap();
        loop {
            if let Some(n) = q.pop_front() {
                return Ok(Some(n));
            }
            if inbox.disconnected.load(Ordering::SeqCst) {
                return Err(BleError::Unavailable("the device disconnected".into()));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            q = inbox.ready.wait_timeout(q, left).unwrap().0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_properties_become_advertisements() {
        let mut p: Props = HashMap::new();
        p.insert("Address".into(), OwnedValue::from(zbus::zvariant::Str::from("a4:c1:38:0a:1b:2c")));
        p.insert("RSSI".into(), OwnedValue::from(-67i16));
        p.insert("Name".into(), OwnedValue::from(zbus::zvariant::Str::from("ATC_0A1B2C")));
        let sd: HashMap<String, Value<'_>> =
            HashMap::from([("0000fcd2-0000-1000-8000-00805f9b34fb".to_string(), Value::from(vec![0x40u8, 1, 2]))]);
        p.insert("ServiceData".into(), OwnedValue::try_from(Value::from(sd)).unwrap());
        let md: HashMap<u16, Value<'_>> = HashMap::from([(0x0969u16, Value::from(vec![9u8]))]);
        p.insert("ManufacturerData".into(), OwnedValue::try_from(Value::from(md)).unwrap());
        let ad = advertisement(&p).unwrap();
        assert_eq!(ad.address, "A4:C1:38:0A:1B:2C");
        assert_eq!(ad.rssi, -67);
        assert_eq!(ad.name.as_deref(), Some("ATC_0A1B2C"));
        assert_eq!(ad.service_data, vec![("0000fcd2-0000-1000-8000-00805f9b34fb".to_string(), vec![0x40, 1, 2])]);
        assert_eq!(ad.manufacturer_data, vec![(0x0969, vec![9])]);
        // Not heard lately: no signal, no advertisement.
        p.remove("RSSI");
        assert!(advertisement(&p).is_none());
    }
}
