//! SFTP for Runewatt's backup copies (`runewatt:backup@0.1.0`, docs/backups.md): a NAS or any
//! machine on the LAN running an SSH server.
//!
//! It speaks SSH itself ([`ssh`]) through a `lan:tcp` grant for the host and port you enter.
//! It signs in with an ed25519 key of its own, made on first start and kept in its storage:
//! put the line it shows into the account's `~/.ssh/authorized_keys`. A password works too.
//! The server's host key is trusted the first time and checked every time after, or pinned
//! with the fingerprint you enter.
//!
//! A copy goes up as `name.part`, a part of 1 MiB per step, and is renamed into place when
//! every byte is there, so a half-sent copy never looks like a backup. Each step opens and
//! closes the file again, so a dropped connection costs one reconnect, not the copy.

mod sftp;
mod ssh;
mod wire;

use ed25519_dalek::SigningKey;
use runewatt_plugin_sdk::backup::{self, Step};
use runewatt_plugin_sdk::prelude::*;
use sftp::{Client, FXF_CREAT, FXF_READ, FXF_TRUNC, FXF_WRITE};
use ssh::Ssh;

/// The part size: the most the server hands over in one step.
const PART: u32 = backup::PART_MAX;
const DEFAULT_FOLDER: &str = "runewatt-backups";

struct Sftp {
    host: String,
    port: u16,
    user: String,
    password: Option<String>,
    folder: String,
    /// The fingerprint given under Host key, if any.
    pin: Option<String>,
    key: SigningKey,
    conn: Option<Client>,
}

fn text(c: &Value, key: &str) -> String {
    c[key].as_str().unwrap_or_default().trim().to_owned()
}

/// This plugin's own sign-in key, made the first time.
fn own_key() -> Result<SigningKey> {
    if let Some(seed) = storage::get("key")?
        && let Ok(seed) = <[u8; 32]>::try_from(seed.as_slice())
    {
        return Ok(SigningKey::from_bytes(&seed));
    }
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| Error::msg(format!("random: {e}")))?;
    storage::set("key", &seed)?;
    let key = SigningKey::from_bytes(&seed);
    info!("made a sign-in key: {}", ssh::authorized_line(&key));
    Ok(key)
}

/// A backup's name as the server gives it: one plain file name.
fn file_name(name: &str) -> Result<&str> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        return Err(Error::invalid(format!("{name:?} isn't a file name")));
    }
    Ok(name)
}

impl Sftp {
    fn owner(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    fn path(&self, name: &str) -> Result<String> {
        let name = file_name(name)?;
        Ok(if self.folder.is_empty() { name.to_owned() } else { format!("{}/{name}", self.folder) })
    }

    /// The host key fingerprint to insist on: the one given, or the one seen first.
    fn pin(&self) -> Result<Option<String>> {
        if self.pin.is_some() {
            return Ok(self.pin.clone());
        }
        let kept = storage::get("host_key")?.and_then(|b| String::from_utf8(b).ok());
        Ok(kept.and_then(|k| k.strip_prefix(&format!("{}|", self.owner())).map(str::to_owned)))
    }

    fn connect(&mut self) -> Result<Client> {
        let pin = self.pin()?;
        let (mut s, fp) = Ssh::connect(&self.host, self.port, pin.as_deref())?;
        if pin.is_none() {
            storage::set("host_key", format!("{}|{fp}", self.owner()).as_bytes())?;
            info!("first connection to {}: trusting its host key {fp}", self.owner());
        }
        s.sign_in(&self.user, &self.key, self.password.as_deref())?;
        s.start_sftp()?;
        Client::start(s)
    }

    /// `f` on the connection, made if there's none. A kept connection that turns out to have
    /// dropped (an idle NAS may close it) is made again once.
    fn with<T>(&mut self, mut f: impl FnMut(&mut Client) -> Result<T>) -> Result<T> {
        let reused = self.conn.is_some();
        let mut c = match self.conn.take() {
            Some(c) => c,
            None => self.connect()?,
        };
        let r = f(&mut c);
        if !c.broken {
            self.conn = Some(c);
            return r;
        }
        let Err(e) = r else { return r };
        if !reused {
            return Err(e);
        }
        info!("the connection to {} dropped ({e}); connecting again", self.owner());
        let mut c = self.connect()?;
        let r = f(&mut c);
        if !c.broken {
            self.conn = Some(c);
        }
        r
    }

    fn step(&mut self, step: Step) -> Result<Value> {
        Ok(match step {
            Step::List => {
                let folder = if self.folder.is_empty() { ".".to_owned() } else { self.folder.clone() };
                let names = self.with(|c| c.files(&folder))?.unwrap_or_default();
                backup::listed(names.into_iter().filter(|n| !n.ends_with(".part")).collect())
            }
            Step::PutStart { name, .. } => {
                let part = format!("{}.part", self.path(&name)?);
                let folder = self.folder.clone();
                self.with(|c| {
                    if !folder.is_empty() {
                        c.make_dirs(&folder)?;
                    }
                    let h = c.open(&part, FXF_WRITE | FXF_CREAT | FXF_TRUNC)?;
                    c.close(&h)
                })?;
                backup::put_started(PART, None)
            }
            Step::PutPart { name, transfer, offset, len, upload, .. } => {
                let part = format!("{}.part", self.path(&name)?);
                let bytes = transfer.read(offset, len)?;
                self.with(|c| {
                    let h = c.open(&part, FXF_WRITE)?;
                    c.write_all(&h, offset, &bytes)?;
                    c.close(&h)
                })?;
                backup::next(upload)
            }
            Step::PutFinish { name, size, .. } => {
                let path = self.path(&name)?;
                let part = format!("{path}.part");
                self.with(|c| match c.stat(&part)? {
                    Some(a) if a.size == Some(size) => c.replace(&part, &path),
                    Some(a) => Err(Error::msg(format!(
                        "{part} has {} bytes, not the {size} sent",
                        a.size.map_or("an unknown number of".into(), |s| s.to_string())
                    ))),
                    // Renamed already, by a try whose answer was lost.
                    None if c.stat(&path)?.and_then(|a| a.size) == Some(size) => Ok(()),
                    None => Err(Error::not_found(format!("{part} is gone"))),
                })?;
                info!("kept {name} ({size} bytes) on {}", self.host);
                self.conn = None;
                backup::done()
            }
            Step::GetStart { name } => {
                let path = self.path(&name)?;
                let attrs = self.with(|c| c.stat(&path))?.ok_or_else(|| Error::not_found(format!("no {path}")))?;
                let size = attrs.size.ok_or_else(|| Error::msg(format!("the server won't say how big {path} is")))?;
                backup::get_started(size, PART, None)
            }
            Step::GetPart { name, size, transfer, offset, len, download } => {
                let path = self.path(&name)?;
                let bytes = self.with(|c| {
                    let h = c.open(&path, FXF_READ)?;
                    let bytes = c.read_exact(&h, offset, len as usize)?;
                    c.close(&h)?;
                    Ok(bytes)
                })?;
                transfer.write(offset, &bytes)?;
                if offset + u64::from(len) >= size {
                    self.conn = None;
                }
                backup::next(download)
            }
            Step::Delete { name } => {
                let path = self.path(&name)?;
                self.with(|c| c.remove(&path))?;
                backup::done()
            }
        })
    }
}

impl Plugin for Sftp {
    fn init(c: Config) -> Result<Self> {
        let c = c.0;
        let (host, user) = (text(&c, "host"), text(&c, "user"));
        if host.is_empty() || user.is_empty() {
            return Err(Error::needs_setup("give the server's address and the account to sign in as"));
        }
        let port = c["port"].as_u64().unwrap_or(22);
        let port =
            u16::try_from(port).ok().filter(|p| *p > 0).ok_or_else(|| Error::invalid("the port is 1 to 65535"))?;
        let folder = text(&c, "folder");
        let folder = if c.get("folder").is_none() { DEFAULT_FOLDER.to_owned() } else { folder };
        let folder = folder.trim_end_matches('/').to_owned();
        if folder.split('/').any(|p| p == "..") || folder.contains('\0') {
            return Err(Error::invalid("the folder can't have .. in it"));
        }
        let password = Some(c["password"].as_str().unwrap_or_default().to_owned()).filter(|p| !p.is_empty());
        let pin = Some(text(&c, "host_key")).filter(|p| !p.is_empty());
        let mut me = Sftp { host, port, user, password, folder, pin, key: own_key()?, conn: None };
        // Sign in now, so a missing key or a changed host key shows up before the first backup.
        // A server that's off for now only gets a warning: the next backup tries again.
        match me.connect() {
            Ok(c) => me.conn = Some(c),
            Err(e @ Error::Host(HostError::Denied(_) | HostError::Invalid(_))) => return Err(e),
            Err(e) => warn!("can't reach {} yet ({e}); the next backup tries again", me.owner()),
        }
        Ok(me)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match Step::from_call(&call) {
            Some(step) => self.step(step?).map(Some),
            None => Err(call.unsupported()),
        }
    }
}

export_plugin!(Sftp);
