//! Read-only CLIP sensor resources. Missing/invalid readings never become zero or false.
use super::*;

pub struct Reading {
    pub domain: &'static str,
    pub name: &'static str,
    pub class: &'static str,
    pub unit: Option<&'static str>,
    pub diagnostic: bool,
    pub state: String,
    pub attrs: Value,
}

pub fn supported(kind: &str) -> bool {
    matches!(
        kind,
        "motion"
            | "camera_motion"
            | "grouped_motion"
            | "temperature"
            | "light_level"
            | "grouped_light_level"
            | "device_power"
            | "contact"
            | "tamper"
    )
}

// A present modern report is authoritative, even if malformed. Falling back to the
// deprecated value in that case could present an old observation as current.
fn measured<'a>(feature: &'a Value, report: &str, field: &str, valid: &str) -> Option<&'a Value> {
    if feature.get(valid).is_some_and(|v| v != true) {
        return None;
    }
    match feature.get(report).filter(|v| !v.is_null()) {
        Some(report) => report.get(field),
        None => feature.get(field),
    }
}

fn binary(v: Option<bool>) -> String {
    v.map(|v| if v { "on" } else { "off" }).unwrap_or("unknown").into()
}

fn numeric(v: Option<f64>) -> String {
    v.filter(|v| v.is_finite()).map(|v| v.to_string()).unwrap_or_else(|| "unknown".into())
}

pub fn reading(v: &Value) -> Reading {
    let kind = v["type"].as_str().unwrap_or("");
    let mut r = Reading {
        domain: "sensor",
        name: "Sensor",
        class: "",
        unit: None,
        diagnostic: false,
        state: "unknown".into(),
        attrs: json!({"hue_resource_type":kind}),
    };
    match kind {
        "motion" | "camera_motion" | "grouped_motion" | "convenience_area_motion" | "security_area_motion" => {
            r.domain = "binary_sensor";
            r.name = match kind {
                "convenience_area_motion" => "Convenience motion",
                "security_area_motion" => "Security motion",
                _ => "Motion",
            };
            r.class = "motion";
            r.state =
                binary(measured(&v["motion"], "motion_report", "motion", "motion_valid").and_then(Value::as_bool));
        }
        "motion_area_configuration" => {
            r.name = "Motion area health";
            r.diagnostic = true;
            r.state = motion_areas::health(v).into();
            r.attrs["enabled"] = json!(v["enabled"].as_bool());
            if let Some(participants) = v["participants"].as_array() {
                r.attrs["participants"] = json!(participants.len());
                r.attrs["unhealthy_participants"] =
                    json!(participants.iter().filter(|p| p["status"]["health"] == "unhealthy").count());
            }
        }
        "temperature" => {
            r.name = "Temperature";
            r.class = "temperature";
            r.unit = Some("°C");
            r.state = numeric(
                measured(&v["temperature"], "temperature_report", "temperature", "temperature_valid")
                    .and_then(Value::as_f64)
                    .filter(|t| *t >= -273.15),
            );
        }
        "light_level" | "grouped_light_level" => {
            r.name = "Illuminance";
            r.class = "illuminance";
            r.unit = Some("lx");
            let level = measured(&v["light"], "light_level_report", "light_level", "light_level_valid")
                .and_then(Value::as_u64)
                .filter(|l| *l <= 65535);
            r.attrs["light_level"] = json!(level);
            r.state =
                numeric(level.map(|l| {
                    if l == 0 { 0.0 } else { (10_f64.powf((l as f64 - 1.0) / 10000.0) * 100.0).round() / 100.0 }
                }));
        }
        "device_power" => {
            r.name = "Battery";
            r.class = "battery";
            r.unit = Some("%");
            r.diagnostic = true;
            r.state = numeric(v["power_state"]["battery_level"].as_u64().filter(|l| *l <= 100).map(|l| l as f64));
            if let Some(state @ ("normal" | "low" | "critical")) = v["power_state"]["battery_state"].as_str() {
                r.attrs["battery_state"] = json!(state);
            }
        }
        "contact" => {
            r.domain = "binary_sensor";
            r.name = "Opening";
            r.class = "opening";
            r.state = binary(match v["contact_report"]["state"].as_str() {
                Some("contact") => Some(false),
                Some("no_contact") => Some(true),
                _ => None,
            });
        }
        "tamper" => {
            r.domain = "binary_sensor";
            r.name = "Tamper";
            r.class = "tamper";
            r.diagnostic = true;
            let reports = v["tamper_reports"].as_array();
            r.state = binary(reports.and_then(|reports| {
                if reports.iter().any(|p| p["state"] == "tampered") {
                    Some(true)
                } else if !reports.is_empty() && reports.iter().all(|p| p["state"] == "not_tampered") {
                    Some(false)
                } else {
                    None
                }
            }));
        }
        _ => {}
    }
    if kind != "motion_area_configuration" && v.get("enabled").is_some_and(|e| e != true) {
        r.state = "unavailable".into();
        r.attrs["enabled"] = json!(false);
    }
    r
}

impl Hue {
    pub fn apply_sensors(&mut self, snapshot: &inventory::Snapshot, offline: bool) -> Result<()> {
        let mut live = BTreeSet::new();
        for id in &snapshot.sensors {
            live.insert(id.clone());
            let raw = &snapshot.resources[id];
            let mut r = reading(raw);
            motion_areas::apply_readiness(snapshot, raw, &mut r);
            let description = snapshot.description(raw, r.name);
            let fingerprint = json!([description, r.domain, r.name, raw["type"]]);
            let state = if offline || !snapshot.owner_reachable(raw.pointer("/owner/rid").and_then(Value::as_str)) {
                "unavailable"
            } else {
                &r.state
            };
            if self.descriptions.get(id) != Some(&fingerprint) || !self.sensors.contains_key(id) {
                // A malformed/replaced resource may reuse its ID for another platform.
                // Remove the old entity before registering the new domain, avoiding a ghost.
                if self.sensors.get(id).is_some_and(|e| !e.id.starts_with(&format!("{}.", r.domain)))
                    && let Some(old) = self.sensors.remove(id)
                {
                    runewatt_plugin_sdk::entity::remove(&old.id)?;
                }
                let mut desc =
                    EntityDescription::new(r.domain, id).name(r.name).device(&inventory::device(&description));
                if !r.class.is_empty() {
                    desc = desc.device_class(r.class);
                }
                if let Some(unit) = r.unit {
                    desc = desc.unit(unit).state_class("measurement");
                }
                if r.diagnostic {
                    desc = desc.diagnostic();
                }
                let entity = Entity::register(desc, state, r.attrs)?;
                self.sensors.insert(id.clone(), entity);
                self.descriptions.insert(id.clone(), fingerprint);
            } else if let Some(entity) = self.sensors.get_mut(id) {
                entity.set(state, r.attrs)?;
            }
        }
        let removed: Vec<_> = self.sensors.keys().filter(|id| !live.contains(*id)).cloned().collect();
        for id in removed {
            if let Some(entity) = self.sensors.remove(&id) {
                runewatt_plugin_sdk::entity::remove(&entity.id)?;
            }
            self.descriptions.remove(&id);
        }
        Ok(())
    }
}
