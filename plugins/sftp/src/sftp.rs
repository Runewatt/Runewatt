//! An SFTP version 3 client (draft-ietf-secsh-filexfer-02, what OpenSSH and Dropbear serve) on
//! top of [`Ssh`]. Reads and writes go 32 KiB at a time, many in flight at once.

use crate::ssh::Ssh;
use crate::wire::{Reader, Writer};
use runewatt_plugin_sdk::prelude::*;
use std::collections::HashMap;

const INIT: u8 = 1;
const VERSION: u8 = 2;
const OPEN: u8 = 3;
const CLOSE: u8 = 4;
const READ: u8 = 5;
const WRITE: u8 = 6;
const OPENDIR: u8 = 11;
const READDIR: u8 = 12;
const REMOVE: u8 = 13;
const MKDIR: u8 = 14;
const STAT: u8 = 17;
const RENAME: u8 = 18;
const EXTENDED: u8 = 200;
const STATUS: u8 = 101;
const HANDLE: u8 = 102;
const DATA: u8 = 103;
const NAME: u8 = 104;
const ATTRS: u8 = 105;

pub const FXF_READ: u32 = 0x01;
pub const FXF_WRITE: u32 = 0x02;
pub const FXF_CREAT: u32 = 0x08;
pub const FXF_TRUNC: u32 = 0x10;

const FX_OK: u32 = 0;
const FX_EOF: u32 = 1;
const FX_NO_SUCH_FILE: u32 = 2;
const FX_PERMISSION_DENIED: u32 = 3;

const ATTR_SIZE: u32 = 0x01;
const ATTR_UIDGID: u32 = 0x02;
const ATTR_PERMISSIONS: u32 = 0x04;
const ATTR_ACMODTIME: u32 = 0x08;
const ATTR_EXTENDED: u32 = 0x8000_0000;

const S_IFMT: u32 = 0o170000;
const S_IFREG: u32 = 0o100000;

/// The most moved by one read or write request.
const CHUNK: usize = 32 << 10;
/// Requests in flight at once.
const IN_FLIGHT: usize = 64;
/// The longest SFTP packet taken.
const MAX_PACKET: usize = 256 << 10;
/// Directory pages read for one listing.
const MAX_PAGES: usize = 10_000;

#[derive(Debug, Default, Clone)]
pub struct Attrs {
    pub size: Option<u64>,
    pub permissions: Option<u32>,
}

impl Attrs {
    fn read(r: &mut Reader) -> Result<Attrs> {
        let flags = r.u32()?;
        let mut a = Attrs::default();
        if flags & ATTR_SIZE != 0 {
            a.size = Some(r.u64()?);
        }
        if flags & ATTR_UIDGID != 0 {
            r.u32()?;
            r.u32()?;
        }
        if flags & ATTR_PERMISSIONS != 0 {
            a.permissions = Some(r.u32()?);
        }
        if flags & ATTR_ACMODTIME != 0 {
            r.u32()?;
            r.u32()?;
        }
        if flags & ATTR_EXTENDED != 0 {
            for _ in 0..r.u32()? {
                r.string()?;
                r.string()?;
            }
        }
        Ok(a)
    }
}

/// An answer: its type and what follows the request id.
struct Answer {
    kind: u8,
    body: Vec<u8>,
}

impl Answer {
    fn reader(&self) -> Reader<'_> {
        Reader::new(&self.body)
    }

    /// The status code and message, if this is a status.
    fn status(&self) -> Option<(u32, String)> {
        if self.kind != STATUS {
            return None;
        }
        let mut r = self.reader();
        let code = r.u32().ok()?;
        Some((code, r.text().unwrap_or_default()))
    }
}

pub struct Client {
    ssh: Ssh,
    next_id: u32,
    posix_rename: bool,
    /// Set once the connection can't be trusted to carry on: the next step connects again.
    pub broken: bool,
}

fn failed(what: &str, code: u32, msg: &str) -> Error {
    let msg = if msg.is_empty() { format!("{what}: status {code}") } else { format!("{what}: {msg}") };
    match code {
        FX_NO_SUCH_FILE => Error::not_found(msg),
        FX_PERMISSION_DENIED => Error::Host(HostError::Denied(msg)),
        _ => Error::msg(msg),
    }
}

impl Client {
    pub fn start(ssh: Ssh) -> Result<Client> {
        let mut c = Client { ssh, next_id: 1, posix_rename: false, broken: false };
        let r = c.handshake();
        c.guard(r)?;
        Ok(c)
    }

    fn handshake(&mut self) -> Result<()> {
        let mut w = Writer::new(INIT);
        w.u32(3);
        self.send_packet(&w.0)?;
        let (kind, body) = self.packet()?;
        if kind != VERSION {
            return Err(Error::msg("the server didn't start SFTP"));
        }
        let mut r = Reader::new(&body);
        let version = r.u32()?;
        if version < 3 {
            return Err(Error::msg(format!("the server speaks SFTP version {version}; this plugin needs 3")));
        }
        while !r.is_empty() {
            let (name, data) = (r.text()?, r.text()?);
            if name == "posix-rename@openssh.com" && data == "1" {
                self.posix_rename = true;
            }
        }
        Ok(())
    }

    /// Marks the connection broken on any error that isn't the server's answer to a request.
    fn guard<T>(&mut self, r: Result<T>) -> Result<T> {
        if let Err(e) = &r
            && !matches!(e, Error::Host(HostError::NotFound(_) | HostError::Denied(_)))
        {
            self.broken = true;
        }
        r
    }

    fn send_packet(&mut self, typed: &[u8]) -> Result<()> {
        let mut frame = Vec::with_capacity(4 + typed.len());
        frame.extend_from_slice(&(typed.len() as u32).to_be_bytes());
        frame.extend_from_slice(typed);
        self.ssh.write(&frame)
    }

    fn packet(&mut self) -> Result<(u8, Vec<u8>)> {
        let len = self.ssh.read(4)?;
        let len = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
        if !(1..=MAX_PACKET).contains(&len) {
            return Err(Error::msg("the server sent a garbled SFTP packet"));
        }
        let mut body = self.ssh.read(len)?;
        let kind = body.remove(0);
        Ok((kind, body))
    }

    /// Sends a request; `fill` writes what follows its id. Returns the id.
    fn request(&mut self, kind: u8, fill: impl FnOnce(&mut Writer)) -> Result<u32> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let mut w = Writer::new(kind);
        w.u32(id);
        fill(&mut w);
        self.send_packet(&w.0)?;
        Ok(id)
    }

    /// The next answer and the request it answers.
    fn answer(&mut self) -> Result<(u32, Answer)> {
        let (kind, body) = self.packet()?;
        if body.len() < 4 {
            return Err(Error::msg("the server sent a garbled SFTP answer"));
        }
        let id = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        Ok((id, Answer { kind, body: body[4..].to_vec() }))
    }

    /// A request and its answer, one at a time.
    fn call(&mut self, kind: u8, fill: impl FnOnce(&mut Writer)) -> Result<Answer> {
        let id = self.request(kind, fill)?;
        let (got, a) = self.answer()?;
        if got != id {
            return Err(Error::msg("the server answered a different request"));
        }
        Ok(a)
    }

    /// Expects an OK status.
    fn ok(&mut self, what: &str, a: Answer) -> Result<()> {
        match a.status() {
            Some((FX_OK, _)) => Ok(()),
            Some((code, msg)) => Err(failed(what, code, &msg)),
            None => Err(Error::msg(format!("{what}: the server answered with {}", a.kind))),
        }
    }

    pub fn stat(&mut self, path: &str) -> Result<Option<Attrs>> {
        let r = self.stat_inner(path);
        self.guard(r)
    }

    fn stat_inner(&mut self, path: &str) -> Result<Option<Attrs>> {
        let a = self.call(STAT, |w| {
            w.string(path);
        })?;
        match a.kind {
            ATTRS => Ok(Some(Attrs::read(&mut a.reader())?)),
            _ => match a.status() {
                Some((FX_NO_SUCH_FILE, _)) => Ok(None),
                Some((code, msg)) => Err(failed(&format!("looking at {path}"), code, &msg)),
                None => Err(Error::msg("the server answered a stat with something else")),
            },
        }
    }

    /// Makes `dir` and the folders above it that are missing, for the owner only.
    pub fn make_dirs(&mut self, dir: &str) -> Result<()> {
        let r = self.make_dirs_inner(dir);
        self.guard(r)
    }

    fn make_dirs_inner(&mut self, dir: &str) -> Result<()> {
        let mut at = String::new();
        if dir.starts_with('/') {
            at.push('/');
        }
        for part in dir.split('/').filter(|p| !p.is_empty()) {
            if !at.is_empty() && !at.ends_with('/') {
                at.push('/');
            }
            at.push_str(part);
            if self.stat_inner(&at)?.is_some() {
                continue;
            }
            let a = self.call(MKDIR, |w| {
                w.string(&at).u32(ATTR_PERMISSIONS).u32(0o700);
            })?;
            self.ok(&format!("making the folder {at}"), a)?;
        }
        Ok(())
    }

    pub fn open(&mut self, path: &str, flags: u32) -> Result<Vec<u8>> {
        let r = self.open_inner(path, flags);
        self.guard(r)
    }

    fn open_inner(&mut self, path: &str, flags: u32) -> Result<Vec<u8>> {
        let a = self.call(OPEN, |w| {
            w.string(path).u32(flags).u32(ATTR_PERMISSIONS).u32(0o600);
        })?;
        if a.kind == HANDLE {
            return Ok(a.reader().string()?.to_vec());
        }
        let (code, msg) = a.status().unwrap_or((u32::MAX, String::new()));
        Err(failed(&format!("opening {path}"), code, &msg))
    }

    pub fn close(&mut self, handle: &[u8]) -> Result<()> {
        let r = self.call(CLOSE, |w| {
            w.string(handle);
        });
        let r = r.and_then(|a| self.ok("closing a file", a));
        self.guard(r)
    }

    /// Writes all of `data` at `offset`.
    pub fn write_all(&mut self, handle: &[u8], offset: u64, data: &[u8]) -> Result<()> {
        let r = self.write_inner(handle, offset, data);
        self.guard(r)
    }

    fn write_inner(&mut self, handle: &[u8], offset: u64, data: &[u8]) -> Result<()> {
        let mut chunks = data.chunks(CHUNK).enumerate().peekable();
        let mut waiting = 0usize;
        while chunks.peek().is_some() || waiting > 0 {
            while waiting < IN_FLIGHT
                && let Some((i, chunk)) = chunks.next()
            {
                self.request(WRITE, |w| {
                    w.string(handle).u64(offset + (i * CHUNK) as u64).string(chunk);
                })?;
                waiting += 1;
            }
            let (_, a) = self.answer()?;
            waiting -= 1;
            self.ok("writing", a)?;
        }
        Ok(())
    }

    /// Exactly `len` bytes from `offset`.
    pub fn read_exact(&mut self, handle: &[u8], offset: u64, len: usize) -> Result<Vec<u8>> {
        let r = self.read_inner(handle, offset, len);
        self.guard(r)
    }

    fn read_inner(&mut self, handle: &[u8], offset: u64, len: usize) -> Result<Vec<u8>> {
        let mut out = vec![0u8; len];
        // Ranges still to fetch, as (start, len) within `out`.
        let mut todo: Vec<(usize, usize)> = (0..len).step_by(CHUNK).map(|s| (s, CHUNK.min(len - s))).collect();
        todo.reverse();
        let mut asked: HashMap<u32, (usize, usize)> = HashMap::new();
        while !todo.is_empty() || !asked.is_empty() {
            while asked.len() < IN_FLIGHT
                && let Some((start, n)) = todo.pop()
            {
                let id = self.request(READ, |w| {
                    w.string(handle).u64(offset + start as u64).u32(n as u32);
                })?;
                asked.insert(id, (start, n));
            }
            let (id, a) = self.answer()?;
            let (start, n) =
                asked.remove(&id).ok_or_else(|| Error::msg("the server answered a read nobody asked for"))?;
            match a.kind {
                DATA => {
                    let data = a.reader().string()?.to_vec();
                    if data.is_empty() || data.len() > n {
                        return Err(Error::msg("the server sent a read of the wrong size"));
                    }
                    out[start..start + data.len()].copy_from_slice(&data);
                    // Servers may send less than asked: the rest is asked for again.
                    if data.len() < n {
                        todo.push((start + data.len(), n - data.len()));
                    }
                }
                _ => match a.status() {
                    Some((FX_EOF, _)) => {
                        return Err(Error::msg(format!("the file ends before byte {}", offset + start as u64)));
                    }
                    Some((code, msg)) => return Err(failed("reading", code, &msg)),
                    None => return Err(Error::msg("the server answered a read with something else")),
                },
            }
        }
        Ok(out)
    }

    /// The regular files in `dir`, or None if there's no such folder.
    pub fn files(&mut self, dir: &str) -> Result<Option<Vec<String>>> {
        let r = self.files_inner(dir);
        self.guard(r)
    }

    fn files_inner(&mut self, dir: &str) -> Result<Option<Vec<String>>> {
        let a = self.call(OPENDIR, |w| {
            w.string(dir);
        })?;
        let handle = match a.kind {
            HANDLE => a.reader().string()?.to_vec(),
            _ => match a.status() {
                Some((FX_NO_SUCH_FILE, _)) => return Ok(None),
                Some((code, msg)) => return Err(failed(&format!("opening the folder {dir}"), code, &msg)),
                None => return Err(Error::msg("the server answered OPENDIR with something else")),
            },
        };
        let mut names = Vec::new();
        for _ in 0..MAX_PAGES {
            let a = self.call(READDIR, |w| {
                w.string(&handle);
            })?;
            if a.kind != NAME {
                match a.status() {
                    Some((FX_EOF, _)) => break,
                    Some((code, msg)) => return Err(failed(&format!("listing {dir}"), code, &msg)),
                    None => return Err(Error::msg("the server answered READDIR with something else")),
                }
            }
            let mut r = a.reader();
            for _ in 0..r.u32()? {
                let name = r.text()?;
                let long = r.text()?;
                let attrs = Attrs::read(&mut r)?;
                let regular = match attrs.permissions {
                    Some(p) => p & S_IFMT == S_IFREG,
                    None => long.starts_with('-'),
                };
                if regular && name != "." && name != ".." {
                    names.push(name);
                }
            }
        }
        self.close(&handle)?;
        Ok(Some(names))
    }

    /// Removes `path`; false if it wasn't there.
    pub fn remove(&mut self, path: &str) -> Result<bool> {
        let r = self.remove_inner(path);
        self.guard(r)
    }

    fn remove_inner(&mut self, path: &str) -> Result<bool> {
        let a = self.call(REMOVE, |w| {
            w.string(path);
        })?;
        match a.status() {
            Some((FX_OK, _)) => Ok(true),
            Some((FX_NO_SUCH_FILE, _)) => Ok(false),
            Some((code, msg)) => Err(failed(&format!("deleting {path}"), code, &msg)),
            None => Err(Error::msg("the server answered REMOVE with something else")),
        }
    }

    /// Renames `from` to `to`, replacing `to` if it's there.
    pub fn replace(&mut self, from: &str, to: &str) -> Result<()> {
        let r = self.replace_inner(from, to);
        self.guard(r)
    }

    fn replace_inner(&mut self, from: &str, to: &str) -> Result<()> {
        let what = format!("renaming {from} to {to}");
        if self.posix_rename {
            let a = self.call(EXTENDED, |w| {
                w.string("posix-rename@openssh.com").string(from).string(to);
            })?;
            return self.ok(&what, a);
        }
        // Plain SFTP 3 won't rename over a file.
        self.remove_inner(to)?;
        let a = self.call(RENAME, |w| {
            w.string(from).string(to);
        })?;
        self.ok(&what, a)
    }
}
