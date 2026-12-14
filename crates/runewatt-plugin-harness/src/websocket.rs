//! Deterministic outbound WebSockets (`runewatt:websocket`) for plugin tests. A test installs a
//! [`FakeWebSockets`] whose `open` closure plays the server: it sees each connect and accepts
//! it with a handler for what the plugin sends, or refuses it. The destination, header,
//! subprotocol and size rules mirror the production host's (whose own tests cover the network
//! side); time is the harness's, so a receive never waits.
use crate::bindings::runewatt::websocket::websocket as w;
use crate::host::HostState;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use wasmtime::component::Resource;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMsg {
    Text(String),
    Binary(Vec<u8>),
}

impl WsMsg {
    fn len(&self) -> usize {
        match self {
            WsMsg::Text(t) => t.len(),
            WsMsg::Binary(b) => b.len(),
        }
    }
}

/// A connect as the fake server sees it.
#[derive(Debug, Clone)]
pub struct WsRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub protocols: Vec<String>,
}

/// The server's handler for one connection: called with each message the plugin sends.
pub type Server = Box<dyn FnMut(&Link, WsMsg) + Send>;

/// How the fake server answers a connect.
pub struct Accept {
    pub protocol: Option<String>,
    pub server: Server,
}

type Open = Box<dyn FnMut(&WsRequest) -> Result<Accept, String> + Send>;

#[derive(Default)]
struct LinkState {
    request: Option<WsRequest>,
    to_plugin: VecDeque<w::Event>,
    queued_bytes: usize,
    max_messages: usize,
    max_bytes: usize,
    from_plugin: Vec<WsMsg>,
    /// Closed by either side (code, reason); the plugin reads it as its last event.
    closed: Option<(u16, String)>,
    /// The plugin dropped its socket, or the host closed it (stop, restart, reconfigure).
    released: bool,
    server: Option<Server>,
}

/// One connection, shared by the plugin's socket and the test.
#[derive(Clone, Default)]
pub struct Link(Arc<Mutex<LinkState>>);

impl Link {
    /// Send the plugin a message. One the plugin hasn't room for closes the link with 1008,
    /// as the production host does.
    pub fn push(&self, message: WsMsg) {
        let mut s = self.0.lock().unwrap();
        if s.closed.is_some() || s.released {
            return;
        }
        if s.to_plugin.len() >= s.max_messages || s.queued_bytes + message.len() > s.max_bytes {
            drop(s);
            self.close(1008, "the plugin did not keep up with received messages");
            return;
        }
        s.queued_bytes += message.len();
        s.to_plugin.push_back(w::Event::Message(match message {
            WsMsg::Text(t) => w::Message::Text(t),
            WsMsg::Binary(b) => w::Message::Binary(b),
        }));
    }
    /// The server closes (or the connection drops: 1006).
    pub fn close(&self, code: u16, reason: &str) {
        let mut s = self.0.lock().unwrap();
        if s.closed.is_none() && !s.released {
            s.closed = Some((code, reason.into()));
            s.to_plugin.push_back(w::Event::Closed(w::CloseInfo { code, reason: reason.into() }));
        }
    }
    /// Still connected: neither side closed it and the plugin holds it.
    pub fn is_open(&self) -> bool {
        let s = self.0.lock().unwrap();
        s.closed.is_none() && !s.released
    }
    pub fn request(&self) -> WsRequest {
        self.0.lock().unwrap().request.clone().expect("a connected link")
    }
    /// Whether both are the same connection.
    pub fn same(&self, other: &Link) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    /// Everything the plugin sent, in order.
    pub fn received(&self) -> Vec<WsMsg> {
        self.0.lock().unwrap().from_plugin.clone()
    }
    /// The close code the plugin sent or the server closed with.
    pub fn close_code(&self) -> Option<u16> {
        self.0.lock().unwrap().closed.as_ref().map(|c| c.0)
    }
    fn release(&self) {
        self.0.lock().unwrap().released = true;
    }
}

/// The plugin's WebSockets in a harness: install with `h.host_mut().websockets = ...`.
#[derive(Default)]
pub struct FakeWebSockets {
    open: Option<Open>,
    /// Every connection made, in order.
    pub links: Vec<Link>,
    pub generation: u64,
}

impl FakeWebSockets {
    pub fn new(open: impl FnMut(&WsRequest) -> Result<Accept, String> + Send + 'static) -> Self {
        Self { open: Some(Box::new(open)), ..Self::default() }
    }
    /// Connections still open.
    pub fn open_count(&self) -> usize {
        self.links.iter().filter(|l| l.is_open()).count()
    }
    /// The host closes every socket (reconfiguration).
    pub fn close_all(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        for link in &self.links {
            link.release();
        }
    }
}

/// A plugin's socket in the harness's resource table.
pub struct Socket {
    link: Link,
    protocol: Option<String>,
    config: serde_json::Value,
    generation: u64,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.link.release();
    }
}

const HOST_HEADERS: &[&str] = &[
    "host",
    "connection",
    "upgrade",
    "content-length",
    "transfer-encoding",
    "te",
    "trailer",
    "keep-alive",
    "proxy-authorization",
    "proxy-authenticate",
    "proxy-connection",
];

fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

impl HostState {
    fn socket(&self, socket: &Resource<Socket>) -> Result<&Socket, String> {
        let s = self.table.get(socket).map_err(|_| "WebSocket is closed")?;
        if !self.grants.has_network() || s.config != self.config || s.generation != self.websockets.generation {
            return Err("WebSocket was closed by a permission or configuration change".into());
        }
        if s.link.0.lock().unwrap().released {
            return Err("WebSocket is closed".into());
        }
        Ok(s)
    }
}

impl w::Host for HostState {}
impl w::HostSocket for HostState {
    fn connect(&mut self, url: String, options: w::ConnectOptions) -> Result<Resource<Socket>, String> {
        if !self.grants.has_network() {
            return Err("permission denied: outbound WebSockets require the network:http capability".into());
        }
        let (scheme, host) = runewatt_lan::url_host(&url).ok_or("bad url")?;
        let authority =
            url.split_once("://").map(|(_, rest)| rest.split(['/', '?']).next().unwrap_or("")).unwrap_or("");
        let scheme_ok = scheme == "wss" || (scheme == "ws" && self.grants.allow_insecure_http);
        if !scheme_ok || authority.contains('@') || url.contains('#') {
            return Err(format!("permission denied: {url} is not a wss:// URL without credentials"));
        }
        if !self.grants.host_allowed_with_config(&host, &self.config) {
            return Err(format!("permission denied: host {host} is not in this plugin's network allowlist"));
        }
        if options.headers.len() > 32 || options.headers.iter().any(|(k, v)| k.len() + v.len() > 8192) {
            return Err("too many or too large headers".into());
        }
        for (k, v) in &options.headers {
            let k = k.to_ascii_lowercase();
            if !is_token(&k) || v.contains(['\r', '\n', '\0']) {
                return Err(format!("malformed header {k:?}"));
            }
            if HOST_HEADERS.contains(&k.as_str()) || k.starts_with("sec-websocket-") {
                return Err(format!("header {k} is managed by the host"));
            }
        }
        if options.protocols.len() > 8 || options.protocols.iter().any(|p| p.len() > 64 || !is_token(p)) {
            return Err("bad subprotocols".into());
        }
        let max = self.policy.websocket_max_sockets;
        if self.websockets.open_count() >= max {
            return Err(format!("limit exceeded: at most {max} WebSockets per plugin"));
        }
        let request = WsRequest { url, headers: options.headers, protocols: options.protocols };
        let open = self.websockets.open.as_mut().ok_or("no fake WebSocket server is configured")?;
        let accept = open(&request)?;
        if accept.protocol.as_ref().is_some_and(|p| !request.protocols.contains(p)) {
            return Err("the server chose a subprotocol that wasn't offered".into());
        }
        let link = Link(Arc::new(Mutex::new(LinkState {
            request: Some(request),
            max_messages: self.policy.websocket_receive_queue_messages,
            max_bytes: self.policy.websocket_receive_queue_bytes,
            server: Some(accept.server),
            ..LinkState::default()
        })));
        self.websockets.links.push(link.clone());
        let socket = Socket {
            link,
            protocol: accept.protocol,
            config: self.config.clone(),
            generation: self.websockets.generation,
        };
        self.table.push(socket).map_err(|_| "WebSocket resource limit exceeded".into())
    }

    fn protocol(&mut self, socket: Resource<Socket>) -> Option<String> {
        self.table.get(&socket).ok().and_then(|s| s.protocol.clone())
    }

    fn send(&mut self, socket: Resource<Socket>, message: w::Message) -> Result<(), String> {
        let link = self.socket(&socket)?.link.clone();
        let message = match message {
            w::Message::Text(t) => WsMsg::Text(t),
            w::Message::Binary(b) => WsMsg::Binary(b),
        };
        if message.len() > self.policy.websocket_max_message {
            return Err(format!("WebSocket messages are at most {} bytes", self.policy.websocket_max_message));
        }
        let server = {
            let mut s = link.0.lock().unwrap();
            if s.closed.is_some() {
                return Err("WebSocket is closed".into());
            }
            s.from_plugin.push(message.clone());
            s.server.take()
        };
        if let Some(mut server) = server {
            server(&link, message);
            link.0.lock().unwrap().server = Some(server);
        }
        Ok(())
    }

    fn receive(&mut self, socket: Resource<Socket>, timeout_ms: u32) -> Result<Option<w::Event>, String> {
        if timeout_ms > 1000 {
            return Err("WebSocket receives wait at most 1000 ms".into());
        }
        let link = self.socket(&socket)?.link.clone();
        let mut s = link.0.lock().unwrap();
        match s.to_plugin.pop_front() {
            Some(event) => {
                if let w::Event::Message(w::Message::Text(t)) = &event {
                    s.queued_bytes -= t.len();
                } else if let w::Event::Message(w::Message::Binary(b)) = &event {
                    s.queued_bytes -= b.len();
                } else {
                    s.released = true;
                }
                Ok(Some(event))
            }
            None if s.closed.is_some() => Err("WebSocket is closed".into()),
            None => Ok(None),
        }
    }

    fn close(&mut self, socket: Resource<Socket>, code: u16, reason: String) {
        if let Ok(s) = self.table.get(&socket) {
            let code = if code == 1000 || (3000..=4999).contains(&code) { code } else { 1000 };
            let mut state = s.link.0.lock().unwrap();
            if state.closed.is_none() && !state.released {
                state.closed = Some((code, reason));
            }
            state.released = true;
        }
    }

    fn drop(&mut self, socket: Resource<Socket>) -> wasmtime::Result<()> {
        self.table.delete(socket)?;
        Ok(())
    }
}
