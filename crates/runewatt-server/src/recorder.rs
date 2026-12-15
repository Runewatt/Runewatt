//! The recorder: state history for graphs, the logbook, `history/history_during_period`, and
//! replaying automations.
//!
//! Two layers:
//! * **memory**: per-entity ring buffers of the last 48 hours, always on. It answers most
//!   reads (dashboards ask for the last day) without touching the disk;
//! * **disk** (`history.db` in the config dir, SQLite in WAL mode), on unless "Keep history
//!   for" is 0. A writer thread batches points into it; reads older than what memory holds come
//!   from here. Old rows are purged hourly by age and by file size.
//!
//! Memory is bounded in **bytes**, not just points, because entity state comes from untrusted
//! plugins (review H1):
//! * attributes are kept as **compact serialized JSON** (`Arc<str>`), not as `serde_json::Value`
//!   trees, so the bytes charged are the bytes held. A `Value` tree of small numbers costs ~40×
//!   its JSON size in heap; charging JSON length while storing trees let four sensor-only
//!   plugins pin +2.6 GiB (v0.2 gate finding H1-a). History responses parse on read;
//! * attributes larger than [`MAX_RECORDED_ATTR_BYTES`] are not recorded (HA's recorder does
//!   the same at 16 KiB); the state string still is;
//! * consecutive identical attributes are stored once (shared `Arc`);
//! * attribute-only updates within 5 seconds of the last point update that point in place (its
//!   time stays when the state began);
//! * each entity keeps at most [`MAX_POINTS`] points, [`MAX_SERIES_BYTES`] bytes and
//!   [`MAX_AGE`] of history;
//! * all entities together stay under [`MAX_TOTAL_BYTES`]: when over, the oldest points of the
//!   *largest* series are dropped first, so one noisy entity can't erase everyone's history.
//!
//! The disk has its own limits: the same 16 KiB attribute cap, attributes stored once per
//! distinct value, at most [`DISK_POINTS_PER_MINUTE`] rows per entity per minute (past that a
//! flapping entity overwrites its last row), a bounded queue to the writer (points are dropped,
//! and counted, if the disk can't keep up), and the size limit from Settings.

use chrono::{DateTime, Utc};
use futures::FutureExt;
use parking_lot::Mutex;
use runewatt_api::activity::{ActivityStore, Actor, Filter as ActivityFilter, Record, Via};
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_core::event::event_types::STATE_CHANGED;
use runewatt_core::{Runewatt, State};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::time::{Duration, Instant};

pub const MAX_POINTS: usize = 2880;
pub const MAX_AGE: Duration = Duration::from_secs(48 * 3600);
pub const MAX_RECORDED_ATTR_BYTES: usize = 16 << 10;
pub const MAX_SERIES_BYTES: usize = 1 << 20;
pub const MAX_TOTAL_BYTES: usize = 64 << 20;
const MAX_ENTITIES: usize = 20_000;
/// Fixed per-point overhead charged on top of the payload (struct, Arc, deque slot).
const POINT_OVERHEAD: usize = 128;
/// Attribute-only updates closer than this update the last point instead of adding one.
const COLLAPSE_US: i64 = 5_000_000;
/// Rows one entity may add to the disk per minute.
pub const DISK_POINTS_PER_MINUTE: u32 = 120;
/// Points queued for the writer before new ones are dropped.
const QUEUE: usize = 20_000;
/// Points written per transaction, at most.
const BATCH: usize = 2_000;
/// Most points one entity contributes to one read.
pub const MAX_READ_POINTS: usize = 50_000;
const PURGE_EVERY: Duration = Duration::from_secs(3600);

/// File name of the history database, inside the config dir.
pub const HISTORY_DB: &str = "history.db";

#[derive(Clone)]
struct Point {
    state: Box<str>,
    /// Compact JSON of the attributes object.
    attributes: Arc<str>,
    last_updated: DateTime<Utc>,
    /// Only these may coalesce with a recent point; forced reports advance last_changed.
    attribute_only: bool,
    /// Bytes charged for this point.
    bytes: usize,
}

#[derive(Default)]
struct Series {
    points: VecDeque<Point>,
    bytes: usize,
}

impl Series {
    fn pop_front(&mut self) -> usize {
        match self.points.pop_front() {
            Some(p) => {
                self.bytes -= p.bytes;
                p.bytes
            }
            None => 0,
        }
    }
}

#[derive(Default)]
struct Inner {
    series: HashMap<String, Series>,
    total: usize,
}

/// One recorded state: what the entity was, from `last_updated` on.
#[derive(Debug, Clone, PartialEq)]
pub struct HistPoint {
    pub state: String,
    /// Compact JSON of the attributes object (`{}` when they were too big to record).
    pub attributes: Arc<str>,
    pub last_updated: DateTime<Utc>,
}

impl HistPoint {
    pub fn attributes(&self) -> Map<String, Value> {
        serde_json::from_str(&self.attributes).unwrap_or_default()
    }
}

/// One entity's history over a window.
#[derive(Debug, Clone, Default)]
pub struct EntityHistory {
    /// The state at the start of the window, when known.
    pub before: Option<HistPoint>,
    /// Changes inside the window, oldest first.
    pub points: Vec<HistPoint>,
}

/// Where and how long history is kept on disk.
#[derive(Debug, Clone)]
pub struct DiskOptions {
    pub path: PathBuf,
    pub keep_days: u32,
    pub max_bytes: u64,
}

enum Msg {
    Point(String, Point),
    /// An activity log entry (who changed what), kept with history.
    Activity(Box<Record>),
    Flush(std::sync::mpsc::Sender<()>),
    /// Flush, then close the database (shutdown).
    Close(std::sync::mpsc::Sender<()>),
    /// A read found the file damaged.
    Damaged,
}

struct Disk {
    tx: SyncSender<Msg>,
    /// Shared with the writer, which replaces it when the file turns out damaged.
    read: Arc<Mutex<Connection>>,
    dropped: AtomicU64,
    path: PathBuf,
}

#[derive(Default)]
pub struct Recorder {
    inner: Mutex<Inner>,
    disk: Option<Disk>,
}

fn ts(t: &DateTime<Utc>) -> f64 {
    t.timestamp_micros() as f64 / 1e6
}

fn from_us(us: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(us).unwrap_or_default()
}

const EMPTY_ATTRS: &str = "{}";

impl Recorder {
    /// Start recording in memory only: snapshot current states, then follow `state_changed`.
    pub fn start(runewatt: &Runewatt) -> (Arc<Self>, tokio::task::JoinHandle<()>) {
        Self::start_with(runewatt, None)
    }

    /// Start recording, also to disk when `disk` is given (falling back to memory only, with a
    /// warning, if the database can't be opened).
    pub fn start_with(runewatt: &Runewatt, disk: Option<DiskOptions>) -> (Arc<Self>, tokio::task::JoinHandle<()>) {
        let disk = disk.and_then(|o| match crate::sqlite_db::open_or_reset(&o.path, || Disk::open(&o)) {
            Ok(d) => {
                tracing::info!(path = %o.path.display(), days = o.keep_days, "recording history to disk");
                Some(d)
            }
            Err(e) => {
                tracing::warn!(path = %o.path.display(), "history stays in memory: couldn't open the database: {e}");
                None
            }
        });
        let rec = Arc::new(Recorder { inner: Mutex::default(), disk });
        let mut sub = runewatt.bus.subscribe(Some(STATE_CHANGED));
        for s in runewatt.states.all() {
            rec.record(&s);
        }
        let r = rec.clone();
        let task = tokio::spawn(async move {
            while let Some(ev) = sub.recv().await {
                let entity_id = ev.data.get("entity_id").and_then(Value::as_str).unwrap_or_default().to_owned();
                // Read in place rather than copying the event's state first.
                match State::deserialize(&ev.data["new_state"]) {
                    Ok(s) => {
                        runewatt_core::guard::guard("recording history", || r.record(&s));
                    }
                    // Removed entity: keep its history until it ages out.
                    Err(_) => tracing::trace!(%entity_id, "entity removed"),
                }
            }
        });
        (rec, task)
    }

    /// Bytes currently held in memory (for tests and diagnostics).
    pub fn total_bytes(&self) -> usize {
        self.inner.lock().total
    }

    /// Whether history is also kept on disk.
    pub fn on_disk(&self) -> bool {
        self.disk.is_some()
    }

    /// Points the disk writer couldn't keep up with.
    pub fn dropped(&self) -> u64 {
        self.disk.as_ref().map_or(0, |d| d.dropped.load(Ordering::Relaxed))
    }

    /// Wait (up to `timeout`) until everything recorded so far is on disk. Blocking.
    pub fn flush(&self, timeout: Duration) -> bool {
        let Some(d) = &self.disk else { return true };
        let (tx, rx) = std::sync::mpsc::channel();
        if d.tx.send(Msg::Flush(tx)).is_err() {
            return false;
        }
        rx.recv_timeout(timeout).is_ok()
    }

    /// Flush, then close the database file (at shutdown), waiting up to `timeout`. History
    /// stays in memory only afterwards. Blocking.
    pub fn close(&self, timeout: Duration) -> bool {
        let Some(d) = &self.disk else { return true };
        let (tx, rx) = std::sync::mpsc::channel();
        if d.tx.send(Msg::Close(tx)).is_err() {
            return true;
        }
        rx.recv_timeout(timeout).is_ok()
    }

    pub(crate) fn record(&self, s: &State) {
        let p = {
            let mut g = self.inner.lock();
            let Inner { series, total } = &mut *g;
            if !series.contains_key(s.entity_id.as_str()) && series.len() >= MAX_ENTITIES {
                return;
            }
            let q = series.entry(s.entity_id.to_string()).or_default();
            // Share identical attributes with the previous point; drop oversize ones.
            let json = serde_json::to_string(&s.attributes).unwrap_or_else(|_| EMPTY_ATTRS.into());
            let (attributes, attr_bytes): (Arc<str>, usize) = match q.points.back() {
                Some(last) if *last.attributes == *json => (last.attributes.clone(), 0),
                _ if json.len() > MAX_RECORDED_ATTR_BYTES => (Arc::from(EMPTY_ATTRS), 0),
                _ => {
                    let n = json.len();
                    (Arc::from(json), n)
                }
            };
            let bytes = POINT_OVERHEAD + s.state.len() + attr_bytes;
            let p = Point {
                state: s.state.as_str().into(),
                attributes,
                last_updated: s.last_updated,
                attribute_only: s.last_changed < s.last_updated,
                bytes,
            };
            // Collapse attribute-only bursts: same state within 5 s updates the previous point's
            // attributes, keeping its time (when the state began).
            let len = q.points.len();
            match q.points.back_mut() {
                Some(last)
                    if len > 1
                        && last.state == p.state
                        && p.attribute_only
                        && (p.last_updated - last.last_updated).num_microseconds().unwrap_or(i64::MAX)
                            < COLLAPSE_US =>
                {
                    q.bytes -= last.bytes;
                    *total -= last.bytes;
                    q.bytes += p.bytes;
                    *total += p.bytes;
                    let since = last.last_updated;
                    *last = Point { last_updated: since, ..p.clone() };
                }
                _ => {
                    q.bytes += p.bytes;
                    *total += p.bytes;
                    q.points.push_back(p.clone());
                }
            }
            let cutoff = Utc::now() - chrono::Duration::from_std(MAX_AGE).unwrap_or_default();
            while q.points.len() > 1
                && (q.points.len() > MAX_POINTS
                    || q.bytes > MAX_SERIES_BYTES
                    || q.points.front().is_some_and(|f| f.last_updated < cutoff))
            {
                *total -= q.pop_front();
            }
            // Global budget: evict from the largest series until under.
            while *total > MAX_TOTAL_BYTES {
                let Some(big) = series.values_mut().filter(|q| q.points.len() > 1).max_by_key(|q| q.bytes) else {
                    break;
                };
                *total -= big.pop_front();
            }
            p
        };
        if let Some(d) = &self.disk {
            match d.tx.try_send(Msg::Point(s.entity_id.to_string(), p)) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    if d.dropped.fetch_add(1, Ordering::Relaxed) % 10_000 == 0 {
                        tracing::warn!("the history database can't keep up; dropping points");
                    }
                }
                Err(TrySendError::Disconnected(_)) => {}
            }
        }
    }

    /// History of each entity over `[start, end]`: the state at `start` and the changes after.
    /// Recent windows come from memory; older ones from disk. Blocking when on disk (call it
    /// from `spawn_blocking`).
    pub fn series(
        &self,
        entity_ids: &[String],
        start: DateTime<Utc>,
        end: Option<DateTime<Utc>>,
    ) -> HashMap<String, EntityHistory> {
        let mut out = HashMap::new();
        for id in entity_ids {
            let s = self.one(id, start, end);
            if s.before.is_some() || !s.points.is_empty() {
                out.insert(id.clone(), s);
            }
        }
        out
    }

    fn one(&self, id: &str, start: DateTime<Utc>, end: Option<DateTime<Utc>>) -> EntityHistory {
        let hp = |p: &Point| HistPoint {
            state: p.state.to_string(),
            attributes: p.attributes.clone(),
            last_updated: p.last_updated,
        };
        let in_range = |t: DateTime<Utc>| t >= start && end.is_none_or(|e| t <= e);
        let (before, mut points, front) = {
            let g = self.inner.lock();
            match g.series.get(id) {
                Some(q) => (
                    q.points.iter().rev().find(|p| p.last_updated < start).map(hp),
                    q.points
                        .iter()
                        .filter(|p| in_range(p.last_updated))
                        .take(MAX_READ_POINTS)
                        .map(hp)
                        .collect::<Vec<_>>(),
                    q.points.front().map(|p| p.last_updated),
                ),
                None => (None, vec![], None),
            }
        };
        // Memory covers the window when it holds a point from before it.
        let Some(disk) = self.disk.as_ref().filter(|_| before.is_none()) else {
            return EntityHistory { before, points };
        };
        let upto = match (front, end) {
            (Some(f), Some(e)) => Some(f.min(e + chrono::Duration::microseconds(1))),
            (Some(f), None) => Some(f),
            (None, e) => e.map(|e| e + chrono::Duration::microseconds(1)),
        };
        match disk.read_one(id, start, upto) {
            Ok((b, mut older)) => {
                older.truncate(MAX_READ_POINTS);
                older.append(&mut points);
                older.truncate(MAX_READ_POINTS);
                EntityHistory { before: b, points: older }
            }
            Err(e) => {
                tracing::warn!(entity = id, "reading history from disk failed: {e}");
                if crate::sqlite_db::is_damaged(&e) {
                    let _ = disk.tx.try_send(Msg::Damaged);
                }
                EntityHistory { before, points }
            }
        }
    }

    /// HA `history/history_during_period` (minimal/compressed response format).
    pub fn history(
        &self,
        entity_ids: &[String],
        start: DateTime<Utc>,
        end: Option<DateTime<Utc>>,
        no_attributes: bool,
        minimal: bool,
    ) -> Value {
        let mut out = Map::new();
        for id in entity_ids {
            let s = self.one(id, start, end);
            let mut pts: Vec<Value> = Vec::new();
            let point = |p: &HistPoint, at: f64, first: bool| {
                let mut m = Map::new();
                m.insert("s".into(), json!(p.state));
                if !no_attributes && (first || !minimal) {
                    let a = serde_json::from_str::<Value>(&p.attributes).unwrap_or_else(|_| json!({}));
                    m.insert("a".into(), a);
                }
                m.insert("lu".into(), json!(at));
                Value::Object(m)
            };
            // State at the start of the window (HA's include_start_time_state).
            if let Some(b) = &s.before {
                pts.push(point(b, ts(&start), true));
            }
            for p in &s.points {
                let first = pts.is_empty();
                pts.push(point(p, ts(&p.last_updated), first));
            }
            if !pts.is_empty() {
                out.insert(id.clone(), Value::Array(pts));
            }
        }
        Value::Object(out)
    }

    /// [`Recorder::history`] off the async runtime.
    pub async fn history_async(
        self: &Arc<Self>,
        entity_ids: Vec<String>,
        start: DateTime<Utc>,
        end: Option<DateTime<Utc>>,
        no_attributes: bool,
        minimal: bool,
    ) -> Value {
        let r = self.clone();
        tokio::task::spawn_blocking(move || r.history(&entity_ids, start, end, no_attributes, minimal))
            .await
            .unwrap_or_else(|_| json!({}))
    }

    /// Entity ids with history on disk or in memory whose id starts with `prefix` (`""` for all).
    pub fn known_entities(&self, prefix: &str) -> Vec<String> {
        let mut ids: Vec<String> = self.inner.lock().series.keys().filter(|k| k.starts_with(prefix)).cloned().collect();
        if let Some(d) = &self.disk {
            let conn = d.read.lock();
            if let Ok(mut st) =
                conn.prepare_cached("SELECT entity_id FROM entities WHERE substr(entity_id, 1, ?1) = ?2")
            {
                let rows = st.query_map(params![prefix.len() as i64, prefix], |r| r.get::<_, String>(0));
                if let Ok(rows) = rows {
                    ids.extend(rows.flatten());
                }
            }
        }
        ids.sort();
        ids.dedup();
        ids
    }

    /// Where the database is, when on disk.
    pub fn path(&self) -> Option<&Path> {
        self.disk.as_ref().map(|d| d.path.as_path())
    }
}

// ------------------------------------------------------------------------------------- disk

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS entities (id INTEGER PRIMARY KEY, entity_id TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS attrs (id INTEGER PRIMARY KEY, hash INTEGER NOT NULL, json TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS attrs_hash ON attrs(hash);
CREATE TABLE IF NOT EXISTS states (id INTEGER PRIMARY KEY, entity INTEGER NOT NULL, state TEXT NOT NULL, attrs INTEGER NOT NULL, ts INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS states_entity_ts ON states(entity, ts);
CREATE INDEX IF NOT EXISTS states_ts ON states(ts);
CREATE TABLE IF NOT EXISTS activity (id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, context_id TEXT NOT NULL, direct INTEGER NOT NULL, actor TEXT NOT NULL, token_id TEXT NOT NULL, via TEXT NOT NULL, kind TEXT NOT NULL, entity_ids TEXT NOT NULL, detail TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS activity_ts ON activity(ts);
";

fn attrs_hash(json: &str) -> i64 {
    let mut h = std::hash::DefaultHasher::new();
    json.hash(&mut h);
    h.finish() as i64
}

impl Disk {
    fn open(o: &DiskOptions) -> anyhow::Result<Self> {
        let (w, read) = crate::sqlite_db::open(&o.path, SCHEMA)?;
        let (tx, rx) = std::sync::mpsc::sync_channel(QUEUE);
        let writer = Writer::new(w, o.clone(), read.clone());
        std::thread::Builder::new().name("runewatt-history".into()).spawn(move || writer.run(rx))?;
        Ok(Disk { tx, read, dropped: AtomicU64::new(0), path: o.path.clone() })
    }

    /// The last row before `start`, and rows in `[start, upto)` (or to the end).
    fn read_one(
        &self,
        id: &str,
        start: DateTime<Utc>,
        upto: Option<DateTime<Utc>>,
    ) -> rusqlite::Result<(Option<HistPoint>, Vec<HistPoint>)> {
        let conn = self.read.lock();
        let Some(eid) = conn
            .prepare_cached("SELECT id FROM entities WHERE entity_id = ?1")?
            .query_row([id], |r| r.get::<_, i64>(0))
            .optional()?
        else {
            return Ok((None, vec![]));
        };
        let row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<HistPoint> {
            Ok(HistPoint {
                state: r.get(0)?,
                attributes: Arc::from(r.get::<_, String>(1)?),
                last_updated: from_us(r.get(2)?),
            })
        };
        let s = start.timestamp_micros();
        let before = conn
            .prepare_cached(
                "SELECT s.state, a.json, s.ts FROM states s JOIN attrs a ON a.id = s.attrs \
                 WHERE s.entity = ?1 AND s.ts < ?2 ORDER BY s.ts DESC LIMIT 1",
            )?
            .query_row(params![eid, s], row)
            .optional()?;
        let e = upto.map_or(i64::MAX, |u| u.timestamp_micros());
        let mut st = conn.prepare_cached(
            "SELECT s.state, a.json, s.ts FROM states s JOIN attrs a ON a.id = s.attrs \
             WHERE s.entity = ?1 AND s.ts >= ?2 AND s.ts < ?3 ORDER BY s.ts LIMIT ?4",
        )?;
        let points =
            st.query_map(params![eid, s, e, MAX_READ_POINTS as i64], row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((before, points))
    }
}

/// The last row written for an entity.
struct Last {
    row: i64,
    state: Box<str>,
    attrs: i64,
    attrs_json: Arc<str>,
    ts: i64,
    /// Start of the current rate window, and rows added in it.
    window: i64,
    count: u32,
}

struct Writer {
    conn: Connection,
    opts: DiskOptions,
    entities: HashMap<String, i64>,
    last: HashMap<i64, Option<Last>>,
    last_purge: Option<Instant>,
    replacer: crate::sqlite_db::Replacer,
}

impl Writer {
    fn new(conn: Connection, opts: DiskOptions, read: Arc<Mutex<Connection>>) -> Self {
        let replacer = crate::sqlite_db::Replacer::new(&opts.path, SCHEMA, read);
        Writer { conn, opts, entities: HashMap::new(), last: HashMap::new(), last_purge: None, replacer }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        let mut batch: Vec<(String, Point)> = Vec::with_capacity(BATCH);
        let mut acts: Vec<Record> = Vec::new();
        let mut waiting: Vec<std::sync::mpsc::Sender<()>> = Vec::new();
        loop {
            if self.last_purge.is_none_or(|t| t.elapsed() >= PURGE_EVERY) {
                match runewatt_core::guard::guard("purging history", || self.purge(Utc::now())) {
                    Some(Ok(_)) => {}
                    Some(Err(e)) => {
                        tracing::warn!("purging old history failed: {e}");
                        if self.replacer.after_error(&e, &mut self.conn) {
                            self.reset();
                        }
                    }
                    None => self.reset(),
                }
                self.last_purge = Some(Instant::now());
            }
            let deadline = Instant::now() + Duration::from_secs(1);
            let mut closed = false;
            let mut closing = false;
            let mut damaged = false;
            while batch.len() + acts.len() < BATCH {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(Msg::Point(id, p)) => batch.push((id, p)),
                    Ok(Msg::Activity(r)) => acts.push(*r),
                    Ok(Msg::Flush(tx)) => {
                        waiting.push(tx);
                        break;
                    }
                    Ok(Msg::Close(tx)) => {
                        waiting.push(tx);
                        closing = true;
                        break;
                    }
                    Ok(Msg::Damaged) => damaged = true,
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => {
                        closed = true;
                        break;
                    }
                }
            }
            if damaged && self.replacer.reader_saw_damage(&mut self.conn) {
                self.reset();
            }
            if !batch.is_empty() {
                // A panic here (a bug) must not end the thread: history would silently stop
                // reaching the disk. The batch is lost; the next one starts from a clean slate.
                match runewatt_core::guard::guard("the history writer", || self.write(&batch)) {
                    Some(Ok(())) => {}
                    Some(Err(e)) => {
                        tracing::warn!(points = batch.len(), "writing history failed: {e}");
                        self.last.clear();
                        // A damaged file is replaced; the batch then goes into the new one.
                        if self.replacer.after_error(&e, &mut self.conn) {
                            self.reset();
                            if let Some(Err(e)) =
                                runewatt_core::guard::guard("the history writer", || self.write(&batch))
                            {
                                tracing::warn!(points = batch.len(), "writing history failed: {e}");
                                self.last.clear();
                            }
                        }
                    }
                    None => self.reset(),
                }
            }
            batch.clear();
            if !acts.is_empty() {
                match runewatt_core::guard::guard("the history writer", || self.write_activity(&acts)) {
                    Some(Ok(())) => {}
                    Some(Err(e)) => {
                        tracing::warn!(entries = acts.len(), "writing the activity log failed: {e}");
                        if self.replacer.after_error(&e, &mut self.conn) {
                            self.reset();
                        }
                    }
                    None => self.reset(),
                }
                acts.clear();
            }
            // A flush (shutdown) moves everything into the database file itself, so the file
            // is complete on its own: for backups, and so damage to it is seen on the next start.
            if !waiting.is_empty() {
                crate::sqlite_db::checkpoint(&self.conn);
            }
            if closing {
                self.replacer.close(&mut self.conn);
            }
            for w in waiting.drain(..) {
                let _ = w.send(());
            }
            if closed || closing {
                return;
            }
        }
    }

    /// After a panic or a new database file: roll back whatever transaction is open and forget
    /// every cache.
    fn reset(&mut self) {
        if !self.conn.is_autocommit() {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
        self.entities.clear();
        self.last.clear();
    }

    fn entity(&mut self, id: &str) -> rusqlite::Result<i64> {
        if let Some(e) = self.entities.get(id) {
            return Ok(*e);
        }
        self.conn.prepare_cached("INSERT OR IGNORE INTO entities (entity_id) VALUES (?1)")?.execute([id])?;
        let e =
            self.conn.prepare_cached("SELECT id FROM entities WHERE entity_id = ?1")?.query_row([id], |r| r.get(0))?;
        self.entities.insert(id.to_owned(), e);
        Ok(e)
    }

    fn load_last(&self, eid: i64) -> rusqlite::Result<Option<Last>> {
        self.conn
            .prepare_cached(
                "SELECT s.id, s.state, s.attrs, a.json, s.ts FROM states s JOIN attrs a ON a.id = s.attrs \
                 WHERE s.entity = ?1 ORDER BY s.ts DESC LIMIT 1",
            )?
            .query_row([eid], |r| {
                Ok(Last {
                    row: r.get(0)?,
                    state: r.get::<_, String>(1)?.into(),
                    attrs: r.get(2)?,
                    attrs_json: Arc::from(r.get::<_, String>(3)?),
                    ts: r.get(4)?,
                    window: 0,
                    count: 0,
                })
            })
            .optional()
    }

    fn intern(&self, json: &str) -> rusqlite::Result<i64> {
        let h = attrs_hash(json);
        if let Some(id) = self
            .conn
            .prepare_cached("SELECT id FROM attrs WHERE hash = ?1 AND json = ?2")?
            .query_row(params![h, json], |r| r.get(0))
            .optional()?
        {
            return Ok(id);
        }
        self.conn.prepare_cached("INSERT INTO attrs (hash, json) VALUES (?1, ?2)")?.execute(params![h, json])?;
        Ok(self.conn.last_insert_rowid())
    }

    fn write_activity(&mut self, acts: &[Record]) -> rusqlite::Result<()> {
        self.conn.execute_batch("BEGIN")?;
        let r = (|| {
            let mut st = self.conn.prepare_cached(
                "INSERT INTO activity (ts, context_id, direct, actor, token_id, via, kind, entity_ids, detail) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for a in acts {
                st.execute(params![
                    a.time.timestamp_micros(),
                    a.context_id,
                    a.direct,
                    a.actor.to_json().to_string(),
                    a.actor.token_id,
                    a.actor.via.as_str(),
                    a.kind,
                    serde_json::to_string(&a.entity_ids).unwrap_or_else(|_| "[]".into()),
                    a.detail.to_string(),
                ])?;
            }
            Ok(())
        })();
        match r {
            Ok(()) => self.conn.execute_batch("COMMIT"),
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    fn write(&mut self, batch: &[(String, Point)]) -> rusqlite::Result<()> {
        self.conn.execute_batch("BEGIN")?;
        let r = (|| {
            for (id, p) in batch {
                #[cfg(test)]
                assert!(id != "test.writer_bug", "a bug in the history writer");
                #[cfg(test)]
                if id == "test.disk_damage" && !self.opts.path.with_extension("damaged-once").exists() {
                    let _ = std::fs::write(self.opts.path.with_extension("damaged-once"), b"");
                    return Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                        Some("test damage".into()),
                    ));
                }
                self.write_one(id, p)?;
            }
            Ok(())
        })();
        match r {
            Ok(()) => self.conn.execute_batch("COMMIT"),
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    fn write_one(&mut self, id: &str, p: &Point) -> rusqlite::Result<()> {
        let eid = self.entity(id)?;
        if !self.last.contains_key(&eid) {
            let l = self.load_last(eid)?;
            self.last.insert(eid, l);
        }
        let t = p.last_updated.timestamp_micros();
        let last = self.last.get(&eid).and_then(Option::as_ref);
        if let Some(l) = last {
            // Out of order, or seen already (a restart re-records current states).
            if t < l.ts || (t == l.ts && *l.state == *p.state && *l.attrs_json == *p.attributes) {
                return Ok(());
            }
        }
        let attrs = match last {
            Some(l) if *l.attrs_json == *p.attributes => l.attrs,
            _ => self.intern(&p.attributes)?,
        };
        let minute = t.div_euclid(60_000_000);
        let (same_state_soon, over_rate) = match last {
            Some(l) => (
                p.attribute_only && *l.state == *p.state && t - l.ts < COLLAPSE_US,
                l.window == minute && l.count >= DISK_POINTS_PER_MINUTE,
            ),
            None => (false, false),
        };
        let slot = self.last.get_mut(&eid).expect("loaded above");
        match slot {
            Some(l) if same_state_soon => {
                // Attributes changed shortly after: keep the row's time (when the state began).
                self.conn
                    .prepare_cached("UPDATE states SET attrs = ?1 WHERE id = ?2")?
                    .execute(params![attrs, l.row])?;
                l.attrs = attrs;
                l.attrs_json = p.attributes.clone();
            }
            Some(l) if over_rate => {
                // Flapping: the last row becomes the newest state.
                self.conn
                    .prepare_cached("UPDATE states SET state = ?1, attrs = ?2, ts = ?3 WHERE id = ?4")?
                    .execute(params![&*p.state, attrs, t, l.row])?;
                l.state = p.state.clone();
                l.attrs = attrs;
                l.attrs_json = p.attributes.clone();
                l.ts = t;
            }
            _ => {
                self.conn
                    .prepare_cached("INSERT INTO states (entity, state, attrs, ts) VALUES (?1, ?2, ?3, ?4)")?
                    .execute(params![eid, &*p.state, attrs, t])?;
                let row = self.conn.last_insert_rowid();
                let (window, count) = match slot {
                    Some(l) if l.window == minute => (minute, l.count + 1),
                    _ => (minute, 1),
                };
                *slot = Some(Last {
                    row,
                    state: p.state.clone(),
                    attrs,
                    attrs_json: p.attributes.clone(),
                    ts: t,
                    window,
                    count,
                });
            }
        }
        Ok(())
    }

    fn size(&self) -> rusqlite::Result<u64> {
        let pages: i64 = self.conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        let free: i64 = self.conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
        let size: i64 = self.conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        Ok(((pages - free).max(0) * size) as u64)
    }

    /// Drop rows older than the retention, then the oldest rows while over the size limit.
    /// The audit trail (`change` and `system` activity) is kept for [`AUDIT_DAYS`] whatever
    /// history's retention, and isn't dropped for size: it's small.
    fn purge(&mut self, now: DateTime<Utc>) -> rusqlite::Result<()> {
        let cutoff = (now - chrono::Duration::days(self.opts.keep_days.max(1) as i64)).timestamp_micros();
        let audit_cutoff = (now - chrono::Duration::days(AUDIT_DAYS)).timestamp_micros().min(cutoff);
        let mut removed = self.conn.execute("DELETE FROM states WHERE ts < ?1", [cutoff])?;
        removed += self
            .conn
            .execute(&format!("DELETE FROM activity WHERE ts < ?1 AND kind NOT IN {AUDIT_KINDS}"), [cutoff])?;
        removed += self.conn.execute("DELETE FROM activity WHERE ts < ?1", [audit_cutoff])?;
        // Over the size limit, the oldest rows go a bounded batch at a time: a purge never holds
        // millions of rows in memory at once, and stops as soon as the database fits.
        let mut batches = 0u32;
        while self.size()? > self.opts.max_bytes {
            let n = self
                .conn
                .execute("DELETE FROM states WHERE id IN (SELECT id FROM states ORDER BY ts LIMIT ?1)", [PURGE_ROWS])?;
            let oldest = self.conn.query_row("SELECT min(ts) FROM states", [], |r| r.get::<_, Option<i64>>(0))?;
            removed += n + match oldest {
                Some(t) => self
                    .conn
                    .execute(&format!("DELETE FROM activity WHERE ts < ?1 AND kind NOT IN {AUDIT_KINDS}"), [t])?,
                None => self.conn.execute(&format!("DELETE FROM activity WHERE kind NOT IN {AUDIT_KINDS}"), [])?,
            };
            if n == 0 {
                break;
            }
            // Attributes nothing points at any more count toward the size too.
            batches += 1;
            if batches.is_multiple_of(10) {
                self.conn.execute("DELETE FROM attrs WHERE id NOT IN (SELECT DISTINCT attrs FROM states)", [])?;
            }
        }
        if removed > 0 {
            self.conn.execute("DELETE FROM attrs WHERE id NOT IN (SELECT DISTINCT attrs FROM states)", [])?;
            self.conn.execute_batch("PRAGMA incremental_vacuum;")?;
            self.last.clear();
            tracing::debug!(removed, "purged old history");
        }
        Ok(())
    }
}

// ----------------------------------------------------------------------------- activity log

/// How long the audit trail is kept.
const AUDIT_DAYS: i64 = 400;
/// The activity kinds that make up the audit trail, as SQL.
const AUDIT_KINDS: &str = "('change', 'system')";
/// How many history rows one step of a size purge deletes.
const PURGE_ROWS: i64 = 20_000;

/// The activity log kept in `history.db`, for as long as history is (`activity.rs` in
/// runewatt-api). Without a database the log stays in memory only.
impl ActivityStore for Recorder {
    fn append(&self, r: Record) {
        let Some(d) = &self.disk else { return };
        match d.tx.try_send(Msg::Activity(Box::new(r))) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => {
                if d.dropped.fetch_add(1, Ordering::Relaxed) % 10_000 == 0 {
                    tracing::warn!("the history database can't keep up; dropping activity log entries");
                }
            }
        }
    }

    fn older(
        &self,
        before_time: Option<DateTime<Utc>>,
        before_seq: Option<i64>,
        filter: &ActivityFilter,
        limit: usize,
    ) -> Vec<Record> {
        let Some(d) = &self.disk else { return Vec::new() };
        match read_activity(&d.read.lock(), before_time, before_seq, filter, limit) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("reading the activity log from disk failed: {e}");
                if crate::sqlite_db::is_damaged(&e) {
                    let _ = d.tx.try_send(Msg::Damaged);
                }
                Vec::new()
            }
        }
    }
}

fn read_activity(
    conn: &Connection,
    before_time: Option<DateTime<Utc>>,
    before_seq: Option<i64>,
    f: &ActivityFilter,
    limit: usize,
) -> rusqlite::Result<Vec<Record>> {
    let mut st = conn.prepare_cached(
        "SELECT id, ts, context_id, direct, actor, kind, entity_ids, detail FROM activity \
         WHERE (?1 IS NULL OR ts < ?1) AND (?2 IS NULL OR id < ?2) AND (?3 IS NULL OR ts >= ?3) \
           AND (?4 IS NULL OR ts < ?4) AND (?5 IS NULL OR token_id = ?5) AND (?6 IS NULL OR via = ?6) \
           AND (?7 IS NULL OR instr(entity_ids, ?7) > 0) AND (?9 = 0 OR kind IN ('change', 'system')) \
         ORDER BY id DESC LIMIT ?8",
    )?;
    let quoted = f.entity_id.as_ref().map(|e| serde_json::to_string(e).unwrap_or_default());
    let rows = st.query_map(
        params![
            before_time.map(|t| t.timestamp_micros()),
            before_seq,
            f.since.map(|t| t.timestamp_micros()),
            f.before.map(|t| t.timestamp_micros()),
            f.token_id,
            f.via.map(Via::as_str),
            quoted,
            limit as i64,
            f.audit,
        ],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
            ))
        },
    )?;
    let mut out = Vec::new();
    for row in rows {
        let (seq, ts, context_id, direct, actor, kind, entity_ids, detail) = row?;
        // A row this version can't read is skipped, not an error.
        let Some(actor) = serde_json::from_str(&actor).ok().and_then(|v| Actor::from_json(&v)) else { continue };
        out.push(Record {
            seq,
            time: from_us(ts),
            context_id,
            direct,
            actor,
            kind,
            entity_ids: serde_json::from_str(&entity_ids).unwrap_or_default(),
            detail: serde_json::from_str(&detail).unwrap_or(Value::Null),
        });
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------- API

/// Serves `history/history_during_period`.
pub struct HistoryExt(pub Arc<Recorder>);

fn parse_time(v: Option<&Value>) -> Result<Option<DateTime<Utc>>, WsError> {
    match v.and_then(Value::as_str) {
        None => Ok(None),
        Some(s) => DateTime::parse_from_rfc3339(s)
            .map(|d| Some(d.with_timezone(&Utc)))
            .map_err(|_| WsError::invalid(format!("Invalid datetime: {s}"))),
    }
}

fn history_params() -> Value {
    json!({"type": "object", "required": ["start_time", "entity_ids"], "properties": {
        "start_time": {"type": "string", "format": "date-time"},
        "end_time": {"type": "string", "format": "date-time"},
        "entity_ids": {"type": "array", "items": {"type": "string"}},
        "no_attributes": {"type": "boolean"},
        "minimal_response": {"type": "boolean"}
    }})
}

fn history_result() -> Value {
    json!({"type": "object", "description": "entity_id → [{s: state, a?: attributes, lu: epoch seconds}]",
           "additionalProperties": {"type": "array", "items": {"type": "object"}}})
}

/// `GET /api/runewatt/history` — the recorder over REST (for scripts and MCP agents).
pub fn history_routes(rec: Arc<Recorder>) -> Vec<RouteSpec> {
    vec![
        RouteSpec::get(
            "/api/runewatt/history",
            "get_history",
            "history",
            Need::HistoryRead,
            "State history of entities over a period",
            move || {
                let rec = rec.clone();
                axum::routing::get(
                    move |axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>,
                          runewatt_api::Authed(p): runewatt_api::Authed| {
                        let rec = rec.clone();
                        async move {
                            use axum::response::IntoResponse;
                            let bad = |m: String| runewatt_api::rest::message(axum::http::StatusCode::BAD_REQUEST, m);
                            let start = match q.get("start_time").map(|s| DateTime::parse_from_rfc3339(s)) {
                                Some(Ok(t)) => t.with_timezone(&Utc),
                                Some(Err(_)) => return bad("start_time must be an RFC 3339 date-time".into()),
                                None => Utc::now() - chrono::TimeDelta::days(1),
                            };
                            let end = match q.get("end_time").map(|s| DateTime::parse_from_rfc3339(s)) {
                                Some(Ok(t)) => Some(t.with_timezone(&Utc)),
                                Some(Err(_)) => return bad("end_time must be an RFC 3339 date-time".into()),
                                None => None,
                            };
                            let Some(ids) = q.get("entity_ids") else {
                                return bad("entity_ids is required (comma-separated)".into());
                            };
                            let ids: Vec<String> = ids
                                .split(',')
                                .map(|s| s.trim().to_owned())
                                .filter(|e| !e.is_empty() && p.scopes.can_read_entity(e))
                                .take(100)
                                .collect();
                            let flag = |k: &str| q.get(k).is_some_and(|v| v != "false" && v != "0");
                            let mut h = rec
                                .history_async(ids, start, end, flag("no_attributes"), flag("minimal_response"))
                                .await;
                            redact_history(&p.scopes, &mut h);
                            axum::Json(h).into_response()
                        }
                    },
                )
            },
        )
        .describe(
            "Recent history comes from memory, older history from history.db (kept for the days set in Settings).",
        )
        .query(
            "entity_ids",
            true,
            "Comma-separated entity ids (unreadable ones are skipped; max 100)",
            json!({"type": "string"}),
        )
        .query("start_time", false, "RFC 3339; default 24 hours ago", json!({"type": "string", "format": "date-time"}))
        .query("end_time", false, "RFC 3339; default now", json!({"type": "string", "format": "date-time"}))
        .query("minimal_response", false, "Attributes only on the first point", json!({"type": "boolean"}))
        .query("no_attributes", false, "Omit attributes", json!({"type": "boolean"}))
        .response(history_result()),
    ]
}

impl WsExtension for HistoryExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "history/history_during_period",
                Need::HistoryRead,
                "State history of entities (unreadable ones are skipped)",
            )
            .params(history_params())
            .result(history_result()),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty != "history/history_during_period" {
            return None;
        }
        let rec = self.0.clone();
        Some(
            async move {
                let start =
                    parse_time(req.msg.get("start_time"))?.ok_or_else(|| WsError::invalid("start_time is required"))?;
                let end = parse_time(req.msg.get("end_time"))?;
                let ids: Vec<String> = match req.msg.get("entity_ids") {
                    Some(Value::String(s)) => vec![s.clone()],
                    Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).take(100).collect(),
                    _ => return Err(WsError::invalid("entity_ids is required")),
                };
                // Entity-level filtering: history of entities the token can't read is omitted.
                let ids: Vec<String> = ids.into_iter().filter(|e| req.scopes.can_read_entity(e)).collect();
                let flag = |k: &str| req.msg.get(k).and_then(Value::as_bool).unwrap_or(false);
                let mut h = rec.history_async(ids, start, end, flag("no_attributes"), flag("minimal_response")).await;
                redact_history(&req.scopes, &mut h);
                Ok(h)
            }
            .boxed(),
        )
    }
}

/// History as [`Recorder::history`] answers it (`{entity: [{s, a, lu}, …]}`), without the
/// positions a share link may not see (`ScopeSet::hides_position`).
fn redact_history(scopes: &runewatt_api::scope::ScopeSet, h: &mut Value) {
    let Value::Object(m) = h else { return };
    for (id, pts) in m.iter_mut() {
        if !scopes.hides_position(id) {
            continue;
        }
        for p in pts.as_array_mut().into_iter().flatten() {
            scopes.redact_state_json(id, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_core::{Context, EntityId};

    fn state_at(id: &str, st: &str, pad: usize, i: u64, at: DateTime<Utc>) -> State {
        let mut attrs = Map::new();
        attrs.insert("pad".into(), json!("x".repeat(pad)));
        attrs.insert("i".into(), json!(i));
        State {
            entity_id: EntityId::new(id).unwrap(),
            state: st.into(),
            attributes: attrs,
            last_changed: at,
            last_reported: at,
            last_updated: at,
            context: Context::new(),
        }
    }

    fn state(id: &str, st: &str, pad: usize, i: u64) -> State {
        state_at(id, st, pad, i, Utc::now())
    }

    /// Review H1 (f7): alternating states with large attributes must not grow host memory
    /// without bound.
    #[test]
    fn recorder_memory_is_bounded() {
        let r = Recorder::default();
        // Oversize attributes (200 KB, like the PoC) are not kept at all.
        for i in 0..3000u64 {
            r.record(&state("sensor.bloat", if i % 2 == 0 { "a" } else { "b" }, 200_000, i));
        }
        assert!(r.total_bytes() <= MAX_SERIES_BYTES, "{}", r.total_bytes());
        // 15 KB attributes are kept, but capped per series...
        for i in 0..3000u64 {
            r.record(&state("sensor.big", if i % 2 == 0 { "a" } else { "b" }, 15_000, i));
        }
        assert!(r.total_bytes() <= 2 * MAX_SERIES_BYTES + MAX_RECORDED_ATTR_BYTES, "{}", r.total_bytes());
        // ...and across many entities the global budget holds.
        for e in 0..200 {
            for i in 0..80u64 {
                r.record(&state(&format!("sensor.e{e}"), if i % 2 == 0 { "a" } else { "b" }, 15_000, i));
            }
        }
        assert!(r.total_bytes() <= MAX_TOTAL_BYTES, "{}", r.total_bytes());
        // A small, quiet entity still has its history.
        r.record(&state("sensor.quiet", "1", 10, 0));
        r.record(&state("sensor.quiet", "2", 10, 1));
        let h = r.history(&["sensor.quiet".into()], Utc::now() - chrono::Duration::hours(1), None, true, true);
        assert_eq!(h["sensor.quiet"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn attribute_chatter_keeps_when_the_state_began() {
        let dir = tempfile::tempdir().unwrap();
        let r = disk_recorder(dir.path(), 10, 1 << 30);
        let t0 = Utc::now() - chrono::Duration::minutes(10);
        let at = |s: i64| t0 + chrono::Duration::seconds(s);
        r.record(&state_at("sensor.t", "off", 1, 0, at(0)));
        r.record(&state_at("sensor.t", "on", 1, 1, at(10)));
        for i in 0..4 {
            let mut report = state_at("sensor.t", "on", 1, 2 + i, at(11 + i as i64));
            report.last_changed = at(10);
            r.record(&report);
        }
        let check = |r: &Recorder| {
            let s = r.series(&["sensor.t".into()], t0 - chrono::Duration::seconds(1), None).remove("sensor.t").unwrap();
            let pts: Vec<(&str, i64)> =
                s.points.iter().map(|p| (p.state.as_str(), p.last_updated.timestamp_micros())).collect();
            assert_eq!(pts, [("off", at(0).timestamp_micros()), ("on", at(10).timestamp_micros())]);
            assert_eq!(s.points[1].attributes()["i"], 5, "the newest attributes");
        };
        check(&r);
        assert!(r.close(Duration::from_secs(5)));
        drop(r);
        let reopened = disk_recorder(dir.path(), 10, 1 << 30);
        check(&reopened);
    }

    #[test]
    fn forced_identical_samples_are_preserved_in_memory_and_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let r = disk_recorder(dir.path(), 10, 1 << 30);
        let start = Utc::now() - chrono::Duration::minutes(1);
        r.record(&state_at("sensor.forced", "unknown", 0, 0, start));
        for i in 1..=3 {
            // A forced write advances last_changed even when its state and attributes repeat.
            r.record(&state_at("sensor.forced", "12", 0, 0, start + chrono::Duration::milliseconds(i * 50)));
        }
        let check = |r: &Recorder| {
            let history = r.history(&["sensor.forced".into()], start, None, true, false);
            let points = history["sensor.forced"].as_array().unwrap();
            assert_eq!(points.iter().filter(|p| p["s"] == "12").count(), 3, "{history}");
            assert!(points.windows(2).all(|p| p[0]["lu"].as_f64() < p[1]["lu"].as_f64()));
        };
        check(&r);
        assert!(r.close(Duration::from_secs(5)));
        drop(r);
        let reopened = disk_recorder(dir.path(), 10, 1 << 30);
        check(&reopened);
    }

    fn disk_recorder(dir: &Path, keep_days: u32, max_bytes: u64) -> Recorder {
        let o = DiskOptions { path: dir.join(HISTORY_DB), keep_days, max_bytes };
        Recorder { inner: Mutex::default(), disk: Some(Disk::open(&o).unwrap()) }
    }

    /// After a flush (as at shutdown) the database file is complete on its own: the
    /// write-ahead log is empty. Otherwise damage to the file could hide behind the log.
    #[test]
    fn a_flush_leaves_everything_in_the_database_file() {
        let dir = tempfile::tempdir().unwrap();
        let r = disk_recorder(dir.path(), 10, 1 << 30);
        let t0 = Utc::now() - chrono::Duration::minutes(5);
        for i in 0..50 {
            r.record(&state_at(
                "light.lamp",
                if i % 2 == 0 { "on" } else { "off" },
                1,
                i,
                t0 + chrono::Duration::seconds(i as i64),
            ));
        }
        assert!(r.flush(Duration::from_secs(5)));
        let wal = dir.path().join(format!("{HISTORY_DB}-wal"));
        assert_eq!(std::fs::metadata(&wal).map_or(0, |m| m.len()), 0, "the WAL was checkpointed and truncated");
        let copy = dir.path().join("copy.db");
        std::fs::copy(dir.path().join(HISTORY_DB), &copy).unwrap();
        let n: i64 =
            Connection::open(&copy).unwrap().query_row("SELECT count(*) FROM states", [], |x| x.get(0)).unwrap();
        assert_eq!(n, 50, "a copy of the file alone has every row");
    }

    /// A panic in the writer (mid-transaction) loses that batch, never the thread: later
    /// points still reach the disk.
    #[test]
    fn the_history_writer_survives_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let r = disk_recorder(dir.path(), 10, 1 << 30);
        let t0 = Utc::now() - chrono::Duration::minutes(5);
        r.record(&state_at("light.lamp", "on", 1, 0, t0));
        r.record(&state_at("test.writer_bug", "x", 1, 0, t0));
        assert!(r.flush(Duration::from_secs(5)));
        r.record(&state_at("light.lamp", "off", 1, 1, t0 + chrono::Duration::seconds(1)));
        assert!(r.flush(Duration::from_secs(5)), "the writer thread is still there");
        let disk = r.disk.as_ref().unwrap();
        let rows: Vec<String> = disk
            .read
            .lock()
            .prepare("SELECT s.state FROM states s JOIN entities e ON e.id = s.entity ORDER BY s.ts")
            .unwrap()
            .query_map([], |x| x.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows, ["off"], "the bad batch rolled back whole; the next one was written");
    }

    fn disk_states(r: &Recorder) -> Vec<String> {
        r.disk
            .as_ref()
            .unwrap()
            .read
            .lock()
            .prepare(
                "SELECT e.entity_id || '=' || s.state FROM states s JOIN entities e ON e.id = s.entity ORDER BY s.id",
            )
            .unwrap()
            .query_map([], |x| x.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn set_aside(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(&format!("{HISTORY_DB}.corrupt-")))
            .collect()
    }

    /// SQLite reporting damage while writing: the file is set aside, a new one starts, and the
    /// batch that hit the damage goes into the new one.
    #[test]
    fn a_write_that_finds_damage_moves_to_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let r = disk_recorder(dir.path(), 10, 1 << 30);
        let t0 = Utc::now() - chrono::Duration::minutes(5);
        r.record(&state_at("light.lamp", "on", 1, 0, t0));
        assert!(r.flush(Duration::from_secs(5)));
        r.record(&state_at("light.lamp", "off", 1, 1, t0 + chrono::Duration::seconds(1)));
        r.record(&state_at("test.disk_damage", "x", 1, 0, t0 + chrono::Duration::seconds(1)));
        assert!(r.flush(Duration::from_secs(5)));
        assert_eq!(set_aside(dir.path()).len(), 1);
        assert_eq!(disk_states(&r), ["light.lamp=off", "test.disk_damage=x"], "the new file has the retried batch");
        r.record(&state_at("light.lamp", "on", 1, 2, t0 + chrono::Duration::seconds(2)));
        assert!(r.flush(Duration::from_secs(5)));
        assert_eq!(disk_states(&r).len(), 3, "and keeps recording");
    }

    /// Real damage that opening the file doesn't notice (bad data pages, good header): the
    /// first read that trips over it gets the file replaced, and recording carries on.
    #[test]
    fn damage_found_by_a_read_mid_run_moves_to_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let t0 = Utc::now() - chrono::Duration::days(1);
        {
            let r = disk_recorder(dir.path(), 10, 1 << 30);
            for i in 0..400u64 {
                r.record(&state_at(
                    &format!("sensor.s{}", i % 40),
                    &i.to_string(),
                    200,
                    i,
                    t0 + chrono::Duration::seconds(i as i64),
                ));
            }
            assert!(r.flush(Duration::from_secs(5)));
        }
        let path = dir.path().join(HISTORY_DB);
        let mut bytes = std::fs::read(&path).unwrap();
        let page = u16::from_be_bytes([bytes[16], bytes[17]]) as usize;
        assert!(bytes.len() > 4 * page, "several pages to damage");
        bytes[page..].fill(0xFF);
        std::fs::write(&path, &bytes).unwrap();

        let r = disk_recorder(dir.path(), 10, 1 << 30);
        assert!(set_aside(dir.path()).is_empty(), "opening didn't notice");
        let got = r.series(&["sensor.s1".into()], t0 - chrono::Duration::hours(1), None);
        assert!(got.get("sensor.s1").is_none_or(|h| h.points.is_empty()), "the damaged rows can't be read");
        r.record(&state_at("light.lamp", "on", 1, 0, Utc::now()));
        assert!(r.flush(Duration::from_secs(5)));
        assert_eq!(set_aside(dir.path()).len(), 1, "the damaged file was set aside");
        assert_eq!(disk_states(&r), ["light.lamp=on"], "recording carries on in a new file");
    }

    #[test]
    fn history_survives_restarts_and_older_reads_come_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let t0 = Utc::now() - chrono::Duration::days(3);
        let at = |m: i64| t0 + chrono::Duration::minutes(m);
        {
            let r = disk_recorder(dir.path(), 10, 1 << 30);
            for m in 0..10 {
                r.record(&state_at("light.lamp", if m % 2 == 0 { "on" } else { "off" }, 1, m as u64, at(m)));
            }
            // Big attributes aren't stored; the state is.
            r.record(&state_at("sensor.big", "1", 20_000, 0, at(0)));
            assert!(r.flush(Duration::from_secs(5)));
        }
        let r = disk_recorder(dir.path(), 10, 1 << 30);
        // Memory is empty after the restart: everything comes from disk.
        let s =
            r.series(&["light.lamp".into(), "sensor.big".into()], at(3) + chrono::Duration::seconds(30), Some(at(6)));
        let lamp = &s["light.lamp"];
        assert_eq!(lamp.before.as_ref().unwrap().state, "off", "the state at the start (minute 3)");
        let states: Vec<&str> = lamp.points.iter().map(|p| p.state.as_str()).collect();
        assert_eq!(states, ["on", "off", "on"], "minutes 4, 5, 6");
        assert_eq!(lamp.points[0].attributes()["i"], 4);
        assert_eq!(&*s["sensor.big"].before.as_ref().unwrap().attributes, "{}");

        // New points land in memory; a window reaching back merges disk and memory.
        r.record(&state_at("light.lamp", "off", 1, 99, at(20)));
        let h = r.history(&["light.lamp".into()], at(8) + chrono::Duration::seconds(1), None, true, false);
        let got: Vec<&str> = h["light.lamp"].as_array().unwrap().iter().map(|p| p["s"].as_str().unwrap()).collect();
        assert_eq!(got, ["on", "off", "off"], "start state (minute 8), minute 9 from disk, minute 20 from memory");
        // A restart re-recording the same state doesn't add a row.
        assert!(r.flush(Duration::from_secs(5)));
        let rows = |r: &Recorder| -> i64 {
            r.disk.as_ref().unwrap().read.lock().query_row("SELECT count(*) FROM states", [], |x| x.get(0)).unwrap()
        };
        let n = rows(&r);
        r.record(&state_at("light.lamp", "off", 1, 99, at(20)));
        assert!(r.flush(Duration::from_secs(5)));
        assert_eq!(rows(&r), n);
        assert_eq!(r.known_entities("light."), ["light.lamp"]);
    }

    #[test]
    fn disk_purges_by_age_and_caps_flapping() {
        let dir = tempfile::tempdir().unwrap();
        let r = disk_recorder(dir.path(), 2, 1 << 30);
        let now = Utc::now();
        r.record(&state_at("sensor.old", "1", 1, 0, now - chrono::Duration::days(5)));
        r.record(&state_at("sensor.new", "1", 1, 0, now - chrono::Duration::hours(1)));
        // 500 changes in one minute: capped at DISK_POINTS_PER_MINUTE rows.
        let m0 = now - chrono::Duration::minutes(30);
        let m0 = m0 - chrono::Duration::microseconds(m0.timestamp_micros().rem_euclid(60_000_000));
        for i in 0..500i64 {
            r.record(&state_at(
                "sensor.flap",
                if i % 2 == 0 { "a" } else { "b" },
                1,
                i as u64,
                m0 + chrono::Duration::milliseconds(i * 100),
            ));
        }
        assert!(r.flush(Duration::from_secs(10)));
        let d = r.disk.as_ref().unwrap();
        let count = |e: &str| -> i64 {
            d.read
                .lock()
                .query_row(
                    "SELECT count(*) FROM states s JOIN entities e ON e.id = s.entity WHERE e.entity_id = ?1",
                    [e],
                    |x| x.get(0),
                )
                .unwrap()
        };
        assert_eq!(count("sensor.flap"), DISK_POINTS_PER_MINUTE as i64);
        let last = r.series(&["sensor.flap".into()], m0, None).remove("sensor.flap").unwrap();
        assert_eq!(last.points.last().unwrap().state, "b", "the last row holds the newest state");
        // The purge runs at start; run one now.
        let mut w = Writer::new(
            crate::sqlite_db::connect(&d.path).unwrap(),
            DiskOptions { path: d.path.clone(), keep_days: 2, max_bytes: 1 << 30 },
            d.read.clone(),
        );
        w.purge(Utc::now()).unwrap();
        assert_eq!(count("sensor.old"), 0);
        assert_eq!(count("sensor.new"), 1);
        // Over the size limit, the oldest day goes.
        let mut w = Writer::new(
            crate::sqlite_db::connect(&d.path).unwrap(),
            DiskOptions { path: d.path.clone(), keep_days: 30, max_bytes: 0 },
            d.read.clone(),
        );
        w.purge(Utc::now()).unwrap();
        assert_eq!(count("sensor.new"), 0);
    }

    #[test]
    fn a_size_purge_keeps_the_newest_history_that_fits() {
        let dir = tempfile::tempdir().unwrap();
        let r = disk_recorder(dir.path(), 30, 1 << 30);
        r.record(&state_at("sensor.a", "1", 1, 0, Utc::now()));
        assert!(r.flush(Duration::from_secs(5)));
        let d = r.disk.as_ref().unwrap();
        let mut w = Writer::new(
            crate::sqlite_db::connect(&d.path).unwrap(),
            DiskOptions { path: d.path.clone(), keep_days: 30, max_bytes: 1 << 30 },
            d.read.clone(),
        );
        // An hour of history: less than a day, the step the purge used to take.
        let (entity, attrs): (i64, i64) =
            w.conn.query_row("SELECT entity, attrs FROM states LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let start = Utc::now().timestamp_micros() - 3_600_000_000;
        let tx = w.conn.transaction().unwrap();
        for i in 0..50_000i64 {
            tx.execute(
                "INSERT INTO states (entity, state, attrs, ts) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![entity, format!("{i:0>100}"), attrs, start + i * 70_000],
            )
            .unwrap();
        }
        tx.commit().unwrap();
        let full = w.size().unwrap();
        w.opts.max_bytes = full / 2;
        w.purge(Utc::now()).unwrap();
        assert!(w.size().unwrap() <= full / 2);
        let rows = |q: &str| -> i64 { w.conn.query_row(q, [], |r| r.get(0)).unwrap() };
        let left = rows("SELECT count(*) FROM states");
        assert!(left > 5_000, "only what's needed goes: {left} rows left");
        let newest = start + 49_999 * 70_000;
        assert_eq!(rows(&format!("SELECT count(*) FROM states WHERE ts >= {newest}")), 2, "the newest rows stay");
    }
}
