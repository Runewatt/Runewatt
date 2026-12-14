//! Outbound internet WebSockets through the host (`runewatt:websocket@0.1.0`), under the
//! existing `network:http` permission: `wss://` to a host in `network.allow`, with the same
//! address checks and TLS verification as [`crate::http`]. Declare
//! `"extensions": ["runewatt:websocket@0.1.0"]` in the manifest.
//!
//! The host answers pings and buffers what arrives; read it from a timer with
//! [`HostWebSocket::receive`] or [`HostWebSocket::drain`]. A plugin that stops reading has its
//! socket closed (code 1008) rather than piling up messages. Dropping the socket closes it, and
//! the host closes every socket when the plugin stops or is reconfigured.
//!
//! For WebSockets to LAN devices over `runewatt:lan`, see [`crate::ws`].
//!
//! ```ignore
//! let ws = HostWebSocket::connect(
//!     "wss://push.example.com/events",
//!     &Options { protocols: vec!["mqtt".into()], ..Options::default() },
//! )?;
//! ws.send_binary(&connect_packet)?;
//! for event in ws.drain(32)? {
//!     match event {
//!         Event::Message(Message::Binary(data)) => handle(&data),
//!         Event::Message(Message::Text(text)) => handle(text.as_bytes()),
//!         Event::Closed(info) => reconnect_later(info.code),
//!     }
//! }
//! ```
use crate::bindings::runewatt::websocket::websocket as host;
use crate::{Error, Result};
pub use host::{CloseInfo, Event, Message};
use std::time::Duration;

/// Connect options. `timeout` bounds connecting, TLS and the upgrade (the host caps it).
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Extra request headers. Host, Connection, Upgrade and `Sec-WebSocket-*` are the host's.
    pub headers: Vec<(String, String)>,
    /// Subprotocols to offer, e.g. `mqtt`.
    pub protocols: Vec<String>,
    /// `None`: the host's limit.
    pub timeout: Option<Duration>,
}

/// An open WebSocket held by the host for this plugin.
pub struct HostWebSocket(host::Socket);

impl HostWebSocket {
    pub fn connect(url: &str, options: &Options) -> Result<Self> {
        let timeout_ms = options.timeout.map_or(0, |t| t.as_millis().clamp(1, u128::from(u32::MAX)) as u32);
        let options = host::ConnectOptions {
            headers: options.headers.clone(),
            protocols: options.protocols.clone(),
            timeout_ms,
        };
        host::Socket::connect(url, &options).map(Self).map_err(Error::msg)
    }

    /// The subprotocol the server chose, if any.
    pub fn protocol(&self) -> Option<String> {
        self.0.protocol()
    }

    pub fn send(&self, message: &Message) -> Result<()> {
        self.0.send(message).map_err(Error::msg)
    }

    pub fn send_text(&self, text: &str) -> Result<()> {
        self.send(&Message::Text(text.into()))
    }

    pub fn send_binary(&self, data: &[u8]) -> Result<()> {
        self.send(&Message::Binary(data.to_vec()))
    }

    /// The next event, waiting at most `timeout` (capped at one second; zero just polls).
    /// `Ok(None)`: nothing yet. [`Event::Closed`] is the socket's last event; later calls fail.
    pub fn receive(&self, timeout: Duration) -> Result<Option<Event>> {
        self.0.receive(timeout.as_millis().min(1000) as u32).map_err(Error::msg)
    }

    /// Everything already received, up to `max` events, without waiting. Stops after
    /// [`Event::Closed`].
    pub fn drain(&self, max: usize) -> Result<Vec<Event>> {
        let mut events = Vec::new();
        while events.len() < max {
            match self.receive(Duration::ZERO)? {
                Some(event) => {
                    let closed = matches!(event, Event::Closed(_));
                    events.push(event);
                    if closed {
                        break;
                    }
                }
                None => break,
            }
        }
        Ok(events)
    }

    /// Close with `code` (1000, or 3000 to 4999) and `reason` (up to 123 bytes).
    pub fn close(self, code: u16, reason: &str) {
        self.0.close(code, reason);
    }
}
