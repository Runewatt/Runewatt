//! Per-plugin key storage held by the host (`runewatt:lan/keystore`). Private
//! keys never cross into the guest; TLS client identities are used by the
//! backend during the handshake, and ed25519 keys sign on request.

use crate::net::Identity;
use crate::types::{KeyAlgorithm, LanError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_KEYS: usize = 16;
const MAX_NAME: usize = 128;
const MAX_PEM: usize = 32 * 1024;

/// A host-held key. `key_pem` never crosses into the guest.
#[derive(Clone, Serialize, Deserialize)]
pub struct KeyEntry {
    pub key_pem: String,
    pub public_pem: String,
    pub cert_pem: Option<String>,
    pub shared: bool,
}

impl std::fmt::Debug for KeyEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyEntry")
            .field("public_pem", &self.public_pem)
            .field("has_cert", &self.cert_pem.is_some())
            .field("shared", &self.shared)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Keystore(pub BTreeMap<String, KeyEntry>);

fn internal(e: impl std::fmt::Display) -> LanError {
    LanError::Internal(e.to_string())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn ed25519_seed(key: &str) -> Option<[u8; 32]> {
    let hex = key.strip_prefix("ED25519-SEED:")?;
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

impl std::ops::Index<&str> for Keystore {
    type Output = KeyEntry;
    fn index(&self, name: &str) -> &KeyEntry {
        &self.0[name]
    }
}

impl Keystore {
    pub fn get(&self, name: &str) -> Option<&KeyEntry> {
        self.0.get(name)
    }
    pub fn contains_key(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn entry(&self, name: &str) -> Result<&KeyEntry, LanError> {
        self.0.get(name).ok_or_else(|| LanError::NotFound(format!("keystore entry {name}")))
    }

    fn room_for(&self, name: &str) -> Result<(), LanError> {
        if name.is_empty() || name.len() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(LanError::Invalid("keystore names are 1-128 bytes, no control characters".into()));
        }
        if !self.0.contains_key(name) && self.0.len() >= MAX_KEYS {
            return Err(LanError::LimitExceeded("keystore quota".into()));
        }
        Ok(())
    }

    /// The client identity for a TLS connection.
    pub fn identity(&self, name: Option<&str>) -> Result<Option<Identity>, LanError> {
        let Some(name) = name else { return Ok(None) };
        let e = self.entry(name)?;
        let cert = e
            .cert_pem
            .clone()
            .ok_or_else(|| LanError::Invalid(format!("keystore entry {name} has no certificate yet")))?;
        Ok(Some(Identity { cert_pem: cert, key_pem: e.key_pem.clone() }))
    }

    pub fn generate(&mut self, name: &str, alg: KeyAlgorithm) -> Result<String, LanError> {
        self.room_for(name)?;
        let key_pem = match alg {
            KeyAlgorithm::EcdsaP256 => rcgen::KeyPair::generate().map_err(internal)?.serialize_pem(),
            KeyAlgorithm::Ed25519 => {
                let mut seed = [0u8; 32];
                rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut seed);
                let sk = ed25519_dalek::SigningKey::from_bytes(&seed);
                let public = sk.verifying_key().to_bytes();
                let public_pem = format!("ED25519-PUBLIC:{}", hex(&public));
                self.0.insert(
                    name.to_string(),
                    KeyEntry {
                        key_pem: format!("ED25519-SEED:{}", hex(&seed)),
                        public_pem: public_pem.clone(),
                        cert_pem: None,
                        shared: false,
                    },
                );
                return Ok(public_pem);
            }
            KeyAlgorithm::Rsa2048 => {
                use rsa::pkcs8::EncodePrivateKey;
                let k = rsa::RsaPrivateKey::new(&mut rand::thread_rng(), 2048).map_err(internal)?;
                k.to_pkcs8_pem(rsa::pkcs8::LineEnding::LF).map_err(internal)?.to_string()
            }
        };
        let kp = rcgen::KeyPair::from_pem(&key_pem).map_err(internal)?;
        let public_pem = kp.public_key_pem();
        self.0.insert(
            name.to_string(),
            KeyEntry { key_pem, public_pem: public_pem.clone(), cert_pem: None, shared: false },
        );
        Ok(public_pem)
    }

    pub fn import_shared(&mut self, name: &str, cert_pem: String, key_pem: String) -> Result<(), LanError> {
        if !cert_pem.contains("BEGIN CERTIFICATE") || !key_pem.contains("PRIVATE KEY") {
            return Err(LanError::Invalid("expected a PEM certificate and PEM private key".into()));
        }
        if cert_pem.len() > MAX_PEM || key_pem.len() > MAX_PEM {
            return Err(LanError::LimitExceeded("PEM too large".into()));
        }
        self.room_for(name)?;
        self.0.insert(
            name.to_string(),
            KeyEntry { key_pem, public_pem: String::new(), cert_pem: Some(cert_pem), shared: true },
        );
        Ok(())
    }

    pub fn public_key(&self, name: &str) -> Result<Vec<u8>, LanError> {
        let e = self.entry(name)?;
        if let Some(seed) = ed25519_seed(&e.key_pem) {
            return Ok(ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key().to_bytes().to_vec());
        }
        use rcgen::PublicKeyData;
        let kp = rcgen::KeyPair::from_pem(&e.key_pem).map_err(internal)?;
        Ok(kp.subject_public_key_info())
    }

    pub fn sign(&self, name: &str, message: &[u8]) -> Result<Vec<u8>, LanError> {
        let e = self.entry(name)?;
        let seed = ed25519_seed(&e.key_pem)
            .ok_or_else(|| LanError::Invalid("sign is only available for ed25519 keys".into()))?;
        use ed25519_dalek::Signer;
        Ok(ed25519_dalek::SigningKey::from_bytes(&seed).sign(message).to_bytes().to_vec())
    }

    pub fn certificate_request(&self, name: &str, cn: &str) -> Result<String, LanError> {
        let e = self.entry(name)?;
        if e.shared {
            return Err(LanError::Invalid("shared credentials can't make requests".into()));
        }
        if ed25519_seed(&e.key_pem).is_some() {
            return Err(LanError::Invalid("certificate requests need an ecdsa-p256 or rsa-2048 key".into()));
        }
        let kp = rcgen::KeyPair::from_pem(&e.key_pem).map_err(internal)?;
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).map_err(internal)?;
        params.distinguished_name = rcgen::DistinguishedName::new();
        params.distinguished_name.push(rcgen::DnType::CommonName, cn);
        let csr = params.serialize_request(&kp).map_err(internal)?;
        csr.pem().map_err(internal)
    }

    pub fn set_certificate(&mut self, name: &str, cert_pem: String) -> Result<(), LanError> {
        if cert_pem.len() > MAX_PEM {
            return Err(LanError::LimitExceeded("PEM too large".into()));
        }
        let e = self.0.get_mut(name).ok_or_else(|| LanError::NotFound(format!("keystore entry {name}")))?;
        if ed25519_seed(&e.key_pem).is_some() {
            return Err(LanError::Invalid("certificates need an ecdsa-p256 or rsa-2048 key".into()));
        }
        // The certificate must actually be for this key.
        use rcgen::PublicKeyData;
        use rustls_pki_types::pem::PemObject;
        let der = rustls_pki_types::CertificateDer::from_pem_slice(cert_pem.as_bytes())
            .map_err(|_| LanError::Invalid("not a PEM certificate".into()))?;
        let (_, cert) = x509_parser::parse_x509_certificate(der.as_ref())
            .map_err(|_| LanError::Invalid("unparseable certificate".into()))?;
        let kp = rcgen::KeyPair::from_pem(&e.key_pem).map_err(internal)?;
        if cert.public_key().subject_public_key.data.as_ref() != kp.der_bytes() {
            return Err(LanError::Invalid("certificate does not match the key".into()));
        }
        e.cert_pem = Some(cert_pem);
        Ok(())
    }

    pub fn certificate(&self, name: &str) -> Option<String> {
        self.0.get(name).and_then(|e| e.cert_pem.clone())
    }

    pub fn delete(&mut self, name: &str) {
        self.0.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_sign_and_quota() {
        let mut k = Keystore::default();
        let pubpem = k.generate("id", KeyAlgorithm::Ed25519).unwrap();
        assert!(pubpem.starts_with("ED25519-PUBLIC:"));
        let pk = k.public_key("id").unwrap();
        let sig = k.sign("id", b"hello").unwrap();
        use ed25519_dalek::Verifier;
        let vk = ed25519_dalek::VerifyingKey::from_bytes(&pk.try_into().unwrap()).unwrap();
        vk.verify(b"hello", &ed25519_dalek::Signature::from_slice(&sig).unwrap()).unwrap();
        for i in 1..MAX_KEYS {
            k.generate(&format!("k{i}"), KeyAlgorithm::Ed25519).unwrap();
        }
        assert!(matches!(k.generate("one-more", KeyAlgorithm::Ed25519), Err(LanError::LimitExceeded(_))));
        assert!(k.generate("id", KeyAlgorithm::Ed25519).is_ok(), "replacing is fine at quota");
    }

    #[test]
    fn ecdsa_csr_and_cert_match() {
        let mut k = Keystore::default();
        k.generate("c", KeyAlgorithm::EcdsaP256).unwrap();
        assert!(k.certificate_request("c", "runewatt").unwrap().contains("CERTIFICATE REQUEST"));
        let other = rcgen::KeyPair::generate().unwrap();
        let cert = rcgen::CertificateParams::new(vec!["x".into()]).unwrap().self_signed(&other).unwrap();
        assert!(k.set_certificate("c", cert.pem()).is_err());
        let mine = rcgen::KeyPair::from_pem(&k.get("c").unwrap().key_pem).unwrap();
        let cert = rcgen::CertificateParams::new(vec!["x".into()]).unwrap().self_signed(&mine).unwrap();
        k.set_certificate("c", cert.pem()).unwrap();
        assert!(k.identity(Some("c")).unwrap().is_some());
    }
}
