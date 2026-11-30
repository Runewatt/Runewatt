//! Dropbox for Runewatt's off-site backup copies (`runewatt:backup@0.1.0`, docs/backups.md).
//!
//! It signs in with your own Dropbox app (App folder access), so it can reach only that app's
//! folder: Dropbox has no way to sign in an app without a key someone registered, and this way
//! nobody else's key or quota is involved. The one-time code from Dropbox's authorize page is
//! traded for a refresh token, kept in the plugin's storage; access tokens last four hours and
//! are renewed when Dropbox says one has run out.
//!
//! A backup goes up through an upload session (`upload_session/start`, `append_v2` per part,
//! `finish`) and comes back with ranged downloads, a part of 1 MiB at a time. Backups are
//! encrypted before they get here, and the key never does.

use runewatt_plugin_sdk::backup::{self, Step, Transfer};
use runewatt_plugin_sdk::http::{Request, Response};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::util::percent_encode;

const API: &str = "https://api.dropboxapi.com";
const CONTENT: &str = "https://content.dropboxapi.com";
/// The largest part: the most a plugin may send in one request.
const PART: u32 = backup::PART_MAX;
/// Folder pages read for one list (2000 names each).
const MAX_PAGES: usize = 100;

struct Dropbox {
    app_key: String,
    app_secret: String,
    /// "" (the app folder itself) or "/house".
    folder: String,
    refresh_token: String,
    access_token: Option<String>,
}

/// Where to get the one-time code, for this app key.
fn authorize_url(app_key: &str) -> String {
    format!(
        "https://www.dropbox.com/oauth2/authorize?client_id={}&response_type=code&token_access_type=offline",
        percent_encode(app_key)
    )
}

fn text(c: &Value, key: &str) -> String {
    c[key].as_str().unwrap_or_default().trim().to_owned()
}

/// JSON for the `Dropbox-API-Arg` header, which must be ASCII: everything else as `\uXXXX`.
fn header_json(v: &Value) -> String {
    let mut out = String::new();
    for c in v.to_string().chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// Dropbox's `error_summary` from a 409 answer (`path/not_found/..`), or "".
fn summary(r: &Response) -> String {
    r.json::<Value>().ok().and_then(|v| v["error_summary"].as_str().map(str::to_owned)).unwrap_or_default()
}

fn failed(what: &str, r: &Response) -> Error {
    let why = summary(r);
    let why = if why.is_empty() { String::from_utf8_lossy(&r.body).chars().take(200).collect() } else { why };
    match r.status {
        401 => Error::Host(HostError::Denied(format!("Dropbox refused the sign-in ({what}): {why}"))),
        409 if why.contains("not_found") => Error::Host(HostError::NotFound(format!("{what}: {why}"))),
        409 if why.contains("insufficient_space") => {
            Error::Host(HostError::LimitExceeded("the Dropbox is full".into()))
        }
        429 | 503 => Error::Host(HostError::Unavailable(format!("Dropbox is busy ({what}); try again later"))),
        s => Error::msg(format!("Dropbox answered {s} to {what}: {why}")),
    }
}

impl Dropbox {
    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.folder)
    }

    /// A new access token from the refresh token.
    fn renew(&mut self) -> Result<String> {
        let r = Request::post(format!("{API}/oauth2/token"))
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &self.refresh_token),
                ("client_id", &self.app_key),
                ("client_secret", &self.app_secret),
            ])
            .send()?;
        if !r.ok() {
            return Err(Error::Host(HostError::Denied(format!(
                "Dropbox wouldn't renew the sign-in (HTTP {}): sign in again with a new code from {}",
                r.status,
                authorize_url(&self.app_key)
            ))));
        }
        let token =
            r.json::<Value>()?["access_token"].as_str().map(str::to_owned).ok_or("Dropbox sent no access token")?;
        self.access_token = Some(token.clone());
        Ok(token)
    }

    /// `make` with a valid access token: renewed once if Dropbox says it has run out.
    fn send(&mut self, make: impl Fn(&str) -> Request) -> Result<Response> {
        let token = match &self.access_token {
            Some(t) => t.clone(),
            None => self.renew()?,
        };
        let r = make(&token).send()?;
        if r.status != 401 {
            return Ok(r);
        }
        let token = self.renew()?;
        make(&token).send()
    }

    /// An RPC endpoint on api.dropboxapi.com, with a JSON body.
    fn rpc(&mut self, path: &str, body: &Value) -> Result<Response> {
        let url = format!("{API}/2/{path}");
        let body = body.to_string();
        self.send(|t| {
            Request::post(url.clone())
                .bearer(t)
                .header("Content-Type", "application/json")
                .body(body.clone().into_bytes())
        })
    }

    /// A content endpoint on content.dropboxapi.com: arguments in a header, bytes in the body.
    fn content(&mut self, path: &str, arg: &Value, body: Vec<u8>, range: Option<String>) -> Result<Response> {
        let url = format!("{CONTENT}/2/{path}");
        let arg = header_json(arg);
        self.send(|t| {
            let mut r = Request::post(url.clone())
                .bearer(t)
                .header("Dropbox-API-Arg", arg.clone())
                .header("Content-Type", "application/octet-stream")
                .body(body.clone());
            if let Some(range) = &range {
                r = r.header("Range", range.clone());
            }
            r
        })
    }

    fn list(&mut self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let r = self.rpc("files/list_folder", &json!({ "path": self.folder, "recursive": false, "limit": 2000 }))?;
        if r.status == 409 && summary(&r).contains("not_found") {
            return Ok(names); // no folder yet: nothing copied yet
        }
        if !r.ok() {
            return Err(failed("listing the folder", &r));
        }
        let mut page: Value = r.json()?;
        for _ in 0..MAX_PAGES {
            for e in page["entries"].as_array().into_iter().flatten() {
                if e[".tag"] == "file"
                    && let Some(n) = e["name"].as_str()
                {
                    names.push(n.to_owned());
                }
            }
            if page["has_more"] != true {
                return Ok(names);
            }
            let cursor = page["cursor"].as_str().unwrap_or_default().to_owned();
            let r = self.rpc("files/list_folder/continue", &json!({ "cursor": cursor }))?;
            if !r.ok() {
                return Err(failed("listing the folder", &r));
            }
            page = r.json()?;
        }
        Ok(names)
    }

    fn session(upload: &Option<Value>) -> Result<String> {
        upload
            .as_ref()
            .and_then(|u| u["session"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| Error::invalid("the upload session was lost"))
    }

    fn put_part(&mut self, transfer: &Transfer, offset: u64, len: u32, upload: &Option<Value>) -> Result<()> {
        let session = Self::session(upload)?;
        let bytes = transfer.read(offset, len)?;
        let arg = json!({ "cursor": { "session_id": session, "offset": offset }, "close": false });
        let r = self.content("files/upload_session/append_v2", &arg, bytes, None)?;
        if !r.ok() {
            return Err(failed("sending a part", &r));
        }
        Ok(())
    }

    fn get_part(&mut self, name: &str, transfer: &Transfer, offset: u64, len: u32) -> Result<()> {
        let range = format!("bytes={offset}-{}", offset + u64::from(len) - 1);
        let r = self.content("files/download", &json!({ "path": self.path(name) }), vec![], Some(range))?;
        let body = match r.status {
            206 => r.body,
            // The whole file: the part is in it.
            200 => {
                let end = (offset + u64::from(len)).min(r.body.len() as u64) as usize;
                r.body.get(offset as usize..end).map(<[u8]>::to_vec).unwrap_or_default()
            }
            _ => return Err(failed("fetching a part", &r)),
        };
        if body.len() != len as usize {
            return Err(Error::msg(format!("Dropbox sent {} bytes of the {len} asked for", body.len())));
        }
        transfer.write(offset, &body)
    }

    fn step(&mut self, step: Step) -> Result<Value> {
        Ok(match step {
            Step::List => backup::listed(self.list()?),
            Step::PutStart { name, .. } => {
                let r = self.content("files/upload_session/start", &json!({ "close": false }), vec![], None)?;
                if !r.ok() {
                    return Err(failed(&format!("starting to send {name}"), &r));
                }
                let id =
                    r.json::<Value>()?["session_id"].as_str().map(str::to_owned).ok_or("Dropbox gave no session")?;
                backup::put_started(PART, Some(json!({ "session": id })))
            }
            Step::PutPart { transfer, offset, len, upload, .. } => {
                self.put_part(&transfer, offset, len, &upload)?;
                backup::next(upload)
            }
            Step::PutFinish { name, size, upload } => {
                let session = Self::session(&upload)?;
                let arg = json!({
                    "cursor": { "session_id": session, "offset": size },
                    "commit": { "path": self.path(&name), "mode": "overwrite", "autorename": false, "mute": true },
                });
                let r = self.content("files/upload_session/finish", &arg, vec![], None)?;
                if !r.ok() {
                    return Err(failed(&format!("finishing {name}"), &r));
                }
                info!("kept {name} ({size} bytes) in Dropbox");
                backup::done()
            }
            Step::GetStart { name } => {
                let r = self.rpc("files/get_metadata", &json!({ "path": self.path(&name) }))?;
                if !r.ok() {
                    return Err(failed(&format!("finding {name}"), &r));
                }
                let size = r.json::<Value>()?["size"].as_u64().ok_or("Dropbox gave no size")?;
                backup::get_started(size, PART, None)
            }
            Step::GetPart { name, transfer, offset, len, download, .. } => {
                self.get_part(&name, &transfer, offset, len)?;
                backup::next(download)
            }
            Step::Delete { name } => {
                let r = self.rpc("files/delete_v2", &json!({ "path": self.path(&name) }))?;
                if !r.ok() && !(r.status == 409 && summary(&r).contains("not_found")) {
                    return Err(failed(&format!("deleting {name}"), &r));
                }
                backup::done()
            }
        })
    }
}

/// The refresh token: given, kept from an earlier sign-in with this code, or traded for the code.
fn refresh_token(app_key: &str, app_secret: &str, c: &Value) -> Result<String> {
    let given = text(c, "refresh_token");
    if !given.is_empty() {
        return Ok(given);
    }
    let code = text(c, "code");
    let kept = storage::get("refresh_token")?.and_then(|b| String::from_utf8(b).ok());
    let kept_for = storage::get("code")?.and_then(|b| String::from_utf8(b).ok());
    if let Some(t) = kept
        && (code.is_empty() || kept_for.as_deref() == Some(code.as_str()))
    {
        return Ok(t);
    }
    if code.is_empty() {
        return Err(Error::invalid(format!(
            "sign in to Dropbox: open {}, allow it, and paste the code under Access code",
            authorize_url(app_key)
        )));
    }
    let r = Request::post(format!("{API}/oauth2/token"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("client_id", app_key),
            ("client_secret", app_secret),
        ])
        .send()?;
    if !r.ok() {
        return Err(Error::invalid(format!(
            "Dropbox didn't take that code (HTTP {}). Codes work once and expire within minutes: get a new one from {}",
            r.status,
            authorize_url(app_key)
        )));
    }
    let token =
        r.json::<Value>()?["refresh_token"].as_str().map(str::to_owned).ok_or("Dropbox sent no refresh token")?;
    storage::set("refresh_token", token.as_bytes())?;
    storage::set("code", code.as_bytes())?;
    info!("signed in to Dropbox");
    Ok(token)
}

impl Plugin for Dropbox {
    fn init(c: Config) -> Result<Self> {
        let c = c.0;
        let (app_key, app_secret) = (text(&c, "app_key"), text(&c, "app_secret"));
        if app_key.is_empty() || app_secret.is_empty() {
            return Err(Error::invalid(
                "give the App key and App secret of your Dropbox app (dropbox.com/developers/apps, App folder access)",
            ));
        }
        let folder = text(&c, "folder").trim_matches('/').to_owned();
        let folder = if folder.is_empty() { String::new() } else { format!("/{folder}") };
        let refresh_token = refresh_token(&app_key, &app_secret, &c)?;
        Ok(Dropbox { app_key, app_secret, folder, refresh_token, access_token: None })
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match Step::from_call(&call) {
            Some(step) => self.step(step?).map(Some),
            None => Err(call.unsupported()),
        }
    }
}

export_plugin!(Dropbox);

