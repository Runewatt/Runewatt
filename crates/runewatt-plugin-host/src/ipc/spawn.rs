//! Starting the worker process (Linux): a socket pair, the child's end as fd 3, a cleared
//! environment, null stdin and stdout, stderr into the log, killed with the server, and in its
//! memory-capped cgroup when there is one.

use super::WorkerCommand;
use std::os::fd::AsRawFd;
use std::process::Stdio;
use tokio::io::AsyncReadExt;

/// Worker stderr lines logged per second (and in a burst); the rest are counted and dropped.
const STDERR_LINES_PER_SEC: f64 = 5.0;
const STDERR_BURST: f64 = 50.0;
const MAX_STDERR_LINE: usize = 1024;

pub(crate) fn spawn(
    command: &WorkerCommand,
    cgroup_procs: Option<&std::path::Path>,
) -> std::io::Result<(tokio::process::Child, tokio::net::UnixStream)> {
    // socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC): neither end leaks into other children.
    let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
    let fd = theirs.as_raw_fd();
    // Opened here, written in the child (close-on-exec, like every file std opens). The server
    // checks afterwards that the worker got there.
    let procs = cgroup_procs.and_then(|p| std::fs::OpenOptions::new().write(true).open(p).ok());
    let procs_fd = procs.as_ref().map_or(-1, AsRawFd::as_raw_fd);
    let server = std::process::id();
    let mut cmd = tokio::process::Command::new(&command.program);
    cmd.args(&command.args)
        .env_clear()
        .envs(command.env.iter().map(|(k, v)| (k, v)))
        // The filter's log-only switch, for finding what a new platform needs.
        .envs(std::env::var_os(super::seccomp::SECCOMP_ENV).map(|v| (super::seccomp::SECCOMP_ENV, v)))
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // SAFETY: the closure runs in the child between fork and exec and only makes
    // async-signal-safe syscalls (write, prctl, getppid, fcntl, dup2); it allocates nothing.
    #[allow(unsafe_code, reason = "pre_exec: set the parent-death signal and put the socket on fd 3")]
    unsafe {
        cmd.pre_exec(move || {
            // Into the capped cgroup before anything is allocated: `0` is the writer.
            if procs_fd >= 0 {
                libc::write(procs_fd, c"0".as_ptr().cast(), 1);
            }
            // Killed when the thread that started it exits; that is a runtime worker thread,
            // which lives as long as the server's runtime (nothing here uses
            // `block_in_place`, which would hand it to the blocking pool).
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // The server may already be gone, before the signal was armed.
            if libc::getppid() as u32 != server {
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            if fd == 3 {
                // Already in place: only keep it open across exec.
                let flags = libc::fcntl(3, libc::F_GETFD);
                if flags == -1 || libc::fcntl(3, libc::F_SETFD, flags & !libc::FD_CLOEXEC) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            } else if libc::dup2(fd, 3) == -1 {
                // dup2 clears close-on-exec on the copy.
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    drop(theirs);
    drop(procs);
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(log_stderr(stderr));
    }
    ours.set_nonblocking(true)?;
    let socket = tokio::net::UnixStream::from_std(ours)?;
    Ok((child, socket))
}

/// The worker's stderr into the server log, rate limited, lines cut at [`MAX_STDERR_LINE`]
/// bytes (an escaped worker mustn't be able to grow the server's memory through it).
async fn log_stderr(mut stderr: tokio::process::ChildStderr) {
    let mut bucket = crate::runtime::TokenBucket::new(STDERR_LINES_PER_SEC, STDERR_BURST);
    let mut dropped = 0u64;
    let mut line = Vec::new();
    let mut buf = [0u8; 4096];
    let mut emit = |line: &mut Vec<u8>| {
        if !bucket.take() {
            dropped += 1;
        } else {
            if dropped > 0 {
                tracing::warn!("plugin worker: {dropped} stderr lines dropped");
                dropped = 0;
            }
            tracing::warn!("plugin worker: {}", String::from_utf8_lossy(line).trim_end());
        }
        line.clear();
    };
    loop {
        let n = match stderr.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for &b in &buf[..n] {
            if b == b'\n' {
                emit(&mut line);
            } else if line.len() < MAX_STDERR_LINE {
                line.push(b);
            }
        }
    }
    if !line.is_empty() {
        emit(&mut line);
    }
}
