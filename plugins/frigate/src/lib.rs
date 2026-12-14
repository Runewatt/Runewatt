//! Frigate, the open-source NVR with on-device object detection: each Frigate camera as a
//! `camera` (live video through Frigate's own go2rtc restream, and its latest picture), whether
//! a person, car or other tracked object is in view of each camera and in each zone, how many,
//! and Frigate's own health (camera and detection rates, the detector's speed, storage).
//!
//! It reads Frigate's HTTP API: `/api/config` (cameras, what each tracks, zones, restreams),
//! `/api/events?in_progress=1` every `poll_seconds` (objects in view right now) and
//! `/api/stats` every minute. Frigate's unauthenticated port (5000) needs nothing; its
//! authenticated port (8971, HTTPS with its own certificate) takes a user name and password,
//! signs in with `POST /api/login` and sends the `frigate_token` cookie it gets, signing in
//! again when Frigate stops taking it.
//!
//! Video: the core relays `rtsp://<host>:8554/<camera>` (go2rtc's restream) for cameras that
//! have one, and fetches snapshots from `/api/<camera>/latest.jpg`, with the session cookie when
//! signed in. Turning detection or recording on and off goes through Frigate's MQTT and isn't
//! offered here.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const TIMEOUT: Duration = Duration::from_secs(8);
const MISSES: u32 = 3;
const RTSP_PORT: u16 = 8554;
/// HA's `CameraEntityFeature.STREAM`.
const SUPPORT_STREAM: u32 = 2;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    rtsp_username: String,
    #[serde(default)]
    rtsp_password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    2
}

/// `scheme://host:port` from what was typed: no scheme means `http`, or `https` for Frigate's
/// authenticated port 8971; no port means 5000 (8971 with `https`).
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let (scheme, rest) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            (Some(s.to_ascii_lowercase()), r)
        }
        Some(_) => return None,
        None => (None, h),
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) || authority.contains('@') {
        return None;
    }
    let has_port = authority.rsplit_once(':').is_some_and(|(h, p)| !h.ends_with(':') && p.parse::<u16>().is_ok())
        && !(authority.starts_with('[') && authority.ends_with(']'));
    let scheme = scheme.unwrap_or_else(|| if authority.ends_with(":8971") { "https".into() } else { "http".into() });
    Some(match (has_port, scheme.as_str()) {
        (true, _) => format!("{scheme}://{authority}"),
        (false, "https") => format!("https://{authority}:8971"),
        (false, _) => format!("http://{authority}:5000"),
    })
}

/// The host part of a base URL (`[::1]` keeps its brackets).
pub fn host_of(base: &str) -> &str {
    let a = base.split_once("://").map_or(base, |x| x.1);
    match a.strip_prefix('[') {
        Some(r) => &a[..r.find(']').map_or(a.len(), |i| i + 2)],
        None => a.split(':').next().unwrap_or(a),
    }
}

/// A slug for ids: lowercase letters and digits joined by `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').chars().take(64).collect()
}

/// `front_door` → `Front door`.
pub fn title(s: &str) -> String {
    let t = s.replace(['_', '-'], " ");
    let mut c = t.trim().chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Userinfo for a URL: everything but unreserved characters percent-encoded.
pub fn userinfo(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The `frigate_token` cookie from a `Set-Cookie` header.
pub fn token_of(set_cookie: &str) -> Option<String> {
    set_cookie
        .split([';', ','])
        .map(str::trim)
        .find_map(|p| p.strip_prefix("frigate_token="))
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// A camera from `/api/config`.
#[derive(Debug, Clone, PartialEq)]
pub struct CamCfg {
    pub name: String,
    pub track: Vec<String>,
    /// Zone name and the objects it watches.
    pub zones: Vec<(String, Vec<String>)>,
    pub restream: bool,
    pub recording: bool,
}

/// The enabled cameras in `/api/config`, sorted by name.
pub fn cameras_of(config: &Value) -> Vec<CamCfg> {
    let streams = config["go2rtc"]["streams"].as_object();
    let mut out: Vec<CamCfg> = config["cameras"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, c)| c["enabled"].as_bool() != Some(false))
        .map(|(name, c)| {
            let strings = |v: &Value| -> Vec<String> {
                v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
            };
            let mut track = strings(&c["objects"]["track"]);
            if track.is_empty() {
                track.push("person".into());
            }
            let zones = c["zones"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(z, zc)| {
                    let mut objs = strings(&zc["objects"]);
                    objs.retain(|o| track.contains(o));
                    (z.clone(), if objs.is_empty() { track.clone() } else { objs })
                })
                .collect();
            CamCfg {
                name: name.clone(),
                track,
                zones,
                restream: streams.is_some_and(|s| s.contains_key(name)),
                recording: c["record"]["enabled"].as_bool() == Some(true),
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Objects in view right now from `/api/events?in_progress=1`: counts by (camera, label) and
/// by (camera, zone, label). False positives and finished events don't count.
#[derive(Default, Debug, PartialEq)]
pub struct InView {
    pub cams: BTreeMap<(String, String), u32>,
    pub zones: BTreeMap<(String, String, String), u32>,
}

pub fn in_view(events: &Value) -> InView {
    let mut v = InView::default();
    for e in events.as_array().into_iter().flatten() {
        if e["false_positive"].as_bool() == Some(true) || !e["end_time"].is_null() {
            continue;
        }
        let (Some(cam), Some(label)) = (e["camera"].as_str(), e["label"].as_str()) else { continue };
        *v.cams.entry((cam.into(), label.into())).or_default() += 1;
        let zones: BTreeSet<&str> = e["zones"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        for z in zones {
            *v.zones.entry((cam.into(), z.into(), label.into())).or_default() += 1;
        }
    }
    v
}

/// One object a camera or zone watches: whether it's there and how many.
struct Watch {
    cam: String,
    zone: Option<String>,
    label: String,
    seen: Entity,
    count: Entity,
}

struct Cam {
    cfg: CamCfg,
    camera: Entity,
    info: DeviceInfo,
}

struct Frigate {
    cfg: Cfg,
    base: String,
    token: Option<String>,
    server: DeviceInfo,
    cams: Vec<Cam>,
    watches: Vec<Watch>,
    stats: BTreeMap<String, Entity>,
    misses: u32,
    ticks: u64,
    poll: Duration,
}

impl Frigate {
    fn send(&self, req: Request) -> Result<Response> {
        let req = match &self.token {
            Some(t) => req.header("Cookie", format!("frigate_token={t}")),
            None => req,
        };
        req.timeout(TIMEOUT).send_lan(Trust::TrustOnFirstUse)
    }

    fn login(&mut self) -> Result<()> {
        self.token = None;
        let r = self.send(
            Request::post(format!("{}/api/login", self.base))
                .json(&json!({ "user": self.cfg.username, "password": self.cfg.password }))?,
        )?;
        if r.status == 401 || r.status == 400 {
            return Err(Error::needs_setup(format!("Frigate at {} refused the user name or password", self.base)));
        }
        let r = r.error_for_status().map_err(|e| Error::msg(format!("signing in to Frigate: {e}")))?;
        self.token = r.header("set-cookie").and_then(token_of);
        if self.token.is_none() {
            bail!("Frigate at {} signed in without giving a session", self.base);
        }
        Ok(())
    }

    /// A GET under `/api`, signing in again once if Frigate stops taking the session.
    fn get(&mut self, path: &str) -> Result<Value> {
        let url = format!("{}/api{path}", self.base);
        let mut r = self.send(Request::get(&url))?;
        if r.status == 401 && !self.cfg.username.is_empty() {
            self.login()?;
            r = self.send(Request::get(&url))?;
        }
        if r.status == 401 {
            return Err(Error::invalid(format!(
                "Frigate at {} wants a user name and password (its port 8971); or use its port 5000",
                self.base
            )));
        }
        r.error_for_status()?.json()
    }

    fn load(&mut self) -> Result<()> {
        let config = self.get("/config")?;
        let found = cameras_of(&config);
        if found.is_empty() {
            warn!("Frigate at {} has no enabled cameras", self.base);
        }
        for c in found {
            if let Some(have) = self.cams.iter_mut().find(|x| x.cfg.name == c.name) {
                have.cfg = c;
            } else {
                self.add(c)?;
            }
        }
        Ok(())
    }

    fn add(&mut self, c: CamCfg) -> Result<()> {
        let key = slug(&c.name);
        let name = title(&c.name);
        let info = DeviceInfo::new(format!("frigate:{key}"), &name).manufacturer("Frigate").model("Camera");
        let d = EntityDescription::new("camera", format!("frigate_{key}")).name(&name).device(&info);
        let camera = Entity::register(d, camera_state(&c), camera_attrs(&c))?;
        let mut watches = vec![];
        let watch = |zone: Option<&str>, label: &str, dev: &DeviceInfo| -> Result<Watch> {
            let (uid, what) = match zone {
                Some(z) => (format!("frigate_{key}_{}_{}", slug(z), slug(label)), format!("{} {label}", title(z))),
                None => (format!("frigate_{key}_{}", slug(label)), format!("{name} {label}")),
            };
            let seen = Entity::register(
                EntityDescription::new("binary_sensor", format!("{uid}_occupancy"))
                    .name(format!("{what} occupancy"))
                    .device_class("occupancy")
                    .icon(icon_for(label))
                    .device(dev),
                "off",
                json!({ "device_class": "occupancy", "count": 0 }),
            )?;
            let count = Entity::register(
                EntityDescription::new("sensor", format!("{uid}_count"))
                    .name(format!("{what} count"))
                    .state_class("measurement")
                    .icon(icon_for(label))
                    .device(dev),
                "0",
                json!({ "state_class": "measurement" }),
            )?;
            Ok(Watch { cam: c.name.clone(), zone: zone.map(str::to_string), label: label.to_string(), seen, count })
        };
        for l in &c.track {
            watches.push(watch(None, l, &info)?);
        }
        for (z, objs) in &c.zones {
            for l in objs {
                watches.push(watch(Some(z), l, &info)?);
            }
        }
        self.watches.extend(watches);
        self.cams.push(Cam { cfg: c, camera, info });
        Ok(())
    }

    fn poll_events(&mut self) -> Result<()> {
        let events = self.get("/events?in_progress=1&limit=200")?;
        let v = in_view(&events);
        for w in &mut self.watches {
            let n = match &w.zone {
                Some(z) => v.zones.get(&(w.cam.clone(), z.clone(), w.label.clone())),
                None => v.cams.get(&(w.cam.clone(), w.label.clone())),
            }
            .copied()
            .unwrap_or(0);
            if w.count.state() != Some(n.to_string().as_str()) {
                w.seen.set(if n > 0 { "on" } else { "off" }, json!({ "device_class": "occupancy", "count": n }))?;
                w.count.set(&n.to_string(), json!({ "state_class": "measurement" }))?;
            }
        }
        Ok(())
    }

    fn stat(&mut self, key: String, name: String, value: f64, unit: &str, dev: Option<DeviceInfo>) -> Result<()> {
        let state = format!("{}", (value * 10.0).round() / 10.0);
        let attrs = json!({ "unit_of_measurement": unit, "state_class": "measurement" });
        if let Some(e) = self.stats.get_mut(&key) {
            e.set(&state, attrs)?;
            return Ok(());
        }
        let d = EntityDescription::new("sensor", format!("frigate_{key}"))
            .name(name)
            .unit(unit)
            .state_class("measurement")
            .diagnostic()
            .device(dev.as_ref().unwrap_or(&self.server));
        self.stats.insert(key, Entity::register(d, &state, attrs)?);
        Ok(())
    }

    fn poll_stats(&mut self) -> Result<()> {
        let s = self.get("/stats")?;
        let cams: Vec<(String, String, DeviceInfo)> =
            self.cams.iter().map(|c| (c.cfg.name.clone(), title(&c.cfg.name), c.info.clone())).collect();
        for (cam, name, info) in cams {
            let st = &s["cameras"][&cam];
            if let Some(f) = st["camera_fps"].as_f64() {
                self.stat(
                    format!("{}_camera_fps", slug(&cam)),
                    format!("{name} camera fps"),
                    f,
                    "fps",
                    Some(info.clone()),
                )?;
            }
            if let Some(f) = st["detection_fps"].as_f64() {
                self.stat(
                    format!("{}_detection_fps", slug(&cam)),
                    format!("{name} detection fps"),
                    f,
                    "fps",
                    Some(info),
                )?;
            }
        }
        for (det, d) in s["detectors"].as_object().into_iter().flatten() {
            if let Some(ms) = d["inference_speed"].as_f64() {
                self.stat(
                    format!("{}_inference_speed", slug(det)),
                    format!("Frigate {det} inference speed"),
                    ms,
                    "ms",
                    None,
                )?;
            }
        }
        for (path, d) in s["service"]["storage"].as_object().into_iter().flatten() {
            if !path.contains("recordings") {
                continue;
            }
            if let (Some(used), Some(total)) = (d["used"].as_f64(), d["total"].as_f64())
                && total > 0.0
            {
                self.stat(
                    "storage_used".into(),
                    "Frigate recordings storage used".into(),
                    used / total * 100.0,
                    "%",
                    None,
                )?;
            }
        }
        // Each camera comes and goes with its stats.
        let live: BTreeSet<String> = s["cameras"].as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect();
        for c in &mut self.cams {
            let state =
                if live.is_empty() || live.contains(&c.cfg.name) { camera_state(&c.cfg) } else { "unavailable" };
            if c.camera.state() != Some(state) {
                if state == "unavailable" {
                    c.camera.unavailable()?;
                } else {
                    c.camera.set(state, camera_attrs(&c.cfg))?;
                }
            }
        }
        Ok(())
    }

    fn all_unavailable(&mut self) -> Result<()> {
        for c in &mut self.cams {
            c.camera.unavailable()?;
        }
        for w in &mut self.watches {
            w.seen.unavailable()?;
            w.count.unavailable()?;
        }
        for e in self.stats.values_mut() {
            e.unavailable()?;
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        let secs = self.poll.as_secs().max(1);
        let (reload, stats) = ((600 / secs).max(1), (60 / secs).max(1));
        let (t, down) = (self.ticks, self.misses >= MISSES);
        let r = (|| -> Result<()> {
            if down || (t > 0 && t.is_multiple_of(reload)) {
                self.load()?;
            }
            self.poll_events()?;
            if down || t.is_multiple_of(stats) {
                self.poll_stats()?;
            }
            Ok(())
        })();
        self.ticks += 1;
        match r {
            Ok(()) => {
                if self.misses >= MISSES {
                    info!("Frigate at {} answers again", self.base);
                }
                self.misses = 0;
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("Frigate at {} isn't answering: {e}", self.base);
                    self.all_unavailable()?;
                }
            }
        }
        Ok(())
    }
}

fn camera_state(c: &CamCfg) -> &'static str {
    if c.recording { "recording" } else { "idle" }
}

fn camera_attrs(c: &CamCfg) -> Value {
    let mut a = json!({ "brand": "Frigate", "supported_features": 0 });
    if c.restream {
        a["supported_features"] = json!(SUPPORT_STREAM);
        a["frontend_stream_type"] = json!("web_rtc");
    }
    a
}

fn icon_for(label: &str) -> &'static str {
    match label {
        "person" => "mdi:account",
        "car" | "motorcycle" | "bus" | "truck" => "mdi:car",
        "bicycle" => "mdi:bicycle",
        "dog" => "mdi:dog",
        "cat" => "mdi:cat",
        "bird" => "mdi:bird",
        "package" => "mdi:package-variant-closed",
        "face" => "mdi:face-recognition",
        "license_plate" => "mdi:card-text",
        _ => "mdi:eye",
    }
}

impl Plugin for Frigate {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let base = base_url(&cfg.host).ok_or_else(|| {
            Error::invalid(format!("{:?} isn't a Frigate address (like 192.168.1.20:5000)", cfg.host))
        })?;
        if cfg.username.is_empty() != cfg.password.is_empty() {
            return Err(Error::invalid("give both a user name and a password, or neither"));
        }
        let poll = Duration::from_secs(cfg.poll_seconds.clamp(1, 60));
        let server = DeviceInfo::new("frigate:server", "Frigate").manufacturer("Frigate").model("NVR");
        let mut me = Frigate {
            cfg,
            base,
            token: None,
            server,
            cams: vec![],
            watches: vec![],
            stats: BTreeMap::new(),
            misses: 0,
            ticks: 0,
            poll,
        };
        if !me.cfg.username.is_empty() {
            me.login()?;
        }
        let version = me
            .send(Request::get(format!("{}/api/version", me.base)))
            .ok()
            .filter(|r| r.status == 200)
            .and_then(|r| r.text().ok())
            .map(|v| v.trim().split('-').next().unwrap_or("").to_string())
            .filter(|v| !v.is_empty() && v.len() < 40);
        if let Some(v) = version {
            me.server = me.server.clone().sw_version(v);
        }
        me.load().map_err(|e| Error::msg(format!("Frigate at {} didn't answer: {e}", me.base)))?;
        me.tick()?;
        info!("Frigate at {}: {} cameras", me.base, me.cams.len());
        timers::every("poll", poll)?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.tick()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if !call.is("camera", "stream_source") {
            return Err(call.unsupported());
        }
        let eid = call.entity_ids.first().cloned().unwrap_or_default();
        let Some(c) = self.cams.iter().find(|c| c.camera.id == eid).map(|c| c.cfg.clone()) else {
            return Err(Error::invalid(format!("no Frigate camera {eid}")));
        };
        if !self.cfg.username.is_empty() && self.token.is_none() {
            self.login()?;
        }
        let name = userinfo(&c.name);
        let mut a = json!({ "snapshot_url": format!("{}/api/{name}/latest.jpg?h=720", self.base) });
        if c.restream {
            let login = match (self.cfg.rtsp_username.as_str(), self.cfg.rtsp_password.as_str()) {
                ("", _) => String::new(),
                (u, p) => format!("{}:{}@", userinfo(u), userinfo(p)),
            };
            a["stream_url"] = json!(format!("rtsp://{login}{}:{RTSP_PORT}/{name}", host_of(&self.base)));
        }
        if let Some(t) = &self.token {
            a["snapshot_headers"] = json!({ "Cookie": format!("frigate_token={t}") });
        }
        Ok(Some(a))
    }
}

export_plugin!(Frigate);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.20").as_deref(), Some("http://192.168.1.20:5000"));
        assert_eq!(base_url("frigate.local:8971").as_deref(), Some("https://frigate.local:8971"));
        assert_eq!(base_url("https://nvr").as_deref(), Some("https://nvr:8971"));
        assert_eq!(base_url("http://nvr:8080/").as_deref(), Some("http://nvr:8080"));
        assert_eq!(base_url("[fd00::5]").as_deref(), Some("http://[fd00::5]:5000"));
        assert_eq!(base_url("ftp://nvr"), None);
        assert_eq!(base_url("a@b"), None);
        assert_eq!(host_of("https://frigate.local:8971"), "frigate.local");
        assert_eq!(host_of("http://[fd00::5]:5000"), "[fd00::5]");
        assert_eq!(title("front_door"), "Front door");
        assert_eq!(userinfo("p@ss"), "p%40ss");
        assert_eq!(token_of("frigate_token=eyJ.a.b; Path=/; HttpOnly; SameSite=lax").as_deref(), Some("eyJ.a.b"));
        assert_eq!(token_of("other=1"), None);
    }

    #[test]
    fn reads_the_config() {
        let config = json!({
            "go2rtc": { "streams": { "front_door": ["rtsp://..."] } },
            "cameras": {
                "front_door": {
                    "enabled": true,
                    "objects": { "track": ["person", "car"] },
                    "record": { "enabled": true },
                    "zones": { "porch": { "objects": ["person", "dog"] }, "drive": { "objects": [] } }
                },
                "garage": { "objects": { "track": [] } },
                "old": { "enabled": false }
            }
        });
        let c = cameras_of(&config);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].name, "front_door");
        assert!(c[0].restream && c[0].recording);
        assert_eq!(
            c[0].zones,
            vec![
                ("drive".to_string(), vec!["person".to_string(), "car".to_string()]),
                ("porch".to_string(), vec!["person".to_string()]),
            ]
        );
        assert_eq!(c[1].track, ["person"]);
        assert!(!c[1].restream);
    }

    #[test]
    fn counts_what_is_in_view() {
        let events = json!([
            { "camera": "front_door", "label": "person", "zones": ["porch"], "end_time": null, "false_positive": false },
            { "camera": "front_door", "label": "person", "zones": [], "end_time": null, "false_positive": null },
            { "camera": "front_door", "label": "car", "zones": [], "end_time": 1700000000.0 },
            { "camera": "garage", "label": "person", "zones": [], "end_time": null, "false_positive": true }
        ]);
        let v = in_view(&events);
        assert_eq!(v.cams.get(&("front_door".into(), "person".into())), Some(&2));
        assert_eq!(v.cams.len(), 1);
        assert_eq!(v.zones.get(&("front_door".into(), "porch".into(), "person".into())), Some(&1));
    }
}
