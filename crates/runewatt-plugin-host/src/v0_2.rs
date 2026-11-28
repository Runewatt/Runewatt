//! Bindings for `runewatt:plugin@0.2.0` (WIT in `wit/v0.2.0`), the current contract.
//!
//! Like every version module, this only converts between generated and bridge types and
//! delegates to [`PluginState`], so all versions enforce the same rules. The experimental
//! async world (`draft_v0_3`) imports the sync interfaces from here unchanged.

use crate::bridge as b;
use crate::runtime::PluginState;
use serde_json::Value;

wasmtime::component::bindgen!({
    path: ["../../wit/v0.2.0"],
    world: "runewatt:plugin/plugin@0.2.0",
    imports: { default: async },
    exports: { default: async },
});

pub(crate) use self::Plugin as World;
pub(crate) use self::PluginPre as Pre;
use self::runewatt::plugin::types as t;

/// The contract version string `host.info` reports.
pub const API_VERSION: &str = "0.2.0";

/// Optional behaviours this host offers 0.2 plugins (`host-info.features`). Names are
/// stable once released; see docs/plugin-api.md.
pub const FEATURES: &[&str] = &[
    // `handlers.on-config-changed` is called before falling back to a restart.
    "config-reload",
    // `entity-description.extra` keys in `bridge::ENTITY_EXTRA_KEYS` are applied.
    "entity-extra",
    // `camera.*` entities are asked `camera.stream_source` (stream and snapshot addresses and
    // the login, checked against the plugin's `lan:*` grants) and the host streams the video.
    "camera-stream",
];

/// Largest `entity-description.extra` object accepted.
const MAX_EXTRA_BYTES: usize = 4096;

impl From<b::BridgeError> for t::Error {
    fn from(e: b::BridgeError) -> Self {
        use t::Error as E;
        match e {
            b::BridgeError::Denied(m) => E::Denied(m),
            b::BridgeError::NotFound(m) => E::NotFound(m),
            b::BridgeError::Invalid(m) => E::Invalid(m),
            b::BridgeError::Conflict(m) => E::Conflict(m),
            b::BridgeError::LimitExceeded(m) => E::LimitExceeded(m),
            b::BridgeError::Unavailable(m) => E::Unavailable(m),
            b::BridgeError::Timeout(m) => E::Timeout(m),
            b::BridgeError::Unsupported(m) => E::Unsupported(m),
            b::BridgeError::Internal(m) => E::Internal(m),
        }
    }
}

/// A plugin handler's error, as the caller sees it.
pub(crate) fn error_from(e: t::Error) -> b::BridgeError {
    use t::Error as E;
    match e {
        E::Denied(m) => b::BridgeError::Denied(m),
        E::NotFound(m) => b::BridgeError::NotFound(m),
        E::Invalid(m) => b::BridgeError::Invalid(m),
        E::Conflict(m) => b::BridgeError::Conflict(m),
        E::LimitExceeded(m) => b::BridgeError::LimitExceeded(m),
        E::Unavailable(m) => b::BridgeError::Unavailable(m),
        E::Timeout(m) => b::BridgeError::Timeout(m),
        E::Unsupported(m) => b::BridgeError::Unsupported(m),
        E::Internal(m) => b::BridgeError::Internal(m),
    }
}

pub(crate) fn ctx_to(c: b::Context) -> t::Context {
    t::Context { id: c.id, parent_id: c.parent_id, user_id: c.user_id }
}

pub(crate) fn event_to(e: b::Event) -> t::Event {
    t::Event {
        event_type: e.event_type,
        data: e.data.to_string(),
        origin: if e.origin.eq_ignore_ascii_case("remote") { t::EventOrigin::Remote } else { t::EventOrigin::Local },
        time_fired: e.time_fired,
        context: ctx_to(e.context),
    }
}

pub(crate) fn call_to(c: b::ServiceCall) -> t::ServiceCall {
    t::ServiceCall {
        domain: c.domain,
        service: c.service,
        data: c.data.to_string(),
        target_entity_ids: c.target_entity_ids,
        return_response: c.return_response,
        context: ctx_to(c.context.unwrap_or_default()),
    }
}

/// `entity-description.extra`: a small JSON object, reduced to the keys the host applies.
fn extra_from(state: &mut PluginState, extra: Option<String>) -> Result<serde_json::Map<String, Value>, t::Error> {
    let Some(text) = extra else { return Ok(Default::default()) };
    if text.len() > MAX_EXTRA_BYTES {
        return Err(t::Error::Invalid(format!("extra is larger than {MAX_EXTRA_BYTES} bytes")));
    }
    let Value::Object(mut map) = serde_json::from_str(&text).map_err(|e| t::Error::Invalid(format!("extra: {e}")))?
    else {
        return Err(t::Error::Invalid("extra must be a JSON object".into()));
    };
    let unknown: Vec<String> = map.keys().filter(|k| !b::ENTITY_EXTRA_KEYS.contains(&k.as_str())).cloned().collect();
    if !unknown.is_empty() {
        state.note_once(format!("entity extra: this host ignores {}", unknown.join(", ")));
        map.retain(|k, _| b::ENTITY_EXTRA_KEYS.contains(&k.as_str()));
    }
    Ok(map)
}

fn desc_from(state: &mut PluginState, d: t::EntityDescription) -> Result<b::EntityDescription, t::Error> {
    let extra = extra_from(state, d.extra)?;
    Ok(b::EntityDescription {
        domain: d.domain,
        unique_id: d.unique_id,
        name: d.name,
        device_class: d.device_class,
        icon: d.icon,
        unit_of_measurement: d.unit_of_measurement,
        state_class: d.state_class,
        supported_features: d.supported_features,
        entity_category: d.entity_category,
        device: d.device.map(|v| b::DeviceInfo {
            identifiers: v.identifiers,
            name: v.name,
            manufacturer: v.manufacturer,
            model: v.model,
            sw_version: v.sw_version,
            hw_version: v.hw_version,
            suggested_area: v.suggested_area,
            connections: v.connections,
            model_id: v.model_id,
            serial_number: v.serial_number,
            via_device: v.via_device,
        }),
        enabled_by_default: d.enabled_by_default,
        extra,
    })
}

pub(crate) fn service_desc_from(d: t::ServiceDescription) -> Result<b::ServiceDescription, t::Error> {
    let fields_schema = match d.fields_schema {
        Some(s) => Some(serde_json::from_str(&s).map_err(|e| t::Error::Invalid(format!("fields-schema: {e}")))?),
        None => None,
    };
    let response = match d.response {
        t::ResponseMode::None => b::ResponseMode::None,
        t::ResponseMode::Optional => b::ResponseMode::Optional,
        t::ResponseMode::Only => b::ResponseMode::Only,
    };
    Ok(b::ServiceDescription {
        domain: d.domain,
        service: d.service,
        name: d.name,
        description: d.description,
        fields_schema,
        response,
    })
}

pub(crate) fn outgoing_from(c: t::OutgoingCall) -> (b::ServiceCall, String) {
    let call = b::ServiceCall {
        domain: c.domain,
        service: c.service,
        data: Value::Null,
        target_entity_ids: c.target_entity_ids,
        return_response: c.return_response,
        context: None,
    };
    (call, c.data)
}

pub(crate) fn http_resp_to(r: b::HttpResponse) -> t::HttpResponse {
    t::HttpResponse { status: r.status, headers: r.headers, body: r.body }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl t::Host for PluginState {}

impl runewatt::plugin::host::Host for PluginState {
    async fn info(&mut self) -> t::HostInfo {
        t::HostInfo {
            api_version: self.api_version.into(),
            host_version: env!("CARGO_PKG_VERSION").into(),
            features: FEATURES.iter().map(ToString::to_string).collect(),
        }
    }
    async fn capabilities(&mut self) -> Vec<String> {
        self.granted_capabilities()
    }
}

impl runewatt::plugin::entities::Host for PluginState {
    async fn register(&mut self, d: t::EntityDescription, initial: t::StateUpdate) -> Result<String, t::Error> {
        let desc = desc_from(self, d)?;
        Ok(self.entity_register(desc, initial.state, initial.attributes).await?)
    }
    async fn update(&mut self, entity_id: String, u: t::StateUpdate) -> Result<(), t::Error> {
        Ok(self.entity_update(entity_id, u.state, u.attributes).await?)
    }
    async fn update_many(&mut self, updates: Vec<t::EntityUpdate>) -> Vec<Result<(), t::Error>> {
        let mut out = Vec::with_capacity(updates.len());
        for (i, u) in updates.into_iter().enumerate() {
            if i >= crate::runtime::MAX_UPDATE_BATCH {
                out.push(Err(t::Error::LimitExceeded(format!(
                    "at most {} updates per call",
                    crate::runtime::MAX_UPDATE_BATCH
                ))));
                continue;
            }
            out.push(self.entity_update(u.entity_id, u.update.state, u.update.attributes).await.map_err(Into::into));
        }
        out
    }
    async fn remove(&mut self, entity_id: String) -> Result<(), t::Error> {
        Ok(self.entity_remove(entity_id).await?)
    }
    async fn get_state(&mut self, entity_id: String) -> Result<Option<t::EntityState>, t::Error> {
        Ok(self.entity_get(entity_id).await?.map(|s| t::EntityState {
            entity_id: s.entity_id,
            state: s.state,
            attributes: s.attributes.to_string(),
            last_changed: s.last_changed,
            last_updated: s.last_updated,
            context: ctx_to(s.context),
        }))
    }
}

impl runewatt::plugin::events::Host for PluginState {
    async fn fire(&mut self, event_type: String, data: String) -> Result<(), t::Error> {
        Ok(self.event_fire(event_type, data).await?)
    }
    async fn subscribe(&mut self, s: t::Subscription) -> Result<(), t::Error> {
        Ok(self.event_subscribe(s.event_type, s.entity_ids).await?)
    }
    async fn unsubscribe(&mut self, event_type: String) -> Result<(), t::Error> {
        Ok(self.event_unsubscribe(event_type).await?)
    }
}

impl runewatt::plugin::services::Host for PluginState {
    async fn register(&mut self, d: t::ServiceDescription) -> Result<(), t::Error> {
        Ok(self.service_register(service_desc_from(d)?).await?)
    }
    async fn call(&mut self, c: t::OutgoingCall) -> Result<Option<String>, t::Error> {
        let (call, data) = outgoing_from(c);
        Ok(self.service_call(call, data).await?.map(|v| v.to_string()))
    }
}

impl runewatt::plugin::storage::Host for PluginState {
    async fn get(&mut self, key: String) -> Result<Option<Vec<u8>>, t::Error> {
        Ok(self.storage_get(key).await?)
    }
    async fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), t::Error> {
        Ok(self.storage_set(key, value).await?)
    }
    async fn delete(&mut self, key: String) -> Result<(), t::Error> {
        Ok(self.storage_delete(key).await?)
    }
    async fn list_keys(&mut self, prefix: String) -> Result<Vec<String>, t::Error> {
        Ok(self.storage_list(prefix).await?)
    }
}

impl runewatt::plugin::log::Host for PluginState {
    async fn log(&mut self, level: t::LogLevel, message: String) {
        let level = match level {
            t::LogLevel::Trace => b::LogLevel::Trace,
            t::LogLevel::Debug => b::LogLevel::Debug,
            t::LogLevel::Info => b::LogLevel::Info,
            t::LogLevel::Warn => b::LogLevel::Warn,
            t::LogLevel::Error => b::LogLevel::Error,
        };
        PluginState::log(self, level, message);
    }
}

impl runewatt::plugin::timers::Host for PluginState {
    async fn now_ms(&mut self) -> u64 {
        now_ms()
    }
    async fn schedule(&mut self, key: String, delay_ms: u64, repeat_ms: Option<u64>) -> Result<(), t::Error> {
        Ok(self.timer_schedule(key, delay_ms, repeat_ms)?)
    }
    async fn cancel(&mut self, key: String) {
        self.timer_cancel_key(&key);
    }
}

impl runewatt::plugin::http::Host for PluginState {
    async fn fetch(&mut self, r: t::HttpRequest) -> Result<t::HttpResponse, t::Error> {
        let resp = self.http_fetch(r.method, r.url, r.headers, r.body, r.timeout_ms).await?;
        Ok(http_resp_to(resp))
    }
}

impl runewatt::plugin::config::Host for PluginState {
    async fn get(&mut self) -> String {
        self.config()
    }
}
