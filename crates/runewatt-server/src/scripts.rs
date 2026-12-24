//! Scripts: named sequences of actions, in Home Assistant's syntax (`alias`, `icon`, `mode`,
//! `fields`, `variables`, `sequence`), run by calling `script.<id>` (which waits for the
//! script to finish) or `script.turn_on` (which doesn't). `script.<id>` is on while it runs.
//!
//! They run on their own instance of the automation engine, so modes, variables, templates,
//! traces and loop protection work as for automations. Permissions work as for automations
//! too: each script runs with the least scopes its actions need, whoever saves it must hold
//! them, and every call a run makes is checked against them again. Managing scripts takes the
//! automation scopes (`automations:read`, `automations:write`); running one takes permission
//! to call its service.

use crate::automations::replies::{DocSaveResult, DocValidateResult, ScriptSummary, reply};
use crate::automations::{ApiError, ApiResult, Editor, OBJ, body_json, derive_scopes, has_errors, respond, scope_set};
use axum::body::Bytes;
use axum::extract::Path;
use axum::http::StatusCode;
use parking_lot::{Mutex, RwLock};
use runewatt_api::activity::{ActivityLog, Actor};
use runewatt_api::auth::Principal;
use runewatt_api::ext::{WsCommandSpec, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::{Need, ScopeSet};
use runewatt_api::{Authed, rest::check_service_call};
use runewatt_automation::{
    Automation, Engine, EngineError, Hooks, Outcome, Problem, parse_script, requirements, validate,
};
use runewatt_core::storage::Store;
use runewatt_core::{Context, Runewatt, ServiceCall, ServiceDescription, ServiceError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::Path as FsPath;
use std::sync::{Arc, Weak};

mod trash;

const STORE_KEY: &str = "runewatt.scripts";
pub const MAX_SCRIPTS: usize = 500;
/// Largest script document accepted (bytes of JSON).
const MAX_DOC_BYTES: usize = 128 * 1024;
/// The `script.*` services every script shares; a script can't take one of these ids.
const SHARED_SERVICES: &[&str] = &["turn_on", "turn_off", "toggle", "reload"];

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    /// The script, normalized.
    config: Value,
    /// The scopes it runs with (checked against whoever saved it).
    scopes: Vec<String>,
    created: Editor,
    /// Who saved this version (runs are attributed to them).
    edited: Editor,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    scripts: BTreeMap<String, Record>,
}

/// What a run is allowed and who it is (for the activity log).
struct Grant {
    scopes: ScopeSet,
    saved_by: (String, String),
}

type Grants = Arc<RwLock<HashMap<String, Grant>>>;

struct ScriptHooks {
    runewatt: Runewatt,
    activity: Arc<ActivityLog>,
    grants: Grants,
}

impl Hooks for ScriptHooks {
    fn check_call(&self, id: &str, domain: &str, service: &str, data: &Map<String, Value>) -> Result<(), String> {
        let g = self.grants.read();
        let grant = g.get(id).ok_or("unknown script")?;
        check_service_call(&self.runewatt, &grant.scopes, domain, service, data, None).map_err(|_| {
            format!(
                "{domain}.{service} on these targets isn't covered by this script's permissions ({})",
                grant.scopes.to_strings().join(", ")
            )
        })
    }

    fn check_fire(&self, id: &str, event_type: &str) -> Result<(), String> {
        let g = self.grants.read();
        let grant = g.get(id).ok_or("unknown script")?;
        if grant.scopes.can_fire(event_type) { Ok(()) } else { Err("not covered by this script's permissions".into()) }
    }

    fn can_read(&self, id: &str, entity_id: &str) -> bool {
        self.grants.read().get(id).is_some_and(|g| g.scopes.can_read_entity(entity_id))
    }

    fn sees_registry(&self, id: &str) -> bool {
        self.grants.read().get(id).is_some_and(|g| g.scopes.reads_registry() || g.scopes.reads_all_entities())
    }

    fn run_context(&self, a: &Automation, parent: Option<&Context>) -> Context {
        let ctx = Context { parent_id: parent.map(|p| p.id.clone()), ..Context::new() };
        let (uid, uname) = self.grants.read().get(&a.id).map(|g| g.saved_by.clone()).unwrap_or_default();
        self.activity.register(&ctx, Actor::script(&a.id, &a.alias, &uid, &uname));
        ctx
    }
}

/// A script document checked for saving.
struct Checked {
    problems: Vec<Problem>,
    ready: Option<(Automation, ScopeSet)>,
}

pub struct ScriptSystem {
    runewatt: Runewatt,
    engine: Arc<Engine>,
    store: Option<Store>,
    /// The stored scripts couldn't be read (a disk or permissions error): none are set up,
    /// and nothing is saved over the file.
    unreadable: bool,
    records: Mutex<BTreeMap<String, Record>>,
    grants: Grants,
    me: Weak<ScriptSystem>,
    /// Recently deleted scripts (`trash`).
    trash: trash::ScriptTrash,
}

fn not_found(id: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", format!("no script {id}"))
}

/// Problem paths from the engine's checks point at `/actions`; a script's actions are its
/// `/sequence`.
/// Parse and check a script document (any size).
fn check_doc(runewatt: &Runewatt, doc: &Value) -> Checked {
    let (auto, mut problems) = parse_script(doc);
    let Some(auto) = auto else { return Checked { problems, ready: None } };
    problems.extend(script_paths(validate::check(runewatt, &auto)));
    let scopes =
        derive_scopes(&validate::requirements_for(runewatt, &auto)).map_err(|p| problems.extend(script_paths(p))).ok();
    let ready = if has_errors(&problems) { None } else { scopes.map(|s| (auto, s)) };
    Checked { problems, ready }
}

/// A script document ready to run, with the scopes it needs, or its problems.
pub(crate) fn checked(runewatt: &Runewatt, doc: &Value) -> Result<(Automation, ScopeSet), Vec<Problem>> {
    let c = check_doc(runewatt, doc);
    c.ready.ok_or(c.problems)
}

/// Add Home Assistant's scripts to the ones stored in `config_dir` (`runewatt import-ha`, with
/// the server stopped), each with the least it needs to run. One with problems, or whose id is
/// already here, is left out. With `write` false nothing is saved (a preview).
pub(crate) fn import_ha(
    runewatt: &Runewatt,
    config_dir: &FsPath,
    items: Vec<(String, Value)>,
    write: bool,
) -> anyhow::Result<Vec<(String, crate::ha_import::Fate)>> {
    let store = Store::new(Some(config_dir), STORE_KEY, 1, 1).ok_or_else(|| anyhow::anyhow!("no storage"))?;
    let mut stored: Stored =
        store.load().map_err(|e| anyhow::anyhow!("reading the scripts already here: {e}"))?.unwrap_or_default();
    let out = plan_import(runewatt, &mut stored.scripts, items);
    if write && out.iter().any(|(_, f)| matches!(f, crate::ha_import::Fate::Added)) {
        store.save(&stored).map_err(|e| anyhow::anyhow!("saving the scripts: {e}"))?;
    }
    Ok(out)
}

/// Check each of Home Assistant's scripts and add the ones that pass to `stored`.
fn plan_import(
    runewatt: &Runewatt,
    stored: &mut BTreeMap<String, Record>,
    items: Vec<(String, Value)>,
) -> Vec<(String, crate::ha_import::Fate)> {
    use crate::ha_import::{Fate, summary};
    let ed = Editor::imported();
    let mut out = Vec::new();
    for (id, mut doc) in items {
        let fate = if !runewatt_automation::valid_id(&id) {
            Fate::Left("its id isn't lowercase letters, digits and _".into())
        } else if SHARED_SERVICES.contains(&id.as_str()) {
            Fate::Left(format!("{id} is one of the script.* services"))
        } else if stored.contains_key(&id) {
            Fate::Left("already here".into())
        } else if stored.len() >= MAX_SCRIPTS {
            Fate::Left(format!("at most {MAX_SCRIPTS} scripts"))
        } else if serde_json::to_vec(&doc).map_or(usize::MAX, |b| b.len()) > MAX_DOC_BYTES {
            Fate::Left(format!("larger than {} KiB", MAX_DOC_BYTES / 1024))
        } else if let Some(m) = doc.as_object_mut() {
            m.insert("id".into(), json!(id));
            let c = check_doc(runewatt, &doc);
            match c.ready {
                Some((auto, scopes)) => {
                    let rec = Record {
                        config: auto.source,
                        scopes: scopes.to_strings(),
                        created: ed.clone(),
                        edited: ed.clone(),
                    };
                    stored.insert(id.clone(), rec);
                    Fate::Added
                }
                None => Fate::Left(summary(&c.problems)),
            }
        } else {
            Fate::Left("not a script (a mapping)".into())
        };
        out.push((id, fate));
    }
    out
}

fn script_paths(problems: Vec<Problem>) -> Vec<Problem> {
    problems
        .into_iter()
        .map(|mut p| {
            if let Some(rest) = p.path.strip_prefix("/actions") {
                p.path = format!("/sequence{rest}");
            }
            p
        })
        .collect()
}

impl ScriptSystem {
    pub fn start(runewatt: &Runewatt, activity: Arc<ActivityLog>, config_dir: Option<&FsPath>) -> Arc<Self> {
        let grants: Grants = Arc::default();
        let hooks = Arc::new(ScriptHooks { runewatt: runewatt.clone(), activity, grants: grants.clone() });
        let engine = Engine::new_scripts(runewatt.clone(), hooks);
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let mut unreadable = false;
        let stored: Stored = match store.as_ref().map(Store::load::<Stored>) {
            Some(Ok(Some(s))) => s,
            Some(Err(e)) => {
                // Damaged beyond repair: a copy was kept aside, so saving over it loses nothing.
                unreadable = matches!(e, runewatt_core::storage::StorageError::Io { .. });
                tracing::error!("scripts not loaded: {e}");
                Stored::default()
            }
            _ => Stored::default(),
        };
        let sys = Arc::new_cyclic(|me| Self {
            runewatt: runewatt.clone(),
            engine: engine.clone(),
            store,
            unreadable,
            records: Mutex::new(BTreeMap::new()),
            grants,
            me: me.clone(),
            trash: crate::trash::Trash::open(config_dir, "scripts"),
        });
        for (id, rec) in stored.scripts {
            sys.install(&id, &rec);
            sys.records.lock().insert(id, rec);
        }
        engine.start();
        sys.register_services();
        runewatt.add_component("script");
        sys.purge_trash();
        crate::trash::purge_hourly(Arc::downgrade(&sys), Self::purge_trash);
        sys
    }

    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    /// Put a stored script into the engine, and its `script.<id>` service in place.
    fn install(&self, id: &str, rec: &Record) {
        let (auto, problems) = parse_script(&rec.config);
        let Some(auto) = auto.filter(|_| !has_errors(&problems)) else {
            tracing::warn!(script = id, "skipping a stored script this version can't run: {problems:?}");
            return;
        };
        self.grants.write().insert(
            id.to_owned(),
            Grant {
                scopes: scope_set(&rec.scopes),
                saved_by: (rec.edited.user_id.clone(), rec.edited.user_name.clone()),
            },
        );
        let description = ServiceDescription {
            name: Some(if auto.alias.is_empty() { id.to_owned() } else { auto.alias.clone() }),
            description: Some(auto.description.clone()).filter(|d| !d.is_empty()),
            fields: rec.config.get("fields").and_then(Value::as_object).cloned().unwrap_or_default(),
            ..Default::default()
        };
        self.engine.set(auto, true);
        let weak = self.me.clone();
        let sid = id.to_owned();
        let r = self.runewatt.services.register_fn("script", id, description, move |call: ServiceCall| {
            let (weak, sid) = (weak.clone(), sid.clone());
            async move {
                let sys = weak.upgrade().ok_or_else(|| ServiceError::Failed("scripts are shutting down".into()))?;
                sys.run_and_wait(&sid, call.data.clone(), call.context.clone()).await
            }
        });
        if let Err(e) = r {
            tracing::error!("registering script.{id}: {e}");
        }
    }

    fn uninstall(&self, id: &str) {
        self.engine.remove(id);
        self.grants.write().remove(id);
        self.runewatt.services.remove("script", id);
    }

    /// `script.<id>`: run with the call's data as variables and wait for it to end.
    async fn run_and_wait(
        &self,
        id: &str,
        vars: Map<String, Value>,
        ctx: Context,
    ) -> Result<Option<Value>, ServiceError> {
        let run = match self.engine.run_with(id, vars, Some(ctx)) {
            Ok(run) => run,
            Err(EngineError::NotFound) => return Err(ServiceError::Validation(format!("no script {id}"))),
            Err(EngineError::Skipped(why)) => {
                tracing::info!(script = id, "not started: {why}");
                return Ok(None);
            }
            Err(EngineError::Refused(why)) => return Err(ServiceError::Failed(why)),
        };
        match self.engine.wait(id, &run).await {
            Some(t) if t.outcome == Outcome::Error => {
                Err(ServiceError::Failed(t.message.unwrap_or_else(|| format!("script.{id} failed"))))
            }
            _ => Ok(None),
        }
    }

    /// Add Home Assistant's scripts while running (the web app's import), as `import_ha` does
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
        self.persist(&next).map_err(|e| anyhow::anyhow!("saving the scripts: {}", e.message))?;
        *recs = next.clone();
        drop(recs);
        for id in added {
            if let Some(rec) = next.get(id) {
                self.uninstall(id);
                self.install(id, rec);
            }
        }
        Ok(out)
    }

    fn persist(&self, records: &BTreeMap<String, Record>) -> Result<(), ApiError> {
        if self.unreadable {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "unknown_error",
                "the stored scripts couldn't be read when Runewatt started, so nothing is saved over them; see the log, then restart",
            ));
        }
        if let Some(s) = &self.store {
            s.save(&Stored { scripts: records.clone() })
                .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "unknown_error", e.to_string()))?;
        }
        Ok(())
    }

    fn check(&self, doc: &Value) -> Result<Checked, ApiError> {
        if serde_json::to_vec(doc).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_DOC_BYTES {
            return Err(ApiError::bad(format!("scripts are limited to {} KiB", MAX_DOC_BYTES / 1024)));
        }
        Ok(check_doc(&self.runewatt, doc))
    }

    /// Whether `p` may see this script: it can read every entity the script uses.
    fn visible(&self, p: &Principal, id: &str) -> bool {
        self.engine.get(id).is_none_or(|a| requirements(&a).entities.iter().all(|e| p.scopes.can_read_entity(e)))
    }

    fn view(&self, id: &str, rec: &Record) -> ScriptSummary {
        let state = self.runewatt.states.get_str(&format!("script.{id}"));
        let last = state.as_ref().and_then(|s| s.attributes.get("last_triggered")).and_then(Value::as_str);
        ScriptSummary {
            id: id.to_owned(),
            entity_id: format!("script.{id}"),
            config: rec.config.clone(),
            running: self.engine.is_running(id),
            last_triggered: last.map(str::to_owned),
            scopes: rec.scopes.clone(),
            created: rec.created.clone(),
            edited: rec.edited.clone(),
        }
    }

    pub fn list(&self, p: &Principal) -> Value {
        let recs = self.records.lock().clone();
        reply(recs.iter().filter(|(id, _)| self.visible(p, id)).map(|(id, r)| self.view(id, r)).collect::<Vec<_>>())
    }

    pub fn get(&self, p: &Principal, id: &str) -> ApiResult {
        let rec = self.records.lock().get(id).cloned().filter(|_| self.visible(p, id)).ok_or_else(|| not_found(id))?;
        Ok(reply(self.view(id, &rec)))
    }

    pub fn validate(&self, doc: &Value) -> ApiResult {
        let c = self.check(doc)?;
        Ok(reply(DocValidateResult {
            valid: c.ready.is_some(),
            problems: c.problems,
            scopes: c.ready.map(|(_, s)| s.to_strings()),
        }))
    }

    /// Create or replace a script. One with errors, or needing scopes `p` doesn't hold, isn't
    /// saved.
    pub fn save(&self, p: &Principal, id: &str, doc: &Value) -> ApiResult {
        if !runewatt_automation::valid_id(id) {
            return Err(ApiError::bad("a script id is lowercase letters, digits and _ (up to 64), e.g. movie_time"));
        }
        if SHARED_SERVICES.contains(&id) {
            return Err(ApiError::bad(format!("{id} is one of the script.* services; pick another id")));
        }
        if !p.scopes.satisfies(Need::AutomationsWrite) {
            return Err(ApiError::forbidden("saving a script needs automations:write"));
        }
        let mut doc = doc.clone();
        let Some(m) = doc.as_object_mut() else {
            return Err(ApiError::bad("the body must be a script (a JSON object)"));
        };
        match m.get("id") {
            None => {
                m.insert("id".into(), json!(id));
            }
            Some(v) if v.as_str() == Some(id) => {}
            Some(_) => return Err(ApiError::bad("the id in the body doesn't match the id in the path")),
        }
        let c = self.check(&doc)?;
        let Some((auto, scopes)) = c.ready else {
            let n = c.problems.iter().filter(|p| p.severity == runewatt_automation::Severity::Error).count();
            return Err(ApiError {
                problems: c.problems,
                ..ApiError::bad(format!("the script has {n} problem{} to fix", if n == 1 { "" } else { "s" }))
            });
        };
        p.scopes.covers_all(&scopes).map_err(|missing| {
            ApiError::forbidden(format!(
                "this script needs {missing}, which this token doesn't have (a script can only use what whoever saves it can)"
            ))
        })?;
        if !self.visible(p, id) {
            return Err(ApiError::forbidden(format!("{id} uses devices this token can't see")));
        }
        let mut recs = self.records.lock();
        if !recs.contains_key(id) && recs.len() >= MAX_SCRIPTS {
            return Err(ApiError::conflict(format!("at most {MAX_SCRIPTS} scripts")));
        }
        if !recs.contains_key(id) && self.runewatt.states.get_str(&format!("script.{id}")).is_some() {
            return Err(ApiError::conflict(format!("script.{id} already exists")));
        }
        if !recs.contains_key(id) {
            self.replace_trashed(id)?;
        }
        let ed = Editor::of(p);
        let rec = Record {
            config: auto.source.clone(),
            scopes: scopes.to_strings(),
            created: recs.get(id).map_or_else(|| ed.clone(), |r| r.created.clone()),
            edited: ed,
        };
        let mut next = recs.clone();
        next.insert(id.to_owned(), rec.clone());
        self.persist(&next)?;
        *recs = next;
        drop(recs);
        self.uninstall(id);
        self.install(id, &rec);
        Ok(reply(DocSaveResult { id: id.to_owned(), saved: true, scopes: rec.scopes, problems: c.problems }))
    }

    pub fn traces(&self, p: &Principal, id: &str) -> ApiResult {
        if !self.records.lock().contains_key(id) || !self.visible(p, id) {
            return Err(not_found(id));
        }
        Ok(Value::Array(self.engine.traces(id).unwrap_or_default()))
    }

    pub fn trace(&self, p: &Principal, id: &str, run_id: &str) -> ApiResult {
        if !self.visible(p, id) {
            return Err(not_found(id));
        }
        let t = self.engine.trace(id, run_id).ok_or_else(|| not_found(&format!("{id} run {run_id}")))?;
        Ok(json!(t))
    }

    fn register_services(self: &Arc<Self>) {
        let target = json!({"entity": [{"domain": ["script"]}]});
        let desc = |name: &str, description: &str, fields: Value, target: Option<Value>| ServiceDescription {
            name: Some(name.into()),
            description: Some(description.into()),
            fields: fields.as_object().cloned().unwrap_or_default(),
            target,
            ..Default::default()
        };
        let services = [
            (
                "turn_on",
                desc(
                    "Turn on",
                    "Start scripts without waiting for them to finish.",
                    json!({"variables": {"required": false, "selector": {"object": {}}, "description": "Variables the scripts start with"}}),
                    Some(target.clone()),
                ),
            ),
            ("turn_off", desc("Turn off", "Stop running scripts.", json!({}), Some(target.clone()))),
            ("toggle", desc("Toggle", "Stop scripts that are running; start the others.", json!({}), Some(target))),
            ("reload", desc("Reload", "Load the scripts from storage again.", json!({}), None)),
        ];
        for (svc, d) in services {
            let weak: Weak<Self> = Arc::downgrade(self);
            let r = self.runewatt.services.register_fn("script", svc, d, move |call: ServiceCall| {
                let weak = weak.clone();
                async move {
                    let sys = weak.upgrade().ok_or_else(|| ServiceError::Failed("scripts are shutting down".into()))?;
                    sys.service(&call)
                }
            });
            if let Err(e) = r {
                tracing::error!("registering script.{svc}: {e}");
            }
        }
    }

    fn service(&self, call: &ServiceCall) -> Result<Option<Value>, ServiceError> {
        if call.service == "reload" {
            let recs = self.records.lock().clone();
            for (id, rec) in &recs {
                self.uninstall(id);
                self.install(id, rec);
            }
            return Ok(None);
        }
        let vars = call.data.get("variables").and_then(Value::as_object).cloned().unwrap_or_default();
        for e in call.targets() {
            let Some(id) = e.as_str().strip_prefix("script.") else { continue };
            let start = match call.service.as_str() {
                "turn_on" => true,
                "turn_off" => false,
                "toggle" => !self.engine.is_running(id),
                _ => continue,
            };
            if start {
                match self.engine.run_with(id, vars.clone(), Some(call.context.clone())) {
                    Ok(_) | Err(EngineError::Skipped(_)) => {}
                    Err(EngineError::NotFound) => return Err(ServiceError::Validation(format!("no script {id}"))),
                    Err(EngineError::Refused(why)) => return Err(ServiceError::Failed(why)),
                }
            } else {
                self.engine.stop(id, &format!("stopped by script.{}", call.service));
            }
        }
        Ok(None)
    }
}

// ---------------------------------------------------------------- REST

fn script_schema() -> Value {
    json!({"type": "object", "description": "A script in Home Assistant's syntax: {alias, description, icon, mode, max, fields, variables, sequence}. See docs/scripts.md.",
    "properties": {
        "alias": {"type": "string"}, "description": {"type": "string"}, "icon": {"type": "string"},
        "mode": {"type": "string", "enum": ["single", "restart", "queued", "parallel"]}, "max": {"type": "integer"},
        "fields": OBJ(), "variables": OBJ(), "sequence": {"type": "array", "items": OBJ()}
    }})
}

pub fn routes(sys: Arc<ScriptSystem>) -> Vec<RouteSpec> {
    use axum::routing::{delete, get, post, put};
    let tag = "scripts";
    let id_param = "The script's id (lowercase letters, digits and _)";
    let mut v = Vec::new();
    {
        let s = sys.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/scripts",
                "list_scripts",
                tag,
                Need::AutomationsRead,
                "List scripts (those whose devices this token can see)",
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
                "/api/runewatt/scripts/{id}",
                "get_script",
                tag,
                Need::AutomationsRead,
                "One script: its config, whether it's running, its permissions and who edited it",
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
                "/api/runewatt/scripts/{id}",
                "save_script",
                tag,
                Need::AutomationsWrite,
                "Create or replace a script (checked first: one with problems isn't saved)",
                move || {
                    let s = s.clone();
                    put(move |Authed(p): Authed, Path(id): Path<String>, b: Bytes| {
                        let s = s.clone();
                        async move { respond(body_json(&b).and_then(|doc| s.save(&p, &id, &doc))) }
                    })
                },
            )
            .path_param("id", id_param)
            .body(script_schema())
            .response(OBJ()),
        );
    }
    {
        let s = sys.clone();
        v.push(
            RouteSpec::delete(
                "/api/runewatt/scripts/{id}",
                "delete_script",
                tag,
                Need::AutomationsWrite,
                "Delete a script (stopping it if it's running)",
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
            RouteSpec::post("/api/runewatt/scripts/validate", "validate_script", tag, Need::AutomationsRead, "Check a script without saving it: every problem with its JSON pointer, and the permissions it would need", move || {
                let s = s.clone();
                post(move |Authed(_p): Authed, b: Bytes| {
                    let s = s.clone();
                    async move { respond(body_json(&b).and_then(|doc| s.validate(&doc))) }
                })
            })
            .body(script_schema())
            .response(OBJ()),
        );
    }
    {
        let s = sys.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/scripts/{id}/traces",
                "list_script_traces",
                tag,
                Need::AutomationsRead,
                "The script's recent runs, newest first (kept until restart)",
                move || {
                    let s = s.clone();
                    get(move |Authed(p): Authed, Path(id): Path<String>| {
                        let s = s.clone();
                        async move { respond(s.traces(&p, &id)) }
                    })
                },
            )
            .path_param("id", id_param)
            .response(json!({"type": "array", "items": OBJ()})),
        );
    }
    v.extend(trash::routes(sys.clone()));
    {
        let s = sys;
        v.push(
            RouteSpec::get(
                "/api/runewatt/scripts/{id}/traces/{run_id}",
                "get_script_trace",
                tag,
                Need::AutomationsRead,
                "One run of a script, step by step",
                move || {
                    let s = s.clone();
                    get(move |Authed(p): Authed, Path((id, run_id)): Path<(String, String)>| {
                        let s = s.clone();
                        async move { respond(s.trace(&p, &id, &run_id)) }
                    })
                },
            )
            .path_param("id", id_param)
            .path_param("run_id", "The run's id")
            .response(OBJ()),
        );
    }
    v
}

// ---------------------------------------------------------------- WebSocket

pub struct ScriptsExt(pub Arc<ScriptSystem>);

impl WsExtension for ScriptsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let id = |extra: Value| {
            let mut props = json!({"script_id": {"type": "string"}});
            if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
                p.extend(e.clone());
            }
            json!({"type": "object", "required": ["script_id"], "properties": props})
        };
        vec![
            WsCommandSpec::new(
                "runewatt/scripts/list",
                Need::AutomationsRead,
                "List scripts (those whose devices this token can see)",
            ),
            WsCommandSpec::new(
                "runewatt/scripts/get",
                Need::AutomationsRead,
                "One script with its config and permissions",
            )
            .params(id(json!({}))),
            WsCommandSpec::new(
                "runewatt/scripts/save",
                Need::AutomationsWrite,
                "Create or replace a script (one with problems isn't saved)",
            )
            .params(id(json!({"script": script_schema()}))),
            WsCommandSpec::new(
                "runewatt/scripts/delete",
                Need::AutomationsWrite,
                "Delete a script; it is kept as recently deleted for 30 days",
            )
            .params(id(json!({}))),
            WsCommandSpec::new("runewatt/scripts/trash", Need::AutomationsRead, "Scripts deleted in the last 30 days"),
            WsCommandSpec::new("runewatt/scripts/restore", Need::AutomationsWrite, "Put a deleted script back")
                .params(id(json!({}))),
            WsCommandSpec::new("runewatt/scripts/purge", Need::AutomationsWrite, "Drop a deleted script for good")
                .params(id(json!({}))),
            WsCommandSpec::new("runewatt/scripts/validate", Need::AutomationsRead, "Check a script without saving it")
                .params(json!({"type": "object", "required": ["script"], "properties": {"script": script_schema()}})),
            WsCommandSpec::new("runewatt/scripts/traces", Need::AutomationsRead, "Recent runs, newest first")
                .params(id(json!({}))),
            WsCommandSpec::new("runewatt/scripts/trace", Need::AutomationsRead, "One run step by step")
                .params(id(json!({"run_id": {"type": "string"}}))),
            WsCommandSpec::new(
                "script/config",
                Need::AutomationsRead,
                "A script's config by entity id (Home Assistant's command)",
            )
            .params(
                json!({"type": "object", "required": ["entity_id"], "properties": {"entity_id": {"type": "string"}}}),
            ),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let s = self.0.clone();
        let ty =
            if ty == "script/config" { "config".to_owned() } else { ty.strip_prefix("runewatt/scripts/")?.to_owned() };
        Some(Box::pin(async move {
            let p = &req.principal;
            let id = || req.str("script_id").map(str::to_owned).ok_or_else(|| ApiError::bad("script_id is required"));
            let r = match ty.as_str() {
                "list" => Ok(s.list(p)),
                "get" => id().and_then(|id| s.get(p, &id)),
                "save" => id().and_then(|id| s.save(p, &id, req.msg.get("script").unwrap_or(&Value::Null))),
                "delete" => id().and_then(|id| s.delete(p, &id)),
                "trash" => Ok(s.trash_list(p)),
                "restore" => id().and_then(|id| s.restore(p, &id)),
                "purge" => id().and_then(|id| s.purge(p, &id)),
                "validate" => s.validate(req.msg.get("script").unwrap_or(&Value::Null)),
                "traces" => id().and_then(|id| s.traces(p, &id)),
                "trace" => id().and_then(|id| s.trace(p, &id, req.str("run_id").unwrap_or_default())),
                "config" => req
                    .str("entity_id")
                    .and_then(|e| e.strip_prefix("script."))
                    .ok_or_else(|| ApiError::bad("entity_id must be a script"))
                    .and_then(|id| s.get(p, id))
                    .map(|v| json!({"config": v["config"]})),
                _ => Err(ApiError::bad("unknown command")),
            };
            r.map_err(ApiError::into_ws)
        }))
    }
}
