//! Local plugin installation: content-addressed store + lockfile.
//!
//! Layout under the plugins directory:
//!
//! ```text
//! store/<sha256-hex>.rwp     immutable packages, named by their .rwp digest
//! runewatt-plugins.lock        JSON: what is installed, from where, and which
//!                            capabilities the user approved
//! ```
//!
//! Updates never silently widen permissions. The lockfile records a
//! [`ConsentProfile`] (capabilities, network allowlist, plain-HTTP, domains,
//! entity domains, limits); [`Installer::plan`] diffs a candidate package
//! against it and [`Installer::commit`] refuses to apply a widening change
//! without explicit approval ([`Error::NeedsConsent`] carries the diff for the
//! UI). Downgrades need `allow_downgrade`; revoked releases are refused.

use crate::consent::{ConsentDiff, ConsentProfile};
use crate::error::{Error, Result};
use crate::index::{Index, IndexVersion, Source};
use crate::manifest::Manifest;
use crate::package::{Package, PackageLimits};
use crate::sign::{Verification, Verifier, VerifyPolicy, verify_with_policy};
use crate::util::sha256_digest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const LOCKFILE: &str = "runewatt-plugins.lock";
/// Revocations remembered from verified indexes (see [`Installer::known_revocations`]).
pub const REVOCATIONS_FILE: &str = "revocations.json";

/// Fetches package bytes for a source. Network fetchers live in the server; this
/// crate ships a local one.
pub trait Fetcher {
    fn fetch(&self, source: &Source) -> Result<Vec<u8>>;
}

/// Resolves `file` sources relative to a base directory. `oci` and `https`
/// return `Unsupported` (the server provides networked fetchers).
pub struct LocalFetcher {
    pub base: PathBuf,
}

impl Fetcher for LocalFetcher {
    fn fetch(&self, source: &Source) -> Result<Vec<u8>> {
        match source {
            Source::File { path } => Ok(std::fs::read(self.base.join(path))?),
            // TODO(v0.2): OCI pull (ghcr.io) via oci-client: resolve manifest by
            // digest, select the `application/vnd.runewatt.package.v1+zip` layer.
            Source::Oci { reference } => Err(Error::Unsupported(format!(
                "OCI pull not built into rwp yet; `oras pull {reference}` then install the .rwp file"
            ))),
            Source::Https { url } => Err(Error::Unsupported(format!("https fetch not built into rwp: {url}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LockEntry {
    pub id: String,
    /// Original private-storage namespace after an official ID rename. Package IDs and
    /// signatures stay authentic; only existing settings/storage keep their original path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_id: Option<String>,
    pub version: semver::Version,
    pub api: semver::Version,
    pub manifest_digest: String,
    pub package_sha256: String,
    #[serde(default)]
    pub source: Option<Source>,
    /// Capabilities the user approved (subset of those requested).
    pub approved_capabilities: Vec<String>,
    #[serde(default)]
    pub signed_by: Vec<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// What the user consented to (absent in lockfiles written by v0.1; it is
    /// reconstructed from the installed manifest on first use).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent: Option<ConsentProfile>,
    /// Set when an index revoked this exact release. A revoked plugin can't be
    /// re-enabled; only installing a different release clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked: Option<String>,
    /// The service domains this plugin holds ([`crate::domains`]): what it declared when
    /// installed, which no other plugin held. `None` in lockfiles from before this was
    /// recorded, until [`Installer::record_domains`] settles them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domains: Option<Vec<String>>,
}

fn yes() -> bool {
    true
}

impl LockEntry {
    pub fn state_id(&self) -> Result<&str> {
        match self.state_id.as_deref() {
            None => Ok(&self.id),
            Some(old) if crate::official_ids::legacy(&self.id) == Some(old) => Ok(old),
            Some(_) => Err(Error::Package(format!("invalid storage namespace for {}", self.id))),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lockfile {
    pub lock_version: u32,
    pub plugins: BTreeMap<String, LockEntry>,
}

pub struct Installer<'a> {
    pub dir: PathBuf,
    pub verifier: &'a dyn Verifier,
    pub policy: VerifyPolicy,
    /// e.g. `~0.1` — the plugin API versions the host can run.
    pub supported_api: semver::VersionReq,
}

/// Write a file and sync it to disk before returning.
fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Save `name` in `dir` so a crash or power loss at any moment leaves either the new file or
/// the old one: the new one is written and synced under a temporary name, the old one is moved
/// to `<name>.bak`, and the new one renamed into place.
fn write_kept(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(name);
    let tmp = dir.join(format!("{name}.tmp"));
    write_synced(&tmp, bytes)?;
    match std::fs::rename(&path, dir.join(format!("{name}.bak"))) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    std::fs::rename(&tmp, &path)?;
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}

/// Read what [`write_kept`] saved: the file, or the copy kept by the save before when the file
/// is missing (a save cut short between its renames) or damaged. `None` if neither exists; an
/// error if neither can be read.
fn read_kept<T: serde::de::DeserializeOwned>(dir: &Path, name: &str) -> Result<Option<T>> {
    let read = |p: &Path| -> Result<Option<T>> {
        match std::fs::read(p) {
            Ok(b) => Ok(Some(serde_json::from_slice(&b)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    };
    let bak = dir.join(format!("{name}.bak"));
    match read(&dir.join(name)) {
        Ok(Some(v)) => Ok(Some(v)),
        Ok(None) => read(&bak),
        Err(e @ Error::Io(_)) => Err(e),
        Err(e) => match read(&bak) {
            Ok(Some(v)) => {
                tracing::error!("{name} is damaged ({e}); using the copy kept by the save before");
                Ok(Some(v))
            }
            _ => Err(e),
        },
    }
}

impl<'a> Installer<'a> {
    fn existing(&self, id: &str) -> Result<Option<LockEntry>> {
        let lock = self.lockfile()?;
        let canonical = crate::official_ids::canonical(id);
        if canonical != id && lock.plugins.contains_key(canonical) {
            return Err(Error::Index(format!("{id} has moved to {canonical}; install that package instead")));
        }
        let old = crate::official_ids::legacy(id).and_then(|old| lock.plugins.get(old));
        if old.is_some() && lock.plugins.contains_key(id) {
            return Err(Error::Index(format!("both identities of {id} are installed; resolve the duplicate first")));
        }
        Ok(lock.plugins.get(id).or(old).cloned())
    }
    pub fn new(
        dir: impl Into<PathBuf>,
        verifier: &'a dyn Verifier,
        policy: VerifyPolicy,
        supported_api: semver::VersionReq,
    ) -> Self {
        Installer { dir: dir.into(), verifier, policy, supported_api }
    }

    /// The installed plugins. A damaged file (cut short by a crash or power loss) falls back to
    /// the copy kept by the save before; an error if neither can be read, so nothing is ever
    /// saved over it.
    pub fn lockfile(&self) -> Result<Lockfile> {
        Ok(read_kept(&self.dir, LOCKFILE)?.unwrap_or(Lockfile { lock_version: 1, plugins: BTreeMap::new() }))
    }

    fn save_lockfile(&self, lock: &Lockfile) -> Result<()> {
        write_kept(&self.dir, LOCKFILE, &serde_json::to_vec_pretty(lock)?)
    }

    /// Revocations seen in any verified index, kept across restarts and checked on every
    /// install path (gate L-5: a sideload or a local-catalog install of a revoked release
    /// used to clear `revoked` until the next catalog refresh).
    pub fn known_revocations(&self) -> Vec<crate::index::Revocation> {
        match read_kept(&self.dir, REVOCATIONS_FILE) {
            Ok(r) => r.unwrap_or_default(),
            Err(e) => {
                // The next verified catalog brings them back.
                tracing::error!("the known plugin revocations can't be read: {e}");
                Vec::new()
            }
        }
    }

    fn remember_revocations(&self, index: &Index) -> Result<()> {
        let mut known = self.known_revocations();
        let before = known.len();
        for r in &index.revoked {
            if !known.contains(r) {
                known.push(r.clone());
            }
        }
        if known.len() != before {
            write_kept(&self.dir, REVOCATIONS_FILE, &serde_json::to_vec_pretty(&known)?)?;
        }
        Ok(())
    }

    fn store_path(&self, package_sha256: &str) -> PathBuf {
        self.dir.join("store").join(format!("{}.rwp", package_sha256.trim_start_matches("sha256:")))
    }

    /// Load an installed package (re-validated from disk every time).
    pub fn load(&self, id: &str) -> Result<(LockEntry, Package)> {
        let lock = self.lockfile()?;
        let e = lock.plugins.get(id).cloned().ok_or_else(|| Error::NotFound(id.into()))?;
        let bytes = std::fs::read(self.store_path(&e.package_sha256))?;
        let actual = sha256_digest(&bytes);
        if actual != e.package_sha256 {
            return Err(Error::Digest { what: format!("stored {id}"), expected: e.package_sha256, actual });
        }
        let pkg = Package::from_bytes(&bytes, &PackageLimits::default())?;
        if e.id != id || pkg.manifest().id != id {
            return Err(Error::Package(format!("stored package identity does not match {id}")));
        }
        e.state_id()?;
        Ok((e, pkg))
    }

    /// Validate, verify, and check a package without installing it.
    pub fn check(&self, bytes: &[u8], expected: Option<&IndexVersion>) -> Result<(Package, Verification)> {
        let package_sha256 = sha256_digest(bytes);
        if let Some(exp) = expected
            && exp.package_sha256 != package_sha256
        {
            return Err(Error::Digest {
                what: "package".into(),
                expected: exp.package_sha256.clone(),
                actual: package_sha256,
            });
        }
        let pkg = Package::from_bytes(bytes, &PackageLimits::default())?;
        if let Some(exp) = expected
            && exp.manifest_digest != pkg.digest()
        {
            return Err(Error::Digest {
                what: "manifest".into(),
                expected: exp.manifest_digest.clone(),
                actual: pkg.digest().into(),
            });
        }
        if let Some(exp) = expected
            && (exp.version != pkg.manifest().version || exp.api != pkg.manifest().api)
        {
            return Err(Error::Index(format!(
                "index entry says version {} (api {}), package is {}",
                exp.version,
                exp.api,
                pkg.manifest().package_ref()
            )));
        }
        if !self.supported_api.matches(&pkg.manifest().api) {
            return Err(Error::IncompatibleApi {
                api: pkg.manifest().api.to_string(),
                supported: self.supported_api.to_string(),
            });
        }
        let v = verify_with_policy(self.verifier, &pkg, self.policy)?;
        Ok((pkg, v))
    }

    /// Install package bytes. `approved` must be a subset of the requested
    /// capabilities (unrequested approvals are dropped).
    pub fn install_bytes(
        &self,
        bytes: &[u8],
        source: Option<Source>,
        expected: Option<&IndexVersion>,
        approved: &[String],
    ) -> Result<LockEntry> {
        let (pkg, ver) = self.check(bytes, expected)?;
        let m = pkg.manifest();
        let previous = self.existing(&m.id)?;
        let (domains, refused) = crate::domains::sort(&self.lockfile()?, m, ver.is_trusted());
        if !refused.is_empty() {
            return Err(Error::DomainsTaken { id: m.id.clone(), refused });
        }
        let renamed = previous.as_ref().filter(|e| e.id != m.id);
        for c in &m.capabilities {
            if !c.optional && !approved.contains(&c.capability) {
                return Err(Error::Package(format!("required permission {} was not approved", c.capability)));
            }
        }
        let requested: Vec<String> = m.capabilities.iter().map(|c| c.capability.clone()).collect();
        let approved_capabilities: Vec<String> = approved.iter().filter(|a| requested.contains(a)).cloned().collect();
        let package_sha256 = sha256_digest(bytes);
        let path = self.store_path(&package_sha256);
        std::fs::create_dir_all(path.parent().unwrap())?;
        if !path.exists() {
            let tmp = path.with_extension("tmp");
            write_synced(&tmp, bytes)?;
            std::fs::rename(tmp, &path)?;
        }
        let consent = Some(ConsentProfile::from_manifest(m, &approved_capabilities));
        let entry = LockEntry {
            id: m.id.clone(),
            state_id: renamed.map(|e| e.id.clone()).or_else(|| previous.as_ref().and_then(|e| e.state_id.clone())),
            version: m.version.clone(),
            api: m.api.clone(),
            manifest_digest: pkg.digest().into(),
            package_sha256,
            source,
            approved_capabilities,
            signed_by: ver.trusted_signers,
            // An upgrade leaves a plugin someone turned off turned off. One the catalog turned
            // off (revoked) comes back on with the release that replaces it.
            enabled: previous.as_ref().is_none_or(|e| e.enabled || e.revoked.is_some()),
            consent,
            revoked: None,
            domains: Some(domains),
        };
        let mut lock = self.lockfile()?;
        if let Some(old) = renamed {
            lock.plugins.remove(&old.id);
        }
        lock.plugins.insert(entry.id.clone(), entry.clone());
        self.save_lockfile(&lock)?;
        self.gc()?;
        Ok(entry)
    }

    pub fn install_from_index(
        &self,
        index: &Index,
        fetcher: &dyn Fetcher,
        id: &str,
        req: &semver::VersionReq,
        approved: &[String],
    ) -> Result<LockEntry> {
        let (_, v) = index.resolve(id, req, &self.supported_api)?;
        let bytes = fetcher.fetch(&v.source)?;
        let plan = self.plan(bytes, Some(v.source.clone()), Some((index, id, v)))?;
        self.commit(plan, CommitOptions { approval: Approval::Grants(approved.to_vec()), allow_downgrade: false })
    }

    /// Update to the newest compatible version, keeping existing grants.
    /// Fails with [`Error::NeedsConsent`] (with a full [`ConsentDiff`]) if the new
    /// version widens anything the user approved: capabilities, network hosts,
    /// plain HTTP, domains, entity domains or limits. The check runs against the
    /// real manifest, not the index's claim.
    pub fn update(&self, index: &Index, fetcher: &dyn Fetcher, id: &str) -> Result<Option<LockEntry>> {
        let lock = self.lockfile()?;
        let cur = lock.plugins.get(id).ok_or_else(|| Error::NotFound(id.into()))?;
        let (_, v) = index.resolve(id, &semver::VersionReq::STAR, &self.supported_api)?;
        if v.version <= cur.version {
            return Ok(None);
        }
        // Cheap pre-check on the index's claim before downloading.
        let claimed: Vec<String> =
            v.capabilities.iter().filter(|c| !cur.approved_capabilities.contains(c)).cloned().collect();
        let prior_requested = self.consent_of(cur)?.requested_capabilities;
        if claimed.iter().any(|c| !prior_requested.contains(c)) {
            let new: Vec<String> = claimed.into_iter().filter(|c| !prior_requested.contains(c)).collect();
            return Err(Error::NeedsApproval { id: id.into(), new });
        }
        let bytes = fetcher.fetch(&v.source)?;
        let plan = self.plan(bytes, Some(v.source.clone()), Some((index, id, v)))?;
        self.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }).map(Some)
    }

    /// The consent profile for an installed entry (reconstructed from its
    /// manifest for v0.1 lockfiles). Profiles saved before grant defaults were
    /// recorded get them from the installed manifest.
    pub fn consent_of(&self, entry: &LockEntry) -> Result<ConsentProfile> {
        if let Some(c) = &entry.consent {
            let mut c = c.clone();
            if c.grant_defaults.is_none()
                && let Ok((_, pkg)) = self.load(&entry.id)
            {
                c.grant_defaults =
                    ConsentProfile::from_manifest(pkg.manifest(), &entry.approved_capabilities).grant_defaults;
            }
            return Ok(c);
        }
        let (_, pkg) = self.load(&entry.id)?;
        Ok(ConsentProfile::from_manifest(pkg.manifest(), &entry.approved_capabilities))
    }

    /// Validate and verify a candidate package and work out what installing it
    /// would change. Nothing is written. When `from_index` is given, the package
    /// must be exactly the entry's id, version, digests, and not revoked.
    pub fn plan(
        &self,
        bytes: Vec<u8>,
        source: Option<Source>,
        from_index: Option<(&Index, &str, &IndexVersion)>,
    ) -> Result<InstallPlan> {
        let (pkg, verification) = self.check(&bytes, from_index.map(|(_, _, v)| v))?;
        let m = pkg.manifest().clone();
        if let Some((index, id, _)) = from_index {
            if m.id != id {
                return Err(Error::Index(format!("index entry {id} points to a package with id {}", m.id)));
            }
            if let Some(r) = index.revocation(&m.id, &m.version, pkg.digest()) {
                return Err(Error::Revoked {
                    id: m.id.clone(),
                    version: m.version.to_string(),
                    reason: r.reason.clone(),
                });
            }
        }
        if let Some(r) = self.known_revocations().iter().find(|r| r.matches(&m.id, &m.version, pkg.digest())) {
            return Err(Error::Revoked { id: m.id.clone(), version: m.version.to_string(), reason: r.reason.clone() });
        }
        let existing = self.existing(&m.id)?;
        // A domain another plugin holds can't be shared: say why before anyone approves.
        let (_, refused) = crate::domains::sort(&self.lockfile()?, &m, verification.is_trusted());
        if !refused.is_empty() {
            return Err(Error::DomainsTaken { id: m.id.clone(), refused });
        }
        let (kind, consent_diff) = match &existing {
            None => (PlanKind::Fresh, None),
            Some(e) => {
                let kind = match m.version.cmp(&e.version) {
                    std::cmp::Ordering::Greater => PlanKind::Upgrade { from: e.version.clone() },
                    std::cmp::Ordering::Less => PlanKind::Downgrade { from: e.version.clone() },
                    std::cmp::Ordering::Equal if e.manifest_digest == pkg.digest() => PlanKind::Reinstall,
                    std::cmp::Ordering::Equal => PlanKind::Replace,
                };
                (kind, Some(self.consent_of(e)?.diff(&m)))
            }
        };
        Ok(InstallPlan {
            package_sha256: sha256_digest(&bytes),
            manifest_digest: pkg.digest().to_string(),
            manifest: m,
            verification,
            kind,
            existing,
            consent_diff,
            source,
            bytes,
        })
    }

    /// Apply a plan. With [`Approval::KeepExisting`] the previous grants carry
    /// over and any widening is refused with [`Error::NeedsConsent`]; with
    /// [`Approval::Grants`] the caller has shown the user the full request (or
    /// the diff) and passes the complete set of approved capabilities.
    pub fn commit(&self, plan: InstallPlan, opts: CommitOptions) -> Result<LockEntry> {
        let id = plan.manifest.id.clone();
        if let PlanKind::Downgrade { from } = &plan.kind
            && !opts.allow_downgrade
        {
            return Err(Error::Downgrade { id, from: from.to_string(), to: plan.manifest.version.to_string() });
        }
        // Re-read the lockfile: refuse if it changed under us since planning.
        let now = self.existing(&id)?;
        if now != plan.existing {
            return Err(Error::Index(format!("{id} changed while planning; plan again")));
        }
        let approved: Vec<String> = match opts.approval {
            Approval::Grants(g) => g,
            Approval::KeepExisting => {
                let diff = match (&plan.existing, &plan.consent_diff) {
                    (Some(_), Some(d)) => d.clone(),
                    _ => return Err(Error::NeedsConsent { id, diff: Box::new(ConsentDiff::fresh(&plan.manifest)) }),
                };
                if diff.needs_consent() {
                    return Err(Error::NeedsConsent { id, diff: Box::new(diff) });
                }
                diff.carried_grants.clone()
            }
        };
        self.install_bytes(&plan.bytes, plan.source.clone(), None, &approved)
    }

    /// Disable installed releases that `index` revokes. Returns `(id, reason)`
    /// for each newly revoked entry.
    pub fn apply_revocations(&self, index: &Index) -> Result<Vec<(String, String)>> {
        self.remember_revocations(index)?;
        let mut lock = self.lockfile()?;
        let mut hits = Vec::new();
        for e in lock.plugins.values_mut() {
            if let Some(r) = index.revocation(&e.id, &e.version, &e.manifest_digest)
                && e.revoked.is_none()
            {
                e.enabled = false;
                e.revoked = Some(format!("revoked by index {}: {}", index.name, r.reason));
                hits.push((e.id.clone(), r.reason.clone()));
            }
        }
        if !hits.is_empty() {
            self.save_lockfile(&lock)?;
        }
        Ok(hits)
    }

    /// Settle which domains the entries from before they were recorded hold
    /// ([`crate::domains::record_legacy`]) and save that. `trusted(entry)`: whether its package
    /// is signed by a key trusted for it.
    pub fn record_domains(&self, trusted: impl Fn(&LockEntry) -> bool) -> Result<()> {
        let mut lock = self.lockfile()?;
        if crate::domains::record_legacy(&mut lock, trusted) {
            self.save_lockfile(&lock)?;
        }
        Ok(())
    }

    /// The domains an installed plugin may use now, and why it may not use the others its
    /// manifest declares. `trusted`: its package is signed by a key trusted for it.
    pub fn usable_domains(
        &self,
        entry: &LockEntry,
        m: &Manifest,
        trusted: bool,
    ) -> Result<(Vec<String>, Vec<crate::domains::DomainRefusal>)> {
        Ok(crate::domains::sort_installed(&self.lockfile()?, entry, m, trusted))
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let mut lock = self.lockfile()?;
        let e = lock.plugins.get_mut(id).ok_or_else(|| Error::NotFound(id.into()))?;
        if enabled && let Some(reason) = &e.revoked {
            return Err(Error::Revoked { id: id.into(), version: e.version.to_string(), reason: reason.clone() });
        }
        e.enabled = enabled;
        self.save_lockfile(&lock)
    }

    /// Change which requested capabilities are approved. Approvals for
    /// capabilities the installed manifest doesn't request are dropped.
    pub fn set_approved(&self, id: &str, approved: &[String]) -> Result<LockEntry> {
        let (_, pkg) = self.load(id)?;
        for c in &pkg.manifest().capabilities {
            if !c.optional && !approved.contains(&c.capability) {
                return Err(Error::Package(format!(
                    "required permission {} cannot be removed; disable the plugin instead",
                    c.capability
                )));
            }
        }
        let requested: Vec<String> = pkg.manifest().capabilities.iter().map(|c| c.capability.clone()).collect();
        let mut lock = self.lockfile()?;
        let e = lock.plugins.get_mut(id).ok_or_else(|| Error::NotFound(id.into()))?;
        e.approved_capabilities = approved.iter().filter(|a| requested.contains(a)).cloned().collect();
        e.consent = Some(ConsentProfile::from_manifest(pkg.manifest(), &e.approved_capabilities));
        let out = e.clone();
        self.save_lockfile(&lock)?;
        Ok(out)
    }

    pub fn uninstall(&self, id: &str) -> Result<LockEntry> {
        let mut lock = self.lockfile()?;
        let e = lock.plugins.remove(id).ok_or_else(|| Error::NotFound(id.into()))?;
        self.save_lockfile(&lock)?;
        self.gc()?;
        Ok(e)
    }

    /// Remove store files no longer referenced by the lockfile.
    pub fn gc(&self) -> Result<()> {
        let lock = self.lockfile()?;
        let mut keep: Vec<PathBuf> = lock.plugins.values().map(|e| self.store_path(&e.package_sha256)).collect();
        // The lockfile fallback must retain its packages as well. In particular, a rename
        // interrupted after publishing the new lock must still be recoverable from .bak.
        if let Ok(bytes) = std::fs::read(self.dir.join(format!("{LOCKFILE}.bak")))
            && let Ok(previous) = serde_json::from_slice::<Lockfile>(&bytes)
        {
            keep.extend(previous.plugins.values().map(|e| self.store_path(&e.package_sha256)));
        }
        let store = self.dir.join("store");
        if store.exists() {
            for e in std::fs::read_dir(&store)? {
                let p = e?.path();
                if !keep.contains(&p) {
                    std::fs::remove_file(p)?;
                }
            }
        }
        Ok(())
    }
}

/// What a plan would do relative to the current install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanKind {
    Fresh,
    Upgrade {
        #[cfg_attr(feature = "ts", ts(type = "string"))]
        from: semver::Version,
    },
    Downgrade {
        #[cfg_attr(feature = "ts", ts(type = "string"))]
        from: semver::Version,
    },
    /// Same version and identical package.
    Reinstall,
    /// Same version number, different package (republished): treat with care.
    Replace,
}

/// The result of [`Installer::plan`]: a verified package plus what installing
/// it would change. Serialize the interesting parts for a consent UI.
#[derive(Debug, Clone)]
pub struct InstallPlan {
    pub manifest: Manifest,
    pub manifest_digest: String,
    pub package_sha256: String,
    pub verification: Verification,
    pub kind: PlanKind,
    pub existing: Option<LockEntry>,
    /// `None` for fresh installs (show the full manifest request instead).
    pub consent_diff: Option<ConsentDiff>,
    pub source: Option<Source>,
    /// The exact verified bytes that `commit` will store (no re-fetch, no TOCTOU).
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Approval {
    /// Keep previous grants; refuse if anything widened.
    KeepExisting,
    /// The complete set of capabilities the user approved for this package.
    Grants(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitOptions {
    pub approval: Approval,
    pub allow_downgrade: bool,
}

/// Convenience: path helper for callers that only need the directory layout.
pub fn store_dir(plugins_dir: &Path) -> PathBuf {
    plugins_dir.join("store")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{IndexPlugin, Revocation};
    use crate::manifest::Manifest;
    use crate::package::tests::fake_component;
    use crate::sign::{SecretKeyFile, TrustStore};

    fn pkg_with(id: &str, version: &str, extra: serde_json::Value, key: &SecretKeyFile) -> Vec<u8> {
        let mut j = serde_json::json!({
            "manifest_version": 1, "id": id, "name": "Demo",
            "version": version, "api": "0.1.0", "domains": ["demo"],
        });
        for (k, v) in extra.as_object().unwrap() {
            j[k] = v.clone();
        }
        let m: Manifest = serde_json::from_value(j).unwrap();
        let mut files = BTreeMap::new();
        files.insert("plugin.wasm".to_string(), fake_component());
        let mut p = Package::build(m, files).unwrap();
        p.add_signature(key.sign(&p).unwrap());
        p.to_bytes().unwrap()
    }

    fn pkg(version: &str, caps: &[&str], key: &SecretKeyFile) -> Vec<u8> {
        let caps: Vec<_> = caps.iter().map(|c| serde_json::json!({"capability": c, "reason": "test"})).collect();
        pkg_with("io.github.alice.demo", version, serde_json::json!({"capabilities": caps}), key)
    }

    fn version_entry(bytes: &[u8], path: &str, caps: &[&str], v: &str) -> IndexVersion {
        let p = Package::from_bytes(bytes, &Default::default()).unwrap();
        IndexVersion {
            version: v.parse().unwrap(),
            api: "0.1.0".parse().unwrap(),
            format: p.required_format(),
            source: Source::File { path: path.into() },
            package_sha256: sha256_digest(bytes),
            manifest_digest: p.digest().into(),
            capabilities: caps.iter().map(ToString::to_string).collect(),
            yanked: false,
            attestation: None,
            discovery: None,
        }
    }

    fn index_with(id: &str, versions: Vec<IndexVersion>) -> Index {
        Index {
            index_version: 1,
            name: "t".into(),
            generated_at: None,
            expires_at: None,
            revoked: vec![],
            server: None,
            plugins: vec![IndexPlugin {
                id: id.into(),
                name: "Demo".into(),
                description: String::new(),
                repository: None,
                keywords: vec![],
                provenance: None,
                versions,
                ..Default::default()
            }],
        }
    }

    struct Env {
        tmp: tempfile::TempDir,
        key: SecretKeyFile,
        ts: TrustStore,
    }

    fn env() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let key = SecretKeyFile::generate();
        let mut ts = TrustStore::default();
        ts.add(key.trusted_key("alice", vec!["io.github.alice.*".into()]));
        Env { tmp, key, ts }
    }

    #[test]
    fn official_rename_preserves_grants_disabled_state_and_storage_namespace() {
        let mut env = env();
        env.ts.add(env.key.trusted_key("official", vec!["runewatt.hue".into(), "dev.runewatt.examples.hue".into()]));
        let i = env.installer();
        let caps = serde_json::json!({"capabilities": [
            {"capability":"entities:read:light.*", "reason":"read", "optional":true},
            {"capability":"services:call:light.turn_on", "reason":"control", "optional":true}
        ]});
        let old = pkg_with("dev.runewatt.examples.hue", "1.0.0", caps.clone(), &env.key);
        i.install_bytes(&old, None, None, &["entities:read:light.*".into()]).unwrap();
        i.set_enabled("dev.runewatt.examples.hue", false).unwrap();
        let bytes = pkg_with("runewatt.hue", "1.0.0", caps.clone(), &env.key);
        let plan = i.plan(bytes, None, None).unwrap();
        assert_eq!(plan.kind, PlanKind::Replace);
        assert!(!plan.consent_diff.as_ref().unwrap().needs_consent());
        let entry = i.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }).unwrap();
        assert!(!entry.enabled);
        assert_eq!(entry.approved_capabilities, ["entities:read:light.*"]);
        assert_eq!(entry.state_id().unwrap(), "dev.runewatt.examples.hue");
        assert_eq!(i.lockfile().unwrap().plugins.len(), 1);
        assert_eq!(i.load("runewatt.hue").unwrap().1.manifest().id, "runewatt.hue");
        assert!(i.plan(old, None, None).is_err());
        let next = pkg_with("runewatt.hue", "1.1.0", caps, &env.key);
        let plan = i.plan(next, None, None).unwrap();
        let entry = i.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }).unwrap();
        assert_eq!(entry.state_id().unwrap(), "dev.runewatt.examples.hue");
        let mut bad = entry;
        bad.state_id = Some("../../another-plugin".into());
        assert!(bad.state_id().is_err());
    }

    /// A domain belongs to the first plugin installed with it: another declaring it is
    /// refused, saying who holds it, until that one is uninstalled. Official domains are
    /// refused to everyone else from the start.
    #[test]
    fn a_domain_another_plugin_holds_is_refused_at_install() {
        let mut env = env();
        env.ts.add(env.key.trusted_key("alice and bob", vec!["io.github.alice.*".into(), "io.github.bob.*".into()]));
        let i = env.installer();
        let alice = i.install_bytes(&pkg("1.0.0", &[], &env.key), None, None, &[]).unwrap();
        assert_eq!(alice.domains.as_deref(), Some(&["demo".to_string()][..]));
        let bob = pkg_with("io.github.bob.demo", "1.0.0", serde_json::json!({}), &env.key);
        let err = i.plan(bob.clone(), None, None).unwrap_err();
        assert_eq!(
            err.to_string(),
            "io.github.bob.demo can't be installed: the domain demo belongs to io.github.alice.demo, which is installed"
        );
        assert!(matches!(i.install_bytes(&bob, None, None, &[]), Err(Error::DomainsTaken { .. })));
        // Alice's upgrade keeps it.
        let plan = i.plan(pkg("1.1.0", &[], &env.key), None, None).unwrap();
        i.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }).unwrap();
        i.uninstall("io.github.alice.demo").unwrap();
        i.install_bytes(&bob, None, None, &[]).unwrap();

        let hue = pkg_with("io.github.bob.hue", "1.0.0", serde_json::json!({"domains": ["hue_bridge"]}), &env.key);
        let err = i.plan(hue, None, None).unwrap_err();
        assert!(err.to_string().contains("reserved for Runewatt's own plugin runewatt.hue"), "{err}");
    }

    #[test]
    fn official_rename_still_requires_consent_and_checks_for_changed_grants() {
        let mut env = env();
        env.ts.add(env.key.trusted_key("official", vec!["runewatt.hue".into(), "dev.runewatt.examples.hue".into()]));
        let i = env.installer();
        i.install_bytes(
            &pkg_with("dev.runewatt.examples.hue", "1.0.0", serde_json::json!({}), &env.key),
            None,
            None,
            &[],
        )
        .unwrap();
        let bytes = pkg_with("runewatt.hue", "1.0.0", serde_json::json!({"entity_domains":["lock"]}), &env.key);
        let plan = i.plan(bytes, None, None).unwrap();
        assert!(matches!(
            i.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }),
            Err(Error::NeedsConsent { .. })
        ));
        assert!(i.lockfile().unwrap().plugins.contains_key("dev.runewatt.examples.hue"));
        let plan = i.plan(pkg_with("runewatt.hue", "1.0.0", serde_json::json!({}), &env.key), None, None).unwrap();
        i.set_enabled("dev.runewatt.examples.hue", false).unwrap();
        assert!(i.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }).is_err());
    }

    impl Env {
        fn put(&self, name: &str, bytes: &[u8]) {
            std::fs::write(self.tmp.path().join(name), bytes).unwrap();
        }
        fn fetcher(&self) -> LocalFetcher {
            LocalFetcher { base: self.tmp.path().into() }
        }
        fn installer(&self) -> Installer<'_> {
            Installer::new(
                self.tmp.path().join("plugins"),
                &self.ts,
                VerifyPolicy::RequireTrusted,
                "~0.1".parse().unwrap(),
            )
        }
    }

    #[test]
    fn required_permission_cannot_be_omitted_or_revoked() {
        let e = env();
        let bytes = pkg_with(
            "io.github.alice.demo",
            "0.1.0",
            serde_json::json!({
                "capabilities": [{"capability":"events:subscribe:state_changed", "reason":"follow devices", "optional":false}]
            }),
            &e.key,
        );
        let inst = e.installer();
        assert!(inst.install_bytes(&bytes, None, None, &[]).unwrap_err().to_string().contains("required permission"));
        inst.install_bytes(&bytes, None, None, &["events:subscribe:state_changed".into()]).unwrap();
        assert!(
            inst.set_approved("io.github.alice.demo", &[]).unwrap_err().to_string().contains("required permission")
        );
    }

    #[test]
    fn install_update_consent_uninstall() {
        let e = env();
        let v1 = pkg("0.1.0", &["events:subscribe:state_changed"], &e.key);
        let v2 = pkg("0.2.0", &["events:subscribe:state_changed"], &e.key);
        let v3 = pkg("0.3.0", &["events:subscribe:state_changed", "services:call:lock"], &e.key);
        e.put("v1.rwp", &v1);
        e.put("v2.rwp", &v2);
        e.put("v3.rwp", &v3);
        let mut index = index_with(
            "io.github.alice.demo",
            vec![version_entry(&v1, "v1.rwp", &["events:subscribe:state_changed"], "0.1.0")],
        );
        let inst = e.installer();
        let id = "io.github.alice.demo";

        let entry = inst
            .install_from_index(
                &index,
                &e.fetcher(),
                id,
                &semver::VersionReq::STAR,
                &["events:subscribe:state_changed".into(), "network:http".into()],
            )
            .unwrap();
        assert_eq!(entry.approved_capabilities, vec!["events:subscribe:state_changed"]); // unrequested dropped
        assert_eq!(entry.signed_by.len(), 1);
        assert!(entry.consent.is_some());

        index.plugins[0].versions.push(version_entry(&v2, "v2.rwp", &["events:subscribe:state_changed"], "0.2.0"));
        let up = inst.update(&index, &e.fetcher(), id).unwrap().unwrap();
        assert_eq!(up.version.to_string(), "0.2.0");
        assert_eq!(up.approved_capabilities, vec!["events:subscribe:state_changed"]);

        // An index that *lies* about capabilities is caught by the real manifest check.
        index.plugins[0].versions.push(version_entry(&v3, "v3.rwp", &["events:subscribe:state_changed"], "0.3.0"));
        match inst.update(&index, &e.fetcher(), id) {
            Err(Error::NeedsConsent { diff, .. }) => {
                assert_eq!(diff.new_capabilities[0].capability, "services:call:lock");
            }
            other => panic!("expected NeedsConsent, got {other:?}"),
        }

        let (_, loaded) = inst.load(id).unwrap();
        assert_eq!(loaded.manifest().version.to_string(), "0.2.0");
        assert_eq!(std::fs::read_dir(e.tmp.path().join("plugins/store")).unwrap().count(), 2); // v1 backs the fallback lock

        // Unsigned package is refused under RequireTrusted.
        let other = SecretKeyFile::generate();
        let rogue = pkg("9.9.9", &[], &other);
        assert!(matches!(inst.install_bytes(&rogue, None, None, &[]), Err(Error::Untrusted(_))));

        inst.uninstall(id).unwrap();
        assert!(inst.lockfile().unwrap().plugins.is_empty());
    }

    /// v0.1 review M3: a wider network allowlist / plain http / new domains under
    /// the same capability strings must stop for re-consent.
    #[test]
    fn update_with_wider_network_needs_consent() {
        let e = env();
        let net = serde_json::json!({
            "capabilities": [{"capability": "network:http", "reason": "forecast"}],
            "network": {"allow": ["api.weather.gov"]},
        });
        let v1 = pkg_with("io.github.alice.demo", "1.0.0", net.clone(), &e.key);
        let mut wider = net.clone();
        wider["network"] =
            serde_json::json!({"allow": ["*.attacker.example", "*.amazonaws.com"], "allow_insecure_http": true});
        wider["domains"] = serde_json::json!(["demo", "demo_extra"]);
        let v2 = pkg_with("io.github.alice.demo", "1.1.0", wider, &e.key);
        e.put("v1.rwp", &v1);
        e.put("v2.rwp", &v2);
        let caps = ["network:http"];
        let mut index = index_with("io.github.alice.demo", vec![version_entry(&v1, "v1.rwp", &caps, "1.0.0")]);
        let inst = e.installer();
        inst.install_from_index(
            &index,
            &e.fetcher(),
            "io.github.alice.demo",
            &semver::VersionReq::STAR,
            &["network:http".into()],
        )
        .unwrap();
        index.plugins[0].versions.push(version_entry(&v2, "v2.rwp", &caps, "1.1.0"));
        match inst.update(&index, &e.fetcher(), "io.github.alice.demo") {
            Err(Error::NeedsConsent { diff, .. }) => {
                assert_eq!(diff.network_allow_added.len(), 2);
                assert!(diff.insecure_http_enabled);
                assert_eq!(diff.domains_added, vec!["demo_extra"]);
            }
            other => panic!("expected NeedsConsent, got {other:?}"),
        }
        // The UI path: plan shows the diff; commit with explicit grants applies it.
        let plan = inst.plan(v2.clone(), None, None).unwrap();
        assert!(matches!(plan.kind, PlanKind::Upgrade { .. }));
        assert!(plan.consent_diff.as_ref().unwrap().needs_consent());
        assert!(matches!(
            inst.commit(plan.clone(), CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }),
            Err(Error::NeedsConsent { .. })
        ));
        let e2 = inst
            .commit(
                plan,
                CommitOptions { approval: Approval::Grants(vec!["network:http".into()]), allow_downgrade: false },
            )
            .unwrap();
        assert!(e2.consent.unwrap().allow_insecure_http);
    }

    /// v0.1 review L5: an index entry must not install a different id/version.
    #[test]
    fn index_entry_bound_to_manifest() {
        let e = env();
        let lock = pkg_with("io.github.alice.door_lock", "0.0.1", serde_json::json!({}), &e.key);
        e.put("lock.rwp", &lock);
        // Entry claims weather@9.0.0 but points at door_lock@0.0.1 (digests match the file).
        let mut v = version_entry(&lock, "lock.rwp", &[], "9.0.0");
        let index = index_with("io.github.alice.weather", vec![v.clone()]);
        let inst = e.installer();
        let err = inst
            .install_from_index(&index, &e.fetcher(), "io.github.alice.weather", &semver::VersionReq::STAR, &[])
            .unwrap_err();
        assert!(matches!(err, Error::Index(_)), "{err:?}");
        // Right version, wrong id.
        v.version = "0.0.1".parse().unwrap();
        let index = index_with("io.github.alice.weather", vec![v]);
        let err = inst
            .install_from_index(&index, &e.fetcher(), "io.github.alice.weather", &semver::VersionReq::STAR, &[])
            .unwrap_err();
        assert!(err.to_string().contains("points to a package with id"), "{err}");
        assert!(inst.lockfile().unwrap().plugins.is_empty());
    }

    #[test]
    fn downgrade_and_revocation() {
        let e = env();
        let v1 = pkg("1.0.0", &[], &e.key);
        let v2 = pkg("2.0.0", &[], &e.key);
        let inst = e.installer();
        inst.install_bytes(&v2, None, None, &[]).unwrap();
        let plan = inst.plan(v1.clone(), None, None).unwrap();
        assert!(matches!(plan.kind, PlanKind::Downgrade { .. }));
        assert!(matches!(
            inst.commit(plan.clone(), CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }),
            Err(Error::Downgrade { .. })
        ));
        inst.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: true }).unwrap();

        // Revocation disables the installed release and blocks re-enable + install.
        e.put("v1.rwp", &v1);
        let mut index = index_with("io.github.alice.demo", vec![version_entry(&v1, "v1.rwp", &[], "1.0.0")]);
        index.revoked.push(Revocation {
            id: "io.github.alice.demo".into(),
            version: Some("1.0.0".parse().unwrap()),
            manifest_digest: None,
            reason: "CVE-2026-0001".into(),
        });
        let hits = inst.apply_revocations(&index).unwrap();
        assert_eq!(hits, vec![("io.github.alice.demo".to_string(), "CVE-2026-0001".to_string())]);
        assert!(inst.apply_revocations(&index).unwrap().is_empty(), "idempotent");
        let entry = &inst.lockfile().unwrap().plugins["io.github.alice.demo"];
        assert!(!entry.enabled && entry.revoked.is_some());
        assert!(matches!(inst.set_enabled("io.github.alice.demo", true), Err(Error::Revoked { .. })));
        assert!(index.resolve("io.github.alice.demo", &semver::VersionReq::STAR, &"~0.1".parse().unwrap()).is_err());
        let plan = inst.plan(v1.clone(), None, Some((&index, "io.github.alice.demo", &index.plugins[0].versions[0])));
        assert!(matches!(plan, Err(Error::Revoked { .. })));
        // Gate L-5: the revocation is remembered, so a sideload of the same release (no index)
        // is refused too, also by a fresh installer (after a restart).
        assert!(matches!(inst.plan(v1.clone(), None, None), Err(Error::Revoked { .. })));
        assert!(matches!(e.installer().plan(v1.clone(), None, None), Err(Error::Revoked { .. })));
        // Installing a different release clears the flag.
        inst.install_bytes(&v2, None, None, &[]).unwrap();
        assert!(inst.lockfile().unwrap().plugins["io.github.alice.demo"].revoked.is_none());
    }

    #[test]
    fn v01_lockfile_without_consent_still_updates() {
        let e = env();
        let v1 = pkg("0.1.0", &["entities:read:sensor.*"], &e.key);
        let inst = e.installer();
        inst.install_bytes(&v1, None, None, &["entities:read:sensor.*".into()]).unwrap();
        // Strip the consent profile as a v0.1 lockfile would have it.
        let mut lock = inst.lockfile().unwrap();
        lock.plugins.values_mut().for_each(|x| x.consent = None);
        inst.save_lockfile(&lock).unwrap();
        let v2 = pkg("0.2.0", &["entities:read:sensor.*"], &e.key);
        let plan = inst.plan(v2, None, None).unwrap();
        assert!(!plan.consent_diff.as_ref().unwrap().needs_consent());
        let entry =
            inst.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false }).unwrap();
        assert_eq!(entry.approved_capabilities, vec!["entities:read:sensor.*"]);
    }

    /// The installed-plugins file survives a save cut short at any step and a file left
    /// damaged by power loss; when nothing is readable it's an error, never an empty list that
    /// a later save would write over it.
    #[test]
    fn the_lockfile_survives_crashes_and_damage() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let read = || read_kept::<serde_json::Value>(d, LOCKFILE);
        assert!(read().unwrap().is_none(), "nothing saved yet");
        write_kept(d, LOCKFILE, br#"{"v":1}"#).unwrap();
        write_kept(d, LOCKFILE, br#"{"v":2}"#).unwrap();
        assert_eq!(read().unwrap().unwrap()["v"], 2);
        let main = d.join(LOCKFILE);
        let bak = d.join(format!("{LOCKFILE}.bak"));

        // Cut short between the two renames: the old file is the backup, the new one a temp.
        std::fs::rename(&main, d.join(format!("{LOCKFILE}.tmp"))).unwrap();
        assert_eq!(read().unwrap().unwrap()["v"], 1);
        write_kept(d, LOCKFILE, br#"{"v":3}"#).unwrap();
        assert_eq!(read().unwrap().unwrap()["v"], 3);

        // Truncated, zeroed or garbage: the copy from the save before.
        for bad in [&br#"{"v":"#[..], &[0u8; 16][..], &b"not json"[..]] {
            std::fs::write(&main, bad).unwrap();
            assert_eq!(read().unwrap().unwrap()["v"], 1);
        }

        // Both damaged: an error.
        std::fs::write(&bak, b"").unwrap();
        assert!(read().is_err());
        let ts = TrustStore::default();
        let inst = Installer::new(d, &ts, VerifyPolicy::RequireTrusted, semver::VersionReq::parse("*").unwrap());
        assert!(inst.lockfile().is_err());
        assert!(inst.save_lockfile(&Lockfile { lock_version: 1, plugins: BTreeMap::new() }).is_ok());
        assert!(inst.lockfile().unwrap().plugins.is_empty());
    }
}
