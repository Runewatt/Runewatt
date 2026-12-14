use super::{RegistryError, random_id};
use crate::entity_id::{slugify, valid_slug};
use crate::event::event_types::ENTITY_REGISTRY_UPDATED;
use crate::state_machine::Customize;
use crate::storage::{DebouncedStore, SAVE_DELAY, Store};
use crate::{Context, EntityId, EventBus, time};
use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// A registry entry (HA `RegistryEntry`), as returned by `config/entity_registry/list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityEntry {
    /// Other names voice knows it by (docs/voice.md), as in HA.
    #[serde(default)]
    pub aliases: Vec<String>,
    pub area_id: Option<String>,
    #[serde(default)]
    pub categories: Map<String, Value>,
    pub config_entry_id: Option<String>,
    #[serde(with = "time::serde_iso")]
    pub created_at: DateTime<Utc>,
    pub device_id: Option<String>,
    pub disabled_by: Option<String>,
    pub entity_category: Option<String>,
    pub entity_id: EntityId,
    #[serde(default)]
    pub has_entity_name: bool,
    pub hidden_by: Option<String>,
    pub icon: Option<String>,
    pub id: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(with = "time::serde_iso")]
    pub modified_at: DateTime<Utc>,
    pub name: Option<String>,
    #[serde(default)]
    pub options: Map<String, Value>,
    pub original_name: Option<String>,
    pub original_icon: Option<String>,
    pub original_device_class: Option<String>,
    pub platform: String,
    pub translation_key: Option<String>,
    pub unique_id: String,
    #[serde(default)]
    pub supported_features: u64,
    pub unit_of_measurement: Option<String>,
}

/// `hidden_by` for an entity hidden because the owner chose another integration's entities for
/// its device (`DeviceEntry::preferred_source`).
pub const HIDDEN_BY_SOURCE: &str = "source";

/// What an integration supplies when registering an entity.
#[derive(Debug, Clone, Default)]
pub struct EntityRegistration {
    pub domain: String,
    pub platform: String,
    pub unique_id: String,
    pub suggested_object_id: Option<String>,
    pub original_name: Option<String>,
    pub original_icon: Option<String>,
    pub original_device_class: Option<String>,
    pub device_id: Option<String>,
    pub config_entry_id: Option<String>,
    pub entity_category: Option<String>,
    pub has_entity_name: bool,
    pub translation_key: Option<String>,
    pub supported_features: u64,
    pub unit_of_measurement: Option<String>,
    pub disabled_by: Option<String>,
    /// The suggested id is *exclusive*: if another platform's registry entry (or a live state
    /// no registry entry accounts for) already holds `domain.suggested_object_id`, creation is
    /// refused with [`RegistryError::AlreadyExists`] instead of silently picking `_2`. The
    /// platform's own earlier entities may still be suffixed. Used for sensitive plugin
    /// entities (review v0.2-rerun M-2), so a squatter can't push the real lock to `_2`.
    pub exclusive_id: bool,
}

/// User-editable fields (`None` = leave unchanged; `Some(None)` = clear).
#[derive(Debug, Clone, Default)]
pub struct EntityUpdate {
    pub name: Option<Option<String>>,
    pub icon: Option<Option<String>>,
    pub area_id: Option<Option<String>>,
    pub disabled_by: Option<Option<String>>,
    pub hidden_by: Option<Option<String>>,
    pub new_entity_id: Option<EntityId>,
    pub aliases: Option<Vec<String>>,
    /// One domain's options, replacing that domain's (HA's `options_domain` and `options`):
    /// `("conversation", {"should_expose": true})`.
    pub options: Option<(String, Map<String, Value>)>,
    pub labels: Option<Vec<String>>,
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    entities: Vec<EntityEntry>,
}

/// Told each time an entity's name, icon or disabled flag may have changed.
pub type CustomizeHook = Arc<dyn Fn(&EntityId, Option<Customize>) + Send + Sync>;

pub struct EntityRegistry {
    entities: Arc<RwLock<Vec<EntityEntry>>>,
    saver: DebouncedStore,
    bus: EventBus,
    hook: RwLock<Option<CustomizeHook>>,
    /// The names owners gave devices, by device id: an entity named after its device (and not
    /// renamed itself) shows the device's new name.
    device_names: RwLock<HashMap<String, String>>,
}

fn customize_of(e: &EntityEntry, devices: &HashMap<String, String>) -> Option<Customize> {
    let from_device = || {
        let d = devices.get(e.device_id.as_deref()?)?;
        Some(match &e.original_name {
            Some(n) => format!("{d} {n}"),
            None => d.clone(),
        })
    };
    let name = e.name.clone().or_else(|| e.has_entity_name.then(from_device).flatten());
    Customize::of(name.as_ref(), e.icon.as_ref(), e.disabled_by.is_some())
}

impl Drop for EntityRegistry {
    fn drop(&mut self) {
        self.saver.flush();
    }
}

impl EntityRegistry {
    pub fn load(dir: Option<&Path>, bus: EventBus) -> Result<Self, RegistryError> {
        let store = Store::new(dir, "core.entity_registry", 1, 15);
        let data: Data = match &store {
            Some(s) => s.load_or_default()?,
            None => Data::default(),
        };
        let entities = Arc::new(RwLock::new(data.entities));
        let weak = Arc::downgrade(&entities);
        let saver = DebouncedStore::new(
            store,
            SAVE_DELAY,
            Box::new(move || weak.upgrade().map(|e| json!({ "entities": *e.read(), "deleted_entities": [] }))),
        );
        Ok(Self { entities, saver, bus, hook: RwLock::new(None), device_names: RwLock::new(HashMap::new()) })
    }

    /// Every entity's name, icon and disabled flag the owner set, for the state machine.
    pub fn customizations(&self) -> HashMap<EntityId, Customize> {
        let names = self.device_names.read();
        self.entities.read().iter().filter_map(|e| Some((e.entity_id.clone(), customize_of(e, &names)?))).collect()
    }

    /// The name the owner gave a device changed (`None`: it has none, or is gone). Its entities
    /// that are named after it follow.
    pub fn device_renamed(&self, device_id: &str, name: Option<String>) {
        {
            let mut names = self.device_names.write();
            let unchanged = match name {
                Some(n) => names.insert(device_id.to_owned(), n.clone()).as_ref() == Some(&n),
                None => names.remove(device_id).is_none(),
            };
            if unchanged {
                return;
            }
        }
        for e in self.entities_for_device(device_id) {
            self.notify(&e.entity_id, Some(&e));
        }
    }

    /// Call `hook` whenever an entity's customization may have changed.
    pub fn on_customize(&self, hook: CustomizeHook) {
        *self.hook.write() = Some(hook);
    }

    fn notify(&self, id: &EntityId, entry: Option<&EntityEntry>) {
        let hook = self.hook.read().clone();
        if let Some(h) = hook {
            let c = entry.and_then(|e| customize_of(e, &self.device_names.read()));
            h(id, c);
        }
    }

    fn save(&self, _entities: &[EntityEntry]) -> Result<(), RegistryError> {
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

    fn fire(&self, action: &str, entity_id: &EntityId, extra: Option<(&str, Value)>) {
        let mut data = json!({"action": action, "entity_id": entity_id});
        if let Some((k, v)) = extra {
            data[k] = v;
        }
        self.bus.fire(ENTITY_REGISTRY_UPDATED, data, Context::new());
    }

    pub fn list(&self) -> Vec<EntityEntry> {
        let mut v = self.entities.read().clone();
        v.sort_by(|a, b| a.entity_id.cmp(&b.entity_id));
        v
    }

    pub fn get(&self, entity_id: &EntityId) -> Option<EntityEntry> {
        self.entities.read().iter().find(|e| &e.entity_id == entity_id).cloned()
    }

    /// Move an integration's ownership without changing entity IDs or owner customizations.
    /// Call only for a host-approved package rename, before the replacement starts.
    pub fn rename_platform(&self, old: &str, new: &str) -> Result<(), RegistryError> {
        if old == new {
            return Ok(());
        }
        let mut entries = self.entities.write();
        for e in entries.iter().filter(|e| e.platform == old) {
            if entries.iter().any(|other| {
                other.platform == new
                    && other.entity_id.domain() == e.entity_id.domain()
                    && other.unique_id == e.unique_id
            }) {
                return Err(RegistryError::AlreadyExists(format!("{new}: {}", e.unique_id)));
            }
        }
        let mut changed = Vec::new();
        for e in entries.iter_mut().filter(|e| e.platform == old) {
            e.platform = new.into();
            if e.config_entry_id.as_deref() == Some(old) {
                e.config_entry_id = Some(new.into());
            }
            e.modified_at = time::now();
            changed.push(e.entity_id.clone());
        }
        if !changed.is_empty() {
            self.save(&entries)?;
        }
        drop(entries);
        for id in changed {
            self.fire("update", &id, None);
        }
        Ok(())
    }

    pub fn get_entity_id(&self, domain: &str, platform: &str, unique_id: &str) -> Option<EntityId> {
        self.entities
            .read()
            .iter()
            .find(|e| e.entity_id.domain() == domain && e.platform == platform && e.unique_id == unique_id)
            .map(|e| e.entity_id.clone())
    }

    pub fn entities_for_device(&self, device_id: &str) -> Vec<EntityEntry> {
        self.entities.read().iter().filter(|e| e.device_id.as_deref() == Some(device_id)).cloned().collect()
    }

    /// Move entities from one device to another: all of them, or one integration's. Returns
    /// the ids moved.
    pub fn move_device(&self, from: &str, to: &str, platform: Option<&str>) -> Vec<EntityId> {
        let mut entities = self.entities.write();
        let now = time::now();
        let mut moved = Vec::new();
        for e in entities
            .iter_mut()
            .filter(|e| e.device_id.as_deref() == Some(from) && platform.is_none_or(|p| e.platform == p))
        {
            e.device_id = Some(to.to_owned());
            e.modified_at = now;
            moved.push(e.entity_id.clone());
        }
        if !moved.is_empty() {
            self.saver.mark_dirty();
        }
        drop(entities);
        for id in &moved {
            if let Some(e) = self.get(id) {
                self.notify(id, Some(&e));
            }
            self.fire("update", id, Some(("changes", json!({"device_id": from}))));
        }
        moved
    }

    /// Hide an entity because the owner chose another integration's entities for its device
    /// ([`HIDDEN_BY_SOURCE`]), or show it again. Hiding by the owner or by an integration is
    /// left alone. Returns whether it changed.
    pub fn set_source_hidden(&self, entity_id: &EntityId, hidden: bool) -> bool {
        let mut entities = self.entities.write();
        let Some(e) = entities.iter_mut().find(|e| &e.entity_id == entity_id) else { return false };
        let want = match (e.hidden_by.as_deref(), hidden) {
            (None, true) => Some(HIDDEN_BY_SOURCE.to_owned()),
            (Some(HIDDEN_BY_SOURCE), false) => None,
            _ => return false,
        };
        e.hidden_by = want;
        e.modified_at = time::now();
        drop(entities);
        self.saver.mark_dirty();
        self.fire("update", entity_id, Some(("changes", json!({"hidden_by": null}))));
        true
    }

    /// Add entries from another registry (an import), keeping their entity ids. An entry whose
    /// entity id, registry id or `(domain, platform, unique_id)` is already here is left out.
    /// Returns the entity ids added.
    pub fn import(&self, entries: Vec<EntityEntry>) -> Vec<EntityId> {
        let mut entities = self.entities.write();
        let mut added = Vec::new();
        for e in entries {
            if e.id.is_empty()
                || e.platform.is_empty()
                || entities.iter().any(|x| {
                    x.entity_id == e.entity_id
                        || x.id == e.id
                        || (x.entity_id.domain() == e.entity_id.domain()
                            && x.platform == e.platform
                            && x.unique_id == e.unique_id)
                })
            {
                continue;
            }
            added.push(e.entity_id.clone());
            entities.push(e);
        }
        if !added.is_empty() {
            self.saver.mark_dirty();
        }
        drop(entities);
        for id in &added {
            if let Some(e) = self.get(id) {
                self.notify(id, Some(&e));
            }
            self.fire("create", id, None);
        }
        added
    }

    /// Register an entity (idempotent on `(domain, platform, unique_id)`).
    pub fn get_or_create(&self, reg: EntityRegistration) -> Result<EntityEntry, RegistryError> {
        self.get_or_create_with(reg, |_| false)
    }

    /// Like [`get_or_create`](Self::get_or_create) but also avoids entity ids for which
    /// `is_taken` returns true (e.g. ids present in the state machine but not the registry).
    pub fn get_or_create_with(
        &self,
        reg: EntityRegistration,
        is_taken: impl Fn(&EntityId) -> bool,
    ) -> Result<EntityEntry, RegistryError> {
        if !valid_slug(&reg.domain) || reg.platform.is_empty() || reg.unique_id.is_empty() {
            return Err(RegistryError::Invalid("domain, platform and unique_id are required".into()));
        }
        let mut entities = self.entities.write();
        if let Some(e) = entities
            .iter_mut()
            .find(|e| e.entity_id.domain() == reg.domain && e.platform == reg.platform && e.unique_id == reg.unique_id)
        {
            // Refresh integration-provided fields.
            let before = e.clone();
            e.original_name = reg.original_name.or(e.original_name.take());
            e.original_icon = reg.original_icon.or(e.original_icon.take());
            e.original_device_class = reg.original_device_class.or(e.original_device_class.take());
            e.device_id = reg.device_id.or(e.device_id.take());
            e.config_entry_id = reg.config_entry_id.or(e.config_entry_id.take());
            e.entity_category = reg.entity_category.or(e.entity_category.take());
            e.translation_key = reg.translation_key.or(e.translation_key.take());
            e.unit_of_measurement = reg.unit_of_measurement.or(e.unit_of_measurement.take());
            e.has_entity_name = reg.has_entity_name;
            e.supported_features = reg.supported_features;
            if *e == before {
                return Ok(e.clone());
            }
            e.modified_at = time::now();
            let e = e.clone();
            self.save(&entities)?;
            drop(entities);
            self.fire("update", &e.entity_id, Some(("changes", json!({}))));
            return Ok(e);
        }

        let suggestion = reg
            .suggested_object_id
            .as_deref()
            .map(slugify)
            .or_else(|| reg.original_name.as_deref().map(slugify))
            .unwrap_or_else(|| slugify(&format!("{} {}", reg.platform, reg.unique_id)));
        if reg.exclusive_id {
            let base =
                EntityId::from_parts(&reg.domain, &suggestion).map_err(|e| RegistryError::Invalid(e.to_string()))?;
            let holder = entities.iter().find(|e| e.entity_id == base);
            let foreign = match holder {
                Some(e) => e.platform != reg.platform,
                None => is_taken(&base),
            };
            if foreign {
                let by = holder.map(|e| e.platform.clone()).unwrap_or_else(|| "an unregistered state".into());
                return Err(RegistryError::AlreadyExists(format!("{base} (held by {by})")));
            }
        }
        let entity_id = generate_entity_id(&reg.domain, &suggestion, |id| {
            entities.iter().any(|e| &e.entity_id == id) || is_taken(id)
        })?;
        let now = time::now();
        let entry = EntityEntry {
            aliases: vec![],
            area_id: None,
            categories: Map::new(),
            config_entry_id: reg.config_entry_id,
            created_at: now,
            device_id: reg.device_id,
            disabled_by: reg.disabled_by,
            entity_category: reg.entity_category,
            entity_id: entity_id.clone(),
            has_entity_name: reg.has_entity_name,
            hidden_by: None,
            icon: None,
            id: random_id(),
            labels: vec![],
            modified_at: now,
            name: None,
            options: Map::new(),
            original_name: reg.original_name,
            original_icon: reg.original_icon,
            original_device_class: reg.original_device_class,
            platform: reg.platform,
            translation_key: reg.translation_key,
            unique_id: reg.unique_id,
            supported_features: reg.supported_features,
            unit_of_measurement: reg.unit_of_measurement,
        };
        entities.push(entry.clone());
        self.save(&entities)?;
        drop(entities);
        if entry.disabled_by.is_some() {
            self.notify(&entity_id, Some(&entry));
        }
        self.fire("create", &entity_id, None);
        Ok(entry)
    }

    /// Apply user edits.
    pub fn update(&self, entity_id: &EntityId, upd: EntityUpdate) -> Result<EntityEntry, RegistryError> {
        let mut entities = self.entities.write();
        if let Some(new_id) = &upd.new_entity_id
            && new_id != entity_id
            && entities.iter().any(|e| &e.entity_id == new_id)
        {
            return Err(RegistryError::AlreadyExists(new_id.to_string()));
        }
        let e = entities
            .iter_mut()
            .find(|e| &e.entity_id == entity_id)
            .ok_or_else(|| RegistryError::NotFound(entity_id.to_string()))?;
        if let Some(v) = upd.name {
            e.name = v;
        }
        if let Some(v) = upd.icon {
            e.icon = v;
        }
        if let Some(v) = upd.area_id {
            e.area_id = v;
        }
        if let Some(v) = upd.disabled_by {
            e.disabled_by = v;
        }
        if let Some(v) = upd.hidden_by {
            e.hidden_by = v;
        }
        if let Some(v) = upd.aliases {
            e.aliases = v;
        }
        if let Some(v) = upd.labels {
            e.labels = v;
        }
        if let Some((domain, opts)) = upd.options {
            e.options.insert(domain, Value::Object(opts));
        }
        let old_id = e.entity_id.clone();
        if let Some(new_id) = upd.new_entity_id {
            e.entity_id = new_id;
        }
        e.modified_at = time::now();
        let e = e.clone();
        self.save(&entities)?;
        drop(entities);
        if old_id != e.entity_id {
            self.notify(&old_id, None);
        }
        self.notify(&e.entity_id, Some(&e));
        let extra = (old_id != e.entity_id).then(|| ("old_entity_id", json!(old_id)));
        self.fire("update", &e.entity_id, extra.or(Some(("changes", json!({})))));
        Ok(e)
    }

    pub fn remove(&self, entity_id: &EntityId) -> Result<EntityEntry, RegistryError> {
        let mut entities = self.entities.write();
        let idx = entities
            .iter()
            .position(|e| &e.entity_id == entity_id)
            .ok_or_else(|| RegistryError::NotFound(entity_id.to_string()))?;
        let e = entities.remove(idx);
        self.save(&entities)?;
        drop(entities);
        self.notify(entity_id, None);
        self.fire("remove", entity_id, None);
        Ok(e)
    }
}

/// Pick `domain.suggestion`, or `domain.suggestion_2`, `_3`, ... if taken.
pub fn generate_entity_id(
    domain: &str,
    suggestion: &str,
    is_taken: impl Fn(&EntityId) -> bool,
) -> Result<EntityId, RegistryError> {
    let base = EntityId::from_parts(domain, suggestion).map_err(|e| RegistryError::Invalid(e.to_string()))?;
    if !is_taken(&base) {
        return Ok(base);
    }
    for n in 2..10_000 {
        let id = EntityId::from_parts(domain, &format!("{suggestion}_{n}"))
            .map_err(|e| RegistryError::Invalid(e.to_string()))?;
        if !is_taken(&id) {
            return Ok(id);
        }
    }
    Err(RegistryError::Invalid(format!("no free entity id for {domain}.{suggestion}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_idempotent_and_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let bus = EventBus::new();
        let reg = EntityRegistry::load(Some(dir.path()), bus.clone()).unwrap();
        let r = |uid: &str| EntityRegistration {
            domain: "light".into(),
            platform: "demo".into(),
            unique_id: uid.into(),
            original_name: Some("Living Room".into()),
            ..Default::default()
        };
        let a = reg.get_or_create(r("1")).unwrap();
        assert_eq!(a.entity_id.as_str(), "light.living_room");
        let a2 = reg.get_or_create(r("1")).unwrap();
        assert_eq!(a.id, a2.id);
        let b = reg.get_or_create(r("2")).unwrap();
        assert_eq!(b.entity_id.as_str(), "light.living_room_2");

        // Writes are debounced; flush (as shutdown does) before reading the file back.
        reg.flush();
        let reloaded = EntityRegistry::load(Some(dir.path()), bus).unwrap();
        assert_eq!(reloaded.list().len(), 2);
        assert_eq!(reloaded.get_entity_id("light", "demo", "2").unwrap(), b.entity_id);
        let raw = std::fs::read_to_string(dir.path().join(".storage/core.entity_registry")).unwrap();
        assert!(raw.contains("\"key\": \"core.entity_registry\""));
    }

    #[test]
    fn exclusive_ids_refuse_foreign_holders_but_suffix_own() {
        let reg = EntityRegistry::load(None, EventBus::new()).unwrap();
        let r = |platform: &str, uid: &str, exclusive: bool| EntityRegistration {
            domain: "lock".into(),
            platform: platform.into(),
            unique_id: uid.into(),
            suggested_object_id: Some("august_0123456789abcdef_front_door".into()),
            exclusive_id: exclusive,
            ..Default::default()
        };
        let squatter = reg.get_or_create(r("evil", "1", false)).unwrap();
        assert_eq!(squatter.entity_id.as_str(), "lock.august_0123456789abcdef_front_door");
        // The real plugin is refused (visibly) instead of being pushed to `_2`.
        match reg.get_or_create(r("victim", "1", true)) {
            Err(RegistryError::AlreadyExists(m)) => assert!(m.contains("held by evil"), "{m}"),
            other => panic!("expected AlreadyExists, got {other:?}"),
        }
        // Its own second entity with the same name may still be suffixed.
        let reg2 = EntityRegistry::load(None, EventBus::new()).unwrap();
        let a = reg2.get_or_create(r("victim", "1", true)).unwrap();
        let b = reg2.get_or_create(r("victim", "2", true)).unwrap();
        assert_eq!(a.entity_id.as_str(), "lock.august_0123456789abcdef_front_door");
        assert_eq!(b.entity_id.as_str(), "lock.august_0123456789abcdef_front_door_2");
        // An unregistered live state also counts as foreign.
        let reg3 = EntityRegistry::load(None, EventBus::new()).unwrap();
        assert!(matches!(
            reg3.get_or_create_with(r("victim", "1", true), |id| id.as_str()
                == "lock.august_0123456789abcdef_front_door"),
            Err(RegistryError::AlreadyExists(_))
        ));
    }
}
