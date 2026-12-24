//! Replaying an automation against recorded history: "what would this have done last week?"
//!
//! The server reads the states the automation cares about from the recorder: each entity's
//! state at `start`, then every change until `end`. The replay walks that timeline with a
//! simulated clock (in steps of at most a minute, so time, time_pattern and sun triggers,
//! templates that use the time, and `for` timers all see it) and, every time a trigger would
//! have fired, does a dry run against the house as it was at that moment.
//!
//! Its own effects are simulated (unless `simulate_effects` is off): what each run's calls would
//! have done ([`crate::effects`]) joins the timeline as a change of its own, so conditions,
//! templates and its own triggers see it. A predicted state holds until history records the
//! entity's next real change.
//!
//! What it can't know:
//! * event and webhook triggers: history holds states, not events or requests;
//! * effects it has no rule for (`climate.set_temperature`, say), attributes (a brightness), and
//!   effects after a wait, since a dry run doesn't know when the wait would have ended;
//! * timing inside a run: waits aren't waited out (as in any dry run), so modes (single,
//!   restart, queued) don't come into it; every trigger gets its own run.

use crate::effects::{self, Effect};
use crate::engine::{Engine, Sim, clock_hit};
use crate::model::{Automation, TriggerKind};
use crate::template::{CanRead, Reader, Renderer, Seen};
use crate::trace::Trace;
use crate::triggers::{self, Change, TriggerInfo};
use chrono::{DateTime, Duration as Cd, Utc};
use runewatt_core::event::{Event, EventOrigin};
use runewatt_core::{Context, EntityId, State};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// Most dry runs one replay does (later fires are only counted).
pub const MAX_REPLAY_RUNS: usize = 200;
/// Longest window one replay covers.
pub const MAX_REPLAY_DAYS: i64 = 7;
/// Most state changes one replay walks through.
pub const MAX_REPLAY_CHANGES: usize = 200_000;
/// Most fires one replay dry-runs; the first [`MAX_REPLAY_RUNS`] keep their traces.
pub const MAX_REPLAY_DRY_RUNS: usize = 5_000;
/// Most of its own effects one replay simulates (an automation that keeps setting off its own
/// trigger would otherwise go round forever).
pub const MAX_SIMULATED_EFFECTS: usize = 20_000;

/// The history to replay against.
pub struct History {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// Each entity's state at `start` (entities missing here read as unknown until they change).
    pub initial: Vec<State>,
    /// New states, oldest first.
    pub changes: Vec<State>,
    /// What templates may read (the caller's permissions).
    pub can_read: CanRead,
    /// Simulate the automation's own effects (see the module docs).
    pub simulate_effects: bool,
}

/// What a replay found.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(rename = "ReplayReport"))]
pub struct Report {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// Times a trigger would have fired.
    pub fired: usize,
    /// Of those, runs whose conditions passed.
    pub would_run: usize,
    /// One dry run per fire, oldest first; `started` is when it would have happened.
    pub runs: Vec<Trace>,
    /// More fires than [`MAX_REPLAY_RUNS`]; the rest are counted but not shown.
    pub truncated: bool,
    /// Recorded state changes walked through.
    pub changes: usize,
    /// Its own effects that were simulated (changes it would have made).
    pub simulated: usize,
    /// Why some triggers couldn't be replayed.
    pub notes: Vec<String>,
}

struct Timer {
    index: usize,
    entity_id: String,
    value: Option<String>,
    deadline: DateTime<Utc>,
    info: TriggerInfo,
}

struct Tpl {
    last: bool,
    seen: Seen,
    minute: i64,
}

struct Sim2<'a> {
    engine: &'a Engine,
    auto: &'a Automation,
    house: HashMap<String, Arc<State>>,
    can_read: CanRead,
    report: Report,
    simulate: bool,
    /// Its predicted effects still to come, oldest first.
    pending: Vec<Effect>,
    unknown: BTreeSet<String>,
    cut_at_wait: bool,
}

impl Sim2<'_> {
    fn render(&self, i: usize, now: DateTime<Utc>) -> (bool, Seen) {
        let Some(TriggerKind::Template { value_template, .. }) = self.auto.triggers.get(i).map(|t| &t.kind) else {
            return (false, Seen::default());
        };
        let (tz, ..) = self.engine.place();
        let mut vars = Map::new();
        vars.insert("this".into(), Value::Null);
        let reader = Reader::new(None, self.house.clone(), self.can_read.clone(), now, tz);
        let r = Renderer::new(self.engine.with_registries(reader, &self.auto.id, true), &vars);
        let ok = r.truthy(value_template).unwrap_or(false);
        (ok, r.seen())
    }

    async fn fire(&mut self, at: DateTime<Utc>, info: TriggerInfo) {
        self.report.fired += 1;
        let keep = self.report.runs.len() < MAX_REPLAY_RUNS;
        self.report.truncated |= !keep;
        if self.report.fired > MAX_REPLAY_DRY_RUNS {
            if self.report.fired == MAX_REPLAY_DRY_RUNS + 1 {
                self.report.notes.push(format!(
                    "Only the first {MAX_REPLAY_DRY_RUNS} fires were run: `would_run` counts those, and later \
                     effects aren't simulated."
                ));
            }
            return;
        }
        let sim = Sim { states: self.house.clone(), isolated: true, now: at, can_read: self.can_read.clone() };
        let mut t = self.engine.dry_exec(self.auto, info, sim, false).await;
        if t.outcome != crate::trace::Outcome::ConditionFailed {
            self.report.would_run += 1;
        }
        if self.simulate {
            let house = &self.house;
            let p = effects::predict(&t, at, &|e: &str| house.get(e).map(|s| s.state.clone()));
            self.unknown.extend(p.unknown);
            self.cut_at_wait |= p.cut_at_wait;
            for e in p.effects.into_iter().filter(|e| e.at <= self.report.end) {
                let i = self.pending.partition_point(|x| x.at <= e.at);
                self.pending.insert(i, e);
            }
        }
        if keep {
            t.run_id = format!("replay-{}-{}", at.timestamp_micros(), self.report.fired);
            t.started = at;
            t.finished = Some(at);
            self.report.runs.push(t);
        }
    }

    /// The next predicted effect as a new state, or `None` when it changes nothing.
    fn effect_state(&mut self, e: Effect) -> Option<State> {
        let prev = self.house.get(&e.entity_id);
        if prev.is_some_and(|p| p.state == e.state) {
            return None;
        }
        if self.report.simulated >= MAX_SIMULATED_EFFECTS {
            self.report.notes.push(format!(
                "It kept changing what it watches, so only its first {MAX_SIMULATED_EFFECTS} effects were simulated."
            ));
            self.simulate = false;
            self.pending.clear();
            return None;
        }
        self.report.simulated += 1;
        Some(State {
            entity_id: EntityId::new(&e.entity_id).ok()?,
            state: e.state,
            attributes: prev.map(|p| p.attributes.clone()).unwrap_or_default(),
            last_changed: e.at,
            last_reported: e.at,
            last_updated: e.at,
            context: Context::new(),
        })
    }

    /// Template trigger `i` was rendered again at `now`: fire it, start its `for`, or clear it.
    async fn template_result(
        &mut self,
        tpls: &mut HashMap<usize, Tpl>,
        timers: &mut Vec<Timer>,
        i: usize,
        now: DateTime<Utc>,
        change: Option<&Change>,
    ) {
        let (ok, seen) = self.render(i, now);
        let st = tpls.entry(i).or_insert(Tpl { last: false, seen: Seen::default(), minute: 0 });
        let was = st.last;
        *st = Tpl { last: ok, seen, minute: now.timestamp().div_euclid(60) };
        if !ok {
            timers.retain(|p| p.index != i);
            return;
        }
        if was {
            return;
        }
        let t = &self.auto.triggers[i];
        let mut info = triggers::info_for(t, i, "the template became true".into());
        if let Some(ch) = change {
            info.description = format!("the template became true ({} changed)", ch.entity_id);
            info.entity_id = Some(ch.entity_id.clone());
            info.from = ch.old.as_ref().map(|s| s.state.clone());
            info.to = ch.new.as_ref().map(|s| s.state.clone());
            info.vars = triggers::change_vars(ch);
        }
        match &t.kind {
            TriggerKind::Template { r#for: Some(d), .. } if !d.is_zero() => {
                if !timers.iter().any(|p| p.index == i) {
                    timers.push(Timer {
                        index: i,
                        entity_id: String::new(),
                        value: None,
                        deadline: now + Cd::from_std(*d).unwrap_or(Cd::zero()),
                        info,
                    });
                }
            }
            _ => self.fire(now, info).await,
        }
    }
}

impl Engine {
    /// Replay `auto` over `history`. See the [module docs](crate::replay).
    pub async fn replay(&self, auto: &Automation, history: History) -> Report {
        let History { start, end, initial, mut changes, can_read, simulate_effects } = history;
        let end = end.min(start + Cd::days(MAX_REPLAY_DAYS)).max(start);
        changes.retain(|c| c.last_updated > start && c.last_updated <= end);
        changes.sort_by_key(|c| c.last_updated);
        changes.truncate(MAX_REPLAY_CHANGES);
        let mut notes = Vec::new();
        for (i, t) in auto.triggers.iter().enumerate() {
            match &t.kind {
                TriggerKind::Mqtt { .. } => notes
                    .push(format!("Trigger {} (mqtt) isn't replayed: history does not record MQTT messages.", i + 1)),
                TriggerKind::DeviceEvent { .. } => notes.push(format!(
                    "Trigger {} (device action) isn't replayed: history records states, not button presses.",
                    i + 1
                )),
                TriggerKind::Event { .. } => {
                    notes
                        .push(format!("Trigger {} (event) isn't replayed: history records states, not events.", i + 1));
                }
                TriggerKind::Webhook { .. } => notes
                    .push(format!("Trigger {} (webhook) isn't replayed: history doesn't record webhook calls.", i + 1)),
                TriggerKind::Tag { .. } => notes
                    .push(format!("Trigger {} (tag) isn't replayed: history records states, not tag scans.", i + 1)),
                TriggerKind::PersistentNotification { .. } => notes.push(format!(
                    "Trigger {} (persistent_notification) isn't replayed: history records states, not notifications.",
                    i + 1
                )),
                TriggerKind::Conversation { .. } => notes.push(format!(
                    "Trigger {} (conversation) isn't replayed: history records states, not sentences.",
                    i + 1
                )),
                _ => {}
            }
        }
        if auto.triggers.is_empty() {
            notes.push("It has no triggers, so nothing would have started it.".into());
        }
        let n_changes = changes.len();
        let mut sim = Sim2 {
            engine: self,
            auto,
            house: initial.into_iter().map(|s| (s.entity_id.to_string(), Arc::new(s))).collect(),
            can_read,
            report: Report {
                start,
                end,
                fired: 0,
                would_run: 0,
                runs: vec![],
                truncated: false,
                changes: n_changes,
                simulated: 0,
                notes,
            },
            simulate: simulate_effects,
            pending: Vec::new(),
            unknown: BTreeSet::new(),
            cut_at_wait: false,
        };
        let (tz, lat, lon) = self.place();
        // Template triggers start from what they said at `start` (true then doesn't fire).
        let mut tpls: HashMap<usize, Tpl> = HashMap::new();
        for (i, t) in auto.triggers.iter().enumerate() {
            if matches!(t.kind, TriggerKind::Template { .. }) {
                let (last, seen) = sim.render(i, start);
                tpls.insert(i, Tpl { last, seen, minute: start.timestamp().div_euclid(60) });
            }
        }
        let mut timers: Vec<Timer> = Vec::new();
        let mut clock = start;
        let mut next = 0;
        loop {
            let real_at = changes.get(next).map(|c| c.last_updated);
            let own_at = sim.pending.first().map(|e| e.at);
            let target = match (real_at, own_at) {
                (Some(r), Some(o)) => r.min(o),
                (r, o) => r.or(o).unwrap_or(end),
            };
            // Move the clock up to the next change, a minute at a time. A fire on the way may
            // predict an effect sooner than `target`: then go and play that first.
            let mut sooner = false;
            while clock < target {
                let to = (clock + Cd::seconds(60)).min(target);
                timers.sort_by_key(|p| p.deadline);
                while let Some(pos) = timers.iter().position(|p| p.deadline <= to) {
                    let p = timers.remove(pos);
                    sim.fire(p.deadline, p.info).await;
                }
                let hits: Vec<TriggerInfo> = {
                    let house = &sim.house;
                    let cal = |e: &str| house.get(e).map(|s| s.attributes.clone()).into_iter().collect();
                    let look = |e: &str| house.get(e).cloned();
                    auto.triggers
                        .iter()
                        .enumerate()
                        .filter_map(|(i, t)| {
                            let (description, vars) = clock_hit(&t.kind, clock, to, &tz, lat, lon, &cal, &look)?;
                            let mut info = triggers::info_for(t, i, description);
                            info.vars = vars;
                            Some(info)
                        })
                        .collect()
                };
                for info in hits {
                    sim.fire(to, info).await;
                }
                let minute = to.timestamp().div_euclid(60);
                let due: Vec<usize> =
                    tpls.iter().filter(|(_, s)| s.seen.now && s.minute != minute).map(|(i, _)| *i).collect();
                for i in sorted(due) {
                    sim.template_result(&mut tpls, &mut timers, i, to, None).await;
                }
                clock = to;
                if sim.pending.first().is_some_and(|e| e.at < target) {
                    sooner = true;
                    break;
                }
            }
            if sooner {
                continue;
            }
            // At the same moment, recorded changes go first: an effect follows what caused it.
            let new = if let Some(o) = own_at
                && real_at.is_none_or(|r| o < r)
            {
                let e = sim.pending.remove(0);
                match sim.effect_state(e) {
                    Some(s) => s,
                    None => continue,
                }
            } else if let Some(c) = changes.get(next).cloned() {
                next += 1;
                c
            } else {
                break;
            };
            let id = new.entity_id.to_string();
            let old = sim.house.insert(id.clone(), Arc::new(new.clone())).map(|s| (*s).clone());
            let ch = Change { entity_id: id.clone(), old: old.clone(), new: Some(new.clone()) };
            let ev = Event {
                event_type: runewatt_core::event_types::STATE_CHANGED.into(),
                data: json!({"entity_id": id, "old_state": old, "new_state": new}),
                origin: EventOrigin::Local,
                time_fired: new.last_updated,
                context: Context::new(),
                resolved_targets: None,
            };
            timers.retain(|p| {
                p.entity_id != ch.entity_id
                    || p.entity_id.is_empty()
                    || triggers::still_holds(&auto.triggers[p.index], p.value.as_deref(), &ch)
            });
            for (i, t) in auto.triggers.iter().enumerate() {
                if matches!(
                    t.kind,
                    TriggerKind::Event { .. }
                        | TriggerKind::Mqtt { .. }
                        | TriggerKind::DeviceEvent { .. }
                        | TriggerKind::Tag { .. }
                        | TriggerKind::PersistentNotification { .. }
                ) {
                    continue;
                }
                let hit = {
                    let house = &sim.house;
                    triggers::match_event(t, i, &ev, Some(&ch), &|e: &str| house.get(e).cloned())
                };
                let Some(hit) = hit else { continue };
                match hit.hold.filter(|d| !d.is_zero()) {
                    None => sim.fire(new.last_updated, hit.info).await,
                    Some(d) => {
                        let entity = hit.info.entity_id.clone().unwrap_or_default();
                        if !timers.iter().any(|p| p.index == i && p.entity_id == entity) {
                            let deadline = new.last_updated + Cd::from_std(d).unwrap_or(Cd::zero());
                            timers.push(Timer {
                                index: i,
                                entity_id: entity,
                                value: hit.info.to.clone(),
                                deadline,
                                info: hit.info,
                            });
                        }
                    }
                }
            }
            let due: Vec<usize> = tpls.iter().filter(|(_, s)| s.seen.cares_about(&id)).map(|(i, _)| *i).collect();
            for i in sorted(due) {
                sim.template_result(&mut tpls, &mut timers, i, new.last_updated, Some(&ch)).await;
            }
        }
        if !sim.unknown.is_empty() {
            let calls = sim.unknown.iter().map(|u| format!("`{u}`")).collect::<Vec<_>>().join(", ");
            sim.report.notes.push(format!(
                "What {calls} would have done isn't simulated: those entities keep their recorded states."
            ));
        }
        if sim.cut_at_wait {
            sim.report.notes.push(
                "Actions after a wait aren't simulated: a replay can't tell when the wait would have ended.".into(),
            );
        }
        sim.report
    }
}

fn sorted(mut v: Vec<usize>) -> Vec<usize> {
    v.sort_unstable();
    v
}
