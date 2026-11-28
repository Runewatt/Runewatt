//! `zone.home`: where the house is, for zone triggers and conditions.
//!
//! Runewatt owns this entity. Its latitude, longitude and radius come from Settings (General:
//! Latitude, Longitude, Home radius) and follow changes there. Like Home Assistant's, its state
//! is how many people (`person.*`) are in it, and `persons` lists them. Other zones can come from
//! plugins: any `zone.*` entity with `latitude`, `longitude` and `radius` works in automations.

use runewatt_automation::eval::in_zone;
use runewatt_core::event::event_types::{CORE_CONFIG_UPDATED, STATE_CHANGED};
use runewatt_core::registry::EntityRegistration;
use runewatt_core::{EntityId, Runewatt, SetStateOptions, State};
use serde_json::{Map, json};
use std::sync::Arc;

pub const HOME_ZONE: &str = "zone.home";

fn people_in(h: &Runewatt, zone: Option<&State>) -> Vec<String> {
    let mut v: Vec<String> = h
        .states
        .all_in_domain("person")
        .into_iter()
        .filter(|s| in_zone(s, HOME_ZONE, zone))
        .map(|s| s.entity_id.to_string())
        .collect();
    v.sort();
    v
}

fn publish(h: &Runewatt, id: &EntityId) {
    let (lat, lon, radius, name) = {
        let c = h.config.read();
        (c.latitude, c.longitude, c.radius.max(0), c.location_name.clone())
    };
    let mut a = Map::new();
    a.insert("latitude".into(), json!(lat));
    a.insert("longitude".into(), json!(lon));
    a.insert("radius".into(), json!(radius));
    a.insert("passive".into(), json!(false));
    a.insert("editable".into(), json!(false));
    a.insert("icon".into(), json!("mdi:home"));
    a.insert("friendly_name".into(), json!(if name.trim().is_empty() { "Home".to_owned() } else { name }));
    // Count people against the zone as it is now (coordinates may just have changed).
    let now = runewatt_core::time::now();
    let zone = State {
        entity_id: id.clone(),
        state: "0".into(),
        attributes: a.clone(),
        last_changed: now,
        last_reported: now,
        last_updated: now,
        context: Default::default(),
    };
    let people = people_in(h, Some(&zone));
    let count = people.len().to_string();
    a.insert("persons".into(), json!(people));
    if h.states.get(id).is_some_and(|s| s.state == count && s.attributes == a) {
        return;
    }
    let _ = h.states.set(id.clone(), &count, a, SetStateOptions::default());
}

/// Create `zone.home` and keep it up to date. Needs a Tokio runtime.
pub fn setup(h: &Runewatt) -> Option<tokio::task::JoinHandle<()>> {
    let reg = EntityRegistration {
        domain: "zone".into(),
        platform: "runewatt".into(),
        unique_id: "home".into(),
        suggested_object_id: Some("home".into()),
        original_name: Some("Home".into()),
        original_icon: Some("mdi:home".into()),
        exclusive_id: true,
        ..Default::default()
    };
    let id = match h.register_entity(reg) {
        Ok(e) if e.entity_id.as_str() == HOME_ZONE => e.entity_id,
        Ok(e) => {
            tracing::warn!(entity = %e.entity_id, "the home zone didn't get {HOME_ZONE}; zone triggers on it won't work");
            return None;
        }
        Err(e) => {
            tracing::warn!("couldn't create {HOME_ZONE}: {e}");
            return None;
        }
    };
    publish(h, &id);
    let mut sub = h.bus.subscribe(None);
    let h = h.clone();
    let id = Arc::new(id);
    Some(tokio::spawn(async move {
        while let Some(ev) = sub.recv().await {
            let person = ev.event_type == STATE_CHANGED
                && ev.data.get("entity_id").and_then(|e| e.as_str()).is_some_and(|e| e.starts_with("person."));
            if person || ev.event_type == CORE_CONFIG_UPDATED {
                runewatt_core::guard::guard("updating the home zone", || publish(&h, &id));
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_home_zone_follows_settings_and_counts_people() {
        let h = Runewatt::new_in_memory();
        {
            let mut c = h.config.write();
            c.latitude = 52.37;
            c.longitude = 4.90;
            c.radius = 150;
        }
        let task = setup(&h).unwrap();
        let z = h.states.get_str(HOME_ZONE).unwrap();
        assert_eq!((z.state.as_str(), z.attributes["radius"].as_i64()), ("0", Some(150)));
        let set = |e: &str, s: &str, a: serde_json::Value| {
            h.states
                .set(EntityId::new(e).unwrap(), s, a.as_object().cloned().unwrap(), SetStateOptions::default())
                .unwrap();
        };
        set("person.ann", "home", json!({}));
        set("person.bob", "not_home", json!({"latitude": 52.3705, "longitude": 4.9, "gps_accuracy": 5}));
        for _ in 0..100 {
            if h.states.get_str(HOME_ZONE).unwrap().state == "2" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let z = h.states.get_str(HOME_ZONE).unwrap();
        assert_eq!(z.state, "2");
        assert_eq!(z.attributes["persons"], json!(["person.ann", "person.bob"]));
        // Moving the house: Bob's coordinates are now far away.
        h.config.write().latitude = 51.0;
        h.bus.fire(CORE_CONFIG_UPDATED, json!({}), Default::default());
        for _ in 0..100 {
            if h.states.get_str(HOME_ZONE).unwrap().state == "1" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(h.states.get_str(HOME_ZONE).unwrap().attributes["latitude"], json!(51.0));
        assert_eq!(h.states.get_str(HOME_ZONE).unwrap().state, "1");
        task.abort();
    }
}
