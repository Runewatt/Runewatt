//! Serial port backends for the `runewatt:serial@0.1.0` extension (wit/serial/v0.1.0).
//!
//! A [`Serial`] is one plugin's view of the host's serial ports: which exist, and opening one
//! ([`Port`]). The policy (which grants admit which ports, one owner per port, the radios
//! Runewatt keeps for itself, limits, logging) lives in `runewatt-lan`'s session; backends
//! only move bytes:
//!
//! * [`system`]: the host's ports through the `serial2` crate (Linux, Windows, macOS). On
//!   Linux, USB ids come from sysfs, so no libudev is needed.
//! * [`fake`]: simulated ports for tests and the harness.
//! * [`NoSerial`]: no serial ports here; every call is `unsupported`.

pub mod fake;
pub mod system;

use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SerialError {
    /// Transient: unplugged, an I/O error, no permission to open it.
    Unavailable(String),
    /// Another program has the port open.
    Busy(String),
    /// A write the port didn't take in time.
    Timeout(String),
    NotFound(String),
    /// Not a serial port, or settings it can't take.
    Invalid(String),
    Unsupported(String),
    Internal(String),
}

impl fmt::Display for SerialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SerialError::Unavailable(m)
            | SerialError::Busy(m)
            | SerialError::Timeout(m)
            | SerialError::NotFound(m)
            | SerialError::Invalid(m)
            | SerialError::Unsupported(m)
            | SerialError::Internal(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for SerialError {}

pub type SerialResult<T> = Result<T, SerialError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Parity {
    #[default]
    None,
    Even,
    Odd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Flow {
    #[default]
    None,
    RtsCts,
}

/// How to set up the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub baud: u32,
    /// 5 to 8.
    pub data_bits: u8,
    pub parity: Parity,
    /// 1 or 2.
    pub stop_bits: u8,
    pub flow: Flow,
}

impl Default for Settings {
    /// 9600 baud, 8N1, no flow control.
    fn default() -> Self {
        Settings { baud: 9600, data_bits: 8, parity: Parity::None, stop_bits: 1, flow: Flow::None }
    }
}

impl Settings {
    /// `baud` with 8N1 and no flow control.
    pub fn baud(baud: u32) -> Self {
        Settings { baud, ..Default::default() }
    }

    /// Why the line can't be set up like this, if it can't.
    pub fn check(&self) -> Result<(), String> {
        if !(50..=4_000_000).contains(&self.baud) {
            return Err(format!("{} baud isn't a serial speed (50 to 4000000)", self.baud));
        }
        if !(5..=8).contains(&self.data_bits) {
            return Err(format!("{} data bits: 5 to 8", self.data_bits));
        }
        if !(1..=2).contains(&self.stop_bits) {
            return Err(format!("{} stop bits: 1 or 2", self.stop_bits));
        }
        Ok(())
    }
}

impl fmt::Display for Settings {
    /// `57600 8N1`, `9600 7E2 rts-cts`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = match self.parity {
            Parity::None => 'N',
            Parity::Even => 'E',
            Parity::Odd => 'O',
        };
        write!(f, "{} {}{p}{}", self.baud, self.data_bits, self.stop_bits)?;
        if self.flow == Flow::RtsCts {
            f.write_str(" rts-cts")?;
        }
        Ok(())
    }
}

/// A serial port the host sees.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PortInfo {
    /// `/dev/ttyUSB0`, `COM3`.
    pub path: String,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub serial_number: Option<String>,
    pub product: Option<String>,
}

impl PortInfo {
    /// (vendor, product), for a port on a USB device.
    pub fn usb_ids(&self) -> Option<(u16, u16)> {
        Some((self.vid?, self.pid?))
    }
}

/// One plugin's view of the host's serial ports.
pub trait Serial: Send {
    /// Every serial port the host sees now, sorted by path.
    fn ports(&self) -> SerialResult<Vec<PortInfo>>;
    /// A key that is the same for every path naming one device (a `/dev/serial/by-id` link
    /// and the tty it points at, say), for comparing ports.
    fn identity(&self, path: &str) -> String;
    fn open(&mut self, path: &str, settings: &Settings) -> SerialResult<Box<dyn Port>>;
}

/// An open serial port; dropping it closes it.
pub trait Port: Send {
    /// Send all of `data`, waiting at most `timeout` for the port to take it.
    fn write(&mut self, data: &[u8], timeout: Duration) -> SerialResult<()>;
    /// What's waiting, or the first bytes within `timeout`; at most `max`. Empty if none came.
    fn read(&mut self, max: usize, timeout: Duration) -> SerialResult<Vec<u8>>;
    fn set_signals(&mut self, dtr: bool, rts: bool) -> SerialResult<()>;
    /// Throw away what arrived and wasn't read.
    fn clear_input(&mut self) -> SerialResult<()>;
}

/// No serial ports on this host.
pub struct NoSerial(pub String);

impl NoSerial {
    pub fn boxed(why: &str) -> Box<dyn Serial> {
        Box::new(NoSerial(why.into()))
    }
}

impl Serial for NoSerial {
    fn ports(&self) -> SerialResult<Vec<PortInfo>> {
        Err(SerialError::Unsupported(self.0.clone()))
    }
    fn identity(&self, path: &str) -> String {
        path.to_string()
    }
    fn open(&mut self, _path: &str, _settings: &Settings) -> SerialResult<Box<dyn Port>> {
        Err(SerialError::Unsupported(self.0.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings() {
        assert_eq!(Settings::baud(57600).to_string(), "57600 8N1");
        let s = Settings { baud: 9600, data_bits: 7, parity: Parity::Even, stop_bits: 2, flow: Flow::RtsCts };
        assert_eq!(s.to_string(), "9600 7E2 rts-cts");
        assert!(s.check().is_ok());
        assert!(Settings::baud(0).check().is_err());
        assert!(Settings { data_bits: 9, ..Settings::default() }.check().is_err());
        assert!(Settings { stop_bits: 0, ..Settings::default() }.check().is_err());
    }
}
