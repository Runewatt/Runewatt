//! Z-Wave JS UI, fetched and run by Runewatt for a USB Z-Wave stick (docs/radios.md).
//!
//! The same way as Zigbee (`zigbee.rs`): Runewatt downloads a pack (Z-Wave JS UI and the Node
//! runtime it runs on, built by `.github/workflows/radio-packs.yml`) into `radios/packs`, checks
//! it against the digest pinned here, and runs it with its data in `radios/zwave`. Z-Wave JS UI
//! talks to the stick and announces each device on Runewatt's MQTT broker in Home Assistant's
//! discovery format, which the MQTT plugin turns into entities.
//!
//! Runewatt writes its `settings.json`: the stick, the broker, discovery on, and security keys
//! of its own (Z-Wave JS UI doesn't make them). Pairing, including a secure device's PIN, goes
//! through Z-Wave JS UI's MQTT API, so it happens on Runewatt's Radios page.
//!
//! Backups keep `radios/zwave` (the security keys and the device database) and leave the pack
//! out: it's downloaded again.

use crate::mqtt_broker::{Broker, MqttOptions};
use crate::zigbee::{Pack, download, reach, read_lines, stop};
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, watch};
use tokio::time::Instant;

/// The Z-Wave JS UI Runewatt runs.
pub const VERSION: &str = "11.27.0";
/// Z-Wave JS UI's data (`STORE_DIR`), under [`crate::zigbee::DIR`].
const DATA_DIR: &str = "zwave";
/// What backups leave out, under [`crate::zigbee::DIR`]: the device database Z-Wave JS
/// downloads by itself, and logs.
pub const NOT_BACKED_UP: &[&str] = &["zwave/.config-db", "zwave/logs"];
/// Whether Z-Wave is on and which stick, under [`crate::zigbee::DIR`].
const SAVED_FILE: &str = "zwave.json";
/// Z-Wave JS UI's topics, and its name on them.
const PREFIX: &str = "zwave";
const NAME: &str = "runewatt";
/// Lines of its output kept for the Radios page.
const LOG_LINES: usize = 400;
const BACKOFF: &[u64] = &[5, 15, 60, 300];
const SETTLED: Duration = Duration::from_secs(600);
/// How long adding or removing a device waits for one (Z-Wave JS UI's `commandsTimeout`).
pub const PAIRING_SECONDS: u64 = 60;
/// How long a link to Z-Wave JS UI's own page works.
const TICKET_LIFE: Duration = Duration::from_secs(8 * 3600);
/// Links handed out and still working, at most.
const MAX_TICKETS: usize = 32;

const RELEASE: &str = "https://github.com/Runewatt/Runewatt/releases/download/pack-zwave-js-ui-11.27.0";
/// (`std::env::consts::ARCH`, file, SHA-256, size) for each pack published.
const PACKS: &[(&str, &str, &str, u64)] = &[
    (
        "x86_64",
        "zwave-js-ui-11.27.0-linux-x64.tar.gz",
        "8e331981d1e60e51929a166c5909d3bf9179dd08fd7c33989a24b56144f57cae",
        73_878_607,
    ),
    (
        "aarch64",
        "zwave-js-ui-11.27.0-linux-arm64.tar.gz",
        "00b24ed59447b3c1b5cec956ddb4fb7ba0f3acc6740c638a850a241b8b81b594",
        73_604_064,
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

fn unsupported() -> String {
    if cfg!(target_os = "linux") {
        format!("Z-Wave needs a 64-bit Intel, AMD or ARM processor; this one is {}.", std::env::consts::ARCH)
    } else {
        "Z-Wave needs Runewatt on Linux.".to_string()
    }
}

fn topic(rest: &str) -> String {
    format!("{PREFIX}/{rest}")
}

fn api_topic(api: &str) -> String {
    topic(&format!("_CLIENTS/ZWAVE_GATEWAY-{NAME}/api/{api}/set"))
}

/// A Z-Wave QR code, from its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QrKind {
    /// Added at once, securely, with no PIN to type.
    S2,
    /// Put on the SmartStart list: the device joins by itself when it's powered.
    SmartStart,
}

/// What's in a Z-Wave QR code (its text: "90", a version, then digits), checked enough to tell
/// someone who pasted something else. Z-Wave JS checks the rest, its checksum included.
fn qr_kind(code: &str) -> std::result::Result<QrKind, String> {
    let bad = "That isn't a Z-Wave QR code. Its text is all digits and starts with 90.";
    if code.len() < 52 || !code.starts_with("90") || !code.chars().all(|c| c.is_ascii_digit()) {
        return Err(bad.into());
    }
    match &code[2..4] {
        "00" => Ok(QrKind::S2),
        "01" => Ok(QrKind::SmartStart),
        _ => Err("Runewatt doesn't know this kind of Z-Wave QR code.".into()),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    enabled: bool,
    /// The stick's `/dev/serial/by-id` path.
    stick: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Off,
    Downloading,
    Starting,
    Running,
    Waiting,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Pairing {
    Adding,
    Removing,
}

/// What a secure device being added needs from the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Prompt {
    /// Which security classes to grant it (0, 1, 2: S2 unauthenticated, authenticated, access
    /// control; 7: S0), from those it asks for.
    Grant { classes: Vec<u8>, client_side_auth: bool },
    /// The 5-digit PIN on the device or its QR code label; `dsk` is the rest of its key, to
    /// check it's the right device.
    Pin { dsk: String },
}

struct Inner {
    saved: Saved,
    phase: Phase,
    error: Option<String>,
    progress: (u64, u64),
    retry_at: Option<Instant>,
    log: VecDeque<String>,
    /// Adding or removing a device, until when.
    pairing: Option<(Pairing, Instant)>,
    prompt: Option<Prompt>,
    /// What pairing last did, for people ("Added device 5").
    last: Option<String>,
}

pub struct Zwave {
    dir: PathBuf,
    pack: Option<Pack>,
    broker: Arc<Broker>,
    mqtt: MqttOptions,
    addr: Mutex<Option<SocketAddr>>,
    inner: Arc<Mutex<Inner>>,
    wake: Notify,
    stopping: AtomicBool,
    child: watch::Sender<bool>,
    /// Where its web page listens on this machine, while it runs.
    ui_port: Mutex<Option<u16>>,
    /// Links to that page (`/api/radios/zwave/ui/<ticket>/`) and when each stops working.
    tickets: Mutex<std::collections::HashMap<String, Instant>>,
}

impl Zwave {
    pub fn new(config_dir: &Path, broker: Arc<Broker>, mqtt: MqttOptions) -> Arc<Self> {
        Self::with_pack(config_dir, broker, mqtt, this_machine())
    }

    pub fn with_pack(config_dir: &Path, broker: Arc<Broker>, mqtt: MqttOptions, pack: Option<Pack>) -> Arc<Self> {
        let dir = config_dir.join(crate::zigbee::DIR);
        let saved = std::fs::read(dir.join(SAVED_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
            .unwrap_or_default();
        let phase = if pack.is_none() { Phase::Unsupported } else { Phase::Off };
        let inner = Arc::new(Mutex::new(Inner {
            saved,
            phase,
            error: None,
            progress: (0, 0),
            retry_at: None,
            log: VecDeque::new(),
            pairing: None,
            prompt: None,
            last: None,
        }));
        let events = inner.clone();
        broker.tap(
            &topic(&format!("_EVENTS/ZWAVE_GATEWAY-{NAME}/controller/+")),
            Arc::new(move |t, payload| {
                let event = t.rsplit('/').next().unwrap_or_default();
                on_event(&mut events.lock(), event, payload);
            }),
        );
        // What Z-Wave JS UI answers to the API calls above.
        let answers = inner.clone();
        broker.tap(
            &topic(&format!("_CLIENTS/ZWAVE_GATEWAY-{NAME}/api/+")),
            Arc::new(move |t, payload| {
                let api = t.rsplit('/').next().unwrap_or_default();
                on_answer(&mut answers.lock(), api, payload);
            }),
        );
        Arc::new(Zwave {
            dir,
            pack,
            broker,
            mqtt,
            addr: Mutex::new(None),
            inner,
            wake: Notify::new(),
            stopping: AtomicBool::new(false),
            child: watch::Sender::new(false),
            ui_port: Mutex::new(None),
            tickets: Mutex::new(std::collections::HashMap::new()),
        })
    }

    /// A link to Z-Wave JS UI's own page, for an admin: `/api/radios/zwave/ui/<ticket>/`, working
    /// for [`TICKET_LIFE`] while Z-Wave runs. The ticket is the only key to it, so it's long and
    /// random, and it stops working when Z-Wave does.
    pub fn ui_link(&self) -> Result<String> {
        if self.ui_port.lock().is_none() || self.inner.lock().phase != Phase::Running {
            bail!("Z-Wave JS UI isn't running");
        }
        let mut b = [0u8; 24];
        {
            use rand::RngCore;
            rand::rngs::OsRng.fill_bytes(&mut b);
        }
        let ticket = hex::encode(b);
        let now = Instant::now();
        let mut t = self.tickets.lock();
        t.retain(|_, until| *until > now);
        if t.len() >= MAX_TICKETS
            && let Some(oldest) = t.iter().min_by_key(|(_, until)| **until).map(|(k, _)| k.clone())
        {
            t.remove(&oldest);
        }
        t.insert(ticket.clone(), now + TICKET_LIFE);
        Ok(format!("/api/radios/zwave/ui/{ticket}/"))
    }

    /// As if Z-Wave JS UI were running with its page at `port`.
    #[cfg(test)]
    pub(crate) fn pretend_running(&self, port: u16) {
        *self.ui_port.lock() = Some(port);
        self.set(Phase::Running, None);
    }

    #[cfg(test)]
    pub(crate) fn pretend_stopped(&self) {
        *self.ui_port.lock() = None;
        self.tickets.lock().clear();
    }

    /// The port of Z-Wave JS UI's page, if `ticket` is a working link to it.
    pub fn ui_port_for(&self, ticket: &str) -> Option<u16> {
        let port = (*self.ui_port.lock())?;
        let now = Instant::now();
        let t = self.tickets.lock();
        // Compared in full each time, so how long it takes says nothing about the ticket.
        let mut found = false;
        for (k, until) in t.iter() {
            found |= same(k.as_bytes(), ticket.as_bytes()) && *until > now;
        }
        found.then_some(port)
    }

    pub fn spawn(self: &Arc<Self>, addr: Option<SocketAddr>) -> tokio::task::JoinHandle<()> {
        *self.addr.lock() = addr;
        tokio::spawn(self.clone().run())
    }

    pub async fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.wake.notify_one();
        let mut rx = self.child.subscribe();
        let _ = tokio::time::timeout(Duration::from_secs(20), rx.wait_for(|running| !running)).await;
    }

    /// Turn Z-Wave on with the stick at `stick` (its by-id path).
    pub fn start(&self, stick: String) -> Result<()> {
        if self.pack.is_none() {
            bail!("{}", unsupported());
        }
        self.save(Saved { enabled: true, stick })
    }

    /// Turn Z-Wave off. Paired devices stay paired (they're in the stick).
    pub fn stop(&self) -> Result<()> {
        let saved = Saved { enabled: false, ..self.inner.lock().saved.clone() };
        self.save(saved)
    }

    fn save(&self, saved: Saved) -> Result<()> {
        std::fs::create_dir_all(&self.dir).with_context(|| format!("making {}", self.dir.display()))?;
        let bytes = serde_json::to_vec_pretty(&saved)?;
        runewatt_core::storage::write_atomic(&self.dir.join(SAVED_FILE), &bytes).context("saving Z-Wave settings")?;
        self.inner.lock().saved = saved;
        self.wake.notify_one();
        Ok(())
    }

    fn api(&self, api: &str, args: Value) -> Result<()> {
        if !self.online() {
            bail!("Z-Wave isn't running");
        }
        self.broker.publish(&api_topic(api), json!({ "args": args }).to_string().as_bytes(), false);
        Ok(())
    }

    /// Start adding a device: secure (S2) if it can be, else as it is.
    pub fn add(&self) -> Result<()> {
        self.api("startInclusion", json!([0, {}]))?;
        let mut i = self.inner.lock();
        i.pairing = Some((Pairing::Adding, Instant::now() + Duration::from_secs(PAIRING_SECONDS)));
        i.prompt = None;
        i.last = None;
        Ok(())
    }

    /// Add a device by its QR code's text. An S2 code adds it now, secure with nothing to type;
    /// a SmartStart code puts it on the list of devices that join by themselves when powered.
    pub fn add_qr(&self, code: &str) -> Result<QrAdded> {
        let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        let kind = qr_kind(&code).map_err(anyhow::Error::msg)?;
        match kind {
            QrKind::S2 => {
                // 4: Security S2, with the code as its provisioning.
                self.api("startInclusion", json!([4, { "qrString": code }]))?;
                let mut i = self.inner.lock();
                i.pairing = Some((Pairing::Adding, Instant::now() + Duration::from_secs(PAIRING_SECONDS)));
                i.prompt = None;
                i.last = None;
                Ok(QrAdded::Now)
            }
            QrKind::SmartStart => {
                // Z-Wave JS UI puts a new Long Range device on the list turned off, for its own page
                // to ask which protocol to use. Provisioning it again turns it on, as Z-Wave mesh.
                self.api("provisionSmartStartNode", json!([code]))?;
                self.api("provisionSmartStartNode", json!([code]))?;
                self.inner.lock().last = Some(
                    "On the SmartStart list. Power the device on, or reset it, and it joins by itself, usually within a few minutes."
                        .into(),
                );
                Ok(QrAdded::Listed)
            }
        }
    }

    /// Start removing a device (Z-Wave "exclusion"): also what a device paired with another
    /// hub needs before it can be added.
    pub fn remove(&self) -> Result<()> {
        self.api("startExclusion", json!([]))?;
        let mut i = self.inner.lock();
        i.pairing = Some((Pairing::Removing, Instant::now() + Duration::from_secs(PAIRING_SECONDS)));
        i.prompt = None;
        i.last = None;
        Ok(())
    }

    /// Stop adding or removing, and drop a pending question.
    pub fn stop_pairing(&self) -> Result<()> {
        let (pairing, prompt) = {
            let i = self.inner.lock();
            (i.pairing.map(|p| p.0), i.prompt.is_some())
        };
        if prompt {
            self.api("abortInclusion", json!([]))?;
        }
        match pairing {
            Some(Pairing::Removing) => self.api("stopExclusion", json!([]))?,
            _ => self.api("stopInclusion", json!([]))?,
        }
        let mut i = self.inner.lock();
        i.pairing = None;
        i.prompt = None;
        Ok(())
    }

    /// Answer a [`Prompt::Grant`] with the classes to grant (a subset of those asked for).
    pub fn grant(&self, classes: &[u8]) -> Result<()> {
        let asked = match &self.inner.lock().prompt {
            Some(Prompt::Grant { classes, client_side_auth }) => (classes.clone(), *client_side_auth),
            _ => bail!("No device is waiting for that"),
        };
        if let Some(c) = classes.iter().find(|c| !asked.0.contains(c)) {
            bail!("The device didn't ask for security class {c}");
        }
        self.api("grantSecurityClasses", json!([{ "securityClasses": classes, "clientSideAuth": asked.1 }]))?;
        self.inner.lock().prompt = None;
        Ok(())
    }

    /// Answer a [`Prompt::Pin`] with the 5-digit PIN.
    pub fn pin(&self, pin: &str) -> Result<()> {
        if !matches!(self.inner.lock().prompt, Some(Prompt::Pin { .. })) {
            bail!("No device is waiting for a PIN");
        }
        let pin = pin.trim();
        if pin.len() != 5 || !pin.chars().all(|c| c.is_ascii_digit()) {
            bail!("The PIN is the first 5 digits of the device's key, on its label or QR code");
        }
        self.api("validateDSK", json!([pin]))?;
        self.inner.lock().prompt = None;
        Ok(())
    }

    fn retained(&self, rest: &str) -> Option<Value> {
        serde_json::from_slice(&self.broker.retained(&topic(rest))?).ok()
    }

    /// Z-Wave JS UI is running, connected to the broker, and its driver has the stick.
    fn online(&self) -> bool {
        *self.child.borrow()
            && self
                .retained(&format!("_CLIENTS/ZWAVE_GATEWAY-{NAME}/status"))
                .and_then(|v| v.get("value").and_then(Value::as_bool))
                == Some(true)
            && self.retained("driver/status").and_then(|v| v.as_bool()) == Some(true)
    }

    pub fn status(&self) -> Value {
        let online = self.online();
        let mut i = self.inner.lock();
        let now = Instant::now();
        if i.pairing.is_some_and(|(_, until)| until <= now) {
            i.pairing = None;
        }
        let retry_in = i.retry_at.map(|t| t.saturating_duration_since(now).as_secs());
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
            "pairing": i.pairing.filter(|_| online).map(|p| p.0),
            "pairing_left": i.pairing.filter(|_| online).map(|(_, until)| until.saturating_duration_since(now).as_secs()),
            "prompt": i.prompt.as_ref().filter(|_| online),
            "last": i.last,
        })
    }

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
        if phase != Phase::Running {
            i.pairing = None;
            i.prompt = None;
        }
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
            tracing::warn!("Z-Wave JS UI: {error}");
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

    async fn fetch(&self, pack: &Pack) -> Result<PathBuf> {
        let packs = self.dir.join(crate::zigbee::PACKS_DIR);
        if packs.join(&pack.name).join("node/bin/node").exists() {
            return Ok(packs.join(&pack.name));
        }
        self.set(Phase::Downloading, None);
        self.inner.lock().progress = (0, pack.bytes);
        download(&packs, pack, "Z-Wave JS UI", "zwave-js-ui-", |done| self.inner.lock().progress = (done, pack.bytes))
            .await
    }

    async fn once(&self, pack: &Pack, saved: &Saved) -> Result<Ended> {
        let root = self.fetch(pack).await?;
        if self.stopping.load(Ordering::SeqCst) {
            return Ok(Ended::Asked);
        }
        let Some(addr) = *self.addr.lock() else {
            bail!(
                "Z-Wave JS UI needs Runewatt's MQTT broker, which isn't listening. Turn it on, or free its port, in Settings › Local network"
            );
        };
        if !Path::new(&saved.stick).exists() {
            bail!("the Z-Wave stick isn't plugged in ({})", saved.stick);
        }
        let data = self.dir.join(DATA_DIR);
        write_settings(&data, &saved.stick, reach(addr), &self.mqtt)?;
        // Its web page, on this machine only (for Runewatt to show later); any free port.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .context("finding a port for Z-Wave JS UI")?;
        // What an earlier run left: it says "ready" again when it is.
        self.broker.publish(&topic("driver/status"), b"", true);
        let mut cmd = tokio::process::Command::new(root.join("node/bin/node"));
        cmd.arg(root.join("app/node_modules/zwave-js-ui/server/bin/www.js"))
            .current_dir(&data)
            .env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", &data)
            .env("STORE_DIR", &data)
            .env("BACKUPS_DIR", data.join("backups"))
            .env("ZWAVEJS_LOGS_DIR", data.join("logs"))
            .env("ZWAVEJS_EXTERNAL_CONFIG", data.join(".config-db"))
            .env("HOST", "127.0.0.1")
            .env("PORT", port.to_string())
            .env("NO_LOG_COLORS", "1")
            .env("FORCE_COLOR", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for k in ["TZ", "LANG"] {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        self.set(Phase::Starting, None);
        self.inner.lock().log.clear();
        let mut child = cmd.spawn().context("starting Z-Wave JS UI")?;
        *self.ui_port.lock() = Some(port);
        self.child.send_replace(true);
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
                    while let Ok(Some(l)) = tokio::time::timeout(Duration::from_secs(1), lines.recv()).await {
                        self.note(&l, &mut last_error);
                    }
                    let how = match status {
                        Ok(s) => format!("Z-Wave JS UI stopped ({s})"),
                        Err(e) => format!("Z-Wave JS UI stopped: {e}"),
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
        *self.ui_port.lock() = None;
        self.tickets.lock().clear();
        Ok(ended)
    }

    fn note(&self, line: &str, last_error: &mut Option<String>) {
        let line = tidy(line);
        if line.is_empty() {
            return;
        }
        if line.contains("Listening on port") {
            self.set(Phase::Running, None);
        }
        if let Some(e) = line.strip_prefix("ERROR ") {
            *last_error = Some(e.trim().to_string());
        }
        tracing::debug!(target: "zwave_js_ui", "{line}");
        let mut i = self.inner.lock();
        if i.log.len() >= LOG_LINES {
            i.log.pop_front();
        }
        i.log.push_back(line);
    }
}

/// Equal, looking at every byte whatever the answer.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

enum Ended {
    Asked,
    Exited { error: String, ran: Duration },
}

/// Follow Z-Wave JS UI's controller events (`<prefix>/_EVENTS/ZWAVE_GATEWAY-<name>/controller/<event>`,
/// `{"data": [...]}`): pairing starting and stopping, devices added and removed, and the
/// questions a secure device asks.
fn on_event(i: &mut Inner, event: &str, payload: &[u8]) {
    let data: Value =
        serde_json::from_slice::<Value>(payload).ok().and_then(|v| v.get("data").cloned()).unwrap_or_default();
    let first = data.get(0);
    let node = || first.and_then(|n| n.get("id")).and_then(Value::as_u64);
    let until = Instant::now() + Duration::from_secs(PAIRING_SECONDS);
    match event {
        "inclusion_started" => i.pairing = Some((Pairing::Adding, until)),
        "exclusion_started" => i.pairing = Some((Pairing::Removing, until)),
        "inclusion_stopped" | "exclusion_stopped" => i.pairing = None,
        "inclusion_failed" => {
            i.pairing = None;
            i.prompt = None;
            i.last = Some("Adding the device didn't work. Reset it and try again.".into());
        }
        "exclusion_failed" => {
            i.pairing = None;
            i.last = Some("Removing the device didn't work. Try again.".into());
        }
        "node_added" => {
            i.prompt = None;
            i.last = Some(match node() {
                Some(id) => format!("Added device {id}. It shows up once Z-Wave JS has finished asking it what it is."),
                None => "Added a device.".into(),
            });
        }
        "node_removed" => {
            i.last = Some(match node() {
                Some(id) => format!("Removed device {id}."),
                None => "Removed a device. It can be added again now.".into(),
            });
        }
        "grant_security_classes" => {
            let classes = first
                .and_then(|g| g.get("securityClasses"))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|c| c.as_u64().and_then(|c| u8::try_from(c).ok())).collect())
                .unwrap_or_default();
            let client_side_auth =
                first.and_then(|g| g.get("clientSideAuth")).and_then(Value::as_bool).unwrap_or(false);
            i.prompt = Some(Prompt::Grant { classes, client_side_auth });
        }
        "validate_dsk" => {
            let dsk = first.and_then(Value::as_str).unwrap_or_default().to_string();
            i.prompt = Some(Prompt::Pin { dsk });
        }
        _ => {}
    }
}

/// What adding a device by its QR code did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QrAdded {
    /// It's being added now.
    Now,
    /// It's on the SmartStart list, to join when powered.
    Listed,
}

/// Z-Wave JS UI's answer to an API call: a failure is said where adding and removing are.
fn on_answer(i: &mut Inner, api: &str, payload: &[u8]) {
    let Ok(v) = serde_json::from_slice::<Value>(payload) else { return };
    if v.get("success").and_then(Value::as_bool) != Some(false) {
        return;
    }
    let why = v.get("message").and_then(Value::as_str).unwrap_or("it didn't say why");
    let what = match api {
        "startInclusion" => "Adding a device",
        "startExclusion" => "Removing a device",
        "provisionSmartStartNode" => "Putting the device on the SmartStart list",
        "grantSecurityClasses" | "validateDSK" => "Adding the device",
        _ => return,
    };
    if matches!(api, "startInclusion" | "startExclusion") {
        i.pairing = None;
    }
    i.prompt = None;
    i.last = Some(format!("{what} didn't work: {why}"));
}

/// 32 hex characters from the system's random source: one security key.
fn new_key() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode_upper(b)
}

fn key_ok(v: Option<&Value>) -> bool {
    v.and_then(Value::as_str).is_some_and(|k| k.len() == 32 && k.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Z-Wave JS UI's `settings.json`. Runewatt sets the stick, the broker and what it relies on
/// (discovery, events) every time; it fills in security keys and sensible defaults once, and
/// leaves everything else as the owner set it in Z-Wave JS UI.
fn write_settings(data: &Path, stick: &str, broker: SocketAddr, mqtt: &MqttOptions) -> Result<()> {
    std::fs::create_dir_all(data).with_context(|| format!("making {}", data.display()))?;
    let file = data.join("settings.json");
    let mut v: Value = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if !v.is_object() {
        v = json!({});
    }
    fn section<'a>(v: &'a mut Value, k: &str) -> &'a mut Map<String, Value> {
        let o = v.as_object_mut().expect("an object");
        if !o.get(k).is_some_and(Value::is_object) {
            o.insert(k.into(), json!({}));
        }
        o.get_mut(k).and_then(Value::as_object_mut).expect("an object")
    }
    fn default(o: &mut Map<String, Value>, k: &str, val: Value) {
        o.entry(k).or_insert(val);
    }

    let z = section(&mut v, "zwave");
    z.insert("enabled".into(), json!(true));
    z.insert("port".into(), json!(stick));
    default(z, "serverEnabled", json!(false));
    default(z, "enableStatistics", json!(false));
    default(z, "enableSoftReset", json!(true));
    default(z, "logEnabled", json!(true));
    default(z, "logToFile", json!(false));
    default(z, "commandsTimeout", json!(PAIRING_SECONDS));
    for (group, names) in [
        ("securityKeys", &["S0_Legacy", "S2_Unauthenticated", "S2_Authenticated", "S2_AccessControl"][..]),
        ("securityKeysLongRange", &["S2_Authenticated", "S2_AccessControl"][..]),
    ] {
        if !z.get(group).is_some_and(Value::is_object) {
            z.insert(group.into(), json!({}));
        }
        let keys = z.get_mut(group).and_then(Value::as_object_mut).expect("an object");
        for n in names {
            if !key_ok(keys.get(*n)) {
                keys.insert((*n).into(), json!(new_key()));
            }
        }
    }

    let m = section(&mut v, "mqtt");
    for (k, val) in [
        ("name", json!(NAME)),
        ("prefix", json!(PREFIX)),
        ("host", json!(broker.ip().to_string())),
        ("port", json!(broker.port())),
        ("disabled", json!(false)),
        ("auth", json!(true)),
        ("username", json!(mqtt.username)),
        ("password", json!(mqtt.password)),
        ("retain", json!(true)),
    ] {
        m.insert(k.into(), val);
    }
    default(m, "qos", json!(1));
    default(m, "clean", json!(true));
    default(m, "reconnectPeriod", json!(3000));

    let g = section(&mut v, "gateway");
    for (k, val) in [
        ("hassDiscovery", json!(true)),
        ("discoveryPrefix", json!("homeassistant")),
        ("retainedDiscovery", json!(true)),
        ("sendEvents", json!(true)),
    ] {
        g.insert(k.into(), val);
    }
    default(g, "type", json!(0));
    default(g, "payloadType", json!(0));
    default(g, "nodeNames", json!(true));
    default(g, "authEnabled", json!(false));
    default(g, "disableChangelog", json!(true));
    default(g, "notifyNewVersions", json!(false));
    default(g, "values", json!([]));
    default(g, "jobs", json!([]));

    let bytes = serde_json::to_vec_pretty(&v)?;
    runewatt_core::storage::write_atomic(&file, &bytes).context("writing Z-Wave JS UI's settings")?;
    // The security keys and the broker password: Runewatt's (and Z-Wave JS UI's) only.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// `INFO APP: Listening on port 8091` from `2026-11-29 06:09:28.176 INFO APP: Listening on port 8091`
/// (ANSI colors taken out too).
fn tidy(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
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
    let words: Vec<&str> = out.split_whitespace().collect();
    let dated = words.len() > 2
        && words[0].len() == 10
        && words[0].as_bytes()[4] == b'-'
        && words[1].chars().next().is_some_and(|c| c.is_ascii_digit())
        && words[1].contains(':');
    words[if dated { 2 } else { 0 }..].join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidies_log_lines() {
        assert_eq!(
            tidy(
                "\x1b[90m2026-11-29 06:09:28.195\x1b[39m \x1b[32mINFO\x1b[39m \x1b[1mAPP\x1b[22m: Listening on port 18091host 127.0.0.1"
            ),
            "INFO APP: Listening on port 18091host 127.0.0.1"
        );
        assert_eq!(tidy("  plain line "), "plain line");
        assert_eq!(tidy(""), "");
    }

    #[test]
    fn follows_pairing_events() {
        let mut i = Inner {
            saved: Saved::default(),
            phase: Phase::Running,
            error: None,
            progress: (0, 0),
            retry_at: None,
            log: VecDeque::new(),
            pairing: None,
            prompt: None,
            last: None,
        };
        on_event(&mut i, "inclusion_started", br#"{"data":[true]}"#);
        assert_eq!(i.pairing.map(|p| p.0), Some(Pairing::Adding));
        on_event(&mut i, "inclusion_stopped", br#"{"data":[]}"#);
        assert!(i.pairing.is_none());
        on_event(&mut i, "grant_security_classes", br#"{"data":[{"securityClasses":[0,1,7],"clientSideAuth":false}]}"#);
        assert_eq!(i.prompt, Some(Prompt::Grant { classes: vec![0, 1, 7], client_side_auth: false }));
        on_event(&mut i, "validate_dsk", br#"{"data":["-12345-23456-34567-45678-56789-01234-12345"]}"#);
        assert_eq!(i.prompt, Some(Prompt::Pin { dsk: "-12345-23456-34567-45678-56789-01234-12345".into() }));
        on_event(&mut i, "node_added", br#"{"data":[{"id":7,"name":""}]}"#);
        assert!(i.prompt.is_none());
        assert!(i.last.as_deref().unwrap().contains("device 7"));
        on_event(&mut i, "exclusion_started", b"not json");
        assert_eq!(i.pairing.map(|p| p.0), Some(Pairing::Removing));
        on_event(&mut i, "node_removed", br#"{"data":[{"id":7}]}"#);
        assert_eq!(i.last.as_deref(), Some("Removed device 7."));
    }

    #[test]
    fn reads_qr_codes_and_failed_answers() {
        let s2 = format!("9000{}", "1".repeat(60));
        let ss = format!("9001{}", "2".repeat(60));
        assert_eq!(qr_kind(&s2), Ok(QrKind::S2));
        assert_eq!(qr_kind(&ss), Ok(QrKind::SmartStart));
        assert!(qr_kind("12345").unwrap_err().contains("starts with 90"));
        assert!(qr_kind(&format!("9001{}x", "2".repeat(60))).is_err());
        assert!(qr_kind(&format!("9007{}", "2".repeat(60))).unwrap_err().contains("kind"));

        let mut i = Inner {
            saved: Saved::default(),
            phase: Phase::Running,
            error: None,
            progress: (0, 0),
            retry_at: None,
            log: VecDeque::new(),
            pairing: Some((Pairing::Adding, Instant::now())),
            prompt: None,
            last: None,
        };
        on_answer(&mut i, "startInclusion", br#"{"success":true,"message":"Success zwave api call"}"#);
        assert!(i.pairing.is_some() && i.last.is_none());
        on_answer(&mut i, "startInclusion", br#"{"success":false,"message":"Invalid QR code string"}"#);
        assert!(i.pairing.is_none());
        assert_eq!(i.last.as_deref(), Some("Adding a device didn't work: Invalid QR code string"));
        on_answer(&mut i, "getNodes", br#"{"success":false,"message":"x"}"#);
        assert_eq!(i.last.as_deref(), Some("Adding a device didn't work: Invalid QR code string"));
    }

    #[test]
    fn writes_settings_keeping_keys_and_the_owners_changes() {
        let d = tempfile::tempdir().unwrap();
        let mqtt =
            MqttOptions { username: "runewatt".into(), password: "a-long-password".into(), ..MqttOptions::default() };
        let broker: SocketAddr = "127.0.0.1:1883".parse().unwrap();
        write_settings(d.path(), "/dev/serial/by-id/usb-zwa2", broker, &mqtt).unwrap();
        let read =
            || -> Value { serde_json::from_slice(&std::fs::read(d.path().join("settings.json")).unwrap()).unwrap() };
        let v = read();
        assert_eq!(v["zwave"]["port"], "/dev/serial/by-id/usb-zwa2");
        assert_eq!(v["mqtt"]["prefix"], PREFIX);
        assert_eq!(v["mqtt"]["host"], "127.0.0.1");
        assert_eq!(v["mqtt"]["password"], "a-long-password");
        assert_eq!(v["gateway"]["hassDiscovery"], true);
        assert_eq!(v["gateway"]["sendEvents"], true);
        let key = v["zwave"]["securityKeys"]["S2_Authenticated"].as_str().unwrap().to_string();
        assert!(key_ok(Some(&json!(key))));
        assert_ne!(key, v["zwave"]["securityKeys"]["S2_AccessControl"].as_str().unwrap());
        assert!(key_ok(Some(&v["zwave"]["securityKeysLongRange"]["S2_AccessControl"])));

        // The owner changes things in Z-Wave JS UI; a new stick and broker port keep them, and the keys.
        let mut v = v;
        v["gateway"]["nodeNames"] = json!(false);
        v["gateway"]["hassDiscovery"] = json!(false);
        v["zwave"]["securityKeys"]["S0_Legacy"] = json!("short");
        std::fs::write(d.path().join("settings.json"), v.to_string()).unwrap();
        write_settings(d.path(), "/dev/serial/by-id/usb-other", "127.0.0.1:1884".parse().unwrap(), &mqtt).unwrap();
        let w = read();
        assert_eq!(w["zwave"]["port"], "/dev/serial/by-id/usb-other");
        assert_eq!(w["mqtt"]["port"], 1884);
        assert_eq!(w["gateway"]["nodeNames"], false);
        assert_eq!(w["gateway"]["hassDiscovery"], true, "Runewatt relies on discovery");
        assert_eq!(w["zwave"]["securityKeys"]["S2_Authenticated"], key);
        assert!(key_ok(Some(&w["zwave"]["securityKeys"]["S0_Legacy"])), "a broken key is replaced");
    }

    #[test]
    fn says_why_a_machine_cant_run_it() {
        let broker = Broker::new(MqttOptions { password: "a-long-password".into(), ..MqttOptions::default() });
        let d = tempfile::tempdir().unwrap();
        let z = Zwave::with_pack(d.path(), broker, MqttOptions::default(), None);
        assert!(z.start("/dev/x".into()).is_err());
        let s = z.status();
        assert_eq!(s["supported"], false);
        assert_eq!(s["state"], "unsupported");
        assert!(z.add().is_err(), "not running");
    }

    #[test]
    fn links_to_its_page_only_while_it_runs() {
        let broker = Broker::new(MqttOptions { password: "a-long-password".into(), ..MqttOptions::default() });
        let d = tempfile::tempdir().unwrap();
        let pack = Pack { url: String::new(), sha256: String::new(), bytes: 0, name: "zwave-js-ui-test".into() };
        let z = Zwave::with_pack(d.path(), broker, MqttOptions::default(), Some(pack));
        assert!(z.ui_link().is_err());
        *z.ui_port.lock() = Some(4567);
        z.set(Phase::Running, None);
        let link = z.ui_link().unwrap();
        let ticket = link.trim_start_matches("/api/radios/zwave/ui/").trim_end_matches('/');
        assert_eq!(ticket.len(), 48);
        assert_eq!(z.ui_port_for(ticket), Some(4567));
        assert_eq!(z.ui_port_for(&ticket[1..]), None);
        assert_eq!(z.ui_port_for(""), None);
        for _ in 0..MAX_TICKETS + 3 {
            z.ui_link().unwrap();
        }
        assert_eq!(z.tickets.lock().len(), MAX_TICKETS);
        *z.ui_port.lock() = None;
        assert_eq!(z.ui_port_for(ticket), None);
        assert!(same(b"abc", b"abc") && !same(b"abc", b"abd") && !same(b"abc", b"ab"));
    }

    #[test]
    fn hears_events_through_the_broker() {
        let broker = Broker::new(MqttOptions { password: "a-long-password".into(), ..MqttOptions::default() });
        let d = tempfile::tempdir().unwrap();
        let pack = Pack { url: String::new(), sha256: String::new(), bytes: 0, name: "zwave-js-ui-test".into() };
        let z = Zwave::with_pack(d.path(), broker.clone(), MqttOptions::default(), Some(pack));
        broker.publish(
            &format!("{PREFIX}/_EVENTS/ZWAVE_GATEWAY-{NAME}/controller/validate_dsk"),
            br#"{"data":["-11111-22222"]}"#,
            false,
        );
        assert_eq!(z.inner.lock().prompt, Some(Prompt::Pin { dsk: "-11111-22222".into() }));
        // Not shown while it isn't running.
        assert!(z.status()["prompt"].is_null());
        assert!(z.pin("12345").is_err());
    }
}
