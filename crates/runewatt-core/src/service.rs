//! Service (action) registry.

use crate::entity_id::valid_slug;
use crate::event::event_types::{CALL_SERVICE, SERVICE_REGISTERED, SERVICE_REMOVED};
use crate::{Context, EntityId, EventBus, Registries, StateMachine};
use futures::future::BoxFuture;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;

/// Whether a service can / must return a response (HA `SupportsResponse`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SupportsResponse {
    #[default]
    None,
    Optional,
    Only,
}

/// Service metadata, shaped like HA's `services.yaml` / `get_services` output.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServiceDescription {
    pub name: Option<String>,
    pub description: Option<String>,
    /// `{field_name: {"required": bool, "selector": {...}, "example": ..., ...}}`
    #[serde(default)]
    pub fields: Map<String, Value>,
    /// Target selector (`{"entity": [{"domain": ["light"]}]}`) when the service takes a target.
    pub target: Option<Value>,
    #[serde(skip)]
    pub supports_response: SupportsResponse,
}

impl ServiceDescription {
    /// HA `get_services` JSON for one service.
    pub fn as_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("name".into(), json!(self.name.clone().unwrap_or_default()));
        m.insert("description".into(), json!(self.description.clone().unwrap_or_default()));
        m.insert("fields".into(), Value::Object(self.fields.clone()));
        if let Some(t) = &self.target {
            m.insert("target".into(), t.clone());
        }
        match self.supports_response {
            SupportsResponse::None => {}
            SupportsResponse::Optional => {
                m.insert("response".into(), json!({"optional": true}));
            }
            SupportsResponse::Only => {
                m.insert("response".into(), json!({"optional": false}));
            }
        }
        Value::Object(m)
    }

    fn required_fields(&self) -> impl Iterator<Item = &str> {
        self.fields
            .iter()
            .filter(|(_, v)| v.get("required").and_then(Value::as_bool).unwrap_or(false))
            .map(|(k, _)| k.as_str())
    }
}

/// A service invocation handed to a handler.
#[derive(Debug, Clone)]
pub struct ServiceCall {
    pub domain: String,
    pub service: String,
    /// Service data, with any `target` keys merged in (as HA does).
    pub data: Map<String, Value>,
    pub context: Context,
    pub return_response: bool,
    /// Entities resolved from `entity_id` / `device_id` / `area_id`; `None` if no target given.
    pub entity_ids: Option<Vec<EntityId>>,
}

impl ServiceCall {
    /// Resolved target entities, or an empty slice.
    pub fn targets(&self) -> &[EntityId] {
        self.entity_ids.as_deref().unwrap_or_default()
    }
}

/// A service's response payload (must be a JSON object) or `None`.
pub type ServiceResponse = Option<Value>;

/// Errors from calling a service. The variants map onto HA's WebSocket error codes.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ServiceError {
    #[error("Action {domain}.{service} not found.")]
    NotFound { domain: String, service: String },
    /// Bad input (HA `service_validation_error` / `invalid_format`).
    #[error("{0}")]
    Validation(String),
    #[error("An action which does not return responses can't be called with return_response=True")]
    ResponseNotSupported,
    #[error("Action call requires responses but caller did not ask for responses")]
    ResponseRequired,
    #[error("Unauthorized")]
    Unauthorized,
    /// The handler failed (HA `home_assistant_error`).
    #[error("{0}")]
    Failed(String),
}

impl ServiceError {
    /// The HA WebSocket error code for this error.
    pub fn ws_code(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "not_found",
            Self::Validation(_) | Self::ResponseNotSupported | Self::ResponseRequired => "service_validation_error",
            Self::Unauthorized => "unauthorized",
            Self::Failed(_) => "home_assistant_error",
        }
    }
}

/// An async service handler.
pub type ServiceHandler =
    Arc<dyn Fn(ServiceCall) -> BoxFuture<'static, Result<ServiceResponse, ServiceError>> + Send + Sync>;

struct Registered {
    desc: ServiceDescription,
    handler: ServiceHandler,
}

/// Keys that describe a call's target.
pub const TARGET_KEYS: [&str; 5] = ["entity_id", "device_id", "area_id", "floor_id", "label_id"];

/// Registry of `domain.service` handlers.
pub struct ServiceRegistry {
    services: RwLock<BTreeMap<String, BTreeMap<String, Arc<Registered>>>>,
    bus: EventBus,
    states: Arc<StateMachine>,
    registries: Registries,
}

impl ServiceRegistry {
    pub fn new(bus: EventBus, states: Arc<StateMachine>, registries: Registries) -> Self {
        Self { services: RwLock::new(BTreeMap::new()), bus, states, registries }
    }

    /// Register (or replace) a service. Fires `service_registered`.
    pub fn register(
        &self,
        domain: &str,
        service: &str,
        desc: ServiceDescription,
        handler: ServiceHandler,
    ) -> Result<(), ServiceError> {
        let (domain, service) = (domain.to_lowercase(), service.to_lowercase());
        if !valid_slug(&domain) || !valid_slug(&service) || domain.len() > 64 {
            return Err(ServiceError::Validation(format!("invalid service name {domain}.{service}")));
        }
        self.services
            .write()
            .entry(domain.clone())
            .or_default()
            .insert(service.clone(), Arc::new(Registered { desc, handler }));
        self.bus.fire(SERVICE_REGISTERED, json!({"domain": domain, "service": service}), Context::new());
        Ok(())
    }

    /// Convenience: register an `async fn(ServiceCall) -> Result<ServiceResponse, ServiceError>`.
    pub fn register_fn<F, Fut>(
        &self,
        domain: &str,
        service: &str,
        desc: ServiceDescription,
        f: F,
    ) -> Result<(), ServiceError>
    where
        F: Fn(ServiceCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<ServiceResponse, ServiceError>> + Send + 'static,
    {
        let handler: ServiceHandler = Arc::new(move |call| Box::pin(f(call)));
        self.register(domain, service, desc, handler)
    }

    /// Remove a service. Fires `service_removed`. Returns whether it existed.
    pub fn remove(&self, domain: &str, service: &str) -> bool {
        let mut map = self.services.write();
        let removed = map.get_mut(domain).and_then(|d| d.remove(service)).is_some();
        if map.get(domain).is_some_and(BTreeMap::is_empty) {
            map.remove(domain);
        }
        drop(map);
        if removed {
            self.bus.fire(SERVICE_REMOVED, json!({"domain": domain, "service": service}), Context::new());
        }
        removed
    }

    /// Remove a service only if `handler` is still the one registered for it (someone else may
    /// have replaced it since). Fires `service_removed`. Returns whether it was removed.
    pub fn remove_if(&self, domain: &str, service: &str, handler: &ServiceHandler) -> bool {
        let ours = self
            .services
            .read()
            .get(domain)
            .and_then(|d| d.get(service))
            .is_some_and(|r| Arc::ptr_eq(&r.handler, handler));
        ours && self.remove(domain, service)
    }

    pub fn has_service(&self, domain: &str, service: &str) -> bool {
        self.services.read().get(domain).is_some_and(|d| d.contains_key(service))
    }

    pub fn domains(&self) -> Vec<String> {
        self.services.read().keys().cloned().collect()
    }

    pub fn description(&self, domain: &str, service: &str) -> Option<ServiceDescription> {
        self.services.read().get(domain)?.get(service).map(|r| r.desc.clone())
    }

    /// `{domain: {service: description}}` as returned by WS `get_services`.
    pub fn as_json(&self) -> Value {
        let map = self.services.read();
        let mut out = Map::new();
        for (domain, services) in map.iter() {
            let s: Map<String, Value> = services.iter().map(|(k, r)| (k.clone(), r.desc.as_json())).collect();
            out.insert(domain.clone(), Value::Object(s));
        }
        Value::Object(out)
    }

    /// Call a service.
    ///
    /// `target` (if any) is merged into `data`; `entity_id`/`device_id`/`area_id` are expanded
    /// into [`ServiceCall::entity_ids`]. Fires `call_service` before invoking the handler.
    pub async fn call(
        &self,
        domain: &str,
        service: &str,
        mut data: Map<String, Value>,
        target: Option<Map<String, Value>>,
        context: Context,
        return_response: bool,
    ) -> Result<ServiceResponse, ServiceError> {
        let (domain, service) = (domain.to_lowercase(), service.to_lowercase());
        let reg = self
            .services
            .read()
            .get(&domain)
            .and_then(|d| d.get(&service))
            .cloned()
            .ok_or_else(|| ServiceError::NotFound { domain: domain.clone(), service: service.clone() })?;

        match (reg.desc.supports_response, return_response) {
            (SupportsResponse::None, true) => return Err(ServiceError::ResponseNotSupported),
            (SupportsResponse::Only, false) => return Err(ServiceError::ResponseRequired),
            _ => {}
        }
        if let Some(t) = target {
            for (k, v) in t {
                data.insert(k, v);
            }
        }
        for f in reg.desc.required_fields() {
            if !data.contains_key(f) {
                return Err(ServiceError::Validation(format!("required key not provided @ data['{f}']")));
            }
        }
        let entity_ids = self.resolve_targets(&domain, &data)?;

        // Binary uploads and other write-only fields belong only to the recipient,
        // never to activity history, automation listeners or event subscribers.
        let mut public_data = data.clone();
        for (key, field) in &reg.desc.fields {
            if field.get("writeOnly").and_then(Value::as_bool) == Some(true) {
                public_data.remove(key);
            }
        }
        let mut event = crate::event::Event::new(
            CALL_SERVICE,
            json!({"domain": domain, "service": service, "service_data": Value::Object(public_data)}),
            context.clone(),
        );
        // Subscribers are filtered on what the call really touches, not on what it names.
        event.resolved_targets = Some(entity_ids.clone().unwrap_or_default());
        self.bus.fire_event(event);
        let call = ServiceCall { domain, service, data, context, return_response, entity_ids };
        let resp = (reg.handler)(call).await?;
        match resp {
            Some(v) if !v.is_object() => Err(ServiceError::Failed("service response must be a JSON object".into())),
            Some(v) if return_response => Ok(Some(v)),
            Some(_) | None if return_response => Ok(Some(json!({}))),
            _ => Ok(None),
        }
    }

    /// Expand `entity_id` / `device_id` / `area_id` / `floor_id` / `label_id` in `data` into
    /// entity ids.
    pub fn resolve_targets(
        &self,
        domain: &str,
        data: &Map<String, Value>,
    ) -> Result<Option<Vec<EntityId>>, ServiceError> {
        if !TARGET_KEYS.iter().any(|k| data.contains_key(*k)) {
            return Ok(None);
        }
        let mut out = BTreeSet::new();
        let ents = &self.registries.entities;
        // HA's async_extract_referenced_entity_ids: indirect references (device, area, floor,
        // label) skip disabled, hidden and config/diagnostic entities; explicit entity ids don't.
        let enabled = |e: &crate::registry::EntityEntry| {
            e.disabled_by.is_none() && e.hidden_by.is_none() && e.entity_category.is_none()
        };

        for v in str_list(data.get("entity_id"), "entity_id")? {
            match v.as_str() {
                "all" => {
                    let all =
                        if domain == "homeassistant" { self.states.all() } else { self.states.all_in_domain(domain) };
                    out.extend(all.into_iter().map(|s| s.entity_id.clone()));
                }
                "none" => {}
                s => {
                    out.insert(EntityId::new(s).map_err(|e| ServiceError::Validation(e.to_string()))?);
                }
            }
        }
        for dev in str_list(data.get("device_id"), "device_id")? {
            out.extend(
                self.registries.device_entities(&dev).iter().filter(|e| enabled(e)).map(|e| e.entity_id.clone()),
            );
        }
        let mut areas = str_list(data.get("area_id"), "area_id")?;
        // A floor reaches what's in its areas.
        areas.extend(self.registries.floor_areas(&str_list(data.get("floor_id"), "floor_id")?));
        if !areas.is_empty() {
            let devices = self.registries.devices.list();
            for e in ents.list().iter().filter(|e| enabled(e)) {
                if self.registries.area_of(e, &devices).is_some_and(|a| areas.contains(&a)) {
                    out.insert(e.entity_id.clone());
                }
            }
        }
        let labels = str_list(data.get("label_id"), "label_id")?;
        if !labels.is_empty() {
            out.extend(self.registries.label_entities(&labels, enabled));
        }
        Ok(Some(out.into_iter().collect()))
    }
}

/// Accept `"a"`, `"a, b"` or `["a", "b"]` (HA `comp_entity_ids` / `cv.ensure_list`).
fn str_list(v: Option<&Value>, key: &str) -> Result<Vec<String>, ServiceError> {
    match v {
        None | Some(Value::Null) => Ok(vec![]),
        Some(Value::String(s)) => Ok(s.split(',').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(|s| s.trim().to_lowercase())
                    .ok_or_else(|| ServiceError::Validation(format!("expected a string in {key}")))
            })
            .collect(),
        Some(_) => Err(ServiceError::Validation(format!("{key} must be a string or list of strings"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runewatt;
    use crate::registry::{DeviceInfo, EntityRegistration};

    #[tokio::test]
    async fn write_only_upload_bytes_reach_handler_but_not_event_subscribers() {
        let h = Runewatt::new_in_memory();
        let mut events = h.bus.subscribe(Some(CALL_SERVICE));
        h.services
            .register_fn(
                "frame",
                "upload",
                ServiceDescription {
                    fields: json!({"bytes":{"writeOnly":true}}).as_object().unwrap().clone(),
                    supports_response: SupportsResponse::Only,
                    ..Default::default()
                },
                |call: ServiceCall| async move {
                    assert_eq!(call.data["bytes"], "private-photo");
                    Ok(Some(json!({"received":true})))
                },
            )
            .unwrap();
        let data = json!({"bytes":"private-photo","offset":24}).as_object().unwrap().clone();
        h.services.call("frame", "upload", data, None, Context::new(), true).await.unwrap();
        let event = events.recv().await.unwrap();
        assert!(event.data["service_data"].get("bytes").is_none());
        assert_eq!(event.data["service_data"]["offset"], 24);
    }

    #[tokio::test]
    async fn call_and_target_expansion() {
        let h = Runewatt::new_in_memory();
        let area = h.registries.areas.create("Kitchen").unwrap();
        let dev = h
            .registries
            .devices
            .get_or_create(DeviceInfo {
                identifiers: vec![("demo".into(), "d1".into())],
                name: Some("Lamp".into()),
                suggested_area_id: Some(area.area_id.clone()),
                ..Default::default()
            })
            .unwrap();
        let e = h
            .registries
            .entities
            .get_or_create(EntityRegistration {
                domain: "light".into(),
                platform: "demo".into(),
                unique_id: "l1".into(),
                original_name: Some("Lamp".into()),
                device_id: Some(dev.id.clone()),
                ..Default::default()
            })
            .unwrap();

        let mut events = h.bus.subscribe(Some(CALL_SERVICE));
        h.services
            .register_fn(
                "light",
                "turn_on",
                ServiceDescription { supports_response: SupportsResponse::Optional, ..Default::default() },
                |call: ServiceCall| async move { Ok(Some(json!({"targets": call.targets()}))) },
            )
            .unwrap();

        let mut target = Map::new();
        target.insert("area_id".into(), json!("kitchen"));
        let resp = h.services.call("light", "turn_on", Map::new(), Some(target), Context::new(), true).await.unwrap();
        assert_eq!(resp.unwrap()["targets"], json!([e.entity_id]));
        let ev = events.recv().await.unwrap();
        assert_eq!(ev.data["service_data"]["area_id"], "kitchen");

        // not found
        let err = h.services.call("light", "nope", Map::new(), None, Context::new(), false).await.unwrap_err();
        assert_eq!(err.ws_code(), "not_found");
    }

    /// Review F1/F3: indirect (area/device) references skip hidden and config/diagnostic
    /// entities like HA does; explicit ids still reach them. Floors reach their areas' entities,
    /// and labels the entities, devices and areas that have them.
    #[tokio::test]
    async fn indirect_targets_skip_hidden_and_categorized_entities() {
        use crate::registry::EntityUpdate;
        let h = Runewatt::new_in_memory();
        let area = h.registries.areas.create("Kitchen").unwrap();
        let mk = |uid: &str, cat: Option<&str>| {
            let e = h
                .registries
                .entities
                .get_or_create(EntityRegistration {
                    domain: "switch".into(),
                    platform: "demo".into(),
                    unique_id: uid.into(),
                    original_name: Some(uid.into()),
                    entity_category: cat.map(Into::into),
                    ..Default::default()
                })
                .unwrap();
            h.registries
                .entities
                .update(&e.entity_id, EntityUpdate { area_id: Some(Some(area.area_id.clone())), ..Default::default() })
                .unwrap();
            e.entity_id
        };
        let normal = mk("normal", None);
        let config = mk("config", Some("config"));
        let hidden = mk("hidden", None);
        h.registries
            .entities
            .update(&hidden, EntityUpdate { hidden_by: Some(Some("user".into())), ..Default::default() })
            .unwrap();
        let mut d = Map::new();
        d.insert("area_id".into(), json!("kitchen"));
        assert_eq!(h.services.resolve_targets("switch", &d).unwrap().unwrap(), vec![normal.clone()]);
        let mut d = Map::new();
        d.insert("entity_id".into(), json!([config.to_string(), hidden.to_string()]));
        assert_eq!(h.services.resolve_targets("switch", &d).unwrap().unwrap().len(), 2);

        // Floors: the kitchen is on the ground floor.
        use crate::registry::{AreaUpdate, DeviceUpdate, FloorUpdate, LabelUpdate};
        let ground = h.registries.floors.create("Ground floor", FloorUpdate::default()).unwrap();
        let target = |k: &str, v: Value| {
            let mut d = Map::new();
            d.insert(k.into(), v);
            h.services.resolve_targets("switch", &d).unwrap().unwrap()
        };
        assert_eq!(target("floor_id", json!("ground_floor")), Vec::<EntityId>::new());
        h.registries
            .areas
            .update(&area.area_id, AreaUpdate { floor_id: Some(Some(ground.floor_id.clone())), ..Default::default() })
            .unwrap();
        assert_eq!(target("floor_id", json!("ground_floor")), vec![normal.clone()]);
        assert_eq!(target("floor_id", json!(["attic", "ground_floor"])), vec![normal.clone()]);

        // Labels: on an entity (not the hidden one), on a device, and on an area.
        let cozy = h.registries.labels.create("Cozy", LabelUpdate::default()).unwrap().label_id;
        assert_eq!(target("label_id", json!(cozy)), Vec::<EntityId>::new());
        let other = h
            .registries
            .entities
            .get_or_create(EntityRegistration {
                domain: "switch".into(),
                platform: "demo".into(),
                unique_id: "other".into(),
                ..Default::default()
            })
            .unwrap()
            .entity_id;
        for e in [&other, &hidden] {
            h.registries
                .entities
                .update(e, EntityUpdate { labels: Some(vec![cozy.clone()]), ..Default::default() })
                .unwrap();
        }
        assert_eq!(target("label_id", json!(cozy)), vec![other.clone()]);
        let dev = h
            .registries
            .devices
            .get_or_create(DeviceInfo { identifiers: vec![("demo".into(), "lamp".into())], ..Default::default() })
            .unwrap();
        let lamp = h
            .registries
            .entities
            .get_or_create(EntityRegistration {
                domain: "switch".into(),
                platform: "demo".into(),
                unique_id: "lamp".into(),
                device_id: Some(dev.id.clone()),
                ..Default::default()
            })
            .unwrap()
            .entity_id;
        h.registries
            .devices
            .update(&dev.id, DeviceUpdate { labels: Some(vec![cozy.clone()]), ..Default::default() })
            .unwrap();
        assert_eq!(target("label_id", json!(cozy)), vec![lamp.clone(), other.clone()]);
        h.registries
            .areas
            .update(&area.area_id, AreaUpdate { labels: Some(vec![cozy.clone()]), ..Default::default() })
            .unwrap();
        assert_eq!(target("label_id", json!(cozy)), vec![lamp.clone(), other.clone(), normal.clone()]);

        // Deleting them takes them off what had them.
        h.registries.remove_label(&cozy).unwrap();
        assert!(h.registries.entities.get(&other).unwrap().labels.is_empty());
        assert!(h.registries.devices.get(&dev.id).unwrap().labels.is_empty());
        assert!(h.registries.areas.get(&area.area_id).unwrap().labels.is_empty());
        assert_eq!(target("label_id", json!(cozy)), Vec::<EntityId>::new());
        h.registries.remove_floor(&ground.floor_id).unwrap();
        assert_eq!(h.registries.areas.get(&area.area_id).unwrap().floor_id, None);
        assert_eq!(target("floor_id", json!("ground_floor")), Vec::<EntityId>::new());
    }

    #[tokio::test]
    async fn response_rules_and_required_fields() {
        let h = Runewatt::new_in_memory();
        let mut fields = Map::new();
        fields.insert("message".into(), json!({"required": true}));
        h.services
            .register_fn("notify", "send", ServiceDescription { fields, ..Default::default() }, |_| async { Ok(None) })
            .unwrap();
        h.services
            .register_fn(
                "weather",
                "get",
                ServiceDescription { supports_response: SupportsResponse::Only, ..Default::default() },
                |_| async { Ok(Some(json!({"t": 1}))) },
            )
            .unwrap();
        let c = || Context::new();
        assert!(matches!(
            h.services.call("notify", "send", Map::new(), None, c(), false).await,
            Err(ServiceError::Validation(_))
        ));
        let mut d = Map::new();
        d.insert("message".into(), json!("hi"));
        assert!(h.services.call("notify", "send", d.clone(), None, c(), false).await.unwrap().is_none());
        assert!(matches!(
            h.services.call("notify", "send", d, None, c(), true).await,
            Err(ServiceError::ResponseNotSupported)
        ));
        assert!(matches!(
            h.services.call("weather", "get", Map::new(), None, c(), false).await,
            Err(ServiceError::ResponseRequired)
        ));
        let js = h.services.as_json();
        assert_eq!(js["weather"]["get"]["response"]["optional"], false);
    }
}
