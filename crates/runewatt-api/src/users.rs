//! Managing accounts over the WebSocket, with Home Assistant's commands so its frontend's
//! People and profile pages work too (docs/accounts.md):
//!
//! * `config/auth/list|create|update|delete`: the accounts (admins).
//! * `config/auth_provider/homeassistant/create|admin_change_password|admin_change_username`:
//!   their usernames and passwords (admins). The owner's are the owner's alone to set: another
//!   admin could otherwise sign the owner out everywhere and take their sign-in (v0.4 review).
//! * `config/auth_provider/homeassistant/change_password`: your own password.
//! * `runewatt/passkeys/list|add/start|add/finish|rename|delete`: your own passkeys (signing in
//!   with them is `POST /auth/passkey/start|finish`, in `login.rs`).

use crate::auth::{ADMIN_GROUP, AuthStore, TokenError, TokenKind, USERS_GROUP, check_name};
use crate::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use crate::scope::Need;
use crate::tokens::ws_code;
use serde_json::{Value, json};
use std::sync::Arc;

pub struct UsersExt(pub Arc<AuthStore>);

fn err(e: TokenError) -> WsError {
    WsError::new(ws_code(&e), e.to_string())
}

/// `group_ids` to whether the account is an admin (`None` when not given).
fn admin_from_groups(req: &WsRequest) -> Result<Option<bool>, WsError> {
    let Some(g) = req.msg.get("group_ids") else { return Ok(None) };
    let groups: Vec<&str> = g
        .as_array()
        .ok_or_else(|| WsError::invalid("group_ids must be a list"))?
        .iter()
        .map(|v| v.as_str().ok_or_else(|| WsError::invalid("group_ids must be a list of strings")))
        .collect::<Result<_, _>>()?;
    if let Some(bad) = groups.iter().find(|g| **g != ADMIN_GROUP && **g != USERS_GROUP) {
        return Err(WsError::invalid(format!("unknown group {bad:?}: use {ADMIN_GROUP} or {USERS_GROUP}")));
    }
    Ok(Some(groups.contains(&ADMIN_GROUP)))
}

fn need_str<'a>(req: &'a WsRequest, key: &str) -> Result<&'a str, WsError> {
    req.str(key).ok_or_else(|| WsError::invalid(format!("{key} is required")))
}

/// Refuses changing the owner's username or password from anyone but the owner.
fn not_the_owners(auth: &AuthStore, req: &WsRequest, user_id: &str) -> Result<(), WsError> {
    if user_id != req.user_id && auth.user(user_id).is_some_and(|u| u.is_owner) {
        return Err(err(TokenError::NotAllowed("only the owner changes the owner's username and password".into())));
    }
    Ok(())
}

/// Hashing a password takes a moment: off the async threads.
async fn slow<T: Send + 'static>(f: impl FnOnce() -> Result<T, TokenError> + Send + 'static) -> Result<T, WsError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| WsError::new("unknown_error", e.to_string()))?.map_err(err)
}

impl WsExtension for UsersExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let user_id = json!({"type": "string"});
        vec![
            WsCommandSpec::new("config/auth/list", Need::Admin, "Every account").result(json!({"type": "array"})),
            WsCommandSpec::new(
                "config/auth/create",
                Need::Admin,
                "Add an account (to give it a password, see config/auth_provider/homeassistant/create)",
            )
            .params(json!({"type": "object", "required": ["name"], "properties": {
                "name": {"type": "string"},
                "group_ids": {"type": "array", "items": {"enum": [ADMIN_GROUP, USERS_GROUP]}},
                "local_only": {"type": "boolean"},
            }})),
            WsCommandSpec::new(
                "config/auth/update",
                Need::Admin,
                "Rename an account, turn it on or off, or make it an admin or not",
            )
            .params(json!({"type": "object", "required": ["user_id"], "properties": {
                "user_id": user_id, "name": {"type": "string"}, "is_active": {"type": "boolean"},
                "group_ids": {"type": "array", "items": {"enum": [ADMIN_GROUP, USERS_GROUP]}},
                "local_only": {"type": "boolean"},
            }})),
            WsCommandSpec::new("config/auth/delete", Need::Admin, "Remove an account, its password and its tokens")
                .params(json!({"type": "object", "required": ["user_id"], "properties": {"user_id": user_id}})),
            WsCommandSpec::new(
                "config/auth_provider/homeassistant/create",
                Need::Admin,
                "Give an account a username and password",
            )
            .params(
                json!({"type": "object", "required": ["user_id", "username", "password"], "properties": {
                    "user_id": user_id, "username": {"type": "string"}, "password": {"type": "string"},
                }}),
            ),
            WsCommandSpec::new(
                "config/auth_provider/homeassistant/admin_change_password",
                Need::Admin,
                "Set an account's password (signs it out everywhere)",
            )
            .params(json!({"type": "object", "required": ["user_id", "password"], "properties": {
                "user_id": user_id, "password": {"type": "string"},
            }})),
            WsCommandSpec::new(
                "config/auth_provider/homeassistant/admin_change_username",
                Need::Admin,
                "Change the username an account signs in with",
            )
            .params(json!({"type": "object", "required": ["user_id", "username"], "properties": {
                "user_id": user_id, "username": {"type": "string"},
            }})),
            WsCommandSpec::new(
                "config/auth_provider/homeassistant/change_password",
                Need::Authenticated,
                "Change your own password (signs you out everywhere else)",
            )
            .params(
                json!({"type": "object", "required": ["current_password", "new_password"], "properties": {
                    "current_password": {"type": "string"}, "new_password": {"type": "string"},
                }}),
            ),
            WsCommandSpec::new("runewatt/passkeys/list", Need::Authenticated, "Your passkeys")
                .result(json!({"type": "array"})),
            WsCommandSpec::new(
                "runewatt/passkeys/add/start",
                Need::Authenticated,
                "Start adding a passkey: answers the options for the browser's navigator.credentials.create",
            )
            .params(json!({"type": "object", "required": ["origin"], "properties": {
                "origin": {"type": "string", "description": "The page's own address (location.origin): passkeys work only there"},
            }})),
            WsCommandSpec::new("runewatt/passkeys/add/finish", Need::Authenticated, "Keep the passkey the browser made")
                .params(json!({"type": "object", "required": ["credential", "name"], "properties": {
                    "credential": {"type": "object", "description": "The PublicKeyCredential, in WebAuthn's JSON form"},
                    "name": {"type": "string"},
                }})),
            WsCommandSpec::new("runewatt/passkeys/rename", Need::Authenticated, "Rename one of your passkeys")
                .params(json!({"type": "object", "required": ["passkey_id", "name"], "properties": {
                    "passkey_id": {"type": "string"}, "name": {"type": "string"},
                }})),
            WsCommandSpec::new("runewatt/passkeys/delete", Need::Authenticated, "Remove one of your passkeys")
                .params(json!({"type": "object", "required": ["passkey_id"], "properties": {
                    "passkey_id": {"type": "string"},
                }})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let auth = self.0.clone();
        let fut: WsFuture = match ty {
            "config/auth/list" => Box::pin(async move {
                let mut users = auth.users();
                users.sort_by_key(|u| (!u.is_owner, u.name.to_lowercase()));
                Ok(Value::Array(users.iter().map(|u| auth.user_json(u)).collect()))
            }),
            "config/auth/create" => Box::pin(async move {
                let name = check_name(need_str(&req, "name")?).map_err(err)?;
                let is_admin = admin_from_groups(&req)?.unwrap_or(false);
                let user = auth.create_user(&name, is_admin).map_err(|e| err(e.into()))?;
                tracing::info!(target: "runewatt::audit", by = %req.user_id, user = %user.id, admin = is_admin, "account added");
                Ok(json!({"user": auth.user_json(&user)}))
            }),
            "config/auth/update" => Box::pin(async move {
                let user_id = need_str(&req, "user_id")?;
                let is_active = req.msg.get("is_active").and_then(Value::as_bool);
                let user = auth
                    .update_user(&req.user_id, user_id, req.str("name"), is_active, admin_from_groups(&req)?)
                    .map_err(err)?;
                Ok(json!({"user": auth.user_json(&user)}))
            }),
            "config/auth/delete" => Box::pin(async move {
                auth.delete_user(&req.user_id, need_str(&req, "user_id")?).map_err(err)?;
                Ok(Value::Null)
            }),
            "config/auth_provider/homeassistant/create" => Box::pin(async move {
                let (user_id, username, password) = (
                    need_str(&req, "user_id")?.to_owned(),
                    need_str(&req, "username")?.to_owned(),
                    need_str(&req, "password")?.to_owned(),
                );
                not_the_owners(&auth, &req, &user_id)?;
                slow(move || auth.add_credential(&user_id, &username, &password)).await?;
                Ok(Value::Null)
            }),
            "config/auth_provider/homeassistant/admin_change_password" => Box::pin(async move {
                let (user_id, password) =
                    (need_str(&req, "user_id")?.to_owned(), need_str(&req, "password")?.to_owned());
                not_the_owners(&auth, &req, &user_id)?;
                // Resetting your own keeps you signed in here.
                let keep =
                    (user_id == req.user_id && req.principal.kind == TokenKind::Session).then(|| req.token_id.clone());
                slow(move || auth.change_password_as_admin(&user_id, &password, keep.as_deref())).await?;
                Ok(Value::Null)
            }),
            "config/auth_provider/homeassistant/admin_change_username" => Box::pin(async move {
                not_the_owners(&auth, &req, need_str(&req, "user_id")?)?;
                auth.set_username(need_str(&req, "user_id")?, need_str(&req, "username")?).map_err(err)?;
                Ok(Value::Null)
            }),
            "config/auth_provider/homeassistant/change_password" => Box::pin(async move {
                if req.scopes.share().is_some() {
                    return Err(WsError::unauthorized());
                }
                let (current, new) =
                    (need_str(&req, "current_password")?.to_owned(), need_str(&req, "new_password")?.to_owned());
                let user_id = req.user_id.clone();
                let keep = (req.principal.kind == TokenKind::Session).then(|| req.token_id.clone());
                slow(move || auth.change_password(&user_id, &current, &new, keep.as_deref())).await.map_err(|e| {
                    if e.code == "unauthorized" {
                        WsError::new("invalid_current_password", "The current password is wrong.")
                    } else {
                        e
                    }
                })?;
                Ok(Value::Null)
            }),
            // Passkeys are your own: not for share links.
            t if t.starts_with("runewatt/passkeys/") && req.scopes.share().is_some() => {
                Box::pin(async { Err(WsError::unauthorized()) })
            }
            // A passkey signs in with the whole account, so only the person may add or change one:
            // a narrow token (a wall display's, an agent's) must not turn itself into a sign-in.
            "runewatt/passkeys/add/start"
            | "runewatt/passkeys/add/finish"
            | "runewatt/passkeys/rename"
            | "runewatt/passkeys/delete"
                if !req.principal.is_the_person() =>
            {
                Box::pin(async {
                    Err(WsError::new(
                        "unauthorized",
                        "Manage passkeys after signing in with your password or a passkey, not with a token",
                    ))
                })
            }
            "runewatt/passkeys/list" => Box::pin(async move { Ok(Value::Array(auth.passkeys_of(&req.user_id))) }),
            "runewatt/passkeys/add/start" => {
                Box::pin(async move { auth.passkey_add_start(&req.user_id, need_str(&req, "origin")?).map_err(err) })
            }
            "runewatt/passkeys/add/finish" => Box::pin(async move {
                let credential = req.msg.get("credential").ok_or_else(|| WsError::invalid("credential is required"))?;
                auth.passkey_add_finish(&req.user_id, credential, need_str(&req, "name")?).map_err(err)
            }),
            "runewatt/passkeys/rename" => Box::pin(async move {
                auth.rename_passkey(&req.user_id, need_str(&req, "passkey_id")?, need_str(&req, "name")?).map_err(err)
            }),
            "runewatt/passkeys/delete" => Box::pin(async move {
                auth.delete_passkey(&req.user_id, need_str(&req, "passkey_id")?).map_err(err)?;
                Ok(Value::Null)
            }),
            _ => return None,
        };
        Some(fut)
    }
}
