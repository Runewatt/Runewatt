//! plugins:read / plugins:manage proofs (real server, real wasm plugin).
use futures::{SinkExt, StreamExt};
use runewatt_server::plugins::{self, Grants, PluginOptions};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
const THERMO: &str = "dev.runewatt.examples.virtual_thermostat";

fn pdir() -> PathBuf {
    PathBuf::from("/home/claude/runewatt/plugins")
}

async fn start(dir: &tempfile::TempDir) -> Server {
    plugins::cli_trust_add(dir.path(), &pdir().join("dev-keys/dev.pub.json")).unwrap();
    // "api_key" stands in for any credential a plugin config carries (format: password).
    plugins::cli_install(dir.path(), &pdir().join("dist/virtual-thermostat.rwp"), Grants::Some(vec![]), false,
        Some(json!({"name": "Den", "tick_ms": 200, "ambient": 15}))).unwrap();
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: PluginOptions { indexes: vec![pdir().join("dist/index.json")], ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

async fn recv(ws: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_secs(20), ws.next()).await.expect("timeout") {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            Some(Ok(_)) => continue,
            other => panic!("closed: {other:?}"),
        }
    }
}
async fn connect(server: &Server, token: &str) -> Ws {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    recv(&mut ws).await;
    ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_ok");
    ws
}
async fn call(ws: &mut Ws, id: u64, mut msg: Value) -> Value {
    msg["id"] = json!(id);
    ws.send(Message::Text(msg.to_string().into())).await.unwrap();
    loop {
        let m = recv(ws).await;
        if m["id"] == id && (m["type"] == "result" || m["type"] == "pong") {
            return m;
        }
    }
}
async fn mint(server: &Server, scopes: &[&str]) -> String {
    let mut ws = connect(server, server.initial_token.as_ref().unwrap()).await;
    let r = call(&mut ws, 1, json!({"type": "runewatt/tokens/create", "name": "poc", "scopes": scopes})).await;
    r["result"]["token"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugins_read_sees_config_and_plugins_manage_grants_beyond_own_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;

    // 1. A "low risk" plugins:read token (also over REST/MCP) receives every plugin's config.
    let reader = mint(&server, &["plugins:read"]).await;
    let list: Value = reqwest::Client::new()
        .get(format!("http://{}/api/runewatt/plugins", server.local_addr))
        .bearer_auth(&reader)
        .send().await.unwrap().json().await.unwrap();
    let t = list.as_array().unwrap().iter().find(|p| p["plugin_id"] == THERMO).unwrap();
    println!("plugins:read sees config: {}", t["config"]);
    assert_eq!(t["config"]["name"], "Den");

    // 2. A plugins:manage token that can read no entity and call no service grants a plugin
    //    entities:read:sensor.* + events:subscribe:state_changed (both beyond its own scopes).
    let mgr = mint(&server, &["plugins:manage"]).await;
    let mut ws = connect(&server, &mgr).await;
    let r = call(&mut ws, 1, json!({"type": "runewatt/plugins/set_grants", "plugin_id": THERMO,
        "grants": ["entities:read:sensor.*", "events:subscribe:state_changed"]})).await;
    println!("set_grants by plugins:manage-only token: success={} grants={}", r["success"], r["result"]["grants"]);
    assert_eq!(r["success"], true, "{r}");
    assert!(r["result"]["grants"].as_array().unwrap().iter().any(|g| g == "entities:read:sensor.*"));
    let r = call(&mut ws, 2, json!({"type": "get_states"})).await;
    assert_eq!(r["success"], false, "while the token itself can't read any state: {r}");
}

/// F-L: every dashboards:read call that touches themes re-reads, re-parses and re-verifies
/// every installed theme pack from disk (theme_packages()), so a dashboards:read token can
/// burn server CPU cheaply.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn theme_list_reverifies_packs_on_every_call() {
    let dir = tempfile::tempdir().unwrap();
    plugins::cli_trust_add(dir.path(), &pdir().join("dev-keys/dev.pub.json")).unwrap();
    for p in ["theme-linen.rwp", "theme-neon-arcade.rwp"] {
        plugins::cli_install(dir.path(), &pdir().join("dist").join(p), Grants::Some(vec![]), false, None).unwrap();
    }
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: PluginOptions::default(),
        ..Default::default()
    }).await.unwrap();
    let t = mint(&server, &["dashboards:read"]).await;
    let mut ws = connect(&server, &t).await;
    let r = call(&mut ws, 1, json!({"type": "runewatt/dashboards/themes/list"})).await;
    assert_eq!(r["success"], true, "{r}");
    println!("themes: {}", r["result"].as_array().unwrap().len());
    let n = 40u64;
    let t0 = std::time::Instant::now();
    for i in 0..n { let r = call(&mut ws, 10 + i, json!({"type": "ping"})).await; if i == 0 { println!("ping {r}"); } }
    let ping = t0.elapsed();
    let t0 = std::time::Instant::now();
    for i in 0..n { let t1 = std::time::Instant::now(); let r = call(&mut ws, 100 + i, json!({"type": "runewatt/dashboards/themes/list"})).await; if i < 3 { println!("list {i}: {:?} ok={}", t1.elapsed(), r["success"]); } }
    let list = t0.elapsed();
    println!("{n} pings: {ping:?}; {n} themes/list: {list:?} ({:?} each)", list / n as u32);
}
