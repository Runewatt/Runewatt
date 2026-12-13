//! Scoped IPv6 unicast (`runewatt:udp@0.3.0`), using the existing UDP grants.
//!
//! Declare both `runewatt:udp@0.1.0` and `runewatt:udp@0.3.0`. Link-local
//! configuration identities include the backend's numeric scope, for example
//! `[fe80::1234%12]:5540`. The endpoint separates that scope from the address.
//! [`browse_mdns`] runs mDNS on the host and keeps each answer's scope; it needs
//! `lan:discover:mdns:<type>`, so also declare `runewatt:lan@0.1.0`. There is
//! no multicast or raw mDNS access, and no raw WASI sockets. [`Inbox`] queues
//! received datagrams for async protocol stacks run by a [`Task`](crate::task::Task).
use crate::Result;
use crate::bindings::runewatt::udp0_3_0::{ipv6, types::Error as UdpError};
use crate::error::{Error, HostError};
use std::time::Duration;

mod inbox;
pub use inbox::{Inbox, Limits, MAX_DATAGRAM, Receive};

pub use ipv6::{Datagram, Endpoint, MdnsService};
pub const EXTENSION: &str = "runewatt:udp@0.3.0";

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

/// An instance-owned IPv6-only socket, closed on drop.
pub struct UdpSocket(ipv6::Socket);

impl UdpSocket {
    /// Zero selects an ephemeral port. Fixed ports need an explicit bind grant.
    pub fn open(port: u16) -> Result<Self> {
        Ok(Self(ipv6::open(port)?))
    }
    pub fn local_port(&self) -> Result<u16> {
        Ok(self.0.local_port()?)
    }
    /// Sends at most 1232 bytes to a currently authorized scoped destination.
    pub fn send_to(&self, destination: &Endpoint, data: &[u8]) -> Result<()> {
        Ok(self.0.send_to(destination, data)?)
    }
    /// Receives one whole datagram. `max` is 1..2048 and `timeout` is at most
    /// 100 ms; zero polls the queue. Oversized packets are never truncated.
    pub fn receive(&self, max: u32, timeout: Duration) -> Result<Option<Datagram>> {
        if timeout > Duration::from_millis(100) {
            return Err(Error::invalid("IPv6 UDP receive timeout must not exceed 100 ms"));
        }
        Ok(self.0.receive(max, timeout.as_millis() as u32)?)
    }
}

/// Browse one mDNS service type (e.g. `_matterc._udp.local.`) for up to `timeout`.
/// Answered endpoints become `{discovered}` for [`UdpSocket::send_to`] with exactly
/// their scope and port; nothing else gains access from them.
pub fn browse_mdns(service_type: &str, timeout: Duration) -> Result<Vec<MdnsService>> {
    Ok(ipv6::browse_mdns(service_type, timeout.as_millis().min(u32::MAX as u128) as u32)?)
}
