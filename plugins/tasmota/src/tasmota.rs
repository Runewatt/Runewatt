//! Tasmota's native discovery, topics and payloads, as plain functions with no host calls (so
//! they're unit-tested on the build machine).
//!
//! A device publishes a retained `tasmota/discovery/<MAC>/config` describing itself, and
//! `tasmota/discovery/<MAC>/sensors` with its sensors' current readings:
//!
//! ```json
//! {"ip":"192.168.1.50","dn":"Desk Lamp","fn":["Desk Lamp",null],"hn":"tasmota-ABCDEF-1234",
//!  "mac":"AABBCCABCDEF","md":"Sonoff Basic","ofln":"Offline","onln":"Online",
//!  "state":["OFF","ON","TOGGLE","HOLD"],"sw":"14.3.0","t":"tasmota_ABCDEF",
//!  "ft":"%prefix%/%topic%/","tp":["cmnd","stat","tele"],"rl":[1,0,0,0,0,0,0,0],
//!  "so":{"4":0,"11":0,"13":0,"17":0,"20":0,"30":0,"68":0,"73":0,"82":0,"114":0,"117":0},
//!  "lk":1,"lt_st":0,"sho":[],"ver":1}
//! ```
//!
//! `rl` is one entry per relay (0 none, 1 relay, 2 light, 3 shutter), `lt_st` the light's
//! channels (0 none, 1 dimmer, 2 cold/warm white, 3 RGB, 4 RGBW, 5 RGB with cold/warm
//! white), `lk` whether RGB and white are one light (SetOption37 below 128), `sho` each
//! shutter's options (bit 0: inverted), and `so` a few SetOptions: 30 (relays as lights), 68
//! (every PWM channel its own light) and 82 (color temperature range 200–380 mireds).
//! Topics are `ft` with `%prefix%` one of `tp` (command, status, telemetry), `%topic%` the
//! topic `t`, `%hostname%` and `%id%` (the MAC's last six digits).

use runewatt_plugin_sdk::{Error, Result, ServiceCall, Value, json};
use std::collections::BTreeMap;

pub type Map = runewatt_plugin_sdk::serde_json::Map<String, Value>;

/// Index into the prefixes: commands, status (answers) and telemetry.
pub const CMND: usize = 0;
pub const STAT: usize = 1;
pub const TELE: usize = 2;

/// Cover features: open, close, set position, stop.
pub const COVER_FEATURES: u32 = 1 | 2 | 4 | 8;

/// A device, from its discovery message (or, over HTTP, from `Status 0`).
#[derive(Debug, Clone, PartialEq)]
pub struct Discovered {
    /// Twelve uppercase hex digits.
    pub mac: String,
    pub ip: String,
    /// `dn`, the device name.
    pub name: String,
    /// `fn`, one friendly name per relay (empty where it's `null`).
    pub friendly: Vec<String>,
    pub hostname: String,
    pub model: String,
    pub sw: String,
    pub topic: String,
    pub full_topic: String,
    pub prefixes: [String; 3],
    pub relays: Vec<u64>,
    pub light_subtype: u64,
    pub linked: bool,
    pub shutter_options: Vec<u64>,
    pub options: BTreeMap<String, u64>,
    /// The LWT payloads.
    pub online: String,
    pub offline: String,
    /// The power state texts (StateText1 and 2).
    pub on: String,
    pub off: String,
}

/// A string, or a number written out.
pub fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn uint(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_i64().map(|i| i.max(0) as u64))
        .or_else(|| v.as_f64().map(|f| f.max(0.0) as u64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn float(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// `aa:bb:cc:ab:cd:ef` or `AABBCCABCDEF` → `AABBCCABCDEF`.
pub fn clean_mac(m: &str) -> String {
    m.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_ascii_uppercase()
}

/// `AABBCCABCDEF` → `aa:bb:cc:ab:cd:ef`.
pub fn mac_colons(m: &str) -> String {
    let lower = m.to_ascii_lowercase();
    let b = lower.as_bytes();
    b.chunks(2).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(":")
}

/// Read a discovery `config` message. `None` without a topic or MAC (nothing to talk to).
pub fn parse_config(v: &Value) -> Option<Discovered> {
    let topic = text(&v["t"]).filter(|t| !t.is_empty())?;
    let mac = text(&v["mac"]).map(|m| clean_mac(&m)).filter(|m| !m.is_empty())?;
    let list = |k: &str| -> Vec<String> {
        v[k].as_array().map(|a| a.iter().map(|x| text(x).unwrap_or_default()).collect()).unwrap_or_default()
    };
    let tp = list("tp");
    let prefix = |i: usize, d: &str| tp.get(i).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| d.to_string());
    let state = list("state");
    let pick = |i: usize, d: &str| state.get(i).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| d.to_string());
    let str_or = |k: &str, d: &str| text(&v[k]).filter(|s| !s.is_empty()).unwrap_or_else(|| d.to_string());
    let options = v["so"]
        .as_object()
        .map(|o| o.iter().filter_map(|(k, x)| Some((k.clone(), uint(x)?))).collect())
        .unwrap_or_default();
    let name = text(&v["dn"]).filter(|s| !s.is_empty()).unwrap_or_else(|| topic.clone());
    Some(Discovered {
        ip: str_or("ip", ""),
        friendly: list("fn"),
        hostname: str_or("hn", ""),
        model: str_or("md", ""),
        sw: str_or("sw", ""),
        full_topic: str_or("ft", "%prefix%/%topic%/"),
        prefixes: [prefix(0, "cmnd"), prefix(1, "stat"), prefix(2, "tele")],
        relays: v["rl"].as_array().map(|a| a.iter().map(|x| uint(x).unwrap_or(0)).collect()).unwrap_or_default(),
        light_subtype: uint(&v["lt_st"]).unwrap_or(0),
        linked: uint(&v["lk"]).unwrap_or(1) != 0,
        shutter_options: v["sho"]
            .as_array()
            .map(|a| a.iter().map(|x| uint(x).unwrap_or(0)).collect())
            .unwrap_or_default(),
        options,
        online: str_or("onln", "Online"),
        offline: str_or("ofln", "Offline"),
        off: pick(0, "OFF"),
        on: pick(1, "ON"),
        name,
        topic,
        mac,
    })
}

/// The topic a full topic pattern gives, ending in `/`: `%prefix%/%topic%/` with `stat` and
/// `tasmota_ABCDEF` → `stat/tasmota_ABCDEF/`. A pattern without `%prefix%` gets it in front,
/// as Tasmota does.
pub fn full_topic(ft: &str, prefix: &str, topic: &str, hostname: &str, mac: &str) -> String {
    let mut ft = ft.trim().to_string();
    if ft.is_empty() {
        ft = "%prefix%/%topic%/".into();
    }
    if !ft.contains("%prefix%") {
        ft = format!("%prefix%/{ft}");
    }
    let id = &mac[mac.len().saturating_sub(6)..];
    let mut s = ft
        .replace("%prefix%", prefix)
        .replace("%topic%", topic)
        .replace("%hostname%", hostname)
        .replace("%id%", id)
        .replace('#', "");
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    if !s.ends_with('/') {
        s.push('/');
    }
    s
}

impl Discovered {
    /// `cmnd/tasmota_ABCDEF/POWER1` for (`CMND`, `POWER1`).
    pub fn topic(&self, prefix: usize, suffix: &str) -> String {
        full_topic(&self.full_topic, &self.prefixes[prefix], &self.topic, &self.hostname, &self.mac) + suffix
    }

    /// A SetOption's value (0 when not given).
    pub fn so(&self, n: &str) -> u64 {
        self.options.get(n).copied().unwrap_or(0)
    }
}

/// What a light can do, and how its brightness is set and reported.
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    pub modes: Vec<&'static str>,
    /// `Dimmer`, `Dimmer1`, `Dimmer2` or `Channel<n>`: the command, and the state key.
    pub dimmer: Option<String>,
    pub ct: bool,
    pub color: bool,
    /// The color temperature range, in mireds.
    pub mireds: (f64, f64),
}

impl Light {
    fn new(modes: &[&'static str], dimmer: Option<&str>, mireds: (f64, f64)) -> Light {
        Light {
            modes: modes.to_vec(),
            dimmer: dimmer.map(String::from),
            ct: modes.contains(&"color_temp"),
            color: modes.contains(&"hs"),
            mireds,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Switch,
    Light(Light),
    /// Inverted: Tasmota's 100 is closed.
    Cover(bool),
}

impl Kind {
    pub fn domain(&self) -> &'static str {
        match self {
            Kind::Switch => "switch",
            Kind::Light(_) => "light",
            Kind::Cover(_) => "cover",
        }
    }
}

/// A relay, light or shutter: something that can be changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    /// `relay_1`, `light_2`, `shutter_1`: part of the unique id.
    pub key: String,
    pub kind: Kind,
    /// The relay's number for `POWER<n>`, or the shutter's.
    pub index: usize,
    pub name: String,
}

/// The light a light subtype makes. `split`: RGB and white are two lights, and this is the
/// RGB one.
fn light_for(subtype: u64, dimmer: &str, split: bool, mireds: (f64, f64)) -> Light {
    let modes: &[&'static str] = match subtype {
        0 => &["onoff"],
        1 => &["brightness"],
        2 => &["color_temp"],
        5 if !split => &["color_temp", "hs"],
        _ => &["hs"],
    };
    Light::new(modes, (subtype > 0).then_some(dimmer), mireds)
}

/// The entities a device's relays make.
pub fn outputs(d: &Discovered) -> Vec<Output> {
    let so30 = d.so("30") == 1;
    let so68 = d.so("68") == 1;
    let split = !d.linked && d.light_subtype >= 4 && !so68;
    let mireds = if d.so("82") == 1 { (200.0, 380.0) } else { (153.0, 500.0) };
    let shown = d.relays.iter().filter(|r| matches!(r, 1 | 2)).count();
    let mut out = vec![];
    let (mut lights, mut shutter_relays) = (0usize, 0usize);
    for (i, rl) in d.relays.iter().enumerate() {
        let n = i + 1;
        let name = d
            .friendly
            .get(i)
            .filter(|f| !f.is_empty())
            .cloned()
            .unwrap_or_else(|| if shown <= 1 { d.name.clone() } else { format!("{} {n}", d.name) });
        let light = match rl {
            1 if !so30 => {
                out.push(Output { key: format!("relay_{n}"), kind: Kind::Switch, index: n, name });
                continue;
            }
            1 => Light::new(&["onoff"], None, mireds),
            2 => {
                lights += 1;
                if so68 {
                    Light::new(&["brightness"], Some(&format!("Channel{lights}")), mireds)
                } else if lights == 1 {
                    light_for(d.light_subtype, if split { "Dimmer1" } else { "Dimmer" }, split, mireds)
                } else if split && lights == 2 {
                    let modes: &[&str] = if d.light_subtype == 5 { &["color_temp"] } else { &["brightness"] };
                    Light::new(modes, Some("Dimmer2"), mireds)
                } else {
                    Light::new(&["onoff"], None, mireds)
                }
            }
            3 => {
                shutter_relays += 1;
                continue;
            }
            _ => continue,
        };
        out.push(Output { key: format!("light_{n}"), kind: Kind::Light(light), index: n, name });
    }
    let shutters = shutter_relays.div_ceil(2);
    for s in 1..=shutters {
        let inverted = d.shutter_options.get(s - 1).is_some_and(|o| o & 1 == 1);
        let name = if shutters == 1 { d.name.clone() } else { format!("{} Shutter {s}", d.name) };
        out.push(Output { key: format!("shutter_{s}"), kind: Kind::Cover(inverted), index: s, name });
    }
    out
}

/// A state key worth keeping: power, light and shutter state.
fn kept(k: &str) -> bool {
    k.starts_with("POWER")
        || k.starts_with("Dimmer")
        || k.starts_with("Shutter")
        || matches!(k, "Color" | "HSBColor" | "CT" | "White" | "Channel")
}

/// Lay a `RESULT`, `STATE` or `SENSOR` object over the device's state (`POWER` is `POWER1`).
/// True if it had anything for the state.
pub fn merge_state(state: &mut Map, v: &Value) -> bool {
    let mut any = false;
    for (k, val) in v.as_object().into_iter().flatten() {
        if !kept(k) || !(val.is_string() || val.is_number() || val.is_object() || val.is_array()) {
            continue;
        }
        let k = if k == "POWER" { "POWER1".to_string() } else { k.clone() };
        state.insert(k, val.clone());
        any = true;
    }
    any
}

/// `ON`/`OFF` (or the device's own state texts, or 1/0) → on?
pub fn power_text(s: &str, on: &str, off: &str) -> Option<bool> {
    let s = s.trim();
    if s.eq_ignore_ascii_case(on) || s.eq_ignore_ascii_case("ON") || s == "1" {
        Some(true)
    } else if s.eq_ignore_ascii_case(off) || s.eq_ignore_ascii_case("OFF") || s == "0" {
        Some(false)
    } else {
        None
    }
}

/// Relay `n`'s power from the state.
pub fn power(state: &Map, n: usize, on: &str, off: &str) -> Option<bool> {
    state.get(&format!("POWER{n}")).and_then(text).and_then(|s| power_text(&s, on, off))
}

/// `"30,100,50"` → (30, 100, 50).
pub fn parse_hsb(s: &str) -> Option<(f64, f64, f64)> {
    let v: Vec<f64> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (v.len() == 3).then(|| (v[0], v[1], v[2]))
}

fn dimmer_value(l: &Light, st: &Map) -> Option<f64> {
    let d = l.dimmer.as_deref()?;
    if let Some(n) = d.strip_prefix("Channel").and_then(|n| n.parse::<usize>().ok()) {
        return st.get("Channel").and_then(|c| c.get(n.checked_sub(1)?)).and_then(float);
    }
    st.get(d).or_else(|| if d == "Dimmer" { st.get("Dimmer1") } else { None }).and_then(float)
}

fn kelvin(mireds: f64) -> i64 {
    (1_000_000.0 / mireds).round() as i64
}

/// A light's state and attributes.
pub fn light_state(l: &Light, on: Option<bool>, st: &Map) -> (&'static str, Value) {
    let mut a = json!({ "supported_color_modes": l.modes });
    if l.ct {
        a["min_color_temp_kelvin"] = json!(kelvin(l.mireds.1));
        a["max_color_temp_kelvin"] = json!(kelvin(l.mireds.0));
    }
    match on {
        None => return ("unknown", a),
        Some(false) => return ("off", a),
        Some(true) => {}
    }
    if let Some(d) = dimmer_value(l, st) {
        a["brightness"] = json!((d / 100.0 * 255.0).round().clamp(1.0, 255.0) as i64);
    }
    let hsb = st.get("HSBColor").and_then(text).and_then(|s| parse_hsb(&s));
    let white = st.get("White").and_then(float).unwrap_or(0.0);
    let mode = if l.color && l.ct {
        if white > 0.0 || hsb.is_some_and(|(_, s, _)| s == 0.0) { "color_temp" } else { "hs" }
    } else {
        l.modes[0]
    };
    a["color_mode"] = json!(mode);
    if mode == "hs"
        && let Some((h, s, _)) = hsb
    {
        a["hs_color"] = json!([h, s]);
    }
    if mode == "color_temp"
        && let Some(m) = st.get("CT").and_then(float).filter(|m| *m > 0.0)
    {
        a["color_temp_kelvin"] = json!(kelvin(m));
    }
    ("on", a)
}

/// Shutter `n`'s state and position (0 closed, 100 open), from its `Shutter<n>` object.
pub fn cover_state(st: &Map, n: usize, inverted: bool) -> (&'static str, Option<u64>) {
    let Some(s) = st.get(&format!("Shutter{n}")) else { return ("unknown", None) };
    let pos = s.get("Position").and_then(float).map(|p| {
        let p = p.round().clamp(0.0, 100.0);
        (if inverted { 100.0 - p } else { p }) as u64
    });
    let mut dir = s.get("Direction").and_then(float).unwrap_or(0.0);
    if inverted {
        dir = -dir;
    }
    let state = if dir > 0.0 {
        "opening"
    } else if dir < 0.0 {
        "closing"
    } else {
        match pos {
            Some(0) => "closed",
            Some(_) => "open",
            None => "unknown",
        }
    };
    (state, pos)
}

/// One sensor reading.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// `ENERGY-Power`, `ENERGY-Power-2`, `AM2301-Temperature`: part of the unique id.
    pub key: String,
    pub name: String,
    pub value: f64,
    pub unit: String,
    pub class: &'static str,
    pub state_class: &'static str,
    pub diagnostic: bool,
}

/// Where the unit comes from the payload's `TempUnit` or `PressureUnit`.
const TEMP: &str = "temp";
const PRESS: &str = "press";

/// The fields read, by name: (field, label, device class, unit, state class, diagnostic).
type Field = (&'static str, &'static str, &'static str, &'static str, &'static str, bool);
const FIELDS: &[Field] = &[
    ("Power", "Power", "power", "W", "measurement", false),
    ("ApparentPower", "Apparent Power", "apparent_power", "VA", "measurement", true),
    ("ReactivePower", "Reactive Power", "reactive_power", "var", "measurement", true),
    ("Factor", "Power Factor", "power_factor", "", "measurement", true),
    ("Voltage", "Voltage", "voltage", "V", "measurement", true),
    ("Current", "Current", "current", "A", "measurement", true),
    ("Frequency", "Frequency", "frequency", "Hz", "measurement", true),
    ("Total", "Energy", "energy", "kWh", "total_increasing", false),
    ("Today", "Energy Today", "energy", "kWh", "total_increasing", false),
    ("Yesterday", "Energy Yesterday", "energy", "kWh", "", false),
    ("Temperature", "Temperature", "temperature", TEMP, "measurement", false),
    ("DewPoint", "Dew Point", "temperature", TEMP, "measurement", false),
    ("Humidity", "Humidity", "humidity", "%", "measurement", false),
    ("Pressure", "Pressure", "pressure", PRESS, "measurement", false),
    ("SeaPressure", "Sea Level Pressure", "pressure", PRESS, "measurement", false),
    ("Illuminance", "Illuminance", "illuminance", "lx", "measurement", false),
    ("CarbonDioxide", "CO2", "carbon_dioxide", "ppm", "measurement", false),
    ("eCO2", "eCO2", "carbon_dioxide", "ppm", "measurement", false),
    ("TVOC", "TVOC", "volatile_organic_compounds_parts", "ppb", "measurement", false),
    ("PM1", "PM1", "pm1", "µg/m³", "measurement", false),
    ("PM2.5", "PM2.5", "pm25", "µg/m³", "measurement", false),
    ("PM10", "PM10", "pm10", "µg/m³", "measurement", false),
    ("Distance", "Distance", "distance", "cm", "measurement", false),
];

/// The readings in a `SENSOR` payload (or the discovery `sensors` message's `sn`, or
/// `StatusSNS`): energy monitoring, and temperature, humidity, pressure and the like from
/// each named sensor. Multi-channel energy monitors give arrays: one reading per channel.
pub fn readings(sn: &Value) -> Vec<Reading> {
    let Some(obj) = sn.as_object() else { return vec![] };
    let temp_unit = match obj.get("TempUnit").and_then(Value::as_str) {
        Some("F") => "°F",
        _ => "°C",
    };
    let press_unit = obj.get("PressureUnit").and_then(Value::as_str).filter(|u| !u.is_empty()).unwrap_or("hPa");
    let mut out = vec![];
    for (sensor, fields) in obj {
        let Some(fields) = fields.as_object() else { continue };
        if sensor.starts_with("Shutter") {
            continue;
        }
        for (field, v) in fields {
            let Some(&(_, label, class, unit, sc, diag)) = FIELDS.iter().find(|f| f.0 == field) else { continue };
            let unit = match unit {
                TEMP => temp_unit,
                PRESS => press_unit,
                u => u,
            };
            let base = if sensor == "ENERGY" { label.to_string() } else { format!("{sensor} {label}") };
            let mut push = |key: String, name: String, value: f64| {
                out.push(Reading { key, name, value, unit: unit.to_string(), class, state_class: sc, diagnostic: diag })
            };
            match v {
                Value::Array(a) if a.len() > 1 => {
                    for (i, x) in a.iter().enumerate() {
                        if let Some(x) = float(x) {
                            push(format!("{sensor}-{field}-{}", i + 1), format!("{base} {}", i + 1), x);
                        }
                    }
                }
                Value::Array(a) => {
                    if let Some(x) = a.first().and_then(float) {
                        push(format!("{sensor}-{field}"), base, x);
                    }
                }
                _ => {
                    if let Some(x) = float(v) {
                        push(format!("{sensor}-{field}"), base, x);
                    }
                }
            }
        }
    }
    out
}

/// A reading as Tasmota would write it: no trailing zeros, at most three decimals.
pub fn number(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The (command, payload) pairs a service call sends to an output. `st` is the device's
/// state, for the brightness an `HSBColor` keeps.
pub fn commands(o: &Output, call: &ServiceCall, st: &Map) -> Result<Vec<(String, String)>> {
    let n = o.index;
    let power = format!("POWER{n}");
    let simple = |p: &str| Ok(vec![(power.clone(), p.to_string())]);
    match (&o.kind, call.service.as_str()) {
        (Kind::Switch | Kind::Light(_), "turn_off") => simple("OFF"),
        (Kind::Switch | Kind::Light(_), "toggle") => simple("TOGGLE"),
        (Kind::Switch, "turn_on") => simple("ON"),
        (Kind::Light(l), "turn_on") => {
            let mut out = vec![];
            let pct = match (call.f64("brightness"), call.f64("brightness_pct")) {
                (Some(b), _) => Some(b / 255.0 * 100.0),
                (None, Some(p)) => Some(p),
                _ => None,
            };
            if pct.is_some_and(|p| p <= 0.0) {
                return simple("OFF");
            }
            let pct = pct.map(|p| p.round().clamp(1.0, 100.0) as i64);
            if let Some(k) = call.f64("color_temp_kelvin").or_else(|| call.f64("kelvin")) {
                if !l.ct {
                    return Err(Error::unsupported("this light has no color temperature"));
                }
                let m = (1_000_000.0 / k.max(1.0)).round().clamp(l.mireds.0, l.mireds.1);
                out.push(("CT".to_string(), format!("{}", m as i64)));
            }
            let hs = call.data.get("hs_color").and_then(Value::as_array).filter(|a| a.len() == 2);
            let rgb = call.data.get("rgb_color").and_then(Value::as_array).filter(|a| a.len() == 3);
            if (hs.is_some() || rgb.is_some()) && !l.color {
                return Err(Error::unsupported("this light has no color"));
            }
            if let Some(hs) = hs {
                let h = hs[0].as_f64().unwrap_or(0.0).rem_euclid(360.0).round() as i64;
                let s = hs[1].as_f64().unwrap_or(0.0).round().clamp(0.0, 100.0) as i64;
                let b = pct.or_else(|| dimmer_value(l, st).map(|d| d.round() as i64)).unwrap_or(100).clamp(1, 100);
                out.push(("HSBColor".to_string(), format!("{h},{s},{b}")));
            } else if let Some(rgb) = rgb {
                let c: Vec<String> = rgb
                    .iter()
                    .map(|x| (x.as_f64().unwrap_or(0.0).round().clamp(0.0, 255.0) as i64).to_string())
                    .collect();
                out.push(("Color".to_string(), c.join(",")));
            }
            if let (Some(p), Some(d)) = (pct, &l.dimmer)
                && !(hs.is_some() && d.starts_with("Dimmer"))
            {
                out.push((d.clone(), p.to_string()));
            }
            out.push((power, "ON".to_string()));
            Ok(out)
        }
        (Kind::Cover(_), "open_cover") => Ok(vec![(format!("ShutterOpen{n}"), String::new())]),
        (Kind::Cover(_), "close_cover") => Ok(vec![(format!("ShutterClose{n}"), String::new())]),
        (Kind::Cover(_), "stop_cover") => Ok(vec![(format!("ShutterStop{n}"), String::new())]),
        (Kind::Cover(inverted), "set_cover_position") => {
            let pos = call
                .f64("position")
                .ok_or_else(|| Error::invalid("set_cover_position needs `position`"))?
                .round()
                .clamp(0.0, 100.0) as i64;
            let pos = if *inverted { 100 - pos } else { pos };
            Ok(vec![(format!("ShutterPosition{n}"), pos.to_string())])
        }
        _ => Err(call.unsupported()),
    }
}

/// A device read over HTTP: its `Status 0` answer, as if it had announced itself. Each
/// `POWER<n>` is a relay; with a `Dimmer`, the last one is the light, its channels guessed
/// from what the state carries.
pub fn from_status(s: &Value, host: &str) -> Option<Discovered> {
    let st = &s["Status"];
    let net = &s["StatusNET"];
    let sts = &s["StatusSTS"];
    let mac = text(&net["Mac"]).map(|m| clean_mac(&m)).filter(|m| m.len() == 12)?;
    let friendly: Vec<String> = st["FriendlyName"]
        .as_array()
        .map(|a| a.iter().map(|x| text(x).unwrap_or_default()).collect())
        .unwrap_or_default();
    let name = text(&st["DeviceName"])
        .filter(|n| !n.is_empty())
        .or_else(|| friendly.first().filter(|n| !n.is_empty()).cloned())
        .unwrap_or_else(|| "Tasmota".to_string());
    let mut relays = vec![];
    for k in sts.as_object().into_iter().flat_map(|o| o.keys()) {
        let n = match k.strip_prefix("POWER") {
            Some("") => 1,
            Some(n) => match n.parse::<usize>() {
                Ok(n) => n,
                Err(_) => continue,
            },
            None => continue,
        };
        if relays.len() < n {
            relays.resize(n, 1);
        }
    }
    let has = |k: &str| sts.get(k).is_some();
    let mut light_subtype = 0;
    if has("Dimmer") && !relays.is_empty() {
        light_subtype = match (has("HSBColor"), has("CT"), has("White")) {
            (true, true, _) => 5,
            (true, false, true) => 4,
            (true, false, false) => 3,
            (false, true, _) => 2,
            _ => 1,
        };
        *relays.last_mut().expect("not empty") = 2;
    }
    Some(Discovered {
        mac,
        ip: text(&net["IPAddress"]).unwrap_or_else(|| host.to_string()),
        name,
        friendly,
        hostname: text(&net["Hostname"]).unwrap_or_default(),
        model: String::new(),
        sw: text(&s["StatusFWR"]["Version"]).unwrap_or_default(),
        topic: text(&st["Topic"]).unwrap_or_default(),
        full_topic: "%prefix%/%topic%/".into(),
        prefixes: ["cmnd".into(), "stat".into(), "tele".into()],
        relays,
        light_subtype,
        linked: true,
        shutter_options: vec![],
        options: BTreeMap::new(),
        online: "Online".into(),
        offline: "Offline".into(),
        on: "ON".into(),
        off: "OFF".into(),
    })
}

/// The `/cm` command line for a (command, payload) pair: `Power1 ON`.
pub fn command_line(cmd: &str, payload: &str) -> String {
    if payload.is_empty() { cmd.to_string() } else { format!("{cmd} {payload}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bulb() -> Value {
        json!({
            "ip": "192.168.1.61", "dn": "Living Room Bulb", "fn": ["Living Room Bulb", null, null, null, null, null, null, null],
            "hn": "tasmota-1A2B3C-2876", "mac": "84F3EB1A2B3C", "md": "Generic", "ty": 0, "if": 0,
            "ofln": "Offline", "onln": "Online", "state": ["OFF", "ON", "TOGGLE", "HOLD"], "sw": "14.3.0",
            "t": "bulb_1A2B3C", "ft": "%prefix%/%topic%/", "tp": ["cmnd", "stat", "tele"],
            "rl": [2, 0, 0, 0, 0, 0, 0, 0], "swc": [-1, -1, -1, -1, -1, -1, -1, -1], "swn": [null, null, null, null, null, null, null, null],
            "btn": [0, 0, 0, 0, 0, 0, 0, 0],
            "so": { "4": 0, "11": 0, "13": 0, "17": 0, "20": 0, "30": 0, "68": 0, "73": 0, "82": 0, "114": 0, "117": 0 },
            "lk": 1, "lt_st": 5, "bat": 0, "dslp": 0, "sho": [], "sht": [], "ver": 1
        })
    }

    fn call(service: &str, data: Value) -> ServiceCall {
        ServiceCall {
            domain: "light".into(),
            service: service.into(),
            entity_ids: vec![],
            data,
            context_id: String::new(),
            user_id: None,
            return_response: false,
        }
    }

    #[test]
    fn reads_a_discovery_config() {
        let d = parse_config(&bulb()).unwrap();
        assert_eq!(d.mac, "84F3EB1A2B3C");
        assert_eq!((d.name.as_str(), d.model.as_str(), d.sw.as_str()), ("Living Room Bulb", "Generic", "14.3.0"));
        assert_eq!(d.friendly[0], "Living Room Bulb");
        assert_eq!(d.friendly[1], "");
        assert_eq!((d.relays[0], d.light_subtype, d.linked), (2, 5, true));
        assert_eq!((d.online.as_str(), d.offline.as_str(), d.on.as_str()), ("Online", "Offline", "ON"));
        assert_eq!(d.so("30"), 0);
        assert_eq!(mac_colons(&d.mac), "84:f3:eb:1a:2b:3c");
        // Missing fields get Tasmota's defaults; no topic or MAC means nothing to talk to.
        let bare = parse_config(&json!({ "t": "plug", "mac": "aa:bb:cc:dd:ee:ff", "rl": [1] })).unwrap();
        assert_eq!((bare.name.as_str(), bare.mac.as_str()), ("plug", "AABBCCDDEEFF"));
        assert_eq!(bare.topic(CMND, "POWER1"), "cmnd/plug/POWER1");
        assert_eq!((bare.online.as_str(), bare.off.as_str()), ("Online", "OFF"));
        assert!(parse_config(&json!({ "mac": "AABBCCDDEEFF" })).is_none());
        assert!(parse_config(&json!({ "t": "x" })).is_none());
    }

    #[test]
    fn builds_topics_from_the_full_topic() {
        let mut d = parse_config(&bulb()).unwrap();
        assert_eq!(d.topic(CMND, "POWER1"), "cmnd/bulb_1A2B3C/POWER1");
        assert_eq!(d.topic(STAT, "RESULT"), "stat/bulb_1A2B3C/RESULT");
        assert_eq!(d.topic(TELE, "LWT"), "tele/bulb_1A2B3C/LWT");
        d.full_topic = "home/%topic%/%prefix%/".into();
        assert_eq!(d.topic(TELE, "SENSOR"), "home/bulb_1A2B3C/tele/SENSOR");
        d.full_topic = "tasmota/%hostname%/%id%/%prefix%".into();
        assert_eq!(d.topic(STAT, "+"), "tasmota/tasmota-1A2B3C-2876/1A2B3C/stat/+");
        d.full_topic = "devices/%topic%/".into();
        assert_eq!(d.topic(CMND, "Dimmer"), "cmnd/devices/bulb_1A2B3C/Dimmer");
        d.full_topic = "%prefix%/%topic%/".into();
        d.prefixes = ["c".into(), "s".into(), "t".into()];
        assert_eq!(d.topic(CMND, "STATE"), "c/bulb_1A2B3C/STATE");
    }

    #[test]
    fn maps_relays_and_light_types_to_entities() {
        let d = parse_config(&bulb()).unwrap();
        let o = outputs(&d);
        assert_eq!(o.len(), 1);
        assert_eq!((o[0].key.as_str(), o[0].index, o[0].name.as_str()), ("light_1", 1, "Living Room Bulb"));
        let Kind::Light(l) = &o[0].kind else { panic!("{o:?}") };
        assert_eq!(l.modes, vec!["color_temp", "hs"]);
        assert_eq!(l.dimmer.as_deref(), Some("Dimmer"));

        let subtype = |st: u64| {
            let mut c = bulb();
            c["lt_st"] = json!(st);
            match &outputs(&parse_config(&c).unwrap())[0].kind {
                Kind::Light(l) => l.modes.clone(),
                k => panic!("{k:?}"),
            }
        };
        assert_eq!(subtype(0), vec!["onoff"]);
        assert_eq!(subtype(1), vec!["brightness"]);
        assert_eq!(subtype(2), vec!["color_temp"]);
        assert_eq!(subtype(3), vec!["hs"]);
        assert_eq!(subtype(4), vec!["hs"]);

        // RGB and white split (SetOption37 128): two lights, Dimmer1 and Dimmer2.
        let mut c = bulb();
        c["lk"] = json!(0);
        c["rl"] = json!([2, 2, 0, 0]);
        let o = outputs(&parse_config(&c).unwrap());
        let modes: Vec<_> = o
            .iter()
            .map(|o| match &o.kind {
                Kind::Light(l) => (l.modes.clone(), l.dimmer.clone().unwrap()),
                k => panic!("{k:?}"),
            })
            .collect();
        assert_eq!(modes, vec![(vec!["hs"], "Dimmer1".into()), (vec!["color_temp"], "Dimmer2".into())]);

        // A two-gang switch with a dual shutter (four shutter relays, the second inverted).
        let plug = json!({ "t": "hall", "mac": "AABBCCDDEEFF", "dn": "Hall", "fn": ["Hall Light", null, null, null, null, null],
                           "rl": [1, 1, 3, 3, 3, 3], "sho": [0, 1, 0, 0], "lt_st": 0 });
        let o = outputs(&parse_config(&plug).unwrap());
        let summary: Vec<_> = o.iter().map(|o| (o.key.as_str(), o.kind.clone(), o.index, o.name.as_str())).collect();
        assert_eq!(
            summary,
            vec![
                ("relay_1", Kind::Switch, 1, "Hall Light"),
                ("relay_2", Kind::Switch, 2, "Hall 2"),
                ("shutter_1", Kind::Cover(false), 1, "Hall Shutter 1"),
                ("shutter_2", Kind::Cover(true), 2, "Hall Shutter 2"),
            ]
        );
        // SetOption30: relays show as lights.
        let mut p = plug.clone();
        p["so"] = json!({ "30": 1 });
        p["rl"] = json!([1]);
        assert!(matches!(&outputs(&parse_config(&p).unwrap())[0].kind, Kind::Light(l) if l.modes == vec!["onoff"]));
    }

    #[test]
    fn reads_sensor_payloads() {
        let sn = json!({
            "Time": "2026-12-09T10:00:00",
            "ENERGY": { "TotalStartTime": "2026-01-01T00:00:00", "Total": 12.345, "Yesterday": 0.5, "Today": 0.123,
                        "Power": 52, "ApparentPower": 60, "ReactivePower": 30, "Factor": 0.87, "Voltage": 231, "Current": 0.226 },
            "AM2301": { "Temperature": 21.4, "Humidity": 48.2, "DewPoint": 10.1 },
            "BME280": { "Temperature": 70.2, "Humidity": 40, "Pressure": 1013.2 },
            "TempUnit": "F", "PressureUnit": "hPa"
        });
        let r = readings(&sn);
        let get = |k: &str| r.iter().find(|x| x.key == k).unwrap_or_else(|| panic!("{k} in {r:?}"));
        let p = get("ENERGY-Power");
        assert_eq!(
            (p.name.as_str(), p.value, p.unit.as_str(), p.class, p.diagnostic),
            ("Power", 52.0, "W", "power", false)
        );
        let t = get("ENERGY-Total");
        assert_eq!((t.name.as_str(), t.unit.as_str(), t.state_class), ("Energy", "kWh", "total_increasing"));
        assert_eq!(number(t.value), "12.345");
        assert!(get("ENERGY-Voltage").diagnostic);
        let temp = get("AM2301-Temperature");
        assert_eq!((temp.name.as_str(), temp.unit.as_str(), temp.class), ("AM2301 Temperature", "°F", "temperature"));
        assert_eq!(get("AM2301-Humidity").unit, "%");
        assert_eq!(get("BME280-Pressure").unit, "hPa");
        assert!(!r.iter().any(|x| x.key.contains("TotalStartTime")));

        // Two-channel energy monitors report arrays.
        let r = readings(&json!({ "ENERGY": { "Power": [10.5, 0], "Total": 3.2 } }));
        let keys: Vec<_> = r.iter().map(|x| (x.key.as_str(), x.name.as_str(), x.value)).collect();
        assert_eq!(
            keys,
            vec![
                ("ENERGY-Power-1", "Power 1", 10.5),
                ("ENERGY-Power-2", "Power 2", 0.0),
                ("ENERGY-Total", "Energy", 3.2)
            ]
        );
        assert_eq!(readings(&json!({ "TempUnit": "C" })), vec![]);
        assert_eq!(number(230.0), "230");
        assert_eq!(number(0.1), "0.1");
    }

    #[test]
    fn reads_power_light_and_shutter_state() {
        let mut st = Map::new();
        assert!(merge_state(
            &mut st,
            &json!({ "POWER": "ON", "Dimmer": 40, "Color": "FF8000", "HSBColor": "30,100,40", "White": 0, "CT": 250, "Uptime": "1T" })
        ));
        assert!(!st.contains_key("Uptime"));
        assert_eq!(power(&st, 1, "ON", "OFF"), Some(true));
        assert!(merge_state(&mut st, &json!({ "POWER1": "OFF", "POWER2": "ON" })));
        assert_eq!(
            (power(&st, 1, "ON", "OFF"), power(&st, 2, "ON", "OFF"), power(&st, 3, "ON", "OFF")),
            (Some(false), Some(true), None)
        );
        assert!(!merge_state(&mut st, &json!({ "Wifi": { "RSSI": 80 } })));
        // Own state texts.
        assert_eq!(power_text("an", "an", "aus"), Some(true));
        assert_eq!(power_text("aus", "an", "aus"), Some(false));
        assert_eq!(power_text("HOLD", "ON", "OFF"), None);

        let d = parse_config(&bulb()).unwrap();
        let Kind::Light(l) = &outputs(&d)[0].kind else { panic!() };
        st.insert("POWER1".into(), json!("ON"));
        let (s, a) = light_state(l, power(&st, 1, "ON", "OFF"), &st);
        assert_eq!((s, a["color_mode"].clone(), a["brightness"].clone()), ("on", json!("hs"), json!(102)));
        assert_eq!(a["hs_color"], json!([30.0, 100.0]));
        assert_eq!(
            (a["min_color_temp_kelvin"].clone(), a["max_color_temp_kelvin"].clone()),
            (json!(2000), json!(6536))
        );
        merge_state(&mut st, &json!({ "White": 60, "HSBColor": "0,0,60", "CT": 370 }));
        let (_, a) = light_state(l, Some(true), &st);
        assert_eq!((a["color_mode"].clone(), a["color_temp_kelvin"].clone()), (json!("color_temp"), json!(2703)));
        assert_eq!(light_state(l, Some(false), &st).0, "off");
        assert_eq!(light_state(l, None, &st).0, "unknown");

        merge_state(&mut st, &json!({ "Shutter1": { "Position": 30, "Direction": 0, "Target": 30 } }));
        assert_eq!(cover_state(&st, 1, false), ("open", Some(30)));
        assert_eq!(cover_state(&st, 1, true), ("open", Some(70)));
        merge_state(
            &mut st,
            &json!({ "Shutter1": { "Position": 0, "Direction": 0 }, "Shutter2": { "Position": 50, "Direction": -1 } }),
        );
        assert_eq!(cover_state(&st, 1, false), ("closed", Some(0)));
        assert_eq!(cover_state(&st, 2, false), ("closing", Some(50)));
        assert_eq!(cover_state(&st, 2, true), ("opening", Some(50)));
        assert_eq!(cover_state(&st, 3, false), ("unknown", None));
    }

    #[test]
    fn commands_for_each_output() {
        let st = Map::new();
        let relay = Output { key: "relay_2".into(), kind: Kind::Switch, index: 2, name: "x".into() };
        assert_eq!(commands(&relay, &call("turn_on", json!({})), &st).unwrap(), vec![("POWER2".into(), "ON".into())]);
        assert_eq!(
            commands(&relay, &call("toggle", json!({})), &st).unwrap(),
            vec![("POWER2".into(), "TOGGLE".into())]
        );

        let d = parse_config(&bulb()).unwrap();
        let light = outputs(&d).remove(0);
        let c =
            commands(&light, &call("turn_on", json!({ "brightness": 128, "color_temp_kelvin": 2700 })), &st).unwrap();
        let want: Vec<(String, String)> =
            vec![("CT".into(), "370".into()), ("Dimmer".into(), "50".into()), ("POWER1".into(), "ON".into())];
        assert_eq!(c, want);
        let c =
            commands(&light, &call("turn_on", json!({ "hs_color": [120, 80], "brightness_pct": 30 })), &st).unwrap();
        assert_eq!(c, vec![("HSBColor".into(), "120,80,30".into()), ("POWER1".into(), "ON".into())]);
        let c = commands(&light, &call("turn_on", json!({ "rgb_color": [255, 0, 10] })), &st).unwrap();
        assert_eq!(c, vec![("Color".into(), "255,0,10".into()), ("POWER1".into(), "ON".into())]);
        assert_eq!(commands(&light, &call("turn_on", json!({ "brightness": 0 })), &st).unwrap()[0].1, "OFF");

        let mut dimmer = bulb();
        dimmer["lt_st"] = json!(1);
        let dimmer = outputs(&parse_config(&dimmer).unwrap()).remove(0);
        assert!(commands(&dimmer, &call("turn_on", json!({ "hs_color": [1, 2] })), &st).is_err());

        let cover = Output { key: "shutter_1".into(), kind: Kind::Cover(true), index: 1, name: "x".into() };
        assert_eq!(
            commands(&cover, &call("open_cover", json!({})), &st).unwrap(),
            vec![("ShutterOpen1".into(), String::new())]
        );
        assert_eq!(
            commands(&cover, &call("set_cover_position", json!({ "position": 25 })), &st).unwrap(),
            vec![("ShutterPosition1".into(), "75".into())]
        );
        assert!(commands(&cover, &call("turn_on", json!({})), &st).is_err());
        assert_eq!(command_line("Power1", "ON"), "Power1 ON");
        assert_eq!(command_line("ShutterStop1", ""), "ShutterStop1");
    }

    #[test]
    fn reads_an_http_status() {
        let s = json!({
            "Status": { "Module": 0, "DeviceName": "Garage Plug", "FriendlyName": ["Garage Plug"], "Topic": "garage", "Power": "1" },
            "StatusFWR": { "Version": "14.3.0(release-tasmota)" },
            "StatusNET": { "Hostname": "garage-1234", "IPAddress": "192.168.1.77", "Mac": "AA:BB:CC:00:11:22" },
            "StatusSNS": { "ENERGY": { "Power": 5 } },
            "StatusSTS": { "POWER": "ON", "Wifi": { "RSSI": 70 } }
        });
        let d = from_status(&s, "192.168.1.77").unwrap();
        assert_eq!((d.mac.as_str(), d.name.as_str(), d.relays.clone()), ("AABBCC001122", "Garage Plug", vec![1]));
        assert_eq!(outputs(&d)[0].kind, Kind::Switch);
        let mut bulb = s.clone();
        bulb["StatusSTS"] = json!({ "POWER": "ON", "Dimmer": 30, "HSBColor": "0,0,30", "CT": 300 });
        let d = from_status(&bulb, "x").unwrap();
        assert_eq!((d.relays.clone(), d.light_subtype), (vec![2], 5));
        assert!(from_status(&json!({ "Status": {} }), "x").is_none());
    }
}
