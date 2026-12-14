//! A simulated Google Cast device: CASTV2 on TLS port 8009 (it refuses plain TCP). Messages
//! are a 4-byte big-endian length and a protobuf `CastMessage` with a JSON payload, decoded
//! and encoded here independently of the plugin. It keeps virtual connections (a message to
//! an app's transport is ignored until the sender `CONNECT`s to it), answers heartbeat
//! `PING`s, the receiver namespace (`GET_STATUS`, `SET_VOLUME`, `LAUNCH`, `STOP`) and the
//! media namespace of the Default Media Receiver (`GET_STATUS`, `LOAD`, `PLAY`, `PAUSE`,
//! `STOP`, `SEEK`), and sends status changes to every connection that listens.

use runewatt_lan::{ConnInfo, FakeNet, FakeTcpSession, MdnsService};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 8009;
pub const MDNS: &str = "_googlecast._tcp.local.";
pub const DEFAULT_MEDIA_RECEIVER: &str = "CC1AD845";
pub const BACKDROP: &str = "E8C28D3C";
pub const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
pub const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
pub const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
pub const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
const RECEIVER: &str = "receiver-0";

/// What the media session plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    pub session_id: i64,
    /// `PLAYING`, `PAUSED` or `BUFFERING`.
    pub state: String,
    pub position: f64,
    pub content_id: String,
    pub content_type: String,
    pub stream_type: String,
    pub metadata: Value,
    pub duration: Option<f64>,
}

/// The app running on the device.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub app_id: String,
    pub name: String,
    pub session_id: String,
    pub transport_id: String,
    /// Speaks the media namespace.
    pub media_ns: bool,
    pub media: Option<Media>,
}

impl App {
    pub fn new(app_id: &str, name: &str, n: u32) -> App {
        App {
            app_id: app_id.into(),
            name: name.into(),
            session_id: format!("session-{n}"),
            transport_id: format!("web-{n}"),
            media_ns: app_id != BACKDROP,
            media: None,
        }
    }
}

/// A LOAD the device received: (contentId, contentType, streamType, title).
pub type Load = (String, String, String, Option<String>);

pub struct State {
    pub level: f64,
    pub muted: bool,
    /// `attenuation`, or `fixed` for a device whose volume is set on the TV or amplifier.
    pub control: String,
    pub app: Option<App>,
    /// Hangs up and refuses connections.
    pub offline: bool,
    /// Messages sent to everyone listening to `source`: (source, namespace, payload).
    pub pushes: Vec<(String, String, Value)>,
    /// Every JSON message received: (destination, namespace, payload).
    pub received: Vec<(String, String, Value)>,
    pub loads: Vec<Load>,
    pub connections: u32,
    next: u32,
}

impl State {
    fn receiver_status(&self, request_id: i64) -> Value {
        let mut status = json!({
            "volume": { "level": self.level, "muted": self.muted, "controlType": self.control, "stepInterval": 0.05 },
        });
        if let Some(a) = &self.app {
            let mut namespaces = vec![json!({ "name": "urn:x-cast:com.google.cast.debugoverlay" })];
            if a.media_ns {
                namespaces.push(json!({ "name": NS_MEDIA }));
            }
            status["applications"] = json!([{
                "appId": a.app_id, "displayName": a.name, "sessionId": a.session_id, "transportId": a.transport_id,
                "statusText": format!("Ready to cast: {}", a.name), "isIdleScreen": a.app_id == BACKDROP,
                "launchedFromCloud": false, "namespaces": namespaces,
            }]);
        }
        json!({ "type": "RECEIVER_STATUS", "requestId": request_id, "status": status })
    }

    fn media_status(&self, request_id: i64) -> Value {
        let list = match self.app.as_ref().and_then(|a| a.media.as_ref()) {
            Some(m) => {
                let mut media = json!({
                    "contentId": m.content_id, "contentType": m.content_type, "streamType": m.stream_type,
                    "metadata": m.metadata,
                });
                if let Some(d) = m.duration {
                    media["duration"] = json!(d);
                }
                vec![json!({
                    "mediaSessionId": m.session_id, "playerState": m.state, "currentTime": m.position,
                    "playbackRate": 1, "supportedMediaCommands": 12303, "media": media,
                })]
            }
            None => vec![],
        };
        json!({ "type": "MEDIA_STATUS", "requestId": request_id, "status": list })
    }

    /// Tell every listener the receiver's status changed.
    fn push_receiver(&mut self) {
        let s = self.receiver_status(0);
        self.pushes.push((RECEIVER.into(), NS_RECEIVER.into(), s));
    }

    fn push_media(&mut self) {
        if let Some(t) = self.app.as_ref().map(|a| a.transport_id.clone()) {
            let s = self.media_status(0);
            self.pushes.push((t, NS_MEDIA.into(), s));
        }
    }
}

#[derive(Clone)]
pub struct Cast(pub Arc<Mutex<State>>);

impl Cast {
    /// A device showing its idle screen, at 40% volume.
    pub fn new() -> Self {
        Cast(Arc::new(Mutex::new(State {
            level: 0.4,
            muted: false,
            control: "attenuation".into(),
            app: Some(App::new(BACKDROP, "Backdrop", 0)),
            offline: false,
            pushes: vec![],
            received: vec![],
            loads: vec![],
            connections: 0,
            next: 1,
        })))
    }

    /// A device whose Default Media Receiver plays a song.
    pub fn playing() -> Self {
        let c = Cast::new();
        {
            let mut s = c.state();
            let mut app = App::new(DEFAULT_MEDIA_RECEIVER, "Default Media Receiver", 1);
            app.media = Some(Media {
                session_id: 1,
                state: "PLAYING".into(),
                position: 42.0,
                content_id: "http://music.example/blue-in-green.mp3".into(),
                content_type: "audio/mpeg".into(),
                stream_type: "BUFFERED".into(),
                metadata: json!({
                    "metadataType": 3, "title": "Blue in Green", "artist": "Miles Davis", "albumName": "Kind of Blue",
                    "images": [{ "url": "http://music.example/kind-of-blue.jpg" }],
                }),
                duration: Some(337.6),
            });
            s.app = Some(app);
            s.next = 2;
        }
        c
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Change the device as if from its own buttons or another sender, and tell listeners.
    pub fn change(&self, f: impl FnOnce(&mut State)) {
        let mut s = self.state();
        f(&mut s);
        s.push_receiver();
        s.push_media();
    }

    /// The device pings every connection.
    pub fn ping(&self) {
        self.state().pushes.push((RECEIVER.into(), NS_HEARTBEAT.into(), json!({ "type": "PING" })));
    }

    /// The `type`s of the messages received in `namespace`.
    pub fn received(&self, namespace: &str) -> Vec<String> {
        self.state()
            .received
            .iter()
            .filter(|(_, ns, _)| ns == namespace)
            .map(|(_, _, p)| p["type"].as_str().unwrap_or("").to_string())
            .collect()
    }

    /// Its mDNS answer: `ca` 4101 has the video-out bit, 2052 doesn't.
    pub fn mdns(ip: &str, port: u16, id: &str, name: &str, model: &str, ca: u32) -> MdnsService {
        let ca = ca.to_string();
        MdnsService {
            instance_name: format!("{}-{id}", model.replace(' ', "-")),
            service_type: MDNS.into(),
            hostname: format!("{id}.local."),
            addresses: vec![ip.into()],
            port,
            txt: [
                ("id", id),
                ("cd", "ABCDEF0123456789"),
                ("md", model),
                ("fn", name),
                ("ca", ca.as_str()),
                ("st", "0"),
            ]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        }
    }

    /// Put this device at `ip`:`port` on `net`.
    pub fn register(&self, net: FakeNet, ip: &str, port: u16) -> FakeNet {
        let dev = self.clone();
        net.tcp_with(ip, port, move |info: &ConnInfo| {
            let mut s = dev.state();
            if s.offline || !info.tls {
                return None;
            }
            s.connections += 1;
            let seen = s.pushes.len();
            drop(s);
            Some(Box::new(Session { dev: dev.clone(), buf: vec![], connected: BTreeSet::new(), seen })
                as Box<dyn FakeTcpSession>)
        })
    }
}

impl Default for Cast {
    fn default() -> Self {
        Self::new()
    }
}

// --- CastMessage, encoded and decoded here on its own ---

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn field(out: &mut Vec<u8>, n: u64, bytes: &[u8]) {
    varint(out, n << 3 | 2);
    varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// One framed message with a JSON payload.
pub fn frame(source: &str, destination: &str, namespace: &str, payload: &Value) -> Vec<u8> {
    let mut m = vec![0x08, 0x00];
    field(&mut m, 2, source.as_bytes());
    field(&mut m, 3, destination.as_bytes());
    field(&mut m, 4, namespace.as_bytes());
    m.extend_from_slice(&[0x28, 0x00]);
    field(&mut m, 6, payload.to_string().as_bytes());
    let mut out = (m.len() as u32).to_be_bytes().to_vec();
    out.extend(m);
    out
}

/// (source, destination, namespace, payload) of one message without its length.
pub fn parse(mut b: &[u8]) -> Option<(String, String, String, Value)> {
    fn read_varint(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = b.split_first()?;
            *b = rest;
            v |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Some(v);
            }
        }
        None
    }
    let (mut src, mut dst, mut ns, mut payload) = (String::new(), String::new(), String::new(), Value::Null);
    while !b.is_empty() {
        let key = read_varint(&mut b)?;
        match key & 7 {
            0 => {
                read_varint(&mut b)?;
            }
            2 => {
                let len = read_varint(&mut b)? as usize;
                let bytes = b.get(..len)?;
                b = &b[len..];
                let text = String::from_utf8(bytes.to_vec()).ok();
                match key >> 3 {
                    2 => src = text?,
                    3 => dst = text?,
                    4 => ns = text?,
                    6 => payload = serde_json::from_str(&text?).ok()?,
                    _ => {}
                }
            }
            _ => return None,
        }
    }
    Some((src, dst, ns, payload))
}

struct Session {
    dev: Cast,
    buf: Vec<u8>,
    /// The destinations this connection has a virtual connection to.
    connected: BTreeSet<String>,
    seen: usize,
}

impl Session {
    /// Answer one message; None hangs up.
    fn handle(&mut self, src: &str, dst: &str, ns: &str, p: &Value) -> Option<Vec<u8>> {
        let mut guard = self.dev.state();
        let s = &mut *guard;
        s.received.push((dst.into(), ns.into(), p.clone()));
        let id = p["requestId"].as_i64().unwrap_or(0);
        let ty = p["type"].as_str().unwrap_or("");
        let reply = |payload: Value| Some(frame(dst, src, ns, &payload));
        let error = |ty: &str, reason: &str| {
            Some(frame(dst, src, ns, &json!({ "type": ty, "requestId": id, "reason": reason })))
        };
        if ns == NS_CONNECTION {
            return match ty {
                "CONNECT" => {
                    self.connected.insert(dst.into());
                    Some(vec![])
                }
                "CLOSE" if dst == RECEIVER => None,
                _ => {
                    self.connected.remove(dst);
                    Some(vec![])
                }
            };
        }
        // Like a real device, nothing is answered without a virtual connection.
        if !self.connected.contains(dst) {
            return Some(vec![]);
        }
        match (ns, ty) {
            (NS_HEARTBEAT, "PING") => reply(json!({ "type": "PONG" })),
            (NS_HEARTBEAT, _) => Some(vec![]),
            (NS_RECEIVER, "GET_STATUS") => reply(s.receiver_status(id)),
            (NS_RECEIVER, "SET_VOLUME") => {
                if let Some(l) = p["volume"]["level"].as_f64() {
                    if s.control == "fixed" {
                        return error("INVALID_REQUEST", "INVALID_COMMAND");
                    }
                    s.level = l.clamp(0.0, 1.0);
                }
                if let Some(m) = p["volume"]["muted"].as_bool() {
                    s.muted = m;
                }
                s.push_receiver();
                reply(s.receiver_status(id))
            }
            (NS_RECEIVER, "LAUNCH") => {
                let app_id = p["appId"].as_str().unwrap_or("");
                if app_id != DEFAULT_MEDIA_RECEIVER {
                    return error("LAUNCH_ERROR", "NOT_FOUND");
                }
                if let Some(t) = s.app.as_ref().map(|a| a.transport_id.clone()) {
                    s.pushes.push((t, NS_CONNECTION.into(), json!({ "type": "CLOSE" })));
                }
                s.next += 1;
                s.app = Some(App::new(app_id, "Default Media Receiver", s.next));
                s.push_receiver();
                reply(s.receiver_status(id))
            }
            (NS_RECEIVER, "STOP") => {
                if s.app.as_ref().map(|a| a.session_id.as_str()) != p["sessionId"].as_str() {
                    return error("INVALID_REQUEST", "INVALID_SESSION_ID");
                }
                if let Some(t) = s.app.as_ref().map(|a| a.transport_id.clone()) {
                    s.pushes.push((t, NS_CONNECTION.into(), json!({ "type": "CLOSE" })));
                }
                s.app = Some(App::new(BACKDROP, "Backdrop", 0));
                s.push_receiver();
                reply(s.receiver_status(id))
            }
            (NS_MEDIA, _) => {
                let transport = s.app.as_ref().map(|a| a.transport_id.clone());
                if transport.as_deref() != Some(dst) {
                    return Some(vec![]);
                }
                match ty {
                    "GET_STATUS" => reply(s.media_status(id)),
                    "LOAD" => {
                        let session = s.app.as_ref().map(|a| a.session_id.clone()).unwrap_or_default();
                        if p["sessionId"].as_str() != Some(session.as_str()) {
                            return error("INVALID_REQUEST", "INVALID_SESSION_ID");
                        }
                        let m = &p["media"];
                        let text = |k: &str| m[k].as_str().unwrap_or("").to_string();
                        s.loads.push((
                            text("contentId"),
                            text("contentType"),
                            text("streamType"),
                            m["metadata"]["title"].as_str().map(String::from),
                        ));
                        if text("contentId").contains("broken") {
                            return error("LOAD_FAILED", "MEDIA_ERROR");
                        }
                        s.next += 1;
                        let media = Media {
                            session_id: i64::from(s.next),
                            state: "PLAYING".into(),
                            position: p["currentTime"].as_f64().unwrap_or(0.0),
                            content_id: text("contentId"),
                            content_type: text("contentType"),
                            stream_type: text("streamType"),
                            metadata: m["metadata"].clone(),
                            duration: Some(3.5),
                        };
                        if let Some(a) = s.app.as_mut() {
                            a.media = Some(media);
                        }
                        reply(s.media_status(id))
                    }
                    "PLAY" | "PAUSE" | "SEEK" | "STOP" => {
                        let sid = s.app.as_ref().and_then(|a| a.media.as_ref()).map(|m| m.session_id);
                        if sid.is_none() || sid != p["mediaSessionId"].as_i64() {
                            return error("INVALID_REQUEST", "INVALID_MEDIA_SESSION_ID");
                        }
                        let app = s.app.as_mut()?;
                        if ty == "STOP" {
                            app.media = None;
                            let status =
                                json!([{ "mediaSessionId": sid, "playerState": "IDLE", "idleReason": "CANCELLED" }]);
                            return reply(json!({ "type": "MEDIA_STATUS", "requestId": id, "status": status }));
                        }
                        let m = app.media.as_mut()?;
                        match ty {
                            "PLAY" => m.state = "PLAYING".into(),
                            "PAUSE" => m.state = "PAUSED".into(),
                            _ => m.position = p["currentTime"].as_f64().unwrap_or(m.position),
                        }
                        reply(s.media_status(id))
                    }
                    _ => error("INVALID_REQUEST", "INVALID_COMMAND"),
                }
            }
            _ => Some(vec![]),
        }
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.dev.state().offline {
            return None;
        }
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        while self.buf.len() >= 4 {
            let len = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
            if self.buf.len() < 4 + len {
                break;
            }
            let body: Vec<u8> = self.buf.drain(..4 + len).skip(4).collect();
            let (src, dst, ns, p) = parse(&body)?;
            out.extend(self.handle(&src, &dst, &ns, &p)?);
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        let s = self.dev.state();
        let mut out = vec![];
        for (source, ns, p) in &s.pushes[self.seen..] {
            if self.connected.contains(source) {
                out.extend(frame(source, "*", ns, p));
            }
        }
        self.seen = s.pushes.len();
        out
    }

    fn is_closed(&self) -> bool {
        self.dev.state().offline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let f = frame("sender-0", RECEIVER, NS_RECEIVER, &json!({ "type": "GET_STATUS", "requestId": 1 }));
        let len = u32::from_be_bytes([f[0], f[1], f[2], f[3]]) as usize;
        assert_eq!(len, f.len() - 4);
        let (src, dst, ns, p) = parse(&f[4..]).unwrap();
        assert_eq!((src.as_str(), dst.as_str(), ns.as_str()), ("sender-0", RECEIVER, NS_RECEIVER));
        assert_eq!(p["type"], "GET_STATUS");
    }
}
