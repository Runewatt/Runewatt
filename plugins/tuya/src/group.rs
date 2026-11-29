//! Data points that together are one thing: a light, a fan, a cover or a thermostat. Tuya
//! names its data points with standard codes in the thing model, and these are the ones
//! that group:
//!
//! - **light**: `switch_led` with `bright_value`, `temp_value` and `colour_data` (or their
//!   `_v2` forms, which run to 1000) and `work_mode` (`white` or `colour`). Dimmers number
//!   them: `switch_led_1`, `bright_value_1`.
//! - **cover**: `control` (`open`, `close`, `stop`) with `percent_control` (where to go) and
//!   `percent_state` (where it is). Curtain switches number them: `control_2`.
//! - **fan** (categories `fs`, `fsd`, `fskg`, or a `fan_switch`): `switch` or `fan_switch`
//!   with `fan_speed_percent` or `fan_speed` (a number of steps or a list), `fan_direction`,
//!   `switch_horizontal` (oscillation) and `mode` (presets: sleep, nature).
//! - **climate**: `temp_set` with `switch`, `temp_current`, `mode`, `fan_speed_enum`,
//!   `work_state`, `humidity_current` and `temp_unit_convert`. A `mode` with `cold`, `hot`,
//!   `wet` or `wind` among its choices is the HVAC mode; any other `mode` (`auto`, `manual`,
//!   `eco`) is a preset, and the device heats (cools for air conditioners, category `kt`).
//!
//! Every other data point stays an entity of its own.

use crate::cloud::{Prop, Spec};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json::{self, Map};
use std::collections::{BTreeMap, BTreeSet};

/// The color temperatures `temp_value` runs between, warmest at its minimum.
pub const WARMEST: f64 = 2700.0;
pub const COOLEST: f64 = 6500.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Is {
    Light,
    Fan,
    Cover,
    Climate,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub is: Is,
    /// Its entity's key next to the DP numbers: `light`, `light_2`, `cover`, `fan`, `climate`.
    pub key: String,
    /// Role (`switch`, `bright`, `position` ...) → DP number.
    pub dps: BTreeMap<&'static str, String>,
    /// A cover whose position runs the other way: 100 is closed.
    pub inverted: bool,
    /// What a thermostat without an HVAC mode does: `heat`, or `cool` for air conditioners.
    pub base: &'static str,
}

pub type Dps = BTreeMap<String, Value>;
pub type Props = BTreeMap<String, Prop>;

impl Group {
    pub fn domain(&self) -> &'static str {
        match self.is {
            Is::Light => "light",
            Is::Fan => "fan",
            Is::Cover => "cover",
            Is::Climate => "climate",
        }
    }

    pub fn dp(&self, role: &str) -> Option<&str> {
        self.dps.get(role).map(String::as_str)
    }

    pub fn holds(&self, dp: &str) -> bool {
        self.dps.values().any(|d| d == dp)
    }

    /// The number after the code, for dimmers and curtain switches with several channels.
    pub fn channel(&self) -> Option<&str> {
        self.key.split_once('_').map(|(_, n)| n)
    }

    pub fn features(&self, props: &Props) -> u32 {
        let has = |r| self.dps.contains_key(r);
        let opts = |r| options(self.dp(r).and_then(|d| props.get(d)));
        match self.is {
            Is::Light => 0,
            Is::Cover => {
                1 | 2
                    | if has("position") { 4 } else { 0 }
                    | if opts("control").iter().any(|o| o.eq_ignore_ascii_case("stop")) { 8 } else { 0 }
            }
            Is::Fan => {
                (if has("speed") { 1 } else { 0 })
                    | if has("oscillate") { 2 } else { 0 }
                    | if has("direction") { 4 } else { 0 }
                    | if has("preset") { 8 } else { 0 }
                    | if has("switch") { 16 | 32 } else { 0 }
            }
            Is::Climate => {
                1 | if has("fan") { 8 } else { 0 }
                    | if has("mode") && !hvacish(&opts("mode")) { 16 } else { 0 }
                    | if has("switch") { 128 | 256 } else { 0 }
            }
        }
    }
}

fn options(p: Option<&Prop>) -> Vec<String> {
    match p.map(|p| &p.spec) {
        Some(Spec::Enum { options }) => options.clone(),
        _ => vec![],
    }
}

fn bool_w(p: &Prop) -> bool {
    p.writable && p.spec == Spec::Bool
}
fn value(p: &Prop) -> bool {
    matches!(p.spec, Spec::Value { .. })
}
fn value_w(p: &Prop) -> bool {
    p.writable && value(p)
}
fn enum_any(p: &Prop) -> bool {
    matches!(p.spec, Spec::Enum { .. })
}
fn enum_w(p: &Prop) -> bool {
    p.writable && enum_any(p)
}
fn speed(p: &Prop) -> bool {
    p.writable && (value(p) || enum_any(p))
}
fn text(p: &Prop) -> bool {
    p.writable && p.spec == Spec::Text
}
fn opens(p: &Prop) -> bool {
    let o = options(Some(p));
    let has = |w: &str| o.iter().any(|x| x.eq_ignore_ascii_case(w));
    p.writable && has("open") && has("close")
}

struct Picker<'a> {
    by: BTreeMap<&'a str, &'a String>,
    props: &'a Props,
    used: BTreeSet<String>,
}

impl Picker<'_> {
    /// The first of `codes` the model has, of the right kind and not in a group already.
    fn pick(&mut self, codes: &[String], ok: fn(&Prop) -> bool) -> Option<String> {
        for c in codes {
            if let Some(dp) = self.by.get(c.as_str())
                && !self.used.contains(*dp)
                && ok(&self.props[*dp])
            {
                self.used.insert((*dp).clone());
                return Some((*dp).clone());
            }
        }
        None
    }
}

/// A role, the codes that may fill it (first found wins) and what kind they must be.
type Role = (&'static str, &'static [&'static str], fn(&Prop) -> bool);

fn codes(c: &[&str], sfx: &str) -> Vec<String> {
    c.iter().map(|c| format!("{c}{sfx}")).collect()
}

/// The groups in a thing model.
pub fn find(category: &str, props: &Props, inverted: bool) -> Vec<Group> {
    let by = props.iter().map(|(dp, p)| (p.code.as_str(), dp)).collect();
    let mut p = Picker { by, props, used: BTreeSet::new() };
    let mut out = vec![];
    let group = |is, key: String, dps| Group { is, key, dps, inverted, base: "heat" };
    for sfx in ["", "_1", "_2", "_3", "_4"] {
        let Some(sw) = p.pick(&codes(&["switch_led"], sfx), bool_w) else { continue };
        let mut dps = BTreeMap::from([("switch", sw)]);
        let roles: [Role; 4] = [
            ("bright", &["bright_value_v2", "bright_value"], value_w),
            ("temp", &["temp_value_v2", "temp_value"], value_w),
            ("color", &["colour_data_v2", "colour_data"], text),
            ("mode", &["work_mode"], enum_w),
        ];
        for (role, c, ok) in roles {
            if let Some(dp) = p.pick(&codes(c, sfx), ok) {
                dps.insert(role, dp);
            }
        }
        out.push(group(Is::Light, format!("light{sfx}"), dps));
    }
    for sfx in ["", "_1", "_2", "_3"] {
        let Some(c) = p.pick(&codes(&["control"], sfx), opens) else { continue };
        let mut dps = BTreeMap::from([("control", c)]);
        if let Some(dp) = p.pick(&codes(&["percent_control"], sfx), value_w) {
            dps.insert("position", dp);
        }
        if let Some(dp) = p.pick(&codes(&["percent_state"], sfx), value) {
            dps.insert("state", dp);
        }
        out.push(group(Is::Cover, format!("cover{sfx}"), dps));
    }
    let fanish = matches!(category, "fs" | "fsd" | "fskg");
    let one = |c: &str| vec![c.to_string()];
    let mut sw = p.pick(&one("fan_switch"), bool_w);
    if sw.is_none() && fanish {
        sw = p.pick(&codes(&["switch_fan", "switch"], ""), bool_w);
    }
    if sw.is_some() || fanish {
        let mut dps = BTreeMap::new();
        if let Some(s) = sw {
            dps.insert("switch", s);
        }
        if let Some(dp) = p.pick(&codes(&["fan_speed_percent", "fan_speed", "fan_speed_enum"], ""), speed) {
            dps.insert("speed", dp);
        }
        if !dps.is_empty() {
            if let Some(dp) = p.pick(&one("fan_direction"), enum_w) {
                dps.insert("direction", dp);
            }
            if let Some(dp) = p.pick(&one("switch_horizontal"), bool_w) {
                dps.insert("oscillate", dp);
            }
            if fanish && let Some(dp) = p.pick(&one("mode"), enum_w) {
                dps.insert("preset", dp);
            }
            out.push(group(Is::Fan, "fan".into(), dps));
        }
    }
    if let Some(t) = p.pick(&one("temp_set"), value_w) {
        let mut dps = BTreeMap::from([("target", t)]);
        let roles: [Role; 6] = [
            ("switch", &["switch"], bool_w),
            ("current", &["temp_current"], value),
            ("mode", &["mode"], enum_w),
            ("fan", &["fan_speed_enum", "windspeed"], enum_w),
            ("unit", &["temp_unit_convert", "c_f"], enum_any),
            ("action", &["work_state"], enum_any),
        ];
        for (role, c, ok) in roles {
            if let Some(dp) = p.pick(&codes(c, ""), ok) {
                dps.insert(role, dp);
            }
        }
        if let Some(dp) = p.pick(&one("humidity_current"), value) {
            dps.insert("humidity", dp);
        }
        let mut g = group(Is::Climate, "climate".into(), dps);
        if matches!(category, "kt" | "ktkzq") {
            g.base = "cool";
        }
        out.push(g);
    }
    out
}

/// A group with the device's model and last values, for reading and writing it.
pub struct View<'a> {
    pub g: &'a Group,
    pub props: &'a Props,
    pub dps: &'a Dps,
}

impl View<'_> {
    fn prop(&self, role: &str) -> Option<&Prop> {
        self.g.dp(role).and_then(|d| self.props.get(d))
    }
    fn raw(&self, role: &str) -> Option<&Value> {
        self.g.dp(role).and_then(|d| self.dps.get(d))
    }
    fn on(&self, role: &str) -> Option<bool> {
        self.raw(role).and_then(Value::as_bool)
    }
    fn text(&self, role: &str) -> Option<&str> {
        self.raw(role).and_then(Value::as_str)
    }
    fn options(&self, role: &str) -> Vec<String> {
        options(self.prop(role))
    }
    /// (min, max, step, scale) as the device counts.
    fn range(&self, role: &str) -> Option<(f64, f64, f64, u32)> {
        match self.prop(role).map(|p| &p.spec) {
            Some(Spec::Value { min, max, step, scale, .. }) => Some((*min, *max, *step, *scale)),
            _ => None,
        }
    }
    /// The value with its scale applied: 215 with scale 1 is 21.5.
    fn num(&self, role: &str) -> Option<f64> {
        let x = self.raw(role)?.as_f64()?;
        Some(crate::scaled(x, self.range(role).map_or(0, |r| r.3)))
    }
    /// Where the value sits in its range, 0 to 1.
    fn frac(&self, role: &str) -> Option<f64> {
        let x = self.raw(role)?.as_f64()?;
        let (min, max, ..) = self.range(role)?;
        Some(if max > min { ((x - min) / (max - min)).clamp(0.0, 1.0) } else { 1.0 })
    }
    /// The device's value at `f` (0 to 1) of the range.
    fn at(&self, role: &str, f: f64) -> Value {
        let (min, max, ..) = self.range(role).unwrap_or((0.0, 100.0, 1.0, 0));
        json!((min + f.clamp(0.0, 1.0) * (max - min)).round().clamp(min, max) as i64)
    }
    /// The device's value for `x` in its own units (21.5 °C → 215).
    fn scaled_value(&self, role: &str, x: f64) -> Value {
        let (min, max, _, scale) = self.range(role).unwrap_or((f64::MIN, f64::MAX, 1.0, 0));
        json!((x * 10f64.powi(scale as i32)).round().clamp(min, max) as i64)
    }
    /// The one of the role's choices `want` names, in the device's own spelling.
    fn option(&self, role: &str, want: &str) -> Result<String> {
        let o = self.options(role);
        o.iter()
            .find(|x| x.eq_ignore_ascii_case(want))
            .cloned()
            .ok_or_else(|| Error::invalid(format!("\"{want}\" isn't one of {}", o.join(", "))))
    }
    /// Speed steps: how many, and which one the value is (from 0).
    fn steps(&self, role: &str) -> Option<(usize, Option<usize>)> {
        let p = self.prop(role)?;
        let v = self.raw(role);
        Some(match &p.spec {
            Spec::Value { min, max, step, .. } => {
                let n = ((max - min) / step.max(1.0)).round() as usize + 1;
                let i = v
                    .and_then(Value::as_f64)
                    .map(|x| (((x - min) / step.max(1.0)).round().max(0.0) as usize).min(n - 1));
                (n, i)
            }
            Spec::Enum { options } => {
                let i = v.and_then(Value::as_str).and_then(|s| options.iter().position(|o| o == s));
                (options.len().max(1), i)
            }
            _ => return None,
        })
    }
    /// The device's value for speed step `i` (from 0).
    fn step_value(&self, role: &str, i: usize) -> Option<Value> {
        Some(match &self.prop(role)?.spec {
            Spec::Value { min, step, .. } => json!((min + i as f64 * step.max(1.0)) as i64),
            Spec::Enum { options } => json!(options.get(i)?),
            _ => return None,
        })
    }
}

/// An HVAC mode for a Tuya `mode` choice.
fn hvac(m: &str) -> Option<&'static str> {
    Some(match m.to_ascii_lowercase().as_str() {
        "cold" | "cool" | "cooling" => "cool",
        "hot" | "heat" | "heating" => "heat",
        "wet" | "dry" | "dehumidification" | "dehumidify" => "dry",
        "wind" | "fan" | "fan_only" | "ventilation" => "fan_only",
        "auto" | "heat_cool" => "heat_cool",
        _ => return None,
    })
}

/// A `mode` that picks heating, cooling and so on, rather than a schedule or a preset.
fn hvacish(options: &[String]) -> bool {
    options.iter().any(|o| matches!(hvac(o), Some("cool" | "heat" | "dry" | "fan_only")))
}

fn action(s: &str) -> Option<&'static str> {
    Some(match s.to_ascii_lowercase().as_str() {
        "heating" | "warming" | "heat" | "hot" => "heating",
        "cooling" | "cold" | "cool" => "cooling",
        "idle" | "standby" | "stop" | "no_heating" | "balance" => "idle",
        "drying" | "wet" | "dehumidify" => "drying",
        "wind" | "fan" => "fan",
        _ => return None,
    })
}

/// sRGB 0-255 → (hue 0-360, saturation 0-1, value 0-1).
pub fn rgb_to_hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

/// (hue 0-360, saturation 0-1, value 0-1) → sRGB 0-255.
pub fn hsv_to_rgb(h: f64, s: f64, v: f64) -> (u8, u8, u8) {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match (h.rem_euclid(360.0) / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let q = |a: f64| ((a + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (q(r), q(g), q(b))
}

/// (hue 0-360, saturation 0-1, value 0-1) from a `colour_data` value: JSON (`{"h":0,
/// "s":1000,"v":1000}`, to 1000 for `_v2` and to 255 before), twelve hex digits (`hhhh
/// ssss vvvv`, to 1000) or fourteen (`rrggbb0hhhssvv`, to 255).
pub fn color_read(v: &str, v2: bool) -> Option<(f64, f64, f64)> {
    let t = v.trim();
    if t.starts_with('{') {
        let j: Value = serde_json::from_str(t).ok()?;
        let full = if v2 { 1000.0 } else { 255.0 };
        return Some((j["h"].as_f64()?, j["s"].as_f64()? / full, j["v"].as_f64()? / full));
    }
    let h = |a: usize, b: usize| -> Option<f64> { u32::from_str_radix(t.get(a..b)?, 16).ok().map(f64::from) };
    match t.len() {
        12 => Some((h(0, 4)?, h(4, 8)? / 1000.0, h(8, 12)? / 1000.0)),
        14 => Some((h(6, 10)?, h(10, 12)? / 255.0, h(12, 14)? / 255.0)),
        _ => None,
    }
}

/// A `colour_data` value in the form the device sent last (or its code's usual one).
pub fn color_write(h: f64, s: f64, v: f64, last: Option<&str>, v2: bool) -> String {
    let h = h.rem_euclid(360.0).round() as u32;
    let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let last = last.map(str::trim).unwrap_or("");
    let json_form =
        |full: f64| json!({ "h": h, "s": (s * full).round() as u32, "v": (v * full).round() as u32 }).to_string();
    match last.len() {
        _ if last.starts_with('{') => json_form(if v2 { 1000.0 } else { 255.0 }),
        12 => format!("{h:04x}{:04x}{:04x}", (s * 1000.0).round() as u32, (v * 1000.0).round() as u32),
        14 => hex14(h, s, v),
        _ if v2 => json_form(1000.0),
        _ => hex14(h, s, v),
    }
}

fn hex14(h: u32, s: f64, v: f64) -> String {
    let (r, g, b) = hsv_to_rgb(h as f64, s, v);
    format!("{r:02x}{g:02x}{b:02x}{h:04x}{:02x}{:02x}", (s * 255.0).round() as u32, (v * 255.0).round() as u32)
}

fn onoff(on: bool) -> String {
    (if on { "on" } else { "off" }).to_string()
}

impl View<'_> {
    fn color(&self) -> Option<(f64, f64, f64)> {
        let v2 = self.prop("color").is_some_and(|p| p.code.contains("v2"));
        color_read(self.text("color")?, v2)
    }

    fn color_value(&self, h: f64, s: f64, v: f64) -> Value {
        let v2 = self.prop("color").is_some_and(|p| p.code.contains("v2"));
        json!(color_write(h, s, v, self.text("color"), v2))
    }

    fn in_color(&self) -> bool {
        match self.text("mode") {
            Some(m) => m == "colour",
            None => self.g.dps.contains_key("color") && !self.g.dps.contains_key("temp"),
        }
    }

    /// The entity's state and attributes.
    pub fn state(&self) -> (String, Value) {
        let (state, attrs) = match self.g.is {
            Is::Light => self.light(),
            Is::Fan => self.fan(),
            Is::Cover => self.cover(),
            Is::Climate => self.climate(),
        };
        let known = self.g.dps.values().any(|d| self.dps.contains_key(d));
        (if known { state } else { "unknown".into() }, attrs)
    }

    fn light(&self) -> (String, Value) {
        let has = |r| self.g.dps.contains_key(r);
        let mut modes = vec![];
        if has("color") {
            modes.push("hs");
        }
        if has("temp") {
            modes.push("color_temp");
        }
        if modes.is_empty() {
            modes.push(if has("bright") { "brightness" } else { "onoff" });
        }
        let mut a = json!({ "supported_color_modes": modes });
        if has("temp") {
            a["min_color_temp_kelvin"] = json!(WARMEST);
            a["max_color_temp_kelvin"] = json!(COOLEST);
        }
        let on = self.on("switch").unwrap_or(false);
        if !on {
            return (onoff(false), a);
        }
        let color = self.color().filter(|_| self.in_color());
        if let Some((h, s, v)) = color {
            a["color_mode"] = json!("hs");
            a["hs_color"] = json!([h.round(), (s * 100.0).round()]);
            a["brightness"] = json!((v * 255.0).round().clamp(1.0, 255.0) as u8);
            return (onoff(true), a);
        }
        a["color_mode"] = json!(modes.last().copied().unwrap_or("onoff"));
        if modes == ["hs"] {
            a["hs_color"] = json!([0, 0]);
        }
        if let Some(f) = self.frac("bright") {
            a["brightness"] = json!((f * 255.0).round().clamp(1.0, 255.0) as u8);
        }
        if let Some(f) = self.frac("temp") {
            a["color_temp_kelvin"] = json!((WARMEST + f * (COOLEST - WARMEST)).round() as u32);
        }
        (onoff(true), a)
    }

    fn fan(&self) -> (String, Value) {
        let mut a = json!({});
        let steps = self.steps("speed");
        let on = self.on("switch").unwrap_or(true);
        let pct = |n: usize, i: usize| ((i + 1) as f64 / n as f64 * 100.0).round();
        a["percentage"] = json!(match (on, steps) {
            (false, _) => 0.0,
            (true, Some((n, Some(i)))) => pct(n, i),
            (true, _) => 100.0,
        });
        if let Some((n, _)) = steps {
            a["percentage_step"] = json!((100.0 / n as f64 * 100.0).round() / 100.0);
        }
        if let Some(o) = self.on("oscillate") {
            a["oscillating"] = json!(o);
        }
        if let Some(d) = self.text("direction") {
            a["direction"] = json!(d);
        }
        if self.g.dps.contains_key("preset") {
            a["preset_modes"] = json!(self.options("preset"));
            a["preset_mode"] = json!(self.text("preset"));
        }
        (onoff(on), a)
    }

    /// Open, from 0 (closed) to 100.
    fn position(&self) -> Option<f64> {
        let f = self.frac("state").or(self.frac("position"))?;
        let p = (f * 100.0).round();
        Some(if self.g.inverted { 100.0 - p } else { p })
    }

    fn cover(&self) -> (String, Value) {
        let mut a = json!({});
        let pos = self.position();
        if let Some(p) = pos {
            a["current_position"] = json!(p as u32);
        }
        let state = match (pos, self.text("control")) {
            (Some(p), _) => (if p > 0.0 { "open" } else { "closed" }).to_string(),
            (None, Some("close")) => "closed".into(),
            (None, Some(_)) => "open".into(),
            (None, None) => "unknown".into(),
        };
        (state, a)
    }

    fn unit(&self) -> &'static str {
        if self.text("unit").is_some_and(|u| u.eq_ignore_ascii_case("f")) {
            return "°F";
        }
        match self.prop("target").map(|p| &p.spec) {
            Some(Spec::Value { unit, .. }) if crate::unit_of(unit) == "°F" => "°F",
            _ => "°C",
        }
    }

    fn hvac_modes(&self) -> Vec<&'static str> {
        let mut m = vec![];
        if self.g.dps.contains_key("switch") {
            m.push("off");
        }
        let o = self.options("mode");
        if hvacish(&o) {
            for x in o.iter().filter_map(|o| hvac(o)) {
                if !m.contains(&x) {
                    m.push(x);
                }
            }
        } else {
            m.push(self.g.base);
        }
        m
    }

    fn climate(&self) -> (String, Value) {
        let (min, max, step, scale) = self.range("target").unwrap_or((5.0, 35.0, 1.0, 0));
        let mut a = json!({
            "hvac_modes": self.hvac_modes(),
            "min_temp": crate::scaled(min, scale),
            "max_temp": crate::scaled(max, scale),
            "target_temp_step": crate::scaled(step, scale),
            "temperature_unit": self.unit(),
        });
        if let Some(t) = self.num("target") {
            a["temperature"] = json!(t);
        }
        if let Some(t) = self.num("current") {
            a["current_temperature"] = json!(t);
        }
        if let Some(h) = self.num("humidity") {
            a["current_humidity"] = json!(h);
        }
        let hv = hvacish(&self.options("mode"));
        if self.g.dps.contains_key("mode") && !hv {
            a["preset_modes"] = json!(self.options("mode"));
            a["preset_mode"] = json!(self.text("mode"));
        }
        if self.g.dps.contains_key("fan") {
            a["fan_modes"] = json!(self.options("fan"));
            a["fan_mode"] = json!(self.text("fan"));
        }
        let off = self.on("switch") == Some(false);
        let state = if off {
            "off"
        } else if hv {
            self.text("mode").and_then(hvac).unwrap_or(self.g.base)
        } else {
            self.g.base
        };
        if off {
            a["hvac_action"] = json!("off");
        } else if let Some(x) = self.text("action").and_then(action) {
            a["hvac_action"] = json!(x);
        }
        (state.to_string(), a)
    }

    /// The data points to send for a service call on the group's entity.
    pub fn command(&self, service: &str, data: &Value) -> Result<Map<String, Value>> {
        let mut out = Map::new();
        let mut set = |role: &str, v: Value| {
            if let Some(dp) = self.g.dp(role) {
                out.insert(dp.to_string(), v);
            }
        };
        let f = |k: &str| data.get(k).and_then(Value::as_f64);
        let switch = |on: bool| -> Result<Value> {
            if self.g.dps.contains_key("switch") {
                Ok(json!(on))
            } else {
                Err(Error::invalid("this device has no on/off of its own"))
            }
        };
        match (self.g.is, service) {
            (_, "turn_off") => set("switch", switch(false)?),
            (Is::Light | Is::Fan | Is::Climate, "toggle") => {
                let on = self.on("switch").unwrap_or(false);
                set("switch", switch(!on)?);
            }
            (Is::Light, "turn_on") => {
                let mut bri = f("brightness").map(|b| b / 255.0).or(f("brightness_pct").map(|p| p / 100.0));
                if bri.is_some_and(|b| b <= 0.0) {
                    set("switch", json!(false));
                    return Ok(out);
                }
                set("switch", json!(true));
                let num = |v: &Value, i: usize| v.get(i).and_then(Value::as_f64);
                let hs = match (data.get("hs_color"), data.get("rgb_color")) {
                    (Some(c), _) if num(c, 1).is_some() => {
                        Some((num(c, 0).unwrap_or(0.0), num(c, 1).unwrap_or(0.0) / 100.0))
                    }
                    (_, Some(c)) if num(c, 2).is_some() => {
                        let k = |i| num(c, i).unwrap_or(0.0).clamp(0.0, 255.0);
                        let (h, s, v) = rgb_to_hsv(k(0), k(1), k(2));
                        bri = bri.or(Some(v));
                        Some((h, s))
                    }
                    (Some(_), _) => return Err(Error::invalid("hs_color needs 2 numbers")),
                    (_, Some(_)) => return Err(Error::invalid("rgb_color needs 3 numbers")),
                    _ => None,
                };
                let kelvin = f("color_temp_kelvin").filter(|k| *k > 0.0);
                let has = |r| self.g.dps.contains_key(r);
                if let (Some((h, s)), true) = (hs, has("color")) {
                    let v = bri.or(self.color().map(|c| c.2)).unwrap_or(1.0).max(0.01);
                    set("mode", json!("colour"));
                    set("color", self.color_value(h, s, v));
                } else if let (Some(k), true) = (kelvin, has("temp")) {
                    set("mode", json!("white"));
                    set("temp", self.at("temp", (k - WARMEST) / (COOLEST - WARMEST)));
                    if let Some(b) = bri {
                        set("bright", self.at("bright", b));
                    }
                } else if let Some(b) = bri {
                    match self.color().filter(|_| self.in_color()) {
                        Some((h, s, _)) => set("color", self.color_value(h, s, b.max(0.01))),
                        None => set("bright", self.at("bright", b)),
                    }
                }
            }
            (Is::Fan, "turn_on" | "set_percentage") => {
                let pct = f("percentage");
                if pct.is_some_and(|p| p <= 0.0) {
                    set("switch", switch(false)?);
                    return Ok(out);
                }
                set("switch", json!(true));
                if let (Some(p), Some((n, _))) = (pct, self.steps("speed")) {
                    let i = ((p / 100.0 * n as f64).ceil() as usize).clamp(1, n) - 1;
                    if let Some(v) = self.step_value("speed", i) {
                        set("speed", v);
                    }
                }
                if let Some(m) = data.get("preset_mode").and_then(Value::as_str) {
                    set("preset", json!(self.option("preset", m)?));
                }
            }
            (Is::Fan, "oscillate") => {
                let o = data.get("oscillating").and_then(Value::as_bool).unwrap_or(true);
                set("oscillate", json!(o));
            }
            (Is::Fan, "set_direction") => {
                let d = data
                    .get("direction")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::invalid("set_direction needs `direction`"))?;
                set("direction", json!(self.option("direction", d)?));
            }
            (Is::Fan, "set_preset_mode") => {
                let m = data
                    .get("preset_mode")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::invalid("set_preset_mode needs `preset_mode`"))?;
                set("preset", json!(self.option("preset", m)?));
            }
            (Is::Cover, "open_cover") => set("control", json!(self.option("control", "open")?)),
            (Is::Cover, "close_cover") => set("control", json!(self.option("control", "close")?)),
            (Is::Cover, "stop_cover") => set("control", json!(self.option("control", "stop")?)),
            (Is::Cover, "set_cover_position") => {
                let p = f("position")
                    .ok_or_else(|| Error::invalid("set_cover_position needs `position`"))?
                    .clamp(0.0, 100.0);
                if !self.g.dps.contains_key("position") {
                    return Err(Error::invalid("this cover only opens, closes and stops"));
                }
                let p = if self.g.inverted { 100.0 - p } else { p };
                set("position", self.at("position", p / 100.0));
            }
            (Is::Climate, "turn_on") => set("switch", switch(true)?),
            (Is::Climate, "set_temperature") => {
                if let Some(m) = data.get("hvac_mode").and_then(Value::as_str) {
                    out.extend(self.command("set_hvac_mode", &json!({ "hvac_mode": m }))?);
                }
                let t = f("temperature").ok_or_else(|| Error::invalid("set_temperature needs `temperature`"))?;
                let v = self.scaled_value("target", t);
                if let Some(dp) = self.g.dp("target") {
                    out.insert(dp.to_string(), v);
                }
            }
            (Is::Climate, "set_hvac_mode") => {
                let m = data
                    .get("hvac_mode")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::invalid("set_hvac_mode needs `hvac_mode`"))?;
                if m == "off" {
                    set("switch", switch(false)?);
                    return Ok(out);
                }
                let o = self.options("mode");
                if hvacish(&o) {
                    let Some(x) = o.iter().find(|x| hvac(x) == Some(m)) else {
                        return Err(Error::invalid(format!("\"{m}\" isn't one of {}", self.hvac_modes().join(", "))));
                    };
                    set("mode", json!(x));
                } else if m != self.g.base {
                    return Err(Error::invalid(format!("\"{m}\" isn't one of {}", self.hvac_modes().join(", "))));
                }
                if self.g.dps.contains_key("switch") {
                    set("switch", json!(true));
                }
            }
            (Is::Climate, "set_preset_mode") => {
                let m = data
                    .get("preset_mode")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::invalid("set_preset_mode needs `preset_mode`"))?;
                if hvacish(&self.options("mode")) {
                    return Err(Error::invalid("this device has no presets"));
                }
                set("mode", json!(self.option("mode", m)?));
            }
            (Is::Climate, "set_fan_mode") => {
                let m = data
                    .get("fan_mode")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::invalid("set_fan_mode needs `fan_mode`"))?;
                set("fan", json!(self.option("fan", m)?));
            }
            _ => return Err(Error::invalid(format!("{}.{service} isn't supported", self.g.domain()))),
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(code: &str, w: bool, spec: Spec) -> Prop {
        Prop { code: code.into(), writable: w, spec }
    }
    fn val(min: f64, max: f64, scale: u32, unit: &str) -> Spec {
        Spec::Value { min, max, step: 1.0, scale, unit: unit.into() }
    }
    fn en(o: &[&str]) -> Spec {
        Spec::Enum { options: o.iter().map(|s| s.to_string()).collect() }
    }
    fn props(list: Vec<(&str, Prop)>) -> Props {
        list.into_iter().map(|(dp, p)| (dp.to_string(), p)).collect()
    }
    fn dps(v: Value) -> Dps {
        v.as_object().unwrap().clone().into_iter().collect()
    }

    #[test]
    fn a_color_bulb() {
        let pr = props(vec![
            ("20", p("switch_led", true, Spec::Bool)),
            ("21", p("work_mode", true, en(&["white", "colour", "scene", "music"]))),
            ("22", p("bright_value_v2", true, val(10.0, 1000.0, 0, ""))),
            ("23", p("temp_value_v2", true, val(0.0, 1000.0, 0, ""))),
            ("24", p("colour_data_v2", true, Spec::Text)),
            ("26", p("countdown_1", true, val(0.0, 86400.0, 0, "s"))),
        ]);
        let g = find("dj", &pr, false);
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].domain(), g[0].key.as_str(), g[0].dps.len()), ("light", "light", 5));
        assert!(!g[0].holds("26"));
        let d =
            dps(json!({ "20": true, "21": "white", "22": 1000, "23": 500, "24": "{\"h\":120,\"s\":1000,\"v\":500}" }));
        let v = View { g: &g[0], props: &pr, dps: &d };
        let (s, a) = v.state();
        assert_eq!(s, "on");
        assert_eq!(a["supported_color_modes"], json!(["hs", "color_temp"]));
        assert_eq!(a["color_mode"], json!("color_temp"));
        assert_eq!(a["brightness"], json!(255));
        assert_eq!(a["color_temp_kelvin"], json!(4600));
        let mut d2 = d.clone();
        d2.insert("21".into(), json!("colour"));
        let (_, a) = View { g: &g[0], props: &pr, dps: &d2 }.state();
        assert_eq!(
            (a["color_mode"].clone(), a["hs_color"].clone(), a["brightness"].clone()),
            (json!("hs"), json!([120.0, 100.0]), json!(128))
        );

        let c = v.command("turn_on", &json!({ "rgb_color": [255, 0, 0] })).unwrap();
        assert_eq!(c["21"], json!("colour"));
        assert_eq!(c["24"], json!("{\"h\":0,\"s\":1000,\"v\":1000}"));
        let c = v.command("turn_on", &json!({ "color_temp_kelvin": 2700, "brightness": 128 })).unwrap();
        assert_eq!(
            (c["20"].clone(), c["21"].clone(), c["23"].clone(), c["22"].clone()),
            (json!(true), json!("white"), json!(0), json!(507))
        );
        assert_eq!(v.command("turn_on", &json!({ "brightness": 0 })).unwrap()["20"], json!(false));
        // Dimming in color mode turns the color's value down.
        let c = View { g: &g[0], props: &pr, dps: &d2 }.command("turn_on", &json!({ "brightness_pct": 10 })).unwrap();
        assert_eq!(c["24"], json!("{\"h\":120,\"s\":1000,\"v\":100}"));
        assert!(!c.contains_key("22"));
    }

    #[test]
    fn color_forms() {
        assert_eq!(color_read("000003e801f4", true), Some((0.0, 1.0, 0.5)));
        assert_eq!(color_read("ff00000000ffff", false), Some((0.0, 1.0, 1.0)));
        assert_eq!(color_write(240.0, 1.0, 1.0, Some("000003e801f4"), true), "00f003e803e8");
        assert_eq!(color_write(240.0, 1.0, 1.0, Some("ff00000000ffff"), false), "0000ff00f0ffff");
        assert_eq!(color_write(240.0, 0.5, 1.0, None, false), "8080ff00f080ff");
        assert_eq!(rgb_to_hsv(0.0, 255.0, 0.0), (120.0, 1.0, 1.0));
        assert_eq!(hsv_to_rgb(300.0, 1.0, 1.0), (255, 0, 255));
    }

    #[test]
    fn a_dimmer_with_two_channels() {
        let pr = props(vec![
            ("1", p("switch_led_1", true, Spec::Bool)),
            ("2", p("bright_value_1", true, val(10.0, 1000.0, 0, ""))),
            ("7", p("switch_led_2", true, Spec::Bool)),
            ("8", p("bright_value_2", true, val(10.0, 1000.0, 0, ""))),
        ]);
        let g = find("tgq", &pr, false);
        assert_eq!(
            g.iter().map(|g| (g.key.as_str(), g.channel())).collect::<Vec<_>>(),
            vec![("light_1", Some("1")), ("light_2", Some("2"))]
        );
        let d = dps(json!({ "7": true, "8": 10 }));
        let (s, a) = View { g: &g[1], props: &pr, dps: &d }.state();
        assert_eq!(
            (s.as_str(), a["color_mode"].clone(), a["brightness"].clone()),
            ("on", json!("brightness"), json!(1))
        );
        assert_eq!(View { g: &g[0], props: &pr, dps: &d }.state().0, "unknown");
    }

    #[test]
    fn curtains() {
        let pr = props(vec![
            ("1", p("control", true, en(&["open", "stop", "close", "continue"]))),
            ("2", p("percent_control", true, val(0.0, 100.0, 0, "%"))),
            ("3", p("percent_state", false, val(0.0, 100.0, 0, "%"))),
        ]);
        let g = find("cl", &pr, false);
        assert_eq!(g[0].features(&pr), 15);
        let d = dps(json!({ "1": "stop", "2": 30, "3": 40 }));
        let v = View { g: &g[0], props: &pr, dps: &d };
        assert_eq!(v.state(), ("open".into(), json!({ "current_position": 40 })));
        assert_eq!(v.command("close_cover", &json!({})).unwrap()["1"], json!("close"));
        assert_eq!(v.command("set_cover_position", &json!({ "position": 75 })).unwrap()["2"], json!(75));
        let inv = find("cl", &pr, true);
        let v = View { g: &inv[0], props: &pr, dps: &d };
        assert_eq!(v.state().1["current_position"], json!(60));
        assert_eq!(v.command("set_cover_position", &json!({ "position": 75 })).unwrap()["2"], json!(25));
        // Without a position: open or closed by the last command.
        let pr = props(vec![("1", p("control", true, en(&["open", "close"])))]);
        let g = find("clkg", &pr, false);
        assert_eq!(g[0].features(&pr), 3);
        assert_eq!(View { g: &g[0], props: &pr, dps: &dps(json!({ "1": "close" })) }.state().0, "closed");
        assert!(View { g: &g[0], props: &pr, dps: &dps(json!({})) }.command("stop_cover", &json!({})).is_err());
    }

    #[test]
    fn a_ceiling_fan_with_a_light() {
        let pr = props(vec![
            ("1", p("fan_switch", true, Spec::Bool)),
            ("3", p("fan_speed", true, val(1.0, 6.0, 0, ""))),
            ("8", p("fan_direction", true, en(&["forward", "reverse"]))),
            ("2", p("mode", true, en(&["normal", "sleep", "nature"]))),
            ("15", p("switch_led", true, Spec::Bool)),
        ]);
        let g = find("fsd", &pr, false);
        assert_eq!(g.iter().map(|g| g.domain()).collect::<Vec<_>>(), vec!["light", "fan"]);
        let fan = &g[1];
        assert_eq!(fan.features(&pr), 1 | 4 | 8 | 16 | 32);
        let d = dps(json!({ "1": true, "3": 3, "8": "reverse", "2": "sleep" }));
        let v = View { g: fan, props: &pr, dps: &d };
        let (s, a) = v.state();
        assert_eq!(s, "on");
        assert_eq!((a["percentage"].clone(), a["percentage_step"].clone()), (json!(50.0), json!(16.67)));
        assert_eq!((a["direction"].clone(), a["preset_mode"].clone()), (json!("reverse"), json!("sleep")));
        assert_eq!(v.command("set_percentage", &json!({ "percentage": 100 })).unwrap()["3"], json!(6));
        assert_eq!(v.command("set_percentage", &json!({ "percentage": 1 })).unwrap()["3"], json!(1));
        assert_eq!(v.command("set_percentage", &json!({ "percentage": 0 })).unwrap()["1"], json!(false));
        assert_eq!(v.command("set_direction", &json!({ "direction": "Forward" })).unwrap()["8"], json!("forward"));
        // Speeds as a list.
        let pr = props(vec![
            ("1", p("switch", true, Spec::Bool)),
            ("3", p("fan_speed_enum", true, en(&["low", "middle", "high"]))),
        ]);
        let g = find("fs", &pr, false);
        let v = View { g: &g[0], props: &pr, dps: &dps(json!({ "1": true, "3": "middle" })) };
        assert_eq!(v.state().1["percentage"], json!(67.0));
        assert_eq!(v.command("turn_on", &json!({ "percentage": 90 })).unwrap()["3"], json!("high"));
    }

    #[test]
    fn a_thermostat_and_an_air_conditioner() {
        let pr = props(vec![
            ("1", p("switch", true, Spec::Bool)),
            ("2", p("temp_set", true, Spec::Value { min: 50.0, max: 350.0, step: 5.0, scale: 1, unit: "℃".into() })),
            ("3", p("temp_current", false, val(-200.0, 1000.0, 1, "℃"))),
            ("4", p("mode", true, en(&["auto", "manual", "eco"]))),
            ("5", p("work_state", false, en(&["heating", "idle"]))),
            ("6", p("child_lock", true, Spec::Bool)),
        ]);
        let g = find("wk", &pr, false);
        assert_eq!(g.len(), 1);
        assert!(!g[0].holds("6"));
        assert_eq!(g[0].features(&pr), 1 | 16 | 128 | 256);
        let d = dps(json!({ "1": true, "2": 215, "3": 198, "4": "manual", "5": "heating" }));
        let v = View { g: &g[0], props: &pr, dps: &d };
        let (s, a) = v.state();
        assert_eq!(s, "heat");
        assert_eq!(a["hvac_modes"], json!(["off", "heat"]));
        assert_eq!((a["temperature"].clone(), a["current_temperature"].clone()), (json!(21.5), json!(19.8)));
        assert_eq!(
            (a["min_temp"].clone(), a["max_temp"].clone(), a["target_temp_step"].clone()),
            (json!(5.0), json!(35.0), json!(0.5))
        );
        assert_eq!(
            (a["preset_mode"].clone(), a["hvac_action"].clone(), a["temperature_unit"].clone()),
            (json!("manual"), json!("heating"), json!("°C"))
        );
        assert_eq!(v.command("set_temperature", &json!({ "temperature": 22.5 })).unwrap()["2"], json!(225));
        assert_eq!(v.command("set_hvac_mode", &json!({ "hvac_mode": "off" })).unwrap()["1"], json!(false));
        assert_eq!(v.command("set_preset_mode", &json!({ "preset_mode": "eco" })).unwrap()["4"], json!("eco"));
        assert!(v.command("set_hvac_mode", &json!({ "hvac_mode": "cool" })).is_err());

        let pr = props(vec![
            ("1", p("switch", true, Spec::Bool)),
            ("2", p("temp_set", true, val(16.0, 30.0, 0, "℃"))),
            ("4", p("mode", true, en(&["cold", "hot", "wet", "wind", "auto"]))),
            ("5", p("fan_speed_enum", true, en(&["low", "mid", "high", "auto"]))),
            ("19", p("temp_unit_convert", true, en(&["c", "f"]))),
        ]);
        let g = find("kt", &pr, false);
        assert_eq!(g[0].features(&pr), 1 | 8 | 128 | 256);
        let d = dps(json!({ "1": true, "2": 24, "4": "wet", "5": "auto", "19": "f" }));
        let v = View { g: &g[0], props: &pr, dps: &d };
        let (s, a) = v.state();
        assert_eq!(s, "dry");
        assert_eq!(a["hvac_modes"], json!(["off", "cool", "heat", "dry", "fan_only", "heat_cool"]));
        assert_eq!((a["fan_mode"].clone(), a["temperature_unit"].clone()), (json!("auto"), json!("°F")));
        assert!(a.get("preset_modes").is_none());
        let c = v.command("set_hvac_mode", &json!({ "hvac_mode": "cool" })).unwrap();
        assert_eq!((c["4"].clone(), c["1"].clone()), (json!("cold"), json!(true)));
        assert_eq!(v.command("set_fan_mode", &json!({ "fan_mode": "high" })).unwrap()["5"], json!("high"));
        let mut off = d.clone();
        off.insert("1".into(), json!(false));
        let (s, a) = View { g: &g[0], props: &pr, dps: &off }.state();
        assert_eq!((s.as_str(), a["hvac_action"].clone()), ("off", json!("off")));
    }
}
