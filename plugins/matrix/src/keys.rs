use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use vodozemac::{Curve25519PublicKey, Ed25519PublicKey, Ed25519Signature, olm::Account};
pub const OLM: &str = "m.olm.v1.curve25519-aes-sha2";
pub const MEGOLM: &str = "m.megolm.v1.aes-sha2";
#[derive(Clone, Serialize, Deserialize)]
pub struct Device {
    pub user: String,
    pub id: String,
    pub ed: String,
    pub curve: String,
    pub name: String,
}
impl Device {
    pub fn pin(&self) -> String {
        json!([self.user, self.id, self.ed, self.curve]).to_string()
    }
    pub fn choice(&self) -> Value {
        let fingerprint =
            self.ed.as_bytes().chunks(4).map(|s| std::str::from_utf8(s).unwrap()).collect::<Vec<_>>().join(" ");
        json!({"value":self.pin(),"label":format!("{} — {}",self.name,self.user),
            "description":format!("Device {}. Compare this fingerprint in the recipient's trusted Matrix client before selecting: {fingerprint}",self.id)})
    }
}
pub fn user(s: &str) -> bool {
    s.starts_with('@') && s.contains(':') && s.len() <= 255 && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}
pub fn device_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}
pub fn signature_bytes(value: &Value) -> Result<Vec<u8>> {
    fn ordered(value: &Value, depth: usize) -> Result<Value> {
        if depth > 16 {
            return Err(Error::invalid("Matrix key document is too deeply nested"));
        }
        Ok(match value {
            Value::Object(map) => {
                let sorted: BTreeMap<_, _> = map.iter().collect();
                let mut result = serde_json::Map::new();
                for (k, v) in sorted {
                    result.insert(k.clone(), ordered(v, depth + 1)?);
                }
                Value::Object(result)
            }
            Value::Array(a) => Value::Array(a.iter().map(|v| ordered(v, depth + 1)).collect::<Result<_>>()?),
            Value::Number(n)
                if !n.as_i64().is_some_and(|n| (-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&n)) =>
            {
                return Err(Error::invalid("Matrix key document contains an invalid canonical number"));
            }
            _ => value.clone(),
        })
    }
    let mut value = value.clone();
    let object = value.as_object_mut().ok_or("Invalid Matrix key document")?;
    object.remove("signatures");
    object.remove("unsigned");
    Ok(serde_json::to_vec(&ordered(&value, 0)?)?)
}
pub fn signed(mut value: Value, account: &Account, user: &str, device: &str) -> Result<Value> {
    let signature = account.sign(signature_bytes(&value)?).to_base64();
    value["signatures"] = json!({user:{format!("ed25519:{device}"):signature}});
    Ok(value)
}
pub fn verify(value: &Value, user: &str, device: &str, ed: &str) -> Result<()> {
    let signature =
        value["signatures"][user][format!("ed25519:{device}")].as_str().ok_or("Matrix key signature is missing")?;
    let key = Ed25519PublicKey::from_base64(ed).map_err(|_| Error::invalid("Invalid Matrix signing key"))?;
    let signature =
        Ed25519Signature::from_base64(signature).map_err(|_| Error::invalid("Invalid Matrix key signature"))?;
    key.verify(&signature_bytes(value)?, &signature)
        .map_err(|_| Error::invalid("Matrix key signature did not verify; no message was sent"))
}
pub fn parse_devices(
    response: &Value,
    members: &BTreeSet<String>,
    own_user: &str,
    own_device: &str,
) -> Result<Vec<Device>> {
    if response["failures"].as_object().is_some_and(|m| !m.is_empty()) {
        return Err(Error::unavailable("Some Matrix device lists could not be checked; no message was sent"));
    }
    let users = response["device_keys"].as_object().ok_or("Matrix did not return device keys")?;
    let mut result = vec![];
    for user_id in members {
        let devices = users
            .get(user_id)
            .and_then(Value::as_object)
            .ok_or("Matrix omitted a recipient's device list; no message was sent")?;
        let mut eligible = 0;
        for (id, raw) in devices {
            if user_id == own_user && id == own_device {
                continue;
            }
            if !device_id(id) || raw["user_id"] != *user_id || raw["device_id"] != *id {
                return Err(Error::invalid("Matrix returned inconsistent device identity; no message was sent"));
            }
            let algorithms = raw["algorithms"].as_array().ok_or("Matrix device algorithms are missing")?;
            if !algorithms.contains(&json!(OLM)) || !algorithms.contains(&json!(MEGOLM)) {
                continue;
            }
            let ed = raw["keys"][format!("ed25519:{id}")].as_str().ok_or("Matrix device signing key is missing")?;
            let curve =
                raw["keys"][format!("curve25519:{id}")].as_str().ok_or("Matrix device identity key is missing")?;
            Curve25519PublicKey::from_base64(curve)
                .map_err(|_| Error::invalid("Matrix device identity key is invalid"))?;
            verify(raw, user_id, id, ed)?;
            let name = raw["unsigned"]["device_display_name"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
                .unwrap_or(id);
            result.push(Device {
                user: user_id.clone(),
                id: id.clone(),
                ed: ed.into(),
                curve: curve.into(),
                name: name.into(),
            });
            eligible += 1;
            if result.len() > 16 {
                return Err(Error::invalid("Encrypted notifications support at most 16 recipient devices per room"));
            }
        }
        if user_id != own_user && eligible == 0 {
            return Err(Error::invalid("A room member has no usable encryption device; no message was sent"));
        }
    }
    result.sort_by_key(Device::pin);
    Ok(result)
}
