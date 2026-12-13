use super::{RegistryError, random_id};
use crate::event::event_types::DEVICE_REGISTRY_UPDATED;
use crate::storage::{DebouncedStore, SAVE_DELAY, Store};
use crate::{Context, EventBus, time};
use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

/// A device as stored by HA's device registry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceEntry {
    pub id: String,
    pub area_id: Option<String>,
    /// The single owning config entry (HA 2026.8+ device shape).
    pub config_entry_id: Option<String>,
    pub config_subentry_id: Option<String>,
    /// Deprecated in HA 2026.8; always derived as `[config_entry_id]`.
    #[serde(default)]
    pub config_entries: Vec<String>,
    /// `[[type, value], ...]`, e.g. `[["mac", "aa:bb:..."]]`.
    #[serde(default)]
    pub connections: Vec<(String, String)>,
    #[serde(with = "time::serde_iso")]
    pub created_at: DateTime<Utc>,
    pub disabled_by: Option<String>,
    pub entry_type: Option<String>,
    pub hw_version: Option<String>,
    /// `[[domain, id], ...]`.
    #[serde(default)]
    pub identifiers: Vec<(String, String)>,
    #[serde(default)]
    pub labels: Vec<String>,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub model_id: Option<String>,
    #[serde(with = "time::serde_iso")]
    pub modified_at: DateTime<Utc>,
    pub name: Option<String>,
    pub name_by_user: Option<String>,
    pub primary_config_entry: Option<String>,
    pub serial_number: Option<String>,
    pub sw_version: Option<String>,
    /// Parent device for child devices (HA 2026.8+).
    pub parent_device_id: Option<String>,
    /// Deprecated alias of `parent_device_id`, kept in sync for older clients.
    pub via_device_id: Option<String>,
}

/// Owner edits to a device (`None` = leave unchanged; `Some(None)` = clear).
#[derive(Debug, Clone, Default)]
pub struct DeviceUpdate {
    pub area_id: Option<Option<String>>,
    pub name_by_user: Option<Option<String>>,
    pub disabled_by: Option<Option<String>>,
}

/// What an integration reports about a device (HA `DeviceInfo`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    #[serde(default)]
    pub identifiers: Vec<(String, String)>,
    #[serde(default)]
    pub connections: Vec<(String, String)>,
    pub name: Option<String>,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub model_id: Option<String>,
    pub sw_version: Option<String>,
    pub hw_version: Option<String>,
    pub serial_number: Option<String>,
    /// Area id to place a newly created device in.
    pub suggested_area_id: Option<String>,
    pub config_entry_id: Option<String>,
    pub config_subentry_id: Option<String>,
    pub parent_device_id: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    devices: Vec<DeviceEntry>,
}

/// Max identifiers (and, separately, connections) one device may accumulate. Matching on any
/// shared identifier used to append the rest without limit (v0.2 gate finding H1-b).
pub const MAX_DEVICE_IDENTIFIERS: usize = 16;

/// Told when the name the owner gave a device changes (`None`: no name of their own, or the
/// device is gone).
pub type RenameHook = Arc<dyn Fn(&str, Option<String>) + Send + Sync>;

pub struct DeviceRegistry {
    devices: Arc<RwLock<Vec<DeviceEntry>>>,
    saver: DebouncedStore,
    bus: EventBus,
    rename: RwLock<Option<RenameHook>>,
}

impl Drop for DeviceRegistry {
    fn drop(&mut self) {
        self.saver.flush();
    }
}

impl DeviceRegistry {
    pub fn load(dir: Option<&Path>, bus: EventBus) -> Result<Self, RegistryError> {
        let store = Store::new(dir, "core.device_registry", 1, 8);
        let data: Data = match &store {
            Some(s) => s.load_or_default()?,
            None => Data::default(),
        };
        let devices = Arc::new(RwLock::new(data.devices));
        let weak = Arc::downgrade(&devices);
        let saver = DebouncedStore::new(
            store,
            SAVE_DELAY,
            Box::new(move || weak.upgrade().map(|d| json!({ "devices": *d.read(), "deleted_devices": [] }))),
        );
        Ok(Self { devices, saver, bus, rename: RwLock::new(None) })
    }

    /// Call `hook` whenever a device's owner-given name changes.
    pub fn on_rename(&self, hook: RenameHook) {
        *self.rename.write() = Some(hook);
    }

    fn renamed(&self, device_id: &str, name: Option<String>) {
        let hook = self.rename.read().clone();
        if let Some(h) = hook {
            h(device_id, name);
        }
    }

    /// Schedule a (debounced) write. Never fails: errors are logged by the saver.
    fn save(&self, _devices: &[DeviceEntry]) -> Result<(), RegistryError> {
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

    /// Devices with at least one identifier in `domain` (e.g. a plugin id).
    pub fn count_with_identifier_domain(&self, domain: &str) -> usize {
        self.devices.read().iter().filter(|d| d.identifiers.iter().any(|(dom, _)| dom == domain)).count()
    }

    /// The device sharing an identifier or connection with `info`, if any.
    pub fn find(&self, info: &DeviceInfo) -> Option<DeviceEntry> {
        self.devices
            .read()
            .iter()
            .find(|d| {
                d.identifiers.iter().any(|i| info.identifiers.contains(i))
                    || d.connections.iter().any(|c| info.connections.contains(c))
            })
            .cloned()
    }

    pub fn list(&self) -> Vec<DeviceEntry> {
        self.devices.read().clone()
    }

    pub fn get(&self, id: &str) -> Option<DeviceEntry> {
        self.devices.read().iter().find(|d| d.id == id).cloned()
    }

    /// Rename a host-approved integration namespace, keeping device IDs and room assignments.
    /// Never merge a legacy device into an independently registered replacement device.
    pub fn rename_identifier_domain(&self, old: &str, new: &str) -> Result<(), RegistryError> {
        if old == new {
            return Ok(());
        }
        let mut entries = self.devices.write();
        for d in entries.iter() {
            for (_, value) in d.identifiers.iter().filter(|(domain, _)| domain == old) {
                if entries
                    .iter()
                    .any(|other| other.id != d.id && other.identifiers.contains(&(new.into(), value.clone())))
                {
                    return Err(RegistryError::AlreadyExists(format!("{new}: {value}")));
                }
            }
        }
        let mut changed = false;
        for d in entries.iter_mut().filter(|d| d.identifiers.iter().any(|(domain, _)| domain == old)) {
            for (domain, _) in &mut d.identifiers {
                if domain == old {
                    *domain = new.into();
                }
            }
            d.identifiers.sort();
            d.identifiers.dedup();
            for id in [&mut d.config_entry_id, &mut d.primary_config_entry] {
                if id.as_deref() == Some(old) {
                    *id = Some(new.into());
                }
            }
            for id in &mut d.config_entries {
                if id == old {
                    *id = new.into();
                }
            }
            d.modified_at = time::now();
            changed = true;
        }
        if changed {
            self.save(&entries)?;
        }
        Ok(())
    }

    /// Add devices from another registry (an import), keeping their ids. A device whose id is
    /// already here, or that shares an identifier or connection with one that is, is left out.
    /// Returns the ids added.
    pub fn import(&self, entries: Vec<DeviceEntry>) -> Vec<String> {
        let mut devices = self.devices.write();
        let mut added = Vec::new();
        for mut e in entries {
            e.identifiers.truncate(MAX_DEVICE_IDENTIFIERS);
            e.connections.truncate(MAX_DEVICE_IDENTIFIERS);
            if e.id.is_empty()
                || devices.iter().any(|d| {
                    d.id == e.id
                        || d.identifiers.iter().any(|i| e.identifiers.contains(i))
                        || d.connections.iter().any(|c| e.connections.contains(c))
                })
            {
                continue;
            }
            e.config_entries = e.config_entry_id.iter().cloned().collect();
            added.push(e.id.clone());
            devices.push(e);
        }
        if !added.is_empty() {
            self.saver.mark_dirty();
        }
        let named: Vec<(String, String)> = devices
            .iter()
            .filter(|d| added.contains(&d.id))
            .filter_map(|d| Some((d.id.clone(), d.name_by_user.clone()?)))
            .collect();
        drop(devices);
        for (id, name) in named {
            self.renamed(&id, Some(name));
        }
        for id in &added {
            self.bus.fire(DEVICE_REGISTRY_UPDATED, json!({"action": "create", "device_id": id}), Context::new());
        }
        added
    }

    /// Find a device sharing any identifier or connection with `info`, else create it.
    /// Existing devices get their descriptive fields refreshed.
    pub fn get_or_create(&self, info: DeviceInfo) -> Result<DeviceEntry, RegistryError> {
        if info.identifiers.is_empty() && info.connections.is_empty() {
            return Err(RegistryError::Invalid("device needs identifiers or connections".into()));
        }
        if info.identifiers.len() > MAX_DEVICE_IDENTIFIERS || info.connections.len() > MAX_DEVICE_IDENTIFIERS {
            return Err(RegistryError::Invalid(format!(
                "a device has at most {MAX_DEVICE_IDENTIFIERS} identifiers and connections"
            )));
        }
        let mut devices = self.devices.write();
        let now = time::now();
        let existing = devices.iter_mut().find(|d| {
            d.identifiers.iter().any(|i| info.identifiers.contains(i))
                || d.connections.iter().any(|c| info.connections.contains(c))
        });
        let (entry, action) = match existing {
            Some(d) => {
                let new_ids = info.identifiers.iter().filter(|i| !d.identifiers.contains(i)).count();
                let new_conns = info.connections.iter().filter(|c| !d.connections.contains(c)).count();
                if d.identifiers.len() + new_ids > MAX_DEVICE_IDENTIFIERS
                    || d.connections.len() + new_conns > MAX_DEVICE_IDENTIFIERS
                {
                    return Err(RegistryError::Invalid(format!(
                        "device {} would exceed {MAX_DEVICE_IDENTIFIERS} identifiers or connections",
                        d.id
                    )));
                }
                let before = d.clone();
                macro_rules! refresh {
                    ($($f:ident),*) => { $( if info.$f.is_some() { d.$f = info.$f.clone(); } )* };
                }
                refresh!(name, manufacturer, model, model_id, sw_version, hw_version, serial_number);
                for i in &info.identifiers {
                    if !d.identifiers.contains(i) {
                        d.identifiers.push(i.clone());
                    }
                }
                for c in &info.connections {
                    if !d.connections.contains(c) {
                        d.connections.push(c.clone());
                    }
                }
                if info.config_entry_id.is_some() {
                    d.config_entry_id = info.config_entry_id.clone();
                    d.config_subentry_id = info.config_subentry_id.clone();
                    d.config_entries = d.config_entry_id.iter().cloned().collect();
                }
                if info.parent_device_id.is_some() {
                    d.parent_device_id = info.parent_device_id.clone();
                    d.via_device_id = info.parent_device_id.clone();
                }
                if *d == before {
                    return Ok(d.clone());
                }
                d.modified_at = now;
                (d.clone(), "update")
            }
            None => {
                let d = DeviceEntry {
                    id: random_id(),
                    area_id: info.suggested_area_id.clone(),
                    config_entry_id: info.config_entry_id.clone(),
                    config_subentry_id: info.config_subentry_id.clone(),
                    config_entries: info.config_entry_id.iter().cloned().collect(),
                    connections: info.connections.clone(),
                    created_at: now,
                    disabled_by: None,
                    entry_type: None,
                    hw_version: info.hw_version.clone(),
                    identifiers: info.identifiers.clone(),
                    labels: vec![],
                    manufacturer: info.manufacturer.clone(),
                    model: info.model.clone(),
                    model_id: info.model_id.clone(),
                    modified_at: now,
                    name: info.name.clone(),
                    name_by_user: None,
                    primary_config_entry: info.config_entry_id.clone(),
                    serial_number: info.serial_number.clone(),
                    sw_version: info.sw_version.clone(),
                    parent_device_id: info.parent_device_id.clone(),
                    via_device_id: info.parent_device_id.clone(),
                };
                devices.push(d.clone());
                (d, "create")
            }
        };
        self.save(&devices)?;
        drop(devices);
        self.bus.fire(DEVICE_REGISTRY_UPDATED, json!({"action": action, "device_id": entry.id}), Context::new());
        Ok(entry)
    }

    /// Owner edits: a device's area, the name the owner gave it, whether it's disabled.
    pub fn update(&self, device_id: &str, upd: DeviceUpdate) -> Result<DeviceEntry, RegistryError> {
        let mut devices = self.devices.write();
        let d = devices
            .iter_mut()
            .find(|d| d.id == device_id)
            .ok_or_else(|| RegistryError::NotFound(format!("device {device_id}")))?;
        if let Some(a) = upd.area_id {
            d.area_id = a;
        }
        let renamed = upd.name_by_user.as_ref().is_some_and(|n| *n != d.name_by_user);
        if let Some(n) = upd.name_by_user {
            d.name_by_user = n;
        }
        if let Some(x) = upd.disabled_by {
            d.disabled_by = x;
        }
        d.modified_at = time::now();
        let d = d.clone();
        self.save(&devices)?;
        drop(devices);
        if renamed {
            self.renamed(&d.id, d.name_by_user.clone());
        }
        self.bus.fire(
            DEVICE_REGISTRY_UPDATED,
            json!({"action": "update", "device_id": d.id, "changes": {}}),
            Context::new(),
        );
        Ok(d)
    }

    pub fn set_area(&self, device_id: &str, area_id: Option<String>) -> Result<DeviceEntry, RegistryError> {
        let mut devices = self.devices.write();
        let d = devices
            .iter_mut()
            .find(|d| d.id == device_id)
            .ok_or_else(|| RegistryError::NotFound(format!("device {device_id}")))?;
        d.area_id = area_id;
        d.modified_at = time::now();
        let d = d.clone();
        self.save(&devices)?;
        drop(devices);
        self.bus.fire(
            DEVICE_REGISTRY_UPDATED,
            json!({"action": "update", "device_id": d.id, "changes": {"area_id": null}}),
            Context::new(),
        );
        Ok(d)
    }

    pub fn remove(&self, device_id: &str) -> Result<(), RegistryError> {
        let mut devices = self.devices.write();
        let before = devices.len();
        devices.retain(|d| d.id != device_id);
        if devices.len() == before {
            return Err(RegistryError::NotFound(format!("device {device_id}")));
        }
        self.save(&devices)?;
        drop(devices);
        self.renamed(device_id, None);
        self.bus.fire(DEVICE_REGISTRY_UPDATED, json!({"action": "remove", "device_id": device_id}), Context::new());
        Ok(())
    }
}
