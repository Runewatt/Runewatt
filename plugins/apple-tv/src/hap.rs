//! Pairing building blocks shared with HomeKit: TLV8, the SRP-6a client, key derivation and
//! ChaCha20-Poly1305 with the fixed message nonces of pair-setup and pair-verify.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use num_bigint::BigUint;
use runewatt_plugin_sdk::{Error, Result, bail};
use sha2::{Digest, Sha512};

// ---------------------------------------------------------------- TLV8 ----

pub mod tlv {
    pub const METHOD: u8 = 0x00;
    pub const IDENTIFIER: u8 = 0x01;
    pub const SALT: u8 = 0x02;
    pub const PUBLIC_KEY: u8 = 0x03;
    pub const PROOF: u8 = 0x04;
    pub const ENCRYPTED: u8 = 0x05;
    pub const STATE: u8 = 0x06;
    pub const ERROR: u8 = 0x07;
    pub const SIGNATURE: u8 = 0x0A;

    /// Encode, splitting values longer than 255 bytes into fragments.
    pub fn encode(items: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = vec![];
        for (t, v) in items {
            if v.is_empty() {
                out.extend([*t, 0]);
            }
            for chunk in v.chunks(255) {
                out.push(*t);
                out.push(chunk.len() as u8);
                out.extend_from_slice(chunk);
            }
        }
        out
    }

    /// Decode, merging consecutive fragments of the same type.
    pub fn decode(mut b: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let mut out: Vec<(u8, Vec<u8>)> = vec![];
        let mut last_full = false;
        while b.len() >= 2 {
            let (t, l) = (b[0], b[1] as usize);
            let v = &b[2..(2 + l).min(b.len())];
            match out.last_mut() {
                Some((lt, lv)) if *lt == t && last_full => lv.extend_from_slice(v),
                _ => out.push((t, v.to_vec())),
            }
            last_full = l == 255;
            b = &b[(2 + l).min(b.len())..];
        }
        out
    }

    pub fn get(items: &[(u8, Vec<u8>)], t: u8) -> Option<&[u8]> {
        items.iter().find(|(x, _)| *x == t).map(|(_, v)| v.as_slice())
    }
}

/// What a TLV error code means, in words for the setup panel.
pub fn error_text(code: u8) -> &'static str {
    match code {
        1 => "the Apple TV refused for an unknown reason",
        2 => "the PIN was wrong",
        3 => "too many attempts; the Apple TV wants you to wait before trying again",
        4 => "the Apple TV has no room for more pairings",
        5 => "too many failed attempts; restart the Apple TV and try again",
        6 => "the Apple TV is not accepting new pairings right now",
        7 => "the Apple TV is busy pairing with something else",
        _ => "the Apple TV refused with an unrecognized error",
    }
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
    Ok(b)
}

// ----------------------------------------------------------------- SRP ----

/// RFC 5054 / RFC 3526 3072-bit group, g = 5. Verified against RFC 3526's formula.
const N_HEX: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF";
pub const N_LEN: usize = 384;

pub fn pad(n: &BigUint) -> Vec<u8> {
    let b = n.to_bytes_be();
    let mut out = vec![0u8; N_LEN.saturating_sub(b.len())];
    out.extend(b);
    out
}

fn h(parts: &[&[u8]]) -> Vec<u8> {
    let mut d = Sha512::new();
    for p in parts {
        d.update(p);
    }
    d.finalize().to_vec()
}

pub struct SrpClient {
    pub a_pub: Vec<u8>,
    pub m1: Vec<u8>,
    pub k: Vec<u8>,
}

impl SrpClient {
    /// One-shot client side: given salt + B, compute A, M1 and K.
    /// k=H(N|PAD(g)), u=H(PAD(A)|PAD(B)),
    /// K=H(PAD(S)), M1=H(H(N)^H(g) | H(I) | s | PAD(A) | PAD(B) | K).
    pub fn new(username: &str, password: &str, salt: &[u8], b_pub: &[u8]) -> Result<Self> {
        let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap();
        let g = BigUint::from(5u32);
        // A salt sent without its leading zeros is hashed in its padded form.
        let mut padded_salt = vec![0u8; 16usize.saturating_sub(salt.len())];
        padded_salt.extend_from_slice(salt);
        let salt = padded_salt.as_slice();
        let b = BigUint::from_bytes_be(b_pub);
        if (&b % &n) == BigUint::ZERO {
            bail!("invalid SRP public key from the Apple TV");
        }
        let a = BigUint::from_bytes_be(&random::<32>()?);
        let a_pub = g.modpow(&a, &n);
        let (pa, pb) = (pad(&a_pub), pad(&b));
        let k = BigUint::from_bytes_be(&h(&[&pad(&n), &pad(&g)]));
        let u = BigUint::from_bytes_be(&h(&[&pa, &pb]));
        let x = BigUint::from_bytes_be(&h(&[salt, &h(&[format!("{username}:{password}").as_bytes()])]));
        let kv = (&k * g.modpow(&x, &n)) % &n;
        let base = ((&b + &n) - kv) % &n;
        let s = base.modpow(&(&a + &u * &x), &n);
        let key = h(&[&pad(&s)]);
        let hn = h(&[&n.to_bytes_be()]);
        let hg = h(&[&g.to_bytes_be()]);
        let hx: Vec<u8> = hn.iter().zip(hg.iter()).map(|(a, b)| a ^ b).collect();
        let m1 = h(&[&hx, &h(&[username.as_bytes()]), salt, &pa, &pb, &key]);
        Ok(Self { a_pub: pa, m1, k: key })
    }

    pub fn verify_server(&self, m2: &[u8]) -> bool {
        h(&[&self.a_pub, &self.m1, &self.k]) == m2
    }
}

// --------------------------------------------------------------- crypto ----

pub fn hkdf(ikm: &[u8], salt: &str, info: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    hkdf::Hkdf::<Sha512>::new(Some(salt.as_bytes()), ikm).expand(info.as_bytes(), &mut out).expect("hkdf length");
    out
}

fn nonce_label(label: &str) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[4..4 + label.len()].copy_from_slice(label.as_bytes());
    n
}

pub fn seal_label(key: &[u8; 32], label: &str, plain: &[u8]) -> Result<Vec<u8>> {
    ChaCha20Poly1305::new(Key::from_slice(key))
        .encrypt(Nonce::from_slice(&nonce_label(label)), plain)
        .map_err(|_| Error::msg("encrypt failed"))
}

pub fn open_label(key: &[u8; 32], label: &str, sealed: &[u8]) -> Result<Vec<u8>> {
    ChaCha20Poly1305::new(Key::from_slice(key))
        .decrypt(Nonce::from_slice(&nonce_label(label)), sealed)
        .map_err(|_| Error::msg("decryption failed (wrong keys or tampered message)"))
}
