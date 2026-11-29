//! Tuya's local protocol, versions 3.3, 3.4 and 3.5: frames, their encryption, and the
//! session key 3.4 and 3.5 agree on before anything else.
//!
//! 3.3 and 3.4 frames: `000055AA seq cmd len [retcode] payload check 0000AA55`, with `len`
//! counting everything after itself and `check` a CRC-32 (3.3) or an HMAC-SHA256 under
//! the key (3.4). Devices put a 4-byte return code in front of their payloads. 3.3
//! encrypts the payload with AES-128-ECB under the device's local key and, for most
//! commands, puts `3.3` and 12 zero bytes in front of the ciphertext; 3.4 puts that
//! header inside the encryption and uses the session key.
//!
//! 3.5 frames: `00006699 0000 seq cmd len iv ciphertext tag 00009966`, AES-128-GCM with the
//! 12-byte iv and the header from the zero pair to `len` as associated data.
//!
//! The session: the client sends a random 16-byte nonce (command 3); the device answers
//! with its own nonce and an HMAC of the client's under the local key (command 4); the
//! client sends an HMAC of the device's nonce (command 5). The session key is the two
//! nonces XORed and encrypted under the local key: ECB for 3.4, GCM with the client
//! nonce's first 12 bytes as iv for 3.5 (the ciphertext, without the tag).

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes_gcm::Aes128Gcm;
use aes_gcm::aead::{Aead, Payload};
use hmac::{Hmac, Mac};
use sha2::Sha256;

pub const SESS_START: u32 = 3;
pub const SESS_RESP: u32 = 4;
pub const SESS_FINISH: u32 = 5;
pub const CONTROL: u32 = 7;
pub const STATUS: u32 = 8;
pub const HEART_BEAT: u32 = 9;
pub const DP_QUERY: u32 = 10;
pub const CONTROL_NEW: u32 = 13;
pub const DP_QUERY_NEW: u32 = 16;

/// Commands sent without the version header.
fn bare(cmd: u32) -> bool {
    matches!(cmd, 3 | 4 | 5 | 9 | 10 | 16 | 18 | 64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Ver {
    #[serde(rename = "3.3")]
    V33,
    #[serde(rename = "3.4")]
    V34,
    #[serde(rename = "3.5")]
    V35,
}

impl Ver {
    pub fn parse(s: &str) -> Option<Ver> {
        match s.trim() {
            "3.3" => Some(Ver::V33),
            "3.4" => Some(Ver::V34),
            "3.5" => Some(Ver::V35),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Ver::V33 => "3.3",
            Ver::V34 => "3.4",
            Ver::V35 => "3.5",
        }
    }
    fn header(self) -> [u8; 15] {
        let mut h = [0u8; 15];
        h[..3].copy_from_slice(self.name().as_bytes());
        h
    }
}

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for b in data {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

pub fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("any key length");
    m.update(data);
    m.finalize().into_bytes().into()
}

/// AES-128-ECB, with PKCS#7 padding when `pad`.
pub fn ecb_encrypt(key: &[u8; 16], data: &[u8], pad: bool) -> Vec<u8> {
    let mut out = data.to_vec();
    if pad {
        let n = 16 - data.len() % 16;
        out.extend(std::iter::repeat_n(n as u8, n));
    }
    let c = Aes128::new(GenericArray::from_slice(key));
    for block in out.as_chunks_mut::<16>().0 {
        c.encrypt_block(GenericArray::from_mut_slice(&mut block[..]));
    }
    out
}

/// AES-128-ECB with PKCS#7 padding removed. None when it isn't whole blocks or the
/// padding is wrong: usually the wrong key.
pub fn ecb_decrypt(key: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || !data.len().is_multiple_of(16) {
        return None;
    }
    let mut out = data.to_vec();
    let c = Aes128::new(GenericArray::from_slice(key));
    for block in out.as_chunks_mut::<16>().0 {
        c.decrypt_block(GenericArray::from_mut_slice(&mut block[..]));
    }
    let n = *out.last()? as usize;
    if n == 0 || n > 16 || out[out.len() - n..].iter().any(|b| *b as usize != n) {
        return None;
    }
    out.truncate(out.len() - n);
    Some(out)
}

/// AES-128-GCM: ciphertext then the 16-byte tag.
pub fn gcm_encrypt(key: &[u8; 16], iv: &[u8], aad: &[u8], data: &[u8]) -> Vec<u8> {
    let c = Aes128Gcm::new(GenericArray::from_slice(key));
    c.encrypt(GenericArray::from_slice(iv), Payload { msg: data, aad }).expect("gcm encrypt")
}

pub fn gcm_decrypt(key: &[u8; 16], iv: &[u8], aad: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let c = Aes128Gcm::new(GenericArray::from_slice(key));
    c.decrypt(GenericArray::from_slice(iv), Payload { msg: data, aad }).ok()
}

/// The session key from the two nonces.
pub fn session_key(ver: Ver, local_key: &[u8; 16], local: &[u8; 16], remote: &[u8; 16]) -> [u8; 16] {
    let mut x = [0u8; 16];
    for i in 0..16 {
        x[i] = local[i] ^ remote[i];
    }
    let out = match ver {
        Ver::V35 => gcm_encrypt(local_key, &local[..12], &[], &x),
        _ => ecb_encrypt(local_key, &x, false),
    };
    out[..16].try_into().expect("16 bytes")
}

/// How long the frame at the start of `buf` is: None until its header is in. Junk in
/// front of a frame is an error; the caller drops a byte and looks again.
pub fn frame_len(buf: &[u8]) -> Option<Result<usize, ()>> {
    if buf.len() < 4 {
        return None;
    }
    let (head, len_at) = match buf[..4] {
        [0, 0, 0x55, 0xAA] => (16, 12),
        [0, 0, 0x66, 0x99] => (18, 14),
        _ => return Some(Err(())),
    };
    if buf.len() < head {
        return None;
    }
    let len = u32::from_be_bytes(buf[len_at..len_at + 4].try_into().unwrap()) as usize;
    if len > 64 * 1024 {
        return Some(Err(()));
    }
    Some(Ok(head + len))
}

/// Strip the return code devices put in front of a payload.
fn retcode(p: &[u8]) -> &[u8] {
    if p.len() >= 4 && p[..3] == [0, 0, 0] { &p[4..] } else { p }
}

pub struct Codec {
    pub ver: Ver,
    /// The local key, then the session key once there is one (3.4 and 3.5).
    pub key: [u8; 16],
    pub seq: u32,
    /// Devices answer with a return code in front, clients don't.
    pub device: bool,
}

impl Codec {
    pub fn new(ver: Ver, key: [u8; 16]) -> Codec {
        Codec { ver, key, seq: 0, device: false }
    }

    pub fn encode(&mut self, cmd: u32, payload: &[u8], iv: [u8; 12]) -> Vec<u8> {
        self.seq = self.seq.wrapping_add(1);
        let code: &[u8] = if self.device { &[0, 0, 0, 0] } else { &[] };
        match self.ver {
            Ver::V35 => {
                let mut plain = code.to_vec();
                if !bare(cmd) {
                    plain.extend_from_slice(&self.ver.header());
                }
                plain.extend_from_slice(payload);
                let mut f = vec![0, 0, 0x66, 0x99, 0, 0];
                f.extend_from_slice(&self.seq.to_be_bytes());
                f.extend_from_slice(&cmd.to_be_bytes());
                f.extend_from_slice(&((12 + plain.len() + 16 + 4) as u32).to_be_bytes());
                let sealed = gcm_encrypt(&self.key, &iv, &f[4..18], &plain);
                f.extend_from_slice(&iv);
                f.extend_from_slice(&sealed);
                f.extend_from_slice(&[0, 0, 0x99, 0x66]);
                f
            }
            ver => {
                let body = match ver {
                    Ver::V33 if payload.is_empty() => vec![],
                    Ver::V33 => {
                        let enc = ecb_encrypt(&self.key, payload, true);
                        if bare(cmd) { enc } else { [&ver.header()[..], &enc].concat() }
                    }
                    _ => {
                        let mut plain = vec![];
                        if !bare(cmd) {
                            plain.extend_from_slice(&ver.header());
                        }
                        plain.extend_from_slice(payload);
                        ecb_encrypt(&self.key, &plain, true)
                    }
                };
                let check = if ver == Ver::V33 { 4 } else { 32 };
                let mut f = vec![0, 0, 0x55, 0xAA];
                f.extend_from_slice(&self.seq.to_be_bytes());
                f.extend_from_slice(&cmd.to_be_bytes());
                f.extend_from_slice(&((code.len() + body.len() + check + 4) as u32).to_be_bytes());
                f.extend_from_slice(code);
                f.extend_from_slice(&body);
                if ver == Ver::V33 {
                    let c = crc32(&f);
                    f.extend_from_slice(&c.to_be_bytes());
                } else {
                    let h = hmac(&self.key, &f);
                    f.extend_from_slice(&h);
                }
                f.extend_from_slice(&[0, 0, 0xAA, 0x55]);
                f
            }
        }
    }

    /// A whole frame (as [`frame_len`] measured it) to its command and plaintext payload.
    pub fn decode(&self, f: &[u8]) -> Result<(u32, Vec<u8>), String> {
        let bad = || "the device's answer didn't decrypt: is the local key right?".to_string();
        if f.len() < 24 {
            return Err("a frame too short to read".into());
        }
        let cmd = u32::from_be_bytes(f[8..12].try_into().unwrap());
        match (self.ver, &f[..4]) {
            (Ver::V35, [0, 0, 0x66, 0x99]) => {
                let cmd = u32::from_be_bytes(f[10..14].try_into().unwrap());
                if f.len() < 18 + 12 + 16 + 4 {
                    return Err("a frame too short to read".into());
                }
                let plain = gcm_decrypt(&self.key, &f[18..30], &f[4..18], &f[30..f.len() - 4]).ok_or_else(bad)?;
                let p = if self.device { &plain[..] } else { retcode(&plain) };
                let p = p.strip_prefix(&self.ver.header()[..]).unwrap_or(p);
                Ok((cmd, p.to_vec()))
            }
            (Ver::V33, [0, 0, 0x55, 0xAA]) => {
                let end = f.len() - 8;
                if crc32(&f[..end]) != u32::from_be_bytes(f[end..end + 4].try_into().unwrap()) {
                    return Err("a frame with a bad checksum".into());
                }
                let body = &f[16..end];
                let body = if self.device { body } else { retcode(body) };
                let body = body.strip_prefix(&self.ver.header()[..]).unwrap_or(body);
                if body.is_empty() {
                    return Ok((cmd, vec![]));
                }
                Ok((cmd, ecb_decrypt(&self.key, body).ok_or_else(bad)?))
            }
            (Ver::V34, [0, 0, 0x55, 0xAA]) => {
                if f.len() < 16 + 32 + 4 {
                    return Err("a frame too short to read".into());
                }
                let end = f.len() - 36;
                if hmac(&self.key, &f[..end])[..] != f[end..end + 32] {
                    return Err(bad());
                }
                let body = &f[16..end];
                let body = if self.device { body } else { retcode(body) };
                if body.is_empty() {
                    return Ok((cmd, vec![]));
                }
                let plain = ecb_decrypt(&self.key, body).ok_or_else(bad)?;
                let p = plain.strip_prefix(&self.ver.header()[..]).unwrap_or(&plain);
                Ok((cmd, p.to_vec()))
            }
            _ => Err(format!("a frame for another protocol version than {}", self.ver.name())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8; 16] = b"0123456789abcdef";

    #[test]
    fn crc_and_ecb() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let e = ecb_encrypt(KEY, b"hello", true);
        assert_eq!(e.len(), 16);
        assert_eq!(ecb_decrypt(KEY, &e).unwrap(), b"hello");
        assert!(ecb_decrypt(b"fedcba9876543210", &e).is_none_or(|p| p != b"hello"));
        assert_eq!(ecb_encrypt(KEY, &[7; 16], true).len(), 32);
    }

    #[test]
    fn frames_round_trip_in_every_version() {
        for ver in [Ver::V33, Ver::V34, Ver::V35] {
            let mut client = Codec::new(ver, *KEY);
            let mut device = Codec::new(ver, *KEY);
            device.device = true;
            for (cmd, body) in
                [(DP_QUERY, &b"{\"devId\":\"x\"}"[..]), (CONTROL_NEW, b"{\"dps\":{\"1\":true}}"), (CONTROL, b"")]
            {
                let f = client.encode(cmd, body, [9; 12]);
                assert_eq!(frame_len(&f), Some(Ok(f.len())), "{ver:?}");
                assert!(frame_len(&f[..10]).is_none());
                assert_eq!(device.decode(&f).unwrap(), (cmd, body.to_vec()), "{ver:?} {cmd}");
                let back = device.encode(cmd, body, [3; 12]);
                assert_eq!(client.decode(&back).unwrap(), (cmd, body.to_vec()), "{ver:?} {cmd}");
            }
            // The wrong key doesn't read.
            let other = Codec::new(ver, *b"fedcba9876543210");
            let f = client.encode(DP_QUERY, b"{}", [1; 12]);
            assert!(
                other.decode(&f).is_ok_and(|p| p.1 != b"{}")
                    || other.decode(&f).is_err_and(|e| e.contains("local key"))
            );
        }
        assert_eq!(frame_len(b"junk and more"), Some(Err(())));
    }

    #[test]
    fn version_header_placement() {
        let mut c = Codec::new(Ver::V33, *KEY);
        let f = c.encode(CONTROL, b"{}", [0; 12]);
        assert_eq!(&f[16..19], b"3.3");
        let f = c.encode(DP_QUERY, b"{}", [0; 12]);
        assert_ne!(&f[16..19], b"3.3");
        // 3.4 hides it inside.
        let mut c = Codec::new(Ver::V34, *KEY);
        let f = c.encode(CONTROL_NEW, b"{}", [0; 12]);
        let plain = ecb_decrypt(KEY, &f[16..f.len() - 36]).unwrap();
        assert_eq!(&plain[..3], b"3.4");
    }

    #[test]
    fn session_keys() {
        let local = *b"0123456789abcdef";
        let remote = *b"fedcba9876543210";
        let k34 = session_key(Ver::V34, KEY, &local, &remote);
        let mut x = [0u8; 16];
        for i in 0..16 {
            x[i] = local[i] ^ remote[i];
        }
        assert_eq!(k34.to_vec(), ecb_encrypt(KEY, &x, false));
        let k35 = session_key(Ver::V35, KEY, &local, &remote);
        assert_eq!(k35.to_vec(), gcm_encrypt(KEY, &local[..12], &[], &x)[..16].to_vec());
        assert_ne!(k34, k35);
    }
}
