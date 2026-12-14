//! Floors and labels over the WebSocket API, with HA's commands (`registry:write`):
//! `config/floor_registry/create`, `/update`, `/delete` and `config/label_registry/create`,
//! `/update`, `/delete`. Listing them is a core command (`runewatt-api`), filtered to what the
//! token may see. Areas get their floor, and entities, devices and areas their labels, through
//! the registries' own update commands (`registry_ws`), checked with [`floor_id`] and [`labels`].

use runewatt_api::ext::{WsCommandSpec, WsError};
use runewatt_api::scope::Need;
use runewatt_core::registry::{FloorUpdate, LabelUpdate, MAX_FLOOR_LEVEL, Registries, RegistryError};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

const MAX_TEXT: usize = 255;
/// Most labels one entity, device or area may have.
pub const MAX_LABELS: usize = 100;

pub fn commands() -> Vec<WsCommandSpec> {
    let obj = |req: &[&str], props: Value| json!({"type": "object", "required": req, "properties": props});
    let s = json!({"type": ["string", "null"]});
    let level = json!({"type": ["integer", "null"], "minimum": -MAX_FLOOR_LEVEL, "maximum": MAX_FLOOR_LEVEL});
    let floor = json!({"name": {"type": "string"}, "icon": s, "aliases": {"type": "array"}, "level": level});
    let label = json!({"name": {"type": "string"}, "icon": s, "color": s, "description": s});
    let with = |key: &str, props: &Value| {
        let mut p = props.clone();
        p[key] = json!({"type": "string"});
        p
    };
    vec![
        WsCommandSpec::new("config/floor_registry/create", Need::RegistryWrite, "Create a floor")
            .params(obj(&["name"], floor.clone())),
        WsCommandSpec::new(
            "config/floor_registry/update",
            Need::RegistryWrite,
            "Rename a floor or change its icon, aliases or level",
        )
        .params(obj(&["floor_id"], with("floor_id", &floor))),
        WsCommandSpec::new(
            "config/floor_registry/delete",
            Need::RegistryWrite,
            "Delete a floor; its areas are left without one",
        )
        .params(obj(&["floor_id"], json!({"floor_id": {"type": "string"}}))),
        WsCommandSpec::new("config/label_registry/create", Need::RegistryWrite, "Create a label")
            .params(obj(&["name"], label.clone())),
        WsCommandSpec::new(
            "config/label_registry/update",
            Need::RegistryWrite,
            "Rename a label or change its icon, color or description",
        )
        .params(obj(&["label_id"], with("label_id", &label))),
        WsCommandSpec::new(
            "config/label_registry/delete",
            Need::RegistryWrite,
            "Delete a label; it comes off everything that had it",
        )
        .params(obj(&["label_id"], json!({"label_id": {"type": "string"}}))),
    ]
}

fn reg_err(e: RegistryError) -> WsError {
    match e {
        RegistryError::NotFound(m) => WsError::not_found(format!("{m} not found")),
        RegistryError::AlreadyExists(m) => WsError::invalid(format!("{m} already exists")),
        RegistryError::Invalid(m) => WsError::invalid(m),
        e => WsError::new("unknown_error", e.to_string()),
    }
}

/// `name`: absent = leave it; otherwise 1 to [`MAX_TEXT`] characters.
fn name(msg: &Map<String, Value>) -> Result<Option<String>, WsError> {
    match msg.get("name") {
        None => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() && s.len() <= MAX_TEXT => Ok(Some(s.trim().to_owned())),
        _ => Err(WsError::invalid(format!("name must be 1 to {MAX_TEXT} characters"))),
    }
}

/// A text field: absent = leave it, null or "" = clear it.
fn text(msg: &Map<String, Value>, key: &str) -> Result<Option<Option<String>>, WsError> {
    match msg.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(Some(None)),
        Some(Value::String(s)) if s.len() <= MAX_TEXT => Ok(Some(Some(s.trim().to_owned()))),
        _ => Err(WsError::invalid(format!("{key} must be text of at most {MAX_TEXT} characters"))),
    }
}

/// An `aliases` list: absent = leave them. Blank ones are dropped.
fn aliases(msg: &Map<String, Value>) -> Result<Option<Vec<String>>, WsError> {
    let bad = || WsError::invalid("aliases must be a list of at most 100 texts");
    match msg.get("aliases") {
        None => Ok(None),
        Some(Value::Array(a)) if a.len() <= 100 => a
            .iter()
            .map(|x| x.as_str().filter(|s| s.len() <= MAX_TEXT).map(|s| s.trim().to_owned()).ok_or_else(bad))
            .filter(|s| !s.as_ref().is_ok_and(String::is_empty))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        _ => Err(bad()),
    }
}

fn level(msg: &Map<String, Value>) -> Result<Option<Option<i64>>, WsError> {
    let bad = || WsError::invalid(format!("level must be a whole number from -{MAX_FLOOR_LEVEL} to {MAX_FLOOR_LEVEL}"));
    match msg.get("level") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => match v.as_i64() {
            Some(l) if (-MAX_FLOOR_LEVEL..=MAX_FLOOR_LEVEL).contains(&l) => Ok(Some(Some(l))),
            _ => Err(bad()),
        },
    }
}

fn floor_update(msg: &Map<String, Value>) -> Result<FloorUpdate, WsError> {
    Ok(FloorUpdate { name: name(msg)?, icon: text(msg, "icon")?, aliases: aliases(msg)?, level: level(msg)? })
}

fn label_update(msg: &Map<String, Value>) -> Result<LabelUpdate, WsError> {
    Ok(LabelUpdate {
        name: name(msg)?,
        icon: text(msg, "icon")?,
        color: text(msg, "color")?,
        description: text(msg, "description")?,
    })
}

fn id<'a>(msg: &'a Map<String, Value>, key: &str) -> Result<&'a str, WsError> {
    msg.get(key).and_then(Value::as_str).ok_or_else(|| WsError::invalid(format!("{key} is required")))
}

/// An area's `floor_id`: absent = leave it, null = none, else a floor that exists.
pub fn floor_id(reg: &Registries, msg: &Map<String, Value>) -> Result<Option<Option<String>>, WsError> {
    match msg.get("floor_id") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(f)) if reg.floors.get(f).is_some() => Ok(Some(Some(f.clone()))),
        Some(Value::String(f)) => Err(WsError::not_found(format!("there's no floor {f:?}"))),
        _ => Err(WsError::invalid("floor_id must be a floor's id or null")),
    }
}

/// A `labels` list: absent = leave them; else at most [`MAX_LABELS`] labels that exist
/// (repeats dropped).
pub fn labels(reg: &Registries, msg: &Map<String, Value>) -> Result<Option<Vec<String>>, WsError> {
    let bad = || WsError::invalid(format!("labels must be a list of at most {MAX_LABELS} label ids"));
    let list = match msg.get("labels") {
        None => return Ok(None),
        Some(Value::Array(a)) if a.len() <= MAX_LABELS => a,
        _ => return Err(bad()),
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for l in list {
        let l = l.as_str().ok_or_else(bad)?;
        if reg.labels.get(l).is_none() {
            return Err(WsError::not_found(format!("there's no label {l:?}")));
        }
        if seen.insert(l) {
            out.push(l.to_owned());
        }
    }
    Ok(Some(out))
}

/// Run one of [`commands`]; `None` if `ty` isn't one of them.
pub fn command(reg: &Registries, ty: &str, msg: &Map<String, Value>) -> Option<Result<Value, WsError>> {
    let r = match ty {
        "config/floor_registry/create" => (|| {
            let mut upd = floor_update(msg)?;
            let name = upd.name.take().ok_or_else(|| WsError::invalid("name is required"))?;
            Ok(json!(reg.floors.create(&name, upd).map_err(reg_err)?))
        })(),
        "config/floor_registry/update" => (|| {
            let id = id(msg, "floor_id")?;
            Ok(json!(reg.floors.update(id, floor_update(msg)?).map_err(reg_err)?))
        })(),
        "config/floor_registry/delete" => (|| {
            reg.remove_floor(id(msg, "floor_id")?).map_err(reg_err)?;
            Ok(json!("success"))
        })(),
        "config/label_registry/create" => (|| {
            let mut upd = label_update(msg)?;
            let name = upd.name.take().ok_or_else(|| WsError::invalid("name is required"))?;
            Ok(json!(reg.labels.create(&name, upd).map_err(reg_err)?))
        })(),
        "config/label_registry/update" => (|| {
            let id = id(msg, "label_id")?;
            Ok(json!(reg.labels.update(id, label_update(msg)?).map_err(reg_err)?))
        })(),
        "config/label_registry/delete" => (|| {
            reg.remove_label(id(msg, "label_id")?).map_err(reg_err)?;
            Ok(json!("success"))
        })(),
        _ => return None,
    };
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_core::EventBus;

    fn msg(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn floors_and_labels_are_made_changed_and_checked() {
        let reg = Registries::load(None, EventBus::new()).unwrap();
        let run = |ty: &str, v: Value| command(&reg, ty, &msg(v)).unwrap();
        let f = run("config/floor_registry/create", json!({"name": "Upstairs", "level": 1, "aliases": ["first", " "]}))
            .unwrap();
        assert_eq!(f["floor_id"], "upstairs");
        assert_eq!(f["aliases"], json!(["first"]));
        for bad in [json!(1001), json!(-1001), json!(1.5), json!("1")] {
            assert!(run("config/floor_registry/update", json!({"floor_id": "upstairs", "level": bad})).is_err());
        }
        assert!(run("config/floor_registry/create", json!({"name": ""})).is_err());
        assert!(run("config/floor_registry/create", json!({"name": "x".repeat(256)})).is_err());
        let f =
            run("config/floor_registry/update", json!({"floor_id": "upstairs", "level": null, "icon": "mdi:stairs"}))
                .unwrap();
        assert_eq!(f["level"], Value::Null);
        assert_eq!(f["icon"], "mdi:stairs");

        let l = run("config/label_registry/create", json!({"name": "Outdoor", "color": "green"})).unwrap();
        assert_eq!(l["label_id"], "outdoor");
        assert!(run("config/label_registry/update", json!({"label_id": "nope", "name": "x"})).is_err());

        // Checking what areas, devices and entities are given.
        assert_eq!(floor_id(&reg, &msg(json!({"floor_id": "upstairs"}))).unwrap(), Some(Some("upstairs".into())));
        assert!(floor_id(&reg, &msg(json!({"floor_id": "attic"}))).is_err());
        assert_eq!(floor_id(&reg, &msg(json!({"floor_id": null}))).unwrap(), Some(None));
        let ls = labels(&reg, &msg(json!({"labels": ["outdoor", "outdoor"]}))).unwrap();
        assert_eq!(ls, Some(vec!["outdoor".to_owned()]));
        assert!(labels(&reg, &msg(json!({"labels": ["indoor"]}))).is_err());
        assert!(labels(&reg, &msg(json!({"labels": vec!["outdoor"; MAX_LABELS + 1]}))).is_err());
        assert_eq!(labels(&reg, &msg(json!({}))).unwrap(), None);

        assert_eq!(run("config/label_registry/delete", json!({"label_id": "outdoor"})).unwrap(), "success");
        assert!(run("config/floor_registry/delete", json!({"floor_id": "attic"})).is_err());
        assert!(command(&reg, "config/area_registry/create", &Map::new()).is_none());
    }
}
