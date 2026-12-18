//! End-to-end: real server + real wasm plugins (built and signed by `plugins/build.sh`),
//! driven over Home Assistant's WebSocket protocol, REST, and the `runewatt/plugins/*` API.

#[path = "support/matter_server.rs"]
mod matter_server;
mod support;

use futures::{SinkExt, StreamExt};
use runewatt_plugin_host::HostPolicy;
use runewatt_server::plugins::{self, Grants, PluginOptions};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

const THERMO: &str = "dev.runewatt.examples.virtual_thermostat";
const EVIL: &str = "dev.runewatt.examples.malicious_test";
/// The thermostat as someone else's plugin: Install from GitHub refuses Runewatt's own ids.
const COMMUNITY_THERMO: &str = "io.github.alice.thermo";

fn plugins_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

fn dist(name: &str) -> PathBuf {
    let p = plugins_dir().join("dist").join(name);
    assert!(p.exists(), "{} missing — run plugins/build.sh first", p.display());
    p
}

fn policy() -> HostPolicy {
    HostPolicy {
        fuel_per_call: 300_000_000,
        call_timeout: Duration::from_secs(10),
        init_timeout: Duration::from_secs(20),
        restart_base: Duration::from_millis(50),
        restart_max: Duration::from_millis(400),
        max_consecutive_failures: 6,
        // RUNEWATT_TEST_ENGINE=pulley runs the same suite on the Pulley interpreter.
        engine: std::env::var("RUNEWATT_TEST_ENGINE").ok().map(|e| e.parse().unwrap()).unwrap_or_default(),
        ..HostPolicy::default()
    }
}

/// `plugins::cli_install`. A package allowed unsigned is first signed by a key the test trusts
/// for its id only: a domain one of Runewatt's own plugins declares may be used only by a
/// package signed by a key trusted for that plugin. A signed package is installed as it is.
fn install_trusted(
    config_dir: &std::path::Path,
    file: &std::path::Path,
    grants: Grants,
    allow_unsigned: bool,
    config: Option<Value>,
) -> anyhow::Result<runewatt_pkg::LockEntry> {
    if !allow_unsigned {
        return plugins::cli_install(config_dir, file, grants, allow_unsigned, config);
    }
    let mut package = runewatt_pkg::Package::read_file(file)?;
    let id = package.manifest().id.clone();
    let key = runewatt_pkg::SecretKeyFile::generate();
    package.add_signature(key.sign(&package)?);
    let signed = config_dir.join(format!("{id}.signed.rwp"));
    package.write_file(&signed)?;
    let key_file = config_dir.join(format!("{id}.pub.json"));
    std::fs::write(&key_file, serde_json::to_vec(&key.trusted_key("This test", vec![id]))?)?;
    plugins::cli_trust_add(config_dir, &key_file)?;
    plugins::cli_install(config_dir, &signed, grants, allow_unsigned, config)
}

/// Trust the dev key, pre-install the thermostat (as `runewatt-server plugin install` would) and start.
async fn start(dir: &tempfile::TempDir) -> Server {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".into()))
        .with_test_writer()
        .try_init();
    plugins::cli_trust_add(dir.path(), &plugins_dir().join("dev-keys/dev.pub.json")).unwrap();
    install_trusted(
        dir.path(),
        &dist("virtual-thermostat.rwp"),
        Grants::All,
        false,
        Some(json!({"name": "Den", "tick_ms": 200, "ambient": 15})),
    )
    .unwrap();
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: PluginOptions {
            indexes: vec![dist("index.json")],
            policy: policy(),
            stats_interval: Duration::from_millis(200),
            ..Default::default()
        },
        ..Default::default()
    })
    .await
    .unwrap()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Client {
    ws: Ws,
    next: u64,
    /// Messages received while waiting for something else.
    backlog: Vec<Value>,
}

impl Client {
    async fn connect(server: &Server) -> Self {
        let token = server.initial_token.clone().unwrap();
        Self::connect_token(server, &token).await
    }

    async fn connect_token(server: &Server, token: &str) -> Self {
        let (mut ws, _) =
            tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
        let mut c = Client {
            ws: {
                ws.next().await;
                ws
            },
            next: 1,
            backlog: vec![],
        };
        c.send(json!({"type": "auth", "access_token": token})).await;
        assert_eq!(c.recv().await["type"], "auth_ok");
        c
    }

    async fn send(&mut self, v: Value) {
        self.ws.send(Message::Text(v.to_string().into())).await.unwrap();
    }

    async fn recv(&mut self) -> Value {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(20), self.ws.next())
                .await
                .expect("ws timeout")
                .unwrap()
                .unwrap();
            if let Message::Text(t) = m {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }

    /// Send a command and return its `result` message (events are kept in the backlog).
    async fn cmd(&mut self, mut v: Value) -> Value {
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

    async fn ok(&mut self, v: Value) -> Value {
        let m = self.cmd(v.clone()).await;
        assert_eq!(m["success"], true, "{v} -> {m}");
        m["result"].clone()
    }

    /// Wait for an event on subscription `sub` matching `pred`.
    async fn event(&mut self, sub: u64, pred: impl Fn(&Value) -> bool) -> Value {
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

    async fn plugin(&mut self, id: &str) -> Value {
        let list = self.ok(json!({"type": "runewatt/plugins/list"})).await;
        list.as_array().unwrap().iter().find(|p| p["plugin_id"] == id).cloned().unwrap_or(Value::Null)
    }

    async fn wait_status(&mut self, id: &str, status: &str) -> Value {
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

    async fn attack(&mut self, name: &str) -> Value {
        self.cmd(json!({"type": "call_service", "domain": "malicious_test", "service": name, "return_response": true}))
            .await
    }
}

fn entity_of(registry: &Value, platform: &str, domain: &str) -> String {
    registry["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["pl"] == platform && e["ei"].as_str().unwrap().starts_with(&format!("{domain}.")))
        .unwrap_or_else(|| panic!("no {domain} entity from {platform}: {registry}"))["ei"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn thermostat_plugin_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut c = Client::connect(&server).await;

    // Registry: plugin entities live under platform = plugin id, in the suggested area.
    let reg = c.ok(json!({"type": "config/entity_registry/list_for_display"})).await;
    let climate = entity_of(&reg, THERMO, "climate");
    let sensor = entity_of(&reg, THERMO, "sensor");
    assert_eq!(climate, "climate.den_thermostat");
    let areas = c.ok(json!({"type": "config/area_registry/list"})).await;
    assert!(areas.as_array().unwrap().iter().any(|a| a["name"] == "Den"), "{areas}");

    // HA clients see them like any other entity.
    let states = c.ok(json!({"type": "get_states"})).await;
    let st = states.as_array().unwrap().iter().find(|s| s["entity_id"] == climate).unwrap().clone();
    assert_eq!(st["state"], "heat");
    assert_eq!(st["attributes"]["friendly_name"], "Den Thermostat");
    assert_eq!(st["attributes"]["supported_features"], 385);

    let ents = c.cmd(json!({"type": "subscribe_entities", "entity_ids": [climate, sensor]})).await;
    let ents_id = ents["id"].as_u64().unwrap();
    let initial = c.event(ents_id, |e| e.get("a").is_some()).await;
    assert!(initial["a"][&climate]["s"] == "heat");

    // Entity service → routed into the wasm plugin → state change comes back out.
    let sub = c.cmd(json!({"type": "subscribe_events", "event_type": "state_changed"})).await;
    let sub_id = sub["id"].as_u64().unwrap();
    let r = c
        .ok(json!({"type": "call_service", "domain": "climate", "service": "set_temperature",
                   "service_data": {"temperature": 23.5}, "target": {"entity_id": climate}}))
        .await;
    let call_ctx = r["context"]["id"].as_str().unwrap().to_string();
    let ev = c
        .event(sub_id, |e| {
            e["data"]["entity_id"] == climate.as_str() && e["data"]["new_state"]["attributes"]["temperature"] == 23.5
        })
        .await;
    // The plugin's write carries the caller's context (HA semantics).
    assert_eq!(ev["context"]["id"], call_ctx.as_str());
    let diff = c.event(ents_id, |e| e["c"][&climate]["+"]["a"]["temperature"] == 23.5).await;
    assert!(diff["c"][&climate].is_object());

    // Plugin validation errors surface as service errors; the plugin keeps running.
    let bad = c
        .cmd(json!({"type": "call_service", "domain": "climate", "service": "set_temperature",
                    "service_data": {"temperature": 99}, "target": {"entity_id": climate}}))
        .await;
    assert_eq!(bad["success"], false);
    assert!(bad["error"]["message"].as_str().unwrap().contains("out of range"), "{bad}");

    // Domain service with response data (let the 200 ms simulation tick a few times first).
    tokio::time::sleep(Duration::from_millis(700)).await;
    let stats = c
        .ok(json!({"type": "call_service", "domain": "virtual_thermostat", "service": "stats", "return_response": true}))
        .await;
    assert_eq!(stats["response"]["target"], 23.5);
    assert!(stats["response"]["ticks"].as_u64().unwrap() >= 1);

    // REST: changed states are those written in the call's context, plugin writes included.
    let base = format!("http://{}", server.local_addr);
    let auth = format!("Bearer {}", server.initial_token.clone().unwrap());
    let http = reqwest::Client::new();
    let changed: Value = http
        .post(format!("{base}/api/services/climate/set_hvac_mode"))
        .header("authorization", &auth)
        .json(&json!({"entity_id": climate, "hvac_mode": "off"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(changed.as_array().unwrap().iter().any(|s| s["entity_id"] == climate && s["state"] == "off"), "{changed}");

    // The activity log attributes the plugin's write to whoever made the call, and how.
    let mut log = Value::Null;
    for _ in 0..50 {
        log = http
            .get(format!("{base}/api/runewatt/activity?entity_id={climate}"))
            .header("authorization", &auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if log.as_array().unwrap().iter().any(|e| e["kind"] == "state_changed" && e["to"] == "off") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let entries = log.as_array().unwrap();
    let off =
        entries.iter().find(|e| e["kind"] == "state_changed" && e["to"] == "off").unwrap_or_else(|| panic!("{log}"));
    assert_eq!((off["from"].as_str(), off["actor"]["via"].as_str()), (Some("heat"), Some("rest")), "{off}");
    let set = entries
        .iter()
        .find(|e| e["kind"] == "service_call" && e["service"] == "set_temperature")
        .unwrap_or_else(|| panic!("{log}"));
    assert_eq!(set["actor"]["via"], "websocket", "{set}");

    // get_services lists the plugin's service with fields derived from its JSON schema.
    let services = c.ok(json!({"type": "get_services"})).await;
    assert_eq!(services["virtual_thermostat"]["set_ambient"]["fields"]["temperature"]["required"], true);
    assert!(services["climate"]["set_temperature"].is_object());

    // Plugin management API.
    let p = c.wait_status(THERMO, "running").await;
    assert_eq!(p["entities"], 2);
    // Honest provenance: signed by a trusted key, but not a keyless-verified build.
    assert_eq!(p["provenance"]["signed"], true);
    assert_eq!(p["provenance"]["tier"], "signed");
    assert_eq!(p["provenance"]["verified"], false);
    assert!(p["publisher"].as_str().unwrap().starts_with("dev"), "publisher is the signing key's name: {p}");
    assert_eq!(
        p["consent"]["entity_domains"],
        json!([{"domain": "climate", "sensitive": false}, {"domain": "sensor", "sensitive": false}])
    );
    assert!(p["resources"]["mem_bytes"].as_u64().unwrap() > 0, "{p}");
    assert!(p["resources"]["mem_limit_bytes"].as_u64().unwrap() >= 16 << 20);
    assert_eq!(p["grants"], json!(["events:subscribe:state_changed", "entities:read:sensor.*"]));
    assert_eq!(
        p["capabilities"][0]["risk"], "low",
        "state_changed is filtered to what it may read (review M5), so low risk"
    );
    assert_eq!(p["capabilities"][0]["id"], "events:subscribe");
    assert_eq!(p["capabilities"][0]["capability"], "events:subscribe:state_changed");

    let s = c.cmd(json!({"type": "runewatt/plugins/subscribe"})).await;
    let s_id = s["id"].as_u64().unwrap();
    let stat = c.event(s_id, |e| e["plugin_id"] == THERMO).await;
    assert_eq!(stat["status"], "running");

    // Recorder: history of the plugin's sensor.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let start_time = chrono::Utc::now() - chrono::Duration::minutes(5);
    let hist = c
        .ok(json!({"type": "history/history_during_period", "start_time": start_time.to_rfc3339(),
                   "entity_ids": [sensor], "minimal_response": true, "no_attributes": true}))
        .await;
    assert!(!hist[&sensor].as_array().unwrap().is_empty(), "{hist}");

    // Disable → entities unavailable; enable → back.
    let p = c.ok(json!({"type": "runewatt/plugins/set_enabled", "plugin_id": THERMO, "enabled": false})).await;
    assert_eq!(p["status"], "disabled");
    let st: Value = http
        .get(format!("{base}/api/states/{climate}"))
        .header("authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["state"], "unavailable");
    c.ok(json!({"type": "runewatt/plugins/set_enabled", "plugin_id": THERMO, "enabled": true})).await;
    c.wait_status(THERMO, "running").await;
    let st: Value = http
        .get(format!("{base}/api/states/{climate}"))
        .header("authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // Storage persisted the mode we set before the restart.
    assert_eq!(st["state"], "off");
    assert_eq!(st["attributes"]["temperature"], 23.5);

    // Translations (docs/localization.md): the store, HA clients and, after a restart, entity
    // names follow the server language.
    c.ok(json!({"type": "runewatt/settings/update", "changes": {"language": "fr"}})).await;
    let p = c.plugin(THERMO).await;
    assert_eq!(p["name"], "Thermostat virtuel");
    assert_eq!(p["languages"], json!(["en", "de", "fr", "ja", "ko", "zh-Hans"]));
    assert_eq!(p["config_schema"]["properties"]["name"]["title"], "Nom de la pièce");
    // A viewer who picked German in the browser sees German, whatever the server's language.
    let list = c.ok(json!({"type": "runewatt/plugins/list", "language": "de-AT"})).await;
    let p = list.as_array().unwrap().iter().find(|p| p["plugin_id"] == THERMO).unwrap();
    assert_eq!(p["name"], "Virtuelles Thermostat");
    assert_eq!(p["config_schema"]["properties"]["name"]["title"], "Raumname");
    let found = c.ok(json!({"type": "runewatt/plugins/search", "query": "thermostat", "language": "de"})).await;
    let entry = found.as_array().unwrap().iter().find(|p| p["id"] == THERMO).unwrap();
    assert_eq!(entry["name"], "Virtuelles Thermostat");
    let t = c
        .ok(json!({"type": "frontend/get_translations", "language": "fr", "category": "entity", "integration": THERMO}))
        .await;
    assert_eq!(t["resources"][format!("component.{THERMO}.entity.sensor.temperature.name")], "Température");
    let t = c
        .ok(json!({"type": "frontend/get_translations", "language": "fr", "category": "services",
                   "integration": "virtual_thermostat"}))
        .await;
    assert_eq!(t["resources"]["component.virtual_thermostat.services.stats.name"], "Statistiques");
    c.ok(json!({"type": "runewatt/plugins/set_enabled", "plugin_id": THERMO, "enabled": false})).await;
    c.ok(json!({"type": "runewatt/plugins/set_enabled", "plugin_id": THERMO, "enabled": true})).await;
    c.wait_status(THERMO, "running").await;
    let st: Value = http
        .get(format!("{base}/api/states/{sensor}"))
        .header("authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["attributes"]["friendly_name"], "Den Température");

    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malicious_plugin_is_contained() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut c = Client::connect(&server).await;

    // Discover and install from the catalog with one grant, like the UI does.
    let found = c.ok(json!({"type": "runewatt/plugins/search", "query": "malicious"})).await;
    let entry = found.as_array().unwrap().first().cloned().unwrap();
    assert_eq!(entry["id"], EVIL);
    assert_eq!(entry["provenance"]["signed"], true);
    assert_eq!(entry["provenance"]["verified"], false);
    assert_eq!(entry["capabilities"][0]["id"], "network:http");
    assert_eq!(entry["capabilities"][0]["scope"], json!(["api.example.com"]));
    let inst = c.ok(json!({"type": "runewatt/plugins/install", "ref": entry["ref"], "grants": ["network:http"]})).await;
    assert_eq!(inst["plugin_id"], EVIL);
    c.wait_status(EVIL, "running").await;

    // Soft attacks: every one refused by the host, reported back as an error value.
    for a in [
        "write_foreign",
        "read_foreign",
        "remove_foreign",
        "call_forbidden",
        "subscribe_forbidden",
        "fire_forbidden",
        "register_foreign_service",
        "http_forbidden",
        "http_insecure",
        "fs_escape",
        "env_leak",
        "self_call",
    ] {
        let r = c.attack(a).await;
        assert_eq!(r["success"], true, "{a}: {r}");
        let outcome = r["result"]["response"]["outcome"].as_str().unwrap().to_string();
        assert!(!outcome.starts_with("ALLOWED"), "{a} was allowed: {outcome}");
    }
    // Foreign entities are untouched.
    let lamp_before = c.ok(json!({"type": "get_states"})).await;
    assert!(lamp_before.as_array().unwrap().iter().any(|s| s["entity_id"] == "light.living_room_lamp"));

    // Hard attacks: each traps, the plugin restarts, the home keeps running.
    for a in ["spin", "alloc_bomb", "stack_overflow"] {
        let t = Instant::now();
        let r = c.attack(a).await;
        assert_eq!(r["success"], false, "{a} should fail: {r}");
        assert!(t.elapsed() < Duration::from_secs(12), "{a} took {:?}", t.elapsed());
        // The server is fine: other integrations still work while the plugin restarts.
        let pong = c.cmd(json!({"type": "ping"})).await;
        assert_eq!(pong["type"], "pong");
        c.ok(json!({"type": "call_service", "domain": "light", "service": "toggle", "target": {"entity_id": "light.living_room_lamp"}}))
            .await;
        let p = c.wait_status(EVIL, "running").await;
        assert!(p["resources"]["restarts"].as_u64().unwrap() >= 1);
    }
    let p = c.plugin(EVIL).await;
    assert_eq!(p["resources"]["restarts"], 3);

    // The neighboring plugin never noticed.
    let t = c.wait_status(THERMO, "running").await;
    assert_eq!(t["resources"]["restarts"], 0);

    // Revoke the grant → network calls now denied at the capability layer.
    c.ok(json!({"type": "runewatt/plugins/set_grants", "plugin_id": EVIL, "grants": []})).await;
    c.wait_status(EVIL, "running").await;
    let r = c.attack("http_allowed").await;
    let outcome = r["result"]["response"]["outcome"].as_str().unwrap();
    assert!(outcome.contains("network:http") || outcome.contains("denied"), "{outcome}");

    // Uninstall removes its services, entities and storage.
    c.ok(json!({"type": "runewatt/plugins/uninstall", "plugin_id": EVIL})).await;
    let services = c.ok(json!({"type": "get_services"})).await;
    assert!(services.get("malicious_test").is_none());
    let reg = c.ok(json!({"type": "config/entity_registry/list"})).await;
    assert!(!reg.as_array().unwrap().iter().any(|e| e["platform"] == EVIL));
    assert!(c.plugin(EVIL).await.is_null());

    server.shutdown().await.unwrap();
}

const CAMERA: &str = "runewatt.rtsp_camera";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn notification_setup_preserves_secrets_and_requires_explicit_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("slack/pkg")).unwrap();
    let file = dir.path().join("slack.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;
    let id = "runewatt.slack";
    c.wait_status(id, "running").await;
    let status = c.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(status["state"], "needs_setup");
    let config = json!({"delivery_method":"webhook","webhook_url":"https://hooks.slack.com/services/T123/B123/private-setup-secret"});
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":config})).await;
    c.wait_status(id, "running").await;
    let action = json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"slack.test_connection"});
    let status = c.ok(action.clone()).await;
    assert_eq!(status["state"], "installed", "a webhook cannot be verified by a read-only request");
    assert!(status["detail"].as_str().unwrap().contains("Send test notification"));
    // A webhook connection check does not contact Slack. Delivery is tested with fake providers.
    assert!(!status.to_string().contains("private-setup-secret"));
    assert_eq!(c.plugin(id).await["grants"], json!(["network:http"]));
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{"delivery_method":"webhook"}})).await;
    c.wait_status(id, "running").await;
    assert_eq!(c.plugin(id).await["config_secrets"]["webhook_url"], true);
    assert_eq!(c.ok(action).await["state"], "installed");
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{"delivery_method":"bot"}})).await;
    c.wait_status(id, "running").await;
    let status = c.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(status["state"], "needs_setup", "changing methods never falls back to the saved webhook");
    c.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":id,"enabled":false})).await;
    assert_eq!(
        c.cmd(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"slack.test_delivery"})).await["success"],
        false
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ntfy_notification_setup_never_grants_network_for_tests() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("ntfy/pkg")).unwrap();
    let file = dir.path().join("ntfy.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::Some(vec![]), true, Some(json!({"topic":"setup-test"}))).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;
    let id = "runewatt.ntfy";
    c.wait_status(id, "running").await;
    // No network grant: neither action can contact a real server or send a message.
    for service in ["ntfy.test_connection", "ntfy.test_delivery"] {
        let status = c.ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":service})).await;
        assert_eq!(status["state"], "unavailable");
        assert!(status["action_error"].is_string());
        assert_eq!(status["runtime"], "running");
        assert_eq!(c.plugin(id).await["grants"], json!([]));
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn matter_shared_setup_checks_server_and_recovers_with_independent_grants() {
    let fixture = matter_server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("matter/pkg")).unwrap();
    let file = dir.path().join("matter.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::Some(vec![]), true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions {
            allow_unsigned: true,
            policy: policy(),
            local_services: runewatt_lan::LocalServices(vec![fixture.service.clone()]),
            ..Default::default()
        },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;
    let id = "runewatt.matter";
    let status = c.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(status["state"], "needs_setup");
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{"host":"matter-fixture","port":5580}}))
        .await;
    c.wait_status(id, "running").await;
    let action =
        json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"matter_server.test_connection"});
    let status = c.ok(action.clone()).await;
    assert_eq!(status["state"], "unavailable");
    assert!(status["action_error"].is_string());
    assert!(fixture.commands.lock().unwrap().is_empty());
    let grant = json!(["lan:tcp:{config.host}:{config.port}"]);
    c.ok(json!({"type":"runewatt/plugins/set_grants","plugin_id":id,"grants":grant})).await;
    c.wait_status(id, "running").await;
    let status = c.ok(action.clone()).await;
    assert_eq!(status["state"], "connected", "{status}");
    assert!(status.get("action_error").is_none());
    *fixture.result.lock().unwrap() = json!({"invalid":"snapshot"});
    let status = c.ok(action.clone()).await;
    assert_eq!(status["state"], "unavailable");
    *fixture.result.lock().unwrap() = json!([]);
    let status = c.ok(action.clone()).await;
    assert_eq!(status["state"], "connected", "{status}");
    *fixture.result.lock().unwrap() = json!({"ping_only":true});
    let began = Instant::now();
    let status = c.ok(action.clone()).await;
    assert_eq!(status["state"], "unavailable", "{status}");
    assert_eq!(status["runtime"], "running", "a missing API reply must not crash the plugin");
    assert!(began.elapsed() < Duration::from_secs(9));
    *fixture.result.lock().unwrap() = json!([]);
    let status = c.ok(action.clone()).await;
    assert_eq!(status["state"], "connected", "{status}");
    assert_eq!(c.plugin(id).await["grants"], grant);
    assert!(fixture.commands.lock().unwrap().iter().all(|s| matches!(s.as_str(), "get_nodes" | "start_listening")));
    c.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":id,"enabled":false})).await;
    assert_eq!(c.cmd(action).await["success"], false);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_shared_setup_tests_internal_broker_and_recovers_without_new_grants() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;
    c.wait_status("runewatt.mqtt", "running").await;
    let action = json!({"type":"runewatt/plugins/setup_action","plugin_id":"runewatt.mqtt","service":"mqtt_client.test_connection"});
    let status = c.ok(action.clone()).await;
    assert_eq!(status["state"], "connected", "{status}");
    assert!(status.get("action_error").is_none(), "{status}");
    let grants = c.plugin("runewatt.mqtt").await["grants"].clone();
    // A denied endpoint must remain recoverable in the same running plugin.
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":"runewatt.mqtt","config":{"broker":"192.168.250.250","password":"private-mqtt-password","username":"user"}})).await;
    c.ok(json!({"type":"runewatt/plugins/set_grants","plugin_id":"runewatt.mqtt","grants":["events:subscribe:runewatt_mqtt_topics"]})).await;
    c.wait_status("runewatt.mqtt", "running").await;
    let status = c.ok(action.clone()).await;
    assert_eq!(status["state"], "unavailable", "{status}");
    assert!(status["action_error"].is_string());
    assert!(!status.to_string().contains("private-mqtt-password"));
    let p = c.plugin("runewatt.mqtt").await;
    assert_eq!(p["grants"], json!(["events:subscribe:runewatt_mqtt_topics"]));
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":"runewatt.mqtt","config":{"broker":"runewatt","username":"user"}})).await;
    assert_eq!(c.plugin("runewatt.mqtt").await["config_secrets"]["password"], true);
    c.ok(json!({"type":"runewatt/plugins/set_grants","plugin_id":"runewatt.mqtt","grants":grants})).await;
    c.wait_status("runewatt.mqtt", "running").await;
    let status = c.ok(action).await;
    assert_eq!(status["state"], "connected", "{status}");
    assert!(status.get("action_error").is_none(), "{status}");
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_setup_reports_missing_config_and_recovery_without_changing_grants() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["hue", "unifi"] {
        let package = runewatt_pkg::Package::pack_dir(plugins_dir().join(name).join("pkg")).unwrap();
        let file = dir.path().join(format!("{name}.rwp"));
        package.write_file(&file).unwrap();
        install_trusted(dir.path(), &file, Grants::Some(vec![]), true, None).unwrap();
    }
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;
    c.wait_status("runewatt.hue", "running").await;
    for id in ["runewatt.hue", "runewatt.unifi"] {
        let status = c.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
        assert_eq!(status["state"], "needs_setup", "{id}: {status}");
        // The list says so too, so the app shows "Needs setup" rather than a crash.
        assert_eq!(c.plugin(id).await["needs_setup"], true, "{id}");
    }
    // The count on the app's navigation: both wait for setup, neither is broken.
    let sub = c.cmd(json!({"type":"runewatt/plugins/attention"})).await["id"].as_u64().unwrap();
    let first = c.event(sub, |_| true).await;
    assert_eq!(first["plugins"], json!({"setup": 2, "broken": 0, "updates": []}), "{first}");
    let config = json!({"host":"192.168.250.250","app_key":"private-setup-key"});
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":"runewatt.hue","config":config})).await;
    c.wait_status("runewatt.hue", "running").await;
    let status = c.ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":"runewatt.hue","service":"hue_bridge.test_connection"})).await;
    assert_eq!(status["state"], "unavailable");
    assert!(status["action_error"].is_string(), "a refused LAN request must not look successful");
    // Set up, if unreachable from here: only UniFi still waits.
    c.event(sub, |e| e["plugins"]["setup"] == 1).await;
    assert!(!status.to_string().contains("private-setup-key"));
    let p = c.plugin("runewatt.hue").await;
    assert_eq!(p["grants"], json!([]));
    assert!(p["config"].get("app_key").is_none());
    assert_eq!(p["config_secrets"]["app_key"], true);
    for service in ["lock.unlock", "unifi_network.test_connection", "hue_bridge.not_declared"] {
        let response =
            c.cmd(json!({"type":"runewatt/plugins/setup_action","plugin_id":"runewatt.hue","service":service})).await;
        assert_eq!(response["success"], false);
    }
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":"runewatt.hue","config":{"host":"192.168.250.251"}}))
        .await;
    c.wait_status("runewatt.hue", "running").await;
    assert_eq!(
        c.plugin("runewatt.hue").await["config_secrets"]["app_key"],
        true,
        "editing an address preserves hidden credentials"
    );
    c.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.hue","enabled":false})).await;
    let response = c
        .cmd(json!({"type":"runewatt/plugins/setup_action","plugin_id":"runewatt.hue","service":"hue_bridge.pair"}))
        .await;
    assert_eq!(response["success"], false);
    let token = c
        .ok(json!({"type":"runewatt/tokens/create","name":"setup-reader","scopes":["plugins:read","plugins:manage"]}))
        .await;
    let mut limited = Client::connect_token(&server, token["token"].as_str().unwrap()).await;
    for op in ["setup_status", "setup_action"] {
        let response = limited
            .cmd(
                json!({"type":format!("runewatt/plugins/{op}"),"plugin_id":"runewatt.hue","service":"hue_bridge.pair"}),
            )
            .await;
        assert_eq!(response["success"], false, "setup requires an admin token");
    }
    server.shutdown().await.unwrap();
}

/// A server with only the RTSP camera plugin, pointed at `host:port`.
async fn start_camera(dir: &tempfile::TempDir, host: &str, port: u16, own_ips_are_lan: bool) -> Server {
    plugins::cli_trust_add(dir.path(), &plugins_dir().join("dev-keys/dev.pub.json")).unwrap();
    install_trusted(
        dir.path(),
        &dist("rtsp-camera.rwp"),
        Grants::All,
        false,
        Some(json!({"host": host, "rtsp_port": port, "path": "/stream", "name": "Porch", "check_seconds": 15})),
    )
    .unwrap();
    let mut policy = policy();
    if own_ips_are_lan {
        // The test camera runs on this machine; let its LAN address count as a device.
        policy.lan_self_ips = Some(vec![]);
    }
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { policy, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

/// The camera plugin's camera entity, once it exists.
async fn camera_entity(server: &Server) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(s) = server.runewatt.states.all().iter().find(|s| s.entity_id.domain() == "camera") {
            return s.entity_id.to_string();
        }
        assert!(Instant::now() < deadline, "the camera plugin never made its camera");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Status messages and frames from the WebSocket stream until `done` says stop.
async fn watch(server: &Server, c: &mut Client, entity: &str, mut done: impl FnMut(&Value, bool) -> bool) {
    let s = c.ok(json!({"type": "runewatt/camera/stream", "entity_id": entity})).await;
    let url = format!("ws://{}{}", server.local_addr, s["stream_path"].as_str().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "the stream never got there");
        match tokio::time::timeout(Duration::from_secs(20), ws.next()).await.unwrap().unwrap().unwrap() {
            Message::Text(t) if done(&serde_json::from_str(&t).unwrap(), false) => return,
            Message::Binary(b) if done(&json!({"key": b[0] & 1 == 1, "annex_b": b[9..13] == [0, 0, 0, 1]}), true) => {
                return;
            }
            _ => {}
        }
    }
}

/// The plugin says where the video is; the core connects only where the plugin's own LAN
/// grants and the LAN rules allow, to the address that passed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn camera_plugin_video_goes_only_where_its_grants_allow() {
    // Loopback is never a LAN device: the plugin's check and the core's connection are refused.
    let cam = support::rtsp_server::start(None).await;
    let dir = tempfile::tempdir().unwrap();
    let server = start_camera(&dir, "127.0.0.1", cam.addr.port(), false).await;
    let mut c = Client::connect(&server).await;
    c.wait_status(CAMERA, "running").await;
    let entity = camera_entity(&server).await;
    assert!(entity.starts_with("camera."), "{entity}");
    let mut why = String::new();
    watch(&server, &mut c, &entity, |m, _| {
        if m["state"] == "retrying" {
            why = m["message"].as_str().unwrap_or("").to_owned();
            return true;
        }
        false
    })
    .await;
    assert!(why.contains("may not connect"), "{why}");
    assert_eq!(cam.plays(), 0, "nothing reached the camera");
    server.shutdown().await.unwrap();

    // On a LAN address it streams. Not with RUNEWATT_LAN_LOOPBACK (as `cargo test` sets locally):
    // listening on a LAN address is what a desktop firewall asks about.
    let Some(ip) = runewatt_lan::sysnet::self_ips()
        .into_iter()
        .find(|ip| matches!(ip, std::net::IpAddr::V4(v) if v.is_private()))
        .filter(|_| !runewatt_lan::live::loopback_only())
    else {
        eprintln!("no private IPv4 address to listen on (or RUNEWATT_LAN_LOOPBACK is on); skipping the streaming half");
        return;
    };
    let cam = support::rtsp_server::start_at(ip, None).await;
    let dir = tempfile::tempdir().unwrap();
    let server = start_camera(&dir, &ip.to_string(), cam.addr.port(), true).await;
    let mut c = Client::connect(&server).await;
    c.wait_status(CAMERA, "running").await;
    let entity = camera_entity(&server).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server.runewatt.states.get_str(&entity).map(|s| s.state.clone()).as_deref() != Some("idle") {
        assert!(Instant::now() < deadline, "the plugin's check never reached the camera");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut params = Value::Null;
    watch(&server, &mut c, &entity, |m, frame| {
        if m["type"] == "params" {
            params = m.clone();
        }
        frame && m["key"] == true && m["annex_b"] == true
    })
    .await;
    assert_eq!(params["codec"].as_str().unwrap_or("").to_ascii_lowercase(), "avc1.42c01e", "{params}");
    assert_eq!(cam.plays(), 1);
    server.shutdown().await.unwrap();
}

/// A device on the built-in broker: MQTT 3.1.1 over TCP, a packet at a time.
struct MqttDevice {
    s: tokio::net::TcpStream,
    incoming_qos2: std::collections::BTreeMap<u16, (String, String, u8)>,
}

fn mqtt_str(s: &str) -> Vec<u8> {
    let mut v = (s.len() as u16).to_be_bytes().to_vec();
    v.extend(s.as_bytes());
    v
}

fn mqtt_packet(header: u8, body: Vec<u8>) -> Vec<u8> {
    let mut out = vec![header];
    let mut n = body.len();
    loop {
        let b = (n % 128) as u8;
        n /= 128;
        out.push(if n > 0 { b | 0x80 } else { b });
        if n == 0 {
            break;
        }
    }
    out.extend(body);
    out
}

impl MqttDevice {
    /// Connect and return the CONNACK code.
    async fn connect(addr: std::net::SocketAddr, user: &str, pass: &str) -> (Self, u8) {
        use tokio::io::AsyncWriteExt;
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut body = mqtt_str("MQTT");
        body.extend([4, 0xC2, 0, 30]);
        body.extend(mqtt_str("test-device"));
        body.extend(mqtt_str(user));
        body.extend(mqtt_str(pass));
        s.write_all(&mqtt_packet(0x10, body)).await.unwrap();
        let mut d = MqttDevice { s, incoming_qos2: Default::default() };
        let (h, ack) = d.packet().await;
        assert_eq!(h >> 4, 2, "CONNACK");
        (d, ack[1])
    }

    async fn packet(&mut self) -> (u8, Vec<u8>) {
        use tokio::io::AsyncReadExt;
        let read = async {
            let h = self.s.read_u8().await.unwrap();
            let (mut len, mut shift) = (0usize, 0);
            loop {
                let b = self.s.read_u8().await.unwrap();
                len |= ((b & 0x7f) as usize) << shift;
                shift += 7;
                if b & 0x80 == 0 {
                    break;
                }
            }
            let mut body = vec![0; len];
            self.s.read_exact(&mut body).await.unwrap();
            (h, body)
        };
        tokio::time::timeout(Duration::from_secs(20), read).await.expect("MQTT packet timeout")
    }

    async fn publish(&mut self, topic: &str, payload: &str, retain: bool) {
        use tokio::io::AsyncWriteExt;
        let mut body = mqtt_str(topic);
        body.extend(payload.as_bytes());
        self.s.write_all(&mqtt_packet(0x30 | u8::from(retain), body)).await.unwrap();
    }

    async fn publish_bytes(&mut self, topic: &str, payload: &[u8], retain: bool) {
        use tokio::io::AsyncWriteExt;
        let mut body = mqtt_str(topic);
        body.extend(payload);
        self.s.write_all(&mqtt_packet(0x30 | u8::from(retain), body)).await.unwrap();
    }

    async fn publish_qos(&mut self, topic: &str, payload: &str, qos: u8) {
        use tokio::io::AsyncWriteExt;
        if qos == 0 {
            self.publish(topic, payload, false).await;
            return;
        }
        let mut body = mqtt_str(topic);
        body.extend(7u16.to_be_bytes());
        body.extend(payload.as_bytes());
        self.s.write_all(&mqtt_packet(0x30 | (qos << 1), body)).await.unwrap();
        assert_eq!(self.packet().await, (if qos == 1 { 0x40 } else { 0x50 }, vec![0, 7]));
        if qos == 2 {
            self.s.write_all(&[0x62, 2, 0, 7]).await.unwrap();
            assert_eq!(self.packet().await, (0x70, vec![0, 7]));
        }
    }

    async fn subscribe(&mut self, filter: &str) {
        self.subscribe_qos(filter, 0).await;
    }

    async fn subscribe_qos(&mut self, filter: &str, qos: u8) {
        use tokio::io::AsyncWriteExt;
        let mut body = 1u16.to_be_bytes().to_vec();
        body.extend(mqtt_str(filter));
        body.push(qos);
        self.s.write_all(&mqtt_packet(0x82, body)).await.unwrap();
        assert_eq!(self.packet().await, (0x90, vec![0, 1, qos]));
    }

    /// The next message published to the device, including its full acknowledgment.
    async fn message_qos(&mut self) -> (String, String, u8) {
        use tokio::io::AsyncWriteExt;
        loop {
            let (h, body) = self.packet().await;
            if h == 0x62 {
                assert_eq!(body.len(), 2, "PUBREL length");
                let id = u16::from_be_bytes([body[0], body[1]]);
                let message = self.incoming_qos2.remove(&id).expect("PUBREL for a pending publication");
                self.s.write_all(&mqtt_packet(0x70, body)).await.unwrap();
                return message;
            }
            assert_eq!(h >> 4, 3, "PUBLISH");
            let n = u16::from_be_bytes([body[0], body[1]]) as usize;
            let topic = String::from_utf8(body[2..2 + n].to_vec()).unwrap();
            let qos = (h >> 1) & 3;
            let offset = 2 + n + if qos == 0 { 0 } else { 2 };
            let message = (topic, String::from_utf8(body[offset..].to_vec()).unwrap(), qos);
            if qos == 0 {
                return message;
            }
            let id = body[2 + n..4 + n].to_vec();
            self.s.write_all(&mqtt_packet(if qos == 1 { 0x40 } else { 0x50 }, id.clone())).await.unwrap();
            if qos == 1 {
                return message;
            }
            assert_eq!(qos, 2);
            // Several PUBLISH packets may precede the first PUBREL. Acknowledge each
            // independently and deliver only once its handshake reaches PUBREL.
            assert!(self.incoming_qos2.len() < 64);
            self.incoming_qos2.insert(u16::from_be_bytes([id[0], id[1]]), message);
        }
    }

    async fn message(&mut self) -> (String, String) {
        let (topic, payload, _) = self.message_qos().await;
        (topic, payload)
    }
}

/// Runewatt's own broker: the MQTT plugin starts on it with no settings at all (it reaches
/// it as `runewatt`, in memory), and a device that signs in over TCP with the password made
/// up on first start shows up as an entity and takes commands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mqtt_plugin_on_the_built_in_broker() {
    const MQTT: &str = "runewatt.mqtt";
    let dir = tempfile::tempdir().unwrap();
    plugins::cli_trust_add(dir.path(), &plugins_dir().join("dev-keys/dev.pub.json")).unwrap();
    install_trusted(dir.path(), &dist("mqtt.rwp"), Grants::All, false, Some(json!({}))).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let addr = server.mqtt_addr.expect("the broker listens");
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    assert!(password.len() >= 16);
    let mut c = Client::connect(&server).await;
    c.wait_status(MQTT, "running").await;

    let (_, code) = MqttDevice::connect(addr, "runewatt", "wrong").await;
    assert_eq!(code, 4, "a wrong password is refused");
    let (mut dev, code) = MqttDevice::connect(addr, "runewatt", &password).await;
    assert_eq!(code, 0);
    dev.subscribe("lamp/set").await;
    dev.publish(
        "homeassistant/switch/test_lamp/config",
        &json!({"name": "Test Lamp", "uniq_id": "test-lamp", "stat_t": "lamp/state", "cmd_t": "lamp/set"}).to_string(),
        true,
    )
    .await;
    // The plugin subscribes to the lamp's state when it sees the config; retained, it arrives then.
    dev.publish("lamp/state", "ON", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let lamp = loop {
        let found = server.runewatt.states.all().into_iter().find(|s| s.entity_id.domain() == "switch");
        if let Some(s) = found.filter(|s| s.state == "on") {
            break s.entity_id.to_string();
        }
        assert!(Instant::now() < deadline, "the device's switch never showed up as on");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    c.ok(json!({"type": "call_service", "domain": "switch", "service": "turn_off", "target": {"entity_id": lamp}}))
        .await;
    assert_eq!(dev.message().await, ("lamp/set".to_string(), "OFF".to_string()));
    // Saving a native trigger subscribes the real Wasm plugin without manual topic settings.
    let saved: Value = reqwest::Client::new()
        .put(format!("http://{}/api/runewatt/automations/mqtt_button", server.local_addr))
        .bearer_auth(server.initial_token.as_ref().unwrap())
        .json(&json!({"alias":"MQTT button", "triggers":[{"platform":"mqtt", "topic":"button/+", "payload":"press", "value_template":"{{ value_json.action }}"}],
            "actions":[{"action":"switch.turn_on", "target":{"entity_id":lamp}}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(saved["live"], true, "{saved}");
    assert_eq!(saved["enabled"], true, "{saved}");
    let mut messages = server.runewatt.bus.subscribe(Some("mqtt_client_message"));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        dev.publish("button/kitchen", r#"{"action":"press"}"#, false).await;
        if tokio::time::timeout(Duration::from_millis(300), messages.recv()).await.is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "the native trigger never subscribed to its topic");
    }
    assert_eq!(dev.message().await, ("lamp/set".to_string(), "ON".to_string()));
    server.shutdown().await.unwrap();
}

/// Restore a validated cached forecast through the real host, then read it over the
/// browser API. Protocol decoding is exercised by the Wasm harness; this uses no internet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn weather_setup_restores_forecasts_in_home_units_and_preserves_permission_choices() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("open-meteo/pkg")).unwrap();
    let file = dir.path().join("open-meteo.rwp");
    package.write_file(&file).unwrap();
    let id = "runewatt.open-meteo";
    let cfg = json!({"latitude":40.7128,"longitude":-74.006,"name":"Home weather","wind_unit":"km/h","precipitation_unit":"mm","api_key":"private-weather-key"});
    install_trusted(dir.path(), &file, Grants::Some(vec![]), true, Some(cfg.clone())).unwrap();
    let now = chrono::Utc::now();
    let ms = now.timestamp_millis() as u64;
    // Guest serde_json uses sorted maps; the server enables preserve_order.
    let canonical: std::collections::BTreeMap<_, _> = cfg.as_object().unwrap().iter().collect();
    let key = format!("{:x}", Sha256::digest(serde_json::to_vec(&canonical).unwrap()));
    let cache = json!({"key":key,"next_attempt":ms+3_600_000,"failures":0,"error":null,"data":{
        "condition":"sunny","current_at":ms,"received_at":ms,"attributes":{
            "temperature":10,"temperature_unit":"°C","wind_speed_unit":"km/h","precipitation_unit":"mm","stale":false,
            "forecast":[{"datetime":now.format("%Y-%m-%d").to_string(),"temperature":15,"templow":5}],
            "forecast_hourly":[{"datetime":now.to_rfc3339(),"temperature":12}]
        }
    }});
    plugins::storage::PluginStorage::new(dir.path().join("plugins/data"))
        .set(id, "forecast-v1", serde_json::to_vec(&cache).unwrap())
        .await
        .unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;
    c.wait_status(id, "running").await;
    server.runewatt.config.write().unit_system = "us_customary".into();
    c.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":id,"enabled":false})).await;
    c.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":id,"enabled":true})).await;
    c.wait_status(id, "running").await;
    let setup = c.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(setup["state"], "connected", "{setup}");
    assert!(!setup.to_string().contains("private-weather-key"));
    assert_eq!(c.plugin(id).await["config_secrets"]["api_key"], true);
    let states = c.ok(json!({"type":"get_states"})).await;
    let weather =
        states.as_array().unwrap().iter().find(|s| s["entity_id"].as_str().unwrap().starts_with("weather.")).unwrap();
    assert_eq!(weather["attributes"]["temperature_unit"], "°F");
    assert_eq!(weather["attributes"]["temperature"], 50.0);
    let entity_id = weather["entity_id"].as_str().unwrap().to_owned();
    for (kind, expected) in [("daily", 59.0), ("hourly", 54.0)] {
        let sub = c.next;
        c.ok(json!({"type":"weather/subscribe_forecast","entity_id":entity_id,"forecast_type":kind})).await;
        let event = c.event(sub, |_| true).await;
        assert!((event["forecast"][0]["temperature"].as_f64().unwrap() - expected).abs() < 0.001, "{event}");
    }
    // Changing the location invalidates the cache. Testing cannot grant the internet permission.
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{"latitude":51.5,"longitude":-0.12}}))
        .await;
    c.wait_status(id, "running").await;
    let failed = c
        .ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"open_meteo.test_connection"}))
        .await;
    assert_eq!(failed["state"], "unavailable", "{failed}");
    assert!(failed["action_error"].as_str().unwrap().contains("Allow internet access"));
    assert_eq!(c.plugin(id).await["grants"], json!([]));
    assert_eq!(c.plugin(id).await["config_secrets"]["api_key"], true);
    server.shutdown().await.unwrap();
}

/// Real setup, secret preservation and unavailable calendar reads without external accounts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn calendar_account_setup_preserves_secrets_permissions_and_unavailable_calendar_inventory() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("calendars/pkg")).unwrap();
    let file = dir.path().join("calendars.rwp");
    package.write_file(&file).unwrap();
    let id = "runewatt.calendars";
    install_trusted(dir.path(), &file, Grants::Some(vec![]), true, Some(json!({"calendars":[]}))).unwrap();
    let scope = format!("{:x}", Sha256::digest(br#"["https://cal.example/account/","alice"]"#));
    let saved = json!({"entity_ids":[],"accounts":[
        {"scope":scope,"calendars":[{"url":"https://cal.example/home/work/","name":"Work"}]}
    ]});
    plugins::storage::PluginStorage::new(dir.path().join("plugins/data"))
        .set(id, "calendars-v1", serde_json::to_vec(&saved).unwrap())
        .await
        .unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;
    c.wait_status(id, "running").await;
    assert_eq!(c.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await["state"], "needs_setup");
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{
        "calendars":[{"name":"Work","address":"https://cal.example/account/","username":"alice","password":"private-calendar-key"}]
    }}))
    .await;
    c.wait_status(id, "running").await;
    let states = c.ok(json!({"type":"get_states"})).await;
    let calendar =
        states.as_array().unwrap().iter().find(|s| s["entity_id"].as_str().unwrap().starts_with("calendar.")).unwrap();
    assert_eq!(calendar["state"], "unavailable");
    let entity = calendar["entity_id"].as_str().unwrap();
    let client = reqwest::Client::new();
    let url = format!(
        "http://{}/api/calendars/{entity}?start=2026-03-01T00:00:00Z&end=2026-03-02T00:00:00Z",
        server.local_addr
    );
    let response = client.get(&url).bearer_auth(server.initial_token.as_ref().unwrap()).send().await.unwrap();
    assert_eq!(response.status(), 503);
    assert!(!response.text().await.unwrap().contains("private-calendar-key"));
    // Re-saving an entry without its secrets keeps the stored ones: entries are matched by name.
    for local in [false, true] {
        c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{
            "calendars":[{"name":"Work","username":"alice"}],"local":local
        }}))
        .await;
        c.wait_status(id, "running").await;
        let setup = c
            .ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"calendars.test_connection"}))
            .await;
        assert_eq!(setup["state"], "unavailable", "{setup}");
        assert!(setup["action_error"].as_str().unwrap().contains("permission"), "{setup}");
        assert!(!setup.to_string().contains("private-calendar-key"));
        let plugin = c.plugin(id).await;
        assert_eq!(plugin["grants"], json!([]));
        assert_eq!(plugin["config_secrets"]["calendars"], json!([{"address":true,"password":true}]));
        assert!(!plugin["config"].to_string().contains("cal.example"), "{}", plugin["config"]);
    }
    server.shutdown().await.unwrap();
}

/// Real setup, secret preservation and unavailable task reads without external accounts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn caldav_tasks_setup_preserves_secrets_permissions_and_inventory() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("caldav-todo/pkg")).unwrap();
    let file = dir.path().join("caldav-todo.rwp");
    package.write_file(&file).unwrap();
    let id = "runewatt.caldav-todo";
    install_trusted(dir.path(), &file, Grants::Some(vec![]), true, Some(json!({}))).unwrap();
    let scope = format!("{:x}", Sha256::digest(br#"["https://cal.example/account/","alice"]"#));
    let saved = json!({"scope":scope,"lists":[{"url":"https://cal.example/home/work/","name":"Work"}],"entity_ids":[]});
    plugins::storage::PluginStorage::new(dir.path().join("plugins/data"))
        .set(id, "lists-v1", serde_json::to_vec(&saved).unwrap())
        .await
        .unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;
    c.wait_status(id, "running").await;
    assert_eq!(c.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await["state"], "needs_setup");
    c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{
        "server":"https://cal.example/account/","username":"alice","password":"private-calendar-key"
    }}))
    .await;
    c.wait_status(id, "running").await;
    let states = c.ok(json!({"type":"get_states"})).await;
    let calendar =
        states.as_array().unwrap().iter().find(|s| s["entity_id"].as_str().unwrap().starts_with("todo.")).unwrap();
    assert_eq!(calendar["state"], "unavailable");
    let entity = calendar["entity_id"].as_str().unwrap();
    let response = c.cmd(json!({"type":"todo/item/list","entity_id":entity})).await;
    assert_eq!(response["error"]["code"], "unavailable");
    assert!(!response.to_string().contains("private-calendar-key"));
    for local in [false, true] {
        c.ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{
            "server":"https://cal.example/account/","username":"alice","local":local
        }}))
        .await;
        c.wait_status(id, "running").await;
        let setup = c
            .ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"caldav_todo.test_connection"}))
            .await;
        assert_eq!(setup["state"], "unavailable", "{setup}");
        assert!(setup["action_error"].as_str().unwrap().contains("permission"), "{setup}");
        assert!(!setup.to_string().contains("private-calendar-key"));
        let plugin = c.plugin(id).await;
        assert_eq!(plugin["grants"], json!([]));
        assert_eq!(plugin["config_secrets"]["password"], true);
    }
    server.shutdown().await.unwrap();
}

/// The example thermostat repacked under a community id, unsigned, as a release would carry it.
fn community_thermo() -> Vec<u8> {
    let pkg = runewatt_pkg::Package::read_file(dist("virtual-thermostat.rwp")).unwrap();
    let mut manifest = pkg.manifest().clone();
    manifest.id = COMMUNITY_THERMO.into();
    runewatt_pkg::Package::build(manifest, pkg.files().clone()).unwrap().to_bytes().unwrap()
}

/// A stand-in for GitHub: the release API and its download, on loopback.
async fn fake_github(rwp: Vec<u8>) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let release = json!({
        "tag_name": "v0.1.0",
        "draft": false,
        "assets": [
            {"name": "thermo.rwp", "browser_download_url": format!("{base}/alice/thermo/releases/download/v0.1.0/thermo.rwp")},
            {"name": "entry.json", "browser_download_url": format!("{base}/alice/thermo/releases/download/v0.1.0/entry.json")},
        ],
    })
    .to_string()
    .into_bytes();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { break };
            let (release, rwp) = (release.clone(), rwp.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                let (status, body) = match path.as_str() {
                    "/repos/alice/thermo/releases/latest" => ("200 OK", release),
                    "/repos/alice/thermo" => {
                        ("200 OK", br#"{"fork":true,"parent":{"full_name":"bob/thermo"},"archived":true}"#.to_vec())
                    }
                    "/alice/thermo/releases/download/v0.1.0/thermo.rwp" => ("200 OK", rwp),
                    _ => ("404 Not Found", b"{}".to_vec()),
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(&body).await;
            });
        }
    });
    base
}

/// Install from GitHub: no trusted key and no dev mode, just the repository an admin typed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn installs_a_plugin_from_a_github_release() {
    let dir = tempfile::tempdir().unwrap();
    let api = fake_github(community_thermo()).await;
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        plugins: PluginOptions {
            policy: policy(),
            github_api: api,
            net: runewatt_pkg::net::NetConfig {
                allow_insecure_loopback: true,
                use_env_proxy: false,
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;

    let nope = c.cmd(json!({"type": "runewatt/plugins/from_github", "source": "alice/nothing"})).await;
    assert_eq!(nope["success"], false);
    assert!(nope["error"]["message"].as_str().unwrap().contains("has no releases"), "{nope}");

    let p = c.ok(json!({"type": "runewatt/plugins/from_github", "source": "https://github.com/alice/thermo"})).await;
    assert_eq!(p["id"], COMMUNITY_THERMO);
    assert_eq!(p["ref"], "github:alice/thermo@0.1.0");
    assert_eq!(p["github"]["tag"], "v0.1.0");
    // No build attestation in this package: shown as unverified, with where it came from.
    assert_eq!(p["provenance"]["tier"], "sideloaded");
    assert_eq!(p["provenance"]["github_repo"], "github.com/alice/thermo");
    // What the repository says of itself, shown before consent.
    assert_eq!(p["source"], json!({"repo": "alice/thermo", "fork_of": "bob/thermo", "archived": true}));
    assert!(p.get("same_id_as").is_none(), "{p}");

    let plan = c.ok(json!({"type": "runewatt/plugins/plan", "ref": p["ref"]})).await;
    assert_eq!(plan["kind"]["kind"], "fresh");
    let grants: Vec<Value> = p["capabilities"].as_array().unwrap().iter().map(|c| c["capability"].clone()).collect();
    let inst = c
        .ok(json!({"type": "runewatt/plugins/install", "ref": p["ref"], "grants": grants,
                   "expected_sha256": p["provenance"]["digest"]}))
        .await;
    assert_eq!(inst["plugin_id"], COMMUNITY_THERMO);
    assert_eq!(inst["github"]["repo"], "alice/thermo");
    assert_eq!(inst["provenance"]["github_repo"], "github.com/alice/thermo");
    c.wait_status(COMMUNITY_THERMO, "running").await;

    let recs: Value = serde_json::from_slice(&std::fs::read(dir.path().join("plugins/github.json")).unwrap()).unwrap();
    assert_eq!(recs[COMMUNITY_THERMO]["repo"], "alice/thermo");
    assert_eq!(std::fs::read_dir(dir.path().join("plugins/downloads")).unwrap().count(), 0, "download kept");

    // The looked-up release is used up by the install.
    let again = c.cmd(json!({"type": "runewatt/plugins/plan", "ref": p["ref"]})).await;
    assert_eq!(again["success"], false);

    // Its latest release is the one installed: nothing to update.
    let up = c.ok(json!({"type": "runewatt/plugins/github_updates"})).await;
    assert_eq!(up, json!({}));
    // As if an older release were installed: the latest is newer (from what GitHub said before).
    let mut recs = recs;
    recs[COMMUNITY_THERMO]["tag"] = json!("v0.0.9");
    std::fs::write(dir.path().join("plugins/github.json"), serde_json::to_vec(&recs).unwrap()).unwrap();
    let up = c.ok(json!({"type": "runewatt/plugins/github_updates"})).await;
    assert_eq!(up[COMMUNITY_THERMO], json!({"repo": "alice/thermo", "installed": "v0.0.9", "latest": "v0.1.0"}));

    c.ok(json!({"type": "runewatt/plugins/uninstall", "plugin_id": COMMUNITY_THERMO})).await;
    let recs: Value = serde_json::from_slice(&std::fs::read(dir.path().join("plugins/github.json")).unwrap()).unwrap();
    assert!(recs.get(COMMUNITY_THERMO).is_none());
    server.shutdown().await.unwrap();
}

/// A private repository on a stand-in GitHub: its release is only visible with the token, the
/// package comes from the API's asset address, and that redirects to a "CDN" on another host
/// that refuses any request still carrying the token.
async fn fake_private_github(rwp: Vec<u8>) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const TOKEN: &str = "authorization: bearer github_pat_good_0123456789abcdef";
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let release = json!({
        "tag_name": "v0.1.0",
        "draft": false,
        "assets": [{
            "name": "thermo.rwp",
            "browser_download_url": format!("{base}/alice/secret/releases/download/v0.1.0/thermo.rwp"),
            "url": format!("{base}/repos/alice/secret/releases/assets/7"),
        }],
    })
    .to_string()
    .into_bytes();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { break };
            let (release, rwp) = (release.clone(), rwp.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                let authed = req.contains(TOKEN);
                let mut extra = String::new();
                let (status, body) = match path.as_str() {
                    "/user" if authed => ("200 OK", br#"{"login":"alice"}"#.to_vec()),
                    "/user" => ("401 Unauthorized", b"{}".to_vec()),
                    "/repos/alice/secret/releases/latest" if authed => ("200 OK", release),
                    "/repos/alice/secret/releases/assets/7"
                        if authed && req.contains("accept: application/octet-stream") =>
                    {
                        extra = format!("Location: http://localhost:{port}/cdn/thermo.rwp?sig=1\r\n");
                        ("302 Found", vec![])
                    }
                    "/cdn/thermo.rwp?sig=1" if !req.contains("authorization:") => ("200 OK", rwp),
                    "/cdn/thermo.rwp?sig=1" => ("400 Bad Request", b"token sent to the CDN".to_vec()),
                    _ => ("404 Not Found", b"{}".to_vec()),
                };
                let head =
                    format!("HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(&body).await;
            });
        }
    });
    base
}

/// Private repositories: a token an admin pastes, checked with GitHub, never shown back, kept
/// out of backups, and sent to GitHub's API but not on to where downloads redirect.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn installs_a_plugin_from_a_private_github_repository() {
    let dir = tempfile::tempdir().unwrap();
    let api = fake_private_github(community_thermo()).await;
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        plugins: PluginOptions {
            policy: policy(),
            github_api: api,
            net: runewatt_pkg::net::NetConfig {
                allow_insecure_loopback: true,
                use_env_proxy: false,
                https_redirect_hosts: vec!["localhost".into()],
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;

    let acct = c.ok(json!({"type": "runewatt/plugins/github_account"})).await;
    assert_eq!(acct["signed_in"], false);
    let hidden = c.cmd(json!({"type": "runewatt/plugins/from_github", "source": "alice/secret"})).await;
    assert_eq!(hidden["success"], false);
    assert!(hidden["error"]["message"].as_str().unwrap().contains("sign in to GitHub"), "{hidden}");

    let bad =
        c.cmd(json!({"type": "runewatt/plugins/github_set_token", "token": "github_pat_bad_0123456789abcdef"})).await;
    assert_eq!(bad["success"], false);
    assert_eq!(bad["error"]["code"], "github_auth", "{bad}");
    assert!(!dir.path().join("plugins/github-auth.json").exists());

    let acct =
        c.ok(json!({"type": "runewatt/plugins/github_set_token", "token": " github_pat_good_0123456789abcdef "})).await;
    assert_eq!(acct["signed_in"], true);
    assert_eq!(acct["login"], "alice");
    assert!(!acct.to_string().contains("github_pat"), "{acct}");

    let p = c.ok(json!({"type": "runewatt/plugins/from_github", "source": "alice/secret"})).await;
    assert_eq!(p["id"], COMMUNITY_THERMO);
    assert_eq!(p["provenance"]["tier"], "sideloaded");
    let grants: Vec<Value> = p["capabilities"].as_array().unwrap().iter().map(|c| c["capability"].clone()).collect();
    c.ok(json!({"type": "runewatt/plugins/install", "ref": p["ref"], "grants": grants})).await;
    c.wait_status(COMMUNITY_THERMO, "running").await;

    // Signing out forgets the token; the installed plugin keeps running.
    let acct = c.ok(json!({"type": "runewatt/plugins/github_sign_out"})).await;
    assert_eq!(acct["signed_in"], false);
    assert!(!dir.path().join("plugins/github-auth.json").exists());
    c.wait_status(COMMUNITY_THERMO, "running").await;
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_qos_commands_work_with_the_built_in_broker() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("level/+/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    for qos in [0, 1, 2] {
        let uid = format!("level-{qos}");
        let topic = format!("level/{qos}/set");
        device
            .publish(
                &format!("homeassistant/number/level{qos}/config"),
                &json!({"unique_id":uid,"name":format!("Level {qos}"),"command_topic":topic,
                "state_topic":format!("level/{qos}/state"),"optimistic":true,"qos":qos})
                .to_string(),
                true,
            )
            .await;
        let deadline = Instant::now() + Duration::from_secs(15);
        let id = loop {
            if let Some(e) = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == uid)
            {
                break e.entity_id;
            }
            assert!(Instant::now() < deadline, "QoS {qos} discovery did not create an entity");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        client
            .ok(json!({"type":"call_service","domain":"number","service":"set_value",
            "target":{"entity_id":id.to_string()},"service_data":{"value":7}}))
            .await;
        assert_eq!(device.message_qos().await, (topic, "7".into(), qos));
        assert_eq!(server.runewatt.states.get(&id).unwrap().state, "7");
    }
    // The real API, automation engine and Wasm plugin carry QoS 2 through to the
    // broker. Lower publisher levels still match and report their received QoS.
    let mut topics = server.runewatt.bus.subscribe(Some("runewatt_mqtt_topics"));
    let mut fired = server.runewatt.bus.subscribe(Some("native_qos_test"));
    let saved: Value = reqwest::Client::new()
        .put(format!("http://{}/api/runewatt/automations/native_qos", server.local_addr))
        .bearer_auth(server.initial_token.as_ref().unwrap())
        .json(&json!({"alias":"Native QoS", "triggers":[{"platform":"mqtt", "topic":"native/button", "qos":2}],
            "actions":[{"event":"native_qos_test", "event_data":{"qos":"{{ trigger.qos }}", "payload":"{{ trigger.payload }}"}}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(saved["live"], true, "{saved}");
    assert_eq!(saved["enabled"], true, "{saved}");
    let snapshot = tokio::time::timeout(Duration::from_secs(5), topics.recv()).await.unwrap().unwrap();
    assert_eq!(snapshot.data["subscriptions"], json!({"native/button":2}));
    for qos in 0..=2 {
        let payload = format!("press-{qos}");
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            device.publish_qos("native/button", &payload, qos).await;
            if let Ok(Some(event)) = tokio::time::timeout(Duration::from_millis(500), fired.recv()).await
                && event.data["payload"] == payload
            {
                assert_eq!(event.data["qos"], qos);
                break;
            }
            assert!(Instant::now() < deadline, "the native QoS {qos} trigger did not execute");
        }
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_lights_fans_and_covers_work_through_the_production_host() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("color/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/light/color/config", &json!({"unique_id":"color", "name":"Color light",
        "schema":"json", "command_topic":"color/set", "state_topic":"color/state", "qos":2,
        "supported_color_modes":["rgbww","color_temp"], "brightness":true, "effect":true, "effect_list":["steady","pulse"]}).to_string(), true).await;
    device
        .publish(
            "color/state",
            r#"{"state":"ON","color_mode":"rgbww","color":{"r":255,"g":40,"b":0,"c":30,"w":20},"brightness":100}"#,
            true,
        )
        .await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "color")
            && server
                .runewatt
                .states
                .get(&e.entity_id)
                .is_some_and(|s| s.attributes.get("rgbww_color") == Some(&json!([255, 40, 0, 30, 20])))
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "color discovery/report did not reach the host");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    client
        .ok(json!({"type":"call_service","domain":"light","service":"turn_on", "target":{"entity_id":id.to_string()},
        "service_data":{"rgbww_color":[0,255,40,10,20],"brightness_pct":50,"effect":"pulse","transition":1}}))
        .await;
    let (topic, payload, qos) = device.message_qos().await;
    assert_eq!((topic.as_str(), qos), ("color/set", 2));
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        json!({"state":"ON","color":{"r":0,"g":255,"b":40,"c":10,"w":20},"brightness":128,"effect":"pulse","transition":1.0})
    );
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["brightness"], 100);
    device.publish("color/state", r#"{"brightness":128}"#, false).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let state = server.runewatt.states.get(&id).unwrap();
        if state.attributes["brightness"] == 128 {
            assert_eq!(state.state, "on");
            assert_eq!(state.attributes["rgbww_color"], json!([255, 40, 0, 30, 20]));
            break;
        }
        assert!(Instant::now() < deadline, "partial brightness report was not applied");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    device.subscribe_qos("fan/+/set", 2).await;
    device
        .publish(
            "homeassistant/device/fan/config",
            &json!({"dev":{"ids":["fan"]},"o":{"name":"fixture"},"qos":2,"cmps":{
                "fan":{"p":"fan","uniq_id":"fan","cmd_t":"fan/power/set","stat_t":"fan/power/state",
                "pct_cmd_t":"fan/speed/set","pct_stat_t":"fan/speed/state","spd_rng_min":3,"spd_rng_max":5,
                "dir_cmd_t":"fan/direction/set","dir_stat_t":"fan/direction/state",
                "osc_cmd_t":"fan/oscillation/set","osc_stat_t":"fan/oscillation/state",
                "pr_mode_cmd_t":"fan/preset/set","pr_mode_stat_t":"fan/preset/state","pr_modes":["quiet","breeze"]}
            }})
            .to_string(),
            true,
        )
        .await;
    device.publish("fan/power/state", "OFF", true).await;
    device.publish("fan/direction/state", "reverse", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let fan = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "fan")
            && server
                .runewatt
                .states
                .get(&e.entity_id)
                .is_some_and(|s| s.state == "off" && s.attributes.get("direction") == Some(&json!("reverse")))
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "fan envelope/report did not reach the host");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(server.runewatt.states.get(&fan).unwrap().attributes["supported_features"], 63);
    let services = client.ok(json!({"type":"get_services"})).await;
    assert_eq!(
        services["fan"]["set_direction"]["fields"]["direction"]["selector"]["select"]["options"],
        json!(["forward", "reverse"])
    );
    assert_eq!(services["fan"]["set_percentage"]["fields"]["percentage"]["required"], true);
    for (service, data, topic, payload) in [
        ("set_direction", json!({"direction":"forward"}), "fan/direction/set", "forward"),
        ("oscillate", json!({"oscillating":true}), "fan/oscillation/set", "oscillate_on"),
        ("set_preset_mode", json!({"preset_mode":"quiet"}), "fan/preset/set", "quiet"),
    ] {
        client.ok(json!({"type":"call_service","domain":"fan","service":service,"target":{"entity_id":fan.to_string()},"service_data":data})).await;
        assert_eq!(device.message_qos().await, (topic.into(), payload.into(), 2));
    }
    assert_eq!(server.runewatt.states.get(&fan).unwrap().state, "off");
    assert_eq!(server.runewatt.states.get(&fan).unwrap().attributes["direction"], "reverse");
    let bad=client.cmd(json!({"type":"call_service","domain":"fan","service":"turn_on","target":{"entity_id":fan.to_string()},"service_data":{"preset_mode":"unknown"}})).await;
    assert_eq!(bad["success"], false);
    client.ok(json!({"type":"call_service","domain":"fan","service":"set_percentage","target":{"entity_id":fan.to_string()},"service_data":{"percentage":66}})).await;
    assert_eq!(device.message_qos().await, ("fan/power/set".into(), "ON".into(), 2));
    assert_eq!(device.message_qos().await, ("fan/speed/set".into(), "4".into(), 2));
    for service in ["increase_speed", "decrease_speed"] {
        let field = &services["fan"][service]["fields"]["percentage_step"];
        assert_eq!(field["selector"]["number"]["step"], 1);
        assert_ne!(field["required"], true);
    }
    // Relative commands use the current report, not the last requested percentage.
    client.ok(json!({"type":"call_service","domain":"fan","service":"increase_speed","target":{"entity_id":fan.to_string()},"service_data":{}})).await;
    assert_eq!(device.message_qos().await, ("fan/power/set".into(), "ON".into(), 2));
    assert_eq!(device.message_qos().await, ("fan/speed/set".into(), "3".into(), 2));
    device.publish("fan/power/state", "ON", false).await;
    device.publish("fan/speed/state", "4", false).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let state = server.runewatt.states.get(&fan).unwrap();
        if state.state == "on" && state.attributes["percentage"] == 66 {
            break;
        }
        assert!(Instant::now() < deadline, "fan speed report was not applied");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for (service, data, payload) in [
        ("increase_speed", json!({}), "5"),
        ("decrease_speed", json!({}), "3"),
        ("decrease_speed", json!({"percentage_step":10}), "4"),
    ] {
        client.ok(json!({"type":"call_service","domain":"fan","service":service,"target":{"entity_id":fan.to_string()},"service_data":data})).await;
        assert_eq!(device.message_qos().await, ("fan/speed/set".into(), payload.into(), 2));
        assert_eq!(server.runewatt.states.get(&fan).unwrap().attributes["percentage"], 66);
    }
    let bad = client.cmd(json!({"type":"call_service","domain":"fan","service":"decrease_speed","target":{"entity_id":fan.to_string()},"service_data":{"percentage_step":-1}})).await;
    assert_eq!(bad["success"], false);
    device.subscribe_qos("cover/+/set", 2).await;
    device.publish("homeassistant/device/cover/config", &json!({"dev":{"ids":["cover"]},"o":{"name":"fixture"},"qos":2,"cmps":{
        "cover":{"p":"cover","uniq_id":"cover","cmd_t":"cover/power/set","pos_t":"cover/position/state","set_pos_t":"cover/position/set",
        "pos_clsd":200,"pos_open":0,"tilt_cmd_t":"cover/tilt/set","tilt_status_t":"cover/tilt/state","tilt_min":0,"tilt_max":180,
        "tilt_strt_ang":-90,"tilt_end_ang":90}
    }}).to_string(), true).await;
    device.publish("cover/position/state", "150", true).await;
    device.publish("cover/tilt/state", "90", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let cover = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "cover")
            && server.runewatt.states.get(&e.entity_id).is_some_and(|s| {
                s.attributes.get("current_position") == Some(&json!(25))
                    && s.attributes.get("current_tilt_position") == Some(&json!(50))
            })
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "cover envelope/report did not reach the host");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let services = client.ok(json!({"type":"get_services"})).await;
    assert_eq!(services["cover"]["set_cover_tilt_position"]["fields"]["tilt_position"]["required"], true);
    assert_eq!(server.runewatt.states.get(&cover).unwrap().attributes["supported_features"], 255);
    for (service, data, topic, payload) in [
        ("set_cover_position", json!({"position":75}), "cover/position/set", "50"),
        ("set_cover_tilt_position", json!({"tilt_position":75}), "cover/tilt/set", "135"),
        ("open_cover_tilt", json!({}), "cover/tilt/set", "90"),
        ("stop_cover_tilt", json!({}), "cover/tilt/set", "STOP"),
    ] {
        client.ok(json!({"type":"call_service","domain":"cover","service":service,"target":{"entity_id":cover.to_string()},"service_data":data})).await;
        assert_eq!(device.message_qos().await, (topic.into(), payload.into(), 2));
    }
    assert_eq!(server.runewatt.states.get(&cover).unwrap().attributes["current_tilt_position"], 50);
    let bad=client.cmd(json!({"type":"call_service","domain":"cover","service":"set_cover_position","target":{"entity_id":cover.to_string()},"service_data":{"position":101}})).await;
    assert_eq!(bad["success"], false);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_climate_controls_and_temperature_units_work_through_the_production_host() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("hvac/+/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/device/hvac/config",&json!({"dev":{"ids":["hvac"]},"o":{"name":"fixture"},"qos":2,"cmps":{
        "hvac":{"p":"climate","uniq_id":"hvac","mode_cmd_t":"hvac/mode/set","mode_stat_t":"hvac/mode/state","modes":["off","heat","cool","heat_cool"],
        "temp_unit":"F","temp_step":0.5,"min_temp":50,"max_temp":90,"temp_cmd_t":"hvac/temp/set","temp_stat_t":"hvac/temp/state","curr_temp_t":"hvac/current",
        "temp_lo_cmd_t":"hvac/low/set","temp_hi_cmd_t":"hvac/high/set",
        "fan_mode_cmd_t":"hvac/fan/set","fan_mode_stat_t":"hvac/fan/state","fan_modes":["auto","quiet"],
        "pr_mode_cmd_t":"hvac/preset/set","pr_modes":["eco","comfort"],
        "swing_h_mode_cmd_t":"hvac/horizontal/set","swing_h_modes":["off","wide"],"hum_cmd_t":"hvac/humidity/set","min_hum":35,"max_hum":65}
    }}).to_string(),true).await;
    device.publish("hvac/mode/state", "heat", true).await;
    device.publish("hvac/temp/state", "72", true).await;
    device.publish("hvac/current", "68", true).await;
    device.publish("hvac/fan/state", "auto", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "hvac")
            && server.runewatt.states.get(&e.entity_id).is_some_and(|s| {
                s.state == "heat"
                    && s.attributes.get("current_temperature").and_then(Value::as_f64) == Some(20.0)
                    && s.attributes.get("fan_mode") == Some(&json!("auto"))
            })
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "climate discovery/report did not reach the host");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let state = server.runewatt.states.get(&id).unwrap();
    assert_eq!(state.attributes["temperature_unit"], "°C");
    assert_eq!(state.attributes["min_temp"].as_f64(), Some(10.0));
    let services = client.ok(json!({"type":"get_services"})).await;
    assert_eq!(services["climate"]["set_swing_horizontal_mode"]["fields"]["swing_horizontal_mode"]["required"], true);
    assert_eq!(services["climate"]["set_humidity"]["fields"]["humidity"]["required"], true);
    for (service, data, topic, payload) in [
        ("set_temperature", json!({"temperature":21}), "temp", "70"),
        ("set_fan_mode", json!({"fan_mode":"quiet"}), "fan", "quiet"),
        ("set_preset_mode", json!({"preset_mode":"eco"}), "preset", "eco"),
        ("set_swing_horizontal_mode", json!({"swing_horizontal_mode":"wide"}), "horizontal", "wide"),
        ("set_humidity", json!({"humidity":55}), "humidity", "55"),
    ] {
        client.ok(json!({"type":"call_service","domain":"climate","service":service,"target":{"entity_id":id.to_string()},"service_data":data})).await;
        assert_eq!(device.message_qos().await, (format!("hvac/{topic}/set"), payload.into(), 2));
    }
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["fan_mode"], "auto");
    client.ok(json!({"type":"call_service","domain":"climate","service":"set_temperature","target":{"entity_id":id.to_string()},"service_data":{"target_temp_low":18,"target_temp_high":25}})).await;
    assert_eq!(device.message_qos().await, ("hvac/low/set".into(), "64.5".into(), 2));
    assert_eq!(device.message_qos().await, ("hvac/high/set".into(), "77".into(), 2));
    let bad=client.cmd(json!({"type":"call_service","domain":"climate","service":"set_temperature","target":{"entity_id":id.to_string()},"service_data":{"temperature":1000,"hvac_mode":"cool"}})).await;
    assert_eq!(bad["success"], false);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_sensor_reports_attributes_and_expiry_work_through_the_production_host() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut discovery = json!({"unique_id":"advanced", "name":"Advanced",
        "state_topic":"advanced/state", "json_attributes_topic":"advanced/attrs", "expire_after":3,
        "value_template":"{% if 'temperature' in value_json %}{{ value_json.temperature }}{% endif %}",
        "unit_of_measurement":"°C", "device_class":"temperature"});
    device.publish("homeassistant/sensor/advanced/config", &discovery.to_string(), true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "advanced")
        {
            break e.entity_id.to_string();
        }
        assert!(Instant::now() < deadline, "advanced discovery did not create an entity");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    async fn wait_state(server: &Server, id: &str, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if server.runewatt.states.get_str(id).is_some_and(|s| s.state == expected) {
                return;
            }
            assert!(Instant::now() < deadline, "{id} did not reach {expected}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    wait_state(&server, &id, "unavailable").await;
    // Exercise a full 256-node attribute object under production memory accounting.
    let mut attrs = serde_json::Map::new();
    for n in 0..250 {
        attrs.insert(format!("detail{n}"), json!(n));
    }
    attrs.insert("description".into(), json!("x".repeat(3000)));
    attrs.insert("friendly_name".into(), json!("Fake"));
    attrs.insert("device_class".into(), json!("lock"));
    attrs.insert("supported_features".into(), json!(999));
    attrs.insert("unit_of_measurement".into(), json!("wrong"));
    device.publish("advanced/attrs", &Value::Object(attrs).to_string(), true).await;
    device.publish("advanced/state", r#"{"temperature":21}"#, true).await;
    wait_state(&server, &id, "21").await;
    let state = server.runewatt.states.get_str(&id).unwrap();
    assert_eq!(state.attributes["detail249"], 249);
    assert_eq!(state.attributes["friendly_name"], "Advanced");
    assert_eq!(state.attributes["device_class"], "temperature");
    assert_eq!(state.attributes["unit_of_measurement"], "°C");
    assert_ne!(state.attributes.get("supported_features"), Some(&json!(999)));
    device.publish("advanced/attrs", &json!({"too_many":vec![0;300]}).to_string(), false).await;
    device.publish("advanced/state", r#"{"temperature":22}"#, false).await;
    wait_state(&server, &id, "22").await;
    assert_eq!(server.runewatt.states.get_str(&id).unwrap().attributes["detail249"], 249);
    device.publish("advanced/state", r#"{"battery":80}"#, false).await;
    wait_state(&server, &id, "unavailable").await;
    device.publish("advanced/attrs", r#"{"battery":80}"#, false).await;
    device.publish("advanced/state", r#"{"temperature":23}"#, false).await;
    wait_state(&server, &id, "23").await;
    let state = server.runewatt.states.get_str(&id).unwrap();
    assert_eq!(state.attributes["battery"], 80);
    assert!(!state.attributes.contains_key("detail249"));
    device.publish("advanced/state", r#"{"temperature":null}"#, false).await;
    wait_state(&server, &id, "unknown").await;
    device.publish("advanced/state", r#"{"temperature":24}"#, false).await;
    wait_state(&server, &id, "24").await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        device.publish("advanced/state", r#"{"temperature":"bad"}"#, false).await;
        if server.runewatt.states.get_str(&id).unwrap().state == "unavailable" {
            break;
        }
        assert!(Instant::now() < deadline, "invalid sensor readings kept refreshing expiry");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    device.publish("advanced/state", r#"{"temperature":25}"#, false).await;
    wait_state(&server, &id, "25").await;

    // Date, enum, raw Unicode and meter metadata use the real plugin host's limits.
    for (name, extra, payload, expected) in [
        ("date", json!({"dev_cla":"date"}), "2026-12-12".to_string(), "2026-12-12".to_string()),
        ("time", json!({"dev_cla":"timestamp"}), "2026-12-12T23:30:00-05:00".into(), "2026-12-13T04:30:00Z".into()),
        ("enum", json!({"dev_cla":"enum","ops":["idle","running"]}), "running".into(), "running".into()),
        ("unicode", json!({}), "🙂".repeat(255), "🙂".repeat(255)),
        (
            "meter",
            json!({"stat_cla":"total","unit_of_meas":"kWh","val_tpl":"{{ value_json.total }}",
            "lrst_val_tpl":"{{ value_json.reset }}","json_attr_t":"sensor/meter/attributes"}),
            r#"{"total":12,"reset":"2026-12-12T10:00:00-05:00"}"#.into(),
            "12".into(),
        ),
    ] {
        let mut cfg = json!({"uniq_id":name,"stat_t":format!("sensor/{name}/state")});
        cfg.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        device.publish(&format!("homeassistant/sensor/{name}/config"), &cfg.to_string(), true).await;
        device.publish(&format!("sensor/{name}/state"), &payload, true).await;
        let deadline = Instant::now() + Duration::from_secs(20);
        let sensor_id = loop {
            if let Some(e) = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == name)
            {
                break e.entity_id;
            }
            assert!(Instant::now() < deadline, "{name} sensor was not discovered");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        wait_state(&server, sensor_id.as_ref(), &expected).await;
        if name == "enum" {
            assert_eq!(
                server.runewatt.states.get(&sensor_id).unwrap().attributes["options"],
                json!(["idle", "running"])
            );
        }
        if name == "meter" {
            assert_eq!(
                server.runewatt.states.get(&sensor_id).unwrap().attributes["last_reset"],
                "2026-12-12T15:00:00Z"
            );
            device.publish("sensor/meter/attributes", r#"{"last_reset":"spoof"}"#, false).await;
            device.publish("sensor/meter/state", r#"{"total":13,"reset":"bad"}"#, false).await;
            wait_state(&server, sensor_id.as_ref(), "13").await;
            assert_eq!(
                server.runewatt.states.get(&sensor_id).unwrap().attributes["last_reset"],
                "2026-12-12T15:00:00Z"
            );
        }
    }
    discovery["value_template"] = json!("{{ value_json.temperature | unsupported_filter }}");
    device.publish("homeassistant/sensor/advanced/config", &discovery.to_string(), true).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let states = client.ok(json!({"type":"get_states"})).await;
        if states
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["entity_id"] == id && s["attributes"]["mqtt_template_errors"]["value_template"].is_string())
        {
            break;
        }
        assert!(Instant::now() < deadline, "template diagnostics did not reach the client API");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    client
        .ok(json!({"type":"call_service", "domain":"mqtt_client", "service":"test_connection", "service_data":{}}))
        .await;
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_force_update_reaches_events_and_history_through_the_production_host() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut ids = Vec::new();
    for (name, extra) in [
        ("forced", json!({"frc_upd":true})),
        ("implicit", json!({"json_attr_t":"samples/attrs", "frc_upd":false})),
        ("ordinary", json!({})),
    ] {
        let mut cfg = json!({"uniq_id":name, "stat_t":format!("samples/{name}"), "unit_of_meas":"W"});
        cfg.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        device.publish(&format!("homeassistant/sensor/{name}/config"), &cfg.to_string(), true).await;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(e) = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == name)
            {
                ids.push(e.entity_id.to_string());
                break;
            }
            assert!(Instant::now() < deadline, "missing {name}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    async fn changed(events: &mut runewatt_core::event::Subscription, id: &str, expected: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let event = events.recv().await.unwrap();
                if event.data["entity_id"] == id && event.data["new_state"]["state"] == expected {
                    return event.data["new_state"].clone();
                }
            }
        })
        .await
        .expect("sensor did not publish a state change")
    }
    let mut events = server.runewatt.bus.subscribe(Some("state_changed"));
    let start = chrono::Utc::now() - chrono::Duration::seconds(1);
    for round in 0..3 {
        for (i, name) in ["forced", "implicit", "ordinary"].iter().enumerate() {
            let before = server.runewatt.states.get_str(&ids[i]).unwrap();
            device.publish(&format!("samples/{name}"), "12", false).await;
            if round == 0 || i < 2 {
                let state = changed(&mut events, &ids[i], "12").await;
                assert!(server.runewatt.states.get_str(&ids[i]).unwrap().last_updated > before.last_updated);
                assert_eq!(state["last_changed"], state["last_updated"]);
                assert!(state["attributes"].get("force_update").is_none());
            }
        }
    }
    // Invalid input is ignored; an ordinary sensor is an ordering barrier for the broker.
    for name in ["forced", "implicit"] {
        device.publish(&format!("samples/{name}"), "NaN", false).await;
    }
    device.publish("samples/ordinary", "13", false).await;
    changed(&mut events, &ids[2], "13").await;
    // Even an unchanged attributes object is a fresh report for the implicit sensor.
    device.publish("samples/attrs", "{}", false).await;
    changed(&mut events, &ids[1], "12").await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let history = client
            .ok(json!({"type":"history/history_during_period",
            "start_time":start.to_rfc3339(), "entity_ids":ids, "no_attributes":true}))
            .await;
        let counts: Vec<_> = ids
            .iter()
            .map(|id| history[id].as_array().map_or(0, |points| points.iter().filter(|p| p["s"] == "12").count()))
            .collect();
        if counts == [3, 4, 1] {
            break;
        }
        assert!(Instant::now() < deadline, "repeated readings missing or extra samples recorded: {history}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    // Re-registering the same entity turns forcing off in the host as well as the guest.
    device
        .publish(
            "homeassistant/sensor/forced/config",
            r#"{"uniq_id":"forced","stat_t":"samples/forced","unit_of_meas":"W","frc_upd":false}"#,
            true,
        )
        .await;
    changed(&mut events, &ids[0], "unknown").await;
    device.publish("samples/forced", "12", false).await;
    changed(&mut events, &ids[0], "12").await;
    let before = server.runewatt.states.get_str(&ids[0]).unwrap();
    device.publish("samples/forced", "12", false).await;
    device.publish("samples/ordinary", "14", false).await;
    changed(&mut events, &ids[2], "14").await;
    assert_eq!(server.runewatt.states.get_str(&ids[0]).unwrap().last_updated, before.last_updated);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_device_aliases_connections_and_remote_actions_share_owned_registry_entries() {
    use runewatt_core::registry::{DeviceEntry, DeviceInfo};
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    async fn entity(server: &Server, unique: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(e) = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == unique)
            {
                return e.entity_id.to_string();
            }
            assert!(Instant::now() < deadline, "missing entity {unique}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    fn registered(server: &Server, entity: &str) -> DeviceEntry {
        let id = server
            .runewatt
            .registries
            .entities
            .get(&runewatt_core::EntityId::new(entity).unwrap())
            .unwrap()
            .device_id
            .unwrap();
        server.runewatt.registries.devices.get(&id).unwrap()
    }
    device
        .publish(
            "homeassistant/sensor/hub/config",
            &json!({"uniq_id":"hub","stat_t":"hub/state",
        "dev":{"ids":["hub","hub-alias"],"name":"Bridge"}})
            .to_string(),
            true,
        )
        .await;
    let hub = registered(&server, &entity(&server, "hub").await);
    let mut config = json!({"uniq_id":"reading","stat_t":"reading/state","name":"Power",
        "dev":{"ids":["main","alias"],"cns":[["MAC","AA-BB-CC-DD-EE-FF"]],"name":"Meter",
        "mf":"Maker","mdl":"Meter","mdl_id":"PM-1","sn":"1234","via_dev":"hub-alias"}});
    device.publish("homeassistant/sensor/reading/config", &config.to_string(), true).await;
    let reading = entity(&server, "reading").await;
    let meter = registered(&server, &reading);
    assert_eq!(
        meter.identifiers,
        [("runewatt.mqtt".into(), "mqtt:main".into()), ("runewatt.mqtt".into(), "mqtt:alias".into())]
    );
    assert_eq!(meter.connections, [("mac".into(), "aa:bb:cc:dd:ee:ff".into())]);
    assert_eq!(meter.model_id.as_deref(), Some("PM-1"));
    assert_eq!(meter.serial_number.as_deref(), Some("1234"));
    assert_eq!(meter.via_device_id.as_deref(), Some(hub.id.as_str()));
    device
        .publish(
            "homeassistant/sensor/battery/config",
            &json!({"uniq_id":"battery","stat_t":"battery/state",
        "dev":{"ids":"alias","name":"Meter"}})
            .to_string(),
            true,
        )
        .await;
    let battery = entity(&server, "battery").await;
    assert_eq!(registered(&server, &battery).id, meter.id);
    device
        .publish(
            "homeassistant/device_automation/remote/config",
            &json!({"atype":"trigger","type":"action",
        "stype":"press","t":"remote/action","pl":"press","dev":{"ids":"alias","name":"Meter"}})
            .to_string(),
            true,
        )
        .await;
    let remote = entity(&server, "mqtt-trigger:alias").await;
    assert_eq!(registered(&server, &remote).id, meter.id);
    let mut actions = server.runewatt.bus.subscribe(Some(runewatt_core::device_triggers::EVENT));
    // Registry creation happens before SUBSCRIBE/SUBACK. Wait for the broker to
    // acknowledge this discovery's subscriptions before the one-shot QoS0 event.
    client.ok(json!({"type":"call_service","domain":"mqtt_client","service":"test_connection"})).await;
    device.publish("remote/action", "press", false).await;
    let action = tokio::time::timeout(Duration::from_secs(10), actions.recv())
        .await
        .expect("alias remote action did not arrive after subscription synchronization")
        .unwrap();
    assert_eq!(action.data["device_id"], meter.id);
    assert_eq!(action.data["entity_id"], remote);
    config["dev"]["ids"] = json!(["alias", "main"]);
    config["dev"]["mdl_id"] = json!("PM-2");
    device.publish("homeassistant/sensor/reading/config", &config.to_string(), true).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while registered(&server, &reading).model_id.as_deref() != Some("PM-2") {
        assert!(Instant::now() < deadline, "device metadata did not refresh");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(registered(&server, &reading).id, meter.id);
    // A connection-only sensor joins the same owned device despite having no IDs in discovery.
    device
        .publish(
            "homeassistant/sensor/connection/config",
            &json!({"uniq_id":"connection","stat_t":"connection/state",
        "dev":{"cns":[["mac","aabb.ccdd.eeff"]],"name":"Meter"}})
            .to_string(),
            true,
        )
        .await;
    assert_eq!(registered(&server, &entity(&server, "connection").await).id, meter.id);
    // A fresh connection-only device and remote must share an owned, persistent entry.
    device
        .publish(
            "homeassistant/sensor/solo/config",
            &json!({"uniq_id":"solo","stat_t":"solo/state",
        "dev":{"cns":[["mac","00:11:22:33:44:55"]],"name":"Solo"}})
            .to_string(),
            true,
        )
        .await;
    let solo = registered(&server, &entity(&server, "solo").await);
    assert!(solo.identifiers[0].1.starts_with("mqtt-connection:"));
    device
        .publish(
            "homeassistant/device_automation/solo/config",
            &json!({"atype":"trigger","type":"action","stype":"solo",
        "t":"solo/action","dev":{"cns":[["mac","0011.2233.4455"]],"name":"Solo"}})
            .to_string(),
            true,
        )
        .await;
    let unique = format!("{}-trigger", solo.identifiers[0].1);
    let solo_remote = entity(&server, &unique).await;
    assert_eq!(registered(&server, &solo_remote).id, solo.id);
    // This second discovery adds another topic and needs its own SUBACK barrier.
    client.ok(json!({"type":"call_service","domain":"mqtt_client","service":"test_connection"})).await;
    device.publish("solo/action", "press", false).await;
    let action = tokio::time::timeout(Duration::from_secs(10), actions.recv())
        .await
        .expect("connection-only remote action did not arrive after subscription synchronization")
        .unwrap();
    assert_eq!(action.data["device_id"], solo.id);
    // Advertising another integration's MAC cannot attach to or rename its device.
    let foreign = server
        .runewatt
        .registries
        .devices
        .get_or_create(DeviceInfo {
            identifiers: vec![("foreign".into(), "router".into())],
            connections: vec![("mac".into(), "11:22:33:44:55:66".into())],
            name: Some("Real router".into()),
            ..Default::default()
        })
        .unwrap();
    device
        .publish(
            "homeassistant/sensor/foreign/config",
            &json!({"uniq_id":"foreign","stat_t":"foreign/state",
        "dev":{"cns":[["mac","11:22:33:44:55:66"]],"name":"Imposter"}})
            .to_string(),
            true,
        )
        .await;
    let isolated = registered(&server, &entity(&server, "foreign").await);
    assert_ne!(isolated.id, foreign.id);
    assert!(isolated.connections.is_empty());
    assert_eq!(server.runewatt.registries.devices.get(&foreign.id).unwrap().name.as_deref(), Some("Real router"));
    server.shutdown().await.unwrap();
    let restored = runewatt_core::Runewatt::load(dir.path()).unwrap();
    assert_eq!(restored.registries.devices.get(&meter.id).unwrap().model_id.as_deref(), Some("PM-2"));
    assert_eq!(restored.registries.devices.get(&solo.id).unwrap().identifiers, solo.identifiers);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_event_discovery_fires_each_real_event_once_through_automations_and_history() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("events/press", r#"{"event_type":"ring","press_count":99}"#, true).await;
    device
        .publish(
            "homeassistant/event/doorbell/config",
            &json!({"uniq_id":"doorbell","name":"Doorbell",
        "stat_t":"events/press","json_attr_t":"events/attrs","evt_typ":["ring","double"],"qos":2,
        "dev_cla":"doorbell","dev":{"ids":"doorbell","name":"Front door"}})
            .to_string(),
            true,
        )
        .await;
    let deadline = Instant::now() + Duration::from_secs(15);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "doorbell")
        {
            break e.entity_id.to_string();
        }
        assert!(Instant::now() < deadline, "missing event entity");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    // Exercise the combined attribute budget through the real host.
    device
        .publish(
            "events/attrs",
            &json!({"battery":90,"details":"x".repeat(7000),
        "event_type":"fake","event_types":["fake"],"device_triggers":[{}]})
            .to_string(),
            true,
        )
        .await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if server.runewatt.states.get_str(&id).is_some_and(|s| s.attributes.get("battery") == Some(&json!(90))) {
            break;
        }
        assert!(Instant::now() < deadline, "event attributes not received");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let state = server.runewatt.states.get_str(&id).unwrap();
    assert_eq!(state.state, "unknown");
    assert_eq!(state.attributes["event_types"], json!(["ring", "double"]));
    assert_eq!(state.attributes["event_type"], Value::Null);
    assert!(!state.attributes.contains_key("device_triggers"));
    let saved:Value=reqwest::Client::new()
        .put(format!("http://{}/api/runewatt/automations/mqtt_event",server.local_addr))
        .bearer_auth(server.initial_token.as_ref().unwrap())
        .json(&json!({"alias":"Doorbell events","mode":"parallel",
            "triggers":[{"trigger":"state","entity_id":id,"not_from":["unavailable"],"not_to":["unknown","unavailable"]}],
            "conditions":[{"condition":"template","value_template":"{{ trigger.to_state.attributes.event_type == 'ring' }}"}],
            "actions":[{"event":"mqtt_event_observed","event_data":{"kind":"{{ trigger.to_state.attributes.event_type }}",
                "timestamp":"{{ trigger.to_state.state }}","count":"{{ trigger.to_state.attributes.press_count }}"}}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(saved["live"], true, "{saved}");
    assert_eq!(saved["enabled"], true, "{saved}");
    let mut observed = server.runewatt.bus.subscribe(Some("mqtt_event_observed"));
    let start = chrono::Utc::now() - chrono::Duration::seconds(1);
    for count in 1..=3 {
        device
            .publish(
                "events/press",
                &json!({"event_type":"ring","press_count":count,"detail":"x".repeat(1700)}).to_string(),
                false,
            )
            .await;
    }
    let mut timestamps = std::collections::BTreeSet::new();
    let mut counts = std::collections::BTreeSet::new();
    for _ in 0..3 {
        let event = tokio::time::timeout(Duration::from_secs(15), observed.recv()).await.unwrap().unwrap();
        assert_eq!(event.data["kind"], "ring");
        timestamps.insert(event.data["timestamp"].as_str().unwrap().to_string());
        counts.insert(event.data["count"].as_i64().unwrap());
    }
    assert_eq!(counts, std::collections::BTreeSet::from([1, 2, 3]));
    assert_eq!(timestamps.len(), 3);
    // Attribute-only and invalid messages cannot trigger another event automation.
    device.publish("events/attrs", r#"{"battery":80,"event_type":"fake"}"#, false).await;
    for payload in ["ring", r#"{"event_type":"invalid"}"#, r#"{"value":"ring"}"#] {
        device.publish("events/press", payload, false).await;
    }
    device.publish_qos("events/press", r#"{"event_type":"ring","press_count":4}"#, 2).await;
    let event = tokio::time::timeout(Duration::from_secs(15), observed.recv()).await.unwrap().unwrap();
    assert_eq!(event.data["count"], 4);
    let last_event = event.data["timestamp"].as_str().unwrap().to_string();
    assert!(timestamps.insert(event.data["timestamp"].as_str().unwrap().to_string()));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let history = client
            .ok(json!({"type":"history/history_during_period","start_time":start.to_rfc3339(),
            "entity_ids":[id],"no_attributes":true}))
            .await;
        let recorded: std::collections::BTreeSet<_> = history[&id]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["s"].as_str())
            .filter(|s| s.ends_with('Z'))
            .map(str::to_string)
            .collect();
        if recorded == timestamps {
            break;
        }
        assert!(Instant::now() < deadline, "missing or phantom event timestamps: {history}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(observed.try_recv().is_none());
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if server
            .runewatt
            .states
            .get_str(&id)
            .is_some_and(|s| s.state == last_event && s.attributes.get("battery") == Some(&json!(90)))
        {
            break;
        }
        assert!(Instant::now() < deadline, "event did not reconnect without replay");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    device.publish_qos("events/press", r#"{"event_type":"ring","press_count":5}"#, 2).await;
    let event = tokio::time::timeout(Duration::from_secs(15), observed.recv()).await.unwrap().unwrap();
    assert_eq!(event.data["count"], 5);
    assert!(observed.try_recv().is_none());
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_tracker_locations_flow_through_people_and_zone_membership() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let home = server.runewatt.states.get(&runewatt_core::EntityId::new("zone.home").unwrap()).unwrap();
    let lat = home.attributes["latitude"].as_f64().unwrap();
    let lon = home.attributes["longitude"].as_f64().unwrap();
    device
        .publish(
            "homeassistant/device/phone/config",
            &json!({"dev":{"ids":"phone"},"o":{"name":"fixture"},"cmps":{
        "tracker":{"p":"device_tracker","uniq_id":"phone","json_attr_t":"phone/attrs"}}})
            .to_string(),
            true,
        )
        .await;
    device.publish("phone/attrs", &json!({"latitude":lat,"longitude":lon,"gps_accuracy":5}).to_string(), true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "phone")
            && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "home")
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "tracker did not resolve home");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let tracker = server.runewatt.states.get(&id).unwrap();
    assert_eq!(tracker.attributes["in_zones"], json!(["zone.home"]));
    assert!(!tracker.attributes.contains_key("location_name"));
    client.ok(json!({"type":"person/create","name":"Tracker fixture","device_trackers":[id.to_string()]})).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    let person = loop {
        if let Some(p) = server
            .runewatt
            .states
            .all_in_domain("person")
            .into_iter()
            .find(|p| p.attributes.get("source") == Some(&json!(id.to_string())))
        {
            break p.entity_id.clone();
        }
        assert!(Instant::now() < deadline, "person did not follow tracker");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let p = server.runewatt.states.get(&person).unwrap();
    assert_eq!(p.attributes["in_zones"], json!(["zone.home"]));
    assert!(runewatt_automation::eval::in_zone(&p, "zone.home", Some(&home)));
    let before = tracker.last_updated;
    device.publish("phone/attrs", &json!({"latitude":lat,"longitude":lon,"gps_accuracy":5}).to_string(), false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&id).unwrap().last_updated <= before {
        assert!(Instant::now() < deadline, "identical fresh location did not update presence timestamp");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    device.publish("phone/attrs", r#"{"in_zones":[],"battery":50}"#, false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&person).unwrap().state != "not_home" {
        assert!(Instant::now() < deadline, "person did not leave zone");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let p = server.runewatt.states.get(&person).unwrap();
    assert_eq!(p.attributes["in_zones"], json!([]));
    assert!(!p.attributes.contains_key("latitude"));
    assert!(!runewatt_automation::eval::in_zone(&p, "zone.home", Some(&home)));
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_valve_controls_and_reports_work_through_production_routing() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("valve/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/device/valve/config",&json!({"dev":{"ids":"valve"},"o":{"name":"fixture"},"cmps":{
        "valve":{"p":"valve","uniq_id":"valve","cmd_t":"valve/set","stat_t":"valve/state","pos":true,"pos_clsd":200,"pos_open":0,"pl_stop":"HALT","qos":2,"ret":true,"dev_cla":"water"},
        "readonly":{"p":"valve","uniq_id":"readonly","stat_t":"readonly/state","pos":true}
    }}).to_string(),true).await;
    device.publish("valve/state", "200", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "valve")
            && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "closed")
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "valve discovery did not reach host");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let services = client.ok(json!({"type":"get_services"})).await;
    assert_eq!(services["valve"]["set_valve_position"]["fields"]["position"]["selector"]["number"]["step"], 1);
    for (service, data, expected) in [
        ("open_valve", json!({}), "0"),
        ("close_valve", json!({}), "200"),
        ("stop_valve", json!({}), "HALT"),
        ("set_valve_position", json!({"position":25}), "150"),
        ("toggle", json!({}), "0"),
    ] {
        client.ok(json!({"type":"call_service","domain":"valve","service":service,"target":{"entity_id":id},"service_data":data})).await;
        let (topic, payload, qos) = device.message_qos().await;
        assert_eq!((topic.as_str(), payload.as_str(), qos), ("valve/set", expected, 2));
        assert_eq!(server.runewatt.states.get(&id).unwrap().state, "closed");
    }
    for bad in [json!(-1), json!(101), json!(25.5), json!("50")] {
        let response=client.cmd(json!({"type":"call_service","domain":"valve","service":"set_valve_position","target":{"entity_id":id},"service_data":{"position":bad}})).await;
        assert_eq!(response["success"], false);
    }
    let ro = server
        .runewatt
        .registries
        .entities
        .list()
        .into_iter()
        .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "readonly")
        .unwrap();
    assert_eq!(
        server
            .runewatt
            .states
            .get(&ro.entity_id)
            .unwrap()
            .attributes
            .get("supported_features")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        0
    );
    let response=client.cmd(json!({"type":"call_service","domain":"valve","service":"open_valve","target":{"entity_id":[id.to_string(),ro.entity_id.to_string()]},"service_data":{}})).await;
    assert_eq!(response["success"], false);
    device.publish("valve/state", r#"{"position":100,"state":"closing"}"#, false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&id).unwrap().state != "closing" {
        assert!(Instant::now() < deadline, "movement report did not arrive");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["current_position"], 50);
    client.ok(json!({"type":"call_service","domain":"valve","service":"toggle","target":{"entity_id":id},"service_data":{}})).await;
    let (_, payload, _) = device.message_qos().await;
    assert_eq!(payload, "HALT");
    assert_eq!(server.runewatt.states.get(&id).unwrap().state, "closing");
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_water_heater_controls_and_reports_work_through_production_routing() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("tank/+/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/device/tank/config",&json!({"dev":{"ids":"tank"},"o":{"name":"fixture"},"cmps":{
        "tank":{"p":"water_heater","uniq_id":"tank","temp_cmd_t":"tank/temperature/set","mode_cmd_t":"tank/mode/set","pow_cmd_t":"tank/power/set",
        "temp_stat_t":"tank/target","mode_stat_t":"tank/mode","curr_temp_t":"tank/current","temp_unit":"F","min_temp":110,"max_temp":140,"modes":["eco","gas","off"],"qos":2,"ret":true},
        "readonly":{"p":"water_heater","uniq_id":"readonly","temp_stat_t":"tank/target","temp_unit":"F"}
    }}).to_string(),true).await;
    device.publish("tank/target", "122", true).await;
    device.publish("tank/current", "104", true).await;
    device.publish("tank/mode", "eco", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "tank")
            && server.runewatt.states.get(&e.entity_id).is_some_and(|s| {
                s.state == "eco" && s.attributes.get("temperature").and_then(Value::as_f64) == Some(50.0)
            })
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "water heater discovery did not reach host");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let services = client.ok(json!({"type":"get_services"})).await;
    assert_eq!(services["water_heater"]["set_temperature"]["fields"]["temperature"]["required"], true);
    assert_eq!(services["water_heater"]["set_operation_mode"]["fields"]["operation_mode"]["required"], true);
    assert!(services["water_heater"]["turn_on"].is_object());
    for (service, data, topic, payload) in [
        ("turn_off", json!({}), "tank/power/set", "OFF"),
        ("turn_on", json!({}), "tank/power/set", "ON"),
        ("set_temperature", json!({"temperature":55.5}), "tank/temperature/set", "131.9"),
        ("set_operation_mode", json!({"operation_mode":"gas"}), "tank/mode/set", "gas"),
    ] {
        client.ok(json!({"type":"call_service","domain":"water_heater","service":service,"target":{"entity_id":id},"service_data":data})).await;
        let (actual_topic, actual_payload, qos) = device.message_qos().await;
        assert_eq!((actual_topic.as_str(), actual_payload.as_str(), qos), (topic, payload, 2));
    }
    assert_eq!(server.runewatt.states.get(&id).unwrap().state, "eco");
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["temperature"].as_f64(), Some(50.0));
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["temperature_unit"], "°C");
    for bad in [json!(41), json!(61), json!("55"), Value::Null] {
        let response=client.cmd(json!({"type":"call_service","domain":"water_heater","service":"set_temperature","target":{"entity_id":id},"service_data":{"temperature":bad,"operation_mode":"off"}})).await;
        assert_eq!(response["success"], false);
    }
    let ro = server
        .runewatt
        .registries
        .entities
        .list()
        .into_iter()
        .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "readonly")
        .unwrap();
    assert_eq!(
        server
            .runewatt
            .states
            .get(&ro.entity_id)
            .unwrap()
            .attributes
            .get("supported_features")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        0
    );
    let response=client.cmd(json!({"type":"call_service","domain":"water_heater","service":"set_temperature","target":{"entity_id":[id.to_string(),ro.entity_id.to_string()]},"service_data":{"temperature":55}})).await;
    assert_eq!(response["success"], false);
    // This exact next message also proves none of the rejected requests published first.
    client.ok(json!({"type":"call_service","domain":"water_heater","service":"set_temperature","target":{"entity_id":id},"service_data":{"temperature":54,"operation_mode":"gas"}})).await;
    for (expected_topic, expected_payload) in [("tank/mode/set", "gas"), ("tank/temperature/set", "129.2")] {
        let (topic, payload, qos) = device.message_qos().await;
        assert_eq!((topic.as_str(), payload.as_str(), qos), (expected_topic, expected_payload, 2));
    }
    device.publish("tank/target", "None", false).await;
    device.publish("tank/mode", "off", false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let state = server.runewatt.states.get(&id).unwrap();
        if state.state == "off" && state.attributes["temperature"].is_null() {
            break;
        }
        assert!(Instant::now() < deadline, "reported water heater state did not update");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_siren_controls_and_reports_work_through_production_routing() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("chime/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/device/chime/config",&json!({"dev":{"ids":"chime"},"o":{"name":"fixture"},"cmps":{
        "chime":{"p":"siren","uniq_id":"chime","cmd_t":"chime/set","stat_t":"chime/state","av_tones":[0,1,"doorbell"],"qos":2,"ret":true,"cmd_off_tpl":"STOP"},
        "basic":{"p":"siren","uniq_id":"basic","cmd_t":"basic/set","sup_dur":false,"sup_vol":false}
    }}).to_string(),true).await;
    device.publish("chime/state", r#"{"state":"OFF","tone":0,"volume_level":0,"duration":0}"#, true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "chime")
            && server
                .runewatt
                .states
                .get(&e.entity_id)
                .is_some_and(|s| s.state == "off" && s.attributes.get("tone") == Some(&json!(0)))
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "siren discovery did not reach host");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let services = client.ok(json!({"type":"get_services"})).await;
    assert_eq!(services["siren"]["turn_on"]["fields"]["duration"]["selector"]["number"]["step"], 1);
    assert_eq!(services["siren"]["turn_on"]["fields"]["volume_level"]["selector"]["number"]["max"], 1);
    for (service, data, expected) in [
        (
            "turn_on",
            json!({"tone":0,"duration":0,"volume_level":0}),
            json!({"state":"ON","tone":0,"duration":0,"volume_level":0.0}),
        ),
        (
            "turn_on",
            json!({"tone":"doorbell","duration":5,"volume_level":0.5}),
            json!({"state":"ON","tone":"doorbell","duration":5,"volume_level":0.5}),
        ),
        ("toggle", json!({}), json!({"state":"ON"})),
    ] {
        client.ok(json!({"type":"call_service","domain":"siren","service":service,"target":{"entity_id":id},"service_data":data})).await;
        let (topic, payload, qos) = device.message_qos().await;
        assert_eq!((topic.as_str(), qos), ("chime/set", 2));
        assert_eq!(serde_json::from_str::<Value>(&payload).unwrap(), expected);
        assert_eq!(server.runewatt.states.get(&id).unwrap().state, "off");
        assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["tone"], 0);
    }
    for bad in [json!({"tone":2}), json!({"duration":-1}), json!({"duration":0.5}), json!({"volume_level":2})] {
        let response=client.cmd(json!({"type":"call_service","domain":"siren","service":"turn_on","target":{"entity_id":id},"service_data":bad})).await;
        assert_eq!(response["success"], false);
    }
    let basic = server
        .runewatt
        .registries
        .entities
        .list()
        .into_iter()
        .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "basic")
        .unwrap();
    assert_eq!(server.runewatt.states.get(&basic.entity_id).unwrap().attributes["supported_features"], 3);
    let response=client.cmd(json!({"type":"call_service","domain":"siren","service":"turn_on","target":{"entity_id":[id.to_string(),basic.entity_id.to_string()]},"service_data":{"tone":0}})).await;
    assert_eq!(response["success"], false);
    client.ok(json!({"type":"call_service","domain":"siren","service":"turn_off","target":{"entity_id":id},"service_data":{}})).await;
    let (_, payload, qos) = device.message_qos().await;
    assert_eq!((payload.as_str(), qos), ("STOP", 2));
    device.publish("chime/state", r#"{"state":"ON","tone":"doorbell","duration":8}"#, false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&id).unwrap().state != "on" {
        assert!(Instant::now() < deadline, "reported siren state did not arrive");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["tone"], "doorbell");
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["volume_level"], 0.0);
    client.ok(json!({"type":"call_service","domain":"siren","service":"toggle","target":{"entity_id":id},"service_data":{}})).await;
    let (_, payload, _) = device.message_qos().await;
    assert_eq!(payload, "STOP");
    device.publish("chime/state", "None", false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&id).unwrap().state != "unknown" {
        assert!(Instant::now() < deadline, "siren reset did not arrive");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let response=client.cmd(json!({"type":"call_service","domain":"siren","service":"toggle","target":{"entity_id":id},"service_data":{}})).await;
    assert_eq!(response["success"], false);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_vacuum_controls_and_reports_work_through_production_routing() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("bot/set/#", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/device/bot/config",&json!({"dev":{"ids":"bot"},"o":{"name":"fixture"},"cmps":{
        "bot":{"p":"vacuum","uniq_id":"bot","cmd_t":"bot/set/action","stat_t":"bot/state","set_fan_spd_t":"bot/set/fan","send_cmd_t":"bot/set/custom","cln_segmnts_cmd_t":"bot/set/rooms","fanspd_lst":["quiet","turbo"],"sup_feat":["start","stop","pause","return_home","clean_spot","locate","fan_speed","send_command"],"qos":2,"ret":true},
        "readonly":{"p":"vacuum","uniq_id":"readonly","stat_t":"readonly/state"}
    }}).to_string(),true).await;
    device
        .publish(
            "bot/state",
            r#"{"state":"docked","fan_speed":"quiet","battery_level":90,"segments":{"1":"Kitchen","2":"Hall"}}"#,
            true,
        )
        .await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "bot")
            && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "docked")
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "vacuum discovery did not reach host");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let services = client.ok(json!({"type":"get_services"})).await;
    assert_eq!(services["vacuum"]["set_fan_speed"]["fields"]["fan_speed"]["required"], true);
    assert_eq!(services["vacuum"]["send_command"]["fields"]["command"]["required"], true);
    for (service, data, topic, payload) in [
        ("start", json!({}), "bot/set/action", "start"),
        ("stop", json!({}), "bot/set/action", "stop"),
        ("pause", json!({}), "bot/set/action", "pause"),
        ("return_to_base", json!({}), "bot/set/action", "return_to_base"),
        ("clean_spot", json!({}), "bot/set/action", "clean_spot"),
        ("locate", json!({}), "bot/set/action", "locate"),
        ("set_fan_speed", json!({"fan_speed":"turbo"}), "bot/set/fan", "turbo"),
        ("send_command", json!({"command":"reset_filter"}), "bot/set/custom", "reset_filter"),
    ] {
        client.ok(json!({"type":"call_service","domain":"vacuum","service":service,"target":{"entity_id":id},"service_data":data})).await;
        let (actual_topic, actual_payload, qos) = device.message_qos().await;
        assert_eq!((actual_topic.as_str(), actual_payload.as_str(), qos), (topic, payload, 2));
        assert_eq!(server.runewatt.states.get(&id).unwrap().state, "docked");
    }
    for (service, data) in [
        ("send_command", json!({"command":"clean","params":{"command":"reset"}})),
        ("send_command", json!({"command":"clean","params":[1]})),
        ("set_fan_speed", json!({"fan_speed":"bad"})),
    ] {
        let response=client.cmd(json!({"type":"call_service","domain":"vacuum","service":service,"target":{"entity_id":id},"service_data":data})).await;
        assert_eq!(response["success"], false);
    }
    let ro = server
        .runewatt
        .registries
        .entities
        .list()
        .into_iter()
        .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "readonly")
        .unwrap();
    assert_eq!(server.runewatt.states.get(&ro.entity_id).unwrap().attributes["supported_features"], 4096);
    let response=client.cmd(json!({"type":"call_service","domain":"vacuum","service":"start","target":{"entity_id":[id.to_string(),ro.entity_id.to_string()]},"service_data":{}})).await;
    assert_eq!(response["success"], false);
    client.ok(json!({"type":"call_service","domain":"vacuum","service":"send_command","target":{"entity_id":id},"service_data":{"command":"custom_clean","params":{"zone":[1,2],"repeat":2}}})).await;
    let (topic, payload, qos) = device.message_qos().await;
    assert_eq!((topic.as_str(), qos), ("bot/set/custom", 2));
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        json!({"command":"custom_clean","zone":[1,2],"repeat":2})
    );
    device.publish("bot/state", r#"{"state":"cleaning","fan_speed":"turbo"}"#, false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&id).unwrap().state != "cleaning" {
        assert!(Instant::now() < deadline, "vacuum report did not arrive");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["battery_level"], 90);
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["fan_speed"], "turbo");
    client.ok(json!({"type":"config/area_registry/create","name":"Kitchen"})).await;
    let options = json!({"area_mapping":{"kitchen":["2","1"]},"last_seen_segments":[{"id":"1","name":"Kitchen"},{"id":"2","name":"Hall"}]});
    client
        .ok(json!({"type":"config/entity_registry/update","entity_id":id,"options_domain":"vacuum","options":options}))
        .await;
    let clean = json!({"type":"call_service","domain":"vacuum","service":"clean_area","target":{"entity_id":id},"service_data":{"cleaning_area_id":["kitchen"]}});
    client.ok(clean.clone()).await;
    let (topic, payload, qos) = device.message_qos().await;
    assert_eq!((topic.as_str(), payload.as_str(), qos), ("bot/set/rooms", "[\"2\",\"1\"]", 2));
    device.publish("bot/state", r#"{"segments":{"1":"Bedroom","2":"Hall"}}"#, false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&id).unwrap().attributes["segments"]["1"] != "Bedroom" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(client.cmd(clean).await["success"], false);
    assert_eq!(client.cmd(json!({"type":"config/entity_registry/update","entity_id":id,"options_domain":"vacuum","options":options})).await["success"],false);
    assert!(tokio::time::timeout(Duration::from_millis(150), device.message_qos()).await.is_err());
    server.shutdown().await.unwrap();
    let restored = runewatt_core::Runewatt::load(dir.path()).unwrap();
    assert_eq!(restored.registries.entities.get(&id).unwrap().options["vacuum"], options);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_humidifier_controls_and_reports_work_through_production_routing() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("dry/#", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/humidifier/dry/config",&json!({"uniq_id":"dry","cmd_t":"dry/power/set","hum_cmd_t":"dry/humidity/set",
        "mode_cmd_t":"dry/mode/set","modes":["auto","sleep"],"stat_t":"reported/power","hum_stat_t":"reported/humidity","mode_stat_t":"reported/mode",
        "min_hum":35,"max_hum":65,"qos":2,"ret":true,"dev_cla":"dehumidifier"}).to_string(),true).await;
    device.publish("reported/power", "ON", true).await;
    device.publish("reported/humidity", "45", true).await;
    device.publish("reported/mode", "auto", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "dry")
            && server
                .runewatt
                .states
                .get(&e.entity_id)
                .is_some_and(|s| s.attributes.get("mode") == Some(&json!("auto")))
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "humidifier discovery did not reach host");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let services = client.ok(json!({"type":"get_services"})).await;
    assert_eq!(services["humidifier"]["set_humidity"]["fields"]["humidity"]["required"], true);
    assert_eq!(services["humidifier"]["set_mode"]["fields"]["mode"]["required"], true);
    let bad=client.cmd(json!({"type":"call_service","domain":"humidifier","service":"set_humidity","target":{"entity_id":id},"service_data":{"humidity":90}})).await;
    assert_eq!(bad["success"], false);
    for (service, data, topic, payload) in [
        ("turn_off", json!({}), "dry/power/set", "OFF"),
        ("turn_on", json!({}), "dry/power/set", "ON"),
        ("toggle", json!({}), "dry/power/set", "OFF"),
        ("set_humidity", json!({"humidity":50.5}), "dry/humidity/set", "50.5"),
        ("set_mode", json!({"mode":"sleep"}), "dry/mode/set", "sleep"),
    ] {
        client.ok(json!({"type":"call_service","domain":"humidifier","service":service,"target":{"entity_id":id},"service_data":data})).await;
        let (actual_topic, actual_payload, qos) = device.message_qos().await;
        assert_eq!((actual_topic.as_str(), actual_payload.as_str(), qos), (topic, payload, 2));
    }
    let state = server.runewatt.states.get(&id).unwrap();
    assert_eq!(state.state, "on");
    assert_eq!(state.attributes["humidity"], 45.0);
    assert_eq!(state.attributes["mode"], "auto");
    assert_eq!(state.attributes["device_class"], "dehumidifier");
    device.publish("reported/humidity", "50.5", false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&id).unwrap().attributes["humidity"] != json!(50.0) {
        assert!(Instant::now() < deadline, "reported humidity did not update");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    device.publish("reported/power", "None", false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&id).unwrap().state != "unknown" {
        assert!(Instant::now() < deadline, "power reset did not update");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let bad=client.cmd(json!({"type":"call_service","domain":"humidifier","service":"toggle","target":{"entity_id":id},"service_data":{}})).await;
    assert_eq!(bad["success"], false);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_alarm_codes_modes_and_reports_work_through_production_routing() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("alarm/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut cfg = json!({"dev":{"ids":"alarm"},"o":{"name":"fixture"},"qos":2,"cmps":{
        "panel":{"p":"alarm_control_panel","uniq_id":"alarm","cmd_t":"alarm/set","stat_t":"alarm/state","code":"open sesame",
        "cmd_tpl":"{\"action\":{{ action | tojson }},\"code\":{{ code | tojson }}}"}}});
    device.publish("homeassistant/device/alarm/config", &cfg.to_string(), true).await;
    device.publish("alarm/state", "disarmed", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "alarm")
            && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "disarmed")
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "alarm discovery did not reach the host");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let state = server.runewatt.states.get(&id).unwrap();
    assert_eq!(state.attributes["supported_features"], 63);
    assert_eq!(state.attributes["code_format"], "text");
    assert!(!serde_json::to_string(&state.attributes).unwrap().contains("open sesame"));
    let services = client.ok(json!({"type":"get_services"})).await;
    for service in [
        "alarm_disarm",
        "alarm_arm_home",
        "alarm_arm_away",
        "alarm_arm_night",
        "alarm_arm_vacation",
        "alarm_arm_custom_bypass",
        "alarm_trigger",
    ] {
        assert_eq!(services["alarm_control_panel"][service]["fields"]["code"]["selector"]["text"]["type"], "password");
    }
    for (target, data) in [
        (id.to_string(), json!({})),
        (id.to_string(), json!({"code":"wrong"})),
        ("all".into(), json!({"code":"open sesame"})),
    ] {
        let reply=client.cmd(json!({"type":"call_service","domain":"alarm_control_panel","service":"alarm_disarm","target":{"entity_id":target},"service_data":data})).await;
        assert_eq!(reply["success"], false);
        assert!(!reply.to_string().contains("open sesame"));
    }
    for (service, expected) in [
        ("alarm_arm_home", "ARM_HOME"),
        ("alarm_arm_away", "ARM_AWAY"),
        ("alarm_arm_night", "ARM_NIGHT"),
        ("alarm_arm_vacation", "ARM_VACATION"),
        ("alarm_arm_custom_bypass", "ARM_CUSTOM_BYPASS"),
        ("alarm_trigger", "TRIGGER"),
        ("alarm_disarm", "DISARM"),
    ] {
        client.ok(json!({"type":"call_service","domain":"alarm_control_panel","service":service,"target":{"entity_id":id.to_string()},"service_data":{"code":"open sesame"}})).await;
        let (topic, payload, qos) = device.message_qos().await;
        assert_eq!((topic.as_str(), qos), ("alarm/set", 2));
        assert_eq!(serde_json::from_str::<Value>(&payload).unwrap(), json!({"action":expected,"code":"open sesame"}));
        assert_eq!(server.runewatt.states.get(&id).unwrap().state, "disarmed");
    }
    for state in ["arming", "armed_custom_bypass", "triggered", "disarming", "None"] {
        device.publish("alarm/state", state, false).await;
        let deadline = Instant::now() + Duration::from_secs(10);
        let expected = if state == "None" { "unknown" } else { state };
        while server.runewatt.states.get(&id).unwrap().state != expected {
            assert!(Instant::now() < deadline, "alarm report not received");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    cfg["cmps"]["panel"]["sup_feat"] = json!([]);
    cfg["cmps"]["panel"]["cod_dis_req"] = json!(false);
    device.publish("homeassistant/device/alarm/config", &cfg.to_string(), true).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while server
        .runewatt
        .states
        .get(&id)
        .unwrap()
        .attributes
        .get("supported_features")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        != 0
    {
        assert!(Instant::now() < deadline, "alarm features did not update");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let reply=client.cmd(json!({"type":"call_service","domain":"alarm_control_panel","service":"alarm_arm_home","target":{"entity_id":id.to_string()},"service_data":{"code":"open sesame"}})).await;
    assert_eq!(reply["success"], false);
    client.ok(json!({"type":"call_service","domain":"alarm_control_panel","service":"alarm_disarm","target":{"entity_id":id.to_string()},"service_data":{}})).await;
    let (_, payload, _) = device.message_qos().await;
    assert_eq!(serde_json::from_str::<Value>(&payload).unwrap(), json!({"action":"DISARM","code":null}));
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_lock_codes_latch_and_reports_work_through_the_production_host() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("door/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device
        .publish(
            "homeassistant/device/door/config",
            &json!({"dev":{"ids":["door"]},"o":{"name":"fixture"},"qos":2,"cmps":{
                "lock":{"p":"lock","uniq_id":"door","cmd_t":"door/set","stat_t":"door/state","pl_open":"RELEASE",
                    "cod_form":"^\\d{4}$","cmd_tpl":"{\"action\":{{ value | tojson }},\"code\":{{ code | tojson }}}"}
            }})
            .to_string(),
            true,
        )
        .await;
    device.publish("door/state", "LOCKED", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "door")
            && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "locked")
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "lock discovery/report did not reach the host");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["supported_features"], 1);
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["code_format"], r"^\d{4}$");
    let services = client.ok(json!({"type":"get_services"})).await;
    assert_eq!(services["lock"]["open"]["fields"]["code"]["selector"]["text"]["type"], "password");
    for (target, data) in
        [(id.to_string(), json!({"code":"123"})), (id.to_string(), json!({})), ("all".into(), json!({"code":"0123"}))]
    {
        let reply = client
            .cmd(json!({"type":"call_service","domain":"lock","service":"unlock",
            "target":{"entity_id":target},"service_data":data}))
            .await;
        assert_eq!(reply["success"], false, "invalid/missing codes or broad targets must not receive the code");
    }
    for (service, expected) in [("lock", "LOCK"), ("unlock", "UNLOCK"), ("open", "RELEASE")] {
        client
            .ok(json!({"type":"call_service","domain":"lock","service":service,
            "target":{"entity_id":id.to_string()},"service_data":{"code":"0123"}}))
            .await;
        let (topic, payload, qos) = device.message_qos().await;
        assert_eq!((topic.as_str(), qos), ("door/set", 2));
        assert_eq!(serde_json::from_str::<Value>(&payload).unwrap(), json!({"action":expected,"code":"0123"}));
        assert_eq!(server.runewatt.states.get(&id).unwrap().state, "locked");
    }
    for (payload, state) in [("OPENING", "opening"), ("OPEN", "open"), ("None", "unknown")] {
        device.publish("door/state", payload, false).await;
        let deadline = Instant::now() + Duration::from_secs(15);
        while server.runewatt.states.get(&id).unwrap().state != state {
            assert!(Instant::now() < deadline, "lock report did not reach {state}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_switches_and_buttons_reconcile_commands_reports_and_retained_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("controls/+/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/device/controls/config", &json!({"dev":{"ids":["controls"]},"o":{"name":"fixture"},"qos":2,"cmps":{
        "relay":{"p":"switch","uniq_id":"relay","cmd_t":"controls/relay/set","pl_on":true,"pl_off":false,"ret":true,
            "cmd_tpl":"{\"power\":{{ value }}}"},
        "reported":{"p":"switch","uniq_id":"reported","cmd_t":"controls/reported/set","stat_t":"controls/reported/state"},
        "restart":{"p":"button","uniq_id":"restart","cmd_t":"controls/restart/set","pl_prs":"REBOOT","ret":true}
    }}).to_string(), true).await;
    device.publish("controls/reported/state", "OFF", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let ids = loop {
        let ids: std::collections::BTreeMap<_, _> = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .filter(|e| {
                e.platform == "runewatt.mqtt" && ["relay", "reported", "restart"].contains(&e.unique_id.as_str())
            })
            .map(|e| (e.unique_id, e.entity_id))
            .collect();
        if ids.len() == 3
            && ids.values().all(|id| server.runewatt.states.get(id).is_some())
            && server.runewatt.states.get(&ids["reported"]).unwrap().state == "off"
        {
            break ids;
        }
        assert!(Instant::now() < deadline, "switch/button discovery did not reach the host");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(server.runewatt.states.get(&ids["relay"]).unwrap().state, "off");
    assert_eq!(server.runewatt.states.get(&ids["relay"]).unwrap().attributes["assumed_state"], true);
    assert_eq!(server.runewatt.states.get(&ids["restart"]).unwrap().state, "unknown");
    for (domain, service, key, expected) in [
        ("switch", "toggle", "relay", r#"{"power":true}"#),
        ("switch", "turn_on", "reported", "ON"),
        ("button", "press", "restart", "REBOOT"),
    ] {
        let bad = client
            .cmd(json!({"type":"call_service","domain":domain,"service":service,
            "target":{"entity_id":ids[key].to_string()},"service_data":{"surprise":true}}))
            .await;
        assert_eq!(bad["success"], false);
        client
            .ok(json!({"type":"call_service","domain":domain,"service":service,
            "target":{"entity_id":ids[key].to_string()},"service_data":{}}))
            .await;
        let (topic, payload, qos) = device.message_qos().await;
        assert_eq!((topic, payload, qos), (format!("controls/{key}/set"), expected.into(), 2));
    }
    assert_eq!(server.runewatt.states.get(&ids["relay"]).unwrap().state, "on");
    assert_eq!(server.runewatt.states.get(&ids["reported"]).unwrap().state, "off", "wait for the physical report");
    let pressed = server.runewatt.states.get(&ids["restart"]).unwrap().state.clone();
    assert!(chrono::DateTime::parse_from_rfc3339(&pressed).is_ok());
    for (payload, state) in [("ON", "on"), ("None", "unknown"), ("OFF", "off")] {
        device.publish("controls/reported/state", payload, false).await;
        let deadline = Instant::now() + Duration::from_secs(15);
        while server.runewatt.states.get(&ids["reported"]).unwrap().state != state {
            assert!(Instant::now() < deadline, "switch report did not reach {state}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    // A new subscriber must receive only commands whose discovery requested retention.
    drop(device);
    let (mut late, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    late.subscribe_qos("controls/+/set", 2).await;
    let mut retained = vec![late.message_qos().await, late.message_qos().await];
    retained.sort();
    assert_eq!(
        retained,
        vec![
            ("controls/relay/set".into(), r#"{"power":true}"#.into(), 2),
            ("controls/restart/set".into(), "REBOOT".into(), 2)
        ]
    );
    client
        .ok(json!({"type":"call_service","domain":"button","service":"press",
        "target":{"entity_id":ids["restart"].to_string()},"service_data":{}}))
        .await;
    assert_eq!(late.message_qos().await, ("controls/restart/set".into(), "REBOOT".into(), 2));
    assert_ne!(server.runewatt.states.get(&ids["restart"]).unwrap().state, pressed);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_value_controls_validate_batches_and_retain_commands_through_the_production_host() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("values/+/+/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut expected_retained = vec![];
    let mut number_id = String::new();
    for (domain, service, a_cfg, z_cfg, bad, good, value) in [
        (
            "number",
            "set_value",
            json!({"min":0,"max":10,"step":0.5}),
            json!({"min":0,"max":1,"step":0.5}),
            json!({"value":2.5}),
            json!({"value":0.5}),
            "0.5",
        ),
        (
            "select",
            "select_option",
            json!({"ops":["Quiet","Fast"]}),
            json!({"ops":["Quiet"]}),
            json!({"option":"Fast"}),
            json!({"option":"Quiet"}),
            "Quiet",
        ),
        (
            "text",
            "set_value",
            json!({"max":12}),
            json!({"max":3}),
            json!({"value":"too long"}),
            json!({"value":" x "}),
            " x ",
        ),
    ] {
        for (name, mut cfg) in [("a", a_cfg), ("z", z_cfg)] {
            cfg["uniq_id"] = json!(format!("{domain}_{name}"));
            cfg["cmd_t"] = json!(format!("values/{domain}/{name}/set"));
            cfg["cmd_tpl"] = json!("{\"value\":{{ value | tojson }}}");
            cfg["qos"] = json!(2);
            cfg["ret"] = json!(name == "a");
            if name == "z" {
                cfg["stat_t"] = json!(format!("values/{domain}/z/state"));
            }
            device.publish(&format!("homeassistant/{domain}/{name}/config"), &cfg.to_string(), true).await;
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        let ids = loop {
            let ids: std::collections::BTreeMap<_, _> = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .filter(|e| {
                    e.platform == "runewatt.mqtt"
                        && [format!("{domain}_a"), format!("{domain}_z")].contains(&e.unique_id)
                })
                .map(|e| (e.unique_id, e.entity_id))
                .collect();
            if ids.len() == 2 && ids.values().all(|id| server.runewatt.states.get(id).is_some()) {
                break ids;
            }
            assert!(Instant::now() < deadline, "{domain} controls were not discovered");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let a = ids[&format!("{domain}_a")].to_string();
        let z = ids[&format!("{domain}_z")].to_string();
        if domain == "number" {
            number_id = a.clone();
        }
        let reply = client
            .cmd(json!({"type":"call_service","domain":domain,"service":service,
            "target":{"entity_id":[a,z]},"service_data":bad}))
            .await;
        assert_eq!(reply["success"], false);
        for id in ids.values() {
            assert_eq!(server.runewatt.states.get(id).unwrap().state, "unknown");
        }
        client
            .ok(json!({"type":"call_service","domain":domain,"service":service,
            "target":{"entity_id":[a,z]},"service_data":good}))
            .await;
        let payload = json!({"value":value}).to_string();
        for name in ["a", "z"] {
            assert_eq!(
                device.message_qos().await,
                (format!("values/{domain}/{name}/set"), payload.clone(), 2),
                "invalid batch must not leave a partially sent command in the queue"
            );
        }
        assert_eq!(server.runewatt.states.get(&ids[&format!("{domain}_a")]).unwrap().state, value);
        assert_eq!(server.runewatt.states.get(&ids[&format!("{domain}_z")]).unwrap().state, "unknown");
        device.publish(&format!("values/{domain}/z/state"), value, false).await;
        let deadline = Instant::now() + Duration::from_secs(15);
        while server.runewatt.states.get(&ids[&format!("{domain}_z")]).unwrap().state != value {
            assert!(Instant::now() < deadline, "{domain} state report was not applied");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        expected_retained.push((format!("values/{domain}/a/set"), payload, 2));
    }
    drop(device);
    let (mut late, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    late.subscribe_qos("values/+/+/set", 2).await;
    let mut retained = vec![late.message_qos().await, late.message_qos().await, late.message_qos().await];
    retained.sort();
    expected_retained.sort();
    assert_eq!(retained, expected_retained);
    client
        .ok(json!({"type":"call_service","domain":"number","service":"set_value",
        "target":{"entity_id":number_id},"service_data":{"value":1}}))
        .await;
    assert_eq!(
        late.message_qos().await,
        ("values/number/a/set".into(), r#"{"value":"1"}"#.into(), 2),
        "no commands from the non-retained targets should have replayed"
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_temporal_controls_use_home_timezone_and_reported_state() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("clock/set/#", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    server.runewatt.config.write().time_zone = "America/New_York".into();
    device.publish("homeassistant/device/clock/config",&json!({"dev":{"ids":"clock"},"o":{"name":"fixture"},"cmps":{
        "date":{"p":"date","uniq_id":"date","cmd_t":"clock/set/date","stat_t":"clock/date","qos":2},
        "time":{"p":"time","uniq_id":"time","cmd_t":"clock/set/time","stat_t":"clock/time","qos":2},
        "datetime":{"p":"datetime","uniq_id":"datetime","cmd_t":"clock/set/datetime","stat_t":"clock/datetime","tz":"America/New_York","qos":2}
    }}).to_string(),true).await;
    for (topic, value) in
        [("clock/date", "2028-02-29"), ("clock/time", "07:30"), ("clock/datetime", "2026-07-01T12:00")]
    {
        device.publish(topic, value, true).await;
    }
    let mut ids = std::collections::BTreeMap::new();
    for (domain, expected) in [("date", "2028-02-29"), ("time", "07:30:00"), ("datetime", "2026-07-01T16:00:00Z")] {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(entry) = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == domain)
                && server.runewatt.states.get(&entry.entity_id).is_some_and(|s| s.state == expected)
            {
                ids.insert(domain, entry.entity_id);
                break;
            }
            assert!(Instant::now() < deadline, "{domain} discovery did not arrive");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    let services = client.ok(json!({"type":"get_services"})).await;
    for (domain, input, wire) in [
        ("date", "2028-03-01", "2028-03-01"),
        ("time", "08:45", "08:45:00"),
        ("datetime", "2026-07-02T12:00", "2026-07-02T12:00:00-04:00"),
    ] {
        assert_eq!(services[domain]["set_value"]["fields"][domain]["required"], true);
        let old = server.runewatt.states.get(&ids[domain]).unwrap().state.clone();
        client.ok(json!({"type":"call_service","domain":domain,"service":"set_value","target":{"entity_id":ids[domain]},"service_data":{domain:input}})).await;
        let (topic, payload, qos) = device.message_qos().await;
        assert_eq!(topic, format!("clock/set/{domain}"));
        assert_eq!(payload, wire);
        assert_eq!(qos, 2);
        assert_eq!(server.runewatt.states.get(&ids[domain]).unwrap().state, old);
    }
    for value in ["2026-03-08T02:30", "2026-11-01T01:30", "2026-02-30T12:00"] {
        assert_eq!(client.cmd(json!({"type":"call_service","domain":"datetime","service":"set_value","target":{"entity_id":ids["datetime"]},"service_data":{"datetime":value}})).await["success"],false);
    }
    client.ok(json!({"type":"call_service","domain":"datetime","service":"set_value","target":{"entity_id":ids["datetime"]},"service_data":{"datetime":"2026-11-01T01:30:00-05:00"}})).await;
    let (_, payload, _) = device.message_qos().await;
    assert_eq!(payload, "2026-11-01T01:30:00-05:00");
    let user = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap().user.id;
    let (_, token) = server
        .auth
        .create_token_with(
            &user,
            "reader",
            &runewatt_api::scope::ScopeSet::parse_all(&["states:read:*"]).unwrap(),
            runewatt_api::auth::TokenKind::User,
            None,
        )
        .unwrap();
    let mut reader = Client::connect_token(&server, &token).await;
    assert_eq!(reader.cmd(json!({"type":"call_service","domain":"date","service":"set_value","target":{"entity_id":ids["date"]},"service_data":{"date":"2028-03-01"}})).await["success"],false);
    assert!(tokio::time::timeout(Duration::from_millis(150), device.message_qos()).await.is_err());
    device.publish("clock/datetime", "2026-07-02T12:00", false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.runewatt.states.get(&ids["datetime"]).unwrap().state != "2026-07-02T16:00:00Z" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_scenes_and_notifications_route_and_restore_without_replaying() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("actions/set/#", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device
        .publish(
            "homeassistant/device/actions/config",
            &json!({"dev":{"ids":"actions"},"o":{"name":"fixture"},"cmps":{
                "scene":{"p":"scene","uniq_id":"movie","cmd_t":"actions/set/scene","pl_on":"MOVIE","qos":2},
                "notify":{"p":"notify","uniq_id":"display","cmd_t":"actions/set/notify","qos":2}
            }})
            .to_string(),
            true,
        )
        .await;
    let mut ids = std::collections::BTreeMap::new();
    for (domain, uid) in [("scene", "movie"), ("notify", "display")] {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(e) = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == uid)
                && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "unknown")
            {
                ids.insert(domain, e.entity_id);
                break;
            }
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    let services = client.ok(json!({"type":"get_services"})).await;
    assert!(services["scene"].get("apply").is_some());
    assert!(services["notify"].get("runewatt").is_some());
    assert_eq!(services["notify"]["send_message"]["fields"]["message"]["required"], true);
    for (domain, service, data, wire) in [
        ("scene", "turn_on", json!({}), "MOVIE"),
        ("notify", "send_message", json!({"message":"  hello 🌍\n  "}), "  hello 🌍\n  "),
    ] {
        client.ok(json!({"type":"call_service","domain":domain,"service":service,"target":{"entity_id":ids[domain]},"service_data":data})).await;
        let (topic, payload, qos) = device.message_qos().await;
        assert_eq!(topic, format!("actions/set/{domain}"));
        assert_eq!(payload, wire);
        assert_eq!(qos, 2);
        assert!(server.runewatt.states.get(&ids[domain]).unwrap().state.ends_with('Z'));
    }
    for data in [json!({"message":"hi","title":"Unsupported"}), json!({"message":""})] {
        assert_eq!(client.cmd(json!({"type":"call_service","domain":"notify","service":"send_message","target":{"entity_id":ids["notify"]},"service_data":data})).await["success"],false);
    }
    let user = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap().user.id;
    let (_, token) = server
        .auth
        .create_token_with(
            &user,
            "reader",
            &runewatt_api::scope::ScopeSet::parse_all(&["states:read:*"]).unwrap(),
            runewatt_api::auth::TokenKind::User,
            None,
        )
        .unwrap();
    let mut reader = Client::connect_token(&server, &token).await;
    for (domain, service, data) in
        [("scene", "turn_on", json!({})), ("notify", "send_message", json!({"message":"no"}))]
    {
        assert_eq!(reader.cmd(json!({"type":"call_service","domain":domain,"service":service,"target":{"entity_id":ids[domain]},"service_data":data})).await["success"],false);
    }
    let before: Vec<_> =
        ids.values().map(|id| (id.clone(), server.runewatt.states.get(id).unwrap().state.clone())).collect();
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while before.iter().any(|(id, state)| server.runewatt.states.get(id).is_none_or(|s| s.state != *state)) {
        assert!(Instant::now() < deadline, "action timestamps did not restore");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(tokio::time::timeout(Duration::from_millis(200), device.message_qos()).await.is_err());
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_mowers_route_supported_actions_and_restore_only_estimates() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("mower/set/#", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;

    device.publish("homeassistant/device/mowers/config", &json!({"dev":{"ids":"mowers"},"o":{"name":"fixture"},"cmps":{
        "reported":{"p":"lawn_mower","uniq_id":"reported","act_stat_t":"mower/activity","qos":2,
        "strt_mw_cmd_t":"mower/set/start","pause_cmd_t":"mower/set/pause","dock_cmd_t":"mower/set/dock","stop_cmd_t":"mower/set/stop"},
        "estimated":{"p":"lawn_mower","uniq_id":"estimated","strt_mw_cmd_t":"mower/set/estimated","qos":2},
        "readonly":{"p":"lawn_mower","uniq_id":"readonly","act_stat_t":"mower/readonly"}
    }}).to_string(),true).await;
    let mut ids = std::collections::BTreeMap::new();
    for uid in ["reported", "estimated", "readonly"] {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(e) = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == uid)
                && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "unknown")
            {
                ids.insert(uid, e.entity_id);
                break;
            }
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    let services = client.ok(json!({"type":"get_services"})).await;
    for name in ["start_mowing", "pause", "dock", "stop"] {
        assert!(services["lawn_mower"].get(name).is_some());
    }
    assert_eq!(server.runewatt.states.get(&ids["reported"]).unwrap().attributes["supported_features"], 15);
    assert_eq!(
        server
            .runewatt
            .states
            .get(&ids["readonly"])
            .unwrap()
            .attributes
            .get("supported_features")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        0
    );
    device.publish("mower/activity", "idle", false).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.runewatt.states.get(&ids["reported"]).unwrap().state != "idle" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    for (action, topic) in [("start_mowing", "start"), ("pause", "pause"), ("dock", "dock"), ("stop", "stop")] {
        client.ok(json!({"type":"call_service","domain":"lawn_mower","service":action,"target":{"entity_id":ids["reported"]}})).await;
        let (wire, payload, qos) = device.message_qos().await;
        assert_eq!(wire, format!("mower/set/{topic}"));
        assert_eq!(payload, action);
        assert_eq!(qos, 2);
        assert_eq!(
            server.runewatt.states.get(&ids["reported"]).unwrap().state,
            "idle",
            "reported state stays authoritative"
        );
    }
    for (target, data) in
        [(json!([ids["reported"], ids["readonly"]]), json!({})), (json!(ids["reported"]), json!({"speed":2}))]
    {
        assert_eq!(client.cmd(json!({"type":"call_service","domain":"lawn_mower","service":"start_mowing","target":{"entity_id":target},"service_data":data})).await["success"],false);
    }
    let user = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap().user.id;
    let (_, token) = server
        .auth
        .create_token_with(
            &user,
            "reader",
            &runewatt_api::scope::ScopeSet::parse_all(&["states:read:*"]).unwrap(),
            runewatt_api::auth::TokenKind::User,
            None,
        )
        .unwrap();
    let mut reader = Client::connect_token(&server, &token).await;
    assert_eq!(reader.cmd(json!({"type":"call_service","domain":"lawn_mower","service":"start_mowing","target":{"entity_id":ids["estimated"]}})).await["success"],false);
    assert!(tokio::time::timeout(Duration::from_millis(200), device.message_qos()).await.is_err());
    client.ok(json!({"type":"call_service","domain":"lawn_mower","service":"start_mowing","target":{"entity_id":ids["estimated"]}})).await;
    let (topic, payload, qos) = device.message_qos().await;
    assert_eq!(topic, "mower/set/estimated");
    assert_eq!(payload, "start_mowing");
    assert_eq!(qos, 2);
    assert_eq!(server.runewatt.states.get(&ids["estimated"]).unwrap().state, "mowing");
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server.runewatt.states.get(&ids["estimated"]).is_none_or(|s| s.state != "mowing")
        || server.runewatt.states.get(&ids["reported"]).is_none_or(|s| s.state != "unknown")
    {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(server.runewatt.states.get(&ids["estimated"]).unwrap().attributes["assumed_state"], true);
    assert!(tokio::time::timeout(Duration::from_millis(200), device.message_qos()).await.is_err());
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_tag_readers_trigger_native_automations_without_retained_replay() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut scans = server.runewatt.bus.subscribe(Some("tag_scanned"));
    device.publish("reader/scan", "kitchen", true).await;
    device.publish("homeassistant/device/reader/config",&json!({"dev":{"ids":"reader","name":"Reader"},"o":{"name":"fixture"},"cmps":{"scan":{"p":"tag","t":"reader/scan","qos":2}}}).to_string(),true).await;
    device.publish("homeassistant/tag/plain/config", r#"{"t":"plain/scan"}"#, true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let (id, reader) = loop {
        let entities: Vec<_> = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .filter(|e| {
                e.platform == "runewatt.mqtt"
                    && e.unique_id.starts_with("mqtt-tag-scanner:")
                    && server
                        .runewatt
                        .states
                        .get(&e.entity_id)
                        .is_some_and(|s| s.attributes.get("tag_scanner") == Some(&json!(true)))
            })
            .collect();
        if entities.len() == 2
            && let Some(e) = entities.iter().find(|e| e.device_id.is_some())
        {
            break (e.entity_id.clone(), e.device_id.clone().unwrap());
        }
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert!(tokio::time::timeout(Duration::from_millis(150), scans.recv()).await.is_err());
    let saved:Value=reqwest::Client::new().put(format!("http://{}/api/runewatt/automations/tag_reader",server.local_addr))
        .bearer_auth(server.initial_token.as_ref().unwrap()).json(&json!({"alias":"Tag reader","mode":"parallel",
        "triggers":[{"trigger":"tag","tag_id":"kitchen","device_id":reader}],
        "actions":[{"event":"tag_observed","event_data":{"tag":"{{ trigger.tag_id }}","reader":"{{ trigger.device_id }}"}}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(saved["live"], true, "{saved}");
    let mut observed = server.runewatt.bus.subscribe(Some("tag_observed"));
    for _ in 0..3 {
        device.publish("reader/scan", "  kitchen  ", false).await;
        let scan = tokio::time::timeout(Duration::from_secs(5), scans.recv()).await.unwrap().unwrap();
        assert_eq!(scan.data["device_id"], reader);
        assert_eq!(scan.data["entity_id"], id.as_str());
        let action = tokio::time::timeout(Duration::from_secs(5), observed.recv()).await.unwrap().unwrap();
        assert_eq!(action.data["tag"], "kitchen");
        assert_eq!(action.data["reader"], reader);
    }
    device.publish("plain/scan", "kitchen", false).await;
    let plain = tokio::time::timeout(Duration::from_secs(5), scans.recv()).await.unwrap().unwrap();
    assert!(plain.data["device_id"].is_null());
    assert!(tokio::time::timeout(Duration::from_millis(150), observed.recv()).await.is_err());
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server.runewatt.states.get(&id).is_none_or(|s| s.state != "unknown") {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(tokio::time::timeout(Duration::from_millis(200), scans.recv()).await.is_err());
    assert!(tokio::time::timeout(Duration::from_millis(100), observed.recv()).await.is_err());
    device.publish("reader/scan", "kitchen", false).await;
    assert!(tokio::time::timeout(Duration::from_secs(5), observed.recv()).await.unwrap().is_some());
    scans.recv().await.unwrap();
    device.publish("homeassistant/device/reader/config", "", true).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.runewatt.states.get(&id).is_some() {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    device.publish("reader/scan", "kitchen", false).await;
    assert!(tokio::time::timeout(Duration::from_millis(200), scans.recv()).await.is_err());
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_updates_route_install_and_restore_skip_without_replay() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("firmware/install", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/device/firmware/config",&json!({"dev":{"ids":"firmware"},"o":{"name":"fixture"},"cmps":{
        "update":{"p":"update","uniq_id":"firmware","stat_t":"firmware/state","qos":2,"cmd_t":"firmware/install","pl_inst":"UPDATE"},
        "readonly":{"p":"update","uniq_id":"readonly","stat_t":"firmware/state"}
    }}).to_string(),true).await;
    device.publish("firmware/state", r#"{"installed_version":"1.0.0","latest_version":"1.1.0"}"#, true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut ids = std::collections::BTreeMap::new();
    loop {
        for e in server.runewatt.registries.entities.list() {
            if e.platform == "runewatt.mqtt"
                && matches!(e.unique_id.as_str(), "firmware" | "readonly")
                && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "on")
            {
                ids.insert(e.unique_id.clone(), e.entity_id);
            }
        }
        if ids.len() == 2 {
            break;
        }
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let services = client.ok(json!({"type":"get_services"})).await;
    for action in ["install", "skip", "clear_skipped"] {
        assert!(services["update"].get(action).is_some());
    }
    for (targets, data) in [
        (json!([ids["firmware"], ids["readonly"]]), json!({})),
        (json!(ids["firmware"]), json!({"backup":true})),
        (json!(ids["firmware"]), json!({"version":"1.1.0"})),
    ] {
        assert_eq!(client.cmd(json!({"type":"call_service","domain":"update","service":"install","target":{"entity_id":targets},"service_data":data})).await["success"],false);
    }
    let user = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap().user.id;
    let (_, token) = server
        .auth
        .create_token_with(
            &user,
            "reader",
            &runewatt_api::scope::ScopeSet::parse_all(&["states:read:*"]).unwrap(),
            runewatt_api::auth::TokenKind::User,
            None,
        )
        .unwrap();
    let mut reader = Client::connect_token(&server, &token).await;
    assert_eq!(reader.cmd(json!({"type":"call_service","domain":"update","service":"install","target":{"entity_id":ids["firmware"]}})).await["success"],false);
    assert!(tokio::time::timeout(Duration::from_millis(200), device.message_qos()).await.is_err());
    client
        .ok(json!({"type":"call_service","domain":"update","service":"skip","target":{"entity_id":ids["firmware"]}}))
        .await;
    assert_eq!(server.runewatt.states.get(&ids["firmware"]).unwrap().state, "off");
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server
        .runewatt
        .states
        .get(&ids["firmware"])
        .is_none_or(|s| s.state != "off" || s.attributes.get("skipped_version") != Some(&json!("1.1.0")))
    {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(tokio::time::timeout(Duration::from_millis(200), device.message_qos()).await.is_err());
    client.ok(json!({"type":"call_service","domain":"update","service":"clear_skipped","target":{"entity_id":ids["firmware"]}})).await;
    assert_eq!(server.runewatt.states.get(&ids["firmware"]).unwrap().state, "on");
    client
        .ok(json!({"type":"call_service","domain":"update","service":"install","target":{"entity_id":ids["firmware"]}}))
        .await;
    let (topic, payload, qos) = device.message_qos().await;
    assert_eq!(topic, "firmware/install");
    assert_eq!(payload, "UPDATE");
    assert_eq!(qos, 2);
    assert_eq!(server.runewatt.states.get(&ids["firmware"]).unwrap().attributes["in_progress"], false);
    device.publish("firmware/state", r#"{"update_percentage":25}"#, false).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.runewatt.states.get(&ids["firmware"]).unwrap().attributes.get("update_percentage") != Some(&json!(25))
    {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(client.cmd(json!({"type":"call_service","domain":"update","service":"install","target":{"entity_id":ids["firmware"]}})).await["success"],false);
    device.publish("firmware/state", r#"{"installed_version":"1.1.0","update_percentage":null}"#, false).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.runewatt.states.get(&ids["firmware"]).unwrap().state != "off" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(tokio::time::timeout(Duration::from_millis(200), device.message_qos()).await.is_err());
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_infrared_sends_signed_codes_and_receives_live_signals_without_replay() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("ir/send", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut events = server.runewatt.bus.subscribe(Some("mqtt_client_infrared"));
    let signal = r#"{"timings":[9000,-4500,562],"modulation":38000}"#;
    device.publish("ir/receive", signal, true).await;
    device
        .publish(
            "homeassistant/device/infrared/config",
            &json!({"dev":{"ids":"infrared"},"o":{"name":"fixture"},"cmps":{
                "tx":{"p":"infrared","uniq_id":"emitter","schema":"emitter","cmd_t":"ir/send","qos":2},
                "rx":{"p":"infrared","uniq_id":"receiver","schema":"receiver","stat_t":"ir/receive","qos":2}
            }})
            .to_string(),
            true,
        )
        .await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut ids = std::collections::BTreeMap::new();
    loop {
        for e in server.runewatt.registries.entities.list() {
            if e.platform == "runewatt.mqtt"
                && matches!(e.unique_id.as_str(), "emitter" | "receiver")
                && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "unknown")
            {
                ids.insert(e.unique_id.clone(), e.entity_id);
            }
        }
        if ids.len() == 2 {
            break;
        }
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(tokio::time::timeout(Duration::from_millis(200), events.recv()).await.is_err());
    let services = client.ok(json!({"type":"get_services"})).await;
    assert!(services["infrared"].get("send_command").is_some());
    assert!(services["infrared"].get("get_signal").is_some());
    for _ in 0..3 {
        device.publish("ir/receive", signal, false).await;
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap();
        assert_eq!(event.data["timings"], json!([9000, -4500, 562]));
        assert_eq!(event.data["entity_id"], ids["receiver"].as_str());
    }
    let large: Vec<i64> = (0..4096).map(|i| if i % 2 == 0 { 100 } else { -200 }).collect();
    device.publish("ir/receive", &json!({"timings":large,"modulation":null}).to_string(), false).await;
    let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap();
    assert_eq!(event.data["timings"], Value::Null);
    assert_eq!(event.data["timing_count"], 4096);
    assert_eq!(event.data["signal_id"].as_str().unwrap().len(), 64);
    let got=client.ok(json!({"type":"call_service","domain":"infrared","service":"get_signal","target":{"entity_id":ids["receiver"]},"return_response":true})).await;
    assert_eq!(got["response"]["timings"], json!(large));
    for target in [json!(ids["receiver"]), json!([ids["emitter"], ids["receiver"]])] {
        assert_eq!(client.cmd(json!({"type":"call_service","domain":"infrared","service":"send_command","target":{"entity_id":target},"service_data":{"code":"NEC:4:8"}})).await["success"],false);
    }
    let user = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap().user.id;
    let (_, token) = server
        .auth
        .create_token_with(
            &user,
            "reader",
            &runewatt_api::scope::ScopeSet::parse_all(&["states:read:*"]).unwrap(),
            runewatt_api::auth::TokenKind::User,
            None,
        )
        .unwrap();
    let mut reader = Client::connect_token(&server, &token).await;
    for service in ["send_command", "get_signal"] {
        assert_eq!(reader.cmd(json!({"type":"call_service","domain":"infrared","service":service,"target":{"entity_id":ids[if service=="send_command" {"emitter"} else {"receiver"}]},"service_data":{"code":"NEC:4:8"},"return_response":service=="get_signal"})).await["success"],false);
    }
    assert!(tokio::time::timeout(Duration::from_millis(200), device.message_qos()).await.is_err());
    client.ok(json!({"type":"call_service","domain":"infrared","service":"send_command","target":{"entity_id":ids["emitter"]},"service_data":{"code":"38000: +9000 -4500 +562 -40000"}})).await;
    let (topic, payload, qos) = device.message_qos().await;
    assert_eq!(topic, "ir/send");
    assert_eq!(qos, 2);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        json!({"timings":[9000,-4500,562,-40000],"modulation":38000,"repeat_count":0})
    );
    let tx_stamp = server.runewatt.states.get(&ids["emitter"]).unwrap().state.clone();
    let rx_stamp = server.runewatt.states.get(&ids["receiver"]).unwrap().state.clone();
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server.runewatt.states.get(&ids["emitter"]).is_none_or(|s| s.state != tx_stamp)
        || server.runewatt.states.get(&ids["receiver"]).is_none_or(|s| s.state != rx_stamp)
    {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(server.runewatt.states.get(&ids["receiver"]).unwrap().attributes["has_signal"], false);
    assert!(tokio::time::timeout(Duration::from_millis(200), events.recv()).await.is_err());
    assert!(tokio::time::timeout(Duration::from_millis(200), device.message_qos()).await.is_err());
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_images_cross_the_real_wasm_boundary_with_scoped_reads_and_private_urls() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.resize(130 * 1024, 0xff);
    device.publish_bytes("photo/raw", &bytes, true).await;
    device.publish("photo/url", "http://127.0.0.1:1/photo?token=private", true).await;
    device
        .publish(
            "homeassistant/device/photos/config",
            &json!({"dev":{"ids":"photos"},"o":{"name":"fixture"},"cmps":{
                "raw":{"p":"image","uniq_id":"raw","img_t":"photo/raw","cont_type":"image/png","qos":2},
                "url":{"p":"image","uniq_id":"url","url_t":"photo/url"}
            }})
            .to_string(),
            true,
        )
        .await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut ids = std::collections::BTreeMap::new();
    loop {
        for e in server.runewatt.registries.entities.list() {
            if e.platform == "runewatt.mqtt"
                && matches!(e.unique_id.as_str(), "raw" | "url")
                && server
                    .runewatt
                    .states
                    .get(&e.entity_id)
                    .is_some_and(|s| s.attributes.get("has_image") == Some(&json!(true)))
            {
                ids.insert(e.unique_id.clone(), e.entity_id);
            }
        }
        if ids.len() == 2 {
            break;
        }
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let user = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap().user.id;
    let (_, token) = server
        .auth
        .create_token_with(
            &user,
            "image reader",
            &runewatt_api::scope::ScopeSet::parse_all(&[&format!("states:read:{}", ids["raw"])]).unwrap(),
            runewatt_api::auth::TokenKind::User,
            None,
        )
        .unwrap();
    let mut reader = Client::connect_token(&server, &token).await;
    let got = reader.ok(json!({"type":"runewatt/image/read","entity_id":ids["raw"]})).await;
    assert_eq!(got["url"], format!("data:image/png;base64,{}", STANDARD.encode(&bytes)));
    assert_eq!(reader.cmd(json!({"type":"runewatt/image/read","entity_id":ids["url"]})).await["success"], false);
    let denied = client.cmd(json!({"type":"runewatt/image/read","entity_id":ids["url"]})).await;
    assert_eq!(denied["error"]["code"], "unauthorized");
    assert!(!denied.to_string().contains("private"));
    let states = reader.ok(json!({"type":"get_states"})).await;
    assert!(states.to_string().len() < 4096);
    assert!(!states.to_string().contains("private"));
    assert_eq!(client.cmd(json!({"type":"call_service","domain":"image","service":"content_source","target":{"entity_id":ids["url"]},"return_response":true})).await["success"],false);
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    assert_eq!(reader.cmd(json!({"type":"runewatt/image/read","entity_id":ids["raw"]})).await["success"], false);
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server.runewatt.states.get(&ids["raw"]).is_none_or(|s| s.attributes.get("has_image") != Some(&json!(true))) {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(reader.ok(json!({"type":"runewatt/image/read","entity_id":ids["raw"]})).await["url"], got["url"]);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_camera_snapshots_use_real_frames_scoped_tokens_and_retained_restart() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let png = include_bytes!("../../../web/public/icon-192.png");
    let jpeg = include_bytes!("../../../web/public/demo/camera-front-door.jpg");
    device.publish_bytes("cam/frame", png, true).await;
    device
        .publish("homeassistant/camera/porch/config", &json!({"uniq_id":"porch","t":"cam/frame"}).to_string(), true)
        .await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server.runewatt.registries.entities.list().into_iter().find(|e| {
            e.platform == "runewatt.mqtt"
                && e.unique_id == "porch"
                && server.runewatt.states.get(&e.entity_id).is_some_and(|s| s.state == "idle")
        }) {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let user = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap().user.id;
    let (record, token) = server
        .auth
        .create_token_with(
            &user,
            "camera reader",
            &runewatt_api::scope::ScopeSet::parse_all(&[&format!("states:read:{id}")]).unwrap(),
            runewatt_api::auth::TokenKind::User,
            None,
        )
        .unwrap();
    let mut reader = Client::connect_token(&server, &token).await;
    let session = reader.ok(json!({"type":"runewatt/camera/stream","entity_id":id})).await;
    assert_eq!(session["snapshot_only"], true);
    assert_eq!(session["webrtc"], false);
    let path = session["snapshot_path"].as_str().unwrap();
    let url = format!("http://{}{path}", server.local_addr);
    let http = reqwest::Client::new();
    let picture = http.get(&url).send().await.unwrap();
    assert_eq!(picture.status(), 200);
    assert_eq!(picture.headers()["content-type"], "image/png");
    assert_eq!(picture.bytes().await.unwrap().as_ref(), png);
    let wrong = url.replace(id.as_str(), "camera.other");
    assert_eq!(http.get(wrong).send().await.unwrap().status(), 401);
    assert_eq!(
        http.get(format!("http://{}/api/camera_proxy/{id}", server.local_addr)).send().await.unwrap().status(),
        401
    );
    assert_eq!(client.cmd(json!({"type":"call_service","domain":"camera","service":"content_source","target":{"entity_id":id},"return_response":true})).await["success"],false);
    assert_eq!(reader.cmd(json!({"type":"runewatt/image/read","entity_id":id})).await["success"], false);
    assert!(server.cameras.watch(id.as_str()).is_err());
    // Changing encoding requires a new frame; base64 is decoded, not served as text.
    device
        .publish(
            "homeassistant/camera/porch/config",
            &json!({"uniq_id":"porch","t":"cam/encoded","img_e":"b64"}).to_string(),
            true,
        )
        .await;
    device.publish("cam/encoded", &STANDARD.encode(jpeg), true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server.runewatt.states.get(&id).is_none_or(|s| s.attributes.get("content_type") != Some(&json!("image/jpeg")))
    {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let picture = http.get(&url).send().await.unwrap();
    assert_eq!(picture.status(), 200);
    assert_eq!(picture.headers()["content-type"], "image/jpeg");
    assert_eq!(picture.bytes().await.unwrap().as_ref(), jpeg);
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    assert!(!http.get(&url).send().await.unwrap().status().is_success());
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server.runewatt.states.get(&id).is_none_or(|s| s.attributes.get("has_image") != Some(&json!(true))) {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(http.get(&url).send().await.unwrap().bytes().await.unwrap().as_ref(), jpeg);
    server.auth.revoke(&record.id).unwrap();
    assert_eq!(http.get(&url).send().await.unwrap().status(), 401);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_template_lights_use_custom_payloads_through_the_production_broker() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("custom/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device.publish("homeassistant/light/custom/config", &json!({"schema":"template","uniq_id":"custom",
        "cmd_t":"custom/set","stat_t":"custom/state","qos":2,"ret":true,
        "stat_tpl":"{{ value_json.power }}","bri_tpl":"{{ value_json.level }}",
        "r_tpl":"{{ value_json.r }}","g_tpl":"{{ value_json.g }}","b_tpl":"{{ value_json.b }}",
        "cmd_on_tpl":"ON{% if brightness is defined %}:{{ brightness }}{% endif %}{% if red is defined %}:{{ red }},{{ green }},{{ blue }}{% endif %}","cmd_off_tpl":"OFF"
    }).to_string(),true).await;
    device.publish("custom/state", r#"{"power":"on","level":40}"#, true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "custom")
            && server
                .runewatt
                .states
                .get(&e.entity_id)
                .is_some_and(|s| s.attributes.get("brightness") == Some(&json!(40)))
        {
            break e.entity_id;
        }
        assert!(Instant::now() < deadline, "template discovery/report did not reach production host");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    client
        .ok(json!({"type":"call_service","domain":"light","service":"turn_on",
        "target":{"entity_id":id},"service_data":{"brightness_pct":50}}))
        .await;
    assert_eq!(device.message_qos().await, ("custom/set".into(), "ON:128".into(), 2));
    assert_eq!(server.runewatt.states.get(&id).unwrap().attributes["brightness"], 40);
    client
        .ok(json!({"type":"call_service","domain":"light","service":"turn_on",
        "target":{"entity_id":id},"service_data":{"hs_color":[120,100]}}))
        .await;
    assert_eq!(device.message_qos().await, ("custom/set".into(), "ON:0,255,0".into(), 2));
    assert_eq!(
        client
            .cmd(json!({"type":"call_service","domain":"light","service":"turn_on",
        "target":{"entity_id":id},"service_data":{"brightness":999}}))
            .await["success"],
        false
    );
    assert!(tokio::time::timeout(Duration::from_millis(200), device.message_qos()).await.is_err());
    device.publish("custom/state", r#"{"level":128}"#, true).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    while server.runewatt.states.get(&id).unwrap().attributes["brightness"] != 128 {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(server.runewatt.states.get(&id).unwrap().state, "on");
    device.publish("custom/state", r#"{"power":"on","level":128}"#, true).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server
        .runewatt
        .states
        .get(&id)
        .is_none_or(|s| s.state != "on" || s.attributes.get("brightness") != Some(&json!(128)))
    {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    client.ok(json!({"type":"call_service","domain":"light","service":"turn_off","target":{"entity_id":id}})).await;
    assert_eq!(device.message_qos().await, ("custom/set".into(), "OFF".into(), 2));
    let (mut reader, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    reader.subscribe_qos("custom/set", 2).await;
    assert_eq!(reader.message_qos().await, ("custom/set".into(), "OFF".into(), 2));
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_group_members_use_real_entity_ids_and_keep_group_commands_scoped() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);

    device.subscribe_qos("group/set", 2).await;
    device.subscribe_qos("member/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut cfg = json!({"uniq_id":"all","name":"All lamps","cmd_t":"group/set","stat_t":"group/state",
        "group":["desk","future"],"qos":2,"ret":true});
    device.publish("homeassistant/switch/all/config", &cfg.to_string(), true).await;
    device.publish("group/state", "ON", true).await;
    device
        .publish(
            "homeassistant/switch/desk/config",
            &json!({"uniq_id":"desk","name":"Desk lamp","cmd_t":"member/set","stat_t":"member/state"}).to_string(),
            true,
        )
        .await;
    device.publish("member/state", "OFF", true).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let (group, member) =
        loop {
            let entities = server.runewatt.registries.entities.list();
            let group = entities.iter().find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "all");
            let member = entities.iter().find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "desk");
            if let (Some(group), Some(member)) = (group, member)
                && server.runewatt.states.get(&group.entity_id).is_some_and(|s| {
                    s.state == "on" && s.attributes.get("entity_id") == Some(&json!([member.entity_id]))
                })
            {
                break (group.entity_id.clone(), member.entity_id.clone());
            }
            assert!(Instant::now() < deadline, "group membership did not resolve");
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
    assert_eq!(server.runewatt.states.get(&group).unwrap().attributes["mqtt_group_unresolved"], 1);
    let user = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap().user.id;
    let (_, token) = server
        .auth
        .create_token_with(
            &user,
            "group control",
            &runewatt_api::scope::ScopeSet::parse_all(&[&format!("states:read:{group}"), "services:call:switch"])
                .unwrap(),
            runewatt_api::auth::TokenKind::User,
            None,
        )
        .unwrap();
    let mut scoped = Client::connect_token(&server, &token).await;
    scoped.ok(json!({"type":"call_service","domain":"switch","service":"turn_off","target":{"entity_id":group}})).await;
    assert_eq!(device.message_qos().await, ("group/set".into(), "OFF".into(), 2));
    assert!(tokio::time::timeout(Duration::from_millis(150), device.message_qos()).await.is_err());
    assert_eq!(
        scoped
            .cmd(json!({"type":"call_service","domain":"switch","service":"turn_on","target":{"entity_id":member}}))
            .await["success"],
        false
    );
    cfg["group"] = json!([]);
    device.publish("homeassistant/switch/all/config", &cfg.to_string(), true).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    while server.runewatt.states.get(&group).unwrap().attributes.get("entity_id") != Some(&json!([])) {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        server.runewatt.states.get(&group).unwrap().state,
        "on",
        "membership edit does not reset the reported group state"
    );
    cfg["group"] = json!(["desk"]);
    device.publish("homeassistant/switch/all/config", &cfg.to_string(), true).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while server
        .runewatt
        .states
        .get(&group)
        .is_none_or(|s| s.state != "on" || s.attributes.get("entity_id") != Some(&json!([member])))
    {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    device.publish("homeassistant/switch/desk/config", "", true).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    while server.runewatt.states.get(&group).unwrap().attributes.get("entity_id") != Some(&json!([])) {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(server.runewatt.states.get(&group).unwrap().attributes["mqtt_group_unresolved"], 1);
    server.shutdown().await.unwrap();
}

async fn start_saved_mqtt(dir: &std::path::Path) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}
async fn wait_mqtt_state(server: &Server, id: &str, expected: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if server.runewatt.states.get_str(id).is_some_and(|s| s.state == expected) {
            return;
        }
        assert!(
            Instant::now() < end,
            "{id} did not reach {expected}; last state: {:?}",
            server.runewatt.states.get_str(id).map(|s| s.state.clone())
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn mqtt_timed_cache(dir: &std::path::Path, prefix: &str) -> Value {
    // A new reader each time checks the actual durable file, not the running
    // server's in-memory storage cache. This fixture has one record per kind.
    let storage = plugins::storage::PluginStorage::new(dir.join("plugins/data"));
    let keys = storage.list("runewatt.mqtt", prefix).unwrap();
    assert_eq!(keys.len(), 1, "expected one persisted {prefix} reading");
    serde_json::from_slice(&storage.get("runewatt.mqtt", &keys[0]).unwrap().unwrap()).unwrap()
}

async fn wait_mqtt_timed_state(server: &Server, id: &str, expected: &str, phase: &str, due: Option<u64>) {
    let now_ms = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    // Allow the real timer to become due, plus the ordinary state-delivery
    // budget. Deadline identity is checked on disk rather than inferred from
    // a narrow wall-clock upper bound that also charges unrelated CI work.
    let end =
        Instant::now() + Duration::from_millis(due.unwrap_or(0).saturating_sub(now_ms())) + Duration::from_secs(20);
    let started = Instant::now();
    loop {
        let state = server.runewatt.states.get_str(id).map(|s| s.state.clone());
        if state.as_deref() == Some(expected) {
            assert!(due.is_none_or(|due| now_ms() >= due), "{phase}: {id} reached {expected} before {due:?}");
            eprintln!(
                "MQTT timed recovery {phase}: {id}={expected}, now={}, due={due:?}, wait={:?}",
                now_ms(),
                started.elapsed()
            );
            return;
        }
        assert!(
            Instant::now() < end,
            "MQTT timed recovery {phase}: {id} did not reach {expected}; last={state:?}, now={}, due={due:?}, wait={:?}",
            now_ms(),
            started.elapsed()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_timed_readings_recover_original_deadlines_from_disk_without_retained_state() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = start_saved_mqtt(dir.path()).await;
    let token = server.initial_token.clone().unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    let mut client = Client::connect_token(&server, &token).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let discovery = json!({
        "uniq_id":"persistent", "name":"Persistent meter", "stat_t":"meter/state", "exp_aft":45,
        "unit_of_meas":"kWh", "stat_cla":"total", "val_tpl":"{{ value_json.total }}",
        "lrst_val_tpl":"{{ value_json.reset }}"
    })
    .to_string();
    device.publish("homeassistant/sensor/persistent/config", &discovery, true).await;
    let end = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "persistent")
        {
            break e.entity_id.to_string();
        }
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    wait_mqtt_state(&server, &id, "unavailable").await;
    device
        .publish(
            "homeassistant/binary_sensor/persistent_motion/config",
            &json!({
                "uniq_id":"persistent-motion", "stat_t":"motion/state", "off_dly":30, "exp_aft":60,
                "pl_on":"active", "pl_off":"clear"
            })
            .to_string(),
            true,
        )
        .await;
    let end = Instant::now() + Duration::from_secs(20);
    let motion = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "persistent-motion")
        {
            break e.entity_id.to_string();
        }
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    wait_mqtt_state(&server, &motion, "unavailable").await;
    // Registration precedes the broker's SUBACK. Synchronize with the real
    // subscription before sending a deliberately unretained measurement.
    client.ok(json!({"type":"call_service","domain":"mqtt_client","service":"test_connection"})).await;
    device.publish("motion/state", "active", false).await;
    wait_mqtt_timed_state(&server, &motion, "on", "initial nonretained motion", None).await;
    device.publish("meter/state", r#"{"total":42,"reset":"2026-12-12T00:00:00Z"}"#, false).await;
    wait_mqtt_timed_state(&server, &id, "42", "initial nonretained meter", None).await;
    let binary_saved = mqtt_timed_cache(dir.path(), "mqtt-binary-v1:");
    let sensor_saved = mqtt_timed_cache(dir.path(), "mqtt-sensor-v1:");
    let off_at = binary_saved["off_at"].as_u64().unwrap();
    let binary_expires = binary_saved["expires_at"].as_u64().unwrap();
    let sensor_expires = sensor_saved["expires_at"].as_u64().unwrap();
    assert_eq!(off_at, binary_saved["received_at"].as_u64().unwrap() + 30_000);
    assert_eq!(binary_expires, binary_saved["received_at"].as_u64().unwrap() + 60_000);
    assert_eq!(sensor_expires, sensor_saved["received_at"].as_u64().unwrap() + 45_000);
    eprintln!("MQTT timed recovery before shutdown: binary={binary_saved}, sensor={sensor_saved}");
    server.shutdown().await.unwrap();
    // Deliberately exceed the old eight-second ON window while the server is
    // stopped. Startup load must not be mistaken for a fresh report or an
    // early OFF. Wider windows leave headroom for concurrent Wasm startup.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let server = start_saved_mqtt(dir.path()).await;
    let mut client = Client::connect_token(&server, &token).await;
    client.wait_status("runewatt.mqtt", "running").await;
    // Discovery is restored from the built-in broker's durable retained store.
    // Neither discovery nor the measurement is reannounced after restart, and
    // no device publisher is connected during recovery or expiry.
    wait_mqtt_timed_state(&server, &id, "42", "meter restored from disk", None).await;
    wait_mqtt_timed_state(&server, &motion, "on", "motion restored from disk", None).await;
    assert_eq!(
        mqtt_timed_cache(dir.path(), "mqtt-binary-v1:"),
        binary_saved,
        "restart must preserve motion's original report and both deadlines"
    );
    assert_eq!(
        mqtt_timed_cache(dir.path(), "mqtt-sensor-v1:"),
        sensor_saved,
        "restart must preserve the meter's original report and expiry"
    );
    wait_mqtt_timed_state(&server, &motion, "off", "original automatic OFF deadline", Some(off_at)).await;
    assert_eq!(
        mqtt_timed_cache(dir.path(), "mqtt-binary-v1:"),
        binary_saved,
        "automatic OFF must not renew the report or expiry"
    );
    assert_eq!(server.runewatt.states.get_str(&id).unwrap().attributes["last_reset"], "2026-12-12T00:00:00Z");
    wait_mqtt_timed_state(&server, &id, "unavailable", "original meter expiry", Some(sensor_expires)).await;
    wait_mqtt_timed_state(&server, &motion, "unavailable", "original motion expiry", Some(binary_expires)).await;
    assert_eq!(
        mqtt_timed_cache(dir.path(), "mqtt-sensor-v1:"),
        sensor_saved,
        "expiry must not replace the original meter reading"
    );
    assert_eq!(
        mqtt_timed_cache(dir.path(), "mqtt-binary-v1:"),
        binary_saved,
        "expiry must not replace the original motion reading"
    );
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    wait_mqtt_state(&server, &id, "unavailable").await;
    wait_mqtt_state(&server, &motion, "unavailable").await;
    // "Running" describes the plugin process, not completed subscriptions.
    client.ok(json!({"type":"call_service","domain":"mqtt_client","service":"test_connection"})).await;
    // This raw fixture does not send keepalive pings. Connect only when needed,
    // so the broker cannot time out an idle publisher during the expiry waits.
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.publish("motion/state", "clear", false).await;
    wait_mqtt_timed_state(&server, &motion, "off", "fresh motion after expired reload", None).await;
    device.publish("meter/state", r#"{"total":43}"#, false).await;
    wait_mqtt_timed_state(&server, &id, "43", "fresh meter after expired reload", None).await;
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_zwave_rgb_white_and_conditional_availability_work_through_the_production_broker() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe_qos("zwave/color/set", 2).await;
    let mut client = Client::connect(&server).await;
    client.wait_status("runewatt.mqtt", "running").await;
    device
        .publish(
            "homeassistant/light/nodeID_8/rgb_dimmer/config",
            include_str!("../../../plugins/mqtt/fixtures/zwave-rgb-cct.json"),
            true,
        )
        .await;
    device.publish("zwave/brightness", r#"{"value":99}"#, true).await;
    device.publish("zwave/color", r#"{"value":{"red":255,"green":0,"blue":0}}"#, true).await;
    let end = Instant::now() + Duration::from_secs(20);
    let id = loop {
        if let Some(e) = server
            .runewatt
            .registries
            .entities
            .list()
            .into_iter()
            .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == "zwave-cct")
        {
            break e.entity_id;
        }
        assert!(Instant::now() < end, "Z-Wave RGB discovery was rejected");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    async fn wait(server: &Server, id: &str, state: &str) {
        let end = Instant::now() + Duration::from_secs(15);
        while server.runewatt.states.get_str(id).is_none_or(|s| s.state != state) {
            assert!(Instant::now() < end, "did not reach {state}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    wait(&server, id.as_ref(), "unavailable").await;
    device.publish("zwave/status", r#"{"value":true}"#, true).await;
    wait(&server, id.as_ref(), "on").await;
    let state = server.runewatt.states.get(&id).unwrap();
    assert!(!state.attributes.contains_key("mqtt_template_errors"));
    assert_eq!(state.attributes["supported_color_modes"], json!(["color_temp", "rgb"]));
    client.ok(json!({"type":"call_service","domain":"light","service":"turn_on","target":{"entity_id":id},"service_data":{"rgb_color":[0,255,128],"brightness":128}})).await;
    let (topic, payload, qos) = device.message_qos().await;
    assert_eq!(topic, "zwave/color/set");
    assert_eq!(qos, 2);
    let color: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(color["green"].as_f64(), Some(255.0));
    assert_eq!(color["blue"].as_f64(), Some(128.0));
    assert_eq!(color["warmWhite"], 0);
    assert_eq!(color["coldWhite"], 0);
    for (kelvin, warm, cold) in [(4081, 0, 255), (3000, 88, 167), (2000, 255, 0)] {
        client.ok(json!({"type":"call_service","domain":"light","service":"turn_on","target":{"entity_id":id},"service_data":{"color_temp_kelvin":kelvin}})).await;
        let (topic, payload, qos) = device.message_qos().await;
        assert_eq!((topic.as_str(), qos), ("zwave/color/set", 2));
        let white: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(white, json!({"red":0,"green":0,"blue":0,"warmWhite":warm,"coldWhite":cold}));
        device.publish("zwave/color", &json!({"value":white}).to_string(), true).await;
    }
    async fn wait_white(server: &Server, id: &str) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let state = server.runewatt.states.get_str(id).unwrap();
            if state.attributes["color_mode"] == "color_temp"
                && state.attributes["color_temp_kelvin"].as_f64() == Some(2000.0)
            {
                break;
            }
            assert!(Instant::now() < deadline, "white-channel report did not reach the entity");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    wait_white(&server, id.as_ref()).await;

    device.publish("zwave/status", r#"{"value":false}"#, true).await;
    wait(&server, id.as_ref(), "unavailable").await;
    assert!(tokio::time::timeout(Duration::from_millis(100), device.message_qos()).await.is_err());
    device.publish("zwave/status", r#"{"value":true}"#, true).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    wait(&server, id.as_ref(), "on").await;
    wait_white(&server, id.as_ref()).await;
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_optimistic_controls_recover_from_disk_without_sending_device_commands() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = start_saved_mqtt(dir.path()).await;
    let token = server.initial_token.clone().unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe("recovery/+/set").await;
    let mut client = Client::connect_token(&server, &token).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut controls = vec![];
    for (domain, service, mut cfg, data, value) in [
        ("switch", "turn_on", json!({}), json!({}), "on"),
        ("number", "set_value", json!({"min":0,"max":10,"step":0.5}), json!({"value":2.5}), "2.5"),
        ("select", "select_option", json!({"ops":["Quiet","Fast"]}), json!({"option":"Quiet"}), "Quiet"),
        ("text", "set_value", json!({}), json!({"value":" A🙂 "}), " A🙂 "),
        (
            "light",
            "turn_on",
            json!({"schema":"json","supported_color_modes":["rgb","color_temp"],
            "brightness":true,"effect":true,"effect_list":["steady","pulse"]}),
            json!({"brightness":73,"rgb_color":[255,40,10],"effect":"pulse"}),
            "on",
        ),
        (
            "lock",
            "unlock",
            json!({"cod_form":"^[0-9]{4}$","cmd_tpl":"{\"action\":{{ value | tojson }},\"code\":{{ code | tojson }}}"}),
            json!({"code":"9073"}),
            "unlocked",
        ),
        (
            "cover",
            "set_cover_position",
            json!({"set_pos_t":"recovery/cover/set","pos_clsd":200,"pos_open":0,
                "tilt_cmd_t":"recovery/cover-tilt/set","tilt_min":0,"tilt_max":180,
                "tilt_strt_ang":-90,"tilt_end_ang":90}),
            json!({"position":30}),
            "open",
        ),
        (
            "climate",
            "set_temperature",
            json!({"mode_cmd_t":"recovery/climate/set","modes":["off","heat","heat_cool"],
                "temp_cmd_t":"recovery/climate-temperature/set","temp_unit":"C", "min_temp":7,"max_temp":35,
                "pr_mode_cmd_t":"recovery/climate-preset/set","pr_modes":["eco","comfort"]}),
            json!({"temperature":22,"hvac_mode":"heat"}),
            "heat",
        ),
        (
            "water_heater",
            "set_temperature",
            json!({"mode_cmd_t":"recovery/water_heater/set","modes":["off","eco","boost"],
                "temp_cmd_t":"recovery/water-heater-temperature/set","temp_unit":"C",
                "pow_cmd_t":"recovery/water-heater-power/set"}),
            json!({"temperature":55,"operation_mode":"eco"}),
            "eco",
        ),
        (
            "humidifier",
            "turn_on",
            json!({"hum_cmd_t":"recovery/humidifier-humidity/set",
                "mode_cmd_t":"recovery/humidifier-mode/set","modes":["auto","quiet"]}),
            json!({}),
            "on",
        ),
        (
            "valve",
            "set_valve_position",
            json!({"pos":true,"pos_clsd":200,"pos_open":0,"pl_stop":"HALT"}),
            json!({"position":30}),
            "open",
        ),
        (
            "siren",
            "turn_on",
            json!({"av_tones":[0,"doorbell"]}),
            json!({"tone":"doorbell","volume_level":0.25,"duration":10}),
            "on",
        ),
        (
            "fan",
            "turn_on",
            json!({"pct_cmd_t":"recovery/fan-speed/set","spd_rng_min":1,"spd_rng_max":3,
            "dir_cmd_t":"recovery/fan-direction/set","osc_cmd_t":"recovery/fan-oscillation/set",
            "pr_mode_cmd_t":"recovery/fan-preset/set","pr_modes":["quiet","breeze"]}),
            json!({"percentage":66}),
            "on",
        ),
    ] {
        cfg["uniq_id"] = json!(domain);
        cfg["cmd_t"] = json!(format!("recovery/{domain}/set"));
        cfg["qos"] = json!(2);
        cfg["avty_t"] = json!("recovery/online");
        device.publish(&format!("homeassistant/{domain}/recovery/config"), &cfg.to_string(), true).await;
        let end = Instant::now() + Duration::from_secs(20);
        let id = loop {
            if let Some(e) = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == domain)
            {
                break e.entity_id.to_string();
            }
            assert!(Instant::now() < end);
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        wait_mqtt_state(&server, &id, "unavailable").await;
        device.publish("recovery/online", "online", false).await;
        wait_mqtt_state(
            &server,
            &id,
            if matches!(domain, "switch" | "light" | "fan" | "climate" | "water_heater" | "siren") {
                "off"
            } else {
                "unknown"
            },
        )
        .await;
        client.ok(json!({"type":"call_service","domain":domain,"service":service,"target":{"entity_id":[id]},"service_data":data})).await;
        assert_eq!(device.message().await.0, format!("recovery/{domain}/set"));
        if domain == "humidifier" {
            for (service, data, field, payload) in [
                ("set_humidity", json!({"humidity":45}), "humidity", "45"),
                ("set_mode", json!({"mode":"quiet"}), "mode", "quiet"),
            ] {
                client.ok(json!({"type":"call_service","domain":"humidifier","service":service,"target":{"entity_id":[id]},"service_data":data})).await;
                assert_eq!(device.message().await, (format!("recovery/humidifier-{field}/set"), payload.into()));
            }
        }
        if domain == "water_heater" {
            assert_eq!(device.message().await, ("recovery/water-heater-temperature/set".into(), "55".into()));
        }
        if domain == "climate" {
            assert_eq!(device.message().await, ("recovery/climate-temperature/set".into(), "22".into()));
            client.ok(json!({"type":"call_service","domain":"climate","service":"set_preset_mode","target":{"entity_id":[id]},"service_data":{"preset_mode":"eco"}})).await;
            assert_eq!(device.message().await, ("recovery/climate-preset/set".into(), "eco".into()));
        }
        if domain == "cover" {
            client.ok(json!({"type":"call_service","domain":"cover","service":"set_cover_tilt_position","target":{"entity_id":[id]},"service_data":{"tilt_position":75}})).await;
            assert_eq!(device.message().await, ("recovery/cover-tilt/set".into(), "135".into()));
        }
        if domain == "fan" {
            assert_eq!(device.message().await, ("recovery/fan-speed/set".into(), "2".into()));
            for (service, data, field, payload) in [
                ("set_direction", json!({"direction":"reverse"}), "direction", "reverse"),
                ("oscillate", json!({"oscillating":false}), "oscillation", "oscillate_off"),
                ("set_preset_mode", json!({"preset_mode":"quiet"}), "preset", "quiet"),
            ] {
                client.ok(json!({"type":"call_service","domain":"fan","service":service,"target":{"entity_id":[id]},"service_data":data})).await;
                assert_eq!(device.message().await, (format!("recovery/fan-{field}/set"), payload.into()));
            }
        }
        wait_mqtt_state(&server, &id, value).await;
        let attrs = server.runewatt.states.get_str(&id).unwrap().attributes.clone();
        controls.push((id, value, attrs));
    }
    // Stop the plugin before server shutdown so the new broker observer can subscribe
    // before recovery begins. No discovery or state is reannounced after restart.
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    server.shutdown().await.unwrap();
    let server = start_saved_mqtt(dir.path()).await;
    let (mut observer, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    observer.subscribe("recovery/+/set").await;
    let mut client = Client::connect_token(&server, &token).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    for (id, _, _) in &controls {
        wait_mqtt_state(&server, id, "unavailable").await;
    }
    observer.publish("recovery/online", "online", true).await;
    for (id, value, attrs) in &controls {
        wait_mqtt_state(&server, id, value).await;
        assert_eq!(server.runewatt.states.get_str(id).unwrap().attributes["assumed_state"], true);
        assert_eq!(&server.runewatt.states.get_str(id).unwrap().attributes, attrs);
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(700), observer.message()).await.is_err(),
        "recovery must not send commands"
    );
    // The first explicit toggle uses the restored switch state.
    let id = &controls[0].0;
    client.ok(json!({"type":"call_service","domain":"switch","service":"toggle","target":{"entity_id":[id]},"service_data":{}})).await;
    assert_eq!(observer.message().await, ("recovery/switch/set".into(), "OFF".into()));
    wait_mqtt_state(&server, id, "off").await;
    let id = &controls.iter().find(|(id, _, _)| id.starts_with("siren.")).unwrap().0;
    client.ok(json!({"type":"call_service","domain":"siren","service":"toggle","target":{"entity_id":[id]},"service_data":{}})).await;
    assert_eq!(observer.message().await, ("recovery/siren/set".into(), r#"{"state":"OFF"}"#.into()));
    wait_mqtt_state(&server, id, "off").await;
    assert_eq!(server.runewatt.states.get_str(id).unwrap().attributes["tone"], "doorbell");
    let id = &controls.last().unwrap().0;
    client.ok(json!({"type":"call_service","domain":"fan","service":"increase_speed","target":{"entity_id":[id]},"service_data":{}})).await;
    assert_eq!(observer.message().await, ("recovery/fan-speed/set".into(), "3".into()));
    assert_eq!(server.runewatt.states.get_str(id).unwrap().attributes["percentage"], 100);
    let id = &controls.iter().find(|(id, _, _)| id.starts_with("cover.")).unwrap().0;
    client.ok(json!({"type":"call_service","domain":"cover","service":"close_cover_tilt","target":{"entity_id":[id]},"service_data":{}})).await;
    assert_eq!(observer.message().await, ("recovery/cover-tilt/set".into(), "180".into()));
    let id = &controls.iter().find(|(id, _, _)| id.starts_with("climate.")).unwrap().0;
    for (service, expected) in [("turn_off", "off"), ("turn_on", "heat")] {
        client.ok(json!({"type":"call_service","domain":"climate","service":service,"target":{"entity_id":[id]},"service_data":{}})).await;
        assert_eq!(observer.message().await, ("recovery/climate/set".into(), expected.into()));
    }
    let id = &controls.iter().find(|(id, _, _)| id.starts_with("water_heater.")).unwrap().0;
    client.ok(json!({"type":"call_service","domain":"water_heater","service":"turn_off","target":{"entity_id":[id]},"service_data":{}})).await;
    assert_eq!(observer.message().await, ("recovery/water-heater-power/set".into(), "OFF".into()));
    wait_mqtt_state(&server, id, "eco").await;
    let id = &controls.iter().find(|(id, _, _)| id.starts_with("humidifier.")).unwrap().0;
    client.ok(json!({"type":"call_service","domain":"humidifier","service":"toggle","target":{"entity_id":[id]},"service_data":{}})).await;
    assert_eq!(observer.message().await, ("recovery/humidifier/set".into(), "OFF".into()));
    wait_mqtt_state(&server, id, "off").await;
    let id = &controls.iter().find(|(id, _, _)| id.starts_with("valve.")).unwrap().0;
    client.ok(json!({"type":"call_service","domain":"valve","service":"toggle","target":{"entity_id":[id]},"service_data":{}})).await;
    assert_eq!(observer.message().await, ("recovery/valve/set".into(), "200".into()));
    wait_mqtt_state(&server, id, "closed").await;
    assert_eq!(server.runewatt.states.get_str(id).unwrap().attributes["current_position"], 0);
    server.shutdown().await.unwrap();
}

/// Pack and install the admitted Miele component through the real server. This
/// handoff smoke needs neither a live account nor permission to contact Miele.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn miele_setup_handoff_preserves_secrets_and_does_not_grant_network_access() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("miele/pkg")).unwrap();
    let file = dir.path().join("miele.rwp");
    package.write_file(&file).unwrap();
    let id = "runewatt.miele";
    let cfg = json!({"client_id":"public-client", "client_secret":"private-miele-secret",
        "redirect_uri":"https://runewatt.example/miele", "provider":"modern"});
    install_trusted(dir.path(), &file, Grants::Some(vec![]), true, Some(cfg)).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = Client::connect(&server).await;
    client.wait_status(id, "running").await;
    let initial = client.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(initial["state"], "needs_setup");
    let started =
        client.ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"miele.authorize"})).await;
    assert_eq!(started["state"], "needs_pairing", "{started}");
    let url = url::Url::parse(started["authorization_url"].as_str().unwrap()).unwrap();
    assert_eq!(url.host_str(), Some("auth.domestic.miele-iot.com"));
    assert!(url.query_pairs().any(|(key, value)| key == "scope" && value == "openid mcs_thirdparty_read"));
    assert!(!started.to_string().contains("private-miele-secret"));
    assert!(!started["detail"].as_str().unwrap().contains("https://"));
    let callback = "https://runewatt.example/miele?code=private-one-time-code&state=wrong";
    client
        .ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{
        "client_id":"public-client", "redirect_uri":"https://runewatt.example/miele",
        "provider":"modern", "callback_url":callback}}))
        .await;
    client.wait_status(id, "running").await;
    let configured = client.plugin(id).await;
    assert_eq!(configured["config_secrets"]["client_secret"], true);
    assert_eq!(configured["config_secrets"]["callback_url"], true);
    assert!(!configured.to_string().contains("private-miele-secret"));
    assert!(!configured.to_string().contains("private-one-time-code"));
    // Saving a pasted callback finishes the sign-in; this one has the wrong state.
    let rejected = client.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(rejected["state"], "needs_pairing", "{rejected}");
    assert!(rejected["detail"].as_str().unwrap().contains("state does not match"), "{rejected}");
    assert!(!rejected.to_string().contains("private-one-time-code"));
    assert_eq!(client.plugin(id).await["grants"], json!([]));

    // One-click sign-in: Runewatt catches the redirect back to the address the panel was opened at.
    let origin = format!("http://{}", server.local_addr);
    let caught = format!("{origin}/api/runewatt/oauth/callback");
    let started = client
        .ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"miele.authorize","origin":origin}))
        .await;
    assert_eq!(started["state"], "needs_pairing", "{started}");
    let url = url::Url::parse(started["authorization_url"].as_str().unwrap()).unwrap();
    let param = |k: &str| url.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
    assert_eq!(param("redirect_uri").as_deref(), Some(caught.as_str()));
    assert_eq!(param("code_challenge_method").as_deref(), Some("S256"));
    let state = param("state").unwrap();
    assert_eq!(state.len(), 64);
    // Only a bare origin is accepted.
    let bad = client
        .cmd(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"miele.authorize","origin":"https://evil.example/x"}))
        .await;
    assert_eq!(bad["success"], false, "{bad}");
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let back = |query: String| {
        let http = http.clone();
        let caught = caught.clone();
        async move {
            let r = http.get(format!("{caught}?{query}")).send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    let (status, page) = back("code=private-one-time-code&state=wrong".into()).await;
    assert_eq!(status, 400, "{page}");
    assert!(!page.contains("private-one-time-code"));
    // The right state reaches the plugin once. Its token exchange fails: Miele is not granted.
    let (status, page) = back(format!("code=private-one-time-code&state={state}")).await;
    assert_eq!(status, 400, "{page}");
    assert!(page.contains("/plugins?plugin="), "{page}");
    assert!(!page.contains("private-one-time-code") && !page.contains("private-miele-secret"), "{page}");
    let (status, _) = back(format!("code=private-one-time-code&state={state}")).await;
    assert_eq!(status, 400, "a state is single use");
    assert_eq!(client.plugin(id).await["grants"], json!([]));
    server.shutdown().await.unwrap();
}

/// Exercise normal SmartThings setup through a packaged component and the real
/// WebSocket API, without a live account or a token exchange. The package keeps
/// its existing required HTTP grant; setup must not add any permissions.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smartthings_setup_handoff_validates_callback_and_preserves_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("samsung-smartthings/pkg")).unwrap();
    let file = dir.path().join("smartthings.rwp");
    package.write_file(&file).unwrap();
    let id = "runewatt.samsung_smartthings";
    let cfg = json!({"client_id":"public-client", "client_secret":"private-smartthings-secret",
        "redirect_uri":"https://runewatt.example/smartthings"});
    install_trusted(dir.path(), &file, Grants::Some(vec!["network:http".into()]), true, Some(cfg)).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = Client::connect(&server).await;
    client.wait_status(id, "running").await;
    let initial = client.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(initial["state"], "needs_setup");
    let started = client
        .ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"smartthings.authorize"}))
        .await;
    assert_eq!(started["state"], "needs_pairing", "{started}");
    let url = url::Url::parse(started["authorization_url"].as_str().unwrap()).unwrap();
    assert_eq!(url.host_str(), Some("api.smartthings.com"));
    assert_eq!(url.path(), "/oauth/authorize");
    assert!(url.query_pairs().any(|(key, value)| key == "scope" && value == "r:devices:* x:devices:* r:locations:*"));
    assert!(!started.to_string().contains("private-smartthings-secret"));
    assert!(!started["detail"].as_str().unwrap().contains("https://"));
    client
        .ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{
        "client_id":"public-client", "redirect_uri":"https://runewatt.example/smartthings",
        "callback_url":"https://runewatt.example/smartthings?code=private-one-time-code&state=wrong"}}))
        .await;
    client.wait_status(id, "running").await;
    let configured = client.plugin(id).await;
    assert_eq!(configured["config_secrets"]["client_secret"], true);
    assert_eq!(configured["config_secrets"]["callback_url"], true);
    assert!(!configured.to_string().contains("private-smartthings-secret"));
    assert!(!configured.to_string().contains("private-one-time-code"));
    let rejected = client
        .ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"smartthings.complete_sign_in"}))
        .await;
    assert!(rejected["action_error"].as_str().unwrap().contains("state does not match"), "{rejected}");
    assert!(!rejected.to_string().contains("private-one-time-code"));
    assert_eq!(client.plugin(id).await["grants"], json!(["network:http"]));
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mqtt_temporal_settings_recover_from_disk_without_replaying_commands() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("mqtt/pkg")).unwrap();
    let file = dir.path().join("mqtt.rwp");
    package.write_file(&file).unwrap();
    install_trusted(dir.path(), &file, Grants::All, true, None).unwrap();
    let server = start_saved_mqtt(dir.path()).await;
    let token = server.initial_token.clone().unwrap();
    let password = std::fs::read_to_string(dir.path().join("mqtt_password")).unwrap().trim().to_string();
    let (mut device, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    device.subscribe("clock/+/set").await;
    let mut client = Client::connect_token(&server, &token).await;
    client.wait_status("runewatt.mqtt", "running").await;
    let mut ids = vec![];
    for (domain, input, expected) in [
        ("date", "2028-02-29", "2028-02-29"),
        ("time", "07:30:12.123456", "07:30:12.123456"),
        ("datetime", "2026-11-01T01:30:12.123456-05:00", "2026-11-01T06:30:12.123456Z"),
    ] {
        let mut cfg = json!({"uniq_id":domain,"cmd_t":format!("clock/{domain}/set"),"qos":2,"avty_t":"clock/online"});
        if domain == "datetime" {
            cfg["tz"] = json!("America/New_York");
        }
        device.publish(&format!("homeassistant/{domain}/clock/config"), &cfg.to_string(), true).await;
        let end = Instant::now() + Duration::from_secs(20);
        let id = loop {
            if let Some(e) = server
                .runewatt
                .registries
                .entities
                .list()
                .into_iter()
                .find(|e| e.platform == "runewatt.mqtt" && e.unique_id == domain)
            {
                break e.entity_id.to_string();
            }
            assert!(Instant::now() < end);
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        wait_mqtt_state(&server, &id, "unavailable").await;
        device.publish("clock/online", "online", false).await;
        wait_mqtt_state(&server, &id, "unknown").await;
        client.ok(json!({"type":"call_service","domain":domain,"service":"set_value","target":{"entity_id":[id]},"service_data":{domain:input}})).await;
        assert_eq!(device.message().await.0, format!("clock/{domain}/set"));
        wait_mqtt_state(&server, &id, expected).await;
        ids.push((id, expected));
    }
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":false})).await;
    server.shutdown().await.unwrap();
    let server = start_saved_mqtt(dir.path()).await;
    let (mut observer, code) = MqttDevice::connect(server.mqtt_addr.unwrap(), "runewatt", &password).await;
    assert_eq!(code, 0);
    observer.subscribe("clock/+/set").await;
    let mut client = Client::connect_token(&server, &token).await;
    client.ok(json!({"type":"runewatt/plugins/set_enabled","plugin_id":"runewatt.mqtt","enabled":true})).await;
    client.wait_status("runewatt.mqtt", "running").await;
    for (id, _) in &ids {
        wait_mqtt_state(&server, id, "unavailable").await;
    }
    observer.publish("clock/online", "online", false).await;
    for (id, value) in &ids {
        wait_mqtt_state(&server, id, value).await;
        assert_eq!(server.runewatt.states.get_str(id).unwrap().attributes["assumed_state"], true);
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(700), observer.message()).await.is_err(),
        "recovery must not replay commands"
    );
    server.shutdown().await.unwrap();
}

/// Real packaged iAqualink setup with its required grant but no email, so no cloud
/// calls occur. Named choices are explicitly injected fixture observations on the
/// component's actual owned status entity; the Wasm harness separately verifies
/// cloud discovery produces them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn iaqualink_setup_named_choices_preserve_secrets_require_save_and_preserve_grants() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("iaqualink/pkg")).unwrap();
    let file = dir.path().join("iaqualink.rwp");
    package.write_file(&file).unwrap();
    let id = "runewatt.iaqualink";
    install_trusted(
        dir.path(),
        &file,
        Grants::Some(vec!["network:http".into()]),
        true,
        Some(json!({"email":"","password":"private-iaqua-password"})),
    )
    .unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = Client::connect(&server).await;
    client.wait_status(id, "running").await;
    let initial = client.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(initial["state"], "needs_setup");
    assert!(initial["detail"].as_str().unwrap().contains("email"));
    let entity = server
        .runewatt
        .registries
        .entities
        .list()
        .into_iter()
        .find(|e| e.platform == id && e.unique_id == "connection")
        .unwrap();
    server.runewatt.states.set(entity.entity_id,"needs_setup",json!({"error":"Choose a system","config_choices":{
        "serial":[{"value":"ABC123XYZ","label":"Backyard","description":"AquaLink RS"},{"value":"POOL2","label":"Holiday private-iaqua-password","description":"AquaLink PDA"},{"value":"private-iaqua-password","label":"must be rejected"}],
        "password":[{"value":"bad","label":"secret fields cannot have suggestions"}]
    }}).as_object().unwrap().clone(),Default::default()).unwrap();
    let choices = client.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(
        choices["config_choices"]["serial"],
        json!([{"value":"ABC123XYZ","label":"Backyard","description":"AquaLink RS"},{"value":"POOL2","label":"Holiday [redacted]","description":"AquaLink PDA"}])
    );
    assert!(choices["config_choices"].get("password").is_none());
    assert!(!choices.to_string().contains("private-iaqua-password"));
    assert!(client.plugin(id).await["config"].get("serial").is_none(), "observing choices must not select a system");
    client
        .ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{"email":"","serial":"POOL2"}}))
        .await;
    client.wait_status(id, "running").await;
    let saved = client.plugin(id).await;
    assert_eq!(saved["config"]["serial"], "POOL2");
    assert_eq!(saved["config_secrets"]["password"], true);
    assert!(!saved.to_string().contains("private-iaqua-password"));
    let denied = client
        .ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"iaqualink.test_connection"}))
        .await;
    assert_eq!(denied["state"], "needs_setup");
    assert!(denied["action_error"].as_str().unwrap().contains("email"));
    assert!(!denied.to_string().contains("private-iaqua-password"));
    assert_eq!(client.plugin(id).await["grants"], json!(["network:http"]));
    server.shutdown().await.unwrap();
}

/// Packaged SmartThings setup without a token exchange. The named observations
/// are explicitly injected fixtures on the actual owned status entity; Wasm tests
/// separately exercise provider inventory, filtering and reconciliation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smartthings_setup_named_device_choices_require_saved_selection_and_preserve_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let package = runewatt_pkg::Package::pack_dir(plugins_dir().join("samsung-smartthings/pkg")).unwrap();
    let file = dir.path().join("smartthings.rwp");
    package.write_file(&file).unwrap();
    let id = "runewatt.samsung_smartthings";
    let cfg = json!({"client_id":"public-client","client_secret":"private-smartthings-secret",
        "redirect_uri":"https://runewatt.example/smartthings"});
    install_trusted(dir.path(), &file, Grants::Some(vec!["network:http".into()]), true, Some(cfg)).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { allow_unsigned: true, policy: policy(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = Client::connect(&server).await;
    client.wait_status(id, "running").await;
    let entity = server
        .runewatt
        .registries
        .entities
        .list()
        .into_iter()
        .find(|e| e.platform == id && e.unique_id == "connection")
        .unwrap();
    server
        .runewatt
        .states
        .set(
            entity.entity_id,
            "needs_setup",
            json!({"error":"Select devices","config_choices":{
                "device_ids":[{"value":"washer-1","label":"Laundry washer","description":"WW-fixture"},
                  {"value":"dryer-1","label":"Dryer private-smartthings-secret","description":"DV-fixture"},
                  {"value":"private-smartthings-secret","label":"reject secret"}],
                "client_secret":[{"value":"bad","label":"reject secret field"}]
            }})
            .as_object()
            .unwrap()
            .clone(),
            Default::default(),
        )
        .unwrap();
    let observed = client.ok(json!({"type":"runewatt/plugins/setup_status","plugin_id":id})).await;
    assert_eq!(
        observed["config_choices"]["device_ids"],
        json!([
            {"value":"washer-1","label":"Laundry washer","description":"WW-fixture"},
            {"value":"dryer-1","label":"Dryer [redacted]","description":"DV-fixture"}
        ])
    );
    assert!(observed["config_choices"].get("client_secret").is_none());
    assert!(!observed.to_string().contains("private-smartthings-secret"));
    assert!(client.plugin(id).await["config"].get("device_ids").is_none());
    client
        .ok(json!({"type":"runewatt/plugins/set_config","plugin_id":id,"config":{
        "client_id":"public-client","redirect_uri":"https://runewatt.example/smartthings",
        "device_ids":["washer-1","dryer-1"]}}))
        .await;
    client.wait_status(id, "running").await;
    let saved = client.plugin(id).await;
    assert_eq!(saved["config"]["device_ids"], json!(["washer-1", "dryer-1"]));
    assert_eq!(saved["config_secrets"]["client_secret"], true);
    assert!(!saved.to_string().contains("private-smartthings-secret"));
    assert_eq!(saved["grants"], json!(["network:http"]));
    let tested = client
        .ok(json!({"type":"runewatt/plugins/setup_action","plugin_id":id,"service":"smartthings.test_connection"}))
        .await;
    assert!(tested["action_error"].as_str().unwrap().contains("Start sign-in"));
    assert_eq!(client.plugin(id).await["config"]["device_ids"], json!(["washer-1", "dryer-1"]));
    server.shutdown().await.unwrap();
}
