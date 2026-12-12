//! Binary JSON framing on the V2 instruction channel, independent of WebSocket message boundaries.
use crate::{Error, Result};
use serde_json::Value;

pub const MAX_PAYLOAD: usize = 64 * 1024;
const MAX_BUFFER: usize = 2 * (MAX_PAYLOAD + 10);
const MAX_FRAMES: usize = 128;

/// CRC-16/ARC, init 0, reflected polynomial 0xA001, no final XOR.
pub fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for byte in bytes {
        crc ^= u16::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xa001 } else { crc >> 1 };
        }
    }
    crc
}

/// Emit only the JSON instruction protocol, always with both checksums.
pub fn encode(value: &Value) -> Result<Vec<u8>> {
    let payload = serde_json::to_vec(value).map_err(|_| Error::InvalidJson)?;
    if !value.is_object() {
        return Err(Error::InvalidJson);
    }
    if payload.len() > MAX_PAYLOAD {
        return Err(Error::TooLarge);
    }
    let n = payload.len();
    let mut bytes = vec![0xba, 0xbe, (n >> 16) as u8, (n >> 8) as u8, n as u8, 4];
    bytes.extend_from_slice(&crc16(&payload).to_be_bytes());
    bytes.extend_from_slice(&crc16(&bytes).to_be_bytes());
    bytes.extend(payload);
    Ok(bytes)
}

#[derive(Default)]
pub struct Decoder {
    buffer: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct Batch {
    pub messages: Vec<Value>,
    /// Allows the connection layer to report corruption without exposing payloads or credentials.
    pub discarded_bytes: usize,
}

impl Decoder {
    /// On a hard size/JSON error, discard buffered data; the caller should reconnect.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Batch> {
        let result = self.decode(bytes);
        if result.is_err() {
            self.buffer.clear();
        }
        result
    }

    fn decode(&mut self, bytes: &[u8]) -> Result<Batch> {
        if bytes.len() > MAX_BUFFER.saturating_sub(self.buffer.len()) {
            return Err(Error::TooLarge);
        }
        self.buffer.extend_from_slice(bytes);
        let mut batch = Batch::default();
        let mut pos = 0;
        let mut frames = 0;
        while self.buffer.len() - pos >= 10 {
            let b = &self.buffer[pos..];
            // Check the header before believing its length. A corrupt length must not
            // strand a valid subsequent packet behind an impossible incomplete frame.
            if b[..2] != [0xba, 0xbe] || crc16(&b[..8]) != u16::from_be_bytes([b[8], b[9]]) {
                pos += 1;
                batch.discarded_bytes += 1;
                continue;
            }
            let n = (usize::from(b[2]) << 16) | (usize::from(b[3]) << 8) | usize::from(b[4]);
            if n > MAX_PAYLOAD {
                return Err(Error::TooLarge);
            }
            if b.len() < n + 10 {
                break;
            }
            let payload = &b[10..10 + n];
            if b[5] & 0x80 == 0 && crc16(payload) != u16::from_be_bytes([b[6], b[7]]) {
                pos += 1;
                batch.discarded_bytes += 1;
                continue;
            }
            frames += 1;
            if frames > MAX_FRAMES {
                return Err(Error::TooManyFrames);
            }
            if b[5] & 0x7f == 4 {
                let value: Value = serde_json::from_slice(payload).map_err(|_| Error::InvalidJson)?;
                if !value.is_object() {
                    return Err(Error::InvalidJson);
                }
                batch.messages.push(value);
            }
            pos += n + 10;
        }
        self.buffer.drain(..pos);
        Ok(batch)
    }
}

/// The original P2's push channel uses a different ten-byte header and no CRC.
/// Call only with one complete WebSocket message; keepalive messages have length zero.
pub fn legacy_push(bytes: &[u8]) -> Result<Option<Value>> {
    if bytes.len() < 10 {
        return Err(Error::InvalidResponse);
    }
    let n = u32::from_le_bytes(bytes[2..6].try_into().unwrap()) as usize;
    if n > MAX_PAYLOAD {
        return Err(Error::TooLarge);
    }
    if bytes.len() != n + 10 {
        return Err(Error::InvalidResponse);
    }
    if n == 0 {
        return Ok(None);
    }
    let value: Value = serde_json::from_slice(&bytes[10..]).map_err(|_| Error::InvalidJson)?;
    if !value.is_object() {
        return Err(Error::InvalidJson);
    }
    Ok(Some(value))
}
