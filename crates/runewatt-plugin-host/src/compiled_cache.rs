//! Compiled plugin components kept on disk, so a restart doesn't compile every plugin again.
//!
//! Loading a compiled component runs its bytes as machine code, so this cache trusts only
//! what this server wrote itself:
//!
//! * entries live in one folder of the server's own data, which backups leave out;
//! * each file ends in an HMAC-SHA256 tag over everything before it, under a key made once
//!   for this folder (readable only by the server's user where the OS allows); the whole
//!   file is checked before any of it is loaded, and a file that fails is deleted;
//! * each entry names the package digest and the engine's fingerprint (wasmtime's version and
//!   every setting that shapes compiled code), so another engine never loads it;
//! * files are written to a temporary name and renamed into place, so a crash never leaves
//!   half a file under an entry's name.
//!
//! Like the in-memory cache, a plugin keeps one entry: compiling a new version drops the old
//! one, and uninstalling drops it. The folder is held to a total size, oldest entries first.
//! Anything that goes wrong (an unreadable file, a failed check, a failed load) means the
//! component is compiled again.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use wasmtime::Engine;
use wasmtime::component::Component;

/// The key file in the cache folder.
const KEY_FILE: &str = "key";
const KEY_LEN: usize = 32;
const TAG_LEN: usize = 32;
const EXTENSION: &str = "cwasm";
const TEMP_PREFIX: &str = ".tmp-";
/// The start of every entry; the version changes with the file layout.
const MAGIC: &[u8; 8] = b"RWCOMP01";
/// The cache folder is held to this many bytes by default.
pub const DEFAULT_MAX_BYTES: u64 = 512 << 20;

/// An engine's fingerprint: wasmtime's version, the target and its CPU features, and every
/// setting that changes compiled code. Two engines with the same fingerprint can load each
/// other's components.
pub fn fingerprint(engine: &Engine) -> [u8; 32] {
    /// Feeds `Hash` output into SHA-256, which (unlike std's hasher) is the same everywhere.
    struct Sha(Sha256);
    impl Hasher for Sha {
        fn finish(&self) -> u64 {
            unreachable!("only the SHA-256 digest is read")
        }
        fn write(&mut self, bytes: &[u8]) {
            self.0.update(bytes);
        }
    }
    let mut h = Sha(Sha256::new());
    h.write(MAGIC);
    engine.precompile_compatibility_hash().hash(&mut h);
    h.0.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Compiled components on disk; see the module docs.
pub struct CompiledCache {
    dir: PathBuf,
    key: [u8; KEY_LEN],
    max_bytes: u64,
}

impl CompiledCache {
    /// Open (or make) the cache in `dir`, which holds nothing else. A missing or damaged key
    /// is made again, and every entry made under the old one is deleted.
    pub fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        let key_path = dir.join(KEY_FILE);
        let key = match fs::read(&key_path) {
            Ok(bytes) if bytes.len() == KEY_LEN => {
                let mut key = [0; KEY_LEN];
                key.copy_from_slice(&bytes);
                key
            }
            Ok(_) => new_key(dir)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => new_key(dir)?,
            Err(e) => return Err(e),
        };
        let cache = CompiledCache { dir: dir.to_path_buf(), key, max_bytes: DEFAULT_MAX_BYTES };
        // Leftovers of writes a crash interrupted.
        for entry in fs::read_dir(dir)?.flatten() {
            if entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(cache)
    }

    /// Hold the folder to `max_bytes` instead of [`DEFAULT_MAX_BYTES`].
    pub fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// The file names of `plugin`'s entries start with this.
    fn prefix(plugin: &str) -> String {
        let h = Sha256::digest(format!("plugin:{plugin}").as_bytes());
        format!("{}-", hex(&h[..8]))
    }

    fn path(&self, plugin: &str, cache_key: &str, fp: &[u8; 32]) -> PathBuf {
        let mut h = Sha256::new();
        h.update(fp);
        h.update(cache_key.as_bytes());
        let name = format!("{}{}.{EXTENSION}", Self::prefix(plugin), hex(&h.finalize()[..16]));
        self.dir.join(name)
    }

    fn mac(&self) -> Hmac<Sha256> {
        Hmac::<Sha256>::new_from_slice(&self.key).expect("any key length works")
    }

    /// The header every entry for `plugin`'s `cache_key` under fingerprint `fp` starts with.
    fn header(plugin: &str, cache_key: &str, fp: &[u8; 32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(MAGIC.len() + fp.len() + 8 + cache_key.len() + plugin.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(fp);
        for part in [cache_key, plugin] {
            out.extend_from_slice(&(part.len() as u32).to_le_bytes());
            out.extend_from_slice(part.as_bytes());
        }
        out
    }

    /// The compiled bytes in `file`, if its tag is this cache's and it is the entry asked for.
    fn check<'a>(&self, file: &'a [u8], header: &[u8]) -> Option<&'a [u8]> {
        let signed_len = file.len().checked_sub(TAG_LEN)?;
        let (signed, tag) = file.split_at(signed_len);
        let mut mac = self.mac();
        mac.update(signed);
        // Constant time, over the whole file, before anything in it is used.
        mac.verify_slice(tag).ok()?;
        signed.strip_prefix(header)
    }

    /// `plugin`'s component for `cache_key`, compiled earlier by `engine` (or one with the same
    /// fingerprint). `None` when there is none or it can't be used; a bad entry is deleted.
    pub fn load(&self, engine: &Engine, plugin: &str, cache_key: &str) -> Option<Component> {
        let fp = fingerprint(engine);
        let path = self.path(plugin, cache_key, &fp);
        let size = match fs::metadata(&path) {
            Ok(m) => m.len(),
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(plugin, "can't read the compiled copy: {e}");
                }
                return None;
            }
        };
        if size > self.max_bytes {
            let _ = fs::remove_file(&path);
            return None;
        }
        let file = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::warn!(plugin, "can't read the compiled copy: {e}");
                return None;
            }
        };
        let Some(code) = self.check(&file, &Self::header(plugin, cache_key, &fp)) else {
            tracing::warn!(plugin, "the compiled copy failed its check; compiling again");
            let _ = fs::remove_file(&path);
            return None;
        };
        #[allow(
            unsafe_code,
            reason = "the bytes are this server's own compile output: their HMAC under the cache's \
                      private key was checked over the whole file just above, and the header names \
                      this engine's fingerprint, so they are what `Component::serialize` gave"
        )]
        // SAFETY: `deserialize` needs bytes `Component::serialize` produced for a compatible
        // engine. Only this cache holds the key the tag was checked with, and it tags only
        // `serialize` output (see `store`); the fingerprint in the checked header is this
        // engine's. wasmtime also checks its own header for compatibility.
        let loaded = unsafe { Component::deserialize(engine, code) };
        match loaded {
            Ok(component) => {
                // Recently used entries are the last to go when the folder is over its size.
                if let Ok(f) = fs::File::options().write(true).open(&path) {
                    let _ = f.set_modified(SystemTime::now());
                }
                Some(component)
            }
            Err(e) => {
                tracing::warn!(plugin, "the compiled copy didn't load ({e:#}); compiling again");
                let _ = fs::remove_file(&path);
                None
            }
        }
    }

    /// Keep `component`, which `engine` just compiled for `plugin`'s `cache_key`, and drop the
    /// plugin's other entries. Failures are logged: the cache is only a shortcut.
    pub fn store(&self, engine: &Engine, plugin: &str, cache_key: &str, component: &Component) {
        if let Err(e) = self.try_store(engine, plugin, cache_key, component) {
            tracing::warn!(plugin, "couldn't keep the compiled copy: {e:#}");
        }
    }

    fn try_store(&self, engine: &Engine, plugin: &str, cache_key: &str, component: &Component) -> anyhow::Result<()> {
        let fp = fingerprint(engine);
        let path = self.path(plugin, cache_key, &fp);
        let code = component.serialize()?;
        let mut file = Self::header(plugin, cache_key, &fp);
        file.extend_from_slice(&code);
        drop(code);
        let mut mac = self.mac();
        mac.update(&file);
        file.extend_from_slice(&mac.finalize().into_bytes());
        if file.len() as u64 > self.max_bytes {
            return Ok(());
        }
        write_atomically(&self.dir, &path, &file)?;
        self.drop_entries(&Self::prefix(plugin), Some(&path));
        self.trim(&path);
        Ok(())
    }

    /// Drop every entry of `plugin` (it was uninstalled).
    pub fn forget(&self, plugin: &str) {
        self.drop_entries(&Self::prefix(plugin), None);
    }

    fn entries(&self) -> Vec<(PathBuf, String)> {
        let Ok(dir) = fs::read_dir(&self.dir) else { return Vec::new() };
        dir.flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.ends_with(&format!(".{EXTENSION}")).then(|| (e.path(), name))
            })
            .collect()
    }

    fn drop_entries(&self, prefix: &str, keep: Option<&Path>) {
        for (path, name) in self.entries() {
            if name.starts_with(prefix) && Some(path.as_path()) != keep {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// Delete the least recently used entries (never `keep`) until the folder fits its size.
    fn trim(&self, keep: &Path) {
        let mut sized: Vec<(SystemTime, u64, PathBuf)> = self
            .entries()
            .into_iter()
            .filter_map(|(path, _)| {
                let m = fs::metadata(&path).ok()?;
                Some((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), path))
            })
            .collect();
        let mut total: u64 = sized.iter().map(|(_, len, _)| len).sum();
        sized.sort();
        for (_, len, path) in sized {
            if total <= self.max_bytes {
                break;
            }
            if path != keep && fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }
}

/// Make the cache's key and delete every entry made under an earlier one.
fn new_key(dir: &Path) -> io::Result<[u8; KEY_LEN]> {
    use rand::RngCore;
    let mut key = [0; KEY_LEN];
    rand::rngs::OsRng.fill_bytes(&mut key);
    for entry in fs::read_dir(dir)?.flatten() {
        if entry.file_name().to_string_lossy().ends_with(&format!(".{EXTENSION}")) {
            let _ = fs::remove_file(entry.path());
        }
    }
    write_atomically(dir, &dir.join(KEY_FILE), &key)?;
    Ok(key)
}

/// Write `bytes` to a new file only this user may read, then rename it to `to`.
fn write_atomically(dir: &Path, to: &Path, bytes: &[u8]) -> io::Result<()> {
    use rand::RngCore;
    let temp = dir.join(format!("{TEMP_PREFIX}{:016x}", rand::rngs::OsRng.next_u64()));
    let mut options = fs::File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = (|| {
        let mut f = options.open(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&temp, to)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// `plugin`'s component for `cache_key`: from `cache` when it has a good copy, otherwise
/// compiled from `wasm` (and kept there). The flag says whether it was compiled.
pub(crate) fn load_or_compile(
    cache: Option<&CompiledCache>,
    engine: &Engine,
    plugin: &str,
    cache_key: &str,
    wasm: &[u8],
) -> anyhow::Result<(Component, bool)> {
    if let Some(c) = cache.and_then(|c| c.load(engine, plugin, cache_key)) {
        return Ok((c, false));
    }
    let component = Component::new(engine, wasm)?;
    if let Some(cache) = cache {
        cache.store(engine, plugin, cache_key, &component);
    }
    Ok((component, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::EngineKind;

    const WAT: &str = r#"(component
        (core module $m (func (export "f") (result i32) i32.const 7))
        (core instance $i (instantiate $m))
        (func (export "f") (result s32) (canon lift (core func $i "f"))))"#;
    const OTHER: &str = r#"(component
        (core module $m (func (export "f") (result i32) i32.const 8))
        (core instance $i (instantiate $m))
        (func (export "f") (result s32) (canon lift (core func $i "f"))))"#;

    fn engine() -> Engine {
        crate::manager::engine_for(EngineKind::Cranelift).unwrap()
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".cwasm"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_compiled_component_comes_back_without_compiling() {
        let dir = tempfile::tempdir().unwrap();
        let cache = CompiledCache::open(dir.path()).unwrap();
        let engine = engine();
        let (_, compiled) = load_or_compile(Some(&cache), &engine, "acme.lights", "sha256:aa", WAT.as_bytes()).unwrap();
        assert!(compiled);
        assert_eq!(files(dir.path()).len(), 1);
        // A restart: a new engine with the same settings, and the cache opened again.
        let cache = CompiledCache::open(dir.path()).unwrap();
        let engine = crate::manager::engine_for(EngineKind::Cranelift).unwrap();
        let (component, compiled) =
            load_or_compile(Some(&cache), &engine, "acme.lights", "sha256:aa", WAT.as_bytes()).unwrap();
        assert!(!compiled, "the kept copy was used");
        // It is the same component: same exports, and it runs.
        let mut store = wasmtime::Store::new(&engine, ());
        store.set_fuel(10_000).unwrap();
        let linker = wasmtime::component::Linker::<()>::new(&engine);
        let instance = linker.instantiate(&mut store, &component).unwrap();
        let f = instance.get_typed_func::<(), (i32,)>(&mut store, "f").unwrap();
        assert_eq!(f.call(&mut store, ()).unwrap(), (7,));
    }

    #[test]
    fn a_changed_file_is_deleted_and_compiled_again() {
        let dir = tempfile::tempdir().unwrap();
        let cache = CompiledCache::open(dir.path()).unwrap();
        let engine = engine();
        load_or_compile(Some(&cache), &engine, "acme.lights", "sha256:aa", WAT.as_bytes()).unwrap();
        let name = files(dir.path()).remove(0);
        let path = dir.path().join(&name);
        // One flipped bit anywhere fails the tag: in the code, and in the tag itself.
        let positions: [fn(usize) -> usize; 2] = [|len| len / 2, |len| len - 1];
        for at in positions {
            let mut bytes = fs::read(&path).unwrap();
            let i = at(bytes.len());
            bytes[i] ^= 1;
            fs::write(&path, &bytes).unwrap();
            assert!(cache.load(&engine, "acme.lights", "sha256:aa").is_none());
            assert!(!path.exists(), "the bad copy was deleted");
            let (_, compiled) =
                load_or_compile(Some(&cache), &engine, "acme.lights", "sha256:aa", WAT.as_bytes()).unwrap();
            assert!(compiled);
        }
        // A file tagged under another key (another server's, or one planted) is refused too.
        let elsewhere = tempfile::tempdir().unwrap();
        let theirs = CompiledCache::open(elsewhere.path()).unwrap();
        load_or_compile(Some(&theirs), &engine, "acme.lights", "sha256:aa", WAT.as_bytes()).unwrap();
        fs::copy(elsewhere.path().join(&name), &path).unwrap();
        assert!(cache.load(&engine, "acme.lights", "sha256:aa").is_none());
        // And an entry renamed to another plugin's or version's name fails its header.
        load_or_compile(Some(&cache), &engine, "acme.lights", "sha256:aa", WAT.as_bytes()).unwrap();
        let other = cache.path("acme.lights", "sha256:bb", &fingerprint(&engine));
        fs::rename(&path, &other).unwrap();
        assert!(cache.load(&engine, "acme.lights", "sha256:bb").is_none());
        assert!(!other.exists());
    }

    #[test]
    fn another_engine_compiles_again() {
        let dir = tempfile::tempdir().unwrap();
        let cache = CompiledCache::open(dir.path()).unwrap();
        let native = engine();
        let pulley = crate::manager::engine_for(EngineKind::Pulley).unwrap();
        assert_ne!(fingerprint(&native), fingerprint(&pulley));
        assert_eq!(fingerprint(&native), fingerprint(&engine()), "the fingerprint is stable");
        load_or_compile(Some(&cache), &native, "acme.lights", "sha256:aa", WAT.as_bytes()).unwrap();
        let native_file = dir.path().join(files(dir.path()).remove(0));
        let (_, compiled) = load_or_compile(Some(&cache), &pulley, "acme.lights", "sha256:aa", WAT.as_bytes()).unwrap();
        assert!(compiled, "a different engine doesn't use the native copy");
        assert!(!native_file.exists(), "one copy per plugin");
        // A copy for another engine put under this engine's name fails the header check.
        let pulley_file = dir.path().join(files(dir.path()).remove(0));
        fs::rename(&pulley_file, cache.path("acme.lights", "sha256:aa", &fingerprint(&native))).unwrap();
        assert!(cache.load(&native, "acme.lights", "sha256:aa").is_none());
    }

    #[test]
    fn one_entry_per_plugin_and_uninstall_drops_it() {
        let dir = tempfile::tempdir().unwrap();
        let cache = CompiledCache::open(dir.path()).unwrap();
        let engine = engine();
        load_or_compile(Some(&cache), &engine, "acme.lights", "sha256:aa", WAT.as_bytes()).unwrap();
        load_or_compile(Some(&cache), &engine, "acme.locks", "sha256:cc", OTHER.as_bytes()).unwrap();
        // A new version replaces the old one's entry.
        load_or_compile(Some(&cache), &engine, "acme.lights", "sha256:bb", OTHER.as_bytes()).unwrap();
        assert_eq!(files(dir.path()).len(), 2);
        assert!(cache.load(&engine, "acme.lights", "sha256:aa").is_none());
        assert!(cache.load(&engine, "acme.lights", "sha256:bb").is_some());
        cache.forget("acme.lights");
        assert_eq!(files(dir.path()).len(), 1);
        assert!(cache.load(&engine, "acme.lights", "sha256:bb").is_none());
        assert!(cache.load(&engine, "acme.locks", "sha256:cc").is_some(), "other plugins keep theirs");
    }

    #[test]
    fn the_folder_keeps_to_its_size_and_a_new_key_drops_everything() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine();
        let one = {
            let cache = CompiledCache::open(dir.path()).unwrap();
            load_or_compile(Some(&cache), &engine, "a", "k", WAT.as_bytes()).unwrap();
            fs::metadata(dir.path().join(files(dir.path()).remove(0))).unwrap().len()
        };
        // Room for two entries: the third pushes out the least recently used.
        let cache = CompiledCache::open(dir.path()).unwrap().with_max_bytes(one * 2 + one / 2);
        load_or_compile(Some(&cache), &engine, "b", "k", WAT.as_bytes()).unwrap();
        let a = cache.path("a", "k", &fingerprint(&engine));
        let old = SystemTime::now() - std::time::Duration::from_secs(60);
        fs::File::options().write(true).open(&a).unwrap().set_modified(old).unwrap();
        load_or_compile(Some(&cache), &engine, "c", "k", WAT.as_bytes()).unwrap();
        assert_eq!(files(dir.path()).len(), 2);
        assert!(!a.exists(), "the oldest went first");
        // A damaged key is made again, and nothing made under the old one stays.
        fs::write(dir.path().join(KEY_FILE), b"short").unwrap();
        let cache = CompiledCache::open(dir.path()).unwrap();
        assert!(files(dir.path()).is_empty());
        assert_eq!(fs::read(dir.path().join(KEY_FILE)).unwrap().len(), KEY_LEN);
        assert!(cache.load(&engine, "b", "k").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn only_the_server_user_reads_the_cache() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cache = CompiledCache::open(&dir.path().join("compiled")).unwrap();
        load_or_compile(Some(&cache), &engine(), "a", "k", WAT.as_bytes()).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join("compiled")), 0o700);
        assert_eq!(mode(&dir.path().join("compiled").join(KEY_FILE)), 0o600);
        let entry = dir.path().join("compiled").join(files(&dir.path().join("compiled")).remove(0));
        assert_eq!(mode(&entry), 0o600);
    }
}
