//! A test fixture for `runewatt:backup@0.1.0` (docs/plugins.md, "Backup storage"): keeps backups
//! in memory, in parts of 64 KiB, with upload and download state between steps like a real
//! storage service's sessions. Used by crates/runewatt-server/tests/integration/backup.rs, which
//! packages it itself. Do not install it anywhere real: what it keeps is gone when it stops.
use runewatt_plugin_sdk::backup::{self, Step};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

const PART: u32 = 64 << 10;

struct Fixture {
    kept: BTreeMap<String, Vec<u8>>,
    /// Uploads under way, by session.
    uploads: BTreeMap<String, Vec<u8>>,
    next_session: u64,
}

impl Fixture {
    fn step(&mut self, step: Step) -> Result<Value> {
        Ok(match step {
            Step::List => backup::listed(self.kept.keys().cloned().chain(["notes.txt".to_owned()]).collect()),
            Step::PutStart { name, size } => {
                self.next_session += 1;
                let session = format!("s{}", self.next_session);
                self.uploads.insert(session.clone(), Vec::with_capacity(size as usize));
                info!("putting {name}");
                backup::put_started(PART, Some(json!({ "session": session })))
            }
            Step::PutPart { transfer, offset, len, upload, .. } => {
                let bytes = transfer.read(offset, len)?;
                let buf = self.session(&upload)?;
                if buf.len() as u64 != offset {
                    return Err(Error::invalid(format!("expected offset {}, got {offset}", buf.len())));
                }
                buf.extend_from_slice(&bytes);
                backup::next(upload)
            }
            Step::PutFinish { name, size, upload } => {
                let session = session_id(&upload)?;
                let bytes = self.uploads.remove(&session).ok_or_else(|| Error::invalid("no such upload"))?;
                if bytes.len() as u64 != size {
                    return Err(Error::invalid(format!("got {} bytes of {size}", bytes.len())));
                }
                self.kept.insert(name, bytes);
                backup::done()
            }
            Step::GetStart { name } => {
                let size = self.kept.get(&name).ok_or_else(|| Error::Host(HostError::NotFound(name.clone())))?.len();
                backup::get_started(size as u64, PART, Some(json!({ "name": name })))
            }
            Step::GetPart { name, transfer, offset, len, download, .. } => {
                let bytes = self.kept.get(&name).ok_or_else(|| Error::Host(HostError::NotFound(name.clone())))?;
                let end = (offset + u64::from(len)).min(bytes.len() as u64) as usize;
                transfer.write(offset, &bytes[offset as usize..end])?;
                backup::next(download)
            }
            Step::Delete { name } => {
                self.kept.remove(&name);
                backup::done()
            }
        })
    }

    fn session(&mut self, upload: &Option<Value>) -> Result<&mut Vec<u8>> {
        let id = session_id(upload)?;
        self.uploads.get_mut(&id).ok_or_else(|| Error::invalid("no such upload"))
    }
}

fn session_id(upload: &Option<Value>) -> Result<String> {
    upload
        .as_ref()
        .and_then(|u| u["session"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| Error::invalid("the upload state was lost"))
}

impl Plugin for Fixture {
    fn init(_: Config) -> Result<Self> {
        Ok(Fixture { kept: BTreeMap::new(), uploads: BTreeMap::new(), next_session: 0 })
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match Step::from_call(&call) {
            Some(step) => self.step(step?).map(Some),
            None => Err(call.unsupported()),
        }
    }
}

export_plugin!(Fixture);
