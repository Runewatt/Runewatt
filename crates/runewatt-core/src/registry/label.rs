//! Labels: tags the owner puts on entities, devices, areas and automations to group them
//! across rooms (HA's `core.label_registry`).

use super::RegistryError;
use super::floor::unique_id;
use crate::event::event_types::LABEL_REGISTRY_UPDATED;
use crate::storage::{DebouncedStore, SAVE_DELAY, Store};
use crate::{Context, EventBus, time};
use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabelEntry {
    pub label_id: String,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(with = "time::serde_iso")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "time::serde_iso")]
    pub modified_at: DateTime<Utc>,
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    labels: Vec<LabelEntry>,
}

/// Owner edits to a label (`None` = leave unchanged; `Some(None)` = clear).
#[derive(Debug, Clone, Default)]
pub struct LabelUpdate {
    pub name: Option<String>,
    pub icon: Option<Option<String>>,
    pub color: Option<Option<String>>,
    pub description: Option<Option<String>>,
}

pub struct LabelRegistry {
    labels: Arc<RwLock<Vec<LabelEntry>>>,
    saver: DebouncedStore,
    bus: EventBus,
}

impl Drop for LabelRegistry {
    fn drop(&mut self) {
        self.saver.flush();
    }
}

impl LabelRegistry {
    pub fn load(dir: Option<&Path>, bus: EventBus) -> Result<Self, RegistryError> {
        let store = Store::new(dir, "core.label_registry", 1, 2);
        let data: Data = match &store {
            Some(s) => s.load_or_default()?,
            None => Data::default(),
        };
        let labels = Arc::new(RwLock::new(data.labels));
        let weak = Arc::downgrade(&labels);
        let saver = DebouncedStore::new(
            store,
            SAVE_DELAY,
            Box::new(move || weak.upgrade().map(|l| json!({ "labels": *l.read() }))),
        );
        Ok(Self { labels, saver, bus })
    }

    fn fire(&self, action: &str, label_id: &str) {
        self.bus.fire(LABEL_REGISTRY_UPDATED, json!({"action": action, "label_id": label_id}), Context::new());
    }

    /// Write pending changes now (call on shutdown).
    pub fn flush(&self) {
        self.saver.flush();
    }

    /// Write pending changes and stop the save thread (call on shutdown).
    pub fn close(&self) {
        self.saver.close();
    }

    pub fn list(&self) -> Vec<LabelEntry> {
        self.labels.read().clone()
    }

    pub fn get(&self, label_id: &str) -> Option<LabelEntry> {
        self.labels.read().iter().find(|l| l.label_id == label_id).cloned()
    }

    /// Make a label; its id is the slugified name (deduplicated).
    pub fn create(&self, name: &str, upd: LabelUpdate) -> Result<LabelEntry, RegistryError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(RegistryError::Invalid("label name must not be empty".into()));
        }
        let mut labels = self.labels.write();
        if labels.iter().any(|l| l.name.eq_ignore_ascii_case(name)) {
            return Err(RegistryError::AlreadyExists(format!("label {name:?}")));
        }
        let now = time::now();
        let mut entry = LabelEntry {
            label_id: unique_id(name, |id| labels.iter().any(|l| l.label_id == id)),
            name: name.to_owned(),
            color: None,
            description: None,
            icon: None,
            created_at: now,
            modified_at: now,
        };
        apply(&mut entry, LabelUpdate { name: None, ..upd })?;
        labels.push(entry.clone());
        self.saver.mark_dirty();
        drop(labels);
        self.fire("create", &entry.label_id);
        Ok(entry)
    }

    /// Add labels from another registry (an import), keeping their ids. One whose id or name
    /// is already here is left out. Returns the ids added.
    pub fn import(&self, entries: Vec<LabelEntry>) -> Vec<String> {
        let mut labels = self.labels.write();
        let mut added = Vec::new();
        for e in entries {
            if e.label_id.is_empty()
                || e.name.trim().is_empty()
                || labels.iter().any(|l| l.label_id == e.label_id || l.name.eq_ignore_ascii_case(&e.name))
            {
                continue;
            }
            added.push(e.label_id.clone());
            labels.push(e);
        }
        if !added.is_empty() {
            self.saver.mark_dirty();
        }
        drop(labels);
        for id in &added {
            self.fire("create", id);
        }
        added
    }

    pub fn update(&self, label_id: &str, upd: LabelUpdate) -> Result<LabelEntry, RegistryError> {
        let mut labels = self.labels.write();
        if let Some(name) = &upd.name
            && labels.iter().any(|l| l.label_id != label_id && l.name.eq_ignore_ascii_case(name.trim()))
        {
            return Err(RegistryError::AlreadyExists(format!("label {:?}", name.trim())));
        }
        let l = labels
            .iter_mut()
            .find(|l| l.label_id == label_id)
            .ok_or_else(|| RegistryError::NotFound(format!("label {label_id}")))?;
        apply(l, upd)?;
        l.modified_at = time::now();
        let l = l.clone();
        self.saver.mark_dirty();
        drop(labels);
        self.fire("update", label_id);
        Ok(l)
    }

    /// Delete a label. [`super::Registries::remove_label`] also takes it off what had it.
    pub(super) fn remove(&self, label_id: &str) -> Result<(), RegistryError> {
        let mut labels = self.labels.write();
        let before = labels.len();
        labels.retain(|l| l.label_id != label_id);
        if labels.len() == before {
            return Err(RegistryError::NotFound(format!("label {label_id}")));
        }
        self.saver.mark_dirty();
        drop(labels);
        self.fire("remove", label_id);
        Ok(())
    }
}

fn apply(l: &mut LabelEntry, upd: LabelUpdate) -> Result<(), RegistryError> {
    if let Some(n) = upd.name {
        let n = n.trim();
        if n.is_empty() {
            return Err(RegistryError::Invalid("label name must not be empty".into()));
        }
        l.name = n.to_owned();
    }
    if let Some(i) = upd.icon {
        l.icon = i;
    }
    if let Some(c) = upd.color {
        l.color = c;
    }
    if let Some(d) = upd.description {
        l.description = d;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_get_unique_ids_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let r = LabelRegistry::load(Some(dir.path()), EventBus::new()).unwrap();
        let cozy = r.create("Cozy", LabelUpdate { color: Some(Some("orange".into())), ..Default::default() }).unwrap();
        assert_eq!(cozy.label_id, "cozy");
        assert_eq!(cozy.color.as_deref(), Some("orange"));
        assert!(matches!(r.create("COZY", LabelUpdate::default()), Err(RegistryError::AlreadyExists(_))));
        assert!(matches!(r.create("", LabelUpdate::default()), Err(RegistryError::Invalid(_))));
        assert_eq!(r.create("Cozy!", LabelUpdate::default()).unwrap().label_id, "cozy_2");
        let upd = LabelUpdate {
            name: Some("Warm".into()),
            description: Some(Some("Soft light".into())),
            color: Some(None),
            ..Default::default()
        };
        r.update("cozy", upd).unwrap();
        assert!(matches!(
            r.update("cozy_2", LabelUpdate { name: Some("warm".into()), ..Default::default() }),
            Err(RegistryError::AlreadyExists(_))
        ));
        r.remove("cozy_2").unwrap();
        r.flush();
        let again = LabelRegistry::load(Some(dir.path()), EventBus::new()).unwrap();
        let labels = again.list();
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].label_id, "cozy");
        assert_eq!(labels[0].name, "Warm");
        assert_eq!(labels[0].description.as_deref(), Some("Soft light"));
        assert_eq!(labels[0].color, None);
    }
}
