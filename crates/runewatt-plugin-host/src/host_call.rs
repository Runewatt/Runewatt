//! A plugin's host calls as data: one [`HostCall`] per version-independent operation of the
//! server side ([`HostSide`]) and a [`HostReply`] per result shape. Both are plain owned values
//! with serde derives, so a call can cross a process boundary (docs/process-isolation.md).
//! JSON travels as text, because postcard can't encode `serde_json::Value`.
//!
//! The versioned host impls are the store side ([`crate::runtime::PluginState`]): they only
//! translate WIT types and reach the server side through their [`Link`]. In-process the link
//! hands each call straight over ([`DirectLink`]); in the plugin worker the same values go over
//! its socket (`ipc::worker::WorkerLink`). [`LoopbackLink`] pushes every call and reply through postcard and back
//! first, so the tests that run with it prove each one survives the wire.

use crate::bridge::{
    BridgeError, BridgeResult, Context, EntityDescription, EntityState, Event, HttpResponse, LocaleInfo, LogLevel,
    MediaSource, ResponseMode, ServiceCall, ServiceDescription, WsEvent, WsMessage,
};
use crate::lan_ops::{LanOp, LanReply};
use crate::runtime::HostSide;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Which incoming call an outgoing service call acts for (see
/// [`crate::bridge::call_context_override`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CallScope {
    /// The call the actor announced with `call_started` (the sync contracts run one at a time).
    Ambient,
    /// The scope the guest was in when it made the call (async world; `None`: its own work).
    Pinned(Option<Context>),
}

/// One operation on the plugin's server side, with owned arguments. The variants map one to
/// one onto [`HostSide`]'s methods of the same name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum HostCall {
    // entities
    EntityRegister {
        /// Its `extra` must be empty (`Value` doesn't survive postcard): the guest's text
        /// travels in `extra` below, and the server side checks it. Boxed: by far the largest.
        desc: Box<EntityDescription>,
        extra: Option<String>,
        state: String,
        attributes: String,
    },
    EntityUpdate {
        entity_id: String,
        state: String,
        attributes: String,
    },
    EntityRemove {
        entity_id: String,
    },
    EntityGet {
        entity_id: String,
    },
    // events
    EventFire {
        event_type: String,
        data: String,
    },
    EventSubscribe {
        event_type: String,
        entity_ids: Vec<String>,
    },
    EventUnsubscribe {
        event_type: String,
    },
    // services
    ServiceRegister {
        domain: String,
        service: String,
        name: Option<String>,
        description: Option<String>,
        fields_schema: Option<String>,
        response: ResponseMode,
    },
    ServiceCall {
        domain: String,
        service: String,
        target_entity_ids: Vec<String>,
        return_response: bool,
        data: String,
        scope: CallScope,
    },
    // storage
    StorageGet {
        key: String,
    },
    StorageSet {
        key: String,
        value: Vec<u8>,
    },
    StorageDelete {
        key: String,
    },
    StorageList {
        prefix: String,
    },
    // log, config, host info
    Log {
        level: LogLevel,
        message: String,
    },
    Config,
    Capabilities,
    // timers
    TimerTimeout {
        delay_ms: u64,
    },
    TimerInterval {
        period_ms: u64,
    },
    TimerCancel {
        id: u64,
    },
    TimerSchedule {
        key: String,
        delay_ms: u64,
        repeat_ms: Option<u64>,
    },
    TimerCancelKey {
        key: String,
    },
    // http
    HttpFetch {
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        timeout_ms: Option<u32>,
    },
    // locale
    Locale,
    Translate {
        /// `None`: the server language.
        language: Option<String>,
        key: String,
        args: Vec<(String, String)>,
    },
    // lan, udp, ble, serial
    Lan(LanOp),
    // backup
    BackupRead {
        transfer: String,
        offset: u64,
        len: u32,
    },
    BackupWrite {
        transfer: String,
        offset: u64,
        data: Vec<u8>,
    },
    // Async world only: the guest's `call-scope`, checked store-side against `inflight`. From a
    // plugin worker, the server checks the context is one of the instance's calls in flight
    // (`ipc/flow.rs`).
    CallStarted {
        context: Context,
    },
    CallFinished,
    /// Async world in a plugin worker: open a subscription as a stream the worker numbers
    /// `stream`. Its events come as `StreamEvent` frames. In-process, [`HostLink::event_stream`]
    /// hands over the channel itself instead.
    EventStream {
        stream: u64,
        event_type: String,
        entity_ids: Vec<String>,
    },
    InventoryReconcile {
        keep: Vec<String>,
    },
    HttpStreamOpen {
        url: String,
        headers: Vec<(String, String)>,
        timeout_ms: u32,
    },
    HttpStreamHead {
        id: u64,
    },
    HttpStreamRead {
        id: u64,
        max_bytes: u32,
        timeout_ms: u32,
    },
    HttpStreamClose {
        id: u64,
    },
    WebSocketOpen {
        url: String,
        headers: Vec<(String, String)>,
        protocols: Vec<String>,
        timeout_ms: u32,
    },
    WebSocketSend {
        id: u64,
        message: WsMessage,
    },
    WebSocketReceive {
        id: u64,
        timeout_ms: u32,
    },
    /// `close`: the code and reason to send; `None` when the plugin dropped the socket.
    WebSocketClose {
        id: u64,
        close: Option<(u16, String)>,
    },
    /// `runewatt:smtp`: send `mail`, or with `None` only connect, secure and sign in (`check`).
    Smtp {
        server: crate::smtp::Server,
        mail: Option<crate::smtp::Mail>,
    },
    /// `runewatt:scan`: the hosts the server's last scan matched to this plugin's manifest.
    /// Answered with `Lan(LanReply::ScanMatches)`.
    ScanMatches,
    /// `runewatt:media-relay`: an address speakers can fetch `source` from, as `Text`.
    MediaRelayPublish {
        source: MediaSource,
        ttl_s: u32,
        suffix: String,
    },
    MediaRelayRevoke {
        url: String,
    },
}

/// An opened WebSocket: its handle and the subprotocol the server chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WsOpened {
    pub id: u64,
    pub protocol: Option<String>,
}

/// [`EntityState`] with its attributes as JSON text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EntityStateText {
    pub entity_id: String,
    pub state: String,
    pub attributes: String,
    pub last_changed: String,
    pub last_updated: String,
    pub context: Context,
}

impl From<EntityState> for EntityStateText {
    fn from(s: EntityState) -> Self {
        EntityStateText {
            entity_id: s.entity_id,
            state: s.state,
            attributes: s.attributes.to_string(),
            last_changed: s.last_changed,
            last_updated: s.last_updated,
            context: s.context,
        }
    }
}

/// What a [`HostCall`] returned, by shape, or the error the plugin sees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum HostReply {
    Done,
    /// An entity id, the config, a translation.
    Text(String),
    /// A service call's response (JSON).
    MaybeText(Option<String>),
    MaybeBytes(Option<Vec<u8>>),
    /// Storage keys, granted capabilities.
    Strings(Vec<String>),
    TimerId(u64),
    Entity(Option<EntityStateText>),
    Http(HttpResponse),
    Locale(LocaleInfo),
    Lan(LanReply),
    WebSocket(WsOpened),
    WebSocketEvent(Option<WsEvent>),
    /// How an SMTP session ended. Its own error type, so the plugin can tell a refused
    /// password from a refused recipient.
    Smtp(Result<(), crate::smtp::SmtpError>),
    Error(BridgeError),
}

/// `into_<shape>()`: the reply's value if it has that shape, its error if it is one, else an
/// `Internal` error (the server side answered with the wrong shape, which is a host bug).
macro_rules! accessors {
    ($($method:ident: $variant:ident => $t:ty;)*) => {
        impl HostReply {
            $(
                pub(crate) fn $method(self) -> BridgeResult<$t> {
                    match self {
                        HostReply::$variant(v) => Ok(v),
                        HostReply::Error(e) => Err(e),
                        other => Err(other.unexpected(stringify!($variant))),
                    }
                }
            )*
        }
    };
}

accessors! {
    into_text: Text => String;
    into_maybe_text: MaybeText => Option<String>;
    into_maybe_bytes: MaybeBytes => Option<Vec<u8>>;
    into_strings: Strings => Vec<String>;
    into_timer_id: TimerId => u64;
    into_entity: Entity => Option<EntityStateText>;
    into_http: Http => HttpResponse;
    into_locale: Locale => LocaleInfo;
    into_lan: Lan => LanReply;
    into_websocket: WebSocket => WsOpened;
    into_websocket_event: WebSocketEvent => Option<WsEvent>;
    into_smtp: Smtp => Result<(), crate::smtp::SmtpError>;
}

impl HostReply {
    pub(crate) fn into_unit(self) -> BridgeResult<()> {
        match self {
            HostReply::Done => Ok(()),
            HostReply::Error(e) => Err(e),
            other => Err(other.unexpected("Done")),
        }
    }

    fn shape(&self) -> &'static str {
        match self {
            HostReply::Done => "Done",
            HostReply::Text(_) => "Text",
            HostReply::MaybeText(_) => "MaybeText",
            HostReply::MaybeBytes(_) => "MaybeBytes",
            HostReply::Strings(_) => "Strings",
            HostReply::TimerId(_) => "TimerId",
            HostReply::Entity(_) => "Entity",
            HostReply::Http(_) => "Http",
            HostReply::Locale(_) => "Locale",
            HostReply::Lan(_) => "Lan",
            HostReply::WebSocket(_) => "WebSocket",
            HostReply::WebSocketEvent(_) => "WebSocketEvent",
            HostReply::Smtp(_) => "Smtp",
            HostReply::Error(_) => "Error",
        }
    }

    fn unexpected(&self, want: &str) -> BridgeError {
        BridgeError::Internal(format!("host call returned {}, expected {want}", self.shape()))
    }
}

pub(crate) type ReplyFuture = Pin<Box<dyn Future<Output = HostReply> + Send>>;
pub(crate) type StreamFuture = Pin<Box<dyn Future<Output = BridgeResult<mpsc::Receiver<Event>>> + Send>>;

/// How the store side reaches the server side. Futures are boxed and `'static` so the async
/// world can clone the link out of the store and await a call without holding the store.
pub(crate) trait HostLink: Send + Sync {
    fn call(&self, call: HostCall) -> ReplyFuture;

    /// Async world only: a subscription delivered as a channel (`stream<event>`). In-process the
    /// channel itself is handed over; a plugin worker's link sends [`HostCall::EventStream`] and
    /// is fed from the socket.
    fn event_stream(&self, event_type: String, entity_ids: Vec<String>) -> StreamFuture;
}

/// The in-process link: each call goes straight to the server side, nothing is encoded.
pub(crate) struct DirectLink(Arc<HostSide>);

impl HostLink for DirectLink {
    fn call(&self, call: HostCall) -> ReplyFuture {
        let host = self.0.clone();
        Box::pin(async move { host.handle(call).await })
    }

    fn event_stream(&self, event_type: String, entity_ids: Vec<String>) -> StreamFuture {
        let host = self.0.clone();
        Box::pin(async move { host.event_stream(event_type, entity_ids).await })
    }
}

/// Like [`DirectLink`], but every call and reply is encoded with postcard and decoded again on
/// the way, as a plugin worker will send them. For tests (`PluginManager::with_wire_loopback`).
pub(crate) struct LoopbackLink(Arc<HostSide>);

/// Encode `v` with postcard and decode it again. A value that doesn't survive unchanged is a
/// host bug the tests must catch, so this panics instead of returning an error.
fn through_wire<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(v: T) -> T {
    let bytes = postcard::to_allocvec(&v).unwrap_or_else(|e| panic!("{v:?} does not encode: {e}"));
    let back: T = postcard::from_bytes(&bytes).unwrap_or_else(|e| panic!("{v:?} does not decode: {e}"));
    assert_eq!(back, v, "changed on the wire");
    back
}

impl HostLink for LoopbackLink {
    fn call(&self, call: HostCall) -> ReplyFuture {
        let host = self.0.clone();
        let call = through_wire(call);
        Box::pin(async move { through_wire(host.handle(call).await) })
    }

    fn event_stream(&self, event_type: String, entity_ids: Vec<String>) -> StreamFuture {
        // Async world only, never encoded (see `HostLink::event_stream`).
        let host = self.0.clone();
        Box::pin(async move { host.event_stream(event_type, entity_ids).await })
    }
}

/// The store side's handle on its link, with a typed method per [`HostCall`]. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Link(Arc<dyn HostLink>);

impl Link {
    pub(crate) fn direct(host: Arc<HostSide>) -> Self {
        Link(Arc::new(DirectLink(host)))
    }

    pub(crate) fn loopback(host: Arc<HostSide>) -> Self {
        Link(Arc::new(LoopbackLink(host)))
    }

    /// Any other link (the plugin worker's, which sends each call over its socket).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "the plugin worker runs only on Linux"))]
    pub(crate) fn custom(link: Arc<dyn HostLink>) -> Self {
        Link(link)
    }

    pub(crate) async fn call(&self, call: HostCall) -> HostReply {
        self.0.call(call).await
    }

    pub(crate) async fn inventory_reconcile(&self, keep: Vec<String>) -> BridgeResult<()> {
        self.call(HostCall::InventoryReconcile { keep }).await.into_unit()
    }

    pub(crate) async fn media_relay_publish(
        &self,
        source: MediaSource,
        ttl_s: u32,
        suffix: String,
    ) -> BridgeResult<String> {
        self.call(HostCall::MediaRelayPublish { source, ttl_s, suffix }).await.into_text()
    }

    pub(crate) async fn media_relay_revoke(&self, url: String) {
        let _ = self.call(HostCall::MediaRelayRevoke { url }).await;
    }

    pub(crate) async fn scan_matches(&self) -> BridgeResult<Vec<runewatt_lan::ScanMatch>> {
        self.call(HostCall::ScanMatches).await.into_lan()?.into_scan_matches()
    }

    pub(crate) async fn entity_register(
        &self,
        desc: EntityDescription,
        extra: Option<String>,
        state: String,
        attributes: String,
    ) -> BridgeResult<String> {
        let desc = Box::new(desc);
        self.call(HostCall::EntityRegister { desc, extra, state, attributes }).await.into_text()
    }

    pub(crate) async fn entity_update(&self, entity_id: String, state: String, attributes: String) -> BridgeResult<()> {
        self.call(HostCall::EntityUpdate { entity_id, state, attributes }).await.into_unit()
    }

    pub(crate) async fn entity_remove(&self, entity_id: String) -> BridgeResult<()> {
        self.call(HostCall::EntityRemove { entity_id }).await.into_unit()
    }

    pub(crate) async fn entity_get(&self, entity_id: String) -> BridgeResult<Option<EntityStateText>> {
        self.call(HostCall::EntityGet { entity_id }).await.into_entity()
    }

    pub(crate) async fn event_fire(&self, event_type: String, data: String) -> BridgeResult<()> {
        self.call(HostCall::EventFire { event_type, data }).await.into_unit()
    }

    pub(crate) async fn event_subscribe(&self, event_type: String, entity_ids: Vec<String>) -> BridgeResult<()> {
        self.call(HostCall::EventSubscribe { event_type, entity_ids }).await.into_unit()
    }

    pub(crate) async fn event_unsubscribe(&self, event_type: String) -> BridgeResult<()> {
        self.call(HostCall::EventUnsubscribe { event_type }).await.into_unit()
    }

    pub(crate) async fn event_stream(
        &self,
        event_type: String,
        entity_ids: Vec<String>,
    ) -> BridgeResult<mpsc::Receiver<Event>> {
        self.0.event_stream(event_type, entity_ids).await
    }

    pub(crate) async fn service_register(&self, desc: ServiceDescription) -> BridgeResult<()> {
        let ServiceDescription { domain, service, name, description, fields_schema, response } = desc;
        let fields_schema = fields_schema.map(|s| s.to_string());
        self.call(HostCall::ServiceRegister { domain, service, name, description, fields_schema, response })
            .await
            .into_unit()
    }

    /// An outgoing service call in the sync contracts. `call.data` is ignored: the guest's JSON
    /// text is `data`. Returns the response as JSON text.
    pub(crate) async fn service_call(&self, call: ServiceCall, data: String) -> BridgeResult<Option<String>> {
        self.service_call_in(call, data, CallScope::Ambient).await
    }

    pub(crate) async fn service_call_in(
        &self,
        call: ServiceCall,
        data: String,
        scope: CallScope,
    ) -> BridgeResult<Option<String>> {
        let ServiceCall { domain, service, target_entity_ids, return_response, .. } = call;
        self.call(HostCall::ServiceCall { domain, service, target_entity_ids, return_response, data, scope })
            .await
            .into_maybe_text()
    }

    pub(crate) async fn storage_get(&self, key: String) -> BridgeResult<Option<Vec<u8>>> {
        self.call(HostCall::StorageGet { key }).await.into_maybe_bytes()
    }

    pub(crate) async fn storage_set(&self, key: String, value: Vec<u8>) -> BridgeResult<()> {
        self.call(HostCall::StorageSet { key, value }).await.into_unit()
    }

    pub(crate) async fn storage_delete(&self, key: String) -> BridgeResult<()> {
        self.call(HostCall::StorageDelete { key }).await.into_unit()
    }

    pub(crate) async fn storage_list(&self, prefix: String) -> BridgeResult<Vec<String>> {
        self.call(HostCall::StorageList { prefix }).await.into_strings()
    }

    pub(crate) async fn timer_timeout(&self, delay_ms: u64) -> BridgeResult<u64> {
        self.call(HostCall::TimerTimeout { delay_ms }).await.into_timer_id()
    }

    pub(crate) async fn timer_interval(&self, period_ms: u64) -> BridgeResult<u64> {
        self.call(HostCall::TimerInterval { period_ms }).await.into_timer_id()
    }

    pub(crate) async fn timer_schedule(&self, key: String, delay_ms: u64, repeat_ms: Option<u64>) -> BridgeResult<()> {
        self.call(HostCall::TimerSchedule { key, delay_ms, repeat_ms }).await.into_unit()
    }

    pub(crate) async fn http_fetch(
        &self,
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        timeout_ms: Option<u32>,
    ) -> BridgeResult<HttpResponse> {
        self.call(HostCall::HttpFetch { method, url, headers, body, timeout_ms }).await.into_http()
    }

    /// One LAN-family call (`runewatt:lan`, `udp`, `ble`, `serial`).
    pub(crate) async fn lan_op(&self, op: LanOp) -> BridgeResult<LanReply> {
        self.call(HostCall::Lan(op)).await.into_lan()
    }

    // The contract can't fail the next few: a reply of the wrong shape (a host bug) reads as
    // nothing.

    pub(crate) async fn log(&self, level: LogLevel, message: String) {
        let _ = self.call(HostCall::Log { level, message }).await;
    }

    pub(crate) async fn config(&self) -> String {
        self.call(HostCall::Config).await.into_text().unwrap_or_default()
    }

    /// The capability strings the user granted, in manifest syntax.
    pub(crate) async fn capabilities(&self) -> Vec<String> {
        self.call(HostCall::Capabilities).await.into_strings().unwrap_or_default()
    }

    pub(crate) async fn timer_cancel(&self, id: u64) {
        let _ = self.call(HostCall::TimerCancel { id }).await;
    }

    pub(crate) async fn timer_cancel_key(&self, key: String) {
        let _ = self.call(HostCall::TimerCancelKey { key }).await;
    }

    pub(crate) async fn locale(&self) -> LocaleInfo {
        self.call(HostCall::Locale).await.into_locale().unwrap_or_default()
    }

    pub(crate) async fn translate(&self, language: Option<String>, key: String, args: Vec<(String, String)>) -> String {
        self.call(HostCall::Translate { language, key, args }).await.into_text().unwrap_or_default()
    }

    pub(crate) async fn backup_read(&self, transfer: String, offset: u64, len: u32) -> BridgeResult<Vec<u8>> {
        Ok(self.call(HostCall::BackupRead { transfer, offset, len }).await.into_maybe_bytes()?.unwrap_or_default())
    }

    pub(crate) async fn backup_write(&self, transfer: String, offset: u64, data: Vec<u8>) -> BridgeResult<()> {
        self.call(HostCall::BackupWrite { transfer, offset, data }).await.into_unit()
    }

    pub(crate) async fn call_started(&self, context: Context) {
        let _ = self.call(HostCall::CallStarted { context }).await;
    }

    pub(crate) async fn call_finished(&self) {
        let _ = self.call(HostCall::CallFinished).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::DeviceInfo;

    fn ctx() -> Context {
        Context { id: "01JDCTX".into(), parent_id: Some("01JDPARENT".into()), user_id: None }
    }

    /// One of every call. The match in `index` has no wildcard, so a new variant fails to
    /// compile here until it gets an index (and a sample, or the count check fails).
    fn every_call() -> Vec<HostCall> {
        use HostCall as C;
        let mut desc = EntityDescription::new("sensor", "den_temp");
        desc.name = Some("Den".into());
        desc.device = Some(DeviceInfo {
            identifiers: vec!["den".into()],
            name: "Den sensor".into(),
            connections: vec![("mac".into(), "aa:bb:cc:dd:ee:ff".into())],
            ..Default::default()
        });
        let attrs = || r#"{"unit":"°C","nested":{"a":[1,2.5,null,true]}}"#.to_string();
        vec![
            C::EntityRegister {
                desc: Box::new(desc),
                extra: Some(r#"{"translation_key":"temp"}"#.into()),
                state: "21.5".into(),
                attributes: attrs(),
            },
            C::EntityUpdate { entity_id: "sensor.den_temp".into(), state: "22".into(), attributes: attrs() },
            C::EntityRemove { entity_id: "sensor.den_temp".into() },
            C::EntityGet { entity_id: "light.kitchen".into() },
            C::EventFire { event_type: "demo_ping".into(), data: attrs() },
            C::EventSubscribe { event_type: "state_changed".into(), entity_ids: vec!["light.*".into()] },
            C::EventUnsubscribe { event_type: "state_changed".into() },
            C::ServiceRegister {
                domain: "demo".into(),
                service: "ping".into(),
                name: Some("Ping".into()),
                description: None,
                fields_schema: Some(r#"{"type":"object"}"#.into()),
                response: ResponseMode::Optional,
            },
            C::ServiceCall {
                domain: "light".into(),
                service: "turn_on".into(),
                target_entity_ids: vec!["light.kitchen".into()],
                return_response: false,
                data: r#"{"brightness":128}"#.into(),
                scope: CallScope::Ambient,
            },
            C::StorageGet { key: "k".into() },
            C::StorageSet { key: "k".into(), value: vec![0, 1, 0xff] },
            C::StorageDelete { key: "k".into() },
            C::StorageList { prefix: String::new() },
            C::Log { level: LogLevel::Warn, message: "line\nwith a newline".into() },
            C::Config,
            C::Capabilities,
            C::TimerTimeout { delay_ms: 1000 },
            C::TimerInterval { period_ms: 60_000 },
            C::TimerCancel { id: 7 },
            C::TimerSchedule { key: "poll".into(), delay_ms: 0, repeat_ms: Some(30_000) },
            C::TimerCancelKey { key: "poll".into() },
            C::HttpFetch {
                method: "POST".into(),
                url: "https://api.example.com/v1".into(),
                headers: vec![("authorization".into(), "Bearer x".into())],
                body: Some(b"{}".to_vec()),
                timeout_ms: Some(5000),
            },
            C::Locale,
            C::Translate {
                language: Some("fr-CA".into()),
                key: "entity.sensor.temp.name".into(),
                args: vec![("n".into(), "2".into())],
            },
            C::Lan(LanOp::TcpWrite { conn: 3, data: vec![1, 2, 3] }),
            C::BackupRead { transfer: "t1".into(), offset: 1 << 20, len: 1 << 20 },
            C::BackupWrite { transfer: "t1".into(), offset: 0, data: vec![0, 0xff] },
            C::CallStarted { context: ctx() },
            C::CallFinished,
            C::EventStream { stream: 3, event_type: "state_changed".into(), entity_ids: vec!["light.den".into()] },
            C::InventoryReconcile { keep: vec!["sensor.connection".into()] },
            C::HttpStreamOpen { url: "https://api.example.com/events".into(), headers: vec![], timeout_ms: 5000 },
            C::HttpStreamHead { id: 1 },
            C::HttpStreamRead { id: 1, max_bytes: 8192, timeout_ms: 1 },
            C::HttpStreamClose { id: 1 },
            C::WebSocketOpen {
                url: "wss://api.example.com/mqtt?X-Amz-Signature=ab".into(),
                headers: vec![("Authorization".into(), "Bearer x".into())],
                protocols: vec!["mqtt".into()],
                timeout_ms: 5000,
            },
            C::WebSocketSend { id: 1, message: WsMessage::Binary(vec![0x10, 0]) },
            C::WebSocketReceive { id: 1, timeout_ms: 0 },
            C::WebSocketClose { id: 1, close: Some((1000, "bye".into())) },
            C::Smtp {
                server: crate::smtp::Server {
                    host: "smtp.example.com".into(),
                    port: 587,
                    security: crate::smtp::Security::StartTls,
                    login: Some(crate::smtp::Login { username: "me".into(), password: "pw".into() }),
                    timeout_ms: 0,
                },
                mail: Some(crate::smtp::Mail {
                    from: "home@example.com".into(),
                    from_name: Some("Home".into()),
                    to: vec!["me@example.org".into()],
                    subject: "Leak".into(),
                    body: "Water under the sink".into(),
                }),
            },
            C::ScanMatches,
            C::MediaRelayPublish {
                source: MediaSource {
                    url: "http://192.168.1.20:4533/rest/stream?id=1&u=me&t=ab&s=cd".into(),
                    headers: vec![("X-API-Key".into(), "k".into())],
                    local: true,
                },
                ttl_s: 3600,
                suffix: "mp3".into(),
            },
            C::MediaRelayRevoke { url: "http://192.168.1.5:9288/api/media_relay/00.mp3".into() },
        ]
    }

    fn index(call: &HostCall) -> usize {
        use HostCall as C;
        match call {
            C::EntityRegister { .. } => 0,
            C::EntityUpdate { .. } => 1,
            C::EntityRemove { .. } => 2,
            C::EntityGet { .. } => 3,
            C::EventFire { .. } => 4,
            C::EventSubscribe { .. } => 5,
            C::EventUnsubscribe { .. } => 6,
            C::ServiceRegister { .. } => 7,
            C::ServiceCall { .. } => 8,
            C::StorageGet { .. } => 9,
            C::StorageSet { .. } => 10,
            C::StorageDelete { .. } => 11,
            C::StorageList { .. } => 12,
            C::Log { .. } => 13,
            C::Config => 14,
            C::Capabilities => 15,
            C::TimerTimeout { .. } => 16,
            C::TimerInterval { .. } => 17,
            C::TimerCancel { .. } => 18,
            C::TimerSchedule { .. } => 19,
            C::TimerCancelKey { .. } => 20,
            C::HttpFetch { .. } => 21,
            C::Locale => 22,
            C::Translate { .. } => 23,
            C::Lan(_) => 24,
            C::CallStarted { .. } => 25,
            C::CallFinished => 26,
            C::EventStream { .. } => 27,
            C::BackupRead { .. } => 28,
            C::BackupWrite { .. } => 29,
            C::InventoryReconcile { .. } => 30,
            C::HttpStreamOpen { .. } => 31,
            C::HttpStreamHead { .. } => 32,
            C::HttpStreamRead { .. } => 33,
            C::HttpStreamClose { .. } => 34,
            C::WebSocketOpen { .. } => 35,
            C::WebSocketSend { .. } => 36,
            C::WebSocketReceive { .. } => 37,
            C::WebSocketClose { .. } => 38,
            C::Smtp { .. } => 39,
            C::ScanMatches => 40,
            C::MediaRelayPublish { .. } => 41,
            C::MediaRelayRevoke { .. } => 42,
        }
    }
    const CALLS: usize = 43;

    /// One of every reply, in declaration order (checked against `shape`).
    fn every_reply() -> Vec<HostReply> {
        use HostReply as R;
        vec![
            R::Done,
            R::Text("sensor.den_temp".into()),
            R::MaybeText(Some(r#"{"ok":true}"#.into())),
            R::MaybeBytes(Some(vec![0, 0xff])),
            R::Strings(vec!["entities:read:light.*".into(), "network:http".into()]),
            R::TimerId(42),
            R::Entity(Some(EntityStateText {
                entity_id: "light.kitchen".into(),
                state: "on".into(),
                attributes: r#"{"brightness":128}"#.into(),
                last_changed: "2026-11-29T10:00:00Z".into(),
                last_updated: "2026-11-29T10:00:01Z".into(),
                context: ctx(),
            })),
            R::Http(HttpResponse { status: 204, headers: vec![("etag".into(), "x".into())], body: vec![] }),
            R::Locale(LocaleInfo { country: Some("CA".into()), ..LocaleInfo::default() }),
            R::Lan(LanReply::Handle(9)),
            R::WebSocket(WsOpened { id: 2, protocol: Some("mqtt".into()) }),
            R::WebSocketEvent(Some(WsEvent::Message(WsMessage::Text("hi".into())))),
            R::Smtp(Err(crate::smtp::SmtpError::Auth(535))),
            R::Error(BridgeError::Denied("calling light.turn_on requires services:call:light".into())),
        ]
    }

    fn round_trip<T>(v: &T)
    where
        T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let bytes = postcard::to_allocvec(v).expect("postcard encode");
        let back: T = postcard::from_bytes(&bytes).expect("postcard decode");
        assert_eq!(&back, v, "postcard");
        let json = serde_json::to_string(v).expect("json encode");
        let back: T = serde_json::from_str(&json).expect("json decode");
        assert_eq!(&back, v, "json: {json}");
    }

    #[test]
    fn host_calls_and_replies_round_trip_through_postcard_and_json() {
        let mut seen = [false; CALLS];
        for call in &every_call() {
            seen[index(call)] = true;
            round_trip(call);
        }
        assert!(seen.iter().all(|s| *s), "every HostCall variant needs a sample: {seen:?}");

        let replies = every_reply();
        let shapes: Vec<&str> = replies.iter().map(HostReply::shape).collect();
        let want = [
            "Done",
            "Text",
            "MaybeText",
            "MaybeBytes",
            "Strings",
            "TimerId",
            "Entity",
            "Http",
            "Locale",
            "Lan",
            "WebSocket",
            "WebSocketEvent",
            "Smtp",
            "Error",
        ];
        assert_eq!(shapes, want, "every HostReply variant needs a sample");
        for reply in &replies {
            round_trip(reply);
        }
        for scope in [CallScope::Pinned(None), CallScope::Pinned(Some(ctx()))] {
            round_trip(&HostCall::ServiceCall {
                domain: "notify".into(),
                service: "send".into(),
                target_entity_ids: vec![],
                return_response: true,
                data: "{}".into(),
                scope,
            });
        }
        for reply in [
            HostReply::MaybeText(None),
            HostReply::MaybeBytes(None),
            HostReply::Entity(None),
            HostReply::WebSocketEvent(None),
            HostReply::WebSocketEvent(Some(WsEvent::Closed { code: 1006, reason: String::new() })),
            HostReply::Smtp(Ok(())),
            HostReply::Smtp(Err(crate::smtp::SmtpError::Unavailable("try later".into()))),
        ] {
            round_trip(&reply);
        }
    }

    #[test]
    fn a_reply_of_the_wrong_shape_is_an_internal_error() {
        assert_eq!(HostReply::TimerId(3).into_timer_id().unwrap(), 3);
        let denied = BridgeError::Denied("no".into());
        assert_eq!(HostReply::Error(denied.clone()).into_text(), Err(denied));
        match HostReply::Done.into_strings() {
            Err(BridgeError::Internal(m)) => assert_eq!(m, "host call returned Done, expected Strings"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(HostReply::Text(String::new()).into_unit(), Err(BridgeError::Internal(_))));
    }

    /// The loopback link's codec check passes values through unchanged.
    #[test]
    fn the_loopback_codec_keeps_every_value() {
        for call in every_call() {
            assert_eq!(through_wire(call.clone()), call);
        }
        for reply in every_reply() {
            assert_eq!(through_wire(reply.clone()), reply);
        }
    }
}
