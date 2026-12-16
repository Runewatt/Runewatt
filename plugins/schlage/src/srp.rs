//! The client half of AWS Cognito's SRP-6a password check (`USER_SRP_AUTH`).
//!
//! Cognito uses the 3072-bit group of RFC 3526 with g = 2 and SHA-256. Big numbers are hashed
//! as hex strings decoded to bytes, after "padding" them the way Cognito's reference client
//! does: a leading zero nibble for odd lengths, and a whole `00` byte when the top bit is set
//! (so the value never reads as negative).

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use num_bigint::BigUint;
use runewatt_plugin_sdk::util::{base64_decode, base64_encode};
use runewatt_plugin_sdk::{Error, Result, bail};
use sha2::{Digest, Sha256};

const N_HEX: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF";
const INFO: &[u8] = b"Caldera Derived Key";

fn n() -> BigUint {
    BigUint::parse_bytes(N_HEX.as_bytes(), 16).expect("group prime")
}

/// The bytes Cognito hashes for a number: big-endian, with a `00` in front when the top bit
/// of the first byte is set.
pub fn padded(v: &BigUint) -> Vec<u8> {
    let mut b = v.to_bytes_be();
    if b.first().is_some_and(|x| x & 0x80 != 0) {
        b.insert(0, 0);
    }
    b
}

fn sha(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A started sign-in: the random secret `a` and the public `A` sent in `SRP_A`.
pub struct Client {
    a: BigUint,
    big_a: BigUint,
}

impl Client {
    pub fn new() -> Result<Self> {
        let n = n();
        loop {
            let mut raw = [0u8; 128];
            getrandom::fill(&mut raw).map_err(|e| Error::msg(format!("random: {e}")))?;
            let a = BigUint::from_bytes_be(&raw) % &n;
            let big_a = BigUint::from(2u32).modpow(&a, &n);
            if big_a != BigUint::ZERO {
                return Ok(Self { a, big_a });
            }
        }
    }

    /// `SRP_A`: A in lowercase hex.
    pub fn public_hex(&self) -> String {
        self.big_a.to_str_radix(16)
    }

    /// `PASSWORD_CLAIM_SIGNATURE` for the challenge. `pool` is the part of the user pool id
    /// after `_`; `user_id` is the challenge's `USER_ID_FOR_SRP`.
    #[allow(clippy::too_many_arguments)]
    pub fn signature(
        &self,
        pool: &str,
        user_id: &str,
        password: &str,
        salt_hex: &str,
        b_hex: &str,
        secret_block: &str,
        timestamp: &str,
    ) -> Result<String> {
        let n = n();
        let g = BigUint::from(2u32);
        let big_b = BigUint::parse_bytes(b_hex.as_bytes(), 16).ok_or("Schlage sign-in sent an unreadable SRP_B")?;
        if (&big_b % &n) == BigUint::ZERO {
            bail!("Schlage sign-in sent an invalid SRP_B");
        }
        let salt = BigUint::parse_bytes(salt_hex.as_bytes(), 16).ok_or("Schlage sign-in sent an unreadable salt")?;
        let block = base64_decode(secret_block).ok_or("Schlage sign-in sent an unreadable secret block")?;

        let k = BigUint::from_bytes_be(&sha(&[&padded(&n), &padded(&g)]));
        let u = BigUint::from_bytes_be(&sha(&[&padded(&self.big_a), &padded(&big_b)]));
        if u == BigUint::ZERO {
            bail!("Schlage sign-in sent an invalid SRP_B");
        }
        let inner = hex(&sha(&[pool.as_bytes(), user_id.as_bytes(), b":", password.as_bytes()]));
        let x = BigUint::from_bytes_be(&sha(&[&padded(&salt), &hex_bytes(&inner)]));
        let gx = g.modpow(&x, &n);
        let kgx = (&k * gx) % &n;
        let base = ((&big_b % &n) + &n - kgx) % &n;
        let s = base.modpow(&(&self.a + &u * &x), &n);

        let mut key = [0u8; 16];
        Hkdf::<Sha256>::new(Some(&padded(&u)), &padded(&s))
            .expand(INFO, &mut key)
            .map_err(|_| Error::msg("SRP key derivation failed"))?;
        let mut mac = Hmac::<Sha256>::new_from_slice(&key).map_err(|_| Error::msg("SRP key"))?;
        mac.update(pool.as_bytes());
        mac.update(user_id.as_bytes());
        mac.update(&block);
        mac.update(timestamp.as_bytes());
        Ok(base64_encode(&mac.finalize().into_bytes()))
    }
}

fn hex_bytes(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).filter_map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// Cognito's `SECRET_HASH` for an app client with a secret.
pub fn secret_hash(secret: &[u8], username: &str, client_id: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC takes any key length");
    mac.update(username.as_bytes());
    mac.update(client_id.as_bytes());
    base64_encode(&mac.finalize().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_follows_the_top_bit() {
        assert_eq!(padded(&BigUint::from(2u32)), vec![2]);
        assert_eq!(padded(&BigUint::from(0x80u32)), vec![0, 0x80]);
        assert_eq!(padded(&n())[..2], [0, 0xff]);
    }

    #[test]
    fn secret_hash_is_hmac_sha256() {
        // The widely published HMAC-SHA256("key", "The quick brown fox jumps over the lazy dog").
        assert_eq!(
            secret_hash(b"key", "The quick brown fox ", "jumps over the lazy dog"),
            "97yD9DBThCSxMpjmqm+xQ+9NWaFJRhdZl0edvC0aPNg="
        );
    }
}
