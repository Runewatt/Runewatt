//! A simulated KNXnet/IP gateway on UDP port 3671 (tunneling, NAT mode) with the bus behind
//! it: group values answer reads, and `link`ed actuators report a write on a state address,
//! as real ones do. It answers searches (`SEARCH_REQUEST` and the extended one) with its
//! name, individual address and whether it tunnels. Register with `FakeNet::udp(ip, knx::PORT, gateway.device())`; put a
//! telegram from another bus device in front of the plugin with
//! `FakeUdp::stray(ip, knx::PORT, &gateway.bus_write(..))`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 3671;

/// A group value: 6 bits or less (booleans) travel in the APCI byte, the rest after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Val {
    Small(u8),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub values: BTreeMap<u16, Val>,
    /// A write to the first address sets the second and reports it on the bus.
    pub links: Vec<(u16, u16)>,
    pub channel: Option<u8>,
    pub connects: u32,
    /// Refuses tunnels: "no more connections".
    pub full: bool,
    pub offline: bool,
    /// Every group write it passed to the bus: (address, value).
    pub writes: Vec<(u16, Val)>,
    /// Sequence numbers of its own tunneling requests the plugin acknowledged.
    pub acked: Vec<u8>,
    /// Its address in its answers; 192.168.1.30 unless set.
    pub ip: Option<[u8; 4]>,
    pub name: String,
    /// A router or other device that doesn't offer tunneling.
    pub no_tunneling: bool,
    /// Searches it answered.
    pub searches: u32,
    gw_seq: u8,
}

#[derive(Clone, Default)]
pub struct Gateway(pub Arc<Mutex<State>>);

/// `1/2/3` -> the 16-bit group address.
pub fn ga(s: &str) -> u16 {
    let p: Vec<u16> = s.split('/').map(|x| x.parse().unwrap()).collect();
    (p[0] << 11) | (p[1] << 8) | p[2]
}

/// DPT 9 (2-byte float) encoding.
pub fn dpt9(v: f64) -> Val {
    let mut m = (v * 100.0).round() as i32;
    let mut e = 0;
    while !(-2048..=2047).contains(&m) {
        m /= 2;
        e += 1;
    }
    let raw = (if m < 0 { 0x8000 } else { 0 }) | (e << 11) | (m as u16 & 0x07ff);
    Val::Bytes(raw.to_be_bytes().to_vec())
}

fn frame(service: u16, body: &[u8]) -> Vec<u8> {
    let mut f = vec![6, 0x10];
    f.extend_from_slice(&service.to_be_bytes());
    f.extend_from_slice(&((6 + body.len()) as u16).to_be_bytes());
    f.extend_from_slice(body);
    f
}

impl Gateway {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set(&self, addr: &str, v: Val) -> &Self {
        self.0.lock().unwrap().values.insert(ga(addr), v);
        self
    }
    pub fn link(&self, from: &str, to: &str) -> &Self {
        self.0.lock().unwrap().links.push((ga(from), ga(to)));
        self
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn with(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    pub fn value(&self, addr: &str) -> Option<Val> {
        self.state().values.get(&ga(addr)).cloned()
    }
    /// The last value written to `addr`.
    pub fn written(&self, addr: &str) -> Option<Val> {
        self.state().writes.iter().rev().find(|(a, _)| *a == ga(addr)).map(|(_, v)| v.clone())
    }

    /// Another bus device writes `v` to `addr`: the gateway's tunneling request for it.
    pub fn bus_write(&self, addr: &str, v: Val) -> Vec<u8> {
        let mut s = self.0.lock().unwrap();
        s.values.insert(ga(addr), v.clone());
        Self::indication(&mut s, ga(addr), 0x80, &v)
    }

    fn indication(s: &mut State, dst: u16, apci: u8, v: &Val) -> Vec<u8> {
        let ch = s.channel.expect("a tunnel is open");
        s.gw_seq = s.gw_seq.wrapping_add(1);
        let mut body = vec![4, ch, s.gw_seq, 0];
        body.extend_from_slice(&cemi(0x29, dst, apci, v));
        frame(0x0420, &body)
    }

    /// The responder for `FakeNet::udp`.
    pub fn device(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        move |d: &[u8]| me.answer(d)
    }

    fn answer(&self, d: &[u8]) -> Vec<Vec<u8>> {
        let mut s = self.0.lock().unwrap();
        if s.offline || d.len() < 6 || d[0] != 6 || d[1] != 0x10 {
            return vec![];
        }
        let service = u16::from_be_bytes([d[2], d[3]]);
        let body = &d[6..];
        let ip = s.ip.unwrap_or([192, 168, 1, 30]);
        let hpai = [8u8, 1, ip[0], ip[1], ip[2], ip[3], 0x0e, 0x57];
        match service {
            0x0201 | 0x020b => {
                s.searches += 1;
                let mut b = hpai.to_vec();
                b.extend_from_slice(&[54, 1, 2, 0, 0x11, 0xfa, 0, 0]);
                b.extend_from_slice(&[0; 16]);
                let mut name = [0u8; 30];
                for (n, c) in name.iter_mut().zip(s.name.bytes()) {
                    *n = c;
                }
                b.extend_from_slice(&name);
                if s.no_tunneling {
                    b.extend_from_slice(&[6, 2, 2, 1, 5, 1]);
                } else {
                    b.extend_from_slice(&[8, 2, 2, 1, 4, 1, 5, 1]);
                }
                vec![frame(service + 1, &b)]
            }
            0x0205 => {
                if s.full {
                    return vec![frame(0x0206, &[0, 0x24])];
                }
                s.connects += 1;
                let ch = s.connects as u8;
                s.channel = Some(ch);
                s.gw_seq = 0;
                let mut b = vec![ch, 0];
                b.extend_from_slice(&hpai);
                b.extend_from_slice(&[4, 4, 0x11, 0xff]);
                vec![frame(0x0206, &b)]
            }
            0x0207 => {
                let ok = Some(body[0]) == s.channel;
                vec![frame(0x0208, &[body[0], if ok { 0 } else { 0x21 }])]
            }
            0x0209 => {
                if Some(body[0]) == s.channel {
                    s.channel = None;
                }
                vec![frame(0x020a, &[body[0], 0])]
            }
            0x0421 => {
                if Some(body[1]) == s.channel {
                    s.acked.push(body[2]);
                }
                vec![]
            }
            0x0420 => {
                let (ch, seq) = (body[1], body[2]);
                if Some(ch) != s.channel {
                    return vec![];
                }
                let mut out = vec![frame(0x0421, &[4, ch, seq, 0])];
                let c = &body[4..];
                let dst = u16::from_be_bytes([c[6], c[7]]);
                let len = c[8] as usize;
                let apci = c[10] & 0xc0;
                let v = if len == 1 { Val::Small(c[10] & 0x3f) } else { Val::Bytes(c[11..].to_vec()) };
                // The confirmation of its own telegram.
                s.gw_seq = s.gw_seq.wrapping_add(1);
                let mut con = vec![4, ch, s.gw_seq, 0];
                con.extend_from_slice(&cemi(0x2e, dst, apci, &v));
                out.push(frame(0x0420, &con));
                match apci {
                    0x00 => {
                        if let Some(v) = s.values.get(&dst).cloned() {
                            out.push(Self::indication(&mut s, dst, 0x40, &v));
                        }
                    }
                    0x80 => {
                        s.values.insert(dst, v.clone());
                        s.writes.push((dst, v.clone()));
                        let targets: Vec<u16> = s.links.iter().filter(|(f, _)| *f == dst).map(|(_, t)| *t).collect();
                        for t in targets {
                            s.values.insert(t, v.clone());
                            out.push(Self::indication(&mut s, t, 0x40, &v));
                        }
                    }
                    _ => {}
                }
                out
            }
            _ => vec![],
        }
    }
}

/// A cEMI L_Data frame from individual address 1.1.10 to group address `dst`.
fn cemi(code: u8, dst: u16, apci: u8, v: &Val) -> Vec<u8> {
    let mut c = vec![code, 0, 0xbc, 0xe0, 0x11, 0x0a];
    c.extend_from_slice(&dst.to_be_bytes());
    match v {
        Val::Small(x) => c.extend_from_slice(&[1, 0, apci | (x & 0x3f)]),
        Val::Bytes(b) => {
            c.extend_from_slice(&[(1 + b.len()) as u8, 0, apci]);
            c.extend_from_slice(b);
        }
    }
    c
}
