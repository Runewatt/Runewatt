//! Entity, device, area, floor and label registries (persisted, HA-compatible JSON).

mod area;
mod device;
mod entity;
mod floor;
mod label;
mod sources;

pub use area::{AreaEntry, AreaRegistry, AreaUpdate};
pub use device::{
    DeviceEntry, DeviceInfo, DeviceRegistry, DeviceUpdate, LearnedMac, MAX_DEVICE_IDENTIFIERS, RenameHook,
    normalize_mac,
};
pub use entity::{CustomizeHook, EntityEntry, EntityRegistration, EntityRegistry, EntityUpdate, HIDDEN_BY_SOURCE};
pub use floor::{FloorEntry, FloorRegistry, FloorUpdate, MAX_FLOOR_LEVEL};
pub use label::{LabelEntry, LabelRegistry, LabelUpdate};
pub use sources::MacOutcome;

use crate::{EntityId, EventBus};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("{0} not found")]
    NotFound(String),
    #[error("{0} already exists")]
    AlreadyExists(String),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error(transparent)]
    Storage(#[from] crate::storage::StorageError),
}

/// All the registries together.
#[derive(Clone)]
pub struct Registries {
    pub entities: Arc<EntityRegistry>,
    pub devices: Arc<DeviceRegistry>,
    pub areas: Arc<AreaRegistry>,
    pub floors: Arc<FloorRegistry>,
    pub labels: Arc<LabelRegistry>,
}

impl Registries {
    /// Load (or create) registries; `config_dir = None` keeps everything in memory.
    pub fn load(config_dir: Option<&Path>, bus: EventBus) -> Result<Self, RegistryError> {
        let entities = Arc::new(EntityRegistry::load(config_dir, bus.clone())?);
        let devices = Arc::new(DeviceRegistry::load(config_dir, bus.clone())?);
        // Entities named after their device show the name its owner gave it.
        for d in devices.list() {
            if let Some(n) = d.name_by_user {
                entities.device_renamed(&d.id, Some(n));
            }
        }
        let weak = Arc::downgrade(&entities);
        devices.on_rename(Arc::new(move |id, name| {
            if let Some(e) = weak.upgrade() {
                e.device_renamed(id, name);
            }
        }));
        Ok(Self {
            entities,
            devices,
            areas: Arc::new(AreaRegistry::load(config_dir, bus.clone())?),
            floors: Arc::new(FloorRegistry::load(config_dir, bus.clone())?),
            labels: Arc::new(LabelRegistry::load(config_dir, bus)?),
        })
    }

    /// The entities on a device, by its id or the id of a device joined into it.
    pub fn device_entities(&self, device_id: &str) -> Vec<EntityEntry> {
        match self.devices.resolve(device_id) {
            Some(id) => self.entities.entities_for_device(&id),
            None => self.entities.entities_for_device(device_id),
        }
    }

    /// Delete an area, taking it off the devices and entities in it (as HA does).
    pub fn remove_area(&self, area_id: &str) -> Result<(), RegistryError> {
        self.areas.remove(area_id)?;
        for d in self.devices.list().into_iter().filter(|d| d.area_id.as_deref() == Some(area_id)) {
            let _ = self.devices.set_area(&d.id, None);
        }
        for e in self.entities.list().into_iter().filter(|e| e.area_id.as_deref() == Some(area_id)) {
            let _ = self.entities.update(&e.entity_id, EntityUpdate { area_id: Some(None), ..Default::default() });
        }
        Ok(())
    }

    /// Delete a floor, taking it off the areas on it (as HA does).
    pub fn remove_floor(&self, floor_id: &str) -> Result<(), RegistryError> {
        self.floors.remove(floor_id)?;
        for a in self.areas.list().into_iter().filter(|a| a.floor_id.as_deref() == Some(floor_id)) {
            let _ = self.areas.update(&a.area_id, AreaUpdate { floor_id: Some(None), ..Default::default() });
        }
        Ok(())
    }

    /// Delete a label, taking it off the entities, devices and areas that had it (as HA does).
    /// Automations have theirs on their entities.
    pub fn remove_label(&self, label_id: &str) -> Result<(), RegistryError> {
        self.labels.remove(label_id)?;
        let without = |ls: &[String]| ls.iter().filter(|l| *l != label_id).cloned().collect::<Vec<_>>();
        for e in self.entities.list().into_iter().filter(|e| e.labels.iter().any(|l| l == label_id)) {
            let upd = EntityUpdate { labels: Some(without(&e.labels)), ..Default::default() };
            let _ = self.entities.update(&e.entity_id, upd);
        }
        for d in self.devices.list().into_iter().filter(|d| d.labels.iter().any(|l| l == label_id)) {
            let _ = self.devices.update(&d.id, DeviceUpdate { labels: Some(without(&d.labels)), ..Default::default() });
        }
        for a in self.areas.list().into_iter().filter(|a| a.labels.iter().any(|l| l == label_id)) {
            let _ =
                self.areas.update(&a.area_id, AreaUpdate { labels: Some(without(&a.labels)), ..Default::default() });
        }
        Ok(())
    }

    /// The areas on any of `floors`.
    pub fn floor_areas(&self, floors: &[String]) -> Vec<String> {
        self.areas
            .list()
            .into_iter()
            .filter(|a| a.floor_id.as_ref().is_some_and(|f| floors.contains(f)))
            .map(|a| a.area_id)
            .collect()
    }

    /// The entities a `label_id` target reaches, as HA resolves one: entities with any of the
    /// labels, the entities of devices with one, and what's in areas with one. `keep` picks
    /// the entities an indirect reference may reach (it skips disabled and hidden ones).
    pub fn label_entities(&self, labels: &[String], keep: impl Fn(&EntityEntry) -> bool) -> BTreeSet<EntityId> {
        let has = |ls: &[String]| ls.iter().any(|l| labels.contains(l));
        let devices = self.devices.list();
        let areas: Vec<String> = self.areas.list().into_iter().filter(|a| has(&a.labels)).map(|a| a.area_id).collect();
        let labeled_devices: BTreeSet<&str> =
            devices.iter().filter(|d| has(&d.labels)).map(|d| d.id.as_str()).collect();
        self.entities
            .list()
            .into_iter()
            .filter(|e| keep(e))
            .filter(|e| {
                has(&e.labels)
                    || e.device_id.as_deref().is_some_and(|d| labeled_devices.contains(d))
                    || self.area_of(e, &devices).is_some_and(|a| areas.contains(&a))
            })
            .map(|e| e.entity_id)
            .collect()
    }

    /// An entity's area: its own, else its device's.
    pub fn area_of(&self, e: &EntityEntry, devices: &[DeviceEntry]) -> Option<String> {
        e.area_id.clone().or_else(|| {
            e.device_id.as_ref().and_then(|d| devices.iter().find(|x| &x.id == d)).and_then(|d| d.area_id.clone())
        })
    }

    /// Write any pending (debounced) changes to disk now. Call on shutdown.
    pub fn flush(&self) {
        self.entities.flush();
        self.devices.flush();
        self.areas.flush();
        self.floors.flush();
        self.labels.flush();
    }

    /// Write pending changes and stop the save threads (at shutdown).
    pub fn close(&self) {
        self.entities.close();
        self.devices.close();
        self.areas.close();
        self.floors.close();
        self.labels.close();
    }
}

/// Random lowercase hex id like HA's `uuid4().hex`.
pub(crate) fn random_id() -> String {
    ulid::Ulid::generate().to_string().to_ascii_lowercase()
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    #[test]
    fn integration_rename_preserves_ids_customizations_and_relationships() {
        let dir = tempfile::tempdir().unwrap();
        let r = Registries::load(Some(dir.path()), EventBus::new()).unwrap();
        let device = r
            .devices
            .get_or_create(DeviceInfo {
                identifiers: vec![("old.plugin".into(), "serial-1".into())],
                name: Some("Original".into()),
                ..Default::default()
            })
            .unwrap();
        r.devices
            .update(
                &device.id,
                DeviceUpdate {
                    name_by_user: Some(Some("My device".into())),
                    area_id: Some(Some("room".into())),
                    ..Default::default()
                },
            )
            .unwrap();
        let entity = r
            .entities
            .get_or_create(EntityRegistration {
                domain: "lock".into(),
                platform: "old.plugin".into(),
                unique_id: "lock-1".into(),
                device_id: Some(device.id.clone()),
                suggested_object_id: Some("old_hash_front_door".into()),
                ..Default::default()
            })
            .unwrap();
        r.entities
            .update(
                &entity.entity_id,
                EntityUpdate {
                    name: Some(Some("Front door".into())),
                    icon: Some(Some("mdi:door".into())),
                    ..Default::default()
                },
            )
            .unwrap();
        for _ in 0..2 {
            r.entities.rename_platform("old.plugin", "new.plugin").unwrap();
            r.devices.rename_identifier_domain("old.plugin", "new.plugin").unwrap();
        }
        r.flush();
        let again = Registries::load(Some(dir.path()), EventBus::new()).unwrap();
        let e = again.entities.get(&entity.entity_id).unwrap();
        assert_eq!(e.id, entity.id);
        assert_eq!(e.platform, "new.plugin");
        assert_eq!(e.name.as_deref(), Some("Front door"));
        assert_eq!(e.icon.as_deref(), Some("mdi:door"));
        assert_eq!(e.device_id.as_deref(), Some(device.id.as_str()));
        let d = again.devices.get(&device.id).unwrap();
        assert_eq!(d.identifiers, [("new.plugin".into(), "serial-1".into())]);
        assert_eq!(d.area_id.as_deref(), Some("room"));
        assert_eq!(d.name_by_user.as_deref(), Some("My device"));
    }

    #[test]
    fn integration_rename_refuses_existing_destination_owners() {
        let r = Registries::load(None, EventBus::new()).unwrap();
        for platform in ["old.plugin", "new.plugin"] {
            r.entities
                .get_or_create(EntityRegistration {
                    domain: "light".into(),
                    platform: platform.into(),
                    unique_id: "same".into(),
                    ..Default::default()
                })
                .unwrap();
            r.devices
                .get_or_create(DeviceInfo { identifiers: vec![(platform.into(), "same".into())], ..Default::default() })
                .unwrap();
        }
        assert!(r.entities.rename_platform("old.plugin", "new.plugin").is_err());
        assert!(r.devices.rename_identifier_domain("old.plugin", "new.plugin").is_err());
        assert!(r.entities.get_entity_id("light", "old.plugin", "same").is_some());
        assert_eq!(r.devices.count_with_identifier_domain("old.plugin"), 1);
    }
}
