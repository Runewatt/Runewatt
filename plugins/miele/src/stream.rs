//! WHATWG SSE framing on the bounded host-owned HTTP body stream.
use runewatt_plugin_sdk::http_stream::Response;
use runewatt_plugin_sdk::prelude::*;
const MAX_EVENT: usize = 256 * 1024;
#[derive(Default)]
pub struct Parser {
    line: Vec<u8>,
    data: String,
    kind: String,
    skip_lf: bool,
    started: bool,
}
impl Parser {
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<(String, String)>> {
        let mut out = vec![];
        for &byte in bytes {
            if self.skip_lf {
                self.skip_lf = false;
                if byte == b'\n' {
                    continue;
                }
            }
            if matches!(byte, b'\r' | b'\n') {
                self.skip_lf = byte == b'\r';
                let raw = std::mem::take(&mut self.line);
                let line = std::str::from_utf8(&raw).map_err(|_| Error::msg("Invalid Miele event encoding"))?;
                let line = if self.started { line } else { line.trim_start_matches('\u{feff}') };
                self.started = true;
                if line.is_empty() {
                    if !self.data.is_empty() {
                        if out.len() >= 64 {
                            bail!("Miele event batch exceeds its limit");
                        }
                        self.data.pop();
                        out.push((std::mem::take(&mut self.kind), std::mem::take(&mut self.data)));
                    }
                    self.kind.clear();
                } else if !line.starts_with(':') {
                    let (field, value) = line.split_once(':').unwrap_or((line, ""));
                    let value = value.strip_prefix(' ').unwrap_or(value);
                    match field {
                        "data" => {
                            if self.data.len() + value.len() + 1 > MAX_EVENT {
                                bail!("Miele event exceeds its limit");
                            }
                            self.data.push_str(value);
                            self.data.push('\n');
                        }
                        "event" => {
                            if value.len() > 128 {
                                bail!("Miele event type exceeds its limit");
                            }
                            self.kind = value.into();
                        }
                        _ => {} // Never replay Last-Event-ID across a new subscription.
                    }
                }
            } else {
                if self.line.len() >= MAX_EVENT {
                    bail!("Miele event line exceeds its limit");
                }
                self.line.push(byte);
            }
        }
        Ok(out)
    }
}
pub struct Stream {
    pub response: Response,
    pub parser: Parser,
    pub heartbeat: u64,
    pub first: std::collections::BTreeSet<String>,
}
