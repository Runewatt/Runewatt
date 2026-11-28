//! Keyless provenance against a real GitHub Actions attestation (offline).

use runewatt_pkg::ProvenancePolicy;
use runewatt_pkg::provenance::{GITHUB_ACTIONS_ISSUER, verify_bundle};

const BUNDLE: &[u8] = include_bytes!("fixtures/sigstore/conda-attestation.sigstore.json");
const ARTIFACT: &[u8] = include_bytes!("fixtures/sigstore/signed-package-2.1.0-hb0f4dca_0.conda");

fn policy() -> ProvenancePolicy {
    ProvenancePolicy {
        repository: "prefix-dev/sigstore-example".into(),
        workflow: ".github/workflows/action.yaml".into(),
        refs: vec!["refs/heads/main".into()],
    }
}

fn digest() -> String {
    runewatt_pkg::sha256_digest(ARTIFACT)
}

#[test]
fn real_github_attestation_verifies() {
    let info = verify_bundle(&digest(), BUNDLE, &policy()).expect("real attestation must verify");
    assert_eq!(info.repository, "prefix-dev/sigstore-example");
    assert_eq!(info.workflow, ".github/workflows/action.yaml");
    assert_eq!(info.git_ref, "refs/heads/main");
    assert_eq!(
        info.identity,
        "https://github.com/prefix-dev/sigstore-example/.github/workflows/action.yaml@refs/heads/main"
    );
    let commit = info.commit.as_deref().expect("commit claim");
    assert_eq!(commit.len(), 40, "{commit}");
    assert!(info.log_index.is_some_and(|i| i > 0));
    assert!(info.integrated_time.is_some());
    assert_eq!(info.subject_digest, digest());
    let _ = GITHUB_ACTIONS_ISSUER;
}

#[test]
fn wrong_pins_are_rejected() {
    let mut p = policy();
    p.repository = "mallory/sigstore-example".into();
    assert!(verify_bundle(&digest(), BUNDLE, &p).is_err(), "other repo");

    let mut p = policy();
    p.workflow = ".github/workflows/release.yml".into();
    assert!(verify_bundle(&digest(), BUNDLE, &p).is_err(), "other workflow");

    let mut p = policy();
    p.refs = vec!["refs/tags/*".into()];
    let err = verify_bundle(&digest(), BUNDLE, &p).unwrap_err().to_string();
    assert!(err.contains("ref"), "branch build must not pass a tags-only policy: {err}");
}

#[test]
fn wrong_subject_digest_is_rejected() {
    let other = runewatt_pkg::sha256_digest(b"not the artifact");
    assert!(verify_bundle(&other, BUNDLE, &policy()).is_err());
}

#[test]
fn tampered_bundle_is_rejected() {
    // Flip one character inside the DSSE signature.
    let mut v: serde_json::Value = serde_json::from_slice(BUNDLE).unwrap();
    let sig = v["dsseEnvelope"]["signatures"][0]["sig"].as_str().unwrap().to_string();
    let mut chars: Vec<char> = sig.chars().collect();
    let i = chars.len() / 2;
    chars[i] = if chars[i] == 'A' { 'B' } else { 'A' };
    v["dsseEnvelope"]["signatures"][0]["sig"] = chars.into_iter().collect::<String>().into();
    let tampered = serde_json::to_vec(&v).unwrap();
    assert!(verify_bundle(&digest(), &tampered, &policy()).is_err());

    // Drop the transparency-log entry: verification must not pass without Rekor.
    let mut v: serde_json::Value = serde_json::from_slice(BUNDLE).unwrap();
    v["verificationMaterial"]["tlogEntries"] = serde_json::json!([]);
    let no_tlog = serde_json::to_vec(&v).unwrap();
    assert!(verify_bundle(&digest(), &no_tlog, &policy()).is_err());
}
