//! The event bus.

use crate::{Context, time};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::broadcast;

/// Well-known HA event types.
pub mod event_types {
    pub const STATE_CHANGED: &str = "state_changed";
    pub const STATE_REPORTED: &str = "state_reported";
    pub const CALL_SERVICE: &str = "call_service";
    pub const SERVICE_REGISTERED: &str = "service_registered";
    pub const SERVICE_REMOVED: &str = "service_removed";
    pub const COMPONENT_LOADED: &str = "component_loaded";
    pub const CORE_CONFIG_UPDATED: &str = "core_config_updated";
    pub const HOMEASSISTANT_START: &str = "homeassistant_start";
    pub const HOMEASSISTANT_STARTED: &str = "homeassistant_started";
    pub const HOMEASSISTANT_STOP: &str = "homeassistant_stop";
    pub const ENTITY_REGISTRY_UPDATED: &str = "entity_registry_updated";
    pub const DEVICE_REGISTRY_UPDATED: &str = "device_registry_updated";
    pub const AREA_REGISTRY_UPDATED: &str = "area_registry_updated";
    /// Pseudo type meaning "all events" (HA `MATCH_ALL`).
    pub const MATCH_ALL: &str = "*";

    /// Home Assistant's event names with British spelling, each with the US spelling Runewatt
    /// also accepts. Events carry Home Assistant's name, so its clients and automations work
    /// unchanged; firing, subscribing to or triggering on the alias means the same event.
    pub const ALIASES: &[(&str, &str)] = &[("timer.canceled", "timer.cancelled")];

    /// Home Assistant's name for `event_type`: `timer.canceled` is `timer.cancelled`.
    pub fn canonical(event_type: &str) -> &str {
        ALIASES.iter().find(|(alias, _)| *alias == event_type).map_or(event_type, |(_, name)| name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum EventOrigin {
    Local,
    Remote,
}

/// An event as serialized by HA: `{event_type, data, origin, time_fired, context}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub event_type: String,
    pub data: Value,
    pub origin: EventOrigin,
    #[serde(with = "time::serde_iso")]
    pub time_fired: DateTime<Utc>,
    pub context: Context,
    /// For `call_service` events fired by the service registry: the entity ids the call resolved
    /// to (after expanding `area_id` / `device_id` / `all`), so subscribers can be filtered on what
    /// the call actually touched. `None` for every other event, including `call_service` events
    /// fired by hand. Never serialized: the wire format stays exactly HA's.
    #[serde(skip)]
    pub resolved_targets: Option<Vec<crate::EntityId>>,
}

impl Event {
    pub fn new(event_type: impl Into<String>, data: Value, context: Context) -> Self {
        let event_type = event_type.into();
        Self {
            event_type: match event_types::canonical(&event_type) {
                name if name != event_type => name.to_owned(),
                _ => event_type,
            },
            data,
            origin: EventOrigin::Local,
            time_fired: time::now(),
            context,
            resolved_targets: None,
        }
    }
}

const BUS_CAPACITY: usize = 8192;

/// A multi-producer, multi-consumer event bus.
///
/// Subscribers receive `Arc<Event>`s; filtering by type happens on the receiving side, so a
/// slow subscriber only hurts itself (it observes a lag and skips events).
#[derive(Clone)]
pub struct EventBus {
    inner: Arc<BusInner>,
}

struct BusInner {
    tx: broadcast::Sender<Arc<Event>>,
    listeners: Mutex<HashMap<String, usize>>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(BUS_CAPACITY);
        Self { inner: Arc::new(BusInner { tx, listeners: Mutex::new(HashMap::new()) }) }
    }

    /// Fire a fully formed event.
    pub fn fire_event(&self, event: Event) -> Arc<Event> {
        let event = Arc::new(event);
        tracing::trace!(event_type = %event.event_type, "fire");
        // An error just means there are no subscribers.
        let _ = self.inner.tx.send(event.clone());
        event
    }

    /// Fire an event of `event_type` with `data` in `context`.
    pub fn fire(&self, event_type: impl Into<String>, data: Value, context: Context) -> Arc<Event> {
        self.fire_event(Event::new(event_type, data, context))
    }

    /// Subscribe to one event type, or to everything with `None` / `Some("*")`.
    pub fn subscribe(&self, event_type: Option<&str>) -> Subscription {
        let filter = event_type.filter(|t| *t != event_types::MATCH_ALL).map(|t| event_types::canonical(t).to_owned());
        let key = filter.clone().unwrap_or_else(|| event_types::MATCH_ALL.to_owned());
        *self.inner.listeners.lock().entry(key.clone()).or_default() += 1;
        Subscription { rx: self.inner.tx.subscribe(), filter, key, bus: self.inner.clone() }
    }

    /// Whether a subscription would receive an event of `event_type`: one to that type, or one
    /// to everything when match-all subscribers get it. Lets a producer skip building an event
    /// nobody hears (`state_reported` on every unchanged report).
    pub fn has_listeners(&self, event_type: &str) -> bool {
        let t = event_types::canonical(event_type);
        let l = self.inner.listeners.lock();
        l.contains_key(t) || (!EXCLUDED_FROM_MATCH_ALL.contains(&t) && l.contains_key(event_types::MATCH_ALL))
    }

    /// Listener counts per event type (`*` = all), as returned by `GET /api/events`.
    pub fn listeners(&self) -> HashMap<String, usize> {
        self.inner.listeners.lock().clone()
    }
}

/// A live subscription; dropping it unsubscribes.
pub struct Subscription {
    rx: broadcast::Receiver<Arc<Event>>,
    filter: Option<String>,
    key: String,
    bus: Arc<BusInner>,
}

/// Event types a match-all (`*`) subscriber does not receive, as in HA
/// (`EVENTS_EXCLUDED_FROM_MATCH_ALL`): they must be subscribed to by name.
pub const EXCLUDED_FROM_MATCH_ALL: &[&str] = &["state_reported", "homeassistant_close"];

impl Subscription {
    fn matches(&self, ev: &Event) -> bool {
        match self.filter.as_deref() {
            Some(f) => f == ev.event_type,
            None => !EXCLUDED_FROM_MATCH_ALL.contains(&ev.event_type.as_str()),
        }
    }

    /// Wait for the next matching event. Returns `None` only when the bus is gone.
    pub async fn recv(&mut self) -> Option<Arc<Event>> {
        loop {
            match self.rx.recv().await {
                Ok(ev) => {
                    if self.matches(&ev) {
                        return Some(ev);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(skipped = n, filter = ?self.filter, "event subscriber lagged");
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }

    /// Non-blocking receive of an already-queued matching event.
    pub fn try_recv(&mut self) -> Option<Arc<Event>> {
        loop {
            match self.rx.try_recv() {
                Ok(ev) if self.matches(&ev) => return Some(ev),
                Ok(_) => continue,
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    }

    pub fn event_type(&self) -> Option<&str> {
        self.filter.as_deref()
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut l = self.bus.listeners.lock();
        if let Some(n) = l.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                l.remove(&self.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn filtering_and_counts() {
        let bus = EventBus::new();
        let mut all = bus.subscribe(None);
        let mut foo = bus.subscribe(Some("foo"));
        assert_eq!(bus.listeners().get("foo"), Some(&1));
        assert_eq!(bus.listeners().get("*"), Some(&1));
        bus.fire("bar", json!({"x": 1}), Context::new());
        bus.fire("foo", json!({"y": 2}), Context::new());
        assert_eq!(all.recv().await.unwrap().event_type, "bar");
        assert_eq!(all.recv().await.unwrap().event_type, "foo");
        let ev = foo.recv().await.unwrap();
        assert_eq!(ev.data, json!({"y": 2}));
        drop(foo);
        assert_eq!(bus.listeners().get("foo"), None);
    }

    /// Review F2: `state_reported` is not delivered to match-all subscribers (HA excludes it).
    #[tokio::test]
    async fn match_all_excludes_state_reported() {
        let bus = EventBus::new();
        let mut all = bus.subscribe(None);
        let mut reported = bus.subscribe(Some("state_reported"));
        bus.fire("state_reported", json!({}), Context::new());
        bus.fire("after", json!({}), Context::new());
        assert_eq!(all.recv().await.unwrap().event_type, "after");
        assert_eq!(reported.recv().await.unwrap().event_type, "state_reported");
    }

    #[test]
    fn has_listeners_follows_subscriptions() {
        let bus = EventBus::new();
        assert!(!bus.has_listeners("foo"));
        let all = bus.subscribe(None);
        assert!(bus.has_listeners("foo"));
        assert!(!bus.has_listeners("state_reported"), "match-all doesn't get it");
        let reported = bus.subscribe(Some("state_reported"));
        assert!(bus.has_listeners("state_reported"));
        drop((all, reported));
        assert!(!bus.has_listeners("foo") && !bus.has_listeners("state_reported"));
        let _ha = bus.subscribe(Some("timer.cancelled"));
        assert!(bus.has_listeners("timer.canceled"));
    }

    /// Home Assistant spells it `timer.cancelled`; `timer.canceled` is the same event.
    #[tokio::test]
    async fn us_spelling_is_an_alias_of_home_assistants() {
        let bus = EventBus::new();
        let mut us = bus.subscribe(Some("timer.canceled"));
        let mut ha = bus.subscribe(Some("timer.cancelled"));
        assert_eq!(bus.listeners().get("timer.cancelled"), Some(&2));
        bus.fire("timer.cancelled", json!({"n": 1}), Context::new());
        bus.fire("timer.canceled", json!({"n": 2}), Context::new());
        for sub in [&mut us, &mut ha] {
            for n in [1, 2] {
                let ev = sub.recv().await.unwrap();
                assert_eq!((ev.event_type.as_str(), &ev.data), ("timer.cancelled", &json!({"n": n})));
            }
        }
        assert_eq!(event_types::canonical("doorbell"), "doorbell");
    }

    #[test]
    fn event_json_shape() {
        let ev = Event::new("test", json!({"a": 1}), Context::new());
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["origin"], "LOCAL");
        assert!(v["time_fired"].as_str().unwrap().ends_with("+00:00"));
        assert!(v["context"]["parent_id"].is_null());
    }
}
