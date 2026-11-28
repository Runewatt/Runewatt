//! Entity, device and area registries (persisted, HA-compatible JSON).

mod area;
mod device;
mod entity;

pub use area::{AreaEntry, AreaRegistry, AreaUpdate};
pub use device::{DeviceEntry, DeviceInfo, DeviceRegistry, DeviceUpdate, MAX_DEVICE_IDENTIFIERS};
pub use entity::{CustomizeHook, EntityEntry, EntityRegistration, EntityRegistry, EntityUpdate};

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
        Ok(Self {
            entities: Arc::new(EntityRegistry::load(config_dir, bus.clone())?),
            devices: Arc::new(DeviceRegistry::load(config_dir, bus.clone())?),
            areas: Arc::new(AreaRegistry::load(config_dir, bus)?),
        })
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
