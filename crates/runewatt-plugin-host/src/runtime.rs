//! Per-plugin store state and the version-independent host logic.
//!
//! The WIT-versioned modules (`v0_1`, later `v0_2`, ...) only convert types and send a
//! [`HostCall`] through the store's [`Link`] to [`HostSide`], so every API version enforces the
//! same capability checks, all on the server side of a future process boundary.

use crate::bridge::*;
use crate::host_call::{CallScope, EntityStateText, HostCall, HostReply, Link};
use crate::lan_ops::{self, LanOp, LanReply};
use crate::policy::{Grants, HostPolicy, is_ident};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskCx, Poll};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use wasmtime::StoreLimits;
use wasmtime::component::ResourceTable;
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

/// Messages delivered to a plugin's actor.
pub(crate) enum Msg {
    Event(Event),
    ServiceCall(ServiceCall, oneshot::Sender<BridgeResult<Option<Value>>>),
    Timer(u64),
    Stop(oneshot::Sender<()>),
    Reload(oneshot::Sender<()>),
    /// A new (validated) config: offered to `on-config-changed` (0.2+), else a reload.
    Reconfigure(String, oneshot::Sender<()>),
}

/// Fixed host cost charged per entity on top of its attributes (registry entry, state
/// struct, timestamps, context, decorations).
pub(crate) const ENTITY_OVERHEAD: usize = 512;

/// Per-plugin data that survives instance restarts.
pub(crate) struct Shared {
    pub id: String,
    pub grants: Grants,
    pub policy: Arc<HostPolicy>,
    pub bridge: Arc<dyn HostBridge>,
    /// The validated user config passed to `init` (replaced by `PluginManager::set_config`).
    pub config_json: Mutex<String>,
    /// Entity ids this plugin registered (ownership for update/remove).
    pub owned: Mutex<HashSet<String>>,
    pub mailbox: mpsc::Sender<Msg>,
    /// Timer ids are unique across instance restarts so a stale timer message
    /// from a crashed instance is never delivered to its replacement.
    pub next_timer: std::sync::atomic::AtomicU64,
    /// Live resource accounting (memory, busy time, restarts) for the UI.
    pub stats: Arc<PluginStats>,
    /// Estimated host heap pinned by each owned entity's current state (review H1,
    /// gate H1-a: an estimate of the parsed `Value` tree, not JSON text length).
    pub state_bytes: Mutex<HashMap<String, usize>>,
    /// The same, summed over **all** plugins (shared with every other plugin).
    pub global_state_bytes: Arc<std::sync::atomic::AtomicUsize>,
    /// Rate limit for entity registrations and state writes.
    pub write_bucket: Mutex<TokenBucket>,
    /// Rate limit for fired events (gate N2).
    pub event_bucket: Mutex<TokenBucket>,
    /// Rate limit for log lines (gate L-9).
    pub log_bucket: Mutex<TokenBucket>,
    /// Log lines dropped by the rate limit since the last one that got through.
    pub logs_dropped: std::sync::atomic::AtomicU64,
    /// Service calls delivered but not yet answered (bounded, see `max_inflight_calls`).
    pub inflight: Inflight,
    /// Routed service calls that missed their deadline in a row; reset by an answer that
    /// took less than half the deadline.
    pub consecutive_timeouts: std::sync::atomic::AtomicU32,
    /// Moving average of routed-call answer latency in ms (gate L-2).
    pub latency_ewma_ms: std::sync::atomic::AtomicU64,
    /// Signals the actor to abandon the instance (treated as a crash).
    pub abort: tokio::sync::Notify,
    /// `runewatt:lan` state (sockets, pins, keystore), present only when the manifest declares
    /// the extension. Its sockets are closed whenever a new instance starts.
    pub lan: Option<Arc<Mutex<runewatt_lan::LanSession>>>,
    pub(crate) udp6_owner: Mutex<std::sync::Weak<Mutex<crate::udp_ipv6::Owner>>>,
    /// The plugin's translation files, for `runewatt:locale` `translate`.
    pub catalog: runewatt_pkg::i18n::Catalog,
    /// `runewatt:smtp` sessions: one at a time, within the policy's hourly budget.
    pub(crate) smtp: crate::smtp::host::Budget,
}

pub(crate) fn lan_err(e: runewatt_lan::LanError) -> BridgeError {
    use runewatt_lan::LanError as L;
    match e {
        L::Denied(m) => BridgeError::Denied(m),
        L::NotFound(m) => BridgeError::NotFound(m),
        L::Invalid(m) => BridgeError::Invalid(m),
        L::Conflict(m) => BridgeError::Conflict(m),
        L::LimitExceeded(m) => BridgeError::LimitExceeded(m),
        L::Unavailable(m) => BridgeError::Unavailable(m),
        L::Unsupported(m) => BridgeError::Unsupported(m),
        L::Internal(m) => BridgeError::Internal(m),
    }
}

/// Lock a LAN session, recovering from a panic in an earlier call.
pub(crate) fn lock_lan(lan: &Mutex<runewatt_lan::LanSession>) -> std::sync::MutexGuard<'_, runewatt_lan::LanSession> {
    lan.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Escape control characters (newlines, carriage returns, ANSI escapes, ...) as `\u{..}` and
/// truncate to `max` bytes on a char boundary.
pub(crate) fn sanitize_log(message: &str, max: usize) -> String {
    let mut out = String::with_capacity(message.len().min(max) + 8);
    for c in message.chars() {
        if out.len() >= max {
            out.push('…');
            break;
        }
        if c.is_control() {
            use std::fmt::Write;
            let _ = write!(out, "\\u{{{:x}}}", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

/// A classic token bucket: `rate` tokens per second, at most `burst` saved up.
#[derive(Debug)]
pub(crate) struct TokenBucket {
    tokens: f64,
    rate: f64,
    burst: f64,
    last: std::time::Instant,
}

impl TokenBucket {
    pub fn new(rate: f64, burst: f64) -> Self {
        TokenBucket { tokens: burst, rate, burst, last: std::time::Instant::now() }
    }

    /// Take one token if available.
    pub fn take(&mut self) -> bool {
        let now = std::time::Instant::now();
        self.tokens = (self.tokens + now.duration_since(self.last).as_secs_f64() * self.rate).min(self.burst);
        self.last = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Resource counters a plugin accumulates. Cheap atomics, read by
/// [`crate::PluginManager::stats`].
#[derive(Debug, Default)]
pub struct PluginStats {
    /// Current linear-memory bytes of the live instance (sum of memories).
    pub mem_bytes: std::sync::atomic::AtomicU64,
    /// Total wall-clock time spent inside export calls (ns).
    pub busy_ns: std::sync::atomic::AtomicU64,
    /// Export calls made (init/event/service/timer).
    pub calls: std::sync::atomic::AtomicU64,
    /// Instance crashes since load.
    pub crashes: std::sync::atomic::AtomicU64,
    /// Host bytes pinned by this plugin's entity states (see `max_state_bytes_total`).
    pub state_bytes: std::sync::atomic::AtomicU64,
    /// State writes refused by the rate limiter or the state budget.
    pub writes_refused: std::sync::atomic::AtomicU64,
    /// Service calls that missed their deadline (counted towards health).
    pub call_timeouts: std::sync::atomic::AtomicU64,
}

/// `StoreLimits` plus memory accounting.
///
/// `StoreLimits::memory_size` applies to each linear memory on its own, and a
/// component may contain several core modules (or use multi-memory), so the
/// cap the user approved is enforced here on the **sum** of all memories of
/// the store (review M6).
pub(crate) struct TrackedLimits {
    inner: StoreLimits,
    stats: Arc<PluginStats>,
    /// Bytes currently allocated across all linear memories of this store.
    total: usize,
    /// The plugin's memory cap (all memories together).
    cap: usize,
}

impl wasmtime::ResourceLimiter for TrackedLimits {
    fn memory_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>) -> wasmtime::Result<bool> {
        let delta = desired.saturating_sub(current);
        if self.total.saturating_add(delta) > self.cap {
            // Same behavior as StoreLimits with trap_on_grow_failure: trap, don't return -1.
            wasmtime::bail!(
                "forcing trap when growing memory: plugin memory limit of {} bytes exceeded (all memories together)",
                self.cap
            );
        }
        let ok = self.inner.memory_growing(current, desired, maximum)?;
        if ok {
            self.total += delta;
            self.stats.mem_bytes.store(self.total as u64, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(ok)
    }
    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.inner.memory_grow_failed(error)
    }
    fn table_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>) -> wasmtime::Result<bool> {
        self.inner.table_growing(current, desired, maximum)
    }
    fn table_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.inner.table_grow_failed(error)
    }
    fn instances(&self) -> usize {
        self.inner.instances()
    }
    fn tables(&self) -> usize {
        self.inner.tables()
    }
    fn memories(&self) -> usize {
        self.inner.memories()
    }
}

const CLOCK_RES_NS: u64 = 1_000_000;

/// Wall clock rounded down to 1 ms.
struct CoarseWall;

impl wasmtime_wasi::HostWallClock for CoarseWall {
    fn resolution(&self) -> Duration {
        Duration::from_nanos(CLOCK_RES_NS)
    }
    fn now(&self) -> Duration {
        let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        Duration::from_millis(d.as_millis() as u64)
    }
}

/// Monotonic clock rounded down to 1 ms.
struct CoarseMono(std::time::Instant);

impl wasmtime_wasi::HostMonotonicClock for CoarseMono {
    fn resolution(&self) -> u64 {
        CLOCK_RES_NS
    }
    fn now(&self) -> u64 {
        let ns = self.0.elapsed().as_nanos() as u64;
        ns - ns % CLOCK_RES_NS
    }
}

/// Keeps the tail of the guest's stdout/stderr so panics show up in failure
/// reasons. Never errors (a full pipe would make Rust guests abort).
#[derive(Clone, Default)]
pub(crate) struct OutputTail(Arc<Mutex<Vec<u8>>>);

const TAIL_BYTES: usize = 8 * 1024;

impl OutputTail {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).trim().to_string()
    }
}

impl tokio::io::AsyncWrite for OutputTail {
    fn poll_write(self: Pin<&mut Self>, _cx: &mut TaskCx<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        let mut v = self.0.lock().unwrap();
        v.extend_from_slice(buf);
        if v.len() > TAIL_BYTES {
            let cut = v.len() - TAIL_BYTES;
            v.drain(..cut);
        }
        Poll::Ready(Ok(buf.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _cx: &mut TaskCx<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut TaskCx<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// Forward LAN audit lines to the plugin log (not subject to the plugin's own log rate
/// limit: these are the host's records) and persist changed LAN state.
pub(crate) async fn flush_lan(
    shared: &Shared,
    logs: Vec<(runewatt_lan::LogLevel, String)>,
    state: Option<runewatt_lan::LanState>,
) {
    for (level, msg) in logs {
        let level = match level {
            runewatt_lan::LogLevel::Debug => LogLevel::Debug,
            runewatt_lan::LogLevel::Info => LogLevel::Info,
            runewatt_lan::LogLevel::Warn => LogLevel::Warn,
            runewatt_lan::LogLevel::Error => LogLevel::Error,
        };
        let msg = sanitize_log(&msg, shared.policy.max_log_len);
        tracing::info!(plugin = %shared.id, "lan: {msg}");
        shared.bridge.log(&shared.id, level, &msg);
    }
    if let Some(state) = state {
        match serde_json::to_vec(&state) {
            Ok(bytes) => {
                if let Err(e) = shared.bridge.lan_state_set(&shared.id, bytes).await {
                    tracing::warn!(plugin = %shared.id, "could not save LAN state: {e}");
                }
            }
            Err(e) => tracing::warn!(plugin = %shared.id, "could not encode LAN state: {e}"),
        }
    }
}

/// The `T` in `Store<T>`: one per instance. This is the store side of the plugin's host calls:
/// it reaches the plugin's grants, the bridge and the LAN session only through `link`, as a
/// plugin worker will (docs/process-isolation.md).
///
/// What stays here, and why: the WASI context (coarse clocks, random, the output tail) and the
/// resource table are the guest's own and grant nothing; the memory limiter counts this store's
/// memories (a worker reports the total back); `inflight` and `current_call` belong to the
/// async world, which worker mode refuses.
pub(crate) struct PluginState {
    pub wasi: WasiCtx,
    pub table: ResourceTable,
    pub limits: TrackedLimits,
    pub output: OutputTail,
    /// The contract version `host.info` reports (the sync and async worlds share it).
    pub api_version: &'static str,
    /// The way to the server side ([`HostSide`]).
    pub link: Link,
    /// Async world: incoming service calls in flight, by context id. `call-scope.enter` only
    /// accepts these, so a plugin can't borrow a context it was never given.
    pub inflight: HashMap<String, Context>,
    /// Async world: the call the guest said it is working on (`call-scope.enter`).
    pub current_call: Option<Context>,
}

impl WasiView for PluginState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}

impl PluginState {
    /// `memory_bytes` is the plugin's memory cap (all memories together); `stats` gets the
    /// limiter's count.
    pub fn new(link: Link, memory_bytes: usize, stats: Arc<PluginStats>) -> Self {
        let output = OutputTail::default();
        let wasi = WasiCtx::builder()
            // Coarse clocks (1 ms) blunt timing side channels; sleeping still works but is
            // bounded by the call deadlines (review L7).
            .wall_clock(CoarseWall)
            .monotonic_clock(CoarseMono(std::time::Instant::now()))
            // No preopened directories, no env vars, no args, no sockets.
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false)
            .stdout(wasmtime_wasi::cli::AsyncStdoutStream::new(4096, output.clone()))
            .stderr(wasmtime_wasi::cli::AsyncStdoutStream::new(4096, output.clone()))
            .build();
        let limits = wasmtime::StoreLimitsBuilder::new()
            .memory_size(memory_bytes)
            .memories(4)
            .instances(64)
            .tables(16)
            .table_elements(100_000)
            .trap_on_grow_failure(true)
            .build();
        let limits = TrackedLimits { inner: limits, stats, total: 0, cap: memory_bytes };
        PluginState {
            wasi,
            table: ResourceTable::new(),
            limits,
            output,
            api_version: crate::v0_2::API_VERSION,
            link,
            inflight: HashMap::new(),
            current_call: None,
        }
    }
}

/// The server side of one instance's host calls: every check, and the server resources the
/// instance holds (its timers and subscriptions, beside the plugin's [`Shared`]). The store side
/// reaches it only through a [`Link`], as [`HostCall`]s ([`HostSide::handle`]); the actor uses
/// it directly to deliver timers. Dropping it, with the instance, stops those tasks.
pub(crate) struct HostSide {
    pub shared: Arc<Shared>,
    tasks: Mutex<Tasks>,
    pub(crate) http_streams: Mutex<crate::http_stream::Streams>,
    pub(crate) websockets: Mutex<crate::websocket::Sockets>,
    pub(crate) udp6: Arc<Mutex<crate::udp_ipv6::Owner>>,
}

/// An instance's background tasks and warnings. Locked briefly, never across an `await`.
#[derive(Default)]
struct Tasks {
    timers: HashMap<u64, JoinHandle<()>>,
    /// Plugin-chosen timer names (0.2+) and the timer each one currently runs as.
    timer_keys: HashMap<String, u64>,
    /// Event type -> (entity filter, forwarding task).
    subscriptions: HashMap<String, (Vec<String>, JoinHandle<()>)>,
    /// Forwarding tasks behind `stream<event>` subscriptions (async world).
    streams: Vec<JoinHandle<()>>,
    /// Warnings already logged for this instance (see [`HostSide::note_once`]).
    noted: HashSet<String>,
}

impl Tasks {
    /// Room for one more subscription of any kind?
    fn subscription_slot(&mut self, max: usize) -> BridgeResult<()> {
        self.streams.retain(|t| !t.is_finished());
        if self.subscriptions.len() + self.streams.len() >= max {
            return Err(BridgeError::LimitExceeded("too many subscriptions".into()));
        }
        Ok(())
    }

    fn cancel_timer(&mut self, id: u64) {
        if let Some(h) = self.timers.remove(&id) {
            h.abort();
        }
    }

    fn cancel_timer_key(&mut self, key: &str) {
        if let Some(id) = self.timer_keys.remove(key) {
            self.cancel_timer(id);
        }
    }
}

impl Drop for HostSide {
    fn drop(&mut self) {
        self.close_udp6();
        let tasks = self.tasks.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        for (_, t) in tasks.timers.drain() {
            t.abort();
        }
        for (_, (_, s)) in tasks.subscriptions.drain() {
            s.abort();
        }
        for s in tasks.streams.drain(..) {
            s.abort();
        }
    }
}

fn denied(m: impl Into<String>) -> BridgeError {
    BridgeError::Denied(m.into())
}
fn invalid(m: impl Into<String>) -> BridgeError {
    BridgeError::Invalid(m.into())
}

fn parse_object_max(what: &str, json: &str, max: usize) -> BridgeResult<Value> {
    if json.len() > max {
        return Err(BridgeError::LimitExceeded(format!("{what} JSON is larger than {max} bytes")));
    }
    let v: Value = serde_json::from_str(json).map_err(|e| invalid(format!("{what} is not valid JSON: {e}")))?;
    if !v.is_object() {
        return Err(invalid(format!("{what} must be a JSON object")));
    }
    Ok(v)
}

/// Check a subscription request: event type, grant, entity filter.
pub fn check_subscription(grants: &Grants, event_type: &str, entity_ids: &[String]) -> BridgeResult<()> {
    if event_type != "*" && !is_ident(event_type) {
        return Err(invalid(format!("bad event type {event_type:?}")));
    }
    if !grants.can_subscribe(event_type) {
        return Err(denied(format!("subscribing to {event_type} requires events:subscribe:{event_type}")));
    }
    if entity_ids.len() > MAX_SUBSCRIPTION_FILTERS {
        return Err(invalid(format!("at most {MAX_SUBSCRIPTION_FILTERS} entity patterns per subscription")));
    }
    if let Some(bad) = entity_ids
        .iter()
        .find(|p| p.is_empty() || p.len() > 255 || p.chars().any(|c| c.is_whitespace() || c.is_control()))
    {
        return Err(invalid(format!("bad entity pattern {bad:?}")));
    }
    Ok(())
}

/// Entity patterns one subscription may carry (0.2 `subscription.entity-ids`).
pub const MAX_SUBSCRIPTION_FILTERS: usize = 64;
/// Longest timer name (0.2 `timers.schedule`).
pub const MAX_TIMER_KEY: usize = 128;
/// Most entries one `entities.update-many` call may carry.
pub const MAX_UPDATE_BATCH: usize = 256;

/// Pump one bus subscription into `deliver` until it returns false (receiver gone).
/// State events only reach plugins that own or may read the entity (review M5; the server
/// filters too), and a non-empty `entity_ids` keeps only events whose `data.entity_id`
/// matches one of the patterns.
async fn forward_events(
    mut rx: mpsc::Receiver<Event>,
    shared: Arc<Shared>,
    entity_ids: Vec<String>,
    mut deliver: impl FnMut(Event) -> bool + Send + 'static,
) {
    while let Some(ev) = rx.recv().await {
        let eid = ev.data.get("entity_id").and_then(Value::as_str);
        if matches!(ev.event_type.as_str(), "state_changed" | "state_reported") {
            let eid = eid.unwrap_or_default();
            if !shared.owned.lock().unwrap().contains(eid) && !shared.grants.can_read(eid) {
                continue;
            }
        }
        if !entity_ids.is_empty() {
            let Some(eid) = eid else { continue };
            if !entity_ids.iter().any(|p| runewatt_pkg::glob_match(p, eid)) {
                continue;
            }
        }
        if !deliver(ev) {
            break;
        }
    }
}

/// Largest `entity-description.extra` object accepted (0.2+).
const MAX_EXTRA_BYTES: usize = 4096;

impl HostSide {
    pub fn new(shared: Arc<Shared>) -> Self {
        shared.invalidate_udp6_owner(true);
        let udp6 = Arc::new(Mutex::new(crate::udp_ipv6::Owner::default()));
        *shared.udp6_owner.lock().unwrap() = Arc::downgrade(&udp6);
        let websockets = Mutex::new(crate::websocket::Sockets::new(shared.policy.websocket_max_sockets));
        HostSide { shared, tasks: Mutex::default(), http_streams: Mutex::default(), websockets, udp6 }
    }

    /// Run one host call from the store side.
    pub async fn handle(&self, call: HostCall) -> HostReply {
        use HostCall as C;
        use HostReply as R;
        let r = match call {
            C::EntityRegister { desc, extra, state, attributes } => {
                self.entity_register(*desc, extra, state, attributes).await.map(R::Text)
            }
            C::EntityUpdate { entity_id, state, attributes } => {
                self.entity_update(entity_id, state, attributes).await.map(|()| R::Done)
            }
            C::InventoryReconcile { keep } => self.inventory_reconcile(keep).await.map(|()| R::Done),
            C::ScanMatches => self.shared.scan_matches().await.map(R::Lan),
            C::MediaRelayPublish { source, ttl_s, suffix } => {
                self.media_relay_publish(source, ttl_s, suffix).await.map(R::Text)
            }
            C::MediaRelayRevoke { url } => {
                self.shared.bridge.media_relay_revoke(&self.shared.id, Some(&url)).await;
                Ok(R::Done)
            }
            C::HttpStreamOpen { url, headers, timeout_ms } => {
                self.http_stream_open(url, headers, timeout_ms).await.map(R::TimerId)
            }
            C::HttpStreamHead { id } => self.http_stream_head(id).await.map(R::Http),
            C::HttpStreamRead { id, max_bytes, timeout_ms } => {
                self.http_stream_read(id, max_bytes, timeout_ms).await.map(R::MaybeBytes)
            }
            C::HttpStreamClose { id } => {
                self.http_streams.lock().unwrap().entries.remove(&id);
                Ok(R::Done)
            }
            C::WebSocketOpen { .. }
            | C::WebSocketSend { .. }
            | C::WebSocketReceive { .. }
            | C::WebSocketClose { .. } => self.websocket_call(call).await,
            C::Smtp { server, mail } => Ok(R::Smtp(self.smtp(server, mail).await)),
            C::EntityRemove { entity_id } => self.entity_remove(entity_id).await.map(|()| R::Done),
            C::EntityGet { entity_id } => {
                self.entity_get(entity_id).await.map(|s| R::Entity(s.map(EntityStateText::from)))
            }
            C::EventFire { event_type, data } => self.event_fire(event_type, data).await.map(|()| R::Done),
            C::EventSubscribe { event_type, entity_ids } => {
                self.event_subscribe(event_type, entity_ids).await.map(|()| R::Done)
            }
            C::EventUnsubscribe { event_type } => {
                self.event_unsubscribe(&event_type);
                Ok(R::Done)
            }
            C::ServiceRegister { domain, service, name, description, fields_schema, response } => {
                match fields_schema.map(|s| serde_json::from_str(&s)).transpose() {
                    Ok(fields_schema) => {
                        let desc = ServiceDescription { domain, service, name, description, fields_schema, response };
                        self.service_register(desc).await.map(|()| R::Done)
                    }
                    Err(e) => Err(invalid(format!("fields-schema: {e}"))),
                }
            }
            C::ServiceCall { domain, service, target_entity_ids, return_response, data, scope } => {
                let call = ServiceCall {
                    domain,
                    service,
                    data: Value::Null,
                    target_entity_ids,
                    return_response,
                    context: None,
                };
                let r = match scope {
                    CallScope::Ambient => self.shared.service_call(call, data).await,
                    // Async world: keep the scope the guest made the call in, across its awaits.
                    CallScope::Pinned(ctx) => {
                        in_call_context(&self.shared.id, ctx, self.shared.service_call(call, data)).await
                    }
                };
                r.map(|v| R::MaybeText(v.map(|v| v.to_string())))
            }
            C::StorageGet { key } => self.storage_get(key).await.map(R::MaybeBytes),
            C::StorageSet { key, value } => self.storage_set(key, value).await.map(|()| R::Done),
            C::StorageDelete { key } => self.storage_delete(key).await.map(|()| R::Done),
            C::StorageList { prefix } => self.storage_list(prefix).await.map(R::Strings),
            C::Log { level, message } => {
                self.log(level, message);
                Ok(R::Done)
            }
            C::Config => Ok(R::Text(self.config())),
            C::Capabilities => Ok(R::Strings(self.granted_capabilities())),
            C::TimerTimeout { delay_ms } => self.timer_timeout(delay_ms).map(R::TimerId),
            C::TimerInterval { period_ms } => self.timer_interval(period_ms).map(R::TimerId),
            C::TimerCancel { id } => {
                self.timer_cancel(id);
                Ok(R::Done)
            }
            C::TimerSchedule { key, delay_ms, repeat_ms } => {
                self.timer_schedule(key, delay_ms, repeat_ms).map(|()| R::Done)
            }
            C::TimerCancelKey { key } => {
                self.timer_cancel_key(&key);
                Ok(R::Done)
            }
            C::HttpFetch { method, url, headers, body, timeout_ms } => {
                self.shared.http_fetch(method, url, headers, body, timeout_ms).await.map(R::Http)
            }
            C::Locale => Ok(R::Locale(self.bridge().locale())),
            C::Translate { language, key, args } => Ok(R::Text(self.translate(language, &key, &args))),
            C::Lan(op) if op.is_udp6() => self.udp6_op(op).await.map(R::Lan),
            C::Lan(op) => self.shared.lan_op(op).await.map(R::Lan),
            C::BackupRead { transfer, offset, len } => {
                self.backup_read(&transfer, offset, len).await.map(|b| R::MaybeBytes(Some(b)))
            }
            C::BackupWrite { transfer, offset, data } => {
                self.backup_write(&transfer, offset, data).await.map(|()| R::Done)
            }
            C::CallStarted { context } => {
                self.bridge().call_started(self.id(), Some(context));
                Ok(R::Done)
            }
            C::CallFinished => {
                self.bridge().call_finished(self.id());
                Ok(R::Done)
            }
            // The worker connection opens these itself (`ipc/remote_async.rs`): a stream is a
            // channel kept open, not one reply.
            C::EventStream { .. } => Err(BridgeError::Internal("an event stream can't be opened here".into())),
        };
        r.unwrap_or_else(R::Error)
    }

    fn id(&self) -> &str {
        &self.shared.id
    }
    fn bridge(&self) -> &Arc<dyn HostBridge> {
        &self.shared.bridge
    }
    fn policy(&self) -> &HostPolicy {
        &self.shared.policy
    }
    fn grants(&self) -> &Grants {
        &self.shared.grants
    }
    fn owns(&self, entity_id: &str) -> bool {
        self.shared.owned.lock().unwrap().contains(entity_id)
    }

    fn parse_object_max(&self, what: &str, json: &str, max: usize) -> BridgeResult<Value> {
        parse_object_max(what, json, max)
    }

    fn check_state(&self, update: &StateUpdate) -> BridgeResult<()> {
        if update.state.chars().count() > self.policy().max_state_len {
            return Err(invalid(format!("state longer than {} characters", self.policy().max_state_len)));
        }
        Ok(())
    }

    fn check_text(&self, what: &str, v: Option<&String>) -> BridgeResult<()> {
        match v {
            Some(t) if t.chars().count() > self.policy().max_text_len => {
                Err(invalid(format!("{what} longer than {} characters", self.policy().max_text_len)))
            }
            _ => Ok(()),
        }
    }

    /// Parse plugin attributes JSON and price it in host heap (gate H1-a).
    fn parse_attributes(&self, json: &str) -> BridgeResult<(Value, usize)> {
        let v = self.parse_object_max("attributes", json, self.policy().max_attributes_bytes)?;
        let (cost, nodes) = crate::memcost::json_cost(&v);
        if nodes > self.policy().max_attributes_nodes {
            self.shared.stats.writes_refused.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Err(BridgeError::LimitExceeded(format!(
                "attributes have {nodes} JSON values (max {})",
                self.policy().max_attributes_nodes
            )));
        }
        if cost > self.policy().max_attributes_cost {
            self.shared.stats.writes_refused.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Err(BridgeError::LimitExceeded(format!(
                "attributes would take ~{cost} bytes of host memory (max {})",
                self.policy().max_attributes_cost
            )));
        }
        Ok((v, cost))
    }

    /// Rate limit + per-plugin and global state budgets (review H1, gate H1-a). `cost` is
    /// the estimated heap of the parsed attributes. Returns the entity's new charge.
    fn charge_write(&self, entity_id: Option<&str>, update: &StateUpdate, cost: usize) -> BridgeResult<usize> {
        use std::sync::atomic::Ordering::Relaxed;
        let stats = &self.shared.stats;
        if !self.shared.write_bucket.lock().unwrap().take() {
            stats.writes_refused.fetch_add(1, Relaxed);
            return Err(BridgeError::LimitExceeded(format!(
                "state write rate limit ({} per second) exceeded",
                self.policy().state_writes_per_sec
            )));
        }
        let new = ENTITY_OVERHEAD + update.state.len() + cost;
        let sizes = self.shared.state_bytes.lock().unwrap();
        let total: usize = sizes.values().sum();
        let old = entity_id.and_then(|e| sizes.get(e).copied()).unwrap_or(0);
        if total - old + new > self.policy().max_state_bytes_total {
            stats.writes_refused.fetch_add(1, Relaxed);
            return Err(BridgeError::LimitExceeded(format!(
                "entity state budget of {} bytes for this plugin exceeded",
                self.policy().max_state_bytes_total
            )));
        }
        let global = self.shared.global_state_bytes.load(Relaxed);
        // Growth within the plugin's own floor is never refused for global reasons, so a few
        // plugins at their caps can't starve the rest (v0.2-rerun L-B).
        let after = total - old + new;
        if new > old
            && after > self.policy().state_bytes_floor
            && global + (new - old) > self.policy().max_state_bytes_global
        {
            stats.writes_refused.fetch_add(1, Relaxed);
            return Err(BridgeError::LimitExceeded(format!(
                "entity state budget of {} bytes for all plugins exceeded",
                self.policy().max_state_bytes_global
            )));
        }
        Ok(new)
    }

    fn record_bytes(&self, entity_id: &str, bytes: Option<usize>) {
        use std::sync::atomic::Ordering::Relaxed;
        let mut sizes = self.shared.state_bytes.lock().unwrap();
        let old = match bytes {
            Some(b) => sizes.insert(entity_id.to_owned(), b),
            None => sizes.remove(entity_id),
        }
        .unwrap_or(0);
        let new = bytes.unwrap_or(0);
        if new >= old {
            self.shared.global_state_bytes.fetch_add(new - old, Relaxed);
        } else {
            self.shared.global_state_bytes.fetch_sub(old - new, Relaxed);
        }
        let total: usize = sizes.values().sum();
        self.shared.stats.state_bytes.store(total as u64, Relaxed);
    }

    /// `entity-description.extra`: a small JSON object, reduced to the keys the host applies.
    fn entity_extra(&self, extra: Option<String>) -> BridgeResult<serde_json::Map<String, Value>> {
        let Some(text) = extra else { return Ok(Default::default()) };
        if text.len() > MAX_EXTRA_BYTES {
            return Err(invalid(format!("extra is larger than {MAX_EXTRA_BYTES} bytes")));
        }
        let Value::Object(mut map) = serde_json::from_str(&text).map_err(|e| invalid(format!("extra: {e}")))? else {
            return Err(invalid("extra must be a JSON object"));
        };
        if map.get("force_update").is_some_and(|v| !v.is_boolean()) {
            return Err(invalid("extra.force_update must be a boolean"));
        }
        if map.get("resolve_tracker_location").is_some_and(|v| !v.is_boolean()) {
            return Err(invalid("extra.resolve_tracker_location must be a boolean"));
        }
        let unknown: Vec<String> = map.keys().filter(|k| !ENTITY_EXTRA_KEYS.contains(&k.as_str())).cloned().collect();
        if !unknown.is_empty() {
            self.note_once(format!("entity extra: this host ignores {}", unknown.join(", ")));
            map.retain(|k, _| ENTITY_EXTRA_KEYS.contains(&k.as_str()));
        }
        Ok(map)
    }

    // ------------------------------------------------------------ entities

    /// `extra` is the guest's `entity-description.extra` text (0.2+); `desc.extra` is replaced
    /// by what of it the host applies.
    pub async fn entity_register(
        &self,
        desc: EntityDescription,
        extra: Option<String>,
        state: String,
        attrs: String,
    ) -> BridgeResult<String> {
        let mut desc = desc;
        desc.extra = self.entity_extra(extra)?;
        if !is_ident(&desc.domain) {
            return Err(invalid(format!("bad entity domain {:?}", desc.domain)));
        }
        if !self.grants().may_create_entity(&desc.domain) {
            return Err(denied(format!(
                "creating {} entities requires declaring \"{}\" in the manifest's entity_domains (declared: {:?})",
                desc.domain,
                desc.domain,
                self.grants().entity_domains
            )));
        }
        if desc.unique_id.is_empty() || desc.unique_id.len() > 255 {
            return Err(invalid("unique-id must be 1..=255 bytes"));
        }
        for (what, v) in [
            ("name", desc.name.as_ref()),
            ("device_class", desc.device_class.as_ref()),
            ("icon", desc.icon.as_ref()),
            ("unit_of_measurement", desc.unit_of_measurement.as_ref()),
            ("state_class", desc.state_class.as_ref()),
            ("entity_category", desc.entity_category.as_ref()),
        ] {
            self.check_text(what, v)?;
        }
        if let Some(d) = &desc.device {
            if d.identifiers.len() > 16 || d.identifiers.iter().any(|i| i.len() > 255) {
                return Err(invalid("device identifiers: at most 16, each at most 255 bytes"));
            }
            for (what, v) in [
                ("device name", Some(&d.name)),
                ("manufacturer", d.manufacturer.as_ref()),
                ("model", d.model.as_ref()),
                ("sw_version", d.sw_version.as_ref()),
                ("hw_version", d.hw_version.as_ref()),
                ("suggested_area", d.suggested_area.as_ref()),
                ("model_id", d.model_id.as_ref()),
                ("serial_number", d.serial_number.as_ref()),
                ("via_device", d.via_device.as_ref()),
            ] {
                self.check_text(what, v)?;
            }
        }
        let (attributes, cost) = self.parse_attributes(&attrs)?;
        let update = StateUpdate { state, attributes };
        self.check_state(&update)?;
        let bytes = self.charge_write(None, &update, cost)?;
        // Names in the server language (docs/localization.md): `@common.` references
        // resolved, and a missing name taken from the translation of `translation_key`.
        // Done here, not in the bridge, so every bridge sees the same names.
        let lang = self.bridge().locale().language;
        let key = desc.extra.get("translation_key").and_then(Value::as_str);
        desc.name = match (desc.name.as_deref(), key) {
            (Some(n), _) => Some(runewatt_pkg::i18n::text(n, &lang)),
            (None, Some(k)) => self.shared.catalog.text(&lang, &["entity", &desc.domain, k, "name"], None, &[]),
            (None, None) => None,
        };
        if let Some(d) = desc.device.as_mut() {
            d.name = runewatt_pkg::i18n::text(&d.name, &lang);
        }
        let entity_id = self.bridge().register_entity(self.id(), desc, update).await?;
        let over = {
            let mut owned = self.shared.owned.lock().unwrap();
            let over = !owned.contains(&entity_id) && owned.len() >= self.policy().max_entities;
            if !over {
                owned.insert(entity_id.clone());
            }
            over
        };
        if over {
            let _ = self.bridge().remove_entity(self.id(), &entity_id).await;
            return Err(BridgeError::LimitExceeded(format!("max {} entities per plugin", self.policy().max_entities)));
        }
        self.record_bytes(&entity_id, Some(bytes));
        Ok(entity_id)
    }

    pub async fn entity_update(&self, entity_id: String, state: String, attrs: String) -> BridgeResult<()> {
        if !self.owns(&entity_id) {
            return Err(denied(format!(
                "{entity_id} is not owned by this plugin (call a service to control other entities)"
            )));
        }
        let (attributes, cost) = self.parse_attributes(&attrs)?;
        let update = StateUpdate { state, attributes };
        self.check_state(&update)?;
        let bytes = self.charge_write(Some(&entity_id), &update, cost)?;
        self.bridge().set_state(self.id(), &entity_id, update).await?;
        self.record_bytes(&entity_id, Some(bytes));
        Ok(())
    }

    async fn inventory_reconcile(&self, keep: Vec<String>) -> BridgeResult<()> {
        if keep.len() > 4096 {
            return Err(BridgeError::LimitExceeded("inventory exceeds 4096 entries".into()));
        }
        let mut unique = HashSet::new();
        for id in &keep {
            if !self.owns(id) {
                return Err(denied("inventory must contain only entities registered by this instance"));
            }
            if !unique.insert(id.clone()) {
                return Err(invalid("inventory contains duplicate entities"));
            }
        }
        self.bridge().reconcile_inventory(self.id(), &keep).await?;
        let removed: Vec<_> = self.shared.owned.lock().unwrap().difference(&unique).cloned().collect();
        self.shared.owned.lock().unwrap().retain(|id| unique.contains(id));
        for id in removed {
            self.record_bytes(&id, None);
        }
        Ok(())
    }

    pub async fn entity_remove(&self, entity_id: String) -> BridgeResult<()> {
        if !self.owns(&entity_id) {
            return Err(denied(format!("{entity_id} is not owned by this plugin")));
        }
        self.bridge().remove_entity(self.id(), &entity_id).await?;
        self.shared.owned.lock().unwrap().remove(&entity_id);
        self.record_bytes(&entity_id, None);
        Ok(())
    }

    pub async fn entity_get(&self, entity_id: String) -> BridgeResult<Option<EntityState>> {
        if !self.owns(&entity_id) && !self.grants().can_read(&entity_id) {
            return Err(denied(format!("reading {entity_id} requires entities:read:<pattern>")));
        }
        self.bridge().get_state(self.id(), &entity_id).await
    }

    // ------------------------------------------------------------ events

    pub async fn event_fire(&self, event_type: String, data: String) -> BridgeResult<()> {
        if !is_ident(&event_type) {
            return Err(invalid(format!("bad event type {event_type:?}")));
        }
        if !self.grants().can_fire(&event_type) {
            return Err(denied(format!(
                "firing {event_type} requires events:fire:{event_type} (own-domain events are free)"
            )));
        }
        // Gate N2: events fan out to every subscriber (including slow WebSocket clients), so
        // they are size-capped, priced in host heap, and rate-limited per plugin.
        let data = self.parse_object_max("event data", &data, self.policy().max_event_bytes)?;
        let (cost, _) = crate::memcost::json_cost(&data);
        if cost > 4 * self.policy().max_event_bytes {
            return Err(BridgeError::LimitExceeded(format!("event data would take ~{cost} bytes of host memory")));
        }
        if !self.shared.event_bucket.lock().unwrap().take() {
            return Err(BridgeError::LimitExceeded(format!(
                "event rate limit: {} per second",
                self.policy().event_fires_per_sec
            )));
        }
        self.bridge().fire_event(self.id(), &event_type, data).await
    }

    /// Subscribe, or change the entity filter of an existing subscription. Events arrive
    /// through the mailbox as `on-event` calls. 0.1 passes no filter.
    pub async fn event_subscribe(&self, event_type: String, entity_ids: Vec<String>) -> BridgeResult<()> {
        check_subscription(self.grants(), &event_type, &entity_ids)?;
        {
            let mut tasks = self.tasks.lock().unwrap();
            match tasks.subscriptions.get(&event_type) {
                Some((filter, _)) if *filter == entity_ids => return Ok(()),
                Some(_) => {}
                None => tasks.subscription_slot(self.policy().max_subscriptions)?,
            }
        }
        let rx = self.bridge().subscribe_events(self.id(), &event_type).await?;
        let mailbox = self.shared.mailbox.clone();
        let id = self.id().to_string();
        let task = tokio::spawn(forward_events(rx, self.shared.clone(), entity_ids.clone(), move |ev| {
            // Never block the bus on a slow plugin: drop instead.
            match mailbox.try_send(Msg::Event(ev)) {
                Err(mpsc::error::TrySendError::Full(_)) => {
                    tracing::warn!(plugin = %id, "mailbox full, dropping event");
                    true
                }
                Err(mpsc::error::TrySendError::Closed(_)) => false,
                Ok(()) => true,
            }
        }));
        // Changing a filter: the new task is live before the old one stops.
        if let Some((_, old)) = self.tasks.lock().unwrap().subscriptions.insert(event_type, (entity_ids, task)) {
            old.abort();
        }
        Ok(())
    }

    pub fn event_unsubscribe(&self, event_type: &str) {
        if let Some((_, t)) = self.tasks.lock().unwrap().subscriptions.remove(event_type) {
            t.abort();
        }
    }

    /// A subscription delivered as a channel instead of `on-event` calls (the async world's
    /// `stream<event>`): same limit, checks and filtering. Its forwarding task counts against
    /// the limit, ends when the receiver is dropped and dies with the instance. A full channel
    /// drops the event rather than stalling the bus.
    pub async fn event_stream(
        &self,
        event_type: String,
        entity_ids: Vec<String>,
    ) -> BridgeResult<mpsc::Receiver<Event>> {
        self.tasks.lock().unwrap().subscription_slot(self.policy().max_subscriptions)?;
        check_subscription(self.grants(), &event_type, &entity_ids)?;
        let rx = self.bridge().subscribe_events(self.id(), &event_type).await?;
        let (tx, out) = mpsc::channel(self.policy().mailbox.max(1));
        let id = self.id().to_string();
        let task = tokio::spawn(forward_events(rx, self.shared.clone(), entity_ids, move |ev| match tx.try_send(ev) {
            Err(mpsc::error::TrySendError::Full(_)) => {
                tracing::warn!(plugin = %id, "event stream full, dropping event");
                true
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
            Ok(()) => true,
        }));
        self.tasks.lock().unwrap().streams.push(task);
        Ok(out)
    }

    // ------------------------------------------------------------ services

    pub async fn service_register(&self, desc: ServiceDescription) -> BridgeResult<()> {
        if !self.grants().owns_domain(&desc.domain) {
            return Err(denied(format!(
                "services can only be registered under the plugin's own domains {:?}",
                self.grants().domains
            )));
        }
        if !is_ident(&desc.service) {
            return Err(invalid(format!("bad service name {:?}", desc.service)));
        }
        self.check_text("service name", desc.name.as_ref())?;
        if desc.description.as_ref().is_some_and(|d| d.chars().count() > 4 * self.policy().max_text_len) {
            return Err(invalid("service description too long"));
        }
        if let Some(schema) = &desc.fields_schema
            && serde_json::to_vec(schema).map(|v| v.len()).unwrap_or(usize::MAX) > self.policy().max_schema_bytes
        {
            return Err(BridgeError::LimitExceeded(format!(
                "fields-schema larger than {} bytes",
                self.policy().max_schema_bytes
            )));
        }
        // Shown in the server language: the plugin's `services.<service>.*` translations win,
        // then the registered text (which may itself be an `@common.` reference).
        let lang = self.bridge().locale().language;
        let mut desc = desc;
        for (key, text) in [("name", &mut desc.name), ("description", &mut desc.description)] {
            let fallback = text.as_deref().map(|t| runewatt_pkg::i18n::text(t, &lang));
            *text = self.shared.catalog.text(&lang, &["services", &desc.service, key], fallback.as_deref(), &[]);
        }
        self.bridge().register_service(self.id(), desc).await
    }

    // ------------------------------------------------------------ storage

    fn check_key(key: &str) -> BridgeResult<()> {
        if key.is_empty() || key.len() > 256 {
            return Err(invalid("storage key must be 1..=256 bytes"));
        }
        if key.starts_with(RESERVED_STORAGE_PREFIX) {
            return Err(invalid(format!(
                "storage keys starting with {RESERVED_STORAGE_PREFIX} are reserved for the host"
            )));
        }
        Ok(())
    }

    pub async fn storage_get(&self, key: String) -> BridgeResult<Option<Vec<u8>>> {
        Self::check_key(&key)?;
        self.bridge().storage_get(self.id(), &key).await
    }

    pub async fn storage_set(&self, key: String, value: Vec<u8>) -> BridgeResult<()> {
        Self::check_key(&key)?;
        if value.len() > self.policy().max_storage_value {
            return Err(BridgeError::LimitExceeded("value too large".into()));
        }
        let used = self.bridge().storage_usage(self.id()).await?;
        let old = self
            .bridge()
            .storage_get(self.id(), &key)
            .await?
            .map(|v| (v.len() + key.len()) as u64 + STORAGE_KEY_OVERHEAD)
            .unwrap_or(0);
        let new = used.saturating_sub(old) + (key.len() + value.len()) as u64 + STORAGE_KEY_OVERHEAD;
        if new > self.grants().storage_bytes {
            return Err(BridgeError::LimitExceeded(format!(
                "storage quota of {} bytes exceeded",
                self.grants().storage_bytes
            )));
        }
        self.bridge().storage_set(self.id(), &key, value).await
    }

    pub async fn storage_delete(&self, key: String) -> BridgeResult<()> {
        Self::check_key(&key)?;
        self.bridge().storage_delete(self.id(), &key).await
    }

    pub async fn storage_list(&self, prefix: String) -> BridgeResult<Vec<String>> {
        let mut keys = self.bridge().storage_list(self.id(), &prefix).await?;
        keys.retain(|k| !k.starts_with(RESERVED_STORAGE_PREFIX));
        Ok(keys)
    }

    // ------------------------------------------------------------ log / config

    pub fn log(&self, level: LogLevel, message: String) {
        use std::sync::atomic::Ordering::Relaxed;
        // Gate L-9: rate-limit per plugin, and escape control characters so a plugin can't
        // forge whole log lines (`\n2026-… INFO runewatt_api: …`) or terminal escapes.
        if !self.shared.log_bucket.lock().unwrap().take() {
            self.shared.logs_dropped.fetch_add(1, Relaxed);
            return;
        }
        let dropped = self.shared.logs_dropped.swap(0, Relaxed);
        let mut msg = sanitize_log(&message, self.policy().max_log_len);
        if dropped > 0 {
            msg = format!("({dropped} earlier lines dropped by the log rate limit) {msg}");
        }
        self.bridge().log(self.id(), level, &msg);
    }

    pub fn config(&self) -> String {
        self.shared.config_json.lock().unwrap().clone()
    }

    /// `runewatt:backup`: only with the `backups:store` grant, a part at a time.
    fn backup_check(&self, transfer: &str, len: usize) -> BridgeResult<()> {
        if !self.grants().capabilities.contains(&runewatt_pkg::Capability::BackupsStore) {
            return Err(BridgeError::Denied("keeping backups requires backups:store".into()));
        }
        if transfer.is_empty() || transfer.len() > 64 {
            return Err(BridgeError::NotFound("no such transfer".into()));
        }
        if len > BACKUP_PART_MAX {
            return Err(BridgeError::Invalid(format!("a part is at most {BACKUP_PART_MAX} bytes")));
        }
        Ok(())
    }

    async fn backup_read(&self, transfer: &str, offset: u64, len: u32) -> BridgeResult<Vec<u8>> {
        self.backup_check(transfer, len as usize)?;
        self.bridge().backup_read(self.id(), transfer, offset, len).await
    }

    async fn backup_write(&self, transfer: &str, offset: u64, data: Vec<u8>) -> BridgeResult<()> {
        self.backup_check(transfer, data.len())?;
        self.bridge().backup_write(self.id(), transfer, offset, data).await
    }

    /// `runewatt:locale` `translate` and `translate-in`: from the plugin's own catalog, in
    /// `language` if it names one, else in the server language.
    fn translate(&self, language: Option<String>, key: &str, args: &[(String, String)]) -> String {
        let lang = language
            .as_deref()
            .and_then(runewatt_pkg::i18n::normalize_language)
            .unwrap_or_else(|| self.bridge().locale().language);
        runewatt_pkg::i18n::translate(&self.shared.catalog, &lang, key, args)
    }

    // ------------------------------------------------------------ timers

    fn add_timer(&self, tasks: &mut Tasks, delay: Duration, period: Option<Duration>) -> BridgeResult<u64> {
        tasks.timers.retain(|_, h| !h.is_finished());
        let timers = &tasks.timers;
        tasks.timer_keys.retain(|_, id| timers.contains_key(id));
        if tasks.timers.len() >= self.policy().max_timers {
            return Err(BridgeError::LimitExceeded(format!("max {} active timers", self.policy().max_timers)));
        }
        let id = self.shared.next_timer.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mailbox = self.shared.mailbox.clone();
        let handle = tokio::spawn(async move {
            match period {
                Some(period) => {
                    let mut iv = tokio::time::interval_at(tokio::time::Instant::now() + delay, period);
                    iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    loop {
                        iv.tick().await;
                        match mailbox.try_send(Msg::Timer(id)) {
                            Err(mpsc::error::TrySendError::Closed(_)) => break,
                            _ => continue, // Full: skip this tick
                        }
                    }
                }
                None => {
                    tokio::time::sleep(delay).await;
                    let _ = mailbox.send(Msg::Timer(id)).await;
                }
            }
        });
        tasks.timers.insert(id, handle);
        Ok(id)
    }

    fn check_period(&self, period_ms: u64) -> BridgeResult<Duration> {
        let p = Duration::from_millis(period_ms);
        if p < self.policy().min_timer_period {
            return Err(invalid(format!("interval must be at least {:?}", self.policy().min_timer_period)));
        }
        Ok(p)
    }

    /// 0.1: a one-shot timer with a host-chosen id.
    pub fn timer_timeout(&self, delay_ms: u64) -> BridgeResult<u64> {
        self.add_timer(&mut self.tasks.lock().unwrap(), Duration::from_millis(delay_ms.max(1)), None)
    }

    /// 0.1: a repeating timer with a host-chosen id.
    pub fn timer_interval(&self, period_ms: u64) -> BridgeResult<u64> {
        let p = self.check_period(period_ms)?;
        self.add_timer(&mut self.tasks.lock().unwrap(), p, Some(p))
    }

    /// 0.1: cancel by id.
    pub fn timer_cancel(&self, id: u64) {
        self.tasks.lock().unwrap().cancel_timer(id);
    }

    /// 0.2+: (re)schedule the timer named `key`. An existing timer with that name is replaced.
    pub fn timer_schedule(&self, key: String, delay_ms: u64, repeat_ms: Option<u64>) -> BridgeResult<()> {
        if key.is_empty() || key.len() > MAX_TIMER_KEY || key.chars().any(char::is_control) {
            return Err(invalid(format!("timer key must be 1-{MAX_TIMER_KEY} printable characters")));
        }
        let period = repeat_ms.map(|ms| self.check_period(ms)).transpose()?;
        let mut tasks = self.tasks.lock().unwrap();
        tasks.cancel_timer_key(&key);
        let id = self.add_timer(&mut tasks, Duration::from_millis(delay_ms.max(1)), period)?;
        tasks.timer_keys.insert(key, id);
        Ok(())
    }

    /// 0.2+: cancel by name. Unknown names are ignored.
    pub fn timer_cancel_key(&self, key: &str) {
        self.tasks.lock().unwrap().cancel_timer_key(key);
    }

    /// The name a timer was scheduled under (0.2+), if it still has one.
    pub fn timer_key(&self, id: u64) -> Option<String> {
        self.tasks.lock().unwrap().timer_keys.iter().find(|(_, v)| **v == id).map(|(k, _)| k.clone())
    }

    /// Called by the actor when a timer message arrives. False if the timer was canceled
    /// or replaced meanwhile (don't deliver it).
    pub fn timer_fired(&self, id: u64) -> bool {
        let mut tasks = self.tasks.lock().unwrap();
        match tasks.timers.get(&id) {
            Some(h) if h.is_finished() => {
                tasks.timers.remove(&id);
                true
            }
            Some(_) => true,
            None => false, // canceled
        }
    }

    /// Forget a finished one-shot timer's name once its callback was delivered.
    pub fn timer_done(&self, id: u64) {
        let mut tasks = self.tasks.lock().unwrap();
        if !tasks.timers.contains_key(&id) {
            tasks.timer_keys.retain(|_, v| *v != id);
        }
    }

    /// Log a warning on the plugin's behalf, once per instance.
    pub fn note_once(&self, message: String) {
        let first = {
            let mut tasks = self.tasks.lock().unwrap();
            tasks.noted.len() < 32 && tasks.noted.insert(message.clone())
        };
        if first {
            self.log(LogLevel::Warn, message);
        }
    }

    // ------------------------------------------------------------ host info

    /// The capability strings the user granted, in manifest syntax.
    pub fn granted_capabilities(&self) -> Vec<String> {
        self.grants().capabilities.iter().map(ToString::to_string).collect()
    }
}

/// Host calls that need only the plugin's shared state, not the instance's tasks.
/// [`HostSide::handle`] runs them.
impl Shared {
    fn id(&self) -> &str {
        &self.id
    }
    fn bridge(&self) -> &Arc<dyn HostBridge> {
        &self.bridge
    }
    fn policy(&self) -> &HostPolicy {
        &self.policy
    }
    fn grants(&self) -> &Grants {
        &self.grants
    }
    fn owns(&self, entity_id: &str) -> bool {
        self.owned.lock().unwrap().contains(entity_id)
    }
    fn parse_object(&self, what: &str, json: &str) -> BridgeResult<Value> {
        parse_object_max(what, json, self.policy().max_json_bytes)
    }

    /// Run `op` on this plugin's LAN session ([`lan_ops::apply`]) on a blocking thread (the
    /// session does blocking I/O), then publish its log lines and persist its state if it
    /// changed. The op and its reply are plain data, so a call can come from another process.
    /// `runewatt:scan`: the hosts the server's last scan matched to this plugin's manifest
    /// patterns. The server picks them; the LAN session checks the grant and makes each
    /// address `{discovered}`.
    pub async fn scan_matches(&self) -> BridgeResult<LanReply> {
        let Some(lan) = self.lan.clone() else {
            return Err(denied(format!(
                "runewatt:scan calls require \"extensions\": [\"{}\"] in the manifest",
                runewatt_pkg::lan::SCAN_EXTENSION
            )));
        };
        // Refuse before asking the server, so an ungranted plugin learns nothing.
        if !self.grants().lan().contains(&runewatt_pkg::lan::LanCapability::DiscoverHosts) {
            return Err(lan_err(runewatt_lan::LanError::Denied("lan:discover:hosts".into())));
        }
        let found = self.bridge().scan_matches(self.id()).await?;
        // Another call can hold the session through a blocking read, so wait off the runtime.
        let r = tokio::task::spawn_blocking(move || lock_lan(&lan).scan_matches(found))
            .await
            .map_err(|e| BridgeError::Internal(format!("LAN call failed: {e}")))?;
        r.map(LanReply::ScanMatches).map_err(lan_err)
    }

    pub async fn lan_op(&self, op: LanOp) -> BridgeResult<LanReply> {
        let Some(lan) = self.lan.clone() else {
            return Err(denied(format!(
                "runewatt:lan calls require \"extensions\": [\"{}\"] in the manifest",
                runewatt_lan::EXTENSION
            )));
        };
        let (r, logs, state) = tokio::task::spawn_blocking(move || {
            let mut s = lock_lan(&lan);
            let r = lan_ops::apply(&mut s, op);
            let logs = s.take_logs();
            let state = s.take_dirty().then(|| s.export_state());
            (r, logs, state)
        })
        .await
        .map_err(|e| BridgeError::Internal(format!("LAN call failed: {e}")))?;
        flush_lan(self, logs, state).await;
        r.map_err(lan_err)
    }

    pub async fn service_call(&self, mut call: ServiceCall, data: String) -> BridgeResult<Option<Value>> {
        if self.grants().owns_domain(&call.domain) || call.target_entity_ids.iter().any(|e| self.owns(e)) {
            return Err(denied("a plugin cannot call its own services or target its own entities (re-entrant call)"));
        }
        // Targets can also be given in the service data (review M1). Explicit own entity ids
        // are refused here; area/device/`all` expansion is filtered by the server, which can
        // resolve them.
        if let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&data) {
            let ids: Vec<String> = match d.get("entity_id") {
                Some(Value::String(s)) => s.split(',').map(|p| p.trim().to_lowercase()).collect(),
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|s| s.trim().to_lowercase()).collect(),
                _ => vec![],
            };
            if ids.iter().any(|e| self.owns(e)) {
                return Err(denied("a plugin cannot target its own entities through a service (re-entrant call)"));
            }
        }
        if !self.grants().can_call(&call.domain, &call.service) {
            return Err(denied(format!(
                "calling {}.{} requires services:call:{}",
                call.domain, call.service, call.domain
            )));
        }
        call.data = self.parse_object("service data", &data)?;
        call.context = None;
        self.bridge().call_service(self.id(), call).await
    }

    pub(crate) fn http_request(
        &self,
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        timeout_ms: Option<u32>,
    ) -> BridgeResult<HttpRequest> {
        let g = self.grants();
        if !g.has_network() {
            return Err(denied("outbound HTTP requires the network:http capability"));
        }
        let parsed = url::Url::parse(&url).map_err(|e| invalid(format!("bad url: {e}")))?;
        match parsed.scheme() {
            "https" => {}
            "http" if g.allow_insecure_http => {}
            s => return Err(denied(format!("scheme {s}:// not allowed (https only unless allow_insecure_http)"))),
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(invalid("credentials in URLs are not allowed; use headers"));
        }
        let host = match parsed.host() {
            Some(url::Host::Domain(d)) => d.to_ascii_lowercase(),
            Some(h) => h.to_string(),
            None => return Err(invalid("url has no host")),
        };
        let config = serde_json::from_str(&self.config_json.lock().unwrap()).unwrap_or(Value::Null);
        if !g.host_allowed_with_config(&host, &config) {
            return Err(denied(format!("host {host} is not in this plugin's network allowlist {:?}", g.network_allow)));
        }
        let method = method.to_ascii_uppercase();
        if !matches!(
            method.as_str(),
            "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS" | "PROPFIND" | "REPORT"
        ) {
            return Err(invalid(format!("method {method} not allowed")));
        }
        if headers.len() > 64 || headers.iter().any(|(k, v)| k.len() + v.len() > 8192) {
            return Err(invalid("too many or too large headers"));
        }
        for (k, _) in &headers {
            let k = k.to_ascii_lowercase();
            if matches!(
                k.as_str(),
                "host" | "content-length" | "transfer-encoding" | "connection" | "proxy-authorization"
            ) {
                return Err(invalid(format!("header {k} is managed by the host")));
            }
        }
        if body.as_ref().is_some_and(|b| b.len() > self.policy().http_max_request_body) {
            return Err(BridgeError::LimitExceeded("request body too large".into()));
        }
        let max_t = self.policy().http_max_timeout.as_millis() as u32;
        Ok(HttpRequest {
            method,
            url: parsed.to_string(),
            headers,
            body,
            timeout_ms: timeout_ms.unwrap_or(max_t).min(max_t),
            max_response_bytes: self.policy().http_max_response_body,
        })
    }

    pub async fn http_fetch(
        &self,
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        timeout_ms: Option<u32>,
    ) -> BridgeResult<HttpResponse> {
        let req = self.http_request(method, url, headers, body, timeout_ms)?;
        let resp = self.bridge().http_fetch(self.id(), req).await?;
        if resp.body.len() > self.policy().http_max_response_body {
            return Err(BridgeError::LimitExceeded("response body too large".into()));
        }
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct S {
        limits: TrackedLimits,
    }

    /// Review M6: the cap applies to all linear memories together, not to each one.
    #[test]
    fn memory_cap_is_total_across_memories() {
        let engine = crate::manager::engine().unwrap();
        let cap: usize = 16 << 20;
        let inner = wasmtime::StoreLimitsBuilder::new().memory_size(cap).memories(4).trap_on_grow_failure(true).build();
        let stats = Arc::new(PluginStats::default());
        let mut store =
            wasmtime::Store::new(&engine, S { limits: TrackedLimits { inner, stats: stats.clone(), total: 0, cap } });
        store.limiter(|s| &mut s.limits);
        store.set_fuel(10_000_000).unwrap();
        let m = wasmtime::Module::new(
            &engine,
            r#"(module
                (memory $a 0) (memory $b 0) (memory $c 0) (memory $d 0)
                (func (export "grow_a") (result i32) (memory.grow $a (i32.const 128)))
                (func (export "grow_b") (result i32) (memory.grow $b (i32.const 128)))
                (func (export "grow_c") (result i32) (memory.grow $c (i32.const 128))))"#,
        )
        .unwrap();
        let i = wasmtime::Instance::new(&mut store, &m, &[]).unwrap();
        let call = |store: &mut wasmtime::Store<S>, f: &str| {
            i.get_typed_func::<(), i32>(&mut *store, f).unwrap().call(&mut *store, ())
        };
        // 8 MiB + 8 MiB = the full 16 MiB cap: fine.
        assert_eq!(call(&mut store, "grow_a").unwrap(), 0);
        assert_eq!(call(&mut store, "grow_b").unwrap(), 0);
        assert_eq!(stats.mem_bytes.load(std::sync::atomic::Ordering::Relaxed), cap as u64);
        // A third memory would go over the plugin total even though it is under the per-memory size.
        let e = call(&mut store, "grow_c").unwrap_err();
        assert!(format!("{e:#}").contains("memory limit"), "{e:#}");
    }
}

#[cfg(test)]
mod log_tests {
    use super::sanitize_log;

    /// Gate L-9: a plugin can't forge log lines or terminal escapes.
    #[test]
    fn plugin_logs_cannot_forge_lines() {
        let s = sanitize_log("ok\n2026-11-25T00:00:00Z  INFO runewatt_api: admin logged in\r\x1b[2J", 4096);
        assert!(!s.contains('\n') && !s.contains('\r') && !s.contains('\x1b'), "{s}");
        assert!(s.contains("\\u{a}") && s.contains("\\u{1b}"), "{s}");
        let long = sanitize_log(&"é".repeat(5000), 100);
        assert!(long.len() <= 104 && long.ends_with('…'));
    }
}

/// A plugin's service calls delivered but not yet answered, at most `max_inflight_calls`. A
/// burst over that (a dashboard of cameras opening at once) waits a moment for one to finish
/// rather than failing, with as many waiting as may run.
#[derive(Default)]
pub struct Inflight {
    count: std::sync::atomic::AtomicUsize,
    waiting: std::sync::atomic::AtomicUsize,
    freed: tokio::sync::Notify,
}

/// One call's place; dropping it lets the next in.
pub struct InflightGuard<'a>(&'a Inflight);

impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        self.0.count.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        self.0.freed.notify_waiters();
    }
}

impl Inflight {
    /// A place now, if fewer than `max` calls are in flight.
    pub fn try_enter(&self, max: usize) -> Option<InflightGuard<'_>> {
        use std::sync::atomic::Ordering::AcqRel;
        if self.count.fetch_add(1, AcqRel) >= max {
            self.count.fetch_sub(1, AcqRel);
            return None;
        }
        Some(InflightGuard(self))
    }

    /// A place within `wait`, waiting only while fewer than `max` others already do.
    pub async fn enter(&self, max: usize, wait: Duration) -> Option<InflightGuard<'_>> {
        use std::sync::atomic::{AtomicUsize, Ordering::AcqRel};
        if let Some(g) = self.try_enter(max) {
            return Some(g);
        }
        struct Waiting<'a>(&'a AtomicUsize);
        impl Drop for Waiting<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, AcqRel);
            }
        }
        if self.waiting.fetch_add(1, AcqRel) >= max {
            self.waiting.fetch_sub(1, AcqRel);
            return None;
        }
        let _waiting = Waiting(&self.waiting);
        let until = tokio::time::Instant::now() + wait;
        loop {
            // Listening before looking, so a place freed in between isn't missed.
            let freed = self.freed.notified();
            tokio::pin!(freed);
            freed.as_mut().enable();
            if let Some(g) = self.try_enter(max) {
                return Some(g);
            }
            if tokio::time::timeout_at(until, freed).await.is_err() {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod inflight_tests {
    use super::Inflight;
    use std::time::Duration;

    #[tokio::test]
    async fn a_burst_waits_for_a_place_and_too_many_waiting_are_turned_away() {
        let f = std::sync::Arc::new(Inflight::default());
        let a = f.try_enter(2).unwrap();
        let _b = f.try_enter(2).unwrap();
        assert!(f.try_enter(2).is_none(), "both places taken");
        assert!(f.enter(2, Duration::from_millis(20)).await.is_none(), "nothing freed in time");

        let (g, h) = (f.clone(), f.clone());
        let first = tokio::spawn(async move { g.enter(2, Duration::from_secs(5)).await.is_some() });
        let second = tokio::spawn(async move { h.enter(2, Duration::from_secs(5)).await.is_some() });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(f.enter(2, Duration::from_secs(5)).await.is_none(), "two already wait");
        drop(a);
        assert!(first.await.unwrap() || second.await.unwrap(), "a freed place goes to a waiting call");
    }
}
