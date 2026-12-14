//! Floors: the levels of the home, which areas are on (HA's `core.floor_registry`).

use super::RegistryError;
use crate::entity_id::slugify;
use crate::event::event_types::FLOOR_REGISTRY_UPDATED;
use crate::storage::{DebouncedStore, SAVE_DELAY, Store};
use crate::{Context, EventBus, time};
use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

/// How far up or down a floor's `level` can be.
pub const MAX_FLOOR_LEVEL: i64 = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FloorEntry {
    pub floor_id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub icon: Option<String>,
    /// 0 is the ground floor, negative ones are below it.
    #[serde(default)]
    pub level: Option<i64>,
    #[serde(with = "time::serde_iso")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "time::serde_iso")]
    pub modified_at: DateTime<Utc>,
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    floors: Vec<FloorEntry>,
}

/// Owner edits to a floor (`None` = leave unchanged; `Some(None)` = clear).
#[derive(Debug, Clone, Default)]
pub struct FloorUpdate {
    pub name: Option<String>,
    pub icon: Option<Option<String>>,
    pub aliases: Option<Vec<String>>,
    pub level: Option<Option<i64>>,
}

pub struct FloorRegistry {
    floors: Arc<RwLock<Vec<FloorEntry>>>,
    saver: DebouncedStore,
    bus: EventBus,
}

impl Drop for FloorRegistry {
    fn drop(&mut self) {
        self.saver.flush();
    }
}

/// `name`'s slug, made unique among `taken`.
pub(super) fn unique_id(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = slugify(name);
    let mut id = base.clone();
    let mut n = 2;
    while taken(&id) {
        id = format!("{base}_{n}");
        n += 1;
    }
    id
}

impl FloorRegistry {
    pub fn load(dir: Option<&Path>, bus: EventBus) -> Result<Self, RegistryError> {
        let store = Store::new(dir, "core.floor_registry", 1, 2);
        let data: Data = match &store {
            Some(s) => s.load_or_default()?,
            None => Data::default(),
        };
        let floors = Arc::new(RwLock::new(data.floors));
        let weak = Arc::downgrade(&floors);
        let saver = DebouncedStore::new(
            store,
            SAVE_DELAY,
            Box::new(move || weak.upgrade().map(|f| json!({ "floors": *f.read() }))),
        );
        Ok(Self { floors, saver, bus })
    }

    fn fire(&self, action: &str, floor_id: &str) {
        self.bus.fire(FLOOR_REGISTRY_UPDATED, json!({"action": action, "floor_id": floor_id}), Context::new());
    }

    /// Write pending changes now (call on shutdown).
    pub fn flush(&self) {
        self.saver.flush();
    }

    /// Write pending changes and stop the save thread (call on shutdown).
    pub fn close(&self) {
        self.saver.close();
    }

    pub fn list(&self) -> Vec<FloorEntry> {
        self.floors.read().clone()
    }

    pub fn get(&self, floor_id: &str) -> Option<FloorEntry> {
        self.floors.read().iter().find(|f| f.floor_id == floor_id).cloned()
    }

    /// Make a floor; its id is the slugified name (deduplicated).
    pub fn create(&self, name: &str, upd: FloorUpdate) -> Result<FloorEntry, RegistryError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(RegistryError::Invalid("floor name must not be empty".into()));
        }
        let mut floors = self.floors.write();
        if floors.iter().any(|f| f.name.eq_ignore_ascii_case(name)) {
            return Err(RegistryError::AlreadyExists(format!("floor {name:?}")));
        }
        let now = time::now();
        let mut entry = FloorEntry {
            floor_id: unique_id(name, |id| floors.iter().any(|f| f.floor_id == id)),
            name: name.to_owned(),
            aliases: vec![],
            icon: None,
            level: None,
            created_at: now,
            modified_at: now,
        };
        apply(&mut entry, FloorUpdate { name: None, ..upd })?;
        floors.push(entry.clone());
        self.saver.mark_dirty();
        drop(floors);
        self.fire("create", &entry.floor_id);
        Ok(entry)
    }

    /// Add floors from another registry (an import), keeping their ids. One whose id or name
    /// is already here is left out. Returns the ids added.
    pub fn import(&self, entries: Vec<FloorEntry>) -> Vec<String> {
        let mut floors = self.floors.write();
        let mut added = Vec::new();
        for e in entries {
            if e.floor_id.is_empty()
                || e.name.trim().is_empty()
                || floors.iter().any(|f| f.floor_id == e.floor_id || f.name.eq_ignore_ascii_case(&e.name))
            {
                continue;
            }
            added.push(e.floor_id.clone());
            floors.push(e);
        }
        if !added.is_empty() {
            self.saver.mark_dirty();
        }
        drop(floors);
        for id in &added {
            self.fire("create", id);
        }
        added
    }

    pub fn update(&self, floor_id: &str, upd: FloorUpdate) -> Result<FloorEntry, RegistryError> {
        let mut floors = self.floors.write();
        if let Some(name) = &upd.name
            && floors.iter().any(|f| f.floor_id != floor_id && f.name.eq_ignore_ascii_case(name.trim()))
        {
            return Err(RegistryError::AlreadyExists(format!("floor {:?}", name.trim())));
        }
        let f = floors
            .iter_mut()
            .find(|f| f.floor_id == floor_id)
            .ok_or_else(|| RegistryError::NotFound(format!("floor {floor_id}")))?;
        apply(f, upd)?;
        f.modified_at = time::now();
        let f = f.clone();
        self.saver.mark_dirty();
        drop(floors);
        self.fire("update", floor_id);
        Ok(f)
    }

    /// Delete a floor. [`super::Registries::remove_floor`] also takes it off its areas.
    pub(super) fn remove(&self, floor_id: &str) -> Result<(), RegistryError> {
        let mut floors = self.floors.write();
        let before = floors.len();
        floors.retain(|f| f.floor_id != floor_id);
        if floors.len() == before {
            return Err(RegistryError::NotFound(format!("floor {floor_id}")));
        }
        self.saver.mark_dirty();
        drop(floors);
        self.fire("remove", floor_id);
        Ok(())
    }
}

fn apply(f: &mut FloorEntry, upd: FloorUpdate) -> Result<(), RegistryError> {
    // Check everything before changing anything.
    if upd.name.as_ref().is_some_and(|n| n.trim().is_empty()) {
        return Err(RegistryError::Invalid("floor name must not be empty".into()));
    }
    if upd.level.flatten().is_some_and(|l| !(-MAX_FLOOR_LEVEL..=MAX_FLOOR_LEVEL).contains(&l)) {
        return Err(RegistryError::Invalid(format!("level must be between -{MAX_FLOOR_LEVEL} and {MAX_FLOOR_LEVEL}")));
    }
    if let Some(n) = upd.name {
        f.name = n.trim().to_owned();
    }
    if let Some(i) = upd.icon {
        f.icon = i;
    }
    if let Some(a) = upd.aliases {
        f.aliases = a;
    }
    if let Some(l) = upd.level {
        f.level = l;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floors_get_unique_ids_checked_levels_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let r = FloorRegistry::load(Some(dir.path()), EventBus::new()).unwrap();
        let ground = r.create("Ground floor", FloorUpdate { level: Some(Some(0)), ..Default::default() }).unwrap();
        assert_eq!(ground.floor_id, "ground_floor");
        assert!(matches!(r.create("ground FLOOR", FloorUpdate::default()), Err(RegistryError::AlreadyExists(_))));
        assert!(matches!(r.create("  ", FloorUpdate::default()), Err(RegistryError::Invalid(_))));
        let too_high = FloorUpdate { level: Some(Some(MAX_FLOOR_LEVEL + 1)), ..Default::default() };
        assert!(matches!(r.create("Sky", too_high), Err(RegistryError::Invalid(_))));
        let low = FloorUpdate { name: Some("Renamed".into()), level: Some(Some(i64::MIN)), ..Default::default() };
        assert!(matches!(r.update("ground_floor", low), Err(RegistryError::Invalid(_))));
        assert_eq!(r.get("ground_floor").unwrap().name, "Ground floor", "a refused update changes nothing");
        // A name that slugs the same as a taken id gets a number.
        let ground2 = r.create("Ground-floor!", FloorUpdate::default()).unwrap();
        assert_eq!(ground2.floor_id, "ground_floor_2");
        let up = FloorUpdate {
            name: Some("Upstairs".into()),
            icon: Some(Some("mdi:home-floor-1".into())),
            aliases: Some(vec!["first floor".into()]),
            level: Some(Some(1)),
        };
        r.update("ground_floor_2", up).unwrap();
        assert!(matches!(r.update("attic", FloorUpdate::default()), Err(RegistryError::NotFound(_))));
        r.remove("ground_floor").unwrap();
        assert!(r.remove("ground_floor").is_err());
        r.flush();
        let again = FloorRegistry::load(Some(dir.path()), EventBus::new()).unwrap();
        let floors = again.list();
        assert_eq!(floors.len(), 1);
        assert_eq!(floors[0].name, "Upstairs");
        assert_eq!(floors[0].level, Some(1));
        assert_eq!(floors[0].aliases, ["first floor"]);
        assert_eq!(floors[0].icon.as_deref(), Some("mdi:home-floor-1"));
    }
}
