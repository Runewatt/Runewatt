//! HA WebSocket API (`/api/websocket`).
//!
//! Protocol: server sends `auth_required`; client answers `{"type":"auth","access_token":..}`;
//! server replies `auth_ok` or `auth_invalid` (and closes). Afterwards every client message is
//! `{"id": <increasing int>, "type": "...", ...}` and is answered with a `result` (or `pong`);
//! subscriptions push `{"id", "type":"event", "event": ...}` messages.

use crate::auth::Principal;
use crate::ext::{WsCommandSpec, WsExtension};
use crate::routes::RouteSpec;
use crate::scope::{Need, ScopeSet};
use crate::{AppState, client_ip};
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::response::Response;
use futures::{SinkExt, StreamExt};
use runewatt_core::event::event_types::{self, STATE_CHANGED};
use runewatt_core::{Context, ServiceError, State as HState};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;

/// Max queued outbound messages before we consider the client too slow and disconnect
/// (HA uses 4096 too).
const MAX_PENDING: usize = 4096;
/// Max queued outbound **bytes** per socket (gate N2: 4096 messages of up to 64 KiB each let
/// one plugin pin ~250 MiB per slow subscriber). A client this far behind is disconnected.
pub const MAX_PENDING_BYTES: usize = 16 << 20;
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
/// Subscriptions one connection may hold at once. Each can cost work on every state change (a
/// template rendered again), so a connection can't open them without end (v0.4 review).
pub const MAX_SUBSCRIPTIONS: usize = 1024;

#[derive(Debug, Clone, Copy)]
pub struct WsOptions {
    pub max_message_bytes: usize,
    /// How often the connection is pinged (see [`HEARTBEATS_MISSED`]).
    pub heartbeat: Duration,
}

/// Heartbeats in a row with nothing heard from the client, not even a pong, before its
/// connection is closed. A client that leaves the network without closing (a phone out of
/// range, a laptop put to sleep) sends nothing at all; with no subscriptions nothing is written
/// to it either, so no write ever fails, and without this its socket would stay open for good.
pub const HEARTBEATS_MISSED: u32 = 3;

/// The `/api/websocket` route (authenticates in-band, like HA).
pub fn route() -> RouteSpec {
    RouteSpec::get("/api/websocket", "websocket", "meta", Need::Public, "Home Assistant WebSocket API", || {
        axum::routing::get(handler)
    })
    .describe(
        "Upgrade to a WebSocket and speak Home Assistant's protocol: auth_required → auth {access_token} → \
         auth_ok, then id-tagged commands. The commands and their required scopes are listed in x-runewatt-websocket.",
    )
    .not_for_agents()
}

/// Where a declared command is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handler {
    Core,
    Extension(usize),
}

/// Every WebSocket command with its declared requirement. Undeclared = refused.
#[derive(Default)]
pub struct CommandTable {
    entries: HashMap<String, (WsCommandSpec, Handler)>,
    order: Vec<String>,
}

impl CommandTable {
    pub(crate) fn build(exts: &[Arc<dyn WsExtension>]) -> Self {
        let mut t = Self::default();
        for spec in core_commands() {
            t.insert(spec, Handler::Core);
        }
        for (i, ext) in exts.iter().enumerate() {
            for spec in ext.commands() {
                t.insert(spec, Handler::Extension(i));
            }
        }
        t
    }

    fn insert(&mut self, spec: WsCommandSpec, h: Handler) {
        assert!(!self.entries.contains_key(&spec.name), "WebSocket command {} declared twice", spec.name);
        self.order.push(spec.name.clone());
        self.entries.insert(spec.name.clone(), (spec, h));
    }

    fn get(&self, name: &str) -> Option<&(WsCommandSpec, Handler)> {
        self.entries.get(name)
    }

    /// Declarations in registration order (for `x-runewatt-websocket`).
    pub fn specs(&self) -> impl Iterator<Item = &WsCommandSpec> {
        self.order.iter().filter_map(|n| self.entries.get(n).map(|(s, _)| s))
    }
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

/// The HA protocol commands Runewatt implements, with their scopes.
fn core_commands() -> Vec<WsCommandSpec> {
    let states = json!({"type": "array", "items": {"$ref": "#/components/schemas/State"}});
    let target = json!({"type": "object", "properties": {
        "entity_id": {"type": ["string", "array"]}, "device_id": {"type": ["string", "array"]}, "area_id": {"type": ["string", "array"]}}});
    vec![
        WsCommandSpec::new("ping", Need::Authenticated, "Keepalive; answered with pong"),
        WsCommandSpec::new("supported_features", Need::Authenticated, "Negotiate optional features (coalesce_messages)")
            .params(obj(json!({"features": {"type": "object"}}), &["features"])),
        WsCommandSpec::new("auth/current_user", Need::Authenticated, "The user behind this token"),
        WsCommandSpec::new("auth/long_lived_access_token", Need::TokensManage, "Create a token with this token's scopes (HA compatibility)")
            .params(obj(json!({"client_name": {"type": "string"}, "lifespan": {"type": "integer", "description": "days"}}), &["client_name"]))
            .result(json!({"type": "string"})),
        WsCommandSpec::new("get_states", Need::StatesRead, "All states the token may read").result(states.clone()),
        WsCommandSpec::new("get_config", Need::ConfigRead, "Server configuration"),
        WsCommandSpec::new("get_services", Need::ConfigRead, "Registered services (actions) by domain"),
        WsCommandSpec::new("get_panels", Need::Authenticated, "Frontend panels (always empty)"),
        WsCommandSpec::new("frontend/get_themes", Need::Authenticated, "HA frontend themes (always empty)"),
        WsCommandSpec::new("call_service", Need::ServicesCall, "Call a service; every target must be readable by the token")
            .params(obj(json!({
                "domain": {"type": "string"}, "service": {"type": "string"},
                "service_data": {"type": "object"}, "target": target, "return_response": {"type": "boolean"}}), &["domain", "service"]))
            .result(json!({"type": "object", "properties": {"context": {"$ref": "#/components/schemas/Context"}, "response": {"type": "object"}}})),
        WsCommandSpec::new("runewatt/share/info", Need::Authenticated, "For a share link: its dashboard and the controls it offers (null for other tokens)"),
        WsCommandSpec::new("runewatt/share/call", Need::ServicesCall, "For a share link: call a service that needs the link's PIN (locks, alarms, doors)")
            .params(obj(json!({
                "domain": {"type": "string"}, "service": {"type": "string"},
                "service_data": {"type": "object"}, "target": target.clone(), "pin": {"type": "string"}}), &["domain", "service", "pin"]))
            .result(json!({"type": "object", "properties": {"context": {"$ref": "#/components/schemas/Context"}}})),
        WsCommandSpec::new("fire_event", Need::EventsFire, "Fire an event (events:fire glob must match)")
            .params(obj(json!({"event_type": {"type": "string"}, "event_data": {"type": "object"}}), &["event_type"])),
        WsCommandSpec::new("subscribe_events", Need::EventsSubscribe, "Subscribe to events; payloads about unreadable entities are dropped")
            .params(obj(json!({"event_type": {"type": "string", "description": "omit for all events (needs events:subscribe:*)"}}), &[]))
            .subscription(),
        WsCommandSpec::new("unsubscribe_events", Need::Authenticated, "End a subscription")
            .params(obj(json!({"subscription": {"type": "integer"}}), &["subscription"])),
        WsCommandSpec::new("subscribe_entities", Need::StatesRead, "Compressed state stream (a/c/r) of readable entities")
            .params(obj(json!({"entity_ids": {"type": "array", "items": {"type": "string"}}}), &[]))
            .subscription(),
        WsCommandSpec::new("weather/subscribe_forecast", Need::StatesRead, "A weather entity's forecasts of one type, now and whenever they change (as Home Assistant has it)")
            .params(obj(json!({"entity_id": {"type": "string"}, "forecast_type": {"type": "string", "enum": ["daily", "hourly", "twice_daily"]}}), &["entity_id", "forecast_type"]))
            .subscription(),
        WsCommandSpec::new("runewatt/calendars/events", Need::StatesRead, "Events of up to 24 readable calendars in a range of at most 366 days, each answered or marked unavailable")
            .params(obj(json!({
                "entity_ids": {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": crate::calendar::MAX_CALENDARS},
                "start": {"type": "string", "format": "date-time"}, "end": {"type": "string", "format": "date-time"}}), &["entity_ids", "start", "end"]))
            .result(json!({"type": "object", "additionalProperties": {"type": "object", "properties": {
                "events": {"type": "array", "items": {"type": "object"}}, "error": {"type": "string"}}}})),
        WsCommandSpec::new("todo/item/list", Need::StatesRead, "Read all items in a permitted to-do list")
            .params(obj(json!({"entity_id":{"type":"string"}}), &["entity_id"])),
        WsCommandSpec::new("todo/item/subscribe", Need::StatesRead, "To-do items initially and when the provider's item revision changes")
            .params(obj(json!({"entity_id":{"type":"string"}}), &["entity_id"]))
            .subscription(),
        WsCommandSpec::new("todo/item/move", Need::ServicesCall, "Move a to-do item after another (previous_uid) or to the top: todo.move_item on a list that can reorder")
            .params(obj(json!({"entity_id":{"type":"string"},"uid":{"type":"string"},"previous_uid":{"type":["string","null"]}}), &["entity_id", "uid"])),
        WsCommandSpec::new("config/entity_registry/list", Need::Browse, "Entity registry (filtered to readable entities unless registry:read)"),
        WsCommandSpec::new("config/entity_registry/get", Need::Browse, "One entity registry entry")
            .params(obj(json!({"entity_id": {"type": "string"}}), &["entity_id"])),
        WsCommandSpec::new("config/entity_registry/list_for_display", Need::Browse, "Compact entity registry for UIs"),
        WsCommandSpec::new("config/device_registry/list", Need::Browse, "Device registry"),
        WsCommandSpec::new("config/area_registry/list", Need::Browse, "Area registry"),
        WsCommandSpec::new("config/floor_registry/list", Need::Browse, "Floor registry"),
        WsCommandSpec::new("config/label_registry/list", Need::Browse, "Label registry"),
    ]
}

/// Client IP captured during the upgrade request.
pub struct ClientIp(IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(ClientIp(client_ip(parts)))
    }
}

pub async fn handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    axum::Extension(opts): axum::Extension<WsOptions>,
) -> Response {
    ws.max_message_size(opts.max_message_bytes)
        .max_frame_size(opts.max_message_bytes)
        .on_upgrade(move |socket| run(socket, state, ip, opts.heartbeat))
}

fn result(id: u64, value: Value) -> Value {
    json!({"id": id, "type": "result", "success": true, "result": value})
}

fn error(id: Option<u64>, code: &str, message: impl Into<String>) -> Value {
    json!({"id": id, "type": "result", "success": false, "error": {"code": code, "message": message.into()}})
}

/// An extension's error, with its translation key when it has one.
fn ext_error(id: u64, e: crate::ext::WsError) -> Value {
    let mut v = error(Some(id), e.code, e.message);
    if let Some((key, placeholders)) = e.translation.map(|t| *t) {
        v["error"]["translation_key"] = json!(key);
        v["error"]["translation_placeholders"] = Value::Object(placeholders);
    }
    v
}

fn event_msg(id: u64, event: Value) -> Value {
    json!({"id": id, "type": "event", "event": event})
}

/// Byte budget for one connection's outbound queue.
///
/// Correct by construction (review v0.2-rerun M-1): bytes are *reserved* with a single
/// compare-and-swap before a message is queued and *released* only after the writer has
/// taken it, so the counter can never go below zero and never overshoots `max` — a
/// concurrent sender is only refused when the queue really holds `max` bytes.
#[derive(Debug)]
pub(crate) struct ByteBudget {
    used: std::sync::atomic::AtomicUsize,
    max: usize,
}

impl ByteBudget {
    pub(crate) fn new(max: usize) -> Self {
        Self { used: std::sync::atomic::AtomicUsize::new(0), max }
    }

    /// Reserve `n` bytes; `false` (and nothing reserved) if that would exceed the budget.
    pub(crate) fn try_reserve(&self, n: usize) -> bool {
        use std::sync::atomic::Ordering::{AcqRel, Acquire};
        let max = self.max;
        self.used.try_update(AcqRel, Acquire, |u| u.checked_add(n).filter(|&t| t <= max)).is_ok()
    }

    /// Release bytes previously reserved with [`try_reserve`](Self::try_reserve).
    pub(crate) fn release(&self, n: usize) {
        use std::sync::atomic::Ordering::{AcqRel, Acquire};
        // Saturating so that even a caller bug could never wrap the counter.
        let _ = self.used.try_update(AcqRel, Acquire, |u| Some(u.saturating_sub(n)));
    }

    pub(crate) fn used(&self) -> usize {
        self.used.load(std::sync::atomic::Ordering::Acquire)
    }
}

/// Outbound handle shared by the connection and its subscription tasks.
#[derive(Clone)]
struct Outbox {
    tx: mpsc::Sender<(String, bool)>,
    kill: Arc<Notify>,
    /// Bytes queued and not yet written to the socket.
    queued: Arc<ByteBudget>,
}

impl Outbox {
    /// Queue a message; if the client can't keep up, tear the connection down.
    fn send(&self, msg: Value) -> bool {
        let close = msg.get("type").and_then(Value::as_str) == Some("auth_invalid");
        // Serialize once, here: the queue then holds compact text, and its size is known.
        let text = msg.to_string();
        let n = text.len();
        // Reserve first, then queue: the writer can only release bytes that were reserved.
        if !self.queued.try_reserve(n) {
            tracing::warn!("websocket client too slow ({} bytes queued); closing connection", self.queued.used());
            self.kill.notify_one();
            return false;
        }
        match self.tx.try_send((text, close)) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.queued.release(n);
                tracing::warn!("websocket client too slow; closing connection");
                self.kill.notify_one();
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                self.queued.release(n);
                false
            }
        }
    }
}

async fn run(socket: WebSocket, state: AppState, ip: IpAddr, heartbeat: Duration) {
    let heartbeat = heartbeat.max(Duration::from_millis(10));
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::channel::<(String, bool)>(MAX_PENDING);
    let kill = Arc::new(Notify::new());
    let queued = Arc::new(ByteBudget::new(MAX_PENDING_BYTES));
    let out = Outbox { tx, kill: kill.clone(), queued: queued.clone() };

    let mut writer = tokio::spawn(async move {
        // Clients answer a ping with a pong without bothering the app (browsers do it in the
        // network stack, even in a background tab).
        let mut beat = tokio::time::interval_at(tokio::time::Instant::now() + heartbeat, heartbeat);
        beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let next = tokio::select! {
                biased;
                next = rx.recv() => next,
                _ = beat.tick() => {
                    if sink.send(Message::Ping(Default::default())).await.is_err() {
                        break;
                    }
                    continue;
                }
            };
            let Some((text, close)) = next else { break };
            let n = text.len();
            let sent = sink.send(Message::Text(Utf8Bytes::from(text))).await;
            queued.release(n);
            if sent.is_err() {
                break;
            }
            if close {
                let _ = sink
                    .send(Message::Close(Some(CloseFrame { code: 1000, reason: Utf8Bytes::from_static("") })))
                    .await;
                break;
            }
        }
        let _ = sink.close().await;
    });

    out.send(json!({"type": "auth_required", "ha_version": runewatt_core::HA_COMPAT_VERSION}));

    let principal = match authenticate(&mut stream, &state, ip).await {
        Ok(p) => p,
        Err(msg) => {
            out.send(json!({"type": "auth_invalid", "message": msg}));
            drop(out);
            // A client that doesn't read can't hold the task open.
            if tokio::time::timeout(AUTH_TIMEOUT, &mut writer).await.is_err() {
                writer.abort();
            }
            return;
        }
    };
    out.send(json!({"type": "auth_ok", "ha_version": runewatt_core::HA_COMPAT_VERSION}));
    tracing::debug!(user = %principal.user.name, %ip, "websocket authenticated");

    let token_id = principal.token_id.clone();
    let mut revocations = state.auth.subscribe_revocations();
    let mut principal = principal;
    principal.via = crate::activity::Via::WebSocket;
    let mut conn = Connection { state, principal, out, subs: HashMap::new(), last_id: 0, binary: Default::default() };
    // A revoked or expired token must not keep a live session (review L9; HA closes them too).
    // Revocations through this server arrive immediately; the periodic recheck catches expiry
    // and revocations made by another process (the CLI).
    let mut recheck = tokio::time::interval(TOKEN_RECHECK);
    recheck.tick().await;
    let mut heard = Instant::now();
    let mut listen = tokio::time::interval(heartbeat);
    listen.tick().await;
    loop {
        tokio::select! {
            _ = listen.tick() => {
                if heard.elapsed() >= heartbeat * HEARTBEATS_MISSED {
                    tracing::info!(%ip, "closing websocket: nothing heard from the client for {:?}", heard.elapsed());
                    break;
                }
            }
            _ = recheck.tick() => {
                if !conn.state.auth.token_active(&token_id) {
                    tracing::info!("closing websocket: its access token was revoked or expired");
                    break;
                }
                // A share link sees its dashboard as it is now: when the dashboard (or what
                // its maker may do) changes, the session ends and the client reconnects.
                if conn.principal.scopes.is_share()
                    && conn.state.auth.principal_by_token_id(&token_id).is_none_or(|p| p.scopes != conn.principal.scopes)
                {
                    tracing::info!("closing websocket: the shared dashboard changed");
                    break;
                }
            }
            r = revocations.recv() => {
                match r {
                    Ok(id) if id == token_id => {
                        tracing::info!("closing websocket: its access token was revoked");
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) if !conn.state.auth.token_active(&token_id) => break,
                    _ => {}
                }
            }
            msg = stream.next() => {
                let Some(Ok(msg)) = msg else { break };
                heard = Instant::now();
                let text = match msg {
                    Message::Text(t) => t,
                    Message::Close(_) => break,
                    Message::Binary(b) => {
                        conn.binary.frame(&b);
                        continue;
                    }
                    _ => continue,
                };
                match serde_json::from_str::<Value>(&text) {
                    Ok(Value::Array(msgs)) => for m in msgs { conn.handle(m) },
                    Ok(m) => conn.handle(m),
                    Err(_) => {
                        conn.out.send(error(None, "invalid_format", "Message incorrectly formatted."));
                    }
                }
            }
            () = kill.notified() => break,
        }
    }
    for (_, h) in conn.subs.drain() {
        h.abort();
    }
    drop(conn);
    writer.abort();
}

/// How often a live WebSocket re-checks that its token is still valid.
pub const TOKEN_RECHECK: Duration = Duration::from_secs(10);

async fn authenticate(
    stream: &mut futures::stream::SplitStream<WebSocket>,
    state: &AppState,
    ip: IpAddr,
) -> Result<Principal, &'static str> {
    if state.limiter.is_banned(ip) {
        return Err("Too many failed login attempts");
    }
    let first = tokio::time::timeout(AUTH_TIMEOUT, async {
        loop {
            match stream.next().await {
                Some(Ok(Message::Text(t))) => return Some(t),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                _ => return None,
            }
        }
    })
    .await
    .ok()
    .flatten()
    .ok_or("Auth message not received")?;

    let msg: Value = serde_json::from_str(&first).map_err(|_| "Auth message incorrectly formatted")?;
    if msg.get("type").and_then(Value::as_str) != Some("auth") {
        return Err("Auth message incorrectly formatted");
    }
    let token = msg.get("access_token").and_then(Value::as_str).unwrap_or_default();
    match state.auth.verify(token) {
        Some(p) => {
            state.limiter.record_success(ip);
            Ok(p)
        }
        None => {
            state.limiter.record_failure(ip);
            Err("Invalid access token or password")
        }
    }
}

struct Connection {
    state: AppState,
    principal: Principal,
    out: Outbox,
    subs: HashMap<u64, JoinHandle<()>>,
    last_id: u64,
    /// Binary streams commands have opened (push-to-talk audio).
    binary: Arc<crate::ext::BinaryHandlers>,
}

impl Connection {
    fn is_admin(&self) -> bool {
        self.principal.is_admin()
    }

    /// Whether there's room for another subscription; says so to the client when there isn't.
    fn room_for_one_more(&mut self, id: u64) -> bool {
        self.subs.retain(|_, h| !h.is_finished());
        let room = self.subs.len() < MAX_SUBSCRIPTIONS;
        if !room {
            self.out.send(error(
                Some(id),
                "too_many_subscriptions",
                format!(
                    "A connection can hold at most {MAX_SUBSCRIPTIONS} subscriptions. Unsubscribe from some first."
                ),
            ));
        }
        room
    }

    fn scopes(&self) -> &Arc<ScopeSet> {
        &self.principal.scopes
    }

    /// A new context for a change this connection makes, recorded in the activity log.
    fn context(&self) -> Context {
        self.state.activity.context(&self.principal)
    }

    fn handle(&mut self, msg: Value) {
        let id = msg.get("id").and_then(Value::as_u64);
        let ty = msg.get("type").and_then(Value::as_str);
        let (Some(id), Some(ty)) = (id, ty) else {
            self.out.send(error(id, "invalid_format", "Message incorrectly formatted."));
            return;
        };
        if id <= self.last_id {
            self.out.send(error(Some(id), "id_reuse", "Identifier values have to increase."));
            return;
        }
        self.last_id = id;
        let ty = ty.to_owned();
        // Default deny: only declared commands run, and only with the declared scope.
        let table = self.state.ws_commands.clone();
        let Some((spec, handler)) = table.get(&ty) else {
            self.out.send(error(Some(id), "unknown_command", "Unknown command."));
            return;
        };
        let card_refused = self.scopes().is_card() && !crate::card::CARD_COMMANDS.contains(&ty.as_str());
        if card_refused || !self.scopes().satisfies(spec.need) || (spec.need == Need::Admin && !self.is_admin()) {
            self.out.send(error(
                Some(id),
                "unauthorized",
                format!("Unauthorized: this token lacks the {} scope", spec.need.as_scope_str()),
            ));
            return;
        }
        if let Handler::Extension(i) = *handler {
            if spec.subscription && !self.room_for_one_more(id) {
                return;
            }
            let audit = !spec.subscription && crate::audit::audited(&ty, spec.need);
            self.extension(id, i, &ty, msg, audit);
            return;
        }
        let h = &self.state.runewatt;
        let scopes = self.principal.scopes.clone();
        match ty.as_str() {
            "ping" => {
                self.out.send(json!({"id": id, "type": "pong"}));
            }
            "supported_features" => {
                // We accept the negotiation (e.g. coalesce_messages) and simply never batch,
                // which is valid: batching is optional for the server.
                self.out.send(result(id, Value::Null));
            }
            "auth/current_user" => {
                // A share link isn't a person: never show who made it.
                let me = if scopes.is_share() {
                    json!({"id": self.principal.token_id, "name": self.principal.token_name, "is_owner": false, "is_admin": false,
                           "credentials": [], "mfa_modules": []})
                } else {
                    self.state.auth.current_user_json(&self.principal.user)
                };
                self.out.send(result(id, me));
            }
            "auth/long_lived_access_token" => self.long_lived_token(id, &msg),
            "get_states" => {
                let states: Vec<_> = h
                    .states
                    .all()
                    .iter()
                    .filter(|s| scopes.can_read_entity(s.entity_id.as_str()))
                    .map(|s| {
                        let mut v = json!(&**s);
                        scopes.redact_state_json(s.entity_id.as_str(), &mut v);
                        v
                    })
                    .collect();
                self.out.send(result(id, Value::Array(states)));
            }
            "get_config" => {
                let cfg = h.config_json();
                self.out.send(result(id, if scopes.is_share() { crate::rest::share_config(cfg) } else { cfg }));
            }
            "get_services" => {
                self.out.send(result(id, crate::rest::visible_services(h, &scopes)));
            }
            "runewatt/share/info" => {
                let info = scopes.share().map(|g| {
                    let mut v = g.to_json();
                    v["name"] = json!(self.principal.token_name);
                    v["expires_at"] = json!(self.principal.expires_at.as_ref().map(runewatt_core::time::isoformat));
                    v
                });
                self.out.send(result(id, info.unwrap_or(Value::Null)));
            }
            "runewatt/share/call" => self.share_call(id, &msg),
            "get_panels" => {
                self.out.send(result(id, json!({})));
            }
            "frontend/get_themes" => {
                self.out
                    .send(result(id, json!({"themes": {}, "default_theme": "default", "default_dark_theme": null})));
            }
            "call_service" => self.call_service(id, &msg),
            "fire_event" => self.fire_event(id, &msg),
            "subscribe_events" => self.subscribe_events(id, &msg),
            "unsubscribe_events" => {
                let sub = msg.get("subscription").and_then(Value::as_u64);
                match sub.and_then(|s| self.subs.remove(&s)) {
                    Some(handle) => {
                        handle.abort();
                        self.out.send(result(id, Value::Null));
                    }
                    None => {
                        self.out.send(error(Some(id), "not_found", "Subscription not found."));
                    }
                }
            }
            "subscribe_entities" => self.subscribe_entities(id, &msg),
            "weather/subscribe_forecast" => self.subscribe_forecast(id, &msg),
            "runewatt/calendars/events" => self.calendar_events(id, &msg),
            "todo/item/list" => self.todo_items(id, &msg, false),
            "todo/item/subscribe" => self.todo_items(id, &msg, true),
            // HA's command, as a call to `todo.move_item`, with that service's checks.
            "todo/item/move" => {
                let mut data = json!({"item": msg.get("uid").cloned().unwrap_or(Value::Null)});
                if let Some(p) = msg.get("previous_uid").filter(|p| !p.is_null()) {
                    data["previous_uid"] = p.clone();
                }
                let call = json!({"domain": "todo", "service": "move_item", "service_data": data,
                    "target": {"entity_id": msg.get("entity_id").cloned().unwrap_or(Value::Null)}});
                self.call_service(id, &call);
            }
            "config/entity_registry/list" => {
                self.out.send(result(id, entity_registry_json(h, &scopes)));
            }
            "config/entity_registry/get" => {
                let entry = msg
                    .get("entity_id")
                    .and_then(Value::as_str)
                    .filter(|e| scopes.reads_registry() || scopes.can_read_entity(e))
                    .and_then(|e| runewatt_core::EntityId::new(e).ok())
                    .and_then(|e| h.registries.entities.get(&e));
                match entry {
                    Some(e) => self.out.send(result(id, json!(e))),
                    None => self.out.send(error(Some(id), "not_found", "Entity not found")),
                };
            }
            "config/entity_registry/list_for_display" => {
                self.out.send(result(id, list_for_display(h, &scopes)));
            }
            "config/device_registry/list" => {
                self.out.send(result(id, device_registry_json(h, &scopes)));
            }
            "config/area_registry/list" => {
                self.out.send(result(id, area_registry_json(h, &scopes)));
            }
            "config/floor_registry/list" => {
                self.out.send(result(id, floor_registry_json(h, &scopes)));
            }
            "config/label_registry/list" => {
                self.out.send(result(id, label_registry_json(h, &scopes)));
            }
            other => {
                // A core command declared in the table but not implemented here is a bug;
                // refuse rather than guess.
                tracing::error!(command = other, "declared core WebSocket command has no handler");
                self.out.send(error(Some(id), "unknown_command", "Unknown command."));
            }
        }
    }

    fn request(&self, id: u64, msg: Value) -> crate::ext::WsRequest {
        crate::ext::WsRequest {
            id,
            msg,
            user_id: self.principal.user.id.clone(),
            is_admin: self.is_admin(),
            scopes: self.principal.scopes.clone(),
            token_id: self.principal.token_id.clone(),
            token_name: self.principal.token_name.clone(),
            principal: self.principal.clone(),
            activity: self.state.activity.clone(),
            binary: self.binary.clone(),
        }
    }

    /// HA's `auth/long_lived_access_token`: a token with *this* token's scopes.
    fn long_lived_token(&mut self, id: u64, msg: &Value) {
        let name = msg.get("client_name").and_then(Value::as_str).unwrap_or("").to_owned();
        let days = msg.get("lifespan").and_then(Value::as_f64).unwrap_or(crate::auth::DEFAULT_TOKEN_DAYS);
        // HA allows multi-year tokens; we cap non-admins at the contract's maximum.
        let expiry = if self.is_admin() && days > crate::auth::MAX_TOKEN_DAYS {
            crate::auth::Expiry::Never
        } else {
            crate::auth::Expiry::Days(days.min(crate::auth::MAX_TOKEN_DAYS))
        };
        let req = crate::auth::MintRequest {
            name,
            scopes: self.principal.scopes.to_strings(),
            expiry,
            kind: crate::auth::TokenKind::User,
            pin: None,
        };
        let minted = self.state.auth.mint(&self.principal, req);
        let failed = minted.as_ref().err().map(ToString::to_string);
        self.state.activity.change(
            &self.principal,
            "auth/long_lived_access_token",
            msg,
            failed.as_deref().map_or(Ok(()), Err),
        );
        match minted {
            Ok((_, token)) => self.out.send(result(id, json!(token))),
            Err(e) => self.out.send(error(Some(id), crate::tokens::ws_code(&e), e.to_string())),
        };
    }

    /// Commands provided by server extensions (`runewatt/*`, `history/*`, ...).
    /// Run an extension's command; an `audit`ed one is recorded with its outcome.
    fn extension(&mut self, id: u64, index: usize, ty: &str, msg: Value, audit: bool) {
        let audit = audit.then(|| (msg.clone(), self.principal.clone(), self.state.activity.clone(), ty.to_owned()));
        let req = self.request(id, msg);
        let exts = self.state.extensions.clone();
        if let Some(ext) = exts.get(index) {
            if let Some(start) = ext.subscribe(ty, &req) {
                match start {
                    Ok(starter) => {
                        self.out.send(result(id, Value::Null));
                        let out = self.out.clone();
                        let sink: crate::ext::EventSink = Arc::new(move |payload| out.send(event_msg(id, payload)));
                        self.subs.insert(id, starter(sink));
                    }
                    Err(e) => {
                        self.out.send(ext_error(id, e));
                    }
                }
                return;
            }
            if let Some(fut) = ext.command(ty, req) {
                let out = self.out.clone();
                tokio::spawn(async move {
                    let reply = fut.await;
                    if let Some((msg, principal, activity, ty)) = audit {
                        let outcome = reply.as_ref().map(|_| ()).map_err(|e| e.message.as_str());
                        activity.change(&principal, &ty, &msg, outcome);
                    }
                    out.send(match reply {
                        Ok(v) => result(id, v),
                        Err(e) => ext_error(id, e),
                    });
                });
                return;
            }
        }
        self.out.send(error(Some(id), "unknown_command", "Unknown command."));
    }

    fn call_service(&mut self, id: u64, msg: &Value) {
        let (Some(domain), Some(service)) =
            (msg.get("domain").and_then(Value::as_str), msg.get("service").and_then(Value::as_str))
        else {
            self.out.send(error(Some(id), "invalid_format", "required key not provided: domain/service"));
            return;
        };
        let data = match msg.get("service_data") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => {
                self.out.send(error(Some(id), "invalid_format", "service_data must be an object"));
                return;
            }
        };
        let target = match msg.get("target") {
            None | Some(Value::Null) => None,
            Some(Value::Object(m)) => Some(m.clone()),
            Some(_) => {
                self.out.send(error(Some(id), "invalid_format", "target must be an object"));
                return;
            }
        };
        if let Err(e) = crate::rest::check_service_call(
            &self.state.runewatt,
            self.scopes(),
            domain,
            service,
            &data,
            target.as_ref(),
        ) {
            let verdict = crate::rest::share_verdict(
                &self.state.runewatt,
                self.scopes(),
                domain,
                service,
                &data,
                target.as_ref(),
            );
            match verdict {
                Some(crate::scope::ShareVerdict::NeedsPin) => {
                    self.out.send(error(Some(id), "pin_required", "Enter this shared dashboard's PIN to do that."));
                }
                Some(_) => {
                    self.out.send(error(Some(id), "unauthorized", "This shared dashboard can't do that."));
                }
                None => {
                    self.out.send(error(
                        Some(id),
                        e.ws_code(),
                        format!("Unauthorized: this token may not call {domain}.{service} on these targets"),
                    ));
                }
            }
            return;
        }
        let return_response = msg.get("return_response").and_then(Value::as_bool).unwrap_or(false);
        let (domain, service) = (domain.to_owned(), service.to_owned());
        let services = self.state.runewatt.services.clone();
        let context = self.context();
        let out = self.out.clone();
        // Run concurrently so a slow action never blocks pings or other commands.
        tokio::spawn(async move {
            let res = services.call(&domain, &service, data, target, context.clone(), return_response).await;
            out.send(match res {
                Ok(resp) => {
                    let mut r = json!({"context": context});
                    if return_response {
                        r["response"] = resp.unwrap_or(json!({}));
                    }
                    result(id, r)
                }
                Err(e @ ServiceError::NotFound { .. }) => error(Some(id), "not_found", e.to_string()),
                Err(e) => error(Some(id), e.ws_code(), e.to_string()),
            });
        });
    }

    /// `runewatt/share/call`: a share link's sensitive control, with its PIN.
    fn share_call(&mut self, id: u64, msg: &Value) {
        if !self.scopes().is_share() {
            self.out.send(error(
                Some(id),
                "unauthorized",
                "Only share links use runewatt/share/call; use call_service.",
            ));
            return;
        }
        let (Some(domain), Some(service)) =
            (msg.get("domain").and_then(Value::as_str), msg.get("service").and_then(Value::as_str))
        else {
            self.out.send(error(Some(id), "invalid_format", "required key not provided: domain/service"));
            return;
        };
        let data = msg.get("service_data").and_then(Value::as_object).cloned().unwrap_or_default();
        let target = msg.get("target").and_then(Value::as_object).cloned();
        let pin = msg.get("pin").and_then(Value::as_str).unwrap_or_default();
        let verdict =
            crate::rest::share_verdict(&self.state.runewatt, self.scopes(), domain, service, &data, target.as_ref());
        if verdict != Some(crate::scope::ShareVerdict::NeedsPin) && verdict != Some(crate::scope::ShareVerdict::Allowed)
        {
            self.out.send(error(Some(id), "unauthorized", "This shared dashboard can't do that."));
            return;
        }
        if let Err(e) = self.state.auth.check_pin(&self.principal.token_id, pin) {
            self.out.send(error(Some(id), e.code(), e.message()));
            return;
        }
        if crate::rest::check_service_call_pin(
            &self.state.runewatt,
            self.scopes(),
            domain,
            service,
            &data,
            target.as_ref(),
            true,
        )
        .is_err()
        {
            self.out.send(error(Some(id), "unauthorized", "This shared dashboard can't do that."));
            return;
        }
        tracing::info!(target: "runewatt::audit", token = ?self.principal.token_name, %domain, %service, "share link used its PIN");
        let (domain, service) = (domain.to_owned(), service.to_owned());
        let services = self.state.runewatt.services.clone();
        let context = self.context();
        let out = self.out.clone();
        tokio::spawn(async move {
            let res = services.call(&domain, &service, data, target, context.clone(), false).await;
            out.send(match res {
                Ok(_) => result(id, json!({"context": context})),
                Err(e) => error(Some(id), e.ws_code(), e.to_string()),
            });
        });
    }

    fn fire_event(&mut self, id: u64, msg: &Value) {
        let Some(event_type) = msg.get("event_type").and_then(Value::as_str).filter(|t| !t.is_empty() && t.len() <= 64)
        else {
            self.out.send(error(Some(id), "invalid_format", "event_type is required (max 64 chars)"));
            return;
        };
        if !self.scopes().can_fire(event_type) {
            self.out.send(error(
                Some(id),
                "unauthorized",
                format!("Unauthorized: this token may not fire {event_type}"),
            ));
            return;
        }
        if event_type == runewatt_core::device_triggers::EVENT {
            self.out.send(error(Some(id), "not_allowed", "Device triggers must come from a registered device"));
            return;
        }
        if event_type == STATE_CHANGED {
            self.out.send(error(Some(id), "not_allowed", "Firing state_changed is not allowed"));
            return;
        }
        let data = match msg.get("event_data") {
            None | Some(Value::Null) => json!({}),
            Some(v @ Value::Object(_)) => v.clone(),
            Some(_) => {
                self.out.send(error(Some(id), "invalid_format", "event_data must be an object"));
                return;
            }
        };
        let context = self.context();
        self.state.runewatt.bus.fire(event_type, data, context.clone());
        self.out.send(result(id, json!({"context": context})));
    }

    fn subscribe_events(&mut self, id: u64, msg: &Value) {
        if !self.room_for_one_more(id) {
            return;
        }
        let event_type = msg
            .get("event_type")
            .and_then(Value::as_str)
            .filter(|t| *t != event_types::MATCH_ALL)
            .map(event_types::canonical);
        let allowed = match event_type {
            Some(t) => self.scopes().can_subscribe(t),
            None => self.scopes().can_subscribe_all(),
        };
        if !allowed {
            self.out.send(error(Some(id), "unauthorized", "Unauthorized"));
            return;
        }
        let mut sub = self.state.runewatt.bus.subscribe(event_type);
        self.out.send(result(id, Value::Null));
        let out = self.out.clone();
        let scopes = self.principal.scopes.clone();
        let runewatt = self.state.runewatt.clone();
        let handle = tokio::spawn(async move {
            while let Some(ev) = sub.recv().await {
                // Judged on what the event is about (resolved call targets, devices, areas);
                // call_service secrets are stripped for non-admins.
                let Some(payload) = crate::event_filter::filter_event(&*scopes, &runewatt, &ev) else { continue };
                if !out.send(event_msg(id, payload)) {
                    break;
                }
            }
        });
        self.subs.insert(id, handle);
    }

    fn subscribe_entities(&mut self, id: u64, msg: &Value) {
        if !self.room_for_one_more(id) {
            return;
        }
        let filter: Option<HashSet<String>> = msg
            .get("entity_ids")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect());
        let scopes = self.principal.scopes.clone();
        let seen = scopes.clone();
        let wanted = move |e: &str| filter.as_ref().is_none_or(|f| f.contains(e)) && scopes.can_read_entity(e);

        // Subscribe before taking the snapshot so no change is lost in between.
        let mut sub = self.state.runewatt.bus.subscribe(Some(STATE_CHANGED));
        self.out.send(result(id, Value::Null));
        let mut initial = Map::new();
        for s in self.state.runewatt.states.all() {
            if wanted(s.entity_id.as_str()) {
                let mut c = s.as_compressed();
                seen.redact_state_json(s.entity_id.as_str(), &mut c);
                initial.insert(s.entity_id.to_string(), c);
            }
        }
        self.out.send(event_msg(id, json!({"a": initial})));

        let out = self.out.clone();
        let handle = tokio::spawn(async move {
            while let Some(ev) = sub.recv().await {
                let Some(entity_id) = ev.data.get("entity_id").and_then(Value::as_str) else { continue };
                if !wanted(entity_id) {
                    continue;
                }
                // Read in place: the event is shared by every subscriber, so no copy of it is made.
                let read = |k: &str| {
                    HState::deserialize(&ev.data[k]).ok().map(|mut s| {
                        seen.redact_position(entity_id, &mut s.attributes);
                        s
                    })
                };
                let (old, new) = (read("old_state"), read("new_state"));
                let payload = match (old, new) {
                    (_, None) => json!({"r": [entity_id]}),
                    (None, Some(n)) => json!({"a": {entity_id: n.as_compressed()}}),
                    (Some(o), Some(n)) => json!({"c": {entity_id: HState::compressed_diff(&o, &n)}}),
                };
                if !out.send(event_msg(id, payload)) {
                    break;
                }
            }
        });
        self.subs.insert(id, handle);
    }

    /// `runewatt/calendars/events`: what the calendar cards show (crate::calendar).
    fn calendar_events(&mut self, id: u64, msg: &Value) {
        let rw = self.state.runewatt.clone();
        let (ids, range) = match crate::calendar::check_request(&rw, self.scopes(), msg) {
            Ok(r) => r,
            Err((code, message)) => {
                self.out.send(error(Some(id), code, message));
                return;
            }
        };
        let out = self.out.clone();
        let context = self.context();
        tokio::spawn(async move {
            match crate::calendar::read_many(&rw, &ids, range, context).await {
                Ok(v) => out.send(result(id, v)),
                Err((code, message)) => out.send(error(Some(id), code, message)),
            };
        });
    }

    fn todo_items(&mut self, id: u64, msg: &Value, subscribe: bool) {
        let Some(entity) = msg.get("entity_id").and_then(Value::as_str).map(str::to_owned) else {
            self.out.send(error(Some(id), "invalid_format", "entity_id is required"));
            return;
        };
        let rw = self.state.runewatt.clone();
        if !entity.starts_with("todo.")
            || !self.scopes().can_read_entity(&entity)
            || rw.states.get_str(&entity).is_none()
        {
            self.out.send(error(Some(id), "not_found", "To-do list not found"));
            return;
        }
        if subscribe && !self.room_for_one_more(id) {
            return;
        }
        let out = self.out.clone();
        // Install the listener before reading, so changes during the initial fetch are seen.
        let mut changes = rw.bus.subscribe(Some(STATE_CHANGED));
        let handle = tokio::spawn(async move {
            let mut last = todo_marker(&rw, &entity);
            let items = todo_items(&rw, &entity).await;
            if !subscribe {
                if let Some(items) = items {
                    out.send(result(id, json!({"items":items})));
                } else {
                    out.send(error(Some(id), "unavailable", "The to-do list could not be read"));
                }
                return;
            }
            out.send(result(id, Value::Null));
            let payload = match items {
                Some(items) => json!({"items":items}),
                None => json!({"items":null,"error":"unavailable"}),
            };
            if !out.send(event_msg(id, payload)) {
                return;
            }
            while let Some(event) = changes.recv().await {
                if event.data.get("entity_id").and_then(Value::as_str) != Some(entity.as_str()) {
                    continue;
                }
                let marker = todo_marker(&rw, &entity);
                if marker == last {
                    continue;
                }
                // Failed reads produce an unavailable update, not a successful empty list.
                let payload = match todo_items(&rw, &entity).await {
                    Some(items) => json!({"items":items}),
                    None => json!({"items":null,"error":"unavailable"}),
                };
                last = marker;
                if !out.send(event_msg(id, payload)) {
                    break;
                }
            }
        });
        if subscribe {
            self.subs.insert(id, handle);
        }
    }

    /// `weather/subscribe_forecast`, as Home Assistant has it: a weather entity's forecasts of one
    /// type, as `{"type", "forecast"}` events, the first right away and another whenever they
    /// change. See [`forecast`] for where they come from.
    fn subscribe_forecast(&mut self, id: u64, msg: &Value) {
        let Some(entity_id) = msg.get("entity_id").and_then(Value::as_str).map(str::to_owned) else {
            self.out.send(error(Some(id), "invalid_format", "required key not provided: entity_id"));
            return;
        };
        let kind = msg.get("forecast_type").and_then(Value::as_str).unwrap_or_default().to_owned();
        if !FORECAST_TYPES.contains(&kind.as_str()) {
            self.out.send(error(Some(id), "invalid_format", "forecast_type must be daily, hourly or twice_daily"));
            return;
        }
        let rw = self.state.runewatt.clone();
        if !entity_id.starts_with("weather.")
            || !self.scopes().can_read_entity(&entity_id)
            || rw.states.get_str(&entity_id).is_none()
        {
            self.out.send(error(Some(id), "not_found", "Weather entity not found"));
            return;
        }
        if !self.room_for_one_more(id) {
            return;
        }
        // Subscribe before the first look so no change is lost in between.
        let mut sub = rw.bus.subscribe(Some(STATE_CHANGED));
        let out = self.out.clone();
        let handle = tokio::spawn(async move {
            let Some(mut last) = forecast(&rw, &entity_id, &kind).await else {
                out.send(error(Some(id), "not_supported", format!("{entity_id} has no {kind} forecast")));
                return;
            };
            out.send(result(id, Value::Null));
            if !out.send(event_msg(id, json!({"type": kind, "forecast": last}))) {
                return;
            }
            while let Some(ev) = sub.recv().await {
                if ev.data.get("entity_id").and_then(Value::as_str) != Some(entity_id.as_str()) {
                    continue;
                }
                // Gone or no longer forecasting: `null`, as Home Assistant sends.
                let now = forecast(&rw, &entity_id, &kind).await.unwrap_or(Value::Null);
                if now != last {
                    last = now;
                    if !out.send(event_msg(id, json!({"type": kind, "forecast": last}))) {
                        break;
                    }
                }
            }
        });
        self.subs.insert(id, handle);
    }
}

const FORECAST_TYPES: &[&str] = &["daily", "hourly", "twice_daily"];

fn todo_marker(rw: &runewatt_core::Runewatt, entity: &str) -> Value {
    rw.states
        .get_str(entity)
        .map_or(Value::Null, |s| json!([s.state, s.attributes.get("items_revision"), s.attributes.get("time_zone")]))
}

async fn todo_items(rw: &runewatt_core::Runewatt, entity: &str) -> Option<Value> {
    let state = rw.states.get_str(entity)?;
    if matches!(state.state.as_str(), "unavailable" | "unknown") {
        return None;
    }
    let answer = rw
        .services
        .call(
            "todo",
            "get_items",
            json!({"status":["needs_action","completed"]}).as_object()?.clone(),
            Some(json!({"entity_id":entity}).as_object()?.clone()),
            Context::new(),
            true,
        )
        .await
        .ok()??;
    answer.get(entity)?.get("items").filter(|v| v.is_array()).cloned()
}

/// A weather entity's forecasts of one type (`daily`, `hourly` or `twice_daily`): its
/// `forecast`, `forecast_hourly` or `forecast_twice_daily` attribute, as plugins' weather
/// entities keep them, or else the answer of `weather.get_forecasts` (a Home Assistant
/// server's, through the bridge, whose entities no longer carry them). `None` if neither has
/// any.
async fn forecast(rw: &runewatt_core::Runewatt, entity_id: &str, kind: &str) -> Option<Value> {
    let attr = match kind {
        "daily" => "forecast",
        "hourly" => "forecast_hourly",
        _ => "forecast_twice_daily",
    };
    let state = rw.states.get_str(entity_id)?;
    if let Some(list) = state.attributes.get(attr).filter(|v| v.is_array()) {
        return Some(list.clone());
    }
    if !rw.services.has_service("weather", "get_forecasts") {
        return None;
    }
    let data = Map::from_iter([("type".to_owned(), json!(kind))]);
    let target = Map::from_iter([("entity_id".to_owned(), json!(entity_id))]);
    let answer =
        rw.services.call("weather", "get_forecasts", data, Some(target), Context::new(), true).await.ok()??;
    answer.get(entity_id)?.get("forecast").filter(|v| v.is_array()).cloned()
}

/// Entity registry, filtered to readable entities unless the token has `registry:read`.
pub(crate) fn entity_registry_json(h: &runewatt_core::Runewatt, scopes: &ScopeSet) -> Value {
    let all = h.registries.entities.list();
    if scopes.reads_registry() {
        return json!(all);
    }
    json!(all.into_iter().filter(|e| scopes.can_read_entity(e.entity_id.as_str())).collect::<Vec<_>>())
}

/// Devices: all with `registry:read`, else those with at least one readable entity.
pub(crate) fn device_registry_json(h: &runewatt_core::Runewatt, scopes: &ScopeSet) -> Value {
    let devices = h.registries.devices.list();
    if scopes.reads_registry() || scopes.reads_all_entities() {
        return json!(devices);
    }
    let visible: HashSet<String> = h
        .registries
        .entities
        .list()
        .into_iter()
        .filter(|e| scopes.can_read_entity(e.entity_id.as_str()))
        .filter_map(|e| e.device_id)
        .collect();
    json!(devices.into_iter().filter(|d| visible.contains(&d.id)).collect::<Vec<_>>())
}

/// Areas: all with `registry:read` (or for tokens that read every entity), otherwise only
/// areas holding at least one readable entity, so area names don't reveal unreadable rooms.
pub(crate) fn area_registry_json(h: &runewatt_core::Runewatt, scopes: &ScopeSet) -> Value {
    let visible = crate::event_filter::visible_area_ids(h, scopes);
    json!(h.registries.areas.list().into_iter().filter(|a| visible.contains(&a.area_id)).collect::<Vec<_>>())
}

/// Floors: all with `registry:read` (or for tokens that read every entity), otherwise only the
/// floors of the areas the token may see.
pub(crate) fn floor_registry_json(h: &runewatt_core::Runewatt, scopes: &ScopeSet) -> Value {
    let visible = crate::event_filter::visible_floor_ids(h, scopes);
    json!(h.registries.floors.list().into_iter().filter(|f| visible.contains(&f.floor_id)).collect::<Vec<_>>())
}

/// Labels: all with `registry:read` (or for tokens that read every entity), otherwise only the
/// labels on readable entities, their devices and their areas.
pub(crate) fn label_registry_json(h: &runewatt_core::Runewatt, scopes: &ScopeSet) -> Value {
    let visible = crate::event_filter::visible_label_ids(h, scopes);
    json!(h.registries.labels.list().into_iter().filter(|l| visible.contains(&l.label_id)).collect::<Vec<_>>())
}

/// HA's `config/entity_registry/list_for_display`: abbreviated keys, nulls omitted.
pub(crate) fn list_for_display(h: &runewatt_core::Runewatt, scopes: &ScopeSet) -> Value {
    const CATEGORIES: [&str; 2] = ["config", "diagnostic"];
    let entities: Vec<Value> = h
        .registries
        .entities
        .list()
        .into_iter()
        .filter(|e| e.disabled_by.is_none())
        .filter(|e| scopes.reads_registry() || scopes.can_read_entity(e.entity_id.as_str()))
        .map(|e| {
            let mut m = Map::new();
            m.insert("ei".into(), json!(e.entity_id));
            m.insert("pl".into(), json!(e.platform));
            if let Some(v) = &e.area_id {
                m.insert("ai".into(), json!(v));
            }
            if let Some(v) = &e.device_id {
                m.insert("di".into(), json!(v));
            }
            if let Some(v) = e.icon.as_ref().or(e.original_icon.as_ref()) {
                m.insert("ic".into(), json!(v));
            }
            if let Some(v) = &e.name {
                m.insert("en".into(), json!(v));
            }
            if let Some(v) = &e.translation_key {
                m.insert("tk".into(), json!(v));
            }
            if let Some(i) = e.entity_category.as_deref().and_then(|c| CATEGORIES.iter().position(|x| *x == c)) {
                m.insert("ec".into(), json!(i));
            }
            if e.hidden_by.is_some() {
                m.insert("hb".into(), json!(true));
            }
            if e.has_entity_name {
                m.insert("hn".into(), json!(true));
            }
            if !e.labels.is_empty() {
                m.insert("lb".into(), json!(e.labels));
            }
            Value::Object(m)
        })
        .collect();
    json!({"entity_categories": {"0": CATEGORIES[0], "1": CATEGORIES[1]}, "entities": entities})
}

#[cfg(test)]
mod outbox_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Review v0.2-rerun M-1: the writer can take a message before the sender has finished
    /// queueing it. With reserve-before-queue the counter never underflows (which used to
    /// panic in debug builds) and never falsely reports a full queue.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_senders_never_underflow_or_falsely_disconnect() {
        const PRODUCERS: usize = 8;
        const PER_PRODUCER: usize = 5_000;
        let (tx, mut rx) = mpsc::channel::<(String, bool)>(PRODUCERS * PER_PRODUCER);
        let budget = Arc::new(ByteBudget::new(MAX_PENDING_BYTES));
        let out = Outbox { tx, kill: Arc::new(Notify::new()), queued: budget.clone() };

        // A fast writer, releasing bytes as soon as it pops each message.
        let writer_budget = budget.clone();
        let writer = tokio::spawn(async move {
            let mut n = 0usize;
            while let Some((text, _)) = rx.recv().await {
                writer_budget.release(text.len());
                n += 1;
            }
            n
        });

        let refused = Arc::new(AtomicUsize::new(0));
        let mut producers = Vec::new();
        for p in 0..PRODUCERS {
            let out = out.clone();
            let refused = refused.clone();
            producers.push(tokio::spawn(async move {
                for i in 0..PER_PRODUCER {
                    // ~200 bytes each: 8 MB in total, well under the 16 MiB budget, so any
                    // refusal is a false "too slow" verdict.
                    let ok = out.send(json!({"id": i, "type": "event", "event": {"p": p, "pad": "x".repeat(150)}}));
                    if !ok {
                        refused.fetch_add(1, Ordering::Relaxed);
                    }
                    if i % 64 == 0 {
                        tokio::task::yield_now().await;
                    }
                }
            }));
        }
        for p in producers {
            p.await.unwrap();
        }
        drop(out);
        let written = writer.await.unwrap();
        assert_eq!(refused.load(Ordering::Relaxed), 0, "no sender may be told the client is too slow");
        assert_eq!(written, PRODUCERS * PER_PRODUCER);
        assert_eq!(budget.used(), 0, "every reserved byte is released exactly once");
    }

    /// An extension's error carries its translation key, as HA's errors do, and only then.
    #[test]
    fn extension_errors_carry_their_translation_key() {
        let args = Map::from_iter([("max".to_owned(), json!(64))]);
        let v = ext_error(
            7,
            crate::ext::WsError::invalid("Hosts: at most 64 hosts").translated("srv.err.too_many_hosts", args),
        );
        assert_eq!(
            v["error"],
            json!({"code": "invalid_format", "message": "Hosts: at most 64 hosts",
                   "translation_key": "srv.err.too_many_hosts", "translation_placeholders": {"max": 64}})
        );
        let plain = ext_error(8, crate::ext::WsError::invalid("nope"));
        assert_eq!(plain["error"], json!({"code": "invalid_format", "message": "nope"}));
    }

    #[test]
    fn budget_never_exceeds_max_under_contention() {
        let budget = Arc::new(ByteBudget::new(10_000));
        let peak = Arc::new(AtomicUsize::new(0));
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let budget = budget.clone();
                let peak = peak.clone();
                std::thread::spawn(move || {
                    for i in 0..20_000 {
                        let n = 1 + (t * 31 + i) % 997;
                        if budget.try_reserve(n) {
                            peak.fetch_max(budget.used(), Ordering::Relaxed);
                            budget.release(n);
                        }
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert!(peak.load(Ordering::Relaxed) <= 10_000);
        assert_eq!(budget.used(), 0);
        // A message bigger than the whole budget is refused and reserves nothing.
        assert!(!budget.try_reserve(10_001));
        assert_eq!(budget.used(), 0);
    }
}
