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
