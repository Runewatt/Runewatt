//! Folder sources: the pictures in a folder on the server, found by a bounded walk that never
//! leaves the folder.
//!
//! Only folders under an allowed root can be added (the config folder's `pictures/`, and those
//! listed in Settings › Server › Pictures or `RUNEWATT_PICTURE_FOLDERS`). Every path is
//! resolved (`canonicalize`) before it's used, when the folder is added, at each scan and at
//! each read, so a symbolic link that points out of the folder, or one swapped in after a scan,
//! is skipped rather than followed. The walk stops at [`MAX_DEPTH`] folders deep,
//! [`MAX_FOLDERS`] folders and [`MAX_ITEMS`] pictures, and skips hidden files and folders and
//! files bigger than [`MAX_FILE_BYTES`].

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// The most pictures one folder source lists.
pub const MAX_ITEMS: usize = 5000;
/// How many folders deep the walk goes (the folder itself is 0).
pub const MAX_DEPTH: usize = 8;
/// The most folders one walk opens.
pub const MAX_FOLDERS: usize = 2000;
/// The largest file read (the e-ink photo decoder's limit).
pub const MAX_FILE_BYTES: u64 = runewatt_eink::render::MAX_UPLOAD_BYTES as u64;
/// The kinds of file listed, by extension.
const EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

/// One picture found in a folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Short and stable: from its path in the folder.
    pub id: String,
    /// Its path in the folder, with `/` between parts.
    pub rel: String,
    /// Its file name without the extension.
    pub name: String,
    pub modified: Option<DateTime<Utc>>,
}

/// What a walk found.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    /// By path, case aside.
    pub entries: Vec<Entry>,
    /// A limit stopped the walk early.
    pub truncated: bool,
}

/// An item's id: the first 16 hex digits of the sha256 of its path in the folder.
pub fn item_id(rel: &str) -> String {
    hex::encode(&Sha256::digest(rel.as_bytes())[..8])
}

/// `path` resolved, if it's a folder under one of `roots` (resolved already). Relative paths
/// are taken from the first root.
pub fn resolve(path: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let given = Path::new(path.trim());
    if path.trim().is_empty() {
        return Err("a folder is required".into());
    }
    let full = if given.is_absolute() {
        given.to_path_buf()
    } else {
        roots.first().ok_or("no picture folder is allowed")?.join(given)
    };
    let real = dunce_canonical(&full).map_err(|_| format!("there's no folder {}", full.display()))?;
    if !real.is_dir() {
        return Err(format!("{} isn't a folder", full.display()));
    }
    if !roots.iter().any(|r| real.starts_with(r)) {
        return Err(format!(
            "only folders under {} can be added; add more in Settings › Server › Pictures",
            roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(real)
}

/// The resolved path, without Windows' `\\?\` prefix (which `starts_with` would then need
/// everywhere).
pub fn dunce_canonical(p: &Path) -> std::io::Result<PathBuf> {
    let real = std::fs::canonicalize(p)?;
    #[cfg(windows)]
    {
        let s = real.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\")
            && !rest.starts_with("UNC\\")
        {
            return Ok(PathBuf::from(rest));
        }
    }
    Ok(real)
}

fn wanted(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    EXTENSIONS.contains(&ext.as_str())
}

/// Walk `root` (resolved already) for pictures.
pub fn scan(root: &Path) -> Result<Scan, String> {
    let mut out = Scan::default();
    let mut todo = vec![(root.to_path_buf(), 0usize)];
    let mut seen = HashSet::from([root.to_path_buf()]);
    let mut opened = 0;
    while let Some((dir, depth)) = todo.pop() {
        opened += 1;
        if opened > MAX_FOLDERS {
            out.truncated = true;
            break;
        }
        let list = match std::fs::read_dir(&dir) {
            Ok(l) => l,
            Err(e) if dir == root => return Err(format!("can't read the folder: {e}")),
            Err(_) => continue,
        };
        for entry in list.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            // Through a link only to somewhere in the folder.
            let real = if kind.is_symlink() {
                match dunce_canonical(&entry.path()) {
                    Ok(r) if r.starts_with(root) => r,
                    _ => continue,
                }
            } else {
                entry.path()
            };
            let Ok(meta) = std::fs::metadata(&real) else { continue };
            if meta.is_dir() {
                if depth < MAX_DEPTH && seen.insert(real.clone()) {
                    todo.push((real, depth + 1));
                }
                continue;
            }
            if !meta.is_file() || !wanted(&name) || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(rel) = real.strip_prefix(root) else { continue };
            let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            if out.entries.len() >= MAX_ITEMS {
                out.truncated = true;
                break;
            }
            let stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(name);
            out.entries.push(Entry {
                id: item_id(&rel),
                rel,
                name: stem,
                modified: meta.modified().ok().map(DateTime::<Utc>::from),
            });
        }
        if out.truncated {
            break;
        }
    }
    out.entries.sort_by_key(|e| e.rel.to_lowercase());
    out.entries.dedup_by(|a, b| a.id == b.id);
    Ok(out)
}

/// The bytes of `rel` in `root` (resolved already), if it's still a file in the folder.
pub fn read(root: &Path, rel: &str) -> Result<Vec<u8>, String> {
    let rel_path = Path::new(rel);
    if rel.is_empty() || rel_path.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err("not a picture in this folder".into());
    }
    let real = dunce_canonical(&root.join(rel_path)).map_err(|_| "the picture is gone".to_owned())?;
    if !real.starts_with(root) {
        return Err("not a picture in this folder".into());
    }
    let file = std::fs::File::open(&real).map_err(|e| format!("can't read the picture: {e}"))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len > MAX_FILE_BYTES {
        return Err("the picture is too big".into());
    }
    let mut out = Vec::with_capacity(len as usize);
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut out).map_err(|e| format!("can't read the picture: {e}"))?;
    if out.len() as u64 > MAX_FILE_BYTES {
        return Err("the picture is too big".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn walks_pictures_in_order_and_skips_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce_canonical(tmp.path()).unwrap();
        touch(&root.join("b.JPG"));
        touch(&root.join("a.png"));
        touch(&root.join("trip/c.webp"));
        touch(&root.join("notes.txt"));
        touch(&root.join(".hidden.jpg"));
        touch(&root.join(".thumbs/d.jpg"));
        touch(&root.join("drawing.svg"));
        let s = scan(&root).unwrap();
        let rels: Vec<_> = s.entries.iter().map(|e| e.rel.as_str()).collect();
        assert_eq!(rels, ["a.png", "b.JPG", "trip/c.webp"]);
        assert_eq!(s.entries[2].name, "c");
        assert_eq!(s.entries[2].id, item_id("trip/c.webp"));
        assert!(!s.truncated);
        assert_eq!(read(&root, "trip/c.webp").unwrap(), b"x");
    }

    #[test]
    fn stops_at_depth_and_count() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce_canonical(tmp.path()).unwrap();
        let mut deep = root.clone();
        for i in 0..=MAX_DEPTH + 1 {
            deep = deep.join(format!("d{i}"));
            touch(&deep.join("p.jpg"));
        }
        let s = scan(&root).unwrap();
        // The folder itself is depth 0, so pictures in d0..d(MAX_DEPTH-1) are found.
        assert_eq!(s.entries.len(), MAX_DEPTH);
        for i in 0..MAX_ITEMS + 3 {
            std::fs::write(root.join(format!("f{i}.jpg")), b"x").unwrap();
        }
        let s = scan(&root).unwrap();
        assert_eq!(s.entries.len(), MAX_ITEMS);
        assert!(s.truncated);
    }

    #[test]
    fn only_folders_under_a_root() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce_canonical(tmp.path()).unwrap();
        let root = base.join("pictures");
        std::fs::create_dir_all(root.join("art")).unwrap();
        std::fs::create_dir_all(base.join("secret")).unwrap();
        let roots = vec![root.clone()];
        assert_eq!(resolve("art", &roots).unwrap(), root.join("art"));
        assert_eq!(resolve(&root.join("art").to_string_lossy(), &roots).unwrap(), root.join("art"));
        assert!(resolve(&base.join("secret").to_string_lossy(), &roots).is_err());
        assert!(resolve("../secret", &roots).is_err(), "no way out with ..");
        assert!(resolve("missing", &roots).is_err());
        assert!(resolve("", &roots).is_err());
        assert!(read(&root, "../secret/x").is_err());
        assert!(read(&root, "/etc/passwd").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_out_of_the_folder_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce_canonical(tmp.path()).unwrap();
        let root = base.join("pictures");
        touch(&root.join("in.jpg"));
        touch(&base.join("outside/secret.jpg"));
        touch(&base.join("outside.jpg"));
        std::os::unix::fs::symlink(base.join("outside"), root.join("away")).unwrap();
        std::os::unix::fs::symlink(base.join("outside.jpg"), root.join("leak.jpg")).unwrap();
        std::os::unix::fs::symlink(root.join("in.jpg"), root.join("alias.jpg")).unwrap();
        std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
        let s = scan(&root).unwrap();
        let rels: Vec<_> = s.entries.iter().map(|e| e.rel.as_str()).collect();
        assert_eq!(rels, ["in.jpg"], "links out are skipped; a link in lists what it points to once");
        assert!(read(&root, "leak.jpg").is_err());
        assert!(read(&root, "away/secret.jpg").is_err());
        assert!(resolve("away", std::slice::from_ref(&root)).is_err());
    }
}
