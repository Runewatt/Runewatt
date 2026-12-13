//! Scoped IPv6 unicast, with instance ownership enforced across direct and worker links.
use crate::{bridge as b, lan_ops::LanOp, runtime::PluginState};
use wasmtime::component::Resource;
pub struct Udp6Socket(pub(crate) u32);
wasmtime::component::bindgen!({
    path:["../../wit/udp/v0.3.0"], world:"runewatt:udp/imports", imports:{default:async},
    with:{"runewatt:udp/ipv6.socket":Udp6Socket},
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
impl u::ipv6::Host for PluginState {
    async fn open(&mut self, port: u16) -> Result<Resource<Udp6Socket>, u::types::Error> {
        let h = self.link.lan_op(LanOp::Udp6Open { port }).await?.into_handle()?;
        match self.table.push(Udp6Socket(h)) {
            Ok(resource) => Ok(resource),
            Err(error) => {
                let _ = self.link.lan_op(LanOp::Udp6Close { socket: h }).await;
                Err(table_err(error))
            }
        }
    }
    async fn browse_mdns(
        &mut self,
        service_type: String,
        timeout_ms: u32,
    ) -> Result<Vec<u::ipv6::MdnsService>, u::types::Error> {
        let found = self.link.lan_op(LanOp::BrowseMdnsIpv6 { service_type, timeout_ms }).await?.into_mdns6()?;
        Ok(found
            .into_iter()
            .map(|s| u::ipv6::MdnsService {
                instance_name: s.instance_name,
                service_type: s.service_type,
                hostname: s.hostname,
                endpoints: s
                    .endpoints
                    .into_iter()
                    .map(|e| u::ipv6::Endpoint { address: e.address, port: e.port, scope_id: e.scope_id })
                    .collect(),
                txt: s.txt,
            })
            .collect())
    }
}
impl u::ipv6::HostSocket for PluginState {
    async fn local_port(&mut self, sock: Resource<Udp6Socket>) -> Result<u16, u::types::Error> {
        let socket = self.table.get(&sock).map_err(table_err)?.0;
        Ok(self.link.lan_op(LanOp::Udp6LocalPort { socket }).await?.into_port()?)
    }
    async fn send_to(
        &mut self,
        sock: Resource<Udp6Socket>,
        destination: u::ipv6::Endpoint,
        data: Vec<u8>,
    ) -> Result<(), u::types::Error> {
        let socket = self.table.get(&sock).map_err(table_err)?.0;
        let destination = runewatt_lan::Udp6Endpoint {
            address: destination.address,
            port: destination.port,
            scope_id: destination.scope_id,
        };
        Ok(self.link.lan_op(LanOp::Udp6SendTo { socket, destination, data }).await?.into_unit()?)
    }
    async fn receive(
        &mut self,
        sock: Resource<Udp6Socket>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Option<u::ipv6::Datagram>, u::types::Error> {
        let socket = self.table.get(&sock).map_err(table_err)?.0;
        let got = self.link.lan_op(LanOp::Udp6Receive { socket, max, timeout_ms }).await?.into_udp6_datagram()?;
        Ok(got.map(|d| u::ipv6::Datagram {
            source: u::ipv6::Endpoint { address: d.source.address, port: d.source.port, scope_id: d.source.scope_id },
            data: d.data,
        }))
    }
    async fn drop(&mut self, sock: Resource<Udp6Socket>) -> wasmtime::Result<()> {
        let socket = self.table.delete(sock)?.0;
        let _ = self.link.lan_op(LanOp::Udp6Close { socket }).await;
        Ok(())
    }
}
