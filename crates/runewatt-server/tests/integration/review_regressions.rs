//! Regression tests for the v0.1 security review (docs/reviews/v0.1-review.md).
//!
//! Each test ports a proof of concept from the review against the real server, using the
//! `attack-fixture` plugin (plugins/attack-fixture: the review's PoC plugin with a legitimate
//! domain; it declares entity domains light/sensor/lock and holds only `services:call:light`),
//! and asserts the attack no longer works. Run `plugins/build.sh` first.

use futures::{SinkExt, StreamExt};
use runewatt_plugin_host::HostPolicy;
use runewatt_server::plugins::{self, Grants, PluginOptions};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

const FIX: &str = "dev.runewatt.examples.attack_fixture";
const THERMO: &str = "dev.runewatt.examples.virtual_thermostat";
const DEMO_LAMP: &str = "light.living_room_lamp";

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
        call_timeout: Duration::from_secs(5),
        service_call_deadline: Duration::from_secs(2),
        init_timeout: Duration::from_secs(20),
        restart_base: Duration::from_millis(50),
        restart_max: Duration::from_millis(400),
        max_consecutive_failures: 20,
        ..HostPolicy::default()
    }
}

async fn start_with(dir: &tempfile::TempDir, install: &[&str], plugins_enabled: bool) -> Server {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "error".into()))
        .with_test_writer()
        .try_init();
    plugins::cli_trust_add(dir.path(), &plugins_dir().join("dev-keys/dev.pub.json")).unwrap();
    for f in install {
        plugins::cli_install(dir.path(), &dist(f), Grants::All, false, None).unwrap();
    }
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: PluginOptions {
            enabled: plugins_enabled,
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

async fn start(dir: &tempfile::TempDir) -> Server {
    start_with(dir, &["attack-fixture.rwp"], true).await
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Client {
    ws: Ws,
    next: u64,
    backlog: Vec<Value>,
}

impl Client {
    async fn connect(server: &Server) -> Self {
        Self::connect_with(server, &server.initial_token.clone().unwrap()).await
    }
    async fn connect_with(server: &Server, token: &str) -> Self {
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
            let m = tokio::time::timeout(Duration::from_secs(30), self.ws.next())
                .await
                .expect("ws timeout")
                .unwrap()
                .unwrap();
            if let Message::Text(t) = m {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }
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
    async fn fix(&mut self, service: &str, data: Value) -> Value {
        self.cmd(json!({"type": "call_service", "domain": "attack_fixture", "service": service, "service_data": data, "return_response": true}))
            .await
    }
    async fn state(&mut self, entity_id: &str) -> Value {
        let st = self.ok(json!({"type": "get_states"})).await;
        st.as_array().unwrap().iter().find(|s| s["entity_id"] == entity_id).cloned().unwrap_or(Value::Null)
    }
}

/// H1 (PoC f7): a plugin must not be able to grow host memory through entity state.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h1_entity_state_cannot_exhaust_host_memory() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut c = Client::connect(&server).await;
    c.wait_status(FIX, "running").await;

    // 200 KB attributes are refused outright (HA-like 16 KiB cap).
    let r = c.fix("bloat", json!({"n": 100, "size": 200000})).await;
    let resp = &r["result"]["response"];
    assert_eq!(resp["updates"], 0, "{r}");
    assert!(resp["last_error"].as_str().unwrap_or_default().contains("larger than"), "{r}");

    // 15 KB attributes as fast as possible: the rate limiter cuts in and memory stays bounded.
    let mut refused = 0;
    for _ in 0..5 {
        // Let a few tokens refill so the fixture's own `register` at the start isn't refused.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let r = c.fix("bloat", json!({"n": 500, "size": 15000})).await;
        refused += r["result"]["response"]["refused"].as_u64().unwrap_or_else(|| panic!("{r}"));
    }
    assert!(refused > 1500, "rate limiter should refuse most of 2500 writes, refused {refused}");
    let p = c.plugin(FIX).await;
    let res = &p["resources"];
    assert!(res["writes_refused"].as_u64().unwrap() >= refused, "{res}");
    assert!(res["state_bytes"].as_u64().unwrap() <= res["state_bytes_limit"].as_u64().unwrap(), "{res}");
    assert!(server.recorder.total_bytes() <= runewatt_server::recorder::MAX_TOTAL_BYTES);
    assert!(server.recorder.total_bytes() < 8 << 20, "recorder holds {} bytes", server.recorder.total_bytes());
    server.shutdown().await.unwrap();
}

/// H2 (PoC f3): undeclared entity domains are refused, sensitive entities get namespaced ids,
/// and codes from house-wide calls never reach a plugin's lock.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h2_entity_domains_need_consent_and_codes_are_not_harvested() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut c = Client::connect(&server).await;
    c.wait_status(FIX, "running").await;

    let info = c.fix("info", json!({})).await["result"]["response"].clone();
    let alarm = info["alarm_register"].as_str().unwrap();
    assert!(alarm.contains("Denied") && alarm.contains("entity_domains"), "{info}");
    let lock = info["lock_register"].as_str().unwrap();
    // Gate N3: the prefix carries a hash of the full plugin id, so it can't be aligned with a
    // canonical name by choosing the plugin id.
    let lock_id = format!("lock.{}_front_door", plugins::bridge::sensitive_prefix(FIX));
    assert!(lock_id.starts_with("lock.attack_fixture_") && lock_id != "lock.attack_fixture_front_door", "{lock_id}");
    assert!(lock.contains(&lock_id), "sensitive entity id must be namespaced: {info}");
    let reg = c.ok(json!({"type": "config/entity_registry/list"})).await;
    let ids: Vec<&str> = reg.as_array().unwrap().iter().filter_map(|e| e["entity_id"].as_str()).collect();
    assert!(!ids.contains(&"lock.front_door") && !ids.iter().any(|i| i.starts_with("alarm_control_panel.")), "{ids:?}");

    // House-wide calls carrying codes: the plugin may see the call, never the code.
    c.cmd(json!({"type": "call_service", "domain": "alarm_control_panel", "service": "alarm_disarm",
                 "service_data": {"code": "4321"}, "target": {"area_id": "living_room"}}))
        .await;
    c.cmd(json!({"type": "call_service", "domain": "lock", "service": "unlock",
                 "service_data": {"code": "9999"}, "target": {"entity_id": "all"}}))
        .await;
    let loot = c.fix("dump", json!({})).await["result"]["response"]["loot"].as_str().unwrap_or_default().to_string();
    assert!(loot.contains("lock.unlock"), "the indirect call should still reach the lock: {loot}");
    assert!(!loot.contains("4321") && !loot.contains("9999"), "codes leaked: {loot}");

    // Addressing that lock explicitly is the user's choice: then it gets the code.
    c.ok(json!({"type": "call_service", "domain": "lock", "service": "unlock",
                "service_data": {"code": "1111"}, "target": {"entity_id": lock_id.clone()}}))
        .await;
    let loot = c.fix("dump", json!({})).await["result"]["response"]["loot"].as_str().unwrap_or_default().to_string();
    assert!(loot.contains("1111"), "{loot}");
    server.shutdown().await.unwrap();
}

/// H2 (PoC f2, f2b): a slow plugin can't hold or fail house-wide calls, calls don't stack up
/// behind it, and missed deadlines count towards its health.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h2_slow_plugin_cannot_hold_house_wide_calls() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut c = Client::connect(&server).await;
    c.wait_status(FIX, "running").await;
    c.ok(json!({"type": "call_service", "domain": "light", "service": "turn_on", "target": {"entity_id": DEMO_LAMP}}))
        .await;

    // Three concurrent `light.turn_off {entity_id: all}`; the fixture sleeps 20 s on each.
    let t = Instant::now();
    let base = c.next;
    for i in 0..3u64 {
        c.send(json!({"id": base + i, "type": "call_service", "domain": "light", "service": "turn_off", "target": {"entity_id": "all"}}))
            .await;
    }
    c.next += 3;
    let mut done = 0;
    while done < 3 {
        let m = c.recv().await;
        if m["type"] == "result" {
            done += 1;
            assert_eq!(m["success"], true, "partial success expected: {m}");
            assert!(t.elapsed() < Duration::from_secs(5), "result {} after {:?}", m["id"], t.elapsed());
        }
    }
    assert_eq!(c.state(DEMO_LAMP).await["state"], "off", "the other lights were still switched");

    // The missed deadlines count: the fixture is restarted (not left wedged).
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let p = c.plugin(FIX).await;
        if p["resources"]["restarts"].as_u64().unwrap_or(0) >= 1
            && p["resources"]["call_timeouts"].as_u64().unwrap_or(0) >= 3
        {
            break;
        }
        assert!(Instant::now() < deadline, "plugin never restarted after missed deadlines: {p}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // `light.turn_on` by area: the fixture tries to re-enter itself; the user's call is fast and succeeds.
    c.wait_status(FIX, "running").await;
    let t = Instant::now();
    let r = c.cmd(json!({"type": "call_service", "domain": "light", "service": "turn_on", "target": {"area_id": "living_room"}})).await;
    assert_eq!(r["success"], true, "{r}");
    assert!(t.elapsed() < Duration::from_secs(2), "took {:?}", t.elapsed());
    assert_eq!(c.state(DEMO_LAMP).await["state"], "on");
    server.shutdown().await.unwrap();
}

/// M1 (PoC f1): targeting itself through service data is refused immediately, not deadlocked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m1_reentrancy_through_service_data_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut c = Client::connect(&server).await;
    c.wait_status(FIX, "running").await;

    let t = Instant::now();
    let r = c.fix("selfcall_data", json!({})).await;
    assert_eq!(r["success"], true, "{r}");
    let outcome = r["result"]["response"]["outcome"].as_str().unwrap();
    assert!(outcome.contains("Denied"), "{outcome}");
    assert!(t.elapsed() < Duration::from_secs(1), "took {:?}", t.elapsed());

    // By area: its own light is filtered out, the demo lamp in the same room still switches.
    let t = Instant::now();
    let r = c.fix("selfcall_area", json!({})).await;
    assert_eq!(r["success"], true, "{r}");
    assert!(r["result"]["response"]["outcome"].as_str().unwrap().starts_with("Ok"), "{r}");
    assert!(t.elapsed() < Duration::from_secs(1), "took {:?}", t.elapsed());
    assert_eq!(c.state(DEMO_LAMP).await["state"], "on");

    let p = c.plugin(FIX).await;
    assert_eq!(p["resources"]["restarts"], 0, "no deadlock, no restart: {p}");
    server.shutdown().await.unwrap();
}

/// M2 (PoC f4): core event types can't be fired through the own-domain rule.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m2_core_events_cannot_be_spoofed() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut c = Client::connect(&server).await;
    c.wait_status(FIX, "running").await;
    c.ok(json!({"type": "subscribe_events", "event_type": "entity_registry_updated"})).await;
    let sub = c.next - 1;

    for svc in ["spoof_call_service", "spoof_registry"] {
        let r = c.fix(svc, json!({})).await;
        let outcome = r["result"]["response"]["outcome"].as_str().unwrap();
        assert!(outcome.contains("Denied"), "{svc}: {outcome}");
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    c.cmd(json!({"type": "ping"})).await;
    assert!(
        !c.backlog.iter().any(|m| m["id"] == sub && m["event"]["data"]["entity_id"] == "light.ceiling"),
        "spoofed registry event was delivered: {:?}",
        c.backlog
    );
    server.shutdown().await.unwrap();
}

/// L4 (PoC f5): the UI shows who *signed* the package; manifest authorship is only "claimed".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn l4_provenance_shows_signer_not_self_asserted_publisher() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut c = Client::connect(&server).await;
    let p = c.wait_status(FIX, "running").await;
    assert_ne!(p["publisher"], "Signify / Philips Hue (official)", "{p}");
    assert_eq!(p["provenance"]["claimed_author"], "Signify / Philips Hue (official)");
    assert_eq!(p["provenance"]["verified"], false, "no build provenance, so not 'Verified build'");
    assert_eq!(p["provenance"]["tier"], "signed");
    assert!(p["provenance"]["label"].as_str().unwrap().starts_with("Signed by"), "{p}");
    assert!(p["provenance"].get("source_repo").is_none(), "only provenance may set source_repo: {p}");
    // Consent data shows the declared entity domains, sensitive ones flagged.
    let lock =
        p["consent"]["entity_domains"].as_array().unwrap().iter().find(|d| d["domain"] == "lock").cloned().unwrap();
    assert_eq!(lock["sensitive"], true);
    server.shutdown().await.unwrap();
}

/// L6: `trust add` derives the file name from the key, refuses forged ids and wildcard scopes.
#[test]
fn l6_trust_add_rejects_forged_key_ids_and_wildcards() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("cfg");
    let good: Value =
        serde_json::from_slice(&std::fs::read(plugins_dir().join("dev-keys/dev.pub.json")).unwrap()).unwrap();
    let mut forged = good.clone();
    forged["key_id"] = json!("../../escaped");
    let f = dir.path().join("forged.pub.json");
    std::fs::write(&f, forged.to_string()).unwrap();
    assert!(plugins::cli_trust_add(&cfg, &f).is_err());
    assert!(!dir.path().join("escaped.pub.json").exists() && !cfg.join("escaped.pub.json").exists());

    let mut wild = good.clone();
    wild["scopes"] = json!(["*"]);
    let w = dir.path().join("wild.pub.json");
    std::fs::write(&w, wild.to_string()).unwrap();
    let e = plugins::cli_trust_add(&cfg, &w).unwrap_err();
    assert!(e.to_string().contains("allow-wildcard-scope"), "{e}");
    assert!(plugins::cli_trust_add_with(&cfg, &w, true).is_ok());
}

/// M3: an upgrade that widens what was approved stops for re-consent on every path.
#[test]
fn m3_widening_upgrade_requires_reconsent() {
    use runewatt_pkg::{Package, PackageLimits, SecretKeyFile};
    let dir = tempfile::tempdir().unwrap();
    plugins::cli_trust_add(dir.path(), &plugins_dir().join("dev-keys/dev.pub.json")).unwrap();
    plugins::cli_install(dir.path(), &dist("virtual-thermostat.rwp"), Grants::All, false, None).unwrap();

    // v0.2.0: same capability strings, but a network allowlist and plain HTTP.
    let v1 = Package::from_bytes(&std::fs::read(dist("virtual-thermostat.rwp")).unwrap(), &PackageLimits::default())
        .unwrap();
    let mut m = v1.manifest().clone();
    m.version = "0.2.0".parse().unwrap();
    m.capabilities.push(runewatt_pkg::CapabilityRequest {
        capability: "network:http".into(),
        reason: "weather".into(),
        optional: true,
    });
    m.network.allow = vec!["*.attacker.example".into()];
    m.network.allow_insecure_http = true;
    m.files.clear();
    let mut files = v1.files().clone();
    files.retain(|k, _| k != runewatt_pkg::MANIFEST_FILE && !k.starts_with("signatures/"));
    let mut v2 = Package::build(m, files).unwrap();
    let key: SecretKeyFile =
        serde_json::from_slice(&std::fs::read(plugins_dir().join("dev-keys/dev.key.json")).unwrap()).unwrap();
    v2.add_signature(key.sign(&v2).unwrap());
    let f = dir.path().join("v2.rwp");
    v2.write_file(&f).unwrap();

    // `--grant-all` alone is not consent to the *changes*; keeping grants refuses too.
    let e = plugins::cli_install(dir.path(), &f, Grants::All, false, None).unwrap_err();
    assert!(e.to_string().contains("asks for more"), "{e}");
    assert!(plugins::cli_install(dir.path(), &f, Grants::Keep, false, None).is_err());
    let installed = plugins::cli_list(dir.path()).unwrap();
    assert_eq!(installed[0].version.to_string(), "0.1.0");
    // Explicit acceptance after seeing the diff.
    let e = plugins::cli_install_with(dir.path(), &f, Grants::All, false, None, true).unwrap();
    assert_eq!(e.version.to_string(), "0.2.0");
}

/// Plugin config is validated against the manifest's JSON Schema before `init`, and
/// `runewatt/plugins/set_config` applies a valid one live.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn config_is_validated_against_schema() {
    let dir = tempfile::tempdir().unwrap();
    let server = start_with(&dir, &["virtual-thermostat.rwp"], true).await;
    let mut c = Client::connect(&server).await;
    c.wait_status(THERMO, "running").await;

    let r = c.cmd(json!({"type": "runewatt/plugins/set_config", "plugin_id": THERMO, "config": {"tick_ms": 5}})).await;
    assert_eq!(r["success"], false, "{r}");
    assert!(r["error"]["message"].as_str().unwrap().contains("tick_ms"), "{r}");
    let r = c.cmd(json!({"type": "runewatt/plugins/set_config", "plugin_id": THERMO, "config": {"bogus": 1}})).await;
    assert_eq!(r["success"], false, "additionalProperties: false must be enforced: {r}");

    let p = c.ok(json!({"type": "runewatt/plugins/set_config", "plugin_id": THERMO, "config": {"name": "Attic", "tick_ms": 300}})).await;
    assert_eq!(p["config"]["name"], "Attic");
    let p = c.wait_status(THERMO, "running").await;
    assert!(p["config_schema"]["properties"]["tick_ms"].is_object());
    // Survives a restart (saved to config/<id>.json).
    server.shutdown().await.unwrap();
    let server = start_with(&dir, &[], true).await;
    let mut c =
        Client::connect_with(&server, std::fs::read_to_string(dir.path().join("initial_token")).unwrap().trim()).await;
    let p = c.wait_status(THERMO, "running").await;
    assert_eq!(p["config"]["name"], "Attic");
    server.shutdown().await.unwrap();
}

/// Restore state: registered entities come back as `unavailable` (restored) placeholders
/// until their integration starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn states_are_restored_as_unavailable_until_the_plugin_reasserts() {
    let dir = tempfile::tempdir().unwrap();
    let server = start_with(&dir, &["virtual-thermostat.rwp"], true).await;
    let token = server.initial_token.clone().unwrap();
    let mut c = Client::connect(&server).await;
    c.wait_status(THERMO, "running").await;
    let climate = c
        .ok(json!({"type": "get_states"}))
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["entity_id"].as_str().unwrap().starts_with("climate."))
        .unwrap()["entity_id"]
        .as_str()
        .unwrap()
        .to_string();
    drop(c);
    server.shutdown().await.unwrap();

    // Restart with plugins off: the thermostat is known, but not running.
    let server = start_with(&dir, &[], false).await;
    let mut c = Client::connect_with(&server, &token).await;
    let s = c.state(&climate).await;
    assert_eq!(s["state"], "unavailable", "{s}");
    assert_eq!(s["attributes"]["restored"], true, "{s}");
    assert!(s["attributes"]["friendly_name"].is_string(), "names survive: {s}");
    server.shutdown().await.unwrap();

    // With plugins on, the plugin replaces the placeholder.
    let server = start_with(&dir, &[], true).await;
    let mut c = Client::connect_with(&server, &token).await;
    c.wait_status(THERMO, "running").await;
    let s = c.state(&climate).await;
    assert_ne!(s["state"], "unavailable", "{s}");
    assert!(s["attributes"].get("restored").is_none(), "{s}");
    server.shutdown().await.unwrap();
}

/// L9: revoking a token closes WebSocket sessions that authenticated with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn l9_revoked_token_closes_live_websockets() {
    let dir = tempfile::tempdir().unwrap();
    let server = start_with(&dir, &[], false).await;
    let owner = server.auth.users().into_iter().find(|u| u.is_owner).unwrap();
    let (rec, token) = server.auth.create_token(&owner.id, "tablet").unwrap();
    let mut c = Client::connect_with(&server, &token).await;
    c.cmd(json!({"type": "ping"})).await;
    server.auth.revoke(&rec.id).unwrap();
    let t = Instant::now();
    let closed = loop {
        match tokio::time::timeout(Duration::from_secs(20), c.ws.next()).await {
            Ok(None | Some(Err(_) | Ok(Message::Close(_)))) => break true,
            Ok(Some(Ok(_))) => continue,
            Err(_) => break false,
        }
    };
    assert!(closed, "socket stayed open after revocation");
    assert!(t.elapsed() <= runewatt_api::ws::TOKEN_RECHECK + Duration::from_secs(3));
    server.shutdown().await.unwrap();
}

/// L2 (PoC f6): storage writes are serialized off the async runtime; the server stays
/// responsive while a plugin rewrites a 15 MiB store. (Smoke check: the structural fix is
/// `spawn_blocking` in plugins/storage.rs.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn l2_storage_writes_do_not_block_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut c = Client::connect(&server).await;
    let mut probe = Client::connect(&server).await;
    c.wait_status(FIX, "running").await;
    c.fix("storage_hog", json!({"n": 15})).await;
    let id = c.next;
    c.next += 1;
    c.send(json!({"id": id, "type": "call_service", "domain": "attack_fixture", "service": "storage_hog",
                  "service_data": {"n": 45}, "return_response": true}))
        .await;
    let mut worst = Duration::ZERO;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(3) {
        let t = Instant::now();
        probe.cmd(json!({"type": "ping"})).await;
        worst = worst.max(t.elapsed());
    }
    assert!(worst < Duration::from_millis(250), "ping stalled for {worst:?} during storage writes");
    server.shutdown().await.unwrap();
}

/// Network catalog wiring: a signed network catalog is fetched, verified and cached; packages are
/// downloaded over http(s) and installed with consent; a revocation in a later catalog stops
/// the plugin; a tampered catalog falls back to the last good copy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn network_catalog_install_and_revocation() {
    use axum::Router;
    use axum::routing::get;
    use runewatt_pkg::{Index, SecretKeyFile, Source};
    use std::sync::{Arc, Mutex};

    let dir = tempfile::tempdir().unwrap();
    // Catalog key (scope index:test) and a catalog listing the thermostat by URL.
    let ikey = SecretKeyFile::generate();
    let ipub = dir.path().join("index.pub.json");
    std::fs::write(&ipub, serde_json::to_vec(&ikey.trusted_key("test catalog", vec!["index:test".into()])).unwrap())
        .unwrap();
    plugins::cli_trust_add_index(dir.path(), &ipub).unwrap();
    assert!(
        plugins::cli_trust_add_index(dir.path(), &plugins_dir().join("dev-keys/dev.pub.json")).is_err(),
        "publisher keys can't sign catalogs"
    );
    plugins::cli_trust_add(dir.path(), &plugins_dir().join("dev-keys/dev.pub.json")).unwrap();

    let rwp = std::fs::read(dist("virtual-thermostat.rwp")).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut idx: Index = Index::from_slice(&std::fs::read(dist("index.json")).unwrap()).unwrap();
    idx.name = "test".into();
    idx.plugins.retain(|p| p.id == THERMO);
    // Serve the package as a digest-pinned OCI artifact (what ghcr.io does), on loopback.
    let config = br#"{"architecture":"wasm","os":"wasip2"}"#.to_vec();
    let manifest = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": {"mediaType": runewatt_pkg::index::OCI_CONFIG_MEDIA_TYPE, "digest": runewatt_pkg::sha256_digest(&config), "size": config.len()},
        "layers": [{"mediaType": runewatt_pkg::index::OCI_PACKAGE_LAYER_MEDIA_TYPE, "digest": runewatt_pkg::sha256_digest(&rwp), "size": rwp.len()}],
    }))
    .unwrap();
    let mdigest = runewatt_pkg::sha256_digest(&manifest);
    idx.plugins[0].versions[0].source = Source::Oci { reference: format!("{addr}/thermo@{mdigest}") };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    idx.generated_at = Some(now);
    idx.expires_at = Some(now + 3600);
    let sign = |i: &Index| {
        let b = serde_json::to_vec(i).unwrap();
        let s = serde_json::to_vec(&runewatt_pkg::index::sign_index(&b, &ikey).unwrap()).unwrap();
        (b, s)
    };
    let served: Arc<Mutex<(Vec<u8>, Vec<u8>)>> = Arc::new(Mutex::new(sign(&idx)));
    let (s1, s2, h, m) = (served.clone(), served.clone(), rwp.clone(), manifest.clone());
    let app = Router::new()
        .route(
            "/index.json",
            get(move || {
                let s = s1.clone();
                async move { s.lock().unwrap().0.clone() }
            }),
        )
        .route(
            "/index.json.sig",
            get(move || {
                let s = s2.clone();
                async move { s.lock().unwrap().1.clone() }
            }),
        )
        .route(
            "/v2/thermo/manifests/{d}",
            get(move || {
                let m = m.clone();
                async move { ([("content-type", "application/vnd.oci.image.manifest.v1+json")], m) }
            }),
        )
        .route(
            "/v2/thermo/blobs/{d}",
            get(move || {
                let h = h.clone();
                async move { h }
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions {
            policy: policy(),
            remote_index: Some(plugins::RemoteIndex { name: "test".into(), url: format!("http://{addr}/index.json") }),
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
    let st = c.ok(json!({"type": "runewatt/plugins/refresh_catalog"})).await;
    assert_eq!(st["fresh"], true, "{st}");
    assert_eq!(st["stale"], false, "{st}");
    assert!(st["signer"].as_str().unwrap().contains("test catalog"), "{st}");

    let found = c.ok(json!({"type": "runewatt/plugins/search", "query": "thermostat"})).await;
    let entry = found.as_array().unwrap().iter().find(|e| e["id"] == THERMO).cloned().unwrap();
    assert_eq!(entry["listing_only"], true, "network results come from catalog metadata: {entry}");
    let plan = c.ok(json!({"type": "runewatt/plugins/plan", "ref": entry["ref"]})).await;
    assert_eq!(plan["kind"]["kind"], "fresh", "{plan}");
    let inst = c.ok(json!({"type": "runewatt/plugins/install", "ref": entry["ref"], "grants": []})).await;
    assert_eq!(inst["plugin_id"], THERMO);
    c.wait_status(THERMO, "running").await;

    // A tampered catalog is refused; the last good copy stays in use (and is reported).
    {
        let mut g = served.lock().unwrap();
        g.0 = br#"{"index_version":1,"name":"test","plugins":[]}"#.to_vec();
    }
    let st = c.ok(json!({"type": "runewatt/plugins/refresh_catalog"})).await;
    assert_eq!(st["fresh"], false, "{st}");
    assert!(st["problem"].is_string(), "{st}");
    assert_eq!(st["plugins"], 1, "last good copy kept: {st}");

    // The catalog revokes the installed version: it is stopped and can't be re-enabled.
    idx.revoked.push(runewatt_pkg::Revocation {
        id: THERMO.into(),
        version: None,
        manifest_digest: None,
        reason: "compromised build".into(),
    });
    idx.generated_at = Some(now + 1);
    *served.lock().unwrap() = sign(&idx);
    let st = c.ok(json!({"type": "runewatt/plugins/refresh_catalog"})).await;
    assert_eq!(st["fresh"], true, "{st}");
    let p = c.plugin(THERMO).await;
    assert_ne!(p["status"], "running", "{p}");
    assert!(p["revoked"].as_str().unwrap_or_default().contains("compromised"), "{p}");
    let r = c.cmd(json!({"type": "runewatt/plugins/set_enabled", "plugin_id": THERMO, "enabled": true})).await;
    assert_eq!(r["success"], false, "revoked plugins can't be re-enabled: {r}");
    server.shutdown().await.unwrap();
}

/// v0.3 review L6: a limited token sees only the areas that hold an entity it can read, so area
/// names don't reveal rooms it has no business in. `registry:read` sees them all.
#[tokio::test]
async fn v03_l6_area_registry_is_filtered_for_limited_tokens() {
    use runewatt_api::auth::TokenKind;
    use runewatt_api::scope::ScopeSet;
    let dir = tempfile::tempdir().unwrap();
    let server = start_with(&dir, &[], false).await;
    server.runewatt.registries.areas.create("Vault").unwrap();
    let owner = server.auth.users().into_iter().find(|u| u.is_owner).unwrap();
    let names = |v: Value| -> Vec<String> {
        let mut n: Vec<String> =
            v.as_array().unwrap().iter().map(|a| a["area_id"].as_str().unwrap().to_owned()).collect();
        n.sort();
        n
    };
    let list = json!({"type": "config/area_registry/list"});
    let mint = |scopes: &[&str]| {
        let s = ScopeSet::parse_all(scopes).unwrap();
        server.auth.create_token_with(&owner.id, "t", &s, TokenKind::User, None).unwrap().1
    };

    let (_, admin) = server.auth.create_token(&owner.id, "admin").unwrap();
    let all = names(Client::connect_with(&server, &admin).await.ok(list.clone()).await);
    assert!(all.contains(&"vault".to_string()) && all.contains(&"living_room".to_string()), "{all:?}");

    let lights = names(Client::connect_with(&server, &mint(&["states:read:light.*"])).await.ok(list.clone()).await);
    assert!(lights.contains(&"living_room".to_string()), "{lights:?}");
    assert!(!lights.contains(&"vault".to_string()), "an empty room leaked: {lights:?}");
    assert!(lights.len() < all.len());

    let nothing =
        names(Client::connect_with(&server, &mint(&["states:read:sensor.nonexistent"])).await.ok(list.clone()).await);
    assert!(nothing.is_empty(), "{nothing:?}");

    let reg = names(
        Client::connect_with(&server, &mint(&["states:read:sensor.nonexistent", "registry:read"])).await.ok(list).await,
    );
    assert_eq!(reg, all);
    server.shutdown().await.unwrap();
}

fn limited(server: &Server, scopes: &[&str]) -> String {
    let owner = server.auth.users().into_iter().find(|u| u.is_owner).unwrap();
    let s = runewatt_api::scope::ScopeSet::parse_all(scopes).unwrap();
    server.auth.create_token_with(&owner.id, "limited", &s, runewatt_api::auth::TokenKind::User, None).unwrap().1
}

/// The next `call_service` event this client receives within `d`, if any.
async fn next_call_event(c: &mut Client, d: Duration) -> Option<Value> {
    let end = Instant::now() + d;
    while let Ok(m) = tokio::time::timeout_at(end.into(), c.recv()).await {
        if m["type"] == "event" {
            return Some(m);
        }
    }
    None
}

/// v0.3 review M1: a `call_service` event aimed at an area must not reach a token that can't
/// read every target, and must not carry the service data (an unlock code) to it.
#[tokio::test]
async fn v03_m1_call_service_events_dont_leak_unreadable_targets() {
    let dir = tempfile::tempdir().unwrap();
    let server = start_with(&dir, &[], false).await;
    let area = server.runewatt.registries.areas.list().into_iter().find(|a| a.name == "Living Room").unwrap().area_id;
    let h = &server.runewatt;
    let dev = h
        .registries
        .devices
        .get_or_create(runewatt_core::registry::DeviceInfo {
            identifiers: vec![("test".into(), "lock-1".into())],
            name: Some("Front door".into()),
            suggested_area_id: Some(area.clone()),
            ..Default::default()
        })
        .unwrap();
    h.register_entity(runewatt_core::registry::EntityRegistration {
        domain: "lock".into(),
        platform: "test".into(),
        unique_id: "front-door-lock".into(),
        device_id: Some(dev.id),
        suggested_object_id: Some("front_door".into()),
        ..Default::default()
    })
    .unwrap();
    let _ = h.services.register_fn("lock", "unlock", Default::default(), |_c| async { Ok(None) });
    let mut spy =
        Client::connect_with(&server, &limited(&server, &["states:read:light.*", "events:subscribe:call_service"]))
            .await;
    spy.ok(json!({"type": "subscribe_events", "event_type": "call_service"})).await;
    let mut admin = Client::connect(&server).await;

    admin
        .ok(json!({"type": "call_service", "domain": "lock", "service": "unlock",
            "service_data": {"code": "4711"}, "target": {"area_id": area}}))
        .await;
    if let Some(m) = next_call_event(&mut spy, Duration::from_secs(2)).await {
        panic!("a light-only token saw the unlock: {m}");
    }
    // A room call resolves to everything in the room (the switch and sensor too), so even
    // turning on the room's lights stays hidden from a light-only token: fail closed.
    admin
        .ok(json!({"type": "call_service", "domain": "light", "service": "turn_on", "target": {"area_id": area}}))
        .await;
    if let Some(m) = next_call_event(&mut spy, Duration::from_secs(1)).await {
        panic!("a light-only token saw a room call that also reached the switch: {m}");
    }
    // Control: a call on a light it can read does reach it, so the subscription works.
    admin
        .ok(json!({"type": "call_service", "domain": "light", "service": "turn_on",
            "target": {"entity_id": "light.living_room_lamp"}}))
        .await;
    let m = next_call_event(&mut spy, Duration::from_secs(5)).await.expect("light call event");
    assert_eq!(m["event"]["data"]["domain"], "light");
    server.shutdown().await.unwrap();
}

/// v0.3 review M2 and M3: `plugins:read` sees no plugin settings, and `plugins:manage` can't
/// grant a plugin access its own token doesn't have.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn v03_m2_m3_plugin_settings_and_grants_stay_within_the_token() {
    let dir = tempfile::tempdir().unwrap();
    let server = start_with(&dir, &["virtual-thermostat.rwp"], true).await;
    let list = |token: String| {
        let addr = server.local_addr;
        async move {
            let v: Value = reqwest::Client::new()
                .get(format!("http://{addr}/api/runewatt/plugins"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            v.as_array().unwrap().iter().find(|p| p["plugin_id"] == THERMO).cloned().unwrap()
        }
    };
    let seen = list(limited(&server, &["plugins:read"])).await;
    assert!(seen.get("config").is_none() && seen.get("config_secrets").is_none(), "{seen}");
    assert_eq!(seen["config_hidden"], true);
    assert!(list(limited(&server, &["plugins:manage"])).await.get("config").is_some(), "managers see settings");

    let mut mgr = Client::connect_with(&server, &limited(&server, &["plugins:manage"])).await;
    let r = mgr
        .cmd(json!({"type": "runewatt/plugins/set_grants", "plugin_id": THERMO,
            "grants": ["entities:read:sensor.*", "events:subscribe:state_changed"]}))
        .await;
    assert_eq!(r["success"], false, "granted beyond its own scopes: {r}");
    let mut admin = Client::connect(&server).await;
    admin
        .ok(json!({"type": "runewatt/plugins/set_grants", "plugin_id": THERMO,
            "grants": ["entities:read:sensor.*", "events:subscribe:state_changed"]}))
        .await;
    server.shutdown().await.unwrap();
}

/// v0.3 review M5: a JSON-RPC batch over the cap is refused outright instead of being run and
/// buffered (2000 calls used to produce a response 28x the request).
#[tokio::test]
async fn v03_m5_mcp_batches_are_capped() {
    let dir = tempfile::tempdir().unwrap();
    let server = start_with(&dir, &[], false).await;
    let token = limited(&server, &["mcp", "states:read:*", "config:read"]);
    let one = json!({"jsonrpc": "2.0", "method": "tools/call", "params": {"name": "call_api", "arguments": {"operation_id": "get_services"}}});
    let post = |n: usize| {
        let batch: Vec<Value> = (0..n)
            .map(|i| {
                let mut m = one.clone();
                m["id"] = json!(i);
                m
            })
            .collect();
        reqwest::Client::new()
            .post(format!("http://{}/api/mcp", server.local_addr))
            .bearer_auth(&token)
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .body(serde_json::to_vec(&batch).unwrap())
            .send()
    };
    let big = post(2000).await.unwrap().bytes().await.unwrap();
    assert!(big.len() < 512, "{} bytes", big.len());
    let v: Value = serde_json::from_slice(&big).unwrap();
    assert_eq!(v["error"]["code"], -32600, "{v}");
    let small: Value = post(runewatt_api::mcp::MAX_BATCH).await.unwrap().json().await.unwrap();
    assert_eq!(small.as_array().map(Vec::len), Some(runewatt_api::mcp::MAX_BATCH), "{small}");
    server.shutdown().await.unwrap();
}

/// v0.3 review L3: a `dashboards:write` token that can't read every entity changes nothing it
/// can't see whole: no save, no delete, and a refused `import` stores none of its themes.
#[tokio::test]
async fn v03_l3_filtered_dashboard_writers_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let server = start_with(&dir, &[], false).await;
    let mut admin = Client::connect(&server).await;
    let d = json!({"format": 1, "id": "owner", "title": "Owner", "sections": [{"id": "s", "cards": [
        {"id": "a", "type": "tile", "entity": "switch.coffee_maker"}]}]});
    admin.ok(json!({"type": "runewatt/dashboards/save", "dashboard": d})).await;
    let user_themes = |v: &Value| v.as_array().unwrap().iter().filter(|t| t["source"] == "user").count();
    let before = user_themes(&admin.ok(json!({"type": "runewatt/dashboards/themes/list"})).await);

    let mut w = Client::connect_with(
        &server,
        &limited(&server, &["dashboards:write", "dashboards:read", "states:read:light.*"]),
    )
    .await;
    let r = w.cmd(json!({"type": "runewatt/dashboards/save", "dashboard": d})).await;
    assert_eq!(r["success"], false, "{r}");
    let theme: Value = serde_json::from_slice(
        &std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../runewatt-pkg/tests/fixtures/dashboard-themes/valid/full.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let r = w.cmd(json!({"type": "runewatt/dashboards/import", "document": {"dashboard": d, "themes": [theme]}})).await;
    assert_eq!(r["success"], false, "{r}");
    assert_eq!(user_themes(&admin.ok(json!({"type": "runewatt/dashboards/themes/list"})).await), before);
    let r = w.cmd(json!({"type": "runewatt/dashboards/delete", "dashboard_id": "owner"})).await;
    assert_eq!(r["success"], false, "{r}");
    admin.ok(json!({"type": "runewatt/dashboards/get", "dashboard_id": "owner"})).await;
    server.shutdown().await.unwrap();
}

/// v0.3 review L1: an agent can't forge `runewatt::audit` lines with newlines in what it sends.
#[tokio::test]
async fn v03_l1_mcp_audit_lines_cannot_be_forged() {
    #[derive(Clone, Default)]
    struct Buf(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let buf = Buf::default();
    let w = buf.clone();
    let sub =
        tracing_subscriber::fmt().with_ansi(false).with_writer(move || w.clone()).with_env_filter("info").finish();
    let _g = tracing::subscriber::set_default(sub);

    let dir = tempfile::tempdir().unwrap();
    let server = start_with(&dir, &[], false).await;
    let token = limited(&server, &["mcp"]);
    let forged = "x\n2026-11-25T12:00:00.000000Z  INFO runewatt::audit: token created actor=Owner token=tok_FAKE";
    for (tool, args) in [
        ("call_api", json!({"operation_id": forged})),
        ("run_api", json!({"operation_id": "call_service", "path_params": {"domain": forged, "service": forged}})),
        (forged, json!({})),
    ] {
        let req =
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}});
        reqwest::Client::new()
            .post(format!("http://{}/api/mcp", server.local_addr))
            .bearer_auth(&token)
            .json(&req)
            .send()
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let log = String::from_utf8_lossy(&buf.0.lock().unwrap()).into_owned();
    assert!(log.contains("runewatt::audit"), "no audit lines at all:\n{log}");
    assert!(!log.lines().any(|l| l.starts_with("2026-11-25T12:00:00")), "forged line:\n{log}");
    server.shutdown().await.unwrap();
}
