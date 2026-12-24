//! Recently deleted scenes ([`crate::trash`]): deleting keeps the scene and the scopes it needs
//! for 30 days, and restoring puts it back as it was.

use super::{Record, SceneSystem, check, not_found};
use crate::automations::replies::{TrashedItem, reply};
use crate::automations::{ApiError, ApiResult, Editor, OBJ, respond};
use crate::trash::{Trash, summary};
use axum::extract::Path;
use axum::http::StatusCode;
use runewatt_api::Authed;
use runewatt_api::auth::Principal;
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) type SceneTrash = Trash<Record>;

fn not_in_trash(id: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", format!("no recently deleted scene {id}"))
}

fn writer(p: &Principal, doing: &str) -> Result<(), ApiError> {
    if p.scopes.satisfies(Need::AutomationsWrite) {
        Ok(())
    } else {
        Err(ApiError::forbidden(format!("{doing} a scene needs automations:write")))
    }
}

impl SceneSystem {
    /// Move a scene to the recently deleted list.
    pub fn delete(&self, p: &Principal, id: &str) -> ApiResult {
        writer(p, "deleting")?;
        let mut recs = self.records.lock();
        let rec = recs.get(id).filter(|r| self.visible(p, r)).cloned().ok_or_else(|| not_found(id))?;
        self.trash.put(id, rec, Editor::of(p))?;
        let mut next = recs.clone();
        next.remove(id);
        if let Err(e) = self.persist(&next) {
            let _ = self.trash.remove(id);
            return Err(e);
        }
        *recs = next;
        drop(recs);
        self.take_down(id);
        Ok(json!({"id": id, "deleted": true, "restorable": true}))
    }

    pub(super) fn purge_trash(&self) {
        self.trash.purge_expired(runewatt_core::time::now());
    }

    /// Recently deleted scenes this token could see, most recently deleted first.
    pub fn trash_list(&self, p: &Principal) -> Value {
        self.purge_trash();
        let list: Vec<TrashedItem> = self
            .trash
            .list()
            .iter()
            .filter(|(_, t)| self.visible(p, &t.record))
            .map(|(id, t)| summary(id, t.record.config.get("name").and_then(Value::as_str).unwrap_or_default(), t))
            .collect();
        reply(list)
    }

    /// Put a deleted scene back. The token must hold everything it sets, as saving it would.
    pub fn restore(&self, p: &Principal, id: &str) -> ApiResult {
        writer(p, "restoring")?;
        let mut recs = self.records.lock();
        let rec =
            self.trash.get(id).map(|t| t.record).filter(|r| self.visible(p, r)).ok_or_else(|| not_in_trash(id))?;
        p.scopes.covers_all(&crate::automations::scope_set(&rec.scopes)).map_err(|missing| {
            ApiError::forbidden(format!("restoring this scene needs {missing}, which this token doesn't have"))
        })?;
        if recs.contains_key(id) || self.runewatt.states.get_str(&format!("scene.{id}")).is_some() {
            return Err(ApiError::conflict(format!(
                "there's a scene.{id} again; delete or rename it to restore this one"
            )));
        }
        if recs.len() >= super::MAX_SCENES {
            return Err(ApiError::conflict(format!("at most {} scenes", super::MAX_SCENES)));
        }
        let mut next = recs.clone();
        next.insert(id.to_owned(), rec.clone());
        self.persist(&next)?;
        *recs = next;
        drop(recs);
        if let Err(e) = self.trash.remove(id) {
            tracing::warn!(scene = id, "restored, but still listed as deleted: {}", e.message);
        }
        if check(&self.runewatt, &rec.config).ready.is_some() {
            self.install(id, &rec);
            self.runewatt.add_component("scene");
        }
        Ok(json!({"id": id, "restored": true}))
    }

    /// Drop a deleted scene for good.
    pub fn purge(&self, p: &Principal, id: &str) -> ApiResult {
        writer(p, "deleting")?;
        self.trash.get(id).filter(|t| self.visible(p, &t.record)).ok_or_else(|| not_in_trash(id))?;
        self.trash.remove(id)?;
        Ok(json!({"id": id, "purged": true}))
    }

    /// A new scene is being saved under a deleted one's id: the deleted one goes for good.
    pub(super) fn replace_trashed(&self, id: &str) -> Result<(), ApiError> {
        self.trash.remove(id).map(|_| ())
    }
}

pub(super) fn routes(s: Arc<SceneSystem>) -> Vec<RouteSpec> {
    use axum::routing::{delete, get, post};
    let tag = "scenes";
    let id_param = "The deleted scene's id";
    let mut v = Vec::new();
    {
        let s = s.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/scene_trash",
                "list_deleted_scenes",
                tag,
                Need::AutomationsRead,
                "Scenes deleted in the last 30 days, most recent first; each can be restored until it expires",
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
                "/api/runewatt/scene_trash/{id}/restore",
                "restore_scene",
                tag,
                Need::AutomationsWrite,
                "Put a deleted scene back as it was",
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
            "/api/runewatt/scene_trash/{id}",
            "purge_deleted_scene",
            tag,
            Need::AutomationsWrite,
            "Drop a deleted scene for good",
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
    use crate::entity_services::EntityServiceRouter;
    use crate::test_principal;
    use runewatt_core::Runewatt;

    #[tokio::test]
    async fn delete_restore_and_purge() {
        let dir = tempfile::tempdir().unwrap();
        let admin = test_principal(&["admin"]);
        let rw = Runewatt::new_in_memory();
        let sys = SceneSystem::start(&rw, &EntityServiceRouter::new(rw.clone()), Some(dir.path()));
        let doc = json!({"name": "Reading", "entities": {"light.lamp": {"state": "on", "brightness": 120}}});
        sys.save(&admin, "reading", &doc).unwrap();
        assert!(rw.states.get_str("scene.reading").is_some());
        sys.delete(&admin, "reading").unwrap();
        assert!(rw.states.get_str("scene.reading").is_none());
        assert_eq!(sys.trash_list(&admin)[0]["name"], "Reading");
        // Deleted scenes stay with whoever could see them.
        let other = test_principal(&["automations:write", "states:read:light.other"]);
        assert!(sys.trash_list(&other).as_array().unwrap().is_empty());
        assert!(sys.restore(&other, "reading").is_err());
        sys.restore(&admin, "reading").unwrap();
        assert!(rw.states.get_str("scene.reading").is_some());
        sys.delete(&admin, "reading").unwrap();
        sys.purge(&admin, "reading").unwrap();
        assert!(sys.restore(&admin, "reading").is_err());
    }
}
