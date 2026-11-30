//! The plugin workers' memory cap (docs/process-isolation.md): a cgroup v2 child of the
//! server's own cgroup with `memory.max` set, where that cgroup is delegated to Runewatt
//! (systemd `Delegate=`, or a container given its cgroup writable), and a leaf under it for each
//! trust tier's worker. Elsewhere there's no cap, and the reason is reported.
//!
//! cgroup v2 lets a cgroup hand controllers to its children only while it has no processes of
//! its own, so the server moves itself into a sibling leaf first:
//!
//! ```text
//! <the server's cgroup>/          cgroup.subtree_control: +memory (+pids)
//!     runewatt-server/            the server
//!     runewatt-plugin-workers/    memory.max (every plugin together), memory.swap.max 0;
//!                                 cgroup.subtree_control: +memory (+pids)
//!         trusted/                a worker: memory.oom.group 1, and pids.max where the pids
//!         community/              controller is delegated too
//!         sideloaded/
//! ```
//!
//! `pids.max` ([`WORKER_TASKS`]) keeps a worker from starting threads until the server's user, or
//! the machine, can't start any more (v0.4 review). A thread costs almost no memory, so the memory
//! cap doesn't stop that.
//!
//! A worker moves itself in between fork and exec (writing `0` to `cgroup.procs`), before it
//! allocates anything, so all its memory is charged there. When the workers together go over,
//! the kernel kills one of them, whole; the server then starts a new one, as after any other
//! worker death.
//!
//! Plain file operations, so the setup is unit-tested everywhere on a directory standing in for
//! the cgroup tree.

use std::path::{Path, PathBuf};

use super::WorkerTier;

/// The cap in MiB, overriding [`DEFAULT_MEMORY_BYTES`]. `0` turns the cap off.
pub const MEMORY_ENV: &str = "RUNEWATT_PLUGIN_WORKER_MEMORY_MB";

/// The cap for every plugin together, in all the workers: four plugins at the largest memory a
/// plugin may be given (256 MiB).
pub const DEFAULT_MEMORY_BYTES: u64 = 1 << 30;

/// Threads and processes a worker may have at once: far more than its runtime's threads.
pub const WORKER_TASKS: u32 = 512;

const MOUNT: &str = "/sys/fs/cgroup";
const SERVER_LEAF: &str = "runewatt-server";
const WORKERS: &str = "runewatt-plugin-workers";
/// Where versions before per-tier workers put their one worker. Removed when found empty.
const OLD_WORKER_LEAF: &str = "runewatt-plugin-worker";

/// A cgroup set up for one worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemoryCap {
    /// The worker's cgroup directory.
    pub dir: PathBuf,
    /// The cap, shared by every worker.
    pub bytes: u64,
}

/// Every tier's cgroup, indexed by [`WorkerTier::index`].
pub(crate) type MemoryCaps = [MemoryCap; WorkerTier::ALL.len()];

impl MemoryCap {
    /// The file the worker writes `0` to, to move itself in.
    pub fn procs(&self) -> PathBuf {
        self.dir.join("cgroup.procs")
    }

    /// The `oom_kill` count from `memory.events`: this tier's workers the kernel killed when the
    /// workers went over.
    pub fn oom_kills(&self) -> Option<u64> {
        let events = std::fs::read_to_string(self.dir.join("memory.events")).ok()?;
        events.lines().find_map(|l| l.strip_prefix("oom_kill "))?.trim().parse().ok()
    }

    /// The memory charged to the worker right now, page cache included.
    pub fn current(&self) -> Option<u64> {
        std::fs::read_to_string(self.dir.join("memory.current")).ok()?.trim().parse().ok()
    }

    /// Whether process `pid` is in the worker's cgroup, from the cgroup's own member list.
    /// Not `/proc/<pid>/cgroup`: the worker isn't dumpable, and under `ProtectProc=invisible`
    /// (the packaged unit) that hides its `/proc` entry even from the server.
    pub fn holds(&self, pid: u32) -> bool {
        std::fs::read_to_string(self.procs()).is_ok_and(|s| lists_pid(&s, pid))
    }
}

/// The cap asked for: [`MEMORY_ENV`] in MiB, else the default. `None` when turned off.
pub(crate) fn wanted_bytes() -> Result<Option<u64>, String> {
    match std::env::var(MEMORY_ENV) {
        Err(_) => Ok(Some(DEFAULT_MEMORY_BYTES)),
        Ok(v) => match v.trim().parse::<u64>() {
            Ok(0) => Ok(None),
            Ok(mib) if mib < 32 => Err(format!("{MEMORY_ENV}={mib} is below the 32 MiB minimum")),
            Ok(mib) => Ok(Some(mib.saturating_mul(1 << 20))),
            Err(_) => Err(format!("{MEMORY_ENV}={v:?} isn't a number of MiB")),
        },
    }
}

/// Set up the workers' cgroups under this process's own, capped at `bytes` together.
pub(crate) fn set_up(bytes: u64) -> Result<MemoryCaps, String> {
    let own = std::fs::read_to_string("/proc/self/cgroup").map_err(|e| format!("can't read /proc/self/cgroup: {e}"))?;
    root_may_use(&own)?;
    set_up_in(Path::new(MOUNT), &own, std::process::id(), bytes)
}

/// Root can write any cgroup, delegated or not; systemd owns the ones it didn't delegate. As
/// root, only a delegated cgroup (systemd marks it with `trusted.delegate`) or a container's
/// own cgroup namespace (where the server's cgroup is `/`) is used.
#[cfg(target_os = "linux")]
fn root_may_use(proc_cgroup: &str) -> Result<(), String> {
    // SAFETY: geteuid has no preconditions.
    #[allow(unsafe_code, reason = "geteuid")]
    let root = unsafe { libc::geteuid() } == 0;
    let Some(own) = own_cgroup(proc_cgroup) else { return Ok(()) };
    let own = own.strip_suffix(&format!("/{SERVER_LEAF}")).unwrap_or(own);
    if !root || own == "/" {
        return Ok(());
    }
    let path = format!("{MOUNT}{own}\0");
    // SAFETY: both strings are NUL-terminated; a zero-size read only asks whether it exists.
    #[allow(unsafe_code, reason = "getxattr: is the cgroup delegated")]
    let marked =
        unsafe { libc::getxattr(path.as_ptr().cast(), c"trusted.delegate".as_ptr(), std::ptr::null_mut(), 0) } >= 0;
    if marked {
        Ok(())
    } else {
        Err("Runewatt runs as root in a cgroup that isn't delegated to it; with systemd, set Delegate=memory".into())
    }
}

#[cfg(not(target_os = "linux"))]
fn root_may_use(_proc_cgroup: &str) -> Result<(), String> {
    Err("cgroups are Linux only".into())
}

/// The cgroup v2 path in a `/proc/<pid>/cgroup` file (the `0::` line).
fn own_cgroup(proc_cgroup: &str) -> Option<&str> {
    proc_cgroup.lines().find_map(|l| l.strip_prefix("0::")).map(str::trim)
}

/// Whether a `cgroup.procs` listing has `pid` in it.
fn lists_pid(procs: &str, pid: u32) -> bool {
    procs.lines().any(|l| l.trim().parse() == Ok(pid))
}

fn has_word(path: &Path, word: &str) -> Result<bool, std::io::Error> {
    // The kernel lists controllers bare; the tests' stand-in keeps what was written ("+memory").
    Ok(std::fs::read_to_string(path)?.split_whitespace().any(|w| w.trim_start_matches('+') == word))
}

fn make_dir(dir: &Path) -> Result<(), std::io::Error> {
    match std::fs::create_dir(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

fn set_up_in(mount: &Path, proc_cgroup: &str, pid: u32, bytes: u64) -> Result<MemoryCaps, String> {
    let own = own_cgroup(proc_cgroup).ok_or("no cgroup v2 (the system uses cgroup v1)")?;
    // Already in our own leaf: a server that restarted in place, or a second manager.
    let own = own.strip_suffix(&format!("/{SERVER_LEAF}")).unwrap_or(own);
    let parent = mount.join(own.trim_start_matches('/'));
    let not_delegated = |what: &str, e: std::io::Error| {
        format!("can't {what} in {} ({e}); the cgroup isn't delegated to Runewatt", parent.display())
    };
    match has_word(&parent.join("cgroup.controllers"), "memory") {
        Ok(true) => {}
        Ok(false) => {
            return Err(format!(
                "the memory controller isn't available in {}; with systemd, set Delegate=memory",
                parent.display()
            ));
        }
        Err(e) => return Err(format!("no cgroup v2 at {} ({e})", parent.display())),
    }
    let pids = has_word(&parent.join("cgroup.controllers"), "pids").unwrap_or(false);
    let workers = parent.join(WORKERS);
    make_dir(&workers).map_err(|e| not_delegated("create a cgroup", e))?;
    // An earlier version's worker cgroup, unused now. A worker still in it keeps it.
    let _ = std::fs::remove_dir(parent.join(OLD_WORKER_LEAF));
    if !has_word(&parent.join("cgroup.subtree_control"), "memory").unwrap_or(false) {
        let server = parent.join(SERVER_LEAF);
        make_dir(&server).map_err(|e| not_delegated("create a cgroup", e))?;
        std::fs::write(server.join("cgroup.procs"), pid.to_string())
            .map_err(|e| not_delegated("move the server into its own cgroup", e))?;
        let on = if pids { "+memory +pids" } else { "+memory" };
        std::fs::write(parent.join("cgroup.subtree_control"), on).map_err(|e| {
            // EBUSY: other processes share the server's cgroup.
            format!(
                "can't enable the memory controller in {} ({e}); is another process in that cgroup?",
                parent.display()
            )
        })?;
    }
    std::fs::write(workers.join("memory.max"), bytes.to_string()).map_err(|e| not_delegated("set memory.max", e))?;
    // Without swap the cap is the cap. Not every kernel has swap accounting.
    let _ = std::fs::write(workers.join("memory.swap.max"), "0");
    // Set up by an earlier version, with memory alone.
    if pids && !has_word(&parent.join("cgroup.subtree_control"), "pids").unwrap_or(false) {
        let _ = std::fs::write(parent.join("cgroup.subtree_control"), "+pids");
    }
    // The workers' cgroup holds no process itself, so it may hand its controllers down.
    let on = if pids { "+memory +pids" } else { "+memory" };
    std::fs::write(workers.join("cgroup.subtree_control"), on)
        .map_err(|e| not_delegated("enable the memory controller", e))?;
    let leaf = |tier: WorkerTier| -> Result<MemoryCap, String> {
        let dir = workers.join(tier.name());
        make_dir(&dir).map_err(|e| not_delegated("create a cgroup", e))?;
        // An OOM kill takes the whole worker, not one of its threads.
        let _ = std::fs::write(dir.join("memory.oom.group"), "1");
        if pids && let Err(e) = std::fs::write(dir.join("pids.max"), WORKER_TASKS.to_string()) {
            tracing::warn!("plugin worker: can't set pids.max in {} ({e})", dir.display());
        }
        Ok(MemoryCap { dir, bytes })
    };
    let [a, b, c] = WorkerTier::ALL;
    Ok([leaf(a)?, leaf(b)?, leaf(c)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_pid_matches_whole_lines() {
        assert!(lists_pid("12\n345\n", 345));
        assert!(!lists_pid("12\n3456\n", 345));
        assert!(!lists_pid("", 1));
    }

    fn tree(controllers: &str, subtree: &str) -> (tempfile::TempDir, PathBuf) {
        let mount = tempfile::tempdir().unwrap();
        let parent = mount.path().join("system.slice/runewatt.service");
        std::fs::create_dir_all(&parent).unwrap();
        std::fs::write(parent.join("cgroup.controllers"), controllers).unwrap();
        std::fs::write(parent.join("cgroup.subtree_control"), subtree).unwrap();
        (mount, parent)
    }

    const PROC: &str = "0::/system.slice/runewatt.service\n";

    #[test]
    fn a_delegated_cgroup_gets_a_capped_child_and_the_server_moves_aside() {
        let (mount, parent) = tree("cpu io memory pids", "");
        // An earlier version's worker cgroup, now empty.
        std::fs::create_dir(parent.join(OLD_WORKER_LEAF)).unwrap();
        let caps = set_up_in(mount.path(), PROC, 4242, 512 << 20).unwrap();
        let workers = parent.join(WORKERS);
        assert_eq!(std::fs::read_to_string(workers.join("memory.max")).unwrap(), "536870912");
        assert_eq!(std::fs::read_to_string(workers.join("memory.swap.max")).unwrap(), "0");
        assert_eq!(std::fs::read_to_string(workers.join("cgroup.subtree_control")).unwrap(), "+memory +pids");
        assert_eq!(std::fs::read_to_string(parent.join("runewatt-server/cgroup.procs")).unwrap(), "4242");
        assert_eq!(std::fs::read_to_string(parent.join("cgroup.subtree_control")).unwrap(), "+memory +pids");
        assert!(!parent.join(OLD_WORKER_LEAF).exists());
        for (cap, tier) in caps.iter().zip(WorkerTier::ALL) {
            assert_eq!(cap.dir, workers.join(tier.name()));
            assert_eq!(cap.bytes, 512 << 20);
            assert_eq!(std::fs::read_to_string(cap.dir.join("memory.oom.group")).unwrap(), "1");
            assert_eq!(std::fs::read_to_string(cap.dir.join("pids.max")).unwrap(), "512");
        }
        let cap = &caps[WorkerTier::Sideloaded.index()];
        assert_eq!(cap.procs(), parent.join("runewatt-plugin-workers/sideloaded/cgroup.procs"));

        std::fs::write(cap.dir.join("memory.events"), "low 0\nhigh 0\nmax 3\noom 1\noom_kill 1\n").unwrap();
        assert_eq!(cap.oom_kills(), Some(1));
        std::fs::write(cap.dir.join("memory.current"), "1048576\n").unwrap();
        assert_eq!(cap.current(), Some(1 << 20));
    }

    #[test]
    fn a_server_already_in_its_leaf_sets_up_the_same_cgroup() {
        let (mount, parent) = tree("memory", "memory");
        let proc = "0::/system.slice/runewatt.service/runewatt-server\n";
        let caps = set_up_in(mount.path(), proc, 1, 64 << 20).unwrap();
        assert_eq!(caps[0].dir, parent.join("runewatt-plugin-workers/trusted"));
        // The controller was already on: the server wasn't moved again.
        assert!(!parent.join("runewatt-server/cgroup.procs").exists());
        // Without the pids controller, no pids.max.
        assert!(!caps[0].dir.join("pids.max").exists());
        let workers = parent.join(WORKERS);
        assert_eq!(std::fs::read_to_string(workers.join("cgroup.subtree_control")).unwrap(), "+memory");
    }

    #[test]
    fn without_cgroup_v2_or_the_memory_controller_the_reason_is_reported() {
        let (mount, _) = tree("cpu pids", "");
        let err = set_up_in(mount.path(), PROC, 1, 1 << 30).unwrap_err();
        assert!(err.contains("Delegate=memory"), "{err}");
        let err = set_up_in(mount.path(), "12:memory:/user.slice\n", 1, 1 << 30).unwrap_err();
        assert!(err.contains("cgroup v1"), "{err}");
        let err = set_up_in(mount.path(), "0::/elsewhere\n", 1, 1 << 30).unwrap_err();
        assert!(err.contains("no cgroup v2"), "{err}");
    }

    #[test]
    fn the_proc_file_names_the_v2_cgroup() {
        assert_eq!(own_cgroup("1:name=systemd:/x\n0::/user.slice/a.scope\n"), Some("/user.slice/a.scope"));
        assert_eq!(own_cgroup("0::/\n"), Some("/"));
        assert_eq!(own_cgroup(""), None);
    }
}
