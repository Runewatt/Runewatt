//! Dashboards: JSON documents of sections and declarative cards.
//!
//! Dashboards are data, never code. A card is one of a fixed set of component types bound to
//! entities; a card action is a service call that is validated here and (for dashboards
//! shipped by plugins or theme packs) listed on the consent sheet. Sensitive services (unlock,
//! disarm, open a garage, ...) must be marked `confirm`, and the confirmation is always drawn
//! in the app theme, never the dashboard's.
//!
//! The UI has a mirror of these rules (`web/src/dashboards/model.ts`); the server validates
//! every save, import and template with this module.

use crate::dashboard_theme::{CARD_TYPES, V, truncate, valid_asset_ref, validate_override};
use serde_json::{Map, Value};

pub const DASHBOARD_FORMAT: u64 = 1;
pub const MAX_DASHBOARD_BYTES: usize = 256 * 1024;
pub const MAX_SECTIONS: usize = 20;
pub const MAX_CARDS_PER_SECTION: usize = 60;
pub const MAX_CARDS: usize = 300;
pub const MAX_ACTIONS: usize = 8;
pub const MAX_CARD_ENTITIES: usize = 24;
pub const MAX_TEMPLATE_LEN: usize = 500;
pub const MAX_TEMPLATE_PLACEHOLDERS: usize = 20;
pub const MAX_MARKDOWN_LEN: usize = 2000;
pub const MAX_CONDITIONS: usize = 6;
pub const MAX_BADGES: usize = 8;
/// An image card's caption under its title (`options.subtitle`).
pub const MAX_SUBTITLE_LEN: usize = 80;
/// How an image card lays out its picture: `photo` fills the card, `hero` frames it with a caption.
pub const IMAGE_LAYOUTS: &[&str] = &["photo", "hero"];
/// How a button-row card draws its actions: small chips in a row, or big tiles (icon, label and
/// subtitle) in a grid. Unset, the theme picks (`widgets.actions`), else chips.
pub const ACTION_LAYOUTS: &[&str] = &["chips", "tiles"];
/// An action's line under its label, shown on big tiles (`actions[].subtitle`).
pub const MAX_ACTION_SUBTITLE_LEN: usize = 40;

/// Services that act on security-relevant devices. A card action calling one must set
/// `confirm: true`; templates shipped in packs that call them are flagged at consent.
pub const SENSITIVE_SERVICES: &[&str] = &[
    "lock.unlock",
    "lock.open",
    "alarm_control_panel.alarm_disarm",
    "alarm_control_panel.alarm_arm_away",
    "alarm_control_panel.alarm_arm_home",
    "alarm_control_panel.alarm_arm_night",
    "alarm_control_panel.alarm_arm_vacation",
    "alarm_control_panel.alarm_arm_custom_bypass",
    "alarm_control_panel.alarm_trigger",
    "cover.open_cover",
    "cover.toggle",
    "valve.open_valve",
    "valve.toggle",
    "siren.turn_on",
    "siren.toggle",
];

const TOGGLE_DOMAINS: &[&str] = &["light", "switch", "fan", "input_boolean", "humidifier"];
const SLIDER_ATTRS: &[&str] = &["brightness", "position", "temperature", "volume", "value"];
const IMAGE_DOMAINS: &[&str] = &["camera", "media_player", "image", "person"];
const TEMPLATE_FILTERS: &[&str] = &["upper", "lower", "title"];
const GAUGE_DOMAINS: &[&str] = &["sensor", "number", "input_number"];
/// Entities a `toggle` tap action can act on (scenes and scripts are activated).
const TAP_TOGGLE_DOMAINS: &[&str] = &["light", "switch", "fan", "input_boolean", "humidifier", "scene", "script"];
/// Card types that take `tap_action` / `hold_action`.
const TAP_TYPES: &[&str] =
    &["button", "area", "statistic", "gauge", "image", "weather", "value-text", "markdown", "clock"];
const ALARM_MODES: &[&str] = &["home", "away", "night", "vacation", "custom_bypass"];
const NEEDS_ENTITY: &[&str] = &["tile", "toggle", "slider", "gauge", "image", "weather", "statistic", "alarm-panel"];
const NEEDS_ENTITIES: &[&str] = &["chart", "list", "glance", "logbook", "map", "calendar", "coming-up"];

/// Option keys each card type accepts (the UI has the same table in model.ts).
fn option_keys(ty: &str) -> &'static [&'static str] {
    match ty {
        "slider" => &["attribute", "min", "max", "step"],
        "gauge" => &["min", "max", "unit", "bands"],
        "chart" => &["hours", "style"],
        "list" => &["filter", "empty"],
        "value-text" => &["template", "size"],
        "image" => &["fit", "camera_view", "asset", "layout", "subtitle"],
        "button-row" => &["layout"],
        "glance" => &["columns", "show_name", "show_state"],
        "button" => &["icon", "show_state"],
        "area" => &["area"],
        "weather" => &["forecast", "days"],
        "markdown" => &["text"],
        "logbook" => &["hours", "limit"],
        "statistic" => &["stat", "hours", "unit", "graph"],
        "alarm-panel" => &["modes"],
        "clock" => &["style", "seconds", "date", "time_zone"],
        "code" => &["card", "config"],
        "plugin" => &["plugin_id", "page_id"],
        _ => crate::dashboard_calendar::option_keys(ty),
    }
}

/// Domains a card's `entity` may be in (`None`: any).
fn entity_domains(ty: &str) -> Option<&'static [&'static str]> {
    match ty {
        "toggle" => Some(TOGGLE_DOMAINS),
        "image" => Some(IMAGE_DOMAINS),
        "gauge" | "statistic" => Some(GAUGE_DOMAINS),
        "weather" => Some(&["weather"]),
        "alarm-panel" => Some(&["alarm_control_panel"]),
        _ => None,
    }
}

fn max_entities(ty: &str) -> usize {
    match ty {
        "chart" | "image" => 6,
        _ => MAX_CARD_ENTITIES,
    }
}

/// Domains whose devices guard the home (doors, alarms, cameras, openings, sirens) or whose
/// "press" can do anything a hidden automation decides (`button`). Every service in these
/// domains counts as sensitive, as does any service whose target is in one of them
/// (v0.3 review M4: the old service denylist missed `cover.set_cover_position`,
/// `valve.set_valve_position`, `button.press`, …).
pub const SENSITIVE_DOMAINS: &[&str] =
    &["lock", "alarm_control_panel", "cover", "valve", "siren", "camera", "button", "homeassistant"];

/// Keys that would widen a call past its declared targets. Never allowed inside `data`.
pub const TARGET_KEYS: &[&str] = &["entity_id", "device_id", "area_id", "floor_id", "label_id"];

/// Services in sensitive domains that only ever make things *safer* (lock, close, stop,
/// silence). They don't need a confirmation step.
pub const SAFE_SERVICES: &[&str] =
    &["lock.lock", "cover.close_cover", "cover.stop_cover", "valve.close_valve", "siren.turn_off"];

/// Is `service` (domain.service) sensitive on its own?
pub fn is_sensitive_service(service: &str) -> bool {
    if SAFE_SERVICES.contains(&service) {
        return false;
    }
    SENSITIVE_SERVICES.contains(&service)
        || service.split_once('.').is_some_and(|(d, _)| SENSITIVE_DOMAINS.contains(&d))
}

/// Is an action sensitive: a sensitive service, or a non-safe service whose target is in a
/// sensitive domain (e.g. `homeassistant.turn_on` on a lock)? The server adds device-class and
/// same-device checks it can make with the registry.
pub fn is_sensitive_action(service: &str, targets: &[&str]) -> bool {
    if SAFE_SERVICES.contains(&service) {
        return false;
    }
    is_sensitive_service(service)
        || targets.iter().any(|t| t.split_once('.').is_some_and(|(d, _)| SENSITIVE_DOMAINS.contains(&d)))
}

fn slug(s: &str, max: usize) -> bool {
    let b = s.as_bytes();
    (1..=max).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

/// HA entity id: `domain.object_id` (lowercase, digits, `_`).
pub fn valid_entity_id(s: &str) -> bool {
    let Some((d, o)) = s.split_once('.') else { return false };
    let ok = |x: &str, max: usize| {
        !x.is_empty()
            && x.len() <= max
            && x.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            && !x.starts_with('_')
            && !x.ends_with('_')
    };
    s.len() <= 255 && ok(d, 64) && ok(o, 190)
}

fn valid_service(s: &str) -> bool {
    let Some((d, svc)) = s.split_once('.') else { return false };
    let ok = |x: &str| {
        !x.is_empty() && x.len() <= 64 && x.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    ok(d) && ok(svc)
}

/// Theme reference: `pack:<package id>/<theme id>` or `user:<theme id>`.
pub fn valid_theme_ref(s: &str) -> bool {
    if let Some(id) = s.strip_prefix("app:") {
        return crate::dashboard_theme::valid_theme_id(id);
    }
    if let Some(id) = s.strip_prefix("user:") {
        return crate::dashboard_theme::valid_theme_id(id);
    }
    if let Some(rest) = s.strip_prefix("pack:")
        && let Some((pkg, theme)) = rest.split_once('/')
    {
        return pkg.len() <= 128
            && pkg.split('.').count() >= 2
            && pkg.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
            && crate::dashboard_theme::valid_theme_id(theme);
    }
    false
}

/// A parsed `value-text` placeholder.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    State(String),
    Attr(String, String),
    Name(String),
}

/// Validate the safe template subset: text with `{{ source | filter ... }}` placeholders, where
/// source is `state(entity_id)`, `attr(entity_id, attribute)` or `name(entity_id)` and filters
/// are `round(0..4)`, `upper`, `lower`, `title`. No expressions, loops, calls or markup; the
/// UI renders the result as plain text. Returns the entities referenced.
pub fn check_template(t: &str) -> Result<Vec<String>, String> {
    check_template_len(t, MAX_TEMPLATE_LEN)
}

/// [`check_template`] with another length limit (markdown cards allow 2000 characters).
pub fn check_template_len(t: &str, max_len: usize) -> Result<Vec<String>, String> {
    if t.chars().count() > max_len {
        return Err(format!("longer than {max_len} characters"));
    }
    if t.chars().any(|c| c.is_control() && c != '\n') {
        return Err("control characters are not allowed".into());
    }
    // Jinja statements/comments aren't part of the subset; refuse rather than show them raw.
    if ["{%", "%}", "{#", "#}"].iter().any(|m| t.contains(m)) {
        return Err("only {{ … }} placeholders are supported (no {% %} statements or {# #} comments)".into());
    }
    let mut entities = Vec::new();
    let mut rest = t;
    let mut count = 0;
    while let Some(start) = rest.find("{{") {
        if rest[..start].contains("}}") {
            return Err("unbalanced }}".into());
        }
        let after = &rest[start + 2..];
        let end = after.find("}}").ok_or("unclosed {{")?;
        let inner = after[..end].trim();
        if inner.contains("{{") {
            return Err("nested {{".into());
        }
        count += 1;
        if count > MAX_TEMPLATE_PLACEHOLDERS {
            return Err(format!("at most {MAX_TEMPLATE_PLACEHOLDERS} placeholders"));
        }
        let mut parts = inner.split('|').map(str::trim);
        let src = parse_source(parts.next().unwrap_or(""))?;
        for f in parts {
            if TEMPLATE_FILTERS.contains(&f) {
                continue;
            }
            let digits = f.strip_prefix("round(").and_then(|r| r.strip_suffix(')')).map(str::trim);
            match digits {
                Some(d) if d.len() == 1 && ('0'..='4').contains(&d.chars().next().unwrap()) => {}
                _ => {
                    return Err(format!(
                        "unknown filter {:?} (use round(0-4), upper, lower or title)",
                        truncate(f, 30)
                    ));
                }
            }
        }
        entities.push(match src {
            Source::State(e) | Source::Attr(e, _) | Source::Name(e) => e,
        });
        rest = &after[end + 2..];
    }
    if rest.contains("}}") {
        return Err("unbalanced }}".into());
    }
    Ok(entities)
}

pub fn parse_source(s: &str) -> Result<Source, String> {
    let call = |name: &str| {
        s.strip_prefix(name).and_then(|r| r.strip_prefix('(')).and_then(|r| r.strip_suffix(')')).map(str::trim)
    };
    if let Some(a) = call("state") {
        return if valid_entity_id(a) {
            Ok(Source::State(a.into()))
        } else {
            Err(format!("state(): bad entity id {:?}", truncate(a, 60)))
        };
    }
    if let Some(a) = call("name") {
        return if valid_entity_id(a) {
            Ok(Source::Name(a.into()))
        } else {
            Err(format!("name(): bad entity id {:?}", truncate(a, 60)))
        };
    }
    if let Some(a) = call("attr") {
        let (e, attr) = a.split_once(',').ok_or("attr() needs (entity_id, attribute)")?;
        let (e, attr) = (e.trim(), attr.trim());
        let attr_ok = !attr.is_empty()
            && attr.len() <= 64
            && attr.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if valid_entity_id(e) && attr_ok {
            return Ok(Source::Attr(e.into(), attr.into()));
        }
        return Err("attr(): bad entity id or attribute name".into());
    }
    Err(format!("unknown source {:?} (use state(), attr() or name())", truncate(s, 40)))
}

fn entity(v: &mut V, path: &str, val: Option<&Value>, required: bool) -> Option<String> {
    match val {
        None if required => {
            v.err(path, "is required");
            None
        }
        None => None,
        Some(x) => match x.as_str() {
            Some(s) if valid_entity_id(s) => Some(s.to_owned()),
            _ => {
                v.err(path, "must be an entity id like light.kitchen");
                None
            }
        },
    }
}

fn action(v: &mut V, path: &str, val: &Value) -> Option<Value> {
    let o = v.obj(path, val)?;
    v.only(path, o, &["label", "subtitle", "icon", "service", "target", "data", "confirm"]);
    let mut m = Map::new();
    if let Some(l) = v.text(&format!("{path}.label"), o.get("label").unwrap_or(&Value::Null), 1, 40) {
        m.insert("label".into(), l.into());
    }
    // Plain text under the label on a big tile; never markup.
    if let Some(s) = o.get("subtitle")
        && let Some(s) = v.text(&format!("{path}.subtitle"), s, 1, MAX_ACTION_SUBTITLE_LEN)
    {
        m.insert("subtitle".into(), s.into());
    }
    if let Some(i) = o.get("icon") {
        match i.as_str() {
            Some(s) if valid_icon(s) => {
                m.insert("icon".into(), s.into());
            }
            _ => v.err(&format!("{path}.icon"), "must be an icon name"),
        }
    }
    let service = o.get("service").and_then(Value::as_str).unwrap_or("");
    if !valid_service(service) {
        v.err(&format!("{path}.service"), "must be domain.service, e.g. light.turn_on");
    } else {
        m.insert("service".into(), service.into());
    }
    if let Some(t) = o.get("target")
        && let Some(to) = v.obj(&format!("{path}.target"), t)
    {
        v.only(&format!("{path}.target"), to, &["entity_id"]);
        let ids: Vec<&Value> = match to.get("entity_id") {
            Some(Value::Array(a)) => a.iter().collect(),
            Some(x) => vec![x],
            None => vec![],
        };
        if ids.is_empty() || ids.len() > MAX_CARD_ENTITIES {
            v.err(
                &format!("{path}.target.entity_id"),
                format!("needs 1 to {MAX_CARD_ENTITIES} entity ids (no 'all', areas or devices)"),
            );
        }
        let mut out = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            if let Some(e) = entity(v, &format!("{path}.target.entity_id[{i}]"), Some(id), true) {
                out.push(Value::String(e));
            }
        }
        m.insert("target".into(), serde_json::json!({"entity_id": out}));
    } else {
        v.err(&format!("{path}.target"), "is required: actions must name the entities they act on");
    }
    if let Some(d) = o.get("data")
        && let Some(dobj) = v.obj(&format!("{path}.data"), d)
    {
        if dobj.len() > 16 {
            v.err(&format!("{path}.data"), "at most 16 fields");
        }
        let mut dm = Map::new();
        for (k, x) in dobj {
            if TARGET_KEYS.contains(&k.as_str()) {
                v.err(
                    &format!("{path}.data.{k}"),
                    "targets go in target.entity_id only (no entity, device, area, floor or label ids in data)",
                );
                continue;
            }
            let key_ok = !k.is_empty()
                && k.len() <= 64
                && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            let val_ok = match x {
                Value::String(s) => s.chars().count() <= 200 && !s.chars().any(char::is_control),
                Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
                Value::Bool(_) => true,
                Value::Array(a) => a.len() <= 4 && a.iter().all(|n| n.as_f64().is_some_and(f64::is_finite)),
                _ => false,
            };
            if !key_ok || !val_ok {
                v.err(
                    &format!("{path}.data.{}", truncate(k, 40)),
                    "must be text, a number, true/false or up to 4 numbers",
                );
            } else {
                dm.insert(k.clone(), x.clone());
            }
        }
        m.insert("data".into(), Value::Object(dm));
    }
    let confirm = match o.get("confirm") {
        Some(c) => v.boolean(&format!("{path}.confirm"), c).unwrap_or(false),
        None => false,
    };
    let targets: Vec<&str> = m
        .get("target")
        .and_then(|t| t.get("entity_id"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if is_sensitive_action(service, &targets) && !confirm {
        v.err(&format!("{path}.confirm"), format!("{service} is a sensitive action and must set confirm: true"));
    }
    if confirm {
        m.insert("confirm".into(), true.into());
    }
    Some(Value::Object(m))
}

pub(crate) fn valid_icon(s: &str) -> bool {
    slug(s, 32) || s.split_once(':').is_some_and(|(namespace, name)| slug(namespace, 48) && slug(name, 128))
}

fn icon_name(v: &mut V, path: &str, val: &Value) -> Option<String> {
    match val.as_str() {
        Some(s) if valid_icon(s) => Some(s.to_owned()),
        _ => {
            v.err(path, "must be an icon name");
            None
        }
    }
}

fn valid_hhmm(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && s[..2].parse::<u8>().is_ok_and(|h| h < 24 && b[0].is_ascii_digit() && b[1].is_ascii_digit())
        && s[3..].parse::<u8>().is_ok_and(|m| m < 60 && b[3].is_ascii_digit() && b[4].is_ascii_digit())
}

fn valid_time_zone(s: &str) -> bool {
    let mut parts = s.split('/');
    let first = parts.next().unwrap_or("");
    let part_ok =
        |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-'));
    s.len() <= 40
        && first.starts_with(|c: char| c.is_ascii_alphabetic())
        && part_ok(first)
        && s.split('/').count() <= 3
        && parts.all(part_ok)
}

/// A list of entity ids shown as live chips (dashboard and section `badges`).
fn badges(v: &mut V, path: &str, val: &Value) -> Option<Value> {
    match val {
        Value::Array(a) if a.len() <= MAX_BADGES => {
            let mut out = Vec::new();
            for (i, x) in a.iter().enumerate() {
                if let Some(e) = entity(v, &format!("{path}[{i}]"), Some(x), true) {
                    out.push(Value::String(e));
                }
            }
            Some(Value::Array(out))
        }
        _ => {
            v.err(path, format!("must be a list of at most {MAX_BADGES} entity ids"));
            None
        }
    }
}

fn condition(v: &mut V, path: &str, val: &Value, depth: u8) -> Option<Value> {
    let o = v.obj(path, val)?;
    let kinds: Vec<&str> =
        ["state", "numeric", "screen", "time", "any"].into_iter().filter(|k| o.contains_key(*k)).collect();
    if kinds.len() != 1 {
        v.err(path, "needs exactly one of state, numeric, screen, time or any");
        return None;
    }
    let mut m = Map::new();
    match kinds[0] {
        "state" => {
            v.only(path, o, &["state", "is", "not"]);
            if let Some(e) = entity(v, &format!("{path}.state"), o.get("state"), true) {
                m.insert("state".into(), e.into());
            }
            if !o.contains_key("is") && !o.contains_key("not") {
                v.err(path, "needs is or not");
            }
            for k in ["is", "not"] {
                let Some(l) = o.get(k) else { continue };
                match l.as_array() {
                    Some(a)
                        if !a.is_empty()
                            && a.len() <= 8
                            && a.iter().all(|s| {
                                s.as_str().is_some_and(|s| {
                                    (1..=64).contains(&s.chars().count()) && !s.chars().any(char::is_control)
                                })
                            }) =>
                    {
                        m.insert(k.into(), l.clone());
                    }
                    _ => v.err(&format!("{path}.{k}"), "must be a list of 1 to 8 states"),
                }
            }
        }
        "numeric" => {
            v.only(path, o, &["numeric", "above", "below"]);
            if let Some(e) = entity(v, &format!("{path}.numeric"), o.get("numeric"), true) {
                m.insert("numeric".into(), e.into());
            }
            if !o.contains_key("above") && !o.contains_key("below") {
                v.err(path, "needs above or below");
            }
            for k in ["above", "below"] {
                if let Some(x) = o.get(k)
                    && let Some(n) = v.num(&format!("{path}.{k}"), x, -1e12, 1e12)
                {
                    m.insert(k.into(), n.into());
                }
            }
        }
        "screen" => {
            v.only(path, o, &["screen"]);
            let ok = o.get("screen").and_then(Value::as_array).filter(|a| {
                let names: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
                !a.is_empty()
                    && names.len() == a.len()
                    && names.iter().all(|s| ["phone", "tablet", "desktop"].contains(s))
                    && names.iter().collect::<std::collections::BTreeSet<_>>().len() == names.len()
            });
            match ok {
                Some(a) => {
                    m.insert("screen".into(), Value::Array(a.clone()));
                }
                None => v.err(&format!("{path}.screen"), "must list phone, tablet and/or desktop"),
            }
        }
        "time" => {
            v.only(path, o, &["time"]);
            let tp = format!("{path}.time");
            if let Some(t) = v.obj(&tp, o.get("time").unwrap_or(&Value::Null)) {
                v.only(&tp, t, &["after", "before"]);
                if t.is_empty() {
                    v.err(&tp, "needs after or before");
                }
                let mut tm = Map::new();
                for k in ["after", "before"] {
                    if let Some(x) = t.get(k) {
                        match x.as_str() {
                            Some(s) if valid_hhmm(s) => {
                                tm.insert(k.into(), s.into());
                            }
                            _ => v.err(&format!("{tp}.{k}"), "must be a time like 07:30"),
                        }
                    }
                }
                m.insert("time".into(), Value::Object(tm));
            }
        }
        _ => {
            v.only(path, o, &["any"]);
            if depth > 0 {
                v.err(&format!("{path}.any"), "can't be nested inside another any");
                return None;
            }
            match o.get("any") {
                Some(Value::Array(a)) if !a.is_empty() && a.len() <= MAX_CONDITIONS => {
                    let list: Vec<Value> = a
                        .iter()
                        .enumerate()
                        .filter_map(|(i, c)| condition(v, &format!("{path}.any[{i}]"), c, depth + 1))
                        .collect();
                    m.insert("any".into(), Value::Array(list));
                }
                _ => v.err(&format!("{path}.any"), format!("must be a list of 1 to {MAX_CONDITIONS} conditions")),
            }
        }
    }
    Some(Value::Object(m))
}

fn conditions(v: &mut V, path: &str, val: &Value) -> Option<Value> {
    match val {
        Value::Array(a) if !a.is_empty() && a.len() <= MAX_CONDITIONS => Some(Value::Array(
            a.iter().enumerate().filter_map(|(i, c)| condition(v, &format!("{path}[{i}]"), c, 0)).collect(),
        )),
        _ => {
            v.err(path, format!("must be a list of 1 to {MAX_CONDITIONS} conditions"));
            None
        }
    }
}

fn tap(v: &mut V, path: &str, val: &Value, card_entity: Option<&str>) -> Option<Value> {
    let o = v.obj(path, val)?;
    let kind = o.get("action").and_then(Value::as_str).unwrap_or("");
    let keys: &[&str] = match kind {
        "none" | "toggle" => &["action"],
        "more-info" => &["action", "entity"],
        "navigate" => &["action", "dashboard"],
        "call" => &["action", "call"],
        _ => {
            v.err(&format!("{path}.action"), "must be none, more-info, toggle, navigate or call");
            return None;
        }
    };
    v.only(path, o, keys);
    let mut m = Map::new();
    m.insert("action".into(), kind.into());
    match kind {
        "more-info" => {
            let e = entity(v, &format!("{path}.entity"), o.get("entity"), false);
            if e.is_none() && card_entity.is_none() && !o.contains_key("entity") {
                v.err(path, "more-info needs an entity (on the card or here)");
            }
            if let Some(e) = e {
                m.insert("entity".into(), e.into());
            }
        }
        "toggle" => {
            let ok = card_entity.and_then(|e| e.split_once('.')).is_some_and(|(d, _)| TAP_TOGGLE_DOMAINS.contains(&d));
            if !ok {
                v.err(path, format!("toggle needs the card's entity to be one of: {}", TAP_TOGGLE_DOMAINS.join(", ")));
            }
        }
        "navigate" => match o.get("dashboard").and_then(Value::as_str) {
            Some(d) if slug(d, 40) => {
                m.insert("dashboard".into(), d.into());
            }
            _ => v.err(&format!("{path}.dashboard"), "must be a dashboard id"),
        },
        "call" => {
            if let Some(a) = action(v, &format!("{path}.call"), o.get("call").unwrap_or(&Value::Null)) {
                m.insert("call".into(), a);
            }
        }
        _ => {}
    }
    Some(Value::Object(m))
}

fn card(v: &mut V, path: &str, val: &Value) -> Option<Value> {
    let o = v.obj(path, val)?;
    v.only(
        path,
        o,
        &[
            "id",
            "type",
            "w",
            "h",
            "title",
            "entity",
            "entities",
            "options",
            "actions",
            "tap_action",
            "hold_action",
            "visible",
            "theme_overrides",
        ],
    );
    let mut m = Map::new();
    match o.get("id").and_then(Value::as_str) {
        Some(id) if slug(id, 40) => {
            m.insert("id".into(), id.into());
        }
        _ => v.err(&format!("{path}.id"), "must be 1–40 lowercase letters, numbers, - or _"),
    }
    let ty = v.choice(&format!("{path}.type"), o.get("type").unwrap_or(&Value::Null), CARD_TYPES)?;
    m.insert("type".into(), ty.clone().into());
    let w = match o.get("w") {
        Some(x) => v.int(&format!("{path}.w"), x, 1, 12)?,
        None => 1,
    };
    let h = match o.get("h") {
        Some(x) => v.int(&format!("{path}.h"), x, 1, 6)?,
        None => 1,
    };
    m.insert("w".into(), w.into());
    m.insert("h".into(), h.into());
    if let Some(t) = o.get("title")
        && let Some(t) = v.text(&format!("{path}.title"), t, 0, 60)
    {
        m.insert("title".into(), t.into());
    }
    // An image card showing theme-pack artwork (`options.asset`) needs no device.
    let artwork = ty == "image" && o.get("options").and_then(|x| x.get("asset")).is_some();
    let ent = entity(v, &format!("{path}.entity"), o.get("entity"), NEEDS_ENTITY.contains(&ty.as_str()) && !artwork);
    if let Some(e) = &ent {
        let domain = e.split('.').next().unwrap_or("");
        if entity_domains(&ty).is_some_and(|allowed| !allowed.contains(&domain)) {
            v.err(&format!("{path}.entity"), format!("a {ty} card can't show a {domain} entity"));
        }
        m.insert("entity".into(), e.clone().into());
    }
    let mut ents = Vec::new();
    if let Some(list) = o.get("entities") {
        match list {
            Value::Array(a) if a.len() <= MAX_CARD_ENTITIES => {
                for (i, x) in a.iter().enumerate() {
                    if let Some(e) = entity(v, &format!("{path}.entities[{i}]"), Some(x), true) {
                        ents.push(Value::String(e));
                    }
                }
            }
            _ => {
                v.err(&format!("{path}.entities"), format!("must be a list of at most {MAX_CARD_ENTITIES} entity ids"));
            }
        }
        m.insert("entities".into(), Value::Array(ents.clone()));
    }
    if let Some(allowed) = crate::dashboard_calendar::list_domains(&ty) {
        for (i, e) in ents.iter().enumerate() {
            let domain = e.as_str().and_then(|e| e.split('.').next()).unwrap_or("");
            if !allowed.contains(&domain) {
                v.err(&format!("{path}.entities[{i}]"), format!("a {ty} card can't show a {domain} entity"));
            }
        }
    }
    if NEEDS_ENTITIES.contains(&ty.as_str()) && ents.is_empty() {
        v.err(&format!("{path}.entities"), format!("a {ty} card needs at least one entity"));
    }
    if ents.len() > max_entities(&ty) {
        v.err(&format!("{path}.entities"), format!("a {ty} card shows at most {} entities", max_entities(&ty)));
    }

    // Per-type options.
    let empty = Map::new();
    let opts = match o.get("options") {
        Some(x) => v.obj(&format!("{path}.options"), x).unwrap_or(&empty),
        None => &empty,
    };
    let op = format!("{path}.options");
    let mut om = Map::new();
    v.only(&op, opts, option_keys(&ty));
    // Shared option shapes.
    let choice = |v: &mut V, om: &mut Map<String, Value>, k: &str, list: &[&str]| {
        if let Some(x) = opts.get(k)
            && let Some(c) = v.choice(&format!("{op}.{k}"), x, list)
        {
            om.insert(k.into(), c.into());
        }
    };
    let int = |v: &mut V, om: &mut Map<String, Value>, k: &str, lo: i64, hi: i64| {
        if let Some(x) = opts.get(k)
            && let Some(n) = v.int(&format!("{op}.{k}"), x, lo, hi)
        {
            om.insert(k.into(), n.into());
        }
    };
    let flag = |v: &mut V, om: &mut Map<String, Value>, k: &str| {
        if let Some(x) = opts.get(k)
            && let Some(b) = v.boolean(&format!("{op}.{k}"), x)
        {
            om.insert(k.into(), b.into());
        }
    };
    let text = |v: &mut V, om: &mut Map<String, Value>, k: &str, max: usize| {
        if let Some(x) = opts.get(k)
            && let Some(t) = v.text(&format!("{op}.{k}"), x, 0, max)
        {
            om.insert(k.into(), t.into());
        }
    };
    match ty.as_str() {
        "slider" => {
            if let Some(a) = opts.get("attribute")
                && let Some(a) = v.choice(&format!("{op}.attribute"), a, SLIDER_ATTRS)
            {
                om.insert("attribute".into(), a.into());
            }
            for k in ["min", "max", "step"] {
                if let Some(x) = opts.get(k)
                    && let Some(n) = v.num(&format!("{op}.{k}"), x, -100000.0, 100000.0)
                {
                    om.insert(k.into(), n.into());
                }
            }
        }
        "gauge" => {
            for k in ["min", "max"] {
                if let Some(x) = opts.get(k)
                    && let Some(n) = v.num(&format!("{op}.{k}"), x, -1e9, 1e9)
                {
                    om.insert(k.into(), n.into());
                }
            }
            if let Some(u) = opts.get("unit")
                && let Some(u) = v.text(&format!("{op}.unit"), u, 0, 8)
            {
                om.insert("unit".into(), u.into());
            }
            if let Some(b) = opts.get("bands") {
                match b {
                    Value::Array(a) if a.len() <= 5 => {
                        let mut bands = Vec::new();
                        for (i, band) in a.iter().enumerate() {
                            let bp = format!("{op}.bands[{i}]");
                            if let Some(bo) = v.obj(&bp, band) {
                                v.only(&bp, bo, &["from", "color"]);
                                let from =
                                    v.num(&format!("{bp}.from"), bo.get("from").unwrap_or(&Value::Null), -1e9, 1e9);
                                let color =
                                    v.color(&format!("{bp}.color"), bo.get("color").unwrap_or(&Value::Null), false);
                                if let (Some(f), Some(c)) = (from, color) {
                                    bands.push(serde_json::json!({"from": f, "color": c}));
                                }
                            }
                        }
                        om.insert("bands".into(), Value::Array(bands));
                    }
                    _ => v.err(&format!("{op}.bands"), "must be a list of at most 5 bands"),
                }
            }
        }
        "chart" => {
            int(v, &mut om, "hours", 1, 168);
            choice(v, &mut om, "style", &["line", "area", "bar"]);
        }
        "list" => {
            choice(v, &mut om, "filter", &["active", "inactive", "unavailable"]);
            text(v, &mut om, "empty", 60);
        }
        "glance" => {
            int(v, &mut om, "columns", 2, 8);
            flag(v, &mut om, "show_name");
            flag(v, &mut om, "show_state");
        }
        "button" => {
            if let Some(i) = opts.get("icon")
                && let Some(i) = icon_name(v, &format!("{op}.icon"), i)
            {
                om.insert("icon".into(), i.into());
            }
            flag(v, &mut om, "show_state");
        }
        "area" => match opts.get("area").and_then(Value::as_str) {
            Some(a)
                if !a.is_empty()
                    && a.len() <= 64
                    && a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') =>
            {
                om.insert("area".into(), a.into());
            }
            Some(_) => v.err(&format!("{op}.area"), "must be an area id like living_room"),
            None => v.err(&format!("{op}.area"), "is required"),
        },
        "weather" => {
            choice(v, &mut om, "forecast", &["daily", "hourly", "none"]);
            int(v, &mut om, "days", 1, 7);
        }
        "markdown" => match opts.get("text").and_then(Value::as_str) {
            Some(t) => match check_template_len(t, MAX_MARKDOWN_LEN) {
                Ok(_) => {
                    om.insert("text".into(), t.into());
                }
                Err(e) => v.err(&format!("{op}.text"), e),
            },
            None => v.err(&format!("{op}.text"), "is required"),
        },
        "logbook" => {
            int(v, &mut om, "hours", 1, 168);
            int(v, &mut om, "limit", 3, 50);
        }
        "statistic" => {
            choice(v, &mut om, "stat", &["mean", "min", "max", "change", "current"]);
            int(v, &mut om, "hours", 1, 168);
            text(v, &mut om, "unit", 8);
            flag(v, &mut om, "graph");
        }
        "alarm-panel" => {
            if let Some(m) = opts.get("modes") {
                let names: Vec<&str> = m.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let ok = m
                    .as_array()
                    .is_some_and(|a| !a.is_empty() && a.len() <= ALARM_MODES.len() && names.len() == a.len())
                    && names.iter().all(|n| ALARM_MODES.contains(n))
                    && names.iter().collect::<std::collections::BTreeSet<_>>().len() == names.len();
                if ok {
                    om.insert("modes".into(), m.clone());
                } else {
                    v.err(&format!("{op}.modes"), "must list home, away, night, vacation and/or custom_bypass");
                }
            }
        }
        "plugin" => {
            for key in ["plugin_id", "page_id"] {
                match opts.get(key).and_then(Value::as_str) {
                    Some(s)
                        if if key == "page_id" {
                            crate::plugin_ui::slug(s)
                        } else {
                            s.len() <= 128 && s.split('.').count() >= 2 && s.split('.').all(crate::plugin_ui::slug)
                        } =>
                    {
                        om.insert(key.into(), s.into());
                    }
                    _ => v.err(&format!("{op}.{key}"), "a valid plugin/page id is required"),
                }
            }
        }
        "code" => {
            // A code card placed by id (docs/code-cards.md); what it may do comes from the card
            // and the viewer, never from the dashboard.
            match opts.get("card") {
                Some(Value::String(id)) if crate::code_card::valid_id(id) => {
                    om.insert("card".into(), id.clone().into());
                }
                Some(_) => v.err(&format!("{op}.card"), "must be a code card's id"),
                None => v.err(&format!("{op}.card"), "is required"),
            }
            if let Some(c) = opts.get("config") {
                let max = crate::code_card::MAX_CONFIG;
                if c.is_object() && serde_json::to_string(c).is_ok_and(|s| s.len() <= max) {
                    om.insert("config".into(), c.clone());
                } else {
                    v.err(&format!("{op}.config"), format!("must be an object of at most {max} bytes as JSON"));
                }
            }
        }
        "calendar" | "coming-up" => crate::dashboard_calendar::check_options(v, &op, &ty, opts, &mut om),
        "clock" => {
            choice(v, &mut om, "style", &["digital", "analog"]);
            flag(v, &mut om, "seconds");
            flag(v, &mut om, "date");
            if let Some(z) = opts.get("time_zone") {
                match z.as_str() {
                    Some(s) if valid_time_zone(s) => {
                        om.insert("time_zone".into(), s.into());
                    }
                    _ => v.err(&format!("{op}.time_zone"), "must be a time zone like Europe/Paris"),
                }
            }
        }
        "value-text" => {
            match opts.get("template").and_then(Value::as_str) {
                Some(t) => match check_template(t) {
                    Ok(_) => {
                        om.insert("template".into(), t.into());
                    }
                    Err(e) => v.err(&format!("{op}.template"), e),
                },
                None => v.err(&format!("{op}.template"), "is required"),
            }
            if let Some(s) = opts.get("size")
                && let Some(s) = v.choice(&format!("{op}.size"), s, &["s", "m", "l"])
            {
                om.insert("size".into(), s.into());
            }
        }
        "image" => {
            if let Some(f) = opts.get("fit")
                && let Some(f) = v.choice(&format!("{op}.fit"), f, &["cover", "contain"])
            {
                om.insert("fit".into(), f.into());
            }
            // A camera: `auto` shows a snapshot that refreshes; `live` plays the video.
            if let Some(c) = opts.get("camera_view")
                && let Some(c) = v.choice(&format!("{op}.camera_view"), c, &["auto", "live"])
            {
                om.insert("camera_view".into(), c.into());
            }
            // Artwork from an installed theme pack, by the id of its re-encoded image. A pack's own
            // template names a file of the pack (`assets/…`), rewritten to its id when installed.
            if let Some(a) = opts.get("asset") {
                match a.as_str() {
                    Some(s) if valid_asset_ref(s) => {
                        om.insert("asset".into(), s.into());
                    }
                    _ => v.err(
                        &format!("{op}.asset"),
                        "must be an installed theme-pack image (asset:<id>), or in a pack's template a PNG, WebP or JPEG inside the pack (assets/…); URLs are never allowed",
                    ),
                }
            }
            choice(v, &mut om, "layout", IMAGE_LAYOUTS);
            text(v, &mut om, "subtitle", MAX_SUBTITLE_LEN);
        }
        "button-row" => choice(v, &mut om, "layout", ACTION_LAYOUTS),
        _ => {}
    }
    if !om.is_empty() {
        m.insert("options".into(), Value::Object(om));
    }

    let mut acts = Vec::new();
    if let Some(a) = o.get("actions") {
        match a {
            Value::Array(list) if list.len() <= MAX_ACTIONS => {
                for (i, x) in list.iter().enumerate() {
                    if let Some(act) = action(v, &format!("{path}.actions[{i}]"), x) {
                        acts.push(act);
                    }
                }
            }
            _ => v.err(&format!("{path}.actions"), format!("must be a list of at most {MAX_ACTIONS} actions")),
        }
    }
    if ty == "button-row" && acts.is_empty() {
        v.err(&format!("{path}.actions"), "a button-row card needs at least one action");
    }
    if !acts.is_empty() {
        m.insert("actions".into(), Value::Array(acts));
    }
    for k in ["tap_action", "hold_action"] {
        let Some(t) = o.get(k) else { continue };
        if !TAP_TYPES.contains(&ty.as_str()) {
            v.err(
                &format!("{path}.{k}"),
                format!("a {ty} card has its own controls (tap actions are for {})", TAP_TYPES.join(", ")),
            );
        } else if let Some(t) = tap(v, &format!("{path}.{k}"), t, ent.as_deref()) {
            m.insert(k.into(), t);
        }
    }
    if let Some(c) = o.get("visible")
        && let Some(c) = conditions(v, &format!("{path}.visible"), c)
    {
        m.insert("visible".into(), c);
    }
    if let Some(t) = o.get("theme_overrides") {
        match validate_override(t, &format!("{path}.theme_overrides")) {
            Ok(x) => {
                m.insert("theme_overrides".into(), x);
            }
            Err(e) => v.errors.extend(e),
        }
    }
    Some(Value::Object(m))
}

/// Validate and normalize a dashboard.
pub fn validate_dashboard(input: &Value) -> Result<Value, Vec<String>> {
    let mut v = V::new();
    let size = serde_json::to_vec(input).map(|b| b.len()).unwrap_or(usize::MAX);
    if size > MAX_DASHBOARD_BYTES {
        return Err(vec![format!("dashboard: {size} bytes is larger than the {MAX_DASHBOARD_BYTES}-byte limit")]);
    }
    let Some(o) = v.obj("dashboard", input) else { return Err(v.errors) };
    v.only(
        "dashboard",
        o,
        &["format", "id", "title", "title_mark", "icon", "theme", "theme_overrides", "columns", "badges", "sections"],
    );
    let mut out = Map::new();
    match crate::dashboard_theme::whole_number(o.get("format").unwrap_or(&Value::Null)).map(|n| n as u64) {
        Some(DASHBOARD_FORMAT) => {
            out.insert("format".into(), DASHBOARD_FORMAT.into());
        }
        _ => v.err("format", format!("must be {DASHBOARD_FORMAT}")),
    }
    match o.get("id").and_then(Value::as_str) {
        Some(id) if slug(id, 40) => {
            out.insert("id".into(), id.into());
        }
        _ => v.err("id", "must be 1–40 lowercase letters, numbers, - or _"),
    }
    if let Some(t) = v.text("title", o.get("title").unwrap_or(&Value::Null), 1, 60) {
        out.insert("title".into(), t.into());
    }
    // The span of the title a theme colors (crate::theme_text). Plain text only; a span the
    // title no longer contains is kept but marks nothing.
    if let Some(m) = o.get("title_mark")
        && let Some(m) = crate::theme_text::text_field(&mut v, "title_mark", m, crate::theme_text::MAX_TITLE_MARK_LEN)
    {
        out.insert("title_mark".into(), m.into());
    }
    if let Some(i) = o.get("icon") {
        match i.as_str() {
            Some(s) if valid_icon(s) => {
                out.insert("icon".into(), s.into());
            }
            _ => v.err("icon", "must be an icon name"),
        }
    }
    match o.get("theme") {
        None | Some(Value::Null) => {}
        Some(Value::String(r)) if valid_theme_ref(r) => {
            out.insert("theme".into(), r.clone().into());
        }
        Some(_) => v.err("theme", "must be pack:<package id>/<theme id>, user:<theme id> or null"),
    }
    if let Some(t) = o.get("theme_overrides") {
        match validate_override(t, "theme_overrides") {
            Ok(x) => {
                out.insert("theme_overrides".into(), x);
            }
            Err(e) => v.errors.extend(e),
        }
    }
    if let Some(c) = o.get("columns")
        && let Some(c) = v.int("columns", c, 1, 4)
    {
        out.insert("columns".into(), c.into());
    }
    if let Some(b) = o.get("badges")
        && let Some(b) = badges(&mut v, "badges", b)
    {
        out.insert("badges".into(), b);
    }
    let mut sections = Vec::new();
    let mut total = 0;
    let mut card_ids = std::collections::BTreeSet::new();
    match o.get("sections") {
        Some(Value::Array(list)) if list.len() <= MAX_SECTIONS => {
            let mut sec_ids = std::collections::BTreeSet::new();
            for (si, s) in list.iter().enumerate() {
                let sp = format!("sections[{si}]");
                let Some(so) = v.obj(&sp, s) else { continue };
                v.only(
                    &sp,
                    so,
                    &["id", "title", "columns", "span", "icon", "badges", "visible", "theme_overrides", "cards"],
                );
                let mut sm = Map::new();
                match so.get("id").and_then(Value::as_str) {
                    Some(id) if slug(id, 40) => {
                        if !sec_ids.insert(id.to_owned()) {
                            v.err(&format!("{sp}.id"), "duplicate section id");
                        }
                        sm.insert("id".into(), id.into());
                    }
                    _ => v.err(&format!("{sp}.id"), "must be 1–40 lowercase letters, numbers, - or _"),
                }
                if let Some(t) = so.get("title")
                    && let Some(t) = v.text(&format!("{sp}.title"), t, 0, 60)
                {
                    sm.insert("title".into(), t.into());
                }
                let cols = match so.get("columns") {
                    Some(c) => v.int(&format!("{sp}.columns"), c, 2, 12).unwrap_or(6),
                    None => 6,
                };
                sm.insert("columns".into(), cols.into());
                if let Some(s) = so.get("span")
                    && let Some(s) = v.int(&format!("{sp}.span"), s, 1, 4)
                {
                    sm.insert("span".into(), s.into());
                }
                if let Some(i) = so.get("icon")
                    && let Some(i) = icon_name(&mut v, &format!("{sp}.icon"), i)
                {
                    sm.insert("icon".into(), i.into());
                }
                if let Some(b) = so.get("badges")
                    && let Some(b) = badges(&mut v, &format!("{sp}.badges"), b)
                {
                    sm.insert("badges".into(), b);
                }
                if let Some(c) = so.get("visible")
                    && let Some(c) = conditions(&mut v, &format!("{sp}.visible"), c)
                {
                    sm.insert("visible".into(), c);
                }
                if let Some(t) = so.get("theme_overrides") {
                    match validate_override(t, &format!("{sp}.theme_overrides")) {
                        Ok(x) => {
                            sm.insert("theme_overrides".into(), x);
                        }
                        Err(e) => v.errors.extend(e),
                    }
                }
                let mut cards = Vec::new();
                match so.get("cards") {
                    Some(Value::Array(cl)) if cl.len() <= MAX_CARDS_PER_SECTION => {
                        total += cl.len();
                        for (ci, c) in cl.iter().enumerate() {
                            if let Some(c) = card(&mut v, &format!("{sp}.cards[{ci}]"), c) {
                                if let Some(id) = c.get("id").and_then(Value::as_str)
                                    && !card_ids.insert(id.to_owned())
                                {
                                    v.err(&format!("{sp}.cards[{ci}].id"), "duplicate card id");
                                }
                                cards.push(c);
                            }
                        }
                    }
                    None => {}
                    _ => v.err(
                        &format!("{sp}.cards"),
                        format!("must be a list of at most {MAX_CARDS_PER_SECTION} cards"),
                    ),
                }
                sm.insert("cards".into(), Value::Array(cards));
                sections.push(Value::Object(sm));
            }
        }
        _ => v.err("sections", format!("must be a list of at most {MAX_SECTIONS} sections")),
    }
    if total > MAX_CARDS {
        v.err("sections", format!("at most {MAX_CARDS} cards in a dashboard"));
    }
    out.insert("sections".into(), Value::Array(sections));
    if v.errors.is_empty() { Ok(Value::Object(out)) } else { Err(v.errors) }
}

/// Services an alarm-panel card can call: arm in each of its modes, and disarm. All sensitive.
pub fn alarm_services(card: &Value) -> Vec<String> {
    let modes: Vec<&str> = match card.pointer("/options/modes").and_then(Value::as_array) {
        Some(a) => a.iter().filter_map(Value::as_str).collect(),
        None => vec!["home", "away"],
    };
    let mut out: Vec<String> = modes.iter().map(|m| format!("alarm_control_panel.alarm_arm_{m}")).collect();
    out.push("alarm_control_panel.alarm_disarm".into());
    out
}

/// Every image reference in a dashboard's cards (`options.asset`), in order, deduplicated.
pub fn card_assets(d: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in d.get("sections").and_then(Value::as_array).into_iter().flatten() {
        for c in s.get("cards").and_then(Value::as_array).into_iter().flatten() {
            if let Some(a) = c.pointer("/options/asset").and_then(Value::as_str)
                && !out.iter().any(|x| x == a)
            {
                out.push(a.to_owned());
            }
        }
    }
    out
}

/// Point a pack template's `assets/…` card images at the re-encoded images' `asset:<id>`s.
pub fn rewrite_card_assets(d: &mut Value, map: &std::collections::BTreeMap<String, String>) {
    for s in d.get_mut("sections").and_then(Value::as_array_mut).into_iter().flatten() {
        for c in s.get_mut("cards").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(a) = c.pointer_mut("/options/asset")
                && let Some(id) = a.as_str().and_then(|s| map.get(s))
            {
                *a = Value::String(format!("asset:{id}"));
            }
        }
    }
}

/// Every service a dashboard's cards can call, for the consent sheet of a template shipped in
/// a pack: button-row actions, tap/hold calls and alarm panels. `(service, sensitive)`,
/// deduplicated.
pub fn dashboard_actions(d: &Value) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut add = |svc: &str, sensitive: bool| match out.iter_mut().find(|(x, _)| x == svc) {
        Some((_, s)) => *s |= sensitive,
        None => out.push((svc.to_owned(), sensitive)),
    };
    for s in d.get("sections").and_then(Value::as_array).into_iter().flatten() {
        for c in s.get("cards").and_then(Value::as_array).into_iter().flatten() {
            let calls = c.get("actions").and_then(Value::as_array).into_iter().flatten().chain(
                ["tap_action", "hold_action"]
                    .into_iter()
                    .filter_map(|k| c.get(k))
                    .filter(|t| t.get("action").and_then(Value::as_str) == Some("call"))
                    .filter_map(|t| t.get("call")),
            );
            for a in calls {
                if let Some(svc) = a.get("service").and_then(Value::as_str) {
                    let targets: Vec<&str> = a
                        .pointer("/target/entity_id")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect();
                    add(svc, is_sensitive_action(svc, &targets));
                }
            }
            if c.get("type").and_then(Value::as_str) == Some("alarm-panel") {
                for svc in alarm_services(c) {
                    add(&svc, true);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> Value {
        json!({
            "format": 1, "id": "home", "title": "Home",
            "sections": [{"id": "living", "title": "Living room", "cards": [
                {"id": "c1", "type": "tile", "entity": "light.ceiling"},
                {"id": "c2", "type": "value-text", "w": 2, "options": {"template": "It is {{ state(sensor.temp) | round(1) }}° in {{ name(sensor.temp) | lower }}"}},
                {"id": "c3", "type": "button-row", "actions": [{"label": "All off", "service": "light.turn_off", "target": {"entity_id": ["light.ceiling"]}}]},
            ]}]
        })
    }

    #[test]
    fn valid_dashboard() {
        let d = validate_dashboard(&base()).unwrap();
        assert_eq!(d["sections"][0]["cards"][0]["w"], 1);
        assert_eq!(dashboard_actions(&d), vec![("light.turn_off".to_string(), false)]);
    }

    #[test]
    fn rejects() {
        let cases: Vec<(&str, Value)> = vec![
            ("/sections/0/cards/0/type", json!("iframe")),
            ("/sections/0/cards/0/entity", json!("not an id")),
            ("/sections/0/cards/1/options/template", json!("{{ states.sensor.temp }}")),
            ("/sections/0/cards/1/options/template", json!("{{ state(sensor.temp) | safe }}")),
            ("/sections/0/cards/1/options/template", json!("{% for x in y %}")),
            ("/sections/0/cards/1/options/template", json!("{{ state(sensor.temp) ")),
            ("/sections/0/cards/2/actions/0/service", json!("lock.unlock")),
            ("/sections/0/cards/2/actions/0/target", json!({"entity_id": "all"})),
            ("/sections/0/cards/2/actions/0/target", json!({"area_id": ["kitchen"]})),
            ("/sections/0/cards/2/actions/0/data", json!({"x": {"nested": true}})),
            ("/sections/0/cards/0/w", json!(13)),
            ("/theme", json!("https://evil.example/theme.json")),
            ("/sections/0/cards/0/html", json!("<script>")),
        ];
        for (ptr, val) in cases {
            let mut d = base();
            let (parent, key) = ptr.rsplit_once('/').unwrap();
            let target = if parent.is_empty() { &mut d } else { d.pointer_mut(parent).unwrap() };
            target.as_object_mut().unwrap().insert(key.to_string(), val.clone());
            assert!(validate_dashboard(&d).is_err(), "{ptr} = {val} should be rejected");
        }
    }

    /// v0.3 review L5: the server and the UI must agree on what's blank and what's a whole
    /// number, or the owner can save something the UI then refuses to re-save (or the reverse).
    #[test]
    fn agrees_with_the_ui_validator() {
        for (ptr, val) in [
            ("/title", json!("\u{feff}")),
            ("/title", json!(" \u{feff} ")),
            ("/sections/0/cards/2/actions/0/label", json!("\u{feff}")),
        ] {
            let mut d = base();
            *d.pointer_mut(ptr).unwrap() = val.clone();
            assert!(validate_dashboard(&d).is_err(), "{ptr} = {val:?} should be blank");
        }
        let mut d = base();
        d["title"] = json!("\u{feff}Home\u{feff}");
        d["sections"][0]["cards"][1]["w"] = serde_json::from_str("2.0").unwrap();
        d["format"] = serde_json::from_str("1e0").unwrap();
        let d = validate_dashboard(&d).unwrap();
        assert_eq!(d["title"], "Home");
        assert_eq!(d["sections"][0]["cards"][1]["w"], 2);
        let mut d = base();
        d["sections"][0]["cards"][1]["w"] = json!(2.5);
        assert!(validate_dashboard(&d).is_err());
    }

    #[test]
    fn sensitive_actions_need_confirm() {
        let mut d = base();
        d["sections"][0]["cards"][2]["actions"][0] = json!({"label": "Unlock", "service": "lock.unlock", "target": {"entity_id": ["lock.front_door"]}, "confirm": true});
        let ok = validate_dashboard(&d).unwrap();
        assert_eq!(dashboard_actions(&ok), vec![("lock.unlock".to_string(), true)]);
    }

    /// v0.3 review M4: `data` can't widen the call, and sensitivity is by domain.
    #[test]
    fn action_data_cannot_carry_targets_and_sensitivity_is_by_domain() {
        for key in TARGET_KEYS {
            let mut d = base();
            d["sections"][0]["cards"][2]["actions"][0] = json!({
                "label": "Lights", "service": "light.turn_on",
                "target": {"entity_id": ["light.ceiling"]}, "data": {*key: "garage"}
            });
            let e = validate_dashboard(&d).unwrap_err();
            assert!(e.iter().any(|m| m.contains(&format!("data.{key}"))), "{key}: {e:?}");
        }
        // Equivalents the old service denylist missed now need confirm: true.
        for (svc, target) in [
            ("cover.set_cover_position", "cover.garage_door"),
            ("valve.set_valve_position", "valve.main"),
            ("button.press", "button.garage_opener"),
            ("homeassistant.turn_on", "lock.front_door"),
            ("switch.turn_on", "lock.front_door"),
        ] {
            let mut d = base();
            d["sections"][0]["cards"][2]["actions"][0] =
                json!({"label": "Go", "service": svc, "target": {"entity_id": [target]}, "data": {"position": 100}});
            assert!(validate_dashboard(&d).is_err(), "{svc} on {target} must need confirm");
            d["sections"][0]["cards"][2]["actions"][0]["confirm"] = json!(true);
            validate_dashboard(&d).unwrap_or_else(|e| panic!("{svc}: {e:?}"));
        }
        // Making things safer needs no confirmation.
        let mut d = base();
        d["sections"][0]["cards"][2]["actions"][0] =
            json!({"label": "Lock", "service": "lock.lock", "target": {"entity_id": ["lock.front_door"]}});
        validate_dashboard(&d).unwrap();
    }

    #[test]
    fn caps() {
        let cards: Vec<Value> =
            (0..61).map(|i| json!({"id": format!("c{i}"), "type": "tile", "entity": "light.x"})).collect();
        let d = json!({"format": 1, "id": "big", "title": "Big", "sections": [{"id": "s", "cards": cards}]});
        assert!(validate_dashboard(&d).is_err());
        let huge = json!({"format": 1, "id": "huge", "title": "x".repeat(300_000), "sections": []});
        assert!(validate_dashboard(&huge).is_err());
    }

    #[test]
    fn image_cards_show_pack_artwork() {
        let id = "b".repeat(64);
        let d = json!({"format": 1, "id": "art", "title": "Art", "sections": [{"id": "s", "cards": [
            {"id": "hero", "type": "image", "title": "Home", "options": {"asset": "assets/window.webp", "layout": "hero", "subtitle": "Golden hour"}},
            {"id": "again", "type": "image", "options": {"asset": "assets/window.webp"}},
            {"id": "cam", "type": "image", "entity": "camera.porch"},
        ]}]});
        let mut d = validate_dashboard(&d).unwrap();
        assert_eq!(d["sections"][0]["cards"][0]["options"]["layout"], "hero");
        assert_eq!(card_assets(&d), vec!["assets/window.webp".to_owned()]);
        let map = std::collections::BTreeMap::from([("assets/window.webp".to_owned(), id.clone())]);
        rewrite_card_assets(&mut d, &map);
        assert_eq!(card_assets(&d), vec![format!("asset:{id}")]);
        // Without artwork an image card still needs a device.
        let bare = json!({"format": 1, "id": "art", "title": "Art", "sections": [{"id": "s", "cards": [
            {"id": "hero", "type": "image", "options": {"layout": "hero"}},
        ]}]});
        assert!(validate_dashboard(&bare).unwrap_err().iter().any(|e| e.contains("entity")));
    }

    #[test]
    fn button_rows_draw_big_tiles() {
        let d = json!({"format": 1, "id": "t", "title": "T", "sections": [{"id": "s", "cards": [
            {"id": "scenes", "type": "button-row", "options": {"layout": "tiles"}, "actions": [
                {"label": "Morning", "subtitle": "Lights up, blinds open", "icon": "sun", "service": "scene.turn_on", "target": {"entity_id": "scene.morning"}},
            ]},
        ]}]});
        let out = validate_dashboard(&d).unwrap();
        let card = &out["sections"][0]["cards"][0];
        assert_eq!(card["options"]["layout"], "tiles");
        assert_eq!(card["actions"][0]["subtitle"], "Lights up, blinds open");
        for (bad, why) in [
            (json!({"layout": "hero"}), "layout"),
            (json!({"layout": "grid"}), "layout"),
            (json!({"subtitle": "x"}), "subtitle"),
        ] {
            let mut d = d.clone();
            d["sections"][0]["cards"][0]["options"] = bad;
            assert!(validate_dashboard(&d).unwrap_err().iter().any(|e| e.contains(why)));
        }
        for sub in [json!(""), json!("x".repeat(41)), json!("a\u{7}b"), json!(3)] {
            let mut d = d.clone();
            d["sections"][0]["cards"][0]["actions"][0]["subtitle"] = sub;
            assert!(validate_dashboard(&d).is_err());
        }
    }

    /// The same cases run in web/src/dashboards/lovelace.test.ts, so both validators agree.
    #[test]
    fn shared_parity_cases() {
        let doc: Value = serde_json::from_str(include_str!("../tests/fixtures/dashboards/parity.json")).unwrap();
        let wrap = |cards: Value| json!({"format": 1, "id": "p", "title": "Parity", "sections": [{"id": "s", "cards": cards}]});
        validate_dashboard(&wrap(doc["accept_cards"].clone())).unwrap_or_else(|e| panic!("accept_cards: {e:#?}"));
        let mut d = json!({"format": 1, "id": "p", "title": "P", "sections": doc["accept_sections"].clone()});
        for (k, x) in doc["accept_dashboard"].as_object().unwrap() {
            d[k] = x.clone();
        }
        validate_dashboard(&d).unwrap_or_else(|e| panic!("accept_sections/accept_dashboard: {e:#?}"));
        for c in doc["reject_cards"].as_array().unwrap() {
            assert!(validate_dashboard(&wrap(json!([c["card"]]))).is_err(), "should refuse: {}", c["why"]);
        }
        for c in doc["reject_sections"].as_array().unwrap() {
            let d = json!({"format": 1, "id": "p", "title": "P", "sections": [c["section"]]});
            assert!(validate_dashboard(&d).is_err(), "should refuse: {}", c["why"]);
        }
        for c in doc["reject_dashboards"].as_array().unwrap() {
            let mut d = wrap(json!([]));
            for (k, x) in c["fields"].as_object().unwrap() {
                d[k] = x.clone();
            }
            assert!(validate_dashboard(&d).is_err(), "should refuse: {}", c["why"]);
        }
    }

    /// JSON equality where 400 and 400.0 are the same number.
    fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
        match (a, b) {
            (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
            (Some(Value::Array(x)), Some(Value::Array(y))) => {
                x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(Some(p), Some(q)))
            }
            (Some(Value::Object(x)), Some(Value::Object(y))) => {
                x.len() == y.len() && x.iter().all(|(k, p)| same(Some(p), y.get(k)))
            }
            (x, y) => x == y,
        }
    }

    /// The web demo's showcase dashboards and themes pass the server's rules too.
    #[test]
    fn web_showcase_is_valid() {
        let doc: Value = serde_json::from_str(include_str!("../../../web/src/dashboards/demo/showcase.json")).unwrap();
        for t in doc["themes"].as_array().unwrap() {
            crate::dashboard_theme::validate_theme(t, None).unwrap_or_else(|e| panic!("theme {}: {e:#?}", t["id"]));
        }
        for d in doc["dashboards"].as_array().unwrap() {
            let ok = validate_dashboard(d).unwrap_or_else(|e| panic!("dashboard {}: {e:#?}", d["id"]));
            // Normalizing keeps every card and section field the UI relies on.
            for (s, so) in d["sections"].as_array().unwrap().iter().zip(ok["sections"].as_array().unwrap()) {
                for k in ["span", "icon", "badges", "visible"] {
                    assert!(same(s.get(k), so.get(k)), "{} section {} {k}", d["id"], s["id"]);
                }
                for (c, co) in s["cards"].as_array().unwrap().iter().zip(so["cards"].as_array().unwrap()) {
                    for k in ["tap_action", "hold_action", "visible", "options", "entities"] {
                        assert!(
                            same(c.get(k), co.get(k)),
                            "{} card {} {k}: {:?} vs {:?}",
                            d["id"],
                            c["id"],
                            c.get(k),
                            co.get(k)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn alarm_panels_and_tap_calls_are_listed_for_consent() {
        let d = json!({"format": 1, "id": "d", "title": "D", "sections": [{"id": "s", "cards": [
            {"id": "a", "type": "alarm-panel", "entity": "alarm_control_panel.home", "options": {"modes": ["night", "custom_bypass", "vacation"]}},
            {"id": "b", "type": "button", "hold_action": {"action": "call", "call": {"label": "Open", "service": "switch.turn_on", "target": {"entity_id": ["lock.front_door"]}, "confirm": true}}},
        ]}]});
        let ok = validate_dashboard(&d).unwrap();
        assert_eq!(
            dashboard_actions(&ok),
            vec![
                ("alarm_control_panel.alarm_arm_night".to_string(), true),
                ("alarm_control_panel.alarm_arm_custom_bypass".to_string(), true),
                ("alarm_control_panel.alarm_arm_vacation".to_string(), true),
                ("alarm_control_panel.alarm_disarm".to_string(), true),
                ("switch.turn_on".to_string(), true),
            ]
        );
    }

    #[test]
    fn templates() {
        assert_eq!(check_template("plain text").unwrap(), Vec::<String>::new());
        assert_eq!(check_template("{{ attr(light.a, brightness) }}").unwrap(), vec!["light.a"]);
        for bad in [
            "{{ }}",
            "{{ state(x) }}",
            "}} oops",
            "{{ state(light.a) | round(9) }}",
            "{{ state(light.a) | e }}",
            "{{ {{ }} }}",
        ] {
            assert!(check_template(bad).is_err(), "{bad}");
        }
    }
}
