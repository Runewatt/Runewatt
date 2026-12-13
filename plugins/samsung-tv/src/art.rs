//! Frame Art Mode protocol, adapted from Easel (SamsungPictures) art.rs/protocol.rs.
//! The TV remains the photo library. No cloud service, native helper or photo storage.
//! Jobs advance on timers: a TV may take 45s to list art or 60s to finish an upload.
use super::*;
use runewatt_plugin_sdk::util::{base64_decode, base64_encode};

/// Each TV's jobs run on their own timer, `frame-art:<address>`.
pub const TIMER: &str = "frame-art";
const MAX_IMAGE: usize = 2 * 1024 * 1024;
const CHUNK: usize = 24 * 1024;
const PHOTOS: &str = "MY-C0002";
const ART_IO: Duration = Duration::from_secs(3);

pub struct Art {
    timer: String,
    serial: u64,
    upload: Option<Upload>,
    job: Option<Job>,
}
struct Upload {
    id: String,
    owner: Option<String>,
    bytes: Vec<u8>,
    size: usize,
    expires: u64,
}
struct Job {
    id: String,
    owner: Option<String>,
    request: Value,
    image: Option<Vec<u8>>,
    socket: Option<WebSocket>,
    phase: Phase,
    deadline: u64,
    result: String,
    error: Option<String>,
    /// What the TV said when the art channel opened, for the TV's pairing state.
    hello: Option<Hello>,
}
enum Phase {
    Open,
    Hello,
    Ready,
    Reply,
    Transfer(Value, u64),
    Upload(TcpConn, usize),
    Download(TcpConn, Vec<u8>),
    Confirm,
    Done,
}

fn decode_json(value: &Value) -> Result<Value> {
    match value.as_str() {
        Some(s) => Ok(runewatt_plugin_sdk::serde_json::from_str(s)?),
        None => Ok(value.clone()),
    }
}

fn request(action: &str, data: &Value) -> Result<Value> {
    let content = || -> Result<&str> {
        let s = data["content_id"].as_str().ok_or("choose an artwork")?;
        if s.is_empty() || s.len() > 256 {
            bail!("invalid artwork id")
        }
        Ok(s)
    };
    Ok(match action {
        "list" => json!({"request":"get_content_list", "category":PHOTOS}),
        "current" => json!({"request":"get_current_artwork"}),
        "status" => json!({"request":"get_artmode_status"}),
        "mode" => {
            json!({"request":"set_artmode_status", "value":if data["on"].as_bool().ok_or("on must be a boolean")? {"on"} else {"off"}})
        }
        "show" => json!({"request":"select_image", "content_id":content()?, "category_id":PHOTOS,"show":true}),
        "thumbnail" => json!({"request":"get_thumbnail", "content_id":content()?}),
        "slideshow" => {
            let minutes = data["minutes"]
                .as_u64()
                .ok_or("minutes must be 0 (stop), 3, 5, 10, 15, 30, 60, 120, 360, 720 or 1440")?;
            if ![0, 3, 5, 10, 15, 30, 60, 120, 360, 720, 1440].contains(&minutes) {
                bail!("unsupported slideshow interval")
            }
            json!({"request":"set_slideshow_status", "category_id":PHOTOS,
                "value":if minutes == 0 {"off".into()} else {minutes.to_string()},
                "type":if data["shuffle"].as_bool().unwrap_or(true) {"shuffleslideshow"} else {"slideshow"}})
        }
        "upload" => {
            // Validate metadata before taking the staged upload out of its buffer.
            let date = data["image_date"].as_str().ok_or("image date required")?;
            if date.len() != 19
                || !date.bytes().enumerate().all(|(i, b)| match i {
                    4 | 7 | 13 | 16 => b == b':',
                    10 => b == b' ',
                    _ => b.is_ascii_digit(),
                })
            {
                bail!("invalid image date")
            }
            json!({"request":"send_image","file_type":"jpg","matte_id":"none","portrait_matte_id":"shadowbox_polar","image_date":date})
        }
        _ => bail!("unknown Frame action"),
    })
}

fn transfer_port(ci: &Value) -> Result<u16> {
    let n = ci["port"].as_u64().or_else(|| ci["port"].as_str()?.parse().ok()).ok_or("TV omitted transfer port")?;
    if !(1024..=65535).contains(&n) {
        bail!("TV supplied an unsafe transfer port")
    }
    Ok(n as u16)
}
fn secured(ci: &Value) -> bool {
    ci["secured"] == true || ci["secured"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("true"))
}
fn matches_reply(value: &Value, id: &str, confirm: bool) -> bool {
    let request_id = value["request_id"].as_str().or_else(|| value["id"].as_str());
    if confirm { value["event"] == "image_added" && request_id.is_none_or(|s| s == id) } else { request_id == Some(id) }
}

fn thumbnail(bytes: &[u8]) -> Result<Option<Value>> {
    if bytes.len() < 4 {
        return Ok(None);
    }
    let len = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
    if len > 16 * 1024 {
        bail!("TV thumbnail header too large")
    }
    if bytes.len() < 4 + len {
        return Ok(None);
    }
    let head: Value = runewatt_plugin_sdk::serde_json::from_slice(&bytes[4..4 + len])?;
    let size = head["fileLength"]
        .as_u64()
        .or_else(|| head["fileLength"].as_str()?.parse().ok())
        .ok_or("missing thumbnail length")?;
    if size == 0 || size > MAX_IMAGE as u64 {
        bail!("TV thumbnail too large")
    }
    if bytes.len() < 4 + len + size as usize {
        return Ok(None);
    }
    let image = &bytes[4 + len..4 + len + size as usize];
    let mime = if image.starts_with(&[255, 216, 255]) {
        "image/jpeg"
    } else if image.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else {
        bail!("unsupported thumbnail format")
    };
    Ok(Some(json!({"mime":mime,"bytes":base64_encode(image)})))
}

impl Art {
    pub fn new(timer: String) -> Self {
        Art { timer, serial: 0, upload: None, job: None }
    }
    pub fn timer(&self) -> &str {
        &self.timer
    }
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !matches!(j.phase, Phase::Done))
    }
    fn id(&mut self) -> String {
        self.serial += 1;
        // UUID-shaped request ids, unique within this plugin instance even in the same millisecond.
        format!(
            "{:08x}-{:04x}-4000-8000-{:012x}",
            (timers::now_ms() >> 16) as u32,
            timers::now_ms() & 65535,
            self.serial
        )
    }
    pub fn call(&mut self, call: &ServiceCall) -> Result<Value> {
        let now = timers::now_ms();
        if self.upload.as_ref().is_some_and(|u| u.expires < now) {
            self.upload = None;
        }
        match call.service.as_str() {
            "art_upload_begin" => {
                if self.busy() || self.upload.as_ref().is_some_and(|u| u.owner != call.user_id) {
                    bail!("another Frame operation is in progress")
                }
                let size = usize::try_from(call.data["size"].as_u64().ok_or("image size required")?)
                    .map_err(|_| "image size exceeds the upload limit")?;
                if !(4..=MAX_IMAGE).contains(&size) {
                    bail!("prepare a JPEG smaller than 2 MiB")
                }
                let id = self.id();
                self.upload = Some(Upload {
                    id: id.clone(),
                    owner: call.user_id.clone(),
                    bytes: Vec::with_capacity(size),
                    size,
                    expires: now + 120_000,
                });
                timers::every(&self.timer, Duration::from_millis(250))?;
                Ok(json!({"upload_id":id}))
            }
            "art_upload_chunk" => {
                let u = self.upload.as_mut().ok_or("upload expired; try again")?;
                if u.owner != call.user_id || call.str("upload_id") != Some(&u.id) {
                    bail!("upload does not belong to this session")
                }
                let encoded = call.str("bytes").ok_or("missing image bytes")?;
                if encoded.len() > CHUNK * 4 / 3 {
                    bail!("image chunk too large")
                }
                let bytes = base64_decode(encoded).ok_or("invalid image encoding")?;
                if call.data["offset"].as_u64() != Some(u.bytes.len() as u64)
                    || bytes.is_empty()
                    || u.bytes.len() + bytes.len() > u.size
                {
                    bail!("invalid image chunk offset or length")
                }
                u.bytes.extend(bytes);
                u.expires = now + 120_000;
                Ok(json!({"offset":u.bytes.len()}))
            }
            "art_job" => {
                let j = self.job.as_ref().ok_or("Frame job expired; refresh the gallery")?;
                if j.owner != call.user_id || call.str("job_id") != Some(&j.id) {
                    bail!("unknown Frame job")
                }
                if let Some(e) = &j.error {
                    return Ok(json!({"status":"error","error":e}));
                }
                if !matches!(j.phase, Phase::Done) {
                    return Ok(json!({"status":"working"}));
                }
                // ASCII-safe base64 result chunks avoid JSON/UTF-8 splitting and host reply limits.
                let offset =
                    usize::try_from(call.data["offset"].as_u64().unwrap_or(0)).map_err(|_| "invalid result offset")?;
                let bytes = j.result.as_bytes();
                if offset > bytes.len() {
                    bail!("invalid result offset")
                }
                let end = (offset + CHUNK).min(bytes.len());
                Ok(json!({"status":"done","bytes":base64_encode(&bytes[offset..end]),"next":end,"total":bytes.len()}))
            }
            "art_request" => {
                if self.busy() {
                    bail!("another Frame operation is in progress")
                }
                let action = call.str("action").ok_or("Frame action required")?;
                let mut request = request(action, &call.data)?;
                let image = if action == "upload" {
                    let u = self.upload.as_ref().ok_or("upload expired; try again")?;
                    if u.owner != call.user_id || call.str("upload_id") != Some(&u.id) {
                        bail!("unknown upload")
                    }
                    if u.bytes.len() != u.size
                        || !u.bytes.starts_with(&[255, 216, 255])
                        || !u.bytes.ends_with(&[255, 217])
                    {
                        bail!("incomplete JPEG upload")
                    }
                    Some(self.upload.take().unwrap().bytes)
                } else {
                    None
                };
                let id = self.id();
                request["id"] = json!(id);
                request["request_id"] = json!(id);
                if action == "upload" || action == "thumbnail" {
                    request["conn_info"] = json!({"d2d_mode":"socket","connection_id":now as u32,"id":id});
                }
                if let Some(bytes) = &image {
                    request["file_size"] = json!(bytes.len());
                }
                self.job = Some(Job {
                    id: id.clone(),
                    owner: call.user_id.clone(),
                    request,
                    image,
                    socket: None,
                    phase: Phase::Open,
                    deadline: now + 15_000,
                    result: String::new(),
                    error: None,
                    hello: None,
                });
                timers::every(&self.timer, Duration::from_millis(250))?;
                Ok(json!({"job_id":id}))
            }
            _ => Err(call.unsupported()),
        }
    }
    /// Advance the job. Returns what the TV said when the art channel opened (a fresh token,
    /// or a refusal) so the TV's pairing state follows it.
    pub fn tick(&mut self, host: &str, token: Option<&str>) -> Result<Option<Hello>> {
        if self.upload.as_ref().is_some_and(|u| u.expires < timers::now_ms()) {
            self.upload = None;
        }
        let mut hello = None;
        if let Some(j) = &mut self.job {
            if !matches!(j.phase, Phase::Done) {
                if let Err(e) = j.step(host, token) {
                    j.error = Some(e.to_string());
                    j.finish(json!({}));
                }
                hello = j.hello.take();
            } else if timers::now_ms() > j.deadline {
                self.job = None;
            }
        }
        if self.job.is_none() && self.upload.is_none() {
            timers::cancel(&self.timer)?;
        }
        Ok(hello)
    }
}

impl Job {
    fn finish(&mut self, data: Value) {
        self.result = data.to_string();
        self.image = None;
        if let Some(mut ws) = self.socket.take() {
            let _ = ws.close();
        }
        self.phase = Phase::Done;
        self.deadline = timers::now_ms() + 120_000;
    }
    fn send(&mut self) -> Result<()> {
        let envelope = json!({"method":"ms.channel.emit","params":{"event":"art_app_request","to":"host","data":self.request.to_string()}});
        self.socket.as_ref().ok_or("art socket closed")?.send_text(&envelope.to_string())?;
        self.phase = Phase::Reply;
        self.deadline = timers::now_ms() + if self.request["request"] == "get_content_list" { 45_000 } else { 10_000 };
        Ok(())
    }
    fn fallback(&mut self) -> Result<bool> {
        if self.request["request"] == "set_slideshow_status" {
            self.request["request"] = json!("set_auto_rotation_status");
            self.send()?;
            return Ok(true);
        }
        Ok(false)
    }
    fn step(&mut self, host: &str, token: Option<&str>) -> Result<()> {
        let now = timers::now_ms();
        if now > self.deadline {
            if matches!(self.phase, Phase::Ready) {
                return self.send();
            }
            if matches!(self.phase, Phase::Reply) && self.fallback()? {
                return Ok(());
            }
            if matches!(self.phase, Phase::Reply)
                && matches!(self.request["request"].as_str(), Some("select_image" | "set_artmode_status"))
            {
                // Some models never acknowledge setters. Report sent, not confirmed.
                self.finish(json!({"confirmed":false}));
                return Ok(());
            }
            bail!(
                "TV did not answer this Art Mode request. Check that the Frame is awake and paired; older firmware may not support it."
            )
        }
        if matches!(self.phase, Phase::Open) {
            let token = token.ok_or("Pair this TV first and accept Runewatt on its screen")?;
            if !token.bytes().all(|b| b.is_ascii_alphanumeric()) {
                bail!("invalid pairing token; pair again")
            }
            let conn = TcpConn::connect_tls(host, 8002, tls(Trust::TrustOnFirstUse).no_hostname(), ART_IO)?;
            let path =
                format!("/api/v2/channels/com.samsung.art-app?name={}&token={token}", base64_encode(NAME.as_bytes()));
            self.socket = Some(WebSocket::handshake(conn, &format!("{host}:8002"), &path, ART_IO)?);
            self.phase = Phase::Hello;
            self.deadline = timers::now_ms() + 15_000;
            return Ok(());
        }
        if let Phase::Upload(conn, offset) = &mut self.phase {
            let bytes = self.image.as_ref().ok_or("missing upload")?;
            let end = (*offset + 64 * 1024).min(bytes.len());
            conn.write(&bytes[*offset..end])?;
            *offset = end;
            if end == bytes.len() {
                self.image = None;
                self.phase = Phase::Confirm; // Drop closes the transfer socket before confirmation.
                self.deadline = timers::now_ms() + 60_000;
            }
            return Ok(());
        }
        if let Phase::Download(conn, buffer) = &mut self.phase {
            buffer.extend(conn.read(64 * 1024, Duration::from_millis(10))?);
            if buffer.len() > MAX_IMAGE + 16 * 1024 + 4 {
                bail!("TV thumbnail transfer too large")
            }
            if let Some(result) = thumbnail(buffer)? {
                self.finish(result);
            }
            return Ok(());
        }
        if let Phase::Transfer(ci, ready_at) = &self.phase {
            if now < *ready_at {
                return Ok(());
            }
            let ci = ci.clone();
            // Never follow a TV-supplied IP: transfers can only connect to the configured TV.
            let port = transfer_port(&ci)?;
            // Easel's tested firmware quirk: get_thumbnail is plain TCP even when
            // conn_info says secured. Uploads honor the TV's negotiated TLS flag.
            let conn = if secured(&ci) && self.request["request"] != "get_thumbnail" {
                TcpConn::connect_tls(host, port, tls(Trust::TrustOnFirstUse).no_hostname(), ART_IO)?
            } else {
                TcpConn::connect(host, port, ART_IO)?
            };
            if let Some(bytes) = &self.image {
                let header = json!({"num":0,"total":1,"fileLength":bytes.len(),"fileName":"dummy","fileType":"jpg","secKey":ci["key"].as_str().unwrap_or(""),"version":"0.0.1"}).to_string();
                let mut bytes = (header.len() as u32).to_be_bytes().to_vec();
                bytes.extend(header.as_bytes());
                conn.write(&bytes)?;
                self.phase = Phase::Upload(conn, 0);
            } else {
                self.phase = Phase::Download(conn, Vec::new());
            }
            self.deadline = timers::now_ms() + 45_000;
            return Ok(());
        }
        // Bound work per timer even when a TV floods unrelated events.
        for _ in 0..8 {
            let Some(message) = self.socket.as_mut().ok_or("art socket closed")?.recv(Duration::from_millis(10))?
            else {
                break;
            };
            let text = match message {
                Message::Text(t) => t,
                Message::Close => bail!("TV closed the Art Mode channel"),
                _ => continue,
            };
            let outer: Value = runewatt_plugin_sdk::serde_json::from_str(&text)?;
            match outer["event"].as_str() {
                Some("ms.channel.unauthorized") => {
                    self.hello = Some(Hello::Refused);
                    bail!("The TV refused Runewatt; {REFUSED}")
                }
                Some("ms.channel.timeOut") => {
                    bail!("The TV didn't let Runewatt in: if it's showing an Allow prompt, press Allow, then try again")
                }
                Some("ms.channel.connect") if matches!(self.phase, Phase::Hello) => {
                    self.hello = on_hello(&Message::Text(text))?;
                    self.phase = Phase::Ready;
                    self.deadline = timers::now_ms() + 1_000;
                }
                Some("ms.channel.ready") if matches!(self.phase, Phase::Ready | Phase::Hello) => self.send()?,
                Some("d2d_service_message") => {
                    let data = decode_json(&outer["data"])?;
                    if !matches_reply(&data, &self.id, matches!(self.phase, Phase::Confirm)) {
                        continue;
                    }
                    if data["event"] == "error" {
                        if self.fallback()? {
                            continue;
                        }
                        bail!(
                            "TV rejected Art Mode request (code {}). This feature may not be supported by its firmware.",
                            data["error_code"]
                        )
                    }
                    if data.get("conn_info").is_some() && matches!(self.phase, Phase::Reply) {
                        let ci = decode_json(&data["conn_info"])?;
                        transfer_port(&ci)?;
                        let delay = if secured(&ci) { 1_000 } else { 0 };
                        self.phase = Phase::Transfer(ci, timers::now_ms() + delay);
                        self.deadline = timers::now_ms() + 20_000;
                    } else if self.request["request"] == "get_content_list" {
                        let list = decode_json(&data["content_list"])?;
                        if !list.is_array() || list.to_string().len() > MAX_IMAGE {
                            bail!("invalid or oversized TV photo list")
                        }
                        self.finish(json!({"items":list}));
                    } else {
                        self.finish(data);
                    }
                    if matches!(self.phase, Phase::Done) {
                        break;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumbnail_waits_for_complete_frame_and_rejects_unbounded_allocations() {
        let image = [255u8, 216, 255, 0, 255, 217];
        let header = json!({"fileLength": image.len().to_string(), "num":0,"total":1}).to_string();
        let mut frame = (header.len() as u32).to_be_bytes().to_vec();
        frame.extend(header.as_bytes());
        frame.extend(image);
        for len in 0..frame.len() {
            assert!(thumbnail(&frame[..len]).unwrap().is_none());
        }
        let result = thumbnail(&frame).unwrap().unwrap();
        assert_eq!(result["mime"], "image/jpeg");
        assert_eq!(base64_decode(result["bytes"].as_str().unwrap()).unwrap(), image);
        assert!(thumbnail(&u32::MAX.to_be_bytes()).is_err());
        let header = json!({"fileLength":u64::MAX}).to_string();
        let mut frame = (header.len() as u32).to_be_bytes().to_vec();
        frame.extend(header.as_bytes());
        assert!(thumbnail(&frame).is_err());
    }
    #[test]
    fn samsung_requests_and_firmware_reply_variants() {
        assert!(request("upload", &json!({})).is_err());
        assert!(request("upload", &json!({"image_date":"                   "})).is_err());
        assert!(request("upload", &json!({"image_date":"2026:12:03 12:34:56"})).is_ok());
        assert_eq!(
            request("show", &json!({"content_id":"MY_F42"})).unwrap(),
            json!({"request":"select_image","content_id":"MY_F42","category_id":PHOTOS,"show":true})
        );
        assert_eq!(request("slideshow", &json!({"minutes":0})).unwrap()["value"], "off");
        assert!(request("slideshow", &json!({"minutes":1})).is_err());
        assert_eq!(decode_json(&json!("{\"port\":54321}")).unwrap()["port"], 54321);
        assert!(matches_reply(&json!({"event":"image_added"}), "job", true));
        assert!(!matches_reply(&json!({"event":"image_added","request_id":"other"}), "job", true));
        assert!(!matches_reply(&json!({"event":"artmode_status"}), "job", false));
    }
    #[test]
    fn transfer_port_is_bounded_even_when_tv_sends_strings() {
        assert_eq!(transfer_port(&json!({"port":"54321"})).unwrap(), 54321);
        for port in [0, 22, 443, 1023, 65536, u64::MAX] {
            assert!(transfer_port(&json!({"port":port})).is_err());
        }
    }
}
