//! The state machine: current state of every entity.

use crate::event::event_types::{STATE_CHANGED, STATE_REPORTED};
use crate::state::MAX_STATE_LEN;
use crate::{Attributes, Context, EntityId, EventBus, State, time};
use parking_lot::RwLock;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("state for {entity_id} is longer than {MAX_STATE_LEN} characters")]
    StateTooLong { entity_id: EntityId },
}

/// Options for [`StateMachine::set`].
/// What the owner set in the entity registry, applied to the entity's state each time it's
/// written (as HA's entity platform does): a name and icon of the owner's choosing, and no state
/// at all for a disabled entity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Customize {
    pub name: Option<String>,
    pub icon: Option<String>,
    pub disabled: bool,
}

impl Customize {
    /// `None` when there's nothing to apply.
    pub fn of(name: Option<&String>, icon: Option<&String>, disabled: bool) -> Option<Self> {
        (name.is_some() || icon.is_some() || disabled).then(|| Self {
            name: name.cloned(),
            icon: icon.cloned(),
            disabled,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct SetStateOptions {
    /// Treat the write as a change even if nothing changed (HA `force_update`).
    pub force_update: bool,
    /// Context of the change; a fresh one is generated when `None`.
    pub context: Option<Context>,
}

/// Concurrent store of entity states.
///
/// Writes fire `state_changed` (or `state_reported` when only `last_reported` moved) on the
/// [`EventBus`]. Writes to a single entity are serialized by the write lock, so the
/// `old_state`/`new_state` pairs observed on the bus form a consistent history.
/// An owner's own `friendly_name` and `icon`.
type OwnLook = (Option<Value>, Option<Value>);

pub struct StateMachine {
    states: RwLock<HashMap<EntityId, Arc<State>>>,
    bus: EventBus,
    customize: RwLock<HashMap<EntityId, Customize>>,
    /// The owner's own `friendly_name` and `icon` for customized entities, put back when the
    /// customization goes.
    own: RwLock<HashMap<EntityId, OwnLook>>,
}

impl StateMachine {
    pub fn new(bus: EventBus) -> Self {
        Self {
            states: RwLock::new(HashMap::new()),
            bus,
            customize: RwLock::new(HashMap::new()),
            own: RwLock::new(HashMap::new()),
        }
    }

    /// Every entity's customization at once (at start, before any state is set).
    pub fn set_customizations(&self, all: HashMap<EntityId, Customize>) {
        *self.customize.write() = all;
    }

    /// Change one entity's customization and rewrite its current state to match: a new name
    /// or icon shows at once, a disabled entity's state goes, and with no customization the
    /// owner's own name and icon come back.
    pub fn customize(&self, entity_id: &EntityId, c: Option<Customize>) {
        let old = {
            let mut m = self.customize.write();
            match &c {
                Some(c) => m.insert(entity_id.clone(), c.clone()),
                None => m.remove(entity_id),
            }
        };
        if old == c {
            return;
        }
        if c.as_ref().is_some_and(|c| c.disabled) {
            self.remove(entity_id, None);
            return;
        }
        let Some(cur) = self.get(entity_id) else { return };
        let mut attrs = cur.attributes.clone();
        // What's there now is the owner's own unless it was customized before.
        let own = if old.is_some() { self.own.read().get(entity_id).cloned() } else { None };
        if let Some((name, icon)) = own {
            for (k, v) in [("friendly_name", name), ("icon", icon)] {
                match v {
                    Some(v) => attrs.insert(k.into(), v),
                    None => attrs.remove(k),
                };
            }
        }
        if c.is_none() {
            self.own.write().remove(entity_id);
        }
        let _ = self.set(entity_id.clone(), cur.state.clone(), attrs, SetStateOptions::default());
    }

    /// The customization of one entity, if any.
    pub fn customization(&self, entity_id: &EntityId) -> Option<Customize> {
        self.customize.read().get(entity_id).cloned()
    }

    pub fn get(&self, entity_id: &EntityId) -> Option<Arc<State>> {
        self.states.read().get(entity_id).cloned()
    }

    pub fn get_str(&self, entity_id: &str) -> Option<Arc<State>> {
        EntityId::new(entity_id).ok().and_then(|e| self.get(&e))
    }

    /// All states, sorted by entity id for deterministic output.
    pub fn all(&self) -> Vec<Arc<State>> {
        let mut v: Vec<_> = self.states.read().values().cloned().collect();
        v.sort_by(|a, b| a.entity_id.cmp(&b.entity_id));
        v
    }

    /// All states in a domain.
    pub fn all_in_domain(&self, domain: &str) -> Vec<Arc<State>> {
        self.all().into_iter().filter(|s| s.domain() == domain).collect()
    }

    pub fn entity_ids(&self) -> Vec<EntityId> {
        let mut v: Vec<_> = self.states.read().keys().cloned().collect();
        v.sort();
        v
    }

    pub fn contains(&self, entity_id: &EntityId) -> bool {
        self.states.read().contains_key(entity_id)
    }

    pub fn len(&self) -> usize {
        self.states.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Set the state of an entity, following HA's semantics:
    ///
    /// * `last_reported` always advances.
    /// * `last_updated` advances when the state string or attributes change.
    /// * `last_changed` advances only when the state string changes (or `force_update`).
    /// * If nothing changed (and not forced) only `state_reported` is fired.
    pub fn set(
        &self,
        entity_id: EntityId,
        new_state: impl Into<String>,
        attributes: Attributes,
        opts: SetStateOptions,
    ) -> Result<Arc<State>, StateError> {
        let new_state: String = new_state.into();
        if new_state.chars().count() > MAX_STATE_LEN {
            return Err(StateError::StateTooLong { entity_id });
        }
        let mut attributes = attributes;
        let custom = self.customize.read().get(&entity_id).cloned();
        if let Some(c) = custom {
            if c.disabled {
                // A disabled entity has no state; the owner needn't know.
                let now = time::now();
                return Ok(Arc::new(State {
                    entity_id,
                    state: new_state,
                    attributes,
                    last_changed: now,
                    last_reported: now,
                    last_updated: now,
                    context: opts.context.unwrap_or_default(),
                }));
            }
            self.own
                .write()
                .insert(entity_id.clone(), (attributes.get("friendly_name").cloned(), attributes.get("icon").cloned()));
            if let Some(n) = c.name {
                attributes.insert("friendly_name".into(), Value::String(n));
            }
            if let Some(i) = c.icon {
                attributes.insert("icon".into(), Value::String(i));
            }
        }
        let now = time::now();
        let mut map = self.states.write();

        if let Some(cur) = map.get_mut(&entity_id)
            && cur.state == new_state
            && !opts.force_update
            && cur.attributes == attributes
        {
            // Only last_reported changes; keep context/last_updated. Pollers report the same
            // values over and over, so this is the common case: the state is updated in place
            // unless someone still holds the previous snapshot (they keep theirs).
            let old_last_reported = std::mem::replace(&mut Arc::make_mut(cur).last_reported, now);
            let s = cur.clone();
            drop(map);
            // Nobody but a subscription by name hears it; don't build it for no one.
            if self.bus.has_listeners(STATE_REPORTED) {
                self.bus.fire(
                    STATE_REPORTED,
                    json!({
                        "entity_id": entity_id,
                        "old_last_reported": time::isoformat(&old_last_reported),
                        "new_state": &*s,
                    }),
                    s.context.clone(),
                );
            }
            return Ok(s);
        }
        let old = map.get(&entity_id).cloned();

        let context = opts.context.unwrap_or_default();
        let last_changed = match &old {
            Some(o) if o.state == new_state && !opts.force_update => o.last_changed,
            _ => now,
        };
        let state = Arc::new(State {
            entity_id: entity_id.clone(),
            state: new_state,
            attributes,
            last_changed,
            last_reported: now,
            last_updated: now,
            context: context.clone(),
        });
        map.insert(entity_id.clone(), state.clone());
        // Fire while still holding the lock so bus ordering == write ordering.
        self.bus.fire(
            STATE_CHANGED,
            json!({
                "entity_id": entity_id,
                "old_state": old.as_deref(),
                "new_state": &*state,
            }),
            context,
        );
        drop(map);
        Ok(state)
    }

    /// Remove an entity's state. Fires `state_changed` with `new_state: null`.
    pub fn remove(&self, entity_id: &EntityId, context: Option<Context>) -> Option<Arc<State>> {
        self.own.write().remove(entity_id);
        let mut map = self.states.write();
        let old = map.remove(entity_id)?;
        self.bus.fire(
            STATE_CHANGED,
            json!({"entity_id": entity_id, "old_state": &*old, "new_state": Value::Null}),
            context.unwrap_or_default(),
        );
        Some(old)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn attrs(v: Value) -> Attributes {
        v.as_object().cloned().unwrap()
    }

    #[tokio::test]
    async fn ha_timestamp_semantics() {
        let bus = EventBus::new();
        let mut changed = bus.subscribe(Some(STATE_CHANGED));
        let mut reported = bus.subscribe(Some(STATE_REPORTED));
        let sm = StateMachine::new(bus);
        let id = EntityId::new("light.kitchen").unwrap();

        let s1 = sm.set(id.clone(), "off", attrs(json!({"b": 1})), Default::default()).unwrap();
        assert_eq!(s1.last_changed, s1.last_updated);
        assert_eq!(s1.last_updated, s1.last_reported);
        let ev = changed.recv().await.unwrap();
        assert!(ev.data["old_state"].is_null());
        assert_eq!(ev.data["new_state"]["state"], "off");

        std::thread::sleep(std::time::Duration::from_millis(2));
        // attributes change -> last_updated moves, last_changed stays
        let s2 = sm.set(id.clone(), "off", attrs(json!({"b": 2})), Default::default()).unwrap();
        assert_eq!(s2.last_changed, s1.last_changed);
        assert!(s2.last_updated > s1.last_updated);
        let ev = changed.recv().await.unwrap();
        assert_eq!(ev.data["old_state"]["attributes"]["b"], 1);

        std::thread::sleep(std::time::Duration::from_millis(2));
        // nothing changes -> only last_reported moves, state_reported fired
        let s3 = sm.set(id.clone(), "off", attrs(json!({"b": 2})), Default::default()).unwrap();
        assert_eq!(s3.last_updated, s2.last_updated);
        assert_eq!(s3.context, s2.context);
        assert!(s3.last_reported > s2.last_reported);
        assert!(changed.try_recv().is_none());
        assert_eq!(reported.recv().await.unwrap().data["entity_id"], "light.kitchen");

        std::thread::sleep(std::time::Duration::from_millis(2));
        // state changes -> all three move
        let s4 = sm.set(id.clone(), "on", attrs(json!({"b": 2})), Default::default()).unwrap();
        assert!(s4.last_changed > s3.last_changed);
        assert_eq!(s4.last_changed, s4.last_updated);

        std::thread::sleep(std::time::Duration::from_millis(2));
        // force_update with identical values -> treated as change
        let s5 = sm
            .set(id.clone(), "on", attrs(json!({"b": 2})), SetStateOptions { force_update: true, context: None })
            .unwrap();
        assert!(s5.last_changed > s4.last_changed);

        changed.recv().await.unwrap();
        changed.recv().await.unwrap();
        assert!(sm.remove(&id, None).is_some());
        let ev = changed.recv().await.unwrap();
        assert!(ev.data["new_state"].is_null());
        assert!(sm.get(&id).is_none());
    }

    #[test]
    fn json_shape_matches_ha() {
        let sm = StateMachine::new(EventBus::new());
        let s = sm
            .set(
                EntityId::new("sensor.t").unwrap(),
                "21.5",
                attrs(json!({"unit_of_measurement": "°C"})),
                Default::default(),
            )
            .unwrap();
        let v = serde_json::to_value(&*s).unwrap();
        let keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            ["entity_id", "state", "attributes", "last_changed", "last_reported", "last_updated", "context"]
        );
        assert_eq!(v["context"].as_object().unwrap().len(), 3);
    }

    #[test]
    fn an_unchanged_report_leaves_held_snapshots_alone() {
        let sm = StateMachine::new(EventBus::new());
        let id = EntityId::new("sensor.t").unwrap();
        let first = sm.set(id.clone(), "1", Attributes::new(), Default::default()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = sm.set(id.clone(), "1", Attributes::new(), Default::default()).unwrap();
        assert!(second.last_reported > first.last_reported, "the held snapshot kept its time");
        assert_eq!(sm.get(&id).unwrap().last_reported, second.last_reported);
        drop((first, second));
        std::thread::sleep(std::time::Duration::from_millis(2));
        let third = sm.set(id.clone(), "1", Attributes::new(), Default::default()).unwrap();
        assert_eq!(sm.get(&id).unwrap().last_reported, third.last_reported);
        assert_eq!(third.last_updated, third.last_changed);
    }

    #[test]
    fn rejects_long_state() {
        let sm = StateMachine::new(EventBus::new());
        let long = "x".repeat(256);
        assert!(sm.set(EntityId::new("sensor.t").unwrap(), long, Attributes::new(), Default::default()).is_err());
    }

    #[test]
    fn compressed_diff() {
        let sm = StateMachine::new(EventBus::new());
        let id = EntityId::new("light.k").unwrap();
        let a = sm.set(id.clone(), "off", attrs(json!({"x": 1, "y": 2})), Default::default()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = sm.set(id.clone(), "on", attrs(json!({"x": 1, "z": 3})), Default::default()).unwrap();
        let d = State::compressed_diff(&a, &b);
        assert_eq!(d["+"]["s"], "on");
        assert_eq!(d["+"]["a"], json!({"z": 3}));
        assert_eq!(d["-"]["a"], json!(["y"]));
        assert!(d["+"]["lc"].is_f64());
        assert!(d["+"]["c"].is_string());
        let c = a.as_compressed();
        assert!(c.get("lu").is_none());
        assert_eq!(c["s"], "off");
    }

    #[test]
    fn a_customized_name_and_icon_apply_to_every_write_and_go_cleanly() {
        let sm = StateMachine::new(EventBus::new());
        let id = EntityId::new("light.desk").unwrap();
        let own = || attrs(json!({"friendly_name": "Desk", "brightness": 10}));
        sm.set(id.clone(), "on", own(), Default::default()).unwrap();

        let c = Customize { name: Some("Reading lamp".into()), icon: Some("mdi:lamp".into()), disabled: false };
        sm.customize(&id, Some(c.clone()));
        let s = sm.get(&id).unwrap();
        assert_eq!(
            (&s.attributes["friendly_name"], &s.attributes["icon"]),
            (&json!("Reading lamp"), &json!("mdi:lamp"))
        );
        // The owner writes its own name again; the customization still wins.
        sm.set(id.clone(), "off", own(), Default::default()).unwrap();
        assert_eq!(sm.get(&id).unwrap().attributes["friendly_name"], "Reading lamp");
        // An owner write with nothing new is still only a report.
        let before = sm.get(&id).unwrap().last_updated;
        sm.set(id.clone(), "off", own(), Default::default()).unwrap();
        assert_eq!(sm.get(&id).unwrap().last_updated, before);

        sm.customize(&id, None);
        let s = sm.get(&id).unwrap();
        assert_eq!(s.attributes["friendly_name"], "Desk", "the owner's own name is back");
        assert!(s.attributes.get("icon").is_none());
        assert_eq!(s.state, "off");
    }

    #[test]
    fn a_disabled_entity_has_no_state() {
        let sm = StateMachine::new(EventBus::new());
        let id = EntityId::new("sensor.noisy").unwrap();
        sm.set(id.clone(), "1", Attributes::new(), Default::default()).unwrap();
        sm.customize(&id, Some(Customize { disabled: true, ..Default::default() }));
        assert!(sm.get(&id).is_none());
        sm.set(id.clone(), "2", Attributes::new(), Default::default()).unwrap();
        assert!(sm.get(&id).is_none(), "the owner's writes go nowhere");
        sm.customize(&id, None);
        sm.set(id.clone(), "3", Attributes::new(), Default::default()).unwrap();
        assert_eq!(sm.get(&id).unwrap().state, "3");
    }
}
