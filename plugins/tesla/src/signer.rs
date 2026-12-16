//! Tesla's vehicle command protocol, as far as commands sent through the Fleet API need it:
//! the session handshake, signing a command, and opening the car's encrypted answer.
//!
//! Follows Tesla's published protocol description and its reference implementation
//! (github.com/teslamotors/vehicle-command, `pkg/protocol/protocol.md` and
//! `internal/authentication`), and is checked against that description's test vectors.
//!
//! - The app's key and the car's key agree on a shared secret (ECDH on P-256); the session key
//!   `K` is the first 16 bytes of SHA-1 of its x coordinate.
//! - The car answers a handshake with its session state (epoch, counter, clock), tagged with
//!   HMAC-SHA256 under `HMAC(K, "session info")`.
//! - A command carries metadata (signature type, domain, VIN, epoch, expiry, counter, flags) and
//!   is either HMAC-tagged under `HMAC(K, "authenticated command")` with its body in plain text,
//!   or, when the car supports it, sent "detached": the command's name stays readable for the
//!   Fleet API's scope checks and its parameters are encrypted with AES-128-GCM.
//! - Commands ask for an encrypted answer; it's opened with `K` and the request's own tag.
use crate::pb::{self, Msg, Val};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes128Gcm, Nonce};
use hmac::{Hmac, Mac};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use sha1::Sha1;
use sha2::{Digest, Sha256};

pub const DOMAIN_VCSEC: u8 = 2;
pub const DOMAIN_INFOTAINMENT: u8 = 3;

/// Used by the protocol description's test vectors only.
#[cfg(test)]
const SIG_AES_GCM_PERSONALIZED: u8 = 5;
const SIG_HMAC: u8 = 6;
const SIG_HMAC_PERSONALIZED: u8 = 8;
const SIG_AES_GCM_RESPONSE: u8 = 9;
const SIG_AES_GCM_DETACHED: u8 = 10;

const TAG_SIGNATURE_TYPE: u8 = 0;
const TAG_DOMAIN: u8 = 1;
const TAG_PERSONALIZATION: u8 = 2;
const TAG_EPOCH: u8 = 3;
const TAG_EXPIRES_AT: u8 = 4;
const TAG_COUNTER: u8 = 5;
const TAG_CHALLENGE: u8 = 6;
const TAG_FLAGS: u8 = 7;
const TAG_REQUEST_HASH: u8 = 8;
const TAG_FAULT: u8 = 9;
const TAG_COMMAND_PREFIX: u8 = 10;
const TAG_END: u8 = 255;

/// Ask the car to encrypt its answer (`FLAG_ENCRYPT_RESPONSE`).
pub const FLAG_ENCRYPT_RESPONSE: u32 = 1 << 1;
/// How long a signed command stays valid. The car refuses more than 30 seconds.
pub const LIFETIME_MS: u64 = 15_000;

type HmacSha256 = Hmac<Sha256>;

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut m = <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC takes any key length");
    for p in parts {
        m.update(p);
    }
    m.finalize().into_bytes().into()
}

/// The app's own key pair: one P-256 key for every car it's paired with.
pub struct Key(SecretKey);

impl Key {
    /// A key from 32 random bytes, or `None` for the rare value that isn't a valid scalar.
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        SecretKey::from_slice(b).ok().map(Self)
    }
    /// The public key as an uncompressed point (`04 || X || Y`, 65 bytes).
    pub fn public(&self) -> Vec<u8> {
        self.0.public_key().to_encoded_point(false).as_bytes().to_vec()
    }
    /// The session key `K` shared with a car's public key.
    pub fn session_key(&self, peer: &[u8]) -> Option<[u8; 16]> {
        let peer = PublicKey::from_sec1_bytes(peer).ok()?;
        let shared = p256::ecdh::diffie_hellman(self.0.to_nonzero_scalar(), peer.as_affine());
        let digest = Sha1::digest(shared.raw_secret_bytes());
        let mut k = [0u8; 16];
        k.copy_from_slice(&digest[..16]);
        Some(k)
    }
}

/// Signature metadata: tag, length, value, in increasing tag order.
#[derive(Default)]
struct Meta(Vec<u8>);

impl Meta {
    fn add(&mut self, tag: u8, v: &[u8]) {
        debug_assert!(v.len() <= 255);
        self.0.push(tag);
        self.0.push(v.len() as u8);
        self.0.extend_from_slice(v);
    }
    fn add_u32(&mut self, tag: u8, v: u32) {
        self.add(tag, &v.to_be_bytes());
    }
    /// The bytes that are hashed or HMAC-ed: the fields, then the end marker.
    fn end(mut self) -> Vec<u8> {
        self.0.push(TAG_END);
        self.0
    }
}

/// The tag over a car's session state, for the handshake whose request had `challenge` as uuid.
pub fn session_info_tag(k: &[u8; 16], vin: &str, challenge: &[u8], info: &[u8]) -> [u8; 32] {
    let key = hmac(k, &[b"session info"]);
    let mut m = Meta::default();
    m.add(TAG_SIGNATURE_TYPE, &[SIG_HMAC]);
    m.add(TAG_PERSONALIZATION, vin.as_bytes());
    m.add(TAG_CHALLENGE, challenge);
    hmac(&key, &[&m.end(), info])
}

/// A car's session state (`SessionInfo`).
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub counter: u32,
    pub public_key: Vec<u8>,
    pub epoch: [u8; 16],
    pub clock_time: u32,
    /// 0 OK, 1 the app's key isn't on the car's key list.
    pub status: u64,
    pub detached: bool,
}

pub fn parse_info(b: &[u8]) -> Option<Info> {
    let f = pb::fields(b)?;
    let int = |n| pb::get(&f, n).and_then(Val::int).unwrap_or(0);
    Some(Info {
        counter: u32::try_from(int(1)).ok()?,
        public_key: pb::get(&f, 2).and_then(Val::bytes).unwrap_or_default().to_vec(),
        epoch: pb::get(&f, 3).and_then(Val::bytes).and_then(|e| e.try_into().ok()).unwrap_or([0; 16]),
        clock_time: pb::get(&f, 4).and_then(Val::fixed32).unwrap_or(0),
        status: int(5),
        detached: int(7) & 1 != 0,
    })
}

fn destination_domain(domain: u8) -> Msg {
    Msg::new().uint(1, u64::from(domain))
}

/// The handshake request for one domain.
pub fn session_request(domain: u8, public: &[u8], uuid: &[u8; 16], routing: &[u8; 16]) -> Vec<u8> {
    Msg::new()
        .msg(6, destination_domain(domain))
        .msg(7, Msg::new().bytes(2, routing))
        .msg(14, Msg::new().bytes(1, public))
        .bytes(51, uuid)
        .done()
}

/// What the car answered (`RoutableMessage`), with the fields this plugin reads.
#[derive(Debug, Default, Clone)]
pub struct Answer {
    pub from_domain: u8,
    pub payload: Option<Vec<u8>>,
    pub session_info: Option<Vec<u8>>,
    pub session_info_tag: Option<Vec<u8>>,
    /// 0 OK, 1 WAIT, 2 ERROR.
    pub operation_status: u64,
    pub fault: u32,
    pub request_uuid: Vec<u8>,
    pub flags: u32,
    /// `AES_GCM_Response_data`: nonce, counter, tag.
    pub response: Option<(Vec<u8>, u32, Vec<u8>)>,
}

pub fn parse_answer(b: &[u8]) -> Option<Answer> {
    let f = pb::fields(b)?;
    let bytes = |n| pb::get(&f, n).and_then(Val::bytes);
    let mut a = Answer {
        payload: bytes(10).map(<[u8]>::to_vec),
        session_info: bytes(15).map(<[u8]>::to_vec),
        request_uuid: bytes(50).unwrap_or_default().to_vec(),
        flags: pb::get(&f, 52).and_then(Val::int).and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
        ..Answer::default()
    };
    if let Some(from) = bytes(7) {
        let d = pb::fields(from)?;
        a.from_domain = pb::get(&d, 1).and_then(Val::int).and_then(|v| u8::try_from(v).ok()).unwrap_or(0);
    }
    if let Some(st) = bytes(12) {
        let s = pb::fields(st)?;
        a.operation_status = pb::get(&s, 1).and_then(Val::int).unwrap_or(0);
        a.fault = pb::get(&s, 2).and_then(Val::int).and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
    }
    if let Some(sig) = bytes(13) {
        let s = pb::fields(sig)?;
        if let Some(t) = pb::get(&s, 6).and_then(Val::bytes) {
            let t = pb::fields(t)?;
            a.session_info_tag = pb::get(&t, 1).and_then(Val::bytes).map(<[u8]>::to_vec);
        }
        if let Some(r) = pb::get(&s, 9).and_then(Val::bytes) {
            let r = pb::fields(r)?;
            a.response = Some((
                pb::get(&r, 1).and_then(Val::bytes).unwrap_or_default().to_vec(),
                pb::get(&r, 2).and_then(Val::int).and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
                pb::get(&r, 3).and_then(Val::bytes).unwrap_or_default().to_vec(),
            ));
        }
    }
    Some(a)
}

/// Why the car refused a message, in words (`MessageFault_E`).
pub fn fault_text(fault: u32) -> &'static str {
    match fault {
        1 => "the car's system was busy",
        2 => "the car's system didn't answer in time",
        3 => "the car doesn't know Runewatt's key: add the virtual key to the car",
        4 => "Runewatt's key is turned off in the car",
        5 | 6 | 15 | 17 | 26 => "the car's session ran out of step",
        7 => "the car doesn't allow this right now (the key's role or the car's state)",
        8 | 9 => "the car doesn't know this command (older software?)",
        11 => "the car had an internal error (it may still be starting up)",
        12 => "the command was signed for another car",
        13 => "the car refused a value",
        20 => "the command's lifetime was too long",
        21 => "remote access is turned off in the car (Controls › Safety › Allow Mobile Access)",
        22 => "the car doesn't allow remote service commands",
        23 => "the car wants this command from a signed-in Tesla account",
        28 => "the car wants an encrypted answer",
        _ => "the car refused the command",
    }
}

/// Faults worth one retry after taking the session state the car sent with them.
pub fn retryable(fault: u32) -> bool {
    matches!(fault, 1 | 2 | 5 | 6 | 11 | 15 | 17 | 20)
}

/// One established session with one domain of one car.
#[derive(Debug, Clone)]
pub struct Session {
    pub domain: u8,
    pub vin: String,
    k: [u8; 16],
    /// Our public key, sent with every command.
    public: Vec<u8>,
    peer: Vec<u8>,
    epoch: [u8; 16],
    pub counter: u32,
    /// The car's clock at its last session state, and our time (ms) its zero lies at.
    set_time: u32,
    time_zero_ms: u64,
    pub detached: bool,
}

/// A command ready to send, and what its answer is checked against.
pub struct Signed {
    pub message: Vec<u8>,
    pub request_hash: Vec<u8>,
}

impl Session {
    /// A session from a handshake answer, once its tag checks out for our request's uuid.
    pub fn establish(
        key: &Key,
        vin: &str,
        domain: u8,
        challenge: &[u8],
        a: &Answer,
        now_ms: u64,
    ) -> Result<Self, String> {
        let raw = a.session_info.as_deref().ok_or("the car sent no session state")?;
        let info = parse_info(raw).ok_or("the car's session state didn't parse")?;
        if info.status == 1 {
            return Err("the car doesn't know Runewatt's key: add the virtual key to the car".into());
        }
        let k = key.session_key(&info.public_key).ok_or("the car's public key isn't valid")?;
        let tag = a.session_info_tag.as_deref().ok_or("the car's session state wasn't signed")?;
        if !ct_eq(&session_info_tag(&k, vin, challenge, raw), tag) {
            return Err("the car's session state failed its check".into());
        }
        Ok(Self {
            domain,
            vin: vin.into(),
            k,
            public: key.public(),
            peer: info.public_key,
            epoch: info.epoch,
            counter: info.counter,
            set_time: info.clock_time,
            time_zero_ms: now_ms.saturating_sub(u64::from(info.clock_time) * 1000),
            detached: info.detached,
        })
    }

    /// Take newer session state the car sent with a refusal (signed for that request's uuid).
    /// The counter only moves forward.
    pub fn resync(&mut self, challenge: &[u8], a: &Answer, now_ms: u64) -> bool {
        let (Some(raw), Some(tag)) = (a.session_info.as_deref(), a.session_info_tag.as_deref()) else { return false };
        if !ct_eq(&session_info_tag(&self.k, &self.vin, challenge, raw), tag) {
            return false;
        }
        let Some(info) = parse_info(raw) else { return false };
        if info.public_key != self.peer {
            return false;
        }
        if self.epoch != info.epoch || self.set_time <= info.clock_time {
            self.counter = self.counter.max(info.counter);
            self.epoch = info.epoch;
            self.set_time = info.clock_time;
            self.time_zero_ms = now_ms.saturating_sub(u64::from(info.clock_time) * 1000);
        }
        true
    }

    fn expires_at(&self, now_ms: u64) -> u32 {
        let at = now_ms.saturating_add(LIFETIME_MS).saturating_sub(self.time_zero_ms) / 1000;
        u32::try_from(at).unwrap_or(u32::MAX)
    }

    fn meta(&self, sig: u8, expires: u32, counter: u32, flags: u32) -> Meta {
        let mut m = Meta::default();
        m.add(TAG_SIGNATURE_TYPE, &[sig]);
        m.add(TAG_DOMAIN, &[self.domain]);
        m.add(TAG_PERSONALIZATION, self.vin.as_bytes());
        m.add(TAG_EPOCH, &self.epoch);
        m.add_u32(TAG_EXPIRES_AT, expires);
        m.add_u32(TAG_COUNTER, counter);
        if flags > 0 {
            m.add_u32(TAG_FLAGS, flags);
        }
        m
    }

    fn envelope(&self, payload: &[u8], sig: Msg, uuid: &[u8; 16], routing: &[u8; 16]) -> Vec<u8> {
        Msg::new()
            .msg(6, destination_domain(self.domain))
            .msg(7, Msg::new().bytes(2, routing))
            .bytes(10, payload)
            .msg(13, sig)
            .bytes(51, uuid)
            .uint(52, u64::from(FLAG_ENCRYPT_RESPONSE))
            .done()
    }

    /// Sign a command the way the reference client does over the Fleet API: detached
    /// encryption when the car supports it and the command has that shape, else an HMAC tag.
    pub fn sign(
        &mut self,
        payload: &[u8],
        uuid: &[u8; 16],
        routing: &[u8; 16],
        nonce: &[u8; 12],
        now_ms: u64,
    ) -> Signed {
        if self.detached
            && let Some((prefix, inner)) = detach(self.domain, payload)
        {
            return self.sign_detached(&prefix, inner, uuid, routing, nonce, now_ms);
        }
        self.sign_hmac(payload, uuid, routing, now_ms)
    }

    pub fn sign_hmac(&mut self, payload: &[u8], uuid: &[u8; 16], routing: &[u8; 16], now_ms: u64) -> Signed {
        self.counter = self.counter.wrapping_add(1);
        let expires = self.expires_at(now_ms);
        let m = self.meta(SIG_HMAC_PERSONALIZED, expires, self.counter, FLAG_ENCRYPT_RESPONSE).end();
        let key = hmac(&self.k, &[b"authenticated command"]);
        let tag = hmac(&key, &[&m, payload]);
        let data = Msg::new().bytes(1, &self.epoch).uint(2, u64::from(self.counter)).fixed32(3, expires).bytes(4, &tag);
        let sig = self.identity().msg(8, data);
        // The VCSEC domain answers to a tag cut to 16 bytes.
        let used = if self.domain == DOMAIN_VCSEC { &tag[..16] } else { &tag[..] };
        let mut request_hash = vec![SIG_HMAC_PERSONALIZED];
        request_hash.extend_from_slice(used);
        Signed { message: self.envelope(payload, sig, uuid, routing), request_hash }
    }

    fn sign_detached(
        &mut self,
        prefix: &[u8],
        inner: &[u8],
        uuid: &[u8; 16],
        routing: &[u8; 16],
        nonce: &[u8; 12],
        now_ms: u64,
    ) -> Signed {
        self.counter = self.counter.wrapping_add(1);
        let expires = self.expires_at(now_ms);
        let mut m = self.meta(SIG_AES_GCM_DETACHED, expires, self.counter, FLAG_ENCRYPT_RESPONSE);
        m.add(TAG_COMMAND_PREFIX, prefix);
        let aad = Sha256::digest(m.end());
        let (ct, tag) = seal(&self.k, nonce, inner, &aad);
        let data = Msg::new()
            .bytes(1, nonce)
            .uint(2, u64::from(self.counter))
            .fixed32(3, expires)
            .bytes(4, &tag)
            .bytes(5, prefix);
        let sig = self.identity().msg(10, data);
        let mut request_hash = vec![SIG_AES_GCM_DETACHED];
        request_hash.extend_from_slice(&tag);
        Signed { message: self.envelope(&ct, sig, uuid, routing), request_hash }
    }

    fn identity(&self) -> Msg {
        Msg::new().msg(1, Msg::new().bytes(1, &self.public))
    }

    /// Open the car's encrypted answer to the request with `request_hash`.
    pub fn open(&self, a: &Answer, request_hash: &[u8]) -> Result<Vec<u8>, String> {
        let (nonce, counter, tag) = a.response.as_ref().ok_or("the car's answer wasn't encrypted")?;
        if nonce.len() != 12 || tag.len() != 16 {
            return Err("the car's answer was malformed".into());
        }
        let mut m = Meta::default();
        m.add(TAG_SIGNATURE_TYPE, &[SIG_AES_GCM_RESPONSE]);
        m.add(TAG_DOMAIN, &[a.from_domain]);
        m.add(TAG_PERSONALIZATION, self.vin.as_bytes());
        m.add_u32(TAG_COUNTER, *counter);
        m.add_u32(TAG_FLAGS, a.flags);
        m.add(TAG_REQUEST_HASH, request_hash);
        m.add_u32(TAG_FAULT, a.fault);
        let aad = Sha256::digest(m.end());
        let ct = a.payload.as_deref().unwrap_or_default();
        open(&self.k, nonce, ct, tag, &aad).ok_or_else(|| "the car's answer failed its check".into())
    }
}

/// Split a command into the plain prefix and the inner part that detached encryption hides:
/// `Action → VehicleAction → <command>` for the infotainment domain, `UnsignedMessage →
/// <command>` for VCSEC. `None` when the command isn't nested messages all the way down.
pub fn detach(domain: u8, payload: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let depth = match domain {
        DOMAIN_INFOTAINMENT => 2,
        DOMAIN_VCSEC => 1,
        _ => return None,
    };
    let mut numbers = Vec::new();
    let mut rest = payload;
    for _ in 0..depth {
        let f = pb::fields(rest)?;
        let [(n, Val::Bytes(b))] = f.as_slice() else { return None };
        numbers.push(*n);
        rest = b;
    }
    let mut prefix = Vec::new();
    for n in numbers.iter().rev() {
        prefix = Msg::new().bytes(*n, &prefix).done();
    }
    Some((prefix, rest))
}

fn seal(k: &[u8; 16], nonce: &[u8; 12], plain: &[u8], aad: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let c = Aes128Gcm::new(k.into());
    let mut out = c.encrypt(Nonce::from_slice(nonce), Payload { msg: plain, aad }).expect("AES-GCM seals any input");
    let tag = out.split_off(out.len() - 16);
    (out, tag)
}

fn open(k: &[u8; 16], nonce: &[u8], ct: &[u8], tag: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    let c = Aes128Gcm::new(k.into());
    let mut msg = ct.to_vec();
    msg.extend_from_slice(tag);
    c.decrypt(Nonce::from_slice(nonce), Payload { msg: &msg, aad }).ok()
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
#[path = "signer_tests.rs"]
mod tests;
