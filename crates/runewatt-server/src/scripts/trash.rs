//! Recently deleted scripts ([`crate::trash`]): deleting keeps the script and the scopes it
//! runs with for 30 days, and restoring puts it back as it was.

use super::{Record, ScriptSystem, not_found};
use crate::automations::replies::{TrashedItem, reply};
use crate::automations::{ApiError, ApiResult, Editor, OBJ, respond};
use crate::trash::{Trash, summary};
use axum::extract::Path;
use axum::http::StatusCode;
use runewatt_api::Authed;
use runewatt_api::auth::Principal;
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_automation::{parse_script, requirements};
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) type ScriptTrash = Trash<Record>;

fn not_in_trash(id: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", format!("no recently deleted script {id}"))
}

/// Whether `p` may see a script that isn't running: it can read every entity it uses.
fn readable(p: &Principal, rec: &Record) -> bool {
    parse_script(&rec.config).0.is_none_or(|a| requirements(&a).entities.iter().all(|e| p.scopes.can_read_entity(e)))
}

fn writer(p: &Principal, doing: &str) -> Result<(), ApiError> {
    if p.scopes.satisfies(Need::AutomationsWrite) {
        Ok(())
    } else {
        Err(ApiError::forbidden(format!("{doing} a script needs automations:write")))
    }
}

impl ScriptSystem {
    /// Move a script to the recently deleted list.
    pub fn delete(&self, p: &Principal, id: &str) -> ApiResult {
        writer(p, "deleting")?;
        let mut recs = self.records.lock();
        let rec = recs.get(id).filter(|_| self.visible(p, id)).cloned().ok_or_else(|| not_found(id))?;
        self.trash.put(id, rec, Editor::of(p))?;
        let mut next = recs.clone();
        next.remove(id);
        if let Err(e) = self.persist(&next) {
            let _ = self.trash.remove(id);
            return Err(e);
        }
        *recs = next;
        drop(recs);
        self.uninstall(id);
        Ok(json!({"id": id, "deleted": true, "restorable": true}))
    }

    pub(super) fn purge_trash(&self) {
        self.trash.purge_expired(runewatt_core::time::now());
    }

    /// Recently deleted scripts this token could see, most recently deleted first.
    pub fn trash_list(&self, p: &Principal) -> Value {
        self.purge_trash();
        let list: Vec<TrashedItem> = self
            .trash
            .list()
            .iter()
            .filter(|(_, t)| readable(p, &t.record))
            .map(|(id, t)| summary(id, t.record.config.get("alias").and_then(Value::as_str).unwrap_or_default(), t))
            .collect();
        reply(list)
    }

    /// Put a deleted script back. The token must hold everything it does, as saving it would.
    pub fn restore(&self, p: &Principal, id: &str) -> ApiResult {
        writer(p, "restoring")?;
        let mut recs = self.records.lock();
        let rec = self.trash.get(id).map(|t| t.record).filter(|r| readable(p, r)).ok_or_else(|| not_in_trash(id))?;
        p.scopes.covers_all(&crate::automations::scope_set(&rec.scopes)).map_err(|missing| {
            ApiError::forbidden(format!("restoring this script needs {missing}, which this token doesn't have"))
        })?;
        if recs.contains_key(id) || self.runewatt.states.get_str(&format!("script.{id}")).is_some() {
            return Err(ApiError::conflict(format!(
                "there's a script.{id} again; delete or rename it to restore this one"
            )));
        }
        if recs.len() >= super::MAX_SCRIPTS {
            return Err(ApiError::conflict(format!("at most {} scripts", super::MAX_SCRIPTS)));
        }
        let mut next = recs.clone();
        next.insert(id.to_owned(), rec.clone());
        self.persist(&next)?;
        *recs = next;
        drop(recs);
        if let Err(e) = self.trash.remove(id) {
            tracing::warn!(script = id, "restored, but still listed as deleted: {}", e.message);
        }
        self.install(id, &rec);
        Ok(json!({"id": id, "restored": true}))
    }

    /// Drop a deleted script for good.
    pub fn purge(&self, p: &Principal, id: &str) -> ApiResult {
        writer(p, "deleting")?;
        self.trash.get(id).filter(|t| readable(p, &t.record)).ok_or_else(|| not_in_trash(id))?;
        self.trash.remove(id)?;
        Ok(json!({"id": id, "purged": true}))
    }

    /// A new script is being saved under a deleted one's id: the deleted one goes for good.
    pub(super) fn replace_trashed(&self, id: &str) -> Result<(), ApiError> {
        self.trash.remove(id).map(|_| ())
    }
}

pub(super) fn routes(s: Arc<ScriptSystem>) -> Vec<RouteSpec> {
    use axum::routing::{delete, get, post};
    let tag = "scripts";
    let id_param = "The deleted script's id";
    let mut v = Vec::new();
    {
        let s = s.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/script_trash",
                "list_deleted_scripts",
                tag,
                Need::AutomationsRead,
                "Scripts deleted in the last 30 days, most recent first; each can be restored until it expires",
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
                "/api/runewatt/script_trash/{id}/restore",
                "restore_script",
                tag,
                Need::AutomationsWrite,
                "Put a deleted script back as it was",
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
            "/api/runewatt/script_trash/{id}",
            "purge_deleted_script",
            tag,
            Need::AutomationsWrite,
            "Drop a deleted script for good",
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
    use crate::test_principal;
    use runewatt_api::activity::ActivityLog;
    use runewatt_core::Runewatt;

    #[tokio::test]
    async fn delete_restore_and_purge() {
        let dir = tempfile::tempdir().unwrap();
        let admin = test_principal(&["admin"]);
        let rw = Runewatt::new_in_memory();
        let sys = ScriptSystem::start(&rw, Arc::new(ActivityLog::default()), Some(dir.path()));
        let doc = json!({"alias": "Bedtime", "sequence": [{"action": "light.turn_off", "target": {"entity_id": "light.hall"}}]});
        sys.save(&admin, "bedtime", &doc).unwrap();
        sys.delete(&admin, "bedtime").unwrap();
        assert!(!rw.services.has_service("script", "bedtime"));
        assert_eq!(sys.trash_list(&admin)[0]["name"], "Bedtime");
        // A token that can't turn the hall light off can't bring back what does.
        let narrow = test_principal(&["automations:write", "states:read:*"]);
        assert_eq!(sys.restore(&narrow, "bedtime").unwrap_err().status, StatusCode::FORBIDDEN);
        sys.restore(&admin, "bedtime").unwrap();
        assert!(rw.services.has_service("script", "bedtime"));
        assert_eq!(sys.get(&admin, "bedtime").unwrap()["config"]["alias"], "Bedtime");
        sys.delete(&admin, "bedtime").unwrap();
        sys.purge(&admin, "bedtime").unwrap();
        assert!(sys.restore(&admin, "bedtime").is_err());
    }
}
