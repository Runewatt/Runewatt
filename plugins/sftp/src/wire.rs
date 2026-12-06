//! SSH's data types (RFC 4251 §5): bytes, big-endian integers, length-prefixed strings.

use runewatt_plugin_sdk::prelude::*;

#[derive(Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn new(kind: u8) -> Self {
        Writer(vec![kind])
    }
    pub fn byte(&mut self, b: u8) -> &mut Self {
        self.0.push(b);
        self
    }
    pub fn bool(&mut self, b: bool) -> &mut Self {
        self.byte(u8::from(b))
    }
    pub fn u32(&mut self, n: u32) -> &mut Self {
        self.0.extend_from_slice(&n.to_be_bytes());
        self
    }
    pub fn u64(&mut self, n: u64) -> &mut Self {
        self.0.extend_from_slice(&n.to_be_bytes());
        self
    }
    pub fn string(&mut self, s: impl AsRef<[u8]>) -> &mut Self {
        let s = s.as_ref();
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s);
        self
    }
    /// A non-negative integer given as big-endian bytes.
    pub fn mpint(&mut self, n: &[u8]) -> &mut Self {
        let n = &n[n.iter().position(|&b| b != 0).unwrap_or(n.len())..];
        let pad = n.first().is_some_and(|&b| b & 0x80 != 0);
        self.u32((n.len() + usize::from(pad)) as u32);
        if pad {
            self.0.push(0);
        }
        self.0.extend_from_slice(n);
        self
    }
}

pub struct Reader<'a> {
    b: &'a [u8],
}

fn short() -> Error {
    Error::msg("the server sent a garbled message")
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Reader { b }
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.b.len() < n {
            return Err(short());
        }
        let (head, rest) = self.b.split_at(n);
        self.b = rest;
        Ok(head)
    }
    pub fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn bool(&mut self) -> Result<bool> {
        Ok(self.byte()? != 0)
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().map_err(|_| short())?))
    }
    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().map_err(|_| short())?))
    }
    pub fn string(&mut self) -> Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    pub fn text(&mut self) -> Result<String> {
        Ok(String::from_utf8_lossy(self.string()?).into_owned())
    }
    pub fn names(&mut self) -> Result<Vec<String>> {
        let t = self.text()?;
        Ok(t.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect())
    }
    pub fn is_empty(&self) -> bool {
        self.b.is_empty()
    }
}
