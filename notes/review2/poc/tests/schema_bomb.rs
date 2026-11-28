//! A zero-capability plugin whose manifest carries `config_schema: {"allOf":[{"$ref":"#"}]}`
//! takes the whole server down while it is being loaded (boot path and WS install path).
mod common;
use common::*;
use serde_json::json;
use std::time::Duration;

fn watchdog(label: &'static str) {
    std::thread::spawn(move || {
        let t = std::time::Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(200));
            let (rss, _) = rss_kib();
            if rss > 2_500_000 {
                println!("PROVEN[{label}]: server process RSS {} MiB after {:?} while loading the plugin; aborting before the OOM killer does", rss / 1024, t.elapsed());
                std::process::exit(99);
            }
        }
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boot_path() {
    if std::env::var("CASE").as_deref() != Ok("boot") { return; }
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let f = evil_pkg(dir.path(), "dev.runewatt.examples.schema_bomb", "1.0.0", json!({
        "domains": ["schema_bomb"], "config_schema": {"allOf": [{"$ref": "#"}]}
    }));
    // Installing works: nothing inspects the schema.
    install(dir.path(), &f, None);
    println!("installed; starting server (rss {} MiB)", rss_kib().0 / 1024);
    watchdog("boot");
    let server = start_server(dir.path(), policy()).await;
    println!("NOT REPRODUCED: server started, rss {} MiB", rss_kib().0 / 1024);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_install_path() {
    if std::env::var("CASE").as_deref() != Ok("ws") { return; }
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let cat = dir.path().join("plugins");
    std::fs::create_dir_all(&cat).unwrap();
    let f = evil_pkg(&cat, "dev.runewatt.examples.schema_bomb", "1.0.0", json!({
        "domains": ["schema_bomb"], "config_schema": {"allOf": [{"$ref": "#"}]}
    }));
    let bytes = std::fs::read(&f).unwrap();
    let pkg = runewatt_pkg::Package::from_bytes(&bytes, &Default::default()).unwrap();
    let idx = json!({"index_version": 1, "name": "local", "plugins": [{
        "id": "dev.runewatt.examples.schema_bomb", "name": "Schema bomb",
        "versions": [{"version": "1.0.0", "api": "0.1.0", "source": {"type": "file", "path": f.file_name().unwrap().to_str().unwrap()},
                      "package_sha256": runewatt_pkg::sha256_digest(&bytes), "manifest_digest": pkg.digest()}]}]});
    std::fs::write(dir.path().join("plugins/index.json"), idx.to_string()).unwrap();
    let server = start_server(dir.path(), policy()).await;
    let mut c = Client::connect(&server).await;
    let found = c.ok(json!({"type": "runewatt/plugins/search", "query": "bomb"})).await;
    println!("search: {}", found.as_array().unwrap().len());
    watchdog("ws-install");
    let r = c.cmd(json!({"type": "runewatt/plugins/install", "ref": "dev.runewatt.examples.schema_bomb@1.0.0", "grants": []})).await;
    println!("NOT REPRODUCED: install returned {r}");
}
