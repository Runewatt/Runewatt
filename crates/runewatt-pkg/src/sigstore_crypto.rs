//! Sigstore's signature checks in pure Rust (RustCrypto), in place of its default aws-lc
//! backend, a C library. Verify-only: Runewatt never signs with Sigstore.
//!
//! Covers what the public-good Sigstore trust root and GitHub's attestations use: ECDSA P-256
//! and P-384 (with SHA-256 or SHA-384) and Ed25519, plus SHA-256/384/512 digests. RSA, P-521 and
//! ML-DSA are refused as unsupported, so a bundle that needs them fails closed.

use sigstore_verify::crypto::{CryptoProvider, Error, HashContext, Result, SigningScheme};
use sigstore_verify::types::HashAlgorithm;

#[derive(Debug)]
struct RustCrypto;

static PROVIDER: RustCrypto = RustCrypto;

/// Make this the provider sigstore uses. Idempotent; the first install wins, and nothing else
/// in Runewatt installs one.
pub(crate) fn install() {
    let _ = sigstore_verify::crypto::install_default_provider(&PROVIDER);
}

struct Hasher<D>(D);

impl<D: sha2::Digest + Send> HashContext for Hasher<D> {
    fn update(&mut self, data: &[u8]) {
        sha2::Digest::update(&mut self.0, data);
    }
    fn finalize(self: Box<Self>) -> Vec<u8> {
        self.0.finalize().to_vec()
    }
}

fn unsupported(scheme: SigningScheme) -> Error {
    Error::UnsupportedAlgorithm(format!("{scheme:?} signatures are not supported"))
}

fn bad() -> Error {
    Error::Verification("signature does not verify".into())
}

fn digest(scheme: SigningScheme, data: &[u8]) -> Result<Vec<u8>> {
    use sha2::Digest;
    Ok(match scheme {
        SigningScheme::EcdsaP256Sha256 | SigningScheme::EcdsaP384Sha256 => sha2::Sha256::digest(data).to_vec(),
        SigningScheme::EcdsaP256Sha384 | SigningScheme::EcdsaP384Sha384 => sha2::Sha384::digest(data).to_vec(),
        other => return Err(unsupported(other)),
    })
}

/// ECDSA over a digest: an uncompressed SEC1 key and an ASN.1 DER signature.
fn ecdsa_prehashed(scheme: SigningScheme, key: &[u8], digest: &[u8], signature: &[u8]) -> Result<()> {
    use p256::ecdsa::signature::hazmat::PrehashVerifier;
    match scheme {
        SigningScheme::EcdsaP256Sha256 | SigningScheme::EcdsaP256Sha384 => {
            let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(key).map_err(|_| bad())?;
            let sig = p256::ecdsa::Signature::from_der(signature).map_err(|_| bad())?;
            key.verify_prehash(digest, &sig).map_err(|_| bad())
        }
        SigningScheme::EcdsaP384Sha256 | SigningScheme::EcdsaP384Sha384 => {
            let key = p384::ecdsa::VerifyingKey::from_sec1_bytes(key).map_err(|_| bad())?;
            let sig = p384::ecdsa::Signature::from_der(signature).map_err(|_| bad())?;
            key.verify_prehash(digest, &sig).map_err(|_| bad())
        }
        other => Err(unsupported(other)),
    }
}

impl CryptoProvider for RustCrypto {
    fn hash(&self, algorithm: HashAlgorithm) -> Result<Box<dyn HashContext>> {
        Ok(match algorithm {
            HashAlgorithm::Sha2256 => Box::new(Hasher(<sha2::Sha256 as sha2::Digest>::new())),
            HashAlgorithm::Sha2384 => Box::new(Hasher(<sha2::Sha384 as sha2::Digest>::new())),
            HashAlgorithm::Sha2512 => Box::new(Hasher(<sha2::Sha512 as sha2::Digest>::new())),
            other => return Err(Error::UnsupportedAlgorithm(format!("cannot compute {other} digests"))),
        })
    }

    fn verify_raw(&self, scheme: SigningScheme, key: &[u8], data: &[u8], signature: &[u8]) -> Result<()> {
        if scheme == SigningScheme::Ed25519 {
            let key: [u8; 32] = key.try_into().map_err(|_| bad())?;
            let key = ed25519_dalek::VerifyingKey::from_bytes(&key).map_err(|_| bad())?;
            let sig = ed25519_dalek::Signature::from_slice(signature).map_err(|_| bad())?;
            return key.verify_strict(data, &sig).map_err(|_| bad());
        }
        ecdsa_prehashed(scheme, key, &digest(scheme, data)?, signature)
    }

    fn verify_prehashed(&self, scheme: SigningScheme, key: &[u8], digest: &[u8], signature: &[u8]) -> Result<()> {
        ecdsa_prehashed(scheme, key, digest, signature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Signer;

    #[test]
    fn verifies_ecdsa_and_refuses_tampering() {
        let sk = p256::ecdsa::SigningKey::from_slice(&[7u8; 32]).unwrap();
        let pk = sk.verifying_key().to_sec1_point(false);
        let sig: p256::ecdsa::Signature = sk.sign(b"hello");
        let der = sig.to_der();
        PROVIDER.verify_raw(SigningScheme::EcdsaP256Sha256, pk.as_bytes(), b"hello", der.as_bytes()).unwrap();
        assert!(PROVIDER.verify_raw(SigningScheme::EcdsaP256Sha256, pk.as_bytes(), b"hellO", der.as_bytes()).is_err());
        let d = digest(SigningScheme::EcdsaP256Sha256, b"hello").unwrap();
        PROVIDER.verify_prehashed(SigningScheme::EcdsaP256Sha256, pk.as_bytes(), &d, der.as_bytes()).unwrap();
        assert!(PROVIDER.verify_raw(SigningScheme::EcdsaP384Sha384, pk.as_bytes(), b"hello", der.as_bytes()).is_err());
    }

    #[test]
    fn refuses_schemes_it_does_not_implement() {
        let e = PROVIDER.verify_raw(SigningScheme::RsaPkcs1Sha256, &[], b"", &[]).unwrap_err();
        assert!(matches!(e, Error::UnsupportedAlgorithm(_)));
    }

    #[test]
    fn hashes_match_known_vectors() {
        assert_eq!(
            hex::encode(PROVIDER.sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
