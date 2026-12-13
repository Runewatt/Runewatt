//! Zigbee2MQTT, fetched and run by Runewatt for a USB Zigbee stick (docs/radios.md).
//!
//! Runewatt downloads a pack (Zigbee2MQTT and the Node runtime it runs on, built by
//! `.github/workflows/radio-packs.yml`) into `radios/packs`, checks it against the digest pinned
//! here, and runs it with its data in `radios/zigbee`. Zigbee2MQTT talks to the stick and
//! announces each device on Runewatt's MQTT broker in Home Assistant's discovery format, which
//! the MQTT plugin turns into entities. Runewatt hands it the broker and the stick each time it
//! starts it, so there's nothing to configure.
//!
//! Backups keep `radios/zigbee` (the network key and the paired devices) and leave the pack out:
//! it's downloaded again.

use crate::mqtt_broker::Broker;
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::{Notify, watch};
use tokio::time::Instant;

/// The Zigbee2MQTT Runewatt runs.
pub const VERSION: &str = "2.14.3";
/// Under the config directory.
pub const DIR: &str = "radios";
/// Downloaded packs, under [`DIR`]; left out of backups.
pub const PACKS_DIR: &str = "packs";
/// Zigbee2MQTT's data (`ZIGBEE2MQTT_DATA`), under [`DIR`].
const DATA_DIR: &str = "zigbee";
/// Whether Zigbee is on and which stick, under [`DIR`].
const SAVED_FILE: &str = "zigbee.json";
/// Zigbee2MQTT's topics.
const BASE_TOPIC: &str = "zigbee2mqtt";
/// Zigbee2MQTT's own user name on the broker, not the one devices share.
const MQTT_USER: &str = "runewatt-zigbee";
/// Its control topics, which only it and Runewatt hear: requests can save code as an
/// extension or ask for a backup, and the answers and `bridge/info` can carry the network key.
/// `bridge/logging` repeats what it publishes, answers included, so it is reserved too.
const RESERVED: [&str; 4] = [
    "zigbee2mqtt/bridge/request/#",
    "zigbee2mqtt/bridge/response/#",
    "zigbee2mqtt/bridge/info",
    "zigbee2mqtt/bridge/logging",
];
/// Its status topics (`bridge/state`, `bridge/devices` and the rest), which anyone may hear but
/// only it publishes: Runewatt reads them to show whether Zigbee is up and what's paired.
const PUBLISH_ONLY: [&str; 1] = ["zigbee2mqtt/bridge/#"];
/// Lines of Zigbee2MQTT's output kept for the Radios page.
const LOG_LINES: usize = 400;
/// Waits before starting it again after it stops, longer each time it fails in a row.
const BACKOFF: &[u64] = &[5, 15, 60, 300];
/// Running this long counts as having worked: the next failure starts the waits over.
const SETTLED: Duration = Duration::from_secs(600);
/// Longest Zigbee2MQTT lets devices join for at once.
pub const MAX_PERMIT_JOIN: u64 = 254;

/// A pack to download: Zigbee2MQTT and Node for one kind of processor.
#[derive(Debug, Clone)]
pub struct Pack {
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
    /// What it unpacks as, under [`PACKS_DIR`].
    pub name: String,
}

const RELEASE: &str = "https://github.com/Runewatt/Runewatt/releases/download/pack-zigbee2mqtt-2.14.3";
/// (`std::env::consts::ARCH`, file, SHA-256, size) for each pack published.
const PACKS: &[(&str, &str, &str, u64)] = &[
    (
        "x86_64",
        "zigbee2mqtt-2.14.3-linux-x64.tar.gz",
        "c91fd571352c335561f458aee385cca081b5c614ffcfd5c96c98e21b81fd1317",
        61_671_639,
    ),
    (
        "aarch64",
        "zigbee2mqtt-2.14.3-linux-arm64.tar.gz",
        "6dd89a73e30e5e43be0ef9eb4054d8e79d2179702432dc2ccb78ba8e8dc2b180",
        61_341_101,
    ),
];

/// The pack for this machine, if there is one: Linux on amd64 or arm64.
pub fn this_machine() -> Option<Pack> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let (_, file, sha, bytes) = PACKS.iter().find(|p| p.0 == std::env::consts::ARCH)?;
    Some(Pack {
        url: format!("{RELEASE}/{file}"),
        sha256: (*sha).to_string(),
        bytes: *bytes,
        name: file.trim_end_matches(".tar.gz").to_string(),
    })
}

/// Why there's no pack for this machine, for people.
fn unsupported() -> String {
    if cfg!(target_os = "linux") {
        format!("Zigbee needs a 64-bit Intel, AMD or ARM processor; this one is {}.", std::env::consts::ARCH)
    } else {
        "Zigbee needs Runewatt on Linux.".to_string()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    enabled: bool,
    /// The stick's `/dev/serial/by-id` path.
    stick: String,
    /// Zigbee2MQTT's `serial.adapter`, when the stick's name says.
    #[serde(default)]
    adapter: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Off,
    Downloading,
    Starting,
    Running,
    /// Stopped or couldn't start; trying again soon.
    Waiting,
    /// This machine can't run it.
    Unsupported,
}

struct Inner {
    saved: Saved,
    phase: Phase,
    error: Option<String>,
    /// Bytes downloaded and expected, while downloading.
    progress: (u64, u64),
    /// When it starts again, while waiting.
    retry_at: Option<Instant>,
    log: VecDeque<String>,
}

pub struct Zigbee {
    dir: PathBuf,
    pack: Option<Pack>,
    broker: Arc<Broker>,
    /// Where the broker listens for devices, once it does.
    addr: Mutex<Option<SocketAddr>>,
    inner: Mutex<Inner>,
    wake: Notify,
    stopping: AtomicBool,
    /// Zigbee2MQTT is running.
    child: watch::Sender<bool>,
    /// Links to its web page, while it runs (`/api/radios/zigbee/ui/<ticket>/`).
    pub(crate) pages: crate::radio_ui::Pages,
}

impl Zigbee {
    /// Zigbee for the config directory `config_dir`, with this machine's pack.
    /// Zigbee2MQTT signs in to `broker` with a user name and password of its own.
    pub fn new(config_dir: &Path, broker: Arc<Broker>) -> Arc<Self> {
        Self::with_pack(config_dir, broker, this_machine())
    }

    pub fn with_pack(config_dir: &Path, broker: Arc<Broker>, pack: Option<Pack>) -> Arc<Self> {
        let dir = config_dir.join(DIR);
        let saved = std::fs::read(dir.join(SAVED_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
            .unwrap_or_default();
        let phase = if pack.is_none() { Phase::Unsupported } else { Phase::Off };
        Arc::new(Zigbee {
            dir,
            pack,
            broker,
            addr: Mutex::new(None),
            inner: Mutex::new(Inner {
                saved,
                phase,
                error: None,
                progress: (0, 0),
                retry_at: None,
                log: VecDeque::new(),
            }),
            wake: Notify::new(),
            stopping: AtomicBool::new(false),
            child: watch::Sender::new(false),
            pages: crate::radio_ui::Pages::default(),
        })
    }

    /// A link to Zigbee2MQTT's own page, for an admin: `/api/radios/zigbee/ui/<ticket>/`, working
    /// until an hour after it was last used (eight hours at most), while it runs (radio_ui).
    pub fn ui_link(&self) -> Result<String> {
        if self.inner.lock().phase != Phase::Running {
            bail!("Zigbee2MQTT isn't running");
        }
        self.pages.link("zigbee").context("Zigbee2MQTT isn't running")
    }

    /// Start looking after Zigbee2MQTT, with the broker listening at `addr` (none: it isn't).
    pub fn spawn(self: &Arc<Self>, addr: Option<SocketAddr>) -> tokio::task::JoinHandle<()> {
        *self.addr.lock() = addr;
        tokio::spawn(self.clone().run())
    }

    /// Stop Zigbee2MQTT, letting it save its state, and stop looking after it.
    pub async fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.wake.notify_one();
        let mut rx = self.child.subscribe();
        let _ = tokio::time::timeout(Duration::from_secs(20), rx.wait_for(|running| !running)).await;
    }

    /// Turn Zigbee on with the stick at `stick` (its by-id path).
    pub fn start(&self, stick: String, adapter: Option<String>) -> Result<()> {
        if self.pack.is_none() {
            bail!("{}", unsupported());
        }
        self.save(Saved { enabled: true, stick, adapter })
    }

    /// Turn Zigbee off. Paired devices are kept for next time.
    pub fn stop(&self) -> Result<()> {
        let saved = Saved { enabled: false, ..self.inner.lock().saved.clone() };
        self.save(saved)
    }

    fn save(&self, saved: Saved) -> Result<()> {
        std::fs::create_dir_all(&self.dir).with_context(|| format!("making {}", self.dir.display()))?;
        let bytes = serde_json::to_vec_pretty(&saved)?;
        runewatt_core::storage::write_atomic(&self.dir.join(SAVED_FILE), &bytes).context("saving Zigbee settings")?;
        self.inner.lock().saved = saved;
        self.wake.notify_one();
        Ok(())
    }

    /// Let new devices join for `seconds` (0 stops it).
    pub fn permit_join(&self, seconds: u64) -> Result<()> {
        if !self.online() {
            bail!("Zigbee isn't running");
        }
        let body = json!({ "time": seconds.min(MAX_PERMIT_JOIN) }).to_string();
        self.broker.publish(&format!("{BASE_TOPIC}/bridge/request/permit_join"), body.as_bytes(), false);
        Ok(())
    }

    fn bridge(&self, what: &str) -> Option<Value> {
        let b = self.broker.retained(&format!("{BASE_TOPIC}/bridge/{what}"))?;
        serde_json::from_slice(&b).ok()
    }

    /// Zigbee2MQTT is running and says it's online.
    fn online(&self) -> bool {
        *self.child.borrow()
            && self.bridge("state").and_then(|v| v.get("state").and_then(Value::as_str).map(|s| s == "online"))
                == Some(true)
    }

    /// The stick Zigbee2MQTT runs on, while Zigbee is on (kept from plugins).
    pub fn stick_in_use(&self) -> Option<String> {
        let i = self.inner.lock();
        (i.saved.enabled && !i.saved.stick.is_empty()).then(|| i.saved.stick.clone())
    }

    /// For the Radios page.
    pub fn status(&self) -> Value {
        let online = self.online();
        let (info, devices) = if online {
            let info = self.bridge("info");
            let devices = self.bridge("devices").and_then(|d| {
                d.as_array()
                    .map(|a| a.iter().filter(|d| d.get("type").and_then(Value::as_str) != Some("Coordinator")).count())
            });
            (info, devices)
        } else {
            (None, None)
        };
        let i = self.inner.lock();
        let retry_in = i.retry_at.map(|t| t.saturating_duration_since(Instant::now()).as_secs());
        json!({
            "version": VERSION,
            "supported": self.pack.is_some(),
            "why_not": self.pack.is_none().then(unsupported),
            "download_bytes": self.pack.as_ref().map(|p| p.bytes),
            "enabled": i.saved.enabled,
            "stick": (!i.saved.stick.is_empty()).then_some(&i.saved.stick),
            "state": i.phase,
            "error": i.error,
            "progress": (i.phase == Phase::Downloading).then(|| json!({ "done": i.progress.0, "total": i.progress.1 })),
            "retry_in": retry_in,
            "online": online,
            "permit_join_end": info.as_ref().and_then(|v| v.get("permit_join_end")).filter(|v| !v.is_null()),
            "devices": devices,
        })
    }

    /// Zigbee2MQTT's recent output, oldest first.
    pub fn log(&self) -> Vec<String> {
        self.inner.lock().log.iter().cloned().collect()
    }

    fn set(&self, phase: Phase, error: Option<String>) {
        let mut i = self.inner.lock();
        i.phase = phase;
        i.error = error;
        if phase != Phase::Waiting {
            i.retry_at = None;
        }
    }

    fn line(&self, line: String) {
        let mut i = self.inner.lock();
        if i.log.len() >= LOG_LINES {
            i.log.pop_front();
        }
        i.log.push_back(line);
    }

    async fn run(self: Arc<Self>) {
        let Some(pack) = self.pack.clone() else { return };
        let mut fails = 0usize;
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                return;
            }
            let saved = self.inner.lock().saved.clone();
            if !saved.enabled {
                self.set(Phase::Off, None);
                self.wake.notified().await;
                continue;
            }
            let error = match self.once(&pack, &saved).await {
                Ok(Ended::Asked) => {
                    fails = 0;
                    continue;
                }
                Ok(Ended::Exited { error, ran }) => {
                    if ran >= SETTLED {
                        fails = 0;
                    }
                    error
                }
                Err(e) => format!("{e:#}"),
            };
            if self.stopping.load(Ordering::SeqCst) {
                return;
            }
            tracing::warn!("Zigbee2MQTT: {error}");
            let wait = Duration::from_secs(BACKOFF[fails.min(BACKOFF.len() - 1)]);
            fails += 1;
            self.set(Phase::Waiting, Some(error));
            self.inner.lock().retry_at = Some(Instant::now() + wait);
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.wake.notified() => fails = 0,
            }
        }
    }

    /// Download if need be, then run Zigbee2MQTT until it stops or something changes.
    async fn once(&self, pack: &Pack, saved: &Saved) -> Result<Ended> {
        let root = self.fetch(pack).await?;
        if self.stopping.load(Ordering::SeqCst) {
            return Ok(Ended::Asked);
        }
        let Some(addr) = *self.addr.lock() else {
            bail!(
                "Zigbee2MQTT needs Runewatt's MQTT broker, which isn't listening. Turn it on, or free its port, in Settings › Local network"
            );
        };
        if !Path::new(&saved.stick).exists() {
            bail!("the Zigbee stick isn't plugged in ({})", saved.stick);
        }
        let data = self.dir.join(DATA_DIR);
        write_config(&data)?;
        // Its web page, on this machine only, for Runewatt to show (radio_ui); any free port.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .context("finding a port for Zigbee2MQTT's page")?;
        let mut cmd = tokio::process::Command::new(root.join("node/bin/node"));
        cmd.arg(root.join("app/node_modules/zigbee2mqtt/index.js"))
            .current_dir(&data)
            // Nothing of Runewatt's own environment (tokens, paths) goes to it.
            .env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", &data)
            .env("ZIGBEE2MQTT_DATA", &data)
            // No set-up web page: Runewatt wrote the configuration.
            .env("Z2M_ONBOARD_NO_SERVER", "1")
            // It rebuilds itself when run inside a git checkout that isn't its own.
            .env("GIT_DIR", data.join(".no-git"))
            .env("NO_COLOR", "1")
            .env("FORCE_COLOR", "0")
            .env("ZIGBEE2MQTT_CONFIG_MQTT_SERVER", format!("mqtt://{}", reach(addr)))
            .env("ZIGBEE2MQTT_CONFIG_MQTT_USER", MQTT_USER)
            .env("ZIGBEE2MQTT_CONFIG_MQTT_PASSWORD", self.broker.reserve(MQTT_USER, &RESERVED, &PUBLISH_ONLY)?)
            .env("ZIGBEE2MQTT_CONFIG_SERIAL_PORT", &saved.stick)
            .env("ZIGBEE2MQTT_CONFIG_FRONTEND_ENABLED", "true")
            .env("ZIGBEE2MQTT_CONFIG_FRONTEND_HOST", "127.0.0.1")
            .env("ZIGBEE2MQTT_CONFIG_FRONTEND_PORT", port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(a) = &saved.adapter {
            cmd.env("ZIGBEE2MQTT_CONFIG_SERIAL_ADAPTER", a);
        }
        for k in ["TZ", "LANG"] {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        self.set(Phase::Starting, None);
        self.inner.lock().log.clear();
        let mut child = cmd.spawn().context("starting Zigbee2MQTT")?;
        self.child.send_replace(true);
        self.pages.open(port);
        let started = Instant::now();
        let (tx, mut lines) = tokio::sync::mpsc::unbounded_channel::<String>();
        if let Some(out) = child.stdout.take() {
            tokio::spawn(read_lines(out, tx.clone()));
        }
        if let Some(err) = child.stderr.take() {
            tokio::spawn(read_lines(err, tx));
        }
        let mut last_error: Option<String> = None;
        let ended = loop {
            tokio::select! {
                status = child.wait() => {
                    // What it said last before stopping.
                    while let Ok(Some(l)) = tokio::time::timeout(Duration::from_secs(1), lines.recv()).await {
                        self.note(&l, &mut last_error);
                    }
                    let how = match status {
                        Ok(s) => format!("Zigbee2MQTT stopped ({s})"),
                        Err(e) => format!("Zigbee2MQTT stopped: {e}"),
                    };
                    let error = match last_error {
                        Some(e) => format!("{how}: {e}"),
                        None => how,
                    };
                    break Ended::Exited { error, ran: started.elapsed() };
                }
                Some(l) = lines.recv() => self.note(&l, &mut last_error),
                () = self.wake.notified() => {
                    stop(&mut child).await;
                    break Ended::Asked;
                }
            }
        };
        self.child.send_replace(false);
        self.pages.close();
        Ok(ended)
    }

    fn note(&self, line: &str, last_error: &mut Option<String>) {
        let line = tidy(line);
        if line.is_empty() {
            return;
        }
        if line.contains("Zigbee2MQTT started") {
            self.set(Phase::Running, None);
        }
        if let Some(e) = line.strip_prefix("error:") {
            let e = e.trim().trim_start_matches("z2m:").trim();
            // The stack trace's first line says the most; keep the first "Error:" of a burst.
            if e.starts_with("Error:") || last_error.is_none() {
                *last_error = Some(e.to_string());
            }
        }
        tracing::debug!(target: "zigbee2mqtt", "{line}");
        self.line(line);
    }

    /// The unpacked pack, downloading and checking it first if it isn't here yet.
    async fn fetch(&self, pack: &Pack) -> Result<PathBuf> {
        let packs = self.dir.join(PACKS_DIR);
        if packs.join(&pack.name).join("node/bin/node").exists() {
            return Ok(packs.join(&pack.name));
        }
        self.set(Phase::Downloading, None);
        self.inner.lock().progress = (0, pack.bytes);
        download(&packs, pack, "Zigbee2MQTT", "zigbee2mqtt-", |done| self.inner.lock().progress = (done, pack.bytes))
            .await
    }
}

/// Download `pack` (`what`, for messages) into `packs`, check it against its pinned digest,
/// and unpack it, removing older packs whose names start with `prefix`. Returns where it is.
pub(crate) async fn download(
    packs: &Path,
    pack: &Pack,
    what: &str,
    prefix: &str,
    progress: impl Fn(u64),
) -> Result<PathBuf> {
    let root = packs.join(&pack.name);
    std::fs::create_dir_all(packs).with_context(|| format!("making {}", packs.display()))?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(60))
        .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("making an HTTP client")?;
    let mut resp = client
        .get(&pack.url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .with_context(|| format!("downloading {what} from {}", pack.url))?;
    let file = packs.join(format!(".{}.download", pack.name));
    let mut out = tokio::fs::File::create(&file).await.with_context(|| format!("making {}", file.display()))?;
    let mut hash = Sha256::new();
    let mut done = 0u64;
    while let Some(chunk) = resp.chunk().await.with_context(|| format!("downloading {what}"))? {
        done += chunk.len() as u64;
        if done > pack.bytes {
            drop(out);
            let _ = std::fs::remove_file(&file);
            bail!("the {what} download is bigger than it should be");
        }
        hash.update(&chunk);
        out.write_all(&chunk).await.with_context(|| format!("saving the {what} download"))?;
        progress(done);
    }
    out.flush().await?;
    drop(out);
    if hex::encode(hash.finalize()) != pack.sha256 {
        let _ = std::fs::remove_file(&file);
        bail!("the {what} download isn't the one Runewatt expects; not using it");
    }
    let (name, dir, prefix) = (pack.name.clone(), packs.to_path_buf(), prefix.to_string());
    tokio::task::spawn_blocking(move || unpack(&file, &dir, &name, &prefix))
        .await
        .with_context(|| format!("unpacking {what}"))??;
    Ok(root)
}

enum Ended {
    /// Stopped because something changed (or Runewatt is stopping).
    Asked,
    Exited {
        error: String,
        ran: Duration,
    },
}

/// Unpack the checked download `file` as `packs/name`, then remove it and any older packs
/// (other names starting with `prefix`).
fn unpack(file: &Path, packs: &Path, name: &str, prefix: &str) -> Result<()> {
    let work = packs.join(format!(".unpack-{name}"));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let gz = flate2::read::GzDecoder::new(std::io::BufReader::new(std::fs::File::open(file)?));
    tar::Archive::new(gz).unpack(&work).with_context(|| format!("unpacking {name}"))?;
    let root = packs.join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::rename(&work, &root)?;
    let _ = std::fs::remove_file(file);
    // Older versions' packs.
    for e in std::fs::read_dir(packs)?.flatten() {
        if e.file_name().to_string_lossy() != name && e.file_name().to_string_lossy().starts_with(prefix) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    Ok(())
}

/// Zigbee2MQTT's settings, the first time: Home Assistant discovery on and a network key of its
/// own. Runewatt passes the broker, the stick and its web page (on this machine only) each time
/// it starts it; the rest is the owner's to change.
fn write_config(data: &Path) -> Result<()> {
    let file = data.join("configuration.yaml");
    if file.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(data).with_context(|| format!("making {}", data.display()))?;
    let yaml = "\
# Runewatt runs Zigbee2MQTT for you (docs/radios.md). It sets the MQTT broker, the stick and
# the web page (on this machine only, shown through Runewatt) each time it starts it; anything
# else here is yours to change.
version: 5
homeassistant:
  enabled: true
mqtt:
  base_topic: zigbee2mqtt
serial: {}
advanced:
  log_output:
    - console
  network_key: GENERATE
  pan_id: GENERATE
  ext_pan_id: GENERATE
";
    runewatt_core::storage::write_atomic(&file, yaml.as_bytes()).context("writing Zigbee2MQTT's settings")
}

/// Where Zigbee2MQTT, on this machine, reaches a broker listening at `addr`.
pub(crate) fn reach(addr: SocketAddr) -> SocketAddr {
    match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => SocketAddr::new(Ipv4Addr::LOCALHOST.into(), addr.port()),
        IpAddr::V6(ip) if ip.is_unspecified() => SocketAddr::new(Ipv6Addr::LOCALHOST.into(), addr.port()),
        _ => addr,
    }
}

/// `info: z2m: Starting...` from `[2026-11-29 05:04:03] \x1b[32minfo\x1b[39m: \tz2m: Starting...`.
fn tidy(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI: ESC [ ... final byte in @..~
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(if c == '\t' { ' ' } else { c });
    }
    let s = out.trim();
    let s = match s.strip_prefix('[').and_then(|r| r.split_once("] ")) {
        Some((_, rest)) => rest,
        None => s,
    };
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) async fn read_lines(r: impl tokio::io::AsyncRead + Unpin, tx: tokio::sync::mpsc::UnboundedSender<String>) {
    let mut lines = tokio::io::BufReader::new(r).lines();
    while let Ok(Some(l)) = lines.next_line().await {
        if tx.send(l).is_err() {
            break;
        }
    }
}

/// Ask a radio's program to stop so it saves its state; kill it if it takes too long.
pub(crate) async fn stop(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        terminate(pid);
        if tokio::time::timeout(Duration::from_secs(15), child.wait()).await.is_ok() {
            return;
        }
    }
    let _ = child.kill().await;
}

#[cfg(unix)]
#[allow(unsafe_code, reason = "kill(2) with SIGTERM: std can only send SIGKILL")]
fn terminate(pid: u32) {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return };
    // SAFETY: sends a signal to our own child; no memory is involved.
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
}

#[cfg(not(unix))]
fn terminate(_pid: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn broker() -> Arc<Broker> {
        Broker::new(crate::mqtt_broker::MqttOptions { password: "a-long-password".into(), ..Default::default() })
    }

    #[test]
    fn tidies_log_lines() {
        assert_eq!(
            tidy(
                "[2026-11-29 05:04:03] \x1b[32minfo\x1b[39m: \tz2m: Starting Zigbee2MQTT version 2.14.3 (commit #3c841fdf)"
            ),
            "info: z2m: Starting Zigbee2MQTT version 2.14.3 (commit #3c841fdf)"
        );
        assert_eq!(tidy("Starting Zigbee2MQTT without watchdog."), "Starting Zigbee2MQTT without watchdog.");
        assert_eq!(tidy("   "), "");
    }

    #[test]
    fn keeps_the_error_that_says_most() {
        let z = Zigbee::with_pack(Path::new("unused"), broker(), None);
        let mut last = None;
        for l in [
            "[2026-11-29 05:04:03] \x1b[31merror\x1b[39m: \tz2m: Error while starting zigbee-herdsman",
            "[2026-11-29 05:04:03] \x1b[31merror\x1b[39m: \tz2m: Error: USB adapter discovery error (No valid USB adapter found).",
            "[2026-11-29 05:04:03] \x1b[31merror\x1b[39m: \tz2m: Exiting...",
        ] {
            z.note(l, &mut last);
        }
        assert_eq!(last.as_deref(), Some("Error: USB adapter discovery error (No valid USB adapter found)."));
        assert_eq!(z.log().len(), 3);
    }

    #[test]
    fn reaches_the_broker_on_this_machine() {
        assert_eq!(reach("0.0.0.0:1883".parse().unwrap()).to_string(), "127.0.0.1:1883");
        assert_eq!(reach("[::]:1884".parse().unwrap()).to_string(), "[::1]:1884");
        assert_eq!(reach("192.168.1.5:1883".parse().unwrap()).to_string(), "192.168.1.5:1883");
    }

    #[test]
    fn writes_settings_once_and_remembers_the_stick() {
        let dir = tempfile::tempdir().unwrap();
        let pack = Pack { url: String::new(), sha256: String::new(), bytes: 0, name: "zigbee2mqtt-test".into() };
        let z = Zigbee::with_pack(dir.path(), broker(), Some(pack.clone()));
        z.start("/dev/serial/by-id/usb-stick".into(), Some("ember".into())).unwrap();
        let again = Zigbee::with_pack(dir.path(), broker(), Some(pack));
        assert_eq!(again.status()["stick"], "/dev/serial/by-id/usb-stick");
        assert_eq!(again.status()["enabled"], true);
        again.stop().unwrap();
        assert_eq!(again.status()["enabled"], false);
        assert_eq!(again.status()["stick"], "/dev/serial/by-id/usb-stick", "the stick is kept for next time");

        let data = dir.path().join("data");
        write_config(&data).unwrap();
        let first = std::fs::read_to_string(data.join("configuration.yaml")).unwrap();
        assert!(first.contains("network_key: GENERATE") && first.contains("homeassistant:"));
        std::fs::write(data.join("configuration.yaml"), "changed: true\n").unwrap();
        write_config(&data).unwrap();
        assert_eq!(std::fs::read_to_string(data.join("configuration.yaml")).unwrap(), "changed: true\n");
    }

    #[test]
    fn says_why_a_machine_cant_run_it() {
        let z = Zigbee::with_pack(Path::new("unused"), broker(), None);
        assert!(z.start("/dev/x".into(), None).is_err());
        let s = z.status();
        assert_eq!(s["supported"], false);
        assert_eq!(s["state"], "unsupported");
        assert!(s["why_not"].as_str().unwrap().contains("Zigbee needs"));
    }

    #[test]
    fn unpacks_and_clears_older_packs() {
        let dir = tempfile::tempdir().unwrap();
        let packs = dir.path();
        std::fs::create_dir_all(packs.join("zigbee2mqtt-0.1-linux-x64/node")).unwrap();
        let file = packs.join(".zigbee2mqtt-9.9-linux-x64.download");
        {
            let gz = flate2::write::GzEncoder::new(std::fs::File::create(&file).unwrap(), flate2::Compression::fast());
            let mut t = tar::Builder::new(gz);
            let mut h = tar::Header::new_gnu();
            h.set_size(4);
            h.set_mode(0o755);
            h.set_cksum();
            t.append_data(&mut h, "node/bin/node", &b"#!/x"[..]).unwrap();
            t.into_inner().unwrap().finish().unwrap();
        }
        unpack(&file, packs, "zigbee2mqtt-9.9-linux-x64", "zigbee2mqtt-").unwrap();
        assert!(packs.join("zigbee2mqtt-9.9-linux-x64/node/bin/node").is_file());
        assert!(!packs.join("zigbee2mqtt-0.1-linux-x64").exists());
        assert!(!file.exists());
    }

    /// The whole loop on a Unix machine, with a stand-in for Node: download from a local web
    /// server, check, unpack, start with the broker and stick handed over, and stop when asked.
    #[cfg(unix)]
    #[tokio::test]
    async fn downloads_runs_and_stops_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        // A pack whose "node" writes out what it was given, says it started, and waits.
        let script = "#!/bin/sh\nenv > \"$ZIGBEE2MQTT_DATA/env.txt\"\necho \"[2026-11-29 05:04:03] info: z2m: Zigbee2MQTT started!\"\nexec sleep 600\n";
        let mut tgz = vec![];
        {
            let gz = flate2::write::GzEncoder::new(&mut tgz, flate2::Compression::fast());
            let mut t = tar::Builder::new(gz);
            let mut h = tar::Header::new_gnu();
            h.set_size(script.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            t.append_data(&mut h, "node/bin/node", script.as_bytes()).unwrap();
            t.into_inner().unwrap().finish().unwrap();
        }
        let sha = hex::encode(Sha256::digest(&tgz));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = tgz.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(&body).await;
            }
        });
        let pack = Pack {
            url: format!("http://127.0.0.1:{port}/pack.tar.gz"),
            sha256: sha,
            bytes: tgz.len() as u64,
            name: "zigbee2mqtt-test-linux".into(),
        };
        let stick = dir.path().join("stick");
        std::fs::write(&stick, b"").unwrap();
        let z = Zigbee::with_pack(dir.path(), broker(), Some(pack));
        z.start(stick.to_string_lossy().into_owned(), Some("ember".into())).unwrap();
        let task = z.spawn(Some("0.0.0.0:1883".parse().unwrap()));
        let node = dir.path().join("radios/packs/zigbee2mqtt-test-linux/node/bin/node");
        let env_file = dir.path().join("radios/zigbee/env.txt");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !(z.status()["state"] == "running" && env_file.exists()) {
            assert!(Instant::now() < deadline, "never started: {}", z.status());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(std::fs::metadata(&node).unwrap().permissions().mode() & 0o100 != 0);
        let env = std::fs::read_to_string(&env_file).unwrap();
        assert!(env.contains("ZIGBEE2MQTT_CONFIG_MQTT_SERVER=mqtt://127.0.0.1:1883"), "{env}");
        // Its own user name and password, not the one devices share.
        assert!(env.contains("ZIGBEE2MQTT_CONFIG_MQTT_USER=runewatt-zigbee"), "{env}");
        assert!(env.contains("ZIGBEE2MQTT_CONFIG_MQTT_PASSWORD="), "{env}");
        assert!(!env.contains("a-long-password"), "{env}");
        assert!(env.contains("ZIGBEE2MQTT_CONFIG_SERIAL_ADAPTER=ember"));
        assert!(env.contains("ZIGBEE2MQTT_CONFIG_FRONTEND_HOST=127.0.0.1"), "{env}");
        assert!(env.contains(&format!("ZIGBEE2MQTT_CONFIG_SERIAL_PORT={}", stick.display())));
        assert!(!env.contains("RUNEWATT_"), "none of Runewatt's own environment");
        assert!(dir.path().join("radios/zigbee/configuration.yaml").exists());
        assert!(z.log().iter().any(|l| l.contains("Zigbee2MQTT started")));
        // Not online until Zigbee2MQTT says so on the broker.
        assert!(z.permit_join(60).is_err());

        z.stop().unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while z.status()["state"] != "off" {
            assert!(Instant::now() < deadline, "never stopped: {}", z.status());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!*z.child.borrow());
        z.shutdown().await;
        tokio::time::timeout(Duration::from_secs(5), task).await.unwrap().unwrap();
    }
}
