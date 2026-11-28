//! The HA state object.

use crate::{Context, EntityId, time};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Entity attributes (insertion-ordered JSON object, like a Python dict).
pub type Attributes = Map<String, Value>;

/// An immutable snapshot of an entity's state, serialized exactly like Home Assistant:
///
/// ```json
/// {"entity_id": "light.kitchen", "state": "on", "attributes": {...},
///  "last_changed": "...", "last_reported": "...", "last_updated": "...",
///  "context": {"id": "...", "parent_id": null, "user_id": null}}
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub entity_id: EntityId,
    pub state: String,
    pub attributes: Attributes,
    #[serde(with = "time::serde_iso")]
    pub last_changed: DateTime<Utc>,
    #[serde(with = "time::serde_iso")]
    pub last_reported: DateTime<Utc>,
    #[serde(with = "time::serde_iso")]
    pub last_updated: DateTime<Utc>,
    pub context: Context,
}

/// Maximum length of a state string (HA `MAX_LENGTH_STATE_STATE`).
pub const MAX_STATE_LEN: usize = 255;

impl State {
    pub fn domain(&self) -> &str {
        self.entity_id.domain()
    }

    /// HA's compressed state used by `subscribe_entities`
    /// (`s`, `a`, `c`, `lc`, and `lu` only when it differs from `lc`).
    pub fn as_compressed(&self) -> Value {
        let mut m = Map::new();
        m.insert("s".into(), Value::String(self.state.clone()));
        m.insert("a".into(), Value::Object(self.attributes.clone()));
        m.insert("c".into(), self.compressed_context());
        m.insert("lc".into(), json!(time::timestamp(&self.last_changed)));
        if self.last_changed != self.last_updated {
            m.insert("lu".into(), json!(time::timestamp(&self.last_updated)));
        }
        Value::Object(m)
    }

    fn compressed_context(&self) -> Value {
        if self.context.parent_id.is_none() && self.context.user_id.is_none() {
            Value::String(self.context.id.clone())
        } else {
            serde_json::to_value(&self.context).unwrap_or(Value::Null)
        }
    }

    /// HA's `_state_diff` used by `subscribe_entities` change messages.
    /// Returns the per-entity diff object: `{"+": {...}, "-": {"a": [...]}}`.
    pub fn compressed_diff(old: &State, new: &State) -> Value {
        let mut add = Map::new();
        if old.state != new.state {
            add.insert("s".into(), Value::String(new.state.clone()));
        }
        if old.last_changed != new.last_changed {
            add.insert("lc".into(), json!(time::timestamp(&new.last_changed)));
        } else if old.last_updated != new.last_updated {
            add.insert("lu".into(), json!(time::timestamp(&new.last_updated)));
        }
        let (oc, nc) = (&old.context, &new.context);
        let mut ctx: Option<Value> = None;
        if oc.parent_id != nc.parent_id {
            ctx = Some(json!({"parent_id": nc.parent_id}));
        }
        if oc.user_id != nc.user_id {
            match ctx.as_mut() {
                Some(Value::Object(c)) => {
                    c.insert("user_id".into(), json!(nc.user_id));
                }
                _ => ctx = Some(json!({"user_id": nc.user_id})),
            }
        }
        if oc.id != nc.id {
            match ctx.as_mut() {
                Some(Value::Object(c)) => {
                    c.insert("id".into(), json!(nc.id));
                }
                _ => ctx = Some(Value::String(nc.id.clone())),
            }
        }
        if let Some(c) = ctx {
            add.insert("c".into(), c);
        }
        let mut diff = Map::new();
        if old.attributes != new.attributes {
            let mut changed = Map::new();
            for (k, v) in &new.attributes {
                if old.attributes.get(k) != Some(v) {
                    changed.insert(k.clone(), v.clone());
                }
            }
            if !changed.is_empty() {
                add.insert("a".into(), Value::Object(changed));
            }
            let removed: Vec<Value> = old
                .attributes
                .keys()
                .filter(|k| !new.attributes.contains_key(*k))
                .map(|k| Value::String(k.clone()))
                .collect();
            if !removed.is_empty() {
                diff.insert("-".into(), json!({"a": removed}));
            }
        }
        diff.insert("+".into(), Value::Object(add));
        // keep "+" first for readability
        let mut ordered = Map::new();
        if let Some(p) = diff.remove("+") {
            ordered.insert("+".into(), p);
        }
        ordered.extend(diff);
        Value::Object(ordered)
    }
}
