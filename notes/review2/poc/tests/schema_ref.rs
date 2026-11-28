use runewatt_plugin_host::manager::validate_config;
use serde_json::json;
#[test]
fn mutual_ref() {
    let which = std::env::var("CASE").unwrap_or_default();
    let schema = match which.as_str() {
        "mutual" => json!({"$defs": {"a": {"$ref": "#/$defs/b"}, "b": {"$ref": "#/$defs/a"}}, "$ref": "#/$defs/a"}),
        "allof" => json!({"allOf": [{"$ref": "#"}]}),
        _ => json!({"$ref": "#"}),
    };
    let t = std::time::Instant::now();
    let r = validate_config(Some(&schema), &json!({"x": 1}));
    println!("{which}: {:?} in {:?}", r.map_err(|e| e.to_string()), t.elapsed());
}
