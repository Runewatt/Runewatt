//! Outbound WebSockets for plugins (`runewatt:websocket`).
//!
//! The plugin host has already checked the URL against the plugin's grant and allowlist, as
//! for an HTTP request. This client applies the plugin HTTP client's rules (http.rs) again
//! and in the same way:
//! * `wss://`, or `ws://` only where the plugin may use plain `http://`;
//! * the host must be in `network.allow`, no credentials in the URL, no IP literal that isn't
//!   public;
//! * the name must resolve to public addresses only, and the connection goes to one of the
//!   addresses that passed (so DNS can't rebind it to the LAN between check and connect);
//!   no environment proxy;
//! * TLS is verified with the platform verifier, as the HTTP client's is;
//! * a redirect, or any upgrade answer but 101, is an error: nothing is followed.
//!
//! Each socket runs one task that answers pings, sends what the plugin sends and buffers what
//! arrives, bounded in messages and bytes. A plugin that stops reading gets its socket closed
//! (1008), not a growing buffer. Dropping the socket (the plugin dropped it, stopped or was
//! reconfigured) sends a close frame and ends the task.

use super::bridge::NetPolicy;
use super::http::{host_allowed, is_public};
use futures::{SinkExt, StreamExt};
use runewatt_plugin_host::bridge::{BridgeError, BridgeResult, WebSocket, WebSocketRequest, WsEvent, WsMessage};
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

/// How long sending one message, or a close frame, may take.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Request headers this client never passes on (the host refuses them already; the
/// WebSocket handshake sets its own).
fn host_managed(name: &str) -> bool {
    matches!(
        name,
        "host"
            | "connection"
            | "upgrade"
            | "content-length"
            | "transfer-encoding"
            | "te"
            | "trailer"
            | "keep-alive"
            | "proxy-authorization"
            | "proxy-authenticate"
            | "proxy-connection"
    ) || name.starts_with("sec-websocket-")
}

pub struct WebSocketClient {
    tls: Arc<rustls::ClientConfig>,
    /// Tests only: where a name resolves, instead of DNS and the public-address filter.
    #[cfg(test)]
    resolve: Option<(String, SocketAddr)>,
}

impl WebSocketClient {
    pub fn new() -> anyhow::Result<Self> {
        use rustls_platform_verifier::BuilderVerifierExt;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_platform_verifier()?
            .with_no_client_auth();
        Ok(Self {
            tls: Arc::new(tls),
            #[cfg(test)]
            resolve: None,
        })
    }

    #[cfg(test)]
    fn pinned_for_test(&self, host: &str) -> Option<SocketAddr> {
        self.resolve.as_ref().filter(|(name, _)| name == host).map(|(_, addr)| *addr)
    }
    #[cfg(not(test))]
    fn pinned_for_test(&self, _: &str) -> Option<SocketAddr> {
        None
    }

    /// The addresses the plugin may reach for `host`: public ones only.
    async fn addresses(&self, host: &str, port: u16) -> BridgeResult<Vec<SocketAddr>> {
        if let Some(addr) = self.pinned_for_test(host) {
            return Ok(vec![addr]);
        }
        let found = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| BridgeError::Unavailable(format!("resolving {host}: {e}")))?;
        let public: Vec<SocketAddr> = found.filter(|a| is_public(a.ip())).collect();
        if public.is_empty() {
            return Err(BridgeError::Denied(format!("{host} does not resolve to a public address")));
        }
        Ok(public)
    }

    pub async fn connect(
        &self,
        policy: &NetPolicy,
        req: WebSocketRequest,
    ) -> BridgeResult<(Option<String>, Box<dyn WebSocket>)> {
        let timeout = Duration::from_millis(u64::from(req.timeout_ms.max(1)));
        tokio::time::timeout(timeout, self.open(policy, req))
            .await
            .map_err(|_| BridgeError::Timeout("WebSocket connect timed out".into()))?
    }

    async fn open(
        &self,
        policy: &NetPolicy,
        req: WebSocketRequest,
    ) -> BridgeResult<(Option<String>, Box<dyn WebSocket>)> {
        let url = url::Url::parse(&req.url).map_err(|e| BridgeError::Invalid(format!("bad url: {e}")))?;
        let tls = match url.scheme() {
            "wss" => true,
            "ws" if policy.allow_insecure_http => false,
            s => return Err(BridgeError::Denied(format!("scheme {s} not allowed"))),
        };
        let host = url.host_str().ok_or_else(|| BridgeError::Invalid("url has no host".into()))?;
        if !host_allowed(policy, host) {
            return Err(BridgeError::Denied(format!("{host} is not in the plugin's network allowlist")));
        }
        let bare = host.trim_matches(['[', ']']);
        if let Ok(ip) = bare.parse::<IpAddr>()
            && !is_public(ip)
        {
            return Err(BridgeError::Denied(format!("{ip} is not a public address")));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(BridgeError::Invalid("credentials in URLs are not allowed".into()));
        }
        let port = url.port_or_known_default().ok_or_else(|| BridgeError::Invalid("url has no port".into()))?;

        let mut request = req
            .url
            .as_str()
            .into_client_request()
            .map_err(|e| BridgeError::Invalid(format!("bad WebSocket request: {e}")))?;
        let headers = request.headers_mut();
        for (k, v) in &req.headers {
            let name = k.to_ascii_lowercase();
            if host_managed(&name) {
                continue;
            }
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| BridgeError::Invalid(format!("malformed header {k:?}")))?;
            let value =
                HeaderValue::from_str(v).map_err(|_| BridgeError::Invalid(format!("malformed header {k:?}")))?;
            headers.append(name, value);
        }
        if !headers.contains_key("user-agent") {
            headers.insert(
                "user-agent",
                HeaderValue::from_static(concat!("Runewatt/", env!("CARGO_PKG_VERSION"), " (plugin)")),
            );
        }
        if !req.protocols.is_empty() {
            let offered = HeaderValue::from_str(&req.protocols.join(", "))
                .map_err(|_| BridgeError::Invalid("bad subprotocol".into()))?;
            headers.insert("sec-websocket-protocol", offered);
        }

        // Connect to an address that passed the filter, so the handshake goes where we checked.
        let mut tcp = None;
        let mut last = None;
        for addr in self.addresses(bare, port).await? {
            match tokio::net::TcpStream::connect(addr).await {
                Ok(s) => {
                    tcp = Some(s);
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        let tcp = tcp.ok_or_else(|| {
            BridgeError::Unavailable(format!(
                "WebSocket connection to {host} failed: {}",
                last.map(|e| e.to_string()).unwrap_or_default()
            ))
        })?;
        let _ = tcp.set_nodelay(true);
        let config = WebSocketConfig::default()
            .max_message_size(Some(req.max_message_bytes))
            .max_frame_size(Some(req.max_message_bytes));
        let connector = if tls { Connector::Rustls(self.tls.clone()) } else { Connector::Plain };
        let (ws, response) =
            tokio_tungstenite::client_async_tls_with_config(request, tcp, Some(config), Some(connector))
                .await
                .map_err(|e| match e {
                    WsError::Http(r) if r.status().is_redirection() => BridgeError::Unavailable(format!(
                        "WebSocket upgrade answered with redirect {} (redirects are not followed)",
                        r.status().as_u16()
                    )),
                    WsError::Http(r) => {
                        BridgeError::Unavailable(format!("WebSocket upgrade refused with HTTP {}", r.status().as_u16()))
                    }
                    WsError::Tls(e) => BridgeError::Unavailable(format!("WebSocket TLS failed: {e}")),
                    e => BridgeError::Unavailable(format!("WebSocket handshake failed: {e}")),
                })?;
        let protocol = response
            .headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok())
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());
        if protocol.as_ref().is_some_and(|p| !req.protocols.iter().any(|o| o.eq_ignore_ascii_case(p))) {
            return Err(BridgeError::Unavailable("the server chose a subprotocol that wasn't offered".into()));
        }
        let inbox = Arc::new(Inbox {
            queue: Mutex::new(Queue::default()),
            ready: tokio::sync::Notify::new(),
            max_bytes: req.max_queue_bytes,
            max_messages: req.max_queue_messages,
        });
        let (commands, rx) = mpsc::channel(4);
        tokio::spawn(pump(ws, rx, inbox.clone()));
        Ok((protocol, Box::new(Socket { commands, inbox, max_message: req.max_message_bytes })))
    }
}

#[derive(Default)]
struct Queue {
    events: VecDeque<WsEvent>,
    bytes: usize,
    /// The `Closed` event is queued: nothing follows it.
    finished: bool,
}

/// What the socket's task received, for the plugin to read.
struct Inbox {
    queue: Mutex<Queue>,
    ready: tokio::sync::Notify,
    max_bytes: usize,
    max_messages: usize,
}

impl Inbox {
    /// Queue a received message; false if the plugin is too far behind to take it.
    fn push(&self, message: WsMessage) -> bool {
        let mut q = self.queue.lock().unwrap();
        if q.events.len() >= self.max_messages || q.bytes + message.len() > self.max_bytes {
            return false;
        }
        q.bytes += message.len();
        q.events.push_back(WsEvent::Message(message));
        drop(q);
        self.ready.notify_one();
        true
    }
    fn finish(&self, code: u16, reason: impl Into<String>) {
        let mut q = self.queue.lock().unwrap();
        if !q.finished {
            q.finished = true;
            q.events.push_back(WsEvent::Closed { code, reason: reason.into() });
        }
        drop(q);
        self.ready.notify_one();
    }
}

enum Command {
    Send(Message, oneshot::Sender<BridgeResult<()>>),
    Close(u16, String),
}

type Stream = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn close_with(ws: &mut Stream, code: u16, reason: &str) {
    let frame = CloseFrame { code: CloseCode::from(code), reason: reason.to_owned().into() };
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, ws.close(Some(frame))).await;
}

/// The socket's task: until the plugin lets go or the connection ends.
async fn pump(mut ws: Stream, mut commands: mpsc::Receiver<Command>, inbox: Arc<Inbox>) {
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                None => {
                    close_with(&mut ws, 1000, "").await;
                    inbox.finish(1000, "closed");
                    return;
                }
                Some(Command::Close(code, reason)) => {
                    close_with(&mut ws, code, &reason).await;
                    inbox.finish(code, reason);
                    return;
                }
                Some(Command::Send(message, ack)) => {
                    let sent = match tokio::time::timeout(WRITE_TIMEOUT, ws.send(message)).await {
                        Ok(Ok(())) => Ok(()),
                        Ok(Err(e)) => Err(BridgeError::Unavailable(format!("WebSocket send failed: {e}"))),
                        Err(_) => Err(BridgeError::Timeout("WebSocket send timed out".into())),
                    };
                    let failed = sent.is_err();
                    let _ = ack.send(sent);
                    if failed {
                        inbox.finish(1006, "connection lost");
                        return;
                    }
                }
            },
            received = ws.next() => match received {
                None => {
                    inbox.finish(1006, "connection lost");
                    return;
                }
                Some(Err(WsError::Capacity(_))) => {
                    close_with(&mut ws, 1009, "message too big").await;
                    inbox.finish(1009, "message too big");
                    return;
                }
                Some(Err(e)) => {
                    inbox.finish(1006, format!("connection lost: {e}"));
                    return;
                }
                Some(Ok(Message::Text(t))) => {
                    if !inbox.push(WsMessage::Text(t.as_str().to_owned())) {
                        overflow(&mut ws, &inbox).await;
                        return;
                    }
                }
                Some(Ok(Message::Binary(b))) => {
                    if !inbox.push(WsMessage::Binary(b.to_vec())) {
                        overflow(&mut ws, &inbox).await;
                        return;
                    }
                }
                // The pong is queued already; get it out now rather than with the next write.
                Some(Ok(Message::Ping(_))) => {
                    let _ = tokio::time::timeout(WRITE_TIMEOUT, ws.flush()).await;
                }
                Some(Ok(Message::Pong(_) | Message::Frame(_))) => {}
                Some(Ok(Message::Close(frame))) => {
                    // The close reply is queued; send it and stop.
                    let _ = tokio::time::timeout(CLOSE_TIMEOUT, ws.flush()).await;
                    match frame {
                        Some(f) => inbox.finish(u16::from(f.code), f.reason.as_str()),
                        None => inbox.finish(1005, ""),
                    }
                    return;
                }
            },
        }
    }
}

async fn overflow(ws: &mut Stream, inbox: &Inbox) {
    close_with(ws, 1008, "receive queue full").await;
    inbox.finish(1008, "the plugin did not keep up with received messages");
}

/// A plugin's open WebSocket. Dropping it closes the connection: the task sees the command
/// channel close, sends a close frame and ends. Every write the task makes is bounded in time,
/// so it ends within seconds even when the server stops reading.
struct Socket {
    commands: mpsc::Sender<Command>,
    inbox: Arc<Inbox>,
    max_message: usize,
}

#[async_trait::async_trait]
impl WebSocket for Socket {
    async fn send(&mut self, message: WsMessage) -> BridgeResult<()> {
        if message.len() > self.max_message {
            return Err(BridgeError::LimitExceeded(format!(
                "WebSocket messages are at most {} bytes",
                self.max_message
            )));
        }
        let message = match message {
            WsMessage::Text(t) => Message::text(t),
            WsMessage::Binary(b) => Message::binary(b),
        };
        let (ack, done) = oneshot::channel();
        let closed = || BridgeError::Unavailable("WebSocket is closed".into());
        self.commands.send(Command::Send(message, ack)).await.map_err(|_| closed())?;
        done.await.map_err(|_| closed())?
    }

    async fn receive(&mut self, timeout: Duration) -> BridgeResult<Option<WsEvent>> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let mut q = self.inbox.queue.lock().unwrap();
                if let Some(event) = q.events.pop_front() {
                    if let WsEvent::Message(m) = &event {
                        q.bytes -= m.len();
                    }
                    return Ok(Some(event));
                }
                if q.finished {
                    return Err(BridgeError::Unavailable("WebSocket is closed".into()));
                }
            }
            if tokio::time::timeout_at(deadline, self.inbox.ready.notified()).await.is_err() {
                return Ok(None);
            }
        }
    }

    async fn close(&mut self, code: u16, reason: String) {
        let _ = self.commands.try_send(Command::Close(code, reason));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    fn request(url: String) -> WebSocketRequest {
        WebSocketRequest {
            url,
            headers: vec![],
            protocols: vec!["mqtt".into()],
            timeout_ms: 2000,
            max_message_bytes: 64,
            max_queue_bytes: 256,
            max_queue_messages: 4,
        }
    }

    fn policy(insecure: bool) -> NetPolicy {
        NetPolicy { allow: vec!["api.example.com".into()], allow_insecure_http: insecure }
    }

    /// A client whose only name, api.example.com, resolves to `addr` (DNS and the
    /// public-address filter are bypassed in this fixture alone).
    fn client(addr: SocketAddr, tls: Option<Arc<rustls::ClientConfig>>) -> WebSocketClient {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut c = WebSocketClient::new().unwrap();
        if let Some(tls) = tls {
            c.tls = tls;
        }
        c.resolve = Some(("api.example.com".into(), addr));
        c
    }

    /// A WebSocket server on loopback that accepts `mqtt`, echoes messages and pings first.
    async fn echo_server() -> (SocketAddr, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            serve_echo(tcp).await
        });
        (addr, task)
    }

    async fn serve_echo<S>(stream: S) -> Vec<String>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        let seen = Arc::new(Mutex::new(vec![]));
        let record = seen.clone();
        #[allow(clippy::result_large_err, reason = "the handshake callback's signature is fixed upstream")]
        let callback = move |req: &Request, mut resp: Response| {
            let mut s = record.lock().unwrap();
            s.push(format!("path {}", req.uri()));
            for (k, v) in req.headers() {
                s.push(format!("{}: {}", k, v.to_str().unwrap()));
            }
            resp.headers_mut().insert("sec-websocket-protocol", HeaderValue::from_static("mqtt"));
            Ok(resp)
        };
        let mut ws = tokio_tungstenite::accept_hdr_async(stream, callback).await.unwrap();
        ws.send(Message::Ping(b"are you there".to_vec().into())).await.unwrap();
        while let Some(Ok(m)) = ws.next().await {
            match m {
                Message::Pong(p) => seen.lock().unwrap().push(format!("pong {}", String::from_utf8_lossy(&p))),
                Message::Text(_) | Message::Binary(_) => ws.send(m).await.unwrap(),
                Message::Close(f) => {
                    seen.lock().unwrap().push(format!("close {}", f.map(|f| u16::from(f.code)).unwrap_or(0)));
                    break;
                }
                _ => {}
            }
        }
        Arc::try_unwrap(seen).unwrap().into_inner().unwrap()
    }

    async fn next_event(socket: &mut Box<dyn WebSocket>) -> WsEvent {
        socket.receive(Duration::from_secs(2)).await.unwrap().expect("an event")
    }

    #[tokio::test]
    async fn plain_ws_echoes_answers_pings_and_closes_on_drop() {
        let (addr, server) = echo_server().await;
        let c = client(addr, None);
        let mut req = request(format!("ws://api.example.com:{}/mqtt?X-Amz-Signature=abc", addr.port()));
        req.headers = vec![("Authorization".into(), "Bearer t".into()), ("Host".into(), "evil.example".into())];
        let (protocol, mut socket) = c.connect(&policy(true), req).await.unwrap();
        assert_eq!(protocol.as_deref(), Some("mqtt"));
        socket.send(WsMessage::Binary(vec![1, 2, 3])).await.unwrap();
        assert_eq!(next_event(&mut socket).await, WsEvent::Message(WsMessage::Binary(vec![1, 2, 3])));
        socket.send(WsMessage::Text("hello".into())).await.unwrap();
        assert_eq!(next_event(&mut socket).await, WsEvent::Message(WsMessage::Text("hello".into())));
        assert_eq!(socket.receive(Duration::from_millis(20)).await.unwrap(), None);
        assert!(matches!(socket.send(WsMessage::Binary(vec![0; 65])).await, Err(BridgeError::LimitExceeded(_))));
        drop(socket);
        let seen = tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap();
        assert!(seen.contains(&"path /mqtt?X-Amz-Signature=abc".to_string()), "{seen:?}");
        assert!(seen.contains(&"authorization: Bearer t".to_string()), "{seen:?}");
        assert!(seen.contains(&"sec-websocket-protocol: mqtt".to_string()), "{seen:?}");
        assert!(seen.contains(&format!("host: api.example.com:{}", addr.port())), "{seen:?}");
        assert!(!seen.iter().any(|s| s.contains("evil.example")), "{seen:?}");
        assert!(seen.contains(&"pong are you there".to_string()), "the host answered the ping: {seen:?}");
        assert!(seen.contains(&"close 1000".to_string()), "dropping the socket closes it: {seen:?}");
    }

    #[tokio::test]
    async fn wss_verifies_the_certificate() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let cert = rcgen::generate_simple_self_signed(vec!["api.example.com".into()]).unwrap();
        let der = cert.cert.der().clone();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()).into();
        let server_config =
            rustls::ServerConfig::builder().with_no_client_auth().with_single_cert(vec![der.clone()], key).unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            // First the production verifier, which doesn't know this certificate; then one that does.
            let (tcp, _) = listener.accept().await.unwrap();
            assert!(acceptor.accept(tcp).await.is_err());
            let (tcp, _) = listener.accept().await.unwrap();
            serve_echo(acceptor.accept(tcp).await.unwrap()).await
        });
        let url = format!("wss://api.example.com:{}/mqtt", addr.port());
        let untrusted = client(addr, None).connect(&policy(false), request(url.clone())).await;
        assert!(matches!(untrusted, Err(BridgeError::Unavailable(_))), "an unknown certificate is refused");
        let mut roots = rustls::RootCertStore::empty();
        roots.add(der).unwrap();
        let trusted = rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
        let (_, mut socket) =
            client(addr, Some(Arc::new(trusted))).connect(&policy(false), request(url)).await.unwrap();
        socket.send(WsMessage::Text("over tls".into())).await.unwrap();
        assert_eq!(next_event(&mut socket).await, WsEvent::Message(WsMessage::Text("over tls".into())));
        socket.close(4000, "done".into()).await;
        let seen = tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap();
        assert!(seen.contains(&"close 4000".to_string()), "{seen:?}");
    }

    #[tokio::test]
    async fn destinations_follow_the_http_rules() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let c = WebSocketClient::new().unwrap();
        let p = NetPolicy {
            allow: vec!["api.example.com".into(), "127.0.0.1".into(), "::1".into(), "localhost".into()],
            allow_insecure_http: false,
        };
        for url in [
            "wss://evil.example/mqtt",
            "ws://api.example.com/mqtt",
            "wss://127.0.0.1/mqtt",
            "wss://[::1]/mqtt",
            "wss://user:secret@api.example.com/mqtt",
            "https://api.example.com/mqtt",
        ] {
            let r = c.connect(&p, request(url.into())).await;
            assert!(matches!(r, Err(BridgeError::Denied(_) | BridgeError::Invalid(_))), "{url}: {:?}", r.err());
        }
        // A name that resolves to a private address is refused before connecting.
        let r = c.connect(&p, request("wss://localhost/mqtt".into())).await;
        assert!(matches!(r, Err(BridgeError::Denied(_) | BridgeError::Unavailable(_))), "{:?}", r.err());
        // Plain ws:// to loopback stays refused even where plain HTTP is allowed.
        let insecure = NetPolicy { allow_insecure_http: true, ..p };
        let r = c.connect(&insecure, request("ws://127.0.0.1:9/mqtt".into())).await;
        assert!(matches!(r, Err(BridgeError::Denied(_))), "{:?}", r.err());
    }

    /// A server that answers the upgrade with `status`.
    async fn answer_with(status: &'static str) -> SocketAddr {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut tcp, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = tcp.read(&mut buf).await;
            let answer = format!("HTTP/1.1 {status}\r\nLocation: ws://127.0.0.1:1/x\r\nContent-Length: 0\r\n\r\n");
            let _ = tcp.write_all(answer.as_bytes()).await;
        });
        addr
    }

    #[tokio::test]
    async fn redirects_and_refusals_are_errors() {
        for status in ["301 Moved Permanently", "302 Found", "307 Temporary Redirect", "403 Forbidden"] {
            let addr = answer_with(status).await;
            let url = format!("ws://api.example.com:{}/mqtt", addr.port());
            let r = client(addr, None).connect(&policy(true), request(url)).await;
            let Err(BridgeError::Unavailable(m)) = r else { panic!("{status}: {:?}", r.err()) };
            assert!(m.contains(&status[..3]), "{m}");
        }
    }

    #[tokio::test]
    async fn oversize_messages_and_a_plugin_that_stops_reading_close_the_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (go, wait) = oneshot::channel::<Vec<Message>>();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            for m in wait.await.unwrap() {
                if ws.send(m).await.is_err() {
                    break;
                }
            }
            let mut code = 0;
            while let Some(Ok(m)) = ws.next().await {
                if let Message::Close(f) = m {
                    code = f.map(|f| u16::from(f.code)).unwrap_or(0);
                    break;
                }
            }
            code
        });
        let url = format!("ws://api.example.com:{}/mqtt", addr.port());
        let mut req = request(url.clone());
        req.protocols.clear();
        let (_, mut socket) = client(addr, None).connect(&policy(true), req).await.unwrap();
        // Four fit the queue; the fifth overflows it.
        go.send((0..6).map(|i| Message::binary(vec![i; 8])).collect()).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        for i in 0..4 {
            assert_eq!(next_event(&mut socket).await, WsEvent::Message(WsMessage::Binary(vec![i; 8])));
        }
        let WsEvent::Closed { code, .. } = next_event(&mut socket).await else { panic!("not closed") };
        assert_eq!(code, 1008);
        assert!(socket.receive(Duration::ZERO).await.is_err());
        assert_eq!(tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap(), 1008);

        // A message over the limit closes with 1009.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let _ = ws.send(Message::binary(vec![0; 65])).await;
            while ws.next().await.is_some() {}
        });
        let mut req = request(format!("ws://api.example.com:{}/mqtt", addr.port()));
        req.protocols.clear();
        let (_, mut socket) = client(addr, None).connect(&policy(true), req).await.unwrap();
        assert_eq!(next_event(&mut socket).await, WsEvent::Closed { code: 1009, reason: "message too big".into() });
    }
}
