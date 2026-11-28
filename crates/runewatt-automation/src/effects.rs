//! What a dry run's calls would have done to the house, for replays: `light.turn_on` leaves the
//! light `on`, `lock.lock` leaves the lock `locked`, and so on for the common services. Only the
//! state is predicted, not attributes (a brightness, a temperature).
//!
//! A run's effects happen in order. A fixed `delay` moves later effects that far on. A wait
//! (`wait_for_trigger`, `wait_template` that wasn't already true) ends the prediction: a dry run
//! doesn't know when it would have ended, so later effects are left out.

use crate::trace::Trace;
use chrono::{DateTime, Duration as Cd, Utc};
use serde_json::Value;

/// One predicted change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effect {
    pub at: DateTime<Utc>,
    pub entity_id: String,
    pub state: String,
}

/// What a run's calls would have done.
#[derive(Debug, Default)]
pub struct Predicted {
    pub effects: Vec<Effect>,
    /// Calls on entities whose effect isn't known (`climate.set_temperature`, say).
    pub unknown: Vec<String>,
    /// Effects after a wait were left out.
    pub cut_at_wait: bool,
}

/// Predict the effects of the dry run `t`, which would have started at `at`. `current` gives an
/// entity's state at that point (for toggles).
pub fn predict(t: &Trace, at: DateTime<Utc>, current: &dyn Fn(&str) -> Option<String>) -> Predicted {
    let mut out = Predicted::default();
    let mut offset = Cd::zero();
    // States this run already set, so a second toggle flips the first one back.
    let mut set: Vec<(String, String)> = Vec::new();
    for step in &t.steps {
        if step.error.is_some() {
            continue;
        }
        match step.kind {
            "delay" => {
                if let Some(s) = step.detail["seconds"].as_f64().filter(|s| s.is_finite() && *s > 0.0) {
                    offset += Cd::milliseconds((s * 1000.0) as i64);
                }
            }
            "wait" if step.detail.get("dry_run").is_some() => {
                out.cut_at_wait = true;
                break;
            }
            "call" => {
                let Some(action) = step.detail["action"].as_str() else { continue };
                let Some(targets) = step.detail["resolved"].as_array() else { continue };
                let data = &step.detail["data"];
                for e in targets.iter().filter_map(Value::as_str) {
                    let now = set.iter().rev().find(|(id, _)| id == e).map(|(_, s)| s.clone()).or_else(|| current(e));
                    match state_after(action, e, data, now.as_deref(), at + offset) {
                        Some(Some(state)) => {
                            set.push((e.to_owned(), state.clone()));
                            out.effects.push(Effect { at: at + offset, entity_id: e.to_owned(), state });
                        }
                        Some(None) => {}
                        None => {
                            if !out.unknown.iter().any(|u| u == action) {
                                out.unknown.push(action.to_owned());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

const ON_OFF: &[&str] = &[
    "light",
    "switch",
    "fan",
    "input_boolean",
    "siren",
    "humidifier",
    "remote",
    "automation",
    "script",
    "media_player",
];

/// The state `entity_id` has after `action` (`domain.service`). `None`: the effect isn't known;
/// `Some(None)`: the call doesn't change its state (or the entity's state is unknown, for a
/// toggle).
fn state_after(
    action: &str,
    entity_id: &str,
    data: &Value,
    now: Option<&str>,
    at: DateTime<Utc>,
) -> Option<Option<String>> {
    let (_, service) = action.split_once('.')?;
    let domain = entity_id.split_once('.')?.0;
    let s = |v: &str| Some(Some(v.to_owned()));
    let text = |v: &Value| match v {
        Value::String(s) => Some(Some(s.clone())),
        Value::Number(n) => Some(Some(n.to_string())),
        _ => None,
    };
    let flip = |a: &str, b: &str| match now {
        Some(x) if x == a => s(b),
        Some(x) if x == b => s(a),
        _ => Some(None),
    };
    match (domain, service) {
        (d, "turn_on") if ON_OFF.contains(&d) => s("on"),
        (d, "turn_off") if ON_OFF.contains(&d) || d == "climate" => s("off"),
        (d, "toggle") if ON_OFF.contains(&d) => flip("on", "off"),
        ("lock", "lock") => s("locked"),
        ("lock", "unlock") => s("unlocked"),
        ("cover", "open_cover") | ("valve", "open_valve") => s("open"),
        ("cover", "close_cover") | ("valve", "close_valve") => s("closed"),
        ("cover" | "valve", "toggle") => flip("open", "closed"),
        ("input_select" | "select", "select_option") => text(&data["option"]),
        ("input_number" | "number" | "input_text" | "text", "set_value") => text(&data["value"]),
        ("climate", "set_hvac_mode") => text(&data["hvac_mode"]),
        ("input_button" | "button", "press") => s(&runewatt_core::time::isoformat(&at)),
        ("alarm_control_panel", "alarm_disarm") => s("disarmed"),
        ("alarm_control_panel", svc) if svc.starts_with("alarm_arm_") => s(&format!("armed_{}", &svc[10..])),
        ("media_player", "media_play") => s("playing"),
        ("media_player", "media_pause") => s("paused"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::state_after;
    use chrono::{TimeZone, Utc};
    use serde_json::{Value, json};

    fn after(action: &str, e: &str, data: Value, now: Option<&str>) -> Option<Option<String>> {
        state_after(action, e, &data, now, Utc.with_ymd_and_hms(2026, 11, 28, 12, 0, 0).unwrap())
    }

    #[test]
    fn the_common_services_have_known_effects() {
        let s = |v: &str| Some(Some(v.to_owned()));
        assert_eq!(after("homeassistant.turn_on", "switch.kettle", json!({}), None), s("on"));
        assert_eq!(after("light.toggle", "light.hall", json!({}), Some("on")), s("off"));
        assert_eq!(after("light.toggle", "light.hall", json!({}), Some("unavailable")), Some(None));
        assert_eq!(after("cover.toggle", "cover.blinds", json!({}), Some("closed")), s("open"));
        assert_eq!(
            after("alarm_control_panel.alarm_arm_night", "alarm_control_panel.home", json!({}), None),
            s("armed_night")
        );
        assert_eq!(after("input_number.set_value", "input_number.target", json!({"value": 21.5}), None), s("21.5"));
        assert_eq!(after("select.select_option", "select.mode", json!({"option": "eco"}), None), s("eco"));
        assert_eq!(after("climate.turn_off", "climate.hall", json!({}), None), s("off"));
        assert_eq!(after("input_button.press", "input_button.bell", json!({}), None), s("2026-11-28T12:00:00+00:00"));
        assert_eq!(after("climate.set_temperature", "climate.hall", json!({"temperature": 20}), None), None);
        assert_eq!(
            after("climate.turn_on", "climate.hall", json!({}), None),
            None,
            "which mode it turns on to isn't known"
        );
    }
}
