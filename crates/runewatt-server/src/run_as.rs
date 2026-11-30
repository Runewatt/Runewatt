//! Starting as root in the container, then running as an ordinary user.
//!
//! A folder on the host bind-mounted at `/config` is usually made by Docker, owned by root, so a
//! server that started as its own user couldn't write to it. The image therefore starts as
//! root with `PUID` and `PGID` set (1000 unless you set them, the convention most home-server
//! images share): before anything else (before any thread exists), the server gives the config
//! folder to that user, then switches to it for good. It never goes on as root: if switching
//! fails, it stops.
//!
//! Without `PUID` (installed without Docker), or when already started as another user (Compose
//! `user:`), nothing changes.

use anyhow::Result;
use std::path::Path;

/// The user and group when `PUID` is there but empty.
pub const DEFAULT_ID: u32 = 1000;

/// Who to run as, from `PUID` and `PGID` (the group is the user's id when `PGID` is unset).
/// `None` when `PUID` is unset. An empty `PUID` (Compose's `PUID=${PUID}` with nothing in
/// `.env`) means the default user, never root.
pub fn parse(puid: Option<&str>, pgid: Option<&str>) -> Result<Option<(u32, u32)>, String> {
    fn set(v: Option<&str>) -> Option<&str> {
        v.map(str::trim).filter(|v| !v.is_empty())
    }
    let Some(puid) = puid else { return Ok(None) };
    let id =
        |name: &str, v: &str| v.parse::<u32>().map_err(|_| format!("{name} must be a number, like 1000 (got {v:?})"));
    let uid = match set(Some(puid)) {
        Some(u) => id("PUID", u)?,
        None => DEFAULT_ID,
    };
    let gid = match set(pgid) {
        Some(g) => id("PGID", g)?,
        None => uid,
    };
    Ok(Some((uid, gid)))
}

/// The id of a group in an `/etc/group` file's text.
pub fn group_id(group_file: &str, name: &str) -> Option<u32> {
    group_file.lines().find_map(|l| {
        let mut f = l.split(':');
        (f.next() == Some(name)).then(|| f.nth(1)?.parse().ok()).flatten()
    })
}

#[cfg(unix)]
pub use unix::{chown_tree, drop_root, private_files};

/// Elsewhere, files are as private as the folder they're in.
#[cfg(not(unix))]
pub fn private_files() {}

#[cfg(unix)]
mod unix {
    use super::*;
    use anyhow::{Context, bail};
    use std::os::unix::fs::{MetadataExt, lchown};

    /// Gives `dir` and everything in it to `uid:gid`, without following links. Returns how many
    /// entries changed owner.
    ///
    /// Root runs this in a folder the user owns, so the user could swap a folder for a link while
    /// it runs. Each folder is therefore opened without following links and gone into by its
    /// open handle (`/proc/self/fd/<fd>/<name>`), never by its path again: a folder swapped for a
    /// link after it was looked at isn't followed (v0.4 review).
    #[cfg(target_os = "linux")]
    pub fn chown_tree(dir: &Path, uid: u32, gid: u32) -> std::io::Result<usize> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{OpenOptionsExt, fchown};
        let open_dir = |p: &Path| {
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(p)
        };
        let top = open_dir(dir).map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", dir.display())))?;
        let mut changed = 0;
        let mut todo = vec![top];
        while let Some(d) = todo.pop() {
            let m = d.metadata()?;
            if m.uid() != uid || m.gid() != gid {
                fchown(&d, Some(uid), Some(gid))?;
                changed += 1;
            }
            let here = std::path::PathBuf::from(format!("/proc/self/fd/{}", d.as_raw_fd()));
            for e in std::fs::read_dir(&here)? {
                let e = e?;
                let p = here.join(e.file_name());
                if e.file_type()?.is_dir() {
                    match open_dir(&p) {
                        Ok(sub) => todo.push(sub),
                        // Swapped for a link (or gone) since it was listed: not followed.
                        Err(e) if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR | libc::ENOENT)) => {}
                        Err(e) => return Err(e),
                    }
                    continue;
                }
                let m = match std::fs::symlink_metadata(&p) {
                    Ok(m) => m,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                };
                if m.uid() != uid || m.gid() != gid {
                    lchown(&p, Some(uid), Some(gid))?;
                    changed += 1;
                }
            }
        }
        Ok(changed)
    }

    /// Gives `dir` and everything in it to `uid:gid`, without following links. Returns how many
    /// entries changed owner. (Linux, where the container runs, goes by open handles instead.)
    #[cfg(not(target_os = "linux"))]
    pub fn chown_tree(dir: &Path, uid: u32, gid: u32) -> std::io::Result<usize> {
        let mut changed = 0;
        let mut todo = vec![dir.to_path_buf()];
        while let Some(p) = todo.pop() {
            let m = std::fs::symlink_metadata(&p)?;
            if m.uid() != uid || m.gid() != gid {
                lchown(&p, Some(uid), Some(gid))
                    .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", p.display())))?;
                changed += 1;
            }
            if m.is_dir() {
                for e in std::fs::read_dir(&p)? {
                    todo.push(e?.path());
                }
            }
        }
        Ok(changed)
    }

    /// Files and folders Runewatt makes from here on are its user's alone (mode 0600 and 0700):
    /// the databases, the radio programs' files (Zigbee2MQTT's network key among them). The
    /// image sets no umask, and the config folder is often a bind mount others on the host can
    /// read (v0.4 review). systemd's `UMask=0077` did this for the native install already.
    #[allow(unsafe_code, reason = "umask has no std equivalent")]
    pub fn private_files() {
        // SAFETY: a plain syscall that can't fail.
        unsafe {
            libc::umask(0o077);
        }
    }

    /// Call first thing in `main`, before starting any thread.
    #[allow(unsafe_code, reason = "geteuid, setgroups, setgid and setuid have no std equivalent")]
    pub fn drop_root(config_dir: &Path) -> Result<()> {
        let (puid, pgid) = (std::env::var("PUID").ok(), std::env::var("PGID").ok());
        let Some((uid, gid)) = parse(puid.as_deref(), pgid.as_deref()).map_err(anyhow::Error::msg)? else {
            return Ok(());
        };
        // SAFETY: a plain syscall.
        if unsafe { libc::geteuid() } != 0 {
            return Ok(());
        }
        if uid == 0 {
            tracing::warn!("PUID is 0: running as root");
            return Ok(());
        }
        std::fs::create_dir_all(config_dir).with_context(|| format!("creating {}", config_dir.display()))?;
        let changed = chown_tree(config_dir, uid, gid).with_context(|| {
            format!(
                "giving {} to user {uid}:{gid}. On a network share that maps root to nobody, set the owner \
                 on the server instead, or set PUID and PGID to the share's owner",
                config_dir.display()
            )
        })?;
        if changed > 0 {
            tracing::info!("gave {changed} files in {} to user {uid}:{gid}", config_dir.display());
        }
        // dialout: serial ports and radio sticks.
        let mut groups = vec![gid as libc::gid_t];
        if let Some(d) = std::fs::read_to_string("/etc/group").ok().and_then(|f| group_id(&f, "dialout"))
            && d != gid
        {
            groups.push(d as libc::gid_t);
        }
        // SAFETY: plain syscalls, made before any other thread exists. The order matters: the
        // groups and group can only be changed while still root.
        unsafe {
            if libc::setgroups(groups.len() as _, groups.as_ptr()) != 0 {
                bail!("setting groups: {}", std::io::Error::last_os_error());
            }
            if libc::setgid(gid as libc::gid_t) != 0 {
                bail!("switching to group {gid}: {}", std::io::Error::last_os_error());
            }
            if libc::setuid(uid as libc::uid_t) != 0 {
                bail!("switching to user {uid}: {}", std::io::Error::last_os_error());
            }
            if libc::setuid(0) == 0 {
                bail!("still able to become root after switching to user {uid}");
            }
            // Still the only thread.
            std::env::set_var("HOME", config_dir);
        }
        Ok(())
    }
}

/// Nothing to do on Windows.
#[cfg(not(unix))]
pub fn drop_root(_config_dir: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_to_run_as() {
        assert_eq!(parse(None, None), Ok(None));
        assert_eq!(parse(None, Some("100")), Ok(None));
        assert_eq!(parse(Some(" "), Some("100")), Ok(Some((DEFAULT_ID, 100))));
        assert_eq!(parse(Some(""), Some("")), Ok(Some((DEFAULT_ID, DEFAULT_ID))));
        assert_eq!(parse(Some("1000"), None), Ok(Some((1000, 1000))));
        assert_eq!(parse(Some("1000"), Some("")), Ok(Some((1000, 1000))));
        assert_eq!(parse(Some(" 1026 "), Some("100")), Ok(Some((1026, 100))));
        for (u, g) in [("runewatt", "1000"), ("-1", "1000"), ("1000", "users"), ("1000:1000", "1000")] {
            assert!(parse(Some(u), Some(g)).is_err(), "{u} {g}");
        }
    }

    #[test]
    fn finds_a_group_id() {
        let f = "root:x:0:\ndialout:x:20:runewatt\nrunewatt:x:1000:\n";
        assert_eq!(group_id(f, "dialout"), Some(20));
        assert_eq!(group_id(f, "runewatt"), Some(1000));
        assert_eq!(group_id(f, "video"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_tree_already_owned_is_left_alone() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("a")).unwrap();
        std::fs::write(dir.path().join("a/b"), "x").unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("a/link")).unwrap();
        let m = std::fs::metadata(dir.path()).unwrap();
        assert_eq!(chown_tree(dir.path(), m.uid(), m.gid()).unwrap(), 0);
        // A gid change shows each entry is reached, a link only as itself (not where it points).
        let other = if m.gid() == 0 { 1 } else { m.gid() };
        if other != m.gid() {
            // Only root can give files away; elsewhere the walk above is the check.
            assert_eq!(chown_tree(dir.path(), m.uid(), other).unwrap(), 4);
            assert_eq!(std::fs::metadata(outside.path()).unwrap().gid(), m.gid(), "the link wasn't followed");
        }
    }

    /// The top must be a folder, not a link to one.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_link_at_the_top_isnt_followed() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("config");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        let m = std::fs::metadata(dir.path()).unwrap();
        assert!(chown_tree(&link, m.uid(), m.gid()).is_err());
    }
}
