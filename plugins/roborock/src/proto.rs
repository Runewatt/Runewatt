//! The Roborock local protocol on TCP port 58867, as the python-roborock project documents it.
//!
//! Every message on the connection is a 4-byte big-endian length, then: the version (`1.0` or
//! `L01`), a sequence number, a random number, a Unix timestamp (each a big-endian u32), the
//! protocol (u16), then for messages that carry one a payload length (u16) and the encrypted
//! payload, and a CRC-32 of everything from the version on. Hello and ping messages carry no
//! payload.
//!
//! - `1.0`: AES-128-ECB with PKCS#7 padding, keyed with the MD5 of the scrambled timestamp,
//!   the device's local key and a fixed salt, so the key changes with every message.
//! - `L01`: AES-256-GCM, keyed with the SHA-256 of the same, a nonce from the sequence number,
//!   random number and timestamp, and the hello's two nonces in the associated data, so a
//!   message only opens on the connection it was made for.
//!
//! Requests travel as protocol 4 with `{"dps":{"101":"<request JSON>"},"t":<time>}`; answers
//! carry `"102"` with `{"id":..., "result":...}` or an `"error"`.

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, Payload};
use md5::Md5;
use runewatt_plugin_sdk::serde_json;
use sha2::{Digest, Sha256};

pub const PORT: u16 = 58867;
/// Where robots broadcast who and where they are.
pub const BROADCAST_PORT: u16 = 58866;
const SALT: &[u8] = b"TXdfu$jyZ#TZHsg4";
/// The key every robot encrypts its broadcasts with.
const BROADCAST_KEY: &[u8; 16] = b"qWKYcdQWrbm9hPqe";

pub const HELLO_REQUEST: u16 = 0;
pub const HELLO_RESPONSE: u16 = 1;
pub const PING_REQUEST: u16 = 2;
pub const PING_RESPONSE: u16 = 3;
pub const GENERAL_REQUEST: u16 = 4;

/// The header: version, sequence, random, timestamp and protocol.
const HEADER: usize = 3 + 4 + 4 + 4 + 2;
/// The largest message accepted (map data, which this plugin never asks for, is the biggest).
pub const MAX_MESSAGE: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ver {
    V1,
    L01,
}

impl Ver {
    pub fn tag(self) -> &'static [u8; 3] {
        match self {
            Ver::V1 => b"1.0",
            Ver::L01 => b"L01",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Ver::V1 => "1.0",
            Ver::L01 => "L01",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Msg {
    pub ver: Ver,
    pub seq: u32,
    pub random: u32,
    pub ts: u32,
    pub protocol: u16,
    pub payload: Option<Vec<u8>>,
}

/// The timestamp's eight hex digits, reordered as the key derivation wants them.
pub fn encode_timestamp(ts: u32) -> [u8; 8] {
    let hex = format!("{ts:08x}");
    let h = hex.as_bytes();
    let mut out = [0u8; 8];
    for (o, i) in out.iter_mut().zip([5, 6, 3, 7, 1, 2, 0, 4]) {
        *o = h[i];
    }
    out
}

fn key_input(ts: u32, local_key: &str) -> Vec<u8> {
    [&encode_timestamp(ts)[..], local_key.as_bytes(), SALT].concat()
}

fn v1_key(ts: u32, local_key: &str) -> [u8; 16] {
    Md5::digest(key_input(ts, local_key)).into()
}

fn l01_key(ts: u32, local_key: &str) -> [u8; 32] {
    Sha256::digest(key_input(ts, local_key)).into()
}

fn l01_iv(seq: u32, random: u32, ts: u32) -> [u8; 12] {
    let d = Sha256::digest([seq.to_be_bytes(), random.to_be_bytes(), ts.to_be_bytes()].concat());
    d[..12].try_into().unwrap()
}

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for b in data {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

pub fn ecb_encrypt(key: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let n = 16 - data.len() % 16;
    let mut out = data.to_vec();
    out.extend(std::iter::repeat_n(n as u8, n));
    let c = Aes128::new(GenericArray::from_slice(key));
    for b in out.as_chunks_mut::<16>().0 {
        c.encrypt_block(GenericArray::from_mut_slice(&mut b[..]));
    }
    out
}

pub fn ecb_decrypt(key: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || !data.len().is_multiple_of(16) {
        return None;
    }
    let mut out = data.to_vec();
    let c = Aes128::new(GenericArray::from_slice(key));
    for b in out.as_chunks_mut::<16>().0 {
        c.decrypt_block(GenericArray::from_mut_slice(&mut b[..]));
    }
    let n = usize::from(*out.last()?);
    if n == 0 || n > 16 || out[out.len() - n..].iter().any(|b| usize::from(*b) != n) {
        return None;
    }
    out.truncate(out.len() - n);
    Some(out)
}

fn gcm(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(GenericArray::from_slice(key))
}

/// Encrypts and decrypts one connection's messages.
#[derive(Clone, Debug)]
pub struct Codec {
    pub local_key: String,
    /// The random number this side's hello carried.
    pub connect_nonce: u32,
    /// The random number the device's hello answer carried, once there was one.
    pub ack_nonce: Option<u32>,
}

impl Codec {
    pub fn new(local_key: &str, connect_nonce: u32) -> Codec {
        Codec { local_key: local_key.to_string(), connect_nonce, ack_nonce: None }
    }

    fn aad(&self, m: &Msg) -> Vec<u8> {
        let mut a = m.seq.to_be_bytes().to_vec();
        a.extend(self.connect_nonce.to_be_bytes());
        if let Some(n) = self.ack_nonce {
            a.extend(n.to_be_bytes());
        }
        a.extend(m.random.to_be_bytes());
        a.extend(m.ts.to_be_bytes());
        a
    }

    fn seal(&self, m: &Msg, plain: &[u8]) -> Vec<u8> {
        match m.ver {
            Ver::V1 => ecb_encrypt(&v1_key(m.ts, &self.local_key), plain),
            Ver::L01 => {
                let iv = l01_iv(m.seq, m.random, m.ts);
                let aad = self.aad(m);
                gcm(&l01_key(m.ts, &self.local_key))
                    .encrypt(GenericArray::from_slice(&iv), Payload { msg: plain, aad: &aad })
                    .expect("AES-GCM encryption")
            }
        }
    }

    fn open(&self, m: &Msg, sealed: &[u8]) -> Option<Vec<u8>> {
        match m.ver {
            Ver::V1 => ecb_decrypt(&v1_key(m.ts, &self.local_key), sealed),
            Ver::L01 => {
                let iv = l01_iv(m.seq, m.random, m.ts);
                let aad = self.aad(m);
                gcm(&l01_key(m.ts, &self.local_key))
                    .decrypt(GenericArray::from_slice(&iv), Payload { msg: sealed, aad: &aad })
                    .ok()
            }
        }
    }

    /// The message as sent on the connection, length first.
    pub fn encode(&self, m: &Msg) -> Vec<u8> {
        let mut body = m.ver.tag().to_vec();
        body.extend(m.seq.to_be_bytes());
        body.extend(m.random.to_be_bytes());
        body.extend(m.ts.to_be_bytes());
        body.extend(m.protocol.to_be_bytes());
        if let Some(p) = &m.payload {
            let sealed = self.seal(m, p);
            body.extend((sealed.len() as u16).to_be_bytes());
            body.extend(sealed);
        }
        let crc = crc32(&body);
        body.extend(crc.to_be_bytes());
        let mut out = (body.len() as u32).to_be_bytes().to_vec();
        out.extend(body);
        out
    }

    /// One message (without its length), checked and decrypted.
    pub fn decode(&self, body: &[u8]) -> Result<Msg, String> {
        if body.len() < HEADER {
            return Err("a message too short to read".into());
        }
        let ver = match &body[..3] {
            b"1.0" => Ver::V1,
            b"L01" => Ver::L01,
            other => return Err(format!("a message in protocol {}", String::from_utf8_lossy(other))),
        };
        let u32_at = |i: usize| u32::from_be_bytes(body[i..i + 4].try_into().unwrap());
        let mut m = Msg {
            ver,
            seq: u32_at(3),
            random: u32_at(7),
            ts: u32_at(11),
            protocol: u16::from_be_bytes([body[15], body[16]]),
            payload: None,
        };
        let rest = &body[HEADER..];
        // No payload: nothing more, or only the checksum.
        if rest.is_empty() {
            return Ok(m);
        }
        if rest.len() == 4 {
            if crc32(&body[..HEADER]) != u32::from_be_bytes(rest.try_into().unwrap()) {
                return Err("a message whose checksum doesn't match".into());
            }
            return Ok(m);
        }
        if rest.len() < 2 {
            return Err("a message cut short".into());
        }
        let len = usize::from(u16::from_be_bytes([rest[0], rest[1]]));
        let end = HEADER + 2 + len;
        if body.len() < end {
            return Err("a message cut short".into());
        }
        if body.len() >= end + 4 && crc32(&body[..end]) != u32::from_be_bytes(body[end..end + 4].try_into().unwrap()) {
            return Err("a message whose checksum doesn't match".into());
        }
        let sealed = &body[HEADER + 2..end];
        m.payload = Some(if sealed.is_empty() {
            vec![]
        } else {
            self.open(&m, sealed).ok_or_else(|| "a message that doesn't open with the local key".to_string())?
        });
        Ok(m)
    }
}

/// The next whole message from a stream (without its length), or None until more arrives.
/// Bytes that can't be the start of a message are skipped.
pub fn take(buf: &mut Vec<u8>) -> Option<Vec<u8>> {
    loop {
        if buf.len() < 7 {
            return None;
        }
        let len = u32::from_be_bytes(buf[..4].try_into().unwrap()) as usize;
        let good = (HEADER..=MAX_MESSAGE).contains(&len) && matches!(&buf[4..7], b"1.0" | b"L01");
        if !good {
            // Resynchronize on the next length followed by a version.
            let next = (1..buf.len().saturating_sub(6)).find(|&i| matches!(&buf[i + 4..i + 7], b"1.0" | b"L01"));
            match next {
                Some(i) => {
                    buf.drain(..i);
                }
                None => {
                    let keep = buf.len().min(6);
                    buf.drain(..buf.len() - keep);
                    return None;
                }
            }
            continue;
        }
        if buf.len() < 4 + len {
            return None;
        }
        let m = buf[4..4 + len].to_vec();
        buf.drain(..4 + len);
        return Some(m);
    }
}

/// A request's payload.
pub fn request(id: u32, method: &str, params: &serde_json::Value, ts: u32) -> Vec<u8> {
    let inner = serde_json::json!({ "id": id, "method": method, "params": params });
    serde_json::json!({ "dps": { "101": inner.to_string() }, "t": ts }).to_string().into_bytes()
}

/// What a robot's broadcast says: its device id and address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    pub duid: String,
    pub ip: String,
}

/// A broadcast from UDP 58866, or None for anything else.
pub fn broadcast(data: &[u8]) -> Option<Heard> {
    let plain = match data.get(..3)? {
        b"L01" => {
            // version, two fields, length, payload, checksum
            let len = usize::from(u16::from_be_bytes(data.get(9..11)?.try_into().ok()?));
            let end = 11 + len;
            let sealed = data.get(11..end)?;
            let crc = data.get(end..end + 4)?;
            if crc32(&data[..end]) != u32::from_be_bytes(crc.try_into().ok()?) || sealed.len() < 16 {
                return None;
            }
            let key: [u8; 32] = Sha256::digest(BROADCAST_KEY).into();
            let iv = &Sha256::digest(&data[..9])[..12];
            gcm(&key).decrypt(GenericArray::from_slice(iv), Payload { msg: sealed, aad: &[] }).ok()?
        }
        _ => {
            // version, sequence, protocol, length, payload, checksum
            let len = usize::from(u16::from_be_bytes(data.get(9..11)?.try_into().ok()?));
            let end = 11 + len;
            let sealed = data.get(11..end)?;
            let crc = data.get(end..end + 4)?;
            if crc32(&data[..end]) != u32::from_be_bytes(crc.try_into().ok()?) {
                return None;
            }
            ecb_decrypt(BROADCAST_KEY, sealed)?
        }
    };
    let v: serde_json::Value = serde_json::from_slice(&plain).ok()?;
    let duid = v["duid"].as_str()?.trim().to_string();
    let ip = v["ip"].as_str()?.trim().to_string();
    (!duid.is_empty() && !ip.is_empty()).then_some(Heard { duid, ip })
}

/// A broadcast as a robot sends it, for tests.
#[cfg(test)]
pub fn make_broadcast(ver: Ver, duid: &str, ip: &str) -> Vec<u8> {
    let json = serde_json::json!({ "duid": duid, "ip": ip, "version": ver.name() }).to_string();
    let mut d = ver.tag().to_vec();
    d.extend([0, 0, 0, 1, 0, 1]);
    let sealed = match ver {
        Ver::V1 => ecb_encrypt(BROADCAST_KEY, json.as_bytes()),
        Ver::L01 => {
            let key: [u8; 32] = Sha256::digest(BROADCAST_KEY).into();
            let iv = &Sha256::digest(&d[..9])[..12];
            gcm(&key).encrypt(GenericArray::from_slice(iv), Payload { msg: json.as_bytes(), aad: &[] }).unwrap()
        }
    };
    d.extend((sealed.len() as u16).to_be_bytes());
    d.extend(sealed);
    let crc = crc32(&d);
    d.extend(crc.to_be_bytes());
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrambles_the_timestamp() {
        // 0x12345678: digits 5, 6, 3, 7, 1, 2, 0, 4.
        assert_eq!(&encode_timestamp(0x1234_5678), b"67482315");
        assert_eq!(&encode_timestamp(0xab), b"0a0b0000");
    }

    #[test]
    fn crc_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn ecb_round_trips_and_refuses_bad_padding() {
        let k = [7u8; 16];
        for n in [0, 1, 15, 16, 17, 100] {
            let data = vec![b'x'; n];
            let c = ecb_encrypt(&k, &data);
            assert_eq!(c.len() % 16, 0);
            assert_eq!(ecb_decrypt(&k, &c).unwrap(), data);
        }
        let c = ecb_encrypt(&k, b"hello");
        assert_eq!(ecb_decrypt(&[8u8; 16], &c), None);
        assert_eq!(ecb_decrypt(&k, &c[..15]), None);
    }

    fn msg(ver: Ver, payload: Option<&[u8]>) -> Msg {
        Msg { ver, seq: 123_456, random: 23_456, ts: 1_700_000_000, protocol: 4, payload: payload.map(<[u8]>::to_vec) }
    }

    #[test]
    fn messages_round_trip_in_both_versions() {
        for ver in [Ver::V1, Ver::L01] {
            let mut c = Codec::new("abcdefghijklmnop", 12_345);
            c.ack_nonce = Some(23_456);
            for payload in [None, Some(&b"{\"dps\":{}}"[..])] {
                let m = msg(ver, payload);
                let mut wire = c.encode(&m);
                let body = take(&mut wire).unwrap();
                assert!(wire.is_empty());
                assert_eq!(c.decode(&body).unwrap(), m, "{ver:?}");
            }
        }
    }

    #[test]
    fn a_hello_is_a_header_and_a_checksum() {
        let c = Codec::new("k", 1);
        let wire = c.encode(&Msg { ver: Ver::V1, seq: 1, random: 1, ts: 2, protocol: 0, payload: None });
        assert_eq!(wire.len(), 4 + 17 + 4);
        assert_eq!(&wire[..4], &[0, 0, 0, 21]);
        assert_eq!(&wire[4..7], b"1.0");
        // Without the checksum it reads too.
        assert_eq!(c.decode(&wire[4..21]).unwrap().protocol, 0);
    }

    #[test]
    fn the_wrong_key_or_a_changed_byte_is_refused() {
        for ver in [Ver::V1, Ver::L01] {
            let c = Codec::new("abcdefghijklmnop", 1);
            let m = msg(ver, Some(b"{\"dps\":{\"102\":\"x\"}}"));
            let wire = c.encode(&m);
            let wrong = Codec::new("ponmlkjihgfedcba", 1);
            assert!(wrong.decode(&wire[4..]).unwrap_err().contains("local key"), "{ver:?}");
            let mut bent = wire[4..].to_vec();
            bent[20] ^= 1;
            assert!(c.decode(&bent).unwrap_err().contains("checksum"), "{ver:?}");
        }
        // L01 messages only open on their own connection.
        let c = Codec::new("abcdefghijklmnop", 1);
        let wire = c.encode(&msg(Ver::L01, Some(b"{}")));
        assert!(Codec::new("abcdefghijklmnop", 2).decode(&wire[4..]).is_err());
    }

    #[test]
    fn takes_whole_messages_and_skips_junk() {
        let c = Codec::new("abcdefghijklmnop", 1);
        let a = c.encode(&msg(Ver::V1, Some(b"one")));
        let b = c.encode(&msg(Ver::V1, Some(b"two")));
        let mut buf = vec![9, 9, 9];
        buf.extend(&a);
        buf.extend(&b[..10]);
        let first = take(&mut buf).unwrap();
        assert_eq!(c.decode(&first).unwrap().payload.unwrap(), b"one");
        assert_eq!(take(&mut buf), None);
        buf.extend(&b[10..]);
        assert_eq!(c.decode(&take(&mut buf).unwrap()).unwrap().payload.unwrap(), b"two");
        assert!(buf.is_empty());
    }

    #[test]
    fn requests_nest_the_call_as_text() {
        let p = request(10_001, "get_status", &serde_json::json!([]), 1_700_000_000);
        assert_eq!(
            String::from_utf8(p).unwrap(),
            r#"{"dps":{"101":"{\"id\":10001,\"method\":\"get_status\",\"params\":[]}"},"t":1700000000}"#
        );
    }

    #[test]
    fn reads_broadcasts_in_both_versions() {
        for ver in [Ver::V1, Ver::L01] {
            let b = make_broadcast(ver, "1A2b3C4d5E6f", "192.168.1.50");
            assert_eq!(broadcast(&b), Some(Heard { duid: "1A2b3C4d5E6f".into(), ip: "192.168.1.50".into() }));
            let mut bent = b.clone();
            let n = bent.len();
            bent[n - 1] ^= 1;
            assert_eq!(broadcast(&bent), None);
        }
        assert_eq!(broadcast(b"runewatt"), None);
        assert_eq!(broadcast(b""), None);
    }
}
