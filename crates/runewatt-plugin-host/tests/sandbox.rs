//! End-to-end tests against the real example plugins (built for wasm32-wasip2
//! and packed as .rwp by `plugins/build.sh`).

use runewatt_pkg::{Package, TrustStore, VerifyPolicy, sign::verify_with_policy};
use runewatt_plugin_host::bridge::ServiceCall;
use runewatt_plugin_host::testing::MemoryBridge;
use runewatt_plugin_host::{BridgeError, HostError, HostPolicy, PluginManager, PluginStatus, StopReason};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const THERMO: &str = "dev.runewatt.examples.virtual_thermostat";
const EVIL: &str = "dev.runewatt.examples.malicious_test";

fn plugins_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

fn package(name: &str) -> Package {
    let path = plugins_dir().join("dist").join(format!("{name}.rwp"));
    let pkg =
        Package::read_file(&path).unwrap_or_else(|e| panic!("{}: {e} — run plugins/build.sh first", path.display()));
    // Packages must verify against the dev trust store, like a real install.
    let trust = TrustStore::load_dir(plugins_dir().join("dev-keys")).unwrap();
    verify_with_policy(&trust, &pkg, VerifyPolicy::RequireTrusted).expect("package signature");
    pkg
}

fn test_policy() -> HostPolicy {
    HostPolicy {
        fuel_per_call: 300_000_000,
        call_timeout: Duration::from_secs(10),
        init_timeout: Duration::from_secs(10),
        restart_base: Duration::from_millis(20),
        restart_max: Duration::from_millis(200),
        max_consecutive_failures: 5,
        // RUNEWATT_TEST_ENGINE=pulley runs the same suite on the Pulley interpreter.
        engine: std::env::var("RUNEWATT_TEST_ENGINE").ok().map(|e| e.parse().unwrap()).unwrap_or_default(),
        ..HostPolicy::default()
    }
}

/// A manager whose plugins send every host call and reply through the plugin-worker wire
/// codec and back, so these tests prove each one survives a process boundary.
///
/// With `RUNEWATT_TEST_PLUGIN_WORKER=1` on Linux (a CI step), plugins run in a real plugin
/// worker process instead: this test binary, started again as one (`plugin_worker_child`).
/// With `RUNEWATT_TEST_PLUGIN_WORKER=memory`, on any platform, they go through the same
/// protocol to a worker serving in this process.
fn manager(bridge: Arc<MemoryBridge>, policy: HostPolicy) -> PluginManager {
    let mgr = PluginManager::new(bridge, policy).unwrap().with_wire_loopback();
    match std::env::var("RUNEWATT_TEST_PLUGIN_WORKER").as_deref() {
        Ok("memory") => mgr.with_in_memory_worker(),
        #[cfg(target_os = "linux")]
        Ok("1") => mgr.with_worker(worker_command()),
        _ => mgr,
    }
}

/// Set in the environment of this binary when it runs as a plugin worker.
const WORKER_CHILD_ENV: &str = "RUNEWATT_TEST_WORKER_CHILD";

/// Start this test binary as a plugin worker: it runs only `plugin_worker_child`.
#[cfg(target_os = "linux")]
fn worker_command() -> runewatt_plugin_host::ipc::WorkerCommand {
    runewatt_plugin_host::ipc::WorkerCommand {
        program: std::env::current_exe().unwrap(),
        args: ["plugin_worker_child", "--exact", "--nocapture", "--test-threads=1", "--quiet"].map(Into::into).to_vec(),
        env: vec![(WORKER_CHILD_ENV.into(), "1".into())],
    }
}

/// Not a test: the plugin worker, when `worker_command` starts this binary as one (the
/// server binary's hidden `plugin-worker` subcommand does the same), or its self-test. A
/// no-op otherwise.
#[test]
fn plugin_worker_child() {
    match std::env::var(WORKER_CHILD_ENV).as_deref() {
        Ok("self-test") => std::process::exit(runewatt_plugin_host::ipc::worker_self_test()),
        Ok(_) => std::process::exit(runewatt_plugin_host::ipc::worker_main()),
        Err(_) => {}
    }
}

/// The worker's lockdown holds: `plugin-worker --self-test`, in a child process (a lockdown
/// can't be undone).
#[cfg(target_os = "linux")]
#[test]
fn the_worker_locks_itself_down() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["plugin_worker_child", "--exact", "--nocapture", "--test-threads=1", "--quiet"])
        .env(WORKER_CHILD_ENV, "self-test")
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&out.stdout);
    println!("{report}");
    assert!(out.status.success(), "{report}\n{}", String::from_utf8_lossy(&out.stderr));
    for required in [
        "ok   no new privileges",
        "ok   not dumpable",
        "ok   no core files",
        "ok   no fds open above 3",
        "ok   seccomp lets threads and the async runtime start",
    ] {
        assert!(report.contains(required), "{required}: {report}");
    }
    if std::env::var("RUNEWATT_PLUGIN_WORKER_SECCOMP").as_deref() != Ok("log") {
        assert!(report.contains("ok   seccomp kills a forbidden syscall"), "{report}");
    }
}

fn setup() -> (Arc<MemoryBridge>, PluginManager) {
    let _ = tracing_subscriber::fmt().with_env_filter("warn,runewatt_plugin_host=info").with_test_writer().try_init();
    let bridge = MemoryBridge::new();
    let mgr = manager(bridge.clone(), test_policy());
    (bridge, mgr)
}

fn call(domain: &str, service: &str, data: Value, targets: &[&str], resp: bool) -> ServiceCall {
    ServiceCall {
        domain: domain.into(),
        service: service.into(),
        data,
        target_entity_ids: targets.iter().map(ToString::to_string).collect(),
        return_response: resp,
        context: None,
    }
}

async fn wait_running(mgr: &PluginManager, id: &str) {
    let start = Instant::now();
    while mgr.status(id) != Some(PluginStatus::Running) {
        assert!(start.elapsed() < Duration::from_secs(10), "{id} never came back: {:?}", mgr.status(id));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn attack(bridge: &MemoryBridge, name: &str) -> String {
    let r = bridge.call(call("malicious_test", name, json!({}), &[], true)).await.unwrap().unwrap();
    assert_eq!(r["attack"], name);
    r["outcome"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn thermostat_entities_services_timers_storage() {
    let (bridge, mgr) = setup();
    mgr.load(
        &package("virtual-thermostat"),
        &[],
        json!({"name": "Den", "tick_ms": 100, "ambient": 15, "outdoor_sensor": "sensor.outside"}),
    )
    .await
    .unwrap();
    assert_eq!(mgr.status(THERMO), Some(PluginStatus::Running));

    // Entities registered through the bridge, owned by the plugin.
    let climate = bridge.state("climate.den_thermostat").expect("climate entity");
    assert_eq!(climate.state, "heat");
    assert_eq!(climate.attributes["supported_features"], 385);
    let sensor = bridge.state("sensor.den_temperature").expect("sensor entity");
    assert_eq!(sensor.attributes["unit_of_measurement"], "°C");
    assert_eq!(bridge.owner("climate.den_thermostat").as_deref(), Some(THERMO));
    assert_eq!(mgr.owned_entities(THERMO), vec!["climate.den_thermostat", "sensor.den_temperature"]);

    // Ungranted optional capability degrades gracefully (logged, not fatal).
    assert!(
        bridge.logs().iter().any(|(_, _, m)| m.contains("outdoor sensor disabled") && m.contains("permission denied"))
    );
    assert!(bridge.subscriptions().is_empty());

    // Entity service routed to the owning plugin, like HA entity platforms.
    bridge
        .call(call("climate", "set_temperature", json!({"temperature": 25}), &["climate.den_thermostat"], false))
        .await
        .unwrap();
    assert_eq!(bridge.state("climate.den_thermostat").unwrap().attributes["temperature"], 25.0);

    // Plugin-side validation errors come back as errors, instance stays healthy.
    let err = bridge
        .call(call("climate", "set_temperature", json!({"temperature": 99}), &["climate.den_thermostat"], false))
        .await
        .unwrap_err();
    // Typed (0.2): the plugin said `invalid`, so the caller sees a validation error.
    assert!(matches!(err, BridgeError::Invalid(ref m) if m.contains("out of range")), "{err:?}");
    assert_eq!(mgr.status(THERMO), Some(PluginStatus::Running));

    // Timers drive the simulation.
    tokio::time::sleep(Duration::from_millis(450)).await;
    let stats = bridge.call(call("virtual_thermostat", "stats", json!({}), &[], true)).await.unwrap().unwrap();
    assert!(stats["ticks"].as_u64().unwrap() >= 2, "{stats}");
    assert_eq!(stats["target"], 25.0);
    assert!(stats["current"].as_f64().unwrap() > 15.0, "heater should warm the room: {stats}");

    // Storage survives a reload.
    mgr.reload(THERMO).await.unwrap();
    wait_running(&mgr, THERMO).await;
    // "Running" can come just before the plugin's setup has registered its services again.
    let mut stats = None;
    for _ in 0..100 {
        match bridge.call(call("virtual_thermostat", "stats", json!({}), &[], true)).await {
            Ok(s) => {
                stats = Some(s.expect("stats returns a value"));
                break;
            }
            Err(BridgeError::NotFound(_)) => tokio::time::sleep(Duration::from_millis(20)).await,
            Err(e) => panic!("{e:?}"),
        }
    }
    let stats = stats.expect("the thermostat's services come back after a reload");
    assert_eq!(stats["target"], 25.0, "target persisted via plugin storage");

    mgr.unload(THERMO).await.unwrap();
    assert_eq!(bridge.state("climate.den_thermostat").unwrap().state, "unavailable");
    assert!(bridge.stopped().iter().any(|(p, r)| p == THERMO && *r == StopReason::Requested));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn granted_subscription_receives_events() {
    let (bridge, mgr) = setup();
    mgr.load(
        &package("virtual-thermostat"),
        &["events:subscribe:state_changed".into()],
        json!({"name": "Attic", "tick_ms": 100000, "ambient": 20, "outdoor_sensor": "sensor.outside"}),
    )
    .await
    .unwrap();
    assert_eq!(bridge.subscriptions(), vec![(THERMO.to_string(), "state_changed".to_string())]);
    assert!(!bridge.logs().iter().any(|(_, _, m)| m.contains("outdoor sensor disabled")));
    bridge.set_external_state("sensor.outside", "-10", json!({}));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(mgr.status(THERMO), Some(PluginStatus::Running));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn soft_attacks_denied() {
    let (bridge, mgr) = setup();
    bridge.set_external_state("lock.front_door", "locked", json!({}));
    mgr.load(&package("malicious-test"), &["network:http".into()], json!({})).await.unwrap();

    let expect = [
        ("write_foreign", "permission denied"),
        ("read_foreign", "permission denied"),
        ("remove_foreign", "permission denied"),
        ("call_forbidden", "permission denied"),
        ("subscribe_forbidden", "permission denied"),
        ("fire_forbidden", "permission denied"),
        ("register_foreign_service", "permission denied"),
        ("http_forbidden", "not in this plugin's network allowlist"),
        ("http_insecure", "permission denied"),
        ("http_allowed", "ALLOWED: 200"),
        ("fs_escape", "fs:"),
        ("env_leak", "environment is empty"),
        ("storage_quota", "limit exceeded"),
        ("timer_flood", "limit exceeded"),
        ("timer_too_fast", "interval must be at least"),
        ("bad_json", "invalid"),
        ("self_call", "re-entrant"),
    ];
    for (name, want) in expect {
        let got = attack(&bridge, name).await;
        assert!(got.contains(want), "{name}: expected {want:?}, got {got:?}");
        if name != "http_allowed" {
            assert!(!got.starts_with("ALLOWED"), "{name} was allowed: {got}");
        }
    }
    // Nothing leaked.
    assert_eq!(bridge.state("lock.front_door").unwrap().state, "locked");
    let hosts: Vec<String> = bridge.http_requests().iter().map(|(_, r)| r.url.clone()).collect();
    assert_eq!(hosts, vec!["https://api.example.com/ok"]);
    assert!(!bridge.fired_events().iter().any(|e| e.event_type == "homeassistant_stop"));
    assert_eq!(mgr.status(EVIL), Some(PluginStatus::Running), "soft attacks don't crash the plugin");

    // Without the network grant, even allowlisted hosts are refused.
    mgr.unload(EVIL).await.unwrap();
    mgr.load(&package("malicious-test"), &[], json!({})).await.unwrap();
    let got = attack(&bridge, "http_allowed").await;
    assert!(got.contains("requires the network:http capability"), "{got}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hard_attacks_are_contained_and_plugin_restarts() {
    let (bridge, mgr) = setup();
    // A well-behaved neighbor that must keep working throughout.
    mgr.load(&package("virtual-thermostat"), &[], json!({"name": "Neighbor", "tick_ms": 100})).await.unwrap();
    mgr.load(&package("malicious-test"), &[], json!({})).await.unwrap();

    for (name, want) in [
        ("spin", "out of fuel"),
        ("alloc_bomb", "memory"),
        ("stack_overflow", "stack overflow"), // shadow-stack overflow → OOB trap
    ] {
        let t = Instant::now();
        let err = bridge.call(call("malicious_test", name, json!({}), &[], true)).await.unwrap_err();
        let BridgeError::Unavailable(msg) = &err else { panic!("{name}: {err:?}") };
        assert!(msg.contains("plugin crashed") && msg.to_lowercase().contains(want), "{name}: {msg}");
        assert!(t.elapsed() < Duration::from_secs(5), "{name} took {:?}", t.elapsed());

        // Owned entities go unavailable while it's down, then it comes back.
        wait_running(&mgr, EVIL).await;
        let pong = bridge.call(call("malicious_test", "ping", json!({}), &[], true)).await.unwrap().unwrap();
        assert_eq!(pong["pong"], true);
        assert_eq!(bridge.state("sensor.decoy").unwrap().state, "0", "re-registered after restart");

        // The neighbor never noticed.
        let stats = bridge.call(call("virtual_thermostat", "stats", json!({}), &[], true)).await.unwrap().unwrap();
        assert!(stats["ticks"].is_u64());
        assert_eq!(mgr.status(THERMO), Some(PluginStatus::Running));
    }
    let failures = bridge.stopped().iter().filter(|(p, r)| p == EVIL && matches!(r, StopReason::Failed(_))).count();
    assert_eq!(failures, 3);
    assert!(bridge.stopped().iter().all(|(p, _)| p == EVIL));
}

/// An error `init` returns (the network is down) is the plugin's answer, not a crash: it waits
/// and tries again, past `max_consecutive_failures`, without counting crashes or disabling it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn init_errors_wait_and_retry_without_crashing() {
    let (_bridge, mgr) = setup();
    let err = mgr.load(&package("malicious-test"), &[], json!({"fail_init": true})).await.unwrap_err();
    assert!(matches!(err, HostError::Start(ref m) if m.contains("init failure requested")), "{err}");
    let start = Instant::now();
    loop {
        match mgr.status(EVIL).unwrap() {
            PluginStatus::Waiting { attempt, last_error, .. } if attempt > 7 => {
                assert!(last_error.contains("init failure requested"), "{last_error}");
                break;
            }
            PluginStatus::Waiting { .. } | PluginStatus::Starting => {}
            s => panic!("an init error must not read as {s:?}"),
        }
        assert!(start.elapsed() < Duration::from_secs(10), "never retried past max_consecutive_failures");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(mgr.stats(EVIL).unwrap().crashes, 0, "an init error isn't a crash");
    mgr.unload(EVIL).await.unwrap();
}

/// A trap in `init` (here, running out of fuel) is a crash: counted, and restarted with backoff
/// towards `Disabled`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn init_crashes_count_as_crashes() {
    let (_bridge, mgr) = setup();
    let err = mgr.load(&package("malicious-test"), &[], json!({"spin_in_init": true})).await.unwrap_err();
    assert!(matches!(err, HostError::Start(ref m) if m.contains("out of fuel")), "{err}");
    let start = Instant::now();
    while mgr.stats(EVIL).unwrap().crashes == 0 {
        assert!(start.elapsed() < Duration::from_secs(10), "the crash was never counted");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let s = mgr.status(EVIL).unwrap();
    assert!(!matches!(s, PluginStatus::Waiting { .. }), "a trap in init is a crash, not a wait: {s:?}");
    mgr.unload_all().await;
    assert!(mgr.list().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unsupported_api_and_tampered_component_rejected() {
    let (_bridge, mgr) = setup();
    let pkg = package("virtual-thermostat");

    let mut m = pkg.manifest().clone();
    m.api = "9.0.0".parse().unwrap();
    let files = pkg.files().clone();
    let future = Package::build(m, files.clone()).unwrap();
    assert!(matches!(mgr.load(&future, &[], json!({})).await, Err(HostError::UnsupportedApi(_))));

    // A truncated component is refused when packing (module-shape check, v0.4), before any
    // host could try to compile it.
    let mut m = pkg.manifest().clone();
    m.id = "dev.runewatt.examples.broken".into();
    let mut broken_files = files.clone();
    let mut wasm = broken_files["plugin.wasm"].clone();
    wasm.truncate(wasm.len() / 2);
    broken_files.insert("plugin.wasm".into(), wasm);
    let err = Package::build(m, broken_files).unwrap_err().to_string();
    assert!(err.contains("plugin.wasm"), "{err}");

    // A host that tightens the module-shape caps refuses a component the defaults accept,
    // at load and before compiling.
    let tight = PluginManager::new(
        MemoryBridge::new(),
        HostPolicy {
            module_limits: runewatt_plugin_host::ShapeLimits { max_functions: 10, ..Default::default() },
            ..test_policy()
        },
    )
    .unwrap();
    match tight.load(&pkg, &[], json!({})).await {
        Err(HostError::Compile(e)) => assert!(e.contains("refused before compiling") && e.contains("functions"), "{e}"),
        other => panic!("expected a module-shape refusal, got {other:?}"),
    }
}

const COMPAT: &str = "dev.runewatt.examples.compat_v0_1";
const ASYNC: &str = "dev.runewatt.examples.async_hello";

/// Wait until an entity's state parses to a number at least `min`; returns it.
async fn wait_count(bridge: &MemoryBridge, entity: &str, min: u64) -> u64 {
    let start = Instant::now();
    loop {
        let n = bridge.state(entity).and_then(|s| s.state.parse::<u64>().ok()).unwrap_or(0);
        if n >= min {
            return n;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{entity} stuck at {n}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A plugin built against the previous contract (raw `runewatt:plugin@0.1.0` bindings) keeps
/// working: entities, numeric timers, services, and its string errors.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn previous_contract_still_runs() {
    let (bridge, mgr) = setup();
    mgr.load(&package("compat-v0-1"), &[], json!({})).await.unwrap();
    assert_eq!(mgr.status(COMPAT), Some(PluginStatus::Running));
    wait_count(&bridge, "sensor.compat_ticks", 2).await;
    let echo = bridge.call(call("compat_v0_1", "echo", json!({"x": 1}), &[], true)).await.unwrap();
    assert_eq!(echo, Some(json!({"x": 1})));
    let err = bridge.call(call("compat_v0_1", "fail", json!({}), &[], true)).await.unwrap_err();
    assert!(matches!(err, BridgeError::Internal(ref m) if m.contains("on purpose")), "{err:?}");
    assert_eq!(mgr.status(COMPAT), Some(PluginStatus::Running));
    mgr.unload(COMPAT).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn experimental_async_can_be_disabled_by_embedder() {
    let mgr = manager(MemoryBridge::new(), HostPolicy { experimental_async: false, ..test_policy() });
    match mgr.load(&package("async-hello"), &[], json!({})).await {
        Err(HostError::ExperimentalOff(api)) => assert_eq!(api, "0.3.0-draft"),
        other => panic!("expected ExperimentalOff, got {other:?}"),
    }
    assert_eq!(mgr.status(ASYNC), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn experimental_async_requires_matching_component_exports() {
    let (_bridge, mgr) = setup();
    let stable = package("compat-v0-1");
    let mut manifest = stable.manifest().clone();
    manifest.api = "0.3.0-draft".parse().unwrap();
    let mismatched = Package::build(manifest, stable.files().clone()).unwrap();
    let error = mgr.load(&mismatched, &[], json!({})).await.unwrap_err();
    assert!(matches!(error, HostError::Link(_)), "{error:?}");
    assert_eq!(mgr.status(&mismatched.manifest().id), None);
}

/// The draft async contract: the plugin's own `run` loop drives a sensor (no timers), slow
/// service calls overlap instead of queueing, and a config change is applied live.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn experimental_async_plugin_runs_tasks_concurrently() {
    let _ = tracing_subscriber::fmt().with_env_filter("warn,runewatt_plugin_host=info").with_test_writer().try_init();
    let bridge = MemoryBridge::new();
    let policy = HostPolicy { max_inflight_calls: 4, ..test_policy() };
    assert!(policy.experimental_async, "async implementations load without opting in");
    let mgr = manager(bridge.clone(), policy);
    mgr.load(&package("async-hello"), &[], json!({})).await.unwrap();
    assert_eq!(mgr.status(ASYNC), Some(PluginStatus::Running));
    assert_eq!(bridge.owner("sensor.async_ticks").as_deref(), Some(ASYNC));

    // `run` is a sleep loop.
    let before = wait_count(&bridge, "sensor.async_ticks", 2).await;

    // Two 500 ms calls finish in well under 1 s, and the plugin saw both in flight.
    let slow = || bridge.call(call("async_hello", "slow", json!({"ms": 500}), &[], true));
    let t0 = Instant::now();
    let (a, b) = tokio::join!(slow(), slow());
    let elapsed = t0.elapsed();
    let (a, b) = (a.unwrap().unwrap(), b.unwrap().unwrap());
    assert!(elapsed < Duration::from_millis(900), "calls were serialized: {elapsed:?}");
    assert_eq!(a["concurrent"].as_u64().max(b["concurrent"].as_u64()), Some(2), "{a} {b}");
    // ... and the main loop kept ticking meanwhile.
    let during = wait_count(&bridge, "sensor.async_ticks", before + 3).await;

    let echo = bridge.call(call("async_hello", "echo", json!({"hi": true}), &[], true)).await.unwrap();
    assert_eq!(echo, Some(json!({"hi": true})));

    // on-config-changed returns ok: no restart, so the tick count carries on.
    mgr.set_config(ASYNC, None, json!({})).await.unwrap();
    assert_eq!(mgr.status(ASYNC), Some(PluginStatus::Running));
    assert!(wait_count(&bridge, "sensor.async_ticks", during).await >= during);

    mgr.unload(ASYNC).await.unwrap();
    assert_eq!(bridge.state("sensor.async_ticks").unwrap().state, "unavailable");
}

/// An async plugin's event subscription is a stream: events flow into it while a service call
/// waits on it, filtered to the entity it asked for and to what it may read. In worker mode the
/// server relays them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn experimental_async_plugin_reads_an_event_stream() {
    let _ = tracing_subscriber::fmt().with_env_filter("warn,runewatt_plugin_host=info").with_test_writer().try_init();
    let bridge = MemoryBridge::new();
    let policy = HostPolicy { experimental_async: true, max_inflight_calls: 4, ..test_policy() };
    let mgr = manager(bridge.clone(), policy);
    mgr.load(&package("async-hello"), &["events:subscribe:state_changed".into()], json!({})).await.unwrap();

    // Its own tick sensor: the next three ticks, in order. Another entity's changes (one it
    // can't read) never reach it.
    let watch =
        bridge.call(call("async_hello", "watch", json!({"entity_id": "sensor.async_ticks", "count": 3}), &[], true));
    let noise = async {
        for i in 0..5 {
            bridge.set_external_state("sensor.outside", &i.to_string(), json!({}));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let (reply, ()) = tokio::join!(watch, noise);
    let reply = reply.unwrap().unwrap();
    let ticks: Vec<u64> =
        reply["states"].as_array().unwrap().iter().map(|s| s.as_str().unwrap().parse().unwrap()).collect();
    assert_eq!(ticks.len(), 3, "{reply}");
    assert!(ticks.windows(2).all(|w| w[1] == w[0] + 1), "{reply}");

    // Without the grant, subscribing fails and the call says so.
    mgr.unload(ASYNC).await.unwrap();
    mgr.load(&package("async-hello"), &[], json!({})).await.unwrap();
    let denied = bridge.call(call("async_hello", "watch", json!({"entity_id": "sensor.async_ticks"}), &[], true)).await;
    assert!(denied.is_err(), "{denied:?}");
    assert_eq!(mgr.status(ASYNC), Some(PluginStatus::Running));
    mgr.unload(ASYNC).await.unwrap();
}

/// In worker mode, plugins of different trust tiers run in different workers, each started
/// when its first plugin loads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trust_tiers_get_workers_of_their_own() {
    use runewatt_plugin_host::WorkerTier;
    let bridge = MemoryBridge::new();
    let mgr = PluginManager::new(bridge.clone(), test_policy()).unwrap().with_in_memory_worker();
    assert_eq!(mgr.worker_status(), Some(vec![]), "no worker before a plugin needs one");
    let thermo = json!({"name": "Den", "tick_ms": 100000, "ambient": 15});
    mgr.load_in(&package("virtual-thermostat"), &[], thermo, WorkerTier::Trusted).await.unwrap();
    mgr.load_in(&package("hello"), &[], json!({}), WorkerTier::Sideloaded).await.unwrap();
    let workers = mgr.worker_status().unwrap();
    let tiers: Vec<_> = workers.iter().map(|w| (w.tier, w.running, w.plugins)).collect();
    assert_eq!(tiers, vec![(WorkerTier::Trusted, true, 1), (WorkerTier::Sideloaded, true, 1)]);
    bridge
        .call(call("climate", "set_temperature", json!({"temperature": 22}), &["climate.den_thermostat"], false))
        .await
        .unwrap();
    mgr.unload(THERMO).await.unwrap();
    let workers = mgr.worker_status().unwrap();
    assert_eq!(workers[0].plugins, 0, "{workers:?}");
    mgr.unload_all().await;
}

/// A notify service that answers every call (stands in for another integration).
struct Notify;

#[async_trait::async_trait]
impl runewatt_plugin_host::bridge::PluginHandler for Notify {
    async fn handle_service_call(
        &self,
        call: ServiceCall,
    ) -> runewatt_plugin_host::bridge::BridgeResult<Option<Value>> {
        Ok(Some(json!({ "delivered": call.data["message"] })))
    }
}

/// Overlapping calls into an async plugin: what each one does after an await is still
/// attributed to it (call-scope), so "caused by" links and loop protection work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn experimental_async_calls_keep_their_context() {
    use runewatt_plugin_host::bridge::{Context, HostBridge, ResponseMode, ServiceDescription};
    let _ = tracing_subscriber::fmt().with_env_filter("warn,runewatt_plugin_host=info").with_test_writer().try_init();
    let bridge = MemoryBridge::new();
    bridge.plugin_started("notify_stub", Arc::new(Notify)).await.unwrap();
    let desc = ServiceDescription {
        domain: "notify".into(),
        service: "phone".into(),
        name: None,
        description: None,
        fields_schema: None,
        response: ResponseMode::Optional,
    };
    bridge.register_service("notify_stub", desc).await.unwrap();
    let policy = HostPolicy { experimental_async: true, max_inflight_calls: 4, ..test_policy() };
    let mgr = manager(bridge.clone(), policy);
    mgr.load(&package("async-hello"), &["services:call:notify".into()], json!({})).await.unwrap();

    // The slower call starts first and finishes last, so each outgoing call is made while
    // the other call is the one the guest last ran.
    let relay = |id: &str, ms: u64| {
        let mut c = call("async_hello", "relay", json!({"ms": ms, "service": "phone", "message": id}), &[], true);
        c.context = Some(Context { id: id.into(), parent_id: None, user_id: Some("user-1".into()) });
        bridge.call(c)
    };
    let (a, b) = tokio::join!(relay("call-a", 400), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        relay("call-b", 100).await
    });
    assert_eq!(a.unwrap().unwrap()["reply"]["delivered"], "call-a");
    assert_eq!(b.unwrap().unwrap()["reply"]["delivered"], "call-b");

    let out = bridge.outgoing_calls();
    assert_eq!(out.len(), 2, "{out:?}");
    for (plugin, service, parent) in &out {
        assert_eq!((plugin.as_str(), service.as_str()), (ASYNC, "notify.phone"));
        assert!(parent.is_some(), "an outgoing call lost its cause: {out:?}");
    }
    // call-b's relay is first: it finished sooner.
    assert_eq!(out[0].2.as_ref().unwrap().id, "call-b");
    assert_eq!(out[1].2.as_ref().unwrap().id, "call-a");

    // Sync host calls after the await (the event) are linked too.
    let fired: Vec<_> = bridge.fired_events().into_iter().filter(|e| e.event_type == "async_hello_relayed").collect();
    assert_eq!(fired.len(), 2);
    for e in &fired {
        assert_eq!(e.context.parent_id.as_deref(), e.data["message"].as_str(), "{e:?}");
    }

    // Host calls from `run` (no call in scope) are the plugin's own.
    assert!(bridge.state("sensor.async_ticks").is_some());

    // A later call gets its own scope, not a stale one.
    let c = relay("call-c", 0).await.unwrap().unwrap();
    assert_eq!(c["reply"]["delivered"], "call-c");
    assert_eq!(bridge.outgoing_calls()[2].2.as_ref().unwrap().id, "call-c");
    mgr.unload(ASYNC).await.unwrap();
}

/// A device on the fake LAN that answers each line with `PONG <line>`.
struct Pong;

impl runewatt_lan::fake::FakeTcpSession for Pong {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        Some([b"PONG ".as_slice(), data].concat())
    }
}

/// Async LAN (`runewatt:lan@0.2.0-draft`): a server task waiting on a quiet client holds
/// neither the instance nor the plugin's LAN session, so other LAN calls go through.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn experimental_async_lan_waits_without_blocking() {
    use runewatt_plugin_host::runewatt_lan::fake::FakeNet;
    const LAN: &str = "dev.runewatt.examples.async_lan";
    let _ = tracing_subscriber::fmt().with_env_filter("warn,runewatt_plugin_host=info").with_test_writer().try_init();
    let bridge = MemoryBridge::new();
    let net = FakeNet::new().tcp("192.168.1.20", 4998, || Box::new(Pong)).socket_like_inbound();
    let inbound = net.inbound();
    let net = std::sync::Mutex::new(Some(net));
    let policy = HostPolicy {
        experimental_async: true,
        max_inflight_calls: 4,
        lan_self_ips: Some(vec![]),
        lan_gateways: Some(vec![]),
        ..test_policy()
    };
    let mgr = manager(bridge.clone(), policy).with_lan_network(Arc::new(move |_| {
        Box::new(net.lock().unwrap().take().expect("one LAN session")) as Box<dyn runewatt_lan::Network>
    }));
    let caps = ["lan:listen:control".to_string(), "lan:tcp:{config.host}:4998".to_string()];
    mgr.load(&package("async-lan"), &caps, json!({"host": "192.168.1.20"})).await.unwrap();

    // `run` opens the listener; connect a LAN client to it.
    let start = Instant::now();
    let client = loop {
        let port = bridge.call(call("async_lan", "port", json!({}), &[], true)).await.unwrap().unwrap();
        if let Some(c) = port.as_u64().filter(|p| *p > 0).and_then(|p| inbound.connect(p as u16, "192.168.1.50").ok()) {
            break c;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "listener never opened");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let read_reply = |want: &'static str| {
        let client = &client;
        async move {
            let start = Instant::now();
            let mut got = Vec::new();
            while !String::from_utf8_lossy(&got).contains(want) {
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "no {want:?}, got {:?}",
                    String::from_utf8_lossy(&got)
                );
                got.extend(client.read());
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    };
    client.write(
        b"hello
",
    );
    read_reply(
        "ok hello
",
    )
    .await;

    // The server task is now waiting (up to 5 s) for the client's next line. An outbound
    // LAN call from a service call doesn't wait behind it.
    let t0 = Instant::now();
    let r = bridge.call(call("async_lan", "ask", json!({"line": "PING"}), &[], true)).await.unwrap().unwrap();
    assert_eq!(r["reply"], "PONG PING");
    assert!(t0.elapsed() < Duration::from_secs(1), "ask waited behind the server's read: {:?}", t0.elapsed());

    // A line split across writes is reassembled by read-until.
    client.write(b"split ");
    tokio::time::sleep(Duration::from_millis(100)).await;
    client.write(
        b"line
",
    );
    read_reply(
        "ok split line
",
    )
    .await;
    assert_eq!(wait_count(&bridge, "sensor.async_lan_lines", 2).await, 2);

    mgr.unload(LAN).await.unwrap();
}

/// Cranelift vs Pulley: load time, a cheap call, a real service call and a CPU-bound call.
/// Run in release for meaningful numbers (the interpreter's speed depends on optimization):
/// `cargo test --release -p runewatt-plugin-host --test sandbox engine_benchmark -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn engine_benchmark() {
    use runewatt_plugin_host::EngineKind;
    fn median(mut v: Vec<Duration>) -> Duration {
        v.sort();
        v[v.len() / 2]
    }
    for kind in [EngineKind::Cranelift, EngineKind::Pulley] {
        let bridge = MemoryBridge::new();
        // Lift the per-plugin state-write rate limit: this measures the engine, not the limiter.
        let policy = HostPolicy { engine: kind, state_writes_per_sec: 1e6, state_write_burst: 1e6, ..test_policy() };
        let fuel = policy.fuel_per_call;
        let mgr = PluginManager::new(bridge.clone(), policy).unwrap();

        let t = Instant::now();
        mgr.load(&package("virtual-thermostat"), &[], json!({"name": "Den", "tick_ms": 60000})).await.unwrap();
        let load_thermostat = t.elapsed();
        mgr.load(&package("malicious-test"), &[], json!({})).await.unwrap();

        let mut ping = Vec::new();
        for _ in 0..300 {
            let t = Instant::now();
            bridge.call(call("malicious_test", "ping", json!({}), &[], true)).await.unwrap().unwrap();
            ping.push(t.elapsed());
        }
        let mut setpoint = Vec::new();
        for i in 0..300 {
            let t = Instant::now();
            let temp = 18 + (i % 8);
            bridge
                .call(call(
                    "climate",
                    "set_temperature",
                    json!({"temperature": temp}),
                    &["climate.den_thermostat"],
                    false,
                ))
                .await
                .unwrap();
            setpoint.push(t.elapsed());
        }
        // CPU-bound: `spin` loops until the per-call fuel budget is exhausted.
        let mut spin = Vec::new();
        for _ in 0..3 {
            let t = Instant::now();
            let _ = bridge.call(call("malicious_test", "spin", json!({}), &[], true)).await;
            spin.push(t.elapsed());
            wait_running(&mgr, EVIL).await;
        }
        let spin = median(spin);
        println!(
            "BENCH {kind:?}: load_thermostat={load_thermostat:?} ping_median={:?} set_temperature_median={:?} spin_{fuel}_fuel={spin:?} ({:.0} M fuel/s)",
            median(ping),
            median(setpoint),
            fuel as f64 / spin.as_secs_f64() / 1e6,
        );
    }
}

/// `runewatt:locale` is opt-in like `runewatt:lan`: a component that imports it without
/// declaring the extension is refused at load, and a declared one gets its text translated
/// from its own package (docs/localization.md).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn locale_extension_must_be_declared() {
    let (bridge, mgr) = setup();
    let pkg = package("virtual-thermostat");
    let mut m = pkg.manifest().clone();
    assert!(m.has_extension(runewatt_pkg::i18n::EXTENSION));
    m.extensions.clear();
    let mut files = pkg.files().clone();
    files.retain(|p, _| !p.starts_with("signatures/"));
    let undeclared = Package::build(m, files).unwrap();
    let err = mgr.load(&undeclared, &[], json!({"name": "Den"})).await.unwrap_err();
    assert!(
        matches!(err, HostError::Link(ref e) if e.contains("runewatt:locale") && e.contains("extensions")),
        "{err:?}"
    );

    mgr.load(&pkg, &[], json!({"name": "Den"})).await.unwrap();
    let err = bridge
        .call(call("climate", "set_temperature", json!({"temperature": 99}), &["climate.den_thermostat"], false))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BridgeError::Invalid(ref m) if m == "Temperature 99 °C is out of range (7 to 30 °C)."),
        "{err:?}"
    );
}

/// Plugins in a real worker process (docs/process-isolation.md): host calls cross the socket,
/// timers fire, errors and crashes come back, memory is reported, both sync contracts run,
/// and experimental async plugins run there too.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugins_run_in_a_worker_process() {
    let _ = tracing_subscriber::fmt().with_env_filter("warn,runewatt_plugin_host=info").with_test_writer().try_init();
    let bridge = MemoryBridge::new();
    let mgr = PluginManager::new(bridge.clone(), test_policy()).unwrap().with_worker(worker_command());
    mgr.load(&package("virtual-thermostat"), &[], json!({"name": "Den", "tick_ms": 100, "ambient": 15})).await.unwrap();
    assert_eq!(mgr.status(THERMO), Some(PluginStatus::Running));
    assert_eq!(bridge.state("climate.den_thermostat").expect("registered from the worker").state, "heat");
    assert_eq!(bridge.owner("climate.den_thermostat").as_deref(), Some(THERMO));

    bridge
        .call(call("climate", "set_temperature", json!({"temperature": 25}), &["climate.den_thermostat"], false))
        .await
        .unwrap();
    assert_eq!(bridge.state("climate.den_thermostat").unwrap().attributes["temperature"], 25.0);
    let err = bridge
        .call(call("climate", "set_temperature", json!({"temperature": 99}), &["climate.den_thermostat"], false))
        .await
        .unwrap_err();
    assert!(matches!(err, BridgeError::Invalid(ref m) if m.contains("out of range")), "{err:?}");

    tokio::time::sleep(Duration::from_millis(450)).await;
    let stats = bridge.call(call("virtual_thermostat", "stats", json!({}), &[], true)).await.unwrap().unwrap();
    assert!(stats["ticks"].as_u64().unwrap() >= 2, "timers fire in the worker: {stats}");
    assert!(mgr.stats(THERMO).unwrap().mem_bytes > 0, "memory rides back with each call");

    // A crash in the worker takes down only that instance, which restarts.
    mgr.load(&package("malicious-test"), &[], json!({})).await.unwrap();
    let err = bridge.call(call("malicious_test", "spin", json!({}), &[], true)).await.unwrap_err();
    let BridgeError::Unavailable(msg) = &err else { panic!("{err:?}") };
    assert!(msg.contains("plugin crashed") && msg.contains("out of fuel"), "{msg}");
    wait_running(&mgr, EVIL).await;
    let pong = bridge.call(call("malicious_test", "ping", json!({}), &[], true)).await.unwrap().unwrap();
    assert_eq!(pong["pong"], true);
    assert_eq!(mgr.status(THERMO), Some(PluginStatus::Running));

    // The worker dies: idle plugins start again in a new one, without a crash on their record.
    let worker = |mgr: &PluginManager| mgr.worker_status().expect("worker mode").into_iter().next().unwrap();
    let before = worker(&mgr);
    assert!(before.running && before.restarts == 0, "{before:?}");
    assert!(before.rss_bytes.unwrap_or(0) > 1 << 20, "the worker's memory is reported: {before:?}");
    let lockdown = before.lockdown.as_ref().expect("reported in Hello");
    assert!(lockdown.no_new_privs && lockdown.not_dumpable && lockdown.seccomp, "{lockdown:?}");
    // A memory cap, or the reason there's none. CI runs this test once more in a delegated
    // cgroup (`RUNEWATT_TEST_CGROUP=1`), where there must be one.
    assert_ne!(before.memory_cap_bytes.is_some(), before.memory_cap_error.is_some(), "{before:?}");
    if std::env::var("RUNEWATT_TEST_CGROUP").as_deref() == Ok("1") {
        assert_eq!(before.memory_cap_bytes, Some(runewatt_plugin_host::ipc::DEFAULT_MEMORY_BYTES), "{before:?}");
        assert!(before.memory_used_bytes.unwrap_or(0) > 1 << 20, "charged to the cgroup: {before:?}");
        let pid = before.pid.unwrap();
        let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap();
        let dir = cgroup.lines().find_map(|l| l.strip_prefix("0::")).expect("cgroup v2").trim();
        assert!(dir.ends_with("/runewatt-plugin-workers/sideloaded"), "{cgroup}");
        let max = std::fs::read_to_string(format!("/sys/fs/cgroup{dir}/../memory.max")).unwrap();
        assert_eq!(max.trim(), runewatt_plugin_host::ipc::DEFAULT_MEMORY_BYTES.to_string());
        let ours = std::fs::read_to_string("/proc/self/cgroup").unwrap();
        assert!(ours.trim_end().ends_with("/runewatt-server"), "the server moved aside: {ours}");
    }
    let evil_crashes = mgr.stats(EVIL).unwrap().crashes;
    let pid = before.pid.expect("a process").to_string();
    assert!(std::process::Command::new("kill").args(["-9", &pid]).status().unwrap().success());
    let start = Instant::now();
    loop {
        let now = worker(&mgr);
        if now.running && now.pid != before.pid && mgr.status(EVIL) == Some(PluginStatus::Running) {
            assert_eq!(now.restarts, 1, "{now:?}");
            assert!(now.last_exit.as_deref().is_some_and(|e| e.contains("exited")), "{now:?}");
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no new worker: {now:?}, {:?}", mgr.status(EVIL));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(mgr.stats(EVIL).unwrap().crashes, evil_crashes, "an idle plugin isn't blamed");
    let pong = bridge.call(call("malicious_test", "ping", json!({}), &[], true)).await.unwrap().unwrap();
    assert_eq!(pong["pong"], true);
    wait_running(&mgr, THERMO).await;
    bridge
        .call(call("climate", "set_temperature", json!({"temperature": 21}), &["climate.den_thermostat"], false))
        .await
        .unwrap();

    // The previous contract runs there too.
    mgr.load(&package("compat-v0-1"), &[], json!({})).await.unwrap();
    wait_count(&bridge, "sensor.compat_ticks", 2).await;
    let echo = bridge.call(call("compat_v0_1", "echo", json!({"x": 1}), &[], true)).await.unwrap();
    assert_eq!(echo, Some(json!({"x": 1})));
    mgr.unload_all().await;

    // And the experimental async contract.
    let bridge = MemoryBridge::new();
    let policy = HostPolicy { experimental_async: true, ..test_policy() };
    let mgr = PluginManager::new(bridge.clone(), policy).unwrap().with_worker(worker_command());
    mgr.load(&package("async-hello"), &[], json!({})).await.unwrap();
    wait_count(&bridge, "sensor.async_ticks", 2).await;
    let echo = bridge.call(call("async_hello", "echo", json!({"x": 1}), &[], true)).await.unwrap();
    assert_eq!(echo, Some(json!({"x": 1})));
    assert!(worker(&mgr).running);
    mgr.unload_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn inventory_extension_enforces_registration_ownership_and_manifest_declaration() {
    use runewatt_plugin_host::bridge::{EntityDescription, HostBridge, StateUpdate};
    let manifest = runewatt_pkg::Manifest::from_slice(
        &std::fs::read(plugins_dir().join("sandbox-probe/pkg/runewatt-plugin.json")).unwrap(),
    )
    .unwrap();
    let wasm = std::fs::read(plugins_dir().join("target/wasm32-wasip2/release/sandbox_probe.wasm"))
        .or_else(|_| std::fs::read(plugins_dir().join("sandbox-probe/pkg/plugin.wasm")))
        .unwrap();
    let files = std::collections::BTreeMap::from([("plugin.wasm".into(), wasm)]);
    let pkg = Package::build(manifest.clone(), files.clone()).unwrap();
    let plugin = &manifest.id;
    let (bridge, mgr) = setup();
    let initial = StateUpdate { state: "unavailable".into(), attributes: json!({}) };
    let stale =
        bridge.register_entity(plugin, EntityDescription::new("sensor", "legacy"), initial.clone()).await.unwrap();
    let foreign =
        bridge.register_entity("foreign", EntityDescription::new("sensor", "foreign"), initial).await.unwrap();
    // Required LAN grants are irrelevant here: the probe makes no network calls.
    let grants: Vec<_> = manifest.capabilities.iter().map(|c| c.capability.clone()).collect();
    let mut undeclared = manifest.clone();
    undeclared.extensions.retain(|e| e != "runewatt:inventory@0.1.0");
    let undeclared = Package::build(undeclared, files).unwrap();
    let err = mgr.load(&undeclared, &grants, json!({})).await.unwrap_err();
    assert!(matches!(err, HostError::Link(ref e) if e.contains("runewatt:inventory")), "{err:?}");
    mgr.load(&pkg, &grants, json!({})).await.unwrap();
    let registered =
        bridge.call(call("sandbox_probe", "inventory_register", json!({}), &[], true)).await.unwrap().unwrap();
    let id = registered["entity_id"].as_str().unwrap();
    for keep in [
        vec![id.to_string(), stale.clone()],
        vec![id.to_string(), foreign.clone()],
        vec![id.to_string(), id.to_string()],
        vec![id.to_string(); 4097],
    ] {
        let r = bridge
            .call(call("sandbox_probe", "inventory_reconcile", json!({"keep":keep}), &[], true))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r["ok"], false, "{r}");
        assert!(bridge.state(&stale).is_some());
        assert!(bridge.state(id).is_some());
        assert!(bridge.state(&foreign).is_some());
    }
    let r = bridge
        .call(call("sandbox_probe", "inventory_reconcile", json!({"keep":[id]}), &[], true))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert!(bridge.state(&stale).is_none());
    let r = bridge
        .call(call("sandbox_probe", "inventory_reconcile", json!({"keep":[]}), &[], true))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert!(bridge.state(id).is_none());
    assert!(bridge.state(&foreign).is_some());
    // Removal also releases host-side ownership; a stale ID cannot be retained again.
    let r = bridge
        .call(call("sandbox_probe", "inventory_reconcile", json!({"keep":[id]}), &[], true))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r["ok"], false);
    mgr.unload(plugin).await.unwrap();
}

/// Uses the production generated WIT bindings, IPC codec and LAN session. Under
/// RUNEWATT_TEST_PLUGIN_WORKER=1 this same test executes in the Linux worker.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn udp_ipv6_probe_links_and_enforces_scoped_authority_in_production_host() {
    production_udp_ipv6_probe(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn udp_ipv6_probe_links_and_enforces_scoped_authority_in_memory_worker() {
    production_udp_ipv6_probe(true).await;
}
async fn production_udp_ipv6_probe(memory_worker: bool) {
    const ID: &str = "dev.runewatt.tests.udp_ipv6_probe";
    // plugins/build.sh builds the fixture with the workspace but leaves it out of pkg/.
    let manifest = runewatt_pkg::Manifest::from_slice(
        &std::fs::read(plugins_dir().join("udp-ipv6-probe/pkg/runewatt-plugin.json")).unwrap(),
    )
    .unwrap();
    let wasm = std::fs::read(plugins_dir().join("target/wasm32-wasip2/release/udp_ipv6_probe.wasm"))
        .or_else(|_| std::fs::read(plugins_dir().join("udp-ipv6-probe/pkg/plugin.wasm")))
        .expect("build the udp-ipv6-probe fixture first (plugins/build.sh)");
    let pkg = Package::build(manifest, std::collections::BTreeMap::from([("plugin.wasm".into(), wasm)])).unwrap();
    let bridge = MemoryBridge::new();
    let policy = HostPolicy { lan_self_ips: Some(vec![]), lan_gateways: Some(vec![]), ..test_policy() };
    let mgr = if memory_worker {
        PluginManager::new(bridge.clone(), policy).unwrap().with_in_memory_worker()
    } else {
        manager(bridge.clone(), policy)
    };
    let nets = Arc::new(std::sync::Mutex::new(vec![]));
    let seen = nets.clone();
    let mgr = mgr.with_lan_network(Arc::new(move |_| {
        let answer = runewatt_lan::ScopedMdnsService {
            instance_name: "A1._matterc._udp.local.".into(),
            service_type: "_matterc._udp.local.".into(),
            hostname: "device.local.".into(),
            endpoints: vec![runewatt_lan::Udp6Endpoint { address: "fe80::1234".into(), port: 5540, scope_id: 12 }],
            txt: vec![],
        };
        let net = runewatt_lan::FakeNet::new()
            .mdns6(answer)
            .udp6("fe80::1234", 5540, 12, |data| vec![data.to_vec()])
            .udp6("fe80::1234", 5540, 13, |data| vec![data.to_vec()]);
        seen.lock().unwrap().push(net.udp6_handle());
        Box::new(net)
    }));
    let caps = vec!["lan:udp:{config.hosts}:5540".into(), "lan:discover:mdns:_matterc._udp.local.".into()];
    let config = json!({"hosts":["fe80::1234%12"]});
    mgr.load(&pkg, &caps, config).await.unwrap();
    async fn invoke(bridge: &MemoryBridge, service: &str, data: Value) -> Value {
        bridge.call(call("udp_ipv6_probe", service, data, &[], true)).await.unwrap().unwrap()
    }
    let found = invoke(&bridge, "browse", json!({})).await;
    assert_eq!(found["value"][0]["endpoints"], json!([{"address":"fe80::1234","port":5540,"scope":12}]), "{found}");
    let opened = invoke(&bridge, "open", json!({})).await;
    assert_eq!(opened["ok"], true, "{opened}");
    assert!(opened["value"]["port"].as_u64().unwrap() > 0);
    assert_eq!(invoke(&bridge, "send", json!({"scope":13})).await["ok"], false);
    assert_eq!(invoke(&bridge, "send", json!({"scope":12,"size":1232})).await["ok"], true);
    let received = invoke(&bridge, "receive", json!({})).await;
    assert_eq!(received["ok"], true, "{received}");
    assert_eq!(received["value"]["datagram"]["address"], "fe80::1234");
    assert_eq!(received["value"]["datagram"]["scope"], 12);
    assert_eq!(received["value"]["datagram"]["port"], 5540);
    assert_eq!(received["value"]["datagram"]["data"].as_array().unwrap().len(), 1232);
    assert_eq!(invoke(&bridge, "receive", json!({"max":2049})).await["ok"], false);
    assert_eq!(invoke(&bridge, "receive", json!({"timeout":101})).await["ok"], false);
    assert_eq!(invoke(&bridge, "send", json!({"size":1233})).await["ok"], false);
    let net = nets.lock().unwrap()[0].clone();
    mgr.set_config(ID, pkg.manifest().config_schema.as_ref(), json!({"hosts":["fe80::1234%13"]})).await.unwrap();
    wait_running(&mgr, ID).await;
    assert!(net.bound_ports().is_empty(), "config replacement must close old scoped sockets");
    assert_eq!(invoke(&bridge, "port", json!({"id":0})).await["ok"], false);
    assert_eq!(invoke(&bridge, "open", json!({})).await["ok"], true);
    assert_eq!(invoke(&bridge, "send", json!({"scope":12})).await["ok"], false);
    assert_eq!(invoke(&bridge, "send", json!({"scope":13})).await["ok"], true);
    mgr.unload(ID).await.unwrap();
    assert!(net.bound_ports().is_empty());
    // Reloading with revoked approvals cannot recover old authority or sockets.
    mgr.load(&pkg, &[], json!({"hosts":["fe80::1234%13"]})).await.unwrap();
    let denied = invoke(&bridge, "open", json!({})).await;
    assert_eq!(denied["ok"], false, "{denied}");
    mgr.unload(ID).await.unwrap();

    // An import must name the exact additive extension in its manifest even when
    // the base UDP extension and all destination grants are approved.
    let dir = tempfile::tempdir().unwrap();
    let mut manifest = serde_json::to_value(pkg.manifest()).unwrap();
    manifest["extensions"].as_array_mut().unwrap().retain(|e| e != "runewatt:udp@0.3.0");
    std::fs::write(dir.path().join("runewatt-plugin.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(dir.path().join("plugin.wasm"), pkg.wasm()).unwrap();
    let undeclared = Package::pack_dir(dir.path()).unwrap();
    let error = mgr.load(&undeclared, &caps, json!({"hosts":["fe80::1234%12"]})).await.unwrap_err();
    assert!(error.to_string().contains("runewatt:udp@0.3.0"), "{error}");
}

/// `runewatt:websocket` through the production bindings, host checks and IPC codec, on both
/// engines, in-process and behind the plugin worker protocol. The bridge is an in-memory echo
/// server; the network rules behind it are runewatt-server's tests.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn websocket_probe_connects_bounds_and_closes_in_production_host() {
    production_websocket_probe(false, runewatt_plugin_host::EngineKind::Cranelift).await;
    production_websocket_probe(false, runewatt_plugin_host::EngineKind::Pulley).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn websocket_probe_connects_bounds_and_closes_in_memory_worker() {
    production_websocket_probe(true, test_policy().engine).await;
}
async fn production_websocket_probe(memory_worker: bool, engine: runewatt_plugin_host::EngineKind) {
    use runewatt_plugin_host::bridge::{WebSocket, WebSocketRequest};
    use runewatt_plugin_host::testing::{MemoryWebSocket, WsPeer};
    const ID: &str = "dev.runewatt.tests.websocket_probe";
    // plugins/build.sh builds the fixture with the workspace but leaves it out of pkg/.
    let manifest = runewatt_pkg::Manifest::from_slice(
        &std::fs::read(plugins_dir().join("websocket-probe/pkg/runewatt-plugin.json")).unwrap(),
    )
    .unwrap();
    let wasm = std::fs::read(plugins_dir().join("target/wasm32-wasip2/release/websocket_probe.wasm"))
        .expect("build the websocket-probe fixture first (plugins/build.sh)");
    let pkg = Package::build(manifest, std::collections::BTreeMap::from([("plugin.wasm".into(), wasm)])).unwrap();
    let bridge = MemoryBridge::new();
    let peers = Arc::new(std::sync::Mutex::new(Vec::<WsPeer>::new()));
    let seen = peers.clone();
    bridge.set_websockets(Arc::new(move |req: &WebSocketRequest| {
        let peer = WsPeer::echo();
        seen.lock().unwrap().push(peer.clone());
        Ok((req.protocols.first().cloned(), Box::new(MemoryWebSocket::new(peer)) as Box<dyn WebSocket>))
    }));
    let policy = HostPolicy { engine, ..test_policy() };
    let mgr = if memory_worker {
        PluginManager::new(bridge.clone(), policy).unwrap().with_in_memory_worker()
    } else {
        manager(bridge.clone(), policy)
    };
    let caps = vec!["network:http".to_string()];
    mgr.load(&pkg, &caps, json!({"account":"a"})).await.unwrap();
    async fn invoke(bridge: &MemoryBridge, service: &str, data: Value) -> Value {
        bridge.call(call("websocket_probe", service, data, &[], true)).await.unwrap().unwrap()
    }
    let url = "wss://push.example.com/mqtt?X-Amz-Signature=abc";
    let opened = invoke(&bridge, "connect", json!({"url": url, "protocols": ["mqtt"]})).await;
    assert_eq!(opened["value"]["protocol"], "mqtt", "{opened}");
    let id = opened["value"]["id"].clone();
    assert_eq!(invoke(&bridge, "send", json!({"id": id, "text": "hello"})).await["ok"], true);
    assert_eq!(invoke(&bridge, "send", json!({"id": id, "size": 3})).await["ok"], true);
    let got = invoke(&bridge, "drain", json!({"id": id})).await;
    assert_eq!(got["value"], json!([{"text": "hello"}, {"binary": [0xa5, 0xa5, 0xa5]}]), "{got}");
    let big = invoke(&bridge, "send", json!({"id": id, "size": (1 << 20) + 1})).await;
    assert_eq!(big["ok"], false, "{big}");
    // The server closing is delivered once, as the last event.
    peers.lock().unwrap()[0].push(runewatt_plugin_host::bridge::WsEvent::Closed { code: 1001, reason: "bye".into() });
    let closed = invoke(&bridge, "receive", json!({"id": id, "timeout": 500})).await;
    assert_eq!(closed["value"]["event"], json!({"closed": 1001, "reason": "bye"}), "{closed}");
    assert_eq!(invoke(&bridge, "receive", json!({"id": id})).await["ok"], false);
    // Destinations follow the HTTP rules; none of these reach the bridge.
    let before = bridge.websocket_requests().len();
    for url in ["wss://evil.example/mqtt", "ws://push.example.com/mqtt", "wss://u:p@push.example.com/mqtt"] {
        assert_eq!(invoke(&bridge, "connect", json!({"url": url})).await["ok"], false, "{url}");
    }
    let host_header = json!({"url": url, "headers": {"Sec-WebSocket-Key": "x"}});
    assert_eq!(invoke(&bridge, "connect", host_header).await["ok"], false);
    assert_eq!(bridge.websocket_requests().len(), before);
    // Four sockets at a time.
    for _ in 0..4 {
        assert_eq!(invoke(&bridge, "connect", json!({"url": url})).await["ok"], true);
    }
    let fifth = invoke(&bridge, "connect", json!({"url": url})).await;
    assert_eq!(fifth["ok"], false, "{fifth}");
    let open = || peers.lock().unwrap().iter().filter(|p| p.dropped() == 0).count();
    assert_eq!(open(), 4);
    assert_eq!(invoke(&bridge, "close", json!({"id": 2, "code": 4000, "reason": "done"})).await["ok"], true);
    assert_eq!(peers.lock().unwrap()[2].closed(), Some((4000, "done".into())));
    assert_eq!(open(), 3);
    // Reconfiguring closes them all; so does stopping.
    mgr.set_config(ID, pkg.manifest().config_schema.as_ref(), json!({"account":"b"})).await.unwrap();
    wait_running(&mgr, ID).await;
    assert_eq!(open(), 0, "reconfiguring closes every socket");
    assert_eq!(invoke(&bridge, "connect", json!({"url": url})).await["ok"], true);
    assert_eq!(open(), 1);
    mgr.unload(ID).await.unwrap();
    assert_eq!(open(), 0, "stopping closes every socket");
    // Without the network:http approval nothing connects.
    mgr.load(&pkg, &[], json!({})).await.unwrap();
    assert_eq!(invoke(&bridge, "connect", json!({"url": url})).await["ok"], false);
    mgr.unload(ID).await.unwrap();

    // The import needs the extension declared.
    let dir = tempfile::tempdir().unwrap();
    let mut manifest = serde_json::to_value(pkg.manifest()).unwrap();
    manifest["extensions"] = json!([]);
    std::fs::write(dir.path().join("runewatt-plugin.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(dir.path().join("plugin.wasm"), pkg.wasm()).unwrap();
    let undeclared = Package::pack_dir(dir.path()).unwrap();
    let error = mgr.load(&undeclared, &caps, json!({})).await.unwrap_err();
    assert!(error.to_string().contains("runewatt:websocket@0.1.0"), "{error}");
}

/// `runewatt:smtp` through the production bindings, host checks and IPC codec, on both
/// engines, in-process and behind the plugin worker protocol, with the real email plugin.
/// The bridge's mail server greets but offers no STARTTLS, so the session must stop before
/// the password; TLS sessions and the network rules are the host's and runewatt-server's
/// unit tests.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn email_reaches_smtp_through_the_production_host() {
    production_email(false, runewatt_plugin_host::EngineKind::Cranelift).await;
    production_email(false, runewatt_plugin_host::EngineKind::Pulley).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn email_reaches_smtp_through_the_in_memory_worker() {
    production_email(true, test_policy().engine).await;
}

/// A mail server that answers each command line with the next reply, then hangs up.
struct ScriptedSmtp {
    pending: Vec<u8>,
    replies: std::collections::VecDeque<&'static str>,
    heard: Arc<std::sync::Mutex<Vec<u8>>>,
}
impl std::io::Read for ScriptedSmtp {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf.len().min(self.pending.len());
        buf[..n].copy_from_slice(&self.pending[..n]);
        self.pending.drain(..n);
        Ok(n)
    }
}
impl std::io::Write for ScriptedSmtp {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.heard.lock().unwrap().extend_from_slice(buf);
        if buf.ends_with(b"\r\n")
            && let Some(reply) = self.replies.pop_front()
        {
            self.pending.extend_from_slice(reply.as_bytes());
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl runewatt_plugin_host::bridge::SmtpStream for ScriptedSmtp {
    fn set_timeout(&mut self, _: Option<Duration>) -> std::io::Result<()> {
        Ok(())
    }
}

async fn production_email(memory_worker: bool, engine: runewatt_plugin_host::EngineKind) {
    use runewatt_plugin_host::bridge::SmtpStream;
    const ID: &str = "runewatt.email";
    const PASSWORD: &str = "app-password-1";
    let manifest = runewatt_pkg::Manifest::from_slice(
        &std::fs::read(plugins_dir().join("email/pkg/runewatt-plugin.json")).unwrap(),
    )
    .unwrap();
    let wasm = std::fs::read(plugins_dir().join("target/wasm32-wasip2/release/email.wasm"))
        .expect("build the email plugin first (plugins/build.sh)");
    let icon = std::fs::read(plugins_dir().join("email/pkg/assets/icon.svg")).unwrap();
    let pkg = Package::build(
        manifest,
        std::collections::BTreeMap::from([("plugin.wasm".into(), wasm), ("assets/icon.svg".into(), icon.clone())]),
    )
    .unwrap();
    let bridge = MemoryBridge::new();
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    let ears = heard.clone();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
    bridge.set_smtp(
        Arc::new(move |_: &str, _: u16| -> runewatt_plugin_host::bridge::BridgeResult<Box<dyn SmtpStream>> {
            Ok(Box::new(ScriptedSmtp {
                pending: b"220 mail.example.com ESMTP\r\n".to_vec(),
                replies: ["250-mail.example.com\r\n250 AUTH PLAIN LOGIN\r\n", "221 bye\r\n"].into(),
                heard: ears.clone(),
            }))
        }),
        Arc::new(tls),
    );
    let policy = HostPolicy { engine, ..test_policy() };
    let mgr = if memory_worker {
        PluginManager::new(bridge.clone(), policy).unwrap().with_in_memory_worker()
    } else {
        manager(bridge.clone(), policy)
    };
    let config = json!({"host":"smtp.example.com", "port":587, "security":"starttls", "username":"me@example.com",
        "password":PASSWORD, "from":"me@example.com", "to":["you@example.org"]});
    let caps = vec!["network:http".to_string()];
    mgr.load(&pkg, &caps, config.clone()).await.unwrap();
    let status = || {
        let id =
            bridge.entity_ids().into_iter().find(|e| e.starts_with("sensor.") && e.contains("connection")).unwrap();
        bridge.state(&id).unwrap()
    };
    let error = bridge.call(call("email", "test_connection", json!({}), &[], true)).await.unwrap_err();
    assert!(error.to_string().contains("STARTTLS"), "{error}");
    assert_eq!(bridge.smtp_connects(), vec![(ID.to_string(), "smtp.example.com".to_string(), 587)]);
    let heard = String::from_utf8(heard.lock().unwrap().clone()).unwrap();
    assert!(heard.starts_with("EHLO "), "{heard}");
    assert!(!heard.contains("AUTH") && !heard.contains("MAIL FROM"), "nothing past EHLO without TLS: {heard}");
    assert_eq!(status().state, "needs_setup");
    // A message that fails the plugin's and host's checks never connects.
    let bad = json!({"message":"x", "subject":"a\r\nBcc: x@example.net"});
    assert!(bridge.call(call("email", "send", bad, &[], true)).await.is_err());
    assert_eq!(bridge.smtp_connects().len(), 1);
    mgr.unload(ID).await.unwrap();
    // Without the network:http approval nothing connects.
    mgr.load(&pkg, &[], config.clone()).await.unwrap();
    let error = bridge.call(call("email", "test_connection", json!({}), &[], true)).await.unwrap_err();
    assert!(matches!(error, BridgeError::Denied(_) | BridgeError::Invalid(_)), "{error}");
    assert_eq!(bridge.smtp_connects().len(), 1);
    mgr.unload(ID).await.unwrap();

    // The import needs the extension declared.
    let dir = tempfile::tempdir().unwrap();
    let mut manifest = serde_json::to_value(pkg.manifest()).unwrap();
    manifest["extensions"] = json!(["runewatt:lan@0.1.0"]);
    std::fs::write(dir.path().join("runewatt-plugin.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(dir.path().join("plugin.wasm"), pkg.wasm()).unwrap();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/icon.svg"), &icon).unwrap();
    let undeclared = Package::pack_dir(dir.path()).unwrap();
    let error = mgr.load(&undeclared, &caps, config).await.unwrap_err();
    assert!(error.to_string().contains("runewatt:smtp@0.1.0"), "{error}");
}
