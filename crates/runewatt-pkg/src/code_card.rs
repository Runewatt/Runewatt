//! Code cards (docs/code-cards.md): dashboard cards written in JavaScript, stored on their own
//! and placed on dashboards by id.
//!
//! A card declares what it reads (entity globs, the token grammar) and the services it calls.
//! Those become its token's scopes, intersected with the viewer's, so this check is what a card
//! can ever ask for: sensitive services are refused outright. The UI has a mirror of these rules
//! (`web/src/codecards/model.ts`); both run `tests/fixtures/code-cards/parity.json`.

use crate::dashboard::is_sensitive_service;
use serde_json::{Map, Value};

/// Largest card source (bytes of UTF-8).
pub const MAX_SOURCE: usize = 64 * 1024;
/// Most entries in `reads`, and in `calls`.
pub const MAX_GRANTS: usize = 32;
/// Rows a card is tall when it doesn't say.
pub const DEFAULT_HEIGHT: u64 = 2;

pub(crate) const KEYS: &[&str] = &["id", "name", "source", "reads", "calls", "height"];

/// Domains whose services act beyond the entity they name: they run other things (automations,
/// scripts, scenes, a button's automations, a spoken command) or send something out of the home
/// (notifications, MQTT, HTTP, downloads). A code card can't call them, whatever it targets.
pub const INDIRECT_DOMAINS: &[&str] = &[
    "automation",
    "script",
    "scene",
    "input_button",
    "notify",
    "tts",
    "conversation",
    "assist_satellite",
    "mqtt",
    "rest_command",
    "shell_command",
    "downloader",
    "python_script",
    "pyscript",
    "webhook",
];
/// Single services that do the same: a speaker fetching a URL or taking over others, a remote
/// sending any code, an event or to-do item written to an account elsewhere, firmware installed.
pub const INDIRECT_SERVICES: &[&str] = &[
    "media_player.play_media",
    "media_player.join",
    "remote.send_command",
    "remote.learn_command",
    "calendar.create_event",
    "todo.add_item",
    "todo.update_item",
    "update.install",
];

/// Whether `service` (`domain.service`) acts beyond its target, so no code card may call it.
pub fn acts_beyond_target(service: &str) -> bool {
    INDIRECT_SERVICES.contains(&service) || service.split_once('.').is_some_and(|(d, _)| INDIRECT_DOMAINS.contains(&d))
}

/// Most bytes of the `config` a dashboard hands a code card, as JSON.
pub const MAX_CONFIG: usize = 4096;

/// A card's id: 1–40 lowercase letters, digits, `-` or `_`, starting with a letter or digit.
pub fn valid_id(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=40).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

/// An entity glob as tokens take them: lowercase `[a-z0-9_.]`, an optional single trailing `*`.
fn valid_glob(s: &str) -> bool {
    let body = s.strip_suffix('*').unwrap_or(s);
    !s.is_empty()
        && s.len() <= 255
        && body.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'.')
}

/// A service as `domain.service`, both lowercase `[a-z0-9_]`.
fn valid_service(s: &str) -> bool {
    let part = |p: &str| !p.is_empty() && p.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
    s.len() <= 255 && s.split_once('.').is_some_and(|(d, n)| part(d) && part(n))
}

/// A list of distinct strings, each passing `ok`.
fn list(
    field: &str,
    v: Option<&Value>,
    ok: impl Fn(&str) -> Result<(), String>,
    errors: &mut Vec<String>,
) -> Vec<String> {
    let Some(v) = v else { return Vec::new() };
    let Some(a) = v.as_array() else {
        errors.push(format!("{field}: must be a list"));
        return Vec::new();
    };
    if a.len() > MAX_GRANTS {
        errors.push(format!("{field}: at most {MAX_GRANTS}"));
    }
    let mut out: Vec<String> = Vec::new();
    for (i, x) in a.iter().enumerate() {
        match x.as_str() {
            Some(s) => match ok(s) {
                Ok(()) if out.iter().any(|o| o == s) => errors.push(format!("{field}[{i}]: {s:?} is listed twice")),
                Ok(()) => out.push(s.to_owned()),
                Err(e) => errors.push(format!("{field}[{i}]: {e}")),
            },
            None => errors.push(format!("{field}[{i}]: must be text")),
        }
    }
    out
}

/// Validate and normalize a code card (`height` filled in, lists de-duplicated).
pub fn validate_code_card(input: &Value) -> Result<Value, Vec<String>> {
    let mut errors = Vec::new();
    let Some(o) = input.as_object() else { return Err(vec!["card: must be an object".into()]) };
    for k in o.keys() {
        if !KEYS.contains(&k.as_str()) {
            errors.push(format!("card: unknown key {k:?}"));
        }
    }
    let mut out = Map::new();
    match o.get("id").and_then(Value::as_str) {
        Some(id) if valid_id(id) => {
            out.insert("id".into(), id.into());
        }
        _ => errors.push("id: must be 1–40 lowercase letters, numbers, - or _".into()),
    }
    match o.get("name").and_then(Value::as_str).map(str::trim) {
        Some(n) if !n.is_empty() && n.chars().count() <= 60 && !n.chars().any(char::is_control) => {
            out.insert("name".into(), n.into());
        }
        _ => errors.push("name: must be 1–60 characters".into()),
    }
    match o.get("source").and_then(Value::as_str) {
        Some(s) if s.trim().is_empty() => errors.push("source: is empty".into()),
        Some(s) if s.len() > MAX_SOURCE => errors.push(format!("source: larger than {} KiB", MAX_SOURCE >> 10)),
        Some(s) => {
            out.insert("source".into(), s.into());
        }
        None => errors.push("source: must be text".into()),
    }
    let reads = list(
        "reads",
        o.get("reads"),
        |s| {
            if valid_glob(s) {
                Ok(())
            } else {
                Err(format!("{s:?} isn't an entity pattern like light.* or sensor.kitchen_*"))
            }
        },
        &mut errors,
    );
    let calls = list(
        "calls",
        o.get("calls"),
        |s| {
            if !valid_service(s) {
                Err(format!("{s:?} isn't a service like light.turn_on"))
            } else if is_sensitive_service(s) {
                Err(format!("{s} can't be called from code: use a button that asks to confirm"))
            } else if acts_beyond_target(s) {
                Err(format!("{s} can't be called from code: it runs other things or reaches outside the home"))
            } else {
                Ok(())
            }
        },
        &mut errors,
    );
    out.insert("reads".into(), reads.into());
    out.insert("calls".into(), calls.into());
    match o.get("height") {
        None => {
            out.insert("height".into(), DEFAULT_HEIGHT.into());
        }
        Some(h) => match crate::dashboard_theme::whole_number(h) {
            Some(n @ 1..=6) => {
                out.insert("height".into(), (n as u64).into());
            }
            _ => errors.push("height: must be a whole number from 1 to 6".into()),
        },
    }
    if errors.is_empty() { Ok(Value::Object(out)) } else { Err(errors) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The same cases run in web/src/codecards/model.test.ts, so both validators agree.
    #[test]
    fn shared_parity_cases() {
        let doc: Value = serde_json::from_str(include_str!("../tests/fixtures/code-cards/parity.json")).unwrap();
        for c in doc["accept"].as_array().unwrap() {
            let out = validate_code_card(&c["card"]).unwrap_or_else(|e| panic!("{}: {e:#?}", c["why"]));
            if let Some(want) = c.get("normalized") {
                assert_eq!(&out, want, "{}", c["why"]);
            }
        }
        for c in doc["reject"].as_array().unwrap() {
            assert!(validate_code_card(&c["card"]).is_err(), "should refuse: {}", c["why"]);
        }
    }

    #[test]
    fn the_source_cap_is_in_bytes() {
        let card = |source: String| json!({"id": "c", "name": "C", "source": source});
        assert!(validate_code_card(&card("x".repeat(MAX_SOURCE))).is_ok());
        assert!(validate_code_card(&card("x".repeat(MAX_SOURCE + 1))).is_err());
        // Three bytes each in UTF-8.
        assert!(validate_code_card(&card("€".repeat(MAX_SOURCE / 3 + 1))).is_err());
    }

    #[test]
    fn services_that_act_beyond_their_target_are_refused() {
        for s in [
            "script.turn_on",
            "automation.trigger",
            "scene.turn_on",
            "input_button.press",
            "notify.send_message",
            "media_player.play_media",
            "remote.send_command",
        ] {
            let card = json!({"id": "c", "name": "C", "source": "x", "calls": [s]});
            assert!(validate_code_card(&card).is_err(), "{s}");
        }
        for s in ["media_player.volume_set", "remote.turn_on", "light.turn_on"] {
            let card = json!({"id": "c", "name": "C", "source": "x", "calls": [s]});
            assert!(validate_code_card(&card).is_ok(), "{s}");
        }
    }

    #[test]
    fn every_sensitive_service_is_refused() {
        for s in crate::dashboard::SENSITIVE_SERVICES {
            let card = json!({"id": "c", "name": "C", "source": "x", "calls": [s]});
            assert!(validate_code_card(&card).is_err(), "{s}");
        }
    }
}
