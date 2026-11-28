//! Backups taken while the server runs restore into a working house on another machine
//! (docs/backups.md), and one config directory serves one server at a time.

use runewatt_core::{EntityId, SetStateOptions};
use runewatt_server::backup::{self, Options};
use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use std::path::Path;
use std::time::Duration;

async fn start(dir: &Path) -> anyhow::Result<Server> {
    runewatt_server::start(ServerOptions {
        config_dir: dir.to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        plugins: PluginOptions { enabled: false, ..Default::default() },
        history_days: 7,
        trace_days: 7,
        ..Default::default()
    })
    .await
}

async fn status(server: &Server, token: &str) -> reqwest::StatusCode {
    reqwest::Client::new()
        .get(format!("http://{}/api/", server.local_addr))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .status()
}

/// A backup made while the server runs, with history, restored onto another machine: the
/// owner's token still works there and the history came along. The first-run token file and
/// the backup key stay behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_live_backup_restores_into_a_working_house_elsewhere() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home").join("config");
    let s = start(&home).await.unwrap();
    let token = s.initial_token.clone().unwrap();
    let id = EntityId::new("sensor.porch_temperature").unwrap();
    for v in ["11", "12", "13"] {
        s.runewatt.states.set(id.clone(), v, Default::default(), SetStateOptions::default()).unwrap();
    }
    // The recorder hears of changes from the bus: wait until it has all three, then for them
    // to be on disk.
    let since = chrono::Utc::now() - chrono::Duration::hours(1);
    let ids = ["sensor.porch_temperature".to_owned()];
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while s.recorder.series(&ids, since, None).values().map(|h| h.points.len()).sum::<usize>() < 3 {
        assert!(std::time::Instant::now() < deadline, "the recorder never saw the changes");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let rec = s.recorder.clone();
    assert!(tokio::task::spawn_blocking(move || rec.flush(Duration::from_secs(10))).await.unwrap());

    let (key, made) = backup::load_or_create_key(&home).unwrap();
    assert!(made);
    let out = tmp.path().join("usb").join(backup::file_name(chrono::Utc::now()));
    let (h2, o2, k2) = (home.clone(), out.clone(), key.clone());
    let header = tokio::task::spawn_blocking(move || backup::create(&h2, &o2, &k2, &Options { history: true }))
        .await
        .unwrap()
        .unwrap();
    assert!(header.history);

    // Restoring over a running server is refused.
    let e = backup::restore(&out, &home, &key).unwrap_err();
    assert!(e.to_string().contains("stop it first"), "{e}");
    s.shutdown().await.unwrap();

    let elsewhere = tmp.path().join("new-machine").join("config");
    backup::restore(&out, &elsewhere, &key).unwrap();
    assert!(!elsewhere.join(runewatt_server::INITIAL_TOKEN_FILE).exists());
    assert!(!elsewhere.join(backup::KEY_FILE).exists());
    let s = start(&elsewhere).await.unwrap();
    assert!(s.initial_token.is_none(), "it isn't a fresh install");
    assert_eq!(status(&s, &token).await, 200, "the owner's token works on the restored house");
    let start_of_day = chrono::Utc::now() - chrono::Duration::hours(1);
    let series = s.recorder.series(&["sensor.porch_temperature".to_owned()], start_of_day, None);
    let states: Vec<&str> = series.values().flat_map(|h| h.points.iter().map(|p| p.state.as_str())).collect();
    assert_eq!(states, ["11", "12", "13"], "history came along");
    s.shutdown().await.unwrap();
}

/// A second server on a config directory that's in use refuses to start, and starts once the
/// first has stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_config_directory_serves_one_server() {
    let tmp = tempfile::tempdir().unwrap();
    let first = start(tmp.path()).await.unwrap();
    let e = start(tmp.path()).await.err().expect("a second server started on the same directory");
    assert!(e.to_string().contains("another Runewatt is using"), "{e}");
    first.shutdown().await.unwrap();
    start(tmp.path()).await.unwrap().shutdown().await.unwrap();
}
