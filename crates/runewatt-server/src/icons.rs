//! Server-shared, path-only icon sets. No SVG markup, URLs, scripts or external resources.
use futures::FutureExt;
use parking_lot::Mutex;
use runewatt_api::ext::{EventSink, SubscriptionStarter, WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::storage::Store;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use tokio::sync::broadcast;

fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && !["constructor", "prototype"].contains(&s)
}

fn validate(v: &Value) -> Result<Value, WsError> {
    let fail = || {
        WsError::invalid(
            "Invalid icon set: use a custom namespace, a name, and 1–2000 SVG paths (24×24), under 500 KB.",
        )
    };
    if v.to_string().len() > 500_000 {
        return Err(fail());
    }
    let ns =
        v["namespace"].as_str().filter(|s| slug(s) && !["mdi", "rune", "si", "lucide"].contains(s)).ok_or_else(fail)?;
    let name = v["name"].as_str().filter(|s| !s.trim().is_empty() && s.len() <= 80).ok_or_else(fail)?;
    let icons = v["icons"].as_object().filter(|m| !m.is_empty() && m.len() <= 2000).ok_or_else(fail)?;
    let mut out = serde_json::Map::new();
    for (key, icon) in icons {
        if !slug(key) {
            return Err(fail());
        }
        let path = icon["path"].as_str().ok_or_else(fail)?;
        if path.len() < 2
            || path.len() > 16000
            || !(path.starts_with('M') || path.starts_with('m'))
            || !path.bytes().all(|b| b"MmZzLlHhVvCcSsQqTtAaEe0123456789+.,- \t\r\n".contains(&b))
        {
            return Err(fail());
        }
        let keywords = match icon.get("keywords") {
            None => vec![],
            Some(Value::Array(a)) if a.len() <= 20 && a.iter().all(|k| k.as_str().is_some_and(|s| s.len() <= 80)) => {
                a.clone()
            }
            _ => return Err(fail()),
        };
        out.insert(key.clone(), json!({"path": path, "keywords": keywords}));
    }
    Ok(json!({"namespace": ns, "name": name.trim(), "stroke": v["stroke"] == true, "icons": out}))
}

pub struct IconsExt {
    store: Store,
    lock: Arc<Mutex<()>>,
    changes: broadcast::Sender<Value>,
}
impl IconsExt {
    pub fn new(dir: &Path) -> Self {
        Self {
            store: Store::new(Some(dir), "runewatt.icon_sets", 1, 1).expect("config dir"),
            lock: Arc::default(),
            changes: broadcast::channel(16).0,
        }
    }
}
fn operate(store: &Store, op: &str, msg: &Value, admin: bool) -> Result<Value, WsError> {
    if op != "list" && !admin {
        return Err(WsError::new("unauthorized", "Only an administrator can change icon sets."));
    }
    // Never overwrite an unreadable store.
    let mut sets =
        store.load::<Vec<Value>>().map_err(|e| WsError::new("storage_error", e.to_string()))?.unwrap_or_default();
    sets = sets.iter().map(validate).collect::<Result<_, _>>()?;
    if op == "list" {
        return Ok(json!(sets));
    }
    if op == "save" {
        let set = validate(msg.get("set").ok_or_else(|| WsError::invalid("set is required"))?)?;
        if sets.iter().any(|s| s["namespace"] == set["namespace"]) {
            return Err(WsError::invalid("That namespace already exists. Choose another namespace."));
        }
        sets.push(set);
        if sets.len() > 20 || serde_json::to_vec(&sets).unwrap_or_default().len() > 2_000_000 {
            return Err(WsError::invalid("Shared icon sets are limited to 20 sets and 2 MB total."));
        }
    } else {
        let ns =
            msg.get("namespace").and_then(Value::as_str).ok_or_else(|| WsError::invalid("namespace is required"))?;
        if !slug(ns) || ["mdi", "rune"].contains(&ns) {
            return Err(WsError::invalid("Cannot delete a built-in set."));
        }
        sets.retain(|s| s["namespace"] != ns);
    }
    store.save(&sets).map_err(|e| WsError::new("storage_error", e.to_string()))?;
    Ok(json!(sets))
}

impl WsExtension for IconsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new("runewatt/icons/list", Need::Authenticated, "Shared icon sets"),
            WsCommandSpec::new("runewatt/icons/save", Need::Admin, "Import a new namespaced icon set")
                .params(json!({"type":"object", "required":["set"], "properties":{"set":{"type":"object"}}})),
            WsCommandSpec::new("runewatt/icons/delete", Need::Admin, "Delete a custom icon set").params(
                json!({"type":"object", "required":["namespace"], "properties":{"namespace":{"type":"string"}}}),
            ),
            WsCommandSpec::new("runewatt/icons/subscribe", Need::Authenticated, "Icon set changes").subscription(),
        ]
    }
    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let op = ty.strip_prefix("runewatt/icons/")?.to_owned();
        if !["list", "save", "delete"].contains(&op.as_str()) {
            return None;
        }
        let store = self.store.clone();
        let lock = self.lock.clone();
        let changes = self.changes.clone();
        Some(
            async move {
                if op != "list" && !req.is_admin {
                    return Err(WsError::new("unauthorized", "Only an administrator can change icon sets."));
                }
                tokio::task::spawn_blocking(move || {
                    let _guard = lock.lock();
                    let result = operate(&store, &op, &req.msg, req.is_admin)?;
                    if op != "list" {
                        let _ = changes.send(json!({"changed": true}));
                    }
                    Ok(result)
                })
                .await
                .map_err(|e| WsError::new("unknown_error", e.to_string()))?
            }
            .boxed(),
        )
    }
    fn subscribe(&self, ty: &str, _req: &WsRequest) -> Option<Result<SubscriptionStarter, WsError>> {
        if ty != "runewatt/icons/subscribe" {
            return None;
        }
        let changes = self.changes.clone();
        Some(Ok(Box::new(move |sink: EventSink| {
            let mut rx = changes.subscribe();
            tokio::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            if !sink(ev) {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            if !sink(json!({"changed": true})) {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            })
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shares_persisted_sets_and_rejects_non_admin_or_duplicate_imports() {
        let dir = tempfile::tempdir().unwrap();
        let sys = IconsExt::new(dir.path());
        let set = json!({"namespace":"garden", "name":"Garden", "icons":{"leaf":{"path":"M0 0L24 24Z"}}});
        assert!(operate(&sys.store, "save", &json!({"set":set}), false).is_err());
        assert_eq!(operate(&sys.store, "list", &json!({}), false).unwrap(), json!([]));
        operate(&sys.store, "save", &json!({"set":set}), true).unwrap();
        let restarted = IconsExt::new(dir.path());
        let loaded = operate(&restarted.store, "list", &json!({}), false).unwrap();
        assert_eq!(loaded[0]["namespace"], "garden");
        assert!(operate(&restarted.store, "save", &json!({"set":set}), true).is_err());
        assert!(operate(&restarted.store, "delete", &json!({"namespace":"garden"}), false).is_err());
        operate(&restarted.store, "delete", &json!({"namespace":"garden"}), true).unwrap();
        assert_eq!(operate(&sys.store, "list", &json!({}), false).unwrap(), json!([]));
    }
    #[test]
    fn does_not_overwrite_unreadable_storage() {
        let dir = tempfile::tempdir().unwrap();
        let sys = IconsExt::new(dir.path());
        std::fs::create_dir_all(dir.path().join(".storage")).unwrap();
        std::fs::write(sys.store.path(), "broken-json").unwrap();
        assert!(operate(&sys.store, "delete", &json!({"namespace":"garden"}), true).is_err());
        assert_eq!(std::fs::read_to_string(sys.store.path()).unwrap(), "broken-json");
    }
    #[test]
    fn accepts_paths_but_rejects_reserved_names_markup_and_urls() {
        let set = json!({"namespace":"garden", "name":"Garden", "icons":{"plant":{"path":"M2 2L22 22Z", "keywords":["leaf"]}}});
        assert!(validate(&set).is_ok());
        for namespace in ["mdi", "rune", "si", "lucide", "../x", "constructor"] {
            let mut bad = set.clone();
            bad["namespace"] = json!(namespace);
            assert!(validate(&bad).is_err());
        }
        for path in ["<svg onload='x'>", "https://example.com/icon.svg", "M0 0<script>"] {
            let mut bad = set.clone();
            bad["icons"]["plant"]["path"] = json!(path);
            assert!(validate(&bad).is_err());
        }
    }
}
