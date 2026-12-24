//! The safe JSON-Schema subset a plugin's `config_schema` may use.
//!
//! The schema arrives from an untrusted publisher and is compiled by the host
//! (and rendered by the UI) on every load. General JSON Schema is not safe to
//! compile: recursive `$ref`s (`{"allOf":[{"$ref":"#"}]}`) make validators
//! allocate without bound, which v0.2's gate review showed aborts the server and
//! crash-loops it at boot. So the manifest only accepts a **flat** schema — the
//! shape the UI's config form renders:
//!
//! ```json
//! { "type": "object",
//!   "properties": { "<name>": { "type": "string|number|integer|boolean|array", ... } },
//!   "required": ["..."], "additionalProperties": false }
//! ```
//!
//! No `$ref`/`$defs`/combinators/conditionals at any level; arrays of primitives, or of
//! flat objects whose properties are primitives (one entry per device, each with its own
//! address and password); hard caps on size, depth, node count and property count. With this
//! subset, compiling and validating are linear in the (capped) schema size.

use serde_json::{Map, Value};

/// Serialized size cap for `config_schema`.
pub const MAX_SCHEMA_BYTES: usize = 16 * 1024;
/// Max JSON nesting depth of the schema document: a list of objects whose properties have an
/// `enum` (`properties.list.items.properties.field.enum[0]`) is 8 deep.
pub const MAX_SCHEMA_DEPTH: usize = 8;
/// Max JSON nodes in the schema document.
pub const MAX_SCHEMA_NODES: usize = 1024;
/// Max settings (top-level properties).
pub const MAX_PROPERTIES: usize = 64;
/// Max fields in each entry of a list of objects.
pub const MAX_ITEM_PROPERTIES: usize = 24;
/// Max fields in each entry before manifest format 1.6: more need it.
pub const MAX_ITEM_PROPERTIES_1_5: usize = 16;
/// Max `enum` entries per setting.
pub const MAX_ENUM: usize = 64;
/// Max `pattern` length.
pub const MAX_PATTERN: usize = 256;
/// Compiled-size budget for one `pattern` (NFA and lazy-DFA cache), in bytes. Patterns are
/// compiled with the linear-time `regex` engine, which has no lookaround or backreferences;
/// with this cap and the 64 KiB config limit, matching cost is bounded by input size
/// (v0.2-rerun L-A: fancy-regex backtracking cost 5.5 s of CPU per validation).
pub const PATTERN_SIZE_LIMIT: usize = 1 << 20;
/// `format` values a config schema may use. Runewatt's own UI hints plus cheap, well-known
/// formats; not `regex`, which would compile attacker-chosen defaults as patterns.
pub const ALLOWED_FORMATS: &[&str] = &[
    "entity-id",
    "area-id",
    "device-id",
    "service",
    "password",
    "color",
    "multiline",
    "date",
    "time",
    "date-time",
    "duration",
    "email",
    "hostname",
    "ipv4",
    "ipv6",
    "uri",
    "uuid",
];

/// Compile `pattern` the way the host's validator does (linear-time engine, bounded size).
pub fn compile_pattern(pat: &str) -> Result<regex::Regex, String> {
    regex::RegexBuilder::new(pat)
        .size_limit(PATTERN_SIZE_LIMIT)
        .dfa_size_limit(PATTERN_SIZE_LIMIT)
        .build()
        .map_err(|e| e.to_string().lines().last().unwrap_or("invalid pattern").trim().to_string())
}

const TOP_KEYS: &[&str] =
    &["$schema", "type", "title", "description", "properties", "required", "additionalProperties"];
const PROP_KEYS: &[&str] = &[
    "type",
    "title",
    "description",
    "default",
    "enum",
    "const",
    "examples",
    "format",
    "readOnly",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "minLength",
    "maxLength",
    "pattern",
    "items",
    "minItems",
    "maxItems",
    "uniqueItems",
    // Runewatt's own: show the setting under the form's collapsed "Advanced" group.
    "x-advanced",
    // A setting kept only so saved settings from an older version still load: the form
    // shows it only while it holds a value.
    "deprecated",
];
const ITEM_KEYS: &[&str] = &[
    "type",
    "title",
    "description",
    "enum",
    "const",
    "format",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "minLength",
    "maxLength",
    "pattern",
];
const OBJECT_ITEM_KEYS: &[&str] = &["type", "title", "description", "properties", "required", "additionalProperties"];
const PRIMITIVE_TYPES: &[&str] = &["string", "number", "integer", "boolean"];

/// One setting, as shown at consent and in the config form.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigField {
    pub name: String,
    pub r#type: String,
    pub title: Option<String>,
    pub required: bool,
}

/// Check that `schema` is in the safe subset. Errors name the offending path.
pub fn check(schema: &Value) -> Result<(), String> {
    let (depth, nodes) = measure(schema);
    if depth > MAX_SCHEMA_DEPTH {
        return Err(format!("config_schema nests more than {MAX_SCHEMA_DEPTH} levels deep"));
    }
    if nodes > MAX_SCHEMA_NODES {
        return Err(format!("config_schema has more than {MAX_SCHEMA_NODES} nodes"));
    }
    let bytes = serde_json::to_vec(schema).map_err(|e| e.to_string())?.len();
    if bytes > MAX_SCHEMA_BYTES {
        return Err(format!("config_schema is {bytes} bytes (max {MAX_SCHEMA_BYTES})"));
    }
    let top = schema.as_object().ok_or("config_schema must be a JSON object")?;
    only_keys(top, TOP_KEYS, "config_schema")?;
    if let Some(t) = top.get("type")
        && t != "object"
    {
        return Err("config_schema.type must be \"object\"".into());
    }
    str_opt(top, "title", "config_schema")?;
    str_opt(top, "description", "config_schema")?;
    if let Some(s) = top.get("$schema") {
        s.as_str().ok_or("config_schema.$schema must be a string")?;
    }
    if let Some(ap) = top.get("additionalProperties") {
        ap.as_bool().ok_or("config_schema.additionalProperties must be true or false")?;
    }
    let empty = Map::new();
    let props = match top.get("properties") {
        None => &empty,
        Some(p) => p.as_object().ok_or("config_schema.properties must be an object")?,
    };
    if props.len() > MAX_PROPERTIES {
        return Err(format!("config_schema has {} settings (max {MAX_PROPERTIES})", props.len()));
    }
    for (name, p) in props {
        if name.is_empty()
            || name.len() > 64
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!("config_schema: setting name {name:?} must be 1..=64 of [A-Za-z0-9_-]"));
        }
        let path = format!("config_schema.properties.{name}");
        let p = p.as_object().ok_or_else(|| format!("{path} must be an object"))?;
        only_keys(p, PROP_KEYS, &path)?;
        let ty = p
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{path}.type is required (string|number|integer|boolean|array)"))?;
        if ty == "array" {
            let items = p
                .get("items")
                .and_then(Value::as_object)
                .ok_or_else(|| format!("{path}.items is required for arrays"))?;
            let it = items.get("type").and_then(Value::as_str).unwrap_or("");
            if it == "object" {
                check_object_items(items, &format!("{path}.items"))?;
            } else {
                only_keys(items, ITEM_KEYS, &format!("{path}.items"))?;
                if !PRIMITIVE_TYPES.contains(&it) {
                    return Err(format!("{path}.items.type must be string|number|integer|boolean|object"));
                }
                check_scalar_keywords(items, &format!("{path}.items"))?;
            }
        } else if !PRIMITIVE_TYPES.contains(&ty) {
            return Err(format!("{path}.type must be string|number|integer|boolean|array"));
        } else if p.contains_key("items")
            || p.contains_key("minItems")
            || p.contains_key("maxItems")
            || p.contains_key("uniqueItems")
        {
            return Err(format!("{path}: array keywords on a {ty} setting"));
        }
        check_scalar_keywords(p, &path)?;
    }
    if let Some(req) = top.get("required") {
        let req = req.as_array().ok_or("config_schema.required must be an array of setting names")?;
        for r in req {
            let r = r.as_str().ok_or("config_schema.required must be an array of setting names")?;
            if !props.contains_key(r) {
                return Err(format!("config_schema.required names unknown setting {r:?}"));
            }
        }
    }
    Ok(())
}

/// A list of objects, each holding objects' fields (`items.properties`): its fields.
fn check_object_items(items: &Map<String, Value>, path: &str) -> Result<(), String> {
    only_keys(items, OBJECT_ITEM_KEYS, path)?;
    str_opt(items, "title", path)?;
    str_opt(items, "description", path)?;
    if let Some(ap) = items.get("additionalProperties") {
        ap.as_bool().ok_or_else(|| format!("{path}.additionalProperties must be true or false"))?;
    }
    let props = items
        .get("properties")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{path}.properties is required for a list of objects"))?;
    if props.is_empty() || props.len() > MAX_ITEM_PROPERTIES {
        return Err(format!("{path} must have 1..={MAX_ITEM_PROPERTIES} properties"));
    }
    for (name, p) in props {
        if name.is_empty()
            || name.len() > 64
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!("{path}: field name {name:?} must be 1..=64 of [A-Za-z0-9_-]"));
        }
        let fpath = format!("{path}.properties.{name}");
        let p = p.as_object().ok_or_else(|| format!("{fpath} must be an object"))?;
        // Fields are scalars: no lists or objects inside an entry.
        only_keys(p, &[ITEM_KEYS, &["default", "examples", "readOnly", "x-enum-labels"]].concat(), &fpath)?;
        let ty = p.get("type").and_then(Value::as_str).unwrap_or("");
        if !PRIMITIVE_TYPES.contains(&ty) {
            return Err(format!("{fpath}.type must be string|number|integer|boolean"));
        }
        check_scalar_keywords(p, &fpath)?;
        check_enum_labels(p, &fpath)?;
    }
    if let Some(req) = items.get("required") {
        let req = req.as_array().ok_or_else(|| format!("{path}.required must be an array of field names"))?;
        for r in req {
            let r = r.as_str().ok_or_else(|| format!("{path}.required must be an array of field names"))?;
            if !props.contains_key(r) {
                return Err(format!("{path}.required names unknown field {r:?}"));
            }
        }
    }
    Ok(())
}

/// Whether a setting's (or a list entry's field's) name says it holds a secret. `key` too:
/// lists of keys (ESPHome's per-device keys, BTHome's bindkeys) are secrets as much as one key
/// is (v0.4 review).
fn named_secret(name: &str) -> bool {
    let k = name.to_ascii_lowercase();
    ["password", "passwd", "secret", "token", "key", "credential"].iter().any(|n| k.contains(n))
}

/// Config property names that hold secrets: `format: "password"`, or named like a secret.
pub fn secret_fields(m: &crate::Manifest) -> Vec<String> {
    let Some(props) = m.config_schema.as_ref().and_then(|s| s.get("properties")).and_then(Value::as_object) else {
        return vec![];
    };
    props.iter().filter(|(k, p)| holds_password(p) || named_secret(k)).map(|(k, _)| k.clone()).collect()
}

/// For a list of objects (`items.type: "object"`), the fields of each entry that are secrets:
/// `format: "password"` or named like one. `None` for any other setting.
pub fn entry_secrets(p: &Value) -> Option<Vec<String>> {
    let items = p.get("items").filter(|i| i.get("type").and_then(Value::as_str) == Some("object"))?;
    let props = items.get("properties").and_then(Value::as_object)?;
    Some(props.iter().filter(|(k, f)| holds_password(f) || named_secret(k)).map(|(k, _)| k.clone()).collect())
}

/// Whether a value counts as set: not missing, null or empty text.
fn is_set(v: Option<&Value>) -> bool {
    v.is_some_and(|v| !v.is_null() && v != "")
}

/// A list of objects as the settings form may see it: each entry's secret fields taken out.
/// Returns, per entry, whether each of them was set (`[{"password": true}, …]`), which the
/// form shows as "Saved; leave empty to keep it".
pub fn redact_entries(list: &mut Value, secrets: &[String]) -> Value {
    let Some(entries) = list.as_array_mut() else { return Value::Array(vec![]) };
    let set = entries
        .iter_mut()
        .map(|e| {
            let mut saved = Map::new();
            if let Some(o) = e.as_object_mut() {
                for k in secrets {
                    saved.insert(k.clone(), Value::Bool(is_set(o.remove(k).as_ref())));
                }
            }
            Value::Object(saved)
        })
        .collect();
    Value::Array(set)
}

/// Fill the secret fields each entry of a saved list of objects left empty from the stored
/// entry that is the same one: equal in every non-secret field the schema lists in the items'
/// `required`. A saved password therefore never moves to a different address or user, and
/// an entry with nothing to tell it by keeps nothing. `p` is the setting's schema.
pub fn keep_entry_secrets(p: &Value, new: &mut Value, stored: Option<&Value>) {
    let Some(secrets) = entry_secrets(p) else { return };
    let ids: Vec<&str> = p["items"]["required"]
        .as_array()
        .map(|r| r.iter().filter_map(Value::as_str).filter(|k| !secrets.iter().any(|s| s == k)).collect())
        .unwrap_or_default();
    let stored: &[Value] = stored.and_then(Value::as_array).map_or(&[], Vec::as_slice);
    let Some(entries) = new.as_array_mut() else { return };
    for e in entries {
        let Some(o) = e.as_object_mut() else { continue };
        let same = |s: &&Value| !ids.is_empty() && ids.iter().all(|k| is_set(o.get(*k)) && s.get(*k) == o.get(*k));
        let Some(old) = stored.iter().find(same).and_then(Value::as_object).cloned() else {
            // Nothing to keep: an empty secret is left out, so a required one is reported missing.
            for k in &secrets {
                if !is_set(o.get(k)) {
                    o.remove(k);
                }
            }
            continue;
        };
        for k in &secrets {
            if !is_set(o.get(k)) {
                match old.get(k).filter(|v| is_set(Some(v))) {
                    Some(v) => {
                        o.insert(k.clone(), v.clone());
                    }
                    None => {
                        o.remove(k);
                    }
                }
            }
        }
    }
}

/// Every secret text in `config`: secret settings' values (one or a list), and the secret
/// fields of each entry in a list of objects. For redacting text that might quote one.
pub fn secret_values(m: &crate::Manifest, config: &Value) -> Vec<String> {
    let props = m.config_schema.as_ref().and_then(|s| s.get("properties")).and_then(Value::as_object);
    let mut out = vec![];
    let mut push = |v: &Value| match v {
        Value::String(s) if !s.is_empty() => out.push(s.clone()),
        Value::Array(a) => out.extend(a.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)),
        _ => {}
    };
    for field in secret_fields(m) {
        let Some(v) = config.get(&field) else { continue };
        match props.and_then(|p| p.get(&field)).and_then(entry_secrets) {
            Some(fields) => {
                for e in v.as_array().into_iter().flatten() {
                    for f in &fields {
                        if let Some(x) = e.get(f) {
                            push(x);
                        }
                    }
                }
            }
            None => push(v),
        }
    }
    out
}

/// Whether a config property is a password, or holds one: a list of them, or an object with one.
pub fn holds_password(p: &Value) -> bool {
    p.get("format").and_then(Value::as_str) == Some("password")
        || p.get("items").is_some_and(holds_password)
        || p.get("properties").and_then(Value::as_object).is_some_and(|o| o.values().any(holds_password))
}

/// The settings a (valid) schema declares, for the consent sheet.
/// `config` with each top-level property's schema `default` filled in where the key is missing
/// or null: what the plugin itself sees when it applies its defaults, so `{config.<key>}`
/// grants resolve the same way (a port left at its default still matches).
pub fn with_defaults(schema: Option<&Value>, config: &Value) -> Value {
    let mut out = config.clone();
    let (Some(props), Some(obj)) =
        (schema.and_then(|s| s.get("properties")).and_then(Value::as_object), out.as_object_mut())
    else {
        return out;
    };
    for (k, p) in props {
        if let Some(d) = p.get("default")
            && obj.get(k).is_none_or(Value::is_null)
        {
            obj.insert(k.clone(), d.clone());
        }
    }
    out
}

pub fn fields(schema: &Value) -> Vec<ConfigField> {
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|props| {
            props
                .iter()
                .map(|(name, p)| ConfigField {
                    name: name.clone(),
                    r#type: p.get("type").and_then(Value::as_str).unwrap_or("?").to_string(),
                    title: p.get("title").and_then(Value::as_str).map(str::to_string),
                    required: required.contains(&name.as_str()),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn check_scalar_keywords(p: &Map<String, Value>, path: &str) -> Result<(), String> {
    str_opt(p, "title", path)?;
    str_opt(p, "description", path)?;
    str_opt(p, "format", path)?;
    if let Some(f) = p.get("format").and_then(Value::as_str)
        && !ALLOWED_FORMATS.contains(&f)
    {
        return Err(format!("{path}.format \"{f}\" is not supported (allowed: {})", ALLOWED_FORMATS.join(", ")));
    }
    for k in ["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum", "multipleOf"] {
        if let Some(v) = p.get(k)
            && !v.is_number()
        {
            return Err(format!("{path}.{k} must be a number"));
        }
    }
    if let Some(m) = p.get("multipleOf")
        && m.as_f64().is_none_or(|f| f <= 0.0 || !f.is_finite())
    {
        return Err(format!("{path}.multipleOf must be > 0"));
    }
    for k in ["minLength", "maxLength", "minItems", "maxItems"] {
        if let Some(v) = p.get(k)
            && v.as_u64().is_none_or(|n| n > 1_000_000)
        {
            return Err(format!("{path}.{k} must be a non-negative integer"));
        }
    }
    for k in ["readOnly", "uniqueItems", "x-advanced", "deprecated"] {
        if let Some(v) = p.get(k)
            && !v.is_boolean()
        {
            return Err(format!("{path}.{k} must be a boolean"));
        }
    }
    if let Some(pat) = p.get("pattern") {
        let pat = pat.as_str().ok_or_else(|| format!("{path}.pattern must be a string"))?;
        if pat.len() > MAX_PATTERN {
            return Err(format!("{path}.pattern is longer than {MAX_PATTERN} chars"));
        }
        // Lookaround and backreferences need a backtracking engine: refused, not timed out.
        compile_pattern(pat).map_err(|e| format!("{path}.pattern is not allowed: {e}"))?;
    }
    if let Some(e) = p.get("enum") {
        let e = e.as_array().ok_or_else(|| format!("{path}.enum must be an array"))?;
        if e.is_empty() || e.len() > MAX_ENUM {
            return Err(format!("{path}.enum must have 1..={MAX_ENUM} entries"));
        }
        if e.iter().any(|v| v.is_object() || v.is_array()) {
            return Err(format!("{path}.enum entries must be scalars"));
        }
    }
    for k in ["const", "default"] {
        if let Some(v) = p.get(k)
            && v.is_object()
        {
            return Err(format!("{path}.{k} must not be an object"));
        }
    }
    Ok(())
}

/// An entry field's `x-enum-labels`: the text the form shows for each of its `enum` values.
/// Settings get theirs from the translation files (`config.<field>.options.<value>`), which
/// don't reach the fields of a list's entries, so those may carry them in the schema.
fn check_enum_labels(p: &Map<String, Value>, path: &str) -> Result<(), String> {
    let Some(labels) = p.get("x-enum-labels") else { return Ok(()) };
    let labels = labels.as_object().ok_or_else(|| format!("{path}.x-enum-labels must be an object"))?;
    let values: Vec<String> = p
        .get("enum")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{path}.x-enum-labels needs an enum"))?
        .iter()
        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
        .collect();
    for (value, label) in labels {
        if !values.contains(value) {
            return Err(format!("{path}.x-enum-labels: {value:?} isn't one of the enum values"));
        }
        if label.as_str().is_none_or(|l| l.trim().is_empty() || l.len() > 100) {
            return Err(format!("{path}.x-enum-labels.{value}: must be text of 1..=100 bytes"));
        }
    }
    Ok(())
}

/// Whether any field of a list's entries has `x-enum-labels` (manifest format 1.6).
pub fn has_entry_labels(schema: &Value) -> bool {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else { return false };
    props
        .values()
        .filter_map(|p| p.get("items")?.get("properties")?.as_object())
        .any(|fields| fields.values().any(|f| f.get("x-enum-labels").is_some()))
}

/// Whether any list's entries have more than [`MAX_ITEM_PROPERTIES_1_5`] fields (manifest
/// format 1.6).
pub fn has_wide_entries(schema: &Value) -> bool {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else { return false };
    props
        .values()
        .filter_map(|p| p.get("items")?.get("properties")?.as_object())
        .any(|fields| fields.len() > MAX_ITEM_PROPERTIES_1_5)
}

fn only_keys(o: &Map<String, Value>, allowed: &[&str], path: &str) -> Result<(), String> {
    for k in o.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(format!(
                "{path}: keyword {k:?} is not allowed (config schemas are flat: no $ref, $defs, allOf/anyOf/oneOf/not, if/then/else, nested objects)"
            ));
        }
    }
    Ok(())
}

fn str_opt(o: &Map<String, Value>, k: &str, path: &str) -> Result<(), String> {
    match o.get(k) {
        Some(v) if !v.is_string() => Err(format!("{path}.{k} must be a string")),
        Some(v) if v.as_str().is_some_and(|s| s.len() > 2000) => Err(format!("{path}.{k} is too long")),
        _ => Ok(()),
    }
}

/// (max depth, node count), iteratively so a deep document can't overflow the stack.
fn measure(v: &Value) -> (usize, usize) {
    let mut stack = vec![(v, 1usize)];
    let (mut depth, mut nodes) = (0, 0);
    while let Some((v, d)) = stack.pop() {
        nodes += 1;
        depth = depth.max(d);
        if nodes > MAX_SCHEMA_NODES + 1 || depth > MAX_SCHEMA_DEPTH + 1 {
            break;
        }
        match v {
            Value::Array(a) => stack.extend(a.iter().map(|x| (x, d + 1))),
            Value::Object(o) => stack.extend(o.values().map(|x| (x, d + 1))),
            _ => {}
        }
    }
    (depth, nodes)
}

#[cfg(test)]
mod tests {

    #[test]
    fn defaults_fill_missing_keys_only() {
        let schema = serde_json::json!({"type": "object", "properties": {
            "host": {"type": "string"}, "port": {"type": "integer", "default": 554}, "path": {"type": "string", "default": "/s"}}});
        let c = with_defaults(Some(&schema), &serde_json::json!({"host": "cam", "path": "/live", "port": null}));
        assert_eq!(c, serde_json::json!({"host": "cam", "path": "/live", "port": 554}));
        assert_eq!(with_defaults(None, &serde_json::json!({"a": 1})), serde_json::json!({"a": 1}));
    }

    use super::*;
    use serde_json::json;

    fn thermostat() -> Value {
        json!({"type":"object","properties":{
            "name":{"type":"string","title":"Room name","default":"Living Room"},
            "ambient":{"type":"number","default":16},
            "tick_ms":{"type":"integer","minimum":100,"default":5000},
            "outdoor_sensor":{"type":"string","format":"entity-id"},
            "modes":{"type":"array","items":{"type":"string","enum":["a","b"]},"maxItems":4}
        },"required":["name"],"additionalProperties":false})
    }

    #[test]
    fn accepts_flat_schemas() {
        check(&thermostat()).unwrap();
        check(&json!({})).unwrap();
        let f = fields(&thermostat());
        assert_eq!(f.len(), 5);
        assert!(f.iter().any(|x| x.name == "name" && x.required && x.title.as_deref() == Some("Room name")));
    }

    #[test]
    fn refuses_recursion_and_combinators() {
        for bad in [
            json!({"allOf":[{"$ref":"#"}]}),
            json!({"$defs":{"a":{"$ref":"#/$defs/b"},"b":{"$ref":"#/$defs/a"}},"$ref":"#/$defs/a"}),
            json!({"properties":{"x":{"$ref":"#"}}}),
            json!({"properties":{"x":{"type":"string","anyOf":[{}]}}}),
            json!({"properties":{"x":{"type":"object","properties":{}}}}),
            json!({"properties":{"x":{"type":"array","items":{"type":"array"}}}}),
            json!({"properties":{"x":{"type":"array","items":{"$ref":"#"}}}}),
            json!({"properties":{"x":{"type":"string","$dynamicRef":"#"}}}),
            json!({"properties":{"x":{"type":"string"}},"if":{},"then":{}}),
            json!({"properties":{"x":{"type":"string","pattern":"a".repeat(300)}}}),
            json!({"properties":{"x":{"type":"string"}},"required":["y"]}),
            json!({"type":"array"}),
            json!("string"),
        ] {
            assert!(check(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn refuses_oversized_and_deep() {
        let mut props = Map::new();
        for i in 0..65 {
            props.insert(format!("p{i}"), json!({"type":"string"}));
        }
        assert!(check(&json!({"properties": props})).is_err());
        let big = json!({"properties":{"x":{"type":"string","description":"d".repeat(1900),"enum":(0..60).map(|i| "e".repeat(300) + &i.to_string()).collect::<Vec<_>>()}}});
        assert!(check(&big).unwrap_err().contains("bytes"));
        let mut deep = json!(1);
        for _ in 0..100 {
            deep = json!([deep]);
        }
        assert!(check(&json!({"properties":{"x":{"type":"string","default":deep}}})).is_err());
    }

    #[test]
    fn backtracking_patterns_and_regex_format_are_refused() {
        // v0.2-rerun L-A: lookaround + backreference forced fancy-regex to its backtrack limit.
        for pat in [r"^(?=(a+)+b)\1*$", r"(a)\1", r"(?<=x)y", r"(?!z).*"] {
            let e = check(&json!({"properties":{"x":{"type":"string","pattern":pat}}})).unwrap_err();
            assert!(e.contains("pattern is not allowed"), "{pat}: {e}");
        }
        // Linear-time patterns are fine.
        check(&json!({"properties":{"x":{"type":"string","pattern":"^[a-z0-9_]+\\.[a-z0-9_]+$"}}})).unwrap();
        // Patterns that compile to huge automata are refused by the size limit.
        let huge = r"(\w{50}){50}".to_string();
        assert!(check(&json!({"properties":{"x":{"type":"string","pattern":huge}}})).is_err());
        // Formats come from an allowlist; `regex` would compile attacker-chosen defaults.
        let e = check(&json!({"properties":{"x":{"type":"string","format":"regex"}}})).unwrap_err();
        assert!(e.contains("not supported"), "{e}");
        check(&json!({"properties":{"x":{"type":"string","format":"entity-id"}}})).unwrap();
    }

    fn bmcs() -> Value {
        json!({"type":"object","properties":{
            "bmcs":{"type":"array","maxItems":8,"items":{"type":"object","additionalProperties":false,
                "required":["address","username","password"],
                "properties":{
                    "address":{"type":"string","title":"Address"},
                    "username":{"type":"string"},
                    "password":{"type":"string","format":"password"},
                    "cert_sha256":{"type":"string","maxLength":100}}}},
            "password":{"type":"string","format":"password","deprecated":true}
        }})
    }

    #[test]
    fn lists_of_flat_objects_are_accepted() {
        check(&bmcs()).unwrap();
        // Depth: an enum on an entry's field is still in reach.
        check(&json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{
            "kind":{"type":"string","enum":["a","b"]}}}}}}))
        .unwrap();
        assert!(!has_entry_labels(&bmcs()));
        // So are an entry field's labels for its choices (manifest format 1.6).
        let labeled = json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{
            "kind":{"type":"string","enum":["a","b",3.5],"x-enum-labels":{"a":"First","3.5":"Three and a half"}}}}}}});
        check(&labeled).unwrap();
        assert!(has_entry_labels(&labeled));
        // Entries of up to 24 fields; more than 16 need manifest format 1.6 too.
        let wide = |n: usize| {
            let fields: Map<String, Value> = (0..n).map(|i| (format!("f{i}"), json!({"type":"string"}))).collect();
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":fields}}}})
        };
        check(&wide(16)).unwrap();
        assert!(!has_wide_entries(&wide(16)) && !has_wide_entries(&bmcs()));
        check(&wide(24)).unwrap();
        assert!(has_wide_entries(&wide(17)));
        assert!(check(&wide(25)).is_err());
        for bad in [
            json!({"properties":{"l":{"type":"array","items":{"type":"object"}}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{}}}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{"x":{"type":"object"}}}}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{"x":{"type":"array","items":{"type":"string"}}}}}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{"x":{"type":"string","$ref":"#"}}}}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{"x":{"type":"string"}},"required":["y"]}}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{"x":{"type":"string"}},"anyOf":[]}}}}),
            json!({"properties":{"l":{"type":"string","deprecated":"yes"}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{"x":{"type":"string","x-enum-labels":{"a":"A"}}}}}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{"x":{"type":"string","enum":["a"],"x-enum-labels":{"b":"B"}}}}}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{"x":{"type":"string","enum":["a"],"x-enum-labels":{"a":""}}}}}}}),
            json!({"properties":{"l":{"type":"array","items":{"type":"object","properties":{"x":{"type":"string","enum":["a"],"x-enum-labels":["A"]}}}}}}),
            // Settings get their labels from the translation files.
            json!({"properties":{"l":{"type":"string","enum":["a"],"x-enum-labels":{"a":"A"}}}}),
        ] {
            assert!(check(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn entries_hide_their_passwords_and_keep_them_by_address_and_user() {
        let p = &bmcs()["properties"]["bmcs"];
        assert_eq!(entry_secrets(p), Some(vec!["password".to_owned()]));
        assert_eq!(entry_secrets(&bmcs()["properties"]["password"]), None);
        let stored = json!([
            {"address":"10.0.0.2","username":"ADMIN","password":"one"},
            {"address":"10.0.0.3","username":"ops","password":"two","cert_sha256":""}
        ]);
        let mut shown = stored.clone();
        let set = redact_entries(&mut shown, &["password".to_owned()]);
        assert_eq!(
            shown,
            json!([{"address":"10.0.0.2","username":"ADMIN"},{"address":"10.0.0.3","username":"ops","cert_sha256":""}])
        );
        assert_eq!(set, json!([{"password":true},{"password":true}]));
        // Reordered, one user changed, one new entry, one typed password.
        let mut new = json!([
            {"address":"10.0.0.3","username":"ops","password":""},
            {"address":"10.0.0.2","username":"operator"},
            {"address":"10.0.0.4","username":"ADMIN","password":"three"},
            {"address":"10.0.0.2","username":"ADMIN","password":"typed"}
        ]);
        keep_entry_secrets(p, &mut new, Some(&stored));
        assert_eq!(
            new,
            json!([
                {"address":"10.0.0.3","username":"ops","password":"two"},
                {"address":"10.0.0.2","username":"operator"},
                {"address":"10.0.0.4","username":"ADMIN","password":"three"},
                {"address":"10.0.0.2","username":"ADMIN","password":"typed"}
            ])
        );
    }

    #[test]
    fn the_redfish_bmc_list_is_accepted_and_its_passwords_are_secret() {
        let m =
            crate::Manifest::from_slice(include_bytes!("../../../plugins/redfish/pkg/runewatt-plugin.json")).unwrap();
        let mut fields = secret_fields(&m);
        fields.sort();
        assert_eq!(fields, ["bmcs", "password"]);
        let config = json!({
            "bmcs": [{"address":"10.0.0.2","username":"ADMIN","password":"one"},{"address":"10.0.0.3","username":"ops"}],
            "password": "older"
        });
        let mut values = secret_values(&m, &config);
        values.sort();
        assert_eq!(values, ["older", "one"]);
    }

    /// The Bluetooth plugins' lists of encrypted devices: each bindkey is a secret of its entry,
    /// kept by the entry's address; the older text setting stays a secret too.
    #[test]
    fn bindkey_lists_keep_each_key_by_address() {
        let manifests: [(&[u8], &str, &str); 3] = [
            (include_bytes!("../../../plugins/ble-sensors/pkg/runewatt-plugin.json"), "encrypted_devices", "keys"),
            (include_bytes!("../../../plugins/bthome/pkg/runewatt-plugin.json"), "encrypted_devices", "keys"),
            (include_bytes!("../../../plugins/esphome/pkg/runewatt-plugin.json"), "bluetooth_bindkeys", "bindkeys"),
        ];
        for (bytes, list, older) in manifests {
            let m = crate::Manifest::from_slice(bytes).unwrap();
            let fields = secret_fields(&m);
            assert!(fields.iter().any(|f| f == list) && fields.iter().any(|f| f == older), "{fields:?}");
            let p = &m.config_schema.as_ref().unwrap()["properties"][list];
            assert_eq!(entry_secrets(p), Some(vec!["bindkey".to_owned()]), "{list}");
            let stored = json!([{"address":"A4:C1:38:5D:6E:7F","bindkey":"b853075158487ca39a5b5ea9b4f18f9c"}]);
            let mut new = json!([{"address":"A4:C1:38:5D:6E:7F","name":"Bedroom"},{"address":"A4:C1:38:00:00:01"}]);
            keep_entry_secrets(p, &mut new, Some(&stored));
            assert_eq!(
                new,
                json!([
                    {"address":"A4:C1:38:5D:6E:7F","name":"Bedroom","bindkey":"b853075158487ca39a5b5ea9b4f18f9c"},
                    {"address":"A4:C1:38:00:00:01"}
                ])
            );
        }
    }

    #[test]
    fn x_advanced_is_a_boolean_on_settings_only() {
        check(&json!({"properties":{"port":{"type":"integer","x-advanced":true}}})).unwrap();
        let e = check(&json!({"properties":{"port":{"type":"integer","x-advanced":"yes"}}})).unwrap_err();
        assert!(e.contains("x-advanced must be a boolean"), "{e}");
        let e = check(&json!({"properties":{"h":{"type":"array","items":{"type":"string","x-advanced":true}}}}))
            .unwrap_err();
        assert!(e.contains("x-advanced"), "{e}");
    }
}
