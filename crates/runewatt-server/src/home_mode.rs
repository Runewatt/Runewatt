//! The house's mode: `select.home_mode` (home, away, night, guests, vacation).
//!
//! Runewatt owns this entity. `select.select_option` changes it (from a dashboard, an agent, or an
//! automation's `set_mode` action), and the choice survives restarts. Automations react with a
//! `mode` trigger and check it with a `mode` condition.

use crate::entity_services::EntityServiceRouter;
use runewatt_automation::{HOME_MODE_ENTITY, HOME_MODES};
use runewatt_core::registry::EntityRegistration;
use runewatt_core::{Context, EntityId, Runewatt, ServiceCall, ServiceError, ServiceHandler, SetStateOptions};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const PLATFORM: &str = "runewatt";
const FILE: &str = "runewatt.home_mode";

fn file(config_dir: &Path) -> PathBuf {
    config_dir.join(".storage").join(FILE)
}

fn load(path: Option<&Path>) -> String {
    path.and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.get("mode").and_then(Value::as_str).map(str::to_owned))
        .filter(|m| HOME_MODES.contains(&m.as_str()))
        .unwrap_or_else(|| "home".into())
}

fn save(path: Option<&Path>, mode: &str) {
    if let Some(p) = path
        && let Err(e) = runewatt_core::storage::write_atomic(p, json!({"mode": mode}).to_string().as_bytes())
    {
        tracing::warn!("could not save the home mode: {e}");
    }
}

fn publish(h: &Runewatt, id: &EntityId, mode: &str, ctx: Option<Context>) {
    let mut a = Map::new();
    a.insert("options".into(), json!(HOME_MODES));
    a.insert("friendly_name".into(), json!("Home mode"));
    a.insert("icon".into(), json!("mdi:home-switch"));
    let _ = h.states.set(id.clone(), mode, a, SetStateOptions { context: ctx, ..Default::default() });
}

fn handler(h: Runewatt, id: EntityId, path: Option<PathBuf>) -> ServiceHandler {
    Arc::new(move |call: ServiceCall| {
        let (h, id, path) = (h.clone(), id.clone(), path.clone());
        Box::pin(async move {
            if call.domain != "select" || call.service != "select_option" {
                return Err(ServiceError::Validation(format!(
                    "{}.{} isn't supported by the home mode (use select.select_option)",
                    call.domain, call.service
                )));
            }
            let option = call.data.get("option").and_then(Value::as_str).unwrap_or("");
            if !HOME_MODES.contains(&option) {
                return Err(ServiceError::Validation(format!("{option:?} isn't a mode ({})", HOME_MODES.join(", "))));
            }
            if call.targets().contains(&id) {
                publish(&h, &id, option, Some(call.context.clone()));
                save(path.as_deref(), option);
            }
            Ok(None)
        })
    })
}

/// Create `select.home_mode` with the saved mode (or `home`) and handle `select_option` for it.
pub fn setup(h: &Runewatt, router: &Arc<EntityServiceRouter>, config_dir: Option<&Path>) {
    let reg = EntityRegistration {
        domain: "select".into(),
        platform: PLATFORM.into(),
        unique_id: "home_mode".into(),
        suggested_object_id: Some("home_mode".into()),
        original_name: Some("Home mode".into()),
        original_icon: Some("mdi:home-switch".into()),
        exclusive_id: true,
        ..Default::default()
    };
    let entry = match h.register_entity(reg) {
        Ok(e) if e.entity_id.as_str() == HOME_MODE_ENTITY => e,
        Ok(e) => {
            tracing::warn!(entity = %e.entity_id, "the home mode didn't get {HOME_MODE_ENTITY}; mode triggers won't see it");
            return;
        }
        Err(e) => {
            tracing::warn!("couldn't create {HOME_MODE_ENTITY}: {e}");
            return;
        }
    };
    let path = config_dir.map(file);
    publish(h, &entry.entity_id, &load(path.as_deref()), None);
    router.claim(entry.entity_id.clone(), PLATFORM, handler(h.clone(), entry.entity_id, path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_mode_is_a_select_that_survives_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let h = Runewatt::new_in_memory();
        let router = EntityServiceRouter::new(h.clone());
        setup(&h, &router, Some(dir.path()));
        assert_eq!(h.states.get_str(HOME_MODE_ENTITY).unwrap().state, "home");
        let call = |opt: &str| {
            let mut data = Map::new();
            data.insert("option".into(), json!(opt));
            let mut target = Map::new();
            target.insert("entity_id".into(), json!(HOME_MODE_ENTITY));
            h.services.call("select", "select_option", data, Some(target), Context::new(), false)
        };
        call("away").await.unwrap();
        assert_eq!(h.states.get_str(HOME_MODE_ENTITY).unwrap().state, "away");
        assert!(call("party").await.is_err());
        assert_eq!(h.states.get_str(HOME_MODE_ENTITY).unwrap().state, "away");

        let h2 = Runewatt::new_in_memory();
        let r2 = EntityServiceRouter::new(h2.clone());
        setup(&h2, &r2, Some(dir.path()));
        assert_eq!(h2.states.get_str(HOME_MODE_ENTITY).unwrap().state, "away", "kept across restarts");
    }
}
