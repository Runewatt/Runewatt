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

    pub fn load<T: DeserializeOwned>(&self) -> Result<Option<T>, StorageError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(StorageError::Io { path: self.path.clone(), source }),
        };
        let mut env: Value = serde_json::from_slice(&bytes)
            .map_err(|source| StorageError::Format { path: self.path.clone(), source })?;
        let data = env.get_mut("data").map(Value::take).unwrap_or(Value::Null);
        serde_json::from_value(data)
            .map(Some)
            .map_err(|source| StorageError::Format { path: self.path.clone(), source })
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
        write_atomic(&self.path, &bytes).map_err(|source| StorageError::Io { path: self.path.clone(), source })
    }
}

/// Write `bytes` to `path` atomically with mode 0600 (on unix).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    // Unique per file *and* per write: `with_extension` would map `core.entity_registry` and
    // `core.area_registry` to the same `core.tmp<pid>`, so concurrent saves of different stores
    // collided (one rename failed; worse, one store's bytes could land in another's file).
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.tmp{}.{seq}", std::process::id()));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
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
                s.write_now();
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
}

impl Drop for DebouncedStore {
    fn drop(&mut self) {
        if let Some(s) = &self.shared {
            s.write_now();
            s.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).closed = true;
            s.wake.notify_one();
        }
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
