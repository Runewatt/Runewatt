//! The device descriptions in the plugin's settings, and reading values out of answers.

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceSpec {
    pub name: String,
    /// `http://192.168.1.60` (paths are added to it) or with a path of its own.
    pub url: String,
    /// Sent with every request: a login (`Authorization`) or a key.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Slower than the plugin's poll for this device.
    pub poll_seconds: Option<u64>,
    /// For the id, when two devices share a name.
    pub id: Option<String>,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub entities: Vec<EntitySpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Sensor,
    BinarySensor,
    Switch,
    Button,
    Number,
}

impl Kind {
    pub fn domain(self) -> &'static str {
        match self {
            Kind::Sensor => "sensor",
            Kind::BinarySensor => "binary_sensor",
            Kind::Switch => "switch",
            Kind::Button => "button",
            Kind::Number => "number",
        }
    }
    /// The state before anything is known: a switch nothing reads starts off.
    pub fn idle_state(self) -> &'static str {
        if self == Kind::Switch { "off" } else { "unknown" }
    }
}

/// A request a switch, button or number sends.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    #[serde(default = "post")]
    pub method: String,
    #[serde(default)]
    pub path: String,
    /// JSON, or text sent as it is. `{value}` is the number being set.
    pub body: Option<Value>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}
fn post() -> String {
    "POST".into()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntitySpec {
    #[serde(rename = "type")]
    pub kind: Kind,
    pub name: String,
    pub id: Option<String>,
    pub icon: Option<String>,
    pub device_class: Option<String>,
    pub unit: Option<String>,
    pub state_class: Option<String>,
    /// The path read each poll.
    pub get: Option<String>,
    /// Where in a JSON answer: `temp`, `status.pump`, `sensors[0].value` (empty: all of it).
    pub value: Option<String>,
    /// For text answers: a regular expression whose first group (or whole match) is the value.
    pub regex: Option<String>,
    /// Multiplies a number read (`0.1` for tenths).
    pub scale: Option<f64>,
    /// Decimals shown.
    pub precision: Option<u32>,
    /// Renames what the device says: `{"1": "heating", "0": "idle"}`.
    #[serde(default)]
    pub map: BTreeMap<String, String>,
    /// What "on" reads as, for binary sensors and switches; without it, true, 1, "on", "yes",
    /// "true", "open" and "active" are on.
    pub on: Option<Value>,
    pub turn_on: Option<Action>,
    pub turn_off: Option<Action>,
    pub press: Option<Action>,
    pub set: Option<Action>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
}

/// An id part: lowercase letters and digits joined by `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let out: String = out.trim_end_matches('_').chars().take(48).collect();
    if out.is_empty() { "device".into() } else { out }
}

/// `host` or `host:port` of an `http://` or `https://` address, lowercased.
pub fn authority(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let a = rest.split(['/', '?', '#']).next()?;
    let a = a.rsplit('@').next()?;
    (!a.is_empty()).then(|| a.to_ascii_lowercase())
}

fn bare_host(a: &str) -> &str {
    if a.starts_with('[') {
        return a.split(']').next().map_or(a, |h| h.trim_start_matches('['));
    }
    match a.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => a,
    }
}

/// Whether `authority` is one of the addresses in the settings: the same host (with the same
/// port when the setting names one). Entries may be written as addresses (`http://x:8080/`).
pub fn host_allowed(hosts: &[String], authority: &str) -> bool {
    hosts.iter().any(|h| {
        let h = h.trim().to_ascii_lowercase();
        let h = authority_of_entry(&h);
        if h.contains(':') && !h.starts_with('[') || h.contains("]:") {
            h == authority
        } else {
            bare_host(&h) == bare_host(authority)
        }
    })
}

fn authority_of_entry(h: &str) -> String {
    authority(h).unwrap_or_else(|| h.split('/').next().unwrap_or(h).to_string())
}

/// Parses the settings' devices, with errors that say where.
pub fn parse_devices(text: &str) -> Result<Vec<DeviceSpec>> {
    if text.trim().is_empty() {
        bail!("describe at least one device under Devices (see the plugin's README for the format)");
    }
    let v: Value = serde_json::from_str(text).map_err(|e| Error::invalid(format!("Devices isn't valid JSON: {e}")))?;
    let list = if v.is_array() { v } else { Value::Array(vec![v]) };
    let devices: Vec<DeviceSpec> =
        serde_json::from_value(list).map_err(|e| Error::invalid(format!("Devices doesn't match the format: {e}")))?;
    let mut keys = std::collections::BTreeSet::new();
    for d in &devices {
        if authority(&d.url).is_none() {
            bail!("{}: url {:?} needs to start with http:// or https://", d.name, d.url);
        }
        if !keys.insert(d.key()) {
            bail!("two devices are called {:?}: give one an \"id\"", d.name);
        }
        let mut ids = std::collections::BTreeSet::new();
        for e in &d.entities {
            if !ids.insert(e.key()) {
                bail!("{}: two entities are called {:?}: give one an \"id\"", d.name, e.name);
            }
            let need = |a: &Option<Action>, what: &str| -> Result<()> {
                if a.is_none() {
                    bail!("{} › {}: a {} needs \"{what}\": the request to send", d.name, e.name, e.kind.domain());
                }
                Ok(())
            };
            match e.kind {
                Kind::Sensor | Kind::BinarySensor => {
                    if e.get.is_none() {
                        bail!("{} › {}: a {} needs \"get\": the path to read", d.name, e.name, e.kind.domain());
                    }
                }
                Kind::Switch => {
                    need(&e.turn_on, "turn_on")?;
                    need(&e.turn_off, "turn_off")?;
                }
                Kind::Button => need(&e.press, "press")?,
                Kind::Number => need(&e.set, "set")?,
            }
            if let Some(r) = &e.regex {
                regex_lite::Regex::new(r)
                    .map_err(|err| Error::invalid(format!("{} › {}: regex: {err}", d.name, e.name)))?;
            }
        }
    }
    Ok(devices)
}

impl DeviceSpec {
    pub fn key(&self) -> String {
        slug(self.id.as_deref().unwrap_or(&self.name))
    }

    /// A path from the settings as a full address on this device. A full address must be on
    /// the same host.
    pub fn resolve(&self, path: &str) -> Result<String> {
        let p = path.trim();
        if p.contains("://") {
            if authority(p) != authority(&self.url) {
                bail!("{}: {p} isn't on {}", self.name, self.url);
            }
            return Ok(p.to_string());
        }
        let base = self.url.trim().trim_end_matches('/');
        Ok(if p.is_empty() {
            base.to_string()
        } else if p.starts_with('/') || p.starts_with('?') {
            format!("{base}{p}")
        } else {
            format!("{base}/{p}")
        })
    }
}

impl EntitySpec {
    pub fn key(&self) -> String {
        slug(self.id.as_deref().unwrap_or(&self.name))
    }

    /// The attributes the entity always carries.
    pub fn attributes(&self) -> Value {
        let mut a = json!({});
        if let Some(u) = &self.unit {
            a["unit_of_measurement"] = json!(u);
        }
        if let Some(c) = &self.device_class {
            a["device_class"] = json!(c);
        }
        if let Some(c) = &self.state_class {
            a["state_class"] = json!(c);
        }
        if self.kind == Kind::Number {
            a["min"] = json!(self.min.unwrap_or(0.0));
            a["max"] = json!(self.max.unwrap_or(100.0));
            a["step"] = json!(self.step.unwrap_or(1.0));
            a["mode"] = json!("box");
        }
        if self.kind == Kind::Sensor && !self.map.is_empty() && self.unit.is_none() {
            let mut options: Vec<&String> = self.map.values().collect();
            options.dedup();
            a["device_class"] = json!("enum");
            a["options"] = json!(options);
        }
        a
    }

    /// The value this entity reads from an answer.
    pub fn read(&self, body: &str, json: Option<&Value>) -> std::result::Result<Value, String> {
        if let Some(r) = &self.regex {
            let re = regex_lite::Regex::new(r).map_err(|e| e.to_string())?;
            let c = re.captures(body).ok_or("the regex didn't match")?;
            let m = c.get(1).or_else(|| c.get(0)).ok_or("the regex didn't match")?;
            return Ok(Value::String(m.as_str().trim().to_string()));
        }
        match (json, self.value.as_deref()) {
            (Some(j), Some(path)) => lookup(j, path).cloned().ok_or_else(|| format!("no {path:?} in the answer")),
            (Some(j), None) => Ok(j.clone()),
            (None, None | Some("")) => Ok(Value::String(body.trim().to_string())),
            (None, Some(path)) => Err(format!("the answer isn't JSON, so there's no {path:?} in it")),
        }
    }

    /// The state and attributes for a value read.
    pub fn show(&self, v: &Value) -> (String, Value) {
        let attrs = self.attributes();
        let raw = text_of(v);
        if let Some(m) = self.map.get(&raw) {
            return (m.clone(), attrs);
        }
        let state = match self.kind {
            Kind::BinarySensor | Kind::Switch => (if self.is_on(v) { "on" } else { "off" }).to_string(),
            Kind::Sensor | Kind::Number => match number_of(v) {
                Some(n) if self.scale.is_some() || self.precision.is_some() || v.is_number() => {
                    fmt_number(n * self.scale.unwrap_or(1.0), self.precision)
                }
                _ => raw,
            },
            Kind::Button => "unknown".into(),
        };
        (state, attrs)
    }

    fn is_on(&self, v: &Value) -> bool {
        match &self.on {
            Some(want) => v == want || text_of(v).eq_ignore_ascii_case(&text_of(want)),
            None => match v {
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
                Value::String(s) => {
                    matches!(s.trim().to_ascii_lowercase().as_str(), "on" | "1" | "true" | "yes" | "open" | "active")
                }
                _ => false,
            },
        }
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "unknown".into(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |x| fmt_number(x, None)),
        other => other.to_string(),
    }
}

fn number_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

/// A number as a state: `precision` decimals, or as few as it needs.
pub fn fmt_number(n: f64, precision: Option<u32>) -> String {
    match precision {
        Some(p) => format!("{n:.*}", p as usize),
        None => {
            let s = format!("{:.6}", n);
            let s = s.trim_end_matches('0').trim_end_matches('.');
            if s == "-0" { "0".into() } else { s.to_string() }
        }
    }
}

/// `a.b[0].c`, `a.b.0.c` or `$.a.b`.
pub fn lookup<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let path = path.trim().trim_start_matches('$').trim_start_matches('.');
    let mut cur = v;
    if path.is_empty() {
        return Some(cur);
    }
    for part in path.split('.') {
        let (name, rest) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if !name.is_empty() {
            cur = match cur {
                Value::Object(m) => m.get(name)?,
                Value::Array(a) => a.get(name.parse::<usize>().ok()?)?,
                _ => return None,
            };
        }
        for idx in rest.split('[').skip(1) {
            let i: usize = idx.trim_end_matches(']').trim().parse().ok()?;
            cur = cur.as_array()?.get(i)?;
        }
    }
    Some(cur)
}

/// `{value}` in a path.
pub fn fill(s: &str, value: Option<&Value>) -> String {
    match value {
        Some(v) => s.replace("{value}", &text_of(v)),
        None => s.to_string(),
    }
}

/// `{value}` in a body: a string that's only `{value}` becomes the number itself.
pub fn fill_json(body: &Value, value: Option<&Value>) -> Value {
    let Some(v) = value else { return body.clone() };
    match body {
        Value::String(s) if s == "{value}" => v.clone(),
        Value::String(s) => Value::String(fill(s, Some(v))),
        Value::Array(a) => Value::Array(a.iter().map(|x| fill_json(x, value)).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), fill_json(x, value))).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let v = json!({ "status": { "pump": "on" }, "sensors": [{ "t": 21.5 }, { "t": 19 }] });
        assert_eq!(lookup(&v, "status.pump"), Some(&json!("on")));
        assert_eq!(lookup(&v, "sensors[1].t"), Some(&json!(19)));
        assert_eq!(lookup(&v, "$.sensors.0.t"), Some(&json!(21.5)));
        assert_eq!(lookup(&v, "nope.x"), None);
    }

    #[test]
    fn hosts() {
        let h = vec!["192.168.1.60".to_string(), "http://pump.local:8080/".to_string()];
        assert!(host_allowed(&h, "192.168.1.60"));
        assert!(host_allowed(&h, "192.168.1.60:81"));
        assert!(host_allowed(&h, "pump.local:8080"));
        assert!(!host_allowed(&h, "pump.local:9000"));
        assert!(!host_allowed(&h, "192.168.1.61"));
        assert_eq!(authority("http://user:pw@10.0.0.2:81/x?y").as_deref(), Some("10.0.0.2:81"));
        assert_eq!(authority("ftp://x"), None);
    }

    #[test]
    fn values() {
        let e: EntitySpec = serde_json::from_value(
            json!({ "type": "sensor", "name": "Power", "get": "/", "value": "p", "scale": 0.1, "precision": 1 }),
        )
        .unwrap();
        assert_eq!(e.show(&e.read("", Some(&json!({ "p": 1234 }))).unwrap()).0, "123.4");
        let e: EntitySpec =
            serde_json::from_value(json!({ "type": "sensor", "name": "T", "get": "/", "regex": "temp=([0-9.]+)" }))
                .unwrap();
        assert_eq!(e.show(&e.read("ok temp=21.50 rh=40", None).unwrap()).0, "21.50");
        let e: EntitySpec = serde_json::from_value(
            json!({ "type": "binary_sensor", "name": "Run", "get": "/", "value": "s", "on": "RUN" }),
        )
        .unwrap();
        assert_eq!(e.show(&json!("run")).0, "on");
        assert_eq!(e.show(&json!("STOP")).0, "off");
        let e: EntitySpec = serde_json::from_value(json!({ "type": "sensor", "name": "Mode", "get": "/", "value": "m", "map": { "1": "heating", "0": "idle" } })).unwrap();
        assert_eq!(e.show(&json!(1)).0, "heating");
        assert_eq!(e.attributes()["device_class"], "enum");
        assert_eq!(fmt_number(20.0, None), "20");
        assert_eq!(fmt_number(0.125, None), "0.125");
    }

    #[test]
    fn specs() {
        let ok = r#"{ "name": "Pump", "url": "http://10.0.0.2", "entities": [
            { "type": "switch", "name": "Pump", "turn_on": { "path": "/on" }, "turn_off": { "path": "/off" } },
            { "type": "number", "name": "Speed", "set": { "method": "PUT", "path": "/speed", "body": { "rpm": "{value}" } } }] }"#;
        let d = parse_devices(ok).unwrap();
        assert_eq!(d[0].entities[0].turn_on.as_ref().unwrap().method, "POST");
        assert_eq!(
            fill_json(&json!({ "rpm": "{value}", "s": "v={value}" }), Some(&json!(1200))),
            json!({ "rpm": 1200, "s": "v=1200" })
        );
        assert_eq!(d[0].resolve("status").unwrap(), "http://10.0.0.2/status");
        assert!(d[0].resolve("http://10.0.0.3/x").is_err());
        let err = |s: &str| parse_devices(s).unwrap_err().to_string();
        assert!(err(r#"[{ "name": "A", "url": "http://x", "entities": [{ "type": "switch", "name": "S", "turn_on": {} }] }]"#).contains("turn_off"));
        assert!(err(r#"[{ "name": "A", "url": "http://x", "entities": [{ "type": "sensor", "name": "S", "get": "/", "vaule": "x" }] }]"#).contains("vaule"));
        assert!(err(r#"[{ "name": "A", "url": "10.0.0.2" }]"#).contains("http://"));
        assert!(err("not json").contains("valid JSON"));
    }
}
