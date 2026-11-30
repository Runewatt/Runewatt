//! Home Assistant's `execute_script` and `subscribe_trigger`.

use futures::{SinkExt, StreamExt};
use runewatt_api::auth::TokenKind;
use runewatt_api::scope::ScopeSet;
use runewatt_core::{Attributes, EntityId, SetStateOptions};
use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

async fn start(dir: &std::path::Path) -> Server {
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
    /// Events that came while waiting for a result.
    early: Vec<Value>,
}

impl Client {
    async fn connect(server: &Server, token: &str) -> Self {
        let (mut ws, _) =
            tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
        ws.next().await;
        let mut c = Client { ws, next: 1, early: Vec::new() };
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
    async fn cmd(&mut self, mut v: Value) -> (u64, Value) {
        let id = self.next;
        self.next += 1;
        v["id"] = json!(id);
        self.ws.send(Message::Text(v.to_string().into())).await.unwrap();
        loop {
            let m = self.recv().await;
            if m["id"] == id && m["type"] == "result" {
                return (id, m);
            }
            if m["type"] == "event" {
                self.early.push(m);
            }
        }
    }
    async fn ok(&mut self, v: Value) -> Value {
        let (_, m) = self.cmd(v.clone()).await;
        assert_eq!(m["success"], true, "{v} -> {m}");
        m["result"].clone()
    }
    /// The next event of subscription `id`.
    async fn event(&mut self, id: u64) -> Value {
        if let Some(i) = self.early.iter().position(|m| m["id"] == id) {
            return self.early.remove(i)["event"].clone();
        }
        loop {
            let m = self.recv().await;
            if m["id"] == id && m["type"] == "event" {
                return m["event"].clone();
            }
        }
    }
}

fn set(s: &Server, id: &str, v: &str) {
    s.runewatt.states.set(EntityId::new(id).unwrap(), v, Attributes::new(), SetStateOptions::default()).unwrap();
}

/// Actions run once as the caller, with the caller's permissions, leaving no script behind.
#[tokio::test]
async fn execute_script_runs_actions_once() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;
    ws.ok(json!({"type": "input_boolean/create", "name": "Porch"})).await;

    let (sub, _) = ws.cmd(json!({"type": "subscribe_events", "event_type": "sums_done"})).await;
    let r = ws
        .ok(json!({"type": "execute_script", "variables": {"n": 2}, "sequence": [
            {"variables": {"x": "{{ n + 1 }}"}},
            {"action": "input_boolean.turn_on", "target": {"entity_id": "input_boolean.porch"}},
            {"event": "sums_done", "event_data": {"x": "{{ x }}"}},
        ]}))
        .await;
    assert!(r["context"]["id"].is_string(), "{r}");
    assert_eq!(r["response"], Value::Null);
    let ev = ws.event(sub).await;
    assert_eq!(ev["data"]["x"], json!(3));
    assert_eq!(ev["context"]["parent_id"], r["context"]["id"], "{ev}");
    assert_eq!(s.runewatt.states.get_str("input_boolean.porch").unwrap().state, "on");
    let owner_id = s.auth.users()[0].id.clone();
    assert_eq!(ev["context"]["user_id"], json!(owner_id), "the run's changes are the caller's");
    assert!(s.runewatt.states.all().iter().all(|st| st.entity_id.domain() != "script"), "no script.* entity is left");

    // A mistake, a failure, and a token without the scope.
    let (_, m) = ws.cmd(json!({"type": "execute_script", "sequence": [{"delay": "soon"}]})).await;
    assert_eq!(m["error"]["code"], "invalid_format", "{m}");
    let (_, m) = ws
        .cmd(json!({"type": "execute_script", "sequence": [{"event": "x", "event_data": {"v": "{{ 1 / 0 }}"}}]}))
        .await;
    assert_eq!(m["error"]["code"], "home_assistant_error", "{m}");
    let scopes = ScopeSet::parse_all(&["states:read:*".to_owned()]).unwrap();
    let (_, reader) = s.auth.create_token_with(&owner_id, "reader", &scopes, TokenKind::User, None).unwrap();
    let mut rd = Client::connect(&s, &reader).await;
    let (_, m) = rd
        .cmd(json!({"type": "execute_script", "sequence": [{"action": "input_boolean.turn_off", "target": {"entity_id": "input_boolean.porch"}}]}))
        .await;
    assert_eq!(m["error"]["code"], "unauthorized", "{m}");
    assert_eq!(s.runewatt.states.get_str("input_boolean.porch").unwrap().state, "on");
    s.shutdown().await.unwrap();
}

/// A trigger sends an event each time it fires, until unsubscribed, and only for entities the
/// token may read.
#[tokio::test]
async fn subscribe_trigger_follows_a_trigger() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    set(&s, "sensor.temp", "20");
    let mut ws = Client::connect(&s, &owner).await;
    let (sub, m) = ws
        .cmd(json!({"type": "subscribe_trigger", "trigger": {"trigger": "state", "entity_id": "sensor.temp", "to": "25"}}))
        .await;
    assert_eq!(m["success"], true, "{m}");
    set(&s, "sensor.temp", "22");
    set(&s, "sensor.temp", "25");
    let ev = ws.event(sub).await;
    let t = &ev["variables"]["trigger"];
    assert_eq!(t["platform"], "state", "{ev}");
    assert_eq!(t["entity_id"], "sensor.temp");
    assert_eq!(t["from_state"]["state"], "22");
    assert_eq!(t["to_state"]["state"], "25");
    assert!(ev["context"]["id"].is_string());
    set(&s, "sensor.temp", "20");
    set(&s, "sensor.temp", "25");
    assert_eq!(ws.event(sub).await["variables"]["trigger"]["from_state"]["state"], "20");
    let (_, m) = ws.cmd(json!({"type": "unsubscribe_events", "subscription": sub})).await;
    assert_eq!(m["success"], true);

    let (_, m) = ws.cmd(json!({"type": "subscribe_trigger", "trigger": {"trigger": "nonsense"}})).await;
    assert_eq!(m["error"]["code"], "invalid_format", "{m}");
    let (_, m) = ws.cmd(json!({"type": "subscribe_trigger"})).await;
    assert_eq!(m["error"]["code"], "invalid_format", "{m}");

    let owner_id = s.auth.users()[0].id.clone();
    let scopes = ScopeSet::parse_all(&["states:read:sensor.other".to_owned()]).unwrap();
    let (_, reader) = s.auth.create_token_with(&owner_id, "reader", &scopes, TokenKind::User, None).unwrap();
    let mut rd = Client::connect(&s, &reader).await;
    let (_, m) = rd
        .cmd(json!({"type": "subscribe_trigger", "trigger": [{"trigger": "state", "entity_id": "sensor.temp"}]}))
        .await;
    assert_eq!(m["error"]["code"], "unauthorized", "{m}");
    s.shutdown().await.unwrap();
}

#[tokio::test]
async fn assist_pipeline_run_answers_a_typed_sentence() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;

    let (id, r) = ws
        .cmd(json!({"type": "assist_pipeline/run", "start_stage": "intent", "end_stage": "intent",
            "input": {"text": "turn on the moon"}}))
        .await;
    assert_eq!(r["success"], true, "{r}");
    let mut kinds = Vec::new();
    loop {
        let ev = ws.event(id).await;
        let kind = ev["type"].as_str().unwrap().to_owned();
        if kind == "intent-end" {
            assert!(ev["data"]["intent_output"]["response"]["speech"]["plain"]["speech"].is_string(), "{ev}");
        }
        kinds.push(kind.clone());
        if kind == "run-end" {
            break;
        }
    }
    assert_eq!(kinds, ["run-start", "intent-start", "intent-end", "run-end"]);

    // Wake words are satellites' own.
    let (_, r) = ws.cmd(json!({"type": "assist_pipeline/run", "start_stage": "wake_word", "end_stage": "tts"})).await;
    assert_eq!(r["success"], false, "{r}");
    // Speech in: run-start names the binary stream the audio comes on, each frame starting with
    // its id. With no speech-to-text service the run fails, and the frames go nowhere.
    let (id, r) = ws
        .cmd(json!({"type": "assist_pipeline/run", "start_stage": "stt", "end_stage": "tts",
            "input": {"sample_rate": 44100}}))
        .await;
    assert_eq!(r["success"], true, "{r}");
    let start = ws.event(id).await;
    assert_eq!(start["type"], "run-start");
    let handler = start["data"]["runner_data"]["stt_binary_handler_id"].as_u64().expect("a handler id");
    ws.ws.send(Message::Binary(vec![handler as u8, 0, 0, 1, 0].into())).await.unwrap();
    ws.ws.send(Message::Binary(vec![handler as u8].into())).await.unwrap();
    let e = ws.event(id).await;
    assert_eq!((&e["type"], &e["data"]["code"]), (&json!("error"), &json!("stt-provider-missing")), "{e}");
    assert_eq!(ws.event(id).await["type"], "run-end");
    // The connection carries on.
    let (_, r) = ws
        .cmd(json!({"type": "assist_pipeline/run", "start_stage": "stt", "end_stage": "tts",
            "input": {"sample_rate": 4}}))
        .await;
    assert_eq!(r["success"], false, "{r}");
    ws.ok(json!({"type": "get_config"})).await;
}
