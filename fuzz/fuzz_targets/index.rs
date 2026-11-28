//! Catalog `index.json` documents and their detached signatures (fetched from the network).
//! Input: index bytes, optionally followed by `\n--sig--\n` and a signature JSON.
#![no_main]
use libfuzzer_sys::fuzz_target;
use runewatt_pkg::index::verify_index;
use runewatt_pkg::{Index, IndexPolicy, IndexSignature, TrustStore};

fuzz_target!(|data: &[u8]| {
    let sep = b"\n--sig--\n";
    let (index, sig) = match data.windows(sep.len()).position(|w| w == sep) {
        Some(i) => (&data[..i], Some(&data[i + sep.len()..])),
        None => (data, None),
    };
    if let Ok(ix) = Index::from_slice(index) {
        // from_slice has already validated every source, provenance and attestation.
        let _ = ix.search("thermo");
        for p in &ix.plugins {
            let _ = ix.plugin(&p.id);
            for v in &p.versions {
                let _ = ix.revocation(&p.id, &v.version, &v.manifest_digest);
            }
        }
    }
    let sig: Option<IndexSignature> = sig.and_then(|s| serde_json::from_slice(s).ok());
    let trust = TrustStore::default();
    let _ = verify_index(index, sig.as_ref(), &trust, 1_800_000_000, IndexPolicy::STRICT);
    let _ = verify_index(index, sig.as_ref(), &trust, 1_800_000_000, IndexPolicy::DEV);
});
