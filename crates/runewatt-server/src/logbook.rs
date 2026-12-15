//! The logbook: what changed in the home, as `logbook/get_events` and the live
//! `logbook/event_stream`, in the shape of the widely used home-automation API.
//!
//! Entries are state changes read from the recorder, so the logbook reaches back as far as state
//! history does. Like that API, it leaves out entities that change all the time: counters,
//! proximity, and sensors with a unit or a `state_class` (their history is a graph, not a list).
//! Attribute-only updates aren't changes.
//!
//! Each entry says what caused it when the activity log knows: the person or token, or the
//! automation or script (`context_*` fields, plus Runewatt's `context_actor`, the activity log's
//! actor as the caller may see it). Share links get no causes, as in the activity log.
//!
//! Bounds: a window of at most [`MAX_SPAN_DAYS`] days, at most [`MAX_IDS`] named entities (or
//! [`MAX_SCANNED`] when none are named), at most [`MAX_POINTS`] history points read and
//! [`MAX_LIMIT`] entries returned (the newest; page back with an earlier `end_time`).

use crate::recorder::{EntityHistory, HistPoint, Recorder};
use chrono::{DateTime, TimeDelta, Utc};
use futures::FutureExt;
use runewatt_api::activity::{ActivityLog, Filter as ActivityFilter};
use runewatt_api::auth::Principal;
use runewatt_api::ext::{EventSink, SubscriptionStarter, WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::{Need, ScopeSet};
use runewatt_core::Runewatt;
use runewatt_core::event::event_types::{CALL_SERVICE, STATE_CHANGED};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// The longest window one request covers.
pub const MAX_SPAN_DAYS: i64 = 31;
/// Entities a request may name.
pub const MAX_IDS: usize = 100;
/// Entities looked at when none are named.
pub const MAX_SCANNED: usize = 5_000;
/// History points read for one request, at most: past it, the rest of the entities aren't read.
pub const MAX_POINTS: usize = 500_000;
/// Entries returned, at most (and by default).
pub const MAX_LIMIT: usize = 5_000;
/// Entities read from the recorder at a time.
const BATCH: usize = 50;
/// Activity entries looked at to say what caused the changes.
const ACTIVITY_SCAN: usize = 5_000;
/// How far apart a state change and its activity entry may be.
const MATCH_MS: i64 = 2_000;

/// What a request asks for.
#[derive(Debug, Clone)]
pub struct Query {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// `None`: every entity the caller can read.
    pub ids: Option<Vec<String>>,
    pub limit: usize,
    /// Whether `end_time` was given (a stream without one runs until unsubscribed).
    pub open_ended: bool,
}

fn time(msg: &Value, key: &str) -> Result<Option<DateTime<Utc>>, WsError> {
    match msg.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => DateTime::parse_from_rfc3339(s)
            .map(|d| Some(d.with_timezone(&Utc)))
            .map_err(|_| WsError::invalid(format!("{key} must be an ISO 8601 date-time"))),
        Some(_) => Err(WsError::invalid(format!("{key} must be an ISO 8601 date-time"))),
    }
}

/// Read and check a request's parameters. Entities the caller can't read are dropped.
pub fn parse(msg: &Value, scopes: &ScopeSet, now: DateTime<Utc>) -> Result<Query, WsError> {
    let start = time(msg, "start_time")?.ok_or_else(|| WsError::invalid("start_time is required"))?;
    let given_end = time(msg, "end_time")?;
    let end = given_end.unwrap_or(now);
    if end <= start {
        return Err(WsError::invalid("end_time must be after start_time"));
    }
    if end - start > TimeDelta::days(MAX_SPAN_DAYS) {
        return Err(WsError::invalid(format!("The window can be at most {MAX_SPAN_DAYS} days")));
    }
    let ids = match msg.get("entity_ids") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(vec![s.clone()]),
        Some(Value::Array(a)) => {
            if a.len() > MAX_IDS {
                return Err(WsError::invalid(format!("At most {MAX_IDS} entity_ids")));
            }
            Some(a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        }
        Some(_) => return Err(WsError::invalid("entity_ids must be a list of entity ids")),
    };
    let ids = ids.map(|ids: Vec<String>| {
        let mut ids: Vec<String> = ids.into_iter().filter(|id| scopes.can_read_entity(id)).collect();
        ids.dedup();
        ids
    });
    let limit = match msg.get("limit") {
        None | Some(Value::Null) => MAX_LIMIT,
        Some(v) => match v.as_u64() {
            Some(n) if (1..=MAX_LIMIT as u64).contains(&n) => n as usize,
            _ => return Err(WsError::invalid(format!("limit must be from 1 to {MAX_LIMIT}"))),
        },
    };
    Ok(Query { start, end, ids, limit, open_ended: given_end.is_none() })
}

/// Entities that change all the time and are left out: counters, proximity, and sensors with
/// a unit or a state class.
pub fn continuous(entity_id: &str, attributes: Option<&Map<String, Value>>) -> bool {
    match entity_id.split('.').next().unwrap_or_default() {
        "counter" | "proximity" => true,
        "sensor" => attributes.is_some_and(|a| {
            a.get("unit_of_measurement").is_some_and(|u| !u.is_null())
                || a.get("state_class").is_some_and(|c| !c.is_null())
        }),
        _ => false,
    }
}

/// One change, before it's written out.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub when: DateTime<Utc>,
    pub entity_id: String,
    pub state: String,
    pub name: Option<String>,
}

fn name_of(attributes: &Map<String, Value>) -> Option<String> {
    attributes.get("friendly_name").and_then(Value::as_str).map(str::to_owned)
}

/// How long something may be gone and come back as it was without an entry: a restart of
/// Runewatt or a plugin, or a device reconnecting, marks everything unavailable for a moment.
const BLIP: TimeDelta = TimeDelta::minutes(5);

fn gone(state: &str) -> bool {
    state == "unavailable" || state == "unknown"
}

/// The changes of state in one entity's history inside `[start, end]`: each point whose state
/// differs from the one before (the window's opening state included). An absence of at most
/// [`BLIP`] that ends in the state it began from is left out, going and coming back alike.
pub fn changes(entity_id: &str, h: &EntityHistory, start: DateTime<Utc>, end: DateTime<Utc>) -> Vec<Change> {
    let mut all: Vec<(Option<&str>, &HistPoint)> = Vec::new();
    let mut prev = h.before.as_ref().map(|b| b.state.as_str());
    for p in &h.points {
        if prev != Some(p.state.as_str()) {
            all.push((prev, p));
        }
        prev = Some(p.state.as_str());
    }
    let mut keep = vec![true; all.len()];
    let mut i = 0;
    while i < all.len() {
        let (before, first) = all[i];
        let mut back = None;
        if let Some(before) = before
            && gone(&first.state)
        {
            for (j, (_, p)) in all.iter().enumerate().skip(i + 1) {
                if p.last_updated - first.last_updated > BLIP {
                    break;
                }
                if p.state == before {
                    back = Some(j);
                    break;
                }
                if !gone(&p.state) {
                    break;
                }
            }
        }
        match back {
            Some(j) => {
                keep[i..=j].fill(false);
                i = j + 1;
            }
            None => i += 1,
        }
    }
    all.into_iter()
        .zip(keep)
        .filter(|((_, p), keep)| *keep && p.last_updated >= start && p.last_updated <= end)
        .map(|((_, p), _)| Change {
            when: p.last_updated,
            entity_id: entity_id.to_owned(),
            state: p.state.clone(),
            name: None,
        })
        .collect()
}

/// The entities to read: those named, or every one the recorder or the state machine knows
/// that the caller can read; continuous ones left out when their current state says so.
fn candidates(q: &Query, recorder: &Recorder, runewatt: &Runewatt, scopes: &ScopeSet) -> Vec<String> {
    let ids = match &q.ids {
        Some(ids) => ids.clone(),
        None => {
            let mut all = recorder.known_entities("");
            all.extend(runewatt.states.all().into_iter().map(|s| s.entity_id.to_string()));
            all.sort();
            all.dedup();
            all.into_iter().filter(|id| scopes.can_read_entity(id)).collect()
        }
    };
    ids.into_iter()
        .filter(|id| !runewatt.states.get_str(id).is_some_and(|s| continuous(id, Some(&s.attributes))))
        .take(MAX_SCANNED)
        .collect()
}

/// The newest `q.limit` changes in the window, oldest first, without causes.
pub fn read(q: &Query, recorder: &Recorder, runewatt: &Runewatt, scopes: &ScopeSet) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    let mut points = 0usize;
    for batch in candidates(q, recorder, runewatt, scopes).chunks(BATCH) {
        if points >= MAX_POINTS {
            break;
        }
        let series = recorder.series(batch, q.start, Some(q.end));
        for id in batch {
            let Some(h) = series.get(id) else { continue };
            points += h.points.len();
            let current = runewatt.states.get_str(id);
            // Gone from the home: its last recorded attributes say what it was.
            let recorded = || h.points.last().or(h.before.as_ref()).map(HistPoint::attributes);
            let attributes = current.as_ref().map(|s| s.attributes.clone()).or_else(recorded);
            if continuous(id, attributes.as_ref()) {
                continue;
            }
            let name = attributes.as_ref().and_then(name_of);
            out.extend(changes(id, h, q.start, q.end).into_iter().map(|c| Change { name: name.clone(), ..c }));
        }
    }
    out.sort_by(|a, b| a.when.cmp(&b.when).then_with(|| a.entity_id.cmp(&b.entity_id)));
    let cut = out.len().saturating_sub(q.limit);
    out.drain(..cut);
    out
}

/// What caused something: an actor as the caller may see it, and the service call behind it.
#[derive(Debug, Clone, Default)]
pub struct Cause {
    pub context_id: Option<String>,
    pub actor: Option<Value>,
    pub domain: Option<String>,
    pub service: Option<String>,
}

/// A change as an entry of the compatible API, with its cause.
pub fn entry(c: &Change, cause: &Cause) -> Value {
    let mut v = Map::new();
    v.insert("when".into(), json!(c.when.timestamp_micros() as f64 / 1e6));
    v.insert("entity_id".into(), json!(c.entity_id));
    v.insert("state".into(), json!(c.state));
    if let Some(n) = &c.name {
        v.insert("name".into(), json!(n));
    }
    if let Some(id) = &cause.context_id {
        v.insert("context_id".into(), json!(id));
    }
    if let Some(a) = &cause.actor {
        if let Some(u) = a.get("user_id").and_then(Value::as_str).filter(|u| !u.is_empty()) {
            v.insert("context_user_id".into(), json!(u));
        }
        let kind = a.get("token_kind").and_then(Value::as_str).unwrap_or_default();
        let name = a.get("token_name").and_then(Value::as_str);
        match kind {
            "automation" => {
                v.insert("context_event_type".into(), json!("automation_triggered"));
                v.insert("context_domain".into(), json!("automation"));
                v.insert("context_name".into(), json!(name));
            }
            "script" => {
                v.insert("context_event_type".into(), json!("script_started"));
                v.insert("context_domain".into(), json!("script"));
                v.insert("context_name".into(), json!(name));
            }
            _ => {}
        }
        v.insert("context_actor".into(), a.clone());
    }
    if !v.contains_key("context_domain")
        && let (Some(d), Some(s)) = (&cause.domain, &cause.service)
    {
        v.insert("context_event_type".into(), json!("call_service"));
        v.insert("context_domain".into(), json!(d));
        v.insert("context_service".into(), json!(s));
    }
    Value::Object(v)
}

/// Causes for `list` from activity entries (newest first, as [`ActivityLog::list`] gives them):
/// each change takes the `state_changed` entry for the same entity and state nearest in time
/// (within two seconds), and the service call with that entry's context.
pub fn causes(list: &[Change], activity: &[Value]) -> Vec<Cause> {
    let mut calls: HashMap<&str, (&str, &str)> = HashMap::new();
    let mut seen: HashMap<(&str, &str), Vec<(i64, &Value)>> = HashMap::new();
    for a in activity {
        let s = |k: &str| a.get(k).and_then(Value::as_str);
        let Some(ctx) = s("context_id") else { continue };
        let Some(at) = s("time").and_then(|t| DateTime::parse_from_rfc3339(t).ok()) else { continue };
        match s("kind") {
            Some("service_call") => {
                if let (Some(d), Some(sv)) = (s("domain"), s("service")) {
                    calls.entry(ctx).or_insert((d, sv));
                }
            }
            Some("state_changed") => {
                if let (Some(e), Some(to)) = (s("entity_id"), s("to")) {
                    seen.entry((e, to)).or_default().push((at.timestamp_millis(), a));
                }
            }
            _ => {}
        }
    }
    list.iter()
        .map(|c| {
            let at = c.when.timestamp_millis();
            let Some(hit) = seen
                .get(&(c.entity_id.as_str(), c.state.as_str()))
                .and_then(|v| v.iter().filter(|(t, _)| (t - at).abs() < MATCH_MS).min_by_key(|(t, _)| (t - at).abs()))
            else {
                return Cause::default();
            };
            let ctx = hit.1.get("context_id").and_then(Value::as_str).map(str::to_owned);
            let call = ctx.as_deref().and_then(|c| calls.get(c));
            Cause {
                actor: hit.1.get("actor").cloned(),
                domain: call.map(|c| c.0.to_owned()),
                service: call.map(|c| c.1.to_owned()),
                context_id: ctx,
            }
        })
        .collect()
}

/// The entries for `q`, with their causes, oldest first. Blocking: reads the disk.
pub fn events(
    q: &Query,
    recorder: &Recorder,
    runewatt: &Runewatt,
    activity: &ActivityLog,
    viewer: &Principal,
) -> Vec<Value> {
    let list = read(q, recorder, runewatt, &viewer.scopes);
    if list.is_empty() {
        return Vec::new();
    }
    let one = match &q.ids {
        Some(ids) if ids.len() == 1 => Some(ids[0].clone()),
        _ => None,
    };
    let filter = ActivityFilter {
        entity_id: one,
        since: Some(q.start - TimeDelta::seconds(2)),
        before: Some(q.end + TimeDelta::seconds(2)),
        limit: ACTIVITY_SCAN,
        ..Default::default()
    };
    let found = activity.list(viewer, &filter);
    let why = causes(&list, &found);
    list.iter().zip(why.iter()).map(|(c, w)| entry(c, w)).collect()
}

fn params() -> Value {
    json!({"type": "object", "required": ["start_time"], "properties": {
        "start_time": {"type": "string", "format": "date-time"},
        "end_time": {"type": "string", "format": "date-time", "description": "Default now; for the stream, none means until unsubscribed"},
        "entity_ids": {"type": "array", "items": {"type": "string"}, "maxItems": MAX_IDS, "description": "Default every entity the token can read"},
        "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "description": "The newest entries kept (default and most 5000)"}
    }})
}

fn entry_schema() -> Value {
    json!({"type": "object", "required": ["when", "entity_id", "state"], "properties": {
        "when": {"type": "number", "description": "Epoch seconds"},
        "entity_id": {"type": "string"}, "state": {"type": "string"}, "name": {"type": "string"},
        "context_id": {"type": "string"}, "context_user_id": {"type": "string"},
        "context_event_type": {"type": "string"}, "context_domain": {"type": "string"},
        "context_service": {"type": "string"}, "context_name": {"type": "string"},
        "context_actor": {"type": "object", "description": "Who or what made the change, as the activity log shows it"}
    }})
}

/// `logbook/get_events` and `logbook/event_stream`.
pub struct LogbookExt {
    pub recorder: Arc<Recorder>,
    pub runewatt: Runewatt,
}

/// What follows from a live `state_changed` event for a stream, if it's an entry.
fn live_change(ev: &runewatt_core::event::Event, q: &Query, scopes: &ScopeSet) -> Option<Change> {
    let d = &ev.data;
    let entity_id = d.get("entity_id")?.as_str()?;
    let new = d.get("new_state")?;
    let state = new.get("state")?.as_str()?;
    if d.get("old_state").and_then(|o| o.get("state")).and_then(Value::as_str) == Some(state) {
        return None;
    }
    if q.ids.as_ref().is_some_and(|ids| !ids.iter().any(|i| i == entity_id)) || !scopes.can_read_entity(entity_id) {
        return None;
    }
    let attributes = new.get("attributes").and_then(Value::as_object);
    if continuous(entity_id, attributes) {
        return None;
    }
    Some(Change {
        when: ev.time_fired,
        entity_id: entity_id.to_owned(),
        state: state.to_owned(),
        name: attributes.and_then(name_of),
    })
}

/// Recent service calls by context, for the causes of live changes.
#[derive(Default)]
struct RecentCalls {
    order: VecDeque<String>,
    by_context: HashMap<String, (String, String)>,
}

impl RecentCalls {
    const KEEP: usize = 256;
    /// Keep a call, when the viewer may see it: as in the activity log, every entity it
    /// targets must be readable.
    fn note(&mut self, ev: &runewatt_core::event::Event, scopes: &ScopeSet) {
        let s = |k: &str| ev.data.get(k).and_then(Value::as_str).map(str::to_owned);
        let (Some(d), Some(sv)) = (s("domain"), s("service")) else { return };
        let targets: Vec<&str> = match ev.data.get("service_data").and_then(|d| d.get("entity_id")) {
            Some(Value::String(id)) => vec![id.as_str()],
            Some(Value::Array(ids)) => ids.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        let allowed = if targets.is_empty() {
            scopes.can_call(&d, &sv)
        } else {
            targets.iter().all(|id| scopes.can_read_entity(id))
        };
        if !allowed {
            return;
        }
        if self.by_context.insert(ev.context.id.clone(), (d, sv)).is_none() {
            self.order.push_back(ev.context.id.clone());
            while self.order.len() > Self::KEEP {
                if let Some(old) = self.order.pop_front() {
                    self.by_context.remove(&old);
                }
            }
        }
    }
}

impl WsExtension for LogbookExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "logbook/get_events",
                Need::HistoryRead,
                "Changes of state in a window, oldest first, with what caused them (entities that change all the time are left out)",
            )
            .params(params())
            .result(json!({"type": "array", "items": entry_schema()})),
            WsCommandSpec::new(
                "logbook/event_stream",
                Need::HistoryRead,
                "The logbook from start_time, then each new entry as it happens until end_time",
            )
            .params(params())
            .result(json!({"type": "object", "properties": {
                "events": {"type": "array", "items": entry_schema()},
                "start_time": {"type": "number"}, "end_time": {"type": "number"}
            }}))
            .subscription(),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty != "logbook/get_events" {
            return None;
        }
        let recorder = self.recorder.clone();
        let runewatt = self.runewatt.clone();
        Some(
            async move {
                let q = parse(&req.msg, &req.scopes, Utc::now())?;
                let (activity, viewer) = (req.activity.clone(), req.principal.clone());
                let list = tokio::task::spawn_blocking(move || events(&q, &recorder, &runewatt, &activity, &viewer))
                    .await
                    .map_err(|_| WsError::new("unknown_error", "The logbook could not be read"))?;
                Ok(Value::Array(list))
            }
            .boxed(),
        )
    }

    fn subscribe(&self, ty: &str, req: &WsRequest) -> Option<Result<SubscriptionStarter, WsError>> {
        if ty != "logbook/event_stream" {
            return None;
        }
        let q = match parse(&req.msg, &req.scopes, Utc::now()) {
            Ok(q) => q,
            Err(e) => return Some(Err(e)),
        };
        let recorder = self.recorder.clone();
        let runewatt = self.runewatt.clone();
        let activity = req.activity.clone();
        let viewer = req.principal.clone();
        Some(Ok(Box::new(move |sink: EventSink| {
            // Subscribe before reading history, so nothing falls between the two.
            let mut changes = runewatt.bus.subscribe(Some(STATE_CHANGED));
            let mut calls_sub = runewatt.bus.subscribe(Some(CALL_SERVICE));
            tokio::spawn(async move {
                let past = {
                    let (q, recorder, runewatt, activity, viewer) =
                        (q.clone(), recorder.clone(), runewatt.clone(), activity.clone(), viewer.clone());
                    tokio::task::spawn_blocking(move || events(&q, &recorder, &runewatt, &activity, &viewer))
                        .await
                        .unwrap_or_default()
                };
                let secs = |t: DateTime<Utc>| t.timestamp_micros() as f64 / 1e6;
                if !sink(json!({"events": past, "start_time": secs(q.start), "end_time": secs(q.end)})) {
                    return;
                }
                // A window that's over has nothing more to send.
                let until = if q.open_ended { None } else { Some(q.end) };
                if until.is_some_and(|u| u <= Utc::now()) {
                    return;
                }
                let share = viewer.scopes.is_share();
                let mut recent = RecentCalls::default();
                loop {
                    let left = until.map(|u| (u - Utc::now()).to_std().unwrap_or_default());
                    let ended = async {
                        match left {
                            Some(d) => tokio::time::sleep(d).await,
                            None => std::future::pending::<()>().await,
                        }
                    };
                    tokio::select! {
                        _ = ended => return,
                        ev = calls_sub.recv() => match ev {
                            Some(ev) => recent.note(&ev, &viewer.scopes),
                            None => return,
                        },
                        ev = changes.recv() => {
                            let Some(ev) = ev else { return };
                            let Some(c) = live_change(&ev, &q, &viewer.scopes) else { continue };
                            // The call behind a change is published first, but on its own channel,
                            // and `select!` takes whichever is ready: note every call already
                            // queued, so the change isn't shown before its cause is known.
                            while let Some(call) = calls_sub.try_recv() {
                                recent.note(&call, &viewer.scopes);
                            }
                            let mut cause = Cause::default();
                            if !share {
                                let ctx = &ev.context;
                                let actor = activity
                                    .actor_of(&ctx.id)
                                    .or_else(|| ctx.parent_id.as_deref().and_then(|p| activity.actor_of(p)));
                                if let Some(a) = actor {
                                    cause.actor = Some(a.json_for(&viewer));
                                    cause.context_id = Some(ctx.id.clone());
                                }
                                let call = recent
                                    .by_context
                                    .get(&ctx.id)
                                    .or_else(|| ctx.parent_id.as_ref().and_then(|p| recent.by_context.get(p)));
                                if let Some((d, s)) = call {
                                    cause.domain = Some(d.clone());
                                    cause.service = Some(s.clone());
                                    cause.context_id = Some(ctx.id.clone());
                                }
                            }
                            if !sink(json!({"events": [entry(&c, &cause)]})) {
                                return;
                            }
                        }
                    }
                }
            })
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn point(state: &str, t: &str) -> HistPoint {
        HistPoint { state: state.into(), attributes: Arc::from("{}"), last_updated: at(t) }
    }

    #[test]
    fn requests_are_bounded() {
        let scopes = ScopeSet::admin();
        let now = at("2026-12-14T12:00:00Z");
        let q = parse(&json!({"start_time": "2026-12-14T00:00:00Z"}), &scopes, now).unwrap();
        assert_eq!(q.end, now);
        assert!(q.open_ended && q.ids.is_none());
        assert_eq!(q.limit, MAX_LIMIT);
        let q = parse(
            &json!({"start_time": "2026-12-14T00:00:00Z", "end_time": "2026-12-14T06:00:00Z", "entity_ids": "light.a", "limit": 10}),
            &scopes,
            now,
        )
        .unwrap();
        assert_eq!(q.ids, Some(vec!["light.a".to_owned()]));
        assert!(!q.open_ended);
        assert_eq!(q.limit, 10);
        for bad in [
            json!({}),
            json!({"start_time": "yesterday"}),
            json!({"start_time": "2026-12-14T06:00:00Z", "end_time": "2026-12-14T00:00:00Z"}),
            json!({"start_time": "2026-10-01T00:00:00Z"}),
            json!({"start_time": "2026-12-14T00:00:00Z", "limit": 0}),
            json!({"start_time": "2026-12-14T00:00:00Z", "limit": 5001}),
            json!({"start_time": "2026-12-14T00:00:00Z", "entity_ids": 3}),
            json!({"start_time": "2026-12-14T00:00:00Z", "entity_ids": (0..101).map(|i| format!("light.l{i}")).collect::<Vec<_>>()}),
        ] {
            assert!(parse(&bad, &scopes, now).is_err(), "{bad}");
        }
    }

    #[test]
    fn continuous_entities_are_left_out() {
        let attrs = |v: Value| v.as_object().cloned().unwrap();
        assert!(continuous("sensor.t", Some(&attrs(json!({"unit_of_measurement": "°C"})))));
        assert!(continuous("sensor.e", Some(&attrs(json!({"state_class": "total"})))));
        assert!(!continuous("sensor.mode", Some(&attrs(json!({"friendly_name": "Mode"})))));
        assert!(!continuous("sensor.unknown", None));
        assert!(continuous("counter.visits", None));
        assert!(!continuous("binary_sensor.door", Some(&attrs(json!({"unit_of_measurement": "x"})))));
    }

    #[test]
    fn only_changes_of_state_in_the_window_count() {
        let h = EntityHistory {
            before: Some(point("off", "2026-12-14T00:00:00Z")),
            points: vec![
                point("off", "2026-12-14T01:00:00Z"),
                point("on", "2026-12-14T02:00:00Z"),
                point("on", "2026-12-14T02:30:00Z"),
                point("off", "2026-12-14T03:00:00Z"),
                point("on", "2026-12-14T09:00:00Z"),
            ],
        };
        let got = changes("light.a", &h, at("2026-12-14T00:00:00Z"), at("2026-12-14T06:00:00Z"));
        let said: Vec<(&str, DateTime<Utc>)> = got.iter().map(|c| (c.state.as_str(), c.when)).collect();
        assert_eq!(said, vec![("on", at("2026-12-14T02:00:00Z")), ("off", at("2026-12-14T03:00:00Z"))]);
        // With nothing before, the first state is an entry.
        let fresh = EntityHistory { before: None, points: vec![point("off", "2026-12-14T01:00:00Z")] };
        assert_eq!(changes("light.a", &fresh, at("2026-12-14T00:00:00Z"), at("2026-12-14T06:00:00Z")).len(), 1);
    }

    #[test]
    fn a_restart_is_not_news_but_a_real_outage_is() {
        let said = |h: &EntityHistory| -> Vec<String> {
            changes("binary_sensor.a", h, at("2026-12-14T00:00:00Z"), at("2026-12-14T23:00:00Z"))
                .into_iter()
                .map(|c| c.state)
                .collect()
        };
        // Gone for a restart and back as it was: nothing.
        let restart = EntityHistory {
            before: Some(point("off", "2026-12-14T00:00:00Z")),
            points: vec![
                point("unavailable", "2026-12-14T01:00:00Z"),
                point("unknown", "2026-12-14T01:00:20Z"),
                point("off", "2026-12-14T01:00:40Z"),
                point("on", "2026-12-14T02:00:00Z"),
            ],
        };
        assert_eq!(said(&restart), ["on"]);
        // Never known, and still not known after the restart: nothing either.
        let unknown = EntityHistory {
            before: Some(point("unknown", "2026-12-14T00:00:00Z")),
            points: vec![point("unavailable", "2026-12-14T01:00:00Z"), point("unknown", "2026-12-14T01:00:30Z")],
        };
        assert!(said(&unknown).is_empty());
        // Back in another state, or after a long time: both entries stay.
        let other = EntityHistory {
            before: Some(point("off", "2026-12-14T00:00:00Z")),
            points: vec![point("unavailable", "2026-12-14T01:00:00Z"), point("on", "2026-12-14T01:00:40Z")],
        };
        assert_eq!(said(&other), ["unavailable", "on"]);
        let long = EntityHistory {
            before: Some(point("off", "2026-12-14T00:00:00Z")),
            points: vec![point("unavailable", "2026-12-14T01:00:00Z"), point("off", "2026-12-14T03:00:00Z")],
        };
        assert_eq!(said(&long), ["unavailable", "off"]);
    }

    #[test]
    fn causes_come_from_the_nearest_matching_activity() {
        let c = |id: &str, s: &str, t: &str| Change { when: at(t), entity_id: id.into(), state: s.into(), name: None };
        let list = vec![
            c("light.kitchen", "off", "2026-12-14T10:00:00.500Z"),
            c("light.kitchen", "on", "2026-12-14T11:00:00Z"),
            c("lock.front", "unlocked", "2026-12-14T12:00:00Z"),
        ];
        let activity = vec![
            json!({"kind": "state_changed", "time": "2026-12-14T12:00:00.200Z", "context_id": "c3", "entity_id": "lock.front", "to": "unlocked",
                   "actor": {"user_name": "Sam", "user_id": "u1", "token_kind": "user", "via": "websocket"}}),
            json!({"kind": "service_call", "time": "2026-12-14T12:00:00.100Z", "context_id": "c3", "domain": "lock", "service": "unlock"}),
            json!({"kind": "state_changed", "time": "2026-12-14T10:00:00.700Z", "context_id": "c1", "entity_id": "light.kitchen", "to": "off",
                   "actor": {"user_name": "Sam", "token_kind": "automation", "via": "automation", "token_name": "Kitchen motion", "token_id": "automation.k"}}),
            // Too far from the 11:00 change to be its cause.
            json!({"kind": "state_changed", "time": "2026-12-14T11:00:05Z", "context_id": "c2", "entity_id": "light.kitchen", "to": "on",
                   "actor": {"user_name": "Sam", "token_kind": "user", "via": "rest"}}),
        ];
        let why = causes(&list, &activity);
        let off = entry(&list[0], &why[0]);
        assert_eq!(off["context_event_type"], "automation_triggered");
        assert_eq!(off["context_name"], "Kitchen motion");
        assert_eq!(off["context_actor"]["token_id"], "automation.k");
        assert!(entry(&list[1], &why[1]).get("context_actor").is_none());
        let unlock = entry(&list[2], &why[2]);
        assert_eq!(unlock["context_user_id"], "u1");
        assert_eq!(unlock["context_domain"], "lock");
        assert_eq!(unlock["context_service"], "unlock");
        assert_eq!(unlock["context_id"], "c3");
        assert_eq!(unlock["when"], json!(at("2026-12-14T12:00:00Z").timestamp() as f64));
    }

    #[test]
    fn reading_keeps_the_newest_and_skips_sensors_with_units() {
        let runewatt = Runewatt::new_in_memory();
        let recorder = Recorder::default();
        let now = Utc::now();
        let record = |id: &str, s: &str, attrs: Value, ago: i64| {
            let at = now - TimeDelta::minutes(ago);
            recorder.record(&runewatt_core::State {
                entity_id: runewatt_core::EntityId::new(id).unwrap(),
                state: s.into(),
                attributes: attrs.as_object().cloned().unwrap(),
                last_changed: at,
                last_reported: at,
                last_updated: at,
                context: runewatt_core::Context::new(),
            });
        };
        let lamp = || json!({"friendly_name": "Lamp"});
        record("light.a", "off", lamp(), 30);
        record("light.a", "on", lamp(), 20);
        record("light.a", "off", lamp(), 10);
        record("sensor.t", "20", json!({"unit_of_measurement": "°C"}), 20);
        record("sensor.t", "21", json!({"unit_of_measurement": "°C"}), 10);
        let q = Query { start: now - TimeDelta::hours(1), end: now, ids: None, limit: 2, open_ended: false };
        let got = read(&q, &recorder, &runewatt, &ScopeSet::admin());
        assert_eq!(got.iter().map(|c| c.state.as_str()).collect::<Vec<_>>(), vec!["on", "off"]);
        assert!(got.iter().all(|c| c.entity_id == "light.a" && c.name.as_deref() == Some("Lamp")));
        // Named, a sensor with a unit is still left out.
        let q = Query { ids: Some(vec!["sensor.t".into()]), limit: 10, ..q };
        assert!(read(&q, &recorder, &runewatt, &ScopeSet::admin()).is_empty());
    }
}
