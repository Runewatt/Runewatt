//! The automation model and its parser.
//!
//! An automation is a JSON document in Home Assistant's current syntax:
//!
//! ```json
//! {"id": "porch_at_sunset", "alias": "Porch at sunset", "mode": "single",
//!  "triggers": [{"trigger": "sun", "event": "sunset", "offset": "-00:15:00"}],
//!  "conditions": [{"condition": "state", "entity_id": "person.ann", "state": "home"}],
//!  "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}, "data": {"brightness_pct": 60}}]}
//! ```
//!
//! [`normalize`] accepts HA's older spellings too (`trigger`/`condition`/`action` as top-level
//! keys, `platform:` for `trigger:`, `service:` for `action:`, single objects where lists go), so
//! imported automations parse. [`parse`] never stops at the first mistake: it returns every
//! [`Problem`] with a JSON pointer into the normalized document, which is what the editor and
//! agents show next to the field.

use crate::template::{self, has_template};
use chrono::NaiveTime;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::time::Duration;

/// The entity holding the house's mode (`mode` triggers and conditions, `set_mode` actions).
pub const HOME_MODE_ENTITY: &str = "select.home_mode";
/// The modes a house can be in.
pub const HOME_MODES: &[&str] = &["home", "away", "night", "guests", "vacation"];

/// Something wrong (or worth a look) in an automation, at a JSON pointer into its document.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Problem {
    /// JSON pointer, e.g. `/actions/0/target/entity_id`.
    pub path: String,
    pub message: String,
    pub severity: Severity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Severity {
    /// It can't run like this (saving it keeps it as a pending version; the live one keeps running).
    Error,
    /// It runs, but probably not as meant.
    Warning,
}

impl Problem {
    pub fn error(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self { path: path.into(), message: message.into(), severity: Severity::Error }
    }
    pub fn warning(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self { path: path.into(), message: message.into(), severity: Severity::Warning }
    }
}

/// What a new trigger does while the automation is still running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Ignore the new trigger.
    Single,
    /// Stop the running one and start again.
    Restart,
    /// Run after the current one finishes (up to `max` waiting).
    Queued,
    /// Run alongside (up to `max` at once).
    Parallel,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Single => "single",
            Mode::Restart => "restart",
            Mode::Queued => "queued",
            Mode::Parallel => "parallel",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Automation {
    pub id: String,
    pub alias: String,
    pub description: String,
    pub mode: Mode,
    /// Queued / parallel limit.
    pub max: usize,
    pub triggers: Vec<Trigger>,
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
    /// Variables set when a run starts (before conditions); values may be templates.
    pub variables: Map<String, Value>,
    /// The normalized document this was parsed from (what is stored and shown).
    pub source: Value,
}

/// Which way a state value has to match.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Match {
    /// `None` = anything.
    pub any_of: Option<Vec<String>>,
    pub none_of: Vec<String>,
}

impl Match {
    pub fn accepts(&self, v: Option<&str>) -> bool {
        let Some(v) = v else { return self.any_of.is_none() };
        self.any_of.as_ref().is_none_or(|a| a.iter().any(|x| x == v)) && !self.none_of.iter().any(|x| x == v)
    }
    pub fn is_any(&self) -> bool {
        self.any_of.is_none() && self.none_of.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SunEvent {
    Sunrise,
    Sunset,
}

impl SunEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            SunEvent::Sunrise => "sunrise",
            SunEvent::Sunset => "sunset",
        }
    }
}

/// Signed offset in seconds.
pub type Offset = i64;

/// Entering or leaving a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneEvent {
    Enter,
    Leave,
}

impl ZoneEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            ZoneEvent::Enter => "enter",
            ZoneEvent::Leave => "leave",
        }
    }
}

/// A calendar event starting or ending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarEdge {
    Start,
    End,
}

impl CalendarEdge {
    pub fn as_str(self) -> &'static str {
        match self {
            CalendarEdge::Start => "start",
            CalendarEdge::End => "end",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TriggerKind {
    State {
        entity_ids: Vec<String>,
        attribute: Option<String>,
        from: Match,
        to: Match,
        r#for: Option<Duration>,
    },
    NumericState {
        entity_ids: Vec<String>,
        attribute: Option<String>,
        above: Option<f64>,
        below: Option<f64>,
        r#for: Option<Duration>,
    },
    /// Local wall-clock times, and entities that hold a time (an input_datetime or a timestamp
    /// sensor, see [`crate::time_at`]).
    Time {
        at: Vec<NaiveTime>,
        entities: Vec<crate::time_at::TimeEntity>,
    },
    TimePattern {
        hours: Pattern,
        minutes: Pattern,
        seconds: Pattern,
    },
    Sun {
        event: SunEvent,
        offset: Offset,
    },
    Event {
        event_types: Vec<String>,
        event_data: Map<String, Value>,
    },
    Mqtt {
        topic: String,
        qos: u8,
        payload: Option<String>,
        value_template: Option<String>,
    },
    DeviceEvent {
        device_id: String,
        definition: runewatt_core::device_triggers::Definition,
    },
    /// An NFC tag scanned (`tag_scanned`): any of `tag_ids`, from any of `device_ids` (any
    /// device when empty), as Home Assistant's `tag` trigger.
    Tag {
        tag_ids: Vec<String>,
        device_ids: Vec<String>,
    },
    /// A notification in the app added, updated or removed (`persistent_notification.*`): the one
    /// with `notification_id` (any when `None`), for any of `update_types` (any when empty), as
    /// Home Assistant's `persistent_notification` trigger.
    PersistentNotification {
        notification_id: Option<String>,
        update_types: Vec<String>,
    },
    /// A sentence said to the conversation agent that matches one of `commands` (sentence
    /// templates, docs/voice.md), as Home Assistant's `conversation` trigger.
    Conversation {
        commands: Vec<String>,
    },
    /// Fires when the template's result turns true (and, with `for`, stays true that long).
    Template {
        value_template: String,
        r#for: Option<Duration>,
    },
    /// An HTTP request to `/api/webhook/<webhook_id>`.
    Webhook {
        webhook_id: String,
        allowed_methods: Vec<String>,
        local_only: bool,
    },
    /// A person or tracker entering or leaving a zone (`zone.home`, or a zone a plugin provides).
    Zone {
        entity_ids: Vec<String>,
        zone: String,
        event: ZoneEvent,
    },
    /// A calendar entity's current or next event starting or ending (with an offset).
    Calendar {
        entity_id: String,
        event: CalendarEdge,
        offset: Offset,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    /// The author's `id` for this trigger (for `condition: trigger`), or its index.
    pub id: String,
    /// What the author wrote (`mode` triggers run as state triggers but are shown as `mode`).
    pub platform: &'static str,
    pub kind: TriggerKind,
}

/// One field of a time pattern: `*`, `5`, or `/5` (every 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    Any,
    At(u32),
    Every(u32),
}

impl Pattern {
    pub fn matches(self, v: u32) -> bool {
        match self {
            Pattern::Any => true,
            Pattern::At(x) => v == x,
            Pattern::Every(n) => v.is_multiple_of(n),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    State {
        entity_ids: Vec<String>,
        attribute: Option<String>,
        states: Vec<String>,
        r#for: Option<Duration>,
    },
    NumericState {
        entity_ids: Vec<String>,
        attribute: Option<String>,
        above: Option<f64>,
        below: Option<f64>,
    },
    Time {
        after: Option<NaiveTime>,
        before: Option<NaiveTime>,
        weekdays: Vec<chrono::Weekday>,
    },
    Sun {
        after: Option<(SunEvent, Offset)>,
        before: Option<(SunEvent, Offset)>,
    },
    Trigger {
        ids: Vec<String>,
    },
    /// True when the template's result is (`true`, `yes`, `on`, a non-zero number, …).
    Template(String),
    /// Every entity is in one of the zones.
    Zone {
        entity_ids: Vec<String>,
        zones: Vec<String>,
    },
    And(Vec<Condition>),
    Or(Vec<Condition>),
    Not(Vec<Condition>),
}

impl Condition {
    /// Does this (or a condition inside it) need templates to evaluate?
    pub fn uses_template(&self) -> bool {
        match self {
            Condition::Template(_) => true,
            Condition::And(cs) | Condition::Or(cs) | Condition::Not(cs) => cs.iter().any(Condition::uses_template),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServiceAction {
    pub domain: String,
    pub service: String,
    pub target: Map<String, Value>,
    pub data: Map<String, Value>,
}

impl ServiceAction {
    /// `data` with the target keys merged in (what the service registry sees).
    pub fn merged(&self) -> Map<String, Value> {
        let mut m = self.data.clone();
        for (k, v) in &self.target {
            m.insert(k.clone(), v.clone());
        }
        m
    }

    /// Explicitly named entity ids (in `target` or `data`); templated ones are only known when it runs.
    pub fn entity_ids(&self) -> Vec<String> {
        let m = self.merged();
        let Some(v) = m.get("entity_id") else { return Vec::new() };
        match v {
            Value::Array(a) => a
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !template::is_template(s))
                .map(|s| s.trim().to_owned())
                .collect(),
            Value::String(s) if template::is_template(s) => Vec::new(),
            other => strings(Some(other)),
        }
        .into_iter()
        .filter(|e| e != "all" && e != "none")
        .collect()
    }

    /// Targets that expand at run time (area, device, `all`, or a template).
    pub fn has_indirect_targets(&self) -> bool {
        let m = self.merged();
        ["area_id", "device_id", "floor_id", "label_id"].iter().any(|k| m.get(*k).is_some_and(|v| !v.is_null()))
            || strings(m.get("entity_id")).iter().any(|e| e == "all")
            || self.has_templated_targets()
    }

    /// Some target is a template.
    pub fn has_templated_targets(&self) -> bool {
        let m = self.merged();
        runewatt_core::service::TARGET_KEYS.iter().any(|k| m.get(*k).is_some_and(has_template))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub conditions: Vec<Condition>,
    pub sequence: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Repeat {
    Count(u64),
    While(Vec<Condition>),
    Until(Vec<Condition>),
    /// Once per item of a list, or of a template's result.
    ForEach(Value),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActionKind {
    Service(ServiceAction),
    Delay(Duration),
    /// A delay worked out when it runs (a template, or an object with templates in it).
    DelayTemplate(Value),
    WaitForTrigger {
        triggers: Vec<Trigger>,
        timeout: Option<Duration>,
        continue_on_timeout: bool,
    },
    /// Wait until the template's result is true.
    WaitTemplate {
        template: String,
        timeout: Option<Duration>,
        continue_on_timeout: bool,
    },
    /// Set variables for the actions after it; values may be templates.
    Variables(Map<String, Value>),
    /// A condition used as a gate: the run stops (without error) when it fails.
    Condition(Condition),
    Choose {
        options: Vec<Choice>,
        default: Vec<Action>,
    },
    If {
        conditions: Vec<Condition>,
        then: Vec<Action>,
        otherwise: Vec<Action>,
    },
    Repeat {
        repeat: Repeat,
        sequence: Vec<Action>,
    },
    Event {
        event_type: String,
        event_data: Map<String, Value>,
    },
    Stop {
        reason: String,
        error: bool,
    },
    /// What the conversation agent answers, when a `conversation` trigger started the run (a
    /// template), as Home Assistant's `set_conversation_response`.
    SetConversationResponse(String),
    Sequence(Vec<Action>),
    /// Branches run at the same time; it is done when all are (the first error stops the rest).
    Parallel(Vec<Action>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub alias: Option<String>,
    pub enabled: bool,
    pub continue_on_error: bool,
    pub kind: ActionKind,
}

/// Longest wait an action may ask for (delay, timeout, `for`).
pub const MAX_DURATION: Duration = Duration::from_secs(7 * 86_400);
/// Most iterations a `repeat` may run.
pub const MAX_REPEAT: u64 = 10_000;
pub const MAX_PARALLEL: usize = 100;
/// Nesting depth for conditions and actions.
pub const MAX_DEPTH: usize = 16;

// ---------------------------------------------------------------- normalize

fn rename(m: &mut Map<String, Value>, from: &str, to: &str) {
    if !m.contains_key(to)
        && let Some(v) = m.remove(from)
    {
        m.insert(to.into(), v);
    }
}

fn listify(m: &mut Map<String, Value>, key: &str) {
    if let Some(v) = m.get_mut(key)
        && !v.is_array()
        && !v.is_null()
    {
        *v = Value::Array(vec![v.take()]);
    }
}

fn normalize_trigger(v: &mut Value) {
    if let Value::Object(m) = v {
        rename(m, "platform", "trigger");
    }
}

fn normalize_condition(v: &mut Value) {
    // Shorthand: a template on its own is a template condition.
    if let Value::String(s) = v
        && template::is_template(s)
    {
        *v = json!({"condition": "template", "value_template": s});
        return;
    }
    let Value::Object(m) = v else { return };
    // Shorthand `{"and": [...]}`.
    for k in ["and", "or", "not"] {
        if !m.contains_key("condition")
            && let Some(inner) = m.remove(k)
        {
            m.insert("condition".into(), json!(k));
            m.insert("conditions".into(), inner);
            break;
        }
    }
    listify(m, "conditions");
    if let Some(Value::Array(cs)) = m.get_mut("conditions") {
        cs.iter_mut().for_each(normalize_condition);
    }
}

fn normalize_actions(v: &mut Value) {
    if !v.is_array() && !v.is_null() {
        *v = Value::Array(vec![v.take()]);
    }
    let Value::Array(items) = v else { return };
    for a in items {
        let Value::Object(m) = a else { continue };
        rename(m, "service", "action");
        rename(m, "data_template", "data");
        for k in ["sequence", "default", "then", "else", "parallel"] {
            if let Some(s) = m.get_mut(k) {
                normalize_actions(s);
            }
        }
        if let Some(Value::Array(opts)) = m.get_mut("choose") {
            for o in opts {
                if let Value::Object(om) = o {
                    listify(om, "conditions");
                    if let Some(Value::Array(cs)) = om.get_mut("conditions") {
                        cs.iter_mut().for_each(normalize_condition);
                    }
                    if let Some(s) = om.get_mut("sequence") {
                        normalize_actions(s);
                    }
                }
            }
        } else if let Some(c) = m.get_mut("choose")
            && c.is_object()
        {
            *c = Value::Array(vec![c.take()]);
            normalize_actions(&mut Value::Array(vec![a.take()]));
            continue;
        }
        if let Some(Value::Object(r)) = m.get_mut("repeat") {
            for k in ["while", "until"] {
                listify(r, k);
                if let Some(Value::Array(cs)) = r.get_mut(k) {
                    cs.iter_mut().for_each(normalize_condition);
                }
            }
            if let Some(s) = r.get_mut("sequence") {
                normalize_actions(s);
            }
        }
        listify(m, "if");
        if let Some(Value::Array(cs)) = m.get_mut("if") {
            cs.iter_mut().for_each(normalize_condition);
        }
        listify(m, "wait_for_trigger");
        if let Some(Value::Array(ts)) = m.get_mut("wait_for_trigger") {
            ts.iter_mut().for_each(normalize_trigger);
        }
        if m.contains_key("condition") {
            normalize_condition(a);
        }
    }
}

/// HA's older spellings → the current ones. Leaves anything it doesn't recognize alone (the
/// parser reports it).
pub fn normalize(doc: &Value) -> Value {
    let mut doc = doc.clone();
    let Value::Object(m) = &mut doc else { return doc };
    rename(m, "trigger", "triggers");
    rename(m, "condition", "conditions");
    rename(m, "action", "actions");
    for k in ["triggers", "conditions", "actions"] {
        listify(m, k);
    }
    if let Some(Value::Array(ts)) = m.get_mut("triggers") {
        ts.iter_mut().for_each(normalize_trigger);
    }
    if let Some(Value::Array(cs)) = m.get_mut("conditions") {
        cs.iter_mut().for_each(normalize_condition);
    }
    if let Some(a) = m.get_mut("actions") {
        normalize_actions(a);
    }
    doc
}

// ---------------------------------------------------------------- parse helpers

/// A list of strings from a string (comma-separated, as HA allows) or an array of strings.
pub fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => s.split(',').map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_owned())).collect(),
        _ => Vec::new(),
    }
}

/// `5`, `"00:00:05"`, `"00:05"`, `{"minutes": 1, "seconds": 30}`.
pub fn duration(v: &Value) -> Result<Duration, String> {
    let bad = || format!("expected a duration like \"00:05:00\", a number of seconds or {{\"minutes\": 5}}, got {v}");
    let secs: f64 = match v {
        Value::Number(n) => n.as_f64().ok_or_else(bad)?,
        Value::String(s) => {
            let parts: Vec<&str> = s.trim().split(':').collect();
            let nums: Result<Vec<f64>, _> = parts.iter().map(|p| p.parse::<f64>()).collect();
            let nums = nums.map_err(|_| bad())?;
            match nums.as_slice() {
                [s] => *s,
                [h, m] => h * 3600.0 + m * 60.0,
                [h, m, s] => h * 3600.0 + m * 60.0 + s,
                _ => return Err(bad()),
            }
        }
        Value::Object(m) => {
            let mut t = 0.0;
            for (k, x) in m {
                let n = x.as_f64().ok_or_else(bad)?;
                t += n * match k.as_str() {
                    "days" => 86_400.0,
                    "hours" => 3600.0,
                    "minutes" => 60.0,
                    "seconds" => 1.0,
                    "milliseconds" => 0.001,
                    _ => {
                        return Err(format!(
                            "unknown duration unit {k:?} (days, hours, minutes, seconds, milliseconds)"
                        ));
                    }
                };
            }
            t
        }
        _ => return Err(bad()),
    };
    if !(0.0..=MAX_DURATION.as_secs_f64()).contains(&secs) {
        return Err(format!("durations must be between 0 and {} days", MAX_DURATION.as_secs() / 86_400));
    }
    Ok(Duration::from_secs_f64(secs))
}

/// Signed `"-00:30:00"` / seconds offset.
pub fn offset(v: &Value) -> Result<Offset, String> {
    match v {
        Value::String(s) if s.trim().starts_with('-') => {
            Ok(-(duration(&json!(s.trim()[1..].to_owned()))?.as_secs() as i64))
        }
        Value::Number(n) if n.as_f64().is_some_and(|x| x < 0.0) => {
            Ok(-(duration(&json!(-n.as_f64().unwrap_or(0.0)))?.as_secs() as i64))
        }
        other => Ok(duration(other)?.as_secs() as i64),
    }
}

/// `"22:00"` or `"22:00:30"`.
pub fn time_of_day(v: &Value) -> Result<NaiveTime, String> {
    let s = v.as_str().ok_or_else(|| format!("expected a time like \"22:00\", got {v}"))?;
    NaiveTime::parse_from_str(s.trim(), "%H:%M:%S")
        .or_else(|_| NaiveTime::parse_from_str(s.trim(), "%H:%M"))
        .map_err(|_| format!("expected a time like \"22:00\" or \"22:00:30\", got {s:?}"))
}

fn weekday(s: &str) -> Option<chrono::Weekday> {
    use chrono::Weekday::*;
    Some(match s {
        "mon" => Mon,
        "tue" => Tue,
        "wed" => Wed,
        "thu" => Thu,
        "fri" => Fri,
        "sat" => Sat,
        "sun" => Sun,
        _ => return None,
    })
}

/// The first key of `m` (other than `allowed`) whose value contains a template.
fn templated_key<'a>(m: &'a Map<String, Value>, allowed: &[&str]) -> Option<&'a str> {
    m.iter().find(|(k, v)| !allowed.contains(&k.as_str()) && has_template(v)).map(|(k, _)| k.as_str())
}

/// Every template string in a document, with its JSON pointer.
fn walk_templates(v: &Value, path: &str, f: &mut dyn FnMut(&str, &str)) {
    match v {
        Value::String(s) if template::is_template(s) => f(path, s),
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| walk_templates(x, &format!("{path}/{i}"), f)),
        Value::Object(m) => m.iter().for_each(|(k, x)| walk_templates(x, &format!("{path}/{}", esc(k)), f)),
        _ => {}
    }
}

/// Every template in an automation's document (its triggers, conditions, actions and
/// variables), with its JSON pointer.
pub fn templates(source: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for k in ["triggers", "conditions", "actions", "variables"] {
        if let Some(v) = source.get(k) {
            walk_templates(v, &format!("/{k}"), &mut |p, s| out.push((p.to_owned(), s.to_owned())));
        }
    }
    out
}

/// Collects problems while walking a document.
struct P<'a> {
    problems: &'a mut Vec<Problem>,
}

impl P<'_> {
    fn err(&mut self, path: &str, msg: impl Into<String>) {
        self.problems.push(Problem::error(path, msg));
    }
    fn warn(&mut self, path: &str, msg: impl Into<String>) {
        self.problems.push(Problem::warning(path, msg));
    }

    fn obj<'v>(&mut self, v: &'v Value, path: &str, what: &str) -> Option<&'v Map<String, Value>> {
        match v {
            Value::Object(m) => Some(m),
            _ => {
                self.err(path, format!("each {what} must be an object"));
                None
            }
        }
    }

    fn unknown_keys(&mut self, m: &Map<String, Value>, path: &str, known: &[&str]) {
        for k in m.keys() {
            if !known.contains(&k.as_str()) {
                self.warn(&format!("{path}/{}", esc(k)), format!("{k:?} isn't used here (it is ignored)"));
            }
        }
    }

    fn entity_ids(&mut self, m: &Map<String, Value>, path: &str) -> Vec<String> {
        let ids = strings(m.get("entity_id"));
        if ids.is_empty() {
            self.err(&format!("{path}/entity_id"), "entity_id is required");
        }
        ids
    }

    fn dur(&mut self, m: &Map<String, Value>, key: &str, path: &str) -> Option<Duration> {
        let v = m.get(key)?;
        match duration(v) {
            Ok(d) => Some(d),
            Err(e) => {
                self.err(&format!("{path}/{key}"), e);
                None
            }
        }
    }

    fn num(&mut self, m: &Map<String, Value>, key: &str, path: &str) -> Option<f64> {
        let v = m.get(key)?;
        match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) if s.trim().parse::<f64>().is_ok() => s.trim().parse().ok(),
            _ => {
                self.err(
                    &format!("{path}/{key}"),
                    format!("{key} must be a number (entity-valued limits aren't supported yet)"),
                );
                None
            }
        }
    }

    fn matcher(&mut self, m: &Map<String, Value>, any: &str, none: &str) -> Match {
        let any_of = match m.get(any) {
            None => None,
            Some(Value::Null) => None,
            Some(v @ Value::Array(_)) => Some(strings(Some(v))),
            Some(Value::String(s)) => Some(vec![s.clone()]),
            Some(v) => Some(vec![v.to_string()]),
        };
        Match { any_of, none_of: strings(m.get(none)) }
    }
}

/// JSON pointer escaping.
pub fn esc(k: &str) -> String {
    k.replace('~', "~0").replace('/', "~1")
}

fn sun_spec(p: &mut P<'_>, v: &Value, path: &str) -> Option<SunEvent> {
    match v.as_str() {
        Some("sunrise") => Some(SunEvent::Sunrise),
        Some("sunset") => Some(SunEvent::Sunset),
        _ => {
            p.err(path, "must be \"sunrise\" or \"sunset\"");
            None
        }
    }
}

const TRIGGER_TYPES: &str = "state, numeric_state, time, time_pattern, sun, event, mqtt, tag, conversation, persistent_notification, template, webhook, mode, zone, calendar, device";
/// What can happen to a notification in the app, for `persistent_notification` triggers.
/// `current` is what Home Assistant's apps are sent when they connect; it never starts one.
pub const NOTIFICATION_UPDATES: &[&str] = &["added", "removed", "updated", "current"];

/// Device triggers: `type` → the state it changes to (by the entity's domain); `None` = any change.
pub const DEVICE_TRIGGER_TYPES: &[&str] =
    &["turned_on", "turned_off", "changed_states", "opened", "closed", "locked", "unlocked"];
/// Device conditions: `type` → the state it is in.
pub const DEVICE_CONDITION_TYPES: &[&str] = &["is_on", "is_off", "is_open", "is_closed", "is_locked", "is_unlocked"];
/// Device actions: `type` → a service on the entity.
pub const DEVICE_ACTION_TYPES: &[&str] = &["turn_on", "turn_off", "toggle", "open", "close", "lock", "unlock"];

/// Which state "open"/"closed" means for this domain.
fn open_state(domain: &str, open: bool) -> &'static str {
    match (domain, open) {
        ("cover" | "valve", true) => "open",
        ("cover" | "valve", false) => "closed",
        (_, true) => "on",
        (_, false) => "off",
    }
}

/// The state a device trigger or condition `type` means.
fn device_state(kind: &str, domain: &str) -> Option<Option<&'static str>> {
    Some(match kind.trim_start_matches("is_") {
        "turned_on" | "on" => Some("on"),
        "turned_off" | "off" => Some("off"),
        "opened" | "open" => Some(open_state(domain, true)),
        "closed" => Some(open_state(domain, false)),
        "locked" => Some("locked"),
        "unlocked" => Some("unlocked"),
        "changed_states" => None,
        _ => return None,
    })
}

/// The service a device action `type` calls on an entity of `domain`.
fn device_service(kind: &str, domain: &str) -> Option<(String, String)> {
    let s = match (kind, domain) {
        ("open", "cover") => "open_cover",
        ("close", "cover") => "close_cover",
        ("open", "valve") => "open_valve",
        ("close", "valve") => "close_valve",
        ("open" | "close", _) => return None,
        ("lock" | "unlock", "lock") => kind,
        ("lock" | "unlock", _) => return None,
        ("turn_on" | "turn_off" | "toggle", _) => kind,
        _ => return None,
    };
    Some((domain.to_owned(), s.to_owned()))
}

/// `device_id`, `entity_id` (one of the device's entities) and its domain, for a device block.
fn device_target(p: &mut P<'_>, m: &Map<String, Value>, path: &str) -> Option<(String, String)> {
    if m.get("device_id").and_then(Value::as_str).is_none_or(|d| d.trim().is_empty()) {
        p.err(&format!("{path}/device_id"), "device_id is required");
    }
    let Some(entity) = m.get("entity_id").and_then(Value::as_str).map(str::trim).filter(|e| e.contains('.')) else {
        p.err(&format!("{path}/entity_id"), "entity_id is required: which of the device's entities (e.g. light.porch)");
        return None;
    };
    let domain = entity.split_once('.').map(|(d, _)| d).unwrap_or_default();
    if let Some(d) = m.get("domain").and_then(Value::as_str)
        && d != domain
    {
        p.warn(&format!("{path}/domain"), format!("domain is {d:?} but {entity} is a {domain} entity"));
    }
    Some((entity.to_owned(), domain.to_owned()))
}

fn zone_id(p: &mut P<'_>, v: Option<&Value>, path: &str) -> Vec<String> {
    let zones = strings(v);
    if zones.is_empty() {
        p.err(path, "zone is required, e.g. zone.home");
    }
    for z in &zones {
        if !z.starts_with("zone.") {
            p.err(path, format!("{z:?} isn't a zone (zone.<name>, e.g. zone.home)"));
        }
    }
    zones
}

fn parse_trigger(p: &mut P<'_>, v: &Value, path: &str, index: usize) -> Option<Trigger> {
    let m = p.obj(v, path, "trigger")?;
    let id = m.get("id").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| index.to_string());
    let kind = m.get("trigger").and_then(Value::as_str).unwrap_or("");
    let allowed: &[&str] = if matches!(kind, "template" | "mqtt") { &["value_template"] } else { &[] };
    if let Some(key) = templated_key(m, allowed) {
        p.err(
            &format!("{path}/{}", esc(key)),
            "templates can't be used here; a template trigger (value_template) can watch anything a template can read",
        );
        return None;
    }
    let common = ["trigger", "id", "alias", "enabled"];
    let k =
        |extra: &[&'static str]| -> Vec<&'static str> { common.iter().copied().chain(extra.iter().copied()).collect() };
    let mut platform: &'static str = match kind {
        "state" => "state",
        "numeric_state" => "numeric_state",
        "time" => "time",
        "time_pattern" => "time_pattern",
        "sun" => "sun",
        "event" => "event",
        "mqtt" => "mqtt",
        "tag" => "tag",
        "conversation" => "conversation",
        "persistent_notification" => "persistent_notification",
        "template" => "template",
        "webhook" => "webhook",
        "zone" => "zone",
        "calendar" => "calendar",
        "device" => "device",
        _ => "",
    };
    let kind = match kind {
        "zone" => {
            p.unknown_keys(m, path, &k(&["entity_id", "zone", "event"]));
            let entity_ids = p.entity_ids(m, path);
            let zone = zone_id(p, m.get("zone"), &format!("{path}/zone"));
            if zone.len() > 1 {
                p.err(&format!("{path}/zone"), "a zone trigger watches one zone (use one trigger per zone)");
            }
            let event = match m.get("event").and_then(Value::as_str) {
                None | Some("enter") => ZoneEvent::Enter,
                Some("leave") => ZoneEvent::Leave,
                Some(_) => {
                    p.err(&format!("{path}/event"), "event must be \"enter\" or \"leave\"");
                    ZoneEvent::Enter
                }
            };
            TriggerKind::Zone { entity_ids, zone: zone.into_iter().next().unwrap_or_default(), event }
        }
        "calendar" => {
            p.unknown_keys(m, path, &k(&["entity_id", "event", "offset"]));
            let entity_id = m.get("entity_id").and_then(Value::as_str).map(str::trim).unwrap_or("").to_owned();
            if !entity_id.starts_with("calendar.") {
                p.err(&format!("{path}/entity_id"), "entity_id must be a calendar, e.g. calendar.family");
            }
            let event = match m.get("event").and_then(Value::as_str) {
                Some("start") => CalendarEdge::Start,
                Some("end") => CalendarEdge::End,
                _ => {
                    p.err(&format!("{path}/event"), "event is required: \"start\" or \"end\"");
                    CalendarEdge::Start
                }
            };
            let off = match m.get("offset").map(offset) {
                None => 0,
                Some(Ok(o)) => o,
                Some(Err(e)) => {
                    p.err(&format!("{path}/offset"), e);
                    0
                }
            };
            TriggerKind::Calendar { entity_id, event, offset: off }
        }
        "device" if m.contains_key("subtype") || m.get("domain").and_then(Value::as_str) == Some("mqtt") => {
            p.unknown_keys(m, path, &k(&["device_id", "domain", "type", "subtype", "metadata"]));
            let Some(device_id) = m.get("device_id").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
                p.err(&format!("{path}/device_id"), "device_id is required");
                return None;
            };
            let Some(definition) = runewatt_core::device_triggers::Definition::from_value(&Value::Object(m.clone()))
            else {
                p.err(path, "a discovered device trigger needs domain, type and subtype (1–255 characters each)");
                return None;
            };
            TriggerKind::DeviceEvent { device_id: device_id.to_owned(), definition }
        }
        "device" => {
            // Sugar for a state trigger on one of the device's entities.
            p.unknown_keys(m, path, &k(&["device_id", "domain", "entity_id", "type", "for", "metadata"]));
            let (entity, domain) = device_target(p, m, path)?;
            let ty = m.get("type").and_then(Value::as_str).unwrap_or("");
            let Some(to) = device_state(ty, &domain).filter(|_| DEVICE_TRIGGER_TYPES.contains(&ty)) else {
                p.err(&format!("{path}/type"), format!("type must be one of {}", DEVICE_TRIGGER_TYPES.join(", ")));
                return None;
            };
            if matches!(ty, "locked" | "unlocked") && domain != "lock" {
                p.warn(&format!("{path}/type"), format!("{entity} isn't a lock"));
            }
            platform = "device";
            let to = Match { any_of: to.map(|s| vec![s.to_owned()]), none_of: vec![] };
            TriggerKind::State {
                entity_ids: vec![entity],
                attribute: None,
                from: Match::default(),
                to,
                r#for: p.dur(m, "for", path),
            }
        }
        "mode" => {
            // Sugar for a state trigger on the house's mode.
            p.unknown_keys(m, path, &k(&["to", "from", "for"]));
            let (from, to) = (p.matcher(m, "from", "not_from"), p.matcher(m, "to", "not_to"));
            for (key, mt) in [("from", &from), ("to", &to)] {
                for x in mt.any_of.iter().flatten() {
                    if !HOME_MODES.contains(&x.as_str()) {
                        p.warn(&format!("{path}/{key}"), format!("{x:?} isn't a mode ({})", HOME_MODES.join(", ")));
                    }
                }
            }
            platform = "mode";
            TriggerKind::State {
                entity_ids: vec![HOME_MODE_ENTITY.into()],
                attribute: None,
                from,
                to,
                r#for: p.dur(m, "for", path),
            }
        }
        "template" => {
            p.unknown_keys(m, path, &k(&["value_template", "for"]));
            let Some(src) = m.get("value_template").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
                p.err(
                    &format!("{path}/value_template"),
                    "value_template is required, e.g. \"{{ states('sensor.temp') | float(0) > 25 }}\"",
                );
                return None;
            };
            TriggerKind::Template { value_template: src.to_owned(), r#for: p.dur(m, "for", path) }
        }
        "webhook" => {
            p.unknown_keys(m, path, &k(&["webhook_id", "allowed_methods", "local_only"]));
            let webhook_id = m.get("webhook_id").and_then(Value::as_str).unwrap_or("").to_owned();
            if webhook_id.is_empty()
                || webhook_id.len() > 128
                || !webhook_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                p.err(&format!("{path}/webhook_id"), "webhook_id is required: letters, digits, _ and - (up to 128)");
            } else if webhook_id.len() < 16 {
                p.warn(&format!("{path}/webhook_id"), "anyone who can guess this id can run the automation; use a long random one (16 characters or more)");
            }
            let mut allowed_methods = Vec::new();
            match m.get("allowed_methods") {
                None => allowed_methods = vec!["POST".to_owned(), "PUT".to_owned()],
                Some(v) => {
                    for x in strings(Some(v)) {
                        let up = x.to_uppercase();
                        if ["GET", "HEAD", "POST", "PUT"].contains(&up.as_str()) {
                            allowed_methods.push(up);
                        } else {
                            p.err(
                                &format!("{path}/allowed_methods"),
                                format!("{x:?} isn't one of GET, HEAD, POST, PUT"),
                            );
                        }
                    }
                    if allowed_methods.is_empty() {
                        p.err(
                            &format!("{path}/allowed_methods"),
                            "allowed_methods needs at least one of GET, HEAD, POST, PUT",
                        );
                    }
                }
            }
            let local_only = match m.get("local_only") {
                None => true,
                Some(Value::Bool(b)) => *b,
                Some(_) => {
                    p.err(&format!("{path}/local_only"), "local_only must be true or false");
                    true
                }
            };
            TriggerKind::Webhook { webhook_id, allowed_methods, local_only }
        }
        "state" => {
            p.unknown_keys(m, path, &k(&["entity_id", "attribute", "from", "to", "not_from", "not_to", "for"]));
            TriggerKind::State {
                entity_ids: p.entity_ids(m, path),
                attribute: m.get("attribute").and_then(Value::as_str).map(str::to_owned),
                from: p.matcher(m, "from", "not_from"),
                to: p.matcher(m, "to", "not_to"),
                r#for: p.dur(m, "for", path),
            }
        }
        "numeric_state" => {
            p.unknown_keys(m, path, &k(&["entity_id", "attribute", "above", "below", "for"]));
            let (above, below) = (p.num(m, "above", path), p.num(m, "below", path));
            if above.is_none() && below.is_none() {
                p.err(path, "numeric_state needs above, below or both");
            }
            if let (Some(a), Some(b)) = (above, below)
                && a >= b
            {
                p.err(&format!("{path}/above"), format!("above ({a}) must be less than below ({b})"));
            }
            TriggerKind::NumericState {
                entity_ids: p.entity_ids(m, path),
                attribute: m.get("attribute").and_then(Value::as_str).map(str::to_owned),
                above,
                below,
                r#for: p.dur(m, "for", path),
            }
        }
        "time" => {
            p.unknown_keys(m, path, &k(&["at"]));
            let raw = match m.get("at") {
                Some(Value::Array(a)) => a.clone(),
                Some(v) => vec![v.clone()],
                None => {
                    p.err(&format!("{path}/at"), "at is required, e.g. \"22:00\"");
                    vec![]
                }
            };
            let (mut at, mut entities) = (Vec::new(), Vec::new());
            for (i, v) in raw.iter().enumerate() {
                let here = format!(
                    "{path}/at{}",
                    if m.get("at").is_some_and(Value::is_array) { format!("/{i}") } else { String::new() }
                );
                match (time_of_day(v), crate::time_at::parse(v)) {
                    (Ok(t), _) => at.push(t),
                    (_, Some(Ok(e))) => entities.push(e),
                    (_, Some(Err(e))) => p.err(&here, e),
                    (Err(e), None) => p.err(&here, format!("{e}, or an input_datetime or timestamp sensor")),
                }
            }
            TriggerKind::Time { at, entities }
        }
        "time_pattern" => {
            p.unknown_keys(m, path, &k(&["hours", "minutes", "seconds"]));
            let mut pat = |key: &str, max: u32| -> Pattern {
                let Some(v) = m.get(key) else { return Pattern::Any };
                let s = match v {
                    Value::Number(n) => n.to_string(),
                    Value::String(s) => s.trim().to_owned(),
                    _ => String::new(),
                };
                let parsed = if s == "*" {
                    Some(Pattern::Any)
                } else if let Some(n) = s.strip_prefix('/') {
                    n.parse::<u32>().ok().filter(|n| *n > 0 && *n <= max).map(Pattern::Every)
                } else {
                    s.parse::<u32>().ok().filter(|n| *n <= max).map(Pattern::At)
                };
                parsed.unwrap_or_else(|| {
                    p.err(
                        &format!("{path}/{key}"),
                        format!("{key} must be \"*\", a number up to {max}, or \"/N\" (every N)"),
                    );
                    Pattern::Any
                })
            };
            let (hours, minutes, seconds) = (pat("hours", 23), pat("minutes", 59), pat("seconds", 59));
            // HA: unset smaller units default to 0 once a larger one is set.
            let set = |k: &str| m.contains_key(k);
            let minutes = if !set("minutes") && set("hours") { Pattern::At(0) } else { minutes };
            let seconds = if !set("seconds") && (set("hours") || set("minutes")) { Pattern::At(0) } else { seconds };
            if !set("hours") && !set("minutes") && !set("seconds") {
                p.err(path, "time_pattern needs hours, minutes or seconds");
            }
            TriggerKind::TimePattern { hours, minutes, seconds }
        }
        "sun" => {
            p.unknown_keys(m, path, &k(&["event", "offset"]));
            let event = match m.get("event") {
                Some(v) => sun_spec(p, v, &format!("{path}/event")),
                None => {
                    p.err(&format!("{path}/event"), "event is required (sunrise or sunset)");
                    None
                }
            };
            let off = match m.get("offset").map(offset) {
                None => 0,
                Some(Ok(o)) => o,
                Some(Err(e)) => {
                    p.err(&format!("{path}/offset"), e);
                    0
                }
            };
            TriggerKind::Sun { event: event.unwrap_or(SunEvent::Sunset), offset: off }
        }
        "mqtt" => {
            p.unknown_keys(m, path, &k(&["topic", "payload", "value_template", "qos", "encoding"]));
            let topic = m.get("topic").and_then(Value::as_str).unwrap_or("").to_string();
            if !crate::mqtt::valid_filter(&topic) {
                p.err(&format!("{path}/topic"), "a valid MQTT topic filter is required (up to 1024 bytes; + matches one level, # the remaining levels)");
            }
            let mut text = |key: &str| match m.get(key) {
                None => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => {
                    p.err(&format!("{path}/{key}"), "must be text");
                    None
                }
            };
            let payload = text("payload");
            let value_template = text("value_template");
            if let Some(template) = &value_template
                && let Err(error) = crate::mqtt::check_template(template)
            {
                p.err(&format!("{path}/value_template"), error);
            }
            let qos = match m.get("qos") {
                None => 0,
                Some(value) => match value.as_u64().filter(|q| *q <= 2) {
                    Some(qos) => qos as u8,
                    None => {
                        p.err(&format!("{path}/qos"), "MQTT QoS must be 0, 1 or 2");
                        0
                    }
                },
            };
            if m.get("encoding").is_some_and(|e| e.as_str().is_none_or(|e| !e.eq_ignore_ascii_case("utf-8"))) {
                p.err(&format!("{path}/encoding"), "MQTT triggers currently support UTF-8 payloads only");
            }
            TriggerKind::Mqtt { topic, qos, payload, value_template }
        }
        "event" => {
            p.unknown_keys(m, path, &k(&["event_type", "event_data"]));
            let event_types: Vec<String> = strings(m.get("event_type"))
                .iter()
                .map(|t| runewatt_core::event_types::canonical(t).to_owned())
                .collect();
            if event_types.is_empty() {
                p.err(&format!("{path}/event_type"), "event_type is required");
            }
            let event_data = match m.get("event_data") {
                None => Map::new(),
                Some(Value::Object(d)) => d.clone(),
                Some(_) => {
                    p.err(&format!("{path}/event_data"), "event_data must be an object");
                    Map::new()
                }
            };
            TriggerKind::Event { event_types, event_data }
        }
        "conversation" => {
            p.unknown_keys(m, path, &k(&["command"]));
            // Not `strings`: a sentence can have a comma in it.
            let commands: Vec<String> = match m.get("command") {
                Some(Value::String(s)) => vec![s.trim().to_owned()],
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|s| s.trim().to_owned()).collect(),
                _ => vec![],
            };
            if commands.iter().all(String::is_empty) {
                p.err(&format!("{path}/command"), "command is required: a sentence, or a list of them");
            }
            for (i, c) in commands.iter().enumerate() {
                match crate::sentence::parse(c) {
                    Ok(nodes) if !nodes.is_empty() => {}
                    Ok(_) => p.err(&format!("{path}/command/{i}"), "the sentence has no words"),
                    Err(e) => p.err(&format!("{path}/command/{i}"), e),
                }
            }
            TriggerKind::Conversation { commands }
        }
        "persistent_notification" => {
            p.unknown_keys(m, path, &k(&["notification_id", "update_type"]));
            let notification_id = match m.get("notification_id") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if s.trim().is_empty() => None,
                Some(Value::String(s)) => Some(s.trim().to_owned()),
                Some(_) => {
                    p.err(&format!("{path}/notification_id"), "notification_id must be text");
                    None
                }
            };
            let update_types = strings(m.get("update_type"));
            for (i, u) in update_types.iter().enumerate() {
                if !NOTIFICATION_UPDATES.contains(&u.as_str()) {
                    p.err(
                        &format!("{path}/update_type/{i}"),
                        format!("{u:?} isn't one of {}", NOTIFICATION_UPDATES.join(", ")),
                    );
                }
            }
            TriggerKind::PersistentNotification { notification_id, update_types }
        }
        "tag" => {
            p.unknown_keys(m, path, &k(&["tag_id", "device_id"]));
            let tag_ids = strings(m.get("tag_id"));
            if tag_ids.is_empty() {
                p.err(&format!("{path}/tag_id"), "tag_id is required");
            }
            TriggerKind::Tag { tag_ids, device_ids: strings(m.get("device_id")) }
        }
        "" => {
            p.err(&format!("{path}/trigger"), format!("each trigger needs a type: {TRIGGER_TYPES}"));
            return None;
        }
        other => {
            p.err(&format!("{path}/trigger"), format!("{other:?} triggers aren't supported yet ({TRIGGER_TYPES})"));
            return None;
        }
    };
    let enabled = m.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    enabled.then_some(Trigger { id, platform, kind })
}

fn parse_conditions(p: &mut P<'_>, v: Option<&Value>, path: &str, depth: usize) -> Vec<Condition> {
    match v {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            a.iter().enumerate().filter_map(|(i, c)| parse_condition(p, c, &format!("{path}/{i}"), depth)).collect()
        }
        Some(_) => {
            p.err(path, "conditions must be a list");
            Vec::new()
        }
    }
}

fn parse_condition(p: &mut P<'_>, v: &Value, path: &str, depth: usize) -> Option<Condition> {
    if depth > MAX_DEPTH {
        p.err(path, format!("conditions nest more than {MAX_DEPTH} deep"));
        return None;
    }
    let m = p.obj(v, path, "condition")?;
    if m.get("enabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let kind = m.get("condition").and_then(Value::as_str).unwrap_or("");
    let common = ["condition", "alias", "enabled"];
    let k =
        |extra: &[&'static str]| -> Vec<&'static str> { common.iter().copied().chain(extra.iter().copied()).collect() };
    let allowed: &[&str] = if kind == "template" { &["value_template"] } else { &["conditions"] };
    if let Some(key) = templated_key(m, allowed) {
        p.err(
            &format!("{path}/{}", esc(key)),
            "templates can't be used here; use a template condition (value_template)",
        );
        return None;
    }
    Some(match kind {
        "zone" => {
            p.unknown_keys(m, path, &k(&["entity_id", "zone"]));
            Condition::Zone {
                entity_ids: p.entity_ids(m, path),
                zones: zone_id(p, m.get("zone"), &format!("{path}/zone")),
            }
        }
        "device" => {
            // Sugar for a state condition on one of the device's entities.
            p.unknown_keys(m, path, &k(&["device_id", "domain", "entity_id", "type", "for", "metadata"]));
            let (entity, domain) = device_target(p, m, path)?;
            let ty = m.get("type").and_then(Value::as_str).unwrap_or("");
            let Some(Some(state)) = device_state(ty, &domain).filter(|_| DEVICE_CONDITION_TYPES.contains(&ty)) else {
                p.err(&format!("{path}/type"), format!("type must be one of {}", DEVICE_CONDITION_TYPES.join(", ")));
                return None;
            };
            Condition::State {
                entity_ids: vec![entity],
                attribute: None,
                states: vec![state.to_owned()],
                r#for: p.dur(m, "for", path),
            }
        }
        "template" => {
            p.unknown_keys(m, path, &k(&["value_template"]));
            match m.get("value_template").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                Some(src) => Condition::Template(src.to_owned()),
                None => {
                    p.err(
                        &format!("{path}/value_template"),
                        "value_template is required, e.g. \"{{ is_state('person.ann', 'home') }}\"",
                    );
                    return None;
                }
            }
        }
        "mode" => {
            // Sugar for a state condition on the house's mode.
            p.unknown_keys(m, path, &k(&["mode", "for"]));
            let states = match m.get("mode") {
                Some(Value::String(s)) => vec![s.clone()],
                other => strings(other),
            };
            if states.is_empty() {
                p.err(&format!("{path}/mode"), format!("mode is required ({})", HOME_MODES.join(", ")));
            }
            for s in &states {
                if !HOME_MODES.contains(&s.as_str()) {
                    p.warn(&format!("{path}/mode"), format!("{s:?} isn't a mode ({})", HOME_MODES.join(", ")));
                }
            }
            Condition::State {
                entity_ids: vec![HOME_MODE_ENTITY.into()],
                attribute: None,
                states,
                r#for: p.dur(m, "for", path),
            }
        }
        "state" => {
            p.unknown_keys(m, path, &k(&["entity_id", "attribute", "state", "for", "match"]));
            let states = match m.get("state") {
                Some(Value::Array(_) | Value::String(_)) => {
                    // A list, or one value (which may itself contain a comma, unlike entity ids).
                    match m.get("state") {
                        Some(Value::String(s)) => vec![s.clone()],
                        other => strings(other),
                    }
                }
                Some(v @ (Value::Number(_) | Value::Bool(_))) => vec![v.to_string()],
                _ => {
                    p.err(&format!("{path}/state"), "state is required");
                    vec![]
                }
            };
            Condition::State {
                entity_ids: p.entity_ids(m, path),
                attribute: m.get("attribute").and_then(Value::as_str).map(str::to_owned),
                states,
                r#for: p.dur(m, "for", path),
            }
        }
        "numeric_state" => {
            p.unknown_keys(m, path, &k(&["entity_id", "attribute", "above", "below"]));
            let (above, below) = (p.num(m, "above", path), p.num(m, "below", path));
            if above.is_none() && below.is_none() {
                p.err(path, "numeric_state needs above, below or both");
            }
            Condition::NumericState {
                entity_ids: p.entity_ids(m, path),
                attribute: m.get("attribute").and_then(Value::as_str).map(str::to_owned),
                above,
                below,
            }
        }
        "time" => {
            p.unknown_keys(m, path, &k(&["after", "before", "weekday"]));
            let mut t = |key: &str| {
                m.get(key).and_then(|v| time_of_day(v).map_err(|e| p.err(&format!("{path}/{key}"), e)).ok())
            };
            let (after, before) = (t("after"), t("before"));
            let mut weekdays = Vec::new();
            for w in strings(m.get("weekday")) {
                match weekday(&w) {
                    Some(d) => weekdays.push(d),
                    None => p.err(
                        &format!("{path}/weekday"),
                        format!("{w:?} isn't a weekday (mon, tue, wed, thu, fri, sat, sun)"),
                    ),
                }
            }
            if after.is_none() && before.is_none() && weekdays.is_empty() {
                p.err(path, "a time condition needs after, before or weekday");
            }
            Condition::Time { after, before, weekdays }
        }
        "sun" => {
            p.unknown_keys(m, path, &k(&["after", "before", "after_offset", "before_offset"]));
            let mut side = |key: &str, off: &str| -> Option<(SunEvent, Offset)> {
                let e = sun_spec(p, m.get(key)?, &format!("{path}/{key}"))?;
                let o = match m.get(off).map(offset) {
                    None => 0,
                    Some(Ok(o)) => o,
                    Some(Err(e)) => {
                        p.err(&format!("{path}/{off}"), e);
                        0
                    }
                };
                Some((e, o))
            };
            let (after, before) = (side("after", "after_offset"), side("before", "before_offset"));
            if after.is_none() && before.is_none() {
                p.err(path, "a sun condition needs after, before or both");
            }
            Condition::Sun { after, before }
        }
        "trigger" => {
            p.unknown_keys(m, path, &k(&["id"]));
            let ids = match m.get("id") {
                Some(Value::Number(n)) => vec![n.to_string()],
                other => strings(other),
            };
            if ids.is_empty() {
                p.err(&format!("{path}/id"), "id is required (a trigger's id or index)");
            }
            Condition::Trigger { ids }
        }
        "and" | "or" | "not" => {
            p.unknown_keys(m, path, &k(&["conditions"]));
            let inner = parse_conditions(p, m.get("conditions"), &format!("{path}/conditions"), depth + 1);
            match kind {
                "and" => Condition::And(inner),
                "or" => Condition::Or(inner),
                _ => Condition::Not(inner),
            }
        }
        "" => {
            p.err(&format!("{path}/condition"), "each condition needs a type: state, numeric_state, time, sun, trigger, template, mode, zone, device, and, or, not");
            return None;
        }
        other => {
            p.err(&format!("{path}/condition"), format!("{other:?} conditions aren't supported yet"));
            return None;
        }
    })
}

fn parse_actions(p: &mut P<'_>, v: Option<&Value>, path: &str, depth: usize) -> Vec<Action> {
    match v {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            a.iter().enumerate().filter_map(|(i, x)| parse_action(p, x, &format!("{path}/{i}"), depth)).collect()
        }
        Some(_) => {
            p.err(path, "actions must be a list");
            Vec::new()
        }
    }
}

fn parse_action(p: &mut P<'_>, v: &Value, path: &str, depth: usize) -> Option<Action> {
    if depth > MAX_DEPTH {
        p.err(path, format!("actions nest more than {MAX_DEPTH} deep"));
        return None;
    }
    let m = p.obj(v, path, "action")?;
    let enabled = m.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let common = ["alias", "enabled", "continue_on_error"];
    let k =
        |extra: &[&'static str]| -> Vec<&'static str> { common.iter().copied().chain(extra.iter().copied()).collect() };
    let kind = if let Some(a) = m.get("action") {
        p.unknown_keys(m, path, &k(&["action", "target", "data", "response_variable"]));
        let name = a.as_str().unwrap_or("");
        if has_template(a) {
            p.err(
                &format!("{path}/action"),
                "the action name can't be a template (use choose or if to pick between actions)",
            );
            return None;
        }
        let Some((domain, service)) = name.split_once('.').filter(|(d, s)| !d.is_empty() && !s.is_empty()) else {
            p.err(&format!("{path}/action"), "action must be \"domain.service\", e.g. \"light.turn_on\"");
            return None;
        };
        let obj = |key: &str, p: &mut P<'_>| match m.get(key) {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(o)) => o.clone(),
            Some(_) => {
                p.err(&format!("{path}/{key}"), format!("{key} must be an object"));
                Map::new()
            }
        };
        let (target, data) = (obj("target", p), obj("data", p));
        ActionKind::Service(ServiceAction {
            domain: domain.to_lowercase(),
            service: service.to_lowercase(),
            target,
            data,
        })
    } else if let Some(d) = m.get("delay") {
        p.unknown_keys(m, path, &k(&["delay"]));
        if has_template(d) {
            return Some(Action {
                alias: m.get("alias").and_then(Value::as_str).map(str::to_owned),
                enabled,
                continue_on_error: m.get("continue_on_error").and_then(Value::as_bool).unwrap_or(false),
                kind: ActionKind::DelayTemplate(d.clone()),
            });
        }
        match duration(d) {
            Ok(d) => ActionKind::Delay(d),
            Err(e) => {
                p.err(&format!("{path}/delay"), e);
                return None;
            }
        }
    } else if let Some(Value::Array(ts)) = m.get("wait_for_trigger") {
        p.unknown_keys(m, path, &k(&["wait_for_trigger", "timeout", "continue_on_timeout"]));
        let triggers: Vec<Trigger> = ts
            .iter()
            .enumerate()
            .filter_map(|(i, t)| parse_trigger(p, t, &format!("{path}/wait_for_trigger/{i}"), i))
            .collect();
        for (i, t) in triggers.iter().enumerate() {
            if !matches!(
                t.kind,
                TriggerKind::State { .. }
                    | TriggerKind::NumericState { .. }
                    | TriggerKind::Event { .. }
                    | TriggerKind::Mqtt { .. }
                    | TriggerKind::DeviceEvent { .. }
                    | TriggerKind::Tag { .. }
                    | TriggerKind::PersistentNotification { .. }
                    | TriggerKind::Zone { .. }
            ) {
                p.err(
                    &format!("{path}/wait_for_trigger/{i}"),
                    "wait_for_trigger supports state, numeric_state, event, mqtt, tag, persistent_notification, zone, device and mode triggers",
                );
            }
        }
        ActionKind::WaitForTrigger {
            triggers,
            timeout: p.dur(m, "timeout", path),
            continue_on_timeout: m.get("continue_on_timeout").and_then(Value::as_bool).unwrap_or(true),
        }
    } else if let Some(t) = m.get("wait_template") {
        p.unknown_keys(m, path, &k(&["wait_template", "timeout", "continue_on_timeout"]));
        let Some(template) = t.as_str().filter(|s| !s.trim().is_empty()) else {
            p.err(
                &format!("{path}/wait_template"),
                "wait_template must be a template, e.g. \"{{ is_state('lock.front', 'locked') }}\"",
            );
            return None;
        };
        ActionKind::WaitTemplate {
            template: template.to_owned(),
            timeout: p.dur(m, "timeout", path),
            continue_on_timeout: m.get("continue_on_timeout").and_then(Value::as_bool).unwrap_or(true),
        }
    } else if let Some(vars) = m.get("variables") {
        p.unknown_keys(m, path, &k(&["variables"]));
        match vars {
            Value::Object(o) => ActionKind::Variables(o.clone()),
            _ => {
                p.err(&format!("{path}/variables"), "variables must be an object of names and values");
                return None;
            }
        }
    } else if let Some(mode) = m.get("set_mode") {
        // Sugar for selecting the house's mode.
        p.unknown_keys(m, path, &k(&["set_mode"]));
        match mode.as_str() {
            Some(s) if !has_template(mode) && !HOME_MODES.contains(&s) => {
                p.warn(&format!("{path}/set_mode"), format!("{s:?} isn't a mode ({})", HOME_MODES.join(", ")));
            }
            Some(_) => {}
            None => {
                p.err(&format!("{path}/set_mode"), format!("set_mode must be a mode ({})", HOME_MODES.join(", ")));
                return None;
            }
        }
        let mut target = Map::new();
        target.insert("entity_id".into(), json!(HOME_MODE_ENTITY));
        let mut data = Map::new();
        data.insert("option".into(), mode.clone());
        ActionKind::Service(ServiceAction { domain: "select".into(), service: "select_option".into(), target, data })
    } else if m.contains_key("condition") {
        ActionKind::Condition(parse_condition(p, v, path, depth + 1)?)
    } else if let Some(c) = m.get("choose") {
        p.unknown_keys(m, path, &k(&["choose", "default"]));
        let mut options = Vec::new();
        match c {
            Value::Array(opts) => {
                for (i, o) in opts.iter().enumerate() {
                    let op = format!("{path}/choose/{i}");
                    let Some(om) = p.obj(o, &op, "choose option") else { continue };
                    options.push(Choice {
                        conditions: parse_conditions(p, om.get("conditions"), &format!("{op}/conditions"), depth + 1),
                        sequence: parse_actions(p, om.get("sequence"), &format!("{op}/sequence"), depth + 1),
                    });
                }
            }
            _ => p.err(&format!("{path}/choose"), "choose must be a list of {conditions, sequence}"),
        }
        ActionKind::Choose {
            options,
            default: parse_actions(p, m.get("default"), &format!("{path}/default"), depth + 1),
        }
    } else if m.contains_key("if") {
        p.unknown_keys(m, path, &k(&["if", "then", "else"]));
        if !m.contains_key("then") {
            p.err(&format!("{path}/then"), "if needs then");
        }
        ActionKind::If {
            conditions: parse_conditions(p, m.get("if"), &format!("{path}/if"), depth + 1),
            then: parse_actions(p, m.get("then"), &format!("{path}/then"), depth + 1),
            otherwise: parse_actions(p, m.get("else"), &format!("{path}/else"), depth + 1),
        }
    } else if let Some(r) = m.get("repeat") {
        p.unknown_keys(m, path, &k(&["repeat"]));
        let rp = format!("{path}/repeat");
        let rm = p.obj(r, &rp, "repeat")?;
        p.unknown_keys(rm, &rp, &["count", "while", "until", "sequence", "for_each"]);
        let repeat = if let Some(c) = rm.get("count") {
            match c.as_u64().or_else(|| c.as_str().and_then(|s| s.parse().ok())) {
                Some(n) if n <= MAX_REPEAT => Repeat::Count(n),
                _ => {
                    p.err(&format!("{rp}/count"), format!("count must be a whole number up to {MAX_REPEAT}"));
                    Repeat::Count(0)
                }
            }
        } else if rm.contains_key("while") {
            Repeat::While(parse_conditions(p, rm.get("while"), &format!("{rp}/while"), depth + 1))
        } else if rm.contains_key("until") {
            Repeat::Until(parse_conditions(p, rm.get("until"), &format!("{rp}/until"), depth + 1))
        } else if let Some(items) = rm.get("for_each") {
            match items {
                Value::Array(a) if a.len() as u64 > MAX_REPEAT => {
                    p.err(&format!("{rp}/for_each"), format!("for_each has more than {MAX_REPEAT} items"));
                    Repeat::Count(0)
                }
                Value::Array(_) => Repeat::ForEach(items.clone()),
                Value::String(s) if template::is_template(s) => Repeat::ForEach(items.clone()),
                _ => {
                    p.err(&format!("{rp}/for_each"), "for_each must be a list or a template that gives one");
                    Repeat::Count(0)
                }
            }
        } else {
            p.err(&rp, "repeat needs count, while, until or for_each");
            Repeat::Count(0)
        };
        ActionKind::Repeat {
            repeat,
            sequence: parse_actions(p, rm.get("sequence"), &format!("{rp}/sequence"), depth + 1),
        }
    } else if let Some(e) = m.get("event") {
        p.unknown_keys(m, path, &k(&["event", "event_data"]));
        if has_template(e) {
            p.err(&format!("{path}/event"), "the event type can't be a template (event_data can use templates)");
            return None;
        }
        let Some(event_type) = e.as_str().filter(|s| !s.is_empty() && s.len() <= 64) else {
            p.err(&format!("{path}/event"), "event must be an event type (1–64 characters)");
            return None;
        };
        if event_type == "state_changed"
            || event_type == "call_service"
            || event_type == runewatt_core::device_triggers::EVENT
        {
            p.err(&format!("{path}/event"), format!("automations can't fire {event_type}"));
        }
        let event_data = match m.get("event_data") {
            None => Map::new(),
            Some(Value::Object(d)) => d.clone(),
            Some(_) => {
                p.err(&format!("{path}/event_data"), "event_data must be an object");
                Map::new()
            }
        };
        ActionKind::Event { event_type: runewatt_core::event_types::canonical(event_type).to_owned(), event_data }
    } else if let Some(r) = m.get("set_conversation_response") {
        p.unknown_keys(m, path, &k(&["set_conversation_response"]));
        match r {
            Value::String(s) => ActionKind::SetConversationResponse(s.clone()),
            Value::Null => ActionKind::SetConversationResponse(String::new()),
            _ => {
                p.err(&format!("{path}/set_conversation_response"), "must be text (a template)");
                return None;
            }
        }
    } else if let Some(s) = m.get("stop") {
        p.unknown_keys(m, path, &k(&["stop", "error", "response_variable"]));
        ActionKind::Stop {
            reason: s.as_str().unwrap_or("").to_owned(),
            error: m.get("error").and_then(Value::as_bool).unwrap_or(false),
        }
    } else if m.contains_key("sequence") {
        p.unknown_keys(m, path, &k(&["sequence"]));
        ActionKind::Sequence(parse_actions(p, m.get("sequence"), &format!("{path}/sequence"), depth + 1))
    } else if let Some(b) = m.get("parallel") {
        p.unknown_keys(m, path, &k(&["parallel"]));
        let branches = parse_actions(p, Some(b), &format!("{path}/parallel"), depth + 1);
        if branches.len() > MAX_PARALLEL {
            p.err(&format!("{path}/parallel"), format!("parallel runs at most {MAX_PARALLEL} branches"));
        }
        ActionKind::Parallel(branches)
    } else if let Some(s) = m.get("scene") {
        // Sugar for scene.turn_on.
        p.unknown_keys(m, path, &k(&["scene"]));
        let ok = s.as_str().is_some_and(|x| x.starts_with("scene.") || has_template(s));
        if !ok {
            p.err(&format!("{path}/scene"), "scene must be a scene entity, e.g. scene.movie_night");
            return None;
        }
        let mut target = Map::new();
        target.insert("entity_id".into(), s.clone());
        ActionKind::Service(ServiceAction {
            domain: "scene".into(),
            service: "turn_on".into(),
            target,
            data: Map::new(),
        })
    } else if m.contains_key("device_id") {
        // Sugar for a service call on one of the device's entities.
        p.unknown_keys(m, path, &k(&["device_id", "domain", "entity_id", "type", "metadata"]));
        let (entity, domain) = device_target(p, m, path)?;
        let ty = m.get("type").and_then(Value::as_str).unwrap_or("");
        let Some((domain, service)) = device_service(ty, &domain) else {
            let msg = if DEVICE_ACTION_TYPES.contains(&ty) {
                format!("{ty} doesn't work on {entity}")
            } else {
                format!("type must be one of {}", DEVICE_ACTION_TYPES.join(", "))
            };
            p.err(&format!("{path}/type"), msg);
            return None;
        };
        let mut target = Map::new();
        target.insert("entity_id".into(), json!(entity));
        ActionKind::Service(ServiceAction { domain, service, target, data: Map::new() })
    } else {
        p.err(path, "unknown action: use action (a service call), delay, wait_for_trigger, wait_template, condition, choose, if, repeat, variables, event, set_mode, scene, device_id, parallel, stop or sequence");
        return None;
    };
    Some(Action {
        alias: m.get("alias").and_then(Value::as_str).map(str::to_owned),
        enabled,
        continue_on_error: m.get("continue_on_error").and_then(Value::as_bool).unwrap_or(false),
        kind,
    })
}

/// Is `id` usable as an automation id (and in `automation.<id>`)?
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !id.starts_with('_')
        && !id.ends_with('_')
}

/// Parse a document (normalizing it first). Returns the automation (when it could be built
/// at all) and every problem found. An automation with error-severity problems must not run.
pub fn parse(doc: &Value) -> (Option<Automation>, Vec<Problem>) {
    let source = normalize(doc);
    let mut problems = Vec::new();
    let mut p = P { problems: &mut problems };
    let Some(m) = p.obj(&source, "", "automation") else { return (None, problems) };
    p.unknown_keys(
        m,
        "",
        &[
            "id",
            "alias",
            "description",
            "mode",
            "max",
            "max_exceeded",
            "triggers",
            "conditions",
            "actions",
            "variables",
            "trace",
            "initial_state",
        ],
    );
    let variables = match m.get("variables") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(_) => {
            p.err("/variables", "variables must be an object of names and values");
            Map::new()
        }
    };
    // Templates: syntax, and functions or filters that don't exist.
    for (path, src) in templates(&source) {
        if let Err(e) = template::check(&src) {
            p.err(&path, format!("template: {e}"));
        }
    }
    let id = m.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
    if !valid_id(&id) {
        p.err("/id", "id is required: lowercase letters, digits and _ (up to 64), e.g. \"porch_at_sunset\"");
    }
    let alias = m.get("alias").and_then(Value::as_str).unwrap_or("").trim().to_owned();
    if alias.is_empty() {
        p.warn("/alias", "give the automation a name (alias)");
    }
    if alias.len() > 200 {
        p.err("/alias", "alias is longer than 200 characters");
    }
    let mode = match m.get("mode").and_then(Value::as_str).unwrap_or("single") {
        "single" => Mode::Single,
        "restart" => Mode::Restart,
        "queued" => Mode::Queued,
        "parallel" => Mode::Parallel,
        other => {
            p.err("/mode", format!("mode {other:?} isn't one of single, restart, queued, parallel"));
            Mode::Single
        }
    };
    let max = match m.get("max") {
        None => 10,
        Some(v) => match v.as_u64() {
            Some(n) if (1..=MAX_PARALLEL as u64).contains(&n) => n as usize,
            _ => {
                p.err("/max", format!("max must be between 1 and {MAX_PARALLEL}"));
                10
            }
        },
    };
    let triggers: Vec<Trigger> = match m.get("triggers") {
        Some(Value::Array(a)) => {
            a.iter().enumerate().filter_map(|(i, t)| parse_trigger(&mut p, t, &format!("/triggers/{i}"), i)).collect()
        }
        _ => Vec::new(),
    };
    if m.get("triggers").and_then(Value::as_array).is_none_or(Vec::is_empty) {
        p.warn("/triggers", "no triggers: this automation only runs when started by hand");
    }
    let conditions = parse_conditions(&mut p, m.get("conditions"), "/conditions", 0);
    let actions = parse_actions(&mut p, m.get("actions"), "/actions", 0);
    if m.get("actions").and_then(Value::as_array).is_none_or(Vec::is_empty) {
        p.err("/actions", "an automation needs at least one action");
    }
    // Duplicate trigger ids make `condition: trigger` ambiguous.
    for (i, t) in triggers.iter().enumerate() {
        if triggers[..i].iter().any(|o| o.id == t.id) {
            p.warn(format!("/triggers/{i}/id").as_str(), format!("another trigger already has id {:?}", t.id));
        }
    }
    let description = m.get("description").and_then(Value::as_str).unwrap_or("").to_owned();
    let auto = Automation { id, alias, description, mode, max, triggers, conditions, actions, variables, source };
    (Some(auto), problems)
}

/// Parse a script document (HA's shape: `alias`, `description`, `icon`, `mode`, `max`,
/// `fields`, `variables`, `sequence`). The script comes back as an [`Automation`] with no
/// triggers or conditions, its `sequence` as the actions; its `source` is the normalized script
/// document. Problem paths point into the script document (`/sequence/0/...`).
pub fn parse_script(doc: &Value) -> (Option<Automation>, Vec<Problem>) {
    let mut problems = Vec::new();
    let Some(m) = doc.as_object() else {
        problems.push(Problem {
            path: String::new(),
            message: "a script must be an object".into(),
            severity: Severity::Error,
        });
        return (None, problems);
    };
    let mut as_auto = Map::new();
    let mut p = P { problems: &mut problems };
    for (k, v) in m {
        match k.as_str() {
            "id" | "alias" | "description" | "mode" | "max" | "max_exceeded" | "variables" | "trace" => {
                as_auto.insert(k.clone(), v.clone());
            }
            // A single action is a sequence of one (HA allows it).
            "sequence" => {
                let seq = if v.is_object() { json!([v]) } else { v.clone() };
                as_auto.insert("actions".into(), seq);
            }
            "icon" => {
                if !v.is_string() && !v.is_null() {
                    p.err("/icon", "icon must be text, e.g. \"mdi:movie-open\"");
                }
            }
            "fields" => match v {
                Value::Null => {}
                Value::Object(f) => {
                    for (name, spec) in f {
                        if !spec.is_object() && !spec.is_null() {
                            p.err(
                                &format!("/fields/{}", esc(name)),
                                "a field is an object (name, description, required, default, example, selector)",
                            );
                        }
                    }
                }
                _ => p.err("/fields", "fields must be an object of field names"),
            },
            other => p.warn(&format!("/{}", esc(other)), format!("{other:?} isn't used here (it is ignored)")),
        }
    }
    let (auto, more) = parse(&Value::Object(as_auto));
    problems.extend(more.into_iter().filter(|x| x.path != "/triggers").map(|mut x| {
        if let Some(rest) = x.path.strip_prefix("/actions") {
            x.path = format!("/sequence{rest}");
        }
        x.message = x.message.replace("an automation needs at least one action", "a script needs at least one action");
        x.message = x.message.replace("give the automation a name", "give the script a name");
        x
    }));
    let auto = auto.map(|mut a| {
        let mut src = a.source.as_object().cloned().unwrap_or_default();
        if let Some(actions) = src.remove("actions") {
            src.insert("sequence".into(), actions);
        }
        for empty in ["triggers", "conditions"] {
            if src.get(empty).and_then(Value::as_array).is_none_or(Vec::is_empty) {
                src.remove(empty);
            }
        }
        for keep in ["icon", "fields"] {
            if let Some(v) = m.get(keep).filter(|v| !v.is_null()) {
                src.insert(keep.into(), v.clone());
            }
        }
        a.source = Value::Object(src);
        a
    });
    (auto, problems)
}

/// Visit every action (recursively).
pub fn walk_actions<'a>(actions: &'a [Action], path: &str, f: &mut dyn FnMut(&'a Action, &str)) {
    for (i, a) in actions.iter().enumerate() {
        let p = format!("{path}/{i}");
        f(a, &p);
        match &a.kind {
            ActionKind::Choose { options, default } => {
                for (j, o) in options.iter().enumerate() {
                    walk_actions(&o.sequence, &format!("{p}/choose/{j}/sequence"), f);
                }
                walk_actions(default, &format!("{p}/default"), f);
            }
            ActionKind::If { then, otherwise, .. } => {
                walk_actions(then, &format!("{p}/then"), f);
                walk_actions(otherwise, &format!("{p}/else"), f);
            }
            ActionKind::Repeat { sequence, .. } => walk_actions(sequence, &format!("{p}/repeat/sequence"), f),
            ActionKind::Sequence(s) => walk_actions(s, &format!("{p}/sequence"), f),
            ActionKind::Parallel(b) => walk_actions(b, &format!("{p}/parallel"), f),
            _ => {}
        }
    }
}

/// Visit every condition (top level, nested, inside actions), with its path.
pub fn walk_conditions<'a>(a: &'a Automation, f: &mut dyn FnMut(&'a Condition, &str)) {
    fn rec<'a>(cs: &'a [Condition], path: &str, f: &mut dyn FnMut(&'a Condition, &str)) {
        for (i, c) in cs.iter().enumerate() {
            let p = format!("{path}/{i}");
            f(c, &p);
            if let Condition::And(x) | Condition::Or(x) | Condition::Not(x) = c {
                rec(x, &format!("{p}/conditions"), f);
            }
        }
    }
    rec(&a.conditions, "/conditions", f);
    walk_actions(&a.actions, "/actions", &mut |act, p| match &act.kind {
        ActionKind::Condition(c) => rec(std::slice::from_ref(c), &format!("{p}/.."), f),
        ActionKind::Choose { options, .. } => {
            for (j, o) in options.iter().enumerate() {
                rec(&o.conditions, &format!("{p}/choose/{j}/conditions"), f);
            }
        }
        ActionKind::If { conditions, .. } => rec(conditions, &format!("{p}/if"), f),
        ActionKind::Repeat { repeat: Repeat::While(c) | Repeat::Until(c), .. } => rec(c, &format!("{p}/repeat"), f),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(p: &[Problem]) -> Vec<&str> {
        p.iter().filter(|x| x.severity == Severity::Error).map(|x| x.path.as_str()).collect()
    }

    #[test]
    fn parses_the_current_syntax() {
        let (a, problems) = parse(&json!({
            "id": "porch", "alias": "Porch at sunset", "mode": "restart",
            "triggers": [
                {"trigger": "sun", "event": "sunset", "offset": "-00:15:00"},
                {"trigger": "state", "entity_id": "binary_sensor.door", "to": "on", "for": {"minutes": 2}, "id": "door"}
            ],
            "conditions": [{"condition": "or", "conditions": [
                {"condition": "state", "entity_id": "person.ann", "state": "home"},
                {"condition": "time", "after": "22:00", "before": "06:00", "weekday": ["mon", "fri"]}
            ]}],
            "actions": [
                {"action": "light.turn_on", "target": {"entity_id": "light.porch"}, "data": {"brightness_pct": 60}},
                {"delay": "00:00:05"},
                {"choose": [{"conditions": [{"condition": "trigger", "id": "door"}], "sequence": [{"event": "door_left_open"}]}], "default": [{"stop": "done"}]}
            ]
        }));
        assert!(errors(&problems).is_empty(), "{problems:?}");
        let a = a.unwrap();
        assert_eq!(a.mode, Mode::Restart);
        assert_eq!(a.triggers[0].kind, TriggerKind::Sun { event: SunEvent::Sunset, offset: -900 });
        assert_eq!(a.triggers[1].id, "door");
        assert!(matches!(&a.triggers[1].kind, TriggerKind::State { r#for: Some(d), .. } if d.as_secs() == 120));
        assert!(matches!(&a.actions[1].kind, ActionKind::Delay(d) if d.as_secs() == 5));
    }

    #[test]
    fn accepts_older_spellings() {
        let (a, problems) = parse(&json!({
            "id": "old", "alias": "Old style",
            "trigger": {"platform": "state", "entity_id": "light.a", "to": "on"},
            "condition": {"condition": "state", "entity_id": "light.b", "state": "off"},
            "action": {"service": "light.turn_on", "data_template": {"entity_id": "light.b"}}
        }));
        assert!(errors(&problems).is_empty(), "{problems:?}");
        let a = a.unwrap();
        assert_eq!(a.triggers.len(), 1);
        assert_eq!(a.conditions.len(), 1);
        match &a.actions[0].kind {
            ActionKind::Service(s) => assert_eq!(s.entity_ids(), vec!["light.b"]),
            other => panic!("{other:?}"),
        }
        assert_eq!(a.source["triggers"][0]["trigger"], "state", "stored normalized");
    }

    #[test]
    fn reports_every_problem_with_its_path() {
        let (_, problems) = parse(&json!({
            "id": "Bad Id",
            "triggers": [{"trigger": "state"}, {"trigger": "geo_location"}, {"trigger": "time", "at": "25:00"}],
            "conditions": [{"condition": "numeric_state", "entity_id": "sensor.t"}],
            "actions": [{"action": "lightturn_on"}, {"delay": "soon"}, {"repeat": {"count": 99999, "sequence": []}}, {"bogus": 1}]
        }));
        let e = errors(&problems);
        for path in [
            "/id",
            "/triggers/0/entity_id",
            "/triggers/1/trigger",
            "/triggers/2/at",
            "/conditions/0",
            "/actions/0/action",
            "/actions/1/delay",
            "/actions/2/repeat/count",
            "/actions/3",
        ] {
            assert!(e.contains(&path), "missing {path} in {problems:#?}");
        }
    }

    #[test]
    fn durations_and_offsets() {
        assert_eq!(duration(&json!(90)).unwrap().as_secs(), 90);
        assert_eq!(duration(&json!("01:02:03")).unwrap().as_secs(), 3723);
        assert_eq!(duration(&json!("00:05")).unwrap().as_secs(), 300);
        assert_eq!(duration(&json!({"minutes": 1, "seconds": 30})).unwrap().as_secs(), 90);
        assert!(duration(&json!("8 days")).is_err());
        assert!(duration(&json!({"days": 30})).is_err());
        assert_eq!(offset(&json!("-00:30:00")).unwrap(), -1800);
        assert_eq!(offset(&json!(-60)).unwrap(), -60);
    }

    #[test]
    fn time_pattern_defaults_follow_ha() {
        let (a, problems) = parse(
            &json!({"id": "p", "alias": "p", "triggers": [{"trigger": "time_pattern", "minutes": "/5"}], "actions": [{"event": "x"}]}),
        );
        assert!(errors(&problems).is_empty(), "{problems:?}");
        assert_eq!(
            a.unwrap().triggers[0].kind,
            TriggerKind::TimePattern { hours: Pattern::Any, minutes: Pattern::Every(5), seconds: Pattern::At(0) }
        );
    }
}
