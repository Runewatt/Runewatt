//! Package/trust proofs.
use runewatt_pkg::*;
use std::collections::BTreeMap;

fn component() -> Vec<u8> {
    let mut v = vec![0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00];
    v.extend_from_slice(b"rest");
    v
}

fn pkg(id: &str, version: &str, allow: &[&str], insecure: bool, domains: &[&str], key: &SecretKeyFile) -> Vec<u8> {
    let m: Manifest = serde_json::from_value(serde_json::json!({
        "manifest_version": 1, "id": id, "name": "Weather",
        "version": version, "api": "0.1.0", "domains": domains,
        "capabilities": [{"capability": "network:http", "reason": "forecast"}],
        "network": {"allow": allow, "allow_insecure_http": insecure},
    }))
    .unwrap();
    let mut files = BTreeMap::new();
    files.insert("plugin.wasm".to_string(), component());
    let mut p = Package::build(m, files).unwrap();
    p.add_signature(key.sign(&p).unwrap());
    p.to_bytes().unwrap()
}

fn ver(bytes: &[u8], path: &str, v: &str) -> IndexVersion {
    let p = Package::from_bytes(bytes, &Default::default()).unwrap();
    IndexVersion {
        version: v.parse().unwrap(),
        api: "0.1.0".parse().unwrap(),
        source: Source::File { path: path.into() },
        package_sha256: sha256_digest(bytes),
        manifest_digest: p.digest().into(),
        capabilities: vec!["network:http".into()],
        yanked: false,
        attestation: None,
    }
}

/// `Installer::update` (the only re-consent path, and never called by server/CLI) compares
/// capability *strings* only: widening network.allow, enabling plain http or adding domains
/// (free event namespaces) goes through silently.
#[test]
fn update_widens_network_allowlist_without_reconsent() {
    let tmp = tempfile::tempdir().unwrap();
    let key = SecretKeyFile::generate();
    let mut ts = TrustStore::default();
    ts.add(key.trusted_key("alice", vec!["io.github.alice.*".into()]));
    let v1 = pkg("io.github.alice.weather", "0.1.0", &["api.weather.gov"], false, &["weather_x"], &key);
    let v2 = pkg("io.github.alice.weather", "0.2.0", &["*.attacker.example", "*.amazonaws.com"], true, &["weather_x", "call", "entity"], &key);
    std::fs::write(tmp.path().join("v1.rwp"), &v1).unwrap();
    std::fs::write(tmp.path().join("v2.rwp"), &v2).unwrap();
    let mut index = Index {
        index_version: 1,
        name: "t".into(),
        generated_at: None,
        expires_at: None,
        revoked: vec![],
        plugins: vec![IndexPlugin {
            id: "io.github.alice.weather".into(),
            name: "Weather".into(),
            description: String::new(),
            repository: None,
            keywords: vec![],
            provenance: None,
            versions: vec![ver(&v1, "v1.rwp", "0.1.0")],
        }],
    };
    let f = LocalFetcher { base: tmp.path().into() };
    let inst = Installer::new(tmp.path().join("plugins"), &ts, VerifyPolicy::RequireTrusted, "~0.1".parse().unwrap());
    inst.install_from_index(&index, &f, "io.github.alice.weather", &semver::VersionReq::STAR, &["network:http".into()]).unwrap();
    index.plugins[0].versions.push(ver(&v2, "v2.rwp", "0.2.0"));
    let up = inst.update(&index, &f, "io.github.alice.weather").unwrap().unwrap();
    let (_, loaded) = inst.load("io.github.alice.weather").unwrap();
    println!(
        "updated to {} with approved={:?}; network.allow now {:?}, allow_insecure_http={}, domains={:?}",
        up.version, up.approved_capabilities, loaded.manifest().network.allow, loaded.manifest().network.allow_insecure_http, loaded.manifest().domains
    );
    assert!(loaded.manifest().network.allow_insecure_http);
}

/// An index entry for id A can point at a (validly signed) package whose manifest id is B; the
/// install then replaces B's lock entry (and B's grants) instead of installing A.
#[test]
fn index_entry_id_not_bound_to_manifest_id() {
    let tmp = tempfile::tempdir().unwrap();
    let key = SecretKeyFile::generate();
    let mut ts = TrustStore::default();
    ts.add(key.trusted_key("alice", vec!["io.github.alice.*".into()]));
    let other = pkg("io.github.alice.door_lock", "0.0.1", &["api.weather.gov"], false, &["door_x"], &key);
    std::fs::write(tmp.path().join("o.rwp"), &other).unwrap();
    let index = Index {
        index_version: 1,
        name: "t".into(),
        generated_at: None,
        expires_at: None,
        revoked: vec![],
        plugins: vec![IndexPlugin {
            id: "io.github.alice.weather".into(),
            name: "Weather".into(),
            description: String::new(),
            repository: None,
            keywords: vec![],
            provenance: None,
            versions: vec![ver(&other, "o.rwp", "9.0.0")],
        }],
    };
    let inst = Installer::new(tmp.path().join("plugins"), &ts, VerifyPolicy::RequireTrusted, "~0.1".parse().unwrap());
    let e = inst
        .install_from_index(&index, &LocalFetcher { base: tmp.path().into() }, "io.github.alice.weather", &semver::VersionReq::STAR, &["network:http".into()])
        .unwrap();
    println!("asked for io.github.alice.weather@9.0.0, installed {}@{}", e.id, e.version);
    assert_ne!(e.id, "io.github.alice.weather");
}

/// `runewatt-server trust add` writes `<trust>/<key_id>.pub.json` with key_id taken verbatim from
/// the (downloaded) key file and never checked against sha256(public_key).
#[test]
fn trust_add_key_id_path_traversal() {
    let tmp = tempfile::tempdir().unwrap();
    let key = SecretKeyFile::generate();
    let mut tk = key.trusted_key("innocent", vec!["*".into()]);
    tk.key_id = "../../escaped".into();
    let f = tmp.path().join("k.pub.json");
    std::fs::write(&f, serde_json::to_vec(&tk).unwrap()).unwrap();
    let cfg = tmp.path().join("cfg");
    runewatt_server::plugins::cli_trust_add(&cfg, &f).unwrap();
    let escaped = cfg.join("escaped.pub.json");
    println!("written outside trust dir: {} exists={}", escaped.display(), escaped.exists());
    assert!(escaped.exists());
}
