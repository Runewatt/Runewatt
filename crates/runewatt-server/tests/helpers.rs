//! Helpers end to end: made over HA's WebSocket commands, changed through their services,
//! kept across restarts, renamed and deleted; and HA's own helpers brought over by the importer.

use futures::{SinkExt, StreamExt};
use runewatt_api::auth::TokenKind;
use runewatt_api::scope::ScopeSet;
use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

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

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Client {
    ws: Ws,
    next: u64,
}

impl Client {
    async fn connect(server: &Server, token: &str) -> Self {
        let (mut ws, _) =
            tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
        ws.next().await;
        let mut c = Client { ws, next: 1 };
        c.ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
        assert_eq!(c.recv().await["type"], "auth_ok");
        c
    }
    async fn recv(&mut self) -> Value {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(30), self.ws.next()).await.expect("ws timeout");
            if let Message::Text(t) = m.unwrap().unwrap() {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }
    async fn cmd(&mut self, mut v: Value) -> Value {
        let id = self.next;
        self.next += 1;
        v["id"] = json!(id);
        self.ws.send(Message::Text(v.to_string().into())).await.unwrap();
        loop {
            let m = self.recv().await;
            if m["id"] == id && m["type"] == "result" {
                return m;
            }
        }
    }
    async fn ok(&mut self, v: Value) -> Value {
        let r = self.cmd(v.clone()).await;
        assert_eq!(r["success"], true, "{v} -> {r}");
        r["result"].clone()
    }
}

async fn call(s: &Server, token: &str, service: &str, data: Value) -> u16 {
    let (domain, service) = service.split_once('.').unwrap();
    let r = reqwest::Client::new()
        .post(format!("http://{}/api/services/{domain}/{service}", s.local_addr))
        .bearer_auth(token)
        .json(&data)
        .send()
        .await
        .unwrap();
    r.status().as_u16()
}

fn state(s: &Server, id: &str) -> Option<String> {
    s.runewatt.states.get_str(id).map(|st| st.state.clone())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn helpers_are_made_used_kept_renamed_and_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;

    let made = ws.ok(json!({"type": "input_boolean/create", "name": "Guest mode", "icon": "mdi:account"})).await;
    assert_eq!(made["id"], "guest_mode");
    ws.ok(json!({"type": "counter/create", "name": "Visitors", "maximum": 100})).await;
    ws.ok(json!({"type": "input_select/create", "name": "Scene", "options": ["Relax", "Movie", "Bright"]})).await;
    let bad = ws.cmd(json!({"type": "input_number/create", "name": "Target", "min": 30, "max": 10})).await;
    assert_eq!(bad["success"], false, "{bad}");
    assert_eq!(ws.ok(json!({"type": "counter/list"})).await.as_array().unwrap().len(), 1);

    assert_eq!(state(&s, "input_boolean.guest_mode").as_deref(), Some("off"));
    let g = s.runewatt.states.get_str("input_boolean.guest_mode").unwrap();
    assert_eq!(g.attributes["friendly_name"], "Guest mode");
    assert_eq!(g.attributes["icon"], "mdi:account");
    assert_eq!(state(&s, "input_select.scene").as_deref(), Some("Relax"));

    assert_eq!(call(&s, &owner, "input_boolean.toggle", json!({"entity_id": "input_boolean.guest_mode"})).await, 200);
    assert_eq!(state(&s, "input_boolean.guest_mode").as_deref(), Some("on"));
    let st =
        call(&s, &owner, "input_select.select_option", json!({"entity_id": "input_select.scene", "option": "Disco"}));
    assert_eq!(st.await, 400);
    assert_eq!(state(&s, "input_select.scene").as_deref(), Some("Relax"));
    call(&s, &owner, "input_select.select_previous", json!({"entity_id": "input_select.scene"})).await;
    assert_eq!(state(&s, "input_select.scene").as_deref(), Some("Bright"));

    // Fifty increments at once: none is lost.
    let incs = (0..50).map(|_| call(&s, &owner, "counter.increment", json!({"entity_id": "counter.visitors"})));
    assert!(futures::future::join_all(incs).await.iter().all(|c| *c == 200));
    assert_eq!(state(&s, "counter.visitors").as_deref(), Some("50"));
    // A lower maximum brings the count down to it.
    ws.ok(json!({"type": "counter/update", "counter_id": "visitors", "maximum": 10})).await;
    assert_eq!(state(&s, "counter.visitors").as_deref(), Some("10"));

    // Only the owner manages helpers.
    let owner_id = s.auth.users().into_iter().find(|u| u.is_owner).unwrap().id;
    let set = ScopeSet::parse_all(&["states:read:*".to_owned()]).unwrap();
    let (_, reader) = s.auth.create_token_with(&owner_id, "reader", &set, TokenKind::User, None).unwrap();
    let mut rws = Client::connect(&s, &reader).await;
    assert_eq!(rws.cmd(json!({"type": "input_boolean/list"})).await["success"], false);
    assert_eq!(
        rws.cmd(json!({"type": "input_boolean/delete", "input_boolean_id": "guest_mode"})).await["success"],
        false
    );
    s.shutdown().await.unwrap();

    // Values survive a restart.
    let s = start(tmp.path()).await;
    assert_eq!(state(&s, "input_boolean.guest_mode").as_deref(), Some("on"));
    assert_eq!(state(&s, "counter.visitors").as_deref(), Some("10"));
    assert_eq!(state(&s, "input_select.scene").as_deref(), Some("Bright"));

    // A renamed entity keeps working under its new id.
    let mut ws = Client::connect(&s, &owner).await;
    s.runewatt
        .registries
        .entities
        .update(
            &"input_boolean.guest_mode".parse().unwrap(),
            runewatt_core::registry::EntityUpdate {
                new_entity_id: Some("input_boolean.visitors_staying".parse().unwrap()),
                name: Some(Some("Visitors staying".into())),
                ..Default::default()
            },
        )
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while state(&s, "input_boolean.visitors_staying").is_none() {
        assert!(std::time::Instant::now() < deadline, "the renamed helper never showed up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(state(&s, "input_boolean.guest_mode"), None);
    let v = s.runewatt.states.get_str("input_boolean.visitors_staying").unwrap();
    assert_eq!((v.state.as_str(), &v.attributes["friendly_name"]), ("on", &json!("Visitors staying")));
    call(&s, &owner, "input_boolean.turn_off", json!({"entity_id": "input_boolean.visitors_staying"})).await;
    assert_eq!(state(&s, "input_boolean.visitors_staying").as_deref(), Some("off"));

    ws.ok(json!({"type": "input_boolean/delete", "input_boolean_id": "guest_mode"})).await;
    assert_eq!(state(&s, "input_boolean.visitors_staying"), None);
    assert!(s.runewatt.registries.entities.get(&"input_boolean.visitors_staying".parse().unwrap()).is_none());
    s.shutdown().await.unwrap();
    let s = start(tmp.path()).await;
    assert_eq!(state(&s, "input_boolean.visitors_staying"), None, "deleted for good");
    assert_eq!(state(&s, "input_boolean.guest_mode"), None);
    s.shutdown().await.unwrap();
}

fn write(dir: &Path, key: &str, data: Value) {
    let s = dir.join(".storage");
    std::fs::create_dir_all(&s).unwrap();
    let body = json!({"version": 1, "minor_version": 1, "key": key, "data": data});
    std::fs::write(s.join(key), serde_json::to_vec(&body).unwrap()).unwrap();
}

/// HA's helpers come over with their entities and last values, and work at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn helpers_from_home_assistant_come_back_to_life() {
    let tmp = tempfile::tempdir().unwrap();
    let (ha, config) = (tmp.path().join("ha"), tmp.path().join("config"));
    write(&ha, "input_boolean", json!({"items": [{"id": "guest_mode", "name": "Guest mode", "icon": "mdi:account"}]}));
    write(
        &ha,
        "counter",
        json!({"items": [{"id": "coffees", "name": "Coffees", "initial": 0, "step": 1,
                                            "restore": true, "minimum": null, "maximum": null}]}),
    );
    write(&ha, "input_number", json!({"items": [{"id": "bad", "name": "Bad", "min": 5, "max": 1}]}));
    write(
        &ha,
        "core.entity_registry",
        json!({"entities": [
            {"id": "e1", "entity_id": "input_boolean.guests", "platform": "input_boolean", "unique_id": "guest_mode",
             "name": "Guests here"},
            {"id": "e2", "entity_id": "counter.coffees", "platform": "counter", "unique_id": "coffees"}
        ]}),
    );
    write(
        &ha,
        "core.restore_state",
        json!([
            {"state": {"entity_id": "input_boolean.guests", "state": "on", "attributes": {},
                       "last_changed": "2026-11-01T10:00:00+00:00", "last_updated": "2026-11-01T10:00:00+00:00"}},
            {"state": {"entity_id": "counter.coffees", "state": "4", "attributes": {},
                       "last_changed": "2026-11-01T10:00:00+00:00", "last_updated": "2026-11-01T10:00:00+00:00"}}
        ]),
    );
    let r = runewatt_server::ha_import::apply(&ha, &config).unwrap();
    assert_eq!(r.found_helpers, 3);
    assert_eq!(r.helpers, ["input_boolean.guest_mode", "counter.coffees"]);
    assert!(r.skipped.iter().any(|s| s.kind == "helper" && s.what == "input_number Bad"), "{:?}", r.skipped);

    let s = start(&config).await;
    let owner = s.initial_token.clone().unwrap();
    // HA's entity id and name are kept, and the value is HA's last one.
    let g = s.runewatt.states.get_str("input_boolean.guests").unwrap();
    assert_eq!((g.state.as_str(), &g.attributes["friendly_name"]), ("on", &json!("Guests here")));
    assert_eq!(state(&s, "counter.coffees").as_deref(), Some("4"));
    call(&s, &owner, "counter.increment", json!({"entity_id": "counter.coffees"})).await;
    assert_eq!(state(&s, "counter.coffees").as_deref(), Some("5"));
    s.shutdown().await.unwrap();

    let again = runewatt_server::ha_import::apply(&ha, &config).unwrap();
    assert!(again.helpers.is_empty());
}
