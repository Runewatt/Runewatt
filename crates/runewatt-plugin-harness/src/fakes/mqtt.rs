//! A small MQTT 3.1.1 broker: CONNECT (with optional credentials), SUBSCRIBE
//! with + and # wildcards, retained messages, PUBLISH fan-out, PINGREQ.
//! Tests publish as "devices" and inspect what the plugin published.

use runewatt_lan::FakeTcpSession;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

/// (subscriptions, outbox, closed)
type BrokerSession = (Vec<String>, VecDeque<Vec<u8>>, bool);
/// Something on the broker that answers what clients publish: (topic, payload) in, messages out.
type Responder = Box<dyn FnMut(&str, &str) -> Vec<(String, String)> + Send>;

#[derive(Default)]
pub struct State {
    pub credentials: Option<(String, String)>,
    pub retained: BTreeMap<String, Vec<u8>>,
    /// Everything clients published: (topic, payload)
    pub published: Vec<(String, String)>,
    pub client_ids: Vec<String>,
    pub wills_sent: Vec<(String, String)>,
    pub suback_code: u8,
    pub omit_suback: bool,
    pub grant_requested_qos: bool,
    pub subscription_requests: Vec<(String, u8)>,
    pub packets: Vec<(u8, Vec<u8>)>,
    pub omit_puback: bool,
    pub omit_pubrec: bool,
    pub omit_pubcomp: bool,
    pub duplicate_pubrec: bool,
    pub publish_ack_header: Option<u8>,
    pub omit_unsuback: bool,
    pub omit_pingresp: bool,
    pub connack: Option<Vec<u8>>,
    pub ping_messages: Vec<(String, String)>,
    wills: BTreeMap<u64, (String, String, bool)>,
    sessions: BTreeMap<u64, BrokerSession>,
    responders: Vec<Responder>,
    next: u64,
}

#[derive(Clone, Default)]
pub struct Broker(pub Arc<Mutex<State>>);

pub fn topic_matches(filter: &str, topic: &str) -> bool {
    if topic.starts_with('$') && (filter.starts_with('#') || filter.starts_with('+')) {
        return false;
    }
    let (f, t): (Vec<&str>, Vec<&str>) = (filter.split('/').collect(), topic.split('/').collect());
    for (i, part) in f.iter().enumerate() {
        match *part {
            "#" => return true,
            "+" if i < t.len() => {}
            p if t.get(i) == Some(&p) => {}
            _ => return false,
        }
    }
    f.len() == t.len()
}

fn enc_len(mut n: usize) -> Vec<u8> {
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

fn publish_packet(topic: &str, payload: &[u8], retain: bool) -> Vec<u8> {
    let mut body = (topic.len() as u16).to_be_bytes().to_vec();
    body.extend(topic.as_bytes());
    body.extend(payload);
    let mut out = vec![0x30 | retain as u8];
    out.extend(enc_len(body.len()));
    out.extend(body);
    out
}

impl Broker {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_credentials(user: &str, pass: &str) -> Self {
        let b = Self::default();
        b.0.lock().unwrap().credentials = Some((user.into(), pass.into()));
        b
    }

    /// Publish as a device/bridge would.
    pub fn publish(&self, topic: &str, payload: &str, retain: bool) {
        self.0.lock().unwrap().route(topic, payload.as_bytes(), retain);
    }

    pub fn publish_bytes(&self, topic: &str, payload: &[u8], retain: bool) {
        self.0.lock().unwrap().route(topic, payload, retain);
    }

    /// Inject broker bytes for malformed/fragmented packet tests.
    pub fn send_raw(&self, bytes: &[u8]) {
        for (_, out, closed) in self.0.lock().unwrap().sessions.values_mut() {
            if !*closed {
                out.push_back(bytes.to_vec());
            }
        }
    }

    /// Answer clients' publishes, as a device on the broker would: `f` gets each (topic,
    /// payload) a client publishes and returns (topic, payload) messages to send back.
    pub fn respond(&self, f: impl FnMut(&str, &str) -> Vec<(String, String)> + Send + 'static) {
        self.0.lock().unwrap().responders.push(Box::new(f));
    }

    pub fn published(&self) -> Vec<(String, String)> {
        self.0.lock().unwrap().published.clone()
    }
    pub fn last_to(&self, topic: &str) -> Option<String> {
        self.published().into_iter().rev().find(|(t, _)| t == topic).map(|(_, p)| p)
    }
    pub fn kick(&self) {
        let mut state = self.0.lock().unwrap();
        for id in state.sessions.keys().copied().collect::<Vec<_>>() {
            state.close(id);
        }
    }
    pub fn subscriptions(&self) -> Vec<String> {
        self.0.lock().unwrap().sessions.values().filter(|s| !s.2).flat_map(|s| s.0.clone()).collect()
    }

    pub fn session(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let me = self.clone();
        move || {
            let mut s = me.0.lock().unwrap();
            s.next += 1;
            let id = s.next;
            s.sessions.insert(id, (vec![], VecDeque::new(), false));
            Box::new(Session { broker: me.clone(), id, buf: vec![], connected: false, incoming_qos2: BTreeSet::new() })
        }
    }
}

impl State {
    fn close(&mut self, id: u64) {
        if let Some(session) = self.sessions.get_mut(&id) {
            session.2 = true;
        }
        if let Some((topic, payload, retain)) = self.wills.remove(&id) {
            self.wills_sent.push((topic.clone(), payload.clone()));
            self.route(&topic, payload.as_bytes(), retain);
        }
    }
    fn route(&mut self, topic: &str, payload: &[u8], retain: bool) {
        if retain {
            if payload.is_empty() {
                self.retained.remove(topic);
            } else {
                self.retained.insert(topic.into(), payload.to_vec());
            }
        }
        for (subs, out, closed) in self.sessions.values_mut() {
            if !*closed && subs.iter().any(|f| topic_matches(f, topic)) {
                out.push_back(publish_packet(topic, payload, false));
            }
        }
    }
}

struct Session {
    broker: Broker,
    id: u64,
    buf: Vec<u8>,
    connected: bool,
    incoming_qos2: BTreeSet<u16>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut state = self.broker.0.lock().unwrap();
        state.close(self.id);
        state.sessions.remove(&self.id);
    }
}

fn read_str(b: &[u8], at: &mut usize) -> String {
    let l = u16::from_be_bytes([b[*at], b[*at + 1]]) as usize;
    let s = String::from_utf8_lossy(&b[*at + 2..*at + 2 + l]).to_string();
    *at += 2 + l;
    s
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        loop {
            if self.buf.len() < 2 {
                break;
            }
            let (mut len, mut mult, mut i) = (0usize, 1usize, 1usize);
            loop {
                let b = *self.buf.get(i)?;
                len += (b & 0x7f) as usize * mult;
                mult *= 128;
                i += 1;
                if b & 0x80 == 0 {
                    break;
                }
            }
            if self.buf.len() < i + len {
                break;
            }
            let header = self.buf[0];
            let body: Vec<u8> = self.buf[i..i + len].to_vec();
            self.buf.drain(..i + len);
            let mut st = self.broker.0.lock().unwrap();
            st.packets.push((header, body.clone()));
            match header >> 4 {
                1 => {
                    let mut at = 0;
                    let _proto = read_str(&body, &mut at);
                    let flags = body[at + 1];
                    at += 4;
                    let client = read_str(&body, &mut at);
                    let will = (flags & 0x04 != 0).then(|| {
                        let topic = read_str(&body, &mut at);
                        let payload = read_str(&body, &mut at);
                        (topic, payload, flags & 0x20 != 0)
                    });
                    let user = (flags & 0x80 != 0).then(|| read_str(&body, &mut at));
                    let pass = (flags & 0x40 != 0).then(|| read_str(&body, &mut at));
                    let ok = match &st.credentials {
                        Some((u, p)) => user.as_deref() == Some(u) && pass.as_deref() == Some(p),
                        None => true,
                    };
                    out.extend(st.connack.clone().unwrap_or_else(|| vec![0x20, 2, 0, if ok { 0 } else { 4 }]));
                    if !ok {
                        return Some(out);
                    }
                    st.client_ids.push(client);
                    if let Some(will) = will {
                        st.wills.insert(self.id, will);
                    }
                    self.connected = true;
                }
                _ if !self.connected => return None,
                3 => {
                    let mut at = 0;
                    let topic = read_str(&body, &mut at);
                    let qos = (header >> 1) & 3;
                    let id = if qos > 0 {
                        let id = u16::from_be_bytes([body[at], body[at + 1]]);
                        at += 2;
                        id
                    } else {
                        0
                    };
                    if (qos == 1 && !st.omit_puback) || (qos == 2 && !st.omit_pubrec) {
                        let ack = [
                            st.publish_ack_header.unwrap_or(if qos == 1 { 0x40 } else { 0x50 }),
                            2,
                            (id >> 8) as u8,
                            id as u8,
                        ];
                        out.extend(ack);
                        if qos == 2 && st.duplicate_pubrec {
                            out.extend(ack);
                        }
                    }
                    if qos == 2 && !self.incoming_qos2.insert(id) {
                        continue;
                    }
                    let payload = body[at..].to_vec();
                    st.published.push((topic.clone(), String::from_utf8_lossy(&payload).to_string()));
                    st.route(&topic, &payload, header & 1 == 1);
                    let text = String::from_utf8_lossy(&payload).to_string();
                    let mut responders = std::mem::take(&mut st.responders);
                    let replies: Vec<(String, String)> = responders.iter_mut().flat_map(|f| f(&topic, &text)).collect();
                    st.responders = responders;
                    for (t, p) in replies {
                        st.route(&t, p.as_bytes(), false);
                    }
                }
                6 => {
                    self.incoming_qos2.remove(&u16::from_be_bytes([body[0], body[1]]));
                    if !st.omit_pubcomp {
                        out.extend([0x70, 2, body[0], body[1]]);
                    }
                }
                8 => {
                    let id = [body[0], body[1]];
                    let mut at = 2;
                    let mut filters = vec![];
                    let mut requested = vec![];
                    while at < body.len() {
                        let filter = read_str(&body, &mut at);
                        let qos = body[at];
                        st.subscription_requests.push((filter.clone(), qos));
                        filters.push(filter);
                        requested.push(qos);
                        at += 1;
                    }
                    let retained: Vec<Vec<u8>> = st
                        .retained
                        .iter()
                        .filter(|(t, _)| filters.iter().any(|f| topic_matches(f, t)))
                        .map(|(t, p)| publish_packet(t, p, true))
                        .collect();
                    let code = st.suback_code;
                    if code == 0 {
                        let me = st.sessions.get_mut(&self.id).unwrap();
                        me.0.extend(filters.iter().cloned());
                    }
                    let mut ack = vec![0x90, (2 + filters.len()) as u8, id[0], id[1]];
                    ack.extend(if st.grant_requested_qos && code == 0 { requested } else { vec![code; filters.len()] });
                    if !st.omit_suback {
                        out.extend(ack);
                    }
                    if code == 0 {
                        for r in retained {
                            out.extend(r);
                        }
                    }
                }
                10 => {
                    let id = [body[0], body[1]];
                    let mut at = 2;
                    let mut filters = vec![];
                    while at < body.len() {
                        filters.push(read_str(&body, &mut at));
                    }
                    st.sessions.get_mut(&self.id).unwrap().0.retain(|f| !filters.contains(f));
                    if !st.omit_unsuback {
                        out.extend([0xb0, 2, id[0], id[1]]);
                    }
                }
                12 if !st.omit_pingresp => {
                    out.extend([0xD0, 0]);
                    for (topic, payload) in &st.ping_messages {
                        out.extend(publish_packet(topic, payload.as_bytes(), false));
                    }
                }
                12 => {}
                14 => {
                    st.wills.remove(&self.id);
                    st.close(self.id);
                    return Some(out);
                }
                _ => {}
            }
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        let mut st = self.broker.0.lock().unwrap();
        st.sessions.get_mut(&self.id).map(|s| s.1.drain(..).flatten().collect()).unwrap_or_default()
    }

    fn is_closed(&self) -> bool {
        self.broker.0.lock().unwrap().sessions.get(&self.id).is_none_or(|s| s.2)
    }
}

#[cfg(test)]
mod tests {
    use super::topic_matches;
    #[test]
    fn wildcards() {
        assert!(topic_matches("homeassistant/+/+/config", "homeassistant/light/x/config"));
        assert!(!topic_matches("homeassistant/+/+/config", "homeassistant/light/n/x/config"));
        assert!(topic_matches("a/#", "a/b/c"));
        assert!(topic_matches("a/b", "a/b"));
        assert!(!topic_matches("a/b", "a/b/c"));
    }
}
