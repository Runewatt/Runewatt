//! `/api/mcp` — a deliberately thin Model Context Protocol server
//! (docs/contracts/v0.3-api.md §3).
//!
//! Transport: MCP "Streamable HTTP" — JSON-RPC 2.0 over `POST /api/mcp`, answered as
//! `application/json` (or a one-event `text/event-stream` if that's all the client accepts),
//! with an `Mcp-Session-Id` issued at `initialize`. No server-initiated stream (`GET` → 405).
//!
//! Five tools. The agent learns the API the way a developer would — `list_api_areas` →
//! `describe_api` → `read_api` / `run_api` — and both dispatch through the *same* REST router
//! and enforcement layer as any HTTP client, authenticated as the same token. The MCP layer
//! never re-implements endpoint logic and can't widen what the token may do.
//!
//! Reads and changes are separate tools (as in Hoard): `read_api` runs only `GET` operations and
//! is marked read-only, `run_api` runs only the others. An MCP client can then allow reads
//! without asking and confirm each change. `call_api`, the single tool before the split, still
//! works for existing clients but is no longer listed.
//!
//! A change to many entities, or to any lock, alarm panel or cover, or to tokens, asks first:
//! [`crate::agent_guard`] answers with a preview and a code the same call must carry to run.

use crate::auth::Principal;
use crate::routes::RouteSpec;
use crate::scope::Need;
use crate::{AppState, bearer};
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::time::Instant;
use tower::ServiceExt;

pub const SESSION_HEADER: &str = "mcp-session-id";

/// Marks a request `read_api` / `run_api` dispatches, so the enforcement layer records the
/// principal as acting through MCP (the activity log says "via MCP"). Only this module can
/// insert it: an HTTP client can't set request extensions.
#[derive(Clone, Copy, Debug)]
pub struct OverMcp;
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_REQUEST_BYTES: usize = 1 << 20;
/// Largest REST response `read_api` / `run_api` will read.
const MAX_UPSTREAM_BYTES: usize = 8 << 20;
/// Largest tool output returned to the agent (bigger lists are truncated with a note).
pub const MAX_OUTPUT_BYTES: usize = 128 * 1024;
const MAX_SESSIONS: usize = 1024;
/// Sessions one token may hold; its oldest is dropped beyond this, so one token can't push
/// other agents' sessions out of the table (v0.3 review L8).
pub const MAX_SESSIONS_PER_TOKEN: usize = 8;
/// Sessions idle this long are forgotten.
const SESSION_IDLE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);
/// JSON-RPC batches (removed from MCP in 2025-06-18; still accepted for older clients) are
/// capped in entries, total output and time (v0.3 review M5).
pub const MAX_BATCH: usize = 8;
pub const MAX_BATCH_OUTPUT_BYTES: usize = 1 << 20;
const REQUEST_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);
/// Concurrent `/api/mcp` requests per token.
pub const MAX_INFLIGHT_PER_TOKEN: usize = 4;

struct Session {
    token_id: String,
    last_used: Instant,
}

/// Live MCP sessions (id → owning token) and per-token request counts.
#[derive(Default)]
pub struct Sessions {
    inner: Mutex<HashMap<String, Session>>,
    inflight: std::sync::Arc<Mutex<HashMap<String, usize>>>,
    /// Previews waiting for their confirming call (see [`crate::agent_guard`]).
    confirms: crate::agent_guard::Confirms,
}

/// Releases a per-token in-flight slot when the request finishes.
struct Inflight {
    map: std::sync::Arc<Mutex<HashMap<String, usize>>>,
    token_id: String,
}

impl Drop for Inflight {
    fn drop(&mut self) {
        let mut m = self.map.lock();
        if let Some(n) = m.get_mut(&self.token_id) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.token_id);
            }
        }
    }
}

impl Sessions {
    fn create(&self, token_id: &str) -> String {
        let id = hex::encode(rand::random::<[u8; 16]>());
        let mut m = self.inner.lock();
        let now = Instant::now();
        m.retain(|_, s| now.duration_since(s.last_used) < SESSION_IDLE);
        // Per token: keep at most MAX_SESSIONS_PER_TOKEN, dropping that token's oldest.
        let mut mine: Vec<(String, Instant)> =
            m.iter().filter(|(_, s)| s.token_id == token_id).map(|(k, s)| (k.clone(), s.last_used)).collect();
        if mine.len() >= MAX_SESSIONS_PER_TOKEN {
            mine.sort_by_key(|(_, t)| *t);
            for (k, _) in mine
                .into_iter()
                .take(1 + m.values().filter(|s| s.token_id == token_id).count() - MAX_SESSIONS_PER_TOKEN)
            {
                m.remove(&k);
            }
        }
        if m.len() >= MAX_SESSIONS {
            // Still full (many tokens): forget the least recently used.
            if let Some(k) = m.iter().min_by_key(|(_, s)| s.last_used).map(|(k, _)| k.clone()) {
                m.remove(&k);
            }
        }
        m.insert(id.clone(), Session { token_id: token_id.to_owned(), last_used: now });
        id
    }

    fn belongs_to(&self, id: &str, token_id: &str) -> bool {
        match self.inner.lock().get_mut(id) {
            Some(s) if s.token_id == token_id => {
                s.last_used = Instant::now();
                true
            }
            _ => false,
        }
    }

    /// Number of live sessions held by `token_id` (for tests and diagnostics).
    pub fn count_for(&self, token_id: &str) -> usize {
        self.inner.lock().values().filter(|s| s.token_id == token_id).count()
    }

    fn enter(&self, token_id: &str) -> Option<Inflight> {
        let mut m = self.inflight.lock();
        let n = m.entry(token_id.to_owned()).or_default();
        if *n >= MAX_INFLIGHT_PER_TOKEN {
            return None;
        }
        *n += 1;
        Some(Inflight { map: self.inflight.clone(), token_id: token_id.to_owned() })
    }

    fn remove(&self, id: &str, token_id: &str) -> bool {
        let mut m = self.inner.lock();
        if m.get(id).is_some_and(|s| s.token_id == token_id) {
            m.remove(id);
            true
        } else {
            false
        }
    }
}

pub fn routes() -> Vec<RouteSpec> {
    vec![
        RouteSpec::post("/api/mcp", "mcp", "meta", Need::Mcp, "MCP endpoint (Streamable HTTP, JSON-RPC 2.0)", || {
            post(post_mcp)
        })
        .describe(
            "Tools: list_api_areas, describe_api, read_api, run_api, find_entities. Needs a token with the mcp scope; \
                       what the agent can do is limited by the token's other scopes.",
        )
        .body(json!({"type": "object", "description": "A JSON-RPC 2.0 request or notification"}))
        .response(json!({"type": "object", "description": "A JSON-RPC 2.0 response"}))
        .not_for_agents(),
        RouteSpec::get(
            "/api/mcp",
            "mcp_stream",
            "meta",
            Need::Mcp,
            "Server-initiated stream (not offered: 405)",
            || get(get_mcp),
        )
        .not_for_agents()
        .hidden(),
        RouteSpec::delete("/api/mcp", "mcp_end_session", "meta", Need::Mcp, "End an MCP session", || {
            delete(delete_mcp)
        })
        .not_for_agents()
        .hidden(),
    ]
}

async fn get_mcp() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST, DELETE")], "").into_response()
}

async fn delete_mcp(State(s): State<AppState>, req: Request) -> Response {
    let Some(p) = req.extensions().get::<Principal>().cloned() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    match req.headers().get(SESSION_HEADER).and_then(|v| v.to_str().ok()) {
        Some(id) if s.mcp.remove(id, &p.token_id) => StatusCode::NO_CONTENT.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

/// Who is calling, plus what `read_api` / `run_api` need to act as them.
struct Caller {
    principal: Principal,
    token: String,
    peer: Option<SocketAddr>,
}

async fn post_mcp(State(s): State<AppState>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let Some(principal) = parts.extensions.get::<Principal>().cloned() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let caller = Caller {
        token: bearer(&parts).unwrap_or_default().to_owned(),
        peer: parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0),
        principal,
    };
    let sse_only = accepts_sse_only(&parts.headers);
    let session = parts.headers.get(SESSION_HEADER).and_then(|v| v.to_str().ok()).map(str::to_owned);
    if let Some(sid) = &session
        && !s.mcp.belongs_to(sid, &caller.principal.token_id)
    {
        // Unknown/expired session (or someone else's): the client must re-initialize.
        let body = rpc_error(&Value::Null, -32001, "Session not found; send initialize again");
        return (StatusCode::NOT_FOUND, axum::Json(body)).into_response();
    }
    let Ok(bytes) = axum::body::to_bytes(body, MAX_REQUEST_BYTES).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, axum::Json(rpc_error(&Value::Null, -32600, "Request too large")))
            .into_response();
    };
    let msg: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return reply(StatusCode::OK, rpc_error(&Value::Null, -32700, "Parse error"), None, sse_only),
    };
    let Some(_slot) = s.mcp.enter(&caller.principal.token_id) else {
        let body = rpc_error(
            &Value::Null,
            -32000,
            format!("Too many concurrent requests for this token (max {MAX_INFLIGHT_PER_TOKEN})"),
        );
        return (StatusCode::TOO_MANY_REQUESTS, axum::Json(body)).into_response();
    };
    let mut new_session = None;
    let out = match msg {
        Value::Array(batch) => {
            if batch.len() > MAX_BATCH {
                return reply(
                    StatusCode::OK,
                    rpc_error(&Value::Null, -32600, format!("Batch too large (max {MAX_BATCH} requests)")),
                    None,
                    sse_only,
                );
            }
            let deadline = Instant::now() + REQUEST_BUDGET;
            let mut outs = Vec::new();
            let mut used = 0usize;
            for m in batch {
                let id = m.get("id").cloned().unwrap_or(Value::Null);
                // initialize creates a session: one per HTTP request, never inside a batch.
                if m.get("method").and_then(Value::as_str) == Some("initialize") {
                    outs.push(rpc_error(&id, -32600, "initialize can't be batched"));
                    continue;
                }
                if used >= MAX_BATCH_OUTPUT_BYTES || Instant::now() >= deadline {
                    if m.get("id").is_some() {
                        outs.push(rpc_error(
                            &id,
                            -32000,
                            "Batch output or time budget exhausted; send the rest separately",
                        ));
                    }
                    continue;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                match tokio::time::timeout(left, handle(&s, &caller, m, &mut new_session)).await {
                    Ok(Some(o)) => {
                        let size = serde_json::to_vec(&o).map_or(0, |b| b.len());
                        if used + size > MAX_BATCH_OUTPUT_BYTES {
                            outs.push(rpc_error(
                                &id,
                                -32000,
                                "Batch output budget exhausted; send the rest separately",
                            ));
                            used = MAX_BATCH_OUTPUT_BYTES;
                        } else {
                            used += size;
                            outs.push(o);
                        }
                    }
                    Ok(None) => {}
                    Err(_) => outs.push(rpc_error(&id, -32000, "Batch time budget exhausted")),
                }
            }
            if outs.is_empty() { None } else { Some(Value::Array(outs)) }
        }
        m => match tokio::time::timeout(REQUEST_BUDGET, handle(&s, &caller, m.clone(), &mut new_session)).await {
            Ok(o) => o,
            Err(_) => {
                Some(rpc_error(&m.get("id").cloned().unwrap_or(Value::Null), -32000, "Request time budget exhausted"))
            }
        },
    };
    match out {
        None => StatusCode::ACCEPTED.into_response(),
        Some(v) => reply(StatusCode::OK, v, new_session, sse_only),
    }
}

fn accepts_sse_only(h: &HeaderMap) -> bool {
    let accept = h.get(header::ACCEPT).and_then(|v| v.to_str().ok()).unwrap_or("");
    accept.contains("text/event-stream") && !accept.contains("application/json") && !accept.contains("*/*")
}

fn reply(status: StatusCode, v: Value, session: Option<String>, sse: bool) -> Response {
    let mut resp = if sse {
        let text = format!("event: message\ndata: {v}\n\n");
        (status, [(header::CONTENT_TYPE, "text/event-stream"), (header::CACHE_CONTROL, "no-cache")], text)
            .into_response()
    } else {
        (status, axum::Json(v)).into_response()
    };
    if let Some(id) = session
        && let Ok(hv) = HeaderValue::from_str(&id)
    {
        resp.headers_mut().insert(SESSION_HEADER, hv);
    }
    resp
}

async fn handle(s: &AppState, c: &Caller, msg: Value, new_session: &mut Option<String>) -> Option<Value> {
    let id = msg.get("id").cloned();
    if msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(rpc_error(&id.unwrap_or(Value::Null), -32600, "Invalid Request: jsonrpc must be \"2.0\""));
    }
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    // Notifications (no id) get no response; responses to our (non-existent) requests are ignored.
    let id = id?;
    let params = msg.get("params").cloned().unwrap_or(json!({}));
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let version = if PROTOCOL_VERSIONS.contains(&asked) { asked } else { PROTOCOL_VERSIONS[0] };
            *new_session = Some(s.mcp.create(&c.principal.token_id));
            rpc_result(
                &id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "runewatt", "title": "Runewatt", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => rpc_result(&id, json!({})),
        "tools/list" => rpc_result(&id, json!({"tools": tool_definitions()})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match call_tool(s, c, name, &args).await {
                Some(out) => rpc_result(&id, out),
                None => rpc_error(&id, -32602, format!("Unknown tool: {name}")),
            }
        }
        _ => rpc_error(&id, -32601, format!("Method not found: {method}")),
    })
}

const INSTRUCTIONS: &str = "This is a Runewatt home automation server (Home Assistant-compatible API). \
Discover what you can do with list_api_areas, then describe_api to see an area's operations or one operation's \
parameters and required scope. Run GET operations (reading states, history, registries) with read_api, and every \
operation that changes something with run_api. find_entities searches the devices you can see. \
Everything is limited by your access token's scopes: operations you can't call are marked you_can_call=false. \
To control a device, run_api the call_service operation with path_params {domain, service} and a body such as \
{\"entity_id\": \"light.kitchen\"}. Look before you change: read the current state first, and ask the person \
before changing many devices at once or anything security-related (locks, alarms, covers, tokens): run_api answers those with a preview and a confirm code instead of running them; show the person, and only if they agree, repeat the call with the code. \
To write an automation (Home Assistant syntax), get exact entity ids with find_entities, run validate_automation \
until it reports no errors, dry_run_automation it with the states that matter, and replay_automation it over the \
last few days of history (needs history:read) to see how often it would really have fired, then save_automation; with \
automations:propose it is saved as a draft for the person to review and turn on. A save with errors is kept as a \
pending version (live: false) and the version that was running keeps running. To explain why something did or \
didn't happen, search_automation_runs with its entity_id lists the automations that use it, their runs and how \
often their triggers' entities changed; get_automation_trace shows one run step by step. An automation's missing \
field names entities, devices or actions it uses that are gone. To help add a device no integration covers (needs plugins:manage): list_network_hosts shows every host the last network scan found, inspect_network_host lists a host's open ports and what they answer, and probe_network_host sends it one HTTP, TCP or UDP request and returns the answer. Work its protocol out from read-only requests first, and ask the person before sending anything that changes the device's settings.";

/// The arguments `read_api` and `run_api` take.
fn operation_input_schema(with_body: bool) -> Value {
    let mut props = json!({
        "operation_id": {"type": "string"},
        "path_params": {"type": "object", "additionalProperties": {"type": ["string", "number"]}},
        "query": {"type": "object", "additionalProperties": {"type": ["string", "number", "boolean"]}}
    });
    if with_body {
        props["body"] = json!({"description": "JSON request body, if the operation takes one"});
        props["confirm"] = json!({"type": "string", "description": "The code a preview gave, once the person has agreed to it; with exactly the same other arguments"});
    }
    json!({"type": "object", "required": ["operation_id"], "properties": props})
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "list_api_areas",
            "title": "List API areas",
            "description": "List the API's areas (states, services, history, …) with a one-line description, how many operations each has, and how many your token may call.",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "describe_api",
            "title": "Describe API operations",
            "description": "With an area: list its operations (operation_id, method, path, summary, required scope, whether you can call it). With an operation_id: its path/query parameters, body schema, response schema, required scope, which tool runs it (read_api or run_api) and an example invocation.",
            "inputSchema": {"type": "object", "properties": {
                "area": {"type": "string", "description": "An area name from list_api_areas"},
                "operation_id": {"type": "string", "description": "An operation_id from describe_api {area}"}
            }},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "read_api",
            "title": "Read from the API",
            "description": "Run one read-only (GET) REST operation as your token: states, history, registries, services, … Changes nothing. Example: {\"operation_id\": \"get_state\", \"path_params\": {\"entity_id\": \"light.kitchen\"}}.",
            "inputSchema": operation_input_schema(false),
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "run_api",
            "title": "Change something through the API",
            "description": "Run one REST operation that changes something (POST, PUT, PATCH, DELETE) as your token: control devices, edit dashboards, settings, … The server checks the token's scopes on every call. A change to more than 10 entities, to any lock, alarm panel or cover, to tokens, or deleting an automation, scene or script first answers with a preview and a confirm code, changing nothing: show the person, and if they agree, call again with the same arguments plus confirm. Example: {\"operation_id\": \"call_service\", \"path_params\": {\"domain\": \"light\", \"service\": \"turn_on\"}, \"body\": {\"entity_id\": \"light.kitchen\"}}.",
            "inputSchema": operation_input_schema(true),
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "openWorldHint": false}
        },
        {
            "name": "find_entities",
            "title": "Find entities",
            "description": "Search the entities (devices, sensors, …) your token can see by words in their id, name or room. Returns entity_id, name, state, domain and area.",
            "inputSchema": {"type": "object", "required": ["query"], "properties": {
                "query": {"type": "string", "description": "Words to match, e.g. \"kitchen light\"; empty matches everything"},
                "domain": {"type": "string", "description": "Only this domain, e.g. light"},
                "area": {"type": "string", "description": "Only this area (id or name)"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 25},
                "offset": {"type": "integer", "minimum": 0, "default": 0}
            }},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }
    ])
}

/// Run a tool; `None` = unknown tool.
async fn call_tool(s: &AppState, c: &Caller, name: &str, args: &Value) -> Option<Value> {
    let (out, is_error, op, status) = match name {
        "list_api_areas" => (list_api_areas(s, &c.principal), false, String::new(), 200),
        "describe_api" => match describe_api(s, &c.principal, args) {
            Ok(v) => (v, false, String::new(), 200),
            Err(e) => (json!({"error": e}), true, String::new(), 400),
        },
        "read_api" | "run_api" | "call_api" => {
            let op = args.get("operation_id").and_then(Value::as_str).unwrap_or("").to_owned();
            let kind = match name {
                "read_api" => OpKind::Read,
                "run_api" => OpKind::Run,
                _ => OpKind::Any,
            };
            match call_api(s, c, args, kind).await {
                Ok((status, v)) => (v, status >= 400, op, status),
                Err(e) => (json!({"error": e}), true, op, 400),
            }
        }
        "find_entities" => (find_entities(s, &c.principal, args), false, String::new(), 200),
        _ => return None,
    };
    // Only operation ids that exist are logged verbatim, and every caller-influenced field is
    // Debug-escaped, so an agent can't forge audit lines with newlines (v0.3 review L1).
    let op_logged =
        if op.is_empty() || callable_routes(s).any(|r| r.operation_id == op) { op.clone() } else { "<unknown>".into() };
    tracing::info!(
        target: "runewatt::audit",
        token = ?c.principal.token_name, token_id = ?c.principal.token_id, kind = c.principal.kind.as_str(),
        tool = ?name, operation = ?op_logged, status, "mcp tool call"
    );
    let text = serde_json::to_string(&out).unwrap_or_default();
    // One budget for both copies: big results go out as text only (v0.3 review M5).
    let structured = if text.len() > MAX_OUTPUT_BYTES / 2 {
        json!({"note": "result returned as text only (large)"})
    } else if out.is_object() {
        out
    } else {
        json!({"result": out})
    };
    Some(json!({"content": [{"type": "text", "text": text}], "structuredContent": structured, "isError": is_error}))
}

fn callable_routes(s: &AppState) -> impl Iterator<Item = &RouteSpec> {
    s.routes.iter().filter(|r| r.agent_callable && !r.hidden)
}

fn can_call(p: &Principal, need: Need) -> bool {
    p.scopes.satisfies(need) && (need != Need::Admin || p.is_admin())
}

fn list_api_areas(s: &AppState, p: &Principal) -> Value {
    let mut areas: Vec<(String, usize, usize)> = Vec::new();
    for r in callable_routes(s) {
        let ok = can_call(p, r.need) as usize;
        match areas.iter_mut().find(|(t, _, _)| *t == r.tag) {
            Some(a) => {
                a.1 += 1;
                a.2 += ok;
            }
            None => areas.push((r.tag.clone(), 1, ok)),
        }
    }
    let order = |t: &str| crate::openapi::AREAS.iter().position(|(a, _)| *a == t).unwrap_or(usize::MAX);
    areas.sort_by_key(|(t, _, _)| order(t));
    json!({
        "areas": areas.iter().map(|(t, n, ok)| json!({
            "name": t, "description": crate::openapi::area_description(t), "operations": n, "you_can_call": ok
        })).collect::<Vec<_>>(),
        "next": "describe_api {\"area\": \"<name>\"}"
    })
}

/// Collect `#/components/schemas/X` references (recursively through known components).
fn referenced_schemas(v: &Value, components: &Map<String, Value>, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            if let Some(name) =
                m.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/components/schemas/"))
                && out.insert(name.to_owned())
                && let Some(s) = components.get(name)
            {
                referenced_schemas(s, components, out);
            }
            for x in m.values() {
                referenced_schemas(x, components, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| referenced_schemas(x, components, out)),
        _ => {}
    }
}

fn describe_api(s: &AppState, p: &Principal, args: &Value) -> Result<Value, String> {
    if let Some(op_id) = args.get("operation_id").and_then(Value::as_str) {
        let r = callable_routes(s).find(|r| r.operation_id == op_id).ok_or_else(|| {
            format!("Unknown operation_id {op_id:?}; use describe_api {{\"area\": …}} to list operations")
        })?;
        let doc = crate::openapi::document(s);
        let components = doc["components"]["schemas"].as_object().cloned().unwrap_or_default();
        let mut refs = BTreeSet::new();
        if let Some(b) = &r.body {
            referenced_schemas(b, &components, &mut refs);
        }
        referenced_schemas(&r.response, &components, &mut refs);
        let mut example = json!({"operation_id": r.operation_id});
        let pp: Map<String, Value> =
            r.path_params().map(|p| (p.name.clone(), json!(format!("<{}>", p.name)))).collect();
        if !pp.is_empty() {
            example["path_params"] = Value::Object(pp);
        }
        if r.body.is_some() {
            example["body"] = json!({});
        }
        return Ok(json!({
            "operation_id": r.operation_id,
            "tool": tool_for(r),
            "method": r.method.as_str(),
            "path": r.path,
            "area": r.tag,
            "summary": r.summary,
            "description": r.description,
            "scope": r.need.as_scope_str(),
            "you_can_call": can_call(p, r.need),
            "path_params": r.params.iter().filter(|x| x.location == "path").map(|x| json!({"name": x.name, "description": x.description, "schema": x.schema})).collect::<Vec<_>>(),
            "query": r.params.iter().filter(|x| x.location == "query").map(|x| json!({"name": x.name, "required": x.required, "description": x.description, "schema": x.schema})).collect::<Vec<_>>(),
            "body_schema": r.body,
            "response_schema": r.response,
            "schemas": refs.iter().filter_map(|n| components.get(n).map(|v| (n.clone(), v.clone()))).collect::<Map<String, Value>>(),
            "example": {"tool": tool_for(r), "arguments": example},
        }));
    }
    if let Some(area) = args.get("area").and_then(Value::as_str) {
        let ops: Vec<Value> = callable_routes(s)
            .filter(|r| r.tag == area)
            .map(|r| {
                json!({
                    "operation_id": r.operation_id, "method": r.method.as_str(), "path": r.path,
                    "summary": r.summary, "scope": r.need.as_scope_str(), "you_can_call": can_call(p, r.need),
                    "tool": tool_for(r),
                })
            })
            .collect();
        if ops.is_empty() {
            return Err(format!("Unknown area {area:?}; call list_api_areas"));
        }
        return Ok(json!({"area": area, "description": crate::openapi::area_description(area), "operations": ops,
                         "next": "describe_api {\"operation_id\": \"<id>\"}"}));
    }
    Err("Pass an area (from list_api_areas) or an operation_id".into())
}

/// RFC 3986 unreserved characters pass; everything else is percent-encoded.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Which operations a tool may run.
#[derive(Clone, Copy, PartialEq)]
enum OpKind {
    /// `read_api`: `GET` only.
    Read,
    /// `run_api`: everything but `GET`.
    Run,
    /// `call_api`, the unlisted pre-split tool: anything.
    Any,
}

/// The tool that runs an operation: `read_api` for `GET`, `run_api` for the rest.
fn tool_for(r: &RouteSpec) -> &'static str {
    if r.method == Method::GET { "read_api" } else { "run_api" }
}

async fn call_api(s: &AppState, c: &Caller, args: &Value, kind: OpKind) -> Result<(u16, Value), String> {
    let op_id = args.get("operation_id").and_then(Value::as_str).ok_or("operation_id is required")?;
    let r = callable_routes(s)
        .find(|r| r.operation_id == op_id)
        .ok_or_else(|| format!("Unknown operation_id {op_id:?}; use describe_api to list operations"))?;
    let read = r.method == Method::GET;
    if kind == OpKind::Read && !read {
        return Err(format!("{op_id} changes something ({}); use run_api", r.method));
    }
    if kind == OpKind::Run && read {
        return Err(format!("{op_id} only reads; use read_api"));
    }
    let may_call = can_call(&c.principal, r.need);
    if !read && let Some(preview) = crate::agent_guard::check(&s.runewatt, &c.principal.scopes, may_call, op_id, args) {
        use crate::agent_guard::{Confirmed, answer};
        let token_id = &c.principal.token_id;
        let again = match args.get("confirm").and_then(Value::as_str) {
            None => false,
            Some(code) => match s.mcp.confirms.take(token_id, code, args, &preview) {
                Confirmed::Yes => false,
                Confirmed::Changed => true,
                Confirmed::Unknown => {
                    return Err("that confirm code is unknown, used, expired, or for other arguments; call run_api without it for a new preview".into());
                }
            },
        };
        if args.get("confirm").is_none() || again {
            let code = s.mcp.confirms.ask(token_id, args, preview.clone());
            return Ok((202, answer(&preview, &code, again)));
        }
    }
    let path_params = args.get("path_params").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut path = String::new();
    for seg in r.path.split('/').skip(1) {
        path.push('/');
        match seg.strip_prefix('{').and_then(|x| x.strip_suffix('}')) {
            Some(name) => {
                let v =
                    path_params.get(name).and_then(scalar).ok_or_else(|| format!("path_params.{name} is required"))?;
                if v.is_empty() {
                    return Err(format!("path_params.{name} must not be empty"));
                }
                path.push_str(&encode(&v));
            }
            None => path.push_str(seg),
        }
    }
    if let Some(q) = args.get("query").and_then(Value::as_object)
        && !q.is_empty()
    {
        let mut parts = Vec::new();
        for (k, v) in q {
            let v = scalar(v).ok_or_else(|| format!("query.{k} must be a string, number or boolean"))?;
            parts.push(format!("{}={}", encode(k), encode(&v)));
        }
        path.push('?');
        path.push_str(&parts.join("&"));
    }
    let body = match args.get("body") {
        None | Some(Value::Null) => Body::empty(),
        Some(b) => Body::from(serde_json::to_vec(b).map_err(|e| e.to_string())?),
    };
    let mut req = Request::builder()
        .method(r.method.clone())
        .uri(&path)
        .header(header::AUTHORIZATION, format!("Bearer {}", c.token))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .map_err(|e| format!("invalid request: {e}"))?;
    if let Some(peer) = c.peer {
        req.extensions_mut().insert(ConnectInfo(peer));
    }
    req.extensions_mut().insert(OverMcp);
    if r.method == Method::GET {
        *req.body_mut() = Body::empty();
    }
    // The same router + enforcement layer every HTTP client goes through.
    let app = crate::routes::build(&s.routes, s.clone())
        .layer(axum::extract::DefaultBodyLimit::max(MAX_REQUEST_BYTES))
        .with_state(s.clone());
    let resp = app.oneshot(req).await.map_err(|e| format!("internal error: {e}"))?;
    let status = resp.status().as_u16();
    let bytes = axum::body::to_bytes(resp.into_body(), MAX_UPSTREAM_BYTES)
        .await
        .map_err(|_| format!("the response was larger than {} MiB; use a narrower query", MAX_UPSTREAM_BYTES >> 20))?;
    let body: Value =
        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes).into_owned()));
    Ok((status, cap_output(json!({"status": status, "body": body}))))
}

/// Keep tool output under [`MAX_OUTPUT_BYTES`]: long lists are cut with a note.
pub fn cap_output(mut v: Value) -> Value {
    let size = |v: &Value| serde_json::to_vec(v).map(|b| b.len()).unwrap_or(0);
    if size(&v) <= MAX_OUTPUT_BYTES {
        return v;
    }
    if let Some(items) = v.get_mut("body").and_then(Value::as_array_mut) {
        let total = items.len();
        let mut keep = items.clone();
        while !keep.is_empty() && size(&Value::Array(keep.clone())) > MAX_OUTPUT_BYTES - 1024 {
            let n = keep.len();
            keep.truncate(n - n.div_ceil(4));
        }
        let kept = keep.len();
        *items = keep;
        v["truncated"] = json!({"returned": kept, "total": total, "hint": "the list was cut to fit; ask for a narrower result (e.g. find_entities, or one entity)"});
        return v;
    }
    let status = v.get("status").cloned();
    json!({"status": status, "truncated": true, "error": format!("the response was larger than {} KiB; use a narrower query", MAX_OUTPUT_BYTES / 1024)})
}

fn find_entities(s: &AppState, p: &Principal, args: &Value) -> Value {
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let domain = args.get("domain").and_then(Value::as_str).map(str::to_lowercase);
    let area_filter = args.get("area").and_then(Value::as_str).map(str::to_lowercase);
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(25).clamp(1, 100) as usize;
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;

    let h = &s.runewatt;
    let areas: HashMap<String, String> =
        h.registries.areas.list().into_iter().map(|a| (a.area_id.clone(), a.name.clone())).collect();
    let devices: HashMap<String, Option<String>> =
        h.registries.devices.list().into_iter().map(|d| (d.id.clone(), d.area_id.clone())).collect();
    let entries: HashMap<String, (Option<String>, Option<String>)> = h
        .registries
        .entities
        .list()
        .into_iter()
        .map(|e| (e.entity_id.to_string(), (e.area_id.clone(), e.device_id.clone())))
        .collect();

    let mut hits: Vec<Value> = Vec::new();
    for st in h.states.all() {
        let id = st.entity_id.as_str();
        if !p.scopes.can_read_entity(id) {
            continue;
        }
        let dom = st.entity_id.domain();
        if domain.as_deref().is_some_and(|d| d != dom) {
            continue;
        }
        let area_id = entries
            .get(id)
            .and_then(|(a, d)| a.clone().or_else(|| d.as_ref().and_then(|d| devices.get(d).cloned().flatten())));
        let area_name = area_id.as_ref().and_then(|a| areas.get(a).cloned());
        if let Some(f) = &area_filter
            && !area_id.as_deref().is_some_and(|a| a.to_lowercase() == *f)
            && !area_name.as_deref().is_some_and(|n| n.to_lowercase() == *f)
        {
            continue;
        }
        let name = st.attributes.get("friendly_name").and_then(Value::as_str).unwrap_or("").to_owned();
        let hay = format!("{id} {} {}", name.to_lowercase(), area_name.as_deref().unwrap_or("").to_lowercase());
        if !words.iter().all(|w| hay.contains(w)) {
            continue;
        }
        hits.push(json!({"entity_id": id, "name": name, "state": st.state, "domain": dom, "area": area_name}));
    }
    hits.sort_by(|a, b| a["entity_id"].as_str().cmp(&b["entity_id"].as_str()));
    let total = hits.len();
    let page: Vec<Value> = hits.into_iter().skip(offset).take(limit).collect();
    let mut out = json!({"total": total, "offset": offset, "entities": page});
    if offset + limit < total {
        out["next_offset"] = json!(offset + limit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v0.3 review L8: one `mcp` token opening sessions in a loop must not push other agents'
    /// sessions out of the table.
    #[test]
    fn one_token_cannot_evict_other_agents_sessions() {
        let s = Sessions::default();
        let theirs: Vec<String> = (0..3).map(|_| s.create("tok_other")).collect();
        for _ in 0..(MAX_SESSIONS * 2) {
            s.create("tok_churn");
        }
        let m = s.inner.lock();
        assert!(theirs.iter().all(|id| m.contains_key(id)), "another agent's session was evicted");
        assert_eq!(m.values().filter(|x| x.token_id == "tok_churn").count(), MAX_SESSIONS_PER_TOKEN);
    }
}
