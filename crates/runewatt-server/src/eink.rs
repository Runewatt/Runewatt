//! E-ink frames (docs/eink.md): photos for e-ink panels, served to TRMNL frames (their open
//! device protocol, `/api/setup`, `/api/display` and `/api/log`) and to any frame that fetches a
//! picture from a URL.
//!
//! A TRMNL frame pointed at Runewatt shows a pairing screen with a six-character code until an
//! admin adds it in Settings › E-ink frames. From then on each wake shows the next photo, fitted
//! and dithered for its panel. A frame Runewatt doesn't know (removed, or set up elsewhere) gets
//! the pairing screen again: never the protocol's "reset" answer, which would also wipe the
//! frame's Wi-Fi.
//!
//! OpenEPaperLink tags are the other way round: Runewatt pushes their pictures to the tags'
//! access point ([`oepl`]).
//!
//! Picture addresses carry the frame's own random token (`/api/eink/<token>/<file>`), as
//! frames download them without signing in.

mod board;
mod oepl;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_core::entity_id::slugify;
use runewatt_core::registry::{DeviceInfo, EntityRegistration};
use runewatt_core::storage::Store;
use runewatt_core::{EntityId, Runewatt, ServiceCall, ServiceDescription, ServiceError, SetStateOptions};
use runewatt_eink::render::{self, Encoded, Fit, Palette};
use runewatt_eink::{text, trmnl};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

const STORE_KEY: &str = "runewatt.eink";
const PHOTO_DIR: &str = "eink-photos";
const MAX_FRAMES: usize = 50;
const MAX_PHOTOS: usize = 2000;
/// Entities on one dashboard.
const MAX_BOARD_ENTITIES: usize = 24;
/// Frames waiting to be added; the oldest is dropped past this.
const MAX_WAITING: usize = 8;
/// A waiting frame asks again this often (seconds).
const WAITING_REFRESH: u32 = 60;
const MAX_NAME: usize = 80;
const DEFAULT_REFRESH_MINUTES: u32 = 15;
/// The platform and service domain of frames' entities.
const DOMAIN: &str = "eink";

/// What a frame shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    /// The photos, in turn.
    #[default]
    Photos,
    /// The entities it was given, as a dashboard.
    Dashboard,
}

/// How a frame talks to Runewatt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The TRMNL device protocol.
    Trmnl,
    /// Fetches `/api/eink/<token>/latest` (ESPHome `online_image`, Inkplate, a script, ...).
    Link,
    /// An OpenEPaperLink tag: Runewatt pushes its picture to the tag's access point.
    Oepl,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Frame {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// An admin added it; until then it shows the pairing screen.
    pub added: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    /// An OpenEPaperLink tag's access point (`http://host[:port]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ap: Option<String>,
    /// The code the pairing screen shows.
    pub code: String,
    /// What a TRMNL frame sends as `Access-Token`.
    key: String,
    /// The secret part of its picture addresses.
    token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    pub width: u32,
    pub height: u32,
    pub palette: String,
    pub fit: String,
    pub refresh_minutes: u32,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub show: Show,
    /// The picture source it shows photos from (`picture_sources`); none: the frames' own
    /// photos, as before there were sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// What its dashboard shows, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<String>,
    /// Which photo is showing (an index into the photos, wrapped).
    #[serde(default)]
    position: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_voltage: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rssi: Option<i32>,
    pub created: DateTime<Utc>,
}

impl Frame {
    fn palette(&self) -> Palette {
        Palette::parse(&self.palette).unwrap_or(Palette::Mono)
    }

    fn fit(&self) -> Fit {
        Fit::parse(&self.fit).unwrap_or(Fit::Cover)
    }

    fn battery(&self) -> Option<u8> {
        let v = self.battery_voltage.filter(|v| *v > 0.5)?;
        Some(if self.kind == Kind::Oepl {
            runewatt_eink::oepl::battery_percent((v * 1000.0).round() as u32)
        } else {
            trmnl::battery_percent(v)
        })
    }

    /// What the web app sees (no secrets but the picture address, which admins may hand to a
    /// frame).
    fn view(&self, shown: Option<&Shown>) -> Value {
        json!({
            "id": self.id,
            "kind": self.kind,
            "name": self.name,
            "added": self.added,
            "mac": self.mac,
            "ap": self.ap,
            "code": self.code,
            "model": self.model,
            "firmware": self.firmware,
            "width": self.width,
            "height": self.height,
            "palette": self.palette,
            "fit": self.fit,
            "refresh_minutes": self.refresh_minutes,
            "shuffle": self.shuffle,
            "show": self.show,
            "source": self.source,
            "entities": self.entities,
            "seen": self.seen,
            "battery_voltage": self.battery_voltage,
            "battery": self.battery(),
            "rssi": self.rssi,
            "link": format!("/api/eink/{}/latest", self.token),
            "showing": shown.map(|s| format!("/api/eink/{}/{}", self.token, s.filename)),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Photo {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub added: DateTime<Utc>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    frames: Vec<Frame>,
    photos: Vec<Photo>,
}

/// The picture a frame was last given.
#[derive(Clone)]
struct Shown {
    filename: String,
    image: Arc<Encoded>,
    at: std::time::Instant,
    /// What it was drawn from: the same again draws the same picture.
    print: u64,
}

/// Changes an admin can make to a frame.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    pub name: Option<String>,
    pub palette: Option<String>,
    pub fit: Option<String>,
    pub refresh_minutes: Option<u32>,
    pub shuffle: Option<bool>,
    pub show: Option<Show>,
    /// A picture source's id, or empty for the frames' own photos.
    pub source: Option<String>,
    pub entities: Option<Vec<String>>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub struct Frames {
    store: Option<Store>,
    photo_dir: Option<PathBuf>,
    saved: Mutex<Saved>,
    /// Photos, when there's no folder to keep them in (tests).
    in_memory: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    shown: Mutex<HashMap<String, Shown>>,
    /// Where frames' sensors go (none in tests that don't need them).
    runewatt: Option<Runewatt>,
    /// Picture sources, for frames that show one (set once both exist).
    feed: OnceLock<Weak<dyn PictureFeed>>,
}

/// Where a frame set to a picture source gets its photos (`picture_sources`).
pub trait PictureFeed: Send + Sync {
    /// The source's pictures, by id, in order; `None` when there's no such source.
    fn picture_ids(&self, source: &str) -> Option<Vec<String>>;
    /// One of them, decoded and re-encoded by Runewatt, at most `long_edge` pixels on its long
    /// edge (blocking).
    fn picture(&self, source: &str, item: &str, long_edge: u32) -> Option<Vec<u8>>;
}

fn random_hex(n: usize) -> String {
    (0..n).map(|_| format!("{:02x}", rand::random::<u8>())).collect()
}

fn invalid(msg: impl Into<String>) -> WsError {
    WsError::invalid(msg.into())
}

fn clean_name(name: &str) -> Result<String, WsError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(invalid(format!("a name is 1 to {MAX_NAME} characters")));
    }
    Ok(name.to_owned())
}

impl Frames {
    pub fn load(config_dir: Option<&Path>, runewatt: Option<Runewatt>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let saved = match store.as_ref().map(Store::load_or_default::<Saved>) {
            Some(Ok(s)) => s,
            Some(Err(e)) => {
                tracing::warn!("e-ink frames unreadable, starting over: {e}");
                Saved::default()
            }
            None => Saved::default(),
        };
        let me = Arc::new(Self {
            store,
            photo_dir: config_dir.map(|d| d.join(PHOTO_DIR)),
            saved: Mutex::new(saved),
            in_memory: Mutex::new(HashMap::new()),
            shown: Mutex::new(HashMap::new()),
            runewatt,
            feed: OnceLock::new(),
        });
        let added: Vec<Frame> = me.saved.lock().frames.iter().filter(|f| f.added).cloned().collect();
        for f in &added {
            me.publish(f);
        }
        me.register_services();
        me
    }

    fn save(&self, saved: &Saved) {
        if let Some(store) = &self.store
            && let Err(e) = store.save(saved)
        {
            tracing::warn!("couldn't save e-ink frames: {e}");
        }
    }

    /// Where frames that show a picture source get its pictures.
    pub fn set_feed(&self, feed: Weak<dyn PictureFeed>) {
        let _ = self.feed.set(feed);
    }

    fn feed(&self) -> Option<Arc<dyn PictureFeed>> {
        self.feed.get()?.upgrade()
    }

    /// The frames' own photos, by id, oldest first (the `eink` picture source).
    pub fn photos(&self) -> Vec<Photo> {
        self.saved.lock().photos.clone()
    }

    /// The names of the frames showing picture source `source`.
    pub fn using_source(&self, source: &str) -> Vec<String> {
        self.saved
            .lock()
            .frames
            .iter()
            .filter(|f| f.source.as_deref() == Some(source))
            .map(|f| f.name.clone())
            .collect()
    }

    /// Frames showing picture source `source` go back to their own photos (it was removed).
    pub fn forget_source(&self, source: &str) {
        let mut saved = self.saved.lock();
        let mut changed = false;
        for f in saved.frames.iter_mut().filter(|f| f.source.as_deref() == Some(source)) {
            f.source = None;
            changed = true;
        }
        if changed {
            self.save(&saved);
        }
    }

    // ---- photos ----

    fn photo_path(&self, id: &str) -> Option<PathBuf> {
        self.photo_dir.as_ref().map(|d| d.join(format!("{id}.jpg")))
    }

    /// Keep an uploaded photo (blocking: decodes and re-encodes it).
    pub fn add_photo(&self, name: &str, bytes: &[u8]) -> Result<Photo, WsError> {
        if self.saved.lock().photos.len() >= MAX_PHOTOS {
            return Err(invalid(format!("frames keep at most {MAX_PHOTOS} photos")));
        }
        let img = render::load_photo(bytes).map_err(|e| invalid(e.to_string()))?;
        let jpeg = render::encode_jpeg(&img, 90);
        let id = random_hex(8);
        match self.photo_path(&id) {
            Some(path) => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| WsError::new("unknown_error", e.to_string()))?;
                }
                std::fs::write(&path, &jpeg).map_err(|e| WsError::new("unknown_error", e.to_string()))?;
            }
            None => {
                self.in_memory.lock().insert(id.clone(), Arc::new(jpeg));
            }
        }
        let name: String = name.trim().chars().take(MAX_NAME).collect();
        let photo = Photo {
            id,
            name: if name.is_empty() { "Photo".into() } else { name },
            width: img.width(),
            height: img.height(),
            added: Utc::now(),
        };
        let mut saved = self.saved.lock();
        saved.photos.push(photo.clone());
        self.save(&saved);
        Ok(photo)
    }

    pub fn remove_photo(&self, id: &str) -> Result<(), WsError> {
        let mut saved = self.saved.lock();
        let before = saved.photos.len();
        saved.photos.retain(|p| p.id != id);
        if saved.photos.len() == before {
            return Err(WsError::new("not_found", "no such photo"));
        }
        self.save(&saved);
        drop(saved);
        if let Some(path) = self.photo_path(id) {
            let _ = std::fs::remove_file(path);
        }
        self.in_memory.lock().remove(id);
        Ok(())
    }

    /// A kept photo's JPEG.
    pub fn photo_bytes(&self, id: &str) -> Option<Arc<Vec<u8>>> {
        if !self.saved.lock().photos.iter().any(|p| p.id == id) {
            return None;
        }
        match self.photo_path(id) {
            Some(path) => std::fs::read(path).ok().map(Arc::new),
            None => self.in_memory.lock().get(id).cloned(),
        }
    }

    // ---- frames ----

    pub fn list(&self) -> Value {
        let saved = self.saved.lock();
        let shown = self.shown.lock();
        json!({
            "frames": saved.frames.iter().map(|f| f.view(shown.get(&f.id))).collect::<Vec<_>>(),
            "photos": saved.photos,
        })
    }

    fn new_frame(kind: Kind, name: String, width: u32, height: u32, palette: Palette) -> Frame {
        Frame {
            id: random_hex(6),
            kind,
            name,
            added: kind == Kind::Link,
            mac: None,
            ap: None,
            code: trmnl::friendly_id(rand::random()),
            key: random_hex(16),
            token: random_hex(16),
            model: None,
            firmware: None,
            width,
            height,
            palette: palette.as_str().into(),
            fit: Fit::Cover.as_str().into(),
            refresh_minutes: DEFAULT_REFRESH_MINUTES,
            shuffle: false,
            show: Show::Photos,
            source: None,
            entities: Vec::new(),
            position: 0,
            seen: None,
            battery_voltage: None,
            rssi: None,
            created: Utc::now(),
        }
    }

    /// A frame that fetches its picture from a link.
    pub fn add_link(&self, name: &str, width: u32, height: u32, palette: &str) -> Result<Value, WsError> {
        let name = clean_name(name)?;
        let palette = Palette::parse(palette).ok_or_else(|| invalid("unknown palette"))?;
        if !(16..=render::MAX_PANEL).contains(&width) || !(16..=render::MAX_PANEL).contains(&height) {
            return Err(invalid(format!("width and height are 16 to {} pixels", render::MAX_PANEL)));
        }
        let mut saved = self.saved.lock();
        if saved.frames.iter().filter(|f| f.added).count() >= MAX_FRAMES {
            return Err(invalid(format!("at most {MAX_FRAMES} frames")));
        }
        let frame = Self::new_frame(Kind::Link, name, width, height, palette);
        let view = frame.view(None);
        saved.frames.push(frame.clone());
        self.save(&saved);
        drop(saved);
        self.publish(&frame);
        Ok(view)
    }

    /// Add a waiting TRMNL frame by its code. One already added with the same MAC address (set
    /// up again after a reset) is replaced, keeping its name and settings.
    pub fn add_waiting(&self, code: &str, name: Option<&str>) -> Result<Value, WsError> {
        let code = code.trim().to_ascii_uppercase();
        let mut saved = self.saved.lock();
        if saved.frames.iter().filter(|f| f.added).count() >= MAX_FRAMES {
            return Err(invalid(format!("at most {MAX_FRAMES} frames")));
        }
        let i = saved
            .frames
            .iter()
            .position(|f| !f.added && f.code == code)
            .ok_or_else(|| WsError::new("not_found", "no frame is showing that code"))?;
        let mut frame = saved.frames.remove(i);
        let old =
            frame.mac.as_ref().and_then(|m| saved.frames.iter().position(|f| f.added && f.mac.as_ref() == Some(m)));
        if let Some(j) = old {
            let prev = saved.frames.remove(j);
            frame.name = prev.name;
            frame.palette = prev.palette;
            frame.fit = prev.fit;
            frame.refresh_minutes = prev.refresh_minutes;
            frame.shuffle = prev.shuffle;
            frame.source = prev.source;
            frame.position = prev.position;
            frame.id = prev.id;
        }
        if let Some(n) = name {
            frame.name = clean_name(n)?;
        }
        frame.added = true;
        let view = frame.view(None);
        saved.frames.push(frame.clone());
        self.save(&saved);
        drop(saved);
        self.publish(&frame);
        Ok(view)
    }

    pub fn update(&self, id: &str, c: Changes) -> Result<Value, WsError> {
        // Asked before the frames are locked: the e-ink photos source reads them.
        let source = match c.source.as_deref().map(str::trim) {
            None => None,
            Some("") => Some(None),
            Some(s) => match self.feed().and_then(|f| f.picture_ids(s)) {
                Some(_) => Some(Some(s.to_owned())),
                None => return Err(invalid("no such picture source")),
            },
        };
        let mut saved = self.saved.lock();
        let f =
            saved.frames.iter_mut().find(|f| f.id == id).ok_or_else(|| WsError::new("not_found", "no such frame"))?;
        let mut next = f.clone();
        if let Some(n) = c.name {
            next.name = clean_name(&n)?;
        }
        if let Some(p) = c.palette {
            if next.kind == Kind::Oepl {
                return Err(invalid("an OpenEPaperLink tag's access point fits pictures to its inks"));
            }
            next.palette = Palette::parse(&p).ok_or_else(|| invalid("unknown palette"))?.as_str().into();
        }
        if let Some(x) = c.fit {
            next.fit = Fit::parse(&x).ok_or_else(|| invalid("fit is cover or contain"))?.as_str().into();
        }
        if let Some(m) = c.refresh_minutes {
            if !(1..=24 * 60).contains(&m) {
                return Err(invalid("refresh is 1 minute to 24 hours"));
            }
            next.refresh_minutes = m;
        }
        if let Some(s) = c.shuffle {
            next.shuffle = s;
        }
        if let Some(s) = c.show {
            next.show = s;
        }
        if let Some(s) = source {
            next.source = s;
        }
        if let Some(list) = c.entities {
            if list.len() > MAX_BOARD_ENTITIES {
                return Err(invalid(format!("a dashboard shows at most {MAX_BOARD_ENTITIES} entities")));
            }
            let mut seen = std::collections::HashSet::new();
            next.entities = Vec::new();
            for e in list {
                let id = EntityId::new(e.trim()).map_err(|_| invalid(format!("{e} isn't an entity id")))?;
                if seen.insert(id.as_str().to_owned()) {
                    next.entities.push(id.as_str().to_owned());
                }
            }
        }
        for (v, dim) in [(c.width, &mut next.width), (c.height, &mut next.height)] {
            if let Some(v) = v {
                if next.kind != Kind::Link {
                    return Err(invalid("this frame reports its own size"));
                }
                if !(16..=render::MAX_PANEL).contains(&v) {
                    return Err(invalid(format!("width and height are 16 to {} pixels", render::MAX_PANEL)));
                }
                *dim = v;
            }
        }
        *f = next.clone();
        self.save(&saved);
        drop(saved);
        // Draw it again next time.
        self.shown.lock().remove(id);
        self.publish(&next);
        Ok(next.view(None))
    }

    pub fn remove(&self, id: &str) -> Result<(), WsError> {
        let mut saved = self.saved.lock();
        let before = saved.frames.len();
        saved.frames.retain(|f| f.id != id);
        if saved.frames.len() == before {
            return Err(WsError::new("not_found", "no such frame"));
        }
        self.save(&saved);
        drop(saved);
        self.shown.lock().remove(id);
        self.unpublish(id);
        Ok(())
    }

    /// Move a frame on to its next photo now (it shows on its next wake).
    pub fn next(&self, id: &str) -> Result<(), WsError> {
        let mut saved = self.saved.lock();
        let f =
            saved.frames.iter_mut().find(|f| f.id == id).ok_or_else(|| WsError::new("not_found", "no such frame"))?;
        f.position = f.position.wrapping_add(1);
        self.save(&saved);
        drop(saved);
        self.shown.lock().remove(id);
        Ok(())
    }

    // ---- drawing ----

    fn footer(frame: &Frame) -> String {
        if frame.added { frame.name.clone() } else { String::new() }
    }

    /// What `frame` should show now; `advance` moves it to its next photo first.
    fn draw(&self, frame_id: &str, advance: bool) -> Option<Shown> {
        // A frame set to a picture source shows its pictures; one that's gone, the frames' own
        // photos. Asked before the frames are locked: the e-ink photos source reads them.
        let source = self.saved.lock().frames.iter().find(|f| f.id == frame_id)?.source.clone();
        let feed = source.as_ref().and_then(|_| self.feed());
        let fed = source.as_deref().zip(feed.as_ref()).and_then(|(s, f)| f.picture_ids(s).map(|ids| (s, ids)));
        let (frame, photo) = {
            let mut saved = self.saved.lock();
            let ids: Vec<String> = match &fed {
                Some((_, ids)) => ids.clone(),
                None => saved.photos.iter().map(|p| p.id.clone()).collect(),
            };
            let count = ids.len() as u64;
            let f = saved.frames.iter_mut().find(|f| f.id == frame_id)?;
            if advance && f.added && count > 0 {
                f.position = if f.shuffle && count > 1 {
                    // Anything but the one showing.
                    let now = f.position % count;
                    (now + 1 + rand::random::<u64>() % (count - 1)) % count
                } else {
                    f.position.wrapping_add(1)
                };
            }
            let frame = f.clone();
            let photo = (count > 0).then(|| ids[(frame.position % count) as usize].clone());
            (frame, photo)
        };
        let palette = frame.palette();
        let (w, h) = (frame.width.clamp(16, render::MAX_PANEL), frame.height.clamp(16, render::MAX_PANEL));
        let mut fingerprint = std::collections::hash_map::DefaultHasher::new();
        (w, h, &frame.palette, &frame.fit, frame.added, &frame.code, frame.show, &frame.name).hash(&mut fingerprint);
        let board = (frame.added && frame.show == Show::Dashboard).then(|| self.board(&frame));
        match &board {
            Some(b) => b.hash(&mut fingerprint),
            None => (fed.as_ref().map(|(s, _)| *s), &photo).hash(&mut fingerprint),
        }
        let print = fingerprint.finish();
        // Nothing it shows changed since it was last drawn: that picture stands. Frames ask
        // without signing in, so asking again mustn't cost a drawing each time.
        let kept = self.shown.lock().get(&frame.id).filter(|s| s.print == print).map(|s| s.image.clone());
        let image = match kept {
            Some(image) => image,
            None => Arc::new(if !frame.added {
                let body = format!(
                    "Open Runewatt, go to Settings › E-ink frames, and add the frame showing code {}.",
                    frame.code
                );
                render::gray_screen(&text::message(w, h, &format!("Code {}", frame.code), &body, ""), palette)
            } else if let Some(board) = &board {
                match board {
                    Some(b) => render::gray_screen(&runewatt_eink::board::dashboard(w, h, b), palette),
                    None => render::gray_screen(
                        &text::message(
                            w,
                            h,
                            "Nothing to show yet",
                            "Choose what this frame's dashboard shows in Runewatt, under Settings › E-ink frames.",
                            &Self::footer(&frame),
                        ),
                        palette,
                    ),
                }
            } else if let Some(photo) = &photo {
                let bytes = match (&fed, &feed) {
                    (Some((s, _)), Some(f)) => f.picture(s, photo, render::KEEP_LONG_EDGE).map(Arc::new),
                    _ => self.photo_bytes(photo),
                };
                match bytes.map(|b| render::decode_kept(&b)) {
                    Some(Ok(img)) => {
                        let mut e = render::photo_screen(&img, w, h, frame.fit(), palette);
                        // TRMNL frames download at most 90 KB.
                        if frame.kind == Kind::Trmnl
                            && e.bytes.len() > trmnl::MAX_IMAGE_BYTES
                            && palette != Palette::Mono
                        {
                            e = render::photo_screen(&img, w, h, frame.fit(), Palette::Mono);
                        }
                        e
                    }
                    _ => render::gray_screen(
                        &text::message(
                            w,
                            h,
                            "Photo missing",
                            "This photo couldn't be read. Remove it in Settings › E-ink frames.",
                            &Self::footer(&frame),
                        ),
                        palette,
                    ),
                }
            } else {
                render::gray_screen(
                    &text::message(
                        w,
                        h,
                        "No photos yet",
                        "Add photos in Runewatt under Settings › E-ink frames, and this frame will show them.",
                        &Self::footer(&frame),
                    ),
                    palette,
                )
            }),
        };
        let shown = Shown { filename: trmnl::filename(print, image.ext), image, at: std::time::Instant::now(), print };
        self.shown.lock().insert(frame.id.clone(), shown.clone());
        if advance {
            let saved = self.saved.lock();
            self.save(&saved);
        }
        Some(shown)
    }

    /// What `frame`'s dashboard shows now; `None` when it has nothing to show.
    fn board(&self, frame: &Frame) -> Option<runewatt_eink::board::Board> {
        let rw = self.runewatt.as_ref()?;
        let states: Vec<_> =
            frame.entities.iter().filter_map(|e| EntityId::new(e).ok()).filter_map(|id| rw.states.get(&id)).collect();
        if states.is_empty() {
            return None;
        }
        let clock = {
            let c = rw.config.read();
            board::Clock { tz: c.time_zone.parse().unwrap_or(chrono_tz::UTC), us: c.unit_system == "us_customary" }
        };
        Some(board::build(&states, clock, Utc::now(), &frame.name))
    }

    /// The picture at `/api/eink/<token>/<file>`.
    fn picture(&self, token: &str, file: &str) -> Option<Arc<Encoded>> {
        let latest = file == "latest" || file.starts_with("latest.");
        let (id, kind, refresh, fetched) = {
            let mut saved = self.saved.lock();
            let f = saved.frames.iter_mut().find(|f| f.token == token)?;
            let fetched = (f.kind == Kind::Link && f.added && latest).then(|| {
                f.seen = Some(Utc::now());
                f.clone()
            });
            (f.id.clone(), f.kind, f.refresh_minutes, fetched)
        };
        if let Some(f) = fetched {
            self.publish_seen(&f);
        }
        let current = self.shown.lock().get(&id).cloned();
        if latest {
            // A link frame moves on once its refresh time has passed.
            let due = current.as_ref().is_none_or(|s| s.at.elapsed().as_secs() >= u64::from(refresh) * 60);
            let shown = if due { self.draw(&id, kind == Kind::Link && current.is_some())? } else { current? };
            return Some(shown.image);
        }
        current.filter(|s| s.filename == file).map(|s| s.image)
    }

    // ---- the TRMNL protocol ----

    fn remember(f: &mut Frame, r: &trmnl::Report) {
        f.seen = Some(Utc::now());
        if r.model.is_some() {
            f.model.clone_from(&r.model);
        }
        if r.firmware.is_some() {
            f.firmware.clone_from(&r.firmware);
        }
        if let (Some(w), Some(h)) = (r.width, r.height) {
            (f.width, f.height) = (w.clamp(16, render::MAX_PANEL), h.clamp(16, render::MAX_PANEL));
        }
        if r.battery_voltage.is_some() {
            f.battery_voltage = r.battery_voltage;
        }
        if r.rssi.is_some() {
            f.rssi = r.rssi;
        }
    }

    /// A frame waiting to be added, made from what it reported.
    fn waiting(saved: &mut Saved, r: &trmnl::Report, key: Option<String>) -> Frame {
        // Keep the newest few: anyone on the network can ask.
        let waiting: Vec<usize> = saved.frames.iter().enumerate().filter(|(_, f)| !f.added).map(|(i, _)| i).collect();
        if waiting.len() >= MAX_WAITING {
            saved.frames.remove(waiting[0]);
        }
        if let Some(mac) = &r.mac {
            saved.frames.retain(|f| f.added || f.mac.as_ref() != Some(mac));
        }
        let mut f = Self::new_frame(Kind::Trmnl, "E-ink frame".into(), 800, 480, Palette::Mono);
        f.mac.clone_from(&r.mac);
        if let Some(k) = key {
            f.key = k;
        }
        Self::remember(&mut f, r);
        saved.frames.push(f.clone());
        f
    }

    /// `GET /api/setup`.
    pub fn setup(&self, r: &trmnl::Report, base: &str) -> Value {
        if r.mac.is_none() {
            return json!({"status": 404, "message": "No MAC address in ID"});
        }
        let frame = {
            let mut saved = self.saved.lock();
            let f = Self::waiting(&mut saved, r, None);
            self.save(&saved);
            f
        };
        let Some(shown) = self.draw(&frame.id, false) else {
            return json!({"status": 500, "message": "Couldn't draw the pairing screen"});
        };
        json!({
            "status": 200,
            "api_key": frame.key,
            "friendly_id": frame.code,
            "image_url": format!("{base}/api/eink/{}/{}", frame.token, shown.filename),
            "filename": shown.filename,
            "message": format!("Add this frame in Runewatt: code {}", frame.code),
        })
    }

    /// Whether a TRMNL frame holds `key` (one it was given, or one it kept through a reset).
    fn knows(&self, key: Option<&str>) -> bool {
        key.is_some_and(|k| self.saved.lock().frames.iter().any(|f| f.kind == Kind::Trmnl && f.key == k))
    }

    /// `GET /api/display`.
    pub fn display(&self, r: &trmnl::Report, base: &str) -> Value {
        let (id, token, added, refresh) = {
            let mut saved = self.saved.lock();
            let found = r
                .access_token
                .as_ref()
                .and_then(|k| saved.frames.iter_mut().find(|f| f.kind == Kind::Trmnl && &f.key == k));
            let f = match found {
                Some(f) => {
                    Self::remember(f, r);
                    let f = f.clone();
                    if f.added {
                        self.publish(&f);
                    }
                    f
                }
                // Removed, or set up with another server: wait to be added again, keeping the
                // key it has (it only asks for a new one after a reset).
                None => Self::waiting(&mut saved, r, r.access_token.clone()),
            };
            if !f.added {
                self.save(&saved);
            }
            (f.id, f.token, f.added, f.refresh_minutes)
        };
        let Some(shown) = self.draw(&id, added) else {
            return json!({"status": 500, "message": "Couldn't draw the screen", "refresh_rate": WAITING_REFRESH});
        };
        json!({
            "status": 0,
            "image_url": format!("{base}/api/eink/{token}/{}", shown.filename),
            "filename": shown.filename,
            "refresh_rate": if added { refresh * 60 } else { WAITING_REFRESH },
            "reset_firmware": false,
            "update_firmware": false,
            "firmware_url": Value::Null,
            "special_function": "sleep",
        })
    }

    /// `POST /api/log`: what a frame says went wrong goes to Runewatt's log.
    pub fn log(&self, r: &trmnl::Report, body: &Value) {
        let known = {
            let saved = self.saved.lock();
            r.access_token.as_ref().and_then(|k| saved.frames.iter().find(|f| &f.key == k).map(|f| f.name.clone()))
        };
        let Some(name) = known else { return };
        let logs = body.get("logs").or_else(|| body.get("log").and_then(|l| l.get("logs_array")));
        for entry in logs.and_then(Value::as_array).into_iter().flatten().take(20) {
            let msg = entry.get("message").or_else(|| entry.get("log_message")).and_then(Value::as_str).unwrap_or("");
            let msg: String = msg.chars().take(300).collect();
            if !msg.is_empty() {
                tracing::info!(frame = %name, "e-ink frame says: {msg}");
            }
        }
    }
}

// ---- entities: a device per added frame, with its battery, signal and last check-in ----

/// A frame's sensors: unique id suffix, name, device class, unit.
const SENSORS: [(&str, &str, &str, Option<&str>); 3] = [
    ("battery", "Battery", "battery", Some("%")),
    ("signal", "Signal strength", "signal_strength", Some("dBm")),
    ("last_seen", "Last seen", "timestamp", None),
];

impl Frames {
    fn device_info(f: &Frame) -> DeviceInfo {
        DeviceInfo {
            identifiers: vec![(DOMAIN.into(), f.id.clone())],
            name: Some(f.name.clone()),
            manufacturer: Some(
                match f.kind {
                    Kind::Trmnl => "TRMNL",
                    Kind::Oepl => "OpenEPaperLink",
                    Kind::Link => "E-ink frame",
                }
                .into(),
            ),
            model: f.model.clone().or_else(|| Some(format!("{}×{}", f.width, f.height))),
            sw_version: f.firmware.clone(),
            ..Default::default()
        }
    }

    /// The sensors a frame has: link frames only report when they fetch.
    fn sensors(f: &Frame) -> &'static [(&'static str, &'static str, &'static str, Option<&'static str>)] {
        if f.kind == Kind::Link { &SENSORS[2..] } else { &SENSORS }
    }

    fn sensor_value(f: &Frame, key: &str) -> (String, serde_json::Map<String, Value>) {
        let mut extra = serde_json::Map::new();
        let state = match key {
            "battery" => {
                if let Some(v) = f.battery_voltage.filter(|v| *v > 0.5) {
                    extra.insert("voltage".into(), json!((f64::from(v) * 100.0).round() / 100.0));
                }
                f.battery().map(|p| p.to_string())
            }
            "signal" => f.rssi.map(|r| r.to_string()),
            _ => f.seen.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        };
        (state.unwrap_or_else(|| "unknown".into()), extra)
    }

    fn set_sensor(rw: &Runewatt, f: &Frame, device: &str, s: &(&str, &str, &str, Option<&str>)) {
        let (key, label, class, unit) = *s;
        let name = format!("{} {label}", f.name);
        let reg = EntityRegistration {
            domain: "sensor".into(),
            platform: DOMAIN.into(),
            unique_id: format!("{}_{key}", f.id),
            suggested_object_id: Some(slugify(&name)),
            original_name: Some(name.clone()),
            original_device_class: Some(class.into()),
            device_id: Some(device.to_owned()),
            entity_category: Some("diagnostic".into()),
            unit_of_measurement: unit.map(Into::into),
            ..Default::default()
        };
        let id = match rw.register_entity(reg) {
            Ok(e) => e.entity_id,
            Err(e) => {
                tracing::warn!(frame = %f.name, "couldn't add a frame sensor: {e}");
                return;
            }
        };
        let (state, mut attrs) = Self::sensor_value(f, key);
        attrs.insert("friendly_name".into(), json!(name));
        attrs.insert("device_class".into(), json!(class));
        if let Some(u) = unit {
            attrs.insert("unit_of_measurement".into(), json!(u));
            attrs.insert("state_class".into(), json!("measurement"));
        }
        if let Err(e) = rw.states.set(id.clone(), state, attrs, SetStateOptions::default()) {
            tracing::debug!(entity = %id, "couldn't set a frame sensor: {e}");
        }
    }

    /// The frame's device and sensors, made or brought up to date.
    fn publish(&self, f: &Frame) {
        let Some(rw) = &self.runewatt else { return };
        let device = match rw.registries.devices.get_or_create(Self::device_info(f)) {
            Ok(d) => d.id,
            Err(e) => {
                tracing::warn!(frame = %f.name, "couldn't add the frame as a device: {e}");
                return;
            }
        };
        for s in Self::sensors(f) {
            Self::set_sensor(rw, f, &device, s);
        }
    }

    /// Just the last-seen sensor (a link frame fetching its picture).
    fn publish_seen(&self, f: &Frame) {
        let Some(rw) = &self.runewatt else { return };
        if let Some(d) = rw.registries.devices.find(&Self::device_info(f)) {
            Self::set_sensor(rw, f, &d.id, &SENSORS[2]);
        }
    }

    fn unpublish(&self, frame_id: &str) {
        let Some(rw) = &self.runewatt else { return };
        let info = DeviceInfo { identifiers: vec![(DOMAIN.into(), frame_id.to_owned())], ..Default::default() };
        let Some(dev) = rw.registries.devices.find(&info) else { return };
        let gone: Vec<EntityId> = rw
            .registries
            .entities
            .entities_for_device(&dev.id)
            .into_iter()
            .filter(|e| e.platform == DOMAIN)
            .map(|e| e.entity_id)
            .collect();
        let _ = rw.registries.devices.remove(&dev.id);
        for id in gone {
            let _ = rw.registries.entities.remove(&id);
            rw.states.remove(&id, None);
        }
    }

    /// The frames a service call names, by `device_id` or by one of their sensors' `entity_id`.
    fn frames_for(&self, call: &ServiceCall) -> Result<Vec<String>, ServiceError> {
        let Some(rw) = &self.runewatt else { return Ok(Vec::new()) };
        let list = |key: &str| -> Vec<String> {
            match call.data.get(key) {
                Some(Value::String(s)) => vec![s.clone()],
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                _ => Vec::new(),
            }
        };
        let mut devices = list("device_id");
        for e in list("entity_id") {
            let entry = e.parse::<EntityId>().ok().and_then(|id| rw.registries.entities.get(&id));
            match entry.filter(|x| x.platform == DOMAIN).and_then(|x| x.device_id) {
                Some(d) => devices.push(d),
                None => return Err(ServiceError::Validation(format!("{e} isn't an e-ink frame's sensor"))),
            }
        }
        if devices.is_empty() {
            return Err(ServiceError::Validation("name a frame by device_id or entity_id".into()));
        }
        let mut ids = Vec::new();
        for d in devices {
            let frame = rw
                .registries
                .devices
                .get(&d)
                .and_then(|dev| dev.identifiers.iter().find(|(p, _)| p == DOMAIN).map(|(_, id)| id.clone()));
            match frame {
                Some(id) if !ids.contains(&id) => ids.push(id),
                Some(_) => {}
                None => return Err(ServiceError::Validation(format!("device {d} isn't an e-ink frame"))),
            }
        }
        Ok(ids)
    }

    fn register_services(self: &Arc<Self>) {
        let Some(rw) = &self.runewatt else { return };
        let desc = ServiceDescription {
            name: Some("Next photo".into()),
            description: Some("Move e-ink frames on to their next photo. A TRMNL frame shows it when it next wakes; a frame that fetches a link, on its next fetch.".into()),
            fields: json!({
                "device_id": {"selector": {"device": {"integration": DOMAIN, "multiple": true}}, "description": "The frames"},
                "entity_id": {"selector": {"entity": {"integration": DOMAIN, "multiple": true}}, "description": "Or any of the frames' sensors"},
            })
            .as_object()
            .cloned()
            .unwrap_or_default(),
            ..Default::default()
        };
        let weak = Arc::downgrade(self);
        let r = rw.services.register_fn(DOMAIN, "next_photo", desc, move |call: ServiceCall| {
            let weak = weak.clone();
            async move {
                let me = weak.upgrade().ok_or_else(|| ServiceError::Failed("shutting down".into()))?;
                for id in me.frames_for(&call)? {
                    me.next(&id).map_err(|e| ServiceError::Failed(e.message))?;
                }
                Ok(None)
            }
        });
        if let Err(e) = r {
            tracing::error!("registering {DOMAIN}.next_photo: {e}");
        }
    }
}

// ---- WebSocket commands (admins) ----

pub struct FramesExt(pub Arc<Frames>);

/// Keeps OpenEPaperLink tags supplied until Runewatt stops.
pub async fn push_to_tags(frames: Arc<Frames>) {
    oepl::run(frames).await;
}

fn id_param() -> Value {
    json!({"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]})
}

impl WsExtension for FramesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new("runewatt/eink/list", Need::Admin, "E-ink frames (added and waiting) and their photos"),
            WsCommandSpec::new(
                "runewatt/eink/oepl_tags",
                Need::Admin,
                "The tags an OpenEPaperLink access point knows, with their sizes and inks",
            )
            .params(json!({"type": "object", "properties": {
                "ap": {"type": "string", "description": "The access point's address, like 192.168.1.40"},
            }, "required": ["ap"]})),
            WsCommandSpec::new(
                "runewatt/eink/add",
                Need::Admin,
                "Add a waiting TRMNL frame by the code it shows, an OpenEPaperLink tag by its access point and MAC address, or a frame that fetches its picture from a link",
            )
            .params(json!({"type": "object", "properties": {
                "code": {"type": "string", "description": "A waiting TRMNL frame's code"},
                "ap": {"type": "string", "description": "An OpenEPaperLink tag's access point"},
                "mac": {"type": "string", "description": "The OpenEPaperLink tag's MAC address"},
                "model": {"type": "string", "description": "The tag's type, as its access point names it"},
                "name": {"type": "string"},
                "width": {"type": "integer"}, "height": {"type": "integer"},
                "palette": {"type": "string", "enum": Palette::ALL.map(Palette::as_str)},
            }})),
            WsCommandSpec::new(
                "runewatt/eink/update",
                Need::Admin,
                "Change a frame's name, colors, fit, refresh time, order, or what it shows (photos, from its own or a picture source, or a dashboard of entities)",
            )
            .params(json!({"type": "object", "properties": {
                    "id": {"type": "string"}, "name": {"type": "string"},
                    "palette": {"type": "string", "enum": Palette::ALL.map(Palette::as_str)},
                    "fit": {"type": "string", "enum": ["cover", "contain"]},
                    "refresh_minutes": {"type": "integer", "minimum": 1, "maximum": 1440},
                    "shuffle": {"type": "boolean"},
                    "show": {"type": "string", "enum": ["photos", "dashboard"]},
                    "source": {"type": "string", "description": "A picture source's id to show photos from; empty for the frames' own photos"},
                    "entities": {"type": "array", "items": {"type": "string"}, "maxItems": MAX_BOARD_ENTITIES},
                    "width": {"type": "integer"}, "height": {"type": "integer"},
                }, "required": ["id"]})),
            WsCommandSpec::new(
                "runewatt/eink/remove",
                Need::Admin,
                "Remove a frame (it shows its pairing screen again)",
            )
            .params(id_param()),
            WsCommandSpec::new(
                "runewatt/eink/next",
                Need::Admin,
                "Move a frame on to its next photo (shown when it next wakes)",
            )
            .params(id_param()),
            WsCommandSpec::new("runewatt/eink/remove_photo", Need::Admin, "Remove a photo from the frames")
                .params(id_param()),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let frames = self.0.clone();
        let id = req.str("id").map(str::to_owned);
        let need_id = move || id.clone().ok_or_else(|| invalid("id is required"));
        Some(match ty {
            "runewatt/eink/list" => Box::pin(async move { Ok(frames.list()) }),
            "runewatt/eink/oepl_tags" => Box::pin(async move {
                let ap = req.str("ap").ok_or_else(|| invalid("ap is required"))?.to_owned();
                frames.oepl_tags(&ap).await
            }),
            "runewatt/eink/add" => Box::pin(async move {
                let name = req.str("name");
                if let Some(code) = req.str("code") {
                    return frames.add_waiting(code, name);
                }
                let num = |k: &str| req.msg.get(k).and_then(Value::as_u64).map_or(0, |v| v.min(100_000) as u32);
                if let (Some(ap), Some(mac)) = (req.str("ap"), req.str("mac")) {
                    return frames.add_oepl(ap, mac, name.unwrap_or(""), num("width"), num("height"), req.str("model"));
                }
                frames.add_link(name.unwrap_or(""), num("width"), num("height"), req.str("palette").unwrap_or("mono"))
            }),
            "runewatt/eink/update" => Box::pin(async move {
                let id = need_id()?;
                let mut fields = req.msg.as_object().cloned().unwrap_or_default();
                for k in ["id", "type"] {
                    fields.remove(k);
                }
                let changes: Changes =
                    serde_json::from_value(Value::Object(fields)).map_err(|e| invalid(e.to_string()))?;
                frames.update(&id, changes)
            }),
            "runewatt/eink/remove" => Box::pin(async move { frames.remove(&need_id()?).map(|()| Value::Null) }),
            "runewatt/eink/next" => Box::pin(async move { frames.next(&need_id()?).map(|()| Value::Null) }),
            "runewatt/eink/remove_photo" => {
                Box::pin(async move { frames.remove_photo(&need_id()?).map(|()| Value::Null) })
            }
            _ => return None,
        })
    }
}

// ---- REST ----

/// The address the frame used to reach us, so the picture links it gets work from where it is.
fn base_url(headers: &axum::http::HeaderMap) -> String {
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .filter(|h| !h.is_empty() && h.len() < 256 && !h.contains(['/', ' ', '@']))
        .unwrap_or("localhost");
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .filter(|p| *p == "https" || *p == "http")
        .unwrap_or("http");
    format!("{proto}://{host}")
}

fn report(headers: &axum::http::HeaderMap) -> trmnl::Report {
    trmnl::Report::from_headers(|k| headers.get(k).and_then(|v| v.to_str().ok()))
}

/// Frames ask without signing in, so what they ask is counted: per address (an IPv6 /64 counts
/// as one) and all together, a minute at a time.
struct Budget {
    per_address: u32,
    in_all: u32,
    window: std::time::Instant,
    by_address: HashMap<std::net::IpAddr, u32>,
    total: u32,
}

/// Addresses counted at once; past that, new ones wait for the next minute.
const BUDGET_ADDRESSES: usize = 4096;
const BUDGET_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

impl Budget {
    fn new(per_address: u32, in_all: u32) -> Mutex<Self> {
        Mutex::new(Budget {
            per_address,
            in_all,
            window: std::time::Instant::now(),
            by_address: HashMap::new(),
            total: 0,
        })
    }

    /// Whether one more request from `ip` fits this minute (counting it if it does).
    fn admit(&mut self, ip: std::net::IpAddr) -> bool {
        if self.window.elapsed() >= BUDGET_WINDOW {
            self.window = std::time::Instant::now();
            self.by_address.clear();
            self.total = 0;
        }
        if self.total >= self.in_all {
            return false;
        }
        let key = match ip.to_canonical() {
            std::net::IpAddr::V6(v6) => {
                let [a, b, c, d, ..] = v6.segments();
                std::net::IpAddr::V6(std::net::Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
            }
            v4 => v4,
        };
        if !self.by_address.contains_key(&key) && self.by_address.len() >= BUDGET_ADDRESSES {
            return false;
        }
        let n = self.by_address.entry(key).or_insert(0);
        if *n >= self.per_address {
            return false;
        }
        *n += 1;
        self.total += 1;
        true
    }
}

/// Requests from frames, of any kind: a frame asks once a minute at most.
fn asks() -> Mutex<Budget> {
    Budget::new(60, 1200)
}

/// Requests that make a frame wait to be added (and draw its pairing screen): a frame does that
/// once after a reset.
fn arrivals() -> Mutex<Budget> {
    Budget::new(5, 30)
}

fn client_ip(parts: &axum::http::request::Parts) -> std::net::IpAddr {
    parts
        .extensions
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), |c| c.0.ip())
}

fn too_many() -> axum::response::Response {
    use axum::response::IntoResponse;
    (
        axum::http::StatusCode::TOO_MANY_REQUESTS,
        axum::Json(json!({"status": 429, "message": "Too many requests; try again in a minute", "refresh_rate": WAITING_REFRESH})),
    )
        .into_response()
}

pub fn routes(frames: Arc<Frames>) -> Vec<RouteSpec> {
    use axum::extract::Path as UrlPath;
    use axum::http::{StatusCode, header};
    use axum::response::IntoResponse;
    use runewatt_api::Authed;

    let (f1, f2, f3, f4, f5, f6) =
        (frames.clone(), frames.clone(), frames.clone(), frames.clone(), frames.clone(), frames);
    let (asks, arrivals) = (Arc::new(asks()), Arc::new(arrivals()));
    let (asks1, asks2, asks3, arrivals1, arrivals2) = (asks.clone(), asks.clone(), asks, arrivals.clone(), arrivals);
    vec![
        RouteSpec::get(
            "/api/setup",
            "trmnl_setup",
            "eink",
            Need::Public,
            "TRMNL frames: set up (a frame waits to be added until an admin enters its code)",
            move || {
                let (f, asks, arrivals) = (f1.clone(), asks1.clone(), arrivals1.clone());
                axum::routing::get(move |parts: axum::http::request::Parts| {
                    let (f, asks, arrivals) = (f.clone(), asks.clone(), arrivals.clone());
                    async move {
                        let ip = client_ip(&parts);
                        if !asks.lock().admit(ip) || !arrivals.lock().admit(ip) {
                            return too_many();
                        }
                        let (r, base) = (report(&parts.headers), base_url(&parts.headers));
                        let v = tokio::task::spawn_blocking(move || f.setup(&r, &base)).await.unwrap_or(Value::Null);
                        axum::Json(v).into_response()
                    }
                })
            },
        )
        .describe("The TRMNL device protocol. The frame sends its MAC address in the ID header.")
        .response(json!({"type": "object"}))
        .not_for_agents(),
        RouteSpec::get(
            "/api/display",
            "trmnl_display",
            "eink",
            Need::Public,
            "TRMNL frames: what to show now, and when to ask again",
            move || {
                let (f, asks, arrivals) = (f2.clone(), asks2.clone(), arrivals2.clone());
                axum::routing::get(move |parts: axum::http::request::Parts| {
                    let (f, asks, arrivals) = (f.clone(), asks.clone(), arrivals.clone());
                    async move {
                        let ip = client_ip(&parts);
                        let r = report(&parts.headers);
                        if !asks.lock().admit(ip) || (!f.knows(r.access_token.as_deref()) && !arrivals.lock().admit(ip))
                        {
                            return too_many();
                        }
                        let base = base_url(&parts.headers);
                        let v = tokio::task::spawn_blocking(move || f.display(&r, &base)).await.unwrap_or(Value::Null);
                        axum::Json(v).into_response()
                    }
                })
            },
        )
        .describe("The TRMNL device protocol. The frame sends the key it was given as Access-Token.")
        .response(json!({"type": "object"}))
        .not_for_agents(),
        RouteSpec::post(
            "/api/log",
            "trmnl_log",
            "eink",
            Need::Public,
            "TRMNL frames: report problems (written to Runewatt's log)",
            move || {
                let (f, asks) = (f3.clone(), asks3.clone());
                axum::routing::post(move |parts: axum::http::request::Parts, body: axum::body::Bytes| {
                    let (f, asks) = (f.clone(), asks.clone());
                    async move {
                        let headers = &parts.headers;
                        if asks.lock().admit(client_ip(&parts))
                            && body.len() <= 64 << 10
                            && let Ok(v) = serde_json::from_slice::<Value>(&body)
                        {
                            f.log(&report(headers), &v);
                        }
                        StatusCode::NO_CONTENT
                    }
                })
            },
        )
        .response(json!({"type": "object"}))
        .not_for_agents(),
        RouteSpec::get(
            "/api/eink/{token}/{file}",
            "eink_picture",
            "eink",
            Need::Public,
            "An e-ink frame's picture (the token is the secret); latest is always the current one",
            move || {
                let f = f4.clone();
                axum::routing::get(move |UrlPath((token, file)): UrlPath<(String, String)>| {
                    let f = f.clone();
                    async move {
                        let found = tokio::task::spawn_blocking(move || f.picture(&token, &file)).await.ok().flatten();
                        match found {
                            Some(img) => (
                                [(header::CONTENT_TYPE, img.mime), (header::CACHE_CONTROL, "no-store")],
                                img.bytes.clone(),
                            )
                                .into_response(),
                            None => (StatusCode::NOT_FOUND, "no such picture").into_response(),
                        }
                    }
                })
            },
        )
        .path_param("token", "The frame's picture token (in its link)")
        .path_param("file", "A filename the frame was given, or latest")
        .response(json!({"type": "string", "format": "binary"}))
        .not_for_agents(),
        RouteSpec::post(
            "/api/runewatt/eink/photos",
            "eink_add_photo",
            "eink",
            Need::Admin,
            "Add a photo (JPEG, PNG or WebP, as the body) for the e-ink frames; ?name= names it",
            move || {
                let f = f5.clone();
                axum::routing::post(
                    move |Authed(_): Authed,
                          q: axum::extract::Query<HashMap<String, String>>,
                          body: axum::body::Bytes| {
                        let f = f.clone();
                        async move {
                            let name = q.get("name").cloned().unwrap_or_default();
                            let r = tokio::task::spawn_blocking(move || f.add_photo(&name, &body)).await;
                            match r {
                                Ok(Ok(p)) => axum::Json(json!(p)).into_response(),
                                Ok(Err(e)) => {
                                    (StatusCode::BAD_REQUEST, axum::Json(json!({"message": e.message}))).into_response()
                                }
                                Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
                            }
                        }
                    },
                )
                .layer(axum::extract::DefaultBodyLimit::max(render::MAX_UPLOAD_BYTES))
            },
        )
        .query("name", false, "What to call it", json!({"type": "string"}))
        .response(json!({"type": "object"}))
        .not_for_agents(),
        RouteSpec::get(
            "/api/runewatt/eink/photos/{id}",
            "eink_photo",
            "eink",
            Need::Admin,
            "A photo kept for the e-ink frames (JPEG)",
            move || {
                let f = f6.clone();
                axum::routing::get(move |Authed(_): Authed, UrlPath(id): UrlPath<String>| {
                    let f = f.clone();
                    async move {
                        match tokio::task::spawn_blocking(move || f.photo_bytes(&id)).await.ok().flatten() {
                            Some(b) => (
                                [
                                    (header::CONTENT_TYPE, "image/jpeg"),
                                    (header::CACHE_CONTROL, "private, max-age=86400"),
                                ],
                                b.to_vec(),
                            )
                                .into_response(),
                            None => (StatusCode::NOT_FOUND, "no such photo").into_response(),
                        }
                    }
                })
            },
        )
        .path_param("id", "From runewatt/eink/list")
        .response(json!({"type": "string", "format": "binary"}))
        .not_for_agents(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(mac: &str, key: Option<&str>) -> trmnl::Report {
        trmnl::Report {
            mac: trmnl::normalize_mac(mac),
            access_token: key.map(str::to_owned),
            model: Some("og".into()),
            width: Some(800),
            height: Some(480),
            battery_voltage: Some(3.9),
            ..Default::default()
        }
    }

    fn photo_bytes() -> Vec<u8> {
        let img = image::RgbImage::from_fn(640, 480, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 90]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn a_trmnl_frame_pairs_then_shows_photos() {
        let tmp = tempfile::tempdir().unwrap();
        let frames = Frames::load(Some(tmp.path()), None);
        let base = "http://rw.local:8123";
        let s = frames.setup(&report("aa:bb:cc:dd:ee:01", None), base);
        assert_eq!(s["status"], 200);
        let key = s["api_key"].as_str().unwrap().to_owned();
        let code = s["friendly_id"].as_str().unwrap().to_owned();
        let url = s["image_url"].as_str().unwrap();
        assert!(url.starts_with("http://rw.local:8123/api/eink/"), "{url}");

        // Waiting: the pairing screen, asked for again soon.
        let d = frames.display(&report("aa:bb:cc:dd:ee:01", Some(&key)), base);
        assert_eq!(d["status"], 0);
        assert_eq!(d["refresh_rate"], WAITING_REFRESH);
        assert_eq!(d["reset_firmware"], false);
        let token_file: Vec<&str> = d["image_url"].as_str().unwrap().rsplitn(3, '/').collect();
        let pairing = frames.picture(token_file[1], token_file[0]).expect("pairing screen");
        assert_eq!(pairing.mime, "image/png");

        // Added, with no photos: a "no photos" screen at the frame's refresh time.
        let added = frames.add_waiting(&code.to_lowercase(), Some("Hall")).unwrap();
        assert_eq!(added["name"], "Hall");
        let d = frames.display(&report("aa:bb:cc:dd:ee:01", Some(&key)), base);
        assert_eq!(d["refresh_rate"], DEFAULT_REFRESH_MINUTES * 60);
        let empty = d["filename"].as_str().unwrap().to_owned();

        // Photos: each wake shows the next one, under a new filename.
        frames.add_photo("one", &photo_bytes()).unwrap();
        frames.add_photo("two", &photo_bytes()).unwrap();
        let a = frames.display(&report("aa:bb:cc:dd:ee:01", Some(&key)), base)["filename"].as_str().unwrap().to_owned();
        let b = frames.display(&report("aa:bb:cc:dd:ee:01", Some(&key)), base)["filename"].as_str().unwrap().to_owned();
        assert!(a != empty && a != b && a.len() <= trmnl::MAX_FILENAME);
        let parts: Vec<String> = frames.display(&report("aa:bb:cc:dd:ee:01", Some(&key)), base)["image_url"]
            .as_str()
            .unwrap()
            .rsplitn(3, '/')
            .map(str::to_owned)
            .collect();
        let pic = frames.picture(&parts[1], &parts[0]).unwrap();
        assert!(pic.bytes.len() <= trmnl::MAX_IMAGE_BYTES);
        assert!(frames.picture(&parts[1], "rw-nope.png").is_none());
        assert!(frames.picture("wrong", &parts[0]).is_none());

        // Kept across restarts; the battery is reported.
        let again = Frames::load(Some(tmp.path()), None);
        let list = again.list();
        assert_eq!(list["photos"].as_array().unwrap().len(), 2);
        let f = &list["frames"][0];
        assert_eq!((f["added"].as_bool(), f["battery"].as_u64()), (Some(true), Some(70)));
        assert!(f.get("key").is_none() && f.get("token").is_none(), "no secrets: {f}");
    }

    #[test]
    fn removed_or_unknown_frames_wait_and_are_never_reset() {
        let frames = Frames::load(None, None);
        let d = frames.display(&report("aa:bb:cc:dd:ee:02", Some("someone-elses-key")), "http://x");
        assert_eq!((d["status"].as_i64(), d["reset_firmware"].as_bool()), (Some(0), Some(false)));
        let code = frames.list()["frames"][0]["code"].as_str().unwrap().to_owned();
        let f = frames.add_waiting(&code, None).unwrap();
        // It keeps the key it had.
        let d = frames.display(&report("aa:bb:cc:dd:ee:02", Some("someone-elses-key")), "http://x");
        assert_eq!(d["refresh_rate"], DEFAULT_REFRESH_MINUTES * 60);
        frames.remove(f["id"].as_str().unwrap()).unwrap();
        let d = frames.display(&report("aa:bb:cc:dd:ee:02", Some("someone-elses-key")), "http://x");
        assert_eq!(d["refresh_rate"], WAITING_REFRESH);
        // Only a few wait at once.
        for i in 0..20 {
            frames.setup(&report(&format!("aa:bb:cc:dd:ff:{i:02x}"), None), "http://x");
        }
        assert_eq!(frames.list()["frames"].as_array().unwrap().len(), MAX_WAITING);
    }

    #[test]
    fn setting_up_again_keeps_the_frames_settings() {
        let frames = Frames::load(None, None);
        let s = frames.setup(&report("aa:bb:cc:dd:ee:03", None), "http://x");
        let f = frames.add_waiting(s["friendly_id"].as_str().unwrap(), Some("Kitchen")).unwrap();
        let id = f["id"].as_str().unwrap().to_owned();
        frames
            .update(&id, Changes { palette: Some("gray4".into()), refresh_minutes: Some(60), ..Default::default() })
            .unwrap();
        // A reset frame runs setup again and gets a new code.
        let s2 = frames.setup(&report("aa:bb:cc:dd:ee:03", None), "http://x");
        assert_ne!(s2["api_key"], s["api_key"]);
        let f2 = frames.add_waiting(s2["friendly_id"].as_str().unwrap(), None).unwrap();
        assert_eq!(
            (f2["id"].as_str(), f2["name"].as_str(), f2["palette"].as_str()),
            (Some(id.as_str()), Some("Kitchen"), Some("gray4"))
        );
        assert_eq!(frames.list()["frames"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn link_frames_and_checks() {
        let frames = Frames::load(None, None);
        let f = frames.add_link("Spectra", 1200, 1600, "spectra6").unwrap();
        let link = f["link"].as_str().unwrap();
        let token = link.split('/').nth(3).unwrap();
        frames.add_photo("p", &photo_bytes()).unwrap();
        let pic = frames.picture(token, "latest").unwrap();
        assert_eq!(pic.mime, "image/png");
        assert!(frames.add_link("", 800, 480, "mono").is_err());
        assert!(frames.add_link("x", 8, 480, "mono").is_err());
        assert!(frames.add_link("x", 800, 480, "rainbow").is_err());
        let id = f["id"].as_str().unwrap();
        assert!(frames.update(id, Changes { refresh_minutes: Some(0), ..Default::default() }).is_err());
        assert!(frames.update(id, Changes { fit: Some("stretch".into()), ..Default::default() }).is_err());
        frames.update(id, Changes { width: Some(800), ..Default::default() }).unwrap();
        assert!(frames.add_photo("junk", b"not a photo").is_err());
        let pid = frames.list()["photos"][0]["id"].as_str().unwrap().to_owned();
        assert!(frames.photo_bytes(&pid).is_some());
        frames.remove_photo(&pid).unwrap();
        assert!(frames.photo_bytes(&pid).is_none());
        assert!(frames.add_waiting("ZZZZZZ", None).is_err());
    }

    #[test]
    fn dashboard_frames_show_their_entities_and_redraw_when_they_change() {
        let rw = Runewatt::new_in_memory();
        let frames = Frames::load(None, Some(rw.clone()));
        let f = frames.add_link("Hall", 800, 480, "mono").unwrap();
        let id = f["id"].as_str().unwrap();
        let token = f["link"].as_str().unwrap().split('/').nth(3).unwrap().to_owned();
        let filename = |frames: &Frames| frames.shown.lock().get(id).unwrap().filename.clone();

        let door: EntityId = "binary_sensor.front_door".parse().unwrap();
        let attrs = json!({"device_class": "door", "friendly_name": "Front door"}).as_object().cloned().unwrap();
        rw.states.set(door.clone(), "off", attrs.clone(), SetStateOptions::default()).unwrap();

        // Asked to show a dashboard of nothing: says how to choose.
        let v = frames.update(id, Changes { show: Some(Show::Dashboard), ..Default::default() }).unwrap();
        assert_eq!(v["show"], "dashboard");
        frames.picture(&token, "latest").unwrap();
        let empty = filename(&frames);

        let bad = Changes { entities: Some(vec!["not an id".into()]), ..Default::default() };
        assert!(frames.update(id, bad).is_err());
        let too_many =
            Changes { entities: Some((0..30).map(|i| format!("sensor.s{i}")).collect()), ..Default::default() };
        assert!(frames.update(id, too_many).is_err());
        let picked = Changes {
            entities: Some(vec![door.to_string(), " sensor.missing ".into(), door.to_string()]),
            ..Default::default()
        };
        let v = frames.update(id, picked).unwrap();
        assert_eq!(v["entities"], json!(["binary_sensor.front_door", "sensor.missing"]));
        frames.picture(&token, "latest").unwrap();
        let closed = filename(&frames);
        assert_ne!(closed, empty);

        // The door opens: the next redraw is a new picture.
        rw.states.set(door, "on", attrs, SetStateOptions::default()).unwrap();
        frames.shown.lock().remove(id);
        frames.picture(&token, "latest").unwrap();
        assert_ne!(filename(&frames), closed);

        // And back to photos.
        let v = frames.update(id, Changes { show: Some(Show::Photos), ..Default::default() }).unwrap();
        assert_eq!(v["show"], "photos");
    }

    #[tokio::test]
    async fn added_frames_have_sensors_and_a_next_photo_service() {
        let rw = Runewatt::new_in_memory();
        let frames = Frames::load(None, Some(rw.clone()));
        let base = "http://rw.local:8123";
        let s = frames.setup(&report("aa:bb:cc:dd:ee:07", None), base);
        let key = s["api_key"].as_str().unwrap().to_owned();
        // Waiting frames have no device.
        assert!(rw.registries.devices.list().is_empty());
        let added = frames.add_waiting(s["friendly_id"].as_str().unwrap(), Some("Hall")).unwrap();
        let mut r = report("aa:bb:cc:dd:ee:07", Some(&key));
        r.rssi = Some(-61);
        frames.display(&r, base);

        let battery = rw.states.get(&"sensor.hall_battery".parse().unwrap()).expect("battery sensor");
        assert_eq!(battery.state, trmnl::battery_percent(3.9).to_string());
        assert_eq!(battery.attributes["unit_of_measurement"], "%");
        assert_eq!(battery.attributes["voltage"], 3.9);
        assert_eq!(rw.states.get(&"sensor.hall_signal_strength".parse().unwrap()).unwrap().state, "-61");
        let seen = rw.states.get(&"sensor.hall_last_seen".parse().unwrap()).unwrap();
        assert!(seen.state.ends_with('Z'), "{}", seen.state);

        // The service moves the frame on.
        frames.add_photo("one", &photo_bytes()).unwrap();
        frames.add_photo("two", &photo_bytes()).unwrap();
        let id = added["id"].as_str().unwrap();
        let before = frames.saved.lock().frames.iter().find(|f| f.id == id).unwrap().position;
        let data = json!({"entity_id": "sensor.hall_battery"}).as_object().cloned().unwrap();
        rw.services.call(DOMAIN, "next_photo", data, None, Default::default(), false).await.unwrap();
        let after = frames.saved.lock().frames.iter().find(|f| f.id == id).unwrap().position;
        assert_eq!(after, before.wrapping_add(1));
        let wrong = json!({"entity_id": "sensor.nope"}).as_object().cloned().unwrap();
        assert!(rw.services.call(DOMAIN, "next_photo", wrong, None, Default::default(), false).await.is_err());

        // Link frames get a last-seen sensor, set when they fetch.
        let link = frames.add_link("Desk", 800, 480, "mono").unwrap();
        assert_eq!(rw.states.get(&"sensor.desk_last_seen".parse().unwrap()).unwrap().state, "unknown");
        let token = link["link"].as_str().unwrap().split('/').nth(3).unwrap().to_owned();
        frames.picture(&token, "latest").unwrap();
        assert_ne!(rw.states.get(&"sensor.desk_last_seen".parse().unwrap()).unwrap().state, "unknown");
        assert!(rw.states.get(&"sensor.desk_battery".parse().unwrap()).is_none());

        // Removing a frame takes its device and sensors away.
        frames.remove(id).unwrap();
        assert!(rw.states.get(&"sensor.hall_battery".parse().unwrap()).is_none());
        assert_eq!(rw.registries.devices.list().len(), 1);
    }

    /// Asking again without anything changing reuses the picture drawn last time.
    #[test]
    fn an_unchanged_screen_is_not_drawn_again() {
        let frames = Frames::load(None, None);
        let s = frames.setup(&report("aa:bb:cc:dd:ee:05", None), "http://rw");
        let key = s["api_key"].as_str().unwrap().to_owned();
        let id = frames.saved.lock().frames.iter().find(|f| f.key == key).unwrap().id.clone();
        let first = frames.draw(&id, false).unwrap();
        let again = frames.draw(&id, false).unwrap();
        assert!(Arc::ptr_eq(&first.image, &again.image));
        assert_eq!(first.filename, again.filename);
        let code = frames.saved.lock().frames.iter().find(|f| f.id == id).unwrap().code.clone();
        frames.add_waiting(&code.to_lowercase(), Some("Hall")).unwrap();
        let added = frames.draw(&id, false).unwrap();
        assert!(!Arc::ptr_eq(&first.image, &added.image));
    }

    #[test]
    fn frame_requests_are_held_to_a_budget() {
        let budget = Budget::new(3, 5);
        let mut b = budget.lock();
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        for _ in 0..3 {
            assert!(b.admit(ip("192.168.1.20")));
        }
        assert!(!b.admit(ip("192.168.1.20")), "per address");
        // One /64 is one address.
        assert!(b.admit(ip("2001:db8::1")));
        assert!(b.admit(ip("2001:db8::2")));
        assert!(!b.admit(ip("192.168.1.21")), "all together");
        // A minute later it starts again.
        b.window -= BUDGET_WINDOW;
        assert!(b.admit(ip("192.168.1.20")));
        assert!(b.admit(ip("2001:db8::ffff")));
        b.by_address.extend((0..BUDGET_ADDRESSES as u32).map(|i| (std::net::IpAddr::from(i.to_be_bytes()), 0)));
        assert!(!b.admit(ip("10.1.1.1")), "too many addresses at once");
        assert!(b.admit(ip("192.168.1.20")), "addresses already counted go on");
    }

    /// A picture source's pictures, for the frame test below.
    struct Feed(std::sync::atomic::AtomicUsize);

    impl PictureFeed for Feed {
        fn picture_ids(&self, source: &str) -> Option<Vec<String>> {
            (source == "garden").then(|| vec!["a1".to_owned(), "b2".to_owned()])
        }

        fn picture(&self, source: &str, item: &str, _long_edge: u32) -> Option<Vec<u8>> {
            assert_eq!(source, "garden");
            assert!(item == "a1" || item == "b2");
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let img = render::decode_kept(&photo_bytes()).unwrap();
            Some(render::encode_jpeg(&img, 80))
        }
    }

    #[test]
    fn a_frame_can_show_a_picture_source() {
        let frames = Frames::load(None, None);
        let feed = Arc::new(Feed(Default::default()));
        let dyn_feed: Arc<dyn PictureFeed> = feed.clone();
        frames.set_feed(Arc::downgrade(&dyn_feed));
        let s = frames.setup(&report("aa:bb:cc:dd:ee:09", None), "http://x");
        let key = s["api_key"].as_str().unwrap().to_owned();
        let code = s["friendly_id"].as_str().unwrap().to_owned();
        let id = frames.add_waiting(&code.to_lowercase(), Some("Hall")).unwrap()["id"].as_str().unwrap().to_owned();
        let shows = || {
            frames.display(&report("aa:bb:cc:dd:ee:09", Some(&key)), "http://x")["filename"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let empty = shows();

        let unknown = Changes { source: Some("nope".into()), ..Default::default() };
        assert!(frames.update(&id, unknown).is_err(), "only sources that are there");
        frames.update(&id, Changes { source: Some("garden".into()), ..Default::default() }).unwrap();
        assert_eq!(frames.list()["frames"][0]["source"], "garden");
        assert_eq!(frames.using_source("garden"), vec!["Hall".to_owned()]);
        let fed = shows();
        assert_ne!(fed, empty);
        assert!(feed.0.load(std::sync::atomic::Ordering::SeqCst) > 0, "the source's picture was drawn");

        // The source goes: back to the frames' own photos (none).
        frames.forget_source("garden");
        assert!(frames.list()["frames"][0].get("source").is_none_or(Value::is_null));
        assert_eq!(shows(), empty);
        // Back to its own photos on purpose, too.
        frames.update(&id, Changes { source: Some("garden".into()), ..Default::default() }).unwrap();
        frames.update(&id, Changes { source: Some(String::new()), ..Default::default() }).unwrap();
        assert!(frames.using_source("garden").is_empty());
    }
}
