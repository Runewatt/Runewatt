//! Device attestation: is this a certified product, and is it the device on
//! the other end of this PASE session?
//!
//! Follows the Matter Core specification, section 6.2.3 (Device Attestation
//! Procedure) and 6.3 (Certification Declaration). Commissioning refuses a
//! device unless every check below passes; there is no switch to skip them.
//!
//! 1. The DAC and PAI parse with the Matter certificate profile, and the PAA
//!    named by the PAI's authority key id is in the trust store.
//! 2. DAC -> PAI -> PAA: each authority key id matches its issuer's subject
//!    key id, and each signature verifies with the issuer's public key (the
//!    PAA's own signature too).
//! 3. Every certificate is valid at the current wall-clock time.
//! 4. Vendor and product ids agree down the chain.
//! 5. The attestation signature over `elements || attestation challenge`
//!    verifies with the DAC key, which binds the evidence to this PASE session,
//!    and the elements echo our nonce.
//! 6. The Certification Declaration is signed by a CSA key and matches the
//!    device's BasicInformation vendor and product ids and its chain.
//!
//! Not checked: revocation (the spec leaves revocation lists optional, and
//! there is no distributed-ledger client here), and firmware information.
use core::fmt;
use rs_matter::attest::cd::{CertificationElements, CertificationType, DeviceInfoForAttestation};
use rs_matter::attest::trust_store::{AttestationTrustStore, KeyId};
use rs_matter::cert::der_utils::ecdsa_der_to_raw;
use rs_matter::cert::x509::cert::{DacCert, PaaCert, PaiCert};
use rs_matter::crypto::{CanonPkcPublicKeyRef, CanonPkcSignatureRef, Crypto, PublicKey};
use rs_matter::tlv::{FromTLV, OctetStr, TLVElement};

/// Why a device was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// A certificate or the attestation elements do not parse.
    Malformed,
    /// The PAI's issuer is not in the trust store.
    UntrustedRoot,
    /// A certificate is not signed by its issuer, or the key ids do not chain.
    BrokenChain,
    /// A certificate is not valid at the current time.
    Expired,
    /// Vendor or product ids disagree down the chain.
    IdMismatch,
    /// The attestation signature does not verify with the DAC key.
    BadSignature,
    /// The device did not echo the nonce we sent.
    NonceMismatch,
    /// The Certification Declaration is not signed by a trusted key or does
    /// not match the device.
    Declaration,
    /// Development material (a test vendor id or a development CD) where
    /// only production devices are accepted.
    TestDevice,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "the device's attestation data does not parse",
            Self::UntrustedRoot => "the device's attestation authority is not trusted",
            Self::BrokenChain => "the device's certificate chain does not verify",
            Self::Expired => "a certificate in the device's chain is not valid now",
            Self::IdMismatch => "vendor or product ids disagree in the device's chain",
            Self::BadSignature => "the device's attestation signature does not verify",
            Self::NonceMismatch => "the device did not answer our attestation nonce",
            Self::Declaration => "the device's certification declaration is not valid for it",
            Self::TestDevice => "the device carries development credentials, not production ones",
        })
    }
}

/// What the device sent and what we know about the session.
pub struct Evidence<'a> {
    pub dac: &'a [u8],
    pub pai: &'a [u8],
    /// `AttestationResponse.AttestationElements`.
    pub elements: &'a [u8],
    /// `AttestationResponse.AttestationSignature`, raw `r || s`.
    pub signature: &'a [u8],
    pub nonce: &'a [u8; 32],
    /// The PASE session's attestation challenge.
    pub challenge: &'a [u8],
    /// BasicInformation VendorID and ProductID, read over the same session.
    pub vendor_id: u16,
    pub product_id: u16,
    /// Seconds since the Unix epoch.
    pub now_unix: u64,
}

/// Trust anchors: PAA certificates (DER), and whether development material
/// is acceptable.
pub struct Trust<'a> {
    pub paas: &'a [&'a [u8]],
    /// Accept development material: CDs signed by the published test key,
    /// CDs of certification type "development and test", and the test vendor
    /// ids 0xFFF1 to 0xFFF4. Production code passes `false`; only this crate's
    /// tests use `true`.
    pub development: bool,
}

/// Vendor ids the Matter specification reserves for testing.
const TEST_VENDOR_IDS: core::ops::RangeInclusive<u16> = 0xFFF1..=0xFFF4;

/// An attested device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attested {
    pub vendor_id: u16,
    pub product_id: u16,
    /// The DAC public key, which also signs the operational CSR.
    pub dac_public_key: [u8; 65],
}

/// Verify the device; see the module docs for what that means.
pub fn verify<C: Crypto>(crypto: C, trust: &Trust<'_>, ev: &Evidence<'_>) -> Result<Attested, Refused> {
    let dac = DacCert::new(ev.dac).map_err(|_| Refused::Malformed)?;
    let pai = PaiCert::new(ev.pai).map_err(|_| Refused::Malformed)?;

    // 1. Find the PAA.
    let pai_akid: KeyId = pai.authority_key_id().ok().and_then(|k| k.try_into().ok()).ok_or(Refused::Malformed)?;
    let paa_der = trust.paas.paa(&pai_akid).map_err(|_| Refused::UntrustedRoot)?;
    let paa = PaaCert::new(paa_der).map_err(|_| Refused::Malformed)?;

    // 2. Key ids and signatures.
    if parsed(dac.authority_key_id())? != parsed(pai.subject_key_id())? {
        return Err(Refused::BrokenChain);
    }
    let paa_key = parsed(paa.public_key())?;
    let pai_key = parsed(pai.public_key())?;
    signed_by(&crypto, paa_der, paa_key)?;
    signed_by(&crypto, ev.pai, paa_key)?;
    signed_by(&crypto, ev.dac, pai_key)?;

    // 3. Validity now.
    for valid in [dac.is_valid_at(ev.now_unix), pai.is_valid_at(ev.now_unix), paa.is_valid_at(ev.now_unix)] {
        if !valid.map_err(|_| Refused::Malformed)? {
            return Err(Refused::Expired);
        }
    }

    // 4. Ids down the chain.
    let dac_vid = dac.vendor_id().map_err(|_| Refused::IdMismatch)?;
    let dac_pid = dac.product_id().map_err(|_| Refused::IdMismatch)?;
    let pai_vid = pai.vendor_id().map_err(|_| Refused::IdMismatch)?;
    let pai_pid = pai.product_id().ok();
    if dac_vid != pai_vid
        || paa.vendor_id().is_ok_and(|paa_vid| paa_vid != pai_vid)
        || pai_pid.is_some_and(|pid| pid != dac_pid)
    {
        return Err(Refused::IdMismatch);
    }

    // 5. The evidence belongs to this session.
    let dac_public_key: [u8; 65] = parsed(dac.public_key())?.try_into().map_err(|_| Refused::Malformed)?;
    verify_raw(&crypto, &dac_public_key, &[ev.elements, ev.challenge], ev.signature)?;
    let root = TLVElement::new(ev.elements).structure().map_err(|_| Refused::Malformed)?;
    let field = |tag| root.ctx(tag).and_then(|e| OctetStr::from_tlv(&e)).map(|s| s.0).map_err(|_| Refused::Malformed);
    if field(2)? != ev.nonce {
        return Err(Refused::NonceMismatch);
    }
    let cd = field(1)?;

    // 6. The Certification Declaration.
    let paa_skid: KeyId = parsed(paa.subject_key_id())?.try_into().map_err(|_| Refused::Malformed)?;
    if !trust.development && [ev.vendor_id, dac_vid, pai_vid].iter().any(|v| TEST_VENDOR_IDS.contains(v)) {
        return Err(Refused::TestDevice);
    }
    let cd = CertificationElements::verify(&crypto, cd, trust.development).map_err(|_| Refused::Declaration)?;
    if !trust.development && cd.certification_type == CertificationType::DevelopmentAndTest {
        return Err(Refused::TestDevice);
    }
    cd.validate(&DeviceInfoForAttestation {
        vendor_id: ev.vendor_id,
        product_id: ev.product_id,
        dac_vendor_id: dac_vid,
        dac_product_id: dac_pid,
        pai_vendor_id: pai_vid,
        pai_product_id: pai_pid.unwrap_or(0),
        paa_skid,
    })
    .map_err(|_| Refused::Declaration)?;

    Ok(Attested { vendor_id: ev.vendor_id, product_id: ev.product_id, dac_public_key })
}

/// Verify the device's signature over `NOCSRElements || attestation challenge`
/// (Matter Core spec, 11.18.6.6 CSRResponse), so the operational key really
/// comes from the attested device.
pub fn verify_csr_signature<C: Crypto>(
    crypto: C,
    attested: &Attested,
    nocsr_elements: &[u8],
    challenge: &[u8],
    signature: &[u8],
) -> Result<(), Refused> {
    verify_raw(&crypto, &attested.dac_public_key, &[nocsr_elements, challenge], signature)
}

fn verify_raw<C: Crypto>(crypto: &C, key: &[u8], parts: &[&[u8]], signature: &[u8]) -> Result<(), Refused> {
    let signature: &[u8; 64] = signature.try_into().map_err(|_| Refused::BadSignature)?;
    let message = parts.concat();
    let key = CanonPkcPublicKeyRef::try_new(key).map_err(|_| Refused::Malformed)?;
    let key = crypto.pub_key(key).map_err(|_| Refused::Malformed)?;
    match key.verify(&message, CanonPkcSignatureRef::new(signature)) {
        Ok(true) => Ok(()),
        _ => Err(Refused::BadSignature),
    }
}

/// Check an X.509 certificate's ECDSA-with-SHA256 signature against an
/// issuer key. rs-matter parses the certificate fields but does not expose
/// the signed bytes, so the outer `Certificate ::= SEQUENCE { tbsCertificate,
/// signatureAlgorithm, signatureValue }` is split here (RFC 5280, 4.1).
pub(crate) fn signed_by<C: Crypto>(crypto: &C, cert: &[u8], issuer_key: &[u8]) -> Result<(), Refused> {
    let (tbs, signature) = split_certificate(cert).ok_or(Refused::Malformed)?;
    let raw = ecdsa_der_to_raw(signature).map_err(|_| Refused::Malformed)?;
    verify_raw(crypto, issuer_key, &[tbs], &raw).map_err(|e| match e {
        Refused::BadSignature => Refused::BrokenChain,
        e => e,
    })
}

/// A DER element: `(tag, whole element, contents)`.
type Element<'a> = (u8, &'a [u8], &'a [u8]);

/// One DER element and what follows it.
fn der_element(buf: &[u8]) -> Option<(Element<'_>, &[u8])> {
    let (&tag, rest) = buf.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (len, rest) = if first < 0x80 {
        (first as usize, rest)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 2 || rest.len() < n {
            return None;
        }
        let len = rest[..n].iter().fold(0usize, |acc, &b| (acc << 8) | b as usize);
        (len, &rest[n..])
    };
    if rest.len() < len {
        return None;
    }
    let header = buf.len() - rest.len();
    Some(((tag, &buf[..header + len], &rest[..len]), &rest[len..]))
}

fn parsed<T, E>(r: Result<T, E>) -> Result<T, Refused> {
    r.map_err(|_| Refused::Malformed)
}

/// `(tbsCertificate as signed, DER ECDSA signature)`.
fn split_certificate(cert: &[u8]) -> Option<(&[u8], &[u8])> {
    let ((0x30, _, body), trailing) = der_element(cert)? else { return None };
    if !trailing.is_empty() {
        return None;
    }
    let ((0x30, tbs, _), rest) = der_element(body)? else { return None };
    let ((0x30, _, _), rest) = der_element(rest)? else { return None };
    let ((0x03, _, bits), rest) = der_element(rest)? else { return None };
    let (&0, signature) = bits.split_first()? else { return None };
    rest.is_empty().then_some((tbs, signature))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rs_matter::attest::DeviceAttestation;
    use rs_matter::crypto::{CanonPkcSignature, SigningSecretKey, test_only_crypto};
    use rs_matter::dm::devices::test::TEST_DEV_ATT;
    use rs_matter::tlv::{TLVTag, TLVWrite};
    use rs_matter::utils::storage::WriteBuf;

    /// connectedhomeip `credentials/development/paa-root-certs` (Apache-2.0),
    /// as vendored by rs-matter 0.5.1 for its own tests. Test-only roots.
    pub const TEST_PAAS: &[&[u8]] = &[
        include_bytes!("../tests/fixtures/Chip-Test-PAA-FFF1-Cert.der"),
        include_bytes!("../tests/fixtures/Chip-Test-PAA-NoVID-Cert.der"),
    ];
    pub const TEST_TRUST: Trust<'static> = Trust { paas: TEST_PAAS, development: true };
    /// 2027-01-01, inside the test chain's validity.
    pub const NOW: u64 = 1_798_761_600;

    /// What the rs-matter test device (vendor 0xFFF1, product 0x8001) answers.
    fn elements(nonce: &[u8; 32], cd: &[u8]) -> Vec<u8> {
        let mut buf = vec![0u8; 1024];
        let mut wb = WriteBuf::new(&mut buf);
        wb.start_struct(&TLVTag::Anonymous).unwrap();
        wb.str(&TLVTag::Context(1), cd).unwrap();
        wb.str(&TLVTag::Context(2), nonce).unwrap();
        wb.u32(&TLVTag::Context(3), 0).unwrap();
        wb.end_container().unwrap();
        let len = wb.get_tail();
        buf.truncate(len);
        buf
    }

    fn sign(parts: &[&[u8]]) -> [u8; 64] {
        let crypto = test_only_crypto();
        let key = crypto.secret_key(TEST_DEV_ATT.dac_priv_key()).unwrap();
        let mut sig = CanonPkcSignature::new();
        key.sign(&parts.concat(), &mut sig).unwrap();
        *sig.access()
    }

    struct Case {
        dac: Vec<u8>,
        pai: Vec<u8>,
        elements: Vec<u8>,
        signature: Vec<u8>,
        nonce: [u8; 32],
        challenge: [u8; 16],
        vendor_id: u16,
        product_id: u16,
        now: u64,
    }

    impl Case {
        fn good() -> Self {
            let nonce = [7u8; 32];
            let challenge = [9u8; 16];
            let elements = elements(&nonce, TEST_DEV_ATT.cert_declaration());
            let signature = sign(&[&elements, &challenge]).to_vec();
            Self {
                dac: TEST_DEV_ATT.dac().to_vec(),
                pai: TEST_DEV_ATT.pai().to_vec(),
                elements,
                signature,
                nonce,
                challenge,
                vendor_id: 0xFFF1,
                product_id: 0x8001,
                now: NOW,
            }
        }

        fn check(&self, trust: &Trust<'_>) -> Result<Attested, Refused> {
            verify(
                test_only_crypto(),
                trust,
                &Evidence {
                    dac: &self.dac,
                    pai: &self.pai,
                    elements: &self.elements,
                    signature: &self.signature,
                    nonce: &self.nonce,
                    challenge: &self.challenge,
                    vendor_id: self.vendor_id,
                    product_id: self.product_id,
                    now_unix: self.now,
                },
            )
        }
    }

    #[test]
    fn the_rs_matter_test_device_attests_against_the_test_roots() {
        let attested = Case::good().check(&TEST_TRUST).unwrap();
        assert_eq!((attested.vendor_id, attested.product_id), (0xFFF1, 0x8001));
        assert_eq!(&attested.dac_public_key[..], TEST_DEV_ATT.dac_pub_key().access());
    }

    #[test]
    fn production_trust_refuses_test_devices() {
        let case = Case::good();
        // No test roots: the PAA is unknown.
        let none = Trust { paas: &[], development: false };
        assert_eq!(case.check(&none), Err(Refused::UntrustedRoot));
        // Even with its root trusted, the test vendor id is refused. (This
        // test device's CD is signed by a CSA production key, so the CD key
        // alone would not stop it.)
        let roots_only = Trust { paas: TEST_PAAS, development: false };
        assert_eq!(case.check(&roots_only), Err(Refused::TestDevice));
        // The shipped production roots do not include the test PAA.
        let production = Trust { paas: crate::paa::PRODUCTION_PAAS, development: false };
        assert_eq!(case.check(&production), Err(Refused::UntrustedRoot));
    }

    #[test]
    fn each_tampered_input_is_refused() {
        let mut c = Case::good();
        c.nonce[0] ^= 1;
        // The signature still covers the old elements, which carry the old nonce.
        assert_eq!(c.check(&TEST_TRUST), Err(Refused::NonceMismatch));

        let mut c = Case::good();
        c.challenge[0] ^= 1;
        assert_eq!(c.check(&TEST_TRUST), Err(Refused::BadSignature), "evidence from another session");

        let mut c = Case::good();
        c.signature[10] ^= 1;
        assert_eq!(c.check(&TEST_TRUST), Err(Refused::BadSignature));

        let mut c = Case::good();
        let last = c.dac.len() - 5;
        c.dac[last] ^= 1;
        assert!(matches!(c.check(&TEST_TRUST), Err(Refused::BrokenChain | Refused::Malformed)));

        let mut c = Case::good();
        c.pai = c.dac.clone();
        assert!(c.check(&TEST_TRUST).is_err(), "a DAC is not a PAI");

        let mut c = Case::good();
        c.now = 0;
        assert_eq!(c.check(&TEST_TRUST), Err(Refused::Expired));

        let mut c = Case::good();
        c.product_id = 0x1234;
        assert_eq!(c.check(&TEST_TRUST), Err(Refused::Declaration), "BasicInformation must match the CD");

        let mut c = Case::good();
        c.vendor_id = 0xFFF2;
        assert_eq!(c.check(&TEST_TRUST), Err(Refused::Declaration));
    }

    #[test]
    fn the_csr_must_be_signed_by_the_attested_dac() {
        let attested = Case::good().check(&TEST_TRUST).unwrap();
        let nocsr = b"nocsr elements";
        let challenge = [3u8; 16];
        let sig = sign(&[nocsr, &challenge]);
        verify_csr_signature(test_only_crypto(), &attested, nocsr, &challenge, &sig).unwrap();
        assert_eq!(
            verify_csr_signature(test_only_crypto(), &attested, b"other", &challenge, &sig),
            Err(Refused::BadSignature)
        );
    }

    #[test]
    fn certificates_split_into_signed_bytes_and_signature() {
        let (tbs, sig) = split_certificate(TEST_DEV_ATT.dac()).unwrap();
        assert_eq!(tbs[0], 0x30);
        assert_eq!(sig[0], 0x30);
        assert!(split_certificate(&TEST_DEV_ATT.dac()[..100]).is_none());
        let mut trailing = TEST_DEV_ATT.dac().to_vec();
        trailing.push(0);
        assert!(split_certificate(&trailing).is_none());
    }
}
