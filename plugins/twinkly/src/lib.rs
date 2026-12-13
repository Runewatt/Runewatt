//! Twinkly lights over their local HTTP API (`http://<light>/xled/v1/...`).
//!
//! Signing in: `POST login` with `{"challenge": <32 random bytes, base64>}` answers an
//! `authentication_token`, good for about four hours, and a `challenge-response`, which `POST
//! verify` sends back with the token in `X-Auth-Token`. Every other call carries that header. A
//! light answers 401 to a token it no longer knows (another app signed in, or it restarted):
//! sign in again and try once more. `GET gestalt` and `GET fw/version` need no token: the
//! product code, MAC address, LED count and LED profile (RGB or RGBW), and the firmware.
//!
//! `led/mode` is `off`, `color`, `movie`, `effect`, `playlist`, `demo` or `rt`;
//! `led/out/brightness` is 0-100 (`"mode": "disabled"` means full); `led/color` is one color
//! for every LED (firmware 2.7 and later). The movies saved on the light (`movies`, picked with
//! `movies/current`) and its built-in effects (`led/effects`, picked with
//! `led/effects/current`) are the light's effects. Every answer has `"code": 1000` when it
//! worked.
//!
//! Lights are found by Twinkly's own discovery, `\x01discover` broadcast to UDP 5555, which
//! each light answers with its IPv4 address (bytes reversed), `OK` and its name; or typed in.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use runewatt_plugin_sdk::util::base64_encode;
use serde::Deserialize;
use std::collections::BTreeMap;

const DISCOVERY_PORT: u16 = 5555;
const DISCOVER: &[u8] = b"\x01discover";
const TIMEOUT: Duration = Duration::from_secs(5);
/// Light features: effects.
const FEATURES: u32 = 4;
/// Polls in a row a light can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// What every answer that worked says.
const OK: i64 = 1000;
/// How long a token lasts when the light doesn't say, and how long before then to sign in again.
const TOKEN_MS: u64 = 4 * 3600 * 1000;
const TOKEN_MARGIN_MS: u64 = 5 * 60 * 1000;
/// The most built-in effects listed.
const MAX_EFFECTS: u64 = 64;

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

/// `host` or `host:port` from what was typed (`http://192.168.1.40/` is `192.168.1.40`).
pub fn host_of(h: &str) -> Option<String> {
    let h = h.trim().trim_start_matches("http://").trim_end_matches('/');
    (!h.is_empty() && !h.contains(char::is_whitespace) && !h.contains('/')).then(|| h.to_string())
}

/// The name in a discovery answer, when it is one: four address bytes, `OK`, the name and a NUL.
pub fn discovery_answer(d: &[u8]) -> Option<String> {
    if d.len() < 6 || &d[4..6] != b"OK" {
        return None;
    }
    let name = &d[6..];
    let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
    Some(String::from_utf8_lossy(&name[..end]).trim().to_string())
}

/// The MAC address in `gestalt`, as 12 lowercase hex digits.
pub fn mac_key(gestalt: &Value) -> Option<String> {
    let mac: String = gestalt["mac"].as_str()?.chars().filter(char::is_ascii_hexdigit).collect();
    (mac.len() == 12).then(|| mac.to_ascii_lowercase())
}

/// What one of the light's effects is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fx {
    /// A movie saved on the light, by its id.
    Movie(u64),
    /// A built-in effect, by its number.
    Effect(u64),
}

/// The light's effects, by the names shown: its movies, then its built-in effects.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effects(pub Vec<(String, Fx)>);

impl Effects {
    /// From the `movies` and `led/effects` answers; older firmware has neither.
    pub fn parse(movies: Option<&Value>, effects: Option<&Value>) -> Self {
        let mut out = Effects::default();
        for m in movies.and_then(|m| m["movies"].as_array()).into_iter().flatten() {
            let Some(id) = m["id"].as_u64() else { continue };
            let name = m["name"].as_str().map(str::trim).filter(|n| !n.is_empty());
            out.push(name.map_or_else(|| format!("Movie {}", id + 1), str::to_string), Fx::Movie(id));
        }
        let n = effects.and_then(|e| e["effects_number"].as_u64()).unwrap_or(0).min(MAX_EFFECTS);
        for i in 0..n {
            out.push(format!("Effect {}", i + 1), Fx::Effect(i));
        }
        out
    }

    /// Adds `fx` as `name`, or `name (2)` and so on when a movie already has that name.
    fn push(&mut self, name: String, fx: Fx) {
        let taken = |n: &str| self.0.iter().any(|(m, _)| m.eq_ignore_ascii_case(n));
        let mut shown = name.clone();
        let mut i = 2;
        while taken(&shown) {
            shown = format!("{name} ({i})");
            i += 1;
        }
        self.0.push((shown, fx));
    }

    pub fn names(&self) -> Vec<&str> {
        self.0.iter().map(|(n, _)| n.as_str()).collect()
    }

    pub fn find(&self, name: &str) -> Option<Fx> {
        self.0.iter().find(|(n, _)| n.eq_ignore_ascii_case(name.trim())).map(|(_, f)| *f)
    }

    pub fn name_of(&self, fx: Fx) -> Option<&str> {
        self.0.iter().find(|(_, f)| *f == fx).map(|(n, _)| n.as_str())
    }

    fn has_movies(&self) -> bool {
        self.0.iter().any(|(_, f)| matches!(f, Fx::Movie(_)))
    }
}

/// One light's state, from `led/mode`, `led/out/brightness`, `led/color` and the current movie
/// or effect.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    pub mode: String,
    /// 0-100.
    pub brightness: f64,
    /// Red, green, blue (and white on an RGBW light), in color mode.
    pub color: Option<Vec<u8>>,
    pub effect: Option<Fx>,
}

/// Brightness 0-100 from a `led/out/brightness` answer: disabled means full.
pub fn brightness(v: &Value) -> f64 {
    if v["mode"] == "enabled" { v["value"].as_f64().unwrap_or(100.0).clamp(0.0, 100.0) } else { 100.0 }
}

/// The color in a `led/color` answer.
pub fn color(v: &Value, rgbw: bool) -> Option<Vec<u8>> {
    let c = |k: &str| v[k].as_u64().map(|x| x.min(255) as u8);
    let mut out = vec![c("red")?, c("green")?, c("blue")?];
    if rgbw {
        out.push(c("white").unwrap_or(0));
    }
    Some(out)
}

/// The light's state and attributes. `color_mode` is `rgb` or `rgbw` for a light that takes
/// one color, else none.
pub fn light_attrs(s: &Shown, color_mode: Option<&str>, effects: &Effects) -> (&'static str, Value) {
    let mode = color_mode.unwrap_or("brightness");
    let mut a = json!({ "supported_color_modes": [mode], "effect_list": effects.names() });
    if s.mode == "off" || s.mode.is_empty() {
        return ("off", a);
    }
    a["brightness"] = json!((s.brightness / 100.0 * 255.0).round().clamp(1.0, 255.0) as u8);
    a["color_mode"] = json!(mode);
    if let (Some(c), Some(m)) = (&s.color, color_mode) {
        a[if m == "rgbw" { "rgbw_color" } else { "rgb_color" }] = json!(c);
    }
    if let Some(e) = s.effect.and_then(|f| effects.name_of(f)) {
        a["effect"] = json!(e);
    }
    ("on", a)
}

/// Hue 0-360 and saturation 0-100 to red, green and blue at full value.
fn hs_to_rgb(h: f64, s: f64) -> [u8; 3] {
    let (h, s) = (h.rem_euclid(360.0) / 60.0, (s / 100.0).clamp(0.0, 1.0));
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    let v = |c: f64| ((1.0 - s + s * c) * 255.0).round() as u8;
    [v(r), v(g), v(b)]
}

/// The color a `light.turn_on` call asks for, as the light takes it.
fn call_color(call: &ServiceCall, rgbw: bool) -> Result<Option<Vec<u8>>> {
    let numbers = |key: &str, n: usize| -> Result<Option<Vec<f64>>> {
        let Some(v) = call.data.get(key) else { return Ok(None) };
        let c =
            v.as_array().filter(|c| c.len() == n).ok_or_else(|| Error::invalid(format!("{key} needs {n} numbers")))?;
        Ok(Some(c.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect()))
    };
    let byte = |x: f64| x.round().clamp(0.0, 255.0) as u8;
    let mut c: Vec<u8> = if let Some(c) = numbers("rgbw_color", 4)? {
        c.into_iter().map(byte).collect()
    } else if let Some(c) = numbers("rgb_color", 3)? {
        c.into_iter().map(byte).collect()
    } else if let Some(c) = numbers("hs_color", 2)? {
        hs_to_rgb(c[0], c[1]).to_vec()
    } else {
        return Ok(None);
    };
    c.resize(if rgbw { 4 } else { 3 }, 0);
    Ok(Some(c))
}

/// The `led/color` body for a color.
fn color_body(c: &[u8]) -> Value {
    let mut b = json!({ "red": c[0], "green": c[1], "blue": c[2] });
    if let Some(w) = c.get(3) {
        b["white"] = json!(w);
    }
    b
}

/// The requests (path and body, each a `POST`) that carry out a `light.turn_on` call, in order:
/// what to show, the brightness, then the mode. `last_on` is the mode to go back to when the
/// light is off and the call names neither an effect nor a color.
pub fn turn_on_plan(
    call: &ServiceCall,
    color_mode: Option<&str>,
    effects: &Effects,
    shown: &Shown,
    last_on: &str,
) -> Result<Vec<(&'static str, Value)>> {
    let mut plan = vec![];
    let bri = match (call.f64("brightness"), call.f64("brightness_pct")) {
        (Some(v), _) => Some(v / 255.0 * 100.0),
        (None, Some(p)) => Some(p),
        _ => None,
    };
    if bri.is_some_and(|b| b <= 0.0) {
        return Ok(vec![("led/mode", json!({ "mode": "off" }))]);
    }
    let mut mode = None;
    if let Some(name) = call.str("effect") {
        match effects.find(name).ok_or_else(|| Error::invalid(format!("this light has no effect \"{name}\"")))? {
            Fx::Movie(id) => {
                plan.push(("movies/current", json!({ "id": id })));
                mode = Some("movie");
            }
            Fx::Effect(n) => {
                plan.push(("led/effects/current", json!({ "effect_id": n })));
                mode = Some("effect");
            }
        }
    } else if let Some(c) = call_color(call, color_mode == Some("rgbw"))? {
        if color_mode.is_none() {
            bail!("this light takes no single color: pick one of its effects");
        }
        plan.push(("led/color", color_body(&c)));
        mode = Some("color");
    }
    if let Some(b) = bri {
        plan.push((
            "led/out/brightness",
            json!({ "mode": "enabled", "type": "A", "value": b.round().clamp(1.0, 100.0) as u32 }),
        ));
    }
    let off = shown.mode == "off" || shown.mode.is_empty();
    if let Some(m) = mode.or_else(|| off.then_some(last_on)) {
        plan.push(("led/mode", json!({ "mode": m })));
    }
    Ok(plan)
}

fn send(r: Request) -> Result<Response> {
    r.timeout(TIMEOUT).send_lan(Trust::PublicRoots)
}

/// An answer's JSON, when the light says it worked.
fn answer(r: Response) -> Result<Value> {
    let r = r.error_for_status()?;
    let v: Value = r.json()?;
    match v["code"].as_i64() {
        Some(OK) | None => Ok(v),
        Some(c) => Err(Error::msg(format!("the light answered code {c}"))),
    }
}

/// A light's address and its token.
struct Session {
    host: String,
    /// The token and when to sign in again (ms since the epoch).
    token: Option<(String, u64)>,
}

impl Session {
    fn url(&self, path: &str) -> String {
        format!("http://{}/xled/v1/{path}", self.host)
    }

    fn open(&self, path: &str) -> Result<Value> {
        answer(send(Request::get(self.url(path)))?)
    }

    fn login(&mut self) -> Result<String> {
        let mut challenge = [0u8; 32];
        getrandom::fill(&mut challenge).map_err(|e| Error::msg(format!("random: {e}")))?;
        let body = json!({ "challenge": base64_encode(&challenge) });
        let v = answer(send(Request::post(self.url("login")).json(&body)?)?)?;
        let token = v["authentication_token"]
            .as_str()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| Error::msg(format!("{} didn't sign Runewatt in", self.host)))?
            .to_string();
        let proof = json!({ "challenge-response": v["challenge-response"].as_str().unwrap_or_default() });
        answer(send(Request::post(self.url("verify")).header("X-Auth-Token", &token).json(&proof)?)?)?;
        let lasts = v["authentication_token_expires_in"].as_u64().map_or(TOKEN_MS, |s| s.saturating_mul(1000));
        self.token = Some((token.clone(), timers::now_ms() + lasts.saturating_sub(TOKEN_MARGIN_MS)));
        Ok(token)
    }

    fn token(&mut self) -> Result<String> {
        match &self.token {
            Some((t, until)) if timers::now_ms() < *until => Ok(t.clone()),
            _ => self.login(),
        }
    }

    /// A call with the token, signing in again once if the light no longer knows it.
    fn call(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let mut again = true;
        loop {
            let token = self.token()?;
            let mut r = Request::new(method, self.url(path)).header("X-Auth-Token", &token);
            if let Some(b) = body {
                r = r.json(b)?;
            }
            let resp = send(r)?;
            if resp.status == 401 && again {
                again = false;
                self.token = None;
                continue;
            }
            return answer(resp);
        }
    }

    fn get(&mut self, path: &str) -> Result<Value> {
        self.call("GET", path, None)
    }

    fn post(&mut self, path: &str, body: &Value) -> Result<Value> {
        self.call("POST", path, Some(body))
    }
}

struct Light {
    s: Session,
    name: String,
    color_mode: Option<&'static str>,
    effects: Effects,
    shown: Shown,
    /// The mode it was last on in, to go back to.
    last_on: String,
    entity: Entity,
    signal: Entity,
    misses: u32,
}

impl Light {
    fn read(&mut self) -> Result<Shown> {
        let mode = self.s.get("led/mode")?["mode"].as_str().unwrap_or("off").to_string();
        let brightness = self.s.get("led/out/brightness").map_or(100.0, |v| brightness(&v));
        let color = match (mode.as_str(), self.color_mode) {
            ("color", Some(m)) => self.s.get("led/color").ok().and_then(|v| color(&v, m == "rgbw")),
            _ => None,
        };
        let effect = match mode.as_str() {
            "movie" => self.s.get("movies/current").ok().and_then(|v| v["id"].as_u64()).map(Fx::Movie),
            "effect" => self
                .s
                .get("led/effects/current")
                .ok()
                .and_then(|v| v["effect_id"].as_u64().or_else(|| v["preset_id"].as_u64()))
                .map(Fx::Effect),
            _ => None,
        };
        if ["color", "movie", "effect", "playlist"].contains(&mode.as_str()) {
            self.last_on = mode.clone();
        }
        Ok(Shown { mode, brightness, color, effect })
    }

    fn show(&mut self) -> Result<()> {
        let (state, attrs) = light_attrs(&self.shown, self.color_mode, &self.effects);
        self.entity.set(state, attrs)?;
        Ok(())
    }

    fn read_effects(&mut self) {
        let movies = self.s.get("movies").ok();
        let effects = self.s.get("led/effects").ok();
        self.effects = Effects::parse(movies.as_ref(), effects.as_ref());
    }

    fn read_signal(&mut self) -> Result<()> {
        if let Ok(v) = self.s.get("network/status")
            && let Some(rssi) = v["station"]["rssi"].as_i64()
        {
            self.signal.set(
                &rssi.to_string(),
                json!({ "unit_of_measurement": "dBm", "device_class": "signal_strength", "state_class": "measurement" }),
            )?;
        }
        Ok(())
    }

    /// Turn it off, or go back to how it was on.
    fn set_on(&mut self, on: bool) -> Result<()> {
        let mode = if on { self.last_on.clone() } else { "off".into() };
        self.s.post("led/mode", &json!({ "mode": mode }))?;
        self.refresh_now()
    }

    fn refresh_now(&mut self) -> Result<()> {
        self.shown = self.read()?;
        self.show()
    }
}

struct Twinkly {
    cfg: Cfg,
    /// By MAC address.
    lights: BTreeMap<String, Light>,
}

/// Lights that answer the discovery broadcast: their addresses.
fn broadcast() -> Vec<String> {
    let sock = match UdpSocket::open() {
        Ok(s) => s,
        Err(e) => {
            warn!("looking for Twinkly lights: {e}");
            return vec![];
        }
    };
    if let Err(e) = sock.broadcast(DISCOVERY_PORT, DISCOVER) {
        warn!("looking for Twinkly lights: {e}");
        return vec![];
    }
    let mut out: Vec<String> = vec![];
    for d in sock.collect(Duration::from_secs(2), 256) {
        if discovery_answer(&d.data).is_some() && !out.contains(&d.address) {
            out.push(d.address.clone());
        }
    }
    out
}

impl Twinkly {
    /// Asks a light what it is and adds it (or moves it to its new address).
    fn add(&mut self, host: &str) -> Result<()> {
        let mut s = Session { host: host.to_string(), token: None };
        let g = s.open("gestalt")?;
        let key = mac_key(&g).ok_or_else(|| Error::msg(format!("{host} doesn't look like a Twinkly light")))?;
        if let Some(l) = self.lights.get_mut(&key) {
            if l.s.host != host {
                info!("{} moved to {host}", l.name);
                l.s = s;
            }
            return Ok(());
        }
        let product = g["product_code"].as_str().map(str::trim).filter(|p| !p.is_empty()).unwrap_or("Twinkly");
        let name = g["device_name"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map_or_else(|| format!("Twinkly {product}"), str::to_string);
        let firmware = s.open("fw/version").ok().and_then(|v| v["version"].as_str().map(str::to_string));
        let leds = g["number_of_led"].as_u64();
        let rgbw = g["led_profile"].as_str().is_some_and(|p| p.eq_ignore_ascii_case("RGBW"));
        // One color for every LED, on firmware that has it.
        let color_mode =
            s.get("led/color").ok().filter(|v| color(v, false).is_some()).map(|_| if rgbw { "rgbw" } else { "rgb" });
        let mut dev = DeviceInfo::new(format!("twinkly:{key}"), &name).manufacturer("Twinkly").model(product).mac(&key);
        if let Some(f) = &firmware {
            dev = dev.sw_version(f);
        }
        if let Some(hw) = g["hardware_version"].as_str() {
            dev = dev.hw_version(hw);
        }
        let entity = Entity::register(
            EntityDescription::new("light", format!("twinkly-{key}")).name(&name).device(&dev).features(FEATURES),
            "unknown",
            json!({}),
        )?;
        let diagnostic = |what: &str, title: &str| {
            EntityDescription::new("sensor", format!("twinkly-{key}-{what}"))
                .name(format!("{name} {title}"))
                .device(&dev)
                .diagnostic()
        };
        if let Some(n) = leds {
            Entity::register(diagnostic("leds", "LEDs").icon("mdi:led-strip-variant"), &n.to_string(), json!({}))?;
        }
        if let Some(f) = &firmware {
            Entity::register(diagnostic("firmware", "Firmware").icon("mdi:chip"), f, json!({}))?;
        }
        let signal = Entity::register(
            diagnostic("signal", "Wi-Fi signal").unit("dBm").device_class("signal_strength").state_class("measurement"),
            "unknown",
            json!({}),
        )?;
        let mut l = Light {
            s,
            name: name.clone(),
            color_mode,
            effects: Effects::default(),
            shown: Shown::default(),
            last_on: String::new(),
            entity,
            signal,
            misses: 0,
        };
        l.read_effects();
        l.last_on = if l.effects.has_movies() { "movie" } else { "effect" }.into();
        l.refresh_now()?;
        l.read_signal()?;
        info!("Twinkly {product} \"{name}\" at {host}: {} LEDs, {} effects", leds.unwrap_or(0), l.effects.0.len());
        self.lights.insert(key, l);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut hosts: Vec<String> = self.cfg.hosts.iter().filter_map(|h| host_of(h)).collect();
        if self.cfg.discover {
            hosts.extend(broadcast());
        }
        let mut seen = std::collections::BTreeSet::new();
        hosts.retain(|h| seen.insert(h.clone()));
        for h in hosts {
            if let Err(e) = self.add(&h) {
                warn!("{h}: {e}");
            }
        }
        // Movies saved from the app since.
        for l in self.lights.values_mut() {
            if l.misses < MISSES {
                l.read_effects();
            }
        }
        Ok(())
    }

    fn refresh(&mut self, key: &str, signal: bool) -> Result<()> {
        let l = self.lights.get_mut(key).expect("light");
        match l.read() {
            Ok(s) => {
                if l.misses >= MISSES {
                    info!("{} answers again", l.name);
                }
                l.misses = 0;
                l.shown = s;
                l.show()?;
                if signal {
                    l.read_signal()?;
                }
            }
            Err(e) => {
                l.misses += 1;
                if l.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", l.name, l.s.host);
                    l.entity.unavailable()?;
                    l.signal.unavailable()?;
                }
            }
        }
        Ok(())
    }
}

impl Plugin for Twinkly {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no light addresses are set: turn discovery on or add an address");
        }
        for h in &cfg.hosts {
            if !h.trim().is_empty() && host_of(h).is_none() {
                return Err(Error::invalid(format!("{h:?} isn't a light address (like 192.168.1.40)")));
            }
        }
        ServiceDef::new("twinkly", "discover").description("Look for new Twinkly lights on the network.").register()?;
        let mut me = Twinkly { cfg, lights: BTreeMap::new() };
        me.scan()?;
        info!("{} Twinkly lights", me.lights.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("signal", Duration::from_secs(300))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            return self.scan();
        }
        let signal = timer == "signal";
        let keys: Vec<String> = self.lights.keys().cloned().collect();
        for k in keys {
            self.refresh(&k, signal)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("twinkly", "discover") {
            let before = self.lights.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.lights.len() - before, "lights": self.lights.len() })));
        }
        for eid in &call.entity_ids {
            let Some(l) = self.lights.values_mut().find(|l| l.entity.id == *eid) else { continue };
            match (call.domain.as_str(), call.service.as_str()) {
                ("light", "turn_on") => {
                    for (path, body) in turn_on_plan(&call, l.color_mode, &l.effects, &l.shown, &l.last_on)? {
                        l.s.post(path, &body)?;
                    }
                    l.refresh_now()?;
                }
                ("light", "turn_off") => l.set_on(false)?,
                ("light", "toggle") => {
                    let off = l.shown.mode == "off";
                    l.set_on(off)?
                }
                _ => return Err(call.unsupported()),
            }
            debug!("{} {}.{}", l.name, call.domain, call.service);
        }
        Ok(None)
    }
}

export_plugin!(Twinkly);

#[cfg(test)]
mod tests {
    use super::*;

    fn call(data: Value) -> ServiceCall {
        ServiceCall {
            domain: "light".into(),
            service: "turn_on".into(),
            entity_ids: vec![],
            data,
            context_id: String::new(),
            user_id: None,
            return_response: false,
        }
    }

    #[test]
    fn reads_discovery_answers_and_addresses() {
        // As a real light answered.
        let real = b"\xec\x00\xa8\xc0OKTwinkly_EB52B1\x00";
        assert_eq!(discovery_answer(real).as_deref(), Some("Twinkly_EB52B1"));
        assert_eq!(discovery_answer(b"\x01discover"), None);
        assert_eq!(host_of(" http://192.168.1.40/ ").as_deref(), Some("192.168.1.40"));
        assert_eq!(host_of("tree.local:8080").as_deref(), Some("tree.local:8080"));
        assert_eq!(host_of("a b"), None);
        assert_eq!(mac_key(&json!({ "mac": "F0:08:D1:EB:52:B1" })).as_deref(), Some("f008d1eb52b1"));
        assert_eq!(mac_key(&json!({ "mac": "nope" })), None);
    }

    #[test]
    fn lists_movies_then_built_in_effects() {
        let movies = json!({ "movies": [{ "id": 0, "name": "Rainbow" }, { "id": 3, "name": "rainbow" }, { "id": 4, "name": "" }] });
        let e = Effects::parse(Some(&movies), Some(&json!({ "effects_number": 2 })));
        assert_eq!(e.names(), ["Rainbow", "rainbow (2)", "Movie 5", "Effect 1", "Effect 2"]);
        assert_eq!(e.find("RAINBOW (2)"), Some(Fx::Movie(3)));
        assert_eq!(e.find("effect 2"), Some(Fx::Effect(1)));
        assert_eq!(e.name_of(Fx::Effect(0)), Some("Effect 1"));
        assert!(Effects::parse(None, None).names().is_empty());
    }

    #[test]
    fn shows_mode_brightness_color_and_effect() {
        let e = Effects::parse(Some(&json!({ "movies": [{ "id": 0, "name": "Rainbow" }] })), None);
        let s = Shown {
            mode: "movie".into(),
            brightness: brightness(&json!({ "value": 100, "mode": "disabled" })),
            color: None,
            effect: Some(Fx::Movie(0)),
        };
        let (st, a) = light_attrs(&s, Some("rgb"), &e);
        assert_eq!(st, "on");
        assert_eq!(a["brightness"], 255);
        assert_eq!(a["effect"], "Rainbow");
        assert_eq!(a["effect_list"], json!(["Rainbow"]));
        assert!(a.get("rgb_color").is_none());
        let c =
            color(&json!({ "hue": 235, "saturation": 255, "value": 200, "red": 0, "green": 17, "blue": 200 }), false);
        let s = Shown { mode: "color".into(), brightness: 40.0, color: c, effect: None };
        let (_, a) = light_attrs(&s, Some("rgb"), &e);
        assert_eq!((a["brightness"].clone(), a["rgb_color"].clone()), (json!(102), json!([0, 17, 200])));
        let (st, a) = light_attrs(&Shown { mode: "off".into(), ..s }, None, &e);
        assert_eq!((st, a["supported_color_modes"].clone()), ("off", json!(["brightness"])));
    }

    #[test]
    fn plans_what_a_turn_on_sends() {
        let e = Effects::parse(
            Some(&json!({ "movies": [{ "id": 2, "name": "Snow" }] })),
            Some(&json!({ "effects_number": 3 })),
        );
        let off = Shown { mode: "off".into(), ..Default::default() };
        let on = Shown { mode: "movie".into(), ..Default::default() };
        let plan = |data: Value, color_mode: Option<&str>, shown: &Shown| {
            turn_on_plan(&call(data), color_mode, &e, shown, "movie")
                .map(|p| p.into_iter().map(|(p, b)| (p.to_string(), b)).collect::<Vec<_>>())
        };
        let step = |p: &str, b: Value| (p.to_string(), b);
        assert_eq!(plan(json!({}), Some("rgb"), &off).unwrap(), [step("led/mode", json!({ "mode": "movie" }))]);
        assert!(plan(json!({}), Some("rgb"), &on).unwrap().is_empty());
        assert_eq!(
            plan(json!({ "effect": "effect 3", "brightness_pct": 50 }), None, &on).unwrap(),
            [
                step("led/effects/current", json!({ "effect_id": 2 })),
                step("led/out/brightness", json!({ "mode": "enabled", "type": "A", "value": 50 })),
                step("led/mode", json!({ "mode": "effect" })),
            ]
        );
        assert_eq!(
            plan(json!({ "effect": "Snow" }), None, &off).unwrap(),
            [step("movies/current", json!({ "id": 2 })), step("led/mode", json!({ "mode": "movie" }))]
        );
        assert_eq!(
            plan(json!({ "rgb_color": [255, 0, 0] }), Some("rgbw"), &on).unwrap(),
            [
                step("led/color", json!({ "red": 255, "green": 0, "blue": 0, "white": 0 })),
                step("led/mode", json!({ "mode": "color" })),
            ]
        );
        assert_eq!(
            plan(json!({ "hs_color": [240, 100] }), Some("rgb"), &on).unwrap()[0],
            step("led/color", json!({ "red": 0, "green": 0, "blue": 255 }))
        );
        assert_eq!(
            plan(json!({ "brightness": 0 }), Some("rgb"), &on).unwrap(),
            [step("led/mode", json!({ "mode": "off" }))]
        );
        assert!(plan(json!({ "effect": "Sparkles" }), Some("rgb"), &on).is_err());
        assert!(plan(json!({ "rgb_color": [1, 2, 3] }), None, &on).is_err());
        assert!(plan(json!({ "rgb_color": [1, 2] }), Some("rgb"), &on).is_err());
    }
}
