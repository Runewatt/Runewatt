//! End-to-end `rwp` CLI flow: keys, pack, signed index, verify, install, update
//! with re-consent, revocation. File sources only (network paths are covered
//! by tests/registry.rs).

use std::path::Path;
use std::process::{Command, Output};

fn rwp(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rwp")).current_dir(dir).args(args).output().unwrap()
}

fn ok(dir: &Path, args: &[&str]) -> String {
    let out = rwp(dir, args);
    assert!(
        out.status.success(),
        "rwp {args:?} failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn fail(dir: &Path, args: &[&str]) -> String {
    let out = rwp(dir, args);
    assert!(!out.status.success(), "rwp {args:?} unexpectedly succeeded:\n{}", String::from_utf8_lossy(&out.stdout));
    String::from_utf8_lossy(&out.stderr).to_string()
}

fn write_pkg_dir(dir: &Path, version: &str, allow: &[&str]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("plugin.wasm"), [0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00]).unwrap();
    let m = serde_json::json!({
        "manifest_version": 1, "id": "io.github.alice.weather", "name": "Weather",
        "version": version, "api": "0.1.0", "domains": ["weather_x"], "entity_domains": ["sensor"],
        "capabilities": [{"capability": "network:http", "reason": "Fetch forecasts"}],
        "network": {"allow": allow},
    });
    std::fs::write(dir.join("runewatt-plugin.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
}

#[test]
fn full_cli_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    std::fs::create_dir_all(d.join("trust")).unwrap();
    std::fs::create_dir_all(d.join("index-trust")).unwrap();
    std::fs::create_dir_all(d.join("dist")).unwrap();

    ok(d, &["keygen", "alice", "--scope", "io.github.alice.*", "--out", "keys"]);
    ok(d, &["keygen", "indexbot", "--scope", "index:community", "--out", "keys"]);
    std::fs::copy(d.join("keys/alice.pub.json"), d.join("trust/alice.pub.json")).unwrap();
    std::fs::copy(d.join("keys/indexbot.pub.json"), d.join("index-trust/indexbot.pub.json")).unwrap();
    // keygen without a scope is refused (no implicit "*").
    fail(d, &["keygen", "lazy", "--out", "keys"]);

    write_pkg_dir(&d.join("v1"), "1.0.0", &["api.weather.gov"]);
    write_pkg_dir(&d.join("v2"), "1.1.0", &["api.weather.gov", "*.attacker.example"]);
    ok(d, &["pack", "v1", "-o", "dist/w-1.0.0.rwp", "--key", "keys/alice.key.json"]);
    ok(d, &["pack", "v2", "-o", "dist/w-1.1.0.rwp", "--key", "keys/alice.key.json"]);
    let inspect = ok(d, &["inspect", "dist/w-1.0.0.rwp"]);
    assert!(inspect.contains("entity domains sensor") && inspect.contains("[Review]"), "{inspect}");

    // Index with only v1, signed.
    ok(d, &["index", "build", "dist/w-1.0.0.rwp", "--name", "community", "-o", "dist/index.json"]);
    ok(d, &["index", "sign", "dist/index.json", "--key", "keys/indexbot.key.json"]);
    let v = ok(d, &["index", "verify", "dist/index.json", "--trust", "index-trust"]);
    assert!(v.contains("OK index community"), "{v}");
    // The author key isn't trusted for indexes.
    fail(d, &["index", "verify", "dist/index.json", "--trust", "trust"]);

    // Strict install needs the index trust; dev-index bypasses for local testing only.
    let e = fail(
        d,
        &["install", "io.github.alice.weather", "--index", "dist/index.json", "--trust", "trust", "--plugins-dir", "p"],
    );
    assert!(e.contains("index rejected"), "{e}");
    ok(
        d,
        &[
            "install",
            "io.github.alice.weather",
            "--index",
            "dist/index.json",
            "--index-trust",
            "index-trust",
            "--trust",
            "trust",
            "--plugins-dir",
            "p",
            "--approve-all",
        ],
    );
    assert!(ok(d, &["list", "--plugins-dir", "p"]).contains("io.github.alice.weather@1.0.0"));

    // v2 widens the network allowlist under the same capability string: update stops.
    ok(d, &["index", "build", "dist/w-1.0.0.rwp", "dist/w-1.1.0.rwp", "--name", "community", "-o", "dist/index.json"]);
    ok(d, &["index", "sign", "dist/index.json", "--key", "keys/indexbot.key.json"]);
    let e = fail(
        d,
        &[
            "update",
            "io.github.alice.weather",
            "--index",
            "dist/index.json",
            "--index-trust",
            "index-trust",
            "--trust",
            "trust",
            "--plugins-dir",
            "p",
        ],
    );
    assert!(e.contains("*.attacker.example"), "{e}");
    assert!(ok(d, &["list", "--plugins-dir", "p"]).contains("@1.0.0"));

    // A tampered index (signature no longer matches) is rejected.
    let mut idx = std::fs::read(d.join("dist/index.json")).unwrap();
    idx.extend_from_slice(b"\n");
    std::fs::write(d.join("dist/index.json"), &idx).unwrap();
    fail(d, &["search", "weather", "--index", "dist/index.json", "--index-trust", "index-trust"]);

    // Revocation: the installed 1.0.0 is disabled on update.
    std::fs::write(
        d.join("revoked.json"),
        r#"[{"id":"io.github.alice.weather","version":"1.0.0","reason":"leaks API key"}]"#,
    )
    .unwrap();
    ok(
        d,
        &[
            "index",
            "build",
            "dist/w-1.0.0.rwp",
            "--name",
            "community",
            "--revoked",
            "revoked.json",
            "-o",
            "dist/index.json",
        ],
    );
    ok(d, &["index", "sign", "dist/index.json", "--key", "keys/indexbot.key.json"]);
    let out = rwp(
        d,
        &[
            "update",
            "io.github.alice.weather",
            "--index",
            "dist/index.json",
            "--index-trust",
            "index-trust",
            "--trust",
            "trust",
            "--plugins-dir",
            "p",
        ],
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("revoked and disabled"), "{out:?}");
    assert!(ok(d, &["list", "--plugins-dir", "p"]).contains("REVOKED"));

    // Legacy `rwp index <pkgs> --name -o` (used by plugins/build.sh) still works.
    ok(d, &["index", "dist/w-1.0.0.rwp", "--name", "legacy", "-o", "dist/legacy.json"]);
    assert!(std::fs::read_to_string(d.join("dist/legacy.json")).unwrap().contains("\"name\": \"legacy\""));
}

#[test]
fn verify_provenance_cli_against_real_bundle() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sigstore");
    let digest =
        runewatt_pkg::sha256_digest(&std::fs::read(fixtures.join("signed-package-2.1.0-hb0f4dca_0.conda")).unwrap());
    let bundle = fixtures.join("conda-attestation.sigstore.json");
    let tmp = tempfile::tempdir().unwrap();
    let out = ok(
        tmp.path(),
        &[
            "verify-provenance",
            &digest,
            "--bundle",
            bundle.to_str().unwrap(),
            "--repo",
            "prefix-dev/sigstore-example",
            "--workflow",
            ".github/workflows/action.yaml",
            "--ref",
            "refs/heads/main",
        ],
    );
    assert!(out.contains("\"git_ref\": \"refs/heads/main\""), "{out}");
    fail(
        tmp.path(),
        &[
            "verify-provenance",
            &digest,
            "--bundle",
            bundle.to_str().unwrap(),
            "--repo",
            "prefix-dev/sigstore-example",
            "--workflow",
            ".github/workflows/action.yaml",
        ],
    ); // default policy: tags only
}

/// Gate N4: `rwp install` (file and index paths) used to apply a widening upgrade with only a
/// "note" (file) or nothing at all (index). It now refuses unless `--accept-changes` is given.
#[test]
fn install_refuses_widening_upgrade_without_accept_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    std::fs::create_dir_all(d.join("trust")).unwrap();
    std::fs::create_dir_all(d.join("dist")).unwrap();
    ok(d, &["keygen", "alice", "--scope", "io.github.alice.*", "--out", "keys"]);
    std::fs::copy(d.join("keys/alice.pub.json"), d.join("trust/alice.pub.json")).unwrap();
    write_pkg_dir(&d.join("v1"), "1.0.0", &["api.weather.gov"]);
    write_pkg_dir(&d.join("v2"), "1.1.0", &["api.weather.gov", "*.attacker.example"]);
    ok(d, &["pack", "v1", "-o", "dist/w-1.0.0.rwp", "--key", "keys/alice.key.json"]);
    ok(d, &["pack", "v2", "-o", "dist/w-1.1.0.rwp", "--key", "keys/alice.key.json"]);
    ok(d, &["install", "dist/w-1.0.0.rwp", "--trust", "trust", "--plugins-dir", "p", "--approve", "network:http"]);

    // File path: same capability string, wider allowlist -> refused, still on 1.0.0.
    let e = fail(
        d,
        &["install", "dist/w-1.1.0.rwp", "--trust", "trust", "--plugins-dir", "p", "--approve", "network:http"],
    );
    assert!(e.contains("*.attacker.example") && e.contains("--accept-changes"), "{e}");
    assert!(ok(d, &["list", "--plugins-dir", "p"]).contains("@1.0.0"));

    // Index path: same.
    ok(d, &["index", "build", "dist/w-1.0.0.rwp", "dist/w-1.1.0.rwp", "--name", "community", "-o", "dist/index.json"]);
    let e = fail(
        d,
        &[
            "install",
            "io.github.alice.weather",
            "--index",
            "dist/index.json",
            "--dev-index",
            "--trust",
            "trust",
            "--plugins-dir",
            "p",
            "--approve-all",
        ],
    );
    assert!(e.contains("*.attacker.example") && e.contains("--accept-changes"), "{e}");
    assert!(ok(d, &["list", "--plugins-dir", "p"]).contains("@1.0.0"));

    // Explicit acceptance installs it.
    ok(
        d,
        &[
            "install",
            "dist/w-1.1.0.rwp",
            "--trust",
            "trust",
            "--plugins-dir",
            "p",
            "--approve",
            "network:http",
            "--accept-changes",
        ],
    );
    assert!(ok(d, &["list", "--plugins-dir", "p"]).contains("@1.1.0"));
}
