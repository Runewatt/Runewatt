//! Test-only component. Every operation passes through the public SDK/WIT.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::task::Task;
use runewatt_plugin_sdk::{udp, udp_discovery, udp_ipv6};
use std::cell::Cell;
use std::rc::Rc;

struct Probe {
    sockets: Vec<Option<udp_ipv6::UdpSocket>>,
    ipv4: Vec<udp::UdpSocket>,
    receivers: Vec<udp_discovery::MulticastReceiver>,
    serving: Option<Serving>,
}

/// An async echo loop over an [`udp_ipv6::Inbox`], driven by the "drive" timer.
struct Serving {
    inbox: Rc<udp_ipv6::Inbox>,
    task: Task<()>,
    echoed: Rc<Cell<u32>>,
    errors: Rc<Cell<u32>>,
}

impl Serving {
    fn start(socket: udp_ipv6::UdpSocket, limits: udp_ipv6::Limits) -> Self {
        let inbox = Rc::new(udp_ipv6::Inbox::new(socket, limits));
        let (echoed, errors) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (ib, ec, er) = (inbox.clone(), echoed.clone(), errors.clone());
        let task = Task::new(async move {
            let mut buf = [0u8; 1583];
            loop {
                ib.wait_available().await;
                let sent = match ib.recv_from(&mut buf).await {
                    Ok((n, from)) => ib.socket().send_to(&from, &[b"ack:", &buf[..n]].concat()),
                    Err(e) => Err(e),
                };
                let counter = if sent.is_ok() { &ec } else { &er };
                counter.set(counter.get() + 1);
            }
        });
        Self { inbox, task, echoed, errors }
    }
}

impl Plugin for Probe {
    fn init(_: Config) -> Result<Self> {
        for name in ["open", "send", "receive", "port", "drop", "ipv4", "receiver", "browse", "serve", "served"] {
            services::ServiceDef::new("udp_ipv6_probe", name)
                .response(services::ResponseSupport::Optional)
                .register()?;
        }
        Ok(Self { sockets: vec![], ipv4: vec![], receivers: vec![], serving: None })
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
                "serve" => {
                    let id = c.f64("id").unwrap_or(0.0) as usize;
                    let socket = self.sockets.get_mut(id).and_then(Option::take);
                    let socket = socket.ok_or_else(|| Error::invalid("missing socket"))?;
                    let limits = udp_ipv6::Limits {
                        packets: c.f64("packets").unwrap_or(16.0) as usize,
                        per_pump: c.f64("per_pump").unwrap_or(8.0) as usize,
                        ..Default::default()
                    };
                    self.serving = Some(Serving::start(socket, limits));
                    timers::every("drive", Duration::from_millis(100))?;
                    Ok(json!({}))
                }
                "served" => {
                    let s = self.serving.as_ref().ok_or_else(|| Error::invalid("not serving"))?;
                    Ok(json!({"echoed":s.echoed.get(),"errors":s.errors.get(),"queued":s.inbox.len()}))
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
    fn on_timer(&mut self, _: &str) -> Result<()> {
        if let Some(s) = &mut self.serving {
            s.inbox.pump()?;
            s.task.run(16);
        }
        Ok(())
    }
}
export_plugin!(Probe);
