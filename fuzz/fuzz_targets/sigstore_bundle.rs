//! Sigstore bundles (shipped inside packages as `signatures/sigstore-bundle.json`): parsing
//! and the offline verification + identity policy. Must never panic and never accept.
#![no_main]
use libfuzzer_sys::fuzz_target;
use runewatt_pkg::ProvenancePolicy;

fuzz_target!(|data: &[u8]| {
    let policy = ProvenancePolicy {
        repository: "runewatt/example".into(),
        workflow: ".github/workflows/release.yml".into(),
        refs: vec!["refs/tags/*".into()],
    };
    let digest = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    if let Ok(info) = runewatt_pkg::provenance::verify_bundle(digest, data, &policy) {
        panic!("fuzzed bundle verified: {info:?}");
    }
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = runewatt_pkg::provenance::check_identity(
            &policy,
            Some("https://token.actions.githubusercontent.com"),
            s,
            Some(s),
        );
    }
});
