//! Pictures as browsers get them: decoded and written fresh at a few widths, and kept in a
//! bounded cache in the config folder, by the sha256 of the original and the width.
//!
//! No file is ever served as it was found. Each goes through the e-ink photo decoder
//! (`runewatt_eink::render::load_photo`): JPEG, PNG or WebP only, known by its first bytes (SVG
//! and anything else refused), at most 40 MiB and 16000 px a side, decoded under an allocation
//! limit, turned the way the camera was held, then shrunk and encoded as a new JPEG, so nothing
//! else in the file (location, camera details, anything hidden) survives. The cache
//! (`picture-cache/`, left out of backups) holds at most [`MAX_CACHE_BYTES`]; the pictures used
//! least recently go first.

use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

/// The folder in the config folder that holds the cache.
pub const DIR: &str = "picture-cache";
/// The most the cache holds.
pub const MAX_CACHE_BYTES: u64 = 512 << 20;
/// The widths pictures are made at: a request is given the smallest that's at least as wide.
pub const WIDTHS: [u32; 4] = [480, 960, 1440, 2048];
/// Pictures kept in memory when there's no config folder (tests).
const MAX_IN_MEMORY: usize = 64;

/// The width to make for a request's `w`.
pub fn snap(w: Option<u32>) -> u32 {
    let last = WIDTHS[WIDTHS.len() - 1];
    w.map_or(last, |w| WIDTHS.iter().copied().find(|x| *x >= w).unwrap_or(last))
}

/// JPEG, PNG or WebP, by the first bytes.
pub fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

/// Decode `raw` and write it fresh as a JPEG at most `width` pixels on its long edge.
pub fn render(raw: &[u8], width: u32) -> Result<Vec<u8>, String> {
    if !is_picture(raw) {
        return Err("not a JPEG, PNG or WebP picture".into());
    }
    let img = runewatt_eink::render::load_photo(raw).map_err(|e| e.to_string())?;
    let long = img.width().max(img.height());
    let img = if long > width {
        let scale = |d: u32| ((u64::from(d) * u64::from(width) / u64::from(long)) as u32).max(1);
        runewatt_eink::render::fit(&img, scale(img.width()), scale(img.height()), runewatt_eink::render::Fit::Cover)
    } else {
        img
    };
    Ok(runewatt_eink::render::encode_jpeg(&img, 85))
}

pub struct Cache {
    dir: Option<PathBuf>,
    max: u64,
    /// What the folder holds, as far as this process knows.
    total: AtomicU64,
    in_memory: Mutex<HashMap<String, Vec<u8>>>,
    evicting: Mutex<()>,
}

impl Cache {
    pub fn new(dir: Option<PathBuf>, max: u64) -> Self {
        let me = Self {
            dir,
            max,
            total: AtomicU64::new(0),
            in_memory: Mutex::new(HashMap::new()),
            evicting: Mutex::new(()),
        };
        me.total.store(me.files().iter().map(|f| f.2).sum(), Ordering::Relaxed);
        me
    }

    fn files(&self) -> Vec<(PathBuf, SystemTime, u64)> {
        let Some(dir) = &self.dir else { return Vec::new() };
        let Ok(list) = std::fs::read_dir(dir) else { return Vec::new() };
        list.flatten()
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                m.is_file().then(|| (e.path(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
            })
            .collect()
    }

    /// `raw` at `width` (blocking): from the cache, or made and kept.
    pub fn picture(&self, raw: &[u8], width: u32) -> Result<Vec<u8>, String> {
        let key = format!("{}-{width}", hex::encode(Sha256::digest(raw)));
        if let Some(b) = self.get(&key) {
            return Ok(b);
        }
        let out = render(raw, width)?;
        self.put(&key, &out);
        Ok(out)
    }

    fn get(&self, key: &str) -> Option<Vec<u8>> {
        let Some(dir) = &self.dir else { return self.in_memory.lock().get(key).cloned() };
        let path = dir.join(format!("{key}.jpg"));
        let bytes = std::fs::read(&path).ok()?;
        // Used now: the last to go.
        if let Ok(f) = std::fs::File::options().write(true).open(&path) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) {
        let Some(dir) = &self.dir else {
            let mut m = self.in_memory.lock();
            if m.len() >= MAX_IN_MEMORY {
                m.clear();
            }
            m.insert(key.to_owned(), bytes.to_vec());
            return;
        };
        if std::fs::create_dir_all(dir).is_err()
            || runewatt_core::storage::write_atomic(&dir.join(format!("{key}.jpg")), bytes).is_err()
        {
            return;
        }
        if self.total.fetch_add(bytes.len() as u64, Ordering::Relaxed) + bytes.len() as u64 > self.max {
            self.evict();
        }
    }

    /// Down to three quarters of the limit, least recently used first.
    fn evict(&self) {
        let Some(_one) = self.evicting.try_lock() else { return };
        let mut files = self.files();
        files.sort_by_key(|f| f.1);
        let mut total: u64 = files.iter().map(|f| f.2).sum();
        for (path, _, len) in files {
            if total <= self.max / 4 * 3 {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
        self.total.store(total, Ordering::Relaxed);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 90]));
        runewatt_eink::render::encode_jpeg(&img, 80)
    }

    #[test]
    fn widths_snap_up() {
        assert_eq!(snap(None), 2048);
        assert_eq!(snap(Some(1)), 480);
        assert_eq!(snap(Some(961)), 1440);
        assert_eq!(snap(Some(99999)), 2048);
    }

    #[test]
    fn only_pictures_are_made_and_always_afresh() {
        assert!(render(b"<svg xmlns='http://www.w3.org/2000/svg'/>", 480).is_err());
        assert!(render(b"GIF89a....", 480).is_err());
        let out = render(&jpeg(1000, 500), 480).unwrap();
        let img = runewatt_eink::render::decode_kept(&out).unwrap();
        assert_eq!((img.width(), img.height()), (480, 240));
        assert_ne!(out, jpeg(1000, 500));
    }

    #[test]
    fn the_cache_stays_under_its_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let c = Cache::new(Some(tmp.path().join(DIR)), 20_000);
        for i in 0..12 {
            c.picture(&jpeg(200 + i, 200), 480).unwrap();
        }
        let held: u64 = c.files().iter().map(|f| f.2).sum();
        assert!(held <= 20_000, "{held}");
        assert!(!c.files().is_empty());
        let again = Cache::new(Some(tmp.path().join(DIR)), 20_000);
        assert_eq!(again.total.load(Ordering::Relaxed), held);
    }
}
