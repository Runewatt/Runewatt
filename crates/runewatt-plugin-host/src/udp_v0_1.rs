//! Bindings for the `runewatt:udp@0.1.0` extension (`wit/udp/v0.1.0`, world `imports`).
//!
//! Like `runewatt:lan`, it is self-contained and linked once for every core contract version.
//! Calls go to the plugin's LAN session, which holds its grants, limits and audit log for both
//! extensions.

use crate::bridge as b;
use crate::runtime::PluginState;
use wasmtime::component::Resource;

/// Guest handle for a `runewatt:udp/udp.socket` (a session socket id).
pub struct UdpSocket(pub(crate) u32);

wasmtime::component::bindgen!({
    path: ["../../wit/udp/v0.1.0"],
    world: "runewatt:udp/imports",
    imports: { default: async },
    with: {
        "runewatt:udp/udp.socket": UdpSocket,
    },
});

pub(crate) use self::Imports as World;
use self::runewatt::udp as u;

impl From<b::BridgeError> for u::types::Error {
    fn from(e: b::BridgeError) -> Self {
        use u::types::Error as E;
        match e {
            b::BridgeError::Denied(m) => E::Denied(m),
            b::BridgeError::NotFound(m) => E::NotFound(m),
            b::BridgeError::Invalid(m) => E::Invalid(m),
            b::BridgeError::Conflict(m) => E::Conflict(m),
            b::BridgeError::LimitExceeded(m) => E::LimitExceeded(m),
            b::BridgeError::Unavailable(m) => E::Unavailable(m),
            b::BridgeError::Timeout(m) => E::Timeout(m),
            b::BridgeError::Unsupported(m) => E::Unsupported(m),
            b::BridgeError::Internal(m) => E::Internal(m),
        }
    }
}

impl u::types::Host for PluginState {}

fn table_err(e: wasmtime::component::ResourceTableError) -> u::types::Error {
    u::types::Error::Internal(format!("resource table: {e}"))
}

impl u::udp::Host for PluginState {
    async fn open(&mut self) -> Result<Resource<UdpSocket>, u::types::Error> {
        let h = self.lan(runewatt_lan::LanSession::udp_open).await?;
        self.table.push(UdpSocket(h)).map_err(table_err)
    }

    async fn open_on(&mut self, port: u16) -> Result<Resource<UdpSocket>, u::types::Error> {
        let h = self.lan(move |s| s.udp_open_on(port)).await?;
        self.table.push(UdpSocket(h)).map_err(table_err)
    }
}

impl u::udp::HostSocket for PluginState {
    async fn local_port(&mut self, sock: Resource<UdpSocket>) -> u16 {
        let Ok(h) = self.table.get(&sock).map(|s| s.0) else { return 0 };
        self.lan(move |s| Ok(s.udp_local_port(h))).await.unwrap_or(0)
    }

    async fn send_to(
        &mut self,
        sock: Resource<UdpSocket>,
        host: String,
        port: u16,
        data: Vec<u8>,
    ) -> Result<(), u::types::Error> {
        let h = self.table.get(&sock).map_err(table_err)?.0;
        Ok(self.lan(move |s| s.udp_send_to(h, &host, port, &data)).await?)
    }

    async fn broadcast(&mut self, sock: Resource<UdpSocket>, port: u16, data: Vec<u8>) -> Result<(), u::types::Error> {
        let h = self.table.get(&sock).map_err(table_err)?.0;
        Ok(self.lan(move |s| s.udp_broadcast(h, port, &data)).await?)
    }

    async fn multicast(
        &mut self,
        sock: Resource<UdpSocket>,
        group: String,
        port: u16,
        data: Vec<u8>,
    ) -> Result<(), u::types::Error> {
        let h = self.table.get(&sock).map_err(table_err)?.0;
        Ok(self.lan(move |s| s.udp_multicast(h, &group, port, &data)).await?)
    }

    async fn receive(
        &mut self,
        sock: Resource<UdpSocket>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Option<u::udp::Datagram>, u::types::Error> {
        let h = self.table.get(&sock).map_err(table_err)?.0;
        let got = self.lan(move |s| s.udp_receive(h, max, timeout_ms)).await?;
        Ok(got.map(|d| u::udp::Datagram { address: d.address, port: d.port, data: d.data }))
    }

    async fn drop(&mut self, sock: Resource<UdpSocket>) -> wasmtime::Result<()> {
        let h = self.table.delete(sock)?.0;
        let _ = self
            .lan(move |s| {
                s.udp_close(h);
                Ok(())
            })
            .await;
        Ok(())
    }
}
