//! Fixed-group multicast replies (`runewatt:udp@0.2.0`) alongside the base UDP extension.
use crate::Result;
pub use crate::bindings::runewatt::udp0_2_0::discovery::Datagram;
use crate::bindings::runewatt::udp0_2_0::{discovery, types::Error as UdpError};
use crate::error::{Error, HostError};
use std::time::Duration;
pub const EXTENSION: &str = "runewatt:udp@0.2.0";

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
/// A fixed-group receiver, closed on drop. It admits replies only after a matching
/// multicast probe through [`crate::udp::UdpSocket`], for the host's discovery window.
pub struct MulticastReceiver(discovery::Receiver);
impl MulticastReceiver {
    pub fn open(group: &str, port: u16) -> Result<Self> {
        Ok(Self(discovery::open_multicast(group, port)?))
    }
    pub fn receive(&self, max: u32, timeout: Duration) -> Result<Option<Datagram>> {
        Ok(self.0.receive(max, timeout.as_millis().min(u32::MAX as u128) as u32)?)
    }
}
/// A local address supplied by the LAN backend; unavailable when it has no IPv4 route information.
pub fn local_address() -> Result<String> {
    Ok(discovery::local_address()?)
}
