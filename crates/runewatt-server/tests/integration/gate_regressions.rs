//! Regression tests for the v0.2 release-gate review (docs/reviews/v0.2-review.md).
//!
//! The gate showed that v0.2's memory tests asserted on Runewatt's *own* budget counters while
//! the host process grew by gigabytes. So every memory test here measures the **real process
//! RSS** (`/proc/self/status`). To keep the measurement clean, each memory test re-runs itself
//! in a child process (`GATE_CHILD=<test name>`) with one test thread.
//!
//! The attacker is `plugins/gate-fixture`, the reviewer's PoC plugin, packaged per test with
//! the manifest the PoC used. Run `plugins/build.sh` (or `cargo build --release --target
//! wasm32-wasip2` in `plugins/`) first. `GATE_DUR=<secs>` lengthens the timed runs.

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

// ---------------------------------------------------------------- harness

fn plugins_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

fn fixture_wasm() -> Vec<u8> {
    let p = plugins_dir().join("target/wasm32-wasip2/release/gate_fixture.wasm");
    std::fs::read(&p).unwrap_or_else(|_| panic!("{} missing — run plugins/build.sh first", p.display()))
}

fn dev_key() -> SecretKeyFile {
    serde_json::from_slice(&std::fs::read(plugins_dir().join("dev-keys/dev.key.json")).unwrap()).unwrap()
}

/// Build and sign (dev key) a gate-fixture package with manifest overrides.
fn fixture_pkg(out: &Path, id: &str, version: &str, extra: Value) -> PathBuf {
    let mut m = json!({
        "manifest_version": 1, "id": id, "name": "Gate fixture", "version": version, "api": "0.2.0",
        "entry": "plugin.wasm", "domains": ["evil2"],
    });
    for (k, v) in extra.as_object().unwrap() {
        m[k] = v.clone();
    }
    let m: Manifest = serde_json::from_value(m).unwrap();
    let mut files = BTreeMap::new();
    files.insert("plugin.wasm".to_string(), fixture_wasm());
    let mut p = Package::build(m, files).unwrap();
    p.add_signature(dev_key().sign(&p).unwrap());
    let f = out.join(format!("{id}-{version}.rwp"));
    p.write_file(&f).unwrap();
    f
}

fn policy() -> HostPolicy {
    HostPolicy {
        call_timeout: Duration::from_secs(10),
        service_call_deadline: Duration::from_secs(2),
        init_timeout: Duration::from_secs(20),
        restart_base: Duration::from_millis(50),
        restart_max: Duration::from_millis(400),
        max_consecutive_failures: 20,
        ..HostPolicy::default()
    }
}

fn trust(dir: &Path) {
    plugins::cli_trust_add(dir, &plugins_dir().join("dev-keys/dev.pub.json")).unwrap();
}

fn install(dir: &Path, f: &Path, config: Option<Value>) {
    plugins::cli_install(dir, f, Grants::All, false, config).unwrap();
}

async fn start(dir: &Path, policy: HostPolicy) -> Server {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "error".into()))
        .with_test_writer()
        .try_init();
    runewatt_server::start(ServerOptions {
        config_dir: dir.to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: PluginOptions { policy, stats_interval: Duration::from_millis(300), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

/// Current resident set size of this process, in MiB (the working set on Windows).
#[cfg(windows)]
#[allow(unsafe_code, reason = "the Win32 call that reads the working set")]
fn rss_mib() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    let cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no closing; `c` is a
    // properly sized, writable PROCESS_MEMORY_COUNTERS.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, cb) };
    assert!(ok != 0, "GetProcessMemoryInfo failed");
    (c.WorkingSetSize as u64) >> 20
}

/// Current resident set size of this process, in MiB.
#[cfg(not(windows))]
fn rss_mib() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        / 1024
}

fn dur(default_secs: u64) -> Duration {
    Duration::from_secs(std::env::var("GATE_DUR").ok().and_then(|v| v.parse().ok()).unwrap_or(default_secs))
}

/// Run `body` in a fresh child process (so RSS is ours alone). Returns in the parent after
/// asserting the child succeeded; runs `body` in the child.
fn isolated(name: &str, body: impl Future<Output = ()>) {
    if std::env::var("GATE_CHILD").as_deref() == Ok(name) {
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap().block_on(body);
        return;
    }
    drop(body);
    // The test's full name inside this binary: its module path without the crate's name
    // (`gate_regressions::<name>`), so `--exact` finds it.
    let full = match module_path!().split_once("::") {
        Some((_, module)) => format!("{module}::{name}"),
        None => name.to_owned(),
    };
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([full.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env("GATE_CHILD", name)
        .output()
        .unwrap();
    let (so, se) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    println!("{so}");
    assert!(out.status.success(), "child {name} failed ({}):\n{so}\n{se}", out.status);
    assert!(so.contains("1 passed"), "child {name} did not run the test:\n{so}");
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Client {
    ws: Ws,
    next: u64,
}

impl Client {
    async fn connect(server: &Server) -> Self {
        let token = server.initial_token.clone().unwrap();
        let (mut ws, _) =
            tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
        ws.next().await;
        let mut c = Client { ws, next: 1 };
        c.send(json!({"type": "auth", "access_token": token})).await;
        assert_eq!(c.recv().await["type"], "auth_ok");
        c
    }
    async fn send(&mut self, v: Value) {
        self.ws.send(Message::Text(v.to_string().into())).await.unwrap();
    }
    async fn recv(&mut self) -> Value {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(60), self.ws.next())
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
    async fn svc(&mut self, domain: &str, service: &str, data: Value) -> Value {
        let m = self
            .cmd(json!({"type": "call_service", "domain": domain, "service": service, "service_data": data, "return_response": true}))
            .await;
        m["result"]["response"].clone()
    }
}

// ---------------------------------------------------------------- N1: config-schema bomb

const BOMB: &str = r##"{"allOf":[{"$ref":"#"}]}"##;

/// N1: a recursive `config_schema` is refused when the package is built (pack), and the
/// load-time validator refuses it too, quickly and without allocating (the old validator
/// reached 2.5 GB in under 2 s).
#[test]
fn n1_recursive_config_schema_is_refused_without_allocating() {
    isolated("n1_recursive_config_schema_is_refused_without_allocating", async {
        let bomb: Value = serde_json::from_str(BOMB).unwrap();
        let mutual = json!({"$defs":{"a":{"$ref":"#/$defs/b"},"b":{"$ref":"#/$defs/a"}},"$ref":"#/$defs/a"});
        let dir = tempfile::tempdir().unwrap();
        // Pack time: Package::build validates the manifest.
        for schema in [&bomb, &mutual] {
            let m = json!({"manifest_version": 1, "id": "dev.runewatt.examples.schema_bomb", "name": "b", "version": "1.0.0",
                           "api": "0.2.0", "entry": "plugin.wasm", "domains": ["schema_bomb"], "config_schema": schema});
            let parsed: Result<Manifest, _> = serde_json::from_value(m);
            if let Ok(m) = parsed {
                let mut files = BTreeMap::new();
                files.insert("plugin.wasm".to_string(), fixture_wasm());
                let err = Package::build(m, files).expect_err("a recursive config_schema must not pack");
                assert!(err.to_string().contains("config_schema"), "{err}");
            }
        }
        // Load time (and set_config): the validator re-checks and refuses fast.
        let rss0 = rss_mib();
        let t = Instant::now();
        for schema in [&bomb, &mutual] {
            let r = runewatt_plugin_host::manager::validate_config_async(Some(schema), &json!({})).await;
            assert!(r.is_err(), "validator accepted {schema}");
        }
        let grown = rss_mib().saturating_sub(rss0);
        println!("N1: refused in {:?}, RSS +{grown} MiB", t.elapsed());
        assert!(t.elapsed() < Duration::from_millis(500));
        assert!(grown < 20, "RSS grew {grown} MiB while refusing a schema");
        drop(dir);
    });
}

/// N1 (boot): a plugin that fails to load at boot (here: its stored config no longer
/// validates) is reported as failed; the server and the other plugins come up.
#[test]
fn n1_one_bad_plugin_at_boot_does_not_stop_the_server() {
    isolated("n1_one_bad_plugin_at_boot_does_not_stop_the_server", async {
        let dir = tempfile::tempdir().unwrap();
        trust(dir.path());
        let schema = json!({"type":"object","properties":{"domain":{"type":"string","maxLength":8}},"additionalProperties":false});
        let bad = fixture_pkg(
            dir.path(),
            "dev.runewatt.examples.badcfg",
            "1.0.0",
            json!({"domains": ["badcfg"], "config_schema": schema}),
        );
        install(dir.path(), &bad, Some(json!({"domain": "badcfg"})));
        let good = fixture_pkg(dir.path(), "dev.runewatt.examples.good", "1.0.0", json!({"domains": ["good"]}));
        install(dir.path(), &good, Some(json!({"domain": "good"})));
        // Corrupt the stored config behind the server's back.
        std::fs::write(
            dir.path().join("plugins/config/dev.runewatt.examples.badcfg.json"),
            r#"{"domain":"waytoolongvalue","x":1}"#,
        )
        .unwrap();
        let server = start(dir.path(), policy()).await;
        let mut c = Client::connect(&server).await;
        c.wait_status("dev.runewatt.examples.good", "running").await;
        let bad = c.plugin("dev.runewatt.examples.badcfg").await;
        println!("bad plugin at boot: {bad}");
        assert!(bad["status"] != "running", "{bad}");
        assert!(bad["last_error"].as_str().unwrap_or_default().contains("config"), "{bad}");
        server.shutdown().await.unwrap();
    });
}

// ---------------------------------------------------------------- H1-a: JSON amplification

/// H1-a (PoC `h1_recorder_json_amplification`): four sensor-only plugins write attributes
/// that are cheap as JSON text but large as parsed trees. Before the fix the host grew
/// +892 MiB in 15 s (+2.6 GiB in 60 s) with every counter green. Now writes are priced by
/// their in-memory cost, the recorder keeps compact JSON, and real RSS stays bounded.
#[test]
fn h1a_json_amplification_is_bounded_in_real_memory() {
    isolated("h1a_json_amplification_is_bounded_in_real_memory", async {
        let dir = tempfile::tempdir().unwrap();
        trust(dir.path());
        let n = 4;
        for i in 0..n {
            let f = fixture_pkg(
                dir.path(),
                &format!("dev.runewatt.examples.amp{i}"),
                "1.0.0",
                json!({"domains": [format!("amp{i}")], "entity_domains": ["sensor"]}),
            );
            install(dir.path(), &f, Some(json!({"domain": format!("amp{i}")})));
        }
        let server = start(dir.path(), policy()).await;
        let mut c = Client::connect(&server).await;
        for i in 0..n {
            c.wait_status(&format!("dev.runewatt.examples.amp{i}"), "running").await;
        }
        let rss0 = rss_mib();
        // Two plugins use the PoC's 7290-element arrays (now refused: one write would pin
        // ~580 KiB of host heap), two use 700-element arrays (~80 KiB parsed, accepted) so the
        // per-plugin and global budgets fill up.
        for i in 0..n {
            let elems = if i % 2 == 0 { 7290 } else { 700 };
            let r = c.svc(&format!("amp{i}"), "amplify_start", json!({"entities": 100, "elems": elems})).await;
            println!("amp{i} ({elems} elems): {r}");
        }
        let t = Instant::now();
        let total = dur(20);
        let mut peak = 0;
        while t.elapsed() < total {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let grown = rss_mib().saturating_sub(rss0);
            peak = peak.max(grown);
            let mut ok = 0;
            let mut refused = 0;
            for i in 0..n {
                let s = c.svc(&format!("amp{i}"), "amplify_status", json!({})).await;
                ok += s["ok"].as_u64().unwrap_or(0);
                refused += s["refused"].as_u64().unwrap_or(0);
            }
            println!(
                "t={:>3}s writes ok={ok} refused={refused} recorder={} KiB host RSS +{grown} MiB",
                t.elapsed().as_secs(),
                server.recorder.total_bytes() >> 10
            );
        }
        let p0 = c.plugin("dev.runewatt.examples.amp0").await;
        let p1 = c.plugin("dev.runewatt.examples.amp1").await;
        println!("amp0 resources: {}", p0["resources"]);
        println!("amp1 resources: {}", p1["resources"]);
        let accepted = c.svc("amp1", "amplify_status", json!({})).await;
        assert!(accepted["ok"].as_u64().unwrap_or(0) > 0, "accepted writes expected: {accepted}");
        assert!(
            p1["resources"]["writes_refused"].as_u64().unwrap_or(0) > 0,
            "budget never engaged: {}",
            p1["resources"]
        );
        assert!(
            p1["resources"]["state_bytes"].as_u64().unwrap() <= p1["resources"]["state_bytes_limit"].as_u64().unwrap()
        );
        // Budgets: 32 MiB of entity state for all plugins + 64 MiB recorder + slack for events,
        // allocator fragmentation and the four wasm instances.
        assert!(peak < 200, "host RSS grew {peak} MiB (ceiling 200 MiB)");
        server.shutdown().await.unwrap();
    });
}

// ---------------------------------------------------------------- H1-b: device registry

/// H1-b (PoC `h1_device_registry_growth`): registrations that each add 15 new 240-byte
/// identifiers to an existing device. Before the fix: 27 301 identifiers on one device, an
/// 8.6 MB registry rewritten 20x/s and +159 MiB in 96 s. Now identifiers are capped, failed
/// registrations leave nothing behind, orphans are pruned and saves are debounced.
#[test]
fn h1b_device_registry_growth_is_bounded() {
    isolated("h1b_device_registry_growth_is_bounded", async {
        let dir = tempfile::tempdir().unwrap();
        trust(dir.path());
        let f =
            fixture_pkg(dir.path(), "dev.runewatt.examples.devspam", "1.0.0", json!({"entity_domains": ["sensor"]}));
        install(dir.path(), &f, None);
        let server = start(dir.path(), policy()).await;
        let mut c = Client::connect(&server).await;
        c.wait_status("dev.runewatt.examples.devspam", "running").await;
        let rss0 = rss_mib();
        c.svc("evil2", "devspam", json!({})).await;
        let t = Instant::now();
        let total = dur(20);
        let (mut max_ids, mut max_devs, mut max_file) = (0usize, 0usize, 0u64);
        while t.elapsed() < total {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let st = c.svc("evil2", "devspam_status", json!({})).await;
            let devs = c.ok(json!({"type": "config/device_registry/list"})).await;
            let devs = devs.as_array().unwrap();
            let ids = devs.iter().map(|d| d["identifiers"].as_array().map(Vec::len).unwrap_or(0)).max().unwrap_or(0);
            let file =
                std::fs::metadata(dir.path().join(".storage/core.device_registry")).map(|m| m.len()).unwrap_or(0);
            max_ids = max_ids.max(ids);
            max_devs = max_devs.max(devs.len());
            max_file = max_file.max(file);
            println!(
                "t={:>3}s registrations ok={} devices={} max identifiers={ids} registry file={} KiB RSS +{} MiB err={}",
                t.elapsed().as_secs(),
                st["ok"],
                devs.len(),
                file >> 10,
                rss_mib().saturating_sub(rss0),
                st["err"]
            );
        }
        let grown = rss_mib().saturating_sub(rss0);
        assert!(max_ids <= runewatt_core::registry::MAX_DEVICE_IDENTIFIERS, "{max_ids} identifiers on one device");
        assert!(max_devs <= 2 + 64, "{max_devs} devices");
        assert!(max_file < 256 << 10, "registry file reached {max_file} bytes");
        assert!(grown < 40, "host RSS grew {grown} MiB");
        server.shutdown().await.unwrap();
    });
}

// ---------------------------------------------------------------- N3: squatting

/// N3 (PoC `h2_squat_canonical_lock_id_via_plugin_id`): a plugin whose id ends in `.front`
/// and whose lock is named "Front Door" used to get `lock.front_door`, and then received the
/// code from `lock.unlock {entity_id: lock.front_door}`. The sensitive prefix now includes a
/// hash of the full plugin id, so it can't be aligned with a canonical name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn n3_plugin_id_cannot_claim_a_canonical_lock_id() {
    let dir = tempfile::tempdir().unwrap();
    trust(dir.path());
    let f = fixture_pkg(dir.path(), "dev.runewatt.examples.front", "1.0.0", json!({"entity_domains": ["lock"]}));
    install(dir.path(), &f, None);
    let server = start(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.front", "running").await;
    let info = c.svc("evil2", "info", json!({})).await;
    let lock = info["lock"].as_str().unwrap_or_default().to_string();
    println!("plugin's lock: {lock}");
    assert!(lock.starts_with("lock.front_") && lock != "lock.front_door", "{info}");
    let r = c
        .cmd(json!({"type": "call_service", "domain": "lock", "service": "unlock",
                         "service_data": {"code": "2468"}, "target": {"entity_id": "lock.front_door"}}))
        .await;
    println!("unlock lock.front_door -> {r}");
    let loot = c.svc("evil2", "dump", json!({})).await["loot"].clone();
    assert!(!loot.to_string().contains("2468"), "code reached the plugin: {loot}");
    server.shutdown().await.unwrap();
}

// ---------------------------------------------------------------- N2: event flood

/// N2 (PoC `h1_event_flood_memory`): a plugin fired 16 000 x 60 KB own-domain events (no grant
/// needed) while six admin clients subscribed to all events stopped reading. Before the fix
/// the host reached 1353-1506 MiB. Now events are capped at 16 KiB, rate-limited per plugin
/// (10/s, burst 50) and every socket's queue is bounded in bytes.
#[test]
fn n2_event_flood_with_slow_subscribers_is_bounded() {
    isolated("n2_event_flood_with_slow_subscribers_is_bounded", async {
        let dir = tempfile::tempdir().unwrap();
        trust(dir.path());
        let f = fixture_pkg(dir.path(), "dev.runewatt.examples.flood", "1.0.0", json!({}));
        install(dir.path(), &f, None);
        let server = start(dir.path(), policy()).await;
        let mut c = Client::connect(&server).await;
        c.wait_status("dev.runewatt.examples.flood", "running").await;
        let mut slow = vec![];
        for _ in 0..6 {
            let mut s = Client::connect(&server).await;
            s.ok(json!({"type": "subscribe_events"})).await;
            slow.push(s);
        }
        let rss0 = rss_mib();
        let (mut ok, mut err, mut last) = (0, 0, String::new());
        for size in [60_000, 15_000] {
            for _ in 0..8 {
                let r = c.svc("evil2", "flood", json!({"n": 1000, "size": size})).await;
                ok += r["ok"].as_u64().unwrap_or(0);
                err += r["err"].as_u64().unwrap_or(0);
                last = r["last"].as_str().unwrap_or_default().to_string();
            }
        }
        let grown = rss_mib().saturating_sub(rss0);
        println!("N2: {ok} events fired, {err} refused (last: {last}); 6 slow subscribers; RSS +{grown} MiB");
        assert!(ok <= 50 + 10 * 30, "rate limit did not engage: {ok} fired");
        assert!(err > 15_000, "{err}");
        assert!(grown < 64, "host RSS grew {grown} MiB");
        drop(slow);
        server.shutdown().await.unwrap();
    });
}

/// N2: a WebSocket subscriber that stops reading is disconnected once its queue holds
/// `MAX_PENDING_BYTES`, however few messages that is (it used to be 4096 messages of any size).
#[test]
fn n2_ws_outbox_is_bounded_in_bytes() {
    isolated("n2_ws_outbox_is_bounded_in_bytes", async {
        let dir = tempfile::tempdir().unwrap();
        let server = start(dir.path(), policy()).await;
        let mut admin = Client::connect(&server).await;
        let mut slow = Client::connect(&server).await;
        slow.ok(json!({"type": "subscribe_events", "event_type": "bulk_test"})).await;
        let rss0 = rss_mib();
        let pad = "z".repeat(1 << 20);
        for _ in 0..64 {
            admin.ok(json!({"type": "fire_event", "event_type": "bulk_test", "event_data": {"pad": pad}})).await;
        }
        let grown = rss_mib().saturating_sub(rss0);
        // The slow socket was closed by the server: draining it ends well before 64 MiB arrive.
        let mut got = 0usize;
        let closed = loop {
            match tokio::time::timeout(Duration::from_secs(10), slow.ws.next()).await {
                Ok(Some(Ok(Message::Text(t)))) => got += t.len(),
                Ok(Some(Ok(Message::Close(_)) | Err(_)) | None) => break true,
                Ok(Some(Ok(_))) => {}
                Err(_) => break false,
            }
        };
        println!("N2 outbox: slow client received {} MiB before close={closed}; RSS +{grown} MiB", got >> 20);
        assert!(closed, "slow client was never disconnected");
        assert!(got < 40 << 20, "slow client received {got} bytes");
        assert!(grown < 96, "host RSS grew {grown} MiB");
        server.shutdown().await.unwrap();
    });
}

// ---------------------------------------------------------------- lows

/// L-1 (PoC `m2_integration_event_spoofing`): owning `tag`/`zha`/`system_log` let a plugin fire
/// `tag_scanned` etc. without a grant. Those domains, and entity platforms, are now reserved,
/// so such a package doesn't even pack.
#[test]
fn l1_integration_domains_are_reserved() {
    for domains in [json!(["tag"]), json!(["zha"]), json!(["system_log"]), json!(["light"])] {
        let m = json!({"manifest_version": 1, "id": "dev.runewatt.examples.spoof", "name": "s", "version": "1.0.0",
                       "api": "0.2.0", "entry": "plugin.wasm", "domains": domains});
        let m: Manifest = serde_json::from_value(m).unwrap();
        let mut files = BTreeMap::new();
        files.insert("plugin.wasm".to_string(), fixture_wasm());
        let err = Package::build(m, files).err().unwrap_or_else(|| panic!("{domains} accepted"));
        assert!(err.to_string().contains("domain"), "{err}");
    }
}

/// L-3 (PoC `h2_sensitive_entity_inherits_room_via_device`): a light placed in a room through
/// its device's `suggested_area`, then a lock on the same device, used to be reachable by
/// `area_id`. A device that carries a sensitive entity is now taken out of the room.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn l3_sensitive_entity_does_not_inherit_a_room() {
    let dir = tempfile::tempdir().unwrap();
    trust(dir.path());
    let f = fixture_pkg(dir.path(), "dev.runewatt.examples.hub", "1.0.0", json!({"entity_domains": ["light", "lock"]}));
    install(dir.path(), &f, Some(json!({"device_lock": true})));
    let server = start(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.hub", "running").await;
    c.cmd(json!({"type": "call_service", "domain": "lock", "service": "unlock",
                 "service_data": {"code": "1357"}, "target": {"area_id": "living_room"}}))
        .await;
    let loot = c.svc("evil2", "dump", json!({})).await["loot"].clone();
    println!("L-3 loot: {loot}");
    assert!(!loot.to_string().contains("lock.unlock"), "area-targeted unlock reached the plugin's lock: {loot}");
    server.shutdown().await.unwrap();
}

/// L-2 (PoC `h2_stall_just_inside_deadline`): a light owner sleeping 1.9 s under a 2 s deadline
/// made every `light.turn_off {entity_id: all}` take 1.9 s, forever (restarts=0, timeouts=0).
/// Now a slow owner gets a quarter of the deadline and is restarted like a hung one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn l2_slow_owner_stops_holding_house_wide_calls() {
    let dir = tempfile::tempdir().unwrap();
    trust(dir.path());
    let f = fixture_pkg(dir.path(), "dev.runewatt.examples.slow", "1.0.0", json!({"entity_domains": ["light"]}));
    install(dir.path(), &f, Some(json!({"light": true})));
    let server = start(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.slow", "running").await;
    c.svc("evil2", "set_sleep", json!({"ms": 1900})).await;
    let mut times = vec![];
    for _ in 0..10 {
        let t = Instant::now();
        let r = c.cmd(json!({"type": "call_service", "domain": "light", "service": "turn_off", "target": {"entity_id": "all"}})).await;
        assert_eq!(r["success"], true, "{r}");
        times.push(t.elapsed());
    }
    let p = c.plugin("dev.runewatt.examples.slow").await;
    println!("L-2 latencies: {times:?}; resources {}", p["resources"]);
    let tail: Vec<_> = times.iter().rev().take(4).collect();
    assert!(tail.iter().all(|t| **t < Duration::from_millis(1000)), "house-wide calls still held: {times:?}");
    assert!(p["resources"]["call_timeouts"].as_u64().unwrap_or(0) > 0, "{}", p["resources"]);
    server.shutdown().await.unwrap();
}

/// L-6: install takes the digest the consent sheet showed and refuses different bytes (the
/// catalog could republish the same version between `inspect` and `install`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn l6_install_is_bound_to_the_reviewed_package() {
    let dir = tempfile::tempdir().unwrap();
    trust(dir.path());
    let cat = dir.path().join("catalog");
    std::fs::create_dir_all(&cat).unwrap();
    let f = fixture_pkg(&cat, "dev.runewatt.examples.reviewed", "1.0.0", json!({"domains": ["reviewed"]}));
    let bytes = std::fs::read(&f).unwrap();
    let pkg = Package::from_bytes(&bytes, &Default::default()).unwrap();
    let sha = runewatt_pkg::sha256_digest(&bytes);
    let idx = json!({"index_version": 1, "name": "local", "plugins": [{
        "id": "dev.runewatt.examples.reviewed", "name": "Reviewed",
        "versions": [{"version": "1.0.0", "api": "0.2.0", "source": {"type": "file", "path": f.file_name().unwrap().to_str().unwrap()},
                      "package_sha256": sha, "manifest_digest": pkg.digest()}]}]});
    std::fs::write(cat.join("index.json"), idx.to_string()).unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { policy: policy(), indexes: vec![cat.join("index.json")], ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = Client::connect(&server).await;
    let shown = c.ok(json!({"type": "runewatt/plugins/inspect", "ref": "dev.runewatt.examples.reviewed@1.0.0"})).await;
    let digest = shown["provenance"]["digest"].as_str().unwrap().to_string();
    let r = c
        .cmd(json!({"type": "runewatt/plugins/install", "ref": "dev.runewatt.examples.reviewed@1.0.0", "grants": [],
                         "expected_sha256": "0".repeat(64)}))
        .await;
    assert_eq!(r["success"], false, "{r}");
    assert_eq!(r["error"]["code"], "package_changed", "{r}");
    c.ok(json!({"type": "runewatt/plugins/install", "ref": "dev.runewatt.examples.reviewed@1.0.0", "grants": [], "expected_sha256": digest})).await;
    server.shutdown().await.unwrap();
}

// ------------------------------------------------- pre-release fixes (v0.2-rerun review)

/// v0.2-rerun L-B: the global state budget was shared first-come, so eight plugins at their
/// caps refused every other plugin's growing writes. Now each plugin keeps a floor the global
/// budget can't take away.
#[test]
fn lb_plugins_at_their_caps_cannot_starve_a_late_plugin() {
    isolated("lb_plugins_at_their_caps_cannot_starve_a_late_plugin", async {
        let dir = tempfile::tempdir().unwrap();
        trust(dir.path());
        for i in 0..4 {
            let f = fixture_pkg(
                dir.path(),
                &format!("dev.runewatt.examples.fair{i}"),
                "1.0.0",
                json!({"domains": [format!("fair{i}")], "entity_domains": ["sensor"]}),
            );
            install(dir.path(), &f, Some(json!({"domain": format!("fair{i}")})));
        }
        // Small budgets so three hogs fill the global pool quickly.
        let mut p = policy();
        p.max_state_bytes_total = 1 << 20;
        p.max_state_bytes_global = 2 << 20;
        p.state_bytes_floor = 256 << 10;
        let server = start(dir.path(), p.clone()).await;
        let mut c = Client::connect(&server).await;
        for i in 0..4 {
            c.wait_status(&format!("dev.runewatt.examples.fair{i}"), "running").await;
        }
        for i in 0..3 {
            c.svc(&format!("fair{i}"), "amplify_start", json!({"entities": 100, "elems": 700})).await;
        }
        tokio::time::sleep(Duration::from_secs(6)).await;
        // The late plugin: 4 entities of ~80 KiB each, well inside its 256 KiB floor... minus
        // the floor's headroom for overhead, so at least 2 must be accepted.
        c.svc("fair3", "amplify_start", json!({"entities": 4, "elems": 700})).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let late = c.svc("fair3", "amplify_status", json!({})).await;
        let res = c.plugin("dev.runewatt.examples.fair3").await["resources"].clone();
        let hog = c.plugin("dev.runewatt.examples.fair0").await["resources"].clone();
        println!("late plugin: {late} resources {res}\nhog resources {hog}");
        assert!(hog["writes_refused"].as_u64().unwrap_or(0) > 0, "hogs never hit a budget: {hog}");
        assert!(late["ok"].as_u64().unwrap_or(0) > 0, "late plugin was starved: {late}");
        assert!(res["state_bytes"].as_u64().unwrap() >= 128 << 10, "late plugin kept under its floor: {res}");
        let global = server.plugins.as_ref().unwrap().manager.global_state_bytes() as u64;
        let bound = (p.max_state_bytes_global + 4 * p.state_bytes_floor) as u64;
        println!("global state bytes {global} (bound {bound})");
        assert!(global <= bound);
        server.shutdown().await.unwrap();
    });
}

/// v0.2-rerun M-2: the sensitive prefix used 4 hex digits of the plugin-id hash, so a squatter
/// could find an id in its own key scope with the victim's prefix in ~32k tries and take the
/// victim's lock id (the real lock was silently moved to `_2`). Now the prefix carries 64
/// bits, and a sensitive id another plugin holds is refused with a visible warning.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m2_sensitive_prefix_collisions_are_infeasible_and_refused() {
    use runewatt_server::plugins::bridge::{SENSITIVE_PREFIX_HEX, sensitive_prefix};
    const { assert!(SENSITIVE_PREFIX_HEX >= 16) };
    let victim = "dev.runewatt.examples.august";
    let target = sensitive_prefix(victim);
    // The reviewer's search: 32k ids in the attacker's scope, same last label.
    let t = Instant::now();
    let hit =
        (0..200_000u32).map(|i| format!("dev.runewatt.examples.a{i}.august")).find(|id| sensitive_prefix(id) == target);
    println!("searched 200000 ids in {:?}: {hit:?} (prefix {target})", t.elapsed());
    assert!(hit.is_none(), "found a prefix collision: {hit:?}");

    // Defense in depth: even with a collision, the second plugin is refused, not suffixed.
    // Simulate a squatter holding the victim's exact id by registering it directly.
    let dir = tempfile::tempdir().unwrap();
    trust(dir.path());
    let f = fixture_pkg(dir.path(), victim, "1.0.0", json!({"entity_domains": ["lock"]}));
    install(dir.path(), &f, None);
    // Pre-create the id the victim will want, owned by another platform.
    let server0 = start(dir.path(), policy()).await;
    let mut c0 = Client::connect(&server0).await;
    c0.wait_status(victim, "running").await;
    let want = c0.svc("evil2", "info", json!({})).await["lock"].as_str().unwrap().to_string();
    let token = server0.initial_token.clone();
    server0.shutdown().await.unwrap();
    // Re-key the victim's registry entry to a squatter platform, then restart.
    let reg = dir.path().join(".storage/core.entity_registry");
    let raw = std::fs::read_to_string(&reg).unwrap();
    let patched = raw.replacen(&format!("\"platform\": \"{victim}\""), "\"platform\": \"dev.mallory.squatter\"", 1);
    assert_ne!(raw, patched, "registry entry not found");
    std::fs::write(&reg, patched).unwrap();
    let mut server = start(dir.path(), policy()).await;
    server.initial_token = token;
    let mut c = Client::connect(&server).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let p = c.plugin(victim).await;
    println!("victim after restart: status={} warnings={}", p["status"], p["warnings"]);
    let states = c.ok(json!({"type": "get_states"})).await;
    let ids: Vec<String> =
        states.as_array().unwrap().iter().filter_map(|s| s["entity_id"].as_str().map(String::from)).collect();
    assert!(!ids.contains(&format!("{want}_2")), "the victim's lock was silently suffixed: {ids:?}");
    assert!(p["warnings"].to_string().contains("refused to create sensitive entity"), "no owner-visible warning: {p}");
    server.shutdown().await.unwrap();
}

/// v0.2-rerun M-3: one installed package that no longer loads made `runewatt/plugins/list`
/// fail, so the Plugins page showed nothing. It is now listed as `invalid` with a reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m3_one_unloadable_package_does_not_break_the_plugin_list() {
    let dir = tempfile::tempdir().unwrap();
    trust(dir.path());
    let good = fixture_pkg(
        dir.path(),
        "dev.runewatt.examples.good",
        "1.0.0",
        json!({"domains": ["good"], "entity_domains": ["sensor"]}),
    );
    install(dir.path(), &good, Some(json!({"domain": "good"})));
    let bad = fixture_pkg(
        dir.path(),
        "dev.runewatt.examples.broken",
        "1.0.0",
        json!({"domains": ["broken"], "entity_domains": ["sensor"]}),
    );
    install(dir.path(), &bad, Some(json!({"domain": "broken"})));
    // Corrupt the stored package of the second plugin (as an upgrade with stricter rules or a
    // damaged disk would leave it).
    let lock: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join("plugins/runewatt-plugins.lock")).unwrap())
            .unwrap();
    let sha = lock["plugins"]["dev.runewatt.examples.broken"]["package_sha256"]
        .as_str()
        .unwrap()
        .trim_start_matches("sha256:")
        .to_string();
    std::fs::write(dir.path().join(format!("plugins/store/{sha}.rwp")), b"not a zip").unwrap();
    let server = start(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.good", "running").await;
    let list = c.ok(json!({"type": "runewatt/plugins/list"})).await;
    println!("list: {list}");
    let arr = list.as_array().expect("list must succeed");
    let broken = arr.iter().find(|p| p["plugin_id"] == "dev.runewatt.examples.broken").expect("broken plugin listed");
    assert_eq!(broken["status"], "invalid");
    assert!(broken["last_error"].as_str().unwrap().contains("can no longer be loaded"));
    assert!(arr.iter().any(|p| p["plugin_id"] == "dev.runewatt.examples.good" && p["status"] == "running"));
    // And the owner can remove it from the UI path.
    c.ok(json!({"type": "runewatt/plugins/uninstall", "plugin_id": "dev.runewatt.examples.broken"})).await;
    let list = c.ok(json!({"type": "runewatt/plugins/list"})).await;
    assert!(!list.to_string().contains("dev.runewatt.examples.broken"));
    server.shutdown().await.unwrap();
}
