//! TP-Link Kasa and Tapo devices on the local network: the packets, without any I/O.
//!
//! Two generations:
//!
//! - **IOT** (Kasa plugs, switches, power strips and bulbs from before about 2021): JSON
//!   commands on TCP 9999, each framed with a 4-byte big-endian length and scrambled with an
//!   XOR autokey that starts at 171. The same JSON, scrambled but unframed, broadcast to UDP
//!   9999 is how they're found.
//! - **KLAP** (Tapo, and Kasa models and firmware since): JSON in HTTP POSTs to
//!   `/app/request`, AES-128-CBC encrypted with keys from a two-step handshake keyed by the
//!   TP-Link account's email and password, or a factory default when the device was set up
//!   without an account. They answer a 16-byte query on UDP 20002 with what they are and which
//!   handshake they speak. Tapo models speak the SMART JSON (`{"method": ...}`), Kasa ones
//!   the IOT JSON.
//!
//! Written from the protocols as open-source clients document them.

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use md5::Md5;
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha256};

/// IOT devices: commands on TCP, discovery on UDP.
pub const IOT_PORT: u16 = 9999;
/// KLAP devices answer [`DISCOVERY_QUERY`] here.
pub const DISCOVERY_PORT: u16 = 20002;
/// The IOT command every device answers: what it is and its state.
pub const SYSINFO: &str = r#"{"system":{"get_sysinfo":{}}}"#;
/// The query KLAP devices answer on UDP 20002: version 2, discovery, no body, its checksum.
pub const DISCOVERY_QUERY: [u8; 16] = [0x02, 0, 0, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0x46, 0x3c, 0xb5, 0xd3];
/// The accounts tried after the user's: none (set up without one), and TP-Link's factory
/// defaults for Kasa and Tapo.
pub const DEFAULT_ACCOUNTS: [(&str, &str); 3] =
    [("", ""), ("kasa@tp-link.net", "kasaSetup"), ("test@tp-link.net", "test")];

const KEY0: u8 = 171;
/// The largest IOT answer read (a power strip's or a bulb's sysinfo is a few kB).
pub const MAX_FRAME: usize = 64 * 1024;

/// IOT scrambling: each byte XORs the previous scrambled byte, starting from 171.
pub fn xor_encrypt(plain: &[u8]) -> Vec<u8> {
    let mut key = KEY0;
    plain
        .iter()
        .map(|&b| {
            key ^= b;
            key
        })
        .collect()
}

pub fn xor_decrypt(scrambled: &[u8]) -> Vec<u8> {
    let mut key = KEY0;
    scrambled
        .iter()
        .map(|&b| {
            let p = key ^ b;
            key = b;
            p
        })
        .collect()
}

/// An IOT command as sent on TCP: its length, then the scrambled JSON.
pub fn frame(plain: &[u8]) -> Vec<u8> {
    let mut out = (plain.len() as u32).to_be_bytes().to_vec();
    out.extend(xor_encrypt(plain));
    out
}

/// The length a TCP frame's 4-byte header announces, if it's believable.
pub fn frame_len(header: &[u8]) -> Option<usize> {
    let n = u32::from_be_bytes(header.get(..4)?.try_into().ok()?) as usize;
    (n <= MAX_FRAME).then_some(n)
}

/// How to talk to a device that answered discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    /// IOT JSON on TCP 9999.
    Xor,
    /// KLAP over HTTP: version 1 hashes with MD5, version 2 with SHA.
    Klap { version: u8, port: u16 },
    /// A handshake this crate doesn't speak (`AES`: older Tapo firmware's), by name.
    Other(String),
}

/// A device that answered discovery.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub transport: Transport,
    /// True for the SMART JSON (`{"method": ...}`), false for IOT's.
    pub smart: bool,
    /// `IOT.SMARTPLUGSWITCH`, `IOT.SMARTBULB`, `SMART.TAPOPLUG`, `SMART.KASASWITCH`...
    pub device_type: String,
    /// `HS110(US)`, `P110(EU)`...
    pub model: String,
    /// `aa:bb:cc:dd:ee:ff`.
    pub mac: Option<String>,
    pub device_id: Option<String>,
    /// IOT: the whole sysinfo it answered with, so it needn't be asked again.
    pub sysinfo: Option<Value>,
}

/// An IOT device's answer to [`SYSINFO`] broadcast on UDP 9999.
pub fn parse_iot_answer(data: &[u8]) -> Option<Found> {
    let v: Value = serde_json::from_slice(&xor_decrypt(data)).ok()?;
    let info = v.get("system")?.get("get_sysinfo")?;
    let device_type = info.get("mic_type").or_else(|| info.get("type")).and_then(Value::as_str)?.to_string();
    Some(Found {
        transport: Transport::Xor,
        smart: false,
        model: info.get("model").and_then(Value::as_str).unwrap_or(&device_type).to_string(),
        mac: info.get("mac").or_else(|| info.get("mic_mac")).and_then(Value::as_str).and_then(mac),
        device_id: info.get("deviceId").and_then(Value::as_str).map(str::to_owned),
        device_type,
        sysinfo: Some(info.clone()),
    })
}

/// A KLAP-era device's answer to [`DISCOVERY_QUERY`]: a 16-byte header, then JSON.
pub fn parse_discovery_answer(data: &[u8]) -> Option<Found> {
    if data.first() != Some(&2) {
        return None;
    }
    let v: Value = serde_json::from_slice(data.get(16..)?).ok()?;
    let r = v.get("result")?;
    let device_type = r.get("device_type").and_then(Value::as_str)?.to_string();
    let schm = r.get("mgt_encrypt_schm");
    let kind = schm.and_then(|s| s.get("encrypt_type")).and_then(Value::as_str).unwrap_or("KLAP");
    let transport = if kind.eq_ignore_ascii_case("KLAP") {
        let version = schm.and_then(|s| s.get("lv")).and_then(Value::as_u64).unwrap_or(1).clamp(1, 2) as u8;
        let port = schm.and_then(|s| s.get("http_port")).and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok());
        Transport::Klap { version, port: port.filter(|&p| p != 0).unwrap_or(80) }
    } else {
        Transport::Other(kind.chars().filter(char::is_ascii_alphanumeric).take(16).collect())
    };
    Some(Found {
        transport,
        smart: device_type.starts_with("SMART."),
        model: r.get("device_model").and_then(Value::as_str).unwrap_or(&device_type).to_string(),
        mac: r.get("mac").and_then(Value::as_str).and_then(mac),
        device_id: r.get("device_id").and_then(Value::as_str).map(str::to_owned),
        device_type,
        sysinfo: None,
    })
}

/// A MAC address in any common spelling as `aa:bb:cc:dd:ee:ff`.
pub fn mac(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-' | '.')).collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let lower = hex.to_ascii_lowercase();
    Some((0..6).map(|i| &lower[i * 2..i * 2 + 2]).collect::<Vec<_>>().join(":"))
}

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// The account's part of every KLAP key.
pub fn auth_hash(version: u8, email: &str, password: &str) -> Vec<u8> {
    if version >= 2 {
        sha256(&[&Sha1::digest(email.as_bytes()), &Sha1::digest(password.as_bytes())]).to_vec()
    } else {
        Md5::digest([Md5::digest(email.as_bytes()), Md5::digest(password.as_bytes())].concat()).to_vec()
    }
}

/// What the device sends back in handshake 1 to prove it knows the account.
pub fn device_proof(version: u8, local_seed: &[u8], remote_seed: &[u8], auth: &[u8]) -> [u8; 32] {
    if version >= 2 { sha256(&[local_seed, remote_seed, auth]) } else { sha256(&[local_seed, auth]) }
}

/// What the client sends in handshake 2 to prove it knows the account.
pub fn client_proof(version: u8, local_seed: &[u8], remote_seed: &[u8], auth: &[u8]) -> [u8; 32] {
    if version >= 2 { sha256(&[remote_seed, local_seed, auth]) } else { sha256(&[remote_seed, auth]) }
}

/// Which account a device's handshake-1 answer (`remote_seed`, `proof`) was made with: the
/// user's (`email`, `password`), else one of [`DEFAULT_ACCOUNTS`]. Its auth hash.
pub fn account_for(
    version: u8,
    local_seed: &[u8],
    remote_seed: &[u8],
    proof: &[u8],
    email: &str,
    password: &str,
) -> Option<Vec<u8>> {
    std::iter::once((email, password))
        .chain(DEFAULT_ACCOUNTS)
        .map(|(e, p)| auth_hash(version, e, p))
        .find(|auth| device_proof(version, local_seed, remote_seed, auth) == proof)
}

/// `TP_SESSIONID=…` from a handshake-1 answer's `Set-Cookie`, to send back as `Cookie`.
pub fn session_cookie(set_cookie: &str) -> Option<String> {
    set_cookie
        .split(';')
        .map(str::trim)
        .find(|p| p.starts_with("TP_SESSIONID="))
        .filter(|p| p.len() > "TP_SESSIONID=".len() && p.len() < 256)
        .map(str::to_owned)
}

/// The keys of one KLAP session, from both seeds and the account.
#[derive(Clone)]
pub struct Session {
    key: [u8; 16],
    iv: [u8; 12],
    seq: i32,
    sig: [u8; 28],
}

impl Session {
    pub fn new(local_seed: &[u8], remote_seed: &[u8], auth: &[u8]) -> Self {
        let key = sha256(&[b"lsk", local_seed, remote_seed, auth]);
        let iv = sha256(&[b"iv", local_seed, remote_seed, auth]);
        let sig = sha256(&[b"ldk", local_seed, remote_seed, auth]);
        Session {
            key: key[..16].try_into().expect("16"),
            iv: iv[..12].try_into().expect("12"),
            seq: i32::from_be_bytes(iv[28..].try_into().expect("4")),
            sig: sig[..28].try_into().expect("28"),
        }
    }

    /// The sequence number of the last request.
    pub fn seq(&self) -> i32 {
        self.seq
    }

    fn iv_for(&self, seq: i32) -> [u8; 16] {
        let mut iv = [0u8; 16];
        iv[..12].copy_from_slice(&self.iv);
        iv[12..].copy_from_slice(&seq.to_be_bytes());
        iv
    }

    fn signature(&self, seq: i32, ciphertext: &[u8]) -> [u8; 32] {
        sha256(&[&self.sig, &seq.to_be_bytes(), ciphertext])
    }

    /// A request's body, and its sequence number for `/app/request?seq=`.
    pub fn encrypt(&mut self, plain: &[u8]) -> (i32, Vec<u8>) {
        self.seq = self.seq.wrapping_add(1);
        (self.seq, self.seal(self.seq, plain))
    }

    /// The answer to request `seq`: a signature (not checked; the device doesn't sign its
    /// answers with anything a client could check apart from the decryption working), then
    /// the ciphertext.
    pub fn decrypt(&self, seq: i32, body: &[u8]) -> Option<Vec<u8>> {
        cbc_decrypt(&self.key, self.iv_for(seq), body.get(32..)?)
    }

    /// Device side: a request's plain text, if its signature holds.
    pub fn open(&self, seq: i32, body: &[u8]) -> Option<Vec<u8>> {
        let (signature, ciphertext) = (body.get(..32)?, body.get(32..)?);
        (signature == self.signature(seq, ciphertext)).then(|| cbc_decrypt(&self.key, self.iv_for(seq), ciphertext))?
    }

    /// A signed, encrypted body for sequence number `seq` (device answers use the request's).
    pub fn seal(&self, seq: i32, plain: &[u8]) -> Vec<u8> {
        let ciphertext = cbc_encrypt(&self.key, self.iv_for(seq), plain);
        [&self.signature(seq, &ciphertext)[..], &ciphertext].concat()
    }
}

fn cbc_encrypt(key: &[u8; 16], iv: [u8; 16], plain: &[u8]) -> Vec<u8> {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let pad = 16 - plain.len() % 16;
    let mut data = plain.to_vec();
    data.extend(std::iter::repeat_n(pad as u8, pad));
    let mut prev = iv;
    for chunk in data.chunks_mut(16) {
        for (b, p) in chunk.iter_mut().zip(prev) {
            *b ^= p;
        }
        cipher.encrypt_block(GenericArray::from_mut_slice(chunk));
        prev.copy_from_slice(chunk);
    }
    data
}

fn cbc_decrypt(key: &[u8; 16], iv: [u8; 16], ciphertext: &[u8]) -> Option<Vec<u8>> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return None;
    }
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut out = ciphertext.to_vec();
    let mut prev = iv;
    for chunk in out.chunks_mut(16) {
        let this: [u8; 16] = (*chunk).try_into().expect("16");
        cipher.decrypt_block(GenericArray::from_mut_slice(chunk));
        for (b, p) in chunk.iter_mut().zip(prev) {
            *b ^= p;
        }
        prev = this;
    }
    let pad = usize::from(*out.last()?);
    if !(1..=16).contains(&pad) || !out[out.len() - pad..].iter().all(|&b| usize::from(b) == pad) {
        return None;
    }
    out.truncate(out.len() - pad);
    Some(out)
}

/// Standard base64 (Tapo sends names and Wi-Fi networks in it), as text.
pub fn base64_text(s: &str) -> Option<String> {
    let mut bits = 0u32;
    let mut n = 0;
    let mut out = Vec::new();
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
            bits &= (1 << n) - 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Standard base64, for fakes and tests that play a Tapo device.
pub fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scrambles_like_every_other_client() {
        let s = xor_encrypt(SYSINFO.as_bytes());
        let hex: String = s.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "d0f281f88bff9af7d5ef94b6d1b4c09fec95e68fe187e8caf08bf68bf6");
        assert_eq!(xor_decrypt(&s), SYSINFO.as_bytes());
        let f = frame(b"{}");
        assert_eq!(frame_len(&f), Some(2));
        assert_eq!(xor_decrypt(&f[4..]), b"{}");
        assert_eq!(frame_len(&[0xff, 0, 0, 0]), None, "16 MB isn't a sysinfo");
    }

    #[test]
    fn reads_both_discovery_answers() {
        let info = json!({"system": {"get_sysinfo": {"model": "HS110(US)", "mic_type": "IOT.SMARTPLUGSWITCH",
            "mac": "50:C7:BF:00:11:22", "deviceId": "8006ABC", "alias": "Lamp", "relay_state": 1}}});
        let f = parse_iot_answer(&xor_encrypt(info.to_string().as_bytes())).unwrap();
        assert_eq!((f.transport, f.smart, f.model.as_str()), (Transport::Xor, false, "HS110(US)"));
        assert_eq!(f.mac.as_deref(), Some("50:c7:bf:00:11:22"));
        assert_eq!(f.sysinfo.unwrap()["alias"], "Lamp");
        assert!(parse_iot_answer(b"junk").is_none());

        let answer = |schm: Value, ty: &str| {
            let body = json!({"error_code": 0, "result": {"device_type": ty, "device_model": "P110(EU)",
                "mac": "AA-BB-CC-00-11-22", "device_id": "80ABCD", "mgt_encrypt_schm": schm}});
            let mut p = vec![2, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            p.extend(body.to_string().into_bytes());
            parse_discovery_answer(&p).unwrap()
        };
        let f = answer(json!({"encrypt_type": "KLAP", "http_port": 80, "lv": 2}), "SMART.TAPOPLUG");
        assert_eq!((f.transport, f.smart), (Transport::Klap { version: 2, port: 80 }, true));
        assert_eq!(f.mac.as_deref(), Some("aa:bb:cc:00:11:22"));
        let f = answer(json!({"encrypt_type": "KLAP", "http_port": 80}), "IOT.SMARTPLUGSWITCH");
        assert_eq!((f.transport, f.smart), (Transport::Klap { version: 1, port: 80 }, false));
        let f = answer(json!({"encrypt_type": "AES", "http_port": 80}), "SMART.TAPOBULB");
        assert_eq!(f.transport, Transport::Other("AES".into()));
        assert!(parse_discovery_answer(&DISCOVERY_QUERY).is_none(), "its own query isn't an answer");
    }

    #[test]
    fn handshake_finds_the_account_and_both_ends_agree() {
        for version in [1, 2] {
            let (local, remote) = ([1u8; 16], [2u8; 16]);
            // A device set up with the Kasa app's factory account.
            let device_auth = auth_hash(version, "kasa@tp-link.net", "kasaSetup");
            let proof = device_proof(version, &local, &remote, &device_auth);
            let auth = account_for(version, &local, &remote, &proof, "me@example.com", "wrong").unwrap();
            assert_eq!(auth, device_auth);
            assert!(account_for(version, &local, &remote, &[0; 32], "me@example.com", "wrong").is_none());
            assert_ne!(client_proof(version, &local, &remote, &auth), proof);

            let mut client = Session::new(&local, &remote, &auth);
            let device = Session::new(&local, &remote, &device_auth);
            let start = client.seq();
            let (seq, body) = client.encrypt(br#"{"method":"get_device_info"}"#);
            assert_eq!(seq, start.wrapping_add(1));
            assert_eq!(device.open(seq, &body).unwrap(), br#"{"method":"get_device_info"}"#);
            assert!(device.open(seq + 1, &body).is_none(), "the sequence number is signed");
            let mut tampered = body.clone();
            *tampered.last_mut().unwrap() ^= 1;
            assert!(device.open(seq, &tampered).is_none());
            let answer = device.seal(seq, br#"{"error_code":0}"#);
            assert_eq!(client.decrypt(seq, &answer).unwrap(), br#"{"error_code":0}"#);
            // Exactly a block of padding when the text fills whole blocks.
            assert_eq!(client.decrypt(seq, &device.seal(seq, &[b'x'; 32])).unwrap(), [b'x'; 32]);
        }
        assert_ne!(auth_hash(1, "a", "b"), auth_hash(2, "a", "b"));
        assert_eq!(auth_hash(1, "a", "b").len(), 16);
    }

    #[test]
    fn cookies_names_and_macs() {
        assert_eq!(session_cookie("TP_SESSIONID=ABC123;TIMEOUT=86400").as_deref(), Some("TP_SESSIONID=ABC123"));
        assert_eq!(session_cookie("TIMEOUT=86400"), None);
        assert_eq!(base64_text(&base64("Living Room ✓".as_bytes())).as_deref(), Some("Living Room ✓"));
        assert_eq!(base64_text("TGFtcA=="), Some("Lamp".into()));
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64_text("not base64!"), None);
        assert_eq!(mac("50C7BF001122").as_deref(), Some("50:c7:bf:00:11:22"));
        assert_eq!(mac("50:C7:BF:00:11"), None);
    }
}
