//! Bindings for `runewatt:plugin@0.1.0` (frozen WIT in `wit/v0.1.0`), kept so plugins built
//! for the previous contract keep running (N-1).
//!
//! This module only converts between generated types and bridge types and sends each call
//! through the store's link, so every contract version enforces the same rules. 0.1 has no
//! `on-config-changed`: a new config always restarts the instance.

use crate::bridge as b;
use crate::runtime::PluginState;

wasmtime::component::bindgen!({
    path: ["../../wit/v0.1.0"],
    world: "runewatt:plugin/plugin@0.1.0",
    imports: { default: async },
    exports: { default: async },
});

pub(crate) use self::Plugin as World;
pub(crate) use self::PluginPre as Pre;
use self::runewatt::plugin::types as t;

impl From<b::BridgeError> for t::HostError {
    fn from(e: b::BridgeError) -> Self {
        match e {
            b::BridgeError::Denied(m) => t::HostError::Denied(m),
            b::BridgeError::NotFound(m) => t::HostError::NotFound(m),
            b::BridgeError::Invalid(m) => t::HostError::Invalid(m),
            b::BridgeError::Conflict(m) => t::HostError::Conflict(m),
            b::BridgeError::LimitExceeded(m) => t::HostError::LimitExceeded(m),
            b::BridgeError::Unavailable(m) => t::HostError::Unavailable(m),
            // 0.1 has no timeout or unsupported cases.
            b::BridgeError::Timeout(m) => t::HostError::Unavailable(format!("timed out: {m}")),
            b::BridgeError::Unsupported(m) => t::HostError::Invalid(format!("not supported: {m}")),
            b::BridgeError::Internal(m) => t::HostError::Internal(m),
        }
    }
}

fn ctx_to(c: b::Context) -> t::Context {
    t::Context { id: c.id, parent_id: c.parent_id, user_id: c.user_id }
}

pub(crate) fn event_to(e: b::Event) -> t::Event {
    t::Event {
        event_type: e.event_type,
        data: e.data.to_string(),
        origin: e.origin,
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
        context: c.context.map(ctx_to),
    }
}

fn desc_from(d: t::EntityDescription) -> b::EntityDescription {
    b::EntityDescription {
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
            ..Default::default()
        }),
        enabled_by_default: true,
        extra: Default::default(),
    }
}

impl t::Host for PluginState {}

impl runewatt::plugin::entities::Host for PluginState {
    async fn register(&mut self, d: t::EntityDescription, initial: t::StateUpdate) -> Result<String, t::HostError> {
        Ok(self.link.entity_register(desc_from(d), None, initial.state, initial.attributes).await?)
    }
    async fn update(&mut self, entity_id: String, u: t::StateUpdate) -> Result<(), t::HostError> {
        Ok(self.link.entity_update(entity_id, u.state, u.attributes).await?)
    }
    async fn remove(&mut self, entity_id: String) -> Result<(), t::HostError> {
        Ok(self.link.entity_remove(entity_id).await?)
    }
    async fn get_state(&mut self, entity_id: String) -> Result<Option<t::EntityState>, t::HostError> {
        Ok(self.link.entity_get(entity_id).await?.map(|s| t::EntityState {
            entity_id: s.entity_id,
            state: s.state,
            attributes: s.attributes,
            last_changed: s.last_changed,
            last_updated: s.last_updated,
            context: ctx_to(s.context),
        }))
    }
}

impl runewatt::plugin::events::Host for PluginState {
    async fn fire(&mut self, event_type: String, data: String) -> Result<(), t::HostError> {
        Ok(self.link.event_fire(event_type, data).await?)
    }
    async fn subscribe(&mut self, event_type: String) -> Result<(), t::HostError> {
        Ok(self.link.event_subscribe(event_type, Vec::new()).await?)
    }
    async fn unsubscribe(&mut self, event_type: String) -> Result<(), t::HostError> {
        Ok(self.link.event_unsubscribe(event_type).await?)
    }
}

impl runewatt::plugin::services::Host for PluginState {
    async fn register(&mut self, d: t::ServiceDescription) -> Result<(), t::HostError> {
        let fields_schema = match d.fields_schema {
            Some(s) => {
                Some(serde_json::from_str(&s).map_err(|e| t::HostError::Invalid(format!("fields-schema: {e}")))?)
            }
            None => None,
        };
        let response = match d.response {
            t::ResponseMode::None => b::ResponseMode::None,
            t::ResponseMode::Optional => b::ResponseMode::Optional,
            t::ResponseMode::Only => b::ResponseMode::Only,
        };
        Ok(self
            .link
            .service_register(b::ServiceDescription {
                domain: d.domain,
                service: d.service,
                name: d.name,
                description: d.description,
                fields_schema,
                response,
            })
            .await?)
    }
    async fn call(&mut self, c: t::ServiceCall) -> Result<Option<String>, t::HostError> {
        let call = b::ServiceCall {
            domain: c.domain,
            service: c.service,
            data: serde_json::Value::Null,
            target_entity_ids: c.target_entity_ids,
            return_response: c.return_response,
            context: None,
        };
        Ok(self.link.service_call(call, c.data).await?)
    }
}

impl runewatt::plugin::storage::Host for PluginState {
    async fn get(&mut self, key: String) -> Result<Option<Vec<u8>>, t::HostError> {
        Ok(self.link.storage_get(key).await?)
    }
    async fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), t::HostError> {
        Ok(self.link.storage_set(key, value).await?)
    }
    async fn delete(&mut self, key: String) -> Result<(), t::HostError> {
        Ok(self.link.storage_delete(key).await?)
    }
    async fn list_keys(&mut self, prefix: String) -> Result<Vec<String>, t::HostError> {
        Ok(self.link.storage_list(prefix).await?)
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
        self.link.log(level, message).await;
    }
}

impl runewatt::plugin::timers::Host for PluginState {
    async fn now_ms(&mut self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
    }
    async fn set_timeout(&mut self, delay_ms: u64) -> Result<u64, t::HostError> {
        Ok(self.link.timer_timeout(delay_ms).await?)
    }
    async fn set_interval(&mut self, period_ms: u64) -> Result<u64, t::HostError> {
        Ok(self.link.timer_interval(period_ms).await?)
    }
    async fn cancel(&mut self, timer_id: u64) {
        self.link.timer_cancel(timer_id).await;
    }
}

impl runewatt::plugin::http::Host for PluginState {
    async fn fetch(&mut self, r: t::HttpRequest) -> Result<t::HttpResponse, t::HostError> {
        let resp = self.link.http_fetch(r.method, r.url, r.headers, r.body, r.timeout_ms).await?;
        Ok(t::HttpResponse { status: resp.status, headers: resp.headers, body: resp.body })
    }
}

impl runewatt::plugin::config::Host for PluginState {
    async fn get(&mut self) -> String {
        self.link.config().await
    }
}
