//! Official plugins update by themselves when nothing they may do changes: a newer release
//! signed by one of Runewatt's own keys (this release's bundle, or the catalog publisher) whose
//! consent diff widens nothing keeps the grants it had and replaces the installed copy. A
//! release that asks for more waits on the Plugins page for someone to review it, as before.
use super::{PluginSystem, github, pkg_err};
use runewatt_api::ext::WsError;
use runewatt_pkg::{Approval, CommitOptions, LockEntry, Package, PackageLimits, sha256_digest};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

/// The key id in a signer, which reads "name (key id)" (runewatt_pkg::sign).
pub(super) fn signer_key_id(signer: &str) -> Option<&str> {
    signer.rsplit_once('(').and_then(|(_, id)| id.strip_suffix(')'))
}

/// One plugin brought up to date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updated {
    pub id: String,
    pub from: semver::Version,
    pub to: semver::Version,
}

/// What a catalog check did with one installed plugin that has a newer release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginOutcome {
    pub id: String,
    pub from: String,
    pub to: String,
    /// `updated`, `review` (waits for someone to look at what it asks for) or `failed`.
    pub outcome: &'static str,
    /// Why it waits or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The last catalog check's plugin outcomes, for the Updates panel.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PluginCheck {
    /// Seconds since 1970.
    pub at: u64,
    pub plugins: Vec<PluginOutcome>,
}

/// How [`PluginSystem::update_one`] left a plugin.
enum Step {
    Current,
    Updated(semver::Version),
    Review(semver::Version, String),
}

impl PluginSystem {
    /// The last check's plugin outcomes (`null` before the first).
    pub fn plugin_check(&self) -> Value {
        self.last_plugin_check.lock().as_ref().map_or(Value::Null, |c| json!(c))
    }

    /// Whether official plugins update by themselves after each catalog check (the
    /// `plugin_auto_update` setting).
    pub fn set_auto_update(&self, on: bool) {
        self.auto_update.store(on, Ordering::Relaxed);
    }

    pub(super) fn auto_update_on(&self) -> bool {
        self.auto_update.load(Ordering::Relaxed)
    }

    /// A catalog check: fetch the network catalog, let plugins vouch again, and update official
    /// plugins when that's on. Once every `catalog_refresh_hours`, and from Check now.
    pub async fn check_catalog(&self) {
        if self.opts.remote_index.is_some()
            && let Err(e) = self.refresh_catalog().await
        {
            tracing::warn!("catalog refresh: {}", e.message);
        }
        self.vouch().await;
        if self.auto_update_on() {
            self.update_official().await;
        }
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
        let mut seen = vec![];
        for entry in installed {
            if entry.revoked.is_some() || from_github.contains_key(&entry.id) {
                continue;
            }
            if !self.signed_first_party(&entry.signed_by) {
                // Not Runewatt's own copy: it waits for a review, and the Updates panel says why.
                if let Some(to) = self.newer_official(&entry) {
                    let signer = entry.signed_by.first().cloned().unwrap_or_else(|| "no key".into());
                    seen.push(outcome(
                        &entry,
                        &to,
                        "review",
                        Some(format!("the installed copy is signed by {signer}, not one of Runewatt's own keys")),
                    ));
                }
                continue;
            }
            match self.update_one(&entry).await {
                Ok(Step::Current) => {}
                Ok(Step::Review(to, why)) => seen.push(outcome(&entry, &to, "review", Some(why))),
                Ok(Step::Updated(to)) => {
                    seen.push(outcome(&entry, &to, "updated", None));
                    tracing::info!(plugin = %entry.id, from = %entry.version, %to, "updated official plugin");
                    if let Some(log) = &self.opts.activity.0 {
                        log.system(
                            "plugin_updated",
                            json!({"plugin": entry.id, "version": to.to_string(), "previous": entry.version.to_string()}),
                        );
                    }
                    out.push(Updated { id: entry.id.clone(), from: entry.version.clone(), to });
                }
                Err(e) => {
                    tracing::warn!(plugin = %entry.id, "plugin update skipped: {}", e.message);
                    let to = self.newer_official(&entry).unwrap_or_else(|| entry.version.clone());
                    seen.push(outcome(&entry, &to, "failed", Some(e.message)));
                }
            }
        }
        *self.last_plugin_check.lock() = Some(PluginCheck { at: super::unix_now(), plugins: seen });
        out
    }

    /// The newest release Runewatt's own catalogs have for this plugin, when it is newer.
    fn newer_official(&self, entry: &LockEntry) -> Option<semver::Version> {
        let api = super::supported_api(self.manager.policy().experimental_async);
        let (_, v, id) = super::resolve_catalogs(self.official_catalogs(), &entry.id, &semver::VersionReq::STAR, &api)?;
        (id == entry.id && v.version > entry.version).then_some(v.version)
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

    /// Install the newer release when it widens nothing; otherwise say why it waits for a review.
    async fn update_one(&self, entry: &LockEntry) -> Result<Step, WsError> {
        let _g = self.ops.lock().await;
        // Only Runewatt's own catalogs: a newer version listed anywhere else (a local catalog
        // an admin added) would win the lookup, fail the signer check and hold the plugin back
        // at every check.
        let api = super::supported_api(self.manager.policy().experimental_async);
        let Some((c, v, id)) =
            super::resolve_catalogs(self.official_catalogs(), &entry.id, &semver::VersionReq::STAR, &api)
        else {
            return Ok(Step::Current);
        };
        if id != entry.id || v.version <= entry.version || c.github.is_some() {
            return Ok(Step::Current);
        }
        let bytes = self.fetch(&c, &v.source).await?;
        let pkg = Package::from_bytes(&bytes, &PackageLimits::default()).map_err(pkg_err)?;
        let (prov, listed) = self.provenance_listed(&c, &id, &v, &pkg, &sha256_digest(&bytes)).await?;
        let updated = self
            .with_installer_for(&c, |i| -> runewatt_pkg::Result<Result<LockEntry, String>> {
                let plan = i.plan(bytes, Some(v.source.clone()), Some((&c.index, &id, &v)))?;
                if !self.signed_first_party(&plan.verification.trusted_signers) {
                    let by = plan.verification.trusted_signers.join(", ");
                    return Ok(Err(format!("the new release is signed by {by}, not one of Runewatt's own keys")));
                }
                match plan.consent_diff.as_ref() {
                    None => return Ok(Err("it can't be compared with the installed copy".into())),
                    Some(d) if d.needs_consent() => {
                        let summary = d.summary();
                        let asks = if summary.is_empty() { "more than before".into() } else { summary.join("; ") };
                        return Ok(Err(format!("it asks for {asks}")));
                    }
                    Some(_) => {}
                }
                i.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }).map(Ok)
            })
            .map_err(pkg_err)?;
        let updated = match updated {
            Ok(u) => u,
            Err(why) => return Ok(Step::Review(v.version.clone(), why)),
        };
        self.save_provenance(&updated, prov.as_ref(), listed);
        self.unload(&updated.id).await;
        if updated.enabled
            && let Err(e) = self.load(&updated.id).await
        {
            tracing::warn!(plugin = %updated.id, "updated but failed to start: {e:#}");
        }
        Ok(Step::Updated(updated.version))
    }
}

fn outcome(entry: &LockEntry, to: &semver::Version, outcome: &'static str, reason: Option<String>) -> PluginOutcome {
    PluginOutcome { id: entry.id.clone(), from: entry.version.to_string(), to: to.to_string(), outcome, reason }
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
        let (_root, system, task, log) = started(next, local, enabled).await;
        let updated = system.update_official().await;
        let entry = system.entry(ID).unwrap();
        assert_eq!(updated.len(), usize::from(entry.version.to_string() != "1.0.0"));
        system.shutdown().await;
        task.abort();
        (entry, log.list(&admin(), &Filter { audit: true, ..Default::default() }))
    }

    /// Installs 1.0.0 signed by this release's key, offers `next` in the bundle (and `local`
    /// in a local index, whose signer is trusted for the plugin), and starts the plugin system.
    async fn started(
        next: impl Fn(&SecretKeyFile) -> Package,
        local: Option<Package>,
        enabled: bool,
    ) -> (tempfile::TempDir, Arc<PluginSystem>, tokio::task::JoinHandle<()>, Arc<ActivityLog>) {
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
        (root, system, task, log)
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

    /// The Updates panel hears what each check did: updated, or waiting and why.
    #[tokio::test]
    async fn each_check_says_what_it_did_with_each_plugin() {
        let (_root, system, task, _) = started(|key| linen("1.1.0", Some(512), key), None, true).await;
        assert_eq!(system.plugin_check(), Value::Null, "nothing checked yet");
        system.update_official().await;
        let check = system.plugin_check();
        assert!(check["at"].as_u64().unwrap() > 0);
        let p = &check["plugins"][0];
        assert_eq!((p["id"].as_str(), p["from"].as_str(), p["to"].as_str()), (Some(ID), Some("1.0.0"), Some("1.1.0")));
        assert_eq!(p["outcome"], "review");
        assert!(p["reason"].as_str().unwrap().starts_with("it asks for "), "{p}");
        system.shutdown().await;
        task.abort();

        let (_root, system, task, _) = started(|key| linen("1.1.0", None, key), None, true).await;
        system.update_official().await;
        assert_eq!(
            system.plugin_check()["plugins"],
            json!([{"id": ID, "from": "1.0.0", "to": "1.1.0", "outcome": "updated"}])
        );
        system.shutdown().await;
        task.abort();
    }

    /// A higher version in another catalog doesn't hold back the official release.
    #[tokio::test]
    async fn another_catalog_listing_a_higher_version_does_not_stall_updates() {
        let other = SecretKeyFile::generate();
        let (entry, _) = after_update(|key| linen("1.1.0", None, key), Some(linen("9.0.0", None, &other))).await;
        assert_eq!(entry.version.to_string(), "1.1.0");
    }

    /// A package that whoever signed the installed copy didn't sign installs over it only once
    /// the user accepts that change, as with a wider request.
    #[tokio::test]
    async fn another_signer_taking_over_an_install_needs_the_user_to_accept_it() {
        let other = SecretKeyFile::generate();
        let (root, system, task, _) =
            started(|key| linen("1.0.0", None, key), Some(linen("1.1.0", None, &other)), true).await;
        let trust = trust_dir(&plugins_dir(&root.path().join("config")));
        TrustStore::write_key(trust, &other.trusted_key("Someone else", vec![ID.into()]), true).unwrap();
        let r = format!("{ID}@1.1.0");
        let plan = system.plan(&r).await.unwrap();
        assert_eq!(plan["needs_consent"], true);
        assert!(plan["diff"]["signer_changed"]["old"][0].as_str().unwrap().starts_with("This release ("));
        assert!(plan["diff"]["signer_changed"]["new"][0].as_str().unwrap().starts_with("Someone else ("));
        assert_eq!(plan["diff"]["max_risk"], "high");
        let err = system.install(&r, &[], false, None).await.unwrap_err();
        assert_eq!(err.code, "needs_consent");
        assert_eq!(system.entry(ID).unwrap().version.to_string(), "1.0.0");
        system.install(&r, &[], true, None).await.unwrap();
        let entry = system.entry(ID).unwrap();
        assert_eq!(entry.version.to_string(), "1.1.0");
        assert!(entry.signed_by[0].starts_with("Someone else ("));
        system.shutdown().await;
        task.abort();
    }

    #[test]
    fn who_may_take_over_a_signed_install() {
        let signer = |name: &str, key: &str| vec![format!("{name} ({key})")];
        let ours: BTreeSet<String> = ["release2".to_string(), "publisher".to_string()].into();
        let change = |old: &[String], new: &[String], github: bool| signer_change(&ours, old, new, github).is_some();
        let alice = signer("Alice", "a1");
        // The same key, whatever it's called now.
        assert!(!change(&alice, &signer("Alice's new name", "a1"), false));
        // Nobody signed the installed copy: nothing to take over.
        assert!(!change(&[], &[], true));
        // Unsigned, another publisher, or a GitHub build.
        assert!(change(&alice, &[], false));
        assert!(change(&alice, &signer("Bob", "b1"), false));
        assert!(change(&signer("This release", "release1"), &[], true));
        // Runewatt's own keys vouch for an official plugin from a catalog, whichever key
        // signed the installed copy; a GitHub build is never official.
        assert!(!change(&signer("Release", "release1"), &signer("Publisher", "publisher"), false));
        assert!(change(&signer("Release", "release1"), &signer("Publisher", "publisher"), true));
    }
}
