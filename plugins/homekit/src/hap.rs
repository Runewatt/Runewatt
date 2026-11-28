//! HAP building blocks: TLV8, SRP-6a (client), key derivation, the session
//! cipher, and HTTP over plain or encrypted transports.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use num_bigint::BigUint;
use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::{Error, Result, bail};
use sha2::{Digest, Sha512};
use std::time::Duration;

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

pub fn error_text(code: u8) -> &'static str {
    match code {
        1 => "unknown error",
        2 => "authentication failed (wrong setup code?)",
        3 => "too many attempts; the accessory wants you to wait",
        4 => "the accessory has no room for more pairings",
        5 => "too many failed attempts; reset the accessory",
        6 => "the accessory is already paired (remove it from Apple Home or reset it first)",
        7 => "the accessory is busy pairing with someone else",
        _ => "unrecognized error",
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
    /// Encoding follows fast-srp/aiohomekit: k=H(N|PAD(g)), u=H(PAD(A)|PAD(B)),
    /// K=H(PAD(S)), M1=H(H(N)^H(g) | H(I) | s | PAD(A) | PAD(B) | K).
    pub fn new(username: &str, password: &str, salt: &[u8], b_pub: &[u8]) -> Result<Self> {
        let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap();
        let g = BigUint::from(5u32);
        // Some accessories strip leading zeros from the salt (and B); hash the padded forms.
        let mut padded_salt = vec![0u8; 16usize.saturating_sub(salt.len())];
        padded_salt.extend_from_slice(salt);
        let salt = padded_salt.as_slice();
        let b = BigUint::from_bytes_be(b_pub);
        if (&b % &n) == BigUint::ZERO {
            bail!("invalid SRP public key from accessory");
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

// ----------------------------------------------------------------- HTTP ----

pub struct HttpMessage {
    pub status: u16,
    pub event: bool,
    pub body: Vec<u8>,
}

/// Parse one HTTP/1.1 response or EVENT/1.0 message from `buf`, if complete.
pub fn parse_http(buf: &mut Vec<u8>) -> Result<Option<HttpMessage>> {
    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let first = head.lines().next().unwrap_or("");
    let event = first.starts_with("EVENT/");
    let status: u16 = first
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| Error::msg(format!("bad HTTP status line: {first}")))?;
    let header = |name: &str| {
        head.lines().skip(1).find_map(|l| {
            l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string())
        })
    };
    let body_start = end + 4;
    if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        let mut pos = body_start;
        let mut body = vec![];
        loop {
            let Some(le) = buf[pos..].windows(2).position(|w| w == b"\r\n") else {
                return Ok(None);
            };
            let size = usize::from_str_radix(String::from_utf8_lossy(&buf[pos..pos + le]).trim(), 16)
                .map_err(|_| Error::msg("bad chunk size"))?;
            let data = pos + le + 2;
            if buf.len() < data + size + 2 {
                return Ok(None);
            }
            body.extend_from_slice(&buf[data..data + size]);
            pos = data + size + 2;
            if size == 0 {
                buf.drain(..pos);
                return Ok(Some(HttpMessage { status, event, body }));
            }
        }
    }
    let len: usize = header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if buf.len() < body_start + len {
        return Ok(None);
    }
    let body = buf[body_start..body_start + len].to_vec();
    buf.drain(..body_start + len);
    Ok(Some(HttpMessage { status, event, body }))
}

pub fn request_bytes(method: &str, path: &str, content_type: Option<&str>, body: &[u8]) -> Vec<u8> {
    let mut r = format!("{method} {path} HTTP/1.1\r\nHost: hap\r\n");
    if let Some(ct) = content_type {
        r.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if !body.is_empty() || method != "GET" {
        r.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    r.push_str("\r\n");
    let mut out = r.into_bytes();
    out.extend_from_slice(body);
    out
}

/// Plain-HTTP POST of a TLV body (pair-setup / pair-verify phase).
pub fn post_tlv(conn: &TcpConn, buf: &mut Vec<u8>, path: &str, body: &[u8]) -> Result<Vec<(u8, Vec<u8>)>> {
    conn.write(&request_bytes("POST", path, Some("application/pairing+tlv8"), body))?;
    loop {
        if let Some(m) = parse_http(buf)? {
            if m.status != 200 {
                bail!("{path} returned HTTP {}", m.status);
            }
            return Ok(tlv::decode(&m.body));
        }
        let chunk = conn.read(64 * 1024, Duration::from_secs(10))?;
        if chunk.is_empty() {
            bail!("accessory stopped answering during {path}");
        }
        buf.extend(chunk);
    }
}

/// An encrypted HAP session after pair-verify.
pub struct Session {
    pub conn: TcpConn,
    write_key: [u8; 32],
    read_key: [u8; 32],
    write_ctr: u64,
    read_ctr: u64,
    raw: Vec<u8>,
    plain: Vec<u8>,
    responses: Vec<HttpMessage>,
    pub events: Vec<Vec<u8>>,
}

impl Session {
    pub fn new(conn: TcpConn, shared: &[u8]) -> Self {
        Self {
            conn,
            write_key: hkdf(shared, "Control-Salt", "Control-Write-Encryption-Key"),
            read_key: hkdf(shared, "Control-Salt", "Control-Read-Encryption-Key"),
            write_ctr: 0,
            read_ctr: 0,
            raw: vec![],
            plain: vec![],
            responses: vec![],
            events: vec![],
        }
    }

    fn nonce(ctr: u64) -> [u8; 12] {
        let mut n = [0u8; 12];
        n[4..].copy_from_slice(&ctr.to_le_bytes());
        n
    }

    pub fn send(&mut self, data: &[u8]) -> Result<()> {
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.write_key));
        let mut out = vec![];
        for chunk in data.chunks(1024) {
            let aad = (chunk.len() as u16).to_le_bytes();
            let sealed = cipher
                .encrypt(Nonce::from_slice(&Self::nonce(self.write_ctr)), Payload { msg: chunk, aad: &aad })
                .map_err(|_| Error::msg("encrypt failed"))?;
            self.write_ctr += 1;
            out.extend_from_slice(&aad);
            out.extend(sealed);
        }
        self.conn.write(&out)
    }

    /// Read and decrypt whatever is available (waiting up to `timeout`).
    pub fn pump(&mut self, timeout: Duration) -> Result<bool> {
        let chunk = self.conn.read(64 * 1024, timeout)?;
        let got = !chunk.is_empty();
        self.raw.extend(chunk);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.read_key));
        while self.raw.len() >= 2 {
            let len = u16::from_le_bytes([self.raw[0], self.raw[1]]) as usize;
            if self.raw.len() < 2 + len + 16 {
                break;
            }
            let aad = [self.raw[0], self.raw[1]];
            let plain = cipher
                .decrypt(
                    Nonce::from_slice(&Self::nonce(self.read_ctr)),
                    Payload { msg: &self.raw[2..2 + len + 16], aad: &aad },
                )
                .map_err(|_| Error::msg("session decryption failed"))?;
            self.read_ctr += 1;
            self.raw.drain(..2 + len + 16);
            self.plain.extend(plain);
        }
        // Peel off complete events so callers only see responses.
        let mut keep = vec![];
        let mut buf = std::mem::take(&mut self.plain);
        while let Some(m) = parse_http(&mut buf)? {
            if m.event {
                self.events.push(m.body);
            } else {
                keep.push(m);
            }
        }
        self.plain = buf;
        self.responses.extend(keep);
        Ok(got)
    }

    pub fn request(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        content_type: &str,
    ) -> Result<HttpMessage> {
        let b = body.unwrap_or(&[]);
        self.send(&request_bytes(method, path, body.map(|_| content_type), b))?;
        for _ in 0..200 {
            if !self.responses.is_empty() {
                return Ok(self.responses.remove(0));
            }
            if !self.pump(Duration::from_secs(10))? && self.responses.is_empty() {
                bail!("accessory did not answer {method} {path}");
            }
        }
        bail!("no response to {method} {path}")
    }
}
