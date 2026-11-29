//! The Tuya cloud, used once per device for what the local protocol can't say: its local
//! key, its name, and what each data point is (the "thing model"). Needs a cloud project on
//! the Tuya developer platform with the Smart Life app account linked to it.
//!
//! Requests are signed: `sign = HMAC-SHA256(secret, client_id [+ access_token] + t +
//! stringToSign)` in upper-case hex, where `stringToSign` is the method, the SHA-256 of
//! the body, an empty header list and the path with its query, one per line. The token
//! comes from `GET /v1.0/token?grant_type=1`, signed without one.

use runewatt_plugin_sdk::http::Request;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const REGIONS: [(&str, &str); 6] = [
    ("us", "openapi.tuyaus.com"),
    ("us-e", "openapi-ueaz.tuyaus.com"),
    ("eu", "openapi.tuyaeu.com"),
    ("eu-w", "openapi-weaz.tuyaeu.com"),
    ("cn", "openapi.tuyacn.com"),
    ("in", "openapi.tuyain.com"),
];

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The request signature.
pub fn sign(id: &str, secret: &str, token: &str, t: &str, method: &str, url: &str, body: &[u8]) -> String {
    let to_sign = format!("{method}\n{}\n\n{url}", hex(&Sha256::digest(body)));
    let msg = format!("{id}{token}{t}{to_sign}");
    hex(&crate::proto::hmac(secret.as_bytes(), msg.as_bytes())).to_uppercase()
}

/// What a data point is, from the thing model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prop {
    pub code: String,
    /// The device takes changes to it.
    pub writable: bool,
    pub spec: Spec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Spec {
    Bool,
    Value {
        min: f64,
        max: f64,
        step: f64,
        scale: u32,
        unit: String,
    },
    Enum {
        options: Vec<String>,
    },
    Text,
    /// Binary blobs (schedules, raw IR codes): not shown.
    Raw,
}

/// The data points from a thing model (`result.model`, itself JSON in a string), by number.
pub fn props(model: &Value) -> Vec<(String, Prop)> {
    let model: Value = match model {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
        v => v.clone(),
    };
    let mut out = vec![];
    for svc in model["services"].as_array().into_iter().flatten() {
        for p in svc["properties"].as_array().into_iter().flatten() {
            let (Some(dp), Some(code)) = (p["abilityId"].as_u64(), p["code"].as_str()) else { continue };
            let t = &p["typeSpec"];
            let n = |k: &str| t[k].as_f64();
            let spec = match t["type"].as_str().unwrap_or("") {
                "bool" => Spec::Bool,
                "value" => Spec::Value {
                    min: n("min").unwrap_or(0.0),
                    max: n("max").unwrap_or(100.0),
                    step: n("step").unwrap_or(1.0).max(1.0),
                    scale: n("scale").unwrap_or(0.0).clamp(0.0, 9.0) as u32,
                    unit: t["unit"].as_str().unwrap_or("").trim().to_string(),
                },
                "enum" => Spec::Enum {
                    options: t["range"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect(),
                },
                "raw" => Spec::Raw,
                _ => Spec::Text,
            };
            let mode = p["accessMode"].as_str().unwrap_or("rw");
            out.push((dp.to_string(), Prop { code: code.to_string(), writable: mode.contains('w'), spec }));
        }
    }
    out
}

pub struct Cloud {
    host: String,
    id: String,
    secret: String,
    token: Option<(String, u64)>,
}

impl Cloud {
    pub fn new(region: &str, id: &str, secret: &str) -> Result<Cloud> {
        let host = REGIONS
            .iter()
            .find(|(r, _)| r.eq_ignore_ascii_case(region.trim()))
            .map(|(_, h)| h.to_string())
            .ok_or_else(|| {
                Error::invalid(format!("unknown Tuya cloud region \"{region}\": use us, us-e, eu, eu-w, cn or in"))
            })?;
        Ok(Cloud { host, id: id.trim().to_string(), secret: secret.trim().to_string(), token: None })
    }

    fn send(&self, url: &str, token: &str) -> Result<Value> {
        let t = timers::now_ms().to_string();
        let sig = sign(&self.id, &self.secret, token, &t, "GET", url, b"");
        let mut r = Request::get(format!("https://{}{url}", self.host))
            .header("client_id", &self.id)
            .header("sign", sig)
            .header("t", t)
            .header("sign_method", "HMAC-SHA256")
            .timeout(Duration::from_secs(15));
        if !token.is_empty() {
            r = r.header("access_token", token);
        }
        let resp = r.send()?;
        let v: Value =
            serde_json::from_str(&resp.text()?).map_err(|e| Error::msg(format!("the Tuya cloud's answer: {e}")))?;
        if v["success"] != json!(true) {
            let msg = v["msg"].as_str().unwrap_or("no reason given");
            bail!("the Tuya cloud refused {}: {msg} ({})", url.split('?').next().unwrap_or(url), v["code"]);
        }
        Ok(v["result"].clone())
    }

    fn token(&mut self) -> Result<String> {
        if let Some((t, until)) = &self.token
            && timers::now_ms() + 60_000 < *until
        {
            return Ok(t.clone());
        }
        let r = self.send("/v1.0/token?grant_type=1", "")?;
        let t = r["access_token"].as_str().ok_or_else(|| Error::msg("the Tuya cloud gave no token"))?.to_string();
        let life = r["expire_time"].as_u64().unwrap_or(3600) * 1000;
        self.token = Some((t.clone(), timers::now_ms() + life));
        Ok(t)
    }

    pub fn get(&mut self, url: &str) -> Result<Value> {
        let t = self.token()?;
        match self.send(url, &t) {
            // A token the cloud dropped early: once more with a new one.
            Err(e) if e.to_string().contains("token") => {
                self.token = None;
                let t = self.token()?;
                self.send(url, &t)
            }
            r => r,
        }
    }

    /// A device's details: `local_key`, `name`, `category`, `product_name`, `uid` ...
    pub fn device(&mut self, id: &str) -> Result<Value> {
        self.get(&format!("/v1.0/devices/{id}"))
    }

    pub fn model(&mut self, id: &str) -> Result<Vec<(String, Prop)>> {
        Ok(props(&self.get(&format!("/v2.0/cloud/thing/{id}/model"))?["model"]))
    }

    /// Every device of the app account `uid` belongs to.
    pub fn user_devices(&mut self, uid: &str) -> Result<Vec<Value>> {
        Ok(self.get(&format!("/v1.0/users/{uid}/devices"))?.as_array().cloned().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_like_tuya() {
        // Fixed inputs; the empty body's SHA-256 is the well-known e3b0c442...
        let s = sign("id", "secret", "", "1700000000000", "GET", "/v1.0/token?grant_type=1", b"");
        let to_sign =
            "GET\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n\n/v1.0/token?grant_type=1";
        let want = hex(&crate::proto::hmac(b"secret", format!("id1700000000000{to_sign}").as_bytes())).to_uppercase();
        assert_eq!(s, want);
        assert_eq!(s.len(), 64);
        assert_ne!(s, sign("id", "secret", "tok", "1700000000000", "GET", "/v1.0/token?grant_type=1", b""));
    }

    #[test]
    fn reads_a_thing_model() {
        let model = json!({ "modelId": "x", "services": [{ "properties": [
            { "abilityId": 1, "code": "switch_led", "accessMode": "rw", "typeSpec": { "type": "bool" } },
            { "abilityId": 3, "code": "bright_value", "accessMode": "rw", "typeSpec": { "type": "value", "min": 10, "max": 1000, "step": 1, "scale": 0, "unit": "" } },
            { "abilityId": 6, "code": "cur_voltage", "accessMode": "ro", "typeSpec": { "type": "value", "min": 0, "max": 5000, "scale": 1, "unit": "V" } },
            { "abilityId": 2, "code": "work_mode", "accessMode": "rw", "typeSpec": { "type": "enum", "range": ["white", "scene"] } },
            { "abilityId": 30, "code": "cycle_time", "accessMode": "rw", "typeSpec": { "type": "raw" } }
        ]}]});
        let p = props(&Value::String(model.to_string()));
        assert_eq!(p.len(), 5);
        assert_eq!(p[0], ("1".into(), Prop { code: "switch_led".into(), writable: true, spec: Spec::Bool }));
        assert_eq!(p[2].1.spec, Spec::Value { min: 0.0, max: 5000.0, step: 1.0, scale: 1, unit: "V".into() });
        assert!(!p[2].1.writable);
        assert_eq!(p[3].1.spec, Spec::Enum { options: vec!["white".into(), "scene".into()] });
        assert_eq!(p[4].1.spec, Spec::Raw);
    }
}
