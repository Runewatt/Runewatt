//! Restore state across restarts (HA's `core.restore_state`).
//!
//! On shutdown, and every [`SAVE_INTERVAL`] while running, the last state of every
//! *registered* entity is written to `<config>/.storage/core.restore_state` (atomic, 0600).
//! On start, before any integration loads, those entities are put back as `unavailable`
//! with their last attributes plus `"restored": true`, exactly what HA shows for an entity
//! whose integration hasn't set it up yet. Dashboards and automations see the entities (with
//! names, icons and units) instead of nothing, and the owning integration or plugin replaces
//! the placeholder with a real state as soon as it starts. Entities that are not in the
//! registry (e.g. states posted through `POST /api/states`) are not restored, like HA.
//!
//! The last real state value stays in the file (it is not exposed as an attribute), so a
//! future restore API for plugins can hand it back.

use runewatt_core::storage::Store;
use runewatt_core::{Runewatt, SetStateOptions, State};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

pub const STORAGE_KEY: &str = "core.restore_state";
pub const SAVE_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// Don't restore more than this many entities, or attributes larger than this.
const MAX_RESTORE: usize = 20_000;
const MAX_ATTR_BYTES: usize = 16 << 10;

fn store(config_dir: &Path) -> Option<Store> {
    Store::new(Some(config_dir), STORAGE_KEY, 1, 1)
}

/// Held while the saved states are read and written back, so an import's additions aren't lost
/// to a save that read the file before them.
pub(crate) static SAVING: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Write the current state of every registered entity.
pub fn save(runewatt: &Runewatt, config_dir: &Path) {
    let Some(store) = store(config_dir) else { return };
    let _saving = SAVING.lock();
    let registered: std::collections::HashSet<String> =
        runewatt.registries.entities.list().into_iter().map(|e| e.entity_id.to_string()).collect();
    let states: Vec<Value> = runewatt
        .states
        .all()
        .iter()
        .filter(|s| registered.contains(s.entity_id.as_str()))
        // A placeholder we restored ourselves carries no new information.
        .filter(|s| !(s.state == "unavailable" && s.attributes.get("restored") == Some(&json!(true))))
        .map(|s| json!({"state": &**s, "last_seen": runewatt_core::time::isoformat(&chrono::Utc::now())}))
        .collect();
    // Keep entries for entities whose integration didn't come up this run.
    let mut merged: Vec<Value> = states.clone();
    if let Ok(Some(old)) = store.load::<Vec<Value>>() {
        let have: std::collections::HashSet<String> =
            states.iter().filter_map(|v| v["state"]["entity_id"].as_str().map(str::to_owned)).collect();
        merged.extend(old.into_iter().filter(|v| {
            v["state"]["entity_id"].as_str().is_some_and(|id| !have.contains(id) && registered.contains(id))
        }));
    }
    if let Err(e) = store.save(&merged) {
        tracing::warn!("could not save restore state: {e}");
    }
}

/// The saved states, by entity id: each entity's last real state, for integrations that put
/// their own value back (helpers).
pub fn saved(config_dir: &Path) -> std::collections::HashMap<runewatt_core::EntityId, State> {
    let Some(store) = store(config_dir) else { return Default::default() };
    let Ok(Some(saved)) = store.load::<Vec<Value>>() else { return Default::default() };
    saved
        .into_iter()
        .take(MAX_RESTORE)
        .filter_map(|v| serde_json::from_value::<State>(v["state"].clone()).ok())
        .map(|s| (s.entity_id.clone(), s))
        .collect()
}

/// Put registered entities back as `unavailable` placeholders. Returns how many.
pub fn restore(runewatt: &Runewatt, config_dir: &Path) -> usize {
    let Some(store) = store(config_dir) else { return 0 };
    let saved: Vec<Value> = match store.load() {
        Ok(Some(v)) => v,
        Ok(None) => return 0,
        Err(e) => {
            tracing::warn!("ignoring unreadable restore state: {e}");
            return 0;
        }
    };
    put_up(runewatt, saved)
}

/// Put these saved states (`{state, last_seen}`) up as `unavailable` placeholders, for entities
/// that are registered and have no state yet. Returns how many.
pub fn put_up(runewatt: &Runewatt, saved: Vec<Value>) -> usize {
    let mut n = 0;
    for v in saved.into_iter().take(MAX_RESTORE) {
        let Ok(s) = serde_json::from_value::<State>(v["state"].clone()) else { continue };
        if runewatt.registries.entities.get(&s.entity_id).is_none() || runewatt.states.get(&s.entity_id).is_some() {
            continue;
        }
        let mut attrs = s.attributes.clone();
        if serde_json::to_vec(&attrs).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_ATTR_BYTES {
            attrs
                .retain(|k, _| matches!(k.as_str(), "friendly_name" | "icon" | "unit_of_measurement" | "device_class"));
        }
        attrs.insert("restored".into(), json!(true));
        if runewatt.states.set(s.entity_id.clone(), "unavailable", attrs, SetStateOptions::default()).is_ok() {
            n += 1;
        }
    }
    if n > 0 {
        tracing::info!(entities = n, "restored entities as unavailable until their integrations start");
    }
    n
}

/// Periodically save (crash safety); the final save happens in `Server::shutdown`.
pub fn spawn_saver(runewatt: Runewatt, config_dir: std::path::PathBuf) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SAVE_INTERVAL);
        tick.tick().await;
        loop {
            tick.tick().await;
            let (h, d) = (runewatt.clone(), config_dir.clone());
            let _ = tokio::task::spawn_blocking(move || save(&h, &d)).await;
        }
    })
}
