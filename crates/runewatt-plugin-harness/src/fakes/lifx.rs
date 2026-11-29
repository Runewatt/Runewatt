//! Simulated LIFX bulbs: the binary LAN protocol on UDP port 56700 (`GetService`,
//! `GetVersion`, `GetLabel`, `LightGet`, `LightSetColor`, `SetLightPower`).
//! Register each with `FakeNet::udp(ip, lifx::PORT, bulb.device())`.

use std::sync::{Arc, Mutex};

pub const PORT: u16 = 56700;

pub const GET_SERVICE: u16 = 2;
pub const STATE_SERVICE: u16 = 3;
pub const GET_LABEL: u16 = 23;
pub const STATE_LABEL: u16 = 25;
pub const GET_VERSION: u16 = 32;
pub const STATE_VERSION: u16 = 33;
pub const ACK: u16 = 45;
pub const LIGHT_GET: u16 = 101;
pub const LIGHT_SET_COLOR: u16 = 102;
pub const LIGHT_STATE: u16 = 107;
pub const SET_LIGHT_POWER: u16 = 117;

/// Hue, saturation, brightness (0-65535 each) and kelvin, as the protocol has them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hsbk {
    pub hue: u16,
    pub saturation: u16,
    pub brightness: u16,
    pub kelvin: u16,
}

#[derive(Debug, Clone)]
pub struct State {
    pub mac: [u8; 6],
    pub product: u32,
    pub label: String,
    pub color: Hsbk,
    pub power: bool,
    /// Off the network: answers nothing.
    pub offline: bool,
    /// Every request it took, as (message type, payload), in order.
    pub requests: Vec<(u16, Vec<u8>)>,
    /// The last transition it was asked for, in milliseconds.
    pub last_duration: u32,
}

#[derive(Clone)]
pub struct Bulb(pub Arc<Mutex<State>>);

fn mac_bytes(mac: &str) -> [u8; 6] {
    let mut m = [0; 6];
    for (i, b) in m.iter_mut().enumerate() {
        *b = u8::from_str_radix(&mac[i * 2..i * 2 + 2], 16).expect("mac is 12 hex digits");
    }
    m
}

impl Bulb {
    pub fn new(mac: &str, product: u32, label: &str, color: Hsbk, power: bool) -> Self {
        Bulb(Arc::new(Mutex::new(State {
            mac: mac_bytes(mac),
            product,
            label: label.into(),
            color,
            power,
            offline: false,
            requests: vec![],
            last_duration: 0,
        })))
    }
    /// A color bulb (LIFX A19, product 27), on in white at 2700 K, half brightness.
    pub fn color(mac: &str, label: &str) -> Self {
        Self::new(mac, 27, label, Hsbk { hue: 0, saturation: 0, brightness: 32768, kelvin: 2700 }, true)
    }
    /// A white-only bulb (LIFX Mini White, product 51), off.
    pub fn white(mac: &str, label: &str) -> Self {
        Self::new(mac, 51, label, Hsbk { hue: 0, saturation: 0, brightness: 65535, kelvin: 4000 }, false)
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set_offline(&self, offline: bool) {
        self.0.lock().unwrap().offline = offline;
    }
    /// The message types it was sent, in order.
    pub fn kinds(&self) -> Vec<u16> {
        self.state().requests.iter().map(|(k, _)| *k).collect()
    }

    /// The responder for `FakeNet::udp`.
    pub fn device(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        move |d: &[u8]| me.answer(d)
    }

    fn answer(&self, d: &[u8]) -> Vec<Vec<u8>> {
        let mut s = self.0.lock().unwrap();
        if s.offline || d.len() < 36 {
            return vec![];
        }
        let size = u16::from_le_bytes([d[0], d[1]]) as usize;
        let proto = u16::from_le_bytes([d[2], d[3]]);
        if size != d.len() || proto & 0x0fff != 1024 {
            return vec![];
        }
        let source = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        let target = &d[8..16];
        // Untagged packets are for one bulb: its MAC, or all zeros (any bulb that gets it).
        if target != [0; 8] && target[..6] != s.mac {
            return vec![];
        }
        let flags = d[22];
        let (ack_required, res_required) = (flags & 0b10 != 0, flags & 0b01 != 0);
        let sequence = d[23];
        let kind = u16::from_le_bytes([d[32], d[33]]);
        let payload = &d[36..];
        s.requests.push((kind, payload.to_vec()));
        let u16_at = |i: usize| u16::from_le_bytes([payload[i], payload[i + 1]]);
        let u32_at = |i: usize| u32::from_le_bytes([payload[i], payload[i + 1], payload[i + 2], payload[i + 3]]);

        let mut out = vec![];
        let reply = |kind: u16, body: &[u8], s: &State| packet(s.mac, source, sequence, kind, body);
        match kind {
            GET_SERVICE => {
                let mut b = vec![1];
                b.extend_from_slice(&(PORT as u32).to_le_bytes());
                out.push(reply(STATE_SERVICE, &b, &s));
            }
            GET_VERSION => {
                let mut b = 1u32.to_le_bytes().to_vec();
                b.extend_from_slice(&s.product.to_le_bytes());
                b.extend_from_slice(&0u32.to_le_bytes());
                out.push(reply(STATE_VERSION, &b, &s));
            }
            GET_LABEL => out.push(reply(STATE_LABEL, &label(&s.label), &s)),
            LIGHT_GET => out.push(reply(LIGHT_STATE, &light_state(&s), &s)),
            LIGHT_SET_COLOR if payload.len() >= 13 => {
                s.color = Hsbk { hue: u16_at(1), saturation: u16_at(3), brightness: u16_at(5), kelvin: u16_at(7) };
                s.last_duration = u32_at(9);
                if ack_required {
                    out.push(reply(ACK, &[], &s));
                }
                if res_required {
                    out.push(reply(LIGHT_STATE, &light_state(&s), &s));
                }
            }
            SET_LIGHT_POWER if payload.len() >= 6 => {
                s.power = u16_at(0) > 0;
                s.last_duration = u32_at(2);
                if ack_required {
                    out.push(reply(ACK, &[], &s));
                }
            }
            _ => {}
        }
        out
    }
}

fn label(text: &str) -> Vec<u8> {
    let mut b = text.as_bytes().to_vec();
    b.resize(32, 0);
    b
}

fn light_state(s: &State) -> Vec<u8> {
    let mut b = vec![];
    for v in [s.color.hue, s.color.saturation, s.color.brightness, s.color.kelvin, 0, if s.power { 65535 } else { 0 }] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&label(&s.label));
    b.extend_from_slice(&[0; 8]);
    b
}

/// A packet from the bulb at `mac`.
pub fn packet(mac: [u8; 6], source: u32, sequence: u8, kind: u16, body: &[u8]) -> Vec<u8> {
    let mut p = vec![];
    p.extend_from_slice(&((36 + body.len()) as u16).to_le_bytes());
    p.extend_from_slice(&(1024u16 | 1 << 12).to_le_bytes());
    p.extend_from_slice(&source.to_le_bytes());
    p.extend_from_slice(&mac);
    p.extend_from_slice(&[0; 2]);
    p.extend_from_slice(&[0; 6]);
    p.push(0);
    p.push(sequence);
    p.extend_from_slice(&[0; 8]);
    p.extend_from_slice(&kind.to_le_bytes());
    p.extend_from_slice(&[0; 2]);
    p.extend_from_slice(body);
    p
}
