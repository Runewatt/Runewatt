//! Air conditioners from SmartIR (MIT): `catalog/smartir-climate.txt` lists every code file
//! the plugin can send (made by `scripts/ir-climate.py`), and a file's codes are fetched from
//! the same commit when that air conditioner is added.
//!
//! An air conditioner remote sends its whole state at once, so a file holds one code per
//! combination: `commands[mode][fan][temperature]` (with a swing level between fan and
//! temperature when the file has swing modes), plus `off` and sometimes `on`.

use runewatt_plugin_sdk::{Value, serde_json};
use serde::{Deserialize, Serialize};

const LIST: &str = include_str!("../catalog/smartir-climate.txt");
/// Where the code files are fetched from (the plugin's `network.allow`).
pub const HOST: &str = "raw.githubusercontent.com";
/// The most a code file may be; the biggest SmartIR file is about 3 MB.
pub const MAX_FILE: usize = 4 << 20;

/// One air conditioner code file in the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub id: &'static str,
    /// `B` for Broadlink base64 codes, `E` for ESPHome raw timings.
    pub controller: char,
    pub manufacturer: &'static str,
    pub models: Vec<&'static str>,
}

impl Model {
    fn from_line(line: &'static str) -> Option<Model> {
        let mut parts = line.splitn(4, '|');
        let (id, controller, manufacturer, models) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        Some(Model {
            id,
            controller: controller.chars().next()?,
            manufacturer,
            models: models.split(';').filter(|m| !m.is_empty()).collect(),
        })
    }

    /// The manufacturer and first model, like "Daikin FTXS25K".
    pub fn title(&self) -> String {
        match self.models.first() {
            Some(m) => format!("{} {m}", self.manufacturer),
            None => format!("{} ({})", self.manufacturer, self.id),
        }
    }

    /// Every model the codes are for.
    pub fn detail(&self) -> String {
        let mut text = self.models.join(", ");
        if text.is_empty() {
            text = "Models not listed".into();
        }
        format!("{text} · SmartIR {}", self.id)
    }

    /// Where its codes are.
    pub fn url(&self) -> String {
        format!("https://{HOST}/smartHomeHub/SmartIR/{}/codes/climate/{}.json", commit(), self.id)
    }

    fn haystack(&self) -> String {
        format!("{} {} {}", self.manufacturer, self.models.join(" "), self.id)
            .to_ascii_lowercase()
            .replace(['-', '/'], " ")
    }
}

/// The SmartIR commit the list was made from.
fn commit() -> &'static str {
    LIST.lines().next().and_then(|l| l.strip_prefix("# SmartIR ")).map_or("master", str::trim)
}

pub fn all() -> impl Iterator<Item = Model> {
    LIST.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).filter_map(Model::from_line)
}

pub fn get(id: &str) -> Option<Model> {
    let id = id.trim();
    all().find(|m| m.id == id)
}

/// Air conditioners matching every word of `query` (manufacturer, model, file number), by
/// manufacturer; words like "ac" and "air conditioner" are left out. Returns the total too.
pub fn search(query: &str, limit: usize) -> (Vec<Model>, usize) {
    let words: Vec<String> = query
        .to_ascii_lowercase()
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| {
            !matches!(*w, "" | "ac" | "acs" | "a/c" | "air" | "conditioner" | "conditioners" | "aircon" | "hvac")
        })
        .map(String::from)
        .collect();
    let mut found: Vec<Model> = all()
        .filter(|m| {
            let hay = m.haystack();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect();
    found.sort_by(|a, b| {
        a.manufacturer
            .to_ascii_lowercase()
            .cmp(&b.manufacturer.to_ascii_lowercase())
            .then_with(|| a.title().cmp(&b.title()))
    });
    let total = found.len();
    found.truncate(limit);
    (found, total)
}

/// A code file, read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Codes {
    #[serde(rename = "minTemperature")]
    pub min: f64,
    #[serde(rename = "maxTemperature")]
    pub max: f64,
    #[serde(rename = "precision", default = "one")]
    pub step: f64,
    #[serde(rename = "operationModes")]
    pub modes: Vec<String>,
    #[serde(rename = "fanModes", default)]
    pub fans: Vec<String>,
    #[serde(rename = "swingModes", default)]
    pub swings: Vec<String>,
    #[serde(rename = "commandsEncoding", default)]
    pub encoding: String,
    pub commands: serde_json::Map<String, Value>,
}

fn one() -> f64 {
    1.0
}

/// What the air conditioner is set to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Setting {
    /// `off` or one of the file's modes.
    pub mode: String,
    /// The mode it goes back to when turned on.
    pub last_mode: String,
    pub fan: Option<String>,
    pub swing: Option<String>,
    pub temperature: f64,
}

impl Codes {
    pub fn parse(text: &str) -> Result<Codes, String> {
        let codes: Codes = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("that isn't a SmartIR climate file: {e}"))?;
        if !codes.commands.contains_key("off") {
            return Err("the file has no off code".into());
        }
        let ordered = codes.min.partial_cmp(&codes.max) == Some(std::cmp::Ordering::Less);
        if codes.modes.is_empty() || !ordered || codes.step.is_nan() || codes.step <= 0.0 {
            return Err("the file's modes or temperatures are missing".into());
        }
        Ok(codes)
    }

    /// The modes Runewatt offers: off, then the file's, leaving out ones with no codes.
    pub fn hvac_modes(&self) -> Vec<String> {
        let mut out = vec!["off".to_string()];
        out.extend(self.modes.iter().filter(|m| self.commands.contains_key(m.as_str()) && *m != "off").cloned());
        out
    }

    /// Whether the file's temperatures are in °F (SmartIR files don't say; °C ones stop
    /// well below 40).
    pub fn fahrenheit(&self) -> bool {
        self.max > 40.0
    }

    /// Where a new air conditioner starts: off, with cooling, auto fan and 24 °C (75 °F; or
    /// the nearest the file has) to go back to.
    pub fn first_setting(&self) -> Setting {
        let modes = self.hvac_modes();
        let last_mode = modes.iter().find(|m| *m == "cool").or(modes.get(1)).cloned().unwrap_or_default();
        let fan = self.fans.iter().find(|f| *f == "auto").or(self.fans.first()).cloned();
        Setting {
            mode: "off".into(),
            last_mode,
            fan,
            swing: self.swings.first().cloned(),
            temperature: self.clamp(if self.fahrenheit() { 75.0 } else { 24.0 }),
        }
    }

    /// `t` in range and on the file's step.
    pub fn clamp(&self, t: f64) -> f64 {
        let stepped = self.min + ((t - self.min) / self.step).round() * self.step;
        stepped.clamp(self.min, self.max)
    }

    /// The code that puts the air conditioner in `s`.
    pub fn code(&self, s: &Setting) -> Option<String> {
        if s.mode == "off" {
            return self.commands.get("off").and_then(text);
        }
        let mut node = self.commands.get(&s.mode)?;
        let mut steps: Vec<Step> = Vec::new();
        if !self.fans.is_empty() {
            steps.push(Step::Name(s.fan.as_deref().unwrap_or_default()));
        }
        if !self.swings.is_empty() {
            steps.push(Step::Name(s.swing.as_deref().unwrap_or_default()));
        }
        steps.push(Step::Temperature(s.temperature));
        for step in steps {
            if let Some(code) = text(node) {
                // Some modes (like fan only) stop early: one code whatever the rest is.
                return Some(code);
            }
            let map = node.as_object()?;
            node = match step {
                // A mode can have fewer fan speeds than the others: then its auto one, or its first.
                Step::Name(name) => map
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .or_else(|| map.iter().find(|(k, _)| k.eq_ignore_ascii_case("auto")))
                    .or_else(|| map.iter().next())
                    .map(|(_, v)| v)?,
                Step::Temperature(t) => nearest(map, t)?,
            };
        }
        text(node)
    }

    /// The `on` code, which some air conditioners need before a mode's code.
    pub fn on_code(&self) -> Option<String> {
        self.commands.get("on").and_then(text)
    }
}

enum Step<'a> {
    Name(&'a str),
    Temperature(f64),
}

/// The temperature key closest to `t` (files key them "16", "16.0" or "16.5").
fn nearest(map: &serde_json::Map<String, Value>, t: f64) -> Option<&Value> {
    map.iter()
        .filter_map(|(k, v)| k.trim().parse::<f64>().ok().map(|n| ((n - t).abs(), v)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, v)| v)
}

/// A code as text Signal::parse reads: Broadlink base64 as it is, ESPHome's `[-3478, 879, …]`
/// lists without the brackets (the raw reader drops the leading gap).
fn text(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    Some(s.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(s).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_ir::Signal;
    use runewatt_plugin_sdk::json;

    #[test]
    fn the_list_reads_and_searches() {
        assert!(all().count() > 400);
        assert!(all().all(|m| matches!(m.controller, 'B' | 'E')));
        assert_eq!(commit().len(), 40);
        let (daikin, total) = search("daikin ac", 5);
        assert!(total > 5 && daikin.len() == 5, "{total}");
        assert!(daikin.iter().all(|m| m.manufacturer.eq_ignore_ascii_case("daikin")));
        assert_eq!(search("daikin", 1000).1, total);
        let first = &daikin[0];
        assert_eq!(get(first.id).as_ref(), Some(first));
        assert!(first.url().starts_with("https://raw.githubusercontent.com/smartHomeHub/SmartIR/"));
        assert!(first.url().ends_with(&format!("/codes/climate/{}.json", first.id)));
        assert_eq!(search("nothing-like-this", 10).1, 0);
        let m = Model::from_line("1180|B|Gree|GWH12;GWH09").unwrap();
        assert_eq!((m.title().as_str(), m.detail().as_str()), ("Gree GWH12", "GWH12, GWH09 · SmartIR 1180"));
    }

    fn file() -> String {
        json!({
            "manufacturer": "Test",
            "supportedController": "Broadlink",
            "commandsEncoding": "Base64",
            "minTemperature": 16.0, "maxTemperature": 18.0, "precision": 1.0,
            "operationModes": ["cool", "fan_only", "dry"],
            "fanModes": ["low", "auto"],
            "commands": {
                "off": "JgAKAAABKZMWNhYSAA0F",
                "cool": {
                    "low": {"16": "c-l-16", "17": "c-l-17", "18": "c-l-18"},
                    "auto": {"16.0": "c-a-16", "17.0": "c-a-17", "18.0": "c-a-18"}
                },
                "fan_only": {"low": "f-l", "auto": "f-a"}
            }
        })
        .to_string()
    }

    #[test]
    fn a_setting_picks_its_code() {
        let codes = Codes::parse(&format!("\u{feff}{}", file())).unwrap();
        // Dry has no codes, so it isn't offered.
        assert_eq!(codes.hvac_modes(), ["off", "cool", "fan_only"]);
        let mut s = codes.first_setting();
        assert_eq!(
            s,
            Setting {
                mode: "off".into(),
                last_mode: "cool".into(),
                fan: Some("auto".into()),
                swing: None,
                temperature: 18.0
            }
        );
        assert_eq!(codes.code(&s).unwrap(), "JgAKAAABKZMWNhYSAA0F");
        s.mode = "cool".into();
        s.temperature = 17.0;
        assert_eq!(codes.code(&s).unwrap(), "c-a-17");
        s.fan = Some("low".into());
        s.temperature = 16.4;
        assert_eq!(codes.code(&s).unwrap(), "c-l-16");
        s.mode = "fan_only".into();
        assert_eq!(codes.code(&s).unwrap(), "f-l");
        s.mode = "dry".into();
        assert_eq!(codes.code(&s), None);
        // A fan speed the mode doesn't have falls back to its auto one.
        s.mode = "cool".into();
        s.fan = Some("turbo".into());
        assert_eq!(codes.code(&s).unwrap(), "c-a-16");
        assert!(!codes.fahrenheit());
        let mut v: Value = serde_json::from_str(&file()).unwrap();
        (v["minTemperature"], v["maxTemperature"]) = (json!(61.0), json!(86.0));
        let f = Codes::parse(&v.to_string()).unwrap();
        assert!(f.fahrenheit());
        assert_eq!(f.first_setting().temperature, 75.0);
        assert_eq!((codes.clamp(30.0), codes.clamp(16.6), codes.clamp(3.0)), (18.0, 17.0, 16.0));
        assert!(codes.on_code().is_none());
        assert!(Codes::parse("{}").is_err());
        assert!(Codes::parse(&file().replace("\"off\"", "\"of\"")).is_err());
    }

    #[test]
    fn esphome_lists_read_as_raw_timings() {
        let code = text(&json!("[-3478, 879, -2604, 879, -836]")).unwrap();
        assert_eq!(code, "-3478, 879, -2604, 879, -836");
        let s = Signal::parse(&code).unwrap();
        assert_eq!(s.press(0)[0], 879);
    }
}
