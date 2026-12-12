//! Persistent room assignments are valid only for the map the user reviewed.
use runewatt_core::{EntityId, Runewatt};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

type Checked<T> = Result<T, String>;
fn text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}
pub(crate) fn segments(value: &Value) -> Checked<BTreeMap<String, String>> {
    let map = value.as_object().ok_or("Waiting for the vacuum's room map")?;
    if map.is_empty() || map.len() > 64 || value.to_string().len() > 2048 {
        return Err("The vacuum's room map is empty or too large".into());
    }
    map.iter()
        .map(|(id, name)| {
            let name = name.as_str().filter(|name| text(name)).ok_or("Invalid vacuum segment name")?;
            if !text(id) {
                return Err("Invalid vacuum segment ID".into());
            }
            Ok((id.clone(), name.to_owned()))
        })
        .collect()
}
pub(crate) fn current(r: &Runewatt, id: &EntityId) -> Checked<BTreeMap<String, String>> {
    let state = r.states.get(id).ok_or("The vacuum is unavailable")?;
    if id.domain() != "vacuum" || matches!(state.state.as_str(), "unknown" | "unavailable") {
        return Err("Wait for a fresh vacuum report".into());
    }
    if state.attributes.get("supported_features").and_then(Value::as_u64).unwrap_or(0) & 16384 == 0 {
        return Err("This vacuum does not support room cleaning".into());
    }
    segments(state.attributes.get("segments").unwrap_or(&Value::Null))
}
pub(crate) fn options(r: &Runewatt, id: &EntityId, value: &Map<String, Value>) -> Checked<Map<String, Value>> {
    if value.keys().any(|k| !matches!(k.as_str(), "area_mapping" | "last_seen_segments")) {
        return Err("Unknown vacuum room option".into());
    }
    let current = current(r, id)?;
    let snapshot = value
        .get("last_seen_segments")
        .and_then(Value::as_array)
        .ok_or("Review the vacuum's room map before saving")?;
    if snapshot.len() != current.len() {
        return Err("The vacuum map changed; review room assignments".into());
    }
    let mut seen = HashSet::new();
    for entry in snapshot {
        let key = entry["id"].as_str().ok_or("Invalid segment snapshot")?;
        if !seen.insert(key) || current.get(key).is_none_or(|name| Some(name.as_str()) != entry["name"].as_str()) {
            return Err("The vacuum map changed; review room assignments".into());
        }
    }
    let mapping = value.get("area_mapping").and_then(Value::as_object).ok_or("Room assignments must be an object")?;
    if mapping.len() > 64 {
        return Err("Too many room assignments".into());
    }
    let mut assigned = HashSet::new();
    for (area, ids) in mapping {
        if r.registries.areas.get(area).is_none() {
            return Err("An assigned room no longer exists".into());
        }
        let ids =
            ids.as_array().filter(|ids| !ids.is_empty() && ids.len() <= 64).ok_or("Choose segments for each room")?;
        for id in ids {
            let id = id.as_str().ok_or("Invalid segment ID")?;
            if !current.contains_key(id) || !assigned.insert(id) {
                return Err("Assign each reported segment to at most one room".into());
            }
        }
    }
    Ok(json!({"area_mapping":mapping,"last_seen_segments":current.iter().map(|(id,name)| json!({"id":id,"name":name})).collect::<Vec<_>>()}).as_object().unwrap().clone())
}
