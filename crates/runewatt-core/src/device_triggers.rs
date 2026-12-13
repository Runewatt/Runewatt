//! Discovered device actions carried by event entities. Registry IDs are assigned by
//! the host, never accepted from a plugin's event payload.
use crate::{EntityId, Runewatt};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const EVENT: &str = "runewatt_device_trigger";
pub const ATTRIBUTE: &str = "device_triggers";
/// In [`EVENT`]'s data next to `device_id`: ids of devices joined into it, which still name
/// it in device triggers.
pub const FORMER_IDS: &str = "former_device_ids";

/// Whether a device trigger configured for `device_id` hears [`EVENT`] with this data: from
/// that device, or from the device it was joined into.
pub fn names_device(data: &Value, device_id: &str) -> bool {
    data.get("device_id").and_then(Value::as_str) == Some(device_id)
        || data.get(FORMER_IDS).and_then(Value::as_array).is_some_and(|ids| ids.iter().any(|x| x == device_id))
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Definition {
    pub domain: String,
    #[serde(rename = "type")]
    pub trigger_type: String,
    pub subtype: String,
}

impl Definition {
    pub fn from_value(value: &Value) -> Option<Self> {
        let d: Self = serde_json::from_value(value.clone()).ok()?;
        if ![&d.domain, &d.trigger_type, &d.subtype]
            .iter()
            .all(|s| !s.trim().is_empty() && s.len() <= 255 && !s.chars().any(char::is_control))
        {
            return None;
        }
        Some(d)
    }
}

/// Only event entities attached to this registry device (or the one it was joined into)
/// supply its choices.
pub fn entities_for(runewatt: &Runewatt, device_id: &str, definition: &Definition) -> Vec<EntityId> {
    runewatt
        .registries
        .device_entities(device_id)
        .into_iter()
        .filter(|e| e.entity_id.domain() == "event" && e.disabled_by.is_none())
        .filter(|e| {
            runewatt.states.get(&e.entity_id).is_some_and(|s| {
                s.attributes.get(ATTRIBUTE).and_then(Value::as_array).is_some_and(|defs| {
                    defs.len() <= 256 && defs.iter().any(|d| Definition::from_value(d).as_ref() == Some(definition))
                })
            })
        })
        .map(|e| e.entity_id)
        .collect()
}
