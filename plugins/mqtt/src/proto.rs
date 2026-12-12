//! MQTT 3.1.1 packets (the subset a discovery client needs).

use runewatt_plugin_sdk::{Error, Result};

pub const MAX_PACKET: usize = 1 << 20;

pub enum Packet {
    ConnAck { code: u8 },
    Publish { topic: String, payload: Vec<u8>, qos: u8, id: Option<u16>, retained: bool },
    SubAck { id: u16, granted: Vec<u8> },
    UnsubAck { id: u16 },
    PubAck { id: u16 },
    PubRec { id: u16 },
    PubRel { id: u16 },
    PubComp { id: u16 },
    PingResp,
    Other,
}

fn remaining_len(mut n: usize) -> Vec<u8> {
    let mut out = vec![];
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            return out;
        }
    }
}

fn string(s: &[u8]) -> Vec<u8> {
    let mut v = (s.len() as u16).to_be_bytes().to_vec();
    v.extend_from_slice(s);
    v
}

pub fn packet(header: u8, body: Vec<u8>) -> Vec<u8> {
    let mut out = vec![header];
    out.extend(remaining_len(body.len()));
    out.extend(body);
    out
}

pub fn connect(
    client_id: &str,
    user: Option<&str>,
    pass: Option<&str>,
    keepalive: u16,
    will: Option<(&str, &str, bool)>,
) -> Vec<u8> {
    let mut flags = 0x02; // clean session
    if let Some((_, _, retain)) = will {
        flags |= 0x04 | if retain { 0x20 } else { 0 }; // will, QoS 0, optional retain
    }
    if user.is_some() {
        flags |= 0x80;
    }
    if pass.is_some() {
        flags |= 0x40;
    }
    let mut body = string(b"MQTT");
    body.push(4); // protocol level 3.1.1
    body.push(flags);
    body.extend(keepalive.to_be_bytes());
    body.extend(string(client_id.as_bytes()));
    if let Some((topic, payload, _)) = will {
        body.extend(string(topic.as_bytes()));
        body.extend(string(payload.as_bytes()));
    }
    if let Some(u) = user {
        body.extend(string(u.as_bytes()));
    }
    if let Some(p) = pass {
        body.extend(string(p.as_bytes()));
    }
    packet(0x10, body)
}

pub fn subscribe(id: u16, topics: &[(String, u8)]) -> Vec<u8> {
    let mut body = id.to_be_bytes().to_vec();
    for (t, qos) in topics {
        body.extend(string(t.as_bytes()));
        body.push(*qos);
    }
    packet(0x82, body)
}

pub fn publish(topic: &str, payload: &[u8], retain: bool) -> Vec<u8> {
    let mut body = string(topic.as_bytes());
    body.extend_from_slice(payload);
    packet(0x30 | retain as u8, body)
}

pub fn publish_qos(topic: &str, payload: &[u8], qos: u8, id: u16) -> Vec<u8> {
    let mut body = string(topic.as_bytes());
    body.extend(id.to_be_bytes());
    body.extend(payload);
    packet(0x30 | (qos << 1), body)
}

pub fn ack(header: u8, id: u16) -> Vec<u8> {
    packet(header, id.to_be_bytes().to_vec())
}

pub fn pingreq() -> Vec<u8> {
    vec![0xC0, 0]
}

/// Take one complete packet off the front of `buf`.
pub fn parse(buf: &mut Vec<u8>) -> Result<Option<Packet>> {
    if buf.len() < 2 {
        return Ok(None);
    }
    let (mut len, mut mult, mut i) = (0usize, 1usize, 1usize);
    loop {
        let Some(&b) = buf.get(i) else { return Ok(None) };
        len += (b & 0x7f) as usize * mult;
        mult *= 128;
        i += 1;
        if b & 0x80 == 0 {
            break;
        }
        if i > 4 {
            return Err(Error::msg("malformed MQTT length"));
        }
    }
    if len > MAX_PACKET {
        return Err(Error::msg("MQTT packet exceeds 1 MiB"));
    }
    if buf.len() < i + len {
        return Ok(None);
    }
    let header = buf[0];
    let body: Vec<u8> = buf[i..i + len].to_vec();
    buf.drain(..i + len);
    Ok(Some(match header >> 4 {
        2 => {
            // This client always requests a clean session, so Session Present must be zero.
            if header != 0x20 || body.len() != 2 || body[0] != 0 || body[1] > 5 {
                return Err(Error::msg("invalid MQTT connection acknowledgment"));
            }
            Packet::ConnAck { code: body[1] }
        }
        3 => {
            let qos = (header >> 1) & 3;
            if qos > 2 || (qos == 0 && header & 8 != 0) || body.len() < 2 {
                return Err(Error::msg("invalid MQTT publish header"));
            }
            let tl = u16::from_be_bytes([body[0], body[1]]) as usize;
            let topic = body
                .get(2..2 + tl)
                .and_then(|s| std::str::from_utf8(s).ok())
                .filter(|s| !s.is_empty() && !s.contains(['+', '#', '\0']))
                .ok_or_else(|| Error::msg("invalid MQTT publish topic"))?
                .to_owned();
            let mut p = 2 + tl;
            let id = if qos > 0 {
                let bytes = body.get(p..p + 2).ok_or_else(|| Error::msg("missing MQTT packet ID"))?;
                let id = u16::from_be_bytes([bytes[0], bytes[1]]);
                if id == 0 {
                    return Err(Error::msg("invalid MQTT packet ID"));
                }
                p += 2;
                Some(id)
            } else {
                None
            };
            Packet::Publish { topic, payload: body[p..].to_vec(), qos, id, retained: header & 1 != 0 }
        }
        4..=7 => {
            let expected = if header >> 4 == 6 { 0x62 } else { header & 0xf0 };
            if header != expected || body.len() != 2 || body == [0, 0] {
                return Err(Error::msg("invalid MQTT publish acknowledgment"));
            }
            let id = u16::from_be_bytes([body[0], body[1]]);
            match header >> 4 {
                4 => Packet::PubAck { id },
                5 => Packet::PubRec { id },
                6 => Packet::PubRel { id },
                _ => Packet::PubComp { id },
            }
        }
        9 => {
            if header != 0x90 || body.len() < 3 || body[2..].iter().any(|code| *code > 2) {
                return Err(Error::msg("broker refused or returned an invalid MQTT subscription acknowledgment"));
            }
            let id = u16::from_be_bytes([body[0], body[1]]);
            if id == 0 {
                return Err(Error::msg("invalid MQTT subscription packet ID"));
            }
            Packet::SubAck { id, granted: body[2..].to_vec() }
        }
        11 => {
            if header != 0xb0 || body.len() != 2 || body == [0, 0] {
                return Err(Error::msg("invalid MQTT unsubscribe acknowledgment"));
            }
            Packet::UnsubAck { id: u16::from_be_bytes([body[0], body[1]]) }
        }
        13 => {
            if header != 0xd0 || !body.is_empty() {
                return Err(Error::msg("invalid MQTT ping response"));
            }
            Packet::PingResp
        }
        _ => Packet::Other,
    }))
}

pub fn connack_text(code: u8) -> &'static str {
    match code {
        1 => "unacceptable protocol version",
        2 => "client id rejected",
        3 => "broker unavailable",
        4 => "bad username or password",
        5 => "not authorized",
        _ => "refused",
    }
}
