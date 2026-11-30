//! v0.4 review, accounts and network edges, finding H1: a phone registered with a narrow API
//! token gets more than the token allows.
//!
//! Where it goes: crates/runewatt-server/tests/integration/review4_mobile_app_scope.rs, with
//! `mod review4_mobile_app_scope;` added to tests/integration/main.rs. Run in CI:
//! `cargo test -p runewatt-server --test integration review4_mobile_app_scope::`.
//!
//! It asserts the fixed behavior, so it fails on v0.3.158. It passes with either fix: refusing to
//! register a phone with a token that isn't a full account session, or keeping each webhook
//! command inside the token's scopes.

use futures::{SinkExt, StreamExt};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn start(dir: &tempfile::TempDir) -> Server {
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

async fn recv(ws: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("timeout waiting for a message") {
            None | Some(Err(_) | Ok(Message::Close(_))) => return json!({"type": "__closed"}),
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            Some(Ok(_)) => continue,
        }
    }
}

async fn connect(server: &Server, token: &str) -> Ws {
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_required");
    ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_ok");
    ws
}

/// Send `msg` with `id` and return its result message (success or not).
async fn call(ws: &mut Ws, id: u64, mut msg: Value) -> Value {
    msg["id"] = json!(id);
    ws.send(Message::Text(msg.to_string().into())).await.unwrap();
    loop {
        let m = recv(ws).await;
        if m["id"] == id && m["type"] == "result" {
            return m;
        }
    }
}

fn url(server: &Server, path: &str) -> String {
    format!("http://{}{path}", server.local_addr)
}

async fn post(server: &Server, path: &str, token: Option<&str>, body: Value) -> (u16, Value) {
    let mut req = reqwest::Client::new().post(url(server, path)).json(&body);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

async fn get(server: &Server, path: &str, token: &str) -> (u16, Value) {
    let resp = reqwest::Client::new().get(url(server, path)).bearer_auth(token).send().await.unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap_or(Value::Null))
}

fn registration(name: &str, device_id: &str) -> Value {
    json!({
        "app_id": "io.homeassistant.companion.android", "app_name": "Home Assistant", "app_version": "2026.11.1",
        "device_name": name, "manufacturer": "Google", "model": "Pixel 8", "os_name": "Android",
        "os_version": "16", "device_id": device_id, "supports_encryption": false, "app_data": {},
    })
}

async fn hook(server: &Server, webhook: &str, ty: &str, data: Value) -> (u16, Value) {
    post(server, &format!("/api/webhook/{webhook}"), None, json!({"type": ty, "data": data})).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_narrow_token_gets_nothing_more_through_a_phone() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner_token = server.initial_token.clone().unwrap();
    let mut owner = connect(&server, &owner_token).await;

    // A token that may only read lights, as for a wall display or an agent.
    let r = call(&mut owner, 1, json!({"type": "runewatt/tokens/create", "name": "wall", "scopes": ["states:read:light.*"]}))
        .await;
    assert_eq!(r["success"], true, "{r}");
    let narrow = r["result"]["token"].as_str().unwrap().to_owned();

    // The front doors it has, all closed to this token.
    let mut ws = connect(&server, &narrow).await;
    let r = call(&mut ws, 1, json!({"type": "runewatt/tag/scanned", "tag_id": "front-door"})).await;
    assert_eq!(r["success"], false, "runewatt/tag/scanned needs services:call: {r}");
    assert!(post(&server, "/api/events/tag_scanned", Some(&narrow), json!({"tag_id": "front-door"})).await.0 >= 400);
    assert!(get(&server, "/api/config", &narrow).await.0 >= 400, "no config:read");

    // The owner listens for tag scans, and for a marker that says the phone's calls are done.
    for (id, ty) in [(2, "tag_scanned"), (3, "review_marker")] {
        let r = call(&mut owner, id, json!({"type": "subscribe_events", "event_type": ty})).await;
        assert_eq!(r["success"], true, "{r}");
    }
    let me = call(&mut owner, 4, json!({"type": "auth/current_user"})).await;
    let owner_id = me["result"]["id"].as_str().unwrap().to_owned();

    let (status, reg) =
        post(&server, "/api/mobile_app/registrations", Some(&narrow), registration("Wall Phone", "wall-1")).await;
    if status != 201 {
        // Fixed by refusing the registration.
        assert!((400..500).contains(&status), "{status} {reg}");
        return;
    }
    let webhook = reg["webhook_id"].as_str().unwrap().to_owned();

    // 1. A tag scan, which would start a `tag` trigger's automation (unlock the front door).
    let _ = hook(&server, &webhook, "scan_tag", json!({"tag_id": "front-door"})).await;

    // 2. The home's location: what config:read guards.
    let (_, config) = hook(&server, &webhook, "get_config", json!({})).await;
    assert!(config.get("latitude").is_none(), "get_config gave a token without config:read the home's location: {config}");

    // 3. The zones, with their positions: states it may not read.
    let (_, zones) = hook(&server, &webhook, "get_zones", json!([])).await;
    assert!(
        zones.as_array().is_none_or(|z| z.is_empty()),
        "get_zones gave zone states to a token that can only read lights: {zones}"
    );

    // 4. Where the owner is: the phone's tracker joined the owner's person.
    let _ = hook(&server, &webhook, "update_location", json!({"location_name": "home"})).await;
    let list = call(&mut owner, 5, json!({"type": "person/list"})).await;
    let mine = list["result"]["storage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["user_id"] == owner_id.as_str())
        .cloned()
        .unwrap();
    assert!(
        !mine["device_trackers"].as_array().unwrap().iter().any(|t| t == "device_tracker.wall_phone"),
        "a phone registered with a narrow token now decides whether the owner is home: {mine}"
    );

    // Did the scan reach the bus? Everything it fired comes before the marker.
    assert!(post(&server, "/api/events/review_marker", Some(&owner_token), json!({})).await.0 < 300);
    loop {
        let m = recv(&mut owner).await;
        assert_ne!(m["type"], "__closed");
        if m["type"] != "event" {
            continue;
        }
        let ty = m["event"]["event_type"].as_str().unwrap_or("");
        assert_ne!(ty, "tag_scanned", "a token without services:call or events:fire fired tag_scanned: {m}");
        if ty == "review_marker" {
            break;
        }
    }
}
