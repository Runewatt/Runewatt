//! Google Drive for Runewatt's off-site backup copies (`runewatt:backup@0.1.0`, docs/backups.md).
//!
//! It signs in with your own Google OAuth client (type "TVs and Limited Input devices")
//! through the device flow: the setup panel shows a short code and google.com/device, you
//! enter it there, and the plugin, asking Google every few seconds, trades the waiting sign-in
//! for a refresh token, kept in the plugin's storage. The client asks only for `drive.file`: it can see the files and
//! folders it made itself, and nothing else in your Drive.
//!
//! Copies go in one folder the plugin makes (`Runewatt backups` unless set), found again by
//! its ID. A backup goes up through a resumable upload (parts of 1 MiB, a multiple of the
//! 256 KiB Google wants) and comes back with ranged `alt=media` downloads. Backups are
//! encrypted before they get here, and the key never does.

use runewatt_plugin_sdk::backup::{self, Step, Transfer};
use runewatt_plugin_sdk::http::{Request, Response};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::setup::device::{self, Flow};
use runewatt_plugin_sdk::util::percent_encode;

const OAUTH: &str = "https://oauth2.googleapis.com";
const API: &str = "https://www.googleapis.com/drive/v3";
const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3";
const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const FOLDER_TYPE: &str = "application/vnd.google-apps.folder";
/// A part: four times the 256 KiB Google wants every part but the last to be a multiple of.
const PART: u32 = backup::PART_MAX;
/// Listing pages read for one list (1000 files each).
const MAX_PAGES: usize = 100;

struct Drive {
    client_id: String,
    client_secret: String,
    /// The folder's name, and its ID once found or made.
    folder_name: String,
    folder: Option<String>,
    /// The kept folder ID has been checked since this start.
    folder_checked: bool,
    /// None until signed in.
    refresh_token: Option<String>,
    access_token: Option<String>,
    /// The setup panel's status: connected, or waiting for the code to be entered.
    status: Entity,
    sign_in: Flow,
}

const NOT_SIGNED_IN: &str = "Google Drive isn't signed in yet: enter the code shown in the plugin's setup";

fn text(c: &Value, key: &str) -> String {
    c[key].as_str().unwrap_or_default().trim().to_owned()
}

fn stored(key: &str) -> Result<Option<String>> {
    Ok(storage::get(key)?.and_then(|b| String::from_utf8(b).ok()).filter(|s| !s.is_empty()))
}

/// A string in a Drive query: quotes and backslashes escaped.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Google's error reason (`storageQuotaExceeded`) and message, or "".
fn api_error(r: &Response) -> (String, String) {
    let v = r.json::<Value>().unwrap_or(Value::Null);
    let e = &v["error"];
    let reason = e["errors"][0]["reason"].as_str().or(e["status"].as_str()).unwrap_or_default().to_owned();
    let message = e["message"].as_str().map(str::to_owned);
    (reason, message.unwrap_or_else(|| String::from_utf8_lossy(&r.body).chars().take(200).collect()))
}

fn failed(what: &str, r: &Response) -> Error {
    let (reason, why) = api_error(r);
    match r.status {
        401 => Error::Host(HostError::Denied(format!("Google refused the sign-in ({what}): {why}"))),
        404 => Error::Host(HostError::NotFound(format!("{what}: {why}"))),
        403 if reason == "storageQuotaExceeded" => {
            Error::Host(HostError::LimitExceeded("the Google Drive is full".into()))
        }
        403 if reason.contains("RateLimitExceeded") || reason == "rateLimitExceeded" => {
            Error::Host(HostError::Unavailable(format!("Google Drive is busy ({what}); try again later")))
        }
        429 | 500 | 502 | 503 => {
            Error::Host(HostError::Unavailable(format!("Google Drive is busy ({what}); try again later")))
        }
        s => Error::msg(format!("Google Drive answered {s} to {what}: {reason} {why}")),
    }
}

/// The OAuth error (`authorization_pending`) in a token endpoint's answer, or "".
fn oauth_error(r: &Response) -> String {
    r.json::<Value>().ok().and_then(|v| v["error"].as_str().map(str::to_owned)).unwrap_or_default()
}

impl Drive {
    /// A new access token from the refresh token (Google keeps the same refresh token).
    fn renew(&mut self) -> Result<String> {
        let Some(refresh_token) = self.refresh_token.clone() else {
            return Err(Error::Host(HostError::Unavailable(NOT_SIGNED_IN.into())));
        };
        let r = Request::post(format!("{OAUTH}/token"))
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", &self.client_id),
                ("client_secret", &self.client_secret),
                ("refresh_token", &refresh_token),
            ])
            .send()?;
        if !r.ok() {
            let why = oauth_error(&r);
            if why != "invalid_grant" {
                return Err(Error::Host(HostError::Unavailable(format!(
                    "Google couldn't renew the sign-in just now (HTTP {} {why})",
                    r.status
                ))));
            }
            // Revoked, or expired (as happens after a week to clients still in testing): sign
            // in afresh, and don't take a given token that was turned down again.
            storage::delete("refresh_token")?;
            storage::set("rejected", refresh_token.as_bytes())?;
            self.refresh_token = None;
            self.access_token = None;
            if let Err(e) = self.sign_in.restart(&mut self.status) {
                self.status.set("needs_pairing", json!({ "error": format!("Couldn't start a new sign-in: {e}") }))?;
            }
            return Err(Error::Host(HostError::Denied(
                "Google no longer accepts the sign-in: sign in again with the code in the plugin's setup".into(),
            )));
        }
        let v: Value = r.json()?;
        let token = v["access_token"].as_str().map(str::to_owned).ok_or("Google sent no access token")?;
        self.access_token = Some(token.clone());
        Ok(token)
    }

    /// `make` with a valid access token: renewed once if Google says it has run out.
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

    fn post_json(&mut self, url: &str, body: &Value) -> Result<Response> {
        let body = body.to_string();
        self.send(|t| {
            Request::post(url)
                .bearer(t)
                .header("Content-Type", "application/json; charset=UTF-8")
                .body(body.clone().into_bytes())
        })
    }

    /// Files matching `q`, every page, as `(id, name, size)`.
    fn search(&mut self, q: &str) -> Result<Vec<(String, String, u64)>> {
        let mut out = Vec::new();
        let mut page_token = String::new();
        for _ in 0..MAX_PAGES {
            let r = self.send(|t| {
                let mut r = Request::get(format!("{API}/files"))
                    .query("q", q)
                    .query("spaces", "drive")
                    .query("pageSize", "1000")
                    .query("fields", "nextPageToken,files(id,name,size)");
                if !page_token.is_empty() {
                    r = r.query("pageToken", &page_token);
                }
                r.bearer(t)
            })?;
            if !r.ok() {
                return Err(failed("listing the folder", &r));
            }
            let v: Value = r.json()?;
            for f in v["files"].as_array().into_iter().flatten() {
                if let (Some(id), Some(name)) = (f["id"].as_str(), f["name"].as_str()) {
                    // Drive gives sizes as strings.
                    let size = f["size"].as_str().and_then(|s| s.parse().ok()).or(f["size"].as_u64()).unwrap_or(0);
                    out.push((id.to_owned(), name.to_owned(), size));
                }
            }
            match v["nextPageToken"].as_str() {
                Some(next) if !next.is_empty() => page_token = next.to_owned(),
                _ => return Ok(out),
            }
        }
        Ok(out)
    }

    /// The folder's ID: kept, found by name (among folders this client made), or made now.
    /// With `make` false, `None` when there's no folder yet.
    fn folder(&mut self, make: bool) -> Result<Option<String>> {
        if let Some(id) = self.folder.clone() {
            if self.folder_checked {
                return Ok(Some(id));
            }
            // Still there and not in the bin, since it was kept?
            let url = format!("{API}/files/{}?fields=id,trashed", percent_encode(&id));
            let r = self.send(|t| Request::get(url.clone()).bearer(t))?;
            match r.status {
                200 if r.json::<Value>()?["trashed"] != true => {
                    self.folder_checked = true;
                    return Ok(Some(id));
                }
                200 | 404 => self.forget_folder()?,
                _ => return Err(failed("finding the folder", &r)),
            }
        }
        let q = format!(
            "name = {} and mimeType = '{FOLDER_TYPE}' and 'root' in parents and trashed = false",
            quoted(&self.folder_name)
        );
        let id = match self.search(&q)?.into_iter().next() {
            Some((id, ..)) => id,
            None if !make => return Ok(None),
            None => {
                let body = json!({ "name": self.folder_name, "mimeType": FOLDER_TYPE, "parents": ["root"] });
                let r = self.post_json(&format!("{API}/files?fields=id"), &body)?;
                if !r.ok() {
                    return Err(failed("making the folder", &r));
                }
                r.json::<Value>()?["id"].as_str().map(str::to_owned).ok_or("Google gave the folder no ID")?
            }
        };
        storage::set("folder", format!("{}|{id}", self.folder_name).as_bytes())?;
        self.folder = Some(id.clone());
        self.folder_checked = true;
        Ok(Some(id))
    }

    /// The files called `name` in the folder (normally one), as `(id, size)`.
    fn find(&mut self, name: &str) -> Result<Vec<(String, u64)>> {
        let Some(folder) = self.folder(false)? else { return Ok(vec![]) };
        let q = format!("name = {} and {} in parents and trashed = false", quoted(name), quoted(&folder));
        Ok(self.search(&q)?.into_iter().map(|(id, _, size)| (id, size)).collect())
    }

    fn list(&mut self) -> Result<Vec<String>> {
        let Some(folder) = self.folder(false)? else { return Ok(vec![]) };
        let q = format!("{} in parents and trashed = false and mimeType != '{FOLDER_TYPE}'", quoted(&folder));
        Ok(self.search(&q)?.into_iter().map(|(_, name, _)| name).collect())
    }

    fn forget_folder(&mut self) -> Result<()> {
        self.folder = None;
        storage::delete("folder")
    }

    fn put_start(&mut self, name: &str, size: u64) -> Result<Value> {
        let folder = self.folder(true)?.unwrap_or_default();
        // A copy with this name is replaced: its content updated in place.
        let existing = self.find(name)?.into_iter().next();
        let size_header = size.to_string();
        let r = match &existing {
            Some((id, _)) => {
                let url = format!("{UPLOAD}/files/{}?uploadType=resumable", percent_encode(id));
                self.send(|t| {
                    Request::new("PATCH", url.clone())
                        .bearer(t)
                        .header("Content-Type", "application/json; charset=UTF-8")
                        .header("X-Upload-Content-Type", "application/octet-stream")
                        .header("X-Upload-Content-Length", size_header.clone())
                        .body(b"{}".to_vec())
                })?
            }
            None => {
                let url = format!("{UPLOAD}/files?uploadType=resumable");
                let body = json!({ "name": name, "parents": [folder] }).to_string();
                self.send(|t| {
                    Request::post(url.clone())
                        .bearer(t)
                        .header("Content-Type", "application/json; charset=UTF-8")
                        .header("X-Upload-Content-Type", "application/octet-stream")
                        .header("X-Upload-Content-Length", size_header.clone())
                        .body(body.clone().into_bytes())
                })?
            }
        };
        if !r.ok() {
            return Err(failed(&format!("starting to send {name}"), &r));
        }
        let session = r.header("location").map(str::to_owned).ok_or("Google gave no upload address")?;
        // Only ever sent to Google's own upload address.
        if !session.starts_with(&format!("{UPLOAD}/")) {
            return Err(Error::msg("Google gave an unexpected upload address"));
        }
        Ok(backup::put_started(PART, Some(json!({ "url": session }))))
    }

    fn put_part(
        &mut self,
        transfer: &Transfer,
        size: u64,
        offset: u64,
        len: u32,
        upload: &Option<Value>,
    ) -> Result<()> {
        let url = upload
            .as_ref()
            .and_then(|u| u["url"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| Error::invalid("the upload session was lost"))?;
        let bytes = transfer.read(offset, len)?;
        if bytes.is_empty() {
            return Err(Error::invalid("nothing to send at that offset"));
        }
        let range = format!("bytes {offset}-{}/{size}", offset + bytes.len() as u64 - 1);
        let r = self
            .send(|t| Request::put(url.clone()).bearer(t).header("Content-Range", range.clone()).body(bytes.clone()))?;
        // 308: more to come; 200 or 201: that was the last part.
        if !matches!(r.status, 200 | 201 | 308) {
            return Err(failed("sending a part", &r));
        }
        Ok(())
    }

    fn get_part(&mut self, transfer: &Transfer, offset: u64, len: u32, download: &Option<Value>) -> Result<()> {
        let id = download
            .as_ref()
            .and_then(|d| d["id"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| Error::invalid("the download was lost"))?;
        let url = format!("{API}/files/{}?alt=media", percent_encode(&id));
        let range = format!("bytes={offset}-{}", offset + u64::from(len) - 1);
        let r = self.send(|t| Request::get(url.clone()).bearer(t).header("Range", range.clone()))?;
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
            return Err(Error::msg(format!("Google Drive sent {} bytes of the {len} asked for", body.len())));
        }
        transfer.write(offset, &body)
    }

    fn step(&mut self, step: Step) -> Result<Value> {
        Ok(match step {
            Step::List => backup::listed(self.list()?),
            Step::PutStart { name, size } => self.put_start(&name, size)?,
            Step::PutPart { transfer, size, offset, len, upload, .. } => {
                self.put_part(&transfer, size, offset, len, &upload)?;
                backup::next(upload)
            }
            Step::PutFinish { name, size, .. } => {
                // The last part made the file; check it's all there.
                let there = self.find(&name)?.into_iter().map(|(_, s)| s).max();
                if there != Some(size) {
                    return Err(Error::msg(format!(
                        "Google Drive kept {} bytes of {name}'s {size}",
                        there.unwrap_or(0)
                    )));
                }
                info!("kept {name} ({size} bytes) in Google Drive");
                backup::done()
            }
            Step::GetStart { name } => {
                let Some((id, size)) = self.find(&name)?.into_iter().next() else {
                    return Err(Error::Host(HostError::NotFound(format!("{name} isn't in the folder"))));
                };
                backup::get_started(size, PART, Some(json!({ "id": id })))
            }
            Step::GetPart { transfer, offset, len, download, .. } => {
                self.get_part(&transfer, offset, len, &download)?;
                backup::next(download)
            }
            Step::Delete { name } => {
                for (id, _) in self.find(&name)? {
                    let url = format!("{API}/files/{}", percent_encode(&id));
                    let r = self.send(|t| Request::new("DELETE", url.clone()).bearer(t))?;
                    if !r.ok() && r.status != 404 {
                        return Err(failed(&format!("deleting {name}"), &r));
                    }
                }
                backup::done()
            }
        })
    }
}

/// The refresh token: given, or kept from an earlier sign-in. None until someone signs in.
fn known_token(client_id: &str, c: &Value) -> Result<Option<String>> {
    // A sign-in belongs to the client it was made with, and so does the folder it made.
    if stored("owner")?.as_deref() != Some(client_id) {
        for key in ["refresh_token", "device_code", "device_prompt", "folder", "sign_in", "rejected"] {
            storage::delete(key)?;
        }
        storage::set("owner", client_id.as_bytes())?;
    }
    let given = text(c, "refresh_token");
    if !given.is_empty() && stored("rejected")?.as_deref() != Some(given.as_str()) {
        return Ok(Some(given));
    }
    stored("refresh_token")
}

impl Plugin for Drive {
    fn init(c: Config) -> Result<Self> {
        let c = c.0;
        let (client_id, client_secret) = (text(&c, "client_id"), text(&c, "client_secret"));
        if client_id.is_empty() || client_secret.is_empty() {
            return Err(Error::invalid(
                "give the client ID and secret of your Google OAuth client (console.cloud.google.com, Credentials, \
                 type TVs and Limited Input devices)",
            ));
        }
        let folder_name = match text(&c, "folder") {
            f if f.is_empty() => "Runewatt backups".to_owned(),
            f if f.contains('/') || f.chars().count() > 100 => {
                return Err(Error::invalid("the folder is one name (no /), at most 100 characters"));
            }
            f => f,
        };
        let refresh_token = known_token(&client_id, &c)?;
        // The folder found or made before, if it had this name.
        let folder = stored("folder")?
            .and_then(|s| s.rsplit_once('|').map(|(n, id)| (n.to_owned(), id.to_owned())))
            .filter(|(n, _)| *n == folder_name)
            .map(|(_, id)| id);
        for (service, description) in [
            ("sign_in", "Get a new code to sign in to Google with."),
            ("test_connection", "Check that Google Drive answers and the folder can be read."),
        ] {
            ServiceDef::new("google_drive", service).description(description).register()?;
        }
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("Google Drive connection").diagnostic(),
            if refresh_token.is_some() { "connected" } else { "needs_pairing" },
            json!({}),
        )?;
        let sign_in = Flow::new("Google", &format!("{OAUTH}/device/code"), &format!("{OAUTH}/token"))
            .start_with(&[("client_id", &client_id), ("scope", SCOPE)])
            .poll_with(&[("client_id", &client_id), ("client_secret", &client_secret)]);
        let mut me = Drive {
            client_id,
            client_secret,
            folder_name,
            folder,
            folder_checked: false,
            refresh_token,
            access_token: None,
            status,
            sign_in,
        };
        if me.refresh_token.is_none() {
            me.sign_in.begin(&mut me.status).map_err(|e| {
                Error::invalid(format!(
                    "Google refused to start a sign-in ({e}). Check the client ID, and that the client's type is \
                     TVs and Limited Input devices"
                ))
            })?;
        }
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer != device::TIMER {
            return Ok(());
        }
        let Some(tokens) = self.sign_in.on_timer(&mut self.status)? else { return Ok(()) };
        let Some(token) = tokens["refresh_token"].as_str().filter(|t| !t.is_empty()) else {
            self.status
                .set("needs_pairing", json!({ "error": "Google sent no refresh token. Choose Get a new code." }))?;
            return Ok(());
        };
        storage::set("refresh_token", token.as_bytes())?;
        storage::delete("rejected")?;
        self.refresh_token = Some(token.to_owned());
        self.access_token = tokens["access_token"].as_str().map(str::to_owned);
        self.status.set("connected", json!({}))?;
        info!("signed in to Google Drive");
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("google_drive", "sign_in") {
            if self.refresh_token.is_some() {
                return Err(Error::invalid("Google Drive is already signed in"));
            }
            self.sign_in.restart(&mut self.status)?;
            return Ok(None);
        }
        if call.is("google_drive", "test_connection") {
            if self.refresh_token.is_none() {
                return Err(Error::invalid(NOT_SIGNED_IN));
            }
            self.step(Step::List)?;
            self.status.set("connected", json!({}))?;
            return Ok(None);
        }
        match Step::from_call(&call) {
            Some(step) => self.step(step?).map(Some),
            None => Err(call.unsupported()),
        }
    }
}

export_plugin!(Drive);
