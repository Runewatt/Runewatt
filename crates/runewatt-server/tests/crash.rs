//! Killing the server process at any moment (the OOM killer, `kill -9`, a crash) never damages
//! what it keeps. The real binary runs under load (state writes for history, new tokens,
//! automation saves, automation runs for traces) and is killed at a different point each time,
//! then started again on the same config folder. After every kill:
//!
//! - nothing is treated as damaged: no `.corrupt-` copy anywhere, and both databases pass
//!   `PRAGMA quick_check`;
//! - history on disk only grows;
//! - every token the server confirmed creating still works, every one it confirmed revoking
//!   stays revoked, and every automation it confirmed saving comes back as that version or a
//!   later one it was sent.
//!
//! A process kill keeps whatever reached the OS, so this is stricter than a power cut needs to
//! be: nothing at all may go missing once confirmed. `RUNEWATT_CRASH_CYCLES` sets the number of
//! kills (default 5).

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_runewatt-server");
const AUTOMATIONS: u64 = 4;

fn cycles() -> u64 {
    std::env::var("RUNEWATT_CRASH_CYCLES").ok().and_then(|v| v.parse().ok()).unwrap_or(5)
}

struct Running {
    child: Child,
    base: String,
    log: PathBuf,
}

/// A failing check must not leave a server running (on Windows it would also hold the test's
/// output pipe open).
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts the server on a free port and waits for it to say where it listens.
fn spawn(dir: &Path, logs: &Path, cycle: u64) -> Running {
    let log = logs.join(format!("cycle-{cycle}.log"));
    let mut child = Command::new(BIN)
        .arg("-c")
        .arg(dir)
        .args(["--bind", "127.0.0.1:0", "--no-plugins", "--no-demo"])
        .env("RUST_LOG", "warn")
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&log).unwrap())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // Keep reading after the address, so the server never blocks on a full pipe.
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(addr) = line.trim().strip_prefix("Listening on ") {
                let _ = tx.send(addr.to_owned());
            }
        }
    });
    match rx.recv_timeout(Duration::from_secs(90)) {
        Ok(base) => Running { child, base, log },
        Err(_) => {
            let _ = child.kill();
            panic!("cycle {cycle}: the server didn't start\n{}", std::fs::read_to_string(&log).unwrap_or_default());
        }
    }
}

/// Every file in the config folder that was kept as a damaged copy.
fn damaged(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_owned()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if e.file_name().to_string_lossy().contains(".corrupt-") {
                out.push(p.display().to_string());
            }
        }
    }
    out
}

/// `quick_check` of a database the server keeps, and its row count from `count_sql`.
fn check_db(path: &Path, count_sql: &str) -> (String, i64) {
    if !path.exists() {
        return ("ok".into(), 0);
    }
    let c = rusqlite::Connection::open(path).unwrap();
    let check = c.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0)).unwrap_or_else(|e| e.to_string());
    let n = c.query_row(count_sql, [], |r| r.get(0)).unwrap_or(-1);
    (check, n)
}

/// What the load confirmed (or sent) before the kill.
#[derive(Default)]
struct Seen {
    /// Tokens the server confirmed creating and hasn't been asked to revoke: (id, secret).
    tokens: Vec<(String, String)>,
    /// Tokens it confirmed revoking.
    revoked: Vec<String>,
    /// Per automation: the last version the server confirmed saving, and the last one sent.
    automations: HashMap<u64, (u64, u64)>,
    states: u64,
    runs: u64,
}

fn automation(id: u64, version: u64) -> Value {
    json!({"id": format!("crash_{id}"), "alias": format!("Crash {id} v{version}"), "mode": "parallel", "max": 20,
        "triggers": [{"trigger": "event", "event_type": format!("crash_go_{id}")}],
        "actions": [{"event": "crash_done"}]})
}

/// Load until `stop`: four tasks, each writing something the server keeps (history, the auth
/// store, the automations file, run traces).
async fn load(base: String, token: String, seen: Arc<Mutex<Seen>>, stop: Arc<AtomicBool>, version: Arc<Mutex<u64>>) {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(5)).build().unwrap();
    let states = {
        let (http, base, token, seen, stop) = (http.clone(), base.clone(), token.clone(), seen.clone(), stop.clone());
        tokio::spawn(async move {
            let mut i = 0u64;
            while !stop.load(Relaxed) {
                i += 1;
                let r = http
                    .post(format!("{base}/api/states/sensor.crash_{}", i % 8))
                    .bearer_auth(&token)
                    .json(&json!({"state": i.to_string()}))
                    .send()
                    .await;
                if r.is_ok_and(|r| r.status().is_success()) {
                    seen.lock().unwrap().states += 1;
                }
            }
        })
    };
    let tokens = {
        let (http, base, token, seen, stop) = (http.clone(), base.clone(), token.clone(), seen.clone(), stop.clone());
        tokio::spawn(async move {
            let mut n = 0u64;
            while !stop.load(Relaxed) {
                n += 1;
                // Keep under the per-user cap by revoking the oldest. One whose revoke isn't
                // confirmed is in doubt, so it's dropped from both lists.
                let oldest = {
                    let mut s = seen.lock().unwrap();
                    (s.tokens.len() > 100).then(|| s.tokens.remove(0))
                };
                if let Some((id, secret)) = oldest {
                    let r = http.delete(format!("{base}/api/runewatt/tokens/{id}")).bearer_auth(&token).send().await;
                    if r.is_ok_and(|r| r.status().is_success()) {
                        seen.lock().unwrap().revoked.push(secret);
                    }
                    continue;
                }
                let r = http
                    .post(format!("{base}/api/runewatt/tokens"))
                    .bearer_auth(&token)
                    .json(&json!({"name": format!("crash {n}"), "scopes": ["config:read"], "expires_in_days": 30}))
                    .send()
                    .await;
                let Ok(r) = r else { continue };
                if !r.status().is_success() {
                    continue;
                }
                if let Ok(v) = r.json::<Value>().await
                    && let (Some(t), Some(id)) = (v["token"].as_str(), v["record"]["id"].as_str())
                {
                    seen.lock().unwrap().tokens.push((id.to_owned(), t.to_owned()));
                }
            }
        })
    };
    let saves = {
        let (http, base, token, seen, stop) = (http.clone(), base.clone(), token.clone(), seen.clone(), stop.clone());
        tokio::spawn(async move {
            while !stop.load(Relaxed) {
                let v = {
                    let mut v = version.lock().unwrap();
                    *v += 1;
                    *v
                };
                let id = v % AUTOMATIONS;
                seen.lock().unwrap().automations.entry(id).or_default().1 = v;
                let r = http
                    .put(format!("{base}/api/runewatt/automations/crash_{id}"))
                    .bearer_auth(&token)
                    .json(&automation(id, v))
                    .send()
                    .await;
                if r.is_ok_and(|r| r.status().is_success()) {
                    seen.lock().unwrap().automations.entry(id).or_default().0 = v;
                }
            }
        })
    };
    let runs = {
        let (http, base, token, seen, stop) = (http.clone(), base.clone(), token.clone(), seen.clone(), stop.clone());
        tokio::spawn(async move {
            let mut i = 0u64;
            while !stop.load(Relaxed) {
                i += 1;
                let r = http
                    .post(format!("{base}/api/events/crash_go_{}", i % AUTOMATIONS))
                    .bearer_auth(&token)
                    .json(&json!({}))
                    .send()
                    .await;
                if r.is_ok_and(|r| r.status().is_success()) {
                    seen.lock().unwrap().runs += 1;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let _ = tokio::join!(states, tokens, saves, runs);
}

/// After a restart: every confirmed token works, confirmed revokes hold, and every automation
/// is the version it confirmed or a later one it was sent.
async fn verify(base: &str, owner: &str, seen: &Mutex<Seen>, cycle: u64) {
    let (tokens, revoked, automations) = {
        let s = seen.lock().unwrap();
        (s.tokens.clone(), s.revoked.iter().rev().take(5).cloned().collect::<Vec<_>>(), s.automations.clone())
    };
    let http = reqwest::Client::builder().timeout(Duration::from_secs(10)).build().unwrap();
    for (id, t) in &tokens {
        let r = http.get(format!("{base}/api/")).bearer_auth(t).send().await.unwrap();
        assert!(r.status().is_success(), "cycle {cycle}: confirmed token {id} stopped working: {}", r.status());
    }
    // The newest few: they are the ones a kill could lose, and ten failed logins from one
    // address get it blocked for a while.
    for t in &revoked {
        let r = http.get(format!("{base}/api/")).bearer_auth(t).send().await.unwrap();
        assert_eq!(r.status(), 401, "cycle {cycle}: a revoked token works again");
    }
    for (id, (confirmed, sent)) in &automations {
        let r =
            http.get(format!("{base}/api/runewatt/automations/crash_{id}")).bearer_auth(owner).send().await.unwrap();
        let status = r.status();
        let v: Value = r.json().await.unwrap_or(Value::Null);
        if *confirmed == 0 && !status.is_success() {
            continue; // never confirmed, never landed
        }
        assert!(status.is_success(), "cycle {cycle}: confirmed automation crash_{id} is gone: {status}");
        let alias = v["config"]["alias"].as_str().unwrap_or_default();
        let got: u64 = alias.rsplit_once(" v").and_then(|(_, n)| n.parse().ok()).unwrap_or(0);
        assert!(
            got >= *confirmed && got <= *sent && got % AUTOMATIONS == *id,
            "cycle {cycle}: crash_{id} came back as {alias:?}; confirmed v{confirmed}, last sent v{sent}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn killing_the_process_under_load_loses_and_damages_nothing() {
    runewatt_pkg::net::ensure_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    let logs = tempfile::tempdir().unwrap();
    // The first start onboards and leaves the owner's token in the config folder.
    let mut first = Some(spawn(dir.path(), logs.path(), 0));
    let owner =
        std::fs::read_to_string(dir.path().join(runewatt_server::INITIAL_TOKEN_FILE)).unwrap().trim().to_owned();

    let seen = Arc::new(Mutex::new(Seen::default()));
    let version = Arc::new(Mutex::new(0u64));
    let mut history_rows = 0i64;
    // xorshift: a different, repeatable kill point every cycle.
    let mut rng = 0x9E37_79B9_7F4A_7C15u64;
    for cycle in 0..cycles() {
        let mut server = first.take().unwrap_or_else(|| spawn(dir.path(), logs.path(), cycle));
        verify(&server.base, &owner, &seen, cycle).await;

        let stop = Arc::new(AtomicBool::new(false));
        let task = tokio::spawn(load(server.base.clone(), owner.clone(), seen.clone(), stop.clone(), version.clone()));
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        tokio::time::sleep(Duration::from_millis(300 + rng % 1700)).await;
        server.child.kill().unwrap();
        server.child.wait().unwrap();
        stop.store(true, Relaxed);
        task.await.unwrap();

        let bad = damaged(dir.path());
        let log = std::fs::read_to_string(&server.log).unwrap_or_default();
        assert!(bad.is_empty(), "cycle {cycle}: treated as damaged after a kill: {bad:?}\n{log}");
        let (check, rows) = check_db(&dir.path().join("history.db"), "SELECT count(*) FROM states");
        assert_eq!(check, "ok", "cycle {cycle}: history.db\n{log}");
        assert!(rows >= history_rows, "cycle {cycle}: history went from {history_rows} rows to {rows}");
        history_rows = rows;
        let (check, _) = check_db(&dir.path().join("traces.db"), "SELECT 0");
        assert_eq!(check, "ok", "cycle {cycle}: traces.db\n{log}");
        let s = seen.lock().unwrap();
        println!(
            "CRASH cycle {cycle}: {} states, {} live and {} revoked tokens, {} automation saves, {} runs confirmed so far; {rows} history rows on disk",
            s.states,
            s.tokens.len(),
            s.revoked.len(),
            s.automations.values().map(|(c, _)| c).max().unwrap_or(&0),
            s.runs
        );
    }
    let server = spawn(dir.path(), logs.path(), cycles());
    verify(&server.base, &owner, &seen, cycles()).await;
    drop(server);
    let s = seen.lock().unwrap();
    assert!(!s.tokens.is_empty() && s.states > 0 && history_rows > 0, "the load never got going");
}
