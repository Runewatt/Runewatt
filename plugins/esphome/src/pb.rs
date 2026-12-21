//! Just enough protobuf for ESPHome's API messages.

use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub enum V {
    Varint(u64),
    Fixed32(u32),
    Fixed64(u64),
    Bytes(Vec<u8>),
}

#[derive(Default, Debug, Clone)]
pub struct Msg(pub BTreeMap<u32, Vec<V>>);

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*i)?;
        *i += 1;
        v |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

pub fn read_varint(b: &[u8], i: &mut usize) -> Option<u64> {
    varint(b, i)
}

impl Msg {
    pub fn parse(b: &[u8]) -> Option<Msg> {
        let mut m = Msg::default();
        let mut i = 0;
        while i < b.len() {
            let tag = varint(b, &mut i)?;
            let (field, wt) = ((tag >> 3) as u32, tag & 7);
            let v = match wt {
                0 => V::Varint(varint(b, &mut i)?),
                1 => {
                    let v = u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?);
                    i += 8;
                    V::Fixed64(v)
                }
                2 => {
                    let l = varint(b, &mut i)? as usize;
                    let v = b.get(i..i + l)?.to_vec();
                    i += l;
                    V::Bytes(v)
                }
                5 => {
                    let v = u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?);
                    i += 4;
                    V::Fixed32(v)
                }
                _ => return None,
            };
            m.0.entry(field).or_default().push(v);
        }
        Some(m)
    }

    fn first(&self, f: u32) -> Option<&V> {
        self.0.get(&f).and_then(|v| v.last())
    }
    pub fn u64(&self, f: u32) -> u64 {
        match self.first(f) {
            Some(V::Varint(v)) | Some(V::Fixed64(v)) => *v,
            Some(V::Fixed32(v)) => *v as u64,
            _ => 0,
        }
    }
    pub fn u32(&self, f: u32) -> u32 {
        self.u64(f) as u32
    }
    pub fn i32(&self, f: u32) -> i32 {
        self.u64(f) as i32
    }
    pub fn sint(&self, f: u32) -> i64 {
        let v = self.u64(f);
        ((v >> 1) as i64) ^ -((v & 1) as i64)
    }
    pub fn bool(&self, f: u32) -> bool {
        self.u64(f) != 0
    }
    pub fn f32(&self, f: u32) -> f32 {
        match self.first(f) {
            Some(V::Fixed32(v)) => f32::from_bits(*v),
            _ => 0.0,
        }
    }
    pub fn bytes(&self, f: u32) -> &[u8] {
        match self.first(f) {
            Some(V::Bytes(b)) => b,
            _ => &[],
        }
    }
    pub fn str(&self, f: u32) -> String {
        String::from_utf8_lossy(self.bytes(f)).to_string()
    }
    /// Repeated varints, packed or not.
    pub fn varints(&self, f: u32) -> Vec<u64> {
        let mut out = vec![];
        for v in self.0.get(&f).into_iter().flatten() {
            match v {
                V::Varint(x) => out.push(*x),
                V::Bytes(b) => {
                    let mut i = 0;
                    while i < b.len() {
                        match varint(b, &mut i) {
                            Some(x) => out.push(x),
                            None => break,
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
    /// Repeated strings.
    pub fn strs(&self, f: u32) -> Vec<String> {
        self.0
            .get(&f)
            .into_iter()
            .flatten()
            .filter_map(|v| match v {
                V::Bytes(b) => Some(String::from_utf8_lossy(b).to_string()),
                _ => None,
            })
            .collect()
    }
    pub fn messages(&self, f: u32) -> Vec<Msg> {
        self.0
            .get(&f)
            .into_iter()
            .flatten()
            .filter_map(|v| match v {
                V::Bytes(b) => Msg::parse(b),
                _ => None,
            })
            .collect()
    }
}

/// Builder for outgoing messages. Zero/false/empty values are skipped (proto3 defaults).
#[derive(Default)]
pub struct Out(pub Vec<u8>);

pub fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

impl Out {
    pub fn varint(mut self, f: u32, v: u64) -> Self {
        if v != 0 {
            put_varint(&mut self.0, (f as u64) << 3);
            put_varint(&mut self.0, v);
        }
        self
    }
    pub fn bool(self, f: u32, v: bool) -> Self {
        self.varint(f, v as u64)
    }
    pub fn fixed32(mut self, f: u32, v: u32) -> Self {
        put_varint(&mut self.0, ((f as u64) << 3) | 5);
        self.0.extend(v.to_le_bytes());
        self
    }
    pub fn f32(self, f: u32, v: f32) -> Self {
        if v == 0.0 {
            return self;
        }
        self.fixed32(f, v.to_bits())
    }
    /// A varint written even when zero: one element of a repeated (unpacked) field.
    pub fn each_varint(mut self, f: u32, v: u64) -> Self {
        put_varint(&mut self.0, (f as u64) << 3);
        put_varint(&mut self.0, v);
        self
    }
    /// A zigzag-encoded sint32/sint64.
    pub fn sint(self, f: u32, v: i64) -> Self {
        self.varint(f, ((v << 1) ^ (v >> 63)) as u64)
    }
    /// Bytes or an embedded message, written even when empty (repeated messages are positional).
    pub fn bytes(mut self, f: u32, b: &[u8]) -> Self {
        put_varint(&mut self.0, ((f as u64) << 3) | 2);
        put_varint(&mut self.0, b.len() as u64);
        self.0.extend(b);
        self
    }
    pub fn str(mut self, f: u32, s: &str) -> Self {
        if !s.is_empty() {
            put_varint(&mut self.0, ((f as u64) << 3) | 2);
            put_varint(&mut self.0, s.len() as u64);
            self.0.extend(s.as_bytes());
        }
        self
    }
}
