//! OPACK, the compact binary encoding of Companion messages: dictionaries of strings,
//! numbers, data, arrays and more dictionaries, much like a binary property list.
//!
//! Every value starts with one tag byte:
//!
//! | Tag | Value |
//! |---|---|
//! | `01` / `02` | true / false |
//! | `03` | end of an endless array or dictionary |
//! | `04` | null |
//! | `05` | UUID, 16 bytes |
//! | `06` | absolute time, 8 bytes (kept as raw bytes here) |
//! | `07` | -1 |
//! | `08`–`2F` | the integers 0 to 39 |
//! | `30`–`33` | integer of 1, 2, 4 or 8 little-endian bytes |
//! | `35` / `36` | float32 / float64, little-endian |
//! | `40`–`60` | UTF-8 string of 0 to 32 bytes |
//! | `61`–`64` | UTF-8 string with a 1, 2, 3 or 4-byte little-endian length |
//! | `70`–`90` | data of 0 to 32 bytes |
//! | `91`–`94` | data with a 1, 2, 4 or 8-byte little-endian length |
//! | `A0`–`C0` | the 0th to 32nd value seen before (a back reference) |
//! | `C1`–`C4` | a back reference with a 1, 2, 3 or 4-byte little-endian index |
//! | `D0`–`DE` | array of 0 to 14 values; `DF` an array ended by `03` |
//! | `E0`–`EE` | dictionary of 0 to 14 key/value pairs; `EF` one ended by `03` |
//!
//! Back references point into the list of distinct multi-byte values (strings, data, sized
//! numbers, UUIDs, times) in the order they were first read. Single-byte values, arrays and
//! dictionaries are not in the list.
//!
//! Everything read comes from the network: [`decode`] bounds nesting, the number of values,
//! and the bytes a message may expand to through back references, and never panics.

/// A decoded OPACK value.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Data(Vec<u8>),
    Uuid([u8; 16]),
    /// An absolute time, as its 8 bytes.
    Time([u8; 8]),
    Array(Vec<Op>),
    /// Key/value pairs in the order they were sent.
    Dict(Vec<(Op, Op)>),
}

/// Deepest nesting of arrays and dictionaries accepted.
const MAX_DEPTH: usize = 16;
/// Most values one message may hold.
const MAX_VALUES: usize = 8192;
/// Most bytes of strings and data one message may expand to, back references included.
const MAX_BYTES: usize = 1 << 20;

impl Op {
    /// A dictionary with string keys.
    pub fn dict(items: Vec<(&str, Op)>) -> Op {
        Op::Dict(items.into_iter().map(|(k, v)| (Op::Str(k.to_string()), v)).collect())
    }

    /// The value under string key `key`, in a dictionary.
    pub fn get(&self, key: &str) -> Option<&Op> {
        match self {
            Op::Dict(items) => items.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Set `key` in a dictionary, replacing a value already there.
    pub fn set(&mut self, key: &str, value: Op) {
        if let Op::Dict(items) = self {
            match items.iter_mut().find(|(k, _)| k.as_str() == Some(key)) {
                Some((_, v)) => *v = value,
                None => items.push((Op::Str(key.to_string()), value)),
            }
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Op::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Op::Int(i) => Some(*i),
            Op::Float(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => Some(*f as i64),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Op::Int(i) => Some(*i as f64),
            Op::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn as_data(&self) -> Option<&[u8]> {
        match self {
            Op::Data(d) => Some(d),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&[(Op, Op)]> {
        match self {
            Op::Dict(items) => Some(items),
            _ => None,
        }
    }

    /// Numbers compare by value across their encodings when back references are matched.
    fn number(&self) -> Option<f64> {
        match self {
            Op::Int(i) => Some(*i as f64),
            Op::Float(f) => Some(*f),
            Op::Time(t) => Some(u64::from_le_bytes(*t) as f64),
            _ => None,
        }
    }

    fn same(&self, other: &Op) -> bool {
        match (self.number(), other.number()) {
            (Some(a), Some(b)) => a == b,
            (None, None) => self == other,
            _ => false,
        }
    }

    /// Bytes this value takes when copied, counted against [`MAX_BYTES`].
    fn weight(&self) -> usize {
        match self {
            Op::Str(s) => s.len() + 1,
            Op::Data(d) => d.len() + 1,
            Op::Array(a) => a.iter().map(Op::weight).sum::<usize>() + 1,
            Op::Dict(d) => d.iter().map(|(k, v)| k.weight() + v.weight()).sum::<usize>() + 1,
            _ => 9,
        }
    }
}

impl From<&str> for Op {
    fn from(s: &str) -> Op {
        Op::Str(s.to_string())
    }
}
impl From<String> for Op {
    fn from(s: String) -> Op {
        Op::Str(s)
    }
}
impl From<i64> for Op {
    fn from(i: i64) -> Op {
        Op::Int(i)
    }
}
impl From<f64> for Op {
    fn from(f: f64) -> Op {
        Op::Float(f)
    }
}
impl From<bool> for Op {
    fn from(b: bool) -> Op {
        Op::Bool(b)
    }
}
impl From<Vec<u8>> for Op {
    fn from(d: Vec<u8>) -> Op {
        Op::Data(d)
    }
}

// ------------------------------------------------------------------ encode ----

/// Encode `v`. Back references are never written: every value is spelled out.
pub fn encode(v: &Op) -> Vec<u8> {
    let mut out = vec![];
    put(&mut out, v);
    out
}

fn sized(out: &mut Vec<u8>, tags: [u8; 4], widths: [usize; 4], len: usize) {
    for (tag, width) in tags.into_iter().zip(widths) {
        if width >= 8 || (len as u64) < (1u64 << (8 * width)) {
            out.push(tag);
            out.extend_from_slice(&(len as u64).to_le_bytes()[..width]);
            return;
        }
    }
}

fn put(out: &mut Vec<u8>, v: &Op) {
    match v {
        Op::Null => out.push(0x04),
        Op::Bool(b) => out.push(if *b { 0x01 } else { 0x02 }),
        Op::Int(-1) => out.push(0x07),
        Op::Int(i @ 0..=0x27) => out.push(0x08 + *i as u8),
        Op::Int(i @ 0..=0xFF) => out.extend([0x30, *i as u8]),
        Op::Int(i @ 0..=0xFFFF) => {
            out.push(0x31);
            out.extend_from_slice(&(*i as u16).to_le_bytes());
        }
        Op::Int(i @ 0..=0xFFFF_FFFF) => {
            out.push(0x32);
            out.extend_from_slice(&(*i as u32).to_le_bytes());
        }
        Op::Int(i) => {
            out.push(0x33);
            out.extend_from_slice(&i.to_le_bytes());
        }
        Op::Float(f) => {
            out.push(0x36);
            out.extend_from_slice(&f.to_le_bytes());
        }
        Op::Str(s) => {
            let b = s.as_bytes();
            if b.len() <= 0x20 {
                out.push(0x40 + b.len() as u8);
            } else {
                sized(out, [0x61, 0x62, 0x63, 0x64], [1, 2, 3, 4], b.len());
            }
            out.extend_from_slice(b);
        }
        Op::Data(d) => {
            if d.len() <= 0x20 {
                out.push(0x70 + d.len() as u8);
            } else {
                sized(out, [0x91, 0x92, 0x93, 0x94], [1, 2, 4, 8], d.len());
            }
            out.extend_from_slice(d);
        }
        Op::Uuid(u) => {
            out.push(0x05);
            out.extend_from_slice(u);
        }
        Op::Time(t) => {
            out.push(0x06);
            out.extend_from_slice(t);
        }
        Op::Array(items) => {
            out.push(0xD0 + items.len().min(0xF) as u8);
            for i in items {
                put(out, i);
            }
            if items.len() >= 0xF {
                out.push(0x03);
            }
        }
        Op::Dict(items) => {
            out.push(0xE0 + items.len().min(0xF) as u8);
            for (k, v) in items {
                put(out, k);
                put(out, v);
            }
            if items.len() >= 0xF {
                out.push(0x03);
            }
        }
    }
}

// ------------------------------------------------------------------ decode ----

/// Decode one value from the start of `b` (bytes after it are ignored).
pub fn decode(b: &[u8]) -> Result<Op, String> {
    let mut d = Decoder { b, pos: 0, seen: vec![], values: 0, bytes: 0 };
    d.value(0)
}

struct Decoder<'a> {
    b: &'a [u8],
    pos: usize,
    /// Distinct multi-byte values read so far, for back references.
    seen: Vec<Op>,
    values: usize,
    bytes: usize,
}

impl Decoder<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let end = self.pos.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("OPACK value runs past the end")?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn le(&mut self, width: usize) -> Result<u64, String> {
        let mut buf = [0u8; 8];
        buf[..width].copy_from_slice(self.take(width)?);
        Ok(u64::from_le_bytes(buf))
    }

    fn length(&mut self, width: usize) -> Result<usize, String> {
        let n = self.le(width)?;
        usize::try_from(n).ok().filter(|n| *n <= self.b.len()).ok_or_else(|| "OPACK length too long".into())
    }

    fn charge(&mut self, v: &Op) -> Result<(), String> {
        self.values += 1;
        self.bytes = self.bytes.saturating_add(v.weight());
        if self.values > MAX_VALUES || self.bytes > MAX_BYTES {
            return Err("OPACK message too large".into());
        }
        Ok(())
    }

    fn string(&mut self, len: usize) -> Result<Op, String> {
        let raw = self.take(len)?;
        String::from_utf8(raw.to_vec()).map(Op::Str).map_err(|_| "OPACK string is not UTF-8".into())
    }

    fn reference(&mut self, index: u64) -> Result<Op, String> {
        let v = usize::try_from(index)
            .ok()
            .and_then(|i| self.seen.get(i))
            .cloned()
            .ok_or("OPACK back reference to a value not seen")?;
        self.charge(&v)?;
        Ok(v)
    }

    fn value(&mut self, depth: usize) -> Result<Op, String> {
        if depth > MAX_DEPTH {
            return Err("OPACK nested too deeply".into());
        }
        let tag = self.byte()?;
        let v = match tag {
            0x01 => Op::Bool(true),
            0x02 => Op::Bool(false),
            0x04 => Op::Null,
            0x07 => Op::Int(-1),
            0x08..=0x2F => Op::Int(i64::from(tag - 8)),
            0xA0..=0xC0 => return self.reference(u64::from(tag - 0xA0)),
            0xC1..=0xC4 => {
                let i = self.le(usize::from(tag - 0xC0))?;
                return self.reference(i);
            }
            0xD0..=0xDF => {
                let mut items = vec![];
                if tag == 0xDF {
                    while self.b.get(self.pos) != Some(&0x03) {
                        items.push(self.value(depth + 1)?);
                    }
                    self.pos += 1;
                } else {
                    for _ in 0..(tag & 0xF) {
                        items.push(self.value(depth + 1)?);
                    }
                }
                let v = Op::Array(items);
                self.values += 1;
                return Ok(v);
            }
            0xE0..=0xEF => {
                let mut items = vec![];
                if tag == 0xEF {
                    while self.b.get(self.pos) != Some(&0x03) {
                        let k = self.value(depth + 1)?;
                        items.push((k, self.value(depth + 1)?));
                    }
                    self.pos += 1;
                } else {
                    for _ in 0..(tag & 0xF) {
                        let k = self.value(depth + 1)?;
                        items.push((k, self.value(depth + 1)?));
                    }
                }
                self.values += 1;
                return Ok(Op::Dict(items));
            }
            // Multi-byte values: remembered for back references.
            0x05 => Op::Uuid(self.take(16)?.try_into().map_err(|_| "bad UUID")?),
            0x06 => Op::Time(self.take(8)?.try_into().map_err(|_| "bad time")?),
            0x30 => Op::Int(self.le(1)? as i64),
            0x31 => Op::Int(self.le(2)? as i64),
            0x32 => Op::Int(self.le(4)? as i64),
            0x33 => Op::Int(self.le(8)? as i64),
            0x35 => Op::Float(f64::from(f32::from_le_bytes(self.take(4)?.try_into().map_err(|_| "bad float")?))),
            0x36 => Op::Float(f64::from_le_bytes(self.take(8)?.try_into().map_err(|_| "bad float")?)),
            0x40..=0x60 => self.string(usize::from(tag - 0x40))?,
            0x61..=0x64 => {
                let len = self.length(usize::from(tag - 0x60))?;
                self.string(len)?
            }
            0x70..=0x90 => Op::Data(self.take(usize::from(tag - 0x70))?.to_vec()),
            0x91..=0x94 => {
                let len = self.length(1 << (tag - 0x91))?;
                Op::Data(self.take(len)?.to_vec())
            }
            0x03 => return Err("OPACK end marker outside a collection".into()),
            _ => return Err(format!("unknown OPACK tag 0x{tag:02x}")),
        };
        self.charge(&v)?;
        if !matches!(tag, 0x01..=0x04 | 0x07..=0x2F) && !self.seen.iter().any(|s| s.same(&v)) {
            self.seen.push(v.clone());
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(v: Op) {
        assert_eq!(decode(&encode(&v)).unwrap(), v);
    }

    #[test]
    fn encodes_like_the_examples() {
        assert_eq!(encode(&Op::dict(vec![("a", "b".into())])), [0xE1, 0x41, b'a', 0x41, b'b']);
        assert_eq!(encode(&Op::Int(0)), [0x08]);
        assert_eq!(encode(&Op::Int(39)), [0x2F]);
        assert_eq!(encode(&Op::Int(40)), [0x30, 40]);
        assert_eq!(encode(&Op::Int(0x1234)), [0x31, 0x34, 0x12]);
        assert_eq!(encode(&Op::Int(0x1_0000)), [0x32, 0, 0, 1, 0]);
        assert_eq!(encode(&Op::Int(1 << 40)), [0x33, 0, 0, 0, 0, 0, 1, 0, 0]);
        assert_eq!(encode(&Op::Int(-1)), [0x07]);
        assert_eq!(encode(&Op::Bool(true)), [0x01]);
        assert_eq!(encode(&Op::Null), [0x04]);
        assert_eq!(encode(&Op::Float(1.0)), [0x36, 0, 0, 0, 0, 0, 0, 0xF0, 0x3F]);
        assert_eq!(encode(&Op::Data(vec![1, 2])), [0x72, 1, 2]);
        let long = "x".repeat(33);
        assert_eq!(&encode(&Op::Str(long.clone()))[..2], &[0x61, 33]);
        assert_eq!(&encode(&Op::Str("y".repeat(300)))[..3], &[0x62, 0x2C, 0x01]);
        assert_eq!(&encode(&Op::Data(vec![0; 300]))[..3], &[0x92, 0x2C, 0x01]);
        let many = Op::Array((0..15).map(Op::Int).collect());
        let e = encode(&many);
        assert_eq!((e[0], *e.last().unwrap()), (0xDF, 0x03));
    }

    #[test]
    fn round_trips() {
        round(Op::dict(vec![
            ("_i", "_systemInfo".into()),
            ("_t", Op::Int(2)),
            ("_x", Op::Int(40001)),
            ("_c", Op::dict(vec![("_vol", Op::Float(0.25)), ("_pd", Op::Data(vec![7; 400]))])),
            ("list", Op::Array((0..20).map(|i| Op::Str(format!("app {i}"))).collect())),
            ("u", Op::Uuid([9; 16])),
            ("big", Op::Int(i64::MAX)),
            ("neg", Op::Int(-5)),
            ("none", Op::Null),
            ("yes", Op::Bool(true)),
        ]));
        let many = Op::Dict((0..20).map(|i| (Op::Int(i), Op::Str(format!("v{i}")))).collect());
        round(many);
    }

    #[test]
    fn follows_back_references() {
        // {"a": "long string", "b": <ref 1>}: the key "a" is value 0, "long string" value 1.
        let mut b = vec![0xE2, 0x41, b'a', 0x4B];
        b.extend_from_slice(b"long string");
        b.extend([0x41, b'b', 0xA1]);
        let v = decode(&b).unwrap();
        assert_eq!(v.get("b").and_then(Op::as_str), Some("long string"));
        // A one-byte index, and a repeated value that is not listed twice.
        let b = [0xD4, 0x41, b'x', 0x41, b'x', 0x41, b'y', 0xC1, 0x01];
        assert_eq!(decode(&b).unwrap(), Op::Array(vec!["x".into(), "x".into(), "y".into(), "y".into()]));
        assert!(decode(&[0xD1, 0xA0]).is_err(), "nothing to point at");
        // Small numbers and booleans are not listed.
        assert!(decode(&[0xD2, 0x09, 0xA0]).is_err());
    }

    #[test]
    fn reads_sized_and_endless_forms() {
        assert_eq!(decode(&[0x35, 0, 0, 0x80, 0x3F]).unwrap(), Op::Float(1.0));
        assert_eq!(decode(&[0x63, 2, 0, 0, b'h', b'i']).unwrap(), Op::Str("hi".into()));
        assert_eq!(decode(&[0x94, 1, 0, 0, 0, 0, 0, 0, 0, 0xAB]).unwrap(), Op::Data(vec![0xAB]));
        assert_eq!(decode(&[0xEF, 0x41, b'a', 0x09, 0x03]).unwrap(), Op::dict(vec![("a", Op::Int(1))]));
        assert_eq!(decode(&[0xDF, 0x03]).unwrap(), Op::Array(vec![]));
        assert_eq!(decode(&[0x06, 1, 0, 0, 0, 0, 0, 0, 0]).unwrap(), Op::Time([1, 0, 0, 0, 0, 0, 0, 0]));
    }

    #[test]
    fn refuses_hostile_input() {
        for bad in [
            &[][..],
            &[0x45, b'a'],
            &[0xE1, 0x41],
            &[0xDF, 0x09],
            &[0x03],
            &[0x34, 0],
            &[0xF0],
            &[0x64, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0x94, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0x42, 0xFF, 0xFE],
            &[0xC4, 0xFF, 0xFF, 0xFF, 0xFF],
        ] {
            assert!(decode(bad).is_err(), "{bad:02x?}");
        }
        // Nesting.
        let deep = vec![0xD1; 100];
        assert!(decode(&deep).is_err());
        // A string repeated by back references past the byte budget.
        let mut b = vec![0xDF, 0x62, 0x00, 0x10];
        b.extend(vec![b'z'; 4096]);
        b.extend(vec![0xA0; 300]);
        b.push(0x03);
        assert_eq!(decode(&b).unwrap_err(), "OPACK message too large");
        // Too many values.
        let mut b = vec![0xDF];
        b.extend(vec![0x09; MAX_VALUES + 10]);
        b.push(0x03);
        assert!(decode(&b).is_err());
    }
}
