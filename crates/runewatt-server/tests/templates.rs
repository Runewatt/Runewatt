//! Home Assistant's template commands: `render_template` and `POST /api/template`.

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
        }
    }
    /// The next event of subscription `id`.
    async fn event(&mut self, id: u64) -> Value {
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

/// A template renders once over REST, and over the WebSocket again each time what it reads
/// changes; errors fail the command or come as events; and a token reads only what it may.
#[tokio::test]
async fn templates_render_and_follow_what_they_read() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    set(&s, "sensor.temp", "20");
    set(&s, "sensor.other", "5");

    // Once, as text.
    let c = reqwest::Client::new();
    let base = format!("http://{}", s.local_addr);
    let post = |body: Value, token: &str| {
        c.post(format!("{base}/api/template")).bearer_auth(token).body(body.to_string()).send()
    };
    let r = post(json!({"template": "{{ states('sensor.temp') }} and {{ n + 1 }}", "variables": {"n": 2}}), &owner)
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert!(r.headers()["content-type"].to_str().unwrap().starts_with("text/plain"));
    assert_eq!(r.text().await.unwrap(), "20 and 3");
    let r = post(json!({"template": "{{ nope( }}"}), &owner).await.unwrap();
    assert_eq!(r.status(), 400);
    let m: Value = r.json().await.unwrap();
    assert!(m["message"].as_str().unwrap().starts_with("Error rendering template"), "{m}");
    let r = post(json!({"nothing": 1}), &owner).await.unwrap();
    assert_eq!(r.status(), 400);

    // Followed: an event now, and again when sensor.temp changes but not sensor.other.
    let mut ws = Client::connect(&s, &owner).await;
    let (sub, m) =
        ws.cmd(json!({"type": "render_template", "template": "{{ states('sensor.temp') | float * 2 }}"})).await;
    assert_eq!(m["success"], true, "{m}");
    let ev = ws.event(sub).await;
    assert_eq!(ev["result"], json!(40.0));
    assert_eq!(ev["listeners"], json!({"all": false, "domains": [], "entities": ["sensor.temp"], "time": false}));
    set(&s, "sensor.other", "6");
    set(&s, "sensor.temp", "21");
    let ev = ws.event(sub).await;
    assert_eq!(ev["result"], json!(42.0));
    // A change that leaves the result alone sends nothing; the next one that changes it does.
    set(&s, "sensor.temp", "21.0");
    tokio::time::sleep(Duration::from_millis(1200)).await;
    set(&s, "sensor.temp", "22");
    assert_eq!(ws.event(sub).await["result"], json!(44.0));
    let (_, m) = ws.cmd(json!({"type": "unsubscribe_events", "subscription": sub})).await;
    assert_eq!(m["success"], true, "{m}");

    // Errors: the command fails, or with report_errors, an event says why.
    let (_, m) = ws.cmd(json!({"type": "render_template", "template": "{{ 1 / 0 }}"})).await;
    assert_eq!(m["success"], false, "{m}");
    assert_eq!(m["error"]["code"], "template_error");
    let (sub, m) = ws.cmd(json!({"type": "render_template", "template": "{{ 1 / 0 }}", "report_errors": true})).await;
    assert_eq!(m["success"], true, "{m}");
    let ev = ws.event(sub).await;
    assert_eq!(ev["level"], "ERROR");
    assert!(ev["error"].is_string(), "{ev}");
    let (_, m) = ws.cmd(json!({"type": "render_template"})).await;
    assert_eq!(m["error"]["code"], "invalid_format");

    // A token that reads only sensor.temp.
    let owner_id = s.auth.users()[0].id.clone();
    let scopes = ScopeSet::parse_all(&["states:read:sensor.temp".to_owned()]).unwrap();
    let (_, reader) = s.auth.create_token_with(&owner_id, "reader", &scopes, TokenKind::User, None).unwrap();
    let r = post(json!({"template": "{{ states.sensor | map(attribute='entity_id') | join(',') }}"}), &reader)
        .await
        .unwrap();
    assert_eq!(r.text().await.unwrap(), "sensor.temp");
    let r = post(json!({"template": "{{ states('sensor.other') }}"}), &reader).await.unwrap();
    assert_eq!(r.status(), 400);
    let mut ws = Client::connect(&s, &reader).await;
    let (_, m) = ws.cmd(json!({"type": "render_template", "template": "{{ states('sensor.other') }}"})).await;
    assert_eq!(m["error"]["code"], "template_error", "{m}");

    // Without states:read, neither.
    let scopes = ScopeSet::parse_all(&["history:read".to_owned()]).unwrap();
    let (_, none) = s.auth.create_token_with(&owner_id, "none", &scopes, TokenKind::User, None).unwrap();
    assert_eq!(post(json!({"template": "1"}), &none).await.unwrap().status(), 401);
    s.shutdown().await.unwrap();
}
