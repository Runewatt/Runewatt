//! Plugin `config_schema` (untrusted) and user config validated against it. Mirrors
//! `runewatt_plugin_host::manager::validate_config` (that crate pulls in wasmtime, which this
//! fuzz build avoids): `config_schema::check`, then jsonschema with the same linear-time
//! pattern options. Input: `{"schema": ..., "config": ...}`, or a bare schema.
#![no_main]
use libfuzzer_sys::fuzz_target;
use runewatt_pkg::config_schema;
use serde_json::{Value, json};

fuzz_target!(|data: &[u8]| {
    let Ok(v) = serde_json::from_slice::<Value>(data) else { return };
    let (schema, config) = match (v.get("schema"), v.get("config")) {
        (Some(s), Some(c)) => (s.clone(), c.clone()),
        _ => (v, json!({})),
    };
    if config_schema::check(&schema).is_err() {
        return;
    }
    let _ = config_schema::fields(&schema);
    let limit = config_schema::PATTERN_SIZE_LIMIT;
    let validator = jsonschema::options()
        .with_pattern_options(jsonschema::PatternOptions::regex().size_limit(limit).dfa_size_limit(limit))
        .build(&schema);
    if let Ok(validator) = validator {
        let _ = validator.iter_errors(&config).take(5).map(|e| e.to_string()).count();
    }
});
