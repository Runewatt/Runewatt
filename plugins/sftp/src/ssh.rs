//! A small SSH client (RFC 4253, 4252, 4254), enough for one SFTP session to a server on the
//! LAN: curve25519-sha256 key exchange, ssh-ed25519 host keys, chacha20-poly1305@openssh.com
//! (OpenSSH 6.5 and later, Dropbear 2020.79 and later), strict key exchange against the
//! Terrapin prefix attack, sign-in with an ed25519 key or a password, and one session channel.
//! Re-keying the server asks for is followed.

use crate::wire::{Reader, Writer};
use chacha20::ChaCha20Legacy;
use chacha20::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use poly1305::Poly1305;
use poly1305::universal_hash::KeyInit;
use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::util::base64_encode;
use sha2::{Digest, Sha256};
use std::time::Duration;

const CLIENT_VERSION: &str = "SSH-2.0-Runewatt_SFTP_1.0";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest packet taken from the server.
const MAX_PACKET: usize = 256 << 10;
/// The channel window offered to the server, topped up when half is used.
const WINDOW: u32 = 2 << 20;
/// The largest channel data packet offered to take.
const OUR_MAX_DATA: u32 = 64 << 10;
/// The largest channel data packet sent, whatever the server allows.
const MAX_DATA_OUT: usize = 32 << 10;

const KEX: &str = "curve25519-sha256";
const KEX_OLD: &str = "curve25519-sha256@libssh.org";
const STRICT_C: &str = "kex-strict-c-v00@openssh.com";
const STRICT_S: &str = "kex-strict-s-v00@openssh.com";
const HOST_KEY: &str = "ssh-ed25519";
const CIPHER: &str = "chacha20-poly1305@openssh.com";

const DISCONNECT: u8 = 1;
const IGNORE: u8 = 2;
const UNIMPLEMENTED: u8 = 3;
const DEBUG: u8 = 4;
const SERVICE_REQUEST: u8 = 5;
const SERVICE_ACCEPT: u8 = 6;
const EXT_INFO: u8 = 7;
const KEXINIT: u8 = 20;
const NEWKEYS: u8 = 21;
const KEX_ECDH_INIT: u8 = 30;
const KEX_ECDH_REPLY: u8 = 31;
const USERAUTH_REQUEST: u8 = 50;
const USERAUTH_FAILURE: u8 = 51;
const USERAUTH_SUCCESS: u8 = 52;
const USERAUTH_BANNER: u8 = 53;
const USERAUTH_PASSWD_CHANGEREQ: u8 = 60;
const GLOBAL_REQUEST: u8 = 80;
const REQUEST_FAILURE: u8 = 82;
const CHANNEL_OPEN: u8 = 90;
const CHANNEL_OPEN_CONFIRMATION: u8 = 91;
const CHANNEL_OPEN_FAILURE: u8 = 92;
const CHANNEL_WINDOW_ADJUST: u8 = 93;
const CHANNEL_DATA: u8 = 94;
const CHANNEL_EXTENDED_DATA: u8 = 95;
const CHANNEL_EOF: u8 = 96;
const CHANNEL_CLOSE: u8 = 97;
const CHANNEL_REQUEST: u8 = 98;
const CHANNEL_SUCCESS: u8 = 99;
const CHANNEL_FAILURE: u8 = 100;

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
    Ok(b)
}

fn denied(m: impl Into<String>) -> Error {
    Error::Host(HostError::Denied(m.into()))
}

/// The two chacha20 keys of one direction: `main` (K_2) for the payload and the poly1305 key,
/// `header` (K_1) for the packet length.
#[derive(Clone, Copy)]
struct Keys {
    main: [u8; 32],
    header: [u8; 32],
}

impl Keys {
    fn chacha(key: &[u8; 32], seq: u32, block: u64) -> ChaCha20Legacy {
        let nonce = u64::from(seq).to_be_bytes();
        let mut c = ChaCha20Legacy::new(key.into(), &nonce.into());
        c.seek(block * 64);
        c
    }

    fn poly_key(&self, seq: u32) -> [u8; 32] {
        let mut k = [0u8; 32];
        Self::chacha(&self.main, seq, 0).apply_keystream(&mut k);
        k
    }

    /// Encrypts `p` (length, padding length, payload, padding) and appends the tag.
    fn seal(&self, seq: u32, p: &mut Vec<u8>) {
        Self::chacha(&self.header, seq, 0).apply_keystream(&mut p[..4]);
        Self::chacha(&self.main, seq, 1).apply_keystream(&mut p[4..]);
        let tag = Poly1305::new((&self.poly_key(seq)).into()).compute_unpadded(p);
        p.extend_from_slice(&tag);
    }

    fn length(&self, seq: u32, enc: &[u8]) -> usize {
        let mut l = [enc[0], enc[1], enc[2], enc[3]];
        Self::chacha(&self.header, seq, 0).apply_keystream(&mut l);
        u32::from_be_bytes(l) as usize
    }

    /// Checks the tag over `data` and decrypts the part after the length.
    fn open(&self, seq: u32, data: &[u8], tag: &[u8]) -> Option<Vec<u8>> {
        let want = Poly1305::new((&self.poly_key(seq)).into()).compute_unpadded(data);
        if want.iter().zip(tag).fold(0u8, |d, (a, b)| d | (a ^ b)) != 0 {
            return None;
        }
        let mut body = data[4..].to_vec();
        Self::chacha(&self.main, seq, 1).apply_keystream(&mut body);
        Some(body)
    }
}

/// `ssh-ed25519` key blob.
fn key_blob(key: &VerifyingKey) -> Vec<u8> {
    let mut w = Writer::default();
    w.string(HOST_KEY).string(key.as_bytes());
    w.0
}

/// `SHA256:…`, as `ssh-keygen -l` shows it.
pub fn fingerprint(blob: &[u8]) -> String {
    format!("SHA256:{}", base64_encode(&Sha256::digest(blob)).trim_end_matches('='))
}

/// The line for `~/.ssh/authorized_keys`.
pub fn authorized_line(key: &SigningKey) -> String {
    format!("ssh-ed25519 {} runewatt", base64_encode(&key_blob(&key.verifying_key())))
}

fn disconnected(p: &[u8]) -> Error {
    let mut r = Reader::new(&p[1..]);
    let code = r.u32().unwrap_or(0);
    let why = r.text().unwrap_or_default();
    Error::unavailable(format!("the server closed the connection ({code}): {why}"))
}

pub struct Ssh {
    conn: TcpConn,
    rbuf: Vec<u8>,
    send_seq: u32,
    recv_seq: u32,
    send_keys: Option<Keys>,
    recv_keys: Option<Keys>,
    server_version: String,
    session_id: Vec<u8>,
    host_key: Vec<u8>,
    strict: bool,
    // The one channel.
    remote_channel: u32,
    remote_window: u64,
    remote_max: usize,
    local_window: u32,
    inbox: Vec<u8>,
    closed: bool,
}

impl Ssh {
    /// Connects and checks the host key: it must be `pin` if one is given. Returns the
    /// connection and the host key's fingerprint.
    pub fn connect(host: &str, port: u16, pin: Option<&str>) -> Result<(Ssh, String)> {
        let conn = TcpConn::connect(host, port, CONNECT_TIMEOUT)?;
        let mut s = Ssh {
            conn,
            rbuf: Vec::new(),
            send_seq: 0,
            recv_seq: 0,
            send_keys: None,
            recv_keys: None,
            server_version: String::new(),
            session_id: Vec::new(),
            host_key: Vec::new(),
            strict: false,
            remote_channel: 0,
            remote_window: 0,
            remote_max: 0,
            local_window: WINDOW,
            inbox: Vec::new(),
            closed: false,
        };
        s.conn.write(format!("{CLIENT_VERSION}\r\n").as_bytes())?;
        s.server_version = s.version()?;
        s.kex(None, pin)?;
        let fp = fingerprint(&s.host_key);
        Ok((s, fp))
    }

    /// The server's identification line (lines before it are allowed, RFC 4253 §4.2).
    fn version(&mut self) -> Result<String> {
        for _ in 0..64 {
            let line = loop {
                if let Some(p) = self.rbuf.iter().position(|&b| b == b'\n') {
                    let l: Vec<u8> = self.rbuf.drain(..=p).collect();
                    break String::from_utf8_lossy(&l).trim_end_matches(['\r', '\n']).to_owned();
                }
                if self.rbuf.len() > 1024 {
                    return Err(Error::msg("that isn't an SSH server"));
                }
                let n = self.rbuf.len() + 1;
                self.fill(n)?;
            };
            if line.starts_with("SSH-2.0-") || line.starts_with("SSH-1.99-") {
                return Ok(line);
            }
            if line.starts_with("SSH-") {
                return Err(Error::msg(format!("the server speaks an old SSH ({line})")));
            }
        }
        Err(Error::msg("that isn't an SSH server"))
    }

    fn fill(&mut self, n: usize) -> Result<()> {
        while self.rbuf.len() < n {
            let chunk = self.conn.read(64 << 10, READ_TIMEOUT)?;
            if chunk.is_empty() {
                return Err(Error::unavailable("the server stopped answering"));
            }
            self.rbuf.extend_from_slice(&chunk);
        }
        Ok(())
    }

    fn send(&mut self, payload: &[u8]) -> Result<()> {
        // With chacha20-poly1305 the length isn't counted in the 8-byte alignment.
        let counted = payload.len() + if self.send_keys.is_some() { 1 } else { 5 };
        let mut pad = 8 - counted % 8;
        if pad < 4 {
            pad += 8;
        }
        let len = 1 + payload.len() + pad;
        let mut p = Vec::with_capacity(4 + len + 16);
        p.extend_from_slice(&(len as u32).to_be_bytes());
        p.push(pad as u8);
        p.extend_from_slice(payload);
        p.extend_from_slice(&random::<16>()?[..pad]);
        if let Some(k) = self.send_keys {
            k.seal(self.send_seq, &mut p);
        }
        self.send_seq = self.send_seq.wrapping_add(1);
        self.conn.write(&p)
    }

    /// The next packet's payload, whatever it is.
    fn recv_raw(&mut self) -> Result<Vec<u8>> {
        let garbled = || Error::msg("the server sent a garbled packet");
        self.fill(4)?;
        let body = if let Some(k) = self.recv_keys {
            let len = k.length(self.recv_seq, &self.rbuf[..4]);
            if !(8..=MAX_PACKET).contains(&len) || !len.is_multiple_of(8) {
                return Err(garbled());
            }
            self.fill(4 + len + 16)?;
            let (data, tag) = self.rbuf[..4 + len + 16].split_at(4 + len);
            let body =
                k.open(self.recv_seq, data, tag).ok_or_else(|| Error::msg("a packet failed its integrity check"))?;
            self.rbuf.drain(..4 + len + 16);
            body
        } else {
            let len = u32::from_be_bytes([self.rbuf[0], self.rbuf[1], self.rbuf[2], self.rbuf[3]]) as usize;
            if !(5..=MAX_PACKET).contains(&len) {
                return Err(garbled());
            }
            self.fill(4 + len)?;
            let body = self.rbuf[4..4 + len].to_vec();
            self.rbuf.drain(..4 + len);
            body
        };
        self.recv_seq = self.recv_seq.wrapping_add(1);
        let pad = body[0] as usize;
        if pad < 4 || pad + 2 > body.len() {
            return Err(garbled());
        }
        Ok(body[1..body.len() - pad].to_vec())
    }

    /// A packet during key exchange. Before the first one finishes under strict key exchange
    /// nothing else may come.
    fn recv_kex(&mut self) -> Result<Vec<u8>> {
        loop {
            let p = self.recv_raw()?;
            match p[0] {
                DISCONNECT => return Err(disconnected(&p)),
                IGNORE | DEBUG | UNIMPLEMENTED if !(self.strict && self.session_id.is_empty()) => continue,
                _ => return Ok(p),
            }
        }
    }

    /// The next packet that isn't the transport's own business.
    fn recv(&mut self) -> Result<Vec<u8>> {
        loop {
            let p = self.recv_raw()?;
            match p[0] {
                DISCONNECT => return Err(disconnected(&p)),
                IGNORE | DEBUG | UNIMPLEMENTED | EXT_INFO => {}
                KEXINIT => {
                    self.kex(Some(p), None)?;
                    info!("the server changed the connection's keys");
                }
                GLOBAL_REQUEST => {
                    let mut r = Reader::new(&p[1..]);
                    r.string()?;
                    if r.bool()? {
                        self.send(&[REQUEST_FAILURE])?;
                    }
                }
                _ => return Ok(p),
            }
        }
    }

    /// One key exchange: the first (`theirs` is None), or a re-key the server began.
    fn kex(&mut self, theirs: Option<Vec<u8>>, pin: Option<&str>) -> Result<()> {
        let first = self.session_id.is_empty();
        let mut ours = Writer::new(KEXINIT);
        ours.0.extend_from_slice(&random::<16>()?);
        ours.string(if first { format!("{KEX},{KEX_OLD},{STRICT_C}") } else { format!("{KEX},{KEX_OLD}") })
            .string(HOST_KEY)
            .string(CIPHER)
            .string(CIPHER)
            .string("hmac-sha2-256")
            .string("hmac-sha2-256")
            .string("none")
            .string("none")
            .string("")
            .string("")
            .bool(false)
            .u32(0);
        let ours = ours.0;
        self.send(&ours)?;
        let theirs = match theirs {
            Some(p) => p,
            None => self.recv_kex()?,
        };
        if theirs[0] != KEXINIT {
            return Err(Error::msg("the server didn't begin the key exchange"));
        }
        let mut r = Reader::new(&theirs[1..]);
        r.take(16)?;
        let kex = r.names()?;
        let host_keys = r.names()?;
        let (enc_cs, enc_sc) = (r.names()?, r.names()?);
        let _macs = (r.names()?, r.names()?);
        let (comp_cs, comp_sc) = (r.names()?, r.names()?);
        let _langs = (r.names()?, r.names()?);
        let guessed = r.bool()?;
        if first {
            self.strict = kex.iter().any(|k| k == STRICT_S);
            if self.strict && self.recv_seq != 1 {
                return Err(Error::msg("the server broke strict key exchange"));
            }
        }
        let Some(chosen) = [KEX, KEX_OLD].into_iter().find(|k| kex.iter().any(|s| s == k)) else {
            return Err(Error::invalid(format!(
                "the server offers no key exchange this plugin speaks (it needs {KEX}; the server has {})",
                kex.join(", ")
            )));
        };
        if !host_keys.iter().any(|k| k == HOST_KEY) {
            return Err(Error::invalid(format!(
                "the server has no ed25519 host key (it has {}); OpenSSH makes one by default since 6.5",
                host_keys.join(", ")
            )));
        }
        if !(enc_cs.iter().any(|c| c == CIPHER) && enc_sc.iter().any(|c| c == CIPHER)) {
            return Err(Error::invalid(format!(
                "the server doesn't offer {CIPHER} (OpenSSH 6.5 or later and Dropbear 2020.79 or later do)"
            )));
        }
        if !(comp_cs.iter().any(|c| c == "none") && comp_sc.iter().any(|c| c == "none")) {
            return Err(Error::invalid("the server insists on compression"));
        }
        // A guessed first packet is thrown away unless the guess was right (RFC 4253 §7).
        let mut skip = guessed && !(kex.first().map(String::as_str) == Some(chosen) && host_keys[0] == HOST_KEY);

        let secret = x25519_dalek::StaticSecret::from(random::<32>()?);
        let q_c = x25519_dalek::PublicKey::from(&secret);
        let mut init = Writer::new(KEX_ECDH_INIT);
        init.string(q_c.as_bytes());
        self.send(&init.0)?;
        let reply = loop {
            let p = self.recv_kex()?;
            if std::mem::take(&mut skip) {
                continue;
            }
            break p;
        };
        if reply[0] != KEX_ECDH_REPLY {
            return Err(Error::msg(format!("the server answered the key exchange with message {}", reply[0])));
        }
        let mut r = Reader::new(&reply[1..]);
        let (k_s, q_s, sig) = (r.string()?, r.string()?, r.string()?);
        let q_s: [u8; 32] = q_s.try_into().map_err(|_| Error::msg("the server's key share is the wrong size"))?;
        let shared = secret.diffie_hellman(&x25519_dalek::PublicKey::from(q_s));
        if !shared.was_contributory() {
            return Err(Error::msg("the server's key share is weak"));
        }
        let mut k = Writer::default();
        k.mpint(shared.as_bytes());
        let mut h = Writer::default();
        h.string(CLIENT_VERSION)
            .string(&self.server_version)
            .string(&ours)
            .string(&theirs)
            .string(k_s)
            .string(q_c.as_bytes())
            .string(q_s);
        h.0.extend_from_slice(&k.0);
        let h = Sha256::digest(&h.0).to_vec();

        let mut kr = Reader::new(k_s);
        let (alg, pk) = (kr.string()?, kr.string()?);
        let mut sr = Reader::new(sig);
        let (sig_alg, sig) = (sr.string()?, sr.string()?);
        if alg != HOST_KEY.as_bytes() || sig_alg != HOST_KEY.as_bytes() {
            return Err(Error::msg("the server signed with a host key it didn't offer"));
        }
        let pk: [u8; 32] = pk.try_into().map_err(|_| Error::msg("the server's host key is the wrong size"))?;
        let sig: [u8; 64] = sig.try_into().map_err(|_| Error::msg("the server's signature is the wrong size"))?;
        let key = VerifyingKey::from_bytes(&pk).map_err(|_| Error::msg("the server's host key isn't valid"))?;
        key.verify(&h, &Signature::from_bytes(&sig))
            .map_err(|_| denied("the server's signature doesn't match its host key: something may be in the way"))?;
        if first {
            let fp = fingerprint(k_s);
            if let Some(pin) = pin
                && pin.trim().trim_start_matches("SHA256:") != fp.trim_start_matches("SHA256:")
            {
                return Err(denied(format!(
                    "the server's host key is {fp}, not {pin}. If the server was reinstalled or its keys were changed, enter {fp} under Host key"
                )));
            }
            self.host_key = k_s.to_vec();
            self.session_id = h.clone();
        } else if k_s != self.host_key.as_slice() {
            return Err(denied("the server changed its host key while connected"));
        }

        let derive = |letter: u8| {
            let main: [u8; 32] = Sha256::new()
                .chain_update(&k.0)
                .chain_update(&h)
                .chain_update([letter])
                .chain_update(&self.session_id)
                .finalize()
                .into();
            let header: [u8; 32] =
                Sha256::new().chain_update(&k.0).chain_update(&h).chain_update(main).finalize().into();
            Keys { main, header }
        };
        let (send_keys, recv_keys) = (derive(b'C'), derive(b'D'));
        self.send(&[NEWKEYS])?;
        self.send_keys = Some(send_keys);
        if self.strict {
            self.send_seq = 0;
        }
        let p = self.recv_kex()?;
        if p != [NEWKEYS] {
            return Err(Error::msg(format!("the server sent message {} instead of finishing the key exchange", p[0])));
        }
        self.recv_keys = Some(recv_keys);
        if self.strict {
            self.recv_seq = 0;
        }
        Ok(())
    }

    /// Signs in as `user` with `key`, or with `password` if the key isn't accepted. The error
    /// names the key's `authorized_keys` line.
    pub fn sign_in(&mut self, user: &str, key: &SigningKey, password: Option<&str>) -> Result<()> {
        let mut w = Writer::new(SERVICE_REQUEST);
        w.string("ssh-userauth");
        self.send(&w.0)?;
        let p = self.recv()?;
        if p[0] != SERVICE_ACCEPT {
            return Err(Error::msg("the server won't let anyone sign in"));
        }
        let blob = key_blob(&key.verifying_key());
        let mut signed = Writer::default();
        signed
            .string(&self.session_id)
            .byte(USERAUTH_REQUEST)
            .string(user)
            .string("ssh-connection")
            .string("publickey")
            .bool(true)
            .string(HOST_KEY)
            .string(&blob);
        let sig = key.sign(&signed.0);
        let mut sig_blob = Writer::default();
        sig_blob.string(HOST_KEY).string(sig.to_bytes());
        let mut w = Writer::new(USERAUTH_REQUEST);
        w.string(user)
            .string("ssh-connection")
            .string("publickey")
            .bool(true)
            .string(HOST_KEY)
            .string(&blob)
            .string(&sig_blob.0);
        self.send(&w.0)?;
        let methods = match self.auth_answer()? {
            None => return Ok(()),
            Some(m) => m,
        };
        if let Some(pw) = password
            && methods.iter().any(|m| m == "password")
        {
            let mut w = Writer::new(USERAUTH_REQUEST);
            w.string(user).string("ssh-connection").string("password").bool(false).string(pw);
            self.send(&w.0)?;
            if self.auth_answer()?.is_none() {
                return Ok(());
            }
            return Err(Error::needs_setup(format!("the server refused the password for {user}")));
        }
        Err(Error::needs_setup(format!(
            "the server refused the sign-in for {user}. Add this line to ~{user}/.ssh/authorized_keys on the server: {}{}",
            authorized_line(key),
            if methods.iter().any(|m| m == "password") { " (or give the password)" } else { "" }
        )))
    }

    /// None on success, or the methods the server would take instead.
    fn auth_answer(&mut self) -> Result<Option<Vec<String>>> {
        loop {
            let p = self.recv()?;
            match p[0] {
                USERAUTH_SUCCESS => return Ok(None),
                USERAUTH_FAILURE => return Ok(Some(Reader::new(&p[1..]).names()?)),
                USERAUTH_BANNER => {}
                USERAUTH_PASSWD_CHANGEREQ => return Err(denied("the server wants the password changed first")),
                n => return Err(Error::msg(format!("the server answered the sign-in with message {n}"))),
            }
        }
    }

    /// Opens a session channel and starts the SFTP subsystem in it.
    pub fn start_sftp(&mut self) -> Result<()> {
        let mut w = Writer::new(CHANNEL_OPEN);
        w.string("session").u32(0).u32(WINDOW).u32(OUR_MAX_DATA);
        self.send(&w.0)?;
        let p = self.recv()?;
        let mut r = Reader::new(&p[1..]);
        match p[0] {
            CHANNEL_OPEN_CONFIRMATION => {
                r.u32()?;
                self.remote_channel = r.u32()?;
                self.remote_window = u64::from(r.u32()?);
                self.remote_max = (r.u32()? as usize).clamp(1024, MAX_DATA_OUT);
            }
            CHANNEL_OPEN_FAILURE => {
                r.u32()?;
                let code = r.u32()?;
                return Err(Error::msg(format!("the server wouldn't open a session ({code}): {}", r.text()?)));
            }
            n => return Err(Error::msg(format!("the server answered with message {n} instead of a channel"))),
        }
        let mut w = Writer::new(CHANNEL_REQUEST);
        w.u32(self.remote_channel).string("subsystem").bool(true).string("sftp");
        self.send(&w.0)?;
        loop {
            let p = self.recv()?;
            match p[0] {
                CHANNEL_SUCCESS => return Ok(()),
                CHANNEL_FAILURE => return Err(Error::invalid("the server has no SFTP subsystem")),
                _ => self.channel(&p)?,
            }
        }
    }

    /// A message for the channel that arrives on its own.
    fn channel(&mut self, p: &[u8]) -> Result<()> {
        let mut r = Reader::new(&p[1..]);
        match p[0] {
            CHANNEL_WINDOW_ADJUST => {
                r.u32()?;
                self.remote_window = (self.remote_window + u64::from(r.u32()?)).min(u64::from(u32::MAX));
            }
            CHANNEL_DATA | CHANNEL_EXTENDED_DATA => {
                r.u32()?;
                if p[0] == CHANNEL_EXTENDED_DATA {
                    r.u32()?;
                }
                let data = r.string()?;
                if data.len() > self.local_window as usize {
                    return Err(Error::msg("the server sent more than the window"));
                }
                self.local_window -= data.len() as u32;
                if p[0] == CHANNEL_DATA {
                    self.inbox.extend_from_slice(data);
                } else {
                    warn!("the server said: {}", String::from_utf8_lossy(data).trim());
                }
                if self.local_window < WINDOW / 2 {
                    let mut w = Writer::new(CHANNEL_WINDOW_ADJUST);
                    w.u32(self.remote_channel).u32(WINDOW - self.local_window);
                    self.send(&w.0)?;
                    self.local_window = WINDOW;
                }
            }
            CHANNEL_EOF | CHANNEL_CLOSE => self.closed = true,
            CHANNEL_REQUEST => {
                r.u32()?;
                r.string()?;
                if r.bool()? {
                    let mut w = Writer::new(CHANNEL_FAILURE);
                    w.u32(self.remote_channel);
                    self.send(&w.0)?;
                }
            }
            n => return Err(Error::msg(format!("the server sent message {n} unasked"))),
        }
        Ok(())
    }

    /// Sends `data` on the channel, as the server's window allows.
    pub fn write(&mut self, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            while self.remote_window == 0 {
                if self.closed {
                    return Err(Error::unavailable("the server closed the SFTP session"));
                }
                let p = self.recv()?;
                self.channel(&p)?;
            }
            let n = data.len().min(self.remote_window as usize).min(self.remote_max);
            let mut w = Writer::new(CHANNEL_DATA);
            w.u32(self.remote_channel).string(&data[..n]);
            self.send(&w.0)?;
            self.remote_window -= n as u64;
            data = &data[n..];
        }
        Ok(())
    }

    /// The next `n` bytes from the channel.
    pub fn read(&mut self, n: usize) -> Result<Vec<u8>> {
        while self.inbox.len() < n {
            if self.closed {
                return Err(Error::unavailable("the server closed the SFTP session"));
            }
            let p = self.recv()?;
            self.channel(&p)?;
        }
        Ok(self.inbox.drain(..n).collect())
    }
}
