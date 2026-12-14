//! Server half of RFC 6455 for fake devices: the HTTP upgrade, unmasked
//! server frames, and masked client frames (an unmasked one is a protocol error).

use sha1::{Digest, Sha1};

pub fn b64(d: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Ok((path, 101 response)) or Err(error response).
pub type Upgrade = Result<(String, Vec<u8>), Vec<u8>>;

/// If `buf` holds a complete upgrade request, consume it and answer it.
pub fn upgrade(buf: &mut Vec<u8>) -> Option<Upgrade> {
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    buf.drain(..end + 4);
    let path = head.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
    let key = head.lines().find_map(|l| {
        l.split_once(':')
            .filter(|(k, _)| k.trim().eq_ignore_ascii_case("sec-websocket-key"))
            .map(|(_, v)| v.trim().to_string())
    });
    let Some(key) = key else {
        return Some(Err(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n".to_vec()));
    };
    let accept = b64(&Sha1::digest(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes()));
    Some(Ok((
        path,
        format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n")
            .into_bytes(),
    )))
}

pub fn text_frame(text: &str) -> Vec<u8> {
    frame(0x81, text.as_bytes())
}

pub fn binary_frame(data: &[u8]) -> Vec<u8> {
    frame(0x82, data)
}

/// One unmasked, final server frame: `first` is the FIN bit and opcode.
fn frame(first: u8, p: &[u8]) -> Vec<u8> {
    let mut f = vec![first];
    match p.len() {
        n if n < 126 => f.push(n as u8),
        n if n <= 0xffff => {
            f.push(126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            f.push(127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    f.extend_from_slice(p);
    f
}

/// Take complete client frames off `buf`. `None` = an unmasked frame (close the connection).
pub fn client_frames(buf: &mut Vec<u8>) -> Option<Vec<(u8, Vec<u8>)>> {
    let mut out = vec![];
    loop {
        let b = &*buf;
        if b.len() < 2 {
            break;
        }
        if b[1] & 0x80 == 0 {
            return None;
        }
        let op = b[0] & 0x0f;
        let (len, mut i) = match b[1] & 0x7f {
            126 if b.len() >= 4 => (u16::from_be_bytes([b[2], b[3]]) as usize, 4),
            127 if b.len() >= 10 => (u64::from_be_bytes(b[2..10].try_into().unwrap()) as usize, 10),
            126 | 127 => break,
            n => (n as usize, 2),
        };
        if b.len() < i + 4 + len {
            break;
        }
        let mask = [b[i], b[i + 1], b[i + 2], b[i + 3]];
        i += 4;
        let payload: Vec<u8> = b[i..i + len].iter().enumerate().map(|(j, x)| x ^ mask[j % 4]).collect();
        buf.drain(..i + len);
        out.push((op, payload));
    }
    Some(out)
}
