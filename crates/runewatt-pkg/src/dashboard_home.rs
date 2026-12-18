//! Home-page pieces of a dashboard: the welcome header, the climate card and the mood card.
//!
//! The welcome header (`hero`) is a dashboard's own plain text: a short line over the greeting
//! and a tagline under it. The greeting itself ("Welcome home, Sam.") is written by the app
//! from the viewer's name, never stored.
//!
//! A `climate` card shows a thermostat (`entity`, a `climate.*`) with its target and modes, or
//! the indoor climate from up to six temperature and humidity sensors (`entities`), with a word
//! for how comfortable it is. A sensor-only card has no controls.
//!
//! A `mood` card draws a tile per option of a select (`entity`, `select.*` or
//! `input_select.*`), choosing it on a tap, or a tile per scene or script (`entities`). The
//! services it calls are listed by [`mood_services`] for a pack template's consent sheet.
//!
//! The house summary headline (`summary`) is the home dashboard's sentence about the house; a
//! dashboard sets what it says, what it leaves out and which temperatures it reads, or hides it.
//!
//! The UI mirrors these rules in `web/src/dashboards/model.ts`.

use crate::dashboard_theme::V;
use serde_json::{Map, Value};

pub const MAX_EYEBROW_LEN: usize = 40;
pub const MAX_TAGLINE_LEN: usize = 120;
/// The frosted chip over a poster picture.
pub const MAX_CHIP_LEN: usize = 40;
pub const MAX_CLIMATE_SENSORS: usize = 6;
pub const MAX_MOOD_OPTIONS: usize = 12;
pub const MAX_MOOD_LABEL_LEN: usize = 40;
/// A select option's name, as a key of `labels` and `icons` and an entry of `show`.
pub const MAX_OPTION_LEN: usize = 64;
pub const MOOD_SELECT_DOMAINS: &[&str] = &["select", "input_select"];
pub const MOOD_ENTITY_DOMAINS: &[&str] = &["scene", "script"];
pub const CLIMATE_SENSOR_DOMAINS: &[&str] = &["sensor"];
pub const CLIMATE_COMBINE: &[&str] = &["average", "first"];

/// A dashboard's welcome header: `{eyebrow?, tagline?}`, each plain text on one line.
pub(crate) fn hero(v: &mut V, val: &Value) -> Option<Value> {
    let o = v.obj("hero", val)?;
    v.only("hero", o, &["eyebrow", "tagline"]);
    let mut m = Map::new();
    for (k, max) in [("eyebrow", MAX_EYEBROW_LEN), ("tagline", MAX_TAGLINE_LEN)] {
        if let Some(x) = o.get(k)
            && let Some(s) = crate::theme_text::text_field(v, &format!("hero.{k}"), x, max)
        {
            m.insert(k.into(), s.into());
        }
    }
    Some(Value::Object(m))
}

/// What the house summary headline can say, in the order it says it.
pub const SUMMARY_PARTS: &[&str] = &["lights", "temperature", "openings", "locks", "scenes"];
pub const MAX_SUMMARY_IGNORE: usize = 32;

/// The house summary headline: `{hidden?, parts?, ignore?, inside?, outside?}`. The home
/// dashboard shows it unless `hidden`; another dashboard shows it when it has one that isn't.
/// `parts` picks what it says (all when absent), `ignore` lists entities it leaves out, and
/// `inside` and `outside` name the temperatures it reads.
pub(crate) fn summary(v: &mut V, val: &Value) -> Option<Value> {
    let o = v.obj("summary", val)?;
    v.only("summary", o, &["hidden", "parts", "ignore", "inside", "outside"]);
    let mut m = Map::new();
    match o.get("hidden") {
        None => {}
        Some(Value::Bool(b)) => {
            m.insert("hidden".into(), (*b).into());
        }
        Some(_) => v.err("summary.hidden", "must be true or false"),
    }
    if let Some(p) = o.get("parts") {
        match p.as_array() {
            Some(list) => {
                let mut parts: Vec<String> = Vec::new();
                for (i, x) in list.iter().enumerate() {
                    if let Some(c) = v.choice(&format!("summary.parts[{i}]"), x, SUMMARY_PARTS) {
                        if parts.contains(&c) {
                            v.err(&format!("summary.parts[{i}]"), "is listed twice");
                        } else {
                            parts.push(c);
                        }
                    }
                }
                m.insert("parts".into(), parts.into());
            }
            None => v.err("summary.parts", "must be a list"),
        }
    }
    if let Some(p) = o.get("ignore") {
        match p.as_array() {
            Some(list) if list.len() <= MAX_SUMMARY_IGNORE => {
                let mut ids: Vec<String> = Vec::new();
                for (i, x) in list.iter().enumerate() {
                    match x.as_str() {
                        Some(s) if crate::dashboard::valid_entity_id(s) => {
                            if !ids.iter().any(|y| y == s) {
                                ids.push(s.to_owned());
                            }
                        }
                        _ => v.err(&format!("summary.ignore[{i}]"), "must be an entity id"),
                    }
                }
                m.insert("ignore".into(), ids.into());
            }
            _ => v.err("summary.ignore", format!("must be a list of at most {MAX_SUMMARY_IGNORE} entity ids")),
        }
    }
    for k in ["inside", "outside"] {
        if let Some(x) = o.get(k) {
            match x.as_str() {
                Some(s) if crate::dashboard::valid_entity_id(s) => {
                    m.insert(k.into(), s.into());
                }
                _ => v.err(&format!("summary.{k}"), "must be an entity id"),
            }
        }
    }
    Some(Value::Object(m))
}

/// A climate card's options: how its sensors combine and its comfortable range.
pub(crate) fn climate_options(v: &mut V, op: &str, opts: &Map<String, Value>, om: &mut Map<String, Value>) {
    if let Some(c) = opts.get("combine")
        && let Some(c) = v.choice(&format!("{op}.combine"), c, CLIMATE_COMBINE)
    {
        om.insert("combine".into(), c.into());
    }
    let mut range = [None, None];
    for (i, k) in ["comfort_low", "comfort_high"].into_iter().enumerate() {
        if let Some(x) = opts.get(k)
            && let Some(n) = v.num(&format!("{op}.{k}"), x, -50.0, 150.0)
        {
            om.insert(k.into(), n.into());
            range[i] = Some(n);
        }
    }
    if let [Some(lo), Some(hi)] = range
        && lo >= hi
    {
        v.err(&format!("{op}.comfort_high"), "must be above comfort_low");
    }
}

/// A climate card shows a thermostat, or sensors: it needs one or the other. (The entity's
/// domain and the number of sensors are checked with every card's, in crate::dashboard.)
pub(crate) fn check_climate(v: &mut V, path: &str, entity: Option<&str>, ents: &[Value]) {
    if entity.is_none() && ents.is_empty() {
        v.err(&format!("{path}.entities"), "a climate card needs a thermostat or at least one sensor");
    }
    for (i, e) in ents.iter().enumerate() {
        let domain = e.as_str().and_then(|e| e.split('.').next()).unwrap_or("");
        if !CLIMATE_SENSOR_DOMAINS.contains(&domain) {
            v.err(&format!("{path}.entities[{i}]"), format!("a climate card can't read a {domain} entity"));
        }
    }
}

/// A mood card's options: `labels` and `icons` by option (or entity id), and which to `show`.
pub(crate) fn mood_options(v: &mut V, op: &str, opts: &Map<String, Value>, om: &mut Map<String, Value>) {
    for k in ["labels", "icons"] {
        let Some(x) = opts.get(k) else { continue };
        let p = format!("{op}.{k}");
        let Some(o) = v.obj(&p, x) else { continue };
        if o.len() > MAX_MOOD_OPTIONS {
            v.err(&p, format!("names at most {MAX_MOOD_OPTIONS} options"));
            continue;
        }
        let mut m = Map::new();
        for (name, val) in o {
            if !option_name(name) {
                v.err(&p, format!("{name:?} is not an option name (1–{MAX_OPTION_LEN} characters on one line)"));
                continue;
            }
            let item = format!("{p}.{name}");
            let ok = if k == "labels" {
                crate::theme_text::text_field(v, &item, val, MAX_MOOD_LABEL_LEN)
            } else {
                match val.as_str() {
                    Some(s) if crate::dashboard::valid_icon(s) => Some(s.to_owned()),
                    _ => {
                        v.err(&item, "must be an icon name");
                        None
                    }
                }
            };
            if let Some(s) = ok {
                m.insert(name.clone(), s.into());
            }
        }
        om.insert(k.into(), Value::Object(m));
    }
    if let Some(x) = opts.get("show") {
        let p = format!("{op}.show");
        match x.as_array() {
            Some(a) if !a.is_empty() && a.len() <= MAX_MOOD_OPTIONS => {
                let names: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
                let unique = names.iter().collect::<std::collections::BTreeSet<_>>().len() == names.len();
                if names.len() == a.len() && unique && names.iter().all(|n| option_name(n)) {
                    om.insert("show".into(), x.clone());
                } else {
                    v.err(&p, "must list different option names");
                }
            }
            _ => v.err(&p, format!("must list 1 to {MAX_MOOD_OPTIONS} options")),
        }
    }
}

fn option_name(s: &str) -> bool {
    crate::theme_text::plain_text(s, MAX_OPTION_LEN)
}

/// A mood card chooses an option of one select, or turns on scenes and scripts: not both.
pub(crate) fn check_mood(v: &mut V, path: &str, entity: Option<&str>, ents: &[Value]) {
    match (entity, ents.is_empty()) {
        (None, true) => v.err(&format!("{path}.entity"), "a mood card needs a select, or scenes and scripts"),
        (Some(_), false) => {
            v.err(&format!("{path}.entities"), "a mood card shows a select's options or scenes, not both");
        }
        _ => {}
    }
    for (i, e) in ents.iter().enumerate() {
        let domain = e.as_str().and_then(|e| e.split('.').next()).unwrap_or("");
        if !MOOD_ENTITY_DOMAINS.contains(&domain) {
            v.err(&format!("{path}.entities[{i}]"), format!("a mood card can't turn on a {domain} entity"));
        }
    }
}

/// The services a mood card can call: choose an option of its select, or turn on its scenes
/// and scripts. None is sensitive (the domains are fixed above).
pub fn mood_services(card: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(domain) = card.get("entity").and_then(Value::as_str).and_then(|e| e.split('.').next()) {
        out.push(format!("{domain}.select_option"));
    }
    for e in card.get("entities").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        let svc = format!("{}.turn_on", e.split('.').next().unwrap_or(""));
        if !out.contains(&svc) {
            out.push(svc);
        }
    }
    out
}

/// Services a thermostat climate card can call, for the consent sheet.
pub fn climate_services(card: &Value) -> Vec<String> {
    match card.get("entity") {
        Some(_) => vec!["climate.set_temperature".into(), "climate.set_hvac_mode".into()],
        None => Vec::new(),
    }
}
