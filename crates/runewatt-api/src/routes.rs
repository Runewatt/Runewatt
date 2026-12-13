//! Declarative REST routes.
//!
//! Every REST route is a [`RouteSpec`]: the router is *built from* the specs, an enforcement
//! layer authenticates and checks the declared [`Need`] before the handler runs (anything
//! undeclared is refused), and the same specs generate `/api/openapi.json` and the MCP tools.
//! So a route can't exist without being documented, and can't be documented with a different
//! scope from the one actually enforced.

use crate::scope::Need;
use crate::{AppState, AuthRejection, authenticate_bearer};
use axum::Router;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::MethodRouter;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

pub type HandlerFactory = Arc<dyn Fn() -> MethodRouter<AppState> + Send + Sync>;

/// A path or query parameter.
#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    /// `"path"` or `"query"`.
    pub location: &'static str,
    pub required: bool,
    pub description: String,
    pub schema: Value,
}

/// Declaration of one REST operation.
#[derive(Clone)]
pub struct RouteSpec {
    pub method: Method,
    /// axum-style path, e.g. `/api/states/{entity_id}`.
    pub path: String,
    pub operation_id: String,
    /// The OpenAPI tag, i.e. the "area" an agent browses.
    pub tag: String,
    pub summary: String,
    pub description: Option<String>,
    pub need: Need,
    pub params: Vec<Param>,
    /// JSON Schema of the request body (JSON), if any.
    pub body: Option<Value>,
    /// JSON Schema of the 200 response body.
    pub response: Value,
    /// Component schemas this route references (`#/components/schemas/<name>`).
    pub schemas: Vec<(String, Value)>,
    /// Not published (internal catch-alls).
    pub hidden: bool,
    /// May be invoked through MCP `read_api` / `run_api` (false for the WebSocket, MCP and meta routes).
    pub agent_callable: bool,
    pub(crate) handler: HandlerFactory,
}

impl std::fmt::Debug for RouteSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteSpec")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("need", &self.need)
            .finish()
    }
}

impl RouteSpec {
    pub fn new<F>(
        method: Method,
        path: &str,
        operation_id: &str,
        tag: &str,
        need: Need,
        summary: &str,
        handler: F,
    ) -> Self
    where
        F: Fn() -> MethodRouter<AppState> + Send + Sync + 'static,
    {
        let params = path
            .split('/')
            .filter_map(|seg| seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
            .filter(|n| !n.starts_with('*'))
            .map(|n| Param {
                name: n.to_owned(),
                location: "path",
                required: true,
                description: String::new(),
                schema: json!({"type": "string"}),
            })
            .collect();
        Self {
            method,
            path: path.to_owned(),
            operation_id: operation_id.to_owned(),
            tag: tag.to_owned(),
            summary: summary.to_owned(),
            description: None,
            need,
            params,
            body: None,
            response: json!({}),
            schemas: Vec::new(),
            hidden: false,
            agent_callable: true,
            handler: Arc::new(handler),
        }
    }

    pub fn get<F>(path: &str, operation_id: &str, tag: &str, need: Need, summary: &str, handler: F) -> Self
    where
        F: Fn() -> MethodRouter<AppState> + Send + Sync + 'static,
    {
        Self::new(Method::GET, path, operation_id, tag, need, summary, handler)
    }

    pub fn post<F>(path: &str, operation_id: &str, tag: &str, need: Need, summary: &str, handler: F) -> Self
    where
        F: Fn() -> MethodRouter<AppState> + Send + Sync + 'static,
    {
        Self::new(Method::POST, path, operation_id, tag, need, summary, handler)
    }

    pub fn delete<F>(path: &str, operation_id: &str, tag: &str, need: Need, summary: &str, handler: F) -> Self
    where
        F: Fn() -> MethodRouter<AppState> + Send + Sync + 'static,
    {
        Self::new(Method::DELETE, path, operation_id, tag, need, summary, handler)
    }

    pub fn describe(mut self, text: &str) -> Self {
        self.description = Some(text.to_owned());
        self
    }

    /// Describe a path parameter (already declared from the `{name}` in the path).
    pub fn path_param(mut self, name: &str, description: &str) -> Self {
        if let Some(p) = self.params.iter_mut().find(|p| p.name == name && p.location == "path") {
            p.description = description.to_owned();
        }
        self
    }

    pub fn query(mut self, name: &str, required: bool, description: &str, schema: Value) -> Self {
        self.params.push(Param {
            name: name.to_owned(),
            location: "query",
            required,
            description: description.to_owned(),
            schema,
        });
        self
    }

    pub fn body(mut self, schema: Value) -> Self {
        self.body = Some(schema);
        self
    }

    pub fn response(mut self, schema: Value) -> Self {
        self.response = schema;
        self
    }

    pub fn schema(mut self, name: &str, schema: Value) -> Self {
        self.schemas.push((name.to_owned(), schema));
        self
    }

    pub fn hidden(mut self) -> Self {
        self.hidden = true;
        self.agent_callable = false;
        self
    }

    pub fn not_for_agents(mut self) -> Self {
        self.agent_callable = false;
        self
    }

    pub fn path_params(&self) -> impl Iterator<Item = &Param> {
        self.params.iter().filter(|p| p.location == "path")
    }
}

/// Build the REST router from specs (merging methods that share a path) with the enforcement
/// layer on every route.
pub(crate) fn build(specs: &[RouteSpec], state: AppState) -> Router<AppState> {
    let mut by_path: BTreeMap<&str, MethodRouter<AppState>> = BTreeMap::new();
    for s in specs {
        let mr = (s.handler)();
        let merged = match by_path.remove(s.path.as_str()) {
            Some(existing) => existing.merge(mr),
            None => mr,
        };
        by_path.insert(s.path.as_str(), merged);
    }
    let mut router = Router::new();
    for (path, mr) in by_path {
        router = router.route(path, mr);
    }
    router.route_layer(axum::middleware::from_fn_with_state(state, enforce))
}

/// The enforcement layer: find the route's declaration, authenticate, check the `Need`.
async fn enforce(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let Some(path) = req.extensions().get::<MatchedPath>().map(|m| m.as_str().to_owned()) else {
        return AuthRejection(StatusCode::FORBIDDEN).into_response();
    };
    let method = if req.method() == Method::HEAD { Method::GET } else { req.method().clone() };
    let Some((need, operation)) =
        state.routes.iter().find(|s| s.path == path && s.method == method).map(|s| (s.need, s.operation_id.clone()))
    else {
        // Default deny: a route without a declaration never runs.
        tracing::warn!(%path, %method, "refusing undeclared route");
        return AuthRejection(StatusCode::FORBIDDEN).into_response();
    };
    if need == Need::Public {
        return next.run(req).await;
    }
    let (mut parts, body) = req.into_parts();
    let principal = match authenticate_bearer(&mut parts, &state) {
        Ok(p) => p,
        Err(r) => return r.into_response(),
    };
    // A code card's token is for its card's WebSocket only (crate::card).
    if principal.scopes.is_card() {
        return crate::rest::message(
            StatusCode::UNAUTHORIZED,
            "Unauthorized: a code card's token works only on the WebSocket",
        );
    }
    if !principal.scopes.satisfies(need) || (need == Need::Admin && !principal.is_admin()) {
        return crate::rest::message(
            StatusCode::UNAUTHORIZED,
            format!("Unauthorized: this token lacks the {} scope", need.as_scope_str()),
        );
    }
    let mut principal = principal;
    if parts.extensions.get::<crate::mcp::OverMcp>().is_some() {
        principal.via = crate::activity::Via::Mcp;
    }
    // Settings changes go in the audit trail once the outcome is known (crate::audit).
    let audit = if method != Method::GET && crate::audit::audited(&operation, need) {
        use axum::extract::FromRequestParts;
        let target = match axum::extract::RawPathParams::from_request_parts(&mut parts, &state).await {
            Ok(p) => crate::audit::path_target(p.iter().map(|(k, v)| (k.to_owned(), v.to_owned()))),
            Err(_) => Default::default(),
        };
        Some((principal.clone(), target))
    } else {
        None
    };
    parts.extensions.insert(principal);
    req = Request::from_parts(parts, body);
    let response = next.run(req).await;
    if let Some((principal, target)) = audit {
        let status = response.status();
        let failed = (!status.is_success()).then(|| format!("HTTP {}", status.as_u16()));
        state.activity.change_on(&principal, &operation, target, Vec::new(), failed.as_deref().map_or(Ok(()), Err));
    }
    response
}
