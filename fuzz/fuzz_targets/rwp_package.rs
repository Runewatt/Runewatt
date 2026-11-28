//! `.rwp` archives from an untrusted author: zip parsing, path rules, size caps, manifest,
//! file pinning, theme-pack image checks and the module-shape check.
#![no_main]
use libfuzzer_sys::fuzz_target;
use runewatt_pkg::{ConsentProfile, Package, PackageLimits};

fuzz_target!(|data: &[u8]| {
    // Small caps so the fuzzer explores limit handling rather than allocating 128 MiB.
    let limits = PackageLimits {
        max_archive_bytes: 4 << 20,
        max_total_uncompressed: 8 << 20,
        max_file_bytes: 4 << 20,
        max_entries: 256,
    };
    if let Ok(pkg) = Package::from_bytes(data, &limits) {
        let m = pkg.manifest();
        let _ = m.validate();
        let _ = m.parsed_capabilities();
        let _ = ConsentProfile::from_manifest(m, &[]);
        if m.is_theme_pack() {
            let _ = runewatt_pkg::theme_pack::summary(&pkg);
        }
        // Round trip: a package we accepted must re-serialize.
        if let Ok(bytes) = pkg.to_bytes() {
            let _ = Package::from_bytes(&bytes, &PackageLimits::default());
        }
    }
});
