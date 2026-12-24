//! Traces: what one run of an automation did, step by step, with JSON pointers back into the
//! automation so the editor (or an agent) can show each result next to the step that produced it.

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};

/// Steps kept per trace; a run that does more (a long `repeat`) is marked `truncated`.
pub const MAX_STEPS_KEPT: usize = 1000;
/// Traces kept in memory per automation (the server keeps older ones on disk).
pub const MAX_TRACES: usize = 20;

/// Told about each real run when it ends (the server saves it).
#[derive(Clone)]
pub struct Sink(pub std::sync::Arc<dyn Fn(&Trace) + Send + Sync>);

impl std::fmt::Debug for Sink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sink")
    }
}

/// One thing a run did, or a condition it checked.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Step {
    /// JSON pointer into the automation, e.g. `/actions/2/choose/0/sequence/1`.
    pub path: String,
    pub time: DateTime<Utc>,
    /// `condition`, `call`, `delay`, `wait`, `event`, `choose`, `if`, `repeat`, `stop`, `skipped`, …
    pub kind: &'static str,
    /// For a condition: whether it passed.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub result: Option<bool>,
    /// What the step saw or did (states read, targets resolved, which branch ran, …).
    #[serde(skip_serializing_if = "Value::is_null")]
    #[cfg_attr(feature = "ts", ts(optional, type = "Record<string, unknown>"))]
    pub detail: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub error: Option<String>,
}

impl Step {
    pub fn new(path: &str, kind: &'static str, detail: Value) -> Self {
        Self { path: path.to_owned(), time: runewatt_core::time::now(), kind, result: None, detail, error: None }
    }
    pub fn condition(path: &str, ok: bool, detail: Value) -> Self {
        Self { result: Some(ok), ..Self::new(path, "condition", detail) }
    }
    pub fn failed(mut self, error: impl Into<String>) -> Self {
        self.error = Some(error.into());
        self
    }
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Outcome {
    Running,
    /// Every action ran (or a `stop` without error).
    Finished,
    /// A condition (top-level or a gate in the actions) was false.
    ConditionFailed,
    /// An action failed, or `stop` with `error: true`.
    Error,
    /// Stopped from outside: restarted, turned off, changed or deleted.
    Aborted,
    /// Refused before starting (loop protection).
    Refused,
}

/// One run, step by step.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Trace {
    pub run_id: String,
    pub automation_id: String,
    pub started: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub finished: Option<DateTime<Utc>>,
    pub outcome: Outcome,
    /// A dry run: nothing was called, fired or waited for.
    pub dry_run: bool,
    /// What started it: `{"kind": "state", "id": "0", "description": "…", "entity_id": …, "from": …, "to": …}`.
    #[cfg_attr(feature = "ts", ts(as = "crate::triggers::TriggerInfo"))]
    pub trigger: Value,
    /// The context every change in this run carries (look it up in the activity log).
    pub context_id: String,
    pub conditions: Vec<Step>,
    pub steps: Vec<Step>,
    pub truncated: bool,
    /// Why it stopped early (a `stop` reason, the failed condition, the error).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub message: Option<String>,
    /// What `set_conversation_response` last set: the conversation agent's answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub conversation_response: Option<String>,
    #[serde(skip)]
    pub(crate) sink: Option<Sink>,
}

/// A run as lists show it: no steps, only how many there are.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TraceSummary {
    pub run_id: String,
    pub started: DateTime<Utc>,
    pub finished: Option<DateTime<Utc>>,
    pub outcome: Outcome,
    pub dry_run: bool,
    #[cfg_attr(feature = "ts", ts(as = "crate::triggers::TriggerInfo"))]
    pub trigger: Value,
    pub message: Option<String>,
    pub steps: usize,
}

impl Trace {
    pub fn new(automation_id: &str, run_id: String, trigger: Value, context_id: String, dry_run: bool) -> Self {
        Self {
            run_id,
            automation_id: automation_id.to_owned(),
            started: runewatt_core::time::now(),
            finished: None,
            outcome: Outcome::Running,
            dry_run,
            trigger,
            context_id,
            conditions: Vec::new(),
            steps: Vec::new(),
            truncated: false,
            message: None,
            conversation_response: None,
            sink: None,
        }
    }

    pub fn push(&mut self, step: Step) {
        if self.steps.len() < MAX_STEPS_KEPT {
            self.steps.push(step);
        } else {
            self.truncated = true;
        }
    }

    pub fn finish(&mut self, outcome: Outcome, message: Option<String>) {
        if self.outcome == Outcome::Running {
            self.outcome = outcome;
            self.message = message;
            self.finished = Some(runewatt_core::time::now());
            if let Some(s) = self.sink.take() {
                (s.0)(self);
            }
        }
    }

    /// The list view ([`TraceSummary`]) as JSON, as it's also kept on disk.
    pub fn summary(&self) -> Value {
        json!(TraceSummary {
            run_id: self.run_id.clone(),
            started: self.started,
            finished: self.finished,
            outcome: self.outcome,
            dry_run: self.dry_run,
            trigger: self.trigger.clone(),
            message: self.message.clone(),
            steps: self.steps.len(),
        })
    }
}
