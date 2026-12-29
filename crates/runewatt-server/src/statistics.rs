//! Long-term statistics, as Home Assistant keeps them (docs/statistics.md): for each sensor with a
//! `state_class`, five-minute and hourly rows in `statistics.db`. A `measurement` sensor gets its
//! time-weighted mean, min and max; a `total` or `total_increasing` one its state and a running
//! `sum` of what it grew by, carried across meter resets, restarts and a server that was off.
//! Hourly rows are kept for good, five-minute ones for ten days. History (`history.db`) can be
//! short or off; these stay small and outlive it. They're read with Home Assistant's
//! `recorder/statistics_during_period`, `recorder/list_statistic_ids` and
//! `recorder/get_statistics_metadata`, which its energy dashboard and statistics cards use.
//!
//! Rows come from watching states as they change, not from history: each period's mean weighs a
//! value by how long it was held, and time a sensor spent unavailable doesn't count. The period
//! a restart cuts short isn't written. A `total_increasing` sensor that drops by more than 10%
//! was reset (a new meter, a counter that wrapped), and what it shows next is counted from zero;
//! a `total` sensor is reset when its `last_reset` attribute changes. As in Home Assistant.

use crate::sqlite_db;
use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Duration as Cd, NaiveTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use futures::FutureExt;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::{Runewatt, State};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// The database, in the config directory.
pub const STATISTICS_DB: &str = "statistics.db";
/// The short-term period.
const FIVE: i64 = 300;
/// Five-minute rows older than this are deleted.
const SHORT_DAYS: i64 = 10;
/// A `total_increasing` sensor that falls below this share of what it was has been reset.
const RESET_DIP: f64 = 0.9;
/// Rows read for one statistic in one request, at most (over five years of hours): a longer
/// window keeps its newest rows.
pub const MAX_ROWS_PER_ID: usize = 50_000;
/// Rows read for one request, at most, across all its statistics: statistics past the budget
/// get fewer rows (their newest), or none.
pub const MAX_ROWS_PER_REQUEST: usize = 1_000_000;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (id INTEGER PRIMARY KEY, statistic_id TEXT NOT NULL UNIQUE, unit TEXT, has_mean INTEGER NOT NULL, has_sum INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS hourly (meta INTEGER NOT NULL, start INTEGER NOT NULL, mean REAL, min REAL, max REAL, state REAL, sum REAL, last_reset TEXT, PRIMARY KEY (meta, start)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS short (meta INTEGER NOT NULL, start INTEGER NOT NULL, mean REAL, min REAL, max REAL, state REAL, sum REAL, last_reset TEXT, PRIMARY KEY (meta, start)) WITHOUT ROWID;
";

/// How a sensor's statistics are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `measurement`: mean, min and max.
    Mean,
    /// `total`: state and sum, reset when `last_reset` changes.
    Total,
    /// `total_increasing`: state and sum, reset when it drops.
    Increasing,
}

fn kind_of(s: &State) -> Option<Kind> {
    if s.entity_id.domain() != "sensor" {
        return None;
    }
    match s.attributes.get("state_class").and_then(Value::as_str)? {
        "measurement" => Some(Kind::Mean),
        "total" => Some(Kind::Total),
        "total_increasing" => Some(Kind::Increasing),
        _ => None,
    }
}

/// One period's running figures for a mean.
#[derive(Debug, Clone, Default)]
struct Window {
    /// Value × seconds held.
    integral: f64,
    /// Seconds a value was held.
    covered: f64,
    min: Option<f64>,
    max: Option<f64>,
}

impl Window {
    fn saw(&mut self, v: f64) {
        self.min = Some(self.min.map_or(v, |m| m.min(v)));
        self.max = Some(self.max.map_or(v, |m| m.max(v)));
    }
    /// Start over, with `held` (if any) already held at the start.
    fn restart(&mut self, held: Option<f64>) {
        *self = Window::default();
        if let Some(v) = held {
            self.saw(v);
        }
    }
}

/// What's known about one sensor.
#[derive(Debug, Clone)]
struct Acc {
    kind: Kind,
    unit: Option<String>,
    /// The value held now, and since when.
    value: Option<f64>,
    since: DateTime<Utc>,
    five: Window,
    hour: Window,
    /// Sums: what growth is counted from, the running sum, the last `last_reset`.
    baseline: Option<f64>,
    sum: f64,
    last_reset: Option<String>,
}

impl Acc {
    fn new(kind: Kind, now: DateTime<Utc>) -> Self {
        Acc {
            kind,
            unit: None,
            value: None,
            since: now,
            five: Window::default(),
            hour: Window::default(),
            baseline: None,
            sum: 0.0,
            last_reset: None,
        }
    }

    /// Count the value held up to `now`.
    fn advance(&mut self, now: DateTime<Utc>) {
        let secs = (now - self.since).num_milliseconds() as f64 / 1000.0;
        if let Some(v) = self.value
            && secs > 0.0
        {
            for w in [&mut self.five, &mut self.hour] {
                w.integral += v * secs;
                w.covered += secs;
            }
        }
        if now > self.since {
            self.since = now;
        }
    }

    /// A new value (or none: unavailable, not a number) at `now`.
    fn set(&mut self, v: Option<f64>, last_reset: Option<String>, now: DateTime<Utc>) {
        self.advance(now);
        self.value = v;
        let Some(v) = v else { return };
        self.five.saw(v);
        self.hour.saw(v);
        if self.kind == Kind::Mean {
            return;
        }
        let reset = match (self.kind, self.baseline) {
            (_, None) => None,
            (Kind::Increasing, Some(b)) => Some(v < RESET_DIP * b),
            (_, Some(_)) => Some(last_reset.is_some() && last_reset != self.last_reset),
        };
        match (reset, self.baseline) {
            // The first value seen: growth is counted from it.
            (None, _) | (_, None) => {}
            // Reset: what it shows now was counted from zero.
            (Some(true), _) => self.sum += v,
            (Some(false), Some(b)) => self.sum += v - b,
        }
        self.baseline = Some(v);
        self.last_reset = last_reset;
    }
}

/// A row to write.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    statistic_id: String,
    unit: Option<String>,
    has_mean: bool,
    start: i64,
    mean: Option<f64>,
    min: Option<f64>,
    max: Option<f64>,
    state: Option<f64>,
    sum: Option<f64>,
    last_reset: Option<String>,
}

/// Turns state changes into rows.
#[derive(Default)]
struct Compiler {
    accs: HashMap<String, Acc>,
}

impl Compiler {
    /// A sensor's state now (or `None`: it's gone).
    fn observe(&mut self, id: &str, s: Option<&State>, now: DateTime<Utc>) {
        let kind = s.and_then(kind_of);
        let Some(kind) = kind else {
            // Gone, or no longer kept: what it held stops counting.
            if let Some(a) = self.accs.get_mut(id) {
                a.set(None, None, now);
                if s.is_some() {
                    self.accs.remove(id);
                }
            }
            return;
        };
        let s = s.expect("a kind means a state");
        let a = self.accs.entry(id.to_owned()).or_insert_with(|| Acc::new(kind, now));
        if a.kind != kind {
            if a.kind == Kind::Mean || kind == Kind::Mean {
                *a = Acc::new(kind, now);
            } else {
                // One sum to another: the sum carries on.
                a.kind = kind;
            }
        }
        a.unit = s.attributes.get("unit_of_measurement").and_then(Value::as_str).map(str::to_owned);
        let v = s.state.parse::<f64>().ok().filter(|v| v.is_finite());
        let last_reset = s.attributes.get("last_reset").and_then(Value::as_str).map(str::to_owned);
        a.set(v, last_reset, now);
    }

    /// Carry on a sum from what was saved.
    fn resume(
        &mut self,
        id: &str,
        kind: Kind,
        state: Option<f64>,
        sum: f64,
        last_reset: Option<String>,
        now: DateTime<Utc>,
    ) {
        let a = self.accs.entry(id.to_owned()).or_insert_with(|| Acc::new(kind, now));
        a.baseline = state;
        a.sum = sum;
        a.last_reset = last_reset;
    }

    /// The rows for the five minutes (and, at the top of an hour, the hour) ending at `end`.
    fn close(&mut self, end: DateTime<Utc>) -> (Vec<Row>, Vec<Row>) {
        let hour = end.minute() == 0;
        let (mut short, mut hourly) = (Vec::new(), Vec::new());
        for (id, a) in &mut self.accs {
            a.advance(end);
            let row = |w: &Window, start: i64, a: &Acc| {
                let mean = (w.covered > 0.0).then_some(w.integral / w.covered);
                let row = Row {
                    statistic_id: id.clone(),
                    unit: a.unit.clone(),
                    has_mean: a.kind == Kind::Mean,
                    start,
                    mean,
                    min: w.min,
                    max: w.max,
                    state: None,
                    sum: None,
                    last_reset: None,
                };
                match a.kind {
                    Kind::Mean if mean.is_some() => Some(row),
                    // A sum only while it shows a number (not one gone, or carried over unseen).
                    _ if w.min.is_none() => None,
                    Kind::Mean => None,
                    _ => a.baseline.map(|b| Row {
                        mean: None,
                        min: None,
                        max: None,
                        state: Some(b),
                        sum: Some(a.sum),
                        last_reset: a.last_reset.clone(),
                        ..row
                    }),
                }
            };
            short.extend(row(&a.five, end.timestamp() - FIVE, a));
            let held = a.value;
            a.five.restart(held);
            if hour {
                hourly.extend(row(&a.hour, end.timestamp() - 3600, a));
                a.hour.restart(held);
            }
        }
        (short, hourly)
    }
}

/// Long-term statistics: the compiler, and the database it writes to.
pub struct Statistics {
    runewatt: Runewatt,
    compiler: Mutex<Compiler>,
    db: Arc<Mutex<Connection>>,
}

fn open(path: &Path) -> Result<Connection> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let c = sqlite_db::connect(path).with_context(|| format!("opening {}", path.display()))?;
    c.execute_batch(SCHEMA).with_context(|| format!("setting up {}", path.display()))?;
    Ok(c)
}

impl Statistics {
    /// Open `statistics.db` in `config_dir` (a fresh one if it's damaged) and carry on the sums
    /// it has.
    pub fn open(runewatt: Runewatt, config_dir: &Path) -> Result<Arc<Self>> {
        let path = config_dir.join(STATISTICS_DB);
        let conn = sqlite_db::open_or_reset(&path, || open(&path))?;
        let me = Arc::new(Self { runewatt, compiler: Mutex::new(Compiler::default()), db: Arc::new(Mutex::new(conn)) });
        me.resume()?;
        Ok(me)
    }

    /// Each sum's newest saved row, so growth while Runewatt was off is counted.
    fn resume(&self) -> Result<()> {
        let db = self.db.lock();
        let mut q = db.prepare(
            "SELECT m.statistic_id, r.state, r.sum, r.last_reset FROM meta m
             JOIN (SELECT meta, state, sum, last_reset, MAX(start) FROM (SELECT * FROM short UNION ALL SELECT * FROM hourly) GROUP BY meta) r
             ON r.meta = m.id WHERE m.has_sum = 1",
        )?;
        let now = Utc::now();
        let mut c = self.compiler.lock();
        let rows = q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<f64>>(1)?,
                r.get::<_, Option<f64>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?;
        for row in rows {
            let (id, state, sum, last_reset) = row?;
            // Which kind of sum it is shows once its state does.
            let kind = match self.runewatt.states.get_str(&id).as_deref().and_then(kind_of) {
                Some(k) if k != Kind::Mean => k,
                _ => Kind::Increasing,
            };
            c.resume(&id, kind, state, sum.unwrap_or(0.0), last_reset, now);
        }
        Ok(())
    }

    /// Follow states, and write rows every five minutes. Call once.
    pub fn spawn(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        use runewatt_core::event::event_types::STATE_CHANGED;
        let me = self.clone();
        let mut sub = self.runewatt.bus.subscribe(Some(STATE_CHANGED));
        let now = Utc::now();
        {
            let mut c = self.compiler.lock();
            for s in self.runewatt.states.all() {
                if kind_of(&s).is_some() {
                    c.observe(s.entity_id.as_str(), Some(&s), now);
                }
            }
        }
        tokio::spawn(async move {
            loop {
                let next = next_boundary(Utc::now());
                let wait = (next - Utc::now()).to_std().unwrap_or_default();
                tokio::select! {
                    ev = sub.recv() => {
                        let Some(ev) = ev else { return };
                        let Some(id) = ev.data.get("entity_id").and_then(Value::as_str) else { continue };
                        if !id.starts_with("sensor.") {
                            continue;
                        }
                        let s = me.runewatt.states.get_str(id);
                        me.compiler.lock().observe(id, s.as_deref(), Utc::now());
                    }
                    _ = tokio::time::sleep(wait) => {
                        let rows = me.compiler.lock().close(next);
                        let me = me.clone();
                        let r = tokio::task::spawn_blocking(move || me.write(rows, next)).await;
                        if let Ok(Err(e)) = r {
                            tracing::warn!("writing statistics: {e:#}");
                        }
                    }
                }
            }
        })
    }

    fn write(&self, (short, hourly): (Vec<Row>, Vec<Row>), end: DateTime<Utc>) -> Result<()> {
        let mut db = self.db.lock();
        let tx = db.transaction()?;
        for (table, rows) in [("short", &short), ("hourly", &hourly)] {
            for r in rows {
                tx.execute(
                    "INSERT INTO meta (statistic_id, unit, has_mean, has_sum) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(statistic_id) DO UPDATE SET unit = excluded.unit, has_mean = excluded.has_mean, has_sum = excluded.has_sum",
                    params![r.statistic_id, r.unit, r.has_mean, !r.has_mean],
                )?;
                let meta: i64 =
                    tx.query_row("SELECT id FROM meta WHERE statistic_id = ?1", [&r.statistic_id], |x| x.get(0))?;
                tx.execute(
                    &format!(
                        "INSERT OR REPLACE INTO {table} (meta, start, mean, min, max, state, sum, last_reset) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"
                    ),
                    params![meta, r.start, r.mean, r.min, r.max, r.state, r.sum, r.last_reset],
                )?;
            }
        }
        if end.minute() == 0 {
            tx.execute("DELETE FROM short WHERE start < ?1", [end.timestamp() - SHORT_DAYS * 86_400])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// For tests: a state change at `now`, and closing the period ending at `end`.
    #[doc(hidden)]
    pub fn observe_at(&self, s: &State, now: DateTime<Utc>) {
        self.compiler.lock().observe(s.entity_id.as_str(), Some(s), now);
    }
    #[doc(hidden)]
    pub fn close_at(&self, end: DateTime<Utc>) -> Result<()> {
        let rows = self.compiler.lock().close(end);
        self.write(rows, end)
    }

    fn tz(&self) -> Tz {
        self.runewatt.config.read().time_zone.parse().unwrap_or(Tz::UTC)
    }

    /// The statistics kept, as `recorder/list_statistic_ids` gives them.
    pub fn metadata(&self, ids: Option<&[String]>, kind: Option<&str>) -> Result<Vec<Value>> {
        let db = self.db.lock();
        let mut q = db.prepare("SELECT statistic_id, unit, has_mean, has_sum FROM meta ORDER BY statistic_id")?;
        let rows = q.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, bool>(2)?, r.get::<_, bool>(3)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, unit, has_mean, has_sum) = row?;
            if ids.is_some_and(|ids| !ids.contains(&id))
                || (kind == Some("mean") && !has_mean)
                || (kind == Some("sum") && !has_sum)
            {
                continue;
            }
            out.push(json!({
                "statistic_id": id,
                "display_unit_of_measurement": unit,
                "statistics_unit_of_measurement": unit,
                "unit_class": unit.as_deref().and_then(unit_class),
                "has_mean": has_mean,
                "mean_type": u8::from(has_mean),
                "has_sum": has_sum,
                "name": Value::Null,
                "source": "recorder",
            }));
        }
        Ok(out)
    }

    /// Rows for `ids` from `start` to `end`, in periods of `5minute`, `hour`, `day`, `week` or
    /// `month` (days and longer in the home's time zone), with only `types` in each. At most
    /// [`MAX_ROWS_PER_ID`] stored rows are read for each statistic and [`MAX_ROWS_PER_REQUEST`]
    /// for all of them; past that, the newest are kept.
    pub fn during(
        &self,
        ids: &[String],
        start: DateTime<Utc>,
        end: Option<DateTime<Utc>>,
        period: &str,
        types: &[String],
    ) -> Result<Map<String, Value>> {
        self.read(ids, start, end, period, types, MAX_ROWS_PER_ID, MAX_ROWS_PER_REQUEST)
    }

    /// [`Statistics::during`] with its row limits given.
    #[allow(clippy::too_many_arguments, reason = "the limits are arguments so tests can use small ones")]
    fn read(
        &self,
        ids: &[String],
        start: DateTime<Utc>,
        end: Option<DateTime<Utc>>,
        period: &str,
        types: &[String],
        per_id: usize,
        per_request: usize,
    ) -> Result<Map<String, Value>> {
        let tz = self.tz();
        let table = if period == "5minute" { "short" } else { "hourly" };
        let end = end.unwrap_or_else(|| Utc::now() + Cd::days(1));
        let db = self.db.lock();
        let want = |t: &str| types.is_empty() || types.iter().any(|x| x == t);
        let mut out = Map::new();
        let mut budget = per_request;
        for id in ids {
            if budget == 0 {
                break;
            }
            let Some((meta, has_mean)): Option<(i64, bool)> = db
                .query_row("SELECT id, has_mean FROM meta WHERE statistic_id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?
            else {
                continue;
            };
            // The newest rows, one more than may be kept: when there is one, the window was cut
            // short, and that row stands in for the one before it.
            let limit = per_id.min(budget);
            let mut q = db.prepare(&format!(
                "SELECT start, mean, min, max, state, sum, last_reset FROM {table} WHERE meta = ?1 AND start >= ?2 AND start < ?3 ORDER BY start DESC LIMIT ?4"
            ))?;
            let mut rows: Vec<Bucket> = q
                .query_map(params![meta, start.timestamp(), end.timestamp(), limit as i64 + 1], |r| {
                    let s: i64 = r.get(0)?;
                    let len = if table == "short" { FIVE } else { 3600 };
                    Ok(Bucket {
                        start: s,
                        end: s + len,
                        means: r.get::<_, Option<f64>>(1)?.into_iter().collect(),
                        min: r.get(2)?,
                        max: r.get(3)?,
                        state: r.get(4)?,
                        sum: r.get(5)?,
                        last_reset: r.get(6)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            rows.reverse();
            let before: Option<f64> = if rows.len() > limit {
                rows.remove(0).sum
            } else {
                db.query_row(
                    &format!("SELECT sum FROM {table} WHERE meta = ?1 AND start < ?2 ORDER BY start DESC LIMIT 1"),
                    params![meta, start.timestamp()],
                    |r| r.get(0),
                )
                .optional()?
                .flatten()
            };
            budget -= rows.len();
            let rows = match period {
                "5minute" | "hour" => rows,
                p => group(rows, p, &tz),
            };
            let mut prev = before;
            let list: Vec<Value> = rows
                .into_iter()
                .map(|b| {
                    let mut m = Map::new();
                    m.insert("start".into(), json!(b.start as f64 * 1000.0));
                    m.insert("end".into(), json!(b.end as f64 * 1000.0));
                    if has_mean {
                        let mean = (!b.means.is_empty()).then(|| b.means.iter().sum::<f64>() / b.means.len() as f64);
                        for (k, v) in [("mean", mean), ("min", b.min), ("max", b.max)] {
                            if want(k) {
                                m.insert(k.into(), json!(v));
                            }
                        }
                    } else {
                        if want("state") {
                            m.insert("state".into(), json!(b.state));
                        }
                        if want("sum") {
                            m.insert("sum".into(), json!(b.sum));
                        }
                        if want("change") {
                            let change = b.sum.map(|s| s - prev.unwrap_or(s));
                            m.insert("change".into(), json!(change));
                        }
                        if want("last_reset") {
                            let at = b.last_reset.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok());
                            m.insert("last_reset".into(), json!(at.map(|t| t.timestamp_millis() as f64)));
                        }
                        prev = b.sum.or(prev);
                    }
                    Value::Object(m)
                })
                .collect();
            if !list.is_empty() {
                out.insert(id.clone(), Value::Array(list));
            }
        }
        Ok(out)
    }
}

/// Rows over one period, while they're grouped into longer ones.
struct Bucket {
    start: i64,
    end: i64,
    means: Vec<f64>,
    min: Option<f64>,
    max: Option<f64>,
    state: Option<f64>,
    sum: Option<f64>,
    last_reset: Option<String>,
}

/// Hourly rows grouped by day, week (from Monday) or month in `tz`: the mean of their means,
/// the lowest and highest, and the last state and sum.
fn group(rows: Vec<Bucket>, period: &str, tz: &Tz) -> Vec<Bucket> {
    let mut out: Vec<Bucket> = Vec::new();
    for r in rows {
        let (start, end) = period_of(r.start, period, tz);
        match out.last_mut() {
            Some(b) if b.start == start => {
                b.means.extend(r.means);
                b.min = match (b.min, r.min) {
                    (Some(a), Some(c)) => Some(a.min(c)),
                    (a, c) => a.or(c),
                };
                b.max = match (b.max, r.max) {
                    (Some(a), Some(c)) => Some(a.max(c)),
                    (a, c) => a.or(c),
                };
                b.state = r.state.or(b.state);
                b.sum = r.sum.or(b.sum);
                b.last_reset = r.last_reset.or(b.last_reset.take());
            }
            _ => out.push(Bucket { start, end, ..r }),
        }
    }
    out
}

/// The day, week or month holding the moment `t` (unix seconds), in `tz`.
fn period_of(t: i64, period: &str, tz: &Tz) -> (i64, i64) {
    let local = DateTime::from_timestamp(t, 0).unwrap_or_default().with_timezone(tz).date_naive();
    let (first, next) = match period {
        "week" => {
            let first = local - Cd::days(i64::from(local.weekday().num_days_from_monday()));
            (first, first + Cd::days(7))
        }
        "month" => {
            let first = local.with_day(1).unwrap_or(local);
            let next = if first.month() == 12 {
                first.with_year(first.year() + 1).and_then(|d| d.with_month(1))
            } else {
                first.with_month(first.month() + 1)
            };
            (first, next.unwrap_or(first + Cd::days(31)))
        }
        _ => (local, local + Cd::days(1)),
    };
    let at = |d: chrono::NaiveDate| {
        tz.from_local_datetime(&d.and_time(NaiveTime::MIN)).earliest().map_or(t, |x| x.timestamp())
    };
    (at(first), at(next))
}

/// The next five-minute boundary after `now`.
fn next_boundary(now: DateTime<Utc>) -> DateTime<Utc> {
    let t = now.timestamp();
    DateTime::from_timestamp(t - t.rem_euclid(FIVE) + FIVE, 0).unwrap_or(now)
}

/// The kind of quantity a unit measures, as Home Assistant names them.
fn unit_class(unit: &str) -> Option<&'static str> {
    Some(match unit {
        "Wh" | "kWh" | "MWh" | "GWh" | "J" | "kJ" | "MJ" | "GJ" => "energy",
        "W" | "kW" | "MW" | "GW" | "mW" => "power",
        "°C" | "°F" | "K" => "temperature",
        "m³" | "ft³" | "L" | "mL" | "gal" | "CCF" => "volume",
        "V" | "mV" => "voltage",
        "A" | "mA" => "current",
        "Pa" | "hPa" | "kPa" | "bar" | "mbar" | "psi" | "inHg" | "mmHg" => "pressure",
        "%" => "unitless",
        _ => return None,
    })
}

/// Home Assistant's `recorder/*` statistics commands.
pub struct StatisticsExt(pub Arc<Statistics>);

fn ids_of(v: Option<&Value>) -> Option<Vec<String>> {
    match v? {
        Value::String(s) => Some(vec![s.clone()]),
        Value::Array(a) => Some(a.iter().filter_map(Value::as_str).map(str::to_owned).take(500).collect()),
        _ => None,
    }
}

impl WsExtension for StatisticsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "recorder/statistics_during_period",
                Need::HistoryRead,
                "Long-term statistics of sensors (unreadable ones are skipped): mean, min and max, or state, sum and change, per 5minute, hour, day, week or month",
            )
            .params(json!({"type": "object", "required": ["start_time", "statistic_ids"], "properties": {
                "start_time": {"type": "string"}, "end_time": {"type": "string"},
                "statistic_ids": {"type": "array", "items": {"type": "string"}},
                "period": {"type": "string", "enum": ["5minute", "hour", "day", "week", "month"]},
                "types": {"type": "array", "items": {"type": "string", "enum": ["change", "last_reset", "max", "mean", "min", "state", "sum"]}},
                "units": {"type": "object"},
            }})),
            WsCommandSpec::new(
                "recorder/list_statistic_ids",
                Need::HistoryRead,
                "The sensors with long-term statistics (statistic_type: mean or sum)",
            )
            .params(json!({"type": "object", "properties": {"statistic_type": {"type": "string", "enum": ["mean", "sum"]}}})),
            WsCommandSpec::new("recorder/get_statistics_metadata", Need::HistoryRead, "What's known about some statistics")
                .params(json!({"type": "object", "properties": {"statistic_ids": {"type": "array", "items": {"type": "string"}}}})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let s = self.0.clone();
        let fail = |e: anyhow::Error| WsError::new("unknown_error", format!("{e:#}"));
        Some(match ty {
            "recorder/statistics_during_period" => async move {
                let time = |k: &str| -> Result<Option<DateTime<Utc>>, WsError> {
                    match req.msg.get(k).and_then(Value::as_str) {
                        None => Ok(None),
                        Some(t) => DateTime::parse_from_rfc3339(t)
                            .map(|t| Some(t.with_timezone(&Utc)))
                            .map_err(|_| WsError::invalid(format!("{k} isn't a time"))),
                    }
                };
                let start = time("start_time")?.ok_or_else(|| WsError::invalid("start_time is required"))?;
                let end = time("end_time")?;
                let ids = ids_of(req.msg.get("statistic_ids"))
                    .ok_or_else(|| WsError::invalid("statistic_ids is required"))?;
                let ids: Vec<String> = ids.into_iter().filter(|e| req.scopes.can_read_entity(e)).collect();
                let period = req.msg.get("period").and_then(Value::as_str).unwrap_or("hour").to_owned();
                if !["5minute", "hour", "day", "week", "month"].contains(&period.as_str()) {
                    return Err(WsError::invalid("period must be 5minute, hour, day, week or month"));
                }
                let types = ids_of(req.msg.get("types")).unwrap_or_default();
                let out = tokio::task::spawn_blocking(move || s.during(&ids, start, end, &period, &types))
                    .await
                    .map_err(|e| fail(anyhow::anyhow!("{e}")))?
                    .map_err(fail)?;
                Ok(Value::Object(out))
            }
            .boxed(),
            "recorder/list_statistic_ids" | "recorder/get_statistics_metadata" => {
                let list = ty == "recorder/list_statistic_ids";
                async move {
                    let kind = req.msg.get("statistic_type").and_then(Value::as_str).map(str::to_owned);
                    let ids = if list { None } else { ids_of(req.msg.get("statistic_ids")) };
                    let all = tokio::task::spawn_blocking(move || s.metadata(ids.as_deref(), kind.as_deref()))
                        .await
                        .map_err(|e| fail(anyhow::anyhow!("{e}")))?
                        .map_err(fail)?;
                    let visible: Vec<Value> = all
                        .into_iter()
                        .filter(|m| m["statistic_id"].as_str().is_some_and(|id| req.scopes.can_read_entity(id)))
                        .collect();
                    Ok(Value::Array(visible))
                }
                .boxed()
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_core::{Attributes, EntityId};

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn state(id: &str, v: &str, class: &str, extra: &[(&str, &str)]) -> State {
        let mut a = Attributes::new();
        a.insert("state_class".into(), json!(class));
        a.insert("unit_of_measurement".into(), json!("kWh"));
        for (k, x) in extra {
            a.insert((*k).into(), json!(x));
        }
        let t = at("2026-11-28T00:00:00Z");
        State {
            entity_id: EntityId::new(id).unwrap(),
            state: v.into(),
            attributes: a,
            last_changed: t,
            last_reported: t,
            last_updated: t,
            context: Default::default(),
        }
    }

    #[test]
    fn means_weigh_each_value_by_how_long_it_was_held() {
        let mut c = Compiler::default();
        c.observe("sensor.t", Some(&state("sensor.t", "10", "measurement", &[])), at("2026-11-28T10:00:00Z"));
        c.observe("sensor.t", Some(&state("sensor.t", "20", "measurement", &[])), at("2026-11-28T10:04:00Z"));
        let (short, hourly) = c.close(at("2026-11-28T10:05:00Z"));
        assert!(hourly.is_empty());
        assert_eq!(short.len(), 1);
        assert_eq!(short[0].start, at("2026-11-28T10:00:00Z").timestamp());
        assert!((short[0].mean.unwrap() - 12.0).abs() < 1e-9, "{:?}", short[0]); // 4 min at 10, 1 at 20
        assert_eq!((short[0].min, short[0].max), (Some(10.0), Some(20.0)));
        // Unavailable time doesn't count; the value held carries into the next period.
        c.observe("sensor.t", Some(&state("sensor.t", "unavailable", "measurement", &[])), at("2026-11-28T10:07:00Z"));
        let (short, _) = c.close(at("2026-11-28T10:10:00Z"));
        assert_eq!(short[0].mean, Some(20.0));
        assert_eq!((short[0].min, short[0].max), (Some(20.0), Some(20.0)));
        let (short, _) = c.close(at("2026-11-28T10:15:00Z"));
        assert!(short.is_empty(), "unavailable throughout");
    }

    #[test]
    fn sums_count_growth_through_resets() {
        let mut c = Compiler::default();
        let t = |m: u32| at(&format!("2026-11-28T10:{m:02}:00Z"));
        let meter = |v: &str| state("sensor.e", v, "total_increasing", &[]);
        c.observe("sensor.e", Some(&meter("100")), t(0));
        c.observe("sensor.e", Some(&meter("103")), t(1));
        c.observe("sensor.e", Some(&meter("102.9")), t(2)); // a small dip isn't a reset
        c.observe("sensor.e", Some(&meter("2")), t(3)); // a new meter, counted from zero
        let (short, _) = c.close(t(5));
        assert_eq!(short[0].state, Some(2.0));
        assert!((short[0].sum.unwrap() - 4.9).abs() < 1e-9, "{:?}", short[0]); // 3 - 0.1 + 2
        assert_eq!(short[0].mean, None);

        // `total`: reset when last_reset changes.
        let total = |v: &str, reset: &str| state("sensor.c", v, "total", &[("last_reset", reset)]);
        c.observe("sensor.c", Some(&total("5", "2026-11-01T00:00:00+00:00")), t(6));
        c.observe("sensor.c", Some(&total("8", "2026-11-01T00:00:00+00:00")), t(7));
        c.observe("sensor.c", Some(&total("1", "2026-12-01T00:00:00+00:00")), t(8));
        let (short, _) = c.close(t(10));
        let c_row = short.iter().find(|r| r.statistic_id == "sensor.c").unwrap();
        assert_eq!(c_row.sum, Some(4.0)); // 3, then 1 from zero

        // Carried on after a restart: growth while off counts.
        let mut c2 = Compiler::default();
        c2.resume("sensor.e", Kind::Increasing, Some(2.0), 4.9, None, t(20));
        c2.observe("sensor.e", Some(&meter("7")), t(21));
        let (short, _) = c2.close(t(25));
        assert!((short[0].sum.unwrap() - 9.9).abs() < 1e-9);
    }

    #[test]
    fn long_windows_keep_their_newest_rows_within_the_limits() {
        let dir = tempfile::tempdir().unwrap();
        let s = Statistics::open(Runewatt::new_in_memory(), dir.path()).unwrap();
        let hour = |h: i64| at("2026-11-28T00:00:00Z") + Cd::hours(h);
        // Two meters, an hour's row each for ten hours: sums 1, 2, ... 10.
        for h in 0..10 {
            for id in ["sensor.a", "sensor.b"] {
                let row = Row {
                    statistic_id: id.into(),
                    unit: Some("kWh".into()),
                    has_mean: false,
                    start: hour(h).timestamp(),
                    mean: None,
                    min: None,
                    max: None,
                    state: Some((h + 1) as f64),
                    sum: Some((h + 1) as f64),
                    last_reset: None,
                };
                s.write((vec![], vec![row]), hour(h) + Cd::minutes(5)).unwrap();
            }
        }
        let ids = ["sensor.a".to_owned(), "sensor.b".to_owned()];
        let types = ["sum".to_owned(), "change".to_owned()];
        let read =
            |per_id, per_request| s.read(&ids, hour(0), Some(hour(10)), "hour", &types, per_id, per_request).unwrap();
        let all = read(100, 100);
        assert_eq!(all["sensor.a"].as_array().unwrap().len(), 10);
        // Four rows each: the newest, and the first one's change still counts from the row before.
        let cut = read(4, 100);
        let a = cut["sensor.a"].as_array().unwrap();
        assert_eq!(a.len(), 4);
        assert_eq!(a[0]["start"], json!(hour(6).timestamp() as f64 * 1000.0));
        assert_eq!(a[0]["change"], json!(1.0));
        assert_eq!(a[3]["sum"], json!(10.0));
        // The request's budget runs out part way through the second meter.
        let budget = read(4, 6);
        assert_eq!(budget["sensor.a"].as_array().unwrap().len(), 4);
        assert_eq!(budget["sensor.b"].as_array().unwrap().len(), 2);
        assert!(!read(4, 4).contains_key("sensor.b"));
    }

    #[test]
    fn longer_periods_follow_the_home_time_zone() {
        let tz: Tz = "America/New_York".parse().unwrap();
        // 03:00 UTC on Nov 28 is 22:00 on Nov 27 in New York.
        let (s, e) = period_of(at("2026-11-28T03:00:00Z").timestamp(), "day", &tz);
        assert_eq!(s, at("2026-11-27T05:00:00Z").timestamp());
        assert_eq!(e, at("2026-11-28T05:00:00Z").timestamp());
        let (s, _) = period_of(at("2026-11-28T12:00:00Z").timestamp(), "week", &tz);
        assert_eq!(s, at("2026-11-23T05:00:00Z").timestamp()); // Monday
        let (s, e) = period_of(at("2026-12-15T12:00:00Z").timestamp(), "month", &tz);
        assert_eq!((s, e), (at("2026-12-01T05:00:00Z").timestamp(), at("2027-01-01T05:00:00Z").timestamp()));
        assert_eq!(next_boundary(at("2026-11-28T10:03:10Z")), at("2026-11-28T10:05:00Z"));
        assert_eq!(next_boundary(at("2026-11-28T10:05:00Z")), at("2026-11-28T10:10:00Z"));
    }
}
