//! What the automation, script and scene commands answer with (REST and WebSocket alike).
//!
//! The web app's types are written from these (and from the engine's own: `Trace`, `Problem`,
//! …) by `web_types.rs`, so a field added, renamed or dropped here reaches it, and its type
//! check says what no longer fits. Documents (`config`) are Home Assistant's syntax, whatever
//! was saved: the app describes those itself (`web/src/automations/types.ts`).

use super::Editor;
use chrono::{DateTime, Utc};
use runewatt_automation::replay::Report;
use runewatt_automation::{Missing, Problem, Status, Trace};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A reply as the JSON the routes and commands send.
pub(crate) fn reply(v: impl Serialize) -> Value {
    json!(v)
}

/// An automation as the list shows it.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct AutomationSummary {
    pub id: String,
    pub alias: String,
    pub description: String,
    pub enabled: bool,
    /// Saved with automations:propose: off until someone approves it.
    pub proposed: bool,
    /// Has a working (running) version.
    pub live: bool,
    /// Has a newer version that isn't live.
    pub pending: bool,
    pub mode: String,
    /// Runs going on now.
    pub running: usize,
    pub last_triggered: Option<DateTime<Utc>>,
    pub edited: Editor,
    /// Set when it needs attention: things it uses are gone.
    pub missing: Option<Missing>,
}

/// A saved version that isn't live.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PendingVersion {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional, type = "AutomationDoc"))]
    pub config: Option<Value>,
    pub edited: Editor,
    /// false: someone else's work naming devices this token can't see (no config or problems).
    pub visible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub problems: Option<Vec<Problem>>,
}

/// One automation with its document, state and permissions.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct AutomationDetail {
    pub id: String,
    /// The live version; null while there's only a pending one.
    #[cfg_attr(test, ts(type = "AutomationDoc | null"))]
    pub config: Option<Value>,
    pub live: bool,
    pub pending: Option<PendingVersion>,
    pub enabled: bool,
    pub proposed: bool,
    /// What the live version may do.
    pub scopes: Vec<String>,
    pub created: Editor,
    pub edited: Editor,
    /// How many earlier versions are kept.
    pub versions: usize,
    pub status: Option<Status>,
    pub missing: Option<Missing>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SaveResult {
    pub id: String,
    pub saved: bool,
    /// This version is live now.
    pub live: bool,
    /// It was kept as the pending version instead.
    pub pending: bool,
    /// What happened, in words.
    pub message: &'static str,
    pub enabled: bool,
    pub proposed: bool,
    pub scopes: Vec<String>,
    pub problems: Vec<Problem>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct ValidateResult {
    pub valid: bool,
    pub problems: Vec<Problem>,
    /// What it needs, when it's valid.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub scopes: Option<Vec<String>>,
    /// Which of those this token doesn't have.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub missing_scopes: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct DiscardResult {
    pub id: String,
    pub discarded: bool,
    /// Nothing of it was live, so the automation went too.
    pub deleted: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct EnableResult {
    pub id: String,
    pub enabled: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct TriggerResult {
    pub id: String,
    pub run_id: String,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct DryRunResult {
    pub trace: Trace,
    pub problems: Vec<Problem>,
    pub scopes: Vec<String>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct ReplayResult {
    pub report: Report,
    /// The entities whose history it read.
    pub entities: Vec<String>,
    pub problems: Vec<Problem>,
    pub scopes: Vec<String>,
}

/// `runewatt/automations/search_runs`: runs across automations, and with an entity, the automations that use it.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct RunSearch {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// Newest first.
    // JSON, since older ones are read from disk as they were saved (`Trace::summary`).
    #[cfg_attr(test, ts(type = "(TraceSummary & { automation_id: string, alias: string })[]"))]
    pub runs: Vec<Value>,
    pub truncated: bool,
    /// The entity asked about.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub entity_id: Option<String>,
    /// With an entity: every automation that uses it, whether it ran or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub automations: Option<Vec<EntityUse>>,
}

/// An automation that uses the entity a search is about.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct EntityUse {
    pub id: String,
    pub alias: String,
    pub enabled: bool,
    /// It names the entity (in a trigger, condition or target).
    pub uses: bool,
    /// How many of `runs` are its.
    pub runs: usize,
    #[cfg_attr(test, ts(type = "Block[]"))]
    pub triggers: Value,
    /// How often each entity its triggers watch changed in the window (when history is kept).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub trigger_changes: Option<BTreeMap<String, usize>>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct ScriptSummary {
    pub id: String,
    pub entity_id: String,
    #[cfg_attr(test, ts(type = "ScriptDoc"))]
    pub config: Value,
    pub running: bool,
    pub last_triggered: Option<String>,
    pub scopes: Vec<String>,
    pub created: Editor,
    pub edited: Editor,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SceneSummary {
    pub id: String,
    pub entity_id: String,
    #[cfg_attr(test, ts(type = "SceneDoc"))]
    pub config: Value,
    /// When it was last turned on (since the server started), or null.
    pub last_activated: Option<String>,
    pub scopes: Vec<String>,
    pub created: Editor,
    pub edited: Editor,
}

/// Entities as they are now, written as a scene's `entities`.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SceneCapture {
    #[cfg_attr(test, ts(type = "Record<string, SceneTarget>"))]
    pub entities: Value,
}

/// A script or scene saved (one with errors isn't).
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct DocSaveResult {
    pub id: String,
    pub saved: bool,
    pub scopes: Vec<String>,
    pub problems: Vec<Problem>,
}

/// A script or scene checked without saving it.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct DocValidateResult {
    pub valid: bool,
    pub problems: Vec<Problem>,
    /// What it needs; null when it isn't valid.
    pub scopes: Option<Vec<String>>,
}

/// A recently deleted automation, script or scene.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct TrashedItem {
    pub id: String,
    pub name: String,
    /// Who deleted it, and when.
    pub deleted: Editor,
    /// When it's dropped for good.
    pub expires: DateTime<Utc>,
    /// Automations: whether it was on.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub enabled: Option<bool>,
    /// Automations: how many earlier versions it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub versions: Option<usize>,
}
