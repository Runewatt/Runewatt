//! [`CoreBridge`]: the plugin host's [`HostBridge`] implemented on top of `runewatt-core`.
//!
//! The plugin host has already checked capabilities before calling in here; the bridge
//! re-checks ownership (defense in depth), maps plugin entities into the entity/device
//! registries (platform = plugin id, so ids are stable across restarts), routes service calls
//! back into plugins, persists per-plugin storage and performs outbound HTTP with redirects
//! disabled, a body cap and a second allowlist check.

use super::device_merge;
use super::http::HttpClient;
use super::storage::PluginStorage;
use super::tracker_location::Location;
use crate::entity_services::EntityServiceRouter;
use async_trait::async_trait;
use futures::future::BoxFuture;
use parking_lot::{Mutex, RwLock};
use runewatt_core::registry::{DeviceInfo as CoreDevice, EntityRegistration};
use runewatt_core::registry::{MAX_DEVICE_IDENTIFIERS, MacOutcome, normalize_mac};
use runewatt_core::service::TARGET_KEYS;
use runewatt_core::units;
use runewatt_core::{
    Attributes, Context, EntityId, Runewatt, ServiceCall as CoreCall, ServiceDescription as CoreDesc, ServiceError,
    ServiceHandler, SetStateOptions, SupportsResponse, time,
};
use runewatt_plugin_host::bridge::*;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Attributes derived from an entity's description (HA entity properties).
#[derive(Debug, Clone)]
struct EntityMeta {
    plugin: String,
    friendly_name: Option<String>,
    unit: Option<String>,
    device_class: Option<String>,
    state_class: Option<String>,
    icon: Option<String>,
    supported_features: u32,
    force_update: bool,
    resolve_tracker_location: bool,
}

impl EntityMeta {
    fn decorate(&self, mut attrs: Attributes) -> Attributes {
        let mut put = |k: &str, v: Option<Value>| {
            if let Some(v) = v
                && !attrs.contains_key(k)
            {
                attrs.insert(k.into(), v);
            }
        };
        put("state_class", self.state_class.clone().map(Value::from));
        put("unit_of_measurement", self.unit.clone().map(Value::from));
        put("device_class", self.device_class.clone().map(Value::from));
        put("icon", self.icon.clone().map(Value::from));
        put("friendly_name", self.friendly_name.clone().map(Value::from));
        put("supported_features", (self.supported_features != 0).then(|| json!(self.supported_features)));
        attrs
    }
}

/// A device's temperature unit and its target step, if it has one.
type DeviceUnit = (&'static str, Option<f64>);

/// A state as its plugin wrote it, before temperatures were put in the home's units
/// (runewatt_core::units), kept so a change of units can redo it.
#[derive(Debug, Clone)]
struct NativeState {
    plugin: String,
    state: String,
    attrs: Attributes,
    unit: &'static str,
}

/// Network policy the server re-checks before every request.
#[derive(Debug, Clone, Default)]
pub struct NetPolicy {
    pub allow: Vec<String>,
    pub allow_insecure_http: bool,
}

/// What the bridge independently enforces for a plugin (defense in depth: the plugin host
/// checks the same grants first). Built from the *granted* capabilities, never from the
/// manifest's requests alone (review L11).
#[derive(Debug, Clone, Default)]
pub struct PluginPolicy {
    /// Empty unless `network:http` was granted.
    pub net: NetPolicy,
    /// Entity domains the plugin declared (and the user saw on the consent sheet).
    pub entity_domains: Vec<String>,
    /// `entities:read:<glob>` patterns granted.
    pub read: Vec<String>,
    /// The LAN addresses its grants reach, for working out where its devices are
    /// ([`super::device_merge`]).
    pub lan: device_merge::LanReach,
    /// Everything the plugin was granted, for the service-call, event and storage checks the
    /// bridge repeats. `None` (tests that set only part of a policy) skips those checks; the
    /// plugin manager always sets it before a plugin loads.
    pub grants: Option<Arc<runewatt_plugin_host::Grants>>,
    /// The installed manifest's own `discovery` patterns, set only when `lan:discover:hosts`
    /// was granted: what `runewatt:scan` matches the server's last scans against.
    pub discovery: Option<Arc<runewatt_pkg::discovery::Discovery>>,
}

/// Matches the server's last scans against one plugin's patterns, from memory (the
/// discovery scanner's; see [`CoreBridge::set_scan_matcher`]).
pub type ScanMatcher = Arc<dyn Fn(&runewatt_pkg::discovery::Discovery) -> Vec<runewatt_lan::ScanMatch> + Send + Sync>;

impl PluginPolicy {
    pub fn can_read(&self, entity_id: &str) -> bool {
        self.read.iter().any(|p| runewatt_pkg::glob_match(p, entity_id))
    }
}

/// Plugins can't touch the host's own keys (the LAN keystore) through their storage.
fn check_storage_key(key: &str) -> BridgeResult<()> {
    if key.starts_with(RESERVED_STORAGE_PREFIX) {
        return Err(BridgeError::Denied(format!("storage keys starting with {RESERVED_STORAGE_PREFIX} are reserved")));
    }
    Ok(())
}

/// A plugin as the event filter sees it: it reads the entities it owns and the ones its
/// `entities:read` grants cover, and has no `registry:read`.
struct PluginViewer<'a> {
    bridge: &'a CoreBridge,
    plugin: &'a str,
    policy: PluginPolicy,
    /// Subscribed with `*` rather than to one event type.
    wildcard: bool,
}

impl runewatt_api::event_filter::Viewer for PluginViewer<'_> {
    fn can_read_entity(&self, entity_id: &str) -> bool {
        let owned = EntityId::new(entity_id)
            .ok()
            .and_then(|id| self.bridge.entities.read().get(&id).map(|m| m.plugin == self.plugin));
        owned == Some(true) || self.policy.can_read(entity_id)
    }
    fn reads_all_entities(&self) -> bool {
        self.policy.read.iter().any(|p| p == "*")
    }
    fn reads_registry(&self) -> bool {
        false
    }
    fn subscribed_specifically(&self, _event_type: &str) -> bool {
        // The bus only delivers the one type a plugin subscribed to by name.
        !self.wildcard
    }
}

/// What the host shows of a plugin in the user's language.
#[derive(Default)]
pub struct PluginText {
    pub catalog: runewatt_pkg::i18n::Catalog,
    /// The manifest's name (may be an `@common.` reference).
    pub name: String,
    pub domains: Vec<String>,
}

pub struct CoreBridge {
    me: Weak<CoreBridge>,
    runewatt: Runewatt,
    router: Arc<EntityServiceRouter>,
    handlers: RwLock<HashMap<String, Arc<dyn PluginHandler>>>,
    entities: RwLock<HashMap<EntityId, EntityMeta>>,
    services: RwLock<HashMap<(String, String), String>>,
    subs: Mutex<HashMap<String, Vec<JoinHandle<()>>>>,
    /// Context of the service call a plugin is currently serving, so the state writes it
    /// causes carry that context (calls into a plugin are serialized, so one is enough).
    call_ctx: Mutex<HashMap<String, Context>>,
    policies: RwLock<HashMap<String, PluginPolicy>>,
    /// Plugins on the call stack of a context id: a call that would re-enter one of them is
    /// refused instead of deadlocking on its mailbox (review M1, cross-plugin cycles).
    chains: Mutex<HashMap<String, Vec<String>>>,
    /// Areas each plugin created through `suggested_area` (gate H1-b).
    areas_created: Mutex<HashMap<String, usize>>,
    /// Problems the owner should see on the Plugins page (e.g. a sensitive entity id that
    /// another plugin already holds, review v0.2-rerun M-2). Bounded per plugin.
    warnings: Mutex<HashMap<String, Vec<String>>>,
    logs: Mutex<HashMap<String, std::collections::VecDeque<Value>>>,
    /// Each plugin's translations (docs/localization.md), set before it loads.
    catalogs: RwLock<HashMap<String, Arc<PluginText>>>,
    /// Entities whose states have a temperature unit, as their plugins wrote them.
    natives: Mutex<HashMap<EntityId, NativeState>>,
    locations: Mutex<HashMap<EntityId, Location>>,
    storage: PluginStorage,
    /// Only populated by verified official package upgrades, never by guest input.
    state_ids: RwLock<HashMap<String, String>>,
    http: HttpClient,
    websocket: super::websocket::WebSocketClient,
    smtp: super::smtp::SmtpConnector,
    /// The transfers of backups that plugins keep (`runewatt:backup`).
    pub backup_transfers: Arc<super::backup_store::Transfers>,
    /// This machine's neighbor table, for the MACs behind plugins' device addresses.
    pub neighbors: device_merge::Neighbors,
    /// Addresses plugins published for speakers (`runewatt:media-relay`).
    pub media_relay: Arc<super::media_relay::MediaRelay>,
    /// What the discovery scanner matched, for `runewatt:scan`.
    scan_matcher: RwLock<Option<ScanMatcher>>,
}

fn bad(e: impl std::fmt::Display) -> BridgeError {
    BridgeError::Invalid(e.to_string())
}

pub(super) fn to_ctx(c: &Context) -> runewatt_plugin_host::bridge::Context {
    runewatt_plugin_host::bridge::Context {
        id: c.id.clone(),
        parent_id: c.parent_id.clone(),
        user_id: c.user_id.clone(),
    }
}

fn from_ctx(c: &runewatt_plugin_host::bridge::Context) -> Context {
    Context { id: c.id.clone(), parent_id: c.parent_id.clone(), user_id: c.user_id.clone() }
}

/// Devices one plugin may own (devices whose identifiers are all in its namespace).
pub const MAX_DEVICES_PER_PLUGIN: usize = 64;
/// Areas a plugin may create through `suggested_area` (per server run); afterwards it can
/// only join existing areas. Plugins never create areas once [`MAX_AREAS_TOTAL`] exist.
/// Whole-home audio names a room per speaker, and nine or more is common.
pub const MAX_AREAS_PER_PLUGIN: usize = 24;
pub const MAX_AREAS_TOTAL: usize = 128;

/// Object-id prefix for a plugin's **sensitive** entities: the last label of its id plus 16
/// hex digits (64 bits) of a hash of the full id, e.g. `lock.front_3f9a0c1d2e3b4a5f_front_door`.
/// The publisher chooses the plugin id, so the prefix must not be alignable with canonical
/// names such as `lock.front_door` (v0.2 gate N3), nor with *another plugin's* prefix: with
/// 4 hex digits a squatter found a colliding id inside its own key scope in 32k tries
/// (v0.2-rerun M-2). 64 bits puts a targeted collision out of reach (~2^63 tries).
pub const SENSITIVE_PREFIX_HEX: usize = 16;

pub fn sensitive_prefix(plugin_id: &str) -> String {
    let short = slug(plugin_id.rsplit('.').next().unwrap_or(plugin_id));
    let h = runewatt_pkg::sha256_digest(plugin_id.as_bytes());
    let hex = h.strip_prefix("sha256:").unwrap_or(&h);
    format!("{}_{}", if short.is_empty() { "plugin" } else { &short }, &hex[..SENSITIVE_PREFIX_HEX])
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

fn service_err(e: BridgeError) -> ServiceError {
    match e {
        BridgeError::Invalid(m) => ServiceError::Validation(m),
        BridgeError::Unsupported(m) => ServiceError::Validation(format!("not supported: {m}")),
        BridgeError::Denied(_) => ServiceError::Unauthorized,
        other => ServiceError::Failed(other.to_string()),
    }
}

fn bridge_err(e: ServiceError) -> BridgeError {
    match e {
        ServiceError::NotFound { .. } => BridgeError::NotFound(e.to_string()),
        ServiceError::Validation(_) | ServiceError::ResponseNotSupported | ServiceError::ResponseRequired => {
            BridgeError::Invalid(e.to_string())
        }
        ServiceError::Unauthorized => BridgeError::Denied(e.to_string()),
        ServiceError::Failed(m) => BridgeError::Internal(m),
    }
}

/// JSON Schema (`{"type":"object","properties":..,"required":[..]}`) → HA `fields`.
fn fields_from_schema(schema: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(schema) = schema else { return out };
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        for (k, p) in props {
            let selector = match (p.get("enum"), p.get("type").and_then(Value::as_str)) {
                (Some(Value::Array(opts)), _) => json!({"select": {"options": opts}}),
                (_, Some("number" | "integer")) => {
                    let mut n = Map::new();
                    for (from, to) in [("minimum", "min"), ("maximum", "max")] {
                        if let Some(v) = p.get(from) {
                            n.insert(to.into(), v.clone());
                        }
                    }
                    json!({"number": n})
                }
                (_, Some("boolean")) => json!({"boolean": {}}),
                (_, Some("object" | "array")) => json!({"object": {}}),
                _ => json!({"text": {}}),
            };
            let mut f = Map::new();
            if let Some(t) = p.get("title") {
                f.insert("name".into(), t.clone());
            }
            if let Some(d) = p.get("description") {
                f.insert("description".into(), d.clone());
            }
            f.insert("required".into(), json!(required.contains(&k.as_str())));
            if p.get("writeOnly").and_then(Value::as_bool) == Some(true) {
                f.insert("writeOnly".into(), json!(true));
            }
            f.insert("selector".into(), selector);
            out.insert(k.clone(), Value::Object(f));
        }
    }
    out
}

impl CoreBridge {
    pub fn logs(&self, plugin_id: &str) -> Value {
        json!(self.logs.lock().get(plugin_id).cloned().unwrap_or_default())
    }

    pub fn new(runewatt: Runewatt, router: Arc<EntityServiceRouter>, data_dir: PathBuf) -> anyhow::Result<Arc<Self>> {
        let http = HttpClient::new()?;
        let websocket = super::websocket::WebSocketClient::new()?;
        let smtp = super::smtp::SmtpConnector::new()?;
        Ok(Arc::new_cyclic(|me| CoreBridge {
            me: me.clone(),
            runewatt,
            router,
            handlers: RwLock::new(HashMap::new()),
            entities: RwLock::new(HashMap::new()),
            services: RwLock::new(HashMap::new()),
            subs: Mutex::new(HashMap::new()),
            call_ctx: Mutex::new(HashMap::new()),
            policies: RwLock::new(HashMap::new()),
            chains: Mutex::new(HashMap::new()),
            areas_created: Mutex::new(HashMap::new()),
            warnings: Mutex::new(HashMap::new()),
            logs: Mutex::new(HashMap::new()),
            catalogs: RwLock::new(HashMap::new()),
            natives: Mutex::new(HashMap::new()),
            locations: Mutex::new(HashMap::new()),
            storage: PluginStorage::new(data_dir),
            state_ids: RwLock::new(HashMap::new()),
            http,
            websocket,
            smtp,
            backup_transfers: Arc::default(),
            neighbors: Default::default(),
            media_relay: Arc::default(),
            scan_matcher: RwLock::new(None),
        }))
    }

    /// Set (before loading) what the bridge enforces for a plugin.
    /// Answer plugins' `runewatt:scan` calls with `matcher` (without one they get nothing).
    pub fn set_scan_matcher(&self, matcher: ScanMatcher) {
        *self.scan_matcher.write() = Some(matcher);
    }

    pub fn set_policy(&self, plugin_id: &str, policy: PluginPolicy) {
        self.policies.write().insert(plugin_id.to_owned(), policy);
        self.reproject_locations(Some(plugin_id));
    }

    /// Restore a renamed official package's existing device/entity ownership. Replaying this
    /// after a restart is harmless; collisions are refused rather than merging integrations.
    pub fn prepare_identity(&self, entry: &runewatt_pkg::LockEntry) -> anyhow::Result<()> {
        let old = entry.state_id()?;
        if old != entry.id {
            self.runewatt.registries.entities.rename_platform(old, &entry.id)?;
            self.runewatt.registries.devices.rename_identifier_domain(old, &entry.id)?;
            self.router.release_owner(old);
            for meta in self.entities.write().values_mut().filter(|m| m.plugin == old) {
                meta.plugin.clone_from(&entry.id);
            }
            self.state_ids.write().insert(entry.id.clone(), old.into());
        }
        Ok(())
    }

    fn state_id(&self, id: &str) -> String {
        self.state_ids.read().get(id).cloned().unwrap_or_else(|| id.into())
    }

    /// One value a plugin stored, for the few server routes that publish something a plugin
    /// keeps (the Tesla plugin's public key). `None` when it isn't there or can't be read.
    pub fn plugin_storage_value(&self, plugin_id: &str, key: &str) -> Option<Vec<u8>> {
        self.storage.get(&self.state_id(plugin_id), key).ok().flatten()
    }

    /// Set (before loading) a plugin's translations.
    /// `domains`: those of its declared domains it holds.
    pub fn set_catalog(&self, m: &runewatt_pkg::Manifest, domains: &[String], catalog: runewatt_pkg::i18n::Catalog) {
        let text = PluginText { catalog, name: m.name.clone(), domains: domains.to_vec() };
        self.catalogs.write().insert(m.id.clone(), Arc::new(text));
    }

    /// A plugin's translations (empty if it ships none).
    pub fn catalog(&self, plugin_id: &str) -> Arc<PluginText> {
        self.catalogs.read().get(plugin_id).cloned().unwrap_or_default()
    }

    /// Every loaded plugin's translations, by plugin id.
    pub fn catalogs(&self) -> Vec<(String, Arc<PluginText>)> {
        self.catalogs.read().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    /// The server's language (Settings → General), which plugin text is shown in.
    pub fn language(&self) -> String {
        self.runewatt.config.read().language.clone()
    }

    /// Set only the network allowlist (kept for callers that predate [`PluginPolicy`]).
    pub fn set_net_policy(&self, plugin_id: &str, net: NetPolicy) {
        self.policies.write().entry(plugin_id.to_owned()).or_default().net = net;
    }

    fn policy(&self, plugin_id: &str) -> PluginPolicy {
        self.policies.read().get(plugin_id).cloned().unwrap_or_default()
    }

    /// The policy a picture `plugin_id` names may be fetched from the internet under: its
    /// granted `network:http` allowlist, HTTPS only, and only when `url`'s host is on it.
    fn picture_policy(&self, plugin_id: &str, url: &url::Url) -> Option<NetPolicy> {
        let net = NetPolicy { allow_insecure_http: false, ..self.policy(plugin_id).net };
        (url.scheme() == "https" && url.host_str().is_some_and(|h| super::http::host_allowed(&net, h))).then_some(net)
    }

    /// Whether a player's picture at `url` is one `plugin_id` could fetch from the internet
    /// itself, so the server may fetch it for the web app ([`Self::fetch_picture`]).
    pub fn may_fetch_picture(&self, plugin_id: &str, url: &url::Url) -> bool {
        self.picture_policy(plugin_id, url).is_some()
    }

    /// A player's picture from a public HTTPS address on `plugin_id`'s granted allowlist,
    /// through the client and checks the plugin's own requests get (public addresses only, no
    /// redirects or proxies), with a 10 s timeout and a `max_bytes` cap.
    pub async fn fetch_picture(&self, plugin_id: &str, url: &url::Url, max_bytes: usize) -> BridgeResult<HttpResponse> {
        let net = self
            .picture_policy(plugin_id, url)
            .ok_or_else(|| BridgeError::Denied(format!("{plugin_id} may not fetch pictures from that address")))?;
        let req = HttpRequest {
            method: "GET".into(),
            url: url.to_string(),
            headers: vec![("Accept".into(), "image/webp, image/png, image/jpeg".into())],
            body: None,
            timeout_ms: 10_000,
            max_response_bytes: max_bytes,
        };
        self.http.fetch(&net, req).await
    }

    /// A media relay source on the internet (`runewatt:media-relay`), fetched as `plugin_id`'s
    /// own streams are: its `network:http` allowlist as it is now, public addresses only, no
    /// redirects. Only opening is bounded (10 s); the errors never quote the address.
    pub async fn relay_response(
        &self,
        plugin_id: &str,
        url: &str,
        headers: Vec<(String, String)>,
    ) -> BridgeResult<reqwest::Response> {
        let req = HttpRequest {
            method: "GET".into(),
            url: url.into(),
            headers,
            body: None,
            timeout_ms: 10_000,
            max_response_bytes: 0,
        };
        self.http.response(&self.policy(plugin_id).net, &req).await
    }

    /// The incoming call `plugin_id` is acting for right now: the scope an async host call
    /// started in if there is one, else the call the plugin is serving (if any).
    fn parent_of(&self, plugin_id: &str) -> Option<Context> {
        match call_context_override(plugin_id) {
            Some(scoped) => scoped.as_ref().map(from_ctx),
            None => self.call_ctx.lock().get(plugin_id).cloned(),
        }
    }

    /// A context for something a plugin does on its own behalf while serving `parent`: linked
    /// by `parent_id`, but not attributed to the user who made the original call (review L12).
    fn plugin_ctx(parent: Option<&Context>) -> Context {
        match parent {
            Some(p) => Context { user_id: None, ..p.child() },
            None => Context::new(),
        }
    }

    /// Entity ids currently owned by a plugin.
    /// Owner-visible warnings recorded for a plugin (newest last).
    pub fn warnings_of(&self, plugin_id: &str) -> Vec<String> {
        self.warnings.lock().get(plugin_id).cloned().unwrap_or_default()
    }

    fn warn(&self, plugin_id: &str, msg: String) {
        tracing::warn!(plugin = plugin_id, "{msg}");
        let mut w = self.warnings.lock();
        let list = w.entry(plugin_id.to_owned()).or_default();
        if !list.contains(&msg) {
            list.push(msg);
            if list.len() > 16 {
                list.remove(0);
            }
        }
    }

    pub fn entities_of(&self, plugin_id: &str) -> Vec<EntityId> {
        self.entities.read().iter().filter(|(_, m)| m.plugin == plugin_id).map(|(e, _)| e.clone()).collect()
    }

    /// Resolve setup by the registry identity, never by a guessed/friendly entity ID.
    pub fn setup_observation(&self, plugin: &str, domain: &str, unique_id: &str) -> Option<Value> {
        let entity_id = self.runewatt.registries.entities.get_entity_id(domain, plugin, unique_id)?;
        if !self.entities.read().get(&entity_id).is_some_and(|e| e.plugin == plugin) {
            return None;
        }
        let state = self.runewatt.states.get(&entity_id)?;
        Some(json!({"state":state.state,"error":state.attributes.get("error"),
            "authorization_url":state.attributes.get("authorization_url"),
            "sign_in":state.attributes.get("sign_in"),"prompt":state.attributes.get("prompt"),
            "config_choices":state.attributes.get("config_choices")}))
    }

    pub fn owns_setup_service(&self, plugin: &str, domain: &str, service: &str) -> bool {
        self.services.read().get(&(domain.into(), service.into())).is_some_and(|owner| owner == plugin)
    }

    /// Remove a registry entry after checking plugin ownership.
    fn remove_inventory_entry(&self, plugin_id: &str, id: &EntityId) {
        self.locations.lock().remove(id);
        let ctx = self.parent_of(plugin_id);
        self.runewatt.states.remove(id, ctx);
        let device = self.runewatt.registries.entities.get(id).and_then(|e| e.device_id);
        let _ = self.runewatt.registries.entities.remove(id);
        self.router.release(id);
        self.entities.write().remove(id);
        self.natives.lock().remove(id);
        if let Some(dev) = device {
            self.prune_device_if_orphan(&dev);
        }
    }

    /// Forget a plugin entirely (uninstall): states, registry entries, devices, storage.
    pub fn purge(&self, plugin_id: &str) {
        self.locations.lock().retain(|_, location| location.plugin != plugin_id);
        self.warnings.lock().remove(plugin_id);
        self.logs.lock().remove(plugin_id);
        self.router.release_owner(plugin_id);
        self.entities.write().retain(|_, m| m.plugin != plugin_id);
        self.natives.lock().retain(|_, n| n.plugin != plugin_id);
        for e in self.runewatt.registries.entities.list().into_iter().filter(|e| e.platform == plugin_id) {
            self.runewatt.states.remove(&e.entity_id, None);
            let _ = self.runewatt.registries.entities.remove(&e.entity_id);
        }
        for d in self.runewatt.registries.devices.list() {
            if !d.identifiers.is_empty() && d.identifiers.iter().all(|(dom, _)| dom == plugin_id) {
                let _ = self.runewatt.registries.devices.remove(&d.id);
            }
        }
        // Devices it shared with other plugins stay, without it.
        self.runewatt.registries.forget_source(plugin_id);
        self.policies.write().remove(plugin_id);
        self.storage.purge(&self.state_id(plugin_id));
        self.state_ids.write().remove(plugin_id);
    }

    fn handler(&self, plugin_id: &str) -> Result<Arc<dyn PluginHandler>, ServiceError> {
        self.handlers
            .read()
            .get(plugin_id)
            .cloned()
            .ok_or_else(|| ServiceError::Failed(format!("plugin {plugin_id} is not running")))
    }

    /// Deliver a core service call to a plugin.
    async fn deliver(&self, plugin_id: &str, call: CoreCall) -> Result<Option<Value>, ServiceError> {
        if self.chains.lock().get(&call.context.id).is_some_and(|c| c.iter().any(|p| p == plugin_id)) {
            return Err(ServiceError::Failed(format!(
                "re-entrant call into {plugin_id} refused (it is already serving this call chain)"
            )));
        }
        let handler = self.handler(plugin_id)?;
        let mut data = call.data.clone();
        for k in TARGET_KEYS {
            data.remove(k);
        }
        let pcall = |data: Map<String, Value>, targets: Vec<String>| ServiceCall {
            domain: call.domain.clone(),
            service: call.service.clone(),
            data: Value::Object(data),
            target_entity_ids: targets,
            return_response: call.return_response,
            context: Some(to_ctx(&call.context)),
        };
        // The context is published by the plugin's actor when it starts the call
        // (`call_started`), not here: several calls may be queued at once (gate L-4).
        let groups = self.native_units_of(&call);
        if groups.is_empty() {
            let targets = call.targets().iter().map(ToString::to_string).collect();
            return handler.handle_service_call(pcall(data, targets)).await.map_err(service_err);
        }
        // Setting a temperature: in each device's own unit, one call per unit.
        let home = self.home_temperature_unit();
        let mut last = None;
        for (unit, targets) in groups {
            let mut d = data.clone();
            if let Some((to, step)) = unit {
                units::native_call(&call.domain, &call.service, &mut d, home, to, step);
            }
            last = handler.handle_service_call(pcall(d, targets)).await.map_err(service_err)?;
        }
        Ok(last)
    }

    /// A core service handler that forwards to `plugin_id`.
    fn forwarder(&self, plugin_id: &str) -> ServiceHandler {
        let me = self.me.clone();
        let plugin = plugin_id.to_owned();
        Arc::new(move |call: CoreCall| -> BoxFuture<'static, Result<Option<Value>, ServiceError>> {
            let me = me.clone();
            let plugin = plugin.clone();
            Box::pin(async move {
                match me.upgrade() {
                    Some(b) => b.deliver(&plugin, call).await,
                    None => Err(ServiceError::Failed("server shutting down".into())),
                }
            })
        })
    }

    fn owned(&self, plugin_id: &str, entity_id: &str) -> BridgeResult<(EntityId, EntityMeta)> {
        let id = EntityId::new(entity_id).map_err(bad)?;
        match self.entities.read().get(&id) {
            Some(m) if m.plugin == plugin_id => Ok((id, m.clone())),
            _ => Err(BridgeError::Denied(format!("{entity_id} is not owned by {plugin_id}"))),
        }
    }

    fn write(&self, plugin_id: &str, id: EntityId, meta: &EntityMeta, update: StateUpdate) -> BridgeResult<()> {
        let attrs = match update.attributes {
            Value::Object(m) => m,
            Value::Null => Map::new(),
            _ => return Err(BridgeError::Invalid("attributes must be an object".into())),
        };
        let context = self.parent_of(plugin_id);
        let attrs = meta.decorate(attrs);
        let (state, attrs) = match units::native_unit(id.domain(), &attrs) {
            Some(unit) => {
                let native = NativeState { plugin: plugin_id.to_owned(), state: update.state, attrs, unit };
                self.natives.lock().insert(id.clone(), native.clone());
                units::to_home_units(id.domain(), native.state, native.attrs, self.home_temperature_unit())
            }
            None => {
                self.natives.lock().remove(&id);
                (update.state, attrs)
            }
        };
        // Serialize projection with zone updates and removal, so a delayed zone
        // event cannot overwrite a fresh report or resurrect a removed tracker.
        let mut locations = self.locations.lock();
        let mut attrs = attrs;
        let location = if meta.resolve_tracker_location && id.domain() == "device_tracker" && state != "unavailable" {
            Some(Location::parse(plugin_id, &state, &mut attrs).map_err(bad)?)
        } else {
            None
        };
        let state = if let Some(location) = &location {
            let zones = self.readable_zones(plugin_id);
            location.resolve(&zones, &mut attrs)
        } else {
            state
        };
        let result = self
            .runewatt
            .states
            .set(id.clone(), state, attrs, SetStateOptions { force_update: meta.force_update, context })
            .map(|_| ())
            .map_err(bad);
        if result.is_ok() {
            if let Some(location) = location {
                locations.insert(id, location);
            } else {
                locations.remove(&id);
            }
        }
        result
    }

    fn readable_zones(&self, plugin: &str) -> Vec<Arc<runewatt_core::State>> {
        let policy = self.policy(plugin);
        self.runewatt
            .states
            .all_in_domain("zone")
            .into_iter()
            .filter(|zone| policy.can_read(zone.entity_id.as_str()))
            .collect()
    }

    /// Zone edits re-evaluate reported coordinates without making a new device report.
    pub fn watch_locations(self: &Arc<Self>) -> JoinHandle<()> {
        let mut sub = self.runewatt.bus.subscribe(Some(runewatt_core::event::event_types::STATE_CHANGED));
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(event) = sub.recv().await {
                if !event.data.get("entity_id").and_then(Value::as_str).is_some_and(|id| id.starts_with("zone.")) {
                    continue;
                }
                let Some(bridge) = me.upgrade() else { break };
                bridge.reproject_locations(None);
            }
        })
    }

    fn reproject_locations(&self, plugin: Option<&str>) {
        let locations = self.locations.lock();
        for (id, location) in locations.iter() {
            if plugin.is_some_and(|plugin| plugin != location.plugin) {
                continue;
            }
            let Some(current) = self.runewatt.states.get(id) else { continue };
            let mut attrs = current.attributes.clone();
            let state = location.resolve(&self.readable_zones(&location.plugin), &mut attrs);
            if state != current.state || attrs != current.attributes {
                let _ = self.runewatt.states.set(id.clone(), state, attrs, SetStateOptions::default());
            }
        }
    }

    /// The temperature unit the owner chose (Settings › Home › Units).
    fn home_temperature_unit(&self) -> &'static str {
        units::temperature_unit(&self.runewatt.config.read().unit_system)
    }

    /// Write every plugin state that has a temperature again, in the home's units as they are now.
    pub fn reconvert_units(&self) {
        let to = self.home_temperature_unit();
        let natives: Vec<(EntityId, NativeState)> =
            self.natives.lock().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (id, n) in natives {
            let (state, attrs) = units::to_home_units(id.domain(), n.state, n.attrs, to);
            if let Err(e) = self.runewatt.states.set(id.clone(), state, attrs, SetStateOptions::default()) {
                tracing::warn!(plugin = %n.plugin, entity = %id, "couldn't show it in the new units: {e}");
            }
        }
    }

    /// Redo temperatures whenever the owner changes the home's units.
    pub fn watch_units(self: &Arc<Self>) -> JoinHandle<()> {
        let mut sub = self.runewatt.bus.subscribe(Some(runewatt_core::event::event_types::CORE_CONFIG_UPDATED));
        let me = Arc::downgrade(self);
        let mut unit = self.home_temperature_unit();
        tokio::spawn(async move {
            while sub.recv().await.is_some() {
                let Some(b) = me.upgrade() else { break };
                let now = b.home_temperature_unit();
                if now != unit {
                    unit = now;
                    b.reconvert_units();
                }
            }
        })
    }

    /// A call's targets grouped by the temperature unit their plugin speaks (with its step), for a
    /// service that sets a temperature; empty for any other service.
    fn native_units_of(&self, call: &CoreCall) -> Vec<(Option<DeviceUnit>, Vec<String>)> {
        if units::call_keys(&call.domain, &call.service).is_empty() {
            return Vec::new();
        }
        let natives = self.natives.lock();
        let mut groups: Vec<(Option<DeviceUnit>, Vec<String>)> = Vec::new();
        for t in call.targets() {
            let unit = natives.get(t).map(|n| (n.unit, n.attrs.get("target_temp_step").and_then(Value::as_f64)));
            match groups.iter_mut().find(|(u, _)| *u == unit) {
                Some((_, ids)) => ids.push(t.to_string()),
                None => groups.push((unit, vec![t.to_string()])),
            }
        }
        groups
    }
}

impl CoreBridge {
    /// Area for a plugin's `suggested_area`: an existing one by name, or a new one within the
    /// per-plugin and global caps (gate H1-b); otherwise none.
    fn area_for(&self, plugin_id: &str, name: &str) -> BridgeResult<Option<String>> {
        let areas = &self.runewatt.registries.areas;
        if let Some(a) = areas.get_by_name(name) {
            return Ok(Some(a.area_id));
        }
        let mut created = self.areas_created.lock();
        let n = created.entry(plugin_id.to_owned()).or_default();
        if *n >= MAX_AREAS_PER_PLUGIN || areas.list().len() >= MAX_AREAS_TOTAL {
            return Ok(None);
        }
        *n += 1;
        Ok(Some(areas.create(name).map_err(bad)?.area_id))
    }

    /// Remove a device no entity refers to any more (orphans used to pile up, gate H1-b).
    fn prune_device_if_orphan(&self, device_id: &str) {
        let r = &self.runewatt.registries;
        if r.entities.entities_for_device(device_id).is_empty() && r.devices.get(device_id).is_some() {
            let _ = r.devices.remove(device_id);
        }
    }

    fn register_entity_on_device(
        &self,
        plugin_id: &str,
        desc: &EntityDescription,
        initial: StateUpdate,
        device_id: Option<String>,
        sensitive: bool,
    ) -> BridgeResult<String> {
        let h = &self.runewatt;
        // Names in the server's language: an `@common.` name is looked up in the common
        // dictionary, and an entity with a `translation_key` and no name of its own takes
        // `entity.<domain>.<key>.name` from the plugin's translations (as in HA).
        // The host already put the names in the server language (docs/localization.md).
        let entity_name = desc.name.clone();
        let friendly_name = match (&desc.device, &entity_name) {
            (Some(d), Some(n)) => Some(format!("{} {}", d.name, n)),
            (Some(d), None) => Some(d.name.clone()),
            (None, n) => n.clone(),
        };
        // Sensitive entities get ids namespaced by the plugin (`lock.<short>_<hash>_front_door`)
        // so a plugin can't pre-empt canonical names such as `lock.front_door` that automations
        // and dashboards refer to (review H2, gate N3). The prefix is always added and includes
        // a hash of the full plugin id, so the publisher can't align it with a canonical name.
        // Other domains keep HA-style ids. Any id already used by a registry entry (any
        // platform) or a live state is never taken: the registry suffixes `_2` — except for
        // sensitive ids, where a foreign holder makes registration fail loudly instead
        // (v0.2-rerun M-2): silently moving the real lock to `_2` would hand the canonical
        // id, and the codes users send to it, to whoever registered first.
        let base = friendly_name.as_deref().map(slug).filter(|s| !s.is_empty());
        let suggested_object_id = if sensitive {
            let prefix = sensitive_prefix(&self.state_id(plugin_id));
            Some(format!("{prefix}_{}", base.unwrap_or_else(|| slug(&desc.unique_id))))
        } else {
            base
        };
        let entry = h
            .register_entity(EntityRegistration {
                domain: desc.domain.clone(),
                platform: plugin_id.to_owned(),
                unique_id: desc.unique_id.clone(),
                suggested_object_id,
                original_name: entity_name.clone(),
                original_icon: desc.icon.clone(),
                original_device_class: desc.device_class.clone(),
                device_id,
                entity_category: desc.entity_category.clone(),
                has_entity_name: desc.device.is_some(),
                supported_features: u64::from(desc.supported_features),
                unit_of_measurement: desc.unit_of_measurement.clone(),
                translation_key: desc.extra.get("translation_key").and_then(Value::as_str).map(str::to_owned),
                // Only applies when the entry is created; afterwards the user's choice stands.
                disabled_by: (!desc.enabled_by_default).then(|| "integration".to_owned()),
                exclusive_id: sensitive,
                ..Default::default()
            })
            .map_err(|e| match e {
                runewatt_core::registry::RegistryError::AlreadyExists(what) if sensitive => {
                    let msg = format!(
                        "refused to create sensitive entity {what}: another integration already holds that id. \
                         Check the Entities page for an impostor before trusting it."
                    );
                    self.warn(plugin_id, msg.clone());
                    BridgeError::Conflict(msg)
                }
                other => bad(other),
            })?;
        if entry.platform != plugin_id {
            return Err(BridgeError::Conflict(format!("{} belongs to {}", entry.entity_id, entry.platform)));
        }
        let id = entry.entity_id.clone();
        if let Some(m) = self.entities.read().get(&id)
            && m.plugin != plugin_id
        {
            return Err(BridgeError::Conflict(format!("{id} belongs to {}", m.plugin)));
        }
        let meta = EntityMeta {
            plugin: plugin_id.to_owned(),
            // A user-set registry name wins over the plugin's.
            friendly_name: entry.name.clone().or(friendly_name),
            unit: desc.unit_of_measurement.clone(),
            device_class: desc.device_class.clone(),
            state_class: desc.state_class.clone(),
            icon: entry.icon.clone().or(desc.icon.clone()),
            supported_features: desc.supported_features,
            force_update: desc.extra.get("force_update").and_then(Value::as_bool).unwrap_or(false),
            resolve_tracker_location: desc
                .extra
                .get("resolve_tracker_location")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        };
        self.entities.write().insert(id.clone(), meta.clone());
        self.router.claim(id.clone(), plugin_id, self.forwarder(plugin_id));
        self.write(plugin_id, id.clone(), &meta, initial)?;
        Ok(id.to_string())
    }
}

#[async_trait]
impl HostBridge for CoreBridge {
    fn log(&self, plugin_id: &str, level: LogLevel, message: &str) {
        let message: String = message.chars().take(4096).collect();
        // Its own target: Settings › Logs leaves plugin output to each plugin's log, below.
        use crate::server_log::PLUGIN_OUTPUT;
        match level {
            LogLevel::Trace => tracing::trace!(target: PLUGIN_OUTPUT, plugin = plugin_id, "{message}"),
            LogLevel::Debug => tracing::debug!(target: PLUGIN_OUTPUT, plugin = plugin_id, "{message}"),
            LogLevel::Info => tracing::info!(target: PLUGIN_OUTPUT, plugin = plugin_id, "{message}"),
            LogLevel::Warn => tracing::warn!(target: PLUGIN_OUTPUT, plugin = plugin_id, "{message}"),
            LogLevel::Error => tracing::error!(target: PLUGIN_OUTPUT, plugin = plugin_id, "{message}"),
        }
        let mut logs = self.logs.lock();
        let lines = logs.entry(plugin_id.to_owned()).or_default();
        if lines.len() >= 200 {
            lines.pop_front();
        }
        lines.push_back(json!({"time": time::now().to_rfc3339(), "level": format!("{level:?}"), "message": message}));
    }

    async fn backup_read(&self, plugin_id: &str, transfer: &str, offset: u64, len: u32) -> BridgeResult<Vec<u8>> {
        self.backup_transfers.read(plugin_id, transfer, offset, len).await
    }

    async fn backup_write(&self, plugin_id: &str, transfer: &str, offset: u64, data: Vec<u8>) -> BridgeResult<()> {
        self.backup_transfers.write(plugin_id, transfer, offset, data).await
    }

    fn locale(&self) -> LocaleInfo {
        let c = self.runewatt.config.read();
        LocaleInfo {
            language: c.language.clone(),
            us_customary: c.unit_system == "us_customary",
            time_zone: c.time_zone.clone(),
            currency: c.currency.clone(),
            country: c.country.clone(),
        }
    }

    async fn plugin_started(&self, plugin_id: &str, handler: Arc<dyn PluginHandler>) -> BridgeResult<()> {
        self.handlers.write().insert(plugin_id.to_owned(), handler);
        self.runewatt.add_component(plugin_id);
        Ok(())
    }

    fn call_started(&self, plugin_id: &str, context: Option<runewatt_plugin_host::bridge::Context>) {
        match context {
            Some(c) => {
                self.call_ctx
                    .lock()
                    .insert(plugin_id.to_owned(), Context { id: c.id, parent_id: c.parent_id, user_id: c.user_id });
            }
            None => {
                self.call_ctx.lock().remove(plugin_id);
            }
        }
    }

    fn call_finished(&self, plugin_id: &str) {
        self.call_ctx.lock().remove(plugin_id);
    }

    async fn plugin_stopped(&self, plugin_id: &str, reason: StopReason) {
        self.locations.lock().retain(|_, location| location.plugin != plugin_id);
        // The plugin host has logged why already, once per reason.
        if let StopReason::Failed(e) = &reason {
            tracing::debug!(plugin = plugin_id, "plugin stopped: {e}");
        }
        self.handlers.write().remove(plugin_id);
        self.call_ctx.lock().remove(plugin_id);
        self.media_relay.revoke(plugin_id, None);
        if matches!(reason, StopReason::Requested) {
            // Re-read from disk on next start instead of caching every store forever.
            self.storage.evict(&self.state_id(plugin_id));
        }
        if let Some(subs) = self.subs.lock().remove(plugin_id) {
            for s in subs {
                s.abort();
            }
        }
        let mine: Vec<(String, String)> =
            self.services.read().iter().filter(|(_, p)| *p == plugin_id).map(|(k, _)| k.clone()).collect();
        for (d, s) in mine {
            self.runewatt.services.remove(&d, &s);
            self.services.write().remove(&(d, s));
        }
        // Entities stay registered (same ids on restart) but show as unavailable meanwhile.
        // The plugin's own attributes are dropped (only the registry decorations stay), so a
        // stopped plugin pins no attribute memory: the host's state budget is released on
        // unload (gate H1-a).
        self.natives.lock().retain(|_, n| n.plugin != plugin_id);
        let to = self.home_temperature_unit();
        for (id, meta) in self.entities.read().iter().filter(|(_, m)| m.plugin == plugin_id) {
            // A sensor's unit, from its description, in the home's units like its readings.
            let (state, attrs) =
                units::to_home_units(id.domain(), "unavailable".into(), meta.decorate(Default::default()), to);
            let _ = self.runewatt.states.set(id.clone(), state, attrs, SetStateOptions::default());
        }
    }

    async fn register_entity(
        &self,
        plugin_id: &str,
        desc: EntityDescription,
        initial: StateUpdate,
    ) -> BridgeResult<String> {
        let h = &self.runewatt;
        // Entity domains are part of what the user consented to (review H2).
        if !self.policy(plugin_id).entity_domains.contains(&desc.domain) {
            return Err(BridgeError::Denied(format!("{plugin_id} did not declare entity domain {}", desc.domain)));
        }
        let sensitive = runewatt_plugin_host::compat::is_sensitive_entity_domain(&desc.domain);
        let device_id = match &desc.device {
            None => None,
            Some(d) => {
                let identifiers: Vec<(String, String)> =
                    d.identifiers.iter().map(|i| (plugin_id.to_owned(), i.clone())).collect();
                // Where the device is on the LAN, and the MAC this machine sees there
                // (device_merge): the registry joins it with another plugin's device that has it.
                let lan = self.policy(plugin_id).lan;
                let mut reported = d.connections.clone();
                let address = match device_merge::take_address(&mut reported, &lan) {
                    Ok(Some(ip)) if d.via_device.is_none() => Some(ip),
                    // A hub's child is at the hub's address, but isn't the hub.
                    Ok(_) => None,
                    Err(given) => {
                        self.warn(
                            plugin_id,
                            format!("ignored device address {given}: the plugin's network permissions don't reach it"),
                        );
                        None
                    }
                };
                let learned = match address {
                    Some(ip) => self.neighbors.get().await.mac_of(ip),
                    None => None,
                };
                // Connections (MAC addresses, ...) are matched across all integrations by the
                // registry. A plugin may only add ones no other integration's device holds, so it
                // can't attach its entities to a device it doesn't own; a MAC this machine found
                // at the device's address is the exception, joined by the registry's rules below.
                let devices = h.registries.devices.list();
                let mut connections = Vec::new();
                for (kind, value) in reported.iter().take(MAX_DEVICE_IDENTIFIERS) {
                    if kind.is_empty() || kind.len() > 32 || value.is_empty() || value.len() > 128 {
                        return Err(BridgeError::Invalid(format!("bad device connection ({kind:?}, {value:?})")));
                    }
                    let kind = kind.to_ascii_lowercase();
                    let value = match kind.as_str() {
                        "mac" => normalize_mac(value).unwrap_or_else(|| value.to_ascii_lowercase()),
                        _ => value.to_ascii_lowercase(),
                    };
                    let c = (kind, value);
                    let foreign = devices.iter().any(|dev| {
                        dev.connections.contains(&c) && !dev.identifiers.iter().any(|(dom, _)| dom == plugin_id)
                    });
                    if foreign && c.0 == "mac" && learned.as_deref() == Some(c.1.as_str()) {
                        continue;
                    } else if foreign {
                        self.warn(
                            plugin_id,
                            format!("ignored device connection {}={}: another integration's device has it", c.0, c.1),
                        );
                    } else if !connections.contains(&c) {
                        connections.push(c);
                    }
                }
                // `via-device` names one of the plugin's own identifiers, never someone else's device.
                let parent_device_id = match &d.via_device {
                    Some(via) => devices
                        .iter()
                        .find(|dev| dev.identifiers.iter().any(|(dom, id)| dom == plugin_id && id == via))
                        .map(|dev| dev.id.clone()),
                    None => None,
                };
                let info = CoreDevice {
                    identifiers,
                    connections,
                    name: Some(d.name.clone()),
                    manufacturer: d.manufacturer.clone(),
                    model: d.model.clone(),
                    model_id: d.model_id.clone(),
                    serial_number: d.serial_number.clone(),
                    sw_version: d.sw_version.clone(),
                    hw_version: d.hw_version.clone(),
                    parent_device_id,
                    ..Default::default()
                };
                let existing = h.registries.devices.find(&info);
                // Devices are charged to the plugin (gate H1-b): a capped number of them...
                if existing.is_none()
                    && h.registries.devices.count_with_identifier_domain(plugin_id) >= MAX_DEVICES_PER_PLUGIN
                {
                    return Err(BridgeError::LimitExceeded(format!("max {MAX_DEVICES_PER_PLUGIN} devices per plugin")));
                }
                // ...each with a capped identifier set (enforced in the registry).
                // Never drop a lock/alarm/camera/... (or a device that already carries one) into
                // a room on the plugin's say-so: area-targeted calls would reach it. The user
                // assigns those rooms.
                let carries_sensitive = existing.as_ref().is_some_and(|dev| {
                    h.registries
                        .entities
                        .entities_for_device(&dev.id)
                        .iter()
                        .any(|e| runewatt_plugin_host::compat::is_sensitive_entity_domain(e.entity_id.domain()))
                });
                let suggested_area_id = match &d.suggested_area {
                    Some(name) if !sensitive && !carries_sensitive && existing.is_none() => {
                        self.area_for(plugin_id, name)?
                    }
                    _ => None,
                };
                let mut dev =
                    h.registries.devices.get_or_create(CoreDevice { suggested_area_id, ..info }).map_err(bad)?;
                // A device with a lock, alarm, camera, ... never joins another (sources.rs), and
                // one that gets such an entity leaves a device it was joined to.
                if let Some(mac) = &learned
                    && !sensitive
                {
                    let is_sensitive = runewatt_plugin_host::compat::is_sensitive_entity_domain;
                    match h.registries.learn_mac(&dev.id, plugin_id, mac, &is_sensitive) {
                        Ok(MacOutcome::Joined(id)) => {
                            tracing::info!(plugin = plugin_id, device = %id, %mac, "joined another plugin's device with the same MAC");
                            dev = h.registries.devices.get(&id).unwrap_or(dev);
                        }
                        Ok(_) => {}
                        Err(e) => tracing::debug!(plugin = plugin_id, "learning {mac} for {}: {e}", dev.id),
                    }
                }
                if sensitive && dev.platforms().len() > 1 {
                    match h.registries.separate_source(&dev.id, plugin_id) {
                        Ok(own) => dev = own,
                        Err(e) => return Err(bad(e)),
                    }
                }
                // A sensitive entity joining a device that was placed in a room: take the device
                // out of the room so `area_id` targets can't reach the new entity (gate L-3).
                if sensitive
                    && dev.area_id.is_some()
                    && let Err(e) = h.registries.devices.set_area(&dev.id, None)
                {
                    tracing::warn!("clearing area of {}: {e}", dev.id);
                }
                Some(dev.id)
            }
        };
        let r = self.register_entity_on_device(plugin_id, &desc, initial, device_id.clone(), sensitive);
        match (&r, &device_id) {
            // Nothing may stay behind from a failed registration (gate H1-b).
            (Err(_), Some(dev)) => self.prune_device_if_orphan(dev),
            // The owner shows another plugin's entities for this device: hide the newcomer.
            (Ok(_), Some(dev)) if h.registries.devices.get(dev).is_some_and(|d| d.preferred_source.is_some()) => {
                h.registries.apply_preferred_source(dev);
            }
            _ => {}
        }
        r
    }

    async fn set_state(&self, plugin_id: &str, entity_id: &str, update: StateUpdate) -> BridgeResult<()> {
        let (id, meta) = self.owned(plugin_id, entity_id)?;
        self.write(plugin_id, id, &meta, update)
    }

    async fn scan_matches(&self, plugin_id: &str) -> BridgeResult<Vec<runewatt_lan::ScanMatch>> {
        // Only with `lan:discover:hosts` granted, and only the plugin's own patterns.
        let Some(d) = self.policies.read().get(plugin_id).and_then(|p| p.discovery.clone()) else {
            return Err(BridgeError::Denied("lan:discover:hosts".into()));
        };
        let matcher = self.scan_matcher.read().clone();
        Ok(matcher.map(|m| m(&d)).unwrap_or_default())
    }

    async fn reconcile_inventory(&self, plugin_id: &str, keep: &[String]) -> BridgeResult<()> {
        if keep.len() > 4096 {
            return Err(BridgeError::LimitExceeded("inventory exceeds 4096 entries".into()));
        }
        let mut ids = std::collections::HashSet::new();
        for id in keep {
            let (id, _) = self.owned(plugin_id, id)?;
            if !self.runewatt.registries.entities.get(&id).is_some_and(|e| e.platform == plugin_id) {
                return Err(BridgeError::Denied("inventory entity belongs to another plugin".into()));
            }
            if !ids.insert(id) {
                return Err(BridgeError::Invalid("inventory contains duplicate entities".into()));
            }
        }
        let stale: Vec<_> = self
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .filter(|e| e.platform == plugin_id && !ids.contains(&e.entity_id))
            .collect();
        for entry in stale {
            self.remove_inventory_entry(plugin_id, &entry.entity_id);
        }
        Ok(())
    }

    async fn remove_entity(&self, plugin_id: &str, entity_id: &str) -> BridgeResult<()> {
        let (id, _) = self.owned(plugin_id, entity_id)?;
        self.remove_inventory_entry(plugin_id, &id);
        Ok(())
    }

    async fn get_state(&self, plugin_id: &str, entity_id: &str) -> BridgeResult<Option<EntityState>> {
        let owned =
            EntityId::new(entity_id).ok().and_then(|id| self.entities.read().get(&id).map(|m| m.plugin == plugin_id))
                == Some(true);
        if !owned && !self.policy(plugin_id).can_read(entity_id) {
            return Err(BridgeError::Denied(format!("reading {entity_id} requires entities:read:<pattern>")));
        }
        Ok(self.runewatt.states.get_str(entity_id).map(|s| EntityState {
            entity_id: s.entity_id.to_string(),
            state: s.state.clone(),
            attributes: Value::Object(s.attributes.clone()),
            last_changed: time::isoformat(&s.last_changed),
            last_updated: time::isoformat(&s.last_updated),
            context: to_ctx(&s.context),
        }))
    }

    async fn fire_event(&self, plugin_id: &str, event_type: &str, mut data: Value) -> BridgeResult<()> {
        if matches!(event_type, "state_changed" | "state_reported")
            || event_type == runewatt_core::device_triggers::EVENT
        {
            return Err(BridgeError::Denied(format!("{event_type} can only be fired by the host")));
        }
        if let Some(g) = self.policy(plugin_id).grants
            && !g.can_fire(event_type)
        {
            return Err(BridgeError::Denied(format!("firing {event_type} requires events:fire:{event_type}")));
        }
        let parent = self.parent_of(plugin_id);
        let ctx = Self::plugin_ctx(parent.as_ref());
        if data.get("tag_scan") == Some(&Value::Bool(true)) {
            if event_type == "tag_scanned" || data.get("device_trigger") == Some(&Value::Bool(true)) {
                return Err(BridgeError::Invalid("tag scan needs one source event".into()));
            }
            let entity = data
                .get("entity_id")
                .and_then(Value::as_str)
                .ok_or_else(|| BridgeError::Invalid("tag scan needs its reader entity".into()))?;
            let (id, _) = self.owned(plugin_id, entity)?;
            let state =
                self.runewatt.states.get(&id).ok_or_else(|| BridgeError::Invalid("tag reader has no state".into()))?;
            if id.domain() != "event"
                || state.state == "unavailable"
                || state.attributes.get("tag_scanner") != Some(&Value::Bool(true))
            {
                return Err(BridgeError::Invalid("entity is not an available tag reader".into()));
            }
            let tag = data
                .get("tag_id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty() && s.len() <= 255 && !s.chars().any(char::is_control))
                .ok_or_else(|| BridgeError::Invalid("invalid tag ID".into()))?;
            let device = self.runewatt.registries.entities.get(&id).and_then(|e| e.device_id);
            let scan = json!({"entity_id":id,"tag_id":tag,"device_id":device,"plugin_id":plugin_id});
            self.runewatt.bus.fire("tag_scanned", scan, ctx.clone());
            data["device_id"] = json!(device);
            data["plugin_id"] = json!(plugin_id);
        }
        if data.get("device_trigger") == Some(&Value::Bool(true)) {
            let entity_id = data
                .get("entity_id")
                .and_then(Value::as_str)
                .ok_or_else(|| BridgeError::Invalid("device trigger needs its event entity".into()))?;
            let (id, _) = self.owned(plugin_id, entity_id)?;
            let device = self
                .runewatt
                .registries
                .entities
                .get(&id)
                .and_then(|e| e.device_id)
                .ok_or_else(|| BridgeError::Invalid("device trigger entity is not attached to a device".into()))?;
            let definition = runewatt_core::device_triggers::Definition::from_value(&data)
                .ok_or_else(|| BridgeError::Invalid("device trigger needs domain, type and subtype".into()))?;
            if !runewatt_core::device_triggers::entities_for(&self.runewatt, &device, &definition).contains(&id) {
                return Err(BridgeError::Invalid("device trigger was not discovered on this event entity".into()));
            }
            // Old ids of devices joined into this one, so triggers set up with them still fire.
            let former = self.runewatt.registries.devices.get(&device).map(|d| d.former_ids).unwrap_or_default();
            data["device_id"] = json!(device);
            data["plugin_id"] = json!(plugin_id);
            data[runewatt_core::device_triggers::FORMER_IDS] = json!(former);
            self.runewatt.bus.fire(runewatt_core::device_triggers::EVENT, data.clone(), ctx.clone());
        }
        self.runewatt.bus.fire(event_type, data, ctx);
        Ok(())
    }

    async fn subscribe_events(&self, plugin_id: &str, event_type: &str) -> BridgeResult<mpsc::Receiver<Event>> {
        let filter = (event_type != "*").then_some(event_type);
        let wildcard = filter.is_none();
        let mut sub = self.runewatt.bus.subscribe(filter);
        let (tx, rx) = mpsc::channel(64);
        let plugin = plugin_id.to_owned();
        let me = self.me.clone();
        let task = tokio::spawn(async move {
            loop {
                // Exit as soon as the plugin side goes away (unsubscribe or restart), not on
                // the next matching event (review L3).
                let ev = tokio::select! {
                    ev = sub.recv() => match ev { Some(ev) => ev, None => break },
                    _ = tx.closed() => break,
                };
                // The same rules as a limited token's (runewatt_api::event_filter): state events
                // only for entities the plugin owns or may read (review M5); call_service only
                // when it may read every entity the call resolved to, never with secrets (`code`,
                // `pin`, …) in it, since the owning plugin gets the code through its own service
                // handler (v0.3 review M1); anything else only when it subscribed to that type by
                // name, or reads every entity.
                let Some(me) = me.upgrade() else { break };
                let viewer = PluginViewer { bridge: &me, plugin: &plugin, policy: me.policy(&plugin), wildcard };
                let Some(raw) = runewatt_api::event_filter::filter_event(&viewer, &me.runewatt, &ev) else { continue };
                drop(me);
                let Ok(ev) = serde_json::from_value::<Event>(raw) else { continue };
                match tx.try_send(ev) {
                    Ok(()) => {}
                    // Slow plugin: drop the event rather than stall the bus.
                    Err(mpsc::error::TrySendError::Full(_)) => tracing::debug!(plugin = %plugin, "dropping event"),
                    Err(mpsc::error::TrySendError::Closed(_)) => break,
                }
            }
        });
        let mut subs = self.subs.lock();
        let list = subs.entry(plugin_id.to_owned()).or_default();
        list.retain(|t| !t.is_finished());
        list.push(task);
        Ok(rx)
    }

    async fn register_service(&self, plugin_id: &str, desc: ServiceDescription) -> BridgeResult<()> {
        let key = (desc.domain.clone(), desc.service.clone());
        if EntityServiceRouter::is_entity_service(&desc.domain, &desc.service) {
            return Err(BridgeError::Conflict(format!("{}.{} is an entity service", desc.domain, desc.service)));
        }
        // Only under a domain the plugin holds (runewatt_pkg::domains): the host's own check
        // goes by the manifest, which may declare a domain another plugin holds.
        if let Some(g) = self.policy(plugin_id).grants
            && !g.owns_domain(&desc.domain)
        {
            return Err(BridgeError::Denied(format!("the domain {} isn't one this plugin holds", desc.domain)));
        }
        {
            let services = self.services.read();
            if let Some(((_, _), p)) = services.iter().find(|((d, _), p)| d == &desc.domain && *p != plugin_id) {
                return Err(BridgeError::Conflict(format!("the domain {} belongs to {p}", desc.domain)));
            }
            // A domain with services no plugin registered is Runewatt's own.
            if !services.keys().any(|(d, _)| d == &desc.domain)
                && self.runewatt.services.domains().contains(&desc.domain)
            {
                return Err(BridgeError::Conflict(format!("the domain {} is one of Runewatt's own", desc.domain)));
            }
        }
        match self.services.read().get(&key) {
            Some(p) if p != plugin_id => {
                return Err(BridgeError::Conflict(format!("{}.{} belongs to {p}", desc.domain, desc.service)));
            }
            Some(_) => {}
            None if self.runewatt.services.has_service(&desc.domain, &desc.service) => {
                return Err(BridgeError::Conflict(format!("{}.{} already exists", desc.domain, desc.service)));
            }
            None => {}
        }
        let core = CoreDesc {
            name: desc.name.clone(),
            description: desc.description.clone(),
            fields: fields_from_schema(desc.fields_schema.as_ref()),
            target: None,
            supports_response: match desc.response {
                ResponseMode::None => SupportsResponse::None,
                ResponseMode::Optional => SupportsResponse::Optional,
                ResponseMode::Only => SupportsResponse::Only,
            },
        };
        self.runewatt
            .services
            .register(&desc.domain, &desc.service, core, self.forwarder(plugin_id))
            .map_err(bridge_err)?;
        self.services.write().insert(key, plugin_id.to_owned());
        Ok(())
    }

    async fn call_service(&self, plugin_id: &str, call: ServiceCall) -> BridgeResult<Option<Value>> {
        if let Some(g) = self.policy(plugin_id).grants
            && !g.can_call(&call.domain, &call.service)
        {
            return Err(BridgeError::Denied(format!(
                "calling {}.{} requires services:call:{}",
                call.domain, call.service, call.domain
            )));
        }
        // A plugin's calls are serialized: calling itself would wait on its own mailbox.
        if self.services.read().get(&(call.domain.clone(), call.service.clone())).map(String::as_str) == Some(plugin_id)
        {
            return Err(BridgeError::Denied("a plugin cannot call its own service".into()));
        }
        let mut data = match call.data {
            Value::Object(m) => m,
            Value::Null => Map::new(),
            _ => return Err(BridgeError::Invalid("service data must be an object".into())),
        };
        if !call.target_entity_ids.is_empty() {
            data.insert("entity_id".into(), json!(call.target_entity_ids));
        }
        // Resolve *all* target forms (typed ids, `entity_id` in data, `all`, areas, devices)
        // exactly as core will, and take the plugin's own entities out (review M1). If nothing
        // is left, the call would only have re-entered the plugin: refuse it.
        if let Some(resolved) = self.runewatt.services.resolve_targets(&call.domain, &data).map_err(bridge_err)? {
            let mine: Vec<EntityId> = {
                let ents = self.entities.read();
                resolved
                    .iter()
                    .filter(|e| e.domain() == call.domain && ents.get(*e).is_some_and(|m| m.plugin == plugin_id))
                    .cloned()
                    .collect()
            };
            if !mine.is_empty() {
                let rest: Vec<String> =
                    resolved.iter().filter(|e| !mine.contains(e)).map(ToString::to_string).collect();
                if rest.is_empty() {
                    return Err(BridgeError::Denied(format!(
                        "{} only targets this plugin's own entities; update them directly",
                        mine.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
                    )));
                }
                for k in TARGET_KEYS {
                    data.remove(k);
                }
                data.insert("entity_id".into(), json!(rest));
            }
        }
        let parent = self.parent_of(plugin_id);
        let ctx = match (parent.as_ref(), call.context.as_ref()) {
            (Some(p), _) => Self::plugin_ctx(Some(p)),
            (None, Some(c)) => from_ctx(c),
            (None, None) => Context::new(),
        };
        // Record the call chain so a cycle back into this plugin is refused, not deadlocked.
        let mut chain = parent.as_ref().and_then(|p| self.chains.lock().get(&p.id).cloned()).unwrap_or_default();
        chain.push(plugin_id.to_owned());
        self.chains.lock().insert(ctx.id.clone(), chain);
        let r = self
            .runewatt
            .services
            .call(&call.domain, &call.service, data, None, ctx.clone(), call.return_response)
            .await
            .map_err(bridge_err);
        self.chains.lock().remove(&ctx.id);
        r
    }

    async fn storage_get(&self, plugin_id: &str, key: &str) -> BridgeResult<Option<Vec<u8>>> {
        check_storage_key(key)?;
        self.storage.get(&self.state_id(plugin_id), key)
    }
    async fn storage_set(&self, plugin_id: &str, key: &str, value: Vec<u8>) -> BridgeResult<()> {
        check_storage_key(key)?;
        if let Some(g) = self.policy(plugin_id).grants {
            // The same sum the plugin host makes: what's stored, less the old value, plus the
            // new one, each key charged its overhead.
            let used = self.storage.usage(&self.state_id(plugin_id))?;
            let old = self
                .storage
                .get(&self.state_id(plugin_id), key)?
                .map(|v| (v.len() + key.len()) as u64 + STORAGE_KEY_OVERHEAD)
                .unwrap_or(0);
            let new = used.saturating_sub(old) + (key.len() + value.len()) as u64 + STORAGE_KEY_OVERHEAD;
            if new > g.storage_bytes {
                return Err(BridgeError::LimitExceeded(format!(
                    "storage quota of {} bytes would be exceeded",
                    g.storage_bytes
                )));
            }
        }
        self.storage.set(&self.state_id(plugin_id), key, value).await
    }
    async fn storage_delete(&self, plugin_id: &str, key: &str) -> BridgeResult<()> {
        check_storage_key(key)?;
        self.storage.delete(&self.state_id(plugin_id), key).await
    }
    async fn storage_list(&self, plugin_id: &str, prefix: &str) -> BridgeResult<Vec<String>> {
        let mut keys = self.storage.list(&self.state_id(plugin_id), prefix)?;
        keys.retain(|k| !k.starts_with(RESERVED_STORAGE_PREFIX));
        Ok(keys)
    }
    async fn lan_state_get(&self, plugin_id: &str) -> BridgeResult<Option<Vec<u8>>> {
        self.storage.get(&self.state_id(plugin_id), LAN_STATE_KEY)
    }
    async fn lan_state_set(&self, plugin_id: &str, state: Vec<u8>) -> BridgeResult<()> {
        self.storage.set(&self.state_id(plugin_id), LAN_STATE_KEY, state).await
    }
    async fn storage_usage(&self, plugin_id: &str) -> BridgeResult<u64> {
        self.storage.usage(&self.state_id(plugin_id))
    }

    async fn http_fetch(&self, plugin_id: &str, req: HttpRequest) -> BridgeResult<HttpResponse> {
        let policy = self.policy(plugin_id).net;
        self.http.fetch(&policy, req).await
    }
    async fn http_stream(
        &self,
        plugin_id: &str,
        req: HttpRequest,
    ) -> BridgeResult<(HttpResponse, Box<dyn HttpStream>)> {
        self.http.open_stream(&self.policy(plugin_id).net, req).await
    }
    async fn media_relay_publish(
        &self,
        plugin_id: &str,
        source: MediaSource,
        ttl: std::time::Duration,
        suffix: &str,
    ) -> BridgeResult<String> {
        let base = crate::pipelines::speak::players_base_url(&self.runewatt, self.media_relay.listening()).ok_or_else(
            || {
                BridgeError::Unavailable(
                    "speakers need Runewatt's address: set the internal address in Settings › General".into(),
                )
            },
        )?;
        Ok(self.media_relay.publish(&base, plugin_id, source, ttl, suffix))
    }
    async fn media_relay_revoke(&self, plugin_id: &str, url: Option<&str>) {
        self.media_relay.revoke(plugin_id, url);
    }
    async fn websocket_connect(
        &self,
        plugin_id: &str,
        req: WebSocketRequest,
    ) -> BridgeResult<(Option<String>, Box<dyn WebSocket>)> {
        self.websocket.connect(&self.policy(plugin_id).net, req).await
    }
    async fn smtp_connect(
        &self,
        plugin_id: &str,
        host: &str,
        port: u16,
        timeout: std::time::Duration,
    ) -> BridgeResult<Box<dyn SmtpStream>> {
        self.smtp.connect(&self.policy(plugin_id).net, host, port, timeout).await
    }
    fn smtp_tls(&self) -> BridgeResult<Arc<rustls::ClientConfig>> {
        Ok(self.smtp.tls())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A plugin registers services only under the domains it holds; a domain another plugin
    /// or Runewatt itself has services in is refused whatever the plugin was granted.
    #[tokio::test]
    async fn services_go_only_under_domains_the_plugin_holds() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        let policy = |id: &str, declared: &[&str], held: &[&str]| {
            let m: runewatt_pkg::Manifest = serde_json::from_value(json!({
                "manifest_version": 1, "id": id, "name": "x", "version": "1.0.0", "api": "0.1.0", "domains": declared,
            }))
            .unwrap();
            let mut p = super::super::bridge_policy(&m, &[], &runewatt_plugin_host::HostPolicy::default());
            Arc::make_mut(p.grants.as_mut().unwrap()).domains = held.iter().map(ToString::to_string).collect();
            p
        };
        let desc = |domain: &str, service: &str| ServiceDescription {
            domain: domain.into(),
            service: service.into(),
            name: None,
            description: None,
            fields_schema: None,
            response: ResponseMode::None,
        };
        bridge.set_policy("a.one", policy("a.one", &["alpha"], &["alpha"]));
        bridge.register_service("a.one", desc("alpha", "x")).await.unwrap();
        // Declared, but held by another plugin.
        bridge.set_policy("b.two", policy("b.two", &["alpha", "beta"], &["beta"]));
        let e = bridge.register_service("b.two", desc("alpha", "y")).await.unwrap_err();
        assert!(e.to_string().contains("isn't one this plugin holds"), "{e}");
        bridge.register_service("b.two", desc("beta", "y")).await.unwrap();
        // Even granted, a domain another plugin has services in stays its.
        bridge.set_policy("b.two", policy("b.two", &["alpha", "beta"], &["alpha", "beta"]));
        let e = bridge.register_service("b.two", desc("alpha", "y")).await.unwrap_err();
        assert!(e.to_string().contains("belongs to a.one"), "{e}");
        // Runewatt's own domains.
        rw.services.register_fn("corething", "run", Default::default(), |_| async { Ok(Default::default()) }).unwrap();
        bridge.set_policy("c.three", policy("c.three", &["corething"], &["corething"]));
        let e = bridge.register_service("c.three", desc("corething", "other")).await.unwrap_err();
        assert!(e.to_string().contains("one of Runewatt's own"), "{e}");
    }

    #[tokio::test]
    async fn tracker_locations_follow_zones_permissions_and_stop_without_revival() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        let policy = |read| PluginPolicy {
            entity_domains: vec!["device_tracker".into()],
            read: if read { vec!["zone.*".into()] } else { vec![] },
            ..Default::default()
        };
        bridge.set_policy("tracker", policy(false));
        let zone = |id: &str, attrs: Value| {
            rw.states
                .set(EntityId::new(id).unwrap(), "0", attrs.as_object().unwrap().clone(), SetStateOptions::default())
                .unwrap()
        };
        zone("zone.home", json!({"latitude":52,"longitude":4,"radius":100,"friendly_name":"Home"}));
        zone("zone.work", json!({"latitude":53,"longitude":4,"radius":100,"friendly_name":"Office"}));
        let mut desc = EntityDescription::new("device_tracker", "phone");
        desc.extra.insert("resolve_tracker_location".into(), json!(true));
        let report = |attrs| StateUpdate { state: "unknown".into(), attributes: attrs };
        let id = bridge
            .register_entity("tracker", desc, report(json!({"latitude":52,"longitude":4,"location_name":null})))
            .await
            .unwrap();
        let eid = EntityId::new(&id).unwrap();
        let state = || rw.states.get(&eid).unwrap();
        assert_eq!(state().state, "unknown");
        assert!(state().attributes.contains_key("location_error"));
        bridge.set_policy("tracker", policy(true));
        assert_eq!(state().state, "home");
        assert_eq!(state().attributes["in_zones"], json!(["zone.home"]));
        assert!(!state().attributes.contains_key("location_name"));
        let watcher = bridge.watch_locations();
        zone("zone.home", json!({"latitude":51,"longitude":4,"radius":100}));
        tokio::time::timeout(Duration::from_secs(2), async {
            while state().state != "not_home" {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        bridge.set_state("tracker", &id, report(json!({"in_zones":["zone.work"],"location_name":null}))).await.unwrap();
        assert_eq!(state().state, "Office");
        assert!(runewatt_automation::eval::in_zone(&state(), "zone.work", None));
        bridge.set_policy("tracker", policy(false));
        assert_eq!(state().state, "unknown");
        assert_eq!(state().attributes["in_zones"], json!([]));
        bridge
            .set_state(
                "tracker",
                &id,
                StateUpdate {
                    state: "home".into(),
                    attributes: json!({"location_name":"home","in_zones":["zone.home"]}),
                },
            )
            .await
            .unwrap();
        assert_eq!(state().state, "home");
        assert!(runewatt_automation::eval::in_zone(&state(), "zone.home", None));
        bridge.set_policy("tracker", policy(true));
        bridge.plugin_stopped("tracker", StopReason::Requested).await;
        assert_eq!(state().state, "unavailable");
        zone("zone.home", json!({"latitude":52,"longitude":4,"radius":100}));
        bridge.reproject_locations(None);
        assert_eq!(state().state, "unavailable");
        bridge.remove_entity("tracker", &id).await.unwrap();
        bridge.reproject_locations(None);
        assert!(rw.states.get(&eid).is_none());
        watcher.abort();
    }

    #[tokio::test]
    async fn inventory_reconciliation_prunes_persisted_entries_and_preserves_customizations() {
        use runewatt_core::registry::EntityUpdate;
        let _ = rustls::crypto::ring::default_provider().install_default();
        let tmp = tempfile::tempdir().unwrap();
        let rw = Runewatt::load(tmp.path()).unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        let plugin = "runewatt.unifi";
        let policy = PluginPolicy { entity_domains: vec!["sensor".into()], ..Default::default() };
        bridge.set_policy(plugin, policy.clone());
        let desc = |uid: &str| {
            let mut d = EntityDescription::new("sensor", uid);
            d.device = Some(DeviceInfo { identifiers: vec![uid.into()], name: uid.into(), ..Default::default() });
            d
        };
        let initial = StateUpdate { state: "online".into(), attributes: json!({}) };
        let old = bridge.register_entity(plugin, desc("old"), initial.clone()).await.unwrap();
        let kept = bridge.register_entity(plugin, desc("keep"), initial.clone()).await.unwrap();
        let old_id = EntityId::new(&old).unwrap();
        let old_device = rw.registries.entities.get(&old_id).unwrap().device_id.unwrap();
        let renamed = EntityId::new("sensor.my_router").unwrap();
        rw.registries
            .entities
            .update(
                &EntityId::new(&kept).unwrap(),
                EntityUpdate {
                    new_entity_id: Some(renamed.clone()),
                    name: Some(Some("My router".into())),
                    disabled_by: Some(Some("user".into())),
                    ..Default::default()
                },
            )
            .unwrap();
        // A registry-owned entity from another integration shares the old device.
        let foreign = rw
            .register_entity(EntityRegistration {
                domain: "sensor".into(),
                platform: "foreign".into(),
                unique_id: "shared".into(),
                device_id: Some(old_device.clone()),
                ..Default::default()
            })
            .unwrap();
        rw.registries.entities.flush();
        rw.registries.devices.flush();
        drop(bridge);
        drop(rw);
        // Cold host: old entities have never been registered by this plugin instance.
        let rw = Runewatt::load(tmp.path()).unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        bridge.set_policy(plugin, policy);
        let kept = bridge.register_entity(plugin, desc("keep"), initial.clone()).await.unwrap();
        assert_eq!(kept, renamed.to_string());
        for invalid in [
            vec![kept.clone(), foreign.entity_id.to_string()],
            vec![kept.clone(), kept.clone()],
            vec!["sensor.unknown".into()],
            vec![kept.clone(); 4097],
        ] {
            assert!(bridge.reconcile_inventory(plugin, &invalid).await.is_err());
            assert!(rw.registries.entities.get(&old_id).is_some(), "validation must precede every removal");
        }
        bridge.reconcile_inventory(plugin, std::slice::from_ref(&kept)).await.unwrap();
        assert!(rw.registries.entities.get(&old_id).is_none());
        assert!(rw.registries.devices.get(&old_device).is_some(), "shared device must remain");
        assert!(rw.registries.entities.get(&foreign.entity_id).is_some());
        let kept_entry = rw.registries.entities.get(&renamed).unwrap();
        assert_eq!(kept_entry.name.as_deref(), Some("My router"));
        assert_eq!(kept_entry.disabled_by.as_deref(), Some("user"));
        let kept_device = kept_entry.device_id.unwrap();
        let active = bridge.register_entity(plugin, desc("active"), initial).await.unwrap();
        assert!(rw.states.get_str(&active).is_some());
        bridge.reconcile_inventory(plugin, &[]).await.unwrap();
        assert!(rw.states.get_str(&active).is_none());
        assert!(bridge.entities_of(plugin).is_empty());
        assert!(bridge.natives.lock().is_empty());
        assert!(rw.registries.devices.get(&kept_device).is_none(), "orphan device is removed");
        assert!(rw.registries.entities.get(&foreign.entity_id).is_some());
        rw.registries.entities.flush();
        let again = Runewatt::load(tmp.path()).unwrap();
        assert_eq!(again.registries.entities.list().len(), 1, "cleanup persists");
    }

    #[tokio::test]
    async fn device_trigger_binding_uses_registry_ownership_and_runs_device_automations() {
        check_device_trigger_binding("runewatt.mqtt", "mqtt_client_trigger", "mqtt", "action", "left_click").await;
    }

    #[tokio::test]
    async fn hue_actions_use_device_registry_permissions_and_run_automations() {
        check_device_trigger_binding("runewatt.hue", "hue_bridge_event", "hue", "short_release", "button_1").await;
    }

    async fn check_device_trigger_binding(plugin: &str, source_event: &str, domain: &str, kind: &str, subtype: &str) {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        bridge.set_policy(plugin, PluginPolicy { entity_domains: vec!["event".into()], ..Default::default() });
        let mut desc = EntityDescription::new("event", format!("{domain}-trigger:remote"));
        desc.device = Some(DeviceInfo {
            identifiers: vec![format!("{domain}:remote")],
            name: "Remote".into(),
            ..Default::default()
        });
        let definition = json!({"domain":domain,"type":kind,"subtype":subtype});
        let initial = StateUpdate { state: "unknown".into(), attributes: json!({"device_triggers":[definition]}) };
        let entity = bridge.register_entity(plugin, desc.clone(), initial.clone()).await.unwrap();
        let device = rw.registries.entities.get(&EntityId::new(&entity).unwrap()).unwrap().device_id.unwrap();
        let mut events = rw.bus.subscribe(Some(runewatt_core::device_triggers::EVENT));
        let mut clicks = rw.bus.subscribe(Some("clicked"));
        let payload = json!({"device_trigger":true,"entity_id":entity,"device_id":"forged",
            "plugin_id":"forged","domain":domain,"type":kind,"subtype":subtype,"payload":"click"});
        let (automation, problems) = runewatt_automation::parse(
            &json!({"id":"remote","alias":"Remote", "mode":"parallel",
            "triggers":[{"trigger":"device","device_id":device,"domain":domain,"type":kind,"subtype":subtype}],
            "actions":[{"event":"clicked","event_data":{"device":"{{ trigger.device_id }}","payload":"{{ trigger.payload }}"}}]}),
        );
        assert!(problems.is_empty(), "{problems:?}");
        let automation = automation.unwrap();
        let requirements = runewatt_automation::validate::requirements_for(&rw, &automation);
        assert_eq!(requirements.entities, std::collections::BTreeSet::from([entity.clone()]));
        assert!(!requirements.indirect_targets && !requirements.reads_all);
        let (waiter, problems) = runewatt_automation::parse(&json!({"id":"waiter","alias":"Waiter",
            "triggers":[{"trigger":"event","event_type":"begin"}],
            "actions":[{"sequence":[{"wait_for_trigger":[{"trigger":"device","device_id":device,"domain":domain,"type":kind,"subtype":subtype}]}]}]}));
        assert!(problems.is_empty(), "{problems:?}");
        let waiter = waiter.unwrap();
        assert_eq!(runewatt_automation::validate::requirements_for(&rw, &waiter).entities, requirements.entities);
        assert!(runewatt_automation::validate::check(&rw, &automation).is_empty());
        let engine = runewatt_automation::Engine::new(rw.clone(), Arc::new(runewatt_automation::AllowAll));
        engine.set(automation.clone(), true);
        for _ in 0..2 {
            bridge.fire_event(plugin, source_event, payload.clone()).await.unwrap();
            let event = tokio::time::timeout(Duration::from_secs(1), events.recv()).await.unwrap().unwrap();
            assert_eq!(event.data["device_id"], device);
            assert_eq!(event.data["plugin_id"], plugin);
            engine.observe(&event);
            let click = tokio::time::timeout(Duration::from_secs(1), clicks.recv()).await.unwrap().unwrap();
            assert_eq!(click.data, json!({"device":device,"payload":"click"}));
        }
        for _ in 0..100 {
            if engine.status("remote").unwrap().running == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(engine.traces("remote").unwrap().len(), 2, "repeat presses must not depend on state changes");
        assert!(bridge.fire_event("other", "other_trigger", payload.clone()).await.is_err());
        assert!(bridge.fire_event(plugin, runewatt_core::device_triggers::EVENT, payload.clone()).await.is_err());
        let mut unknown = payload.clone();
        unknown["subtype"] = json!("not_discovered");
        assert!(bridge.fire_event(plugin, source_event, unknown).await.is_err());
        bridge
            .set_state(
                plugin,
                &entity,
                StateUpdate { state: "unknown".into(), attributes: json!({"device_triggers":[]}) },
            )
            .await
            .unwrap();
        assert!(bridge.fire_event(plugin, source_event, payload.clone()).await.is_err());
        assert!(!runewatt_automation::validate::check(&rw, &automation).is_empty());
        let missing =
            runewatt_automation::validate::missing(&rw, &runewatt_automation::validate::Known::of(&rw), &automation);
        assert_eq!(missing.device_triggers.len(), 1);
        assert_eq!(
            runewatt_automation::validate::missing(&rw, &runewatt_automation::validate::Known::of(&rw), &waiter)
                .device_triggers
                .len(),
            1
        );
        assert_eq!(
            runewatt_automation::validate::requirements_for(&rw, &automation).entities,
            requirements.entities,
            "read permissions must survive discovery being temporarily unavailable"
        );
        // Registration after restart/reannouncement uses the same persistent registry identity.
        let same = bridge.register_entity(plugin, desc, initial).await.unwrap();
        assert_eq!(same, entity);
        assert_eq!(
            rw.registries.entities.get(&EntityId::new(&same).unwrap()).unwrap().device_id.as_deref(),
            Some(device.as_str())
        );
        bridge.remove_entity(plugin, &entity).await.unwrap();
        assert!(bridge.fire_event(plugin, source_event, payload).await.is_err());
    }

    #[tokio::test]
    async fn tag_scans_bind_owned_available_readers_and_reject_forgery() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        let plugin = "runewatt.mqtt";
        bridge.set_policy(plugin, PluginPolicy { entity_domains: vec!["event".into()], ..Default::default() });
        let mut desc = EntityDescription::new("event", "reader");
        desc.device =
            Some(DeviceInfo { identifiers: vec!["reader".into()], name: "Reader".into(), ..Default::default() });
        let initial = StateUpdate { state: "unknown".into(), attributes: json!({"tag_scanner":true}) };
        let entity = bridge.register_entity(plugin, desc, initial.clone()).await.unwrap();
        let device = rw.registries.entities.get(&EntityId::new(&entity).unwrap()).unwrap().device_id.unwrap();
        let payload =
            json!({"tag_scan":true,"entity_id":entity,"tag_id":"kitchen","device_id":"forged","plugin_id":"forged"});
        let mut scans = rw.bus.subscribe(Some("tag_scanned"));
        for _ in 0..2 {
            bridge.fire_event(plugin, "mqtt_client_tag", payload.clone()).await.unwrap();
            let scan = tokio::time::timeout(Duration::from_secs(1), scans.recv()).await.unwrap().unwrap();
            assert_eq!(scan.data["device_id"], device);
            assert_eq!(scan.data["plugin_id"], plugin);
            assert_eq!(scan.data["tag_id"], "kitchen");
        }
        assert!(bridge.fire_event("foreign", "foreign_scan", payload.clone()).await.is_err());
        for bad in [
            json!({"tag_scan":true,"tag_id":"kitchen"}),
            json!({"tag_scan":true,"entity_id":entity,"tag_id":""}),
            json!({"tag_scan":true,"entity_id":entity,"tag_id":"x".repeat(256)}),
            json!({"tag_scan":true,"entity_id":entity,"tag_id":"bad\ninside"}),
            json!({"tag_scan":true,"device_trigger":true,"entity_id":entity,"tag_id":"kitchen"}),
        ] {
            assert!(bridge.fire_event(plugin, "mqtt_client_tag", bad).await.is_err());
        }
        bridge
            .set_state(
                plugin,
                &entity,
                StateUpdate { state: "unavailable".into(), attributes: json!({"tag_scanner":true}) },
            )
            .await
            .unwrap();
        assert!(bridge.fire_event(plugin, "mqtt_client_tag", payload.clone()).await.is_err());
        bridge
            .set_state(plugin, &entity, StateUpdate { state: "unknown".into(), attributes: json!({}) })
            .await
            .unwrap();
        assert!(bridge.fire_event(plugin, "mqtt_client_tag", payload.clone()).await.is_err());
        assert!(tokio::time::timeout(Duration::from_millis(100), scans.recv()).await.is_err());
        let plain = bridge.register_entity(plugin, EntityDescription::new("event", "plain"), initial).await.unwrap();
        bridge
            .fire_event(
                plugin,
                "mqtt_client_tag",
                json!({"tag_scan":true,"entity_id":plain,"tag_id":"plain","device_id":"forged"}),
            )
            .await
            .unwrap();
        let scan = tokio::time::timeout(Duration::from_secs(1), scans.recv()).await.unwrap().unwrap();
        assert!(scan.data["device_id"].is_null());
        bridge.remove_entity(plugin, &entity).await.unwrap();
        assert!(bridge.fire_event(plugin, "mqtt_client_tag", payload).await.is_err());
    }

    async fn next(rx: &mut mpsc::Receiver<Event>) -> String {
        tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap().event_type.clone()
    }

    fn grants(caps: &[&str], storage_bytes: u64) -> Arc<runewatt_plugin_host::Grants> {
        Arc::new(runewatt_plugin_host::Grants {
            domains: vec!["evil".into()],
            entity_domains: vec![],
            capabilities: caps.iter().map(|c| c.parse().unwrap()).collect(),
            network_allow: vec![],
            network_defaults: json!({}),
            allow_insecure_http: false,
            memory_bytes: 1 << 20,
            storage_bytes,
            lan_extension: false,
            udp_extension: false,
            ble_extension: false,
            serial_extension: false,
        })
    }

    fn denied<T: std::fmt::Debug>(r: BridgeResult<T>) {
        assert!(matches!(r, Err(BridgeError::Denied(_))), "{r:?}");
    }

    #[tokio::test]
    async fn official_identity_keeps_storage_pairing_keys_and_sensitive_entity_ids() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        let old = "dev.runewatt.examples.esphome";
        let new = "runewatt.esphome";
        for id in [old, new] {
            bridge.set_policy(id, PluginPolicy { entity_domains: vec!["lock".into()], ..Default::default() });
        }
        bridge.storage_set(old, "pairing", b"paired".to_vec()).await.unwrap();
        bridge.lan_state_set(old, b"private keys".to_vec()).await.unwrap();
        let desc = EntityDescription::new("lock", "front-door");
        let initial = || StateUpdate { state: "locked".into(), attributes: json!({}) };
        let before = bridge.register_entity(old, desc.clone(), initial()).await.unwrap();
        bridge.plugin_stopped(old, StopReason::Requested).await;
        let entry: runewatt_pkg::LockEntry = serde_json::from_value(json!({
            "id":new, "state_id":old, "version":"1.0.0", "api":"0.1.0",
            "manifest_digest":"sha256:test", "package_sha256":"sha256:test",
            "approved_capabilities":[], "signed_by":[]
        }))
        .unwrap();
        bridge.prepare_identity(&entry).unwrap();
        bridge.prepare_identity(&entry).unwrap();
        assert_eq!(bridge.storage_get(new, "pairing").await.unwrap(), Some(b"paired".to_vec()));
        assert_eq!(bridge.lan_state_get(new).await.unwrap(), Some(b"private keys".to_vec()));
        assert_eq!(bridge.storage_get("org.alternative.esphome", "pairing").await.unwrap(), None);
        let after = bridge.register_entity(new, desc, initial()).await.unwrap();
        assert_eq!(before, after);
        assert_eq!(rw.registries.entities.list().len(), 1);
        assert_eq!(rw.registries.entities.list()[0].platform, new);
        assert!(bridge.entities_of(old).is_empty());
        bridge.purge(new);
        assert_eq!(bridge.storage_get(old, "pairing").await.unwrap(), None);
    }

    #[test]
    fn recent_logs_are_bounded_and_isolated_by_plugin() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw), tmp.path().into()).unwrap();
        for n in 0..210 {
            bridge.log("one", LogLevel::Info, &n.to_string());
        }
        bridge.log("two", LogLevel::Warn, &"x".repeat(5000));
        let one = bridge.logs("one");
        assert_eq!(one.as_array().unwrap().len(), 200);
        assert_eq!(one[0]["message"], "10");
        assert_eq!(bridge.logs("two")[0]["message"].as_str().unwrap().len(), 4096);
        assert_eq!(bridge.logs("missing"), json!([]));
    }

    /// A player's internet picture is fetched only from an HTTPS address on its own plugin's
    /// granted allowlist; plain http is refused even when the plugin may use it, and a plugin
    /// without `network:http` (an empty allowlist) gets nothing.
    #[tokio::test]
    async fn internet_pictures_follow_the_owners_allowlist() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw), tmp.path().into()).unwrap();
        bridge.set_net_policy("music", NetPolicy { allow: vec!["i.scdn.co".into()], allow_insecure_http: true });
        let u = |s: &str| url::Url::parse(s).unwrap();
        assert!(bridge.may_fetch_picture("music", &u("https://i.scdn.co/image/ab67616d0000b273")));
        assert!(bridge.may_fetch_picture("music", &u("https://I.SCDN.CO./image/x")));
        assert!(!bridge.may_fetch_picture("music", &u("http://i.scdn.co/image/x")));
        assert!(!bridge.may_fetch_picture("music", &u("https://evil.example/image/x")));
        assert!(!bridge.may_fetch_picture("other", &u("https://i.scdn.co/image/x")));
        let refused = bridge.fetch_picture("other", &u("https://i.scdn.co/image/x"), 1024).await;
        assert!(matches!(refused, Err(BridgeError::Denied(_))));
    }

    /// `runewatt:scan`: each plugin gets what the scanner matched to its own patterns, and a
    /// plugin without `lan:discover:hosts` (no patterns in its policy) gets nothing.
    #[tokio::test]
    async fn scan_matches_follow_each_plugins_own_patterns() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        let hit = |address: &str| runewatt_lan::ScanMatch {
            address: address.into(),
            via: "host".into(),
            ..Default::default()
        };
        // Before the scanner is wired up there is simply nothing.
        let samsung: runewatt_pkg::discovery::Discovery =
            serde_json::from_value(json!({"host": [{"maker": "Samsung*"}]})).unwrap();
        bridge.set_policy("tv", PluginPolicy { discovery: Some(Arc::new(samsung)), ..Default::default() });
        assert!(bridge.scan_matches("tv").await.unwrap().is_empty());
        bridge.set_scan_matcher(Arc::new(move |d| {
            if d.host.iter().any(|m| m.maker.as_deref() == Some("Samsung*")) {
                vec![hit("192.168.0.169")]
            } else {
                vec![]
            }
        }));
        assert_eq!(bridge.scan_matches("tv").await.unwrap(), vec![hit("192.168.0.169")]);
        bridge.set_policy("other", PluginPolicy::default());
        denied(bridge.scan_matches("other").await);
        denied(bridge.scan_matches("unknown").await);
    }

    /// The bridge repeats the plugin host's checks (defense in depth, and the ground work for
    /// running plugins in another process): a plugin that got past the host still can't touch
    /// the LAN keystore, overrun its storage quota, or read, call or fire what it wasn't granted.
    #[tokio::test]
    async fn the_bridge_refuses_what_the_plugin_was_not_granted() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        bridge.set_policy(
            "evil",
            PluginPolicy { grants: Some(grants(&["services:call:light"], 4096)), ..Default::default() },
        );

        // The LAN keystore is the host's: only lan_state_* reach it.
        bridge.lan_state_set("evil", b"private keys".to_vec()).await.unwrap();
        assert_eq!(bridge.lan_state_get("evil").await.unwrap().as_deref(), Some(&b"private keys"[..]));
        denied(bridge.storage_get("evil", LAN_STATE_KEY).await);
        denied(bridge.storage_set("evil", LAN_STATE_KEY, vec![]).await);
        denied(bridge.storage_delete("evil", LAN_STATE_KEY).await);
        denied(bridge.storage_set("evil", "__runewatt_other", vec![]).await);
        bridge.storage_set("evil", "mine", b"x".to_vec()).await.unwrap();
        assert_eq!(bridge.storage_list("evil", "").await.unwrap(), vec!["mine".to_string()]);
        assert_eq!(bridge.lan_state_get("evil").await.unwrap().as_deref(), Some(&b"private keys"[..]));

        // The quota counts everything stored.
        let r = bridge.storage_set("evil", "big", vec![0; 4096]).await;
        assert!(matches!(r, Err(BridgeError::LimitExceeded(_))), "{r:?}");
        bridge.storage_set("evil", "small", vec![0; 1024]).await.unwrap();

        // Reading another plugin's (or the core's) entity needs entities:read.
        let id = EntityId::new("sensor.alarm_code").unwrap();
        rw.states.set(id, "1234", Map::new(), SetStateOptions::default()).unwrap();
        denied(bridge.get_state("evil", "sensor.alarm_code").await);
        bridge.set_policy(
            "evil",
            PluginPolicy { read: vec!["sensor.*".into()], grants: Some(grants(&[], 4096)), ..Default::default() },
        );
        assert_eq!(bridge.get_state("evil", "sensor.alarm_code").await.unwrap().unwrap().state, "1234");

        // Services and events outside the grants.
        let call = ServiceCall {
            domain: "lock".into(),
            service: "unlock".into(),
            data: json!({"entity_id": "lock.front_door"}),
            target_entity_ids: vec![],
            return_response: false,
            context: None,
        };
        denied(bridge.call_service("evil", call).await);
        denied(bridge.fire_event("evil", "garage_opened", json!({})).await);
        bridge.fire_event("evil", "evil_happened", json!({})).await.unwrap();
    }

    /// Another plugin's events go out as it wrote them (a keypad's code, say), so a plugin hears
    /// them only when it subscribed to that type by name or reads every entity: listening with
    /// `*` adds nothing its `entities:read` grants don't. The same rule as for tokens.
    #[tokio::test]
    async fn listening_to_everything_needs_reading_everything_for_other_plugins_events() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        bridge.set_policy("spy", PluginPolicy { read: vec!["sensor.*".into()], ..Default::default() });
        let mut all = bridge.subscribe_events("spy", "*").await.unwrap();
        let mut named = bridge.subscribe_events("spy", "keypad_code").await.unwrap();

        rw.bus.fire("keypad_code", json!({"code": "4711"}), Context::new());
        rw.bus.fire("core_config_updated", json!({}), Context::new());
        assert_eq!(next(&mut named).await, "keypad_code", "asked for by name");
        assert_eq!(next(&mut all).await, "core_config_updated", "the keypad's event was held back");

        bridge.set_policy("spy", PluginPolicy { read: vec!["*".into()], ..Default::default() });
        rw.bus.fire("keypad_code", json!({"code": "4711"}), Context::new());
        assert_eq!(next(&mut all).await, "keypad_code", "it reads every entity");
    }
    struct Recorder(Mutex<Vec<ServiceCall>>);

    #[tokio::test]
    async fn entity_force_update_is_description_metadata_and_resets_on_reregistration() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        bridge.set_policy("meter", PluginPolicy { entity_domains: vec!["sensor".into()], ..Default::default() });
        let update = StateUpdate { state: "12".into(), attributes: json!({"force_update":true}) };
        for force in [None, Some(true), Some(false), None] {
            let mut desc = EntityDescription::new("sensor", "reading");
            if let Some(force) = force {
                desc.extra.insert("force_update".into(), json!(force));
            }
            let id = bridge.register_entity("meter", desc, update.clone()).await.unwrap();
            let mut changes = rw.bus.subscribe(Some("state_changed"));
            let mut reports = rw.bus.subscribe(Some("state_reported"));
            bridge.set_state("meter", &id, update.clone()).await.unwrap();
            assert_eq!(changes.try_recv().is_some(), force == Some(true));
            assert_eq!(reports.try_recv().is_some(), force != Some(true));
        }
    }

    #[async_trait]
    impl PluginHandler for Recorder {
        async fn handle_service_call(&self, call: ServiceCall) -> BridgeResult<Option<Value>> {
            self.0.lock().push(call);
            Ok(None)
        }
    }

    #[tokio::test]
    async fn plugin_scenes_require_a_declared_platform_and_route_only_to_their_owner() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        let initial = StateUpdate { state: "unknown".into(), attributes: json!({}) };
        assert!(
            bridge
                .register_entity("runewatt.hue", EntityDescription::new("scene", "evening"), initial.clone())
                .await
                .is_err()
        );
        bridge.set_policy("runewatt.hue", PluginPolicy { entity_domains: vec!["scene".into()], ..Default::default() });
        bridge.set_policy("other", PluginPolicy { entity_domains: vec!["scene".into()], ..Default::default() });
        let hue = Arc::new(Recorder(Mutex::new(vec![])));
        let other = Arc::new(Recorder(Mutex::new(vec![])));
        bridge.plugin_started("runewatt.hue", hue.clone()).await.unwrap();
        bridge.plugin_started("other", other.clone()).await.unwrap();
        let scene = bridge
            .register_entity("runewatt.hue", EntityDescription::new("scene", "evening"), initial.clone())
            .await
            .unwrap();
        let other_scene =
            bridge.register_entity("other", EntityDescription::new("scene", "other"), initial.clone()).await.unwrap();
        rw.services
            .call(
                "scene",
                "turn_on",
                json!({"entity_id":scene,"transition":2.5}).as_object().unwrap().clone(),
                None,
                Context::new(),
                false,
            )
            .await
            .unwrap();
        assert_eq!(hue.0.lock().len(), 1);
        assert_eq!(hue.0.lock()[0].target_entity_ids, vec![scene.clone()]);
        assert_eq!(hue.0.lock()[0].data["transition"], 2.5);
        assert!(other.0.lock().is_empty());
        assert!(bridge.set_state("runewatt.hue", &other_scene, initial).await.is_err());
        bridge.remove_entity("runewatt.hue", &scene).await.unwrap();
        assert!(rw.states.get_str(&scene).is_none());
    }

    #[tokio::test]
    async fn hue_sensor_configuration_controls_keep_their_category_and_route_only_to_the_owner() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        let hue = Arc::new(Recorder(Mutex::new(vec![])));
        let other = Arc::new(Recorder(Mutex::new(vec![])));
        for (owner, handler) in [("runewatt.hue", hue.clone()), ("other", other.clone())] {
            bridge.set_policy(
                owner,
                PluginPolicy { entity_domains: vec!["switch".into(), "number".into()], ..Default::default() },
            );
            bridge.plugin_started(owner, handler).await.unwrap();
        }
        for (domain, service, uid, fields) in [
            ("switch", "turn_off", "motion:enabled", json!({})),
            ("number", "set_value", "motion:sensitivity", json!({"value":2})),
        ] {
            let mut description = EntityDescription::new(domain, uid);
            description.entity_category = Some("config".into());
            let initial = StateUpdate { state: "unknown".into(), attributes: json!({}) };
            let entity = bridge.register_entity("runewatt.hue", description.clone(), initial.clone()).await.unwrap();
            let foreign = bridge.register_entity("other", description, initial.clone()).await.unwrap();
            assert_eq!(
                rw.registries.entities.get(&EntityId::new(&entity).unwrap()).unwrap().entity_category.as_deref(),
                Some("config")
            );
            let mut data = fields.as_object().unwrap().clone();
            data.insert("entity_id".into(), json!(entity));
            rw.services.call(domain, service, data, None, Context::new(), false).await.unwrap();
            {
                let calls = hue.0.lock();
                let call = calls.last().unwrap();
                assert_eq!(call.target_entity_ids, vec![entity.clone()]);
                assert_eq!(call.data, fields, "target selectors must not appear as control fields");
            }
            assert!(other.0.lock().is_empty());
            assert!(bridge.set_state("runewatt.hue", &foreign, initial).await.is_err());
            bridge.remove_entity("runewatt.hue", &entity).await.unwrap();
            assert!(rw.states.get_str(&entity).is_none());
        }
    }

    /// A thermostat that speaks °F, in a home set to °C and then to °F: it reads in the home's
    /// units, changing the setting redoes it, and setting a temperature reaches it in °F.
    #[tokio::test]
    async fn temperatures_follow_the_home_units_both_ways() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let tmp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw.clone()), tmp.path().into()).unwrap();
        let _watch = bridge.watch_units();
        bridge.set_policy(
            "thermo",
            PluginPolicy { entity_domains: vec!["climate".into(), "sensor".into()], ..Default::default() },
        );
        let calls = Arc::new(Recorder(Mutex::new(Vec::new())));
        bridge.plugin_started("thermo", calls.clone()).await.unwrap();
        let climate = bridge
            .register_entity(
                "thermo",
                EntityDescription::new("climate", "hall"),
                StateUpdate {
                    state: "heat".into(),
                    attributes: json!({"temperature_unit": "°F", "temperature": 70, "current_temperature": 68, "target_temp_step": 1}),
                },
            )
            .await
            .unwrap();
        let sensor = bridge
            .register_entity(
                "thermo",
                EntityDescription {
                    device_class: Some("temperature".into()),
                    unit_of_measurement: Some("°F".into()),
                    ..EntityDescription::new("sensor", "attic")
                },
                StateUpdate { state: "95".into(), attributes: json!({}) },
            )
            .await
            .unwrap();
        let state = |id: &str| rw.states.get(&EntityId::new(id).unwrap()).unwrap();
        assert_eq!(state(&climate).attributes["temperature"], json!(21.1));
        assert_eq!(state(&climate).attributes["temperature_unit"], "°C");
        assert_eq!(state(&sensor).state, "35.0");
        assert_eq!(state(&sensor).attributes["unit_of_measurement"], "°C");

        // Set to 22 °C: the thermostat hears 72 °F (71.6 on its whole degrees).
        let call = |t: f64| CoreCall {
            domain: "climate".into(),
            service: "set_temperature".into(),
            data: json!({"temperature": t}).as_object().unwrap().clone(),
            context: Context::new(),
            return_response: false,
            entity_ids: Some(vec![EntityId::new(&climate).unwrap()]),
        };
        bridge.deliver("thermo", call(22.0)).await.unwrap();
        assert_eq!(calls.0.lock().last().unwrap().data, json!({"temperature": 72}));

        // The owner switches to °F: everything is shown again, as the thermostat said it.
        rw.config.write().unit_system = "us_customary".into();
        rw.bus.fire("core_config_updated", json!({}), Context::new());
        for _ in 0..100 {
            if state(&climate).attributes["temperature_unit"] == "°F" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(state(&climate).attributes["temperature"], json!(70));
        assert_eq!(state(&sensor).state, "95");
        bridge.deliver("thermo", call(73.0)).await.unwrap();
        assert_eq!(calls.0.lock().last().unwrap().data, json!({"temperature": 73.0}));

        // Stopped: unavailable, and a later change of units doesn't bring the old reading back.
        bridge.plugin_stopped("thermo", StopReason::Requested).await;
        bridge.reconvert_units();
        assert_eq!(state(&sensor).state, "unavailable");
        assert_eq!(state(&sensor).attributes["unit_of_measurement"], "°F");
    }
}
