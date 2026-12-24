//! Fonts carried by theme packs (`fonts/*.woff2`).
//!
//! A theme pack may ship a few typefaces for its app themes. The manifest declares each family
//! with its license and files:
//!
//! ```json
//! "fonts": [{ "family": "Michroma", "license": "OFL-1.1", "license_file": "fonts/michroma-ofl.txt",
//!             "source": "https://fonts.google.com/specimen/Michroma",
//!             "files": [{ "path": "fonts/michroma-latin-400.woff2", "weight": 400 }] }]
//! ```
//!
//! An app theme then names a family in `font.faces` (`display`, `body`, `numbers`, `mono`), next to
//! the built-in `font.display`, `font.body` and `font.mono` choices it falls back to. A dashboard
//! theme in the same pack does the same in `type.faces`, next to `type.display`, `type.body` and
//! `type.mono`.
//!
//! Fonts are parsed by the browser's font sanitizer, never by the server, so the checks here keep
//! them few, small, licensed and honestly what they claim to be:
//! * WOFF2 only, the header checked (signature, flavor, declared length equal to the file's,
//!   a bounded decompressed size, no private data block); no other font formats or collections;
//! * at most [`MAX_FAMILIES`] families and [`MAX_FONT_FILES`] files, each at most
//!   [`MAX_FONT_FILE_BYTES`], [`MAX_FONT_TOTAL_BYTES`] in all;
//! * every family has a license from [`LICENSES`] and its text in the pack (`fonts/*.txt`);
//! * paths are flat names under `fonts/`, each declared once, and nothing undeclared is shipped;
//! * family names are plain (letters, digits, spaces and dashes), so they can't break out of a
//!   CSS string, and a theme can only name a family its pack declares.

use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_FAMILIES: usize = 8;
pub const MAX_FONT_FILES: usize = 16;
pub const MAX_FONT_FILE_BYTES: usize = 256 << 10;
pub const MAX_FONT_TOTAL_BYTES: usize = 1 << 20;
pub const MAX_LICENSE_BYTES: usize = 64 << 10;
/// The decompressed font a WOFF2 header may promise.
pub const MAX_SFNT_BYTES: u32 = 8 << 20;
/// Licenses a pack font may carry (SPDX ids): all let the font be bundled and served.
pub const LICENSES: &[&str] = &["OFL-1.1", "Apache-2.0", "MIT", "MIT-0", "CC0-1.0", "Ubuntu-font-1.0"];
/// Where a theme can use a pack face (`font.faces`, `type.faces`). `mono` sets eyebrows,
/// captions and code tags, which keep the theme's other faces when it has none.
pub const FACE_SLOTS: &[&str] = &["display", "body", "numbers", "mono"];

/// One typeface family in a theme pack's manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontFamily {
    /// The name app themes use in `font.faces` (letters, digits, spaces and dashes).
    pub family: String,
    /// SPDX id, one of [`LICENSES`].
    pub license: String,
    /// The license text in the pack: `fonts/<name>.txt`.
    pub license_file: String,
    /// Where the font came from (for people; not fetched).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub files: Vec<FontFile>,
}

/// One WOFF2 file of a family: a weight (or a variable range) and a style.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontFile {
    /// `fonts/<name>.woff2`
    pub path: String,
    /// `400`, or `[100, 900]` for a variable font.
    #[serde(default)]
    pub weight: FontWeight,
    #[serde(default)]
    pub style: FontStyle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FontWeight {
    One(u16),
    Range([u16; 2]),
}

impl Default for FontWeight {
    fn default() -> Self {
        FontWeight::One(400)
    }
}

impl FontWeight {
    /// As a CSS `font-weight` descriptor: `400` or `100 900`.
    pub fn css(self) -> String {
        match self {
            FontWeight::One(w) => w.to_string(),
            FontWeight::Range([lo, hi]) => format!("{lo} {hi}"),
        }
    }
    fn valid(self) -> bool {
        let ok = |w: u16| (1..=1000).contains(&w);
        match self {
            FontWeight::One(w) => ok(w),
            FontWeight::Range([lo, hi]) => ok(lo) && ok(hi) && lo < hi,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontStyle {
    #[default]
    Normal,
    Italic,
}

impl FontStyle {
    pub fn css(self) -> &'static str {
        match self {
            FontStyle::Normal => "normal",
            FontStyle::Italic => "italic",
        }
    }
}

/// A family name app themes and CSS can carry safely: 1–40 letters, digits, spaces and dashes,
/// starting with a letter or digit and not ending in a space.
pub fn valid_family(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && b[0].is_ascii_alphanumeric()
        && !s.ends_with(' ')
        && !s.contains("  ")
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b' ' || *c == b'-')
}

/// `fonts/<name>.<ext>`: one flat, plain file name.
fn font_path(path: &str, ext: &str) -> bool {
    let Some(name) = path.strip_prefix("fonts/").and_then(|n| n.strip_suffix(ext)) else { return false };
    !name.is_empty()
        && name.len() <= 64
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_' || c == b'.')
}

/// Every file the fonts declare: font files and license texts.
pub fn declared_paths(fonts: &[FontFamily]) -> impl Iterator<Item = &String> {
    fonts.iter().flat_map(|f| std::iter::once(&f.license_file).chain(f.files.iter().map(|x| &x.path)))
}

/// Manifest-level rules (called from the theme-pack manifest check).
pub fn validate_manifest(fonts: &[FontFamily]) -> std::result::Result<(), String> {
    if fonts.len() > MAX_FAMILIES {
        return Err(format!("at most {MAX_FAMILIES} font families"));
    }
    let files: usize = fonts.iter().map(|f| f.files.len()).sum();
    if files > MAX_FONT_FILES {
        return Err(format!("at most {MAX_FONT_FILES} font files"));
    }
    let mut families = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for f in fonts {
        if !valid_family(&f.family) {
            return Err(format!("font family {:?} must be 1–40 letters, digits, single spaces or dashes", f.family));
        }
        if !families.insert(f.family.to_ascii_lowercase()) {
            return Err(format!("font family {:?} is declared twice", f.family));
        }
        if !LICENSES.contains(&f.license.as_str()) {
            return Err(format!("font family {:?}: license must be one of {}", f.family, LICENSES.join(", ")));
        }
        if !font_path(&f.license_file, ".txt") {
            return Err(format!("font family {:?}: license_file must be fonts/<name>.txt", f.family));
        }
        if f.source.as_ref().is_some_and(|s| s.len() > 200 || s.chars().any(char::is_control)) {
            return Err(format!("font family {:?}: source must be at most 200 plain characters", f.family));
        }
        if f.files.is_empty() {
            return Err(format!("font family {:?} has no files", f.family));
        }
        let mut faces = BTreeSet::new();
        for file in &f.files {
            if !font_path(&file.path, ".woff2") {
                return Err(format!("font file {:?} must be fonts/<name>.woff2 (lowercase)", file.path));
            }
            if !paths.insert(file.path.as_str()) {
                return Err(format!("font file {} is declared twice", file.path));
            }
            if !file.weight.valid() {
                return Err(format!("{}: weight must be 1–1000, or a rising [low, high] range", file.path));
            }
            if !faces.insert((file.weight.css(), file.style)) {
                return Err(format!("font family {:?} has two files for one weight and style", f.family));
            }
        }
    }
    // A license file can be shared between families; a font file can't double as one.
    for f in fonts {
        if paths.contains(f.license_file.as_str()) {
            return Err(format!("{} is both a font and a license", f.license_file));
        }
    }
    Ok(())
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

/// Check a WOFF2 file's header (W3C WOFF2 §3) without decompressing it.
pub fn check_woff2(path: &str, b: &[u8]) -> Result<()> {
    let bad = |why: &str| Err(Error::Package(format!("{path}: {why}")));
    if b.len() > MAX_FONT_FILE_BYTES {
        return Err(Error::Limit(format!("{path}: font files are limited to {} KiB", MAX_FONT_FILE_BYTES >> 10)));
    }
    if b.len() < 48 || &b[..4] != b"wOF2" {
        return bad("not a WOFF2 font (only WOFF2 fonts are allowed in theme packs)");
    }
    let flavor = be32(b, 4);
    if !matches!(flavor, 0x0001_0000 | 0x4F54_544F | 0x7472_7565) {
        return bad("not a single TrueType or OpenType font (collections are not allowed)");
    }
    if be32(b, 8) as usize != b.len() {
        return bad("the header's length doesn't match the file");
    }
    let tables = be16(b, 12);
    if tables == 0 || tables > 64 {
        return bad("a font has 1 to 64 tables");
    }
    if be16(b, 14) != 0 {
        return bad("reserved header field is not zero");
    }
    let sfnt = be32(b, 16);
    if sfnt == 0 || sfnt > MAX_SFNT_BYTES {
        return bad("the decompressed font would be larger than 8 MiB");
    }
    let compressed = be32(b, 20) as usize;
    if compressed == 0 || compressed >= b.len() {
        return bad("the compressed font data doesn't fit the file");
    }
    let (meta_at, meta_len) = (be32(b, 28) as usize, be32(b, 32) as usize);
    if meta_len > 0 && meta_at.checked_add(meta_len).is_none_or(|end| meta_at < 48 || end > b.len()) {
        return bad("the metadata block is outside the file");
    }
    if be32(b, 40) != 0 || be32(b, 44) != 0 {
        return bad("fonts in theme packs carry no private data block");
    }
    Ok(())
}

/// Content checks on every package parse: every declared file is present, in size, a WOFF2 font
/// or a readable license text.
pub fn check_files(fonts: &[FontFamily], files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    let missing = |p: &str| Error::Package(format!("{p} listed in fonts but missing"));
    let mut total = 0usize;
    for f in fonts {
        let text = files.get(&f.license_file).ok_or_else(|| missing(&f.license_file))?;
        if text.len() > MAX_LICENSE_BYTES {
            return Err(Error::Limit(format!("{}: license texts are limited to 64 KiB", f.license_file)));
        }
        let text = std::str::from_utf8(text)
            .map_err(|_| Error::Package(format!("{}: license text must be UTF-8", f.license_file)))?;
        if text.trim().is_empty() {
            return Err(Error::Package(format!("{}: license text is empty", f.license_file)));
        }
        if f.license == "OFL-1.1" && !text.contains("Open Font License") {
            return Err(Error::Package(format!("{}: not the SIL Open Font License text", f.license_file)));
        }
        for file in &f.files {
            let b = files.get(&file.path).ok_or_else(|| missing(&file.path))?;
            check_woff2(&file.path, b)?;
            total += b.len();
        }
    }
    if total > MAX_FONT_TOTAL_BYTES {
        return Err(Error::Limit(format!("fonts are limited to {} KiB per pack", MAX_FONT_TOTAL_BYTES >> 10)));
    }
    Ok(())
}

/// The pack families a theme names: an app theme's `font.faces` or a dashboard theme's `type.faces`.
pub fn theme_faces(theme: &Value) -> Vec<&str> {
    let mut out: Vec<&str> = [&theme["font"]["faces"], &theme["type"]["faces"]]
        .into_iter()
        .filter_map(Value::as_object)
        .flat_map(|faces| faces.values().filter_map(Value::as_str))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A theme may only name families its pack declares.
pub fn check_theme_faces(path: &str, theme: &Value, fonts: &[FontFamily]) -> Result<()> {
    let key = if theme["type"]["faces"].is_object() { "type.faces" } else { "font.faces" };
    for name in theme_faces(theme) {
        if !fonts.iter().any(|f| f.family == name) {
            return Err(Error::Package(format!("{path}: {key} names {name:?}, which the pack's fonts don't declare")));
        }
    }
    Ok(())
}

/// One font file ready to serve: its id is the sha256 of the bytes.
#[derive(Debug, Clone)]
pub struct PackFont {
    pub family: String,
    pub weight: String,
    pub style: &'static str,
    pub id: String,
    pub bytes: Vec<u8>,
}

/// The served faces of a pack's fonts.
pub fn extract(fonts: &[FontFamily], files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<PackFont>> {
    check_files(fonts, files)?;
    let mut out = Vec::new();
    for f in fonts {
        for file in &f.files {
            let bytes = files[&file.path].clone();
            let id = crate::util::sha256_digest(&bytes).trim_start_matches("sha256:").to_owned();
            out.push(PackFont {
                family: f.family.clone(),
                weight: file.weight.css(),
                style: file.style.css(),
                id,
                bytes,
            });
        }
    }
    Ok(out)
}

/// One face of a pack's font, for the browser to load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PackFace {
    pub family: String,
    /// A CSS `font-weight` descriptor: `400`, or `100 900` for a variable font.
    pub weight: String,
    #[cfg_attr(feature = "ts", ts(type = "'normal' | 'italic'"))]
    pub style: &'static str,
    /// The sha256 of the WOFF2 file, to ask for it by.
    pub font_id: String,
}

/// The faces a theme uses.
pub fn faces_for(theme: &Value, fonts: &[PackFont]) -> Vec<PackFace> {
    let names = theme_faces(theme);
    fonts
        .iter()
        .filter(|f| names.contains(&f.family.as_str()))
        .map(|f| PackFace { family: f.family.clone(), weight: f.weight.clone(), style: f.style, font_id: f.id.clone() })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A WOFF2 header for a file of `len` bytes (the rest zeros).
    fn woff2(len: usize) -> Vec<u8> {
        let mut b = vec![0u8; len];
        b[..4].copy_from_slice(b"wOF2");
        b[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        b[8..12].copy_from_slice(&(len as u32).to_be_bytes());
        b[12..14].copy_from_slice(&12u16.to_be_bytes());
        b[16..20].copy_from_slice(&((len * 2) as u32).to_be_bytes());
        b[20..24].copy_from_slice(&((len - 100) as u32).to_be_bytes());
        b
    }

    fn family(json: Value) -> FontFamily {
        serde_json::from_value(json).unwrap()
    }

    fn good() -> Vec<FontFamily> {
        vec![family(json!({
            "family": "Panel Sans", "license": "OFL-1.1", "license_file": "fonts/ofl.txt",
            "source": "https://example.com/panel-sans",
            "files": [{"path": "fonts/panel-400.woff2", "weight": 400},
                      {"path": "fonts/panel-var.woff2", "weight": [100, 900], "style": "italic"}],
        }))]
    }

    fn good_files() -> BTreeMap<String, Vec<u8>> {
        BTreeMap::from([
            ("fonts/ofl.txt".into(), b"SIL Open Font License, Version 1.1".to_vec()),
            ("fonts/panel-400.woff2".into(), woff2(2000)),
            ("fonts/panel-var.woff2".into(), woff2(3000)),
        ])
    }

    #[test]
    fn accepts_and_serves_good_fonts() {
        let fonts = good();
        validate_manifest(&fonts).unwrap();
        let out = extract(&fonts, &good_files()).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!((out[1].weight.as_str(), out[1].style), ("100 900", "italic"));
        assert_eq!(out[0].id.len(), 64);
        let theme = json!({"font": {"faces": {"display": "Panel Sans", "numbers": "Panel Sans"}}});
        check_theme_faces("t.json", &theme, &fonts).unwrap();
        let faces = faces_for(&theme, &out);
        assert_eq!(faces.len(), 2);
        assert_eq!(faces[0].family, "Panel Sans");
        assert!(faces_for(&json!({"font": {"display": "wide"}}), &out).is_empty());
    }

    #[test]
    fn refuses_bad_manifests() {
        let with = |f: &dyn Fn(&mut FontFamily)| {
            let mut fonts = good();
            f(&mut fonts[0]);
            validate_manifest(&fonts)
        };
        assert!(with(&|f| f.family = "Panel\"; } body {".into()).is_err());
        assert!(with(&|f| f.family = String::new()).is_err());
        assert!(with(&|f| f.family = "Trailing ".into()).is_err());
        assert!(with(&|f| f.license = "Proprietary".into()).is_err());
        assert!(with(&|f| f.license_file = "LICENSE".into()).is_err());
        assert!(with(&|f| f.license_file = "fonts/../ofl.txt".into()).is_err());
        assert!(with(&|f| f.files[0].path = "assets/panel.woff2".into()).is_err());
        assert!(with(&|f| f.files[0].path = "fonts/sub/panel.woff2".into()).is_err());
        assert!(with(&|f| f.files[0].path = "fonts/panel.ttf".into()).is_err());
        assert!(with(&|f| f.files[0].path = "fonts/../panel.woff2".into()).is_err());
        assert!(with(&|f| f.files[0].path = "fonts/.hidden.woff2".into()).is_err());
        assert!(with(&|f| f.files[0].weight = FontWeight::One(0)).is_err());
        assert!(with(&|f| f.files[1].weight = FontWeight::Range([900, 100])).is_err());
        assert!(with(&|f| f.files[1].path = f.files[0].path.clone()).is_err());
        assert!(with(&|f| f.files.clear()).is_err());
        assert!(with(&|f| f.license_file = f.files[0].path.replace(".woff2", ".txt")).is_ok());
        let mut twice = good();
        twice.push(twice[0].clone());
        twice[1].family = "panel sans".into();
        assert!(validate_manifest(&twice).unwrap_err().contains("declared twice"));
        assert!(
            serde_json::from_value::<FontFamily>(json!({"family": "X", "license": "MIT",
            "license_file": "fonts/x.txt", "files": [], "url": "https://example.com"}))
            .is_err()
        );
    }

    type Files = BTreeMap<String, Vec<u8>>;

    #[test]
    fn refuses_bad_files() {
        let fonts = good();
        let with = |f: &dyn Fn(&mut Files)| {
            let mut files = good_files();
            f(&mut files);
            check_files(&fonts, &files)
        };
        assert!(with(&|_| {}).is_ok());
        // Not WOFF2: a TrueType file, WOFF 1, a PNG.
        assert!(with(&|m| m.get_mut("fonts/panel-400.woff2").unwrap()[..4].copy_from_slice(b"\0\x01\0\0")).is_err());
        assert!(with(&|m| m.get_mut("fonts/panel-400.woff2").unwrap()[..4].copy_from_slice(b"wOFF")).is_err());
        assert!(with(&|m| m.get_mut("fonts/panel-400.woff2").unwrap()[..4].copy_from_slice(b"\x89PNG")).is_err());
        // A collection, a lying length, trailing bytes, a private block, a huge promise.
        assert!(with(&|m| m.get_mut("fonts/panel-400.woff2").unwrap()[4..8].copy_from_slice(b"ttcf")).is_err());
        assert!(with(&|m| m.get_mut("fonts/panel-400.woff2").unwrap().extend_from_slice(b"payload")).is_err());
        assert!(
            with(&|m| m.get_mut("fonts/panel-400.woff2").unwrap()[44..48].copy_from_slice(&8u32.to_be_bytes()))
                .is_err()
        );
        assert!(
            with(&|m| m.get_mut("fonts/panel-400.woff2").unwrap()[16..20].copy_from_slice(&u32::MAX.to_be_bytes()))
                .is_err()
        );
        assert!(
            with(&|m| m.get_mut("fonts/panel-400.woff2").unwrap()[28..36].copy_from_slice(&[0, 0, 0, 60, 0, 1, 0, 0]))
                .is_err()
        );
        assert!(with(&|m| m.get_mut("fonts/panel-400.woff2").unwrap().truncate(20)).is_err());
        // Too big, one file and in all.
        assert!(with(&|m| *m.get_mut("fonts/panel-400.woff2").unwrap() = woff2(MAX_FONT_FILE_BYTES + 1)).is_err());
        let big = good_files();
        let mut many = good();
        let mut files = big.clone();
        for i in 0..5 {
            let path = format!("fonts/f{i}.woff2");
            files.insert(path.clone(), woff2(MAX_FONT_FILE_BYTES - 10));
            many.push(family(json!({"family": format!("F{i}"), "license": "OFL-1.1",
                "license_file": "fonts/ofl.txt", "files": [{"path": path}]})));
        }
        validate_manifest(&many).unwrap();
        assert!(matches!(check_files(&many, &files), Err(Error::Limit(_))));
        // Missing files, a license that isn't the OFL, a binary license.
        assert!(with(&|m| drop(m.remove("fonts/panel-var.woff2"))).is_err());
        assert!(with(&|m| drop(m.remove("fonts/ofl.txt"))).is_err());
        assert!(with(&|m| *m.get_mut("fonts/ofl.txt").unwrap() = b"All rights reserved.".to_vec()).is_err());
        assert!(with(&|m| *m.get_mut("fonts/ofl.txt").unwrap() = vec![0xff, 0xfe, 0]).is_err());
    }

    #[test]
    fn themes_name_only_declared_families() {
        let theme = json!({"font": {"faces": {"body": "Other Sans"}}});
        assert!(check_theme_faces("t.json", &theme, &good()).is_err());
        // A mono face is checked the same way, in app and dashboard themes.
        assert!(check_theme_faces("t.json", &json!({"font": {"faces": {"mono": "Other Mono"}}}), &good()).is_err());
        assert!(check_theme_faces("t.json", &json!({"type": {"faces": {"mono": "Other Mono"}}}), &good()).is_err());
        assert!(check_theme_faces("t.json", &json!({"font": {"display": "wide"}}), &[]).is_ok());
    }
}
