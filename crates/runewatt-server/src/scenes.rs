//! Scenes: the states a set of entities should be in, applied together, in Home Assistant's
//! syntax (`name`, `icon`, `entities: {"light.lamp": {"state": "on", "brightness": 120}}`).
//!
//! Each scene is `scene.<id>`, whose state is when it was last turned on, and
//! `scene.turn_on` applies it. As in Home Assistant, `scene.apply` applies states given in the
//! call, `scene.create` makes a scene until the next restart (from given states, or a snapshot
//! of entities as they are now), `scene.delete` removes one made that way, and `scene.reload`
//! reads the stored scenes again.
//!
//! Applying a state makes the calls [`runewatt_core::reproduce`] works out (`light.turn_on` with
//! the brightness, `cover.set_cover_position`, ...), skipping entities already in it. Saving a
//! scene works as for scripts: it's checked first, it takes `automations:write`, and whoever
//! saves it must be allowed every call it makes and to read every entity in it. Turning a scene
//! on takes permission to call `scene.turn_on` on it, so a token allowed `scene.movie_time` can
//! set the house the way that scene does, and nothing more. `scene.apply` and `scene.create`
//! are checked against the entities they'd change (`runewatt_api::rest::check_service_call`).

use crate::automations::replies::{DocSaveResult, DocValidateResult, SceneCapture, SceneSummary, reply};
use crate::automations::{ApiError, ApiResult, Editor, OBJ, body_json, derive_scopes, respond};
use crate::entity_services::EntityServiceRouter;
use axum::body::Bytes;
use axum::extract::Path;
use axum::http::StatusCode;
use futures::future::join_all;
use parking_lot::Mutex;
use runewatt_api::Authed;
use runewatt_api::auth::Principal;
use runewatt_api::ext::{WsCommandSpec, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_automation::{Problem, Requirements, Severity};
use runewatt_core::reproduce::{self, Target};
use runewatt_core::storage::Store;
use runewatt_core::{Context, EntityId, Runewatt, ServiceCall, ServiceDescription, ServiceError, SetStateOptions};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path as FsPath;
use std::sync::{Arc, Weak};

mod trash;

const STORE_KEY: &str = "runewatt.scenes";
pub const MAX_SCENES: usize = 1_000;
/// Most entities in one scene.
pub const MAX_ENTITIES: usize = 500;
/// Largest scene document accepted (bytes of JSON).
const MAX_DOC_BYTES: usize = 256 * 1024;
const MAX_NAME: usize = 255;
/// The `scene.*` services; a scene can't take one of these ids.
const SHARED_SERVICES: &[&str] = &["turn_on", "apply", "create", "delete", "reload"];
const OWNER: &str = "scene";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    /// The scene, normalized.
    config: Value,
    /// What applying it needs (checked against whoever saved it).
    scopes: Vec<String>,
    created: Editor,
    edited: Editor,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    scenes: BTreeMap<String, Record>,
}

/// A scene ready to apply.
#[derive(Clone)]
struct Scene {
    name: String,
    icon: Option<String>,
    entities: Vec<(String, Target)>,
    /// Made by `scene.create`: kept until a restart, and `scene.delete` can remove it.
    dynamic: bool,
}

/// A scene document checked: what's wrong, and when nothing is, the scene and what it needs.
pub struct Checked {
    pub problems: Vec<Problem>,
    ready: Option<(Value, Scene, Vec<String>)>,
}

fn has_errors(p: &[Problem]) -> bool {
    p.iter().any(|p| p.severity == Severity::Error)
}

fn not_found(id: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", format!("no scene {id}"))
}

fn valid_id(id: &str) -> bool {
    runewatt_automation::valid_id(id)
}

/// Check a scene's entities: each a known kind of entity, with a state it can be brought to.
fn check_entities(runewatt: &Runewatt, v: Option<&Value>, out: &mut Vec<Problem>) -> Vec<(String, Target)> {
    let mut list = Vec::new();
    let Some(m) = v.and_then(Value::as_object) else {
        out.push(Problem::error("/entities", "entities is an object of entity ids and the states to set them to"));
        return list;
    };
    if m.is_empty() {
        out.push(Problem::error("/entities", "Add at least one entity."));
    }
    if m.len() > MAX_ENTITIES {
        out.push(Problem::error("/entities", format!("at most {MAX_ENTITIES} entities in a scene")));
        return list;
    }
    for (eid, v) in m {
        let path = format!("/entities/{}", eid.replace('~', "~0").replace('/', "~1"));
        if EntityId::new(eid).is_err() {
            out.push(Problem::error(path, format!("{eid:?} isn't an entity id")));
            continue;
        }
        let domain = eid.split_once('.').map_or("", |(d, _)| d);
        if !reproduce::DOMAINS.contains(&domain) {
            out.push(Problem::error(path, format!("a scene can't set {domain} entities")));
            continue;
        }
        let t = match reproduce::parse_target(v).and_then(|t| reproduce::calls(eid, &t).map(|_| t)) {
            Ok(t) => t,
            Err(e) => {
                out.push(Problem::error(path, e));
                continue;
            }
        };
        if runewatt.states.get_str(eid).is_none()
            && EntityId::new(eid).ok().and_then(|e| runewatt.registries.entities.get(&e)).is_none()
        {
            out.push(Problem::warning(path, format!("{eid} doesn't exist (yet).")));
        }
        list.push((eid.clone(), t));
    }
    list
}

/// What applying these states needs: each call it makes, and reading each entity.
fn needs(entities: &[(String, Target)]) -> Requirements {
    let mut r = Requirements::default();
    for (eid, t) in entities {
        let domain = eid.split_once('.').map_or("", |(d, _)| d);
        for (svc, _) in reproduce::calls(eid, t).unwrap_or_default() {
            r.services.insert(format!("{domain}.{svc}"));
        }
        r.entities.insert(eid.clone());
    }
    r
}

/// Check a scene document (HA's keys: `id`, `name`, `icon`, `entities`, `metadata`).
pub fn check(runewatt: &Runewatt, doc: &Value) -> Checked {
    let mut problems = Vec::new();
    let Some(m) = doc.as_object() else {
        problems.push(Problem::error("", "a scene is a JSON object"));
        return Checked { problems, ready: None };
    };
    for k in m.keys() {
        if !matches!(k.as_str(), "id" | "name" | "icon" | "entities" | "metadata") {
            problems.push(Problem::error(
                format!("/{k}"),
                format!("unknown key {k:?}; a scene has name, icon and entities"),
            ));
        }
    }
    let name = m.get("name").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if name.is_empty() {
        problems.push(Problem::error("/name", "Give it a name."));
    } else if name.chars().count() > MAX_NAME {
        problems.push(Problem::error("/name", format!("at most {MAX_NAME} characters")));
    }
    let icon = match m.get("icon") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            problems.push(Problem::error("/icon", "icon is a string, like mdi:sofa"));
            None
        }
    };
    if m.get("id").is_some_and(|v| !v.as_str().is_some_and(valid_id)) {
        problems.push(Problem::error("/id", "the id is lowercase letters, digits and _ (up to 64)"));
    }
    if m.get("metadata").is_some_and(|v| !v.is_object()) {
        problems.push(Problem::error("/metadata", "metadata is an object"));
    }
    let entities = check_entities(runewatt, m.get("entities"), &mut problems);
    if has_errors(&problems) {
        return Checked { problems, ready: None };
    }
    let scopes = match derive_scopes(&needs(&entities)) {
        Ok(s) => s.to_strings(),
        Err(p) => {
            problems.extend(p);
            return Checked { problems, ready: None };
        }
    };
    let mut config = Map::new();
    config.insert("name".into(), json!(name));
    if let Some(i) = &icon {
        config.insert("icon".into(), json!(i));
    }
    config.insert("entities".into(), m["entities"].clone());
    if let Some(meta) = m.get("metadata") {
        config.insert("metadata".into(), meta.clone());
    }
    let scene = Scene { name: name.to_owned(), icon, entities, dynamic: false };
    Checked { problems, ready: Some((Value::Object(config), scene, scopes)) }
}

/// Add Home Assistant's scenes to the ones stored in `config_dir` (`runewatt import-ha`, with
/// the server stopped), each needing the calls that set it. One with problems, or whose id is
/// already here, is left out. With `write` false nothing is saved (a preview).
pub(crate) fn import_ha(
    runewatt: &Runewatt,
    config_dir: &FsPath,
    items: Vec<(String, Value)>,
    write: bool,
) -> anyhow::Result<Vec<(String, crate::ha_import::Fate)>> {
    let store = Store::new(Some(config_dir), STORE_KEY, 1, 1).ok_or_else(|| anyhow::anyhow!("no storage"))?;
    let mut stored: Stored =
        store.load().map_err(|e| anyhow::anyhow!("reading the scenes already here: {e}"))?.unwrap_or_default();
    let out = plan_import(runewatt, &mut stored.scenes, items);
    if write && out.iter().any(|(_, f)| matches!(f, crate::ha_import::Fate::Added)) {
        store.save(&stored).map_err(|e| anyhow::anyhow!("saving the scenes: {e}"))?;
    }
    Ok(out)
}

/// Check each of Home Assistant's scenes and add the ones that pass to `stored`.
fn plan_import(
    runewatt: &Runewatt,
    stored: &mut BTreeMap<String, Record>,
    items: Vec<(String, Value)>,
) -> Vec<(String, crate::ha_import::Fate)> {
    use crate::ha_import::{Fate, summary};
    let ed = Editor::imported();
    let mut out = Vec::new();
    for (id, mut doc) in items {
        let fate = if !valid_id(&id) {
            Fate::Left("its id isn't lowercase letters, digits and _".into())
        } else if SHARED_SERVICES.contains(&id.as_str()) {
            Fate::Left(format!("{id} is one of the scene.* services"))
        } else if stored.contains_key(&id) {
            Fate::Left("already here".into())
        } else if stored.len() >= MAX_SCENES {
            Fate::Left(format!("at most {MAX_SCENES} scenes"))
        } else if serde_json::to_vec(&doc).map_or(usize::MAX, |b| b.len()) > MAX_DOC_BYTES {
            Fate::Left(format!("larger than {} KiB", MAX_DOC_BYTES / 1024))
        } else if let Some(m) = doc.as_object_mut() {
            // HA's id is its own unique id; ours is the entity's.
            m.remove("id");
            let Checked { problems, ready } = check(runewatt, &doc);
            match ready {
                Some((config, _, scopes)) => {
                    stored.insert(id.clone(), Record { config, scopes, created: ed.clone(), edited: ed.clone() });
                    Fate::Added
                }
                None => Fate::Left(summary(&problems)),
            }
        } else {
            Fate::Left("not a scene (a mapping)".into())
        };
        out.push((id, fate));
    }
    out
}

pub struct SceneSystem {
    runewatt: Runewatt,
    router: Arc<EntityServiceRouter>,
    store: Option<Store>,
    /// The stored scenes couldn't be read (a disk or permissions error): none are set up, and
    /// nothing is saved over the file.
    unreadable: bool,
    records: Mutex<BTreeMap<String, Record>>,
    /// Every scene set up, stored or made by `scene.create`, by id.
    scenes: Mutex<BTreeMap<String, Scene>>,
    /// When each was last turned on (its state).
    last: Mutex<BTreeMap<String, String>>,
    me: Weak<SceneSystem>,
    /// Recently deleted scenes (`trash`).
    trash: trash::SceneTrash,
}

impl SceneSystem {
    pub fn start(runewatt: &Runewatt, router: &Arc<EntityServiceRouter>, config_dir: Option<&FsPath>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let mut unreadable = false;
        let stored: Stored = match store.as_ref().map(Store::load::<Stored>) {
            Some(Ok(Some(s))) => s,
            Some(Err(e)) => {
                // Damaged beyond repair: a copy was kept aside, so saving over it loses nothing.
                unreadable = matches!(e, runewatt_core::storage::StorageError::Io { .. });
                tracing::error!("scenes not loaded: {e}");
                Stored::default()
            }
            _ => Stored::default(),
        };
        let sys = Arc::new_cyclic(|me| Self {
            runewatt: runewatt.clone(),
            router: router.clone(),
            store,
            unreadable,
            records: Mutex::new(BTreeMap::new()),
            scenes: Mutex::new(BTreeMap::new()),
            last: Mutex::new(BTreeMap::new()),
            me: me.clone(),
            trash: crate::trash::Trash::open(config_dir, "scenes"),
        });
        for (id, rec) in stored.scenes {
            sys.install(&id, &rec);
            sys.records.lock().insert(id, rec);
        }
        sys.register_services();
        if !sys.scenes.lock().is_empty() {
            runewatt.add_component("scene");
        }
        sys.purge_trash();
        crate::trash::purge_hourly(Arc::downgrade(&sys), Self::purge_trash);
        sys
    }

    /// Put a stored scene up: its entity, and `scene.turn_on` routed here.
    fn install(&self, id: &str, rec: &Record) {
        match check(&self.runewatt, &rec.config).ready {
            Some((_, scene, _)) => self.put_up(id, scene),
            None => tracing::warn!(scene = id, "skipping a stored scene this version can't use"),
        }
    }

    fn put_up(&self, id: &str, scene: Scene) {
        let Ok(eid) = EntityId::new(format!("scene.{id}")) else { return };
        self.scenes.lock().insert(id.to_owned(), scene);
        let weak = self.me.clone();
        self.router.claim(
            eid,
            OWNER,
            Arc::new(move |call: ServiceCall| {
                let weak = weak.clone();
                Box::pin(async move {
                    let sys = weak.upgrade().ok_or_else(|| ServiceError::Failed("scenes are shutting down".into()))?;
                    sys.turn_on(call).await
                })
            }),
        );
        self.publish(id);
    }

    /// Add Home Assistant's scenes while running (the web app's import), as `import_ha` does
    /// with the server stopped; with `write` false, only say what would come.
    pub(crate) fn import_ha_live(
        &self,
        check_with: &Runewatt,
        items: Vec<(String, Value)>,
        write: bool,
    ) -> anyhow::Result<Vec<(String, crate::ha_import::Fate)>> {
        let mut recs = self.records.lock();
        let mut next = recs.clone();
        let out = plan_import(check_with, &mut next, items);
        let added: Vec<&String> =
            out.iter().filter(|(_, f)| matches!(f, crate::ha_import::Fate::Added)).map(|(id, _)| id).collect();
        if !write || added.is_empty() {
            return Ok(out);
        }
        self.persist(&next).map_err(|e| anyhow::anyhow!("saving the scenes: {}", e.message))?;
        *recs = next.clone();
        drop(recs);
        for id in added {
            if let Some(rec) = next.get(id) {
                self.take_down(id);
                self.install(id, rec);
            }
        }
        self.runewatt.add_component("scene");
        Ok(out)
    }

    fn take_down(&self, id: &str) {
        self.scenes.lock().remove(id);
        self.last.lock().remove(id);
        if let Ok(eid) = EntityId::new(format!("scene.{id}")) {
            if self.router.owner_of(&eid).as_deref() == Some(OWNER) {
                self.router.release(&eid);
            }
            self.runewatt.states.remove(&eid, None);
        }
    }

    fn publish(&self, id: &str) {
        let Some(scene) = self.scenes.lock().get(id).cloned() else { return };
        let Ok(eid) = EntityId::new(format!("scene.{id}")) else { return };
        let mut a = Map::new();
        a.insert("friendly_name".into(), json!(scene.name));
        if let Some(i) = &scene.icon {
            a.insert("icon".into(), json!(i));
        }
        a.insert("entity_id".into(), json!(scene.entities.iter().map(|(e, _)| e).collect::<Vec<_>>()));
        if !scene.dynamic {
            a.insert("id".into(), json!(id));
        }
        let state = self.last.lock().get(id).cloned().unwrap_or_else(|| "unknown".into());
        if let Err(e) = self.runewatt.states.set(eid, state, a, SetStateOptions::default()) {
            tracing::warn!(scene = id, "couldn't set the scene's state: {e}");
        }
    }

    /// `scene.turn_on` for the scenes here.
    async fn turn_on(&self, call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        let transition = call.data.get("transition").filter(|v| v.is_number()).cloned();
        let mut failed = Vec::new();
        for e in call.targets() {
            let Some(id) = e.as_str().strip_prefix("scene.") else { continue };
            let Some(scene) = self.scenes.lock().get(id).cloned() else { continue };
            if let Err(e) = self.apply(&scene.entities, transition.as_ref(), &call.context).await {
                failed.push(e.to_string());
            }
            self.last
                .lock()
                .insert(id.to_owned(), chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
            self.publish(id);
        }
        if failed.is_empty() { Ok(None) } else { Err(ServiceError::Failed(failed.join("; "))) }
    }

    /// Bring each entity to its state, all at once; entities already there are left alone. Fails
    /// (after trying every entity) if any couldn't be set.
    async fn apply(
        &self,
        entities: &[(String, Target)],
        transition: Option<&Value>,
        ctx: &Context,
    ) -> Result<(), ServiceError> {
        let runs = entities.iter().map(|(eid, t)| async move {
            let domain = eid.split_once('.').map_or("", |(d, _)| d);
            match self.runewatt.states.get_str(eid) {
                None => {
                    tracing::info!(entity = %eid, "not in the house; skipped");
                    return Ok(());
                }
                Some(s) if reproduce::matches(eid, &s.state, &s.attributes, t) => return Ok(()),
                Some(_) => {}
            }
            let calls = reproduce::calls(eid, t).map_err(|e| format!("{eid}: {e}"))?;
            for (svc, mut data) in calls {
                if let Some(tr) = transition.filter(|_| domain == "light") {
                    data.insert("transition".into(), tr.clone());
                }
                data.insert("entity_id".into(), json!(eid));
                self.runewatt
                    .services
                    .call(domain, svc, data, None, ctx.clone(), false)
                    .await
                    .map_err(|e| format!("{eid}: {domain}.{svc}: {e}"))?;
            }
            Ok::<(), String>(())
        });
        let failed: Vec<String> = join_all(runs).await.into_iter().filter_map(Result::err).collect();
        if failed.is_empty() {
            Ok(())
        } else {
            tracing::warn!("a scene couldn't set everything: {}", failed.join("; "));
            Err(ServiceError::Failed(format!("couldn't set {}", failed.join("; "))))
        }
    }

    fn persist(&self, records: &BTreeMap<String, Record>) -> Result<(), ApiError> {
        if self.unreadable {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "unknown_error",
                "the stored scenes couldn't be read when Runewatt started, so nothing is saved over them; see the log, then restart",
            ));
        }
        if let Some(s) = &self.store {
            s.save(&Stored { scenes: records.clone() })
                .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "unknown_error", e.to_string()))?;
        }
        Ok(())
    }

    fn checked(&self, doc: &Value) -> Result<Checked, ApiError> {
        if serde_json::to_vec(doc).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_DOC_BYTES {
            return Err(ApiError::bad(format!("scenes are limited to {} KiB", MAX_DOC_BYTES / 1024)));
        }
        Ok(check(&self.runewatt, doc))
    }

    /// Whether `p` may see this scene: it can read every entity in it.
    fn visible(&self, p: &Principal, rec: &Record) -> bool {
        rec.config["entities"].as_object().is_none_or(|m| m.keys().all(|e| p.scopes.can_read_entity(e)))
    }

    fn view(&self, id: &str, rec: &Record) -> SceneSummary {
        SceneSummary {
            id: id.to_owned(),
            entity_id: format!("scene.{id}"),
            config: rec.config.clone(),
            last_activated: self.last.lock().get(id).cloned(),
            scopes: rec.scopes.clone(),
            created: rec.created.clone(),
            edited: rec.edited.clone(),
        }
    }

    pub fn list(&self, p: &Principal) -> Value {
        let recs = self.records.lock().clone();
        reply(recs.iter().filter(|(_, r)| self.visible(p, r)).map(|(id, r)| self.view(id, r)).collect::<Vec<_>>())
    }

    pub fn get(&self, p: &Principal, id: &str) -> ApiResult {
        let rec = self.records.lock().get(id).cloned().filter(|r| self.visible(p, r)).ok_or_else(|| not_found(id))?;
        Ok(reply(self.view(id, &rec)))
    }

    pub fn validate(&self, doc: &Value) -> ApiResult {
        let c = self.checked(doc)?;
        Ok(reply(DocValidateResult {
            valid: c.ready.is_some(),
            problems: c.problems,
            scopes: c.ready.map(|(_, _, s)| s),
        }))
    }

    /// Create or replace a scene. One with errors, or needing scopes `p` doesn't hold, isn't
    /// saved.
    pub fn save(&self, p: &Principal, id: &str, doc: &Value) -> ApiResult {
        if !valid_id(id) {
            return Err(ApiError::bad("a scene id is lowercase letters, digits and _ (up to 64), e.g. movie_time"));
        }
        if SHARED_SERVICES.contains(&id) {
            return Err(ApiError::bad(format!("{id} is one of the scene.* services; pick another id")));
        }
        if !p.scopes.satisfies(Need::AutomationsWrite) {
            return Err(ApiError::forbidden("saving a scene needs automations:write"));
        }
        if doc.get("id").is_some_and(|v| v.as_str() != Some(id)) {
            return Err(ApiError::bad("the id in the body doesn't match the id in the path"));
        }
        let c = self.checked(doc)?;
        let Some((config, scene, scopes)) = c.ready else {
            let n = c.problems.iter().filter(|p| p.severity == Severity::Error).count();
            return Err(ApiError {
                problems: c.problems,
                ..ApiError::bad(format!("the scene has {n} problem{} to fix", if n == 1 { "" } else { "s" }))
            });
        };
        let needed = crate::automations::scope_set(&scopes);
        p.scopes.covers_all(&needed).map_err(|missing| {
            ApiError::forbidden(format!(
                "this scene needs {missing}, which this token doesn't have (a scene can only set what whoever saves it can)"
            ))
        })?;
        let mut recs = self.records.lock();
        if let Some(old) = recs.get(id)
            && !self.visible(p, old)
        {
            return Err(ApiError::forbidden(format!("{id} sets devices this token can't see")));
        }
        if !recs.contains_key(id) && recs.len() >= MAX_SCENES {
            return Err(ApiError::conflict(format!("at most {MAX_SCENES} scenes")));
        }
        let mine = self.scenes.lock().get(id).is_some_and(|s| s.dynamic);
        if !recs.contains_key(id) && !mine && self.runewatt.states.get_str(&format!("scene.{id}")).is_some() {
            return Err(ApiError::conflict(format!("scene.{id} already exists")));
        }
        if !recs.contains_key(id) {
            self.replace_trashed(id)?;
        }
        let ed = Editor::of(p);
        let rec = Record {
            config,
            scopes,
            created: recs.get(id).map_or_else(|| ed.clone(), |r| r.created.clone()),
            edited: ed,
        };
        let mut next = recs.clone();
        next.insert(id.to_owned(), rec.clone());
        self.persist(&next)?;
        *recs = next;
        drop(recs);
        let last = self.last.lock().get(id).cloned();
        self.take_down(id);
        if let Some(l) = last {
            self.last.lock().insert(id.to_owned(), l);
        }
        self.put_up(id, scene);
        self.runewatt.add_component("scene");
        Ok(reply(DocSaveResult { id: id.to_owned(), saved: true, scopes: rec.scopes, problems: c.problems }))
    }

    /// These entities as they are now, written as a scene's `entities` (for "use the current
    /// states"). Entities `p` can't read are refused; ones that don't exist are left out.
    pub fn capture(&self, p: &Principal, ids: &[String]) -> ApiResult {
        if ids.len() > MAX_ENTITIES {
            return Err(ApiError::bad(format!("at most {MAX_ENTITIES} entities")));
        }
        let mut out = Map::new();
        for e in ids {
            if !p.scopes.can_read_entity(e) {
                return Err(ApiError::forbidden(format!("this token can't read {e}")));
            }
            if let Some(s) = self.runewatt.states.get_str(e) {
                out.insert(e.clone(), reproduce::capture(e, &s.state, &s.attributes));
            }
        }
        Ok(reply(SceneCapture { entities: Value::Object(out) }))
    }

    fn register_services(self: &Arc<Self>) {
        let desc = |name: &str, description: &str, fields: Value, target: Option<Value>| ServiceDescription {
            name: Some(name.into()),
            description: Some(description.into()),
            fields: fields.as_object().cloned().unwrap_or_default(),
            target,
            ..Default::default()
        };
        let services = [
            (
                "apply",
                desc(
                    "Apply",
                    "Set entities to the states given, without making a scene.",
                    json!({
                        "entities": {"required": true, "selector": {"object": {}}, "description": "Entity ids and their states, as in a scene"},
                        "transition": {"selector": {"number": {"min": 0, "max": 300, "unit_of_measurement": "seconds"}}},
                    }),
                    None,
                ),
            ),
            (
                "create",
                desc(
                    "Create",
                    "Make a scene until the next restart, from states given or entities as they are now.",
                    json!({
                        "scene_id": {"required": true, "selector": {"text": {}}, "description": "Its id: the scene is scene.<scene_id>"},
                        "entities": {"selector": {"object": {}}, "description": "Entity ids and their states"},
                        "snapshot_entities": {"selector": {"entity": {"multiple": true}}, "description": "Entities to capture as they are now"},
                    }),
                    None,
                ),
            ),
            (
                "delete",
                desc(
                    "Delete",
                    "Remove a scene made with scene.create.",
                    json!({}),
                    Some(json!({"entity": [{"domain": ["scene"]}]})),
                ),
            ),
            ("reload", desc("Reload", "Load the scenes from storage again.", json!({}), None)),
        ];
        for (svc, d) in services {
            let weak: Weak<Self> = Arc::downgrade(self);
            let r = self.runewatt.services.register_fn("scene", svc, d, move |call: ServiceCall| {
                let weak = weak.clone();
                async move {
                    let sys = weak.upgrade().ok_or_else(|| ServiceError::Failed("scenes are shutting down".into()))?;
                    sys.service(call).await
                }
            });
            if let Err(e) = r {
                tracing::error!("registering scene.{svc}: {e}");
            }
        }
    }

    /// States from a call's `entities`, checked.
    fn call_entities(&self, v: Option<&Value>) -> Result<Vec<(String, Target)>, ServiceError> {
        let mut problems = Vec::new();
        let list = check_entities(&self.runewatt, v, &mut problems);
        match problems.iter().find(|p| p.severity == Severity::Error) {
            Some(p) => Err(ServiceError::Validation(format!("{}: {}", p.path, p.message))),
            None => Ok(list),
        }
    }

    async fn service(&self, call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        match call.service.as_str() {
            "apply" => {
                let entities = self.call_entities(call.data.get("entities"))?;
                let transition = call.data.get("transition").filter(|v| v.is_number());
                self.apply(&entities, transition, &call.context).await?;
            }
            "create" => {
                let id = call.data.get("scene_id").and_then(Value::as_str).unwrap_or_default();
                if !valid_id(id) || SHARED_SERVICES.contains(&id) {
                    return Err(ServiceError::Validation(
                        "scene_id is lowercase letters, digits and _ (up to 64), e.g. before_movie".into(),
                    ));
                }
                if self.records.lock().contains_key(id) {
                    return Err(ServiceError::Validation(format!(
                        "scene.{id} is a saved scene; scene.create can't replace it"
                    )));
                }
                let ours = self.scenes.lock().contains_key(id);
                if !ours && self.runewatt.states.get_str(&format!("scene.{id}")).is_some() {
                    return Err(ServiceError::Validation(format!("scene.{id} already exists")));
                }
                let mut entities: BTreeMap<String, Target> = BTreeMap::new();
                if call.data.get("entities").is_some_and(|v| !v.is_null()) {
                    entities.extend(self.call_entities(call.data.get("entities"))?);
                }
                for e in runewatt_automation::model::strings(call.data.get("snapshot_entities")) {
                    let s = self
                        .runewatt
                        .states
                        .get_str(&e)
                        .ok_or_else(|| ServiceError::Validation(format!("{e} doesn't exist")))?;
                    let captured = reproduce::capture(&e, &s.state, &s.attributes);
                    let t = reproduce::parse_target(&captured)
                        .and_then(|t| reproduce::calls(&e, &t).map(|_| t))
                        .map_err(|why| ServiceError::Validation(format!("{e}: {why}")))?;
                    entities.insert(e, t);
                }
                if entities.is_empty() {
                    return Err(ServiceError::Validation("give entities or snapshot_entities".into()));
                }
                if entities.len() > MAX_ENTITIES {
                    return Err(ServiceError::Validation(format!("at most {MAX_ENTITIES} entities in a scene")));
                }
                let scene = Scene {
                    name: id.replace('_', " "),
                    icon: None,
                    entities: entities.into_iter().collect(),
                    dynamic: true,
                };
                if ours {
                    self.scenes.lock().insert(id.to_owned(), scene);
                    self.publish(id);
                } else {
                    self.put_up(id, scene);
                }
            }
            "delete" => {
                for e in call.targets() {
                    let Some(id) = e.as_str().strip_prefix("scene.") else { continue };
                    match self.scenes.lock().get(id).map(|s| s.dynamic) {
                        Some(true) => {}
                        Some(false) => {
                            return Err(ServiceError::Validation(format!(
                                "{e} is a saved scene; delete it where it was made"
                            )));
                        }
                        None => return Err(ServiceError::Validation(format!("{e} wasn't made by scene.create"))),
                    }
                    self.take_down(id);
                }
            }
            "reload" => {
                let recs = self.records.lock().clone();
                for (id, rec) in &recs {
                    let last = self.last.lock().get(id).cloned();
                    self.take_down(id);
                    if let Some(l) = last {
                        self.last.lock().insert(id.clone(), l);
                    }
                    self.install(id, rec);
                }
            }
            _ => {}
        }
        Ok(None)
    }
}

// ---------------------------------------------------------------- REST

fn scene_schema() -> Value {
    json!({"type": "object", "description": "A scene in Home Assistant's syntax: {name, icon, entities: {entity_id: state or {state, attributes...}}}. See docs/scenes.md.",
    "required": ["name", "entities"],
    "properties": {
        "name": {"type": "string"}, "icon": {"type": "string"},
        "entities": {"type": "object", "additionalProperties": true}, "metadata": OBJ()
    }})
}

pub fn routes(sys: Arc<SceneSystem>) -> Vec<RouteSpec> {
    use axum::routing::{delete, get, post, put};
    let tag = "scenes";
    let id_param = "The scene's id (lowercase letters, digits and _)";
    let mut v = Vec::new();
    {
        let s = sys.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/scenes",
                "list_scenes",
                tag,
                Need::AutomationsRead,
                "List scenes (those whose entities this token can read)",
                move || {
                    let s = s.clone();
                    get(move |Authed(p): Authed| {
                        let s = s.clone();
                        async move { axum::Json(s.list(&p)) }
                    })
                },
            )
            .response(json!({"type": "array", "items": OBJ()})),
        );
    }
    {
        let s = sys.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/scenes/{id}",
                "get_scene",
                tag,
                Need::AutomationsRead,
                "One scene: its config, when it was last turned on, its permissions and who edited it",
                move || {
                    let s = s.clone();
                    get(move |Authed(p): Authed, Path(id): Path<String>| {
                        let s = s.clone();
                        async move { respond(s.get(&p, &id)) }
                    })
                },
            )
            .path_param("id", id_param)
            .response(OBJ()),
        );
    }
    {
        let s = sys.clone();
        v.push(
            RouteSpec::new(
                axum::http::Method::PUT,
                "/api/runewatt/scenes/{id}",
                "save_scene",
                tag,
                Need::AutomationsWrite,
                "Create or replace a scene (checked first: one with problems isn't saved)",
                move || {
                    let s = s.clone();
                    put(move |Authed(p): Authed, Path(id): Path<String>, b: Bytes| {
                        let s = s.clone();
                        async move { respond(body_json(&b).and_then(|doc| s.save(&p, &id, &doc))) }
                    })
                },
            )
            .path_param("id", id_param)
            .body(scene_schema())
            .response(OBJ()),
        );
    }
    {
        let s = sys.clone();
        v.push(
            RouteSpec::delete(
                "/api/runewatt/scenes/{id}",
                "delete_scene",
                tag,
                Need::AutomationsWrite,
                "Delete a scene",
                move || {
                    let s = s.clone();
                    delete(move |Authed(p): Authed, Path(id): Path<String>| {
                        let s = s.clone();
                        async move { respond(s.delete(&p, &id)) }
                    })
                },
            )
            .path_param("id", id_param)
            .response(OBJ()),
        );
    }
    {
        let s = sys.clone();
        v.push(
            RouteSpec::post(
                "/api/runewatt/scenes/validate",
                "validate_scene",
                tag,
                Need::AutomationsRead,
                "Check a scene without saving it: every problem with its JSON pointer, and the permissions it would need",
                move || {
                    let s = s.clone();
                    post(move |Authed(_p): Authed, b: Bytes| {
                        let s = s.clone();
                        async move { respond(body_json(&b).and_then(|doc| s.validate(&doc))) }
                    })
                },
            )
            .body(scene_schema())
            .response(OBJ()),
        );
    }
    v.extend(trash::routes(sys.clone()));
    {
        let s = sys;
        v.push(
            RouteSpec::post(
                "/api/runewatt/scenes/capture",
                "capture_scene",
                tag,
                Need::StatesRead,
                "These entities as they are now, written as a scene's entities",
                move || {
                    let s = s.clone();
                    post(move |Authed(p): Authed, b: Bytes| {
                        let s = s.clone();
                        async move {
                            respond(body_json(&b).and_then(|v| s.capture(&p, &runewatt_automation::model::strings(v.get("entity_ids")))))
                        }
                    })
                },
            )
            .body(json!({"type": "object", "required": ["entity_ids"], "properties": {"entity_ids": {"type": "array", "items": {"type": "string"}}}}))
            .response(OBJ()),
        );
    }
    v
}

// ---------------------------------------------------------------- WebSocket

pub struct ScenesExt(pub Arc<SceneSystem>);

impl WsExtension for ScenesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let id = |extra: Value| {
            let mut props = json!({"scene_id": {"type": "string"}});
            if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
                p.extend(e.clone());
            }
            json!({"type": "object", "required": ["scene_id"], "properties": props})
        };
        vec![
            WsCommandSpec::new(
                "runewatt/scenes/list",
                Need::AutomationsRead,
                "List scenes (those whose entities this token can read)",
            ),
            WsCommandSpec::new("runewatt/scenes/get", Need::AutomationsRead, "One scene with its config and permissions")
                .params(id(json!({}))),
            WsCommandSpec::new(
                "runewatt/scenes/save",
                Need::AutomationsWrite,
                "Create or replace a scene (one with problems isn't saved)",
            )
            .params(id(json!({"scene": scene_schema()}))),
            WsCommandSpec::new(
                "runewatt/scenes/delete",
                Need::AutomationsWrite,
                "Delete a scene; it is kept as recently deleted for 30 days",
            )
            .params(id(json!({}))),
            WsCommandSpec::new("runewatt/scenes/trash", Need::AutomationsRead, "Scenes deleted in the last 30 days"),
            WsCommandSpec::new("runewatt/scenes/restore", Need::AutomationsWrite, "Put a deleted scene back")
                .params(id(json!({}))),
            WsCommandSpec::new("runewatt/scenes/purge", Need::AutomationsWrite, "Drop a deleted scene for good")
                .params(id(json!({}))),
            WsCommandSpec::new("runewatt/scenes/validate", Need::AutomationsRead, "Check a scene without saving it")
                .params(json!({"type": "object", "required": ["scene"], "properties": {"scene": scene_schema()}})),
            WsCommandSpec::new(
                "runewatt/scenes/capture",
                Need::StatesRead,
                "These entities as they are now, written as a scene's entities",
            )
            .params(json!({"type": "object", "required": ["entity_ids"], "properties": {"entity_ids": {"type": "array", "items": {"type": "string"}}}})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let s = self.0.clone();
        let ty = ty.strip_prefix("runewatt/scenes/")?.to_owned();
        Some(Box::pin(async move {
            let p = &req.principal;
            let id = || req.str("scene_id").map(str::to_owned).ok_or_else(|| ApiError::bad("scene_id is required"));
            let r = match ty.as_str() {
                "list" => Ok(s.list(p)),
                "get" => id().and_then(|id| s.get(p, &id)),
                "save" => id().and_then(|id| s.save(p, &id, req.msg.get("scene").unwrap_or(&Value::Null))),
                "delete" => id().and_then(|id| s.delete(p, &id)),
                "trash" => Ok(s.trash_list(p)),
                "restore" => id().and_then(|id| s.restore(p, &id)),
                "purge" => id().and_then(|id| s.purge(p, &id)),
                "validate" => s.validate(req.msg.get("scene").unwrap_or(&Value::Null)),
                "capture" => s.capture(p, &runewatt_automation::model::strings(req.msg.get("entity_ids"))),
                _ => Err(ApiError::bad("unknown command")),
            };
            r.map_err(ApiError::into_ws)
        }))
    }
}
