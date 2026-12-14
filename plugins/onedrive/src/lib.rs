//! OneDrive for Runewatt's off-site backup copies (`runewatt:backup@0.1.0`, docs/backups.md).
//!
//! It signs in with your own Microsoft app registration through the device code flow: the setup
//! panel shows a short code and microsoft.com/devicelogin, you enter it there, and the plugin,
//! asking Microsoft every few seconds, trades the waiting sign-in for a refresh token, kept in
//! the plugin's storage. Microsoft replaces the refresh token each time an access token is renewed, so the newest is
//! kept. The app asks only for `Files.ReadWrite.AppFolder`: it can reach its own folder under
//! Apps in your OneDrive and nothing else.
//!
//! A backup goes up through an upload session (`createUploadSession`, then parts of 960 KiB,
//! a multiple of the 320 KiB OneDrive wants, sent to the session's address) and comes back with
//! ranged downloads from the file's download address. Neither of those addresses takes the
//! sign-in: they carry their own. Backups are encrypted before they get here, and the key
//! never does.

use runewatt_plugin_sdk::backup::{self, Step, Transfer};
use runewatt_plugin_sdk::http::{Request, Response};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::setup::device::{self, Flow};
use runewatt_plugin_sdk::util::percent_encode;

const LOGIN: &str = "https://login.microsoftonline.com";
const GRAPH: &str = "https://graph.microsoft.com/v1.0";
const SCOPE: &str = "Files.ReadWrite.AppFolder offline_access";
/// A part: three times the 320 KiB OneDrive wants every part but the last to be a multiple of,
/// and under the most a plugin may send in one request.
const PART: u32 = 3 * 320 * 1024;
/// Folder pages read for one list.
const MAX_PAGES: usize = 100;

struct OneDrive {
    client_id: String,
    tenant: String,
    /// Percent-encoded path segments under the app folder, each starting with `/`: "" or "/house".
    folder: String,
    /// None until signed in.
    refresh_token: Option<String>,
    access_token: Option<String>,
    /// The setup panel's status: connected, or waiting for the code to be entered.
    status: Entity,
    sign_in: Flow,
}

const NOT_SIGNED_IN: &str = "OneDrive isn't signed in yet: enter the code shown in the plugin's setup";

fn text(c: &Value, key: &str) -> String {
    c[key].as_str().unwrap_or_default().trim().to_owned()
}

fn stored(key: &str) -> Result<Option<String>> {
    Ok(storage::get(key)?.and_then(|b| String::from_utf8(b).ok()).filter(|s| !s.is_empty()))
}

/// Graph's error code (`itemNotFound`) and message, or "".
fn graph_error(r: &Response) -> (String, String) {
    let v = r.json::<Value>().unwrap_or(Value::Null);
    let e = &v["error"];
    let code = e["code"].as_str().unwrap_or_default().to_owned();
    let message = e["message"].as_str().map(str::to_owned);
    (code, message.unwrap_or_else(|| String::from_utf8_lossy(&r.body).chars().take(200).collect()))
}

fn failed(what: &str, r: &Response) -> Error {
    let (code, why) = graph_error(r);
    match r.status {
        401 => Error::Host(HostError::Denied(format!("OneDrive refused the sign-in ({what}): {why}"))),
        404 => Error::Host(HostError::NotFound(format!("{what}: {why}"))),
        507 => Error::Host(HostError::LimitExceeded("the OneDrive is full".into())),
        _ if code == "quotaLimitReached" => Error::Host(HostError::LimitExceeded("the OneDrive is full".into())),
        429 | 503 | 509 => Error::Host(HostError::Unavailable(format!("OneDrive is busy ({what}); try again later"))),
        s => Error::msg(format!("OneDrive answered {s} to {what}: {code} {why}")),
    }
}

/// The OAuth error (`authorization_pending`) in a token endpoint's answer, or "".
fn oauth_error(r: &Response) -> String {
    r.json::<Value>().ok().and_then(|v| v["error"].as_str().map(str::to_owned)).unwrap_or_default()
}

impl OneDrive {
    /// The address of `name` in the folder, ready for `:/children`-style suffixes.
    fn item(&self, name: &str) -> String {
        format!("{GRAPH}/me/drive/special/approot:{}/{}", self.folder, percent_encode(name))
    }

    /// A new access token from the refresh token, keeping the replacement refresh token.
    fn renew(&mut self) -> Result<String> {
        let Some(refresh_token) = self.refresh_token.clone() else {
            return Err(Error::Host(HostError::Unavailable(NOT_SIGNED_IN.into())));
        };
        let r = Request::post(format!("{LOGIN}/{}/oauth2/v2.0/token", self.tenant))
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", &self.client_id),
                ("refresh_token", &refresh_token),
                ("scope", SCOPE),
            ])
            .send()?;
        if !r.ok() {
            let why = oauth_error(&r);
            if why != "invalid_grant" {
                return Err(Error::Host(HostError::Unavailable(format!(
                    "Microsoft couldn't renew the sign-in just now (HTTP {} {why})",
                    r.status
                ))));
            }
            // Revoked or expired: sign in afresh.
            storage::delete("refresh_token")?;
            self.refresh_token = None;
            self.access_token = None;
            if let Err(e) = self.sign_in.restart(&mut self.status) {
                self.status.set("needs_pairing", json!({ "error": format!("Couldn't start a new sign-in: {e}") }))?;
            }
            return Err(Error::Host(HostError::Denied(
                "Microsoft no longer accepts the sign-in: sign in again with the code in the plugin's setup".into(),
            )));
        }
        let v: Value = r.json()?;
        let token = v["access_token"].as_str().map(str::to_owned).ok_or("Microsoft sent no access token")?;
        if let Some(next) = v["refresh_token"].as_str().filter(|t| !t.is_empty()) {
            self.refresh_token = Some(next.to_owned());
            storage::set("refresh_token", next.as_bytes())?;
        }
        self.access_token = Some(token.clone());
        Ok(token)
    }

    /// `make` with a valid access token: renewed once if Graph says it has run out.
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

    fn get(&mut self, url: &str) -> Result<Response> {
        self.send(|t| Request::get(url).bearer(t))
    }

    fn list(&mut self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let mut url = if self.folder.is_empty() {
            format!("{GRAPH}/me/drive/special/approot/children?$top=1000")
        } else {
            format!("{GRAPH}/me/drive/special/approot:{}:/children?$top=1000", self.folder)
        };
        for _ in 0..MAX_PAGES {
            let r = self.get(&url)?;
            if r.status == 404 {
                return Ok(names); // no folder yet: nothing copied yet
            }
            if !r.ok() {
                return Err(failed("listing the folder", &r));
            }
            let page: Value = r.json()?;
            for e in page["value"].as_array().into_iter().flatten() {
                if e.get("file").is_some()
                    && let Some(n) = e["name"].as_str()
                {
                    names.push(n.to_owned());
                }
            }
            match page["@odata.nextLink"].as_str() {
                // Only ever followed to Graph itself, where the sign-in may go.
                Some(next) if next.starts_with(&format!("{GRAPH}/")) => url = next.to_owned(),
                _ => return Ok(names),
            }
        }
        Ok(names)
    }

    /// `name`'s size and download address.
    fn metadata(&mut self, name: &str) -> Result<(u64, String)> {
        let r = self.get(&self.item(name))?;
        if !r.ok() {
            return Err(failed(&format!("finding {name}"), &r));
        }
        let v: Value = r.json()?;
        let size = v["size"].as_u64().ok_or("OneDrive gave no size")?;
        let url = v["@microsoft.graph.downloadUrl"].as_str().unwrap_or_default().to_owned();
        Ok((size, url))
    }

    fn url(state: &Option<Value>, what: &str) -> Result<String> {
        state
            .as_ref()
            .and_then(|u| u["url"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| Error::invalid(format!("the {what} was lost")))
    }

    fn put_part(transfer: &Transfer, size: u64, offset: u64, len: u32, upload: &Option<Value>) -> Result<()> {
        let url = Self::url(upload, "upload session")?;
        let bytes = transfer.read(offset, len)?;
        if bytes.is_empty() {
            return Err(Error::invalid("nothing to send at that offset"));
        }
        let end = offset + bytes.len() as u64 - 1;
        // The session's address carries its own authorization; the sign-in mustn't go with it.
        let r = Request::put(url).header("Content-Range", format!("bytes {offset}-{end}/{size}")).body(bytes).send()?;
        if !matches!(r.status, 200..=202) {
            return Err(failed("sending a part", &r));
        }
        Ok(())
    }

    fn fetch(url: &str, offset: u64, len: u32) -> Result<Response> {
        let range = format!("bytes={offset}-{}", offset + u64::from(len) - 1);
        Request::get(url).header("Range", range).send()
    }

    /// A part, from the download address in `download`, which is fetched again if it has
    /// expired. The state to carry on with comes back.
    fn get_part(
        &mut self,
        name: &str,
        transfer: &Transfer,
        offset: u64,
        len: u32,
        download: Option<Value>,
    ) -> Result<Option<Value>> {
        let mut url = Self::url(&download, "download address")?;
        let mut state = download;
        let mut r = Self::fetch(&url, offset, len)?;
        if matches!(r.status, 401 | 403 | 404 | 410) {
            url = self.metadata(name)?.1;
            state = Some(json!({ "url": url }));
            r = Self::fetch(&url, offset, len)?;
        }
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
            return Err(Error::msg(format!("OneDrive sent {} bytes of the {len} asked for", body.len())));
        }
        transfer.write(offset, &body)?;
        Ok(state)
    }

    fn step(&mut self, step: Step) -> Result<Value> {
        Ok(match step {
            Step::List => backup::listed(self.list()?),
            Step::PutStart { name, .. } => {
                let url = format!("{}:/createUploadSession", self.item(&name));
                let body = json!({ "item": { "@microsoft.graph.conflictBehavior": "replace" } }).to_string();
                let r = self.send(|t| {
                    Request::post(url.clone())
                        .bearer(t)
                        .header("Content-Type", "application/json")
                        .body(body.clone().into_bytes())
                })?;
                if !r.ok() {
                    return Err(failed(&format!("starting to send {name}"), &r));
                }
                let upload = r.json::<Value>()?["uploadUrl"]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or("OneDrive gave no upload address")?;
                backup::put_started(PART, Some(json!({ "url": upload })))
            }
            Step::PutPart { transfer, size, offset, len, upload, .. } => {
                Self::put_part(&transfer, size, offset, len, &upload)?;
                backup::next(upload)
            }
            Step::PutFinish { name, size, .. } => {
                // The last part made the file; check it's all there.
                let (there, _) = self.metadata(&name)?;
                if there != size {
                    return Err(Error::msg(format!("OneDrive kept {there} bytes of {name}'s {size}")));
                }
                info!("kept {name} ({size} bytes) in OneDrive");
                backup::done()
            }
            Step::GetStart { name } => {
                let (size, url) = self.metadata(&name)?;
                backup::get_started(size, PART, Some(json!({ "url": url })))
            }
            Step::GetPart { name, transfer, offset, len, download, .. } => {
                let state = self.get_part(&name, &transfer, offset, len, download)?;
                backup::next(state)
            }
            Step::Delete { name } => {
                let url = self.item(&name);
                let r = self.send(|t| Request::new("DELETE", url.clone()).bearer(t))?;
                if !r.ok() && r.status != 404 {
                    return Err(failed(&format!("deleting {name}"), &r));
                }
                backup::done()
            }
        })
    }
}

/// The refresh token: given, or kept from an earlier sign-in. None until someone signs in.
fn known_token(client_id: &str, tenant: &str, c: &Value) -> Result<Option<String>> {
    // A sign-in belongs to the app and tenant it was made with.
    let owner = format!("{client_id}|{tenant}");
    if stored("owner")?.as_deref() != Some(owner.as_str()) {
        for key in ["refresh_token", "given", "device_code", "device_prompt", "sign_in"] {
            storage::delete(key)?;
        }
        storage::set("owner", owner.as_bytes())?;
    }
    // A given token is used until Microsoft replaces it; after that, the replacement.
    let given = text(c, "refresh_token");
    if !given.is_empty() && stored("given")?.as_deref() != Some(given.as_str()) {
        storage::set("given", given.as_bytes())?;
        storage::set("refresh_token", given.as_bytes())?;
        return Ok(Some(given));
    }
    stored("refresh_token")
}

/// A tenant as it goes in the sign-in address: `common`, `consumers`, `organizations`, a
/// domain or a directory ID.
fn valid_tenant(t: &str) -> bool {
    !t.is_empty() && t.len() <= 64 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

impl Plugin for OneDrive {
    fn init(c: Config) -> Result<Self> {
        let c = c.0;
        let client_id = text(&c, "client_id");
        if client_id.is_empty() || !client_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(Error::invalid(
                "give the Application (client) ID of your app registration (entra.microsoft.com, App registrations)",
            ));
        }
        let tenant = match text(&c, "tenant") {
            t if t.is_empty() => "common".to_owned(),
            t if valid_tenant(&t) => t,
            t => return Err(Error::invalid(format!("{t:?} isn't a tenant (common, consumers, a domain or an ID)"))),
        };
        let mut folder = String::new();
        for seg in text(&c, "folder").split('/').filter(|s| !s.is_empty()) {
            if seg == "." || seg == ".." {
                return Err(Error::invalid("the folder can't contain . or .."));
            }
            folder.push('/');
            folder.push_str(&percent_encode(seg));
        }
        let refresh_token = known_token(&client_id, &tenant, &c)?;
        for (service, description) in [
            ("sign_in", "Get a new code to sign in to Microsoft with."),
            ("test_connection", "Check that OneDrive answers and the app folder can be read."),
        ] {
            ServiceDef::new("onedrive", service).description(description).register()?;
        }
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("OneDrive connection").diagnostic(),
            if refresh_token.is_some() { "connected" } else { "needs_pairing" },
            json!({}),
        )?;
        let devicecode = format!("{LOGIN}/{tenant}/oauth2/v2.0/devicecode");
        let token = format!("{LOGIN}/{tenant}/oauth2/v2.0/token");
        let sign_in = Flow::new("Microsoft", &devicecode, &token)
            .start_with(&[("client_id", &client_id), ("scope", SCOPE)])
            .poll_with(&[("client_id", &client_id)]);
        let mut me = OneDrive { client_id, tenant, folder, refresh_token, access_token: None, status, sign_in };
        if me.refresh_token.is_none() {
            me.sign_in.begin(&mut me.status).map_err(|e| {
                Error::invalid(format!(
                    "Microsoft refused to start a sign-in ({e}). Check the client ID, that the app allows public \
                     client flows, and the tenant"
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
            self.status.set(
                "needs_pairing",
                json!({ "error": "Microsoft sent no refresh token: allow offline_access for the app, then choose Get a new code." }),
            )?;
            return Ok(());
        };
        storage::set("refresh_token", token.as_bytes())?;
        self.refresh_token = Some(token.to_owned());
        self.access_token = tokens["access_token"].as_str().map(str::to_owned);
        self.status.set("connected", json!({}))?;
        info!("signed in to OneDrive");
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("onedrive", "sign_in") {
            if self.refresh_token.is_some() {
                return Err(Error::invalid("OneDrive is already signed in"));
            }
            self.sign_in.restart(&mut self.status)?;
            return Ok(None);
        }
        if call.is("onedrive", "test_connection") {
            if self.refresh_token.is_none() {
                return Err(Error::invalid(NOT_SIGNED_IN));
            }
            self.list()?;
            self.status.set("connected", json!({}))?;
            return Ok(None);
        }
        match Step::from_call(&call) {
            Some(step) => self.step(step?).map(Some),
            None => Err(call.unsupported()),
        }
    }
}

export_plugin!(OneDrive);
