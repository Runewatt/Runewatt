//! An in-memory [`HostBridge`] that behaves like a tiny Home Assistant core:
//! state machine, entity registry, event bus, service routing (including
//! entity services routed to the owning plugin), per-plugin storage and a fake
//! HTTP client. Used by tests and handy for plugin authors' own test harnesses.

use crate::bridge::*;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

#[derive(Default)]
struct Inner {
    states: BTreeMap<String, EntityState>,
    registry: HashMap<(String, String), String>,
    owners: HashMap<String, String>,
    services: HashMap<(String, String), String>,
    handlers: HashMap<String, Arc<dyn PluginHandler>>,
    subs: Vec<(String, String, mpsc::Sender<Event>)>,
    storage: HashMap<String, BTreeMap<String, Vec<u8>>>,
    events: Vec<Event>,
    http: Vec<(String, HttpRequest)>,
    logs: Vec<(String, LogLevel, String)>,
    stopped: Vec<(String, StopReason)>,
    /// Context of the routed call each plugin is serving (`call_started`).
    serving: HashMap<String, Context>,
    /// Service calls plugins made: (plugin, "domain.service", the call it was made for).
    outgoing: Vec<(String, String, Option<Context>)>,
}

#[derive(Default)]
pub struct MemoryBridge {
    inner: Mutex<Inner>,
    ctx_counter: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    pub(crate) http_stream_replies: Mutex<std::collections::VecDeque<TestStreamReply>>,
    websockets: Mutex<Option<WebSocketFactory>>,
    websocket_requests: Mutex<Vec<(String, WebSocketRequest)>>,
    smtp: Mutex<Option<SmtpFactory>>,
    smtp_tls: Mutex<Option<Arc<rustls::ClientConfig>>>,
    smtp_connects: Mutex<Vec<(String, String, u16)>>,
    scan_matches: Mutex<HashMap<String, Vec<runewatt_lan::ScanMatch>>>,
    scan_reads: std::sync::atomic::AtomicUsize,
}

/// Connects the [`MemoryBridge`]'s mail servers (see [`MemoryBridge::set_smtp`]): given the
/// host and port, a stream to the fake server.
pub type SmtpFactory = Arc<dyn Fn(&str, u16) -> BridgeResult<Box<dyn SmtpStream>> + Send + Sync>;

/// Opens the [`MemoryBridge`]'s WebSockets (see [`MemoryBridge::set_websockets`]).
pub type WebSocketFactory =
    Arc<dyn Fn(&WebSocketRequest) -> BridgeResult<(Option<String>, Box<dyn WebSocket>)> + Send + Sync>;

/// The far end of a [`MemoryWebSocket`]: what the plugin sent, what it will receive, and
/// whether it closed or dropped the socket.
#[derive(Clone, Default)]
pub struct WsPeer(Arc<Mutex<WsPeerState>>);

#[derive(Default)]
struct WsPeerState {
    echo: bool,
    inbound: std::collections::VecDeque<WsEvent>,
    sent: Vec<WsMessage>,
    closed: Option<(u16, String)>,
    dropped: usize,
}

impl WsPeer {
    /// A peer that sends every message straight back.
    pub fn echo() -> Self {
        let peer = WsPeer::default();
        peer.0.lock().unwrap().echo = true;
        peer
    }
    /// Queue an event for the plugin.
    pub fn push(&self, event: WsEvent) {
        self.0.lock().unwrap().inbound.push_back(event);
    }
    pub fn sent(&self) -> Vec<WsMessage> {
        self.0.lock().unwrap().sent.clone()
    }
    /// The close frame the plugin sent, if it closed the socket.
    pub fn closed(&self) -> Option<(u16, String)> {
        self.0.lock().unwrap().closed.clone()
    }
    /// How many times the socket was released (0 or 1).
    pub fn dropped(&self) -> usize {
        self.0.lock().unwrap().dropped
    }
}

/// An in-memory WebSocket for tests, connected to a [`WsPeer`].
pub struct MemoryWebSocket(WsPeer);

impl MemoryWebSocket {
    pub fn new(peer: WsPeer) -> Self {
        MemoryWebSocket(peer)
    }
}

impl Drop for MemoryWebSocket {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().dropped += 1;
    }
}

#[async_trait]
impl WebSocket for MemoryWebSocket {
    async fn send(&mut self, message: WsMessage) -> BridgeResult<()> {
        let mut peer = self.0.0.lock().unwrap();
        if peer.closed.is_some() {
            return Err(BridgeError::Unavailable("WebSocket is closed".into()));
        }
        if peer.echo {
            peer.inbound.push_back(WsEvent::Message(message.clone()));
        }
        peer.sent.push(message);
        Ok(())
    }
    async fn receive(&mut self, timeout: std::time::Duration) -> BridgeResult<Option<WsEvent>> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some(event) = self.0.0.lock().unwrap().inbound.pop_front() {
                return Ok(Some(event));
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(None);
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    }
    async fn close(&mut self, code: u16, reason: String) {
        self.0.0.lock().unwrap().closed = Some((code, reason));
    }
}

#[cfg(test)]
pub(crate) struct TestStreamReply {
    pub gate: Option<Arc<tokio::sync::Notify>>,
    pub head: HttpResponse,
    pub body: Box<dyn HttpStream>,
}

/// RFC 3339 UTC timestamp without external crates.
pub fn now_rfc3339() -> String {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:06}+00:00",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60,
        d.subsec_micros()
    )
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

impl MemoryBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Answer plugins' WebSocket connects with `factory` (without one they are unsupported).
    pub fn set_websockets(&self, factory: WebSocketFactory) {
        *self.websockets.lock().unwrap() = Some(factory);
    }

    /// Every WebSocket connect that reached the bridge: (plugin, request).
    pub fn websocket_requests(&self) -> Vec<(String, WebSocketRequest)> {
        self.websocket_requests.lock().unwrap().clone()
    }

    /// Answer plugins' internet mail server connects with `factory`, and verify certificates
    /// with `tls` (without them email is unsupported).
    pub fn set_smtp(&self, factory: SmtpFactory, tls: Arc<rustls::ClientConfig>) {
        *self.smtp.lock().unwrap() = Some(factory);
        *self.smtp_tls.lock().unwrap() = Some(tls);
    }

    /// What the server's last scan matched to `plugin_id` (`runewatt:scan`).
    pub fn set_scan_matches(&self, plugin_id: &str, found: Vec<runewatt_lan::ScanMatch>) {
        self.scan_matches.lock().unwrap().insert(plugin_id.to_owned(), found);
    }

    /// How many times plugins asked for their scan matches.
    pub fn scan_reads(&self) -> usize {
        self.scan_reads.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Every internet mail server connect that reached the bridge: (plugin, host, port).
    pub fn smtp_connects(&self) -> Vec<(String, String, u16)> {
        self.smtp_connects.lock().unwrap().clone()
    }

    fn context(&self, user: Option<String>) -> Context {
        let n = self.ctx_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Context { id: format!("ctx{n:020}"), parent_id: None, user_id: user }
    }

    /// The incoming call `plugin_id` is acting for, the way a real bridge works it out:
    /// an async host call's scope first, else the call the plugin is serving.
    fn parent_of(&self, plugin_id: &str) -> Option<Context> {
        match call_context_override(plugin_id) {
            Some(scoped) => scoped,
            None => self.inner.lock().unwrap().serving.get(plugin_id).cloned(),
        }
    }

    /// Service calls plugins made, oldest first: (plugin, "domain.service", the incoming
    /// call it was made on behalf of, if any).
    pub fn outgoing_calls(&self) -> Vec<(String, String, Option<Context>)> {
        self.inner.lock().unwrap().outgoing.clone()
    }

    pub fn state(&self, entity_id: &str) -> Option<EntityState> {
        self.inner.lock().unwrap().states.get(entity_id).cloned()
    }

    pub fn entity_ids(&self) -> Vec<String> {
        self.inner.lock().unwrap().states.keys().cloned().collect()
    }

    pub fn owner(&self, entity_id: &str) -> Option<String> {
        self.inner.lock().unwrap().owners.get(entity_id).cloned()
    }

    pub fn fired_events(&self) -> Vec<Event> {
        self.inner.lock().unwrap().events.clone()
    }

    pub fn logs(&self) -> Vec<(String, LogLevel, String)> {
        self.inner.lock().unwrap().logs.clone()
    }

    pub fn http_requests(&self) -> Vec<(String, HttpRequest)> {
        self.inner.lock().unwrap().http.clone()
    }

    pub fn stopped(&self) -> Vec<(String, StopReason)> {
        self.inner.lock().unwrap().stopped.clone()
    }

    pub fn subscriptions(&self) -> Vec<(String, String)> {
        self.inner.lock().unwrap().subs.iter().map(|(p, e, _)| (p.clone(), e.clone())).collect()
    }

    /// Write a state as if from another integration/user (fires state_changed).
    pub fn set_external_state(&self, entity_id: &str, state: &str, attributes: Value) {
        self.write_state(entity_id, StateUpdate { state: state.into(), attributes }, None);
    }

    fn write_state(&self, entity_id: &str, update: StateUpdate, plugin: Option<&str>) {
        let now = now_rfc3339();
        let ctx = self.context(plugin.map(|p| format!("plugin:{p}")));
        let mut g = self.inner.lock().unwrap();
        let old = g.states.get(entity_id).cloned();
        let last_changed = match &old {
            Some(o) if o.state == update.state => o.last_changed.clone(),
            _ => now.clone(),
        };
        let new = EntityState {
            entity_id: entity_id.into(),
            state: update.state,
            attributes: update.attributes,
            last_changed,
            last_updated: now.clone(),
            context: ctx.clone(),
        };
        g.states.insert(entity_id.into(), new.clone());
        let ev = Event {
            event_type: "state_changed".into(),
            data: json!({ "entity_id": entity_id, "old_state": old, "new_state": new }),
            origin: "LOCAL".into(),
            time_fired: now,
            context: ctx,
        };
        Self::publish(&mut g, ev);
    }

    fn publish(g: &mut Inner, ev: Event) {
        g.subs.retain(|(_, _, tx)| !tx.is_closed());
        for (_, et, tx) in &g.subs {
            if et == "*" || *et == ev.event_type {
                let _ = tx.try_send(ev.clone());
            }
        }
        g.events.push(ev);
    }

    /// Route a service call like HA core would (used by tests as "the user").
    pub async fn call(&self, call: ServiceCall) -> BridgeResult<Option<Value>> {
        let routed: Vec<(Arc<dyn PluginHandler>, ServiceCall)> = {
            let g = self.inner.lock().unwrap();
            if let Some(p) = g.services.get(&(call.domain.clone(), call.service.clone())) {
                let h =
                    g.handlers.get(p).cloned().ok_or_else(|| BridgeError::Unavailable(format!("{p} not running")))?;
                vec![(h, call.clone())]
            } else {
                // Entity service: group targets by owning plugin.
                let mut by_owner: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for e in &call.target_entity_ids {
                    if !e.starts_with(&format!("{}.", call.domain)) {
                        continue;
                    }
                    if let Some(o) = g.owners.get(e) {
                        by_owner.entry(o.clone()).or_default().push(e.clone());
                    }
                }
                if by_owner.is_empty() {
                    return Err(BridgeError::NotFound(format!("service {}.{} not found", call.domain, call.service)));
                }
                by_owner
                    .into_iter()
                    .filter_map(|(o, targets)| {
                        g.handlers
                            .get(&o)
                            .cloned()
                            .map(|h| (h, ServiceCall { target_entity_ids: targets, ..call.clone() }))
                    })
                    .collect()
            }
        };
        let mut last = None;
        for (h, mut c) in routed {
            c.context.get_or_insert_with(|| self.context(None));
            last = h.handle_service_call(c).await?;
        }
        Ok(last)
    }
}

#[async_trait]
impl HostBridge for MemoryBridge {
    async fn plugin_started(&self, plugin_id: &str, handler: Arc<dyn PluginHandler>) -> BridgeResult<()> {
        self.inner.lock().unwrap().handlers.insert(plugin_id.into(), handler);
        Ok(())
    }

    fn call_started(&self, plugin_id: &str, context: Option<Context>) {
        let mut g = self.inner.lock().unwrap();
        match context {
            Some(c) => g.serving.insert(plugin_id.into(), c),
            None => g.serving.remove(plugin_id),
        };
    }

    fn call_finished(&self, plugin_id: &str) {
        self.inner.lock().unwrap().serving.remove(plugin_id);
    }

    async fn plugin_stopped(&self, plugin_id: &str, reason: StopReason) {
        let owned: Vec<String> = {
            let mut g = self.inner.lock().unwrap();
            g.handlers.remove(plugin_id);
            g.services.retain(|_, p| p != plugin_id);
            g.subs.retain(|(p, _, _)| p != plugin_id);
            g.stopped.push((plugin_id.into(), reason));
            g.owners.iter().filter(|(_, p)| *p == plugin_id).map(|(e, _)| e.clone()).collect()
        };
        for e in owned {
            let attrs = self.state(&e).map(|s| s.attributes).unwrap_or(json!({}));
            self.write_state(&e, StateUpdate { state: "unavailable".into(), attributes: attrs }, Some(plugin_id));
        }
    }

    async fn register_entity(
        &self,
        plugin_id: &str,
        desc: EntityDescription,
        initial: StateUpdate,
    ) -> BridgeResult<String> {
        let entity_id = {
            let mut g = self.inner.lock().unwrap();
            let key = (plugin_id.to_string(), format!("{}:{}", desc.domain, desc.unique_id));
            if let Some(id) = g.registry.get(&key) {
                id.clone()
            } else {
                let base = match (&desc.device, &desc.name) {
                    (Some(d), Some(n)) => format!("{} {}", d.name, n),
                    (Some(d), None) => d.name.clone(),
                    (None, Some(n)) => n.clone(),
                    (None, None) => desc.unique_id.clone(),
                };
                let mut id = format!("{}.{}", desc.domain, slug(&base));
                let mut n = 2;
                while g.owners.contains_key(&id) || g.states.contains_key(&id) {
                    id = format!("{}.{}_{n}", desc.domain, slug(&base));
                    n += 1;
                }
                g.registry.insert(key, id.clone());
                g.owners.insert(id.clone(), plugin_id.into());
                id
            }
        };
        let mut attrs = initial.attributes;
        if let Some(obj) = attrs.as_object_mut() {
            if let Some(n) = &desc.name {
                obj.entry("friendly_name").or_insert(json!(n));
            }
            if let Some(u) = &desc.unit_of_measurement {
                obj.entry("unit_of_measurement").or_insert(json!(u));
            }
            if let Some(dc) = &desc.device_class {
                obj.entry("device_class").or_insert(json!(dc));
            }
            if desc.supported_features != 0 {
                obj.entry("supported_features").or_insert(json!(desc.supported_features));
            }
        }
        self.write_state(&entity_id, StateUpdate { state: initial.state, attributes: attrs }, Some(plugin_id));
        Ok(entity_id)
    }

    async fn set_state(&self, plugin_id: &str, entity_id: &str, update: StateUpdate) -> BridgeResult<()> {
        if self.owner(entity_id).as_deref() != Some(plugin_id) {
            return Err(BridgeError::Denied(format!("{entity_id} not owned by {plugin_id}")));
        }
        // Keep registry-derived attributes.
        let mut attrs = update.attributes;
        if let (Some(old), Some(obj)) = (self.state(entity_id), attrs.as_object_mut()) {
            for k in ["friendly_name", "unit_of_measurement", "device_class", "supported_features"] {
                if let Some(v) = old.attributes.get(k) {
                    obj.entry(k).or_insert(v.clone());
                }
            }
        }
        self.write_state(entity_id, StateUpdate { state: update.state, attributes: attrs }, Some(plugin_id));
        Ok(())
    }

    async fn scan_matches(&self, plugin_id: &str) -> BridgeResult<Vec<runewatt_lan::ScanMatch>> {
        self.scan_reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(self.scan_matches.lock().unwrap().get(plugin_id).cloned().unwrap_or_default())
    }

    async fn reconcile_inventory(&self, plugin_id: &str, keep: &[String]) -> BridgeResult<()> {
        let mut g = self.inner.lock().unwrap();
        let ids: std::collections::HashSet<_> = keep.iter().collect();
        if keep.len() > 4096 || ids.len() != keep.len() {
            return Err(BridgeError::Invalid("invalid inventory size or duplicate entries".into()));
        }
        for id in keep {
            if g.owners.get(id).map(String::as_str) != Some(plugin_id) {
                return Err(BridgeError::Denied("inventory entity not owned by plugin".into()));
            }
        }
        let stale: Vec<_> = g
            .owners
            .iter()
            .filter(|(id, owner)| *owner == plugin_id && !ids.contains(id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            g.owners.remove(&id);
            g.states.remove(&id);
            g.registry.retain(|_, v| v != &id);
        }
        Ok(())
    }

    async fn remove_entity(&self, plugin_id: &str, entity_id: &str) -> BridgeResult<()> {
        let mut g = self.inner.lock().unwrap();
        if g.owners.get(entity_id).map(String::as_str) != Some(plugin_id) {
            return Err(BridgeError::Denied(format!("{entity_id} not owned by {plugin_id}")));
        }
        g.owners.remove(entity_id);
        g.states.remove(entity_id);
        g.registry.retain(|_, v| v != entity_id);
        Ok(())
    }

    async fn get_state(&self, _plugin_id: &str, entity_id: &str) -> BridgeResult<Option<EntityState>> {
        Ok(self.state(entity_id))
    }

    async fn fire_event(&self, plugin_id: &str, event_type: &str, data: Value) -> BridgeResult<()> {
        let ev = Event {
            event_type: event_type.into(),
            data,
            origin: "LOCAL".into(),
            time_fired: now_rfc3339(),
            context: Context {
                parent_id: self.parent_of(plugin_id).map(|p| p.id),
                ..self.context(Some(format!("plugin:{plugin_id}")))
            },
        };
        Self::publish(&mut self.inner.lock().unwrap(), ev);
        Ok(())
    }

    async fn subscribe_events(&self, plugin_id: &str, event_type: &str) -> BridgeResult<mpsc::Receiver<Event>> {
        let (tx, rx) = mpsc::channel(64);
        self.inner.lock().unwrap().subs.push((plugin_id.into(), event_type.into(), tx));
        Ok(rx)
    }

    async fn register_service(&self, plugin_id: &str, desc: ServiceDescription) -> BridgeResult<()> {
        let mut g = self.inner.lock().unwrap();
        let key = (desc.domain.clone(), desc.service.clone());
        match g.services.get(&key) {
            Some(p) if p != plugin_id => {
                Err(BridgeError::Conflict(format!("{}.{} belongs to {p}", desc.domain, desc.service)))
            }
            _ => {
                g.services.insert(key, plugin_id.into());
                Ok(())
            }
        }
    }

    async fn call_service(&self, plugin_id: &str, call: ServiceCall) -> BridgeResult<Option<Value>> {
        let parent = self.parent_of(plugin_id);
        let name = format!("{}.{}", call.domain, call.service);
        self.inner.lock().unwrap().outgoing.push((plugin_id.into(), name, parent.clone()));
        let ctx = Context { parent_id: parent.map(|p| p.id), ..self.context(Some(format!("plugin:{plugin_id}"))) };
        self.call(ServiceCall { context: Some(ctx), ..call }).await
    }

    async fn storage_get(&self, plugin_id: &str, key: &str) -> BridgeResult<Option<Vec<u8>>> {
        Ok(self.inner.lock().unwrap().storage.get(plugin_id).and_then(|m| m.get(key).cloned()))
    }

    async fn storage_set(&self, plugin_id: &str, key: &str, value: Vec<u8>) -> BridgeResult<()> {
        self.inner.lock().unwrap().storage.entry(plugin_id.into()).or_default().insert(key.into(), value);
        Ok(())
    }

    async fn storage_delete(&self, plugin_id: &str, key: &str) -> BridgeResult<()> {
        if let Some(m) = self.inner.lock().unwrap().storage.get_mut(plugin_id) {
            m.remove(key);
        }
        Ok(())
    }

    async fn storage_list(&self, plugin_id: &str, prefix: &str) -> BridgeResult<Vec<String>> {
        Ok(self
            .inner
            .lock()
            .unwrap()
            .storage
            .get(plugin_id)
            .map(|m| m.keys().filter(|k| k.starts_with(prefix)).cloned().collect())
            .unwrap_or_default())
    }

    async fn storage_usage(&self, plugin_id: &str) -> BridgeResult<u64> {
        Ok(self
            .inner
            .lock()
            .unwrap()
            .storage
            .get(plugin_id)
            .map(|m| m.iter().map(|(k, v)| (k.len() + v.len()) as u64 + STORAGE_KEY_OVERHEAD).sum())
            .unwrap_or(0))
    }

    async fn http_fetch(&self, plugin_id: &str, req: HttpRequest) -> BridgeResult<HttpResponse> {
        self.inner.lock().unwrap().http.push((plugin_id.into(), req));
        Ok(HttpResponse {
            status: 200,
            headers: vec![("content-type".into(), "text/plain".into())],
            body: b"ok".to_vec(),
        })
    }

    #[cfg(test)]
    async fn http_stream(&self, _: &str, _: HttpRequest) -> BridgeResult<(HttpResponse, Box<dyn HttpStream>)> {
        let reply = self
            .http_stream_replies
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| BridgeError::Unsupported("No test HTTP stream response".into()))?;
        if let Some(gate) = reply.gate {
            gate.notified().await;
        }
        Ok((reply.head, reply.body))
    }

    async fn websocket_connect(
        &self,
        plugin_id: &str,
        req: WebSocketRequest,
    ) -> BridgeResult<(Option<String>, Box<dyn WebSocket>)> {
        self.websocket_requests.lock().unwrap().push((plugin_id.into(), req.clone()));
        let factory = self.websockets.lock().unwrap().clone();
        match factory {
            Some(open) => open(&req),
            None => Err(BridgeError::Unsupported("WebSockets are not supported by this host".into())),
        }
    }

    async fn smtp_connect(
        &self,
        plugin_id: &str,
        host: &str,
        port: u16,
        _timeout: std::time::Duration,
    ) -> BridgeResult<Box<dyn SmtpStream>> {
        self.smtp_connects.lock().unwrap().push((plugin_id.into(), host.into(), port));
        let factory = self.smtp.lock().unwrap().clone();
        match factory {
            Some(connect) => connect(host, port),
            None => Err(BridgeError::Unsupported("email is not supported by this host".into())),
        }
    }

    fn smtp_tls(&self) -> BridgeResult<Arc<rustls::ClientConfig>> {
        self.smtp_tls
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| BridgeError::Unsupported("email is not supported by this host".into()))
    }

    fn log(&self, plugin_id: &str, level: LogLevel, message: &str) {
        tracing::info!(plugin = plugin_id, ?level, "{message}");
        self.inner.lock().unwrap().logs.push((plugin_id.into(), level, message.into()));
    }
}
