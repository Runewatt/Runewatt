//! Street map tiles, fetched from OpenStreetMap's tile server for the location picker and kept
//! in a small on-disk cache.
//!
//! The tile policy (<https://operations.osmfoundation.org/policies/tiles/>) asks for an
//! identifying User-Agent, caching by the server's headers, no bulk or prefetch downloading and
//! a modest number of connections. So a tile is fetched only when a browser asks for it, at most
//! [`CONNECTIONS`] at a time and at a steady rate, and kept in `map-tiles/` in the config folder
//! until its `Cache-Control` (or `Expires`) runs out, then asked for again with its `ETag`. The
//! folder is capped at [`CACHE_BYTES`]: the tiles used longest ago go first. Backups leave it out.

use super::limit::RateLimit;
use super::{GeoError, read_capped};
use parking_lot::Mutex;
use reqwest::header;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

/// The deepest zoom the standard tile layer has.
pub const MAX_ZOOM: u8 = 19;
/// The folder in the config folder that holds the cache.
pub const DIR: &str = "map-tiles";
/// How much the cache keeps.
pub const CACHE_BYTES: u64 = 50 << 20;
/// Requests to the tile server at once.
pub const CONNECTIONS: usize = 2;
/// The largest tile taken.
const MAX_TILE: usize = 512 << 10;
/// How long a tile is kept when the server doesn't say.
const DEFAULT_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// The longest a tile is kept without asking again, whatever the server says.
const MAX_TTL: Duration = Duration::from_secs(365 * 24 * 3600);
/// Marks a cache file, and its layout.
const MAGIC: &[u8; 4] = b"RWT1";

/// One tile of the Web Mercator grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tile {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

fn number(s: &str) -> Option<u32> {
    // Digits only: no sign, no spaces, and not so long it could overflow.
    (!s.is_empty() && s.len() <= 7 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

impl Tile {
    /// A tile from the route's path segments: `z`, `x` and `<y>.png`. `None` when any is off
    /// the grid at that zoom.
    pub fn parse(z: &str, x: &str, file: &str) -> Option<Tile> {
        let z = u8::try_from(number(z)?).ok().filter(|z| *z <= MAX_ZOOM)?;
        let (x, y) = (number(x)?, number(file.strip_suffix(".png")?)?);
        let side = 1u32 << z;
        (x < side && y < side).then_some(Tile { z, x, y })
    }

    fn file_name(self) -> String {
        format!("{}-{}-{}.tile", self.z, self.x, self.y)
    }

    fn from_file_name(name: &str) -> Option<Tile> {
        let mut parts = name.strip_suffix(".tile")?.split('-');
        let (z, x, y) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        Tile::parse(z, x, &format!("{y}.png"))
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

/// A tile as kept: the picture, until when it's fresh (Unix seconds) and its validators.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub png: Vec<u8>,
    pub expires: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

impl Kept {
    fn fresh(&self) -> bool {
        self.expires > unix_now()
    }

    /// Seconds a browser may keep it.
    pub fn max_age(&self) -> u64 {
        self.expires.saturating_sub(unix_now()).min(24 * 3600)
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.png.len() + 64);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.expires.to_be_bytes());
        for v in [&self.etag, &self.last_modified] {
            let v = v.as_deref().unwrap_or_default().as_bytes();
            let v = &v[..v.len().min(1024)];
            out.extend_from_slice(&(v.len() as u16).to_be_bytes());
            out.extend_from_slice(v);
        }
        out.extend_from_slice(&self.png);
        out
    }

    fn decode(b: &[u8]) -> Option<Kept> {
        let rest = b.strip_prefix(MAGIC)?;
        let (exp, mut rest) = rest.split_at_checked(8)?;
        let expires = u64::from_be_bytes(exp.try_into().ok()?);
        let mut text = || {
            let (n, r) = rest.split_at_checked(2)?;
            let (v, r) = r.split_at_checked(usize::from(u16::from_be_bytes(n.try_into().ok()?)))?;
            rest = r;
            Some(Some(String::from_utf8(v.to_vec()).ok()?).filter(|s| !s.is_empty()))
        };
        let (etag, last_modified) = (text()?, text()?);
        rest.starts_with(PNG).then(|| Kept { png: rest.to_vec(), expires, etag, last_modified })
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// What the tile server's caching headers allow: `None` for `no-store`, else how long it's fresh.
pub fn freshness(headers: &header::HeaderMap) -> Option<Duration> {
    let cc = headers.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()).unwrap_or_default().to_ascii_lowercase();
    let mut max_age = None;
    for d in cc.split(',').map(str::trim) {
        if d == "no-store" {
            return None;
        }
        if d == "no-cache" {
            max_age = Some(0);
        }
        if let Some(n) = d.strip_prefix("max-age=").and_then(|n| n.trim_matches('"').parse::<u64>().ok()) {
            max_age = max_age.or(Some(n));
        }
    }
    let ttl = match max_age {
        Some(n) => Duration::from_secs(n),
        None => headers
            .get(header::EXPIRES)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| chrono::DateTime::parse_from_rfc2822(v).ok())
            .map_or(DEFAULT_TTL, |t| {
                Duration::from_secs(u64::try_from(t.timestamp()).unwrap_or_default().saturating_sub(unix_now()))
            }),
    };
    Some(ttl.min(MAX_TTL))
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    bytes: u64,
    /// When it was last used, by a counter.
    used: u64,
}

#[derive(Default)]
struct Index {
    entries: HashMap<Tile, Entry>,
    total: u64,
    clock: u64,
}

/// The on-disk cache: an index of what's there, and the least recently used out first.
pub struct TileCache {
    dir: Option<PathBuf>,
    cap: u64,
    index: Mutex<Index>,
}

impl TileCache {
    /// The cache in `dir` (None: nothing is kept), holding at most `cap` bytes. Reads what's
    /// there, oldest first, and trims it to the cap.
    pub fn open(dir: Option<PathBuf>, cap: u64) -> Self {
        let me = Self { dir, cap, index: Mutex::default() };
        if let Some(dir) = &me.dir {
            let mut found: Vec<(SystemTime, Tile, u64)> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name();
                    let name = name.to_str()?;
                    let Some(tile) = Tile::from_file_name(name) else {
                        // A temporary file left by a crash, or something that isn't ours.
                        if name.ends_with(".tmp") {
                            let _ = std::fs::remove_file(e.path());
                        }
                        return None;
                    };
                    let meta = e.metadata().ok()?;
                    Some((meta.modified().unwrap_or(UNIX_EPOCH), tile, meta.len()))
                })
                .collect();
            found.sort_by_key(|(t, ..)| *t);
            let mut idx = me.index.lock();
            for (_, tile, bytes) in found {
                idx.clock += 1;
                let used = idx.clock;
                idx.entries.insert(tile, Entry { bytes, used });
                idx.total += bytes;
            }
            drop(idx);
            me.trim();
        }
        me
    }

    fn path(&self, t: Tile) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(t.file_name()))
    }

    /// Bytes kept now.
    pub fn size(&self) -> u64 {
        self.index.lock().total
    }

    /// A kept tile, fresh or not (blocking).
    pub fn get(&self, t: Tile) -> Option<Kept> {
        let path = self.path(t)?;
        {
            let mut idx = self.index.lock();
            idx.clock += 1;
            let now = idx.clock;
            idx.entries.get_mut(&t)?.used = now;
        }
        match std::fs::read(&path).ok().as_deref().and_then(Kept::decode) {
            Some(k) => Some(k),
            None => {
                self.forget(t);
                let _ = std::fs::remove_file(&path);
                None
            }
        }
    }

    /// Keep a tile (blocking), then trim the cache to its cap.
    pub fn put(&self, t: Tile, kept: &Kept) {
        let Some(path) = self.path(t) else { return };
        let bytes = kept.encode();
        let tmp = path.with_extension("tmp");
        let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&tmp, &bytes));
        if written.and_then(|()| std::fs::rename(&tmp, &path)).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        let mut idx = self.index.lock();
        idx.clock += 1;
        let used = idx.clock;
        let old = idx.entries.insert(t, Entry { bytes: bytes.len() as u64, used });
        idx.total = idx.total - old.map_or(0, |e| e.bytes) + bytes.len() as u64;
        drop(idx);
        self.trim();
    }

    fn forget(&self, t: Tile) {
        let mut idx = self.index.lock();
        if let Some(e) = idx.entries.remove(&t) {
            idx.total -= e.bytes;
        }
    }

    /// Down to nine tenths of the cap, the least recently used first, once it's over.
    fn trim(&self) {
        let gone: Vec<Tile> = {
            let mut idx = self.index.lock();
            if idx.total <= self.cap {
                return;
            }
            let mut by_age: Vec<(u64, Tile, u64)> = idx.entries.iter().map(|(t, e)| (e.used, *t, e.bytes)).collect();
            by_age.sort_unstable_by_key(|(used, ..)| *used);
            let target = self.cap / 10 * 9;
            let mut gone = Vec::new();
            for (_, t, bytes) in by_age {
                if idx.total <= target {
                    break;
                }
                idx.entries.remove(&t);
                idx.total -= bytes;
                gone.push(t);
            }
            gone
        };
        for t in gone {
            if let Some(p) = self.path(t) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// Tiles from the tile server, through the cache.
pub struct Tiles {
    /// The tile server's address, with `{z}`, `{x}` and `{y}` in it.
    template: String,
    cache: std::sync::Arc<TileCache>,
    slots: Semaphore,
    rate: RateLimit,
}

impl Tiles {
    pub fn new(template: String, cache: TileCache) -> Self {
        Self {
            template,
            cache: std::sync::Arc::new(cache),
            slots: Semaphore::new(CONNECTIONS),
            // A screenful of tiles at once, then eight a second while panning around.
            rate: RateLimit::new(24, Duration::from_millis(125), Duration::from_secs(6)),
        }
    }

    pub fn cache(&self) -> &TileCache {
        &self.cache
    }

    async fn kept(&self, t: Tile) -> Option<Kept> {
        let cache = self.cache.clone();
        tokio::task::spawn_blocking(move || cache.get(t)).await.ok().flatten()
    }

    async fn keep(&self, t: Tile, kept: Kept) {
        let cache = self.cache.clone();
        let _ = tokio::task::spawn_blocking(move || cache.put(t, &kept)).await;
    }

    /// A tile: from the cache while it's fresh, else from the tile server (asking with the
    /// kept one's validators). A kept tile is served stale when the server can't be reached.
    pub async fn get(&self, client: &reqwest::Client, t: Tile) -> Result<Kept, GeoError> {
        let mut old = self.kept(t).await;
        if let Some(k) = old.as_ref().filter(|k| k.fresh()) {
            return Ok(k.clone());
        }
        if !self.rate.wait().await {
            return old.ok_or(GeoError::Busy);
        }
        let Ok(_slot) = self.slots.acquire().await else { return Err(GeoError::Busy) };
        // Another request may have fetched it while this one waited.
        if let Some(k) = self.kept(t).await {
            if k.fresh() {
                return Ok(k);
            }
            old = Some(k);
        }
        let url = self
            .template
            .replace("{z}", &t.z.to_string())
            .replace("{x}", &t.x.to_string())
            .replace("{y}", &t.y.to_string());
        let mut req = client.get(&url);
        if let Some(k) = &old {
            if let Some(e) = &k.etag {
                req = req.header(header::IF_NONE_MATCH, e);
            }
            if let Some(m) = &k.last_modified {
                req = req.header(header::IF_MODIFIED_SINCE, m);
            }
        }
        let fetched = async {
            let resp = req.send().await.map_err(|e| GeoError::Unreachable(e.to_string()))?;
            let status = resp.status();
            let headers = resp.headers().clone();
            let ttl = freshness(&headers);
            let expires = unix_now() + ttl.unwrap_or_default().as_secs();
            if status == reqwest::StatusCode::NOT_MODIFIED
                && let Some(mut k) = old.clone()
            {
                k.expires = expires;
                return Ok((k, ttl.is_some()));
            }
            if !status.is_success() {
                return Err(GeoError::Unreachable(format!("the tile server answered {status}")));
            }
            let png = read_capped(resp, MAX_TILE).await?;
            if !png.starts_with(PNG) {
                return Err(GeoError::Unreachable("the tile server sent something other than a PNG".into()));
            }
            let text = |h: header::HeaderName| headers.get(h).and_then(|v| v.to_str().ok()).map(str::to_owned);
            let kept = Kept { png, expires, etag: text(header::ETAG), last_modified: text(header::LAST_MODIFIED) };
            Ok((kept, ttl.is_some()))
        }
        .await;
        match fetched {
            Ok((kept, store)) => {
                if store {
                    self.keep(t, kept.clone()).await;
                }
                Ok(kept)
            }
            Err(e) => old.ok_or(e),
        }
    }
}

/// Where the cache lives in a config folder.
pub fn cache_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(DIR)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(n: usize) -> Vec<u8> {
        let mut v = PNG.to_vec();
        v.resize(n, 7);
        v
    }

    fn kept(n: usize) -> Kept {
        Kept { png: png(n), expires: unix_now() + 3600, etag: Some("\"abc\"".into()), last_modified: None }
    }

    #[test]
    fn only_tiles_on_the_grid() {
        assert_eq!(Tile::parse("0", "0", "0.png"), Some(Tile { z: 0, x: 0, y: 0 }));
        assert_eq!(Tile::parse("19", "524287", "524287.png"), Some(Tile { z: 19, x: 524_287, y: 524_287 }));
        assert_eq!(Tile::parse("3", "7", "5.png"), Some(Tile { z: 3, x: 7, y: 5 }));
        for (z, x, f) in [
            ("0", "1", "0.png"),
            ("3", "8", "0.png"),
            ("3", "0", "8.png"),
            ("20", "0", "0.png"),
            ("19", "524288", "0.png"),
            ("-1", "0", "0.png"),
            ("+3", "0", "0.png"),
            ("3", " 1", "0.png"),
            ("3", "1", "0.jpg"),
            ("3", "1", "0"),
            ("3", "1", ".png"),
            ("3", "1", "../0.png"),
            ("3", "1", "0.png.png"),
            ("", "0", "0.png"),
            ("99999999999", "0", "0.png"),
            ("3", "0x1", "0.png"),
        ] {
            assert_eq!(Tile::parse(z, x, f), None, "{z}/{x}/{f}");
        }
        let t = Tile { z: 12, x: 2104, y: 1346 };
        assert_eq!(Tile::from_file_name(&t.file_name()), Some(t));
        assert_eq!(Tile::from_file_name("12-2104-1346-1.tile"), None);
        assert_eq!(Tile::from_file_name("1-5-0.tile"), None);
    }

    #[test]
    fn kept_tiles_read_back() {
        let k = kept(100);
        assert_eq!(Kept::decode(&k.encode()), Some(k));
        let bare = Kept { png: png(20), expires: 5, etag: None, last_modified: Some("x".into()) };
        assert_eq!(Kept::decode(&bare.encode()), Some(bare));
        assert_eq!(Kept::decode(b"RWT1"), None);
        assert_eq!(Kept::decode(b"nope"), None);
    }

    #[test]
    fn the_cache_stays_under_its_cap_dropping_the_least_used() {
        let dir = tempfile::tempdir().unwrap();
        let cap = 10_000;
        let cache = TileCache::open(Some(dir.path().join(DIR)), cap);
        let t = |x| Tile { z: 10, x, y: 1 };
        for x in 0..4 {
            cache.put(t(x), &kept(2000));
        }
        assert!(cache.size() <= cap);
        // Tile 0 is used again, so tile 1 is now the least recently used.
        assert!(cache.get(t(0)).is_some());
        cache.put(t(4), &kept(2000));
        cache.put(t(5), &kept(2000));
        assert!(cache.size() <= cap, "{} > {cap}", cache.size());
        assert!(cache.get(t(1)).is_none(), "least recently used goes first");
        assert!(cache.get(t(0)).is_some(), "used again, kept");
        assert!(cache.get(t(5)).is_some());
        let files = std::fs::read_dir(dir.path().join(DIR)).unwrap().count() as u64;
        assert_eq!(files, cache.index.lock().entries.len() as u64);

        // Reopened, it finds what's there and still respects a smaller cap.
        drop(cache);
        std::fs::write(dir.path().join(DIR).join("3-1-1.tmp"), b"half").unwrap();
        let small = TileCache::open(Some(dir.path().join(DIR)), 5000);
        assert!(small.size() <= 5000);
        assert!(!dir.path().join(DIR).join("3-1-1.tmp").exists());
        let files = std::fs::read_dir(dir.path().join(DIR)).unwrap().count() as u64;
        assert_eq!(files, small.index.lock().entries.len() as u64);
    }

    #[test]
    fn caching_headers_are_honored() {
        let h = |pairs: &[(header::HeaderName, &str)]| {
            let mut m = header::HeaderMap::new();
            for (k, v) in pairs {
                m.insert(k.clone(), v.parse().unwrap());
            }
            m
        };
        assert_eq!(
            freshness(&h(&[(header::CACHE_CONTROL, "max-age=600, stale-while-revalidate=60")])),
            Some(Duration::from_secs(600))
        );
        assert_eq!(freshness(&h(&[(header::CACHE_CONTROL, "no-store")])), None);
        assert_eq!(freshness(&h(&[(header::CACHE_CONTROL, "no-cache, max-age=600")])), Some(Duration::ZERO));
        assert_eq!(freshness(&h(&[])), Some(DEFAULT_TTL));
        assert_eq!(freshness(&h(&[(header::EXPIRES, "Wed, 21 Oct 2015 07:28:00 GMT")])), Some(Duration::ZERO));
        assert_eq!(freshness(&h(&[(header::CACHE_CONTROL, "max-age=999999999999")])), Some(MAX_TTL));
    }
}
