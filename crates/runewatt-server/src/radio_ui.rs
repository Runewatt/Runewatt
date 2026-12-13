//! The radio programs' own web pages, through Runewatt: Zigbee2MQTT's and Z-Wave JS UI's.
//!
//! Each listens on `127.0.0.1` only. An admin bootstraps a browser session over HTTPS with
//! `POST /api/radios/<radio>/session`. The resulting URL alone grants no access: requests
//! require a Secure HttpOnly cookie and a still-valid admin token. Sandboxed API requests
//! additionally carry a per-page proof, preventing CSRF from other null-origin sandboxes.
//! WebSockets recheck access on every message and at least once per second while idle.
//! Grants expire with the originating sign-in, on logout, and at most after eight hours.
//!
//! A page is that program's code, showing what radios and MQTT clients say, at Runewatt's
//! address. So it runs sandboxed (the `sandbox` in [`CSP`]), in an origin of its own: it can't
//! read Runewatt's storage, where the sign-in is kept, or reach Runewatt's other tabs. It gets a
//! stand-in for the storage it can't have ([`SHIM`]), and its own requests are answered for that
//! origin (`Origin: null`, runewatt-api's `sandboxed_cors`). Cookies it's sent are dropped (v0.4
//! review).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::ws::{Message as Ax, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::MethodFilter;
use futures::{SinkExt, StreamExt};
use parking_lot::Mutex;
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use tokio_tungstenite::tungstenite::Message as Tg;

use crate::zigbee::Zigbee;
use crate::zwave::Zwave;

/// Where the links start: `/api/radios/<radio>/ui/<ticket>/`.
const BASE: &str = "/api/radios/{radio}/ui";
/// How long a link works after it was last used.
const TICKET_LIFE: Duration = Duration::from_secs(3600);
/// How long a link works at most, however often it's used: a link that leaked (it's in the
/// address, so in history and proxy logs) doesn't work for ever (v0.4 review).
const TICKET_MAX: Duration = Duration::from_secs(8 * 3600);
/// Links handed out and still working, at most, per program.
const MAX_TICKETS: usize = 32;

/// Their pages need inline scripts and styles of their own; nothing outside this address. And
/// they run sandboxed, in an origin of their own: no `allow-same-origin`.
const CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; frame-ancestors 'self'; \
form-action 'self'; sandbox allow-scripts allow-forms allow-popups allow-downloads allow-modals";

/// Put first in each page: storage that lasts while the page is open, where the sandbox has none.
const SHIM: &str = include_str!("radio_ui_shim.js");
/// The most of a page that's read to put [`SHIM`] in; bigger ones pass as they are.
const MAX_PAGE: usize = 8 * 1024 * 1024;

/// Links to one program's page: where it listens while it runs, and the tickets handed out.
#[derive(Default)]
pub struct Pages {
    port: Mutex<Option<u16>>,
    /// Each working link: until when, and the latest that can be moved to.
    tickets: Mutex<HashMap<String, (Instant, Instant)>>,
}

impl Pages {
    /// The program runs, with its page at `port`.
    pub fn open(&self, port: u16) {
        *self.port.lock() = Some(port);
    }

    /// The program stopped: its links stop working.
    pub fn close(&self) {
        *self.port.lock() = None;
        self.tickets.lock().clear();
    }

    /// A new link, `/api/radios/<radio>/ui/<ticket>/`, while the program runs.
    pub fn link(&self, radio: &str) -> Option<String> {
        self.port.lock().as_ref()?;
        let mut b = [0u8; 24];
        {
            use rand::RngCore;
            rand::rngs::OsRng.fill_bytes(&mut b);
        }
        let ticket = hex::encode(b);
        let now = Instant::now();
        let mut t = self.tickets.lock();
        t.retain(|_, (until, _)| *until > now);
        if t.len() >= MAX_TICKETS
            && let Some(oldest) = t.iter().min_by_key(|(_, (until, _))| *until).map(|(k, _)| k.clone())
        {
            t.remove(&oldest);
        }
        t.insert(ticket.clone(), (now + TICKET_LIFE, now + TICKET_MAX));
        Some(format!("/api/radios/{radio}/ui/{ticket}/"))
    }

    /// The page's port, if `ticket` is a working link to it. Using it keeps it working for
    /// another [`TICKET_LIFE`], up to [`TICKET_MAX`] after it was made.
    pub fn port_for(&self, ticket: &str) -> Option<u16> {
        let port = (*self.port.lock())?;
        let now = Instant::now();
        let mut t = self.tickets.lock();
        // Compared in full each time, so how long it takes says nothing about the ticket.
        let mut found = false;
        for (k, (until, latest)) in t.iter_mut() {
            let this = same(k.as_bytes(), ticket.as_bytes()) && *until > now;
            if this {
                *until = (now + TICKET_LIFE).min(*latest);
            }
            found |= this;
        }
        found.then_some(port)
    }
}

/// Equal, looking at every byte whatever the answer.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// The page's port for a radio's ticket.
type Finder = Arc<dyn Fn(&str, &str) -> Option<u16> + Send + Sync>;

fn gone() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "This link doesn't work any more: it stops an hour after it was last used, and when the radio's program \
         stops. Open it again from Settings › Radios.",
    )
        .into_response()
}

/// Headers that belong to one connection, not to what's asked or answered.
fn hop(h: &HeaderName) -> bool {
    matches!(
        h.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

/// What's passed on from the browser: not where it was going, nor Runewatt's own credentials.
/// Nor `accept-encoding`: pages come back as they are, for [`SHIM`] to go in.
fn passed_on(h: &HeaderName) -> bool {
    !hop(h)
        && !matches!(
            h.as_str(),
            "host" | "authorization" | "cookie" | "origin" | "referer" | "forwarded" | "accept-encoding"
        )
        && !h.as_str().starts_with("x-forwarded-")
}

/// What's passed back from the program: not cookies (a sandboxed page has none to keep), nor its
/// own word on who may read the answer (runewatt-api's `sandboxed_cors` says).
fn passed_back(h: &HeaderName) -> bool {
    !hop(h) && h != header::SET_COOKIE && !h.as_str().starts_with("access-control-")
}

/// `page` with [`SHIM`] put first in its `<head>` (or first, where it has none).
fn with_shim(page: &[u8]) -> Vec<u8> {
    let tag = format!("<script>{SHIM}</script>");
    let lower = page.to_ascii_lowercase();
    let at = lower
        .windows(5)
        .position(|w| w == b"<head")
        .and_then(|i| lower[i..].iter().position(|&c| c == b'>').map(|j| i + j + 1))
        .unwrap_or(0);
    let mut out = Vec::with_capacity(page.len() + tag.len());
    out.extend_from_slice(&page[..at]);
    out.extend_from_slice(tag.as_bytes());
    out.extend_from_slice(&page[at..]);
    out
}

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default()
    })
}

/// A `Location` from the program, as the browser should see it under `base`.
fn relocate(loc: &str, port: u16, base: &str) -> String {
    let local = format!("http://127.0.0.1:{port}");
    let path = loc.strip_prefix(&local).unwrap_or(loc);
    if path.starts_with('/') && !path.starts_with("//") { format!("{base}{path}") } else { path.to_owned() }
}

/// The path and query to ask Z-Wave JS UI for.
fn upstream_path(rest: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!("/{rest}?{q}"),
        None => format!("/{rest}"),
    }
}

/// The whole body of `answer`, read as it comes; `None` once it passes `max` bytes.
async fn capped(mut answer: reqwest::Response, max: usize) -> reqwest::Result<Option<Vec<u8>>> {
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await? {
        if body.len() + chunk.len() > max {
            return Ok(None);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

#[cfg(test)]
async fn proxy(find: Finder, params: HashMap<String, String>, req: Request) -> Response {
    proxy_bound(find, params, req, None).await
}

async fn proxy_bound(find: Finder, params: HashMap<String, String>, req: Request, csrf: Option<String>) -> Response {
    let radio = params.get("radio").map(String::as_str).unwrap_or_default();
    let ticket = params.get("ticket").map(String::as_str).unwrap_or_default();
    let Some(port) = find(radio, ticket) else { return gone() };
    let base = format!("/api/radios/{radio}/ui/{ticket}");
    let rest = params.get("rest").map(String::as_str).unwrap_or_default();
    let path = upstream_path(rest, req.uri().query());
    let wants_ws = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    if wants_ws {
        let (mut parts, _) = req.into_parts();
        return match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
            Ok(ws) => {
                let ws = if let Some(csrf) = &csrf { ws.protocols([format!("runewatt-radio.{csrf}")]) } else { ws };
                let url = format!("ws://127.0.0.1:{port}{path}");
                let radio = radio.to_owned();
                let ticket = ticket.to_owned();
                ws.on_upgrade(move |socket| bridge(socket, url, Arc::new(move || find(&radio, &ticket).is_some())))
                    .into_response()
            }
            Err(e) => e.into_response(),
        };
    }
    let (parts, body) = req.into_parts();
    let mut out = client().request(parts.method.clone(), format!("http://127.0.0.1:{port}{path}"));
    for (k, v) in &parts.headers {
        if passed_on(k) {
            out = out.header(k, v);
        }
    }
    if parts.method != Method::GET && parts.method != Method::HEAD {
        out = out.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    let answer = match out.send().await {
        Ok(a) => a,
        Err(e) => {
            tracing::debug!("{radio}'s page didn't answer: {e}");
            return (StatusCode::BAD_GATEWAY, "It didn't answer. It may be starting; try again in a moment.")
                .into_response();
        }
    };
    let mut headers = HeaderMap::new();
    for (k, v) in answer.headers() {
        if !passed_back(k) {
            continue;
        }
        if k == header::LOCATION
            && let Some(moved) = v.to_str().ok().map(|l| relocate(l, port, &base))
            && let Ok(v) = HeaderValue::from_str(&moved)
        {
            headers.insert(header::LOCATION, v);
            continue;
        }
        headers.append(k, v.clone());
    }
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    // Links out of the page don't carry the ticket with them.
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    let status = answer.status();
    let page = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.trim_start().to_ascii_lowercase().starts_with("text/html"))
        && !headers.contains_key(header::CONTENT_ENCODING)
        && answer.content_length().is_none_or(|n| n <= MAX_PAGE as u64);
    let body = if page {
        match capped(answer, MAX_PAGE).await {
            Ok(Some(b)) => {
                headers.remove(header::CONTENT_LENGTH);
                if let Some(csrf) = &csrf {
                    // Module scripts need credentialed loads from the opaque sandbox origin.
                    let html = String::from_utf8_lossy(&b)
                        .replace("<script ", "<script crossorigin=\"use-credentials\" ")
                        .replace("<link ", "<link crossorigin=\"use-credentials\" ");
                    let html = with_shim(html.as_bytes());
                    Body::from(
                        String::from_utf8_lossy(&html)
                            .replace("/*RADIO_CSRF*/null", &serde_json::to_string(csrf).unwrap()),
                    )
                } else {
                    Body::from(with_shim(&b))
                }
            }
            Ok(None) => {
                tracing::debug!("{radio}'s page is over {MAX_PAGE} bytes");
                return (StatusCode::BAD_GATEWAY, "That page is too large to show.").into_response();
            }
            Err(e) => {
                tracing::debug!("{radio}'s page broke off: {e}");
                return (StatusCode::BAD_GATEWAY, "It broke off. Try again in a moment.").into_response();
            }
        }
    } else {
        let stream = Box::pin(answer.bytes_stream());
        let radio = radio.to_owned();
        let ticket = ticket.to_owned();
        Body::from_stream(futures::stream::unfold(
            (stream, find.clone(), radio, ticket),
            |(mut stream, find, radio, ticket)| async move {
                let mut timer = tokio::time::interval(Duration::from_secs(1));
                loop {
                    find(&radio, &ticket)?;
                    tokio::select! {
                        item = stream.next() => {
                            find(&radio, &ticket)?;
                            return item.map(|item| (item, (stream, find, radio, ticket)));
                        }
                        _ = timer.tick() => {}
                    }
                }
            },
        ))
    };
    let mut r = Response::new(body);
    *r.status_mut() = status;
    *r.headers_mut() = headers;
    r
}

/// Messages both ways until either side closes.
async fn bridge(browser: WebSocket, url: String, valid: Arc<dyn Fn() -> bool + Send + Sync>) {
    let Ok((upstream, _)) = tokio_tungstenite::connect_async(&url).await else {
        tracing::debug!("couldn't open the page's websocket at {url}");
        return;
    };
    let (mut b_tx, mut b_rx) = browser.split();
    let (mut u_tx, mut u_rx) = upstream.split();
    let to_upstream = async {
        while let Some(Ok(m)) = b_rx.next().await {
            if !valid() {
                break;
            }
            let m = match m {
                Ax::Text(t) => Tg::text(t.as_str()),
                Ax::Binary(b) => Tg::binary(b),
                Ax::Ping(b) => Tg::Ping(b),
                Ax::Pong(b) => Tg::Pong(b),
                Ax::Close(_) => break,
            };
            if u_tx.send(m).await.is_err() {
                break;
            }
        }
        let _ = u_tx.close().await;
    };
    let to_browser = async {
        while let Some(Ok(m)) = u_rx.next().await {
            if !valid() {
                break;
            }
            let m = match m {
                Tg::Text(t) => Ax::Text(t.as_str().into()),
                Tg::Binary(b) => Ax::Binary(b),
                Tg::Ping(b) => Ax::Ping(b),
                Tg::Pong(b) => Ax::Pong(b),
                Tg::Close(_) => break,
                Tg::Frame(_) => continue,
            };
            if b_tx.send(m).await.is_err() {
                break;
            }
        }
        let _ = b_tx.close().await;
    };
    tokio::select! {
        () = to_upstream => {}
        () = to_browser => {}
        () = async {
            let mut timer = tokio::time::interval(Duration::from_secs(1));
            loop {
                timer.tick().await;
                if !valid() { break; }
            }
        } => {}
    }
}

pub fn routes(zigbee: Arc<Zigbee>, zwave: Arc<Zwave>) -> Vec<RouteSpec> {
    use crate::radio_ui_access::Access;
    use runewatt_api::{AppState, Authed};
    let access = Arc::new(Access::default());
    let begin_z = zigbee.clone();
    let begin_w = zwave.clone();
    let find: Finder = Arc::new(move |radio, ticket| match radio {
        "zigbee" => zigbee.pages.port_for(ticket),
        "zwave" => zwave.pages.port_for(ticket),
        _ => None,
    });
    let mut v = Vec::new();
    let begin_access = access.clone();
    let begin_find = find.clone();
    // The bearer-authenticated bootstrap sets a browser-only cookie. A URL is never enough.
    // Use each radio's existing bounded ticket allocator, but never expose a grant in a URL.
    v.push(
        RouteSpec::new(
            Method::POST,
            "/api/radios/{radio}/session",
            "radio_ui_session",
            "radios",
            Need::Admin,
            "Open a browser-bound radio UI session",
            move || {
                let access = begin_access.clone();
                let find = begin_find.clone();
                let z = begin_z.clone();
                let w = begin_w.clone();
                axum::routing::post(move |State(s): State<AppState>, Authed(p): Authed, Path(radio): Path<String>| {
                    let access = access.clone();
                    let find = find.clone();
                    let z = z.clone();
                    let w = w.clone();
                    async move {
                        if !s.auth.principal_by_token_id(&p.token_id).is_some_and(|p| p.is_admin()) {
                            return StatusCode::FORBIDDEN.into_response();
                        }
                        let link = match radio.as_str() {
                            "zigbee" => z.ui_link(),
                            "zwave" => w.ui_link(),
                            _ => return StatusCode::NOT_FOUND.into_response(),
                        };
                        let Ok(path) = link else {
                            return (StatusCode::CONFLICT, "The radio program is not running").into_response();
                        };
                        let ticket = path.trim_end_matches('/').rsplit('/').next().unwrap();
                        if find(&radio, ticket).is_none() {
                            return gone();
                        }
                        let cookie = access.issue(ticket, &radio, &p.token_id);
                        (
                            [(header::SET_COOKIE, cookie), (header::CACHE_CONTROL, "no-store".into())],
                            axum::Json(serde_json::json!({"path":path})),
                        )
                            .into_response()
                    }
                })
            },
        )
        .not_for_agents(),
    );
    let logout_access = access.clone();
    v.push(
        RouteSpec::new(
            Method::POST,
            "/api/radios/session/logout",
            "radio_ui_logout",
            "radios",
            Need::Authenticated,
            "Close radio UI sessions opened by this sign-in",
            move || {
                let access = logout_access.clone();
                axum::routing::post(move |Authed(p): Authed| {
                    let access = access.clone();
                    async move {
                        access.revoke(&p.token_id);
                        StatusCode::NO_CONTENT
                    }
                })
            },
        )
        .not_for_agents(),
    );
    // Without the slash, relative paths in the page would miss the ticket.
    v.push(
        RouteSpec::get(
            &format!("{BASE}/{{ticket}}"),
            "radio_ui_root",
            "radios",
            Need::Public,
            "A radio program's page (moves to the same path with a slash)",
            || {
                axum::routing::get(|Path((radio, t)): Path<(String, String)>| async move {
                    (StatusCode::FOUND, [(header::LOCATION, format!("/api/radios/{radio}/ui/{t}/"))]).into_response()
                })
            },
        )
        .path_param("radio", "zigbee or zwave")
        .hidden()
        .not_for_agents(),
    );
    let methods = [Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE];
    for path in [format!("{BASE}/{{ticket}}/"), format!("{BASE}/{{ticket}}/{{*rest}}")] {
        for m in &methods {
            let find = find.clone();
            let access = access.clone();
            let filter = MethodFilter::try_from(m.clone()).expect("a plain method");
            let op =
                format!("radio_ui_{}{}", m.as_str().to_lowercase(), if path.ends_with('/') { "_root" } else { "" });
            v.push(
                RouteSpec::new(
                    m.clone(),
                    &path,
                    &op,
                    "radios",
                    Need::Public,
                    "A radio program's page; requires a browser cookie, request proof and a live admin session",
                    move || {
                        let find = find.clone();
                        let access = access.clone();
                        axum::routing::on(
                            filter,
                            move |State(s): State<AppState>, Path(p): Path<HashMap<String, String>>, req: Request| {
                                let find = find.clone();
                                let access = access.clone();
                                authorized_proxy(access, find, s.auth, p, req)
                            },
                        )
                    },
                )
                .path_param("radio", "zigbee or zwave")
                .hidden()
                .not_for_agents(),
            );
        }
    }
    v
}

async fn authorized_proxy(
    access: Arc<crate::radio_ui_access::Access>,
    find: Finder,
    auth: Arc<runewatt_api::auth::AuthStore>,
    p: HashMap<String, String>,
    req: Request,
) -> Response {
    let cookie = crate::radio_ui_access::cookie(req.headers());
    let radio = p.get("radio").map(String::as_str).unwrap_or_default();
    let ticket = p.get("ticket").map(String::as_str).unwrap_or_default();
    let Some(grant) = access.check(&auth, radio, ticket, &cookie) else {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            "Sign in as an admin and reopen this page from Settings > Radios.",
        )
            .into_response();
    };
    if !crate::radio_ui_access::permitted(req.method(), req.headers(), req.uri().path(), &grant.csrf, grant.cookie) {
        return if grant.cookie {
            StatusCode::FORBIDDEN.into_response()
        } else {
            (
                StatusCode::UNAUTHORIZED,
                [(header::CACHE_CONTROL, "no-store")],
                "Sign in as an admin and reopen this page from Settings > Radios.",
            )
                .into_response()
        };
    }
    // Only what has the cookie or the proof is answered with the proof: a static file asked
    // for with neither gets a page without it, should the program answer with one.
    let shown = grant.cookie || crate::radio_ui_access::proved(req.headers(), &grant.csrf);
    let bound: Finder = Arc::new(move |radio, ticket| {
        access.check(&auth, radio, ticket, &cookie)?;
        find(radio, ticket)
    });
    proxy_bound(bound, p, req, shown.then_some(grant.csrf)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_stay_under_the_ticket() {
        let base = "/api/radios/zwave/ui/abc";
        assert_eq!(relocate("/settings", 5000, base), "/api/radios/zwave/ui/abc/settings");
        assert_eq!(relocate("http://127.0.0.1:5000/x?y=1", 5000, base), "/api/radios/zwave/ui/abc/x?y=1");
        assert_eq!(relocate("settings", 5000, base), "settings");
        assert_eq!(relocate("https://example.com/", 5000, base), "https://example.com/");
        assert_eq!(relocate("//example.com/", 5000, base), "//example.com/");
    }

    #[test]
    fn links_work_only_while_the_program_runs() {
        let pages = Pages::default();
        assert_eq!(pages.link("zwave"), None);
        pages.open(4567);
        let link = pages.link("zwave").unwrap();
        let ticket = link.trim_start_matches("/api/radios/zwave/ui/").trim_end_matches('/');
        assert_eq!(ticket.len(), 48);
        assert_eq!(pages.port_for(ticket), Some(4567));
        assert_eq!(pages.port_for(&ticket[1..]), None);
        assert_eq!(pages.port_for(""), None);
        for _ in 0..MAX_TICKETS + 3 {
            pages.link("zwave").unwrap();
        }
        assert_eq!(pages.tickets.lock().len(), MAX_TICKETS);
        pages.close();
        assert_eq!(pages.port_for(ticket), None);
        assert!(same(b"abc", b"abc") && !same(b"abc", b"abd") && !same(b"abc", b"ab"));
    }

    #[test]
    fn a_link_in_use_keeps_working() {
        let pages = Pages::default();
        pages.open(4567);
        let link = pages.link("zwave").unwrap();
        let ticket = link.trim_start_matches("/api/radios/zwave/ui/").trim_end_matches('/');
        // Nearly run out, then used: good for another hour.
        let soon = Instant::now() + Duration::from_secs(5);
        pages.tickets.lock().get_mut(ticket).unwrap().0 = soon;
        assert_eq!(pages.port_for(ticket), Some(4567));
        assert!(pages.tickets.lock()[ticket].0 > soon + Duration::from_secs(3000));
        // Near its eight hours, use moves it only that far.
        let end = Instant::now() + Duration::from_secs(60);
        pages.tickets.lock().get_mut(ticket).unwrap().1 = end;
        assert_eq!(pages.port_for(ticket), Some(4567));
        assert_eq!(pages.tickets.lock()[ticket].0, end);
        // Run out, it stays out.
        pages.tickets.lock().get_mut(ticket).unwrap().0 = Instant::now();
        assert_eq!(pages.port_for(ticket), None);
    }

    #[test]
    fn the_shim_goes_first_in_the_head() {
        let tag = format!("<script>{SHIM}</script>");
        let page = with_shim(b"<!doctype html><HTML><Head lang=\"x\"><script src=app.js></script></head></html>");
        assert_eq!(
            String::from_utf8(page).unwrap(),
            format!("<!doctype html><HTML><Head lang=\"x\">{tag}<script src=app.js></script></head></html>")
        );
        assert_eq!(String::from_utf8(with_shim(b"<p>hi</p>")).unwrap(), format!("{tag}<p>hi</p>"));
        assert!(CSP.contains("; sandbox allow-scripts") && !CSP.contains("allow-same-origin"));
        assert!(!SHIM.contains("</script"));
    }

    #[test]
    fn passes_on_only_what_it_should() {
        for h in ["accept", "content-type", "content-length", "sec-websocket-key"] {
            assert!(passed_on(&HeaderName::from_static(h)), "{h}");
        }
        for h in
            ["host", "authorization", "cookie", "connection", "x-forwarded-for", "origin", "upgrade", "accept-encoding"]
        {
            assert!(!passed_on(&HeaderName::from_static(h)), "{h}");
        }
        for h in ["content-type", "etag", "cache-control", "location"] {
            assert!(passed_back(&HeaderName::from_static(h)), "{h}");
        }
        for h in ["set-cookie", "access-control-allow-origin", "access-control-allow-credentials", "transfer-encoding"]
        {
            assert!(!passed_back(&HeaderName::from_static(h)), "{h}");
        }
        assert_eq!(upstream_path("", None), "/");
        assert_eq!(upstream_path("socket.io/", Some("EIO=4&transport=polling")), "/socket.io/?EIO=4&transport=polling");
    }

    async fn serve(app: axum::Router) -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        port
    }

    #[tokio::test]
    async fn passes_pages_and_websockets_through() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        // Z-Wave JS UI, as far as this is concerned.
        let upstream = axum::Router::new()
            .route(
                "/hello",
                axum::routing::get(|h: HeaderMap, q: axum::extract::RawQuery| async move {
                    let leaked = h.contains_key(header::AUTHORIZATION) || h.contains_key(header::COOKIE);
                    (
                        [("x-up", "1")],
                        format!("hi {} {}", q.0.unwrap_or_default(), if leaked { "leaked" } else { "clean" }),
                    )
                }),
            )
            .route("/move", axum::routing::get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/hello")]) }))
            .route(
                "/",
                axum::routing::get(|h: HeaderMap| async move {
                    let packed = h.contains_key(header::ACCEPT_ENCODING);
                    (
                        [
                            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                            (header::SET_COOKIE, "session=x; Path=/"),
                            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                        ],
                        format!("<html><head><title>{}</title></head></html>", if packed { "packed" } else { "plain" }),
                    )
                }),
            )
            .route(
                "/echo",
                axum::routing::post(|b: Body| async move {
                    let mut n = 0;
                    let mut s = b.into_data_stream();
                    while let Some(Ok(c)) = s.next().await {
                        n += c.len();
                    }
                    n.to_string()
                }),
            )
            .route(
                "/ws",
                axum::routing::get(|ws: WebSocketUpgrade| async move {
                    ws.on_upgrade(|mut s| async move {
                        while let Some(Ok(m)) = s.next().await {
                            if let Ax::Text(t) = m {
                                let _ = s.send(Ax::Text(format!("echo {}", t.as_str()).into())).await;
                            }
                        }
                    })
                }),
            );
        let up = serve(upstream).await;
        let pages = Arc::new(Pages::default());
        let find: Finder = {
            let pages = pages.clone();
            Arc::new(move |radio, ticket| if radio == "zwave" { pages.port_for(ticket) } else { None })
        };
        let mut front = axum::Router::new();
        for path in [format!("{BASE}/{{ticket}}/"), format!("{BASE}/{{ticket}}/{{*rest}}")] {
            let find = find.clone();
            front = front.route(
                &path,
                axum::routing::any(move |Path(p): Path<HashMap<String, String>>, req: Request| {
                    proxy(find.clone(), p, req)
                }),
            );
        }
        let port = serve(front).await;
        let c = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().build().unwrap();
        let at = |t: &str, rest: &str| format!("http://127.0.0.1:{port}/api/radios/zwave/ui/{t}/{rest}");

        // No link yet: nothing gets through.
        let r = c.get(at("nope", "hello")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);

        pages.open(up);
        let link = pages.link("zwave").unwrap();
        let t = link.trim_start_matches("/api/radios/zwave/ui/").trim_matches('/').to_owned();
        // Another radio's address with this ticket gets nothing.
        let r = c.get(format!("http://127.0.0.1:{port}/api/radios/zigbee/ui/{t}/hello")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        let r = c
            .get(at(&t, "hello?a=1"))
            .header(header::AUTHORIZATION, "Bearer runewatt-token")
            .header(header::COOKIE, "x=1")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()["x-up"], "1");
        assert_eq!(r.headers()[header::REFERRER_POLICY], "no-referrer");
        assert!(r.headers().contains_key(header::CONTENT_SECURITY_POLICY));
        assert_eq!(r.text().await.unwrap(), "hi a=1 clean");

        // The page itself: sandboxed, with the shim first, and without the program's cookie.
        let r = c.get(at(&t, "")).header(header::ACCEPT_ENCODING, "gzip").send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[header::CONTENT_SECURITY_POLICY], CSP);
        assert!(!r.headers().contains_key(header::SET_COOKIE));
        assert!(!r.headers().contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
        assert_eq!(
            r.text().await.unwrap(),
            format!("<html><head><script>{SHIM}</script><title>plain</title></head></html>")
        );

        let r = c.get(at(&t, "move")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::FOUND);
        assert_eq!(r.headers()[header::LOCATION], format!("/api/radios/zwave/ui/{t}/hello"));

        let body = vec![7u8; 3 * 1024 * 1024];
        let r = c.post(at(&t, "echo")).body(body.clone()).send().await.unwrap();
        assert_eq!(r.text().await.unwrap(), body.len().to_string());

        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/api/radios/zwave/ui/{t}/ws"))
            .await
            .unwrap();
        ws.send(Tg::text("ping")).await.unwrap();
        let m = ws.next().await.unwrap().unwrap();
        assert_eq!(m.into_text().unwrap().as_str(), "echo ping");

        // Turned off: the link stops working.
        pages.close();
        let closed = tokio::time::timeout(Duration::from_secs(2), ws.next()).await.expect("idle socket must close");
        assert!(!matches!(closed, Some(Ok(Tg::Text(_)))));
        let r = c.get(at(&t, "hello")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
    }

    /// For CI's radio-pages workflow: Zigbee2MQTT's and Z-Wave JS UI's real pages, through this
    /// proxy, at `127.0.0.1:18080`, until it's stopped. `RADIO_PAGES_ZIGBEE` and
    /// `RADIO_PAGES_ZWAVE` are their ports; the links go to the file `RADIO_PAGES_LINKS`.
    #[tokio::test]
    #[ignore = "run by .github/workflows/radio-pages.yml"]
    async fn serve_for_the_browser_check() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let port = |k: &str| std::env::var(k).expect(k).parse::<u16>().expect(k);
        let (zigbee, zwave) = (Arc::new(Pages::default()), Arc::new(Pages::default()));
        zigbee.open(port("RADIO_PAGES_ZIGBEE"));
        zwave.open(port("RADIO_PAGES_ZWAVE"));
        let links = format!("zigbee {}\nzwave {}\n", zigbee.link("zigbee").unwrap(), zwave.link("zwave").unwrap());
        let auth = Arc::new(runewatt_api::auth::AuthStore::load(None).unwrap());
        let user = auth.create_user("browser-test", true).unwrap();
        let (token, _) = auth.create_token(&user.id, "browser-test").unwrap();
        let access = Arc::new(crate::radio_ui_access::Access::default());
        let mut cookies = serde_json::Map::new();
        for line in links.lines() {
            let (radio, path) = line.split_once(' ').unwrap();
            let ticket = path.trim_end_matches('/').rsplit('/').next().unwrap();
            let cookie = access.issue(ticket, radio, &token.id);
            cookies.insert(radio.into(), serde_json::json!(cookie));
        }
        std::fs::write(
            format!("{}.cookies.json", std::env::var("RADIO_PAGES_LINKS").unwrap()),
            serde_json::to_vec(&cookies).unwrap(),
        )
        .unwrap();
        let find: Finder = Arc::new(move |radio, ticket| match radio {
            "zigbee" => zigbee.port_for(ticket),
            "zwave" => zwave.port_for(ticket),
            _ => None,
        });
        let mut app = axum::Router::new();
        for path in [format!("{BASE}/{{ticket}}/"), format!("{BASE}/{{ticket}}/{{*rest}}")] {
            let find = find.clone();
            let access = access.clone();
            let auth = auth.clone();
            app = app.route(
                &path,
                axum::routing::any(move |Path(p): Path<HashMap<String, String>>, req: Request| {
                    authorized_proxy(access.clone(), find.clone(), auth.clone(), p, req)
                }),
            );
        }
        let app = app.layer(axum::middleware::from_fn(runewatt_api::sandboxed_cors));
        let l = tokio::net::TcpListener::bind("127.0.0.1:18080").await.unwrap();
        std::fs::write(std::env::var("RADIO_PAGES_LINKS").unwrap(), links).unwrap();
        axum::serve(l, app).await.unwrap();
    }

    #[test]
    fn declares_every_method_it_answers() {
        let broker = crate::mqtt_broker::Broker::new(crate::mqtt_broker::MqttOptions {
            password: "a-long-password".into(),
            ..crate::mqtt_broker::MqttOptions::default()
        });
        let d = tempfile::tempdir().unwrap();
        let mqtt = crate::mqtt_broker::MqttOptions::default();
        let r = routes(Zigbee::new(d.path(), broker.clone()), Zwave::new(d.path(), broker, mqtt));
        assert_eq!(r.len(), 13);
        assert!(r.iter().filter(|s| s.need == Need::Public).all(|s| s.hidden));
        assert_eq!(r.iter().find(|s| s.operation_id == "radio_ui_session").unwrap().need, Need::Admin);
        let ops: std::collections::HashSet<_> = r.iter().map(|s| s.operation_id.clone()).collect();
        assert_eq!(ops.len(), r.len());
    }
}
