//! The server keeps running on whatever a crash, a full disk or a failing SD card leaves in
//! its config directory, and never mistakes damage for a fresh install.

use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use std::path::Path;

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

fn storage(dir: &Path, key: &str) -> std::path::PathBuf {
    dir.join(".storage").join(key)
}

fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

async fn get(server: &Server, token: &str, path: &str) -> reqwest::StatusCode {
    reqwest::Client::new()
        .get(format!("http://{}{path}", server.local_addr))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .status()
}

/// Every store the server can run without, damaged with no backup, plus garbage databases and
/// leftover temp files: the server still starts and serves, keeping a copy of each damaged
/// file.
#[tokio::test]
async fn starts_on_damaged_registries_settings_and_databases() {
    let dir = tempfile::tempdir().unwrap();
    let token = {
        let s = start(dir.path()).await.unwrap();
        let t = s.initial_token.clone().unwrap();
        s.shutdown().await.unwrap();
        t
    };
    for key in ["core.config", "core.entity_registry", "core.device_registry", "core.area_registry"] {
        let _ = std::fs::remove_file(storage(dir.path(), &format!("{key}.bak")));
        std::fs::write(storage(dir.path(), key), b"{\"version\": 1, \"data\": {\"trunc").unwrap();
    }
    std::fs::write(storage(dir.path(), ".core.config.tmp123.4"), b"half a write").unwrap();
    std::fs::write(dir.path().join("history.db"), b"not a database, just bytes ".repeat(200)).unwrap();
    std::fs::write(dir.path().join("traces.db"), [0u8; 8192]).unwrap();

    let s = start(dir.path()).await.expect("the server starts anyway");
    assert_eq!(get(&s, &token, "/api/").await, 200);
    assert_eq!(get(&s, &token, "/api/states").await, 200);
    assert_eq!(get(&s, &token, "/api/config").await, 200);

    let files = names(&dir.path().join(".storage"));
    for key in ["core.entity_registry", "core.device_registry", "core.area_registry", "core.config"] {
        assert!(files.iter().any(|f| f.starts_with(&format!("{key}.corrupt-"))), "{key}: no copy kept in {files:?}");
    }
    assert!(!files.iter().any(|f| f.contains(".tmp")), "temp file not swept: {files:?}");
    let top = names(dir.path());
    assert!(top.iter().any(|f| f.starts_with("history.db.corrupt-")), "{top:?}");
    assert!(top.iter().any(|f| f.starts_with("traces.db.corrupt-")), "{top:?}");
    assert!(s.recorder.on_disk(), "history records to a fresh database, not just memory");
    s.shutdown().await.unwrap();
}

/// A damaged auth store with a backup comes back from the backup: every token keeps working.
/// Shutdown closes the databases even while something still holds the recorder (here, a
/// clone), so the files can be moved, backed up or replaced right away. On Windows an open
/// file can't be renamed, which is what this checks.
#[tokio::test]
async fn shutdown_releases_the_database_files() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path()).await.unwrap();
    let held = s.recorder.clone();
    let token = s.initial_token.clone().unwrap();
    assert_eq!(get(&s, &token, "/api/states").await, 200);
    s.shutdown().await.unwrap();
    for name in ["history.db", "traces.db"] {
        let p = dir.path().join(name);
        std::fs::rename(&p, dir.path().join(format!("{name}.moved"))).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    // Reads after the close still answer (from memory), without panicking.
    let _ = held.series(&["sensor.x".into()], chrono::Utc::now(), None);
}

#[tokio::test]
async fn a_damaged_auth_store_is_restored_from_its_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (owner, tablet) = {
        let s = start(dir.path()).await.unwrap();
        let owner = s.initial_token.clone().unwrap();
        let user = s.auth.users().into_iter().find(|u| u.is_owner).unwrap();
        let (_, tablet) = s.auth.create_token(&user.id, "tablet").unwrap();
        let (_, _) = s.auth.create_token(&user.id, "phone").unwrap();
        s.shutdown().await.unwrap();
        (owner, tablet)
    };
    let auth = storage(dir.path(), "auth");
    let b = std::fs::read(&auth).unwrap();
    std::fs::write(&auth, &b[..b.len() / 3]).unwrap();

    let s = start(dir.path()).await.unwrap();
    assert!(s.initial_token.is_none(), "damage must never look like a fresh install");
    assert_eq!(get(&s, &owner, "/api/").await, 200);
    assert_eq!(get(&s, &tablet, "/api/").await, 200);
    s.shutdown().await.unwrap();
}

/// With no usable backup, the server refuses to start rather than silently resetting every
/// user and token, and leaves the damaged file for the owner to repair. Again on every try.
#[tokio::test]
async fn a_damaged_auth_store_with_no_backup_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    {
        let s = start(dir.path()).await.unwrap();
        s.shutdown().await.unwrap();
    }
    let auth = storage(dir.path(), "auth");
    let _ = std::fs::remove_file(storage(dir.path(), "auth.bak"));
    std::fs::write(&auth, b"\0\0\0\0").unwrap();
    for _ in 0..2 {
        let e = start(dir.path()).await.err().expect("refuses to start");
        assert!(format!("{e:#}").contains("auth"), "{e:#}");
        assert_eq!(std::fs::read(&auth).unwrap(), b"\0\0\0\0", "the damaged file is left in place");
    }
}

/// Connects over WebSocket and sends `key = value` for each value in turn, waiting for each
/// result.
async fn change_setting(url: String, token: String, key: &'static str, values: Vec<serde_json::Value>) {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    let reply = async |ws: &mut tokio_tungstenite::WebSocketStream<_>| loop {
        if let Some(Ok(Message::Text(t))) = ws.next().await {
            let v: serde_json::Value = serde_json::from_str(&t).unwrap();
            if v["type"] != "event" {
                return v;
            }
        }
    };
    assert_eq!(reply(&mut ws).await["type"], "auth_required");
    ws.send(Message::text(serde_json::json!({"type": "auth", "access_token": token}).to_string())).await.unwrap();
    assert_eq!(reply(&mut ws).await["type"], "auth_ok");
    for (i, v) in values.into_iter().enumerate() {
        let msg = serde_json::json!({"id": i + 1, "type": "runewatt/settings/update", "changes": {key: v}});
        ws.send(Message::text(msg.to_string())).await.unwrap();
        let r = reply(&mut ws).await;
        assert_eq!(r["success"], true, "{r}");
    }
}

/// Two people changing different home settings at the same time: both changes land, in memory
/// and on disk. Before, each change copied the settings before taking any lock, so the second
/// save could put back the field the first had just changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_home_setting_changes_both_land() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path()).await.unwrap();
    let token = s.initial_token.clone().unwrap();
    let url = format!("ws://{}/api/websocket", s.local_addr);
    let names: Vec<_> = (0..40).map(|i| serde_json::json!(format!("Home {i}"))).collect();
    let heights: Vec<_> = (0..40).map(|i| serde_json::json!(100 + i)).collect();
    let a = tokio::spawn(change_setting(url.clone(), token.clone(), "location_name", names));
    let b = tokio::spawn(change_setting(url, token, "elevation", heights));
    a.await.unwrap();
    b.await.unwrap();
    {
        let c = s.runewatt.config.read();
        assert_eq!((c.location_name.as_str(), c.elevation), ("Home 39", 139), "in memory");
    }
    s.shutdown().await.unwrap();
    let s = start(dir.path()).await.unwrap();
    {
        let c = s.runewatt.config.read();
        assert_eq!((c.location_name.as_str(), c.elevation), ("Home 39", 139), "on disk");
    }
    s.shutdown().await.unwrap();
}

/// A damaged installed-plugins file with no copy to fall back on doesn't stop the server: it
/// starts without plugins, and refuses to install or remove any, so nothing is saved over it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_damaged_plugin_list_doesnt_stop_the_server() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = runewatt_server::plugins::plugins_dir(tmp.path());
    std::fs::create_dir_all(&plugins).unwrap();
    let lock = plugins.join(runewatt_pkg::install::LOCKFILE);
    std::fs::write(&lock, b"{\"lock_version\": 1, \"plugins\": {\"weather\"").unwrap();
    let s = runewatt_server::start(ServerOptions {
        config_dir: tmp.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        plugins: PluginOptions { enabled: true, ..Default::default() },
        ..Default::default()
    })
    .await
    .expect("the server starts");
    let token = s.initial_token.clone().unwrap();
    assert_eq!(get(&s, &token, "/api/").await, 200);
    s.shutdown().await.unwrap();
    assert_eq!(std::fs::read(&lock).unwrap(), b"{\"lock_version\": 1, \"plugins\": {\"weather\"");
}
