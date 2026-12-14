//! Editing the registries over the WebSocket API, with HA's commands (`registry:write`):
//! areas (`config/area_registry/create`, `/update`, `/delete`), devices
//! (`config/device_registry/update`) and entities (`config/entity_registry/update`, `/remove`),
//! plus which plugins' entities a device several plugins provide shows (`device_sources_ws`) and
//! floors and labels (`floor_label_ws`). Areas take a `floor_id`, and areas, devices and
//! entities `labels`.
//!
//! A name or icon given to an entity shows in its state at once and from then on, whatever
//! provides it (`Customize` in runewatt-core's state machine), and a disabled entity has no
//! state. An entity's id can change only where what provides it follows the change: helpers,
//! and entities nothing provides yet (such as ones brought over from Home Assistant). A plugin
//! keeps using the id it registered, so its entities keep theirs.

use crate::entity_services::EntityServiceRouter;
use crate::floor_label_ws;
use crate::helpers::{self, Helpers};
use futures::FutureExt;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::registry::{AreaUpdate, DeviceUpdate, EntityUpdate, RegistryError};
use runewatt_core::{EntityId, Runewatt, SetStateOptions};
use serde_json::{Map, Value, json};
use std::sync::Arc;

const MAX_TEXT: usize = 255;

pub struct RegistryExt {
    pub runewatt: Runewatt,
    pub router: Arc<EntityServiceRouter>,
    pub helpers: Arc<Helpers>,
}

fn reg_err(e: RegistryError) -> WsError {
    match e {
        RegistryError::NotFound(m) => WsError::not_found(format!("{m} not found")),
        RegistryError::AlreadyExists(m) => WsError::invalid(format!("{m} already exists")),
        RegistryError::Invalid(m) => WsError::invalid(m),
        e => WsError::new("unknown_error", e.to_string()),
    }
}

/// An `aliases` list: absent = leave them. Blank ones are dropped.
fn aliases(msg: &Map<String, Value>) -> Result<Option<Vec<String>>, WsError> {
    match msg.get("aliases") {
        None => Ok(None),
        Some(Value::Array(a)) if a.len() <= 100 => Ok(Some(
            a.iter()
                .map(|x| x.as_str().filter(|s| s.len() <= MAX_TEXT).map(|s| s.trim().to_owned()))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| WsError::invalid("aliases must be a list of text"))?
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect(),
        )),
        _ => Err(WsError::invalid("aliases must be a list of text")),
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

/// `disabled_by` / `hidden_by`: only the owner's own choice (`user`) can be set here.
fn by_user(msg: &Map<String, Value>, key: &str) -> Result<Option<Option<String>>, WsError> {
    match msg.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) if s == "user" => Ok(Some(Some("user".into()))),
        _ => Err(WsError::invalid(format!("{key} must be \"user\" or null"))),
    }
}

impl RegistryExt {
    fn area_exists(&self, a: &Option<Option<String>>) -> Result<(), WsError> {
        match a {
            Some(Some(id)) if self.runewatt.registries.areas.get(id).is_none() => {
                Err(WsError::not_found(format!("there's no area {id:?}")))
            }
            _ => Ok(()),
        }
    }

    fn area_update(&self, msg: &Map<String, Value>) -> Result<AreaUpdate, WsError> {
        let reg = &self.runewatt.registries;
        let aliases = aliases(msg)?;
        let name = match msg.get("name") {
            None => None,
            Some(Value::String(s)) if !s.trim().is_empty() && s.len() <= MAX_TEXT => Some(s.clone()),
            _ => return Err(WsError::invalid(format!("name must be 1 to {MAX_TEXT} characters"))),
        };
        Ok(AreaUpdate {
            name,
            icon: text(msg, "icon")?,
            aliases,
            picture: text(msg, "picture")?,
            floor_id: floor_label_ws::floor_id(reg, msg)?,
            labels: floor_label_ws::labels(reg, msg)?,
        })
    }

    fn entity_update(&self, msg: &Map<String, Value>) -> Result<Value, WsError> {
        let reg = &self.runewatt.registries;
        let id =
            msg.get("entity_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid("entity_id is required"))?;
        let id = EntityId::new(id).map_err(|_| WsError::invalid(format!("{id:?} isn't an entity id")))?;
        reg.entities.get(&id).ok_or_else(|| WsError::not_found(format!("{id} isn't in the registry")))?;
        let upd = EntityUpdate {
            aliases: aliases(msg)?,
            options: match (msg.get("options_domain"), msg.get("options")) {
                (None, None) => None,
                // Domain options preserve the other domains.
                (Some(Value::String(d)), Some(Value::Object(o))) if d == "conversation" => {
                    match o.get("should_expose") {
                        Some(Value::Bool(b)) => Some((d.clone(), Map::from_iter([("should_expose".into(), json!(b))]))),
                        _ => return Err(WsError::invalid("conversation options take should_expose: true or false")),
                    }
                }
                (Some(Value::String(d)), Some(Value::Object(o))) if d == "vacuum" => {
                    Some((d.clone(), crate::vacuum_rooms::options(&self.runewatt, &id, o).map_err(WsError::invalid)?))
                }
                _ => return Err(WsError::invalid("Choose conversation or vacuum options")),
            },
            name: text(msg, "name")?,
            icon: text(msg, "icon")?,
            area_id: text(msg, "area_id")?,
            labels: floor_label_ws::labels(reg, msg)?,
            disabled_by: by_user(msg, "disabled_by")?,
            hidden_by: by_user(msg, "hidden_by")?,
            new_entity_id: match msg.get("new_entity_id").and_then(Value::as_str) {
                Some(n) if n != id.as_str() => Some(self.check_rename(&id, n)?),
                _ => None,
            },
        };
        self.area_exists(&upd.area_id)?;
        let new_id = upd.new_entity_id.clone();
        let placeholder = self.runewatt.states.get(&id);
        let e = reg.entities.update(&id, upd).map_err(reg_err)?;
        if let Some(new) = new_id {
            if self.router.owner_of(&id).is_some() {
                // A helper: it moves itself.
                self.helpers.follow_rename(Some(id.clone()), new);
            } else if let Some(s) = placeholder {
                // Nothing provides it yet: move its placeholder.
                self.runewatt.states.remove(&id, None);
                let _ =
                    self.runewatt.states.set(new, s.state.clone(), s.attributes.clone(), SetStateOptions::default());
            }
        }
        Ok(json!({"entity_entry": e}))
    }

    /// The new id for an entity, if it may change to it.
    fn check_rename(&self, id: &EntityId, new: &str) -> Result<EntityId, WsError> {
        let new = EntityId::new(new).map_err(|_| WsError::invalid(format!("{new:?} isn't an entity id")))?;
        if new.domain() != id.domain() {
            return Err(WsError::invalid(format!("{new} must stay in the {} domain", id.domain())));
        }
        if self.runewatt.registries.entities.get(&new).is_some() || self.runewatt.states.get(&new).is_some() {
            return Err(WsError::invalid(format!("{new} is already taken")));
        }
        if let Some(owner) = self.router.owner_of(id)
            && !helpers::DOMAINS.contains(&owner.as_str())
        {
            return Err(WsError::new(
                "not_supported",
                format!("{owner} provides {id} under that id, so it can't change yet; give it a name instead"),
            ));
        }
        Ok(new)
    }

    fn entity_remove(&self, msg: &Map<String, Value>) -> Result<Value, WsError> {
        let id =
            msg.get("entity_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid("entity_id is required"))?;
        let id = EntityId::new(id).map_err(|_| WsError::invalid(format!("{id:?} isn't an entity id")))?;
        if let Some(owner) = self.router.owner_of(&id) {
            return Err(WsError::new(
                "not_supported",
                format!("{owner} provides {id}, so it would come back; disable it instead"),
            ));
        }
        self.runewatt.registries.entities.remove(&id).map_err(reg_err)?;
        self.runewatt.states.remove(&id, None);
        Ok(Value::Null)
    }
}

impl WsExtension for RegistryExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let obj = |req: &[&str], props: Value| json!({"type": "object", "required": req, "properties": props});
        let s = json!({"type": ["string", "null"]});
        vec![
            WsCommandSpec::new("config/area_registry/create", Need::RegistryWrite, "Create an area")
                .params(obj(&["name"], json!({"name": {"type": "string"}, "icon": s, "aliases": {"type": "array"}, "picture": s, "floor_id": s, "labels": {"type": "array"}}))),
            WsCommandSpec::new("config/area_registry/update", Need::RegistryWrite, "Rename an area or change its icon, aliases, picture, floor or labels")
                .params(obj(&["area_id"], json!({"area_id": {"type": "string"}, "name": {"type": "string"}, "icon": s, "aliases": {"type": "array"}, "picture": s, "floor_id": s, "labels": {"type": "array"}}))),
            WsCommandSpec::new("config/area_registry/delete", Need::RegistryWrite, "Delete an area; its devices and entities are left without one")
                .params(obj(&["area_id"], json!({"area_id": {"type": "string"}}))),
            WsCommandSpec::new("config/device_registry/update", Need::RegistryWrite, "Change a device's area, name or labels, or disable it")
                .params(obj(&["device_id"], json!({"device_id": {"type": "string"}, "area_id": s, "name_by_user": s, "disabled_by": s, "labels": {"type": "array"}}))),
            WsCommandSpec::new(
                "config/entity_registry/update",
                Need::RegistryWrite,
                "Name an entity, change its icon, area, labels or aliases, expose it to voice (options_domain conversation), assign vacuum rooms (options_domain vacuum), hide or disable it, or (helpers and entities nothing provides yet) change its id",
            )
            .params(obj(
                &["entity_id"],
                json!({"entity_id": {"type": "string"}, "name": s, "icon": s, "area_id": s, "labels": {"type": "array"}, "disabled_by": s, "hidden_by": s, "new_entity_id": {"type": "string"}, "aliases": {"type": "array"}, "options_domain": {"type": "string"}, "options": {"type": "object"}}),
            )),
            WsCommandSpec::new("config/entity_registry/remove", Need::RegistryWrite, "Remove an entity that nothing provides any more")
                .params(obj(&["entity_id"], json!({"entity_id": {"type": "string"}}))),
        ]
        .into_iter()
        .chain(crate::device_sources_ws::commands())
        .chain(floor_label_ws::commands())
        .collect()
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let msg = req.msg.as_object().cloned().unwrap_or_default();
        let reg = self.runewatt.registries.clone();
        let r: Result<Value, WsError> = match ty {
            "config/area_registry/create" => (|| {
                let mut upd = self.area_update(&msg)?;
                let name = upd.name.take().ok_or_else(|| WsError::invalid("name is required"))?;
                let a = reg.areas.create(&name).map_err(reg_err)?;
                Ok(json!(reg.areas.update(&a.area_id, upd).map_err(reg_err)?))
            })(),
            "config/area_registry/update" => (|| {
                let id = msg
                    .get("area_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| WsError::invalid("area_id is required"))?;
                Ok(json!(reg.areas.update(id, self.area_update(&msg)?).map_err(reg_err)?))
            })(),
            "config/area_registry/delete" => (|| {
                let id = msg
                    .get("area_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| WsError::invalid("area_id is required"))?;
                reg.remove_area(id).map_err(reg_err)?;
                Ok(json!("success"))
            })(),
            "config/device_registry/update" => (|| {
                let id = msg
                    .get("device_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| WsError::invalid("device_id is required"))?;
                let upd = DeviceUpdate {
                    area_id: text(&msg, "area_id")?,
                    name_by_user: text(&msg, "name_by_user")?,
                    disabled_by: by_user(&msg, "disabled_by")?,
                    labels: floor_label_ws::labels(&reg, &msg)?,
                };
                self.area_exists(&upd.area_id)?;
                Ok(json!(reg.devices.update(id, upd).map_err(reg_err)?))
            })(),
            "config/entity_registry/update" => self.entity_update(&msg),
            "config/entity_registry/remove" => self.entity_remove(&msg),
            _ => match floor_label_ws::command(&reg, ty, &msg) {
                Some(r) => r,
                None => crate::device_sources_ws::command(&reg, ty, &msg)?,
            },
        };
        Some(async move { r }.boxed())
    }
}
