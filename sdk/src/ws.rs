//! Minimal RFC 6455 WebSocket client over a runewatt:lan `TcpConn` (plain or
//! TLS). Text/binary messages, fragmentation, ping/pong and close. Client
//! frames are masked as the RFC requires.

use crate::lan::TcpConn;
use crate::util::base64_encode;
use crate::{Error, Result, bail};
use sha1::{Digest, Sha1};
use std::time::{Duration, Instant};

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    Close,
}

pub struct WebSocket {
    conn: TcpConn,
    buf: Vec<u8>,
    partial: Option<(u8, Vec<u8>)>,
    closed: bool,
    max_message: usize,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
    Ok(b)
}

/// An extra upgrade header: a token name that isn't one the handshake sets itself, and a
/// value without control characters (so it can't split the request).
fn valid_header(name: &str, value: &str) -> bool {
    const OWN: [&str; 6] =
        ["host", "upgrade", "connection", "sec-websocket-key", "sec-websocket-version", "content-length"];
    !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        && !OWN.iter().any(|o| o.eq_ignore_ascii_case(name))
        && !value.chars().any(|c| c.is_control() && c != '\t')
}

impl WebSocket {
    /// Perform the HTTP upgrade on an already-connected socket.
    pub fn handshake(conn: TcpConn, host: &str, path: &str, timeout: Duration) -> Result<Self> {
        Self::handshake_with_limit(conn, host, path, timeout, 4 * 1024 * 1024)
    }

    /// Limit individual frames and complete reassembled messages before allocating their payload.
    pub fn handshake_with_limit(
        conn: TcpConn,
        host: &str,
        path: &str,
        timeout: Duration,
        max_message: usize,
    ) -> Result<Self> {
        Self::handshake_with_headers(conn, host, path, &[], timeout, max_message)
    }

    /// [`handshake_with_limit`](Self::handshake_with_limit) that also sends `headers` with the
    /// upgrade request, such as an API key the server wants (`X-API-Key`). Names must be HTTP
    /// tokens, values must not contain line breaks, and the handshake's own headers can't be
    /// replaced.
    pub fn handshake_with_headers(
        conn: TcpConn,
        host: &str,
        path: &str,
        headers: &[(&str, &str)],
        timeout: Duration,
        max_message: usize,
    ) -> Result<Self> {
        if max_message == 0 || max_message > 16 * 1024 * 1024 {
            bail!("websocket message limit must be between 1 byte and 16 MiB");
        }
        if host.contains(['\r', '\n']) || path.contains(['\r', '\n']) {
            bail!("invalid websocket address");
        }
        let mut extra = String::new();
        for (name, value) in headers {
            if !valid_header(name, value) {
                bail!("invalid websocket request header");
            }
            extra.push_str(&format!("{name}: {value}\r\n"));
        }
        let key = base64_encode(&random::<16>()?);
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n{extra}\r\n"
        );
        conn.write(req.as_bytes())?;
        let head = conn.read_until(b"\r\n\r\n", 16 * 1024, timeout)?;
        let head = String::from_utf8_lossy(&head);
        let status = head.lines().next().unwrap_or("");
        if !status.contains(" 101") {
            bail!("websocket upgrade refused: {status}");
        }
        let want = base64_encode(&Sha1::digest(format!("{key}{GUID}").as_bytes()));
        let got = head.lines().find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.trim().eq_ignore_ascii_case("sec-websocket-accept"))
                .map(|(_, v)| v.trim().to_string())
        });
        if got.as_deref() != Some(want.as_str()) {
            bail!("websocket upgrade had a bad Sec-WebSocket-Accept");
        }
        Ok(Self { conn, buf: vec![], partial: None, closed: false, max_message })
    }

    fn send_frame(&self, opcode: u8, payload: &[u8]) -> Result<()> {
        if self.closed || payload.len() > self.max_message {
            bail!("websocket closed or outgoing message exceeds limit");
        }
        let mut f = vec![0x80 | opcode];
        match payload.len() {
            n if n < 126 => f.push(0x80 | n as u8),
            n if n <= 0xffff => {
                f.push(0x80 | 126);
                f.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                f.push(0x80 | 127);
                f.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        let mask = random::<4>()?;
        f.extend_from_slice(&mask);
        f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.conn.write(&f)
    }

    pub fn send_text(&self, s: &str) -> Result<()> {
        self.send_frame(0x1, s.as_bytes())
    }

    pub fn send_binary(&self, bytes: &[u8]) -> Result<()> {
        self.send_frame(0x2, bytes)
    }

    pub fn close(&mut self) -> Result<()> {
        if !self.closed {
            self.send_frame(0x8, &1000u16.to_be_bytes())?;
            self.closed = true;
        }
        Ok(())
    }

    /// Parse one frame from the buffer: (fin, opcode, payload).
    fn take_frame(&mut self) -> Result<Option<(bool, u8, Vec<u8>)>> {
        let b = &self.buf;
        if b.len() < 2 {
            return Ok(None);
        }
        let (fin, op, masked) = (b[0] & 0x80 != 0, b[0] & 0x0f, b[1] & 0x80 != 0);
        let (len, mut i) = match b[1] & 0x7f {
            126 if b.len() >= 4 => (u16::from_be_bytes([b[2], b[3]]) as usize, 4),
            127 if b.len() >= 10 => (
                usize::try_from(u64::from_be_bytes(b[2..10].try_into().unwrap()))
                    .map_err(|_| Error::msg("websocket frame exceeds limit"))?,
                10,
            ),
            126 | 127 => return Ok(None),
            n => (n as usize, 2),
        };
        if len > self.max_message || (op >= 8 && (!fin || len > 125)) || b[0] & 0x70 != 0 {
            bail!("invalid or oversized websocket frame");
        }
        let mask = if masked {
            if b.len() < i + 4 {
                return Ok(None);
            }
            let m = [b[i], b[i + 1], b[i + 2], b[i + 3]];
            i += 4;
            Some(m)
        } else {
            None
        };
        if b.len() < i + len {
            return Ok(None);
        }
        let mut payload = b[i..i + len].to_vec();
        if let Some(m) = mask {
            payload.iter_mut().enumerate().for_each(|(j, x)| *x ^= m[j % 4]);
        }
        self.buf.drain(..i + len);
        Ok(Some((fin, op, payload)))
    }

    /// Next message, or None if nothing complete arrived within `timeout`.
    pub fn recv(&mut self, timeout: Duration) -> Result<Option<Message>> {
        if self.closed {
            return Ok(Some(Message::Close));
        }
        let deadline = Instant::now() + timeout;
        let mut frames = 0;
        loop {
            while let Some((fin, op, payload)) = self.take_frame()? {
                frames += 1;
                match op {
                    0x9 => self.send_frame(0xA, &payload)?,
                    0xA => {}
                    0x8 => {
                        self.closed = true;
                        return Ok(Some(Message::Close));
                    }
                    0x0 => {
                        let Some((first, mut data)) = self.partial.take() else {
                            bail!("unexpected continuation frame")
                        };
                        if payload.len() > self.max_message.saturating_sub(data.len()) {
                            bail!("websocket fragmented message exceeds limit");
                        }
                        data.extend(payload);
                        if fin {
                            return Ok(Some(Self::message(first, data)?));
                        }
                        self.partial = Some((first, data));
                    }
                    0x1 | 0x2 if self.partial.is_some() => bail!("new websocket message before continuation ended"),
                    0x1 | 0x2 if fin => return Ok(Some(Self::message(op, payload)?)),
                    0x1 | 0x2 => self.partial = Some((op, payload)),
                    other => bail!("unknown websocket opcode {other}"),
                }
                if frames >= 128 || (!timeout.is_zero() && Instant::now() >= deadline) {
                    return Ok(None);
                }
            }
            // Control frames and fragments share one timeout; they must not restart it.
            let remaining = deadline.saturating_duration_since(Instant::now());
            if !timeout.is_zero() && remaining.is_zero() {
                return Ok(None);
            }
            let room = (self.max_message + 14).saturating_sub(self.buf.len());
            if room == 0 {
                bail!("websocket receive buffer exceeds limit");
            }
            let chunk = self.conn.read(room.min(64 * 1024) as u32, remaining)?;
            if chunk.is_empty() {
                return Ok(None);
            }
            self.buf.extend(chunk);
        }
    }

    fn message(op: u8, data: Vec<u8>) -> Result<Message> {
        Ok(if op == 0x1 { Message::Text(String::from_utf8(data)?) } else { Message::Binary(data) })
    }
}
