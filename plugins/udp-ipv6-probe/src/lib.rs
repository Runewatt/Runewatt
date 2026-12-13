//! Test-only component. Every operation passes through the public SDK/WIT.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::{udp, udp_discovery, udp_ipv6};

struct Probe {
    sockets: Vec<Option<udp_ipv6::UdpSocket>>,
    ipv4: Vec<udp::UdpSocket>,
    receivers: Vec<udp_discovery::MulticastReceiver>,
}

impl Plugin for Probe {
    fn init(_: Config) -> Result<Self> {
        for name in ["open", "send", "receive", "port", "drop", "ipv4", "receiver", "browse"] {
            services::ServiceDef::new("udp_ipv6_probe", name)
                .response(services::ResponseSupport::Optional)
                .register()?;
        }
        Ok(Self { sockets: vec![], ipv4: vec![], receivers: vec![] })
    }
    fn on_service_call(&mut self, c: ServiceCall) -> Result<Option<Value>> {
        let result = (|| -> Result<Value> {
            match c.service.as_str() {
                "open" => {
                    let socket = udp_ipv6::UdpSocket::open(c.f64("port").unwrap_or(0.0) as u16)?;
                    let port = socket.local_port()?;
                    let id = self.sockets.len();
                    self.sockets.push(Some(socket));
                    Ok(json!({"id":id,"port":port}))
                }
                "ipv4" => {
                    self.ipv4.push(udp::UdpSocket::open()?);
                    Ok(json!({}))
                }
                "receiver" => {
                    self.receivers.push(udp_discovery::MulticastReceiver::open("239.255.255.250", 20000)?);
                    Ok(json!({}))
                }
                "browse" => {
                    let found = udp_ipv6::browse_mdns(
                        c.str("type").unwrap_or("_matterc._udp.local."),
                        Duration::from_millis(c.f64("timeout").unwrap_or(100.0) as u64),
                    )?;
                    Ok(json!(found.iter().map(|s| json!({
                        "instance": s.instance_name,
                        "endpoints": s.endpoints.iter().map(|e| json!({"address":e.address,"port":e.port,"scope":e.scope_id})).collect::<Vec<_>>(),
                        "txt": s.txt,
                    })).collect::<Vec<_>>()))
                }
                "drop" => {
                    let id = c.f64("id").unwrap_or(0.0) as usize;
                    self.sockets.get_mut(id).ok_or_else(|| Error::invalid("missing socket"))?.take();
                    Ok(json!({}))
                }
                _ => {
                    let id = c.f64("id").unwrap_or(0.0) as usize;
                    let socket = self
                        .sockets
                        .get(id)
                        .and_then(Option::as_ref)
                        .ok_or_else(|| Error::invalid("missing socket"))?;
                    match c.service.as_str() {
                        "port" => Ok(json!({"port": socket.local_port()?})),
                        "send" => {
                            let endpoint = udp_ipv6::Endpoint {
                                address: c.str("address").unwrap_or("fe80::1234").into(),
                                port: c.f64("port").unwrap_or(5540.0) as u16,
                                scope_id: c.f64("scope").unwrap_or(12.0) as u32,
                            };
                            let data = vec![0xa5; c.f64("size").unwrap_or(1.0) as usize];
                            socket.send_to(&endpoint, &data)?;
                            Ok(json!({}))
                        }
                        "receive" => {
                            let got = socket.receive(
                                c.f64("max").unwrap_or(2048.0) as u32,
                                Duration::from_millis(c.f64("timeout").unwrap_or(0.0) as u64),
                            )?;
                            Ok(
                                json!({"datagram": got.map(|d| json!({"address":d.source.address,"port":d.source.port,"scope":d.source.scope_id,"data":d.data}))}),
                            )
                        }
                        _ => Err(Error::invalid("unknown operation")),
                    }
                }
            }
        })();
        Ok(Some(match result {
            Ok(value) => json!({"ok":true,"value":value}),
            Err(e) => json!({"ok":false,"error":e.to_string()}),
        }))
    }
}
export_plugin!(Probe);
