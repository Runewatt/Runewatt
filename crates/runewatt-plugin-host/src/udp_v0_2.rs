//! Additive fixed-group UDP discovery receivers, sharing the base LAN session.
use crate::{bridge as b, lan_ops::LanOp, runtime::PluginState};
use wasmtime::component::Resource;
pub struct UdpReceiver(pub(crate) u32);
wasmtime::component::bindgen!({
    path:["../../wit/udp/v0.2.0"], world:"runewatt:udp/imports", imports:{default:async},
    with:{"runewatt:udp/discovery.receiver":UdpReceiver},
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
impl u::discovery::Host for PluginState {
    async fn open_multicast(&mut self, group: String, port: u16) -> Result<Resource<UdpReceiver>, u::types::Error> {
        let h = self.link.lan_op(LanOp::UdpOpenMulticast { group, port }).await?.into_handle()?;
        self.table.push(UdpReceiver(h)).map_err(table_err)
    }
    async fn local_address(&mut self) -> Result<String, u::types::Error> {
        Ok(self.link.lan_op(LanOp::UdpLocalAddress).await?.into_text()?)
    }
}
impl u::discovery::HostReceiver for PluginState {
    async fn receive(
        &mut self,
        sock: Resource<UdpReceiver>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Option<u::discovery::Datagram>, u::types::Error> {
        let h = self.table.get(&sock).map_err(table_err)?.0;
        let got = self.link.lan_op(LanOp::UdpReceive { socket: h, max, timeout_ms }).await?.into_datagram()?;
        Ok(got.map(|d| u::discovery::Datagram { address: d.address, port: d.port, data: d.data }))
    }
    async fn drop(&mut self, sock: Resource<UdpReceiver>) -> wasmtime::Result<()> {
        let h = self.table.delete(sock)?.0;
        let _ = self.link.lan_op(LanOp::UdpClose { socket: h }).await;
        Ok(())
    }
}
