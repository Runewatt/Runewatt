//! Each account's own small settings for the apps it signs in to, kept on the server so they
//! follow the person from browser to browser and phone to phone: what's been seen in What's new,
//! say. Home Assistant's `frontend/get_user_data` and `frontend/set_user_data`, so its apps work
//! too.
//!
//! Kept by account (user), not by token: every token of an account sees the same values. A share
//! link has no account of its own to keep them for, so it can't use them.

use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::storage::Store;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

const STORE_KEY: &str = "runewatt.user_data";
/// Per account: this many keys, each this long, each value at most this big (as JSON).
const MAX_KEYS: usize = 100;
const MAX_KEY_BYTES: usize = 255;
const MAX_VALUE_BYTES: usize = 64 << 10;

pub struct UserData {
    store: Option<Store>,
    by_user: Mutex<BTreeMap<String, Map<String, Value>>>,
}

impl UserData {
    /// Read what's kept in `config_dir` (nothing is kept without one). Unreadable data is set
    /// aside by the store and started over: it's only app settings.
    pub fn load(config_dir: Option<&Path>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let by_user = match store.as_ref().map(Store::load_or_default) {
            Some(Ok(v)) => v,
            Some(Err(e)) => {
                tracing::warn!("account settings unreadable, starting over: {e}");
                BTreeMap::new()
            }
            None => BTreeMap::new(),
        };
        Arc::new(Self { store, by_user: Mutex::new(by_user) })
    }

    /// `key`'s value for this account, or all of them without a key.
    pub fn get(&self, user: &str, key: Option<&str>) -> Value {
        let all = self.by_user.lock();
        let mine = all.get(user);
        match key {
            Some(k) => mine.and_then(|m| m.get(k)).cloned().unwrap_or(Value::Null),
            None => Value::Object(mine.cloned().unwrap_or_default()),
        }
    }

    /// Set `key` for this account; `null` removes it.
    pub fn set(&self, user: &str, key: &str, value: Value) -> Result<(), WsError> {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(WsError::invalid(format!("key must be 1 to {MAX_KEY_BYTES} bytes")));
        }
        let size = serde_json::to_vec(&value).map_or(usize::MAX, |b| b.len());
        if size > MAX_VALUE_BYTES {
            return Err(WsError::invalid(format!("value is over {} KiB", MAX_VALUE_BYTES >> 10)));
        }
        let mut all = self.by_user.lock();
        let mut next = all.clone();
        let mine = next.entry(user.to_owned()).or_default();
        if value.is_null() {
            mine.remove(key);
        } else {
            if !mine.contains_key(key) && mine.len() >= MAX_KEYS {
                return Err(WsError::invalid(format!("an account keeps at most {MAX_KEYS} values")));
            }
            mine.insert(key.to_owned(), value);
        }
        if mine.is_empty() {
            next.remove(user);
        }
        if let Some(store) = &self.store {
            store.save(&next).map_err(|e| WsError::new("unknown_error", format!("couldn't save: {e}")))?;
        }
        *all = next;
        Ok(())
    }
}

pub struct UserDataExt(pub Arc<UserData>);

/// A share link stands in for no one: it belongs to the account that made it, and mustn't read
/// or change that account's settings.
fn account(req: &WsRequest) -> Result<String, WsError> {
    if req.scopes.share().is_some() {
        return Err(WsError::unauthorized());
    }
    Ok(req.user_id.clone())
}

impl WsExtension for UserDataExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new("frontend/get_user_data", Need::Authenticated, "This account's value for key (all of them without one)")
                .params(json!({"type": "object", "properties": {"key": {"type": "string"}}}))
                .result(json!({"type": "object", "properties": {"value": {}}})),
            WsCommandSpec::new("frontend/set_user_data", Need::Authenticated, "Keep a value for this account under key (null removes it)")
                .params(json!({"type": "object", "properties": {"key": {"type": "string"}, "value": {}}, "required": ["key", "value"]})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let data = self.0.clone();
        match ty {
            "frontend/get_user_data" => Some(Box::pin(async move {
                let user = account(&req)?;
                Ok(json!({"value": data.get(&user, req.str("key"))}))
            })),
            "frontend/set_user_data" => Some(Box::pin(async move {
                let user = account(&req)?;
                let key = req.str("key").ok_or_else(|| WsError::invalid("key is required"))?.to_owned();
                let value = req.msg.get("value").cloned().unwrap_or(Value::Null);
                tokio::task::spawn_blocking(move || data.set(&user, &key, value))
                    .await
                    .map_err(|e| WsError::new("unknown_error", e.to_string()))??;
                Ok(Value::Null)
            })),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_per_account_and_across_restarts() {
        let tmp = tempfile::tempdir().unwrap();
        let d = UserData::load(Some(tmp.path()));
        d.set("alice", "news", json!({"seen": {"scenes": "2026-11-28"}})).unwrap();
        d.set("bob", "news", json!({"off": true})).unwrap();
        assert_eq!(d.get("alice", Some("news"))["seen"]["scenes"], "2026-11-28");
        assert_eq!(d.get("bob", Some("news")), json!({"off": true}));
        assert_eq!(d.get("carol", Some("news")), Value::Null);
        assert_eq!(d.get("carol", None), json!({}));
        let again = UserData::load(Some(tmp.path()));
        assert_eq!(again.get("alice", None), json!({"news": {"seen": {"scenes": "2026-11-28"}}}));
        again.set("alice", "news", Value::Null).unwrap();
        assert_eq!(again.get("alice", None), json!({}));
    }

    #[test]
    fn limits() {
        let d = UserData::load(None);
        assert!(d.set("a", "", json!(1)).is_err());
        assert!(d.set("a", &"k".repeat(256), json!(1)).is_err());
        assert!(d.set("a", "big", json!("x".repeat(MAX_VALUE_BYTES))).is_err());
        for i in 0..MAX_KEYS {
            d.set("a", &format!("k{i}"), json!(i)).unwrap();
        }
        assert!(d.set("a", "one_more", json!(1)).is_err());
        // Changing one that's there is fine.
        d.set("a", "k0", json!("changed")).unwrap();
    }
}
