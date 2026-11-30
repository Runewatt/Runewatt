//! Proof for H2 in review4/plugin-host.md: a locked-down plugin worker (lockdown + the real
//! kill-mode seccomp filter) can still (a) make the kernel signal the server, through
//! fcntl(F_SETOWN/F_SETSIG/O_ASYNC) on its protocol socket, and (b) lower the server's
//! resource limits with prlimit64.
//!
//! Belongs in: crates/runewatt-plugin-host/src/ipc/lockdown.rs, appended at the end of the file
//! (a unit-test module: it needs the crate-private `lock_down` and `seccomp::install`). The
//! file is already Linux-only (`#[cfg(target_os = "linux")] mod lockdown;`).
//! Run: `cargo test -p runewatt-plugin-host --lib review4_h2 -- --test-threads=1` on Linux.
//!
//! The probes are harmless: the signal is SIGUSR1 (caught by a handler here), and the limit
//! lowered is the test process's own RLIMIT_CORE.
//!
//! Today both tests FAIL on kernels without Landlock ABI 6 (Linux < 6.12, which includes
//! Ubuntu 24.04's 6.8 that CI uses). The prlimit test FAILS on every kernel: Landlock has no
//! hook for it. After the fix, both pass.

#[cfg(test)]
mod review4_h2 {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// Not in every libc release for every target; the Linux value.
    const F_SETSIG: libc::c_int = 10;

    static SIGNALED: AtomicBool = AtomicBool::new(false);

    extern "C" fn on_usr1(_: libc::c_int) {
        SIGNALED.store(true, Ordering::SeqCst);
    }

    /// Fork a child that locks down the way `linux_main` does (its socket end on fd 3, then
    /// `lock_down`, then the kill-mode filter), runs `escape`, and sends back its result byte.
    /// Returns (child wait status, the byte if any, whether this process got SIGUSR1).
    #[allow(unsafe_code, reason = "fork, socketpair and the probes")]
    fn locked_child(escape: fn() -> u8) -> (i32, Option<u8>, bool) {
        // SAFETY: the child only makes syscalls and exits with `_exit`; the parent waits for it.
        unsafe {
            let mut sv = [0 as libc::c_int; 2];
            assert_eq!(libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sv.as_mut_ptr()), 0);
            SIGNALED.store(false, Ordering::SeqCst);
            libc::signal(libc::SIGUSR1, on_usr1 as libc::sighandler_t);
            let pid = libc::fork();
            assert!(pid >= 0, "fork");
            if pid == 0 {
                if libc::dup2(sv[1], 3) != 3 {
                    libc::_exit(80);
                }
                let code = match lock_down() {
                    Ok(mut l) => match super::super::seccomp::install(false, &mut l) {
                        Ok(()) => {
                            let b = escape();
                            libc::write(3, (&raw const b).cast(), 1);
                            0
                        }
                        Err(_) => 90,
                    },
                    Err(_) => 91,
                };
                // Wait for the parent's poke: data arriving on fd 3 is what fires an armed
                // O_ASYNC owner signal.
                let mut buf = [0u8; 1];
                libc::read(3, buf.as_mut_ptr().cast(), 1);
                libc::_exit(code);
            }
            libc::close(sv[1]);
            let mut b = [0u8; 1];
            let got = (libc::read(sv[0], b.as_mut_ptr().cast(), 1) == 1).then_some(b[0]);
            // The server writing a frame to the worker, as it does for every reply.
            libc::write(sv[0], b"x".as_ptr().cast(), 1);
            let mut status = 0;
            libc::waitpid(pid, &mut status, 0);
            for _ in 0..50 {
                if SIGNALED.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            libc::close(sv[0]);
            (status, got, SIGNALED.load(Ordering::SeqCst))
        }
    }

    /// What escaped wasm would do: make the server the owner of the protocol socket, choose
    /// the signal (SIGUSR1 here; SIGKILL or SIGSTOP in an attack), and turn on O_ASYNC.
    #[allow(unsafe_code, reason = "the fcntl probe")]
    fn signal_the_server() -> u8 {
        // SAFETY: fcntl on fd 3, which this process owns.
        unsafe {
            let ok = libc::fcntl(3, libc::F_SETOWN, libc::getppid()) == 0
                && libc::fcntl(3, F_SETSIG, libc::SIGUSR1) == 0
                && libc::fcntl(3, libc::F_SETFL, libc::fcntl(3, libc::F_GETFL) | libc::O_ASYNC) == 0;
            u8::from(ok)
        }
    }

    /// Lower the server's hard RLIMIT_CORE to 0 (RLIMIT_NOFILE or RLIMIT_CPU in an attack).
    #[allow(unsafe_code, reason = "the prlimit64 probe")]
    fn lower_the_servers_limit() -> u8 {
        // SAFETY: prlimit64 reads a local rlimit; the old-value pointer is null.
        unsafe {
            let zero = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            let r = libc::syscall(
                libc::SYS_prlimit64,
                libc::getppid() as libc::c_long,
                libc::RLIMIT_CORE as libc::c_long,
                &raw const zero,
                std::ptr::null_mut::<libc::rlimit>(),
            );
            u8::from(r == 0)
        }
    }

    #[test]
    fn a_locked_down_worker_cannot_signal_the_server() {
        let (status, armed, signaled) = locked_child(signal_the_server);
        assert!(
            !signaled,
            "a locked-down worker made the kernel signal its parent (wait status {status:#x}, fcntl ok: {armed:?})"
        );
    }

    #[test]
    fn a_locked_down_worker_cannot_change_the_servers_limits() {
        let (status, done, _) = locked_child(lower_the_servers_limit);
        assert_ne!(
            done,
            Some(1),
            "prlimit64 on the parent succeeded from a locked-down worker (wait status {status:#x})"
        );
    }
}
