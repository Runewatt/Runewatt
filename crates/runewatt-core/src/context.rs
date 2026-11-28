//! Event / state change context (who or what caused a change).

use serde::{Deserialize, Serialize};
use ulid::Ulid;

/// HA `Context`: a ULID `id`, plus optional `parent_id` (causing context) and `user_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub id: String,
    pub parent_id: Option<String>,
    pub user_id: Option<String>,
}

impl Context {
    pub fn new() -> Self {
        Self { id: Ulid::generate().to_string(), parent_id: None, user_id: None }
    }

    pub fn with_user(user_id: impl Into<String>) -> Self {
        Self { user_id: Some(user_id.into()), ..Self::new() }
    }

    /// A new context caused by `self` (same user, `parent_id = self.id`).
    pub fn child(&self) -> Self {
        Self { id: Ulid::generate().to_string(), parent_id: Some(self.id.clone()), user_id: self.user_id.clone() }
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}
