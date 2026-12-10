//! Bond Bridge, Bond Bridge Pro and Smart by Bond devices: the ceiling fans, shades, fireplaces
//! and lights a Bond controls by RF (and IR), over its local HTTP API (v2).
//!
//! `GET /v2/sys/version` names the bridge without a token; everything else takes a
//! `BOND-Token` header. `GET /v2/token` hands the token out for a few minutes after the bridge is
//! powered on, so an empty token setting is filled from there when it can be (and kept). Then
//! `GET /v2/bridge` (its name), `GET /v2/devices` (the ids, beside `_` hashes), and for each
//! device `GET /v2/devices/{id}` (`name`, `type`: `CF` ceiling fan, `MS` shade, `FP` fireplace,
//! `LT` light, `GX` generic, `BD` bidet, and the `actions` it takes), `…/properties`
//! (`max_speed`) and `…/state`. `PUT …/actions/{Action}` with `{"argument": …}` sends a command;
//! `PATCH …/state` corrects what the bridge believes without sending anything, for when someone
//! used the remote that came with the fan. Bridges are found by mDNS (`_bond._tcp`) or typed in.

use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::BTreeMap;

const MDNS: &str = "_bond._tcp.local.";
const TIMEOUT: Duration = Duration::from_secs(5);
/// Polls in a row a bridge can miss before its devices show as unavailable.
const MISSES: u32 = 3;
/// Typed or found bridges that didn't answer are tried again this often.
const RETRY: Duration = Duration::from_secs(60);
/// The state fields `bond.set_belief` may change.
const BELIEFS: [&str; 7] = ["power", "speed", "direction", "light", "brightness", "open", "flame"];

const FAN_SET_SPEED: u32 = 1;
const FAN_DIRECTION: u32 = 4;
const FAN_TURN_OFF: u32 = 16;
const FAN_TURN_ON: u32 = 32;
const COVER_OPEN: u32 = 1;
const COVER_CLOSE: u32 = 2;
const COVER_SET_POSITION: u32 = 4;
const COVER_STOP: u32 = 8;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default)]
    token: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    10
}

/// `http://host[:port]` from what was typed: `192.168.1.40`, `bond.lan:8080` or a URL.
pub fn base_url(h: &str) -> Option<String> {
    let h = h.trim().trim_end_matches('/');
    let rest = h.strip_prefix("http://").unwrap_or(h);
    if rest.is_empty() || rest.contains(char::is_whitespace) || rest.contains('/') || h.starts_with("https://") {
        return None;
    }
    Some(format!("http://{rest}"))
}

/// What part of a device an entity is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Fan,
    /// A fan's or fireplace's light.
    Light,
    /// A Bond light device: power and brightness are its own.
    Lamp,
    Shade,
    Power,
    Flame,
}

impl Part {
    fn domain(self) -> &'static str {
        match self {
            Part::Fan => "fan",
            Part::Light | Part::Lamp => "light",
            Part::Shade => "cover",
            Part::Power => "switch",
            Part::Flame => "number",
        }
    }
    fn suffix(self) -> &'static str {
        match self {
            Part::Fan => "fan",
            Part::Light => "light",
            Part::Lamp => "lamp",
            Part::Shade => "shade",
            Part::Power => "power",
            Part::Flame => "flame",
        }
    }
}

/// The parts a device has, from its type and the actions it takes.
pub fn parts(kind: &str, actions: &[String]) -> Vec<Part> {
    let has = |a: &str| actions.iter().any(|x| x == a);
    let mut out = vec![];
    match kind {
        "CF" if has("TurnOn") || has("SetSpeed") => out.push(Part::Fan),
        "MS" if has("Open") || has("Close") => out.push(Part::Shade),
        "LT" if has("TurnOn") => out.push(Part::Lamp),
        "FP" | "GX" | "BD" if has("TurnOn") => out.push(Part::Power),
        _ => {}
    }
    if kind != "LT" && has("TurnLightOn") {
        out.push(Part::Light);
    }
    if kind == "FP" && has("SetFlame") {
        out.push(Part::Flame);
    }
    out
}

/// Features of a part.
pub fn features(part: Part, actions: &[String]) -> u32 {
    let has = |a: &str| actions.iter().any(|x| x == a);
    match part {
        Part::Fan => {
            let mut f = FAN_TURN_ON | FAN_TURN_OFF;
            if has("SetSpeed") {
                f |= FAN_SET_SPEED;
            }
            if has("SetDirection") || has("ToggleDirection") {
                f |= FAN_DIRECTION;
            }
            f
        }
        Part::Shade => {
            let mut f = COVER_OPEN | COVER_CLOSE;
            if has("Hold") {
                f |= COVER_STOP;
            }
            if has("SetPosition") {
                f |= COVER_SET_POSITION;
            }
            f
        }
        _ => 0,
    }
}

fn on(v: &Value) -> bool {
    v.as_i64().is_some_and(|n| n != 0) || v.as_bool() == Some(true)
}

/// A part's state and attributes from the device's `state`.
pub fn shown(part: Part, actions: &[String], max_speed: u32, st: &Value) -> (String, Value) {
    let has = |a: &str| actions.iter().any(|x| x == a);
    match part {
        Part::Fan => {
            let power = on(&st["power"]);
            let mut a = json!({});
            if has("SetSpeed") {
                let max = max_speed.max(1);
                let speed = st["speed"].as_u64().unwrap_or(0).min(max as u64) as f64;
                a["percentage"] = json!(if power { (speed / max as f64 * 100.0).round() as u32 } else { 0 });
                a["percentage_step"] = json!((100.0 / max as f64 * 100.0).round() / 100.0);
                a["speed_count"] = json!(max);
            }
            if let Some(d) = st["direction"].as_i64() {
                a["direction"] = json!(if d < 0 { "reverse" } else { "forward" });
            }
            ((if power { "on" } else { "off" }).into(), a)
        }
        Part::Light | Part::Lamp => {
            let key = if part == Part::Lamp { "power" } else { "light" };
            let dim = has("SetBrightness");
            let mut a = json!({ "supported_color_modes": [if dim { "brightness" } else { "onoff" }] });
            if !on(&st[key]) {
                return ("off".into(), a);
            }
            a["color_mode"] = a["supported_color_modes"][0].clone();
            if dim {
                let pct = st["brightness"].as_f64().unwrap_or(100.0).clamp(1.0, 100.0);
                a["brightness"] = json!((pct / 100.0 * 255.0).round() as u32);
            }
            ("on".into(), a)
        }
        Part::Shade => {
            let mut a = json!({ "device_class": "shade" });
            // Bond counts 0 as fully open.
            if let Some(p) = st["position"].as_f64() {
                a["current_position"] = json!((100.0 - p.clamp(0.0, 100.0)).round() as u32);
            }
            ((if on(&st["open"]) { "open" } else { "closed" }).into(), a)
        }
        Part::Power => ((if on(&st["power"]) { "on" } else { "off" }).into(), json!({})),
        Part::Flame => {
            let flame = st["flame"].as_f64().unwrap_or(0.0).clamp(0.0, 100.0);
            (format!("{flame:.0}"), json!({ "min": 1, "max": 100, "step": 1, "unit_of_measurement": "%" }))
        }
    }
}

/// The action and argument a service call on a part turns into.
pub fn action(part: Part, call: &ServiceCall, max_speed: u32, actions: &[String]) -> Result<(String, Option<Value>)> {
    let has = |a: &str| actions.iter().any(|x| x == a);
    let max = max_speed.max(1) as f64;
    let speed = |pct: f64| ((pct.clamp(0.0, 100.0) / 100.0 * max).ceil().max(1.0)) as u32;
    let a = |name: &str| -> Result<(String, Option<Value>)> {
        if has(name) { Ok((name.to_string(), None)) } else { bail!("this device doesn't take {name}") }
    };
    let arg = |name: &str, v: Value| -> Result<(String, Option<Value>)> {
        if has(name) { Ok((name.to_string(), Some(v))) } else { bail!("this device doesn't take {name}") }
    };
    match (part, call.domain.as_str(), call.service.as_str()) {
        (Part::Fan, "fan", "turn_on") => match call.f64("percentage") {
            Some(p) if p <= 0.0 => a("TurnOff"),
            Some(p) => arg("SetSpeed", json!(speed(p))),
            None => a("TurnOn"),
        },
        (Part::Fan, "fan", "set_percentage") => {
            let p = call.f64("percentage").ok_or_else(|| Error::invalid("percentage is needed"))?;
            if p <= 0.0 { a("TurnOff") } else { arg("SetSpeed", json!(speed(p))) }
        }
        (Part::Fan, "fan", "set_direction") => {
            let d = match call.str("direction") {
                Some("forward") => 1,
                Some("reverse") => -1,
                _ => bail!("direction is forward or reverse"),
            };
            arg("SetDirection", json!(d))
        }
        (Part::Fan | Part::Power | Part::Lamp, _, "turn_off") => a("TurnOff"),
        (Part::Light, "light", "turn_off") => a("TurnLightOff"),
        (Part::Light | Part::Lamp, "light", "turn_on") => {
            let pct = match (call.f64("brightness"), call.f64("brightness_pct")) {
                (Some(b), _) => Some(b / 255.0 * 100.0),
                (None, Some(p)) => Some(p),
                _ => None,
            };
            match pct {
                Some(p) if p <= 0.0 => a(if part == Part::Lamp { "TurnOff" } else { "TurnLightOff" }),
                Some(p) => arg("SetBrightness", json!(p.round().clamp(1.0, 100.0) as u32)),
                None => a(if part == Part::Lamp { "TurnOn" } else { "TurnLightOn" }),
            }
        }
        (Part::Power, "switch", "turn_on") => a("TurnOn"),
        (Part::Shade, "cover", "open_cover") => a("Open"),
        (Part::Shade, "cover", "close_cover") => a("Close"),
        (Part::Shade, "cover", "stop_cover") => a("Hold"),
        (Part::Shade, "cover", "set_cover_position") => {
            let p = call.f64("position").ok_or_else(|| Error::invalid("position is needed"))?;
            arg("SetPosition", json!((100.0 - p.clamp(0.0, 100.0)).round() as u32))
        }
        (Part::Flame, "number", "set_value") => {
            let v = call.f64("value").ok_or_else(|| Error::invalid("value is needed"))?;
            arg("SetFlame", json!(v.round().clamp(1.0, 100.0) as u32))
        }
        _ => Err(call.unsupported()),
    }
}

struct Device {
    id: String,
    name: String,
    actions: Vec<String>,
    max_speed: u32,
    state: Value,
    entities: Vec<(Part, Entity)>,
}

impl Device {
    fn show(&mut self) -> Result<()> {
        for (part, e) in &mut self.entities {
            let (state, attrs) = shown(*part, &self.actions, self.max_speed, &self.state);
            e.set(&state, attrs)?;
        }
        Ok(())
    }
}

struct Bridge {
    base: String,
    bond_id: String,
    name: String,
    token: String,
    devices: BTreeMap<String, Device>,
    misses: u32,
}

fn send(r: Request, bond: &str) -> Result<Response> {
    let resp = r.timeout(TIMEOUT).send_lan(Trust::PublicRoots)?;
    match resp.status {
        401 => Err(Error::invalid(format!(
            "the Bond bridge {bond} wants its local token: in the Bond Home app, open the bridge's settings and copy \
             Local Token (under Advanced), or power the bridge off and on and restart this plugin within 10 minutes"
        ))),
        _ => resp.error_for_status(),
    }
}

impl Bridge {
    fn request(&self, method: &str, path: &str) -> Request {
        Request::new(method, format!("{}/v2/{path}", self.base)).header("BOND-Token", self.token.clone())
    }

    fn get(&self, path: &str) -> Result<Value> {
        send(self.request("GET", path), &self.bond_id)?.json()
    }

    fn read_state(&mut self, id: &str) -> Result<()> {
        let st = self.get(&format!("devices/{id}/state"))?;
        let d = self.devices.get_mut(id).expect("device");
        d.state = st;
        d.show()
    }

    fn act(&mut self, id: &str, action: &str, argument: Option<Value>) -> Result<()> {
        let body = match argument {
            Some(v) => json!({ "argument": v }),
            None => json!({}),
        };
        let r = self.request("PUT", &format!("devices/{id}/actions/{action}")).json(&body)?;
        send(r, &self.bond_id)?;
        self.read_state(id)
    }

    fn believe(&mut self, id: &str, fields: Value) -> Result<()> {
        let r = self.request("PATCH", &format!("devices/{id}/state")).json(&fields)?;
        send(r, &self.bond_id)?;
        self.read_state(id)
    }

    fn unavailable(&mut self) -> Result<()> {
        for d in self.devices.values_mut() {
            for (_, e) in &mut d.entities {
                e.unavailable()?;
            }
        }
        Ok(())
    }
}

struct BondPlugin {
    cfg: Cfg,
    /// By Bond id.
    bridges: BTreeMap<String, Bridge>,
    /// Addresses that didn't answer, tried again every minute.
    waiting: Vec<String>,
}

fn device_ids(list: &Value) -> Vec<String> {
    list.as_object().map(|o| o.keys().filter(|k| !k.starts_with('_')).cloned().collect()).unwrap_or_default()
}

impl BondPlugin {
    /// The token to use for a bridge: the setting, the one kept from before, or the one an
    /// unlocked bridge hands out.
    fn token_for(&self, base: &str, bond: &str) -> String {
        if !self.cfg.token.trim().is_empty() {
            return self.cfg.token.trim().to_string();
        }
        let key = format!("token:{bond}");
        if let Ok(Some(t)) = storage::get_string(&key) {
            return t;
        }
        let r = Request::get(format!("{base}/v2/token")).timeout(TIMEOUT).send_lan(Trust::PublicRoots);
        if let Some(t) =
            r.ok().filter(|r| r.ok()).and_then(|r| r.json::<Value>().ok()).and_then(|v| {
                (v["locked"].as_i64() == Some(0)).then(|| v["token"].as_str().map(str::to_string)).flatten()
            })
            && !t.is_empty()
        {
            info!("the Bond bridge {bond} gave its token while unlocked; it's kept for next time");
            let _ = storage::set_string(&key, &t);
            return t;
        }
        String::new()
    }

    /// Asks the bridge at `base` what it is and adds it with its devices.
    fn add(&mut self, base: &str) -> Result<()> {
        let v: Value = send(Request::get(format!("{base}/v2/sys/version")), base)?.json()?;
        let bond_id = v["bondid"].as_str().unwrap_or("").trim().to_string();
        if bond_id.is_empty() {
            bail!("{base} doesn't look like a Bond bridge");
        }
        if let Some(b) = self.bridges.get_mut(&bond_id) {
            if b.base != base {
                info!("{} moved to {base}", b.name);
                b.base = base.to_string();
            }
            return Ok(());
        }
        let token = self.token_for(base, &bond_id);
        let mut b = Bridge {
            base: base.to_string(),
            bond_id: bond_id.clone(),
            name: String::new(),
            token,
            devices: BTreeMap::new(),
            misses: 0,
        };
        let bridge = b.get("bridge").unwrap_or(Value::Null);
        b.name = bridge["name"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Bond {bond_id}"));
        let model = v["model"].as_str().unwrap_or("Bond");
        let ids = device_ids(&b.get("devices")?);
        for id in ids {
            let d = b.get(&format!("devices/{id}"))?;
            let kind = d["type"].as_str().unwrap_or("").to_string();
            let actions: Vec<String> = d["actions"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let ps = parts(&kind, &actions);
            if ps.is_empty() {
                debug!("{id}: nothing to show for a {kind} device");
                continue;
            }
            let props = b.get(&format!("devices/{id}/properties")).unwrap_or(Value::Null);
            let max_speed = props["max_speed"].as_u64().unwrap_or(3).clamp(1, 32) as u32;
            let state = b.get(&format!("devices/{id}/state")).unwrap_or(Value::Null);
            let name = d["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&id).to_string();
            let mut dev =
                DeviceInfo::new(format!("bond:{}:{}", bond_id.to_ascii_lowercase(), id.to_ascii_lowercase()), &name)
                    .manufacturer("Bond")
                    .model(kind_name(&kind));
            if let Some(loc) = d["location"].as_str().filter(|l| !l.trim().is_empty()) {
                dev = dev.area(loc.trim());
            }
            let mut entities = vec![];
            for p in ps {
                let label = match (p, kind.as_str()) {
                    (Part::Light, _) => format!("{name} Light"),
                    (Part::Flame, _) => format!("{name} Flame"),
                    _ => name.clone(),
                };
                let mut desc = EntityDescription::new(
                    p.domain(),
                    format!("bond-{}-{}-{}", bond_id.to_ascii_lowercase(), id.to_ascii_lowercase(), p.suffix()),
                )
                .name(&label)
                .device(&dev)
                .features(features(p, &actions));
                desc = match p {
                    Part::Shade => desc.device_class("shade"),
                    Part::Flame => desc.icon("mdi:fire"),
                    Part::Power if kind == "FP" => desc.icon("mdi:fireplace"),
                    _ => desc,
                };
                let (st, attrs) = shown(p, &actions, max_speed, &state);
                entities.push((p, Entity::register(desc, &st, attrs)?));
            }
            b.devices.insert(id.clone(), Device { id, name, actions, max_speed, state, entities });
        }
        info!("Bond {model} \"{}\" at {base}: {} devices", b.name, b.devices.len());
        self.bridges.insert(bond_id, b);
        Ok(())
    }

    fn scan(&mut self, discover: bool) -> Result<()> {
        let mut bases: Vec<String> = self.cfg.hosts.iter().filter_map(|h| base_url(h)).collect();
        bases.append(&mut self.waiting);
        if discover && self.cfg.discover {
            match browse_mdns(MDNS, Duration::from_secs(3)) {
                Ok(found) => {
                    for s in found {
                        if let Some(ip) = s.addresses.first() {
                            let port = if s.port == 0 { 80 } else { s.port };
                            let host = if ip.contains(':') { format!("[{ip}]") } else { ip.clone() };
                            bases.push(if port == 80 {
                                format!("http://{host}")
                            } else {
                                format!("http://{host}:{port}")
                            });
                        }
                    }
                }
                Err(e) => warn!("looking for Bond bridges: {e}"),
            }
        }
        bases.sort();
        bases.dedup();
        let mut token_error = None;
        for base in bases {
            if self.bridges.values().any(|b| b.base == base) {
                continue;
            }
            if let Err(e) = self.add(&base) {
                warn!("{base}: {e}");
                if e.to_string().contains("token") {
                    token_error = Some(e);
                }
                self.waiting.push(base);
            }
        }
        match token_error {
            Some(e) if self.bridges.is_empty() => Err(e),
            _ => Ok(()),
        }
    }

    fn poll(&mut self) -> Result<()> {
        for b in self.bridges.values_mut() {
            let ids: Vec<String> = b.devices.keys().cloned().collect();
            let mut failed = false;
            for id in ids {
                if b.read_state(&id).is_err() {
                    failed = true;
                    break;
                }
            }
            if failed {
                b.misses += 1;
                if b.misses == MISSES {
                    warn!("{} at {} isn't answering", b.name, b.base);
                    b.unavailable()?;
                }
            } else {
                if b.misses >= MISSES {
                    info!("{} answers again", b.name);
                }
                b.misses = 0;
            }
        }
        Ok(())
    }

    /// The bridge and device an entity is part of.
    fn find(&mut self, eid: &str) -> Option<(&mut Bridge, String, Part)> {
        self.bridges.values_mut().find_map(|b| {
            let (id, part) = b
                .devices
                .values()
                .find_map(|d| d.entities.iter().find(|(_, e)| e.id == eid).map(|(p, _)| (d.id.clone(), *p)))?;
            Some((b, id, part))
        })
    }
}

fn kind_name(kind: &str) -> &'static str {
    match kind {
        "CF" => "Ceiling fan",
        "MS" => "Motorized shade",
        "FP" => "Fireplace",
        "LT" => "Light",
        "BD" => "Bidet",
        _ => "Generic device",
    }
}

impl Plugin for BondPlugin {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no bridge addresses are set: turn discovery on or add an address");
        }
        for h in &cfg.hosts {
            if !h.trim().is_empty() && base_url(h).is_none() {
                return Err(Error::invalid(format!("{h:?} isn't a bridge address (like 192.168.1.40)")));
            }
        }
        ServiceDef::new("bond", "send_action")
            .description("Send any action a Bond device takes, like StartDimmer or Preset, with an optional argument.")
            .register()?;
        ServiceDef::new("bond", "set_belief")
            .description(
                "Correct what the Bond believes a device is doing (power, speed, direction, light, brightness, open, \
                 flame) without sending it anything, for after someone used its own remote.",
            )
            .register()?;
        ServiceDef::new("bond", "discover").description("Look for new Bond bridges on the network.").register()?;
        let mut me = BondPlugin { cfg, bridges: BTreeMap::new(), waiting: vec![] };
        me.scan(true)?;
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(3)))?;
        timers::every("retry", RETRY)?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "discover" => {
                let _ = self.scan(true);
                Ok(())
            }
            "retry" if !self.waiting.is_empty() => {
                let _ = self.scan(false);
                Ok(())
            }
            "poll" => self.poll(),
            _ => Ok(()),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("bond", "discover") {
            let before = self.bridges.len();
            self.scan(true)?;
            return Ok(Some(json!({ "found": self.bridges.len() - before, "bridges": self.bridges.len() })));
        }
        if call.entity_ids.is_empty() {
            bail!("pick a Bond device");
        }
        for eid in &call.entity_ids {
            let Some((b, id, part)) = self.find(eid) else { continue };
            let d = &b.devices[&id];
            let (name, actions, max_speed) = (d.name.clone(), d.actions.clone(), d.max_speed);
            if call.is("bond", "send_action") {
                let a = call.str("action").map(str::trim).unwrap_or("");
                if !actions.iter().any(|x| x == a) {
                    bail!("{name} doesn't take {a:?}; it takes {}", actions.join(", "));
                }
                b.act(&id, a, call.data.get("argument").cloned().filter(|v| !v.is_null()))?;
            } else if call.is("bond", "set_belief") {
                let given = call.data.get("state").and_then(Value::as_object).cloned().unwrap_or_default();
                let fields: runewatt_plugin_sdk::serde_json::Map<String, Value> =
                    given.into_iter().filter(|(k, _)| BELIEFS.contains(&k.as_str())).collect();
                if fields.is_empty() {
                    bail!("state needs one of {}", BELIEFS.join(", "));
                }
                b.believe(&id, Value::Object(fields))?;
            } else if call.service == "toggle" {
                let on = d.entities.iter().find(|(p, _)| *p == part).and_then(|(_, e)| e.state()) == Some("on");
                let mut c = call.clone();
                c.service = if on { "turn_off".into() } else { "turn_on".into() };
                let (a, arg) = action(part, &c, max_speed, &actions)?;
                b.act(&id, &a, arg)?;
            } else {
                let (a, arg) = action(part, &call, max_speed, &actions)?;
                b.act(&id, &a, arg)?;
            }
            debug!("{name} {}.{}", call.domain, call.service);
        }
        Ok(None)
    }
}

export_plugin!(BondPlugin);

#[cfg(test)]
mod tests {
    use super::*;

    fn acts(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.40").as_deref(), Some("http://192.168.1.40"));
        assert_eq!(base_url(" http://bond.lan:8080/ ").as_deref(), Some("http://bond.lan:8080"));
        assert_eq!(base_url("https://bond.lan"), None);
        assert_eq!(base_url(""), None);
    }

    #[test]
    fn a_ceiling_fan_with_a_light() {
        let a =
            acts(&["TurnOn", "TurnOff", "SetSpeed", "SetDirection", "TurnLightOn", "TurnLightOff", "SetBrightness"]);
        assert_eq!(parts("CF", &a), [Part::Fan, Part::Light]);
        assert_eq!(features(Part::Fan, &a), 1 | 4 | 16 | 32);
        let st = json!({ "power": 1, "speed": 2, "direction": -1, "light": 1, "brightness": 50 });
        let (s, at) = shown(Part::Fan, &a, 6, &st);
        assert_eq!(s, "on");
        assert_eq!(at["percentage"], 33);
        assert_eq!(at["percentage_step"], 16.67);
        assert_eq!(at["direction"], "reverse");
        let (s, at) = shown(Part::Light, &a, 6, &st);
        assert_eq!(s, "on");
        assert_eq!(at["brightness"], 128);
        let (s, at) = shown(Part::Fan, &a, 6, &json!({ "power": 0, "speed": 2 }));
        assert_eq!((s.as_str(), at["percentage"].clone()), ("off", json!(0)));
    }

    #[test]
    fn shades_count_from_closed() {
        let a = acts(&["Open", "Close", "Hold", "SetPosition"]);
        assert_eq!(parts("MS", &a), [Part::Shade]);
        assert_eq!(features(Part::Shade, &a), 15);
        let (s, at) = shown(Part::Shade, &a, 1, &json!({ "open": 1, "position": 30 }));
        assert_eq!(s, "open");
        assert_eq!(at["current_position"], 70);
        assert_eq!(parts("FP", &acts(&["TurnOn", "TurnOff", "SetFlame"])), [Part::Power, Part::Flame]);
        assert!(parts("CF", &acts(&["Pair"])).is_empty());
    }
}
