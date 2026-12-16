//! Operational discovery for CASE.
//!
//! rs-matter asks its mDNS rendezvous for `<compressed fabric id>-<node id>`
//! (`_matter._tcp`, Matter Core spec 4.3.2) whenever it needs a node's
//! address. A plugin has no multicast socket, so this loop answers those
//! requests from a lookup: the host's scoped mDNS browse in the plugin, a
//! table in tests. The answer keeps the interface scope, so a link-local
//! address stays routable.
use core::net::{IpAddr, Ipv6Addr};
use rs_matter::Matter;
use rs_matter::transport::network::MatterRemoteService;
use rs_matter::transport::network::mdns::{DottedName, MdnsRemoteService};
use rs_matter::utils::storage::String;
use runewatt_plugin_sdk::udp_ipv6::Endpoint;

/// Serve lookups forever. `lookup` gets the full instance name
/// (`<CFID>-<NODEID>._matter._tcp.local`) and returns where it is.
pub async fn serve(matter: &Matter<'_>, lookup: impl Fn(&str) -> Option<Endpoint>) -> ! {
    let responder = matter.transport().mdns_responder();
    loop {
        let service = responder.wait_resolve_request().await;
        if !matches!(service, MatterRemoteService::Operational { .. }) {
            continue;
        }
        let mut name = String::<128>::new();
        service.instance_name(&mut name);
        let Some(found) = lookup(name.as_str()) else { continue };
        let Ok(ip) = found.address.parse::<Ipv6Addr>() else { continue };
        matter.transport().try_deposit_mdns_resolve(
            &MdnsRemoteService {
                instance_name: DottedName(name.as_str()),
                port: Some(found.port),
                addrs: core::iter::once(IpAddr::V6(ip)),
                txt: core::iter::empty::<(&str, &str)>(),
                scope_id: found.scope_id,
            },
            &[],
        );
    }
}

/// The operational instance label (`<CFID>-<NODEID>`) of a full name.
pub fn instance_label(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

/// Pick the endpoint for `name` from a host mDNS browse of `_matter._tcp`.
pub fn from_browse(name: &str, services: &[runewatt_plugin_sdk::udp_ipv6::MdnsService]) -> Option<Endpoint> {
    let label = instance_label(name);
    services
        .iter()
        .filter(|s| instance_label(&s.instance_name).eq_ignore_ascii_case(label))
        .flat_map(|s| s.endpoints.iter())
        .find(|e| e.address.parse::<Ipv6Addr>().is_ok_and(|ip| ip.to_ipv4_mapped().is_none()))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::udp_ipv6::MdnsService;

    fn svc(name: &str, eps: &[(&str, u32)]) -> MdnsService {
        MdnsService {
            instance_name: name.into(),
            service_type: "_matter._tcp.local.".into(),
            hostname: "light.local.".into(),
            endpoints: eps.iter().map(|(a, s)| Endpoint { address: (*a).into(), port: 5540, scope_id: *s }).collect(),
            txt: vec![],
        }
    }

    #[test]
    fn the_browse_answer_for_the_node_keeps_its_scope() {
        let services = [
            svc("AAAA-0000000000000002", &[("fe80::9", 4)]),
            svc("2906C908D115D362-8FC7772401CD0696", &[("::ffff:10.0.0.2", 0), ("fe80::1", 7)]),
        ];
        let found = from_browse("2906C908D115D362-8FC7772401CD0696._matter._tcp.local", &services).unwrap();
        assert_eq!((found.address.as_str(), found.scope_id), ("fe80::1", 7));
        assert!(from_browse("2906C908D115D362-0000000000000009._matter._tcp.local", &services).is_none());
    }
}
