//! The picture library: pictures people upload for image cards, shown next to the artwork
//! installed theme packs carry.
//!
//! An upload (`runewatt/dashboards/pictures/upload`) is a JPEG, PNG or WebP picture of at most
//! [`MAX_UPLOAD`] bytes, the area photos' limit. It goes through the same pipeline as pack images
//! (`runewatt_pkg::theme_pack::process_upload`): sniffed by its first bytes (SVG and anything
//! else refused), header-checked (at most 4096 px a side), decoded under allocation limits,
//! turned the way the camera was held, shrunk to 1920 px on its long edge and written fresh as a
//! JPEG (a PNG when it has transparency) of at most 3 MiB, so nothing else in the file survives.
//! It's kept as `dashboard-pictures/<sha256>.jpg|png` in the config folder (backups include it),
//! listed with its name in `.storage/runewatt.dashboard_pictures`, and shown as `asset:<sha256>`,
//! like pack artwork, through `runewatt/dashboards/asset`.

use parking_lot::{Mutex, RwLock};
use runewatt_api::ext::WsError;
use runewatt_core::storage::{StorageError, Store, write_atomic};
use runewatt_pkg::theme_pack::process_upload;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The largest upload taken (as for area photos: it travels base64-encoded in a WebSocket message).
pub const MAX_UPLOAD: usize = crate::area_photos::MAX_UPLOAD;
/// How many pictures the library holds.
pub const MAX_PICTURES: usize = 100;
/// The longest name a picture can have, in characters.
pub const MAX_NAME_CHARS: usize = 60;
/// The folder in the config folder that holds them.
pub const DIR: &str = "dashboard-pictures";
/// The store that names them.
pub const INDEX_KEY: &str = "runewatt.dashboard_pictures";

/// One picture in the library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Picture {
    /// The sha256 of the kept file: shown as `asset:<asset_id>`.
    pub asset_id: String,
    pub name: String,
    /// Only ever the type of the image Runewatt encoded.
    #[cfg_attr(test, ts(type = "'image/png' | 'image/jpeg'"))]
    pub content_type: String,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub added_at: String,
    /// The albums it's in (picture sources of kind `album`, `picture_sources`), by id. Every
    /// picture is in "All my pictures" without being listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub albums: Vec<String>,
}

impl Picture {
    fn file_name(&self) -> String {
        let ext = if self.content_type == "image/png" { "png" } else { "jpg" };
        format!("{}.{ext}", self.asset_id)
    }
}

fn invalid(msg: impl Into<String>) -> WsError {
    WsError::invalid(msg.into())
}

fn io(e: impl std::fmt::Display) -> WsError {
    WsError::new("unknown_error", e.to_string())
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A picture's name: trimmed, control characters dropped, runs of spaces made one, capped.
pub fn clean_name(name: &str) -> String {
    let words: Vec<&str> =
        name.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
    words.join(" ").chars().take(MAX_NAME_CHARS).collect::<String>().trim_end().to_owned()
}

/// Why an upload can't be used, without the package wording the pack pipeline puts around it.
fn refused(e: runewatt_pkg::Error) -> WsError {
    let msg = match e {
        runewatt_pkg::Error::Package(m) | runewatt_pkg::Error::Limit(m) => m,
        other => other.to_string(),
    };
    let msg = msg.split_once(": ").filter(|(head, _)| head.starts_with("picture")).map_or(msg.as_str(), |(_, m)| m);
    invalid(format!("this picture can't be used: {msg}"))
}

/// Check, decode and re-encode an upload (blocking).
pub fn process(bytes: &[u8]) -> Result<runewatt_pkg::theme_pack::ProcessedImage, WsError> {
    if bytes.len() > MAX_UPLOAD {
        return Err(invalid(format!("pictures are limited to {} MiB", MAX_UPLOAD >> 20)));
    }
    process_upload(bytes).map_err(refused)
}

pub struct Pictures {
    config_dir: PathBuf,
    /// Newest first.
    list: RwLock<Vec<Picture>>,
    /// Held while the library changes, so two changes don't write the index over each other.
    changing: Mutex<()>,
}

impl Pictures {
    /// Read the library. The error is the index's, when it couldn't be read (a disk or
    /// permissions error): then nothing in the folder is removed.
    pub fn load(config_dir: &Path) -> (Self, Option<StorageError>) {
        let dir = config_dir.join(DIR);
        let mut failed = None;
        let mut list: Vec<Picture> = Vec::new();
        match Store::new(Some(config_dir), INDEX_KEY, 1, 1).map(|s| s.load::<Vec<Picture>>()) {
            Some(Ok(Some(stored))) => {
                for p in stored {
                    let ok = valid_id(&p.asset_id)
                        && matches!(p.content_type.as_str(), "image/jpeg" | "image/png")
                        && !list.iter().any(|q| q.asset_id == p.asset_id);
                    if ok && dir.join(p.file_name()).is_file() {
                        list.push(Picture { name: clean_name(&p.name), ..p });
                    } else {
                        tracing::warn!(asset_id = %p.asset_id, "dashboard picture without its file skipped");
                    }
                }
            }
            Some(Ok(None)) | None => {}
            Some(Err(e)) => {
                tracing::warn!("reading {INDEX_KEY}: {e}");
                failed = Some(e);
            }
        }
        list.truncate(MAX_PICTURES);
        let me = Self { config_dir: config_dir.to_owned(), list: RwLock::new(list), changing: Mutex::default() };
        if failed.is_none() {
            me.prune();
        }
        (me, failed)
    }

    fn dir(&self) -> PathBuf {
        self.config_dir.join(DIR)
    }

    /// Remove files the index doesn't name (an upload cut short, a picture removed by hand).
    fn prune(&self) {
        let keep: Vec<String> = self.list.read().iter().map(Picture::file_name).collect();
        let Ok(entries) = std::fs::read_dir(self.dir()) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().is_ok_and(|t| t.is_file()) && !keep.contains(&name) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    fn persist(&self, list: &[Picture]) -> Result<(), WsError> {
        Store::new(Some(&self.config_dir), INDEX_KEY, 1, 1)
            .ok_or_else(|| io("no config folder"))?
            .save(&list)
            .map_err(io)
    }

    pub fn list(&self) -> Vec<Picture> {
        self.list.read().clone()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.list.read().iter().any(|p| p.asset_id == id)
    }

    pub fn get(&self, id: &str) -> Option<Picture> {
        self.list.read().iter().find(|p| p.asset_id == id).cloned()
    }

    /// A picture and its kept file.
    pub fn read(&self, id: &str) -> Option<(Picture, Vec<u8>)> {
        let p = self.get(id)?;
        let bytes = std::fs::read(self.dir().join(p.file_name())).ok()?;
        Some((p, bytes))
    }

    /// Add a picture (blocking: decodes and re-encodes it). The same picture added again is the
    /// one already there.
    pub fn add(&self, bytes: &[u8], name: Option<&str>) -> Result<Picture, WsError> {
        let img = process(bytes)?;
        let _changing = self.changing.lock();
        if let Some(p) = self.get(&img.id) {
            return Ok(p);
        }
        if self.list.read().len() >= MAX_PICTURES {
            return Err(WsError::new(
                "not_allowed",
                format!("the picture library holds at most {MAX_PICTURES} pictures; remove one first"),
            ));
        }
        let name = name.map(clean_name).filter(|n| !n.is_empty()).unwrap_or_else(|| "Picture".into());
        let p = Picture {
            asset_id: img.id,
            name,
            content_type: img.content_type.to_owned(),
            width: img.width,
            height: img.height,
            bytes: img.bytes.len(),
            added_at: runewatt_core::time::isoformat(&runewatt_core::time::now()),
            albums: Vec::new(),
        };
        let path = self.dir().join(p.file_name());
        std::fs::create_dir_all(self.dir()).map_err(io)?;
        write_atomic(&path, &img.bytes).map_err(io)?;
        let mut next = self.list();
        next.insert(0, p.clone());
        if let Err(e) = self.persist(&next) {
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        *self.list.write() = next;
        Ok(p)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<Picture, WsError> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err(invalid("a picture needs a name"));
        }
        let _changing = self.changing.lock();
        let mut next = self.list();
        let p = next.iter_mut().find(|p| p.asset_id == id).ok_or_else(|| WsError::not_found("no such picture"))?;
        p.name = name;
        let out = p.clone();
        self.persist(&next)?;
        *self.list.write() = next;
        Ok(out)
    }

    /// Make `album` hold exactly `ids` (unknown ids refused), in the library's order.
    pub fn set_album(&self, album: &str, ids: &[String]) -> Result<(), WsError> {
        let _changing = self.changing.lock();
        let mut next = self.list();
        if let Some(stray) = ids.iter().find(|id| !next.iter().any(|p| &p.asset_id == *id)) {
            return Err(WsError::not_found(format!("no picture {stray}")));
        }
        for p in &mut next {
            let want = ids.contains(&p.asset_id);
            let has = p.albums.iter().any(|a| a == album);
            if want && !has {
                p.albums.push(album.to_owned());
            } else if !want && has {
                p.albums.retain(|a| a != album);
            }
        }
        self.persist(&next)?;
        *self.list.write() = next;
        Ok(())
    }

    /// Take every picture out of `album` (it was removed).
    pub fn drop_album(&self, album: &str) -> Result<(), WsError> {
        if !self.list.read().iter().any(|p| p.albums.iter().any(|a| a == album)) {
            return Ok(());
        }
        self.set_album(album, &[])
    }

    pub fn remove(&self, id: &str) -> Result<(), WsError> {
        let _changing = self.changing.lock();
        let mut next = self.list();
        let at = next.iter().position(|p| p.asset_id == id).ok_or_else(|| WsError::not_found("no such picture"))?;
        let gone = next.remove(at);
        self.persist(&next)?;
        *self.list.write() = next;
        if let Err(e) = std::fs::remove_file(self.dir().join(gone.file_name())) {
            tracing::warn!("removing dashboard picture {id}: {e}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    pub(crate) fn png(w: u32, h: u32, alpha: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let img = if alpha {
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(w, h, |x, y| {
                image::Rgba([(x * 7) as u8, (y * 5) as u8, 90, 128])
            }))
        } else {
            image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 5) as u8, 90])
            }))
        };
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn names_are_cleaned_and_capped() {
        assert_eq!(clean_name("  Sunset\n over\tthe  bay \u{7}"), "Sunset over the bay");
        assert_eq!(clean_name(&"x".repeat(200)).chars().count(), MAX_NAME_CHARS);
        assert_eq!(clean_name(" \n "), "");
    }

    #[test]
    fn keeps_a_fresh_image_and_refuses_what_isnt_one() {
        let dir = tempfile::tempdir().unwrap();
        let (lib, failed) = Pictures::load(dir.path());
        assert!(failed.is_none());
        // Opaque: a JPEG; with transparency: a PNG. Named by the sha256 of what's kept.
        let mut bytes = png(64, 40, false);
        bytes.extend_from_slice(b"<script>alert(1)</script>");
        let a = lib.add(&bytes, Some(" Porch ")).unwrap();
        assert_eq!((a.name.as_str(), a.content_type.as_str(), a.width, a.height), ("Porch", "image/jpeg", 64, 40));
        let (_, kept) = lib.read(&a.asset_id).unwrap();
        assert!(kept.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert!(!kept.windows(8).any(|w| w == b"<script>"));
        assert_eq!(a.asset_id, hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&kept)));
        assert!(dir.path().join(DIR).join(format!("{}.jpg", a.asset_id)).is_file());
        let b = lib.add(&png(8, 8, true), None).unwrap();
        assert_eq!((b.name.as_str(), b.content_type.as_str()), ("Picture", "image/png"));
        assert_eq!(
            lib.list().iter().map(|p| p.asset_id.clone()).collect::<Vec<_>>(),
            vec![b.asset_id.clone(), a.asset_id.clone()]
        );
        // The same picture again is the one already there.
        assert_eq!(lib.add(&bytes, Some("Again")).unwrap().name, "Porch");
        assert_eq!(lib.list().len(), 2);
        // Big pictures are shrunk.
        assert_eq!(lib.add(&png(3000, 1000, false), None).unwrap().width, 1920);

        for bad in [
            &b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"/>"[..],
            b"<?xml version=\"1.0\"?><svg/>",
            b"GIF89a....",
            b"\x89PNG\r\n\x1a\nnot really",
            b"",
        ] {
            let e = lib.add(bad, None).unwrap_err();
            assert!(e.message.starts_with("this picture can't be used"), "{}", e.message);
            assert!(!e.message.contains("package"), "{}", e.message);
        }
        assert!(lib.add(b"<svg/>", None).unwrap_err().message.contains("SVG"));
        let e = lib.add(&vec![0xFF; MAX_UPLOAD + 1], None).unwrap_err();
        assert!(e.message.contains("3 MiB"), "{}", e.message);
        // A header claiming 20000×20000 is refused before any pixel is decoded.
        let mut bomb = png(1, 1, false);
        bomb[16..20].copy_from_slice(&20000u32.to_be_bytes());
        bomb[20..24].copy_from_slice(&20000u32.to_be_bytes());
        assert!(lib.add(&bomb, None).is_err());
        assert_eq!(lib.list().len(), 3);
        assert_eq!(std::fs::read_dir(dir.path().join(DIR)).unwrap().count(), 3);
    }

    #[test]
    fn renames_removes_and_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (lib, _) = Pictures::load(dir.path());
        let a = lib.add(&png(20, 10, false), Some("Garden")).unwrap();
        let b = lib.add(&png(10, 20, false), Some("Hall")).unwrap();
        assert!(lib.rename(&a.asset_id, "  ").is_err());
        assert_eq!(lib.rename(&a.asset_id, "Back garden").unwrap().name, "Back garden");
        assert!(lib.rename(&"0".repeat(64), "x").is_err());
        lib.remove(&b.asset_id).unwrap();
        assert!(lib.remove(&b.asset_id).is_err());
        assert!(!dir.path().join(DIR).join(format!("{}.jpg", b.asset_id)).exists());

        // A stray file (an upload cut short) goes at start; a listed picture without its file is skipped.
        let stray = dir.path().join(DIR).join(format!("{}.jpg", "a".repeat(64)));
        std::fs::write(&stray, b"x").unwrap();
        let (again, failed) = Pictures::load(dir.path());
        assert!(failed.is_none());
        assert_eq!(again.list(), lib.list());
        assert_eq!(again.get(&a.asset_id).unwrap().name, "Back garden");
        assert!(!stray.exists());
        std::fs::remove_file(dir.path().join(DIR).join(format!("{}.jpg", a.asset_id))).unwrap();
        assert!(Pictures::load(dir.path()).0.list().is_empty());
    }

    #[test]
    fn the_library_is_capped() {
        let dir = tempfile::tempdir().unwrap();
        let (lib, _) = Pictures::load(dir.path());
        for i in 0..MAX_PICTURES as u32 {
            lib.add(&png(4 + i, 4, false), None).unwrap();
        }
        let e = lib.add(&png(2, 2, false), None).unwrap_err();
        assert_eq!(e.code, "not_allowed");
        assert_eq!(lib.list().len(), MAX_PICTURES);
    }

    /// Floor plans come from the library too. The web app draws an SVG plan into a PNG before
    /// it sends it; the server never takes SVG in any wrapping, and holds plans to the same
    /// limits as every other picture.
    #[test]
    fn floor_plans_are_pictures_and_never_svg() {
        let dir = tempfile::tempdir().unwrap();
        let (lib, _) = Pictures::load(dir.path());
        // A line drawing on a clear background stays a PNG, so it can follow the theme.
        let drawing = lib.add(&png(1200, 800, true), Some("Ground floor")).unwrap();
        assert_eq!((drawing.content_type.as_str(), drawing.width, drawing.height), ("image/png", 1200, 800));
        // A scanned plan of 4096 px a side is taken and shrunk; one pixel more is refused.
        let big = lib.add(&png(4096, 300, false), None).unwrap();
        assert_eq!((big.width, big.height), (1920, 141));
        let e = lib.add(&png(4097, 300, false), None).unwrap_err();
        assert!(e.message.starts_with("this picture can't be used"), "{}", e.message);
        assert!(e.message.contains("size exceeds limit"), "{}", e.message);
        // SVG however it's dressed: with a byte-order mark, whitespace, an XML prolog, a doctype,
        // or named like a PNG. Compressed SVG isn't a picture at all.
        for svg in [
            &b"\xEF\xBB\xBF<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>"[..],
            b"\n\n   <svg viewBox=\"0 0 10 10\"/>",
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg/>",
            b"<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"x\"><svg/>",
            b"<SVG onload=\"alert(1)\"></SVG>",
        ] {
            let e = lib.add(svg, Some("plan.png")).unwrap_err();
            assert!(e.message.contains("SVG"), "{}", e.message);
        }
        let e = lib.add(&[0x1F, 0x8B, 0x08, 0x00, 0, 0, 0, 0, 0, 3], None).unwrap_err();
        assert!(e.message.contains("not a PNG, WebP or JPEG"), "{}", e.message);
        // Too big to send is refused before anything is decoded.
        let e = lib.add(&vec![0x89; MAX_UPLOAD + 1], None).unwrap_err();
        assert!(e.message.contains("3 MiB"), "{}", e.message);
        assert_eq!(lib.list().len(), 2);
    }
}
