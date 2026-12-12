//! Explicit configuration controls for writable CLIP sensor fields.
use super::*;

pub struct Control {
    pub entity: Entity,
    path: String,
    field: Field,
}

enum Field {
    Enabled(bool),
    Sensitivity(u32),
}

fn label(kind: &str) -> Option<&'static str> {
    match kind {
        "motion" => Some("Motion"),
        "camera_motion" => Some("Camera motion"),
        "convenience_area_motion" => Some("Convenience motion"),
        "security_area_motion" => Some("Security motion"),
        "motion_area_configuration" => Some("Motion area"),
        "grouped_motion" => Some("Grouped motion"),
        "temperature" => Some("Temperature"),
        "light_level" => Some("Illuminance"),
        "grouped_light_level" => Some("Grouped illuminance"),
        "contact" => Some("Contact"),
        _ => None, // Battery and tamper are observations, not writable resources.
    }
}

impl Hue {
    pub fn apply_sensor_controls(&mut self, snapshot: &inventory::Snapshot, offline: bool) -> Result<()> {
        let mut live = BTreeSet::new();
        for id in &snapshot.sensors {
            let raw = &snapshot.resources[id];
            let kind = raw["type"].as_str().unwrap_or("");
            let Some(label) = label(kind) else { continue };
            let description = snapshot.description(raw, label);
            let unavailable = offline
                || !snapshot.owner_reachable(raw.pointer("/owner/rid").and_then(Value::as_str))
                || (motion_areas::is_motion(kind) && motion_areas::area(snapshot, raw).is_err());
            let path = format!("/clip/v2/resource/{kind}/{id}");
            let mut fields = Vec::new();
            if let Some(enabled) = raw["enabled"].as_bool() {
                fields.push((
                    "enabled",
                    "switch",
                    format!("{label} enabled"),
                    if enabled { "on".into() } else { "off".into() },
                    json!({"hue_resource_type":kind}),
                    Field::Enabled(enabled),
                ));
            }
            if (matches!(kind, "motion" | "camera_motion") || motion_areas::is_motion(kind))
                && let Some(max) = raw["sensitivity"]["sensitivity_max"].as_u64().and_then(|n| u32::try_from(n).ok())
            {
                let value = raw["sensitivity"]["sensitivity"].as_u64().filter(|n| *n <= u64::from(max));
                let status = raw["sensitivity"]["status"]
                    .as_str()
                    .filter(|s| matches!(*s, "set" | "changing"))
                    .unwrap_or("unknown");
                fields.push(("sensitivity", "number", format!("{label} sensitivity"),
                    value.map(|n| n.to_string()).unwrap_or_else(|| "unknown".into()),
                    json!({"hue_resource_type":kind,"min":0,"max":max,"step":1,"mode":"slider","sensitivity_status":status}),
                    Field::Sensitivity(max)));
            }
            for (suffix, domain, name, state, attrs, field) in fields {
                // ':' cannot appear in CLIP resource IDs, so this never collides with a resource fingerprint.
                let uid = format!("{id}:{suffix}");
                live.insert(uid.clone());
                let fingerprint = json!([description, name, domain, kind]);
                let state = if unavailable { "unavailable" } else { &state };
                if self.descriptions.get(&uid) != Some(&fingerprint) || !self.sensor_controls.contains_key(&uid) {
                    let entity = Entity::register(
                        EntityDescription::new(domain, &uid)
                            .name(&name)
                            .entity_category("config")
                            .device(&inventory::device(&description)),
                        state,
                        attrs,
                    )?;
                    self.sensor_controls.insert(uid.clone(), Control { entity, path: path.clone(), field });
                } else if let Some(control) = self.sensor_controls.get_mut(&uid) {
                    control.entity.set(state, attrs)?;
                    control.path = path.clone();
                    control.field = field;
                }
                self.descriptions.insert(uid.clone(), fingerprint);
            }
        }
        let removed: Vec<_> = self.sensor_controls.keys().filter(|id| !live.contains(*id)).cloned().collect();
        for id in removed {
            if let Some(control) = self.sensor_controls.remove(&id) {
                runewatt_plugin_sdk::entity::remove(&control.entity.id)?;
            }
            self.descriptions.remove(&id);
        }
        Ok(())
    }

    pub fn sensor_command(&self, eid: &str, call: &ServiceCall) -> Result<(String, Value)> {
        let control = self
            .sensor_controls
            .values()
            .find(|c| c.entity.id == eid)
            .ok_or("Choose a Hue sensor control belonging to this bridge")?;
        if control.entity.state() == Some("unavailable") {
            bail!("This Hue sensor control is unavailable");
        }
        let data = call.data.as_object().ok_or("Expected sensor control action fields")?;
        let body = match control.field {
            Field::Enabled(current) if call.domain == "switch" => {
                if !data.is_empty() {
                    bail!("Sensor enable actions accept no fields");
                }
                let enabled = match call.service.as_str() {
                    "turn_on" => true,
                    "turn_off" => false,
                    "toggle" => !current,
                    _ => return Err(call.unsupported()),
                };
                json!({"enabled":enabled})
            }
            Field::Sensitivity(max) if call.is("number", "set_value") => {
                if data.len() != 1 {
                    bail!("Set only the sensitivity value");
                }
                let value = data
                    .get("value")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && v.fract() == 0.0 && (0.0..=f64::from(max)).contains(v))
                    .ok_or_else(|| Error::invalid(format!("Sensitivity must be a whole number between 0 and {max}")))?;
                json!({"sensitivity":{"sensitivity":value as u32}})
            }
            _ => return Err(call.unsupported()),
        };
        Ok((control.path.clone(), body))
    }
}
