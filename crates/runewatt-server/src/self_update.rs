//! Runewatt updates itself, without a new image (docs/docker.md#updating).
//!
//! The network catalog, signed by Runewatt's own index key, names the newest release and an
//! update archive for each platform, with its sha256. When updates are on, the server downloads
//! the one for this machine, checks it against the catalog, and unpacks the server, the web app
//! and the bundled plugins into `updates/<version>` in the config folder. Then it restarts at
//! the hour set. Update now ([`Updater::install_now`]) does the same at once, whatever the setting.
//!
//! At every start, the program that was started (the image's, in Docker) looks there first, once
//! it is no longer root, and runs the newer server it finds in its place with the same
//! arguments. A release that hasn't stayed up for [`STAYS_UP`] after [`MAX_TRIES`] starts is set
//! aside, and the program that was started runs as itself, as it does when it is the newer one (a
//! new image). Turning updates off goes back to it at the next start, unless the release waiting
//! was installed with Update now.

use crate::settings::Settings;
use futures::FutureExt as _;
use runewatt_api::activity::ActivityLog;
use runewatt_api::ext::{WsCommandSpec, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Set for a server started from `updates/`: the folder it runs from.
const STAGED_ENV: &str = "RUNEWATT_STAGED_DIR";
/// Set for a server started from `updates/`: the program that started it, which a restart runs.
const LAUNCHER_ENV: &str = "RUNEWATT_LAUNCHER";
/// Starts a new release gets to stay up before it is set aside.
pub const MAX_TRIES: u32 = 3;
/// How long a new release has to stay up to count as working.
pub const STAYS_UP: Duration = Duration::from_secs(120);
/// How often the catalog's release is compared with this one, and the restart hour checked. Both
/// are local: the catalog itself is fetched once a day (`catalog_refresh_hours`) or on Check now.
const CHECK_EVERY: Duration = Duration::from_secs(10 * 60);
/// A download that failed is tried again after this.
const RETRY_AFTER: Duration = Duration::from_secs(60 * 60);
/// Downloads take as long as they take on a slow line; a stuck one gives up after this.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// The Updates settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateOptions {
    /// `off` or `nightly` (restart into a new release at `hour`). Update now installs one at once
    /// in either; `now`, which an older Runewatt saved for that, is read as `nightly`.
    pub mode: String,
    /// Hour of the day, in the home's time zone.
    pub hour: u32,
}

impl Default for UpdateOptions {
    fn default() -> Self {
        Self { mode: "off".into(), hour: 4 }
    }
}

/// `updates/state.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    /// The release waiting in `updates/<version>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<Version>,
    /// `sha256:` of its `runewatt-server`, checked before each start.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    sha256: String,
    /// Starts of it so far that haven't stayed up.
    #[serde(default)]
    tries: u32,
    /// It has stayed up once.
    #[serde(default)]
    good: bool,
    /// Installed with Update now: turning updates off keeps it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    by_hand: bool,
    /// Releases that didn't stay up. Never downloaded again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bad: Vec<Version>,
    /// The release just set aside, for the audit log to note once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    set_aside: Option<Version>,
}

impl State {
    fn forget(&mut self) {
        self.version = None;
        self.sha256.clear();
        self.tries = 0;
        self.good = false;
        self.by_hand = false;
    }

    fn put_aside(&mut self, v: Version) {
        if !self.bad.contains(&v) {
            self.bad.push(v.clone());
        }
        self.set_aside = Some(v);
        self.forget();
    }

    /// The release to start in place of `own`, counting this start against it. Clears a
    /// release `own` is as new as, and sets one aside that has used its starts.
    fn choose(&mut self, own: &Version) -> Option<Version> {
        let v = self.version.clone()?;
        if v <= *own || self.bad.contains(&v) || !takes(own, &v) {
            self.forget();
            return None;
        }
        if !self.good {
            if self.tries >= MAX_TRIES {
                self.put_aside(v);
                return None;
            }
            self.tries += 1;
        }
        Some(v)
    }
}

/// The folder in the config directory that holds downloaded releases. Backups leave it out:
/// a restore never brings back a program to run.
pub const UPDATES_DIR: &str = "updates";

fn updates_dir(config: &Path) -> PathBuf {
    config.join(UPDATES_DIR)
}

fn load(config: &Path) -> State {
    std::fs::read(updates_dir(config).join("state.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(config: &Path, st: &State) -> std::io::Result<()> {
    let dir = updates_dir(config);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join("state.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(st).map_err(std::io::Error::other)?)?;
    std::fs::rename(tmp, dir.join("state.json"))
}

/// Whether a server running `own` moves to `release`: a prerelease only when it is a
/// prerelease itself, so a stable install never moves onto a test build.
fn takes(own: &Version, release: &Version) -> bool {
    release.pre.is_empty() || !own.pre.is_empty()
}

/// This program's version.
pub fn own_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// The archive name for this machine; None where Runewatt doesn't update itself.
pub fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux-amd64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        _ => None,
    }
}

/// The folder this server runs from, when it is a release from `updates/`.
pub fn running_staged() -> Option<PathBuf> {
    std::env::var_os(STAGED_ENV).map(PathBuf::from)
}

fn file_digest(path: &Path) -> std::io::Result<String> {
    Ok(runewatt_pkg::sha256_digest(&std::fs::read(path)?))
}

/// At start, once no longer root: run the newer release waiting in `updates/` in place of this
/// program, if there is one. Returns when this program should go on as itself.
pub fn launch(config: &Path) {
    if running_staged().is_some() || platform().is_none() {
        return;
    }
    let mut st = load(config);
    let before = st.clone();
    let chosen = st.choose(&own_version());
    tidy(config, chosen.as_ref());
    let Some(v) = chosen else {
        if st != before
            && let Err(e) = save(config, &st)
        {
            tracing::warn!("updates: saving {}: {e}", updates_dir(config).display());
        }
        return;
    };
    let folder = updates_dir(config).join(v.to_string());
    let exe = folder.join("runewatt-server");
    let problem = match file_digest(&exe) {
        Ok(d) if d == st.sha256 => match save(config, &st) {
            // Without the count saved, a release that never stays up would be started forever.
            Err(e) => format!("can't count the start in {}: {e}", updates_dir(config).display()),
            Ok(()) => {
                tracing::info!("starting Runewatt {v} from {}", folder.display());
                exec(&exe, &folder).to_string()
            }
        },
        Ok(_) => "its server isn't the one that was downloaded".into(),
        Err(e) => format!("reading {}: {e}", exe.display()),
    };
    tracing::warn!("updates: can't start Runewatt {v}, running {} instead: {problem}", own_version());
    st.put_aside(v);
    let _ = save(config, &st);
}

/// Remove release folders other than `keep`, and unfinished downloads.
fn tidy(config: &Path, keep: Option<&Version>) {
    let keep = keep.map(Version::to_string);
    let Ok(entries) = std::fs::read_dir(updates_dir(config)) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.path().is_dir()
            && keep.as_deref() != Some(name.as_str())
            && let Err(err) = std::fs::remove_dir_all(e.path())
        {
            tracing::warn!("updates: removing {}: {err}", e.path().display());
        }
    }
}

#[cfg(unix)]
fn exec(exe: &Path, folder: &Path) -> std::io::Error {
    use std::os::unix::process::CommandExt as _;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1)).env(STAGED_ENV, folder);
    if let Ok(me) = std::env::current_exe() {
        cmd.env(LAUNCHER_ENV, me);
    }
    cmd.exec()
}

#[cfg(not(unix))]
fn exec(_exe: &Path, _folder: &Path) -> std::io::Error {
    std::io::Error::from(std::io::ErrorKind::Unsupported)
}

/// How to start this server again: the program first started, so it can pick a newer release.
pub fn restart_command() -> std::io::Result<std::process::Command> {
    let exe = match std::env::var_os(LAUNCHER_ENV) {
        Some(p) => PathBuf::from(p),
        None => std::env::current_exe()?,
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1)).env_remove(STAGED_ENV).env_remove(LAUNCHER_ENV);
    Ok(cmd)
}

/// Note that the release this server runs from stayed up, so it no longer counts starts.
pub fn mark_good(config: &Path) {
    let Some(folder) = running_staged() else { return };
    let mut st = load(config);
    if st.good || st.version.as_ref().map(Version::to_string).as_deref() != folder.file_name().and_then(|n| n.to_str())
    {
        return;
    }
    st.good = true;
    st.tries = 0;
    match save(config, &st) {
        Ok(()) => tracing::info!("Runewatt {} stayed up; it's kept", own_version()),
        Err(e) => tracing::warn!("updates: saving: {e}"),
    }
}

/// Unpack an update archive into `updates/<version>`. Only `runewatt-server`, `web/` and
/// `plugins/` under its one top folder are taken. Returns the server's digest.
fn unpack(archive: &[u8], updates: &Path, version: &Version) -> anyhow::Result<String> {
    use anyhow::{Context as _, bail};
    let partial = updates.join(format!("{version}.partial"));
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial).with_context(|| format!("creating {}", partial.display()))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let mut parts = path.components();
        if !matches!(parts.next(), Some(Component::Normal(_))) {
            bail!("{} is outside the archive's folder", path.display());
        }
        let rest = parts.as_path();
        if rest.as_os_str().is_empty() {
            continue;
        }
        if !rest.components().all(|c| matches!(c, Component::Normal(_))) {
            bail!("{} leaves the archive's folder", path.display());
        }
        let first = rest.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
        if !(rest == Path::new("runewatt-server") || matches!(first.as_deref(), Some("web" | "plugins"))) {
            continue;
        }
        let to = partial.join(rest);
        match entry.header().entry_type() {
            tar::EntryType::Directory => std::fs::create_dir_all(&to)?,
            tar::EntryType::Regular => {
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut f = std::fs::File::create(&to).with_context(|| format!("creating {}", to.display()))?;
                std::io::copy(&mut entry, &mut f)?;
            }
            other => bail!("{} is a {other:?}, not a file or folder", path.display()),
        }
    }
    let exe = partial.join("runewatt-server");
    if !exe.is_file() {
        bail!("the archive has no runewatt-server");
    }
    if !partial.join("web").join("index.html").is_file() {
        bail!("the archive has no web app");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))?;
    }
    let digest = file_digest(&exe)?;
    let done = updates.join(version.to_string());
    let _ = std::fs::remove_dir_all(&done);
    std::fs::rename(&partial, &done).with_context(|| format!("moving it to {}", done.display()))?;
    Ok(digest)
}

/// Checks for a newer release, downloads it and restarts into it, as the Updates settings say.
pub struct Updater {
    config: PathBuf,
    settings: Arc<Settings>,
    plugins: Option<Arc<crate::plugins::PluginSystem>>,
    activity: Arc<ActivityLog>,
    runewatt: runewatt_core::Runewatt,
    restart: tokio::sync::Notify,
    /// The last download that failed, and when: not tried again for [`RETRY_AFTER`].
    failed: parking_lot::Mutex<Option<(Version, Instant)>>,
    /// Held through a check, so Check now and the timer never download the same release twice.
    checking: tokio::sync::Mutex<()>,
}

impl Updater {
    pub fn new(
        config: PathBuf,
        settings: Arc<Settings>,
        plugins: Option<Arc<crate::plugins::PluginSystem>>,
        activity: Arc<ActivityLog>,
        runewatt: runewatt_core::Runewatt,
    ) -> Arc<Self> {
        Arc::new(Self {
            config,
            settings,
            plugins,
            activity,
            runewatt,
            restart: tokio::sync::Notify::new(),
            failed: parking_lot::Mutex::new(None),
            checking: tokio::sync::Mutex::new(()),
        })
    }

    /// Note a release the last start set aside, then check now and every [`CHECK_EVERY`].
    pub fn spawn(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let mut st = load(&self.config);
        if let Some(v) = st.set_aside.take() {
            self.activity
                .system("update_set_aside", json!({"version": v.to_string(), "running": own_version().to_string()}));
            if let Err(e) = save(&self.config, &st) {
                tracing::warn!("updates: saving: {e}");
            }
        }
        let me = self.clone();
        tokio::spawn(async move {
            // The catalog is fetched as plugins start; give it that long.
            tokio::time::sleep(Duration::from_secs(60)).await;
            loop {
                me.tick().await;
                tokio::time::sleep(CHECK_EVERY).await;
            }
        })
    }

    /// Resolves when a downloaded release should start: shut down and run [`restart_command`].
    pub async fn restart_requested(&self) {
        self.restart.notified().await;
    }

    /// Check now, for the Check now button: fetch the catalog, update official plugins as their
    /// setting says, then download a newer Runewatt as the Updates setting says. A download that
    /// failed lately is tried again.
    pub async fn check_now(&self) -> Value {
        if let Some(p) = &self.plugins {
            p.check_catalog().await;
        }
        *self.failed.lock() = None;
        self.tick().await;
        self.status()
    }

    /// What the Updates panel shows: this release, the newest one the catalog names, one
    /// downloaded and waiting for its restart, and when the catalog was last fetched.
    pub fn status(&self) -> Value {
        let opts = self.settings.effective().updates;
        let own = own_version();
        let st = load(&self.config);
        let newest = self.plugins.as_ref().and_then(|p| p.server_release()).map(|r| r.version);
        let catalog = self.plugins.as_ref().map(|p| p.catalog_status()).unwrap_or(Value::Null);
        let failed = self.failed.lock().as_ref().map(|(v, _)| v.to_string());
        json!({
            "running": own.to_string(),
            "supported": platform().is_some(),
            "mode": opts.mode,
            "hour": opts.hour,
            "newest": newest.as_ref().map(Version::to_string),
            "newer": newest.as_ref().is_some_and(|v| *v > own),
            "downloaded": st.version.filter(|v| *v > own).map(|v| v.to_string()),
            "download_failed": failed,
            "checked_at": catalog.get("last_attempt").cloned().unwrap_or(Value::Null),
            "problem": catalog.get("problem").cloned().unwrap_or(Value::Null),
            "plugins": self.plugins.as_ref().map_or(Value::Null, |p| p.plugin_check()),
        })
    }

    async fn tick(&self) {
        let _one = self.checking.lock().await;
        let opts = self.settings.effective().updates;
        let own = own_version();
        let mut st = load(&self.config);
        if opts.mode == "off" {
            // The program that was started runs at the next start; its folder goes then. A
            // release installed with Update now stays.
            if st.version.is_some() && !st.by_hand {
                st.forget();
                if let Err(e) = save(&self.config, &st) {
                    tracing::warn!("updates: saving: {e}");
                }
            }
            return;
        }
        let Some(platform) = platform() else { return };
        let offered = self.plugins.as_ref().and_then(|p| p.server_release());
        if let Some(release) = offered
            && let Some(archive) = release.archives.get(platform)
        {
            let newest = st.version.clone().filter(|v| *v > own).unwrap_or_else(|| own.clone());
            let failed_lately =
                self.failed.lock().as_ref().is_some_and(|(v, at)| *v == release.version && at.elapsed() < RETRY_AFTER);
            if release.version > newest
                && takes(&own, &release.version)
                && !st.bad.contains(&release.version)
                && !failed_lately
            {
                match self.download(&release.version, archive).await {
                    Ok(sha256) => {
                        st = load(&self.config);
                        st.version = Some(release.version.clone());
                        st.sha256 = sha256;
                        st.tries = 0;
                        st.good = false;
                        st.by_hand = false;
                        if let Err(e) = save(&self.config, &st) {
                            tracing::warn!("updates: saving: {e}");
                            return;
                        }
                        tracing::info!("downloaded Runewatt {}", release.version);
                        self.activity.system(
                            "update_downloaded",
                            json!({"version": release.version.to_string(), "previous": own.to_string()}),
                        );
                    }
                    Err(e) => {
                        tracing::warn!("updates: downloading Runewatt {}: {e:#}", release.version);
                        *self.failed.lock() = Some((release.version.clone(), Instant::now()));
                    }
                }
            }
        }
        let waiting = st.version.as_ref().is_some_and(|v| *v > own);
        if waiting && opts.mode == "nightly" && self.local_hour() == opts.hour {
            tracing::info!(
                "restarting into Runewatt {}",
                st.version.as_ref().map(Version::to_string).unwrap_or_default()
            );
            self.restart.notify_one();
        }
    }

    /// Update now: download the newest release the catalog names, if it isn't waiting already,
    /// and restart into it, whatever the Updates setting says. Returns the status, with the
    /// release it restarts into as `installing`; the restart follows a moment later, so the
    /// answer gets out first.
    pub async fn install_now(self: &Arc<Self>) -> anyhow::Result<Value> {
        use anyhow::{Context as _, bail};
        let Some(platform) = platform() else { bail!("Runewatt can only update itself on Linux") };
        let version = {
            let _one = self.checking.lock().await;
            let own = own_version();
            let mut st = load(&self.config);
            let waiting = st.version.clone().filter(|v| *v > own);
            let offered = self.plugins.as_ref().and_then(|p| p.server_release()).filter(|r| {
                r.version > own && takes(&own, &r.version) && waiting.as_ref().is_none_or(|w| r.version > *w)
            });
            let version = match offered {
                Some(release) if st.bad.contains(&release.version) => match waiting {
                    Some(v) => v,
                    None => {
                        bail!("Runewatt {} didn't stay up here before, so it isn't installed again", release.version)
                    }
                },
                Some(release) => {
                    let Some(archive) = release.archives.get(platform) else {
                        bail!("the catalog has no Runewatt {} for {platform}", release.version)
                    };
                    let sha256 = match self.download(&release.version, archive).await {
                        Ok(d) => d,
                        Err(e) => {
                            *self.failed.lock() = Some((release.version.clone(), Instant::now()));
                            return Err(e.context(format!("downloading Runewatt {}", release.version)));
                        }
                    };
                    *self.failed.lock() = None;
                    st = load(&self.config);
                    st.version = Some(release.version.clone());
                    st.sha256 = sha256;
                    st.tries = 0;
                    st.good = false;
                    tracing::info!("downloaded Runewatt {}", release.version);
                    self.activity.system(
                        "update_downloaded",
                        json!({"version": release.version.to_string(), "previous": own.to_string()}),
                    );
                    release.version
                }
                None => match waiting {
                    Some(v) => v,
                    None => bail!("Runewatt {own} is the newest release"),
                },
            };
            st.by_hand = true;
            save(&self.config, &st).with_context(|| format!("saving {}", updates_dir(&self.config).display()))?;
            version
        };
        tracing::info!("restarting into Runewatt {version}, as asked");
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            me.restart.notify_one();
        });
        let mut status = self.status();
        status["installing"] = json!(version.to_string());
        Ok(status)
    }

    fn local_hour(&self) -> u32 {
        use chrono::Timelike as _;
        let tz: chrono_tz::Tz = self.runewatt.config.read().time_zone.parse().unwrap_or(chrono_tz::Tz::UTC);
        chrono::Utc::now().with_timezone(&tz).hour()
    }

    async fn download(&self, version: &Version, archive: &runewatt_pkg::ServerArchive) -> anyhow::Result<String> {
        let net = runewatt_pkg::net::NetFetcher::new(runewatt_pkg::net::NetConfig {
            timeout: DOWNLOAD_TIMEOUT,
            max_package_bytes: archive.size,
            file_base: None,
            ..self.settings.effective().plugins.net
        })?;
        let bytes = net.fetch_https(&archive.url, archive.size).await?;
        let digest = runewatt_pkg::sha256_digest(&bytes);
        if digest != archive.sha256 {
            anyhow::bail!("the download is {digest}, the catalog says {}", archive.sha256);
        }
        let updates = updates_dir(&self.config);
        let version = version.clone();
        tokio::task::spawn_blocking(move || unpack(&bytes, &updates, &version)).await?
    }
}

/// `runewatt/updates/*`: the Updates panel in Settings › Server.
pub struct UpdatesExt(pub Arc<Updater>);

impl WsExtension for UpdatesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "runewatt/updates/status",
                Need::Admin,
                "This release, the newest one in the catalog, one downloaded and waiting, and when the catalog was last checked",
            ),
            WsCommandSpec::new(
                "runewatt/updates/check",
                Need::Admin,
                "Check for updates now: fetch the catalog, update official plugins, and download a newer Runewatt as the Updates setting says",
            ),
            WsCommandSpec::new(
                "runewatt/updates/install",
                Need::Admin,
                "Update now: download the newest Runewatt release if it isn't already, and restart into it",
            ),
        ]
    }

    fn command(&self, ty: &str, _req: WsRequest) -> Option<WsFuture> {
        let u = self.0.clone();
        Some(match ty {
            "runewatt/updates/status" => async move { Ok(u.status()) }.boxed(),
            "runewatt/updates/check" => async move { Ok(u.check_now().await) }.boxed(),
            "runewatt/updates/install" => async move {
                u.install_now().await.map_err(|e| runewatt_api::ext::WsError::new("unknown_error", format!("{e:#}")))
            }
            .boxed(),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn a_new_release_gets_three_starts_to_stay_up() {
        let own = v("0.8.11");
        let mut st = State { version: Some(v("0.8.12")), sha256: "sha256:00".into(), ..State::default() };
        for n in 1..=MAX_TRIES {
            assert_eq!(st.choose(&own), Some(v("0.8.12")));
            assert_eq!(st.tries, n);
        }
        assert_eq!(st.choose(&own), None, "set aside after its starts");
        assert_eq!(st.bad, [v("0.8.12")]);
        assert_eq!(st.set_aside, Some(v("0.8.12")));
        assert_eq!(st.version, None);
    }

    #[test]
    fn one_that_stayed_up_keeps_starting() {
        let mut st = State { version: Some(v("0.8.12")), good: true, tries: 0, ..State::default() };
        for _ in 0..10 {
            assert_eq!(st.choose(&v("0.8.11")), Some(v("0.8.12")));
        }
        assert_eq!(st.tries, 0);
    }

    #[test]
    fn a_program_as_new_runs_itself() {
        // A newer image than the release downloaded: the download goes.
        let mut st = State { version: Some(v("0.8.12")), good: true, ..State::default() };
        assert_eq!(st.choose(&v("0.8.12")), None);
        assert_eq!(st.version, None);
        assert!(st.bad.is_empty(), "not a failure");
    }

    #[test]
    fn prereleases_only_reach_prereleases() {
        assert!(takes(&v("0.8.11"), &v("0.8.12")));
        assert!(!takes(&v("0.8.11"), &v("0.9.0-rc.1")));
        assert!(takes(&v("0.9.0-rc.1"), &v("0.9.0-rc.2")));
        assert!(takes(&v("0.9.0-rc.1"), &v("0.9.0")));
        let mut st = State { version: Some(v("0.9.0-rc.1")), good: true, ..State::default() };
        assert_eq!(st.choose(&v("0.8.11")), None, "a stable server doesn't start a waiting test build");
    }

    /// The archive as the release workflow packs it: one top folder, more than the server.
    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (path, data) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, path, *data).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn unpacks_the_server_web_app_and_plugins_only() {
        let tmp = tempfile::tempdir().unwrap();
        let a = archive(&[
            ("runewatt-0.9.0-linux-amd64/runewatt-server", b"server"),
            ("runewatt-0.9.0-linux-amd64/web/index.html", b"<html>"),
            ("runewatt-0.9.0-linux-amd64/plugins/index.json", b"{}"),
            ("runewatt-0.9.0-linux-amd64/README.md", b"readme"),
            ("runewatt-0.9.0-linux-amd64/tts/model.bin", b"big"),
        ]);
        let digest = unpack(&a, tmp.path(), &v("0.9.0")).unwrap();
        let dir = tmp.path().join("0.9.0");
        assert_eq!(digest, runewatt_pkg::sha256_digest(b"server"));
        assert_eq!(std::fs::read(dir.join("web/index.html")).unwrap(), b"<html>");
        assert!(dir.join("plugins/index.json").is_file());
        assert!(!dir.join("README.md").exists() && !dir.join("tts").exists());
        assert!(!tmp.path().join("0.9.0.partial").exists());
    }

    #[test]
    fn refuses_an_archive_without_a_web_app_or_with_odd_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let no_web = archive(&[("r/runewatt-server", b"server")]);
        assert!(unpack(&no_web, tmp.path(), &v("0.9.0")).is_err());
        assert!(!tmp.path().join("0.9.0").exists());
        // tar::Builder refuses `..` itself; a path at the top, outside any folder, is the
        // case a hand-made archive could still have.
        let flat = archive(&[("runewatt-server", b"server")]);
        assert!(unpack(&flat, tmp.path(), &v("0.9.0")).is_err());
    }
}
