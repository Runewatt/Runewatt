#![allow(dead_code)]
use futures::{SinkExt, StreamExt};
use runewatt_plugin_host::HostPolicy;
use runewatt_server::plugins::{self, Grants, PluginOptions};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

pub const EVIL: &str = "dev.runewatt.examples.attack_fixture";

pub fn scratch() -> PathBuf {
    PathBuf::from("/home/claude/review-scratch")
}

pub fn policy() -> HostPolicy {
    HostPolicy {
        call_timeout: Duration::from_secs(5),
        init_timeout: Duration::from_secs(20),
        restart_base: Duration::from_millis(50),
        restart_max: Duration::from_millis(400),
        max_consecutive_failures: 20,
        ..HostPolicy::default()
    }
}

pub async fn start(dir: &tempfile::TempDir) -> Server {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "error".into()))
        .with_test_writer()
        .try_init();
    // v0.2 port: the reviewer's evil.rwp is now refused at install (domains "call"/"entity" are
    // reserved), so the same attacks run from plugins/attack-fixture under a legal domain.
    let p = std::path::PathBuf::from("/home/claude/runewatt/plugins");
    plugins::cli_trust_add(dir.path(), &p.join("dev-keys/dev.pub.json")).unwrap();
    plugins::cli_install(dir.path(), &p.join("dist/attack-fixture.rwp"), Grants::All, false, None).unwrap();
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: PluginOptions { policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub struct Client {
    pub ws: Ws,
    pub next: u64,
    pub backlog: Vec<Value>,
}

impl Client {
    pub async fn connect(server: &Server) -> Self {
        let token = server.initial_token.clone().unwrap();
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
        let mut c = Client { ws: { ws.next().await; ws }, next: 1, backlog: vec![] };
        c.send(json!({"type": "auth", "access_token": token})).await;
        assert_eq!(c.recv().await["type"], "auth_ok");
        c
    }
    pub async fn send(&mut self, v: Value) {
        self.ws.send(Message::Text(v.to_string().into())).await.unwrap();
    }
    pub async fn recv(&mut self) -> Value {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(60), self.ws.next()).await.expect("ws timeout").unwrap().unwrap();
            if let Message::Text(t) = m {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }
    pub async fn cmd(&mut self, mut v: Value) -> Value {
        let id = self.next;
        self.next += 1;
        v["id"] = json!(id);
        self.send(v).await;
        loop {
            let m = self.recv().await;
            if m["id"] == id && (m["type"] == "result" || m["type"] == "pong") {
                return m;
            }
            self.backlog.push(m);
        }
    }
    pub async fn ok(&mut self, v: Value) -> Value {
        let m = self.cmd(v.clone()).await;
        assert_eq!(m["success"], true, "{v} -> {m}");
        m["result"].clone()
    }
    pub async fn event(&mut self, sub: u64, pred: impl Fn(&Value) -> bool) -> Value {
        if let Some(i) = self.backlog.iter().position(|m| m["id"] == sub && m["type"] == "event" && pred(&m["event"])) {
            return self.backlog.remove(i)["event"].clone();
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < deadline, "event never arrived on subscription {sub}");
            let m = self.recv().await;
            if m["id"] == sub && m["type"] == "event" && pred(&m["event"]) {
                return m["event"].clone();
            }
            self.backlog.push(m);
        }
    }
    pub async fn plugin(&mut self, id: &str) -> Value {
        let list = self.ok(json!({"type": "runewatt/plugins/list"})).await;
        list.as_array().unwrap().iter().find(|p| p["plugin_id"] == id).cloned().unwrap_or(Value::Null)
    }
    pub async fn wait_status(&mut self, id: &str, status: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let p = self.plugin(id).await;
            if p["status"] == status {
                return p;
            }
            assert!(Instant::now() < deadline, "{id} never reached {status}: {p}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    pub async fn evil(&mut self, service: &str, data: Value) -> Value {
        self.cmd(json!({"type": "call_service", "domain": "attack_fixture", "service": service, "service_data": data, "return_response": true})).await
    }
}
