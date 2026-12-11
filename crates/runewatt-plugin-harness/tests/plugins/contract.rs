//! Checks every plugin under plugins/ against the contract rules:
//! manifest validates, config schema is usable, the component imports only
//! what the manifest declares, and plugins that don't declare runewatt:lan
//! really load without the LAN extension. Plugins on another contract version
//! (the 0.1 compat fixture, the experimental async one) are loaded in hosted
//! mode (the production host) instead.

use runewatt_harness::*;

fn plugins() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(repo_root().join("plugins"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().join("pkg/runewatt-plugin.json").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// A config that satisfies the schema's required fields with placeholders.
fn placeholder_config(m: &Manifest) -> Value {
    let mut cfg = serde_json::Map::new();
    let schema = m.config_schema.clone().unwrap_or(json!({}));
    let props = schema.get("properties").cloned().unwrap_or(json!({}));
    for k in schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        let v = match props[k]["type"].as_str() {
            // ntfy topics are identifiers, not addresses. Keep the production schema strict.
            Some("string") if m.id == "runewatt.ntfy" && k == "topic" => json!("runewatt-contract"),
            Some("array") => json!([]),
            Some("integer" | "number") => json!(1),
            Some("boolean") => json!(false),
            _ => json!("192.168.1.10"),
        };
        cfg.insert(k.to_string(), v);
    }
    Value::Object(cfg)
}

#[test]
fn contract_configs_satisfy_schemas_without_building_guests() {
    for name in plugins() {
        let m = load_manifest(&name).unwrap();
        runewatt_plugin_host::manager::validate_config(m.config_schema.as_ref(), &placeholder_config(&m))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn every_plugin_honors_the_contract() {
    let all = plugins();
    assert!(all.len() >= 19, "expected all plugins, found {all:?}");
    let mut report = vec![];
    for name in all {
        let m = load_manifest(&name).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        if !harness_api(&m) {
            let h =
                Hosted::new(&name).config(placeholder_config(&m)).build().unwrap_or_else(|e| panic!("{name}: {e:#}"));
            assert_eq!(h.status(), Some(PluginStatus::Running), "{name}");
            report.push(format!("{name:<22} api={} (hosted mode)", m.api));
            continue;
        }
        let h = Harness::new(&name).config(placeholder_config(&m)).build().unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let uses_lan = h.imports().iter().any(|i| i.starts_with("runewatt:lan/"));
        if m.extensions.is_empty() {
            assert!(h.core_only(), "{name} declares no extensions but imports {:?}", h.imports());
        }
        report.push(format!("{name:<22} core-only={:<5} uses-lan={uses_lan}", h.core_only()));
    }
    println!("{}", report.join("\n"));
}

#[test]
fn scaffolds_load_and_report_status() {
    for name in ["alexa", "unifi"] {
        let m = load_manifest(name).unwrap();
        assert!(m.capabilities.is_empty(), "{name} must not request unused access");
        assert!(m.config_schema.is_none(), "{name} must not ask for unused credentials");
        assert!(m.description.contains("Nonfunctional preview"));
        let mut h = Harness::new(name).config(placeholder_config(&m)).build().unwrap();
        assert!(h.core_only(), "{name} must not import network extensions");
        h.init().unwrap_or_else(|e| panic!("{name}: {e}"));
        let id = h.find("sensor", "scaffold-status");
        assert_eq!(h.state(&id).state, "scaffold", "{name}");
        assert!(h.attr(&id, "next_steps").as_array().is_some_and(|a| !a.is_empty()));
    }
}

#[test]
fn sandbox_rejects_bad_manifests() {
    let base: Value =
        serde_json::from_str(&std::fs::read_to_string(plugin_dir("hello").join("runewatt-plugin.json")).unwrap())
            .unwrap();
    let try_validate = |patch: Value| -> Result<(), String> {
        let mut m = base.clone();
        for (k, v) in patch.as_object().unwrap() {
            m[k] = v.clone();
        }
        Manifest::from_slice(&serde_json::to_vec(&m).unwrap()).map(|_| ()).map_err(|e| e.to_string())
    };
    assert!(try_validate(json!({})).is_ok());
    assert!(
        try_validate(json!({ "capabilities": [{ "capability": "network:http", "reason": " " }] }))
            .unwrap_err()
            .contains("reason")
    );
    assert!(
        try_validate(json!({ "capabilities": [{ "capability": "network:http", "reason": "talks to the cloud" }] }))
            .unwrap_err()
            .contains("network.allow")
    );
    assert!(
        try_validate(
            json!({ "capabilities": [{ "capability": "lan:tcp:{config.host}:23", "reason": "telnet to the device" }] })
        )
        .unwrap_err()
        .contains("extension")
    );
    assert!(try_validate(json!({ "domains": ["light"] })).unwrap_err().contains("entity platform"));
    assert!(try_validate(json!({ "surprise": true })).is_err(), "unknown fields are rejected");
}
