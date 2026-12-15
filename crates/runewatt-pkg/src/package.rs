//! Reading, validating and writing `.rwp` archives.

use crate::error::{Error, Result};
use crate::manifest::{MANIFEST_FILE, Manifest};
use crate::sign::Signature;
use crate::util::{sha256_digest, validate_rel_path};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

/// Component-model binary header: `\0asm` + layer 1 version 0x0d.
const COMPONENT_MAGIC: [u8; 8] = [0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00];

#[derive(Debug, Clone)]
pub struct PackageLimits {
    pub max_archive_bytes: u64,
    pub max_total_uncompressed: u64,
    pub max_file_bytes: u64,
    pub max_entries: usize,
}

impl Default for PackageLimits {
    fn default() -> Self {
        PackageLimits {
            max_archive_bytes: 64 << 20,
            max_total_uncompressed: 128 << 20,
            max_file_bytes: 64 << 20,
            max_entries: 1024,
        }
    }
}

/// Archive entry holding an optional Sigstore bundle over the manifest digest.
pub const PROVENANCE_ENTRY: &str = "signatures/sigstore-bundle.json";

/// A fully validated package held in memory.
#[derive(Debug, Clone)]
pub struct Package {
    manifest: Manifest,
    manifest_bytes: Vec<u8>,
    files: BTreeMap<String, Vec<u8>>,
    signatures: Vec<Signature>,
    /// Sigstore bundle attesting the manifest digest
    /// (`signatures/sigstore-bundle.json`). Like signatures it is outside the
    /// manifest digest, so it can be added after packing. Verified by
    /// [`crate::provenance`]; never trusted on its own.
    provenance_bundle: Option<Vec<u8>>,
    digest: String,
}

impl Package {
    /// The oldest package format ([`crate::MANIFEST_FORMAT`]) that has everything this package
    /// uses, in its manifest and in the files it names, so a build that reads only an older one
    /// skips the release rather than failing on it. Catalogs list it as `format`.
    pub fn required_format(&self) -> semver::Version {
        self.manifest().required_format().max(crate::theme_pack::required_format(self.manifest(), self.files()))
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    pub fn manifest_bytes(&self) -> &[u8] {
        &self.manifest_bytes
    }
    /// Content address: `sha256:` of the manifest bytes.
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn signatures(&self) -> &[Signature] {
        &self.signatures
    }
    pub fn files(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.files
    }
    /// The component bytes. Empty for theme packs (which contain no wasm).
    pub fn wasm(&self) -> &[u8] {
        self.files.get(&self.manifest.entry).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Raw Sigstore bundle JSON embedded in the package, if any.
    pub fn provenance_bundle(&self) -> Option<&[u8]> {
        self.provenance_bundle.as_deref()
    }

    /// Embed (or replace) a Sigstore bundle. Does not change the package identity.
    pub fn set_provenance_bundle(&mut self, bundle_json: Vec<u8>) {
        self.provenance_bundle = Some(bundle_json);
    }

    pub fn add_signature(&mut self, sig: Signature) {
        self.signatures.retain(|s| s.key_id != sig.key_id);
        self.signatures.push(sig);
    }

    pub fn read_file(path: impl AsRef<Path>) -> Result<Self> {
        Self::from_bytes(&std::fs::read(path)?, &PackageLimits::default())
    }

    /// Parse and validate an archive. Rejects: symlinks, directories with
    /// content outside the manifest, path traversal, duplicate names, files not
    /// pinned by the manifest, digest mismatches, oversized or bomb-like entries,
    /// non-component wasm.
    pub fn from_bytes(bytes: &[u8], limits: &PackageLimits) -> Result<Self> {
        if bytes.len() as u64 > limits.max_archive_bytes {
            return Err(Error::Limit(format!("archive is {} bytes", bytes.len())));
        }
        let mut zip = ZipArchive::new(Cursor::new(bytes))?;
        if zip.len() > limits.max_entries {
            return Err(Error::Limit(format!("{} entries", zip.len())));
        }
        let mut manifest_bytes = None;
        let mut files = BTreeMap::new();
        let mut sig_files = Vec::new();
        let mut provenance_bundle = None;
        let mut total: u64 = 0;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let name = entry.name()?.to_string();
            if entry.is_symlink() {
                return Err(Error::Package(format!("symlink not allowed: {name}")));
            }
            if entry.is_dir() {
                validate_rel_path(name.trim_end_matches('/')).map_err(Error::Package)?;
                continue;
            }
            validate_rel_path(&name).map_err(Error::Package)?;
            if entry.enclosed_name().is_none() {
                return Err(Error::Package(format!("unsafe path: {name}")));
            }
            // Read with a hard cap, never trusting the declared size (zip bombs).
            let remaining = limits.max_total_uncompressed.saturating_sub(total);
            let cap = remaining.min(limits.max_file_bytes);
            let mut buf = Vec::new();
            (&mut entry).take(cap + 1).read_to_end(&mut buf)?;
            if buf.len() as u64 > cap {
                return Err(Error::Limit(format!("{name} exceeds size limits")));
            }
            total += buf.len() as u64;
            let dup = if name == MANIFEST_FILE {
                manifest_bytes.replace(buf).is_some()
            } else if name == PROVENANCE_ENTRY {
                provenance_bundle.replace(buf).is_some()
            } else if let Some(rest) = name.strip_prefix("signatures/") {
                if !rest.ends_with(".json") || rest.contains('/') {
                    return Err(Error::Package(format!("bad signature entry {name}")));
                }
                sig_files.push(buf);
                false
            } else {
                files.insert(name.clone(), buf).is_some()
            };
            if dup {
                return Err(Error::Package(format!("duplicate entry {name}")));
            }
        }
        let manifest_bytes = manifest_bytes.ok_or_else(|| Error::Package(format!("missing {MANIFEST_FILE}")))?;
        let manifest = Manifest::from_slice(&manifest_bytes)?;
        verify_files(&manifest, &files)?;
        crate::plugin_ui::check_files(&manifest, &files)?;
        // Lenient about common-dictionary keys: the plugin may be newer than this server.
        crate::i18n::check_package(&manifest, &files, false)?;
        let signatures = sig_files
            .iter()
            .map(|b| serde_json::from_slice(b).map_err(|e| Error::Signature(format!("malformed signature: {e}"))))
            .collect::<Result<Vec<Signature>>>()?;
        for s in &signatures {
            if !crate::sign::valid_key_id(&s.key_id) {
                return Err(Error::Signature(format!("malformed signature key_id {:?}", s.key_id)));
            }
        }
        let digest = sha256_digest(&manifest_bytes);
        Ok(Package { manifest, manifest_bytes, files, signatures, provenance_bundle, digest })
    }

    /// Build a package from a manifest and file contents. Fills in `files` digests.
    pub fn build(mut manifest: Manifest, files: BTreeMap<String, Vec<u8>>) -> Result<Self> {
        manifest.files = files.iter().map(|(k, v)| (k.clone(), sha256_digest(v))).collect();
        manifest.validate()?;
        verify_files(&manifest, &files)?;
        crate::plugin_ui::check_files(&manifest, &files)?;
        crate::i18n::check_package(&manifest, &files, true)?;
        let mut manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
        manifest_bytes.push(b'\n');
        let digest = sha256_digest(&manifest_bytes);
        Ok(Package { manifest, manifest_bytes, files, signatures: vec![], provenance_bundle: None, digest })
    }

    /// Pack a directory containing `runewatt-plugin.json` and the files it needs.
    /// Every regular file under the directory is included (except the manifest,
    /// `signatures/`, and dotfiles); symlinks are an error.
    pub fn pack_dir(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref();
        let manifest: Manifest = serde_json::from_slice(&std::fs::read(dir.join(MANIFEST_FILE))?)
            .map_err(|e| Error::Manifest(e.to_string()))?;
        let mut files = BTreeMap::new();
        collect(dir, dir, &mut files)?;
        Self::build(manifest, files)
    }

    /// Serialize deterministically (sorted entries, fixed timestamps).
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut w = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(DateTime::default())
            .unix_permissions(0o644);
        w.start_file(MANIFEST_FILE, opts)?;
        w.write_all(&self.manifest_bytes)?;
        for (name, data) in &self.files {
            // wasm compresses well, but store it if that's smaller anyway.
            w.start_file(name.as_str(), opts)?;
            w.write_all(data)?;
        }
        let mut sigs: Vec<&Signature> = self.signatures.iter().collect();
        sigs.sort_by(|a, b| a.key_id.cmp(&b.key_id));
        for s in sigs {
            w.start_file(format!("signatures/{}.json", s.key_id), opts)?;
            w.write_all(&serde_json::to_vec_pretty(s)?)?;
        }
        if let Some(b) = &self.provenance_bundle {
            w.start_file(PROVENANCE_ENTRY, opts)?;
            w.write_all(b)?;
        }
        Ok(w.finish()?.into_inner())
    }

    pub fn write_file(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::write(path, self.to_bytes()?)?;
        Ok(())
    }
}

fn verify_files(manifest: &Manifest, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    if manifest.is_theme_pack() && files.contains_key(&manifest.entry) && manifest.entry.ends_with(".wasm") {
        return Err(Error::Package("theme packs contain no wasm".into()));
    }
    for name in files.keys() {
        if !manifest.files.contains_key(name) {
            return Err(Error::Package(format!("{name} is not pinned in the manifest")));
        }
    }
    for (name, expected) in &manifest.files {
        let data = files.get(name).ok_or_else(|| Error::Package(format!("{name} listed in manifest but missing")))?;
        let actual = sha256_digest(data);
        if &actual != expected {
            return Err(Error::Digest { what: name.clone(), expected: expected.clone(), actual });
        }
    }
    if manifest.is_theme_pack() {
        return crate::theme_pack::check_files(manifest, files);
    }
    let wasm = files.get(&manifest.entry).ok_or_else(|| Error::Package(format!("entry {} missing", manifest.entry)))?;
    if wasm.len() < 8 || wasm[..8] != COMPONENT_MAGIC {
        return Err(Error::Package(format!(
            "{} is not a WebAssembly component (core modules must be componentized, e.g. build for wasm32-wasip2)",
            manifest.entry
        )));
    }
    // Structural caps before any compiler sees the bytes (v0.4: module-shape caps).
    crate::wasm_shape::check_component(wasm, &crate::wasm_shape::ShapeLimits::default())
        .map_err(|e| Error::Package(format!("{}: {e}", manifest.entry)))?;
    Ok(())
}

fn collect(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if rel == MANIFEST_FILE || rel == "signatures" {
            continue;
        }
        let ft = e.file_type()?;
        if ft.is_symlink() {
            return Err(Error::Package(format!("symlink not allowed: {rel}")));
        } else if ft.is_dir() {
            collect(root, &path, out)?;
        } else if ft.is_file() {
            validate_rel_path(&rel).map_err(Error::Package)?;
            out.insert(rel, std::fs::read(&path)?);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn fake_component() -> Vec<u8> {
        // A valid (empty) component: the header plus one custom section, so it passes the
        // module-shape check.
        let mut v = COMPONENT_MAGIC.to_vec();
        let (name, payload) = (b"runewatt-test", b"rest-of-component");
        v.push(0); // custom section id
        v.push((1 + name.len() + payload.len()) as u8);
        v.push(name.len() as u8);
        v.extend_from_slice(name);
        v.extend_from_slice(payload);
        v
    }

    pub fn sample() -> Package {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "manifest_version": 1,
            "id": "io.github.alice.demo",
            "name": "Demo",
            "version": "0.1.0",
            "api": "0.1.0",
            "domains": ["demo"],
            "icon": "assets/icon.svg",
        }))
        .unwrap();
        let mut files = BTreeMap::new();
        files.insert("plugin.wasm".to_string(), fake_component());
        files.insert("assets/icon.svg".to_string(), b"<svg/>".to_vec());
        Package::build(manifest, files).unwrap()
    }

    #[test]
    fn provenance_bundle_roundtrips_without_changing_identity() {
        let mut p = sample();
        let id = p.digest().to_string();
        let sha_before = sha256_digest(&p.to_bytes().unwrap());
        p.set_provenance_bundle(br#"{"mediaType":"application/vnd.dev.sigstore.bundle.v0.3+json"}"#.to_vec());
        let bytes = p.to_bytes().unwrap();
        let q = Package::from_bytes(&bytes, &Default::default()).unwrap();
        assert_eq!(q.digest(), id, "embedding a bundle must not change the package identity");
        assert!(q.provenance_bundle().is_some());
        assert!(q.signatures().is_empty(), "bundle is not parsed as an ed25519 signature");
        assert_ne!(sha256_digest(&bytes), sha_before);
    }

    #[test]
    fn roundtrip_is_deterministic() {
        let p = sample();
        let a = p.to_bytes().unwrap();
        let b = p.to_bytes().unwrap();
        assert_eq!(a, b);
        let q = Package::from_bytes(&a, &PackageLimits::default()).unwrap();
        assert_eq!(q.digest(), p.digest());
        assert_eq!(q.wasm(), p.wasm());
    }

    fn raw_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = ZipWriter::new(Cursor::new(Vec::new()));
        for (n, d) in entries {
            w.start_file(*n, SimpleFileOptions::default()).unwrap();
            w.write_all(d).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn rejects_traversal_and_unpinned_and_tamper() {
        let p = sample();
        let m = p.manifest_bytes().to_vec();
        let wasm = p.wasm().to_vec();
        // path traversal
        let z = raw_zip(&[(MANIFEST_FILE, &m), ("../evil", b"x")]);
        assert!(Package::from_bytes(&z, &PackageLimits::default()).is_err());
        // unpinned extra file
        let z = raw_zip(&[
            (MANIFEST_FILE, &m),
            ("plugin.wasm", &wasm),
            ("assets/icon.svg", b"<svg/>"),
            ("extra.txt", b"x"),
        ]);
        assert!(matches!(Package::from_bytes(&z, &PackageLimits::default()), Err(Error::Package(_))));
        // tampered wasm
        let mut bad = wasm.clone();
        bad.push(0);
        let z = raw_zip(&[(MANIFEST_FILE, &m), ("plugin.wasm", &bad), ("assets/icon.svg", b"<svg/>")]);
        assert!(matches!(Package::from_bytes(&z, &PackageLimits::default()), Err(Error::Digest { .. })));
    }

    #[test]
    fn rejects_bombs() {
        let p = sample();
        let big = vec![0u8; 4 << 20];
        let z = raw_zip(&[(MANIFEST_FILE, p.manifest_bytes()), ("plugin.wasm", &big)]);
        let limits = PackageLimits { max_total_uncompressed: 1 << 20, ..Default::default() };
        assert!(matches!(Package::from_bytes(&z, &limits), Err(Error::Limit(_))));
    }

    #[test]
    fn rejects_core_module() {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "manifest_version": 1, "id": "io.x.y", "name": "Y", "version": "1.0.0", "api": "0.1.0", "domains": ["y"]
        }))
        .unwrap();
        let mut files = BTreeMap::new();
        files.insert("plugin.wasm".to_string(), vec![0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]);
        assert!(Package::build(manifest, files).is_err());
    }

    /// The top-level keys of the first `"properties"` object after `"config_schema"`, in the
    /// order the text has them, read without serde_json (whose map order depends on features).
    fn declared_settings(text: &str) -> Vec<String> {
        let Some(at) = text.find("\"config_schema\"") else { return vec![] };
        let rest = &text[at..];
        let open = rest.find("\"properties\"").and_then(|p| rest[p..].find('{').map(|b| p + b)).unwrap();
        let (mut depth, mut keys, mut chars) = (0, vec![], rest[open..].char_indices().peekable());
        while let Some((_, c)) = chars.next() {
            match c {
                '{' | '[' => depth += 1,
                '}' | ']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                '"' => {
                    let mut s = String::new();
                    while let Some((_, c)) = chars.next() {
                        match c {
                            '\\' => s.extend(chars.next().map(|(_, c)| c)),
                            '"' => break,
                            c => s.push(c),
                        }
                    }
                    while chars.peek().is_some_and(|(_, c)| c.is_whitespace()) {
                        chars.next();
                    }
                    if depth == 1 && chars.peek().is_some_and(|(_, c)| *c == ':') {
                        keys.push(s);
                    }
                }
                _ => {}
            }
        }
        keys
    }

    /// `rwp pack` is built on its own (plugins/build.sh, the Dockerfile), so this crate must ask
    /// for serde_json's `preserve_order` itself: without it every package's settings came out
    /// sorted by name, and the settings form showed ecobee's password before its e-mail.
    #[test]
    fn packing_keeps_the_declared_order_of_settings() {
        let plugins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let list: serde_json::Value =
            serde_json::from_slice(&std::fs::read(plugins.join("release-plugins.json")).unwrap()).unwrap();
        let mut checked = 0;
        for name in list["integrations"].as_array().unwrap() {
            let dir = plugins.join(name.as_str().unwrap()).join("pkg");
            let text = std::fs::read_to_string(dir.join(MANIFEST_FILE)).unwrap();
            let declared = declared_settings(&text);
            if declared.len() < 2 {
                continue;
            }
            let manifest: Manifest = serde_json::from_str(&text).unwrap();
            let mut files = BTreeMap::new();
            collect(&dir, &dir, &mut files).unwrap();
            files.insert(manifest.entry.clone(), fake_component());
            let packed = Package::build(manifest, files).unwrap().to_bytes().unwrap();
            let back = Package::from_bytes(&packed, &Default::default()).unwrap();
            let schema = back.manifest().config_schema.as_ref().unwrap();
            let keys: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
            assert_eq!(keys, declared.iter().collect::<Vec<_>>(), "{name}: settings out of order after packing");
            assert_eq!(declared_settings(std::str::from_utf8(back.manifest_bytes()).unwrap()), declared, "{name}");
            checked += 1;
        }
        assert!(checked > 40, "{checked} manifests checked");
    }
}
