//! Home Assistant–compatible HTTP API for Runewatt.
//!
//! * REST under `/api/...` (see [`rest`]).
//! * WebSocket at `/api/websocket` speaking HA's protocol (see [`ws`]).
//! * Optional static web UI with SPA fallback.
//!
//! Secure by default: every endpoint except `GET /api/websocket` (which authenticates in-band,
//! exactly like HA) requires a bearer token; repeated failures ban the client IP for a while;
//! CORS is closed except to the home's own addresses and origins explicitly allowed; bodies are size-limited; responses carry
//! hardening headers.

pub mod activity;
pub mod agent_guard;
pub mod audit;
pub mod auth;
pub mod calendar;
pub mod card;
pub mod event_filter;
pub mod ext;
pub mod login;
pub mod mcp;
pub mod openapi;
pub mod proxy;
pub mod push;
pub mod rest;
pub mod routes;
pub mod scope;
pub mod serve;
pub mod tokens;
pub mod users;
pub mod ws;

use auth::{AuthStore, LoginLimiter, Principal};
use axum::Router;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use routes::RouteSpec;
use runewatt_core::Runewatt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

/// Shared state for all handlers.
#[derive(Clone)]
pub struct AppState {
    pub runewatt: Runewatt,
    pub auth: Arc<AuthStore>,
    pub limiter: Arc<LoginLimiter>,
    /// Extra WebSocket commands (Runewatt's `runewatt/*` namespace, recorder, ...).
    pub extensions: Vec<Arc<dyn ext::WsExtension>>,
    /// Every REST route (built-in + extra), as declared. Set by [`router_with`].
    pub routes: Arc<Vec<RouteSpec>>,
    /// Every WebSocket command, as declared. Set by [`router_with`].
    pub ws_commands: Arc<ws::CommandTable>,
    /// MCP sessions.
    pub mcp: Arc<mcp::Sessions>,
    /// Who changed what (see [`activity`]).
    pub activity: Arc<activity::ActivityLog>,
    /// Sign-ins in progress (see [`login`]).
    pub logins: Arc<login::Logins>,
}

impl AppState {
    pub fn new(runewatt: Runewatt, auth: Arc<AuthStore>) -> Self {
        let runewatt_bus = runewatt.bus.clone();
        Self {
            runewatt,
            auth,
            limiter: Arc::new(LoginLimiter::default()),
            extensions: Vec::new(),
            routes: Arc::new(Vec::new()),
            ws_commands: Arc::new(ws::CommandTable::default()),
            mcp: Arc::new(mcp::Sessions::default()),
            activity: Self::start_activity(&runewatt_bus),
            logins: Arc::default(),
        }
    }

    /// The activity log, following the bus when there is a runtime to follow it on.
    fn start_activity(bus: &runewatt_core::EventBus) -> Arc<activity::ActivityLog> {
        let log = Arc::new(activity::ActivityLog::default());
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                rt.spawn(activity::ActivityLog::follow(Arc::downgrade(&log), bus.subscribe(None)));
            }
            Err(_) => tracing::warn!("no tokio runtime: the activity log won't record anything"),
        }
        log
    }

    /// Register a WebSocket command extension.
    pub fn with_extension(mut self, ext: Arc<dyn ext::WsExtension>) -> Self {
        self.extensions.push(ext);
        self
    }
}

/// HTTP layer options.
#[derive(Debug, Clone)]
pub struct ApiOptions {
    /// Origins allowed to make cross-origin requests. Empty = same-origin only.
    pub cors_origins: Vec<String>,
    /// Directory with a built SPA (`index.html` + assets) to serve at `/`.
    pub web_dir: Option<PathBuf>,
    /// Maximum request body size.
    pub max_body_bytes: usize,
    /// Maximum WebSocket message size.
    pub max_ws_message_bytes: usize,
    /// How often an idle WebSocket is pinged; three of these with nothing heard close it.
    pub ws_heartbeat: Duration,
}

impl Default for ApiOptions {
    fn default() -> Self {
        Self {
            cors_origins: vec![],
            web_dir: None,
            max_body_bytes: 1024 * 1024,
            max_ws_message_bytes: 4 * 1024 * 1024,
            ws_heartbeat: Duration::from_secs(30),
        }
    }
}

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; media-src 'self' blob:; font-src 'self' data:; connect-src 'self'; \
object-src 'none'; base-uri 'self'; frame-ancestors 'none'; form-action 'self'";

/// Build the full router. Serve it with
/// `into_make_service_with_connect_info::<SocketAddr>()` so IP throttling works.
pub fn router(state: AppState, opts: &ApiOptions) -> Router {
    router_with(state, opts, Vec::new())
}

/// Every built-in REST route (HA REST API, tokens, registries, OpenAPI, MCP, WebSocket).
pub fn builtin_routes() -> Vec<RouteSpec> {
    let mut v = rest::routes();
    v.extend(rest::registry_routes());
    v.extend(activity::routes());
    v.extend(tokens::routes());
    v.extend(login::routes());
    v.extend(openapi::routes());
    v.extend(mcp::routes());
    v.push(ws::route());
    v.extend(rest::catch_all());
    v
}

/// Like [`router`], plus extra declared REST routes from the server (history, plugins, ...).
pub fn router_with(mut state: AppState, opts: &ApiOptions, extra: Vec<RouteSpec>) -> Router {
    let mut specs = builtin_routes();
    // Extra routes go before the catch-alls (order doesn't matter to axum, but keeps docs tidy).
    let catch_alls = specs.split_off(specs.len() - rest::catch_all().len());
    specs.extend(extra);
    specs.extend(catch_alls);
    for (i, a) in specs.iter().enumerate() {
        for b in &specs[i + 1..] {
            assert!(!(a.method == b.method && a.path == b.path), "route {} {} declared twice", a.method, a.path);
            assert!(a.operation_id != b.operation_id || a.hidden, "operationId {} declared twice", a.operation_id);
        }
    }
    state.routes = Arc::new(specs);
    // Token management is part of the core API.
    state.extensions.insert(0, Arc::new(tokens::TokensExt(state.auth.clone())));
    state.extensions.insert(1, Arc::new(activity::ActivityExt));
    state.extensions.insert(2, Arc::new(users::UsersExt(state.auth.clone())));
    state.ws_commands = Arc::new(ws::CommandTable::build(&state.extensions));
    let cors_config = state.runewatt.config.clone();
    let ws_opts = ws::WsOptions { max_message_bytes: opts.max_ws_message_bytes, heartbeat: opts.ws_heartbeat };
    let mut app = routes::build(&state.routes, state.clone())
        .layer(axum::Extension(ws_opts))
        .layer(axum::extract::DefaultBodyLimit::max(opts.max_body_bytes))
        .with_state(state);

    if let Some(dir) = &opts.web_dir {
        app = app.fallback_service(web_files(dir));
    }

    // A bug that panics in a handler answers 500 and is counted, instead of dropping the
    // connection with no response.
    app = app.layer(catch_panics());
    app = app.layer(axum::middleware::from_fn(close_after_refused_body));
    // Before anything looks at who's asking: a request through a trusted proxy is the visitor's.
    let proxy_config = cors_config.clone();
    app = app.layer(axum::middleware::from_fn(move |req, next| proxy::from_visitor(proxy_config.clone(), req, next)));

    let h = |n: &'static str, v: &'static str| {
        SetResponseHeaderLayer::if_not_present(HeaderName::from_static(n), HeaderValue::from_static(v))
    };
    app = app
        .layer(h("x-content-type-options", "nosniff"))
        .layer(h("x-frame-options", "DENY"))
        .layer(h("referrer-policy", "no-referrer"))
        // No looking up link hosts ahead of a click. On a plain-HTTP page browsers resolve the
        // hosts of links on the page; a plugin-supplied link (a sign-in address, a release
        // note) could then carry data out in its host name with nobody clicking it.
        .layer(h("x-dns-prefetch-control", "off"))
        .layer(h("cross-origin-opener-policy", "same-origin"))
        // For this page only, and the browser still asks each time: the camera to scan a device's
        // QR code, the microphone for push-to-talk, and where this device is for the home's location.
        .layer(h("permissions-policy", "camera=(self), microphone=(self), geolocation=(self)"))
        .layer(h("content-security-policy", CSP));

    // Allowed: the origins set for other web apps, and every address the home itself answers at
    // (Settings › Home › Addresses, read at each request so a change applies at once).
    let fixed: Vec<String> = opts.cors_origins.iter().filter_map(|o| login::origin(o)).collect();
    let config = cors_config;
    let allowed = move |o: &HeaderValue, _: &Parts| {
        let Some(o) = o.to_str().ok().and_then(login::origin) else { return false };
        fixed.contains(&o) || config.read().home_urls().filter_map(login::origin).any(|h| h == o)
    };
    app.layer(
        CorsLayer::new()
            .allow_origin(AllowOrigin::predicate(allowed))
            .allow_methods([Method::GET, Method::POST, Method::DELETE])
            .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
    )
    .layer(axum::middleware::from_fn(sandboxed_cors))
}

/// Pages that run sandboxed, in an origin of their own: the radio programs' pages
/// (`/api/radios/<radio>/ui/<ticket>/...`, runewatt-server's radio_ui), where the ticket in the
/// path is the key.
fn sandboxed(path: &str) -> bool {
    path.strip_prefix("/api/radios/").and_then(|p| p.split_once('/')).is_some_and(|(_, rest)| rest.starts_with("ui/"))
}

/// A sandboxed page's requests come from `Origin: null`. Under its own path they're answered for
/// it, preflights included, so it can load its scripts and call its program. Anywhere else
/// `null` is refused as before, and the page has no credentials to send. Public for
/// runewatt-server's radio_ui tests.
pub async fn sandboxed_cors(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let null = req.headers().get(header::ORIGIN).is_some_and(|o| o == "null");
    if !null || !sandboxed(req.uri().path()) {
        return next.run(req).await;
    }
    let preflight =
        req.method() == Method::OPTIONS && req.headers().contains_key(header::ACCESS_CONTROL_REQUEST_METHOD);
    let asked = req.headers().get(header::ACCESS_CONTROL_REQUEST_HEADERS).cloned();
    let mut resp = if preflight { StatusCode::NO_CONTENT.into_response() } else { next.run(req).await };
    let h = resp.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("null"));
    h.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
    h.append(header::VARY, HeaderValue::from_static("origin"));
    if preflight {
        h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE"));
        if let Some(asked) = asked {
            h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, asked);
        }
        h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
    }
    resp
}

fn catch_panics() -> tower_http::catch_panic::CatchPanicLayer<fn(Box<dyn std::any::Any + Send>) -> Response> {
    fn answer(p: Box<dyn std::any::Any + Send>) -> Response {
        runewatt_core::guard::record("an HTTP handler", &*p);
        (StatusCode::INTERNAL_SERVER_ERROR, "500: Internal Server Error").into_response()
    }
    tower_http::catch_panic::CatchPanicLayer::custom(answer as fn(_) -> _)
}

/// An error answered to a request with a body (too large, unauthorized, ...) is often sent
/// before the body was read, and the connection can't be reused for the next request. Say so,
/// or the client puts the connection back in its pool and its next request on it fails.
async fn close_after_refused_body(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let h = req.headers();
    let has_body = h.contains_key(header::TRANSFER_ENCODING)
        || h.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).is_some_and(|n| n > 0);
    let mut resp = next.run(req).await;
    if has_body && (resp.status().is_client_error() || resp.status().is_server_error()) {
        resp.headers_mut().insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    resp
}

pub(crate) fn client_ip(parts: &Parts) -> IpAddr {
    parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip()).unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
}

/// Rejection for unauthenticated / banned requests (HA returns plain-text bodies here).
pub struct AuthRejection(pub(crate) StatusCode);

impl IntoResponse for AuthRejection {
    fn into_response(self) -> Response {
        let body = match self.0 {
            StatusCode::FORBIDDEN => "403: Forbidden",
            _ => "401: Unauthorized",
        };
        (self.0, body).into_response()
    }
}

/// The bearer token presented with a request, if any.
pub fn bearer(parts: &Parts) -> Option<&str> {
    parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .map(str::trim)
}

/// Authenticate `Authorization: Bearer <token>` (with IP throttling).
pub(crate) fn authenticate_bearer(parts: &mut Parts, state: &AppState) -> Result<Principal, AuthRejection> {
    let ip = client_ip(parts);
    if state.limiter.is_banned(ip) {
        return Err(AuthRejection(StatusCode::FORBIDDEN));
    }
    let token = bearer(parts);
    match token.and_then(|t| state.auth.verify(t)) {
        Some(p) => Ok(p),
        None => {
            if token.is_some() {
                state.limiter.record_failure(ip);
            }
            Err(AuthRejection(StatusCode::UNAUTHORIZED))
        }
    }
}

/// Extractor: the authenticated principal. The enforcement layer ([`routes`]) has already
/// authenticated the request and checked the route's declared scope. A public route that
/// authenticates for itself gets here too, and a code card's token is refused (it's for its
/// card's WebSocket only, [`card`]).
pub struct Authed(pub Principal);

impl FromRequestParts<AppState> for Authed {
    type Rejection = AuthRejection;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        if let Some(p) = parts.extensions.get::<Principal>() {
            return Ok(Authed(p.clone()));
        }
        let p = authenticate_bearer(parts, state)?;
        if p.scopes.is_card() {
            return Err(AuthRejection(StatusCode::UNAUTHORIZED));
        }
        Ok(Authed(p))
    }
}

/// Extractor: like [`Authed`] but the principal must be a full admin (admin user + `admin`
/// scope).
pub struct Admin(pub Principal);

impl FromRequestParts<AppState> for Admin {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let Authed(p) = Authed::from_request_parts(parts, state).await.map_err(IntoResponse::into_response)?;
        if !p.is_admin() {
            return Err(rest::message(StatusCode::UNAUTHORIZED, "Unauthorized"));
        }
        Ok(Admin(p))
    }
}

/// The web UI's files, with `index.html` for any other path so the app's own routes load.
/// The web build writes brotli and gzip copies next to its scripts and styles; a browser that
/// accepts one is sent that instead of the full file, with no compressing per request.
fn web_files(dir: &std::path::Path) -> ServeDir<ServeFile> {
    let index = ServeFile::new(dir.join("index.html")).precompressed_br().precompressed_gzip();
    ServeDir::new(dir).precompressed_br().precompressed_gzip().fallback(index)
}

#[cfg(test)]
mod panic_tests {
    use super::*;
    use tower::ServiceExt;

    #[tokio::test]
    async fn a_panicking_handler_answers_500_and_the_router_keeps_serving() {
        let app: Router = Router::new()
            .route("/boom", axum::routing::get(|| async { panic!("handler bug") }))
            .route("/ok", axum::routing::get(|| async { "fine" }))
            .layer(catch_panics());
        let before = runewatt_core::guard::panics();
        let get = |p: &'static str| {
            let app = app.clone();
            async move { app.oneshot(axum::http::Request::get(p).body(axum::body::Body::empty()).unwrap()).await.unwrap() }
        };
        assert_eq!(get("/boom").await.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(get("/ok").await.status(), StatusCode::OK);
        assert!(runewatt_core::guard::panics() > before);
    }

    #[tokio::test]
    async fn errors_to_requests_with_a_body_close_the_connection() {
        let app: Router = Router::new()
            .route("/refuse", axum::routing::post(|| async { StatusCode::PAYLOAD_TOO_LARGE }))
            .route("/ok", axum::routing::post(|| async { "fine" }))
            .route("/missing", axum::routing::get(|| async { StatusCode::NOT_FOUND }))
            .layer(axum::middleware::from_fn(close_after_refused_body));
        let call = |req: axum::http::Request<axum::body::Body>| {
            let app = app.clone();
            async move { app.oneshot(req).await.unwrap().headers().get(header::CONNECTION).cloned() }
        };
        let post = |p: &str| axum::http::Request::post(p).header("content-length", "5").body("hello".into()).unwrap();
        assert_eq!(call(post("/refuse")).await.unwrap(), "close");
        assert_eq!(call(post("/ok")).await, None, "successes keep the connection");
        let get = axum::http::Request::get("/missing").body(axum::body::Body::empty()).unwrap();
        assert_eq!(call(get).await, None, "errors without a body keep it too");
    }

    /// A radio program's sandboxed page (`Origin: null`) can load and call under its own path,
    /// and nowhere else (v0.4 review).
    #[tokio::test]
    async fn sandboxed_pages_are_answered_under_their_own_path_only() {
        let app: Router = Router::new()
            .route("/api/radios/zwave/ui/{t}/{*rest}", axum::routing::any(|| async { "page" }))
            .route("/api/states", axum::routing::get(|| async { "states" }))
            .layer(CorsLayer::new().allow_origin(AllowOrigin::predicate(|_, _| false)))
            .layer(axum::middleware::from_fn(sandboxed_cors));
        let call = |method: Method, path: &str, origin: Option<&str>| {
            let mut r = axum::http::Request::builder().method(method.clone()).uri(path);
            if let Some(o) = origin {
                r = r.header(header::ORIGIN, o);
            }
            if method == Method::OPTIONS {
                r = r
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "PUT")
                    .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type, x-thing");
            }
            let app = app.clone();
            let req = r.body(axum::body::Body::empty()).unwrap();
            async move { app.oneshot(req).await.unwrap() }
        };
        let page = "/api/radios/zwave/ui/abc/assets/app.js";
        let r = call(Method::GET, page, Some("null")).await;
        assert_eq!(r.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "null");
        let r = call(Method::OPTIONS, page, Some("null")).await;
        assert_eq!(r.status(), StatusCode::NO_CONTENT);
        assert_eq!(r.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS], "content-type, x-thing");
        assert!(r.headers()[header::ACCESS_CONTROL_ALLOW_METHODS].to_str().unwrap().contains("PUT"));
        // Runewatt's own API, and other origins, get nothing new.
        for (path, origin) in [("/api/states", Some("null")), (page, Some("https://evil.example")), (page, None)] {
            let r = call(Method::GET, path, origin).await;
            assert!(!r.headers().contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN), "{path} {origin:?}");
        }
        for p in ["/api/radios/zwave/ui/t/", "/api/radios/zigbee/ui/t/x"] {
            assert!(sandboxed(p), "{p}");
        }
        for p in ["/api/radios/zwave/uix/t/", "/api/radios/ui/t", "/api/states", "/api/radios/zwave"] {
            assert!(!sandboxed(p), "{p}");
        }
    }

    #[tokio::test]
    async fn web_files_send_the_compressed_copy_a_browser_accepts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "<html>").unwrap();
        std::fs::write(dir.path().join("index.html.br"), "br-index").unwrap();
        std::fs::write(dir.path().join("app.js"), "plain").unwrap();
        std::fs::write(dir.path().join("app.js.br"), "br").unwrap();
        std::fs::write(dir.path().join("app.js.gz"), "gz").unwrap();
        std::fs::write(dir.path().join("only.css"), "css").unwrap();
        let app = Router::new().fallback_service(web_files(dir.path()));
        let get = |path: &str, accept: Option<&str>| {
            let mut r = axum::http::Request::get(path);
            if let Some(a) = accept {
                r = r.header(header::ACCEPT_ENCODING, a);
            }
            let req = r.body(axum::body::Body::empty()).unwrap();
            let app = app.clone();
            async move {
                let res = app.oneshot(req).await.unwrap();
                let encoding = res.headers().get(header::CONTENT_ENCODING).map(|v| v.to_str().unwrap().to_owned());
                let body = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
                (encoding, String::from_utf8(body.to_vec()).unwrap())
            }
        };
        assert_eq!(get("/app.js", Some("gzip, deflate, br")).await, (Some("br".into()), "br".into()));
        assert_eq!(get("/app.js", Some("gzip")).await, (Some("gzip".into()), "gz".into()));
        assert_eq!(get("/app.js", None).await, (None, "plain".into()));
        assert_eq!(get("/only.css", Some("br")).await, (None, "css".into()), "no copy, the file itself");
        assert_eq!(get("/some/route", Some("br")).await, (Some("br".into()), "br-index".into()));
        assert_eq!(get("/some/route", None).await, (None, "<html>".into()));
    }
}
