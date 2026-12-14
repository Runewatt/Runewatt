//! Backups: one encrypted archive of the config directory, and restoring one (docs/backups.md).
//!
//! The archive is a zip of the config directory, encrypted with XChaCha20-Poly1305 in chunks of
//! [`CHUNK`] bytes. The plaintext header (what's in it, when it was made, which key) is bound to
//! every chunk, and the last chunk is marked, so a backup that was cut short, edited or put
//! together from two backups fails to open instead of restoring part of a house.
//!
//! The key is random, not a passphrase: nothing to guess. It's kept in the config directory
//! ([`KEY_FILE`]), never put in a backup, and shown to the owner to save somewhere else, since
//! restoring onto a new machine needs it.
//!
//! What's left out: the key, the first-run token, the lock, backups themselves, damaged copies
//! (`.corrupt-`), temporary files, the plugin catalog cache, the map tile cache and downloaded radio packs. History and automation runs
//! (`history.db`, `traces.db`) only with [`Options::history`]: they can be large, and the house
//! works without them. SQLite databases are copied with `VACUUM INTO`, so a backup taken while
//! the server runs is consistent.
//!
//! Restoring decrypts and checks the whole backup first, unpacks it next to the config
//! directory, and only then swaps it in. The old directory is kept as
//! `<dir>.before-restore-<time>`. The server must be stopped (the restore takes its lock).
//!
//! From the web app, a running server can't swap the directory it's using, and in Docker the
//! config directory is a mount that can't be moved at all. So [`stage`] unpacks and checks the
//! backup inside it ([`STAGED_DIR`]), the server restarts, and [`apply_staged`] swaps the
//! contents at the next start, before anything is loaded: what was there goes to
//! `.before-restore-<time>` inside the directory.

use crate::dir_lock::{self, LockError};
use anyhow::{Context, Result, anyhow, bail};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};

/// The backup key, in the config directory.
pub const KEY_FILE: &str = "backup.key";
/// Where backups go by default, in the config directory.
pub const BACKUP_DIR: &str = "backups";
/// A backup file's extension.
pub const EXTENSION: &str = "rwbackup";
/// Plaintext bytes per encrypted chunk.
pub const CHUNK: usize = 1 << 20;
/// A restore waiting for the next start, in the config directory ([`stage`]).
pub const STAGED_DIR: &str = ".restore-staged";
/// In [`STAGED_DIR`]: the backup's header, and what stays where it is.
const STAGED_PLAN: &str = ".restore-plan.json";

const MAGIC: &[u8; 8] = b"RWBACKUP";
const FORMAT: u32 = 1;
const NONCE_PREFIX: usize = 19;
const MAX_HEADER: usize = 64 * 1024;
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
/// History and automation runs: only in backups that ask for them.
const HISTORY_FILES: [&str; 2] = [crate::recorder::HISTORY_DB, crate::run_log::TRACES_DB];

/// A backup key: 32 random bytes, shown as 52 base32 letters in groups of four.
#[derive(Clone, PartialEq, Eq)]
pub struct BackupKey([u8; 32]);

impl std::fmt::Debug for BackupKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BackupKey({})", self.id())
    }
}

impl BackupKey {
    pub fn generate() -> Self {
        let mut k = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut k);
        Self(k)
    }

    /// Read a key as [`BackupKey::show`] writes it (case, spaces and dashes don't matter).
    pub fn parse(s: &str) -> Result<Self> {
        let mut bits: u64 = 0;
        let mut n = 0u32;
        let mut out = Vec::with_capacity(33);
        for c in s.chars().filter(|c| !matches!(c, '-' | ' ' | '\n' | '\r' | '\t')) {
            let v = BASE32
                .iter()
                .position(|b| *b as char == c.to_ascii_uppercase())
                .ok_or_else(|| anyhow!("a backup key has only letters and the digits 2 to 7"))?;
            bits = (bits << 5) | v as u64;
            n += 5;
            if n >= 8 {
                n -= 8;
                out.push((bits >> n) as u8);
                bits &= (1 << n) - 1;
            }
        }
        let key: [u8; 32] = out.try_into().map_err(|_| anyhow!("a backup key is 52 letters and digits"))?;
        Ok(Self(key))
    }

    /// The key as the owner writes it down: `ABCD-EFGH-...`.
    pub fn show(&self) -> String {
        let mut letters = String::with_capacity(52);
        let (mut bits, mut n) = (0u64, 0u32);
        for b in self.0 {
            bits = (bits << 8) | b as u64;
            n += 8;
            while n >= 5 {
                n -= 5;
                letters.push(BASE32[((bits >> n) & 31) as usize] as char);
            }
            bits &= (1 << n) - 1;
        }
        if n > 0 {
            letters.push(BASE32[((bits << (5 - n)) & 31) as usize] as char);
        }
        letters.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect::<Vec<_>>().join("-")
    }

    /// A short name for the key, safe to show and store: which key a backup needs.
    pub fn id(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"runewatt backup key id\0");
        h.update(self.0);
        hex::encode(&h.finalize()[..4])
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        let mut h = Sha256::new();
        h.update(b"runewatt backup v1\0");
        h.update(self.0);
        XChaCha20Poly1305::new(&h.finalize())
    }
}

/// The config directory's backup key, made (and saved) on first use. `true` when it was just
/// made: show it to the owner.
pub fn load_or_create_key(config_dir: &Path) -> Result<(BackupKey, bool)> {
    let path = config_dir.join(KEY_FILE);
    match std::fs::read_to_string(&path) {
        Ok(s) => Ok((BackupKey::parse(&s).with_context(|| format!("reading {}", path.display()))?, false)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let key = BackupKey::generate();
            std::fs::create_dir_all(config_dir)?;
            runewatt_api::auth::write_secret_file(&path, &format!("{}\n", key.show()))
                .with_context(|| format!("saving {}", path.display()))?;
            Ok((key, true))
        }
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// What a backup holds, readable without the key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Header {
    pub format: u32,
    pub created: DateTime<Utc>,
    /// The Runewatt version that made it.
    pub runewatt: String,
    /// Which key opens it ([`BackupKey::id`]).
    pub key_id: String,
    /// Whether history and automation runs are in it.
    pub history: bool,
    pub files: usize,
    /// Bytes before compression.
    pub bytes: u64,
    nonce: String,
}

impl Header {
    /// Random, and different for every backup: which backup this is.
    pub fn nonce(&self) -> &str {
        &self.nonce
    }
}

/// What to put in a backup.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// History and automation runs too.
    pub history: bool,
    /// When it was made, for its header: the moment its file name was taken from, so a copy
    /// brought back from off-site gets the same name. Now when left out.
    pub created: Option<DateTime<Utc>>,
}

/// A backup's file name for `at`.
pub fn file_name(at: DateTime<Utc>) -> String {
    format!("runewatt-{}.{EXTENSION}", at.format("%Y%m%d-%H%M%S"))
}

/// Back up `config_dir` into the file `out`, which is written in full or not at all.
pub fn create(config_dir: &Path, out: &Path, key: &BackupKey, opts: &Options) -> Result<Header> {
    create_with_digest(config_dir, out, key, opts).map(|(header, _)| header)
}

/// [`create`], also answering the finished file's [`file_digest`].
pub fn create_with_digest(config_dir: &Path, out: &Path, key: &BackupKey, opts: &Options) -> Result<(Header, String)> {
    let out_dir = out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    let mut files = Vec::new();
    collect(config_dir, config_dir, opts, &mut files)?;
    files.sort();

    // The zip, unencrypted, and the databases' snapshots, in a folder of the config directory's
    // own (only Runewatt's user may open it), not in the backup folder: that may be a NAS's
    // share, where they'd be no safer than plaintext (v0.4 review).
    let work =
        tempfile::Builder::new().prefix(WORK_DIR_PREFIX).tempdir_in(config_dir).context("making a temporary folder")?;
    let mut plain = tempfile::tempfile_in(work.path()).context("making a temporary file")?;
    let mut bytes = 0u64;
    {
        let mut zip = zip::ZipWriter::new(BufWriter::new(&mut plain));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true);
        for rel in &files {
            let path = config_dir.join(rel);
            let name = rel.iter().map(|c| c.to_string_lossy()).collect::<Vec<_>>().join("/");
            zip.start_file(name, options)?;
            let copied = if is_sqlite(&path) {
                let snap = snapshot(&path, work.path())?;
                std::io::copy(&mut File::open(&snap)?, &mut zip)?
            } else {
                match File::open(&path) {
                    Ok(mut f) => std::io::copy(&mut f, &mut zip)?,
                    // Gone since it was listed (a temporary file, a plugin's own churn).
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
                    Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
                }
            };
            bytes += copied;
        }
        zip.finish()?.flush()?;
    }
    plain.rewind()?;

    let mut prefix = [0u8; NONCE_PREFIX];
    rand::rngs::OsRng.fill_bytes(&mut prefix);
    let header = Header {
        format: FORMAT,
        created: opts.created.unwrap_or_else(Utc::now),
        runewatt: env!("CARGO_PKG_VERSION").to_owned(),
        key_id: key.id(),
        history: opts.history,
        files: files.len(),
        bytes,
        nonce: hex::encode(prefix),
    };
    let mut tmp = tempfile::NamedTempFile::new_in(out_dir).context("making a temporary file")?;
    let digest = {
        let mut w = BufWriter::new(Hashing { inner: tmp.as_file_mut(), hash: Sha256::new() });
        encrypt(&mut BufReader::new(&mut plain), &mut w, key, &header)?;
        w.flush()?;
        let hashing = w.into_inner().map_err(std::io::IntoInnerError::into_error)?;
        hex::encode(hashing.hash.finalize())
    };
    tmp.as_file().sync_all()?;
    tmp.persist(out).map_err(|e| e.error).with_context(|| format!("saving {}", out.display()))?;
    Ok((header, digest))
}

/// SHA-256 of a whole backup file, in hex: which exact backup it is. Its header's nonce alone
/// isn't, since anyone can copy a header.
pub fn file_digest(path: &Path) -> Result<String> {
    let mut f = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hash = Sha256::new();
    std::io::copy(&mut f, &mut hash).with_context(|| format!("reading {}", path.display()))?;
    Ok(hex::encode(hash.finalize()))
}

/// A writer that hashes what goes through it.
struct Hashing<W> {
    inner: W,
    hash: Sha256,
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn excluded(rel: &Path, opts: &Options) -> bool {
    let name = rel.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let top = rel.components().count() == 1;
    if top
        && (name == KEY_FILE
            || name == crate::backups::KEY_SHOWN_FILE
            || name == crate::backups::MADE_FILE
            || name == crate::INITIAL_TOKEN_FILE
            || name == dir_lock::LOCK_FILE
            || name == BACKUP_DIR
            || name == STAGED_DIR
            || name == crate::self_update::UPDATES_DIR
            || name == crate::geo::tiles::DIR
            // Pictures made from picture sources, and photos you put in the pictures folder
            // (the sources themselves are in .storage, and kept).
            || name == crate::picture_sources::cache::DIR
            || name == crate::picture_sources::PICTURES_DIR
            || name.starts_with(".restore-staging-")
            || name.starts_with(WORK_DIR_PREFIX)
            || name.contains(".before-restore-")
            || (!opts.history && HISTORY_FILES.contains(&name.as_str())))
    {
        return true;
    }
    rel == Path::new("plugins").join("index-cache")
        || rel == Path::new("plugins").join(crate::plugins::github::DOWNLOADS_DIR)
        || rel == Path::new("plugins").join(crate::plugins::COMPILED_DIR)
        || rel == Path::new("plugins").join(crate::plugins::github::AUTH_FILE)
        || rel == Path::new("plugins").join(crate::plugins::registry::AUTH_FILE)
        || rel == Path::new(crate::zigbee::DIR).join(crate::zigbee::PACKS_DIR)
        || crate::zwave::NOT_BACKED_UP.iter().any(|d| rel == Path::new(crate::zigbee::DIR).join(d))
        || name.contains(".corrupt-")
        || name.ends_with(".tmp")
        || name.ends_with(&format!(".{EXTENSION}"))
        || name.ends_with("-wal")
        || name.ends_with("-shm")
        || name.ends_with("-journal")
        || name.starts_with(".tmp")
}

fn collect(root: &Path, dir: &Path, opts: &Options, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries = std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?;
    for e in entries {
        let e = e?;
        let path = e.path();
        let rel = path.strip_prefix(root)?.to_path_buf();
        if excluded(&rel, opts) {
            continue;
        }
        let kind = e.file_type()?;
        if kind.is_dir() {
            collect(root, &path, opts, out)?;
        } else if kind.is_file() {
            out.push(rel);
        }
        // Links are left out: a backup holds what's in the directory, nothing it points at.
    }
    Ok(())
}

/// Where a backup being made keeps its plaintext, in the config directory.
const WORK_DIR_PREFIX: &str = ".backup-work-";

/// Whether `path` is a SQLite database, by what's in it: a `.db` isn't always one (Zigbee2MQTT's
/// `database.db` is JSON lines).
fn is_sqlite(path: &Path) -> bool {
    let mut magic = [0u8; 16];
    path.extension().is_some_and(|e| e == "db")
        && File::open(path).and_then(|mut f| f.read_exact(&mut magic)).is_ok()
        && &magic == b"SQLite format 3\0"
}

/// A consistent copy of a live SQLite database.
fn snapshot(db: &Path, tmp_dir: &Path) -> Result<tempfile::TempPath> {
    let copy = tempfile::NamedTempFile::new_in(tmp_dir)?.into_temp_path();
    std::fs::remove_file(&copy)?;
    let conn = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening {}", db.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.execute("VACUUM INTO ?1", [copy.to_string_lossy()]).with_context(|| format!("copying {}", db.display()))?;
    Ok(copy)
}

fn nonce(prefix: &[u8], counter: u32, last: bool) -> XNonce {
    let mut n = [0u8; 24];
    n[..NONCE_PREFIX].copy_from_slice(prefix);
    n[NONCE_PREFIX..23].copy_from_slice(&counter.to_be_bytes());
    n[23] = u8::from(last);
    XNonce::from(n)
}

fn encrypt(plain: &mut impl Read, out: &mut impl Write, key: &BackupKey, header: &Header) -> Result<()> {
    let head = serde_json::to_vec(header)?;
    out.write_all(MAGIC)?;
    out.write_all(&(head.len() as u32).to_le_bytes())?;
    out.write_all(&head)?;
    let prefix = hex::decode(&header.nonce)?;
    let cipher = key.cipher();
    let mut cur = read_chunk(plain)?;
    let mut counter = 0u32;
    loop {
        let next = if cur.len() == CHUNK { read_chunk(plain)? } else { Vec::new() };
        let last = next.is_empty();
        let sealed = cipher
            .encrypt(&nonce(&prefix, counter, last), Payload { msg: &cur, aad: &head })
            .map_err(|_| anyhow!("encrypting the backup"))?;
        out.write_all(&(sealed.len() as u32).to_le_bytes())?;
        out.write_all(&sealed)?;
        if last {
            return Ok(());
        }
        counter = counter.checked_add(1).ok_or_else(|| anyhow!("the backup is too large"))?;
        cur = next;
    }
}

fn read_chunk(r: &mut impl Read) -> Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(CHUNK);
    r.take(CHUNK as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn read_head(r: &mut impl Read) -> Result<(Header, Vec<u8>)> {
    let mut magic = [0u8; 8];
    r.read_exact(&mut magic).map_err(|_| anyhow!("that isn't a Runewatt backup"))?;
    if &magic != MAGIC {
        bail!("that isn't a Runewatt backup");
    }
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_HEADER {
        bail!("that backup's header is damaged");
    }
    let mut head = vec![0u8; len];
    r.read_exact(&mut head).map_err(|_| anyhow!("that backup ends early"))?;
    let header: Header = serde_json::from_slice(&head).map_err(|_| anyhow!("that backup's header is damaged"))?;
    if header.format != FORMAT {
        bail!("that backup is in format {}, which this version can't read (it reads {FORMAT})", header.format);
    }
    Ok((header, head))
}

/// What a backup file holds, without opening it.
pub fn read_header(path: &Path) -> Result<Header> {
    let mut f = BufReader::new(File::open(path).with_context(|| format!("opening {}", path.display()))?);
    Ok(read_head(&mut f)?.0)
}

fn decrypt(input: &mut impl Read, out: &mut impl Write, key: &BackupKey) -> Result<Header> {
    let (header, head) = read_head(input)?;
    if header.key_id != key.id() {
        bail!("this backup was made with another backup key (key {}, not {})", header.key_id, key.id());
    }
    let prefix = hex::decode(&header.nonce).map_err(|_| anyhow!("that backup's header is damaged"))?;
    if prefix.len() != NONCE_PREFIX {
        bail!("that backup's header is damaged");
    }
    let cipher = key.cipher();
    let mut counter = 0u32;
    loop {
        let mut len = [0u8; 4];
        input.read_exact(&mut len).map_err(|_| anyhow!("that backup ends early: it was cut short"))?;
        let len = u32::from_le_bytes(len) as usize;
        if len > CHUNK + 16 {
            bail!("that backup is damaged");
        }
        let mut sealed = vec![0u8; len];
        input.read_exact(&mut sealed).map_err(|_| anyhow!("that backup ends early: it was cut short"))?;
        let open = |last| cipher.decrypt(&nonce(&prefix, counter, last), Payload { msg: &sealed, aad: &head });
        if let Ok(p) = open(false) {
            out.write_all(&p)?;
            counter = counter.checked_add(1).ok_or_else(|| anyhow!("that backup is damaged"))?;
            continue;
        }
        let p = open(true).map_err(|_| anyhow!("that backup is damaged or was changed"))?;
        out.write_all(&p)?;
        let mut more = [0u8; 1];
        if input.read(&mut more)? != 0 {
            bail!("that backup has data after its end");
        }
        return Ok(header);
    }
}

/// What a restore did.
#[derive(Debug)]
pub struct Restored {
    pub header: Header,
    /// Where the config directory that was replaced went (`None`: there wasn't one).
    pub previous: Option<PathBuf>,
}

/// Replace `config_dir` with the backup `archive`. The server must be stopped.
pub fn restore(archive: &Path, config_dir: &Path, key: &BackupKey) -> Result<Restored> {
    let name = config_dir
        .file_name()
        .ok_or_else(|| anyhow!("{} has no directory name", config_dir.display()))?
        .to_string_lossy()
        .into_owned();
    let parent = config_dir.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let existed = config_dir.exists();
    let lock = if existed {
        Some(dir_lock::acquire(config_dir).map_err(|e| match e {
            LockError::Busy(_) => anyhow!("a Runewatt server is running on {}: stop it first", config_dir.display()),
            e => anyhow!(e),
        })?)
    } else {
        None
    };

    // Open and check all of it before anything changes.
    let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let staging = tempfile::Builder::new().prefix(&format!(".{name}.restoring-")).tempdir_in(parent)?;
    let header = unpack(archive, key, staging.path())?;

    // The key stays, and so do history and runs when the backup doesn't have them.
    if existed {
        for f in std::iter::once(KEY_FILE).chain(HISTORY_FILES.iter().copied().filter(|_| !header.history)) {
            for suffix in ["", "-wal", "-shm"] {
                let from = config_dir.join(format!("{f}{suffix}"));
                if from.exists() {
                    std::fs::copy(&from, staging.path().join(format!("{f}{suffix}")))
                        .with_context(|| format!("keeping {}", from.display()))?;
                }
            }
        }
    }

    // Swap. The lock file is in the directory being moved; Windows won't move a directory with
    // a file open in it.
    drop(lock);
    let staged = staging.keep();
    let previous = if existed {
        let to = parent.join(format!("{name}.before-restore-{stamp}"));
        std::fs::rename(config_dir, &to).with_context(|| format!("moving {} aside", config_dir.display()))?;
        Some(to)
    } else {
        None
    };
    if let Err(e) = std::fs::rename(&staged, config_dir) {
        if let Some(p) = &previous {
            let _ = std::fs::rename(p, config_dir);
        }
        let _ = std::fs::remove_dir_all(&staged);
        return Err(e).with_context(|| format!("putting the restored directory at {}", config_dir.display()));
    }
    Ok(Restored { header, previous })
}

/// Decrypt, check and unzip the backup `archive` into the empty directory `into`.
fn unpack(archive: &Path, key: &BackupKey, into: &Path) -> Result<Header> {
    let mut zip_file = tempfile::tempfile_in(into.parent().unwrap_or(into))?;
    let header = {
        let mut input = BufReader::new(File::open(archive).with_context(|| format!("opening {}", archive.display()))?);
        let mut w = BufWriter::new(&mut zip_file);
        let h = decrypt(&mut input, &mut w, key)?;
        w.flush()?;
        h
    };
    zip_file.rewind()?;
    let mut zip = zip::ZipArchive::new(BufReader::new(zip_file)).context("the backup's contents are damaged")?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(rel) = entry.enclosed_name() else {
            bail!(
                "the backup has a file outside its directory ({}); nothing was restored",
                entry.name().unwrap_or_default()
            );
        };
        // Downloaded releases and compiled plugins are programs: an older backup (or one made
        // elsewhere) that has them doesn't bring them back.
        if rel.components().next().is_some_and(|c| c.as_os_str() == crate::self_update::UPDATES_DIR)
            || rel.starts_with(Path::new("plugins").join(crate::plugins::COMPILED_DIR))
        {
            continue;
        }
        let to = into.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&to)?;
            continue;
        }
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut f = File::create(&to)?;
        std::io::copy(&mut entry, &mut f)?;
        f.sync_all()?;
    }
    if !into.join(".storage").is_dir() {
        bail!(
            "that backup has no .storage directory, so it isn't of a Runewatt config directory; nothing was restored"
        );
    }
    Ok(header)
}

#[derive(Serialize, Deserialize)]
struct Plan {
    header: Header,
    /// Top-level names in the config directory that stay where they are (the backups folder).
    keep: Vec<String>,
}

/// Unpack and check `archive` inside the running server's `config_dir`, to be swapped in by
/// [`apply_staged`] at the next start. `keep`: top-level names that stay as they are (the
/// backups folder, when it's inside the config directory). Replaces a restore already waiting.
pub fn stage(archive: &Path, config_dir: &Path, key: &BackupKey, keep: Vec<String>) -> Result<Header> {
    let staging = tempfile::Builder::new().prefix(".restore-staging-").tempdir_in(config_dir)?;
    let header = unpack(archive, key, staging.path())?;
    let plan = Plan { header: header.clone(), keep };
    std::fs::write(staging.path().join(STAGED_PLAN), serde_json::to_vec_pretty(&plan)?)?;
    let to = config_dir.join(STAGED_DIR);
    if to.exists() {
        std::fs::remove_dir_all(&to).with_context(|| format!("replacing {}", to.display()))?;
    }
    std::fs::rename(staging.keep(), &to).with_context(|| format!("putting the restore at {}", to.display()))?;
    Ok(header)
}

/// A restore waiting for the next start, if there's one: its header.
pub fn staged(config_dir: &Path) -> Option<Header> {
    let plan: Plan =
        serde_json::from_slice(&std::fs::read(config_dir.join(STAGED_DIR).join(STAGED_PLAN)).ok()?).ok()?;
    Some(plan.header)
}

/// What [`apply_staged`] did.
pub struct Applied {
    pub header: Header,
    /// Where what was there went, inside the config directory.
    pub previous: PathBuf,
}

/// Swap in a restore that [`stage`] left, if there is one. Call at start, holding the lock,
/// before anything is read from the directory. Everything at the top of `config_dir` moves to
/// `.before-restore-<time>` except the lock, the backup key, the backups folder and earlier
/// `before-restore` copies (and history and automation runs, when the backup has none), then
/// the restored files move up. On failure, what moved is put back.
pub fn apply_staged(config_dir: &Path) -> Result<Option<Applied>> {
    let staged_dir = config_dir.join(STAGED_DIR);
    let plan_file = staged_dir.join(STAGED_PLAN);
    if !plan_file.is_file() {
        if staged_dir.exists() {
            let _ = std::fs::remove_dir_all(&staged_dir); // cut short while staging
        }
        return Ok(None);
    }
    let plan: Plan = serde_json::from_slice(&std::fs::read(&plan_file)?).context("reading the waiting restore")?;
    let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let previous = config_dir.join(format!(".before-restore-{stamp}"));
    std::fs::create_dir(&previous).with_context(|| format!("making {}", previous.display()))?;

    let stays = |name: &str| {
        name == STAGED_DIR
            || name == dir_lock::LOCK_FILE
            || name == KEY_FILE
            || name == crate::backups::KEY_SHOWN_FILE
            || name == crate::backups::MADE_FILE
            || name == BACKUP_DIR
            || name.contains(".before-restore-")
            || name.starts_with(".restore-staging-")
            || plan.keep.iter().any(|k| k == name)
            || (!plan.header.history
                && HISTORY_FILES
                    .iter()
                    .any(|h| name == *h || name.strip_prefix(h).is_some_and(|s| s == "-wal" || s == "-shm")))
    };
    // (from, to) for every move, to put them back if one fails.
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let result = (|| -> Result<()> {
        for e in std::fs::read_dir(config_dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            if stays(&name) {
                continue;
            }
            let to = previous.join(&name);
            std::fs::rename(e.path(), &to).with_context(|| format!("moving {} aside", e.path().display()))?;
            moved.push((e.path(), to));
        }
        for e in std::fs::read_dir(&staged_dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            let to = config_dir.join(&name);
            if name == STAGED_PLAN || to.exists() {
                continue; // the key, the backups folder: they stay
            }
            std::fs::rename(e.path(), &to).with_context(|| format!("restoring {name}"))?;
            moved.push((e.path(), to));
        }
        Ok(())
    })();
    if let Err(e) = result {
        for (from, to) in moved.iter().rev() {
            let _ = std::fs::rename(to, from);
        }
        let _ = std::fs::remove_dir(&previous);
        // Don't try again at every start: keep it, out of the way, for a look.
        let _ = std::fs::rename(&staged_dir, config_dir.join(format!(".restore-staging-failed-{stamp}")));
        return Err(e.context("the waiting restore couldn't be put in place; nothing changed"));
    }
    let _ = std::fs::remove_dir_all(&staged_dir);
    Ok(Some(Applied { header: plan.header, previous }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, body: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    fn house(dir: &Path) {
        write(dir, ".storage/core.config", r#"{"data": {"location_name": "Home"}}"#);
        write(dir, ".storage/core.config.corrupt-20261128", "garbage");
        write(dir, "plugins/store/demo/1.0.0/plugin.wasm", "\0asm");
        write(dir, "plugins/index-cache/index.json", "{}");
        write(dir, "plugins/registry-auth.json", "private-registry-token");
        write(dir, crate::INITIAL_TOKEN_FILE, "secret-token");
        write(dir, "history.db", "not really");
        write(dir, "updates/9.9.9/runewatt-server", "a downloaded program");
        write(dir, "updates/state.json", "{}");
        write(dir, "plugins/compiled/key", "the compiled cache's key");
        write(dir, "plugins/compiled/0123-4567.cwasm", "compiled code");
    }

    /// Zigbee2MQTT's `database.db` is JSON lines, not SQLite: it's copied as it is, and the
    /// backup doesn't fail over it. Nothing of the backup's own is left behind.
    #[test]
    fn a_db_file_that_isnt_sqlite_is_copied() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config");
        house(&config);
        let lines = "{\"id\":1,\"type\":\"Coordinator\",\"ieeeAddr\":\"0x00124b0000000000\"}\n";
        write(&config, "radios/zigbee/database.db", lines);
        let (key, _) = load_or_create_key(&config).unwrap();
        let out = tmp.path().join("nas").join(file_name(Utc::now()));
        create(&config, &out, &key, &Options::default()).unwrap();
        let left: Vec<_> = std::fs::read_dir(&config)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(WORK_DIR_PREFIX))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(std::fs::read_dir(out.parent().unwrap()).unwrap().count(), 1, "only the backup in its folder");
        let elsewhere = tmp.path().join("new-machine");
        restore(&out, &elsewhere, &key).unwrap();
        assert!(!elsewhere.join("plugins/registry-auth.json").exists());
        assert_eq!(std::fs::read_to_string(elsewhere.join("radios/zigbee/database.db")).unwrap(), lines);
    }

    #[test]
    fn keys_read_back_as_written() {
        let k = BackupKey::generate();
        let shown = k.show();
        assert_eq!(shown.len(), 52 + 12, "{shown}");
        assert_eq!(BackupKey::parse(&shown).unwrap(), k);
        assert_eq!(BackupKey::parse(&shown.to_lowercase().replace('-', " ")).unwrap(), k);
        assert!(BackupKey::parse("ABCD-EFGH").is_err());
        assert!(BackupKey::parse(&format!("1{}", &shown[1..])).is_err(), "1 isn't a base32 digit");
    }

    /// A backup restores the house onto an empty machine: its files, a database that was in
    /// use (with changes still in its write-ahead log), and none of what's left out.
    #[test]
    fn a_backup_restores_onto_a_new_machine() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config");
        house(&config);
        let db = config.join("plugins/data/demo/kv.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.execute_batch("CREATE TABLE kv (k TEXT, v TEXT); INSERT INTO kv VALUES ('door', 'locked');").unwrap();
        let (key, made) = load_or_create_key(&config).unwrap();
        assert!(made);
        assert_eq!(load_or_create_key(&config).unwrap(), (key.clone(), false));

        let out = config.join(BACKUP_DIR).join(file_name(Utc::now()));
        let h = create(&config, &out, &key, &Options::default()).unwrap();
        drop(conn);
        assert_eq!((h.files, h.history, h.key_id.clone()), (3, false, key.id()));
        assert_eq!(read_header(&out).unwrap(), h);

        let elsewhere = tmp.path().join("new-machine").join("config");
        let r = restore(&out, &elsewhere, &key).unwrap();
        assert!(r.previous.is_none());
        assert_eq!(
            std::fs::read_to_string(elsewhere.join(".storage/core.config")).unwrap(),
            r#"{"data": {"location_name": "Home"}}"#
        );
        assert!(elsewhere.join("plugins/store/demo/1.0.0/plugin.wasm").exists());
        let v: String = rusqlite::Connection::open(elsewhere.join("plugins/data/demo/kv.db"))
            .unwrap()
            .query_row("SELECT v FROM kv WHERE k = 'door'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, "locked");
        for gone in [
            KEY_FILE,
            crate::INITIAL_TOKEN_FILE,
            "history.db",
            BACKUP_DIR,
            "plugins/index-cache",
            ".storage/core.config.corrupt-20261128",
            crate::self_update::UPDATES_DIR,
            "plugins/compiled",
        ] {
            assert!(!elsewhere.join(gone).exists(), "{gone} was restored");
        }
    }

    /// Restoring over a house keeps the old directory aside, and keeps the key and the
    /// history the backup doesn't have.
    #[test]
    fn restoring_over_a_house_keeps_the_old_one_and_its_history() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config");
        house(&config);
        let (key, _) = load_or_create_key(&config).unwrap();
        let out = tmp.path().join("b.rwbackup");
        create(&config, &out, &key, &Options::default()).unwrap();
        write(&config, ".storage/core.config", r#"{"data": {"location_name": "Changed"}}"#);
        write(&config, "history.db", "newer history");

        let r = restore(&out, &config, &key).unwrap();
        let prev = r.previous.unwrap();
        assert!(prev.file_name().unwrap().to_string_lossy().starts_with("config.before-restore-"));
        assert!(std::fs::read_to_string(prev.join(".storage/core.config")).unwrap().contains("Changed"));
        assert!(std::fs::read_to_string(config.join(".storage/core.config")).unwrap().contains("Home"));
        assert_eq!(std::fs::read_to_string(config.join("history.db")).unwrap(), "newer history");
        assert_eq!(load_or_create_key(&config).unwrap(), (key, false));
    }

    #[test]
    fn a_backup_with_history_brings_it_back() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config");
        house(&config);
        std::fs::remove_file(config.join("history.db")).unwrap();
        rusqlite::Connection::open(config.join("history.db"))
            .unwrap()
            .execute_batch("CREATE TABLE s (v TEXT); INSERT INTO s VALUES ('on');")
            .unwrap();
        let key = BackupKey::generate();
        let out = tmp.path().join("b.rwbackup");
        assert!(create(&config, &out, &key, &Options { history: true, ..Default::default() }).unwrap().history);
        let elsewhere = tmp.path().join("other");
        restore(&out, &elsewhere, &key).unwrap();
        let v: String = rusqlite::Connection::open(elsewhere.join("history.db"))
            .unwrap()
            .query_row("SELECT v FROM s", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, "on");
    }

    /// A wrong key, a changed byte, a missing end, or a server still running: nothing changes.
    #[test]
    fn a_bad_backup_or_key_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config");
        house(&config);
        let key = BackupKey::generate();
        let out = tmp.path().join("b.rwbackup");
        // Random, so it doesn't compress: several chunks.
        let mut noise = vec![0u8; 3 * CHUNK];
        rand::rngs::OsRng.fill_bytes(&mut noise);
        std::fs::create_dir_all(config.join("plugins/data/demo")).unwrap();
        std::fs::write(config.join("plugins/data/demo/blob.bin"), &noise).unwrap();
        create(&config, &out, &key, &Options::default()).unwrap();
        let good = std::fs::read(&out).unwrap();
        let before = std::fs::read_to_string(config.join(".storage/core.config")).unwrap();
        let unchanged = || {
            assert_eq!(std::fs::read_to_string(config.join(".storage/core.config")).unwrap(), before);
            let leftovers: Vec<_> = std::fs::read_dir(tmp.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n != "config" && n != "b.rwbackup" && n != "bad.rwbackup")
                .collect();
            assert!(leftovers.is_empty(), "{leftovers:?}");
        };

        let e = restore(&out, &config, &BackupKey::generate()).unwrap_err();
        assert!(e.to_string().contains("another backup key"), "{e}");
        unchanged();

        let bad = tmp.path().join("bad.rwbackup");
        let mut flipped = good.clone();
        let at = flipped.len() / 2;
        flipped[at] ^= 1;
        std::fs::write(&bad, &flipped).unwrap();
        let e = restore(&bad, &config, &key).unwrap_err();
        assert!(e.to_string().contains("damaged"), "{e}");
        unchanged();

        // Cut at a chunk boundary: every chunk that's there is fine, but the last is missing.
        let head_len = 12 + u32::from_le_bytes(good[8..12].try_into().unwrap()) as usize;
        let first_chunk = 4 + u32::from_le_bytes(good[head_len..head_len + 4].try_into().unwrap()) as usize;
        std::fs::write(&bad, &good[..head_len + first_chunk]).unwrap();
        let e = restore(&bad, &config, &key).unwrap_err();
        assert!(e.to_string().contains("cut short"), "{e}");
        unchanged();

        let mut longer = good.clone();
        longer.extend_from_slice(b"more");
        std::fs::write(&bad, &longer).unwrap();
        assert!(restore(&bad, &config, &key).is_err());
        unchanged();

        let held = dir_lock::acquire(&config).unwrap();
        let e = restore(&out, &config, &key).unwrap_err();
        assert!(e.to_string().contains("stop it first"), "{e}");
        drop(held);
        unchanged();
        restore(&out, &config, &key).unwrap();
    }

    /// A backup made by hand from `files` (name, contents).
    fn crafted(out: &Path, key: &BackupKey, files: &[(&str, &[u8])]) {
        let mut plain = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut plain);
            let o = zip::write::SimpleFileOptions::default();
            for (name, body) in files {
                zip.start_file(*name, o).unwrap();
                zip.write_all(body).unwrap();
            }
            zip.finish().unwrap();
        }
        plain.rewind().unwrap();
        let header = Header {
            format: FORMAT,
            created: Utc::now(),
            runewatt: "test".into(),
            key_id: key.id(),
            history: false,
            files: files.len(),
            bytes: files.iter().map(|(_, b)| b.len() as u64).sum(),
            nonce: hex::encode([7u8; NONCE_PREFIX]),
        };
        let mut f = File::create(out).unwrap();
        encrypt(&mut plain, &mut f, key, &header).unwrap();
    }

    /// A backup that has programs in it (a downloaded release, compiled plugins and the key
    /// their cache checks them with) restores everything else and none of those.
    #[test]
    fn programs_in_a_backup_are_never_restored() {
        let tmp = tempfile::tempdir().unwrap();
        let key = BackupKey::generate();
        let out = tmp.path().join("old.rwbackup");
        crafted(
            &out,
            &key,
            &[
                (".storage/core.config", b"{}"),
                ("updates/9.9.9/runewatt-server", b"a program"),
                ("plugins/compiled/key", b"0123456789abcdef0123456789abcdef"),
                ("plugins/compiled/0123-4567.cwasm", b"machine code"),
                ("plugins/store/demo/1.0.0/plugin.wasm", b"\0asm"),
            ],
        );
        let config = tmp.path().join("config");
        restore(&out, &config, &key).unwrap();
        assert!(config.join(".storage/core.config").exists());
        assert!(config.join("plugins/store/demo/1.0.0/plugin.wasm").exists());
        assert!(!config.join(crate::self_update::UPDATES_DIR).exists());
        assert!(!config.join("plugins").join(crate::plugins::COMPILED_DIR).exists());
    }

    /// A backup whose zip names a file outside the directory restores nothing.
    #[test]
    fn a_file_outside_the_directory_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let key = BackupKey::generate();
        let out = tmp.path().join("evil.rwbackup");
        crafted(&out, &key, &[(".storage/core.config", b"{}"), ("../escaped.txt", b"x")]);
        let e = restore(&out, &tmp.path().join("deep").join("config"), &key).unwrap_err();
        assert!(e.to_string().contains("outside its directory"), "{e}");
        assert!(!tmp.path().join("deep").join("escaped.txt").exists());
        assert!(!tmp.path().join("deep").join("config").exists());
    }

    /// From the web app: the backup is unpacked inside the config directory while the server
    /// runs, and swapped in at the next start without moving the directory itself (a Docker
    /// mount can't be moved). The key, the backups folder and history the backup lacks stay.
    #[test]
    fn a_staged_restore_goes_in_at_the_next_start() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config");
        house(&config);
        write(&config, "nas/backups/README", "kept");
        let (key, _) = load_or_create_key(&config).unwrap();
        let out = config.join("nas/backups").join(file_name(Utc::now()));
        create(&config, &out, &key, &Options::default()).unwrap();

        // The house changes after the backup.
        write(&config, ".storage/core.config", r#"{"data": {"location_name": "Changed"}}"#);
        write(&config, ".storage/new.thing", "made later");
        write(&config, "history.db", "newer history");

        assert!(staged(&config).is_none());
        assert!(apply_staged(&config).unwrap().is_none(), "nothing waiting");
        let lock = dir_lock::acquire(&config).unwrap();
        let h = stage(&out, &config, &key, vec!["nas".into()]).unwrap();
        assert_eq!(staged(&config).unwrap(), h);
        // Staging changes nothing yet, and a backup made meanwhile leaves the restore out.
        assert!(config.join(".storage/new.thing").exists());
        let again = tmp.path().join("again.rwbackup");
        let h2 = create(&config, &again, &key, &Options::default()).unwrap();
        assert_eq!(h2.files, h.files + 1, "only .storage/new.thing is new");

        let a = apply_staged(&config).unwrap().unwrap();
        assert_eq!(a.header, h);
        assert!(a.previous.starts_with(&config));
        assert_eq!(
            std::fs::read_to_string(config.join(".storage/core.config")).unwrap(),
            r#"{"data": {"location_name": "Home"}}"#
        );
        assert!(!config.join(".storage/new.thing").exists());
        assert!(a.previous.join(".storage/new.thing").exists());
        assert_eq!(std::fs::read_to_string(config.join("history.db")).unwrap(), "newer history");
        assert_eq!(load_or_create_key(&config).unwrap(), (key, false));
        assert!(out.exists(), "the backups folder stays");
        assert!(!config.join(STAGED_DIR).exists());
        assert!(staged(&config).is_none());
        drop(lock);
    }

    /// A wrong key or a damaged backup stages nothing.
    #[test]
    fn a_bad_backup_is_never_staged() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config");
        house(&config);
        let (key, _) = load_or_create_key(&config).unwrap();
        let out = tmp.path().join("b.rwbackup");
        create(&config, &out, &key, &Options::default()).unwrap();
        assert!(stage(&out, &config, &BackupKey::generate(), vec![]).is_err());
        let mut bytes = std::fs::read(&out).unwrap();
        let n = bytes.len();
        bytes.truncate(n - 10);
        std::fs::write(&out, bytes).unwrap();
        assert!(stage(&out, &config, &key, vec![]).is_err());
        assert!(staged(&config).is_none());
        let leftovers: Vec<_> = std::fs::read_dir(&config)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".restore"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}
