//! Exact first-party package renames. This is not a wildcard alias for third-party packages.
use std::{collections::BTreeMap, sync::OnceLock};

fn aliases() -> &'static BTreeMap<String, String> {
    static IDS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    IDS.get_or_init(|| {
        serde_json::from_str(include_str!("../../../plugins/id-migrations.json")).expect("official plugin IDs")
    })
}

pub fn canonical(id: &str) -> &str {
    aliases().get(id).map_or(id, String::as_str)
}

pub fn legacy(id: &str) -> Option<&'static str> {
    aliases().iter().find_map(|(old, new)| (new == id).then_some(old.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shipped_ids_are_aliased() {
        assert_eq!(canonical("dev.runewatt.examples.hue"), "runewatt.hue");
        assert_eq!(legacy("runewatt.hue"), Some("dev.runewatt.examples.hue"));
        for id in ["dev.runewatt.examples.hello", "dev.runewatt.examples.custom", "org.other.hue", "runewatt.custom"] {
            assert_eq!(canonical(id), id);
            assert_eq!(legacy(id), None);
        }
    }

    #[test]
    fn current_and_withheld_manifests_preserve_aliases_and_publisher_scopes() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let release: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("plugins/release-plugins.json")).unwrap()).unwrap();
        let publisher: crate::TrustedKey = serde_json::from_slice(
            &std::fs::read(root.join("packaging/catalog/publisher/runewatt-publisher.pub.json")).unwrap(),
        )
        .unwrap();
        let mut ids = std::collections::BTreeSet::new();
        for (group, prefix) in [("integrations", "plugins"), ("themes", "plugins/themes")] {
            for name in release[group].as_array().unwrap() {
                let path = root.join(prefix).join(name.as_str().unwrap()).join("pkg/runewatt-plugin.json");
                let manifest: crate::Manifest = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                manifest.validate().unwrap();
                assert!(manifest.id.starts_with("runewatt."));
                assert!(ids.insert(manifest.id.clone()), "duplicate {}", manifest.id);
                assert!(publisher.scopes.contains(&manifest.id));
            }
        }
        let withheld_ids: std::collections::BTreeSet<String> = release["withheld"]
            .as_object()
            .unwrap()
            .keys()
            .map(|name| {
                let path = root.join("plugins").join(name).join("pkg/runewatt-plugin.json");
                let m: crate::Manifest = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                assert!(!ids.contains(&m.id), "withheld package must not ship: {}", m.id);
                m.id
            })
            .collect();
        for (old, new) in aliases() {
            assert!(ids.contains(new) || withheld_ids.contains(new), "alias for an unknown package: {new}");
            assert!(publisher.scopes.contains(old), "older installs must remain verifiable: {old}");
            assert!(publisher.scopes.contains(new), "current installs must remain verifiable: {new}");
        }
    }
}
