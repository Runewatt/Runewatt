//! Recently deleted automations ([`crate::trash`]): deleting keeps the record (versions,
//! scopes, pending version) and its runs for 30 days, and restoring puts it back as it was.

use super::replies::{TrashedItem, reply};
use super::{ApiError, ApiResult, AutomationSystem, Editor, OBJ, Record, respond, scope_set};
use crate::trash::{Trash, summary};
use axum::extract::Path;
use axum::http::StatusCode;
use runewatt_api::Authed;
use runewatt_api::auth::Principal;
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) type AutomationTrash = Trash<Record>;

fn not_in_trash(id: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", format!("no recently deleted automation {id}"))
}

impl AutomationSystem {
    /// Move an automation to the recently deleted list. Its runs stay until it's dropped for good.
    pub fn delete(&self, p: &Principal, id: &str) -> ApiResult {
        let _apply = self.apply.lock();
        let mut recs = self.records.lock();
        let r = recs.get(id).filter(|r| self.visible(p, r)).ok_or_else(|| ApiError::not_found(id))?.clone();
        if !Self::can_write(p) && !r.proposed {
            return Err(ApiError::forbidden("with automations:propose you can only delete drafts"));
        }
        let gone = self.trash.put(id, r, Editor::of(p))?;
        let mut next = recs.clone();
        next.remove(id);
        if let Err(e) = self.persist(&next) {
            let _ = self.trash.remove(id);
            return Err(e);
        }
        *recs = next;
        drop(recs);
        self.grants.write().remove(id);
        self.engine.remove(id);
        self.forget_runs(&gone);
        Ok(json!({"id": id, "deleted": true, "restorable": true}))
    }

    /// Runs of automations that are gone for good.
    fn forget_runs(&self, ids: &[String]) {
        if let Some(log) = self.runs.get() {
            for id in ids {
                log.forget(id);
            }
        }
    }

    /// A new automation is being saved under a deleted one's id: the deleted one (and its
    /// runs) are dropped for good, so the two can't be mixed up.
    pub(super) fn replace_trashed(&self, id: &str) -> Result<(), ApiError> {
        if self.trash.contains(id) {
            self.trash.remove(id)?;
            self.forget_runs(&[id.to_owned()]);
        }
        Ok(())
    }

    /// Drop what's been in the recently deleted list too long.
    pub(super) fn purge_trash(&self) {
        let gone = self.trash.purge_expired(runewatt_core::time::now());
        self.forget_runs(&gone);
    }

    /// Recently deleted automations this token could see, most recently deleted first.
    pub fn trash_list(&self, p: &Principal) -> Value {
        self.purge_trash();
        let list: Vec<TrashedItem> = self
            .trash
            .list()
            .iter()
            .filter(|(_, t)| self.visible(p, &t.record))
            .map(|(id, t)| {
                let alias = t.record.current_config().get("alias").and_then(Value::as_str).unwrap_or_default();
                TrashedItem {
                    enabled: Some(t.record.shown_enabled()),
                    versions: Some(t.record.versions.len()),
                    ..summary(id, alias, t)
                }
            })
            .collect();
        reply(list)
    }

    /// Put a deleted automation back, on or off as it was. One that goes live needs a token
    /// holding everything it does, as turning it on would.
    pub fn restore(&self, p: &Principal, id: &str) -> ApiResult {
        let _apply = self.apply.lock();
        let mut recs = self.records.lock();
        let t = self.trash.get(id).filter(|t| self.visible(p, &t.record)).ok_or_else(|| not_in_trash(id))?;
        let rec = t.record;
        if !Self::can_write(p) && !rec.proposed {
            return Err(ApiError::forbidden("with automations:propose you can only restore drafts"));
        }
        if rec.config.is_some() {
            Self::require_scopes(p, &scope_set(&rec.scopes), "restoring this automation")?;
        }
        if recs.contains_key(id) {
            return Err(ApiError::conflict(format!(
                "there's an automation called {id} again; delete or rename it to restore this one"
            )));
        }
        if recs.len() >= super::MAX_AUTOMATIONS {
            return Err(ApiError::conflict(format!("at most {} automations", super::MAX_AUTOMATIONS)));
        }
        let mut next = recs.clone();
        next.insert(id.to_owned(), rec.clone());
        self.persist(&next)?;
        *recs = next;
        drop(recs);
        if let Err(e) = self.trash.remove(id) {
            tracing::warn!(automation = id, "restored, but still listed as deleted: {}", e.message);
        }
        self.install(id, &rec);
        Ok(json!({"id": id, "restored": true, "enabled": rec.shown_enabled()}))
    }

    /// Drop a deleted automation (and its runs) for good.
    pub fn purge(&self, p: &Principal, id: &str) -> ApiResult {
        let t = self.trash.get(id).filter(|t| self.visible(p, &t.record)).ok_or_else(|| not_in_trash(id))?;
        if !Self::can_write(p) && !t.record.proposed {
            return Err(ApiError::forbidden("with automations:propose you can only delete drafts"));
        }
        self.trash.remove(id)?;
        self.forget_runs(&[id.to_owned()]);
        Ok(json!({"id": id, "purged": true}))
    }
}

pub(super) fn routes(s: Arc<AutomationSystem>) -> Vec<RouteSpec> {
    use axum::routing::{delete, get, post};
    let tag = "automations";
    let id_param = "The deleted automation's id";
    let mut v = Vec::new();
    {
        let s = s.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/automation_trash",
                "list_deleted_automations",
                tag,
                Need::AutomationsRead,
                "Automations deleted in the last 30 days, most recent first; each can be restored until it expires",
                move || {
                    let s = s.clone();
                    get(move |Authed(p): Authed| {
                        let s = s.clone();
                        async move { axum::Json(s.trash_list(&p)) }
                    })
                },
            )
            .response(json!({"type": "array", "items": OBJ()})),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::post(
                "/api/runewatt/automation_trash/{id}/restore",
                "restore_automation",
                tag,
                Need::AutomationsPropose,
                "Put a deleted automation back as it was, with its versions and runs (automations:propose may restore drafts only)",
                move || {
                    let s = s.clone();
                    post(move |Authed(p): Authed, Path(id): Path<String>| {
                        let s = s.clone();
                        async move { respond(s.restore(&p, &id)) }
                    })
                },
            )
            .path_param("id", id_param)
            .response(OBJ()),
        );
    }
    v.push(
        RouteSpec::delete(
            "/api/runewatt/automation_trash/{id}",
            "purge_deleted_automation",
            tag,
            Need::AutomationsPropose,
            "Drop a deleted automation and its runs for good (automations:propose may drop drafts only)",
            move || {
                let s = s.clone();
                delete(move |Authed(p): Authed, Path(id): Path<String>| {
                    let s = s.clone();
                    async move { respond(s.purge(&p, &id)) }
                })
            },
        )
        .path_param("id", id_param)
        .response(OBJ()),
    );
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automations::Stored;
    use crate::test_principal as principal;
    use runewatt_api::activity::ActivityLog;
    use runewatt_core::Runewatt;

    /// The stored automations as the loader reads them: never the recently deleted ones.
    fn stored_ids(dir: &std::path::Path) -> Vec<String> {
        let store = runewatt_core::storage::Store::new(Some(dir), crate::automations::STORE_KEY, 1, 1).unwrap();
        store.load::<Stored>().unwrap().unwrap_or_default().automations.into_keys().collect()
    }

    fn doc(alias: &str) -> Value {
        json!({"alias": alias, "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on"}],
            "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}]})
    }

    #[tokio::test]
    async fn delete_keeps_it_restorable_and_startup_ignores_the_trash() {
        let dir = tempfile::tempdir().unwrap();
        let admin = principal(&["admin"]);
        let rw = Runewatt::new_in_memory();
        let sys = AutomationSystem::start(&rw, Arc::new(ActivityLog::default()), Some(dir.path()));
        sys.save(&admin, "porch", &doc("Porch"), Some(false), false).unwrap();
        sys.save(&admin, "hall", &doc("Hall"), None, false).unwrap();
        let r = sys.delete(&admin, "hall").unwrap();
        assert_eq!(r["restorable"], true);
        assert!(sys.engine.get("hall").is_none());
        let trash = sys.trash_list(&admin);
        assert_eq!(trash[0]["id"], "hall");
        assert_eq!(trash[0]["name"], "Hall");
        assert_eq!(trash[0]["enabled"], true);
        drop(sys);

        // What loads the stored automations at startup doesn't see the deleted one.
        assert_eq!(stored_ids(dir.path()), ["porch"]);
        let rw = Runewatt::new_in_memory();
        let sys = AutomationSystem::start(&rw, Arc::new(ActivityLog::default()), Some(dir.path()));
        assert!(sys.get(&admin, "hall").is_err());
        assert!(sys.engine.get("hall").is_none());
        assert_eq!(sys.trash_list(&admin).as_array().unwrap().len(), 1);

        // Restored as it was: on, with its scopes.
        let r = sys.restore(&admin, "hall").unwrap();
        assert_eq!(r["enabled"], true);
        assert!(sys.engine.get("hall").is_some());
        assert_eq!(sys.get(&admin, "hall").unwrap()["scopes"].as_array().unwrap().len(), 3);
        assert!(sys.trash_list(&admin).as_array().unwrap().is_empty());
        assert!(sys.restore(&admin, "hall").is_err());
    }

    #[tokio::test]
    async fn restore_needs_what_the_automation_does_and_a_new_save_replaces_the_deleted_one() {
        let dir = tempfile::tempdir().unwrap();
        let admin = principal(&["admin"]);
        let rw = Runewatt::new_in_memory();
        let sys = AutomationSystem::start(&rw, Arc::new(ActivityLog::default()), Some(dir.path()));
        sys.save(&admin, "porch", &doc("Porch"), None, false).unwrap();
        sys.delete(&admin, "porch").unwrap();
        // A writer that can't turn the porch light on can't bring back what does.
        let narrow = principal(&["automations:write", "states:read:*"]);
        let e = sys.restore(&narrow, "porch").unwrap_err();
        assert_eq!(e.status, StatusCode::FORBIDDEN);
        // A reader can list but not restore or purge (the commands need more; restore checks too).
        assert_eq!(sys.trash_list(&narrow).as_array().unwrap().len(), 1);
        // Saving a new automation under the id drops the deleted one.
        sys.save(&admin, "porch", &doc("New porch"), None, false).unwrap();
        assert!(sys.trash_list(&admin).as_array().unwrap().is_empty());
        sys.delete(&admin, "porch").unwrap();
        sys.purge(&admin, "porch").unwrap();
        assert!(sys.restore(&admin, "porch").is_err());
    }
}
