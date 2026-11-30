//! Token management: `runewatt/tokens/*` over WebSocket and `/api/runewatt/tokens` over REST
//! (docs/contracts/v0.3-api.md §1).

use crate::auth::{AuthStore, Expiry, MintRequest, Principal, TokenError, TokenKind};
use crate::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use crate::routes::RouteSpec;
use crate::scope::{Need, catalog};
use crate::{AppState, Authed};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post};
use futures::FutureExt;
use serde_json::{Value, json};
use std::sync::Arc;

pub fn ws_code(e: &TokenError) -> &'static str {
    match e {
        TokenError::Invalid(_) => "invalid_format",
        TokenError::NotAllowed(_) => "unauthorized",
        TokenError::NotFound => "not_found",
        TokenError::Storage(_) => "unknown_error",
    }
}

fn http_status(e: &TokenError) -> StatusCode {
    match e {
        TokenError::Invalid(_) => StatusCode::BAD_REQUEST,
        TokenError::NotAllowed(_) => StatusCode::FORBIDDEN,
        TokenError::NotFound => StatusCode::NOT_FOUND,
        TokenError::Storage(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// Parse `{name, scopes, expires_in_days?: number | "never", kind?}`.
pub fn parse_create(v: &Value) -> Result<MintRequest, TokenError> {
    let name = v.get("name").and_then(Value::as_str).ok_or_else(|| TokenError::Invalid("name is required".into()))?;
    let scopes = v
        .get("scopes")
        .and_then(Value::as_array)
        .ok_or_else(|| TokenError::Invalid("scopes must be a list of strings".into()))?
        .iter()
        .map(|s| {
            s.as_str().map(str::to_owned).ok_or_else(|| TokenError::Invalid("scopes must be a list of strings".into()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let expiry = match v.get("expires_in_days") {
        None | Some(Value::Null) => Expiry::Default,
        Some(Value::String(s)) if s == "never" => Expiry::Never,
        Some(Value::Number(n)) => Expiry::Days(n.as_f64().unwrap_or(-1.0)),
        Some(_) => return Err(TokenError::Invalid("expires_in_days must be a number of days or \"never\"".into())),
    };
    let kind = match v.get("kind") {
        None | Some(Value::Null) => TokenKind::User,
        Some(Value::String(k)) => {
            TokenKind::parse(k).ok_or_else(|| TokenError::Invalid("kind must be user, mcp, card or share".into()))?
        }
        Some(_) => return Err(TokenError::Invalid("kind must be user, mcp, card or share".into())),
    };
    let pin = match v.get("pin") {
        None | Some(Value::Null) => None,
        Some(Value::String(p)) => Some(p.clone()),
        Some(_) => return Err(TokenError::Invalid("pin must be a string of 4 to 8 digits".into())),
    };
    Ok(MintRequest { name: name.to_owned(), scopes, expiry, kind, pin })
}

fn created_json(rec: &crate::auth::TokenRecord, token: &str) -> Value {
    json!({"token": token, "record": rec.public_json()})
}

fn audit_create(p: &Principal, rec: &crate::auth::TokenRecord) {
    tracing::info!(
        target: "runewatt::audit",
        actor = %p.token_name, actor_token = %p.token_id, token = %rec.id, name = %rec.name,
        scopes = %rec.scopes.join(" "), kind = rec.kind.as_str(), "token created"
    );
}

/// The WebSocket half (registered automatically by [`crate::router_with`]).
pub struct TokensExt(pub Arc<AuthStore>);

impl TokensExt {
    fn principal(&self, req: &WsRequest) -> Result<Principal, WsError> {
        self.0.principal_by_token_id(&req.token_id).ok_or_else(WsError::unauthorized)
    }
}

pub(crate) fn token_record_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": {"type": "string", "example": "tok_01JDX3Q9X1W5S6M7ZB2C3D4E5F"},
            "name": {"type": "string"},
            "hint": {"type": "string", "description": "The last 4 characters of the secret (empty for pre-v0.3 tokens)"},
            "scopes": {"type": "array", "items": {"type": "string"}},
            "created_at": {"type": "string", "format": "date-time"},
            "created_by": {"type": "string"},
            "expires_at": {"type": ["string", "null"], "format": "date-time"},
            "last_used_at": {"type": ["string", "null"], "format": "date-time"},
            "kind": {"type": "string", "enum": ["user", "mcp", "card", "share"]}, "pin": {"type": "string", "description": "share links only: 4-8 digits for locks, alarms and doors"}
        }
    })
}

fn create_params() -> Value {
    json!({
        "type": "object", "required": ["name", "scopes"],
        "properties": {
            "name": {"type": "string"},
            "scopes": {"type": "array", "items": {"type": "string"}, "example": ["states:read:light.*", "services:call:light"]},
            "expires_in_days": {"oneOf": [{"type": "number"}, {"const": "never"}], "description": "default 90, max 365; \"never\" is admin-only, except for share links"},
            "kind": {"type": "string", "enum": ["user", "mcp", "share"], "description": "a code card's token (card) is made by runewatt/code_cards/token"}, "pin": {"type": "string", "description": "share links only: 4-8 digits for locks, alarms and doors"}
        }
    })
}

fn created_schema() -> Value {
    json!({"type": "object", "properties": {
        "token": {"type": "string", "description": "runewatt_… — shown once, never again"},
        "record": {"$ref": "#/components/schemas/TokenRecord"}}})
}

fn scope_info_schema() -> Value {
    json!({"type": "array", "items": {"type": "object", "properties": {
        "scope": {"type": "string"}, "title": {"type": "string"}, "description": {"type": "string"},
        "risk": {"type": "string", "enum": ["low", "review", "high"]}, "pattern": {"type": "boolean"}}}})
}

impl WsExtension for TokensExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let list = json!({"type": "array", "items": {"$ref": "#/components/schemas/TokenRecord"}});
        vec![
            WsCommandSpec::new(
                "runewatt/tokens/scopes",
                Need::Authenticated,
                "The scope catalog shown by the token builder",
            )
            .result(scope_info_schema()),
            WsCommandSpec::new("runewatt/tokens/list", Need::TokensManage, "Tokens of this user (admins: all)")
                .result(list),
            WsCommandSpec::new(
                "runewatt/tokens/create",
                Need::TokensManage,
                "Create a token (never broader than the creating token)",
            )
            .params(create_params())
            .result(created_schema()),
            WsCommandSpec::new("runewatt/tokens/revoke", Need::TokensManage, "Revoke a token; its live sessions close")
                .params(
                    json!({"type": "object", "required": ["token_id"], "properties": {"token_id": {"type": "string"}}}),
                ),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let auth = self.0.clone();
        let p = self.principal(&req);
        let fut = match ty {
            "runewatt/tokens/scopes" => async move { Ok(catalog()) }.boxed(),
            "runewatt/tokens/list" => async move {
                let p = p?;
                Ok(Value::Array(auth.list_for(&p).iter().map(super::auth::TokenRecord::public_json).collect()))
            }
            .boxed(),
            "runewatt/tokens/create" => async move {
                let p = p?;
                let r = parse_create(&req.msg).map_err(|e| WsError::new(ws_code(&e), e.to_string()))?;
                let (rec, token) = auth.mint(&p, r).map_err(|e| WsError::new(ws_code(&e), e.to_string()))?;
                audit_create(&p, &rec);
                Ok(created_json(&rec, &token))
            }
            .boxed(),
            "runewatt/tokens/revoke" => async move {
                let p = p?;
                let id = req.str("token_id").ok_or_else(|| WsError::invalid("token_id is required"))?;
                auth.revoke_as(&p, id).map_err(|e| WsError::new(ws_code(&e), e.to_string()))?;
                tracing::info!(target: "runewatt::audit", actor = %p.token_name, token = %id, "token revoked");
                Ok(json!({}))
            }
            .boxed(),
            _ => return None,
        };
        Some(fut)
    }
}

pub fn routes() -> Vec<RouteSpec> {
    let rec = |r: RouteSpec| r.schema("TokenRecord", token_record_schema());
    vec![
        RouteSpec::get(
            "/api/runewatt/tokens/scopes",
            "list_token_scopes",
            "tokens",
            Need::Authenticated,
            "The scope catalog (what a token can be allowed to do)",
            || get(scopes),
        )
        .response(scope_info_schema()),
        rec(RouteSpec::get(
            "/api/runewatt/tokens",
            "list_tokens",
            "tokens",
            Need::TokensManage,
            "Tokens of this user (admins: all)",
            || get(list),
        )
        .response(json!({"type": "array", "items": {"$ref": "#/components/schemas/TokenRecord"}}))),
        rec(RouteSpec::post(
            "/api/runewatt/tokens",
            "create_token",
            "tokens",
            Need::TokensManage,
            "Create a token (never broader than the creating token)",
            || post(create),
        )
        .body(create_params())
        .response(created_schema())),
        RouteSpec::delete(
            "/api/runewatt/tokens/{token_id}",
            "revoke_token",
            "tokens",
            Need::TokensManage,
            "Revoke a token; its live sessions close",
            || delete(revoke),
        )
        .path_param("token_id", "Token id (tok_…)")
        .response(json!({"type": "object"})),
    ]
}

fn err(e: TokenError) -> Response {
    crate::rest::message(http_status(&e), e.to_string())
}

async fn scopes(_: Authed) -> Json<Value> {
    Json(catalog())
}

async fn list(Authed(p): Authed, State(s): State<AppState>) -> Json<Value> {
    Json(Value::Array(s.auth.list_for(&p).iter().map(super::auth::TokenRecord::public_json).collect()))
}

async fn create(Authed(p): Authed, State(s): State<AppState>, body: Bytes) -> Response {
    let Ok(v) = serde_json::from_slice::<Value>(&body) else {
        return crate::rest::message(StatusCode::BAD_REQUEST, "Invalid JSON specified.");
    };
    let r = match parse_create(&v) {
        Ok(r) => r,
        Err(e) => return err(e),
    };
    match s.auth.mint(&p, r) {
        Ok((rec, token)) => {
            audit_create(&p, &rec);
            (StatusCode::CREATED, Json(created_json(&rec, &token))).into_response()
        }
        Err(e) => err(e),
    }
}

async fn revoke(Authed(p): Authed, State(s): State<AppState>, Path(token_id): Path<String>) -> Response {
    match s.auth.revoke_as(&p, &token_id) {
        Ok(()) => {
            tracing::info!(target: "runewatt::audit", actor = %p.token_name, token = %token_id, "token revoked");
            Json(json!({})).into_response()
        }
        Err(e) => err(e),
    }
}
