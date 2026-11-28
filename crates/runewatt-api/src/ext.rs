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
}

impl WsError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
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
