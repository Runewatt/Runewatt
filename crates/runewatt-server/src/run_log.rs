//! Automation runs on disk (`traces.db` in the config dir), so a run can be looked at after
//! the engine's last 20 in memory have moved on, and after a restart.
//!
//! The engine hands every finished real run (not dry runs or replays) to the server, which
//! queues it for a writer thread. Old runs are purged hourly by age, then the oldest go while
//! the file is over its size limit. Each automation also keeps at most
//! [`MAX_RUNS_PER_AUTOMATION`], so one that fires every few seconds can't push everyone
//! else's runs out.

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use runewatt_automation::Trace;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::time::{Duration, Instant};

/// File name of the runs database, inside the config dir.
pub const TRACES_DB: &str = "traces.db";
/// Runs kept per automation, at most.
pub const MAX_RUNS_PER_AUTOMATION: usize = 1000;
/// A trace bigger than this is stored with its steps cut short (`truncated`).
pub const MAX_TRACE_BYTES: usize = 512 << 10;
/// Runs one listing returns, at most.
pub const MAX_PAGE: usize = 500;
const QUEUE: usize = 5_000;
const PURGE_EVERY: Duration = Duration::from_secs(3600);

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS runs (
    run_id TEXT PRIMARY KEY,
    automation TEXT NOT NULL,
    started INTEGER NOT NULL,
    summary TEXT NOT NULL,
    trace TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS runs_automation ON runs(automation, run_id);
CREATE INDEX IF NOT EXISTS runs_started ON runs(started);
";

/// What [`RunLog::search`] looks for.
#[derive(Debug, Clone, Copy)]
pub struct RunQuery<'a> {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub automation: Option<&'a str>,
    /// `finished`, `condition_failed`, `error`, `aborted` or `refused`.
    pub outcome: Option<&'a str>,
    /// Text the stored trace must contain, such as `"light.porch"` (quoted, so it doesn't
    /// also match `light.porch_2`).
    pub mentions: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct RunLogOptions {
    pub path: PathBuf,
    pub keep_days: u32,
    pub max_bytes: u64,
}

enum Msg {
    Save {
        run_id: String,
        automation: String,
        started: i64,
        summary: String,
        trace: String,
    },
    Forget(String),
    Flush(std::sync::mpsc::Sender<()>),
    /// Flush, then close the database (shutdown).
    Close(std::sync::mpsc::Sender<()>),
    /// A read found the file damaged.
    Damaged,
}

pub struct RunLog {
    tx: SyncSender<Msg>,
    /// Shared with the writer, which replaces it when the file turns out damaged.
    read: Arc<Mutex<Connection>>,
    dropped: AtomicU64,
}

impl std::fmt::Debug for RunLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunLog").field("dropped", &self.dropped.load(Ordering::Relaxed)).finish()
    }
}

/// A trace as stored: steps cut short when it is too big.
fn encode(t: &Trace) -> (String, String) {
    let summary = t.summary().to_string();
    let mut json = serde_json::to_string(t).unwrap_or_default();
    if json.len() > MAX_TRACE_BYTES {
        let mut v = serde_json::to_value(t).unwrap_or_default();
        if let Some(steps) = v.get_mut("steps").and_then(Value::as_array_mut) {
            // Keep the start of the run; the summary still counts every step.
            while !steps.is_empty() && serde_json::to_string(steps).map_or(0, |s| s.len()) > MAX_TRACE_BYTES / 2 {
                let keep = steps.len() / 2;
                steps.truncate(keep);
            }
        }
        v["truncated"] = Value::Bool(true);
        json = v.to_string();
    }
    (summary, json)
}

impl RunLog {
    pub fn open(o: &RunLogOptions) -> anyhow::Result<Self> {
        let (w, read) = crate::sqlite_db::open(&o.path, SCHEMA)?;
        let (tx, rx) = std::sync::mpsc::sync_channel(QUEUE);
        let writer = Writer::new(w, o.clone(), read.clone());
        std::thread::Builder::new().name("runewatt-runs".into()).spawn(move || writer.run(rx))?;
        Ok(Self { tx, read, dropped: AtomicU64::new(0) })
    }

    /// Queue a finished run. Never blocks: when the disk can't keep up, the run is dropped
    /// (and counted).
    pub fn save(&self, t: &Trace) {
        if t.dry_run {
            return;
        }
        let (summary, trace) = encode(t);
        let msg = Msg::Save {
            run_id: t.run_id.clone(),
            automation: t.automation_id.clone(),
            started: t.started.timestamp_micros(),
            summary,
            trace,
        };
        match self.tx.try_send(msg) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                if self.dropped.fetch_add(1, Ordering::Relaxed).is_multiple_of(1000) {
                    tracing::warn!("the runs database can't keep up; dropping automation runs");
                }
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Forget an automation's runs (it was deleted).
    pub fn forget(&self, automation: &str) {
        let _ = self.tx.try_send(Msg::Forget(automation.to_owned()));
    }

    /// Wait (up to `timeout`) for everything queued so far to be written.
    pub fn flush(&self, timeout: Duration) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        if self.tx.send(Msg::Flush(tx)).is_err() {
            return false;
        }
        rx.recv_timeout(timeout).is_ok()
    }

    /// Flush, then close the database file (at shutdown), waiting up to `timeout`. Later runs
    /// aren't kept.
    pub fn close(&self, timeout: Duration) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        if self.tx.send(Msg::Close(tx)).is_err() {
            return true;
        }
        rx.recv_timeout(timeout).is_ok()
    }

    /// Summaries, newest first: up to `limit` older than `before` (a run id), skipping `skip`.
    pub fn list(&self, automation: &str, before: Option<&str>, limit: usize, skip: &HashSet<String>) -> Vec<Value> {
        let conn = self.read.lock();
        let r = (|| -> rusqlite::Result<Vec<Value>> {
            let mut st = conn.prepare_cached(
                "SELECT run_id, summary FROM runs WHERE automation = ?1 AND run_id < ?2 ORDER BY run_id DESC LIMIT ?3",
            )?;
            // Run ids are ULIDs (they sort by time); `~` sorts after every one of them.
            let rows = st.query_map(params![automation, before.unwrap_or("~"), (limit + skip.len()) as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (id, s) = row?;
                if skip.contains(&id) {
                    continue;
                }
                if let Ok(v) = serde_json::from_str(&s) {
                    out.push(v);
                }
                if out.len() >= limit {
                    break;
                }
            }
            Ok(out)
        })();
        r.unwrap_or_else(|e| {
            tracing::warn!("reading automation runs failed: {e}");
            self.read_failed(&e);
            Vec::new()
        })
    }

    /// Runs that started in `[q.start, q.end)`, newest first, up to `limit`, as
    /// (automation, summary): of `q.automation` if given, with `q.outcome` if given, and whose
    /// trace contains `q.mentions` if given.
    pub fn search(&self, q: &RunQuery<'_>, limit: usize) -> Vec<(String, Value)> {
        let conn = self.read.lock();
        let r = (|| -> rusqlite::Result<Vec<(String, Value)>> {
            let mut st = conn.prepare_cached(
                "SELECT automation, summary FROM runs
                 WHERE started >= ?1 AND started < ?2
                   AND (?3 IS NULL OR automation = ?3)
                   AND (?4 IS NULL OR json_extract(summary, '$.outcome') = ?4)
                   AND (?5 IS NULL OR instr(trace, ?5) > 0)
                 ORDER BY started DESC LIMIT ?6",
            )?;
            let rows = st.query_map(
                params![
                    q.start.timestamp_micros(),
                    q.end.timestamp_micros(),
                    q.automation,
                    q.outcome,
                    q.mentions,
                    limit as i64
                ],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )?;
            let mut out = Vec::new();
            for row in rows {
                let (automation, s) = row?;
                if let Ok(v) = serde_json::from_str(&s) {
                    out.push((automation, v));
                }
            }
            Ok(out)
        })();
        r.unwrap_or_else(|e| {
            tracing::warn!("searching automation runs failed: {e}");
            self.read_failed(&e);
            Vec::new()
        })
    }

    pub fn get(&self, automation: &str, run_id: &str) -> Option<Value> {
        let conn = self.read.lock();
        let r = conn
            .prepare_cached("SELECT trace FROM runs WHERE automation = ?1 AND run_id = ?2")
            .and_then(|mut st| st.query_row(params![automation, run_id], |r| r.get::<_, String>(0)).optional());
        match r {
            Ok(s) => s.and_then(|s| serde_json::from_str(&s).ok()),
            Err(e) => {
                tracing::warn!("reading an automation run failed: {e}");
                self.read_failed(&e);
                None
            }
        }
    }

    /// Tell the writer when a read found the file damaged, so it can start a new one.
    fn read_failed(&self, e: &rusqlite::Error) {
        if crate::sqlite_db::is_damaged(e) {
            let _ = self.tx.try_send(Msg::Damaged);
        }
    }
}

struct Writer {
    conn: Connection,
    opts: RunLogOptions,
    last_purge: Option<Instant>,
    replacer: crate::sqlite_db::Replacer,
}

impl Writer {
    fn new(conn: Connection, opts: RunLogOptions, read: Arc<Mutex<Connection>>) -> Self {
        let replacer = crate::sqlite_db::Replacer::new(&opts.path, SCHEMA, read);
        Writer { conn, opts, last_purge: None, replacer }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        loop {
            if self.last_purge.is_none_or(|t| t.elapsed() >= PURGE_EVERY) {
                if let Some(Err(e)) = runewatt_core::guard::guard("purging automation runs", || self.purge(Utc::now()))
                {
                    tracing::warn!("purging old automation runs failed: {e}");
                    self.replacer.after_error(&e, &mut self.conn);
                }
                self.last_purge = Some(Instant::now());
            }
            let mut batch = Vec::new();
            let mut waiting = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(1);
            let mut closed = false;
            let mut closing = false;
            let mut damaged = false;
            while batch.len() < 500 {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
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
                    Ok(m) => batch.push(m),
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => {
                        closed = true;
                        break;
                    }
                }
            }
            if damaged {
                self.replacer.reader_saw_damage(&mut self.conn);
            }
            // A panic (a bug) loses this batch, not the thread; the transaction rolls back on drop.
            if !batch.is_empty()
                && let Some(Err(e)) = runewatt_core::guard::guard("the runs writer", || self.write(&batch))
            {
                tracing::warn!(runs = batch.len(), "saving automation runs failed: {e}");
                // A damaged file is replaced; the batch then goes into the new one.
                if self.replacer.after_error(&e, &mut self.conn)
                    && let Some(Err(e)) = runewatt_core::guard::guard("the runs writer", || self.write(&batch))
                {
                    tracing::warn!(runs = batch.len(), "saving automation runs failed: {e}");
                }
            }
            // A flush (shutdown) moves everything into the database file itself, so the file
            // is complete on its own: for backups, and so damage to it is seen on the next start.
            if !waiting.is_empty() {
                crate::sqlite_db::checkpoint(&self.conn);
            }
            if closing {
                self.replacer.close(&mut self.conn);
            }
            for w in waiting {
                let _ = w.send(());
            }
            if closed || closing {
                return;
            }
        }
    }

    fn write(&mut self, batch: &[Msg]) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        let mut touched = HashSet::new();
        for m in batch {
            match m {
                Msg::Save { run_id, automation, started, summary, trace } => {
                    tx.prepare_cached("INSERT OR REPLACE INTO runs (run_id, automation, started, summary, trace) VALUES (?1, ?2, ?3, ?4, ?5)")?
                        .execute(params![run_id, automation, started, summary, trace])?;
                    touched.insert(automation.as_str());
                }
                Msg::Forget(a) => {
                    tx.prepare_cached("DELETE FROM runs WHERE automation = ?1")?.execute([a])?;
                }
                Msg::Flush(_) | Msg::Close(_) | Msg::Damaged => {}
            }
        }
        for a in touched {
            tx.prepare_cached(
                "DELETE FROM runs WHERE automation = ?1 AND run_id < \
                 (SELECT run_id FROM runs WHERE automation = ?1 ORDER BY run_id DESC LIMIT 1 OFFSET ?2)",
            )?
            .execute(params![a, (MAX_RUNS_PER_AUTOMATION - 1) as i64])?;
        }
        tx.commit()
    }

    fn size(&self) -> rusqlite::Result<u64> {
        let pages: i64 = self.conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        let free: i64 = self.conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
        let size: i64 = self.conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        Ok(((pages - free).max(0) * size) as u64)
    }

    /// Drop runs older than the retention, then the oldest tenth at a time while over the size limit.
    fn purge(&mut self, now: DateTime<Utc>) -> rusqlite::Result<()> {
        let cutoff = (now - chrono::Duration::days(self.opts.keep_days.max(1) as i64)).timestamp_micros();
        let mut removed = self.conn.execute("DELETE FROM runs WHERE started < ?1", [cutoff])?;
        for _ in 0..64 {
            if self.size()? <= self.opts.max_bytes {
                break;
            }
            let n: i64 = self.conn.query_row("SELECT count(*) FROM runs", [], |r| r.get(0))?;
            if n == 0 {
                break;
            }
            removed += self.conn.execute(
                "DELETE FROM runs WHERE run_id IN (SELECT run_id FROM runs ORDER BY started LIMIT ?1)",
                [(n / 10).max(1)],
            )?;
            self.conn.execute_batch("PRAGMA incremental_vacuum;")?;
        }
        if removed > 0 {
            self.conn.execute_batch("PRAGMA incremental_vacuum;")?;
            tracing::debug!(removed, "purged old automation runs");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn trace(auto: &str, steps: usize) -> Trace {
        static N: AtomicU64 = AtomicU64::new(0);
        // Sorts like a ULID would.
        let id = format!("01TEST{:020}", N.fetch_add(1, Ordering::Relaxed));
        let mut t = Trace::new(auto, id, json!({"kind": "manual"}), "ctx".into(), false);
        for i in 0..steps {
            t.push(runewatt_automation::trace::Step::new(
                &format!("/actions/{i}"),
                "call",
                json!({"pad": "x".repeat(2000)}),
            ));
        }
        t.finish(runewatt_automation::trace::Outcome::Finished, None);
        t
    }

    fn open(dir: &std::path::Path, max_bytes: u64) -> RunLog {
        RunLog::open(&RunLogOptions { path: dir.join(TRACES_DB), keep_days: 30, max_bytes }).unwrap()
    }

    /// Damage that opening the file doesn't notice: the first read that trips over it gets the
    /// file replaced, and new runs are kept again.
    #[test]
    fn damage_found_by_a_read_mid_run_moves_to_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        {
            let log = open(dir.path(), 64 << 20);
            for _ in 0..20 {
                log.save(&trace("a", 3));
            }
            assert!(log.flush(Duration::from_secs(5)));
        }
        let path = dir.path().join(TRACES_DB);
        let mut bytes = std::fs::read(&path).unwrap();
        let page = u16::from_be_bytes([bytes[16], bytes[17]]) as usize;
        bytes[page..].fill(0xFF);
        std::fs::write(&path, &bytes).unwrap();

        let log = open(dir.path(), 64 << 20);
        assert!(log.list("a", None, 10, &HashSet::new()).is_empty(), "the damaged runs can't be read");
        let t = trace("a", 1);
        log.save(&t);
        assert!(log.flush(Duration::from_secs(5)));
        let aside = std::fs::read_dir(dir.path())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(&format!("{TRACES_DB}.corrupt-")))
            .count();
        assert_eq!(aside, 1, "the damaged file was set aside");
        let all = log.list("a", None, 10, &HashSet::new());
        assert_eq!(all.len(), 1);
        assert_eq!(all[0]["run_id"], t.run_id.as_str(), "new runs are kept in a new file");
    }

    #[test]
    fn saves_lists_pages_and_forgets() {
        let dir = tempfile::tempdir().unwrap();
        let log = open(dir.path(), 64 << 20);
        let mut ids = Vec::new();
        for _ in 0..5 {
            let t = trace("a", 1);
            ids.push(t.run_id.clone());
            log.save(&t);
        }
        log.save(&trace("b", 1));
        assert!(log.flush(Duration::from_secs(5)));
        let all = log.list("a", None, 10, &HashSet::new());
        assert_eq!(all.len(), 5);
        assert_eq!(all[0]["run_id"], ids[4].as_str(), "newest first");
        let page = log.list("a", Some(&ids[2]), 10, &HashSet::new());
        assert_eq!(page.iter().map(|v| v["run_id"].as_str().unwrap()).collect::<Vec<_>>(), [&ids[1], &ids[0]]);
        let skip: HashSet<String> = [ids[4].clone()].into();
        assert_eq!(log.list("a", None, 2, &skip)[0]["run_id"], ids[3].as_str());
        assert_eq!(log.get("a", &ids[0]).unwrap()["steps"].as_array().unwrap().len(), 1);
        assert!(log.get("b", &ids[0]).is_none(), "runs belong to their automation");
        log.forget("a");
        assert!(log.flush(Duration::from_secs(5)));
        assert!(log.list("a", None, 10, &HashSet::new()).is_empty());
        assert_eq!(log.list("b", None, 10, &HashSet::new()).len(), 1);
    }

    #[test]
    fn big_traces_are_cut_short() {
        let t = trace("a", 1000);
        let (summary, json) = encode(&t);
        assert!(json.len() <= MAX_TRACE_BYTES);
        let v: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["truncated"], true);
        assert!(v["steps"].as_array().unwrap().len() < 1000);
        assert_eq!(serde_json::from_str::<Value>(&summary).unwrap()["steps"], 1000);
    }

    #[test]
    fn purges_by_size() {
        let dir = tempfile::tempdir().unwrap();
        let log = open(dir.path(), 64 << 20);
        for _ in 0..200 {
            log.save(&trace("a", 20));
        }
        assert!(log.flush(Duration::from_secs(5)));
        drop(log);
        let conn = crate::sqlite_db::connect(&dir.path().join(TRACES_DB)).unwrap();
        let mut w = Writer::new(
            conn,
            RunLogOptions { path: dir.path().join(TRACES_DB), keep_days: 30, max_bytes: 2 << 20 },
            Arc::new(Mutex::new(Connection::open_in_memory().unwrap())),
        );
        w.purge(Utc::now()).unwrap();
        assert!(w.size().unwrap() <= 2 << 20);
        let left: i64 = w.conn.query_row("SELECT count(*) FROM runs", [], |r| r.get(0)).unwrap();
        assert!(left > 0 && left < 200, "{left}");
    }
}
