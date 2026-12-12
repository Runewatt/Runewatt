//! V2 read requests, response correlation and pairing replies. No machine-control operations.
use crate::{Error, Result};
use serde_json::{Value, json};

pub const PING_ID: u16 = 65510;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadPath {
    MachineInfo,
    RunningStatus,
    Progress,
}
impl ReadPath {
    pub fn legacy(self) -> &'static str {
        match self {
            Self::MachineInfo => "/device/machineInfo",
            Self::RunningStatus => "/device/runningStatus",
            Self::Progress => "/processing/progress",
        }
    }
    pub fn v2(self) -> &'static str {
        // P2S differs from the F-family runtime-infos endpoint.
        match self {
            Self::MachineInfo => "/v1/device/machineInfo",
            Self::RunningStatus => "/v1/device/runningStatus",
            Self::Progress => "/v1/processing/progress",
        }
    }
}

fn request(path: &str, id: u16, now_ms: u64, session: Option<&str>) -> Result<Value> {
    if (id == 0 || id >= 65500) && id != PING_ID {
        return Err(Error::InvalidRequest);
    }
    let mut value = json!({"type":"request","method":"GET","url":path,
        "params":{},"data":{},"transactionId":id,"timestamp":now_ms});
    if let Some(token) = session {
        if token.is_empty() || token.len() > 4096 {
            return Err(Error::InvalidRequest);
        }
        value["sessionToken"] = json!(token);
    }
    Ok(value)
}

pub fn read(path: ReadPath, id: u16, now_ms: u64, session: Option<&str>) -> Result<Value> {
    if id == PING_ID {
        return Err(Error::InvalidRequest);
    }
    request(path.v2(), id, now_ms, session)
}

pub fn ping(now_ms: u64, session: Option<&str>) -> Result<Value> {
    request("/v1/user/ping", PING_ID, now_ms, session)
}

pub fn peripheral(kind: crate::peripheral::Kind, id: u16, now_ms: u64, session: Option<&str>) -> Result<Value> {
    if id == PING_ID {
        return Err(Error::InvalidRequest);
    }
    let kind = kind.v2_type().ok_or(Error::InvalidRequest)?;
    let mut value = request("/v1/peripheral/param", id, now_ms, session)?;
    value["params"] = json!({"type":kind});
    Ok(value)
}

pub fn parity(id: u16, now_ms: u64, user_id: &str, timezone: &str, permanent_token: &str) -> Result<Value> {
    if id == PING_ID
        || user_id.is_empty()
        || user_id.len() > 128
        || timezone.is_empty()
        || timezone.len() > 128
        || permanent_token.len() > 4096
    {
        return Err(Error::InvalidRequest);
    }
    let mut value = request("/v1/user/parity", id, now_ms, None)?;
    value["data"] = json!({"userID":user_id,"userKey":"bWFrZWJsb2NrLXh0b29s",
        "timezone":timezone,"token":permanent_token});
    Ok(value)
}

/// The caller starts this only after parity explicitly requests a physical button press.
pub fn pairing_status(id: u16, now_ms: u64) -> Result<Value> {
    if id == PING_ID {
        return Err(Error::InvalidRequest);
    }
    request("/v1/user/auth-status", id, now_ms, None)
}

pub enum Incoming {
    Response { id: u16, code: i64, data: Value },
    Push(Value),
}

/// Return the device's actual transaction ID. The connection must match this against
/// its pending request; a push, old response or heartbeat cannot satisfy another read.
pub fn incoming(value: Value) -> Result<Incoming> {
    if value["type"] != "response" {
        if value["url"].as_str().is_none_or(|s| s.is_empty() || s.len() > 256) || !value["data"].is_object() {
            return Err(Error::InvalidResponse);
        }
        return Ok(Incoming::Push(value));
    }
    let id = value
        .get("transactionId")
        .filter(|v| !v.is_null())
        .unwrap_or(&value["data"]["transactionId"])
        .as_u64()
        .filter(|n| *n > 0 && (*n < 65500 || *n == u64::from(PING_ID)))
        .ok_or(Error::InvalidResponse)? as u16;
    let code = value["code"].as_i64().ok_or(Error::InvalidResponse)?;
    Ok(Incoming::Response { id, code, data: value["data"].clone() })
}

// Deliberately no Debug: these values may carry reusable credentials.
pub enum Authorization {
    Accepted { permanent_token: Option<String>, session_token: Option<String> },
    NeedsButton,
    Expired,
    Busy,
    Denied,
    Rejected(i64),
}

pub fn authorization(code: i64, data: &Value) -> Result<Authorization> {
    match code {
        0 => {
            match data.get("authState") {
                Some(Value::String(s)) if s == "WAITING_BUTTON_CONFIRM" => return Ok(Authorization::NeedsButton),
                Some(Value::String(s)) if s == "DENIED" => return Ok(Authorization::Denied),
                None | Some(Value::Null) => {}
                Some(Value::String(s)) if matches!(s.as_str(), "TOKEN_AUTHORIZED" | "BUTTON_AUTHORIZED") => {}
                _ => return Err(Error::InvalidResponse),
            }
            let token = |key: &str| -> Result<Option<String>> {
                match data.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(Value::String(s)) if s.len() <= 4096 => Ok((!s.is_empty()).then(|| s.clone())),
                    _ => Err(Error::InvalidResponse),
                }
            };
            if !data.is_object() {
                return Err(Error::InvalidResponse);
            }
            Ok(Authorization::Accepted { permanent_token: token("token")?, session_token: token("sessionToken")? })
        }
        406 => Ok(Authorization::NeedsButton),
        410 => Ok(Authorization::Expired),
        409 | 503 => Ok(Authorization::Busy),
        code => Ok(Authorization::Rejected(code)),
    }
}
