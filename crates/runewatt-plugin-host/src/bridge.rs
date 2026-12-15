//! The seam between the plugin runtime and the rest of Runewatt.
//!
//! `runewatt-plugin-host` never touches the state machine, event bus or service
//! registry directly. Every effect a plugin has on the home goes through a
//! [`HostBridge`], *after* the plugin host has checked the plugin's
//! capabilities. `runewatt-server` implements the bridge on top of `runewatt-core`;
//! [`crate::testing::MemoryBridge`] implements it in memory for tests.
//!
//! In the other direction, the server calls into a running plugin through the
//! [`PluginHandler`] it receives in [`HostBridge::plugin_started`].

use async_trait::async_trait;

/// Bytes charged per storage key on top of key and value length, so many tiny keys can't
/// cost the host far more memory than the quota says (review L2).
pub const STORAGE_KEY_OVERHEAD: u64 = 64;
/// Storage key prefix reserved for host data (LAN pins and keystore). Plugins can't read, write
/// or list it: the plugin host refuses it, and so must a bridge (defense in depth).
pub const RESERVED_STORAGE_PREFIX: &str = "__runewatt";
/// Where a plugin's persistent `runewatt:lan` state (TLS pins, keystore, listener ports) lives,
/// for bridges that keep it beside the plugin's own keys.
pub const LAN_STATE_KEY: &str = "__runewatt_lan/state";
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::mpsc;

tokio::task_local! {
    /// (plugin id, the call it acts for) while an async host call of that plugin runs.
    static CALL_CONTEXT: (String, Option<Context>);
}

/// The incoming call `plugin_id`'s host call is made on behalf of, when the host knows it
/// better than the ambient [`HostBridge::call_started`] state can.
///
/// `None`: no override, use the ambient state. `Some(None)`: the plugin acted on its own
/// (ignore the ambient state). `Some(Some(ctx))`: on behalf of the call with `ctx`.
///
/// Async plugins have several calls in flight, so the ambient per-plugin context is only
/// right while the guest is running inside one call's scope. An async host call keeps the
/// scope it started in across its awaits through this override. Bridges that link contexts
/// (logbook "caused by", loop protection) should check it before the ambient state. It
/// answers only for the plugin that made the call, so code that runs inside that call on
/// behalf of another plugin still sees that plugin's own state.
pub fn call_context_override(plugin_id: &str) -> Option<Option<Context>> {
    CALL_CONTEXT.try_with(|(p, c)| (p == plugin_id).then(|| c.clone())).ok().flatten()
}

/// Run `f` with [`call_context_override`] returning `Some(ctx)` for `plugin_id`.
pub(crate) async fn in_call_context<F: Future>(plugin_id: &str, ctx: Option<Context>, f: F) -> F::Output {
    CALL_CONTEXT.scope((plugin_id.to_owned(), ctx), f).await
}

/// Home Assistant context.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub id: String,
    pub parent_id: Option<String>,
    pub user_id: Option<String>,
}

/// A device as a plugin describes it. Fields added after contract 0.1 are `serde(default)`
/// and left empty by older contract versions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub identifiers: Vec<String>,
    pub name: String,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub sw_version: Option<String>,
    pub hw_version: Option<String>,
    pub suggested_area: Option<String>,
    /// `("mac", "aa:bb:...")` and similar (0.2+).
    #[serde(default)]
    pub connections: Vec<(String, String)>,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default)]
    pub serial_number: Option<String>,
    /// One of the plugin's own identifiers for the parent device (0.2+).
    #[serde(default)]
    pub via_device: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityDescription {
    pub domain: String,
    pub unique_id: String,
    pub name: Option<String>,
    pub device_class: Option<String>,
    pub icon: Option<String>,
    pub unit_of_measurement: Option<String>,
    pub state_class: Option<String>,
    pub supported_features: u32,
    pub entity_category: Option<String>,
    pub device: Option<DeviceInfo>,
    /// False: register disabled until the user enables it (0.2+).
    #[serde(default = "yes")]
    pub enabled_by_default: bool,
    /// Extra HA entity-description fields (0.2+ `extra`), already parsed and reduced to the
    /// keys in [`ENTITY_EXTRA_KEYS`].
    #[serde(default)]
    pub extra: serde_json::Map<String, Value>,
}

fn yes() -> bool {
    true
}

/// `entity-description.extra` keys the host applies. Others are dropped (and logged once).
pub const ENTITY_EXTRA_KEYS: &[&str] = &["translation_key", "force_update", "resolve_tracker_location"];

impl EntityDescription {
    /// A description with only the required fields set.
    pub fn new(domain: impl Into<String>, unique_id: impl Into<String>) -> Self {
        EntityDescription {
            domain: domain.into(),
            unique_id: unique_id.into(),
            name: None,
            device_class: None,
            icon: None,
            unit_of_measurement: None,
            state_class: None,
            supported_features: 0,
            entity_category: None,
            device: None,
            enabled_by_default: true,
            extra: Default::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateUpdate {
    pub state: String,
    /// Always a JSON object.
    pub attributes: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityState {
    pub entity_id: String,
    pub state: String,
    pub attributes: Value,
    pub last_changed: String,
    pub last_updated: String,
    pub context: Context,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub event_type: String,
    pub data: Value,
    pub origin: String,
    pub time_fired: String,
    pub context: Context,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResponseMode {
    None,
    Optional,
    Only,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceDescription {
    pub domain: String,
    pub service: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub fields_schema: Option<Value>,
    pub response: ResponseMode,
}

/// The server's language and regional settings, for `runewatt:locale` (no coordinates).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocaleInfo {
    /// BCP 47, e.g. "fr-CA".
    pub language: String,
    /// `true` for US customary units, `false` for metric.
    pub us_customary: bool,
    /// IANA, e.g. "Europe/Paris".
    pub time_zone: String,
    /// ISO 4217, e.g. "EUR".
    pub currency: String,
    /// ISO 3166-1 alpha-2, e.g. "FR".
    pub country: Option<String>,
}

impl Default for LocaleInfo {
    fn default() -> Self {
        LocaleInfo {
            language: "en".into(),
            us_customary: false,
            time_zone: "UTC".into(),
            currency: "EUR".into(),
            country: None,
        }
    }
}

/// The largest part a `runewatt:backup` plugin reads or writes at once: the largest HTTP
/// request body a plugin may send ([`crate::HostPolicy::http_max_request_body`]'s default).
pub const BACKUP_PART_MAX: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceCall {
    pub domain: String,
    pub service: String,
    /// Always a JSON object.
    pub data: Value,
    pub target_entity_ids: Vec<String>,
    pub return_response: bool,
    pub context: Option<Context>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// Already clamped by host policy.
    pub timeout_ms: u32,
    /// Max response body the bridge should read (larger → `LimitExceeded`).
    pub max_response_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What a `runewatt:media-relay` address plays: an http(s) `url` and credential `headers`
/// that never leave the server, reached through the plugin's `lan:http` grants (`local`) or
/// its `network:http` allowlist.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSource {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub local: bool,
}

impl std::fmt::Debug for MediaSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaSource").field("local", &self.local).finish_non_exhaustive()
    }
}

/// A bounded response body. Reads are cancellation-safe: dropping a pending
/// read must not consume bytes. None is EOF; empty data means idle timeout.
#[async_trait]
pub trait HttpStream: Send + Sync {
    async fn read(&mut self, max_bytes: usize, timeout: std::time::Duration) -> BridgeResult<Option<Vec<u8>>>;
}

/// An outbound WebSocket the host has already allowlisted (`runewatt:websocket`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSocketRequest {
    /// `wss://` (or `ws://` where the plugin may use plain `http://`).
    pub url: String,
    /// Extra request headers, already checked against the host-managed ones.
    pub headers: Vec<(String, String)>,
    /// Offered subprotocols (`Sec-WebSocket-Protocol`).
    pub protocols: Vec<String>,
    /// Bound on connect, TLS and the upgrade handshake. Already clamped by host policy.
    pub timeout_ms: u32,
    /// Largest message either way; a larger received one closes the socket (1009).
    pub max_message_bytes: usize,
    /// Received data the bridge buffers for the plugin; overflowing it closes the socket (1008).
    pub max_queue_bytes: usize,
    /// Received messages the bridge buffers for the plugin.
    pub max_queue_messages: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
}

impl WsMessage {
    pub fn len(&self) -> usize {
        match self {
            WsMessage::Text(t) => t.len(),
            WsMessage::Binary(b) => b.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WsEvent {
    Message(WsMessage),
    /// The socket's last event: the close code (1006 when it was lost without one) and reason.
    Closed {
        code: u16,
        reason: String,
    },
}

/// An open WebSocket. The bridge answers pings and buffers received messages up to the
/// request's bounds. Dropping it closes the connection and stops any task behind it.
#[async_trait]
pub trait WebSocket: Send + Sync {
    async fn send(&mut self, message: WsMessage) -> BridgeResult<()>;
    /// The next event, or `None` if none arrived within `timeout`. Cancellation-safe: dropping
    /// a pending receive loses nothing.
    async fn receive(&mut self, timeout: std::time::Duration) -> BridgeResult<Option<WsEvent>>;
    /// Send a close frame (best effort, bounded) and stop.
    async fn close(&mut self, code: u16, reason: String);
}

/// A blocking byte stream to a mail server (`runewatt:smtp`). The SMTP session (TLS
/// included) runs on top of it in the plugin host, on a blocking thread.
pub trait SmtpStream: std::io::Read + std::io::Write + Send {
    /// Bound each following read and write (`None`: unbounded).
    fn set_timeout(&mut self, timeout: Option<std::time::Duration>) -> std::io::Result<()>;
}

impl SmtpStream for std::net::TcpStream {
    fn set_timeout(&mut self, timeout: Option<std::time::Duration>) -> std::io::Result<()> {
        self.set_read_timeout(timeout)?;
        self.set_write_timeout(timeout)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// Errors surfaced to plugins as `host-error` (never traps).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum BridgeError {
    #[error("permission denied: {0}")]
    Denied(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// Took too long (contract 0.2+ `error.timeout`).
    #[error("timed out: {0}")]
    Timeout(String),
    /// A valid request the target can't do (contract 0.2+ `error.unsupported`). Reported to
    /// HA clients as a validation error, like HA's `ServiceNotSupported`.
    #[error("not supported: {0}")]
    Unsupported(String),
    #[error("internal: {0}")]
    Internal(String),
}

pub type BridgeResult<T> = Result<T, BridgeError>;

/// Why a plugin stopped (for UI / repairs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopReason {
    /// Stopped or reloaded on request.
    Requested,
    /// Trapped, timed out, or failed init. The manager may restart it.
    Failed(String),
}

/// Implemented by the plugin host; called by the server to deliver service
/// calls to a running plugin.
///
/// The server must route here:
/// * calls to services the plugin registered (`<own domain>.<service>`), and
/// * *entity* service calls (e.g. `climate.set_temperature`) whose targets
///   include entities the plugin owns — with `target_entity_ids` filtered to
///   the plugin's entities — just as HA routes entity services to the owning
///   integration.
#[async_trait]
pub trait PluginHandler: Send + Sync {
    async fn handle_service_call(&self, call: ServiceCall) -> BridgeResult<Option<Value>>;
}

/// What a plugin is allowed to ask of the home, after capability checks.
///
/// All methods take the calling plugin's id so the implementation can
/// attribute changes (context.user_id / integration) and enforce ownership a
/// second time (defense in depth). Implementations must be cheap to call
/// concurrently from many plugins.
#[async_trait]
pub trait HostBridge: Send + Sync + 'static {
    /// The plugin instance is up. Keep `handler` to route service calls to it.
    async fn plugin_started(&self, plugin_id: &str, handler: Arc<dyn PluginHandler>) -> BridgeResult<()>;

    /// The plugin instance is gone. Mark its entities `unavailable`, unregister
    /// its services and drop its event subscriptions. On restart the plugin
    /// re-registers (same unique ids → same entity ids).
    async fn plugin_stopped(&self, plugin_id: &str, reason: StopReason);

    /// The plugin's actor started handling a routed service call with `context`. Calls are
    /// handled one at a time, so this is the context of every host call the plugin makes
    /// until [`HostBridge::call_finished`]. (Async plugins: the guest is inside that call's
    /// scope; an async host call that outlives the scope carries it in
    /// [`call_context_override`], which takes precedence.)
    fn call_started(&self, _plugin_id: &str, _context: Option<Context>) {}

    /// The call announced by [`HostBridge::call_started`] finished.
    fn call_finished(&self, _plugin_id: &str) {}

    /// Register an entity or re-attach to an existing registry entry with the
    /// same (plugin, unique_id). Returns the entity_id. Must fail with
    /// `Conflict` if the unique id belongs to another plugin.
    async fn register_entity(
        &self,
        plugin_id: &str,
        desc: EntityDescription,
        initial: StateUpdate,
    ) -> BridgeResult<String>;

    async fn set_state(&self, plugin_id: &str, entity_id: &str, update: StateUpdate) -> BridgeResult<()>;

    async fn remove_entity(&self, plugin_id: &str, entity_id: &str) -> BridgeResult<()>;

    /// `runewatt:scan`: the LAN hosts the server's most recent network scan (and mDNS browse)
    /// matched to this plugin's own manifest `discovery` patterns. Must be cheap: answered
    /// from what the server already knows, never by scanning. The plugin host checks the
    /// grant and keeps LAN addresses only.
    async fn scan_matches(&self, _plugin_id: &str) -> BridgeResult<Vec<runewatt_lan::ScanMatch>> {
        Ok(vec![])
    }

    /// Remove own registry entries absent from a complete inventory, including entries
    /// from earlier server sessions. Validate all kept IDs before removing anything.
    async fn reconcile_inventory(&self, _plugin_id: &str, _keep: &[String]) -> BridgeResult<()> {
        Err(BridgeError::Unsupported("inventory reconciliation is unavailable".into()))
    }

    /// `runewatt:media-relay`: an address speakers can fetch `source` from, for `ttl` (the
    /// plugin host checked the arguments and the plugin's grants for the source). The bridge
    /// fetches the source under the same grants, checked again on each fetch.
    async fn media_relay_publish(
        &self,
        _plugin_id: &str,
        _source: MediaSource,
        _ttl: std::time::Duration,
        _suffix: &str,
    ) -> BridgeResult<String> {
        Err(BridgeError::Unsupported("this server has no media relay".into()))
    }

    /// Stop serving an address [`Self::media_relay_publish`] gave `plugin_id`; `None` stops
    /// all of them (the plugin was reconfigured). Stopping a plugin stops them too.
    async fn media_relay_revoke(&self, _plugin_id: &str, _url: Option<&str>) {}

    /// An entity's state, for `plugin_id`. The host checked that the plugin owns the entity or
    /// may read it; a bridge should check again.
    async fn get_state(&self, plugin_id: &str, entity_id: &str) -> BridgeResult<Option<EntityState>>;

    async fn fire_event(&self, plugin_id: &str, event_type: &str, data: Value) -> BridgeResult<()>;

    /// Subscribe to an event type (`*` = all). Dropping the receiver ends the
    /// subscription. The bridge should use a bounded channel and drop events
    /// for slow plugins rather than block the bus.
    async fn subscribe_events(&self, plugin_id: &str, event_type: &str) -> BridgeResult<mpsc::Receiver<Event>>;

    async fn register_service(&self, plugin_id: &str, desc: ServiceDescription) -> BridgeResult<()>;

    async fn call_service(&self, plugin_id: &str, call: ServiceCall) -> BridgeResult<Option<Value>>;

    async fn storage_get(&self, plugin_id: &str, key: &str) -> BridgeResult<Option<Vec<u8>>>;
    async fn storage_set(&self, plugin_id: &str, key: &str, value: Vec<u8>) -> BridgeResult<()>;
    async fn storage_delete(&self, plugin_id: &str, key: &str) -> BridgeResult<()>;
    async fn storage_list(&self, plugin_id: &str, prefix: &str) -> BridgeResult<Vec<String>>;
    /// Total bytes (keys + values) used by the plugin, for quota checks.
    async fn storage_usage(&self, plugin_id: &str) -> BridgeResult<u64>;

    /// The plugin's saved `runewatt:lan` state (TLS pins, keystore with its private keys,
    /// listener ports). Host data: the plugin never sees it. A bridge that refuses the
    /// reserved storage keys must implement both of these on its own store.
    async fn lan_state_get(&self, plugin_id: &str) -> BridgeResult<Option<Vec<u8>>> {
        self.storage_get(plugin_id, LAN_STATE_KEY).await
    }
    async fn lan_state_set(&self, plugin_id: &str, state: Vec<u8>) -> BridgeResult<()> {
        self.storage_set(plugin_id, LAN_STATE_KEY, state).await
    }

    /// Perform an HTTP request the host has already allowlisted. The bridge
    /// must not follow redirects (return 3xx to the plugin) so the allowlist
    /// can't be bypassed, and must cap the body at `max_response_bytes`.
    async fn http_fetch(&self, plugin_id: &str, req: HttpRequest) -> BridgeResult<HttpResponse>;

    /// Open a GET body without buffering it. Apply the ordinary HTTP network
    /// policy, never follow redirects, and cap cumulative response bytes.
    async fn http_stream(
        &self,
        _plugin_id: &str,
        _req: HttpRequest,
    ) -> BridgeResult<(HttpResponse, Box<dyn HttpStream>)> {
        Err(BridgeError::Unsupported("HTTP streams are not supported by this host".into()))
    }

    /// Open an outbound WebSocket the host has already allowlisted. Apply the ordinary HTTP
    /// network policy (public addresses only, pinned to the checked address, verified TLS),
    /// treat any upgrade answer but 101 as an error (no redirects) and bound messages and the
    /// receive buffer by the request. Returns the subprotocol the server chose.
    async fn websocket_connect(
        &self,
        _plugin_id: &str,
        _req: WebSocketRequest,
    ) -> BridgeResult<(Option<String>, Box<dyn WebSocket>)> {
        Err(BridgeError::Unsupported("WebSockets are not supported by this host".into()))
    }

    /// Open a TCP connection to an internet mail server (`runewatt:smtp`) the host has already
    /// allowlisted. Apply the ordinary HTTP network policy: `host` must be in the plugin's
    /// `network.allow`, resolve to public addresses only, and the connection goes to one of
    /// those addresses (pinned: no second lookup). No proxy. The host runs TLS on top.
    async fn smtp_connect(
        &self,
        _plugin_id: &str,
        _host: &str,
        _port: u16,
        _timeout: std::time::Duration,
    ) -> BridgeResult<Box<dyn SmtpStream>> {
        Err(BridgeError::Unsupported("email is not supported by this host".into()))
    }

    /// How mail server certificates are verified: the platform verifier, as for plugin HTTPS.
    fn smtp_tls(&self) -> BridgeResult<Arc<rustls::ClientConfig>> {
        Err(BridgeError::Unsupported("email is not supported by this host".into()))
    }

    /// `runewatt:backup` `read`: `len` bytes from `offset` of the backup `transfer` puts, if
    /// that transfer is `plugin_id`'s and in progress. The host checked the grant and that
    /// `len` is at most [`BACKUP_PART_MAX`].
    async fn backup_read(&self, _plugin_id: &str, _transfer: &str, _offset: u64, _len: u32) -> BridgeResult<Vec<u8>> {
        Err(BridgeError::NotFound("this server keeps no backups with plugins".into()))
    }

    /// `runewatt:backup` `write`: the next part of the backup `transfer` brings back, which
    /// must start where the last one ended.
    async fn backup_write(&self, _plugin_id: &str, _transfer: &str, _offset: u64, _data: Vec<u8>) -> BridgeResult<()> {
        Err(BridgeError::NotFound("this server keeps no backups with plugins".into()))
    }

    /// The server's locale settings (`runewatt:locale`). The host translates with the
    /// plugin's own catalog, so this is all a bridge supplies.
    fn locale(&self) -> LocaleInfo {
        LocaleInfo::default()
    }

    fn log(&self, plugin_id: &str, level: LogLevel, message: &str) {
        match level {
            LogLevel::Trace => tracing::trace!(plugin = plugin_id, "{message}"),
            LogLevel::Debug => tracing::debug!(plugin = plugin_id, "{message}"),
            LogLevel::Info => tracing::info!(plugin = plugin_id, "{message}"),
            LogLevel::Warn => tracing::warn!(plugin = plugin_id, "{message}"),
            LogLevel::Error => tracing::error!(plugin = plugin_id, "{message}"),
        }
    }
}
