//! SQLite files the server keeps for itself (`history.db`, `traces.db`): opening them, and
//! starting over when SQLite says one is damaged, at startup or while running. What they hold
//! is worth less than a server that keeps recording.

use parking_lot::Mutex;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long to wait before trying again after replacing a damaged database failed.
const RETRY: Duration = Duration::from_secs(60);

pub(crate) fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open(path)?;
    c.busy_timeout(Duration::from_secs(5))?;
    // Only takes effect on a new database (before any table exists).
    c.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")?;
    c.pragma_update(None, "journal_mode", "WAL")?;
    c.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(c)
}

/// Copy the write-ahead log into the database file and empty it.
pub(crate) fn checkpoint(conn: &Connection) {
    if let Err(e) = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())) {
        tracing::debug!("checkpointing the write-ahead log: {e}");
    }
}

/// Whether SQLite says the file is damaged: not a database, or corrupt.
pub(crate) fn is_damaged(e: &rusqlite::Error) -> bool {
    matches!(e.sqlite_error_code(), Some(rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt))
}

/// Open a database with `open`; if SQLite says the file is damaged, move it and its WAL files
/// aside as `<name>.corrupt-<time>` and start a fresh one.
pub(crate) fn open_or_reset<T>(path: &Path, open: impl Fn() -> anyhow::Result<T>) -> anyhow::Result<T> {
    match open() {
        Err(e) if e.chain().any(|c| c.downcast_ref::<rusqlite::Error>().is_some_and(is_damaged)) => {
            move_aside(path, &e)?;
            open()
        }
        r => r,
    }
}

/// Move a damaged database aside (keeping it for whoever wants to look) and drop its WAL files.
/// Every connection to it must be closed first: Windows can't rename an open file.
fn move_aside(path: &Path, why: &dyn std::fmt::Display) -> std::io::Result<()> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let aside = path.with_file_name(format!("{name}.corrupt-{secs}"));
    std::fs::rename(path, &aside)?;
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(path.with_file_name(format!("{name}{ext}")));
    }
    tracing::error!("{} was damaged ({why}); moved it to {} and started a new one", path.display(), aside.display());
    Ok(())
}

/// Opens a database for a writer thread and the readers sharing it.
pub(crate) fn open(path: &Path, schema: &str) -> rusqlite::Result<(Connection, Arc<Mutex<Connection>>)> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let w = connect(path)?;
    w.execute_batch(schema)?;
    Ok((w, Arc::new(Mutex::new(connect(path)?))))
}

/// Lets a writer thread replace its database when SQLite finds damage while running: a bad
/// page that opening the file didn't touch, or a disk that went bad. Without it every write
/// would fail until the next restart.
pub(crate) struct Replacer {
    path: PathBuf,
    schema: &'static str,
    read: Arc<Mutex<Connection>>,
    /// When replacing last failed. While set, the writer's connection is a placeholder and
    /// every error is a reason to try again (at most once per [`RETRY`]).
    failed: Option<Instant>,
    /// When a reader's report of damage was last checked.
    checked: Option<Instant>,
}

impl Replacer {
    pub(crate) fn new(path: &Path, schema: &'static str, read: Arc<Mutex<Connection>>) -> Self {
        Self { path: path.to_owned(), schema, read, failed: None, checked: None }
    }

    /// After `conn` returned `e`: replace the database if SQLite says it is damaged. True when
    /// `conn` is now a fresh database (anything the caller cached about the old one is wrong).
    pub(crate) fn after_error(&mut self, e: &rusqlite::Error, conn: &mut Connection) -> bool {
        match self.failed {
            Some(t) if t.elapsed() < RETRY => false,
            Some(_) => self.replace(e, conn),
            None if is_damaged(e) => self.replace(e, conn),
            None => false,
        }
    }

    /// A reader hit damage. Check the file (at most once per [`RETRY`]) and replace it if
    /// SQLite agrees. True when `conn` is now a fresh database.
    pub(crate) fn reader_saw_damage(&mut self, conn: &mut Connection) -> bool {
        if self.failed.is_some() {
            return self.after_error(&rusqlite::Error::InvalidQuery, conn);
        }
        if self.checked.is_some_and(|t| t.elapsed() < RETRY) {
            return false;
        }
        self.checked = Some(Instant::now());
        let check = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0));
        match check {
            Ok(s) if s == "ok" => false,
            Ok(s) => self.replace(&s, conn),
            Err(e) if is_damaged(&e) => self.replace(&e, conn),
            Err(e) => {
                tracing::warn!("checking {} after a failed read: {e}", self.path.display());
                false
            }
        }
    }

    fn replace(&mut self, why: &dyn std::fmt::Display, conn: &mut Connection) -> bool {
        // Readers wait until the new file is in place.
        let mut read = self.read.lock();
        let r = (|| -> anyhow::Result<()> {
            // Close both connections to the damaged file, so it can be moved.
            *read = Connection::open_in_memory()?;
            *conn = Connection::open_in_memory()?;
            // Gone already when an earlier try moved it and then failed.
            if self.path.exists() {
                move_aside(&self.path, why)?;
            }
            let (w, r) = (connect(&self.path)?, connect(&self.path)?);
            w.execute_batch(self.schema)?;
            *conn = w;
            *read = r;
            Ok(())
        })();
        match r {
            Ok(()) => {
                self.failed = None;
                true
            }
            Err(e) => {
                tracing::error!("couldn't replace damaged {}: {e}; trying again in a minute", self.path.display());
                self.failed = Some(Instant::now());
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS t (id INTEGER PRIMARY KEY, v TEXT NOT NULL);";

    fn corrupt() -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT), None)
    }

    fn aside(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".corrupt-"))
            .count()
    }

    #[test]
    fn a_damaged_database_is_replaced_and_both_connections_move_to_the_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.db");
        let (mut w, read) = open(&path, SCHEMA).unwrap();
        w.execute("INSERT INTO t (v) VALUES ('old')", []).unwrap();
        let mut r = Replacer::new(&path, SCHEMA, read.clone());

        assert!(!r.after_error(&rusqlite::Error::QueryReturnedNoRows, &mut w), "only damage replaces");
        assert!(r.after_error(&corrupt(), &mut w));
        assert_eq!(aside(dir.path()), 1);

        w.execute("INSERT INTO t (v) VALUES ('new')", []).unwrap();
        let rows: Vec<String> = read
            .lock()
            .prepare("SELECT v FROM t")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows, ["new"]);
    }

    #[test]
    fn a_reader_report_is_checked_before_anything_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.db");
        let (mut w, read) = open(&path, SCHEMA).unwrap();
        let mut r = Replacer::new(&path, SCHEMA, read);
        assert!(!r.reader_saw_damage(&mut w), "a healthy file stays");
        assert_eq!(aside(dir.path()), 0);
        w.execute("INSERT INTO t (v) VALUES ('still here')", []).unwrap();
    }

    #[test]
    fn replacing_retries_after_it_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.db");
        let (mut w, read) = open(&path, SCHEMA).unwrap();
        let mut r = Replacer::new(&path, SCHEMA, read);
        // A directory where the new file should go: creating it fails.
        r.path = dir.path().join("missing").join("x.db");
        assert!(!r.after_error(&corrupt(), &mut w));
        assert!(r.failed.is_some());
        // Within the retry window, nothing is tried.
        r.path = path.clone();
        assert!(!r.after_error(&rusqlite::Error::InvalidQuery, &mut w));
        // After it, any error tries again, damage or not: the connection is a placeholder.
        r.failed = Some(Instant::now() - RETRY);
        assert!(r.after_error(&rusqlite::Error::InvalidQuery, &mut w));
        w.execute("INSERT INTO t (v) VALUES ('back')", []).unwrap();
    }
}
