//! Test-only component. Every operation passes through the public SDK/WIT.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::websocket::{Event, HostWebSocket, Message, Options};

struct Probe {
    sockets: Vec<Option<HostWebSocket>>,
}

fn event_json(event: Event) -> Value {
    match event {
        Event::Message(Message::Text(t)) => json!({"text": t}),
        Event::Message(Message::Binary(b)) => json!({"binary": b}),
        Event::Closed(c) => json!({"closed": c.code, "reason": c.reason}),
    }
}

impl Plugin for Probe {
    fn init(_: Config) -> Result<Self> {
        for name in ["connect", "send", "receive", "drain", "close", "drop"] {
            services::ServiceDef::new("websocket_probe", name)
                .response(services::ResponseSupport::Optional)
                .register()?;
        }
        Ok(Self { sockets: vec![] })
    }
    fn on_service_call(&mut self, c: ServiceCall) -> Result<Option<Value>> {
        let result = (|| -> Result<Value> {
            if c.service == "connect" {
                let strings = |key: &str| -> Vec<String> {
                    c.data
                        .get(key)
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                        .unwrap_or_default()
                };
                let headers = c
                    .data
                    .get("headers")
                    .and_then(Value::as_object)
                    .map(|h| h.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
                    .unwrap_or_default();
                let options = Options {
                    headers,
                    protocols: strings("protocols"),
                    timeout: c.f64("timeout").map(|ms| Duration::from_millis(ms as u64)),
                };
                let socket = HostWebSocket::connect(c.str("url").unwrap_or(""), &options)?;
                let protocol = socket.protocol();
                self.sockets.push(Some(socket));
                return Ok(json!({"id": self.sockets.len() - 1, "protocol": protocol}));
            }
            let id = c.f64("id").unwrap_or(0.0) as usize;
            let slot = self.sockets.get_mut(id).ok_or_else(|| Error::invalid("missing socket"))?;
            match c.service.as_str() {
                "drop" => {
                    slot.take();
                    return Ok(json!({}));
                }
                "close" => {
                    let socket = slot.take().ok_or_else(|| Error::invalid("missing socket"))?;
                    socket.close(c.f64("code").unwrap_or(1000.0) as u16, c.str("reason").unwrap_or(""));
                    return Ok(json!({}));
                }
                _ => {}
            }
            let socket = slot.as_ref().ok_or_else(|| Error::invalid("missing socket"))?;
            match c.service.as_str() {
                "send" => {
                    if let Some(text) = c.str("text") {
                        socket.send_text(text)?;
                    } else {
                        let size = c.f64("size").unwrap_or(1.0) as usize;
                        socket.send_binary(&vec![0xa5; size])?;
                    }
                    Ok(json!({}))
                }
                "receive" => {
                    let timeout = Duration::from_millis(c.f64("timeout").unwrap_or(0.0) as u64);
                    let event = socket.receive(timeout)?;
                    Ok(json!({"event": event.map(event_json)}))
                }
                "drain" => Ok(json!(socket.drain(64)?.into_iter().map(event_json).collect::<Vec<_>>())),
                _ => Err(Error::invalid("unknown operation")),
            }
        })();
        Ok(Some(match result {
            Ok(value) => json!({"ok":true,"value":value}),
            Err(e) => json!({"ok":false,"error":e.to_string()}),
        }))
    }
}
export_plugin!(Probe);
