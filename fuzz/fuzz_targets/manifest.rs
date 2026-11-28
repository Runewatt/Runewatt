//! `runewatt-plugin.json` manifests: parsing, validation, capability grammar, consent diffs.
#![no_main]
use libfuzzer_sys::fuzz_target;
use runewatt_pkg::{ConsentProfile, Manifest};

fuzz_target!(|data: &[u8]| {
    let Ok(m) = Manifest::from_slice(data) else { return };
    let _ = m.validate();
    let _ = m.parsed_capabilities();
    let _ = m.sensitive_entity_domains();
    let _ = m.allows_own_event("x_y");
    let _ = m.package_ref();
    if m.is_theme_pack() {
        let _ = runewatt_pkg::theme_pack::validate_manifest(&m);
    }
    let approved: Vec<String> = m.capabilities.iter().map(|c| c.capability.clone()).collect();
    let p = ConsentProfile::from_manifest(&m, &approved);
    let _ = p.diff(&m);
    if let Some(schema) = &m.config_schema {
        if runewatt_pkg::config_schema::check(schema).is_ok() {
            let _ = runewatt_pkg::config_schema::fields(schema);
        }
    }
});
