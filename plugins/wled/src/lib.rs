//! WLED LED controllers over their local JSON API.
//!
//! `GET /json` returns the state (`on`, `bri`, segments with colors and effect), the device
//! info (name, MAC, LED count, whether it has a white channel) and the effect names;
//! `GET /presets.json` the saved presets. Changes go to `POST /json/state` as a partial
//! state, with `"v": true` so the answer is the new state. Controllers are found by mDNS
//! (`_wled._tcp`) or typed in.
//!
//! Each controller is one light (its main segment's color and effect, the whole strip's
//! brightness) and, when it has presets, a preset select.

use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::BTreeMap;

const MDNS: &str = "_wled._tcp.local.";
const TIMEOUT: Duration = Duration::from_secs(5);
/// Light features: effect, transition.
const FEATURES: u32 = 4 | 32;
/// Polls in a row a controller can miss before it shows as unavailable.
const MISSES: u32 = 3;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    10
}

/// What the light shows, from a WLED state object.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    pub on: bool,
    pub bri: u8,
    pub color: Vec<u8>,
    pub fx: usize,
    pub preset: i64,
    pub main: u64,
}

impl Shown {
    pub fn parse(state: &Value) -> Self {
        let main = state["mainseg"].as_u64().unwrap_or(0);
        let segs = state["seg"].as_array().cloned().unwrap_or_default();
        let seg = segs.iter().find(|s| s["id"].as_u64() == Some(main)).or(segs.first()).cloned().unwrap_or_default();
        let color = seg["col"][0]
            .as_array()
            .map(|c| c.iter().map(|v| v.as_u64().unwrap_or(0).min(255) as u8).collect())
            .unwrap_or_default();
        Shown {
            on: state["on"].as_bool().unwrap_or(false),
            bri: state["bri"].as_u64().unwrap_or(0).min(255) as u8,
            color,
            fx: seg["fx"].as_u64().unwrap_or(0) as usize,
            preset: state["ps"].as_i64().unwrap_or(-1),
            main,
        }
    }
}

/// The light's state and attributes.
pub fn light_attrs(s: &Shown, rgbw: bool, effects: &[String]) -> (&'static str, Value) {
    let mode = if rgbw { "rgbw" } else { "rgb" };
    let mut a = json!({ "supported_color_modes": [mode], "effect_list": effects });
    if !s.on {
        return ("off", a);
    }
    a["brightness"] = json!(s.bri.max(1));
    a["color_mode"] = json!(mode);
    let c = |i: usize| s.color.get(i).copied().unwrap_or(0);
    if rgbw {
        a["rgbw_color"] = json!([c(0), c(1), c(2), c(3)]);
    } else {
        a["rgb_color"] = json!([c(0), c(1), c(2)]);
    }
    if let Some(e) = effects.get(s.fx) {
        a["effect"] = json!(e);
    }
    ("on", a)
}

/// The partial state for a `light.turn_on` call.
pub fn turn_on_body(call: &ServiceCall, main: u64, rgbw: bool, effects: &[String]) -> Result<Value> {
    let mut body = json!({ "on": true, "v": true });
    let bri = match (call.f64("brightness"), call.f64("brightness_pct")) {
        (Some(v), _) => Some(v),
        (None, Some(p)) => Some(p / 100.0 * 255.0),
        _ => None,
    };
    if let Some(b) = bri {
        if b <= 0.0 {
            body["on"] = json!(false);
        } else {
            body["bri"] = json!(b.round().clamp(1.0, 255.0) as u8);
        }
    }
    if let Some(t) = call.f64("transition") {
        body["tt"] = json!((t * 10.0).round().clamp(0.0, 65535.0) as u32);
    }
    let mut seg = json!({ "id": main });
    let color = |key: &str, n: usize| -> Result<Option<Vec<u8>>> {
        let Some(v) = call.data.get(key) else { return Ok(None) };
        let c =
            v.as_array().filter(|c| c.len() == n).ok_or_else(|| Error::invalid(format!("{key} needs {n} numbers")))?;
        Ok(Some(c.iter().map(|x| x.as_f64().unwrap_or(0.0).round().clamp(0.0, 255.0) as u8).collect()))
    };
    if let Some(mut c) = color("rgbw_color", 4)? {
        if !rgbw {
            c.truncate(3);
        }
        seg["col"] = json!([c]);
    } else if let Some(mut c) = color("rgb_color", 3)? {
        if rgbw {
            c.push(0);
        }
        seg["col"] = json!([c]);
    }
    if let Some(name) = call.str("effect") {
        let fx = effects
            .iter()
            .position(|e| e.eq_ignore_ascii_case(name))
            .ok_or_else(|| Error::invalid(format!("this controller has no effect \"{name}\"")))?;
        seg["fx"] = json!(fx);
    }
    if seg.as_object().is_some_and(|o| o.len() > 1) {
        body["seg"] = json!([seg]);
    }
    Ok(body)
}

struct Light {
    host: String,
    name: String,
    rgbw: bool,
    effects: Vec<String>,
    /// (id, name), by id.
    presets: Vec<(i64, String)>,
    shown: Shown,
    entity: Entity,
    preset: Option<Entity>,
    misses: u32,
}

struct Wled {
    cfg: Cfg,
    /// By MAC.
    lights: BTreeMap<String, Light>,
}

fn get(host: &str, path: &str) -> Result<Value> {
    Request::get(format!("http://{host}{path}"))
        .timeout(TIMEOUT)
        .send_lan(Trust::PublicRoots)?
        .error_for_status()?
        .json()
}

fn presets(host: &str) -> Vec<(i64, String)> {
    let Ok(v) = get(host, "/presets.json") else { return vec![] };
    let mut out: Vec<(i64, String)> = v
        .as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, p)| {
                    let id: i64 = k.parse().ok().filter(|id| *id > 0)?;
                    let name =
                        p["n"].as_str().filter(|n| !n.is_empty()).map_or_else(|| format!("Preset {id}"), String::from);
                    Some((id, name))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

impl Light {
    fn show(&mut self) -> Result<()> {
        let (state, attrs) = light_attrs(&self.shown, self.rgbw, &self.effects);
        self.entity.set(state, attrs)?;
        if let Some(p) = self.preset.as_mut() {
            let options: Vec<&str> = self.presets.iter().map(|(_, n)| n.as_str()).collect();
            let current = self.presets.iter().find(|(id, _)| *id == self.shown.preset).map(|(_, n)| n.as_str());
            p.set(current.unwrap_or("unknown"), json!({ "options": options }))?;
        }
        Ok(())
    }

    fn post(&mut self, body: &Value) -> Result<()> {
        let r = Request::post(format!("http://{}/json/state", self.host))
            .timeout(TIMEOUT)
            .json(body)?
            .send_lan(Trust::PublicRoots)?
            .error_for_status()?;
        let state: Value = r.json()?;
        if state.get("on").is_some() {
            self.shown = Shown::parse(&state);
        }
        self.show()
    }
}

impl Wled {
    /// Ask a controller what it is and add it (or move it to its new address).
    fn add(&mut self, host: &str) -> Result<()> {
        let all = get(host, "/json")?;
        let info = &all["info"];
        let mac = info["mac"].as_str().unwrap_or("").to_ascii_lowercase();
        if mac.len() != 12 {
            bail!("{host} doesn't look like a WLED controller");
        }
        if let Some(l) = self.lights.get_mut(&mac) {
            if l.host != host {
                info!("{} moved to {host}", l.name);
                l.host = host.to_string();
            }
            return Ok(());
        }
        let name = info["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("WLED").to_string();
        let rgbw = info["leds"]["rgbw"].as_bool().unwrap_or(false);
        let effects: Vec<String> = all["effects"]
            .as_array()
            .map(|e| e.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let presets = presets(host);
        let shown = Shown::parse(&all["state"]);
        let dev = DeviceInfo::new(format!("wled:{mac}"), &name)
            .manufacturer("WLED")
            .model(format!("{} LEDs", info["leds"]["count"].as_u64().unwrap_or(0)))
            .sw_version(info["ver"].as_str().unwrap_or(""))
            .mac(mac.clone());
        let (state, attrs) = light_attrs(&shown, rgbw, &effects);
        let entity = Entity::register(
            EntityDescription::new("light", format!("wled-{mac}")).name(&name).device(&dev).features(FEATURES),
            state,
            attrs,
        )?;
        let preset = if presets.is_empty() {
            None
        } else {
            Some(Entity::register(
                EntityDescription::new("select", format!("wled-{mac}-preset"))
                    .name(format!("{name} Preset"))
                    .device(&dev),
                "unknown",
                json!({}),
            )?)
        };
        info!("WLED {name} at {host}: {} effects, {} presets", effects.len(), presets.len());
        let mut l = Light { host: host.to_string(), name, rgbw, effects, presets, shown, entity, preset, misses: 0 };
        l.show()?;
        self.lights.insert(mac, l);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut hosts: Vec<String> =
            self.cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        if self.cfg.discover {
            match browse_mdns(MDNS, Duration::from_secs(3)) {
                Ok(found) => {
                    for s in found {
                        if let Some(ip) = s.addresses.first() {
                            hosts.push(if s.port == 80 || s.port == 0 {
                                ip.clone()
                            } else {
                                format!("{ip}:{}", s.port)
                            });
                        }
                    }
                }
                Err(e) => warn!("looking for WLED controllers: {e}"),
            }
        }
        for h in hosts {
            if let Err(e) = self.add(&h) {
                warn!("{h}: {e}");
            }
        }
        Ok(())
    }

    fn refresh(&mut self, mac: &str) -> Result<()> {
        let l = self.lights.get_mut(mac).expect("light");
        match get(&l.host, "/json/state") {
            Ok(state) => {
                l.misses = 0;
                l.shown = Shown::parse(&state);
                l.show()
            }
            Err(e) => {
                l.misses += 1;
                if l.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", l.name, l.host);
                }
                if l.misses >= MISSES {
                    l.entity.unavailable()?;
                    if let Some(p) = l.preset.as_mut() {
                        p.unavailable()?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl Plugin for Wled {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no controller addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("wled_lights", "discover")
            .description("Look for new WLED controllers on the network.")
            .register()?;
        let mut me = Wled { cfg, lights: BTreeMap::new() };
        me.scan()?;
        info!("{} WLED controllers", me.lights.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            return self.scan();
        }
        let macs: Vec<String> = self.lights.keys().cloned().collect();
        for m in macs {
            self.refresh(&m)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("wled_lights", "discover") {
            let before = self.lights.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.lights.len() - before, "controllers": self.lights.len() })));
        }
        for eid in &call.entity_ids {
            let Some(l) = self
                .lights
                .values_mut()
                .find(|l| l.entity.id == *eid || l.preset.as_ref().is_some_and(|p| p.id == *eid))
            else {
                continue;
            };
            let body = match (call.domain.as_str(), call.service.as_str()) {
                ("light", "turn_on") => turn_on_body(&call, l.shown.main, l.rgbw, &l.effects)?,
                ("light", "turn_off") => {
                    let mut b = json!({ "on": false, "v": true });
                    if let Some(t) = call.f64("transition") {
                        b["tt"] = json!((t * 10.0).round().clamp(0.0, 65535.0) as u32);
                    }
                    b
                }
                ("light", "toggle") => json!({ "on": !l.shown.on, "v": true }),
                ("select", "select_option") => {
                    let want = call.str("option").ok_or_else(|| Error::invalid("select_option needs `option`"))?;
                    let (id, _) = l
                        .presets
                        .iter()
                        .find(|(_, n)| n == want)
                        .ok_or_else(|| Error::invalid(format!("no preset \"{want}\"")))?;
                    json!({ "ps": id, "v": true })
                }
                _ => return Err(call.unsupported()),
            };
            l.post(&body)?;
            debug!("{} {}.{}", l.name, call.domain, call.service);
        }
        Ok(None)
    }
}

export_plugin!(Wled);

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Value {
        json!({ "on": true, "bri": 128, "ps": 2, "mainseg": 1, "seg": [
            { "id": 0, "col": [[1, 2, 3]], "fx": 9 },
            { "id": 1, "col": [[255, 160, 0, 20], [0, 0, 0, 0]], "fx": 2 },
        ] })
    }

    #[test]
    fn reads_the_main_segment() {
        let s = Shown::parse(&state());
        assert_eq!(s, Shown { on: true, bri: 128, color: vec![255, 160, 0, 20], fx: 2, preset: 2, main: 1 });
        let effects: Vec<String> = ["Solid", "Blink", "Breathe"].iter().map(|s| s.to_string()).collect();
        let (st, a) = light_attrs(&s, true, &effects);
        assert_eq!(st, "on");
        assert_eq!(a["rgbw_color"], json!([255, 160, 0, 20]));
        assert_eq!(a["effect"], "Breathe");
        assert_eq!(a["color_mode"], "rgbw");
        let (_, a) = light_attrs(&s, false, &effects);
        assert_eq!(a["rgb_color"], json!([255, 160, 0]));
        let (st, a) = light_attrs(&Shown { on: false, ..s }, false, &effects);
        assert_eq!(st, "off");
        assert!(a.get("brightness").is_none());
    }
}
