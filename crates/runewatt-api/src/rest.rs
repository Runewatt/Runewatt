//! HA-compatible REST API (`/api/...`), declared as [`RouteSpec`]s.
//!
//! Limited tokens see only the entities their `states:read` globs match: unreadable entities
//! are filtered from lists and answer 404 when asked for directly (never 403, which would
//! confirm they exist).

use crate::routes::RouteSpec;
use crate::scope::{Need, ScopeSet};
use crate::{Admin, AppState, Authed};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post};
use runewatt_core::event::event_types::STATE_CHANGED;
use runewatt_core::{Attributes, EntityId, ServiceError, SetStateOptions};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const STATE: &str = "#/components/schemas/State";

fn state_ref() -> Value {
    json!({"$ref": STATE})
}

fn states_list() -> Value {
    json!({"type": "array", "items": state_ref()})
}

/// JSON Schema of a state object (shared component).
pub fn state_schema() -> Value {
    json!({
        "type": "object",
        "description": "An entity's state, exactly as Home Assistant serializes it.",
        "required": ["entity_id", "state", "attributes", "last_changed", "last_reported", "last_updated", "context"],
        "properties": {
            "entity_id": {"type": "string", "example": "light.kitchen"},
            "state": {"type": "string", "example": "on"},
            "attributes": {"type": "object", "additionalProperties": true},
            "last_changed": {"type": "string", "format": "date-time"},
            "last_reported": {"type": "string", "format": "date-time"},
            "last_updated": {"type": "string", "format": "date-time"},
            "context": {"$ref": "#/components/schemas/Context"}
        }
    })
}

pub fn context_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": {"type": "string"},
            "parent_id": {"type": ["string", "null"]},
            "user_id": {"type": ["string", "null"]}
        }
    })
}

fn message_schema() -> Value {
    json!({"type": "object", "properties": {"message": {"type": "string"}}})
}

pub fn routes() -> Vec<RouteSpec> {
    let with_state = |r: RouteSpec| r.schema("State", state_schema()).schema("Context", context_schema());
    vec![
        RouteSpec::get("/api/", "api_status", "config", Need::Authenticated, "Check that the API is running", || get(api_status))
            .response(message_schema()),
        RouteSpec::get("/api/config", "get_config", "config", Need::ConfigRead, "Server configuration (name, location, units, version, components)", || get(get_config))
            .response(json!({"type": "object", "additionalProperties": true})),
        RouteSpec::get("/api/core/state", "get_core_state", "config", Need::Authenticated, "Run state of the server", || get(core_state))
            .response(json!({"type": "object", "properties": {"state": {"type": "string", "example": "RUNNING"}}})),
        with_state(
            RouteSpec::get("/api/states", "get_states", "states", Need::StatesRead, "All states the token may read", || get(get_states))
                .describe("Entities outside the token's states:read globs are omitted.")
                .response(states_list()),
        ),
        RouteSpec::get("/api/calendars", "get_calendars", "calendars", Need::StatesRead, "Calendars the token may read", || get(get_calendars))
            .response(json!({"type":"array","items":{"type":"object","properties":{"entity_id":{"type":"string"},"name":{"type":"string"}}}})),
        RouteSpec::get("/api/calendars/{entity_id}", "get_calendar_events", "calendars", Need::StatesRead, "Calendar events in a date range", || get(get_calendar_events))
            .path_param("entity_id", "Calendar entity ID")
            .query("start", true, "Inclusive range start with UTC offset", json!({"type":"string","format":"date-time"}))
            .query("end", true, "Exclusive range end with UTC offset", json!({"type":"string","format":"date-time"}))
            .describe("Maximum range: 366 days. Unreadable calendars return 404; unavailable providers return 503. Requires only states:read for this calendar.")
            .response(json!({"type":"array","items":{"type":"object","additionalProperties":true}})),
        with_state(
            RouteSpec::get("/api/states/{entity_id}", "get_state", "states", Need::StatesRead, "One entity's state", || get(get_state))
                .path_param("entity_id", "Entity id, e.g. light.kitchen")
                .describe("404 if the entity doesn't exist or the token may not read it.")
                .response(state_ref()),
        ),
        with_state(
            RouteSpec::post("/api/states/{entity_id}", "set_state", "states", Need::Admin, "Create or overwrite a state (does not control the device)", || post(post_state))
                .path_param("entity_id", "Entity id")
                .body(json!({
                    "type": "object", "required": ["state"],
                    "properties": {"state": {"type": "string"}, "attributes": {"type": "object"}, "force_update": {"type": "boolean"}}
                }))
                .response(state_ref()),
        ),
        RouteSpec::delete("/api/states/{entity_id}", "delete_state", "states", Need::Admin, "Remove a state (does not remove the device)", || delete(delete_state))
            .path_param("entity_id", "Entity id")
            .response(message_schema()),
        RouteSpec::get("/api/services", "get_services", "services", Need::ConfigRead, "Every registered service (action), by domain", || get(get_services))
            .response(json!({"type": "array", "items": {"type": "object", "properties": {"domain": {"type": "string"}, "services": {"type": "object"}}}})),
        with_state(
            RouteSpec::post("/api/services/{domain}/{service}", "call_service", "services", Need::ServicesCall, "Call a service (action), e.g. light.turn_on", || post(call_service))
                .path_param("domain", "Service domain, e.g. light")
                .path_param("service", "Service name, e.g. turn_on")
                .query("return_response", false, "Include the service's response data", json!({"type": "boolean"}))
                .describe(
                    "The body is the service data, e.g. {\"entity_id\": \"light.kitchen\", \"brightness_pct\": 40}. \
                     Needs services:call for the domain or service, and every targeted entity (including \
                     entities reached through area_id / device_id / \"all\") must be readable by the token.",
                )
                .body(json!({"type": "object", "additionalProperties": true}))
                .response(json!({"oneOf": [states_list(), {"type": "object", "properties": {"changed_states": states_list(), "service_response": {"type": "object"}}}]})),
        ),
        RouteSpec::get("/api/events", "get_events", "events", Need::ConfigRead, "Event types with listener counts", || get(get_events))
            .response(json!({"type": "array", "items": {"type": "object", "properties": {"event": {"type": "string"}, "listener_count": {"type": "integer"}}}})),
        RouteSpec::post("/api/events/{event_type}", "fire_event", "events", Need::EventsFire, "Fire an event", || post(fire_event))
            .path_param("event_type", "Event type (max 64 chars); state_changed is refused")
            .body(json!({"type": "object", "additionalProperties": true}))
            .response(message_schema()),
    ]
}

/// Registries over REST (so agents can reach them through MCP `read_api`).
pub fn registry_routes() -> Vec<RouteSpec> {
    let arr = json!({"type": "array", "items": {"type": "object", "additionalProperties": true}});
    vec![
        RouteSpec::get(
            "/api/runewatt/registries/entities",
            "list_entity_registry",
            "registries",
            Need::Browse,
            "Entity registry entries",
            || get(reg_entities),
        )
        .describe("Filtered to entities the token may read, unless it holds registry:read.")
        .response(arr.clone()),
        RouteSpec::get(
            "/api/runewatt/registries/devices",
            "list_device_registry",
            "registries",
            Need::Browse,
            "Devices",
            || get(reg_devices),
        )
        .describe("Devices with at least one readable entity, or all with registry:read.")
        .response(arr.clone()),
        RouteSpec::get(
            "/api/runewatt/registries/areas",
            "list_area_registry",
            "registries",
            Need::Browse,
            "Areas (rooms)",
            || get(reg_areas),
        )
        .response(arr.clone()),
        RouteSpec::get(
            "/api/runewatt/registries/floors",
            "list_floor_registry",
            "registries",
            Need::Browse,
            "Floors",
            || get(reg_floors),
        )
        .describe("Floors of the visible areas, or all with registry:read.")
        .response(arr.clone()),
        RouteSpec::get(
            "/api/runewatt/registries/labels",
            "list_label_registry",
            "registries",
            Need::Browse,
            "Labels",
            || get(reg_labels),
        )
        .describe("Labels on readable entities, their devices and areas, or all with registry:read.")
        .response(arr),
    ]
}

async fn reg_entities(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    Json(crate::ws::entity_registry_json(&s.runewatt, &p.scopes))
}

async fn reg_devices(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    Json(crate::ws::device_registry_json(&s.runewatt, &p.scopes))
}

async fn reg_areas(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    Json(crate::ws::area_registry_json(&s.runewatt, &p.scopes))
}

async fn reg_floors(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    Json(crate::ws::floor_registry_json(&s.runewatt, &p.scopes))
}

async fn reg_labels(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    Json(crate::ws::label_registry_json(&s.runewatt, &p.scopes))
}

/// Unknown `/api/...` paths still require a token (and answer 404).
pub fn catch_all() -> Vec<RouteSpec> {
    vec![
        RouteSpec::get("/api/{*rest}", "not_found_get", "meta", Need::Authenticated, "Not found", || get(not_found))
            .hidden(),
        RouteSpec::post("/api/{*rest}", "not_found_post", "meta", Need::Authenticated, "Not found", || post(not_found))
            .hidden(),
        RouteSpec::delete("/api/{*rest}", "not_found_delete", "meta", Need::Authenticated, "Not found", || {
            delete(not_found)
        })
        .hidden(),
    ]
}

/// `{"message": msg}` with a status code — HA's standard REST error/info body.
pub fn message(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({"message": msg.into()}))).into_response()
}

async fn not_found(_: Authed) -> Response {
    message(StatusCode::NOT_FOUND, "Not found.")
}

async fn api_status(_: Authed) -> Json<Value> {
    Json(json!({"message": "API running."}))
}

async fn get_config(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    let cfg = s.runewatt.config_json();
    Json(if p.scopes.is_share() { share_config(cfg) } else { cfg })
}

/// The configuration a share link sees: what the dashboard needs to render, never the home's
/// location, URLs or directories.
pub(crate) fn share_config(cfg: Value) -> Value {
    const KEEP: &[&str] = &[
        "location_name",
        "unit_system",
        "time_zone",
        "language",
        "country",
        "currency",
        "version",
        "state",
        "safe_mode",
        "recovery_mode",
    ];
    match cfg {
        Value::Object(m) => Value::Object(m.into_iter().filter(|(k, _)| KEEP.contains(&k.as_str())).collect()),
        other => other,
    }
}

/// The services (by domain) a token may see: all, or for a share link only those it may call.
pub(crate) fn visible_services(h: &runewatt_core::Runewatt, scopes: &ScopeSet) -> Value {
    let mut svc = h.services.as_json();
    if !scopes.is_share() {
        return svc;
    }
    let Some(g) = scopes.share() else { return json!({}) };
    if let Some(map) = svc.as_object_mut() {
        map.retain(|domain, services| match services.as_object_mut() {
            Some(m) => {
                m.retain(|s, _| g.calls.contains_key(&format!("{domain}.{s}")));
                !m.is_empty()
            }
            None => false,
        });
    }
    svc
}

async fn core_state(_: Authed, State(s): State<AppState>) -> Json<Value> {
    Json(
        json!({"state": s.runewatt.run_state(), "recorder_state": {"migration_in_progress": false, "migration_is_live": false}}),
    )
}

async fn get_states(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    let all = s.runewatt.states.all();
    Json(json!(
        all.iter().filter(|st| p.scopes.can_read_entity(st.entity_id.as_str())).map(|s| &**s).collect::<Vec<_>>()
    ))
}

async fn get_calendars(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    let mut calendars: Vec<_> = s.runewatt.states.all_in_domain("calendar").into_iter()
        .filter(|state| p.scopes.can_read_entity(state.entity_id.as_str()))
        .map(|state| json!({"entity_id":state.entity_id,"name":state.attributes.get("friendly_name").and_then(Value::as_str).unwrap_or(state.entity_id.as_str())}))
        .collect();
    calendars.sort_by(|a, b| a["entity_id"].as_str().cmp(&b["entity_id"].as_str()));
    Json(json!(calendars))
}

async fn get_calendar_events(
    Authed(p): Authed,
    State(s): State<AppState>,
    Path(entity_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    use runewatt_core::calendar::{CalendarRange, rest_event};
    if !p.scopes.can_read_entity(&entity_id)
        || !s.runewatt.states.get_str(&entity_id).is_some_and(|s| s.entity_id.domain() == "calendar")
    {
        return message(StatusCode::NOT_FOUND, "Calendar not found.");
    }
    let parse = |key| {
        query.get(key).and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok()).map(|v| v.with_timezone(&chrono::Utc))
    };
    let (Some(start), Some(end)) = (parse("start"), parse("end")) else {
        return message(StatusCode::BAD_REQUEST, "start and end must be timestamps with UTC offsets.");
    };
    let range = match CalendarRange::new(start, end) {
        Ok(range) => range,
        Err(e) => return message(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let mut data = Map::new();
    range.write_data(&mut data);
    data.insert("entity_id".into(), json!(entity_id));
    match s.runewatt.services.call("calendar", "get_events", data, None, s.activity.context(&p), true).await {
        Ok(Some(value)) => match value.get(&entity_id).and_then(|v| v.get("events")).and_then(Value::as_array) {
            Some(events) => Json(json!(events.iter().cloned().map(rest_event).collect::<Vec<_>>())).into_response(),
            None => message(StatusCode::SERVICE_UNAVAILABLE, "Calendar provider could not return events."),
        },
        _ => message(StatusCode::SERVICE_UNAVAILABLE, "Calendar provider could not return events."),
    }
}

async fn get_state(Authed(p): Authed, State(s): State<AppState>, Path(entity_id): Path<String>) -> Response {
    if !p.scopes.can_read_entity(&entity_id) {
        return message(StatusCode::NOT_FOUND, "Entity not found.");
    }
    match s.runewatt.states.get_str(&entity_id) {
        Some(st) => Json(&*st).into_response(),
        None => message(StatusCode::NOT_FOUND, "Entity not found."),
    }
}

/// Parse an optional JSON-object body. On error, returns the HA error message.
fn parse_body(body: &Bytes) -> Result<Map<String, Value>, &'static str> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err("Event data should be a JSON object"),
        Err(_) => Err("Invalid JSON specified."),
    }
}

async fn post_state(
    Admin(p): Admin,
    State(s): State<AppState>,
    Path(entity_id): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(entity_id) = EntityId::new(&entity_id) else {
        return message(StatusCode::BAD_REQUEST, "Invalid entity ID specified.");
    };
    let Ok(Value::Object(data)) = serde_json::from_slice::<Value>(&body) else {
        return message(StatusCode::BAD_REQUEST, "Invalid JSON specified.");
    };
    let Some(new_state) = data.get("state") else {
        return message(StatusCode::BAD_REQUEST, "No state specified.");
    };
    let new_state = match new_state {
        Value::String(s) => s.clone(),
        Value::Null => return message(StatusCode::BAD_REQUEST, "No state specified."),
        other => other.to_string(),
    };
    let attributes: Attributes = match data.get("attributes") {
        None | Some(Value::Null) => Attributes::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return message(StatusCode::BAD_REQUEST, "Invalid JSON specified."),
    };
    let force_update = data.get("force_update").and_then(Value::as_bool).unwrap_or(false);
    let is_new = !s.runewatt.states.contains(&entity_id);
    let opts = SetStateOptions { force_update, context: Some(s.activity.context(&p)) };
    match s.runewatt.states.set(entity_id.clone(), new_state, attributes, opts) {
        Ok(st) => {
            let mut headers = HeaderMap::new();
            let status = if is_new {
                if let Ok(v) = format!("/api/states/{entity_id}").parse() {
                    headers.insert(header::LOCATION, v);
                }
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            (status, headers, Json(&*st)).into_response()
        }
        Err(e) => message(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn delete_state(Admin(p): Admin, State(s): State<AppState>, Path(entity_id): Path<String>) -> Response {
    let Ok(entity_id) = EntityId::new(&entity_id) else {
        return message(StatusCode::NOT_FOUND, "Entity not found.");
    };
    match s.runewatt.states.remove(&entity_id, Some(s.activity.context(&p))) {
        Some(_) => message(StatusCode::OK, "Entity removed."),
        None => message(StatusCode::NOT_FOUND, "Entity not found."),
    }
}

async fn get_services(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    let all = visible_services(&s.runewatt, &p.scopes);
    let list: Vec<Value> = all
        .as_object()
        .map(|m| m.iter().map(|(d, svcs)| json!({"domain": d, "services": svcs})).collect())
        .unwrap_or_default();
    Json(Value::Array(list))
}

/// Why a limited token may not make a service call, if it may not.
///
/// The token needs `services:call` for the domain/service, and every entity the call targets
/// — explicitly, or through `area_id` / `device_id` / `entity_id: all` — must be readable.
/// (Otherwise a "lights in the kitchen" token could reach a lock via its area.)
pub fn check_service_call(
    runewatt: &runewatt_core::Runewatt,
    scopes: &ScopeSet,
    domain: &str,
    service: &str,
    data: &Map<String, Value>,
    target: Option<&Map<String, Value>>,
) -> Result<(), ServiceError> {
    check_service_call_pin(runewatt, scopes, domain, service, data, target, false)
}

/// What a share link's call needs: allowed, the link's PIN, or refused. `None` for other tokens.
pub fn share_verdict(
    runewatt: &runewatt_core::Runewatt,
    scopes: &ScopeSet,
    domain: &str,
    service: &str,
    data: &Map<String, Value>,
    target: Option<&Map<String, Value>>,
) -> Option<crate::scope::ShareVerdict> {
    use crate::scope::ShareVerdict;
    let grant = scopes.share()?;
    let (domain, service) = (domain.to_lowercase(), service.to_lowercase());
    let mut merged = data.clone();
    if let Some(t) = target {
        for (k, v) in t {
            merged.insert(k.clone(), v.clone());
        }
    }
    // Explicit entity ids only: no areas, devices, labels or `all`.
    let indirect =
        ["area_id", "device_id", "floor_id", "label_id"].iter().any(|k| merged.get(*k).is_some_and(|v| !v.is_null()));
    // `entity_id: all` would quietly grow with the home.
    let all = match merged.get("entity_id") {
        Some(Value::String(e)) => e == "all",
        Some(Value::Array(a)) => a.iter().any(|e| e == "all"),
        _ => false,
    };
    if indirect || all {
        return Some(ShareVerdict::Refused);
    }
    let ids: Vec<String> = match runewatt.services.resolve_targets(&domain, &merged) {
        Ok(Some(ids)) => ids.iter().map(ToString::to_string).collect(),
        _ => return Some(ShareVerdict::Refused),
    };
    Some(grant.verdict(&format!("{domain}.{service}"), &ids))
}

/// [`check_service_call`], with `pin_ok` when a share link's PIN was checked for this call.
pub fn check_service_call_pin(
    runewatt: &runewatt_core::Runewatt,
    scopes: &ScopeSet,
    domain: &str,
    service: &str,
    data: &Map<String, Value>,
    target: Option<&Map<String, Value>>,
    pin_ok: bool,
) -> Result<(), ServiceError> {
    // `tts.speak` plays on the media players it names, which aren't its target.
    if domain.eq_ignore_ascii_case("tts") && service.eq_ignore_ascii_case("speak") && !scopes.is_admin() {
        speak_players_allowed(scopes, data)?;
    }
    // `conversation.process` acts with voice's limits on whatever its sentence names, so only a
    // token that can read every entity may call it: not one limited to a few, a share link or
    // a code card. Such tokens use `conversation/process`, which applies their scopes.
    if domain.eq_ignore_ascii_case("conversation")
        && service.eq_ignore_ascii_case("process")
        && !scopes.is_admin()
        && (!scopes.reads_all_entities() || scopes.is_card() || scopes.is_share())
    {
        return Err(ServiceError::Unauthorized);
    }
    // Share links: exactly the (service, entity) pairs their dashboard offers.
    if let Some(v) = share_verdict(runewatt, scopes, domain, service, data, target) {
        use crate::scope::ShareVerdict;
        return match v {
            ShareVerdict::Allowed => Ok(()),
            ShareVerdict::NeedsPin if pin_ok => Ok(()),
            _ => Err(ServiceError::Unauthorized),
        };
    }
    if scopes.is_share() {
        return Err(ServiceError::Unauthorized);
    }
    if scopes.is_admin() {
        return Ok(());
    }
    let (domain, service) = (domain.to_lowercase(), service.to_lowercase());
    if !scopes.can_call(&domain, &service) {
        return Err(ServiceError::Unauthorized);
    }
    let mut merged = data.clone();
    if let Some(t) = target {
        for (k, v) in t {
            merged.insert(k.clone(), v.clone());
        }
    }
    // Tokens that can't read every entity must name their targets. Area / device / floor /
    // label / `all` targets are refused outright, whatever they contain, so the answer can't be
    // used as an oracle for which rooms hold entities the token can't see.
    if !scopes.reads_all_entities() || scopes.is_card() {
        let indirect = ["area_id", "device_id", "floor_id", "label_id"]
            .iter()
            .any(|k| merged.get(*k).is_some_and(|v| !v.is_null()));
        let all = match merged.get("entity_id") {
            Some(Value::String(s)) => {
                s.split(',').any(|e| matches!(e.trim().to_ascii_lowercase().as_str(), "all" | "none"))
            }
            Some(Value::Array(a)) => a
                .iter()
                .any(|e| e.as_str().is_some_and(|e| matches!(e.trim().to_ascii_lowercase().as_str(), "all" | "none"))),
            _ => false,
        };
        if indirect || all {
            return Err(ServiceError::Unauthorized);
        }
    }
    if domain == "scene" && matches!(service.as_str(), "apply" | "create") {
        scene_entities_allowed(runewatt, scopes, &merged)?;
    }
    if domain == "scene" && service == "create" {
        replaced_scene_allowed(runewatt, scopes, &merged)?;
    }
    if domain == "media_player" && service == "join" {
        group_members_allowed(scopes, &merged)?;
    }
    // A code card names its targets, in the call's own domain, and none that guards the home.
    if scopes.is_card() {
        let ids: Vec<String> = match runewatt.services.resolve_targets(&domain, &merged) {
            Ok(Some(ids)) => ids.iter().map(ToString::to_string).collect(),
            _ => Vec::new(),
        };
        if !crate::card::call_allowed(runewatt, &domain, &service, &ids) {
            tracing::info!(%domain, %service, "service call refused: not a call a code card may make");
            return Err(ServiceError::Unauthorized);
        }
    }
    match runewatt.services.resolve_targets(&domain, &merged) {
        Ok(Some(ids)) => {
            if let Some(bad) = ids.iter().find(|e| !scopes.can_read_entity(e.as_str())) {
                tracing::info!(entity = %bad, %domain, %service, "service call refused: target not readable by this token");
                return Err(ServiceError::Unauthorized);
            }
            Ok(())
        }
        Ok(None) => Ok(()),
        // Let the real call report validation problems (same message as without scopes).
        Err(_) => Ok(()),
    }
}

/// `scene.apply` and `scene.create` change the entities named in their data, not a target: the
/// token must be able to read each and to make every call setting it takes (for a snapshot, the
/// calls that would put it back as it is now, since anyone allowed the scene can apply it).
/// Entries that can't be applied are left for the call itself to report.
/// `tts.speak`'s players: each one readable, and `media_player.play_media` callable.
fn speak_players_allowed(scopes: &ScopeSet, data: &Map<String, Value>) -> Result<(), ServiceError> {
    let players: Vec<&str> = match data.get("media_player_entity_id") {
        Some(Value::String(s)) => s.split(',').map(str::trim).collect(),
        Some(Value::Array(a)) => a.iter().map(|v| v.as_str().unwrap_or("").trim()).collect(),
        _ => Vec::new(),
    };
    let allowed = |p: &&str| {
        !matches!(p.to_ascii_lowercase().as_str(), "all" | "none" | "")
            && scopes.can_read_entity(p)
            && scopes.can_call("media_player", "play_media")
    };
    if let Some(bad) = players.iter().find(|p| !allowed(p)) {
        tracing::info!(player = %bad, "tts.speak refused: this token can't play on it");
        return Err(ServiceError::Unauthorized);
    }
    Ok(())
}

/// `media_player.join` acts on the players it groups in, which aren't its target: each must be
/// one the token may read, so a token can't pull a speaker it can't see into its group.
fn group_members_allowed(scopes: &ScopeSet, data: &Map<String, Value>) -> Result<(), ServiceError> {
    let members: Vec<&str> = match data.get("group_members") {
        Some(Value::String(s)) => s.split(',').map(str::trim).collect(),
        Some(Value::Array(a)) => a.iter().map(|v| v.as_str().unwrap_or("").trim()).collect(),
        _ => Vec::new(),
    };
    let allowed =
        |m: &&str| !matches!(m.to_ascii_lowercase().as_str(), "all" | "none" | "") && scopes.can_read_entity(m);
    if let Some(bad) = members.iter().find(|m| !allowed(m)) {
        tracing::info!(player = %bad, "media_player.join refused: this token can't read a player it groups");
        return Err(ServiceError::Unauthorized);
    }
    Ok(())
}

fn scene_entities_allowed(
    runewatt: &runewatt_core::Runewatt,
    scopes: &ScopeSet,
    data: &Map<String, Value>,
) -> Result<(), ServiceError> {
    use runewatt_core::reproduce;
    let allowed = |eid: &str, calls: &[&str]| {
        let domain = eid.split_once('.').map_or("", |(d, _)| d);
        scopes.can_read_entity(eid) && calls.iter().all(|s| scopes.can_call(domain, s))
    };
    if let Some(m) = data.get("entities").and_then(Value::as_object) {
        for (eid, v) in m {
            let calls: Vec<&str> = reproduce::parse_target(v)
                .and_then(|t| reproduce::calls(eid, &t))
                .map(|c| c.into_iter().map(|(s, _)| s).collect())
                .unwrap_or_default();
            if !allowed(eid, &calls) {
                tracing::info!(entity = %eid, "scene call refused: this token can't set it");
                return Err(ServiceError::Unauthorized);
            }
        }
    }
    let snapshot: Vec<String> = match data.get("snapshot_entities") {
        Some(Value::String(s)) => s.split(',').map(|x| x.trim().to_owned()).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    };
    for eid in snapshot {
        let calls: Vec<&str> = match runewatt.states.get_str(&eid) {
            Some(s) => reproduce::parse_target(&reproduce::capture(&eid, &s.state, &s.attributes))
                .and_then(|t| reproduce::calls(&eid, &t))
                .map(|c| c.into_iter().map(|(s, _)| s).collect())
                .unwrap_or_default(),
            None => Vec::new(),
        };
        if !allowed(&eid, &calls) {
            tracing::info!(entity = %eid, "scene snapshot refused: this token can't set it");
            return Err(ServiceError::Unauthorized);
        }
    }
    Ok(())
}

/// `scene.create` over a scene an earlier `scene.create` made replaces it, and whatever turns
/// that scene on then sets the new entities. The token must be able to read the scene and
/// everything in it, so one token can't take over a scene another made from things it can't see
/// (v0.4 review).
fn replaced_scene_allowed(
    runewatt: &runewatt_core::Runewatt,
    scopes: &ScopeSet,
    data: &Map<String, Value>,
) -> Result<(), ServiceError> {
    let Some(id) = data.get("scene_id").and_then(Value::as_str) else { return Ok(()) };
    let eid = format!("scene.{id}");
    let Some(existing) = runewatt.states.get_str(&eid) else { return Ok(()) };
    let members = existing.attributes.get("entity_id").and_then(Value::as_array);
    let unreadable = !scopes.can_read_entity(&eid)
        || members.is_some_and(|m| m.iter().any(|e| e.as_str().is_none_or(|e| !scopes.can_read_entity(e))));
    if unreadable {
        tracing::info!(scene = %eid, "scene.create refused: this token can't read the scene it would replace");
        return Err(ServiceError::Unauthorized);
    }
    Ok(())
}

#[derive(Deserialize)]
struct CallQuery {
    return_response: Option<String>,
}

async fn call_service(
    Authed(p): Authed,
    State(s): State<AppState>,
    Path((domain, service)): Path<(String, String)>,
    Query(q): Query<CallQuery>,
    body: Bytes,
) -> Response {
    let Ok(data) = parse_body(&body) else { return message(StatusCode::BAD_REQUEST, "Data should be valid JSON.") };
    if let Err(e) = check_service_call(&s.runewatt, &p.scopes, &domain, &service, &data, None) {
        return message(
            StatusCode::UNAUTHORIZED,
            format!("{e}: this token may not call {domain}.{service} on these targets"),
        );
    }
    // `?return_response` (present, any value except explicit false) asks for the response.
    let return_response = q.return_response.is_some_and(|v| !matches!(v.as_str(), "false" | "0"));
    let context = s.activity.context(&p);
    let mut changes = s.runewatt.bus.subscribe(Some(STATE_CHANGED));
    let result = s.runewatt.services.call(&domain, &service, data, None, context.clone(), return_response).await;

    let mut changed_states = Vec::new();
    while let Some(ev) = changes.try_recv() {
        let visible = ev.data["entity_id"].as_str().is_some_and(|e| p.scopes.can_read_entity(e));
        if ev.context.id == context.id && !ev.data["new_state"].is_null() && visible {
            changed_states.push(ev.data["new_state"].clone());
        }
    }
    match result {
        Ok(resp) if return_response => {
            Json(json!({"changed_states": changed_states, "service_response": resp.unwrap_or(json!({}))}))
                .into_response()
        }
        Ok(_) => Json(Value::Array(changed_states)).into_response(),
        Err(e @ ServiceError::Failed(_)) => message(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e @ ServiceError::Unauthorized) => message(StatusCode::UNAUTHORIZED, e.to_string()),
        Err(e @ ServiceError::NotFound { .. }) => message(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => message(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn get_events(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    if p.scopes.is_share() {
        return Json(json!([]));
    }
    let listeners: HashMap<String, usize> = s.runewatt.bus.listeners();
    let mut v: Vec<_> = listeners.into_iter().collect();
    v.sort();
    Json(json!(v.into_iter().map(|(e, n)| json!({"event": e, "listener_count": n})).collect::<Vec<_>>()))
}

async fn fire_event(
    Authed(p): Authed,
    State(s): State<AppState>,
    Path(event_type): Path<String>,
    body: Bytes,
) -> Response {
    if event_type.is_empty() || event_type.len() > 64 {
        return message(StatusCode::BAD_REQUEST, "Invalid event type.");
    }
    if !p.scopes.can_fire(&event_type) {
        return message(StatusCode::UNAUTHORIZED, format!("Unauthorized: this token may not fire {event_type}"));
    }
    if event_type == runewatt_core::device_triggers::EVENT {
        return message(StatusCode::BAD_REQUEST, "Device triggers must come from a registered device.");
    }
    if event_type == STATE_CHANGED {
        // Spoofed state_changed events would desynchronize every state subscriber.
        return message(StatusCode::BAD_REQUEST, "Firing state_changed is not allowed; use /api/states.");
    }
    let data = match parse_body(&body) {
        Ok(d) => d,
        Err(m) => return message(StatusCode::BAD_REQUEST, m),
    };
    s.runewatt.bus.fire(event_type.clone(), Value::Object(data), s.activity.context(&p));
    message(StatusCode::OK, format!("Event {event_type} fired."))
}

#[cfg(test)]
mod speak_tests {
    use super::*;

    fn data(players: Value) -> Map<String, Value> {
        json!({"message": "hi", "media_player_entity_id": players}).as_object().cloned().unwrap()
    }

    #[test]
    fn speaking_needs_the_players_too() {
        let some =
            ScopeSet::parse_all(&["services:call:tts.speak", "states:read:media_player.kitchen", "states:read:tts.*"])
                .unwrap();
        // Readable, but play_media isn't granted.
        assert!(speak_players_allowed(&some, &data(json!("media_player.kitchen"))).is_err());
        let more = ScopeSet::parse_all(&[
            "services:call:tts.speak",
            "services:call:media_player.play_media",
            "states:read:media_player.kitchen",
        ])
        .unwrap();
        assert!(speak_players_allowed(&more, &data(json!("media_player.kitchen"))).is_ok());
        assert!(speak_players_allowed(&more, &data(json!(["media_player.kitchen", "media_player.den"]))).is_err());
        assert!(speak_players_allowed(&more, &data(json!("media_player.kitchen, all"))).is_err());
    }

    #[test]
    fn joining_needs_every_member_readable() {
        let rw = runewatt_core::Runewatt::new_in_memory();
        let scopes =
            ScopeSet::parse_all(&["services:call:media_player.join", "states:read:media_player.kitchen*"]).unwrap();
        let call = |members: Value| {
            let data = json!({"entity_id": "media_player.kitchen", "group_members": members});
            check_service_call(&rw, &scopes, "media_player", "join", data.as_object().unwrap(), None)
        };
        assert!(call(json!(["media_player.kitchen_2"])).is_ok());
        assert!(call(json!("media_player.kitchen_2")).is_ok());
        assert!(call(json!(["media_player.kitchen_2", "media_player.den"])).is_err());
        assert!(call(json!("media_player.kitchen_2, media_player.den")).is_err());
        assert!(call(json!(["all"])).is_err());
        let all = ScopeSet::parse_all(&["services:call:media_player.join", "states:read:*"]).unwrap();
        let data = json!({"entity_id": "media_player.kitchen", "group_members": ["media_player.den"]});
        assert!(check_service_call(&rw, &all, "media_player", "join", data.as_object().unwrap(), None).is_ok());
    }

    /// `conversation.process` acts on whatever its sentence names, so a token limited to some
    /// entities can't call it, though one that reads them all can.
    #[test]
    fn processing_a_sentence_needs_every_entity() {
        let rw = runewatt_core::Runewatt::new_in_memory();
        let text = json!({"text": "unlock the front door"}).as_object().cloned().unwrap();
        let some = ScopeSet::parse_all(&["services:call:*", "states:read:light.*"]).unwrap();
        assert!(check_service_call(&rw, &some, "conversation", "process", &text, None).is_err());
        let all = ScopeSet::parse_all(&["services:call:*", "states:read:*"]).unwrap();
        assert!(check_service_call(&rw, &all, "conversation", "process", &text, None).is_ok());
    }
}
