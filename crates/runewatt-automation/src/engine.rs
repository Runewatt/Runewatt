//! The engine: follows the bus and the clock, starts runs according to each automation's mode,
//! runs actions, keeps traces, and does dry runs.
//!
//! One task follows the event bus (state, numeric_state, event and template triggers, and
//! canceling `for` timers), one ticks every second (time, time_pattern and sun triggers,
//! templates that use the time, and `for` timers that ran out). Webhooks arrive through
//! [`Engine::webhook`]. Each run is its own task, so a `delay` never holds anything up;
//! restarting, turning off, changing or deleting an automation aborts its runs.
//!
//! Templates render with the run's variables (`trigger`, `this`, `repeat`, `wait` and the
//! automation's own `variables`) and read only what the automation may ([`Hooks::can_read`]).

use crate::eval::{self, World};
use crate::model::{Action, ActionKind, Automation, CalendarEdge, Condition, Mode, Repeat, ServiceAction, TriggerKind};
use crate::sun;
use crate::template::{CanRead, Reader, Renderer, Seen, has_template};
use crate::trace::{MAX_TRACES, Outcome, Sink, Step, Trace};
use crate::triggers::{self, Change, TriggerInfo};
use chrono::{DateTime, Duration as Cd, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use futures::future::BoxFuture;
use parking_lot::Mutex;
use runewatt_core::{Context, EntityId, Event, Runewatt, SetStateOptions, State};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Weak};
use tokio::task::JoinHandle;

/// How deep automations may set each other off (A's change triggers B, whose change triggers
/// C, …) before a run is refused.
pub const MAX_CHAIN: u32 = 10;
/// Actions one run may execute (all iterations of every `repeat` included).
pub const MAX_RUN_STEPS: usize = 100_000;
const MAX_KNOWN_CONTEXTS: usize = 4096;

/// What the engine asks the server.
pub trait Hooks: Send + Sync + 'static {
    /// May this automation make this call? `data` has the target merged in.
    fn check_call(
        &self,
        _automation_id: &str,
        _domain: &str,
        _service: &str,
        _data: &Map<String, Value>,
    ) -> Result<(), String> {
        Ok(())
    }
    /// May this automation fire this event?
    fn check_fire(&self, _automation_id: &str, _event_type: &str) -> Result<(), String> {
        Ok(())
    }
    /// May this automation's templates read this entity?
    fn can_read(&self, _automation_id: &str, _entity_id: &str) -> bool {
        true
    }
    /// May its templates know every area, floor, label and device, not only those the entities
    /// it reads are in, on or have?
    fn sees_registry(&self, _automation_id: &str) -> bool {
        true
    }
    /// The context every change a run makes carries. `parent` is the triggering event's context.
    fn run_context(&self, _automation: &Automation, parent: Option<&Context>) -> Context {
        Context { parent_id: parent.map(|p| p.id.clone()), ..Context::new() }
    }
    /// A real run ended (finished, failed, stopped by a condition, aborted or refused). Called
    /// with the trace locked, sometimes with the engine locked too: don't call back into it.
    fn trace_finished(&self, _trace: &Trace) {}
    /// A run passed its conditions and is about to start (or be turned away by its mode), with
    /// its `trigger` variable and context. Don't call back into the engine.
    fn run_started(&self, _automation_id: &str, _trigger: &Value, _context: &Context) {}
}

/// Hooks that allow everything (tests, embedding).
pub struct AllowAll;
impl Hooks for AllowAll {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    NotFound,
    /// The mode said no (`single` already running, `queued`/`parallel` full).
    Skipped(String),
    /// Loop protection, or a webhook call the trigger doesn't accept.
    Refused(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::NotFound => f.write_str("no such automation"),
            EngineError::Skipped(m) | EngineError::Refused(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for EngineError {}

/// What a dry run pretends happened.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DryTrigger {
    /// Which trigger fired (default: the first; none = started by hand).
    pub index: Option<usize>,
    pub entity_id: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    /// Event data, or a webhook's JSON body.
    pub event_data: Option<Value>,
    #[serde(default)]
    pub skip_conditions: bool,
}

/// A state to pretend an entity has, for a dry run.
#[derive(Debug, Clone, Deserialize)]
pub struct Override {
    pub state: String,
    #[serde(default)]
    pub attributes: Option<Map<String, Value>>,
    /// How long ago it changed to this state (for conditions with `for`). Default: just now.
    #[serde(default)]
    pub changed_seconds_ago: Option<f64>,
}

/// A sentence that matched: the automation's id, the automation, its trigger's index, and the
/// trigger's slots.
type SentenceMatch = (String, Arc<Automation>, usize, Map<String, Value>);

/// An HTTP request to a webhook.
#[derive(Debug, Clone, Default)]
pub struct WebhookCall {
    pub method: String,
    /// The body parsed as JSON (`trigger.json`), or null.
    pub json: Value,
    /// The body parsed as a form (`trigger.data`), or null.
    pub data: Value,
    /// Query parameters (`trigger.query`).
    pub query: Map<String, Value>,
    /// The request came from the local network.
    pub local: bool,
}

/// Where a simulated run reads from (dry runs and replays).
pub struct Sim {
    /// States to pretend entities have.
    pub states: HashMap<String, Arc<State>>,
    /// Only `states` exist (a replay of history); otherwise they sit on top of the live house.
    pub isolated: bool,
    pub now: DateTime<Utc>,
    pub can_read: CanRead,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Status {
    pub id: String,
    pub alias: String,
    pub enabled: bool,
    pub mode: &'static str,
    pub running: usize,
    pub queued: usize,
    /// `for` timers waiting to run out.
    pub waiting: usize,
    pub last_triggered: Option<DateTime<Utc>>,
}

struct Pending {
    index: usize,
    entity_id: String,
    value: Option<String>,
    deadline: DateTime<Utc>,
    info: TriggerInfo,
}

struct Running {
    run_id: String,
    handle: JoinHandle<()>,
    trace: Arc<Mutex<Trace>>,
}

/// A template trigger's last result and what it read.
#[derive(Default)]
struct TplState {
    last: bool,
    seen: Seen,
    /// The minute it was last rendered in (templates using the time render once a minute).
    minute: i64,
}

struct Slot {
    auto: Arc<Automation>,
    enabled: bool,
    pending: Vec<Pending>,
    running: Vec<Running>,
    queue: VecDeque<Run>,
    last_triggered: Option<DateTime<Utc>>,
    traces: VecDeque<Arc<Mutex<Trace>>>,
    templates: HashMap<usize, TplState>,
}

impl Slot {
    fn abort_all(&mut self, why: &str) {
        for r in self.running.drain(..) {
            r.handle.abort();
            r.trace.lock().finish(Outcome::Aborted, Some(why.to_owned()));
        }
        for q in self.queue.drain(..) {
            q.trace.lock().finish(Outcome::Aborted, Some(why.to_owned()));
        }
        self.pending.clear();
    }

    fn keep(&mut self, t: Arc<Mutex<Trace>>) {
        self.traces.push_front(t);
        self.traces.truncate(MAX_TRACES);
    }
}

#[derive(Default)]
struct Inner {
    mqtt_topics: std::collections::BTreeMap<String, u8>,
    slots: HashMap<String, Slot>,
    last_tick: Option<DateTime<Utc>>,
    /// Run context id → how many automations deep it is.
    depths: HashMap<String, u32>,
    depth_order: VecDeque<String>,
    /// Each watched calendar's attributes at the last tick, so an event that ends just as the
    /// calendar moves on to the next one still fires its `end` trigger.
    calendars: HashMap<String, Map<String, Value>>,
    /// Each watched calendar's coming events, from `calendar.get_events` (see [`Upcoming`]).
    upcoming: HashMap<String, Upcoming>,
    /// Calendars being asked for their events right now.
    fetching: HashSet<String>,
    /// When the clock task next looks, as it last planned (see [`Engine::arm`]); `None` when it
    /// waits for something to change, or hasn't planned yet.
    wake_at: Option<DateTime<Utc>>,
}

impl Inner {
    fn depth_of(&self, ctx: &Context) -> Option<u32> {
        self.depths.get(&ctx.id).or_else(|| ctx.parent_id.as_ref().and_then(|p| self.depths.get(p))).copied()
    }

    fn remember_depth(&mut self, id: String, d: u32) {
        if self.depths.insert(id.clone(), d).is_none() {
            self.depth_order.push_back(id);
        }
        while self.depth_order.len() > MAX_KNOWN_CONTEXTS {
            if let Some(old) = self.depth_order.pop_front() {
                self.depths.remove(&old);
            }
        }
    }
}

pub struct Engine {
    runewatt: Runewatt,
    hooks: Arc<dyn Hooks>,
    inner: Mutex<Inner>,
    /// Set when the caller drives the clock ([`Engine::tick_at`]); `None` = real time.
    manual_now: Mutex<Option<DateTime<Utc>>>,
    me: Weak<Engine>,
    /// What it runs: `automation` or `script` (the domain of the entities it publishes).
    domain: &'static str,
    /// Whether each one shows as an `automation.<id>` or `script.<id>` entity.
    listed: bool,
    /// Woken whenever runs end, for [`Engine::wait`].
    ended: tokio::sync::Notify,
    /// Wakes the clock task early, when something falls due before it planned to look.
    ticker: Arc<Ticker>,
    /// The wall clock [`Engine::start`] follows; tests drive one from Tokio's paused clock.
    clock: std::sync::OnceLock<Clock>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        // The clock task may be waiting with no deadline: let it see the engine is gone.
        self.ticker.notify.notify_one();
    }
}

/// A wall clock.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// What the clock task waits on.
#[derive(Default)]
struct Ticker {
    notify: tokio::sync::Notify,
    /// How many times the clock task has looked at the clock.
    looks: std::sync::atomic::AtomicU64,
}

/// While a time, time_pattern or sun trigger, or a template that reads the time, is on, the
/// clock task looks at least this often even when nothing is due sooner, so a clock that is set
/// (by NTP, on a machine with no clock of its own) is noticed within the drift it allows anyway
/// ([`ClockWatch::SLACK`]).
const CLOCK_LOOK: Cd = Cd::seconds(30);

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").field("automations", &self.inner.lock().slots.len()).finish()
    }
}

enum End {
    Stopped(Outcome, Option<String>),
}

type Flow = Result<(), End>;

fn end(outcome: Outcome, msg: impl Into<String>) -> End {
    End::Stopped(outcome, Some(msg.into()))
}

/// One run of an automation (real or simulated).
struct Run {
    auto_id: String,
    ctx: Context,
    trace: Arc<Mutex<Trace>>,
    dry: bool,
    steps: usize,
    overrides: HashMap<String, Arc<State>>,
    /// Only `overrides` exist (replays).
    isolated: bool,
    /// Simulated time (dry runs, replays); `None` = the engine's clock.
    now: Option<DateTime<Utc>>,
    trigger_id: Option<String>,
    vars: Map<String, Value>,
    can_read: CanRead,
}

impl Run {
    fn push(&self, s: Step) {
        self.trace.lock().push(s);
    }

    /// A copy for one branch of a `parallel` (same trace; its variables stay its own).
    fn fork(&self) -> Run {
        Run {
            auto_id: self.auto_id.clone(),
            ctx: self.ctx.clone(),
            trace: self.trace.clone(),
            dry: self.dry,
            steps: self.steps,
            overrides: self.overrides.clone(),
            isolated: self.isolated,
            now: self.now,
            trigger_id: self.trigger_id.clone(),
            vars: self.vars.clone(),
            can_read: self.can_read.clone(),
        }
    }
}

/// Record a failed step; carry on only with `continue_on_error`.
fn fail(run: &Run, a: &Action, step: Step, msg: String) -> Flow {
    run.push(step.failed(msg.clone()));
    if a.continue_on_error { Ok(()) } else { Err(end(Outcome::Error, msg)) }
}

fn map_has_template(m: &Map<String, Value>) -> bool {
    m.values().any(has_template)
}

fn local_at(tz: &Tz, day: NaiveDate, t: NaiveTime) -> Option<DateTime<Utc>> {
    tz.from_local_datetime(&day.and_time(t)).earliest().map(|x| x.with_timezone(&Utc))
}

impl Engine {
    pub fn new(runewatt: Runewatt, hooks: Arc<dyn Hooks>) -> Arc<Self> {
        Self::with_domain(runewatt, hooks, "automation", true)
    }

    /// An engine for automations no one sees: no `automation.<id>` entities.
    pub fn new_unlisted(runewatt: Runewatt, hooks: Arc<dyn Hooks>) -> Arc<Self> {
        Self::with_domain(runewatt, hooks, "automation", false)
    }

    /// An engine for scripts no one sees: no `script.<id>` entities.
    pub fn new_unlisted_scripts(runewatt: Runewatt, hooks: Arc<dyn Hooks>) -> Arc<Self> {
        Self::with_domain(runewatt, hooks, "script", false)
    }

    /// An engine for scripts: what it holds has no triggers, publishes `script.<id>` (on while
    /// running), and is started with [`Engine::run_with`].
    pub fn new_scripts(runewatt: Runewatt, hooks: Arc<dyn Hooks>) -> Arc<Self> {
        Self::with_domain(runewatt, hooks, "script", true)
    }

    fn with_domain(runewatt: Runewatt, hooks: Arc<dyn Hooks>, domain: &'static str, listed: bool) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            runewatt,
            hooks,
            inner: Mutex::new(Inner::default()),
            manual_now: Mutex::new(None),
            me: me.clone(),
            domain,
            listed,
            ended: tokio::sync::Notify::new(),
            ticker: Arc::default(),
            clock: std::sync::OnceLock::new(),
        })
    }

    /// `automation` or `script`.
    pub fn domain(&self) -> &'static str {
        self.domain
    }

    fn entity(&self, id: &str) -> String {
        format!("{}.{id}", self.domain)
    }

    fn arc(&self) -> Arc<Self> {
        self.me.upgrade().expect("engine is alive while its methods run")
    }

    pub fn runewatt(&self) -> &Runewatt {
        &self.runewatt
    }

    /// Follow the bus and the clock. Needs a Tokio runtime.
    pub fn start(self: &Arc<Self>) {
        self.start_with_clock(Arc::new(runewatt_core::time::now));
    }

    /// [`Engine::start`], following `clock` instead of the system's (tests: one that moves
    /// with Tokio's paused clock).
    ///
    /// The clock task sleeps until the next thing falls due (see [`Engine::arm`]), or until
    /// something changes what that is: a `for` timer starting, an automation added or turned
    /// on, a template starting to read the time, the home's location or time zone changing.
    #[doc(hidden)]
    pub fn start_with_clock(self: &Arc<Self>, clock: Clock) {
        let _ = self.clock.set(clock.clone());
        self.follow_bus();
        let weak = Arc::downgrade(self);
        let ticker = self.ticker.clone();
        // Tokio's clock is the monotonic one (and moves with a paused clock in tests).
        let mono = || tokio::time::Instant::now().into_std();
        tokio::spawn(async move {
            let mut watch = ClockWatch::new(clock(), mono());
            loop {
                let wait = {
                    let Some(e) = weak.upgrade() else { break };
                    ticker.looks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let now = clock();
                    if let Some(jump) = watch.observe(now, mono()) {
                        e.clock_jumped(jump);
                    }
                    e.tick_at(now);
                    let now = clock();
                    e.arm(now).map(|due| (due - now).to_std().unwrap_or_default())
                };
                match wait {
                    Some(d) => drop(tokio::time::timeout(d, ticker.notify.notified()).await),
                    None => ticker.notify.notified().await,
                }
            }
        });
    }

    /// How many times the clock task has looked at the clock since [`Engine::start`].
    #[doc(hidden)]
    pub fn clock_looks(&self) -> u64 {
        self.ticker.looks.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// `entity_id`'s state, if automation `id` may read it (time triggers that take their
    /// moment from an entity).
    fn readable(&self, id: &str, entity_id: &str) -> Option<Arc<State>> {
        self.hooks.can_read(id, entity_id).then(|| self.runewatt.states.get_str(entity_id)).flatten()
    }

    /// Wake the clock task to plan again (automations changed, the home's place did, or an
    /// entity a time trigger takes its moment from).
    fn replan(&self) {
        self.ticker.notify.notify_one();
    }

    /// Something now falls due at `at`: wake the clock task if it planned to look later.
    fn due_at(&self, inner: &Inner, at: DateTime<Utc>) {
        if inner.wake_at.is_none_or(|w| at < w) {
            self.replan();
        }
    }

    /// Plan the clock task's next look after `now`: the soonest `for` timer, minute turn for a
    /// template that reads the time, or time, time_pattern or sun trigger, and at most
    /// [`CLOCK_LOOK`] ahead while any of those is on. While a calendar trigger is on it looks
    /// every second (a calendar's events can change at any time). `None`: nothing is waiting
    /// on the clock, so it sleeps until something changes.
    fn arm(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let (tz, lat, lon) = self.place();
        let minute = now.timestamp().div_euclid(60);
        let mut inner = self.inner.lock();
        let mut due: Option<DateTime<Utc>> = None;
        let mut look: Option<Cd> = None;
        let mut take = |at: DateTime<Utc>| due = Some(due.map_or(at, |d| d.min(at)));
        for (id, slot) in inner.slots.iter().filter(|(_, s)| s.enabled) {
            for p in &slot.pending {
                take(p.deadline);
            }
            for st in slot.templates.values().filter(|st| st.seen.now) {
                look = Some(look.map_or(CLOCK_LOOK, |l| l.min(CLOCK_LOOK)));
                if let Some(at) = Utc.timestamp_opt((st.minute.max(minute) + 1) * 60, 0).single() {
                    take(at);
                }
            }
            let states = |e: &str| self.readable(id, e);
            for t in &slot.auto.triggers {
                let (at, every) = clock_due(&t.kind, now, &tz, lat, lon, &states);
                if let Some(at) = at {
                    take(at);
                }
                if let Some(every) = every {
                    look = Some(look.map_or(every, |l| l.min(every)));
                }
            }
        }
        if let Some(look) = look {
            take(now + look);
        }
        inner.wake_at = due;
        due
    }

    /// Ask `entity_id` for its events from just before `now` to [`CALENDAR_AHEAD_MINUTES`] on.
    /// A calendar that can't answer keeps firing from its attributes.
    async fn fetch_calendar(self: Arc<Self>, entity_id: String, now: DateTime<Utc>) {
        let (minimum, maximum) = {
            let inner = self.inner.lock();
            inner
                .slots
                .values()
                .filter(|s| s.enabled)
                .flat_map(|s| s.auto.triggers.iter())
                .filter_map(|t| match &t.kind {
                    TriggerKind::Calendar { entity_id: id, offset, .. } if id == &entity_id => Some(*offset),
                    _ => None,
                })
                .fold((0i64, 0i64), |(lo, hi), offset| (lo.min(offset), hi.max(offset)))
        };
        let range = Cd::try_seconds(maximum)
            .and_then(|d| now.checked_sub_signed(d))
            .and_then(|start| start.checked_sub_signed(Cd::minutes(1)))
            .zip(
                Cd::try_seconds(minimum)
                    .and_then(|d| now.checked_sub_signed(d))
                    .and_then(|end| end.checked_add_signed(Cd::minutes(CALENDAR_AHEAD_MINUTES))),
            );
        let Some((start, end)) = range.filter(|(start, end)| *end - *start <= Cd::days(366)) else {
            self.inner.lock().fetching.remove(&entity_id);
            tracing::warn!("Calendar trigger offsets exceed the supported event range");
            return;
        };
        let mut data = Map::new();
        data.insert("start_date_time".into(), json!(runewatt_core::time::isoformat(&start)));
        data.insert("end_date_time".into(), json!(runewatt_core::time::isoformat(&end)));
        let mut target = Map::new();
        target.insert("entity_id".into(), json!(entity_id));
        let call = self.runewatt.services.call("calendar", "get_events", data, Some(target), Context::new(), true);
        let events = match tokio::time::timeout(std::time::Duration::from_secs(20), call).await {
            Ok(Ok(Some(v))) => events_from_response(&v, &entity_id),
            Ok(Ok(None)) => Vec::new(),
            Ok(Err(e)) => {
                tracing::debug!(calendar = %entity_id, "calendar.get_events failed: {e}");
                Vec::new()
            }
            Err(_) => {
                tracing::debug!(calendar = %entity_id, "calendar.get_events took too long");
                Vec::new()
            }
        };
        let mut inner = self.inner.lock();
        inner.fetching.remove(&entity_id);
        if inner.calendars.contains_key(&entity_id) {
            inner.upcoming.insert(entity_id, Upcoming { fetched: now, offsets: (minimum, maximum), events });
        }
    }

    /// Follow the bus only; the caller moves the clock with [`Engine::tick_at`] (tests).
    pub fn start_manual_clock(self: &Arc<Self>, now: DateTime<Utc>) {
        *self.manual_now.lock() = Some(now);
        self.inner.lock().last_tick = Some(now);
        self.follow_bus();
    }

    fn follow_bus(self: &Arc<Self>) {
        // Subscribe now, not in the task, so nothing fired after `start` returns is missed.
        let mut sub = self.runewatt.bus.subscribe(None);
        self.publish_mqtt_topics(true);
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(ev) = sub.recv().await {
                let Some(e) = weak.upgrade() else { break };
                // One bad event must not stop every automation.
                runewatt_core::guard::guard("automation trigger matching", || e.observe(&ev));
            }
        });
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.manual_now.lock().unwrap_or_else(|| self.clock.get().map_or_else(runewatt_core::time::now, |c| c()))
    }

    pub(crate) fn place(&self) -> (Tz, f64, f64) {
        let c = self.runewatt.config.read();
        (c.time_zone.parse().unwrap_or(Tz::UTC), c.latitude, c.longitude)
    }

    /// `r`, looking areas, floors, labels and devices up too. A simulated run (`dry`) reads for
    /// whoever started it, so it knows only those its entities are in, on or have.
    pub(crate) fn with_registries(&self, r: Reader, id: &str, dry: bool) -> Reader {
        r.with_registries(self.runewatt.registries.clone(), !dry && self.hooks.sees_registry(id))
    }

    /// What this automation's templates may read.
    pub fn can_read_for(&self, id: &str) -> CanRead {
        let hooks = self.hooks.clone();
        let id = id.to_owned();
        Arc::new(move |e: &str| hooks.can_read(&id, e))
    }

    // ------------------------------------------------------------ managing automations

    fn publish_mqtt_topics(&self, force: bool) {
        if !self.listed {
            return;
        }
        // Keep snapshots ordered even when two saves finish on different threads.
        let mut inner = self.inner.lock();
        let mut topics = std::collections::BTreeMap::<String, u8>::new();
        for (topic, qos) in inner.slots.values().filter(|s| s.enabled).flat_map(|s| crate::mqtt::subscriptions(&s.auto))
        {
            let level = topics.entry(topic).or_insert(0);
            *level = (*level).max(qos);
        }
        if !force && inner.mqtt_topics == topics {
            return;
        }
        inner.mqtt_topics = topics;
        self.runewatt.bus.fire(
            crate::mqtt::TOPICS,
            json!({"source":self.domain,"topics":inner.mqtt_topics.keys().collect::<Vec<_>>(),"subscriptions":inner.mqtt_topics}),
            Context::new(),
        );
    }

    /// Add or replace an automation. Replacing stops its runs and timers.
    pub fn set(&self, auto: Automation, enabled: bool) {
        let id = auto.id.clone();
        {
            let mut inner = self.inner.lock();
            inner.upcoming.clear();
            match inner.slots.get_mut(&id) {
                Some(slot) => {
                    slot.abort_all(&format!("the {} was changed", self.domain));
                    slot.auto = Arc::new(auto);
                    slot.enabled = enabled;
                    slot.templates.clear();
                }
                None => {
                    inner.slots.insert(
                        id.clone(),
                        Slot {
                            auto: Arc::new(auto),
                            enabled,
                            pending: Vec::new(),
                            running: Vec::new(),
                            queue: VecDeque::new(),
                            last_triggered: None,
                            traces: VecDeque::new(),
                            templates: HashMap::new(),
                        },
                    );
                }
            }
        }
        self.init_templates(&id);
        self.publish_mqtt_topics(false);
        self.publish(&id, None);
        self.ended.notify_waiters();
        self.replan();
    }

    pub fn remove(&self, id: &str) -> bool {
        let why = format!("the {} was deleted", self.domain);
        let removed = self.inner.lock().slots.remove(id).map(|mut s| s.abort_all(&why)).is_some();
        self.publish_mqtt_topics(false);
        if removed
            && self.listed
            && let Ok(e) = EntityId::new(self.entity(id))
        {
            self.runewatt.states.remove(&e, None);
        }
        self.ended.notify_waiters();
        removed
    }

    /// Stop everything `id` is running or has queued (`script.turn_off`). False if there's no
    /// such id.
    pub fn stop(&self, id: &str, why: &str) -> bool {
        {
            let mut inner = self.inner.lock();
            let Some(slot) = inner.slots.get_mut(id) else { return false };
            slot.abort_all(why);
        }
        self.publish(id, None);
        self.ended.notify_waiters();
        true
    }

    /// Whether `id` has anything running or queued.
    pub fn is_running(&self, id: &str) -> bool {
        self.inner.lock().slots.get(id).is_some_and(|s| !s.running.is_empty() || !s.queue.is_empty())
    }

    /// Wait for run `run_id` of `id` to end (finish, fail, or be stopped). Returns its trace
    /// as it ended, or `None` if it isn't known (never started, or `id` was deleted).
    pub async fn wait(&self, id: &str, run_id: &str) -> Option<Trace> {
        loop {
            let ended = self.ended.notified();
            tokio::pin!(ended);
            ended.as_mut().enable();
            {
                let inner = self.inner.lock();
                let slot = inner.slots.get(id)?;
                let active = slot.running.iter().any(|r| r.run_id == run_id)
                    || slot.queue.iter().any(|q| q.trace.lock().run_id == run_id);
                if !active {
                    return slot.traces.iter().find(|t| t.lock().run_id == run_id).map(|t| t.lock().clone());
                }
            }
            ended.await;
        }
    }

    /// Start `id` with `vars` as variables (a script's fields), as if by hand: no conditions,
    /// whether it's turned on or not. `parent` is the calling context (for loop protection).
    pub fn run_with(&self, id: &str, vars: Map<String, Value>, parent: Option<Context>) -> Result<String, EngineError> {
        let mut info = TriggerInfo::manual("started by hand");
        info.context = parent;
        self.fire_with(id, info, true, vars)
    }

    /// Turn on or off. Turning off stops running actions and timers.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> bool {
        {
            let mut inner = self.inner.lock();
            let Some(slot) = inner.slots.get_mut(id) else { return false };
            if !enabled {
                slot.abort_all(&format!("the {} was turned off", self.domain));
                slot.templates.clear();
            }
            slot.enabled = enabled;
            inner.upcoming.clear();
        }
        if enabled {
            self.init_templates(id);
        }
        self.publish_mqtt_topics(false);
        self.publish(id, None);
        self.ended.notify_waiters();
        self.replan();
        true
    }

    pub fn get(&self, id: &str) -> Option<Arc<Automation>> {
        self.inner.lock().slots.get(id).map(|s| s.auto.clone())
    }

    fn status_of(s: &Slot) -> Status {
        Status {
            id: s.auto.id.clone(),
            alias: s.auto.alias.clone(),
            enabled: s.enabled,
            mode: s.auto.mode.as_str(),
            running: s.running.len(),
            queued: s.queue.len(),
            waiting: s.pending.len(),
            last_triggered: s.last_triggered,
        }
    }

    pub fn status(&self, id: &str) -> Option<Status> {
        self.inner.lock().slots.get(id).map(Self::status_of)
    }

    pub fn list(&self) -> Vec<Status> {
        let mut v: Vec<Status> = self.inner.lock().slots.values().map(Self::status_of).collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// Trace summaries, newest first.
    pub fn traces(&self, id: &str) -> Option<Vec<Value>> {
        self.inner.lock().slots.get(id).map(|s| s.traces.iter().map(|t| t.lock().summary()).collect())
    }

    pub fn trace(&self, id: &str, run_id: &str) -> Option<Trace> {
        let inner = self.inner.lock();
        inner.slots.get(id)?.traces.iter().find(|t| t.lock().run_id == run_id).map(|t| t.lock().clone())
    }

    /// `automation.<id>`: on/off (turned on or not), with HA's attributes. `script.<id>`: on
    /// while running.
    fn publish(&self, id: &str, ctx: Option<Context>) {
        if !self.listed {
            return;
        }
        let script = self.domain == "script";
        // Held until the state is written: two runs ending at once on different threads could
        // otherwise write what each saw out of order, leaving a script that's done showing on.
        // (Writing a state only sends on the event bus, which never calls back in here.)
        let inner = self.inner.lock();
        let Some((on, attrs)) = inner.slots.get(id).map(|s| {
            let mut a = Map::new();
            if !script {
                a.insert("id".into(), json!(id));
            }
            a.insert("last_triggered".into(), json!(s.last_triggered.map(|t| runewatt_core::time::isoformat(&t))));
            a.insert("mode".into(), json!(s.auto.mode.as_str()));
            a.insert("current".into(), json!(s.running.len()));
            if matches!(s.auto.mode, Mode::Queued | Mode::Parallel) {
                a.insert("max".into(), json!(s.auto.max));
            }
            if !s.auto.alias.is_empty() {
                a.insert("friendly_name".into(), json!(s.auto.alias));
            }
            if let Some(icon) = s.auto.source.get("icon").and_then(Value::as_str) {
                a.insert("icon".into(), json!(icon));
            }
            let on = if script { !s.running.is_empty() || !s.queue.is_empty() } else { s.enabled };
            (on, a)
        }) else {
            return;
        };
        if let Ok(e) = EntityId::new(self.entity(id)) {
            let _ = self.runewatt.states.set(
                e,
                if on { "on" } else { "off" },
                attrs,
                SetStateOptions { context: ctx, ..Default::default() },
            );
        }
    }

    // ------------------------------------------------------------ template triggers

    /// Render template trigger `i` against the live house. While handling a change, the changed
    /// entity reads as the change left it (later changes may already be in the house; each is
    /// handled in turn, so a quick off-and-on is still seen).
    fn render_trigger(&self, auto: &Automation, i: usize, change: Option<&Change>) -> (bool, Seen) {
        let Some(TriggerKind::Template { value_template, .. }) = auto.triggers.get(i).map(|t| &t.kind) else {
            return (false, Seen::default());
        };
        let (tz, ..) = self.place();
        let mut vars = Map::new();
        vars.insert("this".into(), self.this(&auto.id));
        let overrides: HashMap<String, Arc<State>> =
            change.and_then(|ch| Some((ch.entity_id.clone(), Arc::new(ch.new.clone()?)))).into_iter().collect();
        let reader =
            Reader::new(Some(self.runewatt.states.clone()), overrides, self.can_read_for(&auto.id), self.now(), tz);
        let r = Renderer::new(self.with_registries(reader, &auto.id, false), &vars);
        let ok = r.truthy(value_template).unwrap_or_else(|e| {
            tracing::debug!(automation = auto.id, trigger = i, "template trigger: {e}");
            false
        });
        (ok, r.seen())
    }

    /// Note what template triggers say now, without firing (a template already true when the
    /// automation is turned on doesn't fire until it turns false and true again).
    fn init_templates(&self, id: &str) {
        let auto = match self.inner.lock().slots.get(id) {
            Some(s) if s.enabled => s.auto.clone(),
            _ => return,
        };
        let results: Vec<(usize, bool, Seen)> = auto
            .triggers
            .iter()
            .enumerate()
            .filter(|(_, t)| matches!(t.kind, TriggerKind::Template { .. }))
            .map(|(i, _)| {
                let (ok, seen) = self.render_trigger(&auto, i, None);
                (i, ok, seen)
            })
            .collect();
        if results.is_empty() {
            return;
        }
        let minute = self.now().timestamp().div_euclid(60);
        let reads_time = results.iter().any(|(_, _, seen)| seen.now);
        let mut inner = self.inner.lock();
        if let Some(slot) = inner.slots.get_mut(id).filter(|s| Arc::ptr_eq(&s.auto, &auto)) {
            for (i, last, seen) in results {
                slot.templates.insert(i, TplState { last, seen, minute });
            }
            if reads_time && let Some(at) = Utc.timestamp_opt((minute + 1) * 60, 0).single() {
                self.due_at(&inner, at);
            }
        }
    }

    /// Render these template triggers again; fire the ones that turned true.
    fn eval_templates(
        &self,
        todo: Vec<(String, Arc<Automation>, usize)>,
        change: Option<&Change>,
        ctx: Option<&Context>,
    ) {
        let now = self.now();
        let minute = now.timestamp().div_euclid(60);
        for (id, auto, i) in todo {
            let (ok, seen) = self.render_trigger(&auto, i, change);
            let mut fire_info = None;
            {
                let mut inner = self.inner.lock();
                let Some(slot) = inner.slots.get_mut(&id).filter(|s| s.enabled && Arc::ptr_eq(&s.auto, &auto)) else {
                    continue;
                };
                let st = slot.templates.entry(i).or_default();
                let was = st.last;
                let reads_time = seen.now;
                *st = TplState { last: ok, seen, minute };
                if reads_time && let Some(at) = Utc.timestamp_opt((minute + 1) * 60, 0).single() {
                    self.due_at(&inner, at);
                }
                let Some(slot) = inner.slots.get_mut(&id) else { continue };
                if !ok {
                    slot.pending.retain(|p| p.index != i);
                    continue;
                }
                if was {
                    continue;
                }
                let t = &auto.triggers[i];
                let mut info = triggers::info_for(t, i, "the template became true".into());
                if let Some(ch) = change {
                    info.description = format!("the template became true ({} changed)", ch.entity_id);
                    info.entity_id = Some(ch.entity_id.clone());
                    info.from = ch.old.as_ref().map(|s| s.state.clone());
                    info.to = ch.new.as_ref().map(|s| s.state.clone());
                    info.vars = triggers::change_vars(ch);
                }
                info.context = ctx.cloned();
                match &t.kind {
                    TriggerKind::Template { r#for: Some(d), .. } if !d.is_zero() => {
                        if !slot.pending.iter().any(|p| p.index == i) {
                            let deadline = now + Cd::from_std(*d).unwrap_or(Cd::zero());
                            slot.pending.push(Pending {
                                index: i,
                                entity_id: String::new(),
                                value: None,
                                deadline,
                                info,
                            });
                            self.due_at(&inner, deadline);
                        }
                    }
                    _ => fire_info = Some(info),
                }
            }
            if let Some(info) = fire_info {
                let _ = self.fire(&id, info, false);
            }
        }
    }

    // ------------------------------------------------------------ triggering

    /// Something happened on the bus.
    pub fn observe(&self, ev: &Event) {
        if ev.event_type == crate::mqtt::REQUEST {
            self.publish_mqtt_topics(true);
        }
        // Sun and time triggers follow the home's location and time zone.
        if ev.event_type == runewatt_core::event::event_types::CORE_CONFIG_UPDATED {
            self.replan();
        }
        let change = Change::from_event(ev);
        let now = self.now();
        let look = |e: &str| self.runewatt.states.get_str(e);
        let mut fires: Vec<(String, TriggerInfo)> = Vec::new();
        let mut templates: Vec<(String, Arc<Automation>, usize)> = Vec::new();
        {
            let mut inner = self.inner.lock();
            let mut soonest: Option<DateTime<Utc>> = None;
            let mut moved = false;
            for (id, slot) in inner.slots.iter_mut().filter(|(_, s)| s.enabled) {
                let auto = slot.auto.clone();
                if let Some(ch) = &change {
                    moved |= auto.triggers.iter().any(|t| {
                        matches!(&t.kind, TriggerKind::Time { entities, .. }
                            if entities.iter().any(|e| e.entity_id == ch.entity_id))
                    });
                    slot.pending.retain(|p| {
                        p.entity_id != ch.entity_id
                            || triggers::still_holds(&auto.triggers[p.index], p.value.as_deref(), ch)
                    });
                    // A run's own `automation.<id>` changes don't re-render its templates.
                    if ch.entity_id != self.entity(id) {
                        templates.extend(
                            slot.templates
                                .iter()
                                .filter(|(_, st)| st.seen.cares_about(&ch.entity_id))
                                .map(|(i, _)| (id.clone(), auto.clone(), *i)),
                        );
                    }
                }
                for (i, t) in auto.triggers.iter().enumerate() {
                    let Some(hit) = triggers::match_event(t, i, ev, change.as_ref(), &look) else { continue };
                    if ev.event_type == runewatt_core::device_triggers::EVENT
                        && ev.data.get("entity_id").and_then(Value::as_str).is_none_or(|e| !self.hooks.can_read(id, e))
                    {
                        continue;
                    }
                    match hit.hold.filter(|d| !d.is_zero()) {
                        None => fires.push((id.clone(), hit.info)),
                        Some(d) => {
                            let entity = hit.info.entity_id.clone().unwrap_or_default();
                            if !slot.pending.iter().any(|p| p.index == i && p.entity_id == entity) {
                                let deadline = now + Cd::from_std(d).unwrap_or(Cd::zero());
                                soonest = Some(soonest.map_or(deadline, |s| s.min(deadline)));
                                slot.pending.push(Pending {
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
            }
            if let Some(at) = soonest {
                self.due_at(&inner, at);
            }
            // A time trigger's moment moved: plan the clock again.
            if moved {
                self.replan();
            }
        }
        for (id, info) in fires {
            let _ = self.fire(&id, info, false);
        }
        if !templates.is_empty() {
            templates.sort_by(|a, b| (&a.0, a.2).cmp(&(&b.0, b.2)));
            self.eval_templates(templates, change.as_ref(), Some(&ev.context));
        }
    }

    /// The wall clock was set or corrected by `by` (positive: forward), apart from the time
    /// that really passed. Time, time_pattern and sun triggers whose moment fell in the jump
    /// are skipped, and `for` timers keep the time they had left. Otherwise a Raspberry Pi
    /// (which has no clock of its own and starts from the time it last saved) would fire every
    /// time trigger of the days it was off as soon as the network corrected its clock. And
    /// after a jump back, no time trigger would fire until the clock caught up again.
    pub fn clock_jumped(&self, by: chrono::Duration) {
        let mut inner = self.inner.lock();
        if let Some(last) = inner.last_tick.as_mut() {
            *last += by;
        }
        for slot in inner.slots.values_mut() {
            for p in &mut slot.pending {
                p.deadline += by;
            }
        }
        tracing::info!(
            "the clock jumped {} {}s; time triggers in between are skipped",
            if by < chrono::Duration::zero() { "back" } else { "forward" },
            by.num_seconds().abs()
        );
    }

    /// The clock moved to `now`: time, time_pattern and sun triggers, templates that use the
    /// time, and `for` timers.
    pub fn tick_at(&self, now: DateTime<Utc>) {
        {
            let mut m = self.manual_now.lock();
            if m.is_some() {
                *m = Some(now);
            }
        }
        let (tz, lat, lon) = self.place();
        let mut fires: Vec<(String, TriggerInfo)> = Vec::new();
        let mut templates: Vec<(String, Arc<Automation>, usize)> = Vec::new();
        let mut to_fetch: Vec<String> = Vec::new();
        let minute = now.timestamp().div_euclid(60);
        {
            let mut inner = self.inner.lock();
            let last = match inner.last_tick {
                Some(l) if l < now => {
                    inner.last_tick = Some(now);
                    Some(l)
                }
                Some(_) => None,
                None => {
                    inner.last_tick = Some(now);
                    None
                }
            };
            let prev = std::mem::take(&mut inner.calendars);
            let upcoming = std::mem::take(&mut inner.upcoming);
            let mut seen_calendars = HashMap::new();
            let mut offsets = HashMap::<String, (i64, i64)>::new();
            let cal = |e: &str| -> Vec<Map<String, Value>> {
                let mut v: Vec<Map<String, Value>> = prev.get(e).cloned().into_iter().collect();
                if let Some(s) = self.runewatt.states.get_str(e)
                    && v.first() != Some(&s.attributes)
                {
                    v.push(s.attributes.clone());
                }
                v.extend(upcoming.get(e).into_iter().flat_map(|u| u.events.iter().cloned()));
                v
            };
            for (id, slot) in inner.slots.iter_mut().filter(|(_, s)| s.enabled) {
                let (due, wait): (Vec<Pending>, Vec<Pending>) = slot.pending.drain(..).partition(|p| p.deadline <= now);
                slot.pending = wait;
                fires.extend(due.into_iter().map(|p| (id.clone(), p.info)));
                templates.extend(
                    slot.templates
                        .iter()
                        .filter(|(_, st)| st.seen.now && st.minute != minute)
                        .map(|(i, _)| (id.clone(), slot.auto.clone(), *i)),
                );
                for t in &slot.auto.triggers {
                    if let TriggerKind::Calendar { entity_id, offset, .. } = &t.kind
                        && let Some(s) = self.runewatt.states.get_str(entity_id)
                    {
                        seen_calendars.insert(entity_id.clone(), s.attributes.clone());
                        let bounds = offsets.entry(entity_id.clone()).or_default();
                        bounds.0 = bounds.0.min(*offset);
                        bounds.1 = bounds.1.max(*offset);
                    }
                }
                let Some(last) = last else { continue };
                let look = |e: &str| self.readable(id, e);
                for (i, t) in slot.auto.triggers.iter().enumerate() {
                    let hits = match t.kind {
                        TriggerKind::Calendar { .. } => calendar_hits(&t.kind, last, now, &tz, &cal),
                        _ => clock_hit(&t.kind, last, now, &tz, lat, lon, &cal, &look).into_iter().collect(),
                    };
                    for (description, vars) in hits {
                        let mut info = triggers::info_for(t, i, description);
                        info.vars = vars;
                        fires.push((id.clone(), info));
                    }
                }
            }
            // Ask each watched calendar for its coming events when they're due, or when it
            // changed (an event was added or moved on).
            let mut upcoming = upcoming;
            upcoming.retain(|e, _| seen_calendars.contains_key(e));
            if self.runewatt.services.has_service("calendar", "get_events") {
                for (e, attrs) in &seen_calendars {
                    let changed = prev.get(e).is_some_and(|p| p != attrs);
                    let stale = upcoming.get(e).is_none_or(|u| {
                        now - u.fetched >= Cd::minutes(CALENDAR_REFRESH_MINUTES)
                            || u.fetched > now
                            || offsets.get(e) != Some(&u.offsets)
                    });
                    if (changed || stale) && inner.fetching.insert(e.clone()) {
                        to_fetch.push(e.clone());
                    }
                }
            }
            inner.upcoming = upcoming;
            inner.calendars = seen_calendars;
        }
        if let Some(me) = self.me.upgrade() {
            for e in to_fetch {
                tokio::spawn(me.clone().fetch_calendar(e, now));
            }
        }
        for (id, info) in fires {
            let _ = self.fire(&id, info, false);
        }
        if !templates.is_empty() {
            templates.sort_by(|a, b| (&a.0, a.2).cmp(&(&b.0, b.2)));
            self.eval_templates(templates, None, None);
        }
    }

    /// Start `id` by hand (`automation.trigger`). Works when it is turned off, too.
    pub fn trigger(&self, id: &str, skip_conditions: bool, parent: Option<Context>) -> Result<String, EngineError> {
        let mut info = TriggerInfo::manual("started by hand");
        info.context = parent;
        self.fire(id, info, skip_conditions)
    }

    /// Whether an automation that is turned on has a webhook trigger for this id.
    pub fn has_webhook(&self, webhook_id: &str) -> bool {
        self.inner.lock().slots.values().any(|s| {
            s.enabled
                && s.auto
                    .triggers
                    .iter()
                    .any(|t| matches!(&t.kind, TriggerKind::Webhook { webhook_id: w, .. } if w == webhook_id))
        })
    }

    /// A webhook was called: start every automation (turned on) with a webhook trigger for this
    /// id that accepts the call. Returns each automation's id and what happened.
    pub fn webhook(&self, webhook_id: &str, call: &WebhookCall) -> Vec<(String, Result<String, EngineError>)> {
        let matches: Vec<(String, Arc<Automation>, usize)> = {
            let inner = self.inner.lock();
            let mut v: Vec<_> = inner
                .slots
                .iter()
                .filter(|(_, s)| s.enabled)
                .flat_map(|(id, s)| {
                    s.auto
                        .triggers
                        .iter()
                        .enumerate()
                        .filter(
                            |(_, t)| matches!(&t.kind, TriggerKind::Webhook { webhook_id: w, .. } if w == webhook_id),
                        )
                        .map(move |(i, _)| (id.clone(), s.auto.clone(), i))
                })
                .collect();
            v.sort_by(|a, b| a.0.cmp(&b.0));
            v
        };
        let method = call.method.to_uppercase();
        let mut out = Vec::new();
        for (id, auto, i) in matches {
            let t = &auto.triggers[i];
            let TriggerKind::Webhook { allowed_methods, local_only, .. } = &t.kind else { continue };
            if !allowed_methods.contains(&method) {
                out.push((
                    id,
                    Err(EngineError::Refused(format!(
                        "{method} isn't allowed (allowed_methods: {})",
                        allowed_methods.join(", ")
                    ))),
                ));
                continue;
            }
            if *local_only && !call.local {
                out.push((
                    id,
                    Err(EngineError::Refused(
                        "this webhook only accepts calls from the local network (local_only)".into(),
                    )),
                ));
                continue;
            }
            let mut info = triggers::info_for(t, i, format!("webhook {webhook_id} called ({method})"));
            info.vars.insert("webhook_id".into(), json!(webhook_id));
            info.vars.insert("json".into(), call.json.clone());
            info.vars.insert("data".into(), call.data.clone());
            info.vars.insert("query".into(), Value::Object(call.query.clone()));
            let r = self.fire(&id, info, false);
            out.push((id, r));
        }
        out
    }

    /// A sentence was said to the conversation agent (docs/voice.md): start every automation
    /// (turned on) with a `conversation` trigger one of whose commands matches it, each once.
    /// Returns each automation's id and run id; [`Engine::wait`] gives what it answered. Said on a
    /// voice satellite, the run sees its device and `assist_satellite` entity.
    pub fn conversation(
        &self,
        sentence: &str,
        parent: Option<Context>,
        device_id: Option<&str>,
        satellite_id: Option<&str>,
    ) -> Vec<(String, String)> {
        let words = crate::sentence::words(sentence);
        let matches: Vec<SentenceMatch> = {
            let inner = self.inner.lock();
            let mut v: Vec<_> = inner
                .slots
                .iter()
                .filter(|(_, s)| s.enabled)
                .filter_map(|(id, s)| {
                    s.auto.triggers.iter().enumerate().find_map(|(i, t)| {
                        let TriggerKind::Conversation { commands } = &t.kind else { return None };
                        commands.iter().find_map(|c| {
                            let nodes = crate::sentence::parse(c).ok()?;
                            let slots = crate::sentence::wildcards(&nodes, &words)?;
                            Some((id.clone(), s.auto.clone(), i, slots))
                        })
                    })
                })
                .collect();
            v.sort_by(|a, b| a.0.cmp(&b.0));
            v
        };
        let mut out = Vec::new();
        for (id, auto, i, slots) in matches {
            let t = &auto.triggers[i];
            let mut info = triggers::info_for(t, i, format!("“{sentence}” said"));
            info.context = parent.clone();
            // As Home Assistant's: trigger.sentence, slots, details, user_input, device_id, satellite_id.
            info.vars.insert("sentence".into(), json!(sentence));
            info.vars.insert("user_input".into(), json!({"text": sentence}));
            let details: Map<String, Value> =
                slots.iter().map(|(k, v)| (k.clone(), json!({"name": k, "text": v, "value": v}))).collect();
            info.vars.insert("slots".into(), Value::Object(slots));
            info.vars.insert("details".into(), Value::Object(details));
            info.vars.insert("device_id".into(), json!(device_id));
            info.vars.insert("satellite_id".into(), json!(satellite_id));
            match self.fire(&id, info, false) {
                Ok(run_id) => out.push((id, run_id)),
                Err(e) => tracing::info!(automation = %id, "a sentence matched, but it didn't start: {e}"),
            }
        }
        out
    }

    /// The automation's own state (the `this` variable).
    fn this(&self, id: &str) -> Value {
        self.runewatt
            .states
            .get_str(&self.entity(id))
            .and_then(|s| serde_json::to_value(&*s).ok())
            .unwrap_or(Value::Null)
    }

    fn renderer(&self, run: &Run) -> Renderer {
        let (tz, ..) = self.place();
        let states = (!run.isolated).then(|| self.runewatt.states.clone());
        let reader =
            Reader::new(states, run.overrides.clone(), run.can_read.clone(), run.now.unwrap_or_else(|| self.now()), tz);
        Renderer::new(self.with_registries(reader, &run.auto_id, run.dry), &run.vars)
    }

    fn world<'a>(&'a self, run: &'a Run, tpl: Option<&'a Renderer>) -> World<'a> {
        let (tz, latitude, longitude) = self.place();
        World {
            states: (!run.isolated).then_some(&*self.runewatt.states),
            overrides: &run.overrides,
            now: run.now.unwrap_or_else(|| self.now()),
            tz,
            latitude,
            longitude,
            trigger_id: run.trigger_id.as_deref(),
            tpl,
        }
    }

    fn new_run(
        &self,
        auto: &Automation,
        info: &TriggerInfo,
        ctx: Context,
        trace: Arc<Mutex<Trace>>,
        can_read: CanRead,
    ) -> Run {
        let mut vars = Map::new();
        vars.insert("trigger".into(), info.variable());
        vars.insert("this".into(), self.this(&auto.id));
        Run {
            auto_id: auto.id.clone(),
            ctx,
            trace,
            dry: false,
            steps: 0,
            overrides: HashMap::new(),
            isolated: false,
            now: None,
            trigger_id: info.id.clone(),
            vars,
            can_read,
        }
    }

    /// Render `vars` (in order, each seeing the ones before) into the run's variables.
    fn set_vars(&self, run: &mut Run, vars: &Map<String, Value>) -> Result<(), String> {
        for (k, v) in vars {
            let x = if has_template(v) {
                self.renderer(run).render_value(v).map_err(|e| format!("variable {k}: {e}"))?
            } else {
                v.clone()
            };
            run.vars.insert(k.clone(), x);
        }
        Ok(())
    }

    /// The automation's variables, then its conditions. `false` = it shouldn't run (the trace
    /// says why).
    fn prepare(&self, auto: &Automation, run: &mut Run, skip_conditions: bool) -> bool {
        if let Err(e) = self.set_vars(run, &auto.variables) {
            run.trace.lock().finish(Outcome::Error, Some(e));
            return false;
        }
        if skip_conditions {
            return true;
        }
        let mut steps = Vec::new();
        let ok = {
            let r = auto.conditions.iter().any(Condition::uses_template).then(|| self.renderer(run));
            let w = self.world(run, r.as_ref());
            eval::all(&auto.conditions, &w, "/conditions", &mut Some(&mut steps))
        };
        let mut t = run.trace.lock();
        t.conditions = steps;
        if !ok {
            let msg = if run.dry { "a condition was false, so it would not run" } else { "a condition was false" };
            t.finish(Outcome::ConditionFailed, Some(msg.into()));
        }
        ok
    }

    fn fire(&self, id: &str, info: TriggerInfo, skip_conditions: bool) -> Result<String, EngineError> {
        self.fire_with(id, info, skip_conditions, Map::new())
    }

    fn fire_with(
        &self,
        id: &str,
        info: TriggerInfo,
        skip_conditions: bool,
        vars: Map<String, Value>,
    ) -> Result<String, EngineError> {
        let parent = info.context.clone();
        let (auto, depth) = {
            let inner = self.inner.lock();
            let slot = inner.slots.get(id).ok_or(EngineError::NotFound)?;
            let depth = parent.as_ref().and_then(|c| inner.depth_of(c)).map_or(0, |d| d + 1);
            (slot.auto.clone(), depth)
        };
        let ctx = self.hooks.run_context(&auto, parent.as_ref());
        let run_id = ulid::Ulid::generate().to_string();
        let mut t = Trace::new(id, run_id.clone(), info.to_json(), ctx.id.clone(), false);
        let hooks = self.hooks.clone();
        t.sink = Some(Sink(Arc::new(move |t: &Trace| hooks.trace_finished(t))));
        let trace = Arc::new(Mutex::new(t));
        let keep = |trace: Arc<Mutex<Trace>>| {
            if let Some(s) = self.inner.lock().slots.get_mut(id) {
                s.keep(trace);
            }
        };

        if depth > MAX_CHAIN {
            let msg = format!("refused: automations set each other off more than {MAX_CHAIN} deep (a loop?)");
            tracing::warn!(automation = id, "{msg}");
            trace.lock().finish(Outcome::Refused, Some(msg.clone()));
            keep(trace);
            return Err(EngineError::Refused(msg));
        }

        let mut run = self.new_run(&auto, &info, ctx.clone(), trace.clone(), self.can_read_for(id));
        run.vars.extend(vars);
        if !self.prepare(&auto, &mut run, skip_conditions) {
            keep(trace);
            return Ok(run_id);
        }
        self.hooks.run_started(id, run.vars.get("trigger").unwrap_or(&Value::Null), &ctx);

        {
            let mut inner = self.inner.lock();
            inner.remember_depth(ctx.id.clone(), depth);
            let slot = inner.slots.get_mut(id).ok_or(EngineError::NotFound)?;
            if !Arc::ptr_eq(&slot.auto, &auto) {
                return Err(EngineError::Skipped("the automation changed while starting".into()));
            }
            let busy = !slot.running.is_empty();
            match auto.mode {
                Mode::Single if busy => return Err(EngineError::Skipped("already running (mode: single)".into())),
                Mode::Restart => slot.abort_all("restarted by a new trigger (mode: restart)"),
                Mode::Queued if busy => {
                    if slot.queue.len() >= auto.max {
                        return Err(EngineError::Skipped(format!("{} runs already queued (max)", auto.max)));
                    }
                    slot.queue.push_back(run);
                    slot.keep(trace);
                    return Ok(run_id);
                }
                Mode::Parallel if slot.running.len() >= auto.max => {
                    return Err(EngineError::Skipped(format!("{} runs already running (max)", auto.max)));
                }
                _ => {}
            }
            slot.keep(trace);
            slot.last_triggered = Some(self.now());
            self.start_run(slot, run);
        }
        self.publish(id, Some(ctx));
        Ok(run_id)
    }

    fn start_run(&self, slot: &mut Slot, mut run: Run) {
        let me = self.arc();
        let auto = slot.auto.clone();
        let trace = run.trace.clone();
        let run_id = trace.lock().run_id.clone();
        let rid = run_id.clone();
        let handle = tokio::spawn(async move {
            let r = me.exec(&auto.actions, "/actions".into(), &mut run).await;
            finish(&run.trace, r);
            me.finished(&auto.id, &rid);
        });
        slot.running.push(Running { run_id, handle, trace });
    }

    fn finished(&self, id: &str, run_id: &str) {
        {
            let mut inner = self.inner.lock();
            let Some(slot) = inner.slots.get_mut(id) else { return };
            slot.running.retain(|r| r.run_id != run_id);
            if slot.running.is_empty()
                && let Some(q) = slot.queue.pop_front()
            {
                slot.last_triggered = Some(self.now());
                self.start_run(slot, q);
            }
        }
        self.publish(id, None);
        self.ended.notify_waiters();
    }

    // ------------------------------------------------------------ dry runs

    /// Run `auto` as if `trigger` had happened, against the current house plus `overrides`,
    /// without calling services, firing events or waiting. Templates read only what
    /// `can_read` allows. Returns the trace.
    pub async fn dry_run(
        &self,
        auto: &Automation,
        trigger: DryTrigger,
        overrides: &HashMap<String, Override>,
        can_read: CanRead,
    ) -> Trace {
        let now = self.now();
        let index = trigger.index.or(if auto.triggers.is_empty() { None } else { Some(0) });
        let mut info = match index.and_then(|i| auto.triggers.get(i).map(|t| (i, t))) {
            Some((i, t)) => triggers::simulated(
                t,
                i,
                trigger.entity_id.clone(),
                trigger.from.clone(),
                trigger.to.clone(),
                trigger.event_data.as_ref(),
            ),
            None => TriggerInfo::manual("started by hand (simulated)"),
        };
        let mut states: HashMap<String, Arc<State>> = HashMap::new();
        let make = |id: &str, state: &str, attrs: Option<Map<String, Value>>, ago: f64| -> Option<Arc<State>> {
            let eid = EntityId::new(id).ok()?;
            let cur = self.runewatt.states.get(&eid);
            let changed = now - Cd::milliseconds((ago.max(0.0) * 1000.0) as i64);
            Some(Arc::new(State {
                entity_id: eid,
                state: state.to_owned(),
                attributes: attrs.or_else(|| cur.as_ref().map(|c| c.attributes.clone())).unwrap_or_default(),
                last_changed: changed,
                last_reported: changed,
                last_updated: changed,
                context: Context::new(),
            }))
        };
        // The entity that "changed" now has its new state (unless the caller said otherwise).
        if let (Some(e), Some(to)) = (&info.entity_id, &info.to)
            && let Some(s) = make(e, to, None, 0.0)
        {
            states.insert(e.clone(), s);
        }
        for (e, o) in overrides {
            if let Some(s) = make(e, &o.state, o.attributes.clone(), o.changed_seconds_ago.unwrap_or(0.0)) {
                states.insert(e.clone(), s);
            }
        }
        // `trigger.from_state` / `trigger.to_state` for templates.
        if let Some(e) = info.entity_id.clone() {
            let from = match &info.from {
                Some(f) => make(&e, f, None, 60.0),
                None => self.runewatt.states.get_str(&e),
            };
            info.vars
                .insert("from_state".into(), from.and_then(|s| serde_json::to_value(&*s).ok()).unwrap_or(Value::Null));
            info.vars.insert(
                "to_state".into(),
                states.get(&e).and_then(|s| serde_json::to_value(&**s).ok()).unwrap_or(Value::Null),
            );
        }
        self.dry_exec(auto, info, Sim { states, isolated: false, now, can_read }, trigger.skip_conditions).await
    }

    /// A simulated run: variables, conditions, then actions (nothing called, fired or waited).
    pub(crate) async fn dry_exec(
        &self,
        auto: &Automation,
        info: TriggerInfo,
        sim: Sim,
        skip_conditions: bool,
    ) -> Trace {
        let ctx = Context::new();
        let trace = Arc::new(Mutex::new(Trace::new(
            &auto.id,
            format!("dry-{}", ulid::Ulid::generate()),
            info.to_json(),
            ctx.id.clone(),
            true,
        )));
        let mut run = self.new_run(auto, &info, ctx, trace.clone(), sim.can_read);
        run.dry = true;
        run.overrides = sim.states;
        run.isolated = sim.isolated;
        run.now = Some(sim.now);
        if self.prepare(auto, &mut run, skip_conditions) {
            let r = self.exec(&auto.actions, "/actions".into(), &mut run).await;
            finish(&trace, r);
        }
        trace.lock().clone()
    }

    // ------------------------------------------------------------ running actions

    fn exec<'a>(&'a self, actions: &'a [Action], path: String, run: &'a mut Run) -> BoxFuture<'a, Flow> {
        Box::pin(async move {
            for (i, a) in actions.iter().enumerate() {
                self.step(a, &format!("{path}/{i}"), run).await?;
            }
            Ok(())
        })
    }

    fn conds(&self, cs: &[Condition], path: &str, run: &Run) -> bool {
        let r = cs.iter().any(Condition::uses_template).then(|| self.renderer(run));
        let w = self.world(run, r.as_ref());
        let mut steps = Vec::new();
        let ok = eval::all(cs, &w, path, &mut Some(&mut steps));
        let mut t = run.trace.lock();
        for s in steps {
            t.push(s);
        }
        ok
    }

    async fn delay(&self, p: &str, d: std::time::Duration, run: &Run) {
        run.push(Step::new(
            p,
            "delay",
            json!({"seconds": d.as_secs_f64(), "dry_run": run.dry.then_some("not waited")}),
        ));
        if !run.dry {
            tokio::time::sleep(d).await;
        }
    }

    fn set_repeat(run: &mut Run, index: u64, last: Option<bool>, item: Option<&Value>) {
        let mut m = Map::new();
        m.insert("index".into(), json!(index));
        m.insert("first".into(), json!(index == 1));
        if let Some(l) = last {
            m.insert("last".into(), json!(l));
        }
        if let Some(it) = item {
            m.insert("item".into(), it.clone());
        }
        run.vars.insert("repeat".into(), Value::Object(m));
    }

    async fn step(&self, a: &Action, p: &str, run: &mut Run) -> Flow {
        if !a.enabled {
            run.push(Step::new(p, "skipped", json!({"reason": "disabled"})));
            return Ok(());
        }
        run.steps += 1;
        if run.steps > MAX_RUN_STEPS {
            return Err(end(Outcome::Error, format!("stopped after {MAX_RUN_STEPS} actions")));
        }
        match &a.kind {
            ActionKind::Service(s0) => {
                let name = format!("{}.{}", s0.domain, s0.service);
                let rendered;
                let s = if map_has_template(&s0.target) || map_has_template(&s0.data) {
                    let r = self.renderer(run);
                    let render = |m: &Map<String, Value>| -> Result<Map<String, Value>, String> {
                        match r.render_value(&Value::Object(m.clone()))? {
                            Value::Object(o) => Ok(o),
                            _ => Ok(Map::new()),
                        }
                    };
                    match render(&s0.target).and_then(|t| Ok((t, render(&s0.data)?))) {
                        Ok((target, data)) => {
                            rendered = ServiceAction { target, data, ..s0.clone() };
                            &rendered
                        }
                        Err(e) => {
                            let step =
                                Step::new(p, "call", json!({"action": name, "target": s0.target, "data": s0.data}));
                            return fail(run, a, step, format!("template: {e}"));
                        }
                    }
                } else {
                    s0
                };
                let merged = s.merged();
                let targets: Option<Vec<String>> = self
                    .runewatt
                    .services
                    .resolve_targets(&s.domain, &merged)
                    .ok()
                    .flatten()
                    .map(|v| v.iter().map(ToString::to_string).collect());
                let mut step = Step::new(
                    p,
                    "call",
                    json!({"action": name, "target": s.target, "data": s.data, "resolved": targets}),
                );
                if run.dry {
                    if !self.runewatt.services.has_service(&s.domain, &s.service) {
                        return fail(run, a, step, format!("{name} doesn't exist (yet)"));
                    }
                    if let Some(ts) = &targets
                        && let Some(no) = ts.iter().find(|e| !(run.can_read)(e))
                    {
                        step.detail["note"] = json!(format!("{no} isn't covered by the permissions it would run with"));
                    }
                    step.detail["dry_run"] = json!("not called");
                    run.push(step);
                    return Ok(());
                }
                if let Err(why) = self.hooks.check_call(&run.auto_id, &s.domain, &s.service, &merged) {
                    let msg = format!("not allowed to call {name}: {why}");
                    run.push(step.failed(msg.clone()));
                    return Err(end(Outcome::Error, msg));
                }
                let (data, target) = (s.data.clone(), s.target.clone());
                let r = self
                    .runewatt
                    .services
                    .call(&s.domain, &s.service, data, Some(target), run.ctx.clone(), false)
                    .await;
                match r {
                    Ok(_) => run.push(step),
                    Err(e) => return fail(run, a, step, format!("{name} failed: {e}")),
                }
            }
            ActionKind::Delay(d) => self.delay(p, *d, run).await,
            ActionKind::DelayTemplate(v) => {
                let d = self.renderer(run).render_value(v).and_then(|x| crate::model::duration(&x));
                match d {
                    Ok(d) => self.delay(p, d, run).await,
                    Err(e) => return fail(run, a, Step::new(p, "delay", json!({"delay": v})), format!("delay: {e}")),
                }
            }
            ActionKind::WaitForTrigger { triggers: ts, timeout, continue_on_timeout } => {
                if run.dry {
                    run.push(Step::new(p, "wait", json!({"dry_run": "not waited; assumed to have fired"})));
                    run.vars.insert("wait".into(), json!({"trigger": null, "remaining": null}));
                    return Ok(());
                }
                let mut sub = self.runewatt.bus.subscribe(None);
                let started = tokio::time::Instant::now();
                let deadline = timeout.map(|d| started + d);
                let hit = loop {
                    let ev = match deadline {
                        Some(dl) => match tokio::time::timeout_at(dl, sub.recv()).await {
                            Ok(Some(ev)) => ev,
                            Ok(None) | Err(_) => break None,
                        },
                        None => match sub.recv().await {
                            Some(ev) => ev,
                            None => break None,
                        },
                    };
                    let ch = Change::from_event(&ev);
                    let look = |e: &str| self.runewatt.states.get_str(e);
                    if let Some(h) = ts.iter().enumerate().find_map(|(i, t)| {
                        let hit = triggers::match_event(t, i, &ev, ch.as_ref(), &look)?;
                        if ev.event_type == runewatt_core::device_triggers::EVENT
                            && ev.data.get("entity_id").and_then(Value::as_str).is_none_or(|e| !(run.can_read)(e))
                        {
                            return None;
                        }
                        Some(hit)
                    }) {
                        break Some(h.info);
                    }
                };
                let remaining = timeout.map(|d| d.saturating_sub(started.elapsed()).as_secs_f64());
                run.vars.insert(
                    "wait".into(),
                    json!({"trigger": hit.as_ref().map(TriggerInfo::variable), "remaining": remaining}),
                );
                match hit {
                    Some(info) => run.push(Step::new(p, "wait", json!({"fired": info}))),
                    None => {
                        run.push(Step::new(p, "wait", json!({"timed_out": true})));
                        if !continue_on_timeout {
                            return Err(end(Outcome::Finished, "wait_for_trigger timed out"));
                        }
                    }
                }
            }
            ActionKind::WaitTemplate { template: src, timeout, continue_on_timeout } => {
                // Subscribe before the first look, so a change in between isn't missed.
                let mut sub = (!run.dry).then(|| self.runewatt.bus.subscribe(None));
                let started = tokio::time::Instant::now();
                let deadline = timeout.map(|d| started + d);
                loop {
                    let (res, seen) = {
                        let r = self.renderer(run);
                        (r.truthy(src), r.seen())
                    };
                    let remaining = timeout.map(|d| d.saturating_sub(started.elapsed()).as_secs_f64());
                    match res {
                        Err(e) => {
                            return fail(
                                run,
                                a,
                                Step::new(p, "wait", json!({"template": src})),
                                format!("wait_template: {e}"),
                            );
                        }
                        Ok(true) => {
                            run.vars.insert("wait".into(), json!({"completed": true, "remaining": remaining}));
                            run.push(Step::new(p, "wait", json!({"template": src, "completed": true})));
                            break;
                        }
                        Ok(false) if run.dry => {
                            run.vars.insert("wait".into(), json!({"completed": true, "remaining": remaining}));
                            run.push(Step::new(p, "wait", json!({"template": src, "result": false, "dry_run": "not waited; assumed to have become true"})));
                            break;
                        }
                        Ok(false) => {}
                    }
                    if deadline.is_some_and(|d| tokio::time::Instant::now() >= d) {
                        run.vars.insert("wait".into(), json!({"completed": false, "remaining": 0.0}));
                        run.push(Step::new(p, "wait", json!({"template": src, "timed_out": true})));
                        if !continue_on_timeout {
                            return Err(end(Outcome::Finished, "wait_template timed out"));
                        }
                        break;
                    }
                    // Wait until something it read changes (or a second passes, if it reads the time).
                    let Some(sub) = sub.as_mut() else { break };
                    let tick = seen.now.then(|| tokio::time::Instant::now() + std::time::Duration::from_secs(1));
                    let until = [deadline, tick].into_iter().flatten().min();
                    loop {
                        let ev = match until {
                            Some(u) => match tokio::time::timeout_at(u, sub.recv()).await {
                                Ok(Some(ev)) => ev,
                                Ok(None) => return Err(end(Outcome::Error, "the event bus closed")),
                                Err(_) => break,
                            },
                            None => match sub.recv().await {
                                Some(ev) => ev,
                                None => return Err(end(Outcome::Error, "the event bus closed")),
                            },
                        };
                        if Change::from_event(&ev).is_some_and(|ch| seen.cares_about(&ch.entity_id)) {
                            break;
                        }
                    }
                }
            }
            ActionKind::Variables(vars) => {
                if let Err(e) = self.set_vars(run, vars) {
                    return fail(run, a, Step::new(p, "variables", json!({"variables": vars})), e);
                }
                let names: Vec<&String> = vars.keys().collect();
                let shown: Map<String, Value> =
                    names.iter().filter_map(|k| run.vars.get(*k).map(|v| ((*k).clone(), v.clone()))).collect();
                run.push(Step::new(p, "variables", Value::Object(shown)));
            }
            ActionKind::Condition(c) => {
                if !self.conds(std::slice::from_ref(c), p, run) {
                    return Err(end(Outcome::ConditionFailed, format!("condition at {p} was false")));
                }
            }
            ActionKind::Choose { options, default } => {
                let mut chose = None;
                for (j, o) in options.iter().enumerate() {
                    if self.conds(&o.conditions, &format!("{p}/choose/{j}/conditions"), run) {
                        chose = Some(j);
                        break;
                    }
                }
                run.push(Step::new(p, "choose", json!({"chose": chose.map_or(json!("default"), |j| json!(j))})));
                match chose {
                    Some(j) => self.exec(&options[j].sequence, format!("{p}/choose/{j}/sequence"), run).await?,
                    None => self.exec(default, format!("{p}/default"), run).await?,
                }
            }
            ActionKind::If { conditions, then, otherwise } => {
                let ok = self.conds(conditions, &format!("{p}/if"), run);
                run.push(Step::new(p, "if", json!({"result": ok})));
                if ok {
                    self.exec(then, format!("{p}/then"), run).await?;
                } else {
                    self.exec(otherwise, format!("{p}/else"), run).await?;
                }
            }
            ActionKind::Repeat { repeat, sequence } => {
                let outer = run.vars.get("repeat").cloned();
                let r = self.repeat(a, p, repeat, sequence, run).await;
                match outer {
                    Some(o) => run.vars.insert("repeat".into(), o),
                    None => run.vars.remove("repeat"),
                };
                r?;
            }
            ActionKind::Event { event_type, event_data: d0 } => {
                let event_data = if map_has_template(d0) {
                    match self.renderer(run).render_value(&Value::Object(d0.clone())) {
                        Ok(Value::Object(o)) => o,
                        Ok(_) => Map::new(),
                        Err(e) => {
                            return fail(
                                run,
                                a,
                                Step::new(p, "event", json!({"event_type": event_type, "event_data": d0})),
                                format!("template: {e}"),
                            );
                        }
                    }
                } else {
                    d0.clone()
                };
                let step = Step::new(
                    p,
                    "event",
                    json!({"event_type": event_type, "event_data": event_data, "dry_run": run.dry.then_some("not fired")}),
                );
                if !run.dry {
                    if let Err(why) = self.hooks.check_fire(&run.auto_id, event_type) {
                        let msg = format!("not allowed to fire {event_type}: {why}");
                        run.push(step.failed(msg.clone()));
                        return Err(end(Outcome::Error, msg));
                    }
                    self.runewatt.bus.fire(event_type.clone(), Value::Object(event_data), run.ctx.clone());
                }
                run.push(step);
            }
            ActionKind::SetConversationResponse(src) => {
                let text = match self.renderer(run).render_str(src) {
                    Ok(t) => t,
                    Err(e) => {
                        return fail(
                            run,
                            a,
                            Step::new(p, "set_conversation_response", json!({"template": src})),
                            format!("template: {e}"),
                        );
                    }
                };
                run.trace.lock().conversation_response = Some(text.clone());
                run.push(Step::new(p, "set_conversation_response", json!({"response": text})));
            }
            ActionKind::Stop { reason, error } => {
                run.push(Step::new(p, "stop", json!({"reason": reason, "error": error})));
                let reason = if reason.is_empty() { "stopped".to_owned() } else { reason.clone() };
                return Err(end(if *error { Outcome::Error } else { Outcome::Finished }, reason));
            }
            ActionKind::Sequence(s) => self.exec(s, format!("{p}/sequence"), run).await?,
            ActionKind::Parallel(branches) => {
                run.push(Step::new(p, "parallel", json!({"branches": branches.len()})));
                let start = run.steps;
                let mut forks: Vec<Run> = branches.iter().map(|_| run.fork()).collect();
                let r = {
                    let futs = branches.iter().zip(forks.iter_mut()).enumerate().map(|(i, (b, r))| {
                        let path = format!("{p}/parallel/{i}");
                        async move { Box::pin(self.step(b, &path, r)).await }
                    });
                    // The first branch to fail (or stop) stops the others.
                    futures::future::try_join_all(futs).await
                };
                run.steps = start + forks.iter().map(|f| f.steps.saturating_sub(start)).sum::<usize>();
                r?;
            }
        }
        Ok(())
    }

    async fn repeat(&self, a: &Action, p: &str, repeat: &Repeat, sequence: &[Action], run: &mut Run) -> Flow {
        let seq = format!("{p}/repeat/sequence");
        let mut n: u64 = 0;
        let dry_note = |run: &Run, what: &str| {
            if run.dry {
                run.push(Step::new(p, "repeat", json!({"dry_run": format!("{what}; a dry run shows one pass")})));
            }
        };
        let too_many = || Err(end(Outcome::Error, format!("repeat stopped after {} passes", crate::model::MAX_REPEAT)));
        match repeat {
            Repeat::Count(c) => {
                dry_note(run, &format!("repeats {c} times"));
                let c2 = if run.dry { (*c).min(1) } else { *c };
                while n < c2 {
                    n += 1;
                    Self::set_repeat(run, n, Some(n == *c), None);
                    self.exec(sequence, seq.clone(), run).await?;
                    tokio::task::yield_now().await;
                }
            }
            Repeat::While(cs) => {
                dry_note(run, "repeats while its conditions hold");
                loop {
                    Self::set_repeat(run, n + 1, None, None);
                    if !self.conds(cs, &format!("{p}/repeat/while"), run) {
                        break;
                    }
                    n += 1;
                    if n > crate::model::MAX_REPEAT {
                        return too_many();
                    }
                    self.exec(sequence, seq.clone(), run).await?;
                    if run.dry {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            }
            Repeat::Until(cs) => {
                dry_note(run, "repeats until its conditions hold");
                loop {
                    n += 1;
                    if n > crate::model::MAX_REPEAT {
                        return too_many();
                    }
                    Self::set_repeat(run, n, None, None);
                    self.exec(sequence, seq.clone(), run).await?;
                    if self.conds(cs, &format!("{p}/repeat/until"), run) || run.dry {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            }
            Repeat::ForEach(src) => {
                let items = match self.renderer(run).render_value(src) {
                    Ok(Value::Array(items)) => items,
                    Ok(other) => {
                        return fail(
                            run,
                            a,
                            Step::new(p, "repeat", json!({"for_each": src})),
                            format!("for_each must give a list, got {other}"),
                        );
                    }
                    Err(e) => {
                        return fail(
                            run,
                            a,
                            Step::new(p, "repeat", json!({"for_each": src})),
                            format!("for_each: {e}"),
                        );
                    }
                };
                if items.len() as u64 > crate::model::MAX_REPEAT {
                    return too_many();
                }
                dry_note(run, &format!("repeats for each of {} items", items.len()));
                let take = if run.dry { items.len().min(1) } else { items.len() };
                for (i, item) in items.iter().take(take).enumerate() {
                    n += 1;
                    Self::set_repeat(run, n, Some(i + 1 == items.len()), Some(item));
                    self.exec(sequence, seq.clone(), run).await?;
                    tokio::task::yield_now().await;
                }
            }
        }
        run.push(Step::new(p, "repeat", json!({"passes": n})));
        Ok(())
    }
}

/// A calendar's events, each shaped like a calendar entity's attributes: as they were, as they
/// are, and those coming up (see [`Inner::calendars`] and [`Upcoming`]).
pub(crate) type Calendars<'a> = &'a dyn Fn(&str) -> Vec<Map<String, Value>>;

/// A calendar's events in the next [`CALENDAR_AHEAD_MINUTES`], as `calendar.get_events` gave
/// them. A calendar entity's attributes show only its current or next event, so of two
/// overlapping events only one would fire; asking the calendar sees every one. Calendars without
/// `calendar.get_events` (or when it fails) still fire from their attributes.
struct Upcoming {
    fetched: DateTime<Utc>,
    offsets: (i64, i64),
    events: Vec<Map<String, Value>>,
}

/// How far ahead a calendar's events are fetched.
pub const CALENDAR_AHEAD_MINUTES: i64 = 30;
/// How often they're fetched again (and whenever the calendar entity changes).
pub const CALENDAR_REFRESH_MINUTES: i64 = 15;

/// `calendar.get_events`'s answer for `entity_id` (`{entity_id: {events: [...]}}`), shaped like
/// calendar attributes.
fn events_from_response(v: &Value, entity_id: &str) -> Vec<Map<String, Value>> {
    let Some(events) = v.get(entity_id).and_then(|c| c.get("events")).and_then(Value::as_array) else {
        return Vec::new();
    };
    if events.len() > runewatt_core::calendar::MAX_EVENTS {
        tracing::warn!("Calendar provider exceeded the automation event limit");
        return Vec::new();
    }
    events
        .iter()
        .filter_map(|ev| {
            let start = ev.get("start")?.as_str()?;
            let end = ev.get("end")?.as_str()?;
            let mut a = Map::new();
            a.insert("message".into(), ev.get("summary").cloned().unwrap_or(Value::Null));
            a.insert("start_time".into(), json!(start));
            a.insert("end_time".into(), json!(end));
            a.insert("all_day".into(), json!(start.len() == 10));
            a.insert("description".into(), ev.get("description").cloned().unwrap_or(Value::Null));
            a.insert("location".into(), ev.get("location").cloned().unwrap_or(Value::Null));
            for key in ["uid", "recurrence_id", "time_zone"] {
                if let Some(value) = ev.get(key) {
                    a.insert(key.into(), value.clone());
                }
            }
            Some(a)
        })
        .collect()
}

/// Every event of a calendar trigger that starts (or ends) between `last` (exclusive) and `now`
/// (inclusive), once each even when both the attributes and the fetched events have it.
pub(crate) fn calendar_hits(
    kind: &TriggerKind,
    last: DateTime<Utc>,
    now: DateTime<Utc>,
    tz: &Tz,
    cal: Calendars<'_>,
) -> Vec<(String, Map<String, Value>)> {
    let TriggerKind::Calendar { entity_id, event, offset } = kind else { return Vec::new() };
    let key = if *event == CalendarEdge::Start { "start_time" } else { "end_time" };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for a in cal(entity_id) {
        let zone = a.get("time_zone").and_then(Value::as_str).and_then(|s| s.parse::<Tz>().ok()).unwrap_or(*tz);
        let Some(at) = calendar_time(a.get(key), &zone)
            .and_then(|t| Cd::try_seconds(*offset).and_then(|d| t.checked_add_signed(d)))
        else {
            continue;
        };
        if at <= last || at > now {
            continue;
        }
        let summary = a.get("message").and_then(Value::as_str).unwrap_or("an event").to_owned();
        let identity = if let Some(uid) = a.get("uid").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            json!([uid, a.get("recurrence_id"), at]).to_string()
        } else {
            json!([
                at,
                summary,
                calendar_time(a.get("start_time"), &zone),
                calendar_time(a.get("end_time"), &zone),
                a.get("description").and_then(Value::as_str).unwrap_or(""),
                a.get("location").and_then(Value::as_str).unwrap_or("")
            ])
            .to_string()
        };
        if !seen.insert(identity) {
            continue;
        }
        let off = if *offset != 0 { format!(" ({offset:+}s)") } else { String::new() };
        let mut vars = Map::new();
        vars.insert("event".into(), json!(event.as_str()));
        vars.insert("offset".into(), json!(offset));
        vars.insert("entity_id".into(), json!(entity_id));
        vars.insert("calendar_event".into(), calendar_event(&a));
        out.push((format!("{summary} on {entity_id} {}s{off}", event.as_str()), vars));
    }
    out
}

/// A calendar attribute time: RFC 3339, or local `YYYY-MM-DD HH:MM:SS` (what HA shows), or a
/// date (all-day events, from local midnight).
fn calendar_time(v: Option<&Value>, tz: &Tz) -> Option<DateTime<Utc>> {
    let s = v?.as_str()?.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(t.with_timezone(&Utc));
    }
    let naive = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"))
        .ok()
        .or_else(|| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)))?;
    tz.from_local_datetime(&naive).earliest().map(|x| x.with_timezone(&Utc))
}

/// `trigger.calendar_event`: the event's summary, times and details.
fn calendar_event(a: &Map<String, Value>) -> Value {
    json!({
        "summary": a.get("message"),
        "start": a.get("start_time"),
        "end": a.get("end_time"),
        "all_day": a.get("all_day").and_then(Value::as_bool).unwrap_or(false),
        "description": a.get("description"),
        "location": a.get("location"),
        "uid": a.get("uid"),
        "recurrence_id": a.get("recurrence_id"),
        "time_zone": a.get("time_zone"),
    })
}

/// Did a clock trigger (time, time_pattern, sun, calendar) go off between `last` (exclusive)
/// and `now` (inclusive)? Returns what happened, and extra `trigger` variables. `look` gives
/// the states time triggers take their moments from.
#[allow(clippy::too_many_arguments, reason = "the window, the place, and what calendars and entities hold")]
pub(crate) fn clock_hit(
    kind: &TriggerKind,
    last: DateTime<Utc>,
    now: DateTime<Utc>,
    tz: &Tz,
    lat: f64,
    lon: f64,
    cal: Calendars<'_>,
    look: triggers::Look<'_>,
) -> Option<(String, Map<String, Value>)> {
    let today = now.with_timezone(tz).date_naive();
    let days: Vec<NaiveDate> = [today.pred_opt(), Some(today), today.succ_opt()].into_iter().flatten().collect();
    let crossed = |t: DateTime<Utc>| t > last && t <= now;
    if matches!(kind, TriggerKind::Calendar { .. }) {
        return calendar_hits(kind, last, now, tz, cal).into_iter().next();
    }
    let hit = match kind {
        TriggerKind::Time { at, entities } => {
            let fixed = at.iter().find(|a| days.iter().any(|d| local_at(tz, *d, **a).is_some_and(crossed)));
            match fixed {
                Some(a) => Some(format!("it is {}", a.format("%H:%M:%S"))),
                None => return crate::time_at::hit(entities, look, last, now, tz),
            }
        }
        TriggerKind::TimePattern { hours, minutes, seconds } => {
            let from = (last.timestamp() + 1).max(now.timestamp() - 3600);
            (from..=now.timestamp())
                .filter_map(|s| Utc.timestamp_opt(s, 0).single())
                .map(|s| s.with_timezone(tz))
                .find(|l| hours.matches(l.hour()) && minutes.matches(l.minute()) && seconds.matches(l.second()))
                .map(|l| format!("time pattern matched at {}", l.format("%H:%M:%S")))
        }
        TriggerKind::Sun { event, offset } => days
            .iter()
            .filter_map(|d| sun::event_on(*d, lat, lon, *event))
            .map(|x| x + Cd::seconds(*offset))
            .find(|x| crossed(*x))
            .map(|x| {
                format!(
                    "{}{} at {}",
                    event.as_str(),
                    if *offset != 0 { format!(" {offset:+}s") } else { String::new() },
                    x.with_timezone(tz).format("%H:%M:%S")
                )
            }),
        _ => None,
    };
    hit.map(|d| (d, Map::new()))
}

/// When `kind` next fires after `now` by the clock alone (time, time_pattern and sun triggers;
/// a time_pattern only within [`CLOCK_LOOK`]), and how often the clock task must look at the
/// clock while it is on. Matches what [`clock_hit`] finds as the clock passes each moment.
fn clock_due(
    kind: &TriggerKind,
    now: DateTime<Utc>,
    tz: &Tz,
    lat: f64,
    lon: f64,
    look: triggers::Look<'_>,
) -> (Option<DateTime<Utc>>, Option<Cd>) {
    let days = || {
        let today = now.with_timezone(tz).date_naive();
        let tomorrow = today.succ_opt();
        [today.pred_opt(), Some(today), tomorrow, tomorrow.and_then(|d| d.succ_opt())].into_iter().flatten()
    };
    let at = match kind {
        TriggerKind::Time { at, entities } => at
            .iter()
            .filter_map(|a| days().filter_map(|d| local_at(tz, d, *a)).find(|x| *x > now))
            .chain(crate::time_at::due(entities, look, now, tz))
            .min(),
        TriggerKind::TimePattern { hours, minutes, seconds } => (now.timestamp() + 1..=(now + CLOCK_LOOK).timestamp())
            .filter_map(|s| Utc.timestamp_opt(s, 0).single())
            .find(|s| {
                let l = s.with_timezone(tz);
                hours.matches(l.hour()) && minutes.matches(l.minute()) && seconds.matches(l.second())
            }),
        TriggerKind::Sun { event, offset } => days()
            .filter_map(|d| sun::event_on(d, lat, lon, *event))
            .map(|x| x + Cd::seconds(*offset))
            .filter(|x| *x > now)
            .min(),
        TriggerKind::Calendar { .. } => return (None, Some(Cd::seconds(1))),
        _ => return (None, None),
    };
    (at, Some(CLOCK_LOOK))
}

fn finish(t: &Arc<Mutex<Trace>>, r: Flow) {
    let mut t = t.lock();
    match r {
        Ok(()) => t.finish(Outcome::Finished, None),
        Err(End::Stopped(o, m)) => t.finish(o, m),
    }
}

/// Notices the wall clock jumping: between two looks it moved by more (or less) than the
/// monotonic clock, which only ever counts time that really passed.
pub(crate) struct ClockWatch {
    wall: DateTime<Utc>,
    mono: std::time::Instant,
}

impl ClockWatch {
    /// Smaller differences are ordinary drift, or a tick that ran late.
    const SLACK: chrono::Duration = chrono::Duration::seconds(30);

    pub(crate) fn new(wall: DateTime<Utc>, mono: std::time::Instant) -> Self {
        Self { wall, mono }
    }

    /// How far the wall clock jumped since the last look, if it did.
    pub(crate) fn observe(&mut self, wall: DateTime<Utc>, mono: std::time::Instant) -> Option<chrono::Duration> {
        let passed =
            chrono::Duration::from_std(mono.saturating_duration_since(self.mono)).unwrap_or(chrono::Duration::zero());
        let jump = (wall - self.wall) - passed;
        self.wall = wall;
        self.mono = mono;
        (jump.abs() > Self::SLACK).then_some(jump)
    }
}
