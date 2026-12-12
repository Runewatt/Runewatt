//! MQTT firmware reports and explicit install/skip actions. Only skip preferences persist.
use super::{Cfg, CommandPlan, Readings, s, triggers};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
const STRINGS: &[&str] =
    &["installed_version", "latest_version", "title", "release_summary", "release_url", "entity_picture"];
fn version(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 255 && !s.chars().any(char::is_control)
}
fn url(s: &str) -> bool {
    // Links are displayed, never fetched by the plugin. The UI validates them again.
    (s.starts_with("https://") || s.starts_with("http://"))
        && s.len() <= 2048
        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
        && s.split_once("://").is_some_and(|(_, rest)| !rest.is_empty() && !rest.starts_with('/'))
}
pub fn features(c: &Value) -> u32 {
    4 | u32::from(s(c, "command_topic").is_some() && s(c, "payload_install").is_some())
}
pub fn valid(c: &Value) -> bool {
    ["state_topic", "latest_version_topic"]
        .iter()
        .all(|k| c.get(*k).is_none_or(|v| v.as_str().is_some_and(triggers::valid_filter)))
        && c.get("command_topic").is_none_or(|v| {
            v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 65535 && !s.contains(['+', '#', '\0']))
        })
        && c.get("payload_install").is_none_or(|v| v.as_str().is_some_and(|s| s.len() <= 65536))
        && c.get("retain").is_none_or(Value::is_boolean)
        && c.get("display_precision").is_none_or(|v| v.as_u64().is_some_and(|n| n <= 10))
        && c.get("device_class").is_none_or(|v| v.is_null() || v == "firmware")
        && ["title", "release_summary"]
            .iter()
            .all(|k| c.get(*k).is_none_or(|v| v.as_str().is_some_and(|s| s.len() <= 8192)))
        && ["release_url", "entity_picture"].iter().all(|k| c.get(*k).is_none_or(|v| v.as_str().is_some_and(url)))
}
fn get(values: &BTreeMap<String, String>, k: &str) -> Value {
    values.get(k).and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null)
}
fn put(values: &mut Readings, k: &str, v: Value) {
    values.insert(k.into(), v.to_string());
}
/// Semver and dotted numeric/calendar versions compare in order; opaque labels compare by equality.
pub fn newer(latest: &str, installed: &str) -> bool {
    let clean = |s: &str| s.trim().trim_start_matches(['v', 'V']).to_string();
    let a = clean(latest);
    let b = clean(installed);
    if a == b {
        return false;
    }
    if let (Ok(a), Ok(b)) = (semver::Version::parse(&a), semver::Version::parse(&b)) {
        return a.cmp_precedence(&b).is_gt();
    }
    let numeric = |s: &str| s.split('.').map(|p| p.parse::<u64>()).collect::<std::result::Result<Vec<_>, _>>().ok();
    if let (Some(mut a), Some(mut b)) = (numeric(&a), numeric(&b)) {
        let n = a.len().max(b.len());
        a.resize(n, 0);
        b.resize(n, 0);
        return a > b;
    }
    latest != installed
}
fn offered(values: &BTreeMap<String, String>) -> bool {
    match (get(values, "latest_version").as_str(), get(values, "installed_version").as_str()) {
        (Some(l), Some(i)) if version(l) && version(i) => newer(l, i),
        _ => false,
    }
}
pub fn reconcile(values: &mut Readings) {
    let skipped = get(values, "skipped_version");
    if !skipped.is_null()
        && (get(values, "installed_version") == skipped
            || (!get(values, "latest_version").is_null() && get(values, "latest_version") != skipped))
    {
        put(values, "skipped_version", Value::Null);
    }
}
pub fn receive(_: &Value, values: &mut Readings, role: &str, text: &str) -> bool {
    if text.is_empty() || text == "{}" || text.len() > 16384 {
        return false;
    }
    if role == "latest" {
        if !version(text) {
            return false;
        }
        put(values, "latest_version", json!(text));
        reconcile(values);
        return true;
    }
    if role != "state" {
        return false;
    }
    let parsed = serde_json::from_str::<Value>(text).ok();
    let report = if let Some(Value::Object(m)) = parsed {
        Value::Object(m)
    } else if version(text) {
        json!({"installed_version":text})
    } else {
        return false;
    };
    let m = report.as_object().unwrap();
    if m.is_empty()
        || m.iter().any(|(k, v)| match k.as_str() {
            "installed_version" | "latest_version" => !v.as_str().is_some_and(version),
            "title" | "release_summary" => !v.as_str().is_some_and(|s| s.len() <= 8192),
            "release_url" | "entity_picture" => !v.as_str().is_some_and(url),
            "in_progress" => !v.is_boolean(),
            "update_percentage" => !v.is_null() && !v.as_f64().is_some_and(|n| (0.0..=100.0).contains(&n)),
            _ => true,
        })
    {
        return false;
    }
    for key in STRINGS {
        if let Some(v) = m.get(*key) {
            put(values, key, v.clone());
        }
    }
    if let Some(p) = m.get("update_percentage") {
        put(values, "update_percentage", p.clone());
        put(values, "in_progress", json!(!p.is_null()));
    }
    if let Some(p) = m.get("in_progress") {
        put(values, "in_progress", p.clone());
    }
    reconcile(values);
    true
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    let mut attrs = json!({"auto_update":false,"display_precision":c["display_precision"].as_u64().unwrap_or(0),
        "in_progress":get(values,"in_progress")==true,"skipped_version":get(values,"skipped_version"),
        "update_percentage":null,"mqtt_restore_error":null,"mqtt_update_error":null});
    for key in STRINGS {
        attrs[*key] = if matches!(*key, "installed_version" | "latest_version") {
            get(values, key)
        } else {
            values.get(*key).map(|_| get(values, key)).unwrap_or_else(|| c[*key].clone())
        };
    }
    if let Some(summary) = attrs["release_summary"].as_str() {
        attrs["release_summary"] = json!(summary.chars().take(255).collect::<String>());
    }
    if attrs["in_progress"] == true {
        attrs["update_percentage"] = get(values, "update_percentage");
    }
    if s(c, "command_topic").is_some() && s(c, "payload_install").is_none() {
        attrs["mqtt_update_error"] = json!("Install is unavailable: discovery did not supply payload_install.");
    }
    let state = if attrs["installed_version"].is_null() || attrs["latest_version"].is_null() {
        "unknown"
    } else if offered(values) && attrs["skipped_version"] != attrs["latest_version"] {
        "on"
    } else {
        "off"
    };
    (state.into(), attrs)
}
pub fn command(c: &Value, values: &Readings, service: &str, data: &Value) -> Result<CommandPlan> {
    let data = data.as_object().ok_or("Update data must be an object")?;
    if data.keys().any(|k| {
        !matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id")
            && !(service == "install" && matches!(k.as_str(), "version" | "backup"))
    }) {
        bail!("Unsupported update field; nothing was sent");
    }
    let mut updates = BTreeMap::new();
    let mut messages = vec![];
    match service {
        "install" => {
            if data.get("version").is_some_and(|v| !v.is_null())
                || data.get("backup").is_some_and(|v| !v.is_null() && v != false)
            {
                bail!("This MQTT updater cannot select a version or create a backup");
            }
            if features(c) & 1 == 0 {
                bail!("This MQTT updater has no install command and payload");
            }
            if !offered(values) || get(values, "in_progress") == true {
                bail!("Wait for an available update that is not already installing");
            }
            messages.push((s(c, "command_topic").unwrap().into(), s(c, "payload_install").unwrap().into()));
            updates.insert("skipped_version".into(), "null".into());
        }
        "skip" => {
            if !offered(values) || get(values, "in_progress") == true {
                bail!("No available update to skip");
            }
            updates.insert("skipped_version".into(), get(values, "latest_version").to_string());
        }
        "clear_skipped" => {
            updates.insert("skipped_version".into(), "null".into());
        }
        _ => bail!("Unsupported update action"),
    }
    Ok(CommandPlan { messages, updates })
}
fn digest(v: Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string().as_bytes()))
}
fn key(b: &Cfg, uid: &str) -> String {
    format!("mqtt-update-v1:{}", digest(json!([b.broker, b.tls, b.username, b.discovery_prefix, uid])))
}
pub fn signature(c: &Value) -> String {
    digest(json!([c["state_topic"], c["value_template"], c["latest_version_topic"], c["latest_version_template"]]))
}
pub fn save(b: &Cfg, uid: &str, c: &Value, values: &Readings) -> Result<()> {
    storage::set_json(&key(b, uid), &json!({"version":1,"config":signature(c),"skipped":get(values,"skipped_version")}))
}
pub fn restore(b: &Cfg, uid: &str, c: &Value, values: &mut Readings) -> Result<()> {
    let Some(bytes) = storage::get(&key(b, uid))? else { return Ok(()) };
    if bytes.len() > 2048 {
        bail!("Stored update preference exceeds size limit");
    }
    let saved: Value = serde_json::from_slice(&bytes)?;
    if saved["version"] != 1 {
        bail!("Unsupported stored update preference");
    }
    if saved["config"] != signature(c) {
        return Ok(());
    }
    if !saved["skipped"].is_null() && !saved["skipped"].as_str().is_some_and(version) {
        bail!("Invalid skipped version");
    }
    put(values, "skipped_version", saved["skipped"].clone());
    Ok(())
}
pub fn forget(b: &Cfg, uid: &str) -> Result<()> {
    storage::delete(&key(b, uid))
}
