//! Proof for L2 in review4/plugin-host.md: `secret_fields` only looks at a top-level
//! property's own `format` and name, so ESPHome's `encryption_keys` (an array whose items are
//! `format: "password"`) is returned in clear to `plugins:manage` callers.
//!
//! Belongs in: crates/runewatt-server/tests/ (e.g. crates/runewatt-server/tests/review4_l2.rs).
//! Pure functions over the shipped manifest: no server, no sockets, no plugins.
//!
//! Today: FAILS. After the fix: passes.

use runewatt_server::plugins::{redact_config, secret_fields};
use serde_json::json;

#[test]
fn esphome_per_device_keys_are_write_only() {
    let m: runewatt_pkg::Manifest =
        serde_json::from_slice(include_bytes!("../../../plugins/esphome/pkg/runewatt-plugin.json")).unwrap();
    let secrets = secret_fields(&m);
    let config = json!({
        "hosts": ["192.168.1.40"],
        "encryption_keys": ["ratgdov25i-1a2b3c=px7tsbK3C7bpXHr2OevEV2ZMg/FrNBw2+O2pNPbedtA="],
        "encryption_key": "fallback-key",
        "password": "legacy",
    });
    let (shown, set) = redact_config(config, &secrets);
    assert!(shown.get("encryption_key").is_none());
    assert!(shown.get("password").is_none());
    assert!(
        shown.get("encryption_keys").is_none(),
        "per-device ESPHome keys are shown to plugins:manage: {shown}"
    );
    assert_eq!(set["encryption_keys"], json!(true));
}
