//! The plugin worker's seccomp filter (docs/process-isolation.md): the last step of
//! the lockdown. Only the syscalls the worker's engine, runtime and socket need get through;
//! anything else kills the worker. So no `socket`, `connect`, `bind`, `execve`, `ptrace` or
//! `kill`, whatever code ends up running in it.
//!
//! - `openat` (and `open`) fail with `EACCES` instead of killing: libraries probe files and
//!   carry on without them (the CPU count from cgroup files), as they do under Landlock.
//!   Nothing is opened either way.
//! - `socketpair` only for Unix sockets (the async runtime's signal handling makes one):
//!   unnamed and connected to each other, so they reach nothing.
//! - `clone` only with `CLONE_THREAD`: new threads, never new processes. `clone3` answers
//!   `ENOSYS`, which makes the C library fall back to `clone` (its flags are in memory, out of
//!   the filter's reach).
//! - `tgkill` only on the worker itself (an abort raises a signal on its own thread).
//! - `prctl` only `PR_SET_NAME` (thread names); any other option fails with `EPERM`, so not
//!   `PR_SET_DUMPABLE` back on. The allocator names its memory and turns transparent huge
//!   pages off through `prctl`, and carries on when it can't.
//! - `access` and `faccessat` fail with `EACCES`, `mbind` with `EPERM`: the allocator probes
//!   `/sys` for NUMA nodes and pins memory to one, and does without.
//! - `fcntl` without `F_SETOWN`, `F_SETOWN_EX` or `F_SETSIG` (`EPERM`): those point a
//!   socket's signals at another process, and the server shares the worker's user, so the
//!   worker could send it SIGKILL or SIGSTOP through its own socket.
//! - `prlimit64` only on the worker itself: never lowering the server's limits.
//! - The architecture is checked first, and on x86-64 the x32 syscall numbers are refused.
//!
//! With `RUNEWATT_PLUGIN_WORKER_SECCOMP=log` in the server's environment, the worker logs
//! what it would have been killed for (the kernel's audit log: `dmesg | grep type=1326`)
//! instead of being killed, to find what a new kernel, C library or architecture needs.

use super::messages::Lockdown;

/// Passed through to the worker by the server: `log` makes the filter log instead of kill.
pub const SECCOMP_ENV: &str = "RUNEWATT_PLUGIN_WORKER_SECCOMP";

#[cfg(target_arch = "x86_64")]
const AUDIT_ARCH: u32 = 0xC000_003E;
#[cfg(target_arch = "aarch64")]
const AUDIT_ARCH: u32 = 0xC000_00B7;
/// x32 syscalls on x86-64 have this bit set.
#[cfg(target_arch = "x86_64")]
const X32_SYSCALL_BIT: u32 = 0x4000_0000;

const PR_SET_NAME: u32 = 15;
const F_SETOWN: u32 = 8;
const F_SETSIG: u32 = 10;
const F_SETOWN_EX: u32 = 15;
const ENOSYS: u32 = 38;
const EACCES: u32 = 13;
const EPERM: u32 = 1;
const AF_UNIX: u32 = 1;

// seccomp_data: nr at 0, arch at 4, the instruction pointer at 8, args from 16 (8 bytes each,
// the low word first on these little-endian architectures).
const OFF_NR: u32 = 0;
const OFF_ARCH: u32 = 4;
const OFF_ARG0_LOW: u32 = 16;
const OFF_ARG1_LOW: u32 = 24;

/// BPF_LD | BPF_W | BPF_ABS (the first two are 0).
const LD_W_ABS: u16 = 0x20;
const JEQ_K: u16 = 0x05 | 0x10;
const JGE_K: u16 = 0x05 | 0x30;
const JSET_K: u16 = 0x05 | 0x40;
const RET_K: u16 = 0x06;

/// Syscalls x86-64 still has that arm64 replaced.
#[cfg(target_arch = "x86_64")]
const OLD_SYSCALLS: &[libc::c_long] = &[libc::SYS_epoll_wait, libc::SYS_poll, libc::SYS_getrlimit];
#[cfg(target_arch = "aarch64")]
const OLD_SYSCALLS: &[libc::c_long] = &[];
const NO_FLAGS: libc::c_uint = 0;

/// Syscalls refused with an error instead of killing the worker: probes that carry on
/// without them (the allocator's NUMA checks).
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn refused() -> Vec<(libc::c_long, u32)> {
    let mut v = vec![(libc::SYS_faccessat, EACCES), (libc::SYS_faccessat2, EACCES), (libc::SYS_mbind, EPERM)];
    #[cfg(target_arch = "x86_64")]
    v.push((libc::SYS_access, EACCES));
    v
}

/// The syscalls allowed outright.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn allowed() -> Vec<libc::c_long> {
    use libc::*;
    let mut v = vec![
        // The socket to the server, and stderr.
        SYS_read,
        SYS_write,
        SYS_readv,
        SYS_writev,
        SYS_recvfrom,
        SYS_sendto,
        SYS_recvmsg,
        SYS_sendmsg,
        SYS_shutdown,
        SYS_close,
        // Memory: wasm linear memories, guard pages, Cranelift's code, copy-on-write images.
        SYS_mmap,
        SYS_munmap,
        SYS_mprotect,
        SYS_madvise,
        SYS_mremap,
        SYS_brk,
        SYS_memfd_create,
        SYS_ftruncate,
        SYS_fstat,
        SYS_newfstatat,
        SYS_statx,
        SYS_lseek,
        SYS_pread64,
        SYS_pwrite64,
        // Threads and the async runtime.
        SYS_futex,
        SYS_set_robust_list,
        SYS_rseq,
        SYS_membarrier,
        SYS_exit,
        SYS_exit_group,
        SYS_sched_yield,
        SYS_sched_getaffinity,
        SYS_epoll_create1,
        SYS_epoll_ctl,
        SYS_epoll_pwait,
        SYS_epoll_pwait2,
        SYS_eventfd2,
        SYS_ppoll,
        // Signals: wasm traps arrive as SIGSEGV/SIGILL on the faulting thread.
        SYS_rt_sigaction,
        SYS_rt_sigprocmask,
        SYS_rt_sigreturn,
        SYS_sigaltstack,
        SYS_restart_syscall,
        // Time, randomness, identity.
        SYS_clock_gettime,
        SYS_clock_getres,
        SYS_clock_nanosleep,
        SYS_nanosleep,
        SYS_getrandom,
        SYS_getpid,
        SYS_gettid,
        SYS_getppid,
        SYS_getuid,
        SYS_uname,
        SYS_getcpu,
    ];
    v.extend_from_slice(OLD_SYSCALLS);
    v
}

#[derive(Clone, Copy)]
enum To {
    Next,
    Skip(u8),
    Allow,
    Default,
    Kill,
}

enum Ins {
    Load(u32),
    Jump(u16, u32, To, To),
    Ret(u32),
}

/// The filter as BPF, for `default` (kill, or log) on anything not allowed.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn program(default: u32, pid: u32) -> Vec<libc::sock_filter> {
    let nr = |n: libc::c_long| n as u32;
    let mut p = vec![Ins::Load(OFF_ARCH), Ins::Jump(JEQ_K, AUDIT_ARCH, To::Next, To::Kill), Ins::Load(OFF_NR)];
    #[cfg(target_arch = "x86_64")]
    p.push(Ins::Jump(JGE_K, X32_SYSCALL_BIT, To::Kill, To::Next));
    // The syscalls with an argument check: each block leaves the accumulator alone when the
    // number doesn't match (it skips over the block).
    p.extend([
        Ins::Jump(JEQ_K, nr(libc::SYS_clone), To::Next, To::Skip(2)),
        Ins::Load(OFF_ARG0_LOW),
        Ins::Jump(JSET_K, libc::CLONE_THREAD as u32, To::Allow, To::Default),
        Ins::Jump(JEQ_K, nr(libc::SYS_clone3), To::Next, To::Skip(1)),
        Ins::Ret(libc::SECCOMP_RET_ERRNO | ENOSYS),
        Ins::Jump(JEQ_K, nr(libc::SYS_tgkill), To::Next, To::Skip(2)),
        Ins::Load(OFF_ARG0_LOW),
        Ins::Jump(JEQ_K, pid, To::Allow, To::Default),
        Ins::Jump(JEQ_K, nr(libc::SYS_prctl), To::Next, To::Skip(3)),
        Ins::Load(OFF_ARG0_LOW),
        Ins::Jump(JEQ_K, PR_SET_NAME, To::Allow, To::Next),
        Ins::Ret(libc::SECCOMP_RET_ERRNO | EPERM),
        Ins::Jump(JEQ_K, nr(libc::SYS_fcntl), To::Next, To::Skip(5)),
        Ins::Load(OFF_ARG1_LOW),
        Ins::Jump(JEQ_K, F_SETOWN, To::Skip(2), To::Next),
        Ins::Jump(JEQ_K, F_SETOWN_EX, To::Skip(1), To::Next),
        Ins::Jump(JEQ_K, F_SETSIG, To::Next, To::Allow),
        Ins::Ret(libc::SECCOMP_RET_ERRNO | EPERM),
        // prlimit64 on pid 0 (itself) or its own pid.
        Ins::Jump(JEQ_K, nr(libc::SYS_prlimit64), To::Next, To::Skip(3)),
        Ins::Load(OFF_ARG0_LOW),
        Ins::Jump(JEQ_K, 0, To::Allow, To::Next),
        Ins::Jump(JEQ_K, pid, To::Allow, To::Default),
        Ins::Jump(JEQ_K, nr(libc::SYS_socketpair), To::Next, To::Skip(2)),
        Ins::Load(OFF_ARG0_LOW),
        Ins::Jump(JEQ_K, AF_UNIX, To::Allow, To::Default),
        Ins::Jump(JEQ_K, nr(libc::SYS_openat), To::Next, To::Skip(1)),
        Ins::Ret(libc::SECCOMP_RET_ERRNO | EACCES),
    ]);
    #[cfg(target_arch = "x86_64")]
    p.extend([Ins::Jump(JEQ_K, nr(libc::SYS_open), To::Next, To::Skip(1)), Ins::Ret(libc::SECCOMP_RET_ERRNO | EACCES)]);
    for (n, errno) in refused() {
        p.extend([Ins::Jump(JEQ_K, nr(n), To::Next, To::Skip(1)), Ins::Ret(libc::SECCOMP_RET_ERRNO | errno)]);
    }
    p.extend(allowed().into_iter().map(|n| Ins::Jump(JEQ_K, nr(n), To::Allow, To::Next)));
    let at_default = p.len();
    p.extend([Ins::Ret(default), Ins::Ret(libc::SECCOMP_RET_ALLOW), Ins::Ret(libc::SECCOMP_RET_KILL_PROCESS)]);
    let target = |i: usize, to: To| -> u8 {
        let abs = match to {
            To::Next => i + 1,
            To::Skip(k) => i + 1 + usize::from(k),
            To::Default => at_default,
            To::Allow => at_default + 1,
            To::Kill => at_default + 2,
        };
        u8::try_from(abs - (i + 1)).expect("filter jumps fit in a byte")
    };
    p.iter()
        .enumerate()
        .map(|(i, ins)| match *ins {
            Ins::Load(off) => libc::sock_filter { code: LD_W_ABS, jt: 0, jf: 0, k: off },
            Ins::Jump(code, k, jt, jf) => libc::sock_filter { code, jt: target(i, jt), jf: target(i, jf), k },
            Ins::Ret(k) => libc::sock_filter { code: RET_K, jt: 0, jf: 0, k },
        })
        .collect()
}

/// Whether the filter should only log, from [`SECCOMP_ENV`].
pub(crate) fn log_only() -> bool {
    std::env::var(SECCOMP_ENV).is_ok_and(|v| v == "log")
}

/// Install the filter on this thread (and every thread it starts from now on). Needs
/// `no_new_privs`, which the lockdown has set. `Err` when it couldn't: the worker must not run.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn install(log_only: bool, lockdown: &mut Lockdown) -> Result<(), String> {
    let default = if log_only { libc::SECCOMP_RET_LOG } else { libc::SECCOMP_RET_KILL_PROCESS };
    let filter = program(default, std::process::id());
    let prog = libc::sock_fprog {
        len: u16::try_from(filter.len()).map_err(|_| "seccomp filter too long".to_string())?,
        filter: filter.as_ptr().cast_mut(),
    };
    // SAFETY: `prog` points at `filter`, which outlives the call; the kernel copies it.
    #[allow(unsafe_code, reason = "installs the seccomp filter")]
    let r = unsafe { libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER, NO_FLAGS, &raw const prog) };
    if r != 0 {
        let e = std::io::Error::last_os_error();
        // A service manager's own filter can refuse seccomp(2) (systemd puts it in @sandbox,
        // which @system-service leaves out). prctl does the same with no flags, and gets
        // through filters that allow prctl.
        if !matches!(e.raw_os_error(), Some(libc::EPERM | libc::ENOSYS | libc::EACCES)) {
            return Err(format!("seccomp: {e}"));
        }
        // SAFETY: as above.
        #[allow(unsafe_code, reason = "installs the seccomp filter through prctl")]
        let r = unsafe {
            libc::prctl(libc::PR_SET_SECCOMP, libc::c_ulong::from(libc::SECCOMP_MODE_FILTER), &raw const prog)
        };
        if r != 0 {
            return Err(format!("seccomp: {e}; prctl: {}", std::io::Error::last_os_error()));
        }
    }
    lockdown.seccomp = true;
    lockdown.seccomp_log_only = log_only;
    Ok(())
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub(crate) fn install(_log_only: bool, _lockdown: &mut Lockdown) -> Result<(), String> {
    Err(format!("no seccomp filter for {} yet; the plugin worker runs on x86-64 and arm64", std::env::consts::ARCH))
}

#[cfg(all(test, any(target_arch = "x86_64", target_arch = "aarch64")))]
mod tests {
    use super::*;

    /// Run the filter on a syscall, as the kernel would.
    fn run(prog: &[libc::sock_filter], arch: u32, nr: u32, arg0: u32) -> u32 {
        run2(prog, arch, nr, arg0, 0)
    }

    /// [`run`] with a second argument.
    fn run2(prog: &[libc::sock_filter], arch: u32, nr: u32, arg0: u32, arg1: u32) -> u32 {
        let (mut pc, mut acc) = (0usize, 0u32);
        loop {
            let ins = prog[pc];
            pc += 1;
            match ins.code {
                LD_W_ABS => {
                    acc = match ins.k {
                        OFF_NR => nr,
                        OFF_ARCH => arch,
                        OFF_ARG0_LOW => arg0,
                        OFF_ARG1_LOW => arg1,
                        k => panic!("load at {k}"),
                    }
                }
                RET_K => return ins.k,
                code => {
                    let hit = match code {
                        JEQ_K => acc == ins.k,
                        JGE_K => acc >= ins.k,
                        JSET_K => acc & ins.k != 0,
                        c => panic!("code {c:#x}"),
                    };
                    pc += usize::from(if hit { ins.jt } else { ins.jf });
                }
            }
        }
    }

    #[test]
    fn the_filter_allows_the_list_and_kills_the_rest() {
        let pid = 4242;
        let prog = program(libc::SECCOMP_RET_KILL_PROCESS, pid);
        let ok = |nr: libc::c_long, arg0: u32| run(&prog, AUDIT_ARCH, nr as u32, arg0);
        const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
        const KILL: u32 = libc::SECCOMP_RET_KILL_PROCESS;
        for n in allowed() {
            assert_eq!(ok(n, 0), ALLOW, "syscall {n}");
        }
        for n in [libc::SYS_socket, libc::SYS_connect, libc::SYS_bind, libc::SYS_listen, libc::SYS_execve] {
            assert_eq!(ok(n, 0), KILL, "syscall {n}");
        }
        // Opening files is refused, not fatal; Unix socket pairs only.
        assert_eq!(ok(libc::SYS_openat, 0), libc::SECCOMP_RET_ERRNO | EACCES);
        #[cfg(target_arch = "x86_64")]
        assert_eq!(ok(libc::SYS_open, 0), libc::SECCOMP_RET_ERRNO | EACCES);
        assert_eq!(ok(libc::SYS_socketpair, libc::AF_UNIX as u32), ALLOW);
        assert_eq!(ok(libc::SYS_socketpair, libc::AF_INET as u32), KILL);
        assert_eq!(ok(libc::SYS_ptrace, 0), KILL);
        assert_eq!(ok(libc::SYS_kill, 0), KILL);
        // Threads, not processes.
        assert_eq!(ok(libc::SYS_clone, libc::CLONE_THREAD as u32 | libc::CLONE_VM as u32), ALLOW);
        assert_eq!(ok(libc::SYS_clone, libc::SIGCHLD as u32), KILL);
        assert_eq!(ok(libc::SYS_clone3, 0), libc::SECCOMP_RET_ERRNO | ENOSYS);
        // Signals to itself only; thread names only.
        assert_eq!(ok(libc::SYS_tgkill, pid), ALLOW);
        assert_eq!(ok(libc::SYS_tgkill, 1), KILL);
        assert_eq!(ok(libc::SYS_prctl, PR_SET_NAME), ALLOW);
        assert_eq!(ok(libc::SYS_prctl, libc::PR_SET_DUMPABLE as u32), libc::SECCOMP_RET_ERRNO | EPERM);
        // What the allocator (mimalloc) does after each mmap and when it looks for NUMA nodes:
        // refused, not fatal.
        assert_eq!(ok(libc::SYS_prctl, libc::PR_SET_VMA as u32), libc::SECCOMP_RET_ERRNO | EPERM);
        assert_eq!(ok(libc::SYS_prctl, libc::PR_SET_THP_DISABLE as u32), libc::SECCOMP_RET_ERRNO | EPERM);
        assert_eq!(ok(libc::SYS_faccessat, 0), libc::SECCOMP_RET_ERRNO | EACCES);
        #[cfg(target_arch = "x86_64")]
        assert_eq!(ok(libc::SYS_access, 0), libc::SECCOMP_RET_ERRNO | EACCES);
        assert_eq!(ok(libc::SYS_mbind, 0), libc::SECCOMP_RET_ERRNO | EPERM);
        // fcntl, but never pointing a socket's signals at another process (the server).
        let fcntl = |cmd: u32| run2(&prog, AUDIT_ARCH, libc::SYS_fcntl as u32, 3, cmd);
        for cmd in [libc::F_GETFD, libc::F_SETFD, libc::F_GETFL, libc::F_SETFL, libc::F_DUPFD_CLOEXEC] {
            assert_eq!(fcntl(cmd as u32), ALLOW, "fcntl {cmd}");
        }
        for cmd in [F_SETOWN, F_SETOWN_EX, F_SETSIG] {
            assert_eq!(fcntl(cmd), libc::SECCOMP_RET_ERRNO | EPERM, "fcntl {cmd}");
        }
        // Its own limits only, never the server's.
        assert_eq!(ok(libc::SYS_prlimit64, 0), ALLOW);
        assert_eq!(ok(libc::SYS_prlimit64, pid), ALLOW);
        assert_eq!(ok(libc::SYS_prlimit64, 1), KILL);
        // Another architecture's numbers never get through, even in log mode.
        let logging = program(libc::SECCOMP_RET_LOG, pid);
        assert_eq!(run(&logging, 0x4000_0003, libc::SYS_read as u32, 0), KILL);
        assert_eq!(run(&logging, AUDIT_ARCH, libc::SYS_socket as u32, 0), libc::SECCOMP_RET_LOG);
        #[cfg(target_arch = "x86_64")]
        assert_eq!(run(&logging, AUDIT_ARCH, X32_SYSCALL_BIT | libc::SYS_read as u32, 0), KILL);
    }
}
