//! A flood of connections can't use up the server's file handles (docs/resilience.md,
//! "Connections"). The real binary runs with a limit of 256 open files, and 400 clients connect
//! at once. The connection cap (half the limit) keeps the rest for the server itself, so a save
//! made meanwhile still lands. Before the cap, the flood took every file handle: saves failed
//! with "too many open files", and so did accepting anyone else.
#![cfg(unix)]
#![allow(unsafe_code, reason = "pre_exec, to set the server's open-file limit")]

use futures::{SinkExt, StreamExt};
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const BIN: &str = env!("CARGO_BIN_EXE_runewatt-server");

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_connection_flood_leaves_file_handles_for_saves() {
    runewatt_pkg::net::ensure_crypto_provider();
    let began = std::time::Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    let mut cmd = Command::new(BIN);
    cmd.arg("-c")
        .arg(dir.path().join("config"))
        .args(["--bind", "127.0.0.1:0", "--no-plugins", "--no-demo"])
        .env("RUST_LOG", "warn")
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&log).unwrap());
    // SAFETY: setrlimit is async-signal-safe, as pre_exec requires.
    unsafe {
        cmd.pre_exec(|| {
            let lim = libc::rlimit { rlim_cur: 256, rlim_max: 256 };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
        });
    }
    let mut child = cmd.spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let server = Running(child);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(addr) = line.trim().strip_prefix("Listening on ") {
                let _ = tx.send(addr.trim_start_matches("http://").to_owned());
            }
        }
    });
    let addr = rx
        .recv_timeout(Duration::from_secs(90))
        .unwrap_or_else(|_| panic!("the server didn't start\n{}", std::fs::read_to_string(&log).unwrap_or_default()));
    phase("server listening", began);
    let token = std::fs::read_to_string(dir.path().join("config/initial_token")).unwrap().trim().to_owned();

    // A client that's already in.
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/websocket")).await.unwrap();
    let reply = async |ws: &mut tokio_tungstenite::WebSocketStream<_>| loop {
        let msg = tokio::time::timeout(Duration::from_secs(20), ws.next()).await.expect("no reply");
        if let Some(Ok(Message::Text(t))) = msg {
            let v: serde_json::Value = serde_json::from_str(&t).unwrap();
            if v["type"] != "event" {
                break v;
            }
        }
    };
    assert_eq!(reply(&mut ws).await["type"], "auth_required");
    ws.send(Message::text(serde_json::json!({"type": "auth", "access_token": token}).to_string())).await.unwrap();
    assert_eq!(reply(&mut ws).await["type"], "auth_ok");

    // The flood: 400 sockets that connect at once and send nothing. Past the cap and the
    // system's queue, connecting waits for a slot, so they connect side by side: one after
    // another, each would wait out the server's 30-second header timeout.
    let connected = Arc::new(AtomicUsize::new(0));
    let flood: Vec<_> = (0..400)
        .map(|_| {
            let (addr, connected) = (addr.clone(), connected.clone());
            tokio::spawn(async move {
                let sock = tokio::net::TcpStream::connect(&addr).await;
                if sock.is_ok() {
                    connected.fetch_add(1, Ordering::Relaxed);
                }
                sock
            })
        })
        .collect();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    // Every slot (half of 256) is taken.
    while connected.load(Ordering::Relaxed) < 128 {
        assert!(std::time::Instant::now() < deadline, "only {} connected", connected.load(Ordering::Relaxed));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    phase("flood connected", began);

    // Saves still work: each writes and syncs a new settings file.
    for i in 0..10 {
        let name = format!("Flooded home {i}");
        let msg =
            serde_json::json!({"id": i + 1, "type": "runewatt/settings/update", "changes": {"location_name": name}});
        ws.send(Message::text(msg.to_string())).await.unwrap();
        let r = reply(&mut ws).await;
        assert_eq!(
            r["success"],
            true,
            "save {i} failed during the flood: {r}\n{}",
            std::fs::read_to_string(&log).unwrap_or_default()
        );
    }
    let saved = std::fs::read_to_string(dir.path().join("config/.storage/core.config")).unwrap();
    assert!(saved.contains("Flooded home 9"), "{saved}");

    phase("saves done", began);

    // Once the flood goes away, anyone can connect again.
    for f in &flood {
        f.abort();
    }
    drop(flood);
    let status = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap()
        .get(format!("http://{addr}/api/"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 200);
    phase("reconnected", began);
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(!text.contains("Too many open files"), "{text}");
    drop(server);
}

/// Straight to stderr, past the test harness's capture, so CI logs show where the time goes.
fn phase(what: &str, began: std::time::Instant) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "file_limit: {what} after {:?}", began.elapsed());
}
