//! Theme packs: `.rwp` packages with `"kind": "theme"`.
//!
//! A theme pack changes appearance only. It has no wasm, may request no capabilities, creates
//! no entities and owns no domains. It contains dashboard themes (`themes/*.json`), app themes
//! for the whole UI (`app-themes/*.json`, see [`crate::app_theme`]), optional dashboard
//! templates (`templates/*.json`), raster images (`assets/*.png|webp|jpg`) and fonts for its app
//! and dashboard themes (`fonts/*.woff2` with their license texts, see [`crate::pack_fonts`]). An app theme's
//! `texture` is one of those images, small and tiled over the page or artwork covering it: see
//! [`check_texture`].
//!
//! Images are the riskiest part (image decoders have a long CVE history), so:
//! * only PNG, WebP and JPEG are accepted, sniffed by magic bytes and required to match the
//!   file extension; SVG (which can carry script) is refused outright;
//! * the header is checked against dimension caps before any pixel is decoded;
//! * at install time every image is decoded by the memory-safe `image` crate under allocation
//!   limits and **re-encoded** (PNG if it has alpha, else JPEG), which drops metadata and any
//!   trailing or polyglot payload; the original bytes are never served.

use crate::app_theme::{MAX_APP_THEME_BYTES, validate_app_theme};
use crate::dashboard::validate_dashboard;
use crate::dashboard_theme::{rewrite_assets, validate_theme};
use crate::error::{Error, Result};
use crate::manifest::Manifest;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Cursor;

pub const MAX_THEMES: usize = 16;
pub const MAX_TEMPLATES: usize = 16;
pub const MAX_APP_THEMES: usize = 16;
pub const MAX_IMAGES: usize = 16;
pub const MAX_IMAGE_FILE_BYTES: usize = 4 << 20;
pub const MAX_IMAGE_DIM: u32 = 4096;
/// Re-encoded images are scaled down to this long edge.
pub const OUTPUT_LONG_EDGE: u32 = 1920;
pub const MAX_OUTPUT_BYTES: usize = 3 << 20;
const MAX_DECODE_ALLOC: u64 = 96 << 20;
/// An app theme's texture is a small tile: at most this many pixels on a side…
pub const MAX_TEXTURE_DIM: u32 = 512;
/// …and this many bytes.
pub const MAX_TEXTURE_BYTES: usize = 256 << 10;
/// Artwork covering the page (`texture.fit: "cover"`) may be as large as a re-encoded image…
pub const MAX_ARTWORK_DIM: u32 = OUTPUT_LONG_EDGE;
/// …and this many bytes.
pub const MAX_ARTWORK_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Jpeg,
    Webp,
}

impl ImageKind {
    fn format(self) -> image::ImageFormat {
        match self {
            ImageKind::Png => image::ImageFormat::Png,
            ImageKind::Jpeg => image::ImageFormat::Jpeg,
            ImageKind::Webp => image::ImageFormat::WebP,
        }
    }
}

/// Identify a raster image by magic bytes, and require it to match the file extension.
pub fn sniff(path: &str, bytes: &[u8]) -> Result<ImageKind> {
    let lower = path.to_ascii_lowercase();
    let head = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    if lower.ends_with(".svg") || text.contains("<svg") || text.trim_start().starts_with("<?xml") {
        return Err(Error::Package(format!(
            "{path}: SVG images are not allowed in theme packs (they can contain script)"
        )));
    }
    let kind = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageKind::Png
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        ImageKind::Jpeg
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        ImageKind::Webp
    } else {
        return Err(Error::Package(format!("{path}: not a PNG, WebP or JPEG image")));
    };
    let ext_ok = match kind {
        ImageKind::Png => lower.ends_with(".png"),
        ImageKind::Jpeg => lower.ends_with(".jpg") || lower.ends_with(".jpeg"),
        ImageKind::Webp => lower.ends_with(".webp"),
    };
    if !ext_ok {
        return Err(Error::Package(format!("{path}: file contents ({kind:?}) don't match the extension")));
    }
    Ok(kind)
}

fn limits() -> image::Limits {
    let mut l = image::Limits::default();
    l.max_image_width = Some(MAX_IMAGE_DIM);
    l.max_image_height = Some(MAX_IMAGE_DIM);
    l.max_alloc = Some(MAX_DECODE_ALLOC);
    l
}

/// Cheap checks done on every package parse: size, magic, header dimensions.
pub fn check_image_header(path: &str, bytes: &[u8]) -> Result<(u32, u32)> {
    if bytes.len() > MAX_IMAGE_FILE_BYTES {
        return Err(Error::Limit(format!("{path}: images are limited to {} MiB", MAX_IMAGE_FILE_BYTES >> 20)));
    }
    let kind = sniff(path, bytes)?;
    let mut r = image::ImageReader::with_format(Cursor::new(bytes), kind.format());
    r.limits(limits());
    let (w, h) = r.into_dimensions().map_err(|e| Error::Package(format!("{path}: unreadable image header: {e}")))?;
    if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
        return Err(Error::Limit(format!("{path}: {w}x{h} exceeds the {MAX_IMAGE_DIM}px limit")));
    }
    Ok((w, h))
}

/// A re-encoded image, safe to serve.
#[derive(Debug, Clone)]
pub struct ProcessedImage {
    /// `sha256` hex of `bytes`; the asset id (`asset:<id>`).
    pub id: String,
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Fully decode (under allocation limits) and re-encode an image.
pub fn process_image(path: &str, bytes: &[u8]) -> Result<ProcessedImage> {
    check_image_header(path, bytes)?;
    let kind = sniff(path, bytes)?;
    let mut r = image::ImageReader::with_format(Cursor::new(bytes), kind.format());
    r.limits(limits());
    let img = r.decode().map_err(|e| Error::Package(format!("{path}: can't decode image: {e}")))?;
    reencode(path, img)
}

/// Decode and re-encode a picture someone uploaded (for image cards), exactly as a pack image
/// is ([`process_image`]: the same sniffing, header and decoder limits, long edge and output
/// cap), but known by its magic bytes alone (an upload has no file name to match) and turned
/// the way the camera was held first, since the orientation tag doesn't survive re-encoding.
pub fn process_upload(bytes: &[u8]) -> Result<ProcessedImage> {
    let path = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "picture.png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "picture.jpg"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "picture.webp"
    } else {
        // Says why: SVG, or not a picture of a kind that's taken.
        sniff("picture", bytes)?;
        return Err(Error::Package("picture: not a PNG, WebP or JPEG image".into()));
    };
    check_image_header(path, bytes)?;
    let kind = sniff(path, bytes)?;
    let mut r = image::ImageReader::with_format(Cursor::new(bytes), kind.format());
    r.limits(limits());
    let mut decoder = r.into_decoder().map_err(|e| Error::Package(format!("{path}: can't decode image: {e}")))?;
    let orientation =
        image::ImageDecoder::orientation(&mut decoder).unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder)
        .map_err(|e| Error::Package(format!("{path}: can't decode image: {e}")))?;
    img.apply_orientation(orientation);
    reencode(path, img)
}

/// Shrink a decoded image to [`OUTPUT_LONG_EDGE`] and write it fresh: PNG if it has alpha, else
/// JPEG, at most [`MAX_OUTPUT_BYTES`].
fn reencode(path: &str, img: image::DynamicImage) -> Result<ProcessedImage> {
    let img = if img.width().max(img.height()) > OUTPUT_LONG_EDGE {
        // `thumbnail` box-filters straight into the output buffer. `resize` allocated an f32
        // intermediate of width × new height (about 125 MB for 4096², outside `Limits`;
        // v0.3 review L9).
        img.thumbnail(OUTPUT_LONG_EDGE, OUTPUT_LONG_EDGE)
    } else {
        img
    };
    let mut out = Vec::new();
    let content_type = if img.color().has_alpha() {
        img.to_rgba8()
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .map_err(|e| Error::Package(format!("{path}: re-encoding failed: {e}")))?;
        "image/png"
    } else {
        let rgb = img.to_rgb8();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
        enc.encode_image(&rgb).map_err(|e| Error::Package(format!("{path}: re-encoding failed: {e}")))?;
        "image/jpeg"
    };
    if out.len() > MAX_OUTPUT_BYTES {
        return Err(Error::Limit(format!("{path}: still {} bytes after re-encoding", out.len())));
    }
    let id = crate::util::sha256_digest(&out).trim_start_matches("sha256:").to_owned();
    Ok(ProcessedImage { id, content_type, width: img.width(), height: img.height(), bytes: out })
}

fn json_file(files: &BTreeMap<String, Vec<u8>>, path: &str) -> Result<Value> {
    let bytes = files.get(path).ok_or_else(|| Error::Package(format!("{path} listed in the manifest but missing")))?;
    serde_json::from_slice(bytes).map_err(|e| Error::Package(format!("{path}: not valid JSON: {e}")))
}

/// Read and validate one app theme file (size-capped before parsing).
/// The oldest package format ([`crate::MANIFEST_FORMAT`]) that has everything this pack's app
/// themes use. Only files that pass validation count; a broken pack fails elsewhere.
pub(crate) fn required_format(m: &Manifest, files: &BTreeMap<String, Vec<u8>>) -> semver::Version {
    let skyscape = m
        .app_themes
        .iter()
        .filter_map(|p| app_theme_file(files, p).ok())
        .any(|t| t["backdrop"]["pattern"] == "skyscape");
    let boards: Vec<Value> = m.themes.iter().chain(&m.templates).filter_map(|p| json_file(files, p).ok()).collect();
    let uses = |ty: &str| boards.iter().any(|d| crate::dashboard::uses_card(d, ty));
    if uses("device") || uses("power-flow") || boards.iter().any(crate::dashboard_floorplan::uses_3d) {
        semver::Version::new(1, 9, 0)
    } else if uses("floorplan") {
        semver::Version::new(1, 7, 0)
    } else if uses("people") {
        semver::Version::new(1, 4, 0)
    } else if uses("todo") {
        semver::Version::new(1, 3, 0)
    } else if skyscape {
        semver::Version::new(1, 2, 0)
    } else {
        crate::MANIFEST_FORMAT_BASE
    }
}

fn app_theme_file(files: &BTreeMap<String, Vec<u8>>, path: &str) -> Result<Value> {
    let len = files.get(path).map_or(0, Vec::len);
    if len > MAX_APP_THEME_BYTES {
        return Err(Error::Limit(format!("{path}: app themes are limited to {} KiB", MAX_APP_THEME_BYTES >> 10)));
    }
    validate_app_theme(&json_file(files, path)?).map_err(|e| Error::Package(format!("{path}: {}", e.join("; "))))
}

/// An app theme's texture (`texture.image`): an image in this pack, small (or, as artwork
/// covering the page, at most [`MAX_ARTWORK_DIM`] and [`MAX_ARTWORK_BYTES`]), and quiet enough
/// that ink stays readable on the page over it. Each pixel is laid over `bg`, then under the
/// theme's veil of `bg` (`texture.veil`) and, for glass themes, under the surface at the glass
/// opacity too; ink must reach 3:1 on every one and 4.5:1 on all but the worst 1%, so a few
/// specks of grain don't count against it but a pattern text could sit on does.
pub fn check_texture(path: &str, theme: &Value, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    let Some(image) = theme.pointer("/texture/image").and_then(Value::as_str) else { return Ok(()) };
    let bad = |msg: String| Error::Package(format!("{path}: texture.image {msg}"));
    if !image.starts_with("assets/") {
        return Err(bad("must name an image under assets/ in this pack".into()));
    }
    let bytes = files.get(image).ok_or_else(|| bad(format!("{image} is not in the pack")))?;
    let cover = theme.pointer("/texture/fit").and_then(Value::as_str) == Some("cover");
    let (max_bytes, max_dim, what) = if cover {
        (MAX_ARTWORK_BYTES, MAX_ARTWORK_DIM, "artwork")
    } else {
        (MAX_TEXTURE_BYTES, MAX_TEXTURE_DIM, "a texture")
    };
    if bytes.len() > max_bytes {
        return Err(Error::Limit(format!("{path}: {what} is limited to {} KiB", max_bytes >> 10)));
    }
    let (w, h) = check_image_header(image, bytes)?;
    if w > max_dim || h > max_dim {
        return Err(Error::Limit(format!("{path}: {what} is at most {max_dim}px on a side ({w}x{h})")));
    }
    let mut r = image::ImageReader::with_format(Cursor::new(bytes), sniff(image, bytes)?.format());
    r.limits(limits());
    let px = r.decode().map_err(|e| bad(format!("can't be decoded: {e}")))?.to_rgba8();
    let hex = |k: &str| theme.pointer(&format!("/tokens/{k}")).and_then(Value::as_str).unwrap_or("#000000");
    let rgb = |h: &str| {
        let n = u32::from_str_radix(h.get(1..7).unwrap_or("000000"), 16).unwrap_or(0);
        [((n >> 16) & 255) as f64, ((n >> 8) & 255) as f64, (n & 255) as f64]
    };
    let (bg, surface) = (rgb(hex("bg")), rgb(hex("surface")));
    let ink = crate::dashboard_theme::luminance(rgb(hex("ink")));
    let glass = theme.pointer("/glass/opacity").and_then(Value::as_f64);
    let veil = theme.pointer("/texture/veil").and_then(Value::as_f64).unwrap_or(0.0);
    let ratio = |c: [f64; 3]| {
        let l = crate::dashboard_theme::luminance(c);
        (ink.max(l) + 0.05) / (ink.min(l) + 0.05)
    };
    let (mut worst, mut under) = (f64::INFINITY, 0usize);
    let mut seen = std::collections::HashMap::new();
    for p in px.pixels() {
        let r = *seen.entry(p.0).or_insert_with(|| {
            let a = f64::from(p.0[3]) / 255.0;
            let over: [f64; 3] =
                std::array::from_fn(|i| (f64::from(p.0[i]) * a + bg[i] * (1.0 - a)) * (1.0 - veil) + bg[i] * veil);
            let mut r = ratio(over);
            if let Some(op) = glass {
                r = r.min(ratio(std::array::from_fn(|i| surface[i] * op + over[i] * (1.0 - op))));
            }
            r
        });
        worst = worst.min(r);
        under += usize::from(r < 4.5);
    }
    let total = px.pixels().len().max(1);
    if worst < 3.0 || under * 100 > total {
        return Err(bad(format!(
            "makes ink hard to read: {:.1}% of it leaves ink below 4.5:1 on the page, the worst {worst:.1}:1 (at most 1%, and 3:1 everywhere)",
            under as f64 * 100.0 / total as f64
        )));
    }
    Ok(())
}

/// Manifest-level rules for theme packs (called from `Manifest::validate`).
pub fn validate_manifest(m: &Manifest) -> std::result::Result<(), String> {
    if !m.domains.is_empty() {
        return Err("theme packs own no domains (domains must be empty)".into());
    }
    if !m.entity_domains.is_empty() {
        return Err("theme packs create no entities (entity_domains must be empty)".into());
    }
    if !m.capabilities.is_empty() {
        return Err("theme packs may not request capabilities".into());
    }
    if !m.network.allow.is_empty() || m.network.allow_insecure_http {
        return Err("theme packs have no network access".into());
    }
    if m.config_schema.is_some() {
        return Err("theme packs have no configuration".into());
    }
    if !m.translations.is_empty() {
        return Err("theme packs carry no translation files".into());
    }
    if m.themes.is_empty() && m.templates.is_empty() && m.app_themes.is_empty() {
        return Err("a theme pack needs at least one theme, app theme or template".into());
    }
    if m.themes.len() > MAX_THEMES || m.templates.len() > MAX_TEMPLATES || m.app_themes.len() > MAX_APP_THEMES {
        return Err(format!("at most {MAX_THEMES} themes, {MAX_APP_THEMES} app themes and {MAX_TEMPLATES} templates"));
    }
    for t in &m.themes {
        if !(t.starts_with("themes/") && t.ends_with(".json")) {
            return Err(format!("theme file {t:?} must be themes/<name>.json"));
        }
    }
    for t in &m.templates {
        if !(t.starts_with("templates/") && t.ends_with(".json")) {
            return Err(format!("template file {t:?} must be templates/<name>.json"));
        }
    }
    for t in &m.app_themes {
        if !(t.starts_with("app-themes/") && t.ends_with(".json")) {
            return Err(format!("app theme file {t:?} must be app-themes/<name>.json"));
        }
    }
    if let Some(icon) = &m.icon {
        let l = icon.to_ascii_lowercase();
        if !(icon.starts_with("assets/")
            && (l.ends_with(".png") || l.ends_with(".webp") || l.ends_with(".jpg") || l.ends_with(".jpeg")))
        {
            return Err("a theme pack's icon must be a PNG, WebP or JPEG under assets/".into());
        }
    }
    crate::pack_fonts::validate_manifest(&m.fonts)?;
    let fonts: Vec<&String> = crate::pack_fonts::declared_paths(&m.fonts).collect();
    let mut images = 0;
    for path in m.files.keys() {
        if path.starts_with("fonts/") {
            if !fonts.contains(&path) {
                return Err(format!("{path} is not declared in fonts"));
            }
            continue;
        }
        let ok_json =
            (path.starts_with("themes/") || path.starts_with("templates/") || path.starts_with("app-themes/"))
                && path.ends_with(".json");
        let l = path.to_ascii_lowercase();
        let ok_img = path.starts_with("assets/")
            && (l.ends_with(".png") || l.ends_with(".webp") || l.ends_with(".jpg") || l.ends_with(".jpeg"));
        if l.ends_with(".svg") {
            return Err(format!("{path}: SVG images are not allowed in theme packs"));
        }
        if ok_img {
            images += 1;
        } else if !ok_json {
            return Err(format!(
                "{path}: theme packs may only contain themes/*.json, app-themes/*.json, templates/*.json, PNG/WebP/JPEG under assets/ and declared fonts"
            ));
        }
        if ok_json && !m.themes.contains(path) && !m.templates.contains(path) && !m.app_themes.contains(path) {
            return Err(format!("{path} is not listed in themes, app_themes or templates"));
        }
    }
    if images > MAX_IMAGES {
        return Err(format!("at most {MAX_IMAGES} images"));
    }
    Ok(())
}

/// Content checks on every package parse (no pixel decoding).
pub fn check_files(m: &Manifest, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    let names: Vec<String> = files.keys().cloned().collect();
    let mut ids = std::collections::BTreeSet::new();
    let mut dark = std::collections::BTreeSet::new();
    let mut twins = Vec::new();
    for path in &m.themes {
        let t = json_file(files, path)?;
        let t = validate_theme(&t, Some(&names)).map_err(|e| Error::Package(format!("{path}: {}", e.join("; "))))?;
        crate::pack_fonts::check_theme_faces(path, &t, &m.fonts)?;
        let id = t["id"].as_str().unwrap_or_default().to_owned();
        if !ids.insert(id.clone()) {
            return Err(Error::Package(format!("{path}: duplicate theme id {id}")));
        }
        if t["scheme"] == "dark" {
            dark.insert(id);
        }
        if let Some(twin) = t["dark"].as_str() {
            twins.push((path, twin.to_owned()));
        }
    }
    // A light theme's dark twin must be a dark theme of this same pack.
    for (path, twin) in twins {
        if !dark.contains(&twin) {
            return Err(Error::Package(format!("{path}: dark twin {twin} is not a dark theme in this pack")));
        }
    }
    let mut app_ids = std::collections::BTreeSet::new();
    let mut schemes = BTreeMap::new();
    let mut families = Vec::new();
    for path in &m.app_themes {
        let t = app_theme_file(files, path)?;
        crate::pack_fonts::check_theme_faces(path, &t, &m.fonts)?;
        check_texture(path, &t, files)?;
        let id = t["id"].as_str().unwrap_or_default().to_owned();
        if !app_ids.insert(id.clone()) {
            return Err(Error::Package(format!("{path}: duplicate app theme id {id}")));
        }
        let scheme = t["scheme"].as_str().unwrap_or_default().to_owned();
        if let Some(f) = t["family"].as_str() {
            families.push((path, id.clone(), scheme.clone(), f.to_owned()));
        }
        schemes.insert(id, (scheme, t["family"].is_string()));
    }
    // A palette names another app theme of this pack, in its scheme, that is no palette itself.
    for (path, id, scheme, family) in families {
        match schemes.get(&family) {
            Some((s, false)) if *s == scheme && family != id => {}
            _ => {
                return Err(Error::Package(format!(
                    "{path}: family {family} is not another {scheme} app theme of this pack that heads its own family"
                )));
            }
        }
    }
    for path in &m.templates {
        let d = json_file(files, path)?;
        let d = validate_dashboard(&d).map_err(|e| Error::Package(format!("{path}: {}", e.join("; "))))?;
        check_template_assets(path, &d, &names)?;
    }
    for (path, bytes) in files {
        if path.starts_with("assets/") {
            check_image_header(path, bytes)?;
        }
    }
    crate::pack_fonts::check_files(&m.fonts, files)
}

/// A template's image cards show only the pack's own images, named by their file (`assets/…`).
fn check_template_assets(path: &str, d: &Value, names: &[String]) -> Result<()> {
    for a in crate::dashboard::card_assets(d) {
        if !a.starts_with("assets/") {
            return Err(Error::Package(format!(
                "{path}: an image card in a template shows the pack's own images (assets/…), not {a}"
            )));
        }
        if !names.contains(&a) {
            return Err(Error::Package(format!("{path}: {a} is not in the theme pack")));
        }
    }
    Ok(())
}

/// What a theme pack contains, for listings and the consent sheet. Cheap: no image decoding.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ThemePackSummary {
    /// `(id, name, scheme)`
    pub themes: Vec<(String, String, String)>,
    /// App themes, normalized (small: tokens and a few enums each).
    pub app_themes: Vec<Value>,
    /// `(id, title)`
    pub templates: Vec<(String, String)>,
    /// Services the templates' card actions call: `(service, sensitive)`.
    pub actions: Vec<(String, bool)>,
    pub images: usize,
}

pub fn summary(pkg: &crate::Package) -> Result<ThemePackSummary> {
    let m = pkg.manifest();
    let files = pkg.files();
    let names: Vec<String> = files.keys().cloned().collect();
    let mut s =
        ThemePackSummary { images: files.keys().filter(|k| k.starts_with("assets/")).count(), ..Default::default() };
    for path in &m.themes {
        let t = validate_theme(&json_file(files, path)?, Some(&names))
            .map_err(|e| Error::Package(format!("{path}: {}", e.join("; "))))?;
        let g = |k: &str| t[k].as_str().unwrap_or_default().to_owned();
        s.themes.push((g("id"), g("name"), g("scheme")));
    }
    for path in &m.app_themes {
        s.app_themes.push(app_theme_file(files, path)?);
    }
    for path in &m.templates {
        let d = validate_dashboard(&json_file(files, path)?)
            .map_err(|e| Error::Package(format!("{path}: {}", e.join("; "))))?;
        s.templates.push((d["id"].as_str().unwrap_or_default().into(), d["title"].as_str().unwrap_or_default().into()));
        for a in crate::dashboard::dashboard_actions(&d) {
            if !s.actions.contains(&a) {
                s.actions.push(a);
            }
        }
    }
    Ok(s)
}

/// Everything a theme pack provides, with images re-encoded and theme image references
/// rewritten to asset ids.
#[derive(Debug, Clone, Default)]
pub struct ThemePackContent {
    pub themes: Vec<Value>,
    /// App themes (whole-UI looks), validated and normalized.
    pub app_themes: Vec<Value>,
    pub templates: Vec<Value>,
    /// asset id → image
    pub images: BTreeMap<String, ProcessedImage>,
    /// The services the templates' card actions call: (service, sensitive).
    pub template_actions: Vec<(String, bool)>,
    /// Font files for the app themes' `font.faces` and the dashboard themes' `type.faces`.
    pub fonts: Vec<crate::pack_fonts::PackFont>,
    /// The pack's images other than its icon, as `(path, asset id)`: artwork image cards can show.
    pub artwork: Vec<(String, String)>,
}

impl ThemePackContent {
    pub fn extract(pkg: &crate::Package) -> Result<Self> {
        let m = pkg.manifest();
        if !m.is_theme_pack() {
            return Err(Error::Package(format!("{} is not a theme pack", m.id)));
        }
        let files = pkg.files();
        let names: Vec<String> = files.keys().cloned().collect();
        let mut out = ThemePackContent::default();
        let mut map = BTreeMap::new();
        for (path, bytes) in files {
            if path.starts_with("assets/") {
                let img = process_image(path, bytes)?;
                map.insert(path.clone(), img.id.clone());
                if m.icon.as_deref() != Some(path.as_str()) {
                    out.artwork.push((path.clone(), img.id.clone()));
                }
                out.images.insert(img.id.clone(), img);
            }
        }
        for path in &m.themes {
            let raw = json_file(files, path)?;
            let mut t =
                validate_theme(&raw, Some(&names)).map_err(|e| Error::Package(format!("{path}: {}", e.join("; "))))?;
            crate::pack_fonts::check_theme_faces(path, &t, &m.fonts)?;
            rewrite_assets(&mut t, &map);
            out.themes.push(t);
        }
        for path in &m.app_themes {
            let mut t = app_theme_file(files, path)?;
            crate::pack_fonts::check_theme_faces(path, &t, &m.fonts)?;
            check_texture(path, &t, files)?;
            // Served like any pack image, by the id of its re-encoded bytes.
            if let Some(image) = t.pointer_mut("/texture/image")
                && let Some(id) = image.as_str().and_then(|s| map.get(s))
            {
                *image = Value::String(format!("asset:{id}"));
            }
            out.app_themes.push(t);
        }
        out.fonts = crate::pack_fonts::extract(&m.fonts, files)?;
        for path in &m.templates {
            let raw = json_file(files, path)?;
            let mut d = validate_dashboard(&raw).map_err(|e| Error::Package(format!("{path}: {}", e.join("; "))))?;
            check_template_assets(path, &d, &names)?;
            crate::dashboard::rewrite_card_assets(&mut d, &map);
            for a in crate::dashboard::dashboard_actions(&d) {
                if !out.template_actions.contains(&a) {
                    out.template_actions.push(a);
                }
            }
            out.templates.push(d);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, alpha: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if alpha {
            image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 128]))
                .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
        } else {
            image::RgbImage::from_pixel(w, h, image::Rgb([200, 100, 50]))
                .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
        }
        out
    }

    #[test]
    fn reencodes_and_strips_trailing_payload() {
        let mut bytes = png(64, 32, false);
        bytes.extend_from_slice(b"<script>alert(1)</script> polyglot tail");
        let p = process_image("assets/bg.png", &bytes).unwrap();
        assert_eq!(p.content_type, "image/jpeg");
        assert!(!p.bytes.windows(8).any(|w| w == b"<script>"));
        assert_eq!((p.width, p.height), (64, 32));
        let a = process_image("assets/a.png", &png(8, 8, true)).unwrap();
        assert_eq!(a.content_type, "image/png");
    }

    #[test]
    fn refuses_svg_mismatch_and_garbage() {
        assert!(sniff("assets/x.svg", b"<svg onload=alert(1)>").is_err());
        assert!(sniff("assets/x.png", b"<?xml version='1.0'?><svg/>").is_err());
        assert!(sniff("assets/x.jpg", &png(2, 2, false)).is_err(), "png bytes named .jpg");
        assert!(sniff("assets/x.png", b"GIF89a....").is_err());
    }

    #[test]
    fn header_dimension_cap_blocks_bombs() {
        // A PNG whose header claims 20000x20000: rejected before decoding any pixel.
        let mut bytes = png(1, 1, false);
        // IHDR width/height live at offsets 16..24.
        bytes[16..20].copy_from_slice(&20000u32.to_be_bytes());
        bytes[20..24].copy_from_slice(&20000u32.to_be_bytes());
        assert!(check_image_header("assets/bomb.png", &bytes).is_err());
        assert!(process_image("assets/bomb.png", &bytes).is_err());
    }

    #[test]
    fn uploads_are_reencoded_like_pack_images() {
        let mut bytes = png(64, 32, false);
        bytes.extend_from_slice(b"<script>alert(1)</script> polyglot tail");
        let p = process_upload(&bytes).unwrap();
        assert_eq!(p.content_type, "image/jpeg");
        assert!(!p.bytes.windows(8).any(|w| w == b"<script>"));
        assert_eq!((p.width, p.height), (64, 32));
        assert_eq!(p.bytes, process_image("assets/bg.png", &bytes).unwrap().bytes, "the same pipeline");
        assert_eq!(process_upload(&png(8, 8, true)).unwrap().content_type, "image/png");
        assert_eq!(process_upload(&png(3000, 1000, false)).unwrap().width, OUTPUT_LONG_EDGE);
        for bad in [
            &b"<svg onload=alert(1)>"[..],
            b"<?xml version='1.0'?><svg/>",
            b"GIF89a....",
            b"",
            b"\x89PNG\r\n\x1a\nshort",
        ] {
            assert!(process_upload(bad).is_err(), "{bad:?}");
        }
        let e = process_upload(b"  <svg xmlns='http://www.w3.org/2000/svg'/>").unwrap_err();
        assert!(e.to_string().contains("SVG"), "{e}");
        let mut bomb = png(1, 1, false);
        bomb[16..20].copy_from_slice(&20000u32.to_be_bytes());
        bomb[20..24].copy_from_slice(&20000u32.to_be_bytes());
        assert!(process_upload(&bomb).is_err());
    }

    #[test]
    fn downscales_large_images() {
        let p = process_image("assets/big.png", &png(3000, 1000, false)).unwrap();
        assert_eq!(p.width, OUTPUT_LONG_EDGE);
    }

    fn attack_cases() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/themes/attack-fixture/cases")
    }

    /// A pack with fonts: built from the font-unknown-license fixture with a real license.
    fn font_pack(change: impl FnOnce(&mut Value, &mut BTreeMap<String, Vec<u8>>)) -> Result<crate::Package> {
        let dir = attack_cases().join("font-unknown-license");
        let mut m: Value = serde_json::from_slice(&std::fs::read(dir.join("runewatt-plugin.json")).unwrap()).unwrap();
        m["fonts"][0]["license"] = "OFL-1.1".into();
        let mut files = BTreeMap::new();
        for rel in ["themes/attack.json", "app-themes/attack.json", "fonts/ofl.txt", "fonts/panel.woff2"] {
            files.insert(rel.to_owned(), std::fs::read(dir.join(rel)).unwrap());
        }
        change(&mut m, &mut files);
        let manifest: Manifest = serde_json::from_value(m).map_err(|e| Error::Manifest(e.to_string()))?;
        crate::Package::build(manifest, files)
    }

    #[test]
    fn a_dark_twin_must_be_a_dark_theme_of_the_pack() {
        fn with_twin(twin: &str, scheme: &str) -> Result<crate::Package> {
            let (twin, scheme) = (twin.to_owned(), scheme.to_owned());
            font_pack(move |m, files| {
                let mut t: Value = serde_json::from_slice(&files["themes/attack.json"]).unwrap();
                t["dark"] = twin.into();
                files.insert("themes/attack.json".into(), serde_json::to_vec(&t).unwrap());
                t.as_object_mut().unwrap().remove("dark");
                t["id"] = "attack-night".into();
                t["scheme"] = scheme.into();
                files.insert("themes/night.json".into(), serde_json::to_vec(&t).unwrap());
                m["themes"].as_array_mut().unwrap().push("themes/night.json".into());
            })
        }
        assert!(with_twin("attack-night", "dark").is_ok());
        assert!(with_twin("attack-night", "light").is_err(), "the twin must be dark");
        assert!(with_twin("somewhere-else", "dark").is_err(), "the twin must be in the pack");
    }

    #[test]
    fn a_palette_names_an_app_theme_of_the_pack_in_its_scheme() {
        fn with_family(id: &str, family: &str, scheme: Option<&str>) -> Result<crate::Package> {
            let (id, family, scheme) = (id.to_owned(), family.to_owned(), scheme.map(str::to_owned));
            font_pack(move |m, files| {
                let mut t: Value = serde_json::from_slice(&files["app-themes/attack.json"]).unwrap();
                t["id"] = id.clone().into();
                t["family"] = family.clone().into();
                if let Some(s) = &scheme {
                    t["scheme"] = s.clone().into();
                }
                files.insert("app-themes/palette.json".into(), serde_json::to_vec(&t).unwrap());
                m["app_themes"].as_array_mut().unwrap().push("app-themes/palette.json".into());
            })
        }
        let head = ThemePackContent::extract(&font_pack(|_, _| {}).unwrap()).unwrap().app_themes[0].clone();
        let head_id = head["id"].as_str().unwrap();
        let other = if head["scheme"] == "dark" { "light" } else { "dark" };
        let pkg = with_family("attack-alt", head_id, None).unwrap();
        assert_eq!(ThemePackContent::extract(&pkg).unwrap().app_themes[1]["family"], head_id);
        assert!(with_family("attack-alt", "somewhere-else", None).is_err(), "the family must be in the pack");
        assert!(with_family("attack-alt", "attack-alt", None).is_err(), "not its own family");
        assert!(with_family("attack-alt", head_id, Some(other)).is_err(), "the family must be in its scheme");
    }

    /// A pack whose app theme draws the live sky needs format 1.2; older builds refuse that
    /// pattern, so they skip the release instead.
    #[test]
    fn an_app_theme_drawing_the_sky_needs_format_1_2() {
        assert_eq!(font_pack(|_, _| {}).unwrap().required_format(), crate::MANIFEST_FORMAT_BASE);
        let sky = font_pack(|_, files| {
            let mut t: Value = serde_json::from_slice(&files["app-themes/attack.json"]).unwrap();
            let bg = t["tokens"]["bg"].clone();
            t["backdrop"] = serde_json::json!({ "pattern": "skyscape", "colors": [bg] });
            files.insert("app-themes/attack.json".into(), serde_json::to_vec(&t).unwrap());
        })
        .unwrap();
        assert_eq!(sky.required_format(), semver::Version::new(1, 2, 0));
        assert!(crate::format_supported(&sky.required_format()));
    }

    #[test]
    fn a_theme_that_styles_the_to_do_card_needs_format_1_3() {
        let todo = font_pack(|_, files| {
            let mut t: Value = serde_json::from_slice(&files["themes/attack.json"]).unwrap();
            t["cards"] = serde_json::json!({ "todo": { "radius": 4 } });
            files.insert("themes/attack.json".into(), serde_json::to_vec(&t).unwrap());
        })
        .unwrap();
        assert_eq!(todo.required_format(), semver::Version::new(1, 3, 0));
        assert!(crate::format_supported(&todo.required_format()));
        let board =
            serde_json::json!({"sections": [{"cards": [{"id": "a", "type": "todo", "entity": "todo.groceries"}]}]});
        assert!(crate::dashboard::uses_card(&board, "todo"));
        assert!(!crate::dashboard::uses_card(
            &serde_json::json!({"sections": [{"cards": [{"type": "list"}]}]}),
            "todo"
        ));
    }

    #[test]
    fn a_theme_that_styles_the_people_card_needs_format_1_4() {
        let people = font_pack(|_, files| {
            let mut t: Value = serde_json::from_slice(&files["themes/attack.json"]).unwrap();
            t["cards"] = serde_json::json!({ "people": { "radius": 4 }, "todo": { "radius": 4 } });
            files.insert("themes/attack.json".into(), serde_json::to_vec(&t).unwrap());
        })
        .unwrap();
        assert_eq!(people.required_format(), semver::Version::new(1, 4, 0));
        assert!(crate::format_supported(&people.required_format()));
    }

    #[test]
    fn a_theme_that_styles_the_floor_plan_card_needs_format_1_7() {
        let plan = font_pack(|_, files| {
            let mut t: Value = serde_json::from_slice(&files["themes/attack.json"]).unwrap();
            t["cards"] = serde_json::json!({ "floorplan": { "radius": 4 }, "people": { "radius": 4 } });
            files.insert("themes/attack.json".into(), serde_json::to_vec(&t).unwrap());
        })
        .unwrap();
        assert_eq!(plan.required_format(), semver::Version::new(1, 7, 0));
        assert!(crate::format_supported(&plan.required_format()));
    }

    #[test]
    fn packs_carry_declared_fonts_for_their_app_themes() {
        let pkg = font_pack(|_, _| {}).unwrap();
        let c = ThemePackContent::extract(&pkg).unwrap();
        assert_eq!(c.fonts.len(), 1);
        assert_eq!(c.app_themes[0]["font"]["faces"]["display"], "Panel Sans");
        let faces = crate::pack_fonts::faces_for(&c.app_themes[0], &c.fonts);
        assert_eq!(faces[0]["font_id"].as_str(), Some(c.fonts[0].id.as_str()));
        // Round trip through the archive keeps them.
        let back = crate::Package::from_bytes(&pkg.to_bytes().unwrap(), &crate::PackageLimits::default()).unwrap();
        assert_eq!(back.manifest().fonts, pkg.manifest().fonts);
        // A plugin can't carry fonts.
        let plugin = font_pack(|m, _| {
            m["kind"] = "plugin".into();
            m["domains"] = serde_json::json!(["x"]);
            m["themes"] = serde_json::json!([]);
            m["app_themes"] = serde_json::json!([]);
        });
        let err = plugin.expect_err("a plugin with fonts").to_string();
        assert!(err.contains("fonts are only allowed in theme packs"), "{err}");
    }

    #[test]
    fn dashboard_themes_use_their_packs_fonts_and_corner_shapes() {
        let pkg = font_pack(|_, files| {
            let mut t: Value = serde_json::from_slice(&files["themes/attack.json"]).unwrap();
            t["type"]["faces"] = serde_json::json!({"display": "Panel Sans", "numbers": "Panel Sans"});
            t["effects"] = serde_json::json!({"corners": "chamfer", "pills": "corners", "dots": "square"});
            files.insert("themes/attack.json".into(), serde_json::to_vec(&t).unwrap());
        })
        .unwrap();
        let c = ThemePackContent::extract(&pkg).unwrap();
        let t = &c.themes[0];
        assert_eq!(t["type"]["faces"], serde_json::json!({"display": "Panel Sans", "numbers": "Panel Sans"}));
        assert_eq!(t["effects"]["corners"], "chamfer");
        let faces = crate::pack_fonts::faces_for(t, &c.fonts);
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0]["font_id"].as_str(), Some(c.fonts[0].id.as_str()));
        // Only families the pack declares, and only the app themes' shapes.
        for (faces, effects, why) in [
            (serde_json::json!({"body": "Ghost Sans"}), Value::Null, "don't declare"),
            (serde_json::json!({"body": "url(x)"}), Value::Null, "type.faces.body"),
            (serde_json::json!({"heading": "Panel Sans"}), Value::Null, "unknown key"),
            (Value::Null, serde_json::json!({"corners": "wavy"}), "effects.corners"),
        ] {
            let err = font_pack(|_, files| {
                let mut t: Value = serde_json::from_slice(&files["themes/attack.json"]).unwrap();
                if !faces.is_null() {
                    t["type"]["faces"] = faces.clone();
                }
                if !effects.is_null() {
                    t["effects"] = effects.clone();
                }
                files.insert("themes/attack.json".into(), serde_json::to_vec(&t).unwrap());
            })
            .and_then(|p| ThemePackContent::extract(&p).map(|_| ()))
            .expect_err(why)
            .to_string();
            assert!(err.contains(why), "{why}: {err}");
        }
    }

    /// A pack whose app theme has a texture made of `px` (one RGBA color, `side` px square).
    fn textured_pack(side: u32, px: [u8; 4], image: &str) -> Result<crate::Package> {
        textured_pack_as(side, px, serde_json::json!({"image": image, "size": 128}))
    }

    /// The same, with the theme's `texture` given whole.
    fn textured_pack_as(side: u32, px: [u8; 4], texture: Value) -> Result<crate::Package> {
        font_pack(|m, files| {
            let mut t: Value = serde_json::from_slice(&files["app-themes/attack.json"]).unwrap();
            t["texture"] = texture;
            files.insert("app-themes/attack.json".into(), serde_json::to_vec(&t).unwrap());
            let mut out = Vec::new();
            image::RgbaImage::from_pixel(side, side, image::Rgba(px))
                .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            files.insert("assets/plaster.png".into(), out);
            m["files"] = serde_json::json!({});
        })
    }

    #[test]
    fn textures_are_small_pack_images_ink_reads_over() {
        // A faint wash of ink: kept, and served by its asset id.
        let pkg = textured_pack(64, [36, 32, 26, 18], "assets/plaster.png").unwrap();
        let c = ThemePackContent::extract(&pkg).unwrap();
        let image = c.app_themes[0]["texture"]["image"].as_str().unwrap();
        assert!(c.images.contains_key(image.strip_prefix("asset:").unwrap()), "{image}");
        // Too dark to read ink over, too big, not in the pack or another pack's: refused, on
        // install (the package doesn't build) and again when its content is read.
        let refused = |side: u32, px: [u8; 4], image: &str| -> String {
            match textured_pack(side, px, image) {
                Err(e) => e.to_string(),
                Ok(p) => ThemePackContent::extract(&p).expect_err(image).to_string(),
            }
        };
        let faint = [36, 32, 26, 18];
        assert!(refused(64, [60, 50, 40, 255], "assets/plaster.png").contains("hard to read"));
        assert!(refused(MAX_TEXTURE_DIM + 1, faint, "assets/plaster.png").contains("at most 512px"));
        assert!(refused(64, faint, "assets/other.png").contains("not in the pack"));
        assert!(refused(64, faint, &format!("asset:{}", "a".repeat(64))).contains("under assets/ in this pack"));
    }

    #[test]
    fn artwork_covers_the_page_under_its_veil() {
        let art = |side: u32, veil: f64| {
            let texture = serde_json::json!({"image": "assets/plaster.png", "fit": "cover", "veil": veil});
            textured_pack_as(side, [60, 50, 40, 255], texture).and_then(|p| ThemePackContent::extract(&p))
        };
        // Dark artwork leaves ink unreadable bare; under a veil of the page color it reads.
        assert!(art(64, 0.0).expect_err("bare").to_string().contains("hard to read"));
        let c = art(MAX_TEXTURE_DIM + 1, 0.85).expect("larger than a texture, under a veil");
        assert_eq!(c.app_themes[0]["texture"]["fit"], "cover");
        assert!(c.app_themes[0]["texture"]["image"].as_str().unwrap().starts_with("asset:"));
        assert!(art(MAX_ARTWORK_DIM + 1, 0.85).expect_err("too big").to_string().contains("at most 1920px"));
    }

    /// A pack whose template has an image card showing `asset`, with a picture at assets/window.png.
    fn artwork_pack(asset: &str) -> Result<crate::Package> {
        let asset = asset.to_owned();
        font_pack(move |m, files| {
            let d = serde_json::json!({"format": 1, "id": "spaces", "title": "Spaces", "sections": [{"id": "s", "cards": [
                {"id": "hero", "type": "image", "w": 4, "h": 3, "title": "Home", "options": {"asset": asset, "layout": "hero", "subtitle": "Golden hour"}},
            ]}]});
            files.insert("templates/spaces.json".into(), serde_json::to_vec(&d).unwrap());
            files.insert("assets/window.png".into(), png(32, 20, false));
            files.insert("assets/icon.png".into(), png(8, 8, false));
            m["templates"] = serde_json::json!(["templates/spaces.json"]);
            m["icon"] = "assets/icon.png".into();
            m["files"] = serde_json::json!({});
        })
    }

    #[test]
    fn templates_show_their_packs_artwork_by_asset_id() {
        let c = ThemePackContent::extract(&artwork_pack("assets/window.png").unwrap()).unwrap();
        let shown = c.templates[0].pointer("/sections/0/cards/0/options/asset").and_then(Value::as_str).unwrap();
        let id = shown.strip_prefix("asset:").expect("rewritten to the re-encoded image's id");
        assert!(c.images.contains_key(id));
        // The artwork list names it, and leaves the pack's icon out.
        assert_eq!(c.artwork, vec![("assets/window.png".to_owned(), id.to_owned())]);
        // Not in the pack, a URL, or an id from somewhere else: refused when built and when read.
        for (asset, reason) in [
            ("assets/door.png", "not in the theme pack"),
            ("https://evil.example/x.png", "URLs are never allowed"),
            (&format!("asset:{}", "a".repeat(64)), "the pack's own images"),
        ] {
            let err = match artwork_pack(asset) {
                Err(e) => e.to_string(),
                Ok(p) => ThemePackContent::extract(&p).map(|_| ()).expect_err(asset).to_string(),
            };
            assert!(err.contains(reason), "{asset}: {err}");
        }
    }

    /// The official packs that carry fonts build, and every face their app themes name is served.
    #[test]
    fn official_packs_fonts_are_served_to_their_themes() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/themes");
        let mut seen = 0;
        for e in std::fs::read_dir(root).unwrap() {
            let dir = e.unwrap().path().join("pkg");
            let Ok(raw) = std::fs::read(dir.join("runewatt-plugin.json")) else { continue };
            let m: Manifest = serde_json::from_slice(&raw).unwrap();
            if m.fonts.is_empty() {
                continue;
            }
            let pkg = crate::Package::pack_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", m.id));
            let c = ThemePackContent::extract(&pkg).unwrap();
            for t in &c.app_themes {
                let faces = crate::pack_fonts::faces_for(t, &c.fonts);
                for name in crate::pack_fonts::theme_faces(t) {
                    assert!(faces.iter().any(|f| f["family"] == name), "{}: {name} not served", t["id"]);
                }
            }
            seen += 1;
        }
        assert!(seen >= 1, "expected Cassette Futurism's fonts");
    }

    #[test]
    fn font_attack_cases_are_refused_for_their_reason() {
        for (case, reason) in [
            ("font-truetype-not-woff2", "not a WOFF2 font"),
            ("font-woff2-with-trailing-payload", "length doesn't match"),
            ("font-undeclared-file", "not declared in fonts"),
            ("font-family-css-injection", "font family"),
            ("font-outside-fonts-dir", "fonts/<name>.woff2"),
            ("font-unknown-license", "license must be one of"),
            ("app-theme-undeclared-face", "don't declare"),
            ("dashboard-theme-undeclared-face", "type.faces names \"Ghost Sans\""),
            ("dashboard-theme-face-css-injection", "type.faces.display: must be a font family"),
        ] {
            let err = crate::Package::pack_dir(attack_cases().join(case))
                .and_then(|p| ThemePackContent::extract(&p).map(|_| ()))
                .expect_err(case)
                .to_string();
            assert!(err.contains(reason), "{case}: {err}");
        }
    }
}
