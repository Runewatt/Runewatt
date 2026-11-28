//! Package signatures and trust.
//!
//! Detached ed25519 signatures over the package's manifest digest, checked
//! against a scoped [`TrustStore`] ("Signed" tier). Keyless build provenance
//! (Sigstore bundles from GitHub Actions, "Verified" tier) lives in
//! [`crate::provenance`]; it is pinned per plugin by the index rather than by a
//! user-managed key.

use crate::error::{Error, Result};
use crate::package::Package;
use crate::util::glob_match;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

const DOMAIN_SEP: &[u8] = b"runewatt-rwp-signature-v1\n";

fn message(manifest_digest: &str) -> Vec<u8> {
    let mut m = DOMAIN_SEP.to_vec();
    m.extend_from_slice(manifest_digest.as_bytes());
    m
}

/// A key id is exactly 16 lowercase hex characters.
pub fn valid_key_id(id: &str) -> bool {
    id.len() == 16 && id.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// Short key id: first 16 hex chars of sha256(public key).
pub fn key_id(public: &VerifyingKey) -> String {
    hex::encode(Sha256::digest(public.as_bytes()))[..16].to_string()
}

/// A detached signature, stored as `signatures/<key_id>.json` in the package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub alg: String,
    pub key_id: String,
    /// base64 ed25519 public key (informational; trust comes from the trust store).
    pub public_key: String,
    /// The manifest digest that was signed.
    pub digest: String,
    /// base64 signature.
    pub signature: String,
}

/// Secret key file written by `rwp keygen` (keep it private).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretKeyFile {
    pub key_id: String,
    pub public_key: String,
    pub secret_key: String,
}

impl SecretKeyFile {
    pub fn generate() -> Self {
        let sk = SigningKey::generate(&mut rand::rngs::OsRng);
        let pk = sk.verifying_key();
        SecretKeyFile {
            key_id: key_id(&pk),
            public_key: B64.encode(pk.as_bytes()),
            secret_key: B64.encode(sk.to_bytes()),
        }
    }

    pub(crate) fn signing_key(&self) -> Result<SigningKey> {
        let bytes: [u8; 32] = B64
            .decode(&self.secret_key)
            .map_err(|e| Error::Signature(e.to_string()))?
            .try_into()
            .map_err(|_| Error::Signature("secret key must be 32 bytes".into()))?;
        Ok(SigningKey::from_bytes(&bytes))
    }

    pub fn trusted_key(&self, name: &str, scopes: Vec<String>) -> TrustedKey {
        TrustedKey { key_id: self.key_id.clone(), public_key: self.public_key.clone(), name: name.into(), scopes }
    }

    pub fn sign(&self, package: &Package) -> Result<Signature> {
        let sk = self.signing_key()?;
        let sig = sk.sign(&message(package.digest()));
        Ok(Signature {
            alg: "ed25519".into(),
            key_id: self.key_id.clone(),
            public_key: self.public_key.clone(),
            digest: package.digest().to_string(),
            signature: B64.encode(sig.to_bytes()),
        })
    }
}

/// A key the user (or their distribution) trusts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedKey {
    pub key_id: String,
    pub public_key: String,
    pub name: String,
    /// Plugin-id globs this key may vouch for, e.g. `io.github.alice.*`.
    /// A key for one author can't sign another author's plugins.
    pub scopes: Vec<String>,
}

impl TrustedKey {
    /// Structural checks: the key id must be derived from the public key (a
    /// downloaded key file can't pick its own id or file name), the name must be
    /// printable, and scopes must be non-empty plugin-id / `index:` globs.
    pub fn validate(&self) -> Result<()> {
        let vk = self.verifying_key()?;
        let derived = key_id(&vk);
        if self.key_id != derived {
            return Err(Error::Signature(format!(
                "key_id {:?} does not match its public key (expected {derived})",
                self.key_id
            )));
        }
        if self.name.is_empty() || self.name.len() > 100 || self.name.chars().any(char::is_control) {
            return Err(Error::Signature("trusted key name must be 1..=100 printable chars".into()));
        }
        if self.scopes.is_empty() {
            return Err(Error::Signature("trusted key needs at least one scope".into()));
        }
        for s in &self.scopes {
            let ok = !s.is_empty()
                && s.len() <= 200
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-' | '*' | ':'));
            if !ok {
                return Err(Error::Signature(format!("invalid scope {s:?}")));
            }
        }
        Ok(())
    }

    /// True if any scope is broad enough to vouch for other publishers' plugins: every
    /// wildcard must come after at least two literal labels (`io.github.alice.*`, an exact id
    /// is fine). `*`, `*.*.*`, `i*`, `*o*` and `dev*` are all broad (gate L-8: only runs of
    /// stars used to be caught). Index scopes (`index:<name>`) may not contain `*` at all.
    pub fn is_wildcard(&self) -> bool {
        self.scopes.iter().any(|s| scope_is_broad(s))
    }

    pub(crate) fn verifying_key(&self) -> Result<VerifyingKey> {
        let bytes: [u8; 32] = B64
            .decode(&self.public_key)
            .map_err(|e| Error::Signature(e.to_string()))?
            .try_into()
            .map_err(|_| Error::Signature("public key must be 32 bytes".into()))?;
        VerifyingKey::from_bytes(&bytes).map_err(|e| Error::Signature(e.to_string()))
    }
}

fn scope_is_broad(scope: &str) -> bool {
    if let Some(name) = scope.strip_prefix("index:") {
        return name.is_empty() || name.contains('*');
    }
    if !scope.contains('*') {
        return scope.is_empty();
    }
    let labels: Vec<&str> = scope.split('.').take_while(|l| !l.contains('*') && !l.is_empty()).collect();
    // Under shared-hosting namespaces every user is one label deeper: `io.github.*` would
    // vouch for every GitHub user.
    const SHARED: &[[&str; 2]] = &[
        ["io", "github"],
        ["com", "github"],
        ["io", "gitlab"],
        ["com", "gitlab"],
        ["org", "codeberg"],
        ["page", "codeberg"],
    ];
    let need = if labels.len() >= 2 && SHARED.iter().any(|p| p[0] == labels[0] && p[1] == labels[1]) { 3 } else { 2 };
    labels.len() < need
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrustStore {
    pub keys: Vec<TrustedKey>,
}

impl TrustStore {
    /// Load every `*.pub.json` TrustedKey from a directory (secret key files are
    /// never read). Every key is validated; a key whose id doesn't match its
    /// public key fails the whole load (fail closed).
    pub fn load_dir(dir: impl AsRef<Path>) -> Result<Self> {
        let mut keys = Vec::new();
        let dir = dir.as_ref();
        if dir.exists() {
            let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
            entries.sort_by_key(std::fs::DirEntry::file_name);
            for e in entries {
                if e.file_name().to_string_lossy().ends_with(".pub.json") {
                    let k: TrustedKey = serde_json::from_slice(&std::fs::read(e.path())?)?;
                    k.validate().map_err(|err| Error::Signature(format!("{}: {err}", e.path().display())))?;
                    keys.push(k);
                }
            }
        }
        Ok(TrustStore { keys })
    }

    /// Safely add a key file to a trust directory. The file name is derived
    /// from the *recomputed* key id (never from the input), and wildcard scopes
    /// are refused unless `allow_wildcard` is set. Returns the written path.
    pub fn write_key(dir: impl AsRef<Path>, key: &TrustedKey, allow_wildcard: bool) -> Result<std::path::PathBuf> {
        key.validate()?;
        if key.is_wildcard() && !allow_wildcard {
            return Err(Error::Untrusted(format!(
                "key {} claims wildcard scopes {:?}; it would be trusted for every plugin and index",
                key.key_id, key.scopes
            )));
        }
        let dir = dir.as_ref();
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("{}.pub.json", key.key_id));
        crate::index::atomic_write(&path, &serde_json::to_vec_pretty(key)?)?;
        Ok(path)
    }

    pub fn add(&mut self, key: TrustedKey) {
        self.keys.retain(|k| k.key_id != key.key_id);
        self.keys.push(key);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyPolicy {
    /// At least one valid signature from a trusted, in-scope key is required.
    RequireTrusted,
    /// Unsigned/untrusted packages are allowed (dev mode); invalid signatures
    /// are still rejected.
    AllowUnsigned,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    /// Names (and key ids) of trusted keys with valid, in-scope signatures.
    pub trusted_signers: Vec<String>,
    /// Key ids of valid signatures from keys not in the trust store or out of scope.
    pub untrusted_signers: Vec<String>,
}

impl Verification {
    pub fn is_trusted(&self) -> bool {
        !self.trusted_signers.is_empty()
    }
}

/// Provenance verifier hook. `TrustStore` implements ed25519; a Sigstore bundle
/// verifier can be added alongside it without changing callers.
pub trait Verifier {
    fn verify(&self, package: &Package) -> Result<Verification>;
}

impl Verifier for TrustStore {
    fn verify(&self, package: &Package) -> Result<Verification> {
        let mut v = Verification::default();
        let id = &package.manifest().id;
        for sig in package.signatures() {
            if sig.alg != "ed25519" {
                return Err(Error::Signature(format!("unsupported alg {}", sig.alg)));
            }
            if sig.digest != package.digest() {
                return Err(Error::Signature(format!("signature by {} is for a different package", sig.key_id)));
            }
            let raw: [u8; 64] = B64
                .decode(&sig.signature)
                .map_err(|e| Error::Signature(e.to_string()))?
                .try_into()
                .map_err(|_| Error::Signature("signature must be 64 bytes".into()))?;
            let dsig = ed25519_dalek::Signature::from_bytes(&raw);
            match self.keys.iter().find(|k| k.key_id == sig.key_id) {
                Some(k) => {
                    k.verifying_key()?
                        .verify_strict(&message(package.digest()), &dsig)
                        .map_err(|_| Error::Signature(format!("INVALID signature from trusted key {}", k.key_id)))?;
                    if k.scopes.iter().any(|s| glob_match(s, id)) {
                        v.trusted_signers.push(format!("{} ({})", k.name, k.key_id));
                    } else {
                        v.untrusted_signers.push(format!("{} (out of scope for {id})", k.key_id));
                    }
                }
                None => {
                    // Verify against the embedded key so tampering is still detected.
                    let pk: [u8; 32] = B64
                        .decode(&sig.public_key)
                        .ok()
                        .and_then(|b| b.try_into().ok())
                        .ok_or_else(|| Error::Signature("bad embedded public key".into()))?;
                    let pk = VerifyingKey::from_bytes(&pk).map_err(|e| Error::Signature(e.to_string()))?;
                    if key_id(&pk) != sig.key_id {
                        return Err(Error::Signature("embedded key does not match key_id".into()));
                    }
                    pk.verify_strict(&message(package.digest()), &dsig)
                        .map_err(|_| Error::Signature(format!("INVALID signature from {}", sig.key_id)))?;
                    v.untrusted_signers.push(sig.key_id.clone());
                }
            }
        }
        Ok(v)
    }
}

/// Verify and apply policy.
pub fn verify_with_policy(verifier: &dyn Verifier, package: &Package, policy: VerifyPolicy) -> Result<Verification> {
    let v = verifier.verify(package)?;
    if policy == VerifyPolicy::RequireTrusted && !v.is_trusted() {
        return Err(Error::Untrusted(format!(
            "{} has no valid signature from a trusted key (untrusted signers: {:?})",
            package.manifest().package_ref(),
            v.untrusted_signers
        )));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {

    /// Gate L-8: scopes that would vouch for other publishers' plugins are flagged.
    #[test]
    fn broad_scopes_are_flagged() {
        for broad in [
            "*",
            "*.*",
            "*.*.*",
            "i*",
            "*o*",
            "dev*",
            "io.*",
            "io*.github.*",
            "io.github.*",
            "com.gitlab.*",
            "",
            "index:*",
            "index:",
        ] {
            assert!(scope_is_broad(broad), "{broad:?} should be broad");
        }
        for narrow in
            ["io.github.alice.*", "dev.runewatt.examples.*", "io.github.alice.weather", "com.acme.*", "index:community"]
        {
            assert!(!scope_is_broad(narrow), "{narrow:?} should be accepted");
        }
    }

    use super::*;
    use crate::package::tests::sample;

    #[test]
    fn sign_verify_scope_and_tamper() {
        let key = SecretKeyFile::generate();
        let mut pkg = sample();
        let sig = key.sign(&pkg).unwrap();
        pkg.add_signature(sig);

        // Not trusted yet.
        let empty = TrustStore::default();
        assert!(verify_with_policy(&empty, &pkg, VerifyPolicy::RequireTrusted).is_err());
        assert!(verify_with_policy(&empty, &pkg, VerifyPolicy::AllowUnsigned).is_ok());

        // Trusted & in scope.
        let mut ts = TrustStore::default();
        ts.add(key.trusted_key("alice", vec!["io.github.alice.*".into()]));
        let v = verify_with_policy(&ts, &pkg, VerifyPolicy::RequireTrusted).unwrap();
        assert_eq!(v.trusted_signers.len(), 1);

        // Out of scope.
        let mut ts2 = TrustStore::default();
        ts2.add(key.trusted_key("alice", vec!["io.github.bob.*".into()]));
        assert!(verify_with_policy(&ts2, &pkg, VerifyPolicy::RequireTrusted).is_err());

        // Survives serialization.
        let bytes = pkg.to_bytes().unwrap();
        let pkg2 = Package::from_bytes(&bytes, &Default::default()).unwrap();
        verify_with_policy(&ts, &pkg2, VerifyPolicy::RequireTrusted).unwrap();

        // Trust-file hygiene: key ids are derived, file names can't escape.
        let tmp = tempfile::tempdir().unwrap();
        let mut evil = key.trusted_key("evil", vec!["io.github.alice.*".into()]);
        evil.key_id = "../../escaped".into();
        assert!(TrustStore::write_key(tmp.path(), &evil, false).is_err());
        let wild = key.trusted_key("wild", vec!["*".into()]);
        assert!(TrustStore::write_key(tmp.path(), &wild, false).is_err());
        let p = TrustStore::write_key(tmp.path(), &key.trusted_key("alice", vec!["io.github.alice.*".into()]), false)
            .unwrap();
        assert_eq!(p.parent().unwrap(), tmp.path());
        assert_eq!(TrustStore::load_dir(tmp.path()).unwrap().keys.len(), 1);
        std::fs::write(tmp.path().join("bad.pub.json"), serde_json::to_vec(&evil).unwrap()).unwrap();
        assert!(TrustStore::load_dir(tmp.path()).is_err());

        // Forged signature for another digest.
        let mut forged = pkg2.clone();
        let mut s = forged.signatures()[0].clone();
        s.signature = B64.encode([7u8; 64]);
        forged.add_signature(s);
        assert!(ts.verify(&forged).is_err());
    }
}
