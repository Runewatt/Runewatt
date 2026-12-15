//! What a limited token or a plugin may see of an event (WebSocket `subscribe_events`, and a
//! plugin's event subscriptions). Both go through [`filter_event`] as a [`Viewer`], so the rules
//! can't drift apart.
//!
//! Admins see every event unchanged. Everyone else gets an event only when everything it is
//! *about* is readable, and `call_service` payloads always lose secret-looking keys (`code`,
//! `pin`, `password`, …) for non-admins. So hearing state changes or actions reveals nothing
//! that reading the same entities doesn't, which is why those subscriptions are low risk:
//!
//! | Event type | Rule for non-admin tokens and plugins |
//! |---|---|
//! | `state_changed`, `state_reported` | `entity_id` readable |
//! | `call_service` | every entity the call *resolved to* readable (area/device/`all` expanded at fire time); target-less calls only for tokens that read every entity; secrets stripped |
//! | `entity_registry_updated` | `registry:read`, or `entity_id` (and `old_entity_id`) readable |
//! | `device_registry_updated` | `registry:read`, or the device has a readable entity |
//! | `area_registry_updated` | `registry:read`, or the area holds a readable entity |
//! | `floor_registry_updated` | `registry:read`, or the floor has such an area |
//! | `label_registry_updated` | `registry:read`, or the label is on a readable entity, its device or its area |
//! | HA's harmless "refetch" signals (`service_registered`, `core_config_updated`, …, `homeassistant_*`) | delivered |
//! | anything else (plugin events, automations, …) | default deny: only for viewers that read every entity, or that subscribed to the type specifically (not with `*`); any `entity_id` in the data must still be readable |
//!
//! A plugin reads the entities it owns and the ones its `entities:read` grants cover. It has no
//! `registry:read`.

use crate::scope::{Scope, ScopeSet};
use runewatt_core::{Event, Runewatt, event_types as et};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Keys never shown to non-admins in `call_service` service data, at any depth.
pub const SECRET_KEYS: &[&str] =
    &["code", "pin", "password", "passcode", "secret", "token", "access_token", "api_key", "apikey", "key"];

/// Event types that carry no entity data: "something changed, refetch".
const SIGNAL_EVENTS: &[&str] = &[
    "component_loaded",
    "core_config_updated",
    "lovelace_updated",
    "panels_updated",
    "persistent_notifications_updated",
    "service_registered",
    "service_removed",
    "themes_updated",
    "homeassistant_start",
    "homeassistant_started",
    "homeassistant_stop",
    "homeassistant_final_write",
    "homeassistant_close",
];

/// Who an event is being filtered for: a token's scopes, or a plugin's grants.
pub trait Viewer {
    /// Sees every event unchanged.
    fn is_admin(&self) -> bool {
        false
    }
    fn can_read_entity(&self, entity_id: &str) -> bool;
    fn reads_all_entities(&self) -> bool;
    fn reads_registry(&self) -> bool;
    /// Subscribed to `event_type` by name or a narrow pattern, not with `*`.
    fn subscribed_specifically(&self, event_type: &str) -> bool;
    /// Take out of a state (as JSON) what this viewer may not see of it: a share link's
    /// positions ([`ScopeSet::hides_position`]).
    fn redact_state(&self, _entity_id: &str, _state: &mut Value) {}
}

impl Viewer for ScopeSet {
    fn is_admin(&self) -> bool {
        ScopeSet::is_admin(self)
    }
    fn can_read_entity(&self, entity_id: &str) -> bool {
        ScopeSet::can_read_entity(self, entity_id)
    }
    fn reads_all_entities(&self) -> bool {
        ScopeSet::reads_all_entities(self)
    }
    fn reads_registry(&self) -> bool {
        ScopeSet::reads_registry(self)
    }
    fn subscribed_specifically(&self, event_type: &str) -> bool {
        self.scopes()
            .iter()
            .any(|s| matches!(s, Scope::EventsSubscribe(g) if !g.is_everything() && g.matches(event_type)))
    }
    fn redact_state(&self, entity_id: &str, state: &mut Value) {
        self.redact_state_json(entity_id, state);
    }
}

/// The JSON to send for `ev`, or `None` if this viewer may not see it.
pub fn filter_event(scopes: &dyn Viewer, runewatt: &Runewatt, ev: &Event) -> Option<Value> {
    if scopes.is_admin() {
        return Some(json!(ev));
    }
    let data = &ev.data;
    let visible = match ev.event_type.as_str() {
        et::STATE_CHANGED | et::STATE_REPORTED => entity_field_ok(scopes, data.get("entity_id"), false),
        et::CALL_SERVICE => call_service_visible(scopes, ev),
        et::ENTITY_REGISTRY_UPDATED => {
            scopes.reads_registry()
                || (entity_field_ok(scopes, data.get("entity_id"), false)
                    && entity_field_ok(scopes, data.get("old_entity_id"), true))
        }
        et::DEVICE_REGISTRY_UPDATED => {
            scopes.reads_registry()
                || data
                    .get("device_id")
                    .and_then(Value::as_str)
                    .is_some_and(|d| device_has_readable_entity(scopes, runewatt, d))
        }
        et::AREA_REGISTRY_UPDATED => {
            scopes.reads_registry()
                || data
                    .get("area_id")
                    .and_then(Value::as_str)
                    .is_some_and(|a| visible_area_ids(runewatt, scopes).contains(a))
        }
        et::FLOOR_REGISTRY_UPDATED => {
            scopes.reads_registry()
                || data
                    .get("floor_id")
                    .and_then(Value::as_str)
                    .is_some_and(|f| visible_floor_ids(runewatt, scopes).contains(f))
        }
        et::LABEL_REGISTRY_UPDATED => {
            scopes.reads_registry()
                || data
                    .get("label_id")
                    .and_then(Value::as_str)
                    .is_some_and(|l| visible_label_ids(runewatt, scopes).contains(l))
        }
        t if SIGNAL_EVENTS.contains(&t) => true,
        t => (scopes.reads_all_entities() || scopes.subscribed_specifically(t)) && generic_entity_refs_ok(scopes, data),
    };
    if !visible {
        return None;
    }
    let mut out = json!(ev);
    if ev.event_type == et::CALL_SERVICE
        && let Some(sd) = out.pointer_mut("/data/service_data")
    {
        strip_secrets(sd);
    }
    if matches!(ev.event_type.as_str(), et::STATE_CHANGED | et::STATE_REPORTED)
        && let Some(id) = ev.data.get("entity_id").and_then(Value::as_str)
    {
        for key in ["old_state", "new_state"] {
            if let Some(st) = out.get_mut("data").and_then(|d| d.get_mut(key)) {
                scopes.redact_state(id, st);
            }
        }
    }
    Some(out)
}

/// `call_service`: judge by what the call resolved to, never only by what it names.
fn call_service_visible(scopes: &dyn Viewer, ev: &Event) -> bool {
    match &ev.resolved_targets {
        Some(targets) if targets.is_empty() => scopes.reads_all_entities(),
        Some(targets) => targets.iter().all(|e| scopes.can_read_entity(e.as_str())),
        // Fired by hand (fire_event / a plugin): fail closed on indirect targets.
        None => {
            let sd = ev.data.get("service_data");
            let indirect = ["area_id", "device_id", "floor_id", "label_id"]
                .iter()
                .any(|k| sd.and_then(|d| d.get(*k)).is_some_and(|v| !v.is_null()));
            let named = sd.and_then(|d| d.get("entity_id")).filter(|v| !v.is_null());
            !indirect
                && match named {
                    Some(v) => entity_field_ok(scopes, Some(v), false),
                    None => scopes.reads_all_entities(),
                }
        }
    }
}

/// `entity_id` as a string, comma list or array; `all`/`none` count as "every entity".
fn entity_field_ok(scopes: &dyn Viewer, v: Option<&Value>, missing_ok: bool) -> bool {
    let one = |e: &str| {
        let e = e.trim();
        if e.eq_ignore_ascii_case("all") || e.eq_ignore_ascii_case("none") {
            scopes.reads_all_entities()
        } else {
            scopes.can_read_entity(e)
        }
    };
    match v {
        None | Some(Value::Null) => missing_ok,
        Some(Value::String(s)) => s.split(',').all(one),
        Some(Value::Array(a)) => !a.is_empty() && a.iter().all(|e| e.as_str().is_some_and(one)),
        Some(_) => false,
    }
}

/// Any `entity_id`-like field anywhere in the data must be readable; indirect target keys
/// (area/device/floor/label) are refused for tokens that don't read everything.
fn generic_entity_refs_ok(scopes: &dyn Viewer, data: &Value) -> bool {
    fn walk(scopes: &dyn Viewer, v: &Value, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        match v {
            Value::Object(m) => m.iter().all(|(k, v)| {
                let ok_here = match k.as_str() {
                    "entity_id" | "old_entity_id" => entity_field_ok(scopes, Some(v), true),
                    "area_id" | "device_id" | "floor_id" | "label_id" => v.is_null() || scopes.reads_all_entities(),
                    _ => true,
                };
                ok_here && walk(scopes, v, depth + 1)
            }),
            Value::Array(a) => a.iter().all(|x| walk(scopes, x, depth + 1)),
            _ => true,
        }
    }
    walk(scopes, data, 0)
}

fn device_has_readable_entity(scopes: &dyn Viewer, h: &Runewatt, device_id: &str) -> bool {
    h.registries.device_entities(device_id).iter().any(|e| scopes.can_read_entity(e.entity_id.as_str()))
}

/// Areas this token may know about: all with `registry:read` or when it reads every entity,
/// otherwise only areas holding at least one readable entity (directly or through its device).
pub fn visible_area_ids(h: &Runewatt, scopes: &dyn Viewer) -> HashSet<String> {
    if scopes.reads_registry() || scopes.reads_all_entities() {
        return h.registries.areas.list().into_iter().map(|a| a.area_id).collect();
    }
    let devices = h.registries.devices.list();
    h.registries
        .entities
        .list()
        .into_iter()
        .filter(|e| scopes.can_read_entity(e.entity_id.as_str()))
        .filter_map(|e| {
            e.area_id.clone().or_else(|| {
                e.device_id.as_ref().and_then(|d| devices.iter().find(|x| &x.id == d)).and_then(|d| d.area_id.clone())
            })
        })
        .collect()
}

/// Floors this token may know about: all with `registry:read` or when it reads every entity,
/// otherwise the floors of the areas it may know about.
pub fn visible_floor_ids(h: &Runewatt, scopes: &dyn Viewer) -> HashSet<String> {
    if scopes.reads_registry() || scopes.reads_all_entities() {
        return h.registries.floors.list().into_iter().map(|f| f.floor_id).collect();
    }
    let areas = visible_area_ids(h, scopes);
    h.registries.areas.list().into_iter().filter(|a| areas.contains(&a.area_id)).filter_map(|a| a.floor_id).collect()
}

/// Labels this token may know about: all with `registry:read` or when it reads every entity,
/// otherwise those on a readable entity, on its device or on its area.
pub fn visible_label_ids(h: &Runewatt, scopes: &dyn Viewer) -> HashSet<String> {
    if scopes.reads_registry() || scopes.reads_all_entities() {
        return h.registries.labels.list().into_iter().map(|l| l.label_id).collect();
    }
    let devices = h.registries.devices.list();
    let areas = h.registries.areas.list();
    let mut out = HashSet::new();
    for e in h.registries.entities.list().into_iter().filter(|e| scopes.can_read_entity(e.entity_id.as_str())) {
        if let Some(d) = e.device_id.as_ref().and_then(|d| devices.iter().find(|x| &x.id == d)) {
            out.extend(d.labels.iter().cloned());
        }
        if let Some(a) = h.registries.area_of(&e, &devices).and_then(|a| areas.iter().find(|x| x.area_id == a)) {
            out.extend(a.labels.iter().cloned());
        }
        out.extend(e.labels);
    }
    out
}

/// Remove [`SECRET_KEYS`] at any depth (replaced by nothing: the key disappears).
pub fn strip_secrets(v: &mut Value) {
    fn walk(v: &mut Value, depth: usize) {
        if depth > 16 {
            *v = Value::Null;
            return;
        }
        match v {
            Value::Object(m) => {
                m.retain(|k, _| !SECRET_KEYS.contains(&k.to_ascii_lowercase().as_str()));
                for x in m.values_mut() {
                    walk(x, depth + 1);
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, depth + 1)),
            _ => {}
        }
    }
    walk(v, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_stripped_at_any_depth() {
        let mut v =
            json!({"code": "4711", "entity_id": "lock.a", "nested": {"PIN": 1, "x": [{"password": "p", "ok": 1}]}});
        strip_secrets(&mut v);
        assert_eq!(v, json!({"entity_id": "lock.a", "nested": {"x": [{"ok": 1}]}}));
    }
}
