//! Web Push (docs/notifications.md): what it takes to send a notification to a browser that
//! subscribed, without any outside library.
//!
//! - The message is encrypted for that one browser (RFC 8291, `aes128gcm` from RFC 8188): an
//!   ECDH agreement with the browser's P-256 key, HKDF-SHA256 with its auth secret, AES-128-GCM.
//!   The push service only ever sees ciphertext.
//! - The request is signed with the server's own P-256 key (VAPID, RFC 8292): an ES256 JWT for
//!   the push service's origin. Browsers only accept pushes signed by the key they subscribed
//!   with, so nobody else can send to them.
//! - Endpoints are only ever the browser makers' push services ([`PUSH_SERVICES`]): a
//!   subscription can't point the server at a host of someone's choosing.
//!
//! This module only builds requests ([`PushRequest`]); the server sends them.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use ring::{aead, agreement, hkdf};

/// The push services browsers use, as host suffixes: Chrome, Edge (on Android and elsewhere),
/// Firefox, Safari and Windows. Anything else is refused.
pub const PUSH_SERVICES: &[(&str, &str)] = &[
    ("fcm.googleapis.com", "Google"),
    ("android.googleapis.com", "Google"),
    ("push.services.mozilla.com", "Mozilla"),
    ("push.apple.com", "Apple"),
    ("notify.windows.com", "Microsoft"),
];

/// The longest endpoint accepted.
pub const MAX_ENDPOINT: usize = 2048;
/// The most a message (its JSON) may be: push services take 4096 bytes, encryption adds 103.
pub const MAX_PAYLOAD: usize = 3072;
/// Who's sending, for the push services (VAPID's `sub`): they want a way to reach the sender
/// when something's wrong, and Runewatt's own page is the one thing every server shares.
pub const SUBJECT: &str = "https://github.com/Runewatt/Runewatt";
/// How long a push service keeps a message for a device that's off, in seconds.
pub const TTL: u32 = 24 * 60 * 60;
/// How long a VAPID signature is good for (push services take up to a day).
const JWT_LIFETIME: i64 = 12 * 60 * 60;
const RECORD_SIZE: u32 = 4096;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PushError {
    #[error("{0}")]
    Invalid(String),
    #[error("encryption failed")]
    Crypto,
}

impl From<ring::error::Unspecified> for PushError {
    fn from(_: ring::error::Unspecified) -> Self {
        PushError::Crypto
    }
}

/// The server's VAPID key: P-256, kept as PKCS#8.
pub struct VapidKey {
    pair: EcdsaKeyPair,
    pkcs8: Vec<u8>,
}

impl VapidKey {
    pub fn generate() -> Result<Self, PushError> {
        let rng = SystemRandom::new();
        let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)?;
        Self::from_pkcs8(doc.as_ref())
    }

    pub fn from_pkcs8(pkcs8: &[u8]) -> Result<Self, PushError> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8, &SystemRandom::new())
            .map_err(|_| PushError::Invalid("not a P-256 key".into()))?;
        Ok(Self { pair, pkcs8: pkcs8.to_vec() })
    }

    pub fn pkcs8(&self) -> &[u8] {
        &self.pkcs8
    }

    /// The public key as browsers want it (`applicationServerKey`): the uncompressed point, base64url.
    pub fn public_key(&self) -> String {
        B64.encode(self.pair.public_key().as_ref())
    }

    /// The ES256 JWT that says this server sent a push to `audience` (the push service's origin).
    pub fn jwt(&self, audience: &str, now: i64) -> Result<String, PushError> {
        let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = serde_json::json!({ "aud": audience, "exp": now + JWT_LIFETIME, "sub": SUBJECT });
        let signing_input = format!("{header}.{}", B64.encode(claims.to_string()));
        let sig = self.pair.sign(&SystemRandom::new(), signing_input.as_bytes())?;
        Ok(format!("{signing_input}.{}", B64.encode(sig.as_ref())))
    }
}

/// A push service endpoint, checked: https, one of [`PUSH_SERVICES`], no user, no odd port.
/// Answers its origin (the JWT's audience) and who runs it.
pub fn check_endpoint(endpoint: &str) -> Result<(String, &'static str), PushError> {
    let bad = |why: &str| PushError::Invalid(format!("that push address {why}"));
    if endpoint.len() > MAX_ENDPOINT {
        return Err(bad("is too long"));
    }
    let rest = endpoint.strip_prefix("https://").ok_or_else(|| bad("isn't https"))?;
    // Web addresses also end the host at a backslash, and percent signs in it are decoded, so the host
    // is plain letters, digits, dots and dashes, as a push service's is.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if endpoint.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        || !authority.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
    {
        return Err(bad("isn't a plain web address"));
    }
    let host = match authority.rsplit_once(':') {
        Some((h, "443")) => h,
        Some(_) => return Err(bad("uses an unexpected port")),
        None => authority,
    }
    .to_ascii_lowercase();
    let service = PUSH_SERVICES
        .iter()
        .find(|(suffix, _)| host == *suffix || host.ends_with(&format!(".{suffix}")))
        .map(|(_, who)| *who)
        .ok_or_else(|| bad("isn't a browser's push service"))?;
    Ok((format!("https://{host}"), service))
}

/// A browser's subscription keys, checked: its P-256 public key (65 bytes, uncompressed) and
/// its 16-byte auth secret, both base64url as `PushSubscription.toJSON()` gives them.
pub fn check_keys(p256dh: &str, auth: &str) -> Result<(Vec<u8>, Vec<u8>), PushError> {
    let decode = |s: &str| B64.decode(s.trim_end_matches('=')).ok();
    let key = decode(p256dh).filter(|k| k.len() == 65 && k[0] == 4);
    let secret = decode(auth).filter(|a| a.len() == 16);
    match (key, secret) {
        (Some(k), Some(a)) => Ok((k, a)),
        _ => Err(PushError::Invalid("the browser's subscription keys aren't right".into())),
    }
}

/// An HTTP request to a push service, ready to send.
#[derive(Debug, Clone)]
pub struct PushRequest {
    pub endpoint: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

/// The request that delivers `payload` to one subscription.
pub fn request(
    key: &VapidKey,
    endpoint: &str,
    p256dh: &[u8],
    auth: &[u8],
    payload: &[u8],
    now: i64,
) -> Result<PushRequest, PushError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(PushError::Invalid(format!("a notification can be at most {MAX_PAYLOAD} bytes")));
    }
    let (audience, _) = check_endpoint(endpoint)?;
    let body = encrypt(p256dh, auth, payload)?;
    let jwt = key.jwt(&audience, now)?;
    Ok(PushRequest {
        endpoint: endpoint.to_string(),
        headers: vec![
            ("authorization", format!("vapid t={jwt}, k={}", key.public_key())),
            ("content-encoding", "aes128gcm".into()),
            ("content-type", "application/octet-stream".into()),
            ("ttl", TTL.to_string()),
            ("urgency", "normal".into()),
        ],
        body,
    })
}

struct Len(usize);
impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8], len: usize) -> Result<Vec<u8>, PushError> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(ikm);
    let mut out = vec![0; len];
    prk.expand(&[info], Len(len))?.fill(&mut out)?;
    Ok(out)
}

/// RFC 8291's keys from an ECDH secret: the content key and nonce.
fn keys(
    ecdh: &[u8],
    auth: &[u8],
    ua_public: &[u8],
    as_public: &[u8],
    salt: &[u8],
) -> Result<(Vec<u8>, Vec<u8>), PushError> {
    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public);
    let ikm = hkdf(auth, ecdh, &key_info, 32)?;
    Ok((hkdf(salt, &ikm, b"Content-Encoding: aes128gcm\0", 16)?, hkdf(salt, &ikm, b"Content-Encoding: nonce\0", 12)?))
}

/// `payload` encrypted for the browser with public key `ua_public` and auth secret `auth`, as
/// one `aes128gcm` record with its header (salt, record size, the server's one-time key).
pub fn encrypt(ua_public: &[u8], auth: &[u8], payload: &[u8]) -> Result<Vec<u8>, PushError> {
    if ua_public.len() != 65 || auth.len() != 16 {
        return Err(PushError::Invalid("the browser's subscription keys aren't right".into()));
    }
    let rng = SystemRandom::new();
    let mine = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng)?;
    let as_public = mine.compute_public_key()?.as_ref().to_vec();
    let theirs = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, ua_public);
    let ecdh = agreement::agree_ephemeral(mine, &theirs, <[u8]>::to_vec)?;
    let mut salt = [0u8; 16];
    rng.fill(&mut salt)?;
    let (cek, nonce) = keys(&ecdh, auth, ua_public, &as_public, &salt)?;

    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek)?);
    let mut record = payload.to_vec();
    record.push(2); // the last (and only) record, no padding
    let nonce = aead::Nonce::try_assume_unique_for_key(&nonce)?;
    key.seal_in_place_append_tag(nonce, aead::Aad::empty(), &mut record)?;

    let mut out = Vec::with_capacity(86 + record.len());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    out.push(as_public.len() as u8);
    out.extend_from_slice(&as_public);
    out.extend_from_slice(&record);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};

    /// A pretend browser: its key pair, used once to read one message.
    struct Browser {
        private: agreement::EphemeralPrivateKey,
        public: Vec<u8>,
        auth: [u8; 16],
    }

    fn browser() -> Browser {
        let rng = SystemRandom::new();
        let private = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let public = private.compute_public_key().unwrap().as_ref().to_vec();
        let mut auth = [0u8; 16];
        rng.fill(&mut auth).unwrap();
        Browser { private, public, auth }
    }

    /// What the browser does with a push: RFC 8291 from the other side.
    fn decrypt(b: Browser, body: &[u8]) -> Vec<u8> {
        let (salt, rest) = body.split_at(16);
        let rs = u32::from_be_bytes(rest[..4].try_into().unwrap());
        assert_eq!(rs, 4096);
        let idlen = rest[4] as usize;
        let as_public = &rest[5..5 + idlen];
        let mut record = rest[5 + idlen..].to_vec();
        let theirs = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, as_public);
        let ecdh = agreement::agree_ephemeral(b.private, &theirs, <[u8]>::to_vec).unwrap();
        let (cek, nonce) = keys(&ecdh, &b.auth, &b.public, as_public, salt).unwrap();
        let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).unwrap());
        let plain = key
            .open_in_place(aead::Nonce::try_assume_unique_for_key(&nonce).unwrap(), aead::Aad::empty(), &mut record)
            .unwrap();
        assert_eq!(plain.last(), Some(&2), "one last record");
        plain[..plain.len() - 1].to_vec()
    }

    #[test]
    fn only_the_browser_it_was_for_can_read_a_message() {
        let b = browser();
        let body = encrypt(&b.public, &b.auth, b"When I grow up, I want to be a watermelon").unwrap();
        assert_eq!(body.len(), 16 + 4 + 1 + 65 + 41 + 1 + 16);
        let other = browser();
        let again = encrypt(&b.public, &b.auth, b"When I grow up, I want to be a watermelon").unwrap();
        assert_ne!(body, again, "each message has its own key and salt");
        assert_eq!(decrypt(b, &body), b"When I grow up, I want to be a watermelon");
        // Someone else's key and secret can't open it.
        let theirs = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, &body[21..86]);
        let ecdh = agreement::agree_ephemeral(other.private, &theirs, <[u8]>::to_vec).unwrap();
        let (cek, nonce) = keys(&ecdh, &other.auth, &other.public, &body[21..86], &body[..16]).unwrap();
        let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).unwrap());
        let mut record = body[86..].to_vec();
        assert!(
            key.open_in_place(aead::Nonce::try_assume_unique_for_key(&nonce).unwrap(), aead::Aad::empty(), &mut record)
                .is_err()
        );
    }

    #[test]
    fn requests_are_signed_for_the_push_service_and_say_how_they_are_encrypted() {
        let key = VapidKey::generate().unwrap();
        let again = VapidKey::from_pkcs8(key.pkcs8()).unwrap();
        assert_eq!(key.public_key(), again.public_key());
        let b = browser();
        let r = request(
            &key,
            "https://fcm.googleapis.com/fcm/send/abc:def",
            &b.public,
            &b.auth,
            br#"{"title":"Hi"}"#,
            1_800_000_000,
        )
        .unwrap();
        let header = |n: &str| r.headers.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(header("content-encoding"), "aes128gcm");
        assert_eq!(header("ttl"), "86400");
        let auth = header("authorization");
        let (t, k) = auth.strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
        assert_eq!(k, key.public_key());
        let parts: Vec<&str> = t.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: serde_json::Value = serde_json::from_slice(&B64.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://fcm.googleapis.com");
        assert_eq!(claims["exp"], 1_800_000_000 + 12 * 3600);
        assert_eq!(claims["sub"], SUBJECT);
        let public = B64.decode(k).unwrap();
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &public)
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &B64.decode(parts[2]).unwrap())
            .expect("the signature checks out with the public key");
        assert_eq!(decrypt(b, &r.body), br#"{"title":"Hi"}"#);
    }

    #[test]
    fn only_browser_push_services_are_reached() {
        for (url, aud, who) in [
            ("https://fcm.googleapis.com/fcm/send/x", "https://fcm.googleapis.com", "Google"),
            (
                "https://updates.push.services.mozilla.com/wpush/v2/x",
                "https://updates.push.services.mozilla.com",
                "Mozilla",
            ),
            ("https://web.push.apple.com/QGx", "https://web.push.apple.com", "Apple"),
            (
                "https://wns2-par02p.notify.windows.com/w/?token=x",
                "https://wns2-par02p.notify.windows.com",
                "Microsoft",
            ),
            ("https://FCM.googleapis.com:443/fcm/send/x", "https://fcm.googleapis.com", "Google"),
        ] {
            assert_eq!(check_endpoint(url).unwrap(), (aud.to_string(), who), "{url}");
        }
        for url in [
            "http://fcm.googleapis.com/fcm/send/x",
            "https://192.168.1.1/fcm.googleapis.com",
            "https://evilfcm.googleapis.com.example/x",
            "https://fcm.googleapis.com.example/x",
            "https://user@fcm.googleapis.com/x",
            "https://fcm.googleapis.com:8443/x",
            "https://notfcm.googleapis.comx/x",
            "https://fcm.googleapis.com/a b",
            "https://localhost/x",
            "https://127.0.0.1\\.fcm.googleapis.com/x",
            "https://intranet\\.push.apple.com/",
            "https://fcm.googleapis.com\\@intranet/x",
            "https://127.0.0.1%2f.fcm.googleapis.com/x",
        ] {
            assert!(check_endpoint(url).is_err(), "{url}");
        }
        assert!(check_endpoint(&format!("https://fcm.googleapis.com/{}", "x".repeat(MAX_ENDPOINT))).is_err());
    }

    #[test]
    fn subscription_keys_are_checked() {
        let b = browser();
        let (p, a) = (B64.encode(&b.public), B64.encode(b.auth));
        assert!(check_keys(&p, &a).is_ok());
        assert!(check_keys(&format!("{p}="), &format!("{a}==")).is_ok());
        assert!(check_keys(&a, &a).is_err());
        assert!(check_keys(&p, &p).is_err());
        assert!(check_keys("not base64!", &a).is_err());
        let key = VapidKey::generate().unwrap();
        let big = vec![b'x'; MAX_PAYLOAD + 1];
        assert!(request(&key, "https://fcm.googleapis.com/x", &b.public, &b.auth, &big, 0).is_err());
    }
}
