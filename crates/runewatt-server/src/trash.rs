//! Recently deleted automations, scripts and scenes, kept for [`KEEP_DAYS`] days so a delete
//! can be undone.
//!
//! Each kind keeps its deleted records whole (with their earlier versions and the scopes they
//! run with) in a store of its own, `.storage/runewatt.trash.<kind>`, apart from the live ones:
//! nothing that loads the live records at startup reads it. Restoring puts the record back as
//! it was. Expired entries are dropped when the server starts, whenever the trash is used, and
//! once an hour; at most [`MAX_ITEMS`] are kept per kind, the oldest going first.

use crate::automations::replies::TrashedItem;
use crate::automations::{ApiError, Editor};
use axum::http::StatusCode;
use chrono::{DateTime, Duration, Utc};
use parking_lot::Mutex;
use runewatt_core::storage::Store;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Weak;

/// How long a deleted record is kept.
pub const KEEP_DAYS: i64 = 30;
/// Deleted records kept per kind, at most.
pub const MAX_ITEMS: usize = 200;

/// A deleted record, and who deleted it when (`deleted.at`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trashed<R> {
    pub record: R,
    pub deleted: Editor,
}

impl<R> Trashed<R> {
    /// When it is dropped for good.
    pub fn expires(&self) -> DateTime<Utc> {
        self.deleted.at + Duration::days(KEEP_DAYS)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(bound(serialize = "R: Serialize", deserialize = "R: DeserializeOwned"))]
struct Stored<R> {
    #[serde(default)]
    items: BTreeMap<String, Trashed<R>>,
}

/// One kind's deleted records.
pub struct Trash<R> {
    store: Option<Store>,
    /// The file couldn't be read (a disk or permissions error): nothing is saved over it, so
    /// deleting fails instead of losing what's in it.
    unreadable: bool,
    items: Mutex<BTreeMap<String, Trashed<R>>>,
}

impl<R> std::fmt::Debug for Trash<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Trash").field("items", &self.items.lock().len()).finish()
    }
}

impl<R: Clone + Serialize + DeserializeOwned> Trash<R> {
    /// Open `kind`'s trash (`automations`, `scripts`, `scenes`) in `config_dir`, or keep it in
    /// memory only when there is none.
    pub fn open(config_dir: Option<&Path>, kind: &str) -> Self {
        let store = Store::new(config_dir, &format!("runewatt.trash.{kind}"), 1, 1);
        let mut unreadable = false;
        let items = match store.as_ref().map(Store::load::<Stored<R>>) {
            Some(Ok(Some(s))) => s.items,
            Some(Err(e)) => {
                unreadable = matches!(e, runewatt_core::storage::StorageError::Io { .. });
                tracing::error!("recently deleted {kind} not loaded: {e}");
                BTreeMap::new()
            }
            _ => BTreeMap::new(),
        };
        Self { store, unreadable, items: Mutex::new(items) }
    }

    fn save(&self, items: &BTreeMap<String, Trashed<R>>) -> Result<(), ApiError> {
        if self.unreadable {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "unknown_error",
                "the recently deleted list couldn't be read when Runewatt started, so nothing is deleted (it would be lost); see the log, then restart",
            ));
        }
        if let Some(s) = &self.store {
            s.save(&Stored { items: items.clone() })
                .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "unknown_error", e.to_string()))?;
        }
        Ok(())
    }

    /// Keep `record`, deleted by `by`. Returns the ids dropped for good: expired ones, and the
    /// oldest when there are more than [`MAX_ITEMS`].
    pub fn put(&self, id: &str, record: R, by: Editor) -> Result<Vec<String>, ApiError> {
        let mut items = self.items.lock();
        let mut next = items.clone();
        let mut gone = expired(&mut next, runewatt_core::time::now());
        next.insert(id.to_owned(), Trashed { record, deleted: by });
        while next.len() > MAX_ITEMS {
            let Some(oldest) = next.iter().min_by_key(|(_, t)| t.deleted.at).map(|(k, _)| k.clone()) else { break };
            next.remove(&oldest);
            gone.push(oldest);
        }
        self.save(&next)?;
        *items = next;
        Ok(gone)
    }

    /// One deleted record (unless it has expired).
    pub fn get(&self, id: &str) -> Option<Trashed<R>> {
        let now = runewatt_core::time::now();
        self.items.lock().get(id).filter(|t| t.expires() > now).cloned()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.items.lock().contains_key(id)
    }

    /// What's kept, most recently deleted first.
    pub fn list(&self) -> Vec<(String, Trashed<R>)> {
        let now = runewatt_core::time::now();
        let mut v: Vec<(String, Trashed<R>)> =
            self.items.lock().iter().filter(|(_, t)| t.expires() > now).map(|(k, t)| (k.clone(), t.clone())).collect();
        v.sort_by(|a, b| b.1.deleted.at.cmp(&a.1.deleted.at).then_with(|| a.0.cmp(&b.0)));
        v
    }

    /// Take one out (to restore it, or to drop it for good).
    pub fn remove(&self, id: &str) -> Result<Option<Trashed<R>>, ApiError> {
        let mut items = self.items.lock();
        if !items.contains_key(id) {
            return Ok(None);
        }
        let mut next = items.clone();
        let t = next.remove(id);
        self.save(&next)?;
        *items = next;
        Ok(t)
    }

    /// Drop what has expired by `now`; returns their ids.
    pub fn purge_expired(&self, now: DateTime<Utc>) -> Vec<String> {
        let mut items = self.items.lock();
        let mut next = items.clone();
        let gone = expired(&mut next, now);
        if gone.is_empty() {
            return gone;
        }
        match self.save(&next) {
            Ok(()) => {
                *items = next;
                gone
            }
            Err(e) => {
                tracing::warn!("dropping expired deleted records: {}", e.message);
                Vec::new()
            }
        }
    }
}

fn expired<R>(items: &mut BTreeMap<String, Trashed<R>>, now: DateTime<Utc>) -> Vec<String> {
    let gone: Vec<String> = items.iter().filter(|(_, t)| t.expires() <= now).map(|(k, _)| k.clone()).collect();
    for k in &gone {
        items.remove(k);
    }
    gone
}

/// Call `purge` on `owner` once an hour while it lives (when there's a runtime to do it on).
pub fn purge_hourly<T: Send + Sync + 'static>(owner: Weak<T>, purge: fn(&T)) {
    let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
    rt.spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        tick.tick().await;
        loop {
            tick.tick().await;
            let Some(o) = owner.upgrade() else { break };
            purge(&o);
        }
    });
}

/// A trashed record as lists show it.
pub(crate) fn summary<R>(id: &str, name: &str, t: &Trashed<R>) -> TrashedItem {
    TrashedItem {
        id: id.to_owned(),
        name: name.to_owned(),
        deleted: t.deleted.clone(),
        expires: t.expires(),
        enabled: None,
        versions: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by(days_ago: i64) -> Editor {
        Editor { at: runewatt_core::time::now() - Duration::days(days_ago), ..Editor::imported() }
    }

    #[test]
    fn keeps_restores_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        let t: Trash<String> = Trash::open(Some(dir.path()), "things");
        assert!(t.put("a", "first".into(), by(0)).unwrap().is_empty());
        t.put("b", "second".into(), by(KEEP_DAYS + 1)).unwrap();
        // b had already expired: dropped by the next put, and never listed.
        assert_eq!(t.put("c", "third".into(), by(1)).unwrap(), ["b"]);
        assert_eq!(t.list().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        // Kept on disk, in its own file.
        assert!(dir.path().join(".storage/runewatt.trash.things").exists());
        let again: Trash<String> = Trash::open(Some(dir.path()), "things");
        assert_eq!(again.get("a").unwrap().record, "first");
        assert_eq!(again.remove("a").unwrap().unwrap().record, "first");
        assert!(again.get("a").is_none());
        assert_eq!(again.purge_expired(runewatt_core::time::now() + Duration::days(KEEP_DAYS)), ["c"]);
        assert!(again.list().is_empty());
    }

    #[test]
    fn keeps_at_most_max_items_dropping_the_oldest() {
        let t: Trash<u32> = Trash::open(None, "things");
        for i in 0..MAX_ITEMS {
            t.put(&format!("x{i:03}"), 0, by(2)).unwrap();
        }
        t.put("old", 0, by(5)).unwrap_or_default();
        // Over the limit: the oldest (the one just put) goes.
        assert!(t.get("old").is_none());
        assert_eq!(t.put("new", 1, by(0)).unwrap().len(), 1);
        assert!(t.get("new").is_some());
        assert_eq!(t.list().len(), MAX_ITEMS);
    }
}
