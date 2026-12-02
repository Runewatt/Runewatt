//! Signing in with a username and password over HTTP, the way Home Assistant does it, so its
//! frontend's login page and its phone apps work as well as Runewatt's own (docs/accounts.md):
//!
//! 1. `POST /auth/login_flow` starts a sign-in for an app (`client_id`) that will be sent back
//!    to `redirect_uri`, and answers with the form to fill in.
//! 2. `POST /auth/login_flow/{flow_id}` with the username and password answers with a code.
//! 3. `POST /auth/token` trades the code for a refresh token and an access token, and later
//!    the refresh token for new access tokens. `action=revoke` (or `POST /auth/revoke`) signs
//!    out.
//!
//! Passkeys skip the form: `POST /auth/passkey/start` answers what the browser needs to ask
//! for one, and `POST /auth/passkey/finish` with its answer gives the same kind of code
//! (`auth/passkeys.rs`).
//!
//! Wrong passwords and passkeys count towards the same per-address ban as wrong tokens.

use crate::routes::RouteSpec;
use crate::scope::Need;
use crate::{AppState, client_ip};
use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A sign-in, or a code from one, must be finished within this.
const FLOW_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// Unfinished sign-ins and unused codes kept at once; past it, the oldest go.
const MAX_PENDING: usize = 1000;
const MAX_BODY: usize = 16 << 10;

/// Home Assistant's phone apps and where they want the code sent.
const HA_APPS: [&str; 4] = [
    "https://home-assistant.io/iOS",
    "https://home-assistant.io/iOS/dev",
    "https://home-assistant.io/iOS/beta",
    "https://home-assistant.io/android",
];
const HA_APP_REDIRECT: &str = "homeassistant://auth-callback";

struct Flow {
    client_id: String,
    started: Instant,
    /// Who started it (`auth::address_of`).
    from: std::net::IpAddr,
}

struct Code {
    user_id: String,
    client_id: String,
    started: Instant,
}

/// Sign-ins in progress and codes not yet traded, in memory.
#[derive(Default)]
pub struct Logins {
    flows: Mutex<HashMap<String, Flow>>,
    codes: Mutex<HashMap<String, Code>>,
}

fn new_id() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

/// Make room for one more: forget what's expired, then the oldest.
fn make_room<T>(m: &mut HashMap<String, T>, started: impl Fn(&T) -> Instant) {
    m.retain(|_, v| started(v).elapsed() < FLOW_LIFETIME);
    while m.len() >= MAX_PENDING {
        let Some(oldest) = m.iter().min_by_key(|(_, v)| started(v)).map(|(k, _)| k.clone()) else { break };
        m.remove(&oldest);
    }
}

impl Logins {
    fn start(&self, client_id: &str, from: std::net::IpAddr) -> String {
        let id = new_id();
        let from = crate::auth::address_of(from);
        let mut f = self.flows.lock();
        crate::auth::make_room_from(&mut f, from, MAX_PENDING, FLOW_LIFETIME, |v| v.started, |v| v.from);
        f.insert(id.clone(), Flow { client_id: client_id.to_owned(), started: Instant::now(), from });
        id
    }

    /// The app a sign-in in progress is for.
    fn flow_client(&self, flow_id: &str) -> Option<String> {
        let f = self.flows.lock();
        f.get(flow_id).filter(|v| v.started.elapsed() < FLOW_LIFETIME).map(|v| v.client_id.clone())
    }

    fn finish(&self, flow_id: &str, user_id: &str) -> Option<String> {
        let flow = self.flows.lock().remove(flow_id)?;
        let code = new_id();
        let mut c = self.codes.lock();
        make_room(&mut c, |v| v.started);
        c.insert(
            code.clone(),
            Code { user_id: user_id.to_owned(), client_id: flow.client_id, started: Instant::now() },
        );
        Some(code)
    }

    /// A code for an app straight away, with no form in between (a passkey sign-in).
    fn issue(&self, client_id: &str, user_id: &str) -> String {
        let code = new_id();
        let mut c = self.codes.lock();
        make_room(&mut c, |v| v.started);
        c.insert(
            code.clone(),
            Code { user_id: user_id.to_owned(), client_id: client_id.to_owned(), started: Instant::now() },
        );
        code
    }

    /// A code is used once, by the app it was made for.
    fn take_code(&self, code: &str, client_id: &str) -> Option<String> {
        let c = self.codes.lock().remove(code)?;
        (c.started.elapsed() < FLOW_LIFETIME && c.client_id == client_id).then_some(c.user_id)
    }
}

/// `scheme://authority` of an http(s) URL, lowercased; `None` for anything else.
pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    if authority.is_empty()
        || authority.contains(['@', '\\'])
        || authority.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(format!("{scheme}://{}", authority.to_ascii_lowercase()))
}

/// A sign-in's code may only be sent back to the app that asked for it: an address on the
/// same site as the app's `client_id`, or a Home Assistant phone app's own link.
pub fn redirect_ok(client_id: &str, redirect_uri: &str) -> bool {
    if client_id.len() > 512 || redirect_uri.len() > 1024 {
        return false;
    }
    if HA_APPS.contains(&client_id) {
        return redirect_uri == HA_APP_REDIRECT;
    }
    matches!((origin(client_id), origin(redirect_uri)), (Some(a), Some(b)) if a == b)
}

/// "Firefox on Linux", from the browser's User-Agent, to tell sessions apart.
pub fn device_name(user_agent: Option<&str>, client_id: &str) -> String {
    if client_id.starts_with("https://home-assistant.io/iOS") {
        return "Home Assistant app (iOS)".into();
    }
    if client_id == "https://home-assistant.io/android" {
        return "Home Assistant app (Android)".into();
    }
    let ua = user_agent.unwrap_or_default();
    let browser = [("Edg/", "Edge"), ("Firefox/", "Firefox"), ("Chrome/", "Chrome"), ("Safari/", "Safari")]
        .iter()
        .find(|(k, _)| ua.contains(k))
        .map(|(_, v)| *v);
    let os = [
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("Mac OS X", "macOS"),
        ("CrOS", "ChromeOS"),
        ("Linux", "Linux"),
    ]
    .iter()
    .find(|(k, _)| ua.contains(k))
    .map(|(_, v)| *v);
    match (browser, os) {
        (Some(b), Some(o)) => format!("{b} on {o}"),
        (Some(b), None) => b.into(),
        (None, Some(o)) => format!("An app on {o}"),
        (None, None) => "An app".into(),
    }
}

/// `application/x-www-form-urlencoded` (what `/auth/token` takes, as in OAuth), or JSON.
fn fields(content_type: Option<&str>, body: &[u8]) -> HashMap<String, String> {
    let text = String::from_utf8_lossy(body);
    if content_type.is_some_and(|c| c.starts_with("application/json")) {
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        return v
            .as_object()
            .map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect())
            .unwrap_or_default();
    }
    text.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

fn decode(s: &str) -> String {
    fn hex(c: u8) -> Option<u8> {
        (c as char).to_digit(16).map(|d| d as u8)
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => match (b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
                (Some(h), Some(l)) => {
                    out.push(h << 4 | l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn oauth_error(error: &str, description: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": error, "error_description": description}))).into_response()
}

fn banned() -> Response {
    crate::AuthRejection(StatusCode::FORBIDDEN).into_response()
}

const HANDLER: [Option<&str>; 2] = [Some("homeassistant"), None];

fn form(flow_id: &str, errors: Value) -> Value {
    json!({
        "type": "form",
        "flow_id": flow_id,
        "handler": HANDLER,
        "step_id": "init",
        "data_schema": [
            {"type": "string", "name": "username", "required": true},
            {"type": "string", "name": "password", "required": true},
        ],
        "errors": errors,
        "description_placeholders": null,
        "last_step": null,
        "preview": null,
    })
}

/// The request's head and body; `None` when the body is too big.
async fn read(req: Request) -> Option<(axum::http::request::Parts, Vec<u8>)> {
    let (parts, body) = req.into_parts();
    axum::body::to_bytes(body, MAX_BODY).await.ok().map(|b| (parts, b.to_vec()))
}

fn content_type(parts: &axum::http::request::Parts) -> Option<&str> {
    parts.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok())
}

async fn providers(State(state): State<AppState>) -> Response {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "providers": [{"name": "Runewatt", "id": null, "type": "homeassistant"}],
            "preselect_remember_me": true,
            "runewatt_setup_required": state.auth.setup_required(),
        })),
    )
        .into_response()
}

async fn start_flow(State(state): State<AppState>, req: Request) -> Response {
    let Some((parts, body)) = read(req).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    if state.limiter.is_banned(client_ip(&parts)) {
        return banned();
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default();
    if let Some(h) = v.get("handler").and_then(|h| h.get(0)).and_then(Value::as_str)
        && h != "homeassistant"
    {
        return crate::rest::message(StatusCode::NOT_FOUND, "Invalid handler specified");
    }
    let (client_id, redirect_uri) = (s("client_id"), s("redirect_uri"));
    if origin(client_id).is_none() {
        return crate::rest::message(StatusCode::BAD_REQUEST, "Invalid client id");
    }
    if !redirect_ok(client_id, redirect_uri) {
        return crate::rest::message(StatusCode::BAD_REQUEST, "invalid client id or redirect uri");
    }
    let flow_id = state.logins.start(client_id, client_ip(&parts));
    Json(form(&flow_id, json!({}))).into_response()
}

async fn continue_flow(State(state): State<AppState>, Path(flow_id): Path<String>, req: Request) -> Response {
    let Some((parts, body)) = read(req).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    let ip = client_ip(&parts);
    if state.limiter.is_banned(ip) {
        return banned();
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    let Some(client) = state.logins.flow_client(&flow_id) else {
        return crate::rest::message(StatusCode::NOT_FOUND, "Invalid flow specified");
    };
    if client != s("client_id") {
        return crate::rest::message(StatusCode::BAD_REQUEST, "Invalid client id");
    }
    let (username, password) = (s("username"), s("password"));
    let auth = state.auth.clone();
    let user = tokio::task::spawn_blocking(move || auth.check_password(&username, &password)).await.ok().flatten();
    let Some(user) = user else {
        state.limiter.record_failure(ip);
        tracing::warn!(target: "runewatt::audit", %ip, "wrong username or password");
        return Json(form(&flow_id, json!({"base": "invalid_auth"}))).into_response();
    };
    state.limiter.record_success(ip);
    let Some(code) = state.logins.finish(&flow_id, &user.id) else {
        return crate::rest::message(StatusCode::NOT_FOUND, "Invalid flow specified");
    };
    Json(json!({
        "type": "create_entry",
        "flow_id": flow_id,
        "handler": HANDLER,
        "title": user.name,
        "description": null,
        "description_placeholders": null,
        "result": code,
        "version": 1,
        "minor_version": 1,
        "context": {},
    }))
    .into_response()
}

/// "passkeys need …" → "Passkeys need ….", for the sign-in page.
fn sentence(m: &str) -> String {
    let mut c = m.chars();
    let s = c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default();
    if s.ends_with(['.', '!', '?']) { s } else { format!("{s}.") }
}

async fn passkey_start(State(state): State<AppState>, req: Request) -> Response {
    let Some((parts, body)) = read(req).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    if state.limiter.is_banned(client_ip(&parts)) {
        return banned();
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let client_id = v.get("client_id").and_then(Value::as_str).unwrap_or_default();
    if client_id.len() > 512 || origin(client_id).is_none() {
        return crate::rest::message(StatusCode::BAD_REQUEST, "Invalid client id");
    }
    match state.auth.passkey_sign_in_start_from(client_id, client_ip(&parts)) {
        Ok(options) => Json(json!({"options": options})).into_response(),
        Err(e) => crate::rest::message(StatusCode::BAD_REQUEST, sentence(&e.to_string())),
    }
}

async fn passkey_finish(State(state): State<AppState>, req: Request) -> Response {
    let Some((parts, body)) = read(req).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    let ip = client_ip(&parts);
    if state.limiter.is_banned(ip) {
        return banned();
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let client_id = v.get("client_id").and_then(Value::as_str).unwrap_or_default();
    let credential = v.get("credential").cloned().unwrap_or(Value::Null);
    match state.auth.passkey_sign_in_finish(client_id, &credential) {
        Ok(user) => {
            state.limiter.record_success(ip);
            tracing::info!(target: "runewatt::audit", %ip, user = %user.id, "signed in with a passkey");
            Json(json!({"result": state.logins.issue(client_id, &user.id)})).into_response()
        }
        Err(e) => {
            state.limiter.record_failure(ip);
            tracing::warn!(target: "runewatt::audit", %ip, "a passkey didn't sign in: {e}");
            crate::rest::message(StatusCode::BAD_REQUEST, e.to_string())
        }
    }
}

async fn token(State(state): State<AppState>, req: Request) -> Response {
    let Some((parts, body)) = read(req).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    let ip = client_ip(&parts);
    if state.limiter.is_banned(ip) {
        return banned();
    }
    let f = fields(content_type(&parts), &body);
    let get = |k: &str| f.get(k).map(String::as_str).filter(|v| !v.is_empty());
    if get("action") == Some("revoke") {
        return revoke_with(&state, get("token"));
    }
    match get("grant_type") {
        Some("authorization_code") => {
            let (Some(code), Some(client_id)) = (get("code"), get("client_id")) else {
                return oauth_error("invalid_request", "code and client_id are required");
            };
            let Some(user_id) = state.logins.take_code(code, client_id) else {
                state.limiter.record_failure(ip);
                return oauth_error("invalid_request", "Invalid code");
            };
            let ua = parts.headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
            let name = device_name(ua, client_id);
            let Ok((rec, refresh)) = state.auth.start_session(&user_id, client_id, &name) else {
                return oauth_error("access_denied", "User is not active");
            };
            match state.auth.refresh(&refresh, Some(client_id)) {
                Ok((access, expires_in)) => Json(json!({
                    "access_token": access,
                    "token_type": "Bearer",
                    "refresh_token": refresh,
                    "expires_in": expires_in,
                    "ha_auth_provider": "homeassistant",
                    "session_id": rec.id,
                }))
                .into_response(),
                Err(_) => oauth_error("access_denied", "User is not active"),
            }
        }
        Some("refresh_token") => {
            let Some(refresh) = get("refresh_token") else {
                return oauth_error("invalid_request", "refresh_token is required");
            };
            match state.auth.refresh(refresh, get("client_id")) {
                Ok((access, expires_in)) => {
                    state.limiter.record_success(ip);
                    Json(json!({"access_token": access, "token_type": "Bearer", "expires_in": expires_in}))
                        .into_response()
                }
                Err(crate::auth::RefreshError::WrongClient) => oauth_error("invalid_request", "Invalid client id"),
                Err(crate::auth::RefreshError::Invalid) => {
                    state.limiter.record_failure(ip);
                    oauth_error("invalid_grant", "Invalid refresh token")
                }
            }
        }
        _ => oauth_error("unsupported_grant_type", "grant_type must be authorization_code or refresh_token"),
    }
}

/// Signing out always answers 200, whether or not the token was a live session.
fn revoke_with(state: &AppState, token: Option<&str>) -> Response {
    if let Some(t) = token
        && let Err(e) = state.auth.end_session(t)
    {
        tracing::warn!("couldn't end a session: {e}");
    }
    StatusCode::OK.into_response()
}

async fn revoke(State(state): State<AppState>, req: Request) -> Response {
    let Some((parts, body)) = read(req).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    let f = fields(content_type(&parts), &body);
    revoke_with(&state, f.get("token").map(String::as_str))
}

pub fn routes() -> Vec<RouteSpec> {
    let tag = "auth";
    vec![
        RouteSpec::get("/auth/providers", "auth_providers", tag, Need::Public, "How people can sign in", || get(providers))
            .not_for_agents(),
        RouteSpec::post("/auth/login_flow", "auth_login_flow_start", tag, Need::Public, "Start signing in", || {
            post(start_flow)
        })
        .describe("Body: {client_id, redirect_uri, handler: [\"homeassistant\", null]}. Answers with the form to fill in.")
        .not_for_agents(),
        RouteSpec::post("/auth/login_flow/{flow_id}", "auth_login_flow_step", tag, Need::Public, "Sign in with a username and password", || {
            post(continue_flow)
        })
        .describe("Body: {client_id, username, password}. Answers with a code for /auth/token, or the form again with errors.base = invalid_auth.")
        .not_for_agents(),
        RouteSpec::post("/auth/passkey/start", "auth_passkey_start", tag, Need::Public, "Start signing in with a passkey", || {
            post(passkey_start)
        })
        .describe("Body: {client_id} (the page's own address, which the passkeys were made at). Answers {options} for the browser's navigator.credentials.get.")
        .not_for_agents(),
        RouteSpec::post("/auth/passkey/finish", "auth_passkey_finish", tag, Need::Public, "Sign in with a passkey", || {
            post(passkey_finish)
        })
        .describe("Body: {client_id, credential} (the PublicKeyCredential, in WebAuthn's JSON form). Answers {result}: a code for /auth/token.")
        .not_for_agents(),
        RouteSpec::post("/auth/token", "auth_token", tag, Need::Public, "Trade a code or refresh token for an access token", || {
            post(token)
        })
        .describe("Form fields: grant_type=authorization_code with code and client_id, or grant_type=refresh_token with refresh_token and client_id; action=revoke with token signs out.")
        .not_for_agents(),
        RouteSpec::post("/auth/revoke", "auth_revoke", tag, Need::Public, "Sign out (end the session of a refresh token)", || {
            post(revoke)
        })
        .not_for_agents(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn providers_report_unfinished_setup_without_exposing_owner_credentials() {
        use crate::auth::AuthStore;
        use std::sync::Arc;
        let auth = Arc::new(AuthStore::load(None).unwrap());
        let token = auth.ensure_owner().unwrap().unwrap();
        let state = AppState::new(runewatt_core::Runewatt::new_in_memory(), auth.clone());
        let response = providers(State(state.clone())).await;
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["runewatt_setup_required"], true);
        assert!(!String::from_utf8_lossy(&body).contains(&token));
        assert_eq!(v["providers"][0]["type"], "homeassistant");
        auth.add_credential(&auth.users()[0].id, "owner", "a long password").unwrap();
        let response = providers(State(state)).await;
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["runewatt_setup_required"], false);
    }

    #[test]
    fn codes_go_only_to_the_app_that_asked() {
        assert!(redirect_ok("http://runewatt.local:8123/", "http://runewatt.local:8123/?auth_callback=1"));
        assert!(redirect_ok("https://home.tail1234.ts.net/", "https://HOME.tail1234.ts.net/auth/callback"));
        assert!(!redirect_ok("https://home.example/", "https://evil.example/"));
        assert!(!redirect_ok("https://home.example/", "http://home.example/"), "the scheme counts");
        assert!(!redirect_ok("https://home.example/", "https://home.example:8443/"), "the port counts");
        assert!(!redirect_ok("https://home.example/", "https://home.example@evil.example/"));
        assert!(!redirect_ok("https://home.example/", "javascript:alert(1)"));
        assert!(!redirect_ok("ftp://home.example/", "ftp://home.example/"));
        assert!(redirect_ok("https://home-assistant.io/iOS", "homeassistant://auth-callback"));
        assert!(redirect_ok("https://home-assistant.io/android", "homeassistant://auth-callback"));
        assert!(!redirect_ok("https://home-assistant.io/android", "https://home-assistant.io/"));
        assert!(!redirect_ok("https://evil.example/", "homeassistant://auth-callback"));
    }

    #[test]
    fn form_fields() {
        let f = fields(
            Some("application/x-www-form-urlencoded"),
            b"grant_type=refresh_token&client_id=http%3A%2F%2Fa%2F&x=a+b%2",
        );
        assert_eq!(f["grant_type"], "refresh_token");
        assert_eq!(f["client_id"], "http://a/");
        assert_eq!(f["x"], "a b%2");
        let j = fields(Some("application/json"), br#"{"grant_type": "authorization_code", "n": 1}"#);
        assert_eq!(j["grant_type"], "authorization_code");
        assert!(!j.contains_key("n"));
    }

    #[test]
    fn device_names() {
        let ff = "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0";
        assert_eq!(device_name(Some(ff), "http://a/"), "Firefox on Linux");
        let safari = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
        assert_eq!(device_name(Some(safari), "http://a/"), "Safari on iPhone");
        let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Edg/131.0";
        assert_eq!(device_name(Some(edge), "http://a/"), "Edge on Windows");
        assert_eq!(device_name(None, "https://home-assistant.io/android"), "Home Assistant app (Android)");
    }
}
