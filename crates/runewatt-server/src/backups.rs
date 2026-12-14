//! Backups the server makes itself: on a schedule, and from the web app (`runewatt/backups/*`,
//! a download route). The archive format and restoring are in `backup.rs`; docs/backups.md.
//!
//! A scheduled backup is due when there's no backup in the folder made since the most recent
//! scheduled time (every day, or every Sunday, at an hour in the home's time zone). So a server
//! that was off at that hour makes the backup when it next runs, and restarts don't make extra
//! ones. After each backup the oldest beyond [`BackupOptions::keep`] are deleted, never before:
//! a backup that fails leaves the old ones alone. A failed scheduled backup is tried again an
//! hour later, and the last result is shown in Settings.
//!
//! The backup key is shown once through the web app (to an admin), then only on the server
//! (`runewatt backup key`): a leaked admin token shouldn't be enough to download a backup and
//! read the secrets in it.
//!
//! Restoring from the web app (`runewatt/backups/restore`) takes the backup key too, typed in,
//! even for a backup this server made: a leaked admin token alone can't roll the house back to
//! an older one (with its older accounts and tokens). A backup this server didn't make
//! ([`MADE_FILE`]: uploaded, or fetched from off-site) takes a code as well, whatever its key,
//! which Runewatt writes only to its own log ([`Confirm`]): otherwise an admin token could
//! upload a house of its own making, with accounts it knows and radio-program code, and restore
//! it (v0.4 review). The backup is unpacked and checked while
//! the server runs ([`backup::stage`]), then the server restarts and swaps it in before loading
//! anything ([`backup::apply_staged`]). A backup made elsewhere is uploaded first
//! (`POST /api/runewatt/backups`).
//!
//! After each backup a copy can go off the machine (offsite.rs): checked every minute, so a copy
//! that failed is tried again an hour later, and a new destination gets the newest backup at once.

use crate::backup::{self, BackupKey, Header};
use crate::offsite::{Offsite, OffsiteOptions};
use crate::settings::Settings;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Datelike, Duration as Cd, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use futures::FutureExt;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_core::Runewatt;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

/// How long a restore code from the log works.
const CONFIRM_LIFE: Duration = Duration::from_secs(15 * 60);

/// A code for restoring a backup made with another key, written only to the server's log.
struct Confirm {
    name: String,
    key_id: String,
    code: String,
    until: std::time::Instant,
}

/// A restore refused for want of the code in the log: a backup made with another key.
#[derive(Debug)]
pub struct NeedsCode;

impl std::fmt::Display for NeedsCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "this backup wasn't made by this server (it was uploaded, or fetched from off-site storage). To restore it              here, type the code Runewatt just wrote to its log (docker logs, or journalctl -u runewatt), which is on              the server, out of reach of an access token",
        )
    }
}

impl std::error::Error for NeedsCode {}

/// Marks that the backup key was shown through the web app.
pub const KEY_SHOWN_FILE: &str = "backup.key.shown";
/// The backups this server made (their headers' nonces and their files' SHA-256, one per line,
/// newest last): only they restore without a code from the log. Not in backups, and kept across
/// a restore. Lines with a nonce alone come from before the digest was kept, and count only
/// for a backup made with this house's key.
pub const MADE_FILE: &str = "backups.made";
/// How many [`MADE_FILE`] remembers.
const MADE_KEPT: usize = 1000;
/// How long after starting the first scheduled check happens.
pub const FIRST_CHECK: Duration = Duration::from_secs(120);
/// How often the schedule is checked.
const CHECK_EVERY: Duration = Duration::from_secs(60);
/// How long after a failed scheduled backup it's tried again.
const RETRY_AFTER: Cd = Cd::hours(1);

/// When backups are made, how many are kept, and where (Settings, Backups).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupOptions {
    /// `off`, `daily` or `weekly` (Sundays).
    pub every: String,
    /// Hour of the day, in the home's time zone.
    pub hour: u32,
    /// The newest this many backups in the folder are kept.
    pub keep: u32,
    /// With history and automation runs.
    pub history: bool,
    /// Where backups go; empty is `backups/` in the config directory, a relative path is
    /// inside it.
    pub folder: String,
    /// Where copies go off the machine.
    pub offsite: OffsiteOptions,
}

impl Default for BackupOptions {
    fn default() -> Self {
        Self {
            every: "daily".into(),
            hour: 3,
            keep: 7,
            history: false,
            folder: String::new(),
            offsite: OffsiteOptions::default(),
        }
    }
}

/// One backup in the folder.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    /// Its header, unless it can't be read (then `error` says why).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runewatt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    pub history: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The last off-site copy, or try.
#[derive(Debug, Clone, Serialize)]
pub struct CopyRun {
    pub at: DateTime<Utc>,
    /// The backup that's there now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The last backup the server made, or tried to.
#[derive(Debug, Clone, Serialize)]
pub struct LastRun {
    pub at: DateTime<Utc>,
    pub scheduled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub struct Backups {
    config_dir: PathBuf,
    settings: Arc<Settings>,
    runewatt: Runewatt,
    last: Mutex<Option<LastRun>>,
    /// One backup at a time.
    busy: tokio::sync::Mutex<()>,
    /// The server is stopping: no new backups.
    stopping: std::sync::atomic::AtomicBool,
    /// Notified to restart the server (a restore is waiting).
    restart: tokio::sync::Notify,
    /// The last off-site copy, and the settings it went with.
    copied: Mutex<Option<(CopyRun, OffsiteOptions)>>,
    /// One off-site copy at a time.
    copying: tokio::sync::Mutex<()>,
    /// The code in the log for restoring a backup made with another key.
    confirm: Mutex<Option<Confirm>>,
    /// The plugin system, for plugins that keep off-site copies (set once it's up).
    plugins: std::sync::OnceLock<Arc<crate::plugins::PluginSystem>>,
}

/// How long shutdown waits for a backup being made to finish.
pub const SHUTDOWN_WAIT: Duration = Duration::from_secs(120);

/// A backup's temporary file older than this was left by a server that stopped mid-backup.
const STALE_TEMP: Duration = Duration::from_secs(24 * 3600);

/// Whether `name` is a backup file name this server makes (so listing, downloading and deleting
/// never reach anything else).
pub fn is_backup_name(name: &str) -> bool {
    backup_time(name).is_some()
}

/// When the backup named `name` was made, from its name.
fn backup_time(name: &str) -> Option<DateTime<Utc>> {
    let stamp = name.strip_prefix("runewatt-")?.strip_suffix(&format!(".{}", backup::EXTENSION))?;
    let t = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S").ok()?;
    Some(Utc.from_utc_datetime(&t))
}

/// The most recent scheduled time at or before `now`, or `None` when backups are off.
pub fn last_slot(o: &BackupOptions, now: DateTime<Utc>, tz: &Tz) -> Option<DateTime<Utc>> {
    let weekly = match o.every.as_str() {
        "daily" => false,
        "weekly" => true,
        _ => return None,
    };
    let at = NaiveTime::from_hms_opt(o.hour.min(23), 0, 0)?;
    let today = now.with_timezone(tz).date_naive();
    (0..=8).map(|back| today - Cd::days(back)).find_map(|day: NaiveDate| {
        if weekly && day.weekday() != Weekday::Sun {
            return None;
        }
        let t = local(tz, day, at)?;
        (t <= now).then_some(t)
    })
}

/// The next scheduled time after `now`.
pub fn next_slot(o: &BackupOptions, now: DateTime<Utc>, tz: &Tz) -> Option<DateTime<Utc>> {
    let weekly = match o.every.as_str() {
        "daily" => false,
        "weekly" => true,
        _ => return None,
    };
    let at = NaiveTime::from_hms_opt(o.hour.min(23), 0, 0)?;
    let today = now.with_timezone(tz).date_naive();
    (0..=8).map(|ahead| today + Cd::days(ahead)).find_map(|day: NaiveDate| {
        if weekly && day.weekday() != Weekday::Sun {
            return None;
        }
        let t = local(tz, day, at)?;
        (t > now).then_some(t)
    })
}

/// `day` at `t` in `tz`; an hour skipped by a clock change counts as the hour after it.
fn local(tz: &Tz, day: NaiveDate, t: NaiveTime) -> Option<DateTime<Utc>> {
    let n = day.and_time(t);
    tz.from_local_datetime(&n)
        .earliest()
        .or_else(|| tz.from_local_datetime(&(n + Cd::hours(1))).earliest())
        .map(|t| t.with_timezone(&Utc))
}

impl Backups {
    pub fn new(config_dir: &Path, settings: Arc<Settings>, runewatt: Runewatt) -> Arc<Self> {
        Arc::new(Self {
            config_dir: config_dir.to_path_buf(),
            settings,
            runewatt,
            last: Mutex::new(None),
            busy: tokio::sync::Mutex::new(()),
            stopping: std::sync::atomic::AtomicBool::new(false),
            restart: tokio::sync::Notify::new(),
            copied: Mutex::new(None),
            copying: tokio::sync::Mutex::new(()),
            confirm: Mutex::new(None),
            plugins: std::sync::OnceLock::new(),
        })
    }

    /// Let off-site copies go to plugins that keep backups (`runewatt:backup`).
    pub fn set_plugins(&self, plugins: Arc<crate::plugins::PluginSystem>) {
        let _ = self.plugins.set(plugins);
    }

    /// Where off-site copies go, as the settings say now.
    fn offsite(&self, o: &OffsiteOptions) -> Result<Option<Offsite>> {
        Offsite::from_options(o, self.plugins.get())
    }

    /// Resolves when a restore is waiting and the server should restart to put it in place.
    pub async fn restart_requested(&self) {
        self.restart.notified().await;
    }

    /// Top-level names in the config directory that a restore leaves alone: the backups
    /// folder, when it's inside the config directory.
    fn keep(&self) -> Vec<String> {
        let folder = self.folder();
        let Ok(rel) = folder.strip_prefix(&self.config_dir) else { return Vec::new() };
        rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).into_iter().collect()
    }

    /// Get the backup `name` ready to replace this house at the next start, opened with `key`
    /// (typed in: see the module docs), and ask for that restart. Nothing changes if the key
    /// is wrong or the backup is damaged. A backup made with a key other than this house's
    /// also needs `code`, from the log: without it, one is written there.
    pub async fn restore(&self, name: &str, key: &str, code: Option<&str>) -> Result<Header> {
        let path = self.path_of(name).ok_or_else(|| anyhow!("there's no backup called {name:?}"))?;
        let key = BackupKey::parse(key)?;
        let header = backup::read_header(&path)?;
        if header.key_id != key.id() {
            bail!("that key doesn't open this backup: it needs the key {}", header.key_id);
        }
        // Not only another key: the house's own key can be asked for once through the web app,
        // so a backup this server didn't make takes the code whatever key it's made with
        // (v0.4 review).
        let made = {
            let (dir, path, header) = (self.config_dir.clone(), path.clone(), header.clone());
            tokio::task::spawn_blocking(move || Self::made(&dir, &path, &header))
                .await
                .map_err(|e| anyhow!("the restore stopped: {e}"))?
        };
        if !made && !self.confirmed(name, &header.key_id, code) {
            return Err(NeedsCode.into());
        }
        let _busy = self.busy.lock().await;
        if self.stopping.load(std::sync::atomic::Ordering::SeqCst) {
            bail!("Runewatt is stopping; restore once it's running again");
        }
        let (dir, keep) = (self.config_dir.clone(), self.keep());
        let header = tokio::task::spawn_blocking(move || backup::stage(&path, &dir, &key, keep))
            .await
            .map_err(|e| anyhow!("the restore stopped: {e}"))??;
        tracing::warn!(name, "a backup is ready to restore; restarting to put it in place");
        Ok(header)
    }

    /// Whether this server made the backup file `path`, with `header` ([`MADE_FILE`]). The
    /// nonce alone isn't enough: anyone can put a copied one in a header of their own.
    fn made(config_dir: &Path, path: &Path, header: &Header) -> bool {
        let Ok(made) = std::fs::read_to_string(config_dir.join(MADE_FILE)) else { return false };
        let mut digest = None;
        for line in made.lines() {
            match line.split_once(' ') {
                Some((nonce, sha)) if nonce == header.nonce() => {
                    let digest = digest.get_or_insert_with(|| backup::file_digest(path).ok());
                    if digest.as_deref() == Some(sha) {
                        return true;
                    }
                }
                None if line == header.nonce()
                    && Self::own_key_id_in(config_dir).as_deref() == Some(header.key_id.as_str()) =>
                {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// Note that this server made the backup with `header`, whose file has SHA-256 `digest`.
    fn remember_made(config_dir: &Path, header: &Header, digest: &str) -> Result<()> {
        let path = config_dir.join(MADE_FILE);
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let mut lines: Vec<String> = old.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect();
        lines.push(format!("{} {digest}", header.nonce()));
        let from = lines.len().saturating_sub(MADE_KEPT);
        runewatt_core::storage::write_atomic(
            &path,
            format!(
                "{}
",
                lines[from..].join(
                    "
"
                )
            )
            .as_bytes(),
        )
        .with_context(|| format!("saving {}", path.display()))
    }

    /// Once, on the first start with [`MADE_FILE`]: the backups already here made with this
    /// house's key count as made here.
    pub fn adopt_made(&self) {
        let path = self.config_dir.join(MADE_FILE);
        if path.exists() {
            return;
        }
        let own = self.own_key_id();
        let Ok(rd) = std::fs::read_dir(self.folder()) else {
            let _ = runewatt_core::storage::write_atomic(&path, b"");
            return;
        };
        let mut nonces = Vec::new();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if is_backup_name(&name)
                && let Ok(h) = backup::read_header(&e.path())
                && own.as_deref() == Some(h.key_id.as_str())
                && let Ok(digest) = backup::file_digest(&e.path())
            {
                nonces.push(format!("{} {digest}", h.nonce()));
            }
        }
        let body = nonces
            .iter()
            .map(|n| {
                format!(
                    "{n}
"
                )
            })
            .collect::<String>();
        if let Err(e) = runewatt_core::storage::write_atomic(&path, body.as_bytes()) {
            tracing::warn!("saving {}: {e}", path.display());
        }
    }

    /// This house's backup key's id, if it has one.
    fn own_key_id(&self) -> Option<String> {
        Self::own_key_id_in(&self.config_dir)
    }

    fn own_key_id_in(config_dir: &Path) -> Option<String> {
        let s = std::fs::read_to_string(config_dir.join(backup::KEY_FILE)).ok()?;
        BackupKey::parse(&s).ok().map(|k| k.id())
    }

    /// Whether `code` is the one in the log for restoring `name` (made with `key_id`). Without
    /// it, or with a wrong one, a new code is written to the log, and the old one stops working.
    fn confirmed(&self, name: &str, key_id: &str, code: Option<&str>) -> bool {
        let mut pending = self.confirm.lock();
        let now = std::time::Instant::now();
        if let (Some(c), Some(code)) = (pending.as_ref(), code) {
            let typed: String =
                code.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase();
            // A wrong code makes a new one, so guessing gets nowhere.
            if c.name == name && c.key_id == key_id && c.until > now && typed == c.code {
                *pending = None;
                return true;
            }
        }
        const LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        let code: String = {
            use rand::Rng;
            let mut rng = rand::rngs::OsRng;
            (0..8).map(|_| char::from(LETTERS[rng.gen_range(0..LETTERS.len())])).collect()
        };
        // Only on the console: the code proves access to the server itself, so Settings › Logs
        // (an access token's view) never has it.
        tracing::warn!(
            target: crate::server_log::SHELL_ONLY,
            backup = name,
            key = key_id,
            "Someone asked to restore a backup made with another backup key, which replaces this house with it. If it \
             was you, type this code on the Backups page within 15 minutes: {}-{}",
            &code[..4],
            &code[4..]
        );
        *pending = Some(Confirm { name: name.to_owned(), key_id: key_id.to_owned(), code, until: now + CONFIRM_LIFE });
        false
    }

    /// The code last written to the log, for tests (they can't read the log).
    #[doc(hidden)]
    pub fn logged_code(&self) -> Option<String> {
        self.confirm.lock().as_ref().map(|c| c.code.clone())
    }

    /// Restart now (after a restore is staged), once the reply has had a moment to go out.
    pub fn request_restart(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            me.restart.notify_one();
        });
    }

    /// Keep an uploaded backup (`tmp`, a file in the backups folder) under its own name.
    /// Answers its name and header; one already there under that name is kept, not replaced.
    fn adopt_upload(&self, tmp: tempfile::NamedTempFile) -> Result<(String, Header)> {
        let header = backup::read_header(tmp.path()).context("that isn't a Runewatt backup")?;
        let name = backup::file_name(header.created);
        let to = self.folder().join(&name);
        if to.exists() {
            if backup::read_header(&to).ok().as_ref() == Some(&header) {
                return Ok((name, header)); // the same backup, uploaded again
            }
            bail!("there's already a different backup called {name}");
        }
        tmp.persist_noclobber(&to).map_err(|e| e.error).with_context(|| format!("saving {}", to.display()))?;
        Ok((name, header))
    }

    /// For shutdown: refuse new backups and wait (up to `wait`) for one being made to finish.
    /// Returns false if it didn't finish in time; its file is then left unfinished under a
    /// temporary name, never as a backup.
    pub async fn stop(&self, wait: Duration) -> bool {
        self.stopping.store(true, std::sync::atomic::Ordering::SeqCst);
        match tokio::time::timeout(wait, self.busy.lock()).await {
            Ok(_) => true,
            Err(_) => {
                tracing::warn!("a backup was still being made after {}s; stopping without it", wait.as_secs());
                false
            }
        }
    }

    /// Remove temporary files that a server stopped mid-backup left in the backups folder
    /// (only old ones, in case another server shares the folder).
    pub fn sweep(&self) {
        let Ok(rd) = std::fs::read_dir(self.folder()) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok());
            if name.starts_with(".tmp") && e.path().is_file() && old.is_some_and(|age| age > STALE_TEMP) {
                match std::fs::remove_file(e.path()) {
                    Ok(()) => tracing::info!(name, "removed an unfinished backup"),
                    Err(err) => tracing::warn!(name, "couldn't remove an unfinished backup: {err}"),
                }
            }
        }
    }

    fn options(&self) -> BackupOptions {
        self.settings.effective().backups
    }

    fn tz(&self) -> Tz {
        self.runewatt.config.read().time_zone.parse().unwrap_or(Tz::UTC)
    }

    /// Where backups go.
    pub fn folder(&self) -> PathBuf {
        let f = self.options().folder;
        let f = f.trim();
        if f.is_empty() {
            return self.config_dir.join(backup::BACKUP_DIR);
        }
        let p = PathBuf::from(f);
        if p.is_relative() { self.config_dir.join(p) } else { p }
    }

    /// The backups in the folder, newest first.
    pub fn list(&self) -> Vec<Entry> {
        let dir = self.folder();
        let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
        let mut out: Vec<Entry> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                if !is_backup_name(&name) {
                    return None;
                }
                let size = e.metadata().ok()?.len();
                Some(match backup::read_header(&e.path()) {
                    Ok(h) => Entry {
                        name,
                        size,
                        created: Some(h.created),
                        runewatt: Some(h.runewatt),
                        key_id: Some(h.key_id),
                        history: h.history,
                        error: None,
                    },
                    Err(err) => Entry {
                        name,
                        size,
                        created: None,
                        runewatt: None,
                        key_id: None,
                        history: false,
                        error: Some(format!("{err:#}")),
                    },
                })
            })
            .collect();
        out.sort_by(|a, b| b.name.cmp(&a.name));
        out
    }

    /// The path of the backup `name`, if it's one.
    pub fn path_of(&self, name: &str) -> Option<PathBuf> {
        is_backup_name(name).then(|| self.folder().join(name)).filter(|p| p.is_file())
    }

    /// Make a backup now. The oldest beyond the number to keep are deleted afterwards.
    pub async fn create(&self, history: bool, scheduled: bool) -> Result<(String, Header)> {
        let _busy = self.busy.lock().await;
        if self.stopping.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(anyhow!("Runewatt is stopping; make the backup once it's running again"));
        }
        let dir = self.config_dir.clone();
        let folder = self.folder();
        let keep = self.options().keep.max(1) as usize;
        let result = tokio::task::spawn_blocking(move || -> Result<(String, Header)> {
            let (key, _) = backup::load_or_create_key(&dir)?;
            // Never two backups with one name (two in the same second): wait for the next.
            let mut now = Utc::now();
            let mut name = backup::file_name(now);
            while folder.join(&name).exists() {
                std::thread::sleep(Duration::from_millis(200));
                now = Utc::now();
                name = backup::file_name(now);
            }
            let (header, digest) = backup::create_with_digest(
                &dir,
                &folder.join(&name),
                &key,
                &backup::Options { history, created: Some(now) },
            )?;
            Self::remember_made(&dir, &header, &digest)?;
            prune(&folder, keep);
            Ok((name, header))
        })
        .await
        .map_err(|e| anyhow!("the backup stopped: {e}"))
        .and_then(|r| r);
        let mut last = LastRun { at: Utc::now(), scheduled, name: None, error: None };
        match &result {
            Ok((name, _)) => {
                tracing::info!(name, scheduled, "backup made");
                last.name = Some(name.clone());
            }
            Err(e) => {
                tracing::error!(scheduled, "backup failed: {e:#}");
                last.error = Some(format!("{e:#}"));
            }
        }
        *self.last.lock() = Some(last);
        result
    }

    /// Delete the backup `name`.
    pub fn delete(&self, name: &str) -> Result<()> {
        let p = self.path_of(name).ok_or_else(|| anyhow!("there's no backup called {name:?}"))?;
        std::fs::remove_file(&p).with_context(|| format!("deleting {}", p.display()))
    }

    /// The time of the scheduled backup that's due now, if one is.
    pub fn due(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let slot = last_slot(&self.options(), now, &self.tz())?;
        if self.list().iter().filter_map(|e| backup_time(&e.name)).any(|t| t >= slot) {
            return None;
        }
        // A failed attempt since then: try again an hour after it.
        if let Some(l) = &*self.last.lock()
            && l.error.is_some()
            && l.scheduled
            && l.at >= slot
            && now - l.at < RETRY_AFTER
        {
            return None;
        }
        Some(slot)
    }

    /// Make the scheduled backup if it's due. `true` when one was made.
    pub async fn run_due(&self, now: DateTime<Utc>) -> bool {
        if self.due(now).is_none() {
            return false;
        }
        self.create(self.options().history, true).await.is_ok()
    }

    /// Check the schedule every minute, the first time `first` after starting.
    pub fn spawn(self: &Arc<Self>, first: Duration) -> JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(first).await;
            loop {
                me.run_due(Utc::now()).await;
                if me.offsite_due(Utc::now()) {
                    let _ = me.copy_offsite().await;
                }
                tokio::time::sleep(CHECK_EVERY).await;
            }
        })
    }

    /// Whether the newest backup should be copied off-site now: it hasn't been, or the
    /// destination changed, or the last try failed over an hour ago.
    pub fn offsite_due(&self, now: DateTime<Utc>) -> bool {
        let o = self.options().offsite;
        if matches!(o.kind.trim(), "" | "off") {
            return false;
        }
        let Some(newest) = self.list().into_iter().find(|e| e.error.is_none()) else { return false };
        match &*self.copied.lock() {
            Some((_, was)) if *was != o => true,
            Some((c, _)) if c.error.is_some() => now - c.at >= RETRY_AFTER,
            Some((c, _)) => c.name.as_deref() != Some(newest.name.as_str()),
            None => true,
        }
    }

    /// Copy the newest backup off-site if it isn't there yet, then delete the oldest there
    /// beyond what's kept. The name of the newest backup there, or `None` when copies are off.
    pub async fn copy_offsite(&self) -> Result<Option<String>> {
        let _one = self.copying.lock().await;
        let o = self.options().offsite;
        let result = async {
            let Some(off) = self.offsite(&o)? else { return Ok(None) };
            let newest = self
                .list()
                .into_iter()
                .find(|e| e.error.is_none())
                .ok_or_else(|| anyhow!("there's no backup to copy yet"))?;
            let mut there = off.list().await?;
            if !there.contains(&newest.name) {
                off.put(&newest.name, &self.folder().join(&newest.name)).await?;
                tracing::info!(name = %newest.name, "backup copied off-site");
                there.push(newest.name.clone());
                there.sort();
                there.reverse();
            }
            for old in there.iter().skip(off.keep) {
                off.delete(old).await.with_context(|| format!("deleting the old copy {old}"))?;
            }
            Ok(Some(newest.name))
        }
        .await;
        let mut run = CopyRun { at: Utc::now(), name: None, error: None };
        match &result {
            Ok(Some(name)) => run.name = Some(name.clone()),
            Ok(None) => return result,
            Err(e) => {
                tracing::warn!("the off-site copy failed: {e:#}");
                run.error = Some(format!("{e:#}"));
            }
        }
        *self.copied.lock() = Some((run, o));
        result
    }

    /// The backups off-site, newest first, and where they are.
    pub async fn offsite_list(&self) -> Result<(String, Vec<String>)> {
        let off = self.offsite(&self.options().offsite)?.ok_or_else(|| anyhow!("off-site copies are off"))?;
        Ok((off.place(), off.list().await?))
    }

    /// Bring an off-site copy back into the backup folder, to restore it.
    pub async fn fetch_offsite(self: &Arc<Self>, name: &str) -> Result<(String, Header)> {
        if !is_backup_name(name) {
            bail!("{name:?} isn't a backup's name");
        }
        let off = self.offsite(&self.options().offsite)?.ok_or_else(|| anyhow!("off-site copies are off"))?;
        let folder = self.folder();
        std::fs::create_dir_all(&folder).with_context(|| format!("making {}", folder.display()))?;
        // Starts with .tmp, so `sweep` clears one left by a download that was cut off.
        let tmp = tempfile::Builder::new().prefix(".tmp-upload-").tempfile_in(&folder)?;
        off.get(name, tokio::fs::File::from_std(tmp.reopen()?)).await?;
        let b = self.clone();
        tokio::task::spawn_blocking(move || b.adopt_upload(tmp))
            .await
            .map_err(|e| anyhow!("bringing it back stopped: {e}"))?
    }

    /// The off-site part of the Settings page: where copies go and how the last one went.
    fn offsite_view(&self) -> Value {
        let o = self.options().offsite;
        let (place, problem) = match self.offsite(&o) {
            Ok(Some(off)) => (Some(off.place()), None),
            Ok(None) => (None, None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let last = self.copied.lock().as_ref().filter(|(_, was)| *was == o).map(|(c, _)| c.clone());
        json!({"kind": o.kind, "place": place, "problem": problem, "keep": o.keep, "last": last})
    }

    /// Whether there's a key, which one, and whether it was shown through the web app.
    pub fn key_status(&self) -> Value {
        let key = std::fs::read_to_string(self.config_dir.join(backup::KEY_FILE))
            .ok()
            .and_then(|s| BackupKey::parse(&s).ok());
        json!({
            "saved": key.is_some(),
            "id": key.map(|k| k.id()),
            "shown": self.config_dir.join(KEY_SHOWN_FILE).exists(),
        })
    }

    /// The backup key, once (made now if there's none). Afterwards only `runewatt backup key`
    /// on the server shows it.
    pub fn reveal_key(&self) -> Result<BackupKey> {
        if self.config_dir.join(KEY_SHOWN_FILE).exists() {
            bail!("the backup key was already shown; on the server, `runewatt backup key` shows it again");
        }
        let (key, _) = backup::load_or_create_key(&self.config_dir)?;
        mark_key_shown(&self.config_dir)?;
        Ok(key)
    }

    /// Everything the Settings page shows.
    /// The last backup the server made, or tried to, since it started.
    pub fn last_run(&self) -> Option<LastRun> {
        self.last.lock().clone()
    }

    pub fn view(&self) -> Value {
        let o = self.options();
        let now = Utc::now();
        json!({
            "folder": self.folder().display().to_string(),
            "backups": self.list(),
            "key": self.key_status(),
            "next": next_slot(&o, now, &self.tz()),
            "due": self.due(now).is_some(),
            "last": *self.last.lock(),
            "offsite": self.offsite_view(),
        })
    }
}

/// Note that the backup key has been shown to the owner.
pub fn mark_key_shown(config_dir: &Path) -> Result<()> {
    std::fs::write(config_dir.join(KEY_SHOWN_FILE), b"")
        .with_context(|| format!("saving {}", config_dir.join(KEY_SHOWN_FILE).display()))
}

/// Delete the oldest backups in `folder` beyond the newest `keep`.
fn prune(folder: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(folder) else { return };
    let mut names: Vec<String> =
        rd.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| is_backup_name(n)).collect();
    names.sort_by(|a, b| b.cmp(a));
    for old in names.into_iter().skip(keep) {
        if let Err(e) = std::fs::remove_file(folder.join(&old)) {
            tracing::warn!("couldn't delete the old backup {old}: {e}");
        }
    }
}

// ---------------------------------------------------------------- API

pub struct BackupsExt(pub Arc<Backups>);

impl WsExtension for BackupsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let name = json!({"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}});
        vec![
            WsCommandSpec::new(
                "runewatt/backups/list",
                Need::Admin,
                "Backups in the backup folder, the schedule's next time and last result, and the backup key's id",
            ),
            WsCommandSpec::new(
                "runewatt/backups/create",
                Need::Admin,
                "Make a backup now (history: also history and automation runs)",
            )
            .params(json!({"type": "object", "properties": {"history": {"type": "boolean"}}})),
            WsCommandSpec::new("runewatt/backups/delete", Need::Admin, "Delete a backup").params(name.clone()),
            WsCommandSpec::new(
                "runewatt/backups/restore",
                Need::Admin,
                "Replace this house with a backup: checked now, put in place as Runewatt restarts. Needs the backup key, typed in",
            )
            .params(json!({"type": "object", "required": ["name", "key"], "properties": {
                "name": {"type": "string"}, "key": {"type": "string", "description": "The backup key that opens it"},
            }})),
            WsCommandSpec::new(
                "runewatt/backups/offsite/copy",
                Need::Admin,
                "Copy the newest backup off-site now, if it isn't there, and delete the oldest copies there beyond what's kept",
            ),
            WsCommandSpec::new("runewatt/backups/offsite/list", Need::Admin, "The backups off-site, newest first, and where they are"),
            WsCommandSpec::new(
                "runewatt/backups/offsite/fetch",
                Need::Admin,
                "Bring an off-site backup back into the backup folder, to restore it",
            )
            .params(name.clone()),
            WsCommandSpec::new(
                "runewatt/backups/key",
                Need::Admin,
                "Show the backup key, once; afterwards only `runewatt backup key` on the server shows it",
            ),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let b = self.0.clone();
        let fail = |e: anyhow::Error| WsError::new("unknown_error", format!("{e:#}"));
        Some(match ty {
            "runewatt/backups/list" => async move { Ok(b.view()) }.boxed(),
            "runewatt/backups/create" => async move {
                let history = req.msg.get("history").and_then(Value::as_bool).unwrap_or(false);
                let (name, header) = b.create(history, false).await.map_err(fail)?;
                Ok(json!({"name": name, "header": header}))
            }
            .boxed(),
            "runewatt/backups/delete" => async move {
                let name = req.str("name").ok_or_else(|| WsError::invalid("name is required"))?;
                b.path_of(name).ok_or_else(|| WsError::not_found(format!("there's no backup called {name:?}")))?;
                b.delete(name).map_err(fail)?;
                Ok(json!({}))
            }
            .boxed(),
            "runewatt/backups/restore" => async move {
                let name = req.str("name").ok_or_else(|| WsError::invalid("name is required"))?;
                let key = req.str("key").ok_or_else(|| WsError::invalid("key is required"))?;
                b.path_of(name).ok_or_else(|| WsError::not_found(format!("there's no backup called {name:?}")))?;
                let header = b.restore(name, key, req.str("code")).await.map_err(|e| {
                    if e.is::<NeedsCode>() {
                        WsError::new("needs_code", e.to_string())
                    } else {
                        WsError::invalid(format!("{e:#}"))
                    }
                })?;
                b.request_restart();
                Ok(json!({"header": header, "restarting": true}))
            }
            .boxed(),
            "runewatt/backups/offsite/copy" => async move {
                match b.copy_offsite().await.map_err(fail)? {
                    Some(name) => Ok(json!({"name": name})),
                    None => Err(WsError::invalid("off-site copies are off: choose where they go first")),
                }
            }
            .boxed(),
            "runewatt/backups/offsite/list" => async move {
                let (place, names) = b.offsite_list().await.map_err(fail)?;
                Ok(json!({"place": place, "backups": names}))
            }
            .boxed(),
            "runewatt/backups/offsite/fetch" => async move {
                let name = req.str("name").ok_or_else(|| WsError::invalid("name is required"))?;
                let (name, header) = b.fetch_offsite(name).await.map_err(fail)?;
                Ok(json!({"name": name, "header": header}))
            }
            .boxed(),
            "runewatt/backups/key" => async move {
                let key = b.reveal_key().map_err(|e| WsError::new("not_allowed", format!("{e:#}")))?;
                Ok(json!({"key": key.show(), "id": key.id()}))
            }
            .boxed(),
            _ => return None,
        })
    }
}

/// `GET /api/runewatt/backups/{name}`: download a backup. `POST /api/runewatt/backups`:
/// upload one (made by another Runewatt, to restore here).
pub fn routes(b: Arc<Backups>) -> Vec<RouteSpec> {
    use axum::extract::Path as UrlPath;
    use axum::http::{StatusCode, header};
    use axum::response::IntoResponse;
    use runewatt_api::Authed;
    let up = b.clone();
    vec![
        RouteSpec::post(
            "/api/runewatt/backups",
            "upload_backup",
            "backups",
            Need::Admin,
            "Upload a backup (a .rwbackup file, as the body) into the backup folder, to restore it",
            move || {
                let b = up.clone();
                axum::routing::post(move |Authed(_): Authed, body: axum::body::Body| {
                    let b = b.clone();
                    async move {
                        match upload(&b, body).await {
                            Ok((name, header)) => axum::Json(json!({"name": name, "header": header})).into_response(),
                            Err(e) => (StatusCode::BAD_REQUEST, axum::Json(json!({"message": format!("{e:#}")})))
                                .into_response(),
                        }
                    }
                })
                // Backups with history can be large; `upload` sets its own limit.
                .layer(axum::extract::DefaultBodyLimit::disable())
            },
        )
        .not_for_agents(),
        RouteSpec::get(
            "/api/runewatt/backups/{name}",
            "download_backup",
            "backups",
            Need::Admin,
            "Download a backup (encrypted; opening it needs the backup key)",
            move || {
                let b = b.clone();
                axum::routing::get(move |Authed(_): Authed, UrlPath(name): UrlPath<String>| {
                    let b = b.clone();
                    async move {
                        let Some(path) = b.path_of(&name) else {
                            return (StatusCode::NOT_FOUND, "no such backup").into_response();
                        };
                        let file = match tokio::fs::File::open(&path).await {
                            Ok(f) => f,
                            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
                        };
                        let len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
                        let body = axum::body::Body::from_stream(file_stream(file));
                        (
                            [
                                (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
                                (header::CONTENT_LENGTH, len.to_string()),
                                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
                                (header::CACHE_CONTROL, "no-store".to_owned()),
                            ],
                            body,
                        )
                            .into_response()
                    }
                })
            },
        )
        .path_param("name", "From runewatt/backups/list")
        .not_for_agents(),
    ]
}

/// The largest backup that can be uploaded.
pub(crate) const MAX_UPLOAD: u64 = 16 << 30;

async fn upload(b: &Arc<Backups>, body: axum::body::Body) -> Result<(String, Header)> {
    use futures::StreamExt;
    use std::io::Write;
    let folder = b.folder();
    std::fs::create_dir_all(&folder).with_context(|| format!("making {}", folder.display()))?;
    // Starts with .tmp, so `sweep` clears one left by an upload that was cut off.
    let tmp = tempfile::Builder::new().prefix(".tmp-upload-").tempfile_in(&folder)?;
    let mut out = std::io::BufWriter::new(tmp.reopen()?);
    let mut stream = body.into_data_stream();
    let mut total = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| anyhow!("the upload was cut off: {e}"))?;
        total += chunk.len() as u64;
        if total > MAX_UPLOAD {
            bail!("that file is larger than any backup ({} GiB at most)", MAX_UPLOAD >> 30);
        }
        out.write_all(&chunk)?;
    }
    out.flush()?;
    out.get_ref().sync_all()?;
    drop(out);
    let b = b.clone();
    tokio::task::spawn_blocking(move || b.adopt_upload(tmp)).await.map_err(|e| anyhow!("the upload stopped: {e}"))?
}

pub(crate) fn file_stream(file: tokio::fs::File) -> impl futures::Stream<Item = std::io::Result<bytes::Bytes>> {
    use tokio::io::AsyncReadExt;
    futures::stream::unfold(Some(file), |f| async move {
        let mut f = f?;
        let mut buf = vec![0u8; 64 * 1024];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok(bytes::Bytes::from(buf)), Some(f)))
            }
            Err(e) => Some((Err(e), None)),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(every: &str, hour: u32) -> BackupOptions {
        BackupOptions { every: every.into(), hour, ..Default::default() }
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn slots_follow_the_home_time_zone() {
        let tz: Tz = "Europe/Amsterdam".parse().unwrap();
        // 2026-11-28 is a Saturday; Amsterdam is UTC+1.
        let now = at("2026-11-28T10:00:00Z");
        assert_eq!(last_slot(&o("daily", 3), now, &tz), Some(at("2026-11-28T02:00:00Z")));
        assert_eq!(next_slot(&o("daily", 3), now, &tz), Some(at("2026-11-29T02:00:00Z")));
        assert_eq!(last_slot(&o("daily", 12), now, &tz), Some(at("2026-11-27T11:00:00Z")));
        assert_eq!(last_slot(&o("weekly", 3), now, &tz), Some(at("2026-11-22T02:00:00Z")));
        assert_eq!(next_slot(&o("weekly", 3), now, &tz), Some(at("2026-11-29T02:00:00Z")));
        assert_eq!(last_slot(&o("off", 3), now, &tz), None);
        assert_eq!(next_slot(&o("off", 3), now, &tz), None);
        // 02:00 doesn't exist on 2026-03-29 in Amsterdam: the backup is at 03:00 local.
        assert_eq!(last_slot(&o("daily", 2), at("2026-03-29T12:00:00Z"), &tz), Some(at("2026-03-29T01:00:00Z")));
    }

    #[test]
    fn only_backup_names_are_backups() {
        assert!(is_backup_name("runewatt-20261128-143000.rwbackup"));
        for n in [
            "../runewatt-20261128-143000.rwbackup",
            "runewatt-2026.rwbackup",
            "notes.txt",
            "runewatt-20261128-143000.zip",
        ] {
            assert!(!is_backup_name(n), "{n}");
        }
    }

    #[test]
    fn pruning_keeps_the_newest_and_nothing_else_is_touched() {
        let tmp = tempfile::tempdir().unwrap();
        for d in 20..=29 {
            std::fs::write(tmp.path().join(format!("runewatt-202611{d}-030000.rwbackup")), b"x").unwrap();
        }
        std::fs::write(tmp.path().join("notes.txt"), b"x").unwrap();
        prune(tmp.path(), 3);
        let mut left: Vec<String> =
            std::fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(
            left,
            [
                "notes.txt",
                "runewatt-20261127-030000.rwbackup",
                "runewatt-20261128-030000.rwbackup",
                "runewatt-20261129-030000.rwbackup"
            ]
        );
    }

    /// Only the very file this server made counts as made here: a header's nonce can be copied
    /// into a backup of anyone's making (v0.4 review M4).
    #[test]
    fn a_copied_nonce_doesnt_make_a_backup_ours() {
        let config = tempfile::tempdir().unwrap();
        std::fs::write(config.path().join("x.json"), b"{}").unwrap();
        let (house, _) = backup::load_or_create_key(config.path()).unwrap();
        let out = tempfile::tempdir().unwrap();
        let ours = out.path().join("ours.rwbackup");
        let (header, digest) =
            backup::create_with_digest(config.path(), &ours, &house, &backup::Options::default()).unwrap();
        assert_eq!(digest, backup::file_digest(&ours).unwrap());
        assert!(!Backups::made(config.path(), &ours, &header), "not noted yet");
        Backups::remember_made(config.path(), &header, &digest).unwrap();
        assert!(Backups::made(config.path(), &ours, &header));

        // The same header over other contents isn't ours.
        let forged = out.path().join("forged.rwbackup");
        let mut bytes = std::fs::read(&ours).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&forged, bytes).unwrap();
        assert_eq!(backup::read_header(&forged).unwrap(), header);
        assert!(!Backups::made(config.path(), &forged, &header));

        // A nonce noted before digests were kept counts only with this house's key.
        let other = BackupKey::generate();
        let theirs = out.path().join("theirs.rwbackup");
        let their_header = backup::create(config.path(), &theirs, &other, &backup::Options::default()).unwrap();
        let legacy = format!("{}\n{}\n", header.nonce(), their_header.nonce());
        std::fs::write(config.path().join(MADE_FILE), legacy).unwrap();
        assert!(Backups::made(config.path(), &ours, &header));
        assert!(!Backups::made(config.path(), &theirs, &their_header));
    }
}
