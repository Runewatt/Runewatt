//! Simulated BACnet/IP devices: Who-Is / I-Am, ReadProperty, ReadPropertyMultiple,
//! WriteProperty and SubscribeCOV
//! on UDP 47808, for analog, binary and multi-state objects; [`Device::notification`] builds
//! the COV notification a test then delivers with `FakeUdp::stray`. A [`Site`] at one IP address holds a device
//! on BACnet/IP itself and any number of MS/TP devices behind it (the address is then a
//! BACnet router's), answering for those with their network and MAC as the source.
//! Register with `FakeNet::udp_replying_to(ip, PORT, PORT, site.responder())`: devices
//! send their I-Am to port 47808 whoever asked.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 47808;

pub const ANALOG_INPUT: u16 = 0;
pub const ANALOG_OUTPUT: u16 = 1;
pub const ANALOG_VALUE: u16 = 2;
pub const BINARY_INPUT: u16 = 3;
pub const BINARY_OUTPUT: u16 = 4;
pub const BINARY_VALUE: u16 = 5;
pub const DEVICE: u16 = 8;
pub const MULTI_STATE_INPUT: u16 = 13;
pub const MULTI_STATE_OUTPUT: u16 = 14;
pub const MULTI_STATE_VALUE: u16 = 19;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Real(f32),
    Binary(bool),
    State(u32),
}

#[derive(Clone, Debug)]
pub struct Object {
    pub name: String,
    pub value: Val,
    /// Engineering units, for analog objects.
    pub units: u32,
    /// State texts, for multi-state objects.
    pub states: Vec<String>,
    pub writable: bool,
}

#[derive(Clone, Debug)]
pub struct State {
    pub instance: u32,
    pub name: String,
    pub vendor: String,
    pub model: String,
    pub objects: BTreeMap<(u16, u32), Object>,
    /// Behind a router: (network, MAC).
    pub route: Option<(u16, u8)>,
    /// Refuses to send its object list whole (as if it needed segmenting).
    pub big_list: bool,
    pub offline: bool,
    /// Every write: (object, value, priority).
    pub writes: Vec<((u16, u32), Val, Option<u8>)>,
    pub requests: u32,
    /// Objects subscribed to: (object, lifetime in seconds), the latest last.
    pub subscriptions: Vec<((u16, u32), u32)>,
    /// Doesn't know SubscribeCOV (rejects it as an unrecognized service).
    pub no_cov: bool,
    /// Doesn't know ReadPropertyMultiple.
    pub no_multiple: bool,
}

#[derive(Clone)]
pub struct Device(pub Arc<Mutex<State>>);

impl Device {
    pub fn new(instance: u32, name: &str) -> Self {
        Device(Arc::new(Mutex::new(State {
            instance,
            name: name.into(),
            vendor: "Acme Controls".into(),
            model: "AC-1000".into(),
            objects: BTreeMap::new(),
            route: None,
            big_list: false,
            offline: false,
            writes: vec![],
            requests: 0,
            subscriptions: vec![],
            no_cov: false,
            no_multiple: false,
        })))
    }

    pub fn behind_router(self, network: u16, mac: u8) -> Self {
        self.state().route = Some((network, mac));
        self
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn analog(self, kind: u16, instance: u32, name: &str, value: f32, units: u32) -> Self {
        let o = Object {
            name: name.into(),
            value: Val::Real(value),
            units,
            states: vec![],
            writable: kind != ANALOG_INPUT,
        };
        self.state().objects.insert((kind, instance), o);
        self
    }

    pub fn binary(self, kind: u16, instance: u32, name: &str, on: bool) -> Self {
        let o = Object {
            name: name.into(),
            value: Val::Binary(on),
            units: 95,
            states: vec![],
            writable: kind != BINARY_INPUT,
        };
        self.state().objects.insert((kind, instance), o);
        self
    }

    pub fn multi(self, kind: u16, instance: u32, name: &str, state: u32, states: &[&str]) -> Self {
        let o = Object {
            name: name.into(),
            value: Val::State(state),
            units: 95,
            states: states.iter().map(ToString::to_string).collect(),
            writable: kind != MULTI_STATE_INPUT,
        };
        self.state().objects.insert((kind, instance), o);
        self
    }

    pub fn set(&self, kind: u16, instance: u32, value: Val) {
        self.state().objects.get_mut(&(kind, instance)).expect("object").value = value;
    }

    pub fn value(&self, kind: u16, instance: u32) -> Val {
        self.state().objects[&(kind, instance)].value.clone()
    }

    /// The unconfirmed COV notification for an object's present value (with its status
    /// flags), framed as the device sends it: with its network and MAC when behind a router.
    pub fn notification(&self, kind: u16, instance: u32) -> Vec<u8> {
        let s = self.state();
        let mut a = vec![0x10, 0x02];
        tag(&mut a, 0, true, &[1]);
        tag(&mut a, 1, true, &objid(DEVICE, s.instance));
        tag(&mut a, 2, true, &objid(kind, instance));
        tag(&mut a, 3, true, &uint(540));
        a.push(0x4e);
        tag(&mut a, 0, true, &[85]);
        a.push(0x2e);
        present(&mut a, &s.objects[&(kind, instance)].value);
        a.push(0x2f);
        tag(&mut a, 0, true, &[111]);
        a.push(0x2e);
        tag(&mut a, 8, false, &[4, 0]);
        a.push(0x2f);
        a.push(0x4f);
        frame(s.route, &a)
    }
}

fn present(out: &mut Vec<u8>, v: &Val) {
    match v {
        Val::Real(x) => tag(out, 4, false, &x.to_be_bytes()),
        Val::Binary(b) => tag(out, 9, false, &[*b as u8]),
        Val::State(s) => tag(out, 2, false, &uint(*s)),
    }
}

/// The devices at one IP address.
#[derive(Clone)]
pub struct Site(pub Vec<Device>);

impl Site {
    pub fn responder(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        move |d: &[u8]| me.answer(d)
    }

    fn answer(&self, d: &[u8]) -> Vec<Vec<u8>> {
        let Some((dest, apdu)) = npdu(d) else { return vec![] };
        let mut out = vec![];
        for dev in &self.0 {
            let mut s = dev.state();
            if s.offline {
                continue;
            }
            // Global broadcasts reach everyone; otherwise only the one addressed.
            let mine = match dest {
                Dest::Everyone => true,
                Dest::Local => s.route.is_none(),
                Dest::Remote(net, ref mac) => s.route.is_some_and(|(n, m)| n == net && mac == &[m]),
            };
            if !mine {
                continue;
            }
            if let Some(a) = s.handle(apdu) {
                out.push(frame(s.route, &a));
            }
        }
        out
    }
}

enum Dest {
    Everyone,
    Local,
    Remote(u16, Vec<u8>),
}

fn npdu(d: &[u8]) -> Option<(Dest, &[u8])> {
    if d.len() < 8 || d[0] != 0x81 || !matches!(d[1], 0x0a | 0x0b) || d[4] != 1 {
        return None;
    }
    let control = d[5];
    let mut at = 6;
    let mut dest = Dest::Local;
    if control & 0x20 != 0 {
        let net = u16::from_be_bytes([d[at], d[at + 1]]);
        let len = d[at + 2] as usize;
        let mac = d.get(at + 3..at + 3 + len)?.to_vec();
        at += 3 + len + 1;
        dest = if net == 0xffff { Dest::Everyone } else { Dest::Remote(net, mac) };
    }
    Some((dest, d.get(at..)?))
}

fn frame(route: Option<(u16, u8)>, apdu: &[u8]) -> Vec<u8> {
    let mut p = vec![1];
    match route {
        None => p.push(0),
        Some((net, mac)) => {
            p.push(0x08);
            p.extend_from_slice(&net.to_be_bytes());
            p.extend_from_slice(&[1, mac]);
        }
    }
    p.extend_from_slice(apdu);
    let mut f = vec![0x81, 0x0a];
    f.extend_from_slice(&((p.len() + 4) as u16).to_be_bytes());
    f.extend(p);
    f
}

fn tag(out: &mut Vec<u8>, number: u8, context: bool, bytes: &[u8]) {
    let class = if context { 8 } else { 0 };
    if bytes.len() <= 4 {
        out.push((number << 4) | class | bytes.len() as u8);
    } else {
        out.push((number << 4) | class | 5);
        out.push(bytes.len() as u8);
    }
    out.extend_from_slice(bytes);
}

fn uint(v: u32) -> Vec<u8> {
    let b = v.to_be_bytes();
    let skip = b.iter().take(3).take_while(|x| **x == 0).count();
    b[skip..].to_vec()
}

fn objid(kind: u16, instance: u32) -> [u8; 4] {
    (((kind as u32) << 22) | instance).to_be_bytes()
}

fn text(out: &mut Vec<u8>, s: &str) {
    let mut b = vec![0];
    b.extend_from_slice(s.as_bytes());
    tag(out, 7, false, &b);
}

/// Reads one tag: (number, context, value bytes), or opening/closing as lvt 6/7 with no bytes.
fn read_tag<'a>(b: &'a [u8], at: &mut usize) -> Option<(u8, bool, u8, &'a [u8])> {
    let first = *b.get(*at)?;
    *at += 1;
    let (number, context, lvt) = (first >> 4, first & 8 != 0, first & 7);
    if context && (lvt == 6 || lvt == 7) {
        return Some((number, context, lvt, &[]));
    }
    if !context && number == 1 {
        return Some((number, context, lvt, &[]));
    }
    let len = if lvt == 5 {
        let n = *b.get(*at)? as usize;
        *at += 1;
        n
    } else {
        lvt as usize
    };
    let v = b.get(*at..*at + len)?;
    *at += len;
    Some((number, context, lvt, v))
}

fn be(v: &[u8]) -> u32 {
    v.iter().fold(0u32, |a, b| (a << 8) | *b as u32)
}

fn error(invoke: u8, service: u8, class: u8, code: u8) -> Vec<u8> {
    vec![0x50, invoke, service, 0x91, class, 0x91, code]
}

impl State {
    fn handle(&mut self, apdu: &[u8]) -> Option<Vec<u8>> {
        match (apdu.first()? >> 4, apdu.get(1)?) {
            // Who-Is (no range).
            (1, 8) => {
                let mut a = vec![0x10, 0x00];
                tag(&mut a, 12, false, &objid(DEVICE, self.instance));
                tag(&mut a, 2, false, &uint(480));
                tag(&mut a, 9, false, &[3]);
                tag(&mut a, 2, false, &uint(260));
                Some(a)
            }
            (0, _) => {
                self.requests += 1;
                let (invoke, service) = (*apdu.get(2)?, *apdu.get(3)?);
                let body = &apdu[4..];
                match service {
                    12 => Some(self.read(invoke, body)),
                    15 => Some(self.write(invoke, body)),
                    5 if !self.no_cov => Some(self.subscribe(invoke, body)),
                    14 if !self.no_multiple => Some(self.read_multiple(invoke, body)),
                    _ => Some(vec![0x60, invoke, 9]),
                }
            }
            _ => None,
        }
    }

    fn read(&mut self, invoke: u8, body: &[u8]) -> Vec<u8> {
        let mut at = 0;
        let Some((0, true, _, o)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let Some((1, true, _, p)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let index = read_tag(body, &mut at).filter(|t| t.0 == 2 && t.1).map(|t| be(t.3));
        let raw = be(o);
        let (kind, mut instance) = ((raw >> 22) as u16, raw & 0x3f_ffff);
        if kind == DEVICE && instance == 0x3f_ffff {
            instance = self.instance;
        }
        if kind == DEVICE && instance != self.instance {
            return error(invoke, 12, 1, 31);
        }
        let prop = be(p);
        let mut v = vec![];
        if kind == DEVICE {
            match prop {
                75 => tag(&mut v, 12, false, &objid(DEVICE, self.instance)),
                77 => text(&mut v, &self.name),
                121 => text(&mut v, &self.vendor),
                70 => text(&mut v, &self.model),
                44 => text(&mut v, "4.2.1"),
                76 => {
                    let list: Vec<(u16, u32)> =
                        std::iter::once((DEVICE, self.instance)).chain(self.objects.keys().copied()).collect();
                    match index {
                        None if self.big_list => return vec![0x71, invoke, 4],
                        None => {
                            for (k, i) in list {
                                tag(&mut v, 12, false, &objid(k, i));
                            }
                        }
                        Some(0) => tag(&mut v, 2, false, &uint(list.len() as u32)),
                        Some(i) => match list.get(i as usize - 1) {
                            Some((k, n)) => tag(&mut v, 12, false, &objid(*k, *n)),
                            None => return error(invoke, 12, 2, 42),
                        },
                    }
                }
                _ => return error(invoke, 12, 2, 32),
            }
        } else {
            let Some(obj) = self.objects.get(&(kind, instance)) else { return error(invoke, 12, 1, 31) };
            match (prop, &obj.value) {
                (77, _) => text(&mut v, &obj.name),
                (85, value) => present(&mut v, value),
                (117, Val::Real(_)) => tag(&mut v, 9, false, &uint(obj.units)),
                (110, Val::State(_)) => {
                    for s in &obj.states {
                        text(&mut v, s);
                    }
                }
                _ => return error(invoke, 12, 2, 32),
            }
        }
        let mut a = vec![0x30, invoke, 12];
        tag(&mut a, 0, true, &objid(kind, instance));
        tag(&mut a, 1, true, &uint(prop));
        if let Some(i) = index {
            tag(&mut a, 2, true, &uint(i));
        }
        a.push(0x3e);
        a.extend(v);
        a.push(0x3f);
        a
    }

    /// ReadPropertyMultiple, answered property by property as ReadProperty would.
    fn read_multiple(&mut self, invoke: u8, body: &[u8]) -> Vec<u8> {
        let mut at = 0;
        let mut a = vec![0x30, invoke, 14];
        while at < body.len() {
            let Some((0, true, _, o)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
            let Some((1, true, 6, _)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
            tag(&mut a, 0, true, o);
            a.push(0x1e);
            loop {
                match read_tag(body, &mut at) {
                    Some((1, true, 7, _)) => break,
                    Some((0, true, _, p)) => {
                        let mut one = vec![];
                        tag(&mut one, 0, true, o);
                        tag(&mut one, 1, true, p);
                        let answer = self.read(invoke, &one);
                        tag(&mut a, 2, true, p);
                        if answer[0] == 0x30 {
                            // The value between the ack's opening and closing tag 3.
                            let mut i = 3;
                            while let Some((_, _, lvt, _)) = read_tag(&answer, &mut i) {
                                if lvt == 6 {
                                    break;
                                }
                            }
                            a.push(0x4e);
                            a.extend_from_slice(&answer[i..answer.len() - 1]);
                            a.push(0x4f);
                        } else {
                            let (class, code) = if answer[0] == 0x50 { (answer[4], answer[6]) } else { (2, 0) };
                            a.extend_from_slice(&[0x5e, 0x91, class, 0x91, code, 0x5f]);
                        }
                    }
                    _ => return vec![0x60, invoke, 5],
                }
            }
            a.push(0x1f);
        }
        a
    }

    fn subscribe(&mut self, invoke: u8, body: &[u8]) -> Vec<u8> {
        let mut at = 0;
        let Some((0, true, _, _)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let Some((1, true, _, o)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let Some((2, true, _, _)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let Some((3, true, _, life)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let raw = be(o);
        let key = ((raw >> 22) as u16, raw & 0x3f_ffff);
        if !self.objects.contains_key(&key) {
            return error(invoke, 5, 1, 31);
        }
        self.subscriptions.push((key, be(life)));
        vec![0x20, invoke, 5]
    }

    fn write(&mut self, invoke: u8, body: &[u8]) -> Vec<u8> {
        let mut at = 0;
        let Some((0, true, _, o)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let Some((1, true, _, p)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let Some((3, true, 6, _)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let Some((vt, false, _, vb)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 3] };
        let Some((3, true, 7, _)) = read_tag(body, &mut at) else { return vec![0x60, invoke, 5] };
        let priority = read_tag(body, &mut at).filter(|t| t.0 == 4 && t.1).map(|t| be(t.3) as u8);
        let raw = be(o);
        let key = ((raw >> 22) as u16, raw & 0x3f_ffff);
        let Some(obj) = self.objects.get_mut(&key) else { return error(invoke, 15, 1, 31) };
        if be(p) != 85 {
            return error(invoke, 15, 2, 40);
        }
        if !obj.writable {
            return error(invoke, 15, 2, 40);
        }
        let value = match (&obj.value, vt) {
            (Val::Real(_), 4) => Val::Real(f32::from_be_bytes(vb.try_into().unwrap_or([0; 4]))),
            (Val::Binary(_), 9) => Val::Binary(be(vb) != 0),
            (Val::State(_), 2) if (1..=obj.states.len() as u32).contains(&be(vb)) => Val::State(be(vb)),
            (Val::State(_), 2) => return error(invoke, 15, 2, 37),
            _ => return error(invoke, 15, 2, 9),
        };
        obj.value = value.clone();
        self.writes.push((key, value, priority));
        vec![0x20, invoke, 15]
    }
}
