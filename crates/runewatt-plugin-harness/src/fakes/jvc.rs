//! Simulated JVC D-ILA projector speaking the TCP 20554 protocol.

use runewatt_lan::FakeTcpSession;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct State {
    /// "0" standby, "1" on, "2" cooling, "3" warming, "4" error
    pub power: String,
    pub input: String,
    pub picture: String,
    pub light_hours: u32,
    pub signal: bool,
    pub model: String,
    pub mac: String,
    pub password: Option<String>,
    /// Newer firmware: only the salted SHA-256 form is accepted.
    pub hash_only: bool,
    /// How many PW references a warming/cooling transition lasts.
    pub transition_polls: u32,
    transition_left: u32,
    pub connections: u32,
    pub ops: Vec<String>,
}

#[derive(Clone)]
pub struct Projector(pub Arc<Mutex<State>>);

impl Default for Projector {
    fn default() -> Self {
        Self::new()
    }
}

impl Projector {
    pub fn new() -> Self {
        Projector(Arc::new(Mutex::new(State {
            power: "0".into(),
            input: "6".into(),
            picture: "00".into(),
            light_hours: 1234,
            signal: true,
            model: "ILAFPJ -- B8A2".into(),
            mac: "E0DADC0A1B2C".into(),
            password: None,
            hash_only: false,
            transition_polls: 2,
            transition_left: 0,
            connections: 0,
            ops: vec![],
        })))
    }
    pub fn with_password(self, pw: &str, hash_only: bool) -> Self {
        {
            let mut s = self.0.lock().unwrap();
            s.password = Some(pw.into());
            s.hash_only = hash_only;
        }
        self
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    /// Factory for `FakeNet::tcp`.
    pub fn factory(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let p = self.clone();
        move || {
            p.0.lock().unwrap().connections += 1;
            Box::new(Session { p: p.clone(), authed: false, nak: 0, buf: vec![] })
        }
    }
}

struct Session {
    p: Projector,
    authed: bool,
    nak: u32,
    buf: Vec<u8>,
}

impl FakeTcpSession for Session {
    fn greeting(&mut self) -> Vec<u8> {
        b"PJ_OK".to_vec()
    }

    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if !self.authed {
            let s = self.p.0.lock().unwrap();
            let ok = match &s.password {
                None => data == b"PJREQ",
                Some(pw) => {
                    let hashed = format!("PJREQ_{}", hex(&Sha256::digest(format!("{pw}JVCKWPJ").as_bytes())));
                    let mut padded = b"PJREQ_".to_vec();
                    let mut p = pw.as_bytes().to_vec();
                    p.resize(p.len().max(16), 0);
                    padded.extend(p);
                    data == hashed.as_bytes() || (!s.hash_only && data == padded.as_slice())
                }
            };
            drop(s);
            if ok {
                self.authed = true;
                return Some(b"PJACK".to_vec());
            }
            self.nak += 1;
            return if self.nak > 2 { None } else { Some(b"PJNAK".to_vec()) };
        }
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let frame: Vec<u8> = self.buf.drain(..=pos).collect();
            out.extend(self.command(&frame));
        }
        Some(out)
    }
}

impl Session {
    fn command(&mut self, f: &[u8]) -> Vec<u8> {
        if f.len() < 6 || f[1..3] != [0x89, 0x01] {
            return vec![];
        }
        let body = String::from_utf8_lossy(&f[3..f.len() - 1]).to_string();
        let code = &body[..2.min(body.len())];
        let ack = [&[0x06u8, 0x89, 0x01], code.as_bytes(), b"\n"].concat();
        let mut s = self.p.0.lock().unwrap();
        match f[0] {
            b'!' => {
                s.ops.push(body.clone());
                let on = s.power == "1";
                match body.as_str() {
                    "PW1" if s.power == "0" => {
                        s.power = "3".into();
                        s.transition_left = s.transition_polls;
                    }
                    "PW0" if s.power == "1" => {
                        s.power = "2".into();
                        s.transition_left = s.transition_polls;
                    }
                    b if b.starts_with("IP") && on => s.input = b[2..].to_string(),
                    b if b.starts_with("PMPM") && on => s.picture = b[4..].to_string(),
                    b if b.starts_with("RC") && on => {}
                    // Real projectors simply don't answer most commands in standby.
                    b if !on && !b.starts_with("PW") => return vec![],
                    _ => {}
                }
                ack
            }
            b'?' => {
                let on = s.power == "1";
                let val = match body.as_str() {
                    "PW" => {
                        if s.transition_left > 0 {
                            s.transition_left -= 1;
                            if s.transition_left == 0 {
                                s.power = if s.power == "3" { "1".into() } else { "0".into() };
                            }
                        }
                        s.power.clone()
                    }
                    "MD" => s.model.clone(),
                    "LSMA" => s.mac.clone(),
                    "IFLT" => format!("{:04X}", s.light_hours),
                    "IP" if on => s.input.clone(),
                    "PMPM" if on => s.picture.clone(),
                    "SC" if on => (if s.signal { "1" } else { "0" }).into(),
                    _ => return vec![],
                };
                [ack, [&[b'@', 0x89, 0x01], code.as_bytes(), val.as_bytes(), b"\n"].concat()].concat()
            }
            _ => vec![],
        }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
