//! Trust only the packages named by the bundle distributed alongside the executable.
//! Keep prior release keys in the config so installed packages survive an upgrade.
use anyhow::{Context, Result, ensure};
use runewatt_pkg::{Index, TrustStore};
use std::path::Path;

pub(super) fn register(bundle: &Path, trust: &Path) -> Result<()> {
    let index = Index::from_slice(&std::fs::read(bundle.join("index.json"))?)?;
    ensure!(!index.plugins.is_empty(), "bundled plugin catalog is empty");
    let keys = TrustStore::load_dir(bundle.join("trust"))?;
    ensure!(!keys.keys.is_empty(), "bundled plugin signing key is missing");
    for key in &keys.keys {
        ensure!(
            !key.scopes.is_empty() && key.scopes.iter().all(|s| index.plugins.iter().any(|p| &p.id == s)),
            "bundled signing keys must be scoped to exact catalog plugin ids"
        );
    }
    // The bundle is part of the trusted application distribution, not a user-selected catalog.
    // Retain an existing trust record rather than overwriting an administrator's changes.
    for key in &keys.keys {
        if !trust.join(format!("{}.pub.json", key.key_id)).exists() {
            TrustStore::write_key(trust, key, false).context("registering bundled plugin signer")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_pkg::SecretKeyFile;
    use serde_json::json;

    fn bundle(path: &Path, scope: &str) {
        std::fs::create_dir_all(path).unwrap();
        std::fs::write(
            path.join("index.json"),
            json!({
                "index_version":1, "name":"runewatt", "plugins":[
                    {"id":"dev.runewatt.examples.hue", "name":"Hue", "versions":[]}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let key = SecretKeyFile::generate().trusted_key("Release", vec![scope.into()]);
        TrustStore::write_key(path.join("trust"), &key, true).unwrap();
    }

    #[test]
    fn retains_prior_release_keys_and_existing_trust_records() {
        let root = tempfile::tempdir().unwrap();
        let trust = root.path().join("config/trust");
        for version in ["old", "new"] {
            let dir = root.path().join(version);
            bundle(&dir, "dev.runewatt.examples.hue");
            register(&dir, &trust).unwrap();
            register(&dir, &trust).unwrap();
        }
        assert_eq!(TrustStore::load_dir(&trust).unwrap().keys.len(), 2);
        let mut key = TrustStore::load_dir(&trust).unwrap().keys.remove(0);
        key.name = "Administrator's label".into();
        TrustStore::write_key(&trust, &key, false).unwrap();
        register(&root.path().join("old"), &trust).unwrap();
        register(&root.path().join("new"), &trust).unwrap();
        assert!(TrustStore::load_dir(&trust).unwrap().keys.iter().any(|k| k.name == key.name));
    }

    #[test]
    fn rejects_broad_signers_and_missing_bundles() {
        let root = tempfile::tempdir().unwrap();
        let trust = root.path().join("trust");
        assert!(register(&root.path().join("missing"), &trust).is_err());
        for (n, scope) in ["*", "dev.runewatt.examples.*", "another.publisher.plugin"].iter().enumerate() {
            let dir = root.path().join(n.to_string());
            bundle(&dir, scope);
            assert!(register(&dir, &trust).is_err());
        }
        assert!(!trust.exists());
    }
}
