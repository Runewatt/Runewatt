//! Simulated IR blasters: a Global Caché iTach (TCP 4998, carriage-return lines) and a
//! Broadlink RM (UDP 80, AES-128-CBC packets). Register them with
//! `FakeNet::tcp(ip, ITACH_PORT, itach.factory())` and `FakeNet::udp(ip, BROADLINK_PORT, rm.device())`.

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use runewatt_lan::FakeTcpSession;
use std::sync::{Arc, Mutex};

pub const ITACH_PORT: u16 = 4998;
pub const BROADLINK_PORT: u16 = 80;

// ----- iTach -----

#[derive(Debug, Clone, Default)]
pub struct ItachState {
    /// Every `sendir` line it got.
    pub sent: Vec<String>,
    /// Answers `busyIR` to the next sendir.
    pub busy: bool,
}

#[derive(Clone, Default)]
pub struct Itach(pub Arc<Mutex<ItachState>>);

impl Itach {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn state(&self) -> ItachState {
        self.0.lock().unwrap().clone()
    }
    pub fn set_busy(&self, busy: bool) {
        self.0.lock().unwrap().busy = busy;
    }
    /// Factory for `FakeNet::tcp`.
    pub fn factory(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let me = self.clone();
        move || Box::new(ItachSession { me: me.clone(), buf: vec![] })
    }
}

struct ItachSession {
    me: Itach,
    buf: Vec<u8>,
}

impl FakeTcpSession for ItachSession {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = String::new();
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\r') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line[..line.len() - 1]).to_string();
            let mut s = self.me.0.lock().unwrap();
            match line.split(',').next().unwrap_or_default() {
                "getdevices" => out.push_str("device,0,0 ETHERNET\rdevice,1,3 IR\rendlistdevices\r"),
                "getversion" => out.push_str("710-1005-05\r"),
                "sendir" => {
                    if s.busy {
                        s.busy = false;
                        out.push_str("busyIR\r");
                        continue;
                    }
                    let parts: Vec<&str> = line.split(',').collect();
                    if parts.len() < 8 {
                        out.push_str("ERR_1:1,008\r");
                        continue;
                    }
                    out.push_str(&format!("completeir,{},{}\r", parts[1], parts[2]));
                    s.sent.push(line.clone());
                }
                _ => out.push_str("unknowncommand,1\r"),
            }
        }
        Some(out.into_bytes())
    }
}

// ----- Broadlink -----

const KEY: [u8; 16] = [0x09, 0x76, 0x28, 0x34, 0x3f, 0xe9, 0x9e, 0x23, 0x76, 0x5c, 0x15, 0x13, 0xac, 0xcf, 0x8b, 0x02];
const IV: [u8; 16] = [0x56, 0x2e, 0x17, 0x99, 0x6d, 0x09, 0x3d, 0x28, 0xdd, 0xb3, 0xba, 0x69, 0x5a, 0x2e, 0x6f, 0x58];
const MAGIC: [u8; 8] = [0x5a, 0xa5, 0xaa, 0x55, 0x5a, 0xa5, 0xaa, 0x55];
/// The session key the fake hands out.
const SESSION_KEY: [u8; 16] = *b"fake-session-key";
const SESSION_ID: u32 = 0x0102_0304;

#[derive(Debug, Clone)]
pub struct BroadlinkState {
    pub devtype: u16,
    /// aa:bb:cc:dd:ee:ff
    pub mac: [u8; 6],
    pub name: String,
    pub locked: bool,
    pub authed: bool,
    /// Packets (`0x26 ...`) it was asked to send.
    pub sent: Vec<Vec<u8>>,
    pub learning: bool,
    /// What the next "check for a learned code" returns while learning.
    pub to_learn: Option<Vec<u8>>,
}

#[derive(Clone)]
pub struct Broadlink(pub Arc<Mutex<BroadlinkState>>);

fn checksum(data: &[u8]) -> u16 {
    (data.iter().fold(0xbeaf_u32, |a, &b| a + u32::from(b)) & 0xffff) as u16
}

fn crypt(key: &[u8; 16], data: &[u8], encrypt: bool) -> Vec<u8> {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut prev = IV;
    let mut out = vec![];
    for chunk in data.chunks(16) {
        let mut block = [0u8; 16];
        block[..chunk.len()].copy_from_slice(chunk);
        if encrypt {
            for (b, p) in block.iter_mut().zip(prev) {
                *b ^= p;
            }
            let mut g = GenericArray::from(block);
            cipher.encrypt_block(&mut g);
            prev = g.into();
            out.extend_from_slice(&prev);
        } else {
            let mut g = GenericArray::from(block);
            cipher.decrypt_block(&mut g);
            for (b, p) in g.iter_mut().zip(prev) {
                *b ^= p;
            }
            out.extend_from_slice(&g);
            prev = block;
        }
    }
    out
}

impl Broadlink {
    /// An RM4 mini (device type 0x6539).
    pub fn rm4(mac: [u8; 6], name: &str) -> Self {
        Self::new(0x6539, mac, name)
    }
    /// An RM mini 3 (0x27c2), which frames commands without a length.
    pub fn rm_mini(mac: [u8; 6], name: &str) -> Self {
        Self::new(0x27c2, mac, name)
    }
    pub fn new(devtype: u16, mac: [u8; 6], name: &str) -> Self {
        Broadlink(Arc::new(Mutex::new(BroadlinkState {
            devtype,
            mac,
            name: name.into(),
            locked: false,
            authed: false,
            sent: vec![],
            learning: false,
            to_learn: None,
        })))
    }
    pub fn state(&self) -> BroadlinkState {
        self.0.lock().unwrap().clone()
    }
    /// The code the "real remote" sends while it is learning.
    pub fn press_remote(&self, packet: &[u8]) {
        self.0.lock().unwrap().to_learn = Some(packet.to_vec());
    }

    /// The responder for `FakeNet::udp`.
    pub fn device(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        move |d: &[u8]| me.answer(d).into_iter().collect()
    }

    fn reply(s: &BroadlinkState, command: u8, error: i16, key: &[u8; 16], payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; 0x38];
        p[..8].copy_from_slice(&MAGIC);
        p[0x22..0x24].copy_from_slice(&error.to_le_bytes());
        p[0x24..0x26].copy_from_slice(&s.devtype.to_le_bytes());
        p[0x26] = command + 0x0a;
        let mut mac = s.mac;
        mac.reverse();
        p[0x2a..0x30].copy_from_slice(&mac);
        if !payload.is_empty() {
            p.extend(crypt(key, payload, true));
        }
        let sum = checksum(&p);
        p[0x20..0x22].copy_from_slice(&sum.to_le_bytes());
        p
    }

    fn answer(&self, d: &[u8]) -> Option<Vec<u8>> {
        let mut s = self.0.lock().unwrap();
        // Hello: no magic, 0x26 = 6.
        if d.len() == 0x30 && d[0x26] == 6 {
            let mut r = vec![0u8; 0x80];
            r[..8].copy_from_slice(&MAGIC);
            r[0x26] = 7;
            r[0x34..0x36].copy_from_slice(&s.devtype.to_le_bytes());
            let mut mac = s.mac;
            mac.reverse();
            r[0x3a..0x40].copy_from_slice(&mac);
            let n = s.name.len().min(60);
            r[0x40..0x40 + n].copy_from_slice(&s.name.as_bytes()[..n]);
            r[0x7f] = u8::from(s.locked);
            return Some(r);
        }
        if d.len() < 0x38 || d[..8] != MAGIC {
            return None;
        }
        let command = d[0x26];
        match command {
            0x65 => {
                let p = crypt(&KEY, &d[0x38..], false);
                if s.locked || p.get(0x30..0x36) != Some(b"Test 1".as_slice()) {
                    return Some(Self::reply(&s, command, -1, &KEY, &[]));
                }
                s.authed = true;
                let mut payload = vec![0u8; 0x20];
                payload[..4].copy_from_slice(&SESSION_ID.to_le_bytes());
                payload[4..20].copy_from_slice(&SESSION_KEY);
                Some(Self::reply(&s, command, 0, &KEY, &payload))
            }
            0x6a => {
                let id = u32::from_le_bytes([d[0x30], d[0x31], d[0x32], d[0x33]]);
                if !s.authed || id != SESSION_ID {
                    return Some(Self::reply(&s, command, -1, &SESSION_KEY, &[]));
                }
                let p = crypt(&SESSION_KEY, &d[0x38..], false);
                let rm4 = s.devtype >= 0x5000;
                let (sub, data) = if rm4 {
                    let n = usize::from(u16::from_le_bytes([p[0], p[1]]));
                    (u32::from_le_bytes([p[2], p[3], p[4], p[5]]), p[6..(n + 2).min(p.len())].to_vec())
                } else {
                    (u32::from_le_bytes([p[0], p[1], p[2], p[3]]), p[4..].to_vec())
                };
                let mut out_data = vec![];
                match sub {
                    0x02 => {
                        // Drop the padding after the packet's own length.
                        let len = usize::from(u16::from_le_bytes([data[2], data[3]])) + 4;
                        s.sent.push(data[..len.min(data.len())].to_vec());
                    }
                    0x03 => s.learning = true,
                    0x04 => match (s.learning, s.to_learn.take()) {
                        (true, Some(code)) => {
                            s.learning = false;
                            out_data = code;
                        }
                        (_, code) => {
                            s.to_learn = code;
                            return Some(Self::reply(&s, command, -7, &SESSION_KEY, &[]));
                        }
                    },
                    _ => return Some(Self::reply(&s, command, -3, &SESSION_KEY, &[])),
                }
                let mut payload = vec![];
                if rm4 {
                    payload.extend(((out_data.len() + 4) as u16).to_le_bytes());
                }
                payload.extend(sub.to_le_bytes());
                payload.extend(out_data);
                Some(Self::reply(&s, command, 0, &SESSION_KEY, &payload))
            }
            _ => None,
        }
    }
}
