//! `GET /api/openapi.json` — OpenAPI 3.1, generated from the declared [`RouteSpec`]s and
//! WebSocket [`crate::ext::WsCommandSpec`]s (docs/contracts/v0.3-api.md §2).

use crate::routes::RouteSpec;
use crate::scope::Need;
use crate::{AppState, Authed};
use axum::extract::State;
use axum::response::Json;
use axum::routing::get;
use serde_json::{Map, Value, json};

/// Areas (OpenAPI tags) in display order, with one-line descriptions.
pub const AREAS: &[(&str, &str)] = &[
    ("states", "Read entity states, and (admin) write raw states."),
    ("services", "List and call services (actions) such as light.turn_on."),
    ("events", "Event types on the bus; fire events."),
    ("config", "Server status and configuration."),
    ("history", "Past states of entities, and who changed what (the activity log)."),
    ("automations", "Automations: check them, dry-run them, save, turn on, run, and read their traces."),
    ("registries", "Entities, devices and areas (rooms)."),
    ("plugins", "Installed integrations (sandboxed WebAssembly plugins)."),
    (
        "network",
        "Every host on the local network, a closer look at one, and single test requests to it, for working out how to support a device.",
    ),
    ("dashboards", "Dashboards and their themes."),
    ("tokens", "Scoped access tokens."),
    ("meta", "The API description, the WebSocket and MCP endpoints."),
];

pub fn area_description(tag: &str) -> &'static str {
    AREAS.iter().find(|(t, _)| *t == tag).map(|(_, d)| *d).unwrap_or("")
}

pub fn routes() -> Vec<RouteSpec> {
    vec![
        RouteSpec::get(
            "/api/openapi.json",
            "get_openapi",
            "meta",
            Need::Authenticated,
            "This API description (OpenAPI 3.1)",
            || get(openapi),
        )
        .response(json!({"type": "object"}))
        .not_for_agents(),
    ]
}

async fn openapi(_: Authed, State(s): State<AppState>) -> Json<Value> {
    Json(document(&s))
}

/// One operation object.
pub fn operation(r: &RouteSpec) -> Value {
    let mut op = Map::new();
    op.insert("operationId".into(), json!(r.operation_id));
    op.insert("summary".into(), json!(r.summary));
    if let Some(d) = &r.description {
        op.insert("description".into(), json!(d));
    }
    op.insert("tags".into(), json!([r.tag]));
    let params: Vec<Value> = r
        .params
        .iter()
        .map(|p| {
            let mut v = json!({"name": p.name, "in": p.location, "required": p.required, "schema": p.schema});
            if !p.description.is_empty() {
                v["description"] = json!(p.description);
            }
            v
        })
        .collect();
    if !params.is_empty() {
        op.insert("parameters".into(), Value::Array(params));
    }
    if let Some(b) = &r.body {
        op.insert("requestBody".into(), json!({"required": false, "content": {"application/json": {"schema": b}}}));
    }
    let mut responses = Map::new();
    responses
        .insert("200".into(), json!({"description": "OK", "content": {"application/json": {"schema": r.response}}}));
    if r.need != Need::Public {
        responses.insert(
            "401".into(),
            json!({"description": "Missing/invalid token, or the token lacks the required scope"}),
        );
    }
    op.insert("responses".into(), Value::Object(responses));
    if r.need == Need::Public {
        op.insert("security".into(), json!([]));
    }
    op.insert("x-runewatt-scope".into(), json!(r.need.as_scope_str()));
    Value::Object(op)
}

/// The whole document.
pub fn document(s: &AppState) -> Value {
    let mut paths: Map<String, Value> = Map::new();
    let mut schemas: Map<String, Value> = Map::new();
    schemas.insert("State".into(), crate::rest::state_schema());
    schemas.insert("Context".into(), crate::rest::context_schema());
    schemas.insert("TokenRecord".into(), crate::tokens::token_record_schema());
    let mut used_tags: Vec<String> = Vec::new();
    for r in s.routes.iter().filter(|r| !r.hidden) {
        let item = paths.entry(r.path.clone()).or_insert_with(|| json!({}));
        item[r.method.as_str().to_lowercase()] = operation(r);
        for (name, schema) in &r.schemas {
            schemas.entry(name.clone()).or_insert_with(|| schema.clone());
        }
        if !used_tags.contains(&r.tag) {
            used_tags.push(r.tag.clone());
        }
    }
    let mut tags: Vec<Value> = AREAS.iter().map(|(t, d)| json!({"name": t, "description": d})).collect();
    for t in used_tags.iter().filter(|t| !AREAS.iter().any(|(a, _)| a == t)) {
        tags.push(json!({"name": t}));
    }
    let ws: Vec<Value> = s.ws_commands.specs().map(super::ext::WsCommandSpec::as_json).collect();
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Runewatt API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Home Assistant-compatible REST API plus Runewatt's own endpoints. Every operation names the \
                token scope it needs in x-runewatt-scope; WebSocket commands are listed in x-runewatt-websocket. \
                AI agents can use the same operations through the MCP endpoint at /api/mcp."
        },
        "servers": [{"url": "/"}],
        "tags": tags,
        "security": [{"bearer": []}],
        "paths": paths,
        "components": {
            "securitySchemes": {"bearer": {"type": "http", "scheme": "bearer", "description": "A runewatt_… access token"}},
            "schemas": schemas
        },
        "x-runewatt-websocket": ws,
    })
}
