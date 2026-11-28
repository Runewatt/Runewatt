//! Dashboards (saved by users with `dashboards:write`, shipped as templates in theme packs):
//! the validator, action extraction, value-text templates and card sources.
#![no_main]
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = runewatt_pkg::dashboard::check_template(s);
        let _ = runewatt_pkg::dashboard::parse_source(s);
        let _ = runewatt_pkg::dashboard::valid_entity_id(s);
        let _ = runewatt_pkg::dashboard::valid_theme_ref(s);
        let _ = runewatt_pkg::dashboard::is_sensitive_service(s);
    }
    let Ok(v) = serde_json::from_slice::<Value>(data) else { return };
    let _ = runewatt_pkg::dashboard::dashboard_actions(&v);
    if let Ok(clean) = runewatt_pkg::dashboard::validate_dashboard(&v) {
        // Validation is idempotent: a cleaned dashboard validates to itself.
        let again = runewatt_pkg::dashboard::validate_dashboard(&clean).expect("cleaned dashboard must validate");
        assert_eq!(again, clean, "validate_dashboard is not idempotent");
        let _ = runewatt_pkg::dashboard::dashboard_actions(&clean);
    }
});
