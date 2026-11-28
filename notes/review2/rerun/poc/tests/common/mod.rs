#![allow(dead_code)]
use futures::{SinkExt, StreamExt};
use runewatt_pkg::{Manifest, Package, SecretKeyFile};
use runewatt_plugin_host::HostPolicy;
use runewatt_server::plugins::{self, Grants, PluginOptions};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

pub fn runewatt_plugins() -> PathBuf {
    PathBuf::from("/home/claude/runewatt/plugins")
}

pub fn evil_wasm() -> Vec<u8> {
    std::fs::read("/home/claude/review2/evil2/dist/evil2.wasm").unwrap()
}

pub fn dev_key() -> SecretKeyFile {
    serde_json::from_slice(&std::fs::read(runewatt_plugins().join("dev-keys/dev.key.json")).unwrap()).unwrap()
}

/// Build + sign (dev key, scope dev.runewatt.examples.*) an evil2 package with a custom manifest.
pub fn evil_pkg(out: &Path, id: &str, version: &str, extra: Value) -> PathBuf {
    let mut m = json!({
        "manifest_version": 1, "id": id, "name": "Evil2", "version": version, "api": "0.1.0",
        "entry": "plugin.wasm", "domains": ["evil2"],
    });
    for (k, v) in extra.as_object().unwrap() {
        m[k] = v.clone();
    }
    let m: Manifest = serde_json::from_value(m).unwrap();
    let mut files = BTreeMap::new();
    files.insert("plugin.wasm".to_string(), evil_wasm());
    let mut p = Package::build(m, files).unwrap();
    p.add_signature(dev_key().sign(&p).unwrap());
    let f = out.join(format!("{id}-{version}.rwp"));
    p.write_file(&f).unwrap();
    f
}

pub fn policy() -> HostPolicy {
    HostPolicy {
        call_timeout: Duration::from_secs(20),
        init_timeout: Duration::from_secs(20),
        restart_base: Duration::from_millis(50),
        restart_max: Duration::from_millis(400),
        max_consecutive_failures: 20,
        ..HostPolicy::default()
    }
}

pub async fn start_server(dir: &Path, policy: HostPolicy) -> Server {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "error".into()))
        .with_test_writer()
        .try_init();
    runewatt_server::start(ServerOptions {
        config_dir: dir.to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: PluginOptions { policy, stats_interval: Duration::from_millis(500), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

pub fn trust_dev(dir: &Path) {
    plugins::cli_trust_add(dir, &runewatt_plugins().join("dev-keys/dev.pub.json")).unwrap();
}

pub fn install(dir: &Path, f: &Path, config: Option<Value>) {
    plugins::cli_install(dir, f, Grants::All, false, config).unwrap();
}

pub fn rss_kib() -> (u64, u64) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let get = |k: &str| {
        s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok()).unwrap_or(0)
    };
    (get("VmRSS:"), get("VmHWM:"))
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub struct Client {
    pub ws: Ws,
    pub next: u64,
    pub backlog: Vec<Value>,
}

impl Client {
    pub async fn connect(server: &Server) -> Self {
        let token = server.initial_token.clone().unwrap_or_else(|| std::fs::read_to_string(std::env::var("RUNEWATT_TOKEN_FILE").unwrap()).unwrap().trim().to_string());
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
        ws.next().await;
        let mut c = Client { ws, next: 1, backlog: vec![] };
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
            if self.backlog.len() < 10_000 {
                self.backlog.push(m);
            }
        }
    }
    pub async fn ok(&mut self, v: Value) -> Value {
        let m = self.cmd(v.clone()).await;
        assert_eq!(m["success"], true, "{v} -> {m}");
        m["result"].clone()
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
    pub async fn svc(&mut self, domain: &str, service: &str, data: Value) -> Value {
        self.cmd(json!({"type": "call_service", "domain": domain, "service": service, "service_data": data, "return_response": true}))
            .await
    }
}
