//! Helpers: entities that hold a value the owner sets (HA's `input_boolean`, `input_number`,
//! `input_select`, `input_text`, `input_button`, `input_datetime`, `counter`, `timer` and
//! `schedule`), template sensors and groups.
//!
//! Each kind is kept in `.storage/<domain>` in Home Assistant's format (`{"items": [...]}`) and
//! managed with HA's WebSocket commands (`input_boolean/list`, `/create`, `/update`, `/delete`,
//! the same for each kind). A helper's entity is registered with the kind as its platform and
//! the helper's id as its unique id, as in HA, so an entity brought over by `runewatt import-ha`
//! is taken over by the helper of the same id.
//!
//! At start a helper gets its configured `initial` value if it has one, else its last value
//! (from `core.restore_state`), else the kind's default; a counter restores unless `restore` is
//! false. Values change through the kinds' services (`input_boolean.toggle`,
//! `counter.increment`, ...), which check them against the helper's settings.
//!
//! A timer runs in the background and finishes by itself, firing `timer.finished`; its run is
//! kept by the timer's id, so a new entity id doesn't disturb it. One with `restore` picks up
//! where it was after a restart (finishing then if its time ran out while Runewatt was down).
//!
//! A schedule is on during its blocks of each weekday (`monday: [{from, to, data}]`, ...) and off
//! between them, in the home's time zone, flipping at each block's start and end
//! (`follow_schedules`). While on, the block's `data` shows as attributes; `next_event` is the
//! next start or end. `schedule.get_schedule` answers with each one's week.
//!
//! A template sensor (kind `template`) is a `sensor.*` or `binary_sensor.*` whose state is a
//! template, as Home Assistant's template helpers are. It's worked out again when an entity it
//! read changes (at most once a second each, so two that read each other can't race), and each
//! minute if it reads the time or every state (`follow_templates`). It has no services.
//!
//! A group (kind `group`) is an entity of its members' domain (`light.*`, `switch.*`, `fan.*`,
//! `binary_sensor.*` or `sensor.*`) whose state comes from theirs, as Home Assistant's group
//! helpers work: on if any member is on (or only if all are, with `all`), or for sensors their
//! lowest, highest, mean, ... A light, switch or fan group passes its services to its members.
//! A group can hold groups, but never itself, however deep.
//!
//! An alarm (kind `alarm`) is an `alarm_control_panel.*` that watches the home's own sensors,
//! with exit and entry delays and an optional code (`alarm.rs`, `alarm_code.rs`,
//! `alarm_run.rs`; docs/alarm.md).
//!
//! A list (kind `todo`) is a `todo.*` list Runewatt keeps itself, such as the groceries, that
//! every screen can add to and check off (`lists.rs`).

mod alarm;
mod alarm_code;
mod alarm_run;
mod lists;
mod refit;

use crate::entity_services::EntityServiceRouter;
use crate::restore;
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use futures::FutureExt;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_automation::template::{Reader, Renderer, Seen, allow_all};
use runewatt_core::event::event_types::ENTITY_REGISTRY_UPDATED;
use runewatt_core::registry::EntityRegistration;
use runewatt_core::storage::Store;
use runewatt_core::{Context, EntityId, Runewatt, ServiceCall, ServiceError, SetStateOptions, State};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

/// The kinds of helper.
pub const DOMAINS: &[&str] = &[
    "input_boolean",
    "input_button",
    "input_number",
    "input_select",
    "input_text",
    "input_datetime",
    "counter",
    "timer",
    "schedule",
    "template",
    "group",
    "alarm",
    "todo",
];

/// What a group can be a group of.
const GROUP_TYPES: &[&str] = &["binary_sensor", "sensor", "light", "switch", "fan"];
/// How a sensor group combines its members.
const SENSOR_TYPES: &[&str] = &["min", "max", "mean", "median", "last", "range", "sum"];
/// The most members a group can have.
const MAX_MEMBERS: usize = 500;

/// A schedule's days, as HA names them, Monday first.
const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
/// The most blocks in one day of a schedule.
const MAX_BLOCKS: usize = 100;
/// The most attributes a schedule block's `data` can give.
const MAX_DATA: usize = 50;
const END_OF_DAY: u32 = 24 * 3600;

const MAX_NAME: usize = 255;
const MAX_ITEMS: usize = 5_000;
const MAX_OPTIONS: usize = 1_000;
/// HA's longest text state.
const MAX_TEXT: i64 = 255;

type Item = Map<String, Value>;

fn domain_of(d: &str) -> Option<&'static str> {
    DOMAINS.iter().copied().find(|x| *x == d)
}

pub struct Helpers {
    runewatt: Runewatt,
    router: Arc<EntityServiceRouter>,
    config_dir: Option<PathBuf>,
    inner: Mutex<Inner>,
    /// Held across each create, update or delete, from reading the items to saving them, so
    /// two at once can't lose one.
    edits: Mutex<()>,
    /// Held across each `follow_rename`. The entity websocket call and the registry watcher both
    /// move a renamed helper; whichever comes second must wait until the first has published the
    /// state under the new id, or it returns before the state is there.
    renames: Mutex<()>,
    /// Wakes `follow_schedules` when a schedule is added or changed.
    schedules_changed: Arc<tokio::sync::Notify>,
    /// What each template sensor read when last worked out, and when, by its id.
    templates: Mutex<HashMap<String, Rendered>>,
    /// Held while an alarm code is checked, so codes are checked one at a time.
    alarm_gate: tokio::sync::Mutex<()>,
    /// The lists' items, by list id. Taken after `inner` when both are held.
    lists: Mutex<lists::Lists>,
}

struct Rendered {
    seen: Seen,
    at: std::time::Instant,
}

/// A template sensor's entity domain; every other helper's entity is in its own kind's domain.
fn entity_domain<'a>(domain: &'a str, item: &Item) -> &'a str {
    match domain {
        "template" if str_of(item, "template_type") == Some("binary_sensor") => "binary_sensor",
        "template" => "sensor",
        "group" => {
            let t = str_of(item, "group_type").unwrap_or_default();
            GROUP_TYPES.iter().copied().find(|g| *g == t).unwrap_or("binary_sensor")
        }
        "alarm" => "alarm_control_panel",
        d => d,
    }
}

/// A group's members.
fn members(item: &Item) -> impl Iterator<Item = &str> {
    item.get("entities").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str)
}

/// An on-or-off group's state from its members' (`None` for one that isn't there).
fn on_off_group(states: &[Option<&str>], all: bool) -> &'static str {
    let known: Vec<&str> =
        states.iter().flatten().copied().filter(|s| !matches!(*s, "unknown" | "unavailable")).collect();
    if states.iter().all(|s| s.is_none_or(|s| s == "unavailable")) {
        return "unavailable";
    }
    if known.is_empty() {
        return "unknown";
    }
    if all {
        if known.iter().any(|s| *s != "on") {
            "off"
        } else if known.len() < states.len() {
            "unknown"
        } else {
            "on"
        }
    } else if known.contains(&"on") {
        "on"
    } else {
        "off"
    }
}

/// A sensor group's state from its members' numbers (`(entity, value, last updated)`), and the
/// member it came from for `min`, `max` and `last`.
fn sensor_group(how: &str, values: &[(String, f64, DateTime<Utc>)]) -> Option<(f64, Option<String>)> {
    if values.is_empty() {
        return None;
    }
    let cmp = |a: &&(String, f64, DateTime<Utc>), b: &&(String, f64, DateTime<Utc>)| a.1.total_cmp(&b.1);
    let n = values.len() as f64;
    Some(match how {
        "min" => values.iter().min_by(cmp).map(|v| (v.1, Some(v.0.clone())))?,
        "max" => values.iter().max_by(cmp).map(|v| (v.1, Some(v.0.clone())))?,
        "last" => values.iter().max_by_key(|v| v.2).map(|v| (v.1, Some(v.0.clone())))?,
        "sum" => (values.iter().map(|v| v.1).sum(), None),
        "range" => {
            let (lo, hi) = (values.iter().min_by(cmp)?.1, values.iter().max_by(cmp)?.1);
            (hi - lo, None)
        }
        "median" => {
            let mut v: Vec<f64> = values.iter().map(|v| v.1).collect();
            v.sort_by(f64::total_cmp);
            let mid = v.len() / 2;
            (if v.len().is_multiple_of(2) { (v[mid - 1] + v[mid]) / 2.0 } else { v[mid] }, None)
        }
        _ => (values.iter().map(|v| v.1).sum::<f64>() / n, None),
    })
}

/// A number as a sensor group shows it: to two places at most.
fn group_number(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 && r.abs() < 1e15 { format!("{r:.0}") } else { format!("{r}") }
}

/// The most characters a state can have, as in Home Assistant.
const MAX_STATE: usize = 255;

/// A template sensor's result as its state.
fn sensor_state(v: &Value) -> Option<String> {
    let s = match v {
        Value::Null => return Some("unknown".into()),
        Value::String(s) => s.trim().to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    };
    match s.as_str() {
        "" | "None" => Some("unknown".into()),
        _ if s.chars().count() > MAX_STATE => None,
        _ => Some(s),
    }
}

#[derive(Default)]
struct Inner {
    /// Each kind's items, as stored (including any this version can't use, so a save keeps them).
    items: HashMap<&'static str, Vec<Item>>,
    /// Each helper's entity, and back.
    entities: HashMap<EntityId, (&'static str, String)>,
    /// `input_select.set_options` changes the options until the next restart or edit, like HA.
    options: HashMap<EntityId, Vec<String>>,
    /// Running and paused timers, by timer id.
    timers: HashMap<String, Run>,
    /// The task that finishes each running timer.
    timer_tasks: HashMap<String, tokio::task::AbortHandle>,
    /// Each alarm's state, by alarm id (none: disarmed).
    alarms: HashMap<String, alarm::Run>,
    /// The task that moves each alarm on when its countdown ends.
    alarm_tasks: HashMap<String, tokio::task::AbortHandle>,
    /// Wrong codes given for each alarm, by alarm id (kept in memory only).
    alarm_codes: HashMap<String, alarm_code::Attempts>,
    /// Kinds whose stored file couldn't be read (a disk or permissions error): nothing is saved
    /// over it, since what's in it isn't known.
    unreadable: HashSet<&'static str>,
}

/// A timer that isn't idle. `running` is how long this run was started for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Run {
    Active { ends: DateTime<Utc>, running: TimeDelta },
    Paused { remaining: TimeDelta, running: TimeDelta },
}

impl Inner {
    fn item(&self, domain: &str, id: &str) -> Option<&Item> {
        self.items.get(domain)?.iter().find(|i| i.get("id").and_then(Value::as_str) == Some(id))
    }

    fn entity_of(&self, domain: &str, id: &str) -> Option<EntityId> {
        self.entities.iter().find(|(_, (d, i))| *d == domain && i == id).map(|(e, _)| e.clone())
    }
}

/// Load every helper and put its entity up. Call before plugins start, so helpers keep their
/// entity ids.
pub fn setup(runewatt: &Runewatt, router: &Arc<EntityServiceRouter>, config_dir: Option<&Path>) -> Arc<Helpers> {
    let h = Arc::new(Helpers {
        runewatt: runewatt.clone(),
        router: router.clone(),
        config_dir: config_dir.map(Path::to_path_buf),
        inner: Mutex::new(Inner::default()),
        edits: Mutex::new(()),
        renames: Mutex::new(()),
        schedules_changed: Arc::new(tokio::sync::Notify::new()),
        templates: Mutex::new(HashMap::new()),
        alarm_gate: tokio::sync::Mutex::new(()),
        lists: Mutex::new(lists::Lists::new()),
    });
    // Each alarm as it was, so it's shown that way from the start.
    h.inner.lock().alarms = alarm_run::load_runs(config_dir);
    let saved = config_dir.map(restore::saved).unwrap_or_default();
    let mut count = 0;
    for &domain in DOMAINS {
        let items = match h.load(domain) {
            Ok(items) => items,
            Err(e) => {
                tracing::error!(%domain, "the helpers can't be read, so they're not set up, and changes to them won't be saved until Runewatt can read them: {e}");
                h.inner.lock().unreadable.insert(domain);
                Vec::new()
            }
        };
        h.inner.lock().items.insert(domain, items.clone());
        for raw in items {
            match normalize(domain, raw.clone()) {
                Ok(item) => {
                    let id = item_id(&item).to_owned();
                    if let Some(eid) = h.set_up(domain, &item) {
                        let value = if domain == "timer" {
                            h.restore_timer(&eid, &item, saved.get(&eid))
                        } else {
                            start_value(domain, &item, saved.get(&eid).map(|s| s.state.as_str()))
                        };
                        h.publish(&eid, domain, &item, value, None);
                        count += 1;
                    } else {
                        tracing::warn!(%domain, %id, "couldn't create the helper's entity");
                    }
                }
                Err(e) => {
                    let id = raw.get("id").and_then(Value::as_str).unwrap_or("?");
                    tracing::warn!(%domain, %id, "skipping a helper this version can't use: {e}");
                }
            }
        }
    }
    if count > 0 {
        tracing::info!(helpers = count, "helpers loaded");
        runewatt.add_component("input_boolean");
    }
    h.resume_alarms();
    h
}

/// The stored helpers of one kind, as stored. A damaged file with no usable backup reads as
/// none (a copy of it is kept aside, so saving over it loses nothing); a disk or permissions
/// error is an error, as saving over a file that only couldn't be read would destroy it.
pub fn load_items(config_dir: &Path, domain: &str) -> Result<Vec<Item>, runewatt_core::storage::StorageError> {
    let Some(store) = Store::new(Some(config_dir), domain, 1, 1) else { return Ok(Vec::new()) };
    let v: Value = store.load_or_default()?;
    Ok(v["items"]
        .as_array()
        .map(|a| a.iter().take(MAX_ITEMS).filter_map(|i| i.as_object().cloned()).collect())
        .unwrap_or_default())
}

/// Store the helpers of one kind.
pub fn save_items(config_dir: &Path, domain: &str, items: &[Item]) -> Result<(), runewatt_core::storage::StorageError> {
    match Store::new(Some(config_dir), domain, 1, 1) {
        Some(store) => store.save(&json!({"items": items})),
        None => Ok(()),
    }
}

/// A helper's settings checked and filled in (for an import).
pub fn check(domain: &str, item: Item) -> Result<Item, String> {
    normalize(domain, item)
}

impl Helpers {
    fn load(&self, domain: &str) -> Result<Vec<Item>, runewatt_core::storage::StorageError> {
        self.config_dir.as_deref().map_or(Ok(Vec::new()), |d| load_items(d, domain))
    }

    fn save(&self, domain: &str, items: &[Item]) -> Result<(), WsError> {
        let Some(dir) = &self.config_dir else { return Ok(()) };
        if self.inner.lock().unreadable.contains(domain) {
            return Err(WsError::new(
                "unknown_error",
                format!(
                    "the stored {domain} helpers couldn't be read when Runewatt started, so nothing is saved over them; see the log, then restart"
                ),
            ));
        }
        save_items(dir, domain, items).map_err(|e| WsError::new("unknown_error", format!("saving: {e}")))
    }

    /// Register the helper's entity and route its services here.
    fn set_up(self: &Arc<Self>, domain: &'static str, item: &Item) -> Option<EntityId> {
        let id = item_id(item);
        let reg = EntityRegistration {
            domain: entity_domain(domain, item).into(),
            platform: domain.into(),
            unique_id: id.into(),
            suggested_object_id: Some(id.into()),
            original_name: str_of(item, "name").map(str::to_owned),
            original_icon: str_of(item, "icon").map(str::to_owned),
            original_device_class: str_of(item, "device_class").map(str::to_owned),
            unit_of_measurement: str_of(item, "unit_of_measurement").map(str::to_owned),
            ..Default::default()
        };
        let entry = self.runewatt.register_entity(reg).ok()?;
        let eid = entry.entity_id;
        self.inner.lock().entities.insert(eid.clone(), (domain, id.to_owned()));
        self.claim(&eid, domain, item);
        Some(eid)
    }

    /// Route the helper's entity's services here. A template sensor, or a group of sensors, has
    /// none; a light, switch or fan group passes them to its members.
    fn claim(self: &Arc<Self>, eid: &EntityId, domain: &'static str, item: &Item) {
        let in_domain = entity_domain(domain, item);
        if domain == "template" || (domain == "group" && matches!(in_domain, "sensor" | "binary_sensor")) {
            return;
        }
        let weak = Arc::downgrade(self);
        self.router.claim(
            eid.clone(),
            domain,
            Arc::new(move |call: ServiceCall| {
                let weak: Weak<Helpers> = weak.clone();
                Box::pin(async move {
                    let h = weak.upgrade().ok_or_else(|| ServiceError::Failed("shutting down".into()))?;
                    match domain {
                        "group" => h.group_call(call).await,
                        "alarm" => h.alarm_call(call).await,
                        "todo" => h.list_call(call).await,
                        _ => h.handle(call),
                    }
                })
            }),
        );
    }

    fn tz(&self) -> Tz {
        self.runewatt.config.read().time_zone.parse().unwrap_or(Tz::UTC)
    }

    fn attributes(&self, eid: &EntityId, domain: &str, item: &Item, inner: &Inner, value: &str) -> Map<String, Value> {
        let options = inner.options.get(eid);
        let entry = self.runewatt.registries.entities.get(eid);
        let mut a = Map::new();
        let copy = |a: &mut Map<String, Value>, keys: &[&str]| {
            for k in keys {
                if let Some(v) = item.get(*k).filter(|v| !v.is_null()) {
                    a.insert((*k).into(), v.clone());
                }
            }
        };
        match domain {
            "input_number" => {
                copy(&mut a, &["initial"]);
                a.insert("editable".into(), json!(true));
                copy(&mut a, &["min", "max", "step", "mode", "unit_of_measurement"]);
            }
            "input_select" => {
                let opts = options.cloned().unwrap_or_else(|| strings(item, "options"));
                a.insert("options".into(), json!(opts));
                a.insert("editable".into(), json!(true));
            }
            "input_text" => {
                a.insert("editable".into(), json!(true));
                copy(&mut a, &["min", "max"]);
                a.insert("pattern".into(), item.get("pattern").cloned().unwrap_or(Value::Null));
                copy(&mut a, &["mode"]);
            }
            "counter" => {
                a.insert("editable".into(), json!(true));
                copy(&mut a, &["initial", "step", "minimum", "maximum"]);
            }
            "input_datetime" => {
                let (has_date, has_time) = dt_mode(item);
                a.insert("has_date".into(), json!(has_date));
                a.insert("has_time".into(), json!(has_time));
                a.insert("editable".into(), json!(true));
                if let Some((d, t)) = parse_dt(item, value) {
                    if let Some(d) = d {
                        a.insert("year".into(), json!(d.year()));
                        a.insert("month".into(), json!(d.month()));
                        a.insert("day".into(), json!(d.day()));
                    }
                    if let Some(t) = t {
                        a.insert("hour".into(), json!(t.hour()));
                        a.insert("minute".into(), json!(t.minute()));
                        a.insert("second".into(), json!(t.second()));
                    }
                    match (d, t) {
                        (Some(d), t) => {
                            let local = d.and_time(t.unwrap_or(NaiveTime::MIN));
                            if let Some(at) = self.tz().from_local_datetime(&local).earliest() {
                                a.insert("timestamp".into(), json!(at.timestamp() as f64));
                            }
                        }
                        (None, Some(t)) => {
                            a.insert("timestamp".into(), json!(t.num_seconds_from_midnight()));
                        }
                        _ => {}
                    }
                }
            }
            "template" => {
                copy(&mut a, &["unit_of_measurement", "device_class", "state_class"]);
            }
            "alarm" => {
                let id = item_id(item);
                let run = inner.alarms.get(id).cloned().unwrap_or_default();
                let locked = Self::alarm_locked(inner, id);
                a.extend(alarm::attributes(&alarm::Settings::of(item), &run, locked));
            }
            "todo" => {}
            "group" => {
                a.insert("entity_id".into(), json!(members(item).collect::<Vec<_>>()));
                copy(&mut a, &["unit_of_measurement", "device_class", "state_class"]);
                if entity_domain(domain, item) == "light" {
                    // Shown as a light that turns on and off.
                    a.insert("supported_color_modes".into(), json!(["onoff"]));
                    a.insert("color_mode".into(), if value == "on" { json!("onoff") } else { Value::Null });
                }
            }
            "schedule" => {
                let (_, next, data) = schedule_now(item, Utc::now().with_timezone(&self.tz()));
                // While on, the block's data first, so it can't hide the schedule's own.
                if let Some(d) = data {
                    a.extend(d);
                }
                a.insert("next_event".into(), next.map_or(Value::Null, |n| json!(local_iso(&n))));
                a.insert("editable".into(), json!(true));
            }
            "timer" => {
                a.insert("editable".into(), json!(true));
                let configured = duration_of(item.get("duration")).unwrap_or_default();
                match inner.timers.get(item_id(item)) {
                    Some(Run::Active { ends, running }) => {
                        a.insert("duration".into(), json!(fmt_duration(*running)));
                        let left = (*ends - Utc::now()).max(TimeDelta::zero());
                        a.insert("remaining".into(), json!(fmt_duration(left)));
                        a.insert("finishes_at".into(), json!(runewatt_core::time::isoformat(ends)));
                    }
                    Some(Run::Paused { remaining, running }) => {
                        a.insert("duration".into(), json!(fmt_duration(*running)));
                        a.insert("remaining".into(), json!(fmt_duration(*remaining)));
                    }
                    None => {
                        a.insert("duration".into(), json!(fmt_duration(configured)));
                    }
                }
                copy(&mut a, &["restore"]);
            }
            _ => {
                a.insert("editable".into(), json!(true));
            }
        }
        let name = entry.as_ref().and_then(|e| e.name.clone()).or_else(|| str_of(item, "name").map(str::to_owned));
        let icon = entry.as_ref().and_then(|e| e.icon.clone()).or_else(|| str_of(item, "icon").map(str::to_owned));
        if let Some(n) = name {
            a.insert("friendly_name".into(), json!(n));
        }
        if let Some(i) = icon {
            a.insert("icon".into(), json!(i));
        }
        a
    }

    fn publish(&self, eid: &EntityId, domain: &str, item: &Item, value: String, ctx: Option<Context>) {
        let inner = self.inner.lock();
        self.publish_locked(&inner, eid, domain, item, value, ctx);
    }

    /// Set the state with the lock held, so a change made at the same moment can't come between
    /// reading the value and writing the next one.
    fn publish_locked(
        &self,
        inner: &Inner,
        eid: &EntityId,
        domain: &str,
        item: &Item,
        value: String,
        ctx: Option<Context>,
    ) {
        // A schedule's state is the time of day, whatever it was set to.
        let mut extra = Map::new();
        let value = if domain == "schedule" {
            let on = schedule_now(item, Utc::now().with_timezone(&self.tz())).0;
            if on { "on" } else { "off" }.to_owned()
        } else if domain == "template" {
            self.render_template(eid, item)
        } else if domain == "group" {
            self.group_state(item, &mut extra)
        } else if domain == "alarm" {
            // Always what the alarm's state machine says, whatever it was set to.
            inner.alarms.get(item_id(item)).map_or("disarmed", alarm::Run::state).to_owned()
        } else if domain == "todo" {
            // How many items are still to do.
            self.list_state(item, &mut extra)
        } else {
            value
        };
        let mut attrs = self.attributes(eid, domain, item, inner, &value);
        for (k, v) in extra {
            attrs.entry(k).or_insert(v);
        }
        let _ =
            self.runewatt.states.set(eid.clone(), value, attrs, SetStateOptions { context: ctx, ..Default::default() });
    }

    // -------------------------------------------------------------------------- services

    fn handle(self: &Arc<Self>, call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        let mut response = Map::new();
        for eid in call.targets() {
            // Held across the read and the write, so two increments can't both read the same value.
            let mut inner = self.inner.lock();
            let Some((domain, id)) = inner.entities.get(eid).cloned() else { continue };
            let Some(item) = inner.item(domain, &id).cloned().and_then(|i| normalize(domain, i).ok()) else {
                continue;
            };
            if domain == "schedule" {
                if call.service != "get_schedule" {
                    return Err(ServiceError::Validation(format!("schedule has no service {}", call.service)));
                }
                let week: Map<String, Value> = DAYS
                    .iter()
                    .map(|d| ((*d).to_owned(), item.get(*d).cloned().unwrap_or_else(|| json!([]))))
                    .collect();
                response.insert(eid.to_string(), Value::Object(week));
                continue;
            }
            if domain == "timer" {
                let (value, event) = self
                    .timer_service(&mut inner, &item, &call.service, &call.data)
                    .map_err(|e| ServiceError::Validation(format!("{eid}: {e}")))?;
                self.publish_locked(&inner, eid, domain, &item, value, Some(call.context.clone()));
                drop(inner);
                if let Some(ev) = event {
                    self.runewatt.bus.fire(ev, json!({"entity_id": eid}), call.context.clone());
                }
                continue;
            }
            let current = self.runewatt.states.get(eid).map(|s| s.state.clone()).unwrap_or_default();
            let options = inner.options.get(eid).cloned().unwrap_or_else(|| strings(&item, "options"));
            let next = next_value(domain, &item, &options, &current, &call.service, &call.data, self.tz())
                .map_err(|e| ServiceError::Validation(format!("{eid}: {e}")))?;
            let value = match next {
                Next::Value(v) => v,
                Next::Options(new, v) => {
                    inner.options.insert(eid.clone(), new);
                    v
                }
            };
            self.publish_locked(&inner, eid, domain, &item, value, Some(call.context.clone()));
        }
        Ok((call.service == "get_schedule").then_some(Value::Object(response)))
    }

    // ------------------------------------------------------------------------------ groups

    /// A group's state from its members', and attributes it adds (which member it came from, a
    /// sensor group's unit when it has none of its own).
    fn group_state(&self, item: &Item, extra: &mut Map<String, Value>) -> String {
        let states: Vec<Option<Arc<State>>> = members(item).map(|m| self.runewatt.states.get_str(m)).collect();
        if entity_domain("group", item) != "sensor" {
            let all = item.get("all").and_then(Value::as_bool).unwrap_or(false);
            let s: Vec<Option<&str>> = states.iter().map(|s| s.as_ref().map(|s| s.state.as_str())).collect();
            return on_off_group(&s, all).to_owned();
        }
        if states.iter().all(|s| s.as_ref().is_none_or(|s| s.state == "unavailable")) {
            return "unavailable".into();
        }
        let ignore = item.get("ignore_non_numeric").and_then(Value::as_bool).unwrap_or(false);
        let mut values = Vec::new();
        for s in states.iter().flatten() {
            match s.state.parse::<f64>().ok().filter(|v| v.is_finite()) {
                Some(v) => values.push((s.entity_id.to_string(), v, s.last_updated)),
                None if ignore => {}
                None => return "unknown".into(),
            }
        }
        if item.get("unit_of_measurement").is_none_or(Value::is_null)
            && let Some(u) = states.iter().flatten().find_map(|s| s.attributes.get("unit_of_measurement").cloned())
        {
            extra.insert("unit_of_measurement".into(), u);
        }
        let how = str_of(item, "aggregate").unwrap_or("mean");
        match sensor_group(how, &values) {
            Some((v, from)) => {
                if let Some(from) = from {
                    extra.insert(format!("{how}_entity_id"), json!(from));
                }
                group_number(v)
            }
            None => "unknown".into(),
        }
    }

    /// The groups that have `entity_id` as a member, by id.
    fn groups_of(&self, entity_id: &str) -> Vec<String> {
        let inner = self.inner.lock();
        inner
            .items
            .get("group")
            .into_iter()
            .flatten()
            .filter(|g| members(g).any(|m| m == entity_id))
            .map(|g| item_id(g).to_owned())
            .collect()
    }

    /// Show groups again from their members.
    fn regroup(&self, ids: &[String]) {
        let inner = self.inner.lock();
        for id in ids {
            let Some(eid) = inner.entity_of("group", id) else { continue };
            let Some(item) = inner.item("group", id).cloned().and_then(|i| normalize("group", i).ok()) else {
                continue;
            };
            self.publish_locked(&inner, &eid, "group", &item, String::new(), None);
        }
    }

    /// Whether a group that is `eid`, with these members, would hold itself: directly, or
    /// through groups it holds.
    fn holds_itself(&self, eid: &str, item: &Item) -> bool {
        let inner = self.inner.lock();
        let mut todo: Vec<String> = members(item).map(str::to_owned).collect();
        let mut seen = HashSet::new();
        while let Some(m) = todo.pop() {
            if m == eid {
                return true;
            }
            if !seen.insert(m.clone()) {
                continue;
            }
            let Ok(e) = m.parse::<EntityId>() else { continue };
            if let Some((d, id)) = inner.entities.get(&e)
                && *d == "group"
                && let Some(g) = inner.item("group", id)
            {
                todo.extend(members(g).map(str::to_owned));
            }
        }
        false
    }

    /// A light, switch or fan group's service, passed to its members. `toggle` turns them all
    /// off if the group is on, else all on, as in Home Assistant.
    async fn group_call(self: Arc<Self>, call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        for eid in call.targets() {
            let found = {
                let inner = self.inner.lock();
                match inner.entities.get(eid) {
                    Some(("group", id)) => {
                        inner.item("group", id).map(|g| members(g).map(str::to_owned).collect::<Vec<_>>())
                    }
                    _ => None,
                }
            };
            let Some(list) = found.filter(|l| !l.is_empty()) else { continue };
            let service = match call.service.as_str() {
                "toggle" => {
                    let on = self.runewatt.states.get(eid).is_some_and(|s| s.state == "on");
                    if on { "turn_off" } else { "turn_on" }
                }
                s => s,
            };
            let mut data = call.data.clone();
            for k in ["entity_id", "device_id", "area_id", "floor_id", "label_id"] {
                data.remove(k);
            }
            data.insert("entity_id".into(), json!(list));
            self.runewatt.services.call(&call.domain, service, data, None, call.context.clone(), false).await?;
        }
        Ok(None)
    }

    // ------------------------------------------------------------------- template sensors

    /// Work a template sensor out now, noting what it read.
    fn render_template(&self, eid: &EntityId, item: &Item) -> String {
        let src = str_of(item, "state").unwrap_or_default();
        let reader =
            Reader::new(Some(self.runewatt.states.clone()), HashMap::new(), allow_all(), Utc::now(), self.tz())
                .with_registries(self.runewatt.registries.clone(), true);
        let r = Renderer::new(reader, &Map::new());
        let out = if entity_domain("template", item) == "binary_sensor" {
            r.truthy(src).map(|on| if on { "on" } else { "off" }.to_owned())
        } else {
            r.eval(src)
                .and_then(|v| sensor_state(&v).ok_or_else(|| format!("the result is over {MAX_STATE} characters")))
        };
        let mut seen = r.seen();
        // Never itself.
        seen.entities.remove(eid.as_str());
        self.templates.lock().insert(item_id(item).to_owned(), Rendered { seen, at: std::time::Instant::now() });
        out.unwrap_or_else(|e| {
            tracing::debug!(entity_id = %eid, "the template sensor's template failed: {e}");
            "unavailable".into()
        })
    }

    /// Work template sensors out again, by id.
    fn rerender(&self, ids: &[String]) {
        let inner = self.inner.lock();
        for id in ids {
            let Some(eid) = inner.entity_of("template", id) else { continue };
            let Some(item) = inner.item("template", id).cloned().and_then(|i| normalize("template", i).ok()) else {
                continue;
            };
            self.publish_locked(&inner, &eid, "template", &item, String::new(), None);
        }
    }

    /// The template sensors that read `entity_id` (but aren't it), and ones that read the time
    /// or every state (`timed`, worked out each minute instead).
    fn templates_reading(&self, entity_id: &str, timed: bool) -> Vec<String> {
        let ids: Vec<String> = self
            .templates
            .lock()
            .iter()
            .filter(
                |(_, r)| if timed { r.seen.now || r.seen.all } else { !r.seen.all && r.seen.cares_about(entity_id) },
            )
            .map(|(id, _)| id.clone())
            .collect();
        let inner = self.inner.lock();
        ids.into_iter().filter(|id| inner.entity_of("template", id).is_none_or(|e| e.as_str() != entity_id)).collect()
    }

    /// Follow what template sensors read: each is worked out again when one of its entities
    /// changes, at most once a second (sooner ones wait for the next second), and each minute if
    /// it reads the time or iterates every state.
    pub fn follow_templates(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        use runewatt_core::event::event_types::STATE_CHANGED;
        let weak = Arc::downgrade(self);
        let mut sub = self.runewatt.bus.subscribe(Some(STATE_CHANGED));
        // Members that changed before this listened.
        let ids: Vec<String> =
            self.inner.lock().items.get("group").into_iter().flatten().map(|g| item_id(g).to_owned()).collect();
        self.regroup(&ids);
        tokio::spawn(async move {
            let mut pending: HashSet<String> = HashSet::new();
            // When the pending templates are due: a second after the first of them came in.
            let mut flush_at: Option<tokio::time::Instant> = None;
            let mut minute = Utc::now().timestamp() / 60;
            loop {
                // Sleep until there's something to do: pending templates, or the next minute for
                // the ones that read the time (`now()`), not a wakeup every second.
                let to_minute = ((minute + 1) * 60_000 - Utc::now().timestamp_millis()).clamp(0, 60_000);
                let next_minute = tokio::time::Instant::now() + std::time::Duration::from_millis(to_minute as u64);
                let wake = flush_at.map_or(next_minute, |f| f.min(next_minute));
                tokio::select! {
                    ev = sub.recv() => {
                        let Some(ev) = ev else { return };
                        let Some(h) = weak.upgrade() else { return };
                        runewatt_core::guard::guard("following alarm sensors", || h.alarm_sensor(&ev.data));
                        let Some(e) = ev.data["entity_id"].as_str() else { continue };
                        let groups = h.groups_of(e);
                        if !groups.is_empty() {
                            runewatt_core::guard::guard("showing groups", || h.regroup(&groups));
                        }
                        pending.extend(h.templates_reading(e, false));
                        let due: Vec<String> = {
                            let rendered = h.templates.lock();
                            let soon = std::time::Duration::from_secs(1);
                            pending.iter().filter(|id| rendered.get(*id).is_none_or(|r| r.at.elapsed() >= soon)).cloned().collect()
                        };
                        for id in &due {
                            pending.remove(id);
                        }
                        runewatt_core::guard::guard("working out template sensors", || h.rerender(&due));
                        if pending.is_empty() {
                            flush_at = None;
                        } else if flush_at.is_none() {
                            flush_at = Some(tokio::time::Instant::now() + std::time::Duration::from_secs(1));
                        }
                    }
                    () = tokio::time::sleep_until(wake) => {
                        flush_at = None;
                        let Some(h) = weak.upgrade() else { return };
                        let now = Utc::now().timestamp() / 60;
                        if now != minute {
                            minute = now;
                            pending.extend(h.templates_reading("", true));
                        }
                        let all: Vec<String> = pending.drain().collect();
                        if !all.is_empty() {
                            runewatt_core::guard::guard("working out template sensors", || h.rerender(&all));
                        }
                    }
                }
            }
        })
    }

    // ------------------------------------------------------------------------ schedules

    /// Flip each schedule at its blocks' starts and ends. Wakes at the soonest one, at least
    /// once a minute (so a clock or time zone change is caught), and when a schedule changes.
    pub fn follow_schedules(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                let Some(h) = weak.upgrade() else { return };
                let wait = runewatt_core::guard::guard("following schedules", || h.tick_schedules())
                    .unwrap_or(std::time::Duration::from_secs(60));
                let wake = h.schedules_changed.clone();
                drop(h);
                let changed = wake.notified();
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = changed => {}
                }
            }
        })
    }

    /// Show each schedule's state where it's changed; how long until the next change.
    fn tick_schedules(&self) -> std::time::Duration {
        let now = Utc::now().with_timezone(&self.tz());
        let mut soonest = std::time::Duration::from_secs(60);
        let inner = self.inner.lock();
        let ours: Vec<(EntityId, String)> = inner
            .entities
            .iter()
            .filter(|(_, (d, _))| *d == "schedule")
            .map(|(e, (_, id))| (e.clone(), id.clone()))
            .collect();
        for (eid, id) in ours {
            let Some(item) = inner.item("schedule", &id).cloned().and_then(|i| normalize("schedule", i).ok()) else {
                continue;
            };
            let (on, next, _) = schedule_now(&item, now);
            if let Some(n) = next
                && let Ok(d) = (n - now).to_std()
            {
                soonest = soonest.min(d);
            }
            let shown = self.runewatt.states.get(&eid);
            let want = if on { "on" } else { "off" };
            let next_shown =
                shown.as_ref().and_then(|s| s.attributes.get("next_event").cloned()).unwrap_or(Value::Null);
            let next_want = next.map_or(Value::Null, |n| json!(local_iso(&n)));
            if shown.as_ref().map(|s| s.state.as_str()) != Some(want) || next_shown != next_want {
                self.publish_locked(&inner, &eid, "schedule", &item, want.to_owned(), None);
            }
        }
        // Never a busy loop, even at a boundary.
        soonest.max(std::time::Duration::from_millis(20))
    }

    // --------------------------------------------------------------------------- timers

    /// A timer's service: the state it's left in, and the event to fire once that's shown.
    fn timer_service(
        self: &Arc<Self>,
        inner: &mut Inner,
        item: &Item,
        service: &str,
        data: &Map<String, Value>,
    ) -> Result<(String, Option<&'static str>), String> {
        let id = item_id(item).to_owned();
        let now = Utc::now();
        let zero = TimeDelta::zero();
        let run = inner.timers.get(&id).copied();
        let given = match data.get("duration") {
            None | Some(Value::Null) => None,
            v => Some(duration_of(v).ok_or("duration must be like 0:05:00, or a number of seconds")?),
        };
        let state = |r: Option<Run>| match r {
            Some(Run::Active { .. }) => "active",
            Some(Run::Paused { .. }) => "paused",
            None => "idle",
        };
        match service {
            "start" => {
                let (remaining, running) = match (given, run) {
                    (Some(d), _) => (d, d),
                    (None, Some(Run::Paused { remaining, running })) => (remaining, running),
                    (None, Some(Run::Active { running, .. })) => (running, running),
                    (None, None) => {
                        let d = duration_of(item.get("duration")).unwrap_or_default();
                        (d, d)
                    }
                };
                if remaining <= zero {
                    return Err("the timer has no duration; give one".into());
                }
                if running > TimeDelta::days(366) {
                    return Err("a timer can run for at most a year".into());
                }
                self.run_timer(inner, &id, Run::Active { ends: now + remaining, running });
                Ok(("active".into(), Some(if run.is_some() { "timer.restarted" } else { "timer.started" })))
            }
            "pause" => match run {
                Some(Run::Active { ends, running }) => {
                    self.run_timer(inner, &id, Run::Paused { remaining: (ends - now).max(zero), running });
                    Ok(("paused".into(), Some("timer.paused")))
                }
                r => Ok((state(r).into(), None)),
            },
            "cancel" | "finish" => {
                if run.is_none() {
                    return Ok(("idle".into(), None));
                }
                stop_timer(inner, &id);
                inner.timers.remove(&id);
                Ok(("idle".into(), Some(if service == "cancel" { "timer.cancelled" } else { "timer.finished" })))
            }
            "change" => {
                let d = given.ok_or("duration is required")?;
                let (left, running) = match run {
                    Some(Run::Active { ends, running }) => (ends - now, running),
                    Some(Run::Paused { remaining, running }) => (remaining, running),
                    None => return Err("the timer isn't running".into()),
                };
                let new = left + d;
                if new <= zero {
                    return Err("that would leave no time on the timer".into());
                }
                if d > zero && new > running {
                    return Err(format!(
                        "the timer can't have more than its duration ({}) left",
                        fmt_duration(running)
                    ));
                }
                let next = match run {
                    Some(Run::Active { .. }) => Run::Active { ends: now + new, running },
                    _ => Run::Paused { remaining: new, running },
                };
                self.run_timer(inner, &id, next);
                Ok((state(Some(next)).into(), Some("timer.changed")))
            }
            _ => Err(format!("timer has no service {service}")),
        }
    }

    /// Set a timer's run, finishing it in the background if it's running.
    fn run_timer(self: &Arc<Self>, inner: &mut Inner, id: &str, run: Run) {
        stop_timer(inner, id);
        if let Run::Active { ends, .. } = run {
            let weak = Arc::downgrade(self);
            let key = id.to_owned();
            let wait = (ends - Utc::now()).to_std().unwrap_or_default();
            let task = tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                if let Some(h) = weak.upgrade() {
                    runewatt_core::guard::guard("finishing a timer", || h.timer_ended(&key, ends));
                }
            });
            inner.timer_tasks.insert(id.to_owned(), task.abort_handle());
        }
        inner.timers.insert(id.to_owned(), run);
    }

    /// A timer's time is up (unless it was changed since).
    fn timer_ended(&self, id: &str, ends: DateTime<Utc>) {
        let mut inner = self.inner.lock();
        if !matches!(inner.timers.get(id), Some(Run::Active { ends: e, .. }) if *e == ends) {
            return;
        }
        inner.timers.remove(id);
        inner.timer_tasks.remove(id);
        let Some(eid) = inner.entity_of("timer", id) else { return };
        let Some(item) = inner.item("timer", id).cloned().and_then(|i| normalize("timer", i).ok()) else { return };
        self.publish_locked(&inner, &eid, "timer", &item, "idle".into(), None);
        drop(inner);
        self.runewatt.bus.fire("timer.finished", json!({"entity_id": eid}), Context::new());
    }

    /// A timer's state at start: idle, unless it restores and was running or paused.
    fn restore_timer(self: &Arc<Self>, eid: &EntityId, item: &Item, last: Option<&State>) -> String {
        let restore = item.get("restore").and_then(Value::as_bool).unwrap_or(false);
        let Some(last) = last.filter(|_| restore) else { return "idle".into() };
        let id = item_id(item).to_owned();
        let running = duration_of(last.attributes.get("duration"))
            .or_else(|| duration_of(item.get("duration")))
            .unwrap_or_default();
        match last.state.as_str() {
            "active" => {
                let ends = last
                    .attributes
                    .get("finishes_at")
                    .and_then(Value::as_str)
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|d| d.with_timezone(&Utc));
                match ends {
                    Some(ends) if ends > Utc::now() => {
                        self.run_timer(&mut self.inner.lock(), &id, Run::Active { ends, running });
                        "active".into()
                    }
                    Some(_) => {
                        // Its time ran out while Runewatt was down.
                        self.runewatt.bus.fire("timer.finished", json!({"entity_id": eid}), Context::new());
                        "idle".into()
                    }
                    None => "idle".into(),
                }
            }
            "paused" => match duration_of(last.attributes.get("remaining")).filter(|r| *r > TimeDelta::zero()) {
                Some(remaining) => {
                    self.inner.lock().timers.insert(id, Run::Paused { remaining, running });
                    "paused".into()
                }
                None => "idle".into(),
            },
            _ => "idle".into(),
        }
    }

    // ------------------------------------------------------------------------- managing

    fn list(&self, domain: &str) -> Value {
        let items = self.inner.lock().items.get(domain).cloned().unwrap_or_default();
        json!(items.into_iter().map(shown).collect::<Vec<_>>())
    }

    /// Each helper of this kind, as stored.
    pub(crate) fn items(&self, domain: &str) -> Vec<Item> {
        self.inner.lock().items.get(domain).cloned().unwrap_or_default()
    }

    /// Add helpers brought over from Home Assistant (already checked), keeping their ids, and
    /// put their entities up. One whose id is taken by now is left out. Returns the ids added.
    pub(crate) fn add_imported(self: &Arc<Self>, domain: &'static str, new: Vec<Item>) -> Result<Vec<String>, WsError> {
        let _edit = self.edits.lock();
        let mut items = self.items(domain);
        let mut added = Vec::new();
        for item in new {
            let Some(id) = item.get("id").and_then(Value::as_str).map(str::to_owned) else { continue };
            if items.len() >= MAX_ITEMS || items.iter().any(|i| i.get("id").and_then(Value::as_str) == Some(&id)) {
                continue;
            }
            items.push(item.clone());
            added.push((id, item));
        }
        if added.is_empty() {
            return Ok(Vec::new());
        }
        self.save(domain, &items)?;
        self.inner.lock().items.insert(domain, items);
        for (_, item) in &added {
            if let Some(eid) = self.set_up(domain, item) {
                self.publish(&eid, domain, item, start_value(domain, item, None), None);
            }
        }
        self.schedules_changed.notify_one();
        Ok(added.into_iter().map(|(id, _)| id).collect())
    }

    fn create(self: &Arc<Self>, domain: &'static str, mut fields: Item, ctx: Context) -> Result<Value, WsError> {
        fields.remove("id");
        let mut item = normalize(domain, fields).map_err(WsError::invalid)?;
        let _edit = self.edits.lock();
        let mut items = self.inner.lock().items.get(domain).cloned().unwrap_or_default();
        if items.len() >= MAX_ITEMS {
            return Err(WsError::invalid(format!("there are already {MAX_ITEMS} of these")));
        }
        let base = runewatt_core::entity_id::slugify(str_of(&item, "name").unwrap_or_default());
        let in_domain = entity_domain(domain, &item);
        let taken = |id: &str| {
            items.iter().any(|i| i.get("id").and_then(Value::as_str) == Some(id))
                || self.runewatt.states.get_str(&format!("{in_domain}.{id}")).is_some()
        };
        let id =
            (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}_{n}") }).find(|id| !taken(id)).unwrap();
        item.insert("id".into(), json!(id));
        if domain == "group" && self.holds_itself(&format!("{in_domain}.{id}"), &item) {
            return Err(WsError::invalid("a group can't hold itself, or a group that holds it"));
        }
        items.push(item.clone());
        self.save(domain, &items)?;
        self.inner.lock().items.insert(domain, items);
        if domain == "todo" {
            self.list_new(&id);
        }
        let eid =
            self.set_up(domain, &item).ok_or_else(|| WsError::new("unknown_error", "couldn't create the entity"))?;
        self.publish(&eid, domain, &item, start_value(domain, &item, None), Some(ctx));
        self.schedules_changed.notify_one();
        Ok(Value::Object(shown(item)))
    }

    fn update(&self, domain: &'static str, id: &str, fields: Item, ctx: Context) -> Result<Value, WsError> {
        let _edit = self.edits.lock();
        if domain == "alarm"
            && let Some(state) = self.alarm_busy(id)
        {
            return Err(WsError::invalid(format!("the alarm is {state}: disarm it before changing it")));
        }
        let mut items = self.inner.lock().items.get(domain).cloned().unwrap_or_default();
        let at = items
            .iter()
            .position(|i| i.get("id").and_then(Value::as_str) == Some(id))
            .ok_or_else(|| WsError::not_found(format!("there's no {domain} {id:?}")))?;
        let mut merged = items[at].clone();
        for (k, v) in fields {
            if k != "id" {
                merged.insert(k, v);
            }
        }
        let item = normalize(domain, merged).map_err(WsError::invalid)?;
        if entity_domain(domain, &item) != entity_domain(domain, &items[at]) {
            return Err(WsError::invalid(format!("what a {domain} gives can't change: make a new one")));
        }
        let own = self.inner.lock().entity_of(domain, id).map(|e| e.to_string());
        let own = own.unwrap_or_else(|| format!("{}.{id}", entity_domain(domain, &item)));
        if domain == "group" && self.holds_itself(&own, &item) {
            return Err(WsError::invalid("a group can't hold itself, or a group that holds it"));
        }
        items[at] = item.clone();
        self.save(domain, &items)?;
        let eid = {
            let mut inner = self.inner.lock();
            inner.items.insert(domain, items);
            let eid = inner.entity_of(domain, id);
            if let Some(e) = &eid {
                inner.options.remove(e);
            }
            eid
        };
        if let Some(eid) = eid {
            let _ = self.runewatt.register_entity(EntityRegistration {
                domain: entity_domain(domain, &item).into(),
                platform: domain.into(),
                unique_id: id.into(),
                original_name: str_of(&item, "name").map(str::to_owned),
                original_icon: str_of(&item, "icon").map(str::to_owned),
                original_device_class: str_of(&item, "device_class").map(str::to_owned),
                unit_of_measurement: str_of(&item, "unit_of_measurement").map(str::to_owned),
                ..Default::default()
            });
            let current = self.runewatt.states.get(&eid).map(|s| s.state.clone());
            let value = current
                .and_then(|v| refit::refit(domain, &item, &v, self.tz(), runewatt_core::time::now()))
                .unwrap_or_else(|| start_value(domain, &item, None));
            self.publish(&eid, domain, &item, value, Some(ctx));
        }
        self.schedules_changed.notify_one();
        Ok(Value::Object(shown(item)))
    }

    fn delete(&self, domain: &'static str, id: &str, ctx: Context) -> Result<(), WsError> {
        let _edit = self.edits.lock();
        if domain == "alarm"
            && let Some(state) = self.alarm_busy(id)
        {
            return Err(WsError::invalid(format!("the alarm is {state}: disarm it before deleting it")));
        }
        let mut items = self.inner.lock().items.get(domain).cloned().unwrap_or_default();
        let before = items.len();
        items.retain(|i| i.get("id").and_then(Value::as_str) != Some(id));
        if items.len() == before {
            return Err(WsError::not_found(format!("there's no {domain} {id:?}")));
        }
        self.save(domain, &items)?;
        let eid = {
            let mut inner = self.inner.lock();
            inner.items.insert(domain, items);
            let eid = inner.entity_of(domain, id);
            if let Some(e) = &eid {
                inner.entities.remove(e);
                inner.options.remove(e);
            }
            if domain == "timer" {
                stop_timer(&mut inner, id);
                inner.timers.remove(id);
            }
            if domain == "alarm" {
                self.alarm_gone(&mut inner, id);
            }
            eid
        };
        if domain == "template" {
            self.templates.lock().remove(id);
        }
        if domain == "todo" {
            self.list_gone(id);
        }
        if let Some(eid) = eid {
            self.router.release(&eid);
            let _ = self.runewatt.registries.entities.remove(&eid);
            self.runewatt.states.remove(&eid, Some(ctx));
        }
        Ok(())
    }

    /// Follow the entity registry: a renamed helper entity moves, and a new name or icon shows.
    pub fn watch(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let weak = Arc::downgrade(self);
        let mut sub = self.runewatt.bus.subscribe(Some(ENTITY_REGISTRY_UPDATED));
        tokio::spawn(async move {
            while let Some(ev) = sub.recv().await {
                let Some(h) = weak.upgrade() else { return };
                if ev.data["action"] != "update" {
                    continue;
                }
                let Some(eid) = ev.data["entity_id"].as_str().and_then(|s| s.parse::<EntityId>().ok()) else {
                    continue;
                };
                let old = ev.data["old_entity_id"].as_str().and_then(|s| s.parse::<EntityId>().ok());
                runewatt_core::guard::guard("following a helper's entity", || h.follow_rename(old, eid));
            }
        })
    }

    /// Move a helper to its entity's new id (`old`), or show its new name or icon.
    pub(crate) fn follow_rename(self: &Arc<Self>, old: Option<EntityId>, eid: EntityId) {
        let _moving = self.renames.lock();
        let from = old.clone().unwrap_or_else(|| eid.clone());
        let found = {
            let mut inner = self.inner.lock();
            let Some(key) = inner.entities.remove(&from) else { return };
            inner.entities.insert(eid.clone(), key.clone());
            if let Some(o) = inner.options.remove(&from) {
                inner.options.insert(eid.clone(), o);
            }
            inner.item(key.0, &key.1).cloned().map(|i| (key.0, i))
        };
        let Some((domain, item)) = found else { return };
        let Ok(item) = normalize(domain, item) else { return };
        let value = self.runewatt.states.get(&from).map(|s| s.state.clone());
        if old.is_some() && domain == "template" {
            self.runewatt.states.remove(&from, None);
        } else if old.is_some() {
            self.router.release(&from);
            self.runewatt.states.remove(&from, None);
            self.claim(&eid, domain, &item);
        }
        let value = value
            .and_then(|v| refit::refit(domain, &item, &v, self.tz(), runewatt_core::time::now()))
            .unwrap_or_else(|| start_value(domain, &item, None));
        self.publish(&eid, domain, &item, value, None);
    }
}

// ------------------------------------------------------------------------------ values

enum Next {
    Value(String),
    /// New options (`input_select.set_options`) and the value under them.
    Options(Vec<String>, String),
}

fn next_value(
    domain: &str,
    item: &Item,
    options: &[String],
    current: &str,
    service: &str,
    data: &Map<String, Value>,
    tz: Tz,
) -> Result<Next, String> {
    let v = |s: String| Ok(Next::Value(s));
    match (domain, service) {
        ("input_boolean", "turn_on") => v("on".into()),
        ("input_boolean", "turn_off") => v("off".into()),
        ("input_boolean", "toggle") => v(if current == "on" { "off" } else { "on" }.into()),
        ("input_button", "press") => v(runewatt_core::time::isoformat(&Utc::now())),
        ("input_number", "set_value" | "increment" | "decrement") => {
            let (min, max, step) =
                (num(item, "min").unwrap_or(0.0), num(item, "max").unwrap_or(100.0), num(item, "step").unwrap_or(1.0));
            let new = match service {
                "set_value" => num_value(data.get("value")).ok_or("value must be a number")?,
                s => {
                    let now = current.parse::<f64>().unwrap_or(min);
                    if s == "increment" { now + step } else { now - step }
                }
            };
            if !(min..=max).contains(&new) {
                return Err(format!("{} is outside {} to {}", number(new), number(min), number(max)));
            }
            v(number(new))
        }
        ("input_select", "select_option") => {
            let o = data.get("option").and_then(Value::as_str).ok_or("option is required")?;
            if !options.iter().any(|x| x == o) {
                return Err(format!("{o:?} isn't one of the options ({})", options.join(", ")));
            }
            v(o.into())
        }
        ("input_select", "select_next" | "select_previous") => {
            let cycle = data.get("cycle").and_then(Value::as_bool).unwrap_or(true);
            let n = options.len();
            let at = options.iter().position(|x| x == current);
            let i = match (at, service == "select_next") {
                (None, _) => 0,
                (Some(i), true) if i + 1 < n => i + 1,
                (Some(i), true) => {
                    if cycle {
                        0
                    } else {
                        i
                    }
                }
                (Some(0), false) => {
                    if cycle {
                        n - 1
                    } else {
                        0
                    }
                }
                (Some(i), false) => i - 1,
            };
            v(options[i].clone())
        }
        ("input_select", "select_first") => v(options[0].clone()),
        ("input_select", "select_last") => v(options[options.len() - 1].clone()),
        ("input_select", "set_options") => {
            let new = match data.get("options") {
                Some(Value::String(s)) => vec![s.clone()],
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|x| x.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("options must be text")?,
                _ => return Err("options is required".into()),
            };
            check_options(&new)?;
            let value = if new.iter().any(|x| x == current) { current.to_owned() } else { new[0].clone() };
            Ok(Next::Options(new, value))
        }
        ("input_text", "set_value") => {
            let s = match data.get("value") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => return Err("value must be text".into()),
            };
            check_text(item, &s)?;
            v(s)
        }
        ("counter", "increment" | "decrement" | "reset" | "set_value") => {
            let step = int(item, "step").unwrap_or(1);
            let (lo, hi) = (int(item, "minimum"), int(item, "maximum"));
            let now = current.parse::<i64>().unwrap_or_else(|_| int(item, "initial").unwrap_or(0));
            let clamp = |x: i64| x.max(lo.unwrap_or(i64::MIN)).min(hi.unwrap_or(i64::MAX));
            let new = match service {
                "increment" => clamp(now.saturating_add(step)),
                "decrement" => clamp(now.saturating_sub(step)),
                "reset" => int(item, "initial").unwrap_or(0),
                _ => {
                    let x = data.get("value").and_then(Value::as_i64).ok_or("value must be a whole number")?;
                    if lo.is_some_and(|l| x < l) || hi.is_some_and(|h| x > h) {
                        return Err(format!("{x} is outside the counter's minimum and maximum"));
                    }
                    x
                }
            };
            v(new.to_string())
        }
        ("input_datetime", "set_datetime") => v(set_datetime(item, current, data, tz)?),
        _ => Err(format!("{domain} has no service {service}")),
    }
}

/// `input_datetime.set_datetime`: a `datetime` or `timestamp` on its own, or a `date` and/or
/// `time`. A part given that the helper doesn't have is refused; a part it has but wasn't given
/// is kept.
fn set_datetime(item: &Item, current: &str, data: &Map<String, Value>, tz: Tz) -> Result<String, String> {
    let (has_date, has_time) = dt_mode(item);
    let (mut date, mut time) = parse_dt(item, current).unwrap_or((None, None));
    let text = |k: &str| -> Result<Option<&str>, String> {
        match data.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.trim())),
            _ => Err(format!("{k} must be text")),
        }
    };
    let (d, t, dt) = (text("date")?, text("time")?, text("datetime")?);
    let ts = match data.get("timestamp") {
        None | Some(Value::Null) => None,
        v => Some(num_value(v).ok_or("timestamp must be a number")?),
    };
    match (d.is_some() || t.is_some(), dt.is_some(), ts.is_some()) {
        (false, false, false) => return Err("give a date, a time, a datetime or a timestamp".into()),
        (true, true, _) | (true, _, true) | (_, true, true) => {
            return Err("give a datetime or a timestamp on its own, or a date and a time".into());
        }
        _ => {}
    }
    let whole = match (dt, ts) {
        (Some(s), _) => Some(parse_datetime(s, tz).ok_or_else(|| format!("{s:?} isn't a date and time"))?),
        (_, Some(x)) => Some(
            DateTime::from_timestamp(x.floor() as i64, 0)
                .ok_or("timestamp is out of range")?
                .with_timezone(&tz)
                .naive_local(),
        ),
        _ => None,
    };
    if let Some(w) = whole {
        date = Some(w.date());
        time = Some(w.time());
    }
    if let Some(s) = d {
        if !has_date {
            return Err("this one has no date, only a time".into());
        }
        date =
            Some(NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| format!("{s:?} isn't a date like 2026-12-24"))?);
    }
    if let Some(s) = t {
        if !has_time {
            return Err("this one has no time, only a date".into());
        }
        time = Some(parse_time(s).ok_or_else(|| format!("{s:?} isn't a time like 07:30:00"))?);
    }
    let date = has_date.then(|| date.unwrap_or(NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or_default()));
    let time = has_time.then(|| time.unwrap_or(NaiveTime::MIN));
    Ok(dt_state(date, time))
}

/// A date and time as given to `set_datetime`: ISO 8601 with an offset (shown in the home's time
/// zone), or without one (taken as the home's local time).
fn parse_datetime(s: &str, tz: Tz) -> Option<NaiveDateTime> {
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return d.with_timezone(&tz).naive_local().with_nanosecond(0);
    }
    ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
        .and_then(|d| d.with_nanosecond(0))
}

fn parse_time(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s, "%H:%M:%S")
        .or_else(|_| NaiveTime::parse_from_str(s, "%H:%M"))
        .ok()
        .and_then(|t| t.with_nanosecond(0))
}

/// A date and/or time written loosely (`07:30`, `2026-12-24T07:30`) as the helper's state.
fn dt_canonical(item: &Item, s: &str) -> Option<String> {
    let s = s.trim();
    match dt_mode(item) {
        (true, true) => parse_datetime(s, Tz::UTC).map(|x| dt_state(Some(x.date()), Some(x.time()))),
        (true, false) => NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().map(|d| dt_state(Some(d), None)),
        (false, true) => parse_time(s).map(|t| dt_state(None, Some(t))),
        (false, false) => None,
    }
}

fn dt_mode(item: &Item) -> (bool, bool) {
    let flag = |k: &str| item.get(k).and_then(Value::as_bool).unwrap_or(false);
    (flag("has_date"), flag("has_time"))
}

/// An `input_datetime`'s state as its date and time (each present only if the helper has it).
fn parse_dt(item: &Item, v: &str) -> Option<(Option<NaiveDate>, Option<NaiveTime>)> {
    let v = v.trim();
    match dt_mode(item) {
        (true, true) => {
            NaiveDateTime::parse_from_str(v, "%Y-%m-%d %H:%M:%S").ok().map(|x| (Some(x.date()), Some(x.time())))
        }
        (true, false) => NaiveDate::parse_from_str(v, "%Y-%m-%d").ok().map(|x| (Some(x), None)),
        (false, true) => NaiveTime::parse_from_str(v, "%H:%M:%S").ok().map(|x| (None, Some(x))),
        (false, false) => None,
    }
}

/// An `input_datetime`'s state as HA writes it: `2026-12-24 07:30:00`, `2026-12-24` or `07:30:00`.
fn dt_state(date: Option<NaiveDate>, time: Option<NaiveTime>) -> String {
    match (date, time) {
        (Some(d), Some(t)) => format!("{} {}", d.format("%Y-%m-%d"), t.format("%H:%M:%S")),
        (Some(d), None) => d.format("%Y-%m-%d").to_string(),
        (None, Some(t)) => t.format("%H:%M:%S").to_string(),
        (None, None) => "unknown".into(),
    }
}

/// A duration given as `H:MM:SS` or `H:MM` (optionally `-`, and `N days, ` as HA writes long
/// ones), a number of seconds, or `{days, hours, minutes, seconds}`.
fn duration_of(v: Option<&Value>) -> Option<TimeDelta> {
    let secs = match v? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => parse_hms(s)?,
        Value::Object(o) => {
            let g = |k: &str| o.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            g("days") * 86_400.0
                + g("hours") * 3_600.0
                + g("minutes") * 60.0
                + g("seconds")
                + g("milliseconds") / 1000.0
        }
        _ => return None,
    };
    // Up to about 300 years either way: enough for any timer, and far inside TimeDelta's range.
    if !secs.is_finite() || secs.abs() > 1e10 {
        return None;
    }
    Some(TimeDelta::milliseconds((secs * 1000.0).round() as i64))
}

fn parse_hms(s: &str) -> Option<f64> {
    let s = s.trim();
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r.trim_start()),
        None => (false, s),
    };
    let (days, rest) = match s.split_once(',') {
        Some((d, r)) => (d.split_whitespace().next()?.parse::<f64>().ok()?, r.trim()),
        None => (0.0, s),
    };
    let n = |x: &str| x.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0);
    let secs = match rest.split(':').collect::<Vec<_>>().as_slice() {
        [sec] => n(sec)?,
        [h, m] => n(h)? * 3_600.0 + n(m)? * 60.0,
        [h, m, sec] => n(h)? * 3_600.0 + n(m)? * 60.0 + n(sec)?,
        _ => return None,
    };
    let total = days.abs() * 86_400.0 + secs;
    Some(if neg { -total } else { total })
}

/// A duration as HA shows it: `0:05:00`, `1 day, 2:00:00`.
fn fmt_duration(d: TimeDelta) -> String {
    let total = d.num_seconds().unsigned_abs();
    let (days, rem) = (total / 86_400, total % 86_400);
    let hms = format!("{}:{:02}:{:02}", rem / 3_600, rem % 3_600 / 60, rem % 60);
    let s = match days {
        0 => hms,
        1 => format!("1 day, {hms}"),
        n => format!("{n} days, {hms}"),
    };
    if d < TimeDelta::zero() { format!("-{s}") } else { s }
}

fn stop_timer(inner: &mut Inner, id: &str) {
    if let Some(t) = inner.timer_tasks.remove(id) {
        t.abort();
    }
}

/// The value at start: the configured `initial` wins, else the last value, else the default.
/// A counter restores its last value unless `restore` is false.
fn start_value(domain: &str, item: &Item, last: Option<&str>) -> String {
    let last = last.filter(|v| valid_value(domain, item, v));
    match domain {
        "counter" => {
            let restore = item.get("restore").and_then(Value::as_bool).unwrap_or(true);
            match last {
                Some(v) if restore => v.to_owned(),
                _ => int(item, "initial").unwrap_or(0).to_string(),
            }
        }
        "input_button" => last.unwrap_or("unknown").to_owned(),
        "timer" => "idle".into(),
        "alarm" => "disarmed".into(),
        // Worked out from the list's items when shown.
        "todo" => "0".into(),
        // Worked out from the time (or its template) when shown.
        "schedule" => "off".into(),
        "template" | "group" => "unknown".into(),
        _ => {
            let initial = match (domain, item.get("initial")) {
                ("input_boolean", Some(Value::Bool(b))) => Some(if *b { "on" } else { "off" }.to_owned()),
                ("input_number", Some(v)) => num_value(Some(v)).map(number),
                ("input_select" | "input_text" | "input_datetime", Some(Value::String(s))) => Some(s.clone()),
                _ => None,
            };
            initial.filter(|v| valid_value(domain, item, v)).or(last.map(str::to_owned)).unwrap_or_else(|| match domain
            {
                "input_boolean" => "off".into(),
                "input_number" => number(num(item, "min").unwrap_or(0.0)),
                "input_select" => strings(item, "options").into_iter().next().unwrap_or_default(),
                "input_datetime" => {
                    let (d, t) = dt_mode(item);
                    dt_state(
                        d.then(|| NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or_default()),
                        t.then_some(NaiveTime::MIN),
                    )
                }
                _ => "unknown".into(),
            })
        }
    }
}

fn valid_value(domain: &str, item: &Item, v: &str) -> bool {
    match domain {
        "input_boolean" => v == "on" || v == "off",
        "input_number" => v.parse::<f64>().is_ok_and(|x| {
            x.is_finite() && (num(item, "min").unwrap_or(0.0)..=num(item, "max").unwrap_or(100.0)).contains(&x)
        }),
        "input_select" => strings(item, "options").iter().any(|o| o == v),
        "input_text" => v == "unknown" || check_text(item, v).is_ok(),
        "counter" => v
            .parse::<i64>()
            .is_ok_and(|x| int(item, "minimum").is_none_or(|l| x >= l) && int(item, "maximum").is_none_or(|h| x <= h)),
        "input_button" => DateTime::parse_from_rfc3339(v).is_ok(),
        "input_datetime" => parse_dt(item, v).is_some(),
        "timer" => matches!(v, "idle" | "active" | "paused"),
        "alarm" => v == "disarmed" || v == "arming" || v == "pending" || v == "triggered" || v.starts_with("armed_"),
        "schedule" => v == "on" || v == "off",
        "template" | "group" | "todo" => true,
        _ => false,
    }
}

fn check_text(item: &Item, s: &str) -> Result<(), String> {
    let (min, max) = (int(item, "min").unwrap_or(0), int(item, "max").unwrap_or(100));
    let n = s.chars().count() as i64;
    if n < min || n > max {
        return Err(format!("the text must be {min} to {max} characters long"));
    }
    if let Some(p) = str_of(item, "pattern")
        && !pattern(p).is_ok_and(|re| re.is_match(s))
    {
        return Err(format!("the text doesn't match the pattern {p}"));
    }
    Ok(())
}

fn pattern(p: &str) -> Result<regex::Regex, String> {
    regex::RegexBuilder::new(&format!("^(?:{p})"))
        .size_limit(1 << 20)
        .build()
        .map_err(|e| format!("pattern isn't a valid regular expression: {e}"))
}

fn check_options(o: &[String]) -> Result<(), String> {
    if o.is_empty() {
        return Err("there must be at least one option".into());
    }
    if o.len() > MAX_OPTIONS {
        return Err(format!("there can be at most {MAX_OPTIONS} options"));
    }
    if o.iter().any(|x| x.trim().is_empty() || x.len() > MAX_NAME) {
        return Err(format!("each option must be 1 to {MAX_NAME} characters"));
    }
    let mut seen = HashSet::new();
    if let Some(d) = o.iter().find(|x| !seen.insert(x.as_str())) {
        return Err(format!("{d:?} is listed twice"));
    }
    Ok(())
}

/// A helper's settings checked and filled in with HA's defaults. Fields this version doesn't
/// know are kept.
fn normalize(domain: &str, mut m: Item) -> Result<Item, String> {
    let name = m.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if name.is_empty() || name.len() > MAX_NAME {
        return Err(format!("name must be 1 to {MAX_NAME} characters"));
    }
    match m.get("icon") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s.len() <= MAX_NAME => {}
        _ => return Err("icon must be text".into()),
    }
    let set = |m: &mut Item, k: &str, v: Value| {
        if m.get(k).is_none_or(Value::is_null) {
            m.insert(k.into(), v);
        }
    };
    match domain {
        "input_boolean" => {
            if !matches!(m.get("initial"), None | Some(Value::Null | Value::Bool(_))) {
                return Err("initial must be true or false".into());
            }
        }
        "input_button" => {}
        "input_number" => {
            let (min, max) = (num(&m, "min").ok_or("min is required")?, num(&m, "max").ok_or("max is required")?);
            set(&mut m, "step", json!(1));
            set(&mut m, "mode", json!("slider"));
            let step = num(&m, "step").ok_or("step must be a number")?;
            if !(min.is_finite() && max.is_finite() && min < max) {
                return Err("min must be less than max".into());
            }
            if !(step > 0.0 && step.is_finite()) {
                return Err("step must be more than 0".into());
            }
            if !matches!(m.get("mode").and_then(Value::as_str), Some("slider" | "box")) {
                return Err("mode must be slider or box".into());
            }
            if let Some(i) = m.get("initial").filter(|v| !v.is_null()) {
                let i = num_value(Some(i)).ok_or("initial must be a number")?;
                if !(min..=max).contains(&i) {
                    return Err("initial must be between min and max".into());
                }
            }
        }
        "input_select" => {
            let opts = match m.get("options") {
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|x| x.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("options must be text")?,
                _ => return Err("options is required".into()),
            };
            check_options(&opts)?;
            if let Some(i) = m.get("initial").filter(|v| !v.is_null())
                && !i.as_str().is_some_and(|i| opts.iter().any(|o| o == i))
            {
                return Err("initial must be one of the options".into());
            }
        }
        "input_text" => {
            set(&mut m, "min", json!(0));
            set(&mut m, "max", json!(100));
            set(&mut m, "mode", json!("text"));
            let (min, max) = (
                int(&m, "min").ok_or("min must be a whole number")?,
                int(&m, "max").ok_or("max must be a whole number")?,
            );
            if !(0 <= min && min <= max && max <= MAX_TEXT) {
                return Err(format!("min and max must be between 0 and {MAX_TEXT}, min no more than max"));
            }
            if !matches!(m.get("mode").and_then(Value::as_str), Some("text" | "password")) {
                return Err("mode must be text or password".into());
            }
            match m.get("pattern") {
                None | Some(Value::Null) => {}
                Some(Value::String(p)) if p.is_empty() => {
                    m.insert("pattern".into(), Value::Null);
                }
                Some(Value::String(p)) if p.len() <= MAX_NAME => {
                    pattern(p)?;
                }
                _ => return Err(format!("pattern must be text of at most {MAX_NAME} characters")),
            }
            if let Some(i) = m.get("initial").filter(|v| !v.is_null()) {
                let i = i.as_str().ok_or("initial must be text")?;
                check_text(&m, i)?;
            }
        }
        "counter" => {
            set(&mut m, "initial", json!(0));
            set(&mut m, "step", json!(1));
            set(&mut m, "restore", json!(true));
            let initial = int(&m, "initial").ok_or("initial must be a whole number")?;
            if !int(&m, "step").is_some_and(|s| s >= 1) {
                return Err("step must be a whole number of at least 1".into());
            }
            let (lo, hi) = (m.get("minimum").filter(|v| !v.is_null()), m.get("maximum").filter(|v| !v.is_null()));
            let lo = lo.map(|v| v.as_i64().ok_or("minimum must be a whole number")).transpose()?;
            let hi = hi.map(|v| v.as_i64().ok_or("maximum must be a whole number")).transpose()?;
            if lo.zip(hi).is_some_and(|(l, h)| l > h) {
                return Err("minimum must be no more than maximum".into());
            }
            if lo.is_some_and(|l| initial < l) || hi.is_some_and(|h| initial > h) {
                return Err("initial must be between minimum and maximum".into());
            }
            if !m.get("restore").is_some_and(Value::is_boolean) {
                return Err("restore must be true or false".into());
            }
        }
        "input_datetime" => {
            let flag = |m: &Item, k: &str| match m.get(k) {
                None | Some(Value::Null) => Ok(false),
                Some(Value::Bool(b)) => Ok(*b),
                _ => Err(format!("{k} must be true or false")),
            };
            let (d, t) = (flag(&m, "has_date")?, flag(&m, "has_time")?);
            if !d && !t {
                return Err("has_date or has_time must be true".into());
            }
            m.insert("has_date".into(), json!(d));
            m.insert("has_time".into(), json!(t));
            if let Some(i) = m.get("initial").filter(|v| !v.is_null()) {
                let i = i.as_str().ok_or("initial must be text")?;
                let Some(canonical) = dt_canonical(&m, i) else {
                    let like = dt_state(
                        d.then(|| NaiveDate::from_ymd_opt(2026, 12, 24).unwrap_or_default()),
                        t.then(|| NaiveTime::from_hms_opt(7, 30, 0).unwrap_or_default()),
                    );
                    return Err(format!("initial must be like {like}"));
                };
                m.insert("initial".into(), json!(canonical));
            }
        }
        "timer" => {
            set(&mut m, "duration", json!("0:00:00"));
            set(&mut m, "restore", json!(false));
            let d = duration_of(m.get("duration")).ok_or("duration must be like 0:05:00, or a number of seconds")?;
            if d < TimeDelta::zero() || d > TimeDelta::days(366) {
                return Err("duration must be between 0 and a year".into());
            }
            // Kept as HA writes it.
            m.insert("duration".into(), json!(fmt_duration(d)));
            if !m.get("restore").is_some_and(Value::is_boolean) {
                return Err("restore must be true or false".into());
            }
        }
        "group" => {
            let t = m.get("group_type").and_then(Value::as_str).unwrap_or("");
            let Some(t) = GROUP_TYPES.iter().copied().find(|g| *g == t) else {
                return Err(format!("group_type must be one of {}", GROUP_TYPES.join(", ")));
            };
            let list = match m.get("entities") {
                Some(Value::Array(a)) => {
                    a.iter().map(|e| e.as_str().map(|s| s.trim().to_lowercase())).collect::<Option<Vec<_>>>()
                }
                _ => None,
            }
            .ok_or("entities is required: the members, like [\"light.kitchen\", \"light.hall\"]")?;
            let mut seen = HashSet::new();
            let list: Vec<String> = list.into_iter().filter(|e| seen.insert(e.clone())).collect();
            if list.is_empty() || list.len() > MAX_MEMBERS {
                return Err(format!("a group has 1 to {MAX_MEMBERS} members"));
            }
            if let Some(bad) = list.iter().find(|e| e.parse::<EntityId>().map_or(true, |id| id.domain() != t)) {
                return Err(format!("{bad} isn't a {t}: a group's members are all {t} entities"));
            }
            m.insert("entities".into(), json!(list));
            let flag = |m: &mut Item, k: &str| match m.get(k) {
                None | Some(Value::Null) => {
                    m.insert(k.into(), json!(false));
                    Ok(())
                }
                Some(Value::Bool(_)) => Ok(()),
                _ => Err(format!("{k} must be true or false")),
            };
            if t == "sensor" {
                set(&mut m, "aggregate", json!("mean"));
                if !m.get("aggregate").and_then(Value::as_str).is_some_and(|x| SENSOR_TYPES.contains(&x)) {
                    return Err(format!("aggregate must be one of {}", SENSOR_TYPES.join(", ")));
                }
                flag(&mut m, "ignore_non_numeric")?;
                for k in ["unit_of_measurement", "device_class", "state_class"] {
                    match m.get(k) {
                        None | Some(Value::Null) => {}
                        Some(Value::String(s)) if s.is_empty() => {
                            m.remove(k);
                        }
                        Some(Value::String(s)) if s.len() <= MAX_NAME => {}
                        _ => return Err(format!("{k} must be text")),
                    }
                }
            } else {
                flag(&mut m, "all")?;
            }
        }
        "template" => {
            set(&mut m, "template_type", json!("sensor"));
            let binary = match m.get("template_type").and_then(Value::as_str) {
                Some("sensor") => false,
                Some("binary_sensor") => true,
                _ => return Err("template_type must be sensor or binary_sensor".into()),
            };
            let src = m.get("state").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if src.is_empty() {
                return Err("state is required: a template, like {{ states('sensor.outside') | float(0) + 1 }}".into());
            }
            runewatt_automation::template::check(src).map_err(|e| format!("the template: {e}"))?;
            for k in ["unit_of_measurement", "device_class", "state_class"] {
                match m.get(k) {
                    None | Some(Value::Null) => {}
                    Some(Value::String(s)) if s.is_empty() => {
                        m.remove(k);
                    }
                    Some(Value::String(s)) if s.len() <= MAX_NAME => {}
                    _ => return Err(format!("{k} must be text")),
                }
            }
            if binary && (m.contains_key("unit_of_measurement") || m.contains_key("state_class")) {
                return Err("a binary sensor has no unit_of_measurement or state_class".into());
            }
            if let Some(c) = m.get("state_class").and_then(Value::as_str)
                && !matches!(c, "measurement" | "total" | "total_increasing")
            {
                return Err("state_class must be measurement, total or total_increasing".into());
            }
        }
        "schedule" => {
            for day in DAYS {
                let blocks = check_blocks(day, m.get(day))?;
                m.insert(day.into(), Value::Array(blocks));
            }
        }
        "alarm" => alarm::normalize(&mut m)?,
        "todo" => {
            if let Some(k) = m.keys().find(|k| !matches!(k.as_str(), "id" | "name" | "icon")) {
                return Err(format!("a list has no setting {k}"));
            }
        }
        _ => return Err(format!("{domain} isn't a kind of helper")),
    }
    let id_ok = match m.get("id") {
        None => true,
        Some(Value::String(id)) => runewatt_core::entity_id::slugify(id) == *id,
        _ => false,
    };
    if !id_ok {
        return Err("id must be lowercase letters, digits and _".into());
    }
    Ok(m)
}

/// A time of day in a schedule (`07:30`, `07:30:00`; `24:00:00` ends the day) as seconds.
fn day_secs(s: &str) -> Option<u32> {
    let mut parts = s.trim().split(':');
    let (h, m) = (parts.next()?.parse::<u32>().ok()?, parts.next()?.parse::<u32>().ok()?);
    let sec = match parts.next() {
        Some(x) => x.split('.').next()?.parse::<u32>().ok()?,
        None => 0,
    };
    if parts.next().is_some() || m > 59 || sec > 59 {
        return None;
    }
    let t = h * 3600 + m * 60 + sec;
    (t <= END_OF_DAY).then_some(t)
}

fn fmt_day_secs(t: u32) -> String {
    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

/// One day of a schedule checked, sorted and written as HA writes it.
fn check_blocks(day: &str, v: Option<&Value>) -> Result<Vec<Value>, String> {
    let list = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        _ => return Err(format!("{day} must be a list of times, like [{{from: \"07:00:00\", to: \"09:00:00\"}}]")),
    };
    if list.len() > MAX_BLOCKS {
        return Err(format!("{day} can have at most {MAX_BLOCKS} times"));
    }
    let mut blocks = Vec::new();
    for b in list {
        let b = b.as_object().ok_or_else(|| format!("each of {day}'s times needs a from and a to"))?;
        let at = |k: &str| {
            b.get(k)
                .and_then(Value::as_str)
                .and_then(day_secs)
                .ok_or_else(|| format!("{day}: {k} must be a time of day like 07:30:00"))
        };
        let (from, to) = (at("from")?, at("to")?);
        if from >= to {
            return Err(format!("{day}: {} must be before {}", fmt_day_secs(from), fmt_day_secs(to)));
        }
        let mut out = Map::new();
        out.insert("from".into(), json!(fmt_day_secs(from)));
        out.insert("to".into(), json!(fmt_day_secs(to)));
        match b.get("data") {
            None | Some(Value::Null) => {}
            Some(Value::Object(d)) if d.len() <= MAX_DATA => {
                out.insert("data".into(), Value::Object(d.clone()));
            }
            Some(Value::Object(_)) => return Err(format!("{day}: data can have at most {MAX_DATA} attributes")),
            _ => return Err(format!("{day}: data must be attributes, like {{temperature: 21}}")),
        }
        blocks.push((from, to, out));
    }
    blocks.sort_by_key(|b| b.0);
    for w in blocks.windows(2) {
        if w[1].0 < w[0].1 {
            return Err(format!(
                "{day}: {} to {} overlaps the time before it",
                fmt_day_secs(w[1].0),
                fmt_day_secs(w[1].1)
            ));
        }
    }
    Ok(blocks.into_iter().map(|b| Value::Object(b.2)).collect())
}

/// A schedule block: from and to as seconds since midnight, and its data.
type Block<'a> = (u32, u32, Option<&'a Map<String, Value>>);

/// A day's blocks.
fn day_blocks<'a>(item: &'a Item, day: &str) -> Vec<Block<'a>> {
    item.get(day)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|b| {
                    let t = |k: &str| b.get(k).and_then(Value::as_str).and_then(day_secs);
                    Some((t("from")?, t("to")?, b.get("data").and_then(Value::as_object)))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A local time of day as an instant: in a gap the clocks skip, the moment after it.
fn at_local(tz: Tz, date: NaiveDate, secs: u32) -> Option<DateTime<Tz>> {
    let (date, secs) = if secs >= END_OF_DAY { (date.succ_opt()?, 0) } else { (date, secs) };
    let t = date.and_time(NaiveTime::from_num_seconds_from_midnight_opt(secs, 0)?);
    tz.from_local_datetime(&t).earliest().or_else(|| tz.from_local_datetime(&(t + TimeDelta::hours(1))).earliest())
}

/// Whether a schedule is on at `now`, its next start or end, and the data of the block it's in,
/// the way HA works them out.
fn schedule_now(item: &Item, now: DateTime<Tz>) -> (bool, Option<DateTime<Tz>>, Option<Map<String, Value>>) {
    let today = now.date_naive();
    let weekday = now.weekday().num_days_from_monday() as usize;
    let t = now.num_seconds_from_midnight();
    let current = day_blocks(item, DAYS[weekday]).into_iter().find(|(from, to, _)| *from <= t && t < *to);
    let tz = now.timezone();
    // Up to the same weekday next week.
    let next = (0..8u64).find_map(|day| {
        let date = today.checked_add_days(chrono::Days::new(day))?;
        let mut times: Vec<u32> =
            day_blocks(item, DAYS[(weekday + day as usize) % 7]).into_iter().flat_map(|(f, t, _)| [f, t]).collect();
        times.sort_unstable();
        times.into_iter().filter_map(|s| at_local(tz, date, s)).find(|at| *at > now)
    });
    (current.is_some(), next, current.and_then(|c| c.2.cloned()))
}

/// An instant as HA shows a local time: `2026-11-28T07:00:00-08:00`.
fn local_iso(t: &DateTime<Tz>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// A helper as `<kind>/list`, `/create` and `/update` give it: never an alarm's code hash.
fn shown(mut item: Item) -> Item {
    item.remove("code_hash");
    item
}

fn item_id(item: &Item) -> &str {
    item.get("id").and_then(Value::as_str).unwrap_or_default()
}

fn str_of<'a>(m: &'a Item, k: &str) -> Option<&'a str> {
    m.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn strings(m: &Item, k: &str) -> Vec<String> {
    m.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn num_value(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

fn num(m: &Item, k: &str) -> Option<f64> {
    num_value(m.get(k))
}

fn int(m: &Item, k: &str) -> Option<i64> {
    m.get(k).and_then(|v| {
        v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e15).map(|f| f as i64))
    })
}

/// A number as HA shows an `input_number`'s state (`20.0`, `21.5`).
fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{v:.1}") } else { format!("{v}") }
}

// ---------------------------------------------------------------------------------- API

pub struct HelpersExt(pub Arc<Helpers>);

impl WsExtension for HelpersExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let mut out = Vec::new();
        for d in DOMAINS {
            let id_param = format!("{d}_id");
            let with_id =
                json!({"type": "object", "required": [id_param], "properties": {id_param.clone(): {"type": "string"}}});
            out.push(WsCommandSpec::new(
                format!("{d}/list"),
                Need::Admin,
                format!("Every {d} helper and its settings"),
            ));
            out.push(
                WsCommandSpec::new(
                    format!("{d}/create"),
                    Need::Admin,
                    format!("Create a {d} helper (name and its settings)"),
                )
                .params(json!({"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}})),
            );
            out.push(
                WsCommandSpec::new(format!("{d}/update"), Need::Admin, format!("Change a {d} helper's settings"))
                    .params(with_id.clone()),
            );
            out.push(
                WsCommandSpec::new(format!("{d}/delete"), Need::Admin, format!("Delete a {d} helper")).params(with_id),
            );
        }
        out
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let (d, action) = ty.split_once('/')?;
        let domain = domain_of(d)?;
        let h = self.0.clone();
        let ctx = req.context();
        let mut fields: Item = req.msg.as_object().cloned().unwrap_or_default();
        for k in ["id", "type"] {
            fields.remove(k);
        }
        let id_key = format!("{domain}_id");
        let id = fields.remove(&id_key).and_then(|v| v.as_str().map(str::to_owned));
        let need_id = move || id.clone().ok_or_else(|| WsError::invalid(format!("{id_key} is required")));
        Some(match action {
            "list" => async move { Ok(h.list(domain)) }.boxed(),
            "create" => async move {
                if domain == "alarm" {
                    alarm_code::take_code(&mut fields).await.map_err(WsError::invalid)?;
                }
                h.create(domain, fields, ctx)
            }
            .boxed(),
            "update" => async move {
                if domain == "alarm" {
                    alarm_code::take_code(&mut fields).await.map_err(WsError::invalid)?;
                }
                h.update(domain, &need_id()?, fields, ctx)
            }
            .boxed(),
            "delete" => async move { h.delete(domain, &need_id()?, ctx).map(|()| Value::Null) }.boxed(),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(v: Value) -> Item {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn groups_combine_their_members_as_home_assistant_does() {
        let (on, off, gone) = (Some("on"), Some("off"), None);
        assert_eq!(on_off_group(&[on, off], false), "on");
        assert_eq!(on_off_group(&[off, off], false), "off");
        assert_eq!(on_off_group(&[on, off], true), "off");
        assert_eq!(on_off_group(&[on, on], true), "on");
        assert_eq!(on_off_group(&[on, Some("unavailable")], true), "unknown");
        assert_eq!(on_off_group(&[Some("unavailable"), gone], false), "unavailable");
        assert_eq!(on_off_group(&[Some("unknown"), gone], false), "unknown");

        let t = |s: i64| DateTime::<Utc>::from_timestamp(s, 0).unwrap();
        let v = vec![
            ("sensor.a".to_owned(), 18.0, t(3)),
            ("sensor.b".to_owned(), 21.5, t(1)),
            ("sensor.c".to_owned(), 20.0, t(2)),
        ];
        assert_eq!(sensor_group("min", &v), Some((18.0, Some("sensor.a".into()))));
        assert_eq!(sensor_group("max", &v), Some((21.5, Some("sensor.b".into()))));
        assert_eq!(sensor_group("last", &v), Some((18.0, Some("sensor.a".into()))));
        assert_eq!(sensor_group("median", &v), Some((20.0, None)));
        assert_eq!(sensor_group("range", &v), Some((3.5, None)));
        assert_eq!(sensor_group("sum", &v), Some((59.5, None)));
        assert_eq!(group_number(sensor_group("mean", &v).unwrap().0), "19.83");
        assert_eq!(group_number(20.0), "20");
        assert_eq!(sensor_group("mean", &[]), None);

        let g = normalize(
            "group",
            item(json!({"name": "Downstairs", "group_type": "light", "entities": ["light.a", "Light.A", "light.b"]})),
        )
        .unwrap();
        assert_eq!(g["entities"], json!(["light.a", "light.b"]));
        assert_eq!(g["all"], false);
        assert_eq!(entity_domain("group", &g), "light");
        let s = normalize("group", item(json!({"name": "Temps", "group_type": "sensor", "entities": ["sensor.a"]})))
            .unwrap();
        assert_eq!(s["aggregate"], "mean");
        let bad = |v: Value| normalize("group", item(v)).unwrap_err();
        assert!(bad(json!({"name": "G", "group_type": "lock", "entities": ["lock.a"]})).contains("group_type"));
        assert!(bad(json!({"name": "G", "group_type": "light", "entities": ["switch.a"]})).contains("isn't a light"));
        assert!(bad(json!({"name": "G", "group_type": "light", "entities": []})).contains("members"));
        assert!(
            bad(json!({"name": "G", "group_type": "sensor", "entities": ["sensor.a"], "aggregate": "mode"}))
                .contains("aggregate")
        );
    }

    #[test]
    fn template_sensors_are_checked_and_their_results_become_states() {
        let t =
            normalize("template", item(json!({"name": "Warmest", "state": "{{ 21 }}", "unit_of_measurement": "°C"})))
                .unwrap();
        assert_eq!(t["template_type"], "sensor");
        assert_eq!(entity_domain("template", &t), "sensor");
        let b = normalize(
            "template",
            item(json!({"name": "Any open", "template_type": "binary_sensor", "state": "{{ true }}"})),
        )
        .unwrap();
        assert_eq!(entity_domain("template", &b), "binary_sensor");
        let bad = |v: Value| normalize("template", item(v)).unwrap_err();
        assert!(bad(json!({"name": "T"})).contains("state is required"));
        assert!(bad(json!({"name": "T", "state": "{{ nope_fn() }}"})).contains("template"));
        assert!(bad(json!({"name": "T", "template_type": "light", "state": "1"})).contains("template_type"));
        assert!(
            bad(json!({"name": "T", "template_type": "binary_sensor", "state": "1", "unit_of_measurement": "W"}))
                .contains("binary")
        );
        assert!(bad(json!({"name": "T", "state": "1", "state_class": "sometimes"})).contains("state_class"));

        assert_eq!(sensor_state(&json!(21.5)).as_deref(), Some("21.5"));
        assert_eq!(sensor_state(&json!(" on ")).as_deref(), Some("on"));
        assert_eq!(sensor_state(&json!(null)).as_deref(), Some("unknown"));
        assert_eq!(sensor_state(&json!("None")).as_deref(), Some("unknown"));
        assert_eq!(sensor_state(&json!(true)).as_deref(), Some("True"));
        assert_eq!(sensor_state(&json!("x".repeat(300))), None);
    }

    #[test]
    fn a_schedule_is_on_in_its_blocks_and_says_when_it_next_changes() {
        let s = normalize(
            "schedule",
            item(json!({"name": "Heating", "monday": [
                {"from": "17:00", "to": "22:00", "data": {"temperature": 21}},
                {"from": "07:00:00", "to": "09:00:00"},
            ], "tuesday": [{"from": "22:00", "to": "24:00"}], "wednesday": [{"from": "00:00", "to": "01:30"}]})),
        )
        .unwrap();
        // Sorted, written as HA writes them, and every day there.
        assert_eq!(s["monday"][0], json!({"from": "07:00:00", "to": "09:00:00"}));
        assert_eq!(s["tuesday"][0]["to"], "24:00:00");
        assert_eq!(s["sunday"], json!([]));
        let tz: Tz = "America/Los_Angeles".parse().unwrap();
        let at = |d: u32, h: u32, m: u32| tz.with_ymd_and_hms(2026, 11, d, h, m, 0).unwrap();
        // 2026-11-23 is a Monday.
        let (on, next, data) = schedule_now(&s, at(23, 6, 0));
        assert!(!on && data.is_none());
        assert_eq!(next, Some(at(23, 7, 0)));
        assert!(schedule_now(&s, at(23, 7, 0)).0, "on from the start of a block");
        assert!(!schedule_now(&s, at(23, 9, 0)).0, "off at its end");
        let (on, next, data) = schedule_now(&s, at(23, 18, 0));
        assert!(on);
        assert_eq!(data.unwrap()["temperature"], 21);
        assert_eq!(next, Some(at(23, 22, 0)));
        // Tuesday night runs into Wednesday: the end of the day is an event, and it stays on.
        assert_eq!(schedule_now(&s, at(24, 23, 0)).1, Some(at(25, 0, 0)));
        assert!(schedule_now(&s, at(25, 0, 30)).0);
        // After Wednesday's block, nothing until Monday.
        assert_eq!(schedule_now(&s, at(25, 2, 0)).1, Some(at(30, 7, 0)));
        let local = local_iso(&at(23, 7, 0));
        assert_eq!(local, "2026-11-23T07:00:00-08:00");

        let bad = |v: Value| normalize("schedule", item(json!({"name": "S", "monday": v}))).unwrap_err();
        assert!(bad(json!([{"from": "09:00", "to": "08:00"}])).contains("before"));
        assert!(bad(json!([{"from": "07:00", "to": "09:00"}, {"from": "08:00", "to": "10:00"}])).contains("overlaps"));
        assert!(bad(json!([{"from": "25:00", "to": "26:00"}])).contains("time of day"));
        assert!(bad(json!("07:00")).contains("list"));
        // Back to back is fine.
        normalize(
            "schedule",
            item(json!({"name": "S", "monday": [{"from": "07:00", "to": "08:00"}, {"from": "08:00", "to": "09:00"}]})),
        )
        .unwrap();
        // An empty schedule is never on and has nothing next.
        let empty = normalize("schedule", item(json!({"name": "Empty"}))).unwrap();
        assert_eq!(schedule_now(&empty, at(23, 7, 0)), (false, None, None));
    }

    #[test]
    fn settings_are_checked_and_filled_in() {
        let n = normalize("input_number", item(json!({"name": "Target", "min": 10, "max": 30}))).unwrap();
        assert_eq!((n["step"].clone(), n["mode"].clone()), (json!(1), json!("slider")));
        assert!(normalize("input_number", item(json!({"name": "T", "min": 30, "max": 10}))).is_err());
        assert!(normalize("input_number", item(json!({"name": "T", "min": 0, "max": 10, "initial": 11}))).is_err());
        assert!(normalize("input_select", item(json!({"name": "S", "options": []}))).is_err());
        assert!(normalize("input_select", item(json!({"name": "S", "options": ["a", "a"]}))).is_err());
        assert!(normalize("input_select", item(json!({"name": "S", "options": ["a"], "initial": "b"}))).is_err());
        assert!(normalize("input_text", item(json!({"name": "T", "pattern": "("}))).is_err());
        assert!(normalize("input_text", item(json!({"name": "T", "max": 300}))).is_err());
        assert!(normalize("counter", item(json!({"name": "C", "minimum": 5, "maximum": 1}))).is_err());
        assert!(normalize("counter", item(json!({"name": "C", "step": 0}))).is_err());
        assert!(normalize("input_boolean", item(json!({"name": ""}))).is_err());
        assert!(normalize("input_boolean", item(json!({"name": "B", "id": "Not Slug"}))).is_err());
        let kept = normalize("input_boolean", item(json!({"name": "B", "future_field": 1}))).unwrap();
        assert_eq!(kept["future_field"], 1, "unknown fields are kept");
    }

    #[test]
    fn durations_read_and_write_as_ha_does() {
        let d = |v: Value| duration_of(Some(&v)).map(|d| d.num_milliseconds());
        assert_eq!(d(json!("0:05:00")), Some(300_000));
        assert_eq!(d(json!("1:30")), Some(5_400_000));
        assert_eq!(d(json!("90")), Some(90_000));
        assert_eq!(d(json!(2.5)), Some(2_500));
        assert_eq!(d(json!("-0:01:00")), Some(-60_000));
        assert_eq!(d(json!("2 days, 1:00:00")), Some((2 * 86_400 + 3_600) * 1000));
        assert_eq!(d(json!({"minutes": 1, "seconds": 5})), Some(65_000));
        for bad in [json!("soon"), json!("1:2:3:4"), json!("-"), json!(true), json!(1e300), json!("1:-5")] {
            assert_eq!(d(bad.clone()), None, "{bad}");
        }
        assert_eq!(fmt_duration(TimeDelta::seconds(300)), "0:05:00");
        assert_eq!(fmt_duration(TimeDelta::seconds(86_400 + 7_200)), "1 day, 2:00:00");
        assert_eq!(fmt_duration(TimeDelta::seconds(3 * 86_400)), "3 days, 0:00:00");
        assert_eq!(fmt_duration(TimeDelta::seconds(-60)), "-0:01:00");
        let t = normalize("timer", item(json!({"name": "Tea", "duration": 240}))).unwrap();
        assert_eq!((t["duration"].clone(), t["restore"].clone()), (json!("0:04:00"), json!(false)));
        assert!(normalize("timer", item(json!({"name": "T", "duration": "-0:01:00"}))).is_err());
        assert!(normalize("timer", item(json!({"name": "T", "duration": "9999:00:00"}))).is_err());
    }

    #[test]
    fn dates_and_times_are_set_part_by_part() {
        let both =
            normalize("input_datetime", item(json!({"name": "Alarm", "has_date": true, "has_time": true}))).unwrap();
        let date = normalize("input_datetime", item(json!({"name": "Bin day", "has_date": true}))).unwrap();
        let time = normalize("input_datetime", item(json!({"name": "Wake", "has_time": true}))).unwrap();
        assert!(normalize("input_datetime", item(json!({"name": "Neither"}))).is_err());
        assert!(normalize("input_datetime", item(json!({"name": "W", "has_time": true, "initial": "7am"}))).is_err());
        let w = normalize("input_datetime", item(json!({"name": "W", "has_time": true, "initial": "06:30"}))).unwrap();
        assert_eq!(w["initial"], "06:30:00");
        assert_eq!(
            (start_value("input_datetime", &both, None), start_value("input_datetime", &time, None)),
            ("1970-01-01 00:00:00".into(), "00:00:00".into())
        );
        assert_eq!(start_value("input_datetime", &date, Some("2026-12-24")), "2026-12-24");
        assert_eq!(start_value("input_datetime", &date, Some("garbage")), "1970-01-01");
        let tz: Tz = "America/Toronto".parse().unwrap();
        let set = |i: &Item, cur: &str, data: Value| set_datetime(i, cur, data.as_object().unwrap(), tz);
        assert_eq!(set(&both, "2026-01-01 08:00:00", json!({"time": "07:30"})).unwrap(), "2026-01-01 07:30:00");
        assert_eq!(set(&both, "2026-01-01 08:00:00", json!({"date": "2026-12-24"})).unwrap(), "2026-12-24 08:00:00");
        assert_eq!(set(&both, "", json!({"datetime": "2026-07-01T12:00:00+00:00"})).unwrap(), "2026-07-01 08:00:00");
        assert_eq!(set(&both, "", json!({"datetime": "2026-07-01 12:00"})).unwrap(), "2026-07-01 12:00:00");
        assert_eq!(set(&both, "", json!({"timestamp": 0})).unwrap(), "1969-12-31 19:00:00");
        assert_eq!(set(&date, "2026-01-01", json!({"datetime": "2026-03-04 05:06:07"})).unwrap(), "2026-03-04");
        assert_eq!(set(&time, "08:00:00", json!({"time": "06:45:10"})).unwrap(), "06:45:10");
        assert!(set(&time, "08:00:00", json!({"date": "2026-01-01"})).is_err());
        assert!(set(&date, "2026-01-01", json!({"time": "06:00"})).is_err());
        assert!(set(&both, "", json!({})).is_err());
        assert!(set(&both, "", json!({"datetime": "2026-01-01 00:00:00", "time": "01:00"})).is_err());
        assert!(set(&both, "", json!({"date": "24/12/2026"})).is_err());
        assert!(set(&both, "", json!({"timestamp": 1e30})).is_err());
    }

    #[test]
    fn values_follow_the_services_and_stay_in_range() {
        let num = normalize("input_number", item(json!({"name": "T", "min": 0, "max": 1, "step": 0.5}))).unwrap();
        let go = |d: &str, i: &Item, opts: &[String], cur: &str, s: &str, data: Value| match next_value(
            d,
            i,
            opts,
            cur,
            s,
            data.as_object().unwrap(),
            Tz::UTC,
        ) {
            Ok(Next::Value(v) | Next::Options(_, v)) => Ok(v),
            Err(e) => Err(e),
        };
        assert_eq!(go("input_number", &num, &[], "0.5", "increment", json!({})).unwrap(), "1.0");
        assert!(go("input_number", &num, &[], "1.0", "increment", json!({})).is_err());
        assert!(go("input_number", &num, &[], "0", "set_value", json!({"value": 2})).is_err());
        assert_eq!(go("input_number", &num, &[], "0", "set_value", json!({"value": "0.5"})).unwrap(), "0.5");

        let opts: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let sel = normalize("input_select", item(json!({"name": "S", "options": opts}))).unwrap();
        assert_eq!(go("input_select", &sel, &opts, "c", "select_next", json!({})).unwrap(), "a");
        assert_eq!(go("input_select", &sel, &opts, "c", "select_next", json!({"cycle": false})).unwrap(), "c");
        assert_eq!(go("input_select", &sel, &opts, "a", "select_previous", json!({})).unwrap(), "c");
        assert!(go("input_select", &sel, &opts, "a", "select_option", json!({"option": "z"})).is_err());

        let ctr = normalize("counter", item(json!({"name": "C", "maximum": 2, "step": 2}))).unwrap();
        assert_eq!(go("counter", &ctr, &[], "1", "increment", json!({})).unwrap(), "2", "clamped to the maximum");
        assert_eq!(go("counter", &ctr, &[], "2", "reset", json!({})).unwrap(), "0");
        assert!(go("counter", &ctr, &[], "0", "set_value", json!({"value": 3})).is_err());

        let txt = normalize("input_text", item(json!({"name": "T", "max": 5, "pattern": "[a-z]+"}))).unwrap();
        assert_eq!(go("input_text", &txt, &[], "", "set_value", json!({"value": "abc"})).unwrap(), "abc");
        assert!(go("input_text", &txt, &[], "", "set_value", json!({"value": "toolong"})).is_err());
        assert!(go("input_text", &txt, &[], "", "set_value", json!({"value": "ABC"})).is_err());
    }

    #[test]
    fn the_start_value_is_initial_then_last_then_default() {
        let b = normalize("input_boolean", item(json!({"name": "B"}))).unwrap();
        assert_eq!(start_value("input_boolean", &b, Some("on")), "on");
        assert_eq!(start_value("input_boolean", &b, Some("unavailable")), "off");
        let b = normalize("input_boolean", item(json!({"name": "B", "initial": false}))).unwrap();
        assert_eq!(start_value("input_boolean", &b, Some("on")), "off", "initial wins");
        let c = normalize("counter", item(json!({"name": "C", "initial": 3}))).unwrap();
        assert_eq!(start_value("counter", &c, Some("7")), "7");
        let c = normalize("counter", item(json!({"name": "C", "initial": 3, "restore": false}))).unwrap();
        assert_eq!(start_value("counter", &c, Some("7")), "3");
        let n = normalize("input_number", item(json!({"name": "N", "min": 5, "max": 10}))).unwrap();
        assert_eq!(start_value("input_number", &n, Some("99")), "5.0", "a last value out of range isn't used");
    }
}
