use runewatt_plugin_sdk::{
    lan::{self, TcpConn, TlsExt, Trust},
    prelude::*,
    serde_json,
    ws::{Message, WebSocket},
};
use std::time::Instant;
use xtool_protocol::{
    peripheral::Kind,
    rpc::{self, Incoming, ReadPath},
    status, wire,
};

pub const IO: Duration = Duration::from_secs(3);
pub fn protocol<T>(r: xtool_protocol::Result<T>) -> Result<T> {
    r.map_err(|e| Error::msg(e.to_string()))
}

pub fn host(text: &str) -> Result<String> {
    let value = text.trim();
    if value.len() > 253
        || value.is_empty()
        || value.contains(['/', '@', '?', '#', '\\'])
        || value.chars().any(char::is_whitespace)
    {
        bail!("Enter the cutter's local IP address or hostname, without a port or URL");
    }
    let bare = value.trim_start_matches('[').trim_end_matches(']');
    if bare.parse::<std::net::Ipv6Addr>().is_ok() {
        return Ok(bare.to_string());
    }
    if !value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
        bail!("Enter the cutter's local IP address or hostname, without a port or URL");
    }
    Ok(value.to_ascii_lowercase())
}

pub fn authority(host: &str) -> String {
    if host.contains(':') { format!("[{host}]") } else { host.into() }
}

pub fn rest(host: &str, path: &str) -> Result<Value> {
    let response =
        Request::get(format!("http://{}:8080{path}", authority(host))).timeout(IO).send_lan(Trust::PublicRoots)?;
    if !response.ok() {
        bail!("xTool HTTP request failed ({})", response.status);
    }
    if response.body.len() > wire::MAX_PAYLOAD {
        bail!("xTool response exceeds the size limit");
    }
    let value: Value = response.json().map_err(|_| Error::msg("xTool returned invalid JSON"))?;
    Ok(protocol(status::rest_body(&value))?.clone())
}

pub fn rest_peripheral(host: &str, kind: Kind) -> Result<Option<Value>> {
    let path = kind.legacy_path().ok_or("Unsupported xTool peripheral route")?;
    let response =
        Request::get(format!("http://{}:8080{path}", authority(host))).timeout(IO).send_lan(Trust::PublicRoots)?;
    if matches!(response.status, 404 | 501) {
        return Ok(None);
    }
    if matches!(response.status, 401 | 403) {
        bail!("xTool needs pairing again");
    }
    if !response.ok() {
        bail!("xTool peripheral request failed ({})", response.status);
    }
    if response.body.len() > wire::MAX_PAYLOAD {
        bail!("xTool peripheral response exceeds the size limit");
    }
    let value: Value = response.json().map_err(|_| Error::msg("xTool returned invalid peripheral JSON"))?;
    if matches!(value["code"].as_i64(), Some(-3 | -2 | 1 | 10 | 404)) {
        return Ok(None);
    }
    if matches!(value["code"].as_i64(), Some(401 | 403 | 406)) {
        bail!("xTool needs pairing again");
    }
    Ok(Some(protocol(status::rest_body(&value))?.clone()))
}

/// Original P2 push channel. A successful HTTP identity read is required before opening it.
pub struct Legacy {
    socket: WebSocket,
    pub pushes: Vec<Value>,
    last_rx: u64,
    last_ping: u64,
}
impl Legacy {
    pub fn connect(host: &str) -> Result<Self> {
        let conn = TcpConn::connect(host, 8081, IO)?;
        let socket = WebSocket::handshake_with_limit(
            conn,
            &format!("{}:8081", authority(host)),
            "/",
            IO,
            wire::MAX_PAYLOAD + 10,
        )?;
        socket.send_text("ping")?;
        Ok(Self { socket, pushes: vec![], last_rx: timers::now_ms(), last_ping: timers::now_ms() })
    }
    pub fn tick(&mut self) -> Result<()> {
        for _ in 0..64 {
            let Some(message) = self.socket.recv(Duration::ZERO)? else {
                break;
            };
            let value = match message {
                Message::Binary(bytes) => protocol(wire::legacy_push(&bytes))?,
                Message::Text(text) => {
                    let value: Value =
                        serde_json::from_str(&text).map_err(|_| Error::msg("xTool returned invalid push JSON"))?;
                    if !value.is_object() {
                        bail!("xTool returned an invalid push message");
                    }
                    Some(value)
                }
                Message::Close => bail!("xTool live updates disconnected"),
            };
            self.last_rx = timers::now_ms();
            if let Some(value) = value {
                let url = match value["module"].as_str() {
                    Some("STATUS_CONTROLLER") => "/work/mode",
                    Some("GAP") => "/gap/status",
                    Some("DRAWER") => "/drawer/status",
                    _ if xtool_protocol::alarm::push("/legacy/alarm", &value).is_some() => "/legacy/alarm",
                    _ => continue,
                };
                if self.pushes.len() >= 128 {
                    bail!("xTool sent too many pending live updates");
                }
                self.pushes.push(json!({"url":url,"data":value}));
            }
        }
        let now = timers::now_ms();
        if now.saturating_sub(self.last_rx) >= 11_000 {
            bail!("xTool live updates stopped answering");
        }
        if now.saturating_sub(self.last_ping) >= 3000 {
            self.socket.send_text("ping")?;
            self.last_ping = now;
        }
        Ok(())
    }
}

pub struct V2 {
    socket: WebSocket,
    decoder: wire::Decoder,
    next_id: u16,
    pub session: Option<String>,
    pub pushes: Vec<Value>,
    pub last_rx: u64,
    last_ping: u64,
}

impl V2 {
    pub fn connect(host: &str) -> Result<Self> {
        let conn = TcpConn::connect_tls(host, 28900, lan::tls(Trust::TrustOnFirstUse).no_hostname(), IO)?;
        let socket = WebSocket::handshake_with_limit(
            conn,
            &format!("{}:28900", authority(host)),
            &format!("/websocket?id={}&function=instruction", timers::now_ms()),
            IO,
            128 * 1024,
        )?;
        Ok(Self {
            socket,
            decoder: Default::default(),
            next_id: 1,
            session: None,
            pushes: vec![],
            last_rx: timers::now_ms(),
            last_ping: timers::now_ms(),
        })
    }

    pub fn id(&mut self) -> u16 {
        let id = self.next_id;
        self.next_id = if id >= 65499 { 1 } else { id + 1 };
        id
    }

    fn send(&self, value: &Value) -> Result<()> {
        self.socket.send_binary(&protocol(wire::encode(value))?)
    }

    fn receive(&mut self, wait: Duration) -> Result<(Vec<Incoming>, bool)> {
        let Some(message) = self.socket.recv(wait)? else {
            return Ok((vec![], false));
        };
        let Message::Binary(bytes) = message else {
            bail!("xTool instruction connection closed or returned a non-binary message");
        };
        let batch = protocol(self.decoder.feed(&bytes))?;
        let mut responses = vec![];
        for value in batch.messages {
            let incoming = protocol(rpc::incoming(value))?;
            self.last_rx = timers::now_ms();
            match incoming {
                Incoming::Push(value) => {
                    if self.pushes.len() >= 128 {
                        bail!("xTool sent too many pending updates");
                    }
                    self.pushes.push(value);
                }
                response => responses.push(response),
            }
        }
        Ok((responses, true))
    }

    pub fn request(&mut self, value: Value) -> Result<(i64, Value)> {
        let expected = value["transactionId"].as_u64().ok_or("Missing xTool transaction ID")?;
        self.send(&value)?;
        let deadline = Instant::now() + IO;
        for _ in 0..128 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            for response in self.receive(remaining)?.0 {
                if let Incoming::Response { id, code, data } = response
                    && u64::from(id) == expected
                {
                    return Ok((code, data));
                }
            }
        }
        bail!("xTool did not answer the monitoring request");
    }

    pub fn read(&mut self, path: ReadPath) -> Result<Value> {
        let id = self.id();
        let request = protocol(rpc::read(path, id, timers::now_ms(), self.session.as_deref()))?;
        let (code, data) = self.request(request)?;
        if matches!(code, 401 | 403 | 406) {
            bail!("xTool needs pairing again");
        }
        if code != 0 {
            bail!("xTool monitoring request failed ({code})");
        }
        Ok(data)
    }

    pub fn peripheral(&mut self, kind: Kind) -> Result<Option<Value>> {
        let id = self.id();
        let request = protocol(rpc::peripheral(kind, id, timers::now_ms(), self.session.as_deref()))?;
        let (code, data) = self.request(request)?;
        if matches!(code, 401 | 403 | 406) {
            bail!("xTool needs pairing again");
        }
        if matches!(code, -3 | -2 | 1 | 10 | 404) {
            return Ok(None);
        }
        if code != 0 {
            bail!("xTool peripheral request failed ({code})");
        }
        Ok(Some(data))
    }

    pub fn heartbeat(&mut self) -> Result<()> {
        let now = timers::now_ms();
        for _ in 0..16 {
            // Several queued frames can arrive in the same millisecond. The
            // wall clock cannot tell whether a read consumed another frame.
            if !self.receive(Duration::ZERO)?.1 {
                break;
            }
        }
        if now.saturating_sub(self.last_rx) > 11_000 {
            bail!("xTool stopped answering");
        }
        if now.saturating_sub(self.last_ping) >= 3000 {
            self.send(&protocol(rpc::ping(now, self.session.as_deref()))?)?;
            self.last_ping = now;
        }
        Ok(())
    }
}
