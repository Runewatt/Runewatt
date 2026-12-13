//! v0.2-rerun L-A: config validation cost must be bounded by construction (linear-time
//! pattern engine, size caps), not just abandoned after a timeout while a thread keeps
//! burning CPU.

use runewatt_plugin_host::manager::{MAX_CONFIG_BYTES, validate_config};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};

/// The worst schema the safe subset allows for CPU: as many settings as fit the schema cap, each with a 256-char
/// pattern that is pathological for a backtracking engine, validated against a config at
/// the 64 KiB size cap made of strings designed not to match.
#[test]
fn worst_case_allowed_schema_validates_quickly() {
    // `(a|a?)+` style nesting is exponential for backtracking engines, linear here.
    let unit = "(a|a?)+";
    let mut pat = String::from("^");
    while pat.len() + unit.len() + 2 <= 256 {
        pat.push_str(unit);
    }
    pat.push_str("b$");
    assert!(pat.len() <= 256);

    // As many such settings as the schema size cap allows.
    let mut props = Map::new();
    for i in 0..runewatt_pkg::config_schema::MAX_PROPERTIES {
        props.insert(format!("p{i}"), json!({"type": "string", "pattern": pat}));
        let size = serde_json::to_vec(&json!({"type": "object", "properties": props})).unwrap().len();
        if size > runewatt_pkg::config_schema::MAX_SCHEMA_BYTES {
            props.remove(&format!("p{i}"));
            break;
        }
    }
    let n = props.len();
    assert!(n >= 40, "{n} settings");
    let schema = json!({"type": "object", "properties": props});
    runewatt_pkg::config_schema::check(&schema).expect("pattern is in the allowed subset");

    // Fill the config right up to the size cap with near-miss strings.
    let per = (MAX_CONFIG_BYTES - n * 16) / n;
    let mut cfg = Map::new();
    for i in 0..n {
        cfg.insert(format!("p{i}"), Value::String("a".repeat(per)));
    }
    let config = Value::Object(cfg);
    assert!(serde_json::to_vec(&config).unwrap().len() <= MAX_CONFIG_BYTES);

    let t = Instant::now();
    let r = validate_config(Some(&schema), &config);
    let took = t.elapsed();
    eprintln!(
        "worst-case config validation: {took:?} ({} bytes of config)",
        serde_json::to_vec(&config).unwrap().len()
    );
    assert!(r.is_err(), "strings must fail the pattern");
    // Debug build, loaded machine: generous ceiling, still far below the 5.5 s seen with
    // fancy-regex and the 2 s timeout backstop.
    assert!(took < Duration::from_millis(1500), "validation took {took:?}");
}

#[test]
fn backtracking_pattern_is_refused_before_matching() {
    let schema = json!({"type": "object", "properties": {"x": {"type": "string", "pattern": r"^(?=(a+)+b)\1*$", "default": "aaaa"}}});
    let t = Instant::now();
    let e = validate_config(Some(&schema), &json!({"x": "a".repeat(60)})).unwrap_err();
    assert!(t.elapsed() < Duration::from_millis(100));
    assert!(e.to_string().contains("not allowed"), "{e}");
}

/// A config that only lacks required settings is a plugin not set up yet, which the server
/// logs calmly; anything else wrong with it is still invalid.
#[test]
fn missing_required_settings_mean_not_set_up_yet() {
    use runewatt_plugin_host::HostError;
    let schema = json!({
        "type": "object",
        "required": ["host", "key"],
        "properties": {"host": {"type": "string"}, "key": {"type": "string"}}
    });
    let unset = validate_config(Some(&schema), &json!({}));
    assert!(matches!(&unset, Err(HostError::Unset(m)) if m.contains("\"host\" is a required property")), "{unset:?}");
    assert!(unset.unwrap_err().to_string().starts_with("not set up yet: "));
    let wrong = validate_config(Some(&schema), &json!({"host": 5}));
    assert!(matches!(wrong, Err(HostError::Config(_))), "{wrong:?}");
    assert!(validate_config(Some(&schema), &json!({"host": "10.0.0.2", "key": "k"})).is_ok());
}
