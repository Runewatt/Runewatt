//! `runewatt:backup@0.1.0`: keep Runewatt's off-site backup copies (docs/plugins.md, "Backup
//! storage"). The server asks through `on_service_call` in the reserved `runewatt_backup`
//! domain, one short step at a time, so a large backup goes up and comes back in parts.
//! [`Step::from_call`] reads a step; [`Transfer::read`] and [`Transfer::write`] move a part.
//!
//! A plugin that uses this module declares `"extensions": ["runewatt:backup@0.1.0"]` and
//! requests `backups:store` in its manifest. Backups reach it encrypted, and the key never
//! does.
//!
//! ```ignore
//! use runewatt_plugin_sdk::backup::{self, Step};
//!
//! fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
//!     match Step::from_call(&call) {
//!         Some(step) => self.backup(step?).map(Some),
//!         None => Err(call.unsupported()),
//!     }
//! }
//!
//! fn backup(&mut self, step: Step) -> Result<Value> {
//!     match step {
//!         Step::List => Ok(backup::listed(self.names()?)),
//!         Step::PutStart { name, .. } => Ok(backup::put_started(1 << 20, Some(self.open_session(&name)?))),
//!         Step::PutPart { transfer, offset, len, upload, .. } => {
//!             let bytes = transfer.read(offset, len)?;
//!             self.append(&upload, offset, &bytes)?;
//!             Ok(backup::next(upload))
//!         }
//!         // ...
//!     }
//! }
//! ```

use crate::bindings::runewatt::backup::transfer as w;
use crate::{Error, HostError, Result, ServiceCall, Value, json};

/// The domain the server's steps come in.
pub const DOMAIN: &str = "runewatt_backup";
/// The largest part: the largest HTTP request body a plugin may send.
pub const PART_MAX: u32 = 1 << 20;
/// The smallest part size a plugin may ask for.
pub const PART_MIN: u32 = 64 << 10;

impl From<w::Error> for Error {
    fn from(e: w::Error) -> Self {
        Error::Host(match e {
            w::Error::Denied(m) => HostError::Denied(m),
            w::Error::NotFound(m) => HostError::NotFound(m),
            w::Error::Invalid(m) => HostError::Invalid(m),
        })
    }
}

/// The backup a step moves a part of. Good only during that step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer(pub String);

impl Transfer {
    /// `len` bytes of the backup being put, from `offset` (fewer at the end).
    pub fn read(&self, offset: u64, len: u32) -> Result<Vec<u8>> {
        Ok(w::read(&self.0, offset, len)?)
    }

    /// The next bytes of the backup being brought back, starting at `offset`, in order.
    pub fn write(&self, offset: u64, data: &[u8]) -> Result<()> {
        Ok(w::write(&self.0, offset, data)?)
    }
}

/// One step the server asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Answer with [`listed`]: the files there.
    List,
    /// Begin putting `name` (`size` bytes). Answer with [`put_started`].
    PutStart { name: String, size: u64 },
    /// Read `len` bytes from `offset` with `transfer` and send them. Answer with [`next`].
    PutPart { name: String, size: u64, transfer: Transfer, offset: u64, len: u32, upload: Option<Value> },
    /// Every part is sent: finish. Answer with [`done`].
    PutFinish { name: String, size: u64, upload: Option<Value> },
    /// Begin bringing back `name`. Answer with [`get_started`].
    GetStart { name: String },
    /// Fetch `len` bytes from `offset` and hand them over with `transfer`. Answer with [`next`].
    GetPart { name: String, size: u64, transfer: Transfer, offset: u64, len: u32, download: Option<Value> },
    /// Delete `name`. Answer with [`done`].
    Delete { name: String },
}

impl Step {
    /// The step `call` asks for, or `None` if it isn't one of the server's backup steps.
    pub fn from_call(call: &ServiceCall) -> Option<Result<Step>> {
        (call.domain == DOMAIN).then(|| Step::parse(&call.service, &call.data))
    }

    fn parse(service: &str, d: &Value) -> Result<Step> {
        let s = |k: &str| d.get(k).and_then(Value::as_str).map(str::to_owned).ok_or_else(|| missing(k));
        let n = |k: &str| d.get(k).and_then(Value::as_u64).ok_or_else(|| missing(k));
        let state = |k: &str| d.get(k).filter(|v| !v.is_null()).cloned();
        let transfer = || s("transfer").map(Transfer);
        let len = || n("len").map(|l| l.min(PART_MAX as u64) as u32);
        Ok(match service {
            "list" => Step::List,
            "put_start" => Step::PutStart { name: s("name")?, size: n("size")? },
            "put_part" => Step::PutPart {
                name: s("name")?,
                size: n("size")?,
                transfer: transfer()?,
                offset: n("offset")?,
                len: len()?,
                upload: state("upload"),
            },
            "put_finish" => Step::PutFinish { name: s("name")?, size: n("size")?, upload: state("upload") },
            "get_start" => Step::GetStart { name: s("name")? },
            "get_part" => Step::GetPart {
                name: s("name")?,
                size: n("size")?,
                transfer: transfer()?,
                offset: n("offset")?,
                len: len()?,
                download: state("download"),
            },
            "delete" => Step::Delete { name: s("name")? },
            other => return Err(Error::unsupported(format!("backup step {other}"))),
        })
    }
}

fn missing(key: &str) -> Error {
    Error::invalid(format!("the backup step has no {key}"))
}

/// The answer to [`Step::List`].
pub fn listed(names: Vec<String>) -> Value {
    json!({ "names": names })
}

/// The answer to [`Step::PutStart`]: the part size (clamped to [`PART_MIN`]..=[`PART_MAX`])
/// and the state the next step gets back as `upload`.
pub fn put_started(part_size: u32, upload: Option<Value>) -> Value {
    json!({ "part_size": part_size.clamp(PART_MIN, PART_MAX), "upload": upload })
}

/// The answer to [`Step::GetStart`]: the backup's size, the part size, and the state the
/// next step gets back as `download`.
pub fn get_started(size: u64, part_size: u32, download: Option<Value>) -> Value {
    json!({ "size": size, "part_size": part_size.clamp(PART_MIN, PART_MAX), "download": download })
}

/// The answer to a part: the state the next step gets back.
pub fn next(state: Option<Value>) -> Value {
    json!({ "upload": state.clone(), "download": state })
}

/// The answer to [`Step::PutFinish`] and [`Step::Delete`].
pub fn done() -> Value {
    json!({})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(service: &str, data: Value) -> ServiceCall {
        ServiceCall {
            domain: DOMAIN.into(),
            service: service.into(),
            entity_ids: vec![],
            data,
            context_id: String::new(),
            user_id: None,
            return_response: true,
        }
    }

    #[test]
    fn steps_are_read_from_the_servers_calls() {
        let put = call(
            "put_part",
            json!({"name": "runewatt-20261130-030000.rwbackup", "size": 10, "transfer": "t", "offset": 4, "len": 9_000_000, "upload": {"url": "u"}}),
        );
        assert_eq!(
            Step::from_call(&put).unwrap().unwrap(),
            Step::PutPart {
                name: "runewatt-20261130-030000.rwbackup".into(),
                size: 10,
                transfer: Transfer("t".into()),
                offset: 4,
                len: PART_MAX,
                upload: Some(json!({"url": "u"})),
            }
        );
        assert_eq!(Step::from_call(&call("list", json!({}))).unwrap().unwrap(), Step::List);
        assert!(Step::from_call(&call("put_start", json!({"name": "b"}))).unwrap().is_err());
        let mut other = call("list", json!({}));
        other.domain = "light".into();
        assert!(Step::from_call(&other).is_none());
        assert_eq!(put_started(1, None)["part_size"], PART_MIN);
    }
}
