//! The few protocol buffer pieces the vehicle command protocol needs: writing varints,
//! length-delimited fields and fixed 32-bit values, and reading a message's fields back.

pub const VARINT: u8 = 0;
pub const FIXED64: u8 = 1;
pub const LEN: u8 = 2;
pub const FIXED32: u8 = 5;

pub fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn key(out: &mut Vec<u8>, field: u32, wire: u8) {
    varint(out, (u64::from(field) << 3) | u64::from(wire));
}

/// A message being written, field by field.
#[derive(Default, Clone)]
pub struct Msg(pub Vec<u8>);

impl Msg {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn uint(mut self, field: u32, v: u64) -> Self {
        key(&mut self.0, field, VARINT);
        varint(&mut self.0, v);
        self
    }
    /// An `int32`: negative values take ten bytes, as protobuf writes them.
    pub fn int32(self, field: u32, v: i32) -> Self {
        self.uint(field, i64::from(v) as u64)
    }
    pub fn bool(self, field: u32, v: bool) -> Self {
        self.uint(field, u64::from(v))
    }
    pub fn bytes(mut self, field: u32, v: &[u8]) -> Self {
        key(&mut self.0, field, LEN);
        varint(&mut self.0, v.len() as u64);
        self.0.extend_from_slice(v);
        self
    }
    pub fn msg(self, field: u32, m: Msg) -> Self {
        self.bytes(field, &m.0)
    }
    pub fn fixed32(mut self, field: u32, v: u32) -> Self {
        key(&mut self.0, field, FIXED32);
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn float(self, field: u32, v: f32) -> Self {
        self.fixed32(field, v.to_bits())
    }
    pub fn done(self) -> Vec<u8> {
        self.0
    }
}

/// One field read back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Val<'a> {
    Int(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
    Fixed64(u64),
}

impl<'a> Val<'a> {
    pub fn int(self) -> Option<u64> {
        match self {
            Val::Int(v) => Some(v),
            _ => None,
        }
    }
    pub fn bytes(self) -> Option<&'a [u8]> {
        match self {
            Val::Bytes(b) => Some(b),
            _ => None,
        }
    }
    pub fn fixed32(self) -> Option<u32> {
        match self {
            Val::Fixed32(v) => Some(v),
            _ => None,
        }
    }
}

fn read_varint(buf: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *buf.get(*at)?;
        *at += 1;
        v |= u64::from(b & 0x7f) << shift;
        if b < 0x80 {
            return Some(v);
        }
    }
    None
}

/// Every field of a message, in order, or `None` when it doesn't parse.
pub fn fields(buf: &[u8]) -> Option<Vec<(u32, Val<'_>)>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < buf.len() {
        let k = read_varint(buf, &mut at)?;
        let field = u32::try_from(k >> 3).ok().filter(|f| *f > 0)?;
        let v = match (k & 7) as u8 {
            VARINT => Val::Int(read_varint(buf, &mut at)?),
            LEN => {
                let n = usize::try_from(read_varint(buf, &mut at)?).ok()?;
                let end = at.checked_add(n).filter(|e| *e <= buf.len())?;
                let b = &buf[at..end];
                at = end;
                Val::Bytes(b)
            }
            FIXED32 => {
                let b: [u8; 4] = buf.get(at..at + 4)?.try_into().ok()?;
                at += 4;
                Val::Fixed32(u32::from_le_bytes(b))
            }
            FIXED64 => {
                let b: [u8; 8] = buf.get(at..at + 8)?.try_into().ok()?;
                at += 8;
                Val::Fixed64(u64::from_le_bytes(b))
            }
            _ => return None,
        };
        out.push((field, v));
    }
    Some(out)
}

/// The last value of a field (protobuf's rule for repeated scalars and messages read as one).
pub fn get<'a>(fs: &[(u32, Val<'a>)], field: u32) -> Option<Val<'a>> {
    fs.iter().rev().find(|(f, _)| *f == field).map(|(_, v)| *v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_back() {
        let m = Msg::new().uint(1, 300).bytes(2, b"hi").fixed32(4, 2655).bool(7, true).int32(9, -1).done();
        assert_eq!(&m[..3], &[0x08, 0xac, 0x02]);
        let f = fields(&m).unwrap();
        assert_eq!(get(&f, 1), Some(Val::Int(300)));
        assert_eq!(get(&f, 2), Some(Val::Bytes(b"hi")));
        assert_eq!(get(&f, 4), Some(Val::Fixed32(2655)));
        assert_eq!(get(&f, 7), Some(Val::Int(1)));
        assert_eq!(get(&f, 9), Some(Val::Int(u64::MAX)));
        // Field numbers past 15 take a two-byte key.
        assert_eq!(Msg::new().bytes(26, &[]).done(), vec![0xd2, 0x01, 0x00]);
    }

    #[test]
    fn refuses_truncated_or_odd_input() {
        assert!(fields(&[0x12, 0x05, 0x01]).is_none());
        assert!(fields(&[0x08]).is_none());
        assert!(fields(&[0x0b]).is_none(), "group wire types aren't used");
        assert!(fields(&[0x00, 0x01]).is_none(), "field 0 is invalid");
        assert_eq!(fields(&[]).unwrap(), vec![]);
    }
}
