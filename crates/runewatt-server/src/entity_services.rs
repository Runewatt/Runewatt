//! Entity-service routing (HA's "entity platform" dispatch).
//!
//! In Home Assistant, `light.turn_on` is registered once by the `light` component and each
//! call is fanned out to whichever integration owns each targeted entity. Runewatt does the same:
//! integrations (the built-in demo, every wasm plugin) *claim* entities with a handler, and the
//! router registers each domain's standard services the first time an entity in that domain is
//! claimed. A call is split by owner and every owner sees only its own entities.
//!
//! Hardening (review H2):
//! * owners are called concurrently, each with its own deadline; a slow or hung owner can't
//!   hold the caller for longer than [`OWNER_DEADLINE`] and the others still run.
//!   Control calls usually succeed if at least one owner did (failures are logged).
//!   Notifications and updates report any failure so callers cannot mistake partial delivery for success.
//!   Calendar reads instead require a valid answer from every requested calendar;
//! * secret fields (`code`) are only forwarded to owners whose entities the caller named
//!   explicitly by entity id. An owner reached only through `all`, an area or a device never
//!   sees the code. Infrared `code` is a signal, not an access code, and follows ordinary targeting.

use futures::future::{BoxFuture, join_all};
use futures::{StreamExt, stream::FuturesUnordered};
use parking_lot::{Mutex, RwLock};
use runewatt_core::{EntityId, Runewatt, ServiceCall, ServiceDescription, ServiceError, ServiceHandler};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// Default per-owner deadline for a routed entity-service call.
pub const OWNER_DEADLINE: Duration = Duration::from_secs(10);

/// Service-data keys that carry secrets and are only sent to explicitly targeted owners.
pub const SECRET_KEYS: &[&str] = &["code"];

/// Services HA defines for entities of a domain (the commonly used subset).
pub fn standard_services(domain: &str) -> &'static [&'static str] {
    match domain {
        "remote" => &["turn_on", "turn_off", "toggle", "send_command", "learn_command", "delete_command"],
        "light" | "switch" | "fan" | "input_boolean" | "siren" | "humidifier" => match domain {
            "fan" => &[
                "turn_on",
                "turn_off",
                "toggle",
                "set_percentage",
                "increase_speed",
                "decrease_speed",
                "oscillate",
                "set_direction",
                "set_preset_mode",
            ],
            "humidifier" => &["turn_on", "turn_off", "toggle", "set_humidity", "set_mode"],
            _ => &["turn_on", "turn_off", "toggle"],
        },
        "climate" => &[
            "turn_on",
            "turn_off",
            "toggle",
            "set_temperature",
            "set_hvac_mode",
            "set_preset_mode",
            "set_fan_mode",
            "set_humidity",
            "set_swing_mode",
            "set_swing_horizontal_mode",
        ],
        "cover" => &[
            "open_cover",
            "close_cover",
            "stop_cover",
            "toggle",
            "set_cover_position",
            "open_cover_tilt",
            "close_cover_tilt",
            "stop_cover_tilt",
            "set_cover_tilt_position",
        ],
        "valve" => &["open_valve", "close_valve", "stop_valve", "toggle", "set_valve_position"],
        "lock" => &["lock", "unlock", "open"],
        "media_player" => &[
            "turn_on",
            "turn_off",
            "toggle",
            "media_play",
            "media_pause",
            "media_play_pause",
            "media_stop",
            "media_next_track",
            "media_previous_track",
            "volume_set",
            "volume_mute",
            "select_source",
        ],
        "button" | "input_button" => &["press"],
        "number" => &["set_value"],
        "input_number" => &["set_value", "increment", "decrement"],
        "select" => &["select_option"],
        "input_select" => {
            &["select_option", "select_next", "select_previous", "select_first", "select_last", "set_options"]
        }
        "counter" => &["increment", "decrement", "reset", "set_value"],
        "input_datetime" => &["set_datetime"],
        "timer" => &["start", "pause", "cancel", "finish", "change"],
        "schedule" => &["get_schedule"],
        "calendar" => &["get_events"],
        "todo" => &["get_items", "add_item", "update_item", "remove_item", "remove_completed_items", "move_item"],
        "text" | "input_text" | "date" | "time" | "datetime" => &["set_value"],
        "scene" => &["turn_on"],
        "notify" => &["send_message"],
        "infrared" => &["send_command", "get_signal"],
        "update" => &["install", "skip", "clear_skipped"],
        "lawn_mower" => &["start_mowing", "pause", "dock", "stop"],
        "vacuum" => &[
            "start",
            "stop",
            "pause",
            "return_to_base",
            "clean_spot",
            "locate",
            "set_fan_speed",
            "send_command",
            "clean_area",
        ],
        "water_heater" => &["set_temperature", "set_operation_mode", "turn_on", "turn_off"],
        "alarm_control_panel" => &[
            "alarm_disarm",
            "alarm_arm_home",
            "alarm_arm_away",
            "alarm_arm_night",
            "alarm_arm_vacation",
            "alarm_arm_custom_bypass",
            "alarm_trigger",
        ],
        _ => &[],
    }
}

fn describe(domain: &str, service: &str) -> ServiceDescription {
    let field = |sel: Value| json!({"selector": sel});
    let fields = match (domain, service) {
        ("notify", "send_message") => {
            json!({"message":{"required":true,"selector":{"text":{"multiline":true}}},"title":{"description":"Only for targets that support titles","selector":{"text":{}}}})
        }
        ("todo", "get_items") => json!({
            "status": field(json!({"select":{"options":["needs_action","completed"],"multiple":true}})),
        }),
        ("todo", "add_item") => json!({
            "item": {"required":true,"selector":{"text":{}}},
            "due_date": field(json!({"date":{}})),
            "due_datetime": field(json!({"datetime":{}})),
            "description": field(json!({"text":{"multiline":true}})),
        }),
        ("todo", "update_item") => json!({
            "item": {"required":true,"selector":{"text":{}}},
            "rename": field(json!({"text":{}})),
            "status": field(json!({"select":{"options":["needs_action","completed"]}})),
            "due_date": field(json!({"date":{}})),
            "due_datetime": field(json!({"datetime":{}})),
            "description": field(json!({"text":{"multiline":true}})),
            "expected_revision": field(json!({"text":{}})),
        }),
        ("todo", "move_item") => json!({
            "item": {"required":true,"description":"The UID of the item to move","selector":{"text":{}}},
            "previous_uid": {"description":"The UID of the item it goes after; leave out to put it first","selector":{"text":{}}},
        }),
        ("todo", "remove_item") => json!({
            "item": {"required":true,"selector":{"text":{}}},
            "expected_revision": field(json!({"text":{}})),
        }),
        ("calendar", "get_events") => json!({
            "start_date_time": field(json!({"text": {}})),
            "end_date_time": field(json!({"text": {}})),
            "duration": field(json!({"duration": {}})),
        }),
        ("vacuum", "clean_area") => json!({"cleaning_area_id":{"required":true,"selector":{"area":{"multiple":true}}}}),
        ("vacuum", "set_fan_speed") => json!({"fan_speed":{"required":true,"selector":{"text":{}}}}),
        ("vacuum", "send_command") => json!({
            "command":{"required":true,"selector":{"text":{}}},
            "params":field(json!({"object":{}}))
        }),
        ("siren", "turn_on") => json!({
            "tone":field(json!({"text":{}})),
            "duration":field(json!({"number":{"min":0,"step":1,"unit_of_measurement":"seconds"}})),
            "volume_level":field(json!({"number":{"min":0,"max":1,"step":0.01}})),
        }),
        ("light", "turn_on" | "toggle") => json!({
            "brightness": field(json!({"number": {"min": 0, "max": 255}})),
            "brightness_pct": field(json!({"number": {"min": 0, "max": 100, "unit_of_measurement": "%"}})),
            "rgb_color": field(json!({"color_rgb": {}})),
            "color_temp_kelvin": field(json!({"color_temp": {"unit": "kelvin"}})),
            "transition": field(json!({"number": {"min": 0, "max": 300, "unit_of_measurement": "seconds"}})),
        }),
        ("infrared", "get_signal") => json!({"received_at":field(json!({"text":{}}))}),
        ("infrared", "send_command") => json!({
            "code":field(json!({"text":{"multiline":true}})),
            "timings":field(json!({"object":{}})),
            "modulation":field(json!({"number":{"min":0,"max":500000,"unit_of_measurement":"Hz"}})),
            "repeat_count":field(json!({"number":{"min":0,"max":32,"step":1}}))
        }),
        ("update", "install") => json!({
            "version":field(json!({"text":{}})),
            "backup":field(json!({"boolean":{}}))
        }),
        ("fan", "turn_on" | "toggle") => json!({
            "percentage": field(json!({"number":{"min":0,"max":100,"unit_of_measurement":"%"}})),
            "preset_mode": field(json!({"text":{}})),
        }),
        ("fan", "set_percentage") => {
            json!({"percentage":{"required":true,"selector":{"number":{"min":0,"max":100,"unit_of_measurement":"%"}}}})
        }
        ("fan", "increase_speed" | "decrease_speed") => json!({
            "percentage_step": {
                "description":"Optional percentage change; leave empty to move by one supported speed.",
                "selector":{"number":{"min":0,"max":100,"step":1,"unit_of_measurement":"%"}}
            }
        }),
        ("fan", "set_direction") => {
            json!({"direction":{"required":true,"selector":{"select":{"options":["forward","reverse"]}}}})
        }
        ("fan", "oscillate") => json!({"oscillating":{"required":true,"selector":{"boolean":{}}}}),
        ("fan", "set_preset_mode") => json!({"preset_mode":{"required":true,"selector":{"text":{}}}}),
        ("lock", "lock" | "unlock" | "open") => json!({"code":field(json!({"text":{"type":"password"}}))}),
        // The code is write-only: it reaches the alarm, never the `call_service` event.
        ("alarm_control_panel", s) if s.starts_with("alarm_arm_") => json!({
            "code": {"writeOnly": true, "selector": {"text": {"type": "password"}}},
            "force": {"description": "Arm even with a sensor open, leaving it out until it closes", "selector": {"boolean": {}}},
        }),
        ("alarm_control_panel", _) => json!({"code": {"writeOnly": true, "selector": {"text": {"type": "password"}}}}),
        ("climate", "set_temperature") => json!({
            "temperature": field(json!({"number": {"min": 0, "max": 250, "step": 0.1}})),
            "target_temp_high": field(json!({"number": {"min": 0, "max": 250, "step": 0.1}})),
            "target_temp_low": field(json!({"number": {"min": 0, "max": 250, "step": 0.1}})),
            "hvac_mode": field(json!({"select": {"options": ["off", "heat", "cool", "heat_cool", "auto", "dry", "fan_only"]}})),
        }),
        ("climate", "set_hvac_mode") => {
            json!({"hvac_mode": field(json!({"select": {"options": ["off", "heat", "cool", "heat_cool", "auto", "dry", "fan_only"]}}))})
        }
        ("climate", "set_fan_mode" | "set_preset_mode" | "set_swing_mode" | "set_swing_horizontal_mode") => {
            let key = service.strip_prefix("set_").unwrap();
            json!({key:{"required":true,"selector":{"text":{}}}})
        }
        ("water_heater", "set_temperature") => json!({
            "temperature":{"required":true,"selector":{"number":{"step":0.1}}},
            "operation_mode":{"selector":{"text":{}}}
        }),
        ("water_heater", "set_operation_mode") => json!({"operation_mode":{"required":true,"selector":{"text":{}}}}),
        ("humidifier", "set_mode") => json!({"mode":{"required":true,"selector":{"text":{}}}}),
        ("climate" | "humidifier", "set_humidity") => {
            json!({"humidity":{"required":true,"selector":{"number":{"min":0,"max":100,"unit_of_measurement":"%"}}}})
        }
        ("valve", "set_valve_position") => {
            json!({"position":{"required":true,"selector":{"number":{"min":0,"max":100,"step":1,"unit_of_measurement":"%"}}}})
        }
        ("cover", "set_cover_position" | "set_cover_tilt_position") => {
            let key = if service == "set_cover_position" { "position" } else { "tilt_position" };
            json!({key: {"required":true,"selector":{"number":{"min":0,"max":100,"unit_of_measurement":"%"}}}})
        }
        ("media_player", "volume_set") => {
            json!({"volume_level": field(json!({"number": {"min": 0, "max": 1, "step": 0.01}}))})
        }
        ("number" | "input_number" | "text" | "input_text", "set_value") => {
            json!({"value": field(json!({"text": {}}))})
        }
        ("select" | "input_select", "select_option") => json!({"option": field(json!({"text": {}}))}),
        ("input_select", "select_next" | "select_previous") => json!({"cycle": field(json!({"boolean": {}}))}),
        ("input_select", "set_options") => json!({"options": field(json!({"text": {"multiple": true}}))}),
        ("counter", "set_value") => json!({"value": field(json!({"number": {"step": 1, "mode": "box"}}))}),
        ("date" | "time" | "datetime", "set_value") => json!({domain:{"required":true,"selector":{domain:{}}}}),
        ("input_datetime", "set_datetime") => json!({
            "date": field(json!({"text": {}})),
            "time": field(json!({"time": {}})),
            "datetime": field(json!({"text": {}})),
            "timestamp": field(json!({"number": {"mode": "box"}})),
        }),
        ("timer", "start" | "change") => json!({"duration": field(json!({"text": {}}))}),
        ("remote", "send_command") => json!({
            "command": field(json!({"text": {"multiple": true}})),
            "device": field(json!({"text": {}})),
            "num_repeats": field(json!({"number": {"min": 1, "max": 255, "mode": "box"}})),
            "delay_secs": field(json!({"number": {"min": 0, "max": 60, "step": 0.1, "unit_of_measurement": "seconds"}})),
            "hold_secs": field(json!({"number": {"min": 0, "max": 60, "step": 0.1, "unit_of_measurement": "seconds"}})),
        }),
        ("remote", "learn_command") => json!({
            "command": field(json!({"text": {"multiple": true}})),
            "device": field(json!({"text": {}})),
            "command_type": field(json!({"select": {"options": ["ir", "rf"]}})),
            "alternative": field(json!({"boolean": {}})),
            "timeout": field(json!({"number": {"min": 1, "max": 120, "unit_of_measurement": "seconds"}})),
        }),
        ("remote", "delete_command") => json!({
            "command": field(json!({"text": {"multiple": true}})),
            "device": field(json!({"text": {}})),
        }),
        _ => json!({}),
    };
    let supports_response = if matches!(
        (domain, service),
        ("schedule", "get_schedule") | ("calendar", "get_events") | ("todo", "get_items") | ("infrared", "get_signal")
    ) {
        runewatt_core::service::SupportsResponse::Only
    } else {
        Default::default()
    };
    let name = service.replace('_', " ");
    let mut name_chars = name.chars();
    let name =
        name_chars.next().map(|c| c.to_uppercase().collect::<String>() + name_chars.as_str()).unwrap_or_default();
    ServiceDescription {
        name: Some(name),
        description: Some(format!("{service} for {domain} entities")),
        fields: fields.as_object().cloned().unwrap_or_default(),
        target: Some(json!({"entity": [{"domain": [domain]}]})),
        supports_response,
    }
}

struct Owner {
    key: String,
    handler: ServiceHandler,
}

/// Routes entity services to the integration that owns each entity.
pub struct EntityServiceRouter {
    runewatt: Runewatt,
    owners: RwLock<HashMap<EntityId, Arc<Owner>>>,
    domains: Mutex<HashSet<String>>,
    deadline: Duration,
}

impl EntityServiceRouter {
    pub fn new(runewatt: Runewatt) -> Arc<Self> {
        Self::with_deadline(runewatt, OWNER_DEADLINE)
    }

    pub fn with_deadline(runewatt: Runewatt, deadline: Duration) -> Arc<Self> {
        Arc::new(Self { runewatt, owners: RwLock::new(HashMap::new()), domains: Mutex::new(HashSet::new()), deadline })
    }

    /// Whether `domain.service` is a router-managed entity service.
    pub fn is_entity_service(domain: &str, service: &str) -> bool {
        standard_services(domain).contains(&service)
    }

    /// Route entity services for `entity_id` to `handler`, owned by `owner` (an integration
    /// or plugin id). Re-claiming replaces the handler (e.g. after a plugin restart).
    pub fn claim(self: &Arc<Self>, entity_id: EntityId, owner: &str, handler: ServiceHandler) {
        self.ensure_domain(entity_id.domain());
        self.owners.write().insert(entity_id, Arc::new(Owner { key: owner.to_owned(), handler }));
    }

    pub fn release(&self, entity_id: &EntityId) {
        self.owners.write().remove(entity_id);
    }

    /// Release every entity owned by `owner`.
    pub fn release_owner(&self, owner: &str) {
        self.owners.write().retain(|_, o| o.key != owner);
    }

    pub fn owner_of(&self, entity_id: &EntityId) -> Option<String> {
        self.owners.read().get(entity_id).map(|o| o.key.clone())
    }

    /// Ask the owner of one entity directly, for a service that is *not* registered publicly
    /// (such as `camera.stream_source`, whose answer holds the camera's credentials and must
    /// only reach the core). Returns the owner's key and its answer.
    pub async fn ask_owner(
        &self,
        entity_id: &EntityId,
        service: &str,
        data: serde_json::Map<String, Value>,
    ) -> Result<(String, Option<Value>), ServiceError> {
        let owner = self.owners.read().get(entity_id).cloned();
        let owner = owner.ok_or_else(|| ServiceError::Failed(format!("nothing provides {entity_id}")))?;
        let mut data = data;
        data.insert("entity_id".into(), Value::String(entity_id.to_string()));
        let call = ServiceCall {
            domain: entity_id.domain().to_owned(),
            service: service.to_owned(),
            data,
            context: Default::default(),
            return_response: true,
            entity_ids: Some(vec![entity_id.clone()]),
        };
        match tokio::time::timeout(self.deadline, (owner.handler)(call)).await {
            Ok(r) => r.map(|v| (owner.key.clone(), v)),
            Err(_) => Err(ServiceError::Failed(format!("{} did not answer within {:?}", owner.key, self.deadline))),
        }
    }

    fn ensure_domain(self: &Arc<Self>, domain: &str) {
        if !self.domains.lock().insert(domain.to_owned()) {
            return;
        }
        for service in standard_services(domain) {
            let me = Arc::downgrade(self);
            let handler: ServiceHandler = Arc::new(move |call: ServiceCall| -> BoxFuture<'static, _> {
                let me = me.upgrade();
                Box::pin(async move {
                    match me {
                        Some(me) => me.dispatch(call).await,
                        None => Err(ServiceError::Failed("router stopped".into())),
                    }
                })
            });
            if let Err(e) = self.runewatt.services.register(domain, service, describe(domain, service), handler) {
                tracing::warn!(%domain, %service, error = %e, "could not register entity service");
            }
        }
    }

    async fn dispatch(&self, mut call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        if call.domain == "datetime" && call.service == "set_value" {
            let input = call
                .data
                .get("datetime")
                .and_then(Value::as_str)
                .ok_or_else(|| ServiceError::Validation("datetime is required".into()))?;
            let normalized = crate::temporal::datetime(input, &self.runewatt.config.read().time_zone)
                .map_err(ServiceError::Validation)?;
            call.data.insert("datetime".into(), json!(normalized));
        }
        if call.domain == "calendar" && call.service == "get_events" {
            return self.dispatch_calendar(call).await;
        }
        if call.domain == "todo" {
            return self.dispatch_todo(call).await;
        }
        if call.domain == "vacuum" && call.service == "clean_area" {
            return self.dispatch_vacuum_rooms(call).await;
        }
        if call.domain == "notify"
            && (call.data.get("message").and_then(Value::as_str).is_none_or(str::is_empty)
                || call.data.get("title").is_some_and(|v| !v.is_null() && !v.is_string()))
        {
            return Err(ServiceError::Validation("A notification needs a message and an optional text title".into()));
        }
        let strict_targets = matches!(call.domain.as_str(), "notify" | "update" | "infrared");
        if call.domain == "update"
            && (call.data.get("version").is_some_and(|v| !v.is_null() && !v.is_string())
                || call.data.get("backup").is_some_and(|v| !v.is_null() && !v.is_boolean()))
        {
            return Err(ServiceError::Validation("An update version must be text and backup must be a boolean".into()));
        }
        // Entities the caller named explicitly by id (as opposed to all/area/device expansion).
        let explicit: HashSet<String> = match call.data.get("entity_id") {
            Some(Value::String(s)) => s.split(',').map(|p| p.trim().to_lowercase()).collect(),
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|s| s.trim().to_lowercase()).collect(),
            _ => HashSet::new(),
        };
        // Group targets by owner; entities of other domains or with no owner are ignored (HA too).
        let mut groups: BTreeMap<String, (Arc<Owner>, Vec<EntityId>)> = BTreeMap::new();
        {
            let owners = self.owners.read();
            for e in call.targets() {
                if e.domain() != call.domain {
                    if strict_targets && explicit.contains(e.as_str()) {
                        return Err(ServiceError::Validation(format!("Choose {} entities", call.domain)));
                    }
                    continue;
                }
                if strict_targets && !owners.contains_key(e) {
                    return Err(ServiceError::Validation("A selected target has no provider".into()));
                }
                if call.domain == "infrared" {
                    let state = self
                        .runewatt
                        .states
                        .get(e)
                        .ok_or_else(|| ServiceError::Validation("Infrared device is unavailable".into()))?;
                    let role = if call.service == "get_signal" { "receiver" } else { "emitter" };
                    if state.state == "unavailable"
                        || state.attributes.get("device_class").and_then(Value::as_str) != Some(role)
                        || (role == "receiver" && state.attributes.get("has_signal") != Some(&json!(true)))
                    {
                        return Err(ServiceError::Validation(format!(
                            "Choose an available infrared {role} with the requested capability"
                        )));
                    }
                }
                if call.domain == "update" && call.service == "install" {
                    let state = self
                        .runewatt
                        .states
                        .get(e)
                        .ok_or_else(|| ServiceError::Validation("Wait for an update report".into()))?;
                    let bits = state.attributes.get("supported_features").and_then(Value::as_u64).unwrap_or(0);
                    let version = call.data.get("version").is_some_and(|v| !v.is_null());
                    if matches!(state.state.as_str(), "unknown" | "unavailable")
                        || state.attributes.get("in_progress") == Some(&json!(true))
                        || bits & 1 == 0
                        || (version && bits & 2 == 0)
                        || (call.data.get("backup") == Some(&json!(true)) && bits & 8 == 0)
                        || (!version
                            && state.state != "on"
                            && state.attributes.get("skipped_version").and_then(Value::as_str).is_none())
                    {
                        return Err(ServiceError::Validation(
                            "Every selected updater must be available and support the requested installation".into(),
                        ));
                    }
                }
                if let Some(o) = owners.get(e) {
                    groups.entry(o.key.clone()).or_insert_with(|| (o.clone(), vec![])).1.push(e.clone());
                }
            }
        }
        if call.domain == "infrared"
            && call.service == "get_signal"
            && groups.values().map(|(_, ids)| ids.len()).sum::<usize>() != 1
        {
            return Err(ServiceError::Validation("Choose one infrared receiver".into()));
        }
        if groups.is_empty() {
            if strict_targets {
                return Err(ServiceError::Validation(format!("Choose a {} target", call.domain)));
            }
            return Ok(None);
        }
        let deadline = self.deadline;
        let calls = groups.into_iter().map(|(key, (owner, entities))| {
            let mut sub = ServiceCall { entity_ids: Some(entities.clone()), ..call.clone() };
            if strict_targets {
                for key in runewatt_core::service::TARGET_KEYS {
                    sub.data.remove(key);
                }
                sub.data.insert("entity_id".into(), json!(entities));
            }
            if call.domain != "infrared" && !entities.iter().any(|e| explicit.contains(e.as_str())) {
                for k in SECRET_KEYS {
                    sub.data.remove(*k);
                }
            }
            async move {
                let r = match tokio::time::timeout(deadline, (owner.handler)(sub)).await {
                    Ok(r) => r,
                    Err(_) => Err(ServiceError::Failed(format!("{key} did not answer within {deadline:?}"))),
                };
                (key, r)
            }
        });
        let mut response = None;
        let mut first_err = None;
        let mut ok = 0usize;
        for (key, r) in join_all(calls).await {
            match r {
                Ok(v) => {
                    ok += 1;
                    if v.is_some() {
                        response = v;
                    }
                }
                Err(e) => {
                    tracing::warn!(owner = %key, domain = %call.domain, service = %call.service, "entity service failed: {e}");
                    first_err.get_or_insert(e);
                }
            }
        }
        if call.domain == "notify" && first_err.is_some() {
            return Err(ServiceError::Failed("Notification delivery could not be confirmed for every target; some messages may have arrived. Check before trying again".into()));
        }
        if call.domain == "infrared" && first_err.is_some() {
            return Err(ServiceError::Failed(
                "Infrared action could not be confirmed for every target; check device status before trying again"
                    .into(),
            ));
        }
        if call.domain == "update" && first_err.is_some() {
            return Err(ServiceError::Failed("Update action could not be confirmed for every target; some devices may have acted. Check their status before trying again".into()));
        }
        match (ok, first_err) {
            (0, Some(e)) => Err(e),
            _ => Ok(response),
        }
    }

    /// Resolve the complete room selection before sending any movement commands.
    async fn dispatch_vacuum_rooms(&self, call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        let invalid = |s: &str| ServiceError::Validation(s.into());
        if call
            .data
            .keys()
            .any(|k| k != "cleaning_area_id" && !runewatt_core::service::TARGET_KEYS.contains(&k.as_str()))
        {
            return Err(invalid("Unsupported room-cleaning field"));
        }
        let rooms: Vec<String> = match call.data.get("cleaning_area_id") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) if a.len() <= 64 => a
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .ok_or_else(|| invalid("Choose rooms to clean"))?,
            _ => return Err(invalid("Choose rooms to clean")),
        };
        if rooms.is_empty() || rooms.iter().any(|id| self.runewatt.registries.areas.get(id).is_none()) {
            return Err(invalid("Choose existing rooms to clean"));
        }
        let targets: HashSet<_> = call.targets().iter().cloned().collect();
        if targets.is_empty() || targets.len() > 64 {
            return Err(invalid("Choose between 1 and 64 vacuums"));
        }
        let mut covered = HashSet::new();
        let mut groups: BTreeMap<String, (Arc<Owner>, Vec<EntityId>, Value, Value)> = BTreeMap::new();
        {
            let owners = self.owners.read();
            for id in targets {
                let owner = owners.get(&id).ok_or_else(|| invalid("A selected vacuum has no provider"))?;
                let entry = self
                    .runewatt
                    .registries
                    .entities
                    .get(&id)
                    .ok_or_else(|| invalid("A selected vacuum is not registered"))?;
                let options = entry
                    .options
                    .get("vacuum")
                    .and_then(Value::as_object)
                    .ok_or_else(|| invalid("Assign vacuum rooms first"))?;
                let options =
                    crate::vacuum_rooms::options(&self.runewatt, &id, options).map_err(ServiceError::Validation)?;
                let map: BTreeMap<_, _> = options["last_seen_segments"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| (s["id"].as_str().unwrap().to_owned(), s["name"].clone()))
                    .collect();
                let mut segments = Vec::new();
                for room in &rooms {
                    if let Some(ids) = options["area_mapping"][room].as_array() {
                        covered.insert(room.clone());
                        for segment in ids {
                            if !segments.contains(segment) {
                                segments.push(segment.clone());
                            }
                        }
                    }
                }
                if !segments.is_empty() {
                    let group = groups
                        .entry(owner.key.clone())
                        .or_insert_with(|| (owner.clone(), vec![], json!({}), json!({})));
                    group.2[id.as_str()] = json!(segments);
                    group.3[id.as_str()] = json!(map);
                    group.1.push(id);
                }
            }
        }
        if rooms.iter().any(|id| !covered.contains(id)) {
            return Err(invalid("A selected room has no vacuum assignment; nothing was sent"));
        }
        let results = join_all(groups.into_values().map(|(owner, ids, segments, maps)| {
            let sub = ServiceCall {
                service: "clean_segments".into(),
                entity_ids: Some(ids.clone()),
                data: json!({"entity_id":ids,"segments_by_entity":segments,"expected_segments_by_entity":maps})
                    .as_object()
                    .unwrap()
                    .clone(),
                ..call.clone()
            };
            async move { tokio::time::timeout(self.deadline, (owner.handler)(sub)).await }
        }))
        .await;
        if results.iter().any(|r| !matches!(r, Ok(Ok(_)))) {
            return Err(ServiceError::Failed("Room cleaning could not be confirmed for every vacuum. Some commands may have arrived; check the vacuums before trying again".into()));
        }
        Ok(None)
    }

    /// Validate all targets before acting. Reads merge complete answers; writes wait for
    /// every owner and never hide a failure behind another owner's success.
    async fn dispatch_todo(&self, mut call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        use runewatt_core::todo::{MAX_ITEMS, MAX_RESPONSE_BYTES, normalize_action, normalize_items};
        let zone: chrono_tz::Tz = self
            .runewatt
            .config
            .read()
            .time_zone
            .parse()
            .map_err(|_| ServiceError::Validation("Invalid home timezone".into()))?;
        normalize_action(&call.service, &mut call.data, &zone)?;
        let read = call.service == "get_items";
        let statuses: Vec<String> = call
            .data
            .get("status")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let targets: HashSet<_> = call.targets().iter().filter(|e| e.domain() == "todo").cloned().collect();
        if targets.is_empty() || targets.len() > 256 {
            return Err(ServiceError::Validation("Select between 1 and 256 to-do lists".into()));
        }
        if call.service == "move_item"
            && (targets.len() != 1
                || targets.iter().any(|id| {
                    self.runewatt.states.get(id).is_none_or(|s| {
                        s.attributes.get("supported_features").and_then(Value::as_u64).unwrap_or(0) & 8 == 0
                    })
                }))
        {
            return Err(ServiceError::Validation("Moving an item needs one list that can reorder its items".into()));
        }
        if call.data.contains_key("expected_revision")
            && targets.iter().any(|id| {
                self.runewatt
                    .states
                    .get(id)
                    .is_none_or(|s| s.attributes.get("supports_revision") != Some(&Value::Bool(true)))
            })
        {
            return Err(ServiceError::Validation("A selected list does not support expected item revisions".into()));
        }
        let mut groups: BTreeMap<String, (Arc<Owner>, Vec<EntityId>)> = BTreeMap::new();
        {
            let owners = self.owners.read();
            for entity in targets {
                let owner = owners
                    .get(&entity)
                    .ok_or_else(|| ServiceError::Failed("A requested to-do list has no provider".into()))?;
                groups.entry(owner.key.clone()).or_insert_with(|| (owner.clone(), vec![])).1.push(entity);
            }
        }
        let mut calls: FuturesUnordered<_> = groups
            .into_values()
            .map(|(owner, entities)| {
                let mut sub = ServiceCall { entity_ids: Some(entities.clone()), ..call.clone() };
                for key in runewatt_core::service::TARGET_KEYS {
                    sub.data.remove(key);
                }
                sub.data.insert("entity_id".into(), json!(entities));
                async move { (entities, tokio::time::timeout(self.deadline, (owner.handler)(sub)).await) }
            })
            .collect();
        let mut result = serde_json::Map::new();
        let (mut bytes, mut count, mut failed) = (0usize, 0usize, false);
        // A change every provider refused as invalid (a stale revision, an unknown item) wasn't
        // made anywhere: say why. Anything else unconfirmed may be half done.
        let (mut applied, mut refused) = (false, None);
        while let Some((entities, answer)) = calls.next().await {
            if !read {
                match answer {
                    Ok(Ok(_)) => applied = true,
                    Ok(Err(ServiceError::Validation(why))) if refused.is_none() => refused = Some(why),
                    Ok(Err(ServiceError::Validation(_))) => {}
                    _ => failed = true,
                }
                continue;
            }
            let answer = answer
                .ok()
                .and_then(Result::ok)
                .flatten()
                .ok_or_else(|| ServiceError::Failed("A to-do provider could not return its items".into()))?;
            bytes = bytes.saturating_add(answer.to_string().len());
            if bytes > MAX_RESPONSE_BYTES {
                return Err(ServiceError::Failed("To-do response exceeds 4 MiB; request fewer lists".into()));
            }
            let entries = answer
                .as_object()
                .filter(|v| v.len() == entities.len())
                .ok_or_else(|| ServiceError::Failed("To-do provider returned unexpected entities".into()))?;
            for entity in entities {
                let items = entries
                    .get(entity.as_str())
                    .and_then(|v| v.get("items"))
                    .ok_or_else(|| ServiceError::Failed("To-do provider omitted a requested list".into()))?;
                count = count.saturating_add(items.as_array().map_or(0, Vec::len));
                if count > MAX_ITEMS {
                    return Err(ServiceError::Failed("To-do response exceeds 10000 items; request fewer lists".into()));
                }
                let list_zone = self
                    .runewatt
                    .states
                    .get(&entity)
                    .and_then(|s| s.attributes.get("time_zone").and_then(Value::as_str).map(str::to_owned))
                    .map(|s| s.parse::<chrono_tz::Tz>())
                    .transpose()
                    .map_err(|_| ServiceError::Failed("To-do provider has an invalid timezone".into()))?
                    .unwrap_or(zone);
                result.insert(entity.to_string(), json!({"items":normalize_items(items, &statuses, &list_zone)?}));
            }
        }
        let some_refused = refused.is_some();
        if let Some(why) = refused
            && !applied
            && !failed
        {
            return Err(ServiceError::Validation(why));
        }
        if failed || some_refused {
            return Err(ServiceError::Failed(
                "To-do changes could not be confirmed. Reload before trying again; some changes may already be applied"
                    .into(),
            ));
        }
        Ok(read.then_some(Value::Object(result)))
    }

    /// Agenda reads must not silently succeed with the last provider's response or with a
    /// partial result. Validate ownership and merge every requested calendar independently.
    async fn dispatch_calendar(&self, mut call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        use runewatt_core::calendar::{CalendarRange, MAX_EVENTS, MAX_RESPONSE_BYTES, normalize_events};
        let zone: chrono_tz::Tz = self
            .runewatt
            .config
            .read()
            .time_zone
            .parse()
            .map_err(|_| ServiceError::Validation("Invalid home timezone".into()))?;
        let range = CalendarRange::from_data(&call.data, runewatt_core::time::now(), &zone)?;
        range.write_data(&mut call.data);
        let targets: HashSet<_> = call.targets().iter().filter(|e| e.domain() == "calendar").cloned().collect();
        if targets.is_empty() || targets.len() > 256 {
            return Err(ServiceError::Validation("Select between 1 and 256 calendars".into()));
        }
        let mut groups: BTreeMap<String, (Arc<Owner>, Vec<EntityId>)> = BTreeMap::new();
        {
            let owners = self.owners.read();
            for entity in targets {
                let owner = owners
                    .get(&entity)
                    .ok_or_else(|| ServiceError::Failed("A requested calendar has no provider".into()))?;
                groups.entry(owner.key.clone()).or_insert_with(|| (owner.clone(), vec![])).1.push(entity);
            }
        }
        let calls = groups.into_values().map(|(owner, entities)| {
            let mut sub = ServiceCall { entity_ids: Some(entities.clone()), ..call.clone() };
            // Owners receive only their own targets, in both representations.
            for key in ["entity_id", "area_id", "device_id", "floor_id", "label_id", "code"] {
                sub.data.remove(key);
            }
            sub.data.insert("entity_id".into(), json!(entities));
            async move {
                let answer = tokio::time::timeout(self.deadline, (owner.handler)(sub)).await;
                (entities, answer)
            }
        });
        let mut result = serde_json::Map::new();
        let mut bytes = 0usize;
        let mut count = 0usize;
        let mut calls: FuturesUnordered<_> = calls.collect();
        while let Some((entities, answer)) = calls.next().await {
            // Provider errors may contain credentials or calendar contents. Keep them out of
            // public service errors and logs; a failure is not an empty schedule.
            let answer = answer
                .ok()
                .and_then(Result::ok)
                .flatten()
                .ok_or_else(|| ServiceError::Failed("A calendar provider could not return events".into()))?;
            bytes = bytes.saturating_add(answer.to_string().len());
            if bytes > MAX_RESPONSE_BYTES {
                return Err(ServiceError::Failed("Calendar response exceeds 4 MiB; request a shorter range".into()));
            }
            let entries = answer
                .as_object()
                .filter(|v| v.len() == entities.len())
                .ok_or_else(|| ServiceError::Failed("Calendar provider returned unexpected entities".into()))?;
            for entity in entities {
                let events = entries
                    .get(entity.as_str())
                    .and_then(|v| v.get("events"))
                    .ok_or_else(|| ServiceError::Failed("Calendar provider omitted a requested calendar".into()))?;
                count = count.saturating_add(events.as_array().map_or(0, Vec::len));
                if count > MAX_EVENTS {
                    return Err(ServiceError::Failed(
                        "Calendar response exceeds 10000 events; request a shorter range".into(),
                    ));
                }
                let calendar_zone = self
                    .runewatt
                    .states
                    .get(&entity)
                    .and_then(|s| s.attributes.get("time_zone").and_then(Value::as_str).map(str::to_owned))
                    .map(|s| s.parse::<chrono_tz::Tz>())
                    .transpose()
                    .map_err(|_| ServiceError::Failed("Calendar provider has an invalid timezone".into()))?
                    .unwrap_or(zone);
                let events = normalize_events(events, range, &calendar_zone)?;
                result.insert(entity.to_string(), json!({"events":events}));
            }
        }
        Ok(Some(Value::Object(result)))
    }
}
