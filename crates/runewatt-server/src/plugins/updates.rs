//! The update each installed plugin can take from Runewatt's own catalogs, for its card on the
//! Plugins page (`update` on `runewatt/plugins/list` entries) and the count on the navigation
//! (`updates` in `runewatt/plugins/attention`). What a release asks for is worked out once, by
//! the catalog check ([`super::auto_update`]); this only reads what that check found.
use super::PluginSystem;
use runewatt_pkg::LockEntry;
use serde::Serialize;
use serde_json::{Value, json};

/// Why a newer release didn't install by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Held {
    /// It asks for more than was approved: the owner looks at what changed and approves it.
    Review,
    /// The installed copy or the new release isn't signed by one of Runewatt's own keys, so
    /// it never installs by itself.
    NotOfficial,
    /// It asks for nothing new, but automatic plugin updates are off.
    AutoUpdateOff,
    /// The last try failed (`reason` says why).
    Failed,
    /// Listed since the last check; the next one installs it.
    Pending,
    /// It needs a plugin API or manifest format this build doesn't have: it installs once
    /// Runewatt itself is updated.
    NewerRunewatt,
}

impl Held {
    /// The owner has to approve it: counted on the navigation.
    pub fn needs_ok(self) -> bool {
        matches!(self, Self::Review | Self::NotOfficial)
    }
}

impl PluginSystem {
    /// `{ref, version, held, needs_ok, reason?, changes?}` for a plugin with a newer release in
    /// Runewatt's own catalogs, else `None`. Plugins installed from GitHub have their own
    /// (`github_updates`), and revoked ones don't update.
    pub(super) fn update_json(&self, entry: &LockEntry, from_github: bool) -> Option<Value> {
        if from_github || entry.revoked.is_some() {
            return None;
        }
        let checked = self.last_plugin_check.lock().as_ref().and_then(|c| {
            c.plugins.iter().find(|o| o.id == entry.id && newer(&o.to, &entry.version) && o.held.is_some()).cloned()
        });
        let (version, held, reason, changes) = match checked {
            Some(o) => (o.to, o.held?, o.reason, o.changes),
            None => {
                let to = self.newer_official(entry)?;
                let held = if !self.signed_first_party(&entry.signed_by) {
                    Held::NotOfficial
                } else if self.auto_update_on() {
                    Held::Pending
                } else {
                    Held::AutoUpdateOff
                };
                (to.to_string(), held, None, None)
            }
        };
        let mut v = json!({
            "ref": format!("{}@{version}", entry.id),
            "version": version,
            "held": held,
            "needs_ok": held.needs_ok(),
        });
        if let Some(r) = reason {
            v["reason"] = json!(r);
        }
        if let Some(c) = changes {
            v["changes"] = c;
        }
        Some(v)
    }

    /// The releases the last check held for the owner's OK, as `[{id, version}]`.
    pub(super) fn updates_to_review(&self) -> Value {
        let check = self.last_plugin_check.lock();
        let held = check.iter().flat_map(|c| &c.plugins).filter(|o| o.held.is_some_and(Held::needs_ok));
        Value::Array(held.map(|o| json!({"id": o.id, "version": o.to})).collect())
    }

    /// An install or removal settled what the last check said about this plugin: it no longer
    /// waits for anyone, on the Plugins page or in the Updates panel.
    pub(super) fn update_settled(&self, id: &str) {
        if let Some(c) = self.last_plugin_check.lock().as_mut() {
            c.plugins.retain(|o| o.id != id || o.held.is_none());
        }
    }
}

fn newer(to: &str, installed: &semver::Version) -> bool {
    to.parse::<semver::Version>().is_ok_and(|v| v > *installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_releases_that_need_the_owner_count() {
        assert!(Held::Review.needs_ok() && Held::NotOfficial.needs_ok());
        assert!(!Held::AutoUpdateOff.needs_ok() && !Held::Failed.needs_ok() && !Held::Pending.needs_ok());
        assert!(!Held::NewerRunewatt.needs_ok());
        assert_eq!(serde_json::to_value(Held::NewerRunewatt).unwrap(), "newer_runewatt");
        assert_eq!(serde_json::to_value(Held::AutoUpdateOff).unwrap(), "auto_update_off");
        assert_eq!(serde_json::to_value(Held::NotOfficial).unwrap(), "not_official");
    }

    #[test]
    fn only_a_higher_version_is_an_update() {
        let installed = "1.0.0".parse().unwrap();
        assert!(newer("1.1.0", &installed));
        assert!(!newer("1.0.0", &installed));
        assert!(!newer("0.9.0", &installed));
        assert!(!newer("not a version", &installed));
    }
}
