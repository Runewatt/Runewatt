//! Entity, device and area registries (persisted, HA-compatible JSON).

mod area;
mod device;
mod entity;
mod sources;

pub use area::{AreaEntry, AreaRegistry, AreaUpdate};
pub use device::{
    DeviceEntry, DeviceInfo, DeviceRegistry, DeviceUpdate, LearnedMac, MAX_DEVICE_IDENTIFIERS, RenameHook,
    normalize_mac,
};
pub use entity::{CustomizeHook, EntityEntry, EntityRegistration, EntityRegistry, EntityUpdate, HIDDEN_BY_SOURCE};
pub use sources::MacOutcome;

use crate::EventBus;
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

/// All three registries together.
#[derive(Clone)]
pub struct Registries {
    pub entities: Arc<EntityRegistry>,
    pub devices: Arc<DeviceRegistry>,
    pub areas: Arc<AreaRegistry>,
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
        Ok(Self { entities, devices, areas: Arc::new(AreaRegistry::load(config_dir, bus)?) })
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

    /// Write any pending (debounced) changes to disk now. Call on shutdown.
    pub fn flush(&self) {
        self.entities.flush();
        self.devices.flush();
        self.areas.flush();
    }

    /// Write pending changes and stop the save threads (at shutdown).
    pub fn close(&self) {
        self.entities.close();
        self.devices.close();
        self.areas.close();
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
