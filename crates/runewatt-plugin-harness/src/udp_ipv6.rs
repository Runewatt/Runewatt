//! Synchronous IPv6 UDP adapter using the production LAN session policy.
use crate::bindings::runewatt::udp0_3_0::{ipv6, types};
use crate::host::HostState;
use wasmtime::component::Resource;

pub struct UdpSocket(pub u32);

fn error(e: crate::bindings::runewatt::lan::types::Error) -> types::Error {
    use crate::bindings::runewatt::lan::types::Error as E;
    match e {
        E::Denied(m) => types::Error::Denied(m),
        E::NotFound(m) => types::Error::NotFound(m),
        E::Invalid(m) => types::Error::Invalid(m),
        E::Conflict(m) => types::Error::Conflict(m),
        E::LimitExceeded(m) => types::Error::LimitExceeded(m),
        E::Unavailable(m) => types::Error::Unavailable(m),
        E::Timeout(m) => types::Error::Timeout(m),
        E::Unsupported(m) => types::Error::Unsupported(m),
        E::Internal(m) => types::Error::Internal(m),
    }
}
fn table(e: impl std::fmt::Display) -> types::Error {
    types::Error::NotFound(e.to_string())
}
impl types::Host for HostState {}
impl ipv6::Host for HostState {
    fn open(&mut self, port: u16) -> Result<Resource<UdpSocket>, types::Error> {
        let h = self.lan(|s| s.udp6_open(port)).map_err(error)?;
        match self.table.push(UdpSocket(h)) {
            Ok(r) => Ok(r),
            Err(e) => {
                self.lan.udp6_close(h);
                Err(table(e))
            }
        }
    }
    fn browse_mdns(&mut self, service_type: String, timeout_ms: u32) -> Result<Vec<ipv6::MdnsService>, types::Error> {
        let found = self.lan(|s| s.browse_mdns_ipv6(&service_type, timeout_ms)).map_err(error)?;
        Ok(found
            .into_iter()
            .map(|s| ipv6::MdnsService {
                instance_name: s.instance_name,
                service_type: s.service_type,
                hostname: s.hostname,
                endpoints: s
                    .endpoints
                    .into_iter()
                    .map(|e| ipv6::Endpoint { address: e.address, port: e.port, scope_id: e.scope_id })
                    .collect(),
                txt: s.txt,
            })
            .collect())
    }
}
impl ipv6::HostSocket for HostState {
    fn local_port(&mut self, r: Resource<UdpSocket>) -> Result<u16, types::Error> {
        let h = self.table.get(&r).map_err(table)?.0;
        self.lan(|s| s.udp6_local_port(h)).map_err(error)
    }
    fn send_to(
        &mut self,
        r: Resource<UdpSocket>,
        destination: ipv6::Endpoint,
        data: Vec<u8>,
    ) -> Result<(), types::Error> {
        let h = self.table.get(&r).map_err(table)?.0;
        let destination = runewatt_lan::Udp6Endpoint {
            address: destination.address,
            port: destination.port,
            scope_id: destination.scope_id,
        };
        self.lan(|s| s.udp6_send_to(h, destination, &data)).map_err(error)
    }
    fn receive(
        &mut self,
        r: Resource<UdpSocket>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Option<ipv6::Datagram>, types::Error> {
        let h = self.table.get(&r).map_err(table)?.0;
        self.lan(|s| s.udp6_receive(h, max, timeout_ms)).map_err(error).map(|d| {
            d.map(|d| ipv6::Datagram {
                source: ipv6::Endpoint { address: d.source.address, port: d.source.port, scope_id: d.source.scope_id },
                data: d.data,
            })
        })
    }
    fn drop(&mut self, r: Resource<UdpSocket>) -> wasmtime::Result<()> {
        let h = self.table.delete(r)?.0;
        self.lan.udp6_close(h);
        Ok(())
    }
}
