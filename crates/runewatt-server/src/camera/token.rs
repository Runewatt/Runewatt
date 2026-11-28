//! Short-lived signed tokens for camera URLs.
//!
//! A browser can't put a bearer token on an `<img src>` or a `new WebSocket(url)`, so the
//! `runewatt/camera/stream` command (which checks the caller may read the camera) hands out a
//! token for that one camera. It is `entity_id`, expiry, the id of the API token that asked for
//! it and a random nonce, signed with HMAC-SHA256 under a key made at startup: tokens die on
//! restart, can't be forged, and say nothing secret. They are checked when a request or stream
//! starts; a stream that started keeps going after its token expires, until the API token
//! behind it is revoked.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::Sha256;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a token can be used to start a request or stream.
pub const TOKEN_TTL: Duration = Duration::from_secs(5 * 60);

pub struct Signer {
    key: [u8; 32],
}

impl Default for Signer {
    fn default() -> Self {
        Self::new()
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

impl Signer {
    pub fn new() -> Self {
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        Self { key }
    }

    fn mac(&self, payload: &[u8]) -> Hmac<Sha256> {
        let mut m = Hmac::<Sha256>::new_from_slice(&self.key).expect("any key length works");
        m.update(payload);
        m
    }

    /// A token for `entity_id` on behalf of API token `token_id`, and when it expires (Unix
    /// seconds).
    pub fn issue(&self, entity_id: &str, token_id: &str) -> (String, u64) {
        self.issue_for(entity_id, token_id, TOKEN_TTL)
    }

    pub fn issue_for(&self, entity_id: &str, token_id: &str, ttl: Duration) -> (String, u64) {
        let exp = now() + ttl.as_secs();
        let mut nonce = [0u8; 9];
        rand::thread_rng().fill_bytes(&mut nonce);
        let payload = format!("{entity_id}|{exp}|{token_id}|{}", B64.encode(nonce));
        let sig = self.mac(payload.as_bytes()).finalize().into_bytes();
        (format!("{}.{}", B64.encode(payload.as_bytes()), B64.encode(sig)), exp)
    }

    /// If `token` was issued for `entity_id` and hasn't expired, the API token it was issued
    /// for.
    pub fn verify(&self, token: &str, entity_id: &str) -> Option<String> {
        let (p, s) = token.split_once('.')?;
        let (payload, sig) = (B64.decode(p).ok()?, B64.decode(s).ok()?);
        self.mac(&payload).verify_slice(&sig).ok()?;
        let payload = String::from_utf8(payload).ok()?;
        let mut parts = payload.split('|');
        let (id, exp, tok) = (parts.next()?, parts.next()?, parts.next()?);
        (id == entity_id && exp.parse::<u64>().is_ok_and(|e| e >= now())).then(|| tok.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_bound_to_one_camera_and_expire() {
        let s = Signer::new();
        let (t, exp) = s.issue("camera.porch", "tok1");
        assert!(exp > now());
        assert_eq!(s.verify(&t, "camera.porch").as_deref(), Some("tok1"));
        assert!(s.verify(&t, "camera.garage").is_none(), "bound to its camera");
        assert!(Signer::new().verify(&t, "camera.porch").is_none(), "another key (a restart) refuses it");
        let mut forged = t.clone();
        forged.replace_range(0..1, if t.starts_with('Y') { "Z" } else { "Y" });
        assert!(s.verify(&forged, "camera.porch").is_none(), "payload can't be changed");
        assert!(s.verify("", "camera.porch").is_none());
        assert!(s.verify("abc.def", "camera.porch").is_none());
        let (old, _) = s.issue_for("camera.porch", "tok1", Duration::ZERO);
        // Expiry is in whole seconds; an expiry of "now" is still valid this second.
        let past = {
            let exp = now() - 1;
            let payload = format!("camera.porch|{exp}|tok1|x");
            let sig = s.mac(payload.as_bytes()).finalize().into_bytes();
            format!("{}.{}", B64.encode(payload.as_bytes()), B64.encode(sig))
        };
        assert!(s.verify(&old, "camera.porch").is_some());
        assert!(s.verify(&past, "camera.porch").is_none(), "expired");
    }
}
