//! Public trust anchors shipped with the application. Secrets live only in Actions.
use super::{RemoteIndex, index_trust_dir, trust_dir};
use runewatt_pkg::{TrustStore, TrustedKey};
use std::path::Path;

const PUBLISHER: &str = include_str!("../../../../packaging/catalog/publisher/runewatt-publisher.pub.json");
const INDEX: &str = include_str!("../../../../packaging/catalog/index/runewatt-index.pub.json");

/// The key id that signs the official network catalog.
pub fn index_key_id() -> anyhow::Result<String> {
    Ok(serde_json::from_str::<TrustedKey>(INDEX)?.key_id)
}

/// The catalog publisher's key id: what signs official plugins in the network catalog.
pub fn publisher_key_id() -> anyhow::Result<String> {
    Ok(serde_json::from_str::<TrustedKey>(PUBLISHER)?.key_id)
}

/// The keys whose plugins are Runewatt's own and update by themselves: this release's bundle
/// key, the catalog publisher and earlier releases' bundle keys.
pub fn first_party_keys(bundle: &Path, trust: &Path) -> anyhow::Result<std::collections::BTreeSet<String>> {
    let mut keys: std::collections::BTreeSet<String> =
        TrustStore::load_dir(bundle.join("trust"))?.keys.into_iter().map(|k| k.key_id).collect();
    keys.insert(publisher_key_id()?);
    match earlier_release_keys(trust) {
        Ok(earlier) => keys.extend(earlier),
        Err(e) => tracing::warn!("plugin updates: reading earlier release keys: {e}"),
    }
    Ok(keys)
}

/// What plugins/release.py names the one-off key each release signs its bundled plugins with.
const RELEASE_SIGNER: &str = "runewatt-release";

/// Earlier releases' bundle keys kept in `trust` (bundled::register keeps them so installed
/// copies still verify after an upgrade): named as the release signer and scoped only to exact
/// `runewatt.*` plugin ids. A plugin installed from an earlier bundle stays Runewatt's own, so it
/// keeps updating by itself after Runewatt does.
pub fn earlier_release_keys(trust: &Path) -> anyhow::Result<Vec<String>> {
    let first_party =
        |scope: &str| !scope.contains('*') && runewatt_pkg::official_ids::canonical(scope).starts_with("runewatt.");
    Ok(TrustStore::load_dir(trust)?
        .keys
        .into_iter()
        .filter(|k| k.name == RELEASE_SIGNER && !k.scopes.is_empty() && k.scopes.iter().all(|s| first_party(s)))
        .map(|k| k.key_id)
        .collect())
}

/// The community catalog: plugins from other people's GitHub repositories, found and checked by
/// a daily job (scripts/community-index.py) and signed with the same index key under its own
/// name. Listed apart from Runewatt's own catalog, which wins for any id both list.
pub const COMMUNITY_NAME: &str = "runewatt-community";
pub const COMMUNITY_URL: &str = "https://runewatt.github.io/Runewatt/catalog/community.json";

pub fn register(dir: &Path) -> anyhow::Result<RemoteIndex> {
    for (bytes, target) in [(INDEX, index_trust_dir(dir)), (PUBLISHER, trust_dir(dir))] {
        let key: TrustedKey = serde_json::from_str(bytes)?;
        // Kept in step with this build: a release that adds a first-party plugin widens the
        // publisher key's scopes, which an older copy would refuse.
        let path = target.join(format!("{}.pub.json", key.key_id));
        let current = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<TrustedKey>(&b).ok());
        if current.as_ref() != Some(&key) {
            TrustStore::write_key(target, &key, false)?;
        }
    }
    Ok(RemoteIndex {
        name: "runewatt-online".into(),
        url: "https://runewatt.github.io/Runewatt/catalog/index.json".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_pkg::SecretKeyFile;

    #[test]
    fn earlier_release_keys_are_the_release_signer_scoped_to_runewatt_ids() {
        let dir = tempfile::tempdir().unwrap();
        let key = |name: &str, scopes: &[&str]| {
            let k = SecretKeyFile::generate().trusted_key(name, scopes.iter().map(|s| (*s).to_string()).collect());
            TrustStore::write_key(dir.path(), &k, true).unwrap();
            k.key_id
        };
        let old = key("runewatt-release", &["runewatt.hue", "runewatt.sonos"]);
        let renamed = key("runewatt-release", &["dev.runewatt.examples.hue"]);
        key("runewatt-release", &["runewatt.*"]);
        key("runewatt-release", &["runewatt.hue", "io.github.someone.hue"]);
        key("Someone", &["runewatt.hue"]);
        let mut found = earlier_release_keys(dir.path()).unwrap();
        found.sort();
        let mut want = vec![old, renamed];
        want.sort();
        assert_eq!(found, want);
        assert!(earlier_release_keys(&dir.path().join("missing")).unwrap().is_empty());
    }
}
