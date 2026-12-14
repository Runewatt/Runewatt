//! The alarm helper (kind `alarm`): an `alarm_control_panel.*` made from the home's own door,
//! window and motion sensors (docs/alarm.md).
//!
//! This file holds the alarm's settings and its state machine. Both are pure: the time and
//! whether a sensor is open are handed in, so every path is tested here. `alarm_run.rs` runs it
//! (services, countdowns, following sensors, keeping its state across restarts) and
//! `alarm_code.rs` keeps and checks the code.
//!
//! The states follow the usual alarm panel's: `disarmed`; `arming` (the exit delay) towards one
//! of `armed_home`, `armed_away`, `armed_night`, `armed_vacation` or `armed_custom_bypass`;
//! `pending` (the entry delay) once one of the mode's sensors opens; and `triggered` for the
//! mode's trigger time, after which it goes back to the mode it was in (or to `disarmed` with
//! `disarm_after_trigger`). A trigger time of 0 keeps it triggered until it's disarmed.

use super::Item;
use chrono::{DateTime, TimeDelta, Utc};
use runewatt_core::EntityId;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

/// An armed mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    Home,
    Away,
    Night,
    Vacation,
    CustomBypass,
}

impl Mode {
    pub(super) const ALL: [Mode; 5] = [Mode::Home, Mode::Away, Mode::Night, Mode::Vacation, Mode::CustomBypass];

    /// How the settings name it (`modes.away`).
    pub(super) fn key(self) -> &'static str {
        match self {
            Mode::Home => "home",
            Mode::Away => "away",
            Mode::Night => "night",
            Mode::Vacation => "vacation",
            Mode::CustomBypass => "custom_bypass",
        }
    }

    /// The entity's state while armed this way.
    pub(super) fn state(self) -> &'static str {
        match self {
            Mode::Home => "armed_home",
            Mode::Away => "armed_away",
            Mode::Night => "armed_night",
            Mode::Vacation => "armed_vacation",
            Mode::CustomBypass => "armed_custom_bypass",
        }
    }

    /// Its `supported_features` bit, as alarm panels number them.
    fn feature(self) -> u64 {
        match self {
            Mode::Home => 1,
            Mode::Away => 2,
            Mode::Night => 4,
            Mode::CustomBypass => 16,
            Mode::Vacation => 32,
        }
    }

    pub(super) fn from_key(k: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.key() == k)
    }
}

/// `supported_features`' bit for `alarm_trigger`.
const TRIGGER_FEATURE: u64 = 8;
/// The usual alarm panel's defaults, in seconds: the exit delay, the entry delay, and how long
/// it stays triggered.
const DEFAULT_ARMING: u64 = 60;
const DEFAULT_DELAY: u64 = 60;
const DEFAULT_TRIGGER: u64 = 120;
/// The longest exit or entry delay, and the longest trigger time.
const MAX_WAIT: u64 = 3600;
const MAX_TRIGGER: u64 = 24 * 3600;
/// The most sensors one mode can watch.
const MAX_SENSORS: usize = 200;

/// One armed mode's settings.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModeSettings {
    pub(super) arming: u64,
    pub(super) delay: u64,
    pub(super) trigger: u64,
    pub(super) sensors: Vec<String>,
}

/// An alarm's settings, read from its (checked) item.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Settings {
    pub(super) modes: Vec<(Mode, ModeSettings)>,
    /// `number` or `text` when it has a code.
    pub(super) code_format: Option<String>,
    pub(super) code_arm_required: bool,
    pub(super) disarm_after_trigger: bool,
    /// After going off, whether a sensor opening again sets it off again (else it stays armed but
    /// quiet until it's disarmed and armed again).
    pub(super) trigger_again: bool,
    /// How long it's triggered when set off by hand (`alarm_trigger`) while disarmed.
    pub(super) trigger_time: u64,
}

fn secs(v: u64) -> TimeDelta {
    TimeDelta::seconds(v as i64)
}

impl Settings {
    pub(super) fn of(item: &Item) -> Settings {
        let n = |m: &Map<String, Value>, k: &str, d: u64| m.get(k).and_then(Value::as_u64).unwrap_or(d);
        let flag = |k: &str, d: bool| item.get(k).and_then(Value::as_bool).unwrap_or(d);
        let modes = item.get("modes").and_then(Value::as_object);
        Settings {
            modes: Mode::ALL
                .into_iter()
                .filter_map(|mode| {
                    let m = modes?.get(mode.key())?.as_object()?;
                    let sensors = m.get("sensors").and_then(Value::as_array).into_iter().flatten();
                    Some((
                        mode,
                        ModeSettings {
                            arming: n(m, "arming_time", DEFAULT_ARMING),
                            delay: n(m, "delay_time", DEFAULT_DELAY),
                            trigger: n(m, "trigger_time", DEFAULT_TRIGGER),
                            sensors: sensors.filter_map(|s| s.as_str().map(str::to_owned)).collect(),
                        },
                    ))
                })
                .collect(),
            code_format: item
                .get("code_hash")
                .and_then(Value::as_str)
                .and_then(|_| item.get("code_format").and_then(Value::as_str).map(str::to_owned)),
            code_arm_required: flag("code_arm_required", true),
            disarm_after_trigger: flag("disarm_after_trigger", false),
            trigger_again: flag("trigger_again", true),
            trigger_time: item.get("trigger_time").and_then(Value::as_u64).unwrap_or(DEFAULT_TRIGGER),
        }
    }

    pub(super) fn mode(&self, mode: Mode) -> Option<&ModeSettings> {
        self.modes.iter().find(|(m, _)| *m == mode).map(|(_, s)| s)
    }

    fn features(&self) -> u64 {
        self.modes.iter().fold(TRIGGER_FEATURE, |f, (m, _)| f | m.feature())
    }

    /// When a trigger that starts now ends (`None`: when it's disarmed).
    fn trigger_ends(t: u64, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        (t > 0).then(|| now + secs(t))
    }
}

/// Seconds from 0 to `max`, `default` when not given.
fn seconds(v: Option<&Value>, default: u64, max: u64, what: &str) -> Result<u64, String> {
    let n = match v {
        None | Some(Value::Null) => return Ok(default),
        Some(v) => v.as_u64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0).map(|f| f as u64)),
    };
    n.filter(|n| *n <= max).ok_or_else(|| format!("{what} must be a whole number of seconds from 0 to {max}"))
}

/// An alarm's settings checked and filled in. A code is never kept as given: only the hash
/// `alarm_code` made of it (`code_hash`), with `code_format`.
pub(super) fn normalize(m: &mut Item) -> Result<(), String> {
    m.remove("code");
    m.remove("remove_code");
    for (k, default) in [("code_arm_required", true), ("disarm_after_trigger", false), ("trigger_again", true)] {
        match m.get(k) {
            None | Some(Value::Null) => {
                m.insert(k.into(), json!(default));
            }
            Some(Value::Bool(_)) => {}
            _ => return Err(format!("{k} must be true or false")),
        }
    }
    let t = seconds(m.get("trigger_time"), DEFAULT_TRIGGER, MAX_TRIGGER, "trigger_time")?;
    m.insert("trigger_time".into(), json!(t));
    match m.get("code_hash") {
        None | Some(Value::Null) => {
            m.remove("code_hash");
            m.insert("code_format".into(), Value::Null);
        }
        Some(Value::String(h)) if h.starts_with("$argon2") && h.len() <= 512 => {
            if !matches!(m.get("code_format").and_then(Value::as_str), Some("number" | "text")) {
                return Err("code_format must be number or text".into());
            }
        }
        _ => return Err("code_hash isn't a code Runewatt kept: give the code as code".into()),
    }
    let given = match m.get("modes") {
        Some(Value::Object(o)) if !o.is_empty() => o.clone(),
        _ => return Err("modes is required: at least one of home, away, night, vacation and custom_bypass".into()),
    };
    let mut modes = Map::new();
    for (k, v) in &given {
        let mode = Mode::from_key(k)
            .ok_or_else(|| format!("{k:?} isn't a mode: use home, away, night, vacation or custom_bypass"))?;
        let v = v.as_object().ok_or_else(|| format!("modes.{k} must be an object"))?;
        let arming = seconds(v.get("arming_time"), DEFAULT_ARMING, MAX_WAIT, &format!("modes.{k}.arming_time"))?;
        let delay = seconds(v.get("delay_time"), DEFAULT_DELAY, MAX_WAIT, &format!("modes.{k}.delay_time"))?;
        let trigger = seconds(v.get("trigger_time"), DEFAULT_TRIGGER, MAX_TRIGGER, &format!("modes.{k}.trigger_time"))?;
        let list = match v.get("sensors") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a
                .iter()
                .map(|e| e.as_str().map(|s| s.trim().to_lowercase()))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| format!("modes.{k}.sensors must be entity ids"))?,
            _ => return Err(format!("modes.{k}.sensors must be a list of entity ids")),
        };
        let mut seen = HashSet::new();
        let list: Vec<String> = list.into_iter().filter(|e| seen.insert(e.clone())).collect();
        if list.len() > MAX_SENSORS {
            return Err(format!("a mode can watch at most {MAX_SENSORS} sensors"));
        }
        if let Some(bad) = list.iter().find(|e| e.parse::<EntityId>().is_err()) {
            return Err(format!("{bad} isn't an entity id"));
        }
        if let Some(bad) = list.iter().find(|e| e.starts_with("alarm_control_panel.")) {
            return Err(format!("{bad} is an alarm: an alarm watches sensors, not other alarms"));
        }
        modes.insert(
            mode.key().into(),
            json!({"arming_time": arming, "delay_time": delay, "trigger_time": trigger, "sensors": list}),
        );
    }
    m.insert("modes".into(), Value::Object(modes));
    Ok(())
}

/// Whether a sensor's state means it's open (or has seen someone): what sets an armed alarm off.
pub(super) fn tripped(state: &str) -> bool {
    matches!(state, "on" | "open" | "opening" | "unlocked" | "unlocking" | "detected")
}

/// Where an alarm is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(super) enum Phase {
    #[default]
    Disarmed,
    /// The exit delay, until `ends`.
    Arming {
        mode: Mode,
        ends: DateTime<Utc>,
    },
    Armed {
        mode: Mode,
    },
    /// The entry delay: a sensor opened while armed in `mode`.
    Pending {
        mode: Mode,
        ends: DateTime<Utc>,
    },
    /// Going off, until `ends` (or until disarmed). `mode` is what it was armed in, and goes
    /// back to; `None` when it was set off by hand while disarmed.
    Triggered {
        mode: Option<Mode>,
        ends: Option<DateTime<Utc>>,
    },
}

/// An alarm's state, as kept across restarts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Run {
    #[serde(flatten)]
    pub(super) phase: Phase,
    /// Sensors that were open when it was armed anyway (or still open after it went off): left
    /// out until they close.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) bypassed: Vec<String>,
    /// It went off and doesn't go off again until it's armed again (`trigger_again: false`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) spent: bool,
    /// The sensor that set it off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) tripped_by: Option<String>,
}

/// Why an alarm won't arm.
#[derive(Debug, PartialEq)]
pub(super) enum Refusal {
    /// These sensors of the mode are open.
    Open(Vec<String>),
    Not(String),
}

impl Run {
    pub(super) fn state(&self) -> &'static str {
        match &self.phase {
            Phase::Disarmed => "disarmed",
            Phase::Arming { .. } => "arming",
            Phase::Armed { mode } => mode.state(),
            Phase::Pending { .. } => "pending",
            Phase::Triggered { .. } => "triggered",
        }
    }

    /// When it next moves on by itself.
    pub(super) fn ends(&self) -> Option<DateTime<Utc>> {
        match &self.phase {
            Phase::Arming { ends, .. } | Phase::Pending { ends, .. } => Some(*ends),
            Phase::Triggered { ends, .. } => *ends,
            Phase::Disarmed | Phase::Armed { .. } => None,
        }
    }

    /// The mode it's armed in, arming towards, or was armed in when it went off.
    pub(super) fn mode(&self) -> Option<Mode> {
        match &self.phase {
            Phase::Arming { mode, .. } | Phase::Armed { mode } | Phase::Pending { mode, .. } => Some(*mode),
            Phase::Triggered { mode, .. } => *mode,
            Phase::Disarmed => None,
        }
    }

    /// Arm in `mode`. One of its sensors being open refuses, naming them, unless `force`: then
    /// they're left out until they close.
    pub(super) fn arm(
        &mut self,
        s: &Settings,
        mode: Mode,
        force: bool,
        is_open: &dyn Fn(&str) -> bool,
        now: DateTime<Utc>,
    ) -> Result<(), Refusal> {
        let ms = s.mode(mode).ok_or_else(|| Refusal::Not(format!("this alarm has no {} mode", mode.key())))?;
        match self.phase {
            Phase::Pending { .. } | Phase::Triggered { .. } => {
                return Err(Refusal::Not("it's going off: disarm it first".into()));
            }
            // Already there (or on the way): nothing changes, and the exit delay doesn't restart.
            Phase::Armed { mode: m } | Phase::Arming { mode: m, .. } if m == mode => return Ok(()),
            _ => {}
        }
        let open: Vec<String> = ms.sensors.iter().filter(|e| is_open(e)).cloned().collect();
        if !open.is_empty() && !force {
            return Err(Refusal::Open(open));
        }
        *self = Run {
            phase: if ms.arming == 0 {
                Phase::Armed { mode }
            } else {
                Phase::Arming { mode, ends: now + secs(ms.arming) }
            },
            bypassed: open,
            spent: false,
            tripped_by: None,
        };
        Ok(())
    }

    pub(super) fn disarm(&mut self) {
        *self = Run::default();
    }

    /// Set it off by hand (`alarm_trigger`): while armed, after the mode's entry delay; while
    /// disarmed or arming, at once, for the alarm's own trigger time.
    pub(super) fn trigger(&mut self, s: &Settings, now: DateTime<Utc>) {
        match self.phase.clone() {
            Phase::Disarmed | Phase::Arming { .. } => {
                *self = Run {
                    phase: Phase::Triggered { mode: None, ends: Settings::trigger_ends(s.trigger_time, now) },
                    ..Run::default()
                };
            }
            Phase::Armed { mode } => self.trip(s, mode, None, now),
            Phase::Pending { mode, .. } => {
                let t = s.mode(mode).map_or(s.trigger_time, |m| m.trigger);
                self.phase = Phase::Triggered { mode: Some(mode), ends: Settings::trigger_ends(t, now) };
            }
            Phase::Triggered { .. } => {}
        }
    }

    /// Armed in `mode`, something opened: the entry delay, or straight to triggered without one.
    fn trip(&mut self, s: &Settings, mode: Mode, by: Option<&str>, now: DateTime<Utc>) {
        let Some(ms) = s.mode(mode) else { return };
        self.tripped_by = by.map(str::to_owned);
        self.phase = if ms.delay == 0 {
            Phase::Triggered { mode: Some(mode), ends: Settings::trigger_ends(ms.trigger, now) }
        } else {
            Phase::Pending { mode, ends: now + secs(ms.delay) }
        };
    }

    /// A sensor's state changed. Returns whether the alarm changed (its state or what it shows).
    pub(super) fn sensor(&mut self, s: &Settings, entity_id: &str, open: bool, now: DateTime<Utc>) -> bool {
        if !open {
            // A left-out sensor that closes is watched again.
            let before = self.bypassed.len();
            self.bypassed.retain(|e| e != entity_id);
            return self.bypassed.len() != before;
        }
        if self.bypassed.iter().any(|e| e == entity_id) || self.spent {
            return false;
        }
        match self.phase {
            Phase::Armed { mode } if s.mode(mode).is_some_and(|m| m.sensors.iter().any(|e| e == entity_id)) => {
                self.trip(s, mode, Some(entity_id), now);
                true
            }
            _ => false,
        }
    }

    /// Move on if the current wait is over at `now`. Returns whether it changed.
    pub(super) fn tick(&mut self, s: &Settings, now: DateTime<Utc>, is_open: &dyn Fn(&str) -> bool) -> bool {
        if self.ends().is_none_or(|e| e > now) {
            return false;
        }
        // Its mode was taken away (it can't be while armed, but a file can be edited by hand).
        if self.mode().is_some_and(|m| s.mode(m).is_none()) {
            self.disarm();
            return true;
        }
        match self.phase.clone() {
            Phase::Arming { mode, .. } => {
                self.phase = Phase::Armed { mode };
                // A door still open when the exit delay ends sets it off, as walking in would.
                let sensors = s.mode(mode).map(|m| m.sensors.clone()).unwrap_or_default();
                if let Some(e) = sensors.iter().find(|e| !self.bypassed.contains(e) && is_open(e)) {
                    self.trip(s, mode, Some(e), now);
                }
            }
            Phase::Pending { mode, .. } => {
                let t = s.mode(mode).map_or(s.trigger_time, |m| m.trigger);
                self.phase = Phase::Triggered { mode: Some(mode), ends: Settings::trigger_ends(t, now) };
            }
            Phase::Triggered { mode, .. } => match mode {
                Some(mode) if !s.disarm_after_trigger => {
                    let sensors = s.mode(mode).map(|m| m.sensors.clone()).unwrap_or_default();
                    // What's still open sits out until it closes, so a door left open can't set it
                    // off again and again.
                    for e in sensors.into_iter().filter(|e| is_open(e)) {
                        if !self.bypassed.contains(&e) {
                            self.bypassed.push(e);
                        }
                    }
                    self.phase = Phase::Armed { mode };
                    self.spent = !s.trigger_again;
                    self.tripped_by = None;
                }
                _ => self.disarm(),
            },
            Phase::Disarmed | Phase::Armed { .. } => return false,
        }
        true
    }

    /// Pick up after a restart at `now`: carry on with a countdown that's still running, and do
    /// what would have happened to one that ran out. An entry delay that ran out while Runewatt
    /// was down goes off now, for the whole trigger time.
    pub(super) fn resume(&mut self, s: &Settings, now: DateTime<Utc>, is_open: &dyn Fn(&str) -> bool) {
        for _ in 0..4 {
            if !self.tick(s, now, is_open) {
                break;
            }
        }
    }
}

/// The alarm's attributes: what an alarm panel shows, and when its countdown ends.
pub(super) fn attributes(s: &Settings, run: &Run, locked_until: Option<DateTime<Utc>>) -> Map<String, Value> {
    let mut a = Map::new();
    a.insert("code_format".into(), s.code_format.as_ref().map_or(Value::Null, |f| json!(f)));
    a.insert("code_arm_required".into(), json!(s.code_format.is_some() && s.code_arm_required));
    a.insert("changed_by".into(), Value::Null);
    a.insert("supported_features".into(), json!(s.features()));
    let iso = |t: &DateTime<Utc>| json!(runewatt_core::time::isoformat(t));
    match &run.phase {
        Phase::Arming { mode, ends } => {
            a.insert("next_state".into(), json!(mode.state()));
            a.insert("ends_at".into(), iso(ends));
        }
        Phase::Pending { mode, ends } => {
            a.insert("previous_state".into(), json!(mode.state()));
            a.insert("next_state".into(), json!("triggered"));
            a.insert("ends_at".into(), iso(ends));
        }
        Phase::Triggered { mode, ends } => {
            let before = mode.map_or("disarmed", Mode::state);
            a.insert("previous_state".into(), json!(before));
            if let Some(ends) = ends {
                let after = if s.disarm_after_trigger { "disarmed" } else { before };
                a.insert("next_state".into(), json!(after));
                a.insert("ends_at".into(), iso(ends));
            }
        }
        Phase::Disarmed | Phase::Armed { .. } => {}
    }
    if let Some(by) = &run.tripped_by {
        a.insert("tripped_by".into(), json!(by));
    }
    if !run.bypassed.is_empty() {
        a.insert("bypassed".into(), json!(run.bypassed));
    }
    if let Some(t) = locked_until {
        a.insert("locked_until".into(), iso(&t));
    }
    a.insert("editable".into(), json!(true));
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(v: Value) -> Settings {
        let mut m = v.as_object().unwrap().clone();
        normalize(&mut m).unwrap();
        Settings::of(&m)
    }

    fn house() -> Settings {
        settings(json!({
            "name": "House",
            "modes": {
                "away": {"arming_time": 60, "delay_time": 30, "trigger_time": 120,
                         "sensors": ["binary_sensor.front_door", "binary_sensor.hall_motion"]},
                "home": {"arming_time": 0, "delay_time": 0, "trigger_time": 0, "sensors": ["binary_sensor.back_window"]},
            },
        }))
    }

    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-14T20:00:00Z").unwrap().with_timezone(&Utc)
    }

    const NONE_OPEN: &dyn Fn(&str) -> bool = &|_| false;

    #[test]
    fn settings_are_checked_and_filled_in() {
        let s = settings(json!({"name": "A", "modes": {"night": {}}}));
        assert_eq!(s.mode(Mode::Night).unwrap().arming, DEFAULT_ARMING);
        assert_eq!(s.mode(Mode::Night).unwrap().delay, DEFAULT_DELAY);
        assert!(s.code_arm_required && !s.disarm_after_trigger && s.trigger_again);
        assert_eq!(s.code_format, None);
        assert_eq!(s.features(), 4 | 8);
        let bad = |v: Value| normalize(&mut v.as_object().unwrap().clone()).unwrap_err();
        assert!(bad(json!({"modes": {}})).contains("modes is required"));
        assert!(bad(json!({"modes": {"party": {}}})).contains("isn't a mode"));
        assert!(bad(json!({"modes": {"away": {"arming_time": -1}}})).contains("arming_time"));
        assert!(bad(json!({"modes": {"away": {"delay_time": 3601}}})).contains("delay_time"));
        assert!(bad(json!({"modes": {"away": {"sensors": ["not an id"]}}})).contains("isn't an entity id"));
        assert!(bad(json!({"modes": {"away": {"sensors": ["alarm_control_panel.x"]}}})).contains("is an alarm"));
        assert!(bad(json!({"modes": {"away": {}}, "code_hash": "plain"})).contains("code_hash"));
        assert!(bad(json!({"modes": {"away": {}}, "trigger_again": "yes"})).contains("trigger_again"));
        // A code given as text is never kept.
        let mut m = json!({"modes": {"away": {}}, "code": "1234"}).as_object().unwrap().clone();
        normalize(&mut m).unwrap();
        assert!(!m.contains_key("code"));
        assert_eq!(m["code_format"], Value::Null);
    }

    #[test]
    fn arming_waits_out_the_exit_delay_then_watches_the_modes_sensors() {
        let s = house();
        let mut r = Run::default();
        r.arm(&s, Mode::Away, false, NONE_OPEN, t0()).unwrap();
        assert_eq!(r.state(), "arming");
        assert_eq!(r.ends(), Some(t0() + secs(60)));
        // Leaving through the door during the exit delay is fine.
        assert!(!r.sensor(&s, "binary_sensor.front_door", true, t0() + secs(10)));
        assert!(!r.tick(&s, t0() + secs(59), NONE_OPEN));
        assert!(r.tick(&s, t0() + secs(60), NONE_OPEN));
        assert_eq!(r.state(), "armed_away");
        // A sensor of another mode doesn't count.
        assert!(!r.sensor(&s, "binary_sensor.back_window", true, t0() + secs(70)));
        assert!(r.sensor(&s, "binary_sensor.hall_motion", true, t0() + secs(100)));
        assert_eq!(r.state(), "pending");
        assert_eq!(r.tripped_by.as_deref(), Some("binary_sensor.hall_motion"));
        assert_eq!(r.ends(), Some(t0() + secs(130)));
        assert!(r.tick(&s, t0() + secs(130), NONE_OPEN));
        assert_eq!(r.state(), "triggered");
        assert_eq!(r.ends(), Some(t0() + secs(250)));
        // Its time up, it's armed again, and goes off again if something opens.
        assert!(r.tick(&s, t0() + secs(250), NONE_OPEN));
        assert_eq!(r.state(), "armed_away");
        assert!(r.sensor(&s, "binary_sensor.front_door", true, t0() + secs(300)));
        assert_eq!(r.state(), "pending");
        r.disarm();
        assert_eq!(r, Run::default());
    }

    #[test]
    fn no_delays_and_a_zero_trigger_time_go_off_at_once_until_disarmed() {
        let s = house();
        let mut r = Run::default();
        r.arm(&s, Mode::Home, false, NONE_OPEN, t0()).unwrap();
        assert_eq!(r.state(), "armed_home");
        assert!(r.sensor(&s, "binary_sensor.back_window", true, t0()));
        assert_eq!(r.state(), "triggered");
        assert_eq!(r.ends(), None);
        assert!(!r.tick(&s, t0() + secs(100_000), NONE_OPEN));
        assert_eq!(r.state(), "triggered");
    }

    #[test]
    fn an_open_sensor_refuses_arming_unless_armed_anyway() {
        let s = house();
        let door_open: &dyn Fn(&str) -> bool = &|e| e == "binary_sensor.front_door";
        let mut r = Run::default();
        assert_eq!(
            r.arm(&s, Mode::Away, false, door_open, t0()),
            Err(Refusal::Open(vec!["binary_sensor.front_door".into()]))
        );
        assert_eq!(r.state(), "disarmed");
        assert!(matches!(r.arm(&s, Mode::Night, false, NONE_OPEN, t0()), Err(Refusal::Not(_))));
        r.arm(&s, Mode::Away, true, door_open, t0()).unwrap();
        assert_eq!(r.bypassed, ["binary_sensor.front_door"]);
        // Still open at the end of the exit delay: left out, so it arms.
        assert!(r.tick(&s, t0() + secs(60), door_open));
        assert_eq!(r.state(), "armed_away");
        assert!(!r.sensor(&s, "binary_sensor.front_door", true, t0() + secs(61)));
        // Once it closes it's watched again.
        assert!(r.sensor(&s, "binary_sensor.front_door", false, t0() + secs(62)));
        assert!(r.bypassed.is_empty());
        assert!(r.sensor(&s, "binary_sensor.front_door", true, t0() + secs(63)));
        assert_eq!(r.state(), "pending");
        // Going off: arming again is refused.
        assert!(matches!(r.arm(&s, Mode::Home, false, NONE_OPEN, t0()), Err(Refusal::Not(_))));
    }

    #[test]
    fn a_door_left_open_through_the_exit_delay_sets_it_off() {
        let s = house();
        let mut r = Run::default();
        r.arm(&s, Mode::Away, false, NONE_OPEN, t0()).unwrap();
        let open: &dyn Fn(&str) -> bool = &|e| e == "binary_sensor.front_door";
        assert!(r.tick(&s, t0() + secs(60), open));
        assert_eq!(r.state(), "pending");
        assert_eq!(r.tripped_by.as_deref(), Some("binary_sensor.front_door"));
    }

    #[test]
    fn after_going_off_it_disarms_or_stays_quiet_as_set() {
        let base = json!({"name": "A", "modes": {"away": {"arming_time": 0, "delay_time": 0, "trigger_time": 10, "sensors": ["binary_sensor.d", "binary_sensor.m"]}}});
        let with = |k: &str| {
            let mut v = base.clone();
            v[k] = json!(!matches!(k, "trigger_again"));
            settings(v)
        };
        let s = with("disarm_after_trigger");
        let mut r = Run::default();
        r.arm(&s, Mode::Away, false, NONE_OPEN, t0()).unwrap();
        r.sensor(&s, "binary_sensor.d", true, t0());
        assert!(r.tick(&s, t0() + secs(10), NONE_OPEN));
        assert_eq!(r.state(), "disarmed");

        let s = with("trigger_again");
        let mut r = Run::default();
        r.arm(&s, Mode::Away, false, NONE_OPEN, t0()).unwrap();
        r.sensor(&s, "binary_sensor.d", true, t0());
        let d_open: &dyn Fn(&str) -> bool = &|e| e == "binary_sensor.d";
        assert!(r.tick(&s, t0() + secs(10), d_open));
        assert_eq!(r.state(), "armed_away");
        assert!(r.spent);
        assert!(!r.sensor(&s, "binary_sensor.m", true, t0() + secs(20)));
        assert_eq!(r.state(), "armed_away");
        // By hand it still goes off.
        r.trigger(&s, t0() + secs(30));
        assert_eq!(r.state(), "triggered");

        // Going again (the default): what's still open sits out; something else sets it off.
        let s = settings(base.clone());
        let mut r = Run::default();
        r.arm(&s, Mode::Away, false, NONE_OPEN, t0()).unwrap();
        r.sensor(&s, "binary_sensor.d", true, t0());
        assert!(r.tick(&s, t0() + secs(10), d_open));
        assert_eq!((r.state(), r.bypassed.clone()), ("armed_away", vec!["binary_sensor.d".to_owned()]));
        assert!(!r.sensor(&s, "binary_sensor.d", true, t0() + secs(11)));
        assert!(r.sensor(&s, "binary_sensor.m", true, t0() + secs(12)));
        assert_eq!(r.state(), "triggered");
    }

    #[test]
    fn set_off_by_hand() {
        let s = house();
        let mut r = Run::default();
        r.trigger(&s, t0());
        assert_eq!(r.phase, Phase::Triggered { mode: None, ends: Some(t0() + secs(DEFAULT_TRIGGER)) });
        assert!(r.tick(&s, t0() + secs(DEFAULT_TRIGGER), NONE_OPEN));
        assert_eq!(r.state(), "disarmed");
        // Armed: after the entry delay; pending: at once.
        r.arm(&s, Mode::Away, false, NONE_OPEN, t0()).unwrap();
        r.tick(&s, t0() + secs(60), NONE_OPEN);
        r.trigger(&s, t0() + secs(61));
        assert_eq!(r.state(), "pending");
        r.trigger(&s, t0() + secs(62));
        assert_eq!(r.phase, Phase::Triggered { mode: Some(Mode::Away), ends: Some(t0() + secs(182)) });
    }

    #[test]
    fn switching_modes_and_arming_twice() {
        let s = house();
        let mut r = Run::default();
        r.arm(&s, Mode::Away, false, NONE_OPEN, t0()).unwrap();
        // The same mode again doesn't restart the exit delay.
        r.arm(&s, Mode::Away, false, NONE_OPEN, t0() + secs(30)).unwrap();
        assert_eq!(r.ends(), Some(t0() + secs(60)));
        r.arm(&s, Mode::Home, false, NONE_OPEN, t0() + secs(31)).unwrap();
        assert_eq!(r.state(), "armed_home");
    }

    #[test]
    fn after_a_restart_countdowns_carry_on_or_finish_conservatively() {
        let s = house();
        let armed = Run { phase: Phase::Armed { mode: Mode::Away }, ..Run::default() };
        let mut r = armed.clone();
        r.resume(&s, t0(), NONE_OPEN);
        assert_eq!(r, armed, "armed stays armed");

        let mut r = Run { phase: Phase::Pending { mode: Mode::Away, ends: t0() + secs(20) }, ..Run::default() };
        r.resume(&s, t0(), NONE_OPEN);
        assert_eq!(r.ends(), Some(t0() + secs(20)), "a running entry delay carries on");

        // An entry delay that ran out while down goes off now, for the whole trigger time.
        let mut r = Run { phase: Phase::Pending { mode: Mode::Away, ends: t0() - secs(3600) }, ..Run::default() };
        r.resume(&s, t0(), NONE_OPEN);
        assert_eq!(r.phase, Phase::Triggered { mode: Some(Mode::Away), ends: Some(t0() + secs(120)) });

        // An exit delay that ran out arms (and a door open then sets it off).
        let mut r = Run { phase: Phase::Arming { mode: Mode::Away, ends: t0() - secs(5) }, ..Run::default() };
        r.resume(&s, t0(), NONE_OPEN);
        assert_eq!(r.state(), "armed_away");

        // A mode that's gone (the file edited by hand) disarms.
        let mut r = Run { phase: Phase::Pending { mode: Mode::Night, ends: t0() - secs(5) }, ..Run::default() };
        r.resume(&s, t0(), NONE_OPEN);
        assert_eq!(r.state(), "disarmed");
    }

    #[test]
    fn the_state_is_kept_as_json_and_read_back() {
        let r = Run {
            phase: Phase::Pending { mode: Mode::CustomBypass, ends: t0() },
            bypassed: vec!["binary_sensor.d".into()],
            spent: false,
            tripped_by: Some("binary_sensor.m".into()),
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["state"], "pending");
        assert_eq!(v["mode"], "custom_bypass");
        assert_eq!(serde_json::from_value::<Run>(v).unwrap(), r);
        assert_eq!(serde_json::from_value::<Run>(json!({"state": "disarmed"})).unwrap(), Run::default());
    }

    #[test]
    fn attributes_say_where_it_is_and_when_it_moves_on() {
        let mut item = json!({"name": "A", "code_hash": "$argon2id$x", "code_format": "number", "modes": {"away": {}}})
            .as_object()
            .unwrap()
            .clone();
        normalize(&mut item).unwrap();
        let s = Settings::of(&item);
        let r = Run { phase: Phase::Arming { mode: Mode::Away, ends: t0() }, ..Run::default() };
        let a = attributes(&s, &r, None);
        assert_eq!(a["code_format"], "number");
        assert_eq!(a["code_arm_required"], true);
        assert_eq!(a["supported_features"], 2 | 8);
        assert_eq!(a["next_state"], "armed_away");
        assert_eq!(a["ends_at"], json!(runewatt_core::time::isoformat(&t0())));
        assert!(!a.contains_key("code_hash"));
        let r = Run { phase: Phase::Triggered { mode: None, ends: None }, ..Run::default() };
        let a = attributes(&s, &r, Some(t0()));
        assert_eq!(a["previous_state"], "disarmed");
        assert!(!a.contains_key("ends_at"));
        assert!(a.contains_key("locked_until"));
        assert!(tripped("on") && tripped("open") && !tripped("off") && !tripped("unavailable"));
    }
}
