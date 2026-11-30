//! Scripts end to end against a real server: saved (checked, least privilege), run by their own
//! service (waiting) and by `script.turn_on` (not waiting) with fields as variables, stopped by
//! `script.turn_off`, kept across a restart, and deleted.

use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const LAMP: &str = "light.living_room_lamp";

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

fn owner(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join(runewatt_server::INITIAL_TOKEN_FILE)).unwrap().trim().to_owned()
}

async fn rest(server: &Server, token: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let url = format!("http://{}{path}", server.local_addr);
    let mut rb = reqwest::Client::new().request(method.parse().unwrap(), &url).bearer_auth(token);
    if let Some(b) = body {
        rb = rb.json(&b);
    }
    let resp = rb.send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

fn mint(server: &Server, scopes: &[&str]) -> String {
    let owner = server.auth.users().into_iter().find(|u| u.is_admin).unwrap();
    let p = server
        .auth
        .principal_by_token_id(&server.auth.tokens().into_iter().find(|t| t.user_id == owner.id).unwrap().id)
        .unwrap();
    let (_, token) = server
        .auth
        .mint(
            &p,
            runewatt_api::auth::MintRequest {
                name: "test".into(),
                scopes: scopes.iter().map(ToString::to_string).collect(),
                expiry: runewatt_api::auth::Expiry::Default,
                kind: runewatt_api::auth::TokenKind::User,
                pin: None,
            },
        )
        .unwrap();
    token
}

fn state(server: &Server, id: &str) -> String {
    server.runewatt.states.get_str(id).map(|s| s.state.clone()).unwrap_or_default()
}

async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for {what}");
}

/// Lamp off, a pause, then the lamp to the brightness given as a field.
fn dim() -> Value {
    json!({"alias": "Dim the lamp", "icon": "mdi:lamp", "mode": "restart",
        "fields": {"level": {"description": "Brightness", "example": 40, "selector": {"number": {"min": 1, "max": 255}}}},
        "sequence": [
            {"action": "light.turn_off", "target": {"entity_id": LAMP}},
            {"delay": {"milliseconds": 400}},
            {"action": "light.turn_on", "target": {"entity_id": LAMP}, "data": {"brightness": "{{ level }}"}}]})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scripts_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(&dir).await;
    let owner = owner(&dir);

    // Checked when saved: problems point into the script, and a token can't save a script
    // that does more than it could.
    let (st, v) = rest(
        &s,
        &owner,
        "PUT",
        "/api/runewatt/scripts/broken",
        Some(json!({"alias": "Broken", "sequence": [{"delay": "soon"}]})),
    )
    .await;
    assert_eq!(st, 400, "{v}");
    assert!(v["problems"].as_array().unwrap().iter().any(|p| p["path"] == "/sequence/0/delay"), "{v}");
    let narrow = mint(&s, &["automations:write", "automations:read", "states:read:*", "services:call:switch"]);
    let (st, v) = rest(&s, &narrow, "PUT", "/api/runewatt/scripts/dim", Some(dim())).await;
    assert_eq!(st, 403, "{v}");
    let (st, v) = rest(&s, &owner, "PUT", "/api/runewatt/scripts/turn_on", Some(dim())).await;
    assert_eq!(st, 400, "{v}");

    let (st, v) = rest(&s, &owner, "PUT", "/api/runewatt/scripts/dim", Some(dim())).await;
    assert_eq!(st, 200, "{v}");
    assert!(v["scopes"].as_array().unwrap().contains(&json!("services:call:light.turn_on")), "{v}");
    assert_eq!(state(&s, "script.dim"), "off");
    let attrs = s.runewatt.states.get_str("script.dim").unwrap().attributes.clone();
    assert_eq!((attrs["friendly_name"].clone(), attrs["icon"].clone()), (json!("Dim the lamp"), json!("mdi:lamp")));
    let (_, services) = rest(&s, &owner, "GET", "/api/services", None).await;
    let script = services.as_array().unwrap().iter().find(|d| d["domain"] == "script").unwrap();
    assert!(script["services"]["dim"]["fields"]["level"].is_object(), "{script}");

    // Its own service waits for it to finish.
    let t = Instant::now();
    let (st, v) = rest(&s, &owner, "POST", "/api/services/script/dim", Some(json!({"level": 40}))).await;
    assert_eq!(st, 200, "{v}");
    assert!(t.elapsed() >= Duration::from_millis(400), "returned before the script finished");
    assert_eq!(state(&s, LAMP), "on");
    assert_eq!(s.runewatt.states.get_str(LAMP).unwrap().attributes["brightness"], 40);
    assert_eq!(state(&s, "script.dim"), "off");

    // script.turn_on doesn't wait; it's on while it runs; turn_off stops it part way.
    let (st, _) = rest(
        &s,
        &owner,
        "POST",
        "/api/services/script/turn_on",
        Some(json!({"entity_id": "script.dim", "variables": {"level": 90}})),
    )
    .await;
    assert_eq!(st, 200);
    until("the script running", || state(&s, "script.dim") == "on").await;
    until("the lamp off", || state(&s, LAMP) == "off").await;
    rest(&s, &owner, "POST", "/api/services/script/turn_off", Some(json!({"entity_id": "script.dim"}))).await;
    until("the script stopped", || state(&s, "script.dim") == "off").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(state(&s, LAMP), "off", "stopped before turning the lamp back on");
    let (_, traces) = rest(&s, &owner, "GET", "/api/runewatt/scripts/dim/traces", None).await;
    let outcomes: Vec<&str> = traces.as_array().unwrap().iter().map(|t| t["outcome"].as_str().unwrap()).collect();
    assert_eq!(outcomes, ["aborted", "finished"], "{traces}");

    // The change is the script's, for whoever saved it.
    let (_, log) = rest(&s, &owner, "GET", &format!("/api/runewatt/activity?entity_id={LAMP}"), None).await;
    assert!(log.to_string().contains("script.dim"), "{log}");

    // Listed, and readable as Home Assistant asks for it.
    let (_, list) = rest(&s, &owner, "GET", "/api/runewatt/scripts", None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["config"]["sequence"][2]["data"]["brightness"], "{{ level }}");

    // Kept across a restart.
    s.shutdown().await.unwrap();
    let s = start(&dir).await;
    assert_eq!(state(&s, "script.dim"), "off");
    let (st, v) = rest(&s, &owner, "POST", "/api/services/script/dim", Some(json!({"level": 7}))).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(s.runewatt.states.get_str(LAMP).unwrap().attributes["brightness"], 7);

    // Deleted: no entity, no service.
    let (st, _) = rest(&s, &owner, "DELETE", "/api/runewatt/scripts/dim", None).await;
    assert_eq!(st, 200);
    assert!(s.runewatt.states.get_str("script.dim").is_none());
    let (st, _) = rest(&s, &owner, "POST", "/api/services/script/dim", Some(json!({}))).await;
    assert_ne!(st, 200);
    s.shutdown().await.unwrap();
}

/// A script that calls itself ends (its mode refuses runs past its limit) instead of running
/// forever, and a failing step fails the waiting call.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scripts_that_loop_or_fail_end() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(&dir).await;
    let owner = owner(&dir);
    let (st, v) = rest(
        &s,
        &owner,
        "PUT",
        "/api/runewatt/scripts/again",
        Some(json!({"alias": "Again", "mode": "parallel",
        "sequence": [{"action": "script.again"}]})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    let (st, _) = rest(&s, &owner, "POST", "/api/services/script/again", Some(json!({}))).await;
    assert_eq!(st, 200, "runs past the limit are skipped, as in Home Assistant");
    let (_, traces) = rest(&s, &owner, "GET", "/api/runewatt/scripts/again/traces", None).await;
    assert!(traces.as_array().unwrap().len() <= 11, "{traces}");
    until("every run ended", || state(&s, "script.again") == "off").await;

    let (st, v) = rest(
        &s,
        &owner,
        "PUT",
        "/api/runewatt/scripts/fails",
        Some(json!({"alias": "Fails",
        "sequence": [{"stop": "the porch door is open", "error": true}]})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    let (st, v) = rest(&s, &owner, "POST", "/api/services/script/fails", Some(json!({}))).await;
    assert_ne!(st, 200, "{v}");
    assert!(v.to_string().contains("the porch door is open"), "{v}");
    s.shutdown().await.unwrap();
}
