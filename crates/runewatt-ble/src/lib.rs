//! Bluetooth LE backends for the `runewatt:ble@0.1.0` extension (wit/ble/v0.1.0).
//!
//! A [`Radio`] is one plugin's view of the host's adapter: the advertisements its filter
//! admits, and GATT connections ([`Gatt`]). The policy (which grants admit what, limits,
//! logging) lives in `runewatt-lan`'s session; backends only move data:
//!
//! * [`bluez`]: the host's adapter through BlueZ on the D-Bus system bus (Linux). One scan
//!   serves every plugin.
//! * [`fake`]: simulated devices for tests and the harness.
//! * [`NoRadio`]: no Bluetooth here; every call is `unsupported`.

pub mod bluez;
pub mod fake;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

pub use runewatt_pkg::ble::{full_uuid, normalize_address, short_uuid};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BleError {
    Unavailable(String),
    Timeout(String),
    NotFound(String),
    Invalid(String),
    Unsupported(String),
    Internal(String),
}

impl fmt::Display for BleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BleError::Unavailable(m)
            | BleError::Timeout(m)
            | BleError::NotFound(m)
            | BleError::Invalid(m)
            | BleError::Unsupported(m)
            | BleError::Internal(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for BleError {}

pub type BleResult<T> = Result<T, BleError>;

/// One advertisement, merged with its scan response when the adapter had one.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Advertisement {
    /// `AA:BB:CC:DD:EE:FF`.
    pub address: String,
    pub name: Option<String>,
    pub rssi: i16,
    pub manufacturer_data: Vec<(u16, Vec<u8>)>,
    /// (full 128-bit lowercase UUID, data).
    pub service_data: Vec<(String, Vec<u8>)>,
    /// Full 128-bit lowercase UUIDs.
    pub service_uuids: Vec<String>,
    pub seen_ms: u64,
}

impl Advertisement {
    pub fn new(address: &str) -> Self {
        Advertisement { address: normalize_address(address).unwrap_or_else(|| address.into()), ..Default::default() }
    }
    pub fn name(mut self, n: &str) -> Self {
        self.name = Some(n.into());
        self
    }
    pub fn rssi(mut self, r: i16) -> Self {
        self.rssi = r;
        self
    }
    pub fn manufacturer(mut self, company: u16, data: &[u8]) -> Self {
        self.manufacturer_data.push((company, data.to_vec()));
        self
    }
    pub fn service_data(mut self, uuid: &str, data: &[u8]) -> Self {
        self.service_data.push((full_uuid(uuid).unwrap_or_else(|| uuid.into()), data.to_vec()));
        self
    }
    pub fn service(mut self, uuid: &str) -> Self {
        self.service_uuids.push(full_uuid(uuid).unwrap_or_else(|| uuid.into()));
        self
    }
    /// Every service it names, in service data or its list.
    pub fn services(&self) -> Vec<String> {
        let mut v: Vec<String> = self.service_data.iter().map(|(u, _)| u.clone()).collect();
        v.extend(self.service_uuids.iter().cloned());
        v
    }
    pub fn company_ids(&self) -> Vec<u16> {
        self.manufacturer_data.iter().map(|(c, _)| *c).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Characteristic {
    pub uuid: String,
    /// Any of: read, write, write-without-response, notify, indicate.
    pub properties: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GattService {
    pub uuid: String,
    pub characteristics: Vec<Characteristic>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Notification {
    pub service: String,
    pub characteristic: String,
    pub data: Vec<u8>,
}

/// Which advertisements a plugin may see.
pub type AdFilter = Arc<dyn Fn(&Advertisement) -> bool + Send + Sync>;

/// One plugin's view of the host's Bluetooth adapter.
pub trait Radio: Send {
    /// Start handing over advertisements that `filter` admits, beginning with the latest from
    /// each device the host already knows.
    fn listen(&mut self, filter: AdFilter) -> BleResult<()>;
    /// Admitted advertisements since the last call, oldest first, at most `max`; waits up to
    /// `timeout` for the first when none are waiting.
    fn advertisements(&mut self, max: usize, timeout: Duration) -> BleResult<Vec<Advertisement>>;
    fn connect(&mut self, address: &str, timeout: Duration) -> BleResult<Box<dyn Gatt>>;
}

/// A GATT connection; dropping it disconnects. UUIDs are full 128-bit lowercase.
pub trait Gatt: Send {
    fn connected(&self) -> bool;
    fn services(&mut self) -> BleResult<Vec<GattService>>;
    fn read(&mut self, service: &str, characteristic: &str) -> BleResult<Vec<u8>>;
    fn write(&mut self, service: &str, characteristic: &str, data: &[u8], with_response: bool) -> BleResult<()>;
    fn subscribe(&mut self, service: &str, characteristic: &str) -> BleResult<()>;
    fn notification(&mut self, timeout: Duration) -> BleResult<Option<Notification>>;
}

/// No Bluetooth on this host.
pub struct NoRadio(pub String);

impl NoRadio {
    pub fn boxed(why: &str) -> Box<dyn Radio> {
        Box::new(NoRadio(why.into()))
    }
}

impl Radio for NoRadio {
    fn listen(&mut self, _filter: AdFilter) -> BleResult<()> {
        Err(BleError::Unsupported(self.0.clone()))
    }
    fn advertisements(&mut self, _max: usize, _timeout: Duration) -> BleResult<Vec<Advertisement>> {
        Err(BleError::Unsupported(self.0.clone()))
    }
    fn connect(&mut self, _address: &str, _timeout: Duration) -> BleResult<Box<dyn Gatt>> {
        Err(BleError::Unsupported(self.0.clone()))
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
