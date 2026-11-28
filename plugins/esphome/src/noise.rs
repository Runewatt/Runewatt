//! Noise_NNpsk0_25519_ChaChaPoly_SHA256, initiator side, as ESPHome uses it
//! (prologue "NoiseAPIInit\0\0", PSK = the device's 32-byte API key).
//!
//! ```text
//! -> psk, e        (+ empty payload, encrypted under the psk-derived key)
//! <- e, ee         (+ empty payload)
//! split() -> (initiator send key, initiator receive key)
//! ```

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hmac::{Hmac, Mac};
use runewatt_plugin_sdk::{Error, Result};
use sha2::{Digest, Sha256};

const NAME: &[u8] = b"Noise_NNpsk0_25519_ChaChaPoly_SHA256";
pub const PROLOGUE: &[u8] = b"NoiseAPIInit\x00\x00";

fn hmac(key: &[u8], data: &[&[u8]]) -> [u8; 32] {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("hmac key");
    for d in data {
        m.update(d);
    }
    m.finalize().into_bytes().into()
}

/// Noise HKDF with 2 or 3 outputs.
fn hkdf3(ck: &[u8; 32], ikm: &[u8]) -> ([u8; 32], [u8; 32], [u8; 32]) {
    let temp = hmac(ck, &[ikm]);
    let o1 = hmac(&temp, &[&[1]]);
    let o2 = hmac(&temp, &[&o1, &[2]]);
    let o3 = hmac(&temp, &[&o2, &[3]]);
    (o1, o2, o3)
}

pub fn nonce(n: u64) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[4..].copy_from_slice(&n.to_le_bytes());
    out
}

pub struct Handshake {
    ck: [u8; 32],
    h: [u8; 32],
    k: [u8; 32],
    n: u64,
    e: x25519_dalek::StaticSecret,
}

impl Handshake {
    fn mix_hash(&mut self, data: &[u8]) {
        self.h = Sha256::new().chain_update(self.h).chain_update(data).finalize().into();
    }
    fn mix_key(&mut self, ikm: &[u8]) {
        let (ck, k, _) = hkdf3(&self.ck, ikm);
        self.ck = ck;
        self.k = k;
        self.n = 0;
    }
    fn encrypt_and_hash(&mut self, plain: &[u8]) -> Result<Vec<u8>> {
        let c = ChaCha20Poly1305::new(Key::from_slice(&self.k))
            .encrypt(Nonce::from_slice(&nonce(self.n)), Payload { msg: plain, aad: &self.h })
            .map_err(|_| Error::msg("noise encrypt failed"))?;
        self.n += 1;
        self.mix_hash(&c);
        Ok(c)
    }
    fn decrypt_and_hash(&mut self, c: &[u8]) -> Result<Vec<u8>> {
        let p = ChaCha20Poly1305::new(Key::from_slice(&self.k))
            .decrypt(Nonce::from_slice(&nonce(self.n)), Payload { msg: c, aad: &self.h })
            .map_err(|_| Error::msg("invalid encryption key (handshake did not authenticate)"))?;
        self.n += 1;
        self.mix_hash(c);
        Ok(p)
    }

    /// Start the handshake; returns it and message 1.
    pub fn start(psk: &[u8; 32], ephemeral: [u8; 32]) -> Result<(Self, Vec<u8>)> {
        // Protocol name is longer than 32 bytes, so h = SHA256(name).
        let h: [u8; 32] = Sha256::digest(NAME).into();
        let mut hs = Handshake { ck: h, h, k: [0; 32], n: 0, e: x25519_dalek::StaticSecret::from(ephemeral) };
        hs.mix_hash(PROLOGUE);
        // psk: MixKeyAndHash
        let (ck, temp_h, temp_k) = hkdf3(&hs.ck, psk);
        hs.ck = ck;
        hs.mix_hash(&temp_h);
        hs.k = temp_k;
        hs.n = 0;
        // e: write e.pub, MixHash, and (psk mode) MixKey
        let e_pub = x25519_dalek::PublicKey::from(&hs.e).to_bytes();
        hs.mix_hash(&e_pub);
        hs.mix_key(&e_pub);
        let mut msg = e_pub.to_vec();
        msg.extend(hs.encrypt_and_hash(&[])?);
        Ok((hs, msg))
    }

    /// Process message 2; returns (send key, receive key).
    pub fn finish(mut self, msg: &[u8]) -> Result<([u8; 32], [u8; 32])> {
        let re: [u8; 32] =
            msg.get(..32).and_then(|s| s.try_into().ok()).ok_or_else(|| Error::msg("short noise handshake reply"))?;
        self.mix_hash(&re);
        self.mix_key(&re);
        let dh = self.e.diffie_hellman(&x25519_dalek::PublicKey::from(re));
        self.mix_key(dh.as_bytes());
        self.decrypt_and_hash(&msg[32..])?;
        let (k1, k2, _) = hkdf3(&self.ck, &[]);
        Ok((k1, k2))
    }
}
