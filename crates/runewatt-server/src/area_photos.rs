//! Area photos: one picture per area, uploaded from the web app and shown on its area cards.
//!
//! An upload (`runewatt/areas/set_photo`) must be a JPEG, PNG or WebP picture of at most
//! [`MAX_UPLOAD`] bytes. It's decoded, turned the way the camera was held, shrunk, and kept
//! re-encoded as a JPEG (so nothing else in the file, such as its location, is kept), named by
//! its SHA-256 in `area-photos/` in the config folder (which backups include). The area's
//! `picture` then reads `photo:<sha256>`. Anyone who can see the area reads the photo back with
//! `runewatt/areas/photo`; files no area points at any more are removed.

use base64::{Engine, engine::general_purpose::STANDARD};
use parking_lot::Mutex;
use runewatt_api::event_filter::visible_area_ids;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::Runewatt;
use runewatt_core::registry::{AreaEntry, AreaUpdate};
use runewatt_eink::render;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// The largest upload taken (it travels base64-encoded inside a 4 MiB WebSocket message).
pub const MAX_UPLOAD: usize = 3 << 20;
/// What an area's `picture` starts with when it's one of these photos.
pub const PREFIX: &str = "photo:";
/// The folder in the config folder that holds them.
pub const DIR: &str = "area-photos";
const QUALITY: u8 = 85;

pub struct AreaPhotos {
    runewatt: Runewatt,
    dir: Option<PathBuf>,
    /// Photos, when there's no folder to keep them in (tests).
    in_memory: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    /// Held while a photo is set or cleared, so pruning never drops one about to be used.
    changing: Mutex<()>,
}

fn invalid(msg: impl Into<String>) -> WsError {
    WsError::invalid(msg.into())
}

fn io(e: std::io::Error) -> WsError {
    WsError::new("unknown_error", e.to_string())
}

/// The kinds of picture taken, by their first bytes. Anything else (SVG, GIF, ...) is refused.
pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// An area's photo id from its `picture`, when that's one of these photos.
pub fn photo_id(picture: Option<&str>) -> Option<&str> {
    picture
        .and_then(|p| p.strip_prefix(PREFIX))
        .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// Check, decode and re-encode an upload (blocking). Returns the JPEG kept.
pub fn process(bytes: &[u8]) -> Result<Vec<u8>, WsError> {
    if bytes.len() > MAX_UPLOAD {
        return Err(invalid(format!("area photos are limited to {} MiB", MAX_UPLOAD >> 20)));
    }
    if sniff(bytes).is_none() {
        return Err(invalid("an area photo must be a JPEG, PNG or WebP picture"));
    }
    let img = render::load_photo(bytes).map_err(|e| invalid(e.to_string()))?;
    Ok(render::encode_jpeg(&img, QUALITY))
}

impl AreaPhotos {
    /// Keep photos in `config_dir/area-photos` (in memory without a config folder). Removes
    /// files no area points at.
    pub fn new(runewatt: Runewatt, config_dir: Option<&std::path::Path>) -> Arc<Self> {
        let me = Arc::new(Self {
            runewatt,
            dir: config_dir.map(|d| d.join(DIR)),
            in_memory: Mutex::default(),
            changing: Mutex::default(),
        });
        me.prune();
        me
    }

    fn path(&self, id: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(format!("{id}.jpg")))
    }

    fn area(&self, area_id: &str) -> Result<AreaEntry, WsError> {
        self.runewatt.registries.areas.get(area_id).ok_or_else(|| WsError::not_found("area not found"))
    }

    /// Give an area a photo (blocking: decodes and re-encodes it).
    pub fn set(&self, area_id: &str, bytes: &[u8]) -> Result<AreaEntry, WsError> {
        self.area(area_id)?;
        let jpeg = process(bytes)?;
        let id = hex::encode(Sha256::digest(&jpeg));
        let _changing = self.changing.lock();
        match self.path(&id) {
            Some(path) => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(io)?;
                }
                std::fs::write(&path, &jpeg).map_err(io)?;
            }
            None => {
                self.in_memory.lock().insert(id.clone(), Arc::new(jpeg));
            }
        }
        let upd = AreaUpdate { picture: Some(Some(format!("{PREFIX}{id}"))), ..AreaUpdate::default() };
        let area = self.runewatt.registries.areas.update(area_id, upd).map_err(|e| invalid(e.to_string()))?;
        self.prune_locked();
        Ok(area)
    }

    /// Take an area's photo away.
    pub fn clear(&self, area_id: &str) -> Result<AreaEntry, WsError> {
        self.area(area_id)?;
        let _changing = self.changing.lock();
        let upd = AreaUpdate { picture: Some(None), ..AreaUpdate::default() };
        let area = self.runewatt.registries.areas.update(area_id, upd).map_err(|e| invalid(e.to_string()))?;
        self.prune_locked();
        Ok(area)
    }

    /// An area's photo: its id and JPEG.
    pub fn read(&self, area_id: &str) -> Option<(String, Arc<Vec<u8>>)> {
        let area = self.runewatt.registries.areas.get(area_id)?;
        let id = photo_id(area.picture.as_deref())?.to_owned();
        let bytes = match self.path(&id) {
            Some(path) => Arc::new(std::fs::read(path).ok()?),
            None => self.in_memory.lock().get(&id).cloned()?,
        };
        Some((id, bytes))
    }

    fn prune(&self) {
        let _changing = self.changing.lock();
        self.prune_locked();
    }

    /// Remove photos no area points at.
    fn prune_locked(&self) {
        let used: HashSet<String> = self
            .runewatt
            .registries
            .areas
            .list()
            .iter()
            .filter_map(|a| photo_id(a.picture.as_deref()).map(str::to_owned))
            .collect();
        self.in_memory.lock().retain(|id, _| used.contains(id));
        let Some(dir) = &self.dir else { return };
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".jpg")) else { continue };
            if !used.contains(id) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

pub struct AreaPhotosExt(pub Arc<AreaPhotos>);

fn area_param() -> Value {
    json!({"type": "object", "required": ["area_id"], "properties": {"area_id": {"type": "string"}}})
}

impl WsExtension for AreaPhotosExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "runewatt/areas/photo",
                Need::Browse,
                "An area's photo (a JPEG, base64-encoded), for areas the caller can see",
            )
            .params(area_param()),
            WsCommandSpec::new(
                "runewatt/areas/set_photo",
                Need::RegistryWrite,
                "Give an area a photo: a JPEG, PNG or WebP picture of at most 3 MiB, base64-encoded in data. It's kept re-encoded as a JPEG",
            )
            .params(json!({"type": "object", "required": ["area_id", "data"], "properties": {
                "area_id": {"type": "string"},
                "data": {"type": "string", "description": "The picture, base64-encoded"},
            }})),
            WsCommandSpec::new("runewatt/areas/clear_photo", Need::RegistryWrite, "Take an area's photo away")
                .params(area_param()),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let photos = self.0.clone();
        let area_id = req.str("area_id").map(str::to_owned);
        let need_area = move || area_id.clone().ok_or_else(|| invalid("area_id is required"));
        Some(match ty {
            "runewatt/areas/photo" => Box::pin(async move {
                let area_id = need_area()?;
                let visible = visible_area_ids(&photos.runewatt, &*req.scopes);
                let none = || WsError::not_found("this area has no photo");
                if !visible.contains(&area_id) {
                    return Err(none());
                }
                let (id, bytes) = photos.read(&area_id).ok_or_else(none)?;
                Ok(json!({
                    "area_id": area_id,
                    "photo_id": id,
                    "content_type": "image/jpeg",
                    "data": STANDARD.encode(&*bytes),
                }))
            }),
            "runewatt/areas/set_photo" => Box::pin(async move {
                let area_id = need_area()?;
                let data = req.str("data").ok_or_else(|| invalid("data is required"))?;
                if data.len() > MAX_UPLOAD.div_ceil(3) * 4 + 4 {
                    return Err(invalid(format!("area photos are limited to {} MiB", MAX_UPLOAD >> 20)));
                }
                let bytes = STANDARD.decode(data.trim()).map_err(|_| invalid("data must be base64"))?;
                let area = tokio::task::spawn_blocking(move || photos.set(&area_id, &bytes))
                    .await
                    .map_err(|e| WsError::new("unknown_error", e.to_string()))??;
                Ok(json!(area))
            }),
            "runewatt/areas/clear_photo" => Box::pin(async move { Ok(json!(photos.clear(&need_area()?)?)) }),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x * 7) as u8, (y * 5) as u8, 90, 200]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn home() -> (Runewatt, String) {
        let h = Runewatt::new_in_memory();
        let a = h.registries.areas.create("Kitchen").unwrap();
        (h, a.area_id)
    }

    #[test]
    fn sniffs_only_raster_pictures() {
        assert_eq!(sniff(b"\xff\xd8\xff\xe0rest"), Some("image/jpeg"));
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), None);
        assert_eq!(sniff(b"<?xml version=\"1.0\"?><svg/>"), None);
        assert_eq!(sniff(b"GIF89a...."), None);
        assert_eq!(sniff(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(sniff(b""), None);
    }

    #[test]
    fn refuses_what_isnt_a_picture() {
        assert!(process(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>").is_err());
        assert!(process(b"\x89PNG\r\n\x1a\nnot really").is_err());
        assert!(process(&vec![0xff; MAX_UPLOAD + 1]).is_err());
    }

    #[test]
    fn keeps_a_reencoded_jpeg_and_prunes_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let (h, area) = home();
        let photos = AreaPhotos::new(h.clone(), Some(dir.path()));
        let a = photos.set(&area, &png(40, 30)).unwrap();
        let first = photo_id(a.picture.as_deref()).unwrap().to_owned();
        let (id, bytes) = photos.read(&area).unwrap();
        assert_eq!(id, first);
        assert_eq!(sniff(&bytes), Some("image/jpeg"));
        assert!(dir.path().join(DIR).join(format!("{first}.jpg")).exists());

        let b = photos.set(&area, &png(30, 40)).unwrap();
        let second = photo_id(b.picture.as_deref()).unwrap().to_owned();
        assert_ne!(first, second);
        assert!(!dir.path().join(DIR).join(format!("{first}.jpg")).exists());

        let c = photos.clear(&area).unwrap();
        assert_eq!(c.picture, None);
        assert!(photos.read(&area).is_none());
        assert!(!dir.path().join(DIR).join(format!("{second}.jpg")).exists());
    }

    #[test]
    fn startup_removes_files_no_area_uses() {
        let dir = tempfile::tempdir().unwrap();
        let stray = dir.path().join(DIR).join(format!("{}.jpg", "a".repeat(64)));
        std::fs::create_dir_all(stray.parent().unwrap()).unwrap();
        std::fs::write(&stray, b"x").unwrap();
        let (h, _) = home();
        AreaPhotos::new(h, Some(dir.path()));
        assert!(!stray.exists());
    }

    #[test]
    fn only_photo_ids_are_read() {
        assert_eq!(photo_id(Some("https://example.com/x.jpg")), None);
        assert_eq!(photo_id(Some("photo:../../etc/passwd")), None);
        assert_eq!(photo_id(Some(&format!("photo:{}", "A".repeat(64)))), None);
        let id = "0".repeat(64);
        assert_eq!(photo_id(Some(&format!("photo:{id}"))), Some(id.as_str()));
        let (h, area) = home();
        let photos = AreaPhotos::new(h.clone(), None);
        assert!(photos.set("no_such_area", &png(4, 4)).is_err());
        photos.set(&area, &png(8, 8)).unwrap();
        assert!(photos.read(&area).is_some());
    }
}
