//! Automations end to end against a real server: save (checked), run on a trigger, traces,
//! attribution in the activity log, least-privilege permissions, proposed drafts, dry runs,
//! and surviving a restart.

use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;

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
    let c = reqwest::Client::new();
    let mut rb = c.request(method.parse().unwrap(), &url).bearer_auth(token);
    if let Some(b) = body {
        rb = rb.json(&b);
    }
    let resp = rb.send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// Mint a limited token as the owner (through the auth store; the tokens API is WebSocket-only).
fn mint(server: &Server, scopes: &[&str]) -> String {
    let owner = server.auth.users().into_iter().find(|u| u.is_admin).unwrap();
    let scopes: Vec<String> = scopes.iter().map(ToString::to_string).collect();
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
                scopes,
                expiry: runewatt_api::auth::Expiry::Default,
                kind: runewatt_api::auth::TokenKind::User,
                pin: None,
            },
        )
        .unwrap();
    token
}

async fn lamp(server: &Server) -> String {
    server.runewatt.states.get_str(LAMP).map(|s| s.state.clone()).unwrap_or_default()
}

async fn until<F: Future<Output = bool>>(what: &str, mut f: impl FnMut() -> F) {
    for _ in 0..100 {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

fn porch(id: &str) -> Value {
    json!({"id": id, "alias": "Lamp on go",
        "triggers": [{"trigger": "event", "event_type": "test_go"}],
        "conditions": [{"condition": "state", "entity_id": LAMP, "state": "off"}],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": LAMP}}]})
}

#[tokio::test]
async fn automations_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = owner(&dir);
    rest(&server, &owner, "POST", "/api/services/light/turn_off", Some(json!({"entity_id": LAMP}))).await;
    until("the lamp off", || async { lamp(&server).await == "off" }).await;

    // Checking: every problem, with where it is; a typo is a warning with a suggestion.
    let (st, v) = rest(
        &server,
        &owner,
        "POST",
        "/api/runewatt/automations/validate",
        Some(json!({"id": "x", "alias": "x",
        "triggers": [{"trigger": "state", "entity_id": "light.living_room_lmap", "to": "on"}],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": LAMP}}, {"delay": "soon"}]})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["valid"], false);
    let problems = v["problems"].as_array().unwrap();
    assert!(problems.iter().any(|p| p["path"] == "/actions/1/delay" && p["severity"] == "error"), "{v}");
    assert!(
        problems.iter().any(|p| p["path"] == "/triggers/0/entity_id" && p["message"].as_str().unwrap().contains(LAMP)),
        "{v}"
    );

    // Saving something broken keeps it as a pending version, with the problems; nothing runs.
    let (st, v) = rest(
        &server,
        &owner,
        "PUT",
        "/api/runewatt/automations/broken",
        Some(json!({"alias": "x",
        "triggers": [{"trigger": "state", "entity_id": LAMP}], "actions": [{"action": "nope"}]})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(
        (v["live"].clone(), v["pending"].clone(), v["enabled"].clone()),
        (json!(false), json!(true), json!(false)),
        "{v}"
    );
    assert!(
        v["problems"].as_array().unwrap().iter().any(|p| p["path"] == "/actions/0/action" && p["severity"] == "error"),
        "{v}"
    );
    let (_, v) = rest(&server, &owner, "GET", "/api/runewatt/automations/broken", None).await;
    assert_eq!(v["config"], Value::Null);
    assert_eq!(v["pending"]["config"]["actions"][0]["action"], "nope", "{v}");
    assert!(server.runewatt.states.get_str("automation.broken").is_none());
    let (st, _) =
        rest(&server, &owner, "POST", "/api/runewatt/automations/broken/enable", Some(json!({"enabled": true}))).await;
    assert_eq!(st, 409, "nothing to turn on yet");

    // Save, and it runs when its trigger fires.
    let (st, v) = rest(&server, &owner, "PUT", "/api/runewatt/automations/lamp_go", Some(porch("lamp_go"))).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["enabled"], true);
    assert_eq!(
        v["scopes"],
        json!(["services:call:light.turn_on", format!("states:read:{LAMP}"), "events:subscribe:test_go"]),
        "least privilege"
    );
    assert_eq!(server.runewatt.states.get_str("automation.lamp_go").unwrap().state, "on");
    rest(&server, &owner, "POST", "/api/events/test_go", Some(json!({}))).await;
    until("the lamp on", || async { lamp(&server).await == "on" }).await;

    // The trace says what happened; the activity log says the automation did it.
    let (_, traces) = rest(&server, &owner, "GET", "/api/runewatt/automations/lamp_go/traces", None).await;
    let run = traces[0]["run_id"].as_str().unwrap().to_owned();
    let (_, t) = rest(&server, &owner, "GET", &format!("/api/runewatt/automations/lamp_go/traces/{run}"), None).await;
    assert_eq!(t["outcome"], "finished", "{t}");
    assert_eq!(t["trigger"]["event_type"], "test_go");
    assert_eq!(t["conditions"][0]["result"], true);
    assert_eq!(t["steps"][0]["path"], "/actions/0");
    assert_eq!(t["steps"][0]["detail"]["resolved"], json!([LAMP]));
    let mut found = Value::Null;
    for _ in 0..100 {
        let (_, v) =
            rest(&server, &owner, "GET", &format!("/api/runewatt/activity?entity_id={LAMP}&via=automation"), None)
                .await;
        if let Some(e) =
            v.as_array().and_then(|a| a.iter().find(|e| e["kind"] == "state_changed" && e["to"] == "on").cloned())
        {
            found = e;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(found["actor"]["token_id"], "automation.lamp_go", "{found}");
    assert_eq!(found["actor"]["token_name"], "Lamp on go");
    assert_eq!(found["context_id"], t["context_id"]);

    // A second event: the condition (lamp off) is false now.
    rest(&server, &owner, "POST", "/api/events/test_go", Some(json!({}))).await;
    until("a second trace", || async {
        let (_, v) = rest(&server, &owner, "GET", "/api/runewatt/automations/lamp_go/traces", None).await;
        v.as_array().unwrap().len() == 2
    })
    .await;
    let (_, traces) = rest(&server, &owner, "GET", "/api/runewatt/automations/lamp_go/traces", None).await;
    assert_eq!(traces[0]["outcome"], "condition_failed");

    // A broken edit is kept as pending, and the live version keeps working meanwhile.
    let mut broken = porch("lamp_go");
    broken["actions"] = json!([{"action": "light.turn_on", "target": {"entity_id": LAMP}}, {"delay": "soon"}]);
    let (st, v) = rest(&server, &owner, "PUT", "/api/runewatt/automations/lamp_go", Some(broken)).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["live"], false, "{v}");
    assert!(v["message"].as_str().unwrap().contains("live version keeps running"), "{v}");
    let (_, v) = rest(&server, &owner, "GET", "/api/runewatt/automations/lamp_go", None).await;
    assert_eq!(v["config"]["actions"].as_array().unwrap().len(), 1, "live unchanged: {v}");
    assert_eq!(
        v["pending"]["problems"].as_array().unwrap().iter().filter(|p| p["severity"] == "error").count(),
        1,
        "{v}"
    );
    assert_eq!(
        v["pending"]["problems"].as_array().unwrap().iter().find(|p| p["severity"] == "error").unwrap()["path"],
        "/actions/1/delay"
    );
    assert_eq!(v["enabled"], true);
    rest(&server, &owner, "POST", "/api/events/test_go", Some(json!({}))).await;
    until("a third trace from the live version", || async {
        let (_, v) = rest(&server, &owner, "GET", "/api/runewatt/automations/lamp_go/traces", None).await;
        v.as_array().unwrap().len() == 3
    })
    .await;
    // The pending version can't be dry-run until it's fixed; the problems say why.
    let (st, d) = rest(
        &server,
        &owner,
        "POST",
        "/api/runewatt/automations/dry_run",
        Some(json!({"id": "lamp_go", "pending": true})),
    )
    .await;
    assert_eq!(st, 400, "{d}");
    assert!(d["problems"].as_array().unwrap().iter().any(|p| p["path"] == "/actions/1/delay"), "{d}");
    // A working version can be parked as pending on purpose too, and thrown away.
    let mut parked = porch("lamp_go");
    parked["alias"] = json!("Lamp on go (work in progress)");
    let (_, v) = rest(&server, &owner, "PUT", "/api/runewatt/automations/lamp_go?pending=true", Some(parked)).await;
    assert_eq!((v["live"].clone(), v["pending"].clone()), (json!(false), json!(true)), "{v}");
    let (st, d) = rest(
        &server,
        &owner,
        "POST",
        "/api/runewatt/automations/dry_run",
        Some(json!({"id": "lamp_go", "pending": true})),
    )
    .await;
    assert_eq!(st, 200, "a parked version can be dry-run: {d}");
    let (st, v) = rest(&server, &owner, "DELETE", "/api/runewatt/automations/lamp_go/pending", None).await;
    assert_eq!((st, v["deleted"].clone()), (200, json!(false)), "{v}");
    let (_, v) = rest(&server, &owner, "GET", "/api/runewatt/automations/lamp_go", None).await;
    assert_eq!(v["pending"], Value::Null);
    assert_eq!(v["versions"], 0, "pending versions don't count as edits");
    // Park another broken one to check it survives a restart.
    let (_, v) = rest(
        &server,
        &owner,
        "PUT",
        "/api/runewatt/automations/lamp_go",
        Some(json!({"id": "lamp_go", "alias": "Lamp on go", "actions": []})),
    )
    .await;
    assert_eq!(v["live"], false, "{v}");

    // A dry run with a pretend state changes nothing.
    let (st, d) = rest(
        &server,
        &owner,
        "POST",
        "/api/runewatt/automations/dry_run",
        Some(json!({"id": "lamp_go", "states": {LAMP: {"state": "off"}}})),
    )
    .await;
    assert_eq!(st, 200, "{d}");
    assert_eq!(d["trace"]["outcome"], "finished", "{d}");
    assert_eq!(d["trace"]["dry_run"], true);
    assert_eq!(d["trace"]["steps"][0]["detail"]["dry_run"], "not called");
    assert_eq!(lamp(&server).await, "on");

    // Turning it off with the HA service; the entity follows.
    let (st, _) = rest(
        &server,
        &owner,
        "POST",
        "/api/services/automation/turn_off",
        Some(json!({"entity_id": "automation.lamp_go"})),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(server.runewatt.states.get_str("automation.lamp_go").unwrap().state, "off");

    // A narrow reader doesn't see automations about devices it can't see.
    let narrow = mint(&server, &["automations:read", "states:read:sensor.*"]);
    let (st, v) = rest(&server, &narrow, "GET", "/api/runewatt/automations", None).await;
    assert_eq!(st, 200);
    assert_eq!(v, json!([]));
    let (st, _) = rest(&server, &narrow, "GET", "/api/runewatt/automations/lamp_go", None).await;
    assert_eq!(st, 404);

    server.shutdown().await.unwrap();

    // It survives a restart (off, as it was left), with its traces gone and its config intact.
    let server = start(&dir).await;
    let (st, v) = rest(&server, &owner, "GET", "/api/runewatt/automations/lamp_go", None).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["enabled"], false);
    assert_eq!(v["config"]["triggers"][0]["event_type"], "test_go");
    assert_eq!(v["pending"]["config"]["actions"], json!([]), "{v}");
    assert_eq!(server.runewatt.states.get_str("automation.lamp_go").unwrap().state, "off");
    // Fixing it makes it live and clears the pending version.
    let (_, v) = rest(&server, &owner, "PUT", "/api/runewatt/automations/broken", Some(porch("broken"))).await;
    assert_eq!(
        (v["live"].clone(), v["pending"].clone(), v["enabled"].clone()),
        (json!(true), json!(false), json!(true)),
        "on the first time it goes live: {v}"
    );
    let (_, v) = rest(&server, &owner, "GET", "/api/runewatt/automations/broken", None).await;
    assert_eq!(v["pending"], Value::Null);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn proposals_stay_off_until_approved_and_never_exceed_their_author() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = owner(&dir);
    let agent = mint(
        &server,
        &["automations:propose", "states:read:light.*", "services:call:light", "events:subscribe:test_go"],
    );

    // A draft: saved, off, proposed.
    let (st, v) =
        rest(&server, &agent, "PUT", "/api/runewatt/automations/agent_idea?enabled=true", Some(porch("agent_idea")))
            .await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["proposed"], true);
    assert_eq!(v["enabled"], false, "a proposer can't turn it on");
    let (_, list) = rest(&server, &owner, "GET", "/api/runewatt/automations", None).await;
    let idea = list.as_array().unwrap().iter().find(|a| a["id"] == "agent_idea").unwrap().clone();
    assert_eq!(idea["proposed"], true);
    assert_eq!(idea["edited"]["token_name"], "test");

    // It can't turn it on, run it, or slip it past with the service.
    let (st, _) =
        rest(&server, &agent, "POST", "/api/runewatt/automations/agent_idea/enable", Some(json!({"enabled": true})))
            .await;
    assert_eq!(st, 401);
    let (st, v) = rest(&server, &owner, "POST", "/api/runewatt/automations/agent_idea/trigger", Some(json!({}))).await;
    assert_eq!(st, 409, "{v}");
    let (st, v) = rest(
        &server,
        &owner,
        "POST",
        "/api/services/automation/turn_on",
        Some(json!({"entity_id": "automation.agent_idea"})),
    )
    .await;
    assert_eq!(st, 400, "{v}");
    assert_eq!(server.runewatt.states.get_str("automation.agent_idea").unwrap().state, "off");

    // Something that does more than it may itself is only kept as a pending version, which
    // never runs; someone who has the permissions can make it live by saving it.
    let unlock = json!({"id": "unlock", "alias": "Unlock", "actions": [{"action": "lock.unlock", "target": {"entity_id": "lock.front_door"}}]});
    let (st, v) = rest(&server, &agent, "PUT", "/api/runewatt/automations/unlock", Some(unlock.clone())).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["live"], false, "{v}");
    assert!(
        v["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["severity"] == "error" && p["message"].as_str().unwrap().contains("services:call:lock.unlock")),
        "{v}"
    );
    let (_, v) = rest(
        &server,
        &agent,
        "PUT",
        "/api/runewatt/automations/all_lights",
        Some(json!({"id": "all_lights", "alias": "All",
        "actions": [{"action": "light.turn_off", "target": {"area_id": "living_room"}}]})),
    )
    .await;
    assert_eq!(v["live"], false, "an area target needs states:read:*: {v}");
    let (st, _) =
        rest(&server, &owner, "POST", "/api/runewatt/automations/all_lights/enable", Some(json!({"enabled": true})))
            .await;
    assert_eq!(st, 409, "nothing live to turn on");
    let (st, v) = rest(&server, &owner, "PUT", "/api/runewatt/automations/unlock", Some(unlock)).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(
        (v["live"].clone(), v["enabled"].clone()),
        (json!(true), json!(false)),
        "saving someone's proposal doesn't turn it on: {v}"
    );
    rest(&server, &owner, "DELETE", "/api/runewatt/automations/unlock", None).await;
    // Discarding the pending version of something with nothing live deletes it.
    let (st, v) = rest(&server, &agent, "DELETE", "/api/runewatt/automations/all_lights/pending", None).await;
    assert_eq!((st, v["deleted"].clone()), (200, json!(true)), "{v}");
    // Nor a dry run that would show it states it can't read.
    let (st, _) = rest(&server, &agent, "POST", "/api/runewatt/automations/dry_run", Some(json!({"automation": {"alias": "peek",
        "conditions": [{"condition": "state", "entity_id": "lock.front_door", "state": "locked"}], "actions": [{"event": "x"}]}}))).await;
    assert_eq!(st, 403);

    // The owner approves it; now it runs.
    let (st, v) =
        rest(&server, &owner, "POST", "/api/runewatt/automations/agent_idea/enable", Some(json!({"enabled": true})))
            .await;
    assert_eq!(st, 200, "{v}");
    let (_, v) = rest(&server, &owner, "GET", "/api/runewatt/automations/agent_idea", None).await;
    assert_eq!(v["proposed"], false);
    assert_eq!(v["enabled"], true);
    // The proposer can no longer change it.
    let (st, _) = rest(&server, &agent, "PUT", "/api/runewatt/automations/agent_idea", Some(porch("agent_idea"))).await;
    assert_eq!(st, 403);
    // Editing keeps the earlier version.
    let mut changed = porch("agent_idea");
    changed["alias"] = json!("Lamp on go (edited)");
    let (st, _) = rest(&server, &owner, "PUT", "/api/runewatt/automations/agent_idea", Some(changed)).await;
    assert_eq!(st, 200);
    let (_, versions) = rest(&server, &owner, "GET", "/api/runewatt/automations/agent_idea/versions", None).await;
    assert_eq!(versions[0]["config"]["alias"], "Lamp on go");
    assert_eq!(versions[0]["edited"]["token_name"], "test");

    let (st, _) = rest(&server, &owner, "DELETE", "/api/runewatt/automations/agent_idea", None).await;
    assert_eq!(st, 200);
    assert!(server.runewatt.states.get_str("automation.agent_idea").is_none());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn templates_webhooks_and_the_home_mode() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = owner(&dir);
    rest(&server, &owner, "POST", "/api/services/light/turn_off", Some(json!({"entity_id": LAMP}))).await;
    until("the lamp off", || async { lamp(&server).await == "off" }).await;
    assert_eq!(server.runewatt.states.get_str("select.home_mode").unwrap().state, "home");

    // A webhook whose body picks the brightness, and which sets the house to away.
    let hook = json!({"id": "hook", "alias": "Hook",
    "triggers": [{"trigger": "webhook", "webhook_id": "test-hook-0123456789", "allowed_methods": ["POST"]}],
    "conditions": "{{ trigger.json.go and states('select.home_mode') == 'home' }}",
    "actions": [
        {"action": "light.turn_on", "target": {"entity_id": "{{ 'light.living_room_lamp' }}"}, "data": {"brightness": "{{ trigger.json.level | int }}"}},
        {"set_mode": "away"}
    ]});
    let (code, body) = rest(&server, &owner, "PUT", "/api/runewatt/automations/hook", Some(hook)).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["live"], true, "{body}");
    let scopes: Vec<&str> = body["scopes"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(scopes.contains(&"states:read:*"), "a templated target can touch anything: {scopes:?}");
    assert!(scopes.contains(&"services:call:select.select_option"), "{scopes:?}");

    let url = format!("http://{}/api/webhook/test-hook-0123456789", server.local_addr);
    let c = reqwest::Client::new();
    // Wrong method: still 200 (ids can't be probed), nothing happens.
    assert_eq!(c.get(&url).send().await.unwrap().status().as_u16(), 200);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(lamp(&server).await, "off");
    // No token needed.
    assert_eq!(c.post(&url).json(&json!({"go": true, "level": "128"})).send().await.unwrap().status().as_u16(), 200);
    until("the lamp on", || async { lamp(&server).await == "on" }).await;
    assert_eq!(server.runewatt.states.get_str(LAMP).unwrap().attributes["brightness"], 128);
    until("away", || async { server.runewatt.states.get_str("select.home_mode").unwrap().state == "away" }).await;
    let big = "x".repeat(70 * 1024);
    assert_eq!(c.post(&url).body(big).send().await.unwrap().status().as_u16(), 413);
    // An id in use takes 30 calls per 10 seconds; a made-up one is always just 200.
    let mut last = 0;
    for _ in 0..30 {
        last = c.post(&url).json(&json!({})).send().await.unwrap().status().as_u16();
    }
    assert_eq!(last, 429);
    let other = format!("http://{}/api/webhook/no-such-hook-0123456789", server.local_addr);
    for _ in 0..40 {
        assert_eq!(c.post(&other).json(&json!({})).send().await.unwrap().status().as_u16(), 200);
    }

    // A template that names an entity reads just that one; a typo is a warning with a hint.
    let tpl = json!({"id": "tpl", "alias": "Tpl",
        "triggers": [{"trigger": "template", "value_template": "{{ is_state('light.living_room_lamp', 'on') and states.sensor | list | count > 0 }}"}],
        "actions": [{"event": "lamp_on", "event_data": {"mode": "{{ states('select.home_mod') }}"}}]});
    let (code, body) = rest(&server, &owner, "POST", "/api/runewatt/automations/validate", Some(tpl)).await;
    assert_eq!(code, 200, "{body}");
    let scopes: Vec<&str> = body["scopes"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(
        scopes.contains(&"states:read:light.living_room_lamp") && scopes.contains(&"states:read:sensor.*"),
        "{scopes:?}"
    );
    assert!(!scopes.contains(&"states:read:*"), "{scopes:?}");
    let hint = body["problems"].as_array().unwrap().iter().find(|p| p["path"] == "/actions/0/event_data/mode").unwrap();
    assert!(hint["message"].as_str().unwrap().contains("Did you mean select.home_mode?"), "{hint}");

    // A broken template is an error at its field (and the save is kept as pending).
    let bad = json!({"id": "bad", "alias": "Bad", "actions": [{"event": "x", "event_data": {"v": "{{ states('a.b') | nosuch }}"}}]});
    let (code, body) = rest(&server, &owner, "PUT", "/api/runewatt/automations/bad", Some(bad)).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["live"], false);
    assert!(
        body["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["path"] == "/actions/0/event_data/v" && p["severity"] == "error"),
        "{body}"
    );

    // The mode survives a restart.
    server.shutdown().await.unwrap();
    let server = start(&dir).await;
    assert_eq!(server.runewatt.states.get_str("select.home_mode").unwrap().state, "away");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn replay_reads_history_from_disk_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = owner(&dir);
    rest(&server, &owner, "POST", "/api/services/light/turn_off", Some(json!({"entity_id": LAMP}))).await;
    until("the lamp off", || async { lamp(&server).await == "off" }).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let start_at = chrono::Utc::now();
    for to in ["on", "off", "on"] {
        tokio::time::sleep(Duration::from_millis(30)).await;
        rest(&server, &owner, "POST", &format!("/api/services/light/turn_{to}"), Some(json!({"entity_id": LAMP})))
            .await;
        until("the lamp", || async { lamp(&server).await == to }).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    let end_at = chrono::Utc::now();
    let doc = json!({"id": "lamp_on", "alias": "Lamp on",
        "triggers": [{"trigger": "state", "entity_id": LAMP, "to": "on"}],
        "conditions": "{{ trigger.from_state.state == 'off' }}",
        "actions": [{"event": "lamp_was_turned_on"}]});
    let body = json!({"automation": doc, "start": start_at.to_rfc3339(), "end": end_at.to_rfc3339()});
    let (code, r) = rest(&server, &owner, "POST", "/api/runewatt/automations/replay", Some(body.clone())).await;
    assert_eq!(code, 200, "{r}");
    assert_eq!((r["report"]["fired"].as_u64(), r["report"]["would_run"].as_u64()), (Some(2), Some(2)), "{r:#}");
    assert_eq!(r["report"]["runs"][0]["dry_run"], true);
    assert!(r["entities"].as_array().unwrap().contains(&json!(LAMP)));

    // A token that can't read history can't replay.
    let reader = mint(&server, &["automations:read", "states:read:*"]);
    let (code, r) = rest(&server, &reader, "POST", "/api/runewatt/automations/replay", Some(body.clone())).await;
    assert_eq!(code, 403, "{r}");
    let (code, _) = rest(
        &server,
        &owner,
        "POST",
        "/api/runewatt/automations/replay",
        Some(json!({"automation": doc, "start": end_at.to_rfc3339(), "end": start_at.to_rfc3339()})),
    )
    .await;
    assert_eq!(code, 400);

    // After a restart, the same window comes from history.db.
    server.shutdown().await.unwrap();
    assert!(dir.path().join("history.db").exists());
    let server = start(&dir).await;
    let (code, r) = rest(&server, &owner, "POST", "/api/runewatt/automations/replay", Some(body)).await;
    assert_eq!(code, 200, "{r}");
    assert_eq!(r["report"]["fired"].as_u64(), Some(2), "{r:#}");
    let since = urlencoding(&start_at.to_rfc3339());
    let (code, h) = rest(
        &server,
        &owner,
        "GET",
        &format!("/api/runewatt/history?entity_ids={LAMP}&start_time={since}&no_attributes=1"),
        None,
    )
    .await;
    assert_eq!(code, 200);
    let states: Vec<&str> = h[LAMP].as_array().unwrap().iter().map(|p| p["s"].as_str().unwrap()).collect();
    assert_eq!(&states[..4], ["off", "on", "off", "on"], "{h}");
    server.shutdown().await.unwrap();
}

fn urlencoding(s: &str) -> String {
    s.replace('+', "%2B").replace(':', "%3A")
}

#[tokio::test]
async fn runs_are_kept_on_disk_and_page_back() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = owner(&dir);
    let doc = json!({"id": "ping", "alias": "Ping", "mode": "parallel", "max": 50,
        "triggers": [{"trigger": "event", "event_type": "test_ping"}],
        "actions": [{"event": "pinged"}]});
    let (code, r) = rest(&server, &owner, "PUT", "/api/runewatt/automations/ping", Some(doc)).await;
    assert_eq!(code, 200, "{r}");
    for _ in 0..30 {
        rest(&server, &owner, "POST", "/api/events/test_ping", Some(json!({}))).await;
    }
    until("30 runs", || async {
        let (_, r) = rest(&server, &owner, "GET", "/api/runewatt/automations/ping/traces?limit=100", None).await;
        r.as_array().is_some_and(|a| a.len() == 30 && a.iter().all(|t| t["outcome"] == "finished"))
    })
    .await;

    // Pages don't overlap and come newest first.
    let (_, first) = rest(&server, &owner, "GET", "/api/runewatt/automations/ping/traces?limit=12", None).await;
    let first = first.as_array().unwrap().clone();
    assert_eq!(first.len(), 12);
    let last = first[11]["run_id"].as_str().unwrap();
    let (_, second) =
        rest(&server, &owner, "GET", &format!("/api/runewatt/automations/ping/traces?limit=100&before={last}"), None)
            .await;
    let second = second.as_array().unwrap();
    assert_eq!(second.len(), 18);
    let mut ids: Vec<&str> = first.iter().chain(second).map(|t| t["run_id"].as_str().unwrap()).collect();
    let sorted = {
        let mut s = ids.clone();
        s.sort_by(|a, b| b.cmp(a));
        s
    };
    assert_eq!(ids, sorted);
    ids.dedup();
    assert_eq!(ids.len(), 30);

    // The oldest run is only on disk now (the engine keeps 20), and survives a restart.
    let oldest = ids[29].to_owned();
    let (code, t) =
        rest(&server, &owner, "GET", &format!("/api/runewatt/automations/ping/traces/{oldest}"), None).await;
    assert_eq!(code, 200, "{t}");
    assert_eq!(t["steps"][0]["kind"], "event");
    server.shutdown().await.unwrap();
    assert!(dir.path().join("traces.db").exists());
    let server = start(&dir).await;
    let (_, r) = rest(&server, &owner, "GET", "/api/runewatt/automations/ping/traces?limit=100", None).await;
    assert_eq!(r.as_array().unwrap().len(), 30);
    let (code, _) =
        rest(&server, &owner, "GET", &format!("/api/runewatt/automations/ping/traces/{oldest}"), None).await;
    assert_eq!(code, 200);

    // Deleting the automation keeps its runs while it can be restored; dropping it for good
    // forgets them.
    rest(&server, &owner, "DELETE", "/api/runewatt/automations/ping", None).await;
    server.automations.run_log().unwrap().flush(Duration::from_secs(5));
    assert!(!server.automations.run_log().unwrap().list("ping", None, 10, &Default::default()).is_empty());
    let (code, t) = rest(&server, &owner, "DELETE", "/api/runewatt/automation_trash/ping", None).await;
    assert_eq!(code, 200, "{t}");
    server.automations.run_log().unwrap().flush(Duration::from_secs(5));
    assert!(server.automations.run_log().unwrap().list("ping", None, 10, &Default::default()).is_empty());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn automations_whose_entities_disappear_need_attention() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = owner(&dir);
    let (code, _) = rest(&server, &owner, "POST", "/api/states/sensor.garden_temp", Some(json!({"state": "12"}))).await;
    assert!(code == 200 || code == 201);
    let doc = json!({"id": "frost", "alias": "Frost",
        "triggers": [{"trigger": "numeric_state", "entity_id": "sensor.garden_temp", "below": 1}],
        "conditions": [{"condition": "zone", "entity_id": "person.nobody_yet", "zone": "zone.home"}],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": LAMP}}]});
    let (code, r) = rest(&server, &owner, "PUT", "/api/runewatt/automations/frost", Some(doc)).await;
    assert_eq!(code, 200, "{r}");
    assert_eq!(r["live"], true, "an unknown entity is only a warning: {r}");
    assert!(server.runewatt.states.get_str("zone.home").is_some(), "Runewatt owns zone.home");

    let missing =
        |list: &Value| list.as_array().unwrap().iter().find(|a| a["id"] == "frost").unwrap()["missing"].clone();
    let (_, list) = rest(&server, &owner, "GET", "/api/runewatt/automations", None).await;
    assert_eq!(missing(&list), json!({"entities": ["person.nobody_yet"]}));

    // The sensor goes away: the automation needs attention.
    rest(&server, &owner, "DELETE", "/api/states/sensor.garden_temp", None).await;
    let (_, list) = rest(&server, &owner, "GET", "/api/runewatt/automations", None).await;
    assert_eq!(missing(&list), json!({"entities": ["person.nobody_yet", "sensor.garden_temp"]}));
    let (_, one) = rest(&server, &owner, "GET", "/api/runewatt/automations/frost", None).await;
    assert_eq!(one["missing"]["entities"][1], "sensor.garden_temp");
    server.shutdown().await.unwrap();
}

/// Saves and on/off switches of one automation racing each other: whichever lands last in the
/// stored record is also what runs. Before, the engine was updated after the record's lock was
/// released, so an older save could be installed last and keep running until a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_saves_leave_the_engine_running_what_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let token = owner(&dir);
    let base = format!("http://{}", server.local_addr);
    let doc = |n: usize| {
        json!({"id": "race", "alias": format!("Race {n}"),
            "triggers": [{"trigger": "event", "event_type": format!("race_{n}")}],
            "actions": [{"event": "race_done"}]})
    };
    for round in 0..5 {
        let tasks: Vec<_> = (0..8)
            .map(|t| {
                let (base, token, doc) = (base.clone(), token.clone(), doc(round * 100 + t));
                tokio::spawn(async move {
                    let c = reqwest::Client::new();
                    for i in 0..6 {
                        let r = if (t + i) % 3 == 0 {
                            c.post(format!("{base}/api/runewatt/automations/race/enable"))
                                .bearer_auth(&token)
                                .json(&json!({"enabled": (t + i) % 2 == 0}))
                                .send()
                                .await
                        } else {
                            c.put(format!("{base}/api/runewatt/automations/race"))
                                .bearer_auth(&token)
                                .json(&doc)
                                .send()
                                .await
                        };
                        let _ = r.unwrap().status();
                    }
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
        let (status, v) = rest(&server, &token, "GET", "/api/runewatt/automations/race", None).await;
        assert_eq!(status, 200, "{v}");
        let running = server.automations.engine().get("race").expect("installed");
        assert_eq!(v["config"]["alias"], json!(running.alias), "round {round}: stored and running versions differ");
        let state = server.runewatt.states.get_str("automation.race").map(|s| s.state.clone()).unwrap_or_default();
        assert_eq!(v["enabled"] == json!(true), state == "on", "round {round}: stored {} but {state}", v["enabled"]);
    }
    server.shutdown().await.unwrap();
}

/// "Why didn't the lamp come on?": runs across automations by entity, outcome and time. An
/// automation whose condition stopped it shows the failed run; one that never fired shows up
/// with no runs and how often what its trigger watches changed (never); one that reached the
/// lamp only through a template is found from its run. The same answers come from disk after
/// a restart.
#[tokio::test]
async fn searching_runs_across_automations_explains_an_entity() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = owner(&dir);
    rest(&server, &owner, "POST", "/api/services/light/turn_on", Some(json!({"entity_id": LAMP}))).await;
    rest(&server, &owner, "POST", "/api/states/binary_sensor.test_motion", Some(json!({"state": "off"}))).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let since = urlencoding(&chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true));

    let docs = [
        porch("porch"),
        json!({"id": "motion", "alias": "Lamp on motion",
            "triggers": [{"trigger": "state", "entity_id": "binary_sensor.test_motion", "to": "on"}],
            "actions": [{"action": "light.turn_on", "target": {"entity_id": LAMP}}]}),
        json!({"id": "other", "alias": "Unrelated",
            "triggers": [{"trigger": "event", "event_type": "test_ping"}],
            "actions": [{"event": "pinged"}]}),
        json!({"id": "templated", "alias": "Lamp by template",
            "triggers": [{"trigger": "event", "event_type": "test_tmpl"}],
            "actions": [{"action": "light.turn_on", "target": {"entity_id": "{{ 'light.living_room_' ~ 'lamp' }}"}}]}),
    ];
    for d in docs {
        let id = d["id"].as_str().unwrap().to_owned();
        let (code, r) = rest(&server, &owner, "PUT", &format!("/api/runewatt/automations/{id}"), Some(d)).await;
        assert_eq!(code, 200, "{id}: {r}");
    }
    for ev in ["test_go", "test_ping", "test_tmpl"] {
        rest(&server, &owner, "POST", &format!("/api/events/{ev}"), Some(json!({}))).await;
    }
    until("three runs", || async {
        let (_, r) = rest(&server, &owner, "GET", &format!("/api/runewatt/automation_runs?start={since}"), None).await;
        r["runs"].as_array().is_some_and(|a| a.len() == 3 && a.iter().all(|t| t["outcome"] != "running"))
    })
    .await;

    let check = |r: &Value| {
        let mut ran: Vec<&str> =
            r["runs"].as_array().unwrap().iter().map(|t| t["automation_id"].as_str().unwrap()).collect();
        ran.sort();
        assert_eq!(ran, ["porch", "templated"], "{r:#}");
        let porch = r["runs"].as_array().unwrap().iter().find(|t| t["automation_id"] == "porch").unwrap();
        assert_eq!(porch["outcome"], "condition_failed", "{porch}");
        assert_eq!(porch["alias"], "Lamp on go");
        let autos = r["automations"].as_array().unwrap();
        let get = |id: &str| autos.iter().find(|a| a["id"] == id).unwrap_or_else(|| panic!("no {id} in {r:#}"));
        assert_eq!(get("porch")["uses"], true);
        assert_eq!(get("porch")["runs"], 1);
        assert_eq!(get("motion")["runs"], 0);
        assert_eq!(get("motion")["trigger_changes"]["binary_sensor.test_motion"], 0, "{r:#}");
        assert_eq!(get("templated")["uses"], false);
        assert_eq!(get("templated")["runs"], 1);
        assert!(!autos.iter().any(|a| a["id"] == "other"), "{r:#}");
    };
    let by_lamp = format!("/api/runewatt/automation_runs?entity_id={LAMP}&start={since}");
    let (code, r) = rest(&server, &owner, "GET", &by_lamp, None).await;
    assert_eq!(code, 200, "{r}");
    check(&r);

    let (_, r) = rest(
        &server,
        &owner,
        "GET",
        &format!("/api/runewatt/automation_runs?outcome=condition_failed&start={since}"),
        None,
    )
    .await;
    let ran: Vec<&str> = r["runs"].as_array().unwrap().iter().map(|t| t["automation_id"].as_str().unwrap()).collect();
    assert_eq!(ran, ["porch"], "{r:#}");
    let (code, _) = rest(&server, &owner, "GET", "/api/runewatt/automation_runs?outcome=sideways", None).await;
    assert_eq!(code, 400);
    let (code, _) = rest(
        &server,
        &owner,
        "GET",
        "/api/runewatt/automation_runs?start=2026-01-01T00:00:00Z&end=2026-03-01T00:00:00Z",
        None,
    )
    .await;
    assert_eq!(code, 400, "more than 31 days");

    // A token that can't read the lamp can't ask about it.
    let limited = mint(&server, &["automations:read", "states:read:sensor.*"]);
    let (code, _) = rest(&server, &limited, "GET", &by_lamp, None).await;
    assert_eq!(code, 403);

    // After a restart only the disk has them.
    server.shutdown().await.unwrap();
    let server = start(&dir).await;
    let (code, r) = rest(&server, &owner, "GET", &by_lamp, None).await;
    assert_eq!(code, 200, "{r}");
    check(&r);
    server.shutdown().await.unwrap();
}

/// Stored automations that can't be read at start (here a folder where the file should be: a
/// disk or permissions error) are never saved over: the server runs, saving is refused, and
/// once the file is back so are the automations.
#[tokio::test]
async fn unreadable_automations_are_never_saved_over() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = owner(&dir);
    let (st, v) = rest(&server, &owner, "PUT", "/api/runewatt/automations/porch", Some(porch("porch"))).await;
    assert_eq!(st, 200, "{v}");
    server.shutdown().await.unwrap();

    let file = dir.path().join(".storage").join("runewatt.automations");
    let kept = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let server = start(&dir).await;
    let (st, v) = rest(&server, &owner, "PUT", "/api/runewatt/automations/hall", Some(porch("hall"))).await;
    assert_eq!(st, 503, "{v}");
    assert!(file.is_dir(), "nothing was saved in its place");
    server.shutdown().await.unwrap();

    std::fs::remove_dir(&file).unwrap();
    std::fs::write(&file, kept).unwrap();
    let server = start(&dir).await;
    let (_, list) = rest(&server, &owner, "GET", "/api/runewatt/automations", None).await;
    assert!(list.to_string().contains("\"porch\""), "{list}");
    server.shutdown().await.unwrap();
}
