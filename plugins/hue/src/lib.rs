//! Philips Hue via the bridge's local CLIP v2 API.
//!
//! Bridge discovery: mDNS `_hue._tcp.local.` unless `host` is configured.
//! Pairing: press the link button, then call `hue.pair` (POST /api with
//! generateclientkey); the key is kept in plugin storage.
//! Lights: GET/PUT /clip/v2/resource/light[/<id>] with `hue-application-key`.
//! TLS: the bridge's certificate is issued by Signify's private CA for the
//! bridge id, so public-roots validation can't work; this prototype pins on
//! first use.

use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::BTreeMap;

const TRANSITION: u32 = 32;

#[derive(Deserialize)]
struct Cfg {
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
    #[serde(default = "Vec::new")]
    data: Vec<T>,
}
#[derive(Deserialize, Debug, Clone)]
struct ApiError {
    description: String,
}

#[derive(Deserialize, Debug, Clone)]
struct Light {
    id: String,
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
    xy: Xy,
}
#[derive(Deserialize, Debug, Clone, Copy)]
struct Xy {
    x: f64,
    y: f64,
}

struct Hue {
    host: String,
    key: Option<String>,
    bridge_id: Option<String>,
    lights: BTreeMap<String, (Entity, Light)>,
    misses: u32,
}

impl Hue {
    fn url(&self, path: &str) -> String {
        format!("https://{}{path}", self.host)
    }

    fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<Vec<T>> {
        let key = self.key.as_deref().ok_or("not paired yet: press the bridge's link button and call hue.pair")?;
        let r = Request::get(self.url(path)).header("hue-application-key", key).send_lan(Trust::TrustOnFirstUse)?;
        if r.status == 403 {
            bail!("the bridge rejected the application key (unpaired?); call hue.pair again");
        }
        let env: Envelope<T> = r.error_for_status()?.json()?;
        if let Some(e) = env.errors.first() {
            bail!("bridge error: {}", e.description);
        }
        Ok(env.data)
    }

    fn put(&self, path: &str, body: &Value) -> Result<()> {
        let key = self.key.as_deref().ok_or("not paired")?;
        let r = Request::put(self.url(path))
            .header("hue-application-key", key)
            .json(body)?
            .send_lan(Trust::TrustOnFirstUse)?;
        let env: Envelope<Value> = r.json()?;
        if let Some(e) = env.errors.first() {
            bail!("bridge error: {}", e.description);
        }
        Ok(())
    }

    fn pair(&mut self) -> Result<Value> {
        let r = Request::post(self.url("/api"))
            .json(&json!({ "devicetype": "runewatt#plugin", "generateclientkey": true }))?
            .send_lan(Trust::TrustOnFirstUse)?;
        let v: Value = r.error_for_status()?.json()?;
        let first = v.get(0).cloned().unwrap_or(Value::Null);
        if let Some(err) = first.get("error") {
            if err.get("type").and_then(Value::as_u64) == Some(101) {
                bail!("press the link button on the Hue Bridge, then call hue.pair within 30 seconds");
            }
            bail!("pairing failed: {}", err.get("description").and_then(Value::as_str).unwrap_or("unknown"));
        }
        let user = first
            .pointer("/success/username")
            .and_then(Value::as_str)
            .ok_or("unexpected pairing response")?
            .to_string();
        storage::set_string("app_key", &user)?;
        if let Some(ck) = first.pointer("/success/clientkey").and_then(Value::as_str) {
            // The client key is only needed for the Entertainment API; keep it for later.
            storage::set_string("client_key", ck)?;
        }
        self.key = Some(user);
        self.sync()?;
        info!("paired with Hue Bridge {}; {} lights", self.host, self.lights.len());
        Ok(json!({ "paired": true, "lights": self.lights.len() }))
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
            if let Some(c) = &l.color {
                a["xy_color"] = json!([round3(c.xy.x), round3(c.xy.y)]);
            }
        }
        if let Some(s) = l.color_temperature.as_ref().and_then(|c| c.mirek_schema.as_ref()) {
            a["min_color_temp_kelvin"] = json!(1_000_000 / s.mirek_maximum.max(1));
            a["max_color_temp_kelvin"] = json!(1_000_000 / s.mirek_minimum.max(1));
        }
        ((if l.on.on { "on" } else { "off" }).to_string(), a)
    }

    fn sync(&mut self) -> Result<()> {
        let lights: Vec<Light> = self.get("/clip/v2/resource/light")?;
        if self.bridge_id.is_none() {
            let bridge: Vec<Value> = self.get("/clip/v2/resource/bridge")?;
            self.bridge_id = bridge.first().and_then(|b| b.get("bridge_id")).and_then(Value::as_str).map(String::from);
        }
        for l in lights {
            let (state, attrs) = Self::attrs(&l);
            match self.lights.get_mut(&l.id) {
                Some((e, cached)) => {
                    e.set(&state, attrs)?;
                    *cached = l;
                }
                None => {
                    let dev_id = l.owner.as_ref().map(|o| o.rid.clone()).unwrap_or_else(|| l.id.clone());
                    let dev = DeviceInfo::new(format!("hue:{dev_id}"), &l.metadata.name)
                        .manufacturer("Signify")
                        .via(format!("hue:{}", self.bridge_id.clone().unwrap_or_default()));
                    let e = Entity::register(
                        EntityDescription::new("light", &l.id).name(&l.metadata.name).features(TRANSITION).device(&dev),
                        &state,
                        attrs,
                    )?;
                    self.lights.insert(l.id.clone(), (e, l));
                }
            }
        }
        Ok(())
    }

    fn light_for(&self, entity_id: &str) -> Option<(String, Light)> {
        self.lights.iter().find(|(_, (e, _))| e.id == entity_id).map(|(id, (_, l))| (id.clone(), l.clone()))
    }

    fn turn_on_body(call: &ServiceCall, light: &Light) -> Result<Value> {
        let mut b = json!({ "on": { "on": true } });
        if let Some(br) = call.f64("brightness") {
            b["dimming"] = json!({ "brightness": (br / 255.0 * 100.0).clamp(0.0, 100.0) });
        } else if let Some(p) = call.f64("brightness_pct") {
            b["dimming"] = json!({ "brightness": p.clamp(0.0, 100.0) });
        }
        if let Some(k) = call.f64("color_temp_kelvin") {
            let schema =
                light.color_temperature.as_ref().ok_or("this light has no color temperature")?.mirek_schema.as_ref();
            let (lo, hi) = schema.map(|s| (s.mirek_minimum, s.mirek_maximum)).unwrap_or((153, 500));
            let mirek = ((1_000_000.0 / k.max(1.0)).round() as u32).clamp(lo, hi);
            b["color_temperature"] = json!({ "mirek": mirek });
        }
        let xy = match (call.data.get("xy_color"), call.data.get("rgb_color")) {
            (Some(Value::Array(a)), _) if a.len() == 2 => {
                Some(Xy { x: a[0].as_f64().unwrap_or(0.3), y: a[1].as_f64().unwrap_or(0.3) })
            }
            (_, Some(Value::Array(a))) if a.len() == 3 => {
                let c: Vec<f64> = a.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect();
                Some(rgb_to_xy(c[0], c[1], c[2]))
            }
            _ => None,
        };
        if let Some(xy) = xy {
            if light.color.is_none() {
                bail!("this light does not support color");
            }
            b["color"] = json!({ "xy": { "x": round4(xy.x), "y": round4(xy.y) } });
        }
        if let Some(t) = call.f64("transition") {
            b["dynamics"] = json!({ "duration": (t * 1000.0).round() as u64 });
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

impl Plugin for Hue {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let host = match cfg.host.clone().filter(|h| !h.is_empty()) {
            Some(h) => h,
            None => {
                let found = browse_mdns("_hue._tcp.local.", Duration::from_secs(3))?;
                let b = found.first().ok_or("no Hue Bridge found via mDNS; enter its IP address")?;
                let ip = b.addresses.first().cloned().unwrap_or_else(|| b.hostname.trim_end_matches('.').to_string());
                info!("discovered Hue Bridge {} at {ip}", b.instance_name);
                ip
            }
        };
        let key = cfg.app_key.clone().filter(|k| !k.is_empty()).or(storage::get_string("app_key")?);
        ServiceDef::new("hue_bridge", "pair")
            .description("Press the link button on the bridge, then call this within 30 seconds.")
            .response(ResponseSupport::Optional)
            .register()?;
        let mut me = Hue { host, key, bridge_id: None, lights: BTreeMap::new(), misses: 0 };
        if me.key.is_some() {
            me.sync()?;
            info!("Hue Bridge {} ready with {} lights", me.host, me.lights.len());
        } else {
            warn!("not paired: press the link button on the Hue Bridge and call hue.pair");
        }
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(2)))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        if self.key.is_none() {
            return Ok(());
        }
        match self.sync() {
            Ok(()) => {
                self.misses = 0;
                Ok(())
            }
            Err(e) => {
                self.misses += 1;
                if self.misses >= 3 {
                    for (ent, _) in self.lights.values_mut() {
                        ent.unavailable()?;
                    }
                }
                Err(e)
            }
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("hue_bridge", "pair") {
            return self.pair().map(Some);
        }
        for eid in call.entity_ids.clone() {
            let Some((id, light)) = self.light_for(&eid) else { continue };
            let body = match call.service.as_str() {
                "turn_on" => Self::turn_on_body(&call, &light)?,
                "turn_off" => {
                    let mut b = json!({ "on": { "on": false } });
                    if let Some(t) = call.f64("transition") {
                        b["dynamics"] = json!({ "duration": (t * 1000.0).round() as u64 });
                    }
                    b
                }
                "toggle" => json!({ "on": { "on": !light.on.on } }),
                _ => return Err(call.unsupported()),
            };
            self.put(&format!("/clip/v2/resource/light/{id}"), &body)?;
        }
        self.sync()?;
        Ok(None)
    }
}

export_plugin!(Hue);
