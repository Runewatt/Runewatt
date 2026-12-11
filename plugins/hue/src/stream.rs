//! Bounded HTTP/1.1 + SSE reader over a host-owned, pinned TLS connection.
use super::*;
use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, tls};

const MAX_EVENT: usize = 256 * 1024;

#[derive(Default)]
struct Lines {
    line: Vec<u8>,
    data: String,
    event: String,
    skip_lf: bool,
    started: bool,
}
impl Lines {
    fn feed(&mut self, bytes: &[u8], messages: &mut Vec<String>) -> Result<()> {
        for &b in bytes {
            if self.skip_lf {
                self.skip_lf = false;
                if b == b'\n' {
                    continue;
                }
            }
            if b == b'\r' || b == b'\n' {
                self.skip_lf = b == b'\r';
                let raw = std::mem::take(&mut self.line);
                let line =
                    std::str::from_utf8(&raw).map_err(|_| Error::invalid("Hue sent invalid event-stream UTF-8"))?;
                let line = if !self.started { line.trim_start_matches('\u{feff}') } else { line };
                self.started = true;
                if line.is_empty() {
                    if !self.data.is_empty() && (self.event.is_empty() || self.event == "message") {
                        if messages.len() >= 64 {
                            bail!("Hue event batch exceeds 64 messages");
                        }
                        self.data.pop();
                        messages.push(std::mem::take(&mut self.data));
                    }
                    self.data.clear();
                    self.event.clear();
                } else if let Some((field, value)) = line.split_once(':') {
                    let value = value.strip_prefix(' ').unwrap_or(value);
                    match field {
                        "data" => {
                            if self.data.len() + value.len() + 1 > MAX_EVENT {
                                bail!("Hue event exceeds 256 KiB");
                            }
                            self.data.push_str(value);
                            self.data.push('\n');
                        }
                        "event" => {
                            if value.len() > 128 {
                                bail!("Hue event type is too long");
                            }
                            self.event = value.into();
                        }
                        _ => {} // Comments, id and retry are not replay/resume instructions.
                    }
                }
            } else {
                if self.line.len() >= MAX_EVENT {
                    bail!("Hue event line exceeds 256 KiB");
                }
                self.line.push(b);
            }
        }
        Ok(())
    }
}

enum Chunk {
    Size,
    Data(usize),
    End,
}
pub struct Stream {
    conn: TcpConn,
    wire: Vec<u8>,
    chunk: Option<Chunk>,
    lines: Lines,
    pub opened: u64,
    last_byte: u64,
    ended: bool,
}
impl Stream {
    pub fn is_quiet(&self) -> bool {
        timers::now_ms().saturating_sub(self.last_byte) >= 90_000
    }

    pub fn open(host: &str, key: &str) -> Result<Self> {
        let url = url::Url::parse(&format!("https://{host}/")).map_err(|_| Error::invalid("Invalid bridge address"))?;
        let conn = TcpConn::connect_tls(
            url.host_str().unwrap().trim_matches(['[', ']']),
            url.port_or_known_default().unwrap_or(443),
            tls(Trust::TrustOnFirstUse).no_hostname(),
            Duration::from_secs(2),
        )?;
        // Both values have been validated by init/resolve_host. Never resume a stream:
        // old button presses must not trigger automations after reconnection.
        conn.write(format!("GET /eventstream/clip/v2 HTTP/1.1\r\nHost: {host}\r\nhue-application-key: {key}\r\nAccept: text/event-stream\r\nAccept-Encoding: identity\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n").as_bytes())?;
        let head = conn.read_until(b"\r\n\r\n", 16 * 1024, Duration::from_secs(2))?;
        let head = std::str::from_utf8(&head).map_err(|_| Error::invalid("Invalid Hue stream response"))?;
        let mut lines = head.split("\r\n");
        let mut status = lines.next().unwrap_or("").split_whitespace();
        if !matches!(status.next(), Some("HTTP/1.1" | "HTTP/1.0")) || status.next() != Some("200") {
            bail!("Hue event stream was refused. Check pairing, stream permission and bridge availability");
        }
        let mut headers = BTreeMap::new();
        for line in lines.filter(|l| !l.is_empty()) {
            let (name, value) = line.split_once(':').ok_or("Invalid Hue stream header")?;
            let name = name.to_ascii_lowercase();
            if name.trim() != name || headers.insert(name, value.trim().to_ascii_lowercase()).is_some() {
                bail!("Duplicate or malformed Hue stream header");
            }
        }
        if headers.get("content-type").and_then(|s| s.split(';').next()) != Some("text/event-stream") {
            bail!("Hue did not return an event stream");
        }
        if headers.get("content-encoding").is_some_and(|v| v != "identity") || headers.contains_key("content-length") {
            bail!("Unsupported Hue event stream encoding");
        }
        let chunk = match headers.get("transfer-encoding").map(String::as_str) {
            None => None,
            Some("chunked") => Some(Chunk::Size),
            _ => {
                bail!("Unsupported Hue event stream transfer encoding");
            }
        };
        let now = timers::now_ms();
        Ok(Self { conn, wire: vec![], chunk, lines: Lines::default(), opened: now, last_byte: now, ended: false })
    }
    pub fn read(&mut self) -> Result<Vec<String>> {
        if self.ended {
            bail!("Hue event stream ended");
        }
        let mut messages = Vec::new();
        // Bound work and queued bytes per callback; no blocking wait for an entire event.
        for _ in 0..4 {
            let bytes = match self.conn.read(8192, Duration::from_millis(1)) {
                Ok(bytes) => bytes,
                Err(_) if !messages.is_empty() => {
                    self.ended = true;
                    return Ok(messages);
                }
                Err(e) => return Err(e),
            };
            if bytes.is_empty() {
                break;
            }
            self.last_byte = timers::now_ms();
            if self.chunk.is_none() {
                self.lines.feed(&bytes, &mut messages)?;
                continue;
            }
            self.wire.extend(bytes);
            loop {
                match self.chunk.as_ref().unwrap() {
                    Chunk::Size => {
                        let Some(end) = self.wire.windows(2).position(|w| w == b"\r\n") else {
                            if self.wire.len() > 128 {
                                bail!("Hue chunk header is too long");
                            }
                            break;
                        };
                        if end > 128 {
                            bail!("Hue chunk header is too long");
                        }
                        let header =
                            std::str::from_utf8(&self.wire[..end]).map_err(|_| Error::invalid("Invalid Hue chunk"))?;
                        let size = header.split(';').next().unwrap_or("");
                        if size.is_empty() || !size.bytes().all(|b| b.is_ascii_hexdigit()) {
                            bail!("Invalid Hue chunk size");
                        }
                        let size =
                            usize::from_str_radix(size, 16).map_err(|_| Error::invalid("Invalid Hue chunk size"))?;
                        if size == 0 {
                            if !messages.is_empty() {
                                self.ended = true;
                                self.wire.clear();
                                return Ok(messages);
                            }
                            bail!("Hue event stream ended");
                        }
                        if size > 1024 * 1024 {
                            bail!("Hue stream chunk exceeds 1 MiB");
                        }
                        self.wire.drain(..end + 2);
                        self.chunk = Some(Chunk::Data(size));
                    }
                    Chunk::Data(left) => {
                        let n = (*left).min(self.wire.len());
                        if n == 0 {
                            break;
                        }
                        self.lines.feed(&self.wire[..n], &mut messages)?;
                        let left = left - n;
                        self.wire.drain(..n);
                        self.chunk = Some(if left == 0 { Chunk::End } else { Chunk::Data(left) });
                    }
                    Chunk::End => {
                        if self.wire.len() < 2 {
                            break;
                        }
                        if &self.wire[..2] != b"\r\n" {
                            bail!("Invalid Hue chunk terminator");
                        }
                        self.wire.drain(..2);
                        self.chunk = Some(Chunk::Size);
                    }
                }
            }
        }
        Ok(messages)
    }
}
