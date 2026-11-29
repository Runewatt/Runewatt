//! Nanoleaf light panels (Light Panels, Canvas, Shapes, Elements, Lines) over their local
//! Open API on port 16021.
//!
//! A panel answers nothing useful without a token, and gives one only in the 30 seconds
//! after its power button is held until the lights flash: `POST /api/v1/new` then answers
//! `{"auth_token": ...}` instead of 403. Panels found without a token are asked every few
//! seconds, so holding the button is all the pairing there is. Tokens are kept in the
//! plugin's storage by serial number, with the address last seen.
//!
//! `GET /api/v1/<token>/` has the name, serial, model and firmware, the state (on,
//! brightness, hue, saturation, color temperature and which of them is showing) and the
//! effects. Changes are `PUT /api/v1/<token>/state` and `PUT /api/v1/<token>/effects`.

use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MDNS: &str = "_nanoleafapi._tcp.local.";
const PORT: u16 = 16021;
const TIMEOUT: Duration = Duration::from_secs(5);
/// Light features: effect, transition.
const FEATURES: u32 = 4 | 32;
/// Polls in a row a panel can miss before it shows as unavailable.
const MISSES: u32 = 3;
const STORE: &str = "panels";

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

/// A paired panel as kept in storage.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Saved {
    token: String,
    host: String,
}

/// `host` with the Open API port when it has none.
pub fn with_port(host: &str) -> String {
    let h = host.trim();
    if h.starts_with('[') || h.matches(':').count() > 1 {
        // IPv6: a port only after a bracketed address.
        if h.contains("]:") { h.to_string() } else { format!("[{}]:{PORT}", h.trim_matches(['[', ']'])) }
    } else if h.contains(':') {
        h.to_string()
    } else {
        format!("{h}:{PORT}")
    }
}

/// The light's state and attributes from a panel's `state` object and its effects.
pub fn light_attrs(state: &Value, effect: Option<&str>, effects: &[String]) -> (&'static str, Value) {
    let ct = &state["ct"];
    let mut a = json!({
        "supported_color_modes": ["color_temp", "hs"],
        "min_color_temp_kelvin": ct["min"].as_u64().unwrap_or(1200),
        "max_color_temp_kelvin": ct["max"].as_u64().unwrap_or(6500),
        "effect_list": effects,
    });
    if !state["on"]["value"].as_bool().unwrap_or(false) {
        return ("off", a);
    }
    let bri = state["brightness"]["value"].as_f64().unwrap_or(0.0);
    a["brightness"] = json!((bri / 100.0 * 255.0).round().clamp(1.0, 255.0) as u8);
    match state["colorMode"].as_str().unwrap_or("hs") {
        "ct" => {
            a["color_mode"] = json!("color_temp");
            a["color_temp_kelvin"] = json!(ct["value"].as_u64().unwrap_or(4000));
        }
        mode => {
            a["color_mode"] = json!("hs");
            a["hs_color"] =
                json!([state["hue"]["value"].as_f64().unwrap_or(0.0), state["sat"]["value"].as_f64().unwrap_or(0.0)]);
            // A color set from outside an effect shows as "*Solid*" (or "*Static*", "*Dynamic*").
            if mode == "effect"
                && let Some(e) = effect.filter(|e| !e.starts_with('*'))
            {
                a["effect"] = json!(e);
            }
        }
    }
    ("on", a)
}

/// sRGB 0-255 -> (hue 0-360, saturation 0-100, value 0-1).
pub fn rgb_to_hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max == 0.0 { 0.0 } else { d / max * 100.0 }, max)
}

/// The `PUT /state` body for a `light.turn_on` call, and the effect to select first, if any.
pub fn turn_on_body(call: &ServiceCall, effects: &[String], ct: (f64, f64)) -> Result<(Value, Option<String>)> {
    let mut body = json!({ "on": { "value": true } });
    let mut level = match (call.f64("brightness"), call.f64("brightness_pct")) {
        (Some(v), _) => Some(v / 255.0 * 100.0),
        (None, Some(p)) => Some(p),
        _ => None,
    };
    let duration = call.f64("transition").map(|t| t.round().clamp(0.0, 600.0) as u64);
    let hs = match (call.data.get("hs_color"), call.data.get("rgb_color")) {
        (Some(Value::Array(a)), _) if a.len() == 2 => {
            Some((a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)))
        }
        (_, Some(Value::Array(a))) if a.len() == 3 => {
            let c: Vec<f64> = a.iter().map(|v| v.as_f64().unwrap_or(0.0).clamp(0.0, 255.0)).collect();
            let (h, s, v) = rgb_to_hsv(c[0], c[1], c[2]);
            level = level.or(Some(v * 100.0));
            Some((h, s))
        }
        (Some(_), _) => return Err(Error::invalid("hs_color needs 2 numbers")),
        (_, Some(_)) => return Err(Error::invalid("rgb_color needs 3 numbers")),
        _ => None,
    };
    if let Some((h, s)) = hs {
        body["hue"] = json!({ "value": h.rem_euclid(360.0).round() as u64 });
        body["sat"] = json!({ "value": s.clamp(0.0, 100.0).round() as u64 });
    }
    if let Some(k) = call.f64("color_temp_kelvin") {
        body["ct"] = json!({ "value": k.clamp(ct.0, ct.1).round() as u64 });
    }
    if let Some(l) = level {
        if l <= 0.0 {
            body["on"] = json!({ "value": false });
        } else {
            let mut b = json!({ "value": l.round().clamp(1.0, 100.0) as u64 });
            if let Some(d) = duration {
                b["duration"] = json!(d);
            }
            body["brightness"] = b;
        }
    }
    let effect = match call.str("effect") {
        Some(name) => Some(
            effects
                .iter()
                .find(|e| e.eq_ignore_ascii_case(name))
                .cloned()
                .ok_or_else(|| Error::invalid(format!("this panel has no effect \"{name}\"")))?,
        ),
        None => None,
    };
    Ok((body, effect))
}

fn url(host: &str, token: &str, path: &str) -> String {
    format!("http://{host}/api/v1/{token}/{path}")
}

/// A panel's info; `Ok(None)` when it refuses the token.
fn info(host: &str, token: &str) -> Result<Option<Value>> {
    let r = Request::get(url(host, token, "")).timeout(TIMEOUT).send_lan(Trust::PublicRoots)?;
    if r.status == 401 || r.status == 403 {
        return Ok(None);
    }
    Ok(Some(r.error_for_status()?.json()?))
}

/// Asks a panel for a token; `Ok(None)` when it isn't in pairing mode.
fn new_token(host: &str) -> Result<Option<String>> {
    let r = Request::post(format!("http://{host}/api/v1/new")).timeout(TIMEOUT).send_lan(Trust::PublicRoots)?;
    if r.status == 403 || r.status == 401 {
        return Ok(None);
    }
    let v: Value = r.error_for_status()?.json()?;
    Ok(v["auth_token"].as_str().filter(|t| !t.is_empty()).map(String::from))
}

fn model_name(code: &str) -> String {
    let name = match code {
        "NL22" => "Light Panels",
        "NL29" => "Canvas",
        "NL42" => "Shapes",
        "NL52" => "Elements",
        "NL59" => "Lines",
        _ => return code.to_string(),
    };
    format!("{name} ({code})")
}

struct Panel {
    host: String,
    token: String,
    name: String,
    state: Value,
    effect: Option<String>,
    effects: Vec<String>,
    entity: Entity,
    misses: u32,
    /// False once the panel refuses its token, until it gives a new one.
    paired: bool,
}

impl Panel {
    fn read(&mut self, all: &Value) {
        self.state = all["state"].clone();
        self.effect = all["effects"]["select"].as_str().map(String::from);
        if let Some(list) = all["effects"]["effectsList"].as_array() {
            self.effects = list.iter().filter_map(|e| e.as_str().map(String::from)).collect();
        }
    }

    fn show(&mut self) -> Result<()> {
        let (state, attrs) = light_attrs(&self.state, self.effect.as_deref(), &self.effects);
        self.entity.set(state, attrs).map(|_| ())
    }

    fn put(&self, path: &str, body: &Value) -> Result<()> {
        Request::put(url(&self.host, &self.token, path))
            .timeout(TIMEOUT)
            .json(body)?
            .send_lan(Trust::PublicRoots)?
            .error_for_status()?;
        Ok(())
    }

    fn ct_range(&self) -> (f64, f64) {
        (self.state["ct"]["min"].as_f64().unwrap_or(1200.0), self.state["ct"]["max"].as_f64().unwrap_or(6500.0))
    }
}

struct Nanoleaf {
    cfg: Cfg,
    /// By serial number.
    panels: BTreeMap<String, Panel>,
    saved: BTreeMap<String, Saved>,
    /// Addresses of panels that haven't given a token yet.
    waiting: BTreeSet<String>,
}

impl Nanoleaf {
    fn save(&self) -> Result<()> {
        storage::set_json(STORE, &self.saved)
    }

    /// A panel at `host`: known from storage, or left waiting for its power button.
    fn add(&mut self, host: &str) -> Result<()> {
        if self.panels.values().any(|p| p.host == host && p.paired) || self.waiting.contains(host) {
            return Ok(());
        }
        // The token saved for this address first, then the others (the panel may have moved).
        let mut tries: Vec<(String, Saved)> = self.saved.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        tries.sort_by_key(|(_, s)| s.host != host);
        for (serial, s) in tries {
            if self.panels.contains_key(&serial) {
                continue;
            }
            if let Some(all) = info(host, &s.token)? {
                return self.register(host, &s.token, &all);
            }
        }
        warn!(
            "the Nanoleaf at {host} isn't paired yet: hold its power button for 5 to 7 seconds, until the lights flash, and Runewatt pairs with it"
        );
        self.waiting.insert(host.to_string());
        self.pair(host)
    }

    /// Asks a waiting panel for a token.
    fn pair(&mut self, host: &str) -> Result<()> {
        let token = match new_token(host) {
            Ok(Some(t)) => t,
            Ok(None) => return Ok(()),
            Err(e) => {
                debug!("pairing with {host}: {e}");
                return Ok(());
            }
        };
        let Some(all) = info(host, &token)? else { bail!("the Nanoleaf at {host} refused the token it just gave") };
        self.waiting.remove(host);
        self.register(host, &token, &all)
    }

    fn register(&mut self, host: &str, token: &str, all: &Value) -> Result<()> {
        let serial = all["serialNo"].as_str().filter(|s| !s.is_empty()).unwrap_or(host).to_string();
        let saved = Saved { token: token.to_string(), host: host.to_string() };
        if self.saved.get(&serial) != Some(&saved) {
            self.saved.insert(serial.clone(), saved);
            self.save()?;
        }
        if let Some(p) = self.panels.get_mut(&serial) {
            if p.host != host {
                info!("{} moved to {host}", p.name);
            }
            p.host = host.to_string();
            p.token = token.to_string();
            p.paired = true;
            p.misses = 0;
            p.read(all);
            return p.show();
        }
        let name = all["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or("Nanoleaf").trim().to_string();
        let dev = DeviceInfo::new(format!("nanoleaf:{serial}"), &name)
            .manufacturer("Nanoleaf")
            .model(model_name(all["model"].as_str().unwrap_or("")))
            .sw_version(all["firmwareVersion"].as_str().unwrap_or(""))
            .serial_number(&serial);
        let entity = Entity::register(
            EntityDescription::new("light", format!("nanoleaf-{}", serial.to_ascii_lowercase()))
                .name(&name)
                .device(&dev)
                .features(FEATURES),
            "unknown",
            json!({}),
        )?;
        let mut p = Panel {
            host: host.to_string(),
            token: token.to_string(),
            name: name.clone(),
            state: json!({}),
            effect: None,
            effects: vec![],
            entity,
            misses: 0,
            paired: true,
        };
        p.read(all);
        p.show()?;
        info!("Nanoleaf {name} at {host}: {} effects", p.effects.len());
        self.panels.insert(serial, p);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut hosts: Vec<String> =
            self.cfg.hosts.iter().map(|h| h.trim()).filter(|h| !h.is_empty()).map(with_port).collect();
        if self.cfg.discover {
            match browse_mdns(MDNS, Duration::from_secs(3)) {
                Ok(found) => {
                    for s in found {
                        if let Some(ip) = s.addresses.first() {
                            let port = if s.port == 0 { PORT } else { s.port };
                            hosts.push(if ip.contains(':') {
                                format!("[{ip}]:{port}")
                            } else {
                                format!("{ip}:{port}")
                            });
                        }
                    }
                }
                Err(e) => warn!("looking for Nanoleaf panels: {e}"),
            }
        }
        for h in hosts {
            if let Err(e) = self.add(&h) {
                warn!("{h}: {e}");
            }
        }
        Ok(())
    }

    fn refresh(&mut self, serial: &str) -> Result<()> {
        let p = self.panels.get_mut(serial).expect("panel");
        if !p.paired {
            return Ok(());
        }
        match info(&p.host, &p.token) {
            Ok(Some(all)) => {
                p.misses = 0;
                p.read(&all);
                p.show()
            }
            Ok(None) => {
                // The token was revoked (the panel was reset): pair again.
                warn!(
                    "{} at {} no longer takes its token: hold its power button for 5 to 7 seconds to pair again",
                    p.name, p.host
                );
                p.entity.unavailable()?;
                p.paired = false;
                let host = p.host.clone();
                self.saved.remove(serial);
                self.save()?;
                self.waiting.insert(host);
                Ok(())
            }
            Err(e) => {
                p.misses += 1;
                if p.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", p.name, p.host);
                }
                if p.misses >= MISSES {
                    p.entity.unavailable()?;
                }
                Ok(())
            }
        }
    }

    fn command(&mut self, serial: &str, call: &ServiceCall) -> Result<()> {
        let p = self.panels.get_mut(serial).expect("panel");
        if !p.paired {
            bail!("{} isn't paired: hold its power button for 5 to 7 seconds", p.name);
        }
        match call.service.as_str() {
            "turn_on" => {
                let (body, effect) = turn_on_body(call, &p.effects, p.ct_range())?;
                if let Some(e) = effect {
                    p.put("effects", &json!({ "select": e }))?;
                }
                p.put("state", &body)?;
            }
            "turn_off" => p.put("state", &json!({ "on": { "value": false } }))?,
            "toggle" => {
                let on = p.state["on"]["value"].as_bool().unwrap_or(false);
                p.put("state", &json!({ "on": { "value": !on } }))?;
            }
            _ => return Err(call.unsupported()),
        }
        debug!("{} light.{}", p.name, call.service);
        self.refresh(serial)
    }
}

impl Plugin for Nanoleaf {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no panel addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("nanoleaf", "discover")
            .description("Look for new Nanoleaf panels on the network.")
            .register()?;
        let saved: BTreeMap<String, Saved> = storage::get_json(STORE)?.unwrap_or_default();
        let mut me = Nanoleaf { cfg, panels: BTreeMap::new(), saved, waiting: BTreeSet::new() };
        // Panels paired before, at their last address, even when discovery doesn't see them.
        let known: Vec<String> = me.saved.values().map(|s| s.host.clone()).collect();
        for h in known {
            if let Err(e) = me.add(&h) {
                debug!("{h}: {e}");
            }
        }
        me.scan()?;
        info!("{} Nanoleaf panels, {} waiting to pair", me.panels.len(), me.waiting.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("pair", Duration::from_secs(5))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "discover" => self.scan(),
            "pair" => {
                let waiting: Vec<String> = self.waiting.iter().cloned().collect();
                for h in waiting {
                    if let Err(e) = self.pair(&h) {
                        warn!("{h}: {e}");
                    }
                }
                Ok(())
            }
            _ => {
                let serials: Vec<String> = self.panels.keys().cloned().collect();
                for s in serials {
                    self.refresh(&s)?;
                }
                Ok(())
            }
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("nanoleaf", "discover") {
            let before = self.panels.len();
            self.scan()?;
            return Ok(Some(json!({
                "found": self.panels.len() - before,
                "panels": self.panels.len(),
                "waiting_to_pair": self.waiting.len(),
            })));
        }
        if call.domain != "light" {
            return Err(call.unsupported());
        }
        for eid in &call.entity_ids {
            let Some(serial) = self.panels.iter().find(|(_, p)| p.entity.id == *eid).map(|(s, _)| s.clone()) else {
                continue;
            };
            self.command(&serial, &call)?;
        }
        Ok(None)
    }
}

export_plugin!(Nanoleaf);

#[cfg(test)]
mod tests {
    use super::*;

    fn state(mode: &str) -> Value {
        json!({
            "on": { "value": true },
            "brightness": { "value": 50, "max": 100, "min": 0 },
            "hue": { "value": 120, "max": 360, "min": 0 },
            "sat": { "value": 80, "max": 100, "min": 0 },
            "ct": { "value": 2700, "max": 6500, "min": 1200 },
            "colorMode": mode,
        })
    }

    #[test]
    fn adds_the_port() {
        assert_eq!(with_port("192.168.1.40"), "192.168.1.40:16021");
        assert_eq!(with_port(" 192.168.1.40:1234 "), "192.168.1.40:1234");
        assert_eq!(with_port("fe80::1"), "[fe80::1]:16021");
        assert_eq!(with_port("[fe80::1]:99"), "[fe80::1]:99");
    }

    #[test]
    fn shows_color_temperature_and_effects() {
        let effects: Vec<String> = ["Flames", "Forest"].iter().map(|s| s.to_string()).collect();
        let (st, a) = light_attrs(&state("hs"), Some("*Solid*"), &effects);
        assert_eq!(st, "on");
        assert_eq!(a["brightness"], 128);
        assert_eq!(a["hs_color"], json!([120.0, 80.0]));
        assert!(a.get("effect").is_none());
        let (_, a) = light_attrs(&state("ct"), Some("Flames"), &effects);
        assert_eq!(a["color_mode"], "color_temp");
        assert_eq!(a["color_temp_kelvin"], 2700);
        let (_, a) = light_attrs(&state("effect"), Some("Flames"), &effects);
        assert_eq!(a["effect"], "Flames");
        let mut off = state("hs");
        off["on"]["value"] = json!(false);
        let (st, a) = light_attrs(&off, None, &effects);
        assert_eq!(st, "off");
        assert!(a.get("brightness").is_none());
        assert_eq!(a["min_color_temp_kelvin"], 1200);
    }

    #[test]
    fn converts_colors() {
        let (h, s, v) = rgb_to_hsv(255.0, 0.0, 0.0);
        assert_eq!((h, s, v), (0.0, 100.0, 1.0));
        let (h, _, _) = rgb_to_hsv(0.0, 0.0, 255.0);
        assert_eq!(h, 240.0);
    }
}
