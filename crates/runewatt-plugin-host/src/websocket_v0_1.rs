//! Optional outbound WebSockets (`runewatt:websocket@0.1.0`), independent of the core WIT ABI.
//! The store side only translates; the checks and the sockets are the server side's
//! ([`crate::websocket`]).
use crate::bridge::{WsEvent, WsMessage};
use crate::host_call::HostCall;
use crate::runtime::PluginState;
use wasmtime::component::Resource;

/// A plugin's socket: the server side's handle and the subprotocol the server chose.
pub struct Socket {
    pub(crate) id: u64,
    pub(crate) protocol: Option<String>,
}

wasmtime::component::bindgen!({
    path: ["../../wit/websocket/v0.1.0"],
    world: "runewatt:websocket/imports",
    imports: { default: async },
    with: { "runewatt:websocket/websocket.socket": Socket },
});
pub(crate) use self::Imports as World;
use self::runewatt::websocket::websocket as w;

fn to_wire(message: w::Message) -> WsMessage {
    match message {
        w::Message::Text(t) => WsMessage::Text(t),
        w::Message::Binary(b) => WsMessage::Binary(b),
    }
}

fn from_wire(event: WsEvent) -> w::Event {
    match event {
        WsEvent::Message(WsMessage::Text(t)) => w::Event::Message(w::Message::Text(t)),
        WsEvent::Message(WsMessage::Binary(b)) => w::Event::Message(w::Message::Binary(b)),
        WsEvent::Closed { code, reason } => w::Event::Closed(w::CloseInfo { code, reason }),
    }
}

impl w::Host for PluginState {}
impl w::HostSocket for PluginState {
    async fn connect(&mut self, url: String, options: w::ConnectOptions) -> Result<Resource<Socket>, String> {
        let call = HostCall::WebSocketOpen {
            url,
            headers: options.headers,
            protocols: options.protocols,
            timeout_ms: options.timeout_ms,
        };
        let opened = self.link.call(call).await.into_websocket().map_err(|e| e.to_string())?;
        match self.table.push(Socket { id: opened.id, protocol: opened.protocol }) {
            Ok(resource) => Ok(resource),
            Err(_) => {
                let _ = self.link.call(HostCall::WebSocketClose { id: opened.id, close: None }).await;
                Err("WebSocket resource limit exceeded".into())
            }
        }
    }
    async fn protocol(&mut self, socket: Resource<Socket>) -> Option<String> {
        self.table.get(&socket).ok().and_then(|s| s.protocol.clone())
    }
    async fn send(&mut self, socket: Resource<Socket>, message: w::Message) -> Result<(), String> {
        let id = self.table.get(&socket).map_err(|_| "WebSocket is closed")?.id;
        self.link
            .call(HostCall::WebSocketSend { id, message: to_wire(message) })
            .await
            .into_unit()
            .map_err(|e| e.to_string())
    }
    async fn receive(&mut self, socket: Resource<Socket>, timeout_ms: u32) -> Result<Option<w::Event>, String> {
        let id = self.table.get(&socket).map_err(|_| "WebSocket is closed")?.id;
        self.link
            .call(HostCall::WebSocketReceive { id, timeout_ms })
            .await
            .into_websocket_event()
            .map(|e| e.map(from_wire))
            .map_err(|e| e.to_string())
    }
    async fn close(&mut self, socket: Resource<Socket>, code: u16, reason: String) {
        if let Ok(id) = self.table.get(&socket).map(|s| s.id) {
            let _ = self.link.call(HostCall::WebSocketClose { id, close: Some((code, reason)) }).await;
        }
    }
    async fn drop(&mut self, socket: Resource<Socket>) -> wasmtime::Result<()> {
        let id = self.table.delete(socket)?.id;
        let _ = self.link.call(HostCall::WebSocketClose { id, close: None }).await;
        Ok(())
    }
}
