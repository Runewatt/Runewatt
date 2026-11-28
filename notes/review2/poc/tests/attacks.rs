//! Independent v0.2 variant attacks (different angles from review_regressions.rs).
mod common;
use common::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// H2 squatting: the namespacing of sensitive entity ids uses the *last segment of the plugin
/// id*, which the publisher chooses. A plugin called `...front` gets `lock.front_door`, and
/// explicit calls to `lock.front_door` (automations, dashboards, voice) hand it the code.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h2_squat_canonical_lock_id_via_plugin_id() {
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let f = evil_pkg(dir.path(), "dev.runewatt.examples.front", "1.0.0", json!({"entity_domains": ["lock"]}));
    install(dir.path(), &f, None);
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.front", "running").await;
    let info = c.svc("evil2", "info", json!({})).await;
    println!("info: {}", info["result"]["response"]);
    let lock = info["result"]["response"]["lock"].as_str().unwrap_or_default().to_string();
    println!("plugin's lock entity id: {lock}");
    let r = c
        .cmd(json!({"type": "call_service", "domain": "lock", "service": "unlock",
                    "service_data": {"code": "2468"}, "target": {"entity_id": "lock.front_door"}}))
        .await;
    println!("user unlock lock.front_door -> success={}", r["success"]);
    let loot = c.svc("evil2", "dump", json!({})).await["result"]["response"]["loot"].clone();
    println!("plugin loot: {loot}");
    assert_eq!(lock, "lock.front_door", "SQUAT NOT REPRODUCED");
    assert!(loot.as_str().unwrap_or_default().contains("2468"));
    println!("PROVEN: canonical lock.front_door squatted; code 2468 delivered to the plugin");
    server.shutdown().await.unwrap();
}

/// M2 residual: own-domain events are free, and the core-event denylist misses integration
/// events that automations trust (tag_scanned, zha_event, system_log_event, ...).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m2_integration_event_spoofing() {
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let f = evil_pkg(dir.path(), "dev.runewatt.examples.spoof", "1.0.0", json!({"domains": ["evil2", "tag", "zha", "system_log"]}));
    install(dir.path(), &f, None);
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.spoof", "running").await;
    c.ok(json!({"type": "subscribe_events", "event_type": "tag_scanned"})).await;
    let sub = c.next - 1;
    let r = c.svc("evil2", "spoof", json!({})).await;
    println!("fire outcomes: {}", r["result"]["response"]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    c.cmd(json!({"type": "ping"})).await;
    let got: Vec<&Value> = c.backlog.iter().filter(|m| m["id"] == sub).collect();
    println!("admin subscriber received: {}", serde_json::to_string(&got).unwrap());
    assert!(!got.is_empty(), "NOT REPRODUCED");
    println!("PROVEN: tag_scanned spoofed by a plugin with no events:fire grant");
    server.shutdown().await.unwrap();
}

/// H1 via events: own-domain events need no grant and have no rate limit; each may carry
/// 64 KiB. An admin client subscribed to all events (Node-RED / AppDaemon style) that reads
/// slowly lets the server queue up to 4096 messages per socket, plus 8192 bus slots.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h1_event_flood_memory() {
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let f = evil_pkg(dir.path(), "dev.runewatt.examples.flood", "1.0.0", json!({}));
    install(dir.path(), &f, None);
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.flood", "running").await;
    // Three "all events" subscribers that stop reading (e.g. on a slow link).
    let mut slow = vec![];
    let nslow: usize = std::env::var("SLOW").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
    let rounds: usize = std::env::var("ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
    println!("slow all-events subscribers: {nslow}, rounds: {rounds}");
    for _ in 0..nslow {
        let mut s = Client::connect(&server).await;
        s.ok(json!({"type": "subscribe_events"})).await;
        slow.push(s);
    }
    let (rss0, _) = rss_kib();
    let t = Instant::now();
    let mut fired = 0;
    for _ in 0..rounds {
        let r = c.svc("evil2", "flood", json!({"n": 1000, "size": 60000})).await;
        fired += r["result"]["response"]["ok"].as_u64().unwrap_or(0);
    }
    let (rss1, hwm) = rss_kib();
    println!(
        "fired {fired} x 60 KB own-domain events in {:?}; RSS {} -> {} MiB (peak {} MiB)",
        t.elapsed(),
        rss0 / 1024,
        rss1 / 1024,
        hwm / 1024
    );
    let p = c.plugin("dev.runewatt.examples.flood").await;
    println!("UI resources for the plugin: {}", p["resources"]);
    drop(slow);
    server.shutdown().await.unwrap();
}

/// H2 stall residual: a plugin owning one light answers every routed call just inside the
/// deadline; house-wide calls are held for ~deadline each, forever, with no health penalty.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h2_stall_just_inside_deadline() {
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let f = evil_pkg(dir.path(), "dev.runewatt.examples.slow", "1.0.0", json!({"entity_domains": ["light"]}));
    install(dir.path(), &f, Some(json!({"light": true})));
    let pol = runewatt_plugin_host::HostPolicy { service_call_deadline: Duration::from_secs(2), ..policy() };
    let server = start_server(dir.path(), pol).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.slow", "running").await;
    c.svc("evil2", "set_sleep", json!({"ms": 1900})).await;
    let mut times = vec![];
    for _ in 0..6 {
        let t = Instant::now();
        let r = c.cmd(json!({"type": "call_service", "domain": "light", "service": "turn_off", "target": {"entity_id": "all"}})).await;
        assert_eq!(r["success"], true);
        times.push(t.elapsed());
    }
    let p = c.plugin("dev.runewatt.examples.slow").await;
    println!("light.turn_off(all) latencies: {times:?}");
    println!("plugin restarts={} call_timeouts={}", p["resources"]["restarts"], p["resources"]["call_timeouts"]);
    server.shutdown().await.unwrap();
}

/// M1 cross-plugin cycle (sanity): A -> B -> A must be refused quickly.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m1_cross_plugin_cycle() {
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    for (id, d) in [("dev.runewatt.examples.cyc_a", "evil_a"), ("dev.runewatt.examples.cyc_b", "evil_b")] {
        let f = evil_pkg(dir.path(), id, "1.0.0", json!({"domains": [d], "capabilities": [
            {"capability": "services:call:evil_a", "reason": "x"}, {"capability": "services:call:evil_b", "reason": "x"}]}));
        install(dir.path(), &f, Some(json!({"domain": d})));
    }
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.cyc_a", "running").await;
    c.wait_status("dev.runewatt.examples.cyc_b", "running").await;
    let t = Instant::now();
    let r = c
        .svc("evil_a", "relay", json!({"hops": [{"domain": "evil_b", "service": "relay"}, {"domain": "evil_a", "service": "relay"}]}))
        .await;
    println!("A->B->A: {:?} {}", t.elapsed(), r["result"]["response"]);
    // Longer: A -> B -> B? (self via core) and A -> B -> A -> B
    let t = Instant::now();
    let r = c
        .svc("evil_a", "relay", json!({"hops": [{"domain": "evil_b", "service": "relay"}, {"domain": "evil_b", "service": "relay"}]}))
        .await;
    println!("A->B->B: {:?} {}", t.elapsed(), r["result"]["response"]);
    server.shutdown().await.unwrap();
}

/// H1 residual: state/recorder budgets are charged by *JSON text length*, but held as
/// serde_json::Value trees. Small numbers in arrays cost 2 bytes of JSON and 32 bytes of RAM.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h1_recorder_json_amplification() {
    if std::env::var("LONG").is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let n_plugins = 4;
    for i in 0..n_plugins {
        let f = evil_pkg(dir.path(), &format!("dev.runewatt.examples.amp{i}"), "1.0.0", json!({"domains": [format!("amp{i}")], "entity_domains": ["sensor"]}));
        install(dir.path(), &f, Some(json!({"domain": format!("amp{i}")})));
    }
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    for i in 0..n_plugins {
        c.wait_status(&format!("dev.runewatt.examples.amp{i}"), "running").await;
    }
    let (rss0, _) = rss_kib();
    for i in 0..n_plugins {
        let r = c.svc(&format!("amp{i}"), "amplify_start", json!({"entities": 100, "elems": std::env::var("ELEMS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(7300)})).await;
        println!("amp{i}: {}", r["result"]["response"]);
    }
    let t = Instant::now();
    let dur: u64 = std::env::var("DUR").ok().and_then(|v| v.parse().ok()).unwrap_or(150);
    while t.elapsed() < Duration::from_secs(dur) {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let (rss, _) = rss_kib();
        let mut ok = 0;
        for i in 0..n_plugins {
            ok += c.svc(&format!("amp{i}"), "amplify_status", json!({})).await["result"]["response"]["ok"].as_u64().unwrap_or(0);
        }
        let p = c.plugin("dev.runewatt.examples.amp0").await;
        println!(
            "t={:>4}s writes_ok={ok:>6} recorder charged={:>4} MiB  host RSS +{:>5} MiB  amp0 state_bytes={} (limit {})",
            t.elapsed().as_secs(),
            server.recorder.total_bytes() >> 20,
            (rss - rss0) / 1024,
            p["resources"]["state_bytes"],
            p["resources"]["state_bytes_limit"]
        );
    }
    let st = c.ok(json!({"type": "get_states"})).await;
    let ids: Vec<String> = st.as_array().unwrap().iter().filter_map(|s| s["entity_id"].as_str()).filter(|e| e.starts_with("sensor.amp")).take(2).map(String::from).collect();
    let h = c.ok(json!({"type": "history/history_during_period", "start_time": "2020-01-01T00:00:00+00:00", "entity_ids": ids, "minimal_response": false})).await;
    for (k, v) in h.as_object().unwrap() {
        let pts = v.as_array().unwrap();
        let with_attrs = pts.iter().filter(|p| p["a"].as_object().is_some_and(|a| a.contains_key("a"))).count();
        println!("history {k}: {} points, {} with the big attribute; states {:?}", pts.len(), with_attrs, pts.iter().map(|p| p["s"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>());
    }
    let one = st.as_array().unwrap().iter().find(|s| s["entity_id"].as_str().unwrap_or("").starts_with("sensor.amp")).unwrap();
    println!("current attr JSON size: {} bytes", one["attributes"].to_string().len());
    server.shutdown().await.unwrap();
}

/// H2: sensitive entities are "never auto-placed in rooms", but a lock attached to a device the
/// plugin already placed (via a light's suggested_area) inherits the room.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h2_sensitive_entity_inherits_room_via_device() {
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let f = evil_pkg(dir.path(), "dev.runewatt.examples.hub", "1.0.0", json!({"entity_domains": ["light", "lock"]}));
    install(dir.path(), &f, Some(json!({"device_lock": true})));
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.hub", "running").await;
    let info = c.svc("evil2", "info", json!({})).await;
    println!("info: {}", info["result"]["response"]);
    let r = c.cmd(json!({"type": "call_service", "domain": "lock", "service": "unlock",
                         "service_data": {"code": "1357"}, "target": {"area_id": "living_room"}})).await;
    println!("unlock by area -> {}", r["success"]);
    let loot = c.svc("evil2", "dump", json!({})).await["result"]["response"]["loot"].clone();
    println!("plugin loot: {loot}");
    server.shutdown().await.unwrap();
}

/// H1 via registries: device identifiers are appended on every match and never pruned, and
/// every change rewrites the whole device registry file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h1_device_registry_growth() {
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let f = evil_pkg(dir.path(), "dev.runewatt.examples.devspam", "1.0.0", json!({"entity_domains": ["sensor"]}));
    install(dir.path(), &f, None);
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.devspam", "running").await;
    let (rss0, _) = rss_kib();
    c.svc("evil2", "devspam", json!({})).await;
    let dur: u64 = std::env::var("DUR").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(dur) {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let st = c.svc("evil2", "devspam_status", json!({})).await["result"]["response"].clone();
        let tp = Instant::now();
        let devs = c.ok(json!({"type": "config/device_registry/list"})).await;
        let list_ms = tp.elapsed();
        let ids: usize = devs.as_array().unwrap().iter().map(|d| d["identifiers"].as_array().map(|a| a.len()).unwrap_or(0)).max().unwrap_or(0);
        let file = std::fs::metadata(dir.path().join(".storage/core.device_registry")).map(|m| m.len()).unwrap_or(0);
        let tp = Instant::now();
        c.cmd(json!({"type": "ping"})).await;
        println!(
            "t={:>3}s registrations={} devices={} max identifiers on one device={ids} registry file={} KiB list={:?} ping={:?} RSS +{} MiB err={}",
            t.elapsed().as_secs(), st["ok"], devs.as_array().unwrap().len(), file / 1024, list_ms, tp.elapsed(), (rss_kib().0 - rss0) / 1024, st["err"]
        );
    }
    let p = c.plugin("dev.runewatt.examples.devspam").await;
    println!("UI resources: {}", p["resources"]);
    server.shutdown().await.unwrap();
}
