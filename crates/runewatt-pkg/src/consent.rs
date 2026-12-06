//! What the user consented to, and what changed.
//!
//! Capabilities are only part of what a user approves at install time. A
//! plugin's power also depends on its network allowlist, whether plain HTTP is
//! allowed, which service/event domains it claims, which entity platforms it may
//! create entities in, and its resource limits. A [`ConsentProfile`] records all
//! of that; [`ConsentProfile::diff`] compares it to a new manifest so an update
//! that widens *any* of it stops for re-consent.

use crate::capability::{Capability, Risk};
use crate::manifest::Manifest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Snapshot of what was shown to (and approved by) the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentProfile {
    /// Every capability the manifest requested when the user was asked.
    pub requested_capabilities: Vec<String>,
    /// The subset the user approved.
    pub approved_capabilities: Vec<String>,
    #[serde(default)]
    pub network_allow: Vec<String>,
    #[serde(default)]
    pub allow_insecure_http: bool,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub entity_domains: Vec<String>,
    #[serde(default)]
    pub memory_mb: u32,
    #[serde(default)]
    pub storage_kb: u32,
    #[serde(default)]
    pub ui_access: Vec<String>,
}

impl ConsentProfile {
    /// Profile for `manifest` with `approved` (filtered to what it requests).
    pub fn from_manifest(manifest: &Manifest, approved: &[String]) -> Self {
        let requested: Vec<String> = manifest.capabilities.iter().map(|c| c.capability.clone()).collect();
        let approved_capabilities = approved.iter().filter(|a| requested.contains(a)).cloned().collect::<BTreeSet<_>>();
        ConsentProfile {
            requested_capabilities: sorted(requested),
            approved_capabilities: approved_capabilities.into_iter().collect(),
            network_allow: sorted(manifest.network.allow.clone()),
            allow_insecure_http: manifest.network.allow_insecure_http,
            domains: sorted(manifest.domains.clone()),
            entity_domains: sorted(manifest.entity_domains.clone()),
            memory_mb: manifest.limits.memory_mb,
            storage_kb: manifest.limits.storage_kb,
            ui_access: sorted(crate::plugin_ui::consent(manifest)),
        }
    }

    /// What `new` asks for beyond this profile. Grants carry over only for
    /// capabilities the new manifest still requests (see [`ConsentDiff::carried_grants`]).
    pub fn diff(&self, new: &Manifest) -> ConsentDiff {
        let n = ConsentProfile::from_manifest(new, &self.approved_capabilities);
        let added = |old: &[String], new: &[String]| -> Vec<String> {
            new.iter().filter(|x| !old.contains(x)).cloned().collect()
        };
        let new_capabilities: Vec<CapabilityChange> = added(&self.requested_capabilities, &n.requested_capabilities)
            .into_iter()
            .map(|c| {
                let risk = c.parse::<Capability>().map(|p| p.risk()).unwrap_or(Risk::High);
                let reason =
                    new.capabilities.iter().find(|r| r.capability == c).map(|r| r.reason.clone()).unwrap_or_default();
                CapabilityChange { capability: c, risk, reason }
            })
            .collect();
        let entity_domains_added = added(&self.entity_domains, &n.entity_domains);
        let sensitive_entity_domains_added = entity_domains_added
            .iter()
            .filter(|d| crate::manifest::SENSITIVE_ENTITY_DOMAINS.contains(&d.as_str()))
            .cloned()
            .collect();
        ConsentDiff {
            ui_access_added: added(&self.ui_access, &n.ui_access),
            new_capabilities,
            removed_capabilities: added(&n.requested_capabilities, &self.requested_capabilities),
            network_allow_added: added(&self.network_allow, &n.network_allow),
            insecure_http_enabled: n.allow_insecure_http && !self.allow_insecure_http,
            domains_added: added(&self.domains, &n.domains),
            entity_domains_added,
            sensitive_entity_domains_added,
            // Profiles reconstructed from v0.1 lockfiles carry 0 (unknown): compare against the
            // manifest defaults instead of ignoring growth (gate L-10).
            memory_mb: {
                let old =
                    if self.memory_mb == 0 { crate::manifest::Limits::default().memory_mb } else { self.memory_mb };
                (n.memory_mb > old).then_some((old, n.memory_mb))
            },
            storage_kb: {
                let old =
                    if self.storage_kb == 0 { crate::manifest::Limits::default().storage_kb } else { self.storage_kb };
                (n.storage_kb > old).then_some((old, n.storage_kb))
            },
            carried_grants: n.approved_capabilities,
        }
    }
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    v
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityChange {
    pub capability: String,
    pub risk: Risk,
    pub reason: String,
}

/// Structured "what's new" for a re-consent prompt. Serializes to JSON for the
/// UI. [`ConsentDiff::needs_consent`] is false only when nothing widened.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentDiff {
    #[serde(default)]
    pub ui_access_added: Vec<String>,
    pub new_capabilities: Vec<CapabilityChange>,
    /// No longer requested (informational; grants for them are dropped).
    pub removed_capabilities: Vec<String>,
    pub network_allow_added: Vec<String>,
    pub insecure_http_enabled: bool,
    pub domains_added: Vec<String>,
    pub entity_domains_added: Vec<String>,
    pub sensitive_entity_domains_added: Vec<String>,
    /// (old, new) when the requested memory ceiling grew.
    pub memory_mb: Option<(u32, u32)>,
    /// (old, new) when the requested storage quota grew.
    pub storage_kb: Option<(u32, u32)>,
    /// Previously approved capabilities that the new version still requests.
    pub carried_grants: Vec<String>,
}

impl ConsentDiff {
    /// Everything `manifest` asks for, as a diff from nothing (fresh install).
    pub fn fresh(manifest: &Manifest) -> Self {
        let empty = ConsentProfile::default();
        let mut d = empty.diff(manifest);
        d.memory_mb = None;
        d.storage_kb = None;
        d
    }

    /// True if anything widened (new capabilities, hosts, plain HTTP, domains,
    /// entity domains, or larger limits).
    pub fn needs_consent(&self) -> bool {
        !self.ui_access_added.is_empty()
            || !self.new_capabilities.is_empty()
            || !self.network_allow_added.is_empty()
            || self.insecure_http_enabled
            || !self.domains_added.is_empty()
            || !self.entity_domains_added.is_empty()
            || self.memory_mb.is_some()
            || self.storage_kb.is_some()
    }

    /// Highest risk among the changes (for badge color).
    pub fn max_risk(&self) -> Risk {
        let mut r = Risk::Low;
        for c in &self.new_capabilities {
            r = r.max(c.risk);
        }
        if self.insecure_http_enabled || !self.sensitive_entity_domains_added.is_empty() {
            r = Risk::High;
        }
        if !self.network_allow_added.is_empty()
            || !self.ui_access_added.is_empty()
            || !self.domains_added.is_empty()
            || !self.entity_domains_added.is_empty()
        {
            r = r.max(Risk::Review);
        }
        r
    }

    /// One line per change, for logs and CLI prompts.
    pub fn summary(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.ui_access_added.is_empty() {
            out.push(format!("plugin interfaces: {}", self.ui_access_added.join(", ")));
        }
        for c in &self.new_capabilities {
            out.push(format!("new capability {} ({:?})", c.capability, c.risk));
        }
        if !self.network_allow_added.is_empty() {
            out.push(format!("new network hosts {}", self.network_allow_added.join(", ")));
        }
        if self.insecure_http_enabled {
            out.push("enables plain http://".into());
        }
        if !self.domains_added.is_empty() {
            out.push(format!("new domains {}", self.domains_added.join(", ")));
        }
        if !self.entity_domains_added.is_empty() {
            out.push(format!("may create entities in {}", self.entity_domains_added.join(", ")));
        }
        if let Some((a, b)) = self.memory_mb {
            out.push(format!("memory {a} -> {b} MiB"));
        }
        if let Some((a, b)) = self.storage_kb {
            out.push(format!("storage {a} -> {b} KiB"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(extra: serde_json::Value) -> Manifest {
        let mut base = serde_json::json!({
            "manifest_version": 1, "id": "io.github.alice.weather", "name": "W",
            "version": "0.1.0", "api": "0.1.0", "domains": ["weather_x"],
            "capabilities": [{"capability": "network:http", "reason": "forecast"}],
            "network": {"allow": ["api.weather.gov"]},
        });
        for (k, v) in extra.as_object().unwrap() {
            base[k] = v.clone();
        }
        serde_json::from_value(base).unwrap()
    }

    #[test]
    fn network_widening_and_plain_http_need_consent() {
        let old = ConsentProfile::from_manifest(&m(serde_json::json!({})), &["network:http".into()]);
        assert!(!old.diff(&m(serde_json::json!({}))).needs_consent());

        // Same capability string, wider allowlist + plain http (the v0.1 review's M3 PoC).
        let d = old.diff(&m(serde_json::json!({
            "network": {"allow": ["*.attacker.example", "*.amazonaws.com"], "allow_insecure_http": true},
        })));
        assert!(d.needs_consent());
        assert_eq!(d.network_allow_added, vec!["*.amazonaws.com", "*.attacker.example"]);
        assert!(d.insecure_http_enabled);
        assert_eq!(d.max_risk(), Risk::High);
        assert_eq!(d.carried_grants, vec!["network:http"]);
    }

    #[test]
    fn domains_entity_domains_limits_capabilities() {
        let old = ConsentProfile::from_manifest(
            &m(serde_json::json!({"entity_domains": ["sensor"]})),
            &["network:http".into()],
        );
        let d = old.diff(&m(serde_json::json!({
            "domains": ["weather_x", "weather_y"],
            "entity_domains": ["sensor", "lock"],
            "limits": {"memory_mb": 256, "storage_kb": 1024},
            "capabilities": [
                {"capability": "network:http", "reason": "forecast"},
                {"capability": "events:subscribe:state_changed", "reason": "follow sensors"}
            ],
        })));
        assert_eq!(d.domains_added, vec!["weather_y"]);
        assert_eq!(d.entity_domains_added, vec!["lock"]);
        assert_eq!(d.sensitive_entity_domains_added, vec!["lock"]);
        assert_eq!(d.memory_mb, Some((32, 256)));
        assert_eq!(d.new_capabilities[0].capability, "events:subscribe:state_changed");
        assert_eq!(d.new_capabilities[0].risk, Risk::Low, "filtered to what it may read");
        assert_eq!(d.max_risk(), Risk::High, "a lock entity type is still high");
        assert_eq!(d.new_capabilities[0].reason, "follow sensors");
        assert!(d.summary().len() >= 4);
    }

    #[test]
    fn declined_capability_is_not_reasked_and_removed_grants_drop() {
        let v1 = m(serde_json::json!({"capabilities": [
            {"capability": "network:http", "reason": "x"},
            {"capability": "entities:read:sensor.*", "reason": "y"}
        ]}));
        // User approved only network:http.
        let old = ConsentProfile::from_manifest(&v1, &["network:http".into()]);
        let d = old.diff(&v1);
        assert!(!d.needs_consent());
        let v2 = m(
            serde_json::json!({"capabilities": [{"capability": "entities:read:sensor.*", "reason": "y"}], "network": {"allow": []}}),
        );
        let d = old.diff(&v2);
        assert!(!d.needs_consent(), "{d:?}");
        assert_eq!(d.removed_capabilities, vec!["network:http"]);
        assert!(d.carried_grants.is_empty());
    }
}
