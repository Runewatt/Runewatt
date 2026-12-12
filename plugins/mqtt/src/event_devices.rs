//! One meaningful event entity per remote, shared by all of its discovered actions.
use super::{Mqtt, s, tpl, triggers};
use runewatt_plugin_sdk::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

pub struct TriggerDevice {
    pub entity: Entity,
    pub device: Value,
    pub definitions: Vec<Value>,
    pub attributes: Value,
    pub migrating: bool,
}

pub fn info(device: &Value, identifier: &str) -> DeviceInfo {
    let mut d = DeviceInfo::new(format!("mqtt:{identifier}"), s(device, "name").unwrap_or(identifier));
    if let Some(v) = s(device, "manufacturer") {
        d = d.manufacturer(v);
    }
    if let Some(v) = s(device, "model") {
        d = d.model(v);
    }
    if let Some(v) = s(device, "sw_version") {
        d = d.sw_version(v);
    }
    if let Some(v) = s(device, "hw_version") {
        d = d.hw_version(v);
    }
    if let Some(v) = s(device, "serial_number") {
        d = d.serial_number(v);
    }
    if let Some(v) = s(device, "suggested_area") {
        d = d.area(v);
    }
    if let Some(v) = s(device, "via_device") {
        d = d.via(format!("mqtt:{v}"));
    }
    d
}

impl Mqtt {
    pub fn sync_trigger_devices(&mut self, migrating: bool) -> Result<()> {
        let mut groups: BTreeMap<String, (Value, Vec<Value>)> = BTreeMap::new();
        let mut issues = BTreeMap::<String, Value>::new();
        for cfg in self.device_triggers.values() {
            let Some(id) = triggers::device_identifier(cfg) else { continue };
            if let Some(t) = s(cfg, "value_template")
                && let Err(reason) = tpl::check(t)
            {
                let issue = issues.entry(id.clone()).or_insert(json!({"count":0,"actions":[]}));
                issue["count"] = json!(issue["count"].as_u64().unwrap() + 1);
                let examples = issue["actions"].as_array_mut().unwrap();
                if examples.len() < 8 {
                    examples.push(json!({"type":s(cfg,"type").unwrap_or("").chars().take(48).collect::<String>(),
                        "subtype":s(cfg,"subtype").unwrap_or("").chars().take(48).collect::<String>(), "error":reason}));
                }
            }
            let previous = self.trigger_devices.get(&id).map(|d| d.device.clone()).unwrap_or(json!({}));
            let (device, definitions) = groups.entry(id).or_insert_with(|| (previous, vec![]));
            if let (Some(device), Some(update)) = (device.as_object_mut(), cfg["device"].as_object()) {
                device.extend(update.clone());
            }
            definitions.push(json!({"domain":"mqtt","type":cfg["type"],"subtype":cfg["subtype"]}));
        }
        let missing: Vec<_> = self.trigger_devices.keys().filter(|id| !groups.contains_key(*id)).cloned().collect();
        for id in missing {
            let old = self.trigger_devices.get_mut(&id).expect("known device");
            if migrating || old.migrating {
                old.migrating = true;
                old.entity.unavailable()?;
            } else if let Some(old) = self.trigger_devices.remove(&id) {
                runewatt_plugin_sdk::entity::remove(&old.entity.id)?;
            }
        }
        for (id, (device, definitions)) in groups {
            let errors = issues.remove(&id).unwrap_or(Value::Null);
            if self.trigger_devices.get(&id).is_some_and(|d| {
                d.device == device
                    && d.definitions == definitions
                    && d.attributes["mqtt_template_errors"] == errors
                    && !d.migrating
                    && d.entity.state() != Some("unavailable")
            }) {
                continue;
            }
            let old = self.trigger_devices.get(&id);
            let state =
                old.and_then(|d| d.entity.state()).filter(|s| *s != "unavailable").unwrap_or("unknown").to_string();
            let mut attrs = old.map(|d| d.attributes.clone()).unwrap_or(json!({}));
            if errors.is_null() {
                attrs.as_object_mut().unwrap().remove("mqtt_template_errors");
            } else {
                attrs["mqtt_template_errors"] = errors;
            }
            attrs["device_triggers"] = json!(definitions);
            attrs["event_types"] =
                json!(definitions.iter().filter_map(|d| d["type"].as_str()).collect::<BTreeSet<_>>());
            let entity = Entity::register(
                EntityDescription::new("event", format!("mqtt-trigger:{id}"))
                    .name("Action")
                    .device_class("button")
                    .device(&info(&device, &id)),
                &state,
                attrs.clone(),
            )?;
            self.trigger_devices
                .insert(id, TriggerDevice { entity, device, definitions, attributes: attrs, migrating: false });
        }
        Ok(())
    }
}
