//! Scenes end to end against a real server: saved (checked, least privilege), turned on (only
//! what differs is changed), `scene.apply` and `scene.create` checked against the entities they
//! set, snapshots, kept across a restart, deleted, and never saved over when unreadable.

use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;

const LAMP: &str = "light.living_room_lamp";
const COFFEE: &str = "switch.coffee_maker";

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

fn brightness(server: &Server) -> Value {
    server
        .runewatt
        .states
        .get_str(LAMP)
        .map(|s| s.attributes.get("brightness").cloned().unwrap_or(Value::Null))
        .unwrap_or_default()
}

fn movie() -> Value {
    json!({"name": "Movie time", "icon": "mdi:movie-open",
        "entities": {LAMP: {"state": "on", "brightness": 40, "friendly_name": "ignored"}, COFFEE: "off"}})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scenes_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(&dir).await;
    let owner = owner(&dir);

    // Checked when saved, with problems pointing at the entity.
    let (st, v) = rest(
        &s,
        &owner,
        "PUT",
        "/api/runewatt/scenes/broken",
        Some(json!({"name": "Broken", "entities": {"sensor.outside": "20", LAMP: "dim"}})),
    )
    .await;
    assert_eq!(st, 400, "{v}");
    let paths: Vec<&str> = v["problems"].as_array().unwrap().iter().map(|p| p["path"].as_str().unwrap()).collect();
    assert!(paths.contains(&"/entities/sensor.outside") && paths.contains(&"/entities/light.living_room_lamp"), "{v}");
    let (st, _) = rest(&s, &owner, "PUT", "/api/runewatt/scenes/apply", Some(movie())).await;
    assert_eq!(st, 400, "a shared service's id");
    // A token that can't switch the lamp can't save a scene that does.
    let narrow = mint(&s, &["automations:write", "automations:read", "states:read:*", "services:call:switch"]);
    let (st, v) = rest(&s, &narrow, "PUT", "/api/runewatt/scenes/movie", Some(movie())).await;
    assert_eq!(st, 403, "{v}");

    let (st, v) = rest(&s, &owner, "PUT", "/api/runewatt/scenes/movie", Some(movie())).await;
    assert_eq!(st, 200, "{v}");
    let scopes = v["scopes"].as_array().unwrap();
    assert!(
        scopes.contains(&json!("services:call:light.turn_on"))
            && scopes.contains(&json!("services:call:switch.turn_off")),
        "{v}"
    );
    assert_eq!(state(&s, "scene.movie"), "unknown");
    let attrs = s.runewatt.states.get_str("scene.movie").unwrap().attributes.clone();
    assert_eq!(attrs["friendly_name"], "Movie time");
    assert_eq!(attrs["entity_id"], json!([LAMP, COFFEE]));

    // Turning it on sets each entity, and its state is when.
    rest(&s, &owner, "POST", "/api/services/switch/turn_on", Some(json!({"entity_id": COFFEE}))).await;
    let (st, v) = rest(
        &s,
        &owner,
        "POST",
        "/api/services/scene/turn_on",
        Some(json!({"entity_id": "scene.movie", "transition": 2})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    assert_eq!((state(&s, LAMP), brightness(&s)), ("on".to_owned(), json!(40)));
    assert_eq!(state(&s, COFFEE), "off");
    assert!(state(&s, "scene.movie").starts_with("20"), "{}", state(&s, "scene.movie"));

    // Again: everything is already so, so nothing is called but the scene.
    let mut calls = s.runewatt.bus.subscribe(Some("call_service"));
    rest(&s, &owner, "POST", "/api/services/scene/turn_on", Some(json!({"entity_id": "scene.movie"}))).await;
    let mut called = Vec::new();
    while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(150), calls.recv()).await {
        called.push(format!(
            "{}.{}",
            ev.data["domain"].as_str().unwrap_or("?"),
            ev.data["service"].as_str().unwrap_or("?")
        ));
    }
    assert_eq!(called, ["scene.turn_on"]);

    // Allowed to turn on the scene and nothing else: that's enough to apply it, but not to
    // apply other states to the lamp, or to snapshot it.
    let scene_only = mint(&s, &["states:read:*", "services:call:scene"]);
    rest(&s, &owner, "POST", "/api/services/light/turn_off", Some(json!({"entity_id": LAMP}))).await;
    let (st, _) =
        rest(&s, &scene_only, "POST", "/api/services/scene/turn_on", Some(json!({"entity_id": "scene.movie"}))).await;
    assert_eq!(st, 200);
    assert_eq!(brightness(&s), json!(40));
    let (st, _) = rest(
        &s,
        &scene_only,
        "POST",
        "/api/services/scene/apply",
        Some(json!({"entities": {LAMP: {"state": "on", "brightness": 255}}})),
    )
    .await;
    assert!(st == 401 || st == 403, "{st}");
    assert_eq!(brightness(&s), json!(40));
    let (st, _) = rest(
        &s,
        &scene_only,
        "POST",
        "/api/services/scene/create",
        Some(json!({"scene_id": "sneaky", "snapshot_entities": [LAMP]})),
    )
    .await;
    assert!(st == 401 || st == 403, "{st}");
    let lights = mint(&s, &["states:read:*", "services:call:scene", "services:call:light"]);
    let (st, v) = rest(
        &s,
        &lights,
        "POST",
        "/api/services/scene/apply",
        Some(json!({"entities": {LAMP: {"state": "on", "brightness": 200}}})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(brightness(&s), json!(200));

    // A snapshot puts things back as they were.
    let (st, v) = rest(
        &s,
        &lights,
        "POST",
        "/api/services/scene/create",
        Some(json!({"scene_id": "before", "snapshot_entities": [LAMP]})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    // A token that can't read what's in it can't replace it with its own.
    let switches =
        mint(&s, &["states:read:switch.*", "states:read:scene.*", "services:call:scene", "services:call:switch"]);
    let (st, _) = rest(
        &s,
        &switches,
        "POST",
        "/api/services/scene/create",
        Some(json!({"scene_id": "before", "snapshot_entities": [COFFEE]})),
    )
    .await;
    assert!(st == 401 || st == 403, "{st}");
    assert!(s.runewatt.states.get_str("scene.before").unwrap().attributes["entity_id"] == json!([LAMP]));
    rest(&s, &owner, "POST", "/api/services/light/turn_on", Some(json!({"entity_id": LAMP, "brightness": 9}))).await;
    rest(&s, &owner, "POST", "/api/services/scene/turn_on", Some(json!({"entity_id": "scene.before"}))).await;
    assert_eq!(brightness(&s), json!(200));
    // Made by scene.create: not listed with the saved ones, and scene.delete removes it (and only it).
    let (_, list) = rest(&s, &owner, "GET", "/api/runewatt/scenes", None).await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    let (st, _) =
        rest(&s, &owner, "POST", "/api/services/scene/delete", Some(json!({"entity_id": "scene.movie"}))).await;
    assert_ne!(st, 200);
    let (st, _) =
        rest(&s, &owner, "POST", "/api/services/scene/delete", Some(json!({"entity_id": "scene.before"}))).await;
    assert_eq!(st, 200);
    assert!(s.runewatt.states.get_str("scene.before").is_none());

    // Capturing the house as it is, for the editor.
    let (st, v) =
        rest(&s, &owner, "POST", "/api/runewatt/scenes/capture", Some(json!({"entity_ids": [LAMP, COFFEE]}))).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["entities"][LAMP]["brightness"], 200);
    assert_eq!(v["entities"][COFFEE], json!({"state": "off"}));

    // An automation applying a scene runs with what that scene needs.
    let (st, v) = rest(
        &s,
        &owner,
        "POST",
        "/api/runewatt/automations/validate",
        Some(json!({"id": "dim", "alias": "Dim", "triggers": [{"trigger": "time", "at": "20:00:00"}],
            "actions": [{"action": "scene.apply", "data": {"entities": {LAMP: {"state": "on", "brightness": 10}}}}]})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    assert!(v["scopes"].as_array().unwrap().contains(&json!("services:call:light.turn_on")), "{v}");

    // Kept across a restart; then deleted.
    s.shutdown().await.unwrap();
    let s = start(&dir).await;
    assert_eq!(state(&s, "scene.movie"), "unknown");
    rest(&s, &owner, "POST", "/api/services/light/turn_off", Some(json!({"entity_id": LAMP}))).await;
    rest(&s, &owner, "POST", "/api/services/scene/turn_on", Some(json!({"entity_id": "scene.movie"}))).await;
    assert_eq!(brightness(&s), json!(40));
    let (st, _) = rest(&s, &owner, "DELETE", "/api/runewatt/scenes/movie", None).await;
    assert_eq!(st, 200);
    assert!(s.runewatt.states.get_str("scene.movie").is_none());
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreadable_scenes_are_never_saved_over() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(&dir).await;
    let owner = owner(&dir);
    let (st, v) = rest(&s, &owner, "PUT", "/api/runewatt/scenes/movie", Some(movie())).await;
    assert_eq!(st, 200, "{v}");
    s.shutdown().await.unwrap();

    let file = dir.path().join(".storage").join("runewatt.scenes");
    let kept = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let s = start(&dir).await;
    let (st, v) = rest(&s, &owner, "PUT", "/api/runewatt/scenes/other", Some(movie())).await;
    assert_eq!(st, 503, "{v}");
    assert!(file.is_dir(), "nothing was saved in its place");
    s.shutdown().await.unwrap();

    std::fs::remove_dir(&file).unwrap();
    std::fs::write(&file, kept).unwrap();
    let s = start(&dir).await;
    assert_eq!(state(&s, "scene.movie"), "unknown");
    s.shutdown().await.unwrap();
}
