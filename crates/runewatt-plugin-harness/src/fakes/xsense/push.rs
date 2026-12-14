//! The X-Sense cloud's live-update endpoint: MQTT 3.1.1 over a WebSocket at
//! `wss://us-east-1.x-sense-iot.com/mqtt`, opened with a SigV4 presigned URL that is checked
//! the way AWS IoT does (the session token rides outside the signature). Install it with
//! `h.host_mut().websockets = x.websockets()`.

use super::{IOT_HOST, STATION_SN, State, XSense, hex, hmac256, sha};
use crate::websocket::{Accept, FakeWebSockets, Link, WsMsg, WsRequest};
use serde_json::{Value, json};
use std::fmt;

struct Session {
    link: Link,
    filters: Vec<String>,
}

/// What the endpoint saw, and switches for tests.
#[derive(Default)]
pub struct Broker {
    /// Presigned URLs accepted, in order.
    pub connects: Vec<String>,
    /// Connects turned down: why.
    pub refused: Vec<String>,
    /// Refuse every connect with HTTP 503.
    pub down: bool,
    /// (client id, user name) from each CONNECT.
    pub clients: Vec<(String, String)>,
    /// Every topic filter subscribed to (QoS 1 each).
    pub subscriptions: Vec<(String, u8)>,
    /// Packet ids the plugin acknowledged.
    pub pubacks: Vec<u16>,
    pub pings: u32,
    pub disconnects: u32,
    sessions: Vec<Session>,
    next_id: u16,
}

impl Clone for Broker {
    /// Sessions are live connections and aren't copied.
    fn clone(&self) -> Self {
        Self {
            connects: self.connects.clone(),
            refused: self.refused.clone(),
            down: self.down,
            clients: self.clients.clone(),
            subscriptions: self.subscriptions.clone(),
            pubacks: self.pubacks.clone(),
            pings: self.pings,
            disconnects: self.disconnects,
            sessions: Vec::new(),
            next_id: self.next_id,
        }
    }
}

impl fmt::Debug for Broker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Broker")
            .field("connects", &self.connects.len())
            .field("refused", &self.refused)
            .field("sessions", &self.sessions.len())
            .finish()
    }
}

fn topic_matches(filter: &str, topic: &str) -> bool {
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

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn length(n: usize) -> Vec<u8> {
    let mut n = n;
    let mut out = Vec::new();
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

fn publish(topic: &str, id: u16, payload: &[u8]) -> Vec<u8> {
    let mut body = (topic.len() as u16).to_be_bytes().to_vec();
    body.extend_from_slice(topic.as_bytes());
    body.extend_from_slice(&id.to_be_bytes());
    body.extend_from_slice(payload);
    let mut out = vec![0x32];
    out.extend(length(body.len()));
    out.extend(body);
    out
}

fn read_str(b: &[u8], at: &mut usize) -> Option<String> {
    let len = usize::from(u16::from_be_bytes([*b.get(*at)?, *b.get(*at + 1)?]));
    let s = b.get(*at + 2..*at + 2 + len)?;
    *at += 2 + len;
    String::from_utf8(s.to_vec()).ok()
}

/// Check a presigned MQTT URL as AWS IoT does; Ok, or why not.
fn check_presigned(s: &State, url: &str) -> Result<(), String> {
    let rest = url.strip_prefix(&format!("wss://{IOT_HOST}/mqtt?")).ok_or("not the MQTT endpoint")?;
    let params: Vec<(&str, &str)> = rest.split('&').filter_map(|p| p.split_once('=')).collect();
    let get = |k: &str| params.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    if get("X-Amz-Algorithm") != Some("AWS4-HMAC-SHA256") || get("X-Amz-SignedHeaders") != Some("host") {
        return Err("algorithm or signed headers".into());
    }
    if get("X-Amz-Security-Token").map(decode).as_deref() != Some(s.aws.token.as_str()) {
        return Err("session token".into());
    }
    let credential = decode(get("X-Amz-Credential").ok_or("no credential")?);
    let credential: Vec<&str> = credential.split('/').collect();
    if credential.len() != 5
        || credential[0] != s.aws.key
        || credential[2..] != ["us-east-1", "iotdata", "aws4_request"]
    {
        return Err("credential".into());
    }
    let date = get("X-Amz-Date").unwrap_or("");
    if date.len() != 16 || !date.starts_with(credential[1]) {
        return Err("date".into());
    }
    // Everything but the signature and the session token is signed, sorted by name.
    let mut signed: Vec<(&str, &str)> =
        params.iter().copied().filter(|(k, _)| *k != "X-Amz-Signature" && *k != "X-Amz-Security-Token").collect();
    signed.sort();
    let query: Vec<String> = signed.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let canonical = format!("GET\n/mqtt\n{}\nhost:{IOT_HOST}\n\nhost\n{}", query.join("&"), hex(&sha(&[b""])));
    let scope = credential[1..].join("/");
    let to_sign = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{}", hex(&sha(&[canonical.as_bytes()])));
    let mut key = hmac256(format!("AWS4{}", s.aws.secret).as_bytes(), credential[1].as_bytes());
    for part in &credential[2..] {
        key = hmac256(&key, part.as_bytes());
    }
    if get("X-Amz-Signature") != Some(hex(&hmac256(&key, to_sign.as_bytes())).as_str()) {
        return Err("signature".into());
    }
    Ok(())
}

impl XSense {
    /// The live-update endpoint, for `HostState::websockets`.
    pub fn websockets(&self) -> FakeWebSockets {
        let x = self.clone();
        FakeWebSockets::new(move |req: &WsRequest| {
            let mut s = x.state();
            if s.push.down {
                return Err("WebSocket upgrade refused with HTTP 503".into());
            }
            if !req.protocols.iter().any(|p| p == "mqtt") {
                s.push.refused.push("no mqtt subprotocol".into());
                return Err("WebSocket upgrade refused with HTTP 400".into());
            }
            if let Err(why) = check_presigned(&s, &req.url) {
                s.push.refused.push(why);
                return Err("WebSocket upgrade refused with HTTP 403".into());
            }
            s.push.connects.push(req.url.clone());
            drop(s);
            let x = x.clone();
            let mut buf: Vec<u8> = Vec::new();
            let server = move |link: &Link, message: WsMsg| {
                let WsMsg::Binary(bytes) = message else {
                    link.close(1003, "binary only");
                    return;
                };
                buf.extend(bytes);
                while buf.len() >= 2 {
                    let (mut len, mut at, mut shift) = (0usize, 1usize, 0);
                    loop {
                        let Some(b) = buf.get(at) else { return };
                        len |= usize::from(b & 0x7f) << shift;
                        shift += 7;
                        at += 1;
                        if b & 0x80 == 0 {
                            break;
                        }
                    }
                    if buf.len() < at + len {
                        return;
                    }
                    let packet: Vec<u8> = buf.drain(..at + len).collect();
                    x.packet(link, packet[0], &packet[at..]);
                }
            };
            Ok(Accept { protocol: Some("mqtt".into()), server: Box::new(server) })
        })
    }

    fn packet(&self, link: &Link, header: u8, body: &[u8]) {
        let mut s = self.state();
        match header {
            0x10 => {
                let mut at = 0;
                let ok = read_str(body, &mut at).as_deref() == Some("MQTT")
                    && body.get(at) == Some(&4)
                    && body.get(at + 1).is_some_and(|f| f & 0x02 != 0);
                at += 4;
                let client = read_str(body, &mut at).unwrap_or_default();
                let user = read_str(body, &mut at).unwrap_or_default();
                s.push.clients.push((client, user));
                if !ok {
                    link.push(WsMsg::Binary(vec![0x20, 2, 0, 1]));
                    link.close(1002, "bad CONNECT");
                    return;
                }
                s.push.sessions.push(Session { link: link.clone(), filters: vec![] });
                link.push(WsMsg::Binary(vec![0x20, 2, 0, 0]));
            }
            0x82 => {
                let id = [body[0], body[1]];
                let mut at = 2;
                let mut granted = Vec::new();
                let mut filters = Vec::new();
                while let Some(topic) = read_str(body, &mut at) {
                    let qos = body.get(at).copied().unwrap_or(0);
                    at += 1;
                    s.push.subscriptions.push((topic.clone(), qos));
                    filters.push(topic);
                    granted.push(qos.min(1));
                }
                if let Some(session) = s.push.sessions.iter_mut().rev().find(|x| x.link.same(link)) {
                    session.filters.extend(filters);
                }
                let mut ack = vec![0x90, 2 + granted.len() as u8, id[0], id[1]];
                ack.extend(granted);
                link.push(WsMsg::Binary(ack));
            }
            0x40 => s.push.pubacks.push(u16::from_be_bytes([body[0], body[1]])),
            0xc0 => {
                s.push.pings += 1;
                link.push(WsMsg::Binary(vec![0xd0, 0]));
            }
            0xe0 => s.push.disconnects += 1,
            _ => link.close(1002, "unexpected packet"),
        }
    }

    /// Publish (QoS 1) to every open connection subscribed to `topic`; how many got it.
    pub fn publish_push(&self, topic: &str, payload: &Value) -> usize {
        let mut s = self.state();
        s.push.next_id = s.push.next_id.wrapping_add(1).max(1);
        let packet = publish(topic, s.push.next_id, payload.to_string().as_bytes());
        let mut sent = 0;
        for session in &s.push.sessions {
            if session.link.is_open() && session.filters.iter().any(|f| topic_matches(f, topic)) {
                session.link.push(WsMsg::Binary(packet.clone()));
                sent += 1;
            }
        }
        sent
    }

    /// A sensor's alarm changes, and the base station pushes just that change.
    pub fn push_alarm(&self, sn: &str, alarm: u8) -> usize {
        self.sensor(sn, |d| d.alarm = alarm);
        self.publish_push(
            &format!("$aws/things/SBS50{STATION_SN}/shadow/name/2nd_mainpage/update"),
            &json!({ "state": { "reported": {
                "stationSN": STATION_SN, "devs": { sn: { "alarmStatus": alarm.to_string() } },
            }}}),
        )
    }

    /// Open connections to the endpoint.
    pub fn push_sessions(&self) -> usize {
        self.state().push.sessions.iter().filter(|s| s.link.is_open()).count()
    }

    /// Drop every connection, as a network outage does (close code 1006).
    pub fn drop_push(&self) {
        for session in &self.state().push.sessions {
            session.link.close(1006, "");
        }
    }

    /// The temporary AWS keys end at `ms` (Unix milliseconds), as `101003` reports.
    pub fn aws_keys_end_at(&self, ms: u64) {
        let secs = (ms / 1000) as i64;
        let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        self.state().aws_expiration =
            format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}+0000", rem / 3600, rem / 60 % 60, rem % 60);
    }
}
