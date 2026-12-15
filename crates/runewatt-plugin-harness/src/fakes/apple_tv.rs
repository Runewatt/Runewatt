//! A simulated Apple TV speaking Companion, the protocol of Apple's remote apps, on plain TCP
//! at the port it announces by mDNS (`_companion-link._tcp`). Frames are a type byte and a
//! 3-byte big-endian length. Pair-setup (SRP with the PIN it "shows", 3072-bit group, SHA-512)
//! and pair-verify (X25519, Ed25519) carry TLV8 in an OPACK dictionary's `_pd`; after
//! pair-verify every payload is sealed with ChaCha20-Poly1305, keys from HKDF-SHA512
//! ("ServerEncrypt-main" out, "ClientEncrypt-main" in), the nonce a 12-byte little-endian
//! counter and the frame header the additional data. OPACK, TLV8 and the cipher are written
//! here on their own, apart from the plugin's; the OPACK encoder uses back references for
//! repeated strings as Apple's does.
//!
//! It answers the requests a remote session makes (`_systemInfo`, `_sessionStart`,
//! `TVRCSessionStart`, `_touchStart`, `FetchAttentionState`, `FetchLaunchableApplicationsEvent`,
//! `_hidC`, `_mcc`, `_launchApp`, `_sessionStop`) and sends the events a session registered
//! for with `_interest` (`_iMC`, `SystemStatus`, `TVSystemStatus`).

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use num_bigint::BigUint;
use rand::{Rng, RngCore};
use runewatt_lan::{ConnInfo, FakeNet, FakeTcpSession, MdnsService};
use sha2::{Digest, Sha512};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

pub const MDNS: &str = "_companion-link._tcp.local.";

const PS_START: u8 = 3;
const PS_NEXT: u8 = 4;
const PV_START: u8 = 5;
const PV_NEXT: u8 = 6;
const E_OPACK: u8 = 8;

/// `_mcF` bits.
pub const MC_PLAY: i64 = 0x1;
pub const MC_PAUSE: i64 = 0x2;
pub const MC_VOLUME: i64 = 0x100;

const N_HEX: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF";

// --- OPACK, written here on its own ---

/// An OPACK value.
#[derive(Debug, Clone, PartialEq)]
pub enum O {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Data(Vec<u8>),
    Arr(Vec<O>),
    Dict(Vec<(O, O)>),
}

impl O {
    pub fn dict(items: &[(&str, O)]) -> O {
        O::Dict(items.iter().map(|(k, v)| (O::Str(k.to_string()), v.clone())).collect())
    }

    pub fn s(v: &str) -> O {
        O::Str(v.into())
    }

    pub fn get(&self, key: &str) -> Option<&O> {
        match self {
            O::Dict(items) => items.iter().find(|(k, _)| matches!(k, O::Str(s) if s == key)).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            O::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            O::Int(i) => Some(*i as f64),
            O::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            O::Str(s) => Some(s),
            _ => None,
        }
    }

    fn data(&self) -> Option<&[u8]> {
        match self {
            O::Data(d) => Some(d),
            _ => None,
        }
    }

    /// Takes a place in the back-reference list: a value of more than one byte that isn't a
    /// collection.
    fn remembered(&self) -> bool {
        match self {
            O::Int(i) => !(-1..40).contains(i),
            O::Float(_) | O::Str(_) | O::Data(_) => true,
            _ => false,
        }
    }

    fn same(&self, other: &O) -> bool {
        match (self.num(), other.num()) {
            (Some(a), Some(b)) => a == b,
            _ => self == other,
        }
    }
}

fn len_tag(out: &mut Vec<u8>, base_small: u8, base_sized: u8, len: usize, widths: &[usize]) {
    if len <= 32 {
        out.push(base_small + len as u8);
        return;
    }
    for (i, w) in widths.iter().enumerate() {
        if *w == 8 || len < 1usize << (8 * w) {
            out.push(base_sized + i as u8);
            out.extend_from_slice(&(len as u64).to_le_bytes()[..*w]);
            return;
        }
    }
}

/// Encode, with back references for strings sent before.
pub fn opack(v: &O) -> Vec<u8> {
    fn go(v: &O, seen: &mut Vec<O>, out: &mut Vec<u8>) {
        if let O::Str(_) = v
            && let Some(i) = seen.iter().position(|s| s.same(v))
            && i <= 32
        {
            out.push(0xA0 + i as u8);
            return;
        }
        match v {
            O::Null => out.push(0x04),
            O::Bool(b) => out.push(if *b { 0x01 } else { 0x02 }),
            O::Int(-1) => out.push(0x07),
            O::Int(i) if (0..40).contains(i) => out.push(0x08 + *i as u8),
            O::Int(i) => {
                let b = i.to_le_bytes();
                match *i {
                    0x28..=0xFF => out.extend([0x30, b[0]]),
                    0x100..=0xFFFF => out.extend([0x31, b[0], b[1]]),
                    0x1_0000..=0xFFFF_FFFF => out.extend([0x32, b[0], b[1], b[2], b[3]]),
                    _ => {
                        out.push(0x33);
                        out.extend(b);
                    }
                }
            }
            O::Float(f) => {
                out.push(0x36);
                out.extend(f.to_le_bytes());
            }
            O::Str(s) => {
                len_tag(out, 0x40, 0x61, s.len(), &[1, 2, 3, 4]);
                out.extend(s.as_bytes());
            }
            O::Data(d) => {
                len_tag(out, 0x70, 0x91, d.len(), &[1, 2, 4, 8]);
                out.extend(d);
            }
            O::Arr(items) => {
                out.push(0xD0 + items.len().min(15) as u8);
                for i in items {
                    go(i, seen, out);
                }
                if items.len() >= 15 {
                    out.push(0x03);
                }
            }
            O::Dict(items) => {
                out.push(0xE0 + items.len().min(15) as u8);
                for (k, v) in items {
                    go(k, seen, out);
                    go(v, seen, out);
                }
                if items.len() >= 15 {
                    out.push(0x03);
                }
            }
        }
        if v.remembered() && !seen.iter().any(|s| s.same(v)) {
            seen.push(v.clone());
        }
    }
    let mut out = vec![];
    go(v, &mut vec![], &mut out);
    out
}

/// Decode what the plugin sends; None for anything malformed.
pub fn unopack(b: &[u8]) -> Option<O> {
    fn le(b: &[u8], at: &mut usize, n: usize) -> Option<u64> {
        let s = b.get(*at..*at + n)?;
        *at += n;
        let mut buf = [0u8; 8];
        buf[..n].copy_from_slice(s);
        Some(u64::from_le_bytes(buf))
    }
    fn bytes(b: &[u8], at: &mut usize, n: usize) -> Option<Vec<u8>> {
        let s = b.get(*at..*at + n)?.to_vec();
        *at += n;
        Some(s)
    }
    fn go(b: &[u8], at: &mut usize, seen: &mut Vec<O>) -> Option<O> {
        let tag = *b.get(*at)?;
        *at += 1;
        let v = match tag {
            0x01 => O::Bool(true),
            0x02 => O::Bool(false),
            0x04 => O::Null,
            0x07 => O::Int(-1),
            0x08..=0x2F => O::Int(i64::from(tag - 8)),
            0x30..=0x33 => O::Int(le(b, at, 1 << (tag - 0x30))? as i64),
            0x35 => O::Float(f64::from(f32::from_bits(le(b, at, 4)? as u32))),
            0x36 => O::Float(f64::from_bits(le(b, at, 8)?)),
            0x40..=0x60 => O::Str(String::from_utf8(bytes(b, at, usize::from(tag - 0x40))?).ok()?),
            0x61..=0x64 => {
                let n = le(b, at, usize::from(tag - 0x60))? as usize;
                O::Str(String::from_utf8(bytes(b, at, n)?).ok()?)
            }
            0x70..=0x90 => O::Data(bytes(b, at, usize::from(tag - 0x70))?),
            0x91..=0x94 => {
                let n = le(b, at, 1 << (tag - 0x91))? as usize;
                O::Data(bytes(b, at, n)?)
            }
            0xA0..=0xC0 => return seen.get(usize::from(tag - 0xA0)).cloned(),
            0xD0..=0xDF => {
                let mut items = vec![];
                while if tag == 0xDF { *b.get(*at)? != 0x03 } else { items.len() < usize::from(tag & 0xF) } {
                    items.push(go(b, at, seen)?);
                }
                if tag == 0xDF {
                    *at += 1;
                }
                return Some(O::Arr(items));
            }
            0xE0..=0xEF => {
                let mut items = vec![];
                while if tag == 0xEF { *b.get(*at)? != 0x03 } else { items.len() < usize::from(tag & 0xF) } {
                    let k = go(b, at, seen)?;
                    items.push((k, go(b, at, seen)?));
                }
                if tag == 0xEF {
                    *at += 1;
                }
                return Some(O::Dict(items));
            }
            _ => return None,
        };
        if v.remembered() && !seen.iter().any(|s| s.same(&v)) {
            seen.push(v.clone());
        }
        Some(v)
    }
    go(b, &mut 0, &mut vec![])
}

// --- Crypto helpers and TLV8 ---

fn sha512(parts: &[&[u8]]) -> Vec<u8> {
    let mut d = Sha512::new();
    for p in parts {
        d.update(p);
    }
    d.finalize().to_vec()
}

fn pad384(n: &BigUint) -> Vec<u8> {
    let b = n.to_bytes_be();
    let mut v = vec![0u8; 384usize.saturating_sub(b.len())];
    v.extend(b);
    v
}

fn derive(ikm: &[u8], salt: &str, info: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    hkdf::Hkdf::<Sha512>::new(Some(salt.as_bytes()), ikm).expand(info.as_bytes(), &mut out).unwrap();
    out
}

fn label_nonce(l: &str) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[4..4 + l.len()].copy_from_slice(l.as_bytes());
    n
}

fn counter_nonce(c: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..8].copy_from_slice(&c.to_le_bytes());
    n
}

fn rand_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    rand::thread_rng().fill_bytes(&mut b);
    b
}

fn tlv_enc(items: &[(u8, &[u8])]) -> Vec<u8> {
    let mut out = vec![];
    for (t, v) in items {
        let mut rest: &[u8] = v;
        loop {
            let n = rest.len().min(255);
            out.extend([*t, n as u8]);
            out.extend_from_slice(&rest[..n]);
            rest = &rest[n..];
            if rest.is_empty() {
                break;
            }
        }
    }
    out
}

fn tlv_dec(b: &[u8]) -> BTreeMap<u8, Vec<u8>> {
    let mut m: BTreeMap<u8, Vec<u8>> = BTreeMap::new();
    let mut i = 0;
    while i + 2 <= b.len() {
        let (t, l) = (b[i], b[i + 1] as usize);
        let end = (i + 2 + l).min(b.len());
        m.entry(t).or_default().extend_from_slice(&b[i + 2..end]);
        i = end;
    }
    m
}

// --- The device ---

pub struct State {
    pub name: String,
    pub model: String,
    /// Its pairing identifier.
    pub id: String,
    ltsk: SigningKey,
    /// The PIN on screen while a pair-setup waits for it.
    pub shown_pin: Option<String>,
    /// The PIN the next pair-setup shows instead of a random one.
    pub next_pin: Option<String>,
    /// Paired controllers: id -> (long-term public key, the name they paired under).
    pub pairings: BTreeMap<String, (Vec<u8>, String)>,
    pub failed_setups: u32,
    pub verifies: u32,
    /// Connections asked for, refused ones included.
    pub attempts: u32,
    pub connections: u32,
    pub awake: bool,
    /// Playing (true), paused (false) or nothing loaded (None).
    pub playing: Option<bool>,
    /// Takes a volume level: a TV or receiver it controls by HDMI-CEC reports one.
    pub volume_control: bool,
    pub volume: f64,
    pub apps: Vec<(String, String)>,
    /// Answers `FetchAttentionState` (newer tvOS refuses it).
    pub attention: bool,
    /// Hangs up and refuses connections.
    pub offline: bool,
    pub launched: Vec<String>,
    /// HID buttons received: (code, 1 down / 2 up).
    pub hid: Vec<(i64, i64)>,
    /// `_mcc` commands received, with `_skpS` or `_vol` when sent.
    pub mcc: Vec<(i64, Option<f64>)>,
    /// Every request's name, in order.
    pub requests: Vec<String>,
    /// The `_systemInfo` received last.
    pub system_info: Option<O>,
    /// Events sent to every session that registered for them.
    pub pushes: Vec<(String, O)>,
}

impl State {
    fn flags(&self) -> i64 {
        let mut f = match self.playing {
            Some(true) => MC_PAUSE,
            Some(false) => MC_PLAY,
            None => 0,
        };
        if self.volume_control {
            f |= MC_VOLUME;
        }
        f
    }

    fn imc(&self) -> O {
        O::dict(&[("_mcF", O::Int(self.flags()))])
    }

    fn push_imc(&mut self) {
        let c = self.imc();
        self.pushes.push(("_iMC".into(), c));
    }

    fn push_power(&mut self) {
        let state = O::dict(&[("state", O::Int(if self.awake { 3 } else { 1 }))]);
        self.pushes.push(("SystemStatus".into(), state));
    }
}

#[derive(Clone)]
pub struct AppleTv(pub Arc<Mutex<State>>);

impl AppleTv {
    /// An Apple TV 4K, awake with nothing playing, three apps and a TV that takes a volume level.
    pub fn new(name: &str) -> Self {
        let id: String = rand_bytes::<6>().iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
        AppleTv(Arc::new(Mutex::new(State {
            name: name.into(),
            model: "AppleTV6,2".into(),
            id,
            ltsk: SigningKey::from_bytes(&rand_bytes::<32>()),
            shown_pin: None,
            next_pin: None,
            pairings: BTreeMap::new(),
            failed_setups: 0,
            verifies: 0,
            attempts: 0,
            connections: 0,
            awake: true,
            playing: None,
            volume_control: true,
            volume: 0.3,
            apps: vec![
                ("com.netflix.Netflix".into(), "Netflix".into()),
                ("com.apple.TVMusic".into(), "Music".into()),
                ("com.google.ios.youtube".into(), "YouTube".into()),
            ],
            attention: true,
            offline: false,
            launched: vec![],
            hid: vec![],
            mcc: vec![],
            requests: vec![],
            system_info: None,
            pushes: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// The PIN it shows, after a pairing started.
    pub fn pin(&self) -> String {
        self.state().shown_pin.clone().expect("no PIN shown")
    }

    /// Changed with the Siri Remote or another app: what plays, and the volume control.
    pub fn change(&self, f: impl FnOnce(&mut State)) {
        let mut s = self.state();
        f(&mut s);
        s.push_imc();
        s.push_power();
    }

    /// How many requests named `name` arrived.
    pub fn asked(&self, name: &str) -> usize {
        self.state().requests.iter().filter(|r| *r == name).count()
    }

    /// Its mDNS answer.
    pub fn mdns(&self, ip: &str, port: u16) -> MdnsService {
        let s = self.state();
        MdnsService {
            instance_name: s.name.clone(),
            service_type: MDNS.into(),
            hostname: format!("{}.local.", s.name.replace(' ', "-")),
            addresses: vec!["fe80::1c2b:3a4d:5e6f:7081".into(), ip.into()],
            port,
            txt: [
                ("rpMac", "0"),
                ("rpHN", "8a1f2c3d4e5f"),
                ("rpFl", "0x36782"),
                ("rpHA", "6f1d2c3b4a59"),
                ("rpMd", s.model.as_str()),
                ("rpVr", "715.2"),
                ("rpAD", "a1b2c3d4e5f6"),
                ("rpHI", "0f1e2d3c4b5a"),
                ("rpBA", "11:22:33:44:55:66"),
            ]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        }
    }

    /// Put this Apple TV at `ip`:`port` on `net`, announced by mDNS.
    pub fn register(&self, net: FakeNet, ip: &str, port: u16) -> FakeNet {
        let dev = self.clone();
        let announced = self.mdns(ip, port);
        net.tcp_with(ip, port, move |info: &ConnInfo| {
            let mut s = dev.state();
            s.attempts += 1;
            if s.offline || info.tls {
                return None;
            }
            s.connections += 1;
            let seen = s.pushes.len();
            drop(s);
            Some(Box::new(Session {
                dev: dev.clone(),
                buf: vec![],
                srp: None,
                verify: None,
                cipher: None,
                interests: BTreeSet::new(),
                seen,
                xid: 1,
            }) as Box<dyn FakeTcpSession>)
        })
        .mdns(announced)
    }
}

struct Srp {
    b: BigUint,
    b_pub: BigUint,
    v: BigUint,
    salt: [u8; 16],
    key: Option<Vec<u8>>,
}

/// (out key, in key, out counter, in counter)
type Cipher = ([u8; 32], [u8; 32], u64, u64);

struct Session {
    dev: AppleTv,
    buf: Vec<u8>,
    srp: Option<Srp>,
    /// (shared secret, our public key, theirs) between pair-verify M1 and M3.
    verify: Option<([u8; 32], [u8; 32], [u8; 32])>,
    cipher: Option<Cipher>,
    interests: BTreeSet<String>,
    seen: usize,
    xid: i64,
}

fn header(ty: u8, len: usize) -> [u8; 4] {
    let l = (len as u32).to_be_bytes();
    [ty, l[1], l[2], l[3]]
}

fn auth_frame(ty: u8, items: &[(u8, &[u8])]) -> Vec<u8> {
    let body = opack(&O::dict(&[("_pd", O::Data(tlv_enc(items)))]));
    let mut out = header(ty, body.len()).to_vec();
    out.extend(body);
    out
}

impl Session {
    fn pair_setup(&mut self, req: &BTreeMap<u8, Vec<u8>>) -> Vec<u8> {
        let state = req.get(&6).and_then(|v| v.first()).copied().unwrap_or(0);
        let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap();
        let g = BigUint::from(5u32);
        let mut s = self.dev.state();
        match state {
            1 => {
                let pin =
                    s.next_pin.take().unwrap_or_else(|| format!("{:04}", rand::thread_rng().gen_range(0..10_000)));
                let salt = rand_bytes::<16>();
                let x = BigUint::from_bytes_be(&sha512(&[&salt, &sha512(&[format!("Pair-Setup:{pin}").as_bytes()])]));
                let v = g.modpow(&x, &n);
                let k = BigUint::from_bytes_be(&sha512(&[&pad384(&n), &pad384(&g)]));
                let b = BigUint::from_bytes_be(&rand_bytes::<32>());
                let b_pub = (&k * &v + g.modpow(&b, &n)) % &n;
                s.shown_pin = Some(pin);
                let b_bytes = pad384(&b_pub);
                self.srp = Some(Srp { b, b_pub, v, salt, key: None });
                auth_frame(PS_NEXT, &[(6, &[2]), (2, &salt), (3, &b_bytes)])
            }
            3 => {
                let Some(srp) = self.srp.as_mut() else {
                    return auth_frame(PS_NEXT, &[(6, &[4]), (7, &[1])]);
                };
                let a_pub = BigUint::from_bytes_be(req.get(&3).map(Vec::as_slice).unwrap_or_default());
                let u = BigUint::from_bytes_be(&sha512(&[&pad384(&a_pub), &pad384(&srp.b_pub)]));
                let secret = (&a_pub * srp.v.modpow(&u, &n)).modpow(&srp.b, &n);
                let key = sha512(&[&pad384(&secret)]);
                let hx: Vec<u8> =
                    sha512(&[&n.to_bytes_be()]).iter().zip(sha512(&[&g.to_bytes_be()])).map(|(a, b)| a ^ b).collect();
                let m1 =
                    sha512(&[&hx, &sha512(&[b"Pair-Setup"]), &srp.salt, &pad384(&a_pub), &pad384(&srp.b_pub), &key]);
                if req.get(&4) != Some(&m1) {
                    s.failed_setups += 1;
                    s.shown_pin = None;
                    self.srp = None;
                    return auth_frame(PS_NEXT, &[(6, &[4]), (7, &[2])]);
                }
                let m2 = sha512(&[&pad384(&a_pub), &m1, &key]);
                srp.key = Some(key);
                auth_frame(PS_NEXT, &[(6, &[4]), (4, &m2)])
            }
            5 => {
                let Some(key) = self.srp.as_ref().and_then(|s| s.key.clone()) else {
                    return auth_frame(PS_NEXT, &[(6, &[6]), (7, &[1])]);
                };
                let enc = derive(&key, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
                let cipher = ChaCha20Poly1305::new(Key::from_slice(&enc));
                let sealed = req.get(&5).cloned().unwrap_or_default();
                let Ok(plain) = cipher.decrypt(Nonce::from_slice(&label_nonce("PS-Msg05")), sealed.as_slice()) else {
                    return auth_frame(PS_NEXT, &[(6, &[6]), (7, &[2])]);
                };
                let sub = tlv_dec(&plain);
                let (Some(cid), Some(cltpk), Some(csig)) = (sub.get(&1), sub.get(&3), sub.get(&10)) else {
                    return auth_frame(PS_NEXT, &[(6, &[6]), (7, &[2])]);
                };
                let mut info =
                    derive(&key, "Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info").to_vec();
                info.extend(cid);
                info.extend(cltpk);
                let ok = <[u8; 32]>::try_from(cltpk.as_slice())
                    .ok()
                    .and_then(|k| VerifyingKey::from_bytes(&k).ok())
                    .zip(ed25519_dalek::Signature::from_slice(csig).ok())
                    .is_some_and(|(k, sg)| k.verify(&info, &sg).is_ok());
                if !ok {
                    return auth_frame(PS_NEXT, &[(6, &[6]), (7, &[2])]);
                }
                let name = sub
                    .get(&0x11)
                    .and_then(|n| unopack(n))
                    .and_then(|n| n.get("name").and_then(O::str).map(String::from))
                    .unwrap_or_default();
                s.pairings.insert(String::from_utf8_lossy(cid).to_string(), (cltpk.clone(), name));
                s.shown_pin = None;
                let ltpk = s.ltsk.verifying_key().to_bytes();
                let mut info =
                    derive(&key, "Pair-Setup-Accessory-Sign-Salt", "Pair-Setup-Accessory-Sign-Info").to_vec();
                info.extend(s.id.as_bytes());
                info.extend(ltpk);
                let sig = s.ltsk.sign(&info).to_bytes();
                let sub = tlv_enc(&[(1, s.id.as_bytes()), (3, &ltpk), (10, &sig)]);
                let sealed = cipher.encrypt(Nonce::from_slice(&label_nonce("PS-Msg06")), sub.as_slice()).unwrap();
                self.srp = None;
                auth_frame(PS_NEXT, &[(6, &[6]), (5, &sealed)])
            }
            _ => auth_frame(PS_NEXT, &[(6, &[state.wrapping_add(1)]), (7, &[1])]),
        }
    }

    fn pair_verify(&mut self, req: &BTreeMap<u8, Vec<u8>>) -> Vec<u8> {
        let state = req.get(&6).and_then(|v| v.first()).copied().unwrap_or(0);
        let mut s = self.dev.state();
        match state {
            1 => {
                let Some(theirs) = req.get(&3).and_then(|k| <[u8; 32]>::try_from(k.as_slice()).ok()) else {
                    return auth_frame(PV_NEXT, &[(6, &[2]), (7, &[1])]);
                };
                let secret = x25519_dalek::StaticSecret::from(rand_bytes::<32>());
                let ours = x25519_dalek::PublicKey::from(&secret).to_bytes();
                let shared = secret.diffie_hellman(&x25519_dalek::PublicKey::from(theirs)).to_bytes();
                let mut info = ours.to_vec();
                info.extend(s.id.as_bytes());
                info.extend(theirs);
                let sig = s.ltsk.sign(&info).to_bytes();
                let key = derive(&shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
                let sub = tlv_enc(&[(1, s.id.as_bytes()), (10, &sig)]);
                let sealed = ChaCha20Poly1305::new(Key::from_slice(&key))
                    .encrypt(Nonce::from_slice(&label_nonce("PV-Msg02")), sub.as_slice())
                    .unwrap();
                self.verify = Some((shared, ours, theirs));
                auth_frame(PV_NEXT, &[(6, &[2]), (3, &ours), (5, &sealed)])
            }
            3 => {
                let Some((shared, ours, theirs)) = self.verify.take() else {
                    return auth_frame(PV_NEXT, &[(6, &[4]), (7, &[1])]);
                };
                let key = derive(&shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
                let sealed = req.get(&5).cloned().unwrap_or_default();
                let Ok(plain) = ChaCha20Poly1305::new(Key::from_slice(&key))
                    .decrypt(Nonce::from_slice(&label_nonce("PV-Msg03")), sealed.as_slice())
                else {
                    return auth_frame(PV_NEXT, &[(6, &[4]), (7, &[2])]);
                };
                let sub = tlv_dec(&plain);
                let cid = String::from_utf8_lossy(sub.get(&1).map(Vec::as_slice).unwrap_or_default()).to_string();
                let Some((cltpk, _)) = s.pairings.get(&cid) else {
                    return auth_frame(PV_NEXT, &[(6, &[4]), (7, &[2])]);
                };
                let mut info = theirs.to_vec();
                info.extend(cid.as_bytes());
                info.extend(ours);
                let ok = <[u8; 32]>::try_from(cltpk.as_slice())
                    .ok()
                    .and_then(|k| VerifyingKey::from_bytes(&k).ok())
                    .zip(sub.get(&10).and_then(|sg| ed25519_dalek::Signature::from_slice(sg).ok()))
                    .is_some_and(|(k, sg)| k.verify(&info, &sg).is_ok());
                if !ok {
                    return auth_frame(PV_NEXT, &[(6, &[4]), (7, &[2])]);
                }
                s.verifies += 1;
                self.cipher =
                    Some((derive(&shared, "", "ServerEncrypt-main"), derive(&shared, "", "ClientEncrypt-main"), 0, 0));
                auth_frame(PV_NEXT, &[(6, &[4])])
            }
            _ => auth_frame(PV_NEXT, &[(6, &[state.wrapping_add(1)]), (7, &[1])]),
        }
    }

    /// One sealed message frame.
    fn sealed(&mut self, msg: &O) -> Vec<u8> {
        let body = opack(msg);
        let Some((out_key, _, out_n, _)) = self.cipher.as_mut() else { return vec![] };
        let h = header(E_OPACK, body.len() + 16);
        let sealed = ChaCha20Poly1305::new(Key::from_slice(out_key))
            .encrypt(Nonce::from_slice(&counter_nonce(*out_n)), Payload { msg: &body, aad: &h })
            .unwrap();
        *out_n += 1;
        let mut out = h.to_vec();
        out.extend(sealed);
        out
    }

    fn event(&mut self, name: &str, content: O) -> Vec<u8> {
        self.xid += 1;
        let msg = O::dict(&[("_i", O::s(name)), ("_x", O::Int(self.xid)), ("_c", content), ("_t", O::Int(1))]);
        self.sealed(&msg)
    }

    /// Answer one request: Ok(content), or Err(the `_em` text).
    fn request(&mut self, name: &str, c: &O) -> Result<O, String> {
        let mut s = self.dev.state();
        s.requests.push(name.into());
        let empty = O::Dict(vec![]);
        match name {
            "_systemInfo" => {
                s.system_info = Some(c.clone());
                Ok(O::dict(&[
                    ("_i", O::s("cafecafecafe")),
                    ("model", O::s(&s.model.clone())),
                    ("name", O::s(&s.name.clone())),
                ]))
            }
            "_touchStart" | "TVRCSessionStart" | "_sessionStop" => Ok(empty),
            "_sessionStart" => Ok(O::dict(&[("_sid", O::Int(0x5EED_0001))])),
            "FetchAttentionState" if s.attention => Ok(O::dict(&[("state", O::Int(if s.awake { 3 } else { 1 }))])),
            "FetchLaunchableApplicationsEvent" => {
                Ok(O::Dict(s.apps.iter().map(|(id, n)| (O::s(id), O::s(n))).collect()))
            }
            "_hidC" => {
                let (code, st) = (c.get("_hidC").and_then(O::int), c.get("_hBtS").and_then(O::int));
                let (Some(code), Some(st)) = (code, st) else { return Err("bad button".into()) };
                s.hid.push((code, st));
                if st == 2 {
                    match code {
                        13 => {
                            s.awake = true;
                            s.push_power();
                        }
                        12 => {
                            s.awake = false;
                            s.push_power();
                        }
                        8 if s.volume_control => s.volume = (s.volume + 0.05).min(1.0),
                        9 if s.volume_control => s.volume = (s.volume - 0.05).max(0.0),
                        14 if s.playing.is_some() => {
                            s.playing = s.playing.map(|p| !p);
                            s.push_imc();
                        }
                        _ => {}
                    }
                }
                Ok(empty)
            }
            "_mcc" => {
                let n = c.get("_mcc").and_then(O::int).ok_or("bad command")?;
                let arg = c.get("_skpS").or(c.get("_vol")).and_then(O::num);
                s.mcc.push((n, arg));
                match n {
                    1 | 2 if s.playing.is_none() => return Err("No media".into()),
                    1 => s.playing = Some(true),
                    2 => s.playing = Some(false),
                    5 if s.volume_control => return Ok(O::dict(&[("_vol", O::Float(s.volume))])),
                    6 if s.volume_control => s.volume = arg.ok_or("no level")?,
                    5 | 6 => return Err("Volume control unavailable".into()),
                    _ => {}
                }
                if matches!(n, 1 | 2) {
                    s.push_imc();
                }
                Ok(empty)
            }
            "_launchApp" => {
                let id = c.get("_bundleID").and_then(O::str).unwrap_or_default().to_string();
                if !s.apps.iter().any(|(a, _)| *a == id) {
                    return Err(format!("Application {id} not found"));
                }
                s.launched.push(id);
                Ok(empty)
            }
            _ => Err("No request handler".into()),
        }
    }

    fn message(&mut self, m: &O, out: &mut Vec<u8>) {
        let name = m.get("_i").and_then(O::str).unwrap_or_default().to_string();
        let c = m.get("_c").cloned().unwrap_or(O::Null);
        match m.get("_t").and_then(O::int) {
            Some(1) if name == "_interest" => {
                for n in regs(&c, "_regEvents") {
                    self.interests.insert(n.clone());
                    // A new listener hears the media controls as they are now.
                    if n == "_iMC" {
                        let imc = self.dev.state().imc();
                        out.extend(self.event("_iMC", imc));
                    }
                }
                for n in regs(&c, "_deregEvents") {
                    self.interests.remove(&n);
                }
            }
            Some(2) => {
                let x = m.get("_x").cloned().unwrap_or(O::Null);
                let reply = match self.request(&name, &c) {
                    Ok(c) => O::dict(&[("_c", c), ("_t", O::Int(3)), ("_x", x)]),
                    Err(em) => O::dict(&[("_em", O::Str(em)), ("_ec", O::Int(-6714)), ("_t", O::Int(3)), ("_x", x)]),
                };
                let f = self.sealed(&reply);
                out.extend(f);
            }
            _ => {}
        }
    }
}

fn regs(c: &O, key: &str) -> Vec<String> {
    match c.get(key) {
        Some(O::Arr(a)) => a.iter().filter_map(|n| n.str().map(String::from)).collect(),
        _ => vec![],
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.dev.state().offline {
            return None;
        }
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        while self.buf.len() >= 4 {
            let h = [self.buf[0], self.buf[1], self.buf[2], self.buf[3]];
            let len = u32::from_be_bytes([0, h[1], h[2], h[3]]) as usize;
            if self.buf.len() < 4 + len {
                break;
            }
            let mut body: Vec<u8> = self.buf.drain(..4 + len).skip(4).collect();
            match h[0] {
                PS_START | PS_NEXT | PV_START | PV_NEXT => {
                    let m = unopack(&body)?;
                    let req = tlv_dec(m.get("_pd").and_then(O::data)?);
                    let reply = if h[0] <= PS_NEXT { self.pair_setup(&req) } else { self.pair_verify(&req) };
                    out.extend(reply);
                }
                E_OPACK => {
                    let (_, in_key, _, in_n) = self.cipher.as_mut()?;
                    if !body.is_empty() {
                        // A frame that doesn't open: hang up, as the Apple TV does.
                        body = ChaCha20Poly1305::new(Key::from_slice(in_key))
                            .decrypt(Nonce::from_slice(&counter_nonce(*in_n)), Payload { msg: &body, aad: &h })
                            .ok()?;
                        *in_n += 1;
                    }
                    let m = unopack(&body)?;
                    self.message(&m, &mut out);
                }
                _ => return None,
            }
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        if self.cipher.is_none() {
            return vec![];
        }
        let pending: Vec<(String, O)> = {
            let s = self.dev.state();
            let p = s.pushes[self.seen.min(s.pushes.len())..].to_vec();
            self.seen = s.pushes.len();
            p
        };
        let mut out = vec![];
        for (name, c) in pending {
            if self.interests.contains(&name) {
                out.extend(self.event(&name, c));
            }
        }
        out
    }

    fn is_closed(&self) -> bool {
        self.dev.state().offline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opack_round_trips_with_back_references() {
        let v = O::dict(&[
            ("_i", O::s("FetchLaunchableApplicationsEvent")),
            ("_c", O::dict(&[("a.b", O::s("FetchLaunchableApplicationsEvent")), ("n", O::Int(300))])),
            ("_x", O::Int(300)),
            ("_t", O::Int(-1)),
            ("f", O::Float(0.5)),
            ("d", O::Data(vec![7; 40])),
        ]);
        let b = opack(&v);
        // The repeated name is sent once and then pointed to.
        assert_eq!(b.windows(32).filter(|w| *w == b"FetchLaunchableApplicationsEvent").count(), 1);
        assert_eq!(unopack(&b), Some(v));
        let long = O::Arr((0..20i64).map(O::Int).collect());
        assert_eq!(unopack(&opack(&long)), Some(long));
    }
}
