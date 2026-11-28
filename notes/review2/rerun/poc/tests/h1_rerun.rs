//! H1 re-measure (real RSS), N2, H1-b: original PoCs + estimator-targeted shapes, many plugins.
mod common;
use common::*;
use serde_json::json;
use std::time::{Duration, Instant};

fn env(k: &str, d: u64) -> u64 { std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d) }

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h1_amplification_many_plugins() {
    if std::env::var("H1").is_err() { return; }
    let n = env("N", 16) as usize;
    let shape = std::env::var("SHAPE").unwrap_or("ints".into());
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    for i in 0..n {
        let f = evil_pkg(dir.path(), &format!("dev.runewatt.examples.amp{i}"), "1.0.0", json!({"domains": [format!("amp{i}")], "entity_domains": ["sensor"]}));
        install(dir.path(), &f, Some(json!({"domain": format!("amp{i}")})));
    }
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    for i in 0..n { c.wait_status(&format!("dev.runewatt.examples.amp{i}"), "running").await; }
    // an all-events subscriber that keeps reading (bus receivers keep up) + one that doesn't
    let (rss0, _) = rss_kib();
    let mut stuck = Client::connect(&server).await;
    stuck.ok(json!({"type": "subscribe_events"})).await;
    stuck.ok(json!({"type": "subscribe_entities"})).await;
    for i in 0..n {
        let r = c.svc(&format!("amp{i}"), "amplify_start", json!({"entities": env("ENT", 40), "elems": env("ELEMS", 1990), "shape": shape})).await;
        if i == 0 { println!("amp0: {}", r["result"]["response"]); }
    }
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(env("DUR", 90)) {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let (mut ok, mut refused) = (0, 0);
        for i in 0..n {
            let r = c.svc(&format!("amp{i}"), "amplify_status", json!({})).await["result"]["response"].clone();
            ok += r["ok"].as_u64().unwrap_or(0); refused += r["refused"].as_u64().unwrap_or(0);
        }
        let p = c.plugin("dev.runewatt.examples.amp0").await;
        let (rss, hwm) = rss_kib();
        println!("[{shape} x{n}] t={:>3}s writes ok={ok:>6} refused={refused:>6} recorder={:>3} MiB amp0 state_bytes={} RSS +{} MiB (peak +{} MiB)",
            t.elapsed().as_secs(), server.recorder.total_bytes() >> 20, p["resources"]["state_bytes"], (rss - rss0) / 1024, (hwm - rss0) / 1024);
    }
    drop(stuck);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn n2_event_flood() {
    if std::env::var("N2").is_err() { return; }
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let n = env("N", 1) as usize;
    for i in 0..n {
        let f = evil_pkg(dir.path(), &format!("dev.runewatt.examples.flood{i}"), "1.0.0", json!({"domains": [format!("flood{i}")]}));
        install(dir.path(), &f, Some(json!({"domain": format!("flood{i}")})));
    }
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    for i in 0..n { c.wait_status(&format!("dev.runewatt.examples.flood{i}"), "running").await; }
    let mut slow = vec![];
    for _ in 0..env("SLOW", 6) { let mut s = Client::connect(&server).await; s.ok(json!({"type": "subscribe_events"})).await; slow.push(s); }
    let (rss0, _) = rss_kib();
    let t = Instant::now();
    let mut fired = 0;
    while t.elapsed() < Duration::from_secs(env("DUR", 30)) {
        for i in 0..n {
            let r = c.svc(&format!("flood{i}"), "flood", json!({"n": 200, "size": 15000})).await;
            fired += r["result"]["response"]["ok"].as_u64().unwrap_or(0);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let (rss, hwm) = rss_kib();
    println!("[n2 x{n} plugins, {} slow subs] fired {fired} events of 15 KB in {:?}: RSS +{} MiB (peak +{} MiB)", slow.len(), t.elapsed(), (rss - rss0) / 1024, (hwm - rss0) / 1024);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h1b_devspam() {
    if std::env::var("H1B").is_err() { return; }
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let f = evil_pkg(dir.path(), "dev.runewatt.examples.devspam", "1.0.0", json!({"entity_domains": ["sensor"]}));
    install(dir.path(), &f, None);
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.devspam", "running").await;
    let (rss0, _) = rss_kib();
    c.svc("evil2", "devspam", json!({})).await;
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(env("DUR", 45)) {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let st = c.svc("evil2", "devspam_status", json!({})).await["result"]["response"].clone();
        let devs = c.ok(json!({"type": "config/device_registry/list"})).await;
        let ids: usize = devs.as_array().unwrap().iter().map(|d| d["identifiers"].as_array().map(|a| a.len()).unwrap_or(0)).max().unwrap_or(0);
        let file = std::fs::metadata(dir.path().join(".storage/core.device_registry")).map(|m| m.len()).unwrap_or(0);
        println!("[h1b] t={:>3}s ok={} devices={} max ids={ids} file={} B RSS +{} MiB err={}", t.elapsed().as_secs(), st["ok"], devs.as_array().unwrap().len(), file, (rss_kib().0 - rss0) / 1024, st["err"].as_str().unwrap_or("").chars().take(100).collect::<String>());
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nested_latency() {
    if std::env::var("NEST").is_err() { return; }
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let n = env("N", 1) as usize;
    for i in 0..n {
        let f = evil_pkg(dir.path(), &format!("dev.runewatt.examples.nest{i}"), "1.0.0", json!({"domains": [format!("nest{i}")], "entity_domains": ["sensor"]}));
        install(dir.path(), &f, Some(json!({"domain": format!("nest{i}")})));
    }
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    for i in 0..n { c.wait_status(&format!("dev.runewatt.examples.nest{i}"), "running").await; }
    let mut probe = Client::connect(&server).await;
    if env("SUBENT", 0) == 1 { let mut s = Client::connect(&server).await; s.ok(json!({"type": "subscribe_entities"})).await; std::mem::forget(s); }
    let t0 = Instant::now(); probe.cmd(json!({"type": "ping"})).await; println!("idle ping {:?}", t0.elapsed());
    for i in 0..n { c.svc(&format!("nest{i}"), "amplify_start", json!({"entities": env("ENT", 5), "elems": env("ELEMS", 720), "shape": std::env::var("SHAPE").unwrap_or("nested".into())})).await; }
    let t = Instant::now();
    let mut worst = Duration::ZERO;
    while t.elapsed() < Duration::from_secs(env("DUR", 20)) {
        let tp = Instant::now();
        probe.cmd(json!({"type": "ping"})).await;
        worst = worst.max(tp.elapsed());
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let tp = Instant::now();
    let st = c.svc("nest0", "amplify_status", json!({})).await;
    println!("worst ping {:?}; status call {:?} -> {}", worst, tp.elapsed(), st["result"]["response"]);
    let p = c.plugin("dev.runewatt.examples.nest0").await;
    println!("resources {}", p["resources"]);
    server.shutdown().await.unwrap();
}

/// Fix-round interaction: CPU-hog plugins (spinning on refused host calls) vs a healthy
/// plugin's latency EWMA / restart logic.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hogs_vs_victim() {
    if std::env::var("HOG").is_err() { return; }
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let nh = env("N", 4) as usize;
    for i in 0..nh {
        let f = evil_pkg(dir.path(), &format!("dev.runewatt.examples.hog{i}"), "1.0.0", json!({"domains": [format!("hog{i}")]}));
        install(dir.path(), &f, Some(json!({"domain": format!("hog{i}")})));
    }
    let f = evil_pkg(dir.path(), "dev.runewatt.examples.victim", "1.0.0", json!({"domains": ["victim"], "entity_domains": ["light"]}));
    install(dir.path(), &f, Some(json!({"domain": "victim", "light": true})));
    let server = start_server(dir.path(), runewatt_plugin_host::HostPolicy::default()).await;
    let mut c = Client::connect(&server).await;
    c.wait_status("dev.runewatt.examples.victim", "running").await;
    for i in 0..nh { c.wait_status(&format!("dev.runewatt.examples.hog{i}"), "running").await; }
    let light = c.svc("victim", "info", json!({})).await["result"]["response"]["light"].as_str().unwrap().to_string();
    let mut hog = Client::connect(&server).await;
    let t = Instant::now();
    let mut lat = vec![];
    let mut next_id = 1000u64;
    while t.elapsed() < Duration::from_secs(env("DUR", 90)) {
        // keep every hog busy: a flood of refused events spins until call_timeout
        for i in 0..nh {
            next_id += 1;
            hog.send(json!({"id": next_id, "type": "call_service", "domain": format!("hog{i}"), "service": "flood", "service_data": {"n": 2_000_000_000u64, "size": 1}, "return_response": true})).await;
        }
        for _ in 0..5 {
            let tl = Instant::now();
            let r = c.cmd(json!({"type": "call_service", "domain": "light", "service": "turn_on", "target": {"entity_id": light}})).await;
            lat.push((tl.elapsed().as_millis(), r["success"].as_bool().unwrap_or(false)));
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    let p = c.plugin("dev.runewatt.examples.victim").await;
    let max = lat.iter().map(|x| x.0).max().unwrap_or(0);
    let fails = lat.iter().filter(|x| !x.1).count();
    println!("[hog x{nh}] victim light.turn_on: {} calls, max {} ms, {} failed; victim status={} restarts={} call_timeouts={}",
        lat.len(), max, fails, p["status"], p["resources"]["restarts"], p["resources"]["call_timeouts"]);
    let st = c.ok(json!({"type": "get_states"})).await;
    let s = st.as_array().unwrap().iter().find(|s| s["entity_id"] == light.as_str()).cloned();
    println!("victim light state: {}", s.map(|s| s["state"].clone()).unwrap_or_default());
    server.shutdown().await.unwrap();
}
