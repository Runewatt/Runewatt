//! Plugins that keep off-site backup copies (`runewatt:backup@0.1.0`, docs/plugins.md "Backup
//! storage"). [`PluginStore`] drives a plugin through the steps (`list`, `put_start`,
//! `put_part`, ...), one short service call each, in the reserved `runewatt_backup` domain;
//! [`Transfers`] hands the plugin the part a step names (`transfer.read`) and takes the part it
//! brings back (`transfer.write`), through the bridge.
//!
//! A transfer id is good only during the step that names it, for the plugin it was given to:
//! another plugin, or the same one after the step, gets `not-found`. Backups are encrypted
//! before they get here (backup.rs), so a plugin only ever holds files it can't open.

use crate::backups::is_backup_name;
use anyhow::{Context as _, Result, anyhow, bail};
use parking_lot::Mutex;
use runewatt_plugin_host::bridge::{BACKUP_PART_MAX, BridgeError, BridgeResult};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::PluginSystem;

/// The capability a plugin needs ([`runewatt_pkg::capability::BACKUPS_STORE`]).
pub const CAPABILITY: &str = runewatt_pkg::capability::BACKUPS_STORE;
/// The smallest part size a plugin may ask for.
pub const PART_MIN: u64 = 64 << 10;
/// The most JSON a plugin keeps between steps.
pub const STATE_MAX: usize = 4096;

/// The transfers a step has open.
#[derive(Default)]
pub struct Transfers {
    open: Mutex<HashMap<String, Arc<Open>>>,
}

struct Open {
    plugin: String,
    size: u64,
    way: Way,
}

enum Way {
    /// The plugin reads the backup at this path.
    Put(PathBuf),
    /// The plugin writes the backup coming back.
    Get(Arc<tokio::sync::Mutex<Incoming>>),
}

/// A backup coming back: the file it goes into and how much has come.
pub struct Incoming {
    file: tokio::fs::File,
    len: u64,
}

/// A transfer, open while this lives.
pub struct Ticket {
    transfers: Arc<Transfers>,
    pub id: String,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.transfers.open.lock().remove(&self.id);
    }
}

impl Transfers {
    fn open(self: &Arc<Self>, plugin: &str, size: u64, way: Way) -> Ticket {
        let id: String = {
            use rand::Rng;
            let mut rng = rand::rngs::OsRng;
            (0..32).map(|_| char::from(b"0123456789abcdef"[rng.gen_range(0..16)])).collect()
        };
        self.open.lock().insert(id.clone(), Arc::new(Open { plugin: plugin.to_owned(), size, way }));
        Ticket { transfers: self.clone(), id }
    }

    fn find(&self, plugin: &str, id: &str) -> BridgeResult<Arc<Open>> {
        match self.open.lock().get(id) {
            Some(o) if o.plugin == plugin => Ok(o.clone()),
            _ => Err(BridgeError::NotFound("no such transfer, or it has ended".into())),
        }
    }

    /// `transfer.read`: `len` bytes from `offset` of the backup being put (fewer at the end).
    pub async fn read(&self, plugin: &str, id: &str, offset: u64, len: u32) -> BridgeResult<Vec<u8>> {
        let o = self.find(plugin, id)?;
        let Way::Put(path) = &o.way else {
            return Err(BridgeError::NotFound("this transfer brings a backup back".into()));
        };
        if len as usize > BACKUP_PART_MAX {
            return Err(BridgeError::Invalid("a part is at most 1 MiB".into()));
        }
        if offset > o.size {
            return Err(BridgeError::Invalid(format!("offset {offset} is past the end ({})", o.size)));
        }
        let n = u64::from(len).min(o.size - offset) as usize;
        let path = path.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
            use std::io::{Read, Seek, SeekFrom};
            let mut f = std::fs::File::open(path)?;
            f.seek(SeekFrom::Start(offset))?;
            let mut buf = vec![0; n];
            f.read_exact(&mut buf)?;
            Ok(buf)
        })
        .await
        .map_err(|e| BridgeError::Internal(e.to_string()))?
        .map_err(|e| BridgeError::Unavailable(format!("reading the backup: {e}")))
    }

    /// `transfer.write`: the next part of the backup coming back, which starts at `offset`.
    pub async fn write(&self, plugin: &str, id: &str, offset: u64, data: Vec<u8>) -> BridgeResult<()> {
        use tokio::io::AsyncWriteExt;
        let o = self.find(plugin, id)?;
        let Way::Get(incoming) = &o.way else {
            return Err(BridgeError::NotFound("this transfer puts a backup".into()));
        };
        if data.len() > BACKUP_PART_MAX {
            return Err(BridgeError::Invalid("a part is at most 1 MiB".into()));
        }
        let mut i = incoming.lock().await;
        if offset != i.len {
            return Err(BridgeError::Invalid(format!("parts go in order: the next starts at {}, not {offset}", i.len)));
        }
        if i.len + data.len() as u64 > o.size {
            return Err(BridgeError::Invalid(format!("that goes past the end ({})", o.size)));
        }
        i.file.write_all(&data).await.map_err(|e| BridgeError::Unavailable(format!("saving the backup: {e}")))?;
        i.len += data.len() as u64;
        Ok(())
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.open.lock().is_empty()
    }
}

/// The loaded plugins granted `capability` (such as [`CAPABILITY`]): id and name.
pub fn granted(sys: &PluginSystem, capability: &str) -> Vec<(String, String)> {
    sys.manager
        .list()
        .into_iter()
        .filter(|(info, _)| info.granted.iter().any(|g| g == capability))
        .map(|(info, _)| (info.id, info.name))
        .collect()
}

/// A plugin that keeps off-site copies.
pub struct PluginStore {
    sys: Arc<PluginSystem>,
    id: String,
    name: String,
}

impl PluginStore {
    /// The plugin `id`, if it's running and may keep backups.
    pub fn new(sys: Arc<PluginSystem>, id: &str) -> Result<Self> {
        let Some((info, _)) =
            sys.manager.list().into_iter().find(|(i, _)| {
                runewatt_pkg::official_ids::canonical(&i.id) == runewatt_pkg::official_ids::canonical(id)
            })
        else {
            bail!("the plugin {id} isn't installed, or is turned off");
        };
        if !info.granted.iter().any(|g| g == CAPABILITY) {
            bail!("the plugin {} isn't allowed to keep backups ({CAPABILITY})", info.name);
        }
        Ok(Self { sys, id: info.id, name: info.name })
    }

    /// Where copies go, for people: the plugin's name.
    pub fn place(&self) -> String {
        self.name.clone()
    }

    fn transfers(&self) -> &Arc<Transfers> {
        &self.sys.bridge.backup_transfers
    }

    /// One step: the plugin's answer, an object.
    async fn step(&self, service: &str, data: Value) -> Result<Value> {
        let answer = self
            .sys
            .manager
            .backup_call(&self.id, service, data)
            .await
            .map_err(|e| anyhow!("{} ({service}): {e}", self.name))?
            .unwrap_or_else(|| json!({}));
        if !answer.is_object() {
            bail!("{} answered the {service} step with something that isn't an object", self.name);
        }
        Ok(answer)
    }

    /// The backups there, newest first.
    pub async fn list(&self) -> Result<Vec<String>> {
        let r = self.step("list", json!({})).await?;
        let names = r.get("names").and_then(Value::as_array).ok_or_else(|| anyhow!("{} listed no names", self.name))?;
        let mut names: Vec<String> =
            names.iter().filter_map(Value::as_str).filter(|n| is_backup_name(n)).map(str::to_owned).collect();
        names.sort();
        names.dedup();
        names.reverse();
        Ok(names)
    }

    /// Put the backup at `path` there as `name`.
    pub async fn put(&self, name: &str, path: &Path) -> Result<()> {
        let size = tokio::fs::metadata(path).await.with_context(|| format!("reading {}", path.display()))?.len();
        let start = self.step("put_start", json!({"name": name, "size": size})).await?;
        let part = self.part_size(&start)?;
        let mut upload = self.state(&start, "upload")?;
        let mut offset = 0;
        while offset < size {
            let len = part.min(size - offset);
            let ticket = self.transfers().open(&self.id, size, Way::Put(path.to_owned()));
            let r = self
                .step(
                    "put_part",
                    json!({"name": name, "size": size, "transfer": ticket.id, "offset": offset, "len": len, "upload": upload}),
                )
                .await?;
            drop(ticket);
            upload = self.state(&r, "upload")?;
            offset += len;
        }
        self.step("put_finish", json!({"name": name, "size": size, "upload": upload})).await?;
        Ok(())
    }

    /// Bring the copy `name` back, into `out`.
    pub async fn get(&self, name: &str, out: tokio::fs::File) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        let start = self.step("get_start", json!({"name": name})).await?;
        let size = start.get("size").and_then(Value::as_u64).ok_or_else(|| anyhow!("{} gave no size", self.name))?;
        if size > crate::backups::MAX_UPLOAD {
            bail!("{} says that file is larger than any backup", self.name);
        }
        let part = self.part_size(&start)?;
        let mut download = self.state(&start, "download")?;
        let incoming = Arc::new(tokio::sync::Mutex::new(Incoming { file: out, len: 0 }));
        loop {
            let offset = incoming.lock().await.len;
            if offset >= size {
                break;
            }
            let len = part.min(size - offset);
            let ticket = self.transfers().open(&self.id, size, Way::Get(incoming.clone()));
            let r = self
                .step(
                    "get_part",
                    json!({"name": name, "size": size, "transfer": ticket.id, "offset": offset, "len": len, "download": download}),
                )
                .await?;
            drop(ticket);
            let got = incoming.lock().await.len - offset;
            if got != len {
                bail!("{} handed over {got} bytes of the {len} asked for", self.name);
            }
            download = self.state(&r, "download")?;
        }
        let mut i = incoming.lock().await;
        i.file.flush().await?;
        i.file.sync_all().await?;
        Ok(())
    }

    /// Delete the copy `name`.
    pub async fn delete(&self, name: &str) -> Result<()> {
        self.step("delete", json!({"name": name})).await.map(drop)
    }

    fn part_size(&self, r: &Value) -> Result<u64> {
        match r.get("part_size").and_then(Value::as_u64) {
            Some(n) if (PART_MIN..=BACKUP_PART_MAX as u64).contains(&n) => Ok(n),
            _ => bail!("{} asked for parts of a size other than 64 KiB to 1 MiB", self.name),
        }
    }

    fn state(&self, r: &Value, key: &str) -> Result<Value> {
        let v = r.get(key).cloned().unwrap_or(Value::Null);
        if v.to_string().len() > STATE_MAX {
            bail!("{} keeps more than 4 KiB between steps", self.name);
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn transfers_are_the_plugins_and_last_only_while_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b");
        std::fs::write(&path, b"0123456789").unwrap();
        let t = Arc::new(Transfers::default());
        let ticket = t.open("a.b", 10, Way::Put(path.clone()));
        assert_eq!(t.read("a.b", &ticket.id, 4, 100).await.unwrap(), b"456789");
        assert_eq!(t.read("a.b", &ticket.id, 10, 5).await.unwrap(), b"");
        assert!(matches!(t.read("a.b", &ticket.id, 11, 5).await, Err(BridgeError::Invalid(_))));
        assert!(matches!(t.read("c.d", &ticket.id, 0, 5).await, Err(BridgeError::NotFound(_))));
        assert!(matches!(t.write("a.b", &ticket.id, 0, vec![1]).await, Err(BridgeError::NotFound(_))));
        let id = ticket.id.clone();
        drop(ticket);
        assert!(t.is_empty());
        assert!(matches!(t.read("a.b", &id, 0, 5).await, Err(BridgeError::NotFound(_))));

        let out = tokio::fs::File::create(dir.path().join("out")).await.unwrap();
        let incoming = Arc::new(tokio::sync::Mutex::new(Incoming { file: out, len: 0 }));
        let ticket = t.open("a.b", 4, Way::Get(incoming.clone()));
        t.write("a.b", &ticket.id, 0, vec![1, 2]).await.unwrap();
        assert!(matches!(t.write("a.b", &ticket.id, 0, vec![1]).await, Err(BridgeError::Invalid(_))));
        assert!(matches!(t.write("a.b", &ticket.id, 2, vec![3, 4, 5]).await, Err(BridgeError::Invalid(_))));
        t.write("a.b", &ticket.id, 2, vec![3, 4]).await.unwrap();
        assert!(matches!(t.read("a.b", &ticket.id, 0, 1).await, Err(BridgeError::NotFound(_))));
        assert_eq!(incoming.lock().await.len, 4);
    }
}
