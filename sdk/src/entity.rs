//! Entity registration with builders, plus [`Entity`], a handle that skips
//! host calls when nothing changed (the host caps update rates).

use crate::bindings::runewatt::plugin::{entities, types as t};
use crate::{Result, Value};

#[derive(Debug, Clone)]
pub struct DeviceInfo(pub(crate) t::DeviceInfo);

impl DeviceInfo {
    pub fn new(identifier: impl Into<String>, name: impl Into<String>) -> Self {
        Self(t::DeviceInfo {
            identifiers: vec![identifier.into()],
            connections: Vec::new(),
            name: name.into(),
            manufacturer: None,
            model: None,
            model_id: None,
            serial_number: None,
            sw_version: None,
            hw_version: None,
            suggested_area: None,
            via_device: None,
        })
    }
    /// Another identifier for the same device.
    pub fn identifier(mut self, v: impl Into<String>) -> Self {
        self.0.identifiers.push(v.into());
        self
    }
    /// A network connection, e.g. `("mac", "aa:bb:cc:dd:ee:ff")`. Lets other integrations
    /// that know the same MAC merge into this device. Ignored (with a log line) if another
    /// integration's device already has it, unless the host finds that MAC at the device's
    /// [`address`](Self::address) itself.
    pub fn connection(mut self, kind: impl Into<String>, value: impl Into<String>) -> Self {
        self.0.connections.push((kind.into(), value.into()));
        self
    }
    /// Shorthand for `connection("mac", mac)`.
    pub fn mac(self, mac: impl Into<String>) -> Self {
        self.connection("mac", mac)
    }
    /// The device's IPv4 address on the LAN (`connection("ip", ..)`). The host looks up the
    /// MAC behind it in its own neighbor table, so the same device found by another plugin
    /// becomes one device. Only an address the plugin's `lan:` grants reach counts, and it is
    /// never stored. Leave it off devices behind a hub: only the hub has its own address.
    pub fn address(self, ip: impl Into<String>) -> Self {
        self.connection("ip", ip)
    }
    /// Model code, next to the marketing name in [`model`](Self::model).
    pub fn model_id(mut self, v: impl Into<String>) -> Self {
        self.0.model_id = Some(v.into());
        self
    }
    pub fn serial_number(mut self, v: impl Into<String>) -> Self {
        self.0.serial_number = Some(v.into());
        self
    }
    pub fn manufacturer(mut self, v: impl Into<String>) -> Self {
        self.0.manufacturer = Some(v.into());
        self
    }
    pub fn model(mut self, v: impl Into<String>) -> Self {
        self.0.model = Some(v.into());
        self
    }
    pub fn sw_version(mut self, v: impl Into<String>) -> Self {
        self.0.sw_version = Some(v.into());
        self
    }
    pub fn area(mut self, v: impl Into<String>) -> Self {
        self.0.suggested_area = Some(v.into());
        self
    }
    /// Parent device (e.g. the hub a light hangs off): one of this plugin's own device
    /// identifiers. Register the parent first.
    pub fn via(mut self, parent_identifier: impl Into<String>) -> Self {
        self.0.via_device = Some(parent_identifier.into());
        self
    }
    pub fn hw_version(mut self, v: impl Into<String>) -> Self {
        self.0.hw_version = Some(v.into());
        self
    }
}

#[derive(Debug, Clone)]
pub struct EntityDescription(pub(crate) t::EntityDescription);

impl EntityDescription {
    pub fn new(domain: &str, unique_id: impl Into<String>) -> Self {
        Self(t::EntityDescription {
            domain: domain.into(),
            unique_id: unique_id.into(),
            name: None,
            device_class: None,
            unit_of_measurement: None,
            icon: None,
            state_class: None,
            supported_features: 0,
            entity_category: None,
            device: None,
            enabled_by_default: true,
            extra: None,
        })
    }
    /// Create the entity disabled (HA `entity_registry_enabled_default = False`): for noisy
    /// or rarely wanted sensors the user can turn on. Only applies when first registered.
    pub fn disabled_by_default(mut self) -> Self {
        self.0.enabled_by_default = false;
        self
    }
    /// HA translation key for the entity name and states.
    pub fn translation_key(self, v: &str) -> Self {
        self.extra("translation_key", Value::from(v))
    }
    /// Record identical reports as state changes (and history samples). Requires the
    /// `entity-force-update` host feature. Use [`Entity::report`] to send repeated values;
    /// [`Entity::set`] still suppresses identical writes locally.
    pub fn force_update(self, enabled: bool) -> Self {
        self.extra("force_update", Value::Bool(enabled))
    }
    /// Resolve device_tracker coordinates or in_zones against zones this plugin can
    /// read. Requires host feature `tracker-location` and appropriate entities:read
    /// grants. Optional location_name overrides the derived state; null clears it.
    pub fn resolve_tracker_location(self, enabled: bool) -> Self {
        self.extra("resolve_tracker_location", Value::Bool(enabled))
    }
    /// A newer entity option this contract has no field for yet (`entity-description.extra`).
    /// Hosts apply the keys they know and log the rest once, so setting one is safe on any
    /// host; check `host_info::has_feature("entity-extra")` if it matters.
    pub fn extra(mut self, key: &str, value: Value) -> Self {
        let mut map: serde_json::Map<String, Value> =
            self.0.extra.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        map.insert(key.into(), value);
        self.0.extra = Some(Value::Object(map).to_string());
        self
    }
    /// Friendly name. With a [`device`](Self::device) attached the host treats
    /// this as a suffix (HA `has_entity_name`): "Battery" on device "Back Door"
    /// becomes "Back Door Battery". A name that already starts with the device
    /// name is shortened to its suffix when registering, so `name("Back Door
    /// Battery")` gives the same result, and a name equal to the device name
    /// means "the device itself" (no suffix).
    pub fn name(mut self, v: impl Into<String>) -> Self {
        self.0.name = Some(v.into());
        self
    }
    pub fn device_class(mut self, v: &str) -> Self {
        self.0.device_class = Some(v.into());
        self
    }
    pub fn unit(mut self, v: &str) -> Self {
        self.0.unit_of_measurement = Some(v.into());
        self
    }
    pub fn icon(mut self, v: &str) -> Self {
        self.0.icon = Some(v.into());
        self
    }
    /// `measurement`, `total` or `total_increasing` (long-term statistics).
    pub fn state_class(mut self, v: &str) -> Self {
        self.0.state_class = Some(v.into());
        self
    }
    pub fn entity_category(mut self, v: &str) -> Self {
        self.0.entity_category = Some(v.into());
        self
    }
    pub fn features(mut self, v: u32) -> Self {
        self.0.supported_features = v;
        self
    }
    pub fn diagnostic(mut self) -> Self {
        self.0.entity_category = Some("diagnostic".into());
        self
    }
    pub fn device(mut self, d: &DeviceInfo) -> Self {
        self.0.device = Some(d.0.clone());
        self
    }
}

impl EntityDescription {
    /// The description as sent to the host, with the name reduced to the
    /// suffix after the device name (see [`name`](Self::name)).
    fn wire(&self) -> t::EntityDescription {
        let mut d = self.0.clone();
        if let (Some(dev), Some(name)) = (&d.device, &d.name) {
            let dev_name = dev.name.trim();
            let name = name.trim();
            if !dev_name.is_empty() && name.len() >= dev_name.len() && name.is_char_boundary(dev_name.len()) {
                let (head, tail) = name.split_at(dev_name.len());
                if head.eq_ignore_ascii_case(dev_name) && (tail.is_empty() || tail.starts_with([' ', '-', '_', ':'])) {
                    let tail = tail.trim_start_matches([' ', '-', '_', ':']);
                    d.name = (!tail.is_empty()).then(|| tail.to_string());
                }
            }
        }
        d
    }
}

fn su(state: &str, attributes: String) -> t::StateUpdate {
    t::StateUpdate { state: state.into(), attributes }
}

fn attrs_json(v: &Value) -> String {
    if v.is_null() { "{}".into() } else { v.to_string() }
}

pub fn register(desc: &EntityDescription, state: &str, attributes: &Value) -> Result<String> {
    Ok(entities::register(&desc.wire(), &su(state, attrs_json(attributes)))?)
}
pub fn update(entity_id: &str, state: &str, attributes: &Value) -> Result<()> {
    Ok(entities::update(entity_id, &su(state, attrs_json(attributes)))?)
}
/// Update several owned entities in one host call (at most 256). Returns one result per
/// entry, in order: one bad entry doesn't stop the rest.
pub fn update_many(updates: &[(&str, &str, &Value)]) -> Vec<Result<()>> {
    let wire: Vec<t::EntityUpdate> = updates
        .iter()
        .map(|(id, state, attrs)| t::EntityUpdate { entity_id: id.to_string(), update: su(state, attrs_json(attrs)) })
        .collect();
    entities::update_many(&wire).into_iter().map(|r| r.map_err(Into::into)).collect()
}
pub fn remove(entity_id: &str) -> Result<()> {
    Ok(entities::remove(entity_id)?)
}
pub fn get_state(entity_id: &str) -> Result<Option<t::EntityState>> {
    Ok(entities::get_state(entity_id)?)
}

/// A registered entity that remembers what it last published.
#[derive(Debug, Clone)]
pub struct Entity {
    pub id: String,
    last: Option<(String, String)>,
}

impl Entity {
    pub fn register(desc: EntityDescription, state: &str, attributes: Value) -> Result<Self> {
        let attrs = attrs_json(&attributes);
        let id = entities::register(&desc.wire(), &su(state, attrs.clone()))?;
        Ok(Self { id, last: Some((state.to_string(), attrs)) })
    }
    /// Publish if changed. Returns true if a host update was sent.
    pub fn set(&mut self, state: &str, attributes: Value) -> Result<bool> {
        let attrs = attrs_json(&attributes);
        if self.last.as_ref().is_some_and(|(s, a)| s == state && *a == attrs) {
            return Ok(false);
        }
        self.write_report(state, attrs)?;
        Ok(true)
    }
    /// Send a fresh report even if the value and attributes are unchanged. The host
    /// records a state change only when the description enables `force_update`;
    /// otherwise this is an ordinary report. Write limits still apply.
    pub fn report(&mut self, state: &str, attributes: Value) -> Result<()> {
        self.write_report(state, attrs_json(&attributes))
    }
    fn write_report(&mut self, state: &str, attrs: String) -> Result<()> {
        entities::update(&self.id, &su(state, attrs.clone()))?;
        self.last = Some((state.to_string(), attrs));
        Ok(())
    }
    /// Mark unavailable (HA's convention), keeping attributes empty.
    pub fn unavailable(&mut self) -> Result<bool> {
        self.set("unavailable", Value::Object(Default::default()))
    }
    pub fn state(&self) -> Option<&str> {
        self.last.as_ref().map(|(s, _)| s.as_str())
    }
}
