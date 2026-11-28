//! Per-plugin key/value storage persisted under `<config>/plugins/data/<plugin id>/kv.json`.
//!
//! Values are bytes (base64 on disk). The plugin host enforces the quota (via
//! `storage_usage`, which charges [`STORAGE_KEY_OVERHEAD`] per key); writes here are atomic
//! (temp file + rename) and private (0600 / 0700).
//!
//! Persisting never blocks the async runtime (review L2): values are shared (`Arc`) so a
//! snapshot is cheap, serialization and file I/O run on the blocking pool, and a per-plugin
//! write lock keeps snapshots landing on disk in order.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use parking_lot::Mutex;
use runewatt_plugin_host::bridge::{BridgeError, BridgeResult, STORAGE_KEY_OVERHEAD};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

type Kv = BTreeMap<String, Arc<Vec<u8>>>;

pub struct PluginStorage {
    dir: PathBuf,
    cache: Mutex<HashMap<String, Kv>>,
    writers: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

fn io(e: impl std::fmt::Display) -> BridgeError {
    BridgeError::Internal(format!("storage: {e}"))
}

/// Plugin ids are validated reverse-DNS names, but never trust them as paths.
fn safe(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' { c } else { '_' })
        .collect::<String>()
        .trim_start_matches('.')
        .to_string()
}

fn write_file(path: PathBuf, kv: Kv) -> BridgeResult<()> {
    let dir = path.parent().expect("has parent");
    std::fs::create_dir_all(dir).map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let raw: BTreeMap<&String, String> = kv.iter().map(|(k, v)| (k, B64.encode(v.as_slice()))).collect();
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&raw).map_err(io)?).map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(tmp, path).map_err(io)
}

impl PluginStorage {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, cache: Mutex::new(HashMap::new()), writers: Mutex::new(HashMap::new()) }
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(safe(id)).join("kv.json")
    }

    fn with<R>(&self, id: &str, f: impl FnOnce(&mut Kv) -> R) -> BridgeResult<R> {
        let mut g = self.cache.lock();
        if !g.contains_key(id) {
            let path = self.file(id);
            let kv = if path.exists() {
                let raw: BTreeMap<String, String> =
                    serde_json::from_slice(&std::fs::read(&path).map_err(io)?).map_err(io)?;
                raw.into_iter().filter_map(|(k, v)| B64.decode(v).ok().map(|v| (k, Arc::new(v)))).collect()
            } else {
                Kv::new()
            };
            g.insert(id.to_owned(), kv);
        }
        Ok(f(g.get_mut(id).expect("just inserted")))
    }

    fn writer(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.writers.lock().entry(id.to_owned()).or_default().clone()
    }

    /// Apply `f` to the in-memory map and persist the result off the async runtime.
    async fn mutate(&self, id: &str, f: impl FnOnce(&mut Kv) -> bool) -> BridgeResult<()> {
        let lock = self.writer(id);
        let _w = lock.lock().await;
        let Some(snapshot) = self.with(id, |kv| f(kv).then(|| kv.clone()))? else { return Ok(()) };
        let path = self.file(id);
        tokio::task::spawn_blocking(move || write_file(path, snapshot)).await.map_err(io)?
    }

    pub fn get(&self, id: &str, key: &str) -> BridgeResult<Option<Vec<u8>>> {
        self.with(id, |kv| kv.get(key).map(|v| v.as_ref().clone()))
    }

    pub async fn set(&self, id: &str, key: &str, value: Vec<u8>) -> BridgeResult<()> {
        let value = Arc::new(value);
        self.mutate(id, |kv| {
            kv.insert(key.to_owned(), value);
            true
        })
        .await
    }

    pub async fn delete(&self, id: &str, key: &str) -> BridgeResult<()> {
        self.mutate(id, |kv| kv.remove(key).is_some()).await
    }

    pub fn list(&self, id: &str, prefix: &str) -> BridgeResult<Vec<String>> {
        self.with(id, |kv| kv.keys().filter(|k| k.starts_with(prefix)).cloned().collect())
    }

    pub fn usage(&self, id: &str) -> BridgeResult<u64> {
        self.with(id, |kv| kv.iter().map(|(k, v)| (k.len() + v.len()) as u64 + STORAGE_KEY_OVERHEAD).sum())
    }

    /// Drop a plugin's in-memory copy (it is re-read from disk on next use).
    pub fn evict(&self, id: &str) {
        self.cache.lock().remove(id);
    }

    /// Delete everything a plugin stored (uninstall).
    pub fn purge(&self, id: &str) {
        self.cache.lock().remove(id);
        let _ = std::fs::remove_dir_all(self.dir.join(safe(id)));
    }
}
