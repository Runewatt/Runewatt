//! Official plugins update by themselves when nothing they may do changes: a newer release
//! signed by one of Runewatt's own keys (this release's bundle, or the catalog publisher) whose
//! consent diff widens nothing keeps the grants it had and replaces the installed copy. A
//! release that asks for more waits on the Plugins page for someone to review it, as before.
use super::{PluginSystem, github, pkg_err};
use runewatt_api::ext::WsError;
use runewatt_pkg::{Approval, CommitOptions, ConsentDiff, LockEntry, Package, PackageLimits, sha256_digest};
use serde_json::json;
use std::sync::atomic::Ordering;

/// The key id in a signer, which reads "name (key id)" (runewatt_pkg::sign).
fn signer_key_id(signer: &str) -> Option<&str> {
    signer.rsplit_once('(').and_then(|(_, id)| id.strip_suffix(')'))
}

/// One plugin brought up to date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updated {
    pub id: String,
    pub from: semver::Version,
    pub to: semver::Version,
}

impl PluginSystem {
    /// Whether official plugins update by themselves after each catalog check (the
    /// `plugin_auto_update` setting).
    pub fn set_auto_update(&self, on: bool) {
        self.auto_update.store(on, Ordering::Relaxed);
    }

    pub(super) fn auto_update_on(&self) -> bool {
        self.auto_update.load(Ordering::Relaxed)
    }

    /// Update every installed official plugin that has a newer release needing no new
    /// permission. Plugins installed from GitHub, revoked ones and anything signed by a key
    /// that isn't Runewatt's own are left alone. Returns what was updated.
    pub async fn update_official(&self) -> Vec<Updated> {
        if self.first_party.is_empty() {
            return vec![];
        }
        #[allow(
            clippy::redundant_closure_for_method_calls,
            reason = "the method path fixes the installer's lifetime; the closure keeps it generic"
        )]
        let read = |i: &runewatt_pkg::Installer<'_>| i.lockfile();
        let installed = match self.with_installer(read) {
            Ok(lock) => lock.plugins.into_values().collect::<Vec<_>>(),
            Err(e) => {
                tracing::warn!("plugin updates: reading installed plugins: {e}");
                return vec![];
            }
        };
        let from_github = github::load(&self.dir);
        let mut out = vec![];
        for entry in installed {
            if entry.revoked.is_some()
                || from_github.contains_key(&entry.id)
                || !self.signed_first_party(&entry.signed_by)
            {
                continue;
            }
            match self.update_one(&entry).await {
                Ok(Some(to)) => {
                    tracing::info!(plugin = %entry.id, from = %entry.version, %to, "updated official plugin");
                    if let Some(log) = &self.opts.activity.0 {
                        log.system(
                            "plugin_updated",
                            json!({"plugin": entry.id, "version": to.to_string(), "previous": entry.version.to_string()}),
                        );
                    }
                    out.push(Updated { id: entry.id.clone(), from: entry.version.clone(), to });
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(plugin = %entry.id, "plugin update skipped: {}", e.message),
            }
        }
        out
    }

    /// The catalogs official plugins update from: the bundle this release shipped with, and
    /// the network catalog when Runewatt's own index key signed it.
    fn official_catalogs(&self) -> Vec<super::Catalog> {
        let bundled = self.opts.bundled_dir.as_deref();
        let official_index = super::official::index_key_id().ok();
        let remote_official = {
            let st = self.remote.lock();
            st.index
                .as_ref()
                .and_then(|v| v.signer.as_deref())
                .and_then(signer_key_id)
                .is_some_and(|id| official_index.as_deref() == Some(id))
        };
        self.catalogs()
            .into_iter()
            .filter(|c| c.github.is_none())
            .filter(|c| match &c.base {
                Some(base) => bundled.is_some_and(|b| b == base),
                None => remote_official,
            })
            .collect()
    }

    fn signed_first_party(&self, signers: &[String]) -> bool {
        signers.iter().any(|s| signer_key_id(s).is_some_and(|id| self.first_party.contains(id)))
    }

    /// The newest Runewatt release, as the network catalog names it, if Runewatt's own index
    /// key signed that catalog. A catalog signed by any other key never picks the server to run.
    pub fn server_release(&self) -> Option<runewatt_pkg::ServerRelease> {
        let official = super::official::index_key_id().ok()?;
        let st = self.remote.lock();
        let v = st.index.as_ref()?;
        (v.signer.as_deref().and_then(signer_key_id) == Some(official.as_str())).then(|| v.index.server.clone())?
    }

    /// The newer release this plugin updates to, installed; None when it's current or the
    /// release needs a review.
    async fn update_one(&self, entry: &LockEntry) -> Result<Option<semver::Version>, WsError> {
        let _g = self.ops.lock().await;
        // Only Runewatt's own catalogs: a newer version listed anywhere else (a local catalog
        // an admin added) would win the lookup, fail the signer check and hold the plugin back
        // at every check.
        let api = super::supported_api(self.manager.policy().experimental_async);
        let Some((c, v, id)) =
            super::resolve_catalogs(self.official_catalogs(), &entry.id, &semver::VersionReq::STAR, &api)
        else {
            return Ok(None);
        };
        if id != entry.id || v.version <= entry.version || c.github.is_some() {
            return Ok(None);
        }
        let bytes = self.fetch(&c, &v.source).await?;
        let pkg = Package::from_bytes(&bytes, &PackageLimits::default()).map_err(pkg_err)?;
        let (prov, listed) = self.provenance_listed(&c, &id, &v, &pkg, &sha256_digest(&bytes)).await?;
        let updated = self
            .with_installer_for(&c, |i| -> runewatt_pkg::Result<Option<LockEntry>> {
                let plan = i.plan(bytes, Some(v.source.clone()), Some((&c.index, &id, &v)))?;
                let official = self.signed_first_party(&plan.verification.trusted_signers);
                if !official || plan.consent_diff.as_ref().is_none_or(ConsentDiff::needs_consent) {
                    return Ok(None);
                }
                i.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }).map(Some)
            })
            .map_err(pkg_err)?;
        let Some(updated) = updated else { return Ok(None) };
        self.save_provenance(&updated, prov.as_ref(), listed);
        self.unload(&updated.id).await;
        if updated.enabled
            && let Err(e) = self.load(&updated.id).await
        {
            tracing::warn!(plugin = %updated.id, "updated but failed to start: {e:#}");
        }
        Ok(Some(updated.version))
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use runewatt_api::activity::{ActivityLog, Filter};
    use runewatt_api::auth::{Principal, TokenKind, User};
    use runewatt_api::scope::ScopeSet;
    use runewatt_pkg::SecretKeyFile;

    const ID: &str = "runewatt.theme_linen";

    fn linen(version: &str, memory_mb: Option<u32>, key: &SecretKeyFile) -> Package {
        let packed =
            Package::pack_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/themes/linen/pkg")).unwrap();
        let mut m = packed.manifest().clone();
        m.version = version.parse().unwrap();
        if let Some(mb) = memory_mb {
            m.limits.memory_mb = mb;
        }
        let mut p = Package::build(m, packed.files().clone()).unwrap();
        p.add_signature(key.sign(&p).unwrap());
        p
    }

    /// A catalog of one package beside its file, as the bundle and local indexes are laid out.
    fn catalog_in(dir: &Path, p: &Package) {
        std::fs::create_dir_all(dir).unwrap();
        let bytes = p.to_bytes().unwrap();
        std::fs::write(dir.join("linen.rwp"), &bytes).unwrap();
        let index = json!({
            "index_version":1, "name":"runewatt", "plugins":[{"id":ID, "name":"Linen", "versions":[{
                "version":p.manifest().version, "api":p.manifest().api,
                "source":{"type":"file", "path":"linen.rwp"},
                "package_sha256":sha256_digest(&bytes), "manifest_digest":p.digest()
            }]}]
        });
        std::fs::write(dir.join("index.json"), index.to_string()).unwrap();
    }

    fn admin() -> Principal {
        Principal {
            user: User {
                id: "u".into(),
                name: "Owner".into(),
                is_owner: true,
                is_admin: true,
                system_generated: false,
                is_active: true,
            },
            token_id: "t".into(),
            token_name: "t".into(),
            kind: TokenKind::User,
            scopes: Arc::new(ScopeSet::parse_all(&["admin"]).unwrap()),
            expires_at: None,
            via: runewatt_api::activity::Via::Rest,
        }
    }

    /// Installs 1.0.0 signed by this release's key, offers `next` in the bundle (and `local`
    /// in a local index), runs one update pass, and returns what's installed after it.
    async fn after_update(next: impl Fn(&SecretKeyFile) -> Package, local: Option<Package>) -> (LockEntry, Vec<Value>) {
        after_update_of(next, local, true).await
    }

    async fn after_update_of(
        next: impl Fn(&SecretKeyFile) -> Package,
        local: Option<Package>,
        enabled: bool,
    ) -> (LockEntry, Vec<Value>) {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        let dir = plugins_dir(&config);
        let bundle = root.path().join("bundle");
        let key = SecretKeyFile::generate();
        let trusted = key.trusted_key("This release", vec![ID.into()]);
        TrustStore::write_key(trust_dir(&dir), &trusted, true).unwrap();
        let trust = TrustStore::load_dir(trust_dir(&dir)).unwrap();
        let installer = Installer::new(&dir, &trust, VerifyPolicy::RequireTrusted, "*".parse().unwrap());
        installer.install_bytes(&linen("1.0.0", None, &key).to_bytes().unwrap(), None, None, &[]).unwrap();
        installer.set_enabled(ID, enabled).unwrap();
        catalog_in(&bundle, &next(&key));
        TrustStore::write_key(bundle.join("trust"), &trusted, true).unwrap();
        let mut indexes = vec![];
        if let Some(p) = local {
            catalog_in(&root.path().join("local"), &p);
            indexes.push(root.path().join("local/index.json"));
        }
        let log = Arc::new(ActivityLog::default());
        let rw = Runewatt::new_in_memory();
        let (system, task) = PluginSystem::start(
            &rw,
            EntityServiceRouter::new(rw.clone()),
            &config,
            PluginOptions {
                bundled_dir: Some(bundle),
                indexes,
                discovery: false,
                auto_update: false,
                activity: AuditLog(Some(log.clone())),
                remote_index: Some(RemoteIndex { name: "test".into(), url: "https://127.0.0.1/unused".into() }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let updated = system.update_official().await;
        let entry = system.entry(ID).unwrap();
        assert_eq!(updated.len(), usize::from(entry.version.to_string() != "1.0.0"));
        system.shutdown().await;
        task.abort();
        (entry, log.list(&admin(), &Filter { audit: true, ..Default::default() }))
    }

    #[tokio::test]
    async fn official_releases_that_ask_for_nothing_new_update_by_themselves() {
        let (entry, log) = after_update(|key| linen("1.1.0", None, key), None).await;
        assert_eq!(entry.version.to_string(), "1.1.0");
        let noted: Vec<_> = log.iter().filter(|e| e["event"] == "plugin_updated").collect();
        assert_eq!(noted.len(), 1, "{log:?}");
        assert_eq!(noted[0]["detail"], json!({"plugin": ID, "version": "1.1.0", "previous": "1.0.0"}));
    }

    /// Someone turned it off: the update doesn't turn it back on.
    #[tokio::test]
    async fn an_update_leaves_a_plugin_that_was_turned_off_off() {
        let (entry, _) = after_update_of(|key| linen("1.1.0", None, key), None, false).await;
        assert_eq!(entry.version.to_string(), "1.1.0");
        assert!(!entry.enabled);
    }

    #[tokio::test]
    async fn releases_that_ask_for_more_or_come_from_anyone_else_wait() {
        let (entry, log) = after_update(|key| linen("1.1.0", Some(512), key), None).await;
        assert_eq!(entry.version.to_string(), "1.0.0", "more memory needs a review");
        assert!(log.iter().all(|e| e["event"] != "plugin_updated"));

        // A newer release in another catalog, signed by a key that isn't Runewatt's own (the
        // admin trusted it for this id, so a manual install would work), stays a manual update.
        let other = SecretKeyFile::generate();
        let (entry, _) = after_update(|key| linen("1.0.0", None, key), Some(linen("2.0.0", None, &other))).await;
        assert_eq!(entry.version.to_string(), "1.0.0");
    }

    /// A higher version in another catalog doesn't hold back the official release.
    #[tokio::test]
    async fn another_catalog_listing_a_higher_version_does_not_stall_updates() {
        let other = SecretKeyFile::generate();
        let (entry, _) = after_update(|key| linen("1.1.0", None, key), Some(linen("9.0.0", None, &other))).await;
        assert_eq!(entry.version.to_string(), "1.1.0");
    }
}
