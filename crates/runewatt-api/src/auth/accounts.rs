//! Accounts: usernames and passwords, and the sessions people get by signing in with them
//! (docs/accounts.md).
//!
//! Signing in works as in Home Assistant: an app gets a refresh token (a [`TokenKind::Session`]
//! record) and trades it for access tokens that last half an hour. Access tokens aren't stored:
//! each is signed with its session's key, so they survive a restart and stop the moment the
//! session is revoked. What a session may do comes from its account: everything for an admin,
//! using the home ([`MEMBER_SCOPES`]) for everyone else.

use super::*;
use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use std::sync::OnceLock;

/// Access tokens start with this (then `<session id>.<expiry, unix seconds>.<signature>`).
pub const ACCESS_PREFIX: &str = "runewatt_s.";
/// How long an access token lasts, in seconds (Home Assistant's 30 minutes).
pub const ACCESS_TOKEN_SECONDS: i64 = 1800;
/// A session ends after this many days without being used (Home Assistant's 90).
pub const SESSION_DAYS: f64 = 90.0;
pub const MIN_PASSWORD_CHARS: usize = 8;
pub const MAX_PASSWORD_BYTES: usize = 1024;

/// What an account that isn't an admin may do: see and use the home, but not change how it's
/// set up. Home Assistant's "users" group.
pub const MEMBER_SCOPES: [&str; 9] = [
    "states:read:*",
    "services:call:*",
    "events:subscribe:*",
    "history:read",
    "registry:read",
    "config:read",
    "dashboards:read",
    "automations:read",
    "tokens:manage",
];

pub fn member_scopes() -> ScopeSet {
    ScopeSet::parse_all(&MEMBER_SCOPES).expect("the member scopes are valid")
}

/// What someone signed in to this account may do.
pub fn role_scopes(user: &User) -> ScopeSet {
    if user.is_admin { ScopeSet::admin() } else { member_scopes() }
}

/// Home Assistant's groups, for its `group_ids`.
pub const ADMIN_GROUP: &str = "system-admin";
pub const USERS_GROUP: &str = "system-users";

/// Usernames are compared trimmed and lowercased, as in Home Assistant.
pub fn normalize_username(name: &str) -> Result<String, TokenError> {
    let u = name.trim().to_lowercase();
    if u.is_empty() || u.chars().count() > 64 || u.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(TokenError::Invalid("a username is 1 to 64 characters, without spaces".into()));
    }
    Ok(u)
}

pub fn check_new_password(p: &str) -> Result<(), TokenError> {
    if p.chars().count() < MIN_PASSWORD_CHARS {
        return Err(TokenError::Invalid(format!("a password needs at least {MIN_PASSWORD_CHARS} characters")));
    }
    if p.len() > MAX_PASSWORD_BYTES {
        return Err(TokenError::Invalid(format!("a password can be at most {MAX_PASSWORD_BYTES} bytes")));
    }
    Ok(())
}

/// A display name for a person: 1 to 64 printable characters.
pub fn check_name(name: &str) -> Result<String, TokenError> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 64 || n.chars().any(char::is_control) {
        return Err(TokenError::Invalid("a name is 1 to 64 printable characters".into()));
    }
    Ok(n.to_owned())
}

fn hash_password(password: &str) -> Result<String, TokenError> {
    let salt = SaltString::encode_b64(&rand::random::<[u8; 16]>())
        .map_err(|e| TokenError::Invalid(format!("couldn't make a salt: {e}")))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| TokenError::Invalid(format!("couldn't hash the password: {e}")))
}

fn password_matches(hash: &str, password: &str) -> bool {
    if password.len() > MAX_PASSWORD_BYTES {
        return false;
    }
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// Checked against when there's no such username, so a wrong username takes as long as a
/// wrong password and doesn't tell which usernames exist.
fn decoy_hash() -> &'static str {
    static DECOY: OnceLock<String> = OnceLock::new();
    DECOY.get_or_init(|| hash_password("not anyone's password").unwrap_or_default())
}

/// HMAC-SHA-256 (RFC 2104).
fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Why a refresh token didn't give an access token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshError {
    /// Unknown, revoked, expired, or its account is off.
    Invalid,
    /// Given by a different app from the one that signed in.
    WrongClient,
}

impl AuthStore {
    /// An empty home, or its sole owner without a password, has not finished setup.
    /// System accounts (integrations) do not count as people. This is a hint only:
    /// setting the owner's credentials still requires authenticating as the owner.
    pub fn setup_required(&self) -> bool {
        self.reload_if_changed();
        let d = self.data.read();
        let mut people = d.users.iter().filter(|u| !u.system_generated);
        let Some(owner) = people.next() else { return true };
        people.next().is_none()
            && owner.is_owner
            && owner.is_active
            && !d.credentials.iter().any(|c| c.user_id == owner.id)
    }

    /// The username this account signs in with, if it has one.
    pub fn username_of(&self, user_id: &str) -> Option<String> {
        self.data.read().credentials.iter().find(|c| c.user_id == user_id).map(|c| c.username.clone())
    }

    /// Whether any account can sign in with a password.
    pub fn has_passwords(&self) -> bool {
        self.reload_if_changed();
        !self.data.read().credentials.is_empty()
    }

    pub fn user(&self, user_id: &str) -> Option<User> {
        self.data.read().users.iter().find(|u| u.id == user_id).cloned()
    }

    /// Give an account a username and password. Slow (it hashes the password).
    pub fn add_credential(&self, user_id: &str, username: &str, password: &str) -> Result<(), TokenError> {
        let username = normalize_username(username)?;
        check_new_password(password)?;
        {
            let d = self.data.read();
            let user = d.users.iter().find(|u| u.id == user_id).ok_or(TokenError::NotFound)?;
            if user.system_generated {
                return Err(TokenError::NotAllowed("a system account can't sign in".into()));
            }
            if d.credentials.iter().any(|c| c.user_id == user_id) {
                return Err(TokenError::Invalid("this account already has a username".into()));
            }
        }
        let password_hash = hash_password(password)?;
        let mut d = self.data.write();
        if d.credentials.iter().any(|c| c.username == username) {
            return Err(TokenError::Invalid("that username is taken".into()));
        }
        if d.credentials.iter().any(|c| c.user_id == user_id) {
            return Err(TokenError::Invalid("this account already has a username".into()));
        }
        d.credentials.push(Credential { user_id: user_id.into(), username: username.clone(), password_hash });
        self.save(&d)?;
        drop(d);
        tracing::info!(target: "runewatt::audit", user = %user_id, %username, "username and password added");
        Ok(())
    }

    /// Set an account's password (an admin resetting it). Every device signed in to it is
    /// signed out, except the session `keep`. Slow.
    pub fn change_password_as_admin(
        &self,
        user_id: &str,
        password: &str,
        keep: Option<&str>,
    ) -> Result<(), TokenError> {
        self.replace_password(user_id, password, keep)
    }

    /// Change your own password, given the current one. Every other device signed in to the
    /// account is signed out; `keep` (the session asking, if it is one) stays. Slow.
    pub fn change_password(
        &self,
        user_id: &str,
        current: &str,
        new: &str,
        keep: Option<&str>,
    ) -> Result<(), TokenError> {
        let hash = self.data.read().credentials.iter().find(|c| c.user_id == user_id).map(|c| c.password_hash.clone());
        let Some(hash) = hash else { return Err(TokenError::NotFound) };
        if !password_matches(&hash, current) {
            return Err(TokenError::NotAllowed("the current password is wrong".into()));
        }
        self.replace_password(user_id, new, keep)
    }

    fn replace_password(&self, user_id: &str, password: &str, keep: Option<&str>) -> Result<(), TokenError> {
        check_new_password(password)?;
        if !self.data.read().credentials.iter().any(|c| c.user_id == user_id) {
            return Err(TokenError::NotFound);
        }
        let password_hash = hash_password(password)?;
        {
            let mut d = self.data.write();
            let c = d.credentials.iter_mut().find(|c| c.user_id == user_id).ok_or(TokenError::NotFound)?;
            c.password_hash = password_hash;
            self.save(&d)?;
        }
        tracing::info!(target: "runewatt::audit", user = %user_id, "password changed");
        self.end_sessions_of(user_id, keep)?;
        Ok(())
    }

    pub fn set_username(&self, user_id: &str, username: &str) -> Result<(), TokenError> {
        let username = normalize_username(username)?;
        let mut d = self.data.write();
        if d.credentials.iter().any(|c| c.username == username && c.user_id != user_id) {
            return Err(TokenError::Invalid("that username is taken".into()));
        }
        let c = d.credentials.iter_mut().find(|c| c.user_id == user_id).ok_or(TokenError::NotFound)?;
        c.username = username;
        self.save(&d)?;
        Ok(())
    }

    /// The active account with this username and password. Slow, and as slow for a username
    /// that doesn't exist.
    pub fn check_password(&self, username: &str, password: &str) -> Option<User> {
        self.reload_if_changed();
        let found = normalize_username(username).ok().and_then(|u| {
            let d = self.data.read();
            d.credentials.iter().find(|c| c.username == u).map(|c| (c.user_id.clone(), c.password_hash.clone()))
        });
        let Some((user_id, hash)) = found else {
            password_matches(decoy_hash(), password);
            return None;
        };
        if !password_matches(&hash, password) {
            return None;
        }
        self.data.read().users.iter().find(|u| u.id == user_id && u.is_active).cloned()
    }

    /// Sign `user_id` in from an app: a new session and its refresh token (shown once).
    pub fn start_session(
        &self,
        user_id: &str,
        client_id: &str,
        name: &str,
    ) -> Result<(TokenRecord, String), TokenError> {
        let now = time::now();
        let user = self.user(user_id).filter(|u| u.is_active).ok_or(TokenError::NotFound)?;
        let token = new_token();
        let rec = TokenRecord {
            id: new_token_id(),
            user_id: user.id.clone(),
            name: name.chars().take(64).collect(),
            token_hash: hash_token(&token),
            created_at: now,
            scopes: role_scopes(&user).to_strings(),
            kind: TokenKind::Session,
            hint: token[token.len() - 4..].to_owned(),
            expires_at: Some(now + days(SESSION_DAYS)),
            last_used_at: Some(now),
            parent_id: None,
            pin_hash: None,
            client_id: Some(client_id.to_owned()),
            signing_key: Some(hex::encode(rand::random::<[u8; 32]>())),
        };
        let mut d = self.data.write();
        // Over the limit, the sessions used longest ago end.
        let mine = |d: &AuthData| d.tokens.iter().filter(|t| t.user_id == user.id).count();
        let mut ended = Vec::new();
        while mine(&d) >= MAX_TOKENS_PER_USER {
            let Some(oldest) = d
                .tokens
                .iter()
                .filter(|t| t.user_id == user.id && t.kind == TokenKind::Session)
                .min_by_key(|t| t.last_used_at.unwrap_or(t.created_at))
                .map(|t| t.id.clone())
            else {
                return Err(TokenError::Invalid(format!(
                    "too many tokens (max {MAX_TOKENS_PER_USER}); revoke some first"
                )));
            };
            d.tokens.retain(|t| t.id != oldest);
            ended.push(oldest);
        }
        d.tokens.push(rec.clone());
        self.save(&d)?;
        drop(d);
        for id in ended {
            let _ = self.revoked.send(id);
        }
        tracing::info!(target: "runewatt::audit", user = %user.id, session = %rec.id, client = %client_id, "signed in");
        Ok((rec, token))
    }

    /// Trade a session's refresh token for an access token (and how many seconds it lasts).
    /// Using a session keeps it going for another [`SESSION_DAYS`].
    pub fn refresh(&self, refresh_token: &str, client_id: Option<&str>) -> Result<(String, i64), RefreshError> {
        if refresh_token.len() > 512 {
            return Err(RefreshError::Invalid);
        }
        self.reload_if_changed();
        let h = hash_token(refresh_token);
        let now = time::now();
        let rec = {
            let d = self.data.read();
            let rec = d.tokens.iter().find(|t| t.token_hash == h && t.kind == TokenKind::Session);
            let rec = rec.filter(|r| Self::principal_of(&d, r, now).is_some()).ok_or(RefreshError::Invalid)?;
            // Only the app that signed in, which has to say who it is (v0.4 review).
            if rec.client_id.as_deref() != client_id && (rec.client_id.is_some() || client_id.is_some()) {
                return Err(RefreshError::WrongClient);
            }
            rec.clone()
        };
        // Moving the end of the session along is written at most once an hour.
        let renew = rec.last_used_at.is_none_or(|t| now - t >= chrono::TimeDelta::hours(1));
        if renew {
            let mut d = self.data.write();
            if let Some(r) = d.tokens.iter_mut().find(|t| t.id == rec.id) {
                r.last_used_at = Some(now);
                r.expires_at = Some(now + days(SESSION_DAYS));
            }
            if let Err(e) = self.save(&d) {
                tracing::warn!("could not record session use: {e}");
            }
        }
        let token = Self::access_token(&rec, now).ok_or(RefreshError::Invalid)?;
        Ok((token, ACCESS_TOKEN_SECONDS))
    }

    fn access_token(rec: &TokenRecord, now: DateTime<Utc>) -> Option<String> {
        let key = hex::decode(rec.signing_key.as_deref()?).ok()?;
        let body = format!("{}.{}", rec.id, now.timestamp() + ACCESS_TOKEN_SECONDS);
        let sig = hex::encode(hmac_sha256(&key, body.as_bytes()));
        Some(format!("{ACCESS_PREFIX}{body}.{sig}"))
    }

    /// The principal behind an access token: its session's, while the token hasn't expired
    /// and the session is still on.
    pub(super) fn verify_access(&self, token: &str) -> Option<Principal> {
        let body_sig = token.strip_prefix(ACCESS_PREFIX)?;
        let (body, sig) = body_sig.rsplit_once('.')?;
        let (id, exp) = body.split_once('.')?;
        let exp: i64 = exp.parse().ok()?;
        let now = time::now();
        if exp <= now.timestamp() {
            return None;
        }
        let d = self.data.read();
        let rec = d.tokens.iter().find(|t| t.id == id && t.kind == TokenKind::Session)?;
        let key = hex::decode(rec.signing_key.as_deref()?).ok()?;
        let want = hex::encode(hmac_sha256(&key, body.as_bytes()));
        if !same(want.as_bytes(), sig.as_bytes()) {
            return None;
        }
        Self::principal_of(&d, rec, now)
    }

    /// Sign out: end the session this refresh token belongs to. `false` if there's none.
    pub fn end_session(&self, refresh_token: &str) -> Result<bool, StorageError> {
        let h = hash_token(refresh_token);
        let id = self
            .data
            .read()
            .tokens
            .iter()
            .find(|t| t.token_hash == h && t.kind == TokenKind::Session)
            .map(|t| t.id.clone());
        match id {
            Some(id) => self.revoke(&id),
            None => Ok(false),
        }
    }

    /// Sign an account out everywhere, except the session `keep`.
    pub fn end_sessions_of(&self, user_id: &str, keep: Option<&str>) -> Result<usize, StorageError> {
        let ids: Vec<String> = self
            .data
            .read()
            .tokens
            .iter()
            .filter(|t| t.user_id == user_id && t.kind == TokenKind::Session && Some(t.id.as_str()) != keep)
            .map(|t| t.id.clone())
            .collect();
        for id in &ids {
            self.revoke(id)?;
        }
        Ok(ids.len())
    }

    /// Change an account. The owner always stays an active admin, and nobody can turn off or
    /// demote their own account (so there's always someone who can put things right).
    pub fn update_user(
        &self,
        actor_id: &str,
        user_id: &str,
        name: Option<&str>,
        is_active: Option<bool>,
        is_admin: Option<bool>,
    ) -> Result<User, TokenError> {
        let name = name.map(check_name).transpose()?;
        let mut d = self.data.write();
        let u = d.users.iter_mut().find(|u| u.id == user_id).ok_or(TokenError::NotFound)?;
        if u.system_generated {
            return Err(TokenError::NotAllowed("system accounts can't be changed".into()));
        }
        if is_active == Some(false) || is_admin == Some(false) {
            if u.is_owner {
                return Err(TokenError::NotAllowed("the owner is always an active admin".into()));
            }
            if user_id == actor_id {
                return Err(TokenError::NotAllowed("you can't turn off or demote your own account".into()));
            }
        }
        let was = (u.is_active, u.is_admin);
        if let Some(n) = name {
            u.name = n;
        }
        if let Some(a) = is_active {
            u.is_active = a;
        }
        if let Some(a) = is_admin {
            u.is_admin = a;
        }
        let u = u.clone();
        self.save(&d)?;
        drop(d);
        if (u.is_active, u.is_admin) != was {
            // Its live sessions close now (and reconnect with what the account may do now, if
            // it's still on), not at the next check.
            let ids: Vec<String> =
                self.data.read().tokens.iter().filter(|t| t.user_id == u.id).map(|t| t.id.clone()).collect();
            for id in ids {
                let _ = self.revoked.send(id);
            }
        }
        tracing::info!(target: "runewatt::audit", by = %actor_id, user = %u.id, active = u.is_active, admin = u.is_admin, "account changed");
        Ok(u)
    }

    /// Remove an account with its password and every token it has. Not the owner, not
    /// yourself.
    pub fn delete_user(&self, actor_id: &str, user_id: &str) -> Result<(), TokenError> {
        let gone: Vec<String> = {
            let mut d = self.data.write();
            let u = d.users.iter().find(|u| u.id == user_id).ok_or(TokenError::NotFound)?;
            if u.is_owner {
                return Err(TokenError::NotAllowed("the owner can't be removed".into()));
            }
            if u.system_generated {
                return Err(TokenError::NotAllowed("system accounts can't be removed".into()));
            }
            if user_id == actor_id {
                return Err(TokenError::NotAllowed("you can't remove your own account".into()));
            }
            let gone = d.tokens.iter().filter(|t| t.user_id == user_id).map(|t| t.id.clone()).collect();
            d.users.retain(|u| u.id != user_id);
            d.credentials.retain(|c| c.user_id != user_id);
            d.passkeys.retain(|p| p.user_id() != user_id);
            d.push_devices.retain(|p| p.user_id() != user_id);
            d.tokens.retain(|t| t.user_id != user_id);
            self.save(&d)?;
            gone
        };
        for id in gone {
            let _ = self.revoked.send(id);
        }
        tracing::info!(target: "runewatt::audit", by = %actor_id, user = %user_id, "account removed");
        Ok(())
    }

    /// An account as Home Assistant's `config/auth/list` shows it.
    pub fn user_json(&self, u: &User) -> Value {
        let username = self.username_of(&u.id);
        json!({
            "id": u.id,
            "username": username,
            "name": u.name,
            "is_owner": u.is_owner,
            "is_active": u.is_active,
            "local_only": false,
            "system_generated": u.system_generated,
            "group_ids": [if u.is_admin { ADMIN_GROUP } else { USERS_GROUP }],
            "credentials": if username.is_some() { json!([{"type": "homeassistant"}]) } else { json!([]) },
        })
    }

    /// `auth/current_user` for this account.
    pub fn current_user_json(&self, u: &User) -> Value {
        let mut v = u.as_current_user_json();
        v["runewatt_setup_required"] = json!(u.is_owner && self.setup_required());
        if self.username_of(&u.id).is_some() {
            v["credentials"] = json!([{"auth_provider_type": "homeassistant", "auth_provider_id": null}]);
        }
        v["group_ids"] = json!([if u.is_admin { ADMIN_GROUP } else { USERS_GROUP }]);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfinished_setup_survives_restarts_until_the_owner_has_a_password() {
        let dir = tempfile::tempdir().unwrap();
        let auth = AuthStore::load(Some(dir.path())).unwrap();
        assert!(auth.setup_required());
        let token = auth.ensure_owner().unwrap().unwrap();
        let owner = auth.users().into_iter().find(|u| u.is_owner).unwrap();
        assert!(auth.setup_required());
        assert_eq!(auth.current_user_json(&owner)["runewatt_setup_required"], true);
        // An invalid attempt must not complete setup or consume the initial owner token.
        assert!(auth.add_credential(&owner.id, "owner", "short").is_err());
        drop(auth);
        let auth = AuthStore::load(Some(dir.path())).unwrap();
        assert!(auth.setup_required());
        assert!(auth.verify(&token).is_some());
        auth.add_credential(&owner.id, "owner", "a long password").unwrap();
        assert!(!auth.setup_required());
        assert!(!AuthStore::load(Some(dir.path())).unwrap().setup_required());
    }

    #[test]
    fn setup_does_not_reopen_for_a_home_with_multiple_people() {
        let auth = AuthStore::load(None).unwrap();
        auth.ensure_owner().unwrap();
        let member = auth.create_user("Member", false).unwrap();
        assert!(!auth.setup_required());
        assert_eq!(auth.current_user_json(&member)["runewatt_setup_required"], false);
    }

    #[test]
    fn system_accounts_do_not_hide_unfinished_setup() {
        let auth = AuthStore::load(None).unwrap();
        auth.ensure_owner().unwrap();
        let system = auth.create_user("Integration", false).unwrap();
        auth.data.write().users.iter_mut().find(|u| u.id == system.id).unwrap().system_generated = true;
        assert!(auth.setup_required());
    }

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(hex::encode(mac), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        // Test case 6: a key longer than a block.
        let mac = hmac_sha256(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First");
        assert_eq!(hex::encode(mac), "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
    }

    #[test]
    fn member_scopes_parse_and_arent_admin() {
        let m = member_scopes();
        assert!(!m.is_admin());
        assert!(m.satisfies(crate::scope::Need::ServicesCall) && m.satisfies(crate::scope::Need::StatesRead));
        assert!(!m.satisfies(crate::scope::Need::RegistryWrite) && !m.satisfies(crate::scope::Need::PluginsManage));
    }

    fn store() -> (tempfile::TempDir, AuthStore, User) {
        let dir = tempfile::tempdir().unwrap();
        let store = AuthStore::load(Some(dir.path())).unwrap();
        store.ensure_owner().unwrap();
        let owner = store.users().remove(0);
        (dir, store, owner)
    }

    #[test]
    fn signing_in_and_out() {
        let (dir, s, owner) = store();
        let kid = s.create_user("Kid", false).unwrap();
        s.add_credential(&kid.id, " Kid ", "correct horse").unwrap();
        assert_eq!(s.username_of(&kid.id).as_deref(), Some("kid"));
        assert!(s.add_credential(&owner.id, "KID", "another one").is_err(), "usernames are unique, any case");
        assert!(s.add_credential(&owner.id, "owner", "short").is_err(), "too short");
        assert!(s.check_password("kid", "wrong horse").is_none());
        assert!(s.check_password("nobody", "correct horse").is_none());
        assert_eq!(s.check_password("KID", "correct horse").unwrap().id, kid.id);

        let (rec, refresh) = s.start_session(&kid.id, "https://home.example/", "Firefox on Linux").unwrap();
        assert!(s.verify(&refresh).is_none(), "a refresh token isn't an access token");
        assert_eq!(s.refresh(&refresh, Some("https://evil.example/")), Err(RefreshError::WrongClient));
        let (access, secs) = s.refresh(&refresh, Some("https://home.example/")).unwrap();
        assert_eq!(s.refresh(&refresh, None), Err(RefreshError::WrongClient), "it has to say which app it is");
        assert_eq!(secs, ACCESS_TOKEN_SECONDS);
        let p = s.verify(&access).unwrap();
        assert_eq!(p.user.id, kid.id);
        assert_eq!(p.token_id, rec.id);
        assert!(!p.is_admin() && p.scopes.satisfies(crate::scope::Need::ServicesCall));

        // Tampering with any part breaks it.
        let mut forged = access.clone();
        let last = forged.pop().unwrap();
        forged.push(if last == '0' { '1' } else { '0' });
        assert!(s.verify(&forged).is_none());
        let longer = access.replacen(&format!(".{}.", access.split('.').nth(2).unwrap()), ".9999999999.", 1);
        assert!(s.verify(&longer).is_none(), "a later expiry isn't signed");

        // Access tokens work after a restart, without being stored.
        let again = AuthStore::load(Some(dir.path())).unwrap();
        assert_eq!(again.verify(&access).unwrap().user.id, kid.id);

        // Promoted, the same session is an admin's.
        s.update_user(&owner.id, &kid.id, None, None, Some(true)).unwrap();
        assert!(s.verify(&access).unwrap().is_admin());

        assert!(s.end_session(&refresh).unwrap());
        assert!(s.verify(&access).is_none(), "signing out stops its access tokens at once");
        assert_eq!(s.refresh(&refresh, None), Err(RefreshError::Invalid));
    }

    #[test]
    fn an_expired_access_token_is_refused() {
        let (_dir, s, owner) = store();
        let (rec, _) = s.start_session(&owner.id, "https://home.example/", "x").unwrap();
        let old = AuthStore::access_token(&rec, time::now() - chrono::TimeDelta::seconds(ACCESS_TOKEN_SECONDS + 1));
        assert!(s.verify(&old.unwrap()).is_none());
        let fresh = AuthStore::access_token(&rec, time::now()).unwrap();
        assert!(s.verify(&fresh).is_some());
    }

    #[test]
    fn passwords_change_and_sign_out_elsewhere() {
        let (_dir, s, owner) = store();
        s.add_credential(&owner.id, "me", "first password").unwrap();
        let (here, here_t) = s.start_session(&owner.id, "https://a/", "here").unwrap();
        let (_, there_t) = s.start_session(&owner.id, "https://a/", "there").unwrap();
        assert!(s.change_password(&owner.id, "not it", "second password", Some(&here.id)).is_err());
        s.change_password(&owner.id, "first password", "second password", Some(&here.id)).unwrap();
        assert!(s.check_password("me", "first password").is_none());
        assert!(s.check_password("me", "second password").is_some());
        assert!(s.refresh(&here_t, Some("https://a/")).is_ok(), "the device that changed it stays signed in");
        assert!(s.refresh(&there_t, Some("https://a/")).is_err(), "everywhere else is signed out");
        s.change_password_as_admin(&owner.id, "third password", None).unwrap();
        assert!(s.refresh(&here_t, Some("https://a/")).is_err(), "an admin's reset signs out everywhere");
    }

    #[test]
    fn the_owner_and_yourself_are_protected() {
        let (_dir, s, owner) = store();
        let admin = s.create_user("Partner", true).unwrap();
        assert!(s.update_user(&admin.id, &owner.id, None, Some(false), None).is_err());
        assert!(s.update_user(&admin.id, &owner.id, None, None, Some(false)).is_err());
        assert!(s.delete_user(&admin.id, &owner.id).is_err());
        assert!(s.update_user(&admin.id, &admin.id, None, None, Some(false)).is_err());
        assert!(s.delete_user(&admin.id, &admin.id).is_err());
        s.update_user(&owner.id, &owner.id, Some("Alex"), None, None).unwrap();
        let kid = s.create_user("Kid", false).unwrap();
        s.add_credential(&kid.id, "kid", "correct horse").unwrap();
        let (_, t) = s.start_session(&kid.id, "https://a/", "x").unwrap();
        let (access, _) = s.refresh(&t, Some("https://a/")).unwrap();
        s.update_user(&admin.id, &kid.id, None, Some(false), None).unwrap();
        assert!(s.verify(&access).is_none() && s.check_password("kid", "correct horse").is_none());
        s.delete_user(&admin.id, &kid.id).unwrap();
        assert!(s.user(&kid.id).is_none() && s.username_of(&kid.id).is_none());
        assert!(s.tokens().iter().all(|t| t.user_id != kid.id));
    }

    #[test]
    fn what_a_session_makes_outlasts_it() {
        let (_dir, s, owner) = store();
        let (_, t) = s.start_session(&owner.id, "https://a/", "x").unwrap();
        let (access, _) = s.refresh(&t, Some("https://a/")).unwrap();
        let p = s.verify(&access).unwrap();
        let req = |expiry| MintRequest {
            name: "tablet".into(),
            scopes: vec!["admin".into()],
            expiry,
            kind: TokenKind::User,
            pin: None,
        };
        let (made, made_t) = s.mint(&p, req(Expiry::Never)).unwrap();
        assert!(made.parent_id.is_none() && made.expires_at.is_none());
        assert!(s.mint(&p, MintRequest { kind: TokenKind::Session, ..req(Expiry::Default) }).is_err());
        assert!(s.end_session(&t).unwrap());
        assert!(s.verify(&made_t).is_some(), "signing out of a browser doesn't revoke what it made");
    }
}
