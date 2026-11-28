//! HA-style JSON storage under `<config_dir>/.storage/<key>`.
//!
//! Files use Home Assistant's envelope: `{"version", "minor_version", "key", "data"}` and are
//! written atomically (temp file + rename) with owner-only permissions.

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("storage io error for {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("storage format error for {path}: {source}")]
    Format { path: PathBuf, source: serde_json::Error },
}

/// A handle to one storage key.
#[derive(Debug, Clone)]
pub struct Store {
    path: PathBuf,
    key: String,
    version: u32,
    minor_version: u32,
}

impl Store {
    /// `dir` is the config directory; the file lives at `dir/.storage/key`.
    /// `None` gives a memory-only store (load returns nothing, save is a no-op).
    pub fn new(dir: Option<&Path>, key: &str, version: u32, minor_version: u32) -> Option<Self> {
        dir.map(|d| Self { path: d.join(".storage").join(key), key: key.to_owned(), version, minor_version })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Delete the store: the file and its backup (a backup left behind would bring the data
    /// back on the next load).
    pub fn remove(&self) -> std::io::Result<()> {
        for p in [self.path.clone(), self.backup_path()] {
            match std::fs::remove_file(&p) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether a file name in `.storage` is a store's own file rather than its backup, a kept
    /// damaged copy or a temp file.
    pub fn is_store_file(name: &str) -> bool {
        !name.starts_with('.') && !name.ends_with(".bak") && !name.contains(".corrupt-")
    }

    /// The previous version of the file, kept by every [`Store::save`].
    pub fn backup_path(&self) -> PathBuf {
        sibling(&self.path, ".bak")
    }

    /// Load the data. Recovers on its own from what a crash, a full disk or a failing SD card
    /// leave behind:
    ///
    /// - the file is missing but its backup isn't (a save interrupted between its two renames):
    ///   the backup is used;
    /// - the file is unreadable (truncated, zeroed, not JSON, or not this store's shape): a copy
    ///   is kept as `<key>.corrupt-<time>`, and the backup is used and written back.
    ///
    /// `Err(Format)` only when neither copy is usable. The bad file then stays where it is (a
    /// copy is kept as well), so a restart doesn't mistake the store for a fresh install.
    pub fn load<T: DeserializeOwned>(&self) -> Result<Option<T>, StorageError> {
        let bak = self.backup_path();
        match self.read(&self.path) {
            Ok(Some(v)) => Ok(Some(v)),
            Ok(None) => match self.read::<T>(&bak) {
                Ok(Some(v)) => {
                    tracing::warn!("{} is missing; using its backup (an interrupted save?)", self.path.display());
                    self.restore_from(&bak);
                    Ok(Some(v))
                }
                other => other,
            },
            Err(e @ StorageError::Io { .. }) => Err(e),
            Err(e) => {
                let kept = quarantine(&self.path).map_or_else(|| "-".to_owned(), |k| k.display().to_string());
                match self.read::<T>(&bak) {
                    Ok(Some(v)) => {
                        tracing::error!(
                            "{e}; restored the previous version from {} (the damaged file is kept as {kept})",
                            bak.display()
                        );
                        self.restore_from(&bak);
                        Ok(Some(v))
                    }
                    _ => {
                        tracing::error!("{e}; no usable backup (a copy of the damaged file is kept as {kept})");
                        Err(e)
                    }
                }
            }
        }
    }

    /// [`Store::load`] for data the server can run without: if neither copy is readable, log it
    /// loudly and start from `T::default()`. The damaged file was copied aside first, so the
    /// next save loses nothing. I/O errors (permissions, a missing disk) still fail: saving over
    /// a file that merely couldn't be read would destroy it.
    pub fn load_or_default<T: DeserializeOwned + Default>(&self) -> Result<T, StorageError> {
        match self.load() {
            Ok(v) => Ok(v.unwrap_or_default()),
            Err(e @ StorageError::Io { .. }) => Err(e),
            Err(e) => {
                tracing::error!("starting {} empty: {e}", self.key);
                Ok(T::default())
            }
        }
    }

    fn read<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>, StorageError> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(StorageError::Io { path: path.to_owned(), source }),
        };
        let mut env: Value =
            serde_json::from_slice(&bytes).map_err(|source| StorageError::Format { path: path.to_owned(), source })?;
        let data = env.get_mut("data").map(Value::take).unwrap_or(Value::Null);
        serde_json::from_value(data).map(Some).map_err(|source| StorageError::Format { path: path.to_owned(), source })
    }

    /// Put the backup's bytes back as the main file, keeping the backup.
    fn restore_from(&self, bak: &Path) {
        if let Err(e) = std::fs::read(bak).and_then(|b| write_atomic(&self.path, &b)) {
            tracing::warn!("restoring {} from its backup: {e}", self.path.display());
        }
    }

    pub fn save<T: Serialize>(&self, data: &T) -> Result<(), StorageError> {
        let env = json!({
            "version": self.version,
            "minor_version": self.minor_version,
            "key": self.key,
            "data": data,
        });
        let bytes = serde_json::to_vec_pretty(&env)
            .map_err(|source| StorageError::Format { path: self.path.clone(), source })?;
        write_with_backup(&self.path, &bytes, &self.backup_path(), None)
            .map_err(|source| StorageError::Io { path: self.path.clone(), source })
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!("{name}{suffix}"))
}

/// Damaged copies kept per store; older ones are deleted so a store that keeps failing can't
/// fill the disk.
const KEEP_CORRUPT: usize = 3;

/// Copy a damaged file to `<name>.corrupt-<unix time>` (the original stays put).
fn quarantine(path: &Path) -> Option<PathBuf> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let name = path.file_name()?.to_string_lossy().into_owned();
    let prefix = format!("{name}.corrupt-");
    let dest = path.with_file_name(format!("{prefix}{secs:012}"));
    if !dest.exists() {
        std::fs::copy(path, &dest).ok()?;
    }
    if let Some(dir) = path.parent() {
        let mut old: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&prefix)))
            .collect();
        old.sort();
        let extra = old.len().saturating_sub(KEEP_CORRUPT);
        for p in old.into_iter().take(extra) {
            let _ = std::fs::remove_file(p);
        }
    }
    Some(dest)
}

/// Delete temp files a crash left in `<config_dir>/.storage`. Call once at startup, before any
/// store is written.
pub fn sweep_temp_files(config_dir: &Path) {
    for e in std::fs::read_dir(config_dir.join(".storage")).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with('.') && n.contains(".tmp") {
            match std::fs::remove_file(e.path()) {
                Ok(()) => tracing::info!("removed {n}, left by an interrupted save"),
                Err(err) => tracing::warn!("removing {n}: {err}"),
            }
        }
    }
}

/// Where [`write_with_backup`] stops, to test what a crash at each step leaves behind.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashAt {
    /// Half the temp file written.
    TempPartial,
    /// The temp file written and synced, nothing renamed.
    TempWritten,
    /// The old file moved to the backup, the new one not yet in place.
    OldMoved,
}

/// [`write_atomic`], keeping the file it replaces as `bak`. Every state a crash can leave is
/// one [`Store::load`] reads: the old file, the new file, or only the backup.
#[doc(hidden)]
pub fn write_with_backup(path: &Path, bytes: &[u8], bak: &Path, crash: Option<CrashAt>) -> std::io::Result<()> {
    let tmp = temp_path(path);
    let r = (|| {
        if crash == Some(CrashAt::TempPartial) {
            write_temp(&tmp, &bytes[..bytes.len() / 2])?;
            return Err(crashed());
        }
        write_temp(&tmp, bytes)?;
        if crash == Some(CrashAt::TempWritten) {
            return Err(crashed());
        }
        let had_old = path.exists();
        if had_old {
            std::fs::rename(path, bak)?;
        }
        if crash == Some(CrashAt::OldMoved) {
            return Err(crashed());
        }
        if let Err(e) = std::fs::rename(&tmp, path) {
            if had_old {
                let _ = std::fs::rename(bak, path);
            }
            return Err(e);
        }
        sync_dir(path);
        Ok(())
    })();
    // A real failure (a full disk) mustn't leave half-written temp files behind. A simulated
    // crash leaves them, as a real one would.
    if r.is_err() && crash.is_none() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

fn crashed() -> std::io::Error {
    std::io::Error::other("simulated crash")
}

/// Write `bytes` to `path` atomically with mode 0600 (on unix).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = temp_path(path);
    match write_temp(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path)) {
        Ok(()) => {
            sync_dir(path);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn temp_path(path: &Path) -> PathBuf {
    // Unique per file *and* per write: `with_extension` would map `core.entity_registry` and
    // `core.area_registry` to the same `core.tmp<pid>`, so concurrent saves of different stores
    // collided (one rename failed; worse, one store's bytes could land in another's file).
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{name}.tmp{}.{seq}", std::process::id()))
}

fn write_temp(tmp: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = tmp.parent()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(tmp)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Make a rename durable: on unix the directory entry needs its own fsync.
fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent()
        && let Ok(d) = std::fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Delay between the first change and the write in a [`DebouncedStore`] (HA's registries
/// delay saves the same way).
pub const SAVE_DELAY: std::time::Duration = std::time::Duration::from_secs(2);

type Snapshot = Box<dyn Fn() -> Option<Value> + Send + Sync>;

struct DebounceState {
    dirty: bool,
    closed: bool,
}

struct DebounceShared {
    store: Store,
    state: std::sync::Mutex<DebounceState>,
    wake: std::sync::Condvar,
    /// Serializes writes between the worker and `flush`.
    write: std::sync::Mutex<()>,
    snapshot: Snapshot,
}

impl DebounceShared {
    fn write_now(&self) {
        let _w = self.write.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        {
            let mut st = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !st.dirty {
                return;
            }
            st.dirty = false;
        }
        // The config dir itself is gone (removed after shutdown, e.g. a test's temp dir):
        // don't recreate it from a background thread.
        if self.store.path().parent().and_then(Path::parent).is_some_and(|cfg| !cfg.exists()) {
            tracing::debug!("not saving {}: config directory is gone", self.store.path().display());
            return;
        }
        if let Some(data) = (self.snapshot)()
            && let Err(e) = self.store.save(&data)
        {
            tracing::error!("saving {}: {e}", self.store.path().display());
        }
    }
}

/// A store whose writes are coalesced: [`DebouncedStore::mark_dirty`] is cheap, and the
/// latest snapshot is written at most once per [`SAVE_DELAY`] on a background thread.
///
/// Registries used to rewrite their whole file synchronously, under their write lock, on
/// every change; a plugin registering devices 20 times a second turned that into quadratic
/// disk I/O (v0.2 gate finding H1-b). Call [`DebouncedStore::flush`] on shutdown; dropping
/// the store also flushes.
pub struct DebouncedStore {
    shared: Option<std::sync::Arc<DebounceShared>>,
}

impl DebouncedStore {
    /// `snapshot` produces the data to write (or `None` to skip). It runs on the worker
    /// thread, so it must not hold locks the caller holds while calling `mark_dirty`.
    pub fn new(store: Option<Store>, delay: std::time::Duration, snapshot: Snapshot) -> Self {
        let Some(store) = store else { return Self { shared: None } };
        let shared = std::sync::Arc::new(DebounceShared {
            store,
            state: std::sync::Mutex::new(DebounceState { dirty: false, closed: false }),
            wake: std::sync::Condvar::new(),
            write: std::sync::Mutex::new(()),
            snapshot,
        });
        let worker = std::sync::Arc::downgrade(&shared);
        let _ = std::thread::Builder::new().name("runewatt-store".into()).spawn(move || {
            loop {
                let Some(s) = worker.upgrade() else { return };
                {
                    let mut st = s.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    while !st.dirty && !st.closed {
                        st = s.wake.wait(st).unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                    if st.closed {
                        return;
                    }
                }
                drop(s);
                std::thread::sleep(delay);
                let Some(s) = worker.upgrade() else { return };
                if s.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).closed {
                    return; // `close` already wrote everything
                }
                // A panicking snapshot must not end the thread: nothing would be saved again.
                crate::guard::guard("saving a registry", || s.write_now());
            }
        });
        Self { shared: Some(shared) }
    }

    /// Schedule a write of the current snapshot.
    pub fn mark_dirty(&self) {
        if let Some(s) = &self.shared {
            s.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).dirty = true;
            s.wake.notify_one();
        }
    }

    /// Write now if anything changed since the last write.
    pub fn flush(&self) {
        if let Some(s) = &self.shared {
            s.write_now();
        }
    }

    /// Write anything pending and stop the save thread (at shutdown). Later changes are only
    /// saved by an explicit `flush`. Dropping the store does the same, but a store whose
    /// owner is never dropped would otherwise keep its thread forever.
    pub fn close(&self) {
        if let Some(s) = &self.shared {
            s.write_now();
            s.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).closed = true;
            s.wake.notify_one();
        }
    }
}

impl Drop for DebouncedStore {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod atomic_tests {
    #[test]
    fn concurrent_writes_to_sibling_files_dont_collide() {
        let dir = tempfile::tempdir().unwrap();
        let names = ["core.entity_registry", "core.area_registry", "core.device_registry", "core.config"];
        let threads: Vec<_> = names
            .iter()
            .map(|n| {
                let p = dir.path().join(n);
                std::thread::spawn(move || {
                    for i in 0..200 {
                        super::write_atomic(&p, format!("{}-{i}", p.display()).as_bytes()).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        for n in names {
            let p = dir.path().join(n);
            assert_eq!(std::fs::read_to_string(&p).unwrap(), format!("{}-199", p.display()));
        }
        // No temp files left behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), names.len());
    }
}

/// Storage must survive whatever a crash, a full disk or a failing SD card leaves behind,
/// without losing more than the save that was in flight, and without mistaking damage for a
/// fresh install.
#[cfg(test)]
mod recovery_tests {
    use super::*;
    use serde_json::{Value, json};

    fn store(dir: &Path) -> Store {
        Store::new(Some(dir), "core.test", 1, 1).unwrap()
    }
    fn files(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir.join(".storage"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }
    fn envelope(s: &Store, v: &Value) -> Vec<u8> {
        serde_json::to_vec(&json!({"version": 1, "minor_version": 1, "key": s.key, "data": v})).unwrap()
    }
    fn crash_save(s: &Store, v: &Value, at: CrashAt) {
        let e = write_with_backup(s.path(), &envelope(s, v), &s.backup_path(), Some(at)).unwrap_err();
        assert_eq!(e.to_string(), "simulated crash");
    }

    #[test]
    fn a_crash_at_any_step_of_a_save_loses_at_most_that_save() {
        for at in [CrashAt::TempPartial, CrashAt::TempWritten, CrashAt::OldMoved] {
            for prior in [None, Some(json!({"n": 1}))] {
                let dir = tempfile::tempdir().unwrap();
                let s = store(dir.path());
                if let Some(p) = &prior {
                    s.save(p).unwrap();
                }
                crash_save(&s, &json!({"n": 2}), at);
                let got: Option<Value> = s.load().unwrap();
                assert_eq!(got, prior, "{at:?} after {prior:?}");

                // The next start sweeps the temp file; the next save works and sticks.
                sweep_temp_files(dir.path());
                assert!(files(dir.path()).iter().all(|f| !f.contains(".tmp")), "{:?}", files(dir.path()));
                s.save(&json!({"n": 3})).unwrap();
                assert_eq!(s.load::<Value>().unwrap(), Some(json!({"n": 3})), "{at:?}");
            }
        }
    }

    #[test]
    fn a_damaged_file_is_replaced_by_its_backup_and_kept_aside() {
        type Damage<'a> = (&'a str, &'a dyn Fn(&[u8]) -> Vec<u8>);
        let damage: [Damage<'_>; 6] = [
            ("truncated", &|b| b[..b.len() / 2].to_vec()),
            ("empty", &|_| vec![]),
            ("zeroed", &|b| vec![0; b.len()]),
            ("garbage", &|_| b"\xff\xfe not json at all".to_vec()),
            ("wrong shape", &|_| br#"{"version":1,"data":"a string, not a map"}"#.to_vec()),
            ("one flipped byte", &|b| {
                let mut b = b.to_vec();
                b[0] ^= 0x20;
                b
            }),
        ];
        for (what, f) in damage {
            let dir = tempfile::tempdir().unwrap();
            let s = store(dir.path());
            s.save(&json!({"n": 1})).unwrap();
            s.save(&json!({"n": 2})).unwrap();
            let good = std::fs::read(s.path()).unwrap();
            std::fs::write(s.path(), f(&good)).unwrap();

            let got: Option<std::collections::BTreeMap<String, i64>> = s.load().unwrap();
            assert_eq!(got.unwrap()["n"], 1, "{what}: the previous version comes back");
            assert!(files(dir.path()).iter().any(|f| f.starts_with("core.test.corrupt-")), "{what}: no copy kept");
            // The main file was rewritten from the backup, so the next start reads it directly.
            assert_eq!(std::fs::read(s.path()).unwrap(), std::fs::read(s.backup_path()).unwrap(), "{what}");
        }
    }

    #[test]
    fn with_no_usable_backup_the_damage_is_reported_and_left_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        s.save(&json!({"n": 1})).unwrap();
        std::fs::write(s.path(), b"{\"version\":1,\"da").unwrap();
        for _ in 0..2 {
            // Again on the next start: never mistaken for a fresh install.
            assert!(matches!(s.load::<Value>(), Err(StorageError::Format { .. })));
            assert_eq!(std::fs::read(s.path()).unwrap(), b"{\"version\":1,\"da");
        }
        // Data the server can run without starts empty instead; the damaged copy is kept.
        let d: std::collections::BTreeMap<String, i64> = s.load_or_default().unwrap();
        assert!(d.is_empty());
        assert!(files(dir.path()).iter().any(|f| f.starts_with("core.test.corrupt-")));

        // The file gone and the backup damaged is an error too, not an empty store.
        std::fs::remove_file(s.path()).unwrap();
        std::fs::write(s.backup_path(), b"\0\0\0").unwrap();
        assert!(s.load::<Value>().is_err());
    }

    #[test]
    fn io_errors_are_not_treated_as_damage() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        s.save(&json!({"n": 1})).unwrap();
        // A directory where the file should be: reading fails with an I/O error, which must
        // never lead to starting empty (and later saving over the real file).
        std::fs::remove_file(s.path()).unwrap();
        std::fs::create_dir(s.path()).unwrap();
        assert!(matches!(s.load_or_default::<Value>(), Err(StorageError::Io { .. })));
    }

    #[test]
    fn a_failed_write_leaves_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        // The temp file is written, then the rename fails (a non-empty directory is in the way).
        let target = dir.path().join("f");
        std::fs::create_dir_all(target.join("x")).unwrap();
        assert!(write_atomic(&target, b"data").is_err());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("f")]);

        // A store that can't be written at all (`.storage` is a file) reports it.
        std::fs::write(dir.path().join(".storage"), b"").unwrap();
        assert!(matches!(store(dir.path()).save(&json!({"n": 1})), Err(StorageError::Io { .. })));
    }

    #[test]
    fn a_removed_store_stays_removed() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        s.save(&json!({"n": 1})).unwrap();
        s.save(&json!({"n": 2})).unwrap();
        s.remove().unwrap();
        assert_eq!(s.load::<Value>().unwrap(), None, "the backup must not bring it back");
        s.remove().unwrap();
        assert!(Store::is_store_file("core.test"));
        for other in ["core.test.bak", "core.test.corrupt-000000000001", ".core.test.tmp1.2"] {
            assert!(!Store::is_store_file(other), "{other}");
        }
    }

    #[test]
    fn damaged_copies_are_capped() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        s.save(&json!({"n": 1})).unwrap();
        for i in 0..6 {
            std::fs::write(dir.path().join(format!(".storage/core.test.corrupt-00000000000{i}")), b"x").unwrap();
        }
        std::fs::write(s.path(), b"!").unwrap();
        let _ = s.load::<Value>();
        let kept = files(dir.path()).into_iter().filter(|f| f.starts_with("core.test.corrupt-")).count();
        assert_eq!(kept, KEEP_CORRUPT);
    }

    /// A snapshot that panics once must not end the save thread (nothing would be saved again).
    #[test]
    fn the_save_thread_survives_a_panicking_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = calls.clone();
        let d = DebouncedStore::new(
            Some(store(dir.path())),
            std::time::Duration::from_millis(5),
            Box::new(move || {
                if c.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    panic!("a bug in a snapshot");
                }
                Some(json!({"n": 2}))
            }),
        );
        d.mark_dirty();
        let t = std::time::Instant::now();
        while calls.load(std::sync::atomic::Ordering::SeqCst) == 0 && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        d.mark_dirty();
        let t = std::time::Instant::now();
        while store(dir.path()).load::<Value>().ok().flatten().is_none() && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(store(dir.path()).load::<Value>().unwrap(), Some(json!({"n": 2})));
    }

    /// `close` writes what's pending and stops the save thread: a change after it isn't saved
    /// by the thread any more.
    #[test]
    fn close_writes_pending_changes_and_stops_the_thread() {
        let dir = tempfile::tempdir().unwrap();
        let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(1));
        let c = n.clone();
        let d = DebouncedStore::new(
            Some(store(dir.path())),
            std::time::Duration::from_millis(5),
            Box::new(move || Some(json!({"n": c.load(std::sync::atomic::Ordering::SeqCst)}))),
        );
        d.mark_dirty();
        d.close();
        assert_eq!(store(dir.path()).load::<Value>().unwrap(), Some(json!({"n": 1})));
        n.store(2, std::sync::atomic::Ordering::SeqCst);
        d.mark_dirty();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(store(dir.path()).load::<Value>().unwrap(), Some(json!({"n": 1})), "the thread saved after close");
        d.flush();
        assert_eq!(store(dir.path()).load::<Value>().unwrap(), Some(json!({"n": 2})), "flush still works");
    }

    /// Random saves, crashes, damage and deletions. Whatever happens, `load` never panics,
    /// never returns data that wasn't saved, and a clean save is always read back exactly.
    #[test]
    fn random_faults_never_lose_a_clean_save() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        let mut written: Vec<i64> = Vec::new();
        for i in 0..400_i64 {
            match next() % 6 {
                0 | 1 => {
                    s.save(&json!({"n": i})).unwrap();
                    written.push(i);
                    assert_eq!(s.load::<Value>().unwrap(), Some(json!({"n": i})));
                }
                2 => {
                    let at = [CrashAt::TempPartial, CrashAt::TempWritten, CrashAt::OldMoved][(next() % 3) as usize];
                    crash_save(&s, &json!({"n": i}), at);
                    written.push(i);
                    sweep_temp_files(dir.path());
                }
                3 => {
                    if let Ok(b) = std::fs::read(s.path()) {
                        let cut = (next() as usize) % (b.len() + 1);
                        std::fs::write(s.path(), &b[..cut]).unwrap();
                    }
                }
                4 => {
                    let _ = std::fs::remove_file(s.path());
                }
                _ => {}
            }
            if let Ok(Some(v)) = s.load::<Value>() {
                let n = v["n"].as_i64().unwrap();
                assert!(written.contains(&n), "step {i}: read {n}, which was never written");
            }
        }
    }
}
