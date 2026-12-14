//! Live updates: MQTT over a WebSocket to X-Sense's AWS IoT endpoint, as the X-Sense app
//! gets them. The connection subscribes to each base station's shadow updates and presence;
//! the plugin applies what arrives at once and keeps polling slowly as a safety net. All
//! connections come and go together: if one drops, all are closed and retried with backoff,
//! and the plugin polls at the configured interval meanwhile.

use crate::mqtt::{self, Decoder, Packet};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::websocket::{Event as WsEvent, HostWebSocket, Message, Options};

/// What the X-Sense app sends as its MQTT user name (the password is empty).
const USERNAME: &str = "?SDK=iOS&Version=2.26.5";
const KEEPALIVE_S: u16 = 60;
/// Send a ping after this long without sending anything.
const PING_AFTER_MS: u64 = 45_000;
/// A ping (or the connect and subscribe handshake) unanswered for this long drops the link.
const ANSWER_MS: u64 = 20_000;
/// Reconnect with new keys this long before the temporary AWS keys end.
const RENEW_BEFORE_MS: u64 = 5 * 60_000;
/// AWS IoT ends signed WebSocket connections after at most a day; reconnect before then.
const MAX_CONNECTION_MS: u64 = 23 * 60 * 60_000;
const RETRY_FIRST_MS: u64 = 15_000;
const RETRY_MAX_MS: u64 = 10 * 60_000;
/// Events read per connection per pump; the rest wait for the next second.
const DRAIN: usize = 64;

/// What the plugin should do about something that arrived.
#[derive(Debug, PartialEq)]
pub enum Update {
    /// Every connection is subscribed: re-read everything once, then rely on pushes.
    Ready,
    /// A named shadow of a base station (thing) reported new values (often only the changes).
    Report { thing: String, shadow: String, reported: Value },
    /// A base station connected to or disconnected from the cloud.
    Presence { thing: String },
    /// The temporary keys are about to end: reconnect with new ones.
    Renew,
    /// The connection is gone; poll until it is back.
    Lost(String),
}

#[derive(PartialEq)]
enum Phase {
    Connecting,
    Subscribing,
    Ready,
}

struct Link {
    host: String,
    ws: HostWebSocket,
    decoder: Decoder,
    phase: Phase,
    things: Vec<String>,
    /// When the current handshake step or ping was sent, while waiting for its answer.
    waiting_since: Option<u64>,
    last_sent: u64,
}

impl Link {
    fn send(&mut self, packet: &[u8], now: u64) -> Result<()> {
        self.ws.send_binary(packet)?;
        self.last_sent = now;
        Ok(())
    }
}

/// One base station's connection target: its MQTT host, its thing name.
pub struct Target {
    pub host: String,
    pub url: String,
    pub thing: String,
}

#[derive(Default)]
pub struct Push {
    links: Vec<Link>,
    failures: u32,
    /// No connection attempt before this.
    pub retry_at: u64,
    /// When the keys the links were signed with must be replaced.
    renew_at: u64,
    /// Why the last connection failed or dropped (empty while connected).
    pub error: String,
}

/// A random UUID: AWS IoT drops an older connection that uses the same client id.
fn client_id() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        b = (timers::now_ms() as u128).to_le_bytes();
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

fn filters(thing: &str) -> [String; 2] {
    [format!("$aws/things/{thing}/shadow/name/+/update"), format!("$aws/events/presence/+/{thing}")]
}

/// The update a published message carries, if any.
fn update(topic: &str, payload: &[u8]) -> Option<Update> {
    let parts: Vec<&str> = topic.split('/').collect();
    match parts.as_slice() {
        ["$aws", "things", thing, "shadow", "name", shadow, "update"] => {
            let v: Value = runewatt_plugin_sdk::serde_json::from_slice(payload).ok()?;
            let reported = v.pointer("/state/reported").filter(|r| r.is_object())?.clone();
            Some(Update::Report { thing: thing.to_string(), shadow: shadow.to_string(), reported })
        }
        ["$aws", "events", "presence", _, thing] => Some(Update::Presence { thing: thing.to_string() }),
        _ => None,
    }
}

impl Push {
    /// Connected and subscribed: changes arrive as they happen.
    pub fn live(&self) -> bool {
        !self.links.is_empty() && self.links.iter().all(|l| l.phase == Phase::Ready)
    }

    /// A connection is open or being set up (the pump timer should run).
    pub fn active(&self) -> bool {
        !self.links.is_empty()
    }

    /// Open one connection per MQTT host and send CONNECT; the rest happens in `pump`.
    /// `keys_end_ms` is when the keys the URLs were signed with end.
    pub fn open(&mut self, targets: &[Target], keys_end_ms: u64) -> Result<()> {
        self.close();
        let now = timers::now_ms();
        let mut hosts: Vec<&Target> = Vec::new();
        for t in targets {
            if !hosts.iter().any(|h| h.host == t.host) {
                hosts.push(t);
            }
        }
        if hosts.len() > 3 {
            bail!("the stations use more X-Sense push servers than this plugin connects to");
        }
        for t in hosts {
            let options = Options {
                protocols: vec!["mqtt".into()],
                timeout: Some(Duration::from_secs(15)),
                ..Options::default()
            };
            let ws = match HostWebSocket::connect(&t.url, &options) {
                Ok(ws) => ws,
                Err(e) => {
                    self.close();
                    return Err(e);
                }
            };
            let things = targets.iter().filter(|x| x.host == t.host).map(|x| x.thing.clone()).collect();
            let mut link = Link {
                host: t.host.clone(),
                ws,
                decoder: Decoder::default(),
                phase: Phase::Connecting,
                things,
                waiting_since: Some(now),
                last_sent: now,
            };
            if let Err(e) = link.send(&mqtt::connect(&client_id(), USERNAME, KEEPALIVE_S), now) {
                self.close();
                return Err(e);
            }
            self.links.push(link);
        }
        self.renew_at = keys_end_ms.saturating_sub(RENEW_BEFORE_MS).min(now + MAX_CONNECTION_MS);
        Ok(())
    }

    /// Close every connection politely (planned: no backoff).
    pub fn close(&mut self) {
        for mut link in self.links.drain(..) {
            let _ = link.send(&mqtt::disconnect(), 0);
            link.ws.close(1000, "");
        }
    }

    /// Give up on the connections and retry later, doubling the wait each time.
    fn lose(&mut self, why: String) -> Update {
        self.close();
        self.failures = self.failures.saturating_add(1);
        let wait = (RETRY_FIRST_MS << (self.failures - 1).min(6)).min(RETRY_MAX_MS);
        self.retry_at = timers::now_ms() + wait;
        self.error = why.clone();
        Update::Lost(why)
    }

    /// A connection attempt failed before any link was set up.
    pub fn failed(&mut self, why: String) {
        let _ = self.lose(why);
    }

    /// Try again now (after Test connection).
    pub fn reset(&mut self) {
        self.failures = 0;
        self.retry_at = 0;
    }

    /// Read what arrived, answer the protocol, keep the connections alive.
    pub fn pump(&mut self) -> Vec<Update> {
        let now = timers::now_ms();
        let mut out = Vec::new();
        let was_live = self.live();
        for i in 0..self.links.len() {
            if let Err(why) = Self::pump_link(&mut self.links[i], now, &mut out) {
                out.retain(|u| !matches!(u, Update::Ready));
                out.push(self.lose(why));
                return out;
            }
        }
        if !was_live && self.live() {
            self.failures = 0;
            self.error.clear();
            out.push(Update::Ready);
        }
        if self.live() && now >= self.renew_at {
            out.push(Update::Renew);
        }
        out
    }

    fn pump_link(link: &mut Link, now: u64, out: &mut Vec<Update>) -> std::result::Result<(), String> {
        let host = link.host.clone();
        let events = link.ws.drain(DRAIN).map_err(|e| format!("the push connection to {host} failed: {e}"))?;
        for event in events {
            let data = match event {
                WsEvent::Message(Message::Binary(b)) => b,
                WsEvent::Message(Message::Text(t)) => t.into_bytes(),
                WsEvent::Closed(c) => {
                    return Err(format!("{host} closed the push connection (code {}) {}", c.code, c.reason)
                        .trim_end()
                        .to_string());
                }
            };
            link.decoder.push(&data);
            while let Some(packet) = link.decoder.next().map_err(|e| format!("{host}: {e}"))? {
                Self::handle(link, packet, now, out)?;
            }
        }
        if let Some(since) = link.waiting_since
            && now.saturating_sub(since) >= ANSWER_MS
        {
            return Err(format!("{host} stopped answering the push connection"));
        }
        if link.phase == Phase::Ready
            && link.waiting_since.is_none()
            && now.saturating_sub(link.last_sent) >= PING_AFTER_MS
        {
            link.send(&mqtt::pingreq(), now).map_err(|e| e.to_string())?;
            link.waiting_since = Some(now);
        }
        Ok(())
    }

    fn handle(link: &mut Link, packet: Packet, now: u64, out: &mut Vec<Update>) -> std::result::Result<(), String> {
        let send = |link: &mut Link, p: Vec<u8>| link.send(&p, now).map_err(|e| e.to_string());
        match packet {
            Packet::ConnAck { code: 0, .. } if link.phase == Phase::Connecting => {
                let topics: Vec<String> = link.things.iter().flat_map(|t| filters(t)).collect();
                let topics: Vec<(&str, u8)> = topics.iter().map(|t| (t.as_str(), 1)).collect();
                send(link, mqtt::subscribe(1, &topics))?;
                link.phase = Phase::Subscribing;
                link.waiting_since = Some(now);
            }
            Packet::ConnAck { code, .. } => {
                return Err(format!("{} refused the push connection (MQTT code {code})", link.host));
            }
            Packet::SubAck { packet_id: 1, granted } if link.phase == Phase::Subscribing => {
                if granted.contains(&0x80) {
                    return Err(format!("{} refused a push subscription", link.host));
                }
                link.phase = Phase::Ready;
                link.waiting_since = None;
            }
            Packet::PingResp => {
                if link.phase == Phase::Ready {
                    link.waiting_since = None;
                }
            }
            Packet::Publish { topic, packet_id, payload } => {
                if let Some(id) = packet_id {
                    send(link, mqtt::puback(id))?;
                }
                let ours = link.things.iter().any(|t| filters(t).iter().any(|f| mqtt::matches(f, &topic)));
                match update(&topic, &payload) {
                    Some(u) if ours => out.push(u),
                    _ => debug!("X-Sense push: ignored a message on {topic}"),
                }
            }
            other => debug!("X-Sense push: ignored {other:?}"),
        }
        Ok(())
    }
}

/// Merge a partial report into the last full one: objects key by key, anything else replaced.
pub fn merge(into: &mut Value, change: &Value) {
    match (into, change) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                match a.get_mut(k) {
                    Some(old) => merge(old, v),
                    None => {
                        a.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (into, change) => *into = change.clone(),
    }
}

/// The MQTT host for a house: the one X-Sense names, if it is X-Sense's own, otherwise the
/// region's host. Either way it stays inside the manifest's `*.x-sense-iot.com`.
pub fn mqtt_host(server: Option<&str>, region: &str) -> String {
    let named = server.map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase()).filter(|s| {
        s.strip_suffix(".x-sense-iot.com").is_some_and(|label| {
            !label.is_empty()
                && label.split('.').all(|l| {
                    !l.is_empty()
                        && l.len() <= 63
                        && !l.starts_with('-')
                        && !l.ends_with('-')
                        && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
        })
    });
    named.unwrap_or_else(|| format!("{region}.x-sense-iot.com"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_shadow_updates_and_presence() {
        let leak = br#"{"state":{"reported":{"devs":{"00A1":{"alarmStatus":"1"}}}},"version":9}"#;
        assert_eq!(
            update("$aws/things/SBS50AB/shadow/name/2nd_mainpage/update", leak),
            Some(Update::Report {
                thing: "SBS50AB".into(),
                shadow: "2nd_mainpage".into(),
                reported: json!({"devs":{"00A1":{"alarmStatus":"1"}}}),
            })
        );
        // Desired-only messages (commands) carry no state.
        let desired = br#"{"state":{"desired":{"shadow":"appWater"}}}"#;
        assert_eq!(update("$aws/things/SBS50AB/shadow/name/2nd_appwater/update", desired), None);
        assert_eq!(update("$aws/things/SBS50AB/shadow/name/2nd_mainpage/update", b"not json"), None);
        assert_eq!(
            update("$aws/events/presence/disconnected/SBS50AB", b"{}"),
            Some(Update::Presence { thing: "SBS50AB".into() })
        );
        assert_eq!(update("$aws/things/SBS50AB/shadow/name/x/update/accepted", leak), None);
    }

    #[test]
    fn merges_partial_reports() {
        let mut full = json!({"wifiRSSI":"-50","devs":{"A":{"alarmStatus":"0","batInfo":"3"},"B":{"alarmStatus":"0"}}});
        merge(&mut full, &json!({"devs":{"A":{"alarmStatus":"1"}}}));
        assert_eq!(
            full,
            json!({"wifiRSSI":"-50","devs":{"A":{"alarmStatus":"1","batInfo":"3"},"B":{"alarmStatus":"0"}}})
        );
        merge(&mut full, &json!({"devs":[{"deviceSn":"A"}]}));
        assert_eq!(full["devs"], json!([{"deviceSn":"A"}]));
    }

    #[test]
    fn push_host_stays_on_the_x_sense_domain() {
        assert_eq!(mqtt_host(Some("us-east-1.x-sense-iot.com"), "us-east-1"), "us-east-1.x-sense-iot.com");
        assert_eq!(mqtt_host(Some(" MQTT.x-sense-iot.com. "), "eu-west-1"), "mqtt.x-sense-iot.com");
        for other in [
            "a1b2-ats.iot.us-east-1.amazonaws.com",
            "evil.com/x.x-sense-iot.com",
            ".x-sense-iot.com",
            "x-sense-iot.com",
            "a..x-sense-iot.com",
            "-a.x-sense-iot.com",
        ] {
            assert_eq!(mqtt_host(Some(other), "eu-west-1"), "eu-west-1.x-sense-iot.com", "{other}");
        }
        assert_eq!(mqtt_host(None, "us-east-1"), "us-east-1.x-sense-iot.com");
    }
}
