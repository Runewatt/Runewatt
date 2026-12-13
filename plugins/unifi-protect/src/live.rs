//! The two live streams, `subscribe/events` (motion, smart detections, rings) and
//! `subscribe/devices` (device changes), read from a 1 s timer and reopened with backoff.
use crate::model::{self, DOMAIN};
use crate::{BASE, Protect};
use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, Trust, tls};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::ws::{Message, WebSocket};
use std::collections::{BTreeMap, BTreeSet};

const PATHS: [&str; 2] = ["/subscribe/events", "/subscribe/devices"];
const IO: Duration = Duration::from_secs(5);
/// An event Protect hasn't ended stops counting after this long without news of it.
const OPEN_FOR: u64 = 10 * 60_000;
/// How long an event that arrived already ended shows.
const PULSE: u64 = 5_000;
/// How long a ring shows.
const RING: u64 = 10_000;
/// Events older than this when they arrive don't fire triggers.
const STALE: u64 = 5 * 60_000;
const MAX_MESSAGES: usize = 200;
const MAX_EVENTS: usize = 500;

/// An event in progress: its camera, the detections already fired, and when it last moved.
struct Seen {
    device: String,
    fired: BTreeSet<String>,
    at: u64,
}

pub struct Streams {
    host: String,
    header_host: String,
    port: u16,
    links: [Option<WebSocket>; 2],
    retry_at: [u64; 2],
    backoff: [u64; 2],
    events: BTreeMap<String, Seen>,
}

impl Streams {
    pub fn new(host: &str, port: u16) -> Self {
        Streams {
            host: host.trim_start_matches('[').trim_end_matches(']').to_owned(),
            header_host: if port == 443 { host.to_owned() } else { format!("{host}:{port}") },
            port,
            links: [None, None],
            retry_at: [0; 2],
            backoff: [0; 2],
            events: BTreeMap::new(),
        }
    }
    pub fn up(&self) -> bool {
        self.links.iter().all(Option::is_some)
    }
    pub fn close(&mut self) {
        for link in &mut self.links {
            if let Some(mut ws) = link.take() {
                let _ = ws.close();
            }
        }
        self.events.clear();
    }
    fn open(&self, path: &str, key: &str) -> Result<WebSocket> {
        let conn = TcpConn::connect_tls(&self.host, self.port, tls(Trust::TrustOnFirstUse).no_hostname(), IO)?;
        let path = format!("{BASE}{path}");
        WebSocket::handshake_with_headers(conn, &self.header_host, &path, &[("X-API-Key", key)], IO, 4 << 20)
    }
    fn failed(&mut self, i: usize, now: u64) {
        self.links[i] = None;
        self.backoff[i] = (self.backoff[i] * 2).clamp(5_000, 300_000);
        self.retry_at[i] = now + self.backoff[i];
    }
}

/// `patch` over `dst`, objects key by key (the device stream sends only what changed).
fn merge(dst: &mut Value, patch: &Value) {
    match (dst, patch) {
        (Value::Object(dst), Value::Object(patch)) => {
            for (k, v) in patch {
                merge(dst.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (dst, patch) => *dst = patch.clone(),
    }
}

fn millis(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().filter(|x| *x >= 0.0).map(|x| x as u64))
}

impl Protect {
    pub(crate) fn listen(&mut self) -> Result<()> {
        if !self.ok {
            return Ok(());
        }
        let now = timers::now_ms();
        let was_up = self.streams.up();
        let mut touched = BTreeSet::new();
        for (i, path) in PATHS.iter().enumerate() {
            if self.streams.links[i].is_none() && now >= self.streams.retry_at[i] {
                match self.streams.open(path, &self.cfg.api_key) {
                    Ok(ws) => {
                        self.streams.links[i] = Some(ws);
                        self.streams.backoff[i] = 0;
                    }
                    Err(e) => {
                        if self.streams.backoff[i] == 0 {
                            warn!("UniFi Protect's live updates ({path}) didn't open: {e}");
                        }
                        self.streams.failed(i, now);
                    }
                }
            }
            for _ in 0..MAX_MESSAGES {
                let Some(ws) = self.streams.links[i].as_mut() else { break };
                match ws.recv(Duration::ZERO) {
                    Ok(None) => break,
                    Ok(Some(Message::Text(text))) => {
                        let Ok(msg) = serde_json::from_str::<Value>(&text) else { continue };
                        if i == 0 {
                            self.on_event(&msg, now, &mut touched)?
                        } else {
                            self.on_device(&msg, &mut touched)?
                        }
                    }
                    Ok(Some(Message::Binary(_))) => {}
                    Ok(Some(Message::Close)) | Err(_) => {
                        self.streams.failed(i, now);
                        if i == 0 {
                            self.release(|exp| exp > now + RING, &mut touched);
                        }
                        break;
                    }
                }
            }
        }
        self.release(|exp| exp <= now, &mut touched);
        self.streams.events.retain(|_, s| s.at + OPEN_FOR > now);
        if !touched.is_empty() {
            self.publish(Some(&touched))?;
        }
        if was_up != self.streams.up() {
            self.summary["live_updates"] = json!(self.streams.up());
            self.status.set("connected", self.summary.clone())?;
        }
        Ok(())
    }

    /// Let go of the holds `gone` picks, noting whose state that changes.
    fn release(&mut self, gone: impl Fn(u64) -> bool, touched: &mut BTreeSet<String>) {
        for (uid, holds) in &mut self.live.holds {
            let before = holds.len();
            holds.retain(|_, exp| !gone(*exp));
            if holds.len() != before {
                touched.insert(uid.split(':').next().unwrap_or_default().to_owned());
            }
        }
        self.live.holds.retain(|_, h| !h.is_empty());
    }

    fn on_device(&mut self, msg: &Value, touched: &mut BTreeSet<String>) -> Result<()> {
        let items: Vec<&Value> = match (&msg["item"], &msg["items"]) {
            (one @ Value::Object(_), _) => vec![one],
            (_, Value::Array(many)) => many.iter().collect(),
            _ => return Ok(()),
        };
        for item in items {
            let Some(id) = item["id"].as_str().filter(|s| model::ident(s)) else { continue };
            match msg["type"].as_str() {
                Some("remove") if self.objects.contains_key(id) && Some(id) != self.nvr.as_deref() => {
                    touched.remove(id);
                    self.drop_device(id)?;
                }
                Some("add")
                    if matches!(item["modelKey"].as_str(), Some("camera" | "light" | "sensor" | "chime"))
                        && self.objects.len() < crate::MAX_DEVICES =>
                {
                    self.objects.insert(id.to_owned(), item.clone());
                    touched.insert(id.to_owned());
                }
                Some("update") => {
                    if let Some(obj) = self.objects.get_mut(id) {
                        merge(obj, item);
                        touched.insert(id.to_owned());
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn on_event(&mut self, msg: &Value, now: u64, touched: &mut BTreeSet<String>) -> Result<()> {
        let e = &msg["item"];
        let (Some(id), Some(kind), Some(device)) = (e["id"].as_str(), e["type"].as_str(), e["device"].as_str()) else {
            return Ok(());
        };
        let Some(obj) = self.objects.get(device).filter(|o| o["modelKey"] == "camera") else { return Ok(()) };
        let subtypes: Vec<String> = match kind {
            "motion" => vec!["motion".into()],
            "ring" => vec!["ring".into()],
            "smartDetectZone" | "smartDetectLine" | "smartDetectLoiterZone" => {
                let does = model::smart_types(obj);
                let saw = e["smartDetectTypes"].as_array().cloned().unwrap_or_default();
                does.into_iter().filter(|t| saw.iter().any(|s| s == t)).map(str::to_owned).collect()
            }
            _ => return Ok(()),
        };
        if kind == "ring" && !model::doorbell(obj, &self.live, device) {
            self.live.rang.insert(device.to_owned());
        }
        let ended = millis(&e["end"]).is_some();
        let added = msg["type"] == "add";
        let start = millis(&e["start"]).unwrap_or(now);
        let seen = self.streams.events.entry(id.to_owned()).or_insert_with(|| Seen {
            device: device.to_owned(),
            fired: BTreeSet::new(),
            at: now,
        });
        if seen.device != device {
            return Ok(());
        }
        seen.at = now;
        let fresh: Vec<String> = subtypes.iter().filter(|s| !seen.fired.contains(*s)).cloned().collect();
        seen.fired.extend(fresh.iter().cloned());
        // Replays and events from long ago change state but don't fire triggers or ring.
        let recent = start + STALE >= now;
        for s in &subtypes {
            let holds = self.live.holds.entry(format!("{device}:{s}")).or_default();
            if kind == "ring" {
                if recent && fresh.contains(s) {
                    holds.insert(id.to_owned(), now + RING);
                }
            } else if !ended {
                holds.insert(id.to_owned(), now + OPEN_FOR);
            } else if added {
                holds.insert(id.to_owned(), now + PULSE);
            }
        }
        if ended && !added && kind != "ring" {
            for (uid, holds) in &mut self.live.holds {
                if uid.starts_with(&format!("{device}:")) && !uid.ends_with(":ring") {
                    holds.remove(id);
                }
            }
            self.streams.events.remove(id);
        }
        if self.streams.events.len() > MAX_EVENTS
            && let Some(oldest) = self.streams.events.iter().min_by_key(|(_, s)| s.at).map(|(k, _)| k.clone())
        {
            self.streams.events.remove(&oldest);
        }
        touched.insert(device.to_owned());
        let fire: Vec<String> = if recent { fresh } else { vec![] };
        if fire.is_empty() {
            return Ok(());
        }
        let when = model::stamp(start);
        for s in &fire {
            let uid = if s == "ring" { format!("{device}:doorbell") } else { format!("{device}:detection") };
            self.live.last.insert(uid, (when.clone(), s.clone()));
        }
        // Publish first so the event entity (a first ring adds one) carries the trigger.
        self.publish(Some(&BTreeSet::from([device.to_owned()])))?;
        for s in fire {
            let (uid, kind, subtype) = if s == "ring" {
                (format!("{device}:doorbell"), "pressed", "doorbell".to_owned())
            } else {
                (format!("{device}:detection"), "detected", s)
            };
            let Some((entity, _)) = self.entities.get(&uid) else { continue };
            let data = json!({"device_trigger": true, "domain": DOMAIN, "entity_id": entity.id,
                "type": kind, "subtype": subtype, "camera_id": device, "event_id": id});
            events::fire("unifi_protect_event", &data)?;
        }
        Ok(())
    }
}
