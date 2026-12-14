//! The MQTT 3.1.1 subset the X-Sense push connection needs: CONNECT, SUBSCRIBE, PUBLISH
//! receive (QoS 0 and 1, answered with PUBACK), PINGREQ and DISCONNECT. Packets travel in
//! binary WebSocket messages, which may split or join packets, so decoding is incremental.

/// The largest packet accepted. X-Sense shadow updates are a few KiB.
pub const MAX_PACKET: usize = 256 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Packet {
    ConnAck {
        session_present: bool,
        code: u8,
    },
    Publish {
        topic: String,
        packet_id: Option<u16>,
        payload: Vec<u8>,
    },
    SubAck {
        packet_id: u16,
        granted: Vec<u8>,
    },
    PingResp,
    /// Anything else the server may send (PUBREC, UNSUBACK, ...): its packet type.
    Other(u8),
}

fn remaining_length(mut n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(4);
    loop {
        let mut byte = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if n == 0 {
            return out;
        }
    }
}

fn string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn packet(header: u8, body: Vec<u8>) -> Vec<u8> {
    let mut out = vec![header];
    out.extend(remaining_length(body.len()));
    out.extend(body);
    out
}

/// CONNECT with a clean session, a user name and an empty password.
pub fn connect(client_id: &str, username: &str, keepalive_s: u16) -> Vec<u8> {
    let mut body = Vec::new();
    string(&mut body, "MQTT");
    body.push(4); // protocol level 3.1.1
    body.push(0x80 | 0x40 | 0x02); // user name, password, clean session
    body.extend_from_slice(&keepalive_s.to_be_bytes());
    string(&mut body, client_id);
    string(&mut body, username);
    string(&mut body, "");
    packet(0x10, body)
}

pub fn subscribe(packet_id: u16, topics: &[(&str, u8)]) -> Vec<u8> {
    let mut body = packet_id.to_be_bytes().to_vec();
    for (topic, qos) in topics {
        string(&mut body, topic);
        body.push(*qos);
    }
    packet(0x82, body)
}

pub fn puback(packet_id: u16) -> Vec<u8> {
    packet(0x40, packet_id.to_be_bytes().to_vec())
}

pub fn pingreq() -> Vec<u8> {
    vec![0xc0, 0]
}

pub fn disconnect() -> Vec<u8> {
    vec![0xe0, 0]
}

/// Collects bytes from the server and yields whole packets.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next whole packet, `Ok(None)` if more bytes are needed, or an error for a stream
    /// that can't be MQTT (the connection should then be dropped).
    pub fn next(&mut self) -> Result<Option<Packet>, String> {
        let Some(&header) = self.buf.first() else { return Ok(None) };
        let mut len = 0usize;
        let mut at = 1;
        loop {
            let Some(&b) = self.buf.get(at) else { return Ok(None) };
            if at > 4 {
                return Err("malformed MQTT packet length".into());
            }
            len |= usize::from(b & 0x7f) << (7 * (at - 1));
            at += 1;
            if b & 0x80 == 0 {
                break;
            }
        }
        if len > MAX_PACKET {
            return Err(format!("MQTT packet of {len} bytes is too large"));
        }
        if self.buf.len() < at + len {
            return Ok(None);
        }
        let body: Vec<u8> = self.buf[at..at + len].to_vec();
        self.buf.drain(..at + len);
        parse(header, &body).map(Some)
    }
}

fn parse(header: u8, body: &[u8]) -> Result<Packet, String> {
    let short = || "truncated MQTT packet".to_string();
    let u16_at = |i: usize| body.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or_else(short);
    Ok(match header >> 4 {
        2 => {
            if body.len() != 2 {
                return Err(short());
            }
            Packet::ConnAck { session_present: body[0] & 1 == 1, code: body[1] }
        }
        3 => {
            let qos = (header >> 1) & 3;
            if qos == 3 {
                return Err("MQTT PUBLISH with QoS 3".into());
            }
            let topic_len = usize::from(u16_at(0)?);
            let topic = body.get(2..2 + topic_len).ok_or_else(short)?;
            let topic = String::from_utf8(topic.to_vec()).map_err(|_| "MQTT topic is not UTF-8".to_string())?;
            let mut at = 2 + topic_len;
            let packet_id = if qos > 0 {
                let id = u16_at(at)?;
                at += 2;
                Some(id)
            } else {
                None
            };
            Packet::Publish { topic, packet_id, payload: body[at..].to_vec() }
        }
        9 => Packet::SubAck { packet_id: u16_at(0)?, granted: body.get(2..).unwrap_or_default().to_vec() },
        13 => Packet::PingResp,
        other => Packet::Other(other),
    })
}

/// True if `topic` matches `filter` (`+` one level, `#` the rest).
pub fn matches(filter: &str, topic: &str) -> bool {
    let mut f = filter.split('/');
    let mut t = topic.split('/');
    loop {
        match (f.next(), t.next()) {
            (Some("#"), _) => return true,
            (Some("+"), Some(_)) => {}
            (Some(a), Some(b)) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_connect() {
        let p = connect("abc", "?SDK=x", 60);
        let mut want = vec![0x10, 25, 0, 4, b'M', b'Q', b'T', b'T', 4, 0xc2, 0, 60, 0, 3, b'a', b'b', b'c'];
        want.extend([0, 6, b'?', b'S', b'D', b'K', b'=', b'x', 0, 0]);
        assert_eq!(p, want);
    }

    #[test]
    fn encodes_subscribe_puback_ping_and_disconnect() {
        assert_eq!(subscribe(7, &[("a/+", 1)]), vec![0x82, 8, 0, 7, 0, 3, b'a', b'/', b'+', 1]);
        assert_eq!(puback(0x0102), vec![0x40, 2, 1, 2]);
        assert_eq!(pingreq(), vec![0xc0, 0]);
        assert_eq!(disconnect(), vec![0xe0, 0]);
    }

    #[test]
    fn long_lengths_take_several_bytes() {
        assert_eq!(remaining_length(0), vec![0]);
        assert_eq!(remaining_length(127), vec![0x7f]);
        assert_eq!(remaining_length(128), vec![0x80, 1]);
        assert_eq!(remaining_length(16_383), vec![0xff, 0x7f]);
        assert_eq!(remaining_length(2_097_152), vec![0x80, 0x80, 0x80, 1]);
        let topic = "t".repeat(200);
        let p = subscribe(1, &[(&topic, 0)]);
        assert_eq!(&p[1..3], &[205, 1]);
    }

    fn publish(topic: &str, id: Option<u16>, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        string(&mut body, topic);
        if let Some(id) = id {
            body.extend_from_slice(&id.to_be_bytes());
        }
        body.extend_from_slice(payload);
        packet(if id.is_some() { 0x32 } else { 0x30 }, body)
    }

    #[test]
    fn decodes_packets_split_and_joined() {
        let mut bytes = vec![0x20, 2, 0, 0];
        bytes.extend(vec![0x90, 3, 0, 1, 1]);
        bytes.extend(publish("a/b", Some(9), b"{\"x\":1}"));
        bytes.extend(publish("c", None, b"hi"));
        bytes.extend([0xd0, 0]);
        let mut d = Decoder::default();
        let mut got = Vec::new();
        // One byte at a time: every split point.
        for b in &bytes {
            d.push(std::slice::from_ref(b));
            while let Some(p) = d.next().unwrap() {
                got.push(p);
            }
        }
        assert_eq!(
            got,
            vec![
                Packet::ConnAck { session_present: false, code: 0 },
                Packet::SubAck { packet_id: 1, granted: vec![1] },
                Packet::Publish { topic: "a/b".into(), packet_id: Some(9), payload: b"{\"x\":1}".to_vec() },
                Packet::Publish { topic: "c".into(), packet_id: None, payload: b"hi".to_vec() },
                Packet::PingResp,
            ]
        );
        // All at once.
        d.push(&bytes);
        let mut n = 0;
        while d.next().unwrap().is_some() {
            n += 1;
        }
        assert_eq!(n, 5);
    }

    #[test]
    fn decodes_a_large_publish() {
        let payload = vec![b'x'; 20_000];
        let mut d = Decoder::default();
        d.push(&publish("big", Some(1), &payload));
        match d.next().unwrap() {
            Some(Packet::Publish { payload: p, .. }) => assert_eq!(p.len(), 20_000),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn refuses_what_isnt_mqtt() {
        let mut d = Decoder::default();
        d.push(&[0x30, 0xff, 0xff, 0xff, 0xff, 0x01]);
        assert!(d.next().is_err(), "a five-byte length");
        let mut d = Decoder::default();
        d.push(&[0x30, 0xff, 0xff, 0x7f]);
        assert!(d.next().unwrap_err().contains("too large"));
        let mut d = Decoder::default();
        d.push(&[0x36, 2, 0, 0]);
        assert!(d.next().is_err(), "QoS 3");
        let mut d = Decoder::default();
        d.push(&[0x30, 2, 0, 9]);
        assert!(d.next().is_err(), "topic longer than the packet");
        let mut d = Decoder::default();
        d.push(&[0x20, 1, 0]);
        assert!(d.next().is_err(), "short CONNACK");
    }

    #[test]
    fn topic_filters() {
        assert!(matches("$aws/things/X/shadow/name/+/update", "$aws/things/X/shadow/name/2nd_mainpage/update"));
        assert!(!matches("$aws/things/X/shadow/name/+/update", "$aws/things/X/shadow/name/a/update/accepted"));
        assert!(matches("a/#", "a/b/c"));
        assert!(!matches("a/b", "a"));
    }
}
