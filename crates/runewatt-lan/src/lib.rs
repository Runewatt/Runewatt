//! Host side of the `runewatt:lan@0.1.0` extension (see `wit/lan/v0.1.0`) and of
//! `runewatt:udp@0.1.0` (`wit/udp/v0.1.0`), which shares its rules, limits and audit.
//!
//! Everything a host needs to serve a plugin's LAN imports, independent of
//! wasmtime: the capability gate and LAN safety rules ([`policy`]), TLS
//! pinning, the per-plugin keystore, and the network backends — [`LiveNet`]
//! for real sockets and [`FakeNet`] (device simulators) for tests.
//!
//! A host keeps one [`LanSession`] per plugin instance and forwards each WIT
//! call to the method of the same name. The session is synchronous; async
//! hosts call it from a blocking thread.

pub mod agent;
pub mod consoles;
pub mod fake;
pub mod keystore;
pub mod live;
pub mod net;
pub mod oui;
pub mod policy;
pub mod session;
pub mod sysnet;
pub mod types;

pub use agent::{Agent, AgentAddr, AgentNet, Ceiling};
pub use fake::{
    Bridged, ClientEnd, ConnInfo, FakeHttp, FakeNet, FakeTcpSession, FakeUdp, FakeUdp6, Inbound, Req, Resp, parse_query,
};
pub use keystore::{KeyEntry, Keystore};
pub use live::LiveNet;
pub use net::{
    Acceptor, Datagrams, Identity, Network, PinCheck, Received, ScopedDatagrams, ScopedReceived, Stream, parse_mac,
    sha256_hex, url_host,
};
pub use session::serial::{ReservedPorts, ReservedSerialPorts, SerialClaims, SerialHost};
pub use session::{Clock, LanConfig, LanSession, LanState, LocalService, LocalServices};
pub use types::*;

pub use runewatt_ble;
pub use runewatt_pkg::ble::EXTENSION as BLE_EXTENSION;
/// The extension name plugins list in their manifest `extensions`.
pub use runewatt_pkg::lan::EXTENSION;
/// The UDP extension's name (wit/udp/v0.1.0), served by the same session.
pub use runewatt_pkg::lan::UDP_EXTENSION;
pub use runewatt_pkg::serial::EXTENSION as SERIAL_EXTENSION;
pub use runewatt_serial;
