use super::RegistryError;
use crate::entity_id::slugify;
use crate::event::event_types::AREA_REGISTRY_UPDATED;
use crate::storage::{DebouncedStore, SAVE_DELAY, Store};
use crate::{Context, EventBus, time};
use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AreaEntry {
    pub area_id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub floor_id: Option<String>,
    #[serde(default)]
    pub humidity_entity_id: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub picture: Option<String>,
    #[serde(default)]
    pub temperature_entity_id: Option<String>,
    #[serde(with = "time::serde_iso")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "time::serde_iso")]
    pub modified_at: DateTime<Utc>,
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    areas: Vec<AreaEntry>,
}

/// Owner edits to an area (`None` = leave unchanged; `Some(None)` = clear).
#[derive(Debug, Clone, Default)]
pub struct AreaUpdate {
    pub name: Option<String>,
    pub icon: Option<Option<String>>,
    pub aliases: Option<Vec<String>>,
    pub picture: Option<Option<String>>,
    pub floor_id: Option<Option<String>>,
    pub labels: Option<Vec<String>>,
}

pub struct AreaRegistry {
    areas: Arc<RwLock<Vec<AreaEntry>>>,
    saver: DebouncedStore,
    bus: EventBus,
}

impl Drop for AreaRegistry {
    fn drop(&mut self) {
        self.saver.flush();
    }
}

impl AreaRegistry {
    pub fn load(dir: Option<&Path>, bus: EventBus) -> Result<Self, RegistryError> {
        let store = Store::new(dir, "core.area_registry", 1, 7);
        let data: Data = match &store {
            Some(s) => s.load_or_default()?,
            None => Data::default(),
        };
        let areas = Arc::new(RwLock::new(data.areas));
        let weak = Arc::downgrade(&areas);
        let saver = DebouncedStore::new(
            store,
            SAVE_DELAY,
            Box::new(move || weak.upgrade().map(|a| json!({ "areas": *a.read() }))),
        );
        Ok(Self { areas, saver, bus })
    }

    fn save(&self, _areas: &[AreaEntry]) -> Result<(), RegistryError> {
        self.saver.mark_dirty();
        Ok(())
    }

    /// Write pending changes now (call on shutdown).
    pub fn flush(&self) {
        self.saver.flush();
    }

    /// Write pending changes and stop the save thread (call on shutdown).
    pub fn close(&self) {
        self.saver.close();
    }

    pub fn list(&self) -> Vec<AreaEntry> {
        self.areas.read().clone()
    }

    pub fn get(&self, area_id: &str) -> Option<AreaEntry> {
        self.areas.read().iter().find(|a| a.area_id == area_id).cloned()
    }

    pub fn get_by_name(&self, name: &str) -> Option<AreaEntry> {
        let n = name.to_lowercase();
        self.areas.read().iter().find(|a| a.name.to_lowercase() == n).cloned()
    }

    /// Create an area; its id is the slugified name (deduplicated).
    pub fn create(&self, name: &str) -> Result<AreaEntry, RegistryError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(RegistryError::Invalid("area name must not be empty".into()));
        }
        let mut areas = self.areas.write();
        if areas.iter().any(|a| a.name.eq_ignore_ascii_case(name)) {
            return Err(RegistryError::AlreadyExists(format!("area {name:?}")));
        }
        let base = slugify(name);
        let mut id = base.clone();
        let mut n = 2;
        while areas.iter().any(|a| a.area_id == id) {
            id = format!("{base}_{n}");
            n += 1;
        }
        let now = time::now();
        let entry = AreaEntry {
            area_id: id,
            name: name.to_owned(),
            aliases: vec![],
            floor_id: None,
            humidity_entity_id: None,
            icon: None,
            labels: vec![],
            picture: None,
            temperature_entity_id: None,
            created_at: now,
            modified_at: now,
        };
        areas.push(entry.clone());
        self.save(&areas)?;
        drop(areas);
        self.bus.fire(AREA_REGISTRY_UPDATED, json!({"action": "create", "area_id": entry.area_id}), Context::new());
        Ok(entry)
    }

    /// Add areas from another registry (an import), keeping their ids. An area whose id or
    /// name is already here is left out. Returns the ids added.
    pub fn import(&self, entries: Vec<AreaEntry>) -> Vec<String> {
        let mut areas = self.areas.write();
        let mut added = Vec::new();
        for e in entries {
            if e.area_id.is_empty()
                || e.name.trim().is_empty()
                || areas.iter().any(|a| a.area_id == e.area_id || a.name.eq_ignore_ascii_case(&e.name))
            {
                continue;
            }
            added.push(e.area_id.clone());
            areas.push(e);
        }
        if !added.is_empty() {
            self.saver.mark_dirty();
        }
        drop(areas);
        for id in &added {
            self.bus.fire(AREA_REGISTRY_UPDATED, json!({"action": "create", "area_id": id}), Context::new());
        }
        added
    }

    /// Change an area's name, icon, aliases, picture, floor or labels.
    pub fn update(&self, area_id: &str, upd: AreaUpdate) -> Result<AreaEntry, RegistryError> {
        let mut areas = self.areas.write();
        if let Some(name) = &upd.name {
            let name = name.trim();
            if name.is_empty() {
                return Err(RegistryError::Invalid("area name must not be empty".into()));
            }
            if areas.iter().any(|a| a.area_id != area_id && a.name.eq_ignore_ascii_case(name)) {
                return Err(RegistryError::AlreadyExists(format!("area {name:?}")));
            }
        }
        let a = areas
            .iter_mut()
            .find(|a| a.area_id == area_id)
            .ok_or_else(|| RegistryError::NotFound(format!("area {area_id}")))?;
        if let Some(n) = upd.name {
            a.name = n.trim().to_owned();
        }
        if let Some(i) = upd.icon {
            a.icon = i;
        }
        if let Some(al) = upd.aliases {
            a.aliases = al;
        }
        if let Some(p) = upd.picture {
            a.picture = p;
        }
        if let Some(f) = upd.floor_id {
            a.floor_id = f;
        }
        if let Some(l) = upd.labels {
            a.labels = l;
        }
        a.modified_at = time::now();
        let a = a.clone();
        self.save(&areas)?;
        drop(areas);
        self.bus.fire(AREA_REGISTRY_UPDATED, json!({"action": "update", "area_id": area_id}), Context::new());
        Ok(a)
    }

    /// Get an area by name, creating it if needed.
    pub fn get_or_create(&self, name: &str) -> Result<AreaEntry, RegistryError> {
        match self.get_by_name(name) {
            Some(a) => Ok(a),
            None => self.create(name),
        }
    }

    pub fn remove(&self, area_id: &str) -> Result<(), RegistryError> {
        let mut areas = self.areas.write();
        let before = areas.len();
        areas.retain(|a| a.area_id != area_id);
        if areas.len() == before {
            return Err(RegistryError::NotFound(format!("area {area_id}")));
        }
        self.save(&areas)?;
        drop(areas);
        self.bus.fire(AREA_REGISTRY_UPDATED, json!({"action": "remove", "area_id": area_id}), Context::new());
        Ok(())
    }
}
