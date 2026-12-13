//! A simulated UniFi Protect console's Integration API (`/proxy/protect/integration/v1`), shaped
//! after the official 7.2.105 OpenAPI schema: `meta/info`, `nvrs`, `cameras`, `lights`,
//! `sensors`, `chimes`, a camera's `rtsps-stream` (GET and POST), and the `subscribe/events` and
//! `subscribe/devices` WebSockets over TLS on 443, which send whatever a test queued with
//! [`Protect::event`] and [`Protect::device`]. Every call wants the `X-API-Key` header.
//!
//! The console holds a G4 Doorbell Pro (with its package camera) and a G5 Bullet, a
//! floodlight, a door sensor and a chime.

use super::wsserver::{client_frames, text_frame, upgrade};
use runewatt_lan::{ConnInfo, FakeHttp, FakeNet, FakeTcpSession, Req, Resp};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const BASE: &str = "/proxy/protect/integration/v1";
pub const KEY: &str = "protect-key";
pub const NVR: &str = "66b2f1a8004c5e03e4000400";
pub const DOORBELL: &str = "66b2f1a8004c5e03e4000401";
pub const BULLET: &str = "66b2f1a8004c5e03e4000402";
pub const LIGHT: &str = "66b2f1a8004c5e03e4000403";
pub const SENSOR: &str = "66b2f1a8004c5e03e4000404";
pub const CHIME: &str = "66b2f1a8004c5e03e4000405";
/// The streams, in the order the plugin's WebSockets name them.
pub const EVENTS: usize = 0;
pub const DEVICES: usize = 1;

pub struct State {
    pub key: String,
    pub nvr: Value,
    pub cameras: Vec<Value>,
    pub lights: Vec<Value>,
    pub sensors: Vec<Value>,
    pub chimes: Vec<Value>,
    /// Camera id → quality → RTSP alias, for the streams turned on.
    pub streams: BTreeMap<String, BTreeMap<String, String>>,
    pub requests: Vec<Req>,
    /// Every call answers this status.
    pub failure: Option<u16>,
    /// Answer like a console without Protect: its web app's page, for every path.
    pub not_protect: bool,
    /// WebSockets opened, by stream.
    pub opened: [u32; 2],
    /// Upgrades refused for a missing or wrong key.
    pub refused: u32,
    /// Messages waiting to go out, by stream.
    pub queued: [Vec<String>; 2],
    /// Hang up every open WebSocket.
    pub hangup: bool,
}

#[derive(Clone)]
pub struct Protect(pub Arc<Mutex<State>>);

impl Default for Protect {
    fn default() -> Self {
        Self::new()
    }
}

impl Protect {
    pub fn new() -> Self {
        Protect(Arc::new(Mutex::new(State {
            key: KEY.into(),
            nvr: json!({"id": NVR, "modelKey": "nvr", "name": "Garage NVR", "type": "UNVR",
                "guid": "nvr-guid", "mac": "68D79A6B794E", "doorbellSettings": {},
                "armMode": {"status": "disabled", "armProfileId": null, "armedAt": null, "willBeArmedAt": null,
                    "breachDetectedAt": null, "breachEventCount": 0, "breachTriggerEventId": null, "breachEventId": null}}),
            cameras: vec![
                Self::camera(
                    DOORBELL,
                    "Front door",
                    "UVC G4 Doorbell Pro",
                    "F4E2C6719D54",
                    true,
                    &["person", "package"],
                ),
                Self::camera(
                    BULLET,
                    "Driveway",
                    "UVC G5 Bullet",
                    "7483C28F0EC2",
                    false,
                    &["person", "vehicle", "animal"],
                ),
            ],
            lights: vec![json!({"id": LIGHT, "modelKey": "light", "state": "CONNECTED", "name": "Side yard",
                "type": "UP FloodLight", "mac": "7483C28F0E01", "lightModeSettings": {"mode": "motion", "enableAt": "dark"},
                "lightDeviceSettings": {}, "isDark": true, "isLightOn": false, "isLightForceEnabled": false,
                "lastMotion": null, "isPirMotionDetected": false, "camera": null})],
            sensors: vec![json!({"id": SENSOR, "modelKey": "sensor", "state": "CONNECTED", "name": "Back door",
                "type": "UFP-SENSE", "mac": "7483C28F0E02", "mountType": "door",
                "batteryStatus": {"percentage": 80, "isLow": false},
                "stats": {"light": {"value": 12.0, "status": "neutral"}, "humidity": {"value": 41.5, "status": "safe"},
                    "temperature": {"value": 21.25, "status": "safe"}},
                "lightSettings": {"isEnabled": true}, "humiditySettings": {"isEnabled": true},
                "temperatureSettings": {"isEnabled": true}, "motionSettings": {"isEnabled": true},
                "isOpened": false, "openStatusChangedAt": null, "isMotionDetected": false, "motionDetectedAt": null,
                "leakDetectedAt": null, "externalLeakDetectedAt": null, "tamperingDetectedAt": null,
                "wirelessConnectionState": {"signalState": {}, "batteryStatus": {"percentage": 78, "isLow": false},
                    "bridge": null}})],
            chimes: vec![json!({"id": CHIME, "modelKey": "chime", "state": "CONNECTED", "name": "Hall chime",
                "type": "UP Chime", "mac": "7483C28F0E03", "cameraIds": [DOORBELL], "ringSettings": []})],
            streams: BTreeMap::new(),
            requests: vec![],
            failure: None,
            not_protect: false,
            opened: [0; 2],
            refused: 0,
            queued: [vec![], vec![]],
            hangup: false,
        })))
    }

    pub fn camera(id: &str, name: &str, model: &str, mac: &str, package: bool, smart: &[&str]) -> Value {
        json!({"id": id, "modelKey": "camera", "state": "CONNECTED", "name": name, "type": model,
            "guid": format!("guid-{id}"), "mac": mac, "isMicEnabled": true, "osdSettings": {}, "ledSettings": {},
            "lcdMessage": null, "micVolume": 50, "activePatrolSlot": null, "videoMode": "default", "hdrType": "auto",
            "hasPackageCamera": package,
            "featureFlags": {"supportFullHdSnapshot": true, "hasHdr": true, "smartDetectTypes": smart,
                "smartDetectAudioTypes": [], "videoModes": ["default"], "hasMic": true, "hasLedStatus": true,
                "hasSpeaker": package},
            "smartDetectSettings": {"objectTypes": smart, "audioTypes": []}})
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Queue an events-stream message: `{"type": kind, "item": item}`.
    pub fn event(&self, kind: &str, item: Value) {
        self.state().queued[EVENTS].push(json!({"type": kind, "item": item}).to_string());
    }

    /// Queue a devices-stream message.
    pub fn device(&self, kind: &str, item: Value) {
        self.state().queued[DEVICES].push(json!({"type": kind, "item": item}).to_string());
    }

    /// This console at `ip`: the API over HTTPS and the WebSockets on 443.
    pub fn register(&self, net: FakeNet, ip: &str) -> FakeNet {
        let console = self.clone();
        net.http(ip, self.clone()).tcp_with(ip, 443, move |info: &ConnInfo| {
            info.tls.then(|| {
                Box::new(Session { console: console.clone(), buf: vec![], stream: None, closed: false })
                    as Box<dyn FakeTcpSession>
            })
        })
    }
}

impl FakeHttp for Protect {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.state();
        s.requests.push(r.clone());
        assert_eq!(r.scheme, "https");
        if s.not_protect {
            return Resp::text(200, "<!doctype html><html><title>UniFi OS</title></html>");
        }
        if let Some(code) = s.failure {
            return Resp::text(code, "protect-key secret response body");
        }
        if r.header("X-API-Key") != Some(s.key.as_str()) {
            return Resp::json(401, &json!({"error": {"code": 401, "message": "Unauthorized"}}));
        }
        let Some(path) = r.path.strip_prefix(BASE) else { return Resp::not_found() };
        if let Some(camera) = path.strip_prefix("/cameras/").and_then(|p| p.strip_suffix("/rtsps-stream")) {
            if !s.cameras.iter().any(|c| c["id"] == camera) {
                return Resp::json(404, &json!({"error": {"code": 404, "message": "Not found"}}));
            }
            let qualities = ["high", "medium", "low", "package"];
            if r.method == "POST" {
                let body = r.json();
                let wanted: Vec<String> = body["qualities"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|q| q.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default();
                assert!(!wanted.is_empty() && wanted.iter().all(|q| qualities.contains(&q.as_str())), "{body}");
                assert_eq!(body.as_object().map(serde_json::Map::len), Some(1), "no other properties: {body}");
                let made = s.streams.entry(camera.to_owned()).or_default();
                let mut out = json!({});
                for q in wanted {
                    let alias = made.entry(q.clone()).or_insert_with(|| format!("{}{q}", &camera[20..])).clone();
                    out[q] = json!(format!("rtsps://192.168.1.8:7441/{alias}?enableSrtp"));
                }
                return Resp::json(200, &out);
            }
            assert_eq!(r.method, "GET");
            let made = s.streams.get(camera);
            let out: serde_json::Map<String, Value> = qualities
                .iter()
                .map(|q| {
                    let url = made.and_then(|m| m.get(*q)).map(|a| format!("rtsps://192.168.1.8:7441/{a}?enableSrtp"));
                    (q.to_string(), json!(url))
                })
                .collect();
            return Resp::json(200, &Value::Object(out));
        }
        assert_eq!(r.method, "GET", "{}", r.path);
        match path {
            "/meta/info" => Resp::json(200, &json!({"applicationVersion": "6.1.79"})),
            "/nvrs" => Resp::json(200, &s.nvr),
            "/cameras" => Resp::json(200, &json!(s.cameras)),
            "/lights" => Resp::json(200, &json!(s.lights)),
            "/sensors" => Resp::json(200, &json!(s.sensors)),
            "/chimes" => Resp::json(200, &json!(s.chimes)),
            _ => Resp::json(404, &json!({"error": {"code": 404, "message": "Not found"}})),
        }
    }
}

struct Session {
    console: Protect,
    buf: Vec<u8>,
    stream: Option<usize>,
    closed: bool,
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.buf.extend_from_slice(data);
        if self.stream.is_some() {
            for (op, _) in client_frames(&mut self.buf)? {
                if op == 0x8 {
                    self.closed = true;
                }
            }
            return Some(vec![]);
        }
        let end = self.buf.windows(4).position(|w| w == b"\r\n\r\n");
        let Some(end) = end else { return Some(vec![]) };
        let head = String::from_utf8_lossy(&self.buf[..end]).to_string();
        let mut s = self.console.state();
        let keyed = head.lines().any(|l| {
            l.split_once(':').is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case("x-api-key") && v.trim() == s.key)
        });
        match upgrade(&mut self.buf)? {
            Ok(_) if !keyed => {
                s.refused += 1;
                self.closed = true;
                Some(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_vec())
            }
            Ok((path, resp)) => {
                let stream = match path.strip_prefix(BASE) {
                    Some("/subscribe/events") => EVENTS,
                    Some("/subscribe/devices") => DEVICES,
                    _ => {
                        self.closed = true;
                        return Some(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec());
                    }
                };
                s.opened[stream] += 1;
                self.stream = Some(stream);
                Some(resp)
            }
            Err(resp) => Some(resp),
        }
    }

    fn poll(&mut self) -> Vec<u8> {
        let mut s = self.console.state();
        if s.hangup {
            self.closed = true;
        }
        match self.stream {
            Some(i) if !self.closed => s.queued[i].drain(..).flat_map(|m| text_frame(&m)).collect(),
            _ => vec![],
        }
    }

    fn is_closed(&self) -> bool {
        self.closed
    }
}
