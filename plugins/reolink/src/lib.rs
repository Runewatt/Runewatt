//! Reolink cameras, doorbells and NVRs through their local HTTP API: live video, motion and the
//! camera's own person, vehicle, animal and package detection, doorbell presses, and the
//! spotlight, infrared lights and siren on models that have them. An NVR or Home Hub shows each
//! camera on it as its own device.
//!
//! The API is JSON posted to `/cgi-bin/api.cgi`: `Login` with the user name and password gives a
//! session token (an hour's lease, renewed five minutes before it ends), and every later command
//! carries it in the query. Commands go in batches, one array per request, and each answer says
//! by itself whether it worked (`code` 0, or an `error` with Reolink's `rspCode`).
//!
//! Recent firmware serves the API over HTTPS only, with the camera's own certificate; it's trusted
//! on first use. A typed `http://` address uses plain HTTP.
//!
//! Video is RTSP, which Runewatt relays itself: when someone opens a camera, the core asks this
//! plugin (`camera.stream_source`) and gets the stream address and the login, and a snapshot
//! address with the current session token. None of it is ever an entity attribute. RTSP is off
//! by default on some models; with `open_ports` on (the default) the plugin turns it on.
//!
//! Motion is polled (`GetEvents`, or `GetMdState` and `GetAiState` on firmware without it) every
//! `poll_seconds`.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::BTreeMap;

const TIMEOUT: Duration = Duration::from_secs(8);
/// Polls in a row a device can miss before its entities show as unavailable.
const MISSES: u32 = 3;
/// Log in again when the token has less than this left.
const RENEW_MS: u64 = 300_000;
/// How often channel status, lights and devices that weren't reachable are checked again.
const SLOW: Duration = Duration::from_secs(60);
/// HA's `CameraEntityFeature.STREAM`.
const SUPPORT_STREAM: u32 = 2;
/// HA's `SirenEntityFeature`: turn on, turn off.
const SIREN_FEATURES: u32 = 1 | 2;

/// What the camera's AI detection calls each kind, and how it's named here.
pub const AI_KINDS: [(&str, &str, &str); 5] = [
    ("people", "person", "Person"),
    ("vehicle", "vehicle", "Vehicle"),
    ("dog_cat", "animal", "Animal"),
    ("face", "face", "Face"),
    ("package", "package", "Package"),
];

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "admin")]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default = "yes")]
    open_ports: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn admin() -> String {
    "admin".into()
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    2
}

/// The addresses to try for what was typed: `192.168.1.40` tries HTTPS, then HTTP; a typed
/// scheme is kept. `None` for what can't be an address.
pub fn bases(host: &str) -> Option<Vec<String>> {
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
    Some(match scheme {
        Some(s) => vec![format!("{s}://{authority}")],
        None => vec![format!("https://{authority}"), format!("http://{authority}")],
    })
}

/// The host part of a base (`https://192.168.1.40:8443` → `192.168.1.40`), for the RTSP address.
pub fn host_of(base: &str) -> String {
    let rest = base.split_once("://").map_or(base, |(_, r)| r);
    if let Some(v6) = rest.strip_prefix('[') {
        return format!("[{}]", v6.split(']').next().unwrap_or(""));
    }
    rest.split(':').next().unwrap_or(rest).to_string()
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

/// `user:pass` made safe for the userinfo part of an RTSP URL.
fn userinfo(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// One answer in a batch: its value, or Reolink's error code and text.
pub fn answer(v: &Value) -> std::result::Result<&Value, (i64, String)> {
    if v["code"].as_i64() == Some(0) {
        return Ok(&v["value"]);
    }
    let e = &v["error"];
    Err((e["rspCode"].as_i64().unwrap_or(-1), e["detail"].as_str().unwrap_or("error").to_string()))
}

/// Codes that mean the session is gone and a new login will fix it.
pub fn session_gone(code: i64) -> bool {
    matches!(code, -6 | -21)
}

/// Codes that mean the user name or password is wrong (or locked out for a while).
pub fn bad_login(code: i64, detail: &str) -> bool {
    matches!(code, -7 | -27 | -501 | -502 | -503 | -506)
        || ["invalid user", "login failed", "password wrong", "locked"].iter().any(|d| detail.contains(d))
}

/// Detections from a `GetEvents` value: `md`, each `ai` kind and `visitor`, as
/// `(key, name, device class, detected, supported)`. Lists inside `ai` are smart-detection zones
/// and are left out.
pub fn events_of(v: &Value) -> Vec<(&'static str, &'static str, &'static str, bool, bool)> {
    let state = |o: &Value| (o["alarm_state"].as_i64() == Some(1), o["support"].as_i64() == Some(1));
    let mut out = vec![];
    if v["md"].is_object() {
        let (on, sup) = state(&v["md"]);
        out.push(("motion", "Motion", "motion", on, sup));
    }
    for (src, key, name) in AI_KINDS {
        if v["ai"][src].is_object() {
            let (on, sup) = state(&v["ai"][src]);
            out.push((key, name, "motion", on, sup));
        }
    }
    if v["visitor"].is_object() {
        let (on, sup) = state(&v["visitor"]);
        out.push(("visitor", "Doorbell", "occupancy", on, sup));
    }
    out
}

/// Detections from `GetAiState` (older firmware): each kind as an object with `alarm_state` and
/// `support`, or, before 3.0.0-494, a plain 0 or 1.
pub fn ai_state_of(v: &Value) -> Vec<(&'static str, &'static str, &'static str, bool, bool)> {
    let mut out = vec![];
    for (src, key, name) in AI_KINDS {
        let o = &v[src];
        if o.is_object() {
            out.push((key, name, "motion", o["alarm_state"].as_i64() == Some(1), o["support"].as_i64() == Some(1)));
        } else if let Some(n) = o.as_i64() {
            out.push((key, name, "motion", n == 1, true));
        }
    }
    out
}

/// The RTSP path for a channel (0-based) from `GetEnc`'s `vType`: `/h264Preview_01_main`, or the
/// codec-free `/Preview_01_main` when the camera didn't say.
pub fn rtsp_path(channel: u32, vtype: Option<&str>) -> String {
    match vtype.map(str::to_ascii_lowercase).filter(|v| v == "h264" || v == "h265") {
        Some(v) => format!("/{v}Preview_{:02}_main", channel + 1),
        None => format!("/Preview_{:02}_main", channel + 1),
    }
}

struct Channel {
    n: u32,
    /// `""` for a lone camera, `_ch2` for an NVR's second channel.
    suffix: String,
    name: String,
    info: DeviceInfo,
    online: bool,
    rtsp_path: String,
    camera: Option<Entity>,
    detections: BTreeMap<&'static str, Entity>,
    spotlight: Option<Entity>,
    ir: Option<Entity>,
    siren: Option<Entity>,
}

struct Device {
    base: String,
    key: String,
    model: String,
    info: DeviceInfo,
    nvr: bool,
    token: String,
    expires_ms: u64,
    rtsp_port: u16,
    /// `GetEvents` answered; otherwise `GetMdState` and `GetAiState`.
    events: bool,
    channels: Vec<Channel>,
    misses: u32,
}

/// Log in at `base`: (token, lease in seconds).
fn login(base: &str, user: &str, password: &str) -> Result<(String, u64)> {
    let body =
        json!([{ "cmd": "Login", "action": 0, "param": { "User": { "userName": user, "password": password } } }]);
    let resp = Request::post(format!("{base}/cgi-bin/api.cgi?cmd=Login&token=null"))
        .timeout(TIMEOUT)
        .json(&body)?
        .send_lan(Trust::TrustOnFirstUse)?;
    if resp.status == 300 {
        bail!("the camera wants HTTPS");
    }
    let v: Value = resp.error_for_status()?.json()?;
    let first = v.get(0).ok_or("the camera's login answer was empty")?;
    match answer(first) {
        Ok(val) => {
            let t = &val["Token"];
            let token = t["name"].as_str().filter(|s| !s.is_empty()).ok_or("the camera gave no session token")?;
            Ok((token.to_string(), t["leaseTime"].as_u64().unwrap_or(3600)))
        }
        Err((code, detail)) if bad_login(code, &detail) => {
            Err(Error::needs_setup(format!("the camera refused the user name or password ({detail})")))
        }
        Err((code, detail)) => bail!("the camera refused the login: {detail} ({code})"),
    }
}

impl Device {
    /// Every token appearance replaced, so errors (which can quote the URL) never log it.
    fn scrub(&self, e: Error) -> Error {
        if self.token.is_empty() {
            return e;
        }
        Error::msg(e.to_string().replace(&self.token, "…"))
    }

    fn renew(&mut self, cfg: &Cfg) -> Result<()> {
        if !self.token.is_empty() && timers::now_ms() + RENEW_MS < self.expires_ms {
            return Ok(());
        }
        if !self.token.is_empty() {
            // Sessions are few; an expiring one is closed before the next is opened.
            let _ = self.post(&json!([{ "cmd": "Logout", "param": {} }]));
        }
        let (token, lease) = login(&self.base, &cfg.username, &cfg.password)?;
        self.token = token;
        self.expires_ms = timers::now_ms() + lease * 1000;
        Ok(())
    }

    fn post(&self, cmds: &Value) -> Result<Vec<Value>> {
        let resp = Request::post(format!("{}/cgi-bin/api.cgi?token={}", self.base, self.token))
            .timeout(TIMEOUT)
            .json(cmds)?
            .send_lan(Trust::TrustOnFirstUse)
            .and_then(|r| r.error_for_status())
            .map_err(|e| self.scrub(e))?;
        let v: Value = resp.json()?;
        Ok(v.as_array().cloned().unwrap_or_default())
    }

    /// Send a batch, logging in again once if the session ran out.
    fn api(&mut self, cfg: &Cfg, cmds: Value) -> Result<Vec<Value>> {
        self.renew(cfg)?;
        let out = self.post(&cmds)?;
        if out.iter().any(|a| matches!(answer(a), Err((c, _)) if session_gone(c))) {
            self.token.clear();
            self.renew(cfg)?;
            return self.post(&cmds);
        }
        Ok(out)
    }

    /// One command; its value or the camera's error.
    fn one(&mut self, cfg: &Cfg, cmd: &str, param: Value) -> Result<Value> {
        let out = self.api(cfg, json!([{ "cmd": cmd, "action": 0, "param": param }]))?;
        let first = out.first().ok_or_else(|| Error::msg(format!("{cmd}: no answer")))?;
        answer(first).cloned().map_err(|(code, detail)| Error::msg(format!("{cmd}: {detail} ({code})")))
    }

    fn connect(base: &str, cfg: &Cfg) -> Result<Device> {
        let (token, lease) = login(base, &cfg.username, &cfg.password)?;
        let mut d = Device {
            base: base.to_string(),
            key: String::new(),
            model: String::new(),
            info: DeviceInfo::new("reolink:pending", "Reolink"),
            nvr: false,
            token,
            expires_ms: timers::now_ms() + lease * 1000,
            rtsp_port: 554,
            events: true,
            channels: vec![],
            misses: 0,
        };
        let out = d.api(
            cfg,
            json!([
                { "cmd": "GetDevInfo", "action": 0, "param": {} },
                { "cmd": "GetNetPort", "action": 0, "param": {} },
                { "cmd": "GetChannelstatus", "action": 0, "param": {} },
            ]),
        )?;
        let dev = out.first().and_then(|a| answer(a).ok()).map(|v| v["DevInfo"].clone()).unwrap_or(Value::Null);
        d.model = dev["model"].as_str().filter(|s| !s.is_empty()).unwrap_or("Camera").to_string();
        let kind = dev["exactType"].as_str().or(dev["type"].as_str()).unwrap_or("").to_ascii_uppercase();
        d.nvr = matches!(kind.as_str(), "NVR" | "WIFI_NVR" | "HOMEHUB");
        let serial = dev["serial"].as_str().filter(|s| !s.trim().is_empty() && *s != "00000000000000");
        let host = host_of(base);
        d.key = slug(serial.unwrap_or_else(|| host.trim_matches(['[', ']'])));
        let name = dev["name"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or(&d.model).trim().to_string();
        let mut info = DeviceInfo::new(format!("reolink:{}", d.key), &name).manufacturer("Reolink").model(&d.model);
        if let Some(fw) = dev["firmVer"].as_str().filter(|s| !s.is_empty()) {
            info = info.sw_version(fw);
        }
        if let Some(s) = serial {
            info = info.serial_number(s);
        }
        d.info = info;

        if let Some(Ok(p)) = out.get(1).map(answer) {
            let p = &p["NetPort"];
            d.rtsp_port = p["rtspPort"].as_u64().and_then(|n| u16::try_from(n).ok()).unwrap_or(554);
            if p["rtspEnable"].as_i64() == Some(0) {
                if cfg.open_ports {
                    let mut np = p.clone();
                    np["rtspEnable"] = json!(1);
                    match d.one(cfg, "SetNetPort", json!({ "NetPort": np })) {
                        Ok(_) => info!("turned RTSP on at {} so its video can be shown", d.base),
                        Err(e) => warn!("couldn't turn RTSP on at {}: {e}", d.base),
                    }
                    // Changing ports ends the session.
                    d.token.clear();
                } else {
                    warn!(
                        "RTSP is off at {}; turn it on in the Reolink app (Network > Advanced > Server settings) to see video",
                        d.base
                    );
                }
            }
        }

        // Channels: an NVR's from its status, a camera's one.
        let mut chans: Vec<(u32, String, String, bool)> = vec![];
        if d.nvr {
            if let Some(Ok(s)) = out.get(2).map(answer) {
                for c in s["status"].as_array().into_iter().flatten() {
                    let Some(n) = c["channel"].as_u64().and_then(|n| u32::try_from(n).ok()) else { continue };
                    let online = c["online"].as_i64() == Some(1);
                    let model = c["typeInfo"].as_str().unwrap_or("").to_string();
                    let cname = c["name"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_string);
                    if online || cname.is_some() {
                        chans.push((n, cname.unwrap_or_else(|| format!("{name} channel {}", n + 1)), model, online));
                    }
                }
            } else {
                let count = dev["channelNum"].as_u64().unwrap_or(1).min(64) as u32;
                chans.extend((0..count).map(|n| (n, format!("{name} channel {}", n + 1), String::new(), true)));
            }
        } else {
            chans.push((0, name.clone(), d.model.clone(), true));
        }
        for (n, cname, model, online) in chans {
            let suffix = if d.nvr { format!("_ch{}", n + 1) } else { String::new() };
            let info = if d.nvr {
                let mut i = DeviceInfo::new(format!("reolink:{}{suffix}", d.key), &cname)
                    .manufacturer("Reolink")
                    .via(format!("reolink:{}", d.key));
                if !model.is_empty() {
                    i = i.model(&model);
                }
                i
            } else {
                d.info.clone()
            };
            d.channels.push(Channel {
                n,
                suffix,
                name: cname,
                info,
                online,
                rtsp_path: rtsp_path(n, None),
                camera: None,
                detections: BTreeMap::new(),
                spotlight: None,
                ir: None,
                siren: None,
            });
        }
        d.setup(cfg)?;
        Ok(d)
    }

    /// Per channel: the stream path and what the camera has (spotlight, IR lights, siren).
    fn setup(&mut self, cfg: &Cfg) -> Result<()> {
        let mut cmds = vec![];
        for c in &self.channels {
            let ch = json!({ "channel": c.n });
            cmds.push(json!({ "cmd": "GetEnc", "action": 0, "param": ch }));
            cmds.push(json!({ "cmd": "GetWhiteLed", "action": 0, "param": ch }));
            cmds.push(json!({ "cmd": "GetIrLights", "action": 0, "param": ch }));
            cmds.push(json!({ "cmd": "GetAudioAlarmV20", "action": 0, "param": ch }));
        }
        // At most 35 commands in one request.
        let mut out = vec![];
        for chunk in cmds.chunks(32) {
            out.extend(self.api(cfg, Value::Array(chunk.to_vec()))?);
        }
        let key = self.key.clone();
        for (i, c) in self.channels.iter_mut().enumerate() {
            let get = |k: usize| out.get(i * 4 + k).and_then(|a| answer(a).ok()).cloned();
            if let Some(enc) = get(0) {
                c.rtsp_path = rtsp_path(c.n, enc["Enc"]["mainStream"]["vType"].as_str());
            }
            let uid = |what: &str| format!("reolink_{key}{}_{what}", c.suffix);
            let camera = EntityDescription::new("camera", uid("camera")).name(&c.name).device(&c.info);
            c.camera = Some(Entity::register(camera, if c.online { "idle" } else { "unavailable" }, camera_attrs())?);
            if let Some(w) = get(1) {
                let d = EntityDescription::new("light", uid("spotlight"))
                    .name(format!("{} spotlight", c.name))
                    .icon("mdi:spotlight-beam")
                    .device(&c.info);
                let (state, attrs) = spotlight_state(&w["WhiteLed"]);
                c.spotlight = Some(Entity::register(d, state, attrs)?);
            }
            if let Some(ir) = get(2) {
                let d = EntityDescription::new("switch", uid("ir_lights"))
                    .name(format!("{} infrared lights", c.name))
                    .icon("mdi:led-variant-on")
                    .entity_category("config")
                    .device(&c.info);
                let on = ir["IrLights"]["state"].as_str().is_some_and(|s| !s.eq_ignore_ascii_case("off"));
                c.ir = Some(Entity::register(d, if on { "on" } else { "off" }, json!({}))?);
            }
            if get(3).is_some() {
                let d = EntityDescription::new("siren", uid("siren"))
                    .name(format!("{} siren", c.name))
                    .features(SIREN_FEATURES)
                    .device(&c.info);
                c.siren = Some(Entity::register(d, "off", json!({}))?);
            }
        }
        Ok(())
    }

    /// Motion and detection, every few seconds.
    fn poll(&mut self, cfg: &Cfg) -> Result<()> {
        let live: Vec<u32> = self.channels.iter().filter(|c| c.online).map(|c| c.n).collect();
        if live.is_empty() {
            return Ok(());
        }
        let mut cmds = vec![];
        for n in &live {
            let ch = json!({ "channel": n });
            if self.events {
                cmds.push(json!({ "cmd": "GetEvents", "action": 0, "param": ch }));
            } else {
                cmds.push(json!({ "cmd": "GetMdState", "action": 0, "param": ch }));
                cmds.push(json!({ "cmd": "GetAiState", "action": 0, "param": ch }));
            }
        }
        let mut out = vec![];
        let mut failed = None;
        for chunk in cmds.chunks(32) {
            match self.api(cfg, Value::Array(chunk.to_vec())) {
                Ok(o) => out.extend(o),
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = failed {
            self.misses += 1;
            if self.misses == MISSES {
                warn!("Reolink {} at {} isn't answering: {e}", self.model, self.base);
                for c in &mut self.channels {
                    c.unavailable()?;
                }
            }
            return Ok(());
        }
        if self.misses >= MISSES {
            info!("Reolink {} at {} answers again", self.model, self.base);
        }
        self.misses = 0;
        if self.events
            && out.first().is_some_and(|a| matches!(answer(a), Err((c, _)) if c == -9 || c == -24 || c == -1))
        {
            info!("{} has no GetEvents; asking for motion and detection apart", self.base);
            self.events = false;
            return Ok(());
        }
        let per = if self.events { 1 } else { 2 };
        let key = self.key.clone();
        for (i, n) in live.iter().enumerate() {
            let Some(c) = self.channels.iter_mut().find(|c| c.n == *n) else { continue };
            let found = if self.events {
                out.get(i).and_then(|a| answer(a).ok()).map(events_of).unwrap_or_default()
            } else {
                let mut f = vec![];
                if let Some(Ok(md)) = out.get(i * per).map(answer) {
                    f.push(("motion", "Motion", "motion", md["state"].as_i64() == Some(1), true));
                }
                if let Some(Ok(ai)) = out.get(i * per + 1).map(answer) {
                    f.extend(ai_state_of(ai));
                }
                f
            };
            for (k, name, class, on, supported) in found {
                if !supported {
                    continue;
                }
                let state = if on { "on" } else { "off" };
                let attrs = json!({ "device_class": class });
                if let Some(e) = c.detections.get_mut(k) {
                    e.set(state, attrs)?;
                    continue;
                }
                let d = EntityDescription::new("binary_sensor", format!("reolink_{key}{}_{k}", c.suffix))
                    .name(format!("{} {}", c.name, lower(name)))
                    .device_class(class)
                    .device(&c.info);
                c.detections.insert(k, Entity::register(d, state, attrs)?);
            }
        }
        Ok(())
    }

    /// Every minute: which channels are online, and the lights' state.
    fn refresh(&mut self, cfg: &Cfg) -> Result<()> {
        let mut cmds = vec![json!({ "cmd": "GetChannelstatus", "action": 0, "param": {} })];
        for c in &self.channels {
            let ch = json!({ "channel": c.n });
            cmds.push(json!({ "cmd": "GetWhiteLed", "action": 0, "param": ch }));
            cmds.push(json!({ "cmd": "GetIrLights", "action": 0, "param": ch }));
        }
        let Ok(out) = self.api(cfg, Value::Array(cmds.into_iter().take(33).collect())) else {
            return Ok(());
        };
        if self.nvr
            && let Some(Ok(s)) = out.first().map(answer)
        {
            for st in s["status"].as_array().into_iter().flatten() {
                let n = st["channel"].as_u64().unwrap_or(u64::MAX);
                if let Some(c) = self.channels.iter_mut().find(|c| u64::from(c.n) == n) {
                    let online = st["online"].as_i64() == Some(1);
                    if online != c.online {
                        info!("{} is {}", c.name, if online { "back" } else { "offline" });
                        c.online = online;
                        if !online {
                            c.unavailable()?;
                        }
                    }
                }
            }
        }
        for (i, c) in self.channels.iter_mut().enumerate().take(16) {
            if !c.online {
                continue;
            }
            if let Some(cam) = c.camera.as_mut() {
                cam.set("idle", camera_attrs())?;
            }
            if let (Some(e), Some(Ok(w))) = (c.spotlight.as_mut(), out.get(1 + i * 2).map(answer)) {
                let (state, attrs) = spotlight_state(&w["WhiteLed"]);
                e.set(state, attrs)?;
            }
            if let (Some(e), Some(Ok(ir))) = (c.ir.as_mut(), out.get(2 + i * 2).map(answer)) {
                let on = ir["IrLights"]["state"].as_str().is_some_and(|s| !s.eq_ignore_ascii_case("off"));
                e.set(if on { "on" } else { "off" }, json!({}))?;
            }
        }
        Ok(())
    }
}

impl Channel {
    fn unavailable(&mut self) -> Result<()> {
        for e in self
            .camera
            .iter_mut()
            .chain(self.detections.values_mut())
            .chain(self.spotlight.iter_mut())
            .chain(self.ir.iter_mut())
            .chain(self.siren.iter_mut())
        {
            e.unavailable()?;
        }
        Ok(())
    }

    fn owns(&self, entity_id: &str) -> bool {
        [&self.camera, &self.spotlight, &self.ir, &self.siren].into_iter().flatten().any(|e| e.id == entity_id)
    }
}

fn camera_attrs() -> Value {
    json!({ "supported_features": SUPPORT_STREAM, "frontend_stream_type": "web_rtc", "brand": "Reolink" })
}

/// A spotlight's state and attributes from `GetWhiteLed`'s `WhiteLed`.
pub fn spotlight_state(w: &Value) -> (&'static str, Value) {
    let on = w["state"].as_i64() == Some(1);
    let pct = w["bright"].as_f64().unwrap_or(100.0).clamp(0.0, 100.0);
    let mut a = json!({ "supported_color_modes": ["brightness"] });
    if on {
        a["color_mode"] = json!("brightness");
        a["brightness"] = json!(((pct * 255.0 / 100.0).round() as u64).max(1));
    }
    (if on { "on" } else { "off" }, a)
}

fn lower(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default()
}

struct Reolink {
    cfg: Cfg,
    devices: Vec<Device>,
    /// Addresses (as typed) that haven't answered yet.
    pending: Vec<String>,
}

impl Reolink {
    /// Connects what's pending; the first trouble, for settings to show.
    fn connect_pending(&mut self) -> Option<Error> {
        let mut first = None;
        let mut still = vec![];
        for host in std::mem::take(&mut self.pending) {
            let mut last = None;
            let mut done = false;
            for base in bases(&host).unwrap_or_default() {
                match Device::connect(&base, &self.cfg) {
                    Ok(d) => {
                        info!("Reolink {} at {base}: {} channels", d.model, d.channels.len());
                        if !self.devices.iter().any(|x| x.key == d.key) {
                            self.devices.push(d);
                        }
                        done = true;
                        break;
                    }
                    Err(e) => {
                        // A wrong password won't be right over the other scheme.
                        let refused = e.to_string().contains("user name or password");
                        last = Some(e);
                        if refused {
                            break;
                        }
                    }
                }
            }
            if !done {
                let e = last.unwrap_or_else(|| Error::msg("no address to try"));
                warn!("{host}: {e}");
                first.get_or_insert(e);
                still.push(host);
            }
        }
        self.pending = still;
        first
    }

    fn find(&self, entity_id: &str) -> Option<(usize, usize)> {
        self.devices
            .iter()
            .enumerate()
            .find_map(|(i, d)| d.channels.iter().position(|c| c.owns(entity_id)).map(|j| (i, j)))
    }
}

impl Plugin for Reolink {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let hosts: Vec<String> = cfg.hosts.iter().filter(|h| !h.trim().is_empty()).cloned().collect();
        if hosts.is_empty() {
            return Err(Error::invalid("add the address of a Reolink camera, doorbell or NVR"));
        }
        if let Some(bad) = hosts.iter().find(|h| bases(h).is_none()) {
            return Err(Error::invalid(format!("{bad:?} isn't a camera address (like 192.168.1.40)")));
        }
        if cfg.password.is_empty() {
            return Err(Error::needs_setup("enter the camera's password (the one the Reolink app asks for)"));
        }
        let poll = Duration::from_secs(cfg.poll_seconds.max(1));
        let mut me = Reolink { cfg, devices: vec![], pending: hosts };
        if let Some(e) = me.connect_pending()
            && me.devices.is_empty()
            && e.to_string().contains("user name or password")
        {
            return Err(e);
        }
        ServiceDef::new("reolink", "ptz")
            .description("Move a Reolink camera that can pan and tilt: left, right, up, down, zoom_in, zoom_out or stop, or go to a preset.")
            .register()?;
        timers::every("poll", poll)?;
        timers::every("refresh", SLOW)?;
        Ok(me)
    }

    fn shutdown(&mut self) {
        // Free the camera's session slots rather than leaving them for an hour.
        for d in &self.devices {
            if !d.token.is_empty() {
                let _ = d.post(&json!([{ "cmd": "Logout", "param": {} }]));
            }
        }
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "refresh" {
            if !self.pending.is_empty() {
                self.connect_pending();
            }
            let Reolink { cfg, devices, .. } = self;
            for d in devices.iter_mut() {
                d.refresh(cfg)?;
            }
            return Ok(());
        }
        let Reolink { cfg, devices, .. } = self;
        for d in devices.iter_mut() {
            d.poll(cfg)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let eid = call.entity_ids.first().cloned().unwrap_or_default();
        let Some((i, j)) = self.find(&eid) else {
            return Err(if call.domain == "camera" || call.domain == "reolink" {
                Error::invalid(format!("no Reolink camera {eid}"))
            } else {
                call.unsupported()
            });
        };
        let cfg = &self.cfg;
        let d = &mut self.devices[i];
        let n = d.channels[j].n;
        let is = |e: &Option<Entity>| e.as_ref().is_some_and(|e| e.id == eid);
        if call.is("camera", "stream_source") {
            d.renew(cfg)?;
            let c = &d.channels[j];
            let host = host_of(&d.base);
            let stream = format!(
                "rtsp://{}:{}@{host}:{}{}",
                userinfo(&cfg.username),
                userinfo(&cfg.password),
                d.rtsp_port,
                c.rtsp_path
            );
            // The token lasts an hour and is renewed above, so it's good for this picture.
            let snapshot = format!("{}/cgi-bin/api.cgi?cmd=Snap&channel={n}&token={}", d.base, d.token);
            return Ok(Some(json!({
                "stream_url": stream,
                "snapshot_url": snapshot,
                "username": cfg.username,
                "password": cfg.password,
            })));
        }
        if call.is("reolink", "ptz") {
            let mv = call.str("move").unwrap_or("stop");
            let op = match mv {
                "left" => "Left",
                "right" => "Right",
                "up" => "Up",
                "down" => "Down",
                "zoom_in" => "ZoomInc",
                "zoom_out" => "ZoomDec",
                "stop" => "Stop",
                other => return Err(Error::invalid(format!("unknown move {other:?}"))),
            };
            let mut p =
                json!({ "channel": n, "op": op, "speed": call.f64("speed").unwrap_or(32.0).clamp(1.0, 64.0) as u64 });
            if let Some(preset) = call.f64("preset") {
                p["op"] = json!("ToPos");
                p["id"] = json!(preset as u64);
            }
            d.one(cfg, "PtzCtrl", p)?;
            return Ok(None);
        }
        let c = &d.channels[j];
        if is(&c.spotlight) {
            let on = match call.service.as_str() {
                "turn_on" => true,
                "turn_off" => false,
                "toggle" => c.spotlight.as_ref().and_then(Entity::state) != Some("on"),
                _ => return Err(call.unsupported()),
            };
            let mut w = json!({ "channel": n, "state": u8::from(on) });
            let pct = match (call.f64("brightness_pct"), call.f64("brightness")) {
                (Some(p), _) => Some(p),
                (None, Some(b)) => Some(b * 100.0 / 255.0),
                _ => None,
            };
            if let Some(p) = pct.filter(|_| on) {
                w["bright"] = json!(p.round().clamp(1.0, 100.0) as u64);
            }
            d.one(cfg, "SetWhiteLed", json!({ "WhiteLed": w }))?;
            if let Ok(v) = d.one(cfg, "GetWhiteLed", json!({ "channel": n }))
                && let Some(e) = d.channels[j].spotlight.as_mut()
            {
                let (state, attrs) = spotlight_state(&v["WhiteLed"]);
                e.set(state, attrs)?;
            }
            return Ok(None);
        }
        if is(&c.ir) {
            let on = match call.service.as_str() {
                "turn_on" => true,
                "turn_off" => false,
                "toggle" => c.ir.as_ref().and_then(Entity::state) != Some("on"),
                _ => return Err(call.unsupported()),
            };
            let state = if on { "Auto" } else { "Off" };
            d.one(cfg, "SetIrLights", json!({ "IrLights": { "channel": n, "state": state } }))?;
            if let Some(e) = d.channels[j].ir.as_mut() {
                e.set(if on { "on" } else { "off" }, json!({}))?;
            }
            return Ok(None);
        }
        if is(&c.siren) {
            let on = match call.service.as_str() {
                "turn_on" => true,
                "turn_off" => false,
                "toggle" => c.siren.as_ref().and_then(Entity::state) != Some("on"),
                _ => return Err(call.unsupported()),
            };
            let p = match call.f64("duration").filter(|_| on) {
                // A number of plays rather than seconds: each is a few seconds long.
                Some(s) => {
                    json!({ "channel": n, "alarm_mode": "times", "times": (s / 5.0).ceil().clamp(1.0, 10.0) as u64 })
                }
                None => json!({ "channel": n, "alarm_mode": "manul", "manual_switch": u8::from(on) }),
            };
            d.one(cfg, "AudioAlarmPlay", p)?;
            if let Some(e) = d.channels[j].siren.as_mut() {
                e.set(if on { "on" } else { "off" }, json!({}))?;
            }
            return Ok(None);
        }
        Err(call.unsupported())
    }
}

export_plugin!(Reolink);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(bases("192.168.1.40"), Some(vec!["https://192.168.1.40".into(), "http://192.168.1.40".into()]));
        assert_eq!(bases("http://cam.lan/"), Some(vec!["http://cam.lan".into()]));
        assert_eq!(bases("HTTPS://10.0.0.5:8443"), Some(vec!["https://10.0.0.5:8443".into()]));
        assert_eq!(bases("rtsp://x"), None);
        assert_eq!(bases("admin@cam"), None);
        assert_eq!(bases(" "), None);
        assert_eq!(host_of("https://10.0.0.5:8443"), "10.0.0.5");
        assert_eq!(host_of("http://[fe80::1]:80"), "[fe80::1]");
        assert_eq!(userinfo("p@ss:w/rd"), "p%40ss%3Aw%2Frd");
    }

    #[test]
    fn answers_and_errors() {
        let ok = json!({ "cmd": "GetMdState", "code": 0, "value": { "state": 1 } });
        assert_eq!(answer(&ok).unwrap()["state"], 1);
        let gone = json!({ "cmd": "X", "code": 1, "error": { "rspCode": -6, "detail": "please login first" } });
        assert_eq!(answer(&gone), Err((-6, "please login first".into())));
        assert!(session_gone(-6) && session_gone(-21) && !session_gone(-9));
        assert!(bad_login(-502, "") && bad_login(-1, "Login has been locked") && !bad_login(-5, "max session"));
    }

    #[test]
    fn detections() {
        let v = json!({
            "channel": 0,
            "md": { "alarm_state": 1, "support": 1 },
            "ai": {
                "people": { "alarm_state": 1, "support": 1 },
                "vehicle": { "alarm_state": 0, "support": 1 },
                "dog_cat": { "alarm_state": 0, "support": 0 },
                "other": { "alarm_state": 0, "support": 1 },
                "zones": [1, 2]
            },
            "visitor": { "alarm_state": 0, "support": 1 }
        });
        let e = events_of(&v);
        assert_eq!(e[0], ("motion", "Motion", "motion", true, true));
        assert_eq!(e[1], ("person", "Person", "motion", true, true));
        assert!(e.contains(&("animal", "Animal", "motion", false, false)));
        assert!(e.contains(&("visitor", "Doorbell", "occupancy", false, true)));
        let old = ai_state_of(&json!({ "people": 1, "vehicle": 0 }));
        assert_eq!(
            old,
            vec![("person", "Person", "motion", true, true), ("vehicle", "Vehicle", "motion", false, true)]
        );
        let new = ai_state_of(
            &json!({ "people": { "alarm_state": 0, "support": 1 }, "face": { "alarm_state": 0, "support": 0 } }),
        );
        assert_eq!(new.len(), 2);
        assert!(!new[1].4);
    }

    #[test]
    fn streams_and_lights() {
        assert_eq!(rtsp_path(0, Some("h265")), "/h265Preview_01_main");
        assert_eq!(rtsp_path(2, Some("H264")), "/h264Preview_03_main");
        assert_eq!(rtsp_path(0, None), "/Preview_01_main");
        assert_eq!(rtsp_path(0, Some("mjpeg")), "/Preview_01_main");
        let (s, a) = spotlight_state(&json!({ "state": 1, "bright": 50 }));
        assert_eq!((s, a["brightness"].as_u64()), ("on", Some(128)));
        let (s, a) = spotlight_state(&json!({ "state": 0, "bright": 50 }));
        assert_eq!((s, a.get("brightness")), ("off", None));
    }
}
