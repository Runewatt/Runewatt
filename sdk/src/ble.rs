//! `runewatt:ble@0.1.0` helpers: Bluetooth LE devices near the host.
//!
//! List `"runewatt:ble@0.1.0"` in the manifest `extensions`. The host scans all the time and
//! hands a plugin only the advertisements its grants admit: `ble:scan:service:<uuid>`,
//! `ble:scan:manufacturer:<company>` or `ble:scan:name:<prefix>`. Every device it's given
//! becomes `{discovered}`, so `ble:connect:{discovered}` then lets it connect;
//! `ble:connect:{config.<key>}` allows the addresses the user typed instead.
//!
//! ```ignore
//! // BTHome sensors: ble:scan:service:fcd2
//! for ad in ble::advertisements(64, Duration::ZERO)? {
//!     if let Some(data) = ad.service_data_for("fcd2") {
//!         log::info(&format!("{} sent {} bytes", ad.address, data.len()));
//!     }
//! }
//! ```

use crate::Result;
use crate::bindings::runewatt::ble::{ble as raw, types::Error as BleError};
use crate::error::{Error, HostError};
use std::time::{Duration, Instant};

pub use crate::bindings::runewatt::ble::ble::{Advertisement, Characteristic, GattService, Notification};

/// The extension name for the manifest's `extensions`.
pub const EXTENSION: &str = "runewatt:ble@0.1.0";

const BASE_SUFFIX: &str = "-0000-1000-8000-00805f9b34fb";

/// The Bluetooth extension has its own (identical) error type; fold it into the core one.
impl From<BleError> for Error {
    fn from(e: BleError) -> Self {
        Error::Host(match e {
            BleError::Denied(s) => HostError::Denied(s),
            BleError::NotFound(s) => HostError::NotFound(s),
            BleError::Invalid(s) => HostError::Invalid(s),
            BleError::Conflict(s) => HostError::Conflict(s),
            BleError::LimitExceeded(s) => HostError::LimitExceeded(s),
            BleError::Unavailable(s) => HostError::Unavailable(s),
            BleError::Timeout(s) => HostError::Timeout(s),
            BleError::Unsupported(s) => HostError::Unsupported(s),
            BleError::Internal(s) => HostError::Internal(s),
        })
    }
}

/// `fcd2` -> `0000fcd2-0000-1000-8000-00805f9b34fb`; a full UUID comes back lowercased.
pub fn uuid(short_or_full: &str) -> String {
    let s = short_or_full.trim().to_ascii_lowercase();
    match s.len() {
        4 | 8 => format!("{s:0>8}{BASE_SUFFIX}"),
        _ => s,
    }
}

impl Advertisement {
    /// The service data for a service (`fcd2` or a full UUID).
    pub fn service_data_for(&self, service: &str) -> Option<&[u8]> {
        let u = uuid(service);
        self.service_data.iter().find(|s| s.uuid == u).map(|s| s.data.as_slice())
    }
    /// The manufacturer data from a company.
    pub fn manufacturer_data_for(&self, company: u16) -> Option<&[u8]> {
        self.manufacturer_data.iter().find(|m| m.company == company).map(|m| m.data.as_slice())
    }
    /// Whether it lists a service (`fcd2` or a full UUID).
    pub fn has_service(&self, service: &str) -> bool {
        let u = uuid(service);
        self.service_uuids.contains(&u) || self.service_data.iter().any(|s| s.uuid == u)
    }
}

/// Advertisements since the last call that the plugin's scan grants admit, oldest first, at
/// most `max`. Waits up to `timeout` for the first when none are waiting.
pub fn advertisements(max: u32, timeout: Duration) -> Result<Vec<Advertisement>> {
    Ok(raw::advertisements(max, timeout.as_millis() as u32)?)
}

/// A GATT connection. Disconnected on drop.
pub struct Peripheral(raw::Peripheral);

impl Peripheral {
    /// Needs a `ble:connect` grant that matches `address`. At most 2 at once.
    pub fn connect(address: &str, timeout: Duration) -> Result<Self> {
        Ok(Self(raw::connect(address, timeout.as_millis() as u32)?))
    }
    pub fn address(&self) -> String {
        self.0.address()
    }
    /// False once the device went away; connect again for a new one.
    pub fn connected(&self) -> bool {
        self.0.connected()
    }
    pub fn services(&self) -> Result<Vec<GattService>> {
        Ok(self.0.services()?)
    }
    /// UUIDs as `fff0` or in full.
    pub fn read(&self, service: &str, characteristic: &str) -> Result<Vec<u8>> {
        Ok(self.0.read(service, characteristic)?)
    }
    /// At most 512 bytes; `with_response` waits for the device to confirm.
    pub fn write(&self, service: &str, characteristic: &str, data: &[u8], with_response: bool) -> Result<()> {
        Ok(self.0.write(service, characteristic, data, with_response)?)
    }
    pub fn subscribe(&self, service: &str, characteristic: &str) -> Result<()> {
        Ok(self.0.subscribe(service, characteristic)?)
    }
    /// The next notification within `timeout` (zero: only one already waiting).
    pub fn notification(&self, timeout: Duration) -> Result<Option<Notification>> {
        Ok(self.0.notification(timeout.as_millis() as u32)?)
    }
    /// Write, then wait up to `timeout` for a notification from `notify_characteristic`
    /// (devices that answer commands that way). Other notifications that come first are
    /// passed over.
    pub fn request(
        &self,
        service: &str,
        characteristic: &str,
        data: &[u8],
        notify_characteristic: &str,
        timeout: Duration,
    ) -> Result<Option<Vec<u8>>> {
        self.write(service, characteristic, data, true)?;
        let want = uuid(notify_characteristic);
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let Some(n) = self.notification(left)? else { return Ok(None) };
            if n.characteristic == want {
                return Ok(Some(n.data));
            }
            if left.is_zero() {
                return Ok(None);
            }
        }
    }
}
