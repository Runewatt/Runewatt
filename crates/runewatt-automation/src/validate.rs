//! Checks against the running house (does this entity exist? does this service take these
//! fields?) and the permissions an automation needs.

use crate::model::{
    ActionKind, Automation, Condition, Problem, TriggerKind, esc, templates, walk_actions, walk_conditions,
};
use crate::template;
use runewatt_core::Runewatt;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;

/// What an automation touches, so the server can work out the least scopes it needs to run
/// (and check that whoever saves it holds them all).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Requirements {
    /// `domain.service` it calls.
    pub services: BTreeSet<String>,
    /// Event types it fires.
    pub fires: BTreeSet<String>,
    /// Event types it listens for.
    pub listens: BTreeSet<String>,
    /// Entities it reads (triggers, conditions) or targets by id.
    pub entities: BTreeSet<String>,
    /// Some call targets an area, a device, `all` or a template, so which entities it touches is
    /// only known when it runs: running it needs to be able to read everything.
    pub indirect_targets: bool,
    /// Domains a template reads every entity of (`states.light`).
    pub read_domains: BTreeSet<String>,
    /// A template reads every state, or entities only known when it runs (`states(x)`).
    pub reads_all: bool,
}

pub fn trigger_entities(k: &TriggerKind) -> Vec<String> {
    match k {
        TriggerKind::State { entity_ids, .. } | TriggerKind::NumericState { entity_ids, .. } => entity_ids.clone(),
        TriggerKind::Zone { entity_ids, zone, .. } => entity_ids.iter().chain(std::iter::once(zone)).cloned().collect(),
        TriggerKind::Calendar { entity_id, .. } => vec![entity_id.clone()],
        TriggerKind::Time { entities, .. } => entities.iter().map(|e| e.entity_id.clone()).collect(),
        _ => Vec::new(),
    }
}

fn condition_entities(c: &Condition) -> Vec<String> {
    match c {
        Condition::State { entity_ids, .. } | Condition::NumericState { entity_ids, .. } => entity_ids.clone(),
        Condition::Zone { entity_ids, zones } => entity_ids.iter().chain(zones).cloned().collect(),
        _ => Vec::new(),
    }
}

/// Device triggers, conditions and actions in the document: (path, device_id, entity_id).
pub fn device_blocks(a: &Automation) -> Vec<(String, String, String)> {
    fn visit(v: &Value, path: &str, out: &mut Vec<(String, String, String)>) {
        match v {
            Value::Object(m) => {
                let is_device = m.get("trigger").or_else(|| m.get("condition")).and_then(Value::as_str)
                    == Some("device")
                    || (m.contains_key("device_id") && m.contains_key("type") && !m.contains_key("action"));
                if is_device && let Some(d) = m.get("device_id").and_then(Value::as_str) {
                    out.push((
                        path.to_owned(),
                        d.to_owned(),
                        m.get("entity_id").and_then(Value::as_str).unwrap_or("").to_owned(),
                    ));
                }
                for (k, x) in m {
                    // Service targets (`target.device_id`) aren't device blocks.
                    if k != "target" && k != "data" {
                        visit(x, &format!("{path}/{}", esc(k)), out);
                    }
                }
            }
            Value::Array(xs) => xs.iter().enumerate().for_each(|(i, x)| visit(x, &format!("{path}/{i}"), out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for k in ["triggers", "conditions", "actions"] {
        if let Some(v) = a.source.get(k) {
            visit(v, &format!("/{k}"), &mut out);
        }
    }
    out
}

/// Device ids a service call targets directly (`target.device_id`).
fn target_devices(a: &Automation) -> Vec<String> {
    let mut out = Vec::new();
    walk_actions(&a.actions, "/actions", &mut |act, _| {
        if let ActionKind::Service(s) = &act.kind {
            let m = s.merged();
            out.extend(crate::model::strings(m.get("device_id")).into_iter().filter(|d| !template::is_template(d)));
        }
    });
    out
}

/// What a saved automation names that the house doesn't have (any more): entities, devices,
/// areas and actions. A live automation with any of these is shown as needing attention.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Missing {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub device_triggers: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<String>,
}

impl Missing {
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
            && self.devices.is_empty()
            && self.device_triggers.is_empty()
            && self.areas.is_empty()
            && self.services.is_empty()
    }
}

/// Everything the house knows about, gathered once to check many automations.
pub struct Known {
    pub entities: BTreeSet<String>,
    pub devices: BTreeSet<String>,
    pub areas: BTreeSet<String>,
}

impl Known {
    pub fn of(runewatt: &Runewatt) -> Self {
        Self {
            entities: runewatt
                .states
                .entity_ids()
                .into_iter()
                .map(|e| e.to_string())
                .chain(runewatt.registries.entities.list().into_iter().map(|e| e.entity_id.to_string()))
                .collect(),
            // A joined device's old ids still name it.
            devices: runewatt
                .registries
                .devices
                .list()
                .into_iter()
                .flat_map(|d| d.former_ids.into_iter().chain([d.id]))
                .collect(),
            areas: runewatt.registries.areas.list().into_iter().map(|a| a.area_id).collect(),
        }
    }
}

pub fn missing(runewatt: &Runewatt, known: &Known, a: &Automation) -> Missing {
    let r = requirements(a);
    let mut m = Missing {
        entities: r.entities.iter().filter(|e| !known.entities.contains(*e)).cloned().collect(),
        ..Default::default()
    };
    let mut devices: BTreeSet<String> = device_blocks(a).into_iter().map(|(_, d, _)| d).collect();
    devices.extend(target_devices(a));
    m.devices = devices.into_iter().filter(|d| !known.devices.contains(d)).collect();
    m.device_triggers = device_event_blocks(a)
        .into_iter()
        .filter_map(|(_, device, definition)| {
            runewatt_core::device_triggers::entities_for(runewatt, &device, &definition)
                .is_empty()
                .then(|| format!("{device}: {} {}", definition.subtype, definition.trigger_type))
        })
        .collect();
    let mut areas = BTreeSet::new();
    walk_actions(&a.actions, "/actions", &mut |act, _| {
        if let ActionKind::Service(s) = &act.kind {
            areas.extend(
                crate::model::strings(s.merged().get("area_id")).into_iter().filter(|x| !template::is_template(x)),
            );
        }
    });
    m.areas = areas.into_iter().filter(|x| !known.areas.contains(x)).collect();
    m.services = r
        .services
        .into_iter()
        .filter(|s| s.split_once('.').is_none_or(|(d, n)| runewatt.services.description(d, n).is_none()))
        .collect();
    m
}

pub fn requirements(a: &Automation) -> Requirements {
    let mut r = Requirements::default();
    let add_trigger = |r: &mut Requirements, k: &TriggerKind| {
        r.entities.extend(trigger_entities(k));
        if let TriggerKind::Event { event_types, .. } = k {
            r.listens.extend(event_types.iter().cloned());
        }
        if let TriggerKind::Tag { .. } = k {
            r.listens.insert(crate::triggers::TAG_SCANNED.to_owned());
        }
        if let TriggerKind::Mqtt { .. } = k {
            r.listens.insert(crate::mqtt::MESSAGE.to_owned());
        }
        if let TriggerKind::DeviceEvent { .. } = k {
            r.listens.insert(runewatt_core::device_triggers::EVENT.to_owned());
        }
    };
    for t in &a.triggers {
        add_trigger(&mut r, &t.kind);
    }
    walk_conditions(a, &mut |c, _| {
        r.entities.extend(condition_entities(c));
    });
    walk_actions(&a.actions, "/actions", &mut |act, _| match &act.kind {
        ActionKind::Service(s) => {
            r.services.insert(format!("{}.{}", s.domain, s.service));
            r.entities.extend(s.entity_ids());
            r.indirect_targets |= s.has_indirect_targets();
            if s.domain == "scene" && matches!(s.service.as_str(), "apply" | "create") {
                scene_requirements(&s.merged(), &mut r);
            }
        }
        ActionKind::Event { event_type, .. } => {
            r.fires.insert(event_type.clone());
        }
        ActionKind::WaitForTrigger { triggers, .. } => {
            for t in triggers {
                add_trigger(&mut r, &t.kind);
            }
        }
        _ => {}
    });
    for (_, src) in templates(&a.source) {
        let refs = template::references(&src);
        r.entities.extend(refs.entities);
        r.read_domains.extend(refs.domains);
        r.reads_all |= refs.all || refs.dynamic;
    }
    r
}

/// Resolve discovered device events to their exact readable event entities. This
/// preserves narrow permissions without requiring read access to every device.
pub fn requirements_for(runewatt: &Runewatt, a: &Automation) -> Requirements {
    let mut r = requirements(a);
    for (_, device, _) in device_event_blocks(a) {
        // Registry membership survives restarts before discovery restores live attributes.
        r.entities.extend(
            runewatt
                .registries
                .device_entities(&device)
                .into_iter()
                .filter(|e| e.entity_id.domain() == "event")
                .map(|e| e.entity_id.to_string()),
        );
    }
    r
}

fn device_event_blocks(a: &Automation) -> Vec<(String, String, runewatt_core::device_triggers::Definition)> {
    let mut out = Vec::new();
    let mut add = |t: &crate::model::Trigger, path: String| {
        if let TriggerKind::DeviceEvent { device_id, definition } = &t.kind {
            out.push((path, device_id.clone(), definition.clone()));
        }
    };
    for (i, t) in a.triggers.iter().enumerate() {
        let i = a.source["triggers"]
            .as_array()
            .and_then(|ts| {
                ts.iter().enumerate().position(|(index, x)| {
                    x.get("id").and_then(Value::as_str).map_or_else(|| index.to_string() == t.id, |id| id == t.id)
                })
            })
            .unwrap_or(i);
        add(t, format!("/triggers/{i}"));
    }
    walk_actions(&a.actions, "/actions", &mut |act, path| {
        if let ActionKind::WaitForTrigger { triggers, .. } = &act.kind {
            for (i, t) in triggers.iter().enumerate() {
                add(t, format!("{path}/wait_for_trigger/{i}"));
            }
        }
    });
    out
}

/// `scene.apply` and `scene.create` set the entities in their data: the calls each takes, or for
/// a snapshot (whose state is only known when it runs) every call its domain's states may take.
fn scene_requirements(data: &serde_json::Map<String, Value>, r: &mut Requirements) {
    use runewatt_core::reproduce;
    if let Some(m) = data.get("entities").and_then(Value::as_object) {
        for (eid, v) in m.iter().filter(|(e, _)| !template::is_template(e)) {
            let domain = eid.split_once('.').map_or("", |(d, _)| d);
            if let Ok(calls) = reproduce::parse_target(v).and_then(|t| reproduce::calls(eid, &t)) {
                r.services.extend(calls.into_iter().map(|(s, _)| format!("{domain}.{s}")));
            }
            r.entities.insert(eid.clone());
        }
    }
    for eid in crate::model::strings(data.get("snapshot_entities")).into_iter().filter(|e| !template::is_template(e)) {
        let domain = eid.split_once('.').map_or("", |(d, _)| d).to_owned();
        r.services.extend(reproduce::services(&domain).iter().map(|s| format!("{domain}.{s}")));
        r.entities.insert(eid);
    }
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != *cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// The closest known entity id, if any is close.
pub fn closest<'a>(id: &str, known: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let (domain, object) = id.split_once('.').unwrap_or(("", id));
    known
        .filter_map(|k| {
            let (d, o) = k.split_once('.')?;
            let dist = levenshtein(object, o) + if d == domain { 0 } else { 2 };
            let contains = !object.is_empty() && (o.contains(object) || object.contains(o)) && d == domain;
            (dist <= (object.len() / 3).max(2) || contains).then_some((if contains { 0 } else { dist }, k))
        })
        .min_by_key(|(d, k)| (*d, k.len()))
        .map(|(_, k)| k)
}

/// Problems that need the live house: unknown entities and services, missing required fields,
/// fields a service doesn't take, a domain mismatch between action and target.
pub fn check(runewatt: &Runewatt, a: &Automation) -> Vec<Problem> {
    let mut out = Vec::new();
    let known: BTreeSet<String> = runewatt
        .states
        .entity_ids()
        .into_iter()
        .map(|e| e.to_string())
        .chain(runewatt.registries.entities.list().into_iter().map(|e| e.entity_id.to_string()))
        .collect();
    let entity = |out: &mut Vec<Problem>, id: &str, path: String| {
        if known.contains(id) {
            return;
        }
        let hint =
            closest(id, known.iter().map(String::as_str)).map(|c| format!(" Did you mean {c}?")).unwrap_or_default();
        out.push(Problem::warning(path, format!("{id} doesn't exist (yet).{hint}")));
    };
    let list_path = |base: &str, v: Option<&Value>, i: usize| {
        if v.is_some_and(Value::is_array) { format!("{base}/entity_id/{i}") } else { format!("{base}/entity_id") }
    };
    // A time trigger's `at` entry that names `id` (`"sensor.x"` or `{entity_id: sensor.x}`).
    let at_path = |base: &str, v: Option<&Value>, id: &str| {
        let names = |x: &Value| x.as_str().or_else(|| x.get("entity_id").and_then(Value::as_str)) == Some(id);
        match v {
            Some(Value::Array(xs)) => match xs.iter().position(names) {
                Some(i) if xs[i].is_object() => format!("{base}/at/{i}/entity_id"),
                Some(i) => format!("{base}/at/{i}"),
                None => format!("{base}/at"),
            },
            Some(x) if x.is_object() => format!("{base}/at/entity_id"),
            _ => format!("{base}/at"),
        }
    };
    for (ti, t) in a.triggers.iter().enumerate() {
        // Disabled triggers are skipped when parsing, so find this one's position by id.
        let ti = a.source["triggers"]
            .as_array()
            .and_then(|ts| ts.iter().position(|x| x.get("id").and_then(Value::as_str) == Some(&t.id)))
            .unwrap_or(ti);
        let base = format!("/triggers/{ti}");
        match &t.kind {
            TriggerKind::Zone { entity_ids, zone, .. } => {
                for (i, e) in entity_ids.iter().enumerate() {
                    entity(&mut out, e, list_path(&base, a.source.pointer(&format!("{base}/entity_id")), i));
                }
                entity(&mut out, zone, format!("{base}/zone"));
            }
            TriggerKind::Calendar { entity_id, .. } => entity(&mut out, entity_id, format!("{base}/entity_id")),
            TriggerKind::Time { entities, .. } => {
                for e in entities {
                    entity(
                        &mut out,
                        &e.entity_id,
                        at_path(&base, a.source.pointer(&format!("{base}/at")), &e.entity_id),
                    );
                }
            }
            k => {
                for (i, e) in trigger_entities(k).iter().enumerate() {
                    entity(&mut out, e, list_path(&base, a.source.pointer(&format!("{base}/entity_id")), i));
                }
            }
        }
    }
    walk_conditions(a, &mut |c, p| match c {
        Condition::State { entity_ids, .. } | Condition::NumericState { entity_ids, .. } => {
            for (i, e) in entity_ids.iter().enumerate() {
                entity(&mut out, e, list_path(p, a.source.pointer(&format!("{p}/entity_id")), i));
            }
        }
        Condition::Zone { entity_ids, zones } => {
            for (i, e) in entity_ids.iter().enumerate() {
                entity(&mut out, e, list_path(p, a.source.pointer(&format!("{p}/entity_id")), i));
            }
            for z in zones {
                entity(&mut out, z, format!("{p}/zone"));
            }
        }
        _ => {}
    });
    for (path, device, definition) in device_event_blocks(a) {
        if runewatt_core::device_triggers::entities_for(runewatt, &device, &definition).is_empty() {
            out.push(Problem::warning(
                path,
                format!(
                    "{} {} has not been discovered on device {device}",
                    definition.subtype, definition.trigger_type
                ),
            ));
        }
    }
    // A device block's entity must be one of the device's.
    for (path, device, ent) in device_blocks(a) {
        match runewatt.registries.devices.get(&device) {
            None => {
                out.push(Problem::warning(format!("{path}/device_id"), format!("device {device} doesn't exist (yet)")));
            }
            Some(d) => {
                let owner = runewatt_core::EntityId::new(ent.as_str())
                    .ok()
                    .and_then(|e| runewatt.registries.entities.get(&e))
                    .and_then(|e| e.device_id);
                if !ent.is_empty() && owner.as_deref() != Some(d.id.as_str()) {
                    let name = d.name_by_user.clone().or(d.name.clone()).unwrap_or_else(|| device.clone());
                    out.push(Problem::warning(
                        format!("{path}/entity_id"),
                        format!("{ent} isn't one of {name}'s entities"),
                    ));
                }
            }
        }
    }
    for (path, src) in templates(&a.source) {
        for e in template::references(&src).entities {
            entity(&mut out, &e, path.clone());
        }
    }
    walk_actions(&a.actions, "/actions", &mut |act, p| {
        let ActionKind::Service(s) = &act.kind else { return };
        let name = format!("{}.{}", s.domain, s.service);
        for e in s.entity_ids() {
            let where_ = if s.target.contains_key("entity_id") { "target" } else { "data" };
            entity(&mut out, &e, format!("{p}/{where_}/entity_id"));
            if s.domain != "homeassistant" && !e.starts_with(&format!("{}.", s.domain)) && e.contains('.') {
                out.push(Problem::warning(
                    format!("{p}/{where_}/entity_id"),
                    format!("{name} is for {} entities; {e} isn't one", s.domain),
                ));
            }
        }
        let Some(desc) = runewatt.services.description(&s.domain, &s.service) else {
            let hint = if runewatt.services.domains().contains(&s.domain) {
                String::new()
            } else {
                format!(" (nothing provides {} actions)", s.domain)
            };
            out.push(Problem::warning(format!("{p}/action"), format!("{name} doesn't exist (yet){hint}")));
            return;
        };
        let merged = s.merged();
        for (f, spec) in &desc.fields {
            if spec.get("required").and_then(Value::as_bool).unwrap_or(false) && !merged.contains_key(f) {
                out.push(Problem::error(format!("{p}/data"), format!("{name} needs {f}")));
            }
        }
        if !desc.fields.is_empty() {
            for k in s.data.keys() {
                if !desc.fields.contains_key(k) && !runewatt_core::service::TARGET_KEYS.contains(&k.as_str()) {
                    let mut names: Vec<&str> = desc.fields.keys().map(String::as_str).collect();
                    names.sort_unstable();
                    out.push(Problem::warning(
                        format!("{p}/data/{}", esc(k)),
                        format!("{name} doesn't take {k:?} (it takes {})", names.join(", ")),
                    ));
                }
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse;
    use runewatt_core::{EntityId, ServiceDescription, SetStateOptions};
    use serde_json::{Map, json};

    fn house() -> Runewatt {
        let h = Runewatt::new_in_memory();
        for e in ["light.porch", "light.kitchen", "binary_sensor.front_door"] {
            h.states.set(EntityId::new(e).unwrap(), "off", Map::new(), SetStateOptions::default()).unwrap();
        }
        let desc = ServiceDescription {
            fields: json!({"brightness_pct": {"required": false}, "transition": {}}).as_object().cloned().unwrap(),
            ..Default::default()
        };
        h.services.register_fn("light", "turn_on", desc, |_| async { Ok(None) }).unwrap();
        let desc = ServiceDescription {
            fields: json!({"message": {"required": true}}).as_object().cloned().unwrap(),
            ..Default::default()
        };
        h.services.register_fn("notify", "phone", desc, |_| async { Ok(None) }).unwrap();
        h
    }

    #[test]
    fn checks_against_the_house() {
        let h = house();
        let (a, p) = parse(&json!({
            "id": "x", "alias": "x",
            "triggers": [{"trigger": "state", "entity_id": ["binary_sensor.frontdoor"], "to": "on"}],
            "conditions": [{"condition": "state", "entity_id": "light.porch", "state": "off"}],
            "actions": [
                {"action": "light.turn_on", "target": {"entity_id": "light.porhc"}, "data": {"brightness": 50}},
                {"action": "light.turn_on", "target": {"entity_id": "switch.fan"}},
                {"action": "notify.phone", "data": {}},
                {"action": "vacuum.start"}
            ]
        }));
        assert!(p.is_empty(), "{p:?}");
        let problems = check(&h, &a.unwrap());
        let msg = |path: &str| {
            problems.iter().filter(|p| p.path == path).map(|p| p.message.clone()).collect::<Vec<_>>().join(" | ")
        };
        assert!(msg("/triggers/0/entity_id/0").contains("Did you mean binary_sensor.front_door?"), "{problems:#?}");
        assert!(msg("/actions/0/target/entity_id").contains("Did you mean light.porch?"));
        assert!(msg("/actions/0/data/brightness").contains("doesn't take \"brightness\""));
        assert!(msg("/actions/1/target/entity_id").contains("isn't one"));
        assert!(msg("/actions/2/data").contains("needs message"));
        assert!(msg("/actions/3/action").contains("nothing provides vacuum actions"));
        assert!(msg("/conditions/0/entity_id").is_empty());
    }

    #[test]
    fn requirements_list_what_it_touches() {
        let (a, _) = parse(&json!({
            "id": "x", "alias": "x",
            "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on"}, {"trigger": "event", "event_type": "doorbell"}],
            "conditions": [{"condition": "numeric_state", "entity_id": "sensor.lux", "below": 10}],
            "actions": [
                {"action": "light.turn_on", "target": {"entity_id": "light.porch"}},
                {"if": [{"condition": "state", "entity_id": "person.ann", "state": "home"}], "then": [{"action": "light.turn_off", "target": {"area_id": "hall"}}]},
                {"event": "porch_lit"}
            ]
        }));
        let r = requirements(&a.unwrap());
        assert_eq!(r.services.iter().map(String::as_str).collect::<Vec<_>>(), ["light.turn_off", "light.turn_on"]);
        assert_eq!(
            r.entities.iter().map(String::as_str).collect::<Vec<_>>(),
            ["binary_sensor.door", "light.porch", "person.ann", "sensor.lux"]
        );
        assert_eq!(r.fires.iter().map(String::as_str).collect::<Vec<_>>(), ["porch_lit"]);
        assert_eq!(r.listens.iter().map(String::as_str).collect::<Vec<_>>(), ["doorbell"]);
        assert!(r.indirect_targets);
    }
}
