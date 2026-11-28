//! Config JSON-schema from a (malicious) manifest: does validation terminate, stay off the
//! network/filesystem, and not blow the stack?
use runewatt_plugin_host::manager::validate_config;
use serde_json::json;
use std::time::Instant;

fn run(name: &str, schema: serde_json::Value, config: serde_json::Value) {
    let t = Instant::now();
    let r = validate_config(Some(&schema), &config);
    println!("{name:28} {:>8.1?}  -> {:?}", t.elapsed(), r.map_err(|e| e.to_string().chars().take(140).collect::<String>()));
}

#[test]
fn schemas() {
    run("remote $ref http", json!({"$ref": "http://169.254.169.254/latest/meta-data/"}), json!({}));
    run("remote $ref file", json!({"$ref": "file:///etc/passwd"}), json!({}));
    run("self $ref #", json!({"$ref": "#"}), json!({}));
    run("mutual $ref", json!({"$defs": {"a": {"$ref": "#/$defs/b"}, "b": {"$ref": "#/$defs/a"}}, "$ref": "#/$defs/a"}), json!({}));
    run("allOf self", json!({"allOf": [{"$ref": "#"}]}), json!({"x": 1}));
    run("props self, deep cfg", json!({"additionalProperties": {"$ref": "#"}}),
        serde_json::from_str(&format!("{}{}", "{\"a\":".repeat(120), format!("1{}", "}".repeat(120)))).unwrap());
    // Catastrophic backtracking pattern with a long default (fancy-regex, backtrack limit 1e6).
    let evil = "(a|a)*b";
    let mut props = serde_json::Map::new();
    for i in 0..200 {
        props.insert(format!("p{i}"), json!({"type": "string", "pattern": evil}));
    }
    let cfg: serde_json::Map<String, serde_json::Value> = (0..200).map(|i| (format!("p{i}"), json!("a".repeat(5000)))).collect();
    run("200x (a|a)*b on 5k", json!({"properties": props}), serde_json::Value::Object(cfg));
    let lookahead = "^(?=(a+)+$)b";
    let mut props = serde_json::Map::new();
    for i in 0..200 {
        props.insert(format!("p{i}"), json!({"type": "string", "pattern": lookahead}));
    }
    let cfg: serde_json::Map<String, serde_json::Value> = (0..200).map(|i| (format!("p{i}"), json!(format!("{}!", "a".repeat(30))))).collect();
    run("200x lookahead (a+)+", json!({"properties": props}), serde_json::Value::Object(cfg));
    // uniqueItems O(n^2) on an attacker-chosen default.
    let arr: Vec<serde_json::Value> = (0..20000).map(|i| json!({"k": i})).collect();
    run("uniqueItems 20k objects", json!({"properties": {"a": {"uniqueItems": true}}}), json!({"a": arr}));
}
