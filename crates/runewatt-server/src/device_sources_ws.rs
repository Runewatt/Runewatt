//! The owner's say over devices that several plugins provide (one device found by each, joined
//! by MAC; see `runewatt_core::registry::sources`), over the WebSocket API (`registry:write`):
//!
//! - `runewatt/device/prefer_source` `{device_id, platform}`: show only that plugin's entities
//!   on the device; the others' are hidden (`hidden_by: "source"`), not removed. `platform:
//!   null` shows them all again.
//! - `runewatt/device/separate` `{device_id, platform}`: that plugin's part becomes a device of
//!   its own again, and the two are never joined again. Answers both devices.

use runewatt_api::ext::{WsCommandSpec, WsError};
use runewatt_api::scope::Need;
use runewatt_core::registry::{Registries, RegistryError};
use serde_json::{Map, Value, json};

pub const PREFER: &str = "runewatt/device/prefer_source";
pub const SEPARATE: &str = "runewatt/device/separate";

pub fn commands() -> Vec<WsCommandSpec> {
    let obj = |req: &[&str], props: Value| json!({"type": "object", "required": req, "properties": props});
    vec![
        WsCommandSpec::new(
            PREFER,
            Need::RegistryWrite,
            "Show only one plugin's entities on a device several plugins provide (the others are hidden, not removed), or all of them again with platform null",
        )
        .params(obj(&["device_id", "platform"], json!({"device_id": {"type": "string"}, "platform": {"type": ["string", "null"]}}))),
        WsCommandSpec::new(
            SEPARATE,
            Need::RegistryWrite,
            "Make one plugin's part of a joined device a device of its own again, never joined back",
        )
        .params(obj(&["device_id", "platform"], json!({"device_id": {"type": "string"}, "platform": {"type": "string"}}))),
    ]
}

fn reg_err(e: RegistryError) -> WsError {
    match e {
        RegistryError::NotFound(m) => WsError::not_found(format!("{m} not found")),
        RegistryError::Invalid(m) => WsError::invalid(m),
        e => WsError::new("unknown_error", e.to_string()),
    }
}

/// The device the message names (by its id, or the id of a device joined into it).
fn device_id(reg: &Registries, msg: &Map<String, Value>) -> Result<String, WsError> {
    let id = msg.get("device_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid("device_id is required"))?;
    reg.devices.resolve(id).ok_or_else(|| WsError::not_found(format!("there's no device {id:?}")))
}

/// Handle one of [`commands`]; `None` for any other type.
pub fn command(reg: &Registries, ty: &str, msg: &Map<String, Value>) -> Option<Result<Value, WsError>> {
    let r = match ty {
        PREFER => (|| {
            let id = device_id(reg, msg)?;
            let platform = match msg.get("platform") {
                Some(Value::Null) => None,
                Some(Value::String(p)) => Some(p.as_str()),
                _ => return Err(WsError::invalid("platform must be a plugin providing the device, or null")),
            };
            Ok(json!(reg.prefer_source(&id, platform).map_err(reg_err)?))
        })(),
        SEPARATE => (|| {
            let id = device_id(reg, msg)?;
            let platform =
                msg.get("platform").and_then(Value::as_str).ok_or_else(|| WsError::invalid("platform is required"))?;
            let separated = reg.separate_source(&id, platform).map_err(reg_err)?;
            Ok(json!({"device": reg.devices.get(&id), "separated": separated}))
        })(),
        _ => return None,
    };
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_core::EntityId;
    use runewatt_core::Runewatt;
    use runewatt_core::registry::{DeviceInfo, EntityRegistration, HIDDEN_BY_SOURCE};

    fn msg(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    /// A TV that a "tv" and a "remote" plugin both provide, joined by MAC.
    fn joined(rw: &Runewatt) -> String {
        let reg = &rw.registries;
        let mut ids = vec![];
        for (platform, uid, domain) in [("tv", "tv1", "media_player"), ("remote", "r1", "switch")] {
            let d = reg
                .devices
                .get_or_create(DeviceInfo {
                    identifiers: vec![(platform.into(), uid.into())],
                    name: Some("TV".into()),
                    ..Default::default()
                })
                .unwrap();
            reg.entities
                .get_or_create(EntityRegistration {
                    domain: domain.into(),
                    platform: platform.into(),
                    unique_id: uid.into(),
                    device_id: Some(d.id.clone()),
                    ..Default::default()
                })
                .unwrap();
            reg.learn_mac(&d.id, platform, "aa:bb:cc:00:11:22", &|_| false).unwrap();
            ids.push(d.id);
        }
        ids.swap_remove(0)
    }

    #[test]
    fn the_owner_prefers_a_source_and_separates_one() {
        let rw = Runewatt::new_in_memory();
        let reg = &rw.registries;
        let dev = joined(&rw);
        let switch = reg.entities.get_entity_id("switch", "remote", "r1").unwrap();
        let hidden = |e: &EntityId| reg.entities.get(e).unwrap().hidden_by;
        let d = command(reg, PREFER, &msg(json!({"device_id": dev, "platform": "tv"}))).unwrap().unwrap();
        assert_eq!(d["preferred_source"], "tv");
        assert_eq!(hidden(&switch).as_deref(), Some(HIDDEN_BY_SOURCE));
        let e = command(reg, PREFER, &msg(json!({"device_id": dev, "platform": "nope"}))).unwrap().unwrap_err();
        assert!(e.message.contains("doesn't provide"), "{e:?}");
        command(reg, PREFER, &msg(json!({"device_id": dev, "platform": null}))).unwrap().unwrap();
        assert_eq!(hidden(&switch), None);
        let both = command(reg, SEPARATE, &msg(json!({"device_id": dev, "platform": "remote"}))).unwrap().unwrap();
        assert_eq!(both["device"]["id"], dev.as_str());
        assert_eq!(both["device"]["kept_apart"], json!(["remote"]));
        assert_ne!(both["separated"]["id"], dev.as_str());
        let e = command(reg, SEPARATE, &msg(json!({"device_id": dev, "platform": "tv"}))).unwrap().unwrap_err();
        assert!(e.message.contains("only integration"), "{e:?}");
        let e = command(reg, SEPARATE, &msg(json!({"device_id": "x"}))).unwrap().unwrap_err();
        assert!(e.message.contains("no device"), "{e:?}");
        assert!(command(reg, "config/device_registry/update", &Map::new()).is_none());
    }

    #[test]
    fn a_joined_devices_old_id_still_names_it() {
        let rw = Runewatt::new_in_memory();
        let reg = &rw.registries;
        let dev = joined(&rw);
        let old = reg.devices.get(&dev).unwrap().former_ids[0].clone();
        let d = command(reg, PREFER, &msg(json!({"device_id": old, "platform": "tv"}))).unwrap().unwrap();
        assert_eq!(d["id"], dev.as_str());
        assert_eq!(d["former_ids"], json!([old]));
        let both = command(reg, SEPARATE, &msg(json!({"device_id": old, "platform": "remote"}))).unwrap().unwrap();
        assert_eq!(both["device"]["id"], dev.as_str());
        assert_eq!(both["separated"]["id"], old.as_str());
        assert!(both["device"].get("former_ids").is_none());
    }
}
