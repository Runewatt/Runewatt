//! Picture sources (docs/dashboards.md, "Picture sources"): named, ordered sets of pictures
//! that slideshow cards and e-ink frames show.
//!
//! Kinds:
//! - `album`: pictures from the picture library (`dashboard_pictures`) put in it; a picture can
//!   be in several. "All my pictures" ([`LIBRARY`]) is built in and holds every one.
//! - `folder`: the pictures in a folder on the server, under an allowed root ([`folder`]).
//!   Walked again every [`RESCAN_EVERY`] and on demand. Admins only.
//! - `url`: one picture fetched from an http(s) address every few minutes ([`fetch`]). Admins
//!   only.
//! - `eink`: the e-ink frames' own photos ([`EINK`], built in).
//!
//! Photo services are a kind to come, through plugins: such a source would list its items and
//! hand over each picture's bytes, which go through the same decoding as the rest
//! ([`cache`]), so the model only needs a new [`Kind`] and its arms in [`PictureSources::items`]
//! and [`PictureSources::raw`].
//!
//! Sources are kept in `.storage/runewatt.picture_sources` (backups include it, but not the
//! files of folder sources, nor the cache of pictures made from them).
//!
//! Who can see a source's pictures follows the dashboard pictures' rule (`dashboards/asset`):
//! any token that may read dashboards, and a share link only the sources its dashboard's
//! slideshow cards show, nothing more. Browsers load pictures from
//! `/api/runewatt/pictures/<source>/<item>?w=<width>`; as an `<img>` can't send a bearer
//! token, `runewatt/pictures/sources/items` hands out one for that source (signed, an hour
//! long, and dead as soon as the API token that asked for it is revoked).

pub mod cache;
pub mod fetch;
pub mod folder;

use crate::camera::token::Signer;
use crate::dashboard_pictures;
use crate::dashboard_replies::{PictureSource, SourceItems, SourceRemoveResult, SourceUse, reply};
use crate::dashboards::DashboardSystem;
use crate::eink::{Frames, PictureFeed};
use axum::extract::{FromRequestParts, Path as UrlPath, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::{Need, ScopeSet};
use runewatt_api::{AppState, Authed};
use runewatt_core::storage::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const STORE_KEY: &str = "runewatt.picture_sources";
/// The folder in the config folder that pictures can always be put in.
pub const PICTURES_DIR: &str = "pictures";
/// "All my pictures": the whole picture library.
pub const LIBRARY: &str = "library";
/// The e-ink frames' own photos.
pub const EINK: &str = "eink";
const MAX_SOURCES: usize = 32;
/// Folders are walked again this often.
pub const RESCAN_EVERY: Duration = Duration::from_secs(15 * 60);
/// How long a picture token lasts.
pub const TOKEN_TTL: Duration = Duration::from_secs(60 * 60);
/// An address source fetches its picture every so many minutes.
pub const MIN_EVERY_MINUTES: u32 = 1;
pub const MAX_EVERY_MINUTES: u32 = 24 * 60;
const DEFAULT_EVERY_MINUTES: u32 = 10;
/// Pictures made at once (decoding a big photo takes a while and a lot of memory).
const DECODES_AT_ONCE: usize = 2;

/// What a source's pictures come from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kind {
    Album,
    Folder { path: String },
    Url { url: String, every_minutes: u32 },
}

impl Kind {
    fn name(&self) -> &'static str {
        match self {
            Kind::Album => "album",
            Kind::Folder { .. } => "folder",
            Kind::Url { .. } => "url",
        }
    }

    /// Only admins add, change or see the workings of folder and address sources.
    fn admin_only(&self) -> bool {
        !matches!(self, Kind::Album)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub kind: Kind,
    pub created: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    sources: Vec<Source>,
}

/// One picture of a source.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SourceItem"))]
pub struct Item {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub date: Option<String>,
}

/// What a folder or address source last found.
#[derive(Default, Clone)]
struct Status {
    scan: Option<Arc<folder::Scan>>,
    /// An address's picture, written fresh: its id and bytes.
    latest: Option<(String, Arc<Vec<u8>>)>,
    tried: Option<Instant>,
    when: Option<DateTime<Utc>>,
    error: Option<String>,
}

/// Who's asking.
pub struct Who {
    pub scopes: Arc<ScopeSet>,
    pub admin: bool,
}

impl Who {
    fn from(req: &WsRequest) -> Self {
        Self { scopes: req.scopes.clone(), admin: req.is_admin }
    }
}

fn invalid(m: impl Into<String>) -> WsError {
    WsError::invalid(m.into())
}

fn not_found() -> WsError {
    WsError::not_found("no such picture source")
}

fn slug_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn iso(t: DateTime<Utc>) -> String {
    runewatt_core::time::isoformat(&t)
}

pub struct PictureSources {
    config_dir: Option<PathBuf>,
    store: Option<Store>,
    unreadable: bool,
    saved: RwLock<Saved>,
    changing: Mutex<()>,
    status: Mutex<HashMap<String, Status>>,
    /// More folders sources may be in (Settings › Server › Pictures, `RUNEWATT_PICTURE_FOLDERS`).
    extra_roots: Box<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
    dash: OnceLock<Arc<DashboardSystem>>,
    frames: OnceLock<Arc<Frames>>,
    signer: Signer,
    cache: cache::Cache,
    decodes: tokio::sync::Semaphore,
}

impl PictureSources {
    /// Sources kept in `config_dir` (none: in memory, for tests). Makes its `pictures/` folder.
    pub fn load(config_dir: Option<&Path>, extra_roots: Box<dyn Fn() -> Vec<PathBuf> + Send + Sync>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let (saved, unreadable) = match store.as_ref().map(Store::load_or_default::<Saved>) {
            Some(Ok(s)) => (s, false),
            Some(Err(e)) => {
                tracing::warn!("picture sources unreadable; nothing is saved over them: {e}");
                (Saved::default(), true)
            }
            None => (Saved::default(), false),
        };
        if let Some(d) = config_dir
            && let Err(e) = std::fs::create_dir_all(d.join(PICTURES_DIR))
        {
            tracing::warn!("couldn't make the pictures folder: {e}");
        }
        Arc::new(Self {
            config_dir: config_dir.map(Path::to_path_buf),
            store,
            unreadable,
            saved: RwLock::new(saved),
            changing: Mutex::new(()),
            status: Mutex::new(HashMap::new()),
            extra_roots,
            dash: OnceLock::new(),
            frames: OnceLock::new(),
            signer: Signer::new(),
            cache: cache::Cache::new(config_dir.map(|d| d.join(cache::DIR)), cache::MAX_CACHE_BYTES),
            decodes: tokio::sync::Semaphore::new(DECODES_AT_ONCE),
        })
    }

    pub fn set_dashboards(&self, dash: Arc<DashboardSystem>) {
        let _ = self.dash.set(dash);
    }

    /// The e-ink frames: their photos are a source, and they can show any source.
    pub fn set_frames(self: &Arc<Self>, frames: Arc<Frames>) {
        let feed: Arc<dyn PictureFeed> = self.clone();
        frames.set_feed(Arc::downgrade(&feed));
        let _ = self.frames.set(frames);
    }

    /// The folders sources may be in, resolved: the config folder's `pictures/` first.
    pub fn roots(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for r in self.config_dir.iter().map(|d| d.join(PICTURES_DIR)).chain((self.extra_roots)()) {
            if let Ok(r) = folder::dunce_canonical(&r)
                && r.is_dir()
                && !out.contains(&r)
            {
                out.push(r);
            }
        }
        out
    }

    fn sources(&self) -> Vec<Source> {
        self.saved.read().sources.clone()
    }

    fn find(&self, id: &str) -> Option<Source> {
        self.saved.read().sources.iter().find(|s| s.id == id).cloned()
    }

    fn persist(&self, next: Saved) -> Result<(), WsError> {
        if self.unreadable {
            return Err(WsError::new(
                "unknown_error",
                format!("{STORE_KEY} couldn't be read when Runewatt started, so nothing is saved over it; see the log"),
            ));
        }
        if let Some(store) = &self.store {
            store.save(&next).map_err(|e| WsError::new("unknown_error", e.to_string()))?;
        }
        *self.saved.write() = next;
        Ok(())
    }

    // ---- who may do what ----

    /// May `scopes` see source `id`'s pictures? Anyone who may read dashboards; a share link,
    /// only a source a slideshow card on its dashboard shows.
    pub fn may_read(&self, scopes: &ScopeSet, id: &str) -> bool {
        if !scopes.satisfies(Need::DashboardsRead) {
            return false;
        }
        if !scopes.is_share() {
            return true;
        }
        let Some(dash) = self.dash.get() else { return false };
        scopes.shared_dashboards().iter().any(|d| dash.shows_source(d, id))
    }

    fn may_change(&self, kind: &Kind, who: &Who) -> Result<(), WsError> {
        if !who.scopes.satisfies(Need::DashboardsWrite) || who.scopes.is_share() {
            return Err(WsError::unauthorized());
        }
        if kind.admin_only() && !who.admin {
            return Err(WsError::new("unauthorized", "only an admin can add or change folder and address sources"));
        }
        if matches!(kind, Kind::Album) {
            DashboardSystem::may_change_pictures(&who.scopes)?;
        }
        Ok(())
    }

    // ---- what's in them ----

    fn library(&self) -> Vec<dashboard_pictures::Picture> {
        self.dash.get().map(|d| d.pictures().list()).unwrap_or_default()
    }

    /// A source's pictures, in order (blocking for nothing: folders and addresses are read in
    /// the background).
    pub fn items(&self, id: &str) -> Result<Vec<Item>, WsError> {
        let pic = |p: dashboard_pictures::Picture| Item { id: p.asset_id, name: p.name, date: Some(p.added_at) };
        match id {
            LIBRARY => return Ok(self.library().into_iter().map(pic).collect()),
            EINK => {
                let frames = self.frames.get().ok_or_else(not_found)?;
                return Ok(frames
                    .photos()
                    .into_iter()
                    .map(|p| Item { id: p.id, name: p.name, date: Some(iso(p.added)) })
                    .collect());
            }
            _ => {}
        }
        let src = self.find(id).ok_or_else(not_found)?;
        let status = self.status.lock().get(id).cloned().unwrap_or_default();
        Ok(match src.kind {
            Kind::Album => self.library().into_iter().filter(|p| p.albums.iter().any(|a| a == id)).map(pic).collect(),
            Kind::Folder { .. } => status
                .scan
                .map(|s| {
                    s.entries
                        .iter()
                        .map(|e| Item { id: e.id.clone(), name: e.name.clone(), date: e.modified.map(iso) })
                        .collect()
                })
                .unwrap_or_default(),
            Kind::Url { .. } => status
                .latest
                .map(|(item, _)| vec![Item { id: item, name: src.name.clone(), date: status.when.map(iso) }])
                .unwrap_or_default(),
        })
    }

    /// A picture as it was found (blocking).
    fn raw(&self, id: &str, item: &str) -> Result<Vec<u8>, WsError> {
        let gone = || WsError::not_found("no such picture");
        let from_library = |album: Option<&str>| {
            let dash = self.dash.get().ok_or_else(gone)?;
            let (p, bytes) = dash.pictures().read(item).ok_or_else(gone)?;
            if album.is_some_and(|a| !p.albums.iter().any(|x| x == a)) {
                return Err(gone());
            }
            Ok(bytes)
        };
        match id {
            LIBRARY => return from_library(None),
            EINK => return self.frames.get().and_then(|f| f.photo_bytes(item)).map(|b| b.to_vec()).ok_or_else(gone),
            _ => {}
        }
        let src = self.find(id).ok_or_else(not_found)?;
        match src.kind {
            Kind::Album => from_library(Some(id)),
            Kind::Folder { path } => {
                let rel = {
                    let status = self.status.lock();
                    let scan = status.get(id).and_then(|s| s.scan.clone()).ok_or_else(gone)?;
                    scan.entries.iter().find(|e| e.id == item).map(|e| e.rel.clone()).ok_or_else(gone)?
                };
                let root = folder::resolve(&path, &self.roots()).map_err(invalid)?;
                folder::read(&root, &rel).map_err(WsError::not_found)
            }
            Kind::Url { .. } => match self.status.lock().get(id).and_then(|s| s.latest.clone()) {
                Some((at, bytes)) if at == item => Ok(bytes.to_vec()),
                _ => Err(gone()),
            },
        }
    }

    /// A picture at `width` (snapped to [`cache::WIDTHS`]), written fresh (blocking).
    pub fn image(&self, id: &str, item: &str, width: u32) -> Result<Vec<u8>, WsError> {
        let raw = self.raw(id, item)?;
        self.cache
            .picture(&raw, cache::snap(Some(width)))
            .map_err(|e| invalid(format!("this picture can't be shown: {e}")))
    }

    fn view(&self, s: &Source, admin: bool) -> PictureSource {
        let status = self.status.lock().get(&s.id).cloned().unwrap_or_default();
        let (path, url, every_minutes) = match &s.kind {
            Kind::Folder { path } if admin => (Some(path.clone()), None, None),
            Kind::Url { url, every_minutes } if admin => (None, Some(url.clone()), Some(*every_minutes)),
            _ => (None, None, None),
        };
        PictureSource {
            id: s.id.clone(),
            name: s.name.clone(),
            kind: s.kind.name(),
            builtin: false,
            count: self.items(&s.id).map_or(0, |i| i.len()),
            updated: status.when.map(iso),
            error: status.error,
            truncated: status.scan.as_ref().is_some_and(|x| x.truncated),
            path,
            url,
            every_minutes,
        }
    }

    /// The sources `who` may see, built-in ones first.
    pub fn list(&self, who: &Who) -> Vec<Value> {
        self.views(who).iter().map(reply).collect()
    }

    fn views(&self, who: &Who) -> Vec<PictureSource> {
        let mut out = Vec::new();
        let builtin = |id: &str, name: &str, kind: &'static str| PictureSource {
            id: id.to_owned(),
            name: name.to_owned(),
            kind,
            builtin: true,
            count: self.items(id).map_or(0, |i| i.len()),
            ..PictureSource::default()
        };
        if self.may_read(&who.scopes, LIBRARY) {
            out.push(builtin(LIBRARY, "All my pictures", "album"));
        }
        if self.frames.get().is_some() && self.may_read(&who.scopes, EINK) {
            out.push(builtin(EINK, "E-ink frame photos", "eink"));
        }
        out.extend(
            self.sources().iter().filter(|s| self.may_read(&who.scopes, &s.id)).map(|s| self.view(s, who.admin)),
        );
        out
    }

    /// The source with `id`, as `who` sees it.
    fn view_of(&self, id: &str, who: &Who) -> Result<PictureSource, WsError> {
        if !self.may_read(&who.scopes, id) {
            return Err(not_found());
        }
        self.views(who).into_iter().find(|v| v.id == id).ok_or_else(not_found)
    }

    // ---- changes ----

    fn unique_id(&self, name: &str) -> String {
        let base: String = runewatt_core::entity_id::slugify(name).chars().take(40).collect();
        let base = if base.is_empty() { "pictures".to_owned() } else { base };
        let taken = |id: &str| id == LIBRARY || id == EINK || self.find(id).is_some();
        if !taken(&base) {
            return base;
        }
        (2..).map(|n| format!("{base}-{n}")).find(|id| !taken(id)).unwrap_or(base)
    }

    fn name_of(input: &Value) -> Result<Option<String>, WsError> {
        match input.get("name") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(n)) => {
                let n = dashboard_pictures::clean_name(n);
                if n.is_empty() { Err(invalid("a source needs a name")) } else { Ok(Some(n)) }
            }
            Some(_) => Err(invalid("name must be text")),
        }
    }

    /// `kind` with what `input` changes.
    fn changed_kind(&self, kind: Kind, input: &Value) -> Result<Kind, WsError> {
        Ok(match kind {
            Kind::Album => Kind::Album,
            Kind::Folder { path } => {
                let path = input.get("path").and_then(Value::as_str).map_or(path, str::to_owned);
                let real = folder::resolve(&path, &self.roots()).map_err(invalid)?;
                Kind::Folder { path: real.to_string_lossy().into_owned() }
            }
            Kind::Url { url, every_minutes } => {
                let url = input.get("url").and_then(Value::as_str).map_or(url, str::to_owned);
                let url = fetch::check_url(&url).map_err(invalid)?.to_string();
                let every = match input.get("every_minutes") {
                    None | Some(Value::Null) => every_minutes,
                    Some(v) => v
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|n| (MIN_EVERY_MINUTES..=MAX_EVERY_MINUTES).contains(n))
                        .ok_or_else(|| invalid("every_minutes is 1 to 1440"))?,
                };
                Kind::Url { url, every_minutes: every }
            }
        })
    }

    fn album_pictures(input: &Value) -> Result<Option<Vec<String>>, WsError> {
        match input.get("pictures") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(a)) if a.len() <= dashboard_pictures::MAX_PICTURES => a
                .iter()
                .map(|x| x.as_str().filter(|s| dashboard_pictures::valid_id(s)).map(str::to_owned))
                .collect::<Option<Vec<_>>>()
                .map(Some)
                .ok_or_else(|| invalid("pictures must be picture ids")),
            Some(_) => Err(invalid("pictures must be a list of picture ids")),
        }
    }

    /// Add a source (blocking: a folder is walked, or an address fetched, before it's back).
    pub async fn add(self: &Arc<Self>, input: Value, who: Who) -> Result<Value, WsError> {
        let kind = match input.get("kind").and_then(Value::as_str) {
            Some("album") => Kind::Album,
            Some("folder") => Kind::Folder { path: String::new() },
            Some("url") => Kind::Url { url: String::new(), every_minutes: DEFAULT_EVERY_MINUTES },
            _ => return Err(invalid("kind is album, folder or url")),
        };
        self.may_change(&kind, &who)?;
        let name = Self::name_of(&input)?.ok_or_else(|| invalid("a source needs a name"))?;
        let pictures = Self::album_pictures(&input)?;
        if let (Some(ids), Some(dash)) = (&pictures, self.dash.get())
            && ids.iter().any(|i| !dash.pictures().contains(i))
        {
            return Err(WsError::not_found("no such picture in the library"));
        }
        let me = self.clone();
        let src = tokio::task::spawn_blocking(move || -> Result<Source, WsError> {
            let kind = me.changed_kind(kind, &input)?;
            let _changing = me.changing.lock();
            if me.saved.read().sources.len() >= MAX_SOURCES {
                return Err(WsError::new("not_allowed", format!("at most {MAX_SOURCES} picture sources")));
            }
            let src = Source { id: me.unique_id(&name), name, kind, created: iso(Utc::now()) };
            let mut next = Saved { sources: me.sources() };
            next.sources.push(src.clone());
            me.persist(next)?;
            Ok(src)
        })
        .await
        .map_err(|e| WsError::new("unknown_error", e.to_string()))??;
        if let (Some(ids), Some(dash)) = (pictures, self.dash.get()) {
            dash.set_album(&src.id, &ids, &who.scopes)?;
        }
        self.refresh(&src).await;
        self.view_of(&src.id, &who).map(reply)
    }

    pub async fn update(self: &Arc<Self>, input: Value, who: Who) -> Result<Value, WsError> {
        let id =
            input.get("source_id").and_then(Value::as_str).ok_or_else(|| invalid("source_id is required"))?.to_owned();
        let src = self.find(&id).ok_or_else(|| {
            if id == LIBRARY || id == EINK {
                WsError::new("not_allowed", "built-in sources can't be changed")
            } else {
                not_found()
            }
        })?;
        self.may_change(&src.kind, &who)?;
        let name = Self::name_of(&input)?;
        let pictures = Self::album_pictures(&input)?;
        let me = self.clone();
        let sid = id.clone();
        let next = tokio::task::spawn_blocking(move || -> Result<Source, WsError> {
            let kind = me.changed_kind(src.kind.clone(), &input)?;
            let _changing = me.changing.lock();
            let mut saved = Saved { sources: me.sources() };
            let s = saved.sources.iter_mut().find(|s| s.id == sid).ok_or_else(not_found)?;
            let moved = s.kind != kind;
            s.kind = kind;
            if let Some(n) = name {
                s.name = n;
            }
            let out = s.clone();
            me.persist(saved)?;
            if moved {
                me.status.lock().remove(&sid);
            }
            Ok(out)
        })
        .await
        .map_err(|e| WsError::new("unknown_error", e.to_string()))??;
        if let (Some(ids), Some(dash)) = (pictures, self.dash.get()) {
            if !matches!(next.kind, Kind::Album) {
                return Err(invalid("only an album holds pictures from the library"));
            }
            dash.set_album(&id, &ids, &who.scopes)?;
        }
        if !self.status.lock().contains_key(&id) {
            self.refresh(&next).await;
        }
        self.view_of(&id, &who).map(reply)
    }

    /// Remove a source; one that's shown somewhere only with `force`, and otherwise what shows
    /// it is said.
    pub fn remove(&self, id: &str, force: bool, who: &Who) -> Result<Value, WsError> {
        let src = self.find(id).ok_or_else(|| {
            if id == LIBRARY || id == EINK {
                WsError::new("not_allowed", "built-in sources can't be removed")
            } else {
                not_found()
            }
        })?;
        self.may_change(&src.kind, who)?;
        let mut used_by: Vec<SourceUse> = self
            .dash
            .get()
            .map(|d| d.source_usage(id))
            .unwrap_or_default()
            .into_iter()
            .map(|u| SourceUse { kind: u.kind, id: Some(u.id), title: u.title })
            .collect();
        if let Some(f) = self.frames.get() {
            used_by.extend(f.using_source(id).into_iter().map(|title| SourceUse { kind: "frame", id: None, title }));
        }
        if !used_by.is_empty() && !force {
            return Ok(reply(SourceRemoveResult { removed: false, used_by }));
        }
        {
            let _changing = self.changing.lock();
            let mut saved = Saved { sources: self.sources() };
            saved.sources.retain(|s| s.id != id);
            self.persist(saved)?;
        }
        self.status.lock().remove(id);
        if matches!(src.kind, Kind::Album)
            && let Some(d) = self.dash.get()
        {
            d.pictures().drop_album(id)?;
        }
        if let Some(f) = self.frames.get() {
            f.forget_source(id);
        }
        Ok(reply(SourceRemoveResult { removed: true, used_by }))
    }

    // ---- folders and addresses ----

    /// Walk a folder or fetch an address now.
    pub async fn refresh(self: &Arc<Self>, src: &Source) {
        let started = Instant::now();
        let (scan, latest, error) = match &src.kind {
            Kind::Album => return,
            Kind::Folder { path } => {
                let (me, path) = (self.clone(), path.clone());
                let found = tokio::task::spawn_blocking(move || {
                    folder::resolve(&path, &me.roots()).and_then(|root| folder::scan(&root))
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                match found {
                    Ok(s) => (Some(Arc::new(s)), None, None),
                    Err(e) => (None, None, Some(e)),
                }
            }
            Kind::Url { url, .. } => {
                let made = match fetch::check_url(url) {
                    Ok(u) => match fetch::fetch(&u).await {
                        Ok(raw) => {
                            let _one = self.decodes.acquire().await;
                            tokio::task::spawn_blocking(move || {
                                cache::render(&raw, cache::WIDTHS[cache::WIDTHS.len() - 1])
                            })
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                        }
                        Err(e) => Err(e),
                    },
                    Err(e) => Err(e),
                };
                match made {
                    Ok(bytes) => {
                        let item = hex::encode(&Sha256::digest(&bytes)[..8]);
                        (None, Some((item, Arc::new(bytes))), None)
                    }
                    Err(e) => (None, None, Some(e)),
                }
            }
        };
        let mut status = self.status.lock();
        let st = status.entry(src.id.clone()).or_default();
        st.tried = Some(started);
        if let Some(e) = error {
            tracing::debug!("picture source {}: {e}", src.id);
            st.error = Some(e);
            // A folder that can't be read shows nothing; an address keeps its last picture.
            if matches!(src.kind, Kind::Folder { .. }) {
                st.scan = None;
            }
            return;
        }
        st.error = None;
        st.when = Some(Utc::now());
        if scan.is_some() {
            st.scan = scan;
        }
        if latest.is_some() {
            st.latest = latest;
        }
    }

    /// Walk or fetch source `id` now (admins).
    pub async fn rescan(self: &Arc<Self>, id: &str, who: &Who) -> Result<Value, WsError> {
        if let Some(src) = self.find(id) {
            self.may_change(&src.kind, who)?;
            self.refresh(&src).await;
        }
        self.view_of(id, who).map(reply)
    }

    /// Sources that are due a walk or a fetch.
    fn due(&self) -> Vec<Source> {
        let status = self.status.lock();
        self.sources()
            .into_iter()
            .filter(|s| {
                let every = match &s.kind {
                    Kind::Album => return false,
                    Kind::Folder { .. } => RESCAN_EVERY,
                    Kind::Url { every_minutes, .. } => Duration::from_secs(u64::from(*every_minutes) * 60),
                };
                status.get(&s.id).and_then(|st| st.tried).is_none_or(|t| t.elapsed() >= every)
            })
            .collect()
    }

    /// Keeps folders walked and addresses fetched until Runewatt stops.
    pub async fn run(self: Arc<Self>) {
        loop {
            for src in self.due() {
                self.refresh(&src).await;
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    }

    /// A token for source `id`'s picture addresses, for API token `token_id`.
    fn token(&self, id: &str, token_id: &str) -> (String, u64) {
        self.signer.issue_for(id, token_id, TOKEN_TTL)
    }

    /// Source `id`'s pictures and how to load them.
    pub fn items_for(&self, id: &str, who: &Who, token_id: &str) -> Result<Value, WsError> {
        let source = self.view_of(id, who)?;
        let items = self.items(id)?;
        let (token, expires) = self.token(id, token_id);
        Ok(reply(SourceItems { source, items, path: format!("/api/runewatt/pictures/{id}/"), token, expires }))
    }
}

impl PictureFeed for PictureSources {
    fn picture_ids(&self, source: &str) -> Option<Vec<String>> {
        self.items(source).ok().map(|i| i.into_iter().map(|i| i.id).collect())
    }

    fn picture(&self, source: &str, item: &str, long_edge: u32) -> Option<Vec<u8>> {
        self.image(source, item, long_edge).ok()
    }
}

// ---- WebSocket commands ----

pub struct PictureSourcesExt(pub Arc<PictureSources>);

fn id_param(extra: Value) -> Value {
    let mut props = json!({"source_id": {"type": "string"}});
    if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    json!({"type": "object", "required": ["source_id"], "properties": props})
}

impl WsExtension for PictureSourcesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let fields = json!({
            "name": {"type": "string", "maxLength": dashboard_pictures::MAX_NAME_CHARS},
            "path": {"type": "string", "description": "folder: a folder under an allowed picture folder (relative paths are taken from the config folder's pictures/)"},
            "url": {"type": "string", "description": "url: an http(s) address answering with a picture"},
            "every_minutes": {"type": "integer", "minimum": MIN_EVERY_MINUTES, "maximum": MAX_EVERY_MINUTES},
            "pictures": {"type": "array", "items": {"type": "string"}, "description": "album: the picture library ids it holds"},
        });
        let mut add = fields.clone();
        add["kind"] = json!({"type": "string", "enum": ["album", "folder", "url"]});
        vec![
            WsCommandSpec::new("runewatt/pictures/sources/list", Need::DashboardsRead, "Picture sources for slideshows and e-ink frames (folder paths and addresses for admins only)"),
            WsCommandSpec::new("runewatt/pictures/sources/add", Need::DashboardsWrite, "Add a picture source: an album of library pictures, or (admins) a server folder or an image address")
                .params(json!({"type": "object", "required": ["kind", "name"], "properties": add})),
            WsCommandSpec::new("runewatt/pictures/sources/update", Need::DashboardsWrite, "Rename a picture source, change its folder or address, or set an album's pictures")
                .params(id_param(fields)),
            WsCommandSpec::new("runewatt/pictures/sources/remove", Need::DashboardsWrite, "Remove a picture source; one a dashboard or frame shows only with force (it says what shows it)")
                .params(id_param(json!({"force": {"type": "boolean"}}))),
            WsCommandSpec::new("runewatt/pictures/sources/items", Need::DashboardsRead, "A source's pictures, with the path and token to load them from /api/runewatt/pictures/<source>/<item>?w=<width>&token=<token>")
                .params(id_param(json!({}))),
            WsCommandSpec::new("runewatt/pictures/sources/rescan", Need::Admin, "Walk a folder source again or fetch an address source now")
                .params(id_param(json!({}))),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let op = ty.strip_prefix("runewatt/pictures/sources/")?.to_owned();
        let me = self.0.clone();
        Some(Box::pin(async move {
            let who = Who::from(&req);
            let id = req.str("source_id").map(str::to_owned);
            let need_id = || id.clone().filter(|i| slug_ok(i)).ok_or_else(|| invalid("source_id is required"));
            match op.as_str() {
                "list" => Ok(json!(me.list(&who))),
                "add" => me.add(req.msg.clone(), who).await,
                "update" => me.update(req.msg.clone(), who).await,
                "remove" => {
                    let id = need_id()?;
                    let force = req.msg.get("force").and_then(Value::as_bool).unwrap_or(false);
                    tokio::task::spawn_blocking(move || me.remove(&id, force, &who))
                        .await
                        .map_err(|e| WsError::new("unknown_error", e.to_string()))?
                }
                "items" => me.items_for(&need_id()?, &who, &req.token_id),
                "rescan" => me.rescan(&need_id()?, &who).await,
                _ => Err(WsError::new("unknown_command", format!("unknown command {op}"))),
            }
        }))
    }
}

// ---- the pictures themselves ----

fn plain(status: StatusCode, msg: &'static str) -> Response {
    (status, msg).into_response()
}

async fn picture(
    me: Arc<PictureSources>,
    state: AppState,
    (source, item): (String, String),
    q: HashMap<String, String>,
    req: Request,
) -> Response {
    if !slug_ok(&source) || item.is_empty() || item.len() > 64 || !item.bytes().all(|b| b.is_ascii_hexdigit()) {
        return plain(StatusCode::NOT_FOUND, "no such picture");
    }
    let allowed = match q.get("token") {
        Some(t) => me.signer.verify(t, &source).is_some_and(|tok| state.auth.token_active(&tok)),
        None => {
            let (mut parts, _) = req.into_parts();
            match Authed::from_request_parts(&mut parts, &state).await {
                Ok(Authed(p)) => state.auth.token_active(&p.token_id) && me.may_read(&p.scopes, &source),
                Err(_) => false,
            }
        }
    };
    if !allowed {
        return plain(StatusCode::UNAUTHORIZED, "a picture token or a token that may see this source is required");
    }
    let width = cache::snap(q.get("w").and_then(|w| w.parse().ok()));
    let Ok(_one) = me.decodes.acquire().await else { return plain(StatusCode::SERVICE_UNAVAILABLE, "stopping") };
    let worker = me.clone();
    let made = tokio::task::spawn_blocking(move || worker.image(&source, &item, width)).await;
    match made {
        Ok(Ok(bytes)) => (
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "private, max-age=3600"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox"),
            ],
            bytes,
        )
            .into_response(),
        Ok(Err(e)) if e.code == "not_found" => plain(StatusCode::NOT_FOUND, "no such picture"),
        Ok(Err(_)) => plain(StatusCode::UNPROCESSABLE_ENTITY, "this picture can't be shown"),
        Err(_) => plain(StatusCode::INTERNAL_SERVER_ERROR, "couldn't make the picture"),
    }
}

pub fn routes(me: Arc<PictureSources>) -> Vec<RouteSpec> {
    vec![
        RouteSpec::get(
            "/api/runewatt/pictures/{source_id}/{item_id}",
            "picture_source_item",
            "dashboards",
            Need::Public,
            "A picture of a picture source, decoded and written fresh as a JPEG: ?token= from runewatt/pictures/sources/items, or a bearer token that may see the source",
            move || {
                let me = me.clone();
                axum::routing::get(
                    move |State(s): State<AppState>, UrlPath(ids): UrlPath<(String, String)>, Query(q): Query<HashMap<String, String>>, req: Request| {
                        picture(me.clone(), s, ids, q, req)
                    },
                )
            },
        )
        .path_param("source_id", "The picture source")
        .path_param("item_id", "The picture, as runewatt/pictures/sources/items lists it")
        .query("w", false, "The width it's shown at, in device pixels (made at 480, 960, 1440 or 2048)", json!({"type": "integer"}))
        .query("token", false, "A picture token from runewatt/pictures/sources/items", json!({"type": "string"}))
        .not_for_agents(),
    ]
}

#[cfg(test)]
mod tests;
