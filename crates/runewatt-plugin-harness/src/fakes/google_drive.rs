//! Simulated Google Drive: the OAuth device flow for limited-input devices on
//! oauth2.googleapis.com, and Drive API v3 on www.googleapis.com: `files.list` with the part of
//! the `q` language a backup store needs (in pages of two), folder creation, `alt=media`
//! ranged downloads, deletes, and resumable uploads (new files and updates). Like the real
//! `drive.file` scope, the client sees only the files it made.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const CLIENT_ID: &str = "1234-abc.apps.googleusercontent.com";
pub const CLIENT_SECRET: &str = "secret-1";
pub const USER_CODE: &str = "ABC-DEF-GHI";
pub const REFRESH_TOKEN: &str = "refresh-1";
const FOLDER: &str = "application/vnd.google-apps.folder";
/// Every part but the last must be a multiple of this.
const CHUNK: usize = 256 * 1024;

#[derive(Debug, Clone, Default)]
pub struct File {
    pub name: String,
    pub parents: Vec<String>,
    pub folder: bool,
    pub trashed: bool,
    pub data: Vec<u8>,
    /// Made by this client, so `drive.file` lets it see the file.
    pub ours: bool,
}

#[derive(Debug, Clone, Default)]
struct Session {
    /// The file being updated, or the new file's name and parents.
    target: Option<String>,
    name: String,
    parents: Vec<String>,
    size: usize,
    buf: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub files: BTreeMap<String, File>,
    sessions: BTreeMap<String, Session>,
    device: Option<(String, bool)>,
    pub device_codes: u32,
    pub access_token: String,
    pub renewals: u32,
    pub parts: u32,
    pub updates: u32,
    next: u32,
}

impl State {
    /// The file called `name` with this parent (`root` for My Drive), if any.
    pub fn named(&self, name: &str, parent: &str) -> Option<(&String, &File)> {
        self.files.iter().find(|(_, f)| f.name == name && f.parents.iter().any(|p| p == parent))
    }

    fn id(&mut self) -> String {
        self.next += 1;
        format!("id{:04}", self.next)
    }
}

#[derive(Clone, Default)]
pub struct GoogleDrive(pub Arc<Mutex<State>>);

impl GoogleDrive {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn allow_sign_in(&self) {
        if let Some((_, allowed)) = &mut self.0.lock().unwrap().device {
            *allowed = true;
        }
    }
    pub fn expire_device_code(&self) {
        self.0.lock().unwrap().device = None;
    }
    pub fn expire_access_token(&self) {
        self.0.lock().unwrap().access_token = "expired".into();
    }
    /// A folder the person made by hand in My Drive, which the client can't see.
    pub fn make_folder_by_hand(&self, name: &str) -> String {
        let mut s = self.0.lock().unwrap();
        let id = s.id();
        s.files.insert(
            id.clone(),
            File { name: name.into(), parents: vec!["root".into()], folder: true, ..File::default() },
        );
        id
    }
    /// Move a file to the bin, as the person might.
    pub fn trash(&self, id: &str) {
        if let Some(f) = self.0.lock().unwrap().files.get_mut(id) {
            f.trashed = true;
        }
    }
}

fn error(status: u16, reason: &str) -> Resp {
    Resp::json(status, &json!({ "error": { "code": status, "message": reason, "errors": [{ "reason": reason }] } }))
}

fn oauth(error: &str) -> Resp {
    Resp::json(400, &json!({ "error": error, "error_description": error }))
}

/// One clause of a Drive query, as the plugin writes them.
fn matches(clause: &str, f: &File) -> bool {
    let unquote = |s: &str| -> Option<String> {
        let s = s.trim().strip_prefix('\'')?.strip_suffix('\'')?;
        Some(s.replace("\\'", "'").replace("\\\\", "\\"))
    };
    let clause = clause.trim();
    if let Some(v) = clause.strip_prefix("name = ") {
        return unquote(v).is_some_and(|v| v == f.name);
    }
    if let Some(v) = clause.strip_prefix("mimeType != ") {
        return unquote(v).is_some_and(|v| (v == FOLDER) != f.folder);
    }
    if let Some(v) = clause.strip_prefix("mimeType = ") {
        return unquote(v).is_some_and(|v| (v == FOLDER) == f.folder);
    }
    if clause == "trashed = false" {
        return !f.trashed;
    }
    if let Some(p) = clause.strip_suffix(" in parents") {
        return unquote(p).is_some_and(|p| f.parents.contains(&p));
    }
    panic!("the fake Drive doesn't know the query clause {clause:?}");
}

fn meta(id: &str, f: &File) -> Value {
    let mut v = json!({ "id": id, "name": f.name, "trashed": f.trashed });
    if !f.folder {
        v["size"] = json!(f.data.len().to_string());
    }
    v
}

impl State {
    fn oauth(&mut self, r: &Req) -> Resp {
        if r.method != "POST" || r.form("client_id").as_deref() != Some(CLIENT_ID) {
            return oauth("invalid_client");
        }
        match (r.path.as_str(), r.form("grant_type").as_deref()) {
            ("/device/code", _) => {
                if r.form("scope").as_deref() != Some("https://www.googleapis.com/auth/drive.file") {
                    return oauth("invalid_scope");
                }
                self.device_codes += 1;
                let code = format!("device-{}", self.device_codes);
                self.device = Some((code.clone(), false));
                Resp::json(
                    200,
                    &json!({ "device_code": code, "user_code": USER_CODE, "verification_url": "https://www.google.com/device", "expires_in": 1800, "interval": 5 }),
                )
            }
            ("/token", _) if r.form("client_secret").as_deref() != Some(CLIENT_SECRET) => oauth("invalid_client"),
            ("/token", Some("urn:ietf:params:oauth:grant-type:device_code")) => match &self.device {
                Some((code, allowed)) if r.form("device_code").as_deref() == Some(code.as_str()) => {
                    if !allowed {
                        return oauth("authorization_pending");
                    }
                    self.device = None;
                    self.next += 1;
                    self.access_token = format!("access-{}", self.next);
                    Resp::json(
                        200,
                        &json!({ "access_token": self.access_token, "refresh_token": REFRESH_TOKEN, "expires_in": 3599, "token_type": "Bearer" }),
                    )
                }
                _ => oauth("expired_token"),
            },
            ("/token", Some("refresh_token")) if r.form("refresh_token").as_deref() == Some(REFRESH_TOKEN) => {
                self.renewals += 1;
                self.next += 1;
                self.access_token = format!("access-{}", self.next);
                Resp::json(
                    200,
                    &json!({ "access_token": self.access_token, "expires_in": 3599, "token_type": "Bearer" }),
                )
            }
            ("/token", _) => oauth("invalid_grant"),
            _ => Resp::not_found(),
        }
    }

    fn visible(&self, id: &str) -> Option<&File> {
        self.files.get(id).filter(|f| f.ours)
    }

    fn api(&mut self, r: &Req) -> Resp {
        let bearer = format!("Bearer {}", self.access_token);
        if self.access_token.is_empty() || r.header("authorization") != Some(bearer.as_str()) {
            return error(401, "authError");
        }
        let upload = r.path.starts_with("/upload/");
        let path = r.path.strip_prefix("/upload").unwrap_or(&r.path);
        let Some(rest) = path.strip_prefix("/drive/v3/files") else { return Resp::not_found() };
        let id = rest.strip_prefix('/').filter(|s| !s.is_empty()).map(str::to_owned);
        match (r.method.as_str(), upload, id) {
            ("GET", false, None) => {
                let q = r.q("q").unwrap_or_default().to_owned();
                let mut found: Vec<(&String, &File)> =
                    self.files.iter().filter(|(_, f)| f.ours && q.split(" and ").all(|c| matches(c, f))).collect();
                found.sort_by_key(|(id, _)| (*id).clone());
                let from: usize = r.q("pageToken").and_then(|t| t.parse().ok()).unwrap_or(0);
                let page: Vec<Value> = found.iter().skip(from).take(2).map(|(id, f)| meta(id, f)).collect();
                let mut v = json!({ "files": page });
                if from + 2 < found.len() {
                    v["nextPageToken"] = json!((from + 2).to_string());
                }
                Resp::json(200, &v)
            }
            ("GET", false, Some(id)) => {
                let Some(f) = self.visible(&id) else { return error(404, "notFound") };
                if r.q("alt") != Some("media") {
                    return Resp::json(200, &meta(&id, f));
                }
                let data = &f.data;
                let range = r.header("range").and_then(|h| h.strip_prefix("bytes=")).and_then(|h| h.split_once('-'));
                match range.map(|(a, b)| (a.parse::<usize>(), b.parse::<usize>())) {
                    Some((Ok(a), Ok(b))) if a <= b && a < data.len() => {
                        Resp { status: 206, headers: vec![], body: data[a..=b.min(data.len() - 1)].to_vec() }
                    }
                    Some(_) => error(416, "requestedRangeNotSatisfiable"),
                    None => Resp { status: 200, headers: vec![], body: data.clone() },
                }
            }
            ("POST", false, None) => {
                let v = r.json();
                if v["mimeType"] != FOLDER {
                    return error(400, "badRequest");
                }
                let id = self.id();
                let parents =
                    v["parents"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned);
                let f = File {
                    name: v["name"].as_str().unwrap_or_default().into(),
                    parents: parents.collect(),
                    folder: true,
                    ours: true,
                    ..File::default()
                };
                self.files.insert(id.clone(), f);
                Resp::json(200, &json!({ "id": id }))
            }
            ("DELETE", false, Some(id)) => {
                if self.visible(&id).is_none() {
                    return error(404, "notFound");
                }
                self.files.remove(&id);
                Resp { status: 204, headers: vec![], body: vec![] }
            }
            ("POST" | "PATCH", true, target)
                if r.q("uploadType") == Some("resumable") && r.q("upload_id").is_none() =>
            {
                let Some(size) = r.header("x-upload-content-length").and_then(|s| s.parse().ok()) else {
                    return error(400, "badRequest");
                };
                let v = r.json();
                let parents: Vec<String> = v["parents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                match &target {
                    Some(id) if self.visible(id).is_none() => return error(404, "notFound"),
                    None if parents.iter().any(|p| self.visible(p).is_none_or(|f| !f.folder || f.trashed)) => {
                        return error(404, "notFound");
                    }
                    _ => {}
                }
                let sid = self.id();
                let name = v["name"].as_str().unwrap_or_default().to_owned();
                self.sessions.insert(sid.clone(), Session { target: target.clone(), name, parents, size, buf: vec![] });
                let tail = target.map(|t| format!("/{t}")).unwrap_or_default();
                let location = format!(
                    "https://www.googleapis.com/upload/drive/v3/files{tail}?uploadType=resumable&upload_id={sid}"
                );
                Resp { status: 200, headers: vec![("location".into(), location)], body: vec![] }
            }
            ("PUT", true, _) => {
                let Some(sid) = r.q("upload_id").map(str::to_owned) else { return error(400, "badRequest") };
                let Some(s) = self.sessions.get_mut(&sid) else { return error(404, "notFound") };
                let range = r.header("content-range").and_then(|h| h.strip_prefix("bytes ")).and_then(|h| {
                    let (span, total) = h.split_once('/')?;
                    let (a, b) = span.split_once('-')?;
                    Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?, total.parse::<usize>().ok()?))
                });
                let Some((a, b, total)) = range else { return error(400, "badRequest") };
                let last = b + 1 == total;
                if a != s.buf.len()
                    || b < a
                    || b - a + 1 != r.body.len()
                    || total != s.size
                    || (!last && !r.body.len().is_multiple_of(CHUNK))
                {
                    return error(400, "badContentRange");
                }
                s.buf.extend_from_slice(&r.body);
                self.parts += 1;
                if !last {
                    let have = format!("bytes=0-{}", s.buf.len() - 1);
                    return Resp { status: 308, headers: vec![("range".into(), have)], body: vec![] };
                }
                let s = self.sessions.remove(&sid).unwrap_or_default();
                let id = match s.target {
                    Some(id) => {
                        self.updates += 1;
                        if let Some(f) = self.files.get_mut(&id) {
                            f.data = s.buf;
                        }
                        id
                    }
                    None => {
                        let id = self.id();
                        let f = File { name: s.name, parents: s.parents, data: s.buf, ours: true, ..File::default() };
                        self.files.insert(id.clone(), f);
                        id
                    }
                };
                Resp::json(200, &meta(&id, &self.files[&id]))
            }
            _ => error(400, "badRequest"),
        }
    }
}

impl FakeHttp for GoogleDrive {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        match r.host.as_str() {
            "oauth2.googleapis.com" => s.oauth(r),
            "www.googleapis.com" => s.api(r),
            _ => Resp::not_found(),
        }
    }
}
