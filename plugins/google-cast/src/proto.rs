//! CASTV2 framing. Every message on the TLS connection is a 4-byte big-endian length, then one
//! protobuf `CastMessage` (`cast_channel.proto`, proto2):
//!
//! ```text
//! 1 protocol_version  enum   (CASTV2_1_0 = 0)
//! 2 source_id         string ("sender-0", "receiver-0", or an app's transport id)
//! 3 destination_id    string
//! 4 namespace         string ("urn:x-cast:com.google.cast.receiver", ...)
//! 5 payload_type      enum   (STRING = 0, BINARY = 1)
//! 6 payload_utf8      string (JSON in every namespace used here)
//! 7 payload_binary    bytes  (device authentication only)
//! ```
//!
//! One small message, so it is encoded and decoded by hand rather than with a protobuf crate.

use runewatt_plugin_sdk::serde_json::Value;

pub const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
pub const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
pub const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
pub const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
/// The platform end of the connection: the receiver itself, not an app.
pub const RECEIVER: &str = "receiver-0";
pub const SENDER: &str = "sender-0";
/// Receivers refuse messages over 64 KiB; anything longer in the stream is garbage.
pub const MAX_MESSAGE: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum Payload {
    Text(String),
    Binary(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CastMessage {
    pub source: String,
    pub destination: String,
    pub namespace: String,
    pub payload: Payload,
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn bytes_field(out: &mut Vec<u8>, field: u32, b: &[u8]) {
    varint(out, u64::from(field << 3 | 2));
    varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

fn varint_field(out: &mut Vec<u8>, field: u32, v: u64) {
    varint(out, u64::from(field << 3));
    varint(out, v);
}

/// Reads protobuf fields from a message body.
struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn varint(&mut self) -> Result<u64, String> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *self.b.get(self.at).ok_or("truncated varint")?;
            self.at += 1;
            v |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err("varint too long".into())
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("truncated field")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
}

impl CastMessage {
    /// A JSON message, as every namespace but device authentication sends.
    pub fn json(source: &str, destination: &str, namespace: &str, payload: &Value) -> Self {
        CastMessage {
            source: source.into(),
            destination: destination.into(),
            namespace: namespace.into(),
            payload: Payload::Text(payload.to_string()),
        }
    }

    /// The protobuf body, without the length.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.namespace.len());
        varint_field(&mut out, 1, 0);
        bytes_field(&mut out, 2, self.source.as_bytes());
        bytes_field(&mut out, 3, self.destination.as_bytes());
        bytes_field(&mut out, 4, self.namespace.as_bytes());
        match &self.payload {
            Payload::Text(s) => {
                varint_field(&mut out, 5, 0);
                bytes_field(&mut out, 6, s.as_bytes());
            }
            Payload::Binary(b) => {
                varint_field(&mut out, 5, 1);
                bytes_field(&mut out, 7, b);
            }
        }
        out
    }

    /// The message as sent: length, then body.
    pub fn frame(&self) -> Vec<u8> {
        let body = self.encode();
        let mut out = Vec::with_capacity(4 + body.len());
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
        out
    }

    /// A message body. Unknown fields are skipped, as protobuf readers do.
    pub fn decode(b: &[u8]) -> Result<Self, String> {
        let mut r = Reader { b, at: 0 };
        let (mut source, mut destination, mut namespace) = (String::new(), String::new(), String::new());
        let (mut binary_type, mut text, mut binary) = (false, None, None);
        let utf8 = |s: &[u8], what: &str| String::from_utf8(s.to_vec()).map_err(|_| format!("{what} isn't UTF-8"));
        while r.at < b.len() {
            let key = r.varint()?;
            let (field, wire) = (key >> 3, key & 7);
            match wire {
                0 => {
                    let v = r.varint()?;
                    if field == 5 {
                        binary_type = v == 1;
                    }
                }
                2 => {
                    let n = usize::try_from(r.varint()?).map_err(|_| "field too long")?;
                    let s = r.take(n)?;
                    match field {
                        2 => source = utf8(s, "source_id")?,
                        3 => destination = utf8(s, "destination_id")?,
                        4 => namespace = utf8(s, "namespace")?,
                        6 => text = Some(utf8(s, "payload_utf8")?),
                        7 => binary = Some(s.to_vec()),
                        _ => {}
                    }
                }
                1 => {
                    r.take(8)?;
                }
                5 => {
                    r.take(4)?;
                }
                _ => return Err(format!("unknown wire type {wire}")),
            }
        }
        if namespace.is_empty() {
            return Err("message without a namespace".into());
        }
        let payload = match (binary_type, text, binary) {
            (false, Some(t), _) => Payload::Text(t),
            (true, _, Some(b)) => Payload::Binary(b),
            (false, None, _) => Payload::Text(String::new()),
            (true, _, None) => Payload::Binary(vec![]),
        };
        Ok(CastMessage { source, destination, namespace, payload })
    }

    /// The JSON payload, if it is one.
    pub fn json_payload(&self) -> Option<Value> {
        match &self.payload {
            Payload::Text(t) => runewatt_plugin_sdk::serde_json::from_str(t).ok(),
            Payload::Binary(_) => None,
        }
    }
}

/// Bytes read from the connection, cut into messages.
#[derive(Default)]
pub struct Frames {
    buf: Vec<u8>,
}

impl Frames {
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// The next whole message, if one has arrived. An error means the stream can't be
    /// trusted any more (a length past the limit, a body that isn't a `CastMessage`).
    pub fn next(&mut self) -> Result<Option<CastMessage>, String> {
        let Some(head) = self.buf.get(..4) else { return Ok(None) };
        let n = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if n > MAX_MESSAGE {
            return Err(format!("a {n}-byte message, over the {MAX_MESSAGE}-byte limit"));
        }
        if self.buf.len() < 4 + n {
            return Ok(None);
        }
        let body: Vec<u8> = self.buf.drain(..4 + n).skip(4).collect();
        CastMessage::decode(&body).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::serde_json::json;

    #[test]
    fn encodes_a_connect_like_other_senders() {
        let m = CastMessage::json(SENDER, RECEIVER, NS_CONNECTION, &json!({"type": "CONNECT"}));
        let body = m.encode();
        // Field by field, as a protobuf encoder writes them.
        let mut want = vec![0x08, 0x00, 0x12, 8];
        want.extend_from_slice(b"sender-0");
        want.extend_from_slice(&[0x1a, 10]);
        want.extend_from_slice(b"receiver-0");
        want.extend_from_slice(&[0x22, NS_CONNECTION.len() as u8]);
        want.extend_from_slice(NS_CONNECTION.as_bytes());
        want.extend_from_slice(&[0x28, 0x00, 0x32, 18]);
        want.extend_from_slice(br#"{"type":"CONNECT"}"#);
        assert_eq!(body, want);
        let frame = m.frame();
        assert_eq!(&frame[..4], &(body.len() as u32).to_be_bytes());
        assert_eq!(CastMessage::decode(&body).unwrap(), m);
    }

    #[test]
    fn long_payloads_take_multi_byte_lengths() {
        let title = "x".repeat(300);
        let m = CastMessage::json("sender-0", "web-5", NS_MEDIA, &json!({"type": "LOAD", "title": title}));
        let body = m.encode();
        let back = CastMessage::decode(&body).unwrap();
        assert_eq!(back.json_payload().unwrap()["title"].as_str().unwrap().len(), 300);
        assert_eq!(back.destination, "web-5");
    }

    #[test]
    fn binary_payloads_and_unknown_fields() {
        let m = CastMessage {
            source: "receiver-0".into(),
            destination: "sender-0".into(),
            namespace: "urn:x-cast:com.google.cast.tp.deviceauth".into(),
            payload: Payload::Binary(vec![0, 1, 2, 255]),
        };
        let mut body = m.encode();
        // A field this reader doesn't know, of each wire type, still parses.
        body.extend_from_slice(&[0x40, 0x96, 0x01]); // 8: varint 150
        body.extend_from_slice(&[0x49, 1, 2, 3, 4, 5, 6, 7, 8]); // 9: fixed64
        body.extend_from_slice(&[0x55, 1, 2, 3, 4]); // 10: fixed32
        body.extend_from_slice(&[0x5a, 2, b'h', b'i']); // 11: bytes
        let back = CastMessage::decode(&body).unwrap();
        assert_eq!(back, m);
        assert_eq!(back.json_payload(), None);
    }

    #[test]
    fn refuses_broken_messages() {
        let body = CastMessage::json("a", "b", NS_HEARTBEAT, &json!({"type": "PING"})).encode();
        assert!(CastMessage::decode(&body[..body.len() - 3]).is_err(), "truncated payload");
        assert!(CastMessage::decode(&[0x12, 2, 0xff, 0xfe]).is_err(), "not UTF-8");
        assert!(CastMessage::decode(&[0x0b]).is_err(), "wire type 3 (groups) isn't used");
        assert!(CastMessage::decode(&[0x08, 0x00]).is_err(), "no namespace");
        assert!(
            CastMessage::decode(&[0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]).is_err()
        );
    }

    #[test]
    fn cuts_the_stream_into_messages() {
        let ping = CastMessage::json(RECEIVER, SENDER, NS_HEARTBEAT, &json!({"type": "PING"}));
        let status = CastMessage::json(RECEIVER, "*", NS_RECEIVER, &json!({"type": "RECEIVER_STATUS", "requestId": 0}));
        let mut stream = ping.frame();
        stream.extend(status.frame());
        let mut f = Frames::default();
        // A byte at a time: nothing until a whole message is in.
        let (first, rest) = stream.split_at(ping.frame().len() - 1);
        f.push(&first[..3]);
        assert_eq!(f.next().unwrap(), None);
        f.push(&first[3..]);
        assert_eq!(f.next().unwrap(), None);
        f.push(&rest[..1]);
        assert_eq!(f.next().unwrap(), Some(ping));
        assert_eq!(f.next().unwrap(), None);
        f.push(&rest[1..]);
        assert_eq!(f.next().unwrap(), Some(status));
        assert_eq!(f.next().unwrap(), None);

        let mut f = Frames::default();
        f.push(&(MAX_MESSAGE as u32 + 1).to_be_bytes());
        assert!(f.next().is_err());
    }
}
