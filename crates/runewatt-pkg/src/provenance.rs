//! Keyless build provenance (Sigstore / GitHub artifact attestations) and trust tiers.
//!
//! A *Verified* plugin is one whose release was attested by a GitHub Actions
//! workflow that the index maintainers pinned when they listed the plugin. The
//! attestation is a Sigstore bundle: a Fulcio certificate issued to the
//! workflow's OIDC identity, a DSSE/in-toto statement naming the artifact
//! digest, and a Rekor transparency-log entry. [`verify_bundle`] checks all of
//! it offline against Sigstore's public-good trusted root, which is embedded at
//! build time (via `sigstore-verify`), then applies Runewatt's identity policy:
//!
//! * certificate issuer is `https://token.actions.githubusercontent.com`;
//! * the certificate SAN is `https://github.com/<repo>/<workflow>@<ref>` for the
//!   pinned `repo` and `workflow`, with `ref` matching the pinned ref globs
//!   (default `refs/tags/*`);
//! * the Fulcio CI claims agree (`source_repository_uri` is the pinned repo);
//! * the bundle's subject covers the digest we were given.
//!
//! The digest is either the package's manifest digest (bundle embedded in the
//! `.rwp` at [`crate::package::PROVENANCE_ENTRY`], so packages verify offline
//! and air-gapped), or the `.rwp` bytes' sha256 (bundle fetched separately).

use crate::error::{Error, Result};
use crate::index::ProvenancePolicy;
use crate::sign::Verification;
use serde::{Deserialize, Serialize};

/// OIDC issuer for GitHub Actions workload identities.
pub const GITHUB_ACTIONS_ISSUER: &str = "https://token.actions.githubusercontent.com";

/// What a verified attestation proves, for the UI's "Verified build" badge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenanceInfo {
    /// `owner/repo` the artifact was built from.
    pub repository: String,
    /// Commit SHA the artifact was built from (Fulcio `source_repository_digest`).
    pub commit: Option<String>,
    /// Workflow path that ran, e.g. `.github/workflows/release.yml`.
    pub workflow: String,
    /// Git ref, e.g. `refs/tags/v1.2.0`.
    pub git_ref: String,
    /// Rekor log index of the attestation (look it up at search.sigstore.dev).
    pub log_index: Option<u64>,
    /// Rekor integrated time (RFC 3339), authenticated by the log.
    pub integrated_time: Option<String>,
    /// `github-hosted` or `self-hosted`.
    pub runner_environment: Option<String>,
    /// Link to the CI run logs.
    pub run_url: Option<String>,
    /// The full certificate identity (SAN).
    pub identity: String,
    /// The digest the bundle was verified against (`sha256:...`).
    pub subject_digest: String,
    /// GitHub's id for the repository that built it (Fulcio `source_repository_identifier`):
    /// unlike its name, it survives renames and transfers and is never reused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<u64>,
    /// GitHub's id for the repository's owner (Fulcio `source_repository_owner_identifier`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<u64>,
}

/// How much a user should trust a package, from strongest to weakest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrustTier {
    /// Listed in a signed index *and* its build provenance verified against the
    /// workflow the index pinned. Show "Verified build from <repo>@<commit>".
    Verified,
    /// Signed by a key in the user's trust store (ed25519), in scope for the id.
    /// Show "Signed by <key name>" — never the manifest's self-declared author.
    Signed,
    /// Listed in a signed index but neither keyless-verified nor signed by a
    /// trusted key.
    Community,
    /// A file or URL the user supplied. Strong warning.
    Sideloaded,
}

impl TrustTier {
    /// Pick the tier for a package given what verified.
    pub fn assess(
        verification: &Verification,
        provenance: Option<&ProvenanceInfo>,
        listed_in_signed_index: bool,
    ) -> Self {
        if provenance.is_some() && listed_in_signed_index {
            TrustTier::Verified
        } else if verification.is_trusted() {
            TrustTier::Signed
        } else if listed_in_signed_index {
            TrustTier::Community
        } else {
            TrustTier::Sideloaded
        }
    }

    /// Human label for UIs. Deliberately does not mention the manifest's
    /// `authors`/`repository`, which the packager controls.
    pub fn label(&self, verification: &Verification, provenance: Option<&ProvenanceInfo>) -> String {
        match (self, provenance) {
            (TrustTier::Verified, Some(p)) => {
                let commit = p.commit.as_deref().map(|c| &c[..c.len().min(7)]).unwrap_or("?");
                format!("Verified build from github.com/{} at {commit} ({})", p.repository, p.git_ref)
            }
            (TrustTier::Signed, _) => format!("Signed by {}", verification.trusted_signers.join(", ")),
            (TrustTier::Community, _) => "Community listing (not verified)".into(),
            _ => "Sideloaded (unverified)".into(),
        }
    }
}

/// Parse a `sha256:<hex>` digest.
#[cfg(feature = "sigstore")]
fn parse_sha256(d: &str) -> Result<[u8; 32]> {
    let hex =
        d.strip_prefix("sha256:").ok_or_else(|| Error::Provenance(format!("digest must be sha256:<hex>: {d}")))?;
    let v = hex::decode(hex).map_err(|e| Error::Provenance(format!("bad digest {d}: {e}")))?;
    v.try_into().map_err(|_| Error::Provenance(format!("digest must be 32 bytes: {d}")))
}

/// Check a verified certificate identity against the pinned policy. Pure
/// string logic, separated for testing. Returns the git ref.
pub fn check_identity(
    policy: &ProvenancePolicy,
    issuer: Option<&str>,
    san: &str,
    source_repo_uri: Option<&str>,
) -> Result<String> {
    policy.validate()?;
    if issuer != Some(GITHUB_ACTIONS_ISSUER) {
        return Err(Error::Provenance(format!("certificate issuer {issuer:?} is not GitHub Actions")));
    }
    let prefix = format!("https://github.com/{}/{}@", policy.repository, policy.workflow);
    // GitHub owner/repo names are case-insensitive; paths and refs are not.
    let (head, git_ref) =
        san.rsplit_once('@').ok_or_else(|| Error::Provenance(format!("certificate identity {san:?} has no @ref")))?;
    if !format!("{head}@").eq_ignore_ascii_case(&prefix) || !san.ends_with(&format!("{}@{git_ref}", policy.workflow)) {
        return Err(Error::Provenance(format!(
            "built by {san}, but the index requires {prefix}<ref> — the package was not built by the pinned workflow"
        )));
    }
    if !policy.allows_ref(git_ref) {
        return Err(Error::Provenance(format!(
            "built from ref {git_ref}, which the index does not allow ({:?})",
            policy.refs
        )));
    }
    // Fail closed (gate L-10): Fulcio always records the source repository for GitHub
    // Actions certificates, so a certificate without it is not one we can attribute.
    let uri = source_repo_uri.ok_or_else(|| Error::Provenance("certificate has no source repository claim".into()))?;
    if !uri.eq_ignore_ascii_case(&format!("https://github.com/{}", policy.repository)) {
        return Err(Error::Provenance(format!("certificate source repository {uri} != pinned {}", policy.repository)));
    }
    Ok(git_ref.to_string())
}

/// Verify a Sigstore bundle over `subject_digest` and apply `policy`.
pub fn verify_bundle(subject_digest: &str, bundle_json: &[u8], policy: &ProvenancePolicy) -> Result<ProvenanceInfo> {
    verify_bundle_with(subject_digest, bundle_json, |_| Ok(policy.clone()))
}

/// The workflow a GitHub Actions certificate identity names, when it belongs to `repo`:
/// `https://github.com/<repo>/<workflow>@<ref>` gives `<workflow>`. For packages installed
/// straight from a repository the person typed, where no catalog pins the workflow.
pub fn workflow_in(repo: &str, san: &str) -> Result<String> {
    let prefix = format!("https://github.com/{repo}/");
    let rest = san
        .get(..prefix.len())
        .filter(|h| h.eq_ignore_ascii_case(&prefix))
        .map(|_| &san[prefix.len()..])
        .ok_or_else(|| Error::Provenance(format!("built by {san}, not by a workflow in github.com/{repo}")))?;
    let (workflow, _) =
        rest.rsplit_once('@').ok_or_else(|| Error::Provenance(format!("certificate identity {san:?} has no @ref")))?;
    Ok(workflow.to_string())
}

/// Verify a package's embedded bundle for a build by any workflow in `repo` from a tag.
/// `Ok(None)` when the package carries no bundle.
pub fn verify_package_from_repo(package: &crate::Package, repo: &str) -> Result<Option<ProvenanceInfo>> {
    let Some(b) = package.provenance_bundle() else { return Ok(None) };
    verify_bundle_with(package.digest(), b, |san| {
        Ok(ProvenancePolicy {
            repository: repo.to_string(),
            workflow: workflow_in(repo, san)?,
            refs: vec!["refs/tags/*".into()],
        })
    })
    .map(Some)
}

#[cfg(not(feature = "sigstore"))]
fn verify_bundle_with(
    _subject_digest: &str,
    _bundle_json: &[u8],
    _policy: impl FnOnce(&str) -> Result<ProvenancePolicy>,
) -> Result<ProvenanceInfo> {
    Err(Error::Unsupported("built without the `sigstore` feature".into()))
}

/// Verify a Sigstore bundle, then apply the policy `policy` picks for the certificate identity.
#[cfg(feature = "sigstore")]
fn verify_bundle_with(
    subject_digest: &str,
    bundle_json: &[u8],
    policy: impl FnOnce(&str) -> Result<ProvenancePolicy>,
) -> Result<ProvenanceInfo> {
    use sigstore_verify::trust_root::{SIGSTORE_PRODUCTION_TRUSTED_ROOT, TrustedRoot};
    use sigstore_verify::types::{Artifact, ArtifactDigest, Bundle, Sha256Hash};
    use sigstore_verify::{VerificationPolicy, Verifier};

    crate::sigstore_crypto::install();
    let json = std::str::from_utf8(bundle_json).map_err(|_| Error::Provenance("bundle is not UTF-8".into()))?;
    if json.len() > 1 << 20 {
        return Err(Error::Provenance("bundle larger than 1 MiB".into()));
    }
    let bundle = Bundle::from_json(json).map_err(|e| Error::Provenance(format!("bad Sigstore bundle: {e}")))?;
    let root = TrustedRoot::from_json(SIGSTORE_PRODUCTION_TRUSTED_ROOT)
        .map_err(|e| Error::Provenance(format!("embedded trusted root: {e}")))?;
    let digest = Sha256Hash::new(parse_sha256(subject_digest)?);
    let sig_policy = VerificationPolicy::any_identity().require_issuer(GITHUB_ACTIONS_ISSUER);
    let result = Verifier::new(&root)
        .map_err(|e| Error::Provenance(e.to_string()))?
        .verify(Artifact::from(ArtifactDigest::sha256(digest)), &bundle, &sig_policy)
        .map_err(|e| Error::Provenance(format!("Sigstore verification failed: {e}")))?;
    if !(result.certificate_verified() && result.sct_verified() && result.tlog_verified()) {
        return Err(Error::Provenance(format!(
            "incomplete verification (certificate={}, sct={}, tlog={})",
            result.certificate_verified(),
            result.sct_verified(),
            result.tlog_verified()
        )));
    }
    let san = result
        .identity()
        .map(|s| s.as_str().to_string())
        .ok_or_else(|| Error::Provenance("certificate has no identity".into()))?;
    let cert = result.certificate().ok_or_else(|| Error::Provenance("bundle has no certificate".into()))?;
    let claims = &cert.ci_claims;
    let policy = &policy(&san)?;
    let git_ref = check_identity(policy, result.issuer(), &san, claims.source_repository_uri.as_deref())?;
    let log_index = bundle.verification_material.tlog_entries.first().map(|e| e.log_index.get());
    Ok(ProvenanceInfo {
        repository: policy.repository.clone(),
        commit: claims.source_repository_digest.clone(),
        workflow: policy.workflow.clone(),
        git_ref,
        log_index,
        integrated_time: result.integrated_time().map(|t| t.to_string()),
        runner_environment: claims.runner_environment.clone(),
        run_url: claims.run_invocation_uri.clone(),
        identity: san,
        subject_digest: subject_digest.to_string(),
        repository_id: claims.source_repository_identifier.as_deref().and_then(|i| i.parse().ok()),
        owner_id: claims.source_repository_owner_identifier.as_deref().and_then(|i| i.parse().ok()),
    })
}

/// Verify a package's provenance: the embedded bundle (subject = manifest
/// digest) if present, else `external_bundle` against `package_sha256` (the
/// `.rwp` bytes) or the manifest digest.
pub fn verify_package(
    package: &crate::Package,
    package_sha256: Option<&str>,
    external_bundle: Option<&[u8]>,
    policy: &ProvenancePolicy,
) -> Result<ProvenanceInfo> {
    if let Some(b) = package.provenance_bundle() {
        return verify_bundle(package.digest(), b, policy);
    }
    let b = external_bundle.ok_or_else(|| Error::Provenance("no Sigstore bundle for this package".into()))?;
    let mut last = None;
    for d in package_sha256.into_iter().chain(std::iter::once(package.digest())) {
        match verify_bundle(d, b, policy) {
            Ok(p) => return Ok(p),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| Error::Provenance("no digest to verify".into())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pol() -> ProvenancePolicy {
        ProvenancePolicy {
            repository: "alice/thermo".into(),
            workflow: ".github/workflows/release.yml".into(),
            refs: vec!["refs/tags/v*".into()],
        }
    }

    #[test]
    fn workflow_from_identity() {
        let san = "https://github.com/Alice/Thermo/.github/workflows/release.yml@refs/tags/v1.2.0";
        assert_eq!(workflow_in("alice/thermo", san).unwrap(), ".github/workflows/release.yml");
        assert!(workflow_in("alice/thermostat", san).is_err());
        assert!(workflow_in("mallory/thermo", san).is_err());
        assert!(workflow_in("alice/thermo", "https://github.com/alice/thermo/x").is_err());
        assert!(workflow_in("alice/thermo", "https://github.com/alice").is_err());
    }

    #[test]
    fn identity_policy() {
        let p = pol();
        let ok = "https://github.com/alice/thermo/.github/workflows/release.yml@refs/tags/v1.2.0";
        assert_eq!(
            check_identity(&p, Some(GITHUB_ACTIONS_ISSUER), ok, Some("https://github.com/alice/thermo")).unwrap(),
            "refs/tags/v1.2.0"
        );
        // Owner/repo case-insensitive.
        let mixed = "https://github.com/Alice/Thermo/.github/workflows/release.yml@refs/tags/v1.2.0";
        assert!(
            check_identity(&p, Some(GITHUB_ACTIONS_ISSUER), mixed, Some("https://github.com/Alice/Thermo")).is_ok()
        );
        // Gate L-10: no source-repository claim -> fail closed.
        assert!(check_identity(&p, Some(GITHUB_ACTIONS_ISSUER), ok, None).is_err());
        for (issuer, san) in [
            (Some("https://accounts.google.com"), ok),
            (
                Some(GITHUB_ACTIONS_ISSUER),
                "https://github.com/mallory/thermo/.github/workflows/release.yml@refs/tags/v1",
            ),
            (Some(GITHUB_ACTIONS_ISSUER), "https://github.com/alice/thermo/.github/workflows/other.yml@refs/tags/v1"),
            (
                Some(GITHUB_ACTIONS_ISSUER),
                "https://github.com/alice/thermo/.github/workflows/release.yml@refs/heads/main",
            ),
            (Some(GITHUB_ACTIONS_ISSUER), "https://github.com/alice/thermo/.github/workflows/release.yml"),
            (
                Some(GITHUB_ACTIONS_ISSUER),
                "https://github.com/alice/thermo-evil/.github/workflows/release.yml@refs/tags/v1",
            ),
        ] {
            assert!(check_identity(&p, issuer, san, None).is_err(), "{san}");
        }
        // CI claim disagreeing with SAN.
        assert!(check_identity(&p, Some(GITHUB_ACTIONS_ISSUER), ok, Some("https://github.com/mallory/x")).is_err());
    }

    #[test]
    fn tiers() {
        let unsigned = Verification::default();
        let signed = Verification { trusted_signers: vec!["alice (abc)".into()], untrusted_signers: vec![] };
        let prov = ProvenanceInfo {
            repository: "alice/thermo".into(),
            commit: Some("0123456789abcdef".into()),
            workflow: ".github/workflows/release.yml".into(),
            git_ref: "refs/tags/v1".into(),
            log_index: Some(1),
            integrated_time: None,
            runner_environment: None,
            run_url: None,
            identity: String::new(),
            subject_digest: String::new(),
            repository_id: None,
            owner_id: None,
        };
        assert_eq!(TrustTier::assess(&unsigned, Some(&prov), true), TrustTier::Verified);
        assert_eq!(TrustTier::assess(&unsigned, Some(&prov), false), TrustTier::Sideloaded);
        assert_eq!(TrustTier::assess(&signed, None, false), TrustTier::Signed);
        assert_eq!(TrustTier::assess(&unsigned, None, true), TrustTier::Community);
        assert_eq!(
            TrustTier::Verified.label(&unsigned, Some(&prov)),
            "Verified build from github.com/alice/thermo at 0123456 (refs/tags/v1)"
        );
        assert_eq!(TrustTier::Signed.label(&signed, None), "Signed by alice (abc)");
    }
}
