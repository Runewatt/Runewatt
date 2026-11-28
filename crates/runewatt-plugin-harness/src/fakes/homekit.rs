//! Simulated HomeKit (HAP over IP) accessories: the accessory side of
//! pair-setup (SRP-6a server, 3072-bit group, SHA-512), pair-verify (X25519),
//! the encrypted session framing, the attribute database, writes and
//! EVENT/1.0 notifications. Written independently of the plugin's client code.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use num_bigint::BigUint;
use rand::RngCore;
use runewatt_lan::FakeTcpSession;
use runewatt_lan::MdnsService;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

const N_HEX: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF";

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
fn ctr_nonce(c: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&c.to_le_bytes());
    n
}
fn rand_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    rand::thread_rng().fill_bytes(&mut b);
    b
}

// TLV8 (independent implementation)
fn tlv_enc(items: &[(u8, &[u8])]) -> Vec<u8> {
    let mut out = vec![];
    for (t, v) in items {
        let mut rest: &[u8] = v;
        loop {
            let n = rest.len().min(255);
            out.push(*t);
            out.push(n as u8);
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

type Layout = Vec<(u64, Vec<(String, u64, Vec<u64>)>)>;
/// (subscriptions, outgoing plaintext events, closed)
type HapSession = (BTreeSet<(u64, u64)>, VecDeque<Vec<u8>>, bool);

#[derive(Clone)]
struct Char {
    ty: String,
    perms: Vec<&'static str>,
    format: &'static str,
    value: Value,
}

pub struct State {
    pub id: String,
    pub name: String,
    pub model: String,
    pub category: u32,
    pub setup_code: String,
    ltsk: SigningKey,
    /// controller pairing id -> LTPK
    pub pairings: BTreeMap<String, Vec<u8>>,
    /// accessories: aid -> list of (service type, service iid, [char iids])
    layout: Layout,
    chars: BTreeMap<(u64, u64), Char>,
    pub writes: Vec<Value>,
    pub failed_setups: u32,
    pub verifies: u32,
    /// session id -> (subscriptions, outgoing plaintext events)
    sessions: BTreeMap<u64, HapSession>,
    next_session: u64,
    pub chunked: bool,
}

#[derive(Clone)]
pub struct Accessory(pub Arc<Mutex<State>>);

struct Builder {
    layout: Layout,
    chars: BTreeMap<(u64, u64), Char>,
}

impl Builder {
    fn acc(&mut self, aid: u64, name: &str, maker: &str, model: &str, serial: &str) -> u64 {
        self.layout.push((aid, vec![]));
        self.svc(
            aid,
            "3E",
            1,
            &[
                (2, "14", &["pw"], "bool", Value::Null),
                (3, "20", &["pr"], "string", json!(maker)),
                (4, "21", &["pr"], "string", json!(model)),
                (5, "23", &["pr"], "string", json!(name)),
                (6, "30", &["pr"], "string", json!(serial)),
                (7, "52", &["pr"], "string", json!("4.2.0")),
            ],
        );
        aid
    }
    #[allow(clippy::type_complexity, reason = "a table of characteristics, read inline")]
    fn svc(&mut self, aid: u64, ty: &str, iid: u64, chars: &[(u64, &str, &[&'static str], &'static str, Value)]) {
        let mut iids = vec![];
        for (ciid, cty, perms, format, value) in chars {
            iids.push(*ciid);
            self.chars.insert(
                (aid, *ciid),
                Char { ty: cty.to_string(), perms: perms.to_vec(), format, value: value.clone() },
            );
        }
        self.layout.iter_mut().find(|(a, _)| *a == aid).unwrap().1.push((ty.to_string(), iid, iids));
    }
}

const PRN: &[&str] = &["pr", "ev"];
const PRWN: &[&str] = &["pr", "pw", "ev"];

impl Accessory {
    fn from(id: &str, name: &str, model: &str, category: u32, code: &str, b: Builder) -> Self {
        Accessory(Arc::new(Mutex::new(State {
            id: id.into(),
            name: name.into(),
            model: model.into(),
            category,
            setup_code: code.into(),
            ltsk: SigningKey::from_bytes(&rand_bytes::<32>()),
            pairings: BTreeMap::new(),
            layout: b.layout,
            chars: b.chars,
            writes: vec![],
            failed_setups: 0,
            verifies: 0,
            sessions: BTreeMap::new(),
            next_session: 1,
            chunked: false,
        })))
    }

    /// An ecobee-style thermostat (aid 1) with two remote sensors as extra accessories.
    /// Uses full-length UUIDs for the thermostat service, like real ecobees.
    pub fn ecobee(code: &str) -> Self {
        let mut b = Builder { layout: vec![], chars: BTreeMap::new() };
        b.acc(1, "Hallway", "ecobee Inc.", "ecobee3", "EC0001");
        b.svc(
            1,
            "0000004A-0000-1000-8000-0026BB765291",
            16,
            &[
                (17, "0000000F-0000-1000-8000-0026BB765291", PRN, "uint8", json!(1)),
                (18, "00000033-0000-1000-8000-0026BB765291", PRWN, "uint8", json!(1)),
                (19, "00000011-0000-1000-8000-0026BB765291", PRN, "float", json!(20.5)),
                (20, "00000035-0000-1000-8000-0026BB765291", PRWN, "float", json!(21.0)),
                (21, "00000036-0000-1000-8000-0026BB765291", PRWN, "uint8", json!(1)),
                (22, "0000000D-0000-1000-8000-0026BB765291", PRWN, "float", json!(25.0)),
                (23, "00000012-0000-1000-8000-0026BB765291", PRWN, "float", json!(19.0)),
                (24, "00000010-0000-1000-8000-0026BB765291", PRN, "float", json!(41.0)),
            ],
        );
        b.svc(1, "86", 30, &[(31, "71", PRN, "uint8", json!(1))]);
        b.acc(2, "Bedroom", "ecobee Inc.", "REMOTE SENSOR", "RS0002");
        b.svc(2, "8A", 16, &[(17, "11", PRN, "float", json!(18.5))]);
        b.svc(2, "86", 20, &[(21, "71", PRN, "uint8", json!(0))]);
        b.acc(3, "Office", "ecobee Inc.", "REMOTE SENSOR", "RS0003");
        b.svc(3, "8A", 16, &[(17, "11", PRN, "float", json!(22.0))]);
        b.svc(3, "86", 20, &[(21, "71", PRN, "uint8", json!(1))]);
        Self::from("AA:BB:CC:00:11:22", "Hallway", "ecobee3", 9, code, b)
    }

    /// A bridge with a light, a lock, a window covering, a fan and a door sensor.
    pub fn bridge(code: &str) -> Self {
        let mut b = Builder { layout: vec![], chars: BTreeMap::new() };
        b.acc(1, "Home Bridge", "Acme", "BR-1", "BR0001");
        b.acc(2, "Desk Lamp", "Acme", "BULB-CT", "BU0002");
        b.svc(
            2,
            "43",
            10,
            &[
                (11, "25", PRWN, "bool", json!(true)),
                (12, "8", PRWN, "int", json!(50)),
                (13, "CE", PRWN, "uint32", json!(250)),
            ],
        );
        b.acc(3, "Front Door", "Acme", "LOCK-1", "LO0003");
        b.svc(3, "45", 10, &[(11, "1D", PRN, "uint8", json!(1)), (12, "1E", PRWN, "uint8", json!(1))]);
        b.acc(4, "Office Blind", "Acme", "BLIND-1", "BL0004");
        b.svc(
            4,
            "8C",
            10,
            &[
                (11, "6D", PRN, "uint8", json!(100)),
                (12, "7C", PRWN, "uint8", json!(100)),
                (13, "72", PRN, "uint8", json!(2)),
                (14, "6F", &["pw"], "bool", Value::Null),
            ],
        );
        b.acc(5, "Ceiling Fan", "Acme", "FAN-1", "FA0005");
        b.svc(5, "B7", 10, &[(11, "B0", PRWN, "uint8", json!(0)), (12, "29", PRWN, "float", json!(0))]);
        b.acc(6, "Patio Door", "Acme", "CONTACT-1", "CO0006");
        b.svc(6, "80", 10, &[(11, "6A", PRN, "uint8", json!(0))]);
        Self::from("DE:AD:BE:EF:00:01", "Home Bridge", "BR-1", 2, code, b)
    }

    pub fn id(&self) -> String {
        self.0.lock().unwrap().id.clone()
    }

    /// The mDNS advertisement for this accessory.
    pub fn mdns(&self, host: &str, port: u16) -> MdnsService {
        let s = self.0.lock().unwrap();
        MdnsService {
            instance_name: format!("{}._hap._tcp.local.", s.name),
            service_type: "_hap._tcp.local.".into(),
            hostname: format!("{}.local.", s.name.replace(' ', "-")),
            addresses: vec![host.to_string()],
            port,
            txt: vec![
                ("c#".into(), "1".into()),
                ("ff".into(), "0".into()),
                ("id".into(), s.id.clone()),
                ("md".into(), s.model.clone()),
                ("pv".into(), "1.1".into()),
                ("s#".into(), "1".into()),
                ("sf".into(), if s.pairings.is_empty() { "1" } else { "0" }.into()),
                ("ci".into(), s.category.to_string()),
            ],
        }
    }

    /// A physical change (someone touched the device): updates and notifies everyone subscribed.
    pub fn set(&self, aid: u64, iid: u64, value: Value) {
        let mut s = self.0.lock().unwrap();
        s.chars.get_mut(&(aid, iid)).unwrap().value = value.clone();
        s.notify(&[(aid, iid)], None);
    }

    pub fn get(&self, aid: u64, iid: u64) -> Value {
        self.0.lock().unwrap().chars[&(aid, iid)].value.clone()
    }

    /// Drop every open session (accessory rebooted / Wi-Fi blip).
    pub fn kick(&self) {
        for s in self.0.lock().unwrap().sessions.values_mut() {
            s.2 = true;
        }
    }

    pub fn open_sessions(&self) -> usize {
        self.0.lock().unwrap().sessions.values().filter(|s| !s.2).count()
    }

    pub fn session(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let me = self.clone();
        move || {
            let id = {
                let mut s = me.0.lock().unwrap();
                let id = s.next_session;
                s.next_session += 1;
                s.sessions.insert(id, (BTreeSet::new(), VecDeque::new(), false));
                id
            };
            Box::new(Conn {
                acc: me.clone(),
                sid: id,
                buf: vec![],
                pending: vec![],
                phase: Phase::Plain,
                srp: None,
                verify: None,
                keys: None,
            })
        }
    }
}

impl State {
    fn database(&self) -> Value {
        let accs: Vec<Value> = self
            .layout
            .iter()
            .map(|(aid, svcs)| {
                let services: Vec<Value> = svcs
                    .iter()
                    .map(|(ty, iid, chars)| {
                        let cs: Vec<Value> = chars
                            .iter()
                            .map(|ciid| {
                                let c = &self.chars[&(*aid, *ciid)];
                                let mut v = json!({ "iid": ciid, "type": c.ty, "perms": c.perms, "format": c.format });
                                if c.perms.contains(&"pr") {
                                    v["value"] = c.value.clone();
                                }
                                v
                            })
                            .collect();
                        json!({ "iid": iid, "type": ty, "characteristics": cs })
                    })
                    .collect();
                json!({ "aid": aid, "services": services })
            })
            .collect();
        json!({ "accessories": accs })
    }

    fn notify(&mut self, changed: &[(u64, u64)], except: Option<u64>) {
        for (sid, (subs, out, closed)) in &mut self.sessions {
            if *closed {
                continue;
            }
            let list: Vec<Value> = changed
                .iter()
                .filter(|k| subs.contains(k) && Some(*sid) != except)
                .map(|(a, i)| json!({ "aid": a, "iid": i, "value": self.chars[&(*a, *i)].value }))
                .collect();
            if list.is_empty() {
                continue;
            }
            let body = json!({ "characteristics": list }).to_string();
            out.push_back(
                format!(
                    "EVENT/1.0 200 OK\r\nContent-Type: application/hap+json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .into_bytes(),
            );
        }
    }

    fn type_of(&self, aid: u64, iid: u64) -> String {
        let t = self.chars[&(aid, iid)].ty.to_ascii_uppercase();
        t.split('-').next().unwrap().trim_start_matches('0').to_string()
    }

    /// Side effects a real device would produce after a write.
    fn after_write(&mut self, aid: u64, iid: u64) -> Vec<(u64, u64)> {
        let ty = self.type_of(aid, iid);
        let v = self.chars[&(aid, iid)].value.clone();
        let find = |s: &Self, want: &str| s.chars.keys().find(|(a, i)| *a == aid && s.type_of(*a, *i) == want).copied();
        let mut changed = vec![];
        let mut set = |s: &mut Self, want: &str, val: Value| {
            if let Some(k) = find(s, want) {
                s.chars.get_mut(&k).unwrap().value = val;
                changed.push(k);
            }
        };
        match ty.as_str() {
            "1E" => set(self, "1D", v),
            "7C" => {
                set(self, "6D", v);
                set(self, "72", json!(2));
            }
            "33" => {
                let cur = match v.as_u64() {
                    Some(1) => 1,
                    Some(2) => 2,
                    _ => 0,
                };
                set(self, "F", json!(cur));
            }
            _ => {}
        }
        changed
    }
}

enum Phase {
    Plain,
    Encrypted,
}

struct Srp {
    b: BigUint,
    b_pub: BigUint,
    v: BigUint,
    salt: [u8; 16],
    key: Option<Vec<u8>>,
}

struct Conn {
    acc: Accessory,
    sid: u64,
    buf: Vec<u8>,
    pending: Vec<u8>,
    phase: Phase,
    srp: Option<Srp>,
    verify: Option<([u8; 32], [u8; 32], [u8; 32])>, // (shared, our eph pub, their eph pub)
    keys: Option<([u8; 32], [u8; 32], u64, u64)>,   // (decrypt key, encrypt key, rx ctr, tx ctr)
}

fn http(status: &str, ct: &str, body: &[u8], chunked: bool) -> Vec<u8> {
    let mut out = if chunked {
        let mut o =
            format!("HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nTransfer-Encoding: chunked\r\n\r\n").into_bytes();
        for c in body.chunks(700) {
            o.extend(format!("{:x}\r\n", c.len()).into_bytes());
            o.extend_from_slice(c);
            o.extend(b"\r\n");
        }
        o.extend(b"0\r\n\r\n");
        return o;
    } else {
        format!("HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes()
    };
    out.extend_from_slice(body);
    out
}

fn tlv_resp(items: &[(u8, &[u8])]) -> Vec<u8> {
    http("200 OK", "application/pairing+tlv8", &tlv_enc(items), false)
}

impl Conn {
    fn take_request(buf: &mut Vec<u8>) -> Option<(String, String, Vec<u8>)> {
        let end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&buf[..end]).to_string();
        let len: usize = head
            .lines()
            .find_map(|l| {
                l.split_once(':')
                    .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .map(|(_, v)| v.trim().parse().unwrap_or(0))
            })
            .unwrap_or(0);
        if buf.len() < end + 4 + len {
            return None;
        }
        let mut first = head.lines().next().unwrap_or("").split(' ');
        let (m, p) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string());
        let body = buf[end + 4..end + 4 + len].to_vec();
        buf.drain(..end + 4 + len);
        Some((m, p, body))
    }

    fn pair_setup(&mut self, req: &BTreeMap<u8, Vec<u8>>) -> Vec<u8> {
        let state = req.get(&6).and_then(|v| v.first()).copied().unwrap_or(0);
        let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap();
        let g = BigUint::from(5u32);
        let mut s = self.acc.0.lock().unwrap();
        match state {
            1 => {
                if !s.pairings.is_empty() {
                    return tlv_resp(&[(6, &[2]), (7, &[6])]);
                }
                let salt = rand_bytes::<16>();
                let x = BigUint::from_bytes_be(&sha512(&[
                    &salt,
                    &sha512(&[format!("Pair-Setup:{}", s.setup_code).as_bytes()]),
                ]));
                let v = g.modpow(&x, &n);
                let k = BigUint::from_bytes_be(&sha512(&[&pad384(&n), &pad384(&g)]));
                let b = BigUint::from_bytes_be(&rand_bytes::<32>());
                let b_pub = (&k * &v + g.modpow(&b, &n)) % &n;
                // Like some real accessories, send B without leading-zero padding.
                let b_bytes = b_pub.to_bytes_be();
                self.srp = Some(Srp { b, b_pub, v, salt, key: None });
                tlv_resp(&[(6, &[2]), (2, &salt), (3, &b_bytes)])
            }
            3 => {
                let Some(srp) = self.srp.as_mut() else {
                    return tlv_resp(&[(6, &[4]), (7, &[1])]);
                };
                let a_pub = BigUint::from_bytes_be(&req[&3]);
                let u = BigUint::from_bytes_be(&sha512(&[&pad384(&a_pub), &pad384(&srp.b_pub)]));
                let secret = (&a_pub * srp.v.modpow(&u, &n)).modpow(&srp.b, &n);
                let key = sha512(&[&pad384(&secret)]);
                let hx: Vec<u8> =
                    sha512(&[&n.to_bytes_be()]).iter().zip(sha512(&[&g.to_bytes_be()])).map(|(a, b)| a ^ b).collect();
                let m1 =
                    sha512(&[&hx, &sha512(&[b"Pair-Setup"]), &srp.salt, &pad384(&a_pub), &pad384(&srp.b_pub), &key]);
                if m1 != req[&4] {
                    s.failed_setups += 1;
                    self.srp = None;
                    return tlv_resp(&[(6, &[4]), (7, &[2])]);
                }
                let m2 = sha512(&[&pad384(&a_pub), &m1, &key]);
                srp.key = Some(key);
                tlv_resp(&[(6, &[4]), (4, &m2)])
            }
            5 => {
                let Some(key) = self.srp.as_ref().and_then(|s| s.key.clone()) else {
                    return tlv_resp(&[(6, &[6]), (7, &[1])]);
                };
                let enc = derive(&key, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
                let cipher = ChaCha20Poly1305::new(Key::from_slice(&enc));
                let Ok(plain) = cipher.decrypt(Nonce::from_slice(&label_nonce("PS-Msg05")), req[&5].as_slice()) else {
                    return tlv_resp(&[(6, &[6]), (7, &[2])]);
                };
                let sub = tlv_dec(&plain);
                let (cid, cltpk, csig) = (&sub[&1], &sub[&3], &sub[&10]);
                let mut info =
                    derive(&key, "Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info").to_vec();
                info.extend(cid);
                info.extend(cltpk);
                let ok = VerifyingKey::from_bytes(cltpk.as_slice().try_into().unwrap())
                    .ok()
                    .zip(ed25519_dalek::Signature::from_slice(csig).ok())
                    .is_some_and(|(k, sg)| k.verify(&info, &sg).is_ok());
                if !ok {
                    return tlv_resp(&[(6, &[6]), (7, &[2])]);
                }
                s.pairings.insert(String::from_utf8_lossy(cid).to_string(), cltpk.clone());
                let ltpk = s.ltsk.verifying_key().to_bytes();
                let mut info =
                    derive(&key, "Pair-Setup-Accessory-Sign-Salt", "Pair-Setup-Accessory-Sign-Info").to_vec();
                info.extend(s.id.as_bytes());
                info.extend(ltpk);
                let sig = s.ltsk.sign(&info).to_bytes();
                let sub = tlv_enc(&[(1, s.id.as_bytes()), (3, &ltpk), (10, &sig)]);
                let sealed = cipher.encrypt(Nonce::from_slice(&label_nonce("PS-Msg06")), sub.as_slice()).unwrap();
                tlv_resp(&[(6, &[6]), (5, &sealed)])
            }
            _ => tlv_resp(&[(6, &[state + 1]), (7, &[1])]),
        }
    }

    fn pair_verify(&mut self, req: &BTreeMap<u8, Vec<u8>>) -> Vec<u8> {
        let state = req.get(&6).and_then(|v| v.first()).copied().unwrap_or(0);
        let mut s = self.acc.0.lock().unwrap();
        match state {
            1 => {
                let theirs: [u8; 32] = req[&3].as_slice().try_into().unwrap();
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
                tlv_resp(&[(6, &[2]), (3, &ours), (5, &sealed)])
            }
            3 => {
                let Some((shared, ours, theirs)) = self.verify.take() else {
                    return tlv_resp(&[(6, &[4]), (7, &[1])]);
                };
                let key = derive(&shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
                let Ok(plain) = ChaCha20Poly1305::new(Key::from_slice(&key))
                    .decrypt(Nonce::from_slice(&label_nonce("PV-Msg03")), req[&5].as_slice())
                else {
                    return tlv_resp(&[(6, &[4]), (7, &[2])]);
                };
                let sub = tlv_dec(&plain);
                let cid = String::from_utf8_lossy(&sub[&1]).to_string();
                let Some(cltpk) = s.pairings.get(&cid) else {
                    return tlv_resp(&[(6, &[4]), (7, &[2])]);
                };
                let mut info = theirs.to_vec();
                info.extend(cid.as_bytes());
                info.extend(ours);
                let ok = VerifyingKey::from_bytes(cltpk.as_slice().try_into().unwrap())
                    .ok()
                    .zip(ed25519_dalek::Signature::from_slice(&sub[&10]).ok())
                    .is_some_and(|(k, sg)| k.verify(&info, &sg).is_ok());
                if !ok {
                    return tlv_resp(&[(6, &[4]), (7, &[2])]);
                }
                s.verifies += 1;
                self.keys = Some((
                    derive(&shared, "Control-Salt", "Control-Write-Encryption-Key"),
                    derive(&shared, "Control-Salt", "Control-Read-Encryption-Key"),
                    0,
                    0,
                ));
                self.phase = Phase::Encrypted;
                tlv_resp(&[(6, &[4])])
            }
            _ => tlv_resp(&[(6, &[state + 1]), (7, &[1])]),
        }
    }

    fn handle(&mut self, method: &str, path: &str, body: &[u8]) -> Vec<u8> {
        let mut s = self.acc.0.lock().unwrap();
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        match (method, route) {
            ("GET", "/accessories") => {
                let chunked = s.chunked;
                http("200 OK", "application/hap+json", s.database().to_string().as_bytes(), chunked)
            }
            ("GET", "/characteristics") => {
                let ids = query.strip_prefix("id=").unwrap_or("");
                let list: Vec<Value> = ids
                    .split(',')
                    .filter_map(|p| p.split_once('.'))
                    .filter_map(|(a, i)| Some((a.parse::<u64>().ok()?, i.parse::<u64>().ok()?)))
                    .filter_map(|k| s.chars.get(&k).map(|c| json!({ "aid": k.0, "iid": k.1, "value": c.value })))
                    .collect();
                http("200 OK", "application/hap+json", json!({ "characteristics": list }).to_string().as_bytes(), false)
            }
            ("PUT", "/characteristics") => {
                let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                let mut statuses = vec![];
                let mut changed = vec![];
                let mut side = vec![];
                for c in v["characteristics"].as_array().into_iter().flatten() {
                    let k = (c["aid"].as_u64().unwrap_or(0), c["iid"].as_u64().unwrap_or(0));
                    let Some(ch) = s.chars.get(&k).cloned() else {
                        statuses.push(json!({ "aid": k.0, "iid": k.1, "status": -70409 }));
                        continue;
                    };
                    if let Some(ev) = c["ev"].as_bool() {
                        if !ch.perms.contains(&"ev") {
                            statuses.push(json!({ "aid": k.0, "iid": k.1, "status": -70406 }));
                            continue;
                        }
                        let subs = &mut s.sessions.get_mut(&self.sid).unwrap().0;
                        if ev {
                            subs.insert(k);
                        } else {
                            subs.remove(&k);
                        }
                    }
                    if let Some(val) = c.get("value") {
                        if !ch.perms.contains(&"pw") {
                            statuses.push(json!({ "aid": k.0, "iid": k.1, "status": -70404 }));
                            continue;
                        }
                        s.writes.push(json!({ "aid": k.0, "iid": k.1, "value": val }));
                        s.chars.get_mut(&k).unwrap().value = val.clone();
                        changed.push(k);
                        side.extend(s.after_write(k.0, k.1));
                    }
                    statuses.push(json!({ "aid": k.0, "iid": k.1, "status": 0 }));
                }
                // Other controllers hear about the write; derived changes go to everyone.
                s.notify(&changed, Some(self.sid));
                s.notify(&side, None);
                if statuses.iter().all(|x| x["status"] == 0) {
                    b"HTTP/1.1 204 No Content\r\n\r\n".to_vec()
                } else {
                    http(
                        "207 Multi-Status",
                        "application/hap+json",
                        json!({ "characteristics": statuses }).to_string().as_bytes(),
                        false,
                    )
                }
            }
            ("POST", "/pairings") => {
                let req = tlv_dec(body);
                if req.get(&0).and_then(|m| m.first()) == Some(&4) {
                    let id = String::from_utf8_lossy(&req[&1]).to_string();
                    s.pairings.remove(&id);
                    for (sid, sess) in &mut s.sessions {
                        if *sid != self.sid {
                            sess.2 = true;
                        }
                    }
                    return tlv_resp(&[(6, &[2])]);
                }
                tlv_resp(&[(6, &[2]), (7, &[1])])
            }
            _ => http("404 Not Found", "application/hap+json", b"{}", false),
        }
    }

    fn seal(&mut self, plain: &[u8]) -> Vec<u8> {
        let (_, enc, _, tx) = self.keys.as_mut().unwrap();
        let cipher = ChaCha20Poly1305::new(Key::from_slice(enc));
        let mut out = vec![];
        for chunk in plain.chunks(1024) {
            let aad = (chunk.len() as u16).to_le_bytes();
            let sealed = cipher.encrypt(Nonce::from_slice(&ctr_nonce(*tx)), Payload { msg: chunk, aad: &aad }).unwrap();
            *tx += 1;
            out.extend(aad);
            out.extend(sealed);
        }
        out
    }
}

impl FakeTcpSession for Conn {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.acc.0.lock().unwrap().sessions.get(&self.sid).is_none_or(|s| s.2) {
            return None;
        }
        let mut out = vec![];
        match self.phase {
            Phase::Plain => {
                self.buf.extend_from_slice(data);
                while let Some((m, p, body)) = Self::take_request(&mut self.buf) {
                    let req = tlv_dec(&body);
                    let resp = match (m.as_str(), p.as_str()) {
                        ("POST", "/pair-setup") => self.pair_setup(&req),
                        ("POST", "/pair-verify") => self.pair_verify(&req),
                        // Everything else needs an encrypted session.
                        _ => b"HTTP/1.1 470 Connection Authorization Required\r\nContent-Length: 0\r\n\r\n".to_vec(),
                    };
                    out.extend(resp);
                    if matches!(self.phase, Phase::Encrypted) {
                        break;
                    }
                }
            }
            Phase::Encrypted => {
                self.buf.extend_from_slice(data);
                let mut plain = vec![];
                loop {
                    if self.buf.len() < 2 {
                        break;
                    }
                    let len = u16::from_le_bytes([self.buf[0], self.buf[1]]) as usize;
                    if self.buf.len() < 2 + len + 16 {
                        break;
                    }
                    let (dec, _, rx, _) = self.keys.as_mut().unwrap();
                    let aad = [self.buf[0], self.buf[1]];
                    let p = ChaCha20Poly1305::new(Key::from_slice(dec))
                        .decrypt(
                            Nonce::from_slice(&ctr_nonce(*rx)),
                            Payload { msg: &self.buf[2..2 + len + 16], aad: &aad },
                        )
                        .ok()?; // tampered or out-of-order frame: hang up like a real accessory
                    *rx += 1;
                    self.buf.drain(..2 + len + 16);
                    plain.extend(p);
                }
                self.plaintext_in(&plain, &mut out);
            }
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        if !matches!(self.phase, Phase::Encrypted) {
            return vec![];
        }
        let events: Vec<Vec<u8>> = {
            let mut s = self.acc.0.lock().unwrap();
            match s.sessions.get_mut(&self.sid) {
                Some(sess) => sess.1.drain(..).collect(),
                None => vec![],
            }
        };
        let mut out = vec![];
        for e in events {
            out.extend(self.seal(&e));
        }
        out
    }

    fn is_closed(&self) -> bool {
        self.acc.0.lock().unwrap().sessions.get(&self.sid).is_none_or(|s| s.2)
    }
}

impl Conn {
    fn plaintext_in(&mut self, plain: &[u8], out: &mut Vec<u8>) {
        self.pending.extend_from_slice(plain);
        while let Some((m, p, body)) = Self::take_request(&mut self.pending) {
            let resp = self.handle(&m, &p, &body);
            out.extend(self.seal(&resp));
        }
    }
}
