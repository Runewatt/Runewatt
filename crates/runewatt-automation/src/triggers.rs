//! Matching triggers against what happens on the bus.

use crate::eval::{in_range, in_zone, number_of, value_of};
use crate::model::{Trigger, TriggerKind, ZoneEvent};
use runewatt_core::{Context, Event, State};
use serde::Serialize;
use serde_json::{Map, Value};
use std::sync::Arc;
use std::time::Duration;

/// Looks up an entity's current state (zones, calendars).
pub type Look<'a> = &'a dyn Fn(&str) -> Option<Arc<State>>;

/// What started a run.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TriggerInfo {
    /// Index into `triggers` (`None` when started by hand).
    pub index: Option<usize>,
    /// The trigger's `id` (or its index as a string).
    pub id: Option<String>,
    /// `state`, `numeric_state`, `time`, `time_pattern`, `sun`, `event` or `manual`.
    pub kind: &'static str,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub entity_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub event_type: Option<String>,
    /// Context of the event that triggered, if any (the run's parent).
    #[serde(skip)]
    pub context: Option<Context>,
    /// More for templates' `trigger` variable: `from_state` / `to_state`, `event`, a webhook's
    /// `json` / `data` / `query`.
    #[serde(skip)]
    pub vars: Map<String, Value>,
}

impl TriggerInfo {
    pub fn manual(description: impl Into<String>) -> Self {
        Self {
            index: None,
            id: None,
            kind: "manual",
            description: description.into(),
            entity_id: None,
            from: None,
            to: None,
            event_type: None,
            context: None,
            vars: Map::new(),
        }
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The `trigger` variable templates see (HA's names: `platform`, `idx`, `from_state`, …).
    pub fn variable(&self) -> Value {
        let mut m = match self.to_json() {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        m.insert("platform".into(), Value::String(self.kind.to_owned()));
        if let Some(i) = self.index {
            m.insert("idx".into(), Value::String(i.to_string()));
        }
        for (k, v) in &self.vars {
            m.insert(k.clone(), v.clone());
        }
        Value::Object(m)
    }
}

fn state_json(s: Option<&State>) -> Value {
    s.and_then(|s| serde_json::to_value(s).ok()).unwrap_or(Value::Null)
}

/// `from_state` / `to_state` for a state change.
pub fn change_vars(ch: &Change) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("from_state".into(), state_json(ch.old.as_ref()));
    m.insert("to_state".into(), state_json(ch.new.as_ref()));
    m
}

/// The event an NFC tag's scan fires (Home Assistant's), which `tag` triggers watch.
pub const TAG_SCANNED: &str = "tag_scanned";
/// The event each change to a notification in the app fires, `{update_type, notification}`,
/// which `persistent_notification` triggers watch.
pub const PERSISTENT_NOTIFICATION: &str = "runewatt_persistent_notification";

pub fn kind_name(k: &TriggerKind) -> &'static str {
    match k {
        TriggerKind::State { .. } => "state",
        TriggerKind::NumericState { .. } => "numeric_state",
        TriggerKind::Time { .. } => "time",
        TriggerKind::TimePattern { .. } => "time_pattern",
        TriggerKind::Sun { .. } => "sun",
        TriggerKind::Event { .. } => "event",
        TriggerKind::Mqtt { .. } => "mqtt",
        TriggerKind::DeviceEvent { .. } => "device",
        TriggerKind::Tag { .. } => "tag",
        TriggerKind::Conversation { .. } => "conversation",
        TriggerKind::PersistentNotification { .. } => "persistent_notification",
        TriggerKind::Template { .. } => "template",
        TriggerKind::Webhook { .. } => "webhook",
        TriggerKind::Zone { .. } => "zone",
        TriggerKind::Calendar { .. } => "calendar",
    }
}

/// A `state_changed` event, parsed once for every trigger to look at.
pub struct Change {
    pub entity_id: String,
    pub old: Option<State>,
    pub new: Option<State>,
}

impl Change {
    pub fn from_event(ev: &Event) -> Option<Self> {
        if ev.event_type != runewatt_core::event_types::STATE_CHANGED {
            return None;
        }
        let entity_id = ev.data.get("entity_id")?.as_str()?.to_owned();
        let parse = |k: &str| {
            ev.data.get(k).filter(|v| !v.is_null()).and_then(|v| serde_json::from_value::<State>(v.clone()).ok())
        };
        Some(Self { entity_id, old: parse("old_state"), new: parse("new_state") })
    }
}

/// A trigger that matched. With `hold`, it fires only if what it saw lasts that long.
pub struct Hit {
    pub info: TriggerInfo,
    pub hold: Option<Duration>,
}

fn base(t: &Trigger, index: usize, description: String) -> TriggerInfo {
    TriggerInfo {
        index: Some(index),
        id: Some(t.id.clone()),
        kind: t.platform,
        description,
        entity_id: None,
        from: None,
        to: None,
        event_type: None,
        context: None,
        vars: Map::new(),
    }
}

/// A trigger's info, for the engine (template, webhook and clock triggers).
pub fn info_for(t: &Trigger, index: usize, description: String) -> TriggerInfo {
    base(t, index, description)
}

/// Does a state change (or event) set off this trigger? Only state, numeric_state, zone and
/// event triggers react to the bus; time-based ones are handled by the engine's clock.
pub fn match_event(t: &Trigger, index: usize, ev: &Event, change: Option<&Change>, look: Look<'_>) -> Option<Hit> {
    match &t.kind {
        TriggerKind::Zone { entity_ids, zone, event } => {
            let ch = change?;
            if !entity_ids.contains(&ch.entity_id) {
                return None;
            }
            let z = look(zone);
            let was = ch.old.as_ref().is_some_and(|s| in_zone(s, zone, z.as_deref()));
            let is = ch.new.as_ref().is_some_and(|s| in_zone(s, zone, z.as_deref()));
            let fired = match event {
                ZoneEvent::Enter => !was && is,
                ZoneEvent::Leave => was && !is,
            };
            if !fired {
                return None;
            }
            let verb = if *event == ZoneEvent::Enter { "entered" } else { "left" };
            let mut info = base(t, index, format!("{} {verb} {zone}", ch.entity_id));
            info.entity_id = Some(ch.entity_id.clone());
            info.from = ch.old.as_ref().map(|s| s.state.clone());
            info.to = ch.new.as_ref().map(|s| s.state.clone());
            info.context = Some(ev.context.clone());
            info.vars = change_vars(ch);
            info.vars.insert("zone".into(), state_json(z.as_deref()));
            info.vars.insert("event".into(), Value::String(event.as_str().into()));
            Some(Hit { info, hold: None })
        }
        TriggerKind::State { entity_ids, attribute, from, to, r#for } => {
            let ch = change?;
            if !entity_ids.contains(&ch.entity_id) {
                return None;
            }
            let attr = attribute.as_deref();
            let ov = ch.old.as_ref().and_then(|s| value_of(s, attr));
            let nv = ch.new.as_ref().and_then(|s| value_of(s, attr));
            // State-value changes only (an attribute update with the same state isn't one),
            // unless the trigger watches an attribute.
            if ov == nv || !from.accepts(ov.as_deref()) || !to.accepts(nv.as_deref()) {
                return None;
            }
            let what = attr.map(|a| format!("{} {a}", ch.entity_id)).unwrap_or_else(|| ch.entity_id.clone());
            let show = |v: &Option<String>| v.clone().unwrap_or_else(|| "nothing".into());
            let mut info = base(t, index, format!("{what} changed from {} to {}", show(&ov), show(&nv)));
            info.entity_id = Some(ch.entity_id.clone());
            info.from = ov;
            info.to = nv;
            info.context = Some(ev.context.clone());
            info.vars = change_vars(ch);
            if let Some(a) = attr {
                info.vars.insert("attribute".into(), Value::String(a.to_owned()));
            }
            Some(Hit { info, hold: *r#for })
        }
        TriggerKind::NumericState { entity_ids, attribute, above, below, r#for } => {
            let ch = change?;
            if !entity_ids.contains(&ch.entity_id) {
                return None;
            }
            let attr = attribute.as_deref();
            let nv = ch.new.as_ref().and_then(|s| number_of(s, attr))?;
            let was_in = ch.old.as_ref().and_then(|s| number_of(s, attr)).is_some_and(|o| in_range(o, *above, *below));
            if was_in || !in_range(nv, *above, *below) {
                return None;
            }
            let range = match (above, below) {
                (Some(a), Some(b)) => format!("between {a} and {b}"),
                (Some(a), None) => format!("above {a}"),
                (None, Some(b)) => format!("below {b}"),
                (None, None) => String::new(),
            };
            let mut info = base(t, index, format!("{} went {range} ({nv})", ch.entity_id));
            info.entity_id = Some(ch.entity_id.clone());
            info.from = ch.old.as_ref().and_then(|s| value_of(s, attr));
            info.to = ch.new.as_ref().and_then(|s| value_of(s, attr));
            info.context = Some(ev.context.clone());
            info.vars = change_vars(ch);
            Some(Hit { info, hold: *r#for })
        }
        TriggerKind::Mqtt { topic, payload, value_template, .. } => {
            if ev.event_type != crate::mqtt::MESSAGE || ev.data.get("retained").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let received_topic = ev.data.get("topic")?.as_str()?;
            let received = ev.data.get("payload")?.as_str()?;
            if !crate::mqtt::matches(topic, received_topic) || received.len() > 16 * 1024 {
                return None;
            }
            let compared = match value_template {
                Some(template) => crate::mqtt::value(template, received)?,
                None => received.to_string(),
            };
            if payload.as_ref().is_some_and(|p| p != &compared) {
                return None;
            }
            let mut info = base(t, index, format!("MQTT message on {received_topic}"));
            info.event_type = Some(ev.event_type.clone());
            info.context = Some(ev.context.clone());
            info.vars.insert("topic".into(), Value::String(received_topic.into()));
            info.vars.insert("payload".into(), Value::String(received.into()));
            info.vars.insert("payload_json".into(), serde_json::from_str(received).unwrap_or(Value::Null));
            info.vars.insert("qos".into(), ev.data.get("qos").cloned().unwrap_or(Value::from(0)));
            Some(Hit { info, hold: None })
        }
        TriggerKind::DeviceEvent { device_id, definition } => {
            if ev.event_type != runewatt_core::device_triggers::EVENT
                || !runewatt_core::device_triggers::names_device(&ev.data, device_id)
                || runewatt_core::device_triggers::Definition::from_value(&ev.data).as_ref() != Some(definition)
            {
                return None;
            }
            let entity = ev.data.get("entity_id").and_then(Value::as_str)?;
            let mut info =
                base(t, index, format!("{} {} on device {device_id}", definition.subtype, definition.trigger_type));
            info.entity_id = Some(entity.to_owned());
            info.event_type = Some(ev.event_type.clone());
            info.context = Some(ev.context.clone());
            for key in ["device_id", "domain", "type", "subtype", "topic", "payload", "payload_json", "qos"] {
                if let Some(v) = ev.data.get(key) {
                    info.vars.insert(key.into(), v.clone());
                }
            }
            info.vars.insert("event".into(), serde_json::json!({"event_type":ev.event_type,"data":ev.data,"time_fired":ev.time_fired,"context":ev.context}));
            Some(Hit { info, hold: None })
        }
        TriggerKind::Event { event_types, event_data } => {
            if !event_types.contains(&ev.event_type) {
                return None;
            }
            if !event_data.iter().all(|(k, v)| ev.data.get(k) == Some(v)) {
                return None;
            }
            let mut info = base(t, index, format!("{} fired", ev.event_type));
            info.event_type = Some(ev.event_type.clone());
            info.context = Some(ev.context.clone());
            info.vars.insert("event".into(), serde_json::json!({"event_type": ev.event_type, "data": ev.data, "time_fired": ev.time_fired, "context": ev.context}));
            Some(Hit { info, hold: None })
        }
        TriggerKind::Tag { tag_ids, device_ids } => {
            if ev.event_type != TAG_SCANNED {
                return None;
            }
            let tag = ev.data.get("tag_id").and_then(Value::as_str)?;
            let device = ev.data.get("device_id").and_then(Value::as_str);
            if !tag_ids.iter().any(|t| t == tag)
                || !(device_ids.is_empty() || device.is_some_and(|d| device_ids.iter().any(|x| x == d)))
            {
                return None;
            }
            let mut info = base(t, index, format!("tag {tag} scanned"));
            info.event_type = Some(ev.event_type.clone());
            info.context = Some(ev.context.clone());
            // As Home Assistant's: trigger.tag_id, trigger.device_id and trigger.event.
            info.vars.insert("tag_id".into(), Value::String(tag.to_owned()));
            info.vars.insert("device_id".into(), device.map_or(Value::Null, |d| Value::String(d.to_owned())));
            info.vars.insert("event".into(), serde_json::json!({"event_type": ev.event_type, "data": ev.data, "time_fired": ev.time_fired, "context": ev.context}));
            Some(Hit { info, hold: None })
        }
        TriggerKind::PersistentNotification { notification_id, update_types } => {
            if ev.event_type != PERSISTENT_NOTIFICATION {
                return None;
            }
            let update = ev.data.get("update_type").and_then(Value::as_str)?;
            let note = ev.data.get("notification")?;
            let id = note.get("notification_id").and_then(Value::as_str)?;
            if notification_id.as_deref().is_some_and(|want| want != id)
                || !(update_types.is_empty() || update_types.iter().any(|u| u == update))
            {
                return None;
            }
            let mut info = base(t, index, format!("notification {id} {update}"));
            info.event_type = Some(ev.event_type.clone());
            info.context = Some(ev.context.clone());
            // As Home Assistant's: trigger.update_type and trigger.notification.
            info.vars.insert("update_type".into(), Value::String(update.to_owned()));
            info.vars.insert("notification".into(), note.clone());
            Some(Hit { info, hold: None })
        }
        _ => None,
    }
}

/// While a `for` timer runs: does this change keep the trigger's condition true?
/// (`state` with `to`: the new value still matches it; `state` without `to`: the value hasn't
/// changed at all; `numeric_state`: still in range.)
pub fn still_holds(t: &Trigger, started_value: Option<&str>, ch: &Change) -> bool {
    match &t.kind {
        TriggerKind::State { attribute, to, .. } => {
            let nv = ch.new.as_ref().and_then(|s| value_of(s, attribute.as_deref()));
            if to.is_any() { nv.as_deref() == started_value } else { to.accepts(nv.as_deref()) }
        }
        TriggerKind::NumericState { attribute, above, below, .. } => ch
            .new
            .as_ref()
            .and_then(|s| number_of(s, attribute.as_deref()))
            .is_some_and(|n| in_range(n, *above, *below)),
        _ => true,
    }
}

/// For the trace of a dry run: a trigger as if it had fired with these values.
pub fn simulated(
    t: &Trigger,
    index: usize,
    entity_id: Option<String>,
    from: Option<String>,
    to: Option<String>,
    event_data: Option<&Value>,
) -> TriggerInfo {
    let mut info = base(t, index, String::new());
    match &t.kind {
        TriggerKind::State { entity_ids, .. } | TriggerKind::NumericState { entity_ids, .. } => {
            let e = entity_id.or_else(|| entity_ids.first().cloned());
            info.description = format!(
                "{} changed from {} to {} (simulated)",
                e.clone().unwrap_or_default(),
                from.clone().unwrap_or_else(|| "?".into()),
                to.clone().unwrap_or_else(|| "?".into())
            );
            info.entity_id = e;
            info.from = from;
            info.to = to;
        }
        TriggerKind::Mqtt { topic, payload, .. } => {
            let topic = event_data.and_then(|d| d.get("topic")).and_then(Value::as_str).unwrap_or(topic);
            let payload =
                event_data.and_then(|d| d.get("payload")).and_then(Value::as_str).or(payload.as_deref()).unwrap_or("");
            info.description = format!("MQTT message on {topic} (simulated)");
            info.event_type = Some(crate::mqtt::MESSAGE.into());
            info.vars.insert("topic".into(), Value::String(topic.into()));
            info.vars.insert("payload".into(), Value::String(payload.into()));
            info.vars.insert("payload_json".into(), serde_json::from_str(payload).unwrap_or(Value::Null));
            info.vars.insert("qos".into(), Value::from(0));
        }
        TriggerKind::DeviceEvent { device_id, definition } => {
            info.event_type = Some(runewatt_core::device_triggers::EVENT.into());
            info.description =
                format!("{} {} on device {device_id} (simulated)", definition.subtype, definition.trigger_type);
            info.vars.insert("device_id".into(), Value::String(device_id.clone()));
            info.vars.insert("domain".into(), Value::String(definition.domain.clone()));
            info.vars.insert("type".into(), Value::String(definition.trigger_type.clone()));
            info.vars.insert("subtype".into(), Value::String(definition.subtype.clone()));
            for key in ["topic", "payload", "payload_json", "qos"] {
                if let Some(v) = event_data.and_then(|d| d.get(key)) {
                    info.vars.insert(key.into(), v.clone());
                }
            }
        }
        TriggerKind::Event { event_types, .. } => {
            info.event_type = event_types.first().cloned();
            info.description = format!(
                "{} fired (simulated){}",
                event_types.first().cloned().unwrap_or_default(),
                event_data.map(|d| format!(" with {d}")).unwrap_or_default()
            );
            info.vars.insert("event".into(), serde_json::json!({"event_type": info.event_type, "data": event_data.cloned().unwrap_or(Value::Object(Map::new()))}));
        }
        TriggerKind::Tag { tag_ids, .. } => {
            let tag = event_data.and_then(|d| d.get("tag_id")).and_then(Value::as_str).map(str::to_owned);
            let tag = tag.or_else(|| tag_ids.first().cloned()).unwrap_or_default();
            info.event_type = Some(TAG_SCANNED.into());
            info.description = format!("tag {tag} scanned (simulated)");
            info.vars.insert("tag_id".into(), Value::String(tag.clone()));
            info.vars.insert("device_id".into(), Value::Null);
            info.vars.insert("event".into(), serde_json::json!({"event_type": TAG_SCANNED, "data": {"tag_id": tag}}));
        }
        TriggerKind::PersistentNotification { notification_id, update_types } => {
            let given = event_data.and_then(|d| d.get("notification")).cloned();
            let id = given
                .as_ref()
                .and_then(|n| n.get("notification_id"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| notification_id.clone())
                .unwrap_or_else(|| "simulated".into());
            let update = event_data
                .and_then(|d| d.get("update_type"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| update_types.first().cloned())
                .unwrap_or_else(|| "added".into());
            info.event_type = Some(PERSISTENT_NOTIFICATION.into());
            info.description = format!("notification {id} {update} (simulated)");
            info.vars.insert("update_type".into(), Value::String(update));
            info.vars.insert(
                "notification".into(),
                given.unwrap_or_else(|| serde_json::json!({"notification_id": id, "title": null, "message": ""})),
            );
        }
        TriggerKind::Conversation { commands } => {
            let sentence = event_data.and_then(|d| d.get("sentence")).and_then(Value::as_str).map(str::to_owned);
            let sentence = sentence.or_else(|| commands.first().cloned()).unwrap_or_default();
            info.description = format!("“{sentence}” said (simulated)");
            info.vars.insert("sentence".into(), Value::String(sentence.clone()));
            info.vars.insert("user_input".into(), serde_json::json!({"text": sentence}));
            info.vars.insert(
                "slots".into(),
                event_data.and_then(|d| d.get("slots")).cloned().unwrap_or(Value::Object(Map::new())),
            );
            info.vars.insert("details".into(), Value::Object(Map::new()));
            info.vars.insert("device_id".into(), Value::Null);
            info.vars.insert("satellite_id".into(), Value::Null);
        }
        TriggerKind::Template { .. } => {
            info.entity_id = entity_id;
            info.from = from;
            info.to = to;
            info.description = "the template became true (simulated)".into();
        }
        TriggerKind::Webhook { webhook_id, .. } => {
            let body = event_data.cloned().unwrap_or(Value::Object(Map::new()));
            info.description = format!("webhook {webhook_id} called (simulated)");
            info.vars.insert("webhook_id".into(), Value::String(webhook_id.clone()));
            info.vars.insert("json".into(), body.clone());
            info.vars.insert("data".into(), body);
            info.vars.insert("query".into(), Value::Object(Map::new()));
        }
        TriggerKind::Zone { entity_ids, zone, event } => {
            let e = entity_id.or_else(|| entity_ids.first().cloned());
            info.description = format!(
                "{} {} {zone} (simulated)",
                e.clone().unwrap_or_default(),
                if *event == ZoneEvent::Enter { "entered" } else { "left" }
            );
            info.entity_id = e;
            info.from = from;
            info.to = to;
            info.vars.insert("event".into(), Value::String(event.as_str().into()));
        }
        TriggerKind::Calendar { entity_id, event, .. } => {
            info.entity_id = Some(entity_id.clone());
            info.description = format!("an event on {entity_id} {}s (simulated)", event.as_str());
            info.vars.insert("event".into(), Value::String(event.as_str().into()));
            info.vars.insert("calendar_event".into(), event_data.cloned().unwrap_or(Value::Object(Map::new())));
        }
        TriggerKind::Time { at, entities } => match (at.first(), entities.first()) {
            (None, Some(e)) => {
                info.entity_id = Some(e.entity_id.clone());
                info.description = format!("time set in {} (simulated)", e.entity_id);
                info.vars.insert("entity_id".into(), Value::String(e.entity_id.clone()));
            }
            (t, _) => {
                info.description =
                    format!("time {} (simulated)", t.map(|t| t.format("%H:%M:%S").to_string()).unwrap_or_default());
            }
        },
        TriggerKind::TimePattern { .. } => info.description = "time pattern (simulated)".into(),
        TriggerKind::Sun { event, offset } => {
            info.description = format!(
                "{}{} (simulated)",
                event.as_str(),
                if *offset != 0 { format!(" {offset:+}s") } else { String::new() }
            );
        }
    }
    info
}
