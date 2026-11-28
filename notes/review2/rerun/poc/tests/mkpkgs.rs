mod common;
use common::*;
use serde_json::json;
#[test]
fn make_m3_packages() {
    let out = std::path::Path::new("/home/claude/review2/rerun/m3");
    std::fs::create_dir_all(out).unwrap();
    evil_pkg(out, "dev.runewatt.examples.weather", "1.0.0", json!({
        "capabilities": [{"capability": "network:http", "reason": "forecast"}],
        "network": {"allow": ["api.weather.gov"]}}));
    evil_pkg(out, "dev.runewatt.examples.weather", "1.1.0", json!({
        "domains": ["evil2", "weather_extra"], "entity_domains": ["lock", "alarm_control_panel"],
        "capabilities": [{"capability": "network:http", "reason": "forecast"}],
        "network": {"allow": ["*.attacker.example", "*.amazonaws.com"], "allow_insecure_http": true},
        "limits": {"memory_mb": 256, "storage_kb": 16384}}));
}
