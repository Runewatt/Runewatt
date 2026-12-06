//! WebSocket command extensions.
//!
//! The HA protocol is implemented in [`crate::ws`]. Commands outside it (Runewatt's own
//! `runewatt/*` namespace, the recorder's `history/*`) are provided by the server through
//! [`WsExtension`]s registered on [`crate::AppState`], so `runewatt-api` stays independent of
//! the plugin runtime.
//!
//! **Every command must be declared** in [`WsExtension::commands`] with the [`Need`] it
//! requires. The dispatcher checks the caller's scopes against that declaration *before*
//! calling the extension, refuses anything undeclared (default deny), and publishes the
//! declarations in `/api/openapi.json` under `x-runewatt-websocket`.

use crate::scope::{Need, ScopeSet};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::task::JoinHandle;

/// Declaration of one WebSocket command (or subscription).
#[derive(Debug, Clone)]
pub struct WsCommandSpec {
    pub name: String,
    pub need: Need,
    pub summary: String,
    /// JSON Schema of the parameters (besides `id` / `type`).
    pub params: Value,
    /// JSON Schema of the `result` (or, for subscriptions, of each event payload).
    pub result: Value,
    pub subscription: bool,
}

impl WsCommandSpec {
    pub fn new(name: impl Into<String>, need: Need, summary: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            need,
            summary: summary.into(),
            params: json!({"type": "object", "properties": {}}),
            result: json!({}),
            subscription: false,
        }
    }
    pub fn params(mut self, schema: Value) -> Self {
        self.params = schema;
        self
    }
    pub fn result(mut self, schema: Value) -> Self {
        self.result = schema;
        self
    }
    pub fn subscription(mut self) -> Self {
        self.subscription = true;
        self
    }
    pub fn as_json(&self) -> Value {
        json!({
            "name": self.name,
            "summary": self.summary,
            "scope": self.need.as_scope_str(),
            "params": self.params,
            "result": self.result,
            "subscription": self.subscription,
        })
    }
}

/// One authenticated command, as received.
#[derive(Debug, Clone)]
pub struct WsRequest {
    pub id: u64,
    /// The full message (`type`, `id` and any parameters).
    pub msg: Value,
    pub user_id: String,
    /// The user is an admin *and* the token holds the `admin` scope.
    pub is_admin: bool,
    /// The token's scopes: use them to filter entity-level data
    /// ([`ScopeSet::can_read_entity`]) — the declared [`Need`] was already checked.
    pub scopes: Arc<ScopeSet>,
    pub token_id: String,
    pub token_name: String,
    /// The connection's principal, for [`WsRequest::context`].
    pub principal: crate::auth::Principal,
    pub activity: Arc<crate::activity::ActivityLog>,
    /// The connection's binary streams, for a command that takes one ([`BinaryHandlers::open`]).
    pub binary: Arc<BinaryHandlers>,
}

/// How many frames a binary stream holds before more are dropped.
pub const BINARY_QUEUE: usize = 64;
/// The largest binary frame taken: half a second of 16 kHz audio. A bigger one ends its stream.
pub const MAX_BINARY_FRAME: usize = 16 << 10;
/// Streams one connection can have open at once. With the two above, at most 8 MiB of audio
/// waits on a connection.
pub const MAX_STREAMS: usize = 8;

/// A connection's binary streams, as HA has them (`stt_binary_handler_id`): a command opens one
/// and tells the client its id; each binary frame starts with an id byte, and a frame with
/// nothing after it ends that stream. Frames for no open stream are dropped. At most [`MAX_STREAMS`] at once.
#[derive(Debug, Default)]
pub struct BinaryHandlers {
    inner: parking_lot::Mutex<Streams>,
}

#[derive(Debug, Default)]
struct Streams {
    /// The last id given out.
    last: u8,
    open: std::collections::HashMap<u8, tokio::sync::mpsc::Sender<Vec<u8>>>,
}

impl BinaryHandlers {
    /// Open a stream: its id, and its frames. Closed when the receiver is dropped, the client
    /// ends it, or the connection closes. None when [`MAX_STREAMS`] are open.
    pub fn open(&self) -> Option<(u8, tokio::sync::mpsc::Receiver<Vec<u8>>)> {
        let mut g = self.inner.lock();
        g.open.retain(|_, tx| !tx.is_closed());
        if g.open.len() >= MAX_STREAMS {
            return None;
        }
        for _ in 0..255 {
            g.last = g.last % 255 + 1;
            let id = g.last;
            if let std::collections::hash_map::Entry::Vacant(e) = g.open.entry(id) {
                let (tx, rx) = tokio::sync::mpsc::channel(BINARY_QUEUE);
                e.insert(tx);
                return Some((id, rx));
            }
        }
        None
    }

    /// A binary frame from the client.
    pub fn frame(&self, data: &[u8]) {
        let Some((&id, rest)) = data.split_first() else { return };
        let mut g = self.inner.lock();
        if rest.is_empty() || rest.len() > MAX_BINARY_FRAME {
            g.open.remove(&id);
            return;
        }
        let closed = g.open.get(&id).is_some_and(|tx| {
            matches!(tx.try_send(rest.to_vec()), Err(tokio::sync::mpsc::error::TrySendError::Closed(_)))
        });
        if closed {
            g.open.remove(&id);
        }
    }
}

impl WsRequest {
    pub fn str(&self, key: &str) -> Option<&str> {
        self.msg.get(key).and_then(Value::as_str)
    }

    /// A new context for a change this command makes on the caller's behalf, recorded in the
    /// activity log as theirs (via WebSocket). Use it instead of `Context::with_user`.
    pub fn context(&self) -> runewatt_core::Context {
        self.activity.context(&self.principal)
    }
}

/// An error result (`code` is one of HA's WebSocket error codes).
#[derive(Debug, Clone)]
pub struct WsError {
    pub code: &'static str,
    pub message: String,
    /// A key a client can translate `message` by, with the values for its `{placeholders}`
    /// (sent as `translation_key` and `translation_placeholders`, as Home Assistant does).
    pub translation: Option<Box<(String, serde_json::Map<String, Value>)>>,
}

impl WsError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), translation: None }
    }
    /// The same error with a key a client can translate it by.
    pub fn translated(mut self, key: impl Into<String>, placeholders: serde_json::Map<String, Value>) -> Self {
        self.translation = Some(Box::new((key.into(), placeholders)));
        self
    }
    pub fn unauthorized() -> Self {
        Self::new("unauthorized", "Unauthorized")
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_format", message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }
}

pub type WsFuture = BoxFuture<'static, Result<Value, WsError>>;

/// Pushes an event payload to the subscriber; returns `false` once the client is gone.
pub type EventSink = Arc<dyn Fn(Value) -> bool + Send + Sync>;

/// Starts a validated subscription. Called after the success `result` has been sent; the
/// returned task is aborted on `unsubscribe_events` or disconnect.
pub type SubscriptionStarter = Box<dyn FnOnce(EventSink) -> JoinHandle<()> + Send>;

pub trait WsExtension: Send + Sync + 'static {
    /// Every command and subscription this extension handles, with its required scope.
    /// Commands not listed here are never dispatched to the extension.
    fn commands(&self) -> Vec<WsCommandSpec>;

    /// Handle a one-shot command. `None` means "not mine".
    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture>;

    /// Validate a subscription command. `None` means "not mine".
    fn subscribe(&self, _ty: &str, _req: &WsRequest) -> Option<Result<SubscriptionStarter, WsError>> {
        None
    }
}

#[cfg(test)]
mod binary_tests {
    use super::*;

    #[test]
    fn binary_frames_reach_their_stream_until_it_ends() {
        let h = BinaryHandlers::default();
        let (a, mut ra) = h.open().unwrap();
        let (b, mut rb) = h.open().unwrap();
        assert_ne!(a, b);
        h.frame(&[a, 1, 2]);
        h.frame(&[b, 3]);
        h.frame(&[99, 4]);
        h.frame(&[]);
        assert_eq!(ra.try_recv().unwrap(), [1, 2]);
        assert_eq!(rb.try_recv().unwrap(), [3]);
        // Just the id ends it.
        h.frame(&[a]);
        assert!(matches!(ra.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)));
        // Ended and dropped streams free their ids; MAX_STREAMS can be open at once.
        drop(rb);
        let open: Vec<_> = std::iter::from_fn(|| h.open()).collect();
        assert_eq!(open.len(), MAX_STREAMS);
        assert!(open.iter().all(|(id, _)| *id != 0));
        drop(open);
        assert!(h.open().is_some(), "freed ones come back");
        // Ids go round 1 to 255, never 0.
        let ids: Vec<u8> = (0..600).map(|_| h.open().unwrap().0).collect();
        assert!(ids.iter().all(|id| *id != 0));
        // A frame too big for audio ends its stream.
        let (c, mut rc) = h.open().unwrap();
        h.frame(&[&[c][..], &vec![0; MAX_BINARY_FRAME + 1]].concat());
        assert!(matches!(rc.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)));
    }
}
