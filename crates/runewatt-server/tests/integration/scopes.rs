//! v0.3 scoped tokens, OpenAPI and MCP — end to end against a real server.
//!
//! * scope enforcement matrix (REST + WebSocket)
//! * minting can't escalate; revocation closes live sessions immediately; expiry
//! * a `states:read:light.*` token never sees the lock through any path
//! * OpenAPI completeness; MCP flow (initialize → tools → read_api / run_api allowed/denied)

use futures::{SinkExt, StreamExt};
use runewatt_core::registry::{DeviceInfo, EntityRegistration};
use runewatt_core::{Attributes, SetStateOptions};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const LAMP: &str = "light.living_room_lamp";
const LOCK: &str = "lock.front_door";

async fn start(dir: &tempfile::TempDir) -> Server {
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    // A lock in the same room as the demo lamp, so area targets reach it.
    let h = &server.runewatt;
    let area = h.registries.areas.list().into_iter().find(|a| a.name == "Living Room").expect("demo area").area_id;
    let dev = h
        .registries
        .devices
        .get_or_create(DeviceInfo {
            config_entry_id: Some("test".into()),
            identifiers: vec![("test".into(), "lock-1".into())],
            name: Some("Front door".into()),
            suggested_area_id: Some(area),
            ..Default::default()
        })
        .unwrap();
    let e = h
        .register_entity(EntityRegistration {
            domain: "lock".into(),
            platform: "test".into(),
            unique_id: "front-door-lock".into(),
            original_name: Some("Front Door".into()),
            device_id: Some(dev.id),
            suggested_object_id: Some("front_door".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(e.entity_id.as_str(), LOCK);
    set_lock(&server, "locked");
    server
}

fn set_lock(server: &Server, state: &str) {
    let mut a = Attributes::new();
    a.insert("friendly_name".into(), json!("Front Door"));
    a.insert("code_format".into(), json!("^\\d{4}$"));
    server
        .runewatt
        .states
        .set(runewatt_core::EntityId::new(LOCK).unwrap(), state, a, SetStateOptions::default())
        .unwrap();
}

async fn recv(ws: &mut Ws) -> Value {
    recv_timeout(ws, Duration::from_secs(5)).await.expect("timeout waiting for a message")
}

async fn recv_timeout(ws: &mut Ws, d: Duration) -> Option<Value> {
    loop {
        match tokio::time::timeout(d, ws.next()).await {
            Err(_) => return None,
            Ok(None | Some(Err(_))) => return Some(json!({"type": "__closed"})),
            Ok(Some(Ok(Message::Text(t)))) => return Some(serde_json::from_str(&t).unwrap()),
            Ok(Some(Ok(Message::Close(_)))) => return Some(json!({"type": "__closed"})),
            Ok(Some(Ok(_))) => continue,
        }
    }
}

async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string().into())).await.unwrap();
}

async fn connect(server: &Server, token: &str) -> Ws {
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_required");
    send(&mut ws, json!({"type": "auth", "access_token": token})).await;
    let m = recv(&mut ws).await;
    assert_eq!(m["type"], "auth_ok", "{m}");
    ws
}

/// Send a command and wait for its `result`, collecting anything else that arrives.
async fn call(ws: &mut Ws, id: u64, mut msg: Value) -> (Value, Vec<Value>) {
    msg["id"] = json!(id);
    send(ws, msg).await;
    let mut others = vec![];
    loop {
        let m = recv(ws).await;
        if m["id"] == id && m["type"] == "result" {
            return (m, others);
        }
        others.push(m);
    }
}

fn owner(server: &Server) -> String {
    server.initial_token.clone().unwrap()
}

/// Mint a token through the admin's WebSocket.
async fn mint(server: &Server, scopes: &[&str]) -> String {
    let mut ws = connect(server, &owner(server)).await;
    let (r, _) = call(&mut ws, 1, json!({"type": "runewatt/tokens/create", "name": "test", "scopes": scopes})).await;
    assert_eq!(r["success"], true, "{r}");
    let token = r["result"]["token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("runewatt_"));
    token
}

fn http() -> reqwest::Client {
    reqwest::Client::new()
}

async fn rest(server: &Server, token: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let url = format!("http://{}{path}", server.local_addr);
    let c = http();
    let mut rb = match method {
        "GET" => c.get(&url),
        "POST" => c.post(&url),
        "DELETE" => c.delete(&url),
        _ => unreachable!(),
    }
    .bearer_auth(token);
    if let Some(b) = body {
        rb = rb.json(&b);
    }
    let resp = rb.send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

#[tokio::test]
async fn scope_enforcement_matrix() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let lights = mint(&server, &["states:read:light.*"]).await;
    let config = mint(&server, &["config:read"]).await;
    let caller = mint(&server, &["states:read:light.*", "services:call:light"]).await;
    let tokens_mgr = mint(&server, &["tokens:manage", "states:read:light.*"]).await;
    let history = mint(&server, &["history:read", "states:read:*"]).await;
    let admin = owner(&server);

    let set_lamp = format!("/api/states/{LAMP}");
    // (who, token, method, path, body, expected status)
    type Case<'a> = (&'a str, &'a str, &'a str, &'a str, Option<Value>, u16);
    let cases: Vec<Case<'_>> = vec![
        ("lights", lights.as_str(), "GET", "/api/states", None, 200),
        ("lights", &lights, "GET", "/api/config", None, 401),
        ("lights", &lights, "GET", "/api/services", None, 401),
        ("lights", &lights, "POST", "/api/services/light/turn_on", Some(json!({"entity_id": LAMP})), 401),
        ("lights", &lights, "POST", "/api/events/my_event", Some(json!({})), 401),
        ("lights", &lights, "POST", &set_lamp, Some(json!({"state": "on"})), 401),
        ("lights", &lights, "GET", "/api/runewatt/tokens", None, 401),
        ("lights", &lights, "GET", "/api/runewatt/history?entity_ids=light.living_room_lamp", None, 401),
        ("lights", &lights, "POST", "/api/mcp", Some(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})), 401),
        ("lights", &lights, "GET", "/api/openapi.json", None, 200),
        ("lights", &lights, "GET", "/api/runewatt/tokens/scopes", None, 200),
        ("lights", &lights, "GET", "/api/runewatt/registries/areas", None, 200),
        ("config", &config, "GET", "/api/config", None, 200),
        ("config", &config, "GET", "/api/states", None, 401),
        ("caller", &caller, "POST", "/api/services/light/turn_on", Some(json!({"entity_id": LAMP})), 200),
        ("caller", &caller, "POST", "/api/services/lock/unlock", Some(json!({"entity_id": LOCK})), 401),
        ("tokens", &tokens_mgr, "GET", "/api/runewatt/tokens", None, 200),
        ("history", &history, "GET", "/api/runewatt/history?entity_ids=light.living_room_lamp", None, 200),
        ("admin", &admin, "POST", "/api/events/my_event", Some(json!({})), 200),
        ("admin", &admin, "GET", "/api/runewatt/tokens", None, 200),
        ("none", "runewatt_not_a_real_token", "GET", "/api/states", None, 401),
    ];
    for (who, token, method, path, body, want) in cases {
        let (got, resp) = rest(&server, token, method, path, body).await;
        assert_eq!(got, want, "{who} {method} {path}: {resp}");
    }

    // WebSocket: declared needs are enforced before dispatch; undeclared commands are unknown.
    let mut ws = connect(&server, &lights).await;
    let checks: Vec<(Value, Option<&str>)> = vec![
        (json!({"type": "get_states"}), None),
        (json!({"type": "get_config"}), Some("unauthorized")),
        (
            json!({"type": "call_service", "domain": "light", "service": "turn_on", "target": {"entity_id": LAMP}}),
            Some("unauthorized"),
        ),
        (json!({"type": "fire_event", "event_type": "x"}), Some("unauthorized")),
        (json!({"type": "subscribe_events"}), Some("unauthorized")),
        (json!({"type": "subscribe_events", "event_type": "call_service"}), Some("unauthorized")),
        (json!({"type": "runewatt/tokens/list"}), Some("unauthorized")),
        (
            json!({"type": "history/history_during_period", "start_time": "2026-01-01T00:00:00Z", "entity_ids": [LAMP]}),
            Some("unauthorized"),
        ),
        (json!({"type": "runewatt/tokens/scopes"}), None),
        (json!({"type": "not/a/command"}), Some("unknown_command")),
    ];
    for (i, (msg, want)) in checks.into_iter().enumerate() {
        let (r, _) = call(&mut ws, 10 + i as u64, msg.clone()).await;
        match want {
            None => assert_eq!(r["success"], true, "{msg} → {r}"),
            Some(code) => assert_eq!(r["error"]["code"], code, "{msg} → {r}"),
        }
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn minting_cannot_escalate() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let limited = mint(&server, &["tokens:manage", "states:read:light.*", "services:call:light"]).await;
    let mut ws = connect(&server, &limited).await;
    let mut id = 0;
    let mut create = async |ws: &mut Ws, body: Value| {
        id += 1;
        let mut msg = body;
        msg["type"] = json!("runewatt/tokens/create");
        call(ws, id, msg).await.0
    };
    for scopes in [
        json!(["states:read:*"]),
        json!(["admin"]),
        json!(["services:call:lock"]),
        json!(["states:read:light*"]),
        json!(["services:call:*"]),
    ] {
        let r = create(&mut ws, json!({"name": "x", "scopes": scopes})).await;
        assert_eq!(r["error"]["code"], "unauthorized", "{scopes} → {r}");
    }
    // Narrower is fine; "never" is admin-only; > 365 days refused; invalid scopes refused.
    let r = create(
        &mut ws,
        json!({"name": "narrow", "scopes": ["states:read:light.living_room_lamp", "services:call:light.turn_on"]}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    assert_eq!(r["result"]["record"]["kind"], "user");
    assert!(r["result"]["record"]["expires_at"].is_string(), "default expiry: {r}");
    assert!(r["result"]["record"].get("token_hash").is_none());
    let r = create(&mut ws, json!({"name": "forever", "scopes": ["states:read:light.*"], "expires_in_days": "never"}))
        .await;
    assert_eq!(r["error"]["code"], "unauthorized", "{r}");
    let r = create(&mut ws, json!({"name": "long", "scopes": ["states:read:light.*"], "expires_in_days": 400})).await;
    assert_eq!(r["error"]["code"], "invalid_format", "{r}");
    let r = create(&mut ws, json!({"name": "bad", "scopes": ["states:read:*.x"]})).await;
    assert_eq!(r["error"]["code"], "invalid_format", "{r}");
    // HA's auth/long_lived_access_token gives the caller's own scopes, never more.
    id += 1;
    let (r, _) =
        call(&mut ws, id, json!({"type": "auth/long_lived_access_token", "client_name": "ha", "lifespan": 3650})).await;
    let copy = r["result"].as_str().expect("token").to_owned();
    let (status, _) = rest(&server, &copy, "GET", "/api/config", None).await;
    assert_eq!(status, 401, "the copy has no config:read either");
    // A limited token can't revoke a broader token (the owner's).
    let owner_id = server.auth.tokens().into_iter().find(|t| t.scopes == ["admin"]).unwrap().id;
    id += 1;
    let (r, _) = call(&mut ws, id, json!({"type": "runewatt/tokens/revoke", "token_id": owner_id})).await;
    assert_eq!(r["error"]["code"], "unauthorized", "{r}");
    // Admin can make a never-expiring token.
    let mut admin = connect(&server, &owner(&server)).await;
    let (r, _) = call(
        &mut admin,
        1,
        json!({"type": "runewatt/tokens/create", "name": "svc", "scopes": ["config:read"], "expires_in_days": "never"}),
    )
    .await;
    assert_eq!(r["result"]["record"]["expires_at"], Value::Null, "{r}");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn revocation_closes_live_sessions_immediately_and_expiry_applies() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, &owner(&server)).await;
    let (r, _) =
        call(&mut admin, 1, json!({"type": "runewatt/tokens/create", "name": "tablet", "scopes": ["states:read:*"]}))
            .await;
    let token = r["result"]["token"].as_str().unwrap().to_owned();
    let token_id = r["result"]["record"]["id"].as_str().unwrap().to_owned();
    let mut victim = connect(&server, &token).await;
    let (r, _) = call(&mut victim, 1, json!({"type": "get_states"})).await;
    assert_eq!(r["success"], true);
    let (r, _) = call(&mut admin, 2, json!({"type": "runewatt/tokens/revoke", "token_id": token_id})).await;
    assert_eq!(r["success"], true, "{r}");
    // Closed well before the 10 s periodic recheck.
    let m = recv_timeout(&mut victim, Duration::from_secs(2)).await;
    assert_eq!(m, Some(json!({"type": "__closed"})), "revoked session should close immediately");
    assert_eq!(rest(&server, &token, "GET", "/api/states", None).await.0, 401);

    // Expiry: ~1.7 s token works, then stops working.
    let (r, _) = call(&mut admin, 3, json!({"type": "runewatt/tokens/create", "name": "brief", "scopes": ["states:read:*"], "expires_in_days": 0.00002})).await;
    let brief = r["result"]["token"].as_str().unwrap().to_owned();
    assert_eq!(rest(&server, &brief, "GET", "/api/states", None).await.0, 200);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(rest(&server, &brief, "GET", "/api/states", None).await.0, 401);
    // last_used_at was recorded for the tablet token... (it's gone now) — check another.
    let (r, _) = call(&mut admin, 4, json!({"type": "runewatt/tokens/list"})).await;
    let list = r["result"].as_array().unwrap();
    assert!(list.iter().any(|t| t["name"] == "brief" && t["last_used_at"].is_string()), "{r}");
    assert!(list.iter().all(|t| t.get("token_hash").is_none()));
    server.shutdown().await.unwrap();
}

/// A `states:read:light.*` token must never see the lock's state through any path.
#[tokio::test]
async fn limited_token_never_sees_unreadable_entities() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let t = mint(&server, &["states:read:light.*", "services:call:light", "history:read", "mcp"]).await;
    let no_lock = |v: &Value, path: &str| {
        let s = v.to_string();
        assert!(!s.contains("lock.front_door") && !s.contains("Front Door"), "{path} leaked the lock: {s}");
    };

    // REST
    let (st, v) = rest(&server, &t, "GET", "/api/states", None).await;
    assert_eq!(st, 200);
    assert!(v.to_string().contains(LAMP));
    no_lock(&v, "GET /api/states");
    let (st, v) = rest(&server, &t, "GET", &format!("/api/states/{LOCK}"), None).await;
    assert_eq!(st, 404, "{v}");
    let (_, v) = rest(&server, &t, "GET", &format!("/api/runewatt/history?entity_ids={LAMP},{LOCK}"), None).await;
    no_lock(&v, "GET /api/runewatt/history");
    let (_, v) = rest(&server, &t, "GET", "/api/runewatt/registries/entities", None).await;
    no_lock(&v, "GET /api/runewatt/registries/entities");

    // WebSocket: snapshot, subscriptions, registries, history.
    let mut ws = connect(&server, &t).await;
    let (r, _) = call(&mut ws, 1, json!({"type": "get_states"})).await;
    no_lock(&r, "get_states");
    let (r, _) = call(&mut ws, 2, json!({"type": "config/entity_registry/list_for_display"})).await;
    no_lock(&r, "list_for_display");
    let (r, _) = call(&mut ws, 3, json!({"type": "config/entity_registry/list"})).await;
    no_lock(&r, "entity_registry/list");
    let (r, _) = call(&mut ws, 4, json!({"type": "config/entity_registry/get", "entity_id": LOCK})).await;
    assert_eq!(r["error"]["code"], "not_found", "{r}");
    let (r, _) = call(&mut ws, 5, json!({"type": "history/history_during_period", "start_time": "2026-01-01T00:00:00Z", "entity_ids": [LAMP, LOCK]})).await;
    no_lock(&r, "history_during_period");
    let (r, others) = call(&mut ws, 6, json!({"type": "subscribe_entities"})).await;
    assert_eq!(r["success"], true);
    let (r2, others2) = call(&mut ws, 7, json!({"type": "subscribe_events", "event_type": "state_changed"})).await;
    assert_eq!(r2["success"], true, "{r2}");
    for m in others.iter().chain(&others2) {
        no_lock(m, "subscription snapshot");
    }
    // Change the lock (must not arrive), then the lamp (must arrive) — order proves filtering.
    set_lock(&server, "unlocked");
    let (r, _) = call(
        &mut ws,
        8,
        json!({"type": "call_service", "domain": "light", "service": "turn_on", "target": {"entity_id": LAMP}}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    let mut saw_lamp_entities = false;
    let mut saw_lamp_event = false;
    while !(saw_lamp_entities && saw_lamp_event) {
        let m = recv(&mut ws).await;
        no_lock(&m, "live subscription");
        if m["id"] == 6 && m.to_string().contains(LAMP) {
            saw_lamp_entities = true;
        }
        if m["id"] == 7 && m.to_string().contains(LAMP) {
            saw_lamp_event = true;
        }
    }

    // The logbook: the lock changed above, but isn't in it (on its own connection, as ids rise
    // per connection).
    let mut lb = connect(&server, &t).await;
    let since = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let (r, _) = call(&mut lb, 1, json!({"type": "logbook/get_events", "start_time": since})).await;
    assert_eq!(r["success"], true, "{r}");
    no_lock(&r, "logbook/get_events");
    let (r, _) = call(
        &mut lb,
        2,
        json!({"type": "logbook/get_events", "start_time": "2026-01-01T00:00:00Z", "end_time": "2026-03-01T00:00:00Z"}),
    )
    .await;
    assert_eq!(r["success"], false, "a window over 31 days is refused: {r}");

    // Target expansion: an area target that reaches the lock is refused, as is "all" via a domain
    // that resolves to unreadable entities.
    let area = server.runewatt.registries.areas.list().into_iter().find(|a| a.name == "Living Room").unwrap().area_id;
    let (r, _) = call(
        &mut ws,
        9,
        json!({"type": "call_service", "domain": "light", "service": "turn_off", "target": {"area_id": area}}),
    )
    .await;
    assert_eq!(r["error"]["code"], "unauthorized", "area target reaching the lock: {r}");
    let (st, v) = rest(&server, &t, "POST", "/api/services/light/turn_off", Some(json!({"area_id": area}))).await;
    assert_eq!(st, 401, "{v}");

    // MCP
    let mcp = Mcp::init(&server, &t).await;
    let (_, v) = mcp.tool("read_api", json!({"operation_id": "get_states"})).await;
    no_lock(&v, "mcp read_api get_states");
    let (_, v) = mcp.tool("call_api", json!({"operation_id": "get_states"})).await;
    no_lock(&v, "mcp call_api (legacy) get_states");
    let (is_err, v) =
        mcp.tool("read_api", json!({"operation_id": "get_state", "path_params": {"entity_id": LOCK}})).await;
    assert!(is_err && v["status"] == 404, "{v}");
    for q in ["lock", "door", "front", ""] {
        let (_, v) = mcp.tool("find_entities", json!({"query": q})).await;
        no_lock(&v, "mcp find_entities");
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn openapi_documents_every_route_and_command() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let t = mint(&server, &["config:read"]).await;
    let (st, doc) = rest(&server, &t, "GET", "/api/openapi.json", None).await;
    assert_eq!(st, 200);
    assert_eq!(doc["openapi"], "3.1.0");
    let paths = doc["paths"].as_object().unwrap();
    let mut op_ids = std::collections::HashSet::new();
    for (path, item) in paths {
        for (method, op) in item.as_object().unwrap() {
            assert!(op["x-runewatt-scope"].is_string(), "{method} {path} has no x-runewatt-scope");
            assert!(op["tags"][0].is_string(), "{method} {path} has no area");
            assert!(op_ids.insert(op["operationId"].as_str().unwrap().to_owned()), "duplicate operationId at {path}");
        }
    }
    // Every declared, non-hidden built-in route is in the document with the scope actually enforced.
    for r in runewatt_api::builtin_routes().iter().filter(|r| !r.hidden) {
        let op = &paths[&r.path][r.method.as_str().to_lowercase()];
        assert_eq!(op["x-runewatt-scope"], r.need.as_scope_str(), "{} {}", r.method, r.path);
    }
    for p in [
        "/api/states/{entity_id}",
        "/api/services/{domain}/{service}",
        "/api/runewatt/tokens",
        "/api/mcp",
        "/api/runewatt/history",
    ] {
        assert!(paths.contains_key(p), "missing {p}");
    }
    let ws = doc["x-runewatt-websocket"].as_array().unwrap();
    for name in [
        "get_states",
        "call_service",
        "subscribe_entities",
        "runewatt/tokens/create",
        "runewatt/tokens/revoke",
        "history/history_during_period",
        "logbook/get_events",
        "logbook/event_stream",
    ] {
        let c =
            ws.iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("{name} missing from x-runewatt-websocket"));
        assert!(c["scope"].is_string() && c["params"].is_object());
    }
    // The audit trail's explicit lists name real commands, so a rename can't drop one silently.
    // (The plugin system's commands aren't registered here: plugins are off.)
    for name in runewatt_api::audit::listed().filter(|n| !n.starts_with("runewatt/plugins/") && *n != "scan_network") {
        assert!(
            ws.iter().any(|c| c["name"] == name) || op_ids.contains(name),
            "audit lists {name}, which isn't a command"
        );
    }
    // Every declared core command has a handler (none falls through to "unknown").
    let mut admin = connect(&server, &owner(&server)).await;
    for (i, c) in ws.iter().enumerate() {
        let name = c["name"].as_str().unwrap();
        if c["subscription"] == true || name.starts_with("runewatt/plugins/") || name == "ping" {
            continue;
        }
        let (r, _) = call(&mut admin, 100 + i as u64, json!({"type": name})).await;
        assert_ne!(r["error"]["code"], "unknown_command", "{name} is declared but not handled: {r}");
    }
    // The document needs a token.
    let resp = http().get(format!("http://{}/api/openapi.json", server.local_addr)).send().await.unwrap();
    assert_eq!(resp.status(), 401);
    server.shutdown().await.unwrap();
}

struct Mcp {
    url: String,
    token: String,
    session: String,
}

impl Mcp {
    async fn init(server: &Server, token: &str) -> Mcp {
        let url = format!("http://{}/api/mcp", server.local_addr);
        let resp = http()
            .post(&url)
            .bearer_auth(token)
            .header("accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let session = resp.headers()["mcp-session-id"].to_str().unwrap().to_owned();
        let v: Value = resp.json().await.unwrap();
        assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(v["result"]["serverInfo"]["name"], "runewatt");
        let m = Mcp { url, token: token.to_owned(), session };
        let resp = m.post(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
        assert_eq!(resp.status(), 202);
        m
    }

    async fn post(&self, body: Value) -> reqwest::Response {
        http()
            .post(&self.url)
            .bearer_auth(&self.token)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &self.session)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn rpc(&self, method: &str, params: Value) -> Value {
        let v: Value = self
            .post(json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params}))
            .await
            .json()
            .await
            .unwrap();
        assert!(v.get("error").is_none(), "{method}: {v}");
        v["result"].clone()
    }

    /// Call a tool; returns (isError, structured output).
    async fn tool(&self, name: &str, args: Value) -> (bool, Value) {
        let r = self.rpc("tools/call", json!({"name": name, "arguments": args})).await;
        let text = r["content"][0]["text"].as_str().unwrap();
        (r["isError"] == true, serde_json::from_str(text).unwrap())
    }
}

#[tokio::test]
async fn mcp_agent_learns_and_calls_the_api_within_its_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    // The UI's "AI assistant: lights" preset.
    let token = mint(&server, &["mcp", "states:read:*", "config:read", "services:call:light"]).await;
    let mcp = Mcp::init(&server, &token).await;

    let tools = mcp.rpc("tools/list", json!({})).await;
    let names: Vec<&str> = tools["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["list_api_areas", "describe_api", "read_api", "run_api", "find_entities"]);
    // Reads are marked read-only so a client can allow them without asking; changes are not.
    let annotation = |n: &str| {
        tools["tools"].as_array().unwrap().iter().find(|t| t["name"] == n).unwrap()["annotations"]["readOnlyHint"]
            .clone()
    };
    assert_eq!(annotation("read_api"), true);
    assert_eq!(annotation("run_api"), false);

    let (_, areas) = mcp.tool("list_api_areas", json!({})).await;
    let services = areas["areas"].as_array().unwrap().iter().find(|a| a["name"] == "services").expect("services area");
    assert!(services["operations"].as_u64().unwrap() >= 2);

    let (_, ops) = mcp.tool("describe_api", json!({"area": "services"})).await;
    let cs = ops["operations"].as_array().unwrap().iter().find(|o| o["operation_id"] == "call_service").unwrap();
    assert_eq!(cs["you_can_call"], true);
    assert_eq!(cs["tool"], "run_api");
    let (_, detail) = mcp.tool("describe_api", json!({"operation_id": "call_service"})).await;
    assert_eq!(detail["method"], "POST");
    assert_eq!(detail["tool"], "run_api");
    assert_eq!(detail["example"]["tool"], "run_api");
    assert_eq!(detail["scope"], "services:call:<domain>");
    assert!(detail["schemas"]["State"].is_object(), "referenced schemas included: {detail}");
    let (_, tok) = mcp.tool("describe_api", json!({"area": "tokens"})).await;
    assert!(
        tok["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["operation_id"] == "create_token" && o["you_can_call"] == false)
    );

    let (_, found) = mcp.tool("find_entities", json!({"query": "living lamp"})).await;
    assert_eq!(found["entities"][0]["entity_id"], LAMP, "{found}");
    assert_eq!(found["entities"][0]["area"], "Living Room");

    // read_api never changes anything, and run_api never just reads: each refuses the other's
    // operations before they reach the router, so a client that allows read_api freely is safe.
    let turn_on = json!({"operation_id": "call_service", "path_params": {"domain": "light", "service": "turn_on"}, "body": {"entity_id": LAMP}});
    let before = server.runewatt.states.get_str(LAMP).unwrap().last_updated;
    let (is_err, out) = mcp.tool("read_api", turn_on.clone()).await;
    assert!(is_err && out["error"].as_str().unwrap().contains("use run_api"), "{out}");
    assert_eq!(server.runewatt.states.get_str(LAMP).unwrap().last_updated, before, "read_api must not run a change");
    let (is_err, out) = mcp.tool("run_api", json!({"operation_id": "get_states"})).await;
    assert!(is_err && out["error"].as_str().unwrap().contains("use read_api"), "{out}");

    // Allowed: turn on the lamp.
    let (is_err, out) = mcp.tool("run_api", turn_on).await;
    assert!(!is_err && out["status"] == 200, "{out}");
    assert_eq!(server.runewatt.states.get_str(LAMP).unwrap().state, "on");
    // The pre-split call_api still works (unlisted) for existing clients.
    let (is_err, out) = mcp
        .tool("call_api", json!({"operation_id": "call_service", "path_params": {"domain": "light", "service": "turn_off"}, "body": {"entity_id": LAMP}}))
        .await;
    assert!(!is_err && out["status"] == 200, "{out}");
    assert_eq!(server.runewatt.states.get_str(LAMP).unwrap().state, "off");
    // Denied: unlock the door (no services:call:lock) — and the server says so.
    let (is_err, out) = mcp
        .tool("run_api", json!({"operation_id": "call_service", "path_params": {"domain": "lock", "service": "unlock"}, "body": {"entity_id": LOCK, "code": "1234"}}))
        .await;
    assert!(is_err && out["status"] == 401, "{out}");
    // Denied: minting a token through MCP (no tokens:manage).
    let (is_err, out) =
        mcp.tool("run_api", json!({"operation_id": "create_token", "body": {"name": "x", "scopes": ["admin"]}})).await;
    assert!(is_err && out["status"] == 401, "{out}");
    // Not callable through MCP at all: the MCP endpoint itself, the WebSocket, the API document.
    for op in ["mcp", "websocket", "get_openapi"] {
        for tool in ["read_api", "run_api", "call_api"] {
            let (is_err, out) = mcp.tool(tool, json!({"operation_id": op})).await;
            assert!(is_err && out["error"].as_str().unwrap().contains("Unknown operation_id"), "{tool} {op}: {out}");
        }
    }
    // Path params are encoded, never path-traversed.
    let (_, out) =
        mcp.tool("read_api", json!({"operation_id": "get_state", "path_params": {"entity_id": "../../config"}})).await;
    assert_eq!(out["status"], 404, "{out}");

    // Sessions belong to their token; GET has no stream; SSE-only clients get an event stream.
    let other = mint(&server, &["mcp"]).await;
    let resp = http()
        .post(&mcp.url)
        .bearer_auth(&other)
        .header("mcp-session-id", &mcp.session)
        .json(&json!({"jsonrpc": "2.0", "id": 9, "method": "ping"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 404);
    let resp = http().get(&mcp.url).bearer_auth(&token).send().await.unwrap();
    assert_eq!(resp.status(), 405);
    let resp = http()
        .post(&mcp.url)
        .bearer_auth(&token)
        .header("accept", "text/event-stream")
        .json(&json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.headers()["content-type"], "text/event-stream");
    assert!(resp.text().await.unwrap().starts_with("event: message\ndata: {"));
    // Unknown tools and methods are JSON-RPC errors.
    let v: Value = mcp
        .post(json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "rm_rf"}}))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(v["error"]["code"], -32602);
    let v: Value = mcp.post(json!({"jsonrpc": "2.0", "id": 5, "method": "resources/list"})).await.json().await.unwrap();
    assert_eq!(v["error"]["code"], -32601);
    let resp = http().delete(&mcp.url).bearer_auth(&token).header("mcp-session-id", &mcp.session).send().await.unwrap();
    assert_eq!(resp.status(), 204);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn settings_are_admin_only_apply_and_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let token = owner(&server);
    let mut ws = connect(&server, &token).await;

    let (r, _) = call(&mut ws, 1, json!({"type": "runewatt/settings/get"})).await;
    assert_eq!(r["success"], true, "{r}");
    let get = |v: &Value, k: &str| v["settings"].as_array().unwrap().iter().find(|s| s["key"] == k).cloned().unwrap();
    assert_eq!(get(&r["result"], "demo")["value"], true);

    // Home settings are HA's core config: get_config sees them straight away.
    let (r, _) = call(
        &mut ws,
        2,
        json!({"type": "runewatt/settings/update", "changes": {"location_name": "Cabin", "demo": false}}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    assert_eq!(r["result"]["restart_pending"], json!(["demo"]));
    let (c, _) = call(&mut ws, 3, json!({"type": "get_config"})).await;
    assert_eq!(c["result"]["location_name"], "Cabin");

    // Refused values change nothing.
    let (r, _) = call(
        &mut ws,
        4,
        json!({"type": "runewatt/settings/update", "changes": {"max_entities": 0, "location_name": "Shed"}}),
    )
    .await;
    assert_eq!(r["success"], false, "{r}");
    let (c, _) = call(&mut ws, 5, json!({"type": "get_config"})).await;
    assert_eq!(c["result"]["location_name"], "Cabin");

    // Not for limited tokens, even ones that can read the config.
    let limited = mint(&server, &["config:read", "states:read:*"]).await;
    let mut lw = connect(&server, &limited).await;
    for (i, ty) in ["runewatt/settings/get", "runewatt/settings/update"].into_iter().enumerate() {
        let (r, _) = call(&mut lw, 10 + i as u64, json!({"type": ty, "changes": {"demo": true}})).await;
        assert_eq!(r["error"]["code"], "unauthorized", "{ty}: {r}");
    }
    drop(lw);
    drop(ws);
    server.shutdown().await.unwrap();

    // The flag says demo, the saved setting says no demo: the setting wins after a restart.
    let server = start_plain(&dir).await;
    // Its entities come back only as `unavailable` placeholders; nothing drives them.
    let lamp = server.runewatt.states.get(&runewatt_core::EntityId::new(LAMP).unwrap());
    assert!(lamp.as_ref().is_none_or(|s| s.state == "unavailable"), "the demo ran: {lamp:?}");
    let mut ws = connect(&server, &owner_token(&dir)).await;
    let (r, _) = call(&mut ws, 1, json!({"type": "runewatt/settings/get"})).await;
    assert_eq!(r["result"]["restart_pending"], json!([]));
    assert_eq!(get(&r["result"], "demo")["saved"], true);
    let (c, _) = call(&mut ws, 2, json!({"type": "get_config"})).await;
    assert_eq!(c["result"]["location_name"], "Cabin");
    drop(ws);
    server.shutdown().await.unwrap();
}

/// Start without the test's extra entities (the demo may be off).
async fn start_plain(dir: &tempfile::TempDir) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

fn owner_token(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join(runewatt_server::INITIAL_TOKEN_FILE)).unwrap().trim().to_owned()
}

/// The activity log says who changed what and through which door: an agent's MCP call, the
/// owner's WebSocket call and a REST write are each attributed, the state changes that follow
/// from a call inherit its actor, and a narrow viewer sees only what it may read.
#[tokio::test]
async fn activity_log_attributes_changes_to_their_token_and_transport() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner_token = owner(&server);
    let mut ws = connect(&server, &owner_token).await;
    let (r, _) = call(
        &mut ws,
        1,
        json!({"type": "runewatt/tokens/create", "name": "house-agent", "kind": "mcp",
        "scopes": ["mcp", "states:read:*", "services:call:light"]}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    let agent = r["result"]["token"].as_str().unwrap().to_owned();
    let agent_id = r["result"]["record"]["id"].as_str().unwrap().to_owned();
    let viewer = mint(&server, &["history:read", "states:read:light.*"]).await;

    // The agent turns the lamp on through MCP; the owner turns it off over the WebSocket and
    // unlocks the door over REST.
    let mcp = Mcp::init(&server, &agent).await;
    let (is_err, out) = mcp
        .tool("run_api", json!({"operation_id": "call_service", "path_params": {"domain": "light", "service": "turn_on"}, "body": {"entity_id": LAMP}}))
        .await;
    assert!(!is_err, "{out}");
    let (r, _) = call(
        &mut ws,
        2,
        json!({"type": "call_service", "domain": "light", "service": "turn_off", "target": {"entity_id": LAMP}}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    let (st, _) =
        rest(&server, &owner_token, "POST", &format!("/api/states/{LOCK}"), Some(json!({"state": "unlocked"}))).await;
    assert_eq!(st, 200);

    // The log follows the bus asynchronously.
    let mut all = Value::Null;
    for _ in 0..50 {
        let (st, v) = rest(&server, &owner_token, "GET", "/api/runewatt/activity", None).await;
        assert_eq!(st, 200, "{v}");
        if v.as_array().unwrap().iter().any(|e| e["entity_id"] == LOCK) {
            all = v;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let entries = all.as_array().expect("activity entries appeared");
    let find = |pred: &dyn Fn(&Value) -> bool| entries.iter().find(|e| pred(e)).cloned();

    let call_entry = find(&|e| e["kind"] == "service_call" && e["service"] == "turn_on").expect("the agent's call");
    assert_eq!(call_entry["actor"]["via"], "mcp", "{call_entry}");
    assert_eq!(call_entry["actor"]["token_kind"], "mcp");
    assert_eq!(call_entry["actor"]["token_name"], "house-agent", "admins see token names");
    assert_eq!(call_entry["entity_ids"], json!([LAMP]));
    assert_eq!(call_entry["direct"], true);
    let on = find(&|e| e["kind"] == "state_changed" && e["entity_id"] == LAMP && e["to"] == "on").expect("lamp on");
    assert_eq!(on["actor"]["via"], "mcp", "the state change inherits the call's actor: {on}");
    let off = find(&|e| e["kind"] == "state_changed" && e["entity_id"] == LAMP && e["to"] == "off").expect("lamp off");
    assert_eq!(off["actor"]["via"], "websocket", "{off}");
    let unlock = find(&|e| e["entity_id"] == LOCK).unwrap();
    assert_eq!((unlock["to"].as_str(), unlock["actor"]["via"].as_str()), (Some("unlocked"), Some("rest")), "{unlock}");
    // Newest first.
    let pos = |e: &Value| entries.iter().position(|x| x == e).unwrap();
    assert!(pos(&unlock) < pos(&off) && pos(&off) < pos(&on), "newest first");

    // Filters.
    let (_, v) = rest(&server, &owner_token, "GET", "/api/runewatt/activity?via=mcp", None).await;
    assert!(
        !v.as_array().unwrap().is_empty() && v.as_array().unwrap().iter().all(|e| e["actor"]["via"] == "mcp"),
        "{v}"
    );
    let (_, v) = rest(&server, &owner_token, "GET", &format!("/api/runewatt/activity?entity_id={LOCK}"), None).await;
    assert!(v.as_array().unwrap().iter().all(|e| e["entity_id"] == LOCK), "{v}");
    let (st, _) = rest(&server, &owner_token, "GET", "/api/runewatt/activity?via=carrier-pigeon", None).await;
    assert_eq!(st, 400);
    // The same over the WebSocket (the web app's "Recent activity" for a token).
    let (r, _) = call(&mut ws, 3, json!({"type": "runewatt/activity/list", "token_id": agent_id, "limit": 10})).await;
    let mine = r["result"].as_array().unwrap_or_else(|| panic!("{r}"));
    assert!(mine.len() >= 2 && mine.iter().all(|e| e["actor"]["token_id"] == agent_id.as_str()), "{r}");
    let (r, _) = call(&mut ws, 4, json!({"type": "runewatt/activity/list", "limit": 0})).await;
    assert_eq!(r["success"], false, "{r}");

    // A narrow viewer: lights only, and no other token's name or id.
    let (_, v) = rest(&server, &viewer, "GET", "/api/runewatt/activity", None).await;
    let seen = v.as_array().unwrap();
    assert!(seen.iter().any(|e| e["entity_id"] == LAMP), "{v}");
    assert!(!seen.iter().any(|e| e["entity_id"] == LOCK || e["entity_ids"].to_string().contains(LOCK)), "{v}");
    assert!(seen.iter().all(|e| e["actor"].get("token_name").is_none() && e["actor"].get("token_id").is_none()), "{v}");
    // The agent has no history:read, so it can't read the log (through MCP or otherwise).
    let (is_err, out) = mcp.tool("read_api", json!({"operation_id": "get_activity"})).await;
    assert!(is_err && out["status"] == 401, "{out}");
    server.shutdown().await.unwrap();
}

/// Settings changes are in the audit trail with who made them, through which door, on what and
/// whether they worked, never with the values they set; only admins (and the token itself) see them.
#[tokio::test]
async fn settings_changes_are_audited_without_their_values() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner_token = owner(&server);
    let mut ws = connect(&server, &owner_token).await;
    let (r, _) = call(&mut ws, 1, json!({"type": "config/area_registry/create", "name": "Pantry"})).await;
    assert_eq!(r["success"], true, "{r}");
    let (r, _) = call(
        &mut ws,
        2,
        json!({"type": "config/entity_registry/update", "entity_id": LAMP, "name": "Reading lamp", "icon": "mdi:lamp"}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    let (r, _) = call(&mut ws, 3, json!({"type": "config/area_registry/delete", "area_id": "no_such_area"})).await;
    assert_eq!(r["success"], false, "{r}");
    let (r, _) =
        call(&mut ws, 4, json!({"type": "runewatt/tokens/create", "name": "spare", "scopes": ["history:read"]})).await;
    assert_eq!(r["success"], true, "{r}");
    let spare = r["result"]["token"].as_str().unwrap().to_owned();
    // Reads aren't changes.
    let (r, _) = call(&mut ws, 5, json!({"type": "runewatt/tokens/list"})).await;
    assert_eq!(r["success"], true, "{r}");

    let (st, v) = rest(&server, &owner_token, "GET", "/api/runewatt/activity?audit=true", None).await;
    assert_eq!(st, 200, "{v}");
    let log = v.as_array().unwrap();
    assert!(log.iter().all(|e| e["kind"] == "change" || e["kind"] == "system"), "{v}");
    let commands: Vec<&str> = log.iter().filter_map(|e| e["command"].as_str()).collect();
    assert_eq!(
        commands,
        [
            "runewatt/tokens/create",
            "config/area_registry/delete",
            "config/entity_registry/update",
            "config/area_registry/create"
        ],
        "newest first, reads left out: {v}"
    );
    let rename = &log[2];
    assert_eq!(rename["target"], json!({"entity_id": LAMP, "name": "Reading lamp"}), "{rename}");
    assert_eq!(rename["fields"], json!(["icon"]), "other fields by name only: {rename}");
    assert_eq!(rename["entity_ids"], json!([LAMP]));
    assert_eq!((rename["ok"].as_bool(), rename["actor"]["via"].as_str()), (Some(true), Some("websocket")));
    assert_eq!(log[1]["ok"], false, "a failed change is kept, with why: {}", log[1]);
    assert!(log[1]["error"].is_string());
    assert!(log.iter().any(|e| e["kind"] == "system" && e["event"] == "started"), "the start is in it: {v}");
    // The same entries for the entity, alongside its state changes.
    let (_, v) = rest(&server, &owner_token, "GET", &format!("/api/runewatt/activity?entity_id={LAMP}"), None).await;
    assert!(v.as_array().unwrap().iter().any(|e| e["command"] == "config/entity_registry/update"), "{v}");
    // A token without admin sees none of the owner's changes, nor the server's.
    let (_, v) = rest(&server, &spare, "GET", "/api/runewatt/activity?audit=true", None).await;
    assert_eq!(v, json!([]), "{v}");
    server.shutdown().await.unwrap();
}

/// The bulk-change guard: an agent's unlock answers with a preview and a code, changing
/// nothing; the same call with the code runs it, once.
#[tokio::test]
async fn an_agent_must_confirm_an_unlock_with_the_code_its_preview_gave() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let rw = server.runewatt.clone();
    let desc = runewatt_core::ServiceDescription::default();
    let services = rw.services.clone();
    services
        .register_fn("lock", "unlock", desc, move |_call| {
            let rw = rw.clone();
            async move {
                let a = rw.states.get_str(LOCK).unwrap().attributes.clone();
                rw.states
                    .set(runewatt_core::EntityId::new(LOCK).unwrap(), "unlocked", a, SetStateOptions::default())
                    .unwrap();
                Ok(None)
            }
        })
        .unwrap();
    let token = mint(&server, &["mcp", "states:read:*", "services:call:lock"]).await;
    let mcp = Mcp::init(&server, &token).await;
    let unlock = json!({"operation_id": "call_service", "path_params": {"domain": "lock", "service": "unlock"}, "body": {"entity_id": LOCK}});

    let (is_err, out) = mcp.tool("run_api", unlock.clone()).await;
    assert!(!is_err && out["confirm_required"] == true && out["done"] == false, "{out}");
    assert_eq!(out["preview"]["entities"][0]["entity_id"], LOCK, "{out}");
    assert_eq!(server.runewatt.states.get_str(LOCK).unwrap().state, "locked", "nothing yet");
    let code = out["confirm"].as_str().unwrap().to_owned();

    // A wrong code, or the code with other arguments, doesn't run it.
    let mut wrong = unlock.clone();
    wrong["confirm"] = json!("0".repeat(32));
    let (is_err, out) = mcp.tool("run_api", wrong).await;
    assert!(is_err && out["error"].as_str().unwrap().contains("confirm code"), "{out}");
    let mut with = unlock.clone();
    with["confirm"] = json!(code);
    let (is_err, out) = mcp.tool("run_api", with.clone()).await;
    assert!(!is_err && out["status"] == 200, "{out}");
    assert_eq!(server.runewatt.states.get_str(LOCK).unwrap().state, "unlocked");
    // Once only.
    let (is_err, _) = mcp.tool("run_api", with).await;
    assert!(is_err);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_server_log_is_admin_only_and_never_keeps_a_token() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let config = mint(&server, &["config:read", "states:read:*"]).await;
    let admin = owner(&server);
    // What a careless log line would leak: it's redacted before it's kept.
    runewatt_server::server_log::global().push(
        runewatt_server::server_log::LogLevel::Warning,
        "test",
        &format!("rejected Authorization: Bearer {config} and password=hunter2"),
    );

    let (got, _) = rest(&server, &config, "GET", "/api/error_log", None).await;
    assert_eq!(got, 401);
    let (got, body) = rest(&server, &admin, "GET", "/api/error_log", None).await;
    assert_eq!(got, 200);
    let text = body.as_str().unwrap();
    assert!(text.contains("rejected Authorization: [redacted]"), "{text}");
    assert!(!text.contains(&config) && !text.contains("hunter2"), "{text}");

    let mut ws = connect(&server, &config).await;
    let (r, _) = call(&mut ws, 1, json!({"type": "runewatt/logs"})).await;
    assert_eq!(r["error"]["code"], "unauthorized", "{r}");
    let (r, _) = call(&mut ws, 2, json!({"type": "runewatt/logs/subscribe"})).await;
    assert_eq!(r["error"]["code"], "unauthorized", "{r}");

    let mut ws = connect(&server, &admin).await;
    let (r, _) = call(&mut ws, 1, json!({"type": "runewatt/logs", "limit": 0})).await;
    assert_eq!(r["success"], false, "{r}");
    let (r, _) = call(&mut ws, 2, json!({"type": "runewatt/logs", "level": "warning", "query": "REJECTED"})).await;
    let records = r["result"]["records"].as_array().unwrap();
    assert!(records.iter().any(|x| x["level"] == "warning" && x["target"] == "test"), "{r}");
    assert!(!r.to_string().contains(&config), "{r}");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn health_and_restart_are_admin_only() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let config = mint(&server, &["config:read", "states:read:*"]).await;
    let mut ws = connect(&server, &config).await;
    for (i, ty) in ["runewatt/health", "runewatt/restart"].into_iter().enumerate() {
        let (r, _) = call(&mut ws, 1 + i as u64, json!({"type": ty, "confirm": true})).await;
        assert_eq!(r["error"]["code"], "unauthorized", "{ty}: {r}");
    }
    let mut ws = connect(&server, &owner(&server)).await;
    let (r, _) = call(&mut ws, 1, json!({"type": "runewatt/health"})).await;
    assert_eq!(r["success"], true, "{r}");
    let h = &r["result"];
    assert_eq!(h["version"], env!("CARGO_PKG_VERSION"));
    assert!(h["uptime_secs"].is_u64() && h["counts"]["entities"].as_u64().unwrap() > 0, "{h}");
    assert!(h["databases"].is_array() && h["updates"].is_object() && h["lan_agent"]["configured"] == false, "{h}");
    // Restarting takes a confirmation.
    let (r, _) = call(&mut ws, 2, json!({"type": "runewatt/restart"})).await;
    assert_eq!(r["success"], false, "{r}");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn zones_are_listed_to_readers_and_changed_by_admins() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, &owner(&server)).await;
    let (r, _) = call(
        &mut admin,
        1,
        json!({"type": "zone/create", "name": "Work", "latitude": 52.0, "longitude": 4.0, "radius": 250}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    let id = r["result"]["id"].as_str().unwrap().to_owned();
    // Out of bounds is refused.
    let (r, _) = call(&mut admin, 2, json!({"type": "zone/update", "zone_id": id, "radius": 1_000_000})).await;
    assert_eq!(r["success"], false, "{r}");

    let reader = mint(&server, &["config:read", "states:read:*"]).await;
    let mut ws = connect(&server, &reader).await;
    let (r, _) = call(&mut ws, 1, json!({"type": "zone/list"})).await;
    assert_eq!(r["result"][0]["name"], "Work", "{r}");
    let tries = [
        json!({"type": "zone/create", "name": "Gym", "latitude": 1.0, "longitude": 1.0}),
        json!({"type": "zone/update", "zone_id": id, "radius": 10}),
        json!({"type": "zone/delete", "zone_id": id}),
    ];
    for (i, m) in tries.into_iter().enumerate() {
        let (r, _) = call(&mut ws, 2 + i as u64, m.clone()).await;
        assert_eq!(r["error"]["code"], "unauthorized", "{m}: {r}");
    }
    // A token for lights only learns no places.
    let lights = mint(&server, &["states:read:light.*"]).await;
    let mut ws = connect(&server, &lights).await;
    let (r, _) = call(&mut ws, 1, json!({"type": "zone/list"})).await;
    assert_eq!(r["result"], json!([]), "{r}");

    let (r, _) = call(&mut admin, 3, json!({"type": "zone/delete", "zone_id": id})).await;
    assert_eq!(r["success"], true, "{r}");
    server.shutdown().await.unwrap();
}
