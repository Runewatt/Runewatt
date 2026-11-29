//! `runewatt:serial@0.1.0` helpers: serial ports on the host (USB sticks, RS-485 adapters,
//! meters with an optical head).
//!
//! List `"runewatt:serial@0.1.0"` in the manifest `extensions`. Grants say which ports a
//! plugin may use: `dev:serial:usb:<vid>:<pid>` (any port on a USB device with those ids,
//! four hex digits each) or `dev:serial:{config.<key>}` (the port the user entered in that
//! setting). One plugin has a port open at a time, and the sticks Runewatt runs its own
//! radios on are never handed out. At most 4 ports at once and 4096 bytes a write or a read.
//!
//! ```ignore
//! // A meter on the port in the "port" setting: dev:serial:{config.port}
//! let port = serial::SerialPort::open(&cfg.port, serial::Settings::baud(9600))?;
//! port.write(b"/?!\r\n")?;
//! let id = port.read_exact(16, Duration::from_secs(2))?;
//! ```

use crate::Result;
use crate::bindings::runewatt::serial::{serial as raw, types::Error as SerialError};
use crate::error::{Error, HostError};
use std::time::{Duration, Instant};

pub use crate::bindings::runewatt::serial::serial::{Flow, Parity, PortInfo, Settings};

/// The extension name for the manifest's `extensions`.
pub const EXTENSION: &str = "runewatt:serial@0.1.0";

/// The serial extension has its own (identical) error type; fold it into the core one.
impl From<SerialError> for Error {
    fn from(e: SerialError) -> Self {
        Error::Host(match e {
            SerialError::Denied(s) => HostError::Denied(s),
            SerialError::NotFound(s) => HostError::NotFound(s),
            SerialError::Invalid(s) => HostError::Invalid(s),
            SerialError::Conflict(s) => HostError::Conflict(s),
            SerialError::LimitExceeded(s) => HostError::LimitExceeded(s),
            SerialError::Unavailable(s) => HostError::Unavailable(s),
            SerialError::Timeout(s) => HostError::Timeout(s),
            SerialError::Unsupported(s) => HostError::Unsupported(s),
            SerialError::Internal(s) => HostError::Internal(s),
        })
    }
}

impl Settings {
    /// `baud` with 8 data bits, no parity, 1 stop bit and no flow control (8N1).
    pub fn baud(baud: u32) -> Self {
        Settings { baud, data_bits: 8, parity: Parity::None, stop_bits: 1, flow: Flow::None }
    }
}

impl Default for Settings {
    /// 9600 baud, 8N1.
    fn default() -> Self {
        Settings::baud(9600)
    }
}

impl PortInfo {
    /// (vendor, product), for a port on a USB device.
    pub fn usb_ids(&self) -> Option<(u16, u16)> {
        Some((self.vid?, self.pid?))
    }
}

/// The host's serial ports that the plugin's grants admit, sorted by path.
pub fn list_ports() -> Result<Vec<PortInfo>> {
    Ok(raw::list_ports()?)
}

/// An open serial port. Closed on drop.
pub struct SerialPort(raw::Port);

impl SerialPort {
    /// `device` is a path (`/dev/ttyUSB0`, a `/dev/serial/by-id` link, `COM3`) or
    /// `usb:<vid>:<pid>` for the first port on a USB device with those ids. Needs a
    /// `dev:serial` grant that admits it; `conflict` when another plugin has it open.
    pub fn open(device: &str, settings: Settings) -> Result<Self> {
        Ok(Self(raw::Port::open(device, settings)?))
    }
    /// The path it was opened at.
    pub fn path(&self) -> String {
        self.0.path()
    }
    /// At most 4096 bytes.
    pub fn write(&self, data: &[u8]) -> Result<()> {
        Ok(self.0.write(data)?)
    }
    /// What's waiting, or the first bytes within `timeout`; at most `max` (up to 4096). Empty
    /// when nothing came. The host cuts long waits short; loop for longer ones.
    pub fn read(&self, max: u32, timeout: Duration) -> Result<Vec<u8>> {
        Ok(self.0.read(max, timeout.as_millis().min(u32::MAX as u128) as u32)?)
    }
    /// Exactly `n` bytes, waiting up to `timeout` in all; a `timeout` error when fewer came.
    pub fn read_exact(&self, n: usize, timeout: Duration) -> Result<Vec<u8>> {
        let end = Instant::now() + timeout;
        let mut got = Vec::with_capacity(n);
        while got.len() < n {
            let left = end.saturating_duration_since(Instant::now());
            let want = (n - got.len()).min(4096) as u32;
            got.extend(self.read(want, left)?);
            if got.len() < n && left.is_zero() {
                return Err(Error::Host(HostError::Timeout(format!(
                    "{} of {n} bytes from {} within {} ms",
                    got.len(),
                    self.path(),
                    timeout.as_millis()
                ))));
            }
        }
        Ok(got)
    }
    /// Set the DTR and RTS lines (some adapters power the device or switch RS-485 direction
    /// with them).
    pub fn set_signals(&self, dtr: bool, rts: bool) -> Result<()> {
        Ok(self.0.set_signals(dtr, rts)?)
    }
    /// Throw away what arrived and wasn't read (before sending a request, say).
    pub fn clear_input(&self) -> Result<()> {
        Ok(self.0.clear_input()?)
    }
}
