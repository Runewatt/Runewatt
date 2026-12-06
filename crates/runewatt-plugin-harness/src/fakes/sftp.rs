//! A simulated SSH server with SFTP, for the sftp plugin: curve25519-sha256, an ssh-ed25519
//! host key, chacha20-poly1305@openssh.com, strict key exchange, publickey and password
//! sign-in, one session channel with flow control, and the SFTP version 3 requests a backup
//! needs over an in-memory file tree. It records what a real server would refuse in
//! `violations`, and can re-key mid-transfer, short reads, drop connections and swap its
//! host key. It was checked against the OpenSSH 9.9 `sftp` client.

use chacha20::ChaCha20Legacy;
use chacha20::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use poly1305::Poly1305;
use poly1305::universal_hash::KeyInit;
use runewatt_lan::FakeTcpSession;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

pub const HOST: &str = "192.168.1.60";
pub const USER: &str = "house";
pub const HOME: &str = "/home/house";
pub const PASSWORD: &str = "correct horse";
const SERVER_VERSION: &str = "SSH-2.0-OpenSSH_9.6 FakeSFTP";
/// The channel window the server offers, topped up when half is used: small, so a client
/// sending a 1 MiB part has to wait for it.
const SERVER_WINDOW: u32 = 256 << 10;
const SERVER_MAX_DATA: u32 = 32 << 10;

#[derive(Debug, Clone)]
pub struct State {
    /// Full paths to contents.
    pub files: BTreeMap<String, Vec<u8>>,
    pub dirs: BTreeSet<String>,
    /// The permissions files and folders were made with.
    pub modes: BTreeMap<String, u32>,
    pub authorized: Vec<[u8; 32]>,
    pub password: Option<String>,
    pub posix_rename: bool,
    pub strict: bool,
    /// The ciphers offered (both directions).
    pub ciphers: String,
    pub host_keys: String,
    host_seed: [u8; 32],
    /// The most a READ answers with.
    pub max_read: usize,
    /// Begin a re-key once this many channel bytes have come in on a connection.
    pub rekey_after: Option<usize>,
    pub rekeys: u32,
    pub connections: u32,
    /// How each sign-in went: "publickey", "password".
    pub logins: Vec<String>,
    generation: u32,
    /// Things the client did that a real server would refuse.
    pub violations: Vec<String>,
    pub client_version: String,
    pub largest_write: usize,
}

#[derive(Clone)]
pub struct SftpServer(pub Arc<Mutex<State>>);

impl Default for SftpServer {
    fn default() -> Self {
        Self::new()
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64(data: &[u8]) -> String {
    let mut out = String::new();
    for c in data.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..=c.len() {
            out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut bits = 0u32;
    let mut n = 0;
    let mut out = Vec::new();
    for ch in s.trim_end_matches('=').bytes() {
        bits = (bits << 6) | B64.iter().position(|&b| b == ch)? as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

fn key_blob(pk: &[u8; 32]) -> Vec<u8> {
    let mut w = W::default();
    w.string(b"ssh-ed25519").string(pk);
    w.0
}

impl SftpServer {
    pub fn new() -> Self {
        let dirs = ["/", "/home", HOME].into_iter().map(str::to_owned).collect();
        SftpServer(Arc::new(Mutex::new(State {
            files: BTreeMap::new(),
            dirs,
            modes: BTreeMap::new(),
            authorized: vec![],
            password: None,
            posix_rename: true,
            strict: true,
            ciphers: "aes128-ctr,chacha20-poly1305@openssh.com".into(),
            host_keys: "rsa-sha2-512,ssh-ed25519".into(),
            host_seed: [7; 32],
            max_read: 32 << 10,
            rekey_after: None,
            rekeys: 0,
            connections: 0,
            logins: vec![],
            generation: 0,
            violations: vec![],
            client_version: String::new(),
            largest_write: 0,
        })))
    }

    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }

    pub fn with(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }

    /// Takes an `authorized_keys` line (`ssh-ed25519 AAAA… comment`).
    pub fn authorize(&self, line: &str) {
        let mut parts = line.split_whitespace();
        assert_eq!(parts.next(), Some("ssh-ed25519"), "{line}");
        let blob = unb64(parts.next().expect("a key")).expect("base64");
        assert_eq!(&blob[..15], b"\0\0\0\x0bssh-ed25519");
        self.0.lock().unwrap().authorized.push(blob[19..51].try_into().unwrap());
    }

    /// The host key's fingerprint, as `ssh-keygen -l` shows it.
    pub fn fingerprint(&self) -> String {
        let pk = SigningKey::from_bytes(&self.0.lock().unwrap().host_seed).verifying_key();
        format!("SHA256:{}", b64(&Sha256::digest(key_blob(pk.as_bytes()))))
    }

    /// As if the server were reinstalled.
    pub fn new_host_key(&self) {
        self.0.lock().unwrap().host_seed = [9; 32];
    }

    /// Closes every open connection, as an idle timeout or a reboot would.
    pub fn hang_up(&self) {
        self.0.lock().unwrap().generation += 1;
    }

    /// The full path for one relative to the account's home folder.
    pub fn home(path: &str) -> String {
        format!("{HOME}/{path}")
    }

    pub fn factory(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let s = self.clone();
        move || {
            let generation = {
                let mut st = s.0.lock().unwrap();
                st.connections += 1;
                st.generation
            };
            Box::new(Session::new(s.clone(), generation))
        }
    }
}

#[derive(Default)]
struct W(Vec<u8>);

impl W {
    fn new(kind: u8) -> Self {
        W(vec![kind])
    }
    fn byte(&mut self, b: u8) -> &mut Self {
        self.0.push(b);
        self
    }
    fn u32(&mut self, n: u32) -> &mut Self {
        self.0.extend_from_slice(&n.to_be_bytes());
        self
    }
    fn u64(&mut self, n: u64) -> &mut Self {
        self.0.extend_from_slice(&n.to_be_bytes());
        self
    }
    fn string(&mut self, s: &[u8]) -> &mut Self {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s);
        self
    }
    fn mpint(&mut self, n: &[u8]) -> &mut Self {
        let n = &n[n.iter().position(|&b| b != 0).unwrap_or(n.len())..];
        if n.first().is_some_and(|b| b & 0x80 != 0) {
            self.u32(n.len() as u32 + 1).byte(0);
        } else {
            self.u32(n.len() as u32);
        }
        self.0.extend_from_slice(n);
        self
    }
}

struct R<'a>(&'a [u8]);

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }
    fn string(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn text(&mut self) -> Option<String> {
        Some(String::from_utf8_lossy(self.string()?).into_owned())
    }
    fn names(&mut self) -> Option<Vec<String>> {
        Some(self.text()?.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect())
    }
}

#[derive(Clone, Copy)]
struct Keys {
    main: [u8; 32],
    header: [u8; 32],
}

fn chacha(key: &[u8; 32], seq: u32, block: u64) -> ChaCha20Legacy {
    let mut c = ChaCha20Legacy::new(key.into(), &u64::from(seq).to_be_bytes().into());
    c.seek(block * 64);
    c
}

fn poly_key(k: &Keys, seq: u32) -> [u8; 32] {
    let mut p = [0u8; 32];
    chacha(&k.main, seq, 0).apply_keystream(&mut p);
    p
}

enum Handle {
    File { path: String, write: bool },
    Dir { entries: Vec<(String, u32, u64)>, at: usize },
}

struct Chan {
    client_id: u32,
    client_window: u64,
    client_max: usize,
    our_window: u32,
    out: Vec<u8>,
    sftp: bool,
    closing: bool,
}

struct Session {
    srv: SftpServer,
    generation: u32,
    buf: Vec<u8>,
    client_version: Option<String>,
    send_seq: u32,
    recv_seq: u32,
    send_keys: Option<Keys>,
    recv_keys: Option<Keys>,
    next_recv_keys: Option<Keys>,
    our_kexinit: Vec<u8>,
    their_kexinit: Vec<u8>,
    strict: bool,
    session_id: Vec<u8>,
    /// Between our KEXINIT (or theirs) and our NEWKEYS: only key exchange goes out.
    kexing: bool,
    held: Vec<Vec<u8>>,
    user: Option<String>,
    chan: Option<Chan>,
    out: Vec<u8>,
    closed: bool,
    received: usize,
    rekeyed: bool,
    sftp_in: Vec<u8>,
    handles: HashMap<Vec<u8>, Handle>,
    next_handle: u32,
}

const KEX_MESSAGES: [u8; 5] = [1, 20, 21, 30, 31];

impl Session {
    fn new(srv: SftpServer, generation: u32) -> Self {
        Session {
            srv,
            generation,
            buf: vec![],
            client_version: None,
            send_seq: 0,
            recv_seq: 0,
            send_keys: None,
            recv_keys: None,
            next_recv_keys: None,
            our_kexinit: vec![],
            their_kexinit: vec![],
            strict: false,
            session_id: vec![],
            kexing: false,
            held: vec![],
            user: None,
            chan: None,
            out: vec![],
            closed: false,
            received: 0,
            rekeyed: false,
            sftp_in: vec![],
            handles: HashMap::new(),
            next_handle: 1,
        }
    }

    fn violation(&mut self, what: impl Into<String>) {
        let what = what.into();
        self.srv.0.lock().unwrap().violations.push(what);
        self.closed = true;
    }

    fn kexinit(&mut self) -> Vec<u8> {
        let st = self.srv.state();
        let mut w = W::new(20);
        w.0.extend_from_slice(&rand::random::<[u8; 16]>());
        let kex = if st.strict && self.session_id.is_empty() {
            "curve25519-sha256,curve25519-sha256@libssh.org,kex-strict-s-v00@openssh.com"
        } else {
            "curve25519-sha256,curve25519-sha256@libssh.org"
        };
        w.string(kex.as_bytes())
            .string(st.host_keys.as_bytes())
            .string(st.ciphers.as_bytes())
            .string(st.ciphers.as_bytes())
            .string(b"hmac-sha2-256,hmac-sha1")
            .string(b"hmac-sha2-256,hmac-sha1")
            .string(b"none,zlib@openssh.com")
            .string(b"none,zlib@openssh.com")
            .string(b"")
            .string(b"")
            .byte(0)
            .u32(0);
        w.0
    }

    fn send(&mut self, payload: Vec<u8>) {
        if self.kexing && !KEX_MESSAGES.contains(&payload[0]) {
            self.held.push(payload);
            return;
        }
        let counted = payload.len() + if self.send_keys.is_some() { 1 } else { 5 };
        let mut pad = 8 - counted % 8;
        if pad < 4 {
            pad += 8;
        }
        let len = 1 + payload.len() + pad;
        let mut p = (len as u32).to_be_bytes().to_vec();
        p.push(pad as u8);
        p.extend_from_slice(&payload);
        p.extend(std::iter::repeat_n(0x5a, pad));
        if let Some(k) = self.send_keys {
            chacha(&k.header, self.send_seq, 0).apply_keystream(&mut p[..4]);
            chacha(&k.main, self.send_seq, 1).apply_keystream(&mut p[4..]);
            let tag = Poly1305::new((&poly_key(&k, self.send_seq)).into()).compute_unpadded(&p);
            p.extend_from_slice(&tag);
        }
        self.send_seq = self.send_seq.wrapping_add(1);
        self.out.extend_from_slice(&p);
    }

    /// The next whole packet's payload, if it's all here.
    fn packet(&mut self) -> Option<Vec<u8>> {
        if self.buf.len() < 4 {
            return None;
        }
        let body = if let Some(k) = self.recv_keys {
            let mut l = [self.buf[0], self.buf[1], self.buf[2], self.buf[3]];
            chacha(&k.header, self.recv_seq, 0).apply_keystream(&mut l);
            let len = u32::from_be_bytes(l) as usize;
            if len > 1 << 20 || !len.is_multiple_of(8) || len < 8 {
                self.violation(format!("packet length {len} (not a multiple of 8, or too big)"));
                return None;
            }
            if self.buf.len() < 4 + len + 16 {
                return None;
            }
            let want = Poly1305::new((&poly_key(&k, self.recv_seq)).into()).compute_unpadded(&self.buf[..4 + len]);
            if want.as_slice() != &self.buf[4 + len..4 + len + 16] {
                self.violation("a packet's MAC is wrong");
                return None;
            }
            let mut body = self.buf[4..4 + len].to_vec();
            chacha(&k.main, self.recv_seq, 1).apply_keystream(&mut body);
            self.buf.drain(..4 + len + 16);
            body
        } else {
            let len = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
            if !(4 + len).is_multiple_of(8) || len > 1 << 20 {
                self.violation(format!("plain packet length {len} isn't aligned to 8"));
                return None;
            }
            if self.buf.len() < 4 + len {
                return None;
            }
            let body = self.buf[4..4 + len].to_vec();
            self.buf.drain(..4 + len);
            body
        };
        self.recv_seq = self.recv_seq.wrapping_add(1);
        let pad = body[0] as usize;
        if pad < 4 || pad + 2 > body.len() {
            self.violation(format!("padding of {pad}"));
            return None;
        }
        Some(body[1..body.len() - pad].to_vec())
    }

    fn derive(&self, k: &[u8], h: &[u8], letter: u8) -> Keys {
        let main: [u8; 32] = Sha256::new()
            .chain_update(k)
            .chain_update(h)
            .chain_update([letter])
            .chain_update(&self.session_id)
            .finalize()
            .into();
        let header: [u8; 32] = Sha256::new().chain_update(k).chain_update(h).chain_update(main).finalize().into();
        Keys { main, header }
    }

    fn handle(&mut self, p: Vec<u8>) {
        let first_kex = self.recv_keys.is_none();
        if first_kex && self.strict && !KEX_MESSAGES.contains(&p[0]) {
            return self.violation(format!("message {} during strict key exchange", p[0]));
        }
        let mut r = R(&p[1..]);
        match p[0] {
            1 => self.closed = true,
            2 | 4 => {}
            20 => self.on_kexinit(&p),
            30 => self.on_ecdh(r.string().unwrap_or_default().to_vec()),
            21 => {
                let Some(k) = self.next_recv_keys.take() else {
                    return self.violation("NEWKEYS before the key exchange");
                };
                self.recv_keys = Some(k);
                if self.strict {
                    self.recv_seq = 0;
                }
            }
            5 => {
                if r.text().as_deref() == Some("ssh-userauth") {
                    let mut w = W::new(6);
                    w.string(b"ssh-userauth");
                    self.send(w.0);
                } else {
                    self.violation("asked for a service other than ssh-userauth");
                }
            }
            50 => self.on_userauth(&p),
            80 => {
                r.string();
                if r.byte() == Some(1) {
                    self.send(vec![82]);
                }
            }
            90..=100 if self.user.is_none() => self.violation("channel message before signing in"),
            90 => {
                let kind = r.text().unwrap_or_default();
                let (client_id, window, max) = (r.u32().unwrap_or(0), r.u32().unwrap_or(0), r.u32().unwrap_or(0));
                if kind != "session" || self.chan.is_some() {
                    let mut w = W::new(92);
                    w.u32(client_id).u32(1).string(b"no").string(b"");
                    return self.send(w.0);
                }
                self.chan = Some(Chan {
                    client_id,
                    client_window: u64::from(window),
                    client_max: max as usize,
                    our_window: SERVER_WINDOW,
                    out: vec![],
                    sftp: false,
                    closing: false,
                });
                let mut w = W::new(91);
                w.u32(client_id).u32(0).u32(SERVER_WINDOW).u32(SERVER_MAX_DATA);
                self.send(w.0);
            }
            93 => {
                r.u32();
                let n = r.u32().unwrap_or(0);
                if let Some(c) = &mut self.chan {
                    c.client_window += u64::from(n);
                }
            }
            94 => {
                r.u32();
                let data = r.string().unwrap_or_default().to_vec();
                self.on_data(&data);
            }
            96 | 97 => {
                if let Some(c) = self.chan.as_mut()
                    && !c.closing
                {
                    c.closing = true;
                    let id = c.client_id;
                    let mut w = W::new(97);
                    w.u32(id);
                    self.send(w.0);
                }
                if p[0] == 97 {
                    self.closed = true;
                }
            }
            98 => {
                r.u32();
                let kind = r.text().unwrap_or_default();
                let reply = r.byte() == Some(1);
                let ok = kind == "subsystem" && r.text().as_deref() == Some("sftp");
                let Some(c) = self.chan.as_mut() else { return self.violation("request on no channel") };
                c.sftp |= ok;
                let id = c.client_id;
                if reply {
                    let mut w = W::new(if ok { 99 } else { 100 });
                    w.u32(id);
                    self.send(w.0);
                }
            }
            _ => {
                let mut w = W::new(3);
                w.u32(self.recv_seq.wrapping_sub(1));
                self.send(w.0);
            }
        }
    }

    fn on_kexinit(&mut self, p: &[u8]) {
        self.their_kexinit = p.to_vec();
        if self.our_kexinit.is_empty() {
            self.our_kexinit = self.kexinit();
            self.kexing = true;
            let ours = self.our_kexinit.clone();
            self.send(ours);
        }
        let mut r = R(&p[17..]);
        let kex = r.names().unwrap_or_default();
        let host_keys = r.names().unwrap_or_default();
        let (cs, sc) = (r.names().unwrap_or_default(), r.names().unwrap_or_default());
        let st = self.srv.state();
        if self.session_id.is_empty() {
            self.strict = st.strict && kex.iter().any(|k| k == "kex-strict-c-v00@openssh.com");
            if self.strict && self.recv_seq != 1 {
                return self.violation("KEXINIT wasn't the first packet");
            }
        }
        let ours: Vec<&str> = st.ciphers.split(',').collect();
        let ok = kex.iter().any(|k| k.starts_with("curve25519-sha256"))
            && host_keys.iter().any(|k| k == "ssh-ed25519")
            && st.host_keys.split(',').any(|k| k == "ssh-ed25519")
            && cs.iter().find(|c| ours.contains(&c.as_str())).map(String::as_str)
                == Some("chacha20-poly1305@openssh.com")
            && sc.iter().find(|c| ours.contains(&c.as_str())).map(String::as_str)
                == Some("chacha20-poly1305@openssh.com");
        if !ok {
            let mut w = W::new(1);
            w.u32(3).string(b"no matching algorithms").string(b"");
            self.kexing = false;
            self.send(w.0);
            self.closed = true;
        }
    }

    fn on_ecdh(&mut self, q_c: Vec<u8>) {
        let Ok(q_c32) = <[u8; 32]>::try_from(q_c.as_slice()) else {
            return self.violation("a key share of the wrong size");
        };
        let secret = x25519_dalek::StaticSecret::from(rand::random::<[u8; 32]>());
        let q_s = x25519_dalek::PublicKey::from(&secret);
        let shared = secret.diffie_hellman(&x25519_dalek::PublicKey::from(q_c32));
        let host = SigningKey::from_bytes(&self.srv.state().host_seed);
        let k_s = key_blob(host.verifying_key().as_bytes());
        let mut k = W::default();
        k.mpint(shared.as_bytes());
        let mut h = W::default();
        h.string(self.client_version.clone().unwrap_or_default().as_bytes())
            .string(SERVER_VERSION.as_bytes())
            .string(&self.their_kexinit)
            .string(&self.our_kexinit)
            .string(&k_s)
            .string(&q_c)
            .string(q_s.as_bytes());
        h.0.extend_from_slice(&k.0);
        let h = Sha256::digest(&h.0).to_vec();
        if self.session_id.is_empty() {
            self.session_id = h.clone();
        }
        let mut sig = W::default();
        sig.string(b"ssh-ed25519").string(&host.sign(&h).to_bytes());
        let mut w = W::new(31);
        w.string(&k_s).string(q_s.as_bytes()).string(&sig.0);
        self.send(w.0);
        self.send(vec![21]);
        self.send_keys = Some(self.derive(&k.0, &h, b'D'));
        self.next_recv_keys = Some(self.derive(&k.0, &h, b'C'));
        if self.strict {
            self.send_seq = 0;
        }
        self.kexing = false;
        self.our_kexinit.clear();
        for p in std::mem::take(&mut self.held) {
            self.send(p);
        }
    }

    fn on_userauth(&mut self, p: &[u8]) {
        let mut r = R(&p[1..]);
        let user = r.text().unwrap_or_default();
        let service = r.text().unwrap_or_default();
        let method = r.text().unwrap_or_default();
        let st = self.srv.state();
        let methods = if st.password.is_some() { "publickey,password" } else { "publickey" };
        let fail = |s: &mut Session| {
            let mut w = W::new(51);
            w.string(methods.as_bytes()).byte(0);
            s.send(w.0);
        };
        if user != USER || service != "ssh-connection" {
            return fail(self);
        }
        match method.as_str() {
            "publickey" => {
                let signed = r.byte() == Some(1);
                let alg = r.string().unwrap_or_default().to_vec();
                let blob = r.string().unwrap_or_default().to_vec();
                let pk: Option<[u8; 32]> = (blob.len() == 51 && blob[..15] == *b"\0\0\0\x0bssh-ed25519")
                    .then(|| blob[19..51].try_into().unwrap());
                let Some(pk) = pk.filter(|pk| alg == b"ssh-ed25519" && st.authorized.contains(pk)) else {
                    return fail(self);
                };
                if !signed {
                    let mut w = W::new(60);
                    w.string(&alg).string(&blob);
                    return self.send(w.0);
                }
                let mut sr = R(r.string().unwrap_or_default());
                let (salg, sig) = (sr.string().unwrap_or_default(), sr.string().unwrap_or_default());
                let mut data = W::default();
                data.string(&self.session_id)
                    .byte(50)
                    .string(user.as_bytes())
                    .string(b"ssh-connection")
                    .string(b"publickey")
                    .byte(1)
                    .string(&alg)
                    .string(&blob);
                let good = salg == b"ssh-ed25519"
                    && <[u8; 64]>::try_from(sig).is_ok_and(|sig| {
                        VerifyingKey::from_bytes(&pk)
                            .is_ok_and(|k| k.verify(&data.0, &Signature::from_bytes(&sig)).is_ok())
                    });
                if !good {
                    self.srv.0.lock().unwrap().violations.push("a publickey signature didn't verify".into());
                    return fail(self);
                }
                self.user = Some(user);
                self.srv.0.lock().unwrap().logins.push("publickey".into());
                self.send(vec![52]);
            }
            "password" => {
                r.byte();
                let pw = r.text().unwrap_or_default();
                if st.password.as_deref() != Some(pw.as_str()) {
                    return fail(self);
                }
                self.user = Some(user);
                self.srv.0.lock().unwrap().logins.push("password".into());
                self.send(vec![52]);
            }
            _ => fail(self),
        }
    }

    fn on_data(&mut self, data: &[u8]) {
        let Some(c) = self.chan.as_mut() else { return self.violation("data on no channel") };
        if data.len() > c.our_window as usize || data.len() > SERVER_MAX_DATA as usize {
            let window = c.our_window;
            return self.violation(format!("{} bytes of data with a window of {window}", data.len()));
        }
        c.our_window -= data.len() as u32;
        let adjust = (c.our_window < SERVER_WINDOW / 2).then(|| {
            let n = SERVER_WINDOW - c.our_window;
            c.our_window = SERVER_WINDOW;
            (c.client_id, n)
        });
        let sftp = c.sftp;
        if let Some((id, n)) = adjust {
            let mut w = W::new(93);
            w.u32(id).u32(n);
            self.send(w.0);
        }
        if !sftp {
            return self.violation("data before the SFTP subsystem started");
        }
        self.received += data.len();
        self.sftp_in.extend_from_slice(data);
        while self.sftp_in.len() >= 4 {
            let len = u32::from_be_bytes([self.sftp_in[0], self.sftp_in[1], self.sftp_in[2], self.sftp_in[3]]) as usize;
            if self.sftp_in.len() < 4 + len {
                break;
            }
            let packet: Vec<u8> = self.sftp_in.drain(..4 + len).skip(4).collect();
            let answer = self.sftp(&packet);
            let mut frame = (answer.len() as u32).to_be_bytes().to_vec();
            frame.extend(answer);
            if let Some(c) = self.chan.as_mut() {
                c.out.extend(frame);
            }
        }
        let st = self.srv.state();
        if let Some(n) = st.rekey_after
            && self.received >= n
            && !self.rekeyed
        {
            self.rekeyed = true;
            self.srv.0.lock().unwrap().rekeys += 1;
            self.our_kexinit = self.kexinit();
            let ours = self.our_kexinit.clone();
            self.send(ours);
            self.kexing = true;
        }
    }

    /// Sends what the channel's window allows.
    fn flush(&mut self) {
        loop {
            let Some(c) = self.chan.as_mut() else { return };
            let n = c.out.len().min(c.client_window as usize).min(c.client_max);
            if n == 0 {
                return;
            }
            let chunk: Vec<u8> = c.out.drain(..n).collect();
            c.client_window -= n as u64;
            let mut w = W::new(94);
            w.u32(c.client_id).string(&chunk);
            self.send(w.0);
        }
    }

    fn sftp(&mut self, p: &[u8]) -> Vec<u8> {
        let mut r = R(&p[1..]);
        if p[0] == 1 {
            let mut w = W::new(2);
            w.u32(3);
            if self.srv.state().posix_rename {
                w.string(b"posix-rename@openssh.com").string(b"1");
            }
            return w.0;
        }
        let id = r.u32().unwrap_or(0);
        let status = |code: u32, msg: &str| {
            let mut w = W::new(101);
            w.u32(id).u32(code).string(msg.as_bytes()).string(b"");
            w.0
        };
        let mut st = self.srv.0.lock().unwrap();
        match p[0] {
            3 => {
                let path = resolve(&r.text().unwrap_or_default());
                let flags = r.u32().unwrap_or(0);
                let mode = attrs_mode(&mut r);
                if st.dirs.contains(&path) {
                    return status(4, "is a folder");
                }
                if !st.dirs.contains(parent(&path)) {
                    return status(2, "no such folder");
                }
                if !st.files.contains_key(&path) {
                    if flags & 0x08 == 0 {
                        return status(2, "no such file");
                    }
                    st.files.insert(path.clone(), vec![]);
                    st.modes.insert(path.clone(), mode.unwrap_or(0o644));
                }
                if flags & 0x10 != 0 {
                    st.files.insert(path.clone(), vec![]);
                }
                let h = format!("h{}", self.next_handle).into_bytes();
                self.next_handle += 1;
                self.handles.insert(h.clone(), Handle::File { path, write: flags & 0x02 != 0 });
                let mut w = W::new(102);
                w.u32(id).string(&h);
                w.0
            }
            4 => match self.handles.remove(r.string().unwrap_or_default()) {
                Some(_) => status(0, ""),
                None => status(4, "no such handle"),
            },
            5 => {
                let h = r.string().unwrap_or_default();
                let (offset, len) = (r.u64().unwrap_or(0) as usize, r.u32().unwrap_or(0) as usize);
                let Some(Handle::File { path, .. }) = self.handles.get(h) else { return status(4, "bad handle") };
                let data = st.files.get(path).cloned().unwrap_or_default();
                if offset >= data.len() {
                    return status(1, "end of file");
                }
                let end = data.len().min(offset + len.min(st.max_read));
                let mut w = W::new(103);
                w.u32(id).string(&data[offset..end]);
                w.0
            }
            6 => {
                let h = r.string().unwrap_or_default();
                let offset = r.u64().unwrap_or(0) as usize;
                let data = r.string().unwrap_or_default();
                let Some(Handle::File { path, write: true }) = self.handles.get(h) else {
                    return status(3, "not open for writing");
                };
                st.largest_write = st.largest_write.max(data.len());
                let f = st.files.entry(path.clone()).or_default();
                if f.len() < offset + data.len() {
                    f.resize(offset + data.len(), 0);
                }
                f[offset..offset + data.len()].copy_from_slice(data);
                status(0, "")
            }
            16 => {
                let path = resolve(&r.text().unwrap_or_default());
                let mut w = W::new(104);
                w.u32(id).u32(1).string(path.as_bytes()).string(path.as_bytes()).u32(0);
                w.0
            }
            7 | 8 | 17 => {
                let path = if p[0] == 8 {
                    match self.handles.get(r.string().unwrap_or_default()) {
                        Some(Handle::File { path, .. }) => path.clone(),
                        _ => return status(4, "bad handle"),
                    }
                } else {
                    resolve(&r.text().unwrap_or_default())
                };
                let (perm, size) = if st.dirs.contains(&path) {
                    (0o040000 | st.modes.get(&path).copied().unwrap_or(0o755), 4096)
                } else if let Some(f) = st.files.get(&path) {
                    (0o100000 | st.modes.get(&path).copied().unwrap_or(0o644), f.len() as u64)
                } else {
                    return status(2, "no such file");
                };
                let mut w = W::new(105);
                w.u32(id).u32(0x05).u64(size).u32(perm);
                w.0
            }
            11 => {
                let path = resolve(&r.text().unwrap_or_default());
                if !st.dirs.contains(&path) {
                    return status(2, "no such folder");
                }
                let mut entries = vec![(".".to_owned(), 0o040755, 4096), ("..".to_owned(), 0o040755, 4096)];
                let prefix = if path == "/" { "/".to_owned() } else { format!("{path}/") };
                for d in &st.dirs {
                    if let Some(n) = d.strip_prefix(&prefix).filter(|n| !n.is_empty() && !n.contains('/')) {
                        entries.push((n.to_owned(), 0o040755, 4096));
                    }
                }
                for (f, data) in &st.files {
                    if let Some(n) = f.strip_prefix(&prefix).filter(|n| !n.contains('/')) {
                        entries.push((n.to_owned(), 0o100644, data.len() as u64));
                    }
                }
                let h = format!("d{}", self.next_handle).into_bytes();
                self.next_handle += 1;
                self.handles.insert(h.clone(), Handle::Dir { entries, at: 0 });
                let mut w = W::new(102);
                w.u32(id).string(&h);
                w.0
            }
            12 => {
                let Some(Handle::Dir { entries, at }) = self.handles.get_mut(r.string().unwrap_or_default()) else {
                    return status(4, "bad handle");
                };
                if *at >= entries.len() {
                    return status(1, "end of folder");
                }
                let page = &entries[*at..entries.len().min(*at + 2)];
                *at += page.len();
                let mut w = W::new(104);
                w.u32(id).u32(page.len() as u32);
                for (name, perm, size) in page {
                    let kind = if perm & 0o040000 != 0 { 'd' } else { '-' };
                    let long = format!("{kind}rw-r--r--    1 house    house    {size:>8} Dec  6 03:00 {name}");
                    w.string(name.as_bytes()).string(long.as_bytes()).u32(0x05).u64(*size).u32(*perm);
                }
                w.0
            }
            13 => {
                let path = resolve(&r.text().unwrap_or_default());
                match st.files.remove(&path) {
                    Some(_) => status(0, ""),
                    None => status(2, "no such file"),
                }
            }
            14 => {
                let path = resolve(&r.text().unwrap_or_default());
                let mode = attrs_mode(&mut r);
                if st.dirs.contains(&path) || st.files.contains_key(&path) {
                    return status(4, "already there");
                }
                if !st.dirs.contains(parent(&path)) {
                    return status(2, "no such folder");
                }
                st.dirs.insert(path.clone());
                st.modes.insert(path, mode.unwrap_or(0o755));
                status(0, "")
            }
            18 | 200 => {
                let posix = p[0] == 200;
                if posix && (r.text().as_deref() != Some("posix-rename@openssh.com") || !st.posix_rename) {
                    return status(8, "unsupported");
                }
                let from = resolve(&r.text().unwrap_or_default());
                let to = resolve(&r.text().unwrap_or_default());
                if !posix && st.files.contains_key(&to) {
                    return status(4, "file exists");
                }
                let Some(data) = st.files.remove(&from) else { return status(2, "no such file") };
                st.files.insert(to.clone(), data);
                if let Some(m) = st.modes.remove(&from) {
                    st.modes.insert(to, m);
                }
                status(0, "")
            }
            _ => status(8, "unsupported"),
        }
    }
}

fn attrs_mode(r: &mut R<'_>) -> Option<u32> {
    let flags = r.u32()?;
    if flags & 1 != 0 {
        r.u64()?;
    }
    if flags & 2 != 0 {
        r.u32()?;
        r.u32()?;
    }
    (flags & 4 != 0).then(|| r.u32()).flatten()
}

fn resolve(p: &str) -> String {
    let full = if p.starts_with('/') { p.to_owned() } else { format!("{HOME}/{p}") };
    let mut parts: Vec<&str> = vec![];
    for part in full.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

fn parent(p: &str) -> &str {
    match p.rfind('/') {
        Some(0) => "/",
        Some(i) => &p[..i],
        None => "/",
    }
}

impl FakeTcpSession for Session {
    fn greeting(&mut self) -> Vec<u8> {
        let mut g = format!("{SERVER_VERSION}\r\n").into_bytes();
        self.our_kexinit = self.kexinit();
        self.kexing = true;
        let ours = self.our_kexinit.clone();
        self.send(ours);
        g.extend(std::mem::take(&mut self.out));
        g
    }

    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.is_closed() {
            return None;
        }
        self.buf.extend_from_slice(data);
        if self.client_version.is_none() {
            let p = self.buf.iter().position(|&b| b == b'\n')?;
            let line: Vec<u8> = self.buf.drain(..=p).collect();
            let v = String::from_utf8_lossy(&line).trim_end().to_owned();
            self.srv.0.lock().unwrap().client_version = v.clone();
            self.client_version = Some(v);
        }
        while !self.closed
            && let Some(p) = self.packet()
        {
            self.handle(p);
            self.flush();
        }
        Some(std::mem::take(&mut self.out))
    }

    fn is_closed(&self) -> bool {
        self.closed || self.srv.0.lock().unwrap().generation != self.generation
    }
}
