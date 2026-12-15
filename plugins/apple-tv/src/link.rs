//! One Companion connection: frames, the session cipher, pair-setup, pair-verify, and the
//! OPACK requests, responses and events that travel once it is encrypted.
//!
//! A frame is a type byte, a 3-byte big-endian length and the payload. Pairing frames carry
//! an OPACK dictionary whose `_pd` holds TLV8 like HomeKit's; the answer to a `*_Start` frame
//! comes back as `*_Next`. After pair-verify every payload is sealed with ChaCha20-Poly1305:
//! the 4-byte header is the additional data, the nonce a per-direction counter as 12
//! little-endian bytes, and the length counts the 16-byte tag. An empty payload stays empty.
//!
//! Messages are OPACK dictionaries: `_i` the name, `_t` 1 for an event, 2 a request and 3 a
//! response, `_c` the content and `_x` the transaction id a response repeats. A response
//! with `_em` is a refusal.

use crate::hap::{self, SrpClient, tlv};
use crate::opack::{self, Op};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use std::collections::VecDeque;
use x25519_dalek::{PublicKey, StaticSecret};

/// Largest frame accepted or sent.
pub const MAX_FRAME: usize = 256 * 1024;
/// Most frames looked at while waiting for one answer.
const MAX_WAIT: usize = 200;
/// Most events kept until they are taken; older ones are dropped.
const MAX_EVENTS: usize = 64;
/// The name this controller pairs under, shown in the Apple TV's settings.
pub const CONTROLLER_NAME: &str = "Runewatt";

pub const PS_START: u8 = 3;
pub const PS_NEXT: u8 = 4;
pub const PV_START: u8 = 5;
pub const PV_NEXT: u8 = 6;
pub const U_OPACK: u8 = 7;
pub const E_OPACK: u8 = 8;
pub const P_OPACK: u8 = 9;

/// TLV type of the controller's name (an OPACK dictionary) in pair-setup M5.
const TLV_NAME: u8 = 0x11;

/// Text from the network, made safe to show: control characters dropped, at most `max` chars.
pub fn clip(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// A frame: its header and payload.
pub type Frame = ([u8; 4], Vec<u8>);

/// Splits a byte stream into frames.
#[derive(Default)]
pub struct Frames {
    buf: Vec<u8>,
}

impl Frames {
    pub fn push(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }

    /// The next whole frame as (header, payload).
    pub fn next(&mut self) -> Result<Option<Frame>, String> {
        let Some(h) = self.buf.get(..4) else { return Ok(None) };
        let header = [h[0], h[1], h[2], h[3]];
        let len = u32::from_be_bytes([0, h[1], h[2], h[3]]) as usize;
        if len > MAX_FRAME {
            return Err(format!("the Apple TV sent a {len}-byte frame, more than allowed"));
        }
        if self.buf.len() < 4 + len {
            return Ok(None);
        }
        let payload = self.buf[4..4 + len].to_vec();
        self.buf.drain(..4 + len);
        Ok(Some((header, payload)))
    }
}

/// A frame header for a payload of `len` bytes.
pub fn header(ty: u8, len: usize) -> [u8; 4] {
    let l = (len as u32).to_be_bytes();
    [ty, l[1], l[2], l[3]]
}

/// The session cipher: one key and counter each way.
pub struct Cipher {
    out: ChaCha20Poly1305,
    inn: ChaCha20Poly1305,
    out_n: u64,
    in_n: u64,
}

impl Cipher {
    /// The controller's side, from the pair-verify shared secret.
    pub fn client(shared: &[u8]) -> Cipher {
        Cipher::new(&hap::hkdf(shared, "", "ClientEncrypt-main"), &hap::hkdf(shared, "", "ServerEncrypt-main"))
    }

    pub fn new(out_key: &[u8; 32], in_key: &[u8; 32]) -> Cipher {
        Cipher {
            out: ChaCha20Poly1305::new(Key::from_slice(out_key)),
            inn: ChaCha20Poly1305::new(Key::from_slice(in_key)),
            out_n: 0,
            in_n: 0,
        }
    }

    fn nonce(n: u64) -> [u8; 12] {
        let mut b = [0u8; 12];
        b[..8].copy_from_slice(&n.to_le_bytes());
        b
    }

    pub fn seal(&mut self, header: &[u8; 4], plain: &[u8]) -> Result<Vec<u8>> {
        let sealed = self
            .out
            .encrypt(Nonce::from_slice(&Self::nonce(self.out_n)), Payload { msg: plain, aad: header })
            .map_err(|_| Error::msg("encrypt failed"))?;
        self.out_n += 1;
        Ok(sealed)
    }

    pub fn open(&mut self, header: &[u8; 4], sealed: &[u8]) -> Result<Vec<u8>> {
        let plain = self
            .inn
            .decrypt(Nonce::from_slice(&Self::nonce(self.in_n)), Payload { msg: sealed, aad: header })
            .map_err(|_| Error::unavailable("a message from the Apple TV failed to decrypt"))?;
        self.in_n += 1;
        Ok(plain)
    }
}

/// Why a request failed: the Apple TV said no, or the connection is no good any more.
pub enum Fail {
    Refused(Error),
    Broken(Error),
}

/// The keys of one pairing.
#[derive(Clone)]
pub struct Keys {
    /// The Apple TV's pairing identifier.
    pub atv_id: Vec<u8>,
    /// The Apple TV's long-term Ed25519 public key.
    pub atv_ltpk: [u8; 32],
    /// This controller's long-term Ed25519 secret key.
    pub ltsk: [u8; 32],
    /// This controller's pairing identifier.
    pub client_id: String,
}

/// What pair-setup M2 brought: the SRP salt and the Apple TV's public value.
pub struct Started {
    pub salt: Vec<u8>,
    pub b: Vec<u8>,
}

pub struct Link {
    conn: TcpConn,
    frames: Frames,
    cipher: Option<Cipher>,
    xid: i64,
    /// Events received and not taken yet: (name, content).
    pub events: VecDeque<(String, Op)>,
    /// When anything last arrived, in Unix milliseconds.
    pub heard_ms: u64,
}

impl Link {
    pub fn open(host: &str, port: u16, timeout: Duration) -> Result<Link> {
        let conn = TcpConn::connect(host, port, timeout)?;
        let r = hap::random::<2>()?;
        Ok(Link {
            conn,
            frames: Frames::default(),
            cipher: None,
            xid: i64::from(u16::from_le_bytes(r)),
            events: VecDeque::new(),
            heard_ms: timers::now_ms(),
        })
    }

    fn next_xid(&mut self) -> i64 {
        self.xid += 1;
        self.xid
    }

    fn send_frame(&mut self, ty: u8, payload: &[u8]) -> Result<()> {
        let sealed = self.cipher.is_some() && !payload.is_empty();
        let len = payload.len() + if sealed { 16 } else { 0 };
        if len > MAX_FRAME {
            bail!("message too large to send");
        }
        let h = header(ty, len);
        let mut out = h.to_vec();
        match self.cipher.as_mut() {
            Some(c) if sealed => out.extend(c.seal(&h, payload)?),
            _ => out.extend_from_slice(payload),
        }
        self.conn.write(&out)
    }

    /// The next frame, opened, waiting up to `wait` for it. None when none came.
    fn recv(&mut self, wait: Duration) -> Result<Option<(u8, Vec<u8>)>> {
        for _ in 0..MAX_WAIT * 4 {
            if let Some((h, p)) = self.frames.next().map_err(Error::unavailable)? {
                self.heard_ms = timers::now_ms();
                let p = match self.cipher.as_mut() {
                    Some(c) if !p.is_empty() => c.open(&h, &p)?,
                    _ => p,
                };
                return Ok(Some((h[0], p)));
            }
            let chunk = self.conn.read(64 * 1024, wait)?;
            if chunk.is_empty() {
                return Ok(None);
            }
            self.frames.push(&chunk);
        }
        Ok(None)
    }

    /// An OPACK message frame: events are queued; a response is returned.
    fn take(&mut self, ty: u8, payload: &[u8]) -> Option<Op> {
        if !matches!(ty, U_OPACK | E_OPACK | P_OPACK) {
            return None;
        }
        let m = match opack::decode(payload) {
            Ok(m @ Op::Dict(_)) => m,
            Ok(_) => return None,
            Err(e) => {
                debug!("skipped a message from the Apple TV: {e}");
                return None;
            }
        };
        match m.get("_t").and_then(Op::as_i64) {
            Some(1) => {
                let name = m.get("_i").and_then(Op::as_str).map(|n| clip(n, 64)).unwrap_or_default();
                let content = m.get("_c").cloned().unwrap_or(Op::Null);
                if self.events.len() >= MAX_EVENTS {
                    self.events.pop_front();
                }
                self.events.push_back((name, content));
                None
            }
            Some(3) => Some(m),
            _ => None,
        }
    }

    /// Take in whatever arrived, without waiting.
    pub fn pump(&mut self) -> Result<()> {
        for _ in 0..MAX_WAIT {
            let Some((t, p)) = self.recv(Duration::ZERO)? else { break };
            self.take(t, &p);
        }
        Ok(())
    }

    /// Send a message of type `t` (1 event, 2 request); its transaction id.
    fn send(&mut self, t: i64, name: &str, content: Op) -> Result<i64> {
        let x = self.next_xid();
        let msg = Op::dict(vec![("_i", name.into()), ("_t", Op::Int(t)), ("_c", content), ("_x", Op::Int(x))]);
        self.send_frame(E_OPACK, &opack::encode(&msg))?;
        Ok(x)
    }

    /// Send a request and wait up to `wait` for its response's content.
    pub fn request(&mut self, name: &str, content: Op, wait: Duration) -> Result<Op, Fail> {
        let x = self.send(2, name, content).map_err(Fail::Broken)?;
        let deadline = timers::now_ms().saturating_add(wait.as_millis() as u64);
        for _ in 0..MAX_WAIT {
            let Some((t, p)) = self.recv(wait).map_err(Fail::Broken)? else { break };
            if let Some(m) = self.take(t, &p)
                && m.get("_x").and_then(Op::as_i64) == Some(x)
            {
                if let Some(em) = m.get("_em") {
                    let why = em.as_str().map(|s| clip(s, 120)).unwrap_or_else(|| "refused".into());
                    return Err(Fail::Refused(Error::msg(format!("the Apple TV refused {name}: {why}"))));
                }
                return Ok(m.get("_c").cloned().unwrap_or(Op::Null));
            }
            if timers::now_ms() > deadline {
                break;
            }
        }
        Err(Fail::Broken(Error::unavailable(format!("the Apple TV didn't answer {name}"))))
    }

    /// Send an event; nothing answers it.
    pub fn event(&mut self, name: &str, content: Op) -> Result<()> {
        self.send(1, name, content).map(drop)
    }

    /// Send a request without waiting for its answer.
    pub fn tell(&mut self, name: &str, content: Op) -> Result<()> {
        self.send(2, name, content).map(drop)
    }

    /// Send a pairing frame with `pd` as its TLV8 and wait for the answer's TLV8.
    fn auth(&mut self, ty: u8, pd: Vec<u8>, extra: Vec<(&str, Op)>, wait: Duration) -> Result<Vec<(u8, Vec<u8>)>> {
        let want = if matches!(ty, PS_START | PS_NEXT) { PS_NEXT } else { PV_NEXT };
        let mut items = vec![("_pd", Op::Data(pd))];
        items.extend(extra);
        let x = self.next_xid();
        items.push(("_x", Op::Int(x)));
        self.send_frame(ty, &opack::encode(&Op::dict(items)))?;
        let deadline = timers::now_ms().saturating_add(wait.as_millis() as u64);
        for _ in 0..MAX_WAIT {
            let Some((t, p)) = self.recv(wait)? else { break };
            if t != want {
                self.take(t, &p);
            } else {
                let m = opack::decode(&p).map_err(Error::msg)?;
                if let Some(em) = m.get("_em") {
                    let why = em.as_str().map(|s| clip(s, 120)).unwrap_or_else(|| "refused".into());
                    bail!("the Apple TV refused: {why}");
                }
                let pd =
                    m.get("_pd").and_then(Op::as_data).ok_or_else(|| Error::msg("no pairing data in the answer"))?;
                let items = tlv::decode(pd);
                if let Some(code) = tlv::get(&items, tlv::ERROR) {
                    let code = code.first().copied().unwrap_or(0);
                    return Err(match (want, code) {
                        (PS_NEXT, _) => Error::msg(hap::error_text(code)),
                        (_, 3 | 7) => Error::unavailable(hap::error_text(code)),
                        _ => Error::needs_setup("the Apple TV no longer accepts Runewatt's pairing; pair it again"),
                    });
                }
                return Ok(items);
            }
            if timers::now_ms() > deadline {
                break;
            }
        }
        Err(Error::unavailable("the Apple TV didn't answer while pairing"))
    }

    /// Pair-setup M1/M2: ask for a PIN. The Apple TV shows it on screen and waits.
    pub fn pair_start(&mut self, wait: Duration) -> Result<Started> {
        let pd = tlv::encode(&[(tlv::METHOD, &[0]), (tlv::STATE, &[1])]);
        let items = self.auth(PS_START, pd, vec![("_pwTy", Op::Int(1))], wait)?;
        let salt = tlv::get(&items, tlv::SALT).unwrap_or_default();
        let b = tlv::get(&items, tlv::PUBLIC_KEY).unwrap_or_default();
        if !(1..=64).contains(&salt.len()) || !(1..=hap::N_LEN).contains(&b.len()) {
            bail!("the Apple TV's pairing answer was malformed");
        }
        Ok(Started { salt: salt.to_vec(), b: b.to_vec() })
    }

    /// Pair-setup M3 to M6 with the PIN: exchange long-term keys.
    pub fn pair_finish(&mut self, started: &Started, pin: &str, wait: Duration) -> Result<Keys> {
        let srp = SrpClient::new("Pair-Setup", pin, &started.salt, &started.b)?;
        let pd = tlv::encode(&[(tlv::STATE, &[3]), (tlv::PUBLIC_KEY, &srp.a_pub), (tlv::PROOF, &srp.m1)]);
        let items = self.auth(PS_NEXT, pd, vec![("_pwTy", Op::Int(1))], wait)?;
        if !srp.verify_server(tlv::get(&items, tlv::PROOF).unwrap_or_default()) {
            bail!("the Apple TV's proof did not match; the PIN may be wrong");
        }
        let ltsk = hap::random::<32>()?;
        let signing = SigningKey::from_bytes(&ltsk);
        let ltpk = signing.verifying_key().to_bytes();
        let client_id = uuid(hap::random::<16>()?);
        let x = hap::hkdf(&srp.k, "Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info");
        let mut info = x.to_vec();
        info.extend_from_slice(client_id.as_bytes());
        info.extend_from_slice(&ltpk);
        let sig = signing.sign(&info).to_bytes();
        let name = opack::encode(&Op::dict(vec![("name", CONTROLLER_NAME.into())]));
        let inner = tlv::encode(&[
            (tlv::IDENTIFIER, client_id.as_bytes()),
            (tlv::PUBLIC_KEY, &ltpk),
            (tlv::SIGNATURE, &sig),
            (TLV_NAME, &name),
        ]);
        let key = hap::hkdf(&srp.k, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
        let sealed = hap::seal_label(&key, "PS-Msg05", &inner)?;
        let pd = tlv::encode(&[(tlv::STATE, &[5]), (tlv::ENCRYPTED, &sealed)]);
        let items = self.auth(PS_NEXT, pd, vec![("_pwTy", Op::Int(1))], wait)?;
        let sealed = tlv::get(&items, tlv::ENCRYPTED).ok_or_else(|| Error::msg("the Apple TV sent no keys"))?;
        let inner = tlv::decode(&hap::open_label(&key, "PS-Msg06", sealed)?);
        let atv_id = tlv::get(&inner, tlv::IDENTIFIER).unwrap_or_default();
        let atv_ltpk: [u8; 32] = tlv::get(&inner, tlv::PUBLIC_KEY)
            .and_then(|k| k.try_into().ok())
            .ok_or_else(|| Error::msg("the Apple TV sent a malformed key"))?;
        if !(1..=64).contains(&atv_id.len()) {
            bail!("the Apple TV sent a malformed identifier");
        }
        Ok(Keys { atv_id: atv_id.to_vec(), atv_ltpk, ltsk, client_id })
    }

    /// Pair-verify with the keys of the first pairing in `keys` whose Apple TV this is, then
    /// encrypt everything after. The index of that pairing.
    pub fn verify(&mut self, keys: &[&Keys], wait: Duration) -> Result<usize> {
        let secret = StaticSecret::from(hap::random::<32>()?);
        let ours = PublicKey::from(&secret).to_bytes();
        let pd = tlv::encode(&[(tlv::STATE, &[1]), (tlv::PUBLIC_KEY, &ours)]);
        let items = self.auth(PV_START, pd, vec![("_auTy", Op::Int(4))], wait)?;
        let theirs: [u8; 32] = tlv::get(&items, tlv::PUBLIC_KEY)
            .and_then(|k| k.try_into().ok())
            .ok_or_else(|| Error::msg("the Apple TV's verify answer was malformed"))?;
        let sealed = tlv::get(&items, tlv::ENCRYPTED).ok_or_else(|| Error::msg("the Apple TV sent no proof"))?;
        let shared = secret.diffie_hellman(&PublicKey::from(theirs));
        let shared = shared.as_bytes();
        let key = hap::hkdf(shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
        let inner = tlv::decode(&hap::open_label(&key, "PV-Msg02", sealed)?);
        let id = tlv::get(&inner, tlv::IDENTIFIER).unwrap_or_default();
        let sig: [u8; 64] = tlv::get(&inner, tlv::SIGNATURE)
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| Error::msg("the Apple TV's proof was malformed"))?;
        let which = keys
            .iter()
            .position(|k| k.atv_id == id)
            .ok_or_else(|| Error::needs_setup("this is not the Apple TV Runewatt paired with; pair it again"))?;
        let k = keys[which];
        let mut info = theirs.to_vec();
        info.extend_from_slice(id);
        info.extend_from_slice(&ours);
        let good = VerifyingKey::from_bytes(&k.atv_ltpk)
            .map(|v| v.verify(&info, &Signature::from_bytes(&sig)).is_ok())
            .unwrap_or(false);
        if !good {
            return Err(Error::needs_setup("the Apple TV's signature did not match its pairing; pair it again"));
        }
        let mut info = ours.to_vec();
        info.extend_from_slice(k.client_id.as_bytes());
        info.extend_from_slice(&theirs);
        let sig = SigningKey::from_bytes(&k.ltsk).sign(&info).to_bytes();
        let inner = tlv::encode(&[(tlv::IDENTIFIER, k.client_id.as_bytes()), (tlv::SIGNATURE, &sig)]);
        let sealed = hap::seal_label(&key, "PV-Msg03", &inner)?;
        let pd = tlv::encode(&[(tlv::STATE, &[3]), (tlv::ENCRYPTED, &sealed)]);
        self.auth(PV_NEXT, pd, vec![], wait)?;
        self.cipher = Some(Cipher::client(shared));
        Ok(which)
    }
}

/// A random (version 4) UUID in its usual text form.
pub fn uuid(mut b: [u8; 16]) -> String {
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_frames() {
        let mut f = Frames::default();
        f.push(&[8, 0, 0, 3, 1, 2]);
        assert_eq!(f.next().unwrap(), None);
        f.push(&[3, 1, 0, 0, 0, 8]);
        assert_eq!(f.next().unwrap(), Some(([8, 0, 0, 3], vec![1, 2, 3])));
        assert_eq!(f.next().unwrap(), Some(([1, 0, 0, 0], vec![])));
        assert_eq!(f.next().unwrap(), None);
        f.push(&[8, 0x10, 0, 0]);
        assert!(f.next().unwrap_err().contains("more than allowed"));
        assert_eq!(header(8, 0x012345), [8, 1, 0x23, 0x45]);
    }

    #[test]
    fn seals_with_counters() {
        let (a, b) = ([1u8; 32], [2u8; 32]);
        let mut us = Cipher::new(&a, &b);
        let mut them = Cipher::new(&b, &a);
        let h = header(E_OPACK, 5 + 16);
        let one = us.seal(&h, b"hello").unwrap();
        let two = us.seal(&h, b"hello").unwrap();
        assert_ne!(one, two, "each message has its own nonce");
        assert_eq!(them.open(&h, &one).unwrap(), b"hello");
        assert!(them.open(&header(E_OPACK, 99), &two).is_err(), "the header is authenticated");
        // The first nonce is the counter 0 as 12 little-endian bytes.
        assert_eq!(Cipher::nonce(1), [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let reference = ChaCha20Poly1305::new(Key::from_slice(&a))
            .encrypt(Nonce::from_slice(&[0; 12]), Payload { msg: b"hello", aad: &h })
            .unwrap();
        assert_eq!(one, reference);
    }

    #[test]
    fn makes_uuids_and_clips() {
        let u = uuid([0xAB; 16]);
        assert_eq!(u, "ABABABAB-ABAB-4BAB-ABAB-ABABABABABAB");
        assert_eq!(clip("No\nhandler\u{7}", 5), "Nohan");
    }
}
