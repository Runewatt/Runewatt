//! Templates: a sandboxed subset of Home Assistant's Jinja, on minijinja.
//!
//! What a template can do is bounded:
//! * **time and memory**: every render has a fuel budget ([`FUEL`]), a recursion limit and an
//!   output cap ([`MAX_OUTPUT`]). There are no loaders, so `include` / `import` fail;
//! * **what it reads**: every state lookup goes through the automation's permissions
//!   ([`CanRead`]). Reading an entity it may not read is an error; iterating a domain skips
//!   what it may not read. Entities named literally are found when it's saved
//!   ([`references`]) and become part of the automation's least scopes;
//! * **no side effects**: templates compute values; only actions change things.
//!
//! Supported: `states('x')`, `states.light.porch.state` / `.attributes` / `.last_changed`,
//! iterating `states` or `states.light`, `is_state`, `state_attr`, `is_state_attr`,
//! `has_value`, `now()`, `utcnow()`, `today_at()`, `as_datetime`, `as_timestamp`, `as_local`,
//! `iif`, `float` / `int` / `bool` with defaults, `is_number`, `from_json` / `tojson`,
//! `regex_match` / `regex_search` / `regex_replace`, `timestamp_local` / `timestamp_utc` /
//! `timestamp_custom`, the area, floor, label and device functions ([`registry`]), and
//! minijinja's built-in filters and tests. Datetimes compare with each other; for arithmetic use
//! `as_timestamp(now()) - as_timestamp(x)` (seconds).

mod registry;

use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use minijinja::value::{Enumerator, Kwargs, Object, ObjectRepr};
use minijinja::{AutoEscape, Environment, Error, ErrorKind, UndefinedBehavior, Value as MV};
use parking_lot::Mutex;
use runewatt_core::{Registries, State, StateMachine};
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::{Arc, LazyLock};

/// Instructions (roughly) one render may run.
pub const FUEL: u64 = 100_000;
/// Longest output of one render (bytes).
pub const MAX_OUTPUT: usize = 16 * 1024;
const RECURSION: usize = 32;
/// Largest compiled regex a template may build.
const MAX_REGEX: usize = 1 << 18;
/// Regexes kept compiled, by pattern; past this many, the cache starts again.
const REGEX_CACHE: usize = 256;

/// Does this string contain a template?
pub fn is_template(s: &str) -> bool {
    s.contains("{{") || s.contains("{%") || s.contains("{#")
}

/// Does any string in this value contain a template?
pub fn has_template(v: &Value) -> bool {
    match v {
        Value::String(s) => is_template(s),
        Value::Array(a) => a.iter().any(has_template),
        Value::Object(m) => m.values().any(has_template),
        _ => false,
    }
}

/// May the automation read this entity?
pub type CanRead = Arc<dyn Fn(&str) -> bool + Send + Sync>;

pub fn allow_all() -> CanRead {
    Arc::new(|_| true)
}

/// What a render read, so template triggers know when to look again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub entities: BTreeSet<String>,
    /// Domains it iterated (`states.light`).
    pub domains: BTreeSet<String>,
    /// It iterated every state.
    pub all: bool,
    /// It asked for the time (re-render as time passes).
    pub now: bool,
}

impl Seen {
    pub fn cares_about(&self, entity_id: &str) -> bool {
        self.all
            || self.entities.contains(entity_id)
            || entity_id.split_once('.').is_some_and(|(d, _)| self.domains.contains(d))
    }
}

/// Where templates read states from.
pub struct Reader {
    /// `None` = only `overrides` exist (a replay of history).
    pub states: Option<Arc<StateMachine>>,
    pub overrides: HashMap<String, Arc<State>>,
    pub can_read: CanRead,
    pub now: DateTime<Utc>,
    pub tz: Tz,
    seen: Mutex<Seen>,
    /// Where area, floor, label and device lookups go; `None` finds nothing.
    registry: Option<registry::View>,
}

impl fmt::Debug for Reader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reader").field("now", &self.now).finish()
    }
}

fn denied(entity_id: &str) -> Error {
    Error::new(ErrorKind::InvalidOperation, format!("{entity_id} isn't covered by this automation's permissions"))
}

impl Reader {
    pub fn new(
        states: Option<Arc<StateMachine>>,
        overrides: HashMap<String, Arc<State>>,
        can_read: CanRead,
        now: DateTime<Utc>,
        tz: Tz,
    ) -> Self {
        Self { states, overrides, can_read, now, tz, seen: Mutex::new(Seen::default()), registry: None }
    }

    /// Look areas, floors, labels and devices up in `registries`. `sees_all`: the reader may know
    /// every one (`registry:read`, or it reads every entity); otherwise only those its readable
    /// entities are on, in or have.
    pub fn with_registries(mut self, registries: Registries, sees_all: bool) -> Self {
        self.registry = Some(registry::View::new(registries, sees_all));
        self
    }

    /// A reader with nothing in it (checking templates when saving).
    pub fn empty() -> Self {
        Self::new(None, HashMap::new(), allow_all(), Utc::now(), Tz::UTC)
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().clone()
    }

    fn get(&self, entity_id: &str) -> Result<Option<Arc<State>>, Error> {
        let e = entity_id.trim().to_lowercase();
        if !(self.can_read)(&e) {
            return Err(denied(&e));
        }
        self.seen.lock().entities.insert(e.clone());
        Ok(self.overrides.get(&e).cloned().or_else(|| self.states.as_ref().and_then(|s| s.get_str(&e))))
    }

    /// Readable states, in one domain or all.
    fn list(&self, domain: Option<&str>) -> Vec<Arc<State>> {
        {
            let mut seen = self.seen.lock();
            match domain {
                Some(d) => {
                    seen.domains.insert(d.to_owned());
                }
                None => seen.all = true,
            }
        }
        let mut out: HashMap<String, Arc<State>> = HashMap::new();
        if let Some(sm) = &self.states {
            for s in sm.all() {
                out.insert(s.entity_id.to_string(), s);
            }
        }
        for (k, s) in &self.overrides {
            out.insert(k.clone(), s.clone());
        }
        let mut v: Vec<Arc<State>> = out
            .into_values()
            .filter(|s| domain.is_none_or(|d| s.entity_id.domain() == d) && (self.can_read)(s.entity_id.as_str()))
            .collect();
        v.sort_by(|a, b| a.entity_id.as_str().cmp(b.entity_id.as_str()));
        v
    }

    fn local(&self, t: DateTime<Utc>) -> DateTime<Tz> {
        t.with_timezone(&self.tz)
    }

    fn mark_now(&self) {
        self.seen.lock().now = true;
    }
}

// ---------------------------------------------------------------- objects

#[derive(Debug)]
struct States(Arc<Reader>);

impl Object for States {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Iterable
    }
    fn get_value(self: &Arc<Self>, key: &MV) -> Option<MV> {
        let d = key.as_str()?;
        Some(MV::from_object(Domain(self.0.clone(), d.to_owned())))
    }
    fn enumerate(self: &Arc<Self>) -> Enumerator {
        let r = self.0.clone();
        Enumerator::Iter(Box::new(r.list(None).into_iter().map(state_value)))
    }
    fn call(self: &Arc<Self>, _state: &mut minijinja::State<'_, '_>, args: &[MV]) -> Result<MV, Error> {
        let e = args
            .first()
            .and_then(MV::as_str)
            .ok_or_else(|| Error::new(ErrorKind::MissingArgument, "states() needs an entity id"))?;
        Ok(MV::from(self.0.get(e)?.map_or_else(|| "unknown".to_owned(), |s| s.state.clone())))
    }
    fn render(self: &Arc<Self>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<states>")
    }
}

#[derive(Debug)]
struct Domain(Arc<Reader>, String);

impl Object for Domain {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Iterable
    }
    fn get_value(self: &Arc<Self>, key: &MV) -> Option<MV> {
        let o = key.as_str()?;
        match self.0.get(&format!("{}.{o}", self.1)) {
            Ok(Some(s)) => Some(state_value(s)),
            Ok(None) => None,
            Err(e) => Some(MV::from(e)),
        }
    }
    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Iter(Box::new(self.0.list(Some(&self.1)).into_iter().map(state_value)))
    }
    fn render(self: &Arc<Self>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<states.{}>", self.1)
    }
}

#[derive(Debug)]
struct StateObj(Arc<State>, Tz);

fn state_value(s: Arc<State>) -> MV {
    MV::from_object(StateObj(s, Tz::UTC))
}

const STATE_KEYS: &[&str] = &[
    "entity_id",
    "state",
    "attributes",
    "last_changed",
    "last_updated",
    "last_reported",
    "domain",
    "object_id",
    "name",
];

impl Object for StateObj {
    fn get_value(self: &Arc<Self>, key: &MV) -> Option<MV> {
        let s = &self.0;
        let dt = |t: DateTime<Utc>| MV::from_object(Dt(t.with_timezone(&self.1)));
        Some(match key.as_str()? {
            "entity_id" => MV::from(s.entity_id.as_str()),
            "state" => MV::from(s.state.as_str()),
            "attributes" => MV::from(minijinja::value::Serde(&s.attributes)),
            "last_changed" => dt(s.last_changed),
            "last_updated" => dt(s.last_updated),
            "last_reported" => dt(s.last_reported),
            "domain" => MV::from(s.entity_id.domain()),
            "object_id" => MV::from(s.entity_id.object_id()),
            "name" => {
                MV::from(s.attributes.get("friendly_name").and_then(Value::as_str).unwrap_or(s.entity_id.object_id()))
            }
            "context" => MV::from(minijinja::value::Serde(&s.context)),
            _ => return None,
        })
    }
    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Str(STATE_KEYS)
    }
    fn render(self: &Arc<Self>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<state {}={}>", self.0.entity_id, self.0.state)
    }
}

/// A datetime, like Python's (the parts HA templates use).
#[derive(Debug, Clone)]
struct Dt(DateTime<Tz>);

impl Object for Dt {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }
    fn get_value(self: &Arc<Self>, key: &MV) -> Option<MV> {
        let t = &self.0;
        Some(MV::from(match key.as_str()? {
            "year" => t.year() as i64,
            "month" => t.month() as i64,
            "day" => t.day() as i64,
            "hour" => t.hour() as i64,
            "minute" => t.minute() as i64,
            "second" => t.second() as i64,
            "microsecond" => (t.nanosecond() / 1000) as i64,
            _ => return None,
        }))
    }
    fn call_method(
        self: &Arc<Self>,
        _state: &mut minijinja::State<'_, '_>,
        method: &str,
        args: &[MV],
    ) -> Result<MV, Error> {
        let t = &self.0;
        Ok(match method {
            "timestamp" => MV::from(t.timestamp_micros() as f64 / 1e6),
            "isoformat" => MV::from(t.to_rfc3339()),
            "weekday" => MV::from(t.weekday().num_days_from_monday() as i64),
            "isoweekday" => MV::from(t.weekday().number_from_monday() as i64),
            "date" => MV::from(t.format("%Y-%m-%d").to_string()),
            "time" => MV::from(t.format("%H:%M:%S").to_string()),
            "strftime" => {
                let f = args
                    .first()
                    .and_then(MV::as_str)
                    .ok_or_else(|| Error::new(ErrorKind::MissingArgument, "strftime needs a format"))?;
                strftime(t, f)?
            }
            "replace" => {
                let kw: Kwargs = args
                    .last()
                    .cloned()
                    .map(Kwargs::try_from)
                    .transpose()?
                    .unwrap_or_else(|| Kwargs::from_iter(std::iter::empty::<(&str, MV)>()));
                let get = |k: &str, cur: u32| -> Result<u32, Error> { Ok(kw.get::<Option<u32>>(k)?.unwrap_or(cur)) };
                let (h, m, s, us) = (
                    get("hour", t.hour())?,
                    get("minute", t.minute())?,
                    get("second", t.second())?,
                    get("microsecond", t.nanosecond() / 1000)?,
                );
                kw.assert_all_used()?;
                let nt = NaiveTime::from_hms_micro_opt(h, m, s, us)
                    .ok_or_else(|| Error::new(ErrorKind::InvalidOperation, "replace: invalid time"))?;
                let local =
                    t.timezone().from_local_datetime(&t.date_naive().and_time(nt)).earliest().ok_or_else(|| {
                        Error::new(ErrorKind::InvalidOperation, "replace: that time doesn't exist today")
                    })?;
                MV::from_object(Dt(local))
            }
            _ => return Err(Error::from(ErrorKind::UnknownMethod)),
        })
    }
    fn custom_cmp(self: &Arc<Self>, other: &minijinja::value::DynObject) -> Option<Ordering> {
        other.downcast_ref::<Dt>().map(|o| self.0.cmp(&o.0))
    }
    fn render(self: &Arc<Self>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.format("%Y-%m-%d %H:%M:%S%.6f%:z"))
    }
}

fn strftime(t: &DateTime<Tz>, f: &str) -> Result<MV, Error> {
    use std::fmt::Write;
    let mut out = String::new();
    write!(out, "{}", t.format(f))
        .map_err(|_| Error::new(ErrorKind::InvalidOperation, format!("bad strftime format {f:?}")))?;
    Ok(MV::from(out))
}

// ---------------------------------------------------------------- helpers

fn to_f64(v: &MV) -> Option<f64> {
    if v.is_number() {
        return f64::try_from(v.clone()).ok();
    }
    v.as_str().and_then(|s| s.trim().parse::<f64>().ok()).filter(|x| x.is_finite())
}

fn no_default(what: &str, v: &MV) -> Error {
    Error::new(ErrorKind::InvalidOperation, format!("{what}: can't convert {v} and no default was given"))
}

fn parse_dt(r: &Reader, v: &MV) -> Option<DateTime<Tz>> {
    if let Some(d) = v.downcast_object_ref::<Dt>() {
        return Some(d.0);
    }
    if let Some(x) = to_f64(v).filter(|_| v.is_number()) {
        return Utc.timestamp_micros((x * 1e6) as i64).single().map(|t| r.local(t));
    }
    let s = v.as_str()?.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(r.local(t.with_timezone(&Utc)));
    }
    for f in ["%Y-%m-%d %H:%M:%S%.f%:z", "%Y-%m-%d %H:%M:%S%:z"] {
        if let Ok(t) = DateTime::parse_from_str(s, f) {
            return Some(r.local(t.with_timezone(&Utc)));
        }
    }
    for f in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(n) = chrono::NaiveDateTime::parse_from_str(s, f) {
            return r.tz.from_local_datetime(&n).earliest();
        }
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .and_then(|d| r.tz.from_local_datetime(&d.and_time(NaiveTime::MIN)).earliest())
}

/// `run`'s result, its time charged to the render as a unit of fuel per microsecond: what a
/// regex costs to run grows with the text it's run on (v0.4 review).
fn charged<T>(state: &minijinja::State<'_, '_>, run: impl FnOnce() -> T) -> Result<T, Error> {
    let started = std::time::Instant::now();
    let out = run();
    state.consume_fuel(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX).max(1))?;
    Ok(out)
}

/// `pattern`, compiled. Compiled ones are kept, and compiling a new one costs the render a unit of
/// fuel per microsecond it took (at least 100): one render's fuel buys about a tenth of a second
/// of compiling. Otherwise a loop over a pattern, or over many, ran for many seconds within its
/// fuel (v0.4 review).
fn regex(state: &minijinja::State<'_, '_>, pattern: &str, ignorecase: bool) -> Result<regex::Regex, Error> {
    static CACHE: LazyLock<Mutex<HashMap<(String, bool), regex::Regex>>> = LazyLock::new(Default::default);
    let key = (pattern.to_owned(), ignorecase);
    if let Some(re) = CACHE.lock().get(&key) {
        return Ok(re.clone());
    }
    let started = std::time::Instant::now();
    let built = regex::RegexBuilder::new(pattern).case_insensitive(ignorecase).size_limit(MAX_REGEX).build();
    let took = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    state.consume_fuel(took.max(100))?;
    let re = built.map_err(|e| Error::new(ErrorKind::InvalidOperation, format!("bad regex: {e}")))?;
    let mut cache = CACHE.lock();
    if cache.len() >= REGEX_CACHE {
        cache.clear();
    }
    cache.insert(key, re.clone());
    Ok(re)
}

fn json_to_mv(v: &Value) -> MV {
    MV::from(minijinja::value::Serde(v))
}

fn mv_to_json(v: &MV) -> Result<Value, String> {
    if v.is_undefined() {
        return Ok(Value::Null);
    }
    if v.as_object().is_some() && v.downcast_object_ref::<Dt>().is_some() {
        return Ok(Value::String(v.to_string()));
    }
    serde_json::to_value(v).map_err(|e| format!("the result can't be used as a value: {e}"))
}

/// HA's rule for "is this rendered result true?".
pub fn truthy_str(s: &str) -> bool {
    let t = s.trim().to_lowercase();
    matches!(t.as_str(), "true" | "yes" | "on" | "enable" | "1") || t.parse::<f64>().is_ok_and(|n| n != 0.0)
}

fn build_env(r: &Arc<Reader>) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_fuel(Some(FUEL));
    env.set_recursion_limit(RECURSION);
    env.set_undefined_behavior(UndefinedBehavior::Chainable);
    env.set_auto_escape_callback(|_| AutoEscape::None);
    env.add_global("states", MV::from_object(States(r.clone())));

    let rr = r.clone();
    env.add_function("is_state", move |e: String, s: MV| -> Result<bool, Error> {
        let Some(st) = rr.get(&e)? else { return Ok(false) };
        Ok(match s.as_str() {
            Some(x) => st.state == x,
            None => s.try_iter().map(|mut it| it.any(|x| x.as_str() == Some(st.state.as_str()))).unwrap_or(false),
        })
    });
    let rr = r.clone();
    env.add_function("state_attr", move |e: String, a: String| -> Result<MV, Error> {
        Ok(rr.get(&e)?.and_then(|s| s.attributes.get(&a).map(json_to_mv)).unwrap_or(MV::from(())))
    });
    let rr = r.clone();
    env.add_function("is_state_attr", move |e: String, a: String, v: MV| -> Result<bool, Error> {
        Ok(rr.get(&e)?.and_then(|s| s.attributes.get(&a).map(json_to_mv)).is_some_and(|x| x == v))
    });
    let rr = r.clone();
    env.add_function("has_value", move |e: String| -> Result<bool, Error> {
        Ok(rr.get(&e)?.is_some_and(|s| s.state != "unknown" && s.state != "unavailable"))
    });
    let rr = r.clone();
    env.add_function("now", move || {
        rr.mark_now();
        MV::from_object(Dt(rr.local(rr.now)))
    });
    let rr = r.clone();
    env.add_function("utcnow", move || {
        rr.mark_now();
        MV::from_object(Dt(rr.now.with_timezone(&Tz::UTC)))
    });
    let rr = r.clone();
    env.add_function("today_at", move |t: Option<String>| -> Result<MV, Error> {
        rr.mark_now();
        let t = t.unwrap_or_else(|| "00:00".into());
        let nt = NaiveTime::parse_from_str(t.trim(), "%H:%M:%S")
            .or_else(|_| NaiveTime::parse_from_str(t.trim(), "%H:%M"))
            .map_err(|_| {
                Error::new(ErrorKind::InvalidOperation, format!("today_at: {t:?} isn't a time like \"22:00\""))
            })?;
        let today = rr.local(rr.now).date_naive();
        rr.tz
            .from_local_datetime(&today.and_time(nt))
            .earliest()
            .map(|x| MV::from_object(Dt(x)))
            .ok_or_else(|| Error::new(ErrorKind::InvalidOperation, "today_at: that time doesn't exist today"))
    });
    let rr = r.clone();
    env.add_function("as_datetime", move |v: MV, default: Option<MV>| -> Result<MV, Error> {
        match parse_dt(&rr, &v) {
            Some(t) => Ok(MV::from_object(Dt(t))),
            None => default.ok_or_else(|| no_default("as_datetime", &v)),
        }
    });
    let rr = r.clone();
    let as_ts = move |v: MV, default: Option<MV>| -> Result<MV, Error> {
        match parse_dt(&rr, &v) {
            Some(t) => Ok(MV::from(t.timestamp_micros() as f64 / 1e6)),
            None => default.ok_or_else(|| no_default("as_timestamp", &v)),
        }
    };
    env.add_function("as_timestamp", as_ts.clone());
    env.add_filter("as_timestamp", as_ts);
    let rr = r.clone();
    let as_local = move |v: MV| -> Result<MV, Error> {
        parse_dt(&rr, &v)
            .map(|t| MV::from_object(Dt(t.with_timezone(&rr.tz))))
            .ok_or_else(|| no_default("as_local", &v))
    };
    env.add_function("as_local", as_local.clone());
    env.add_filter("as_local", as_local);

    let iif = |c: MV, t: Option<MV>, f: Option<MV>, n: Option<MV>| -> MV {
        if (c.is_none() || c.is_undefined())
            && let Some(n) = n
        {
            return n;
        }
        if c.is_true() { t.unwrap_or(MV::from(true)) } else { f.unwrap_or(MV::from(false)) }
    };
    env.add_function("iif", iif);
    env.add_filter("iif", iif);
    let float = |v: MV, default: Option<MV>| -> Result<MV, Error> {
        match to_f64(&v) {
            Some(x) => Ok(MV::from(x)),
            None => default.ok_or_else(|| no_default("float", &v)),
        }
    };
    env.add_function("float", float);
    env.add_filter("float", float);
    let int = |v: MV, default: Option<MV>| -> Result<MV, Error> {
        match to_f64(&v) {
            Some(x) if x.abs() < 9e15 => Ok(MV::from(x.trunc() as i64)),
            _ => default.ok_or_else(|| no_default("int", &v)),
        }
    };
    env.add_function("int", int);
    env.add_filter("int", int);
    let boolean = |v: MV, default: Option<MV>| -> Result<MV, Error> {
        if let Ok(b) = bool::try_from(v.clone()) {
            return Ok(MV::from(b));
        }
        let s = v.to_string().trim().to_lowercase();
        match s.as_str() {
            "true" | "yes" | "on" | "enable" | "1" => Ok(MV::from(true)),
            "false" | "no" | "off" | "disable" | "0" | "none" => Ok(MV::from(false)),
            _ => default.ok_or_else(|| no_default("bool", &v)),
        }
    };
    env.add_function("bool", boolean);
    env.add_filter("bool", boolean);
    let is_number = |v: MV| -> bool { to_f64(&v).is_some() };
    env.add_function("is_number", is_number);
    env.add_filter("is_number", is_number);
    env.add_filter("from_json", |s: String| -> Result<MV, Error> {
        serde_json::from_str::<Value>(&s)
            .map(|v| json_to_mv(&v))
            .map_err(|e| Error::new(ErrorKind::InvalidOperation, format!("from_json: {e}")))
    });
    env.add_filter(
        "regex_match",
        |st: &minijinja::State<'_, '_>, s: String, p: String, ignorecase: Option<bool>| -> Result<bool, Error> {
            let re = regex(st, &format!("^(?:{p})"), ignorecase.unwrap_or(false))?;
            charged(st, || re.is_match(&s))
        },
    );
    env.add_filter(
        "regex_search",
        |st: &minijinja::State<'_, '_>, s: String, p: String, ignorecase: Option<bool>| -> Result<bool, Error> {
            let re = regex(st, &p, ignorecase.unwrap_or(false))?;
            charged(st, || re.is_match(&s))
        },
    );
    env.add_filter(
        "regex_replace",
        |st: &minijinja::State<'_, '_>,
         s: String,
         find: Option<String>,
         replace: Option<String>,
         ignorecase: Option<bool>|
         -> Result<String, Error> {
            let re = regex(st, &find.unwrap_or_default(), ignorecase.unwrap_or(false))?;
            charged(st, || re.replace_all(&s, replace.unwrap_or_default().as_str()).into_owned())
        },
    );
    let rr = r.clone();
    env.add_filter("timestamp_local", move |v: MV| -> Result<String, Error> {
        let t = to_f64(&v)
            .and_then(|x| Utc.timestamp_micros((x * 1e6) as i64).single())
            .ok_or_else(|| no_default("timestamp_local", &v))?;
        Ok(rr.local(t).to_rfc3339())
    });
    env.add_filter("timestamp_utc", |v: MV| -> Result<String, Error> {
        let t = to_f64(&v)
            .and_then(|x| Utc.timestamp_micros((x * 1e6) as i64).single())
            .ok_or_else(|| no_default("timestamp_utc", &v))?;
        Ok(t.to_rfc3339())
    });
    let rr = r.clone();
    env.add_filter("timestamp_custom", move |v: MV, f: Option<String>, local: Option<bool>| -> Result<MV, Error> {
        let t = to_f64(&v)
            .and_then(|x| Utc.timestamp_micros((x * 1e6) as i64).single())
            .ok_or_else(|| no_default("timestamp_custom", &v))?;
        let tz = if local.unwrap_or(true) { rr.tz } else { Tz::UTC };
        strftime(&t.with_timezone(&tz), &f.unwrap_or_else(|| "%Y-%m-%d %H:%M:%S".into()))
    });
    registry::add(&mut env, r);
    env
}

/// The source of a single-expression template (`"{{ x }}"`), whose value keeps its type.
fn single_expression(src: &str) -> Option<&str> {
    let t = src.trim();
    let inner = t.strip_prefix("{{")?.strip_suffix("}}")?;
    (!inner.contains("{{") && !inner.contains("}}") && !inner.contains("{%")).then_some(inner)
}

fn explain(e: &Error) -> String {
    let what = match e.kind() {
        ErrorKind::UnknownFunction => {
            " (Runewatt supports a subset of Home Assistant's template functions; see docs/automations.md)"
        }
        ErrorKind::UnknownFilter => " (see docs/automations.md for the supported filters)",
        ErrorKind::OutOfFuel => " (the template did too much work)",
        ErrorKind::TemplateNotFound | ErrorKind::BadInclude => " (templates can't include other templates)",
        _ => "",
    };
    let mut s = e.to_string();
    // minijinja's messages end with a location in "<string>"; keep the detail, drop the noise.
    if let Some(d) = e.detail() {
        s = format!("{}: {d}", e.kind());
    }
    format!("{s}{what}")
}

/// Renders templates for one run (or one check), with its variables.
pub struct Renderer {
    reader: Arc<Reader>,
    env: Environment<'static>,
    vars: MV,
}

impl Renderer {
    pub fn new(reader: Reader, vars: &Map<String, Value>) -> Self {
        let reader = Arc::new(reader);
        let env = build_env(&reader);
        Self { reader, env, vars: json_to_mv(&Value::Object(vars.clone())) }
    }

    pub fn seen(&self) -> Seen {
        self.reader.seen()
    }

    /// Render to text.
    pub fn render_str(&self, src: &str) -> Result<String, String> {
        let out = self.env.render_str(src, self.vars.clone()).map_err(|e| explain(&e))?;
        if out.len() > MAX_OUTPUT {
            return Err(format!("the result is longer than {} KiB", MAX_OUTPUT / 1024));
        }
        Ok(out)
    }

    /// A template's value: `"{{ x }}"` keeps x's type (a number, a list, …); anything else is
    /// rendered to text.
    pub fn eval(&self, src: &str) -> Result<Value, String> {
        let Some(expr) = single_expression(src) else { return self.render_str(src).map(Value::String) };
        let compiled = self.env.compile_expression(expr).map_err(|e| explain(&e))?;
        let v = compiled.eval(self.vars.clone()).map_err(|e| explain(&e))?;
        let j = mv_to_json(&v)?;
        if serde_json::to_vec(&j).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_OUTPUT {
            return Err(format!("the result is longer than {} KiB", MAX_OUTPUT / 1024));
        }
        Ok(j)
    }

    /// Render every template in a JSON value.
    pub fn render_value(&self, v: &Value) -> Result<Value, String> {
        Ok(match v {
            Value::String(s) if is_template(s) => self.eval(s)?,
            Value::Array(a) => Value::Array(a.iter().map(|x| self.render_value(x)).collect::<Result<_, _>>()?),
            Value::Object(m) => Value::Object(
                m.iter().map(|(k, x)| Ok((k.clone(), self.render_value(x)?))).collect::<Result<_, String>>()?,
            ),
            other => other.clone(),
        })
    }

    /// Is the template's result true (template conditions and triggers, `wait_template`)?
    pub fn truthy(&self, src: &str) -> Result<bool, String> {
        Ok(match self.eval(src)? {
            Value::Bool(b) => b,
            Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
            Value::String(s) => truthy_str(&s),
            Value::Null => false,
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
        })
    }
}

static CHECK_ENV: LazyLock<Environment<'static>> = LazyLock::new(|| build_env(&Arc::new(Reader::empty())));

/// Check a template when saving: syntax, and functions or filters that don't exist.
pub fn check(src: &str) -> Result<(), String> {
    if src.len() > MAX_OUTPUT {
        return Err(format!("templates are limited to {} KiB", MAX_OUTPUT / 1024));
    }
    let env = &*CHECK_ENV;
    let probe = match single_expression(src) {
        Some(expr) => env.compile_expression(expr).map_err(|e| explain(&e))?.eval(MV::from(())).map(|_| ()),
        None => env.template_from_str(src).map_err(|e| explain(&e))?.render(MV::from(())).map(|_| ()),
    };
    match probe {
        // Only mistakes that would fail every time count; others depend on the house.
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::UnknownFunction
                    | ErrorKind::UnknownFilter
                    | ErrorKind::UnknownTest
                    | ErrorKind::TemplateNotFound
                    | ErrorKind::BadInclude
            ) =>
        {
            Err(explain(&e))
        }
        _ => Ok(()),
    }
}

/// What a template names literally: entities it reads or targets, domains it iterates, and
/// whether it reads entities only known when it runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct References {
    pub entities: BTreeSet<String>,
    pub domains: BTreeSet<String>,
    pub all: bool,
    pub dynamic: bool,
}

static RE_CALL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r#"\b(states|is_state|state_attr|is_state_attr|has_value)\s*\(\s*(['"]([a-z0-9_]+\.[a-z0-9_]+)['"])?"#,
    )
    .expect("valid regex")
});
static RE_ATTR: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\bstates\.([a-z_][a-z0-9_]*)(\.([a-z0-9_]+))?").expect("valid regex"));
static RE_BARE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\bstates\b\s*([^.(\s]|$)").expect("valid regex"));
static RE_REGISTRY: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(&format!(r"\b({})\s*\(", registry::FUNCTIONS.join("|"))).expect("valid regex"));
static RE_QUOTED: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"['"]([a-z_][a-z0-9_]*\.[a-z0-9_]+)['"]"#).expect("valid regex"));

/// The entities and domains a template reads (for the automation's scopes).
pub fn references(src: &str) -> References {
    let mut r = References::default();
    for c in RE_CALL.captures_iter(src) {
        match c.get(3) {
            Some(e) => {
                r.entities.insert(e.as_str().to_owned());
            }
            None => r.dynamic = true,
        }
    }
    for c in RE_ATTR.captures_iter(src) {
        let d = c[1].to_owned();
        match c.get(3) {
            Some(o) => {
                r.entities.insert(format!("{d}.{}", o.as_str()));
            }
            None => {
                r.domains.insert(d);
            }
        }
    }
    if RE_BARE.is_match(src) {
        r.all = true;
    }
    // Which entities an area, floor, label or device reaches is only known when it runs.
    if RE_REGISTRY.is_match(src) {
        r.dynamic = true;
    }
    r
}

/// Entity ids quoted in a template (a templated target: `{{ 'light.a' if x else 'light.b' }}`).
pub fn quoted_entities(src: &str) -> BTreeSet<String> {
    RE_QUOTED.captures_iter(src).map(|c| c[1].to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_core::{EntityId, EventBus, SetStateOptions};
    use serde_json::json;

    fn house() -> Arc<StateMachine> {
        let sm = Arc::new(StateMachine::new(EventBus::new()));
        let set = |e: &str, s: &str, a: Value| {
            sm.set(
                EntityId::new(e).unwrap(),
                s,
                a.as_object().cloned().unwrap_or_default(),
                SetStateOptions::default(),
            )
            .unwrap();
        };
        set("light.porch", "on", json!({"brightness": 128, "friendly_name": "Porch"}));
        set("light.hall", "off", json!({}));
        set("sensor.temp", "21.5", json!({"unit_of_measurement": "°C"}));
        set("lock.front", "locked", json!({}));
        sm
    }

    fn renderer(can: CanRead) -> Renderer {
        let tz: Tz = "Europe/Amsterdam".parse().unwrap();
        let now = Utc.with_ymd_and_hms(2026, 11, 27, 21, 30, 0).unwrap();
        let vars = json!({"trigger": {"entity_id": "light.porch", "to_state": {"state": "on"}}, "n": 3});
        Renderer::new(Reader::new(Some(house()), HashMap::new(), can, now, tz), vars.as_object().unwrap())
    }

    /// Regexes are compiled once and their compiling is charged: a loop over a slow pattern, or
    /// over a new pattern each time, runs out of fuel in a fraction of a second, not after tens
    /// of seconds (v0.4 review).
    #[test]
    fn regexes_cost_fuel_to_compile() {
        let r = renderer(allow_all());
        for src in [
            r"{% for i in range(100000) %}{% if 'x' | regex_match('\w{3}') %}{% endif %}{% endfor %}",
            r"{% for i in range(100000) %}{% if 'x' | regex_search('[a-z]{3000}' ~ i) %}{% endif %}{% endfor %}",
        ] {
            let t = std::time::Instant::now();
            let out = r.render_str(src);
            assert!(out.is_err(), "{out:?}");
            assert!(t.elapsed() < std::time::Duration::from_secs(3), "{src}: {:?}", t.elapsed());
        }
        // A pattern used again is cheap.
        assert_eq!(r.render_str("{{ 'ab' | regex_match('a') }} {{ 'ab' | regex_match('a') }}").unwrap(), "True True");
    }

    #[test]
    /// The text a filter works on costs fuel by its length, but what a pattern costs to run
    /// grows with the pattern too: this one, on 9 KB, ran for seconds within the budget.
    fn running_a_regex_costs_fuel_by_the_time_it_takes() {
        let r = renderer(allow_all());
        let src = |n: usize| {
            format!(
                r"{{% set s = 'ab cd ' * {n} %}}{{% for i in range(300) %}}{{% set x = s | regex_search('[a-z ]{{1,1000}}\d') %}}{{% endfor %}}"
            )
        };
        assert!(r.render_str(&src(1)).is_ok());
        let t = std::time::Instant::now();
        let out = r.render_str(&src(1500));
        assert!(out.as_ref().is_err_and(|e| e.contains("fuel")), "{out:?}");
        assert!(t.elapsed() < std::time::Duration::from_secs(1), "{:?}", t.elapsed());
    }

    #[test]
    fn renders_like_home_assistant() {
        let r = renderer(allow_all());
        assert_eq!(r.render_str("{{ states('light.porch') }}").unwrap(), "on");
        assert_eq!(r.render_str("{{ states('light.nope') }}").unwrap(), "unknown");
        assert_eq!(r.render_str("{{ states.light.porch.attributes.brightness }}").unwrap(), "128");
        assert_eq!(r.render_str("{{ states.light.porch.name }}").unwrap(), "Porch");
        assert_eq!(r.render_str("{{ states.light | selectattr('state', 'eq', 'on') | list | length }}").unwrap(), "1");
        assert_eq!(r.eval("{{ states('sensor.temp') | float + 1 }}").unwrap(), json!(22.5));
        assert_eq!(
            r.eval("{{ states('light.hall') | float(0) }}").unwrap(),
            json!(0),
            "the default is returned as given, like HA"
        );
        assert!(r.eval("{{ states('light.hall') | float }}").is_err(), "no default: an error, like HA");
        assert_eq!(r.eval("{{ [1, n] }}").unwrap(), json!([1, 3]));
        assert_eq!(r.eval("level {{ n }}").unwrap(), json!("level 3"));
        assert_eq!(r.eval("{{ trigger.to_state.state }}").unwrap(), json!("on"));
        assert_eq!(r.eval("{{ trigger.nothing.here }}").unwrap(), Value::Null, "missing values are empty, not errors");
        assert!(
            r.truthy("{{ is_state('light.porch', 'on') and state_attr('light.porch', 'brightness') > 100 }}").unwrap()
        );
        assert!(r.truthy("{{ is_state('lock.front', ['locked', 'jammed']) }}").unwrap());
        assert!(!r.truthy("{{ has_value('light.nope') }}").unwrap());
        assert_eq!(r.render_str("{{ now().hour }}:{{ now().minute }}").unwrap(), "22:30", "local time");
        assert!(r.truthy("{{ now() > today_at('22:00') }}").unwrap());
        assert_eq!(r.eval("{{ as_timestamp(today_at('22:30')) - as_timestamp(now()) }}").unwrap(), json!(0.0));
        assert_eq!(r.eval("{{ iif(n > 2, 'big', 'small') }}").unwrap(), json!("big"));
        assert_eq!(r.eval("{{ 'Hall Light' | regex_replace('\\\\s+', '_') | lower }}").unwrap(), json!("hall_light"));
        assert!(r.seen().now);
        assert!(r.seen().cares_about("light.porch") && r.seen().cares_about("light.anything"), "it iterated lights");
    }

    #[test]
    fn templates_only_read_what_the_automation_may() {
        let r = renderer(Arc::new(|e: &str| e.starts_with("light.")));
        assert!(r.render_str("{{ states('lock.front') }}").unwrap_err().contains("permissions"));
        assert!(r.render_str("{{ states.lock.front.state }}").unwrap_err().contains("permissions"));
        assert_eq!(r.render_str("{{ states | list | length }}").unwrap(), "2", "iterating skips what it can't read");
    }

    #[test]
    fn work_is_bounded() {
        let r = renderer(allow_all());
        assert!(
            r.render_str("{% for i in range(100000) %}{% for j in range(100000) %}x{% endfor %}{% endfor %}").is_err()
        );
        assert!(r.render_str("{{ 'x' * 100000 }}").is_err());
        assert!(r.render_str("{% include 'secrets' %}").is_err());
    }

    #[test]
    fn checks_and_references() {
        assert!(check("{{ states('light.a') }}").is_ok());
        assert!(check("{{ states('light.a') ").is_err(), "syntax");
        assert!(check("{{ expand('group.x') }}").unwrap_err().contains("subset"));
        assert!(check("{{ x | nosuchfilter }}").is_err());
        let r = references(
            "{{ is_state('light.a', 'on') and states.sensor.t.state | float > states('sensor.u') | float }} {{ states.switch | list }}",
        );
        assert_eq!(r.entities.iter().cloned().collect::<Vec<_>>(), ["light.a", "sensor.t", "sensor.u"]);
        assert_eq!(r.domains.iter().cloned().collect::<Vec<_>>(), ["switch"]);
        assert!(!r.dynamic && !r.all);
        assert!(references("{{ states(trigger.entity_id) }}").dynamic);
        assert!(references("{% for s in states %}{% endfor %}").all);
        assert_eq!(quoted_entities("{{ 'light.a' if x else 'light.b' }}").len(), 2);
    }
}
