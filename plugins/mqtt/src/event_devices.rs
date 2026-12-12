//! One meaningful event entity per remote, shared by all of its discovered actions.
use super::{Mqtt, devices, s, tpl};
use runewatt_plugin_sdk::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

pub struct TriggerDevice {
    pub entity: Entity,
    pub device: Value,
    pub definitions: Vec<Value>,
    pub attributes: Value,
    pub migrating: bool,
}

impl Mqtt {
    pub fn valid_trigger_snapshot<'a>(&self, configs: impl IntoIterator<Item = &'a Value>) -> bool {
        let configs: Vec<_> = configs.into_iter().collect();
        let Some(groups) = devices::groups(
            self.trigger_devices.values().map(|d| &d.device).chain(configs.iter().map(|cfg| &cfg["device"])),
        ) else {
            return false;
        };
        let mut actions = BTreeSet::new();
        configs.iter().all(|cfg| {
            let Some(device) = devices::parse(&cfg["device"]) else { return false };
            let group = groups.iter().position(|g| device.overlaps(&devices::parse(g).unwrap()));
            actions.insert((group, cfg["type"].to_string(), cfg["subtype"].to_string()))
        })
    }

    pub fn trigger_key(&self, cfg: &Value) -> Option<String> {
        let device = devices::parse(&cfg["device"])?;
        self.trigger_devices
            .iter()
            .find_map(|(key, old)| devices::parse(&old.device).filter(|old| old.overlaps(&device)).map(|_| key.clone()))
            .or_else(|| Some(device.key()))
    }

    pub fn sync_trigger_devices(&mut self, migrating: bool) -> Result<()> {
        let mut groups: BTreeMap<String, (Value, Vec<Value>)> = BTreeMap::new();
        let mut issues = BTreeMap::<String, Value>::new();
        let clusters = devices::groups(
            self.trigger_devices
                .values()
                .map(|d| &d.device)
                .chain(self.device_triggers.values().map(|cfg| &cfg["device"])),
        )
        .ok_or("invalid MQTT remote metadata snapshot")?;
        for cfg in self.device_triggers.values() {
            let Some(device) = devices::parse(&cfg["device"]) else { continue };
            let cluster = clusters
                .iter()
                .find(|c| device.overlaps(&devices::parse(c).unwrap()))
                .ok_or("missing MQTT remote metadata group")?;
            let Some(id) = self.trigger_key(&json!({"device":cluster})) else { continue };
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
            let (device, definitions) = groups.entry(id).or_insert_with(|| (cluster.clone(), vec![]));
            if let (Some(device), Some(update)) = (device.as_object_mut(), cfg["device"].as_object()) {
                let merged = devices::merge(&Value::Object(device.clone()), &Value::Object(update.clone()))
                    .ok_or("MQTT remote metadata exceeds the device identifier limit")?;
                *device = merged.as_object().unwrap().clone();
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
                EntityDescription::new("event", devices::trigger_id(&id))
                    .name("Action")
                    .device_class("button")
                    .device(&devices::info(&device).ok_or("invalid MQTT remote device")?),
                &state,
                attrs.clone(),
            )?;
            self.trigger_devices
                .insert(id, TriggerDevice { entity, device, definitions, attributes: attrs, migrating: false });
        }
        Ok(())
    }
}
