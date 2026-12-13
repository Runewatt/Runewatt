//! Which plugin a service domain belongs to. A plugin's domains are where it registers its
//! services and fires its own events, so two plugins sharing one would let either answer for
//! the other. One plugin holds each domain, decided by what is installed, never by which
//! plugin happens to load first:
//!
//! 1. Domains Runewatt's own plugins declare (`plugins/official-domains.json`) belong to them:
//!    only that plugin, signed by a key trusted for it, may use one.
//! 2. A domain spelled like a plugin's own id (`io.github.alice.demo` → `io_github_alice_demo`)
//!    belongs to that plugin.
//! 3. Otherwise the first installed plugin to declare a domain holds it, recorded in its
//!    lockfile entry ([`LockEntry::domains`]), until it's uninstalled.
//!
//! A package declaring a domain another plugin holds is refused at install. One already
//! installed (before these rules) gets no services or events under that domain when it loads.
//! Core domains (Home Assistant's and the entity platforms) are refused for every plugin by
//! the manifest check itself.

use crate::install::{LockEntry, Lockfile};
use crate::manifest::Manifest;
use std::collections::BTreeMap;
use std::sync::OnceLock;

fn official() -> &'static BTreeMap<String, String> {
    static DOMAINS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    DOMAINS.get_or_init(|| {
        serde_json::from_str(include_str!("../../../plugins/official-domains.json")).expect("official plugin domains")
    })
}

/// The official plugin a domain is reserved for, if any.
pub fn official_owner(domain: &str) -> Option<&'static str> {
    official().get(domain).map(String::as_str)
}

/// A plugin id spelled as a domain: dots and hyphens become underscores. `None` if that would
/// be too long to be a domain.
pub fn id_domain(id: &str) -> Option<String> {
    let d: String = id.chars().map(|c| if c == '.' || c == '-' { '_' } else { c }).collect();
    (d.len() <= 64).then_some(d)
}

/// Why a plugin may not use a domain.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DomainRefusal {
    /// Runewatt's own plugin `owner` declares it.
    Official { domain: String, owner: String },
    /// Another installed plugin holds it.
    Taken { domain: String, by: String },
    /// It wasn't free when this plugin was installed (it may be now: installing the plugin
    /// again claims it).
    NotHeld { domain: String },
}

impl DomainRefusal {
    pub fn domain(&self) -> &str {
        match self {
            Self::Official { domain, .. } | Self::Taken { domain, .. } | Self::NotHeld { domain } => domain,
        }
    }
}

impl std::fmt::Display for DomainRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Official { domain, owner } => {
                write!(f, "the domain {domain} is reserved for Runewatt's own plugin {owner}")
            }
            Self::Taken { domain, by } => write!(f, "the domain {domain} belongs to {by}, which is installed"),
            Self::NotHeld { domain } => write!(f, "the domain {domain} wasn't free when this plugin was installed"),
        }
    }
}

/// Whether two ids name the same plugin (one may be an official plugin's earlier id).
fn same_plugin(a: &str, b: &str) -> bool {
    crate::official_ids::canonical(a) == crate::official_ids::canonical(b)
}

/// The domains an installed plugin holds: those recorded at install, or for an entry from
/// before they were recorded, those it was installed with.
fn held(e: &LockEntry) -> &[String] {
    match (&e.domains, &e.consent) {
        (Some(d), _) => d,
        (None, Some(c)) => &c.domains,
        (None, None) => &[],
    }
}

/// Why plugin `id` may not use `domain`, given the installed plugins in `lock`. `trusted`:
/// the package is signed by a key trusted for it (for an official id, one of Runewatt's).
pub fn refusal(lock: &Lockfile, id: &str, trusted: bool, domain: &str) -> Option<DomainRefusal> {
    if let Some(owner) = official_owner(domain) {
        return (!(trusted && same_plugin(id, owner)))
            .then(|| DomainRefusal::Official { domain: domain.to_owned(), owner: owner.to_owned() });
    }
    if id_domain(id).as_deref() == Some(domain) {
        return None;
    }
    let others = lock.plugins.values().filter(|e| !same_plugin(&e.id, id));
    let mut holders =
        others.filter(|e| id_domain(&e.id).as_deref() == Some(domain) || held(e).iter().any(|d| d == domain));
    holders.next().map(|e| DomainRefusal::Taken { domain: domain.to_owned(), by: e.id.clone() })
}

/// The domains `m` declares that its plugin may use, and why it may not use the others.
pub fn sort(lock: &Lockfile, m: &Manifest, trusted: bool) -> (Vec<String>, Vec<DomainRefusal>) {
    let mut usable = Vec::new();
    let mut refused = Vec::new();
    for d in &m.domains {
        match refusal(lock, &m.id, trusted, d) {
            Some(r) => refused.push(r),
            None => usable.push(d.clone()),
        }
    }
    (usable, refused)
}

/// [`sort`] for an installed plugin: it may use only the domains it holds, besides official
/// and own-id ones.
pub fn sort_installed(
    lock: &Lockfile,
    e: &LockEntry,
    m: &Manifest,
    trusted: bool,
) -> (Vec<String>, Vec<DomainRefusal>) {
    let (usable, mut refused) = sort(lock, m, trusted);
    let Some(rec) = &e.domains else { return (usable, refused) };
    let (held, not): (Vec<String>, Vec<String>) = usable.into_iter().partition(|d| {
        rec.contains(d) || official_owner(d).is_some() || id_domain(&m.id).as_deref() == Some(d.as_str())
    });
    refused.extend(not.into_iter().map(|domain| DomainRefusal::NotHeld { domain }));
    (held, refused)
}

/// Records which domains each entry from before they were recorded holds: official plugins
/// first, then the rest in id order, each holding the domains it declared that no entry before
/// it holds. `trusted(entry)`: whether its package is signed by a key trusted for it.
/// Returns whether anything changed.
pub fn record_legacy(lock: &mut Lockfile, trusted: impl Fn(&LockEntry) -> bool) -> bool {
    let legacy: Vec<String> = lock.plugins.values().filter(|e| e.domains.is_none()).map(|e| e.id.clone()).collect();
    if legacy.is_empty() {
        return false;
    }
    let is_official = |e: &LockEntry| held(e).iter().any(|d| official_owner(d).is_some_and(|o| same_plugin(o, &e.id)));
    let mut order: Vec<String> = legacy.clone();
    order.sort_by_key(|id| (!is_official(&lock.plugins[id]), id.clone()));
    // Entries not yet recorded hold nothing while the others are decided.
    let mut decided = Lockfile {
        lock_version: lock.lock_version,
        plugins: lock
            .plugins
            .iter()
            .filter(|(_, e)| e.domains.is_some())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    };
    for id in order {
        let e = &lock.plugins[&id];
        let trusted = trusted(e);
        let keep: Vec<String> =
            held(e).iter().filter(|d| refusal(&decided, &id, trusted, d).is_none()).cloned().collect();
        let mut e = e.clone();
        e.domains = Some(keep);
        decided.plugins.insert(id.clone(), e.clone());
        lock.plugins.insert(id, e);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consent::ConsentProfile;

    fn entry(id: &str, domains: Option<&[&str]>, consent: &[&str]) -> LockEntry {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "manifest_version": 1, "id": id, "name": "x", "version": "1.0.0", "api": "0.1.0", "domains": consent,
        }))
        .unwrap();
        LockEntry {
            id: id.into(),
            state_id: None,
            version: "1.0.0".parse().unwrap(),
            api: "0.1.0".parse().unwrap(),
            manifest_digest: String::new(),
            package_sha256: String::new(),
            source: None,
            approved_capabilities: vec![],
            signed_by: vec![],
            enabled: true,
            consent: Some(ConsentProfile::from_manifest(&manifest, &[])),
            revoked: None,
            domains: domains.map(|d| d.iter().map(ToString::to_string).collect()),
        }
    }

    fn lock(entries: Vec<LockEntry>) -> Lockfile {
        Lockfile { lock_version: 1, plugins: entries.into_iter().map(|e| (e.id.clone(), e)).collect() }
    }

    #[test]
    fn official_domains_are_reserved_for_their_signed_plugin() {
        let l = lock(vec![]);
        assert_eq!(official_owner("hue_bridge"), Some("runewatt.hue"));
        assert!(refusal(&l, "runewatt.hue", true, "hue_bridge").is_none());
        // Its earlier id is the same plugin.
        assert!(refusal(&l, "dev.runewatt.examples.hue", true, "hue_bridge").is_none());
        // Not signed by a key trusted for it: a sideloaded copy claiming the id.
        assert!(matches!(refusal(&l, "runewatt.hue", false, "hue_bridge"), Some(DomainRefusal::Official { .. })));
        let r = refusal(&l, "io.github.alice.hue", true, "hue_bridge").unwrap();
        assert_eq!(r.to_string(), "the domain hue_bridge is reserved for Runewatt's own plugin runewatt.hue");
        // Even over a third-party plugin that held it first.
        let l = lock(vec![entry("io.github.alice.hue", Some(&["hue_bridge"]), &["hue_bridge"])]);
        assert!(refusal(&l, "runewatt.hue", true, "hue_bridge").is_none());
    }

    #[test]
    fn the_first_installed_plugin_holds_a_domain_and_its_own_id_is_its_own() {
        let l = lock(vec![entry("io.github.alice.demo", Some(&["demo"]), &["demo"])]);
        assert!(refusal(&l, "io.github.alice.demo", false, "demo").is_none(), "its own");
        let r = refusal(&l, "io.github.bob.demo", true, "demo").unwrap();
        assert_eq!(r, DomainRefusal::Taken { domain: "demo".into(), by: "io.github.alice.demo".into() });
        assert!(refusal(&l, "io.github.bob.demo", false, "other").is_none());
        // A domain spelled like a plugin's id is that plugin's, whoever holds it.
        let l = lock(vec![entry("io.github.mallory.x", Some(&["io_github_bob_demo"]), &["io_github_bob_demo"])]);
        assert!(refusal(&l, "io.github.bob.demo", false, "io_github_bob_demo").is_none());
        let l = lock(vec![entry("io.github.bob.demo", Some(&[]), &[])]);
        assert!(refusal(&l, "io.github.mallory.x", true, "io_github_bob_demo").is_some());
        // Uninstalling frees it.
        assert!(refusal(&lock(vec![]), "io.github.bob.demo", true, "demo").is_none());
    }

    /// An installed plugin uses only what it holds: a domain that wasn't free at install
    /// stays unused when its holder goes, until the plugin is installed again.
    #[test]
    fn an_installed_plugin_uses_only_the_domains_it_holds() {
        let e = entry("io.github.zed.demo", Some(&["zed"]), &["demo", "zed", "io_github_zed_demo"]);
        let l = lock(vec![e.clone()]);
        let m: Manifest = serde_json::from_value(serde_json::json!({
            "manifest_version": 1, "id": "io.github.zed.demo", "name": "x", "version": "1.0.0", "api": "0.1.0",
            "domains": ["demo", "zed", "io_github_zed_demo"],
        }))
        .unwrap();
        let (usable, refused) = sort_installed(&l, &e, &m, false);
        assert_eq!(usable, ["zed", "io_github_zed_demo"]);
        assert_eq!(refused, [DomainRefusal::NotHeld { domain: "demo".into() }]);
    }

    #[test]
    fn entries_from_before_claims_were_recorded_are_settled_once() {
        let mut l = lock(vec![
            entry("io.github.zed.demo", None, &["demo", "zed"]),
            entry("io.github.alice.demo", None, &["demo"]),
            entry("io.github.carol.x", Some(&["zed"]), &["zed"]),
            entry("io.github.mallory.hue", None, &["hue_bridge", "mallory"]),
            entry("runewatt.hue", None, &["hue_bridge"]),
        ]);
        assert!(record_legacy(&mut l, |_| true));
        let d = |id: &str| l.plugins[id].domains.clone().unwrap();
        assert_eq!(d("io.github.alice.demo"), ["demo"]);
        assert!(d("io.github.zed.demo").is_empty(), "demo went to the first in id order, zed was recorded");
        assert_eq!(d("runewatt.hue"), ["hue_bridge"]);
        assert_eq!(d("io.github.mallory.hue"), ["mallory"]);
        assert!(!record_legacy(&mut l, |_| true), "nothing left to settle");
    }

    /// The reserved list is every domain Runewatt's own plugins declare, and nothing else.
    #[test]
    fn official_domains_match_the_official_manifests() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let mut found = BTreeMap::new();
        for dir in [root.clone(), root.join("themes")] {
            for e in std::fs::read_dir(&dir).unwrap() {
                let path = e.unwrap().path().join("pkg/runewatt-plugin.json");
                let Ok(bytes) = std::fs::read(&path) else { continue };
                let m: Manifest = serde_json::from_slice(&bytes).unwrap();
                if !m.id.starts_with("runewatt.") {
                    continue;
                }
                for d in &m.domains {
                    assert!(found.insert(d.clone(), m.id.clone()).is_none(), "{d} declared twice");
                }
            }
        }
        assert_eq!(&found, official(), "regenerate plugins/official-domains.json from the manifests");
    }
}
