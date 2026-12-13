//! The [`Runewatt`] handle bundling bus, states, services, registries and config.

use crate::registry::{EntityEntry, EntityRegistration, RegistryError};
use crate::{CoreConfig, EventBus, Registries, ServiceRegistry, StateMachine};
use parking_lot::RwLock;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Cheaply clonable handle to the running core (HA's `hass`).
#[derive(Clone)]
pub struct Runewatt {
    pub bus: EventBus,
    pub states: Arc<StateMachine>,
    pub services: Arc<ServiceRegistry>,
    pub registries: Registries,
    pub config: Arc<RwLock<CoreConfig>>,
    pub config_dir: Option<PathBuf>,
    components: Arc<RwLock<BTreeSet<String>>>,
    run_state: Arc<RwLock<&'static str>>,
}

impl Runewatt {
    /// Load everything from `config_dir` (creating it if needed).
    pub fn load(config_dir: &Path) -> Result<Self, RegistryError> {
        std::fs::create_dir_all(config_dir).map_err(|source| {
            RegistryError::Storage(crate::storage::StorageError::Io { path: config_dir.to_owned(), source })
        })?;
        crate::storage::sweep_temp_files(config_dir);
        let config = CoreConfig::load_or_init(Some(config_dir))?;
        Self::build(Some(config_dir), config)
    }

    /// A purely in-memory instance (tests, embedding).
    pub fn new_in_memory() -> Self {
        Self::build(None, CoreConfig::default()).expect("in-memory registries cannot fail")
    }

    fn build(dir: Option<&Path>, config: CoreConfig) -> Result<Self, RegistryError> {
        let bus = EventBus::new();
        let states = Arc::new(StateMachine::new(bus.clone()));
        let registries = Registries::load(dir, bus.clone())?;
        // Names, icons and disabled flags from the registry apply to states as they're written.
        states.set_customizations(registries.entities.customizations());
        let weak = Arc::downgrade(&states);
        registries.entities.on_customize(Arc::new(move |id, c| {
            if let Some(s) = weak.upgrade() {
                s.customize(id, c);
            }
        }));
        let services = Arc::new(ServiceRegistry::new(bus.clone(), states.clone(), registries.clone()));
        Ok(Self {
            bus,
            states,
            services,
            registries,
            config: Arc::new(RwLock::new(config)),
            config_dir: dir.map(Path::to_path_buf),
            components: Arc::new(RwLock::new(BTreeSet::new())),
            run_state: Arc::new(RwLock::new("NOT_RUNNING")),
        })
    }

    /// Mark an integration/component as loaded (shows up in `/api/config` `components`).
    pub fn add_component(&self, name: &str) {
        if self.components.write().insert(name.to_owned()) {
            self.bus.fire(
                crate::event::event_types::COMPONENT_LOADED,
                serde_json::json!({"component": name}),
                crate::Context::new(),
            );
        }
    }

    pub fn components(&self) -> Vec<String> {
        let mut c: BTreeSet<String> = self.components.read().clone();
        c.extend(self.services.domains());
        c.into_iter().collect()
    }

    /// HA core state: `NOT_RUNNING`, `STARTING`, `RUNNING`, `STOPPING`, ...
    pub fn run_state(&self) -> &'static str {
        *self.run_state.read()
    }

    pub fn set_run_state(&self, s: &'static str) {
        *self.run_state.write() = s;
    }

    /// Register an entity, avoiding ids already present in the state machine.
    pub fn register_entity(&self, reg: EntityRegistration) -> Result<EntityEntry, RegistryError> {
        let states = self.states.clone();
        self.registries.entities.get_or_create_with(reg, move |id| states.contains(id))
    }

    /// The `/api/config` payload.
    pub fn config_json(&self) -> serde_json::Value {
        let dir = self.config_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default();
        self.config.read().as_api_json(&self.components(), &dir, self.run_state())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EntityId;
    use crate::registry::{DeviceInfo, DeviceUpdate, EntityRegistration};
    use serde_json::json;

    #[test]
    fn entities_named_after_their_device_follow_its_new_name() {
        let r = Runewatt::new_in_memory();
        let d = r
            .registries
            .devices
            .get_or_create(DeviceInfo {
                identifiers: vec![("mqtt".into(), "node1".into())],
                name: Some("nodeID_1".into()),
                ..Default::default()
            })
            .unwrap();
        let reg = |uid: &str, name: Option<&str>, has: bool| EntityRegistration {
            domain: "switch".into(),
            platform: "mqtt".into(),
            unique_id: uid.into(),
            original_name: name.map(Into::into),
            device_id: Some(d.id.clone()),
            has_entity_name: has,
            ..Default::default()
        };
        let named = r.register_entity(reg("a", Some("switch"), true)).unwrap().entity_id;
        let whole = r.register_entity(reg("b", None, true)).unwrap().entity_id;
        let own = r.register_entity(reg("c", Some("Pump"), false)).unwrap().entity_id;
        let name = |id: &EntityId| r.states.get(id).unwrap().attributes["friendly_name"].clone();
        for (id, n) in [(&named, "nodeID_1 switch"), (&whole, "nodeID_1"), (&own, "Pump")] {
            r.states
                .set(id.clone(), "on", serde_json::from_value(json!({"friendly_name": n})).unwrap(), Default::default())
                .unwrap();
        }

        let rename = |n: Option<&str>| {
            let upd = DeviceUpdate { name_by_user: Some(n.map(Into::into)), ..Default::default() };
            r.registries.devices.update(&d.id, upd).unwrap();
        };
        rename(Some("Z-Wave Stick"));
        assert_eq!(name(&named), "Z-Wave Stick switch");
        assert_eq!(name(&whole), "Z-Wave Stick");
        assert_eq!(name(&own), "Pump");
        // Later writes keep the device's new name.
        r.states
            .set(
                named.clone(),
                "off",
                serde_json::from_value(json!({"friendly_name": "nodeID_1 switch"})).unwrap(),
                Default::default(),
            )
            .unwrap();
        assert_eq!(name(&named), "Z-Wave Stick switch");
        // A name given to the entity itself wins.
        let upd = crate::registry::EntityUpdate { name: Some(Some("Siren".into())), ..Default::default() };
        r.registries.entities.update(&named, upd).unwrap();
        assert_eq!(name(&named), "Siren");
        // Taking the device's name away brings the owner's back.
        rename(None);
        assert_eq!(name(&whole), "nodeID_1");
    }
}
