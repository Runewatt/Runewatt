//! Automations in the server: storage, the API (REST routes, WebSocket commands, the
//! `automation.*` services), permissions, and attribution. The engine itself is
//! `runewatt-automation`.
//!
//! Permissions. Each automation runs with the least scopes it needs, worked out from what it
//! touches ([`runewatt_automation::requirements`]): `services:call:<domain>.<service>` for every
//! call, `states:read:<entity>` for every entity it reads or targets (`states:read:*` when a
//! call targets an area, a device or `all`), `events:fire:<type>` / `events:subscribe:<type>`
//! for events it fires / listens for. Whoever saves it must hold all of them, so a token can't
//! use an automation to do (or learn) more than it could itself. Every call a run makes is
//! checked against those scopes again ([`runewatt_api::rest::check_service_call`]).
//!
//! `automations:propose` saves disabled drafts (`proposed: true`). Turning one on needs
//! `automations:write` and a token that holds the draft's scopes too.
//!
//! Saving never throws work away. A version with errors (or needing scopes whoever saves it
//! doesn't have) is kept as the automation's *pending* version, and the live version keeps
//! running until a save without errors replaces it. A pending version never runs.

use crate::run_log::{MAX_PAGE, RunLog};
use axum::body::Bytes;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use runewatt_api::activity::{ActivityLog, Actor};
use runewatt_api::auth::Principal;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::{Need, Scope, ScopeSet};
use runewatt_api::{Authed, rest::check_service_call};
use runewatt_automation::{
    Automation, DryTrigger, Engine, EngineError, Hooks, Override, Problem, Requirements, Severity, Trace, normalize,
    parse, requirements, validate,
};
use runewatt_core::storage::Store;
use runewatt_core::{Context, Runewatt, ServiceCall, ServiceDescription, ServiceError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::Path as FsPath;
use std::sync::{Arc, Weak};

pub(crate) mod replies;
mod trash;

use replies::{
    AutomationDetail, AutomationSummary, DiscardResult, DryRunResult, EnableResult, EntityUse, PendingVersion,
    ReplayResult, RunSearch, SaveResult, TriggerResult, ValidateResult, reply,
};

const STORE_KEY: &str = "runewatt.automations";
pub const MAX_AUTOMATIONS: usize = 500;
const MAX_VERSIONS: usize = 20;
/// Largest automation document accepted (bytes of JSON).
pub const MAX_DOC_BYTES: usize = 128 * 1024;
/// The longest window one search of runs covers.
pub const MAX_SEARCH_DAYS: i64 = 31;

/// Who saved something, and when.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Editor {
    pub user_id: String,
    pub user_name: String,
    pub token_id: String,
    pub token_name: String,
    /// `web`, `rest`, `mcp`, `ws` …
    pub via: String,
    pub at: DateTime<Utc>,
}

impl Editor {
    pub(crate) fn of(p: &Principal) -> Self {
        Self {
            user_id: p.user.id.clone(),
            user_name: p.user.name.clone(),
            token_id: p.token_id.clone(),
            token_name: p.token_name.clone(),
            via: p.via.as_str().to_owned(),
            at: runewatt_core::time::now(),
        }
    }

    /// For what `runewatt import-ha` brought over.
    pub(crate) fn imported() -> Self {
        Self {
            user_id: String::new(),
            user_name: "Home Assistant import".into(),
            token_id: String::new(),
            token_name: "runewatt import-ha".into(),
            via: "import".into(),
            at: runewatt_core::time::now(),
        }
    }
}

/// An earlier version, as saved.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct Version {
    #[cfg_attr(test, ts(type = "AutomationDoc"))]
    config: Value,
    edited: Editor,
}

/// A saved version that isn't live: it has errors, needs permissions whoever saved it doesn't
/// have, or was saved with `pending=true`. The live version keeps running meanwhile; a save
/// without errors replaces both.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pending {
    /// Normalized, so problems' paths point into it.
    config: Value,
    edited: Editor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    /// The live (running) version, normalized. `None` while there is only a pending version.
    #[serde(default)]
    config: Option<Value>,
    /// A newer version that isn't live yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<Pending>,
    enabled: bool,
    /// Saved with `automations:propose`: stays off until someone with `automations:write` turns it on.
    #[serde(default)]
    proposed: bool,
    /// The scopes the live version runs with (checked against whoever saved it).
    scopes: Vec<String>,
    created: Editor,
    /// Who saved the live version (runs are attributed to them).
    edited: Editor,
    /// Earlier configs, newest first.
    #[serde(default)]
    versions: Vec<Version>,
}

impl Record {
    fn shown_enabled(&self) -> bool {
        self.config.is_some() && self.enabled && !self.proposed
    }

    /// The live version, or the pending one if there's nothing live yet.
    fn current_config(&self) -> &Value {
        self.config.as_ref().or(self.pending.as_ref().map(|p| &p.config)).unwrap_or(&Value::Null)
    }
}

/// A document checked for saving: every problem, the normalized document, and (when there are
/// no errors) the automation with the scopes it needs.
struct Checked {
    source: Value,
    problems: Vec<Problem>,
    ready: Option<(Automation, ScopeSet)>,
}

/// Parse and check a document (any size).
fn check_doc(runewatt: &Runewatt, doc: &Value) -> Checked {
    let (auto, mut problems) = parse(doc);
    let Some(auto) = auto else { return Checked { source: normalize(doc), problems, ready: None } };
    problems.extend(validate::check(runewatt, &auto));
    let scopes = derive_scopes(&validate::requirements_for(runewatt, &auto)).map_err(|p| problems.extend(p)).ok();
    let ready = if has_errors(&problems) { None } else { scopes.map(|s| (auto.clone(), s)) };
    Checked { source: auto.source, problems, ready }
}

/// An automation document ready to run, with the scopes it needs, or its problems.
pub(crate) fn checked(runewatt: &Runewatt, doc: &Value) -> Result<(Automation, ScopeSet), Vec<Problem>> {
    let c = check_doc(runewatt, doc);
    c.ready.ok_or(c.problems)
}

/// Add Home Assistant's automations to the ones stored in `config_dir` (`runewatt import-ha`,
/// with the server stopped). They come over turned off, so they don't run twice while HA still
/// runs them, and one with problems is kept as a draft to fix. An id already here is left
/// alone. With `write` false nothing is saved (a preview).
pub(crate) fn import_ha(
    runewatt: &Runewatt,
    config_dir: &FsPath,
    items: Vec<(String, Value)>,
    write: bool,
) -> anyhow::Result<Vec<(String, crate::ha_import::Fate)>> {
    let store = Store::new(Some(config_dir), STORE_KEY, 1, 1).ok_or_else(|| anyhow::anyhow!("no storage"))?;
    // Unreadable: stop rather than save HA's over the ones already here.
    let mut stored: Stored =
        store.load().map_err(|e| anyhow::anyhow!("reading the automations already here: {e}"))?.unwrap_or_default();
    let out = plan_import(runewatt, &mut stored.automations, items);
    if write && out.iter().any(|(_, f)| !matches!(f, crate::ha_import::Fate::Left(_))) {
        store.save(&stored).map_err(|e| anyhow::anyhow!("saving the automations: {e}"))?;
    }
    Ok(out)
}

/// Check each of Home Assistant's automations and add it to `stored`, turned off: ready to run,
/// or as a draft with its problems.
fn plan_import(
    runewatt: &Runewatt,
    stored: &mut BTreeMap<String, Record>,
    items: Vec<(String, Value)>,
) -> Vec<(String, crate::ha_import::Fate)> {
    use crate::ha_import::{Fate, summary};
    let ed = Editor::imported();
    let mut out = Vec::new();
    for (id, mut doc) in items {
        let fate = if stored.contains_key(&id) {
            Fate::Left("already here".into())
        } else if stored.len() >= MAX_AUTOMATIONS {
            Fate::Left(format!("at most {MAX_AUTOMATIONS} automations"))
        } else if serde_json::to_vec(&doc).map_or(usize::MAX, |b| b.len()) > MAX_DOC_BYTES {
            Fate::Left(format!("larger than {} KiB", MAX_DOC_BYTES / 1024))
        } else if let Some(m) = doc.as_object_mut() {
            m.insert("id".into(), json!(id));
            let c = check_doc(runewatt, &doc);
            let base = Record {
                config: None,
                pending: None,
                enabled: false,
                proposed: false,
                scopes: Vec::new(),
                created: ed.clone(),
                edited: ed.clone(),
                versions: Vec::new(),
            };
            let (rec, fate) = match c.ready {
                Some((_, scopes)) => {
                    (Record { config: Some(c.source), scopes: scopes.to_strings(), ..base }, Fate::Added)
                }
                None => (
                    Record { pending: Some(Pending { config: c.source, edited: ed.clone() }), ..base },
                    Fate::Draft(summary(&c.problems)),
                ),
            };
            stored.insert(id.clone(), rec);
            fate
        } else {
            Fate::Left("not an automation (a mapping)".into())
        };
        out.push((id, fate));
    }
    out
}

pub(crate) fn has_errors(problems: &[Problem]) -> bool {
    problems.iter().any(|p| p.severity == Severity::Error)
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    automations: BTreeMap<String, Record>,
}

/// What a run is allowed and who it is (for the activity log).
struct Grant {
    scopes: ScopeSet,
    saved_by: (String, String),
}

type Grants = Arc<RwLock<HashMap<String, Grant>>>;
/// Where finished runs are saved (set once at startup, when runs are kept on disk).
type Runs = Arc<std::sync::OnceLock<Arc<RunLog>>>;

struct ServerHooks {
    runewatt: Runewatt,
    activity: Arc<ActivityLog>,
    grants: Grants,
    runs: Runs,
}

impl Hooks for ServerHooks {
    fn check_call(&self, id: &str, domain: &str, service: &str, data: &Map<String, Value>) -> Result<(), String> {
        let g = self.grants.read();
        let grant = g.get(id).ok_or("unknown automation")?;
        check_service_call(&self.runewatt, &grant.scopes, domain, service, data, None).map_err(|_| {
            format!(
                "{domain}.{service} on these targets isn't covered by this automation's permissions ({})",
                grant.scopes.to_strings().join(", ")
            )
        })
    }

    fn check_fire(&self, id: &str, event_type: &str) -> Result<(), String> {
        if event_type == runewatt_core::device_triggers::EVENT {
            return Err("Device triggers must come from a registered device".into());
        }
        let g = self.grants.read();
        let grant = g.get(id).ok_or("unknown automation")?;
        if grant.scopes.can_fire(event_type) {
            Ok(())
        } else {
            Err("not covered by this automation's permissions".into())
        }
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
        self.activity.register(&ctx, Actor::automation(&a.id, &a.alias, &uid, &uname));
        ctx
    }

    fn trace_finished(&self, t: &Trace) {
        if let Some(log) = self.runs.get() {
            log.save(t);
        }
    }
}

/// An error for REST (status + body) and WebSocket (code + message).
#[derive(Debug)]
pub struct ApiError {
    pub(crate) status: StatusCode,
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) problems: Vec<Problem>,
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), problems: Vec::new() }
    }
    fn not_found(id: &str) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", format!("no automation {id}"))
    }
    pub(crate) fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "unauthorized", message)
    }
    pub(crate) fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_format", message)
    }
    pub(crate) fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "not_allowed", message)
    }
    fn problems(problems: Vec<Problem>) -> Self {
        let n = problems.iter().filter(|p| p.severity == Severity::Error).count();
        Self {
            problems,
            ..Self::bad(format!("the automation has {n} problem{} to fix", if n == 1 { "" } else { "s" }))
        }
    }

    pub(crate) fn into_rest(self) -> Response {
        let mut body = json!({"message": self.message});
        if !self.problems.is_empty() {
            body["problems"] = json!(self.problems);
        }
        (self.status, axum::Json(body)).into_response()
    }

    pub(crate) fn into_ws(self) -> WsError {
        let mut m = self.message;
        for p in self.problems.iter().filter(|p| p.severity == Severity::Error).take(8) {
            m.push_str(&format!("; {}: {}", if p.path.is_empty() { "/" } else { &p.path }, p.message));
        }
        WsError::new(self.code, m)
    }
}

pub(crate) type ApiResult = Result<Value, ApiError>;

/// The least scopes an automation needs (see the module docs).
pub fn derive_scopes(r: &Requirements) -> Result<ScopeSet, Vec<Problem>> {
    let mut wanted: Vec<String> = Vec::new();
    wanted.extend(r.services.iter().map(|s| format!("services:call:{s}")));
    if r.indirect_targets || r.reads_all {
        wanted.push("states:read:*".into());
    } else {
        wanted.extend(r.entities.iter().map(|e| format!("states:read:{e}")));
        wanted.extend(r.read_domains.iter().map(|d| format!("states:read:{d}.*")));
    }
    wanted.extend(r.fires.iter().map(|t| format!("events:fire:{t}")));
    wanted.extend(r.listens.iter().map(|t| format!("events:subscribe:{t}")));
    let mut scopes = Vec::new();
    let mut problems = Vec::new();
    for w in wanted {
        match Scope::parse(&w) {
            Ok(s) => scopes.push(s),
            Err(e) => problems.push(Problem::error("", format!("{w} can't be granted: {e}"))),
        }
    }
    if problems.is_empty() { Ok(ScopeSet::new(scopes)) } else { Err(problems) }
}

/// Every string in a document, with the key it sits under (array items inherit their key).
fn walk_strings<'a>(v: &'a Value, key: Option<&'a str>, f: &mut impl FnMut(Option<&str>, &str)) {
    match v {
        Value::String(s) => f(key, s),
        Value::Array(a) => a.iter().for_each(|x| walk_strings(x, key, f)),
        Value::Object(m) => m.iter().for_each(|(k, x)| walk_strings(x, Some(k), f)),
        _ => {}
    }
}

/// A document's string under `key`; one that isn't a string (a broken draft) is `default`.
fn text(doc: &Value, key: &str, default: &str) -> String {
    doc.get(key).and_then(Value::as_str).unwrap_or(default).to_owned()
}

pub(crate) fn scope_set(strings: &[String]) -> ScopeSet {
    ScopeSet::parse_all(strings).unwrap_or_default()
}

pub struct AutomationSystem {
    runewatt: Runewatt,
    engine: Arc<Engine>,
    store: Option<Store>,
    /// The stored automations couldn't be read (a disk or permissions error): none run, and
    /// nothing is saved over the file, since what's in it isn't known.
    unreadable: bool,
    records: Mutex<BTreeMap<String, Record>>,
    /// Held by every change that updates a record and then the engine, from the record until
    /// the engine is updated, so two racing changes reach the engine in the order they were
    /// stored. (The engine isn't updated under `records`: it publishes states, and listeners
    /// may read automations.)
    apply: Mutex<()>,
    grants: Grants,
    activity: Arc<ActivityLog>,
    /// Where replays read history from.
    recorder: std::sync::OnceLock<Arc<crate::recorder::Recorder>>,
    runs: Runs,
    /// Recently deleted automations (`trash`).
    trash: trash::AutomationTrash,
}

impl std::fmt::Debug for AutomationSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutomationSystem").field("automations", &self.records.lock().len()).finish()
    }
}

impl AutomationSystem {
    /// Load stored automations, start the engine, and register the `automation.*` services.
    pub fn start(runewatt: &Runewatt, activity: Arc<ActivityLog>, config_dir: Option<&FsPath>) -> Arc<Self> {
        let grants: Grants = Arc::default();
        let runs: Runs = Arc::default();
        let hooks = Arc::new(ServerHooks {
            runewatt: runewatt.clone(),
            activity: activity.clone(),
            grants: grants.clone(),
            runs: runs.clone(),
        });
        let engine = Engine::new(runewatt.clone(), hooks);
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let mut unreadable = false;
        let stored: Stored = match store.as_ref().map(Store::load::<Stored>) {
            Some(Ok(Some(s))) => s,
            Some(Err(e)) => {
                // Damaged beyond repair: a copy was kept aside, so saving over it loses nothing.
                unreadable = matches!(e, runewatt_core::storage::StorageError::Io { .. });
                tracing::error!("automations not loaded: {e}");
                Stored::default()
            }
            _ => Stored::default(),
        };
        let sys = Arc::new(Self {
            runewatt: runewatt.clone(),
            engine: engine.clone(),
            store,
            unreadable,
            records: Mutex::new(BTreeMap::new()),
            apply: Mutex::new(()),
            grants,
            activity,
            recorder: Default::default(),
            runs,
            trash: crate::trash::Trash::open(config_dir, "automations"),
        });
        for (id, rec) in stored.automations {
            sys.install(&id, &rec);
            sys.records.lock().insert(id, rec);
        }
        engine.start();
        sys.register_services();
        runewatt.add_component("automation");
        sys.purge_trash();
        crate::trash::purge_hourly(Arc::downgrade(&sys), Self::purge_trash);
        sys
    }

    /// Add Home Assistant's automations while running (the web app's import), as `import_ha`
    /// does with the server stopped: turned off, so they don't run twice while Home Assistant
    /// still runs them. With `write` false, only say what would come.
    pub(crate) fn import_ha_live(
        &self,
        check_with: &Runewatt,
        items: Vec<(String, Value)>,
        write: bool,
    ) -> anyhow::Result<Vec<(String, crate::ha_import::Fate)>> {
        let _apply = self.apply.lock();
        let mut recs = self.records.lock();
        let mut next = recs.clone();
        let out = plan_import(check_with, &mut next, items);
        let added: Vec<&String> =
            out.iter().filter(|(_, f)| !matches!(f, crate::ha_import::Fate::Left(_))).map(|(id, _)| id).collect();
        if !write || added.is_empty() {
            return Ok(out);
        }
        self.persist(&next).map_err(|e| anyhow::anyhow!("saving the automations: {}", e.message))?;
        *recs = next.clone();
        drop(recs);
        for id in added {
            if let Some(rec) = next.get(id) {
                self.install(id, rec);
            }
        }
        Ok(out)
    }

    /// Put a stored record's live version into the engine with its stored scopes.
    fn install(&self, id: &str, rec: &Record) {
        let Some(config) = &rec.config else {
            self.grants.write().remove(id);
            self.engine.remove(id);
            return;
        };
        self.grants.write().insert(
            id.to_owned(),
            Grant {
                scopes: scope_set(&rec.scopes),
                saved_by: (rec.edited.user_id.clone(), rec.edited.user_name.clone()),
            },
        );
        let (auto, problems) = parse(config);
        match auto {
            Some(a) if a.id == id && !has_errors(&problems) => self.engine.set(a, rec.enabled && !rec.proposed),
            _ => {
                tracing::warn!(automation = id, "stored automation doesn't parse; not running it");
                self.engine.remove(id);
            }
        }
    }

    fn persist(&self, records: &BTreeMap<String, Record>) -> Result<(), ApiError> {
        if self.unreadable {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "unknown_error",
                "the stored automations couldn't be read when Runewatt started, so nothing is saved over them; see the log, then restart",
            ));
        }
        if let Some(s) = &self.store {
            s.save(&Stored { automations: records.clone() })
                .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "unknown_error", e.to_string()))?;
        }
        Ok(())
    }

    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    fn visible(&self, p: &Principal, rec: &Record) -> bool {
        if rec.config.is_none() {
            return rec.pending.as_ref().is_some_and(|x| self.pending_visible(p, x));
        }
        // Only automations whose entities (and events) it could read itself.
        let reads: Vec<String> = rec
            .scopes
            .iter()
            .filter(|s| s.starts_with("states:read:") || s.starts_with("events:subscribe:"))
            .cloned()
            .collect();
        p.is_admin() || p.scopes.covers_all(&scope_set(&reads)).is_ok()
    }

    /// A pending version may be broken, so its scopes can't always be worked out. It is shown
    /// to whoever saved it, and to tokens that can read every existing entity it names and
    /// subscribe to every event type it names.
    fn pending_visible(&self, p: &Principal, x: &Pending) -> bool {
        if p.is_admin() || p.token_id == x.edited.token_id {
            return true;
        }
        let known: std::collections::HashSet<String> =
            self.runewatt.states.entity_ids().into_iter().map(|e| e.to_string()).collect();
        let mut ok = true;
        walk_strings(&x.config, None, &mut |key, s| {
            for part in s.split(',').map(str::trim) {
                if key == Some("event_type") && !p.scopes.can_subscribe(part) {
                    ok = false;
                }
                if known.contains(part) && !p.scopes.can_read_entity(part) {
                    ok = false;
                }
            }
        });
        ok
    }

    fn can_write(p: &Principal) -> bool {
        p.scopes.satisfies(Need::AutomationsWrite)
    }

    /// Parse and check a document. Only documents too big to store are an `Err`; everything
    /// else is a problem in the result.
    fn check(&self, doc: &Value) -> Result<Checked, ApiError> {
        if serde_json::to_vec(doc).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_DOC_BYTES {
            return Err(ApiError::bad(format!("automations are limited to {} KiB", MAX_DOC_BYTES / 1024)));
        }
        Ok(check_doc(&self.runewatt, doc))
    }

    /// Check a document that must be runnable (validate, dry run): errors come back as `Err`.
    fn prepare(&self, doc: &Value) -> Result<(Automation, Vec<Problem>, ScopeSet), ApiError> {
        let c = self.check(doc)?;
        match c.ready {
            Some((a, s)) => Ok((a, c.problems, s)),
            None => Err(ApiError::problems(c.problems)),
        }
    }

    fn require_scopes(p: &Principal, scopes: &ScopeSet, doing: &str) -> Result<(), ApiError> {
        p.scopes.covers_all(scopes).map_err(|missing| ApiError::forbidden(format!("{doing} needs {missing}, which this token doesn't have (an automation can only use what its author can)")))
    }

    /// May `p` change this automation? (`automations:propose` only changes drafts.)
    fn may_edit(&self, p: &Principal, id: &str, rec: &Record) -> Result<(), ApiError> {
        if !self.visible(p, rec) {
            return Err(ApiError::forbidden(format!("{id} uses devices this token can't see")));
        }
        if !Self::can_write(p) && !rec.proposed {
            return Err(ApiError::forbidden(format!(
                "{id} is in use; with automations:propose you can only change drafts (save it under a new id)"
            )));
        }
        Ok(())
    }

    // ------------------------------------------------------------ operations

    /// What the live version names that no longer exists (`None` when nothing is missing).
    fn missing(&self, id: &str, known: &runewatt_automation::Known) -> Option<runewatt_automation::Missing> {
        let a = self.engine.get(id)?;
        Some(runewatt_automation::missing(&self.runewatt, known, &a)).filter(|m| !m.is_empty())
    }

    pub fn list(&self, p: &Principal) -> Value {
        let known = runewatt_automation::Known::of(&self.runewatt);
        let recs = self.records.lock();
        let list: Vec<AutomationSummary> = recs
            .iter()
            .filter(|(_, r)| self.visible(p, r))
            .map(|(id, r)| {
                let st = self.engine.status(id);
                let c = r.current_config();
                AutomationSummary {
                    id: id.clone(),
                    alias: text(c, "alias", ""),
                    description: text(c, "description", ""),
                    enabled: r.shown_enabled(),
                    proposed: r.proposed,
                    live: r.config.is_some(),
                    pending: r.pending.is_some(),
                    mode: text(c, "mode", "single"),
                    running: st.as_ref().map_or(0, |s| s.running),
                    last_triggered: st.and_then(|s| s.last_triggered),
                    edited: r.pending.as_ref().map_or(&r.edited, |x| &x.edited).clone(),
                    missing: self.missing(id, &known),
                }
            })
            .collect();
        reply(list)
    }

    fn record(&self, p: &Principal, id: &str) -> Result<Record, ApiError> {
        let recs = self.records.lock();
        recs.get(id).filter(|r| self.visible(p, r)).cloned().ok_or_else(|| ApiError::not_found(id))
    }

    fn pending_view(&self, p: &Principal, x: &Pending) -> PendingVersion {
        if !self.pending_visible(p, x) {
            // Someone else's work in progress that names devices this token can't see.
            return PendingVersion { config: None, edited: x.edited.clone(), visible: false, problems: None };
        }
        let problems = self.check(&x.config).map(|c| c.problems).unwrap_or_default();
        PendingVersion {
            config: Some(x.config.clone()),
            edited: x.edited.clone(),
            visible: true,
            problems: Some(problems),
        }
    }

    pub fn get(&self, p: &Principal, id: &str) -> ApiResult {
        let r = self.record(p, id)?;
        Ok(reply(AutomationDetail {
            id: id.to_owned(),
            live: r.config.is_some(),
            pending: r.pending.as_ref().map(|x| self.pending_view(p, x)),
            enabled: r.shown_enabled(),
            config: r.config,
            proposed: r.proposed,
            scopes: r.scopes,
            created: r.created,
            edited: r.edited,
            versions: r.versions.len(),
            status: self.engine.status(id),
            missing: self.missing(id, &runewatt_automation::Known::of(&self.runewatt)),
        }))
    }

    pub fn validate(&self, p: &Principal, doc: &Value) -> ApiResult {
        match self.prepare(doc) {
            Ok((_, problems, scopes)) => {
                let missing: Vec<String> = scopes
                    .scopes()
                    .iter()
                    .filter(|s| p.scopes.covers_all(&ScopeSet::new(vec![(*s).clone()])).is_err())
                    .map(ToString::to_string)
                    .collect();
                Ok(reply(ValidateResult {
                    valid: true,
                    problems,
                    scopes: Some(scopes.to_strings()),
                    missing_scopes: Some(missing),
                }))
            }
            Err(e) if !e.problems.is_empty() => {
                Ok(reply(ValidateResult { valid: false, problems: e.problems, scopes: None, missing_scopes: None }))
            }
            Err(e) => Err(e),
        }
    }

    /// Save a version. One without errors, whose scopes `p` holds, goes live (unless `pending`
    /// is asked for) and replaces any pending version. Anything else is kept as the pending
    /// version, and the live version, if there is one, keeps running unchanged.
    pub fn save(&self, p: &Principal, id: &str, doc: &Value, enabled: Option<bool>, pending: bool) -> ApiResult {
        if !runewatt_automation::valid_id(id) {
            return Err(ApiError::bad(
                "an automation id is lowercase letters, digits and _ (up to 64), e.g. porch_at_sunset",
            ));
        }
        let mut doc = doc.clone();
        let Some(m) = doc.as_object_mut() else {
            return Err(ApiError::bad("the body must be an automation (a JSON object)"));
        };
        match m.get("id") {
            None => {
                m.insert("id".into(), json!(id));
            }
            Some(v) if v.as_str() == Some(id) => {}
            Some(_) => return Err(ApiError::bad("the id in the body doesn't match the id in the path")),
        }
        let mut c = self.check(&doc)?;
        // It can't go live as this token's if it needs more than this token has, but it is kept,
        // so someone who has those permissions can save it.
        if let Some((_, scopes)) = &c.ready
            && let Err(missing) = p.scopes.covers_all(scopes)
        {
            c.problems.push(Problem::error("", format!("it needs {missing}, which this token doesn't have (an automation can only use what whoever saves it can); someone who has it can save it to make it live")));
            c.ready = None;
        }
        let writer = Self::can_write(p);
        let _apply = self.apply.lock();
        let mut recs = self.records.lock();
        let existing = recs.get(id).cloned();
        if let Some(e) = &existing {
            self.may_edit(p, id, e)?;
        } else if recs.len() >= MAX_AUTOMATIONS {
            return Err(ApiError::conflict(format!("at most {MAX_AUTOMATIONS} automations")));
        } else {
            self.replace_trashed(id)?;
        }
        let ed = Editor::of(p);
        let mut rec = existing.clone().unwrap_or_else(|| Record {
            config: None,
            pending: None,
            enabled: false,
            proposed: !writer,
            scopes: Vec::new(),
            created: ed.clone(),
            edited: ed.clone(),
            versions: Vec::new(),
        });
        let live = c.ready.take().filter(|_| !pending);
        let went_live = live.is_some();
        if let Some((auto, scopes)) = live {
            if writer {
                // On by default when it first goes live; a writer saving over a draft doesn't
                // approve it by saving.
                let default_on = existing.as_ref().is_none_or(|e| !e.proposed && (e.config.is_none() || e.enabled));
                rec.enabled = enabled.unwrap_or(default_on);
                rec.proposed = false;
            } else {
                rec.enabled = false;
                rec.proposed = true;
            }
            if let Some(old) = &rec.config
                && *old != auto.source
            {
                rec.versions.insert(0, Version { config: old.clone(), edited: rec.edited.clone() });
                rec.versions.truncate(MAX_VERSIONS);
            }
            rec.config = Some(auto.source.clone());
            rec.scopes = scopes.to_strings();
            rec.edited = ed;
            rec.pending = None;
        } else {
            rec.pending = Some(Pending { config: c.source.clone(), edited: ed });
        }
        let mut next = recs.clone();
        next.insert(id.to_owned(), rec.clone());
        self.persist(&next)?;
        *recs = next;
        drop(recs);
        if went_live {
            self.install(id, &rec);
        }
        let message = match (went_live, rec.config.is_some()) {
            (true, _) => "Saved; this version is live.",
            (false, true) if pending => "Saved as a pending version; the live version keeps running.",
            (false, true) => {
                "Kept as a pending version; the live version keeps running. Fix the problems and save again to make it live."
            }
            (false, false) => "Kept as a pending version; it won't run until it's saved without errors.",
        };
        Ok(reply(SaveResult {
            id: id.to_owned(),
            saved: true,
            live: went_live,
            pending: !went_live,
            message,
            enabled: rec.shown_enabled(),
            proposed: rec.proposed,
            scopes: rec.scopes,
            problems: c.problems,
        }))
    }

    /// Drop the pending version (and the automation, if nothing of it is live).
    pub fn discard_pending(&self, p: &Principal, id: &str) -> ApiResult {
        let mut recs = self.records.lock();
        let r = recs.get(id).filter(|r| self.visible(p, r)).cloned().ok_or_else(|| ApiError::not_found(id))?;
        self.may_edit(p, id, &r)?;
        if r.pending.is_none() {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", format!("{id} has no pending version")));
        }
        let mut next = recs.clone();
        let deleted = r.config.is_none();
        if deleted {
            next.remove(id);
        } else if let Some(x) = next.get_mut(id) {
            x.pending = None;
        }
        self.persist(&next)?;
        *recs = next;
        Ok(reply(DiscardResult { id: id.to_owned(), discarded: true, deleted }))
    }

    /// Turn on (approving a draft) or off.
    pub fn set_enabled(&self, p: Option<&Principal>, id: &str, enabled: bool) -> ApiResult {
        let _apply = self.apply.lock();
        let mut recs = self.records.lock();
        let r = recs
            .get(id)
            .filter(|r| p.is_none_or(|p| self.visible(p, r)))
            .ok_or_else(|| ApiError::not_found(id))?
            .clone();
        if enabled {
            if r.config.is_none() {
                return Err(ApiError::conflict(format!(
                    "{id} has no working version yet: fix the problems in its pending version and save it"
                )));
            }
            match p {
                Some(p) => Self::require_scopes(p, &scope_set(&r.scopes), "turning this automation on")?,
                None if r.proposed => {
                    return Err(ApiError::conflict(format!(
                        "{id} is a proposed draft: review it and turn it on in Automations"
                    )));
                }
                None => {}
            }
            if self.engine.get(id).is_none() {
                return Err(ApiError::conflict(format!("{id} has problems and can't run; open it and save it again")));
            }
        }
        let mut next = recs.clone();
        if let Some(x) = next.get_mut(id) {
            x.enabled = enabled;
            if enabled {
                x.proposed = false;
            }
        }
        self.persist(&next)?;
        *recs = next;
        drop(recs);
        self.engine.set_enabled(id, enabled);
        Ok(reply(EnableResult { id: id.to_owned(), enabled }))
    }

    pub fn trigger(&self, p: &Principal, id: &str, skip_conditions: bool) -> ApiResult {
        let r = self.record(p, id)?;
        if r.proposed {
            return Err(ApiError::conflict(format!(
                "{id} is a proposed draft; dry-run it instead, or turn it on first"
            )));
        }
        if r.config.is_none() {
            return Err(ApiError::conflict(format!("{id} has no working version yet; dry-run it instead")));
        }
        let parent = self.activity.context(p);
        match self.engine.trigger(id, skip_conditions, Some(parent)) {
            Ok(run_id) => Ok(reply(TriggerResult { id: id.to_owned(), run_id })),
            Err(EngineError::NotFound) => Err(ApiError::conflict(format!("{id} has problems and can't run"))),
            Err(e) => Err(ApiError::conflict(e.to_string())),
        }
    }

    /// Replays read history from this recorder.
    pub fn set_recorder(&self, r: Arc<crate::recorder::Recorder>) {
        let _ = self.recorder.set(r);
    }

    /// Keep finished runs on disk (call before anything runs).
    pub fn set_run_log(&self, log: Arc<RunLog>) {
        let _ = self.runs.set(log);
    }

    pub fn run_log(&self) -> Option<&Arc<RunLog>> {
        self.runs.get()
    }

    /// The document a dry run or replay is about: `automation`, or saved `id` (its `pending`
    /// version on request).
    fn doc_for(&self, p: &Principal, body: &Value, doing: &str) -> Result<Value, ApiError> {
        let use_pending = body.get("pending").and_then(Value::as_bool).unwrap_or(false);
        // `automation_id` over WebSocket, where `id` is the message id.
        let saved = body.get("automation_id").or_else(|| body.get("id")).and_then(Value::as_str);
        let doc = match (body.get("automation"), saved) {
            (Some(d), _) => d.clone(),
            (None, Some(id)) => {
                let r = self.record(p, id)?;
                if use_pending {
                    match r.pending.filter(|x| self.pending_visible(p, x)) {
                        Some(x) => x.config,
                        None => {
                            return Err(ApiError::new(
                                StatusCode::NOT_FOUND,
                                "not_found",
                                format!("{id} has no pending version"),
                            ));
                        }
                    }
                } else {
                    r.config.ok_or_else(|| {
                        ApiError::conflict(format!(
                            "{id} has no working version yet; pass pending: true to {doing} the pending one"
                        ))
                    })?
                }
            }
            (None, None) => return Err(ApiError::bad("give automation (a document) or id (a saved automation)")),
        };
        let mut doc = doc;
        if let Some(m) = doc.as_object_mut() {
            m.entry("id").or_insert(json!("draft"));
        }
        Ok(doc)
    }

    pub async fn dry_run(&self, p: &Principal, body: &Value) -> ApiResult {
        let doc = self.doc_for(p, body, "dry-run")?;
        let (auto, problems, scopes) = self.prepare(&doc)?;
        // A dry run shows states, so it needs the same reach as saving.
        Self::require_scopes(p, &scopes, "a dry run of this automation")?;
        let trigger: DryTrigger = match body.get("trigger") {
            None | Some(Value::Null) => DryTrigger::default(),
            Some(t) => serde_json::from_value(t.clone()).map_err(|e| ApiError::bad(format!("trigger: {e}")))?,
        };
        let overrides: HashMap<String, Override> = match body.get("states") {
            None | Some(Value::Null) => HashMap::new(),
            Some(s) => serde_json::from_value(s.clone()).map_err(|e| ApiError::bad(format!("states: {e}")))?,
        };
        if let Some(bad) = overrides.keys().find(|e| !p.scopes.can_read_entity(e)) {
            return Err(ApiError::forbidden(format!("this token can't read {bad}")));
        }
        // Templates read what the automation would be allowed to read when it runs.
        let reach = scopes.clone();
        let trace =
            self.engine.dry_run(&auto, trigger, &overrides, Arc::new(move |e: &str| reach.can_read_entity(e))).await;
        Ok(reply(DryRunResult { trace, problems, scopes: scopes.to_strings() }))
    }

    /// What the automation would have done over recorded history (see `runewatt_automation::replay`).
    pub async fn replay(&self, p: &Principal, body: &Value) -> ApiResult {
        use runewatt_automation::replay::{History, MAX_REPLAY_DAYS};
        if !p.scopes.satisfies(Need::HistoryRead) {
            return Err(ApiError::forbidden("a replay reads history, which needs history:read"));
        }
        let doc = self.doc_for(p, body, "replay")?;
        let (auto, problems, scopes) = self.prepare(&doc)?;
        Self::require_scopes(p, &scopes, "replaying this automation")?;
        let time = |k: &str| -> Result<Option<DateTime<Utc>>, ApiError> {
            match body.get(k).and_then(Value::as_str) {
                None => Ok(None),
                Some(s) => DateTime::parse_from_rfc3339(s)
                    .map(|t| Some(t.with_timezone(&Utc)))
                    .map_err(|_| ApiError::bad(format!("{k} must be an RFC 3339 date-time"))),
            }
        };
        let simulate_effects = match body.get("simulate_effects") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(ApiError::bad("simulate_effects must be true or false")),
        };
        let now = Utc::now();
        let end = time("end")?.unwrap_or(now).min(now);
        let start = time("start")?.unwrap_or(end - chrono::Duration::days(1));
        if start >= end {
            return Err(ApiError::bad("start must be before end (and in the past)"));
        }
        if end - start > chrono::Duration::days(MAX_REPLAY_DAYS) {
            return Err(ApiError::bad(format!("a replay covers at most {MAX_REPLAY_DAYS} days")));
        }
        let Some(rec) = self.recorder.get().cloned() else {
            return Err(ApiError::conflict("history isn't being recorded"));
        };
        // The entities it reads, as far as both the token and the automation may see them.
        let req = requirements(&auto);
        let mut ids: Vec<String> = req.entities.iter().cloned().collect();
        if req.reads_all {
            ids.extend(rec.known_entities(""));
        } else {
            for d in &req.read_domains {
                ids.extend(rec.known_entities(&format!("{d}.")));
            }
        }
        ids.sort();
        ids.dedup();
        ids.retain(|e| scopes.can_read_entity(e) && p.scopes.can_read_entity(e));
        const MAX_ENTITIES: usize = 500;
        let capped = ids.len() > MAX_ENTITIES;
        ids.truncate(MAX_ENTITIES);
        let (r2, ids2) = (rec.clone(), ids.clone());
        let series = tokio::task::spawn_blocking(move || r2.series(&ids2, start, Some(end))).await.unwrap_or_default();
        let state = |id: &str, h: &crate::recorder::HistPoint| -> Option<runewatt_core::State> {
            Some(runewatt_core::State {
                entity_id: runewatt_core::EntityId::new(id).ok()?,
                state: h.state.clone(),
                attributes: h.attributes(),
                last_changed: h.last_updated,
                last_reported: h.last_updated,
                last_updated: h.last_updated,
                context: Context::new(),
            })
        };
        let mut initial = Vec::new();
        let mut changes = Vec::new();
        for (id, s) in &series {
            initial.extend(s.before.as_ref().and_then(|b| state(id, b)));
            changes.extend(s.points.iter().filter_map(|h| state(id, h)));
        }
        let reach = scopes.clone();
        let history = History {
            start,
            end,
            initial,
            changes,
            can_read: Arc::new(move |e: &str| reach.can_read_entity(e)),
            simulate_effects,
        };
        let mut report = self.engine.replay(&auto, history).await;
        if capped {
            report.notes.push(format!(
                "It reads more than {MAX_ENTITIES} entities; only the first {MAX_ENTITIES} were replayed."
            ));
        }
        if !rec.on_disk() {
            report.notes.push("History is kept in memory only (Settings, Server, History), so at most the last 48 hours can be replayed.".into());
        }
        Ok(reply(ReplayResult { report, entities: ids, problems, scopes: scopes.to_strings() }))
    }

    /// Runs newest first: up to `limit` (default 50) older than run `before`. Recent and
    /// running ones come from the engine, older ones from disk.
    pub fn traces(&self, p: &Principal, id: &str, before: Option<&str>, limit: Option<usize>) -> ApiResult {
        self.record(p, id)?;
        let limit = limit.unwrap_or(50).clamp(1, MAX_PAGE);
        let older = |t: &Value| before.is_none_or(|b| t["run_id"].as_str().is_some_and(|r| r < b));
        let recent = self.engine.traces(id).unwrap_or_default();
        let skip: std::collections::HashSet<String> =
            recent.iter().filter_map(|t| t["run_id"].as_str().map(str::to_owned)).collect();
        let mut out: Vec<Value> = recent.into_iter().filter(older).collect();
        if let Some(log) = self.runs.get() {
            out.extend(log.list(id, before, limit, &skip));
        }
        out.sort_by(|a, b| b["run_id"].as_str().cmp(&a["run_id"].as_str()));
        out.truncate(limit);
        Ok(json!(out))
    }

    pub fn trace(&self, p: &Principal, id: &str, run_id: &str) -> ApiResult {
        self.record(p, id)?;
        if let Some(t) = self.engine.trace(id, run_id) {
            return Ok(json!(t));
        }
        let kept = if self.runs.get().is_some() {
            "older runs are removed as Settings, Server, Automation runs says"
        } else {
            "only the last 20 are kept"
        };
        self.runs
            .get()
            .and_then(|l| l.get(id, run_id))
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", format!("no run {run_id} ({kept})")))
    }

    /// Runs across every automation this token can see, newest first, that started between
    /// `start` and `end` (default: the last day), optionally with one `outcome`. With an
    /// `entity_id`, only runs of automations that use it, or whose trace mentions it (a target
    /// by area or device), plus each automation that uses it with how many times it ran and
    /// how often its trigger entities changed: "why didn't the porch light come on?".
    pub fn search_runs(&self, p: &Principal, q: &HashMap<String, String>) -> ApiResult {
        use crate::run_log::RunQuery;
        const OUTCOMES: [&str; 5] = ["finished", "condition_failed", "error", "aborted", "refused"];
        let time = |k: &str| -> Result<Option<DateTime<Utc>>, ApiError> {
            q.get(k)
                .map(|s| {
                    DateTime::parse_from_rfc3339(s)
                        .map(|t| t.with_timezone(&Utc))
                        .map_err(|_| ApiError::bad(format!("{k} must be an RFC 3339 date-time")))
                })
                .transpose()
        };
        let now = Utc::now();
        let end = time("end")?.unwrap_or(now);
        let start = time("start")?.unwrap_or(end - chrono::Duration::days(1));
        if start >= end {
            return Err(ApiError::bad("start must be before end"));
        }
        if end - start > chrono::Duration::days(MAX_SEARCH_DAYS) {
            return Err(ApiError::bad(format!("a search covers at most {MAX_SEARCH_DAYS} days")));
        }
        let outcome = q.get("outcome").map(String::as_str);
        if let Some(o) = outcome
            && !OUTCOMES.contains(&o)
        {
            return Err(ApiError::bad(format!("outcome must be one of {}", OUTCOMES.join(", "))));
        }
        let limit = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(100).clamp(1, MAX_PAGE);
        let entity = match q.get("entity_id") {
            None => None,
            Some(e) => {
                let id =
                    runewatt_core::EntityId::new(e).map_err(|_| ApiError::bad(format!("{e} isn't an entity id")))?;
                if !p.scopes.can_read_entity(id.as_str()) {
                    return Err(ApiError::forbidden(format!("this token can't read {id}")));
                }
                Some(id.to_string())
            }
        };
        let quoted = entity.as_ref().map(|e| format!("\"{e}\""));

        // The automations it may see, and for each whether it uses the entity (by id, in a
        // trigger, condition or target) and which entities its triggers watch.
        struct Seen {
            alias: String,
            enabled: bool,
            triggers: Value,
            uses: bool,
            watches: Vec<String>,
        }
        let seen: BTreeMap<String, Seen> = {
            let recs = self.records.lock();
            recs.iter()
                .filter(|(_, r)| r.config.is_some() && self.visible(p, r))
                .map(|(id, r)| {
                    let c = r.current_config();
                    let auto = r.config.as_ref().and_then(|c| parse(c).0);
                    let uses = match (&entity, &auto) {
                        (Some(e), Some(a)) => requirements(a).entities.contains(e),
                        _ => false,
                    };
                    let watches = auto
                        .iter()
                        .flat_map(|a| a.triggers.iter().flat_map(|t| validate::trigger_entities(&t.kind)))
                        .collect();
                    let s = Seen {
                        alias: text(c, "alias", ""),
                        enabled: r.shown_enabled(),
                        triggers: c.get("triggers").cloned().unwrap_or(json!([])),
                        uses,
                        watches,
                    };
                    (id.clone(), s)
                })
                .collect()
        };

        let in_window = |t: &Value| {
            t["started"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|s| s >= start && s < end)
        };
        let mut found: BTreeMap<String, (String, Value)> = BTreeMap::new(); // run id → (automation, summary)
        let mut truncated = false;
        for (id, s) in &seen {
            // Recent and running ones, which may not be on disk yet.
            for t in self.engine.traces(id).unwrap_or_default() {
                let Some(run) = t["run_id"].as_str().map(str::to_owned) else { continue };
                if !in_window(&t) || outcome.is_some_and(|o| t["outcome"] != o) {
                    continue;
                }
                let matches = match &quoted {
                    None => true,
                    Some(q) => {
                        s.uses
                            || self
                                .engine
                                .trace(id, &run)
                                .and_then(|full| serde_json::to_string(&full).ok())
                                .is_some_and(|text| text.contains(q.as_str()))
                    }
                };
                if matches {
                    found.insert(run, (id.clone(), t));
                }
            }
        }
        if let Some(log) = self.runs.get() {
            let mut take = |rows: Vec<(String, Value)>, asked: usize| {
                truncated |= rows.len() >= asked;
                for (automation, t) in rows {
                    if let (true, Some(run)) = (seen.contains_key(&automation), t["run_id"].as_str()) {
                        found.entry(run.to_owned()).or_insert((automation, t));
                    }
                }
            };
            let base = RunQuery { start, end, automation: None, outcome, mentions: None };
            match &quoted {
                None => take(log.search(&base, limit), limit),
                Some(q) => {
                    for (id, _) in seen.iter().filter(|(_, s)| s.uses) {
                        take(log.search(&RunQuery { automation: Some(id), ..base }, limit), limit);
                    }
                    take(log.search(&RunQuery { mentions: Some(q), ..base }, limit), limit);
                }
            }
        }
        let mut runs: Vec<(String, Value)> = found.into_values().collect();
        runs.sort_by(|a, b| b.1["run_id"].as_str().cmp(&a.1["run_id"].as_str()));
        truncated |= runs.len() > limit;
        runs.truncate(limit);

        let mut out = RunSearch {
            start,
            end,
            runs: runs
                .iter()
                .map(|(id, t)| {
                    let mut t = t.clone();
                    t["automation_id"] = json!(id);
                    t["alias"] = json!(seen.get(id).map_or("", |s| s.alias.as_str()));
                    t
                })
                .collect(),
            truncated,
            entity_id: None,
            automations: None,
        };
        if let Some(e) = &entity {
            // Every automation that uses it or ran with it, ran or not, so "it never fired"
            // shows up too, with how often what it watches changed meanwhile.
            let ran: HashMap<&str, usize> = runs.iter().fold(HashMap::new(), |mut m, (id, _)| {
                *m.entry(id.as_str()).or_default() += 1;
                m
            });
            let involved: Vec<(&String, &Seen)> =
                seen.iter().filter(|(id, s)| s.uses || ran.contains_key(id.as_str())).collect();
            let mut watched: Vec<String> = involved
                .iter()
                .flat_map(|(_, s)| s.watches.iter().filter(|w| p.scopes.can_read_entity(w)).cloned())
                .collect();
            watched.sort();
            watched.dedup();
            let changes: Option<HashMap<String, usize>> = self.recorder.get().map(|rec| {
                rec.series(&watched, start, Some(end)).into_iter().map(|(id, h)| (id, h.points.len())).collect()
            });
            out.entity_id = Some(e.clone());
            out.automations = Some(
                involved
                    .iter()
                    .map(|(id, s)| EntityUse {
                        id: (*id).clone(),
                        alias: s.alias.clone(),
                        enabled: s.enabled,
                        uses: s.uses,
                        runs: ran.get(id.as_str()).copied().unwrap_or(0),
                        triggers: s.triggers.clone(),
                        trigger_changes: changes.as_ref().map(|ch| {
                            s.watches
                                .iter()
                                .filter(|w| p.scopes.can_read_entity(w))
                                .map(|w| (w.clone(), ch.get(w).copied().unwrap_or(0)))
                                .collect()
                        }),
                    })
                    .collect(),
            );
        }
        Ok(reply(out))
    }

    pub fn versions(&self, p: &Principal, id: &str) -> ApiResult {
        Ok(json!(self.record(p, id)?.versions))
    }

    // ------------------------------------------------------------ services

    fn register_services(self: &Arc<Self>) {
        let target = json!({"entity": [{"domain": ["automation"]}]});
        let desc = |name: &str, description: &str, fields: Value| ServiceDescription {
            name: Some(name.into()),
            description: Some(description.into()),
            fields: fields.as_object().cloned().unwrap_or_default(),
            target: Some(target.clone()),
            ..Default::default()
        };
        let services = [
            (
                "turn_on",
                desc("Turn on", "Turn automations on (proposed drafts must be turned on in Automations).", json!({})),
            ),
            ("turn_off", desc("Turn off", "Turn automations off, stopping anything they are running.", json!({}))),
            ("toggle", desc("Toggle", "Turn automations on or off.", json!({}))),
            (
                "trigger",
                desc(
                    "Trigger",
                    "Run automations' actions now.",
                    json!({"skip_condition": {"required": false, "default": true, "selector": {"boolean": {}}}}),
                ),
            ),
        ];
        for (svc, d) in services {
            let weak: Weak<Self> = Arc::downgrade(self);
            let r = self.runewatt.services.register_fn("automation", svc, d, move |call: ServiceCall| {
                let weak = weak.clone();
                async move {
                    let sys =
                        weak.upgrade().ok_or_else(|| ServiceError::Failed("automations are shutting down".into()))?;
                    sys.service(&call)
                }
            });
            if let Err(e) = r {
                tracing::error!("registering automation.{svc}: {e}");
            }
        }
    }

    fn service(&self, call: &ServiceCall) -> Result<Option<Value>, ServiceError> {
        for e in call.targets() {
            let Some(id) = e.as_str().strip_prefix("automation.") else { continue };
            let res = match call.service.as_str() {
                "turn_on" => self.set_enabled(None, id, true),
                "turn_off" => self.set_enabled(None, id, false),
                "toggle" => {
                    let on = self.engine.status(id).is_some_and(|s| s.enabled);
                    self.set_enabled(None, id, !on)
                }
                "trigger" => {
                    let skip = call.data.get("skip_condition").and_then(Value::as_bool).unwrap_or(true);
                    if self.records.lock().get(id).is_some_and(|r| r.proposed) {
                        Err(ApiError::conflict(format!("{id} is a proposed draft")))
                    } else {
                        match self.engine.trigger(id, skip, Some(call.context.clone())) {
                            Ok(_) | Err(EngineError::Skipped(_)) => Ok(Value::Null),
                            Err(e) => Err(ApiError::conflict(e.to_string())),
                        }
                    }
                }
                _ => Ok(Value::Null),
            };
            res.map_err(|e| {
                if e.status.is_server_error() {
                    ServiceError::Failed(e.message)
                } else {
                    ServiceError::Validation(e.message)
                }
            })?;
        }
        Ok(None)
    }
}

// ---------------------------------------------------------------- REST

pub(crate) fn respond(r: ApiResult) -> Response {
    match r {
        Ok(v) => axum::Json(v).into_response(),
        Err(e) => e.into_rest(),
    }
}

pub(crate) fn body_json(b: &Bytes) -> Result<Value, ApiError> {
    if b.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(b).map_err(|e| ApiError::bad(format!("the body isn't valid JSON: {e}")))
}

pub(crate) const OBJ: fn() -> Value = || json!({"type": "object"});

fn automation_schema() -> Value {
    json!({"type": "object", "description": "An automation in Home Assistant's syntax: {id, alias, description, mode, triggers, conditions, actions}. See docs/automations.md.",
    "properties": {
        "id": {"type": "string"}, "alias": {"type": "string"}, "description": {"type": "string"},
        "mode": {"type": "string", "enum": ["single", "restart", "queued", "parallel"]}, "max": {"type": "integer"},
        "triggers": {"type": "array", "items": OBJ()}, "conditions": {"type": "array", "items": OBJ()}, "actions": {"type": "array", "items": OBJ()}
    }})
}

fn replay_schema() -> Value {
    json!({"type": "object", "properties": {
        "automation": automation_schema(),
        "id": {"type": "string", "description": "A saved automation, instead of automation (automation_id over WebSocket)"},
        "pending": {"type": "boolean", "description": "With id: replay its pending version instead of the live one"},
        "start": {"type": "string", "format": "date-time", "description": "Default: a day before end"},
        "end": {"type": "string", "format": "date-time", "description": "Default: now. At most 7 days after start"},
        "simulate_effects": {"type": "boolean", "description": "Default true: what its runs would have switched (lights on, locks locked, ...) joins the replayed history, so later runs see it"}
    }})
}

fn dry_run_schema() -> Value {
    json!({"type": "object", "properties": {
        "automation": automation_schema(),
        "id": {"type": "string", "description": "A saved automation, instead of automation (automation_id over WebSocket)"},
        "pending": {"type": "boolean", "description": "With id: dry-run its pending version instead of the live one"},
        "trigger": {"type": "object", "description": "What to pretend happened", "properties": {
            "index": {"type": "integer", "description": "Which trigger fired (default the first)"},
            "entity_id": {"type": "string"}, "from": {"type": "string"}, "to": {"type": "string"},
            "event_data": OBJ(), "skip_conditions": {"type": "boolean"}}},
        "states": {"type": "object", "description": "States to pretend entities have: {entity_id: {state, attributes?, changed_seconds_ago?}}",
            "additionalProperties": {"type": "object", "required": ["state"], "properties": {"state": {"type": "string"}, "attributes": OBJ(), "changed_seconds_ago": {"type": "number"}}}}
    }})
}

pub fn routes(sys: Arc<AutomationSystem>) -> Vec<RouteSpec> {
    use axum::routing::{delete, get, post, put};
    let sys2 = sys.clone();
    let s = sys;
    let tag = "automations";
    let id_param = "The automation's id (lowercase letters, digits and _)";
    let mut v = Vec::new();
    {
        let s = s.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/automations",
                "list_automations",
                tag,
                Need::AutomationsRead,
                "List automations (those whose devices this token can see)",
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
        let s = s.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/automations/{id}",
                "get_automation",
                tag,
                Need::AutomationsRead,
                "One automation: its config, state, permissions and who edited it",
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
        let s = s.clone();
        v.push(
            RouteSpec::new(axum::http::Method::PUT, "/api/runewatt/automations/{id}", "save_automation", tag, Need::AutomationsPropose, "Create or replace an automation (checked first; with automations:propose it is saved as a draft that stays off)", move || {
                let s = s.clone();
                put(move |Authed(p): Authed, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>, b: Bytes| {
                    let s = s.clone();
                    async move {
                        let flag = |k: &str| match q.get(k).map(String::as_str) {
                            None => Ok(None),
                            Some("true" | "1") => Ok(Some(true)),
                            Some("false" | "0") => Ok(Some(false)),
                            Some(_) => Err(ApiError::bad(format!("{k} must be true or false"))),
                        };
                        let (enabled, pending) = match (flag("enabled"), flag("pending")) {
                            (Ok(e), Ok(pe)) => (e, pe.unwrap_or(false)),
                            (Err(e), _) | (_, Err(e)) => return e.into_rest(),
                        };
                        respond(body_json(&b).and_then(|d| s.save(&p, &id, &d, enabled, pending)))
                    }
                })
            })
            .describe("Saving never loses work. A version without errors goes live (live: true) and replaces any pending version. A version with errors, or one needing permissions this token doesn't have, is kept as the automation's pending version (live: false, pending: true) while the live version keeps running unchanged; fix the problems and save again to make it live. Every problem is reported, each with a JSON pointer into the automation. The automation runs with the least permissions it needs, and the token that makes a version live must hold them all. Call validate_automation or dry_run_automation first to see what it would do.")
            .path_param("id", id_param)
            .query("enabled", false, "Turn it on when this version goes live (default: on the first time it goes live, unchanged otherwise; drafts stay off)", json!({"type": "boolean"}))
            .query("pending", false, "Keep this version as pending even if it has no errors (default false), e.g. to come back to it", json!({"type": "boolean"}))
            .body(automation_schema())
            .response(json!({"type": "object", "properties": {"id": {"type": "string"}, "saved": {"type": "boolean"}, "live": {"type": "boolean", "description": "This version is now the one that runs"}, "pending": {"type": "boolean", "description": "This version was kept as pending; the live version (if any) is unchanged"}, "message": {"type": "string"}, "enabled": {"type": "boolean"}, "proposed": {"type": "boolean"}, "scopes": {"type": "array"}, "problems": {"type": "array"}}})),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::delete(
                "/api/runewatt/automations/{id}",
                "delete_automation",
                tag,
                Need::AutomationsPropose,
                "Delete an automation (automations:propose may delete drafts only)",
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
        let s = s.clone();
        v.push(
            RouteSpec::delete("/api/runewatt/automations/{id}/pending", "discard_automation_pending", tag, Need::AutomationsPropose, "Throw away an automation's pending version (an automation with nothing live is deleted)", move || {
                let s = s.clone();
                delete(move |Authed(p): Authed, Path(id): Path<String>| {
                    let s = s.clone();
                    async move { respond(s.discard_pending(&p, &id)) }
                })
            })
            .path_param("id", id_param)
            .response(json!({"type": "object", "properties": {"discarded": {"type": "boolean"}, "deleted": {"type": "boolean"}}})),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::post("/api/runewatt/automations/validate", "validate_automation", tag, Need::AutomationsRead, "Check an automation without saving it: every problem with its JSON pointer, and the permissions it would need", move || {
                let s = s.clone();
                post(move |Authed(p): Authed, b: Bytes| {
                    let s = s.clone();
                    async move { respond(body_json(&b).and_then(|d| s.validate(&p, &d))) }
                })
            })
            .body(automation_schema())
            .response(json!({"type": "object", "properties": {"valid": {"type": "boolean"}, "problems": {"type": "array"}, "scopes": {"type": "array"}, "missing_scopes": {"type": "array"}}})),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::post("/api/runewatt/automations/dry_run", "dry_run_automation", tag, Need::AutomationsRead, "Run an automation as if a trigger fired, against the current house (plus pretend states), without changing anything; returns the trace", move || {
                let s = s.clone();
                post(move |Authed(p): Authed, b: Bytes| {
                    let s = s.clone();
                    async move {
                        match body_json(&b) {
                            Ok(d) => respond(s.dry_run(&p, &d).await),
                            Err(e) => e.into_rest(),
                        }
                    }
                })
            })
            .describe("Nothing is called, fired or waited for: service calls are listed with the entities they would reach, delays and waits are skipped, a repeat shows one pass. Conditions are evaluated for real, so the trace says whether it would run now. The triggering entity is taken to be in its new state.")
            .body(dry_run_schema())
            .response(json!({"type": "object", "properties": {"trace": OBJ(), "problems": {"type": "array"}, "scopes": {"type": "array"}}})),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::post("/api/runewatt/automations/replay", "replay_automation", tag, Need::AutomationsRead, "What an automation would have done over recorded history (up to 7 days), without changing anything", move || {
                let s = s.clone();
                post(move |Authed(p): Authed, b: Bytes| {
                    let s = s.clone();
                    async move {
                        match body_json(&b) {
                            Ok(d) => respond(s.replay(&p, &d).await),
                            Err(e) => e.into_rest(),
                        }
                    }
                })
            })
            .describe("Walks the history of the entities it reads with a simulated clock and, each time a trigger would have fired, dry-runs it against the house as it was then (conditions evaluated, nothing called). Returns how often it would have fired and run, and up to 200 traces with started = when. Event and webhook triggers can't be replayed. What its runs would have switched (lights on, locks locked, ...) is played into the history, so later runs see it; set simulate_effects false to replay history exactly as recorded. Needs history:read and the automation's permissions.")
            .body(replay_schema())
            .response(json!({"type": "object", "properties": {"report": {"type": "object", "properties": {
                "fired": {"type": "integer"}, "would_run": {"type": "integer"}, "runs": {"type": "array", "items": OBJ()},
                "truncated": {"type": "boolean"}, "changes": {"type": "integer"}, "notes": {"type": "array", "items": {"type": "string"}}}},
                "entities": {"type": "array"}, "problems": {"type": "array"}, "scopes": {"type": "array"}}})),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::post(
                "/api/runewatt/automations/{id}/enable",
                "enable_automation",
                tag,
                Need::AutomationsWrite,
                "Turn an automation on or off (turning a proposed draft on approves it)",
                move || {
                    let s = s.clone();
                    post(move |Authed(p): Authed, Path(id): Path<String>, b: Bytes| {
                        let s = s.clone();
                        async move {
                            let r = body_json(&b).and_then(|d| {
                                let on = d
                                    .get("enabled")
                                    .and_then(Value::as_bool)
                                    .ok_or_else(|| ApiError::bad("enabled (true or false) is required"))?;
                                s.set_enabled(Some(&p), &id, on)
                            });
                            respond(r)
                        }
                    })
                },
            )
            .path_param("id", id_param)
            .body(json!({"type": "object", "required": ["enabled"], "properties": {"enabled": {"type": "boolean"}}}))
            .response(OBJ()),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::post("/api/runewatt/automations/{id}/trigger", "trigger_automation", tag, Need::AutomationsWrite, "Run an automation's actions now", move || {
                let s = s.clone();
                post(move |Authed(p): Authed, Path(id): Path<String>, b: Bytes| {
                    let s = s.clone();
                    async move {
                        let r = body_json(&b).and_then(|d| s.trigger(&p, &id, d.get("skip_conditions").and_then(Value::as_bool).unwrap_or(false)));
                        respond(r)
                    }
                })
            })
            .path_param("id", id_param)
            .body(json!({"type": "object", "properties": {"skip_conditions": {"type": "boolean", "description": "Run the actions even if the conditions are false (default false)"}}}))
            .response(json!({"type": "object", "properties": {"run_id": {"type": "string"}}})),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::get("/api/runewatt/automations/{id}/traces", "list_automation_traces", tag, Need::AutomationsRead, "The automation's runs, newest first (summaries; page back with before)", move || {
                let s = s.clone();
                get(move |Authed(p): Authed, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>| {
                    let s = s.clone();
                    async move {
                        let limit = q.get("limit").and_then(|l| l.parse().ok());
                        respond(s.traces(&p, &id, q.get("before").map(String::as_str), limit))
                    }
                })
            })
            .path_param("id", id_param)
            .query("before", false, "Only runs older than this run_id (the last one of the previous page)", json!({"type": "string"}))
            .query("limit", false, "Most runs to return (default 50, up to 500)", json!({"type": "integer", "minimum": 1, "maximum": 500}))
            .response(json!({"type": "array", "items": OBJ()})),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/automation_runs",
                "search_automation_runs",
                tag,
                Need::AutomationsRead,
                "Runs across all automations, newest first, by time, outcome and entity. With entity_id it also lists every automation that uses the entity, how often each ran, and how often what its triggers watch changed: the answer to \"why didn't the porch light come on last night?\"",
                move || {
                    let s = s.clone();
                    get(move |Authed(p): Authed, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>| {
                        let s = s.clone();
                        async move { respond(s.search_runs(&p, &q)) }
                    })
                },
            )
            .query("entity_id", false, "Only runs of automations that use this entity, or whose run mentions it", json!({"type": "string"}))
            .query("start", false, "From this time (RFC 3339; default a day before end)", json!({"type": "string", "format": "date-time"}))
            .query("end", false, "Until this time (RFC 3339; default now). At most 31 days after start", json!({"type": "string", "format": "date-time"}))
            .query("outcome", false, "Only runs that ended this way", json!({"type": "string", "enum": ["finished", "condition_failed", "error", "aborted", "refused"]}))
            .query("limit", false, "Most runs to return (default 100, up to 500)", json!({"type": "integer", "minimum": 1, "maximum": 500}))
            .response(OBJ()),
        );
    }
    {
        let s = s.clone();
        v.push(
            RouteSpec::get(
                "/api/runewatt/automations/{id}/traces/{run_id}",
                "get_automation_trace",
                tag,
                Need::AutomationsRead,
                "One run step by step: what triggered it, each condition's result, each action and what it did",
                move || {
                    let s = s.clone();
                    get(move |Authed(p): Authed, Path((id, run_id)): Path<(String, String)>| {
                        let s = s.clone();
                        async move { respond(s.trace(&p, &id, &run_id)) }
                    })
                },
            )
            .path_param("id", id_param)
            .path_param("run_id", "From list_automation_traces")
            .response(OBJ()),
        );
    }
    v.push(
        RouteSpec::get(
            "/api/runewatt/automations/{id}/versions",
            "list_automation_versions",
            tag,
            Need::AutomationsRead,
            "Earlier versions of the automation (the last 20), newest first, with who saved each",
            move || {
                let s = s.clone();
                get(move |Authed(p): Authed, Path(id): Path<String>| {
                    let s = s.clone();
                    async move { respond(s.versions(&p, &id)) }
                })
            },
        )
        .path_param("id", id_param)
        .response(json!({"type": "array", "items": OBJ()})),
    );
    v.extend(trash::routes(sys2));
    v
}

// ---------------------------------------------------------------- WebSocket

pub struct AutomationsExt(pub Arc<AutomationSystem>);

impl WsExtension for AutomationsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let id = |extra: Value| {
            let mut props = json!({"automation_id": {"type": "string"}});
            if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
                p.extend(e.clone());
            }
            json!({"type": "object", "required": ["automation_id"], "properties": props})
        };
        vec![
            WsCommandSpec::new("runewatt/automations/list", Need::AutomationsRead, "List automations (those whose devices this token can see)"),
            WsCommandSpec::new("runewatt/automations/get", Need::AutomationsRead, "One automation with its config, state and permissions").params(id(json!({}))),
            WsCommandSpec::new("runewatt/automations/save", Need::AutomationsPropose, "Save an automation: live if it has no errors, otherwise kept as its pending version (drafts with automations:propose)")
                .params(json!({"type": "object", "required": ["automation"], "properties": {"automation": automation_schema(), "enabled": {"type": "boolean"}, "pending": {"type": "boolean"}}})),
            WsCommandSpec::new("runewatt/automations/discard_pending", Need::AutomationsPropose, "Throw away an automation's pending version").params(id(json!({}))),
            WsCommandSpec::new("runewatt/automations/delete", Need::AutomationsPropose, "Delete an automation (drafts only with automations:propose); it is kept as recently deleted for 30 days").params(id(json!({}))),
            WsCommandSpec::new("runewatt/automations/trash", Need::AutomationsRead, "Automations deleted in the last 30 days, most recent first"),
            WsCommandSpec::new("runewatt/automations/restore", Need::AutomationsPropose, "Put a deleted automation back as it was").params(id(json!({}))),
            WsCommandSpec::new("runewatt/automations/purge", Need::AutomationsPropose, "Drop a deleted automation for good").params(id(json!({}))),
            WsCommandSpec::new("runewatt/automations/validate", Need::AutomationsRead, "Check an automation without saving it")
                .params(json!({"type": "object", "required": ["automation"], "properties": {"automation": automation_schema()}})),
            WsCommandSpec::new("runewatt/automations/dry_run", Need::AutomationsRead, "Run an automation without changing anything; returns the trace").params(dry_run_schema()),
            WsCommandSpec::new("runewatt/automations/replay", Need::AutomationsRead, "What an automation would have done over recorded history (needs history:read)").params(replay_schema()),
            WsCommandSpec::new("runewatt/automations/enable", Need::AutomationsWrite, "Turn an automation on (approving a draft) or off")
                .params(id(json!({"enabled": {"type": "boolean"}}))),
            WsCommandSpec::new("runewatt/automations/trigger", Need::AutomationsWrite, "Run an automation's actions now").params(id(json!({"skip_conditions": {"type": "boolean"}}))),
            WsCommandSpec::new("runewatt/automations/traces", Need::AutomationsRead, "Runs, newest first (page back with before)")
                .params(id(json!({"before": {"type": "string"}, "limit": {"type": "integer", "minimum": 1, "maximum": 500}}))),
            WsCommandSpec::new("runewatt/automations/trace", Need::AutomationsRead, "One run step by step").params(id(json!({"run_id": {"type": "string"}}))),
            WsCommandSpec::new("runewatt/automations/versions", Need::AutomationsRead, "Earlier versions").params(id(json!({}))),
            WsCommandSpec::new(
                "runewatt/automations/search_runs",
                Need::AutomationsRead,
                "Runs across all automations by time, outcome and entity, with the automations that use the entity (search_automation_runs)",
            )
            .params(json!({"type": "object", "properties": {
                "entity_id": {"type": "string"},
                "start": {"type": "string", "format": "date-time"},
                "end": {"type": "string", "format": "date-time"},
                "outcome": {"type": "string", "enum": ["finished", "condition_failed", "error", "aborted", "refused"]},
                "limit": {"type": "integer", "minimum": 1, "maximum": 500}
            }})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let s = self.0.clone();
        let ty = ty.strip_prefix("runewatt/automations/")?.to_owned();
        Some(Box::pin(async move {
            let p = &req.principal;
            let id = || {
                req.str("automation_id").map(str::to_owned).ok_or_else(|| ApiError::bad("automation_id is required"))
            };
            let r = match ty.as_str() {
                "list" => Ok(s.list(p)),
                "get" => id().and_then(|i| s.get(p, &i)),
                "save" => match req.msg.get("automation") {
                    Some(doc) => match doc.get("id").and_then(Value::as_str) {
                        Some(i) => s.save(
                            p,
                            i,
                            doc,
                            req.msg.get("enabled").and_then(Value::as_bool),
                            req.msg.get("pending").and_then(Value::as_bool).unwrap_or(false),
                        ),
                        None => Err(ApiError::bad("automation.id is required")),
                    },
                    None => Err(ApiError::bad("automation is required")),
                },
                "delete" => id().and_then(|i| s.delete(p, &i)),
                "trash" => Ok(s.trash_list(p)),
                "restore" => id().and_then(|i| s.restore(p, &i)),
                "purge" => id().and_then(|i| s.purge(p, &i)),
                "discard_pending" => id().and_then(|i| s.discard_pending(p, &i)),
                "validate" => s.validate(p, req.msg.get("automation").unwrap_or(&Value::Null)),
                "dry_run" => s.dry_run(p, &req.msg).await,
                "replay" => s.replay(p, &req.msg).await,
                "enable" => id().and_then(|i| {
                    let on = req
                        .msg
                        .get("enabled")
                        .and_then(Value::as_bool)
                        .ok_or_else(|| ApiError::bad("enabled is required"))?;
                    s.set_enabled(Some(p), &i, on)
                }),
                "trigger" => id().and_then(|i| {
                    s.trigger(p, &i, req.msg.get("skip_conditions").and_then(Value::as_bool).unwrap_or(false))
                }),
                "traces" => id().and_then(|i| {
                    s.traces(p, &i, req.str("before"), req.msg.get("limit").and_then(Value::as_u64).map(|l| l as usize))
                }),
                "trace" => id().and_then(|i| s.trace(p, &i, req.str("run_id").unwrap_or_default())),
                "versions" => id().and_then(|i| s.versions(p, &i)),
                "search_runs" => {
                    let q: HashMap<String, String> = ["entity_id", "start", "end", "outcome", "limit"]
                        .into_iter()
                        .filter_map(|k| {
                            let v = req.msg.get(k)?;
                            Some((k.to_owned(), v.as_str().map_or_else(|| v.to_string(), str::to_owned)))
                        })
                        .collect();
                    s.search_runs(p, &q)
                }
                _ => return Err(WsError::new("unknown_command", "Unknown command.")),
            };
            r.map_err(ApiError::into_ws)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mqtt_import_preserves_supported_qos_and_keeps_invalid_levels_as_disabled_drafts() {
        use crate::ha_import::Fate;
        let house = Runewatt::new_in_memory();
        let mut stored = BTreeMap::new();
        let items = [0, 1, 2, 3].into_iter().map(|qos| (format!("mqtt_{qos}"), json!({"alias":"MQTT", "trigger":[{"platform":"mqtt", "topic":"home/+", "qos":qos}], "action":[{"event":"pressed"}]}))).collect();
        let result = plan_import(&house, &mut stored, items);
        for (qos, (_, fate)) in result.iter().take(3).enumerate() {
            assert!(matches!(fate, Fate::Added));
            let record = &stored[&format!("mqtt_{qos}")];
            assert!(!record.enabled);
            assert!(record.scopes.contains(&"events:subscribe:mqtt_client_message".into()));
            assert_eq!(record.config.as_ref().unwrap()["triggers"][0]["qos"], qos);
            assert!(record.pending.is_none());
        }
        assert!(matches!(result[3].1, Fate::Draft(_)));
        assert!(!stored["mqtt_3"].enabled);
        assert!(stored["mqtt_3"].config.is_none());
        assert_eq!(stored["mqtt_3"].pending.as_ref().unwrap().config["triggers"][0]["qos"], 3);
    }

    #[test]
    fn scopes_are_the_least_needed() {
        let (a, _) = parse(&json!({"id": "x", "alias": "x",
            "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on"}],
            "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}, {"event": "porch_on"}]}));
        let s = derive_scopes(&requirements(&a.unwrap())).unwrap();
        assert_eq!(
            s.to_strings(),
            [
                "services:call:light.turn_on",
                "states:read:binary_sensor.door",
                "states:read:light.porch",
                "events:fire:porch_on"
            ]
        );
        let (a, _) = parse(
            &json!({"id": "x", "alias": "x", "actions": [{"action": "light.turn_off", "target": {"area_id": "hall"}}]}),
        );
        assert_eq!(
            derive_scopes(&requirements(&a.unwrap())).unwrap().to_strings(),
            ["services:call:light.turn_off", "states:read:*"]
        );
    }
}
