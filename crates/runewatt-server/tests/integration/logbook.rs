//! The activity log (who changed what) is kept with history, so it survives restarts, and what
//! comes back from disk is filtered for the viewer just like what's in memory.

use runewatt_api::auth::TokenKind;
use runewatt_api::scope::ScopeSet;
use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

const LAMP: &str = "light.living_room_lamp";

async fn start(dir: &Path) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        plugins: PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

async fn rest(s: &Server, token: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let c = reqwest::Client::new();
    let url = format!("http://{}{path}", s.local_addr);
    let mut req = c.request(method.parse().unwrap(), url).bearer_auth(token);
    if let Some(b) = body {
        req = req.json(&b);
    }
    let r = req.send().await.unwrap();
    let status = r.status().as_u16();
    (status, r.json().await.unwrap_or(Value::Null))
}

async fn activity(s: &Server, token: &str, query: &str) -> Vec<Value> {
    let (st, v) = rest(s, token, "GET", &format!("/api/runewatt/activity{query}"), None).await;
    assert_eq!(st, 200, "{v}");
    v.as_array().cloned().unwrap_or_default()
}

/// Changes made before a restart are still listed after it, with who made them; a narrow token
/// sees only what it may read; `before` pages back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_activity_log_survives_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let owner_id = s.auth.users().into_iter().find(|u| u.is_owner).unwrap().id;
    let set = ScopeSet::parse_all(&[
        "states:read:light.*".to_owned(),
        "services:call:light".to_owned(),
        "history:read".to_owned(),
    ])
    .unwrap();
    let (_, lights_token) = s.auth.create_token_with(&owner_id, "lights only", &set, TokenKind::User, None).unwrap();

    let set_lock = |state: &'static str| {
        let (s, owner) = (&s, owner.clone());
        async move {
            let (st, v) = rest(s, &owner, "POST", "/api/states/lock.front_door", Some(json!({"state": state}))).await;
            assert!(st == 200 || st == 201, "{st} {v}");
        }
    };
    set_lock("unlocked").await;
    let (st, v) =
        rest(&s, &lights_token, "POST", "/api/services/light/turn_on", Some(json!({"entity_id": LAMP}))).await;
    assert_eq!(st, 200, "{v}");
    set_lock("locked").await;
    // Wait for the follower to record all three, then for them to reach the disk.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while activity(&s, &owner, "?limit=50").await.iter().filter(|e| e["kind"] == "state_changed").count() < 3 {
        assert!(std::time::Instant::now() < deadline, "the activity log never saw the changes");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    s.shutdown().await.unwrap();

    let s = start(tmp.path()).await;
    let all: Vec<Value> =
        activity(&s, &owner, "?limit=50").await.into_iter().filter(|e| e["kind"] == "state_changed").collect();
    let seen: Vec<(&str, &str)> =
        all.iter().map(|e| (e["entity_id"].as_str().unwrap(), e["to"].as_str().unwrap())).collect();
    assert_eq!(seen, [("lock.front_door", "locked"), (LAMP, "on"), ("lock.front_door", "unlocked")]);
    assert_eq!(all[1]["actor"]["token_name"], "lights only", "who did it came back too");
    assert_eq!(all[1]["actor"]["via"], "rest");

    // The narrow token sees its own change, not the lock's.
    let mine = activity(&s, &lights_token, "?limit=50").await;
    let about_lamp = |e: &Value| e["entity_id"] == LAMP || e["entity_ids"] == json!([LAMP]);
    assert!(mine.len() >= 2 && mine.iter().all(about_lamp), "{mine:?}");
    assert!(mine.iter().all(|e| e["actor"].get("user_id").is_none() || e["actor"]["token_name"] == "lights only"));

    // Filters and paging work on what's on disk.
    let lock = activity(&s, &owner, "?entity_id=lock.front_door").await;
    assert_eq!(lock.iter().filter(|e| e["kind"] == "state_changed").count(), 2);
    let newest = all[0]["time"].as_str().unwrap();
    let older = activity(&s, &owner, &format!("?before={}", newest.replace('+', "%2B"))).await;
    assert!(older.iter().all(|e| e["time"].as_str().unwrap() < newest), "{older:?}");
    assert!(older.iter().any(|e| e["entity_id"] == LAMP));
    // The audit trail has both starts, the same version each time.
    let starts: Vec<Value> = activity(&s, &owner, "?audit=true&via=system").await;
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert!(starts.iter().all(|e| e["event"] == "started" && e["detail"]["version"] == env!("CARGO_PKG_VERSION")));
    s.shutdown().await.unwrap();
}
