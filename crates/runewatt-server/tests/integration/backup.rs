//! Backups taken while the server runs restore into a working house on another machine
//! (docs/backups.md), and one config directory serves one server at a time.

use runewatt_core::{EntityId, SetStateOptions};
use runewatt_server::backup::{self, Options};
use runewatt_server::backups::BackupOptions;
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
    let header = tokio::task::spawn_blocking(move || {
        backup::create(&h2, &o2, &k2, &Options { history: true, ..Default::default() })
    })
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

/// The server makes the scheduled backup when it's due (and not again until the next time),
/// keeps the newest few, shows the key once, and serves backups only to an admin.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scheduled_backups_are_made_when_due_and_the_oldest_go() {
    let tmp = tempfile::tempdir().unwrap();
    let s = runewatt_server::start(ServerOptions {
        config_dir: tmp.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        plugins: PluginOptions { enabled: false, ..Default::default() },
        backups: BackupOptions { keep: 2, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let token = s.initial_token.clone().unwrap();
    let b = s.backups.clone();
    let now = chrono::Utc::now();
    assert!(b.due(now).is_some(), "no backup yet");
    assert!(b.run_due(now).await);
    assert!(b.due(now).is_none(), "made since the last scheduled time");
    assert!(!b.run_due(now).await);
    assert_eq!(b.list().len(), 1);
    for _ in 0..2 {
        b.create(false, false).await.unwrap();
    }
    let list = b.list();
    assert_eq!(list.len(), 2, "only the newest two are kept: {list:?}");
    assert!(list[0].name > list[1].name, "newest first");
    assert!(list.iter().all(|e| e.error.is_none() && e.key_id.is_some()));

    // The key: made by the first backup, shown once.
    assert_eq!(b.key_status()["shown"], false);
    let key = b.reveal_key().unwrap();
    assert_eq!(b.key_status()["shown"], true);
    assert!(b.reveal_key().is_err(), "shown only once");

    // Downloading: the file as it is, only to an admin, only backups.
    let url = |name: &str| format!("http://{}/api/runewatt/backups/{name}", s.local_addr);
    let http = reqwest::Client::new();
    let name = &list[0].name;
    let got = http.get(url(name)).bearer_auth(&token).send().await.unwrap();
    assert_eq!(got.status(), 200);
    let bytes = got.bytes().await.unwrap();
    assert_eq!(bytes.as_ref(), std::fs::read(b.folder().join(name)).unwrap());
    assert_eq!(http.get(url(name)).send().await.unwrap().status(), 401);
    assert_eq!(http.get(url("..%2Fbackup.key")).bearer_auth(&token).send().await.unwrap().status(), 404);
    assert_eq!(http.get(url("backup.key")).bearer_auth(&token).send().await.unwrap().status(), 404);

    // What was downloaded restores with the key that was shown.
    let file = tmp.path().join("downloaded.rwbackup");
    std::fs::write(&file, &bytes).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    backup::restore(&file, &elsewhere.path().join("config"), &key).unwrap();

    b.delete(name).unwrap();
    assert_eq!(b.list().len(), 1);
    assert!(b.delete("notes.txt").is_err());
    s.shutdown().await.unwrap();
}

/// A scheduled backup that fails says why, leaves the earlier backups alone, and is tried again
/// an hour later rather than every minute.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_scheduled_backup_is_tried_again_later() {
    let tmp = tempfile::tempdir().unwrap();
    let blocker = tmp.path().join("not-a-folder");
    std::fs::write(&blocker, b"a file where the backup folder should be").unwrap();
    // Scheduled half a day from now, so the next hour holds no new slot whatever the time.
    let hour = (chrono::Timelike::hour(&chrono::Utc::now()) + 12) % 24;
    let s = runewatt_server::start(ServerOptions {
        config_dir: tmp.path().join("config"),
        bind: "127.0.0.1:0".parse().unwrap(),
        plugins: PluginOptions { enabled: false, ..Default::default() },
        backups: BackupOptions { folder: blocker.display().to_string(), hour, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let b = s.backups.clone();
    let now = chrono::Utc::now();
    assert!(!b.run_due(now).await);
    let view = b.view();
    assert!(view["last"]["error"].as_str().is_some_and(|e| !e.is_empty()), "{view}");
    assert!(b.due(now + chrono::Duration::minutes(5)).is_none(), "not again straight away");
    assert!(b.due(now + chrono::Duration::minutes(61)).is_some(), "again an hour later");
    assert_eq!(std::fs::read(&blocker).unwrap(), b"a file where the backup folder should be");
    s.shutdown().await.unwrap();
}

/// Stopping while a backup is being made waits for it, so it isn't lost; no new one starts once
/// stopping has begun; and the next start clears what a server killed mid-backup left behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_waits_for_a_backup_being_made() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // Enough that the backup is still going when shutdown begins (random, so it won't compress).
    let mut big = vec![0u8; 30 << 20];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for b in &mut big {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    std::fs::write(dir.join("big.bin"), &big).unwrap();
    let s = start(dir).await.unwrap();
    let b = s.backups.clone();
    let making = tokio::spawn({
        let b = b.clone();
        async move { b.create(false, false).await }
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    s.shutdown().await.unwrap();
    // Checked the moment shutdown returns: a process exits then, and would cut the backup short.
    let folder = dir.join(backup::BACKUP_DIR);
    let names: Vec<String> =
        std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let (name, _) = making.await.unwrap().expect("the backup finished");
    assert_eq!(names, vec![name.clone()], "only the finished backup, no temporary file");
    assert!(backup::read_header(&folder.join(&name)).is_ok());
    assert!(b.create(false, false).await.is_err(), "no new backups once stopping");

    // Leftovers of a killed server: an old temporary file goes, a fresh one (another server
    // sharing the folder might be writing it) stays.
    let old = folder.join(".tmpOLD123");
    let fresh = folder.join(".tmpNEW456");
    std::fs::write(&old, b"half").unwrap();
    std::fs::write(&fresh, b"half").unwrap();
    let two_days = std::time::SystemTime::now() - Duration::from_secs(2 * 24 * 3600);
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(two_days).unwrap();
    let s = start(dir).await.unwrap();
    assert!(!old.exists() && fresh.exists());
    assert_eq!(s.backups.list().len(), 1);
    s.shutdown().await.unwrap();
}

/// From the web app: a backup made by another house is uploaded, restored with its key, and put
/// in place when the server restarts. Afterwards it's that house: its owner's token works and
/// this one's doesn't.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_backup_uploaded_and_restored_from_the_web_app_goes_in_at_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let other = tmp.path().join("other");
    let o = start(&other).await.unwrap();
    let their_token = o.initial_token.clone().unwrap();
    o.shutdown().await.unwrap();
    let (their_key, _) = backup::load_or_create_key(&other).unwrap();
    let file = tmp.path().join(backup::file_name(chrono::Utc::now()));
    let (d, f, k) = (other.clone(), file.clone(), their_key.clone());
    tokio::task::spawn_blocking(move || backup::create(&d, &f, &k, &Options::default())).await.unwrap().unwrap();

    let home = tmp.path().join("home");
    let s = start(&home).await.unwrap();
    let my_token = s.initial_token.clone().unwrap();
    let url = format!("http://{}/api/runewatt/backups", s.local_addr);
    let http = reqwest::Client::new();
    let bytes = std::fs::read(&file).unwrap();

    // Only an admin can upload, and only a backup.
    assert_eq!(http.post(&url).body(bytes.clone()).send().await.unwrap().status(), 401);
    let r = http.post(&url).bearer_auth(&my_token).body("not a backup").send().await.unwrap();
    assert_eq!(r.status(), 400);
    let r = http.post(&url).bearer_auth(&my_token).body(bytes.clone()).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let up: serde_json::Value = r.json().await.unwrap();
    let name = up["name"].as_str().unwrap().to_owned();
    assert_eq!(up["header"]["key_id"], their_key.id());
    // The same file again is the same backup.
    let r = http.post(&url).bearer_auth(&my_token).body(bytes).send().await.unwrap();
    assert_eq!(r.status(), 200);

    // This house's key doesn't open it; theirs does.
    let (my_key, _) = backup::load_or_create_key(&home).unwrap();
    let e = s.backups.restore(&name, &my_key.show(), None).await.unwrap_err();
    assert!(e.to_string().contains("doesn't open"), "{e}");
    // One this server made needs no code.
    let (own, _) = s.backups.create(false, false).await.unwrap();
    s.backups.restore(&own, &my_key.show(), None).await.unwrap();
    assert_eq!(s.backups.logged_code(), None);
    // One made elsewhere with this house's own key (which an admin token can ask for once)
    // does (v0.4 review).
    let forged = s.backups.folder().join(backup::file_name(chrono::Utc::now() - chrono::Duration::days(1)));
    let (d, f, k) = (home.clone(), forged.clone(), my_key.clone());
    tokio::task::spawn_blocking(move || backup::create(&d, &f, &k, &Options::default())).await.unwrap().unwrap();
    let forged = forged.file_name().unwrap().to_str().unwrap().to_owned();
    let e = s.backups.restore(&forged, &my_key.show(), None).await.unwrap_err();
    assert!(e.is::<runewatt_server::backups::NeedsCode>(), "{e}");
    // Made with another key, it also needs the code Runewatt writes to its log, which an access
    // token can't read (v0.4 review). A wrong code makes a new one.
    let e = s.backups.restore(&name, &their_key.show(), None).await.unwrap_err();
    assert!(e.is::<runewatt_server::backups::NeedsCode>(), "{e}");
    let first = s.backups.logged_code().expect("a code in the log");
    let e = s.backups.restore(&name, &their_key.show(), Some("WRONG-CODE")).await.unwrap_err();
    assert!(e.is::<runewatt_server::backups::NeedsCode>(), "{e}");
    let code = s.backups.logged_code().unwrap();
    assert_ne!(code, first);
    assert_eq!(status(&s, &my_token).await, 200, "nothing changed");
    let typed = format!("{}-{}", &code[..4], code[4..].to_lowercase());
    s.backups.restore(&name, &their_key.show(), Some(&typed)).await.unwrap();
    assert_eq!(s.backups.logged_code(), None, "used up");
    assert_eq!(status(&s, &my_token).await, 200, "nothing changes until the restart");
    s.backups.request_restart();
    tokio::time::timeout(Duration::from_secs(5), s.backups.restart_requested()).await.expect("asked to restart");
    s.shutdown().await.unwrap();

    let s = start(&home).await.unwrap();
    assert!(s.initial_token.is_none());
    assert_eq!(status(&s, &their_token).await, 200, "it's the restored house");
    assert_eq!(status(&s, &my_token).await, 401);
    assert_eq!(backup::load_or_create_key(&home).unwrap(), (my_key, false), "the key stays");
    assert!(s.backups.path_of(&name).is_some(), "the backups folder stays");
    s.shutdown().await.unwrap();
}

/// A pretend storage service on this machine: S3 (path-style, `/<bucket>/<key>`, signed) or
/// WebDAV (Basic, a folder that must be made first). It refuses everything while `refuse` is set.
#[derive(Default)]
struct Storage {
    objects: parking_lot::Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    folder_made: std::sync::atomic::AtomicBool,
    refuse: std::sync::atomic::AtomicBool,
}

async fn storage(dav: bool) -> (std::sync::Arc<Storage>, std::net::SocketAddr) {
    use axum::http::{HeaderMap, Method, StatusCode, Uri};
    use axum::response::IntoResponse;
    use sha2::Digest;
    use std::sync::atomic::Ordering::SeqCst;
    let st = std::sync::Arc::new(Storage::default());
    let s2 = st.clone();
    let app = axum::Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap, body: axum::body::Bytes| {
        let st = s2.clone();
        async move {
            let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
            let path = uri.path().to_owned();
            if st.refuse.load(SeqCst) {
                return (StatusCode::FORBIDDEN, "<Error><Message>Access Denied</Message></Error>").into_response();
            }
            if dav {
                // "me:pw", in Basic.
                if auth != "Basic bWU6cHc=" {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                let made = st.folder_made.load(SeqCst);
                return match method.as_str() {
                    "PROPFIND" if !made => StatusCode::NOT_FOUND.into_response(),
                    "PROPFIND" => {
                        let hrefs: String =
                            st.objects.lock().keys().map(|k| format!("<d:response><d:href>{k}</d:href></d:response>")).collect();
                        let xml = format!(
                            "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>/dav/</d:href></d:response>{hrefs}</d:multistatus>"
                        );
                        (StatusCode::MULTI_STATUS, xml).into_response()
                    }
                    "MKCOL" => {
                        st.folder_made.store(true, SeqCst);
                        StatusCode::CREATED.into_response()
                    }
                    "PUT" if !made => StatusCode::CONFLICT.into_response(),
                    "PUT" => {
                        st.objects.lock().insert(path, body.to_vec());
                        StatusCode::CREATED.into_response()
                    }
                    "GET" => st.objects.lock().get(&path).cloned().map_or(StatusCode::NOT_FOUND.into_response(), IntoResponse::into_response),
                    "DELETE" => {
                        st.objects.lock().remove(&path);
                        StatusCode::NO_CONTENT.into_response()
                    }
                    _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
                };
            }
            if !auth.starts_with("AWS4-HMAC-SHA256 Credential=key/") || !auth.contains("/auto/s3/aws4_request") {
                return (StatusCode::FORBIDDEN, "<Error><Message>bad signature</Message></Error>").into_response();
            }
            let sha = headers.get("x-amz-content-sha256").and_then(|v| v.to_str().ok()).unwrap_or_default();
            if sha != hex::encode(sha2::Sha256::digest(&body)) {
                return (StatusCode::BAD_REQUEST, "<Error><Message>XAmzContentSHA256Mismatch</Message></Error>").into_response();
            }
            let key = path.trim_start_matches("/bucket/").to_owned();
            match method.as_str() {
                "GET" if path == "/bucket" => {
                    let query = uri.query().unwrap_or_default().to_owned();
                    let prefix = query.split('&').find_map(|kv| kv.strip_prefix("prefix=")).unwrap_or_default().replace("%2F", "/");
                    let keys: String = st
                        .objects
                        .lock()
                        .keys()
                        .filter(|k| k.starts_with(&prefix))
                        .map(|k| format!("<Contents><Key>{k}</Key></Contents>"))
                        .collect();
                    format!("<ListBucketResult><IsTruncated>false</IsTruncated>{keys}</ListBucketResult>").into_response()
                }
                "PUT" => {
                    st.objects.lock().insert(key, body.to_vec());
                    StatusCode::OK.into_response()
                }
                "GET" => st.objects.lock().get(&key).cloned().map_or(StatusCode::NOT_FOUND.into_response(), IntoResponse::into_response),
                "DELETE" => {
                    st.objects.lock().remove(&key);
                    StatusCode::NO_CONTENT.into_response()
                }
                _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
            }
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (st, addr)
}

/// Backups are copied off the machine, the oldest there go, a failure is shown and tried again,
/// and a copy comes back to restore from: to S3-compatible storage and to WebDAV.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn backups_are_copied_off_site_and_brought_back() {
    use runewatt_server::offsite::OffsiteOptions;
    use std::sync::atomic::Ordering::SeqCst;
    for dav in [false, true] {
        let (st, addr) = storage(dav).await;
        let offsite = if dav {
            OffsiteOptions {
                kind: "webdav".into(),
                url: format!("http://{addr}/dav"),
                user: "me".into(),
                secret: "pw".into(),
                keep: 2,
                ..Default::default()
            }
        } else {
            OffsiteOptions {
                kind: "s3".into(),
                url: format!("http://{addr}/bucket/house"),
                region: "auto".into(),
                user: "key".into(),
                secret: "s3cret".into(),
                keep: 2,
            }
        };
        let tmp = tempfile::tempdir().unwrap();
        let s = runewatt_server::start(ServerOptions {
            config_dir: tmp.path().to_path_buf(),
            bind: "127.0.0.1:0".parse().unwrap(),
            plugins: PluginOptions { enabled: false, ..Default::default() },
            backups: BackupOptions { every: "off".into(), offsite, ..Default::default() },
            ..Default::default()
        })
        .await
        .unwrap();
        let b = s.backups.clone();
        assert!(!b.offsite_due(chrono::Utc::now()), "nothing to copy yet");
        for _ in 0..3 {
            b.create(false, false).await.unwrap();
            assert!(b.offsite_due(chrono::Utc::now()));
            b.copy_offsite().await.unwrap();
            assert!(!b.offsite_due(chrono::Utc::now()), "copied");
        }
        let local: Vec<String> = b.list().into_iter().map(|e| e.name).collect();
        let (place, there) = b.offsite_list().await.unwrap();
        assert_eq!(there, local[..2], "the newest two are kept there ({place})");
        assert_eq!(st.objects.lock().len(), 2);
        if !dav {
            assert!(st.objects.lock().keys().all(|k| k.starts_with("house/")), "in the folder");
        }

        // A failure is shown, and the copy is tried again (an hour later, or now when asked).
        b.create(false, false).await.unwrap();
        st.refuse.store(true, SeqCst);
        let err = format!("{:#}", b.copy_offsite().await.unwrap_err());
        assert!(err.contains("403"), "{err}");
        assert!(!b.offsite_due(chrono::Utc::now()));
        assert!(b.offsite_due(chrono::Utc::now() + chrono::Duration::minutes(61)));
        let view = b.view();
        assert!(view["offsite"]["last"]["error"].as_str().unwrap().contains("Access Denied"), "{view}");
        st.refuse.store(false, SeqCst);
        b.copy_offsite().await.unwrap();
        let newest = b.list()[0].name.clone();
        assert_eq!(b.view()["offsite"]["last"]["name"].as_str(), Some(newest.as_str()));

        // On a new machine: bring one back, then restore it as any other.
        b.delete(&newest).unwrap();
        let (name, _) = b.fetch_offsite(&newest).await.unwrap();
        assert_eq!(name, newest);
        assert!(b.list().iter().any(|e| e.name == newest && e.error.is_none()));
        assert!(b.fetch_offsite("../secrets").await.is_err());
        s.shutdown().await.unwrap();
    }
}

/// Off-site copies go to a plugin that keeps backups (`runewatt:backup`, the
/// `plugins/backup-fixture`, packaged here: run `plugins/build.sh` first), a part at a time, and
/// come back the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn backups_are_copied_to_a_plugin_and_brought_back() {
    use runewatt_pkg::{Manifest, Package, SecretKeyFile};
    use runewatt_server::offsite::{Offsite, OffsiteOptions};
    use runewatt_server::plugins::{self, Grants};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    let plugins_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let wasm_path = plugins_dir.join("target/wasm32-wasip2/release/backup_fixture.wasm");
    let wasm = std::fs::read(&wasm_path)
        .unwrap_or_else(|_| panic!("{} missing: run plugins/build.sh first", wasm_path.display()));
    let id = "dev.runewatt.examples.backup_fixture";
    let m: Manifest = serde_json::from_value(serde_json::json!({
        "manifest_version": 1, "id": id, "name": "Backup fixture", "version": "0.1.0", "api": "0.2.0",
        "entry": "plugin.wasm", "domains": ["backup_fixture"], "extensions": ["runewatt:backup@0.1.0"],
        "capabilities": [{"capability": "backups:store", "reason": "Keeps backups for the test."}],
    }))
    .unwrap();
    let key: SecretKeyFile =
        serde_json::from_slice(&std::fs::read(plugins_dir.join("dev-keys/dev.key.json")).unwrap()).unwrap();
    let mut pkg = Package::build(m, BTreeMap::from([("plugin.wasm".to_string(), wasm)])).unwrap();
    pkg.add_signature(key.sign(&pkg).unwrap());
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("backup-fixture.rwp");
    pkg.write_file(&file).unwrap();
    plugins::cli_trust_add(tmp.path(), &plugins_dir.join("dev-keys/dev.pub.json")).unwrap();
    plugins::cli_install(tmp.path(), &file, Grants::All, false, None).unwrap();

    let offsite = OffsiteOptions { kind: format!("plugin:{id}"), keep: 2, ..Default::default() };
    let s = runewatt_server::start(ServerOptions {
        config_dir: tmp.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        backups: BackupOptions { every: "off".into(), offsite: offsite.clone(), ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let sys = s.plugins.clone().expect("plugins are on");
    for _ in 0..200 {
        if matches!(sys.manager.status(id), Some(runewatt_plugin_host::PluginStatus::Running)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(matches!(sys.manager.status(id), Some(runewatt_plugin_host::PluginStatus::Running)));

    // Many parts, the last one short, and back again byte for byte.
    let off = Offsite::from_options(&offsite, Some(&sys)).unwrap().unwrap();
    assert_eq!(off.place(), "Backup fixture");
    let big: Vec<u8> = (0..(300u32 << 10) + 123).map(|i| (i % 251) as u8).collect();
    let name = "runewatt-20261130-030000.rwbackup";
    let src = tmp.path().join("big");
    std::fs::write(&src, &big).unwrap();
    off.put(name, &src).await.unwrap();
    assert_eq!(off.list().await.unwrap(), [name], "names that aren't backups are left out");
    let back = tmp.path().join("back");
    off.get(name, tokio::fs::File::create(&back).await.unwrap()).await.unwrap();
    assert_eq!(std::fs::read(&back).unwrap(), big);
    off.delete(name).await.unwrap();
    assert!(off.list().await.unwrap().is_empty());
    assert!(off.get(name, tokio::fs::File::create(&back).await.unwrap()).await.is_err());

    // The server's own copies: the newest two kept there, and one brought back to restore.
    let b = s.backups.clone();
    for _ in 0..3 {
        b.create(false, false).await.unwrap();
        b.copy_offsite().await.unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await; // backups are named by the second
    }
    let local: Vec<String> = b.list().into_iter().map(|e| e.name).collect();
    let (place, there) = b.offsite_list().await.unwrap();
    assert_eq!((place.as_str(), there.as_slice()), ("Backup fixture", &local[..2]));
    let newest = local[0].clone();
    b.delete(&newest).unwrap();
    let (got, _) = b.fetch_offsite(&newest).await.unwrap();
    assert_eq!(got, newest);
    assert!(b.list().iter().any(|e| e.name == newest && e.error.is_none()));

    // A plugin that isn't allowed to keep backups can't be chosen.
    let wrong = OffsiteOptions { kind: "plugin:dev.runewatt.examples.nothing".into(), ..Default::default() };
    assert!(format!("{:#}", Offsite::from_options(&wrong, Some(&sys)).err().unwrap()).contains("isn't installed"));
    s.shutdown().await.unwrap();
}
