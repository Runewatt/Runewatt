//! Plugin registry index.
//!
//! An index is a plain JSON document (typically served from a git repo /
//! GitHub Pages, like a Homebrew tap or HACS' default list) that points to
//! immutable, digest-pinned package artifacts:
//!
//! * `oci` — a CNCF wasm OCI artifact (e.g. on ghcr.io), referenced **by digest**.
//!   Artifact layout: config `application/vnd.wasm.config.v0+json`, layer 0
//!   `application/wasm` (the component, so generic wasm tooling works), layer 1
//!   `application/vnd.runewatt.package.v1+zip` (the full `.rwp`, which is what
//!   Runewatt installs).
//! * `https` — a release asset URL (e.g. a GitHub release `.rwp`).
//! * `file` — a local path (development, air-gapped installs).
//!
//! The index is *discovery* only; it is never trusted for integrity. Every
//! version pins `package_sha256` (bytes of the `.rwp`) and `manifest_digest`
//! (package identity), and installs still verify signatures against the user's
//! trust store.

use crate::error::{Error, Result};
use crate::sign::{SecretKeyFile, TrustStore};
use crate::util::{glob_match, sha256_digest};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const INDEX_VERSION: u32 = 1;
pub const OCI_CONFIG_MEDIA_TYPE: &str = "application/vnd.wasm.config.v0+json";
pub const OCI_WASM_LAYER_MEDIA_TYPE: &str = "application/wasm";
pub const OCI_PACKAGE_LAYER_MEDIA_TYPE: &str = "application/vnd.runewatt.package.v1+zip";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub index_version: u32,
    pub name: String,
    /// Unix seconds when this index was built. Clients refuse an index older
    /// than the last one they accepted (rollback protection).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_at: Option<u64>,
    /// Unix seconds after which the index must not be used (freeze protection:
    /// an attacker can't keep serving an old index that hides a revocation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub plugins: Vec<IndexPlugin>,
    /// Versions that must not be installed or run. Applied to the lockfile on
    /// every refresh (installed matches are disabled).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revoked: Vec<Revocation>,
    /// The newest Runewatt release, for servers set to update themselves. Its archives are
    /// trusted because this index is signed: a server follows it only from Runewatt's own
    /// index key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerRelease>,
}

/// A Runewatt release a server can update itself to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerRelease {
    pub version: semver::Version,
    /// The update archive for each platform, by name (`linux-amd64`, `linux-arm64`).
    pub archives: std::collections::BTreeMap<String, ServerArchive>,
}

/// A `.tar.gz` with `runewatt-server`, `web/` and `plugins/` under one top folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerArchive {
    pub url: String,
    /// `sha256:<hex>` of the archive.
    pub sha256: String,
    pub size: u64,
}

/// A revoked release. Matches by id plus `version` and/or `manifest_digest`;
/// with neither, every version of the plugin is revoked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revocation {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<semver::Version>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_digest: Option<String>,
    pub reason: String,
}

impl Revocation {
    pub fn matches(&self, id: &str, version: &semver::Version, manifest_digest: &str) -> bool {
        self.id == id
            && self.version.as_ref().is_none_or(|v| v == version)
            && self.manifest_digest.as_deref().is_none_or(|d| d == manifest_digest)
    }
}

/// Where a plugin's releases must be built, for keyless (Sigstore) provenance.
/// Pinned by the index maintainers when the plugin is listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenancePolicy {
    /// `owner/repo` on GitHub.
    pub repository: String,
    /// Workflow file path in that repo, e.g. `.github/workflows/release.yml`.
    pub workflow: String,
    /// Allowed git refs (globs). Default: `refs/tags/*`.
    #[serde(default = "default_refs")]
    pub refs: Vec<String>,
}

fn default_refs() -> Vec<String> {
    vec!["refs/tags/*".into()]
}

impl ProvenancePolicy {
    /// The Fulcio certificate SAN a matching build would carry for `git_ref`.
    pub fn expected_identity(&self, git_ref: &str) -> String {
        format!("https://github.com/{}/{}@{}", self.repository, self.workflow, git_ref)
    }

    pub fn validate(&self) -> Result<()> {
        let repo_ok = self.repository.split_once('/').is_some_and(|(o, r)| {
            let ok =
                |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
            ok(o) && ok(r) && !r.contains('/')
        });
        if !repo_ok {
            return Err(Error::Index(format!("provenance.repository must be owner/repo: {}", self.repository)));
        }
        if !self.workflow.starts_with(".github/workflows/")
            || self.workflow.contains("..")
            || self.workflow.contains('@')
        {
            return Err(Error::Index(format!(
                "provenance.workflow must be a path under .github/workflows/: {}",
                self.workflow
            )));
        }
        if self.refs.is_empty() || self.refs.iter().any(|r| !r.starts_with("refs/")) {
            return Err(Error::Index("provenance.refs must be non-empty refs/... globs".into()));
        }
        Ok(())
    }

    pub fn allows_ref(&self, git_ref: &str) -> bool {
        self.refs.iter().any(|p| glob_match(p, git_ref))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IndexPlugin {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Required build provenance (Verified tier). `None` = not keyless-verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<ProvenancePolicy>,
    pub versions: Vec<IndexVersion>,
    /// The GitHub repository a community listing was found in (docs/distribution.md). Absent
    /// from first-party catalogs, whose plugins ship inside Runewatt's own release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PluginSource>,
    /// Public numbers about the plugin, as of the day the catalog gathered them. Informational:
    /// nothing about trust or installing depends on them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<PluginStats>,
    /// Ids of plugins listed earlier whose name or id this one closely resembles, so a person
    /// can be warned about a look-alike before installing it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub similar_to: Vec<String>,
}

/// Where a community plugin is published: a GitHub repository, named and pinned by its id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSource {
    /// `owner/repo` as GitHub names it now (it follows renames and transfers).
    pub repo: String,
    /// GitHub's id for the repository. A rename or transfer keeps it; a new repository that
    /// takes a deleted one's name gets another.
    pub repo_id: u64,
    /// `owner/repo` of the repository this one is a fork of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_of: Option<String>,
    /// The repository is archived: read-only, so no more releases are coming.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
}

/// Popularity and activity, from GitHub, for people choosing between plugins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginStats {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub stars: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub forks: Option<u64>,
    /// Downloads of the release packages: every fetch counts, by people, servers and bots
    /// alike, so it is not a count of installs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub downloads: Option<u64>,
    /// When the listed release was published (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub latest_release_at: Option<String>,
    /// The repository's last push (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub pushed_at: Option<String>,
    /// When these numbers were read (RFC 3339 date or time).
    #[serde(default)]
    pub as_of: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexVersion {
    pub version: semver::Version,
    pub api: semver::Version,
    /// The manifest format this release needs ([`Manifest::required_format`](crate::Manifest::required_format));
    /// a build that reads only an older one skips the release. Catalogs written before formats
    /// were listed mean the first one.
    #[serde(default = "base_format")]
    pub format: semver::Version,
    pub source: Source,
    /// `sha256:` of the `.rwp` bytes.
    pub package_sha256: String,
    /// `sha256:` of the manifest (package identity).
    pub manifest_digest: String,
    /// Capabilities requested, so consent can be shown before download.
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub yanked: bool,
    /// Where the Sigstore bundle for this release lives (e.g. an OCI referrer or
    /// `https` URL). Informational; the bundle itself is verified locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation: Option<Source>,
    /// The manifest's `discovery` patterns, so the server can match what it hears on the
    /// network against plugins nobody has installed yet. A block this server can't read or
    /// won't accept is dropped rather than failing the whole catalog.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::discovery::lenient")]
    pub discovery: Option<crate::discovery::Discovery>,
}

fn base_format() -> semver::Version {
    crate::MANIFEST_FORMAT_BASE
}

impl IndexVersion {
    /// Whether a build that runs plugins of API `supported_api` can install this release: its
    /// wasm API and its manifest format are both ones the build knows.
    pub fn runs_on(&self, supported_api: &semver::VersionReq) -> bool {
        supported_api.matches(&self.api) && crate::format_supported(&self.format)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Source {
    /// Must be digest-pinned: `ghcr.io/owner/name@sha256:...`.
    Oci {
        reference: String,
    },
    Https {
        url: String,
    },
    File {
        path: String,
    },
}

impl Source {
    pub fn validate(&self) -> Result<()> {
        match self {
            Source::Oci { reference } => {
                let ok = reference.split_once("@sha256:").is_some_and(|(repo, h)| {
                    !repo.is_empty() && h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())
                });
                if !ok {
                    return Err(Error::Index(format!("OCI reference must be pinned by digest: {reference}")));
                }
            }
            Source::Https { url } if !url.starts_with("https://") => {
                return Err(Error::Index(format!("https source must use https://: {url}")));
            }
            Source::File { path } => {
                crate::util::validate_rel_path(path).map_err(|e| {
                    Error::Index(format!("file source must be a relative path inside the index dir: {e}"))
                })?;
            }
            _ => {}
        }
        Ok(())
    }
}

impl Index {
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let idx: Index = serde_json::from_slice(bytes).map_err(|e| Error::Index(e.to_string()))?;
        if idx.index_version != INDEX_VERSION {
            return Err(Error::Index(format!("unsupported index_version {}", idx.index_version)));
        }
        for p in &idx.plugins {
            if let Some(pp) = &p.provenance {
                pp.validate()?;
            }
            for v in &p.versions {
                v.source.validate()?;
                if let Some(a) = &v.attestation {
                    a.validate()?;
                }
            }
        }
        Ok(idx)
    }

    /// The revocation covering this release, if any.
    pub fn revocation(&self, id: &str, version: &semver::Version, manifest_digest: &str) -> Option<&Revocation> {
        self.revoked.iter().find(|r| r.matches(id, version, manifest_digest))
    }

    /// Add a plugin's versions, merging them into a listing of the same id. Only releases from
    /// one repository merge: a fork, or anyone else, publishing under an id another repository
    /// holds can't slip a version into that plugin's listing.
    pub fn add_release(&mut self, plugin: IndexPlugin) -> Result<()> {
        let Some(p) = self.plugins.iter_mut().find(|p| p.id == plugin.id) else {
            self.plugins.push(plugin);
            return Ok(());
        };
        let repo_id = |s: &Option<PluginSource>| s.as_ref().map(|s| s.repo_id);
        if repo_id(&p.source) != repo_id(&plugin.source) {
            let name = |s: &Option<PluginSource>| {
                s.as_ref().map_or_else(|| "no repository".to_string(), |s| format!("github.com/{}", s.repo))
            };
            return Err(Error::Index(format!(
                "{} comes from {} and from {}: one plugin's releases must come from one repository",
                plugin.id,
                name(&p.source),
                name(&plugin.source)
            )));
        }
        for v in plugin.versions {
            p.versions.retain(|old| old.version != v.version);
            p.versions.push(v);
        }
        p.versions.sort_by(|a, b| a.version.cmp(&b.version));
        Ok(())
    }

    pub fn plugin(&self, id: &str) -> Option<&IndexPlugin> {
        self.plugins.iter().find(|p| p.id == id)
    }

    /// Case-insensitive search over id, name, description and keywords.
    pub fn search(&self, query: &str) -> Vec<&IndexPlugin> {
        let q = query.to_lowercase();
        self.plugins
            .iter()
            .filter(|p| {
                p.id.to_lowercase().contains(&q)
                    || p.name.to_lowercase().contains(&q)
                    || p.description.to_lowercase().contains(&q)
                    || p.keywords.iter().any(|k| k.to_lowercase().contains(&q))
            })
            .collect()
    }

    /// The newest release listed for `id` that isn't yanked or revoked, whether or not this
    /// build can run it: compared with [`resolve`](Self::resolve)'s answer, it tells "up to
    /// date" from "a newer release needs a newer Runewatt".
    pub fn newest_listed(&self, id: &str) -> Option<&IndexVersion> {
        self.plugin(id)?
            .versions
            .iter()
            .filter(|v| !v.yanked && self.revocation(id, &v.version, &v.manifest_digest).is_none())
            .max_by(|a, b| a.version.cmp(&b.version))
    }

    /// Newest non-yanked version matching `req` whose API and manifest format the host supports.
    pub fn resolve(
        &self,
        id: &str,
        req: &semver::VersionReq,
        supported_api: &semver::VersionReq,
    ) -> Result<(&IndexPlugin, &IndexVersion)> {
        let p = self.plugin(id).ok_or_else(|| Error::NotFound(format!("{id} not in index {}", self.name)))?;
        p.versions
            .iter()
            .filter(|v| {
                !v.yanked
                    && req.matches(&v.version)
                    && v.runs_on(supported_api)
                    && self.revocation(id, &v.version, &v.manifest_digest).is_none()
            })
            .max_by(|a, b| a.version.cmp(&b.version))
            .map(|v| (p, v))
            .ok_or_else(|| Error::NotFound(format!("no compatible version of {id} matching {req}")))
    }
}

// ---------------------------------------------------------------------------
// Signed indexes
// ---------------------------------------------------------------------------

const INDEX_SIG_DOMAIN: &[u8] = b"runewatt-index-signature-v1\n";

/// Detached signature over the exact bytes of an `index.json`, stored next to it
/// as `index.json.sig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSignature {
    pub alg: String,
    pub key_id: String,
    pub public_key: String,
    /// `sha256:` of the signed index bytes.
    pub digest: String,
    pub signature: String,
}

fn index_message(digest: &str) -> Vec<u8> {
    let mut m = INDEX_SIG_DOMAIN.to_vec();
    m.extend_from_slice(digest.as_bytes());
    m
}

/// Trust-store scope a key needs to sign index `name`: `index:<name>`.
pub fn index_scope(name: &str) -> String {
    format!("index:{name}")
}

/// Sign index bytes (CI side: `rwp index sign`).
pub fn sign_index(bytes: &[u8], key: &SecretKeyFile) -> Result<IndexSignature> {
    use ed25519_dalek::Signer;
    let sk = key.signing_key()?;
    let digest = sha256_digest(bytes);
    let sig = sk.sign(&index_message(&digest));
    Ok(IndexSignature {
        alg: "ed25519".into(),
        key_id: key.key_id.clone(),
        public_key: key.public_key.clone(),
        digest,
        signature: B64.encode(sig.to_bytes()),
    })
}

/// How strictly to accept an index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexPolicy {
    /// Require a valid signature from a key with scope `index:<name>`.
    pub require_signature: bool,
    /// Require `expires_at` in the future.
    pub require_fresh: bool,
}

impl IndexPolicy {
    pub const STRICT: IndexPolicy = IndexPolicy { require_signature: true, require_fresh: true };
    /// Development: unsigned/expired local indexes are accepted.
    pub const DEV: IndexPolicy = IndexPolicy { require_signature: false, require_fresh: false };
}

/// An index that passed [`verify_index`].
#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedIndex {
    pub index: Index,
    /// `name (key_id)` of the signer, if signed by a trusted key.
    pub signer: Option<String>,
    pub digest: String,
}

/// Parse and verify an index against `trust` at time `now` (unix seconds).
pub fn verify_index(
    bytes: &[u8],
    sig: Option<&IndexSignature>,
    trust: &TrustStore,
    now: u64,
    policy: IndexPolicy,
) -> Result<VerifiedIndex> {
    let index = Index::from_slice(bytes)?;
    let digest = sha256_digest(bytes);
    let mut signer = None;
    match sig {
        Some(sig) => {
            if sig.alg != "ed25519" {
                return Err(Error::Signature(format!("unsupported index signature alg {}", sig.alg)));
            }
            if sig.digest != digest {
                return Err(Error::Signature("index signature is for different bytes".into()));
            }
            let raw: [u8; 64] = B64
                .decode(&sig.signature)
                .map_err(|e| Error::Signature(e.to_string()))?
                .try_into()
                .map_err(|_| Error::Signature("signature must be 64 bytes".into()))?;
            let dsig = ed25519_dalek::Signature::from_bytes(&raw);
            let scope = index_scope(&index.name);
            match trust.keys.iter().find(|k| k.key_id == sig.key_id) {
                Some(k) => {
                    k.verifying_key()?.verify_strict(&index_message(&digest), &dsig).map_err(|_| {
                        Error::Signature(format!("INVALID index signature from trusted key {}", k.key_id))
                    })?;
                    if k.scopes.iter().any(|s| glob_match(s, &scope)) {
                        signer = Some(format!("{} ({})", k.name, k.key_id));
                    } else if policy.require_signature {
                        return Err(Error::Untrusted(format!("key {} is not trusted for {scope}", k.key_id)));
                    }
                }
                None if policy.require_signature => {
                    return Err(Error::Untrusted(format!("index {} signed by unknown key {}", index.name, sig.key_id)));
                }
                None => {}
            }
        }
        None if policy.require_signature => {
            return Err(Error::Untrusted(format!("index {} is not signed", index.name)));
        }
        None => {}
    }
    if policy.require_fresh {
        match index.expires_at {
            None => return Err(Error::IndexStale { name: index.name.clone(), reason: "no expires_at".into() }),
            Some(e) if e <= now => {
                return Err(Error::IndexStale {
                    name: index.name.clone(),
                    reason: format!("expired at {e} (now {now})"),
                });
            }
            _ => {}
        }
        if index.generated_at.is_none_or(|g| g > now + 300) {
            return Err(Error::Index(format!("index {} has a missing or future generated_at", index.name)));
        }
    }
    Ok(VerifiedIndex { index, signer, digest })
}

/// Result of [`IndexCache::refresh`].
#[derive(Debug, Clone)]
pub struct RefreshOutcome {
    pub index: VerifiedIndex,
    /// True when the freshly fetched copy was accepted; false when the cached
    /// last-good copy is being used.
    pub fresh: bool,
    /// Why the fetched copy was not used (fetch error, bad signature, rollback).
    pub fallback_reason: Option<String>,
}

/// Keeps the last index that verified, so a broken or malicious mirror can't
/// take the catalog down or roll it back. Layout: `<dir>/<name>.json` +
/// `<dir>/<name>.json.sig`.
pub struct IndexCache {
    pub dir: PathBuf,
    pub name: String,
}

impl IndexCache {
    pub fn new(dir: impl Into<PathBuf>, name: impl Into<String>) -> Self {
        IndexCache { dir: dir.into(), name: name.into() }
    }

    fn paths(&self) -> (PathBuf, PathBuf) {
        let safe: String = self
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        (self.dir.join(format!("{safe}.json")), self.dir.join(format!("{safe}.json.sig")))
    }

    /// The cached last-good index, re-verified at `now`.
    pub fn last_good(&self, trust: &TrustStore, now: u64, policy: IndexPolicy) -> Result<Option<VerifiedIndex>> {
        let (ip, sp) = self.paths();
        if !ip.exists() {
            return Ok(None);
        }
        let bytes = std::fs::read(&ip)?;
        let sig = read_sig(&sp)?;
        verify_index(&bytes, sig.as_ref(), trust, now, policy).map(Some)
    }

    /// Accept `fetched` (index bytes + optional detached signature) if it
    /// verifies, matches this cache's name and is not older than the cached
    /// copy; otherwise fall back to the cached copy if it's still valid.
    pub fn refresh(
        &self,
        fetched: std::result::Result<(Vec<u8>, Option<Vec<u8>>), String>,
        trust: &TrustStore,
        now: u64,
        policy: IndexPolicy,
    ) -> Result<RefreshOutcome> {
        let previous = self.last_good(trust, 0, IndexPolicy { require_fresh: false, ..policy }).ok().flatten();
        let attempt = (|| -> Result<VerifiedIndex> {
            let (bytes, sig_bytes) = fetched.map_err(Error::Fetch)?;
            let sig: Option<IndexSignature> = match &sig_bytes {
                Some(b) => {
                    Some(serde_json::from_slice(b).map_err(|e| Error::Signature(format!("bad index.json.sig: {e}")))?)
                }
                None => None,
            };
            let v = verify_index(&bytes, sig.as_ref(), trust, now, policy)?;
            if v.index.name != self.name {
                return Err(Error::Index(format!("expected index {:?}, got {:?}", self.name, v.index.name)));
            }
            if let (Some(prev), Some(new)) =
                (previous.as_ref().and_then(|p| p.index.generated_at), v.index.generated_at)
                && new < prev
            {
                return Err(Error::Index(format!(
                    "rollback: fetched index generated_at {new} is older than cached {prev}"
                )));
            }
            // Same timestamp but different content is a fork, not a refresh (gate L-10).
            if let Some(p) = previous.as_ref()
                && p.index.generated_at == v.index.generated_at
                && p.index != v.index
            {
                return Err(Error::Index("fetched index has the cached generated_at but different content".into()));
            }
            std::fs::create_dir_all(&self.dir)?;
            let (ip, sp) = self.paths();
            atomic_write(&ip, &bytes)?;
            match sig_bytes {
                Some(b) => atomic_write(&sp, &b)?,
                None => {
                    let _ = std::fs::remove_file(&sp);
                }
            }
            Ok(v)
        })();
        match attempt {
            Ok(index) => Ok(RefreshOutcome { index, fresh: true, fallback_reason: None }),
            Err(e) => match self.last_good(trust, now, policy) {
                Ok(Some(index)) => Ok(RefreshOutcome { index, fresh: false, fallback_reason: Some(e.to_string()) }),
                Ok(None) => Err(e),
                Err(stale @ Error::IndexStale { .. }) => Err(Error::IndexStale {
                    name: self.name.clone(),
                    reason: format!("refresh failed ({e}) and the cached copy is unusable ({stale})"),
                }),
                Err(other) => Err(Error::Index(format!("refresh failed ({e}); cached copy invalid ({other})"))),
            },
        }
    }
}

fn read_sig(path: &Path) -> Result<Option<IndexSignature>> {
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&std::fs::read(path)?).map_err(|e| Error::Signature(e.to_string()))?))
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", path.extension().and_then(|e| e.to_str()).unwrap_or("")));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Current unix time in seconds.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolve_and_pin() {
        let j = serde_json::json!({
            "index_version": 1, "name": "test",
            "plugins": [{
                "id": "io.x.demo", "name": "Demo", "keywords": ["thermostat"],
                "versions": [
                    {"version": "0.1.0", "api": "0.1.0", "source": {"type": "file", "path": "a.rwp"}, "package_sha256": "sha256:00", "manifest_digest": "sha256:00"},
                    {"version": "0.2.0", "api": "0.1.0", "source": {"type": "oci", "reference": format!("ghcr.io/x/demo@sha256:{}", "a".repeat(64))}, "package_sha256": "sha256:00", "manifest_digest": "sha256:00"},
                    {"version": "0.3.0", "api": "9.0.0", "source": {"type": "file", "path": "c.rwp"}, "package_sha256": "sha256:00", "manifest_digest": "sha256:00"},
                    {"version": "0.4.0", "api": "0.1.0", "yanked": true, "source": {"type": "file", "path": "d.rwp"}, "package_sha256": "sha256:00", "manifest_digest": "sha256:00"}
                ]
            }]
        });
        let idx = Index::from_slice(j.to_string().as_bytes()).unwrap();
        let api = semver::VersionReq::parse("~0.1").unwrap();
        let (_, v) = idx.resolve("io.x.demo", &semver::VersionReq::STAR, &api).unwrap();
        assert_eq!(v.version.to_string(), "0.2.0");
        assert_eq!(idx.search("THERMO").len(), 1);

        let mut bad = j.clone();
        bad["plugins"][0]["versions"][1]["source"]["reference"] = "ghcr.io/x/demo:latest".into();
        assert!(Index::from_slice(bad.to_string().as_bytes()).is_err());
    }

    /// The server release rides in the signed index. Servers from before it read the same
    /// index and pass over the field, as they do any field they don't know.
    #[test]
    fn a_server_release_rides_in_the_index() {
        let raw = serde_json::json!({"index_version": 1, "name": "runewatt-online", "plugins": [], "server": {
            "version": "0.9.0",
            "archives": {"linux-amd64": {"url": "https://example.com/a.tar.gz", "sha256": "sha256:00", "size": 3}}
        }, "something_newer": true});
        let idx = Index::from_slice(raw.to_string().as_bytes()).unwrap();
        let server = idx.server.unwrap();
        assert_eq!(server.version, semver::Version::new(0, 9, 0));
        assert_eq!(server.archives["linux-amd64"].size, 3);
    }

    fn signed(name: &str, generated: u64, expires: u64, key: &SecretKeyFile) -> (Vec<u8>, Vec<u8>) {
        let idx = Index {
            index_version: 1,
            name: name.into(),
            generated_at: Some(generated),
            expires_at: Some(expires),
            plugins: vec![],
            revoked: vec![],
            server: None,
        };
        let bytes = serde_json::to_vec(&idx).unwrap();
        let sig = serde_json::to_vec(&sign_index(&bytes, key).unwrap()).unwrap();
        (bytes, sig)
    }

    #[test]
    fn signed_index_policy() {
        let key = SecretKeyFile::generate();
        let mut ts = TrustStore::default();
        ts.add(key.trusted_key("index-bot", vec![index_scope("community")]));
        let now = 1_800_000_000;
        let (b, s) = signed("community", now - 10, now + 3600, &key);
        let sig: IndexSignature = serde_json::from_slice(&s).unwrap();
        let v = verify_index(&b, Some(&sig), &ts, now, IndexPolicy::STRICT).unwrap();
        assert_eq!(v.signer.as_deref().map(|x| x.starts_with("index-bot")), Some(true));
        // Unsigned / expired / wrong scope / tampered.
        assert!(matches!(verify_index(&b, None, &ts, now, IndexPolicy::STRICT), Err(Error::Untrusted(_))));
        assert!(verify_index(&b, None, &ts, now, IndexPolicy::DEV).is_ok());
        assert!(matches!(
            verify_index(&b, Some(&sig), &ts, now + 7200, IndexPolicy::STRICT),
            Err(Error::IndexStale { .. })
        ));
        let (b2, s2) = signed("other", now - 10, now + 3600, &key);
        let sig2: IndexSignature = serde_json::from_slice(&s2).unwrap();
        assert!(matches!(verify_index(&b2, Some(&sig2), &ts, now, IndexPolicy::STRICT), Err(Error::Untrusted(_))));
        let mut tampered = b.clone();
        tampered.extend_from_slice(b" ");
        assert!(verify_index(&tampered, Some(&sig), &ts, now, IndexPolicy::STRICT).is_err());
        // A plugin-scoped key can't sign indexes.
        let mut ts2 = TrustStore::default();
        ts2.add(key.trusted_key("alice", vec!["io.github.alice.*".into()]));
        assert!(verify_index(&b, Some(&sig), &ts2, now, IndexPolicy::STRICT).is_err());
    }

    #[test]
    fn cache_keeps_last_good_and_refuses_rollback() {
        let tmp = tempfile::tempdir().unwrap();
        let key = SecretKeyFile::generate();
        let mut ts = TrustStore::default();
        ts.add(key.trusted_key("index-bot", vec![index_scope("community")]));
        let cache = IndexCache::new(tmp.path(), "community");
        let now = 1_800_000_000;

        // Nothing cached and fetch fails -> error.
        assert!(cache.refresh(Err("offline".into()), &ts, now, IndexPolicy::STRICT).is_err());

        let (b1, s1) = signed("community", now - 100, now + 3600, &key);
        let r = cache.refresh(Ok((b1, Some(s1))), &ts, now, IndexPolicy::STRICT).unwrap();
        assert!(r.fresh);

        // Fetch failure -> last good.
        let r = cache.refresh(Err("503".into()), &ts, now + 10, IndexPolicy::STRICT).unwrap();
        assert!(!r.fresh && r.fallback_reason.unwrap().contains("503"));

        // Bad signature -> last good.
        let (b2, _) = signed("community", now, now + 3600, &key);
        let r = cache.refresh(Ok((b2.clone(), None)), &ts, now + 10, IndexPolicy::STRICT).unwrap();
        assert!(!r.fresh);

        // Rollback (older generated_at, validly signed) -> refused, last good kept.
        let (old, old_sig) = signed("community", now - 5000, now + 3600, &key);
        let r = cache.refresh(Ok((old, Some(old_sig))), &ts, now + 10, IndexPolicy::STRICT).unwrap();
        assert!(!r.fresh && r.fallback_reason.unwrap().contains("rollback"));
        assert_eq!(r.index.index.generated_at, Some(now - 100));

        // Wrong index name -> refused.
        let (other, other_sig) = signed("other", now, now + 3600, &key);
        assert!(!cache.refresh(Ok((other, Some(other_sig))), &ts, now + 10, IndexPolicy::STRICT).unwrap().fresh);

        // Newer one replaces.
        let (b3, s3) = signed("community", now + 50, now + 7200, &key);
        let r = cache.refresh(Ok((b3, Some(s3))), &ts, now + 60, IndexPolicy::STRICT).unwrap();
        assert!(r.fresh);

        // Past expiry with the mirror down -> IndexStale, not silently old data.
        let err = cache.refresh(Err("down".into()), &ts, now + 10_000, IndexPolicy::STRICT).unwrap_err();
        assert!(matches!(err, Error::IndexStale { .. }), "{err:?}");
    }

    /// A release needing a newer manifest format is skipped like one needing a newer API, but
    /// stays listed so the server can say a newer Runewatt would take it; catalogs written
    /// before formats were listed read as the first format.
    #[test]
    fn releases_this_build_cant_read_are_skipped_but_still_listed() {
        let v = |version: &str, format: &str| {
            json!({"version": version, "api": "0.1.0", "format": format, "source": {"type": "file", "path": "x.rwp"},
                   "package_sha256": "sha256:00", "manifest_digest": "sha256:00"})
        };
        let next = format!("1.{}.0", crate::MANIFEST_FORMAT.minor + 1);
        let idx = Index::from_slice(
            json!({"index_version": 1, "name": "t", "plugins": [{"id": "io.x.demo", "name": "Demo", "versions": [
                v("1.0.0", "1.0.0"), v("1.1.0", &crate::MANIFEST_FORMAT.to_string()), v("2.0.0", &next), v("3.0.0", "2.0.0"),
            ]}]})
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let api: semver::VersionReq = "^0.1".parse().unwrap();
        let (_, best) = idx.resolve("io.x.demo", &semver::VersionReq::STAR, &api).unwrap();
        assert_eq!(best.version.to_string(), "1.1.0");
        assert_eq!(idx.newest_listed("io.x.demo").unwrap().version.to_string(), "3.0.0");
        let old: IndexVersion = serde_json::from_value(json!({"version": "1.0.0", "api": "0.1.0",
            "source": {"type": "file", "path": "x.rwp"}, "package_sha256": "sha256:00", "manifest_digest": "sha256:00"}))
        .unwrap();
        assert_eq!(old.format, crate::MANIFEST_FORMAT_BASE);
    }

    #[test]
    fn releases_of_one_id_merge_only_from_one_repository() {
        let version = |v: &str| IndexVersion {
            version: v.parse().unwrap(),
            api: "0.1.0".parse().unwrap(),
            format: crate::MANIFEST_FORMAT_BASE,
            source: Source::Https { url: format!("https://example.com/{v}.rwp") },
            package_sha256: "sha256:00".into(),
            manifest_digest: "sha256:00".into(),
            capabilities: vec![],
            yanked: false,
            attestation: None,
            discovery: None,
        };
        let from = |repo: Option<(&str, u64)>, v: &str| IndexPlugin {
            id: "io.github.alice.thermo".into(),
            name: "Thermo".into(),
            versions: vec![version(v)],
            source: repo.map(|(repo, repo_id)| PluginSource {
                repo: repo.into(),
                repo_id,
                fork_of: None,
                archived: false,
            }),
            ..Default::default()
        };
        let mut idx = Index {
            index_version: 1,
            name: "t".into(),
            generated_at: None,
            expires_at: None,
            plugins: vec![],
            revoked: vec![],
            server: None,
        };
        idx.add_release(from(Some(("alice/thermo", 7)), "1.0.0")).unwrap();
        // Renamed or transferred: the same repository id still merges.
        idx.add_release(from(Some(("bob/thermo", 7)), "1.1.0")).unwrap();
        assert_eq!(idx.plugins[0].versions.len(), 2);
        let fork = idx.add_release(from(Some(("mallory/thermo", 9)), "9.0.0")).unwrap_err();
        assert!(fork.to_string().contains("github.com/mallory/thermo"), "{fork}");
        assert!(idx.add_release(from(None, "9.0.0")).is_err());
        assert_eq!(idx.plugins[0].versions.len(), 2);
        // First-party packages carry no repository and merge as before.
        let mut plain = Index { plugins: vec![], ..idx.clone() };
        plain.add_release(from(None, "1.0.0")).unwrap();
        plain.add_release(from(None, "1.0.1")).unwrap();
        assert_eq!(plain.plugins[0].versions.len(), 2);
    }

    #[test]
    fn community_fields_are_optional_and_round_trip() {
        let raw = serde_json::json!({"index_version": 1, "name": "runewatt-community", "plugins": [{
            "id": "io.github.alice.thermo", "name": "Thermo", "versions": [],
            "source": {"repo": "alice/thermo", "repo_id": 42, "fork_of": "carol/thermo"},
            "stats": {"stars": 12, "downloads": 340, "latest_release_at": "2026-12-01T10:00:00Z", "as_of": "2026-12-13"},
            "similar_to": ["runewatt.thermo"]
        }, {"id": "x.y", "name": "Old", "versions": []}]});
        let idx = Index::from_slice(raw.to_string().as_bytes()).unwrap();
        let p = &idx.plugins[0];
        let src = p.source.as_ref().unwrap();
        assert_eq!((src.repo_id, src.fork_of.as_deref(), src.archived), (42, Some("carol/thermo"), false));
        assert_eq!(p.stats.as_ref().unwrap().forks, None);
        assert_eq!(p.similar_to, ["runewatt.thermo"]);
        let old = serde_json::to_value(&idx.plugins[1]).unwrap();
        assert!(old.get("source").is_none() && old.get("stats").is_none() && old.get("similar_to").is_none());
        let back: serde_json::Value = serde_json::to_value(&idx).unwrap();
        assert_eq!(back["plugins"][0]["source"], raw["plugins"][0]["source"]);
    }

    #[test]
    fn provenance_policy_and_file_sources() {
        let p = ProvenancePolicy {
            repository: "alice/thermo".into(),
            workflow: ".github/workflows/release.yml".into(),
            refs: default_refs(),
        };
        p.validate().unwrap();
        assert!(p.allows_ref("refs/tags/v1.0.0") && !p.allows_ref("refs/heads/main"));
        assert_eq!(
            p.expected_identity("refs/tags/v1"),
            "https://github.com/alice/thermo/.github/workflows/release.yml@refs/tags/v1"
        );
        for bad in [
            ("alice", ".github/workflows/x.yml"),
            ("a/b/c", ".github/workflows/x.yml"),
            ("a/b", "x.yml"),
            ("a/b", ".github/workflows/../x.yml"),
        ] {
            let q = ProvenancePolicy { repository: bad.0.into(), workflow: bad.1.into(), refs: default_refs() };
            assert!(q.validate().is_err(), "{bad:?}");
        }
        for path in ["/etc/passwd", "../x.rwp", "a/../../x.rwp"] {
            assert!(Source::File { path: path.into() }.validate().is_err(), "{path}");
        }
    }
}
