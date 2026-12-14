//! Settings › Health: one look at whether the server is well (`runewatt/health`), and Restart
//! Runewatt (`runewatt/restart`), which main.rs carries out the way it starts a downloaded
//! release: the same process id on Unix, so Docker and systemd see one server throughout.
use crate::backups::Backups;
use crate::mqtt_broker::Broker;
use crate::plugins::PluginSystem;
use crate::self_update::Updater;
use crate::server_log::{self, Filter, LogLevel};
use crate::settings::Settings;
use chrono::{DateTime, Utc};
use futures::FutureExt as _;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::Runewatt;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// When this process started (first touched as the first server starts).
static STARTED: LazyLock<(Instant, DateTime<Utc>)> = LazyLock::new(|| (Instant::now(), Utc::now()));

/// The warnings and errors the page shows.
const RECENT_PROBLEMS: usize = 10;
/// A plugin's last error, cut to this many characters.
const ERROR_CHARS: usize = 300;
/// How long the LAN agent gets to answer.
const AGENT_WAIT: Duration = Duration::from_secs(3);

pub struct Health {
    config_dir: PathBuf,
    runewatt: Runewatt,
    settings: Arc<Settings>,
    backups: Arc<Backups>,
    updates: Arc<Updater>,
    plugins: Option<Arc<PluginSystem>>,
    mqtt: Arc<Broker>,
    mqtt_addr: OnceLock<SocketAddr>,
    restart: Notify,
}

impl Health {
    pub fn new(
        config_dir: PathBuf,
        runewatt: Runewatt,
        settings: Arc<Settings>,
        backups: Arc<Backups>,
        updates: Arc<Updater>,
        plugins: Option<Arc<PluginSystem>>,
        mqtt: Arc<Broker>,
    ) -> Arc<Self> {
        LazyLock::force(&STARTED);
        Arc::new(Self {
            config_dir,
            runewatt,
            settings,
            backups,
            updates,
            plugins,
            mqtt,
            mqtt_addr: OnceLock::new(),
            restart: Notify::new(),
        })
    }

    /// Where the MQTT broker listens, once it does.
    pub fn set_mqtt_addr(&self, at: SocketAddr) {
        let _ = self.mqtt_addr.set(at);
    }

    /// Resolves when an admin asked for a restart: shut down and start again.
    pub async fn restart_requested(&self) {
        self.restart.notified().await;
    }

    /// Restart in a moment, once the answer has gone out.
    pub fn request_restart(self: &Arc<Self>) {
        tracing::info!("restart asked for from Settings › Health");
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            me.restart.notify_one();
        });
    }

    /// Everything Settings › Health shows.
    pub async fn report(&self) -> Value {
        let (started, started_at) = *STARTED;
        let tz = self.runewatt.config.read().time_zone.clone();
        let entities = self.runewatt.states.len();
        let automations = self.runewatt.states.all_in_domain("automation");
        let automations_on = automations.iter().filter(|s| s.state == "on").count();
        let lan = self.lan_agent().await;
        let dir = self.config_dir.clone();
        let (databases, disk) =
            tokio::task::spawn_blocking(move || (databases(&dir), disk(&dir))).await.unwrap_or_default();
        let backups = self.backups.list();
        let last_good = backups.iter().find(|b| b.error.is_none() && b.created.is_some());
        let problems = server_log::global()
            .read(&Filter { level: Some(LogLevel::Warning), query: String::new() }, RECENT_PROBLEMS);
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "started_at": started_at,
            "uptime_secs": started.elapsed().as_secs(),
            "now": Utc::now(),
            "time_zone": tz,
            "clock_synced": clock_synced(),
            "databases": databases,
            "disk": disk,
            "backups": {
                "count": backups.len(),
                "last_good": last_good.map(|b| json!({"name": b.name, "created": b.created, "size": b.size})),
                "last_run": self.backups.last_run(),
            },
            "plugins": self.plugins(),
            "updates": self.updates.status(),
            "mqtt": {
                "enabled": self.mqtt.enabled(),
                "listening": self.mqtt_addr.get().map(ToString::to_string),
                "clients": self.mqtt.clients(),
            },
            "lan_agent": lan,
            "counts": {"entities": entities, "automations": automations.len(), "automations_on": automations_on},
            "recent_problems": problems.iter().map(|r| &**r).collect::<Vec<_>>(),
        })
    }

    /// Installed plugins that need setting up or have stopped working.
    fn plugins(&self) -> Value {
        let Some(p) = &self.plugins else { return json!({"enabled": false, "installed": 0, "problems": []}) };
        let list = p.list().unwrap_or_default();
        let problems: Vec<Value> = list
            .iter()
            .filter_map(|v| {
                let status = v["status"].as_str().unwrap_or_default();
                let needs_setup = v["needs_setup"].as_bool().unwrap_or(false);
                if !needs_setup && !matches!(status, "crashed" | "retrying" | "invalid") {
                    return None;
                }
                let id = v["plugin_id"].as_str().or_else(|| v["id"].as_str()).unwrap_or_default();
                let error = v["last_error"]
                    .as_str()
                    .map(|e| server_log::redact(e).chars().take(ERROR_CHARS).collect::<String>());
                Some(json!({
                    "id": id,
                    "name": v["name"].as_str().unwrap_or(id),
                    "status": status,
                    "needs_setup": needs_setup,
                    "last_error": error,
                }))
            })
            .collect();
        json!({"enabled": true, "installed": list.len(), "problems": problems})
    }

    /// Whether the LAN agent set in Settings answers.
    async fn lan_agent(&self) -> Value {
        let Some(addr) = self.settings.effective().plugins.policy.lan_agent.filter(|a| !a.trim().is_empty()) else {
            return json!({"configured": false});
        };
        let parsed = match runewatt_lan::AgentAddr::parse(&addr) {
            Ok(a) => a,
            Err(e) => return json!({"configured": true, "address": addr, "reachable": false, "error": e}),
        };
        let ping = tokio::task::spawn_blocking(move || runewatt_lan::AgentNet::new(parsed, "runewatt").ping());
        match tokio::time::timeout(AGENT_WAIT, ping).await {
            Ok(Ok(Ok(ip))) => json!({"configured": true, "address": addr, "reachable": true, "ip": ip}),
            Ok(Ok(Err(e))) => json!({"configured": true, "address": addr, "reachable": false, "error": e.to_string()}),
            Ok(Err(_)) | Err(_) => {
                json!({"configured": true, "address": addr, "reachable": false, "error": "it didn't answer in time"})
            }
        }
    }
}

/// The database files in the config folder, with their journals, largest first.
fn databases(dir: &Path) -> Vec<Value> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(String, u64)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if !name.ends_with(".db") || !e.file_type().ok()?.is_file() {
                return None;
            }
            let size = |n: &str| std::fs::metadata(dir.join(n)).map(|m| m.len()).unwrap_or(0);
            let bytes = size(&name) + size(&format!("{name}-wal")) + size(&format!("{name}-shm"));
            Some((name, bytes))
        })
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.into_iter().map(|(name, bytes)| json!({"name": name, "bytes": bytes})).collect()
}

/// Free and total space on the disk holding the config folder.
fn disk(dir: &Path) -> Value {
    use sysinfo::{DiskRefreshKind, Disks};
    let Ok(disks) = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage()) else {
        return Value::Null;
    };
    let mounts: Vec<(PathBuf, u64, u64)> =
        disks.iter().map(|d| (d.mount_point().to_path_buf(), d.available_space(), d.total_space())).collect();
    holding(dir, &mounts).map_or(
        Value::Null,
        |(at, available, total)| json!({"mount": at.display().to_string(), "available": available, "total": total}),
    )
}

/// The mount `dir` is on: the one with the longest mount point it's under.
fn holding<'a>(dir: &Path, mounts: &'a [(PathBuf, u64, u64)]) -> Option<&'a (PathBuf, u64, u64)> {
    let candidates = [std::path::absolute(dir).ok(), dir.canonicalize().ok()];
    candidates
        .iter()
        .flatten()
        .filter_map(|d| mounts.iter().filter(|m| d.starts_with(&m.0)).max_by_key(|m| m.0.components().count()))
        .next()
}

/// Whether the kernel's clock is kept in step (by NTP or the like); unknown off Linux.
#[cfg(target_os = "linux")]
#[allow(unsafe_code, reason = "adjtimex(2) has no std equivalent")]
fn clock_synced() -> Option<bool> {
    // SAFETY: a zeroed `timex` (modes 0) only reads the clock's state into it.
    let mut t: libc::timex = unsafe { std::mem::zeroed() };
    // SAFETY: `t` is a valid, writable `timex` for the call.
    let r = unsafe { libc::adjtimex(&raw mut t) };
    (r >= 0).then_some(r != libc::TIME_ERROR)
}

#[cfg(not(target_os = "linux"))]
fn clock_synced() -> Option<bool> {
    None
}

/// `runewatt/health` and `runewatt/restart`.
pub struct HealthExt(pub Arc<Health>);

impl WsExtension for HealthExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "runewatt/health",
                Need::Admin,
                "Version, uptime, databases, disk, backups, plugins needing attention, updates, MQTT, the LAN agent, the clock and recent problems",
            ),
            WsCommandSpec::new(
                "runewatt/restart",
                Need::Admin,
                "Restart Runewatt (confirm: true); connections drop and come back",
            )
            .params(json!({"type": "object", "required": ["confirm"], "properties": {"confirm": {"const": true}}})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let me = self.0.clone();
        match ty {
            "runewatt/health" => Some(async move { Ok(me.report().await) }.boxed()),
            "runewatt/restart" => Some(
                async move {
                    if req.msg.get("confirm") != Some(&Value::Bool(true)) {
                        return Err(WsError::invalid("send confirm: true to restart"));
                    }
                    me.request_restart();
                    Ok(json!({"restarting": true}))
                }
                .boxed(),
            ),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_disk_is_the_longest_mount_holding_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let abs = std::path::absolute(dir.path()).unwrap();
        let root = abs.ancestors().last().unwrap().to_path_buf();
        let parent = abs.parent().unwrap().to_path_buf();
        let mounts = vec![(root, 1, 10), (parent, 2, 20), (PathBuf::from("/nowhere/else"), 3, 30)];
        assert_eq!(holding(dir.path(), &mounts).map(|m| m.1), Some(2));
        assert_eq!(holding(dir.path(), &mounts[2..]), None);
    }

    #[test]
    fn databases_count_their_journals() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("history.db"), [0u8; 100]).unwrap();
        std::fs::write(dir.path().join("history.db-wal"), [0u8; 50]).unwrap();
        std::fs::write(dir.path().join("small.db"), [0u8; 10]).unwrap();
        std::fs::write(dir.path().join("notes.txt"), [0u8; 999]).unwrap();
        let dbs = databases(dir.path());
        assert_eq!(dbs, vec![json!({"name": "history.db", "bytes": 150}), json!({"name": "small.db", "bytes": 10})]);
    }

    #[test]
    fn the_clock_check_answers_or_says_it_cant_tell() {
        // Linux answers; elsewhere it's unknown. Either way it doesn't fail.
        let r = clock_synced();
        assert!(cfg!(target_os = "linux") || r.is_none());
    }
}
