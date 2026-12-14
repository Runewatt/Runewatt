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
    pub const FLOOR_REGISTRY_UPDATED: &str = "floor_registry_updated";
    pub const LABEL_REGISTRY_UPDATED: &str = "label_registry_updated";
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

/// How many events a match-all subscriber, or one to the busiest types, may fall behind before
/// it skips some.
const BUS_CAPACITY: usize = 8192;
/// The same for every other event type: a subscriber's queue holds only its own type.
const TYPE_CAPACITY: usize = 1024;

/// The types subscribers get the most of, given the larger queue.
const BUSY_TYPES: &[&str] = &[event_types::STATE_CHANGED, event_types::STATE_REPORTED, event_types::CALL_SERVICE];

/// A multi-producer, multi-consumer event bus.
///
/// Subscribers receive `Arc<Event>`s. Each subscribed event type has its own channel, and
/// match-all subscribers share one, so a subscriber wakes only for the events it asked for. A
/// slow subscriber only hurts itself (it observes a lag and skips events). Every channel is
/// sent to under one lock, so all subscribers see events in the same order.
#[derive(Clone)]
pub struct EventBus {
    inner: Arc<BusInner>,
}

struct BusInner {
    /// The channel for each event type someone subscribed to (`*` for match-all), and how
    /// many subscriptions it has. A channel goes when its last subscription does.
    topics: Mutex<HashMap<String, Topic>>,
}

struct Topic {
    tx: broadcast::Sender<Arc<Event>>,
    subscribers: usize,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        Self { inner: Arc::new(BusInner { topics: Mutex::new(HashMap::new()) }) }
    }

    /// Fire a fully formed event.
    pub fn fire_event(&self, event: Event) -> Arc<Event> {
        let event = Arc::new(event);
        tracing::trace!(event_type = %event.event_type, "fire");
        let topics = self.inner.topics.lock();
        // An error just means there are no subscribers.
        if let Some(t) = topics.get(event.event_type.as_str()) {
            let _ = t.tx.send(event.clone());
        }
        if !EXCLUDED_FROM_MATCH_ALL.contains(&event.event_type.as_str())
            && let Some(t) = topics.get(event_types::MATCH_ALL)
        {
            let _ = t.tx.send(event.clone());
        }
        drop(topics);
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
        let mut topics = self.inner.topics.lock();
        let topic = topics.entry(key.clone()).or_insert_with(|| {
            let busy = key == event_types::MATCH_ALL || BUSY_TYPES.contains(&key.as_str());
            Topic { tx: broadcast::channel(if busy { BUS_CAPACITY } else { TYPE_CAPACITY }).0, subscribers: 0 }
        });
        topic.subscribers += 1;
        let rx = topic.tx.subscribe();
        drop(topics);
        Subscription { rx, filter, key, bus: self.inner.clone() }
    }

    /// Whether a subscription would receive an event of `event_type`: one to that type, or one
    /// to everything when match-all subscribers get it. Lets a producer skip building an event
    /// nobody hears (`state_reported` on every unchanged report).
    pub fn has_listeners(&self, event_type: &str) -> bool {
        let t = event_types::canonical(event_type);
        let l = self.inner.topics.lock();
        l.contains_key(t) || (!EXCLUDED_FROM_MATCH_ALL.contains(&t) && l.contains_key(event_types::MATCH_ALL))
    }

    /// Listener counts per event type (`*` = all), as returned by `GET /api/events`.
    pub fn listeners(&self) -> HashMap<String, usize> {
        self.inner.topics.lock().iter().map(|(k, t)| (k.clone(), t.subscribers)).collect()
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
    /// Wait for the next matching event. Returns `None` only when the bus is gone.
    pub async fn recv(&mut self) -> Option<Arc<Event>> {
        loop {
            match self.rx.recv().await {
                Ok(ev) => return Some(ev),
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
                Ok(ev) => return Some(ev),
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
        let mut l = self.bus.topics.lock();
        if let Some(t) = l.get_mut(&self.key) {
            t.subscribers -= 1;
            if t.subscribers == 0 {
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

    /// A subscriber to one type is sent only that type: a stream of other events queues
    /// nothing for it (so it never wakes for them), and a match-all subscriber gets them all.
    #[tokio::test]
    async fn a_subscriber_is_sent_only_its_type() {
        let bus = EventBus::new();
        let mut all = bus.subscribe(None);
        let mut foo = bus.subscribe(Some("foo"));
        let mut changed = bus.subscribe(Some(event_types::STATE_CHANGED));
        for n in 0..100 {
            bus.fire(event_types::STATE_CHANGED, json!({"n": n}), Context::new());
        }
        bus.fire("foo", json!({}), Context::new());
        bus.fire("state_reported", json!({}), Context::new());
        assert_eq!(foo.rx.len(), 1, "only its own event is queued for it");
        assert_eq!(changed.rx.len(), 100);
        assert_eq!(all.rx.len(), 101, "everything but state_reported");
        assert_eq!(foo.recv().await.unwrap().event_type, "foo");
        assert!(foo.try_recv().is_none());
        // Every subscriber sees events in the order they were fired.
        for n in 0..100 {
            assert_eq!(changed.recv().await.unwrap().data, json!({"n": n}));
            assert_eq!(all.recv().await.unwrap().data, json!({"n": n}));
        }
        assert_eq!(all.recv().await.unwrap().event_type, "foo");
        assert!(all.try_recv().is_none());
        // A type's channel goes with its last subscriber, and comes back with the next.
        drop(foo);
        assert!(!bus.inner.topics.lock().contains_key("foo"));
        bus.fire("foo", json!({}), Context::new());
        let mut foo = bus.subscribe(Some("foo"));
        bus.fire("foo", json!({"after": true}), Context::new());
        assert_eq!(foo.recv().await.unwrap().data, json!({"after": true}));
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
