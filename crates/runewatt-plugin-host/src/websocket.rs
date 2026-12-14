//! Instance-owned outbound WebSockets (`runewatt:websocket`). They live in the [`HostSide`], so
//! they close with the instance (stop, restart, disable, uninstall), in-process and behind a
//! plugin worker alike, and on reconfiguration.
//!
//! The destination goes through the same check as an HTTP request: the URL is checked as its
//! `https://` (or `http://`) twin by [`Shared::http_request`], so `network:http`,
//! `network.allow`, `allow_insecure_http` and the credentials rule apply unchanged. The bridge
//! then applies the HTTP client's address and TLS rules.
//!
//! [`HostSide`]: crate::runtime::HostSide
//! [`Shared::http_request`]: crate::runtime::Shared::http_request
use crate::bridge::{BridgeError, BridgeResult, WebSocket, WebSocketRequest, WsEvent, WsMessage};
use crate::host_call::{HostCall, HostReply, WsOpened};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

/// Extra request headers one connect may set.
pub(crate) const MAX_HEADERS: usize = 32;
/// Subprotocols one connect may offer, and the longest name.
pub(crate) const MAX_PROTOCOLS: usize = 8;
pub(crate) const MAX_PROTOCOL_LEN: usize = 64;
/// The longest a receive waits.
pub(crate) const MAX_RECEIVE_WAIT_MS: u32 = 1000;
/// How long a send may wait for the connection to take the message.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// Request headers the host sets itself: hop-by-hop ones, and the ones the WebSocket
/// handshake owns. A `sec-websocket-` prefix is refused as well (subprotocols go in
/// `protocols`). Everything the HTTP request path refuses is here too.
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

pub(crate) struct Entry {
    _permit: tokio::sync::OwnedSemaphorePermit,
    socket: Box<dyn WebSocket>,
    /// The URL's HTTP twin, re-checked on every use.
    check_url: String,
    config: String,
    generation: u64,
}

pub(crate) struct Sockets {
    next: u64,
    generation: u64,
    max: usize,
    slots: Arc<tokio::sync::Semaphore>,
    entries: HashMap<u64, Arc<Mutex<Entry>>>,
}

impl Sockets {
    pub fn new(max: usize) -> Self {
        Sockets {
            next: 0,
            generation: 0,
            max,
            slots: Arc::new(tokio::sync::Semaphore::new(max)),
            entries: HashMap::new(),
        }
    }
    fn too_many(&self) -> BridgeError {
        BridgeError::LimitExceeded(format!("at most {} WebSockets per plugin", self.max))
    }
    fn insert(&mut self, entry: Entry) -> BridgeResult<u64> {
        if self.entries.len() >= self.max {
            return Err(self.too_many());
        }
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| BridgeError::LimitExceeded("WebSocket identifiers exhausted".into()))?;
        self.entries.insert(self.next, Arc::new(Mutex::new(entry)));
        Ok(self.next)
    }
    #[cfg(test)]
    pub fn open_count(&self) -> usize {
        self.entries.len()
    }
}

fn invalid(m: impl Into<String>) -> BridgeError {
    BridgeError::Invalid(m.into())
}

fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// The `https://`/`http://` twin of a `wss://`/`ws://` URL, for the HTTP destination check.
fn http_twin(url: &str) -> BridgeResult<String> {
    let mut parsed = url::Url::parse(url).map_err(|e| invalid(format!("bad url: {e}")))?;
    let scheme = match parsed.scheme() {
        "wss" => "https",
        "ws" => "http",
        s => return Err(BridgeError::Denied(format!("scheme {s}:// not allowed (wss:// only)"))),
    };
    if parsed.fragment().is_some() {
        return Err(invalid("WebSocket URLs have no fragment"));
    }
    parsed.set_scheme(scheme).map_err(|()| invalid("bad url"))?;
    Ok(parsed.to_string())
}

/// The request headers a plugin may add, checked.
fn check_headers(headers: &[(String, String)]) -> BridgeResult<()> {
    if headers.len() > MAX_HEADERS || headers.iter().any(|(k, v)| k.len() + v.len() > 8192) {
        return Err(invalid("too many or too large headers"));
    }
    for (k, v) in headers {
        if !is_token(k) || v.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
            return Err(invalid(format!("malformed header {k:?}")));
        }
        let k = k.to_ascii_lowercase();
        if HOST_HEADERS.contains(&k.as_str()) || k.starts_with("sec-websocket-") {
            return Err(invalid(format!("header {k} is managed by the host")));
        }
    }
    Ok(())
}

fn check_protocols(protocols: &[String]) -> BridgeResult<()> {
    if protocols.len() > MAX_PROTOCOLS {
        return Err(invalid(format!("at most {MAX_PROTOCOLS} subprotocols")));
    }
    for (i, p) in protocols.iter().enumerate() {
        if p.len() > MAX_PROTOCOL_LEN || !is_token(p) {
            return Err(invalid(format!("bad subprotocol {p:?}")));
        }
        if protocols[..i].iter().any(|q| q.eq_ignore_ascii_case(p)) {
            return Err(invalid(format!("subprotocol {p} offered twice")));
        }
    }
    Ok(())
}

/// A close code a plugin may send: 1000 or an application code (RFC 6455 section 7.4).
fn close_code(code: u16) -> u16 {
    if code == 1000 || (3000..=4999).contains(&code) { code } else { 1000 }
}

/// A close reason within the 123 bytes a close frame has room for.
fn close_reason(mut reason: String) -> String {
    if reason.len() > 123 {
        let mut end = 123;
        while !reason.is_char_boundary(end) {
            end -= 1;
        }
        reason.truncate(end);
    }
    reason
}

impl crate::runtime::HostSide {
    /// Close every socket (reconfiguration): sockets opened under the old config can't carry on.
    pub(crate) fn close_websockets(&self) {
        let mut sockets = self.websockets.lock().unwrap();
        sockets.generation = sockets.generation.wrapping_add(1);
        sockets.entries.clear();
    }

    /// Run one of the WebSocket host calls.
    pub(crate) async fn websocket_call(&self, call: HostCall) -> BridgeResult<HostReply> {
        match call {
            HostCall::WebSocketOpen { url, headers, protocols, timeout_ms } => {
                self.websocket_open(url, headers, protocols, timeout_ms).await.map(HostReply::WebSocket)
            }
            HostCall::WebSocketSend { id, message } => self.websocket_send(id, message).await.map(|()| HostReply::Done),
            HostCall::WebSocketReceive { id, timeout_ms } => {
                self.websocket_receive(id, timeout_ms).await.map(HostReply::WebSocketEvent)
            }
            HostCall::WebSocketClose { id, close } => {
                self.websocket_close(id, close).await;
                Ok(HostReply::Done)
            }
            other => Err(BridgeError::Internal(format!("not a WebSocket call: {other:?}"))),
        }
    }

    /// Check a connect against the HTTP destination rules and the WebSocket bounds.
    fn websocket_request(
        &self,
        url: String,
        headers: Vec<(String, String)>,
        protocols: Vec<String>,
        timeout_ms: u32,
    ) -> BridgeResult<(WebSocketRequest, String)> {
        let check_url = http_twin(&url)?;
        let checked = self.shared.http_request("GET".into(), check_url.clone(), vec![], None, Some(1))?;
        check_headers(&headers)?;
        check_protocols(&protocols)?;
        let policy = &self.shared.policy;
        let max_t = policy.websocket_connect_timeout.as_millis().min(u128::from(u32::MAX)) as u32;
        let timeout_ms = if timeout_ms == 0 { max_t } else { timeout_ms.min(max_t) };
        // The URL as the HTTP check normalized it, with the WebSocket scheme back.
        let mut normalized = url::Url::parse(&checked.url).map_err(|e| invalid(format!("bad url: {e}")))?;
        let scheme = if normalized.scheme() == "https" { "wss" } else { "ws" };
        normalized.set_scheme(scheme).map_err(|()| invalid("bad url"))?;
        let req = WebSocketRequest {
            url: normalized.to_string(),
            headers,
            protocols,
            timeout_ms,
            max_message_bytes: policy.websocket_max_message,
            max_queue_bytes: policy.websocket_receive_queue_bytes,
            max_queue_messages: policy.websocket_receive_queue_messages,
        };
        Ok((req, checked.url))
    }

    pub(crate) async fn websocket_open(
        &self,
        url: String,
        headers: Vec<(String, String)>,
        protocols: Vec<String>,
        timeout_ms: u32,
    ) -> BridgeResult<WsOpened> {
        let (req, check_url) = self.websocket_request(url, headers, protocols, timeout_ms)?;
        let config = self.shared.config_json.lock().unwrap().clone();
        let (permit, generation) = {
            let sockets = self.websockets.lock().unwrap();
            let permit = sockets.slots.clone().try_acquire_owned().map_err(|_| sockets.too_many())?;
            (permit, sockets.generation)
        };
        let offered = req.protocols.clone();
        let (protocol, socket) = tokio::time::timeout(
            Duration::from_millis(u64::from(req.timeout_ms.max(1))),
            self.shared.bridge.websocket_connect(&self.shared.id, req),
        )
        .await
        .map_err(|_| BridgeError::Timeout("WebSocket connect timed out".into()))??;
        if protocol.as_ref().is_some_and(|p| !offered.iter().any(|o| o.eq_ignore_ascii_case(p))) {
            return Err(BridgeError::Unavailable("the server chose a subprotocol that wasn't offered".into()));
        }
        let mut sockets = self.websockets.lock().unwrap();
        if generation != sockets.generation || config != *self.shared.config_json.lock().unwrap() {
            return Err(BridgeError::Denied("WebSocket configuration changed".into()));
        }
        let id = sockets.insert(Entry { _permit: permit, socket, check_url, config, generation })?;
        Ok(WsOpened { id, protocol })
    }

    fn websocket_entry(&self, id: u64) -> BridgeResult<Arc<Mutex<Entry>>> {
        self.websockets
            .lock()
            .unwrap()
            .entries
            .get(&id)
            .cloned()
            .ok_or_else(|| BridgeError::NotFound("WebSocket is closed".into()))
    }

    /// The socket is still this plugin's to use: same config, not closed by a reconfigure, and
    /// the grant and allowlist still let it reach the host.
    fn check_websocket(&self, id: u64, entry: &Entry) -> BridgeResult<()> {
        if entry.config != *self.shared.config_json.lock().unwrap() {
            return Err(BridgeError::Denied("WebSocket configuration changed".into()));
        }
        {
            let sockets = self.websockets.lock().unwrap();
            if entry.generation != sockets.generation || !sockets.entries.contains_key(&id) {
                return Err(BridgeError::Denied("WebSocket was closed or reconfigured".into()));
            }
        }
        self.shared.http_request("GET".into(), entry.check_url.clone(), vec![], None, Some(1))?;
        Ok(())
    }

    fn forget_websocket(&self, id: u64) {
        self.websockets.lock().unwrap().entries.remove(&id);
    }

    pub(crate) async fn websocket_send(&self, id: u64, message: WsMessage) -> BridgeResult<()> {
        if message.len() > self.shared.policy.websocket_max_message {
            return Err(BridgeError::LimitExceeded(format!(
                "WebSocket messages are at most {} bytes",
                self.shared.policy.websocket_max_message
            )));
        }
        let entry = self.websocket_entry(id)?;
        let result = tokio::time::timeout(SEND_TIMEOUT, async {
            let mut socket = entry.lock().await;
            self.check_websocket(id, &socket)?;
            socket.socket.send(message).await
        })
        .await
        .unwrap_or_else(|_| Err(BridgeError::Timeout("WebSocket send timed out".into())));
        if result.is_err() {
            self.forget_websocket(id);
        }
        result
    }

    pub(crate) async fn websocket_receive(&self, id: u64, timeout_ms: u32) -> BridgeResult<Option<WsEvent>> {
        if timeout_ms > MAX_RECEIVE_WAIT_MS {
            return Err(invalid(format!("WebSocket receives wait at most {MAX_RECEIVE_WAIT_MS} ms")));
        }
        let entry = self.websocket_entry(id)?;
        let timeout = Duration::from_millis(u64::from(timeout_ms));
        // The lock wait counts against the same timeout, so a busy socket reads as idle.
        let result = tokio::time::timeout(timeout.max(Duration::from_millis(1)), async {
            let mut socket = entry.lock().await;
            self.check_websocket(id, &socket)?;
            let event = socket.socket.receive(timeout).await?;
            self.check_websocket(id, &socket)?;
            Ok(event)
        })
        .await
        .unwrap_or(Ok(None));
        if result.is_err() || matches!(result, Ok(Some(WsEvent::Closed { .. }))) {
            self.forget_websocket(id);
        }
        result
    }

    /// Close a socket. With `close`, send that close frame first (bounded, best effort);
    /// without (the plugin dropped it), just let it go, which closes it too.
    pub(crate) async fn websocket_close(&self, id: u64, close: Option<(u16, String)>) {
        let Some(entry) = self.websockets.lock().unwrap().entries.remove(&id) else {
            return;
        };
        if let Some((code, reason)) = close
            && let Ok(mut socket) = tokio::time::timeout(Duration::from_secs(1), entry.lock()).await
        {
            socket.socket.close(close_code(code), close_reason(reason)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Grants, HostPolicy};
    use crate::runtime::{HostSide, Shared, TokenBucket};
    use crate::testing::{MemoryBridge, MemoryWebSocket, WsPeer};
    use std::sync::Mutex as StdMutex;

    const URL: &str = "wss://api.example.com/mqtt?X-Amz-Signature=abc";

    fn host(approved: bool, insecure: bool, bridge: Arc<MemoryBridge>) -> Arc<HostSide> {
        let manifest = serde_json::from_value(serde_json::json!({
            "manifest_version": 1, "id": "test.ws", "name": "WS", "version": "1.0.0", "api": "0.2.0",
            "domains": ["ws"], "extensions": ["runewatt:websocket@0.1.0"],
            "capabilities": [{"capability": "network:http", "reason": "Push"}],
            "network": {"allow": ["api.example.com"], "allow_insecure_http": insecure}
        }))
        .unwrap();
        let policy = Arc::new(HostPolicy::default());
        let grants =
            Grants::from_manifest(&manifest, &if approved { vec!["network:http".into()] } else { vec![] }, &policy);
        let shared = Shared {
            id: "test.ws".into(),
            grants,
            policy,
            bridge,
            config_json: StdMutex::new("{}".into()),
            owned: StdMutex::default(),
            mailbox: tokio::sync::mpsc::channel(8).0,
            next_timer: 1.into(),
            stats: Default::default(),
            state_bytes: StdMutex::default(),
            global_state_bytes: Default::default(),
            write_bucket: StdMutex::new(TokenBucket::new(10., 10.)),
            event_bucket: StdMutex::new(TokenBucket::new(10., 10.)),
            log_bucket: StdMutex::new(TokenBucket::new(10., 10.)),
            logs_dropped: Default::default(),
            inflight: Default::default(),
            consecutive_timeouts: Default::default(),
            latency_ewma_ms: Default::default(),
            abort: Default::default(),
            lan: None,
            udp6_owner: Default::default(),
            catalog: Default::default(),
            smtp: Default::default(),
        };
        Arc::new(HostSide::new(Arc::new(shared)))
    }

    /// A bridge whose sockets echo, and the peers of every socket it opened.
    fn echo_bridge() -> (Arc<MemoryBridge>, Arc<StdMutex<Vec<WsPeer>>>) {
        let bridge = MemoryBridge::new();
        let peers = Arc::new(StdMutex::new(vec![]));
        let seen = peers.clone();
        bridge.set_websockets(Arc::new(move |req: &WebSocketRequest| {
            let peer = WsPeer::echo();
            seen.lock().unwrap().push(peer.clone());
            Ok((req.protocols.first().cloned(), Box::new(MemoryWebSocket::new(peer)) as Box<dyn WebSocket>))
        }));
        (bridge, peers)
    }

    async fn open(h: &HostSide, url: &str) -> BridgeResult<WsOpened> {
        h.websocket_open(url.into(), vec![], vec!["mqtt".into()], 1000).await
    }

    #[tokio::test]
    async fn connect_needs_the_http_grant_an_allowed_host_and_wss() {
        let (bridge, _) = echo_bridge();
        assert!(matches!(open(&host(false, false, bridge.clone()), URL).await, Err(BridgeError::Denied(_))));
        let h = host(true, false, bridge.clone());
        for url in [
            "wss://evil.example/mqtt",
            "ws://api.example.com/mqtt",
            "https://api.example.com/mqtt",
            "wss://user:secret@api.example.com/mqtt",
            "wss://api.example.com/mqtt#frag",
            "wss://127.0.0.1/mqtt",
        ] {
            assert!(open(&h, url).await.is_err(), "{url}");
        }
        assert!(bridge.websocket_requests().is_empty(), "nothing refused reached the bridge");
        let opened = open(&h, URL).await.unwrap();
        assert_eq!(opened.protocol.as_deref(), Some("mqtt"));
        let req = &bridge.websocket_requests()[0].1;
        assert_eq!(req.url, URL);
        assert_eq!(req.max_message_bytes, 1 << 20);
        assert!(req.timeout_ms <= 15_000);
        // Plain ws:// follows plain http://: only where the manifest allows insecure HTTP.
        assert!(open(&host(true, true, bridge.clone()), "ws://api.example.com/mqtt").await.is_ok());
    }

    #[tokio::test]
    async fn host_managed_headers_and_bad_subprotocols_are_refused() {
        let (bridge, _) = echo_bridge();
        let h = host(true, false, bridge.clone());
        for name in [
            "Host",
            "Connection",
            "Upgrade",
            "Sec-WebSocket-Key",
            "Sec-WebSocket-Version",
            "Sec-WebSocket-Extensions",
            "Sec-WebSocket-Protocol",
            "Transfer-Encoding",
            "Proxy-Authorization",
            "Bad Name",
        ] {
            let r = h.websocket_open(URL.into(), vec![(name.into(), "x".into())], vec![], 100).await;
            assert!(matches!(r, Err(BridgeError::Invalid(_))), "{name}");
        }
        let r = h.websocket_open(URL.into(), vec![("X-Ok".into(), "a\r\nInjected: 1".into())], vec![], 100).await;
        assert!(r.is_err());
        let many = (0..=MAX_HEADERS).map(|i| (format!("X-{i}"), "v".into())).collect();
        assert!(h.websocket_open(URL.into(), many, vec![], 100).await.is_err());
        for protocols in [vec!["a b".to_string()], vec!["mqtt".into(), "MQTT".into()], vec!["x".repeat(65)]] {
            assert!(h.websocket_open(URL.into(), vec![], protocols, 100).await.is_err());
        }
        // Cookie and authorization headers pass, as they do for HTTP requests.
        let headers = vec![("Cookie".into(), "a=b".into()), ("Authorization".into(), "Bearer t".into())];
        assert!(h.websocket_open(URL.into(), headers, vec![], 100).await.is_ok());
    }

    #[tokio::test]
    async fn messages_flow_and_are_bounded() {
        let (bridge, peers) = echo_bridge();
        let h = host(true, false, bridge);
        let id = open(&h, URL).await.unwrap().id;
        h.websocket_send(id, WsMessage::Binary(vec![1, 2, 3])).await.unwrap();
        h.websocket_send(id, WsMessage::Text("hi".into())).await.unwrap();
        assert_eq!(
            h.websocket_receive(id, 100).await.unwrap(),
            Some(WsEvent::Message(WsMessage::Binary(vec![1, 2, 3])))
        );
        assert_eq!(h.websocket_receive(id, 0).await.unwrap(), Some(WsEvent::Message(WsMessage::Text("hi".into()))));
        assert_eq!(h.websocket_receive(id, 10).await.unwrap(), None);
        assert!(h.websocket_receive(id, 1001).await.is_err());
        let big = WsMessage::Binary(vec![0; (1 << 20) + 1]);
        assert!(matches!(h.websocket_send(id, big).await, Err(BridgeError::LimitExceeded(_))));
        // The server closing is the socket's last event; the handle is gone after it.
        peers.lock().unwrap()[0].push(WsEvent::Closed { code: 1009, reason: "too big".into() });
        assert_eq!(
            h.websocket_receive(id, 100).await.unwrap(),
            Some(WsEvent::Closed { code: 1009, reason: "too big".into() })
        );
        assert!(matches!(h.websocket_receive(id, 0).await, Err(BridgeError::NotFound(_))));
        assert_eq!(peers.lock().unwrap()[0].dropped(), 1);
    }

    #[tokio::test]
    async fn sockets_per_plugin_are_capped_and_close_with_the_instance() {
        let (bridge, peers) = echo_bridge();
        let h = host(true, false, bridge);
        let mut ids = vec![];
        for _ in 0..4 {
            ids.push(open(&h, URL).await.unwrap().id);
        }
        assert!(matches!(open(&h, URL).await, Err(BridgeError::LimitExceeded(_))));
        h.websocket_close(ids[0], Some((4000, "x".repeat(200)))).await;
        let closed = peers.lock().unwrap()[0].closed();
        assert_eq!(closed.map(|(code, reason)| (code, reason.len())), Some((4000, 123)));
        h.websocket_close(ids[1], Some((1006, String::new()))).await;
        assert_eq!(peers.lock().unwrap()[1].closed(), Some((1000, String::new())), "reserved codes become 1000");
        let id = open(&h, URL).await.unwrap().id;
        assert!(id > ids[3], "handles are never reused");
        assert_eq!(h.websockets.lock().unwrap().open_count(), 3);
        drop(h);
        assert!(peers.lock().unwrap().iter().all(|p| p.dropped() == 1), "stopping the plugin closes every socket");
    }

    #[tokio::test]
    async fn reconfiguring_or_changing_config_closes_sockets() {
        let (bridge, peers) = echo_bridge();
        let h = host(true, false, bridge);
        let id = open(&h, URL).await.unwrap().id;
        h.close_websockets();
        assert_eq!(peers.lock().unwrap()[0].dropped(), 1);
        assert!(h.websocket_send(id, WsMessage::Text("old".into())).await.is_err());
        let id = open(&h, URL).await.unwrap().id;
        *h.shared.config_json.lock().unwrap() = "{\"account\":\"new\"}".into();
        assert!(matches!(h.websocket_receive(id, 10).await, Err(BridgeError::Denied(_))));
        assert_eq!(peers.lock().unwrap()[1].dropped(), 1);
    }
}
