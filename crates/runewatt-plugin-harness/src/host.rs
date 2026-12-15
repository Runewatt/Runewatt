//! Host side of `runewatt:plugin@0.2.0` + `runewatt:lan@0.1.0` + `runewatt:udp@0.1.0` +
//! `runewatt:ble@0.1.0` + `runewatt:serial@0.1.0` +
//! `runewatt:locale@0.1.0` + `runewatt:backup@0.1.0` for the harness.
//!
//! The plugin interfaces mirror the production host's rules (grants from
//! `runewatt_plugin_host::Grants`, the same entity naming, quotas from
//! `HostPolicy::default()`), but run synchronously on a virtual clock and record
//! everything for assertions. Every `runewatt:lan` call goes through the same
//! [`runewatt_lan::LanSession`] the production host uses, so the LAN safety rules
//! tested here are the shipped ones.

use crate::bindings::runewatt::backup::transfer as bk;
use crate::bindings::runewatt::ble::{ble as bt, types as bty};
use crate::bindings::runewatt::lan::{
    advertise, discovery, http_local, keystore, listener, tcp, tls, types as lt, wake,
};
use crate::bindings::runewatt::locale::locale as loc;
use crate::bindings::runewatt::plugin::types::{
    Context, EntityDescription, EntityState, EntityUpdate, Error as HostError, HostInfo, HttpRequest, HttpResponse,
    LogLevel, OutgoingCall, ServiceDescription, StateUpdate, Subscription,
};
use crate::bindings::runewatt::plugin::{
    config, entities, events, host as host_api, http, log, services, storage, timers, types,
};
use crate::bindings::runewatt::serial::{serial as sr, types as sty};
use crate::bindings::runewatt::udp0_1_0::{types as ut, udp};
use crate::bindings::runewatt::udp0_2_0::{discovery as ud, types as udt};
use runewatt_lan::{Clock, LanError, LanSession, PinCheck};
use runewatt_pkg::Manifest;
use runewatt_pkg::i18n;
use runewatt_plugin_host::bridge::LocaleInfo;
use runewatt_plugin_host::{BridgeError, Grants, HostPolicy};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use wasmtime::component::{Resource, ResourceTable};
use wasmtime::{StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

pub const MAX_LOGS: usize = 5_000;
/// 2026-01-01T00:00:00Z: deterministic start of the virtual clock.
pub const EPOCH_MS: u64 = 1_767_225_600_000;

/// Guest handle for a `runewatt:lan/tcp.connection` (a session connection id).
pub struct Conn(pub u32);
/// Guest handle for a `runewatt:lan/listener.server` (a session listener id).
pub struct Listener(pub u32);
/// Guest handle for a `runewatt:udp/udp.socket` (a session socket id).
pub struct UdpSock(pub u32);
pub struct UdpReceiver(pub u32);
/// Guest handle for a `runewatt:ble/ble.peripheral` (a session connection id).
pub struct BlePeripheral(pub u32);
/// Guest handle for a `runewatt:serial/serial.port` (a session port id).
pub struct SerialPort(pub u32);

#[derive(Debug, Clone)]
pub struct EntityRecord {
    pub entity_id: String,
    pub domain: String,
    pub unique_id: String,
    pub name: Option<String>,
    pub device_class: Option<String>,
    pub unit: Option<String>,
    pub supported_features: u32,
    pub device: Option<String>,
    pub device_identifiers: Vec<String>,
    pub device_connections: Vec<(String, String)>,
    pub device_model_id: Option<String>,
    pub state: String,
    pub attributes: Value,
    pub last_changed_ms: u64,
    pub last_updated_ms: u64,
}

/// The backup part being moved during one `runewatt_backup` step ([`crate::Harness::backup_put`]).
#[derive(Debug, Clone)]
pub struct BackupTransfer {
    pub id: String,
    /// Putting (the plugin reads `data`) or bringing back (it writes to `data`).
    pub put: bool,
    pub data: Vec<u8>,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Timer {
    pub due_ms: u64,
    pub period_ms: Option<u64>,
    /// Scheduling order, to break ties between timers due at the same moment.
    pub seq: u64,
}

#[derive(Debug, Clone)]
pub struct HttpExchange {
    pub method: String,
    pub url: String,
    pub lan: bool,
    pub request_body: String,
    pub status: Option<u16>,
    pub response_body: String,
}

/// One `runewatt:media-relay` publish: what the plugin asked for and the address it got.
#[derive(Debug, Clone)]
pub struct RelayPublish {
    pub address: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub local: bool,
    pub ttl_s: u32,
    pub suffix: String,
}

#[derive(Debug, Clone)]
pub struct OutboundCall {
    pub domain: String,
    pub service: String,
    pub targets: Vec<String>,
    pub data: Value,
}

pub struct HostState {
    wasi: WasiCtx,
    pub(crate) table: ResourceTable,
    pub(crate) limits: StoreLimits,
    pub manifest: Manifest,
    pub grants: Grants,
    pub policy: HostPolicy,
    pub config: Value,
    pub revoked: Vec<String>,
    /// The plugin's runewatt:lan session (also the network backend for `http.fetch`).
    pub lan: LanSession,
    registered_inventory: std::collections::HashSet<String>,
    pub entities: BTreeMap<String, EntityRecord>,
    /// Entities owned by others, visible via get-state with entities:read.
    pub foreign: BTreeMap<String, EntityRecord>,
    pub services: Vec<ServiceDescription>,
    pub fired: Vec<(String, Value)>,
    /// Event type (or glob) -> entity patterns; an empty list means every entity.
    pub subscriptions: BTreeMap<String, Vec<String>>,
    pub storage: BTreeMap<String, Vec<u8>>,
    /// Timers by the name the plugin scheduled them under.
    pub timers: BTreeMap<String, Timer>,
    pub outbound_calls: Vec<OutboundCall>,
    /// Every media relay address the plugin published, oldest first (at most 64 kept, as the
    /// server keeps them), and the addresses it revoked.
    pub relay: Vec<RelayPublish>,
    pub relay_revoked: Vec<String>,
    relay_published: u64,
    pub logs: Vec<(LogLevel, String)>,
    pub http_log: Vec<HttpExchange>,
    pub http_streams: crate::http_stream::FakeStreams,
    /// The fake server behind `runewatt:websocket`; see [`crate::websocket::FakeWebSockets`].
    pub websockets: crate::websocket::FakeWebSockets,
    /// The fake mail server behind `runewatt:smtp`; see [`crate::smtp::FakeSmtp`].
    pub smtp: crate::smtp::FakeSmtp,
    /// What the server's own network scan matched to this plugin's manifest patterns, as
    /// `runewatt:scan` hands it over (the session still checks the grant and the addresses).
    pub scan_matches: Vec<runewatt_lan::ScanMatch>,
    pub echo_logs: bool,
    pub real_clock: bool,
    pub clock_ms: u64,
    /// The plugin's translations (docs/localization.md) and the locale it runs in.
    pub catalog: i18n::Catalog,
    pub locale: LocaleInfo,
    /// The transfer the current `runewatt_backup` step names, if any.
    pub backup: Option<BackupTransfer>,
    next_id: u64,
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}

/// Wildcard match as in the manifest (`*` matches any run of characters).
pub fn glob(pattern: &str, s: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == s,
        Some((head, tail)) => {
            let Some(rest) = s.strip_prefix(head) else { return false };
            if tail.is_empty() {
                return true;
            }
            (0..=rest.len()).filter(|&i| rest.is_char_boundary(i)).any(|i| glob(tail, &rest[i..]))
        }
    }
}

/// RFC 3339 UTC timestamp for `ms` since the epoch.
pub fn rfc3339(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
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
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}+00:00",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60,
        ms % 1000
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

fn lan_err(e: LanError) -> lt::Error {
    match e {
        LanError::Denied(m) => lt::Error::Denied(m),
        LanError::NotFound(m) => lt::Error::NotFound(m),
        LanError::Invalid(m) => lt::Error::Invalid(m),
        LanError::Conflict(m) => lt::Error::Conflict(m),
        LanError::LimitExceeded(m) => lt::Error::LimitExceeded(m),
        LanError::Unavailable(m) => lt::Error::Unavailable(m),
        LanError::Unsupported(m) => lt::Error::Unsupported(m),
        LanError::Internal(m) => lt::Error::Internal(m),
    }
}

/// runewatt:udp has its own copy of the error variant.
fn udp_err(e: lt::Error) -> ut::Error {
    match e {
        lt::Error::Denied(m) => ut::Error::Denied(m),
        lt::Error::NotFound(m) => ut::Error::NotFound(m),
        lt::Error::Invalid(m) => ut::Error::Invalid(m),
        lt::Error::Conflict(m) => ut::Error::Conflict(m),
        lt::Error::LimitExceeded(m) => ut::Error::LimitExceeded(m),
        lt::Error::Unavailable(m) => ut::Error::Unavailable(m),
        lt::Error::Timeout(m) => ut::Error::Timeout(m),
        lt::Error::Unsupported(m) => ut::Error::Unsupported(m),
        lt::Error::Internal(m) => ut::Error::Internal(m),
    }
}

/// `http.fetch` shares the LAN network backend; its errors use the core error type.
fn core_err(e: LanError) -> HostError {
    match e {
        LanError::Denied(m) => HostError::Denied(m),
        LanError::NotFound(m) => HostError::NotFound(m),
        LanError::Invalid(m) => HostError::Invalid(m),
        LanError::Conflict(m) => HostError::Conflict(m),
        LanError::LimitExceeded(m) => HostError::LimitExceeded(m),
        LanError::Unavailable(m) => HostError::Unavailable(m),
        LanError::Unsupported(m) => HostError::Invalid(m),
        LanError::Internal(m) => HostError::Internal(m),
    }
}

fn bridge_err(e: BridgeError) -> HostError {
    match e {
        BridgeError::Denied(m) => HostError::Denied(m),
        BridgeError::NotFound(m) => HostError::NotFound(m),
        BridgeError::Invalid(m) => HostError::Invalid(m),
        BridgeError::Conflict(m) => HostError::Conflict(m),
        BridgeError::LimitExceeded(m) => HostError::LimitExceeded(m),
        BridgeError::Unavailable(m) => HostError::Unavailable(m),
        BridgeError::Timeout(m) => HostError::Timeout(m),
        other => HostError::Internal(other.to_string()),
    }
}

fn level(l: runewatt_lan::LogLevel) -> LogLevel {
    match l {
        runewatt_lan::LogLevel::Debug => LogLevel::Debug,
        runewatt_lan::LogLevel::Info => LogLevel::Info,
        runewatt_lan::LogLevel::Warn => LogLevel::Warn,
        runewatt_lan::LogLevel::Error => LogLevel::Error,
    }
}

fn lan_req(r: &lt::HttpRequest) -> runewatt_lan::HttpRequest {
    runewatt_lan::HttpRequest {
        method: r.method.clone(),
        url: r.url.clone(),
        headers: r.headers.clone(),
        body: r.body.clone(),
        timeout_ms: r.timeout_ms,
    }
}

fn tls_from(o: tls::TlsOptions) -> runewatt_lan::TlsOptions {
    runewatt_lan::TlsOptions {
        trust: match o.trust {
            tls::Trust::PublicRoots => runewatt_lan::Trust::PublicRoots,
            tls::Trust::CaPem(p) => runewatt_lan::Trust::CaPem(p),
            tls::Trust::CertSha256(f) => runewatt_lan::Trust::CertSha256(f),
            tls::Trust::TrustOnFirstUse => runewatt_lan::Trust::TrustOnFirstUse,
        },
        server_name: o.server_name,
        verify_hostname: o.verify_hostname,
        client_identity: o.client_identity,
    }
}

fn table_err(e: wasmtime::component::ResourceTableError) -> lt::Error {
    lt::Error::Invalid(format!("resource table: {e}"))
}

impl HostState {
    pub fn new(manifest: Manifest, grants: Grants, config: Value, lan: LanSession, revoked: Vec<String>) -> Self {
        // No preopens, env, args or sockets: the production host's empty WASI context.
        let wasi = WasiCtx::builder().allow_tcp(false).allow_udp(false).allow_ip_name_lookup(false).build();
        let limits =
            StoreLimitsBuilder::new().memory_size(grants.memory_bytes.max(1 << 20)).instances(8).tables(64).build();
        Self {
            wasi,
            table: ResourceTable::new(),
            limits,
            manifest,
            grants,
            policy: HostPolicy::default(),
            config,
            revoked,
            lan,
            registered_inventory: Default::default(),
            entities: BTreeMap::new(),
            foreign: BTreeMap::new(),
            services: vec![],
            fired: vec![],
            subscriptions: BTreeMap::new(),
            storage: BTreeMap::new(),
            timers: BTreeMap::new(),
            outbound_calls: vec![],
            relay: vec![],
            relay_revoked: vec![],
            relay_published: 0,
            logs: vec![],
            http_log: vec![],
            echo_logs: false,
            real_clock: false,
            clock_ms: EPOCH_MS,
            catalog: i18n::Catalog::default(),
            locale: LocaleInfo::default(),
            backup: None,
            next_id: 1,
            http_streams: Default::default(),
            websockets: Default::default(),
            smtp: Default::default(),
            scan_matches: Vec::new(),
        }
    }

    pub fn now(&self) -> u64 {
        if self.real_clock {
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
        } else {
            self.clock_ms
        }
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn json(&self, text: &str, what: &str) -> Result<Value, HostError> {
        let max = self.policy.max_json_bytes;
        if text.len() > max {
            return Err(HostError::LimitExceeded(format!("{what} exceeds {max} bytes")));
        }
        serde_json::from_str(text).map_err(|e| HostError::Invalid(format!("{what} is not valid JSON: {e}")))
    }

    pub(crate) fn push_log(&mut self, level: LogLevel, msg: String) {
        if self.echo_logs {
            eprintln!("[{level:?}] {msg}");
        }
        if self.logs.len() < MAX_LOGS {
            self.logs.push((level, msg));
        }
    }

    fn record_http(&mut self, req: &runewatt_lan::HttpRequest, lan: bool, res: Result<(u16, &[u8]), String>) {
        let body = |b: &[u8]| String::from_utf8_lossy(&b[..b.len().min(4096)]).into_owned();
        self.http_log.push(HttpExchange {
            method: req.method.clone(),
            url: req.url.clone(),
            lan,
            request_body: req.body.as_deref().map(body).unwrap_or_default(),
            status: res.as_ref().ok().map(|r| r.0),
            response_body: match res {
                Ok((_, b)) => body(b),
                Err(e) => e,
            },
        });
    }

    /// Does a subscription cover this event? Mirrors the production filter: the type
    /// matches (glob), and a non-empty entity filter matches `data.entity_id`.
    pub fn subscribed(&self, event_type: &str, data: &Value) -> bool {
        self.subscriptions.iter().any(|(g, ids)| {
            glob(g, event_type)
                && (ids.is_empty()
                    || data.get("entity_id").and_then(Value::as_str).is_some_and(|e| ids.iter().any(|p| glob(p, e))))
        })
    }

    /// Run one runewatt:lan operation: sync the session clock, forward its audit
    /// log lines (tagged with the plugin id) and convert errors.
    pub fn lan<R>(&mut self, f: impl FnOnce(&mut LanSession) -> Result<R, LanError>) -> Result<R, lt::Error> {
        let clock = if self.real_clock { Clock::Real } else { Clock::Manual(self.clock_ms) };
        self.lan.set_clock(clock);
        let r = f(&mut self.lan);
        self.drain_lan_logs();
        r.map_err(lan_err)
    }

    pub(crate) fn drain_lan_logs(&mut self) {
        for (l, m) in self.lan.take_logs() {
            let tagged = format!("{}: {m}", self.manifest.id);
            self.push_log(level(l), tagged);
        }
    }

    /// A listener has a waiting connection, or a connection has unread data.
    pub fn lan_ready(&mut self) -> bool {
        self.lan.ready()
    }

    fn to_state(e: &EntityRecord) -> EntityState {
        EntityState {
            entity_id: e.entity_id.clone(),
            state: e.state.clone(),
            attributes: e.attributes.to_string(),
            last_changed: rfc3339(e.last_changed_ms),
            last_updated: rfc3339(e.last_updated_ms),
            context: Context { id: format!("ctx-{}", e.last_updated_ms), parent_id: None, user_id: None },
        }
    }

    fn attributes(&self, text: &str) -> Result<Value, HostError> {
        let max = self.policy.max_attributes_bytes;
        if text.len() > max {
            return Err(HostError::LimitExceeded(format!("attributes exceed {max} bytes")));
        }
        let v = self.json(text, "attributes")?;
        if !v.is_object() {
            return Err(HostError::Invalid("attributes must be a JSON object".into()));
        }
        Ok(v)
    }
}

impl types::Host for HostState {}

impl host_api::Host for HostState {
    fn info(&mut self) -> HostInfo {
        HostInfo {
            api_version: "0.2.0".into(),
            host_version: concat!("harness-", env!("CARGO_PKG_VERSION")).into(),
            features: runewatt_plugin_host::API_FEATURES.iter().map(ToString::to_string).collect(),
        }
    }
    fn capabilities(&mut self) -> Vec<String> {
        self.grants.capabilities.iter().map(ToString::to_string).collect()
    }
}

impl crate::bindings::runewatt::scan::matches::Host for HostState {
    fn hosts(&mut self) -> Result<Vec<crate::bindings::runewatt::scan::matches::MatchedHost>, String> {
        let found = self.lan.scan_matches(self.scan_matches.clone()).map_err(|e| e.to_string())?;
        Ok(found
            .into_iter()
            .map(|m| crate::bindings::runewatt::scan::matches::MatchedHost {
                address: m.address,
                name: m.name,
                hostname: m.hostname,
                maker: m.maker,
                model: m.model,
                via: m.via,
            })
            .collect())
    }
}

impl crate::bindings::runewatt::media_relay::media_relay::Host for HostState {
    fn publish(
        &mut self,
        source: crate::bindings::runewatt::media_relay::media_relay::Source,
        ttl_s: u32,
        suffix: String,
    ) -> Result<String, String> {
        let checked = runewatt_plugin_host::bridge::MediaSource {
            url: source.url.clone(),
            headers: source.headers.clone(),
            local: source.local,
        };
        let url = runewatt_plugin_host::check_media_source(&checked, ttl_s, &suffix).map_err(|e| e.to_string())?;
        let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_owned();
        if source.local {
            let port = url.port_or_known_default().unwrap_or(80);
            self.lan.check_lan_target("http", &host, port).map_err(|e| e.to_string())?;
        } else if !self.grants.has_network() || !self.grants.host_allowed_with_config(&host, &self.config) {
            return Err(format!("host {host} is not in this plugin's network allowlist"));
        } else if url.scheme() == "http" && !self.grants.allow_insecure_http {
            return Err("scheme http:// not allowed (https only unless allow_insecure_http)".into());
        }
        self.relay_published += 1;
        let address = format!("http://runewatt.test:9288/api/media_relay/{:032x}.{suffix}", self.relay_published);
        if self.relay.len() >= 64 {
            self.relay.remove(0);
        }
        let (url, headers, local) = (source.url, source.headers, source.local);
        self.relay.push(RelayPublish { address: address.clone(), url, headers, local, ttl_s, suffix });
        Ok(address)
    }

    fn revoke(&mut self, url: String) {
        self.relay_revoked.push(url);
    }
}

impl crate::bindings::runewatt::inventory::inventory::Host for HostState {
    fn reconcile(&mut self, keep: Vec<String>) -> Result<(), String> {
        if keep.len() > 4096 {
            return Err("inventory exceeds 4096 entries".into());
        }
        let mut ids = std::collections::HashSet::new();
        for id in keep {
            if !self.registered_inventory.contains(&id) || !self.entities.contains_key(&id) {
                return Err("inventory must contain only entities registered by this instance".into());
            }
            if !ids.insert(id) {
                return Err("inventory contains duplicate entities".into());
            }
        }
        self.entities.retain(|id, _| ids.contains(id));
        self.registered_inventory.retain(|id| ids.contains(id));
        Ok(())
    }
}

impl entities::Host for HostState {
    fn register(&mut self, d: EntityDescription, initial: StateUpdate) -> Result<String, HostError> {
        if !self.grants.may_create_entity(&d.domain) {
            return Err(HostError::Denied(format!(
                "entity domain {} is not declared in the manifest's entity_domains",
                d.domain
            )));
        }
        if initial.state.chars().count() > 255 {
            return Err(HostError::Invalid("state is longer than 255 characters".into()));
        }
        let attrs = self.attributes(&initial.attributes)?;
        if let Some(x) = &d.extra
            && !self.json(x, "extra")?.is_object()
        {
            return Err(HostError::Invalid("extra must be a JSON object".into()));
        }
        let now = self.now();
        // Same naming as the production bridge: friendly name (device name + entity
        // name suffix) slugged, falling back to the unique id; collisions get `_2`, `_3`.
        // Names in the server language, as the bridge does: an explicit name (which may be
        // an `@common.` reference), else the translation of `translation_key`.
        let lang = self.locale.language.clone();
        let translation_key = d
            .extra
            .as_deref()
            .and_then(|x| serde_json::from_str::<Value>(x).ok())
            .and_then(|x| x.get("translation_key").and_then(Value::as_str).map(str::to_string));
        let entity_name = match (&d.name, translation_key) {
            (Some(n), _) => Some(i18n::text(n, &lang)),
            (None, Some(tk)) => self.catalog.text(&lang, &["entity", &d.domain, &tk, "name"], None, &[]),
            (None, None) => None,
        };
        let device_name = d.device.as_ref().map(|dev| i18n::text(&dev.name, &lang));
        let friendly = match (&device_name, &entity_name) {
            (Some(dev), Some(n)) => Some(format!("{dev} {n}")),
            (Some(dev), None) => Some(dev.clone()),
            (None, n) => n.clone(),
        };
        // Idempotent per (domain, unique-id): re-attach after a restart. The entity id
        // stays; the description is replaced (0.2: re-registering updates metadata).
        if let Some(e) = self.entities.values_mut().find(|e| e.unique_id == d.unique_id && e.domain == d.domain) {
            if e.state != initial.state {
                e.last_changed_ms = now;
            }
            e.name = friendly;
            e.device_class = d.device_class;
            e.unit = d.unit_of_measurement;
            e.supported_features = d.supported_features;
            e.device_identifiers = d.device.as_ref().map(|d| d.identifiers.clone()).unwrap_or_default();
            e.device_connections = d.device.as_ref().map(|d| d.connections.clone()).unwrap_or_default();
            e.device_model_id = d.device.as_ref().and_then(|d| d.model_id.clone());
            e.device = d.device.map(|x| x.name);
            e.state = initial.state;
            e.attributes = attrs;
            e.last_updated_ms = now;
            self.registered_inventory.insert(e.entity_id.clone());
            return Ok(e.entity_id.clone());
        }
        if self.entities.len() >= self.policy.max_entities {
            return Err(HostError::LimitExceeded("entity cap reached".into()));
        }
        let base = friendly.as_deref().map(slug).filter(|s| !s.is_empty()).unwrap_or_else(|| slug(&d.unique_id));
        let base = if base.is_empty() { "entity".to_string() } else { base };
        let mut entity_id = format!("{}.{base}", d.domain);
        let mut n = 2;
        while self.entities.contains_key(&entity_id) || self.foreign.contains_key(&entity_id) {
            entity_id = format!("{}.{base}_{n}", d.domain);
            n += 1;
        }
        self.entities.insert(
            entity_id.clone(),
            EntityRecord {
                entity_id: entity_id.clone(),
                domain: d.domain,
                unique_id: d.unique_id,
                name: friendly,
                device_class: d.device_class,
                unit: d.unit_of_measurement,
                supported_features: d.supported_features,
                device_identifiers: d.device.as_ref().map(|d| d.identifiers.clone()).unwrap_or_default(),
                device_connections: d.device.as_ref().map(|d| d.connections.clone()).unwrap_or_default(),
                device_model_id: d.device.as_ref().and_then(|d| d.model_id.clone()),
                device: d.device.map(|x| x.name),
                state: initial.state,
                attributes: attrs,
                last_changed_ms: now,
                last_updated_ms: now,
            },
        );
        self.registered_inventory.insert(entity_id.clone());
        Ok(entity_id)
    }

    fn update(&mut self, entity_id: String, u: StateUpdate) -> Result<(), HostError> {
        if u.state.chars().count() > 255 {
            return Err(HostError::Invalid("state is longer than 255 characters".into()));
        }
        let attrs = self.attributes(&u.attributes)?;
        let now = self.now();
        let Some(e) = self.entities.get_mut(&entity_id) else {
            return Err(if self.foreign.contains_key(&entity_id) {
                HostError::Denied(format!("{entity_id} is owned by another integration; call a service instead"))
            } else {
                HostError::NotFound(entity_id)
            });
        };
        if e.state != u.state {
            e.last_changed_ms = now;
        }
        e.state = u.state;
        e.attributes = attrs;
        e.last_updated_ms = now;
        Ok(())
    }

    fn update_many(&mut self, updates: Vec<EntityUpdate>) -> Vec<Result<(), HostError>> {
        let max = runewatt_plugin_host::MAX_UPDATE_BATCH;
        updates
            .into_iter()
            .enumerate()
            .map(|(i, u)| {
                if i >= max {
                    return Err(HostError::LimitExceeded(format!("at most {max} updates per call")));
                }
                entities::Host::update(self, u.entity_id, u.update)
            })
            .collect()
    }

    fn remove(&mut self, entity_id: String) -> Result<(), HostError> {
        self.entities.remove(&entity_id).map(|_| ()).ok_or(HostError::NotFound(entity_id))
    }

    fn get_state(&mut self, entity_id: String) -> Result<Option<EntityState>, HostError> {
        if let Some(e) = self.entities.get(&entity_id) {
            return Ok(Some(Self::to_state(e)));
        }
        if !self.grants.can_read(&entity_id) {
            return Err(HostError::Denied(format!("entities:read:{entity_id}")));
        }
        Ok(self.foreign.get(&entity_id).map(Self::to_state))
    }
}

impl events::Host for HostState {
    fn fire(&mut self, event_type: String, data: String) -> Result<(), HostError> {
        if !self.grants.can_fire(&event_type) {
            return Err(HostError::Denied(format!("events:fire:{event_type}")));
        }
        let v = self.json(&data, "event data")?;
        self.fired.push((event_type, v));
        Ok(())
    }
    fn subscribe(&mut self, sub: Subscription) -> Result<(), HostError> {
        runewatt_plugin_host::check_subscription(&self.grants, &sub.event_type, &sub.entity_ids).map_err(bridge_err)?;
        if !self.subscriptions.contains_key(&sub.event_type)
            && self.subscriptions.len() >= self.policy.max_subscriptions
        {
            return Err(HostError::LimitExceeded("subscription cap reached".into()));
        }
        // Subscribing again to the same type replaces its filter.
        self.subscriptions.insert(sub.event_type, sub.entity_ids);
        Ok(())
    }
    fn unsubscribe(&mut self, event_type: String) -> Result<(), HostError> {
        self.subscriptions.remove(&event_type);
        Ok(())
    }
}

impl services::Host for HostState {
    fn register(&mut self, d: ServiceDescription) -> Result<(), HostError> {
        if !self.grants.owns_domain(&d.domain) {
            return Err(HostError::Denied(format!("domain {} is not declared in the manifest", d.domain)));
        }
        if let Some(s) = &d.fields_schema {
            self.json(s, "fields_schema")?;
        }
        self.services.retain(|s| !(s.domain == d.domain && s.service == d.service));
        self.services.push(d);
        Ok(())
    }
    fn call(&mut self, call: OutgoingCall) -> Result<Option<String>, HostError> {
        if self.grants.owns_domain(&call.domain) {
            return Err(HostError::Denied("a plugin may not call its own services (would deadlock)".into()));
        }
        if !self.grants.can_call(&call.domain, &call.service) {
            return Err(HostError::Denied(format!("services:call:{}.{}", call.domain, call.service)));
        }
        let data = self.json(&call.data, "service data")?;
        self.outbound_calls.push(OutboundCall {
            domain: call.domain,
            service: call.service,
            targets: call.target_entity_ids,
            data,
        });
        Ok(None)
    }
}

impl storage::Host for HostState {
    fn get(&mut self, key: String) -> Result<Option<Vec<u8>>, HostError> {
        Ok(self.storage.get(&key).cloned())
    }
    fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), HostError> {
        if key.is_empty() || key.len() > 256 || key.starts_with("__runewatt") {
            return Err(HostError::Invalid(format!("storage key {key:?} is not allowed")));
        }
        if value.len() > self.policy.max_storage_value {
            return Err(HostError::LimitExceeded("storage value too large".into()));
        }
        let used: u64 = self.storage.iter().filter(|(k, _)| **k != key).map(|(k, v)| (k.len() + v.len()) as u64).sum();
        if used + (key.len() + value.len()) as u64 > self.grants.storage_bytes {
            return Err(HostError::LimitExceeded("storage quota".into()));
        }
        self.storage.insert(key, value);
        Ok(())
    }
    fn delete(&mut self, key: String) -> Result<(), HostError> {
        self.storage.remove(&key);
        Ok(())
    }
    fn list_keys(&mut self, prefix: String) -> Result<Vec<String>, HostError> {
        Ok(self.storage.keys().filter(|k| k.starts_with(&prefix)).cloned().collect())
    }
}

impl timers::Host for HostState {
    fn now_ms(&mut self) -> u64 {
        self.now()
    }
    fn schedule(&mut self, key: String, delay_ms: u64, repeat_ms: Option<u64>) -> Result<(), HostError> {
        let max_key = runewatt_plugin_host::MAX_TIMER_KEY;
        if key.is_empty() || key.len() > max_key || key.chars().any(char::is_control) {
            return Err(HostError::Invalid(format!("timer key must be 1-{max_key} printable characters")));
        }
        let min = self.policy.min_timer_period.as_millis() as u64;
        if let Some(p) = repeat_ms
            && p < min
        {
            return Err(HostError::Invalid(format!("interval must be at least {min} ms")));
        }
        // Scheduling an existing name replaces it, so it does not count against the cap.
        if !self.timers.contains_key(&key) && self.timers.len() >= self.policy.max_timers {
            return Err(HostError::LimitExceeded("timer cap".into()));
        }
        let seq = self.id();
        let due_ms = self.now().saturating_add(delay_ms.max(1));
        self.timers.insert(key, Timer { due_ms, period_ms: repeat_ms, seq });
        Ok(())
    }
    fn cancel(&mut self, key: String) {
        self.timers.remove(&key);
    }
}

impl http::Host for HostState {
    fn fetch(&mut self, req: HttpRequest) -> Result<HttpResponse, HostError> {
        let r = runewatt_lan::HttpRequest {
            method: req.method.clone(),
            url: req.url.clone(),
            headers: req.headers.clone(),
            body: req.body.clone(),
            timeout_ms: req.timeout_ms,
        };
        let res = (|| {
            if !self.grants.has_network() {
                return Err(HostError::Denied("network:http".into()));
            }
            let (scheme, host) =
                runewatt_lan::url_host(&req.url).ok_or_else(|| HostError::Invalid(format!("bad url {}", req.url)))?;
            match scheme.as_str() {
                "https" => {}
                "http" if self.grants.allow_insecure_http => {}
                _ => {
                    return Err(HostError::Denied(
                        "http.fetch is HTTPS-only; use runewatt:lan http-local for LAN devices".into(),
                    ));
                }
            }
            if !self.grants.host_allowed_with_config(&host, &self.config) {
                return Err(HostError::Denied(format!("host {host} is not in network.allow")));
            }
            let (resp, _) = self.lan.net.fetch(&r, None, None, &PinCheck::None).map_err(core_err)?;
            Ok(HttpResponse { status: resp.status, headers: resp.headers, body: resp.body })
        })();
        self.record_http(&r, false, res.as_ref().map(|r| (r.status, &r.body[..])).map_err(|e| format!("{e:?}")));
        res
    }
}

impl config::Host for HostState {
    fn get(&mut self) -> String {
        self.config.to_string()
    }
}

impl log::Host for HostState {
    fn log(&mut self, level: LogLevel, message: String) {
        let tagged = format!("{}: {}", self.manifest.id, message.chars().take(2000).collect::<String>());
        self.push_log(level, tagged);
    }
}

// ------------------------------------------------------------------ runewatt:lan

impl loc::Host for HostState {
    fn get(&mut self) -> loc::LocaleInfo {
        let l = &self.locale;
        loc::LocaleInfo {
            language: l.language.clone(),
            languages: i18n::language_chain(&l.language),
            unit_system: if l.us_customary { loc::UnitSystem::UsCustomary } else { loc::UnitSystem::Metric },
            time_zone: l.time_zone.clone(),
            currency: l.currency.clone(),
            country: l.country.clone(),
        }
    }
    fn translate(&mut self, key: String, args: Vec<(String, String)>) -> String {
        i18n::translate(&self.catalog, &self.locale.language, &key, &args)
    }
    fn translate_in(&mut self, language: String, key: String, args: Vec<(String, String)>) -> String {
        let lang = i18n::normalize_language(&language).unwrap_or_else(|| self.locale.language.clone());
        i18n::translate(&self.catalog, &lang, &key, &args)
    }
}

// ------------------------------------------------------------------ runewatt:backup

impl HostState {
    /// The transfer `id` names, with the production host's checks: the grant, and only
    /// during the step that named it.
    fn backup_transfer(&mut self, id: &str) -> Result<&mut BackupTransfer, bk::Error> {
        if !self.grants.capabilities.contains(&runewatt_pkg::Capability::BackupsStore) {
            return Err(bk::Error::Denied("keeping backups requires backups:store".into()));
        }
        match &mut self.backup {
            Some(t) if t.id == id => Ok(t),
            _ => Err(bk::Error::NotFound("no such transfer".into())),
        }
    }
}

impl bk::Host for HostState {
    fn read(&mut self, transfer: String, offset: u64, len: u32) -> Result<Vec<u8>, bk::Error> {
        let t = self.backup_transfer(&transfer)?;
        if !t.put {
            return Err(bk::Error::NotFound("this transfer brings a backup back".into()));
        }
        if len as usize > runewatt_plugin_host::bridge::BACKUP_PART_MAX {
            return Err(bk::Error::Invalid("a part is at most 1 MiB".into()));
        }
        if offset > t.size {
            return Err(bk::Error::Invalid(format!("offset {offset} is past the end ({})", t.size)));
        }
        let end = (offset + u64::from(len)).min(t.size);
        Ok(t.data[offset as usize..end as usize].to_vec())
    }

    fn write(&mut self, transfer: String, offset: u64, data: Vec<u8>) -> Result<(), bk::Error> {
        let t = self.backup_transfer(&transfer)?;
        if t.put {
            return Err(bk::Error::NotFound("this transfer puts a backup".into()));
        }
        if data.len() > runewatt_plugin_host::bridge::BACKUP_PART_MAX {
            return Err(bk::Error::Invalid("a part is at most 1 MiB".into()));
        }
        let have = t.data.len() as u64;
        if offset != have {
            return Err(bk::Error::Invalid(format!("parts go in order: the next starts at {have}, not {offset}")));
        }
        if have + data.len() as u64 > t.size {
            return Err(bk::Error::Invalid(format!("that goes past the end ({})", t.size)));
        }
        t.data.extend_from_slice(&data);
        Ok(())
    }
}

impl lt::Host for HostState {}

impl tls::Host for HostState {}

impl keystore::Host for HostState {
    fn generate(&mut self, name: String, algorithm: keystore::KeyAlgorithm) -> Result<String, lt::Error> {
        let alg = match algorithm {
            keystore::KeyAlgorithm::EcdsaP256 => runewatt_lan::KeyAlgorithm::EcdsaP256,
            keystore::KeyAlgorithm::Rsa2048 => runewatt_lan::KeyAlgorithm::Rsa2048,
            keystore::KeyAlgorithm::Ed25519 => runewatt_lan::KeyAlgorithm::Ed25519,
        };
        self.lan(|s| s.key_generate(&name, alg))
    }
    fn import_shared(&mut self, name: String, cert_pem: String, key_pem: String) -> Result<(), lt::Error> {
        self.lan(|s| s.key_import_shared(&name, cert_pem, key_pem))
    }
    fn public_key(&mut self, name: String) -> Result<Vec<u8>, lt::Error> {
        self.lan(|s| s.key_public_key(&name))
    }
    fn sign(&mut self, name: String, message: Vec<u8>) -> Result<Vec<u8>, lt::Error> {
        self.lan(|s| s.key_sign(&name, &message))
    }
    fn certificate_request(&mut self, name: String, common_name: String) -> Result<String, lt::Error> {
        self.lan(|s| s.key_certificate_request(&name, &common_name))
    }
    fn set_certificate(&mut self, name: String, cert_pem: String) -> Result<(), lt::Error> {
        self.lan(|s| s.key_set_certificate(&name, cert_pem))
    }
    fn certificate(&mut self, name: String) -> Result<Option<String>, lt::Error> {
        self.lan(|s| Ok(s.key_certificate(&name)))
    }
    fn delete(&mut self, name: String) -> Result<(), lt::Error> {
        self.lan(|s| {
            s.key_delete(&name);
            Ok(())
        })
    }
}

impl wake::Host for HostState {
    fn send_magic_packet(&mut self, mac: String) -> Result<(), lt::Error> {
        self.lan(|s| s.send_magic_packet(&mac))
    }
}

impl http_local::Host for HostState {
    fn fetch(
        &mut self,
        req: lt::HttpRequest,
        options: http_local::FetchOptions,
    ) -> Result<lt::HttpResponse, lt::Error> {
        let r = lan_req(&req);
        let tls = tls_from(options.tls);
        let res = self.lan(|s| s.http_fetch(&r, &tls)).map(|resp| lt::HttpResponse {
            status: resp.status,
            headers: resp.headers,
            body: resp.body,
        });
        self.record_http(&r, true, res.as_ref().map(|r| (r.status, &r.body[..])).map_err(|e| format!("{e:?}")));
        res
    }
}

impl tcp::Host for HostState {}

impl tcp::HostConnection for HostState {
    fn connect(&mut self, host: String, port: u16, options: tcp::ConnectOptions) -> Result<Resource<Conn>, lt::Error> {
        let tls = options.tls.map(tls_from);
        let timeout = options.connect_timeout_ms;
        let h = self.lan(|s| s.tcp_connect(&host, port, tls.as_ref(), timeout))?;
        self.table.push(Conn(h)).map_err(table_err)
    }
    fn write(&mut self, c: Resource<Conn>, data: Vec<u8>) -> Result<(), lt::Error> {
        let h = self.table.get(&c).map_err(table_err)?.0;
        self.lan(|s| s.tcp_write(h, &data))
    }
    fn read(&mut self, c: Resource<Conn>, max: u32, timeout_ms: u32) -> Result<Vec<u8>, lt::Error> {
        let h = self.table.get(&c).map_err(table_err)?.0;
        self.lan(|s| s.tcp_read(h, max, timeout_ms))
    }
    fn read_until(
        &mut self,
        c: Resource<Conn>,
        delimiter: Vec<u8>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Vec<u8>, lt::Error> {
        let h = self.table.get(&c).map_err(table_err)?.0;
        self.lan(|s| s.tcp_read_until(h, &delimiter, max, timeout_ms))
    }
    fn drop(&mut self, c: Resource<Conn>) -> wasmtime::Result<()> {
        let h = self.table.delete(c)?.0;
        let _ = self.lan(|s| {
            s.tcp_close(h);
            Ok(())
        });
        Ok(())
    }
}

impl ut::Host for HostState {}
impl udt::Host for HostState {}
fn udp_discovery_err(e: lt::Error) -> udt::Error {
    match e {
        lt::Error::Denied(m) => udt::Error::Denied(m),
        lt::Error::NotFound(m) => udt::Error::NotFound(m),
        lt::Error::Invalid(m) => udt::Error::Invalid(m),
        lt::Error::Conflict(m) => udt::Error::Conflict(m),
        lt::Error::LimitExceeded(m) => udt::Error::LimitExceeded(m),
        lt::Error::Unavailable(m) => udt::Error::Unavailable(m),
        lt::Error::Timeout(m) => udt::Error::Timeout(m),
        lt::Error::Unsupported(m) => udt::Error::Unsupported(m),
        lt::Error::Internal(m) => udt::Error::Internal(m),
    }
}
impl ud::Host for HostState {
    fn open_multicast(&mut self, group: String, port: u16) -> Result<Resource<UdpReceiver>, udt::Error> {
        let h = self.lan(|s| s.udp_open_multicast(&group, port)).map_err(udp_discovery_err)?;
        self.table.push(UdpReceiver(h)).map_err(|e| udp_discovery_err(table_err(e)))
    }
    fn local_address(&mut self) -> Result<String, udt::Error> {
        self.lan(LanSession::udp_local_address).map_err(udp_discovery_err)
    }
}
impl ud::HostReceiver for HostState {
    fn receive(
        &mut self,
        u: Resource<UdpReceiver>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Option<ud::Datagram>, udt::Error> {
        let h = self.table.get(&u).map_err(|e| udp_discovery_err(table_err(e)))?.0;
        let got = self.lan(|s| s.udp_receive(h, max, timeout_ms)).map_err(udp_discovery_err)?;
        Ok(got.map(|d| ud::Datagram { address: d.address, port: d.port, data: d.data }))
    }
    fn drop(&mut self, u: Resource<UdpReceiver>) -> wasmtime::Result<()> {
        let h = self.table.delete(u)?.0;
        let _ = self.lan(|s| {
            s.udp_close(h);
            Ok(())
        });
        Ok(())
    }
}

impl udp::Host for HostState {
    fn open(&mut self) -> Result<Resource<UdpSock>, ut::Error> {
        let h = self.lan(LanSession::udp_open).map_err(udp_err)?;
        self.table.push(UdpSock(h)).map_err(|e| ut::Error::Internal(format!("resource table: {e}")))
    }
    fn open_on(&mut self, port: u16) -> Result<Resource<UdpSock>, ut::Error> {
        let h = self.lan(|s| s.udp_open_on(port)).map_err(udp_err)?;
        self.table.push(UdpSock(h)).map_err(|e| ut::Error::Internal(format!("resource table: {e}")))
    }
}

impl udp::HostSocket for HostState {
    fn local_port(&mut self, u: Resource<UdpSock>) -> u16 {
        self.table.get(&u).map(|u| self.lan.udp_local_port(u.0)).unwrap_or(0)
    }
    fn send_to(&mut self, u: Resource<UdpSock>, host: String, port: u16, data: Vec<u8>) -> Result<(), ut::Error> {
        let h = self.table.get(&u).map_err(|e| udp_err(table_err(e)))?.0;
        self.lan(|s| s.udp_send_to(h, &host, port, &data)).map_err(udp_err)
    }
    fn broadcast(&mut self, u: Resource<UdpSock>, port: u16, data: Vec<u8>) -> Result<(), ut::Error> {
        let h = self.table.get(&u).map_err(|e| udp_err(table_err(e)))?.0;
        self.lan(|s| s.udp_broadcast(h, port, &data)).map_err(udp_err)
    }
    fn multicast(&mut self, u: Resource<UdpSock>, group: String, port: u16, data: Vec<u8>) -> Result<(), ut::Error> {
        let h = self.table.get(&u).map_err(|e| udp_err(table_err(e)))?.0;
        self.lan(|s| s.udp_multicast(h, &group, port, &data)).map_err(udp_err)
    }
    fn receive(&mut self, u: Resource<UdpSock>, max: u32, timeout_ms: u32) -> Result<Option<udp::Datagram>, ut::Error> {
        let h = self.table.get(&u).map_err(|e| udp_err(table_err(e)))?.0;
        let got = self.lan(|s| s.udp_receive(h, max, timeout_ms)).map_err(udp_err)?;
        Ok(got.map(|d| udp::Datagram { address: d.address, port: d.port, data: d.data }))
    }
    fn drop(&mut self, u: Resource<UdpSock>) -> wasmtime::Result<()> {
        let h = self.table.delete(u)?.0;
        let _ = self.lan(|s| {
            s.udp_close(h);
            Ok(())
        });
        Ok(())
    }
}

impl bty::Host for HostState {}

/// runewatt:ble has its own copy of the error variant.
fn ble_err(e: lt::Error) -> bty::Error {
    match e {
        lt::Error::Denied(m) => bty::Error::Denied(m),
        lt::Error::NotFound(m) => bty::Error::NotFound(m),
        lt::Error::Invalid(m) => bty::Error::Invalid(m),
        lt::Error::Conflict(m) => bty::Error::Conflict(m),
        lt::Error::LimitExceeded(m) => bty::Error::LimitExceeded(m),
        lt::Error::Unavailable(m) => bty::Error::Unavailable(m),
        lt::Error::Timeout(m) => bty::Error::Timeout(m),
        lt::Error::Unsupported(m) => bty::Error::Unsupported(m),
        lt::Error::Internal(m) => bty::Error::Internal(m),
    }
}

impl bt::Host for HostState {
    fn advertisements(&mut self, max: u32, timeout_ms: u32) -> Result<Vec<bt::Advertisement>, bty::Error> {
        let got = self.lan(|s| s.ble_advertisements(max, timeout_ms)).map_err(ble_err)?;
        Ok(got
            .into_iter()
            .map(|a| bt::Advertisement {
                address: a.address,
                name: a.name,
                rssi: a.rssi,
                manufacturer_data: a
                    .manufacturer_data
                    .into_iter()
                    .map(|(company, data)| bt::ManufacturerData { company, data })
                    .collect(),
                service_data: a.service_data.into_iter().map(|(uuid, data)| bt::ServiceData { uuid, data }).collect(),
                service_uuids: a.service_uuids,
                seen_ms: a.seen_ms,
            })
            .collect())
    }
    fn connect(&mut self, address: String, timeout_ms: u32) -> Result<Resource<BlePeripheral>, bty::Error> {
        let h = self.lan(|s| s.ble_connect(&address, timeout_ms)).map_err(ble_err)?;
        self.table.push(BlePeripheral(h)).map_err(|e| bty::Error::Internal(format!("resource table: {e}")))
    }
}

impl bt::HostPeripheral for HostState {
    fn address(&mut self, p: Resource<BlePeripheral>) -> String {
        self.table.get(&p).map(|p| self.lan.ble_address(p.0)).unwrap_or_default()
    }
    fn connected(&mut self, p: Resource<BlePeripheral>) -> bool {
        self.table.get(&p).map(|p| self.lan.ble_connected(p.0)).unwrap_or(false)
    }
    fn services(&mut self, p: Resource<BlePeripheral>) -> Result<Vec<bt::GattService>, bty::Error> {
        let h = self.table.get(&p).map_err(|e| ble_err(table_err(e)))?.0;
        let got = self.lan(|s| s.ble_services(h)).map_err(ble_err)?;
        Ok(got
            .into_iter()
            .map(|s| bt::GattService {
                uuid: s.uuid,
                characteristics: s
                    .characteristics
                    .into_iter()
                    .map(|c| bt::Characteristic { uuid: c.uuid, properties: c.properties })
                    .collect(),
            })
            .collect())
    }
    fn read(
        &mut self,
        p: Resource<BlePeripheral>,
        service: String,
        characteristic: String,
    ) -> Result<Vec<u8>, bty::Error> {
        let h = self.table.get(&p).map_err(|e| ble_err(table_err(e)))?.0;
        self.lan(|s| s.ble_read(h, &service, &characteristic)).map_err(ble_err)
    }
    fn write(
        &mut self,
        p: Resource<BlePeripheral>,
        service: String,
        characteristic: String,
        data: Vec<u8>,
        with_response: bool,
    ) -> Result<(), bty::Error> {
        let h = self.table.get(&p).map_err(|e| ble_err(table_err(e)))?.0;
        self.lan(|s| s.ble_write(h, &service, &characteristic, &data, with_response)).map_err(ble_err)
    }
    fn subscribe(
        &mut self,
        p: Resource<BlePeripheral>,
        service: String,
        characteristic: String,
    ) -> Result<(), bty::Error> {
        let h = self.table.get(&p).map_err(|e| ble_err(table_err(e)))?.0;
        self.lan(|s| s.ble_subscribe(h, &service, &characteristic)).map_err(ble_err)
    }
    fn notification(
        &mut self,
        p: Resource<BlePeripheral>,
        timeout_ms: u32,
    ) -> Result<Option<bt::Notification>, bty::Error> {
        let h = self.table.get(&p).map_err(|e| ble_err(table_err(e)))?.0;
        let got = self.lan(|s| s.ble_notification(h, timeout_ms)).map_err(ble_err)?;
        Ok(got.map(|n| bt::Notification { service: n.service, characteristic: n.characteristic, data: n.data }))
    }
    fn drop(&mut self, p: Resource<BlePeripheral>) -> wasmtime::Result<()> {
        let h = self.table.delete(p)?.0;
        let _ = self.lan(|s| {
            s.ble_close(h);
            Ok(())
        });
        Ok(())
    }
}

impl sty::Host for HostState {}

/// runewatt:serial has its own copy of the error variant.
fn serial_err(e: lt::Error) -> sty::Error {
    match e {
        lt::Error::Denied(m) => sty::Error::Denied(m),
        lt::Error::NotFound(m) => sty::Error::NotFound(m),
        lt::Error::Invalid(m) => sty::Error::Invalid(m),
        lt::Error::Conflict(m) => sty::Error::Conflict(m),
        lt::Error::LimitExceeded(m) => sty::Error::LimitExceeded(m),
        lt::Error::Unavailable(m) => sty::Error::Unavailable(m),
        lt::Error::Timeout(m) => sty::Error::Timeout(m),
        lt::Error::Unsupported(m) => sty::Error::Unsupported(m),
        lt::Error::Internal(m) => sty::Error::Internal(m),
    }
}

impl sr::Host for HostState {
    fn list_ports(&mut self) -> Result<Vec<sr::PortInfo>, sty::Error> {
        let got = self.lan(LanSession::serial_list_ports).map_err(serial_err)?;
        Ok(got
            .into_iter()
            .map(|p| sr::PortInfo {
                path: p.path,
                vid: p.vid,
                pid: p.pid,
                serial_number: p.serial_number,
                product: p.product,
            })
            .collect())
    }
}

impl sr::HostPort for HostState {
    fn open(&mut self, device: String, settings: sr::Settings) -> Result<Resource<SerialPort>, sty::Error> {
        use runewatt_lan::runewatt_serial as rs;
        let settings = rs::Settings {
            baud: settings.baud,
            data_bits: settings.data_bits,
            parity: match settings.parity {
                sr::Parity::None => rs::Parity::None,
                sr::Parity::Even => rs::Parity::Even,
                sr::Parity::Odd => rs::Parity::Odd,
            },
            stop_bits: settings.stop_bits,
            flow: match settings.flow {
                sr::Flow::None => rs::Flow::None,
                sr::Flow::RtsCts => rs::Flow::RtsCts,
            },
        };
        let h = self.lan(|s| s.serial_open(&device, &settings)).map_err(serial_err)?;
        self.table.push(SerialPort(h)).map_err(|e| sty::Error::Internal(format!("resource table: {e}")))
    }
    fn path(&mut self, p: Resource<SerialPort>) -> String {
        self.table.get(&p).map(|p| self.lan.serial_path(p.0)).unwrap_or_default()
    }
    fn write(&mut self, p: Resource<SerialPort>, data: Vec<u8>) -> Result<(), sty::Error> {
        let h = self.table.get(&p).map_err(|e| serial_err(table_err(e)))?.0;
        self.lan(|s| s.serial_write(h, &data)).map_err(serial_err)
    }
    fn read(&mut self, p: Resource<SerialPort>, max: u32, timeout_ms: u32) -> Result<Vec<u8>, sty::Error> {
        let h = self.table.get(&p).map_err(|e| serial_err(table_err(e)))?.0;
        self.lan(|s| s.serial_read(h, max, timeout_ms)).map_err(serial_err)
    }
    fn set_signals(&mut self, p: Resource<SerialPort>, dtr: bool, rts: bool) -> Result<(), sty::Error> {
        let h = self.table.get(&p).map_err(|e| serial_err(table_err(e)))?.0;
        self.lan(|s| s.serial_set_signals(h, dtr, rts)).map_err(serial_err)
    }
    fn clear_input(&mut self, p: Resource<SerialPort>) -> Result<(), sty::Error> {
        let h = self.table.get(&p).map_err(|e| serial_err(table_err(e)))?.0;
        self.lan(|s| s.serial_clear_input(h)).map_err(serial_err)
    }
    fn drop(&mut self, p: Resource<SerialPort>) -> wasmtime::Result<()> {
        let h = self.table.delete(p)?.0;
        let _ = self.lan(|s| {
            s.serial_close(h);
            Ok(())
        });
        Ok(())
    }
}

impl listener::Host for HostState {}

impl listener::HostServer for HostState {
    fn open(&mut self, name: String) -> Result<Resource<Listener>, lt::Error> {
        let h = self.lan(|s| s.listen_open(&name))?;
        self.table.push(Listener(h)).map_err(table_err)
    }
    fn port(&mut self, l: Resource<Listener>) -> u16 {
        self.table.get(&l).map(|l| self.lan.listen_port(l.0)).unwrap_or(0)
    }
    fn accept(&mut self, l: Resource<Listener>, timeout_ms: u32) -> Result<Option<listener::Inbound>, lt::Error> {
        let h = self.table.get(&l).map_err(table_err)?.0;
        let Some(got) = self.lan(|s| s.listen_accept(h, timeout_ms))? else { return Ok(None) };
        let connection = self.table.push(Conn(got.conn)).map_err(table_err)?;
        Ok(Some(listener::Inbound { connection, peer: got.peer }))
    }
    fn drop(&mut self, l: Resource<Listener>) -> wasmtime::Result<()> {
        let h = self.table.delete(l)?.0;
        let _ = self.lan(|s| {
            s.listen_close(h);
            Ok(())
        });
        Ok(())
    }
}

impl advertise::Host for HostState {
    fn publish_mdns(
        &mut self,
        service_type: String,
        instance_name: String,
        port: u16,
        txt: Vec<(String, String)>,
    ) -> Result<(), lt::Error> {
        self.lan(|s| s.publish_mdns(&service_type, &instance_name, port, txt))
    }
    fn withdraw_mdns(&mut self, service_type: String, instance_name: String) -> Result<(), lt::Error> {
        self.lan(|s| s.withdraw_mdns(&service_type, &instance_name))
    }
}

impl discovery::Host for HostState {
    fn browse_mdns(&mut self, service_type: String, timeout_ms: u32) -> Result<Vec<discovery::MdnsService>, lt::Error> {
        let found = self.lan(|s| s.browse_mdns(&service_type, timeout_ms))?;
        Ok(found
            .into_iter()
            .map(|m| discovery::MdnsService {
                instance_name: m.instance_name,
                service_type: m.service_type,
                hostname: m.hostname,
                addresses: m.addresses,
                port: m.port,
                txt: m.txt,
            })
            .collect())
    }
    fn search_ssdp(
        &mut self,
        search_target: String,
        timeout_ms: u32,
    ) -> Result<Vec<discovery::SsdpResponse>, lt::Error> {
        let found = self.lan(|s| s.search_ssdp(&search_target, timeout_ms))?;
        Ok(found
            .into_iter()
            .map(|r| discovery::SsdpResponse {
                address: r.address,
                location: r.location,
                search_target: r.search_target,
                usn: r.usn,
                server: r.server,
                headers: r.headers,
            })
            .collect())
    }
}
