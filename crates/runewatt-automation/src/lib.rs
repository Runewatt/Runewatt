//! Runewatt's automation engine.
//!
//! * [`model`]: the automation document (Home Assistant's syntax, older spellings accepted) and
//!   a parser that reports every [`Problem`] with a JSON pointer.
//! * [`validate`]: checks against the running house, and the [`Requirements`] (services, events,
//!   entities) the server turns into the least scopes an automation runs with.
//! * [`Engine`]: follows the bus and the clock, honors each automation's mode, runs actions,
//!   keeps [`Trace`]s, and does dry runs.
//! * [`replay`]: what an automation would have done over recorded history.
//!
//! The engine only knows `runewatt-core`; permission checks and attribution go through [`Hooks`],
//! which the server implements.

pub mod effects;
pub mod engine;
pub mod eval;
pub mod model;
pub mod mqtt;
pub mod replay;
pub mod sentence;
pub mod sun;
pub mod template;
pub mod time_at;
pub mod trace;
pub mod triggers;
pub mod validate;

pub use engine::{AllowAll, DryTrigger, Engine, EngineError, Hooks, Override, Sim, Status, WebhookCall};
pub use model::{
    Automation, HOME_MODE_ENTITY, HOME_MODES, Mode, Problem, Severity, normalize, parse, parse_script, valid_id,
};
pub use template::{CanRead, allow_all};
pub use trace::{Outcome, Step, Trace, TraceSummary};
pub use validate::{Known, Missing, Requirements, missing, requirements};

#[cfg(test)]
mod tests;
