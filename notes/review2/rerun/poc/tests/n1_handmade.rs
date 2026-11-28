//! N1 re-test: hand-crafted .rwp zips (no `rwp pack`) carrying bad config schemas, pushed
//! through every install path and planted directly for boot-load. The server must stay up.
mod common;
use base64::Engine as _;
use common::*;
use ed25519_dalek::Signer;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

fn sha(b: &[u8]) -> String { format!("sha256:{}", hex::encode(Sha256::digest(b))) }

/// Build a zip by hand: manifest (raw JSON we choose), plugin.wasm, dev-key signature.
fn handmade(out: &Path, id: &str, schema: Value) -> std::path::PathBuf {
    let wasm = evil_wasm();
    let manifest = json!({"manifest_version": 1, "id": id, "name": "Handmade", "version": "1.0.0", "api": "0.1.0",
        "entry": "plugin.wasm", "domains": ["evil2"], "config_schema": schema, "files": {"plugin.wasm": sha(&wasm)}});
    let mbytes = serde_json::to_vec(&manifest).unwrap();
    let digest = sha(&mbytes);
    let key = dev_key();
    let sk: [u8; 32] = base64::engine::general_purpose::STANDARD.decode(&key.secret_key).unwrap().try_into().unwrap();
    let sk = ed25519_dalek::SigningKey::from_bytes(&sk);
    let mut msg = b"runewatt-rwp-signature-v1\n".to_vec();
    msg.extend_from_slice(digest.as_bytes());
    let sig = json!({"alg": "ed25519", "key_id": key.key_id, "public_key": key.public_key, "digest": digest,
        "signature": base64::engine::general_purpose::STANDARD.encode(sk.sign(&msg).to_bytes())});
    let f = out.join(format!("{id}.rwp"));
    let mut z = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    z.start_file("runewatt-plugin.json", o).unwrap(); z.write_all(&mbytes).unwrap();
    z.start_file("plugin.wasm", o).unwrap(); z.write_all(&wasm).unwrap();
    z.start_file(format!("signatures/{}.json", key.key_id), o).unwrap(); z.write_all(sig.to_string().as_bytes()).unwrap();
    z.finish().unwrap();
    f
}

fn variants() -> Vec<(&'static str, Value)> {
    let mut deep = json!({"type":"string"});
    for _ in 0..100 { deep = json!({"type":"object","properties":{"x": deep}}); }
    let fancy = r"^(?=(a+)+b)\1*$";
    let arr: Vec<Value> = (0..400).map(|_| json!("a".repeat(28))).collect();
    let big_props: Value = Value::Object((0..64).map(|i| (format!("p{i}"), json!({"type":"string","description": "d".repeat(200)}))).collect());
    vec![
        ("allof_ref", json!({"allOf":[{"$ref":"#"}]})),
        ("defs_cycle", json!({"$defs":{"a":{"$ref":"#/$defs/b"},"b":{"$ref":"#/$defs/a"}},"$ref":"#/$defs/a"})),
        ("pattern_props", json!({"type":"object","patternProperties":{"^(a|a)*$":{"type":"string"}}})),
        ("deep_100", deep),
        ("enum_20k", json!({"type":"object","properties":{"e":{"type":"string","enum": (0..20000).collect::<Vec<_>>()}}})),
        ("near_cap_64_props", json!({"type":"object","properties": big_props})),
        ("subset_fancy_defaults", json!({"type":"object","properties":{"p":{"type":"array","items":{"type":"string","pattern": fancy},"default": arr}}})),
    ]
}

fn plant(dir: &Path, f: &Path, id: &str) {
    let bytes = std::fs::read(f).unwrap();
    let pdir = dir.join("plugins");
    std::fs::create_dir_all(pdir.join("store")).unwrap();
    let s = sha(&bytes);
    std::fs::write(pdir.join("store").join(format!("{}.rwp", s.trim_start_matches("sha256:"))), &bytes).unwrap();
    let mbytes = { let mut z = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap(); let mut e = z.by_name("runewatt-plugin.json").unwrap(); let mut v = vec![]; std::io::Read::read_to_end(&mut e, &mut v).unwrap(); v };
    let lockp = pdir.join("runewatt-plugins.lock");
    let mut lock: Value = std::fs::read(&lockp).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({"lock_version":1,"plugins":{}}));
    lock["plugins"][id] = json!({"id": id, "version": "1.0.0", "api": "0.1.0", "manifest_digest": sha(&mbytes),
        "package_sha256": s, "approved_capabilities": [], "signed_by": ["dev"], "enabled": true});
    std::fs::write(lockp, serde_json::to_vec_pretty(&lock).unwrap()).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn all_paths() {
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let pdir = dir.path().join("plugins");
    // --- CLI path + build packages into plugins/ (local catalog base)
    let mut entries = vec![];
    for (name, schema) in variants() {
        let id = format!("dev.runewatt.examples.hm_{name}");
        let f = handmade(&pdir, &id, schema);
        let cli = runewatt_server::plugins::cli_install(dir.path(), &f, runewatt_server::plugins::Grants::All, false, None);
        println!("[cli]  {name:24} -> {}", match &cli { Ok(e) => format!("INSTALLED {}", e.id), Err(e) => format!("refused: {}", e.to_string().chars().take(100).collect::<String>()) });
        if cli.is_ok() { let _ = runewatt_server::plugins::cli_remove(dir.path(), &id); }
        let bytes = std::fs::read(&f).unwrap();
        entries.push(json!({"id": id, "name": name, "versions": [{"version": "1.0.0", "api": "0.1.0",
            "source": {"type": "file", "path": f.file_name().unwrap().to_str().unwrap()}, "package_sha256": sha(&bytes), "manifest_digest": "sha256:00"}]}));
        // --- boot path: plant directly in store + lockfile (bypasses every installer check)
        plant(dir.path(), &f, &id);
    }
    std::fs::write(pdir.join("index.json"), json!({"index_version": 1, "name": "local", "plugins": entries}).to_string()).unwrap();
    let (rss0, _) = rss_kib();
    let t = Instant::now();
    let server = start_server(dir.path(), policy()).await;
    println!("[boot] server started in {:?} with {} planted packages; RSS {} -> {} MiB", t.elapsed(), variants().len(), rss0 / 1024, rss_kib().0 / 1024);
    let mut c = Client::connect(&server).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let r = c.cmd(json!({"type": "runewatt/plugins/list"})).await;
    println!("[boot] runewatt/plugins/list with planted packages -> success={} {}", r["success"], r["error"]["message"].as_str().unwrap_or("").chars().take(120).collect::<String>());
    for (name, _) in variants().into_iter().take(5) {
        let r = c.cmd(json!({"type": "runewatt/plugins/uninstall", "plugin_id": format!("dev.runewatt.examples.hm_{name}")})).await;
        println!("[boot] ws uninstall planted {name}: success={}", r["success"]);
    }
    let list = c.ok(json!({"type": "runewatt/plugins/list"})).await;
    for p in list.as_array().unwrap() {
        println!("[boot] {:44} status={} err={}", p["plugin_id"].as_str().unwrap_or("?"), p["status"], p["last_error"].as_str().unwrap_or("").chars().take(90).collect::<String>());
    }
    // --- WS install path (local catalog)
    for (name, _) in variants() {
        let id = format!("dev.runewatt.examples.hm_{name}");
        let _ = c.cmd(json!({"type": "runewatt/plugins/uninstall", "plugin_id": id})).await;
        let t = Instant::now();
        let r = c.cmd(json!({"type": "runewatt/plugins/install", "ref": format!("{id}@1.0.0"), "grants": []})).await;
        println!("[ws]   {name:24} {:>8.1?} success={} {}", t.elapsed(), r["success"], r["error"]["message"].as_str().unwrap_or(r["result"]["status"].as_str().unwrap_or("")).chars().take(100).collect::<String>());
    }
    let r = c.cmd(json!({"type": "ping"})).await;
    println!("server alive after all paths: {} ; RSS {} MiB (peak {} MiB)", r["type"], rss_kib().0 / 1024, rss_kib().1 / 1024);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn network_catalog_path() {
    use axum::{Router, routing::get};
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    trust_dev(dir.path());
    let ikey = runewatt_pkg::SecretKeyFile::generate();
    let ipub = dir.path().join("index.pub.json");
    std::fs::write(&ipub, serde_json::to_vec(&ikey.trusted_key("test catalog", vec!["index:test".into()])).unwrap()).unwrap();
    runewatt_server::plugins::cli_trust_add_index(dir.path(), &ipub).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut blobs = std::collections::HashMap::new();
    let mut plugins = vec![];
    for (name, schema) in variants().into_iter().filter(|(n, _)| ["allof_ref", "defs_cycle", "subset_fancy_defaults"].contains(n)) {
        let id = format!("dev.runewatt.examples.net_{name}");
        let f = handmade(dir.path(), &id, schema);
        let rwp = std::fs::read(&f).unwrap();
        let config = br#"{"architecture":"wasm","os":"wasip2"}"#.to_vec();
        let manifest = serde_json::to_vec(&json!({"schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": {"mediaType": runewatt_pkg::index::OCI_CONFIG_MEDIA_TYPE, "digest": sha(&config), "size": config.len()},
            "layers": [{"mediaType": runewatt_pkg::index::OCI_PACKAGE_LAYER_MEDIA_TYPE, "digest": sha(&rwp), "size": rwp.len()}]})).unwrap();
        let md = sha(&manifest);
        let mbytes = { let mut z = zip::ZipArchive::new(std::io::Cursor::new(&rwp)).unwrap(); let mut e = z.by_name("runewatt-plugin.json").unwrap(); let mut v = vec![]; std::io::Read::read_to_end(&mut e, &mut v).unwrap(); v };
        plugins.push(json!({"id": id, "name": name, "versions": [{"version": "1.0.0", "api": "0.1.0",
            "source": {"type": "oci", "reference": format!("{addr}/x@{md}")}, "package_sha256": sha(&rwp), "manifest_digest": sha(&mbytes)}]}));
        blobs.insert(md.clone(), manifest);
        blobs.insert(sha(&rwp), rwp);
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let idx = serde_json::to_vec(&json!({"index_version": 1, "name": "test", "generated_at": now, "expires_at": now + 3600, "plugins": plugins})).unwrap();
    let sig = serde_json::to_vec(&runewatt_pkg::index::sign_index(&idx, &ikey).unwrap()).unwrap();
    let blobs = Arc::new(blobs);
    let (b1, b2) = (blobs.clone(), blobs.clone());
    let app = Router::new()
        .route("/index.json", get(move || { let i = idx.clone(); async move { i } }))
        .route("/index.json.sig", get(move || { let s = sig.clone(); async move { s } }))
        .route("/v2/x/manifests/{d}", get(move |axum::extract::Path(d): axum::extract::Path<String>| { let b = b1.clone(); async move {
            ([("content-type", "application/vnd.oci.image.manifest.v1+json")], b.get(&d).cloned().unwrap_or_default()) } }))
        .route("/v2/x/blobs/{d}", get(move |axum::extract::Path(d): axum::extract::Path<String>| { let b = b2.clone(); async move { b.get(&d).cloned().unwrap_or_default() } }));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let server = runewatt_server::start(runewatt_server::ServerOptions {
        config_dir: dir.path().to_path_buf(), bind: "127.0.0.1:0".parse().unwrap(), demo: false,
        plugins: runewatt_server::plugins::PluginOptions {
            policy: policy(),
            remote_index: Some(runewatt_server::plugins::RemoteIndex { name: "test".into(), url: format!("http://{addr}/index.json") }),
            net: runewatt_pkg::net::NetConfig { allow_insecure_loopback: true, use_env_proxy: false, ..Default::default() },
            ..Default::default()
        },
        ..Default::default()
    }).await.unwrap();
    let mut c = Client::connect(&server).await;
    let st = c.ok(json!({"type": "runewatt/plugins/refresh_catalog"})).await;
    println!("[net] catalog fresh={} plugins={}", st["fresh"], st["plugins"]);
    for name in ["allof_ref", "defs_cycle", "subset_fancy_defaults"] {
        let r = format!("dev.runewatt.examples.net_{name}@1.0.0");
        let i = c.cmd(json!({"type": "runewatt/plugins/inspect", "ref": r})).await;
        let t = Instant::now();
        let p = c.cmd(json!({"type": "runewatt/plugins/install", "ref": r, "grants": []})).await;
        println!("[net]  {name:24} inspect success={} install {:>7.1?} success={} {}", i["success"], t.elapsed(), p["success"],
            p["error"]["message"].as_str().unwrap_or(p["result"]["status"].as_str().unwrap_or("")).chars().take(110).collect::<String>());
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let r = c.cmd(json!({"type": "ping"})).await;
    println!("[net] server alive: {} RSS {} MiB", r["type"], rss_kib().0 / 1024);
    server.shutdown().await.unwrap();
}
