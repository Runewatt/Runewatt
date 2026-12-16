//! ONVIF cameras: most IP cameras and NVRs describe themselves over ONVIF, so their video
//! plays without looking up stream paths, and those that pan, tilt and zoom move from
//! Runewatt.
//!
//! Cameras are found by WS-Discovery (a probe multicast to 239.255.255.250:3702 at the
//! start and every ten minutes), or taken from the addresses in the settings, or both. A
//! camera that answers from a new address is the same camera (by its endpoint id).
//!
//! For each address the plugin asks the camera's device service (`/onvif/device_service`,
//! SOAP over HTTP, signed with a WS-Security password digest) for its clock, its make and
//! model and where its media and PTZ services are, then the media service for its
//! profiles (main stream, sub-stream) and each profile's RTSP and snapshot addresses. Every
//! video profile becomes a camera entity; Runewatt's core plays it (docs/cameras.md) after
//! asking this plugin through `camera.stream_source`. `onvif.ptz` moves a camera that
//! can: continuously for a moment, by a step, or to a preset. A profile with an audio
//! output (`AudioOutputConfiguration`) is marked `talk`: the core then sends push-to-talk
//! sound over the stream's RTSP backchannel.
//!
//! What the camera said is kept, so its cameras are there (unavailable) when it's away at
//! a restart. Every `check_seconds` the camera's clock is asked again: it keeps the
//! digest's time right and shows when the camera is off the network.
//!
//! Motion and the other events come from a PullPoint subscription to the camera's event
//! service: asked every two seconds (waiting up to a second for news), renewed every five
//! minutes, made again when the camera forgets it. Events that say true or false (motion,
//! a person, tamper, an input) become binary sensors on the camera's device; every change
//! is fired as an `onvif_event` too, for line crossings and the rest.

mod discovery;
mod soap;
mod topics;

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::{Deserialize, Serialize};
use soap::{DEVICE, EVENTS, Login, MEDIA, NOTIFY, PTZ, To, all, call, call_to, camera_time, first, text};
use std::collections::BTreeMap;
use topics::{Note, Sensor};

/// HA's `CameraEntityFeature.STREAM`.
const SUPPORT_STREAM: u32 = 2;
/// The RTSP port this plugin may point the core at.
const RTSP_PORT: u16 = 554;
/// How often the event subscriptions are asked for news.
const PULL_EVERY: Duration = Duration::from_secs(2);
/// Subscriptions last ten minutes and are renewed every five.
const RENEW_MS: u64 = 5 * 60_000;
/// After a pull fails (a camera that restarted forgets its subscriptions), and after a
/// camera won't subscribe, before trying again.
const PULL_RETRY_MS: u64 = 30_000;
const SUBSCRIBE_RETRY_MS: u64 = 60_000;
const WSN: &str = "http://docs.oasis-open.org/wsn/bw-2/SubscriptionManager";
/// How often to look for cameras again.
const DISCOVER_EVERY: Duration = Duration::from_secs(600);

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default = "sixty")]
    check_seconds: u64,
    #[serde(default = "yes")]
    events: bool,
    #[serde(default = "yes")]
    discover: bool,
}

fn sixty() -> u64 {
    60
}

fn yes() -> bool {
    true
}

/// `host` without a `:port`.
pub(crate) fn bare(host: &str) -> &str {
    match host.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => host,
    }
}

/// Parts of a URI: (scheme, credentials, port, path and query).
pub(crate) fn parts(uri: &str) -> Option<(&str, Option<&str>, Option<u16>, &str)> {
    let (scheme, rest) = uri.split_once("://")?;
    let (auth, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (cred, hostport) = match auth.rsplit_once('@') {
        Some((c, h)) => (Some(c), h),
        None => (None, auth),
    };
    let port = if hostport.starts_with('[') {
        hostport.rsplit_once("]:").and_then(|(_, p)| p.parse().ok())
    } else {
        hostport.rsplit_once(':').and_then(|(_, p)| p.parse().ok())
    };
    Some((scheme, cred, port, path))
}

/// `uri` pointed at the address in the settings (the one the grants name), keeping its
/// port and path. Cameras behind another address, or that don't know their own, give
/// addresses this plugin couldn't reach otherwise.
fn rehost(uri: &str, host: &str) -> String {
    let Some((scheme, cred, port, path)) = parts(uri.trim()) else { return uri.trim().to_string() };
    let cred = cred.map(|c| format!("{c}@")).unwrap_or_default();
    let port = port.map(|p| format!(":{p}")).unwrap_or_default();
    let path = if path.is_empty() { "/" } else { path };
    format!("{scheme}://{cred}{}{port}{path}", bare(host))
}

/// A profile with an audio output configuration has a speaker to talk through.
fn has_speaker(profile: &str) -> bool {
    first(profile, "AudioOutputConfiguration").is_some()
}

/// A video profile: one stream the camera offers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Prof {
    token: String,
    name: String,
    encoding: String,
    width: u32,
    height: u32,
    ptz: bool,
    stream: String,
    snapshot: Option<String>,
    /// The profile has an audio output (a speaker): Runewatt can talk through it over the
    /// RTSP backchannel (ONVIF Streaming Specification, "Back channel connection").
    #[serde(default)]
    talk: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Preset {
    token: String,
    name: String,
}

/// What a camera said about itself, kept between runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Desc {
    manufacturer: String,
    model: String,
    firmware: String,
    serial: String,
    ptz_url: Option<String>,
    profiles: Vec<Prof>,
    presets: Vec<Preset>,
    #[serde(default)]
    events_url: Option<String>,
    /// The binary sensors its events have made so far.
    #[serde(default)]
    events: Vec<Sensor>,
    /// Its WS-Discovery endpoint id, when it was found that way.
    #[serde(default)]
    endpoint: Option<String>,
}

impl Desc {
    fn name(&self) -> String {
        let n = format!("{} {}", self.manufacturer.trim(), self.model.trim());
        if n.trim().is_empty() { "Camera".into() } else { n.trim().to_string() }
    }
}

fn device_url(host: &str) -> String {
    format!("http://{}/onvif/device_service", host.trim())
}

/// Ask the camera everything: its clock first (for the digest), then what it is and offers.
fn describe(host: &str, login: &mut Login) -> Result<Desc> {
    let dev = device_url(host);
    let t = call(&dev, DEVICE, "GetSystemDateAndTime", &format!(r#"<GetSystemDateAndTime xmlns="{DEVICE}"/>"#), None)?;
    if let Some(cam) = camera_time(&t) {
        login.offset = cam - (timers::now_ms() / 1000) as i64;
    }
    let l = Some(&*login);
    let info = call(&dev, DEVICE, "GetDeviceInformation", &format!(r#"<GetDeviceInformation xmlns="{DEVICE}"/>"#), l)?;
    let caps = call(
        &dev,
        DEVICE,
        "GetCapabilities",
        &format!(r#"<GetCapabilities xmlns="{DEVICE}"><Category>All</Category></GetCapabilities>"#),
        l,
    )?;
    let xaddr =
        |svc: &str| first(&caps, svc).and_then(|e| e.text("XAddr")).filter(|x| !x.is_empty()).map(|x| rehost(&x, host));
    let Some(media) = xaddr("Media") else { bail!("it didn't say where its media service is") };
    let ptz_url = xaddr("PTZ");
    let answer = call(&media, MEDIA, "GetProfiles", &format!(r#"<GetProfiles xmlns="{MEDIA}"/>"#), l)?;
    let mut profiles = vec![];
    for p in all(&answer, "Profiles") {
        let (Some(token), Some(enc)) = (p.attr("token"), first(p.body, "VideoEncoderConfiguration")) else { continue };
        let encoding = enc.text("Encoding").unwrap_or_default();
        // Runewatt plays H.264 and H.265; MJPEG and MPEG-4 profiles are left out.
        if !matches!(encoding.to_ascii_uppercase().as_str(), "H264" | "H265" | "") {
            continue;
        }
        let res = first(enc.body, "Resolution");
        let n = |k: &str| res.and_then(|r| r.text(k)).and_then(|v| v.parse().ok()).unwrap_or(0);
        let setup = format!(
            r#"<GetStreamUri xmlns="{MEDIA}"><StreamSetup><tt:Stream>RTP-Unicast</tt:Stream><tt:Transport><tt:Protocol>RTSP</tt:Protocol></tt:Transport></StreamSetup><ProfileToken>{}</ProfileToken></GetStreamUri>"#,
            runewatt_plugin_sdk::util::xml_escape(&token)
        );
        let stream = match call(&media, MEDIA, "GetStreamUri", &setup, l) {
            Ok(x) => text(&x, "Uri").unwrap_or_default(),
            Err(e) => {
                warn!("{host}: no stream address for profile {token}: {e}");
                continue;
            }
        };
        if stream.is_empty() {
            continue;
        }
        let snap = format!(
            r#"<GetSnapshotUri xmlns="{MEDIA}"><ProfileToken>{}</ProfileToken></GetSnapshotUri>"#,
            runewatt_plugin_sdk::util::xml_escape(&token)
        );
        let snapshot = call(&media, MEDIA, "GetSnapshotUri", &snap, l)
            .ok()
            .and_then(|x| text(&x, "Uri"))
            .filter(|u| !u.is_empty())
            .map(|u| rehost(&u, host));
        profiles.push(Prof {
            name: p.text("Name").filter(|n| !n.is_empty()).unwrap_or_else(|| token.clone()),
            token,
            encoding,
            width: n("Width"),
            height: n("Height"),
            ptz: first(p.body, "PTZConfiguration").is_some() && ptz_url.is_some(),
            stream: rehost(&stream, host),
            snapshot,
            talk: has_speaker(p.body),
        });
    }
    if profiles.is_empty() {
        bail!("it has no H.264 or H.265 video profiles");
    }
    let mut presets = vec![];
    if let (Some(url), Some(p)) = (&ptz_url, profiles.iter().find(|p| p.ptz)) {
        let body = format!(
            r#"<GetPresets xmlns="{PTZ}"><ProfileToken>{}</ProfileToken></GetPresets>"#,
            runewatt_plugin_sdk::util::xml_escape(&p.token)
        );
        if let Ok(x) = call(url, PTZ, "GetPresets", &body, l) {
            for e in all(&x, "Preset") {
                if let Some(token) = e.attr("token") {
                    let name = e.text("Name").filter(|n| !n.is_empty()).unwrap_or_else(|| token.clone());
                    presets.push(Preset { token, name });
                }
            }
        }
    }
    let field = |k: &str| text(&info, k).unwrap_or_default();
    Ok(Desc {
        manufacturer: field("Manufacturer"),
        model: field("Model"),
        firmware: field("FirmwareVersion"),
        serial: field("SerialNumber"),
        ptz_url,
        profiles,
        presets,
        events_url: xaddr("Events"),
        events: vec![],
        endpoint: None,
    })
}

/// The `onvif.ptz` request body for a profile, or None for `Stop`.
fn ptz_body(token: &str, data: &Value, presets: &[Preset]) -> Result<(String, String)> {
    let s = |k: &str| data.get(k).and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
    let f = |k: &str, d: f64| data.get(k).and_then(Value::as_f64).unwrap_or(d).clamp(0.0, 1.0);
    let dir = |v: String, plus: &str, minus: &str| match v.as_str() {
        x if x == plus => 1.0,
        x if x == minus => -1.0,
        _ => 0.0,
    };
    let (pan, tilt, zoom) =
        (dir(s("pan"), "RIGHT", "LEFT"), dir(s("tilt"), "UP", "DOWN"), dir(s("zoom"), "ZOOM_IN", "ZOOM_OUT"));
    let tok = runewatt_plugin_sdk::util::xml_escape(token);
    let mode = data.get("move_mode").and_then(Value::as_str).unwrap_or("ContinuousMove");
    let vec = |k: f64| format!(r#"<tt:PanTilt x="{}" y="{}"/><tt:Zoom x="{}"/>"#, pan * k, tilt * k, zoom * k);
    Ok(match mode {
        "ContinuousMove" => {
            let speed = f("speed", 0.5);
            (
                "ContinuousMove".into(),
                format!(
                    r#"<ContinuousMove xmlns="{PTZ}"><ProfileToken>{tok}</ProfileToken><Velocity>{}</Velocity></ContinuousMove>"#,
                    vec(speed)
                ),
            )
        }
        "RelativeMove" => {
            let step = f("distance", 0.1);
            (
                "RelativeMove".into(),
                format!(
                    r#"<RelativeMove xmlns="{PTZ}"><ProfileToken>{tok}</ProfileToken><Translation>{}</Translation></RelativeMove>"#,
                    vec(step)
                ),
            )
        }
        "GotoPreset" => {
            let want = data
                .get("preset")
                .map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))
                .unwrap_or_default();
            let Some(p) = presets.iter().find(|p| p.token == want || p.name.eq_ignore_ascii_case(&want)) else {
                let names: Vec<&str> = presets.iter().map(|p| p.name.as_str()).collect();
                return Err(Error::invalid(if names.is_empty() {
                    "this camera has no presets".to_string()
                } else {
                    format!("\"{want}\" isn't one of its presets: {}", names.join(", "))
                }));
            };
            let pt = runewatt_plugin_sdk::util::xml_escape(&p.token);
            (
                "GotoPreset".into(),
                format!(
                    r#"<GotoPreset xmlns="{PTZ}"><ProfileToken>{tok}</ProfileToken><PresetToken>{pt}</PresetToken></GotoPreset>"#
                ),
            )
        }
        "Stop" => stop_body(token),
        m => {
            return Err(Error::invalid(format!(
                "move_mode is ContinuousMove, RelativeMove, GotoPreset or Stop, not {m}"
            )));
        }
    })
}

fn stop_body(token: &str) -> (String, String) {
    let tok = runewatt_plugin_sdk::util::xml_escape(token);
    (
        "Stop".into(),
        format!(
            r#"<Stop xmlns="{PTZ}"><ProfileToken>{tok}</ProfileToken><PanTilt>true</PanTilt><Zoom>true</Zoom></Stop>"#
        ),
    )
}

/// A PullPoint subscription.
#[derive(Clone, Debug)]
struct Sub {
    to: To,
    renew_at: u64,
}

struct Cam {
    host: String,
    /// Found by WS-Discovery rather than typed in.
    found: bool,
    /// Its WS-Discovery endpoint id.
    endpoint: Option<String>,
    login: Login,
    desc: Option<Desc>,
    /// One per profile, in the same order.
    entities: Vec<Entity>,
    /// One per `desc.events`, in the same order, and whether each is on.
    sensors: Vec<Entity>,
    on: Vec<bool>,
    /// Described since the plugin started (or since it came back).
    fresh: bool,
    failures: u32,
    said: bool,
    sub: Option<Sub>,
    /// When to try subscribing again (ms).
    next_sub: u64,
    said_events: bool,
}

impl Cam {
    fn new(host: &str, login: &Login) -> Cam {
        Cam {
            host: host.to_string(),
            found: false,
            endpoint: None,
            login: login.clone(),
            desc: None,
            entities: vec![],
            sensors: vec![],
            on: vec![],
            fresh: false,
            failures: 0,
            said: false,
            sub: None,
            next_sub: 0,
            said_events: false,
        }
    }

    fn key(&self) -> String {
        let d = self.desc.as_ref();
        match d.map(|d| d.serial.trim()).filter(|s| !s.is_empty()) {
            Some(s) => s.to_string(),
            None => bare(&self.host).to_string(),
        }
    }

    fn attrs(&self, p: &Prof) -> Value {
        let d = self.desc.clone().unwrap_or_default();
        let mut a = json!({
            "supported_features": SUPPORT_STREAM, "frontend_stream_type": "web_rtc",
            "brand": d.manufacturer, "model_name": d.model, "profile": p.name,
        });
        if p.width > 0 {
            a["resolution"] = json!(format!("{}x{}", p.width, p.height));
        }
        if !p.encoding.is_empty() {
            a["codec"] = json!(p.encoding);
        }
        if p.talk {
            a["talk"] = json!(true);
        }
        if p.ptz {
            a["ptz"] = json!(true);
            a["presets"] = json!(d.presets.iter().map(|p| &p.name).collect::<Vec<_>>());
        }
        a
    }

    /// Take a description in: new entities when the profiles changed.
    fn apply(&mut self, d: Desc) -> Result<()> {
        let same = self.desc.as_ref().is_some_and(|o| {
            o.profiles.iter().map(|p| &p.token).eq(d.profiles.iter().map(|p| &p.token))
                && o.serial == d.serial
                && o.name() == d.name()
        });
        self.desc = Some(d);
        if !same || self.entities.is_empty() {
            for e in self.entities.drain(..) {
                let _ = runewatt_plugin_sdk::entity::remove(&e.id);
            }
            for e in self.sensors.drain(..) {
                let _ = runewatt_plugin_sdk::entity::remove(&e.id);
            }
            self.on.clear();
            let d = self.desc.clone().unwrap_or_default();
            let key = self.key();
            let dev = self.device();
            for (i, p) in d.profiles.iter().enumerate() {
                let name = if i == 0 { d.name() } else { format!("{} {}", d.name(), p.name) };
                let desc = EntityDescription::new("camera", format!("onvif-{key}-{}", p.token)).name(name).device(&dev);
                let e = Entity::register(desc, "idle", self.attrs(p))?;
                self.entities.push(e);
            }
            for s in &d.events {
                self.add_sensor(s, "off")?;
            }
        }
        Ok(())
    }

    fn device(&self) -> DeviceInfo {
        let d = self.desc.clone().unwrap_or_default();
        DeviceInfo::new(format!("onvif:{}", self.key()), d.name())
            .manufacturer(&d.manufacturer)
            .model(&d.model)
            .sw_version(&d.firmware)
            .serial_number(&d.serial)
    }

    fn add_sensor(&mut self, s: &Sensor, state: &str) -> Result<()> {
        let name = self.desc.as_ref().map(Desc::name).unwrap_or_default();
        let mut desc = EntityDescription::new("binary_sensor", format!("onvif-{}-{}", self.key(), s.key))
            .name(format!("{name} {}", s.name))
            .device(&self.device());
        if let Some(c) = &s.class {
            desc = desc.device_class(c);
        }
        self.sensors.push(Entity::register(desc, state, json!({}))?);
        self.on.push(state == "on");
        Ok(())
    }

    /// A sensor's news: new ones are added (and kept, with the description).
    fn sensor_says(&mut self, s: &Sensor, on: bool) -> Result<()> {
        let state = if on { "on" } else { "off" };
        let at = self.desc.as_ref().and_then(|d| d.events.iter().position(|x| x.key == s.key));
        match at {
            Some(i) => {
                if let Some(e) = self.sensors.get_mut(i)
                    && self.on.get(i) != Some(&on)
                {
                    e.set(state, json!({}))?;
                    self.on[i] = on;
                }
            }
            None => {
                let Some(d) = &mut self.desc else { return Ok(()) };
                d.events.push(s.clone());
                info!("{}: {} from its events", d.name(), s.name);
                self.add_sensor(s, state)?;
            }
        }
        Ok(())
    }

    fn subscribe(&mut self, now: u64) {
        let Some(d) = &self.desc else { return };
        let Some(url) = d.events_url.clone() else { return };
        let name = d.name();
        let to = To { address: url.clone(), refs: String::new() };
        let body = format!(
            r#"<CreatePullPointSubscription xmlns="{EVENTS}"><InitialTerminationTime>PT10M</InitialTerminationTime></CreatePullPointSubscription>"#
        );
        let uri = format!("{EVENTS}/EventPortType/CreatePullPointSubscriptionRequest");
        match call_to(&to, &uri, "CreatePullPointSubscription", &body, &self.login) {
            Ok(x) => {
                let r = first(&x, "SubscriptionReference");
                let address =
                    r.and_then(|r| r.text("Address")).filter(|a| !a.is_empty()).map(|a| rehost(&a, &self.host));
                let refs = r.and_then(|r| first(r.body, "ReferenceParameters")).map(|p| p.body.trim().to_string());
                let to = To { address: address.unwrap_or(url), refs: refs.unwrap_or_default() };
                self.sub = Some(Sub { to, renew_at: now + RENEW_MS });
                self.said_events = false;
            }
            Err(e) => {
                if !self.said_events {
                    info!("{name} at {} gives no events: {e}", self.host);
                    self.said_events = true;
                }
                self.next_sub = now + SUBSCRIBE_RETRY_MS;
            }
        }
    }

    /// Ask the subscription for news (subscribing or renewing first when due). Gives back
    /// the `onvif_event`s to fire.
    fn pull(&mut self, now: u64) -> Result<Vec<Value>> {
        if !self.fresh || self.desc.as_ref().is_none_or(|d| d.events_url.is_none()) {
            return Ok(vec![]);
        }
        if self.sub.is_none() && now >= self.next_sub {
            self.subscribe(now);
        }
        let Some(sub) = self.sub.clone() else { return Ok(vec![]) };
        if now >= sub.renew_at {
            let body = format!(r#"<Renew xmlns="{NOTIFY}"><TerminationTime>PT10M</TerminationTime></Renew>"#);
            match call_to(&sub.to, &format!("{WSN}/RenewRequest"), "Renew", &body, &self.login) {
                Ok(_) => {
                    if let Some(s) = &mut self.sub {
                        s.renew_at = now + RENEW_MS;
                    }
                }
                Err(e) => {
                    // Some cameras don't renew: a new subscription instead, at the next pull.
                    debug!("{}: renewing the event subscription: {e}", self.host);
                    self.sub = None;
                    return Ok(vec![]);
                }
            }
        }
        let body = format!(
            r#"<PullMessages xmlns="{EVENTS}"><Timeout>PT1S</Timeout><MessageLimit>32</MessageLimit></PullMessages>"#
        );
        let uri = format!("{EVENTS}/PullPointSubscription/PullMessagesRequest");
        let x = match call_to(&sub.to, &uri, "PullMessages", &body, &self.login) {
            Ok(x) => x,
            Err(e) => {
                debug!("{}: events: {e}", self.host);
                self.sub = None;
                self.next_sub = now + PULL_RETRY_MS;
                return Ok(vec![]);
            }
        };
        let mut fire = vec![];
        for n in topics::notes(&x) {
            if let Some(s) = Sensor::of(&n) {
                self.sensor_says(&s, topics::flag(&n.data) == Some(true))?;
            }
            if n.op != "Initialized" {
                fire.push(self.event(&n));
            }
        }
        Ok(fire)
    }

    fn event(&self, n: &Note) -> Value {
        let map = |items: &[(String, String)]| -> runewatt_plugin_sdk::serde_json::Map<String, Value> {
            items.iter().map(|(k, v)| (k.clone(), json!(v))).collect()
        };
        json!({
            "entity_id": self.entities.first().map(|e| e.id.clone()),
            "device": self.desc.as_ref().map(Desc::name),
            "host": self.host,
            "topic": n.topic,
            "operation": n.op,
            "source": map(&n.source),
            "data": map(&n.data),
        })
    }

    fn unsubscribe(&mut self) {
        if let Some(sub) = self.sub.take() {
            let body = format!(r#"<Unsubscribe xmlns="{NOTIFY}"/>"#);
            let _ = call_to(&sub.to, &format!("{WSN}/UnsubscribeRequest"), "Unsubscribe", &body, &self.login);
        }
    }

    fn available(&mut self) -> Result<()> {
        let d = self.desc.clone().unwrap_or_default();
        for (p, i) in d.profiles.iter().zip(0..) {
            let a = self.attrs(p);
            if let Some(e) = self.entities.get_mut(i) {
                e.set("idle", a)?;
            }
        }
        for (e, on) in self.sensors.iter_mut().zip(&self.on) {
            e.set(if *on { "on" } else { "off" }, json!({}))?;
        }
        Ok(())
    }

    fn away(&mut self, why: &str) {
        if !self.said {
            warn!("can't reach the ONVIF camera at {}: {why}", self.host);
            self.said = true;
        }
        for e in self.entities.iter_mut().chain(&mut self.sensors) {
            let _ = e.unavailable();
        }
        self.sub = None;
    }

    fn check(&mut self) -> Result<bool> {
        if !self.fresh {
            return match describe(&self.host, &mut self.login) {
                Ok(mut d) => {
                    d.events = self.desc.as_ref().map(|o| o.events.clone()).unwrap_or_default();
                    d.endpoint = self.endpoint.clone();
                    let first = self.desc.is_none();
                    let changed = self.desc.as_ref() != Some(&d);
                    self.apply(d)?;
                    self.available()?;
                    self.fresh = true;
                    self.failures = 0;
                    self.said = false;
                    let d = self.desc.as_ref().expect("just set");
                    if first || changed {
                        info!(
                            "{} at {}: {} video profile(s){}",
                            d.name(),
                            self.host,
                            d.profiles.len(),
                            if d.ptz_url.is_some() { ", pan and tilt" } else { "" }
                        );
                    }
                    for p in &d.profiles {
                        if let Some((_, _, port, _)) = parts(&p.stream)
                            && port.unwrap_or(RTSP_PORT) != RTSP_PORT
                        {
                            warn!(
                                "{} streams {} on port {}; only port {RTSP_PORT} is allowed, so it won't play",
                                d.name(),
                                p.name,
                                port.unwrap_or(0)
                            );
                        }
                    }
                    Ok(changed)
                }
                Err(e) => {
                    self.away(&e.to_string());
                    Ok(false)
                }
            };
        }
        let dev = device_url(&self.host);
        match call(&dev, DEVICE, "GetSystemDateAndTime", &format!(r#"<GetSystemDateAndTime xmlns="{DEVICE}"/>"#), None)
        {
            Ok(t) => {
                if let Some(cam) = camera_time(&t) {
                    self.login.offset = cam - (timers::now_ms() / 1000) as i64;
                }
                self.failures = 0;
            }
            Err(e) => {
                self.failures += 1;
                // One missed check can be a busy camera; two in a row is off the network.
                if self.failures >= 2 {
                    self.fresh = false;
                    self.away(&e.to_string());
                }
            }
        }
        Ok(false)
    }
}

struct Onvif {
    cams: Vec<Cam>,
    known: BTreeMap<String, Desc>,
    login: Login,
    /// For WS-Discovery, when it's on.
    sock: Option<UdpSocket>,
}

impl Onvif {
    fn remember(&mut self) {
        let known: BTreeMap<String, Desc> =
            self.cams.iter().filter_map(|c| Some((c.host.clone(), c.desc.clone()?))).collect();
        if known != self.known {
            self.known = known;
            if let Err(e) = storage::set_json("known", &self.known) {
                warn!("couldn't save what the cameras said: {e}");
            }
        }
    }

    fn check(&mut self) -> Result<()> {
        for c in &mut self.cams {
            c.check()?;
        }
        self.remember();
        Ok(())
    }

    /// Probe for cameras. New ones are added; one known by its endpoint id that answers from
    /// another address moves there. Says whether anything changed.
    fn discover(&mut self) -> bool {
        let Some(sock) = &self.sock else { return false };
        let mut id = [0u8; 16];
        let _ = getrandom::fill(&mut id);
        if let Err(e) =
            sock.multicast(discovery::GROUP, discovery::PORT, discovery::probe(&discovery::uuid(id)).as_bytes())
        {
            warn!("couldn't look for ONVIF cameras: {e}");
            return false;
        }
        let mut changed = false;
        for d in sock.collect(Duration::from_secs(2), 16_384) {
            let xml = String::from_utf8_lossy(&d.data);
            for f in discovery::matches(&xml, &d.address) {
                if let Some(c) = self.cams.iter_mut().find(|c| c.endpoint.as_deref() == Some(f.id.as_str())) {
                    if c.found && c.host != f.host {
                        info!("the ONVIF camera at {} is at {} now", c.host, f.host);
                        c.host = f.host;
                        c.fresh = false;
                        changed = true;
                    }
                    continue;
                }
                if let Some(c) = self.cams.iter_mut().find(|c| bare(&c.host) == bare(&f.host)) {
                    if c.endpoint.is_none() {
                        c.endpoint = Some(f.id);
                        if let Some(d) = &mut c.desc {
                            d.endpoint = c.endpoint.clone();
                        }
                        changed = true;
                    }
                    continue;
                }
                info!("found an ONVIF camera at {}", f.host);
                let mut c = Cam::new(&f.host, &self.login);
                c.found = true;
                c.endpoint = Some(f.id);
                self.cams.push(c);
                changed = true;
            }
        }
        changed
    }

    fn pull(&mut self) -> Result<()> {
        let now = timers::now_ms();
        let mut fire = vec![];
        for c in &mut self.cams {
            fire.extend(c.pull(now)?);
        }
        for f in fire {
            if let Err(e) = events::fire("onvif_event", &f) {
                warn!("couldn't fire onvif_event: {e}");
            }
        }
        self.remember();
        Ok(())
    }

    /// The camera and profile behind an entity.
    fn find(&self, eid: &str) -> Option<(usize, usize)> {
        self.cams.iter().enumerate().find_map(|(i, c)| c.entities.iter().position(|e| e.id == eid).map(|j| (i, j)))
    }

    fn ptz(&mut self, i: usize, j: usize, data: &Value) -> Result<()> {
        let c = &self.cams[i];
        let d = c.desc.clone().unwrap_or_default();
        let p = &d.profiles[j];
        let (Some(url), true) = (&d.ptz_url, p.ptz) else {
            return Err(Error::invalid(format!("{} doesn't pan, tilt or zoom", c.entities[j].id)));
        };
        let (action, body) = ptz_body(&p.token, data, &d.presets)?;
        call(url, PTZ, &action, &body, Some(&c.login))?;
        if action == "ContinuousMove" {
            let secs = data.get("continuous_duration").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.05, 10.0);
            timers::schedule(&format!("stop:{i}:{j}"), Duration::from_millis((secs * 1000.0) as u64), None)?;
        }
        Ok(())
    }
}

impl Plugin for Onvif {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let hosts: Vec<String> = cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        if hosts.is_empty() && !cfg.discover {
            bail!(
                "enter each camera's address (with :port when its ONVIF service isn't on port 80), or turn on finding cameras"
            );
        }
        ServiceDef::new("onvif", "ptz")
            .description("Move a camera that pans, tilts or zooms. `move_mode`: ContinuousMove (the default: at `speed` 0 to 1 for `continuous_duration` seconds), RelativeMove (by `distance` 0 to 1), GotoPreset (`preset`, its name or token) or Stop. `pan`: LEFT or RIGHT, `tilt`: UP or DOWN, `zoom`: ZOOM_IN or ZOOM_OUT.")
            .register()?;
        let known: BTreeMap<String, Desc> = storage::get_json("known").ok().flatten().unwrap_or_default();
        let login = Login { user: cfg.username.trim().to_string(), password: cfg.password.clone(), offset: 0 };
        // The addresses typed in, then the cameras found before (when finding is still on).
        let mut all: Vec<(String, bool)> = hosts.iter().map(|h| (h.clone(), false)).collect();
        if cfg.discover {
            for (h, d) in &known {
                if d.endpoint.is_some() && !all.iter().any(|(a, _)| bare(a) == bare(h)) {
                    all.push((h.clone(), true));
                }
            }
        }
        let mut cams = vec![];
        for (host, found) in all {
            let mut c = Cam::new(&host, &login);
            c.found = found;
            if let Some(d) = known.get(&host) {
                c.endpoint = d.endpoint.clone();
                c.apply(d.clone())?;
                for e in c.entities.iter_mut().chain(&mut c.sensors) {
                    e.unavailable()?;
                }
            }
            cams.push(c);
        }
        let sock = if cfg.discover {
            match UdpSocket::open() {
                Ok(s) => Some(s),
                Err(e) => {
                    warn!("can't look for ONVIF cameras: {e}");
                    None
                }
            }
        } else {
            None
        };
        let mut me = Onvif { cams, known, login, sock };
        me.discover();
        me.check()?;
        if me.sock.is_some() {
            timers::every("discover", DISCOVER_EVERY)?;
        }
        timers::every("check", Duration::from_secs(cfg.check_seconds.max(15)))?;
        if cfg.events {
            timers::every("pull", PULL_EVERY)?;
        }
        Ok(me)
    }

    fn shutdown(&mut self) {
        for c in &mut self.cams {
            c.unsubscribe();
        }
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if let Some(rest) = timer.strip_prefix("stop:") {
            let mut n = rest.split(':').filter_map(|x| x.parse::<usize>().ok());
            if let (Some(i), Some(j)) = (n.next(), n.next())
                && let Some(c) = self.cams.get(i)
                && let Some(d) = &c.desc
                && let (Some(url), Some(p)) = (&d.ptz_url, d.profiles.get(j))
            {
                let (action, body) = stop_body(&p.token);
                if let Err(e) = call(url, PTZ, &action, &body, Some(&c.login)) {
                    warn!("couldn't stop {}: {e}", c.host);
                }
            }
            return Ok(());
        }
        if timer == "pull" {
            return self.pull();
        }
        if timer == "discover" {
            if self.discover() {
                return self.check();
            }
            return Ok(());
        }
        self.check()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("camera", "stream_source") {
            let Some((i, j)) = call.entity_ids.first().and_then(|e| self.find(e)) else {
                return Err(Error::invalid("no such camera"));
            };
            let c = &self.cams[i];
            let p = &c.desc.as_ref().expect("has entities").profiles[j];
            let mut answer = json!({ "stream_url": p.stream });
            if p.talk {
                answer["talk"] = json!("backchannel");
            }
            if let Some(s) = &p.snapshot {
                answer["snapshot_url"] = json!(s);
            }
            if !c.login.user.is_empty() {
                answer["username"] = json!(c.login.user);
                answer["password"] = json!(c.login.password);
            }
            return Ok(Some(answer));
        }
        if call.is("onvif", "ptz") {
            for eid in &call.entity_ids {
                let Some((i, j)) = self.find(eid) else { continue };
                self.ptz(i, j, &call.data)?;
            }
            return Ok(None);
        }
        Err(call.unsupported())
    }
}

export_plugin!(Onvif);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_pointed_at_the_camera() {
        assert_eq!(
            rehost(
                "rtsp://10.0.0.5:554/Streaming/Channels/101?transportmode=unicast&profile=Profile_1",
                "192.168.1.60:8000"
            ),
            "rtsp://192.168.1.60:554/Streaming/Channels/101?transportmode=unicast&profile=Profile_1"
        );
        assert_eq!(rehost("http://192.168.1.60/onvif/Media", "192.168.1.60"), "http://192.168.1.60/onvif/Media");
        assert_eq!(rehost("rtsp://user:pw@[fe80::1]:8554/live", "cam.lan"), "rtsp://user:pw@cam.lan:8554/live");
        assert_eq!(rehost("http://10.0.0.5:8080", "192.168.1.60"), "http://192.168.1.60:8080/");
        assert_eq!(parts("rtsp://192.168.1.60/live").map(|p| p.2), Some(None));
        assert_eq!(bare("192.168.1.60:2020"), "192.168.1.60");
    }

    #[test]
    fn ptz_requests() {
        let presets = vec![Preset { token: "1".into(), name: "Driveway".into() }];
        let (a, b) = ptz_body("main", &json!({ "pan": "LEFT", "tilt": "up", "speed": 0.8 }), &presets).unwrap();
        assert_eq!(a, "ContinuousMove");
        assert!(b.contains(r#"<tt:PanTilt x="-0.8" y="0.8"/><tt:Zoom x="0"/>"#), "{b}");
        let (a, b) = ptz_body("main", &json!({ "move_mode": "RelativeMove", "zoom": "ZOOM_OUT" }), &presets).unwrap();
        assert_eq!(a, "RelativeMove");
        assert!(b.contains(r#"<tt:Zoom x="-0.1"/>"#), "{b}");
        let (_, b) = ptz_body("main", &json!({ "move_mode": "GotoPreset", "preset": "driveway" }), &presets).unwrap();
        assert!(b.contains("<PresetToken>1</PresetToken>"), "{b}");
        let e = ptz_body("main", &json!({ "move_mode": "GotoPreset", "preset": "porch" }), &presets).unwrap_err();
        assert!(e.to_string().contains("Driveway"), "{e}");
        assert_eq!(ptz_body("main", &json!({ "move_mode": "Stop" }), &[]).unwrap().0, "Stop");
        assert!(ptz_body("main", &json!({ "move_mode": "Dance" }), &[]).is_err());
    }

    #[test]
    fn profiles_with_an_audio_output_can_talk() {
        let x = r#"<trt:GetProfilesResponse>
            <trt:Profiles token="main"><tt:Name>main</tt:Name>
              <tt:AudioOutputConfiguration token="out"><tt:OutputToken>speaker</tt:OutputToken></tt:AudioOutputConfiguration>
            </trt:Profiles>
            <trt:Profiles token="sub"><tt:Name>sub</tt:Name></trt:Profiles>
            </trt:GetProfilesResponse>"#;
        let talk: Vec<bool> = all(x, "Profiles").iter().map(|p| has_speaker(p.body)).collect();
        assert_eq!(talk, [true, false]);
        // Profiles stored before talk was known read back without it.
        let old = json!({ "token": "main", "name": "main", "encoding": "H264", "width": 0, "height": 0,
            "ptz": false, "stream": "rtsp://cam/live", "snapshot": null });
        assert!(!runewatt_plugin_sdk::serde_json::from_value::<Prof>(old).unwrap().talk);
    }
}
