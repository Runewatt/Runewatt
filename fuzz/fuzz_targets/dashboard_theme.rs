//! Dashboard themes (theme packs are shared online): the Rust validator used at pack, install
//! and save, plus section/card overrides and asset rewriting.
#![no_main]
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

fuzz_target!(|data: &[u8]| {
    let Ok(v) = serde_json::from_slice::<Value>(data) else { return };
    let files = vec!["assets/bg.png".to_string(), "assets/b.webp".to_string()];
    let checked = runewatt_pkg::dashboard_theme::validate_theme(&v, Some(&files));
    let _ = runewatt_pkg::dashboard_theme::validate_theme(&v, None);
    let _ = runewatt_pkg::dashboard_theme::validate_override(&v, "sections[0]");
    let _ = format!("{checked:?}");
    let mut t = v.clone();
    let map = [("assets/bg.png".to_string(), "/api/runewatt/theme-assets/x".to_string())].into_iter().collect();
    runewatt_pkg::dashboard_theme::rewrite_assets(&mut t, &map);
    if let Value::String(s) = &v {
        let _ = runewatt_pkg::dashboard_theme::normalize_hex(s, true);
        let _ = runewatt_pkg::dashboard_theme::valid_asset_ref(s);
        let _ = runewatt_pkg::dashboard_theme::contrast(s, "#ffffff");
    }
});
