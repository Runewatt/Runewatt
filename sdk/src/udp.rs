//! `runewatt:udp@0.1.0` helpers: UDP datagrams to and from LAN devices.
//!
//! List `"runewatt:udp@0.1.0"` in the manifest `extensions`, and grant
//! `lan:udp:<target>:<port>` to send to a device (its answers come back on the same
//! socket, from any of its ports) or `lan:udp-broadcast:<port>` /
//! `lan:udp-multicast:<group>:<port>` to find devices. For 10 seconds after a broadcast
//! or multicast, every LAN device that answers becomes `{discovered}`, so
//! `lan:udp:{discovered}:<port>` then lets the plugin talk to it directly. Devices that
//! answer to a fixed port of their own choosing need a socket there:
//! [`UdpSocket::open_on`] with `lan:udp-bind:<port>`.
//!
//! ```ignore
//! let sock = UdpSocket::open()?;
//! sock.broadcast(38899, br#"{"method":"getPilot","params":{}}"#)?;
//! for d in sock.collect(Duration::from_secs(2), 1024) {
//!     log::info(&format!("{} answered", d.address));
//! }
//! ```

use crate::Result;
use crate::bindings::runewatt::udp0_1_0::{types::Error as UdpError, udp};
use crate::error::{Error, HostError};
use std::time::{Duration, Instant};

pub use crate::bindings::runewatt::udp0_1_0::udp::Datagram;

/// The extension name for the manifest's `extensions`.
pub const EXTENSION: &str = "runewatt:udp@0.1.0";

/// The UDP extension has its own (identical) error type; fold it into the core one.
impl From<UdpError> for Error {
    fn from(e: UdpError) -> Self {
        Error::Host(match e {
            UdpError::Denied(s) => HostError::Denied(s),
            UdpError::NotFound(s) => HostError::NotFound(s),
            UdpError::Invalid(s) => HostError::Invalid(s),
            UdpError::Conflict(s) => HostError::Conflict(s),
            UdpError::LimitExceeded(s) => HostError::LimitExceeded(s),
            UdpError::Unavailable(s) => HostError::Unavailable(s),
            UdpError::Timeout(s) => HostError::Timeout(s),
            UdpError::Unsupported(s) => HostError::Unsupported(s),
            UdpError::Internal(s) => HostError::Internal(s),
        })
    }
}

/// A UDP socket the host bound on the LAN. Closed on drop.
pub struct UdpSocket(udp::Socket);

impl UdpSocket {
    /// Needs at least one `lan:udp`, `lan:udp-broadcast` or `lan:udp-multicast` grant.
    pub fn open() -> Result<Self> {
        Ok(Self(udp::open()?))
    }
    /// A socket on local `port`, for devices that always answer to it. Needs
    /// `lan:udp-bind:<port>`; a conflict error if the port is taken.
    pub fn open_on(port: u16) -> Result<Self> {
        Ok(Self(udp::open_on(port)?))
    }
    /// The local port it's bound to.
    pub fn local_port(&self) -> u16 {
        self.0.local_port()
    }
    /// Needs `lan:udp:<target>:<port>`. At most 1472 bytes.
    pub fn send_to(&self, host: &str, port: u16, data: &[u8]) -> Result<()> {
        Ok(self.0.send_to(host, port, data)?)
    }
    /// Needs `lan:udp-broadcast:<port>`. At most 1472 bytes, 6 a minute.
    pub fn broadcast(&self, port: u16, data: &[u8]) -> Result<()> {
        Ok(self.0.broadcast(port, data)?)
    }
    /// Needs `lan:udp-multicast:<group>:<port>`. Local segment only; shares the broadcasts'
    /// 6 a minute.
    pub fn multicast(&self, group: &str, port: u16, data: &[u8]) -> Result<()> {
        Ok(self.0.multicast(group, port, data)?)
    }
    /// The next datagram within `timeout` (zero: only one already waiting), cut to `max` bytes.
    pub fn receive(&self, max: u32, timeout: Duration) -> Result<Option<Datagram>> {
        Ok(self.0.receive(max, timeout.as_millis() as u32)?)
    }
    /// Every datagram that arrives within `window` (after a broadcast, say), and any still
    /// waiting when it ends. Stops at the first error.
    pub fn collect(&self, window: Duration, max: u32) -> Vec<Datagram> {
        let end = Instant::now() + window;
        let mut out = vec![];
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.receive(max, left) {
                Ok(Some(d)) => out.push(d),
                _ => return out,
            }
        }
    }
    /// Send to `host`:`port` and wait up to `timeout` for its answer, skipping datagrams from
    /// anyone else.
    pub fn request(&self, host: &str, port: u16, data: &[u8], max: u32, timeout: Duration) -> Result<Option<Datagram>> {
        self.send_to(host, port, data)?;
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.receive(max, left)? {
                Some(d) if d.port == port && (d.address == host || !is_ip(host)) => return Ok(Some(d)),
                Some(_) => continue,
                None => return Ok(None),
            }
        }
    }
}

fn is_ip(s: &str) -> bool {
    s.parse::<std::net::IpAddr>().is_ok()
}
