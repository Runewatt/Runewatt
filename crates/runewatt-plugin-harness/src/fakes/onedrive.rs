//! Simulated OneDrive: the Microsoft identity platform's device code flow and rotating refresh
//! tokens on login.microsoftonline.com, Microsoft Graph's app folder (`children` in pages of
//! two with `@odata.nextLink`, item metadata, `DELETE`, `createUploadSession`) on
//! graph.microsoft.com, and upload sessions and pre-authorized download addresses on
//! my.microsoftpersonalcontent.com, which must not be sent the sign-in.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const CLIENT_ID: &str = "11111111-2222-3333-4444-555555555555";
pub const USER_CODE: &str = "WXYZ-1234";
pub const CONTENT_HOST: &str = "my.microsoftpersonalcontent.com";
/// Every part but the last must be a multiple of this.
const FRAGMENT: usize = 320 * 1024;
const ROOT: &str = "/v1.0/me/drive/special/approot";

#[derive(Debug, Clone, Default)]
struct Session {
    path: String,
    size: usize,
    buf: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    /// Files by path under the app folder (`/house/name`), decoded.
    pub files: BTreeMap<String, Vec<u8>>,
    sessions: BTreeMap<String, Session>,
    /// The device code waiting for a sign-in, and whether it has been allowed.
    device: Option<(String, bool)>,
    pub device_codes: u32,
    /// Times the token endpoint was asked whether the code was entered.
    pub device_polls: u32,
    /// The one refresh token that works now; each renewal replaces it.
    pub refresh_token: String,
    pub access_token: String,
    pub renewals: u32,
    pub parts: u32,
    /// The tenant in the last sign-in address.
    pub tenant: String,
    /// The sign-in was sent to an upload or download address.
    pub leaked_sign_in: bool,
    /// A path segment wasn't percent-encoded.
    pub raw_path: bool,
    /// Download addresses from before this are expired.
    epoch: u32,
    /// Downloads left before the addresses expire.
    downloads_left: Option<u32>,
    next: u32,
}

#[derive(Clone, Default)]
pub struct OneDrive(pub Arc<Mutex<State>>);

impl OneDrive {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    /// The person enters the code at microsoft.com/devicelogin and allows the app.
    pub fn allow_sign_in(&self) {
        if let Some((_, allowed)) = &mut self.0.lock().unwrap().device {
            *allowed = true;
        }
    }
    /// The device code runs out (15 minutes pass).
    pub fn expire_device_code(&self) {
        self.0.lock().unwrap().device = None;
    }
    /// The person removes the app's access: the refresh token stops working.
    pub fn revoke_refresh_token(&self) {
        self.0.lock().unwrap().refresh_token = "revoked".into();
    }
    pub fn expire_access_token(&self) {
        self.0.lock().unwrap().access_token = "expired".into();
    }
    /// Download addresses stop working after `n` more downloads (they last about an hour).
    pub fn expire_download_addresses_after(&self, n: u32) {
        self.0.lock().unwrap().downloads_left = Some(n);
    }
    /// A refresh token as if from another sign-in, for the `refresh_token` setting.
    pub fn issue_refresh_token(&self) -> String {
        let mut s = self.0.lock().unwrap();
        s.next += 1;
        s.refresh_token = format!("refresh-{}", s.next);
        s.refresh_token.clone()
    }
}

fn error(status: u16, code: &str) -> Resp {
    Resp::json(status, &json!({ "error": { "code": code, "message": code } }))
}

fn oauth(error: &str) -> Resp {
    Resp::json(400, &json!({ "error": error, "error_description": error }))
}

fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn encode(path: &str) -> String {
    path.split('/')
        .map(|seg| {
            seg.bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                    _ => format!("%{b:02X}"),
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

impl State {
    fn tokens(&mut self) -> Value {
        self.next += 1;
        self.access_token = format!("access-{}", self.next);
        self.refresh_token = format!("refresh-{}", self.next);
        json!({
            "token_type": "Bearer", "scope": "Files.ReadWrite.AppFolder", "expires_in": 3600,
            "access_token": self.access_token, "refresh_token": self.refresh_token,
        })
    }

    fn login(&mut self, r: &Req) -> Resp {
        let Some((tenant, op)) = r.path.strip_prefix('/').and_then(|p| p.split_once("/oauth2/v2.0/")) else {
            return Resp::not_found();
        };
        self.tenant = tenant.to_owned();
        if r.method != "POST" || r.form("client_id").as_deref() != Some(CLIENT_ID) {
            return oauth("invalid_client");
        }
        if r.form("grant_type").as_deref() == Some("urn:ietf:params:oauth:grant-type:device_code") {
            self.device_polls += 1;
        }
        match (op, r.form("grant_type").as_deref()) {
            ("devicecode", _) => {
                let scope = r.form("scope").unwrap_or_default();
                if !scope.split(' ').any(|s| s == "Files.ReadWrite.AppFolder") || !scope.contains("offline_access") {
                    return oauth("invalid_scope");
                }
                self.device_codes += 1;
                let code = format!("device-{}", self.device_codes);
                self.device = Some((code.clone(), false));
                Resp::json(
                    200,
                    &json!({
                        "device_code": code, "user_code": USER_CODE, "verification_uri": "https://microsoft.com/devicelogin",
                        "expires_in": 900, "interval": 5,
                        "message": format!("To sign in, use a web browser to open the page https://microsoft.com/devicelogin and enter the code {USER_CODE} to authenticate."),
                    }),
                )
            }
            ("token", Some("urn:ietf:params:oauth:grant-type:device_code")) => match &self.device {
                Some((code, allowed)) if r.form("device_code").as_deref() == Some(code.as_str()) => {
                    if !allowed {
                        return oauth("authorization_pending");
                    }
                    self.device = None;
                    Resp::json(200, &self.tokens())
                }
                _ => oauth("expired_token"),
            },
            ("token", Some("refresh_token")) => {
                if self.refresh_token.is_empty() || r.form("refresh_token").as_deref() != Some(&self.refresh_token) {
                    return oauth("invalid_grant");
                }
                self.renewals += 1;
                Resp::json(200, &self.tokens())
            }
            _ => oauth("unsupported_grant_type"),
        }
    }

    fn item(&self, path: &str) -> Value {
        let name = path.rsplit('/').next().unwrap_or_default();
        let size = self.files.get(path).map_or(0, Vec::len);
        json!({
            "name": name, "size": size, "file": { "mimeType": "application/octet-stream" },
            "@microsoft.graph.downloadUrl": format!("https://{CONTENT_HOST}/dl/{}{}", self.epoch, encode(path)),
        })
    }

    fn graph(&mut self, r: &Req) -> Resp {
        let bearer = format!("Bearer {}", self.access_token);
        if self.access_token.is_empty() || r.header("authorization") != Some(bearer.as_str()) {
            return error(401, "InvalidAuthenticationToken");
        }
        let Some(rest) = r.path.strip_prefix(ROOT) else { return error(400, "invalidRequest") };
        // `/children`, or `:/house/name` with an optional `:/action`.
        let (raw, action) = match rest {
            "/children" => ("", "children"),
            _ => match rest.strip_prefix(':') {
                Some(p) => match p.split_once(":/") {
                    Some((p, a)) => (p, a),
                    None => (p, ""),
                },
                None => return error(400, "invalidRequest"),
            },
        };
        if raw.bytes().any(|b| !b.is_ascii_graphic() || b"[]{}|\\^`\"<> ".contains(&b)) {
            self.raw_path = true;
        }
        let Some(path) = decode(raw) else { return error(400, "invalidRequest") };
        match (r.method.as_str(), action) {
            ("GET", "children") => {
                let names: Vec<&String> = self.files.keys().filter(|p| parent(p) == path).collect();
                if names.is_empty() && !path.is_empty() {
                    return error(404, "itemNotFound");
                }
                let from: usize = r.q("$skiptoken").and_then(|n| n.parse().ok()).unwrap_or(0);
                let page: Vec<Value> = names.iter().skip(from).take(2).map(|p| self.item(p)).collect();
                // A folder in the listing, which isn't a backup.
                let mut page = page;
                if from == 0 {
                    page.push(json!({ "name": "Notes", "folder": { "childCount": 0 } }));
                }
                let mut v = json!({ "value": page });
                if from + 2 < names.len() {
                    let base = if path.is_empty() {
                        format!("https://graph.microsoft.com{ROOT}/children")
                    } else {
                        format!("https://graph.microsoft.com{ROOT}:{}:/children", encode(&path))
                    };
                    v["@odata.nextLink"] = json!(format!("{base}?$top=1000&$skiptoken={}", from + 2));
                }
                Resp::json(200, &v)
            }
            ("GET", "") if self.files.contains_key(&path) => Resp::json(200, &self.item(&path)),
            ("DELETE", "") if self.files.remove(&path).is_some() => Resp { status: 204, headers: vec![], body: vec![] },
            ("GET" | "DELETE", "") => error(404, "itemNotFound"),
            ("POST", "createUploadSession") => {
                if r.json()["item"]["@microsoft.graph.conflictBehavior"] != "replace" && self.files.contains_key(&path)
                {
                    return error(409, "nameAlreadyExists");
                }
                self.next += 1;
                let id = format!("s{}", self.next);
                self.sessions.insert(id.clone(), Session { path, size: 0, buf: vec![] });
                Resp::json(
                    200,
                    &json!({ "uploadUrl": format!("https://{CONTENT_HOST}/up/{id}"), "expirationDateTime": "2026-12-07T00:00:00Z" }),
                )
            }
            _ => error(400, "invalidRequest"),
        }
    }

    fn content(&mut self, r: &Req) -> Resp {
        if r.header("authorization").is_some() {
            self.leaked_sign_in = true;
            return error(401, "unauthenticated");
        }
        if let ("PUT", Some(id)) = (r.method.as_str(), r.path.strip_prefix("/up/")) {
            let Some(s) = self.sessions.get_mut(id) else { return error(404, "itemNotFound") };
            let range = r.header("content-range").and_then(|h| h.strip_prefix("bytes ")).and_then(|h| {
                let (span, total) = h.split_once('/')?;
                let (a, b) = span.split_once('-')?;
                Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?, total.parse::<usize>().ok()?))
            });
            let Some((a, b, total)) = range else { return error(400, "invalidRange") };
            if s.buf.is_empty() {
                s.size = total;
            }
            let last = b + 1 == total;
            if a != s.buf.len()
                || b < a
                || b - a + 1 != r.body.len()
                || total != s.size
                || (!last && !r.body.len().is_multiple_of(FRAGMENT))
            {
                return error(416, "invalidRange");
            }
            s.buf.extend_from_slice(&r.body);
            self.parts += 1;
            if !last {
                return Resp::json(202, &json!({ "nextExpectedRanges": [format!("{}-", s.buf.len())] }));
            }
            let s = self.sessions.remove(id).unwrap_or_default();
            self.files.insert(s.path.clone(), s.buf);
            return Resp::json(201, &self.item(&s.path));
        }
        let Some(rest) = r.path.strip_prefix("/dl/") else { return Resp::not_found() };
        let Some((epoch, path)) = rest.split_once('/') else { return Resp::not_found() };
        match &mut self.downloads_left {
            Some(0) => {
                self.epoch += 1;
                self.downloads_left = None;
            }
            Some(n) => *n -= 1,
            None => {}
        }
        if epoch != self.epoch.to_string() {
            return error(401, "expired");
        }
        let Some(f) = decode(&format!("/{path}")).and_then(|p| self.files.get(&p)) else {
            return error(404, "itemNotFound");
        };
        let range = r.header("range").and_then(|h| h.strip_prefix("bytes=")).and_then(|h| h.split_once('-'));
        match range.map(|(a, b)| (a.parse::<usize>(), b.parse::<usize>())) {
            Some((Ok(a), Ok(b))) if a <= b && a < f.len() => {
                Resp { status: 206, headers: vec![], body: f[a..=b.min(f.len() - 1)].to_vec() }
            }
            Some(_) => Resp::text(416, "range not satisfiable"),
            None => Resp { status: 200, headers: vec![], body: f.clone() },
        }
    }
}

impl FakeHttp for OneDrive {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        match r.host.as_str() {
            "login.microsoftonline.com" => s.login(r),
            "graph.microsoft.com" => s.graph(r),
            CONTENT_HOST => s.content(r),
            _ => Resp::not_found(),
        }
    }
}
