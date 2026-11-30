//! The plugin worker's lockdown (docs/process-isolation.md, release 6), applied by
//! `runewatt plugin-worker` before it reads a byte from the server or starts a thread, so
//! every thread it ever has inherits it:
//!
//! - required: the working directory is `/`, no core files, every fd but 0–3 closed, no new
//!   privileges (setuid binaries and file capabilities stop working), and not dumpable (no
//!   ptrace attach by the same user, `/proc/<pid>/mem` and friends owned by root);
//! - best effort, reported: Landlock with no rules at all, so the worker opens no file and,
//!   from Landlock ABI 4, binds and connects no TCP port; from ABI 6 it also can't reach
//!   abstract Unix sockets or signal processes outside itself.
//!
//! The seccomp allowlist (`seccomp.rs`) comes last, once the worker's socket is set up.
//!
//! `runewatt plugin-worker --self-test` locks down and then tries what the lockdown forbids.

use super::messages::Lockdown;
use std::ffi::CStr;

/// The Landlock syscalls. New syscalls share one number on every architecture (since 5.x).
const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;
const SYS_CLOSE_RANGE: libc::c_long = 436;
const LANDLOCK_CREATE_RULESET_VERSION: libc::c_uint = 1;
const NO_FLAGS: libc::c_uint = 0;
const FIRST_STRAY_FD: libc::c_uint = 4;
/// prctl arguments, full width: the kernel reads unsigned longs and refuses stray bits.
const ON: libc::c_ulong = 1;
const OFF: libc::c_ulong = 0;

/// `struct landlock_ruleset_attr`. Its size tells the kernel which fields are there.
#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

fn os_err(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

/// Lock this process down. `Err` when a required step failed: the worker must not run then.
pub(crate) fn lock_down() -> Result<Lockdown, String> {
    // SAFETY: plain syscalls with constant arguments or pointers to locals that outlive them.
    #[allow(unsafe_code, reason = "the prctl, setrlimit, chdir and close_range calls of the lockdown")]
    unsafe {
        let root: &CStr = c"/";
        if libc::chdir(root.as_ptr()) != 0 {
            return Err(os_err("chdir /"));
        }
        let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if libc::setrlimit(libc::RLIMIT_CORE, &none) != 0 {
            return Err(os_err("no core files"));
        }
        close_stray_fds()?;
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, ON, OFF, OFF, OFF) != 0 {
            return Err(os_err("no new privileges"));
        }
        if libc::prctl(libc::PR_SET_DUMPABLE, OFF, OFF, OFF, OFF) != 0 {
            return Err(os_err("not dumpable"));
        }
    }
    let mut lockdown = Lockdown { no_new_privs: true, not_dumpable: true, ..Lockdown::default() };
    match landlock() {
        Ok((abi, fs, net, scoped)) => {
            lockdown.landlock_abi = abi;
            lockdown.landlock_fs = fs;
            lockdown.landlock_net = net;
            lockdown.landlock_scoped = scoped;
        }
        Err(e) => lockdown.landlock_error = Some(e),
    }
    Ok(lockdown)
}

/// Close every fd above 3 (the protocol socket).
fn close_stray_fds() -> Result<(), String> {
    // SAFETY: closes fds this process owns and nothing in it uses (nothing has run yet).
    #[allow(unsafe_code, reason = "close_range, or closing each fd /proc/self/fd lists")]
    unsafe {
        if libc::syscall(SYS_CLOSE_RANGE, FIRST_STRAY_FD, libc::c_uint::MAX, NO_FLAGS) == 0 {
            return Ok(());
        }
        // Before Linux 5.9: list them. The listing's own fd is closed last, by drop.
        let entries = std::fs::read_dir("/proc/self/fd").map_err(|e| format!("listing open fds: {e}"))?;
        let fds: Vec<i32> =
            entries.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok()).filter(|fd| *fd > 3).collect();
        for fd in fds {
            libc::close(fd);
        }
    }
    Ok(())
}

/// A Landlock ruleset that handles every access right this kernel knows and allows none.
/// `(abi, fs, net, scoped)` for what was restricted.
#[allow(unsafe_code, reason = "the Landlock syscalls")]
fn landlock() -> Result<(u32, bool, bool, bool), String> {
    // SAFETY: the Landlock syscalls take a pointer to a local `RulesetAttr` and its size, or
    // null and 0 to ask for the ABI version; the ruleset fd is closed after use.
    unsafe {
        let abi = libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            std::ptr::null::<RulesetAttr>(),
            0usize,
            LANDLOCK_CREATE_RULESET_VERSION,
        );
        if abi < 1 {
            let e = std::io::Error::last_os_error();
            return Err(match e.raw_os_error() {
                Some(libc::ENOSYS) => "this kernel has no Landlock (5.13 or later)".into(),
                Some(libc::EOPNOTSUPP) => "Landlock is turned off in this kernel (add it to lsm=)".into(),
                _ => format!("Landlock: {e}"),
            });
        }
        let abi = abi as u32;
        // Every filesystem right of each ABI: 13 in ABI 1, then REFER (2), TRUNCATE (3) and
        // IOCTL_DEV (5).
        let fs_bits = match abi {
            1 => 13,
            2 => 14,
            3 | 4 => 15,
            _ => 16,
        };
        let attr = RulesetAttr {
            handled_access_fs: (1u64 << fs_bits) - 1,
            // BIND_TCP and CONNECT_TCP, from ABI 4.
            handled_access_net: if abi >= 4 { 0b11 } else { 0 },
            // ABSTRACT_UNIX_SOCKET and SIGNAL, from ABI 6.
            scoped: if abi >= 6 { 0b11 } else { 0 },
        };
        let size = match abi {
            1..=3 => 8,
            4 | 5 => 16,
            _ => size_of::<RulesetAttr>(),
        };
        let fd = libc::syscall(SYS_LANDLOCK_CREATE_RULESET, &raw const attr, size, NO_FLAGS);
        if fd < 0 {
            return Err(os_err("Landlock ruleset"));
        }
        let fd = fd as libc::c_int;
        let r = libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, fd, NO_FLAGS);
        let err = (r != 0).then(|| os_err("Landlock restrict"));
        libc::close(fd);
        match err {
            Some(e) => Err(e),
            None => Ok((abi, true, abi >= 4, abi >= 6)),
        }
    }
}

/// How a forked probe ended.
enum Probe {
    Exited(i32),
    Signaled(i32),
}

/// Run `probe` in a forked child that locked itself down, seccomp included. The seccomp probes
/// need a process of their own: a forbidden syscall kills it.
fn in_locked_child(probe: fn() -> i32) -> Result<Probe, String> {
    // SAFETY: the child only locks down, runs the probe and exits with `_exit`; the parent
    // waits for it.
    #[allow(unsafe_code, reason = "fork and waitpid for the seccomp probes")]
    unsafe {
        let pid = libc::fork();
        if pid < 0 {
            return Err(os_err("fork"));
        }
        if pid == 0 {
            let code = match lock_down() {
                Ok(mut l) => match super::seccomp::install(super::seccomp::log_only(), &mut l) {
                    Ok(()) => probe(),
                    Err(_) => 90,
                },
                Err(_) => 91,
            };
            libc::_exit(code);
        }
        let mut status = 0;
        if libc::waitpid(pid, &mut status, 0) != pid {
            return Err(os_err("waitpid"));
        }
        Ok(if libc::WIFSIGNALED(status) {
            Probe::Signaled(libc::WTERMSIG(status))
        } else {
            Probe::Exited(libc::WEXITSTATUS(status))
        })
    }
}

/// A syscall the filter forbids: `socket`. 0 when it got through.
fn try_socket() -> i32 {
    // SAFETY: a plain syscall; the fd, if any, is left to `_exit`.
    #[allow(unsafe_code, reason = "the forbidden syscall the seccomp probe makes")]
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    if fd >= 0 { 0 } else { 3 }
}

/// What the worker does: start a thread and run an async runtime. 0 when it worked.
fn try_threads() -> i32 {
    let thread = std::thread::Builder::new().name("probe".into()).spawn(|| 7);
    let Ok(Ok(7)) = thread.map(std::thread::JoinHandle::join) else { return 4 };
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build();
    let Ok(rt) = rt else { return 5 };
    let n = rt.block_on(async { tokio::spawn(async { 2 + 2 }).await.unwrap_or(0) });
    if n == 4 { 0 } else { 6 }
}

/// `runewatt plugin-worker --self-test`: lock down, then try what the lockdown forbids. Prints
/// one line per check; exit code 0 when everything the lockdown reported holds.
pub(crate) fn self_test() -> i32 {
    // seccomp first, in children, while this process can still fork and open files.
    let log_only = super::seccomp::log_only();
    let forbidden = in_locked_child(try_socket);
    let threads = in_locked_child(try_threads);
    let mut seccomp_failed = false;
    match (&forbidden, log_only) {
        (Ok(Probe::Signaled(libc::SIGSYS)), false) => println!("ok   seccomp kills a forbidden syscall (socket)"),
        (Ok(Probe::Exited(0)), true) => println!("skip seccomp kills: log only ({})", super::seccomp::SECCOMP_ENV),
        (other, _) => {
            println!("FAIL seccomp kills a forbidden syscall: {}", describe(other));
            seccomp_failed = true;
        }
    }
    match &threads {
        Ok(Probe::Exited(0)) => println!("ok   seccomp lets threads and the async runtime start"),
        other => {
            println!("FAIL seccomp lets threads and the async runtime start: {}", describe(other));
            seccomp_failed = true;
        }
    }
    // Something for close_stray_fds to close.
    let stray = std::fs::File::open("/proc/self/status").ok();
    let lockdown = match lock_down() {
        Ok(l) => l,
        Err(e) => {
            println!("FAIL lockdown: {e}");
            return 1;
        }
    };
    std::mem::forget(stray);
    let mut failed = false;
    let mut check = |ok: bool, what: &str| {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        failed |= !ok;
    };
    // SAFETY: read-only queries with constant arguments and pointers to locals.
    #[allow(unsafe_code, reason = "the prctl, getrlimit, fcntl and socket probes of the self-test")]
    unsafe {
        check(libc::prctl(libc::PR_GET_NO_NEW_PRIVS, OFF, OFF, OFF, OFF) == 1, "no new privileges");
        check(libc::prctl(libc::PR_GET_DUMPABLE, OFF, OFF, OFF, OFF) == 0, "not dumpable");
        let mut core = libc::rlimit { rlim_cur: 1, rlim_max: 1 };
        check(libc::getrlimit(libc::RLIMIT_CORE, &mut core) == 0 && core.rlim_max == 0, "no core files");
        check((4..256).all(|fd| libc::fcntl(fd, libc::F_GETFD) == -1), "no fds open above 3");
        let mut cwd = [0u8; 8];
        let at_root = !libc::getcwd(cwd.as_mut_ptr().cast(), cwd.len()).is_null() && cwd[..2] == *b"/\0";
        check(at_root, "working directory is /");

        match &lockdown.landlock_error {
            Some(e) => println!("skip Landlock: {e}"),
            None => println!("info Landlock ABI {}", lockdown.landlock_abi),
        }
        let opened = std::fs::File::open("/etc/passwd");
        if lockdown.landlock_fs {
            let denied = matches!(&opened, Err(e) if e.raw_os_error() == Some(libc::EACCES));
            check(denied, "opening a file is refused (Landlock)");
        } else {
            println!("skip opening a file: no Landlock filesystem rules");
        }
        if lockdown.landlock_net {
            let refused = |r: std::io::Result<()>| matches!(r, Err(e) if e.raw_os_error() == Some(libc::EACCES));
            check(
                refused(std::net::TcpListener::bind("127.0.0.1:0").map(drop)),
                "binding a TCP port is refused (Landlock)",
            );
            let connect = std::net::TcpStream::connect("127.0.0.1:9").map(drop);
            check(refused(connect), "connecting over TCP is refused (Landlock)");
        } else {
            println!("skip TCP: needs Landlock ABI 4");
        }
    }
    i32::from(failed || seccomp_failed)
}

fn describe(probe: &Result<Probe, String>) -> String {
    match probe {
        Ok(Probe::Exited(code)) => format!("exited with {code}"),
        Ok(Probe::Signaled(sig)) => format!("killed by signal {sig}"),
        Err(e) => e.clone(),
    }
}
