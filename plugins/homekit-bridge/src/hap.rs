//! Accessory side of HAP: TLV8, SRP-6a server, key derivation, the session
//! cipher, and HTTP request parsing.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use num_bigint::BigUint;
use runewatt_plugin_sdk::{Error, Result};
use sha2::{Digest, Sha512};

pub mod tlv {
    pub const METHOD: u8 = 0x00;
    pub const IDENTIFIER: u8 = 0x01;
    pub const SALT: u8 = 0x02;
    pub const PUBLIC_KEY: u8 = 0x03;
    pub const PROOF: u8 = 0x04;
    pub const ENCRYPTED: u8 = 0x05;
    pub const STATE: u8 = 0x06;
    pub const ERROR: u8 = 0x07;
    pub const PERMISSIONS: u8 = 0x0B;
    pub const SIGNATURE: u8 = 0x0A;
    pub const SEPARATOR: u8 = 0xFF;

    pub const ERR_AUTH: u8 = 2;
    pub const ERR_BACKOFF: u8 = 3;
    pub const ERR_MAX_PEERS: u8 = 4;
    pub const ERR_MAX_TRIES: u8 = 5;
    pub const ERR_UNAVAILABLE: u8 = 6;
    pub const ERR_BUSY: u8 = 7;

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
    pub fn state(items: &[(u8, Vec<u8>)]) -> u8 {
        get(items, STATE).and_then(|v| v.first().copied()).unwrap_or(0)
    }
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
    Ok(b)
}

// RFC 5054 3072-bit group, g = 5 (the same constant the controller plugin verified).
const N_HEX: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF";

fn n() -> BigUint {
    BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap()
}
fn pad(x: &BigUint) -> Vec<u8> {
    let b = x.to_bytes_be();
    let mut out = vec![0u8; 384usize.saturating_sub(b.len())];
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

/// Server half of SRP-6a for one pair-setup attempt.
pub struct SrpServer {
    salt: [u8; 16],
    v: BigUint,
    b: BigUint,
    pub b_pub: Vec<u8>,
    pub key: Option<Vec<u8>>,
}

impl SrpServer {
    pub fn new(setup_code: &str) -> Result<Self> {
        let (n, g) = (n(), BigUint::from(5u32));
        let salt = random::<16>()?;
        let x = BigUint::from_bytes_be(&h(&[&salt, &h(&[format!("Pair-Setup:{setup_code}").as_bytes()])]));
        let v = g.modpow(&x, &n);
        let k = BigUint::from_bytes_be(&h(&[&pad(&n), &pad(&g)]));
        let b = BigUint::from_bytes_be(&random::<32>()?);
        let b_pub = (&k * &v + g.modpow(&b, &n)) % &n;
        Ok(Self { salt, v, b, b_pub: pad(&b_pub), key: None })
    }
    pub fn salt(&self) -> &[u8] {
        &self.salt
    }
    /// Check the controller's proof; returns M2 on success.
    pub fn verify(&mut self, a_pub: &[u8], m1: &[u8]) -> Option<Vec<u8>> {
        let (n, g) = (n(), BigUint::from(5u32));
        let a = BigUint::from_bytes_be(a_pub);
        if (&a % &n) == BigUint::ZERO {
            return None;
        }
        let (pa, pb) = (pad(&a), self.b_pub.clone());
        let u = BigUint::from_bytes_be(&h(&[&pa, &pb]));
        let s = (&a * self.v.modpow(&u, &n)).modpow(&self.b, &n);
        let key = h(&[&pad(&s)]);
        let hx: Vec<u8> = h(&[&n.to_bytes_be()]).iter().zip(h(&[&g.to_bytes_be()])).map(|(x, y)| x ^ y).collect();
        let expect = h(&[&hx, &h(&[b"Pair-Setup"]), &self.salt, &pa, &pb, &key]);
        // constant-time-ish compare
        if expect.len() != m1.len() || expect.iter().zip(m1).fold(0u8, |acc, (x, y)| acc | (x ^ y)) != 0 {
            return None;
        }
        let m2 = h(&[&pa, m1, &key]);
        self.key = Some(key);
        Some(m2)
    }
}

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
pub fn open_label(key: &[u8; 32], label: &str, sealed: &[u8]) -> Option<Vec<u8>> {
    ChaCha20Poly1305::new(Key::from_slice(key)).decrypt(Nonce::from_slice(&nonce_label(label)), sealed).ok()
}

fn ctr_nonce(c: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&c.to_le_bytes());
    n
}

/// Session cipher after pair-verify (accessory side: decrypt with the
/// controller's write key, encrypt with the controller's read key).
pub struct Cipher {
    rx: [u8; 32],
    tx: [u8; 32],
    rx_n: u64,
    tx_n: u64,
}

impl Cipher {
    pub fn new(shared: &[u8]) -> Self {
        Cipher {
            rx: hkdf(shared, "Control-Salt", "Control-Write-Encryption-Key"),
            tx: hkdf(shared, "Control-Salt", "Control-Read-Encryption-Key"),
            rx_n: 0,
            tx_n: 0,
        }
    }
    pub fn seal(&mut self, plain: &[u8]) -> Vec<u8> {
        let c = ChaCha20Poly1305::new(Key::from_slice(&self.tx));
        let mut out = vec![];
        for chunk in plain.chunks(1024) {
            let aad = (chunk.len() as u16).to_le_bytes();
            let sealed = c
                .encrypt(Nonce::from_slice(&ctr_nonce(self.tx_n)), Payload { msg: chunk, aad: &aad })
                .expect("encrypt");
            self.tx_n += 1;
            out.extend(aad);
            out.extend(sealed);
        }
        out
    }
    /// Decrypt complete frames off `raw`. Err = tampered/out-of-order frame (drop the connection).
    pub fn open(&mut self, raw: &mut Vec<u8>) -> std::result::Result<Vec<u8>, ()> {
        let c = ChaCha20Poly1305::new(Key::from_slice(&self.rx));
        let mut out = vec![];
        while raw.len() >= 2 {
            let len = u16::from_le_bytes([raw[0], raw[1]]) as usize;
            if len > 1024 {
                return Err(());
            }
            if raw.len() < 2 + len + 16 {
                break;
            }
            let aad = [raw[0], raw[1]];
            let p = c
                .decrypt(Nonce::from_slice(&ctr_nonce(self.rx_n)), Payload { msg: &raw[2..2 + len + 16], aad: &aad })
                .map_err(|_| ())?;
            self.rx_n += 1;
            raw.drain(..2 + len + 16);
            out.extend(p);
        }
        Ok(out)
    }
}

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub body: Vec<u8>,
}

/// One complete HTTP request off the front of `buf`. Err = malformed or too large.
pub fn take_request(buf: &mut Vec<u8>) -> std::result::Result<Option<Request>, ()> {
    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if buf.len() > 8192 { Err(()) } else { Ok(None) };
    };
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("").to_string();
    let target = first.next().unwrap_or("").to_string();
    let len: usize = head
        .lines()
        .skip(1)
        .find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
                .map(|(_, v)| v.trim().parse().unwrap_or(0))
        })
        .unwrap_or(0);
    if len > 64 * 1024 {
        return Err(());
    }
    if buf.len() < end + 4 + len {
        return Ok(None);
    }
    let body = buf[end + 4..end + 4 + len].to_vec();
    buf.drain(..end + 4 + len);
    let (path, query) =
        target.split_once('?').map(|(p, q)| (p.to_string(), q.to_string())).unwrap_or((target, String::new()));
    Ok(Some(Request { method, path, query, body }))
}

pub fn response(status: &str, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = if body.is_empty() && status.starts_with("204") {
        format!("HTTP/1.1 {status}\r\n\r\n").into_bytes()
    } else {
        format!("HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n", body.len())
            .into_bytes()
    };
    out.extend_from_slice(body);
    out
}

pub fn tlv_response(items: &[(u8, &[u8])]) -> Vec<u8> {
    response("200 OK", "application/pairing+tlv8", &tlv::encode(items))
}

pub fn event(body: &[u8]) -> Vec<u8> {
    let mut out =
        format!("EVENT/1.0 200 OK\r\nContent-Type: application/hap+json\r\nContent-Length: {}\r\n\r\n", body.len())
            .into_bytes();
    out.extend_from_slice(body);
    out
}

pub fn sha512(parts: &[&[u8]]) -> Vec<u8> {
    h(parts)
}
