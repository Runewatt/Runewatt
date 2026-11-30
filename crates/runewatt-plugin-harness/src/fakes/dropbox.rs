//! Simulated Dropbox: OAuth codes and refresh tokens on api.dropboxapi.com, the files API
//! (`list_folder` in pages of two, `get_metadata`, `delete_v2`) and upload sessions and ranged
//! downloads on content.dropboxapi.com. Arguments to content endpoints come in the
//! `Dropbox-API-Arg` header, which must be ASCII, as Dropbox requires.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const APP_KEY: &str = "app-key-1";
pub const APP_SECRET: &str = "app-secret-1";
pub const CODE: &str = "code-1";
pub const REFRESH_TOKEN: &str = "refresh-1";

#[derive(Debug, Clone, Default)]
pub struct State {
    /// Files by path.
    pub files: BTreeMap<String, Vec<u8>>,
    sessions: BTreeMap<String, Vec<u8>>,
    pub code_used: bool,
    pub access_token: String,
    pub renewals: u32,
    pub appends: u32,
    /// A header that wasn't ASCII was sent.
    pub non_ascii_header: bool,
    next: u32,
}

#[derive(Clone, Default)]
pub struct Dropbox(pub Arc<Mutex<State>>);

impl Dropbox {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn expire_access_token(&self) {
        self.0.lock().unwrap().access_token = "expired".into();
    }
}

fn conflict(summary: &str) -> Resp {
    Resp::json(409, &json!({ "error_summary": summary, "error": { ".tag": summary.split('/').next() } }))
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

impl FakeHttp for Dropbox {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if r.headers.iter().any(|(_, v)| !v.is_ascii()) {
            s.non_ascii_header = true;
            return Resp::text(400, "header values must be ASCII");
        }
        if r.method != "POST" {
            return Resp::not_found();
        }
        if (r.host.as_str(), r.path.as_str()) == ("api.dropboxapi.com", "/oauth2/token") {
            if r.form("client_id").as_deref() != Some(APP_KEY) || r.form("client_secret").as_deref() != Some(APP_SECRET)
            {
                return Resp::json(400, &json!({ "error": "invalid_client" }));
            }
            s.next += 1;
            let access = format!("access-{}", s.next);
            return match r.form("grant_type").as_deref() {
                Some("authorization_code") if r.form("code").as_deref() == Some(CODE) && !s.code_used => {
                    s.code_used = true;
                    s.access_token = access.clone();
                    Resp::json(
                        200,
                        &json!({ "access_token": access, "refresh_token": REFRESH_TOKEN, "expires_in": 14400 }),
                    )
                }
                Some("refresh_token") if r.form("refresh_token").as_deref() == Some(REFRESH_TOKEN) => {
                    s.renewals += 1;
                    s.access_token = access.clone();
                    Resp::json(200, &json!({ "access_token": access, "expires_in": 14400 }))
                }
                _ => Resp::json(400, &json!({ "error": "invalid_grant" })),
            };
        }
        let bearer = format!("Bearer {}", s.access_token);
        if s.access_token.is_empty() || r.header("authorization") != Some(bearer.as_str()) {
            return Resp::json(401, &json!({ "error_summary": "expired_access_token/" }));
        }
        let arg: Value = match r.host.as_str() {
            "content.dropboxapi.com" => match r.header("dropbox-api-arg").map(serde_json::from_str) {
                Some(Ok(v)) => v,
                _ => return Resp::text(400, "no Dropbox-API-Arg"),
            },
            _ => r.json(),
        };
        let path = arg["path"].as_str().unwrap_or_default().to_owned();
        match (r.host.as_str(), r.path.as_str()) {
            ("api.dropboxapi.com", "/2/files/list_folder" | "/2/files/list_folder/continue") => {
                let (folder, from) = match arg["cursor"].as_str().and_then(|c| c.rsplit_once('|')) {
                    Some((f, n)) => (f.to_owned(), n.parse().unwrap_or(0)),
                    None => (path, 0usize),
                };
                let names: Vec<&String> = s.files.keys().filter(|p| parent(p) == folder).collect();
                if names.is_empty() && !folder.is_empty() {
                    return conflict("path/not_found/");
                }
                let page: Vec<Value> = names
                    .iter()
                    .skip(from)
                    .take(2)
                    .map(|p| json!({ ".tag": "file", "name": p.rsplit('/').next(), "path_display": p }))
                    .collect();
                let more = from + 2 < names.len();
                Resp::json(
                    200,
                    &json!({ "entries": page, "has_more": more, "cursor": format!("{folder}|{}", from + 2) }),
                )
            }
            ("api.dropboxapi.com", "/2/files/get_metadata") => match s.files.get(&path) {
                Some(f) => Resp::json(200, &json!({ ".tag": "file", "size": f.len() })),
                None => conflict("path/not_found/"),
            },
            ("api.dropboxapi.com", "/2/files/delete_v2") => match s.files.remove(&path) {
                Some(_) => Resp::json(200, &json!({ "metadata": { "path_display": path } })),
                None => conflict("path_lookup/not_found/"),
            },
            ("content.dropboxapi.com", "/2/files/upload_session/start") => {
                s.next += 1;
                let id = format!("session-{}", s.next);
                s.sessions.insert(id.clone(), r.body.clone());
                Resp::json(200, &json!({ "session_id": id }))
            }
            ("content.dropboxapi.com", "/2/files/upload_session/append_v2" | "/2/files/upload_session/finish") => {
                let id = arg["cursor"]["session_id"].as_str().unwrap_or_default().to_owned();
                let offset = arg["cursor"]["offset"].as_u64().unwrap_or(u64::MAX);
                let Some(buf) = s.sessions.get_mut(&id) else { return conflict("lookup_failed/not_found/") };
                if buf.len() as u64 != offset {
                    return conflict("lookup_failed/incorrect_offset/");
                }
                buf.extend_from_slice(&r.body);
                if r.path.ends_with("append_v2") {
                    s.appends += 1;
                    return Resp::json(200, &Value::Null);
                }
                let bytes = s.sessions.remove(&id).unwrap_or_default();
                let to = arg["commit"]["path"].as_str().unwrap_or_default().to_owned();
                let size = bytes.len();
                s.files.insert(to.clone(), bytes);
                Resp::json(200, &json!({ "path_display": to, "size": size }))
            }
            ("content.dropboxapi.com", "/2/files/download") => {
                let Some(f) = s.files.get(&path) else { return conflict("path/not_found/") };
                let range = r.header("range").and_then(|h| h.strip_prefix("bytes=")).and_then(|h| h.split_once('-'));
                match range.map(|(a, b)| (a.parse::<usize>(), b.parse::<usize>())) {
                    Some((Ok(a), Ok(b))) if a <= b && a < f.len() => {
                        Resp { status: 206, headers: vec![], body: f[a..=b.min(f.len() - 1)].to_vec() }
                    }
                    Some(_) => Resp::text(416, "range not satisfiable"),
                    None => Resp { status: 200, headers: vec![], body: f.clone() },
                }
            }
            _ => Resp::not_found(),
        }
    }
}
