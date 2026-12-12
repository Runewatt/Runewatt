//! MotionAware services and their area configuration can arrive independently.
use super::*;

pub fn is_motion(kind: &str) -> bool {
    matches!(kind, "convenience_area_motion" | "security_area_motion")
}

pub fn supported(kind: &str) -> bool {
    kind == "motion_area_configuration" || is_motion(kind)
}

pub fn health(area: &Value) -> &str {
    match area["health"].as_str() {
        Some(value @ ("healthy" | "degraded" | "recovering" | "unrecoverable" | "not_running")) => value,
        _ => "unknown",
    }
}

/// Accept an explicit owner or the area's service list, but never choose an arbitrary
/// area when they conflict. Missing parents affect this service, not the whole bridge.
pub fn area<'a>(
    snapshot: &'a inventory::Snapshot,
    resource: &'a Value,
) -> std::result::Result<&'a Value, &'static str> {
    if resource["type"] == "motion_area_configuration" {
        return Ok(resource);
    }
    let mut candidates = BTreeSet::new();
    if let Some(owner) = resource.pointer("/owner/rid").and_then(Value::as_str)
        && snapshot.resources.get(owner).is_some_and(|r| r["type"] == "motion_area_configuration")
    {
        candidates.insert(owner);
    }
    for (id, config) in &snapshot.resources {
        if config["type"] == "motion_area_configuration"
            && config["services"].as_array().is_some_and(|services| {
                services.iter().any(|s| s["rid"] == resource["id"] && s["rtype"] == resource["type"])
            })
        {
            candidates.insert(id.as_str());
        }
    }
    match candidates.len() {
        0 => Err("The bridge has not supplied this motion service's area configuration"),
        1 => Ok(&snapshot.resources[*candidates.first().unwrap()]),
        _ => Err("The bridge linked this motion service to conflicting areas"),
    }
}

fn name(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty() && s.len() <= 255 && !s.chars().any(char::is_control))
}

pub fn description(snapshot: &inventory::Snapshot, resource: &Value) -> Value {
    let (id, label, room) = match area(snapshot, resource) {
        Ok(area) => {
            let group = area.pointer("/group/rid").and_then(Value::as_str).and_then(|id| snapshot.resources.get(id));
            let room = group.filter(|g| g["type"] == "room").and_then(|g| name(&g["metadata"]["name"]));
            (area["id"].as_str().unwrap(), name(&area["name"]).unwrap_or("MotionAware area"), room)
        }
        Err(_) => (resource["id"].as_str().unwrap(), "Unassigned MotionAware sensor", None),
    };
    json!({"identifier":format!("hue:{id}"),"name":label,"manufacturer":"Signify",
        "model":"MotionAware","area":room,"bridge":format!("hue:{}",snapshot.bridge)})
}

pub fn apply_readiness(snapshot: &inventory::Snapshot, resource: &Value, reading: &mut sensors::Reading) {
    if !is_motion(resource["type"].as_str().unwrap_or("")) {
        return;
    }
    match area(snapshot, resource) {
        Ok(area) => {
            reading.attrs["motion_area_id"] = area["id"].clone();
            reading.attrs["motion_area_health"] = json!(health(area));
            reading.attrs["motion_area_enabled"] = json!(area["enabled"].as_bool());
            if area["enabled"] != true || !matches!(health(area), "healthy" | "degraded") {
                reading.state = "unavailable".into();
            }
            // An absent enabled field is not permission to display a potentially old report.
            if resource["enabled"] != true {
                reading.state = "unavailable".into();
            }
        }
        Err(error) => {
            reading.state = "unavailable".into();
            reading.attrs["error"] = json!(error);
        }
    }
}
