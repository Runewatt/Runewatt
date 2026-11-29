//! One server per config directory. Two servers on the same directory would each save their
//! own view of the registries over the other's, and write to the same databases. A restore
//! needs the server stopped for the same reason. The lock is an OS file lock, so a server that
//! crashes or is killed releases it.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::Path;

/// The lock file, in the config directory. Never backed up.
pub const LOCK_FILE: &str = ".runewatt.lock";

/// Holds the config directory until dropped.
#[derive(Debug)]
pub struct DirLock {
    _file: File,
}

#[derive(Debug)]
pub enum LockError {
    /// Another process holds it.
    Busy(String),
    Io(String, std::io::Error),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::Busy(d) => write!(f, "another Runewatt is using {d} (stop it first)"),
            LockError::Io(d, e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                write!(f, "locking {d}: {e}. {}", cant_write_hint(d))
            }
            LockError::Io(d, e) => write!(f, "locking {d}: {e}"),
        }
    }
}

impl std::error::Error for LockError {}

/// What to do when the config folder isn't writable: usually a host folder Docker made, owned by
/// root, while the server runs as someone else.
#[allow(unsafe_code, reason = "geteuid and getegid have no std equivalent")]
fn cant_write_hint(d: &str) -> String {
    #[cfg(unix)]
    {
        let _ = d;
        // SAFETY: plain syscalls.
        let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
        format!(
            "Runewatt runs as user {uid}:{gid} and can't write there. Give it the folder (`sudo chown -R \
             {uid}:{gid} <the folder on the host>`), or in Docker set PUID and PGID to the folder's owner"
        )
    }
    #[cfg(not(unix))]
    {
        format!("Runewatt can't write to {d}: check the folder's permissions")
    }
}

/// Lock `dir` (creating it if needed), or say it's in use.
pub fn acquire(dir: &Path) -> Result<DirLock, LockError> {
    let shown = dir.display().to_string();
    std::fs::create_dir_all(dir).map_err(|e| LockError::Io(shown.clone(), e))?;
    let path = dir.join(LOCK_FILE);
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| LockError::Io(shown.clone(), e))?;
    match f.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(LockError::Busy(shown)),
        Err(TryLockError::Error(e)) => return Err(LockError::Io(shown, e)),
    }
    // Who holds it, for someone looking.
    let _ = f.set_len(0);
    let _ = writeln!(f, "{}", std::process::id());
    Ok(DirLock { _file: f })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_lock_on_the_same_directory_is_refused_until_the_first_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let first = acquire(dir.path()).unwrap();
        assert!(matches!(acquire(dir.path()), Err(LockError::Busy(_))));
        drop(first);
        acquire(dir.path()).unwrap();
    }
}
