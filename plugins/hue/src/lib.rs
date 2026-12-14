//! Philips Hue via the bridge's local CLIP v2 API.
//!
//! Bridge discovery: mDNS `_hue._tcp.local.` unless `host` is configured.
//! Pairing: press the link button, then call `hue_bridge.pair` (POST /api with
//! generateclientkey); the key is kept in plugin storage.
//! Full resource snapshots, individual/group light controls and scene recall.
//! TLS: the bridge's certificate is issued by Signify's private CA for the
//! bridge id, so public-roots validation can't work; this integration pins on
//! first use.

macro_rules! ensure {
    ($condition:expr, $($message:tt)*) => { if !$condition { bail!($($message)*); } };
}

mod actions;
mod controls;
mod inventory;
mod motion_areas;
mod motion_management;
mod sensors;
mod stream;

use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::setup;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// What to do before the bridge lets Runewatt in.
const PAIR_PROMPT: &str = "Press the link button on the Hue Bridge, then run Pair bridge";

const TRANSITION: u32 = 32;

#[derive(Deserialize)]
struct Cfg {
    #[serde(flatten)]
    motion: motion_management::Draft,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    app_key: Option<String>,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    5
}

#[derive(Deserialize, Debug, Clone)]
struct Envelope<T> {
    #[serde(default)]
    errors: Vec<ApiError>,
    data: Vec<T>,
}
#[derive(Deserialize, Debug, Clone)]
struct ApiError {
    description: String,
}

#[derive(Deserialize, Debug, Clone)]
struct Light {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    owner: Option<Owner>,
    metadata: Metadata,
    on: On,
    #[serde(default)]
    dimming: Option<Dimming>,
    #[serde(default)]
    color_temperature: Option<ColorTemp>,
    #[serde(default)]
    color: Option<Color>,
}
#[derive(Deserialize, Debug, Clone)]
struct Owner {
    rid: String,
}
#[derive(Deserialize, Debug, Clone)]
struct Metadata {
    name: String,
}
#[derive(Deserialize, Debug, Clone)]
struct On {
    on: bool,
}
#[derive(Deserialize, Debug, Clone)]
struct Dimming {
    brightness: f64,
}
#[derive(Deserialize, Debug, Clone)]
struct ColorTemp {
    mirek: Option<u32>,
    #[serde(default)]
    mirek_valid: bool,
    mirek_schema: Option<MirekSchema>,
}
#[derive(Deserialize, Debug, Clone)]
struct MirekSchema {
    mirek_minimum: u32,
    mirek_maximum: u32,
}
#[derive(Deserialize, Debug, Clone)]
struct Color {
    xy: Option<Xy>,
}
#[derive(Deserialize, Debug, Clone, Copy)]
struct Xy {
    x: f64,
    y: f64,
}

struct Hue {
    motion_draft: motion_management::Draft,
    host: String,
    key: Option<String>,
    bridge_id: Option<String>,
    lights: BTreeMap<String, (Entity, Light)>,
    scenes: BTreeMap<String, (Entity, Value)>,
    sensors: BTreeMap<String, Entity>,
    sensor_controls: BTreeMap<String, controls::Control>,
    actions: BTreeMap<String, actions::Action>,
    resources: BTreeMap<String, Value>,
    stream: Option<stream::Stream>,
    stream_retry_at: u64,
    stream_error: Option<String>,
    last_snapshot: u64,
    seen: VecDeque<String>,
    watermarks: BTreeMap<String, i64>,
    descriptions: BTreeMap<String, Value>,
    status: Entity,
    retry_at: u64,
    configured_key: Option<String>,
}

impl Hue {
    fn url(&self, path: &str) -> String {
        format!("https://{}{path}", self.host)
    }

    fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<Vec<T>> {
        let key = self.key.as_deref().ok_or(PAIR_PROMPT)?;
        let r = Request::get(self.url(path)).header("hue-application-key", key).send_lan(Trust::TrustOnFirstUse)?;
        self.check_status(r.status)?;
        let env: Envelope<T> = r.json()?;
        if let Some(e) = env.errors.first() {
            bail!("Bridge error: {}", self.safe_error(&e.description));
        }
        Ok(env.data)
    }

    fn put(&self, path: &str, body: &Value) -> Result<()> {
        let key = self.key.as_deref().ok_or("not paired")?;
        let r = Request::put(self.url(path))
            .header("hue-application-key", key)
            .json(body)?
            .send_lan(Trust::TrustOnFirstUse)?;
        self.check_status(r.status)?;
        let env: Envelope<Value> = r.json()?;
        if let Some(e) = env.errors.first() {
            bail!("Bridge error: {}", self.safe_error(&e.description));
        }
        if !env.data.iter().any(|v| v["rid"].as_str() == path.rsplit('/').next()) {
            bail!("The bridge did not acknowledge the command");
        }
        Ok(())
    }

    fn pair(&mut self) -> Result<Value> {
        self.stream = None;
        self.stream_retry_at = 0;
        self.resolve_host()?;
        let r = Request::post(self.url("/api"))
            .json(&json!({ "devicetype": "runewatt#plugin", "generateclientkey": true }))?
            .send_lan(Trust::TrustOnFirstUse)?;
        self.check_status(r.status)?;
        let v: Value = r.json()?;
        let first = v.get(0).cloned().unwrap_or(Value::Null);
        if let Some(err) = first.get("error") {
            if err.get("type").and_then(Value::as_u64) == Some(101) {
                bail!("press the link button on the Hue Bridge, then run Pair bridge within 30 seconds");
            }
            bail!("pairing failed: {}", err.get("description").and_then(Value::as_str).unwrap_or("unknown"));
        }
        let user = first
            .pointer("/success/username")
            .and_then(Value::as_str)
            .ok_or("unexpected pairing response")?
            .to_string();
        valid_key(&user)?;
        storage::set_string("app_key", &user)?;
        storage::set_string("paired_host", &self.host)?;
        storage::set_json("pair_config_key", &self.configured_key)?;
        if let Some(ck) = first.pointer("/success/clientkey").and_then(Value::as_str) {
            // The client key is only needed for the Entertainment API; keep it for later.
            storage::set_string("client_key", ck)?;
        }
        self.key = Some(user);
        self.refresh()?;
        info!("paired with Hue Bridge {}; {} lights", self.host, self.lights.len());
        Ok(json!({ "paired": true, "lights": self.lights.len(), "scenes": self.scenes.len() }))
    }

    fn attrs(l: &Light) -> (String, Value) {
        let mut modes = vec![];
        if l.color_temperature.is_some() {
            modes.push("color_temp");
        }
        if l.color.is_some() {
            modes.push("xy");
        }
        if modes.is_empty() {
            modes.push(if l.dimming.is_some() { "brightness" } else { "onoff" });
        }
        let ct_active = l.color_temperature.as_ref().is_some_and(|c| c.mirek.is_some() && c.mirek_valid);
        let mode = if ct_active {
            "color_temp"
        } else if l.color.is_some() {
            "xy"
        } else {
            modes[0]
        };
        let mut a = json!({ "supported_color_modes": modes, "friendly_name": l.metadata.name });
        if l.on.on {
            a["color_mode"] = json!(mode);
            if let Some(d) = &l.dimming {
                a["brightness"] = json!(((d.brightness / 100.0) * 255.0).round().clamp(1.0, 255.0) as u8);
            }
            if ct_active {
                let m = l.color_temperature.as_ref().unwrap().mirek.unwrap().max(1);
                a["color_temp_kelvin"] = json!(1_000_000 / m);
            }
            if let Some(xy) = l.color.as_ref().and_then(|c| c.xy) {
                a["xy_color"] = json!([round3(xy.x), round3(xy.y)]);
            }
        }
        if let Some(s) = l.color_temperature.as_ref().and_then(|c| c.mirek_schema.as_ref()) {
            a["min_color_temp_kelvin"] = json!(1_000_000 / s.mirek_maximum.max(1));
            a["max_color_temp_kelvin"] = json!(1_000_000 / s.mirek_minimum.max(1));
        }
        ((if l.on.on { "on" } else { "off" }).to_string(), a)
    }

    fn safe_error(&self, message: &str) -> String {
        let value = match self.key.as_deref() {
            Some(key) => message.replace(key, "[redacted]"),
            None => message.to_owned(),
        };
        value.chars().take(240).collect()
    }

    fn check_status(&self, status: u16) -> Result<()> {
        match status {
            200..=299 => Ok(()),
            401 | 403 => Err(Error::unavailable(
                "The bridge rejected the application key. Press its link button and run Pair bridge, or replace the key in settings.",
            )),
            300..=399 => Err(Error::unavailable(
                "The bridge redirected the request; redirects are not followed. Check its address.",
            )),
            _ => Err(Error::unavailable(format!("Hue Bridge returned HTTP {status}"))),
        }
    }

    fn resolve_host(&mut self) -> Result<()> {
        if self.host.is_empty() {
            let found = browse_mdns("_hue._tcp.local.", Duration::from_secs(3))?;
            let hosts: BTreeSet<_> = found
                .iter()
                .filter_map(|b| {
                    let host = b.addresses.iter().find(|a| !a.contains(':')).or_else(|| b.addresses.first())?;
                    let host = address(host).ok()?;
                    if b.port == 0 {
                        return None;
                    }
                    Some(if b.port == 443 { host } else { format!("{host}:{}", b.port) })
                })
                .collect();
            if hosts.len() != 1 {
                bail!("Found {} Hue bridges. Enter the intended bridge address in settings.", hosts.len());
            }
            self.host = address(hosts.first().unwrap())?;
            info!("discovered Hue Bridge at {}", self.host);
        }
        if self.key.is_none() {
            let paired_host = storage::get_string("paired_host")?;
            let saved_config = storage::get_json::<Option<String>>("pair_config_key")?.flatten();
            if paired_host.as_deref().is_none_or(|h| h == self.host) && saved_config == self.configured_key {
                self.key = storage::get_string("app_key")?;
                if self.key.is_some() && paired_host.is_none() {
                    storage::set_string("paired_host", &self.host)?;
                }
            }
            if self.key.is_none() {
                self.key = self.configured_key.clone();
            }
            if let Some(key) = &self.key {
                valid_key(key)?;
            }
        }
        Ok(())
    }

    fn sync(&mut self) -> Result<Value> {
        self.resolve_host()?;
        let values: Vec<Value> = self.get("/clip/v2/resource")?;
        let snapshot = inventory::Snapshot::parse(values.clone())?;
        self.apply_snapshot(&snapshot, false)?;
        self.resources = snapshot.resources.clone();
        self.save_snapshot()?;
        self.last_snapshot = timers::now_ms();
        let result = json!({"config_choices":motion_management::choices(&snapshot),"bridge_id":snapshot.bridge,"lights":snapshot.lights.iter().filter(|l| l.kind == "light").count(),
            "groups":snapshot.lights.iter().filter(|l| l.kind == "grouped_light").count(),"scenes":self.scenes.len(),"sensors":self.sensors.len(),
            "updates":if self.stream.is_some() {"push"} else {"polling"},"stream_error":self.stream_error});
        self.status.set("connected", result.clone())?;
        self.retry_at = 0;
        Ok(result)
    }

    fn save_snapshot(&self) -> Result<()> {
        let resources: Vec<_> = self.resources.values().collect();
        storage::set_json("snapshot", &json!({"host":self.host,"resources":resources}))
    }

    fn refresh(&mut self) -> Result<Value> {
        match self.sync() {
            Ok(value) => Ok(value),
            Err(e) => {
                self.stream = None;
                for (entity, _) in self.lights.values_mut() {
                    entity.unavailable()?;
                }
                for (entity, _) in self.scenes.values_mut() {
                    entity.unavailable()?;
                }
                for entity in self.sensors.values_mut() {
                    entity.unavailable()?;
                }
                for control in self.sensor_controls.values_mut() {
                    control.entity.unavailable()?;
                }
                for action in self.actions.values_mut() {
                    action.entity.unavailable()?;
                }
                let error = self.safe_error(&e.to_string());
                let state = if self.host.is_empty() {
                    "needs_setup"
                } else if self.key.is_none() || error.contains("rejected the application key") {
                    "needs_pairing"
                } else {
                    "unavailable"
                };
                let attributes = if state == "needs_pairing" && self.key.is_none() {
                    setup::Prompt::new(PAIR_PROMPT).attributes()
                } else {
                    json!({"error":error})
                };
                self.status.set(state, attributes)?;
                self.retry_at = timers::now_ms().saturating_add(30_000);
                Err(e)
            }
        }
    }

    fn light_for(&self, entity_id: &str) -> Option<(String, Light)> {
        self.lights.iter().find(|(_, (e, _))| e.id == entity_id).map(|(id, (_, l))| (id.clone(), l.clone()))
    }

    fn turn_on_body(call: &ServiceCall, light: &Light) -> Result<Value> {
        let mut b = json!({ "on": { "on": true } });
        if let Some(br) = number(call, "brightness", 0.0, 255.0)? {
            if light.dimming.is_none() {
                bail!("This light does not support brightness");
            }
            if br == 0.0 {
                b["on"]["on"] = json!(false);
            } else {
                b["dimming"] = json!({ "brightness": br / 255.0 * 100.0 });
            }
        } else if let Some(p) = number(call, "brightness_pct", 0.0, 100.0)? {
            if light.dimming.is_none() {
                bail!("This light does not support brightness");
            }
            if p == 0.0 {
                b["on"]["on"] = json!(false);
            } else {
                b["dimming"] = json!({ "brightness": p });
            }
        }
        if let Some(k) = number(call, "color_temp_kelvin", 1.0, 1_000_000.0)? {
            let schema =
                light.color_temperature.as_ref().ok_or("this light has no color temperature")?.mirek_schema.as_ref();
            let (lo, hi) = schema.map(|s| (s.mirek_minimum, s.mirek_maximum)).unwrap_or((153, 500));
            let mirek = ((1_000_000.0 / k.max(1.0)).round() as u32).clamp(lo, hi);
            b["color_temperature"] = json!({ "mirek": mirek });
        }
        if call.data.get("color_temp_kelvin").is_some()
            && (call.data.get("xy_color").is_some() || call.data.get("rgb_color").is_some())
        {
            bail!("Choose color or color temperature, not both");
        }
        if call.data.get("xy_color").is_some() && call.data.get("rgb_color").is_some() {
            bail!("Choose xy_color or rgb_color, not both");
        }
        let xy = match (call.data.get("xy_color"), call.data.get("rgb_color")) {
            (Some(Value::Array(a)), _) if a.len() == 2 => {
                let values: Vec<f64> = a
                    .iter()
                    .map(|v| {
                        v.as_f64()
                            .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
                            .ok_or("xy_color needs two numbers between 0 and 1")
                    })
                    .collect::<std::result::Result<_, _>>()?;
                if values[0] + values[1] > 1.0 {
                    bail!("xy_color coordinates must sum to at most 1");
                }
                Some(Xy { x: values[0], y: values[1] })
            }
            (_, Some(Value::Array(a))) if a.len() == 3 => {
                let c: Vec<f64> = a
                    .iter()
                    .map(|v| {
                        v.as_f64()
                            .filter(|v| v.is_finite() && (0.0..=255.0).contains(v))
                            .ok_or("rgb_color needs three numbers between 0 and 255")
                    })
                    .collect::<std::result::Result<_, _>>()?;
                Some(rgb_to_xy(c[0], c[1], c[2]))
            }
            (None, None) => None,
            _ => bail!("Use two xy_color coordinates or three rgb_color values"),
        };
        if let Some(xy) = xy {
            if light.color.is_none() {
                bail!("this light does not support color");
            }
            b["color"] = json!({ "xy": { "x": round4(xy.x), "y": round4(xy.y) } });
        }
        if let Some(duration) = transition(call)? {
            b["dynamics"] = json!({ "duration": duration });
        }
        Ok(b)
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

/// sRGB (0-255) -> CIE xy (gamut-agnostic; the bridge clamps to the bulb's gamut).
fn rgb_to_xy(r: f64, g: f64, b: f64) -> Xy {
    let lin = |c: f64| {
        let c = c / 255.0;
        if c > 0.04045 { ((c + 0.055) / 1.055).powf(2.4) } else { c / 12.92 }
    };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let x = r * 0.4124 + g * 0.3576 + b * 0.1805;
    let y = r * 0.2126 + g * 0.7152 + b * 0.0722;
    let z = r * 0.0193 + g * 0.1192 + b * 0.9505;
    let sum = x + y + z;
    if sum == 0.0 { Xy { x: 0.3127, y: 0.3290 } } else { Xy { x: x / sum, y: y / sum } }
}

fn address(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.chars().any(|c| c.is_whitespace() || c.is_control() || "/\\?#@".contains(c)) {
        bail!("Enter a bridge hostname or IP, optionally with a port, without a URL path");
    }
    let authority = if raw.parse::<std::net::Ipv6Addr>().is_ok() { format!("[{raw}]") } else { raw.to_owned() };
    let url = url::Url::parse(&format!("https://{authority}/"))
        .map_err(|_| Error::invalid("Enter a valid bridge address"))?;
    if url.host_str().is_none() {
        bail!("Enter a valid bridge address");
    }
    Ok(url.origin().ascii_serialization().trim_start_matches("https://").to_owned())
}

fn valid_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 512 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        bail!("Enter a valid Hue application key");
    }
    Ok(())
}

fn number(call: &ServiceCall, key: &str, min: f64, max: f64) -> Result<Option<f64>> {
    call.data
        .get(key)
        .map(|v| {
            v.as_f64()
                .filter(|v| v.is_finite() && (min..=max).contains(v))
                .ok_or_else(|| Error::invalid(format!("{key} must be between {min} and {max}")))
        })
        .transpose()
}

fn transition(call: &ServiceCall) -> Result<Option<u64>> {
    let Some(value) = call.data.get("transition") else { return Ok(None) };
    let seconds = value
        .as_f64()
        .filter(|v| v.is_finite() && (0.0..=65_535.0).contains(v))
        .ok_or("Transition must be between 0 and 65535 seconds")?;
    Ok(Some((seconds * 1000.0).round() as u64))
}

impl Plugin for Hue {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !(2..=3600).contains(&cfg.poll_seconds) {
            bail!("Refresh interval must be between 2 and 3600 seconds");
        }
        let host = cfg.host.as_deref().filter(|h| !h.trim().is_empty()).map(address).transpose()?.unwrap_or_default();
        let configured_key = cfg.app_key.filter(|k| !k.is_empty());
        if let Some(key) = &configured_key {
            valid_key(key)?;
        }
        ServiceDef::new("hue_bridge", "pair")
            .name("Pair bridge")
            .description("Press the link button on your Hue Bridge, then run this within 30 seconds.")
            .response(ResponseSupport::Optional)
            .register()?;
        ServiceDef::new("hue_bridge", "test_connection")
            .name("Test connection")
            .description("Check the bridge and refresh its lights, rooms, zones, scenes and sensors.")
            .response(ResponseSupport::Optional)
            .register()?;
        for (service, name) in [
            ("create_motion_area", "Create motion area"),
            ("update_motion_area", "Update motion area"),
            ("delete_motion_area", "Delete motion area"),
        ] {
            ServiceDef::new("hue_bridge", service)
                .name(name)
                .description("Use the saved MotionAware settings. Saving settings alone never changes the bridge.")
                .response(ResponseSupport::Optional)
                .register()?;
        }
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("Hue connection").diagnostic(),
            "connecting",
            json!({}),
        )?;
        let mut me = Hue {
            motion_draft: cfg.motion,
            host,
            key: None,
            configured_key,
            bridge_id: None,
            lights: BTreeMap::new(),
            scenes: BTreeMap::new(),
            sensors: BTreeMap::new(),
            sensor_controls: BTreeMap::new(),
            actions: BTreeMap::new(),
            resources: BTreeMap::new(),
            stream: None,
            stream_retry_at: 0,
            stream_error: None,
            last_snapshot: 0,
            seen: storage::get_json::<VecDeque<String>>("seen-events")?
                .unwrap_or_default()
                .into_iter()
                .take(256)
                .collect(),
            watermarks: storage::get_json::<BTreeMap<String, i64>>("action-watermarks")?
                .unwrap_or_default()
                .into_iter()
                .take(4096)
                .collect(),
            descriptions: BTreeMap::new(),
            status,
            retry_at: 0,
        };
        // Re-register cached inventory unavailable so a successful refresh can remove
        // resources deleted while Runewatt was stopped, without treating an outage as deletion.
        if let Some(saved) = storage::get_json::<Value>("snapshot")?
            && let Some(resources) = saved["resources"].as_array()
            && let Ok(snapshot) = inventory::Snapshot::parse(resources.clone())
        {
            me.apply_snapshot(&snapshot, true)?;
        }
        if let Err(e) = me.refresh() {
            warn!("{}", me.safe_error(&e.to_string()));
        }
        timers::every("poll", Duration::from_secs(cfg.poll_seconds))?;
        timers::every("events", Duration::from_millis(250))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "events" {
            return self.event_tick();
        }
        if self.stream.is_some() && timers::now_ms().saturating_sub(self.last_snapshot) < 60_000 {
            return Ok(());
        }
        if timers::now_ms() < self.retry_at {
            return Ok(());
        }
        match self.refresh() {
            Ok(_) => Ok(()),
            // Waiting for the person to set up or pair, as the status entity says: not a failure.
            Err(_) if matches!(self.status.state(), Some("needs_setup" | "needs_pairing")) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain == "hue_bridge"
            && matches!(call.service.as_str(), "create_motion_area" | "update_motion_area" | "delete_motion_area")
        {
            ensure!(
                call.entity_ids.is_empty() && call.data.as_object().is_some_and(|d| d.is_empty()),
                "Use the saved MotionAware settings; these actions accept no extra fields or targets."
            );
            return self.manage_motion(&call.service).map(Some);
        }
        if call.is("hue_bridge", "pair") {
            return self.pair().map(Some);
        }
        if call.is("hue_bridge", "test_connection") {
            return self.refresh().map(Some);
        }
        if call.entity_ids.is_empty() {
            bail!("Choose Hue lights, scenes or sensor controls");
        }
        if self.status.state() != Some("connected") {
            bail!("The Hue Bridge is not connected. Test its connection or pair it first.");
        }
        // Validate every target and command before changing any device.
        let mut commands = Vec::new();
        let mut seen = BTreeSet::new();
        for eid in &call.entity_ids {
            if !seen.insert(eid) {
                continue;
            }
            if matches!(call.domain.as_str(), "switch" | "number") {
                commands.push(self.sensor_command(eid, &call)?);
                continue;
            }
            if call.domain == "scene" && call.service == "turn_on" {
                let (id, (entity, _)) = self
                    .scenes
                    .iter()
                    .find(|(_, (e, _))| &e.id == eid)
                    .ok_or("Choose a Hue scene belonging to this bridge")?;
                if entity.state() == Some("unavailable") {
                    bail!("This Hue scene is unavailable");
                }
                let mut body = json!({"recall":{"action":"active"}});
                if let Some(duration) = transition(&call)? {
                    body["recall"]["duration"] = json!(duration);
                }
                commands.push((format!("/clip/v2/resource/scene/{id}"), body));
                continue;
            }
            if call.domain != "light" {
                return Err(call.unsupported());
            }
            let (id, light) = self.light_for(eid).ok_or("Choose a Hue light belonging to this bridge")?;
            if self.lights[&id].0.state() == Some("unavailable") {
                bail!("This Hue light is unavailable");
            }
            let body = match call.service.as_str() {
                "turn_on" => Self::turn_on_body(&call, &light)?,
                "turn_off" | "toggle" => {
                    let mut b = json!({"on":{"on":call.service == "toggle" && !light.on.on}});
                    if let Some(duration) = transition(&call)? {
                        b["dynamics"] = json!({"duration":duration});
                    }
                    b
                }
                _ => return Err(call.unsupported()),
            };
            commands.push((format!("/clip/v2/resource/{}/{id}", light.kind), body));
        }
        for (path, body) in commands {
            if let Err(e) = self.put(&path, &body) {
                // Never retry commands: an interrupted response may already have applied.
                let _ = self.refresh();
                return Err(e);
            }
        }
        if let Err(e) = self.refresh() {
            warn!("Command accepted; state refresh failed: {}", self.safe_error(&e.to_string()));
        }
        Ok(None)
    }
}

export_plugin!(Hue);
